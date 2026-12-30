//! `rider` (rider AI and physics), native (cluster n7, list `list-n7-ai-rider-16`):
//! `Player_ApplyRumble` (0x125b18), `Rider_UpdateSphereTree` (0x106828), `Rider_TryAirReverse`
//! (0x114db8), `Rider_GetTrickSkillFactor` (0x120038), `Rider_IsOnGround_Wrapper` (0x122cd0),
//! `Player_UpdateRumble` (0x1278e8), `Rider_ToggleStance` (0x115168), `Rider_GetCharacter`
//! (0x123128), `Rider_GetPlayerCharacterInfo` (0x123168), `Rider_BuildLightSet` (0x1220d8) and
//! `Player_SaveState` (0x128660).
//!
//! The rider's named fields go through the typed `Rider` (`read_rider`/`with_rider`), the
//! player's own fields through `PlayerFields`, the rider's irradiance set (`+0x7c0`) through the
//! typed `Irradiance` (`read_irradiance`/`with_irradiance`), the handler's `cPlayerLights`
//! (`+0xd30`) through `read_player_lights` and the ground motion's `_vb$6cRider` word through
//! `vbase`; the pad and the rider's vtable (`+0x6c0`) stay in guest RAM at their layout (virtual
//! calls read them), through the named offsets below. Every intermediate vector, scalar and
//! the buffers the old bodies kept in their frames are Rust values; the buffers a register-level
//! callee fills or reads (the sine/cosine pair, the hips position, the light colour and
//! direction) are lent guest memory ([`ssx3_game_base::scratch::lend`]) for the calls that take
//! them.
//!
//! Calls into code that is still register-level (the back end, the pad, the animation controller,
//! the irradiance library, the air predictor, this unit's own functions) are `gcall`/`gvcall`s by
//! address; every argument register the old body leaves set for a callee that reads it is passed.
//!
//! Floats: FPU code goes through [`FpuF32`], the VU0 macro code (dot products, normalisation,
//! cross products, the quaternion rotation) through [`VuF32`], in the old operation order. The
//! `.lit4` constants are read through `gp` as the old bodies do.
//!
//! Not reproduced on purpose: cycle charges, the old frames and callee-saved register saves,
//! VU0/FPU register leftovers, event delivery in the old copy loops, stale argument registers
//! for callees that do not read them. `f12` is left as the old bodies leave it at each call
//! (untouched unless they set it). Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::local_pose_entry;
use ssx3_game_base::anim::with_anim;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::lighting::{
    HANDLER_PLAYER_LIGHTS, read_irradiance, read_player_lights, with_irradiance,
};
use ssx3_game_base::race::rider::PLAYER_IRRADIANCE;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_player_fields, with_player_fields};
use ssx3_game_base::race::{
    GameModule, read_air_predictor, read_rider, read_surf_prop, with_rider,
};
use ssx3_game_base::replay::{is_playback, replay_state};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `PadDevice_StopActuators(pad)`.
/// `RiderSphereTree_UpdateFromBones(tree)`.
const SPHERE_TREE_UPDATE: u32 = 0x0032_9ae0;
const PAD_STOP_ACTUATORS: u32 = 0x0032_6cf0;
/// `Rider_IsOnGround(rider)`.
const RIDER_IS_ON_GROUND: u32 = 0x0012_31a8;
/// `RiderBase_SaveState(player, stream)`.
const RIDER_BASE_SAVE_STATE: u32 = 0x0011_1ac0;
/// `BELibrary_GetInstance()`, `BELibrary_GetInterface(lib, id)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `BECharInt_GetAttrib2Factor(iface, aiIndex, statsIndex)` (float in `f0`).
const BE_GET_ATTRIB2_FACTOR: u32 = 0x0014_9690;
/// `BENewPlayerInt_GetRiderCharID(iface, aiIndex)`, `_GetAltCharacter(iface, aiIndex)`,
/// `_GetVibration(iface, padId)`.
const BE_GET_RIDER_CHAR_ID: u32 = 0x0014_7398;
const BE_GET_ALT_CHARACTER: u32 = 0x0014_7410;
const BE_GET_VIBRATION: u32 = 0x0014_74e8;
/// `Rider_BuildWorldMatrix(rider)`, `Rider_ToggleStance(rider)`,
/// `AirPredictor_Prime(predictor, position, ground)` (`f12` = time).
const RIDER_BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
const RIDER_TOGGLE_STANCE: u32 = 0x0011_5168;
const AIR_PREDICTOR_PRIME: u32 = 0x0011_35b8;
/// `AnimController_RotateRoots(ctrl)` (`f12` = angle), `Math_SinCos(&sin, &cos)` (`f12` = angle).
const ANIM_ROTATE_ROOTS: u32 = 0x0031_1b48;
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `Rider_GetHipsPosition(out, rider)`.
const RIDER_GET_HIPS_POSITION: u32 = 0x0011_ff48;
const IRRADIANCE_ADD_CAMERA_RELATIVE_LIGHT: u32 = 0x0038_9cb8;
const IRRADIANCE_ADD_DYNAMIC_LIGHT: u32 = 0x0038_a6a8;
const IRRADIANCE_ADD_DIRECTIONAL: u32 = 0x0038_9520;

// --- Guest data. -------------------------------------------------------------------------------

/// The pad's vtable slots (`{ i16 delta; i16; fn }`, 8 bytes each): `+0x18` the status query,
/// `+0x20` the motor setter `(this, motor)` with `f12` the level.
const PAD_SLOT_STATUS: u32 = 3;
const PAD_SLOT_MOTOR: u32 = 4;
/// The ground motion's `_vb$6cRider` word (handler + 0x18, a `VbPtr`): the player's rider.
const PL_RIDER: u32 = 0x18;
/// The rumble pair (`vibration_bump`, `vibration_rumble`) inside the player's own fields.
const RUMBLE_IN_FIELDS: u32 = 0xc;
/// The rider's vtable (`+0x6c0`), slot 7 (`+0x38`): the AI / view index getter.
const R_VTABLE: u32 = 0x6c0;
const AI_INDEX_SLOT: u32 = 7;

/// The air reverse hands pointers to the rider's position and velocity to the predictor.
const R_POS: u32 = 0x110;
const R_GROUND: u32 = 0x1e0;
/// The world: `*(gp - 0x848)`; its game at `+0x84`; the game's surface table at `+0x44`
/// (`0xb0` bytes per surface, a plane pointer at `+0x44` of an entry).
const GP_WORLD: u32 = 0x848;
const WORLD_GAME: u32 = 0x84;
const SURFACE_SIZE: u32 = 0xb0;
const SURFACE_PLANE: u32 = 0x44;
/// The surface whose landing plane is the rider's own.
const SURFACE_OWN_PLANE: u32 = 0x12;
/// Character: bone table pointer.
const CH_BONES: u32 = 0x24;
/// `.lit4` through `gp`: the velocity-into-ground limit (277.8), the along-plane limit (0.9),
/// the prime time (3333.3); the reverse limit (`-0.0`) and the zero origin in the data.
const LIT_VEL_LIMIT: u32 = 0x7b94;
const LIT_HEIGHT_LIMIT: u32 = 0x7b90;
const LIT_PRIME_TIME: u32 = 0x7b8c;
const REVERSE_LIMIT: u32 = 0x004a_0ea8;
const ORIGIN: u32 = 0x004f_f130;

/// The stance change: flag, animation controller, the two mirrored direction quadwords and the
/// negated floats and the last one.
/// `.lit4`: the half turn pi and the switch-stance root angle; the rotation axis in the data.
const LIT_PI: u32 = 0x7b88;
const LIT_HALF_ANGLE: u32 = 0x7b84;
const ROOT_AXIS: u32 = 0x004f_f160;

/// `cPlayerLights`: the colours (12 bytes each, `+0x10`) and directions (16 bytes each, `+0x50`)
/// of the directional lights, read by address past the five the typed lights hold (an index the
/// game never reaches).
const LIGHT_COLOURS: u32 = 0x10;
const LIGHT_DIRECTIONS: u32 = 0x50;
const MAX_DIRECTIONAL: usize = 5;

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

