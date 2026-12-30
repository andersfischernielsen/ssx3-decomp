//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-4`): the railslide state's `PostUpdate` and `LoadState`, and the
//! ground state's `Enter`, `ComputeFrictionAccel`, `ComputeCarveAccel` and `ProbeGround`.
//!
//! The rider's named fields go through the typed `Rider` (`read_rider` / `with_rider`), the
//! handler's railslide and ground motion parts through their typed accessors, the rider pointer
//! of each (its `_vb$6cRider` word) through `vbase`; the other guest state stays in guest RAM at
//! its address and layout (the register-level code still reads it), through the named offsets
//! below. Calls into code that is still register-level (the rider state accessors, the wall
//! collision, the collision segment and the overlap list, the back-end library ...) are `gcall`s
//! by address, so the call logs match the old bodies'. The rider pointer is re-read from the state
//! wherever the old body reloaded it.
//!
//! Floats: FPU arithmetic and compares go through [`FpuF32`] (the old operation order, the PS2
//! compare order), the VU0 macro code (vector scale, add, subtract, the four-lane dot, `vsqrt`,
//! `vrsqrt` normalise, the cross product) through [`VuF32`] lane by lane in the old instruction
//! order. `f12`/`f13` are set exactly where the old bodies set them (`PostUpdate` sets `f12 = -1`
//! for `Rider_LaunchIntoAir`, `ProbeGround` sets `f12 = 0.5` for the segment constructor) and
//! never touched elsewhere; the oracle compares them at every call.
//!
//! Buffers a register-level callee reads are lent guest memory (`scratch::lend`): `ProbeGround`
//! lends 0x20d0 bytes: the segment's two end points at `+0` and `+0x10`, the segment object at
//! `+0x20` (the old frame's 0xb0 bytes for it), and the 64 contact records (0x80 bytes each) at
//! `+0xd0` that `OverlapList_CollideVolume` fills. The rest of the old frame's scratch (the vector
//! temporaries, the saved registers) is Rust values.
//!
//! Tick rate: `Enter` converts the air time to 60 Hz frames off 60 Hz (as the old port did); at
//! 60 it is the original integer path. Everything else loads its step constants from `.lit4`
//! entries, which follow the rate.
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0`-`s3`/`f20`, the stance mask
//! copy on the stack (a Rust array: an out-of-range stance index, which the game never has,
//! reads 0 instead of stack garbage), the empty 64-iteration constructor loop, VU0 register /
//! accumulator / Q / FCC leftovers and the stale argument registers the callees do not read
//! (`a1`..`a3` of the state accessors, `a2` of the handler's contact method). Kernel services:
//! none.

use crate::abi::{arg, farg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::race::rider_handler::{
    UBER_GRIND_CONTROL, read_ground_motion, read_railslide_motion, read_uber_grind_control,
    with_ground_motion,
};
use ssx3_game_base::race::{GameModule, read_rider, read_surf_prop, with_rider, with_sphere_tree};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::tick;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `Rider_UpdateBounds(rider, flag)`.
const UPDATE_BOUNDS: u32 = 0x0011_e150;
/// `Rider_LaunchIntoAir(rider)` (the slew step in `f12`).
const LAUNCH_INTO_AIR: u32 = 0x0011_4298;
/// `RiderRailslideState_CollideWalls(state)` (the old body leaves `a1 = 3`).
const RAIL_COLLIDE_WALLS: u32 = 0x0013_c140;
/// `SSXAudioSystem_PlayTakeoffSound(audio, rider)`.
const PLAY_TAKEOFF_SOUND: u32 = 0x0029_4170;
/// `AI_GetFrameCounter()`.
const AI_GET_FRAME_COUNTER: u32 = 0x0012_98c8;
/// `BELibrary_GetInstance()` / `BELibrary_GetInterface(be, index)` /
/// `BECharInt_GetAttrib3Factor_2(iface, a, b)` (float in `f0`, unused by the caller).
const BE_INSTANCE: u32 = 0x0014_dc80;
const BE_INTERFACE: u32 = 0x0014_dd58;
const ATTRIB3_FACTOR: u32 = 0x0014_8e68;
/// `CollSegment_ctor(seg, a, b, 2)` (the radius in `f12`) and
/// `OverlapList_CollideVolume(list, seg, out, 64, hint)`.
const COLL_SEGMENT_CTOR: u32 = 0x0032_e100;
const OVERLAP_COLLIDE_VOLUME: u32 = 0x0033_3ef8;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x848`: the app's game object (`+0x84` the `GameModule`, whose `surf_prop_cache`
/// (`+0x44`) is the material table of 0xb0-byte entries). `gp + 0x410`: the audio system.
const GP_GAME: u32 = 0x848;
const GAME_WORLD: u32 = 0x84;
const MATERIAL_SIZE: u32 = 0xb0;
const GP_AUDIO: u32 = 0x410;
/// `gp - 0x1fb0`: the pointer to the four-point speed curve.
const GP_SPEED_CURVE: u32 = 0x1fb0;

/// `.lit4` constants at `gp - off`.
const LIT_SLEW_RETURN: u32 = 0x7114;
const LIT_LANDING_START: u32 = 0x70ec;
const LIT_LANDING_BASE: u32 = 0x70f0;
const LIT_LANDING_STEP: u32 = 0x70f4;
const LIT_FRICTION_SLOPE: u32 = 0x70e8;
const LIT_CURVE_SCALE: u32 = 0x7070;
const LIT_STAT_SCALE: u32 = 0x706c;
const LIT_STEEP: u32 = 0x7068;

/// The four stance-dependent collision masks (`.data` at 0x458230).
const STANCE_MASKS: u32 = 0x0045_8230;
/// The default up vector and the gravity step (`.data`).
const DEFAULT_UP: u32 = 0x004f_f160;
const GRAVITY_STEP: u32 = 0x004f_f120;

/// The railslide state's rider pointer (`+0x50`, its `_vb$6cRider` word: a typed `VbPtr`).
const RS_RIDER: u32 = 0x50;
/// The ground state's rider pointer (`+0x18`, its `_vb$6cRider` word: a typed `VbPtr`).
const GS_RIDER: u32 = 0x18;
/// The friction parameter block: the first coefficient (`+0`) and the second (`+0x1c`).
const P_COEFF_A: u32 = 0x0;
const P_COEFF_B: u32 = 0x1c;
/// The material entry's friction pair.
const M_FRICTION_A: u32 = 0x14;
const M_FRICTION_B: u32 = 0x18;
/// The speed curve: four `{x, y}` points.
const CURVE_X: [u32; 4] = [0x00, 0x08, 0x10, 0x18];
const CURVE_Y: [u32; 4] = [0x04, 0x0c, 0x14, 0x1c];

/// The section object's float.
#[cfg(test)]
const ORIGIN_SCALE: u32 = 0x140;

/// A contact record (0x80 bytes): the point, the normal, the velocity (quads), the depth, the
/// material, the hit object, the surface and the two blend floats.
const C_POINT: u32 = 0x00;
const C_NORMAL: u32 = 0x10;
const C_VEL: u32 = 0x20;
const C_DEPTH: u32 = 0x40;
const C_MATERIAL: u32 = 0x4c;
const C_OBJECT: u32 = 0x50;
const C_SURFACE: u32 = 0x54;
const C_BLEND_A: u32 = 0x6c;
const C_BLEND_B: u32 = 0x70;
const C_SIZE: u32 = 0x80;

/// The hit object: its handler (`+0xc`), ordering word (`+0x78`); the handler's vtable (`+0xc`)
/// has the contact method in slot 42 (`{ short delta; short; fn }` at byte offset `0x150`).
const O_HANDLER: u32 = 0xc;
const O_ORDER: u32 = 0x78;
const HANDLER_VTABLE: u32 = 0xc;
const VT_CONTACT_SLOT: u32 = 42;
/// The hit surface: its flags (`u16`) and its id.
const S_FLAGS: u32 = 0xa;
const S_ID: u32 = 0x150;

/// `ProbeGround`'s lent memory and the buffers in it.
const PROBE_BYTES: u32 = 0x20d0;
const PROBE_END_A: u32 = 0x0;
const PROBE_END_B: u32 = 0x10;
const PROBE_SEG: u32 = 0x20;
const PROBE_CONTACTS: u32 = 0xd0;
const PROBE_CONTACT_COUNT: u32 = 0x40;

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

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// A VU result as an FPU value (the bits move through `qmfc2` / `mtc1`).
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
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

