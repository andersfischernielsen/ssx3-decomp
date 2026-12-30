//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-7`): the four `SaveState` thunks (hand-plant, air, railslide and
//! ground), `RiderAirState_Enter` and `PlayLandAnim2`, the ground state's `PostUpdate` and
//! `CollideWalls`, and the object-pointer merge sort (`ObjPtrArray_MergeSort` / `_Sort`).
//!
//! The rider's fields go through the typed rider (`read_rider` / `with_rider`); the rest of the
//! guest state stays in guest RAM at its address and layout (the register-level code still reads
//! it), through the named offsets below. Calls into code that is still register-level are
//! `gcall`s by address (the merge sort's recursion too), so the call logs match the old bodies'.
//! The rider pointer is re-read from the state wherever the old body reloaded it.
//!
//! Floats: FPU arithmetic and compares go through [`FpuF32`] (the old operation order, the PS2
//! compare order), the VU0 macro code (vector scale, add, subtract, the four-lane dot, `vsqrt`,
//! `vrsqrt` normalise) through [`VuF32`] lane by lane in the old instruction order. `f12`/`f13`
//! are set exactly where the old bodies set them (`PostUpdate` sets `f12 = -1` for
//! `Rider_LaunchIntoAir`, `Enter` sets `f12` for `AirPredictor_Prime`, `PlayLandAnim2` sets
//! `f12 = -1` for `AnimController_PlayAnim`) and never touched elsewhere.
//!
//! Buffers a register-level callee reads are lent guest memory
//! ([`ssx3_game_base::scratch::lend`]) for the time of their calls: `PostUpdate`'s wipeout
//! record (six quads, handed over with `t0`); `CollideWalls`' contact record (0x80 bytes, `+0x10`
//! the normal, `+0x20` the velocity, `+0x4c` the material, `+0x50` the hit object) with the hull
//! after it (`+8` a flag word, `+0x10` the sweep direction) for the whole sweep, the push vector
//! for `Rider_Translate` and the impact record (position, direction, normal, the into-wall speed
//! at `+0x30`) for `Rider_HandleImpact`. The rest of the old frames' scratch (the vector
//! temporaries, the saved registers) is Rust values.
//!
//! The merge sort answers into the temporary array (`a2`): the old body's recursion sorts the
//! first half into the upper part of it and the second half into the array itself, then merges
//! into the temporary. The recursion stays a `gcall` by address (this unit's own table entry).
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0`-`s7`/`fp`/`f20`/`f21`,
//! VU0 register / accumulator / Q / FCC leftovers, and the stale argument registers the callees
//! do not read (`a3` and up of most calls). Kernel services: none.

use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{read_ground_motion, with_air_motion};
use ssx3_game_base::race::{GameModule, read_rider, read_surf_prop, with_rider, with_sphere_tree};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. --------------------------------------------------

/// `Rider_LaunchIntoAir(rider)` (the slew step in `f12`).
const LAUNCH_INTO_AIR: u32 = 0x0011_4298;
/// `Rider_StartWipeout(rider, 0x168, 0, material)` (the record in `t0`).
const START_WIPEOUT: u32 = 0x0010_eb30;
/// `Rider_UpdateBounds(rider, flag)`.
const UPDATE_BOUNDS: u32 = 0x0011_e150;
/// `SSXAudioSystem_PlayTakeoffSound(audio, rider)`.
const PLAY_TAKEOFF_SOUND: u32 = 0x0029_4170;
const RIDER_HANDLE_IMPACT: u32 = 0x0010_5d98;
/// `SSXAudioSystem_GetInstance()` / `SSXAudioSystem_PlayGroundWallHitSound(audio, rider)`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_PLAY_WALL_HIT: u32 = 0x0029_89a8;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x848`: the app's game object (`+0x84` the game, whose `+0x44` is the material table of
/// 0xb0-byte entries). `gp + 0x410`: the audio system.
const GP_GAME: u32 = 0x848;
const APP_GAME_MODULE: u32 = 0x84;
const MATERIAL_SIZE: u32 = 0xb0;
const GP_AUDIO: u32 = 0x410;
/// `gp - 0x1f94`: the full collision mask the ground state's wall query runs under.
const GP_WALL_MASK: u32 = 0x1f94;

/// `.lit4` constants at `gp - off`.
const LIT_AIR_LAUNCH: u32 = 0x71d8;
const LIT_HARD_LANDING: u32 = 0x719c;
const LIT_PI: u32 = 0x7198;
const LIT_MEDIUM_LANDING: u32 = 0x7194;
const LIT_SPEED_RATIO_TOP: u32 = 0x6fac;
const LIT_HEAD_ON: u32 = 0x6fa0;
const LIT_PUSH_OUT: u32 = 0x6f9c;
const LIT_BOUNCE_SCALE: u32 = 0x6f98;
const LIT_MIN_BOUNCE: u32 = 0x6f94;

/// The air state (`AirMotion`): the "came from the air" flag (`+0`, `is_land_vel_align`) is a
/// named field; the rider (`+4`) is the part's `_vb$6cRider` word. The ground state
/// (`GroundMotion`): the leaving flag (`+0xc`, `force_natural_air`) is named; the rider
/// (`+0x18`) is its `_vb$6cRider` word. Both are read with `vbase` (typed words once the handler
/// adopts them), once per call.
const AS_RIDER: u32 = 0x4;
const GS_RIDER: u32 = 0x18;
/// The material entry's word the reset-path check tests.
const M_RESET_FLAG: u32 = 0x44;

/// The rider's position and velocity quads, whose addresses go to `AirPredictor_Prime`.
const R_POS: u32 = 0x110;
const R_VEL: u32 = 0x1e0;
/// The controller sub-object (virtual `in contact`: `{ short delta; short; fn }` at byte offset
/// `0x40`); the rider's `cScriptObjRider` base, which the typed rider leaves in guest RAM.
const R_CONTROLLER: u32 = 0x6c0;
const CTL_CONTACT_DELTA: u32 = 0x40;
const CTL_CONTACT_FN: u32 = 0x44;

