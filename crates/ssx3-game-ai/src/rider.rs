//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-1`): `Rider_PlaceAtStart`
//! (`cRider_putAtDropOffBC`) and `Rider_HandleWallRailContact` (`cRider_checkRailBodyCollisions`).
//!
//! The rider's fields go through the typed `Rider`; the records the register-level code still
//! reads stay in guest RAM at their layout, through the named offsets below. State only these functions use (the rail axis, the push-out vectors, the distances) is
//! Rust values. Callees that are still register-level are `gcall`s by address, with every
//! argument register the old body left set for them; the floats they read (`f12`) are set where
//! the old body set them. The buffers they fill or read (the contact record, the rail record, the
//! impact record, the push-out vectors, the start position and direction) are lent guest memory
//! ([`ssx3_game_base::scratch::lend`]) for the time of the calls that take them.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] and the VU0 macro code (vector add, subtract,
//! scale by a register, the four-lane dot product built from `adda`/`madda`/`madd` with
//! `vf6.x = 1`, `sqrt`, `rsqrt` and `div` into Q) through [`VuF32`], lane by lane, in the old
//! instruction order. All four lanes of every vector take part (`w` too), exactly as the old
//! body's `xyzw` operations did.
//!
//! Not reproduced on purpose: cycle charges, event delivery, the old frame's callee-saved
//! register and FPR saves, VU0 register/accumulator/Q leftovers, FCC leftovers, scratch values
//! left in registers, and the argument registers the old body left stale for callees that do not
//! read them. The three words of the impact record (`+0x34..+0x3f`) that the old body never wrote
//! (stack garbage) are zeroed. Kernel services: none.