/// `lq` then `sq`: a quadword moved bit for bit.
fn copy_q(c: &mut Cpu, from: u32, to: u32) {
    let q = c.bus.read128(from);
    c.bus.write128(to, q);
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

/// `a / |a|` through `vrsqrt` (Q = 1 / sqrt(dot)) and a scale by Q.
fn vnormalize(a: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(a, a));
    [a[0] * q, a[1] * q, a[2] * q, a[3] * q]
}

/// `opmula` then `opmsub` and `w = w - w`: the cross product `a x b`.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

// --- RiderRailslideState_PostUpdate. -----------------------------------------------------------

/// `void RiderRailslideState_PostUpdate(RailslideState* this)` (0x13bfa8): update the rider's
/// bounds; when the state is leaving, reset the rail slew and launch the rider into the air;
/// collide with walls under the stance's mask (`0x16` when the sub state is not `0xc`), then
/// under mask 3 for the rail's own wall query, restore the full mask and check the rider
/// collisions; when leaving and the rider is on the rail (main state 4) switch it to state 1 and
/// play the take-off sound; finally clamp the velocity to the rider's top speed.
pub fn rider_railslide_state_post_update(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + RS_RIDER);
    gcall(c, UPDATE_BOUNDS, [rider, 0])?;
    let leaving = read_railslide_motion(c, this, |m| m.force_natural_air) != 0;
    if leaving {
        let rider = vbase(c, this + RS_RIDER);
        let step = lit(c, LIT_SLEW_RETURN);
        with_rider(c, rider, |x| {
            x.slewed[5].target = 0.0;
            x.slewed[5].rate = step.to_f32();
        });
        c.f[12] = 0xbf80_0000;
        gcall(c, LAUNCH_INTO_AIR, [rider])?;
    }

    // The four stance masks.
    let masks = [
        rd32(c, STANCE_MASKS),
        rd32(c, STANCE_MASKS + 4),
        rd32(c, STANCE_MASKS + 8),
        rd32(c, STANCE_MASKS + 12),
    ];
    let rider = vbase(c, this + RS_RIDER);
    let sub = crate::rider_accessors::call_get_sub_state(c, rider)?;
    let rider = vbase(c, this + RS_RIDER);
    let hull = read_rider(c, rider, |x| x.sphere_tree);
    if sub == 12 {
        let handler = read_rider(c, rider, |x| x.rider_handler);
        let stance =
            read_uber_grind_control(c, handler + UBER_GRIND_CONTROL, |x| x.current_grind) as u32;
        let mask = masks.get(stance as usize).copied().unwrap_or(0);
        with_sphere_tree(c, hull, |x| x.sph_mask = mask);
    } else {
        with_sphere_tree(c, hull, |x| x.sph_mask = 0x16);
    }

    let rider = vbase(c, this + RS_RIDER);
    crate::rider_3::call_rider_handle_wall_collision(c, rider, 0)?;
    let rider = vbase(c, this + RS_RIDER);
    let hull = read_rider(c, rider, |x| x.sphere_tree);
    with_sphere_tree(c, hull, |x| x.sph_mask = 3);
    gcall(c, RAIL_COLLIDE_WALLS, [this, 3])?;
    let rider = vbase(c, this + RS_RIDER);
    let hull = read_rider(c, rider, |x| x.sphere_tree);
    with_sphere_tree(c, hull, |x| x.sph_mask = 0xffff_ffff);
    let rider = vbase(c, this + RS_RIDER);
    crate::rider_4::call_rider_check_rider_collisions(c, rider)?;

    if read_railslide_motion(c, this, |m| m.force_natural_air) != 0 {
        let rider = vbase(c, this + RS_RIDER);
        let main = crate::rider_accessors::call_get_main_state(c, rider)?;
        if main == 4 {
            let rider = vbase(c, this + RS_RIDER);
            crate::rider_main_state::call_rider_set_main_state(c, rider, 1)?;
            let audio = rd32(c, GP_BASE + GP_AUDIO);
            let rider = vbase(c, this + RS_RIDER);
            gcall(c, PLAY_TAKEOFF_SOUND, [audio, rider])?;
        }
    }

    // Clamp the velocity to the top speed.
    let rider = vbase(c, this + RS_RIDER);
    let (vel, top) = read_rider(c, rider, |x| (lanes(x.velocity), x.terminal_velocity));
    let len = fp(VuF32::sqrt(vdot(vel, vel)));
    let top = FpuF32::from_f32(top);
    if top.lt(len) {
        let ratio = top.div(len);
        let scaled = floats(vscale(vel, vu(ratio)));
        with_rider(c, rider, |x| x.velocity = scaled);
    }
    Ok(())
}

// --- RiderRailslideState_LoadState. ------------------------------------------------------------

/// `void RiderRailslideState_LoadState(State* this, Iface* iface)` (0x13c618): slot 2 of the
/// interface object: `iface->v02(this, 0x50, iface)`.
pub fn rider_railslide_state_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<()> {
    c.lend_span(this, 0x50, |c| gvcall(c, iface, 0, 2, &[this, 0x50, iface]))?;
    Ok(())
}

// --- RiderGroundState_Enter. -------------------------------------------------------------------

/// The landing speed factor: `0.7` (the pool's first constant) after up to 40 ticks in the air,
/// then `+0.01` (`base + (ticks - 40) * step`) per further tick, at most 1. Off 60 Hz the air
/// time is converted to 60 Hz frames (`ticks * 60 / rate`, in float) first, so a hop of the same
/// real length lands with the same factor at any rate.
fn landing_factor(c: &mut Cpu, ticks: i32) -> FpuF32 {
    let hz = tick::rate(c);
    let f = if hz == 60 {
        if ticks < 41 {
            lit(c, LIT_LANDING_START)
        } else {
            let step = lit(c, LIT_LANDING_STEP);
            let base = lit(c, LIT_LANDING_BASE);
            FpuF32::from_i32(ticks.wrapping_sub(40)) * step + base
        }
    } else {
        let frames = ticks as f32 * 60.0 / hz as f32;
        if frames > 40.0 {
            let step = lit(c, LIT_LANDING_STEP);
            let base = lit(c, LIT_LANDING_BASE);
            FpuF32::from_f32(frames - 40.0) * step + base
        } else {
            lit(c, LIT_LANDING_START)
        }
    };
    f.min(FpuF32::ONE)
}

/// `void RiderGroundState_Enter(RiderGroundState* this)` (0x13c7a8): reset the state, take the
/// section material's ground friction pair scaled by the model's factor (`+0x4`/`+0x8`), copy the
/// rider's up vector to `+0x390`, stamp the landing time (`+0x10`) and scale the rider's velocity
/// by the landing speed factor.
pub fn rider_ground_state_enter(c: &mut Cpu, this: u32) -> R<()> {
    let game = rd32(c, GP_BASE.wrapping_sub(GP_GAME));
    with_ground_motion(c, this, |g| g.chatter_time = 0.0);
    let rider = vbase(c, this + GS_RIDER);
    let world = rd32(c, game + GAME_WORLD);
    let (index, origin) = read_rider(c, rider, |x| (x.surface_type as u32, x.anim_model));
    let table = c.read_object::<GameModule, _>(world, |g| g.surf_prop_cache);
    let scale = FpuF32::from_f32(read_model(c, origin, |m| m.scale[0]));
    let (a, b) = match read_surf_prop(c, table, |t| {
        t.surf_data
            .get(index as usize)
            .map(|d| (d.powder_depth1_g, d.powder_depth3_g))
    }) {
        Some((a, b)) => (FpuF32::from_f32(a), FpuF32::from_f32(b)),
        // A row past the table's 19: not part of the struct, read as bytes.
        None => {
            let entry = table.wrapping_add(index.wrapping_mul(MATERIAL_SIZE));
            (rdf(c, entry + M_FRICTION_A), rdf(c, entry + M_FRICTION_B))
        }
    };
    let (fa, fb) = ((scale * a).to_f32(), (scale * b).to_f32());
    with_ground_motion(c, this, |g| {
        g.powder_depth1_g = fa;
        g.powder_depth3_g = fb;
    });
    with_rider(c, rider, |x| x.damp_ground_normal = x.ground_normal);
    with_ground_motion(c, this, |g| g.force_natural_air = 0);

    let now = gcall(c, AI_GET_FRAME_COUNTER, NO_ARGS)?;
    let before = read_ground_motion(c, this, |g| g.ai_tick_on_lose_focus as u32);
    with_ground_motion(c, this, |g| g.ai_tick_on_gain_focus = now as i32);
    let ticks = now.wrapping_sub(before) as i32;
    let factor = landing_factor(c, ticks);

    let rider = vbase(c, this + GS_RIDER);
    let vel = read_rider(c, rider, |x| lanes(x.velocity));
    let scaled = floats(vscale(vel, vu(factor)));
    with_rider(c, rider, |x| x.velocity = scaled);
    Ok(())
}

