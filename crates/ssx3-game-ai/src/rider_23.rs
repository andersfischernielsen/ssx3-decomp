//! `src/ai/rider.cpp` and `src/ai/ai.cpp`, native (cluster n7, list `list-n7-ai-rider-23`):
//! `Rider_Reset` (`cRider::initAlways`) and `Rider_Place` (`cRider::putAt`).
//!
//! The rider, its handler, metrix and animation controller stay in guest RAM at their layout,
//! through the named offsets below. The temporaries of `Rider_Place` (the placed position, the
//! ground normal, the rotation quaternions) are Rust values; the buffers the register-level
//! callees fill (the world line, the hit record, the sin/cos pairs) live in a scratch frame of
//! the old body's size below `sp`.
//!
//! Floats: the FPU steps (the heading, the half angles, the sin and cos products) go through
//! [`FpuF32`]; the VU0 macro code (vector adds and scales, the dot products, the cross products,
//! the quaternion product, `sqrt`, `div`, `rsqrt` into Q) goes through [`VuF32`] in the old
//! operation order. `f12` is set wherever the old body leaves a value in it, because the call
//! oracle compares it at every call.
//!
//! Not reproduced on purpose: cycle charges, the old frames (`s` register and `ra` saves),
//! register leftovers (`v0`, `v1`, `a0`..`a3` the callees do not read, `at`, `f0`.., the FCC),
//! the VU0 register leftovers and the stack temporaries the old body kept its values in. Kernel
//! services: none.

use crate::abi::arg;
use crate::call::{gcall, gvcall, Unwound};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `void RiderMetrix_Reset(Metrix*)`.
const RIDER_METRIX_RESET: u32 = 0x0011_7540;
/// `void AnimController_Reset(RiderAnim*)` (`cRiderAnimBase::reset`).
const ANIM_RESET: u32 = 0x0031_1a50;
/// `void* BELibrary_GetInstance()`, `void* BELibrary_GetInterface(be, kind)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `int BECharacterInterface_GetIsGoofyFoot(iface, riderIndex)`.
const BE_IS_GOOFY: u32 = 0x0014_ef70;
/// `int BENewPlayerInterface_IsFirstTimeWC(iface, index)`.
const BE_FIRST_TIME_WC: u32 = 0x0014_5c38;
/// `int* BENewRaceInterface_GetLocation(iface)`.
const BE_GET_LOCATION: u32 = 0x0014_4bc0;
/// `void Rider_InitTrackPaths(Rider*, int)` (`cRider_initPath`).
const INIT_TRACK_PATHS: u32 = 0x0011_2180;
/// `void Rider_PlaceAtStart(Rider*)` (`cRider::putAtDropOffBC`).
const PLACE_AT_START: u32 = 0x0011_dd98;
/// `void Rider_PlaceAtMarker(Rider*, int id, int type)` (`cRider::putAtStartpoint`).
const PLACE_AT_MARKER: u32 = 0x0011_de60;
/// `void Rider_ResetMotion(Rider*, int notify)` (`cRider::cleanupAfterPutAt`).
const RESET_MOTION: u32 = 0x0011_df18;
/// `void Rider_SetMainState(Rider*, int)` and `Rider_SetSubState(Rider*, int)`.
const SET_MAIN_STATE: u32 = 0x0011_fe78;
const SET_SUB_STATE: u32 = 0x0011_fec8;
/// `void RiderMetrix_InterruptTrick(Metrix*, int, int)` (`cRiderMetrix_evTakeoff`).
const METRIX_INTERRUPT_TRICK: u32 = 0x0011_9e38;
/// `void Rider_ResetBoostMeter(Rider*)` (`cRider::initBoost`).
const RESET_BOOST_METER: u32 = 0x0012_0d58;
/// `void RiderBase_ResetFX(Handler*)`.
const BASE_RESET_FX: u32 = 0x0011_1890;
/// `void Rider_StopTransition(Rider*)` (`cRider_cancelRiderTransitions`).
const STOP_TRANSITION: u32 = 0x0012_5038;

/// `float Math_Atan(float)`, `float Math_Asin(float)`, `void Math_SinCos(float* s, float* c,
/// float angle)` (the angle in `f12`).
const MATH_ATAN: u32 = 0x0031_c228;
const MATH_ASIN: u32 = 0x0031_c128;
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `void CollSegment_ctor(line*, from*, to*, precision, f12 = scale)` (`cWorldLine`).
const SEGMENT_CTOR: u32 = 0x0032_e100;
/// `float Nash_FindClosestContact(nash, line*, hit*, hint)` (`cBXNash_terrainIntersect1`).
const TERRAIN_INTERSECT: u32 = 0x0033_6850;
/// `void Rider_BuildWorldMatrix(Rider*)` (`cRider_updateOrientationImplicit`).
const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
/// `AnimController_PlayAnim(anim, id, flags, f12 = blend)` and
/// `AnimController_EvaluatePose(anim, minParts)`.
const ANIM_PLAY: u32 = 0x0031_28e8;
const ANIM_SETUP: u32 = 0x0031_2598;
/// `void Rider_TickAnimation(Rider*, f12 = step)`, `Rider_UpdateSkeleton(Rider*)`,
/// `RiderModel_BuildBoneMatrices(model)`, `Rider_UpdateBounds(Rider*, int)`,
/// `OverlapList_GatherAll(list, bounds)`, `Rider_FindNearbyLights(Rider*)` and
/// `RaceProgress_ResetRider(aiIndex)`.
const TICK_ANIMATION: u32 = 0x0011_eb60;
const UPDATE_SKELETON: u32 = 0x0011_eb98;
const BUILD_BONE_MATRICES: u32 = 0x0031_03f0;
const UPDATE_BOUNDS: u32 = 0x0011_e150;
const OVERLAP_GATHER_ALL: u32 = 0x0033_2db8;
const FIND_NEARBY_LIGHTS: u32 = 0x0012_2088;
const RESET_RADAR_RIDER: u32 = 0x0021_05b0;

// --- Guest struct offsets and constants. ----------------------------------------------------------

