//! `src/ai/motion/wipeoutmotion.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-wipeoutmotion-3`): one tick of the wiped-out rider tumbling along the ground
//! (`RiderWipeoutState_UpdateGround`, the C++ `cWipeoutMotion::stepGroundMotion`).
//!
//! The state's rider pointer is its `_vb$6cRider` word (a typed `VbPtr`, read once with `vbase`);
//! the rider's fields go through the typed `Rider`. The rest of the wipeout state, the surface
//! materials and the ground ray's hit record stay in guest RAM where the register-level code
//! reads them, through the named offsets below (the helpers and the shared offsets are those of
//! [`crate::wipeoutmotion`]). Calls into code that is still register-level (the animation category query, the axis alignment, the spray burst, the
//! air launch, the reset check, the world matrix, the hit object's virtual push and the ground
//! ray) are `gcall`s by address. The records a callee reads or fills are lent guest memory
//! (`scratch::lend`): the direction handed to the alignment and the impulse handed to the hit
//! object for their call alone, the ground ray's hit record for the ray and the hit handling.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order, the VU0 macro code
//! (add, subtract, scale, the four-lane dot product and length, the divide by the tick, the
//! `rsqrt` normalisation) through [`VuF32`] in the old instruction order. The vector scratch of
//! the old body (the stack copies between two VU0 operations) is a Rust value.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, VU0 register and accumulator leftovers, FCC leftovers, and the stale argument
//! registers the callees ignore (`GetLayerAnim` takes two arguments, the world matrix one).