// --- RiderGroundState_ComputeFrictionAccel. ----------------------------------------------------

/// `float RiderGroundState_ComputeFrictionAccel(gs, const float* p, float a, float b)`
/// (0x13c878): the hand-plant ground friction model. Returns the friction acceleration and
/// publishes the normalised slip (`max(-a / m8, 0)`, with `a` clamped to `-m8` on the deep-slip
/// curve) to `rider + 0x758`.
pub fn rider_ground_state_compute_friction_accel(
    c: &mut Cpu,
    gs: u32,
    p: u32,
    a: FpuF32,
    b: FpuF32,
) -> FpuF32 {
    let zero = FpuF32::ZERO;
    let (m4, m8) = read_ground_motion(c, gs, |g| {
        (
            FpuF32::from_f32(g.powder_depth1_g),
            FpuF32::from_f32(g.powder_depth3_g),
        )
    });
    let mut slip_a = a;

    let r = if zero.lt(a) {
        // Sliding at constant speed: `p0 * (a * slope)`, less the second coefficient's drag.
        let slope = lit(c, LIT_FRICTION_SLOPE);
        let p0 = c.peek_at(&[p + P_COEFF_A], |c| rdf(c, p + P_COEFF_A));
        let product = p0 * (a * slope);
        if zero.lt(b) {
            let p7 = c.peek_at(&[p + P_COEFF_B], |c| rdf(c, p + P_COEFF_B));
            product - p7 * b
        } else {
            product
        }
    } else if (-m4).lt(a) {
        // `-m4 < a <= 0`: `-p0 * a / m4`.
        let p0 = c.peek_at(&[p + P_COEFF_A], |c| rdf(c, p + P_COEFF_A));
        let p7 = c.peek_at(&[p + P_COEFF_B], |c| rdf(c, p + P_COEFF_B));
        let quotient = ((-p0) * a).div(m4);
        quotient - p7 * b
    } else {
        // The deep-slip curve from m4 to m8.
        let p7 = c.peek_at(&[p + P_COEFF_B], |c| rdf(c, p + P_COEFF_B));
        let p0 = c.peek_at(&[p + P_COEFF_A], |c| rdf(c, p + P_COEFF_A));
        let clamped = (-m8).max(a);
        slip_a = clamped;
        let sum = clamped + m4;
        let doubled = sum + sum;
        let ratio = doubled.div(m8 - m4);
        let remaining = FpuF32::ONE - ratio;
        p0 * remaining - p7 * b
    };
    let rider = vbase(c, gs + GS_RIDER);
    let slip = (-slip_a).div(m8).max(zero);
    with_rider(c, rider, |x| x.audio_pressure = slip.to_f32());
    r
}

// --- RiderGroundState_ComputeCarveAccel. -------------------------------------------------------

/// `y0 + ((y1 - y0) * dx) / span`.
fn lerp(y0: FpuF32, y1: FpuF32, dx: FpuF32, span: FpuF32) -> FpuF32 {
    y0 + ((y1 - y0) * dx).div(span)
}

/// `float RiderGroundState_ComputeCarveAccel(gs, const Vec4* v, float a, float b, float c)`
/// (0x13d028): when the lateral speed `a` and the carve input `c` point the same way, `a * c`
/// (`a * -c` for the other sign) is scaled by the speed curve at `|b| * 0.036`, by `-v[2]`, and,
/// when the rider's `+0x2fc` factor is positive, by `1 / (1 + factor * 4.0086)`. The back-end's
/// attribute query is made (its answer is not used). The curve outside `p0..p3` takes the end
/// point's y, inside a band the lerp between that band's points.
pub fn rider_ground_state_compute_carve_accel(
    c: &mut Cpu,
    gs: u32,
    v: u32,
    a: FpuF32,
    b: FpuF32,
    carve: FpuF32,
) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    let mut r = if a.lt(zero) && zero.lt(carve) {
        a * carve
    } else if zero.lt(a) && carve.lt(zero) {
        a * (-carve)
    } else {
        return Ok(zero);
    };

    // The speed curve at |b| * 0.036.
    let scale = lit(c, LIT_CURVE_SCALE);
    let x = b.abs() * scale;
    let curve = rd32(c, GP_BASE.wrapping_sub(GP_SPEED_CURVE));
    let px = |c: &mut Cpu, i: usize| rdf(c, curve + CURVE_X[i]);
    let py = |c: &mut Cpu, i: usize| rdf(c, curve + CURVE_Y[i]);
    let p1x = px(c, 1);
    let y = if !p1x.lt(x) {
        let p0x = px(c, 0);
        if x.lt(p0x) {
            py(c, 0)
        } else {
            let (y0, y1) = (py(c, 0), py(c, 1));
            lerp(y0, y1, x - p0x, p1x - p0x)
        }
    } else {
        let p2x = px(c, 2);
        if !p2x.lt(x) {
            let (y0, y1) = (py(c, 1), py(c, 2));
            lerp(y0, y1, x - p1x, p2x - p1x)
        } else {
            let p3x = px(c, 3);
            if !p3x.lt(x) {
                let (y0, y1) = (py(c, 2), py(c, 3));
                lerp(y0, y1, x - p2x, p3x - p2x)
            } else {
                py(c, 3)
            }
        }
    };
    r = r * y;
    let v2 = c.peek_at(&[v + 8], |c| rdf(c, v + 8));
    r = r * (-v2);

    // The back-end's attribute query (the answer is dropped).
    let be = gcall(c, BE_INSTANCE, NO_ARGS)?;
    let iface = gcall(c, BE_INTERFACE, [be, 3])?;
    let rider = vbase(c, gs + GS_RIDER);
    let (attrib_a, attrib_b) = read_rider(c, rider, |x| (x.ai_index as u32, x.stats_index as u32));
    gcall(c, ATTRIB3_FACTOR, [iface, attrib_a, attrib_b])?;

    // The speed factor's damping.
    let rider = vbase(c, gs + GS_RIDER);
    let factor = FpuF32::from_f32(read_rider(c, rider, |x| x.boost_strength));
    if zero.lt(factor) {
        let k = lit(c, LIT_STAT_SCALE);
        let denom = factor * k + FpuF32::ONE;
        r = r * FpuF32::ONE.div(denom);
    }
    Ok(r)
}

// --- RiderGroundState_ProbeGround. -------------------------------------------------------------

/// Re-orthonormalise the rider's frame on its up vector: `fwd = normalize(ref - up * dot(ref,
/// up))`, `side = up x fwd`.
fn rebuild_rider_frame(c: &mut Cpu, rider: u32) {
    let (up, fwd_ref) = read_rider(c, rider, |x| (lanes(x.ground_normal), lanes(x.matrix[1])));
    let d = vdot(fwd_ref, up);
    let proj = vscale(up, d);
    let fwd = vnormalize(vsub(fwd_ref, proj));
    let side = floats(vcross(up, fwd));
    with_rider(c, rider, |x| {
        x.ground_forward = floats(fwd);
        x.ground_side = side;
    });
}

/// Whether contact `cur` beats the equally scored contact `best`: it has a hit object and the
/// best has none, or a lower object order word; without objects, a lower surface id.
fn contact_wins_tie(c: &mut Cpu, cur: u32, best: u32) -> bool {
    let cur_obj = rd32(c, cur + C_OBJECT);
    let best_obj = rd32(c, best + C_OBJECT);
    if cur_obj != 0 {
        if best_obj == 0 {
            return true;
        }
        let (x, y) = (rd32(c, cur_obj + O_ORDER), rd32(c, best_obj + O_ORDER));
        x < y
    } else {
        if best_obj != 0 {
            return false;
        }
        let best_surface = rd32(c, best + C_SURFACE);
        let cur_surface = rd32(c, cur + C_SURFACE);
        let (x, y) = (rd32(c, cur_surface + S_ID), rd32(c, best_surface + S_ID));
        x < y
    }
}