/// The rider (`cRider`).
const R_FORWARD: u32 = 0x1b0;
const R_POS: u32 = 0x110;
const R_ROT: u32 = 0x120;
const R_ROT_OVERRIDE: u32 = 0x150;
const R_VELOCITY: u32 = 0x1e0;
/// The 19 smoothed channels (`target`, `rate`, `cur` words) start here, 12 bytes each.
const R_CHANNELS: u32 = 0x1f0;
const R_CHANNEL_ONE: u32 = 0x25c;
const R_STANCE_FLAG: u32 = 0x320;
const R_GOOFY: u32 = 0x324;
const R_GROUND_NORMAL: u32 = 0x370;
const R_GROUND_FORWARD: u32 = 0x3a0;
const R_GROUND_SIDE: u32 = 0x3b0;
const R_GROUND_VELOCITY: u32 = 0x3d0;
const R_IMPULSE: u32 = 0x3e0;
const R_GROUND_CONTACT: u32 = 0x460;
const R_PUNCH: u32 = 0x340;
const R_VISITED_IDS: u32 = 0x5b8;
const R_VTABLE: u32 = 0x6c0;
const R_HANDLER: u32 = 0x77c;
const R_MODEL: u32 = 0x780;
const R_ANIM: u32 = 0x784;
const R_METRIX: u32 = 0x790;
const R_OVERLAP: u32 = 0x860;
const R_LINE_HINT: u32 = 0x864;
const R_WALL_HINT: u32 = 0x868;
const R_AI_INDEX: u32 = 0x86c;
const R_VIEW_INDEX: u32 = 0x870;
const R_LOAD_STEP: u32 = 0x880;
/// The rider's bounds, handed to the overlap list.
const R_BOUNDS: u32 = 0x400;

/// `cRider::kLoadStepDone`.
const LOAD_STEP_DONE: u32 = 7;
/// The handler's motion and control state words, and the values `Rider_Reset` starts with
/// (`MS_Static`, `CS_Void`).
const H_MOTION_STATE: u32 = 0xde0;
const H_CONTROL_STATE: u32 = 0xde4;
const MS_STATIC: u32 = 3;
const CS_VOID: u32 = 0xd;
/// The rider's rubber-band values and check id (rider `+0xd8`, `+0xdc`, `+0xe0`).
const R_CHECK_ID: u32 = 0xd8;
const R_RUBBER_BEHIND: u32 = 0xdc;
const R_RUBBER_AHEAD: u32 = 0xe0;

/// The race description (`cBENewRaceInterface::newRace`): game mode and game path bytes.
const NEW_RACE: u32 = 0x0053_5bc8;
const NR_GAME_MODE: u32 = 0x48;
const NR_GAME_PATH: u32 = 0x49;
const GAMEMODE_FREERIDE: u8 = 4;
const GAMEMODE_TIMECHALLENGE: u8 = 5;
const GAMEMODE_PNTSCHALLENGE: u8 = 6;
/// `kLOCATION_ABC1`, and the location ranges the start point is chosen by.
const LOCATION_ABC1: i32 = 14;
const LOCATION_FIRST_ABC: i32 = 14;
const LOCATION_FIRST_HUB: i32 = 17;
const LOCATION_AFTER_HUBS: i32 = 22;

/// The rider's anim controller: the flip word, the origin position and the orientation
/// quaternion of the root offset.
const ANIM_FLIPPED: u32 = 0x18;
const ANIM_ORIGIN: u32 = 0x30;
const ANIM_ORIENTATION: u32 = 0x40;

/// Hint structs (`tIntHint`): five fields cleared by `ClearCache`.
const HINT_PATCH: u32 = 0;
const HINT_U: u32 = 4;
const HINT_V: u32 = 6;
const HINT_FIRST_TRI: u32 = 8;
const HINT_PRECISION: u32 = 0xc;

/// The world singleton at `gp - 0x848`; its game (`+0x84`) holds the BX nash (`+0x20`), the
/// game clock (`+0xc`, whose `+8` is the AI tick) and the view table (`+0x84`).
const GP_WORLD: u32 = 0x848;
const WORLD_GAME: u32 = 0x84;
const GAME_CLOCK: u32 = 0xc;
const CLOCK_TICK: u32 = 0x8;
const GAME_NASH: u32 = 0x20;
const GAME_VIEWS: u32 = 0x84;
/// A view slot's object (`+0xa8`), whose vtable (`+0x14`) slot 4 resets the camera.
const VIEW_OBJECT: u32 = 0xa8;
const VIEW_VTABLE: u32 = 0x14;

/// The rider vtable's vibration reset (slot 16) and the camera reset slot (4).
const VT_VIBRATION_RESET: u32 = 16;
const VT_CAMERA_RESET: u32 = 4;

/// Vector constants in the image: the up axis, the origin and the zero vector.
const AXIS: u32 = 0x004f_f160;
const ORIGIN: u32 = 0x004f_f130;
const ZERO: u32 = 0x004f_f120;

/// `.lit4` constants (`gp - off`).
const LIT_PI: u32 = 0x7990;
const LIT_TILT_MIN: u32 = 0x7994;
const LIT_YAW_OFFSET: u32 = 0x7998;
const LIT_RAY_PRECISION: u32 = 0x799c;
const LIT_RAY_BELOW: u32 = 0x79a0;
const LIT_ADD_PI: u32 = 0x79a8;
const LIT_SUB_PI: u32 = 0x79a4;
const LIT_HALF_PI: u32 = 0x79ac;
const LIT_MINUS_HALF_PI: u32 = 0x79b0;

/// The ray reaches this far above the position (`li at, 200.0`).
const RAY_ABOVE: VuF32 = VuF32(0x4348_0000);
/// `0.5`: the half angle factor (`li at, 0.5`).
const HALF: FpuF32 = FpuF32(0x3f00_0000);
/// `-1.0`: the default blend of `AnimController_PlayAnim`.
const MINUS_ONE: u32 = 0xbf80_0000;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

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

/// A `gp`-relative word (`gp - off`).
fn gp_word(c: &mut Cpu, off: u32) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_sub(off))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    FpuF32(gp_word(c, off))
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a & !15);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// `sq` / `sqc2`.
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a & !15, q);
}

/// `vadd.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// `vsub.xyzw`.
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`), then `vsub.w vf6, vf6, vf6`: the cross product
/// `a x b` with a cleared w lane.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The VU0 quaternion product `a * b` (`vf4 = a`, `vf5 = b`): the vector part is
/// `a.xyz * b.w + b.xyz * a.w + (a x b)`, the scalar part `a.w * b.w - a.x * b.x - a.y * b.y -
/// a.z * b.z`, each with the old accumulator rounding.
fn quat_mul(a: V4, b: V4) -> V4 {
    let prod = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cross = vcross(a, b);
    let mut r = [VuF32::ZERO; 4];
    for k in 0..3 {
        let acc = a[k] * b[3];
        let acc = VuF32::madd(acc, b[k], a[3]);
        r[k] = VuF32::madd(acc, cross[k], VuF32::ONE);
    }
    let acc = prod[3] - prod[0];
    let acc = VuF32::msub(acc, VuF32::ONE, prod[1]);
    r[3] = VuF32::msub(acc, VuF32::ONE, prod[2]);
    r
}

