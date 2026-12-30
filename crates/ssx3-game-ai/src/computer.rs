//! `src/ai/computer.cpp` (`ComputerActorRider`, the rider AI), native (`docs/plans/single-loop.md`,
//! cluster n7, list `list-n7-ai-computer-1`): the steering angle, the cruise thinking step, the
//! control-input dispatcher by sub-state, the spin thinking step and the `Init_2` forwarder.
//!
//! The rider's named fields go through the typed `Rider` (`read_rider`/`with_rider`), the AI
//! actor's own fields (`+0xdf0`) through `ComputerFields` (`read_computer_fields`/
//! `with_computer_fields`), the rider pointer at `+0x18` (the ground motion's `_vb$6cRider`)
//! through `ssx3_game_base::vbase`. The position and velocity quads the motion object's virtual
//! getters answer by address are read from the typed `Rider` when they are its fields. The
//! cruise logic's jump descriptor at `+0xf44` (a member pointer, past `ComputerFields`) stays raw,
//! through the named offsets below (every offset is relative to the object named in its
//! comment). Calls into code that is still
//! register-level (the marker finders, the crouch handlers, the sub-state think steps, the maths
//! library, the motion object's virtual methods) stay `gcall`s by address, so the call logs match
//! the old bodies'; the float arguments the old bodies set (`f12`) are set where they set them and
//! left alone where they did not (the boundary oracle compares `f12` and `f13` at every call).
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order, the VU0 macro code
//! (the dot products, the normalisations through `rsqrt`, the cross product, the length) through
//! [`VuF32`] lane by lane in the old instruction order.
//!
//! Tick rate (`ssx3_game_base::tick`): the spin step keeps the two conversions the hand-written
//! port had: the "give the spin up" limit is `ticks_from_frames60(30)` and the trick pick runs
//! once per 60 Hz frame of the AI (`frame60_due`). Both are exact at 60.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames (except the buffers the
//! cruise step hands to register-level callees), VU0 register and accumulator leftovers, FCC
//! leftovers, `f12` and the other scratch registers the old bodies left behind (callers read only
//! `f0` of the steering angle), and the stale `a1`..`a3` of calls whose callee does not take
//! them. A callee's `v0` is taken as its low 32 bits (the old bodies compared the whole register;
//! every callee here answers a sign-extended `int`/`bool`).

use crate::abi::{arg, set_fret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, Vec4, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_computer_fields, with_computer_fields};
use ssx3_game_base::race::{Ai, GameModule, read_air_predictor, read_rider, with_rider};
use ssx3_game_base::tick;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ----------------------------------------------------

/// `int ComputerActorRider_FindSpeedMarker(rider, float *dist, int *out)` (0x10bb18).
const FIND_SPEED_MARKER: u32 = 0x0010_bb18;
/// `int ComputerActorRider_FindBoardPressMarker(rider, int *out)` (0x10bbf8).
const FIND_BOARD_PRESS_MARKER: u32 = 0x0010_bbf8;
/// `int ComputerActorRider_FindJumpMarker(rider, float *dist, five out pointers)` (0x10b980).
const FIND_JUMP_MARKER: u32 = 0x0010_b980;
/// `int ComputerActorRider_SelectTargetRider(rider, int *out)` (0x10bd10).
const SELECT_TARGET_RIDER: u32 = 0x0010_bd10;
/// The think steps by sub-state (`ComputerActorRider_Think*(rider, input)`).
const THINK_CRUISE: u32 = 0x0010_a960;
const THINK_BOARD_PRESS: u32 = 0x0010_ad78;
const THINK_PREWIND: u32 = 0x0010_aa70;
const THINK_NATURAL_AIR: u32 = 0x0010_b590;
const THINK_SPIN: u32 = 0x0010_b250;
const THINK_GATE: u32 = 0x0010_b790;
const THINK_RAILSLIDE: u32 = 0x0010_aed8;
const THINK_WIPEOUT: u32 = 0x0010_b750;
/// `ComputerActorRider_UpdateSpinPlan(ai, float height in f12)` (0x10b0e8).
const UPDATE_SPIN_PLAN: u32 = 0x0010_b0e8;
/// `u32 RandU()` (0x317810).
const RAND_U: u32 = 0x0031_7810;
/// `Math_Atan(x in f12)` (0x31c228): `f0` out.
const MATH_ATAN: u32 = 0x0031_c228;

// --- Guest data. ---------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals and `.lit4` constants are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The application object, at `gp - 0x848` (`+0x84` is its `GameModule`).
const APP_PTR: u32 = GP_BASE - 0x848;
/// The motion basis the steering falls back to when the rider's own up vector points down
/// (`0x500000 - 0xea0`).
const WORLD_UP_2: u32 = 0x004f_f160;
/// The jump descriptors the cruise step copies into the rider (`0x440000 - 0x30e0`): 8 bytes each
/// at `+0` (the bounce jump), `+0x10` (the default) and `+0x18` (the selected rider's).
const JUMP_DESCRIPTORS: u32 = 0x0043_cf20;
const JUMP_DESC_BOUNCE: u32 = 0x00;
const JUMP_DESC_DEFAULT: u32 = 0x10;
const JUMP_DESC_SELECTED: u32 = 0x18;

// --- Field offsets (`docs/investigation/structs/rider.md`, the AI actor layout). -----------------

/// The AI actor (`ComputerActorRider`, the `rider`/`ai` argument of the functions here): the rider
/// object it drives, at `+0x18` (the ground motion's `_vb$6cRider` word, read through `vbase`;
/// the steering code calls it the model).
const AI_RIDER: u32 = 0x18;
const R_MODEL: u32 = AI_RIDER;
/// The rider's `position` and `velocity` quads (`Rider_GetPosition` / `Rider_GetVelocity`
/// answer their addresses).
const R_POSITION: u32 = 0x110;
const R_VELOCITY: u32 = 0x1e0;
/// The control block `ControlInput` the AI fills: `input + 0` holds the packed steering at bits
/// 20..25 (cruise) / 24..29 (spin) and flag bits, `input + 4` the steering byte at bits 6..11
/// (written as `(int)(angle * 31) << 6`) and the crouch bits below it.
const IN_FLAGS: u32 = 0x0;
const IN_STEER: u32 = 0x4;
/// The rival rider's path interface (an object inside the rider: vtable pointer at its first
/// word; slot at byte `+0x40` is `{ short delta; short; fn }`).
const R_PATH_IFACE: u32 = 0x6c0;
/// The 8-byte jump descriptor the cruise step fills (`cruiseLogic`, `+0xf44`: no typed field).
const R_JUMP_DESC: u32 = 0xf44;
/// The motion object inside the rider object (`rider->+0x18`; its vtable pointer at its first
/// word); the rider's named fields go through the typed `Rider`.
const M_MOTION: u32 = 0x6c0;
/// The motion object's virtual methods: the slot number (byte offset in the vtable divided by 8,
/// each slot is `{ short delta; short; fn }`, as `gvcall` takes it): the forward vector (`+0x10`)
/// and the motion basis vector (`+0x28`); both answer a pointer to a quad.
const SLOT_FORWARD: u32 = 2;
const SLOT_BASIS: u32 = 5;
/// The rival path interface's "jump is on" method (`+0x40` of its vtable).
const SLOT_PATH_JUMP: u32 = 8;
/// The application's game module pointer.
const APP_GAME_MODULE: u32 = 0x84;

/// The key of the once-per-60 Hz-frame trick pick (`tick::frame60_due`): the trick field's address.
const AI_TRICK_KEY: u32 = 0xe0c;
/// The AI gives up a spin it holds more than 30 60 Hz frames while more than 15 units above the
/// ground.
const GIVE_UP_FRAMES: u32 = 30;
/// The input flag "give the spin up".
const IN_GIVE_UP: u32 = 0x1000;

