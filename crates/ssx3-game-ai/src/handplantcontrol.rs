//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-1`): the air state's `PostUpdate` (board contact, landing
//! animation choice, wall and camera updates), the handplant state's `LoadState` forwarder and
//! the air state's empty `Exit`.
//!
//! The rider's fields go through the typed `race::Rider` (`read_rider` / `with_rider`); the other
//! guest state stays in guest RAM at its address and layout, through the named offsets below. Calls into
//! code that is still register-level (the rider state accessors, the animation controller, the
//! collision queries, `RiderAirState_CastBoardRay`/`CollideWalls`/`PlayLandAnim*` ...) are
//! `gcall`s by address, so the call logs match the old body's. The rider is the state's
//! `_vb$6cRider` word (`state + 4`, a typed [`VbPtr`](ssx3_game_base::vbase::VbPtr) read with
//! `vbase`), re-read wherever the old body reloaded it.
//!
//! Floats: FPU arithmetic and compares go through [`FpuF32`] (the old operation order, the PS2
//! compare order), the VU0 macro code (vector subtract/add/scale, the four-lane dot, the length,
//! `vrsqrt` normalise, the cross product) through [`VuF32`] lane by lane in the old instruction
//! order. `f12` is set exactly where the old body set it (the callees `Rider_BankTrickBoost`,
//! `PlayLandAnim*` and `AnimController_PlayAnim` read it, and the boundary oracle compares it at
//! every call); it is never touched elsewhere. `f13` is never touched.
//!
//! The scratch of the old frame (`sp+0x80`.. `sp+0xe0`) is Rust values, except where a
//! register-level callee reads or fills a buffer: the hit record at `sp+0` (filled by
//! `CastBoardRay`, passed to the trigger object's handler and the trick boost), the translation
//! vector and the wall push at `sp+0x80` (`Rider_Translate`, `CollideWalls`), the impulse at
//! `sp+0x90` (the handler) and the wipeout info at `sp+0x90..0xd0`. The frame has the old size
//! (0x150).
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0`-`s2`/`f20`-`f22`, VU0
//! register/accumulator, FCC and HI/LO leftovers, the stale argument registers the callees do
//! not read (`t1`..`t3`, the unset `a1`..`a3` of the state accessors), the dead normalise and
//! dot of the final speed clamp (see [`land`]) and the scratch values left in registers. Kernel
//! services: none.

use crate::abi::{arg, ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::surf_prop::SurfData;
use ssx3_game_base::race::{GameModule, read_rider, read_surf_prop, with_rider, with_sphere_tree};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `RiderAirState_CastBoardRay(state, hit)`: fills the hit record, answers the reach in `f0`.
const CAST_BOARD_RAY: u32 = 0x0013_a7b0;
/// `Rider_GetSubState(rider)` / `Rider_SetSubState(rider, state)` / `Rider_SetMainState(rider, s)`.
const GET_SUB_STATE: u32 = 0x0011_fee8;
const SET_SUB_STATE: u32 = 0x0011_fec8;
const SET_MAIN_STATE: u32 = 0x0011_fe78;
/// `AirPredictor_ClearAirTime(predictor, pos, vel)`.
const AIR_PREDICTOR: u32 = 0x0011_3998;
/// `Rider_CheckResetPath(rider, out, flag)`.
const CHECK_RESET_PATH: u32 = 0x0011_6120;
/// `Rider_Translate(rider, &vector)`.
const TRANSLATE: u32 = 0x0010_6538;
/// `AnimController_GetLayerAnimEntry(anim, layer)` / `_GetLayerSequence(anim, layer)`.
const ANIM_LAYER: u32 = 0x0031_1ae8;
const ANIM_LAYER_SEQUENCE: u32 = 0x0031_1b20;
/// `Flags64_Test(flags, bit)`.
const FLAGS64_TEST: u32 = 0x0014_46a0;
/// `Rand_NextGame()`.
const RAND_NEXT_GAME: u32 = 0x0031_7810;
/// `BELibrary_GetInstance()` / `BELibrary_GetInterface(be, index)` /
/// `BECharInt_GetAttrib6Factor(iface, a, b)` (float in `f0`).
const BE_INSTANCE: u32 = 0x0014_dc80;
const BE_INTERFACE: u32 = 0x0014_dd58;
const ATTRIB6_FACTOR: u32 = 0x0014_9120;
/// `Rider_StartWipeout(rider, anim, 0, contact, info)` (`info` in `t0`).
const START_WIPEOUT: u32 = 0x0010_eb30;
/// `Rider_BankTrickBoost(rider, flag, 0, state, hit)` (`hit` in `t0`, the speed in `f12`).
const BANK_TRICK_BOOST: u32 = 0x0010_e910;
/// `Rider_ResetGrindOrientation(rider)` / `Rider_TurnAroundIfBackward(rider)`.
const RESET_GRIND: u32 = 0x0011_5640;
const TURN_AROUND: u32 = 0x0011_4cc0;
/// `RiderAirState_PlayLandAnim(state)` / `_PlayLandAnim2(state)` (the speed in `f12`).
const PLAY_LAND_ANIM: u32 = 0x0013_a8f8;
const PLAY_LAND_ANIM2: u32 = 0x0013_a968;
/// `AnimController_PlayAnim(controller, anim, flags)` (the blend in `f12`).
const PLAY_ANIM: u32 = 0x0031_28e8;
/// `WScriptMan_PostAirEvent(manager)`.
const WSCRIPT_POST_AIR_EVENT: u32 = 0x0030_98b0;
/// `Rider_UpdateBounds(rider, flag)`.
const UPDATE_BOUNDS: u32 = 0x0011_e150;
/// `RiderAirState_CollideWalls(state, &push)`: answers whether a wall pushed.
const COLLIDE_WALLS: u32 = 0x0013_aa48;
/// `Rider_HandleWallCollision(rider, push-or-0)` / `Rider_CheckRiderCollisions(rider)`.
const HANDLE_WALL_COLLISION: u32 = 0x0010_5398;
const CHECK_RIDER_COLLISIONS: u32 = 0x0010_7888;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x848`: the app's game object (`+0x10` an int scale, `+0x84` the `GameModule`, whose
/// `surf_prop_cache` (`+0x44`) is the material table of 0xb0-byte entries).
const GP_GAME: u32 = 0x848;
const GAME_SCALE: u32 = 0x10;
const GAME_WORLD: u32 = 0x84;
const MATERIAL_SIZE: u32 = 0xb0;
/// `gp + 0xce8`: the WScript manager. `gp - 0x1fd0`: the id word stored in the rider's wall
/// record while the wall collision runs.
const GP_WSCRIPT: u32 = 0xce8;
const GP_WALL_TAG: u32 = 0x1fd0;
/// `.lit4` constants, at `gp - off`: the fast-landing speed, the two board-lean factors, their
/// bounds, the contact-flatness limit and the hard-landing speed.
const LIT_FAST_SPEED: u32 = 0x71bc;
const LIT_ATTRIB_SCALE: u32 = 0x71b8;
const LIT_LEAN_UP: u32 = 0x71b4;
const LIT_LEAN_DOWN: u32 = 0x71b0;
const LIT_FLAT: u32 = 0x71ac;
const LIT_HARD_LANDING: u32 = 0x71a8;