/// `vsub.xyzw`.
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vadd.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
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

/// `a * rsqrt(dot(a, a))`: `rsqrt` (Q = `vf0.w / sqrt(x)`) then `vmul` by Q on all four lanes.
fn vnormalize(a: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(a, a));
    vscale(a, q)
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`): the cross product `a x b` (xyz).
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// `rider->GetAIIndex()`: slot 7 of the vtable at `+0x6c0` (the base is also passed in `a1`).
fn ai_index(c: &mut Cpu, rider: u32) -> R<u32> {
    let base = rider.wrapping_add(R_VTABLE);
    gvcall(c, base, 0, AI_INDEX_SLOT, &[base])
}

/// `BELibrary_GetInterface(BELibrary_GetInstance(), id)`.
fn be_interface(c: &mut Cpu, id: u32) -> R<u32> {
    let lib = gcall(c, BE_GET_INSTANCE, [0u32; 0])?;
    gcall(c, BE_GET_INTERFACE, [lib, id])
}

// --- Player_ApplyRumble. -----------------------------------------------------------------------

/// `void Player_ApplyRumble(Rumble* r /*a0*/, Pad* pad /*a1*/, long active /*a2*/)` (0x125b18):
/// `r` is two floats (heavy, light level). Inactive: both cleared and the pad's motors stopped.
/// Active: the heavy level decays (`x * k - drop`, floored at zero), the light level decays
/// (`x * k`), and when the pad answers 2 from its slot `+0x18` the two motors are set through slot
/// `+0x20`: motor `m` to `max(max((light - b) * s, (heavy - a) / d), 0)` with (a, b) = (2, 0.5)
/// for motor 0 and (100, 70) for motor 1.
pub fn player_apply_rumble(c: &mut Cpu, r: u32, pad: u32, active: bool) -> R<()> {
    let fields = r.wrapping_sub(RUMBLE_IN_FIELDS);
    if !active {
        with_player_fields(c, fields, |f| {
            f.vibration_bump = 0.0;
            f.vibration_rumble = 0.0;
        });
        gcall(c, PAD_STOP_ACTUATORS, [pad])?;
        return Ok(());
    }
    // The decays.
    let (heavy, light) = read_player_fields(c, fields, |f| {
        (
            FpuF32::from_f32(f.vibration_bump),
            FpuF32::from_f32(f.vibration_rumble),
        )
    });
    let k = lit(c, 0x7860);
    let drop = lit(c, 0x785c);
    let decayed = heavy * k - drop;
    let new_heavy = if FpuF32::ZERO.le(decayed) {
        decayed
    } else {
        FpuF32::ZERO
    };
    let k = lit(c, 0x7858);
    with_player_fields(c, fields, |f| {
        f.vibration_bump = new_heavy.to_f32();
        f.vibration_rumble = (light * k).to_f32();
    });

    // The pad answers 2 when it has rumble motors.
    if gvcall(c, pad, 0, PAD_SLOT_STATUS, &[pad])? != 2 {
        return Ok(());
    }
    // Motor 0 and motor 1: (heavy - a) / d against (light - b) * s, floored at zero.
    for (motor, (a, b, d_off, s_off)) in [
        (0u32, (0x4000_0000u32, 0x3f00_0000u32, 0x7854u32, 0x7850u32)),
        (1, (0x42c8_0000, 0x428c_0000, 0x784c, 0x7848)),
    ] {
        let (heavy, light) = read_player_fields(c, fields, |f| {
            (
                FpuF32::from_f32(f.vibration_bump),
                FpuF32::from_f32(f.vibration_rumble),
            )
        });
        let d = lit(c, d_off);
        let s = lit(c, s_off);
        let from_heavy = (heavy - FpuF32(a)).div(d);
        let level = ((light - FpuF32(b)) * s).max(from_heavy).max(FpuF32::ZERO);
        c.f[12] = level.0;
        gvcall(c, pad, 0, PAD_SLOT_MOTOR, &[motor])?;
    }
    Ok(())
}

fn a_player_apply_rumble(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (r, pad, active) = (arg(c, 0), arg(c, 1), arg64(c, 2) != 0);
    if player_apply_rumble(c, r, pad, active).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_UpdateSphereTree. -------------------------------------------------------------------

/// `void Rider_UpdateSphereTree(Rider* rider)` (0x106828): move the collision spheres onto the
/// bones: `RiderSphereTree_UpdateFromBones(rider->sphereTree)`. The other argument registers go
/// on unchanged, and so does the result.
pub fn rider_update_sphere_tree(c: &mut Cpu, args: [u32; 4]) -> R<u32> {
    let tree = read_rider(c, args[0], |r| r.sphere_tree);
    gcall(c, SPHERE_TREE_UPDATE, [tree, args[1], args[2], args[3]])
}

fn a_rider_update_sphere_tree(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let args = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    if rider_update_sphere_tree(c, args).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_TryAirReverse. ----------------------------------------------------------------------

/// Whether the surface row `surface` of the cache at `table` has a plane (`is_reset_surface`'s word).
fn surface_plane(c: &mut Cpu, table: u32, surface: u32) -> bool {
    match read_surf_prop(c, table, |t| {
        t.surf_data
            .get(surface as usize)
            .map(|d| d.is_reset_surface)
    }) {
        Some(plane) => plane != 0,
        // A row past the table's 19: not part of the struct, read as bytes.
        None => {
            let entry = table.wrapping_add(surface.wrapping_mul(SURFACE_SIZE));
            rd32(c, entry.wrapping_add(SURFACE_PLANE)) != 0
        }
    }
}

/// `bool Rider_TryAirReverse(Rider* rider)` (0x114db8): in the air with a landing predicted
/// (predictor state 1 or 3), check the rider is above the landing plane (`up . A >= 0`), moving
/// into the ground slowly enough (`vel . ground <= 277.8`) and along the plane (`vel . A <= 0.9`),
/// and that the velocity and the plane's second axis, flattened against `A` and normalised,
/// oppose each other (`n1 . n2 <= -0.0`). Then flip: the pivot bone, scaled by the character's
/// scale and taken from the origin (z cleared), doubled, rotated by the orientation quaternion
/// and added to the position; rebuild the world matrix, toggle the stance and re-prime the air
/// predictor. `A` is the rider's up (its own plane: surface 0x12 or a plane pointer in the
/// table) or the predictor's landing point.
pub fn rider_try_air_reverse(c: &mut Cpu, rider: u32) -> R<bool> {
    let pred = read_rider(c, rider, |r| r.air_predictor);
    let state = read_air_predictor(c, pred, |p| p.sim_state as u32);
    if state != 1 && state != 3 {
        return Ok(false);
    }

    // The plane: `a` (the direction the rider must be above) and `b` (its second axis).
    let world = gp_word(c, GP_WORLD);
    let surface = read_air_predictor(c, pred, |p| p.guess_land_surface as u32);
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let (up, ground) = read_rider(c, rider, |r| (lanes(r.rider_root[2]), lanes(r.velocity)));
    let table = c.read_object::<GameModule, _>(game, |g| g.surf_prop_cache);
    let own_plane = if surface == SURFACE_OWN_PLANE {
        true
    } else {
        surface_plane(c, table, surface)
    };
    let (a, b) = if own_plane {
        (up, ground)
    } else {
        read_air_predictor(c, pred, |p| {
            (lanes(p.guess_land_normal), lanes(p.guess_land_velocity))
        })
    };

    // Above the plane ...
    if FpuF32(vdot(up, a).0).lt(FpuF32::ZERO) {
        return Ok(false);
    }
    // ... moving into the ground slowly enough ...
    let vel = read_rider(c, rider, |r| lanes(r.rider_root[1]));
    let limit = lit(c, LIT_VEL_LIMIT);
    if limit.lt(FpuF32(vdot(vel, ground).0)) {
        return Ok(false);
    }
    // ... and along the plane's own direction.
    let limit = lit(c, LIT_HEIGHT_LIMIT);
    let along = vdot(vel, a);
    if limit.lt(FpuF32(along.0)) {
        return Ok(false);
    }

    // The velocity and the second axis without their components along `a`, normalised.
    let n1 = vnormalize(vsub(vel, vscale(a, along)));
    let along_b = vdot(b, a);
    let n2 = vnormalize(vsub(b, vscale(a, along_b)));
    let limit = FpuF32(rd32(c, REVERSE_LIMIT));
    if limit.lt(FpuF32(vdot(n1, n2).0)) {
        return Ok(false);
    }

    // The flip: the pivot bone scaled by the character's scale, relative to the origin (z
    // cleared), doubled and rotated by the orientation.
    let (ch, bone_index) = read_rider(c, rider, |r| (r.anim_model, r.bone_hips as u32));
    let bones = read_model(c, ch, |m| m.local_pos);
    let Some(bone) = local_pose_entry(c, ch, CH_BONES, bone_index) else {
        (c.hooks.fatal)(
            c,
            0x0011_4db8,
            "Rider_TryAirReverse: bone offset array missing or pivot bone past its block",
        );
        return Ok(false);
    };
    let [scale_x, scale_y, scale_z, scale_w] = read_model(c, ch, |m| m.scale).map(FpuF32::from_f32);
    let bw = FpuF32(bone[3]);
    let bx = FpuF32(bone[0]);
    let bw = bw * scale_w;
    let bx = bx * scale_x;
    let by = FpuF32(bone[1]);
    let bz = FpuF32(bone[2]);
    let by = by * scale_y;
    let bz = bz * scale_z;
    let scaled = [VuF32(bx.0), VuF32(by.0), VuF32(bz.0), VuF32(bw.0)];
    let origin = rdq(c, ORIGIN);
    let mut rel = vsub(scaled, origin);
    rel[2] = VuF32::ZERO;
    let two = vscale(rel, VuF32(0x4000_0000));

    // Rotate by the orientation quaternion (VU0 macro sequence): `v + q.w * 2 * (q x v) + 2 *
    // (q x (q x v))`, each step a rounded multiply-add.
    let q = read_rider(c, rider, |r| lanes(r.rotation));
    let v6 = vcross(q, two);
    let v7 = vcross(q, v6);
    let mut rotated = [VuF32::ZERO; 4];
    for k in 0..3 {
        let acc = two[k] * VuF32::ONE;
        let acc = VuF32::madd(acc, v6[k], q[3]);
        let acc = VuF32::madd(acc, v6[k], q[3]);
        let acc = VuF32::madd(acc, v7[k], VuF32::ONE);
        rotated[k] = VuF32::madd(acc, v7[k], VuF32::ONE);
    }
    with_rider(c, rider, |r| {
        r.position = floats(vadd(lanes(r.position), rotated));
    });

    // The registers the old body leaves for its callees: `a1` the bone table, `a2` 0x12, `a3`
    // the low word of the up quadword.
    let extra = [bones, SURFACE_OWN_PLANE, up[0].0];
    gcall(
        c,
        RIDER_BUILD_WORLD_MATRIX,
        [rider, extra[0], extra[1], extra[2]],
    )?;
    gcall(
        c,
        RIDER_TOGGLE_STANCE,
        [rider, extra[0], extra[1], extra[2]],
    )?;
    let pred = read_rider(c, rider, |r| r.air_predictor);
    c.f[12] = lit(c, LIT_PRIME_TIME).0;
    gcall(
        c,
        AIR_PREDICTOR_PRIME,
        [
            pred,
            rider.wrapping_add(R_POS),
            rider.wrapping_add(R_GROUND),
            extra[2],
        ],
    )?;
    Ok(true)
}