use crate::abi::arg;
use crate::call::gcall;
use crate::ps2f::{FpuF32, VuF32};
use crate::ps2f::{floats, lanes};
use crate::wipeoutmotion::{
    AIR_LAUNCH, GP_APP, HIT_INORM, HIT_IPOS, HIT_IVEL, HIT_STYPE, SPRAY_BURST, V4, WS_RIDER,
    done_void, fp, lit, rd32, rdq, vadd, vdot, vscale, vsub, vu, wrq,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::race::rider_handler::{read_wipeout_motion, with_wipeout_motion};
use ssx3_game_base::race::{GameModule, Rider, read_rider, read_surf_prop, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, crate::call::Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `cRiderAnimBase_getCurrentAnimCategory(anim, layer)`.
pub const GET_LAYER_ANIM: u32 = 0x0031_1ae8;
/// `cRider_alignRiderAxis(rider, &normal, &direction, f12 = 2 * rate, f13 = 6.63 * rate)`.
pub const ALIGN_AXIS: u32 = 0x0012_1aa0;
/// `cRider_checkForReset(rider, 0, 1)`.
pub const CHECK_RESET: u32 = 0x0011_6120;
/// `cRider_updateOrientationImplicit(rider)` (the world matrix).
pub const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
/// `RiderWipeoutState_CastGroundRay(state, hit, dir)`: the float result is the depth.
pub const CAST_GROUND_RAY: u32 = 0x0013_8960;

// --- Guest data. -------------------------------------------------------------------------------

/// The rider offsets of the vectors a callee reads through a pointer into the rider.
const R_POSITION: u32 = 0x110;
const R_VELOCITY: u32 = 0x1e0;
const R_GROUND_NORMAL: u32 = 0x370;

/// The application object's world (`app + 0x84`) and its material table (`+0x44`).
const APP_WORLD: u32 = 0x84;

/// The ground hit: the hit object (`+0x50`) and the triangle (`+0x54`, its flags at `+0xa`).
const HIT_OBJECT: u32 = 0x50;
const HIT_TRI: u32 = 0x54;

/// The tumble's gravity direction (a quad in `.data`).
const GRAVITY_DIR: u32 = 0x004f_f160;

/// `.lit4` constants at `gp - off`.
const LIT_SPIN_SCALE: u32 = 0x7258; // 0.0125: the spin follows |vel| * this
const LIT_TICK: u32 = 0x7254; // 1 / 60
const LIT_SPIN_MIN: u32 = 0x7250; // 0.001
const LIT_CURVE_X: u32 = 0x724c; // 0.036: speed to curve position
const LIT_SLOW: u32 = 0x7248; // 1111.11: the stick poses below this speed
const LIT_STICK_FALL: u32 = 0x7244; // 0.0009
const LIT_NORMAL_BIAS: u32 = 0x7240; // 0.3
const LIT_MAX_SPEED: u32 = 0x723c; // 3333.33
const LIT_FRONT_BLEND: u32 = 0x7238; // 0.0036
const LIT_ALIGN_SCALE: u32 = 0x7234; // 6.632
const LIT_SPRING: u32 = 0x7230; // -2700

/// The ground ray's hit record (`tIntersectInfo`), lent to the ray and the hit handling.
const HIT_SIZE: u32 = 0x80;

// --- Helpers. ----------------------------------------------------------------------------------

/// A rider's float field as an FPU value.
fn rfl(c: &mut Cpu, rider: u32, get: impl FnOnce(&Rider) -> f32) -> FpuF32 {
    FpuF32::from_f32(read_rider(c, rider, get))
}

/// A rider's vector field as VU lanes.
fn rvec(c: &mut Cpu, rider: u32, get: impl FnOnce(&Rider) -> [f32; 4]) -> V4 {
    lanes(read_rider(c, rider, get))
}

/// Store VU lanes into a rider's vector field.
fn wvec(c: &mut Cpu, rider: u32, v: V4, set: impl FnOnce(&mut Rider, [f32; 4])) {
    with_rider(c, rider, |r| set(r, floats(v)));
}

/// `|v|` with the game's VU0 length sequence (`vsqrt`), as an FPU value.
fn vlen(v: V4) -> FpuF32 {
    fp(VuF32::sqrt(vdot(v, v)))
}

/// The friction curve at `x` (`points` the material's `(x, y)` pairs): the first / last point's
/// `y` outside the curve, else the linear interpolation between the two points around `x`.
fn friction_curve(points: [[f32; 2]; 4], x: FpuF32) -> FpuF32 {
    let px = |i: usize| FpuF32::from_f32(points[i][0]);
    let py = |i: usize| FpuF32::from_f32(points[i][1]);
    let p1x = px(1);
    let (x0, y0, x1, y1) = if !p1x.lt(x) {
        if x.lt(px(0)) {
            return py(0);
        }
        (px(0), py(0), p1x, py(1))
    } else {
        let p2x = px(2);
        if !p2x.lt(x) {
            (p1x, py(1), p2x, py(2))
        } else if px(3).lt(x) {
            return py(3);
        } else {
            (p2x, py(2), px(3), py(3))
        }
    };
    let t = x - x0;
    let width = x1 - x0;
    y0 + ((y1 - y0) * t).div(width)
}

/// `AirPredictor_StartLaunchIntoAir(rider->air, &rider->pos, &rider->vel, max speed)`, then the
/// state's in-air flag.
fn launch(c: &mut Cpu, state: u32, rider: u32, max_speed: FpuF32) -> R<()> {
    c.f[12] = max_speed.0;
    let air = read_rider(c, rider, |r| r.air_predictor);
    gcall(c, AIR_LAUNCH, [air, rider + R_POSITION, rider + R_VELOCITY])?;
    with_wipeout_motion(c, state, |s| s.force_natural_air = 1);
    Ok(())
}

// --- UpdateGround. -------------------------------------------------------------------------------

/// `void RiderWipeoutState_UpdateGround(state)` (0x137d18): one tick of the tumbling rider on the
/// ground (`dt = time scale / 60`). The spin vector eases toward `|vel| * 0.0125` (`len + (target -
/// len) * 5 * dt`, rescaled when longer than 0.001); the sliding velocity (the rider's relative
/// to the ground's) loses its part along the ground normal and is slowed by the surface's
/// friction curve (`curve(speed * 0.036) * 3 + 1.5`; blended toward 40 at low speed in the stick
/// poses 0x1d / 0x19 or with the root pose overridden; times how flat the ground is, at most
/// `1 / dt`); gravity (`-1800`) and the friction integrate into the position and velocity, the
/// speed is clamped, and the rider turns toward `front + vel * 0.0036`. Then a ground ray: a hit
/// takes the ground's velocity, normal, surface type and contact point, and by the rider's
/// penetration either pushes it out (deep: the velocity into the ground is removed), springs it
/// back (shallow) or launches it (more than 10 above); the push and the spring send the spray
/// burst; a hit object's owner gets the impulse (vtable slot `+0x158`); a "reset" material or a
/// triangle flagged 2 checks for a reset. A miss launches the rider into the air. At the end the
/// world matrix is rebuilt.
pub fn update_ground(c: &mut Cpu, state: u32) -> R<()> {
    ground_step(c, state)
}

fn ground_step(c: &mut Cpu, state: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let rider = vbase(c, state + WS_RIDER);
    let one = FpuF32::ONE;
    let zero = FpuF32::ZERO;

    // The spin eases toward |vel| * 0.0125: len + (target - len) * 5 * dt.
    let spin = read_wipeout_motion(c, state, |s| lanes(s.rider_ang_velocity));
    let len = vlen(spin);
    let tick = lit(c, LIT_TICK);
    let vel = rvec(c, rider, |r| r.velocity);
    let target = vlen(vel) * lit(c, LIT_SPIN_SCALE);
    let rate = rfl(c, rider, |r| r.time_scale);
    let spin_min = lit(c, LIT_SPIN_MIN);
    let dt = rate * tick;
    let five = FpuF32(0x40a0_0000);
    let eased = len + ((target - len) * five) * dt;
    if spin_min.lt(len) {
        let k = eased.div(len);
        let scaled = floats(vscale(spin, vu(k)));
        with_wipeout_motion(c, state, |s| s.rider_ang_velocity = scaled);
    }

    // The sliding velocity and the surface's friction.
    let app = rd32(c, gp.wrapping_sub(GP_APP));
    let world = rd32(c, app + APP_WORLD);
    let materials = c.read_object::<GameModule, _>(world, |g| g.surf_prop_cache);
    let surface = read_rider(c, rider, |r| r.surface_type) as u32;
    let material = read_surf_prop(c, materials, |t| t.surf_data[surface as usize]);
    let ground_vel = rvec(c, rider, |r| r.ground_velocity);
    let relative = vsub(vel, ground_vel);
    let normal = rvec(c, rider, |r| r.ground_normal);
    let along = fp(vdot(relative, normal));
    let curve_x = lit(c, LIT_CURVE_X);
    let normal = rvec(c, rider, |r| r.ground_normal);
    let part = vscale(normal, vu(along));
    let tangent = vsub(relative, part);
    let speed = vlen(tangent);
    let x = speed * curve_x;
    let curve = friction_curve(material.slip_friction, x);

    // friction = curve * 3 + 1.5; at low speed in a stick pose, blend toward 40 by
    // (1 - speed * 0.0009)^4.
    let three = FpuF32(0x4040_0000);
    let half_more = FpuF32(0x3fc0_0000);
    let mut friction = curve * three + half_more;
    if speed.lt(lit(c, LIT_SLOW)) {
        let mut stick = read_rider(c, rider, |r| r.use_root_pose_override) != 0;
        if !stick {
            let anim = read_rider(c, rider, |r| r.rider_anim);
            stick = ssx3_game_animation::root_rotation::call_layer_anim_entry(c, anim, 2)? == 0x1d;
            if !stick {
                let anim = read_rider(c, rider, |r| r.rider_anim);
                stick =
                    ssx3_game_animation::root_rotation::call_layer_anim_entry(c, anim, 2)? == 0x19;
            }
        }
        if stick {
            let fall = lit(c, LIT_STICK_FALL);
            let q = one - speed * fall;
            let q = q * q;
            let q = q * q;
            let keep = one - q;
            let forty = FpuF32(0x4220_0000);
            friction = q * forty + keep * friction;
        }
    }

    // friction *= clamp(normal.z + 0.3, 0, 1); at most 1 / dt.
    let nz = rfl(c, rider, |r| r.ground_normal[2]);
    let bias = lit(c, LIT_NORMAL_BIAS);
    let flat = nz + bias;
    let clamp = if zero.le(flat) { flat.min(one) } else { zero };
    let cap = one.div(dt);
    friction = friction * clamp;
    if cap.lt(friction) {
        friction = cap;
    }

    // acc = gravity * -1800 + tangent * -friction; pos += vel * dt; vel += acc * dt; the speed
    // is clamped.
    let gravity = rdq(c, GRAVITY_DIR);
    let gravity = vscale(gravity, VuF32(0xc4e1_0000));
    let max_speed = lit(c, LIT_MAX_SPEED);
    let drag = vscale(tangent, vu(-friction));
    let acc = vadd(gravity, drag);
    let vel = rvec(c, rider, |r| r.velocity);
    let step = vscale(vel, vu(dt));
    let pos = rvec(c, rider, |r| r.position);
    wvec(c, rider, vadd(pos, step), |r, v| r.position = v);
    let gain = vscale(acc, vu(dt));
    let vel = vadd(vel, gain);
    wvec(c, rider, vel, |r, v| r.velocity = v);
    let top = vlen(vel);
    if max_speed.lt(top) {
        let k = max_speed.div(top);
        wvec(c, rider, vscale(vel, vu(k)), |r, v| r.velocity = v);
    }

    // Turn toward normalize(front + vel * 0.0036).
    let front = rvec(c, rider, |r| r.matrix[1]);
    let blend = lit(c, LIT_FRONT_BLEND);
    let align = lit(c, LIT_ALIGN_SCALE);
    let vel = rvec(c, rider, |r| r.velocity);
    let ahead = vscale(vel, vu(blend));
    let aim = vadd(front, ahead);
    let inv = VuF32::rsqrt(VuF32::ONE, vdot(aim, aim));
    let direction = vscale(aim, inv);
    let rate = rfl(c, rider, |r| r.time_scale);
    c.f[12] = (rate + rate).0;
    c.f[13] = (rate * align).0;
    lend(c, 0x10, |c, at| {
        wrq(c, at, direction);
        crate::rider_14::call_rider_update_orientation(
            c,
            rider,
            rider + R_GROUND_NORMAL,
            at,
            c.f[12],
            c.f[13],
        )
    })?;

    // The ground ray, into a lent hit record.
    lend(c, HIT_SIZE, |c, hit| {
        c.lend_at(&[state], |c| {
            crate::wipeoutmotion::call_cast_ground_ray(c, state, hit, rider + R_GROUND_NORMAL)
        })?;
        let depth = FpuF32(c.f[0]);
        if zero.le(depth) {
            let g = Ground {
                state,
                rider,
                hit,
                penetration: FpuF32::from_f32(material.powder_depth3_g),
                relative,
                dt,
                max_speed,
            };
            ground_hit(c, &g)
        } else {
            launch(c, state, rider, max_speed)
        }
    })?;
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;
    Ok(())
}

/// What the ground hit needs from the step: the state, the rider, the (lent) hit record,
/// the penetration factor of the material the rider was on (it limits the push), the sliding velocity
/// at the start of the tick, the tick and the top speed.
struct Ground {
    state: u32,
    rider: u32,
    hit: u32,
    penetration: FpuF32,
    relative: V4,
    dt: FpuF32,
    max_speed: FpuF32,
}

/// The ground ray hit: take the ground, react to the penetration, push the hit object's owner,
/// check for a reset.
fn ground_hit(c: &mut Cpu, g: &Ground) -> R<()> {
    let (rider, hit) = (g.rider, g.hit);
    let zero = FpuF32::ZERO;
    let hit_velocity = rdq(c, hit + HIT_IVEL);
    wvec(c, rider, hit_velocity, |r, v| r.ground_velocity = v);
    let hit_ground_normal = rdq(c, hit + HIT_INORM);
    wvec(c, rider, hit_ground_normal, |r, v| r.ground_normal = v);
    let surface = rd32(c, hit + HIT_STYPE);
    with_rider(c, rider, |r| r.surface_type = surface as i32);
    let hit_point = rdq(c, hit + HIT_IPOS);
    wvec(c, rider, hit_point, |r, v| r.ground_contact_point = v);

    // The height over the ground.
    let pos = rvec(c, rider, |r| r.position);
    let at = rdq(c, hit + HIT_IPOS);
    let offset = vsub(pos, at);
    let normal = rvec(c, rider, |r| r.ground_normal);
    let snow_offset = fp(vdot(offset, normal)).to_f32();
    with_rider(c, rider, |r| r.snow_offset = snow_offset);

    // The penetration along the hit normal against the limit (model scale times the factor).
    let factor = g.penetration;
    let model = read_rider(c, rider, |r| r.anim_model);
    let scale = FpuF32::from_f32(read_model(c, model, |m| m.scale[0]));
    let pos = rvec(c, rider, |r| r.position);
    let at = rdq(c, hit + HIT_IPOS);
    let offset = vsub(pos, at);
    let limit = scale * factor;
    let hit_normal = rdq(c, hit + HIT_INORM);
    let pen = fp(vdot(offset, hit_normal));

    let mut spray = None;
    if pen.lt(-limit) {
        // Deep: drop the velocity into the ground, push out to the limit.
        let hit_vel = rdq(c, hit + HIT_IVEL);
        let spray_speed = vlen(hit_vel);
        let vel = rvec(c, rider, |r| r.velocity);
        let into = fp(vdot(vel, hit_normal));
        if into.lt(zero) {
            let part = vscale(hit_normal, vu(into));
            let vel = rvec(c, rider, |r| r.velocity);
            wvec(c, rider, vsub(vel, part), |r, v| r.velocity = v);
        }
        let depth = pen + limit;
        let out = vscale(hit_normal, vu(depth));
        let pos = rvec(c, rider, |r| r.position);
        wvec(c, rider, vsub(pos, out), |r, v| r.position = v);
        spray = Some(spray_speed);
    } else if pen.lt(zero) {
        // Shallow: spring back, vel += n * dt * (pen * -2700 / limit - vel . n).
        let k = lit(c, LIT_SPRING);
        let pushed = pen * k;
        let vel = rvec(c, rider, |r| r.velocity);
        let spray_speed = vlen(vel);
        let normal = rvec(c, rider, |r| r.ground_normal);
        let into = fp(vdot(vel, normal));
        let q = pushed.div(limit) - into;
        let q = g.dt * q;
        let kick = vscale(normal, vu(q));
        wvec(c, rider, vadd(vel, kick), |r, v| r.velocity = v);
        spray = Some(spray_speed);
    } else if FpuF32(0x4120_0000).lt(pen) {
        // More than 10 above: drop the velocity into the ground, launch.
        let vel = rvec(c, rider, |r| r.velocity);
        let normal = rvec(c, rider, |r| r.ground_normal);
        let into = fp(vdot(vel, normal));
        if into.lt(zero) {
            let part = vscale(normal, vu(into));
            wvec(c, rider, vsub(vel, part), |r, v| r.velocity = v);
        }
        launch(c, g.state, rider, g.max_speed)?;
    }
    if let Some(spray_speed) = spray {
        let handler = read_rider(c, rider, |r| r.rider_handler);
        let material = rd32(c, hit + HIT_STYPE);
        c.f[12] = spray_speed.0;
        gcall(c, SPRAY_BURST, [handler, hit, hit + HIT_INORM, material])?;
    }

    // The hit object's owner takes the impulse (v - vel + groundVel) / dt.
    let object = rd32(c, hit + HIT_OBJECT);
    if object != 0 {
        let owner = rd32(c, object + 0xc);
        if owner != 0 {
            let vt = rd32(c, owner + 0xc);
            let delta = c.lh(vt.wrapping_add(0x158)) as u32;
            let vel = rvec(c, rider, |r| r.velocity);
            let lost = vsub(g.relative, vel);
            let ground_vel = rvec(c, rider, |r| r.ground_velocity);
            let moved = vadd(lost, ground_vel);
            let inv = VuF32::div(VuF32::ONE, vu(g.dt));
            let impulse = vscale(moved, inv);
            let f = rd32(c, vt.wrapping_add(0x15c));
            lend(c, 0x10, |c, at| {
                wrq(c, at, impulse);
                gcall(c, f, [owner.wrapping_add(delta), hit, at, vt])
            })?;
        }
    }

    // A "reset" ground material, or a triangle flagged 2: check for a reset.
    let gp = c.g[GP][0] as u32;
    let app = rd32(c, gp.wrapping_sub(GP_APP));
    let world = rd32(c, app + APP_WORLD);
    let materials = c.read_object::<GameModule, _>(world, |g| g.surf_prop_cache);
    let index = rd32(c, hit + HIT_STYPE);
    let mut reset = read_surf_prop(c, materials, |t| {
        t.surf_data[index as usize].is_reset_surface
    }) != 0;
    if !reset {
        let tri = rd32(c, hit + HIT_TRI);
        if tri != 0 {
            reset = c.lh(tri + 0xa) as u32 & 2 != 0;
        }
    }
    if reset {
        crate::race_state::call_rider_check_reset_path(c, rider, 0, 1)?;
    }
    Ok(())
}

fn a_update_ground(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = update_ground(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0013_7d18,
    a_update_ground,
    "RiderWipeoutState_UpdateGround",
)];

#[cfg(test)]
mod tests {
    const WORLD_MATERIALS: u32 = 0x44;

    /// The wipeout part's in-air flag and spin vector the fixtures write raw.
    const WS_IN_AIR: u32 = 0x4;
    const WS_SPIN: u32 = 0x30;

    /// The rider offsets the fixtures write raw.
    const R_GROUND_VELOCITY: u32 = 0x3d0;
    const R_TIME_SCALE: u32 = 0x300;
    const R_ROOT_OVERRIDE: u32 = 0x150;
    const R_FRONT: u32 = 0x1b0;
    const R_ANIM: u32 = 0x784;
    const R_HANDLER: u32 = 0x77c;
    const R_MODEL: u32 = 0x780;
    const R_AIR_PREDICTOR: u32 = 0x788;
    const R_SURFACE_TYPE: u32 = 0x438;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 400;
    /// The gate word of the fakes (the real bodies run when it is off).
    const GATE: u32 = DATA + 0x6620;
    const MAGIC: u32 = 0x5e07_0062;

    /// The fixture area.
    const FIX: u32 = DATA + 0x1_0000;
    /// What the fakes record (the arguments of every call, and what they read through
    /// pointers): a counter and 0x60-byte entries.
    const SINK_N: u32 = FIX;
    const SINK: u32 = FIX + 0x40;
    const SINK_STRIDE: u32 = 0x60;
    /// The script of the fakes: the animation category, the ground ray's depth.
    const CFG_ANIM: u32 = FIX + 0x1100;
    const CFG_DEPTH: u32 = FIX + 0x1104;
    /// The wipeout state, rider, model, controller, handler, air predictor.
    const STATE: u32 = FIX + 0x2000;
    const RIDER: u32 = FIX + 0x3000;
    const MODEL: u32 = FIX + 0x4000;
    const ANIM: u32 = FIX + 0x5400;
    const HANDLER: u32 = FIX + 0x5000;
    const PREDICTOR: u32 = FIX + 0x5800;
    /// The application object, its world and the material table (four materials).
    const APP: u32 = FIX + 0x6200;
    const WORLD: u32 = FIX + 0x6400;
    /// A surface material (0xb0 bytes): the penetration factor (`+0x18`), the reset flag (`+0x44`)
    /// and the friction curve's four `(x, y)` points (from `+0x90`).
    const MAT_SIZE: u32 = 0xb0;
    const MAT_PEN: u32 = 0x18;
    const MAT_RESET: u32 = 0x44;
    const MAT_CURVE: u32 = 0x90;
    const MATS: u32 = FIX + 0x8000;
    /// The hit object, its owner, the owner's vtable, a triangle.
    const OBJ: u32 = FIX + 0x7000;
    const OWNER: u32 = FIX + 0x7100;
    const VT_OWNER: u32 = FIX + 0x7200;
    const TRI: u32 = FIX + 0x7400;
    /// The hit record the faked ground ray copies into the frame.
    const HIT_SRC: u32 = FIX + 0x7800;

    /// A guest function with an override slot, the target of the owner's virtual push.
    const SLOT_FORCE: u32 = 0x0015_d050;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> f32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn put_f(c: &mut Cpu, a: u32, v: f32) {
        c.bus.write32(a, v.to_bits());
    }

    fn put_v(c: &mut Cpu, a: u32, v: [f32; 4]) {
        put_vec(c, a, v.map(f32::to_bits));
    }

    fn put_lit(c: &mut Cpu, off: u32, v: f32) {
        c.bus.write32(GAME_GP - off, v.to_bits());
    }

    /// Record words in the next sink entry.
    fn sink(c: &mut Cpu, words: &[u32]) {
        let n = c.bus.read32(SINK_N);
        let at = SINK + SINK_STRIDE * n;
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(at + 4 * i as u32, *w);
        }
        c.bus.write32(SINK_N, n + 1);
    }

    fn quad(c: &mut Cpu, at: u32) -> [u32; 4] {
        let q = c.bus.read128(at);
        [
            q as u32,
            (q >> 32) as u32,
            (q >> 64) as u32,
            (q >> 96) as u32,
        ]
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn reg(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// A pointer into the stack window as one token: the two sides lay their stack buffers out
    /// differently.
    fn tok(p: u32) -> u32 {
        let sp = crate::difftest::SP;
        if (sp - 0x4000..sp).contains(&p) {
            0x5ac
        } else {
            p
        }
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
            }
        };
    }

    gated_fakes! {
        fake_layer s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            let (anim, layer) = (reg(c, A0), reg(c, A1));
            sink(c, &[0x311ae8, anim, layer]);
            let v = c.bus.read32(CFG_ANIM);
            answer(c, v)
        };
        fake_align s00 OVERRIDE_00121AA0 f_00121aa0__generated |c| {
            let (rider, normal, dir) = (reg(c, A0), reg(c, A1), reg(c, A2));
            let n = quad(c, normal);
            let d = quad(c, dir);
            let (f12, f13) = (c.f[12], c.f[13]);
            sink(c, &[
                0x121aa0, rider, normal, tok(dir), f12, f13,
                n[0], n[1], n[2], n[3], d[0], d[1], d[2], d[3],
            ]);
            answer(c, 0)
        };
        fake_cast s01 OVERRIDE_00138960 f_00138960__generated |c| {
            let (state, hit, normal) = (reg(c, A0), reg(c, A1), reg(c, A2));
            sink(c, &[0x138960, state, tok(hit), normal]);
            for i in 0..0x20u32 {
                let w = c.bus.read32(HIT_SRC + 4 * i);
                c.bus.write32(hit + 4 * i, w);
            }
            c.f[0] = c.bus.read32(CFG_DEPTH);
            c.pc = c.g[RA][0] as u32;
        };
        fake_spray s00 OVERRIDE_00111AA0 f_00111aa0__generated |c| {
            let (handler, hit, normal, material) = (reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3));
            let f12 = c.f[12];
            let p = quad(c, hit);
            let n = quad(c, normal);
            sink(c, &[
                0x111aa0, handler, tok(hit), tok(normal), material, f12,
                p[0], p[1], p[2], p[3], n[0], n[1], n[2], n[3],
            ]);
            answer(c, 0)
        };
        fake_launch s00 OVERRIDE_001135B8 f_001135b8__generated |c| {
            let (air, pos, vel) = (reg(c, A0), reg(c, A1), reg(c, A2));
            let f12 = c.f[12];
            let p = quad(c, pos);
            let v = quad(c, vel);
            sink(c, &[
                0x1135b8, air, pos, vel, f12,
                p[0], p[1], p[2], p[3], v[0], v[1], v[2], v[3],
            ]);
            answer(c, 0)
        };
        fake_reset s00 OVERRIDE_00116120 f_00116120__generated |c| {
            let (rider, a1, a2) = (reg(c, A0), reg(c, A1), reg(c, A2));
            sink(c, &[0x116120, rider, a1, a2]);
            answer(c, 0)
        };
        fake_matrix s00 OVERRIDE_0011E098 f_0011e098__generated |c| {
            let rider = reg(c, A0);
            sink(c, &[0x11e098, rider]);
            answer(c, 0x77)
        };
        fake_force s01 OVERRIDE_0015D050 f_0015d050__generated |c| {
            let (this, hit, force, vt) = (reg(c, A0), reg(c, A1), reg(c, A2), reg(c, A3));
            let v = quad(c, force);
            sink(c, &[0x15d050, this, tok(hit), tok(force), vt, v[0], v[1], v[2], v[3]]);
            answer(c, 0)
        };
    }

    fn normalized(r: &mut Rng) -> [f32; 4] {
        let mut v = [0.0f32; 4];
        loop {
            for x in v.iter_mut().take(3) {
                *x = f32::from_bits(r.f32(1.0));
            }
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if l > 0.2 {
                for x in v.iter_mut().take(3) {
                    *x /= l;
                }
                return v;
            }
        }
    }

    /// The fixture of one tick.
    fn world(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        put32(c, SINK_N, 0);
        fill(c, r, STATE, 0x40);
        fill(c, r, RIDER, 0x200);
        fill(c, r, MODEL, 0x60);
        fill(c, r, MATS, 0xb0);
        fill(c, r, TRI, 0x10);
        fill(c, r, OBJ, 0x10);
        fill(c, r, OWNER, 0x10);
        fill(c, r, VT_OWNER, 0x80);
        fill(c, r, HIT_SRC, 0x20);
        put32(c, STATE + WS_IN_AIR, r.next_u32());
        put32(c, STATE + WS_RIDER, RIDER);

        // The spin: zero or tiny (no rescale) and long ones.
        let spin = [0.0f32, 0.0001, -3.0, 5.0, 0.2];
        let v = [pickf(r, &spin), pickf(r, &spin), pickf(r, &spin), 0.0];
        put_v(c, STATE + WS_SPIN, v);

        // The ground velocity u, the sliding velocity t, vel = t + u.
        let big = [0.0f32, 0.0, 50.0, -50.0, 3000.0, -3000.0];
        let u = [pickf(r, &big), pickf(r, &big), 0.0, 0.0];
        let tc = [
            -1500.0f32, -800.0, -300.0, -40.0, -10.0, 0.0, 10.0, 40.0, 300.0, 800.0, 1500.0,
        ];
        let vz = [-600.0f32, -50.0, 0.0, 50.0, 600.0];
        let t = [pickf(r, &tc), pickf(r, &tc) + 1.0, pickf(r, &vz), 0.0];
        let vel = [t[0] + u[0], t[1] + u[1], t[2] + u[2], 0.0];
        let n = [
            pickf(r, &[0.0, 0.0, 0.3]),
            pickf(r, &[0.0, 0.3]),
            pickf(r, &[1.0, 1.0, 0.2, -0.5]),
            0.0,
        ];
        put_v(c, RIDER + R_VELOCITY, vel);
        put_v(c, RIDER + R_GROUND_VELOCITY, u);
        put_v(c, RIDER + R_GROUND_NORMAL, n);
        let ts = pickf(r, &[1.0, 1.0, 0.5, 2.0, 0.0]);
        put_f(c, RIDER + R_TIME_SCALE, ts);
        let on = pick(r, &[0, 0, 1]);
        put32(c, RIDER + R_ROOT_OVERRIDE, on);
        let front = [
            f32::from_bits(r.f32(1.0)),
            f32::from_bits(r.f32(1.0)),
            1.0,
            0.0,
        ];
        put_v(c, RIDER + R_FRONT, front);
        put32(c, RIDER + R_ANIM, ANIM);
        put32(c, RIDER + R_HANDLER, HANDLER);
        put32(c, RIDER + R_MODEL, MODEL);
        put32(c, RIDER + R_AIR_PREDICTOR, PREDICTOR);
        let surface = r.next_u32() % 4;
        put32(c, RIDER + R_SURFACE_TYPE, surface);
        let scale = pickf(r, &[1.0, 2.0, 0.5]);
        put_f(c, MODEL + 0x140, scale);

        // The literals (the game's values; the tick, the top speed and the slow limit also
        // odd ones, so the cap on the friction and the speed clamp are reached).
        let tick = pickf(r, &[0.016666668, 0.016666668, 0.016666668, 0.5, 0.2]);
        put_lit(c, LIT_SPIN_SCALE, 0.0125);
        put_lit(c, LIT_TICK, tick);
        put_lit(c, LIT_SPIN_MIN, 0.001);
        put_lit(c, LIT_CURVE_X, 0.036);
        let slow = pickf(r, &[1111.111, 1111.111, 1111.111, 100.0]);
        put_lit(c, LIT_SLOW, slow);
        put_lit(c, LIT_STICK_FALL, 0.0009);
        put_lit(c, LIT_NORMAL_BIAS, 0.3);
        let max = pickf(r, &[3333.3335, 3333.3335, 3333.3335, 300.0, 50.0]);
        put_lit(c, LIT_MAX_SPEED, max);
        put_lit(c, LIT_FRONT_BLEND, 0.0036);
        put_lit(c, LIT_ALIGN_SCALE, 6.632_252);
        put_lit(c, LIT_SPRING, -2700.0);
        let gravity = if r.next_u32() % 4 == 0 {
            [0.0, 0.0, 1.0, 0.0]
        } else {
            let mut g = normalized(r);
            g[2] = 1.0;
            g
        };
        put_v(c, GRAVITY_DIR, gravity);

        // The materials: the friction curve (ascending points, now and then arbitrary ones),
        // the penetration factor, the reset flag.
        for i in 0..4u32 {
            let m = MATS + MAT_SIZE * i;
            fill(c, r, m, 0x2c);
            put_f(c, m + MAT_PEN, pickf(r, &[1.0, 4.0, 0.25, 2.0, 0.0]));
            put32(c, m + MAT_RESET, pick(r, &[0, 0, 1, 0x77]));
            let ys = [0.0f32, 0.5, 1.0, 1.5, 2.0];
            let mut x = pickf(r, &[0.5, 2.0, 5.0]);
            for p in 0..4u32 {
                let px = if r.next_u32() % 10 == 0 {
                    f32::from_bits(r.f32(40.0))
                } else {
                    x
                };
                put_f(c, m + MAT_CURVE + 8 * p, px);
                put_f(c, m + MAT_CURVE + 8 * p + 4, pickf(r, &ys));
                x += pickf(r, &[0.0, 1.0, 4.0, 6.0]);
            }
        }
        put32(c, GAME_GP - GP_APP, APP);
        put32(c, APP + APP_WORLD, WORLD);
        put32(c, WORLD + WORLD_MATERIALS, MATS);

        // The ground ray's answer: a miss (a launch), or a hit placed so that the penetration
        // is deep, shallow, small, none or large (the position after the integration is
        // `pos + vel * dt`).
        let anim = pick(r, &[0x1d, 0x19, 0, 5]);
        put32(c, CFG_ANIM, anim);
        let depth = pickf(r, &[-1.0, 0.0, 0.5, 2.0, 3.0, 3.0]);
        let depth = if r.next_u32() % 16 == 0 { -0.0 } else { depth };
        put_f(c, CFG_DEPTH, depth);
        let dt = ts * tick;
        let pos = [
            f32::from_bits(r.f32(200.0)),
            f32::from_bits(r.f32(200.0)),
            f32::from_bits(r.f32(200.0)),
            0.0,
        ];
        put_v(c, RIDER + R_POSITION, pos);
        let after = [
            pos[0] + vel[0] * dt,
            pos[1] + vel[1] * dt,
            pos[2] + vel[2] * dt,
        ];
        let hn = normalized(r);
        let off = pickf(
            r,
            &[-20.0, -3.0, -0.2, 0.0, 0.1, 4.0, 9.5, 10.5, 30.0, -0.5, 1.0],
        );
        let at = [
            after[0] - hn[0] * off,
            after[1] - hn[1] * off,
            after[2] - hn[2] * off,
            0.0,
        ];
        put_v(c, HIT_SRC + HIT_IPOS, at);
        put_v(c, HIT_SRC + HIT_INORM, hn);
        let hv = [
            f32::from_bits(r.f32(50.0)),
            f32::from_bits(r.f32(50.0)),
            f32::from_bits(r.f32(50.0)),
            0.0,
        ];
        put_v(c, HIT_SRC + HIT_IVEL, hv);
        let material = r.next_u32() % 4;
        put32(c, HIT_SRC + HIT_STYPE, material);
        let obj = pick(r, &[0, OBJ, OBJ, OBJ]);
        put32(c, HIT_SRC + HIT_OBJECT, obj);
        let tri = pick(r, &[0, TRI, TRI]);
        put32(c, HIT_SRC + HIT_TRI, tri);
        let flags = pick(r, &[0, 2, 1, 3, 4]);
        c.bus.write16(TRI + 0xa, flags as u16);
        let owner = pick(r, &[0, OWNER, OWNER]);
        put32(c, OBJ + 0xc, owner);
        put32(c, OWNER + 0xc, VT_OWNER);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VT_OWNER + 0x158, delta as u16);
        put32(c, VT_OWNER + 0x15c, SLOT_FORCE);
    }

    /// RiderWipeoutState_UpdateGround: the spin rescaled or not; the friction curve's five
    /// ranges (points around this seed's tangential speed, some arbitrary, a zero width); the
    /// stick poses (root pose override, animation 0x1d / 0x19 / other) at low and high speed;
    /// the ground steep, mid and flat; the friction capped at `1 / dt` (a long tick); the speed
    /// clamp (a low top speed); the ground ray missing (launch) or hitting with a deep, shallow,
    /// small or large (launch) penetration and the velocity into or out of the ground (a limit
    /// of zero too); the hit object none / ownerless / with a push; a reset material or a
    /// triangle flagged 2. Not reached: a callee that unwinds (the fakes always return).
    #[test]
    fn update_ground_boundary() {
        fakes::boundary_mapped(
            a_update_ground,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0062, 0);
                c.pc = 0x0013_7d18;
                world(c, &mut r);
                c.g[A0][0] = sx(STATE);
                // Odd seeds: the state's `_vb$6cRider` word is a live typed word with wrong
                // bytes behind it (after every raw write), so a raw read of it fails the test.
                if seed % 2 == 1 {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(
                        c,
                        STATE + WS_RIDER,
                    );
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}