/// The quaternion `{s * axis, c}` of a rotation about `axis` by the angle whose sine and cosine
/// are `s` and `c` (the FPU products `sin * axis.k`).
fn axis_quat(axis: V4, s: u32, cos: u32) -> V4 {
    let s = FpuF32(s);
    [
        VuF32((s * FpuF32(axis[0].0)).0),
        VuF32((s * FpuF32(axis[1].0)).0),
        VuF32((s * FpuF32(axis[2].0)).0),
        VuF32(cos),
    ]
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads and fills); the callee's own frame lies below it and `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// `Math_SinCos(&s, &c, angle)` through the pair of words at `at` (`f12` = the angle, set by the
/// caller): `(sin, cos)` bits.
fn sin_cos(c: &mut Cpu, at: u32) -> R<(u32, u32)> {
    gcall(c, MATH_SIN_COS, [at, at.wrapping_add(4)])?;
    let sin = rd32(c, at);
    let cos = rd32(c, at.wrapping_add(4));
    Ok((sin, cos))
}

/// `BELibrary_GetInterface(BELibrary_GetInstance(), kind)`.
fn be_interface(c: &mut Cpu, kind: u32) -> R<u32> {
    let lib = gcall(c, BE_GET_INSTANCE, [0u32; 0])?;
    gcall(c, BE_GET_INTERFACE, [lib, kind])
}

/// `location = *BENewRaceInterface_GetLocation(iface)`.
fn race_location(c: &mut Cpu, iface: u32) -> R<i32> {
    let p = gcall(c, BE_GET_LOCATION, [iface])?;
    Ok(rd32(c, p) as i32)
}

/// A byte of the race description, sign-extended as `lb` does.
fn race_byte(c: &mut Cpu, off: u32) -> i8 {
    c.lb(NEW_RACE.wrapping_add(off)) as i8
}

// --- Rider_Reset. -------------------------------------------------------------------------------

/// `void Rider_Reset(cRider* self)` (0x11d390, `cRider::initAlways`): when the rider's load step
/// (`+0x880`) is 7 (loaded), reset it for a new race: the handler's states, the metrix and the
/// anim controller, the stance (goofy flag) and the track paths, then place it: a first-time
/// world-circuit rider at the ABC1 location in free ride goes to the drop-off (`PlaceAtStart`,
/// main state 1, sub state 4, a takeoff for the metrix); in the free ride, time challenge and
/// points challenge modes it goes to a start point chosen by the location (`PlaceAtMarker` and
/// `ResetMotion`); otherwise main state 3 and sub state 6. Off the world circuit (game path
/// byte non-zero) the boost meter is reset. Finally the timers and counters are cleared, the
/// start tick is taken from the game clock, the vibration (vtable slot 16) and the handler's FX
/// are reset and the transition stopped.
pub fn rider_reset(c: &mut Cpu, rider: u32) -> R<()> {
    if rd32(c, rider.wrapping_add(R_LOAD_STEP)) != LOAD_STEP_DONE {
        return Ok(());
    }

    // The handler's states, the rubber band values and the check id.
    let handler = rd32(c, rider.wrapping_add(R_HANDLER));
    wr32(c, handler.wrapping_add(H_MOTION_STATE), MS_STATIC);
    let handler = rd32(c, rider.wrapping_add(R_HANDLER));
    wr32(c, handler.wrapping_add(H_CONTROL_STATE), CS_VOID);
    wr32(c, rider.wrapping_add(R_RUBBER_BEHIND), 0);
    let metrix = rd32(c, rider.wrapping_add(R_METRIX));
    wr32(c, rider.wrapping_add(R_RUBBER_AHEAD), 0);
    wr32(c, rider.wrapping_add(R_CHECK_ID), u32::MAX);
    gcall(c, RIDER_METRIX_RESET, [metrix])?;

    // The anim controller, the stance and the track paths.
    let anim = rd32(c, rider.wrapping_add(R_ANIM));
    gcall(c, ANIM_RESET, [anim])?;
    let iface = be_interface(c, 2)?;
    let ai = rd32(c, rider.wrapping_add(R_AI_INDEX));
    let goofy = gcall(c, BE_IS_GOOFY, [iface, ai])?;
    wr32(c, rider.wrapping_add(R_GOOFY), goofy);
    gcall(c, INIT_TRACK_PATHS, [rider, 1])?;
    let race_iface = be_interface(c, 0)?;
    let player_iface = be_interface(c, 1)?;
    let ai = rd32(c, rider.wrapping_add(R_AI_INDEX));
    let first_time = gcall(c, BE_FIRST_TIME_WC, [player_iface, ai])?;

    // The drop-off: a first-time world-circuit rider at ABC1 in free ride.
    let mut dropped = false;
    // Whether the free ride mode counts before the time and points challenges.
    let mut free_ride_counts = true;
    if first_time != 0 && race_byte(c, NR_GAME_PATH) == 0 {
        let location = race_location(c, race_iface)?;
        if location == LOCATION_ABC1 {
            if race_byte(c, NR_GAME_MODE) as u8 == GAMEMODE_FREERIDE {
                gcall(c, PLACE_AT_START, [rider])?;
                gcall(c, SET_MAIN_STATE, [rider, 1])?;
                gcall(c, SET_SUB_STATE, [rider, 4])?;
                let metrix = rd32(c, rider.wrapping_add(R_METRIX));
                gcall(c, METRIX_INTERRUPT_TRICK, [metrix, 0, 0])?;
                dropped = true;
            } else {
                free_ride_counts = false;
            }
        }
    }

    if !dropped {
        let mode = race_byte(c, NR_GAME_MODE) as u8;
        let at_start_point = (free_ride_counts && mode == GAMEMODE_FREERIDE)
            || mode == GAMEMODE_TIMECHALLENGE
            || mode == GAMEMODE_PNTSCHALLENGE;
        if at_start_point {
            // The start point by location: the hubs 0 / 2, the ABC locations the rider's own
            // start / 1, everything else 1 / 2.
            let location = race_location(c, race_iface)?;
            let (id, kind) = if location < LOCATION_FIRST_ABC {
                (1, 2)
            } else if location < LOCATION_FIRST_HUB {
                (rd32(c, rider.wrapping_add(R_AI_INDEX)), 1)
            } else if location < LOCATION_AFTER_HUBS {
                (0, 2)
            } else {
                (1, 2)
            };
            gcall(c, PLACE_AT_MARKER, [rider, id, kind])?;
            gcall(c, RESET_MOTION, [rider, 0])?;
        } else {
            gcall(c, SET_MAIN_STATE, [rider, 3])?;
            gcall(c, SET_SUB_STATE, [rider, 6])?;
        }
    }

    // Off the world circuit the boost starts afresh.
    if race_byte(c, NR_GAME_PATH) != 0 {
        gcall(c, RESET_BOOST_METER, [rider])?;
    }

    // The timers and counters.
    let world = gp_word(c, GP_WORLD);
    wr32(c, rider.wrapping_add(0x470), MINUS_ONE);
    wr32(c, rider.wrapping_add(0x3fc), 0);
    wr32(c, rider.wrapping_add(0x2f0), 0);
    wr32(c, rider.wrapping_add(0x2f4), 0);
    wr32(c, rider.wrapping_add(0x480), 0);
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let clock = rd32(c, game.wrapping_add(GAME_CLOCK));
    let tick = rd32(c, clock.wrapping_add(CLOCK_TICK));
    wr32(c, rider.wrapping_add(0x478), 0);
    wr32(c, rider.wrapping_add(0x474), tick);
    wr32(c, rider.wrapping_add(0x47c), 0);
    wr32(c, rider.wrapping_add(0x59c), 0);
    wr32(c, rider.wrapping_add(0x2e8), 0);
    wr32(c, rider.wrapping_add(0x2ec), 0);
    wr32(c, rider.wrapping_add(0x5a0), 0);
    gvcall(c, rider, R_VTABLE, VT_VIBRATION_RESET, &[])?;
    let handler = rd32(c, rider.wrapping_add(R_HANDLER));
    gcall(c, BASE_RESET_FX, [handler])?;
    wr32(c, rider.wrapping_add(0x5a4), 0);
    wr32(c, rider.wrapping_add(0x5a8), 0);
    wr32(c, rider.wrapping_add(0x5ac), 0);
    wr32(c, rider.wrapping_add(0xf0), 0);
    wr32(c, rider.wrapping_add(0xf4), 0);
    wr32(c, rider.wrapping_add(0xf8), u32::MAX);
    wr32(c, rider.wrapping_add(0x100), 1);
    gcall(c, STOP_TRANSITION, [rider])?;
    wr32(c, rider.wrapping_add(0x5b0), 0);
    Ok(())
}