/// The index of the best of the `n` contacts: among the steep enough ones (normal . up at least
/// the pool's limit) the depth closest to 0.5, ties by object order word / surface id; the first
/// steep one replaces a flat best.
fn pick_contact(c: &mut Cpu, rider: u32, contacts: u32, n: i32) -> u32 {
    let half = FpuF32::from_f32(0.5);
    let thr = lit(c, LIT_STEEP);
    let up = read_rider(c, rider, |x| lanes(x.ground_normal));
    let normal = rdq(c, contacts + C_NORMAL);
    let dot = fp(vdot(normal, up));
    let depth = rdf(c, contacts + C_DEPTH);
    let mut steep = thr.le(dot);
    let mut best_score = (depth - half).abs();
    let mut best = 0u32;
    let mut i = 1u32;
    while (i as i64) < n as i64 {
        let cur = contacts + C_SIZE * i;
        let normal = rdq(c, cur + C_NORMAL);
        let dot = fp(vdot(normal, up));
        let depth = rdf(c, cur + C_DEPTH);
        let score = (depth - half).abs();
        let mut decided = false;
        if steep {
            if dot.lt(thr) {
                // Not steep enough: skip it.
                i += 1;
                continue;
            }
        } else if thr.le(dot) {
            // The first steep enough contact replaces a flat best.
            best_score = score;
            best = i;
            steep = true;
            decided = true;
        }
        if !decided {
            if score.lt(best_score) {
                best_score = score;
                best = i;
            } else if score.eq_s(best_score) {
                let best_at = contacts + C_SIZE * best;
                if contact_wins_tie(c, cur, best_at) {
                    best = i;
                }
            }
        }
        i += 1;
    }
    best
}

/// `bool RiderGroundState_ProbeGround(RiderGroundState* gs, Contact* out, float* height)`
/// (0x13d1b8): casts a segment along the rider's up axis (through the position shifted sideways
/// by `speed * 45 * k`, from 100 below to 200 above, radius 0.5) against the rider's overlap
/// list. No contact: resets the up vector and the ground normal to the defaults, rebuilds the
/// frame and returns false with `*height = 0`. Otherwise picks the best contact (see
/// [`pick_contact`]), copies it to `out`, records the ground id, blend and flags, notifies the
/// hit object's handler, takes the contact's normal as the new up vector, rebuilds the frame and
/// returns true with the length of the rider's offset from the contact in the ground plane.
pub fn rider_ground_state_probe_ground(c: &mut Cpu, this: u32, out: u32, height: u32) -> R<bool> {
    lend(c, PROBE_BYTES, |c, lent| {
        probe_body(c, this, out, height, lent)
    })
}