/// The air state: its `_vb$6cRider` word (`+4`), the rider.
const STATE_RIDER: u32 = 0x4;

/// The rider's position and velocity, whose addresses the air predictor takes (`Rider::position`
/// and `Rider::velocity`: pointers into the rider handed to a register-level callee).
const R_POS: u32 = 0x110;
const R_VEL: u32 = 0x1e0;

/// The hit record `CastBoardRay` fills (at `sp`): the contact point, the surface normal, the
/// surface velocity (quads), the material index, the hit object, the surface and two floats.
const H_POS: u32 = 0x0;
const H_NORMAL: u32 = 0x10;
const H_VEL: u32 = 0x20;
const H_MATERIAL: u32 = 0x4c;
const H_OBJECT: u32 = 0x50;
const H_SURFACE: u32 = 0x54;
const H_F6C: u32 = 0x6c;
const H_F70: u32 = 0x70;

/// A material entry: the penetration offset, the bounce factor, the speed limit and the word
/// that is non-zero for a surface that resets the rider.
const M_OFFSET: u32 = 0x18;
const M_BOUNCE: u32 = 0x3c;
const M_LIMIT: u32 = 0x40;
const M_RESETS: u32 = 0x44;

/// The hit surface: its flags (`i16`, bit 1 resets the rider) and its id.
const S_FLAGS: u32 = 0xa;
const S_ID: u32 = 0x150;

/// The hit object: its handler (`+0xc`), whose vtable (`+0xc`) has the impulse method in slot
/// 43 (`{ short delta; short; fn }` at byte offset `0x158`).
const O_HANDLER: u32 = 0xc;
const HANDLER_VTABLE: u32 = 0xc;
const VT_IMPULSE: u32 = 0x158;

/// The wipeout info record the animations are started with (at `sp + 0x90`): the contact
/// point, the direction, the up vector, the speed (one float) and the direction again.
const INFO: u32 = 0x90;
/// Where the wall push is written (`sp + 0x80`) and the impulse the handler is given.
const PUSH: u32 = 0x80;
const IMPULSE: u32 = 0x90;
/// The frame of the old body.
const FRAME: u32 = 0x150;

/// The animation `PostUpdate` leaves alone (no wipeout started).
const ANIM_NONE: u32 = 0x1b6;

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