/// `PostUpdate`'s wipeout record (six quads).
const WIPEOUT_RECORD: u32 = 0x60;
/// `CollideWalls`' lent block: the contact record, then the hull (up to `0x3a0`).
const WALL_BLOCK: u32 = 0x3a0;
const F_HIT: u32 = 0x00;
const F_HIT_NORMAL: u32 = 0x10;
const F_HIT_VELOCITY: u32 = 0x20;
const F_HIT_MATERIAL: u32 = 0x4c;
const F_HIT_OBJECT: u32 = 0x50;
const F_HULL: u32 = 0x80;
const HULL_FLAG: u32 = 0x8;
const HULL_DIR: u32 = 0x10;
/// The impact record handed to `Rider_HandleImpact`.
const IMPACT_RECORD: u32 = 0x40;
const IMPACT_DIR: u32 = 0x10;
const IMPACT_NORMAL: u32 = 0x20;
const IMPACT_INTO: u32 = 0x30;
/// The hit object's owner (`+0xc`), whose vtable (`+0xc`) has the contact method at byte
/// offset `0x150` (`{ short delta; short; fn }`).
const O_OWNER: u32 = 0xc;
const OWNER_VTABLE: u32 = 0xc;
const VT_NOTIFY_DELTA: u32 = 0x150;
const VT_NOTIFY_FN: u32 = 0x154;
/// The merge sort's key: the word at `+0x78` of each object, compared unsigned.
const OBJ_KEY: u32 = 0x78;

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

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// A signed halfword, sign-extended to 32 bits.
fn rd16s(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

/// A stored float as an FPU value (the bits unchanged).
fn ff(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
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

// --- The four SaveState thunks. ----------------------------------------------------------------

/// `void State_SaveState(State* this, Iface* iface)`: slot 1 of the interface object:
/// `iface->v01(this, size, iface)`; the size is the state's byte size.
fn save_state(c: &mut Cpu, this: u32, iface: u32, size: u32) -> R<()> {
    // The callee reads the state's bytes through `this`.
    c.peek_span(this, size, |c| gvcall(c, iface, 0, 1, &[this, size, iface]))?;
    Ok(())
}

/// `RiderHandplantState_SaveState` (0x139970): the state is 0xa0 bytes.
pub fn rider_handplant_state_save_state(c: &mut Cpu, this: u32, iface: u32) -> R<()> {
    save_state(c, this, iface, 0xa0)
}

/// `RiderAirState_SaveState` (0x13acb0): the state is 4 bytes.
pub fn rider_air_state_save_state(c: &mut Cpu, this: u32, iface: u32) -> R<()> {
    save_state(c, this, iface, 0x4)
}

/// `RiderRailslideState_SaveState` (0x13c5e0): the state is 0x50 bytes.
pub fn rider_railslide_state_save_state(c: &mut Cpu, this: u32, iface: u32) -> R<()> {
    save_state(c, this, iface, 0x50)
}

/// `RiderGroundState_SaveState` (0x13f848): the state is 0x18 bytes.
pub fn rider_ground_state_save_state(c: &mut Cpu, this: u32, iface: u32) -> R<()> {
    save_state(c, this, iface, 0x18)
}

// --- RiderAirState_Enter. ----------------------------------------------------------------------

/// `void RiderAirState_Enter(AirState* this, int previous)` (0x1399e0): remember whether the
/// previous state was the air state itself (5), and prime the air predictor from the rider's
/// position and velocity (the launch speed constant in `f12`).
pub fn rider_air_state_enter(c: &mut Cpu, this: u32, previous: u32) -> R<()> {
    with_air_motion(c, this, |a| a.is_land_vel_align = (previous == 5) as i32);
    let rider = vbase(c, this + AS_RIDER);
    let speed = lit(c, LIT_AIR_LAUNCH);
    let predictor = read_rider(c, rider, |x| x.air_predictor);
    crate::airpredictor::call_air_predictor_prime(
        c,
        predictor,
        rider.wrapping_add(R_POS),
        rider.wrapping_add(R_VEL),
        speed.0,
    )?;
    Ok(())
}

// --- RiderAirState_PlayLandAnim2. --------------------------------------------------------------

/// `void RiderAirState_PlayLandAnim2(AirState* this, float vy)` (0x13a968): a hard landing
/// (`vy` under the hard limit) plays animation 0x3f and clears the rider's spin; otherwise an
/// over-rotated spin plays 0x42 (under -pi) or 0x43 (over pi), a medium landing 0x3e (`vy`
/// under the medium limit) and a plain one 0x3d. Each through
/// `AnimController_PlayAnim(anim, id, 0, -1.0)`.
pub fn rider_air_state_play_land_anim2(c: &mut Cpu, this: u32, vy: FpuF32) -> R<()> {
    let rider = vbase(c, this + AS_RIDER);
    let hard = lit(c, LIT_HARD_LANDING);
    if vy.lt(hard) {
        let anim = read_rider(c, rider, |x| x.rider_anim);
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(
            c,
            anim,
            0x3f,
            0,
            0xbf80_0000,
        )?;
        with_rider(c, rider, |x| x.spin_rate = 0.0);
        return Ok(());
    }
    let pi = lit(c, LIT_PI);
    let (spin, anim) = read_rider(c, rider, |x| (ff(x.spin_rate), x.rider_anim));
    let id = if spin.lt(-pi) {
        0x42
    } else if pi.lt(spin) {
        0x43
    } else {
        let medium = lit(c, LIT_MEDIUM_LANDING);
        if vy.lt(medium) { 0x3e } else { 0x3d }
    };
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim, id, 0, 0xbf80_0000)?;
    Ok(())
}

// --- RiderGroundState_PostUpdate. --------------------------------------------------------------

/// Whether the surface row `index` of the cache at `table` is a reset surface.
fn reset_surface(c: &mut Cpu, table: u32, index: u32) -> bool {
    match read_surf_prop(c, table, |t| {
        t.surf_data.get(index as usize).map(|d| d.is_reset_surface)
    }) {
        Some(flag) => flag != 0,
        // A row past the table's 19: not part of the struct, read as bytes.
        None => {
            let entry = table.wrapping_add(index.wrapping_mul(MATERIAL_SIZE));
            rd32(c, entry.wrapping_add(M_RESET_FLAG)) != 0
        }
    }
}

/// `void RiderGroundState_PostUpdate(GroundState* this)` (0x13f178): when the state is leaving,
/// launch the rider into the air (slew step -1); otherwise a wipeout material (0x12) starts a
/// wipeout from the rider's position and normalised velocity, and a material with the reset
/// flag (or a rider with contact flag 2) checks the reset path. Then update the bounds, run the
/// wall collision under the game's wall mask and the rider collisions under the full mask, and
/// when leaving with the main state 0 switch it to 1 and play the take-off sound. Finally the
/// smoothed up vector, the speed clamp to the top speed and the published speed ratios.
pub fn rider_ground_state_post_update(c: &mut Cpu, this: u32) -> R<()> {
    let leaving = read_ground_motion(c, this, |g| g.force_natural_air) != 0;
    let rider = vbase(c, this + GS_RIDER);
    if leaving {
        c.f[12] = 0xbf80_0000;
        gcall(c, LAUNCH_INTO_AIR, [rider])?;
    } else {
        let index = read_rider(c, rider, |x| x.surface_type as u32);
        let game = rd32(c, GP_BASE.wrapping_sub(GP_GAME));
        let module = rd32(c, game.wrapping_add(APP_GAME_MODULE));
        let table = c.read_object::<GameModule, _>(module, |g| g.surf_prop_cache);
        if index == 0x12 {
            lend(c, WIPEOUT_RECORD, |c, buf| {
                let (pos, vel, up, material) = read_rider(c, rider, |x| {
                    (
                        lanes(x.position),
                        lanes(x.velocity),
                        lanes(x.ground_normal),
                        x.surface_type as u32,
                    )
                });
                wrq(c, buf, pos);
                let dir = vnormalize(vel);
                wrq(c, buf + 0x50, dir);
                wrq(c, buf + 0x10, dir);
                wrq(c, buf + 0x40, dir);
                wr32(c, buf + 0x30, 0);
                wrq(c, buf + 0x20, up);
                c.g[T0][0] = sx(buf);
                gcall(c, START_WIPEOUT, [rider, 0x168, 0, material])?;
                Ok(())
            })?;
        } else if reset_surface(c, table, index)
            || (read_rider(c, rider, |x| x.surface_flags) & 2) != 0
        {
            crate::race_state::call_rider_check_reset_path(c, rider, 0, 1)?;
        }
    }

    gcall(c, UPDATE_BOUNDS, [rider, 0])?;
    let walls = read_rider(c, rider, |x| x.sphere_tree);
    let mask = rd32(c, GP_BASE.wrapping_sub(GP_WALL_MASK));
    with_sphere_tree(c, walls, |x| x.sph_mask = mask);
    c.peek_at(&[this], |c| call_rider_ground_state_collide_walls(c, this))?;
    let walls = read_rider(c, rider, |x| x.sphere_tree);
    with_sphere_tree(c, walls, |x| x.sph_mask = 0xffff_ffff);
    crate::rider_3::call_rider_handle_wall_collision(c, rider, 0)?;
    crate::rider_4::call_rider_check_rider_collisions(c, rider)?;

    if read_ground_motion(c, this, |g| g.force_natural_air) != 0 {
        let main = crate::rider_accessors::call_get_main_state(c, rider)?;
        if main == 0 {
            crate::rider_main_state::call_rider_set_main_state(c, rider, 1)?;
            let audio = rd32(c, GP_BASE.wrapping_add(GP_AUDIO));
            gcall(c, PLAY_TAKEOFF_SOUND, [audio, rider])?;
        }
    }

    // The smoothed up vector: normalise(copy + up * 0.5); the velocity clamped to the top speed;
    // the speed ratio (0 below zero, 1 above the limit constant, else len / limit) and the two
    // published absolute speeds.
    let limit = lit(c, LIT_SPEED_RATIO_TOP);
    with_rider(c, rider, |x| {
        let up = lanes(x.ground_normal);
        let scaled = vscale(up, VuF32(0x3f00_0000));
        let sum = vadd(lanes(x.damp_ground_normal), scaled);
        x.damp_ground_normal = floats(vnormalize(sum));

        let vel = lanes(x.velocity);
        let len = fp(VuF32::sqrt(vdot(vel, vel)));
        let top = ff(x.terminal_velocity);
        if top.lt(len) {
            let ratio = top.div(len);
            x.velocity = floats(vscale(lanes(x.velocity), vu(ratio)));
        }

        let zero = FpuF32::ZERO;
        let ratio = if zero.le(len) {
            if len.le(limit) {
                len.div(limit)
            } else {
                FpuF32::ONE
            }
        } else {
            zero
        };
        x.audio_speed = ratio.to_f32();
        x.audio_edging = ff(x.slewed[0].cur).abs().to_f32();
        x.audio_braking = ff(x.slewed[3].cur).abs().to_f32();
    });
    Ok(())
}

// --- RiderGroundState_CollideWalls. ------------------------------------------------------------

/// `rider->controller->vt[8]()` ("in contact"). The two call sites leave different registers:
/// the first keeps the `this` delta in `a1`, the second the controller address.
fn controller_in_contact(c: &mut Cpu, rider: u32, first: bool) -> R<u32> {
    let ctl = rider.wrapping_add(R_CONTROLLER);
    let vt = rd32(c, ctl);
    let delta = rd16s(c, vt.wrapping_add(CTL_CONTACT_DELTA));
    let method = rd32(c, vt.wrapping_add(CTL_CONTACT_FN));
    let a1 = if first { delta } else { ctl };
    gcall(c, method, [ctl.wrapping_add(delta), a1])
}

/// `CollHull_dtor(&hull, 2)`.
fn destroy_hull(c: &mut Cpu, hull: u32) -> R<()> {
    ssx3_game_intersect::riderspheretree_3::call_coll_hull_dtor(c, hull, 2)?;
    Ok(())
}

/// `void RiderGroundState_CollideWalls(GroundState* this)` (0x13f488): the ground state's wall
/// collision. Skipped in sub-state 9, and for a slow rider (< 50) close to the ground that is
/// not in contact. Otherwise the rider's hull is swept along its up vector against its overlap
/// list; on a hit (depth >= 0) the hit object's owner is notified (vtable `0x150`), and unless
/// the rider runs head-on into the wall (dot < -0.9999) the rider is pushed out by 1.1 * depth
/// along the normal (flattened against the sweep direction when it faces the wall). If the rider
/// then still moves into the wall it is bounced off (by the into-wall speed plus 5% of it, at
/// least 27.78), deflected along the wall, its matrix rebuilt, the impact handled and the
/// wall-hit sound played. The hull is destroyed on every path after its construction.
pub fn rider_ground_state_collide_walls(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this + GS_RIDER);
    let sub = crate::rider_accessors::call_get_sub_state(c, rider)?;
    if sub == 9 {
        return Ok(());
    }
    let in_contact = controller_in_contact(c, rider, true)? != 0;
    if !in_contact {
        // Not in contact: only when fast or off the ground.
        let fifty = FpuF32(0x4248_0000);
        let (speed, y, ground) = read_rider(c, rider, |x| {
            (ff(x.path_dist_xy), ff(x.position[2]), ff(x.path_pos[2]))
        });
        if speed.lt(fifty) && (ground - y).abs().lt(fifty) {
            return Ok(());
        }
    }
    lend(c, WALL_BLOCK, |c, buf| collide_walls_hit(c, rider, buf))
}