fn a_rider_try_air_reverse(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(r) = rider_try_air_reverse(c, arg(c, 0)) {
        set_ret(c, r as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_GetTrickSkillFactor. ----------------------------------------------------------------

/// `float Rider_GetTrickSkillFactor(Rider* rider)` (0x120038): `1 + 0.2999 * attribute`, the
/// attribute from the back end's character interface
/// (`BECharInt_GetAttrib2Factor(iface 3, aiIndex, statsIndex)`).
pub fn rider_get_trick_skill_factor(c: &mut Cpu, rider: u32) -> R<FpuF32> {
    let iface = be_interface(c, 3)?;
    let (ai, stats) = read_rider(c, rider, |r| (r.ai_index as u32, r.stats_index as u32));
    gcall(c, BE_GET_ATTRIB2_FACTOR, [iface, ai, stats])?;
    let attrib = FpuF32(c.f[0]);
    let scale = lit(c, 0x7960);
    Ok(attrib * scale + FpuF32::ONE)
}

fn a_rider_get_trick_skill_factor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(f) = rider_get_trick_skill_factor(c, arg(c, 0)) {
        c.f[0] = f.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_IsOnGround_Wrapper. -----------------------------------------------------------------

/// `bool Rider_IsOnGround_Wrapper(Rider* rider)` (0x122cd0): forwards to `Rider_IsOnGround`
/// with the registers as they came, and answers what it answers.
pub fn rider_is_on_ground_wrapper(c: &mut Cpu, args: [u32; 4]) -> R<u32> {
    gcall(c, RIDER_IS_ON_GROUND, args)
}

fn a_rider_is_on_ground_wrapper(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let args = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    if rider_is_on_ground_wrapper(c, args).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Player_UpdateRumble. ----------------------------------------------------------------------

/// `void Player_UpdateRumble(Player* player)` (0x1278e8): with a pad (`+0xdf4`), ask the back end
/// whether the pad's player has vibration on (`BENewPlayerInt_GetVibration(iface 1, padId)`, the
/// pad id from the rider's slot-7 getter); the flag passed on is 0 without vibration, and with it
/// `!(setting != 0 && setting < 10)` for the setting word behind `world->game->+0x28`. Then
/// `Player_ApplyRumble(&player->rumble, pad, flag)`.
pub fn player_update_rumble(c: &mut Cpu, player: u32) -> R<()> {
    let fields = player.wrapping_add(OWN_FIELDS);
    let pad = read_player_fields(c, fields, |f| f.pad);
    if pad == 0 {
        return Ok(());
    }
    let iface = be_interface(c, 1)?;
    // `rider->input.GetPadId()`: slot 7 of the vtable at rider + 0x6c0, `a1` = the delta.
    let rider = vbase(c, player.wrapping_add(PL_RIDER));
    let base = rider.wrapping_add(R_VTABLE);
    let vt = rd32(c, base);
    let delta = c.lh(vt.wrapping_add(AI_INDEX_SLOT * 8)) as u32;
    let method = rd32(c, vt.wrapping_add(AI_INDEX_SLOT * 8 + 4));
    let pad_id = gcall(c, method, [base.wrapping_add(delta), delta])?;
    let vibration = gcall(c, BE_GET_VIBRATION, [iface, pad_id])? != 0;
    let world = gp_word(c, GP_WORLD);
    let mut flag = 0u32;
    if vibration {
        let game = rd32(c, world.wrapping_add(WORLD_GAME));
        let p = c.read_object::<GameModule, _>(game, |g| g.replay);
        let low = is_playback(replay_state(c, p));
        flag = (!low) as u32;
    }
    let pad = read_player_fields(c, fields, |f| f.pad);
    // `Player_ApplyRumble` is typed: a direct call on the rumble pair in the player's fields.
    player_apply_rumble(c, fields.wrapping_add(RUMBLE_IN_FIELDS), pad, flag != 0)
}

fn a_player_update_rumble(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if player_update_rumble(c, arg(c, 0)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_ToggleStance. -----------------------------------------------------------------------

/// `Math_SinCos(angle)` through its out pointers: `(sin, cos)` bits, `f12` = the angle.
fn sin_cos(c: &mut Cpu, angle: u32) -> R<(u32, u32)> {
    c.f[12] = angle;
    lend(c, 0x10, |c, buf| {
        gcall(c, MATH_SIN_COS, [buf, buf.wrapping_add(4)])?;
        let sin = rd32(c, buf);
        let cos = rd32(c, buf.wrapping_add(4));
        Ok((sin, cos))
    })
}

/// `void Rider_ToggleStance(Rider* rider)` (0x115168): flip the stance flag (`+0x320`), rotate the
/// animation roots by a half turn (`AnimController_RotateRoots(ctrl)`, `f12` = pi), reset the root
/// transform (zero translation, the rotation `{axis * sin, cos}` about the root axis by pi/2 for
/// the switch stance or by -0 otherwise), copy the stance to the controller (`+0x18`), and mirror
/// the rider's direction quadwords (times -1 on VU0) and the lateral floats (sign flipped).
pub fn rider_toggle_stance(c: &mut Cpu, rider: u32) -> R<()> {
    c.f[12] = lit(c, LIT_PI).0;
    let (flag, ctrl) = read_rider(c, rider, |r| (r.is_riding_fakie as u32 ^ 1, r.rider_anim));
    with_rider(c, rider, |r| r.is_riding_fakie = flag as i32);
    gcall(c, ANIM_ROTATE_ROOTS, [ctrl])?;

    // The root transform.
    let (switch, ctrl) = read_rider(c, rider, |r| (r.is_riding_fakie != 0, r.rider_anim));
    let angle = if switch {
        lit(c, LIT_HALF_ANGLE).0
    } else {
        // `clear f12; neg.s f12`: minus zero.
        0x8000_0000
    };
    let origin = rdq(c, ORIGIN);
    with_anim(c, ctrl, |a| a.orientation_offset[0] = floats(origin));
    let (sin, cos) = sin_cos(c, angle)?;
    let sin = FpuF32(sin);
    let ax = rdf(c, ROOT_AXIS);
    let ay = rdf(c, ROOT_AXIS + 4);
    let az = rdf(c, ROOT_AXIS + 8);
    let quat = [
        (sin * ax).to_f32(),
        (sin * ay).to_f32(),
        (sin * az).to_f32(),
        f32::from_bits(cos),
    ];
    with_anim(c, ctrl, |a| a.orientation_offset[1] = quat);

    // The stance copy and the mirrored state.
    let (flag, ctrl) = read_rider(c, rider, |r| (r.is_riding_fakie as u32, r.rider_anim));
    with_anim(c, ctrl, |a| a.is_flipped = flag as i32);
    let minus_one = VuF32(0xbf80_0000);
    with_rider(c, rider, |r| {
        for dir in [&mut r.ground_forward, &mut r.ground_side] {
            *dir = floats(vscale(lanes(*dir), minus_one));
        }
        // The slewed channels' `cur` and `target` of 0 to 3, and of 12.
        for ch in [0, 1, 2, 3, 12] {
            let s = &mut r.slewed[ch];
            s.cur = (-FpuF32::from_f32(s.cur)).to_f32();
            s.target = (-FpuF32::from_f32(s.target)).to_f32();
        }
    });
    Ok(())
}

fn a_rider_toggle_stance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if rider_toggle_stance(c, arg(c, 0)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_GetCharacter / Rider_GetPlayerCharacterInfo. ----------------------------------------

/// `int Rider_GetCharacter(Rider* rider)` (0x123128):
/// `BENewPlayerInt_GetRiderCharID(BELibrary_GetInterface(.., 1), rider->aiIndex)`.
pub fn rider_get_character(c: &mut Cpu, rider: u32) -> R<u32> {
    let iface = be_interface(c, 1)?;
    let ai = read_rider(c, rider, |r| r.ai_index as u32);
    gcall(c, BE_GET_RIDER_CHAR_ID, [iface, ai])
}

/// `int Rider_GetPlayerCharacterInfo(Rider* rider)` (0x123168): the alternate-character byte of
/// the rider's slot, `BENewPlayerInt_GetAltCharacter(iface 1, rider->aiIndex)`.
pub fn rider_get_player_character_info(c: &mut Cpu, rider: u32) -> R<u32> {
    let iface = be_interface(c, 1)?;
    let ai = read_rider(c, rider, |r| r.ai_index as u32);
    gcall(c, BE_GET_ALT_CHARACTER, [iface, ai])
}

fn a_rider_get_character(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if rider_get_character(c, arg(c, 0)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_get_player_character_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if rider_get_player_character_info(c, arg(c, 0)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_BuildLightSet. ----------------------------------------------------------------------

/// The colour and direction of directional light `i` of the `cPlayerLights` at `lights` (typed
/// for the five it holds; past them the words at their addresses, as the old body read them).
fn directional_light(c: &mut Cpu, lights: u32, i: u32) -> ([u32; 3], [u32; 4]) {
    if (i as usize) < MAX_DIRECTIONAL {
        return read_player_lights(c, lights, |l| {
            (
                l.directional_light_colours[i as usize].map(f32::to_bits),
                l.directional_light_directions[i as usize].map(f32::to_bits),
            )
        });
    }
    let colour = lights.wrapping_add(LIGHT_COLOURS.wrapping_add(12u32.wrapping_mul(i)));
    let dir = lights.wrapping_add(LIGHT_DIRECTIONS.wrapping_add(0x10u32.wrapping_mul(i)));
    c.peek_at(&[colour, dir], |c| {
        (
            [0, 4, 8].map(|k| rd32(c, colour.wrapping_add(k))),
            [0, 4, 8, 12].map(|k| rd32(c, dir.wrapping_add(k))),
        )
    })
}

/// `void Rider_BuildLightSet(Rider* rider)` (0x1220d8): rebuild the rider's irradiance set
/// (`PlayerIrradiance`, `+0x7c0`): clear it, copy the view's ambient set
/// (`WorldPainter_GetViewIrradiance(index)`, 0xa0 bytes), add the camera-relative light at the
/// hips (`WorldPainter_GetLighting30`, its float in `f12`), each of the eight dynamic lights (null
/// ones skipped), and, when the rider has a handler, its `cPlayerLights`: the extra ambient light
/// added into the first vector, then one directional light per entry.
///
/// The clear (`Irradiance_Clear`), the copy and the ambient add (`Vec3_AddTo`: `d + s` per lane,
/// FPU adds in the old order) are typed. `Irradiance_AddDirectional` reads its colour and its
/// direction through pointers: both are copied into lent memory from the typed lights.
pub fn rider_build_light_set(c: &mut Cpu, rider: u32) -> R<()> {
    let set_at = rider.wrapping_add(PLAYER_IRRADIANCE);
    with_irradiance(c, set_at, |s| s.vectors = [[0.0; 4]; 10]);
    let index = ai_index(c, rider)?;
    let view = ssx3_game_visualfx::lensfx::call_world_painter_get_view_irradiance(c, index)?;
    // The view's set (typed once the view queries adopt it), copied quadword by quadword.
    let set = read_irradiance(c, view & !15, |s| s.qwords());
    with_irradiance(c, set_at, |s| s.set_qwords(&set));

    // The hips quadword, filled by the callee and handed to the two light adds.
    lend(c, 0x10, |c, hips| {
        gcall(c, RIDER_GET_HIPS_POSITION, [hips, rider])?;
        let index = ai_index(c, rider)?;
        ssx3_game_visualfx::angerfx_2::call_get_lighting30(c, index)?;
        c.f[12] = c.f[0];
        gcall(c, IRRADIANCE_ADD_CAMERA_RELATIVE_LIGHT, [set_at, hips])?;
        for i in 0..8u32 {
            let light = read_rider(c, rider, |r| r.active_lights[i as usize]);
            if light != 0 {
                gcall(c, IRRADIANCE_ADD_DYNAMIC_LIGHT, [set_at, hips, light])?;
            }
        }
        Ok(())
    })?;

    // The handler's player lights.
    let handler = read_rider(c, rider, |r| r.rider_handler);
    if handler == 0 {
        return Ok(());
    }
    let lights = handler.wrapping_add(HANDLER_PLAYER_LIGHTS);
    let ambient = read_player_lights(c, lights, |l| l.extra_ambient_light);
    with_irradiance(c, set_at, |s| {
        for (d, a) in s.vectors[0].iter_mut().zip(ambient) {
            *d = (FpuF32::from_f32(*d) + FpuF32::from_f32(a)).to_f32();
        }
    });
    let count = |c: &mut Cpu| read_player_lights(c, lights, |l| l.num_directional_lights);
    if count(c) > 0 {
        let mut i = 0u32;
        loop {
            let (colour, dir) = directional_light(c, lights, i);
            // The colour (`+0`) and the direction (`+0x10`) handed to `Irradiance_AddDirectional`.
            lend(c, 0x20, |c, buf| {
                let (colour_at, dir_at) = (buf, buf.wrapping_add(0x10));
                for (k, w) in (0u32..).zip(colour) {
                    wr32(c, colour_at.wrapping_add(4 * k), w);
                }
                for (k, w) in (0u32..).zip(dir) {
                    wr32(c, dir_at.wrapping_add(4 * k), w);
                }
                gcall(c, IRRADIANCE_ADD_DIRECTIONAL, [set_at, dir_at, colour_at])
            })?;
            i += 1;
            if (i as i32) >= count(c) {
                break;
            }
        }
    }
    Ok(())
}

fn a_rider_build_light_set(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if rider_build_light_set(c, arg(c, 0)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Player_SaveState. -------------------------------------------------------------------------

/// `void Player_SaveState(Player* player, Stream* stream)` (0x128660): the rider base's save,
/// with the registers as they came.
pub fn player_save_state(c: &mut Cpu, args: [u32; 4]) -> R<()> {
    gcall(c, RIDER_BASE_SAVE_STATE, args)?;
    Ok(())
}

fn a_player_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let args = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3)];
    if player_save_state(c, args).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_GetCharacter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_get_character(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00123128;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_get_character)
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
        if rider_get_character(c, x0).is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_GetTrickSkillFactor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_get_trick_skill_factor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00120038;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_get_trick_skill_factor)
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
        if let Ok(f) = rider_get_trick_skill_factor(c, x0) {
            c.f[0] = f.0;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_GetPlayerCharacterInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_get_player_character_info(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00123168;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_get_player_character_info)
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
        if rider_get_player_character_info(c, x0).is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_ToggleStance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_toggle_stance(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00115168;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_toggle_stance)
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
        if rider_toggle_stance(c, x0).is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_UpdateSphereTree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_sphere_tree(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00106828;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_sphere_tree)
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
        if rider_update_sphere_tree(c, [x0, 0, 0, 0]).is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0012_5b18, a_player_apply_rumble, "Player_ApplyRumble"),
    (
        0x0010_6828,
        a_rider_update_sphere_tree,
        "Rider_UpdateSphereTree",
    ),
    (0x0011_4db8, a_rider_try_air_reverse, "Rider_TryAirReverse"),
    (
        0x0012_0038,
        a_rider_get_trick_skill_factor,
        "Rider_GetTrickSkillFactor",
    ),
    (
        0x0012_2cd0,
        a_rider_is_on_ground_wrapper,
        "Rider_IsOnGround_Wrapper",
    ),
    (0x0012_78e8, a_player_update_rumble, "Player_UpdateRumble"),
    (0x0011_5168, a_rider_toggle_stance, "Rider_ToggleStance"),
    (0x0012_3128, a_rider_get_character, "Rider_GetCharacter"),
    (
        0x0012_3168,
        a_rider_get_player_character_info,
        "Rider_GetPlayerCharacterInfo",
    ),
    (0x0012_20d8, a_rider_build_light_set, "Rider_BuildLightSet"),
    (0x0012_8660, a_player_save_state, "Player_SaveState"),
];

#[cfg(test)]
mod tests {
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::difftest::Portable as _;
    // Predictor: surface index, landing normal and point, state (1 or 3: a landing ahead).
    const PRED_SURFACE: u32 = 0x90;
    const PRED_NORMAL: u32 = 0x10;
    const PRED_POINT: u32 = 0x20;
    const PRED_STATE: u32 = 0xac;
    use super::*;
    const CH_SCALE_X: u32 = 0x140;
    const CH_SCALE_Y: u32 = 0x144;
    const CH_SCALE_Z: u32 = 0x148;
    const CH_SCALE_W: u32 = 0x14c;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP, adopt_stale, elf_image};
    use ssx3_game_base::lighting::{Irradiance, PlayerLights};
    use ssx3_game_base::replay::adopt_replay;
    use ssx3_game_base::vbase::VbPtr;

    // Rider offsets the typed body reads through the named fields.
    /// The rider's AI index (`+0x86c`) and stats index (`+0xb34`).
    const R_AI_INDEX: u32 = 0x86c;
    const R_STATS_INDEX: u32 = 0xb34;
    /// The rider's collision sphere tree.
    const R_SPHERE_TREE: u32 = 0xaa0;
    const R_ROT: u32 = 0x120;
    const R_VEL: u32 = 0x170;
    const R_UP: u32 = 0x180;
    const R_CHARACTER: u32 = 0x780;
    const R_PIVOT_BONE: u32 = 0x89c;
    const R_PREDICTOR: u32 = 0x788;
    const R_STANCE_FLAG: u32 = 0x320;
    const R_STANCE_ANIM: u32 = 0x784;
    const R_DIR_A: u32 = 0x3a0;
    const R_DIR_B: u32 = 0x3b0;
    const NEGATED: [u32; 9] = [
        0x1f0, 0x1f8, 0x214, 0x21c, 0x208, 0x210, 0x1fc, 0x204, 0x280,
    ];
    const NEGATED_LAST: u32 = 0x288;
    const R_HANDLER: u32 = 0x77c;
    const R_DYNAMIC_LIGHTS: u32 = 0x794;
    /// The handler's `cPlayerLights`: the extra ambient light and the directional count.
    const LIGHTS_COUNT: u32 = 0xc;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6450;
    const MAGIC: u32 = 0x5e07_0045;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    /// The call counter, the script of random words the scripted callees answer from, the
    /// answers (pad status, vibration), the result word.
    const COUNTER: u32 = DATA + 0x10f00;
    const ANS_STATUS: u32 = DATA + 0x10f10;
    const ANS_VIBRATION: u32 = DATA + 0x10f14;
    const RESULT: u32 = DATA + 0x10f20;
    const SCRIPT: u32 = DATA + 0x10f40;
    /// What the fakes record what they were handed to.
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;

    const RIDER: u32 = DATA + 0x12000;
    const PLAYER: u32 = DATA + 0x14000;
    const PAD: u32 = DATA + 0x16000;
    const PAD_VT: u32 = DATA + 0x17000;
    const RIDER_VT: u32 = DATA + 0x17400;
    const CHAR: u32 = DATA + 0x18000;
    const BONES: u32 = DATA + 0x18400;
    const PRED: u32 = DATA + 0x19000;
    const WORLD: u32 = DATA + 0x1a000;
    const GAME: u32 = DATA + 0x1a100;
    const TABLE: u32 = DATA + 0x1b000;
    const SETTING_PTR: u32 = DATA + 0x1f000;
    const CTRL: u32 = DATA + 0x1c000;
    const HANDLER: u32 = DATA + 0x1d000;
    const VIEW: u32 = DATA + 0x1e000;
    const DYN: u32 = DATA + 0x1e400;
    const TREE: u32 = DATA + 0x1e800;
    const RUMBLE: u32 = DATA + 0x1ec0c;

    /// Callee stand-ins for the virtual methods: the pad status and motor setter, the rider's
    /// slot-7 getter (all hooked below with these addresses).
    const FN_STATUS: u32 = 0x0011_fe98;
    const FN_MOTOR: u32 = 0x0011_fee8;
    const FN_INDEX: u32 = 0x0010_e028;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// A stack pointer (the two sides lay their buffers out differently) as one marker.
    fn np(v: u32) -> u32 {
        if (SP.wrapping_sub(0x4000)..SP).contains(&v) {
            0x5757_0000
        } else {
            v
        }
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

    /// A normal float from a word.
    fn normal(w: u32) -> u32 {
        0x3f00_0000 | (w & 0x8000_0000) | (w & 0x007f_ffff)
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

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_stop_actuators s10 OVERRIDE_00326CF0 f_00326cf0__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[1, np(a0)]);
            0
        }
        // The pad's status method (this = pad + delta).
        fake_status s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[2, np(a0)]);
            c.bus.read32(ANS_STATUS)
        }
        // The pad's motor method (this, motor; f12 = level).
        fake_motor s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[3, np(a0), a1, f12]);
            0
        }
        // The rider's slot-7 getter (this = base + delta; it reads no other argument).
        fake_index s00 OVERRIDE_0010E028 f_0010e028__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[4, np(a0)]);
            scripted(c) & 0xff
        }
        fake_sphere s10 OVERRIDE_00329AE0 f_00329ae0__generated |c| {
            let a = [reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3)];
            rec_words(c, &[5, a[0], a[1], a[2], a[3]]);
            scripted(c)
        }
        fake_on_ground s00 OVERRIDE_001231A8 f_001231a8__generated |c| {
            let a = [reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3)];
            rec_words(c, &[6, a[0], a[1], a[2], a[3]]);
            scripted(c)
        }
        fake_save_state s00 OVERRIDE_00111AC0 f_00111ac0__generated |c| {
            let a = [reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3)];
            rec_words(c, &[7, a[0], a[1], a[2], a[3]]);
            0
        }
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            rec_words(c, &[8]);
            0x0081_0000 | (scripted(c) & 0xfff0)
        }
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[9, a0, a1]);
            0x0082_0000 | (scripted(c) & 0xfff0)
        }
        // The attribute depends on the character ids the caller passed.
        fake_attrib s01 OVERRIDE_00149690 f_00149690__generated |c| {
            let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
            rec_words(c, &[10, a0, a1, a2]);
            let w = a1.wrapping_mul(0x9e37_79b1) ^ a2.rotate_left(11) ^ scripted(c);
            c.f[0] = normal(w);
            0
        }
        fake_char_id s01 OVERRIDE_00147398 f_00147398__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[11, a0, a1]);
            scripted(c)
        }
        fake_alt_char s01 OVERRIDE_00147410 f_00147410__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[12, a0, a1]);
            scripted(c)
        }
        fake_vibration s01 OVERRIDE_001474E8 f_001474e8__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[13, a0, a1]);
            c.bus.read32(ANS_VIBRATION)
        }
        fake_build_matrix s00 OVERRIDE_0011E098 f_0011e098__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[14, a0]);
            0
        }
        fake_toggle s00 OVERRIDE_00115168 f_00115168__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[15, a0]);
            0
        }
        fake_prime s00 OVERRIDE_001135B8 f_001135b8__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[16, a0, a1, a2, f12]);
            0
        }
        fake_rotate_roots s10 OVERRIDE_00311B48 f_00311b48__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[17, a0, f12]);
            0
        }
        // The sine and cosine of the angle, written through the pointers like the real one.
        fake_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[18, f12]);
            let x = f32::from_bits(f12);
            c.bus.write32(a0, x.psin().to_bits());
            c.bus.write32(a1, x.pcos().to_bits());
            0
        }
        fake_view_irr s09 OVERRIDE_002EDFB8 f_002edfb8__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[21, a0]);
            VIEW
        }
        // Writes the hips quadword through the pointer, like the real one.
        fake_hips s00 OVERRIDE_0011FF48 f_0011ff48__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[22, np(a0), a1]);
            for k in 0..4 {
                let w = scripted(c);
                c.bus.write32(a0 + 4 * k, w);
            }
            0
        }
        fake_lighting30 s09 OVERRIDE_002EEFA8 f_002eefa8__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[23, a0]);
            c.f[0] = normal(a0.wrapping_mul(0x9e37_79b1) ^ scripted(c));
            0
        }
        fake_camera_light s12 OVERRIDE_00389CB8 f_00389cb8__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            let q: Vec<u32> = (0..4).map(|k| c.bus.read32(a1 + 4 * k)).collect();
            rec_words(c, &[24, a0, np(a1), f12, q[0], q[1], q[2], q[3]]);
            0
        }
        fake_dynamic_light s12 OVERRIDE_0038A6A8 f_0038a6a8__generated |c| {
            let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
            let q: Vec<u32> = (0..4).map(|k| c.bus.read32(a1 + 4 * k)).collect();
            rec_words(c, &[25, a0, np(a1), a2, q[0], q[1], q[2], q[3]]);
            0
        }
        // The direction and the colour it reads through its pointers (the old body hands it a
        // pointer into the handler's lights, the typed one a copy in its frame).
        fake_directional s12 OVERRIDE_00389520 f_00389520__generated |c| {
            let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
            let d: Vec<u32> = (0..3).map(|k| c.bus.read32(a1 + 4 * k)).collect();
            let q: Vec<u32> = (0..3).map(|k| c.bus.read32(a2 + 4 * k)).collect();
            rec_words(c, &[27, a0, d[0], d[1], d[2], np(a2), q[0], q[1], q[2]]);
            0
        }
    }

    /// A scrambled machine at `entry`, the image loaded (the `.lit4` pool), the fakes armed with a
    /// script of random words, the stack window zeroed (the old body reads stack words it never
    /// wrote), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_mapped(typed, entry, seeds, fakes::kernel_map, fix);
    }

    /// [`run`] with the old body's calls through `map`.
    fn run_mapped(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0045_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                elf_image(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                put32(c, REC_NEXT, 0);
                put32(c, RESULT, 0);
                for i in 0..16 {
                    let w = r.next_u32();
                    put32(c, SCRIPT + 4 * i, w);
                }
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// The calls the typed bodies make natively: `Irradiance_Clear` and `Vec3_AddTo` (the typed
    /// clear and ambient add of the light set) and `Player_ApplyRumble` (a direct call) are not
    /// compared, the old side runs the real ports; `Irradiance_AddDirectional`'s direction pointer
    /// (the old body's points into the handler's lights, the typed one's at a copy in its frame)
    /// is compared by the words the fake records.
    fn native_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0038_9260 | 0x0038_9558 | 0x0012_5b18 => fakes::Map::Drop(0),
            0x0038_9520 => fakes::Map::As([r[0], r[1], 0x5757_0000, r[3], r[4], r[5], r[6]]),
            _ => fakes::kernel_map(c, r),
        }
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

    /// The old and the typed bodies of the value-returning functions store `v0` (or `f0`) into
    /// RAM so the oracle compares the result.
    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        put32(c, RESULT, v);
    }

    fn store_f0(c: &mut Cpu) {
        let v = c.f[0];
        put32(c, RESULT, v);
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

    // --- Player_ApplyRumble. -------------------------------------------------------------------

    fn new_apply_rumble(c: &mut Cpu) {
        a_player_apply_rumble(c);
    }

    /// A level around the thresholds of the two motors (and the decay's floor).
    fn level(r: &mut Rng) -> u32 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1.0f32.to_bits(),
            2 => rf(r, 1.0),
            3 => r.f32(5.0),
            4 => r.f32(150.0),
            5 => r.f32(1.0) | 0x8000_0000,
            6 => r.edge_f32(),
            _ => r.f32(80.0),
        }
    }

    /// `Player_ApplyRumble`. By seed: inactive (`a2` zero; 1 in 4) or active (1, or only the upper
    /// word set); both levels around zero, the thresholds and edge values (the heavy decay's floor
    /// both ways, every `max` both ways); the pad answering 2 or not from its status slot; both
    /// vtable deltas signed. Not reachable: none.
    #[test]
    fn player_apply_rumble_boundary() {
        run(new_apply_rumble, 0x0012_5b18, 1200, &|c, r, seed| {
            let (h, l) = (level(r), level(r));
            put32(c, RUMBLE, h);
            put32(c, RUMBLE + 4, l);
            put32(c, PAD, PAD_VT);
            let d1 = (r.next_u32() % 0x200) as i16 - 0x100;
            let d2 = (r.next_u32() % 0x200) as i16 - 0x100;
            put32(
                c,
                PAD_VT + 0x18,
                d1 as u16 as u32 | (r.next_u32() & 0xffff_0000),
            );
            put32(c, PAD_VT + 0x1c, FN_STATUS);
            put32(
                c,
                PAD_VT + 0x20,
                d2 as u16 as u32 | (r.next_u32() & 0xffff_0000),
            );
            put32(c, PAD_VT + 0x24, FN_MOTOR);
            put32(
                c,
                ANS_STATUS,
                if seed % 4 == 3 { r.next_u32() % 4 } else { 2 },
            );
            c.g[A0][0] = sx(RUMBLE);
            c.g[A1][0] = sx(PAD);
            c.g[A2][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 1 << 32,
                _ => r.next_u32() as u64 | 1,
            };
        });
    }

    // --- Rider_UpdateSphereTree / Rider_IsOnGround_Wrapper / Player_SaveState. -----------------

    fn new_sphere(c: &mut Cpu) {
        a_rider_update_sphere_tree(c);
        store_v0(c);
    }

    /// `Rider_UpdateSphereTree`: the tree pointer is loaded from the rider; the other registers
    /// reach the callee (recorded). Branches: none (straight line).
    #[test]
    fn rider_update_sphere_tree_boundary() {
        run(new_sphere, 0x0010_6828, 200, &|c, r, _| {
            put32(c, RIDER + R_SPHERE_TREE, TREE + 16 * (r.next_u32() % 8));
            c.g[A0][0] = sx(RIDER);
            for reg in [A1, A2, A3] {
                c.g[reg][0] = sx(r.next_u32());
            }
        });
    }

    fn new_on_ground(c: &mut Cpu) {
        a_rider_is_on_ground_wrapper(c);
        store_v0(c);
    }

    /// `Rider_IsOnGround_Wrapper`: all four argument registers reach the callee and its answer
    /// comes back. Branches: none (straight line).
    #[test]
    fn rider_is_on_ground_wrapper_boundary() {
        run(new_on_ground, 0x0012_2cd0, 200, &|c, r, _| {
            for reg in [A0, A1, A2, A3] {
                c.g[reg][0] = sx(r.next_u32());
            }
        });
    }

    fn new_save_state(c: &mut Cpu) {
        a_player_save_state(c);
    }

    /// `Player_SaveState`: the registers reach the callee unchanged. Branches: none.
    #[test]
    fn player_save_state_boundary() {
        run(new_save_state, 0x0012_8660, 200, &|c, r, _| {
            for reg in [A0, A1, A2, A3] {
                c.g[reg][0] = sx(r.next_u32());
            }
        });
    }

    // --- Rider_GetTrickSkillFactor. ------------------------------------------------------------

    fn new_trick(c: &mut Cpu) {
        a_rider_get_trick_skill_factor(c);
        store_f0(c);
    }

    /// `Rider_GetTrickSkillFactor`: random indices (the attribute answer depends on them) and
    /// attribute floats of both signs, so the multiply and the add see many values; the scale is
    /// the image's `.lit4`. Branches: none (straight line).
    #[test]
    fn rider_get_trick_skill_factor_boundary() {
        run(new_trick, 0x0012_0038, 500, &|c, r, _| {
            put32(c, RIDER + R_AI_INDEX, r.next_u32() % 8);
            put32(c, RIDER + R_STATS_INDEX, r.next_u32() % 40);
            c.g[A0][0] = sx(RIDER);
        });
    }

    // --- Rider_GetCharacter / Rider_GetPlayerCharacterInfo. ------------------------------------

    fn new_get_character(c: &mut Cpu) {
        a_rider_get_character(c);
        store_v0(c);
    }

    /// `Rider_GetCharacter`: random AI index; the interface and instance answers are scripted.
    /// Branches: none (straight line).
    #[test]
    fn rider_get_character_boundary() {
        run(new_get_character, 0x0012_3128, 300, &|c, r, _| {
            put32(c, RIDER + R_AI_INDEX, r.next_u32());
            c.g[A0][0] = sx(RIDER);
        });
    }

    fn new_get_info(c: &mut Cpu) {
        a_rider_get_player_character_info(c);
        store_v0(c);
    }

    /// `Rider_GetPlayerCharacterInfo`: as `Rider_GetCharacter`, another callee. Branches: none.
    #[test]
    fn rider_get_player_character_info_boundary() {
        run(new_get_info, 0x0012_3168, 300, &|c, r, _| {
            put32(c, RIDER + R_AI_INDEX, r.next_u32());
            c.g[A0][0] = sx(RIDER);
        });
    }

    // --- Player_UpdateRumble. ------------------------------------------------------------------

    fn new_update_rumble(c: &mut Cpu) {
        a_player_update_rumble(c);
    }

    /// `Player_UpdateRumble`. By seed: no pad (1 in 5: nothing happens); the vibration answer 0 or
    /// not; the setting word 0, below 10, 10, above and negative (every outcome of the flag); the
    /// rider's slot-7 delta signed; the real `Player_ApplyRumble` on both sides (levels around its
    /// thresholds, the pad answering 2 or not); the vbptr word typed in half the seeds. Not
    /// reachable: none.
    #[test]
    fn player_update_rumble_boundary() {
        run_mapped(
            new_update_rumble,
            0x0012_78e8,
            800,
            native_map,
            &|c, r, seed| {
                set_world(c);
                put32(c, GAME + 0x28, SETTING_PTR);
                let setting = match r.next_u32() % 6 {
                    0 => 0,
                    1 => r.next_u32() % 10,
                    2 => 10,
                    3 => 10 + r.next_u32() % 100,
                    4 => (-(r.next_u32() as i32 % 50)) as u32,
                    _ => 9,
                };
                put32(c, SETTING_PTR, setting);
                put32(c, ANS_VIBRATION, (seed % 3 != 0) as u32);
                put32(c, PLAYER + 0xdf4, if seed % 5 == 4 { 0 } else { PAD });
                put32(c, PLAYER + PL_RIDER, RIDER);
                put32(c, RIDER + R_VTABLE, RIDER_VT);
                let d = (r.next_u32() % 0x100) as i16 - 0x80;
                put32(
                    c,
                    RIDER_VT + AI_INDEX_SLOT * 8,
                    d as u16 as u32 | (r.next_u32() & 0xffff_0000),
                );
                put32(c, RIDER_VT + AI_INDEX_SLOT * 8 + 4, FN_INDEX);
                // The pad and the rumble pair the real `Player_ApplyRumble` works on.
                let (h, l) = (level(r), level(r));
                put32(c, PLAYER + OWN_FIELDS + RUMBLE_IN_FIELDS, h);
                put32(c, PLAYER + OWN_FIELDS + RUMBLE_IN_FIELDS + 4, l);
                put32(c, PAD, PAD_VT);
                for (slot, f) in [(0x18, FN_STATUS), (0x20, FN_MOTOR)] {
                    let d = (r.next_u32() % 0x200) as i16 - 0x100;
                    put32(
                        c,
                        PAD_VT + slot,
                        d as u16 as u32 | (r.next_u32() & 0xffff_0000),
                    );
                    put32(c, PAD_VT + slot + 4, f);
                }
                put32(
                    c,
                    ANS_STATUS,
                    if seed % 4 == 3 { r.next_u32() % 4 } else { 2 },
                );
                c.g[A0][0] = sx(PLAYER);
                if seed % 2 == 1 {
                    adopt_replay(c, SETTING_PTR);
                }
                if (seed / 2) % 2 == 1 {
                    adopt_stale::<VbPtr>(c, PLAYER + PL_RIDER);
                }
            },
        );
    }

    // --- Rider_ToggleStance. -------------------------------------------------------------------

    fn new_toggle(c: &mut Cpu) {
        a_rider_toggle_stance(c);
    }

    /// `Rider_ToggleStance`. By seed: the flag 0, 1 or a random word (after the xor: switch stance
    /// or not, both branches); random axis, origin, direction quadwords and the negated floats
    /// (edge values among them: the VU multiply by -1 against the plain sign flip); the sine and
    /// cosine come from the host through the pointers. Not reachable: none.
    #[test]
    fn rider_toggle_stance_boundary() {
        run(new_toggle, 0x0011_5168, 800, &|c, r, seed| {
            fill_rider(c, r);
            for off in (0..0x100).step_by(4) {
                let w = r.next_u32();
                put32(c, CTRL + off, w);
            }
            let flag = match seed % 3 {
                0 => 0,
                1 => 1,
                _ => r.next_u32(),
            };
            put32(c, RIDER + R_STANCE_FLAG, flag);
            put32(c, RIDER + R_STANCE_ANIM, CTRL);
            for off in [R_DIR_A, R_DIR_B] {
                let q = vec4(r, 4.0, false);
                put_quad(c, RIDER + off, q);
            }
            for off in NEGATED.into_iter().chain([NEGATED_LAST]) {
                let w = rf(r, 3.0);
                put32(c, RIDER + off, w);
            }
            let origin = vec4(r, 1.0, false);
            put_quad(c, ORIGIN, origin);
            for k in 0..3 {
                let w = rf(r, 1.0);
                put32(c, ROOT_AXIS + 4 * k, w);
            }
            c.g[A0][0] = sx(RIDER);
        });
    }

    // --- Rider_BuildLightSet. ------------------------------------------------------------------

    fn old_lights(c: &mut Cpu) {
        ssx3_game_base::difftest::fakes::deleted_body(c);
    }

    fn new_lights(c: &mut Cpu) {
        a_rider_build_light_set(c);
    }

    /// `Rider_BuildLightSet`. By seed: the dynamic lights each null or not; no handler (1 in 4) or
    /// a handler with a directional block of -1..4 entries (the count test and the loop both
    /// ways, one or several rounds); random view irradiance and light data (finite where the
    /// ambient light is added). The slot-7 getter, the hips quadword (written through the
    /// buffer), the lighting float (in `f12`) and each light call are recorded with the buffer
    /// contents they were given; the old side runs the real `Irradiance_Clear` and `Vec3_AddTo`.
    /// In half the seeds the rider's irradiance set and the handler's lights are typed. Not
    /// reachable: none (a count above five reads past the typed lights, as the old body).
    #[test]
    fn rider_build_light_set_boundary() {
        let (_, typed) = (old_lights as fn(&mut Cpu), new_lights as fn(&mut Cpu));
        run_mapped(typed, 0x0012_20d8, 1000, native_map, &|c, r, seed| {
            fill_rider(c, r);
            for off in (0..0xa0).step_by(4) {
                let w = r.next_u32();
                put32(c, VIEW + off, w);
            }
            put32(c, RIDER + R_VTABLE, RIDER_VT);
            let d = (r.next_u32() % 0x100) as i16 - 0x80;
            put32(
                c,
                RIDER_VT + AI_INDEX_SLOT * 8,
                d as u16 as u32 | (r.next_u32() & 0xffff_0000),
            );
            put32(c, RIDER_VT + AI_INDEX_SLOT * 8 + 4, FN_INDEX);
            for i in 0..8 {
                let l = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    DYN + 0x20 * i
                };
                put32(c, RIDER + R_DYNAMIC_LIGHTS + 4 * i, l);
            }
            put32(
                c,
                RIDER + R_HANDLER,
                if seed % 4 == 3 { 0 } else { HANDLER },
            );
            for off in (0..0x1000).step_by(4) {
                let w = r.next_u32();
                put32(c, HANDLER + off, w);
            }
            let count = (r.next_u32() % 6) as i32 - 1;
            let lights = HANDLER + HANDLER_PLAYER_LIGHTS;
            put32(c, lights + LIGHTS_COUNT, count as u32);
            // The sum of the first view vector and the extra ambient light: finite values.
            for k in 0..3 {
                let (v, a) = (r.f32(4.0), r.f32(4.0));
                put32(c, VIEW + 4 * k, v);
                put32(c, lights + 4 * k, a);
            }
            c.g[A0][0] = sx(RIDER);
            if (seed / 4) % 2 == 1 {
                adopt_stale::<Irradiance>(c, RIDER + PLAYER_IRRADIANCE);
                adopt_stale::<PlayerLights>(c, lights);
            }
        });
    }

    // --- Rider_TryAirReverse. ------------------------------------------------------------------

    fn new_reverse(c: &mut Cpu) {
        a_rider_try_air_reverse(c);
        store_v0(c);
    }

    /// `Rider_TryAirReverse`. By seed: the predictor state 1, 3 or another (early exit); the
    /// surface 0x12 (the rider's own plane), another with a null plane pointer in the table (the
    /// predictor's landing plane) or a non-null one (own plane); the up, ground, velocity,
    /// landing point and normal mostly small random vectors (so `up . A`, `vel . ground`,
    /// `vel . A` and `n1 . n2` each fall on either side of their limit: every early exit and the
    /// full flip), with a large velocity (the `277.8` limit) and edge floats now and then; random
    /// bone table, scales, orientation and axis data; the pivot bone index 0..3. The three callees
    /// are recorded with their arguments. Not reachable: none by construction (the flip is reached
    /// by roughly one seed in six).
    #[test]
    fn rider_try_air_reverse_boundary() {
        run(new_reverse, 0x0011_4db8, 3000, &|c, r, seed| {
            fill_rider(c, r);
            set_world(c);
            put32(c, GAME + 0x44, TABLE);
            for off in (0..0x1000).step_by(4) {
                let w = r.next_u32();
                put32(c, TABLE + off, w);
            }
            let surface = match seed % 4 {
                0 => SURFACE_OWN_PLANE,
                _ => r.next_u32() % 8,
            };
            let entry = TABLE + surface * SURFACE_SIZE;
            put32(
                c,
                entry + SURFACE_PLANE,
                if r.next_u32() % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                },
            );
            for off in (0..0x100).step_by(4) {
                let w = r.next_u32();
                put32(c, PRED + off, w);
            }
            let state = match r.next_u32() % 8 {
                0 => r.next_u32() % 6,
                1..=3 => 1,
                _ => 3,
            };
            put32(c, PRED + PRED_STATE, state);
            put32(c, PRED + PRED_SURFACE, surface);
            put32(c, RIDER + R_PREDICTOR, PRED);
            let w_zero = seed % 5 != 0;
            let up = vec4(r, 1.0, w_zero);
            put_quad(c, RIDER + R_UP, up);
            let range = if seed % 9 == 0 { 800.0 } else { 3.0 };
            let vel = vec4(r, range, w_zero);
            put_quad(c, RIDER + R_VEL, vel);
            let ground = vec4(r, 1.0, w_zero);
            put_quad(c, RIDER + R_GROUND, ground);
            let point = vec4(r, 1.0, w_zero);
            put_quad(c, PRED + PRED_POINT, point);
            let normal = vec4(r, 1.0, w_zero);
            put_quad(c, PRED + PRED_NORMAL, normal);
            let pos = vec4(r, 100.0, false);
            put_quad(c, RIDER + R_POS, pos);
            let rot = vec4(r, 1.0, false);
            put_quad(c, RIDER + R_ROT, rot);
            put32(c, RIDER + R_CHARACTER, CHAR);
            put32(c, RIDER + R_PIVOT_BONE, r.next_u32() % 4);
            put32(c, CHAR + CH_BONES, BONES);
            c.note_block(BONES, 16 * 4);
            for off in [CH_SCALE_X, CH_SCALE_Y, CH_SCALE_Z, CH_SCALE_W] {
                let w = rf(r, 2.0);
                put32(c, CHAR + off, w);
            }
            for k in 0..4 {
                let q = vec4(r, 3.0, false);
                put_quad(c, BONES + 16 * k, q);
            }
            let origin = vec4(r, 1.0, false);
            put_quad(c, ORIGIN, origin);
            c.g[A0][0] = sx(RIDER);
        });
    }
}