fn a_rider_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if rider_reset(c, arg(c, 0)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_Place. -------------------------------------------------------------------------------

/// `tIntHint` cache clear: the five fields the hint pointer addresses.
fn clear_hint(c: &mut Cpu, hint: u32) {
    wr32(c, hint.wrapping_add(HINT_PRECISION), 0);
    wr32(c, hint.wrapping_add(HINT_PATCH), 0);
    c.sh(hint.wrapping_add(HINT_U), 0);
    c.sh(hint.wrapping_add(HINT_V), 0);
    wr32(c, hint.wrapping_add(HINT_FIRST_TRI), 0);
}

/// `atan2(y, x)` as the old body computes it: `atan(y / x)` turned by a half turn on the left
/// half plane, and a quarter turn (or `y`) on the axis. `f12` is left as the old body leaves it
/// (the last intermediate; untouched when `x` is zero).
fn heading(c: &mut Cpu, x: FpuF32, y: FpuF32) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    if x.eq_s(zero) {
        if y.eq_s(zero) {
            return Ok(y);
        }
        // `lwc1 f20, -0x79b0` sits in the delay slot of the compare: the negative quarter turn
        // unless `0 <= y`.
        return Ok(if zero.le(y) {
            lit(c, LIT_HALF_PI)
        } else {
            lit(c, LIT_MINUS_HALF_PI)
        });
    }
    c.f[12] = y.div(x).0;
    gcall(c, MATH_ATAN, [0u32; 0])?;
    let mut angle = FpuF32(c.f[0]);
    c.f[12] = angle.0;
    if x.lt(zero) {
        angle = if zero.lt(y) {
            angle + lit(c, LIT_ADD_PI)
        } else {
            angle - lit(c, LIT_SUB_PI)
        };
        c.f[12] = angle.0;
    }
    Ok(angle)
}

/// The ray the drop casts: the position moved along the up axis from far below to `RAY_ABOVE`;
/// a hit at or beyond the surface replaces the position and the normal. Returns the (position,
/// normal) pair and leaves `f12` as the old body does.
fn drop_ray(c: &mut Cpu, buf: u32, pos_ptr: u32, p: V4, n: V4) -> R<(V4, V4)> {
    let axis = rdq(c, AXIS);
    let below = lit(c, LIT_RAY_BELOW);
    let from = vadd(rdq(c, pos_ptr), vscale(axis, VuF32(below.0)));
    let to = vadd(rdq(c, pos_ptr), vscale(axis, RAY_ABOVE));
    wrq(c, buf.wrapping_add(0x20), from);
    wrq(c, buf.wrapping_add(0x30), to);
    c.f[12] = lit(c, LIT_RAY_PRECISION).0;
    gcall(
        c,
        SEGMENT_CTOR,
        [
            buf.wrapping_add(0xe0),
            buf.wrapping_add(0x20),
            buf.wrapping_add(0x30),
            2,
        ],
    )?;
    let world = gp_word(c, GP_WORLD);
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let nash = rd32(c, game.wrapping_add(GAME_NASH));
    gcall(
        c,
        TERRAIN_INTERSECT,
        [nash, buf.wrapping_add(0xe0), buf.wrapping_add(0x60), 0],
    )?;
    let distance = FpuF32(c.f[0]);
    if FpuF32::ZERO.le(distance) {
        Ok((
            rdq(c, buf.wrapping_add(0x60)),
            rdq(c, buf.wrapping_add(0x70)),
        ))
    } else {
        Ok((p, n))
    }
}