/// The hull sweep and the response (`buf` is the lent contact record, the hull after it) for the
/// ground state's `rider`.
fn collide_walls_hit(c: &mut Cpu, rider: u32, buf: u32) -> R<()> {
    let hull = buf.wrapping_add(F_HULL);
    let contact = controller_in_contact(c, rider, false)?;
    let record = read_rider(c, rider, |x| x.sphere_tree);
    ssx3_game_intersect::riderspheretree_3::call_coll_hull_ctor(c, hull, record, contact ^ 1)?;
    wr32(c, hull + HULL_FLAG, 1);
    let (up, hint, list) = read_rider(c, rider, |x| {
        (lanes(x.ground_normal), x.wall_hint, x.overlap_list)
    });
    wrq(c, hull + HULL_DIR, up);
    ssx3_game_intersect::worldsphtree_8::call_overlap_list_find_closest_contact(
        c, list, hull, buf, hint,
    )?;
    let depth = FpuF32(c.f[0]);
    if depth.lt(FpuF32::ZERO) {
        return destroy_hull(c, hull);
    }

    // Tell the hit object's owner (vtable 0x150).
    let object = rd32(c, buf + F_HIT_OBJECT);
    if object != 0 {
        let owner = rd32(c, object.wrapping_add(O_OWNER));
        if owner != 0 {
            let vt = rd32(c, owner.wrapping_add(OWNER_VTABLE));
            let delta = rd16s(c, vt.wrapping_add(VT_NOTIFY_DELTA));
            let method = rd32(c, vt.wrapping_add(VT_NOTIFY_FN));
            gcall(c, method, [owner.wrapping_add(delta), buf, owner])?;
        }
    }

    // dot = sweep . normal; head-on: give up.
    let head_on = lit(c, LIT_HEAD_ON);
    let sweep = lanes(read_rider(c, rider, |x| x.ground_normal));
    let normal = rdq(c, buf + F_HIT_NORMAL);
    let dot = fp(vdot(sweep, normal));
    if dot.lt(head_on) {
        return destroy_hull(c, hull);
    }
    let zero = FpuF32::ZERO;
    if dot.lt(zero) {
        // normal = normalise(normal - sweep * dot)
        let scaled = vscale(sweep, vu(dot));
        let normal = rdq(c, buf + F_HIT_NORMAL);
        let flat = vnormalize(vsub(normal, scaled));
        wrq(c, buf + F_HIT_NORMAL, flat);
    }

    // Rider_Translate(rider, normal * 1.1 * depth)
    let push_out = lit(c, LIT_PUSH_OUT);
    let normal = rdq(c, buf + F_HIT_NORMAL);
    let out = vscale(normal, vu(push_out));
    let out = vscale(out, vu(depth));
    lend(c, 0x10, |c, push| {
        wrq(c, push, out);
        crate::rider_motion::call_translate(c, rider, push)
    })?;

    // rel = rider->vel - contact.velocity; into = -normal . rel
    let vel = lanes(read_rider(c, rider, |x| x.velocity));
    let hit_vel = rdq(c, buf + F_HIT_VELOCITY);
    let rel = vsub(vel, hit_vel);
    let normal = rdq(c, buf + F_HIT_NORMAL);
    let inward = vscale(normal, VuF32(0xbf80_0000));
    let into = fp(vdot(inward, rel));
    if into.lt(zero) {
        return destroy_hull(c, hull);
    }

    // dir = normalise(rel); push = max(into * 0.05, 27.78)
    let scale = lit(c, LIT_BOUNCE_SCALE);
    let dir = vnormalize(rel);
    let min_push = lit(c, LIT_MIN_BOUNCE);
    let mut push = into * scale;
    if push.lt(min_push) {
        push = min_push;
    }

    // rider->vel += normal * (into + push)
    let total = into + push;
    let normal = rdq(c, buf + F_HIT_NORMAL);
    let impulse = vscale(normal, vu(total));
    with_rider(c, rider, |x| {
        x.velocity = floats(vadd(lanes(x.velocity), impulse));
    });
    // Rider_DeflectAlongWall(rider, &contact); Rider_BuildWorldMatrix(rider)
    crate::rider_motion::call_deflect_along_wall(c, rider, buf)?;
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;
    // Rider_HandleImpact(rider, &{ contact.pos, dir, contact.normal, into }, contact.material)
    let pos = rdq(c, buf + F_HIT);
    let normal = rdq(c, buf + F_HIT_NORMAL);
    let material = rd32(c, buf + F_HIT_MATERIAL);
    lend(c, IMPACT_RECORD, |c, impact| {
        wrq(c, impact, pos);
        wrq(c, impact + IMPACT_DIR, dir);
        wrq(c, impact + IMPACT_NORMAL, normal);
        wrf(c, impact + IMPACT_INTO, into);
        gcall(c, RIDER_HANDLE_IMPACT, [rider, impact, material])
    })?;
    // SSXAudioSystem_PlayGroundWallHitSound(GetInstance(), rider)
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    gcall(c, AUDIO_PLAY_WALL_HIT, [audio, rider])?;
    destroy_hull(c, hull)
}