// --- Helpers. ------------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// Where the own fields of the AI actor (a `ComputerRider`) start.
fn own(ai: u32) -> u32 {
    ai.wrapping_add(OWN_FIELDS)
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// An FPU constant.
fn fc(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

/// A VU result as an FPU value (the bits move through `cfc2` / `mtc1`).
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

/// A quad a caller or one of the rider's virtual getters handed over by address (`lq`): the
/// typed `position` or `velocity` of the rider at `rider` when it is one of them (at a 16-byte
/// aligned address, where `lq` reads exactly the field), else the guest quad through a window
/// (a caller's stack vector, or a typed object the getter answered into).
fn rider_quad_at(c: &mut Cpu, rider: u32, at: u32) -> V4 {
    if at & 0xf == 0 {
        if at == rider.wrapping_add(R_POSITION) {
            return lanes(read_rider(c, rider, |x| x.position));
        }
        if at == rider.wrapping_add(R_VELOCITY) {
            return lanes(read_rider(c, rider, |x| x.velocity));
        }
    }
    c.peek_at(&[at], |c| rdq(c, at))
}

/// `vsub.xyzw`.
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `sqrt(dot(a, a))` through the VU's `sqrt` (Q).
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
}

/// `a * rsqrt(dot(a, a))`: `rsqrt` (Q = `vf0.w / sqrt(x)`) then `vmul` by Q on all four lanes.
fn vnormalize(a: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(a, a));
    vscale(a, q)
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`) and `w = w - w`: the cross product `a x b`.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The 6-bit steering field of `x`: `(int)x & 0x3f` (`cvt.w.s` truncates toward zero).
fn steer_bits(x: FpuF32) -> u32 {
    x.to_i32() as u32 & 0x3f
}

// --- ComputeSteer. -------------------------------------------------------------------------------

/// `float ComputerActorRider_ComputeSteer(Rider* rider /*a0*/, const Vec4* velocity /*a1*/)`
/// (0x100348): the steering angle between the part of `velocity` (relative to the motion basis,
/// flattened in z) that is perpendicular to the rider's up axis and the motion's forward /
/// side axes, then scaled by 2 pi and clamped to `0.98` with its sign kept (0 inside the dead
/// zone).
///
/// The two virtual methods are slots `+0x10` (forward) and `+0x28` (basis) of the motion object at
/// `rider->+0x18 + 0x6c0`; each answers a pointer to a quad. The result is in `f0`.
pub fn computer_actor_rider_compute_steer(c: &mut Cpu, rider: u32, velocity: u32) -> R<FpuF32> {
    compute_steer(c, rider, Velocity::Guest(velocity))
}

/// `ComputeSteer` with the velocity as an owned value (what `GetSteerTarget` answered), for typed
/// callers: the same two virtual calls and `Math_Atan` call, in the same order, with no guest
/// vector in between.
pub fn computer_actor_rider_compute_steer_value(
    c: &mut Cpu,
    rider: u32,
    velocity: Vec4,
) -> R<FpuF32> {
    let v = [velocity.x, velocity.y, velocity.z, velocity.w];
    compute_steer(c, rider, Velocity::Value(v))
}

/// Where `ComputeSteer` takes the velocity from: a guest vector (read after the first two virtual
/// calls, as the old body did) or an owned value.
enum Velocity {
    Guest(u32),
    Value(V4),
}

fn compute_steer(c: &mut Cpu, rider: u32, velocity: Velocity) -> R<FpuF32> {
    // The up axis: the rider object's, or the world's when its z is not positive.
    let model = vbase(c, rider + R_MODEL);
    let mut up = lanes(read_rider(c, model, |x| x.matrix[2]));
    if FpuF32(up[2].0).le(FpuF32::ZERO) {
        up = rdq(c, WORLD_UP_2);
    }

    // Forward vector and the side axis (forward x up, w cleared).
    let model = vbase(c, rider + R_MODEL);
    let forward_ptr = gvcall(c, model.wrapping_add(M_MOTION), 0, SLOT_FORWARD, &[])?;
    let forward = rider_quad_at(c, model, forward_ptr);
    let side = vcross(forward, up);

    // The motion basis; the velocity relative to it, flattened (z = 0), normalised.
    let model = vbase(c, rider + R_MODEL);
    let basis_ptr = gvcall(c, model.wrapping_add(M_MOTION), 0, SLOT_BASIS, &[])?;
    let guest = matches!(velocity, Velocity::Guest(_));
    let v = match velocity {
        Velocity::Guest(at) => rider_quad_at(c, model, at),
        Velocity::Value(v) => v,
    };
    let basis = rider_quad_at(c, model, basis_ptr);
    let mut rel = vsub(v, basis);
    rel[2] = VuF32::ZERO;
    let rel = vnormalize(rel);

    // Remove the up component, normalise again.
    let along_up = vdot(rel, up);
    let flat = vsub(rel, vscale(up, along_up));
    let dir = vnormalize(flat);

    // f20 = dir . forward, f21 = dir . side.
    let f20 = fp(vdot(dir, forward));
    let f21 = fp(vdot(dir, side));

    let angle = if f20.eq_s(FpuF32::ZERO) {
        // Degenerate: 0 or plus / minus pi/2.
        if f21.eq_s(FpuF32::ZERO) {
            f21
        } else if FpuF32::ZERO.le(f21) {
            lit(c, 0x7fe8)
        } else {
            lit(c, 0x7fec)
        }
    } else {
        c.f[12] = f21.div(f20).0;
        gcall(c, MATH_ATAN, NO_ARGS)?;
        let a = FpuF32(c.f[0]);
        if f20.lt(FpuF32::ZERO) {
            // Add pi on one side, subtract it on the other.
            if FpuF32::ZERO.lt(f21) {
                a + lit(c, 0x7fe4)
            } else {
                a - lit(c, 0x7fe0)
            }
        } else {
            a
        }
    };

    // The old body keeps the angle in f12: register residue that register-level callers keep
    // seeing (typed callers, `Velocity::Value`, do not).
    if guest {
        c.f[12] = angle.0;
    }
    // Scale to the 0..0.98 steering range and restore the sign.
    let scale = lit(c, 0x7fdc);
    let dead_zone = lit(c, 0x7fd8);
    let scaled = angle.abs() * scale;
    if scaled.lt(dead_zone) {
        return Ok(FpuF32::ZERO);
    }
    let cap = lit(c, 0x7fd4);
    let mut out = scaled;
    if cap.lt(out) {
        out = cap;
    }
    if angle.lt(FpuF32::ZERO) {
        out = -out;
    }
    Ok(out)
}

// --- GetControlInput. ----------------------------------------------------------------------------

/// `void ComputerActorRider_GetControlInput(Rider* rider, ControlInput* in)` (0x10a768): clear
/// the 8-byte input, run the rubber band (its `f0` becomes the model's animation time scale), then
/// the think step of the rider's current sub-state (the old body's jump table at `0x456a30`: 0 cruise,
/// 1 board press, 2 prewind, 4 natural air, 5 spin, 6 gate, 7 rail slide, 8 wipeout; 3 and 9..13
/// have no step, anything above is ignored too). Only a spinning rider (sub-state 5) keeps the
/// "control taken over" word, every other state clears it.
pub fn computer_actor_rider_get_control_input(c: &mut Cpu, rider: u32, input: u32) -> R<()> {
    ssx3_game_libc::mem::call_ea_mem_set(c, input, 0, 8)?;
    crate::computer_7::call_computer_actor_rider_compute_rubber_band(c, rider)?;
    let scale = c.f[0];
    let model = vbase(c, rider + AI_RIDER);
    crate::rider_transitions::call_rider_set_anim_time_scale(c, model, scale)?;
    let model = vbase(c, rider + AI_RIDER);
    let state = crate::rider_accessors::call_get_sub_state(c, model)?;
    let think = match state {
        0 => Some(THINK_CRUISE),
        1 => Some(THINK_BOARD_PRESS),
        2 => Some(THINK_PREWIND),
        4 => Some(THINK_NATURAL_AIR),
        5 => Some(THINK_SPIN),
        6 => Some(THINK_GATE),
        7 => Some(THINK_RAILSLIDE),
        8 => Some(THINK_WIPEOUT),
        _ => None,
    };
    if let Some(f) = think {
        gcall(c, f, [rider, input])?;
    }
    if state != 5 {
        with_computer_fields(c, own(rider), |f| f.grab_end_time = 0.0);
    }
    Ok(())
}

// --- CruiseFollowPath. ---------------------------------------------------------------------------

/// Copy the 8-byte jump descriptor at `JUMP_DESCRIPTORS + off` into the rider (the old body's
/// `ldl`/`ldr` pair into an `sdl`/`sdr` pair: an unaligned doubleword copy; both addresses are
/// word aligned).
fn copy_jump_desc(c: &mut Cpu, rider: u32, off: u32) {
    let src = JUMP_DESCRIPTORS + off;
    let lo = rd32(c, src);
    let hi = rd32(c, src + 4);
    wr32(c, rider + R_JUMP_DESC, lo);
    wr32(c, rider + R_JUMP_DESC + 4, hi);
}

/// Write the steering byte of `x * 31` into bits 6..11 of `input + 4`.
fn put_steer(c: &mut Cpu, input: u32, x: FpuF32) {
    let w = rd32(c, input + IN_STEER) & 0xffff_f03f;
    let bits = steer_bits(x * fc(31.0));
    wr32(c, input + IN_STEER, w | bits << 6);
}

/// `void ComputerActorRider_CruiseFollowPath(ComputerActorRider* rider, ControlInput* in)`
/// (0x100680): the cruise thinking step. Computes the steering (the angle times 31 packed into
/// the input's flags), reacts to speed markers (crouch bits or the crouch/boost handlers), runs
/// the board-press countdown and then resolves the jump state through the rival's path
/// interface.
///
/// The callees fill and read 0x30 bytes of lent guest memory: the steer target quad at `+0`, the
/// speed marker's out word at `+0x10`, the board-press marker's at `+0x14`, the five out
/// pointers of the jump marker finder at `+0x18..+0x2c` and the selected rider's at `+0x2c`.
pub fn computer_actor_rider_cruise_follow_path(c: &mut Cpu, rider: u32, input: u32) -> R<()> {
    ssx3_game_base::scratch::lend(c, 0x30, |c, buf| cruise(c, rider, input, buf))
}

fn cruise(c: &mut Cpu, rider: u32, input: u32, buf: u32) -> R<()> {
    let out_marker = buf + 0x10;
    let out_board = buf + 0x14;
    let out_selected = buf + 0x2c;

    crate::computer_think::call_steer_target(c, buf, rider)?;
    call_computer_actor_rider_compute_steer(c, rider, buf)?;
    let steer = FpuF32(c.f[0]);

    // Pack the steering angle (6 bits) into the input's flags.
    let flags = rd32(c, input + IN_FLAGS) & 0xfc0f_ffff;
    let bits = steer_bits(steer * fc(31.0));
    wr32(c, input + IN_FLAGS, flags | bits << 20);

    let fields = own(rider);
    let marker = c.lend_at(&[fields], |c| {
        gcall(c, FIND_SPEED_MARKER, [rider, fields, out_marker])
    })?;

    if marker != 0 {
        // Near the marker: crouch when it is close, crouch/boost when it is far ahead.
        let dist = FpuF32::from_f32(read_computer_fields(c, fields, |f| f.desired_speed));
        let k = lit(c, 0x7fcc);
        let model = vbase(c, rider + R_MODEL);
        let length = fp(vlength(lanes(read_rider(c, model, |x| x.velocity))));
        let target = rd32(c, out_marker);
        if (dist + k).lt(length) {
            if target != 0 {
                // Crouch: clear the steering byte and set the low crouch bits.
                let w = rd32(c, input + IN_STEER) & 0xffff_ffc0 | 0x1f;
                wr32(c, input + IN_STEER, w);
            }
        } else if length.lt(dist - k) {
            if target == 0 {
                crate::race_state::call_computer_actor_rider_set_cruise_crouch(c, rider, input)?;
            } else {
                crate::computer_6::call_computer_actor_rider_crouch_and_boost(c, rider, input)?;
            }
        }
    } else {
        let found = gcall(c, FIND_BOARD_PRESS_MARKER, [rider, out_board])?;
        let out = rd32(c, out_board);
        if found != 0 {
            // Board-press marker: 60 frames of opposite steering.
            let side = if out == 0 { FpuF32::ONE } else { -FpuF32::ONE };
            let press = read_computer_fields(c, fields, |f| f.board_press_timer) as u32;
            if press == 0 {
                put_steer(c, input, -side);
                with_computer_fields(c, fields, |f| f.board_press_timer = 0x3c);
            } else if (press as i32) > 0 {
                let left = press.wrapping_sub(1);
                with_computer_fields(c, fields, |f| f.board_press_timer = left as i32);
                if (left as i32) <= 0 {
                    with_computer_fields(c, fields, |f| f.board_press_timer = -1);
                }
                put_steer(c, input, -side);
            } else {
                put_steer(c, input, side);
            }
        } else {
            // No board press: drop the counter and crouch when the marker distance is outside the
            // model's two thresholds.
            with_computer_fields(c, fields, |f| f.board_press_timer = 0);
            let model = vbase(c, rider + R_MODEL);
            let min_near = lit(c, 0x7fc8);
            let near = FpuF32::from_f32(read_rider(c, model, |x| x.boost_power_bar));
            if min_near.le(near) {
                let far = FpuF32::from_f32(read_rider(c, model, |x| x.uber_timer));
                if FpuF32::ZERO.lt(far) {
                    let dist2 =
                        FpuF32::from_f32(read_computer_fields(c, fields, |f| f.rider_difficulty));
                    if fc(50.0).lt(dist2) {
                        let w = rd32(c, input + IN_FLAGS) | 0x2_0000;
                        wr32(c, input + IN_FLAGS, w);
                    }
                }
            }
            crate::race_state::call_computer_actor_rider_set_cruise_crouch(c, rider, input)?;
        }
    }

    // Jumps: look for a jump marker (five out pointers, the last three in t0..t2).
    wr32(c, out_selected, 0);
    c.g[T0][0] = sx(buf + 0x20);
    c.g[T1][0] = sx(buf + 0x24);
    c.g[T2][0] = sx(buf + 0x28);
    let jump = c.lend_at(&[fields], |c| {
        gcall(c, FIND_JUMP_MARKER, [rider, fields, buf + 0x18, buf + 0x1c])
    })?;
    if jump != 0 {
        with_computer_fields(c, fields, |f| f.target_id = -1);
        copy_jump_desc(c, rider, JUMP_DESC_BOUNCE);
        with_computer_fields(c, fields, |f| f.cruise_logic_id = 0);
        return Ok(());
    }

    let selected = gcall(c, SELECT_TARGET_RIDER, [rider, out_selected])?;
    let target = rd32(c, out_selected);
    if selected == 0 {
        return Ok(());
    }
    if target != 0 {
        copy_jump_desc(c, rider, JUMP_DESC_SELECTED);
        with_computer_fields(c, fields, |f| f.cruise_logic_id = 3);
        return Ok(());
    }
    // Ask the rival's path interface whether a jump is on.
    let app = rd32(c, APP_PTR);
    let module = rd32(c, app.wrapping_add(APP_GAME_MODULE));
    let dir = read_computer_fields(c, fields, |f| f.target_id) as u32;
    let ai = c.read_object::<GameModule, _>(module, |g| g.ai);
    let Some(rival) = c.read_object::<Ai, _>(ai, |a| a.riders.get(dir as usize).copied()) else {
        (c.hooks.fatal)(
            c,
            0x0010_0680,
            "ComputerActorRider_CruiseFollowPath: rival index past the AI's rider table",
        );
        return Err(Unwound);
    };
    let on = gvcall(c, rival.wrapping_add(R_PATH_IFACE), 0, SLOT_PATH_JUMP, &[])?;
    if on != 0 {
        return Ok(());
    }
    copy_jump_desc(c, rider, JUMP_DESC_DEFAULT);
    with_computer_fields(c, fields, |f| f.cruise_logic_id = 2);
    Ok(())
}

// --- ThinkSpin. ----------------------------------------------------------------------------------

/// `void ComputerActorRider_ThinkSpin(ComputerActorRider *ai, ControlInput *in)` (0x10b250): the
/// AI's input while spinning in the air.
///
/// While in air state 1 or 3 more than 15 units up, count the ticks (rider `+0x484`); past 30
/// frames give the spin up (input flag 0x1000). Otherwise plan the spin (`UpdateSpinPlan`), pick a
/// trick when high enough, start/stop grabs, or roll a random spin direction, and write the stick
/// (`+0xdf0` +0x48/+0x4c, scaled by 31), the trick byte and the grab flags into `in`.
///
/// Tick rate: `+0x484` counts calls of this function (once per tick per spinning AI rider), so
/// the limit is `tick::ticks_from_frames60(30)` (exact at 60). `ChooseTrick` (the uber/fitted/
/// random trick rolls) is tried once per 60 Hz frame of the AI (`tick::frame60_due` keyed by its
/// `+0xe0c`) until a trick is picked.
pub fn computer_actor_rider_think_spin(c: &mut Cpu, ai: u32, input: u32) -> R<()> {
    let rider = vbase(c, ai + AI_RIDER);
    let air = read_rider(c, rider, |x| x.air_predictor);
    let (state, total, ground) =
        read_air_predictor(c, air, |a| (a.sim_state, a.total_air_time, a.cur_air_time));
    // Air states 1 and 3 count; the height above the ground (100 when not counting).
    let counting = state == 1 || state == 3;
    let height = if counting {
        FpuF32::from_f32(total) - FpuF32::from_f32(ground)
    } else {
        fc(100.0)
    };
    if counting && fc(15.0).lt(height) {
        with_rider(c, rider, |x| {
            x.end_of_the_world_timer = x.end_of_the_world_timer.wrapping_add(1)
        });
    } else {
        with_rider(c, rider, |x| x.end_of_the_world_timer = 0);
    }

    // Held too long: give the spin up.
    let ticks = read_rider(c, rider, |x| x.end_of_the_world_timer);
    let limit = tick::ticks_from_frames60(c, GIVE_UP_FRAMES) as i64 + 1;
    if (ticks as i64) >= limit {
        with_rider(c, rider, |x| x.end_of_the_world_timer = 0);
        let w = rd32(c, input + IN_FLAGS) | IN_GIVE_UP;
        wr32(c, input + IN_FLAGS, w);
    } else {
        spin_plan(c, ai, height)?;
        write_spin_input(c, ai, input);
    }
    Ok(())
}

/// The plan part of `ThinkSpin`: update the plan, pick a trick, decide the grab, or roll a random
/// trick and grab once the plan exists. Every path ends in the input block.
fn spin_plan(c: &mut Cpu, ai: u32, height: FpuF32) -> R<()> {
    let fields = own(ai);
    if read_computer_fields(c, fields, |f| f.is_gonna_mess_up) == 0 {
        // Plan the spin; a fresh plan gets a trick height of 15.
        c.f[12] = height.0;
        gcall(c, UPDATE_SPIN_PLAN, [ai])?;
        let trick_height = FpuF32::from_f32(read_computer_fields(c, fields, |f| f.grab_end_time));
        if trick_height.le(FpuF32::ZERO) {
            with_computer_fields(c, fields, |f| f.grab_end_time = fc(15.0).to_f32());
        }
        if read_computer_fields(c, fields, |f| f.is_natural_air) != 0 {
            with_computer_fields(c, fields, |f| {
                f.grab_end_time = height.to_f32();
                f.is_natural_air = 0;
            });
            return Ok(());
        }

        // No trick yet, higher than 0.5 and below the trick height: pick one unless the
        // animation in slot 2 is of type 0x14.
        if read_computer_fields(c, fields, |f| f.grab_id) == -1
            && fc(0.5).lt(height)
            && height.lt(FpuF32::from_f32(read_computer_fields(c, fields, |f| {
                f.grab_end_time
            })))
        {
            let rider = vbase(c, ai + AI_RIDER);
            let anims = read_rider(c, rider, |x| x.rider_anim);
            let kind = ssx3_game_animation::root_rotation::call_layer_anim_entry(c, anims, 2)?;
            if kind != 0x14 {
                // One pick (its random rolls) per 60 Hz frame of this AI: a failed pick retries
                // on the next frame, not on every tick.
                if !tick::frame60_due(c, ai.wrapping_add(AI_TRICK_KEY), 0) {
                    return Ok(());
                }
                let trick =
                    crate::computer_6::call_computer_actor_rider_choose_trick(c, ai, height.0)?;
                with_computer_fields(c, fields, |f| f.grab_id = trick as i32);
                return Ok(());
            }
        }

        // A slow spin under 1 unit up: drop the trick and the grab.
        if read_computer_fields(c, fields, |f| f.to_rail) != 0 && height.lt(fc(1.0)) {
            with_computer_fields(c, fields, |f| {
                f.is_tweak = 0;
                f.grab_id = -1;
            });
            return Ok(());
        }

        // The grab window: [start + k, end - 2).
        let start = FpuF32::from_f32(read_computer_fields(c, fields, |f| f.hold_to_land_time));
        let k = lit(c, 0x7e10);
        if height.le(start + k) {
            with_computer_fields(c, fields, |f| f.is_tweak = 0);
        } else {
            let end = FpuF32::from_f32(read_computer_fields(c, fields, |f| f.grab_start_time));
            if !fc(2.0).lt(end - height) {
                return Ok(());
            }
            if read_computer_fields(c, fields, |f| f.is_uber) != 0 {
                return Ok(());
            }
            with_computer_fields(c, fields, |f| f.is_tweak = 0);
        }
        with_computer_fields(c, fields, |f| {
            f.grab_id = -1;
            f.is_uber = 0;
        });
        return Ok(());
    }

    // A plan exists: with no spin rate and no trick, roll a trick (0..14) and a grab.
    if !FpuF32::from_f32(read_computer_fields(c, fields, |f| f.flip_axis)).eq_s(FpuF32::ZERO) {
        return Ok(());
    }
    if read_computer_fields(c, fields, |f| f.grab_id) != -1 {
        return Ok(());
    }
    let roll = gcall(c, RAND_U, NO_ARGS)?;
    with_computer_fields(c, fields, |f| f.grab_id = (roll % 15) as i32);
    let grab = gcall(c, RAND_U, NO_ARGS)?;
    if grab & 1 != 0 {
        with_computer_fields(c, fields, |f| f.is_tweak = 1);
    }
    Ok(())
}

/// The input block of `ThinkSpin`: the stick (`ai + 0xdf0`) scaled by 31 into bits 24..29 of
/// `in[0]` and the low 6 bits of `in[1]`, the trick byte at `in + 2`, the grab flag 0x4000, and a
/// slow spin's flag bits in `in[1]`.
fn write_spin_input(c: &mut Cpu, ai: u32, input: u32) {
    let fields = own(ai);
    let scale = fc(31.0);
    let x = FpuF32::from_f32(read_computer_fields(c, fields, |f| f.spin_axis)) * scale;
    let w0 = rd32(c, input) & 0xc0ff_ffff;
    let w1 = rd32(c, input + 4) & 0xffff_ffc0;
    wr32(c, input, w0 | steer_bits(x) << 24);
    let y = FpuF32::from_f32(read_computer_fields(c, fields, |f| f.flip_axis)) * scale;
    wr32(c, input + 4, w1 | steer_bits(y));
    // The trick byte, then the grab flag on the word that now holds it.
    let trick = read_computer_fields(c, fields, |f| f.grab_id) as u8;
    c.sb(input + 2, trick as u64);
    let word = rd32(c, input);
    let (held, grab) = read_computer_fields(c, fields, |f| (f.is_uber, f.is_tweak));
    let word = if held != 0 || grab != 0 {
        word | 0x4000
    } else {
        word & !0x4000
    };
    wr32(c, input, word);
    // A slow spin (exactly 1) sets two flag bits of the second word and clears the bits
    // `0x3_f000` around them.
    if read_computer_fields(c, fields, |f| f.to_rail) == 1 {
        let w = rd32(c, input + 4) & 0xfffc_0fff | 0x2_1000;
        wr32(c, input + 4, w);
    }
}

// --- Init_2. -------------------------------------------------------------------------------------

/// `void ComputerActorRider_Init_2(ComputerActorRider *self)` (0x108f88): a tail wrapper around
/// `ComputerActorRider_Init` (which reads `a0` only); answers the callee's `v0`.
pub fn computer_actor_rider_init_2(c: &mut Cpu, this: u32) -> R<u32> {
    crate::computer_8::call_computer_actor_rider_init(c, this)
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Put the caller's return address back (nothing if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_computer_actor_rider_compute_steer(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_compute_steer)
}

fn e_computer_actor_rider_compute_steer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(computer_actor_rider_compute_steer(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_computer_actor_rider_cruise_follow_path(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_cruise_follow_path)
}

fn e_computer_actor_rider_cruise_follow_path(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_cruise_follow_path(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_get_control_input(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_get_control_input)
}

fn e_computer_actor_rider_get_control_input(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_get_control_input(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_think_spin(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_think_spin)
}

fn e_computer_actor_rider_think_spin(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_think_spin(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_init_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = computer_actor_rider_init_2(c, arg(c, 0)) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// ComputerActorRider_ComputeSteer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_compute_steer(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00100348;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_compute_steer)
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
        let r = computer_actor_rider_compute_steer(c, x0, x1);
        if let Ok(v) = r {
            set_fret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_CruiseFollowPath called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_cruise_follow_path(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00100680;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_cruise_follow_path)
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
        let r = computer_actor_rider_cruise_follow_path(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_0348,
        a_computer_actor_rider_compute_steer,
        "ComputerActorRider_ComputeSteer",
    ),
    (
        0x0010_0680,
        a_computer_actor_rider_cruise_follow_path,
        "ComputerActorRider_CruiseFollowPath",
    ),
    (
        0x0010_8f88,
        a_computer_actor_rider_init_2,
        "ComputerActorRider_Init_2",
    ),
    (
        0x0010_a768,
        a_computer_actor_rider_get_control_input,
        "ComputerActorRider_GetControlInput",
    ),
    (
        0x0010_b250,
        a_computer_actor_rider_think_spin,
        "ComputerActorRider_ThinkSpin",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The own fields of the AI actor the fixtures write raw (offsets from the actor).
    const R_DIR: u32 = 0xe70;
    const R_MARKER_DIST: u32 = 0xdf0;
    const R_MARKER_DIST2: u32 = 0xdf8;
    const R_BOARD_PRESS: u32 = 0xe40;
    const AI_TRICK_STICK: u32 = 0xdf0;
    const AI_TRICK: u32 = 0xe0c;
    const AI_PLAN_READY: u32 = 0xe14;
    const AI_PLAN_RESET: u32 = 0xe18;
    const AI_SLOW_SPIN: u32 = 0xe20;
    const AI_GRAB_HELD: u32 = 0xe24;
    const AI_GRAB: u32 = 0xe28;
    const AI_GRAB_START: u32 = 0xe2c;
    const AI_GRAB_END: u32 = 0xe30;
    const AI_TRICK_HEIGHT: u32 = 0xe34;
    const AI_SPIN_RATE: u32 = 0xe3c;
    const STICK_X: u32 = 0x48;
    const STICK_Y: u32 = 0x4c;

    /// The air predictor's state, height (`total_air_time`) and ground below (`cur_air_time`).
    const AIR_STATE: u32 = 0xac;
    const AIR_HEIGHT: u32 = 0x98;
    const AIR_GROUND: u32 = 0xa0;

    const RIDER_ANIMS: u32 = 0x784;

    const RIDER_SPIN_TICKS: u32 = 0x484;

    const RIDER_AIR: u32 = 0x788;

    const M_NEAR: u32 = 0x2f8;

    const M_FAR: u32 = 0x2f0;

    const M_MARKER: u32 = 0x1e0;

    const M_UP: u32 = 0x1c0;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, fill, put_vec};

    const SEEDS: u32 = 400;
    /// The gate word of this unit's fakes (the real bodies run when it is off) and the words
    /// where the wrappers store `f0` and `v0`; the call counters of the fakes.
    const GATE: u32 = DATA + 0x6010;
    const MAGIC: u32 = 0x5e07_0001;
    const RESF: u32 = DATA + 0x6014;
    const RES: u32 = DATA + 0x6018;
    const CNT: u32 = DATA + 0x6040;
    /// Fixture data (`DATA + 0x10000..0x40000`): the answers the fakes give.
    const ANS: u32 = DATA + 0x30000;
    const A_SPEED_V0: u32 = ANS;
    const A_SPEED_OUT: u32 = ANS + 4;
    const A_BOARD_V0: u32 = ANS + 8;
    const A_BOARD_OUT: u32 = ANS + 12;
    const A_JUMP_V0: u32 = ANS + 16;
    const A_SEL_V0: u32 = ANS + 20;
    const A_SEL_OUT: u32 = ANS + 24;
    const A_PATH_V0: u32 = ANS + 28;
    const A_SUBSTATE: u32 = ANS + 32;
    const A_RUBBER: u32 = ANS + 36;
    const A_INIT_V0: u32 = ANS + 40;
    const A_ANIM_TYPE: u32 = ANS + 44;
    const A_CHOOSE: u32 = ANS + 48;
    /// Tables the fakes index by their call counter: the rand answers, the steering answers and
    /// the pointers of the motion object's two methods.
    const T_RAND: u32 = ANS + 0x40;
    const T_STEER: u32 = ANS + 0x60;
    const T_QUADP: u32 = ANS + 0x80;
    /// The objects.
    const F: u32 = DATA + 0x10000;
    const RIDER: u32 = F;
    const MODEL: u32 = F + 0x1000;
    const INPUT: u32 = F + 0x2000;
    const VT: u32 = F + 0x2100;
    const QUADS: u32 = F + 0x2200;
    const VEL: u32 = F + 0x2300;
    const AIMGR: u32 = F + 0x2800;
    const HOLDER: u32 = F + 0x2900;
    const ARRAY: u32 = F + 0x2a00;
    const RIVAL: u32 = F + 0x2c00;
    const RIVAL_VT: u32 = F + 0x3600;
    const AI: u32 = F + 0x4000;
    const AI_RIDER_OBJ: u32 = F + 0x5000;
    const AIR: u32 = F + 0x6000;
    const ANIM_SET: u32 = F + 0x6200;
    const SPIN_INPUT: u32 = F + 0x6300;
    /// Guest functions with an override slot, used as the targets of the virtual methods.
    const QUAD_FN: u32 = 0x0015_f680;
    const PATH_FN: u32 = 0x0010_bc98;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i].to_bits()
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 6 == 0 {
            r.edge_f32()
        } else {
            pickf(
                r,
                &[
                    0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 0.25, 3.5, 300.0, 0.0078125, 127.0,
                ],
            )
        }
    }

    fn put_lit(c: &mut Cpu, off: u32, v: u32) {
        put32(c, GAME_GP - off, v);
    }

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RESF, v);
            }
        };
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the stack
    /// window zeroed (words the old body reads but never writes), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0000 ^ entry as u64, 0);
                c.pc = entry;
                for a in (STACK - 0x400..STACK).step_by(4) {
                    c.bus.write32(a, 0);
                }
                c.bus.write64(RES, 0);
                c.bus.write32(RESF, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ---------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    /// The next call index of fake counter `k`.
    fn next_call(c: &mut Cpu, k: u32) -> u32 {
        let n = c.bus.read32(CNT + 4 * k);
        c.bus.write32(CNT + 4 * k, n + 1);
        n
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

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
                for k in 0..8 {
                    c.bus.write32(CNT + 4 * k, 0);
                }
            }
        };
    }

    gated_fakes! {
        fake_quad s01 OVERRIDE_0015F680 f_0015f680__generated |c| {
            let n = next_call(c, 0);
            let p = c.bus.read32(T_QUADP + 4 * (n % 2));
            answer(c, p)
        };
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let x = FpuF32(c.f[12]);
            answer_f(c, (x * fc(0.5) + fc(0.25)).0)
        };
        fake_steer_target s00 OVERRIDE_00100610 f_00100610__generated |c| answer(c, 0);
        fake_compute_steer s00 OVERRIDE_00100348 f_00100348__generated |c| {
            let n = next_call(c, 1);
            let v = c.bus.read32(T_STEER + 4 * (n % 4));
            answer_f(c, v)
        };
        fake_find_speed s00 OVERRIDE_0010BB18 f_0010bb18__generated |c| {
            let out = c.g[A2][0] as u32;
            let v = c.bus.read32(A_SPEED_OUT);
            c.bus.write32(out, v);
            let r = c.bus.read32(A_SPEED_V0);
            answer(c, r)
        };
        fake_crouch_boost s00 OVERRIDE_0010C140 f_0010c140__generated |c| answer(c, 0);
        fake_set_crouch s00 OVERRIDE_0010C0A8 f_0010c0a8__generated |c| answer(c, 0);
        fake_board s00 OVERRIDE_0010BBF8 f_0010bbf8__generated |c| {
            let out = c.g[A1][0] as u32;
            let v = c.bus.read32(A_BOARD_OUT);
            c.bus.write32(out, v);
            let r = c.bus.read32(A_BOARD_V0);
            answer(c, r)
        };
        fake_jump s00 OVERRIDE_0010B980 f_0010b980__generated |c| {
            let r = c.bus.read32(A_JUMP_V0);
            answer(c, r)
        };
        fake_select s00 OVERRIDE_0010BD10 f_0010bd10__generated |c| {
            let out = c.g[A1][0] as u32;
            let v = c.bus.read32(A_SEL_OUT);
            c.bus.write32(out, v);
            let r = c.bus.read32(A_SEL_V0);
            answer(c, r)
        };
        fake_path s00 OVERRIDE_0010BC98 f_0010bc98__generated |c| {
            let r = c.bus.read32(A_PATH_V0);
            answer(c, r)
        };
        fake_memset s14 OVERRIDE_003E6448 f_003e6448__generated |c| answer(c, 0);
        fake_rubber s00 OVERRIDE_0010DEF0 f_0010def0__generated |c| {
            let v = c.bus.read32(A_RUBBER);
            answer_f(c, v)
        };
        fake_anim_scale s00 OVERRIDE_00120090 f_00120090__generated |c| answer(c, 0);
        fake_substate s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let v = c.bus.read32(A_SUBSTATE);
            answer(c, v)
        };
        fake_think_cruise s00 OVERRIDE_0010A960 f_0010a960__generated |c| answer(c, 0);
        fake_think_board s00 OVERRIDE_0010AD78 f_0010ad78__generated |c| answer(c, 0);
        fake_think_prewind s00 OVERRIDE_0010AA70 f_0010aa70__generated |c| answer(c, 0);
        fake_think_air s00 OVERRIDE_0010B590 f_0010b590__generated |c| answer(c, 0);
        fake_think_spin s00 OVERRIDE_0010B250 f_0010b250__generated |c| answer(c, 0);
        fake_think_gate s00 OVERRIDE_0010B790 f_0010b790__generated |c| answer(c, 0);
        fake_think_rail s00 OVERRIDE_0010AED8 f_0010aed8__generated |c| answer(c, 0);
        fake_think_wipeout s00 OVERRIDE_0010B750 f_0010b750__generated |c| answer(c, 0);
        fake_update_plan s00 OVERRIDE_0010B0E8 f_0010b0e8__generated |c| answer(c, 0);
        fake_choose s00 OVERRIDE_0010CAD8 f_0010cad8__generated |c| {
            let r = c.bus.read32(A_CHOOSE);
            answer(c, r)
        };
        fake_anim_type s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            let r = c.bus.read32(A_ANIM_TYPE);
            answer(c, r)
        };
        fake_rand s10 OVERRIDE_00317810 f_00317810__generated |c| {
            let n = next_call(c, 2);
            let r = c.bus.read32(T_RAND + 4 * (n % 4));
            answer(c, r)
        };
        fake_init s00 OVERRIDE_00108E88 f_00108e88__generated |c| {
            let r = c.bus.read32(A_INIT_V0);
            answer(c, r)
        };
    }

    // --- ComputeSteer. -----------------------------------------------------------------------------

    /// The rider object at `RIDER + 0x18` with the motion object's vtable (both slots at a random
    /// `this` delta point at the faked method), the method answers (forward, basis) in `QUADS` and
    /// the velocity at `VEL`.
    ///
    /// Modes: continuous random vectors; structured axes (up = z, forward = x or y, the velocity in
    /// the x/y plane at picked multiples, so f20 / f21 are zero, positive or negative, the
    /// arctangent fake lands in the dead zone or past the clamp and the up vector points up, level
    /// or down); edge-case lanes.
    ///
    /// Seeds 1 and 3 (mod 4) answer the getters with the rider's own `position` / `velocity`
    /// (the method answers, or the velocity argument, copied there) and adopt the rider and the
    /// `_vb$6cRider` word as live typed objects with wrong bytes behind them (after every raw
    /// write): the typed field reads.
    fn steer_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        fill(c, r, RIDER, 0x400);
        fill(c, r, MODEL, 0x200);
        put32(c, RIDER + R_MODEL, MODEL);
        put32(c, MODEL + M_MOTION, VT);
        for off in [0x10u32, 0x28] {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(VT + off, delta as u16);
            put32(c, VT + off + 4, QUAD_FN);
        }
        put32(c, T_QUADP, QUADS);
        put32(c, T_QUADP + 4, QUADS + 0x10);
        let axis = [0.0f32, 5.0, -5.0, 10.0, -10.0, 15.0, -15.0];
        match r.next_u32() % 4 {
            0 => {
                for a in [MODEL + M_UP, WORLD_UP_2, QUADS, QUADS + 0x10, VEL] {
                    let v = [r.f32(50.0), r.f32(50.0), r.f32(50.0), r.f32(50.0)];
                    put_vec(c, a, v);
                }
            }
            3 => {
                for a in [MODEL + M_UP, WORLD_UP_2, QUADS, QUADS + 0x10, VEL] {
                    let v = [rf(r), rf(r), rf(r), rf(r)];
                    put_vec(c, a, v);
                }
            }
            _ => {
                let uz = pickf(r, &[1.0, 0.0, -1.0, 2.0]);
                put_vec(c, MODEL + M_UP, [0, 0, uz, 0]);
                put_vec(c, WORLD_UP_2, [0, 0, 1.0f32.to_bits(), 0]);
                let fwd = if r.next_u32() & 1 == 0 {
                    [1.0f32.to_bits(), 0, 0, 0]
                } else {
                    [0, 1.0f32.to_bits(), 0, 0]
                };
                put_vec(c, QUADS, fwd);
                put_vec(c, QUADS + 0x10, [0, 0, 0, 0]);
                let z = pickf(r, &[0.0, 1.0, 3.0]);
                let v = [pickf(r, &axis), pickf(r, &axis), z, 0];
                put_vec(c, VEL, v);
            }
        }
        // The real constants most of the time (the pi/2 values, the 2 pi scale, the dead zone and
        // the clamp), otherwise random edge values.
        let real: [(u32, u32); 7] = [
            (0x7fec, 0xbfc9_0fdb),
            (0x7fe8, 0x3fc9_0fdb),
            (0x7fe4, 0x4049_0fdb),
            (0x7fe0, 0x4049_0fdb),
            (0x7fdc, 0x40c9_453e),
            (0x7fd8, 0x3ca3_d70a),
            (0x7fd4, 0x3f7a_e148),
        ];
        let wild = r.next_u32() % 5 == 0;
        for (off, bits) in real {
            let v = if wild { rf(r) } else { bits };
            put_lit(c, off, v);
        }
        let mut velocity = VEL;
        match seed % 4 {
            1 => {
                copy_quad(c, QUADS, MODEL + 0x110);
                copy_quad(c, QUADS + 0x10, MODEL + 0x1e0);
                put32(c, T_QUADP, MODEL + 0x110);
                put32(c, T_QUADP + 4, MODEL + 0x1e0);
            }
            3 => {
                copy_quad(c, QUADS, MODEL + 0x110);
                copy_quad(c, VEL, MODEL + 0x1e0);
                put32(c, T_QUADP, MODEL + 0x110);
                velocity = MODEL + 0x1e0;
            }
            _ => {}
        }
        if seed % 2 == 1 {
            adopt_typed(c);
        }
        args(c, &[RIDER, velocity]);
    }

    /// Copy a quad (fixture data, before any adoption).
    fn copy_quad(c: &mut Cpu, from: u32, to: u32) {
        let q = c.bus.read128(from);
        c.bus.write128(to, q);
    }

    /// The actor's `_vb$6cRider` word and the rider it names (`MODEL`) as live typed objects with
    /// wrong bytes behind them: after every raw write of the fixture.
    fn adopt_typed(c: &mut Cpu) {
        crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, RIDER + AI_RIDER);
        crate::difftest::adopt_stale::<ssx3_game_base::race::rider::Rider>(c, MODEL);
    }

    #[test]
    fn compute_steer_boundary() {
        store_f0!(t, a_computer_actor_rider_compute_steer);
        run(t, 0x0010_0348, SEEDS, &|c, r, seed| {
            steer_fixture(c, r, seed)
        });
    }

    // --- Cruise. -----------------------------------------------------------------------------------

    /// Every branch of the cruise step: the speed marker found or not, the marker's distance
    /// against the model's length (near, far, in between) with and without a target, the board-press
    /// marker (first or second sign, countdown idle / running / expiring / negative), no marker with
    /// the model's thresholds passing or not and the second distance above 50 or not, then the jump
    /// marker found, or the selected rider (with a target / the rival's path answering on or off),
    /// or none. All the marker finders are fakes answering from the fixture. Odd seeds adopt the
    /// `_vb$6cRider` word and the rider (`adopt_typed`).
    fn cruise_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        fill(c, r, RIDER, 0x400);
        fill(c, r, MODEL, 0x200);
        fill(c, r, INPUT, 4);
        fill(c, r, JUMP_DESCRIPTORS, 8);
        put32(c, RIDER + R_MODEL, MODEL);
        let dist = pickf(r, &[-200.0, -100.0, 0.0, 10.0, 100.0, 200.0, 50.0]);
        put32(c, RIDER + R_MARKER_DIST, dist);
        let dist2 = pickf(r, &[10.0, 100.0, 50.0, 51.0, 0.0]);
        put32(c, RIDER + R_MARKER_DIST2, dist2);
        let board = pick(r, &[0, 0, 5, 1, 0xffff_fffd, 0xffff_ffff, 60, 2]);
        put32(c, RIDER + R_BOARD_PRESS, board);
        let dir = pick(r, &[0, 1, 2, 3]);
        put32(c, RIDER + R_DIR, dir);
        let len = pickf(r, &[0.0, 50.0, 100.0, 200.0, 10.0]);
        put_vec(c, MODEL + M_MARKER, [len, 0, 0, 0]);
        let near = pickf(r, &[0.0, 1.0, 5.0, 0.5]);
        put32(c, MODEL + M_NEAR, near);
        let far = pickf(r, &[0.0, 0.5, 1.0, -1.0]);
        put32(c, MODEL + M_FAR, far);
        put_lit(c, 0x7fcc, 138.8889f32.to_bits());
        let min_near = pickf(r, &[0.9, 0.9, 2.0, -3.0]);
        put_lit(c, 0x7fc8, min_near);
        // The rival chain of the path query.
        put32(c, APP_PTR, AIMGR);
        put32(c, AIMGR + APP_GAME_MODULE, HOLDER);
        put32(c, HOLDER + 0xc, ARRAY);
        for i in 0..4 {
            put32(c, ARRAY + 0x28 + 4 * i, RIVAL);
        }
        put32(c, RIVAL + R_PATH_IFACE, RIVAL_VT);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(RIVAL_VT + 0x40, delta as u16);
        put32(c, RIVAL_VT + 0x44, PATH_FN);
        // The answers of the fakes.
        let some = [0u32, 1, 0x1234, 0xffff_ffff];
        let v = pick(r, &some);
        put32(c, A_SPEED_V0, v);
        let v = pick(r, &some);
        put32(c, A_SPEED_OUT, v);
        let v = pick(r, &some);
        put32(c, A_BOARD_V0, v);
        let v = pick(r, &some);
        put32(c, A_BOARD_OUT, v);
        let v = pick(r, &[0, 0, 1]);
        put32(c, A_JUMP_V0, v);
        let v = pick(r, &some);
        put32(c, A_SEL_V0, v);
        let v = pick(r, &some);
        put32(c, A_SEL_OUT, v);
        let v = pick(r, &[0, 1]);
        put32(c, A_PATH_V0, v);
        for i in 0..4 {
            let v = pickf(r, &[0.0, 0.05, -0.05, 0.12, -0.12, 0.5, 1.0, -1.0, 40.0]);
            put32(c, T_STEER + 4 * i, v);
        }
        if seed % 2 == 1 {
            adopt_typed(c);
        }
        args(c, &[RIDER, INPUT]);
    }

    #[test]
    fn cruise_follow_path_boundary() {
        run(
            a_computer_actor_rider_cruise_follow_path,
            0x0010_0680,
            1500,
            &|c, r, seed| cruise_fixture(c, r, seed),
        );
    }

    // --- GetControlInput. --------------------------------------------------------------------------

    /// Every sub-state (0..13, one past, minus one and a large one): each think step is a fake; the
    /// control-override word is random so the clear shows (and the spin state keeps it). The
    /// rubber band's `f0` reaches the time scale's `f12`.
    #[test]
    fn get_control_input_boundary() {
        run(
            a_computer_actor_rider_get_control_input,
            0x0010_a768,
            SEEDS,
            &|c, r, seed| {
                arm(c);
                fill(c, r, RIDER, 0x400);
                fill(c, r, MODEL, 0x40);
                fill(c, r, INPUT, 4);
                put32(c, RIDER + AI_RIDER, MODEL);
                // The old body's jump table (`.rodata` is zero in the test machine).
                let table = [
                    0x0010_a7d8u32,
                    0x0010_a864,
                    0x0010_a7ec,
                    0x0010_a870,
                    0x0010_a814,
                    0x0010_a83c,
                    0x0010_a800,
                    0x0010_a828,
                    0x0010_a850,
                    0x0010_a870,
                    0x0010_a870,
                    0x0010_a870,
                    0x0010_a870,
                    0x0010_a870,
                ];
                for (i, w) in table.into_iter().enumerate() {
                    put32(c, 0x0045_6a30 + 4 * i as u32, w);
                }
                let state = match seed % 20 {
                    s @ 0..=13 => s,
                    14 => 14,
                    15 => 0xffff_ffff,
                    16 => 100,
                    s => s - 17,
                };
                put32(c, A_SUBSTATE, state);
                let f = rf(r);
                put32(c, A_RUBBER, f);
                // Every other run of the 20 states: the `_vb$6cRider` word is a live typed word
                // with wrong bytes behind it (after every raw write).
                if (seed / 20) % 2 == 1 {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(
                        c,
                        RIDER + AI_RIDER,
                    );
                }
                args(c, &[RIDER, INPUT]);
            },
        );
    }

    // --- ThinkSpin. ----------------------------------------------------------------------------------

    /// The spin step: air state 1 / 3 (counting) or not, the height around the 15 and the other
    /// thresholds, the tick counter around the limit, the plan ready or not (reset, trick pick
    /// with the animation type 0x14 or not, slow spin, the grab window inside / outside, grab held,
    /// the random trick and grab roll), and the input block with every combination of the grab
    /// and slow spin words.
    fn spin_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        fill(c, r, AI, 0x400);
        fill(c, r, AI_RIDER_OBJ, 0x400);
        fill(c, r, AIR, 0x40);
        fill(c, r, SPIN_INPUT, 4);
        put32(c, AI + AI_RIDER, AI_RIDER_OBJ);
        put32(c, AI_RIDER_OBJ + RIDER_AIR, AIR);
        put32(c, AI_RIDER_OBJ + RIDER_ANIMS, ANIM_SET);
        let st = pick(r, &[1, 3, 0, 2, 4, 1, 3]);
        put32(c, AIR + AIR_STATE, st);
        let ground = pickf(r, &[0.0, 5.0, -3.0]);
        put32(c, AIR + AIR_GROUND, ground);
        let g = f32::from_bits(ground);
        let h = pickf(r, &[0.2, 0.7, 1.0, 5.0, 10.0, 17.0, 20.0, 40.0]);
        put32(c, AIR + AIR_HEIGHT, (f32::from_bits(h) + g).to_bits());
        let ticks = pick(r, &[0, 1, 29, 30, 31, 32, 0xffff_ffff, 5, 100]);
        put32(c, AI_RIDER_OBJ + RIDER_SPIN_TICKS, ticks);
        let trick = pick(r, &[0xffff_ffff, 0xffff_ffff, 0xffff_ffff, 3, 0, 14]);
        put32(c, AI + AI_TRICK, trick);
        let v = pick(r, &[0, 1, 1, 0, 2]);
        put32(c, AI + AI_PLAN_READY, v);
        let v = pick(r, &[0, 0, 1]);
        put32(c, AI + AI_PLAN_RESET, v);
        let v = pick(r, &[0, 1, 2, 1]);
        put32(c, AI + AI_SLOW_SPIN, v);
        let v = pick(r, &[0, 1]);
        put32(c, AI + AI_GRAB_HELD, v);
        let v = pick(r, &[0, 1, 7]);
        put32(c, AI + AI_GRAB, v);
        let v = pickf(r, &[0.0, 0.2, 1.0, 3.0, -1.0, 8.0]);
        put32(c, AI + AI_GRAB_START, v);
        let v = pickf(r, &[0.0, 3.0, 12.0, 19.0, 30.0, 60.0]);
        put32(c, AI + AI_GRAB_END, v);
        let v = pickf(r, &[0.0, -1.0, 15.0, 30.0, 8.0, 0.1]);
        put32(c, AI + AI_TRICK_HEIGHT, v);
        let v = pickf(r, &[0.0, 0.5, -0.0, 0.0]);
        put32(c, AI + AI_SPIN_RATE, v);
        for off in [STICK_X, STICK_Y] {
            let v = pickf(r, &[0.0, 1.0, -1.0, 0.5, 2.0, -3.5, 0.016]);
            put32(c, AI + AI_TRICK_STICK + off, v);
        }
        let k = pickf(r, &[0.3, 0.3, 2.0, 0.0]);
        put_lit(c, 0x7e10, k);
        let v = pick(r, &[0x14, 0, 3, 0x14]);
        put32(c, A_ANIM_TYPE, v);
        let v = pick(r, &[0, 7, 0xffff_ffff, 2]);
        put32(c, A_CHOOSE, v);
        for i in 0..4 {
            let v = r.next_u32();
            put32(c, T_RAND + 4 * i, v);
        }
        args(c, &[AI, SPIN_INPUT]);
    }

    #[test]
    fn think_spin_boundary() {
        run(
            a_computer_actor_rider_think_spin,
            0x0010_b250,
            2000,
            &|c, r, seed| {
                spin_fixture(c, r);
                // Odd seeds: the `_vb$6cRider` word and the rider are live typed objects with
                // wrong bytes behind them (after every raw write).
                if seed % 2 == 1 {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, AI + AI_RIDER);
                    crate::difftest::adopt_stale::<ssx3_game_base::race::rider::Rider>(
                        c,
                        AI_RIDER_OBJ,
                    );
                }
            },
        );
    }

    /// Typed only, at 120 Hz: the give-up limit doubles (60 ticks), so a counter of 31 keeps the
    /// spin and 61 gives it up (the counter is bumped before the check).
    #[test]
    fn think_spin_rate() {
        for (ticks, gives_up) in [(31u32, false), (60, false), (61, true)] {
            let mut c = crate::difftest::fresh();
            let mut r = Rng(0x5e07_0777);
            spin_fixture(&mut c, &mut r);
            tick::set_for_test(&mut c, 120);
            put32(&mut c, AIR + AIR_STATE, 1);
            put32(&mut c, AIR + AIR_GROUND, 0);
            put32(&mut c, AIR + AIR_HEIGHT, 30.0f32.to_bits());
            put32(&mut c, AI_RIDER_OBJ + RIDER_SPIN_TICKS, ticks - 1);
            put32(&mut c, SPIN_INPUT, 0);
            let res = computer_actor_rider_think_spin(&mut c, AI, SPIN_INPUT);
            assert!(res.is_ok());
            let flags = c.bus.read32(SPIN_INPUT);
            assert_eq!(flags & IN_GIVE_UP != 0, gives_up, "ticks {ticks}");
        }
    }

    // --- Init_2. -----------------------------------------------------------------------------------

    /// The forwarder: `Init` (a fake) gets `this`, its `v0` comes back.
    #[test]
    fn init_2_boundary() {
        store_v0!(t, a_computer_actor_rider_init_2);
        run(t, 0x0010_8f88, 100, &|c, r, _| {
            arm(c);
            let v = pick(r, &[0, 1, 0xffff_ffff, 0x1234_5678]);
            put32(c, A_INIT_V0, v);
            let this = pick(r, &[RIDER, RIDER + 0x40, MODEL]);
            args(c, &[this]);
        });
    }
}