/// `void Rider_Place(cRider* self, Vec* pos, Vec* dir, int anim, float drop)` (0x11d660,
/// `cRider::putAt`): put the rider at `pos` facing the heading of `dir` (x and y only). When
/// `drop >= 0` a ray from 7000 below to 200 above the position finds the ground (`CollSegment`,
/// `Nash_FindClosestContact`); a hit replaces the position and the up normal, and the rider
/// stands `drop` above. The rotation is the heading about the up axis, turned by a tilt to the
/// ground normal when that differs from the up axis by more than the threshold. The ground
/// frame, the velocity, the impulse and all 19 smoothed channels are reset, the stance is taken
/// from the goofy flag (the root offset turned half a turn when switched), animation `anim` is
/// played and set up, the animation, skeleton, model, bounds, overlap list and lights are
/// refreshed, the radar flag and the vibration are reset, and a rider with a view (`+0x870`
/// below 2) resets its camera.
///
/// `hold` is `f12` as it comes in.
pub fn rider_place(
    c: &mut Cpu,
    rider: u32,
    pos_ptr: u32,
    dir: u32,
    anim_id: u32,
    hold: FpuF32,
) -> R<()> {
    // The old frame: the hit record at `+0x60`, the world line at `+0xe0` (up to the saved `ra`
    // at `+0x1b0`), the sin/cos pairs at `+0x190..+0x1a8`.
    framed(c, 0x230, |c, buf| {
        let zero = FpuF32::ZERO;
        let axis = rdq(c, AXIS);

        // The hint caches.
        let hint = rd32(c, rider.wrapping_add(R_LINE_HINT));
        clear_hint(c, hint);
        let hint = rd32(c, rider.wrapping_add(R_WALL_HINT));
        clear_hint(c, hint);

        let mut p = rdq(c, pos_ptr);
        let mut n = axis;
        let x = rdf(c, dir);
        let y = rdf(c, dir.wrapping_add(4));
        let angle = heading(c, x, y)?;
        wr32(c, rider.wrapping_add(R_VISITED_IDS), u32::MAX);

        // The drop: ground position and normal, then `drop` above it.
        if zero.le(hold) {
            let (hit, normal) = drop_ray(c, buf, pos_ptr, p, n)?;
            p = hit;
            n = normal;
            let axis = rdq(c, AXIS);
            p = vadd(p, vscale(axis, VuF32(hold.0)));
        }

        // The position and the rotation: the heading about the up axis, then the tilt.
        let half = (angle - lit(c, LIT_YAW_OFFSET)) * HALF;
        wrq(c, rider.wrapping_add(R_POS), p);
        c.f[12] = half.0;
        let (sin, cos) = sin_cos(c, buf.wrapping_add(0x190))?;
        wr32(c, rider.wrapping_add(R_ROT_OVERRIDE), 0);
        let axis = rdq(c, AXIS);
        wrq(c, rider.wrapping_add(R_ROT), axis_quat(axis, sin, cos));
        let tilt = vcross(axis, n);
        let length = VuF32::sqrt(vdot(tilt, tilt));
        if lit(c, LIT_TILT_MIN).lt(FpuF32(length.0)) {
            let unit = vscale(tilt, VuF32::div(VuF32::ONE, length));
            c.f[12] = FpuF32(length.0).min(FpuF32::ONE).0;
            gcall(c, MATH_ASIN, [0u32; 0])?;
            let tilt_half = FpuF32(c.f[0]) * HALF;
            c.f[12] = tilt_half.0;
            let (sin, cos) = sin_cos(c, buf.wrapping_add(0x198))?;
            let q = axis_quat(unit, sin, cos);
            let heading_rot = rdq(c, rider.wrapping_add(R_ROT));
            wrq(c, rider.wrapping_add(R_ROT), quat_mul(q, heading_rot));
        }
        gcall(c, BUILD_WORLD_MATRIX, [rider])?;

        // The ground frame: the normal, the forward row flattened against it and normalised,
        // and the side.
        let forward = rdq(c, rider.wrapping_add(R_FORWARD));
        wrq(c, rider.wrapping_add(R_GROUND_NORMAL), n);
        let zero_vec = rdq(c, ZERO);
        wrq(c, rider.wrapping_add(R_GROUND_VELOCITY), zero_vec);
        let along = vdot(forward, n);
        let flat = vsub(forward, vscale(n, along));
        let ground_forward = vscale(flat, VuF32::rsqrt(VuF32::ONE, vdot(flat, flat)));
        wrq(c, rider.wrapping_add(R_GROUND_FORWARD), ground_forward);
        wrq(
            c,
            rider.wrapping_add(R_GROUND_SIDE),
            vcross(n, ground_forward),
        );

        // The reset state: contact point, velocity, impulse, the smoothed channels (channel 9
        // starts at 1.0), spin, flip, boost, rail, press and the reaction event.
        let pos = rdq(c, rider.wrapping_add(R_POS));
        wrq(c, rider.wrapping_add(R_GROUND_CONTACT), pos);
        wrq(c, rider.wrapping_add(R_VELOCITY), zero_vec);
        wr32(c, rider.wrapping_add(0x438), 0);
        wr32(c, rider.wrapping_add(0x454), 0);
        wrq(c, rider.wrapping_add(R_IMPULSE), zero_vec);
        wr32(c, rider.wrapping_add(0x3f0), 0);
        wr32(c, rider.wrapping_add(0x3f4), 0);
        // Channels 0..=8, then channel 9 (`target` and `cur` 1.0, `rate` 0), then 10..=18.
        for off in (0..9 * 12).step_by(4) {
            wr32(c, rider.wrapping_add(R_CHANNELS + off), 0);
        }
        wr32(c, rider.wrapping_add(R_CHANNEL_ONE + 8), FpuF32::ONE.0);
        wr32(c, rider.wrapping_add(R_CHANNEL_ONE), FpuF32::ONE.0);
        wr32(c, rider.wrapping_add(R_CHANNEL_ONE + 4), 0);
        for off in (0..9 * 12).step_by(4) {
            wr32(c, rider.wrapping_add(R_CHANNEL_ONE + 12 + off), 0);
        }
        for off in [0x2dc, 0x2e0, 0x2fc] {
            wr32(c, rider.wrapping_add(off), 0);
        }
        wr32(c, rider.wrapping_add(0x300), FpuF32::ONE.0);
        wr32(c, rider.wrapping_add(0x318), FpuF32::ONE.0);
        for off in [0x31c, 0x328, 0x32c, 0x330] {
            wr32(c, rider.wrapping_add(off), 0);
        }
        let goofy = rd32(c, rider.wrapping_add(R_GOOFY));
        for off in [0x350, 0x358, 0x35c] {
            wr32(c, rider.wrapping_add(off), 0);
        }
        wrq(c, rider.wrapping_add(R_PUNCH), zero_vec);
        wr32(c, rider.wrapping_add(R_STANCE_FLAG), goofy);
        wr32(c, rider.wrapping_add(0x354), u32::MAX);

        // The anim controller: reset, the flipped stance and the root orientation offset.
        let anim = rd32(c, rider.wrapping_add(R_ANIM));
        gcall(c, ANIM_RESET, [anim])?;
        let anim = rd32(c, rider.wrapping_add(R_ANIM));
        let stance = rd32(c, rider.wrapping_add(R_STANCE_FLAG));
        wr32(c, anim.wrapping_add(ANIM_FLIPPED), stance);
        let stance = rd32(c, rider.wrapping_add(R_STANCE_FLAG));
        // `clear f12; neg.s f12` (minus zero) or minus pi: the yaw of the flipped stance.
        let yaw = if stance == 0 {
            -FpuF32::ZERO
        } else {
            -lit(c, LIT_PI)
        };
        c.f[12] = yaw.0;
        let anim = rd32(c, rider.wrapping_add(R_ANIM));
        let origin = rdq(c, ORIGIN);
        c.f[12] = (FpuF32(c.f[12]) * HALF).0;
        wrq(c, anim.wrapping_add(ANIM_ORIGIN), origin);
        let (sin, cos) = sin_cos(c, buf.wrapping_add(0x1a0))?;
        let axis = rdq(c, AXIS);
        wrq(
            c,
            anim.wrapping_add(ANIM_ORIENTATION),
            axis_quat(axis, sin, cos),
        );

        // Play the animation, set it up and refresh everything that follows from the pose.
        c.f[12] = MINUS_ONE;
        let anim = rd32(c, rider.wrapping_add(R_ANIM));
        gcall(c, ANIM_PLAY, [anim, anim_id, 0])?;
        let anim = rd32(c, rider.wrapping_add(R_ANIM));
        gcall(c, ANIM_SETUP, [anim, 0])?;
        c.f[12] = FpuF32::ONE.0;
        gcall(c, TICK_ANIMATION, [rider])?;
        gcall(c, UPDATE_SKELETON, [rider])?;
        let model = rd32(c, rider.wrapping_add(R_MODEL));
        gcall(c, BUILD_BONE_MATRICES, [model])?;
        gcall(c, UPDATE_BOUNDS, [rider, 0])?;
        let overlap = rd32(c, rider.wrapping_add(R_OVERLAP));
        gcall(
            c,
            OVERLAP_GATHER_ALL,
            [overlap, rider.wrapping_add(R_BOUNDS)],
        )?;
        gcall(c, FIND_NEARBY_LIGHTS, [rider])?;
        let ai = rd32(c, rider.wrapping_add(R_AI_INDEX));
        gcall(c, RESET_RADAR_RIDER, [ai])?;
        gvcall(c, rider, R_VTABLE, VT_VIBRATION_RESET, &[])?;

        // A rider with a view resets its camera.
        let view = rd32(c, rider.wrapping_add(R_VIEW_INDEX));
        let world = gp_word(c, GP_WORLD);
        if view < 2 {
            let game = rd32(c, world.wrapping_add(WORLD_GAME));
            let views = rd32(c, game.wrapping_add(GAME_VIEWS));
            if views != 0 {
                let slot = rd32(c, views.wrapping_add(view * 4).wrapping_add(4));
                let object = rd32(c, slot.wrapping_add(VIEW_OBJECT));
                gvcall(c, object, VIEW_VTABLE, VT_CAMERA_RESET, &[])?;
            }
        }
        Ok(())
    })
}