fn probe_body(c: &mut Cpu, this: u32, out: u32, height: u32, lent: u32) -> R<bool> {
    let seg = lent + PROBE_SEG;
    let end_a = lent + PROBE_END_A;
    let end_b = lent + PROBE_END_B;
    let contacts = lent + PROBE_CONTACTS;

    // The segment: start = pos + side * (speed * 45 * k); a = start - 100 up; b = start + 200 up.
    let rider = vbase(c, this + GS_RIDER);
    let (probe_speed, origin, side, pos, up) = with_rider(c, rider, |x| {
        x.last_ground_normal = x.ground_normal;
        (
            x.slewed[0].cur,
            x.anim_model,
            lanes(x.ground_side),
            lanes(x.position),
            lanes(x.ground_normal),
        )
    });
    let speed = FpuF32::from_f32(probe_speed) * FpuF32::from_f32(45.0);
    let k = FpuF32::from_f32(read_model(c, origin, |m| m.scale[0]));
    let shift = k * speed;
    let offset = vscale(side, vu(shift));
    let start = vadd(pos, offset);
    let a = vadd(start, vscale(up, VuF32::from_f32(-100.0)));
    let b = vadd(start, vscale(up, VuF32::from_f32(200.0)));
    wrq(c, end_a, a);
    wrq(c, end_b, b);
    c.f[12] = 0.5f32.to_bits();
    gcall(c, COLL_SEGMENT_CTOR, [seg, end_a, end_b, 2])?;

    let rider = vbase(c, this + GS_RIDER);
    let (list, hint) = read_rider(c, rider, |x| (x.overlap_list, x.line_hint));
    let n = gcall(
        c,
        OVERLAP_COLLIDE_VOLUME,
        [list, seg, contacts, PROBE_CONTACT_COUNT, hint],
    )? as i32;

    let rider = vbase(c, this + GS_RIDER);
    if n == 0 {
        // No ground: the default up vector and gravity step, the frame rebuilt, no height.
        let up = floats(rdq(c, DEFAULT_UP));
        let gravity = floats(rdq(c, GRAVITY_STEP));
        with_rider(c, rider, |x| {
            x.ground_normal = up;
            x.ground_velocity = gravity;
        });
        rebuild_rider_frame(c, rider);
        with_rider(c, rider, |x| x.surface_type = 0);
        wr32(c, height, 0);
        return Ok(false);
    }

    // The best contact to `out`.
    let best = contacts + C_SIZE * pick_contact(c, rider, contacts, n);
    for q in 0..(C_SIZE / 16) {
        copy_q(c, best + 16 * q, out + 16 * q);
    }

    // The ground id and blend from the surface, or no id.
    let surface = rd32(c, out + C_SURFACE);
    let rider = vbase(c, this + GS_RIDER);
    if surface == 0 {
        with_rider(c, rider, |x| x.ground_poly_id = 0xffff_ffff);
    } else {
        let id = rd32(c, surface + S_ID);
        let blend_a = rd32(c, out + C_BLEND_A);
        let blend_b = rd32(c, out + C_BLEND_B);
        let flags = c.lhu(surface + S_FLAGS);
        with_rider(c, rider, |x| {
            x.ground_poly_id = id;
            x.patch_uv = [f32::from_bits(blend_a), f32::from_bits(blend_b)];
            x.surface_flags = flags as u16;
        });
    }

    // Tell the hit object's handler (virtual slot 42).
    let object = rd32(c, out + C_OBJECT);
    if object != 0 {
        let handler = rd32(c, object + O_HANDLER);
        if handler != 0 {
            gvcall(c, handler, HANDLER_VTABLE, VT_CONTACT_SLOT, &[out])?;
        }
    }

    // The material (-1: none).
    let rider = vbase(c, this + GS_RIDER);
    let material = rd32(c, out + C_MATERIAL);
    let material = if material == 0xffff_ffff { 0 } else { material };
    with_rider(c, rider, |x| x.surface_type = material as i32);

    // Up = the contact's normal, the ground point and the velocity quad; the frame; the length
    // of the rider's offset from the contact in the ground plane.
    let rider = vbase(c, this + GS_RIDER);
    let normal = floats(rdq(c, out + C_NORMAL));
    let point_q = floats(rdq(c, out + C_POINT));
    let vel_q = floats(rdq(c, out + C_VEL));
    with_rider(c, rider, |x| {
        x.ground_normal = normal;
        x.ground_contact_point = point_q;
        x.ground_velocity = vel_q;
    });
    rebuild_rider_frame(c, rider);
    let point = rdq(c, out + C_POINT);
    let diff = vsub(start, point);
    let up = read_rider(c, rider, |x| lanes(x.ground_normal));
    let h = vdot(diff, up);
    with_rider(c, rider, |x| x.snow_offset = h.to_f32());
    let flat = vsub(diff, vscale(up, h));
    wr32(c, height, VuF32::sqrt(vdot(flat, flat)).0);
    Ok(true)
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

fn a_rider_railslide_state_post_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_railslide_state_post_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_rider_railslide_state_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_railslide_state_load_state(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_rider_ground_state_enter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_ground_state_enter(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_rider_ground_state_compute_friction_accel(c: &mut Cpu) {
    let (a, b) = (farg(c, 0), farg(c, 1));
    let r = rider_ground_state_compute_friction_accel(c, arg(c, 0), arg(c, 1), a, b);
    c.f[0] = r.0;
    ret(c);
}

fn a_rider_ground_state_compute_carve_accel(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a, b, carve) = (farg(c, 0), farg(c, 1), farg(c, 2));
    if let Ok(r) = rider_ground_state_compute_carve_accel(c, arg(c, 0), arg(c, 1), a, b, carve) {
        c.f[0] = r.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_ground_state_probe_ground(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(hit) = rider_ground_state_probe_ground(c, arg(c, 0), arg(c, 1), arg(c, 2)) {
        set_ret(c, hit as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// RiderGroundState_ProbeGround called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_ground_state_probe_ground(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013d1b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_ground_state_probe_ground)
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
        if let Ok(hit) = rider_ground_state_probe_ground(c, x0, x1, x2) {
            set_ret(c, hit as u32);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderGroundState_ComputeFrictionAccel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_ground_state_compute_friction_accel(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013c878;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_ground_state_compute_friction_accel)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (a, b) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        let r = rider_ground_state_compute_friction_accel(c, x0, x1, a, b);
        c.f[0] = r.0;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderGroundState_ComputeCarveAccel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_ground_state_compute_carve_accel(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
    f2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013d028;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_ground_state_compute_carve_accel)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        c.f[14] = f2;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, f1, f2, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.f[14] = f2;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (a, b, carve) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
            ssx3_game_base::ps2f::FpuF32(f2),
        );
        if let Ok(r) = rider_ground_state_compute_carve_accel(c, x0, x1, a, b, carve) {
            c.f[0] = r.0;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_bfa8,
        a_rider_railslide_state_post_update,
        "RiderRailslideState_PostUpdate",
    ),
    (
        0x0013_c618,
        a_rider_railslide_state_load_state,
        "RiderRailslideState_LoadState",
    ),
    (
        0x0013_c7a8,
        a_rider_ground_state_enter,
        "RiderGroundState_Enter",
    ),
    (
        0x0013_c878,
        a_rider_ground_state_compute_friction_accel,
        "RiderGroundState_ComputeFrictionAccel",
    ),
    (
        0x0013_d028,
        a_rider_ground_state_compute_carve_accel,
        "RiderGroundState_ComputeCarveAccel",
    ),
    (
        0x0013_d1b8,
        a_rider_ground_state_probe_ground,
        "RiderGroundState_ProbeGround",
    ),
];

#[cfg(test)]
mod tests {
    /// Raw offsets of the railslide and ground motion parts (the fixtures write raw).
    const RS_LEAVING: u32 = 0x20;
    const GS_FRICTION_A: u32 = 0x4;
    const GS_FRICTION_B: u32 = 0x8;
    const GS_LANDED: u32 = 0xc;
    const GS_NOW: u32 = 0x10;
    const GS_BEFORE: u32 = 0x14;

    /// The collision mask word of the rider's wall record (`sphere_tree`).
    const WALLS_MASK: u32 = 0x28;
    // Rider offsets the fixtures write raw.
    const R_POS: u32 = 0x110;
    const R_VEL: u32 = 0x1e0;
    const R_PROBE_SPEED: u32 = 0x1f0;
    const R_SLEW_STEP: u32 = 0x230;
    const R_SLEW_TARGET: u32 = 0x234;
    const R_CONTACT_FLAGS: u32 = 0x2d4;
    const R_MAX_SPEED: u32 = 0x2e4;
    const R_SPEED_FACTOR: u32 = 0x2fc;
    const R_FWD_REF: u32 = 0x1b0;
    const R_UP: u32 = 0x370;
    const R_UP_PREV: u32 = 0x380;
    const R_UP_COPY: u32 = 0x390;
    const R_FRAME_FWD: u32 = 0x3a0;
    const R_FRAME_SIDE: u32 = 0x3b0;
    const R_GRAVITY: u32 = 0x3d0;
    const R_GROUND_ID: u32 = 0x430;
    const R_MATERIAL: u32 = 0x438;
    const R_GROUND_HEIGHT: u32 = 0x454;
    const R_GROUND_POINT: u32 = 0x460;
    const R_SLIP: u32 = 0x758;
    const R_SUB_OBJECT: u32 = 0x77c;
    const R_ORIGIN_SOURCE: u32 = 0x780;
    const R_LIST: u32 = 0x860;
    const R_LIST_HINT: u32 = 0x864;
    const R_ATTRIB_A: u32 = 0x86c;
    const R_ATTRIB_B: u32 = 0xb34;
    const R_WALLS: u32 = 0xaa0;
    const R_BLEND_A: u32 = 0xaac;
    const R_BLEND_B: u32 = 0xab0;
    // The game module's guest layout the fixture writes (the code reads `race::GameModule`).
    const WORLD_MATERIALS: u32 = 0x44;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, put_vec};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::rider_handler::{RailslideMotion, UberGrindControl};
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    // The offsets of typed fields, to fill the block.
    const SUB_STANCE: u32 = 0x394;

    /// This module's gate word and magic (other modules of the crate hook the same slots), and
    /// its fixture data in `DATA+0x10000..0x40000`.
    const GATE: u32 = DATA + 0x6390;
    const MAGIC: u32 = 0x5e07_0039;
    /// The state (railslide or ground), the rider, the stance and the origin objects, the wall
    /// record, a log of the wall masks the fakes saw.
    const THIS: u32 = DATA + 0x1_0000;
    const RIDER: u32 = DATA + 0x1_1000;
    const SUBOBJ: u32 = DATA + 0x1_2000;
    const ORIGIN: u32 = DATA + 0x1_2800;
    const HULL: u32 = DATA + 0x1_3000;
    const LOGW: u32 = DATA + 0x1_3100;
    /// Scripts of the fakes: one answer per kind, 0x40 bytes apart (the first word after the
    /// count).
    const SCRIPT: u32 = DATA + 0x1_0100;
    /// The game object, the game, the material table (four 0xb0 entries).
    const GAMEP: u32 = DATA + 0x1_4000;
    const GAME2: u32 = DATA + 0x1_4100;
    const TABLE: u32 = DATA + 0x1_4200;
    /// The speed curve and the carve vector.
    const CURVE: u32 = DATA + 0x1_5000;
    const VECTOR: u32 = DATA + 0x1_5080;
    const BEP: u32 = DATA + 0x1_5100;
    const IFACEP: u32 = DATA + 0x1_5200;
    /// The friction block.
    const PBLOCK: u32 = DATA + 0x1_5300;
    /// `out` contact, the height word, the result word the wrappers store.
    const OUT_CONTACT: u32 = DATA + 0x1_6000;
    const HEIGHT: u32 = DATA + 0x1_6200;
    const OUT: u32 = DATA + 0x1_6300;
    /// The contacts the fake overlap query copies in (64 of 0x80 bytes).
    const CSRC: u32 = DATA + 0x1_8000;
    /// Four hit objects, a handler and its vtable, four surfaces.
    const OBJS: u32 = DATA + 0x1_b000;
    const HANDLER: u32 = DATA + 0x1_b800;
    const VT: u32 = DATA + 0x1_b900;
    const SURFS: u32 = DATA + 0x1_c000;
    const FAKE_METHOD: u32 = fakes::FAKE;
    /// The method that stands for a snapshot's load.
    const LOAD_METHOD: u32 = 0x0011_d660;

    const K_SUB: u32 = 0;
    const K_MAIN: u32 = 1;
    const K_FRAME: u32 = 2;
    const K_COUNT: u32 = 3;

    const SEEDS: u32 = 600;

    thread_local! {
        /// (callee, a1) of every gated fake call made in this test thread.
        static HITS: RefCell<BTreeSet<(u32, u32)>> = const { RefCell::new(BTreeSet::new()) };
    }

    fn record(target: u32, a1: u32) {
        HITS.with(|h| {
            h.borrow_mut().insert((target, a1));
        });
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// The scripted answer of kind `kind`.
    fn next(c: &mut Cpu, kind: u32) -> u32 {
        c.bus.read32(SCRIPT + kind * 0x40 + 4)
    }

    /// What the wall collision fakes see in the rider's mask word, logged for the oracle.
    fn log_mask(c: &mut Cpu, slot: u32) {
        let hull = c.bus.read32(RIDER + R_WALLS);
        let m = c.bus.read32(hull + WALLS_MASK);
        c.bus.write32(LOGW + 4 * slot, m);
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
        fake_load s00 OVERRIDE_0011D660 f_0011d660__generated 0x0011_d660 |c| {
            crate::difftest::load_words(c);
            answer(c, 0)
        };
        fake_bounds s00 OVERRIDE_0011E150 f_0011e150__generated 0x0011_e150 |c| answer(c, 0);
        fake_launch s00 OVERRIDE_00114298 f_00114298__generated 0x0011_4298 |c| answer(c, 0);
        fake_sub s00 OVERRIDE_0011FEE8 f_0011fee8__generated 0x0011_fee8 |c| {
            let v = next(c, K_SUB);
            answer(c, v)
        };
        fake_main s00 OVERRIDE_0011FE98 f_0011fe98__generated 0x0011_fe98 |c| {
            let v = next(c, K_MAIN);
            answer(c, v)
        };
        fake_set_main s00 OVERRIDE_0011FE78 f_0011fe78__generated 0x0011_fe78 |c| answer(c, 0);
        fake_wall s00 OVERRIDE_00105398 f_00105398__generated 0x0010_5398 |c| {
            log_mask(c, 0);
            answer(c, 0)
        };
        fake_rail_walls s01 OVERRIDE_0013C140 f_0013c140__generated 0x0013_c140 |c| {
            log_mask(c, 1);
            answer(c, 0)
        };
        fake_collisions s00 OVERRIDE_00107888 f_00107888__generated 0x0010_7888 |c| {
            log_mask(c, 2);
            answer(c, 0)
        };
        fake_takeoff s07 OVERRIDE_00294170 f_00294170__generated 0x0029_4170 |c| answer(c, 0);
        fake_frame s00 OVERRIDE_001298C8 f_001298c8__generated 0x0012_98c8 |c| {
            let v = next(c, K_FRAME);
            answer(c, v)
        };
        fake_be s01 OVERRIDE_0014DC80 f_0014dc80__generated 0x0014_dc80 |c| answer(c, BEP);
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated 0x0014_dd58 |c| answer(c, IFACEP);
        fake_attrib s01 OVERRIDE_00148E68 f_00148e68__generated 0x0014_8e68 |c| answer(c, 0);
        fake_ctor s11 OVERRIDE_0032E100 f_0032e100__generated 0x0032_e100 |c| answer(c, 0);
        fake_collide s11 OVERRIDE_00333EF8 f_00333ef8__generated 0x0033_3ef8 |c| {
            c.bus.write64(DATA + 0x30000, c.g[T0][0]);
            let n = next(c, K_COUNT);
            let dst = c.g[A2][0] as u32;
            for i in 0..(n.min(64) * 0x20) {
                let w = c.bus.read32(CSRC + 4 * i);
                c.bus.write32(dst + 4 * i, w);
            }
            answer(c, n)
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_lit(c: &mut Cpu, off: u32, x: f32) {
        put32(c, GAME_GP - off, x.to_bits());
    }

    fn put_script(c: &mut Cpu, kind: u32, v: u32) {
        put32(c, SCRIPT + kind * 0x40 + 4, v);
    }

    /// Whether the run uses every seed (the coverage checks need them).
    fn full_run() -> bool {
        matches!(
            std::env::var("SSX3_DIFF_SEEDS").as_deref(),
            Err(_) | Ok("all")
        )
    }

    /// A float for the lanes the fixture does not steer.
    fn lane(r: &mut Rng) -> u32 {
        pick(r, &[0.0f32, 0.5, -3.0, 200.0, -50.0, 1.0, 0.25, 3.0]).to_bits()
    }

    fn rand_vec(r: &mut Rng) -> [u32; 4] {
        let w = pick(r, &[0.0f32, 1.0]).to_bits();
        [lane(r), lane(r), lane(r), w]
    }

    // --- PostUpdate. ----------------------------------------------------------------------

    fn rail_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_0039_0000_0000 ^ 0x13_bfa8, 0);
        c.pc = 0x0013_bfa8;
        arm(c);
        c.g[A0][0] = sx(THIS);
        put32(c, THIS + RS_RIDER, RIDER);
        put32(c, THIS + RS_LEAVING, r.next_u32() % 2);
        put_lit(c, LIT_SLEW_RETURN, 1.0 / 30.0);
        // The stance masks (`.data`: zero in the test machine).
        for (i, w) in [0x141u32, 0x16, 0x2, 0x2].into_iter().enumerate() {
            put32(c, STANCE_MASKS + 4 * i as u32, w);
        }
        put32(c, RIDER + R_SUB_OBJECT, SUBOBJ);
        put32(c, SUBOBJ + SUB_STANCE, r.next_u32() % 4);
        hold_live::<UberGrindControl>(c, SUBOBJ + UBER_GRIND_CONTROL);
        put32(c, RIDER + R_WALLS, HULL);
        let old = r.next_u32() | 1;
        put32(c, HULL + WALLS_MASK, old);
        let old = r.next_u32() | 1;
        put32(c, RIDER + R_SLEW_STEP, old);
        let old = r.next_u32() | 1;
        put32(c, RIDER + R_SLEW_TARGET, old);
        let vel = rand_vec(&mut r);
        put_vec(c, RIDER + R_VEL, vel);
        let top = pick(&mut r, &[0.5f32, 5.0, 100.0, 1000.0]).to_bits();
        put32(c, RIDER + R_MAX_SPEED, top);
        put_script(c, K_SUB, pick(&mut r, &[12u32, 12, 5, 0]));
        put_script(c, K_MAIN, pick(&mut r, &[4u32, 4, 1]));
        for i in 0..8 {
            put32(c, LOGW + 4 * i, 0);
        }
        stale_vbase(c, seed, THIS + RS_RIDER);
    }

    /// Odd seeds: the `_vb$6cRider` word at `at` is a live typed word with wrong bytes behind it
    /// (after every raw write), so a raw read of it fails the test.
    fn stale_vbase(c: &mut Cpu, seed: u32, at: u32) {
        if seed % 2 == 1 {
            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
        }
    }

    /// `PostUpdate`: leaving and not leaving, the sub state 0xc with each of the four stances and
    /// the other sub states (mask 0x16), the three wall masks logged at the callees, the main
    /// state 4 and other (take-off sound and state change or not), the velocity under and over
    /// the top speed.
    #[test]
    fn rider_railslide_state_post_update_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(
            a_rider_railslide_state_post_update,
            SEEDS,
            &rail_setup,
            fakes::kernel_map,
            &[],
        );
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for target in [
                0x0011_e150u32,
                0x0011_4298,
                0x0011_fee8,
                0x0010_5398,
                0x0013_c140,
                0x0010_7888,
                0x0011_fe98,
                0x0011_fe78,
                0x0029_4170,
            ] {
                assert!(h.iter().any(|k| k.0 == target), "{target:#x} not reached");
            }
        });
    }

    // --- LoadState. -----------------------------------------------------------------------

    /// `LoadState`: the interface's slot 2 at a random `this` delta, answered by the oracle's
    /// fake.
    #[test]
    fn rider_railslide_state_load_state_boundary() {
        const IFACE: u32 = DATA + 0x1_d000;
        const IVT: u32 = DATA + 0x1_d100;
        fakes::boundary_mapped(
            a_rider_railslide_state_load_state,
            60,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0039_0000_0000 ^ 0x13_c618, 0);
                c.pc = 0x0013_c618;
                put32(c, IFACE, IVT);
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(IVT + 0x10, delta as u16);
                arm(c);
                put32(c, IVT + 0x14, LOAD_METHOD);
                let state = DATA + 0x1_d200 + (r.next_u32() & 0xff0);
                hold_live::<RailslideMotion>(c, state);
                c.g[A0][0] = sx(state);
                c.g[A1][0] = sx(IFACE);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Enter. ---------------------------------------------------------------------------

    /// The air time (`now - before`) the fixture of `Enter` uses for `seed`.
    fn enter_ticks(seed: u32) -> i32 {
        [-3i32, 0, 39, 40, 41, 42, 100, 500, 100_000, 7][seed as usize % 10]
    }

    fn enter_world(c: &mut Cpu, r: &mut Rng) {
        put_lit(c, LIT_LANDING_START, 0.6);
        put_lit(c, LIT_LANDING_BASE, 0.7);
        put_lit(c, LIT_LANDING_STEP, 0.0125);
        put32(c, GAME_GP - GP_GAME, GAMEP);
        put32(c, GAMEP + GAME_WORLD, GAME2);
        put32(c, GAME2 + WORLD_MATERIALS, TABLE);
        for m in 0..4 {
            let e = TABLE + m * MATERIAL_SIZE;
            let v = pick(r, &[0.5f32, 1.0, 2.0, -1.0]).to_bits();
            put32(c, e + M_FRICTION_A, v);
            let v = pick(r, &[0.25f32, 3.0, 0.0, 1.5]).to_bits();
            put32(c, e + M_FRICTION_B, v);
        }
        put32(c, THIS + GS_RIDER, RIDER);
        put32(c, RIDER + R_MATERIAL, r.next_u32() % 4);
        put32(c, RIDER + R_ORIGIN_SOURCE, ORIGIN);
        let v = pick(r, &[1.0f32, 0.5, 2.0]).to_bits();
        put32(c, ORIGIN + ORIGIN_SCALE, v);
        for off in [R_UP, R_UP_COPY] {
            let q = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            put_vec(c, RIDER + off, q);
        }
        let vel = [1.0f32.to_bits(), lane(r), lane(r), lane(r)];
        put_vec(c, RIDER + R_VEL, vel);
        // Old contents the function overwrites (so every store shows).
        for off in [GS_FRICTION_A, GS_FRICTION_B, GS_LANDED, GS_NOW] {
            let v = r.next_u32() | 1;
            put32(c, THIS + off, v);
        }
        c.g[A0][0] = sx(THIS);
    }

    fn enter_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_0039_0000_0000 ^ 0x13_c7a8, 0);
        c.pc = 0x0013_c7a8;
        arm(c);
        enter_world(c, &mut r);
        let now = 2000 + (r.next_u32() & 0xfff);
        put_script(c, K_FRAME, now);
        put32(
            c,
            THIS + GS_BEFORE,
            now.wrapping_sub(enter_ticks(seed) as u32),
        );
        // `seed % 10` picks the air time: adopt on every other run of ten.
        stale_vbase(c, seed / 10, THIS + GS_RIDER);
    }

    /// `Enter`: air times of a few ticks, exactly 40, 41, long (the factor reaching and capped
    /// at 1), and negative; every material and an origin scale; every store (the fixture fills
    /// the words with nonzero values first) and the up vector copy.
    #[test]
    fn rider_ground_state_enter_boundary() {
        fakes::boundary_mapped(
            a_rider_ground_state_enter,
            SEEDS,
            &enter_setup,
            fakes::kernel_map,
            &[],
        );
    }

    /// Typed side only: a hop of the same real length lands with the same factor at 120 and 240
    /// Hz as at 60 (the air time is converted to 60 Hz frames).
    #[test]
    fn rider_ground_state_enter_rate() {
        let factor = |hz: u32, ticks: u32| {
            let mut c = crate::difftest::fresh();
            let mut r = fakes::machine(&mut c, 0, 0x5e07_0039_0000_0000 ^ 0x13_c7a9, 0);
            arm(&mut c);
            enter_world(&mut c, &mut r);
            put32(&mut c, ORIGIN + ORIGIN_SCALE, 1.0f32.to_bits());
            put_script(&mut c, K_FRAME, 5000);
            put32(&mut c, THIS + GS_BEFORE, 5000 - ticks);
            tick::set_for_test(&mut c, hz);
            a_rider_ground_state_enter(&mut c);
            f32::from_bits(c.bus.read32(RIDER + R_VEL))
        };
        // 60 Hz: 0.7 + 0.0125 * (ticks - 40), capped at 1.
        assert_eq!(factor(60, 20), 0.6f32);
        assert!(
            (factor(60, 60) - 0.95f32).abs() < 1e-5,
            "{}",
            factor(60, 60)
        );
        assert_eq!(factor(60, 400), 1.0f32);
        for n in [30u32, 60, 90] {
            assert_eq!(factor(120, 2 * n), factor(60, n), "120 Hz, {n} frames");
            assert_eq!(factor(240, 4 * n), factor(60, n), "240 Hz, {n} frames");
        }
    }

    // --- ComputeFrictionAccel. ------------------------------------------------------------

    fn typed_friction(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_rider_ground_state_compute_friction_accel(c);
        if c.pc == ra {
            c.bus.write32(OUT, c.f[0]);
        }
    }

    fn friction_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_0039_0000_0000 ^ 0x13_c878, 0);
        c.pc = 0x0013_c878;
        put_lit(c, LIT_FRICTION_SLOPE, -0.033333335);
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(PBLOCK);
        put32(c, THIS + GS_RIDER, RIDER);
        let m4 = pick(&mut r, &[2.0f32, 0.5, 4.0]);
        let m8 = pick(&mut r, &[5.0f32, 8.0, 1.0, 0.0]);
        put32(c, THIS + GS_FRICTION_A, m4.to_bits());
        put32(c, THIS + GS_FRICTION_B, m8.to_bits());
        let v = pick(&mut r, &[1.5f32, -0.5, 3.0, 0.0]).to_bits();
        put32(c, PBLOCK + P_COEFF_A, v);
        let v = pick(&mut r, &[0.25f32, 2.0, -1.0]).to_bits();
        put32(c, PBLOCK + P_COEFF_B, v);
        let old = r.next_u32();
        put32(c, RIDER + R_SLIP, old);
        put32(c, OUT, 0);
        // `a`: positive, in (-m4, 0], exactly -m4, between -m8 and -m4, at and below -m8.
        let a = pick(
            &mut r,
            &[
                3.0f32, 0.5, 0.0, -0.0, -0.5, -1.0, -m4, -3.0, -4.5, -m8, -9.0, -100.0, 100.0,
            ],
        );
        let b = pick(&mut r, &[2.0f32, 0.0, -2.0, 0.5, -0.0]);
        c.f[12] = a.to_bits();
        c.f[13] = b.to_bits();
        stale_vbase(c, seed, THIS + GS_RIDER);
    }

    /// `ComputeFrictionAccel`: `a` above zero with `b` positive and not, in `(-m4, 0]`, at `-m4`,
    /// on the deep-slip curve, at and below `-m8` (the clamp), `m8` zero (the slip's division);
    /// the result in `f0` and the slip word.
    #[test]
    fn rider_ground_state_compute_friction_accel_boundary() {
        fakes::boundary_mapped(
            typed_friction,
            SEEDS,
            &friction_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // --- ComputeCarveAccel. ---------------------------------------------------------------

    fn typed_carve(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_rider_ground_state_compute_carve_accel(c);
        if c.pc == ra {
            c.bus.write32(OUT, c.f[0]);
        }
    }

    fn carve_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_0039_0000_0000 ^ 0x13_d028, 0);
        c.pc = 0x0013_d028;
        arm(c);
        put_lit(c, LIT_CURVE_SCALE, 0.036);
        put_lit(c, LIT_STAT_SCALE, 4.0086374);
        put32(c, GAME_GP - GP_SPEED_CURVE, CURVE);
        let xs = [1.0f32, 2.0, 3.0, 4.0];
        let ys = [0.2f32, 0.5, 0.9, 0.4];
        for i in 0..4 {
            put32(c, CURVE + CURVE_X[i], xs[i].to_bits());
            put32(c, CURVE + CURVE_Y[i], ys[i].to_bits());
        }
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(VECTOR);
        put32(c, THIS + GS_RIDER, RIDER);
        let v = pick(&mut r, &[0.0f32, -1.0, 0.5, 2.0]).to_bits();
        put32(c, RIDER + R_SPEED_FACTOR, v);
        put32(c, RIDER + R_ATTRIB_A, 0x11 + (r.next_u32() & 0xff));
        put32(c, RIDER + R_ATTRIB_B, 0x22 + (r.next_u32() & 0xff));
        let v = pick(&mut r, &[1.5f32, -2.0, 0.25, 0.0]).to_bits();
        put32(c, VECTOR + 8, v);
        put32(c, OUT, 0);
        let a = pick(&mut r, &[3.0f32, -3.0, 0.5, -0.5, 0.0, 10.0, -10.0]);
        // `|b| * 0.036` lands before p0, in each band and past p3.
        let b = pick(
            &mut r,
            &[0.0f32, 20.0, -40.0, 70.0, 100.0, -150.0, 27.0, 28.0],
        );
        let carve = pick(&mut r, &[2.0f32, -2.0, 0.5, -0.25, 0.0]);
        c.f[12] = a.to_bits();
        c.f[13] = b.to_bits();
        c.f[14] = carve.to_bits();
        stale_vbase(c, seed, THIS + GS_RIDER);
    }

    /// `ComputeCarveAccel`: `a` and `c` of equal and opposite signs and zero (returns +0), the
    /// curve before p0, in each of the three bands and past p3 (near the band joins too), the
    /// back-end queries with the rider's two attribute words, the speed factor positive, zero
    /// and negative; the result in `f0`.
    #[test]
    fn rider_ground_state_compute_carve_accel_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(typed_carve, SEEDS, &carve_setup, fakes::kernel_map, &[]);
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for target in [0x0014_dc80u32, 0x0014_dd58, 0x0014_8e68] {
                assert!(h.iter().any(|k| k.0 == target), "{target:#x} not reached");
            }
        });
    }

    // --- ProbeGround. ---------------------------------------------------------------------

    fn typed_probe(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_rider_ground_state_probe_ground(c);
        if c.pc == ra {
            c.bus.write32(OUT, c.g[V0][0] as u32);
        }
    }

    /// The fixture: the rider, the objects and surfaces, 64 source contacts (the tag word at
    /// `+0x30` is the contact's index) and how many of them the fake overlap query reports.
    fn probe_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_0039_0000_0000 ^ 0x13_d1b8, 0);
        c.pc = 0x0013_d1b8;
        arm(c);
        put_lit(c, LIT_STEEP, 0.5);
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(OUT_CONTACT);
        c.g[A2][0] = sx(HEIGHT);
        put32(c, THIS + GS_RIDER, RIDER);
        put32(c, OUT, 0xdead_beef);
        put32(c, HEIGHT, 0x1234_5678);
        let pos = rand_vec(&mut r);
        put_vec(c, RIDER + R_POS, pos);
        let one = 1.0f32.to_bits();
        put_vec(c, RIDER + R_UP, [0, one, 0, 0]);
        put_vec(c, RIDER + R_FWD_REF, [0, 0, one, 0]);
        let side = rand_vec(&mut r);
        put_vec(c, RIDER + R_FRAME_SIDE, side);
        let v = pick(&mut r, &[0.0f32, 1.0, -2.0, 3.5, 10.0]).to_bits();
        put32(c, RIDER + R_PROBE_SPEED, v);
        put32(c, RIDER + R_ORIGIN_SOURCE, ORIGIN);
        let v = pick(&mut r, &[0.0f32, 1.0, 0.5, -1.0]).to_bits();
        put32(c, ORIGIN + ORIGIN_SCALE, v);
        let list = 0x6000 + (r.next_u32() & 0xff0);
        put32(c, RIDER + R_LIST, list);
        let hint = 0x7000 + (r.next_u32() & 0xff0);
        put32(c, RIDER + R_LIST_HINT, hint);
        // Old contents the function overwrites (so every store shows).
        for off in [
            R_UP_PREV,
            R_FRAME_FWD,
            R_FRAME_SIDE,
            R_GRAVITY,
            R_GROUND_POINT,
        ] {
            let q = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            put_vec(c, RIDER + off, q);
        }
        for off in [
            R_GROUND_ID,
            R_MATERIAL,
            R_GROUND_HEIGHT,
            R_BLEND_A,
            R_BLEND_B,
            R_CONTACT_FLAGS,
        ] {
            let v = r.next_u32();
            put32(c, RIDER + off, v);
        }

        // The hit objects (order words), the handler and the vtable, the surfaces.
        for k in 0..4u32 {
            let o = OBJS + 0x100 * k;
            put32(c, o + O_ORDER, pick(&mut r, &[1u32, 2, 3, 0xffff_fff0]));
            put32(
                c,
                o + O_HANDLER,
                if r.next_u32() % 4 == 0 { 0 } else { HANDLER },
            );
            let s = SURFS + 0x200 * k;
            put32(c, s + S_ID, pick(&mut r, &[1u32, 2, 5, 0xffff_fff0]));
            c.bus
                .write16(s + S_FLAGS, pick(&mut r, &[0u32, 1, 0x8002, 0xfffe]) as u16);
        }
        put32(c, HANDLER + HANDLER_VTABLE, VT);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VT + 0x150, delta as u16);
        put32(c, VT + 0x154, FAKE_METHOD);

        // The contacts. Normals dot the up vector (0,1,0) to 1, 0.6, 0.5 (the limit), 0.4, 0.2
        // or -1; the depths give equal and unequal scores around 0.5.
        let count = pick(&mut r, &[0u32, 1, 2, 3, 5, 8, 20, 64, 4, 6]);
        put_script(c, K_COUNT, count);
        let normals: [[f32; 3]; 6] = [
            [0.0, 1.0, 0.0],
            [0.0, 0.6, 0.8],
            [0.0, 0.5, 0.5],
            [0.9, 0.4, 0.0],
            [0.0, 0.2, 0.9],
            [0.0, -1.0, 0.0],
        ];
        for i in 0..64u32 {
            let base = CSRC + C_SIZE * i;
            for w in 0..0x20 {
                let v = r.next_u32();
                put32(c, base + 4 * w, v);
            }
            let p = rand_vec(&mut r);
            put_vec(c, base + C_POINT, p);
            let n = pick(&mut r, &normals);
            put_vec(
                c,
                base + C_NORMAL,
                [n[0].to_bits(), n[1].to_bits(), n[2].to_bits(), 0],
            );
            let vel = rand_vec(&mut r);
            put_vec(c, base + C_VEL, vel);
            put32(c, base + 0x30, i);
            let d = pick(&mut r, &[0.5f32, 0.25, 0.75, 0.5, 0.1, 1.0, 0.25, 0.75]);
            put32(c, base + C_DEPTH, d.to_bits());
            put32(
                c,
                base + C_MATERIAL,
                pick(&mut r, &[0xffff_ffffu32, 0, 1, 2]),
            );
            let o = pick(&mut r, &[0u32, 0, 1, 2, 3, 4]);
            put32(
                c,
                base + C_OBJECT,
                if o == 0 { 0 } else { OBJS + 0x100 * (o - 1) },
            );
            let s = pick(&mut r, &[0u32, 1, 2, 3, 4, 1]);
            put32(
                c,
                base + C_SURFACE,
                if s == 0 { 0 } else { SURFS + 0x200 * (s - 1) },
            );
        }
        stale_vbase(c, seed, THIS + GS_RIDER);
    }

    /// `ProbeGround`: no contact (the defaults, the frame), one contact, several (the first
    /// steep one replaces a flat best, the closest depth wins, equal depths tie-break by object
    /// order word, by having an object, by surface id), contacts with and without a surface (the
    /// ground id, blend, flags), with and without an object and a handler (the contact method's
    /// call), the material -1 and others, every normal direction; the up vector, the rebuilt
    /// frame and the offset length. The old frame's scratch below `sp` is not compared.
    #[test]
    fn rider_ground_state_probe_ground_boundary() {
        let sp = crate::difftest::SP;
        fakes::boundary_mapped(
            typed_probe,
            SEEDS,
            &probe_setup,
            fakes::kernel_map,
            &[sp - 0x2300..sp],
        );
    }

    #[test]
    fn rider_ground_state_probe_ground_forwards_the_fifth_hint_argument() {
        for (seed, hint) in [0, 0x0054_0e40, 0x8000_1000].into_iter().enumerate() {
            let mut c = crate::difftest::fresh();
            probe_setup(&mut c, seed as u32);
            put32(&mut c, RIDER + R_LIST_HINT, hint);
            c.g[T0][0] = 0x0054_c040;
            typed_probe(&mut c);
            assert_eq!(c.bus.read64(DATA + 0x30000), sx(hint));
        }
    }

    /// Typed side only: the fixtures reach no contact, contacts, and several different winners
    /// (the tag word of the copied contact).
    #[test]
    fn rider_ground_state_probe_ground_reaches() {
        let mut winners = BTreeSet::new();
        let mut results = BTreeSet::new();
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            probe_setup(&mut c, seed);
            put32(&mut c, OUT_CONTACT + 0x30, 0xffff_ffff);
            typed_probe(&mut c);
            results.insert(c.bus.read32(OUT));
            winners.insert(c.bus.read32(OUT_CONTACT + 0x30));
        }
        assert!(results.contains(&0) && results.contains(&1), "{results:?}");
        assert!(winners.len() >= 5, "{winners:?}");
    }
}
