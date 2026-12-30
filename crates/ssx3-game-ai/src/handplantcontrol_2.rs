//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-2`): the air state's `Update` (wind, one air-prediction step, the
//! steering of the board's orientation towards the target), `CastBoardRay` (the segment through
//! the overlap list and the hit object's handler), `PlayLandAnim`, the air state's `LoadState`
//! forwarder and the railslide state's `Enter`.
//!
//! The rider's named fields go through the typed `Rider` (`read_rider`, `with_rider`), the rider
//! itself is the state's `_vb$6cRider` word (a typed `VbPtr`, read with `vbase`); the other
//! guest state stays in guest RAM at its address and layout (the register-level code still reads
//! it), through the named offsets below. Calls into code that is still register-level (the
//! wind force, the air predictor step, `Rider_UpdateOrientation`, the collision segment and the
//! overlap list, the animation controller ...) are `gcall`s by address, so the call logs match the
//! old bodies'.
//!
//! Floats: FPU arithmetic and compares go through [`FpuF32`], the VU0 macro code (the four-lane
//! dot, the scale by a broadcast, vector add and subtract) through [`VuF32`] lane by lane in the
//! old instruction order. `f12`/`f13` are set exactly where the old bodies set them (the callees
//! read them and the boundary oracle compares them at every call), and nowhere else.
//!
//! Buffers a register-level callee reads are lent guest memory (`scratch::lend`): `Update`'s
//! target vector and `CastBoardRay`'s segment object (`+0`), start (`+0xb0`) and end (`+0xc0`)
//! points.
//!
//! Tick rate: `Update`'s turn gain when less than one tick of the air window is left is the
//! executable's `time scale * (1/step)` (a `.lit4` constant) at 60 Hz and `time scale / dt` at
//! any other rate (as the old port did); `Enter`'s rail-value slew step (`0.05` per 60 Hz tick)
//! is scaled by `60 / rate` off 60 Hz. At 60 both are the original bits.
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0`/`s1`/`f20`-`f22`, VU0
//! register/accumulator and FCC leftovers, the stack scratch copies of the old frame, stale
//! registers the callees do not read (`CastBoardRay` hands the handler `a3 = rider[0x864]`, the
//! value the old body had loaded there before the overlap query; a real callee clobbers it).
//! Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{self, FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::skel_bone;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{
    SPIN_CONTROL, read_air_motion, read_spin_control, with_railslide_motion,
};
use ssx3_game_base::race::{
    GameModule, read_air_predictor, read_rider, read_surf_prop, with_rider,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::tick;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x848`: the app's game object (`+0x84` the `GameModule`, whose `surf_prop_cache`
/// (`+0x44`) is the section table of 0xb0-byte records).
const GP_GAME: u32 = 0x848;
const GAME_WORLD: u32 = 0x84;
const SECTION_SIZE: u32 = 0xb0;
/// A section record's word that is non-zero for a section the air steering leaves alone.
const SECTION_BLOCKED: u32 = 0x44;
/// The constant gravity quad at `0x500000 - 0xee0` the rider's gravity is set from (and the up
/// vector `Rider_UpdateOrientation` is steered towards when the board is flat).
const GRAVITY_STEP: u32 = 0x004f_f120;
/// The section index of the one section type the steering skips.
const SECTION_SKIPPED: u32 = 0x12;

/// `.lit4` constants at `gp - off`.
/// `Update`: the prediction step factor, the shortest air window that still uses `time scale /
/// left`, the gain used when less is left (`1 / step`), the turn amount factor, the rail
/// tilt limit and the "thin" threshold.
const LIT_PREDICT_STEP: u32 = 0x71d4;
const LIT_WINDOW_MIN: u32 = 0x71d0;
const LIT_LAST_FRACTION: u32 = 0x71cc;
const LIT_TURN_SCALE: u32 = 0x71c8;
const LIT_ANGLE_LIMIT: u32 = 0x71c4;
const LIT_THIN: u32 = 0x71c0;
/// `CastBoardRay`: the segment radius.
const LIT_SEGMENT_RADIUS: u32 = 0x71a4;
/// `PlayLandAnim`: the hard-landing speed.
const LIT_HARD_LANDING: u32 = 0x71a0;
/// `Enter`: the rail-value slew step (per 60 Hz tick).
const LIT_RAIL_SLEW: u32 = 0x7184;

/// The air state (`AirMotion`): the rider pointer (`+4`, the part's virtual-base pointer);
/// `+0` (`is_land_vel_align`) is non-zero while the board is not flat.
const STATE_RIDER: u32 = 0x4;
/// The railslide state (`RailslideMotion`): the rider pointer (virtual-base pointer, no named
/// field).
const RS_RIDER: u32 = 0x50;

/// The rider's position and velocity: pointers into the rider that the air predictor and the
/// board lean read (left as addresses).
const R_POS: u32 = 0x110;
const R_VEL: u32 = 0x1e0;

/// The orientation target `Rider_UpdateOrientation` is given (`predictor + 0x20`).
const PD_ORIENT_TARGET: u32 = 0x20;

/// The hit record `CastBoardRay` is given: the hit object (`+0x50`), whose handler (`+0xc`) has
/// a vtable (`+0xc`) with the contact method in slot 42 (`{ short delta; short; fn }` at byte
/// offset `0x150`).
const H_OBJECT: u32 = 0x50;
const O_HANDLER: u32 = 0xc;
const HANDLER_VTABLE: u32 = 0xc;
const VT_CONTACT: u32 = 0x150;

/// `CastBoardRay`'s lent buffers: the segment object (the old frame's 0xb0 bytes for it), its
/// start and end points.
const CAST_BYTES: u32 = 0xd0;
const SEGMENT: u32 = 0;
const SEG_START: u32 = 0xb0;
const SEG_END: u32 = 0xc0;
/// The reach of the ray along the board's up vector.
const RAY_LENGTH: f32 = 200.0;