use crate::abi::{arg, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{BoneRecord, skel_bone};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_intersect::worldsphtree_8::overlap_list_find_nearest_rail_at;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Rider_Place(Rider*, Vec4* pos, Vec4* dir, int type)`, the snap radius in `f12`.
const PLACE: u32 = 0x0011_d660;
/// `int OverlapList_FindNearestRail(list, bone, Contact* out, int mask)`, the reach in `f12`:
/// called through its value core (the board bone by value); the tests drop the old body's call.
#[cfg(test)]
const OVERLAP_LIST_FIND_NEAREST_RAIL: u32 = 0x0033_4680;
/// `int Rider_FindRail(Rider*, RailRecord* out)`.
const FIND_RAIL: u32 = 0x0010_8a48;
/// `int Rider_IsOnGround(Rider*)`.
const IS_ON_GROUND: u32 = 0x0012_31a8;
/// `void Rider_DeflectAlongWall(Rider*, Contact*, int mesh)`.
const DEFLECT_ALONG_WALL: u32 = 0x0010_65b0;
/// `void Rider_BuildWorldMatrix(Rider*)`.
const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
/// `void Rider_HandleImpact(Rider*, CollideInfo*, int mesh)`.
const HANDLE_IMPACT: u32 = 0x0010_5d98;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// A bone's orientation quaternion (x, y, z, w) at `+0x10..+0x1c`.
#[cfg(test)]
const BONE_QUAT: u32 = 0x10;

/// The start marker (`sPathEntry`): position at `+8` (x, y, z), direction at `+0x14`.
const MARKER_POS: u32 = 0x8;
const MARKER_DIR: u32 = 0x14;
/// The marker table and type `Rider_PlaceAtStart` asks for.
const MARKER_TABLE: u32 = 0x004d_33a0;
const MARKER_TYPE: u32 = 2;
/// The type `Rider_PlaceAtStart` places with.
const PLACE_TYPE_START: u32 = 0x11f;

/// The contact record (`tIntersectInfo`, 0x80 bytes) `OverlapList_FindNearestRail` fills: the
/// contact position, the normal, the surface velocity, the mesh index and the instance record.
const CONTACT_POS: u32 = 0x00;
const CONTACT_NORMAL: u32 = 0x10;
const CONTACT_VEL: u32 = 0x20;
const CONTACT_MESH: u32 = 0x4c;
const CONTACT_INST: u32 = 0x50;
/// The instance record's owner object (`+0xc`) and the owner's method table (`+0xc` again).
const INST_OWNER: u32 = 0xc;
const OWNER_VTABLE: u32 = 0xc;
/// The owner's method table: slot `{ i16 delta; i16; fn }` told of the contact, and told of the
/// per-frame push-out.
const VT_CONTACT: u32 = 0x150;
const VT_PUSH: u32 = 0x158;
/// The world singleton (`gp - 0x848`) and its int word (`+0x10`) the push-out is scaled by
/// (converted with `cvt.s.w`).
const GP_WORLD: u32 = 0x848;
const WORLD_RATE_WORD: u32 = 0x10;

/// `.lit4` words (`gp`-relative): the speed under which the rider is "not moving" (0.001), the
/// factor of the moving-away test (-0.2), the length under which the push-out direction is the
/// contact normal (0.001) and the minimum push-out speed added (55.5555..).
const LIT_SLOW_SPEED: u32 = 0x7ea4;
const LIT_AWAY_FACTOR: u32 = 0x7ea0;
const LIT_SHORT_PUSH: u32 = 0x7e9c;
const LIT_PUSH_SPEED: u32 = 0x7e98;
/// The snap radius `Rider_PlaceAtStart` places with (2999.94).
const LIT_START_SNAP: u32 = 0x798c;

/// How far (in world units) the rail search reaches (300.0; the core leaves it in `f12`).
const RAIL_REACH: FpuF32 = FpuF32(0x4396_0000);
/// The clamp of the distance along the board axis, and the distance under which the rider is
/// pushed out: 50.0.
const FIFTY: FpuF32 = FpuF32(0x4248_0000);
const MINUS_FIFTY: FpuF32 = FpuF32(0xc248_0000);
/// -1.0.
const MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);
/// The main state `Rider_GetMainState` answers while grinding.
const STATE_GRINDING: u32 = 4;

/// The buffers `Rider_HandleWallRailContact` lends: the contact record
/// `OverlapList_FindNearestRail` fills (0x80 bytes, for the whole contact handling), the rail
/// record `Rider_FindRail` fills (0x80 bytes) and the impact record `Rider_HandleImpact` reads
/// (0x40 bytes); the vector `Rider_Translate` reads and the push-out vector the owner's push slot
/// reads take 0x10 each.
const CONTACT_RECORD: u32 = 0x80;
const RAIL_RECORD: u32 = 0x80;
const IMPACT_RECORD: u32 = 0x40;
/// The impact record (`tCollideInfo`): position, direction of travel, push-out direction, and the
/// speed into the wall at `+0x30`.
const IMPACT_POS: u32 = 0x00;
const IMPACT_DIR: u32 = 0x10;
const IMPACT_PUSH_DIR: u32 = 0x20;
const IMPACT_SPEED: u32 = 0x30;
/// The block `Rider_PlaceAtStart` lends to `Rider_Place`: the direction (`+0`) and the position
/// (`+0x10`).
const START_BLOCK: u32 = 0x20;
const FR_START_DIR: u32 = 0x00;
const FR_START_POS: u32 = 0x10;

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

/// The sign-extended halfword at `a`, as a 32-bit value (a `this` adjustment).
fn rd16s(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A VU result as an FPU value (the bits move through `cfc2`/`qmfc2` and `mtc1`) and back.
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// The rider's velocity as VU lanes.
fn rider_velocity(c: &mut Cpu, r: u32) -> V4 {
    read_rider(c, r, |x| lanes(x.velocity))
}

fn set_rider_velocity(c: &mut Cpu, r: u32, v: V4) {
    with_rider(c, r, |x| x.velocity = floats(v));
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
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

/// `vmulx.xyzw` / `vmulq`: every lane times a scalar (the scalar's bits come from a GPR or Q).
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

/// `sqrt(dot(a, a))` through the VU's `sqrt` (the value that lands in Q).
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
}

/// `vrsqrt Q, vf0w, dot` and `vmulq`: the vector times `1 / sqrt(dot(a, a))`.
fn vnormalize(a: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(a, a));
    vscale(a, q)
}

/// Call the method in slot `slot` of the owner's table (`owner + 0xc`): `this = owner + delta`,
/// then `rest`.
fn owner_call(c: &mut Cpu, owner: u32, slot: u32, rest: &[u32]) -> R<u32> {
    let vt = rd32(c, owner.wrapping_add(OWNER_VTABLE));
    let delta = rd16s(c, vt.wrapping_add(slot));
    let func = rd32(c, vt.wrapping_add(slot + 4));
    let mut a = [0u32; 4];
    a[0] = owner.wrapping_add(delta);
    a[1..=rest.len()].copy_from_slice(rest);
    gcall(c, func, &a[..=rest.len()])
}

/// The owner of the instance record the contact hit (`contact.Inst->owner`), or 0.
fn contact_owner(c: &mut Cpu, contact: u32) -> u32 {
    let inst = rd32(c, contact.wrapping_add(CONTACT_INST));
    if inst == 0 {
        return 0;
    }
    rd32(c, inst.wrapping_add(INST_OWNER))
}

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_PlaceAtStart. -----------------------------------------------------------------------

/// `void Rider_PlaceAtStart(Rider* self)` (0x11dd98, `cRider_putAtDropOffBC`): look up the start
/// marker of the rider's id, build its position `(m+8, m+0xc, m+0x10, 1)` and direction
/// `(m+0x14, m+0x18, m+0x1c, 0)`, move the position along the direction by the start-pose angle
/// (`Rider_GetStartPoseAngle`) and place the rider with type 0x11f and the 2999.94 snap radius.
/// The marker is not checked for null (as before: a null marker reads the words at 8..0x1c).
pub fn rider_place_at_start(c: &mut Cpu, this: u32) -> R<()> {
    let id = read_rider(c, this, |x| x.ai_index as u32);
    let marker = ssx3_game_path::pathsys::call_find_marker(c, MARKER_TABLE, MARKER_TYPE, id)?;
    let dir = [
        VuF32(rd32(c, marker.wrapping_add(MARKER_DIR))),
        VuF32(rd32(c, marker.wrapping_add(MARKER_DIR + 4))),
        VuF32(rd32(c, marker.wrapping_add(MARKER_DIR + 8))),
        VuF32::ZERO,
    ];
    let pos = [
        VuF32(rd32(c, marker.wrapping_add(MARKER_POS))),
        VuF32(rd32(c, marker.wrapping_add(MARKER_POS + 4))),
        VuF32(rd32(c, marker.wrapping_add(MARKER_POS + 8))),
        VuF32::ONE,
    ];
    crate::rider_24::call_rider_get_start_pose_angle(c, this)?;
    let angle = VuF32(c.f[0]);
    let pos = vadd(pos, vscale(dir, angle));
    let snap = lit(c, LIT_START_SNAP);
    lend(c, START_BLOCK, |c, buf| {
        wrq(c, buf + FR_START_DIR, dir);
        wrq(c, buf + FR_START_POS, pos);
        c.f[12] = snap.0;
        gcall(
            c,
            PLACE,
            [
                this,
                buf + FR_START_POS,
                buf + FR_START_DIR,
                PLACE_TYPE_START,
            ],
        )?;
        Ok(())
    })
}

fn a_rider_place_at_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_place_at_start(c, arg(c, 0));
    done_void(c, ra, r);
}

// --- Rider_HandleWallRailContact. ---------------------------------------------------------------

/// `bool Rider_HandleWallRailContact(Rider* r)` (0x106f78, `cRider_checkRailBodyCollisions`):
/// unless grinding already, look for a rail along the wall the board touches
/// (`OverlapList_FindNearestRail` from the board bone, reach 300). When the rider is slow or not
/// moving away from the contact, the contact is within 50 of the board axis and `Rider_FindRail`
/// finds no rail to jump on, the rider is pushed off: the contact normal is made to face the
/// velocity, the surface's owner is told, the rider is translated out when closer than 50, its
/// velocity loses the part into the wall (plus a margin), the owner is told the per-frame
/// push-out, the rider is deflected along the wall (when its main state is 0) and the impact is
/// handled. Returns whether the rider was pushed off.
pub fn rider_handle_wall_rail_contact(c: &mut Cpu, r: u32) -> R<u32> {
    let state = crate::rider_accessors::call_get_main_state(c, r)?;
    if state == STATE_GRINDING {
        return Ok(0);
    }
    lend(c, CONTACT_RECORD, |c, contact| {
        wall_rail_contact(c, r, contact)
    })
}

/// Bone `index`'s record of the skeleton object's bone array; a pointer in no live block or a
/// bone past the block halts.
fn bone_rec(c: &mut Cpu, skeleton: u32, index: u32) -> BoneRecord {
    match skel_bone(c, skeleton, index) {
        Some(r) => r,
        None => {
            (c.hooks.fatal)(
                c,
                0x0010_6f78,
                "Rider_HandleWallRailContact: skeleton array missing or bone past its block",
            );
            [0; 8]
        }
    }
}

/// A bone record's position quad.
fn bone_pos(rec: &BoneRecord) -> V4 {
    [VuF32(rec[0]), VuF32(rec[1]), VuF32(rec[2]), VuF32(rec[3])]
}

/// Everything after the grinding check (`contact` is the lent contact record).
fn wall_rail_contact(c: &mut Cpu, r: u32, contact: u32) -> R<u32> {
    let skeleton = read_rider(c, r, |x| x.anim_model);
    let index = read_rider(c, r, |x| x.bone_hips as u32);
    let rec = bone_rec(c, skeleton, index);

    // The board axis from the bone quaternion, in the order the compiler scheduled it:
    // (2 (qy qx - qw qz), 1 - 2 (qz qz + qx qx), 2 (qy qz + qw qx), 0).
    let qx = FpuF32(rec[4]);
    let qy = FpuF32(rec[5]);
    let qz = FpuF32(rec[6]);
    let qw = FpuF32(rec[7]);
    let xx = qx * qx;
    let zz = qz * qz;
    let yz = qy * qz;
    let wx = qw * qx;
    let zz_xx = zz + xx;
    let yx = qy * qx;
    let wz = qw * qz;
    let yz_wx = yz + wx;
    let two_zz_xx = zz_xx + zz_xx;
    let x = yx - wz;
    let z = yz_wx + yz_wx;
    let y = FpuF32::ONE - two_zz_xx;
    let x = x + x;
    let axis: V4 = [vu(x), vu(y), vu(z), VuF32::ZERO];

    // OverlapList_FindNearestRail(list, &bone.pos, &contact, 1), reach 300: the bone's position
    // by value (the core lends it to the rail searches; `f12` stays 300 after it).
    let list = read_rider(c, r, |x| x.overlap_list);
    let found =
        overlap_list_find_nearest_rail_at(c, sx(list), bone_pos(&rec), sx(contact), 1, RAIL_REACH)?;
    if found == 0 {
        return Ok(0);
    }

    let bone_at = bone_pos(&bone_rec(c, skeleton, index));
    let pos = rdq(c, contact + CONTACT_POS);
    let vel = rider_velocity(c, r);

    // A moving rider must not be moving away from the contact.
    let speed = fp(vlength(vel));
    let slow = lit(c, LIT_SLOW_SPEED);
    if slow.lt(speed) {
        let d = vsub(pos, bone_at);
        let away = lit(c, LIT_AWAY_FACTOR);
        let limit = speed * away;
        let along_vel = fp(vdot(d, vel));
        if along_vel.lt(limit) {
            return Ok(0);
        }
    }

    // The contact's distance along the board axis (clamped to +-50) and the vector from the
    // contact to that point of the rail; farther than 50 is no contact.
    let d = vsub(pos, bone_at);
    let along = fp(vdot(axis, d));
    let t = if MINUS_FIFTY.le(along) {
        along.min(FIFTY)
    } else {
        MINUS_FIFTY
    };
    let on_axis = vscale(axis, vu(t));
    let point = vadd(bone_at, on_axis);
    let to_point = vsub(point, pos);
    let distance = fp(vlength(to_point));
    if FIFTY.lt(distance) {
        return Ok(0);
    }

    // A rail to jump on wins.
    if lend(c, RAIL_RECORD, |c, rail| gcall(c, FIND_RAIL, [r, rail]))? != 0 {
        return Ok(0);
    }

    // Push the rider off the rail. The normal faces the velocity; `speed_in` is the speed
    // against the wall (|dot(vel, n)|).
    let mut normal = rdq(c, contact + CONTACT_NORMAL);
    let dot = fp(vdot(vel, normal));
    let mut speed_in = dot;
    if dot.lt(FpuF32::ZERO) {
        speed_in = -dot;
        normal = vscale(normal, vu(MINUS_ONE));
        wrq(c, contact + CONTACT_NORMAL, normal);
    }

    // contact.Inst->owner->contact(&contact)
    let owner = contact_owner(c, contact);
    if owner != 0 {
        owner_call(c, owner, VT_CONTACT, &[contact, owner])?;
    }

    // The impact record: the contact point (as the owner left it), the direction of travel, the
    // speed against the wall, and (below) the push-out direction.
    let pos = rdq(c, contact + CONTACT_POS);
    let normal = rdq(c, contact + CONTACT_NORMAL);
    let vel_now = rider_velocity(c, r);
    let bone_at = bone_pos(&bone_rec(c, skeleton, index));
    let impact_dir = vnormalize(vel_now);

    // The push-out direction: from the contact to the bone, without its part along the normal,
    // (flattened onto the ground plane when on the ground), normalised (the normal when too
    // short).
    let to_bone = vsub(bone_at, pos);
    let along_normal = vscale(normal, vdot(to_bone, normal));
    let mut push = vsub(to_bone, along_normal);
    if gcall(c, IS_ON_GROUND, [r])? != 0 {
        let up = read_rider(c, r, |x| lanes(x.ground_normal));
        let along_up = vscale(up, vdot(push, up));
        push = vsub(push, along_up);
    }
    let length = fp(vlength(push));
    let short = lit(c, LIT_SHORT_PUSH);
    if length.lt(short) {
        push = normal;
    } else {
        let inverse = VuF32::div(VuF32::ONE, vu(length));
        push = vscale(push, inverse);
    }

    // Closer than 50 along the push-out direction: translate out to 50.
    let inside = fp(vdot(to_point, push));
    if inside.lt(FIFTY) {
        let shift = vscale(push, vu(FIFTY - inside));
        lend(c, 0x10, |c, at| {
            wrq(c, at, shift);
            crate::rider_motion::call_translate(c, r, at)
        })?;
    }

    // The velocity loses its relative part into the wall (plus a margin); the owner is told the
    // per-frame change scaled by the world's rate word.
    let old_vel = rider_velocity(c, r);
    let surface_vel = rdq(c, contact + CONTACT_VEL);
    let relative = vsub(surface_vel, old_vel);
    let margin = lit(c, LIT_PUSH_SPEED);
    let into = fp(vdot(push, relative)).max(FpuF32::ZERO) + margin;
    let kick = vscale(push, vu(into));
    let current = rider_velocity(c, r);
    set_rider_velocity(c, r, vadd(current, kick));
    let new_vel = rider_velocity(c, r);
    let change = vsub(old_vel, new_vel);
    let gp = c.g[GP][0] as u32;
    let world = rd32(c, gp.wrapping_sub(GP_WORLD));
    let rate = FpuF32::from_i32(rd32(c, world.wrapping_add(WORLD_RATE_WORD)) as i32);
    let push_out = vscale(change, vu(rate));
    let owner = contact_owner(c, contact);
    if owner != 0 {
        lend(c, 0x10, |c, at| {
            wrq(c, at, push_out);
            owner_call(c, owner, VT_PUSH, &[contact, at, owner])
        })?;
    }

    // Not grinding: deflect along the wall (with the push-out direction as the normal) and
    // rebuild the matrix.
    let state = crate::rider_accessors::call_get_main_state(c, r)?;
    if state == 0 {
        let mesh = rd32(c, contact + CONTACT_MESH);
        wrq(c, contact + CONTACT_NORMAL, push);
        gcall(c, DEFLECT_ALONG_WALL, [r, contact, mesh])?;
        gcall(c, BUILD_WORLD_MATRIX, [r])?;
    }
    let mesh = rd32(c, contact + CONTACT_MESH);
    lend(c, IMPACT_RECORD, |c, impact| {
        wrq(c, impact + IMPACT_POS, pos);
        wrq(c, impact + IMPACT_DIR, impact_dir);
        wrq(c, impact + IMPACT_PUSH_DIR, push);
        wrf(c, impact + IMPACT_SPEED, speed_in);
        wr32(c, impact + IMPACT_SPEED + 4, 0);
        wr32(c, impact + IMPACT_SPEED + 8, 0);
        wr32(c, impact + IMPACT_SPEED + 12, 0);
        gcall(c, HANDLE_IMPACT, [r, impact, mesh])
    })?;
    Ok(1)
}

fn a_rider_handle_wall_rail_contact(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_handle_wall_rail_contact(c, arg(c, 0));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_HandleWallRailContact called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_handle_wall_rail_contact(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00106f78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_handle_wall_rail_contact)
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
        let r = rider_handle_wall_rail_contact(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_PlaceAtStart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_place_at_start(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011dd98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_place_at_start)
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
        let r = rider_place_at_start(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_dd98, a_rider_place_at_start, "Rider_PlaceAtStart"),
    (
        0x0010_6f78,
        a_rider_handle_wall_rail_contact,
        "Rider_HandleWallRailContact",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    const SKEL_BONES: u32 = 0x2c;
    const R_START_ID: u32 = 0x86c;
    const R_VELOCITY: u32 = 0x1e0;
    const R_UP: u32 = 0x370;
    const R_SKELETON: u32 = 0x780;
    const R_RAIL_BONE: u32 = 0x89c;
    const R_OVERLAP_LIST: u32 = 0x860;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6030;
    const MAGIC: u32 = 0x5e07_0003;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    /// The marker, the rider, the skeleton and its bones, the overlap list, the instance record,
    /// its owner, the owner's method table, the world singleton, the contact the fake rail search
    /// hands out.
    const MARKER: u32 = DATA + 0x10000;
    const THIS: u32 = DATA + 0x11000;
    const SKEL: u32 = DATA + 0x12800;
    const BONES: u32 = DATA + 0x13000;
    /// The overlap list (`OverlapList`, 0xa14 bytes) and its one rail modifier record.
    const OVERLAP: u32 = DATA + 0x16000;
    const RAIL_OBJ: u32 = DATA + 0x17000;
    const INST: u32 = DATA + 0x14000;
    const OWNER: u32 = DATA + 0x14100;
    const VT: u32 = DATA + 0x14200;
    const WORLD: u32 = DATA + 0x14300;
    const CSRC: u32 = DATA + 0x14400;
    /// The answers and counters of the fakes.
    const FX: u32 = DATA + 0x15000;
    /// Two answers of `Rider_GetMainState` (first and later calls).
    const FX_MAIN: u32 = FX;
    const FX_MAIN_COUNT: u32 = FX + 8;
    const FX_FOUND: u32 = FX + 0xc;
    const FX_RAIL: u32 = FX + 0x10;
    const FX_GROUND: u32 = FX + 0x14;
    const FX_ANGLE: u32 = FX + 0x18;
    const FX_MARKER: u32 = FX + 0x1c;
    const FX_PERTURB: u32 = FX + 0x20;
    /// The record the fakes write what they were handed to (and its next-free pointer).
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x37fe0;
    /// The functions the owner's method table points at (two real functions with gated fakes).
    const SLOT_CONTACT_FN: u32 = 0x0011_d640;
    const SLOT_PUSH_FN: u32 = 0x0011_fee8;
    /// `RailModifier_FindClosestPoint(data, box, box, pos, mask, &count, &dist, out)`, what the
    /// real rail search calls for a rail modifier record; the overlap list's typed table (count
    /// and records) and a record's type and data words.
    const RAIL_SEARCH: u32 = 0x0035_c698;
    const LIST_TYPED_COUNT: u32 = 0x210;
    const LIST_TYPED: u32 = 0x214;
    const OBJ_TYPE: u32 = 0x08;
    const OBJ_DATA: u32 = 0x0c;
    /// What the rail search's position lane is compared as: the old body hands on the bone's
    /// address, the value core a copy in its frame; the fake journals the four words.
    const POS_MARK: u64 = 0x0b0e;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn putq(c: &mut Cpu, a: u32, q: [u32; 4]) {
        for (i, w) in q.iter().enumerate() {
            c.bus.write32(a + 4 * i as u32, *w);
        }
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

    fn copy_mem(c: &mut Cpu, from: u32, to: u32, len: u32) {
        for i in 0..len / 4 {
            let w = c.bus.read32(from + 4 * i);
            c.bus.write32(to + 4 * i, w);
        }
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name));
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate
            /// for this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        // The start marker lookup: the fixture's marker (or null).
        fake_find_marker s07 OVERRIDE_0026B5E0 f_0026b5e0__generated |c| {
            c.bus.read32(FX_MARKER)
        }
        // The start pose angle: a float from the fixture in f0.
        fake_pose_angle s00 OVERRIDE_00115B08 f_00115b08__generated |c| {
            c.f[0] = c.bus.read32(FX_ANGLE);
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
        // Rider_GetMainState: the first and second answers of the fixture.
        fake_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let n = c.bus.read32(FX_MAIN_COUNT);
            c.bus.write32(FX_MAIN_COUNT, n + 1);
            c.bus.read32(FX_MAIN + 4 * n.min(1))
        }
        // The rail modifier's closest point (what the real rail search asks the fixture's one
        // record): fills the contact buffer from the fixture's contact, sets the count and
        // records the position it was handed.
        fake_rail_search s11 OVERRIDE_0035C698 f_0035c698__generated |c| {
            let (pos, count_at, out) = (reg32(c, A3), reg32(c, T1), reg32(c, T3));
            rec_mem(c, pos, 0x10);
            copy_mem(c, CSRC, out, 0x80);
            let found = c.bus.read32(FX_FOUND);
            put32(c, count_at, found);
            0
        }
        fake_find_rail s00 OVERRIDE_00108A48 f_00108a48__generated |c| {
            c.bus.read32(FX_RAIL)
        }
        fake_on_ground s00 OVERRIDE_001231A8 f_001231a8__generated |c| {
            c.bus.read32(FX_GROUND)
        }
        // Rider_Translate: records the vector.
        fake_translate s00 OVERRIDE_00106538 f_00106538__generated |c| {
            let v = reg32(c, A1);
            rec_mem(c, v, 0x10);
            0
        }
        // Rider_DeflectAlongWall: records the contact normal.
        fake_deflect s00 OVERRIDE_001065B0 f_001065b0__generated |c| {
            let k = reg32(c, A1);
            rec_mem(c, k + CONTACT_NORMAL, 0x10);
            0
        }
        fake_build_matrix s00 OVERRIDE_0011E098 f_0011e098__generated |c| {
            let _ = &c;
            0
        }
        // Rider_HandleImpact: records the impact record (without its unwritten tail).
        fake_handle_impact s00 OVERRIDE_00105D98 f_00105d98__generated |c| {
            let i = reg32(c, A1);
            rec_mem(c, i, 0x34);
            0
        }
        // The owner's contact method: records the contact and (when the fixture says so) moves
        // the contact point and normal, as an owner may.
        fake_owner_contact s00 OVERRIDE_0011D640 f_0011d640__generated |c| {
            let k = reg32(c, A1);
            rec_mem(c, k, 0x80);
            if c.bus.read32(FX_PERTURB) != 0 {
                put32(c, k + CONTACT_POS, 0x40f0_0000);
                put32(c, k + CONTACT_NORMAL + 4, 0xbe80_0000);
            }
            0
        }
        // The owner's push method: records the push-out vector.
        fake_owner_push s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let v = reg32(c, A2);
            rec_mem(c, v, 0x10);
            0
        }
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RES, v);
    }

    fn new_place(c: &mut Cpu) {
        a_rider_place_at_start(c);
    }

    fn new_wall(c: &mut Cpu) {
        a_rider_handle_wall_rail_contact(c);
        store_v0(c);
    }

    /// The old body's `OverlapList_FindNearestRail` runs the real port and is not compared (the
    /// typed body calls its value core); the rail search's position lane is compared through
    /// the words the fake journals.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            OVERLAP_LIST_FIND_NEAREST_RAIL => fakes::Map::Drop(0),
            RAIL_SEARCH => {
                let mut m = *r;
                m[4] = POS_MARK;
                fakes::Map::As(m)
            }
            _ => fakes::kernel_map(c, r),
        }
    }

    fn run(typed: fn(&mut Cpu), salt: u64, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0003_0000 ^ salt, 0);
                elf_image(c);
                arm(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// A random float in `[-range, range)` (bits).
    fn rf(r: &mut Rng, range: f32) -> u32 {
        r.f32(range)
    }

    /// A random quadword whose `w` lane is zero, one, a small value or an edge float.
    fn quad(r: &mut Rng, range: f32) -> [u32; 4] {
        let w = match r.next_u32() % 4 {
            0 => 0,
            1 => 0x3f80_0000,
            2 => rf(r, 2.0),
            _ => r.edge_f32(),
        };
        [rf(r, range), rf(r, range), rf(r, range), w]
    }

    /// `Rider_PlaceAtStart`: a marker with edge floats (null for some seeds: the words at
    /// 8..0x1c of address 0), the pose angle an edge float, zero or a random one, and the start
    /// id random. The function has one path; the fakes record the position and direction handed
    /// to the placement (so the add of the scaled direction is compared) and the snap radius.
    #[test]
    fn rider_place_at_start_boundary() {
        run(new_place, 0x11dd98, 200, &|c, r, seed| {
            c.pc = 0x0011_dd98;
            for i in 0..8 {
                let w = r.edge_f32();
                put32(c, MARKER + 4 * i, w);
            }
            put32(c, FX_MARKER, if seed % 6 == 0 { 0 } else { MARKER });
            let angle = match seed % 4 {
                0 => r.edge_f32(),
                1 => 0,
                _ => rf(r, 50.0),
            };
            put32(c, FX_ANGLE, angle);
            put32(c, THIS + R_START_ID, r.next_u32());
            c.g[A0][0] = sx(THIS);
        });
    }

    /// The unit-length normals of the "push-out vector is zero" fixtures.
    const UNIT_Y: [u32; 4] = [0, 0x3f80_0000, 0, 0];
    const UNIT_MINUS_Y: [u32; 4] = [0, 0xbf80_0000, 0, 0];

    /// `Rider_HandleWallRailContact`. By seed: grinding on entry (1 in 9); no rail found (1 in
    /// 8); a still rider (velocity zero, 1 in 6) or a moving one (moving away or not: random
    /// geometry); the contact near (scale 3, 20) or far (80) from the board axis; a rail to jump
    /// on (1 in 5); the normal facing against or along the velocity (random); no instance, an
    /// instance without owner, or an owner (told twice; the first method may move the contact
    /// point and normal); on the ground or not; a push-out direction that is zero (the normal is
    /// parallel to the contact-to-bone vector: 1 in 13) or not; inside 50 (translate) or not;
    /// main state 0 (deflect and rebuild) or not at the second look. Every `w` lane is zero, one,
    /// small or an edge float. Not reachable: a callee unwinding.
    #[test]
    fn rider_handle_wall_rail_contact_boundary() {
        run(new_wall, 0x106f78, 900, &|c, r, seed| {
            c.pc = 0x0010_6f78;
            // The rider.
            put32(c, THIS + R_SKELETON, SKEL);
            put32(c, SKEL + SKEL_BONES, BONES);
            c.note_block(BONES, 32 * 4);
            let idx = seed % 4;
            put32(c, THIS + R_RAIL_BONE, idx);
            put32(c, THIS + R_OVERLAP_LIST, OVERLAP);
            // The list: one rail modifier record (the real rail search asks it).
            put32(c, OVERLAP + LIST_TYPED_COUNT, 1);
            put32(c, OVERLAP + LIST_TYPED, RAIL_OBJ);
            put32(c, RAIL_OBJ + OBJ_TYPE, 2);
            put32(c, RAIL_OBJ + OBJ_DATA, 0x0da7_a5e7);
            let scale = [3.0f32, 20.0, 80.0][(seed / 6 % 3) as usize];
            let parallel = seed % 13 == 0;
            let edge = seed % 17 == 0;
            // The contact (what the rail search hands out).
            let pos = quad(r, scale);
            let mut normal = quad(r, 1.0);
            normal[3] = 0;
            if parallel {
                normal = if seed % 2 == 0 { UNIT_Y } else { UNIT_MINUS_Y };
            }
            putq(c, CSRC, pos);
            putq(c, CSRC + CONTACT_NORMAL, normal);
            let svel = quad(r, 5.0);
            putq(c, CSRC + CONTACT_VEL, svel);
            for i in 0x12..0x20 {
                let w = r.next_u32();
                put32(c, CSRC + 4 * i, w);
            }
            put32(c, CSRC + CONTACT_MESH, r.next_u32());
            let inst_mode = seed / 4 % 4;
            put32(
                c,
                CSRC + CONTACT_INST,
                if inst_mode == 0 { 0 } else { INST },
            );
            put32(c, INST + INST_OWNER, if inst_mode == 1 { 0 } else { OWNER });
            put32(c, OWNER + OWNER_VTABLE, VT);
            for (slot, f) in [(VT_CONTACT, SLOT_CONTACT_FN), (VT_PUSH, SLOT_PUSH_FN)] {
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(VT + slot, delta as u16);
                put32(c, VT + slot + 4, f);
            }
            // The bones: the board bone's position and orientation.
            for b in 0..4u32 {
                let at = BONES + 32 * b;
                let mut bp = quad(r, scale);
                if parallel && b == idx {
                    // The bone straight above/below the contact along the normal.
                    let t = rf(r, 30.0);
                    bp = [pos[0], t, pos[2], pos[3]];
                }
                putq(c, at, bp);
                let q = quad(r, 1.0);
                putq(c, at + BONE_QUAT, q);
            }
            // Velocity and up.
            let vel = if seed % 6 == 0 {
                [0, 0, 0, 0]
            } else if edge {
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()]
            } else {
                quad(r, 10.0)
            };
            putq(c, THIS + R_VELOCITY, vel);
            let up = quad(r, 1.0);
            putq(c, THIS + R_UP, up);
            // The world singleton.
            put32(c, GAME_GP - GP_WORLD, WORLD);
            put32(c, WORLD + WORLD_RATE_WORD, r.next_u32() % 200);
            // The fakes' answers.
            put32(c, FX_MAIN, if seed % 9 == 0 { 4 } else { seed % 3 });
            put32(
                c,
                FX_MAIN + 4,
                if seed / 5 % 3 == 0 { 0 } else { 1 + seed % 2 },
            );
            put32(
                c,
                FX_FOUND,
                if seed % 8 == 1 { 0 } else { 0x3f80_0000 | seed },
            );
            put32(c, FX_RAIL, (seed % 5 == 2) as u32);
            put32(c, FX_GROUND, (seed / 3 % 2) as u32);
            put32(c, FX_PERTURB, (seed / 7 % 2 == 0 && !parallel) as u32);
            c.g[A0][0] = sx(THIS);
            // Odd seeds: the skeleton is typed (after every raw write).
            if seed % 2 == 1 {
                c.array::<ssx3_game_animation::animmodel::SkelPoses>(BONES)
                    .expect("the fixture's skeleton block");
            }
        });
    }
}