// --- ObjPtrArray_MergeSort / ObjPtrArray_Sort. -------------------------------------------------

/// `void ObjPtrArray_MergeSort(Obj** begin, Obj** end, Obj** tmp, int pass)` (0x13f8f8): a
/// merge sort of the pointer array by the unsigned key at `+0x78`, answering in `tmp`. Two
/// elements are ordered directly (ties swap); more are split into a first half (sorted into
/// the upper part of `tmp`) and a second half (sorted into `begin` itself), then merged into
/// `tmp`, taking the second half's element unless the first half's key is smaller. `pass` is
/// the old `a3`, handed on unchanged.
pub fn obj_ptr_array_merge_sort(c: &mut Cpu, begin: u32, end: u32, tmp: u32, pass: u32) -> R<()> {
    let diff = end.wrapping_sub(begin);
    let n = (diff as i32) >> 2;
    if n == 2 {
        let first = rd32(c, begin);
        let second = rd32(c, begin.wrapping_add(4));
        let k_first = rd32(c, first.wrapping_add(OBJ_KEY));
        let k_second = rd32(c, second.wrapping_add(OBJ_KEY));
        if k_first < k_second {
            wr32(c, tmp, first);
            let v = rd32(c, begin.wrapping_add(4));
            wr32(c, tmp.wrapping_add(4), v);
        } else {
            wr32(c, tmp, second);
            let v = rd32(c, begin);
            wr32(c, tmp.wrapping_add(4), v);
        }
        return Ok(());
    }

    // The halves (the old shifts, as is): the first holds `up` elements, the second `down`.
    let plus = n.wrapping_add(1) as u32;
    let up = (plus.wrapping_add(plus >> 31) as i32 >> 1) as u32;
    let down = ((n as u32).wrapping_add(diff >> 31) as i32 >> 1) as u32;
    let mid = begin.wrapping_add(up << 2);
    let first_out = tmp.wrapping_add(down << 2);
    let tmp_end = tmp.wrapping_add((n as u32) << 2);
    if n < 3 {
        let v = rd32(c, begin);
        wr32(c, first_out, v);
    } else {
        call_obj_ptr_array_merge_sort(c, begin, mid, first_out, pass)?;
    }
    if n < 4 {
        let v = rd32(c, mid);
        wr32(c, begin, v);
    } else {
        call_obj_ptr_array_merge_sort(c, mid, end, begin, pass)?;
    }

    // Merge the first half (at `first_out`) and the second (at `begin`) into `tmp`.
    let mut a = first_out;
    let first_end = a.wrapping_add(up << 2);
    let mut b = begin;
    let second_end = b.wrapping_add(down << 2);
    let mut out = tmp;
    if out < tmp_end {
        loop {
            if b >= second_end {
                // The second half is used up: the rest of the first.
                let v = rd32(c, a);
                a = a.wrapping_add(4);
                wr32(c, out, v);
            } else {
                let from_second = rd32(c, b);
                if a >= first_end {
                    wr32(c, out, from_second);
                    b = b.wrapping_add(4);
                } else {
                    let from_first = rd32(c, a);
                    let k_second = rd32(c, from_second.wrapping_add(OBJ_KEY));
                    let k_first = rd32(c, from_first.wrapping_add(OBJ_KEY));
                    if k_first < k_second {
                        wr32(c, out, from_first);
                        a = a.wrapping_add(4);
                    } else {
                        wr32(c, out, from_second);
                        b = b.wrapping_add(4);
                    }
                }
            }
            out = out.wrapping_add(4);
            if out >= tmp_end {
                break;
            }
        }
    }
    Ok(())
}