/// The animations `PlayLandAnim` starts.
const ANIM_SOFT_LANDING: u32 = 0x40;
const ANIM_HARD_LANDING: u32 = 0x41;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// A VU result as an FPU value (the bits move through `qmfc2` / `mtc1`).
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar (broadcast from `vf3.x`).
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old code builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `rider = state->rider` (the state's `_vb$6cRider` word).
fn rider_of(c: &mut Cpu, this: u32) -> u32 {
    vbase(c, this.wrapping_add(STATE_RIDER))
}

// --- RiderAirState_Update. -------------------------------------------------------------------

/// The gain `Rider_UpdateOrientation` turns by when less than one tick of the air window is
/// left: `time scale * (1/step)` (the executable's constant, bit exact at 60 Hz), `time scale /
/// dt` at any other rate. (The gain is per second: the consumer turns by `min(angle * gain, cap)
/// * step`.)
fn last_turn_gain(c: &mut Cpu, time_scale: FpuF32) -> FpuF32 {
    if tick::rate(c) == 60 {
        let per_step = lit(c, LIT_LAST_FRACTION);
        time_scale * per_step
    } else {
        time_scale * FpuF32::ONE.div(FpuF32::from_f32(tick::dt(c)))
    }
}

/// `Rider_UpdateOrientation(rider, predictor + 0x20, up)` with the turn gain in `f12` and the
/// turn amount in `f13`.
fn orient(c: &mut Cpu, rider: u32, up: u32, gain: FpuF32, amount: FpuF32) -> R<()> {
    let predictor = read_rider(c, rider, |r| r.air_predictor);
    crate::rider_14::call_rider_update_orientation(
        c,
        rider,
        predictor.wrapping_add(PD_ORIENT_TARGET),
        up,
        gain.0,
        amount.0,
    )?;
    Ok(())
}

/// `void RiderAirState_Update(RiderAirState* this)` (0x139a20): the rider's air-state tick:
/// wind force, one air-prediction step, the up vector and gravity, then (while the predictor
/// simulates in the air) the orientation steering, finally the world matrix.
pub fn rider_air_state_update(c: &mut Cpu, this: u32) -> R<()> {
    // Wind force, then one step of the air prediction (`dt * step factor` in `f12`).
    let rider = rider_of(c, this);
    crate::rider_12::call_rider_apply_wind_force(c, rider)?;
    let rider = rider_of(c, this);
    let (time_scale, predictor) = read_rider(c, rider, |r| {
        (FpuF32::from_f32(r.time_scale), r.air_predictor)
    });
    let step = time_scale * lit(c, LIT_PREDICT_STEP);
    crate::airpredictor::call_air_predictor_update(
        c,
        predictor,
        rider + R_POS,
        rider + R_VEL,
        step.0,
    )?;

    // The up vector for the physics step, then the constant gravity step.
    let rider = rider_of(c, this);
    with_rider(c, rider, |r| r.ground_normal = r.rider_root[2]);
    let rider = rider_of(c, this);
    let gravity = ps2f::floats(rdq(c, GRAVITY_STEP));
    with_rider(c, rider, |r| r.ground_velocity = gravity);

    // Steer only while the predictor simulates in the air (states 1 and 3).
    let rider = rider_of(c, this);
    let predictor = read_rider(c, rider, |r| r.air_predictor);
    let state = read_air_predictor(c, predictor, |p| p.sim_state as u32);
    if state == 1 || state == 3 {
        steer(c, this)?;
    }
    let rider = rider_of(c, this);
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;
    Ok(())
}

/// Whether the surface row `section` of the cache at `table` is blocked (`is_reset_surface`).
fn section_blocked(c: &mut Cpu, table: u32, section: u32) -> bool {
    match read_surf_prop(c, table, |t| {
        t.surf_data
            .get(section as usize)
            .map(|d| d.is_reset_surface)
    }) {
        Some(flag) => flag != 0,
        // A row past the table's 19: not part of the struct, read as bytes.
        None => {
            let record = table.wrapping_add(section.wrapping_mul(SECTION_SIZE));
            rd32(c, record + SECTION_BLOCKED) != 0
        }
    }
}

/// The orientation steering (0x139af4..0x139c64): in a boost section (flag bit 3, record not
/// blocked, not the skipped section type) choose the turn gain and amount and the up vector
/// `Rider_UpdateOrientation` aims at.
fn steer(c: &mut Cpu, this: u32) -> R<()> {
    let rider = rider_of(c, this);
    let game = rd32(c, GP_BASE.wrapping_sub(GP_GAME));
    let (predictor, time_scale) = read_rider(c, rider, |r| {
        (r.air_predictor, FpuF32::from_f32(r.time_scale))
    });
    let world = rd32(c, game + GAME_WORLD);
    let (section, flags, total, elapsed) = read_air_predictor(c, predictor, |p| {
        (
            p.guess_land_surface as u32,
            // `lh` sign-extended: -1 means no flags.
            p.surface_flags as i32 as u32,
            FpuF32::from_f32(p.total_air_time),
            FpuF32::from_f32(p.cur_air_time),
        )
    });
    let sections = c.read_object::<GameModule, _>(world, |g| g.surf_prop_cache);
    let boost = flags != u32::MAX && flags & 0x8 != 0;
    if section == SECTION_SKIPPED || section_blocked(c, sections, section) || !boost {
        return Ok(());
    }

    // Turn gain: time scale over the air window left, or the one-tick gain when less than the
    // minimum is left.
    let left = total - elapsed;
    let minimum = lit(c, LIT_WINDOW_MIN);
    c.f[12] = time_scale.0;
    let gain = if minimum.le(left) {
        time_scale.div(left)
    } else {
        last_turn_gain(c, time_scale)
    };

    // Turn amount for the frame.
    let rider = rider_of(c, this);
    let amount = read_rider(c, rider, |r| FpuF32::from_f32(r.time_scale)) * lit(c, LIT_TURN_SCALE);
    let sub = crate::rider_accessors::call_get_sub_state(c, rider)?;
    let rider = rider_of(c, this);
    if sub == 5 {
        // On a rail: keep the up vector unless it has tilted too far.
        let sub_object = read_rider(c, rider, |r| r.rider_handler);
        // `+0x258` of the handler: `SpinControl::air_adj_spin`.
        let angle = FpuF32::from_f32(read_spin_control(c, sub_object + SPIN_CONTROL, |s| {
            s.air_adj_spin
        }))
        .abs();
        if lit(c, LIT_ANGLE_LIMIT).lt(angle) {
            return orient(c, rider, GRAVITY_STEP, gain, amount);
        }
    }

    // Steep or flipped: steer towards the target.
    let rider = rider_of(c, this);
    let predictor = read_rider(c, rider, |r| r.air_predictor);
    let thin = FpuF32::from_f32(read_air_predictor(c, predictor, |p| p.guess_land_normal[2]))
        .lt(lit(c, LIT_THIN));
    if !thin && read_air_motion(c, this, |a| a.is_land_vel_align) == 0 {
        return orient(c, rider, GRAVITY_STEP, gain, amount);
    }
    // The target row, turned to face the rider's own row.
    let target = ps2f::lanes(read_air_predictor(c, predictor, |p| p.guess_land_velocity));
    let facing = read_rider(c, rider, |r| ps2f::lanes(r.matrix[1]));
    let dot = fp(vdot(target, facing));
    let up = if dot.lt(FpuF32::ZERO) {
        vscale(target, VuF32::from_f32(-1.0))
    } else {
        target
    };
    let rider = rider_of(c, this);
    // The target vector `Rider_UpdateOrientation` reads through its pointer.
    lend(c, 0x10, |c, at| {
        wrq(c, at, up);
        orient(c, rider, at, gain, amount)
    })
}

// --- RiderAirState_CastBoardRay. -------------------------------------------------------------

/// `float RiderAirState_CastBoardRay(RiderAirState* this, Hit* hit)` (0x13a7b0): a 200-unit
/// segment along the board's up vector, centred on the rider's origin entry, through the
/// overlap list; answers the distance of the closest contact (negative: none). A hit with an
/// object dispatches to that object's handler.
pub fn rider_air_state_cast_board_ray(c: &mut Cpu, this: u32, hit: u32) -> R<FpuF32> {
    lend(c, CAST_BYTES, |c, lent| {
        cast_board_ray_body(c, this, hit, lent)
    })
}

fn cast_board_ray_body(c: &mut Cpu, this: u32, hit: u32, lent: u32) -> R<FpuF32> {
    let segment = lent + SEGMENT;
    let rider = rider_of(c, this);
    let (source, index) = read_rider(c, rider, |r| (r.anim_model, r.bone_board_root as u32));
    let Some(entry) = skel_bone(c, source, index) else {
        (c.hooks.fatal)(
            c,
            0x0013_a7b0,
            "RiderAirState_CastBoardRay: skeleton array missing or bone past its block",
        );
        return Ok(FpuF32::ZERO);
    };
    let origin = [
        VuF32(entry[0]),
        VuF32(entry[1]),
        VuF32(entry[2]),
        VuF32(entry[3]),
    ];
    let axis = read_rider(c, rider, |r| ps2f::lanes(r.rider_root[2]));
    let along = vscale(axis, VuF32::from_f32(RAY_LENGTH));
    wrq(c, lent + SEG_START, vsub(origin, along));
    wrq(c, lent + SEG_END, vadd(origin, along));
    let arg0 = lit(c, LIT_SEGMENT_RADIUS).0;
    ssx3_game_intersect::riderspheretree_3::call_coll_segment_ctor(
        c,
        segment,
        lent + SEG_START,
        lent + SEG_END,
        2,
        arg0,
    )?;

    let rider = rider_of(c, this);
    let (extra, list) = read_rider(c, rider, |r| (r.line_hint, r.overlap_list));
    ssx3_game_intersect::worldsphtree_8::call_overlap_list_find_closest_contact(
        c, list, segment, hit, extra,
    )?;
    let reach = FpuF32(c.f[0]);
    if FpuF32::ZERO.le(reach) {
        let object = rd32(c, hit + H_OBJECT);
        if object != 0 {
            let handler = rd32(c, object + O_HANDLER);
            if handler != 0 {
                let vtable = rd32(c, handler + HANDLER_VTABLE);
                let delta = c.lh(vtable + VT_CONTACT) as u32;
                let method = rd32(c, vtable + VT_CONTACT + 4);
                gcall(
                    c,
                    method,
                    [handler.wrapping_add(delta), hit, handler, extra],
                )?;
            }
        }
    }
    Ok(reach)
}

// --- RiderAirState_PlayLandAnim. -------------------------------------------------------------

/// `void RiderAirState_PlayLandAnim(AirState* this, float speed)` (0x13a8f8): below the
/// hard-landing speed play the hard landing (0x41) and clear the rider's landing flag, else the
/// soft landing (0x40); the blend is -1.
pub fn rider_air_state_play_land_anim(c: &mut Cpu, this: u32, speed: FpuF32) -> R<()> {
    let hard = speed.lt(lit(c, LIT_HARD_LANDING));
    let rider = rider_of(c, this);
    let controller = read_rider(c, rider, |r| r.rider_anim);
    c.f[12] = FpuF32::from_f32(-1.0).0;
    if hard {
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(
            c,
            controller,
            ANIM_HARD_LANDING,
            0,
            c.f[12],
        )?;
        let rider = rider_of(c, this);
        with_rider(c, rider, |r| r.spin_rate = 0.0);
    } else {
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(
            c,
            controller,
            ANIM_SOFT_LANDING,
            0,
            c.f[12],
        )?;
    }
    Ok(())
}

// --- RiderAirState_LoadState. ------------------------------------------------------------------

/// `void RiderAirState_LoadState(State* this, Iface* iface)` (0x13ace8): slot 2 of the interface
/// object: `iface->v02(this, 4)`. The old body leaves `iface` in `a3` too.
pub fn rider_air_state_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<()> {
    // The callee fills the state's 4 bytes through `this`.
    c.lend_span(this, 4, |c| gvcall(c, iface, 0, 2, &[this, 4, iface]))?;
    Ok(())
}

// --- RiderRailslideState_Enter. --------------------------------------------------------------

/// `void RiderRailslideState_Enter(RailslideState* this)` (0x13ad20): the board lean and world
/// matrix of the rider, then clear the rail accumulators of the rider and the state, seed the
/// rail-value slew step and remember the rider's position.
pub fn rider_railslide_state_enter(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + RS_RIDER);
    crate::rider_8::call_rider_update_board_lean(c, rider, rider + R_POS)?;
    let rider = vbase(c, this + RS_RIDER);
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;

    // The slew step is 0.05 per 60 Hz tick: scaled off 60 Hz.
    let mut slew = lit(c, LIT_RAIL_SLEW);
    let hz = tick::rate(c);
    if hz != 60 {
        slew = slew * FpuF32::from_f32(60.0f32 / hz as f32);
    }
    let rider = vbase(c, this + RS_RIDER);
    // The rail accumulators: slewed channels 0, 2 and 8 cleared, the landing spin, channel 9's
    // rate seeded and its target cleared.
    with_rider(c, rider, |r| {
        for channel in [0, 2, 8] {
            r.slewed[channel].cur = 0.0;
            r.slewed[channel].rate = 0.0;
            r.slewed[channel].target = 0.0;
        }
        r.spin_rate = 0.0;
        r.slewed[9].rate = slew.to_f32();
        r.slewed[9].target = 0.0;
    });
    let position = read_rider(c, rider, |r| r.position);
    with_railslide_motion(c, this, |m| {
        m.rail_lean_angle = 0.0;
        m.rail_time = 0.0;
        m.rail_off_center = 0.0;
        m.force_natural_air = 0;
        m.crooked_slide_angle = 0.0;
        m.stuck_sec = 0.0;
        m.prev_pos = position;
    });
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_air_state_update(c: &mut Cpu) {
    adapt(c, e_rider_air_state_update)
}

fn e_rider_air_state_update(c: &mut Cpu, a: &Args) -> Done {
    rider_air_state_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_air_state_cast_board_ray(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(reach) = rider_air_state_cast_board_ray(c, arg(c, 0), arg(c, 1)) {
        c.f[0] = reach.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_air_state_play_land_anim(c: &mut Cpu) {
    adapt(c, e_rider_air_state_play_land_anim)
}

fn e_rider_air_state_play_land_anim(c: &mut Cpu, a: &Args) -> Done {
    let speed = a.f(0);
    rider_air_state_play_land_anim(c, a.w(0), speed)?;
    Ok(Out::VOID)
}

fn a_rider_air_state_load_state(c: &mut Cpu) {
    adapt(c, e_rider_air_state_load_state)
}

fn e_rider_air_state_load_state(c: &mut Cpu, a: &Args) -> Done {
    rider_air_state_load_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_railslide_state_enter(c: &mut Cpu) {
    adapt(c, e_rider_railslide_state_enter)
}

fn e_rider_railslide_state_enter(c: &mut Cpu, a: &Args) -> Done {
    rider_railslide_state_enter(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// RiderAirState_CastBoardRay called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_air_state_cast_board_ray(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013a7b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_air_state_cast_board_ray)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        if let Ok(reach) = rider_air_state_cast_board_ray(c, x0, x1) {
            c.f[0] = reach.0;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderAirState_PlayLandAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_air_state_play_land_anim(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013a8f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_air_state_play_land_anim)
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
        let speed = ssx3_game_base::ps2f::FpuF32(f0);
        let r = rider_air_state_play_land_anim(c, x0, speed);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_9a20,
        a_rider_air_state_update,
        "RiderAirState_Update",
    ),
    (
        0x0013_a7b0,
        a_rider_air_state_cast_board_ray,
        "RiderAirState_CastBoardRay",
    ),
    (
        0x0013_a8f8,
        a_rider_air_state_play_land_anim,
        "RiderAirState_PlayLandAnim",
    ),
    (
        0x0013_ace8,
        a_rider_air_state_load_state,
        "RiderAirState_LoadState",
    ),
    (
        0x0013_ad20,
        a_rider_railslide_state_enter,
        "RiderRailslideState_Enter",
    ),
];

#[cfg(test)]
mod tests {
    // The air predictor's fields the fixtures write raw.
    const PD_TARGET: u32 = 0x10;
    const PD_THIN: u32 = 0x28;
    const PD_SECTION: u32 = 0x90;
    const PD_FLAGS: u32 = 0x94;
    const PD_TOTAL: u32 = 0x98;
    const PD_ELAPSED: u32 = 0xa0;
    const PD_STATE: u32 = 0xac;
    // Rider offsets the fixtures write raw (the layout the old body reads).
    const R_UP: u32 = 0x180;
    const R_NORMAL_COPY: u32 = 0x370;
    const R_GRAVITY: u32 = 0x3d0;
    const R_ORIENT: u32 = 0x1b0;
    const R_TIME_SCALE: u32 = 0x300;
    const R_SUB_OBJECT: u32 = 0x77c;
    const R_ANIM: u32 = 0x784;
    const R_PREDICTOR: u32 = 0x788;
    const R_ORIGIN_SOURCE: u32 = 0x780;
    const R_ORIGIN_INDEX: u32 = 0x8a0;
    const R_LIST: u32 = 0x860;
    const R_LIST_EXTRA: u32 = 0x864;
    const R_LANDING: u32 = 0x2dc;
    const ORIGIN_TABLE: u32 = ssx3_game_animation::animmodel::MODEL_BONES;
    // The game module's guest layout the fixture writes (the code reads `race::GameModule`).
    const WORLD_SECTIONS: u32 = 0x44;
    /// The handler's air-adjust spin word, written raw (`SpinControl` at `+0x230`).
    const SUB_ANGLE: u32 = 0x258;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, put_vec};
    use ssx3_ee_rt::cpu::sx;
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeSet;

    /// This module's gate word and magic (other modules of the crate hook the same slots), and
    /// its fixture data in `DATA+0x10000..0x40000`.
    const GATE: u32 = DATA + 0x6370;
    const MAGIC: u32 = 0x5e07_0037;
    /// The air state (`+4` the rider), the rider, the predictor and the rider's sub object.
    const THIS: u32 = DATA + 0x1_0000;
    const RIDER: u32 = DATA + 0x1_3000;
    const PRED: u32 = DATA + 0x1_4000;
    const SUBOBJ: u32 = DATA + 0x1_4400;
    /// Scripts of the fakes: eight answers per kind, 0x40 bytes each (the count at `+0`).
    const SCRIPT: u32 = DATA + 0x1_0100;
    /// The game object, the world, the section table (four 0xb0 records).
    const GAMEP: u32 = DATA + 0x1_1000;
    const WORLDP: u32 = DATA + 0x1_1100;
    const SECT: u32 = DATA + 0x1_1200;
    /// What the fakes record (the last orientation call's `f12`, `f13` and vector; the segment
    /// points), and the cell the float-returning wrappers store `f0` in.
    const REC: u32 = DATA + 0x1_6000;
    const OUT: u32 = DATA + 0x1_6100;
    /// `CastBoardRay`: the hit record source the fake overlap query copies (0x80 bytes, the
    /// reach at `+0x80`) and its destination, the object, handler, vtable, origin table.
    const HITSRC: u32 = DATA + 0x1_7000;
    const HITDST: u32 = DATA + 0x1_7200;
    const OBJ: u32 = DATA + 0x1_7400;
    const HANDLER: u32 = DATA + 0x1_7500;
    const VT: u32 = DATA + 0x1_7600;
    const ORIGINS: u32 = DATA + 0x1_7800;
    const SRCOBJ: u32 = DATA + 0x1_7700;
    /// The method of the hit handler: a guest address with no code behind it, answered by the
    /// oracle's own fake.
    const FAKE_METHOD: u32 = fakes::FAKE;

    const K_SUB: u32 = 0;
    const SEEDS: u32 = 1200;

    thread_local! {
        /// (callee, key) of every gated fake call made in this test thread.
        static HITS: RefCell<BTreeSet<(u32, u32)>> = const { RefCell::new(BTreeSet::new()) };
        /// The last answer of the sub-state fake.
        static LAST_SUB: Cell<u32> = const { Cell::new(0) };
    }

    fn record(target: u32, key: u32) {
        HITS.with(|h| {
            h.borrow_mut().insert((target, key));
        });
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    /// The next scripted answer of kind `kind`.
    fn next(c: &mut Cpu, kind: u32) -> u32 {
        let base = SCRIPT + kind * 0x40;
        let n = c.bus.read32(base);
        c.bus.write32(base, n + 1);
        c.bus.read32(base + 4 + 4 * (n % 8))
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $addr:literal |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    record($addr, $c.g[A1][0] as u32);
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_wind s00 OVERRIDE_00125970 f_00125970__generated 0x0012_5970 |c| answer(c, 0);
        fake_predictor s00 OVERRIDE_00113648 f_00113648__generated 0x0011_3648 |c| answer(c, 0);
        fake_sub s00 OVERRIDE_0011FEE8 f_0011fee8__generated 0x0011_fee8 |c| {
            let v = next(c, K_SUB);
            LAST_SUB.with(|s| s.set(v));
            answer(c, v)
        };
        fake_orient s00 OVERRIDE_00121AA0 f_00121aa0__generated 0x0012_1aa0 |c| {
            let up = c.g[A2][0] as u32;
            let f12 = c.f[12];
            let f13 = c.f[13];
            c.bus.write32(REC + 0x40, f12);
            c.bus.write32(REC + 0x44, f13);
            let sub = LAST_SUB.with(|s| s.get());
            if up == GRAVITY_STEP {
                record(0x0012_1aa0, 1 | sub << 4);
            } else {
                // The vector the old / typed body built in its frame.
                let q = c.bus.read128(up);
                c.bus.write128(REC + 0x50, q);
                let negated = c.bus.read32(up) != c.bus.read32(PRED + PD_TARGET);
                record(0x0012_1aa0, 0x100 | negated as u32);
            }
            // The air window left, against the minimum (0.1): division or one-tick gain.
            let total = f32::from_bits(c.bus.read32(PRED + PD_TOTAL));
            let elapsed = f32::from_bits(c.bus.read32(PRED + PD_ELAPSED));
            record(0x0012_1aa0, 0x200 | (total - elapsed >= 0.1) as u32);
            answer(c, 0)
        };
        fake_matrix s00 OVERRIDE_0011E098 f_0011e098__generated 0x0011_e098 |c| answer(c, 0);
        fake_lean s00 OVERRIDE_0011FA10 f_0011fa10__generated 0x0011_fa10 |c| answer(c, 0);
        fake_ctor s11 OVERRIDE_0032E100 f_0032e100__generated 0x0032_e100 |c| {
            // The segment's points, as the old / typed body laid them out.
            let start = c.g[A1][0] as u32;
            let end = c.g[A2][0] as u32;
            let (s, e) = (c.bus.read128(start), c.bus.read128(end));
            c.bus.write128(REC + 0x10, s);
            c.bus.write128(REC + 0x20, e);
            answer(c, 0)
        };
        fake_find s11 OVERRIDE_003342D0 f_003342d0__generated 0x0033_42d0 |c| {
            let hit = c.g[A2][0] as u32;
            for i in 0..0x20 {
                let w = c.bus.read32(HITSRC + 4 * i);
                c.bus.write32(hit + 4 * i, w);
            }
            let reach = c.bus.read32(HITSRC + 0x80);
            answer_f(c, reach)
        };
        fake_play s10 OVERRIDE_003128E8 f_003128e8__generated 0x0031_28e8 |c| answer(c, 0);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_lit(c: &mut Cpu, off: u32, x: f32) {
        put32(c, GAME_GP - off, x.to_bits());
    }

    /// A nonzero float for the lanes the fixture does not steer.
    fn lane(r: &mut Rng) -> u32 {
        pick(r, &[3.0f32, -2.0, 0.5, -0.25, 7.0, -40.0]).to_bits()
    }

    fn rand_vec(r: &mut Rng) -> [u32; 4] {
        let w = pick(r, &[0.0f32, 1.0]).to_bits();
        [lane(r), lane(r), lane(r), w]
    }

    /// The `.lit4` pool `Update` reads.
    fn update_pool(c: &mut Cpu) {
        put_lit(c, LIT_PREDICT_STEP, 2.0);
        put_lit(c, LIT_WINDOW_MIN, 0.1);
        put_lit(c, LIT_LAST_FRACTION, 59.999996);
        put_lit(c, LIT_TURN_SCALE, 3.0);
        put_lit(c, LIT_ANGLE_LIMIT, 0.5);
        put_lit(c, LIT_THIN, 0.5);
    }

    /// The `Update` fixture: a random walk over every decision (the predictor state, the
    /// section index and flags, the section's blocked word, the air window, the sub state, the
    /// rail tilt, the thin threshold, the state's flat word, the sign of the target against the
    /// rider's row).
    fn update_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_0037_0000_0000 ^ 0x13_9a20, 0);
        c.pc = 0x0013_9a20;
        arm(c);
        c.g[A0][0] = sx(THIS);
        put32(c, THIS + STATE_RIDER, RIDER);
        let flat = pick(&mut r, &[0u32, 1]);
        put32(c, THIS, flat);
        update_pool(c);
        put32(c, GP_BASE - GP_GAME, GAMEP);
        put32(c, GAMEP + GAME_WORLD, WORLDP);
        put32(c, WORLDP + WORLD_SECTIONS, SECT);
        for (i, blocked) in [0u32, 0, 1, 0].into_iter().enumerate() {
            put32(c, SECT + i as u32 * SECTION_SIZE + SECTION_BLOCKED, blocked);
        }
        let g = rand_vec(&mut r);
        put_vec(c, GRAVITY_STEP, g);

        // The rider.
        let up = rand_vec(&mut r);
        put_vec(c, RIDER + R_UP, up);
        let facing = rand_vec(&mut r);
        put_vec(c, RIDER + R_ORIENT, facing);
        let scale = pick(&mut r, &[1.0f32, 0.5, 2.0]).to_bits();
        put32(c, RIDER + R_TIME_SCALE, scale);
        put32(c, RIDER + R_SUB_OBJECT, SUBOBJ);
        let angle = pick(&mut r, &[0.0f32, 0.6, -0.7, 0.2, 0.5]).to_bits();
        put32(c, SUBOBJ + SUB_ANGLE, angle);
        put32(c, RIDER + R_PREDICTOR, PRED);
        // Old contents the function overwrites (so every store shows).
        for off in [R_NORMAL_COPY, R_GRAVITY, R_POS, R_VEL] {
            let q = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            put_vec(c, RIDER + off, q);
        }

        // The predictor.
        let target = rand_vec(&mut r);
        put_vec(c, PRED + PD_TARGET, target);
        let thin = pick(&mut r, &[0.1f32, 0.9, 0.5, 0.4999]).to_bits();
        put32(c, PRED + PD_THIN, thin);
        let section = pick(&mut r, &[0u32, 1, 2, 3, SECTION_SKIPPED, 0, 0, 1]);
        put32(c, PRED + PD_SECTION, section);
        let flags = pick(&mut r, &[0xffffu32, 0, 8, 0xc, 4, 8, 8, 0x18]);
        c.bus.write16(PRED + PD_FLAGS, flags as u16);
        let total = pick(&mut r, &[1.0f32, 0.05, 0.5, 0.2]).to_bits();
        put32(c, PRED + PD_TOTAL, total);
        let elapsed = pick(&mut r, &[0.0f32, 0.04, 0.25, 0.15]).to_bits();
        put32(c, PRED + PD_ELAPSED, elapsed);
        let state = pick(&mut r, &[1u32, 3, 0, 2, 1, 3, 1, 3]);
        put32(c, PRED + PD_STATE, state);

        // The sub-state script.
        for i in 0..8u32 {
            let sub = pick(&mut r, &[5u32, 5, 0, 1, 2, 5, 3, 5]);
            put32(c, SCRIPT + K_SUB * 0x40 + 4 + 4 * i, sub);
        }
        put32(c, REC + 0x40, 0);
        stale_vbase(c, seed, THIS + STATE_RIDER);
    }

    /// Odd seeds: the `_vb$6cRider` word at `at` is a live typed word with wrong bytes behind it
    /// (after every raw write), so a raw read of it fails the test.
    fn stale_vbase(c: &mut Cpu, seed: u32, at: u32) {
        if seed % 2 == 1 {
            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
        }
    }

    /// Whether the run uses every seed (the coverage checks need them).
    fn full_run() -> bool {
        matches!(
            std::env::var("SSX3_DIFF_SEEDS").as_deref(),
            Err(_) | Ok("all")
        )
    }

    /// `Update`: the predictor in and out of the air states (1/3 steer, 0/2 not), the section
    /// index (the skipped type, the blocked record, flags -1/without/with bit 3), the air
    /// window left above and below the minimum (division and one-tick gain), the sub state 5
    /// with a steep and a shallow rail tilt, the other sub states, the thin and the flat board
    /// (flat word zero and not), and the target facing with and without the negation. With
    /// every seed the run asserts that each orientation call kind was reached; nothing is
    /// known to be unreachable.
    #[test]
    fn rider_air_state_update_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(
            a_rider_air_state_update,
            SEEDS,
            &update_setup,
            fakes::kernel_map,
            &[],
        );
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for target in [0x0012_5970u32, 0x0011_3648, 0x0011_fee8, 0x0011_e098] {
                assert!(h.iter().any(|k| k.0 == target), "{target:#x} not reached");
            }
            // Orientation calls: the rail (sub state 5, gravity), the flat board (another sub
            // state, gravity), the target vector kept and negated, both gains.
            assert!(
                h.contains(&(0x0012_1aa0, 1 | 5 << 4)),
                "steep rail not reached"
            );
            assert!(
                h.iter()
                    .any(|k| k.0 == 0x0012_1aa0 && k.1 < 0x100 && k.1 & 0xf == 1 && k.1 >> 4 != 5),
                "flat board not reached"
            );
            for key in [0x100u32, 0x101, 0x200, 0x201] {
                assert!(
                    h.contains(&(0x0012_1aa0, key)),
                    "orientation key {key:#x} not reached"
                );
            }
        });
    }

    /// Typed side only: above 60 Hz the one-tick turn gain is `time scale / dt` (twice the
    /// 60 Hz gain at 120 Hz); at 60 it is the executable's constant.
    #[test]
    fn rider_air_state_update_rate() {
        let gain = |hz: u32| {
            let mut c = crate::difftest::fresh();
            update_setup(&mut c, 3);
            // The path to the orientation call with the target vector and the one-tick gain:
            // a boost section in the air, the window almost used up, a thin board.
            put32(&mut c, PRED + PD_SECTION, 0);
            c.bus.write16(PRED + PD_FLAGS, 8);
            put32(&mut c, SECT + SECTION_BLOCKED, 0);
            put32(&mut c, PRED + PD_STATE, 1);
            put32(&mut c, PRED + PD_TOTAL, 1.0f32.to_bits());
            put32(&mut c, PRED + PD_ELAPSED, 0.995f32.to_bits());
            put32(&mut c, PRED + PD_THIN, 0.1f32.to_bits());
            put32(&mut c, RIDER + R_TIME_SCALE, 0.5f32.to_bits());
            for i in 0..8 {
                put32(&mut c, SCRIPT + K_SUB * 0x40 + 4 + 4 * i, 0);
            }
            tick::set_for_test(&mut c, hz);
            a_rider_air_state_update(&mut c);
            f32::from_bits(c.bus.read32(REC + 0x40))
        };
        let at60 = gain(60);
        let at120 = gain(120);
        let at240 = gain(240);
        assert!((at60 - 30.0).abs() < 1e-3, "60 Hz gain {at60}");
        assert!((at120 - 60.0).abs() < 1e-2, "120 Hz gain {at120}");
        assert!((at240 - 120.0).abs() < 1e-1, "240 Hz gain {at240}");
    }

    fn typed_cast_board_ray(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_rider_air_state_cast_board_ray(c);
        if c.pc == ra {
            c.bus.write32(OUT, c.f[0]);
        }
    }

    fn cast_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_0037_0000_0000 ^ 0x13_a7b0, 0);
        c.pc = 0x0013_a7b0;
        arm(c);
        put_lit(c, LIT_SEGMENT_RADIUS, 0.25);
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(HITDST);
        put32(c, THIS + STATE_RIDER, RIDER);
        let up = rand_vec(&mut r);
        put_vec(c, RIDER + R_UP, up);
        put32(c, RIDER + R_ORIGIN_SOURCE, SRCOBJ);
        put32(c, SRCOBJ + ORIGIN_TABLE, ORIGINS);
        c.note_block(ORIGINS, 0x20 * 3);
        let index = r.next_u32() % 3;
        put32(c, RIDER + R_ORIGIN_INDEX, index);
        for i in 0..6 {
            let q = rand_vec(&mut r);
            put_vec(c, ORIGINS + 0x10 * i, q);
        }
        let list = 0x6000 + (r.next_u32() & 0xff0);
        put32(c, RIDER + R_LIST, list);
        let extra = 0x7000 + (r.next_u32() & 0xff0);
        put32(c, RIDER + R_LIST_EXTRA, extra);
        // The hit the fake overlap query copies in, the object with and without a handler.
        for i in 0..0x20u32 {
            let w = r.next_u32();
            put32(c, HITSRC + 4 * i, w);
        }
        let has_object = r.next_u32() % 4 != 0;
        put32(c, HITSRC + H_OBJECT, if has_object { OBJ } else { 0 });
        let reach = pick(&mut r, &[-1.0f32, 0.0, 0.5, 3.0, 120.0, -0.0]);
        put32(c, HITSRC + 0x80, reach.to_bits());
        if r.next_u32() % 4 != 0 {
            put32(c, OBJ + O_HANDLER, HANDLER);
        }
        put32(c, HANDLER + HANDLER_VTABLE, VT);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VT + VT_CONTACT, delta as u16);
        put32(c, VT + VT_CONTACT + 4, FAKE_METHOD);
        put32(c, OUT, 0);
        put32(c, REC + 0x10, 0);
        put32(c, REC + 0x20, 0);
        stale_vbase(c, seed, THIS + STATE_RIDER);
    }

    /// `CastBoardRay`: the segment's start and end (recorded by the constructor fake: an axis
    /// of any sign and an origin entry 0..2), the overlap query's reach below, at and above
    /// zero, the hit with and without an object, with and without a handler, the handler's
    /// method called with its adjusted `this`; the result in `f0` (stored by the wrappers).
    #[test]
    fn rider_air_state_cast_board_ray_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(
            typed_cast_board_ray,
            400,
            &cast_setup,
            fakes::kernel_map,
            &[],
        );
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for target in [0x0032_e100u32, 0x0033_42d0] {
                assert!(h.iter().any(|k| k.0 == target), "{target:#x} not reached");
            }
        });
    }

    /// `PlayLandAnim`: the speed below, at and above the hard-landing limit, and NaN.
    #[test]
    fn rider_air_state_play_land_anim_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(
            a_rider_air_state_play_land_anim,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0037_0000_0000 ^ 0x13_a8f8, 0);
                c.pc = 0x0013_a8f8;
                arm(c);
                put_lit(c, LIT_HARD_LANDING, -2222.22216796875);
                c.g[A0][0] = sx(THIS);
                put32(c, THIS + STATE_RIDER, RIDER);
                put32(c, RIDER + R_ANIM, 0x2000 + (r.next_u32() & 0xff0));
                let old = r.next_u32() | 1;
                put32(c, RIDER + R_LANDING, old);
                let speed = pick(
                    &mut r,
                    &[
                        -3000.0f32,
                        -2222.22216796875,
                        -2222.0,
                        0.0,
                        100.0,
                        -2222.2224,
                        f32::NAN,
                    ],
                );
                c.f[12] = speed.to_bits();
                stale_vbase(c, seed, THIS + STATE_RIDER);
            },
            fakes::kernel_map,
            &[],
        );
        HITS.with(|h| {
            let h = h.borrow();
            for anim in [ANIM_SOFT_LANDING, ANIM_HARD_LANDING] {
                assert!(
                    h.contains(&(0x0031_28e8, anim)),
                    "anim {anim:#x} not reached"
                );
            }
        });
    }

    /// `LoadState`: the interface's slot 2 at a random `this` delta, answered by the oracle's
    /// fake.
    #[test]
    fn rider_air_state_load_state_boundary() {
        const IFACE: u32 = DATA + 0x1_8000;
        const IVT: u32 = DATA + 0x1_8100;
        fakes::boundary_mapped(
            a_rider_air_state_load_state,
            60,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0037_0000_0000 ^ 0x13_ace8, 0);
                c.pc = 0x0013_ace8;
                put32(c, IFACE, IVT);
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(IVT + 0x10, delta as u16);
                put32(c, IVT + 0x14, FAKE_METHOD);
                c.g[A0][0] = sx(DATA + 0x1_8200 + (r.next_u32() & 0xff0));
                c.g[A1][0] = sx(IFACE);
            },
            fakes::kernel_map,
            &[],
        );
    }

    const RAIL: u32 = DATA + 0x1_9000;
    const RAIL_RIDER: u32 = DATA + 0x1_9400;

    fn enter_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_0037_0000_0000 ^ 0x13_ad20, 0);
        c.pc = 0x0013_ad20;
        arm(c);
        put_lit(c, LIT_RAIL_SLEW, 0.05);
        c.g[A0][0] = sx(RAIL);
        // Old contents the function overwrites (so every store shows), the position last.
        for off in (0x10..0x48).step_by(4) {
            let v = r.next_u32() | 1;
            put32(c, RAIL + off, v);
        }
        put32(c, RAIL + RS_RIDER, RAIL_RIDER);
        for off in (0x1f0..0x270).step_by(4) {
            let v = r.next_u32() | 1;
            put32(c, RAIL_RIDER + off, v);
        }
        for off in [0x2dc, 0x20c, 0x254] {
            let v = r.next_u32() | 1;
            put32(c, RAIL_RIDER + off, v);
        }
        let pos = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
        put_vec(c, RAIL_RIDER + R_POS, pos);
        stale_vbase(c, seed, RAIL + RS_RIDER);
    }

    /// `Enter`: every store (the fixture fills the words with nonzero values first) and the
    /// position copy; the slew step at 60 Hz is the pool's bits.
    #[test]
    fn rider_railslide_state_enter_boundary() {
        fakes::boundary_mapped(
            a_rider_railslide_state_enter,
            60,
            &enter_setup,
            fakes::kernel_map,
            &[],
        );
    }

    /// Typed side only: the slew step is the pool's `0.05` at 60 Hz and scaled by `60 / rate`
    /// off 60 Hz.
    #[test]
    fn rider_railslide_state_enter_rate() {
        let step = |hz: u32| {
            let mut c = crate::difftest::fresh();
            enter_setup(&mut c, 5);
            tick::set_for_test(&mut c, hz);
            a_rider_railslide_state_enter(&mut c);
            f32::from_bits(c.bus.read32(RAIL_RIDER + 0x260))
        };
        assert_eq!(step(60), 0.05f32);
        assert_eq!(step(120), 0.05f32 * 0.5);
        assert_eq!(step(240), 0.05f32 * 0.25);
    }
}