fn a_rider_place(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let hold = FpuF32(c.f[12]);
    let (rider, pos, dir, anim) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    if rider_place(c, rider, pos, dir, anim, hold).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_d390, a_rider_reset, "Rider_Reset"),
    (0x0011_d660, a_rider_place, "Rider_Place"),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, Rng, DATA, GAME_GP, SP};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x64d0;
    const MAGIC: u32 = 0x5e07_004d;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    /// The call counter, the script of random words the scripted callees answer from, and the
    /// answers of the reset's back-end queries.
    const COUNTER: u32 = DATA + 0x10f00;
    const ANS_GOOFY: u32 = DATA + 0x10f10;
    const ANS_FIRST_TIME: u32 = DATA + 0x10f14;
    const LOCATION_WORD: u32 = DATA + 0x10f18;
    const SCRIPT: u32 = DATA + 0x10f40;
    /// What the world line fake saw (the two endpoints).
    const REC: u32 = DATA + 0x30000;
    const REC_NEXT: u32 = DATA + 0x2fff0;

    const RIDER: u32 = DATA + 0x12000;
    const HANDLER: u32 = DATA + 0x14000;
    const METRIX: u32 = DATA + 0x15000;
    const ANIM: u32 = DATA + 0x15100;
    const RIDER_VT: u32 = DATA + 0x15400;
    const WORLD: u32 = DATA + 0x15800;
    const GAME: u32 = DATA + 0x15900;
    const CLOCK: u32 = DATA + 0x15a00;
    const POS: u32 = DATA + 0x16000;
    const DIR: u32 = DATA + 0x16010;
    const VIEW_TABLE: u32 = DATA + 0x16200;
    const VIEW_OBJ: [u32; 2] = [DATA + 0x16300, DATA + 0x16400];
    const VIEW_SUB: [u32; 2] = [DATA + 0x16500, DATA + 0x16600];
    const VIEW_VT: [u32; 2] = [DATA + 0x16700, DATA + 0x16800];
    const HINT_A: u32 = DATA + 0x16a00;
    const HINT_B: u32 = DATA + 0x16a40;

    /// Targets of the vtable slots (functions with override slots the fakes take over).
    const FN_VIBRATION: u32 = 0x0011_1860;
    const FN_CAMERA: u32 = 0x0012_2048;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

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

    /// The next word of the script.
    fn scripted(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        c.bus.read32(SCRIPT + 4 * (n % 16))
    }

    /// A float in `[-range, range)` from a word.
    fn spread(w: u32, range: f32) -> u32 {
        let u = w as f32 / u32::MAX as f32;
        ((u * 2.0 - 1.0) * range).to_bits()
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // The callees take their arguments from the registers the call oracle compares (up to the
    // last argument the typed side passes, `f12` and `f13` always); a fake only answers, and
    // records what the registers do not show: the contents of the quadwords it is handed.
    gated_fakes! {
        fake_metrix_reset s00 OVERRIDE_00117540 f_00117540__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_anim_reset s10 OVERRIDE_00311A50 f_00311a50__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            0x0081_0000 | (scripted(c) & 0xfff0)
        }
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let kind = reg32(c, A1);
            0x0082_0000 | ((kind & 0xf) << 12) | (scripted(c) & 0xff0)
        }
        fake_goofy s01 OVERRIDE_0014EF70 f_0014ef70__generated |c| {
            c.bus.read32(ANS_GOOFY)
        }
        fake_init_paths s00 OVERRIDE_00112180 f_00112180__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_first_time s01 OVERRIDE_00145C38 f_00145c38__generated |c| {
            c.bus.read32(ANS_FIRST_TIME)
        }
        fake_location s01 OVERRIDE_00144BC0 f_00144bc0__generated |c| {
            LOCATION_WORD
        }
        fake_place_at_start s00 OVERRIDE_0011DD98 f_0011dd98__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_set_main s00 OVERRIDE_0011FE78 f_0011fe78__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_set_sub s00 OVERRIDE_0011FEC8 f_0011fec8__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_interrupt_trick s00 OVERRIDE_00119E38 f_00119e38__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_place_at_marker s00 OVERRIDE_0011DE60 f_0011de60__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_reset_motion s00 OVERRIDE_0011DF18 f_0011df18__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_boost_meter s00 OVERRIDE_00120D58 f_00120d58__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_reset_fx s00 OVERRIDE_00111890 f_00111890__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_stop_transition s00 OVERRIDE_00125038 f_00125038__generated |c| {
            let _ = scripted(c);
            0
        }
        // The vibration reset (rider vtable slot 16) and the camera reset (view slot 4).
        fake_vibration s00 OVERRIDE_00111860 f_00111860__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_camera s00 OVERRIDE_00122048 f_00122048__generated |c| {
            let _ = scripted(c);
            0
        }
        // `atan` and `asin`: an answer that depends on the argument.
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let w = c.f[12].wrapping_mul(0x9e37_79b1) ^ scripted(c);
            c.f[0] = spread(w, 1.5);
            0
        }
        fake_asin s10 OVERRIDE_0031C128 f_0031c128__generated |c| {
            let w = c.f[12].wrapping_mul(0x85eb_ca6b) ^ scripted(c);
            c.f[0] = spread(w, 1.6);
            0
        }
        // The sine and cosine of the angle, written through the pointers like the real one.
        fake_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            let x = f32::from_bits(f12);
            let (s, co) = if x.is_finite() { (x.sin(), x.cos()) } else { (0.0, 1.0) };
            c.bus.write32(a0, s.to_bits());
            c.bus.write32(a1, co.to_bits());
            0
        }
        // The world line: records the endpoints it is handed.
        fake_segment s11 OVERRIDE_0032E100 f_0032e100__generated |c| {
            let (a1, a2) = (reg32(c, A1), reg32(c, A2));
            let q: Vec<u32> = [a1, a2]
                .into_iter()
                .flat_map(|p| (0..4).map(move |k| p + 4 * k))
                .map(|a| c.bus.read32(a))
                .collect();
            rec_words(c, &q);
            0
        }
        // The terrain probe: writes the hit position and normal through its third argument and
        // answers a distance of either sign. The normal is random, nearly the up axis (around
        // the tilt threshold) or exactly the up axis.
        fake_nash s11 OVERRIDE_00336850 f_00336850__generated |c| {
            let a2 = reg32(c, A2);
            for k in 0..4 {
                let w = scripted(c);
                c.bus.write32(a2 + 4 * k, spread(w, 1000.0));
            }
            let axis: Vec<u32> = (0..4).map(|k| c.bus.read32(AXIS + 4 * k)).collect();
            let mode = scripted(c) % 4;
            let normal: Vec<u32> = match mode {
                0 => (0..4).map(|_| { let w = scripted(c); spread(w, 1.0) }).collect(),
                1 => {
                    let eps = [0.0005f32, 0.0009, 0.0011, 0.002, 0.01][scripted(c) as usize % 5];
                    let x = f32::from_bits(axis[0]) + eps;
                    vec![x.to_bits(), axis[1], axis[2], axis[3]]
                }
                2 => axis,
                _ => (0..4).map(|_| { let w = scripted(c); spread(w, 3.0) }).collect(),
            };
            for (k, w) in normal.iter().enumerate() {
                c.bus.write32(a2 + 0x10 + 4 * k as u32, *w);
            }
            let d = scripted(c);
            let mag = spread(scripted(c), 500.0) & 0x7fff_ffff;
            c.f[0] = if d & 1 == 0 { mag } else { mag | 0x8000_0000 };
            0
        }
        fake_build_matrix s00 OVERRIDE_0011E098 f_0011e098__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_anim_play s10 OVERRIDE_003128E8 f_003128e8__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_anim_setup s10 OVERRIDE_00312598 f_00312598__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_tick_animation s00 OVERRIDE_0011EB60 f_0011eb60__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_update_skeleton s00 OVERRIDE_0011EB98 f_0011eb98__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_bone_matrices s10 OVERRIDE_003103F0 f_003103f0__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_update_bounds s00 OVERRIDE_0011E150 f_0011e150__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_overlap s11 OVERRIDE_00332DB8 f_00332db8__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_lights s00 OVERRIDE_00122088 f_00122088__generated |c| {
            let _ = scripted(c);
            0
        }
        fake_radar s05 OVERRIDE_002105B0 f_002105b0__generated |c| {
            let _ = scripted(c);
            0
        }
    }

    /// A scrambled machine at `entry`, the image loaded (the `.lit4` pool and the vector
    /// constants), the fakes armed with a script of random words, the stack window zeroed (the
    /// old body reads stack words it never wrote), then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_004d_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                elf_image(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                put32(c, REC_NEXT, 0);
                for i in 0..16 {
                    let w = r.next_u32();
                    put32(c, SCRIPT + 4 * i, w);
                }
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// A random float: mostly in `[-range, range)`, now and then an edge value.
    fn rf(r: &mut Rng, range: f32) -> u32 {
        if r.next_u32() % 12 == 0 {
            r.edge_f32()
        } else {
            r.f32(range)
        }
    }

    fn put_quad(c: &mut Cpu, a: u32, q: [u32; 4]) {
        for (i, w) in q.iter().enumerate() {
            put32(c, a + 4 * i as u32, *w);
        }
    }

    fn vec4(r: &mut Rng, range: f32, w_zero: bool) -> [u32; 4] {
        let w = if w_zero { 0 } else { rf(r, range) };
        [rf(r, range), rf(r, range), rf(r, range), w]
    }

    fn fill_rider(c: &mut Cpu, r: &mut Rng) {
        for off in (0..0x900).step_by(4) {
            let w = r.next_u32();
            put32(c, RIDER + off, w);
        }
    }

    fn set_world(c: &mut Cpu) {
        put32(c, GAME_GP - GP_WORLD, WORLD);
        put32(c, WORLD + WORLD_GAME, GAME);
    }

    /// The rider's vtable (slot 16 at `+0x80`) with a signed delta.
    fn set_rider_vtable(c: &mut Cpu, r: &mut Rng) {
        put32(c, RIDER + R_VTABLE, RIDER_VT);
        let delta = (r.next_u32() % 0x200) as i16 - 0x100;
        put32(
            c,
            RIDER_VT + 0x80,
            delta as u16 as u32 | (r.next_u32() & 0xffff_0000),
        );
        put32(c, RIDER_VT + 0x84, FN_VIBRATION);
    }

    // --- Rider_Reset. --------------------------------------------------------------------------

    fn old_reset(c: &mut Cpu) {
        ssx3_ee::s00::f_0011d390__generated(c);
    }

    fn new_reset(c: &mut Cpu) {
        a_rider_reset(c);
    }

    /// The location the back end answers: around every threshold of the start point choice.
    fn location(r: &mut Rng) -> u32 {
        match r.next_u32() % 10 {
            0 => 0,
            1 => 13,
            2 | 3 => 14,
            4 => 15,
            5 => 16,
            6 => 17 + r.next_u32() % 5,
            7 => 22 + r.next_u32() % 8,
            8 => (-(r.next_u32() as i32 % 20)) as u32,
            _ => r.next_u32() % 40,
        }
    }

    /// `Rider_Reset`. By seed: the load step 7 (one seed in eight not: nothing happens); the
    /// first-time answer zero or not; the game path byte zero, positive or negative (the boost
    /// meter); the game mode around 4, 5 and 6 (and others: the state change); the location at
    /// ABC1 (14) and every threshold of the start point choice (< 14, 14..16, 17..21, >= 22,
    /// negative); the goofy answer; a signed vibration delta. Together they reach the drop-off
    /// (first time, path 0, location 14, mode 4), the free ride mode checked first and after
    /// the ABC1 detour, the time and points challenges, the main state 3 / sub state 6 branch,
    /// all four start point choices, and the boost reset on and off. Not reachable: none.
    #[test]
    fn rider_reset_boundary() {
        run(old_reset, new_reset, 0x0011_d390, 3000, &|c, r, seed| {
            fill_rider(c, r);
            set_world(c);
            set_rider_vtable(c, r);
            put32(c, GAME + GAME_CLOCK, CLOCK);
            let tick = r.next_u32();
            put32(c, CLOCK + CLOCK_TICK, tick);
            let step = if seed % 8 == 7 { 6 } else { LOAD_STEP_DONE };
            put32(c, RIDER + R_LOAD_STEP, step);
            put32(c, RIDER + R_HANDLER, HANDLER);
            put32(c, RIDER + R_METRIX, METRIX);
            put32(c, RIDER + R_ANIM, ANIM);
            let ai = r.next_u32() % 8;
            put32(c, RIDER + R_AI_INDEX, ai);
            let junk = r.next_u32();
            put32(c, ANS_GOOFY, [0, 1, junk][r.next_u32() as usize % 3]);
            put32(c, ANS_FIRST_TIME, [0, 1, 5][r.next_u32() as usize % 3]);
            let loc = location(r);
            put32(c, LOCATION_WORD, loc);
            let mode = [4u32, 4, 5, 6, 0, 1, 2, 3, 7, 8][r.next_u32() as usize % 10];
            let path = [0u32, 0, 1, 0x80][r.next_u32() as usize % 4];
            let high = r.next_u32() & 0xffff_0000;
            put32(c, NEW_RACE + NR_GAME_MODE, mode | path << 8 | high);
            c.g[A0][0] = sx(RIDER);
        });
    }

    // --- Rider_Place. --------------------------------------------------------------------------

    fn old_place(c: &mut Cpu) {
        ssx3_ee::s00::f_0011d660__generated(c);
    }

    fn new_place(c: &mut Cpu) {
        a_rider_place(c);
    }

    /// A float with the given sign and a random magnitude below `range` (or an edge value).
    fn signed(r: &mut Rng, negative: bool, range: f32) -> u32 {
        let mag = rf(r, range) & 0x7fff_ffff;
        if negative {
            mag | 0x8000_0000
        } else {
            mag
        }
    }

    /// A direction component: zero (either sign or a denormal), positive, negative, or any.
    fn component(r: &mut Rng) -> u32 {
        match r.next_u32() % 7 {
            0 => 0,
            1 => 0x8000_0000,
            2 => 0x0000_1234 | (r.next_u32() & 0x8000_0000),
            3 | 4 => signed(r, false, 3.0),
            5 => signed(r, true, 3.0),
            _ => rf(r, 3.0),
        }
    }

    /// `Rider_Place`. By seed: the heading with `x` zero (both signs, a denormal) and `y` zero,
    /// positive or negative (the quarter turns and `y`), and with `x` positive or negative
    /// against `y` of either sign (the half turn added or subtracted); `hold` below zero (no
    /// drop), zero, minus zero, denormal, positive, large and edge values (the drop: the probe
    /// answers a distance of either sign, a random, a nearly vertical (around the tilt
    /// threshold) or the exact up normal, so the tilt is taken and skipped, its angle both
    /// below and above 1); the vector constants (up axis, origin, zero vector) the image's or
    /// random; the goofy flag zero or not (the two yaws); the view index 0, 1, 2, 3 and
    /// negative, with the view table present or absent. Not reachable: none.
    #[test]
    fn rider_place_boundary() {
        run(old_place, new_place, 0x0011_d660, 4000, &|c, r, seed| {
            fill_rider(c, r);
            set_world(c);
            set_rider_vtable(c, r);
            if r.next_u32() % 2 == 0 {
                for a in [AXIS, ORIGIN, ZERO] {
                    let q = vec4(r, 2.0, false);
                    put_quad(c, a, q);
                }
            }
            put32(c, GAME + GAME_NASH, 0x0090_0000 | (r.next_u32() & 0xfff0));
            put32(
                c,
                GAME + GAME_VIEWS,
                if seed % 5 == 4 { 0 } else { VIEW_TABLE },
            );
            for i in 0..2usize {
                put32(c, VIEW_TABLE + 4 + 4 * i as u32, VIEW_OBJ[i]);
                put32(c, VIEW_OBJ[i] + VIEW_OBJECT, VIEW_SUB[i]);
                put32(c, VIEW_SUB[i] + VIEW_VTABLE, VIEW_VT[i]);
                let delta = (r.next_u32() % 0x200) as i16 - 0x100;
                put32(
                    c,
                    VIEW_VT[i] + 0x20,
                    delta as u16 as u32 | (r.next_u32() & 0xffff_0000),
                );
                put32(c, VIEW_VT[i] + 0x24, FN_CAMERA);
            }
            let view = [0u32, 1, 2, 3, u32::MAX, 0x8000_0000][r.next_u32() as usize % 6];
            put32(c, RIDER + R_VIEW_INDEX, view);
            put32(c, RIDER + R_LINE_HINT, HINT_A);
            put32(c, RIDER + R_WALL_HINT, HINT_B);
            put32(c, RIDER + R_ANIM, ANIM);
            put32(c, RIDER + R_MODEL, 0x0091_0000 | (r.next_u32() & 0xfff0));
            put32(c, RIDER + R_OVERLAP, 0x0092_0000 | (r.next_u32() & 0xfff0));
            let ai = r.next_u32() % 8;
            put32(c, RIDER + R_AI_INDEX, ai);
            let goofy = if r.next_u32() % 2 == 0 {
                0
            } else {
                r.next_u32() | 1
            };
            put32(c, RIDER + R_GOOFY, goofy);
            let forward = vec4(r, 5.0, false);
            put_quad(c, RIDER + R_FORWARD, forward);
            let pos = vec4(r, 100.0, false);
            put_quad(c, POS, pos);
            // The direction: x and y by class.
            let (x, y) = (component(r), component(r));
            let z = rf(r, 3.0);
            put_quad(c, DIR, [x, y, z, 0]);
            let hold = match r.next_u32() % 9 {
                0 => 0,
                1 => 0x8000_0000,
                2 => 0x0000_4321,
                3 => signed(r, false, 5.0),
                4 => signed(r, false, 500.0),
                5 => signed(r, true, 5.0),
                6 => r.edge_f32(),
                7 => 0x3f80_0000,
                _ => 0xbf80_0000,
            };
            c.f[12] = hold;
            let anim_id = if r.next_u32() % 4 == 0 {
                0
            } else {
                r.next_u32()
            };
            c.g[A0][0] = sx(RIDER);
            c.g[A1][0] = sx(POS);
            c.g[A2][0] = sx(DIR);
            c.g[A3][0] = sx(anim_id);
        });
    }
}