/// `void ObjPtrArray_Sort(Obj** begin, Obj** end, Obj** tmp, int pass)` (0x13fad8): sort the
/// array into `tmp`: two or more elements through the merge sort, exactly one copied, none
/// nothing.
pub fn obj_ptr_array_sort(c: &mut Cpu, begin: u32, end: u32, tmp: u32, pass: u32) -> R<()> {
    let n = (end.wrapping_sub(begin) as i32) >> 2;
    if n >= 2 {
        call_obj_ptr_array_merge_sort(c, begin, end, tmp, pass)?;
    } else if n == 1 {
        let v = rd32(c, begin);
        wr32(c, tmp, v);
    }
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

fn a_rider_handplant_state_save_state(c: &mut Cpu) {
    adapt(c, e_rider_handplant_state_save_state)
}

fn e_rider_handplant_state_save_state(c: &mut Cpu, a: &Args) -> Done {
    rider_handplant_state_save_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_air_state_save_state(c: &mut Cpu) {
    adapt(c, e_rider_air_state_save_state)
}

fn e_rider_air_state_save_state(c: &mut Cpu, a: &Args) -> Done {
    rider_air_state_save_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_railslide_state_save_state(c: &mut Cpu) {
    adapt(c, e_rider_railslide_state_save_state)
}

fn e_rider_railslide_state_save_state(c: &mut Cpu, a: &Args) -> Done {
    rider_railslide_state_save_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_ground_state_save_state(c: &mut Cpu) {
    adapt(c, e_rider_ground_state_save_state)
}

fn e_rider_ground_state_save_state(c: &mut Cpu, a: &Args) -> Done {
    rider_ground_state_save_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_air_state_enter(c: &mut Cpu) {
    adapt(c, e_rider_air_state_enter)
}

fn e_rider_air_state_enter(c: &mut Cpu, a: &Args) -> Done {
    rider_air_state_enter(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_air_state_play_land_anim2(c: &mut Cpu) {
    adapt(c, e_rider_air_state_play_land_anim2)
}

fn e_rider_air_state_play_land_anim2(c: &mut Cpu, a: &Args) -> Done {
    let vy = a.f(0);
    rider_air_state_play_land_anim2(c, a.w(0), vy)?;
    Ok(Out::VOID)
}

fn a_rider_ground_state_post_update(c: &mut Cpu) {
    adapt(c, e_rider_ground_state_post_update)
}

fn e_rider_ground_state_post_update(c: &mut Cpu, a: &Args) -> Done {
    rider_ground_state_post_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_ground_state_collide_walls(c: &mut Cpu) {
    adapt(c, e_rider_ground_state_collide_walls)
}

fn e_rider_ground_state_collide_walls(c: &mut Cpu, a: &Args) -> Done {
    rider_ground_state_collide_walls(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_obj_ptr_array_merge_sort(c: &mut Cpu) {
    adapt(c, e_obj_ptr_array_merge_sort)
}

fn e_obj_ptr_array_merge_sort(c: &mut Cpu, a: &Args) -> Done {
    obj_ptr_array_merge_sort(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_obj_ptr_array_sort(c: &mut Cpu) {
    adapt(c, e_obj_ptr_array_sort)
}

fn e_obj_ptr_array_sort(c: &mut Cpu, a: &Args) -> Done {
    obj_ptr_array_sort(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ObjPtrArray_MergeSort called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_obj_ptr_array_merge_sort(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013f8f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_obj_ptr_array_merge_sort)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = obj_ptr_array_merge_sort(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderAirState_PlayLandAnim2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_air_state_play_land_anim2(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013a968;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_air_state_play_land_anim2)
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
        let vy = ssx3_game_base::ps2f::FpuF32(f0);
        let r = rider_air_state_play_land_anim2(c, x0, vy);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderGroundState_CollideWalls called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_ground_state_collide_walls(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013f488;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_ground_state_collide_walls)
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
        let r = rider_ground_state_collide_walls(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_f178,
        a_rider_ground_state_post_update,
        "RiderGroundState_PostUpdate",
    ),
    (
        0x0013_f488,
        a_rider_ground_state_collide_walls,
        "RiderGroundState_CollideWalls",
    ),
    (
        0x0013_f8f8,
        a_obj_ptr_array_merge_sort,
        "ObjPtrArray_MergeSort",
    ),
    (
        0x0013_9970,
        a_rider_handplant_state_save_state,
        "RiderHandplantState_SaveState",
    ),
    (
        0x0013_acb0,
        a_rider_air_state_save_state,
        "RiderAirState_SaveState",
    ),
    (
        0x0013_c5e0,
        a_rider_railslide_state_save_state,
        "RiderRailslideState_SaveState",
    ),
    (
        0x0013_f848,
        a_rider_ground_state_save_state,
        "RiderGroundState_SaveState",
    ),
    (
        0x0013_a968,
        a_rider_air_state_play_land_anim2,
        "RiderAirState_PlayLandAnim2",
    ),
    (0x0013_99e0, a_rider_air_state_enter, "RiderAirState_Enter"),
    (0x0013_fad8, a_obj_ptr_array_sort, "ObjPtrArray_Sort"),
];

#[cfg(test)]
mod tests {
    const WALLS_MASK: u32 = 0x28;
    use super::*;
    // State offsets the fixtures write raw.
    const AS_FLAG: u32 = 0x0;
    const GS_LEAVING: u32 = 0xc;
    // Rider offsets the tests write raw.
    const R_POS_Y: u32 = 0x118;
    const R_SPEED_A: u32 = 0x1f0;
    const R_SPEED_B: u32 = 0x214;
    const R_SPIN: u32 = 0x2dc;
    const R_CONTACT_FLAGS: u32 = 0x2d4;
    const R_MAX_SPEED: u32 = 0x2e4;
    const R_UP: u32 = 0x370;
    const R_UP_COPY: u32 = 0x390;
    const R_MATERIAL: u32 = 0x438;
    const R_GROUND_Y: u32 = 0x498;
    const R_SPEED: u32 = 0x4c8;
    const R_PREDICTOR: u32 = 0x788;
    const R_ANIM: u32 = 0x784;
    const R_LIST: u32 = 0x860;
    const R_HINT: u32 = 0x868;
    const R_WALLS: u32 = 0xaa0;
    const R_SLIP_RATIO: u32 = 0x75c;
    const R_ABS_SPEED_A: u32 = 0x754;
    const R_ABS_SPEED_B: u32 = 0x750;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, put_vec};
    use ssx3_game_base::vbase::VbPtr;
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    /// This module's gate word and magic (other modules of the crate hook the same slots), and
    /// its fixture data in `DATA+0x10000..0x40000`.
    const GATE: u32 = DATA + 0x63c0;
    const MAGIC: u32 = 0x5e07_003c;

    /// The state (air, ground), the rider, the wall record, the logs the fakes write.
    const THIS: u32 = DATA + 0x1_0000;
    const RIDER: u32 = DATA + 0x1_1000;
    const WALLS: u32 = DATA + 0x1_2000;
    /// Scripts of the fakes: one answer per kind, 0x40 bytes apart (the first word after the
    /// count).
    const SCRIPT: u32 = DATA + 0x1_0100;
    /// The wall masks the fakes saw, one word per slot.
    const LOGW: u32 = DATA + 0x1_3000;
    /// Snapshots of the buffers the callees were handed, 0x100 bytes per slot.
    const SNAP: u32 = DATA + 0x1_3800;
    /// The game object, the game, the material table (four 0xb0 entries and the 0x12th).
    const GAMEP: u32 = DATA + 0x1_4000;
    const GAME2: u32 = DATA + 0x1_4100;
    const TABLE: u32 = DATA + 0x1_4200;
    /// The controller vtable, the hit object, its owner and the owner's vtable.
    const VT: u32 = DATA + 0x1_5000;
    const OBJ: u32 = DATA + 0x1_5100;
    const OWNER: u32 = DATA + 0x1_5200;
    const OVT: u32 = DATA + 0x1_5300;
    /// The animation controller, the predictor, the audio system the fakes hand out.
    const AUDIO: u32 = DATA + 0x1_5800;
    /// The contact record the fake overlap query copies (0x54 bytes).
    const HITREC: u32 = DATA + 0x1_6000;

    /// Real functions whose slots stand in for virtual methods: `RiderAirState_Exit` (the
    /// controller's "in contact") and `RiderGroundState_Exit` (the owner's contact method).
    const CONTACT_METHOD: u32 = 0x0013_9a18;
    const NOTIFY_METHOD: u32 = 0x0013_f410;
    const FAKE_METHOD: u32 = fakes::FAKE;

    const K_SUB: u32 = 0;
    const K_MAIN: u32 = 1;
    const K_CONTACT1: u32 = 2;
    const K_CONTACT2: u32 = 3;
    const K_DEPTH: u32 = 4;

    const SEEDS: u32 = 600;

    thread_local! {
        /// The callees of every gated fake call made in this test thread.
        static HITS: RefCell<BTreeSet<u32>> = const { RefCell::new(BTreeSet::new()) };
    }

    fn record(target: u32) {
        HITS.with(|h| {
            h.borrow_mut().insert(target);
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

    /// Copy `words` words at `ptr` (a buffer the callee was handed) into snapshot slot `slot`,
    /// so the oracle sees what the typed side laid out in its frame.
    fn snap(c: &mut Cpu, ptr: u32, words: u32, slot: u32) {
        for i in 0..words {
            let w = c.bus.read32(ptr + 4 * i);
            c.bus.write32(SNAP + 0x100 * slot + 4 * i, w);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $addr:literal |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    record($addr);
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
        fake_prime s00 OVERRIDE_001135B8 f_001135b8__generated 0x0011_35b8 |c| answer(c, 0);
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated 0x0031_28e8 |c| answer(c, 0);
        fake_launch s00 OVERRIDE_00114298 f_00114298__generated 0x0011_4298 |c| answer(c, 0);
        fake_wipeout s00 OVERRIDE_0010EB30 f_0010eb30__generated 0x0010_eb30 |c| {
            let buf = c.g[T0][0] as u32;
            snap(c, buf, 0x18, 0);
            // Words `+0x34..0x40` are padding after the `+0x30` word that neither side writes
            // (stale stack, at a different address on each side): not part of the record.
            for i in 0xd..0x10 {
                c.bus.write32(SNAP + 4 * i, 0);
            }
            // The record is at the caller's stack pointer (the old frame, the typed lend).
            let sp = c.g[ssx3_ee_rt::cpu::reg::SP][0] as u32;
            c.bus.write32(LOGW + 0x20, (buf == sp) as u32);
            answer(c, 0)
        };
        fake_reset s00 OVERRIDE_00116120 f_00116120__generated 0x0011_6120 |c| answer(c, 0);
        fake_bounds s00 OVERRIDE_0011E150 f_0011e150__generated 0x0011_e150 |c| answer(c, 0);
        fake_wall s00 OVERRIDE_00105398 f_00105398__generated 0x0010_5398 |c| {
            log_mask(c, 0);
            answer(c, 0)
        };
        fake_ground_walls s01 OVERRIDE_0013F488 f_0013f488__generated 0x0013_f488 |c| {
            log_mask(c, 1);
            answer(c, 0)
        };
        fake_collisions s00 OVERRIDE_00107888 f_00107888__generated 0x0010_7888 |c| {
            log_mask(c, 2);
            answer(c, 0)
        };
        fake_main s00 OVERRIDE_0011FE98 f_0011fe98__generated 0x0011_fe98 |c| {
            let v = next(c, K_MAIN);
            answer(c, v)
        };
        fake_set_main s00 OVERRIDE_0011FE78 f_0011fe78__generated 0x0011_fe78 |c| answer(c, 0);
        fake_takeoff s07 OVERRIDE_00294170 f_00294170__generated 0x0029_4170 |c| answer(c, 0);
        fake_sub s00 OVERRIDE_0011FEE8 f_0011fee8__generated 0x0011_fee8 |c| {
            let v = next(c, K_SUB);
            answer(c, v)
        };
        fake_ctor s11 OVERRIDE_0032F650 f_0032f650__generated 0x0032_f650 |c| answer(c, 0);
        fake_find s11 OVERRIDE_003342D0 f_003342d0__generated 0x0033_42d0 |c| {
            let hull = c.g[A1][0] as u32;
            snap(c, hull, 0x10, 1);
            // The contact record: copied from the fixture into the caller's buffer.
            let rec = c.g[A2][0] as u32;
            for i in 0..0x15 {
                let w = c.bus.read32(HITREC + 4 * i);
                c.bus.write32(rec + 4 * i, w);
            }
            c.f[0] = next(c, K_DEPTH);
            answer(c, 0)
        };
        fake_translate s00 OVERRIDE_00106538 f_00106538__generated 0x0010_6538 |c| {
            let v = c.g[A1][0] as u32;
            snap(c, v, 4, 2);
            answer(c, 0)
        };
        fake_deflect s00 OVERRIDE_001065B0 f_001065b0__generated 0x0010_65b0 |c| {
            let v = c.g[A1][0] as u32;
            snap(c, v, 0x20, 3);
            answer(c, 0)
        };
        fake_world s00 OVERRIDE_0011E098 f_0011e098__generated 0x0011_e098 |c| answer(c, 0);
        fake_impact s00 OVERRIDE_00105D98 f_00105d98__generated 0x0010_5d98 |c| {
            let v = c.g[A1][0] as u32;
            snap(c, v, 0xd, 4);
            answer(c, 0)
        };
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated 0x0028_b180 |c| answer(c, AUDIO);
        fake_wall_hit s08 OVERRIDE_002989A8 f_002989a8__generated 0x0029_89a8 |c| answer(c, 0);
        fake_dtor s11 OVERRIDE_0032F708 f_0032f708__generated 0x0032_f708 |c| {
            let hull = c.g[A0][0] as u32;
            snap(c, hull, 0x10, 5);
            answer(c, 0)
        };
        fake_contact s01 OVERRIDE_00139A18 f_00139a18__generated 0x0013_9a18 |c| {
            // The first call keeps the delta in a1 (small), the second the controller address.
            let kind = if c.g[A1][0] as u32 >= DATA { K_CONTACT2 } else { K_CONTACT1 };
            let v = next(c, kind);
            answer(c, v)
        };
        fake_notify s01 OVERRIDE_0013F410 f_0013f410__generated 0x0013_f410 |c| {
            let v = c.g[A1][0] as u32;
            snap(c, v, 0x20, 6);
            answer(c, 0)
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

    /// Half the seeds: the state's `_vb$6cRider` word at `at` is a live typed word with wrong
    /// bytes behind it (after every raw write), so a raw read of it fails the test.
    fn stale_vbase(c: &mut Cpu, r: &mut Rng, at: u32) {
        if r.next_u32() % 2 == 1 {
            adopt_stale::<VbPtr>(c, at);
        }
    }

    /// Whether the run uses every seed (the coverage checks need them).
    fn full_run() -> bool {
        matches!(
            std::env::var("SSX3_DIFF_SEEDS").as_deref(),
            Err(_) | Ok("all")
        )
    }

    fn clear_logs(c: &mut Cpu) {
        for i in 0..0x20 {
            put32(c, LOGW + 4 * i, 0);
        }
        for i in 0..0x200 {
            put32(c, SNAP + 4 * i, 0);
        }
    }

    // --- The SaveState thunks. -------------------------------------------------------------

    /// `SaveState`: the interface's slot 1 at a random `this` delta, answered by the oracle's
    /// fake; the state size and the interface go on as arguments.
    fn save_state_test(typed: fn(&mut Cpu), pc: u32) {
        const IFACE: u32 = DATA + 0x1_d000;
        const IVT: u32 = DATA + 0x1_d100;
        fakes::boundary_mapped(
            typed,
            60,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_003c_0000_0000 ^ pc as u64, 0);
                c.pc = pc;
                put32(c, IFACE, IVT);
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(IVT + 0x8, delta as u16);
                put32(c, IVT + 0xc, FAKE_METHOD);
                c.g[A0][0] = sx(DATA + 0x1_d200 + (r.next_u32() & 0xff0));
                c.g[A1][0] = sx(IFACE);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn rider_handplant_state_save_state_boundary() {
        save_state_test(a_rider_handplant_state_save_state, 0x0013_9970);
    }

    #[test]
    fn rider_air_state_save_state_boundary() {
        save_state_test(a_rider_air_state_save_state, 0x0013_acb0);
    }

    #[test]
    fn rider_railslide_state_save_state_boundary() {
        save_state_test(a_rider_railslide_state_save_state, 0x0013_c5e0);
    }

    #[test]
    fn rider_ground_state_save_state_boundary() {
        save_state_test(a_rider_ground_state_save_state, 0x0013_f848);
    }

    // --- RiderAirState_Enter. --------------------------------------------------------------

    fn air_enter_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003c_0000_0000 ^ 0x1399e0, 0);
        c.pc = 0x0013_99e0;
        arm(c);
        clear_logs(c);
        // The flag word starts nonzero so a stored zero shows.
        put32(c, THIS + AS_FLAG, r.next_u32() | 1);
        put32(c, THIS + AS_RIDER, RIDER);
        put32(c, RIDER + R_PREDICTOR, 0x7000 + (r.next_u32() & 0xff0));
        let speed = pick(&mut r, &[3333.3335f32, 1.0, -7.5, 0.0]);
        put_lit(c, LIT_AIR_LAUNCH, speed);
        c.g[A0][0] = sx(THIS);
        // The previous state: 5 (the air state itself) and the others.
        let prev = [5u32, 0, 1, 2, 3, 4, 6, 7, 8, 5][seed as usize % 10];
        c.g[A1][0] = sx(prev);
        stale_vbase(c, &mut r, THIS + AS_RIDER);
    }

    /// `Enter`: previous states 0..8 (the flag set for 5 only), the launch constant in `f12`
    /// and the predictor, position and velocity handed to `AirPredictor_Prime`.
    #[test]
    fn rider_air_state_enter_boundary() {
        fakes::boundary_mapped(
            a_rider_air_state_enter,
            60,
            &air_enter_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderAirState_PlayLandAnim2. ------------------------------------------------------

    fn land_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003c_0000_0000 ^ 0x13a968, 0);
        c.pc = 0x0013_a968;
        arm(c);
        clear_logs(c);
        put_lit(c, LIT_HARD_LANDING, -2222.2222);
        put_lit(c, LIT_PI, std::f32::consts::PI);
        put_lit(c, LIT_MEDIUM_LANDING, -1250.0);
        put32(c, THIS + AS_RIDER, RIDER);
        put32(c, RIDER + R_ANIM, 0x6000 + (r.next_u32() & 0xff0));
        let spin = pick(
            &mut r,
            &[
                -4.0f32,
                -std::f32::consts::PI,
                3.2,
                0.5,
                std::f32::consts::PI,
                0.0,
                -0.0,
                -3.1,
            ],
        );
        put32(c, RIDER + R_SPIN, spin.to_bits());
        let vy = pick(
            &mut r,
            &[
                -3000.0f32, -2222.2222, -2222.0, -1251.0, -1250.0, -1249.0, 0.0, 100.0, -2300.0,
            ],
        );
        c.f[12] = vy.to_bits();
        c.g[A0][0] = sx(THIS);
        stale_vbase(c, &mut r, THIS + AS_RIDER);
    }

    /// `PlayLandAnim2`: a hard landing (the spin cleared), an under-rotated and an over-rotated
    /// spin (also exactly -pi / pi), a medium landing (also at the limit) and a plain one.
    #[test]
    fn rider_air_state_play_land_anim2_boundary() {
        fakes::boundary_mapped(
            a_rider_air_state_play_land_anim2,
            SEEDS,
            &land_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider fixtures shared by PostUpdate and CollideWalls. ------------------------------

    fn lane(r: &mut Rng) -> u32 {
        pick(r, &[0.0f32, 0.5, -3.0, 200.0, -50.0, 1.0, 0.25, 3.0]).to_bits()
    }

    fn rand_vec(r: &mut Rng) -> [u32; 4] {
        let w = pick(r, &[0.0f32, 1.0]).to_bits();
        [lane(r), lane(r), lane(r), w]
    }

    fn vec3(v: [f32; 3]) -> [u32; 4] {
        [v[0].to_bits(), v[1].to_bits(), v[2].to_bits(), 0]
    }

    // --- PostUpdate. -----------------------------------------------------------------------

    fn post_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003c_0000_0000 ^ 0x13f178, 0);
        c.pc = 0x0013_f178;
        arm(c);
        clear_logs(c);
        c.g[A0][0] = sx(THIS);
        put32(c, THIS + GS_LEAVING, pick(&mut r, &[0u32, 1, 7]));
        put32(c, THIS + GS_RIDER, RIDER);
        // The material table: the wipeout material (0x12) and others, the reset flag word.
        put32(c, GAME_GP - GP_GAME, GAMEP);
        put32(c, GAMEP + APP_GAME_MODULE, GAME2);
        put32(c, GAME2 + 0x44, TABLE);
        for m in [0u32, 1, 2, 3, 0x12] {
            let flag = pick(&mut r, &[0u32, 5]);
            put32(c, TABLE + m * MATERIAL_SIZE + M_RESET_FLAG, flag);
        }
        put32(
            c,
            RIDER + R_MATERIAL,
            pick(&mut r, &[0x12u32, 0, 1, 2, 3, 0x12]),
        );
        let flags = pick(&mut r, &[0u32, 2, 3, 0x8000, 0x8002]);
        c.bus.write16(RIDER + R_CONTACT_FLAGS, flags as u16);
        put32(c, RIDER + R_WALLS, WALLS);
        let old = r.next_u32() | 1;
        put32(c, WALLS + WALLS_MASK, old);
        put32(c, GAME_GP - GP_WALL_MASK, 0x0123_4567 ^ (seed << 8));
        put32(c, GAME_GP + GP_AUDIO, AUDIO);
        // Vectors; the velocity gives lengths under and over the top speed and the ratio limit.
        let pos = rand_vec(&mut r);
        put_vec(c, RIDER + R_POS, pos);
        let vel = pick(
            &mut r,
            &[
                [0.0f32, 0.0, 0.0],
                [3.0, 4.0, 0.0],
                [30.0, 40.0, 0.0],
                [0.0, -300.0, 400.0],
                [0.5, 0.25, 0.0],
                [1.0, 2.0, 2.0],
                [-5.0, 0.0, 12.0],
            ],
        );
        put_vec(
            c,
            RIDER + R_VEL,
            [
                vel[0].to_bits(),
                vel[1].to_bits(),
                vel[2].to_bits(),
                pick(&mut r, &[0u32, 0x3f80_0000]),
            ],
        );
        let up = rand_vec(&mut r);
        put_vec(c, RIDER + R_UP, up);
        let copy = rand_vec(&mut r);
        put_vec(c, RIDER + R_UP_COPY, copy);
        let top = pick(&mut r, &[0.5f32, 5.0, 100.0, 1000.0, -1.0, 40.0]).to_bits();
        put32(c, RIDER + R_MAX_SPEED, top);
        let a = r.f32(100.0);
        put32(c, RIDER + R_SPEED_A, a);
        let b = r.f32(100.0);
        put32(c, RIDER + R_SPEED_B, b);
        // Old contents the function overwrites (so every store shows).
        for off in [R_SLIP_RATIO, R_ABS_SPEED_A, R_ABS_SPEED_B] {
            let v = r.next_u32() | 1;
            put32(c, RIDER + off, v);
        }
        put_lit(
            c,
            LIT_SPEED_RATIO_TOP,
            pick(&mut r, &[10.0f32, 50.0, 1.0, 100.0]),
        );
        put_script(c, K_MAIN, pick(&mut r, &[0u32, 0, 4]));
        stale_vbase(c, &mut r, THIS + GS_RIDER);
    }

    /// `PostUpdate`: leaving and not (the launch with `f12 = -1`), the wipeout material (the
    /// record laid out at `t0 = sp`, its words compared through the callee's snapshot), the
    /// reset flag and contact flag 2 (the reset-path check or not), the three wall masks logged
    /// at the callees, the main state 0 and other (state change and take-off sound or not), the
    /// smoothed up vector, the velocity under and over the top speed, and every branch of the
    /// speed ratio (a zero, short, equal and long velocity).
    #[test]
    fn rider_ground_state_post_update_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(
            a_rider_ground_state_post_update,
            SEEDS,
            &post_setup,
            fakes::kernel_map,
            &[],
        );
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for target in [
                0x0011_4298u32,
                0x0010_eb30,
                0x0011_6120,
                0x0011_e150,
                0x0013_f488,
                0x0010_5398,
                0x0010_7888,
                0x0011_fe98,
                0x0011_fe78,
                0x0029_4170,
            ] {
                assert!(h.contains(&target), "{target:#x} not reached");
            }
        });
    }

    // --- CollideWalls. ---------------------------------------------------------------------

    fn walls_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003c_0000_0000 ^ 0x13f488, 0);
        c.pc = 0x0013_f488;
        arm(c);
        clear_logs(c);
        c.g[A0][0] = sx(THIS);
        put32(c, THIS + GS_RIDER, RIDER);
        put_script(c, K_SUB, pick(&mut r, &[9u32, 1, 12, 12, 3, 12]));
        // The controller: its vtable's "in contact" method at a delta, answered by the fake.
        put32(c, RIDER + R_CONTROLLER, VT);
        let delta = pick(&mut r, &[0u32, 8, 0x10]);
        c.bus.write16(VT + CTL_CONTACT_DELTA, delta as u16);
        put32(c, VT + CTL_CONTACT_FN, CONTACT_METHOD);
        put_script(c, K_CONTACT1, pick(&mut r, &[0u32, 1, 0, 5]));
        put_script(c, K_CONTACT2, pick(&mut r, &[0u32, 1, 5]));
        // Slow and close to the ground, or not.
        let speed = pick(&mut r, &[10.0f32, 49.0, 50.0, 80.0, 0.0]);
        put32(c, RIDER + R_SPEED, speed.to_bits());
        let y = pick(&mut r, &[0.0f32, 100.0, -3.0]);
        put32(c, RIDER + R_POS_Y, y.to_bits());
        let ground = pick(&mut r, &[0.0f32, 120.0, 100.0, 30.0, 149.0, 160.0]);
        put32(c, RIDER + R_GROUND_Y, ground.to_bits());
        put32(c, RIDER + R_WALLS, WALLS);
        put32(c, RIDER + R_LIST, 0x6000 + (r.next_u32() & 0xff0));
        put32(c, RIDER + R_HINT, 0x7000 + (r.next_u32() & 0xff0));
        put_lit(c, LIT_HEAD_ON, -0.9999);
        put_lit(c, LIT_PUSH_OUT, 1.1);
        put_lit(c, LIT_BOUNCE_SCALE, 0.05);
        put_lit(c, LIT_MIN_BOUNCE, 27.78);
        // The sweep direction (the up vector) and the contact normal: head-on, facing,
        // perpendicular and away.
        let sweep = pick(
            &mut r,
            &[[0.0f32, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]],
        );
        let w = pick(&mut r, &[0u32, 0x3f80_0000]);
        put_vec(
            c,
            RIDER + R_UP,
            [
                sweep[0].to_bits(),
                sweep[1].to_bits(),
                sweep[2].to_bits(),
                w,
            ],
        );
        let normal = pick(
            &mut r,
            &[
                [0.0f32, 1.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.6, 0.8],
                [0.0, -0.6, 0.8],
                [0.0, 0.6, -0.8],
                [0.6, -0.8, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.0, -1.0],
            ],
        );
        let vel = pick(
            &mut r,
            &[
                [0.0f32, 0.0, 0.0],
                [1.0, -10.0, 5.0],
                [0.0, -30.0, 0.0],
                [0.0, 10.0, 0.0],
                [5.0, 5.0, 5.0],
                [-100.0, 0.0, 0.0],
                [0.0, -500.0, 0.0],
                [0.0, -2000.0, 0.0],
                [0.0, 0.0, -800.0],
            ],
        );
        put_vec(
            c,
            RIDER + R_VEL,
            [vel[0].to_bits(), vel[1].to_bits(), vel[2].to_bits(), 0],
        );
        let hit_vel = pick(
            &mut r,
            &[[0.0f32, 0.0, 0.0], [0.0, 5.0, 0.0], [10.0, 0.0, 0.0]],
        );
        // The contact record the fake overlap query copies into the caller's buffer.
        let rec = HITREC;
        let pos = rand_vec(&mut r);
        put_vec(c, rec + F_HIT, pos);
        put_vec(c, rec + F_HIT_NORMAL, vec3(normal));
        put_vec(c, rec + F_HIT_VELOCITY, vec3(hit_vel));
        put32(c, rec + F_HIT_MATERIAL, r.next_u32());
        let object = pick(&mut r, &[0u32, OBJ, OBJ]);
        put32(c, rec + F_HIT_OBJECT, object);
        let owner = pick(&mut r, &[0u32, OWNER, OWNER]);
        put32(c, OBJ + O_OWNER, owner);
        put32(c, OWNER + OWNER_VTABLE, OVT);
        let odelta = pick(&mut r, &[0u32, 4, 0x20]);
        c.bus.write16(OVT + VT_NOTIFY_DELTA, odelta as u16);
        put32(c, OVT + VT_NOTIFY_FN, NOTIFY_METHOD);
        // The depth the fake overlap query reports: a miss, zero (and minus zero), and hits.
        let depth = pick(&mut r, &[-1.0f32, 0.0, -0.0, 0.5, 2.0, 0.25, 1.0, 0.5]);
        put_script(c, K_DEPTH, depth.to_bits());
        stale_vbase(c, &mut r, THIS + GS_RIDER);
    }

    /// `CollideWalls`: sub state 9 (nothing), in contact or not, the slow-and-low exit (also at
    /// exactly 50), a miss, a hit with and without an object and an owner (the notification,
    /// its record compared), head-on (the dot under -0.9999), facing (the flattened normal),
    /// perpendicular and receding, the push-out vector, the bounce with the minimum and the
    /// scaled push (the new velocity), the impact record, the audio calls and the hull's
    /// destruction on every path.
    #[test]
    fn rider_ground_state_collide_walls_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(
            a_rider_ground_state_collide_walls,
            SEEDS,
            &walls_setup,
            fakes::kernel_map,
            &[],
        );
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for target in [
                0x0011_fee8u32,
                0x0013_9a18,
                0x0032_f650,
                0x0033_42d0,
                0x0013_f410,
                0x0010_6538,
                0x0010_65b0,
                0x0011_e098,
                0x0010_5d98,
                0x0028_b180,
                0x0029_89a8,
                0x0032_f708,
            ] {
                assert!(h.contains(&target), "{target:#x} not reached");
            }
        });
    }

    // --- ObjPtrArray_MergeSort / ObjPtrArray_Sort. ------------------------------------------

    const ARR: u32 = DATA + 0x1_1000;
    const TMP: u32 = DATA + 0x1_2000;
    const OBJS: u32 = DATA + 0x1_4000;

    /// An array of `n` object pointers with keys (ties and keys with the top bit set),
    /// a temporary array filled with markers, and the registers `a0`..`a3`.
    fn sort_setup(c: &mut Cpu, seed: u32, pc: u32, n: i32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003c_0000_0000 ^ pc as u64, 0);
        c.pc = pc;
        for i in 0..40u32 {
            put32(c, TMP + 4 * i, 0xdead_0000 | i);
            let obj = OBJS + 0x100 * (i % 32);
            put32(c, ARR + 4 * i, obj);
        }
        for i in 0..32u32 {
            let key = pick(
                &mut r,
                &[
                    0u32,
                    1,
                    2,
                    3,
                    3,
                    5,
                    0x8000_0000,
                    0xffff_ffff,
                    0x7fff_ffff,
                    100,
                    7,
                    2,
                ],
            );
            put32(c, OBJS + 0x100 * i + OBJ_KEY, key);
        }
        c.g[A0][0] = sx(ARR);
        c.g[A1][0] = sx(ARR.wrapping_add((n as u32) << 2));
        c.g[A2][0] = sx(TMP);
    }

    fn sort_count(seed: u32) -> i32 {
        [
            2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 16, 17, 20, 25, 31, 32, 2, 3, 4, 5, 1, 0, 6, 7,
            14, 15,
        ][seed as usize % 28]
    }

    /// `MergeSort`: element counts 2 and up to 32 (the direct pair, the 3- and 4-element base
    /// cases, the recursion on both halves, odd and even splits), ties and keys with the top
    /// bit set, and counts 0 and 1; `a3` goes on to the recursion unchanged.
    #[test]
    fn obj_ptr_array_merge_sort_boundary() {
        fakes::boundary_mapped(
            a_obj_ptr_array_merge_sort,
            SEEDS,
            &|c, seed| sort_setup(c, seed, 0x0013_f8f8, sort_count(seed)),
            fakes::kernel_map,
            &[],
        );
    }

    /// `Sort`: none, one (copied), two and more elements (through the merge sort).
    #[test]
    fn obj_ptr_array_sort_boundary() {
        fakes::boundary_mapped(
            a_obj_ptr_array_sort,
            SEEDS,
            &|c, seed| sort_setup(c, seed, 0x0013_fad8, sort_count(seed)),
            fakes::kernel_map,
            &[],
        );
    }

    /// Typed side only: the result in the temporary array is sorted by the unsigned key.
    #[test]
    fn obj_ptr_array_sort_sorts() {
        for seed in 0..SEEDS {
            let n = sort_count(seed);
            let mut c = crate::difftest::fresh();
            sort_setup(&mut c, seed, 0x0013_fad8, n);
            a_obj_ptr_array_sort(&mut c);
            if n >= 2 {
                let keys: Vec<u32> = (0..n as u32)
                    .map(|i| {
                        let p = c.bus.read32(TMP + 4 * i);
                        c.bus.read32(p + OBJ_KEY)
                    })
                    .collect();
                assert!(
                    keys.windows(2).all(|w| w[0] <= w[1]),
                    "seed {seed}: {keys:?}"
                );
            }
        }
    }
}