/// An FPU constant.
fn fc(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

/// A VU result as an FPU value (the bits move through `cfc2` / `qmfc2` / `mtc1`) and back.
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

/// `sqrt(dot(a, a))` through the VU's `vsqrt` (Q).
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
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

/// Run `f` with a frame of `size` bytes below `sp` (the buffers the register-level callees read
/// and fill, at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// The rider's velocity as VU lanes.
fn rider_vel(c: &mut Cpu, rider: u32) -> V4 {
    lanes(read_rider(c, rider, |r| r.velocity))
}

/// `rider = state->rider` (the state's `_vb$6cRider` word).
fn rider_of(c: &mut Cpu, this: u32) -> u32 {
    vbase(c, this.wrapping_add(STATE_RIDER))
}

// --- RiderAirState_PostUpdate. -------------------------------------------------------------------

/// `void RiderAirState_PostUpdate(AirState* this)` (0x139c88): cast the ray from the board; when
/// it reaches half a unit and the rider still moves onto the surface, resolve the contact (reset
/// path, penetration, bounce, handler impulse, landing animation or wipeout, grind and state
/// bookkeeping, speed clamp, wscript event), then update the bounds, collide with walls and
/// check the rider collisions.
pub fn rider_air_state_post_update(c: &mut Cpu, this: u32) -> R<()> {
    framed(c, FRAME, |c, sp| post_update_body(c, this, sp))
}

fn post_update_body(c: &mut Cpu, this: u32, sp: u32) -> R<()> {
    let hit = sp;
    gcall(c, CAST_BOARD_RAY, [this, hit])?;
    let reach = FpuF32(c.f[0]);
    if fc(0.5).le(reach) {
        // `vn = (rider.vel - hit.vel) . hit.normal`: negative while the rider moves onto the
        // surface.
        let rider = rider_of(c, this);
        let rel = vsub(rider_vel(c, rider), rdq(c, hit + H_VEL));
        let vn = fp(vdot(rel, rdq(c, hit + H_NORMAL)));
        if vn.lt(FpuF32::ZERO) && !board_contact(c, this, sp, vn)? {
            return Ok(());
        }
    }
    update_walls_and_camera(c, this, sp)
}

/// A word of the surface row `index` in the cache at `table` (`f` picks it from the typed row;
/// `off` is its offset for a row past the table's 19, which is not part of the struct).
fn surf_bits(
    c: &mut Cpu,
    table: u32,
    index: u32,
    off: u32,
    f: impl FnOnce(&SurfData) -> u32,
) -> u32 {
    match read_surf_prop(c, table, |t| t.surf_data.get(index as usize).map(f)) {
        Some(v) => v,
        None => rd32(
            c,
            table.wrapping_add(index.wrapping_mul(MATERIAL_SIZE)) + off,
        ),
    }
}

/// The contact itself (0x139d7c..0x13a720). `Ok(false)`: the surface resets the rider (the
/// function ends there, without the wall and camera update).
fn board_contact(c: &mut Cpu, this: u32, sp: u32, vn: FpuF32) -> R<bool> {
    let hit = sp;
    let rider = rider_of(c, this);
    let speed = fp(vlength(rider_vel(c, rider)));
    if gcall(c, GET_SUB_STATE, [rider])? == 5 {
        gcall(c, SET_SUB_STATE, [rider, 0xd])?;
    }

    // The predictor sees the position and velocity.
    let rider = rider_of(c, this);
    let predictor = read_rider(c, rider, |r| r.air_predictor);
    gcall(c, AIR_PREDICTOR, [predictor, rider + R_POS, rider + R_VEL])?;

    // The material of the hit: a resetting material or surface sends the rider back.
    let game = rd32(c, GP_BASE.wrapping_sub(GP_GAME));
    let world = rd32(c, game + GAME_WORLD);
    let materials = c.read_object::<GameModule, _>(world, |g| g.surf_prop_cache);
    let material = rd32(c, hit + H_MATERIAL);
    let surface = rd32(c, hit + H_SURFACE);
    let resets = if surf_bits(c, materials, material, M_RESETS, |d| {
        d.is_reset_surface as u32
    }) != 0
    {
        true
    } else if surface == 0 {
        false
    } else {
        (c.lh(surface + S_FLAGS) as u32) & 2 != 0
    };
    if resets {
        let rider = rider_of(c, this);
        gcall(c, CHECK_RESET_PATH, [rider, 0, 1])?;
        return Ok(false);
    }

    // Push the rider out of the surface when it penetrates.
    let rider = rider_of(c, this);
    let position = lanes(read_rider(c, rider, |r| r.position));
    let to_hit = vsub(rdq(c, hit + H_POS), position);
    let depth = fp(vdot(to_hit, rdq(c, hit + H_NORMAL)));
    let offset = FpuF32(surf_bits(c, materials, material, M_OFFSET, |d| {
        d.powder_depth3_g.to_bits()
    }));
    let penetration = depth - offset;
    if FpuF32::ZERO.lt(penetration) {
        let push = vscale(rdq(c, hit + H_NORMAL), vu(penetration));
        wrq(c, sp + PUSH, push);
        gcall(c, TRANSLATE, [rider, sp + PUSH])?;
    }

    // Landing on the board: the contact normal, the hit velocity, the impact speed and the
    // surface record.
    let impact = -vn;
    let rider = rider_of(c, this);
    let normal = rdq(c, hit + H_NORMAL);
    with_rider(c, rider, |r| r.ground_normal = floats(normal));
    let rider = rider_of(c, this);
    let ground_vel = rdq(c, hit + H_VEL);
    with_rider(c, rider, |r| r.ground_velocity = floats(ground_vel));
    let rider = rider_of(c, this);
    with_rider(c, rider, |r| r.last_land_speed = impact.to_f32());
    let rider = rider_of(c, this);
    with_rider(c, rider, |r| r.last_ground_normal = r.ground_normal);
    let surface = rd32(c, hit + H_SURFACE);
    if surface == 0 {
        let rider = rider_of(c, this);
        with_rider(c, rider, |r| r.ground_poly_id = 0xffff_ffff);
    } else {
        let id = rd32(c, surface + S_ID);
        let rider = rider_of(c, this);
        with_rider(c, rider, |r| r.ground_poly_id = id);
        let blend = rdf(c, hit + H_F6C);
        let rider = rider_of(c, this);
        with_rider(c, rider, |r| r.patch_uv[0] = blend.to_f32());
        let blend = rdf(c, hit + H_F70);
        let rider = rider_of(c, this);
        with_rider(c, rider, |r| r.patch_uv[1] = blend.to_f32());
    }

    // Bounce the velocity off the surface: `vel += normal * impact * bounce`, then limit the
    // speed into the surface.
    let rider = rider_of(c, this);
    let bounce = FpuF32(surf_bits(c, materials, material, M_BOUNCE, |d| {
        d.landing_hardness.to_bits()
    }));
    let normal = lanes(read_rider(c, rider, |r| r.ground_normal));
    let along = vscale(normal, vu(impact));
    let along = vscale(along, vu(bounce));
    let rider = rider_of(c, this);
    let vel = with_rider(c, rider, |r| {
        let sum = vadd(lanes(r.velocity), along);
        r.velocity = floats(sum);
        sum
    });
    let rider = rider_of(c, this);
    let into = -fp(vdot(vel, lanes(read_rider(c, rider, |r| r.ground_normal))));
    let limit = FpuF32(surf_bits(c, materials, material, M_LIMIT, |d| {
        d.max_landing_penetration_vel.to_bits()
    }));
    if limit.lt(into) {
        let normal = lanes(read_rider(c, rider, |r| r.ground_normal));
        let extra = vscale(normal, vu(into - limit));
        let rider = rider_of(c, this);
        with_rider(c, rider, |r| {
            r.velocity = floats(vadd(lanes(r.velocity), extra))
        });
    }

    // The hit object's handler gets the impulse (`-along * scale`).
    let object = rd32(c, hit + H_OBJECT);
    if object != 0 {
        let handler = rd32(c, object + O_HANDLER);
        if handler != 0 {
            let vtable = rd32(c, handler + HANDLER_VTABLE);
            let delta = c.lh(vtable + VT_IMPULSE) as u32;
            let flipped = vscale(along, vu(fc(-1.0)));
            let game = rd32(c, GP_BASE.wrapping_sub(GP_GAME));
            let scale = FpuF32::from_i32(rd32(c, game + GAME_SCALE) as i32);
            wrq(c, sp + IMPULSE, vscale(flipped, vu(scale)));
            let f = rd32(c, vtable + VT_IMPULSE + 4);
            gcall(
                c,
                f,
                [handler.wrapping_add(delta), hit, sp + IMPULSE, vtable],
            )?;
        }
    }

    // The board frame from the contact: up from the forward axis, side from the cross, and the
    // contact record.
    let rider = rider_of(c, this);
    let (fwd, normal) = read_rider(c, rider, |r| (lanes(r.matrix[1]), lanes(r.ground_normal)));
    let facing = fp(vdot(fwd, normal));
    let flat = vscale(normal, vu(facing));
    let board_up = vnormalize(vsub(fwd, flat));
    with_rider(c, rider, |r| r.ground_forward = floats(board_up));
    let rider = rider_of(c, this);
    let side = vcross(normal, board_up);
    with_rider(c, rider, |r| r.ground_side = floats(side));
    let rider = rider_of(c, this);
    let material = rd32(c, hit + H_MATERIAL);
    with_rider(c, rider, |r| r.surface_type = material as i32);
    let rider = rider_of(c, this);
    let contact = rdq(c, hit + H_POS);
    with_rider(c, rider, |r| r.ground_contact_point = floats(contact));
    let rider = rider_of(c, this);
    let (position, normal) = read_rider(c, rider, |r| (lanes(r.position), lanes(r.ground_normal)));
    let above = vsub(position, rdq(c, hit + H_POS));
    let height = fp(vdot(above, normal));
    with_rider(c, rider, |r| r.snow_offset = height.to_f32());

    let anim = pick_air_anim(c, this)?;
    if anim != ANIM_NONE {
        start_wipeout(c, this, sp, anim, vn)?;
    } else {
        land(c, this, sp, vn, speed)?;
    }
    Ok(true)
}

/// `AnimController_GetLayerAnimEntry(rider.anim, 2)`.
fn anim_layer(c: &mut Cpu, this: u32) -> R<u32> {
    let rider = rider_of(c, this);
    let anim = read_rider(c, rider, |r| r.rider_anim);
    gcall(c, ANIM_LAYER, [anim, 2])
}

/// `Flags64_Test(AnimController_GetLayerSequence(rider.anim, 2) + 0xb0, bit)`.
fn layer_flag(c: &mut Cpu, this: u32, bit: u32) -> R<u32> {
    let rider = rider_of(c, this);
    let anim = read_rider(c, rider, |r| r.rider_anim);
    let sequence = gcall(c, ANIM_LAYER_SEQUENCE, [anim, 2])?;
    gcall(c, FLAGS64_TEST, [sequence.wrapping_add(0xb0), bit])
}

/// The animation of the landing (0x13a17c..0x13a4c8), [`ANIM_NONE`] when none is started: the
/// layer queries pick the trick landing (0x169), otherwise a flipped board gets the animation of
/// the axis the contact normal is along, an upright one the lean animation.
fn pick_air_anim(c: &mut Cpu, this: u32) -> R<u32> {
    if anim_layer(c, this)? == 0x14 {
        return Ok(if layer_flag(c, this, 2)? == 0 {
            0x169
        } else {
            ANIM_NONE
        });
    }
    if anim_layer(c, this)? == 0x15 {
        return Ok(if layer_flag(c, this, 3)? == 0 {
            0x169
        } else {
            ANIM_NONE
        });
    }
    let mut flip = false;
    if anim_layer(c, this)? == 0x13 {
        flip = layer_flag(c, this, 2)? == 0;
    } else if anim_layer(c, this)? == 0x12 && layer_flag(c, this, 2)? == 0 {
        flip = layer_flag(c, this, 0)? != 0;
    }
    // A board whose up axis points away from the contact normal is flipped as well.
    let rider = rider_of(c, this);
    let (up_axis, normal) = read_rider(c, rider, |r| (lanes(r.matrix[2]), lanes(r.ground_normal)));
    let up_dot = fp(vdot(up_axis, normal));
    if up_dot.lt(FpuF32::ZERO) {
        flip = true;
    }
    if flip {
        return flipped_anim(c, this);
    }
    let rider = rider_of(c, this);
    if read_rider(c, rider, |r| r.press_mode) != 0 {
        return Ok(ANIM_NONE);
    }
    // Upright and not in a trick: lean animations when the board is clearly tilted along its
    // up axis, scaled by the character's attribute.
    let board_up = read_rider(c, rider, |r| lanes(r.ground_forward));
    let up = fp(vdot(up_axis, board_up));
    let be = gcall(c, BE_INSTANCE, NO_ARGS)?;
    let interface = gcall(c, BE_INTERFACE, [be, 3])?;
    let rider = rider_of(c, this);
    let (a, b) = read_rider(c, rider, |r| (r.ai_index as u32, r.stats_index as u32));
    gcall(c, ATTRIB6_FACTOR, [interface, a, b])?;
    let factor = FpuF32(c.f[0]);
    let scale = lit(c, LIT_ATTRIB_SCALE);
    let k = factor * scale + FpuF32::ONE;
    let lean_up = lit(c, LIT_LEAN_UP);
    if (k * lean_up).lt(up) {
        return Ok(0x15c);
    }
    let lean_down = lit(c, LIT_LEAN_DOWN);
    if up.lt(k * lean_down) {
        return Ok(0x15d);
    }
    Ok(ANIM_NONE)
}

/// The flipped board's animation (0x13a424..): the axis the contact normal is most along (side,
/// forward or up) and its sign pick the animation; a flat landing on the up axis draws a random
/// one.
fn flipped_anim(c: &mut Cpu, this: u32) -> R<u32> {
    let rider = rider_of(c, this);
    let (side, fwd, up, normal) = read_rider(c, rider, |r| {
        (
            lanes(r.matrix[0]),
            lanes(r.matrix[1]),
            lanes(r.matrix[2]),
            lanes(r.ground_normal),
        )
    });
    let a = fp(vdot(side, normal));
    let b = fp(vdot(fwd, normal));
    let cc = fp(vdot(up, normal));
    let (abs_a, abs_b, abs_c) = (a.abs(), b.abs(), cc.abs());
    if abs_a.lt(abs_b) && abs_c.lt(abs_b) {
        return Ok(if b.lt(FpuF32::ZERO) { 0x162 } else { 0x163 });
    }
    if abs_a.lt(abs_c) && abs_b.lt(abs_c) {
        if cc.lt(FpuF32::ZERO) {
            return Ok(0x15e);
        }
        let fast = lit(c, LIT_FAST_SPEED);
        let rider = rider_of(c, this);
        let speed = fp(vlength(rider_vel(c, rider)));
        let draw = gcall(c, RAND_NEXT_GAME, NO_ARGS)?;
        let draw = if fast.lt(speed) { draw & 3 } else { draw & 1 };
        return Ok(match draw {
            0 => 0x160,
            1 => 0x161,
            _ => 0x15f,
        });
    }
    Ok(if a.lt(FpuF32::ZERO) { 0x165 } else { 0x164 })
}

/// Start the wipeout animation `anim` (0x13a540): the info record at `sp + 0x90` holds the
/// contact point, the direction of travel, the surface normal and the impact speed.
fn start_wipeout(c: &mut Cpu, this: u32, sp: u32, anim: u32, vn: FpuF32) -> R<()> {
    let hit = sp;
    let rider = rider_of(c, this);
    let dir = vnormalize(rider_vel(c, rider));
    copy_q(c, hit + H_POS, sp + INFO);
    wrq(c, sp + INFO + 0x10, dir);
    copy_q(c, hit + H_NORMAL, sp + INFO + 0x20);
    wrf(c, sp + INFO + 0x30, vn.abs());
    wrq(c, sp + INFO + 0x40, dir);
    let rider = rider_of(c, this);
    let contact = read_rider(c, rider, |r| r.surface_type) as u32;
    c.g[T0][0] = sx(sp + INFO);
    gcall(c, START_WIPEOUT, [rider, anim, 0, contact])?;
    Ok(())
}

/// No animation: bank the trick boost, leave the main state and settle the sub state
/// (0x13a560..0x13a720), then clamp the speed and post the wscript event.
fn land(c: &mut Cpu, this: u32, sp: u32, vn: FpuF32, speed: FpuF32) -> R<()> {
    let hit = sp;
    let rider = rider_of(c, this);
    let flat = lit(c, LIT_FLAT);
    let (normal_z, trick) = read_rider(c, rider, |r| {
        (FpuF32::from_f32(r.ground_normal[2]), r.press_mode as u32)
    });
    let tilted = normal_z.lt(flat);
    c.f[12] = speed.0;
    c.g[T0][0] = sx(hit);
    gcall(c, BANK_TRICK_BOOST, [rider, tilted as u32, 0, trick])?;
    let rider = rider_of(c, this);
    gcall(c, SET_MAIN_STATE, [rider, 0])?;
    let rider = rider_of(c, this);
    if gcall(c, GET_SUB_STATE, [rider])? != 0xc {
        let rider = rider_of(c, this);
        if gcall(c, GET_SUB_STATE, [rider])? == 2 {
            let rider = rider_of(c, this);
            gcall(c, RESET_GRIND, [rider])?;
            c.f[12] = vn.0;
            let hard = lit(c, LIT_HARD_LANDING);
            if vn.lt(hard) {
                gcall(c, PLAY_LAND_ANIM2, [this])?;
            }
        } else {
            let rider = rider_of(c, this);
            if read_rider(c, rider, |r| r.press_mode) != 0 {
                if gcall(c, GET_SUB_STATE, [rider])? != 1 {
                    let rider = rider_of(c, this);
                    let (trick, controller) =
                        read_rider(c, rider, |r| (r.press_mode as u32, r.rider_anim));
                    c.f[12] = fc(-1.0).0;
                    let anim = if trick == 1 { 0x1a } else { 0x22 };
                    gcall(c, PLAY_ANIM, [controller, anim, 0])?;
                    let rider = rider_of(c, this);
                    gcall(c, SET_SUB_STATE, [rider, 1])?;
                }
            } else {
                gcall(c, RESET_GRIND, [rider])?;
                let rider = rider_of(c, this);
                gcall(c, SET_SUB_STATE, [rider, 0])?;
                let rider = rider_of(c, this);
                let turned = gcall(c, TURN_AROUND, [rider])?;
                c.f[12] = vn.0;
                if turned != 0 {
                    gcall(c, PLAY_LAND_ANIM, [this])?;
                } else {
                    gcall(c, PLAY_LAND_ANIM2, [this])?;
                }
            }
        }
    }

    // The speed clamp: `vel *= min(|forward . normalise(vel)|, 1.0)` where the old body takes
    // the minimum only when the dot is at least 1.0, so the factor is always exactly 1.0 (the
    // dot and the normalise have no other effect and are not computed). The multiply stays: it
    // flushes denormal lanes the way the VU does.
    let rider = rider_of(c, this);
    with_rider(c, rider, |r| {
        r.velocity = floats(vscale(lanes(r.velocity), VuF32::ONE))
    });
    let wscript = rd32(c, GP_BASE.wrapping_add(GP_WSCRIPT));
    gcall(c, WSCRIPT_POST_AIR_EVENT, [wscript])?;
    Ok(())
}

/// The tail (0x13a72c..0x13a78c): update the bounds, collide with the walls (the wall record
/// holds a tag word while the collision runs), hand the push (or nothing) to the wall handler
/// and check the rider collisions.
fn update_walls_and_camera(c: &mut Cpu, this: u32, sp: u32) -> R<()> {
    let push = sp + PUSH;
    let rider = rider_of(c, this);
    gcall(c, UPDATE_BOUNDS, [rider, 0])?;
    let rider = rider_of(c, this);
    let tag = rd32(c, GP_BASE.wrapping_sub(GP_WALL_TAG));
    let walls = read_rider(c, rider, |r| r.sphere_tree);
    with_sphere_tree(c, walls, |x| x.sph_mask = tag);
    let pushed = gcall(c, COLLIDE_WALLS, [this, push, tag])?;
    let rider = rider_of(c, this);
    let walls = read_rider(c, rider, |r| r.sphere_tree);
    with_sphere_tree(c, walls, |x| x.sph_mask = 0xffff_ffff);
    let rider = rider_of(c, this);
    let out = if pushed != 0 { push } else { 0 };
    gcall(c, HANDLE_WALL_COLLISION, [rider, out])?;
    let rider = rider_of(c, this);
    gcall(c, CHECK_RIDER_COLLISIONS, [rider])?;
    Ok(())
}

// --- RiderHandplantState_LoadState, RiderAirState_Exit. -----------------------------------------

/// `void RiderHandplantState_LoadState(State* this, Iface* iface)` (0x1399a8): slot 2 of the
/// interface object: `iface->v02(this, 0xa0)`. The old body leaves `iface` in `a3` too.
pub fn rider_handplant_state_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<()> {
    c.lend_span(this, 0xa0, |c| gvcall(c, iface, 0, 2, &[this, 0xa0, iface]))?;
    Ok(())
}

/// `void RiderAirState_Exit(State* this)` (0x139a18): the air state has nothing to tear down.
pub fn rider_air_state_exit() {}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_air_state_post_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_air_state_post_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_rider_handplant_state_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_handplant_state_load_state(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_rider_air_state_exit(c: &mut Cpu) {
    rider_air_state_exit();
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_9c88,
        a_rider_air_state_post_update,
        "RiderAirState_PostUpdate",
    ),
    (
        0x0013_99a8,
        a_rider_handplant_state_load_state,
        "RiderHandplantState_LoadState",
    ),
    (0x0013_9a18, a_rider_air_state_exit, "RiderAirState_Exit"),
];

#[cfg(test)]
mod tests {
    // The game module's guest layout the fixture writes (the code reads `race::GameModule`).
    const WORLD_MATERIALS: u32 = 0x44;
    use super::*;
    use crate::difftest::hold_live;
    use ssx3_game_base::race::rider_handler::HandplantMotion;
    // The rider's raw offsets the fixture writes and compares (the code reads `race::Rider`).
    const R_SIDE_AXIS: u32 = 0x1a0;
    const R_FWD_AXIS: u32 = 0x1b0;
    const R_UP_AXIS: u32 = 0x1c0;
    const R_TRICK: u32 = 0x330;
    const R_NORMAL: u32 = 0x370;
    const R_NORMAL_Z: u32 = 0x378;
    const R_NORMAL_COPY: u32 = 0x380;
    const R_BOARD_UP: u32 = 0x3a0;
    const R_BOARD_SIDE: u32 = 0x3b0;
    const R_HIT_VEL: u32 = 0x3d0;
    const R_SURFACE_ID: u32 = 0x430;
    const R_MATERIAL: u32 = 0x438;
    const R_CONTACT_HEIGHT: u32 = 0x454;
    const R_CONTACT_POS: u32 = 0x460;
    const R_IMPACT: u32 = 0x770;
    const R_ANIM: u32 = 0x784;
    const R_PREDICTOR: u32 = 0x788;
    const R_ATTRIB_A: u32 = 0x86c;
    const R_ATTRIB_B: u32 = 0xb34;
    const R_WALLS: u32 = 0xaa0;
    const R_BLEND_A: u32 = 0xaac;
    const R_BLEND_B: u32 = 0xab0;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, put_vec};
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    /// This module's gate word and magic (other modules of the crate hook the same slots), and
    /// its fixture data in `DATA+0x10000..0x40000`.
    const GATE: u32 = DATA + 0x6020;
    const MAGIC: u32 = 0x5e07_0002;
    /// The air state (`+4` the rider) and the rider.
    const THIS: u32 = DATA + 0x1_0000;
    const RIDER: u32 = DATA + 0x1_3000;
    /// Scripts of the fakes: eight answers per kind, 0x40 bytes each (the count at `+0`).
    const SCRIPT: u32 = DATA + 0x1_0100;
    /// The hit record `CastBoardRay` writes (0x80 bytes) and the reach (`+0x80`).
    const HITSRC: u32 = DATA + 0x1_0800;
    /// The game object, the game, the material table (four 0xb0 entries).
    const GAMEP: u32 = DATA + 0x1_1000;
    const GAME2: u32 = DATA + 0x1_1100;
    const TABLE: u32 = DATA + 0x1_1200;
    const SURF: u32 = DATA + 0x1_1800;
    const OBJ: u32 = DATA + 0x1_2000;
    const HANDLER: u32 = DATA + 0x1_2100;
    const VT: u32 = DATA + 0x1_2200;
    const WSOBJ: u32 = DATA + 0x1_2400;
    const WALLS: u32 = DATA + 0x1_2500;
    const SEQP: u32 = DATA + 0x1_4000;
    const BEP: u32 = DATA + 0x1_4800;
    const IFACEP: u32 = DATA + 0x1_4900;
    /// The vtable method of the hit object's handler: a guest address with no code behind it,
    /// answered by the oracle's own fake.
    const FAKE_METHOD: u32 = fakes::FAKE;
    /// The method that stands for a snapshot's load.
    const LOAD_METHOD: u32 = 0x0011_d660;

    const K_SUB: u32 = 0;
    const K_LAYER: u32 = 1;
    const K_FLAGS: u32 = 2;
    const K_RAND: u32 = 3;
    const K_ATTR: u32 = 4;
    const K_TURN: u32 = 5;
    const K_COLLIDE: u32 = 6;

    const SEEDS: u32 = 1200;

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
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    record($addr, $c.g[A1][0] as u32);
                    $body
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

    gated_fakes! {
        fake_load s00 OVERRIDE_0011D660 f_0011d660__generated 0x0011_d660 |c| {
            crate::difftest::load_words(c);
            answer(c, 0)
        };
        fake_cast s01 OVERRIDE_0013A7B0 f_0013a7b0__generated 0x0013_a7b0 |c| {
            let hit = c.g[A1][0] as u32;
            for i in 0..0x20 {
                let w = c.bus.read32(HITSRC + 4 * i);
                c.bus.write32(hit + 4 * i, w);
            }
            let reach = c.bus.read32(HITSRC + 0x80);
            answer_f(c, reach)
        };
        fake_sub s00 OVERRIDE_0011FEE8 f_0011fee8__generated 0x0011_fee8 |c| {
            let v = next(c, K_SUB);
            answer(c, v)
        };
        fake_set_sub s00 OVERRIDE_0011FEC8 f_0011fec8__generated 0x0011_fec8 |c| answer(c, 0);
        fake_predictor s00 OVERRIDE_00113998 f_00113998__generated 0x0011_3998 |c| answer(c, 0);
        fake_reset_path s00 OVERRIDE_00116120 f_00116120__generated 0x0011_6120 |c| answer(c, 0);
        fake_translate s00 OVERRIDE_00106538 f_00106538__generated 0x0010_6538 |c| answer(c, 0);
        fake_layer s10 OVERRIDE_00311AE8 f_00311ae8__generated 0x0031_1ae8 |c| {
            let v = next(c, K_LAYER);
            answer(c, v)
        };
        fake_seq s10 OVERRIDE_00311B20 f_00311b20__generated 0x0031_1b20 |c| answer(c, SEQP);
        fake_flags s01 OVERRIDE_001446A0 f_001446a0__generated 0x0014_46a0 |c| {
            let v = next(c, K_FLAGS);
            answer(c, v)
        };
        fake_rand s10 OVERRIDE_00317810 f_00317810__generated 0x0031_7810 |c| {
            let v = next(c, K_RAND);
            answer(c, v)
        };
        fake_be s01 OVERRIDE_0014DC80 f_0014dc80__generated 0x0014_dc80 |c| answer(c, BEP);
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated 0x0014_dd58 |c| answer(c, IFACEP);
        fake_attrib s01 OVERRIDE_00149120 f_00149120__generated 0x0014_9120 |c| {
            let v = next(c, K_ATTR);
            answer_f(c, v)
        };
        fake_wipeout s00 OVERRIDE_0010EB30 f_0010eb30__generated 0x0010_eb30 |c| answer(c, 0);
        fake_bank s00 OVERRIDE_0010E910 f_0010e910__generated 0x0010_e910 |c| answer(c, 0);
        fake_main_state s00 OVERRIDE_0011FE78 f_0011fe78__generated 0x0011_fe78 |c| answer(c, 0);
        fake_grind s00 OVERRIDE_00115640 f_00115640__generated 0x0011_5640 |c| answer(c, 0);
        fake_turn s00 OVERRIDE_00114CC0 f_00114cc0__generated 0x0011_4cc0 |c| {
            let v = next(c, K_TURN);
            answer(c, v)
        };
        fake_land2 s01 OVERRIDE_0013A968 f_0013a968__generated 0x0013_a968 |c| answer(c, 0);
        fake_land s01 OVERRIDE_0013A8F8 f_0013a8f8__generated 0x0013_a8f8 |c| answer(c, 0);
        fake_play s10 OVERRIDE_003128E8 f_003128e8__generated 0x0031_28e8 |c| answer(c, 0);
        fake_wscript s10 OVERRIDE_003098B0 f_003098b0__generated 0x0030_98b0 |c| answer(c, 0);
        fake_bounds s00 OVERRIDE_0011E150 f_0011e150__generated 0x0011_e150 |c| answer(c, 0);
        fake_collide s01 OVERRIDE_0013AA48 f_0013aa48__generated 0x0013_aa48 |c| {
            let v = next(c, K_COLLIDE);
            answer(c, v)
        };
        fake_wall_handler s00 OVERRIDE_00105398 f_00105398__generated 0x0010_5398 |c| answer(c, 0);
        fake_collisions s00 OVERRIDE_00107888 f_00107888__generated 0x0010_7888 |c| answer(c, 0);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_lit(c: &mut Cpu, off: u32, x: f32) {
        put32(c, GAME_GP - off, x.to_bits());
    }

    /// A float for the lanes the fixture does not steer.
    fn lane(r: &mut Rng) -> u32 {
        pick(r, &[0.0f32, 0.5, -3.0, 200.0, -50.0, 1.0, 0.25]).to_bits()
    }

    fn rand_vec(r: &mut Rng) -> [u32; 4] {
        let w = pick(r, &[0.0f32, 1.0]).to_bits();
        [lane(r), lane(r), lane(r), w]
    }

    /// The fixture. `seed % 8` picks the mode (the layer script and the hit):
    /// 0 flipped board by layer 0x13, 1 flipped by layer 0x12 (flags 0 then 1), 2 layer 0x14,
    /// 3 layer 0x15, 4 random scripts, 5 / 6 a clean tilted hit that leans the board up / down,
    /// 7 random scripts and generic float vectors. `(seed / 8) % 3` is the axis of the hit
    /// normal (side, up, forward) and `(seed / 24) % 2` its sign, so every dominant axis and
    /// sign meets every mode.
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_0002_0000_0000 ^ 0x13_9c88, 0);
        c.pc = 0x0013_9c88;
        arm(c);
        c.g[A0][0] = sx(THIS);
        put32(c, THIS + STATE_RIDER, RIDER);
        let mode = seed % 8;
        let axis = ((seed / 8) % 3) as usize;
        let negative = (seed / 24) % 2 == 1;
        let clean = mode == 5 || mode == 6;
        let generic = mode == 7;

        // The literal pool (`gp - off`).
        put_lit(c, LIT_FAST_SPEED, 2222.22216796875);
        put_lit(c, LIT_ATTRIB_SCALE, 0.29999101161956787);
        put_lit(c, LIT_LEAN_UP, 0.699962317943573);
        put_lit(c, LIT_LEAN_DOWN, -0.699962317943573);
        put_lit(c, LIT_FLAT, 0.699999988079071);
        put_lit(c, LIT_HARD_LANDING, -1388.888916015625);

        // Globals.
        put32(c, GAME_GP - GP_GAME, GAMEP);
        let scale = pick(&mut r, &[0u32, 1, 3, 0xffff_fffe]);
        put32(c, GAMEP + GAME_SCALE, scale);
        put32(c, GAMEP + GAME_WORLD, GAME2);
        put32(c, GAME2 + WORLD_MATERIALS, TABLE);
        put32(c, GAME_GP + GP_WSCRIPT, WSOBJ);
        put32(c, GAME_GP - GP_WALL_TAG, 0x1234_5670 | (seed & 7));

        // The materials (only the clean modes never reset).
        for m in 0..4 {
            let e = TABLE + m * MATERIAL_SIZE;
            let v = pick(&mut r, &[0.0f32, 0.5, -1.0, 0.25]).to_bits();
            put32(c, e + M_OFFSET, v);
            let v = pick(&mut r, &[0.5f32, 1.0, 0.0, 2.0]).to_bits();
            put32(c, e + M_BOUNCE, v);
            let v = pick(&mut r, &[0.0f32, 1.0, 100.0, -5.0]).to_bits();
            put32(c, e + M_LIMIT, v);
            let resets = (!clean && r.next_u32() % 10 == 0) as u32;
            put32(c, e + M_RESETS, resets);
        }

        // The rider: unit board axes (side x, up y, forward z), position, velocity into the
        // surface most of the time.
        let one = 1.0f32.to_bits();
        put_vec(c, RIDER + R_SIDE_AXIS, [one, 0, 0, 0]);
        put_vec(c, RIDER + R_UP_AXIS, [0, one, 0, 0]);
        put_vec(c, RIDER + R_FWD_AXIS, [0, 0, one, 0]);
        let pos = rand_vec(&mut r);
        put_vec(c, RIDER + R_POS, pos);
        let sign = if negative { -1.0f32 } else { 1.0 };
        let mut nf = [0.0f32; 3];
        nf[axis] = sign;
        if mode == 5 {
            nf = [0.0, 0.6, -0.8];
        }
        if mode == 6 {
            nf = [0.0, 0.6, 0.8];
        }
        let mut normal = [nf[0].to_bits(), nf[1].to_bits(), nf[2].to_bits(), 0];
        let mag = pick(&mut r, &[100.0f32, 3000.0, 3000.0, 20.0]);
        let into = if clean || r.next_u32() % 100 < 90 {
            -mag
        } else {
            mag
        };
        let mut vel = rand_vec(&mut r);
        vel[3] = 0;
        if clean {
            vel = [
                (nf[0] * into).to_bits(),
                (nf[1] * into).to_bits(),
                (nf[2] * into).to_bits(),
                0,
            ];
        } else {
            vel[axis] = (sign * into).to_bits();
        }
        if generic {
            normal = rand_vec(&mut r);
            vel = rand_vec(&mut r);
        }
        put_vec(c, RIDER + R_VEL, vel);
        let hit_vel = if clean || r.next_u32() % 10 < 7 {
            [0u32; 4]
        } else {
            [lane(&mut r), 0, lane(&mut r), 0]
        };
        let trick = if clean {
            0
        } else {
            pick(&mut r, &[0u32, 0, 1, 2])
        };
        put32(c, RIDER + R_TRICK, trick);
        let z = pick(&mut r, &[0.5f32, 0.9, 0.0]).to_bits();
        put32(c, RIDER + R_NORMAL_Z, z);
        put32(c, RIDER + R_ANIM, 0x1000 + (r.next_u32() & 0xff0));
        put32(c, RIDER + R_PREDICTOR, 0x2000 + (r.next_u32() & 0xff0));
        put32(c, RIDER + R_ATTRIB_A, r.next_u32() & 0xff);
        put32(c, RIDER + R_ATTRIB_B, r.next_u32() & 0xff);
        put32(c, RIDER + R_WALLS, WALLS);
        // Old contents the function overwrites (so every store shows).
        for off in [
            R_NORMAL,
            R_NORMAL_COPY,
            R_BOARD_UP,
            R_BOARD_SIDE,
            R_HIT_VEL,
            R_CONTACT_POS,
        ] {
            let q = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            put_vec(c, RIDER + off, q);
        }
        for off in [
            R_SURFACE_ID,
            R_MATERIAL,
            R_CONTACT_HEIGHT,
            R_IMPACT,
            R_BLEND_A,
            R_BLEND_B,
        ] {
            let v = r.next_u32();
            put32(c, RIDER + off, v);
        }

        // The hit record the fake `CastBoardRay` writes.
        let pos_hit = rand_vec(&mut r);
        put_vec(c, HITSRC + H_POS, pos_hit);
        put_vec(c, HITSRC + H_NORMAL, normal);
        put_vec(c, HITSRC + H_VEL, hit_vel);
        let m = r.next_u32() % 4;
        put32(c, HITSRC + H_MATERIAL, m);
        let has_obj = !clean && r.next_u32() % 2 == 0;
        put32(c, HITSRC + H_OBJECT, if has_obj { OBJ } else { 0 });
        let has_surf = !clean && r.next_u32() % 10 < 6;
        put32(c, HITSRC + H_SURFACE, if has_surf { SURF } else { 0 });
        let v = r.next_u32();
        put32(c, HITSRC + H_F6C, v);
        let v = r.next_u32();
        put32(c, HITSRC + H_F70, v);
        let reach = if clean {
            1.0
        } else {
            pick(
                &mut r,
                &[0.5f32, 1.0, 3.0, 1.0, 0.5, 1.0, 3.0, 1.0, 0.5, 0.25, -1.0],
            )
        };
        put32(c, HITSRC + 0x80, reach.to_bits());

        // The surface, the object, its handler and the handler's vtable.
        let flags = pick(&mut r, &[0u32, 0, 0, 0, 2, 3, 0xfffe, 0x8002]);
        c.bus.write16(SURF + S_FLAGS, flags as u16);
        let id = r.next_u32();
        put32(c, SURF + S_ID, id);
        if r.next_u32() % 5 != 0 {
            put32(c, OBJ + O_HANDLER, HANDLER);
        }
        put32(c, HANDLER + HANDLER_VTABLE, VT);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VT + VT_IMPULSE, delta as u16);
        put32(c, VT + VT_IMPULSE + 4, FAKE_METHOD);

        // The scripts of the fakes (eight answers each, used round robin).
        let subs = [5u32, 0xc, 2, 1, 0, 2, 3, 0xc];
        let rands = [0u32, 1, 2, 3, 4, 5, 6, 7];
        let attrs = [0.0f32, 1.0, 2.0, -1.0, 0.5, 10.0, 0.25, -10.0];
        let turns = [0u32, 1, 1, 0, 2, 0, 1, 0];
        let collides = [0u32, 1, 0, 1, 1, 0, 3, 0];
        let random_layers = [0x14u32, 0x15, 0x13, 0x12, 0x12, 0x13, 0, 0x14];
        let random_flags = [0u32, 1, 0, 2, 0, 1, 0, 3];
        for i in 0..8u32 {
            let (layer, flag) = match mode {
                0 => (0x13, 0),
                1 => (0x12, i % 2),
                2 => (0x14, pick(&mut r, &random_flags)),
                3 => (0x15, pick(&mut r, &random_flags)),
                5 | 6 => (0, 0),
                _ => (pick(&mut r, &random_layers), pick(&mut r, &random_flags)),
            };
            let attr = if clean { 0.0 } else { pick(&mut r, &attrs) };
            let sub = pick(&mut r, &subs);
            let rand = pick(&mut r, &rands);
            let turn = pick(&mut r, &turns);
            let collide = pick(&mut r, &collides);
            put32(c, SCRIPT + K_SUB * 0x40 + 4 + 4 * i, sub);
            put32(c, SCRIPT + K_LAYER * 0x40 + 4 + 4 * i, layer);
            put32(c, SCRIPT + K_FLAGS * 0x40 + 4 + 4 * i, flag);
            put32(c, SCRIPT + K_RAND * 0x40 + 4 + 4 * i, rand);
            put32(c, SCRIPT + K_ATTR * 0x40 + 4 + 4 * i, attr.to_bits());
            put32(c, SCRIPT + K_TURN * 0x40 + 4 + 4 * i, turn);
            put32(c, SCRIPT + K_COLLIDE * 0x40 + 4 + 4 * i, collide);
        }
        // Every other block of 48 seeds (every mode, axis and sign both ways): the state's
        // `_vb$6cRider` word is a live typed word with wrong bytes behind it (after every raw
        // write), so a raw read of it fails the test.
        if (seed / 48) % 2 == 1 {
            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, THIS + STATE_RIDER);
        }
    }

    /// Whether the run uses every seed (the coverage checks need them).
    fn full_run() -> bool {
        matches!(
            std::env::var("SSX3_DIFF_SEEDS").as_deref(),
            Err(_) | Ok("all")
        )
    }

    /// `PostUpdate`: the reach below and above half a unit, a vn of either sign, the resetting
    /// material and surface, the penetration push, a surface with and without a record, the
    /// bounce limit, the handler with and without an object, the layer queries 0x14/0x15/0x13/
    /// 0x12 with every flag answer, the flipped board along each axis in both signs with the
    /// random draw fast and slow, the lean animations, a wipeout and no wipeout, the sub states
    /// 5/0xc/2/1/other, the trick states, the turn around, the hard landing and the wall push
    /// with and without a hit. With every seed the run asserts that the callees behind each
    /// branch (and every animation id) were reached; nothing is known to be unreachable.
    #[test]
    fn rider_air_state_post_update_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(
            ssx3_ee::s01::f_00139c88__generated,
            a_rider_air_state_post_update,
            SEEDS,
            &setup,
            fakes::kernel_map,
            &[],
        );
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for anim in [
                0x169u32, 0x162, 0x163, 0x15e, 0x15f, 0x160, 0x161, 0x164, 0x165, 0x15c, 0x15d,
            ] {
                assert!(
                    h.contains(&(0x0010_eb30, anim)),
                    "wipeout {anim:#x} not reached"
                );
            }
            for (target, a1) in [
                (0x0031_28e8u32, 0x1au32),
                (0x0031_28e8, 0x22),
                (0x0011_fec8, 0xd),
                (0x0011_fec8, 1),
                (0x0011_fec8, 0),
            ] {
                assert!(
                    h.contains(&(target, a1)),
                    "{target:#x}({a1:#x}) not reached"
                );
            }
            for target in [
                0x0011_6120u32,
                0x0010_6538,
                0x0010_e910,
                0x0013_a8f8,
                0x0013_a968,
                0x0011_5640,
                0x0011_4cc0,
                0x0031_7810,
                0x0010_5398,
                0x0013_aa48,
            ] {
                assert!(h.iter().any(|k| k.0 == target), "{target:#x} not reached");
            }
        });
    }

    /// `LoadState`: the interface's slot 2 at a random `this` delta, answered by the oracle's
    /// fake.
    #[test]
    fn rider_handplant_state_load_state_boundary() {
        const IFACE: u32 = DATA + 0x1_5000;
        const IVT: u32 = DATA + 0x1_5100;
        fakes::boundary_mapped(
            ssx3_ee::s01::f_001399a8__generated,
            a_rider_handplant_state_load_state,
            60,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0002_0000_0000 ^ 0x13_99a8, 0);
                c.pc = 0x0013_99a8;
                put32(c, IFACE, IVT);
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(IVT + 0x10, delta as u16);
                arm(c);
                put32(c, IVT + 0x14, LOAD_METHOD);
                let state = DATA + 0x1_5200 + (r.next_u32() & 0xff0);
                hold_live::<HandplantMotion>(c, state);
                c.g[A0][0] = sx(state);
                c.g[A1][0] = sx(IFACE);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `Exit`: nothing but the return (a leaf: no calls, so the oracle's call floor is off).
    #[test]
    fn rider_air_state_exit_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s01::f_00139a18__generated,
            a_rider_air_state_exit,
            20,
            &|c, seed| {
                let _ = fakes::machine(c, seed, 0x5e07_0002_0000_0000 ^ 0x13_9a18, 0);
                c.pc = 0x0013_9a18;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
