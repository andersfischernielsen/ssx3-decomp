//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-3`): `Rider_FindWallContact`
//! (`cRider_objectIntersect`) and `Rider_HandleWallCollision` (`cRider_checkObjectCollisions`).
//!
//! The rider is read and changed through the typed `Rider`; the contact records
//! (`tIntersectInfo`, 0x80 bytes), the surface records and the rider's saved contact and impact
//! record (`CollideIntersectInfo` / `CollideInfo`, which the typed rider leaves in guest RAM) stay
//! in guest RAM at their layout, through the named offsets below. State only these functions use (the sums, the push-out vectors, the
//! best-contact bookkeeping) is Rust values. Callees that are still register-level are `gcall`s by
//! address with every argument register the old body left set for them (the owner's contact
//! method gets the owner in `a2`; the bounce and the sound call get the surface in `a1` / `a2`).
//! The buffers they fill or read (the 64 contacts, the collision hull, the contact and the impact
//! record) are lent guest memory (`scratch::lend`).
//!
//! Floats: FPU arithmetic and compares go through [`FpuF32`], the VU0 macro code (vector add,
//! subtract, scale by a register, the four-lane dot product, `sqrt`, `rsqrt` and `div` into Q)
//! through [`VuF32`], lane by lane in the old instruction order; all four lanes (`w` too) take
//! part, as in the old body.
//!
//! Not reproduced on purpose: cycle charges, event delivery in the loops, the old frames'
//! callee-saved register and FPR saves, VU0 register/accumulator/Q leftovers, FCC leftovers,
//! scratch values left in registers and argument registers a callee does not read. The three
//! words of the impact record (`+0x34..+0x3f`) the old body never wrote (stack garbage) are
//! zeroed. Kernel services: none.

use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{RAILSLIDE_MOTION, read_railslide_motion};
use ssx3_game_base::race::{read_rider, read_sphere_tree, with_rider};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `void Rider_BounceOffWall(Rider*, Surface*, ImpactRecord*, Contact*)`, the depth in `f12`.
const BOUNCE_OFF_WALL: u32 = 0x0010_57b8;
/// `int OverlapList_CollideObjects(list, CollHull*, Contact* out, int max, int flags)`.
const OVERLAP_LIST_COLLIDE_OBJECTS: u32 = 0x0033_4458;
/// `void SSXAudioSystem_PlayWallHitSound(audio, Rider*, Surface*, int material)`.
const PLAY_WALL_HIT_SOUND: u32 = 0x0029_6088;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The wall-id list (`visited_ids`) holds 64 words; the terminator of a full list lands just past
/// it (`+0x6b8`, bytes the typed rider does not name).
const WALL_IDS_LEN: u32 = 64;
const R_WALL_IDS_END: u32 = 0x6b8;
/// The rider's `ground_normal`, which callers pass as the ground-normal argument.
const R_GROUND_NORMAL: u32 = 0x370;
/// The rider's saved wall contact (0x80 bytes) and saved impact record (0x40 bytes).
const R_SAVED_CONTACT: u32 = 0x9e0;
const R_SAVED_IMPACT: u32 = 0xa60;

/// The collision hull's method table (`+0x50`) and its height slot (`{ i16 delta; i16; fn }`).
const HULL_VTABLE: u32 = 0x50;
const HULL_VT_HEIGHT: u32 = 0x18;

/// The contact record (`tIntersectInfo`, 0x80 bytes).
const CONTACT_SIZE: u32 = 0x80;
const CONTACT_POS: u32 = 0x00;
const CONTACT_NORMAL: u32 = 0x10;
const CONTACT_VEL: u32 = 0x20;
const CONTACT_DEPTH: u32 = 0x40;
const CONTACT_SURFACE: u32 = 0x50;
const CONTACT_INSTANCE: u32 = 0x54;
const CONTACT_MATERIAL: u32 = 0x5c;
/// The surface record: flags (`0x2000`: no hit sound, no saved contact), the surface id, the
/// owner object (`+0xc`) and the material table (`+0x88`).
const SURF_FLAGS: u32 = 0x08;
const SURF_OWNER: u32 = 0x0c;
const SURF_ID: u32 = 0x78;
const SURF_MATERIALS: u32 = 0x88;
const SURF_NO_HIT: u32 = 0x2000;
/// The material table: 12-byte records from `+0x10`: the wall factor (a float, 0 = no wall) and
/// the grip, then the flags halfword at `+8` (1: wall and bouncy, 2: remember the contact).
const MAT_BASE: u32 = 0x10;
const MAT_STRIDE: u32 = 12;
const MAT_FACTOR: u32 = 0;
const MAT_FLAGS: u32 = 8;
const MAT_WALL: u64 = 1;
const MAT_REMEMBER: u64 = 2;
/// The instance record's order word (`+0x150`).
const INST_ORDER: u32 = 0x150;
/// The owner object's method table (`+0xc`) and the slot told of the contact.
const OWNER_VTABLE: u32 = 0xc;
const VT_CONTACT: u32 = 0x150;

/// The most contacts the hull collision hands back.
const MAX_CONTACTS: u32 = 64;
/// The start of the normal sum (a vector in `.rodata`).
const NORMAL_SUM_START: u32 = 0x004f_f120;
/// The camera trigger manager singleton.
const CAMERA_TRIGGER_MAN: u32 = 0x004c_5830;
/// The audio system pointer (`gp + 0x410`).
const GP_AUDIO: u32 = 0x410;

/// `.lit4` words (`gp`-relative): the length under which the flattened push-out normal is the
/// ground normal (0.001), and the length under which the sum of wall normals is not used.
const LIT_SHORT_NORMAL: u32 = 0x7f34;
const LIT_SHORT_SUM: u32 = 0x7f38;

/// -1.0.
const MINUS_ONE: VuF32 = VuF32(0xbf80_0000);
/// The main state `Rider_GetMainState` answers while grinding, and the sub-state that skips the
/// whole wall collision.
const STATE_GRINDING: u32 = 4;
const SUB_STATE_SKIP: u32 = 9;

/// The guest memory `Rider_HandleWallCollision` lends: the contact (`+0`, 0x80 bytes), the impact
/// record (`+0x80`, 0x40 bytes) and the collision hull (`+0xc0`, 0x320 bytes).
const WALL_LENT: u32 = 0x3e0;
const FR_CONTACT: u32 = 0x00;
const FR_IMPACT: u32 = 0x80;
const FR_HULL: u32 = 0xc0;
/// The impact record: position, direction of travel, push-out direction (the contact normal),
/// and the speed into the wall at `+0x30`.
const IMPACT_SIZE: u32 = 0x40;
const IMPACT_POS: u32 = 0x00;
const IMPACT_DIR: u32 = 0x10;
const IMPACT_NORMAL: u32 = 0x20;
const IMPACT_SPEED: u32 = 0x30;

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

/// A VU result as an FPU value (the bits move through `cfc2`/`qmfc2` and `mtc1`).
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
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

/// `vmulx.xyzw` / `vmulq`: every lane times a scalar.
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

/// Copy `len` bytes (a multiple of 0x20) a pair of quadwords at a time (`lq`, `lq`, `sq`, `sq`).
fn copy_record(c: &mut Cpu, from: u32, to: u32, len: u32) {
    let mut off = 0;
    while off < len {
        let a = c.bus.read128(from.wrapping_add(off));
        let b = c.bus.read128(from.wrapping_add(off + 0x10));
        c.bus.write128(to.wrapping_add(off), a);
        c.bus.write128(to.wrapping_add(off + 0x10), b);
        off += 0x20;
    }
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

/// The material record of a contact: `surface->materials + material * 12 + 0x10`.
fn contact_material(c: &mut Cpu, contact: u32) -> u32 {
    let material = rd32(c, contact.wrapping_add(CONTACT_MATERIAL));
    let surface = rd32(c, contact.wrapping_add(CONTACT_SURFACE));
    let table = rd32(c, surface.wrapping_add(SURF_MATERIALS));
    table
        .wrapping_add(material.wrapping_mul(MAT_STRIDE))
        .wrapping_add(MAT_BASE)
}

/// The flags halfword of the contact's material.
fn material_flags(c: &mut Cpu, contact: u32) -> u64 {
    let m = contact_material(c, contact);
    c.lhu(m.wrapping_add(MAT_FLAGS))
}

/// Whether the contact is a real wall: a wall material whose factor is not zero.
fn is_wall(c: &mut Cpu, contact: u32) -> bool {
    let m = contact_material(c, contact);
    if c.lhu(m.wrapping_add(MAT_FLAGS)) & MAT_WALL == 0 {
        return false;
    }
    !rdf(c, m.wrapping_add(MAT_FACTOR)).eq_s(FpuF32::ZERO)
}

/// Whether the contact point lies behind the sphere tree's centre as seen along the contact
/// normal: `dot(pos - centre, normal) < 0`.
fn is_back(c: &mut Cpu, tree: u32, contact: u32) -> bool {
    let pos = rdq(c, contact.wrapping_add(CONTACT_POS));
    let centre = lanes(read_sphere_tree(c, tree, |x| x.bound_cen));
    let normal = rdq(c, contact.wrapping_add(CONTACT_NORMAL));
    let rel = vsub(pos, centre);
    fp(vdot(rel, normal)).lt(FpuF32::ZERO)
}

/// The tie-break between two contacts of equal depth: `a` comes before `b` by surface id, a
/// contact with a surface before one without, and two without by the order word of their
/// instance records (ids and orders compare as unsigned words).
fn before(c: &mut Cpu, a: u32, b: u32) -> bool {
    let a_surf = rd32(c, a.wrapping_add(CONTACT_SURFACE));
    let b_surf = rd32(c, b.wrapping_add(CONTACT_SURFACE));
    if a_surf != 0 {
        if b_surf == 0 {
            return true;
        }
        let ia = rd32(c, a_surf.wrapping_add(SURF_ID));
        let ib = rd32(c, b_surf.wrapping_add(SURF_ID));
        return ia < ib;
    }
    if b_surf != 0 {
        return false;
    }
    let inst_a = rd32(c, a.wrapping_add(CONTACT_INSTANCE));
    let inst_b = rd32(c, b.wrapping_add(CONTACT_INSTANCE));
    let oa = rd32(c, inst_a.wrapping_add(INST_ORDER));
    let ob = rd32(c, inst_b.wrapping_add(INST_ORDER));
    oa < ob
}

/// Finish a function that returns a float: put the result in `f0` and the caller's return
/// address back (nothing if a callee unwound).
fn done_f(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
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

// --- Rider_FindWallContact. --------------------------------------------------------------------

/// `float Rider_FindWallContact(Rider* r, CollHull* hull, Contact* out)` (0x104e70): collide the
/// hull with the rider's overlap list (up to 64 contacts). None: -1.0. Otherwise keep the
/// touched surfaces' ids in the rider's id list (`-1` terminated), pick the best contact (a real
/// wall beats a non-wall; then one behind the sphere tree's centre beats one in front; then the
/// depth closest to the hull's reference height; ties by surface id, or by instance order when
/// neither has a surface), copy it to `out`, replace its normal by the normalised sum of all
/// wall normals when there are several contacts and the sum is longer than the threshold, tell
/// the surface's owner, and return the picked contact's depth.
pub fn rider_find_wall_contact(c: &mut Cpu, r: u32, hull: u32, out: u32) -> R<FpuF32> {
    // The 64 contact records `OverlapList_CollideObjects` fills.
    lend(c, MAX_CONTACTS * CONTACT_SIZE, |c, buf| {
        find_wall_contact(c, r, hull, out, buf)
    })
}

fn find_wall_contact(c: &mut Cpu, r: u32, hull: u32, out: u32, buf: u32) -> R<FpuF32> {
    let list = read_rider(c, r, |x| x.overlap_list);
    c.g[T0][0] = 0;
    let n = gcall(
        c,
        OVERLAP_LIST_COLLIDE_OBJECTS,
        [list, hull, buf, MAX_CONTACTS],
    )? as i32;
    if n == 0 {
        return Ok(FpuF32(MINUS_ONE.0));
    }
    // The contacts after the first (none for a negative count).
    let count_n = if n > 0 { n as u32 } else { 0 };
    let contact = |i: u32| buf.wrapping_add(i.wrapping_mul(CONTACT_SIZE));

    // The first contact's surface starts the id list.
    let mut count = 0u32;
    let mut ids = [0u32; WALL_IDS_LEN as usize];
    let surf0 = rd32(c, contact(0).wrapping_add(CONTACT_SURFACE));
    if surf0 != 0 {
        let id = rd32(c, surf0.wrapping_add(SURF_ID));
        ids[0] = id;
        with_rider(c, r, |x| x.visited_ids[0] = id);
        count = 1;
    }

    // The hull's reference height: `hull->vt[0x18](hull)`.
    let vt = rd32(c, hull.wrapping_add(HULL_VTABLE));
    let delta = rd16s(c, vt.wrapping_add(HULL_VT_HEIGHT));
    let func = rd32(c, vt.wrapping_add(HULL_VT_HEIGHT + 4));
    gcall(c, func, [hull.wrapping_add(delta)])?;
    let height = FpuF32(c.f[0]);

    let tree = read_rider(c, r, |x| x.sphere_tree);
    let depth0 = rdf(c, contact(0).wrapping_add(CONTACT_DEPTH));
    let mut best = 0u32;
    let mut best_dist = (depth0 - height).abs();
    let mut best_wall = is_wall(c, contact(0));
    let mut best_back = is_back(c, tree, contact(0));

    for i in 1..count_n {
        let ci = contact(i);
        // Record the surface's id if it is new.
        let surf = rd32(c, ci.wrapping_add(CONTACT_SURFACE));
        if surf != 0 {
            let id = rd32(c, surf.wrapping_add(SURF_ID));
            if !ids[..count as usize].contains(&id) {
                ids[count as usize] = id;
                with_rider(c, r, |x| x.visited_ids[count as usize] = id);
                count += 1;
            }
        }
        let depth = rdf(c, ci.wrapping_add(CONTACT_DEPTH));
        let dist = (depth - height).abs();
        let wall = is_wall(c, ci);
        if wall && !best_wall {
            best = i;
            best_dist = dist;
            best_wall = true;
            continue;
        }
        if best_wall && !wall {
            continue;
        }
        let back = is_back(c, tree, ci);
        if back && !best_back {
            best = i;
            best_dist = dist;
            best_back = true;
            continue;
        }
        if best_back && !back {
            continue;
        }
        if dist.lt(best_dist) {
            best = i;
            best_dist = dist;
        } else if dist.eq_s(best_dist) {
            let best_at = contact(best);
            if before(c, ci, best_at) {
                best = i;
            }
        }
    }

    // *out = contacts[best]
    copy_record(c, contact(best), out, CONTACT_SIZE);

    // Several contacts: the normalised sum of the wall normals.
    if n >= 2 {
        let mut sum = rdq(c, NORMAL_SUM_START);
        for k in 0..count_n {
            let ck = contact(k);
            if is_wall(c, ck) {
                let normal = rdq(c, ck.wrapping_add(CONTACT_NORMAL));
                sum = vadd(sum, normal);
            }
        }
        let threshold = lit(c, LIT_SHORT_SUM);
        let length = vlength(sum);
        if threshold.lt(fp(length)) {
            let inverse = VuF32::div(VuF32::ONE, length);
            let unit = vscale(sum, inverse);
            wrq(c, out.wrapping_add(CONTACT_NORMAL), unit);
        }
    }

    // Terminate the id list; tell the surface's owner (`owner->vt[0x150](out)`).
    if count < WALL_IDS_LEN {
        with_rider(c, r, |x| x.visited_ids[count as usize] = u32::MAX);
    } else {
        wr32(c, r.wrapping_add(R_WALL_IDS_END), u32::MAX);
    }
    let surf = rd32(c, out.wrapping_add(CONTACT_SURFACE));
    if surf != 0 {
        let owner = rd32(c, surf.wrapping_add(SURF_OWNER));
        if owner != 0 {
            owner_call(c, owner, VT_CONTACT, &[out, owner])?;
        }
    }
    Ok(rdf(c, out.wrapping_add(CONTACT_DEPTH)))
}

fn a_rider_find_wall_contact(c: &mut Cpu) {
    adapt(c, e_rider_find_wall_contact)
}

fn e_rider_find_wall_contact(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rider_find_wall_contact(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

// --- Rider_HandleWallCollision. ----------------------------------------------------------------

/// `void Rider_HandleWallCollision(Rider* r, const Vec4* ground_normal)` (0x105398): unless the
/// rider's sub-state is 9, handle the rail contacts along the wall, build the collision hull and
/// find the wall contact. With a contact (depth >= 0) the push-out normal is made: flattened
/// onto the ground plane (the rider's up vector when it is on the ground, else `ground_normal`
/// when given; the ground normal itself when the flattened vector is shorter than the
/// threshold), or, when grinding and no ground normal applies, the board's normal facing the
/// contact. The speed into the wall (`max(dot(-normal, velocity - surface velocity), 0)`) and
/// the impact record are made; a wall material that remembers contacts (flag 2; surface not
/// flagged 0x2000) saves the contact and the impact in the rider; a bouncy material (flag 1)
/// bounces the rider off; a surface not flagged 0x2000 plays the hit sound. Always updates the
/// camera triggers for the rider and destroys the hull (when the sub-state was not 9).
pub fn rider_handle_wall_collision(c: &mut Cpu, r: u32, ground: u32) -> R<()> {
    let sub = crate::rider_accessors::call_get_sub_state(c, r)?;
    if sub == SUB_STATE_SKIP {
        return Ok(());
    }
    lend(c, WALL_LENT, |c, buf| wall_collision(c, r, ground, buf))
}

fn wall_collision(c: &mut Cpu, r: u32, ground: u32, buf: u32) -> R<()> {
    let contact = buf + FR_CONTACT;
    let hull = buf + FR_HULL;
    crate::rider::call_rider_handle_wall_rail_contact(c, r)?;
    let tree = read_rider(c, r, |x| x.sphere_tree);
    ssx3_game_intersect::riderspheretree_3::call_coll_hull_ctor(c, hull, tree, 1)?;
    call_rider_find_wall_contact(c, r, hull, contact)?;
    let depth = FpuF32(c.f[0]);
    if FpuF32::ZERO.le(depth) {
        wall_response(c, r, ground, buf, depth)?;
    }
    ssx3_game_camera::cameratriggerman_2::call_camera_trigger_man_update_for_rider(
        c,
        CAMERA_TRIGGER_MAN,
        r,
    )?;
    ssx3_game_intersect::riderspheretree_3::call_coll_hull_dtor(c, hull, 2)?;
    Ok(())
}

/// The push-out normal (written to the contact's normal), the speed into the wall, the impact
/// record, and the contact's consequences.
fn wall_response(c: &mut Cpu, r: u32, ground: u32, buf: u32, depth: FpuF32) -> R<()> {
    let contact = buf + FR_CONTACT;
    let impact = buf + FR_IMPACT;

    // The push-out normal: flattened onto the ground plane when there is a ground normal (the
    // rider's up vector when on the ground), or the board's normal facing the contact when
    // grinding.
    let on_ground = crate::rider_transitions::call_rider_is_on_ground(c, r)?;
    let normal = rdq(c, contact + CONTACT_NORMAL);
    // A ground-normal argument that is the rider's own `ground_normal` is read typed.
    let g = if on_ground != 0 || ground == r.wrapping_add(R_GROUND_NORMAL) {
        Some(read_rider(c, r, |x| lanes(x.ground_normal)))
    } else if ground != 0 {
        // Another object's vector: read through the pointer.
        Some(c.peek_at(&[ground], |c| rdq(c, ground)))
    } else {
        None
    };
    if let Some(g) = g {
        let along = vdot(normal, g);
        let rest = vsub(normal, vscale(g, along));
        let length = vlength(rest);
        let short = lit(c, LIT_SHORT_NORMAL);
        let flat = if fp(length).lt(short) {
            g
        } else {
            vscale(rest, VuF32::div(VuF32::ONE, length))
        };
        wrq(c, contact + CONTACT_NORMAL, flat);
    } else if crate::rider_accessors::call_get_main_state(c, r)? == STATE_GRINDING {
        let board = read_rider(c, r, |x| x.rider_handler);
        let b = lanes(read_railslide_motion(
            c,
            board.wrapping_add(RAILSLIDE_MOTION),
            |m| m.rail_norm,
        ));
        let facing = if FpuF32::ZERO.lt(fp(vdot(normal, b))) {
            b
        } else {
            vscale(b, MINUS_ONE)
        };
        wrq(c, contact + CONTACT_NORMAL, facing);
    }

    // The speed into the wall: max(dot(-normal, velocity - surface velocity), 0).
    let normal = rdq(c, contact + CONTACT_NORMAL);
    let vel = read_rider(c, r, |x| lanes(x.velocity));
    let surface_vel = rdq(c, contact + CONTACT_VEL);
    let into = fp(vdot(vscale(normal, MINUS_ONE), vsub(vel, surface_vel)));
    let speed = if FpuF32::ZERO.le(into) {
        into
    } else {
        FpuF32::ZERO
    };

    // The impact record: contact point, direction of travel, push-out normal, speed.
    let pos = rdq(c, contact + CONTACT_POS);
    let dir = vnormalize(vel);
    wrq(c, impact + IMPACT_POS, pos);
    wrq(c, impact + IMPACT_DIR, dir);
    wrq(c, impact + IMPACT_NORMAL, normal);
    wrf(c, impact + IMPACT_SPEED, speed);
    wr32(c, impact + IMPACT_SPEED + 4, 0);
    wr32(c, impact + IMPACT_SPEED + 8, 0);
    wr32(c, impact + IMPACT_SPEED + 12, 0);

    // A wall material that remembers contacts (not on a surface that wants no hit): save the
    // contact and the impact in the rider.
    let surface = rd32(c, contact + CONTACT_SURFACE);
    if material_flags(c, contact) & MAT_REMEMBER != 0
        && rd32(c, surface.wrapping_add(SURF_FLAGS)) & SURF_NO_HIT == 0
    {
        copy_record(c, contact, r.wrapping_add(R_SAVED_CONTACT), CONTACT_SIZE);
        copy_record(c, impact, r.wrapping_add(R_SAVED_IMPACT), IMPACT_SIZE);
    }

    // A bouncy material: bounce off (the depth in f12; it stays there for the calls after).
    let surface = rd32(c, contact + CONTACT_SURFACE);
    let bouncy = material_flags(c, contact) & MAT_WALL != 0;
    c.f[12] = depth.0;
    if bouncy {
        gcall(c, BOUNCE_OFF_WALL, [r, surface, impact, contact])?;
    }

    // The hit sound, unless the surface wants none.
    let surface = rd32(c, contact + CONTACT_SURFACE);
    if rd32(c, surface.wrapping_add(SURF_FLAGS)) & SURF_NO_HIT == 0 {
        let gp = c.g[GP][0] as u32;
        let audio = rd32(c, gp.wrapping_add(GP_AUDIO));
        let material = rd32(c, contact + CONTACT_MATERIAL);
        gcall(c, PLAY_WALL_HIT_SOUND, [audio, r, surface, material])?;
    }
    Ok(())
}

fn a_rider_handle_wall_collision(c: &mut Cpu) {
    adapt(c, e_rider_handle_wall_collision)
}

fn e_rider_handle_wall_collision(c: &mut Cpu, a: &Args) -> Done {
    rider_handle_wall_collision(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_FindWallContact called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_find_wall_contact(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00104e70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_find_wall_contact)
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
        let r = rider_find_wall_contact(c, x0, x1, x2);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_HandleWallCollision called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_handle_wall_collision(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00105398;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_handle_wall_collision)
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
        let r = rider_handle_wall_collision(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_4e70,
        a_rider_find_wall_contact,
        "Rider_FindWallContact",
    ),
    (
        0x0010_5398,
        a_rider_handle_wall_collision,
        "Rider_HandleWallCollision",
    ),
];

#[cfg(test)]
mod tests {
    /// The sphere tree's `+0x10` is the centre.
    const TREE_CENTER: u32 = 0x10;
    use super::*;
    use ssx3_ee_rt::cpu::sx;
    /// The old body's frame of `Rider_HandleWallCollision` (its impact record at `+0x80`).
    const WALL_FRAME: u32 = 0x4a0;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as TEST_SP, elf_image};

    // The rider's fields the fixtures fill.
    /// The board object's (`rider_handler`) `+0xb0` is the board normal.
    const BOARD_NORMAL: u32 = 0xb0;
    const R_VELOCITY: u32 = 0x1e0;
    const R_UP: u32 = 0x370;
    const R_WALL_IDS: u32 = 0x5b8;
    const R_BOARD: u32 = 0x77c;
    const R_OVERLAP_LIST: u32 = 0x860;
    const R_SPHERE_TREE: u32 = 0xaa0;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6540;
    const MAGIC: u32 = 0x5e07_0054;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    /// The rider, the sphere tree, the hull and its method table, the overlap list, the board
    /// and the ground-normal argument.
    const RIDER: u32 = DATA + 0x11000;
    const TREE: u32 = DATA + 0x12000;
    const HULL: u32 = DATA + 0x12100;
    const HULL_VT: u32 = DATA + 0x12200;
    const LIST: u32 = DATA + 0x12300;
    const BOARD: u32 = DATA + 0x12400;
    const GROUND_ARG: u32 = DATA + 0x12500;
    /// Four surfaces (0x100 each), each with a material table (0x80 each) of four records, an
    /// owner (0x100 each, a method table at `OWNER_VT`) and three instance records (0x200 each).
    const SURFS: u32 = DATA + 0x13000;
    const TABLES: u32 = DATA + 0x14000;
    const OWNERS: u32 = DATA + 0x15000;
    const OWNER_VT: u32 = DATA + 0x15800;
    const INSTS: u32 = DATA + 0x16000;
    /// The contacts the fake hull collision hands out (64 of 0x80 bytes).
    const CSRC: u32 = DATA + 0x17000;
    /// The answers of the fakes.
    const FX: u32 = DATA + 0x1b000;
    const FX_N: u32 = FX;
    const FX_HEIGHT: u32 = FX + 4;
    const FX_SUB: u32 = FX + 8;
    const FX_MAIN: u32 = FX + 0xc;
    const FX_GROUND: u32 = FX + 0x10;
    const FX_DEPTH: u32 = FX + 0x14;
    /// The contact the old and the typed `Rider_FindWallContact` fill (outside the stack).
    const OUT: u32 = DATA + 0x1c000;
    /// The record the fakes write what they were handed to (and its next-free pointer).
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;
    /// Where the wrappers store the result.
    const RES: u32 = DATA + 0x37fe0;
    /// Real functions the method tables point at (they get gated fakes).
    const HEIGHT_FN: u32 = 0x0010_5d98;
    const OWNER_CONTACT_FN: u32 = 0x0011_d640;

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

    /// A pointer into the stack window as one token: the two sides lay their stack buffers out
    /// differently.
    fn tok(p: u32) -> u32 {
        if (TEST_SP - 0x4000..TEST_SP).contains(&p) {
            0x5ac
        } else {
            p
        }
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

    /// The call and the first `n` argument registers (only the ones the callee reads: the old
    /// body leaves the others stale) go to the record.
    fn rec_args(c: &mut Cpu, id: u32, n: usize) {
        let regs = [A0, A1, A2, A3];
        let mut w = vec![id];
        for r in regs.iter().take(n) {
            w.push(tok(reg32(c, *r)));
        }
        rec_words(c, &w);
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
        // OverlapList_CollideObjects: copies the fixture's contacts to the buffer; answers n.
        fake_collide s11 OVERRIDE_00334458 f_00334458__generated |c| {
            rec_args(c, 0x0033_4458, 4);
            let t0 = reg32(c, T0);
            rec_words(c, &[t0]);
            let out = reg32(c, A2);
            let n = c.bus.read32(FX_N);
            copy_mem(c, CSRC, out, n.min(64) * 0x80);
            n
        }
        // The hull's height method: a float from the fixture in f0.
        fake_height s00 OVERRIDE_00105D98 f_00105d98__generated |c| {
            rec_args(c, HEIGHT_FN, 1);
            c.f[0] = c.bus.read32(FX_HEIGHT);
            0
        }
        // The owner's contact method: records the contact it is told of (and its owner).
        fake_owner_contact s00 OVERRIDE_0011D640 f_0011d640__generated |c| {
            rec_args(c, OWNER_CONTACT_FN, 3);
            let k = reg32(c, A1);
            rec_mem(c, k, 0x80);
            0
        }
        fake_sub_state s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            rec_args(c, 0x0011_fee8, 1);
            c.bus.read32(FX_SUB)
        }
        fake_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            rec_args(c, 0x0011_fe98, 1);
            c.bus.read32(FX_MAIN)
        }
        fake_on_ground s00 OVERRIDE_001231A8 f_001231a8__generated |c| {
            rec_args(c, 0x0012_31a8, 1);
            c.bus.read32(FX_GROUND)
        }
        fake_rail s00 OVERRIDE_00106F78 f_00106f78__generated |c| {
            rec_args(c, 0x0010_6f78, 1);
            0
        }
        fake_hull_ctor s11 OVERRIDE_0032F650 f_0032f650__generated |c| {
            rec_args(c, 0x0032_f650, 3);
            0
        }
        // Rider_FindWallContact: copies the fixture's contact to `out`; the depth in f0.
        fake_find_wall s00 OVERRIDE_00104E70 f_00104e70__generated |c| {
            rec_args(c, 0x0010_4e70, 3);
            let out = reg32(c, A2);
            copy_mem(c, CSRC, out, 0x80);
            c.f[0] = c.bus.read32(FX_DEPTH);
            0
        }
        // Rider_BounceOffWall: records its arguments, f12, the impact record (without its
        // unwritten tail) and the contact.
        fake_bounce s00 OVERRIDE_001057B8 f_001057b8__generated |c| {
            rec_args(c, 0x0010_57b8, 4);
            let f12 = c.f[12];
            rec_words(c, &[f12]);
            let (info, k) = (reg32(c, A2), reg32(c, A3));
            rec_mem(c, info, 0x34);
            rec_mem(c, k, 0x80);
            0
        }
        fake_sound s08 OVERRIDE_00296088 f_00296088__generated |c| {
            rec_args(c, 0x0029_6088, 4);
            let f12 = c.f[12];
            rec_words(c, &[f12]);
            0
        }
        // The camera update: always called on the non-skipped path, so it also dumps the whole
        // frame (the contact and the impact record, without its unwritten tail).
        fake_camera s02 OVERRIDE_0016D320 f_0016d320__generated |c| {
            rec_args(c, 0x0016_d320, 2);
            let f12 = c.f[12];
            rec_words(c, &[f12]);
            let sp = reg32(c, SP);
            rec_mem(c, sp, 0x80);
            rec_mem(c, sp + 0x80, 0x34);
            0
        }
        fake_hull_dtor s11 OVERRIDE_0032F708 f_0032f708__generated |c| {
            rec_args(c, 0x0032_f708, 2);
            0
        }
    }

    fn store_f0(c: &mut Cpu) {
        let v = c.f[0];
        c.bus.write32(RES, v);
    }

    fn new_find(c: &mut Cpu) {
        a_rider_find_wall_contact(c);
        store_f0(c);
    }

    fn new_wall(c: &mut Cpu) {
        a_rider_handle_wall_collision(c);
    }

    fn run(typed: fn(&mut Cpu), salt: u64, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0054_0000 ^ salt, 0);
                elf_image(c);
                arm(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            // The rest of the stack window: the contact array `Rider_FindWallContact` fills is
            // 0x2000 bytes, past the harness's own 0x1000 below `sp`, at a different place in
            // the old frame and the typed lend.
            &[TEST_SP - 0x4000..TEST_SP - 0x1000],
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

    /// The four surfaces: ids (two equal, one with the top bit set to test the unsigned
    /// compare), flags (from `flags_choice`), material table, owner (none for the first); the
    /// tables' records: the wall factor (zero, minus zero, one, two, a NaN or a denormal), the
    /// grip and the flags halfword (0..7). The owner's method table.
    fn put_surfaces(c: &mut Cpu, r: &mut Rng, flags_choice: &[u32]) {
        let ids = [5u32, 6, 5, 0xffff_fff0];
        for k in 0..4u32 {
            let s = SURFS + 0x100 * k;
            let t = TABLES + 0x80 * k;
            let flags = flags_choice[(r.next_u32() as usize) % flags_choice.len()];
            put32(c, s + SURF_FLAGS, flags);
            put32(c, s + SURF_ID, ids[k as usize]);
            put32(c, s + SURF_MATERIALS, t);
            put32(
                c,
                s + SURF_OWNER,
                if k == 0 { 0 } else { OWNERS + 0x100 * k },
            );
            for m in 0..4u32 {
                let rec = t + MAT_BASE + MAT_STRIDE * m;
                let factor = [0, 0x8000_0000, 0x3f80_0000, 0x4000_0000, 0x7fc0_0000, 1]
                    [(r.next_u32() % 6) as usize];
                put32(c, rec, factor);
                let grip = rf(r, 1.0);
                put32(c, rec + 4, grip);
                c.bus.write16(rec + MAT_FLAGS, (r.next_u32() % 8) as u16);
                c.bus.write16(rec + MAT_FLAGS + 2, r.next_u32() as u16);
            }
        }
        for k in 1..4u32 {
            put32(c, OWNERS + 0x100 * k + OWNER_VTABLE, OWNER_VT);
        }
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(OWNER_VT + VT_CONTACT, delta as u16);
        put32(c, OWNER_VT + VT_CONTACT + 4, OWNER_CONTACT_FN);
    }

    /// `Rider_FindWallContact`. By seed: no contact (1 in 8); one contact; several (up to 10,
    /// and 64 now and then). A contact has no surface (1 in 6) or one of four (equal ids on two
    /// of them: known ids are not added again; one with the top bit set), an instance record
    /// (three; orders 0..2, so the tie-break by order is reached with no surfaces), a material
    /// of the four (wall or not, factor zero/minus zero/NaN/denormal: `eq_s` edge cases), a
    /// depth that differs from the hull's reference height by 0, +-1, +-2 or 0.5 (ties on the
    /// distance: +1 and -1; a random depth for 1 in 5), random normals and positions against
    /// the sphere tree's centre (behind or in front). The threshold of the normal sum is 0.001,
    /// zero or huge. The first surface has no owner, the others tell the fake owner method.
    /// Not reachable: a callee unwinding.
    #[test]
    fn rider_find_wall_contact_boundary() {
        run(new_find, 0x104e70, 900, &|c, r, seed| {
            c.pc = 0x0010_4e70;
            put_surfaces(c, r, &[0, 0x2000]);
            for k in 0..3u32 {
                let order = r.next_u32() % 3;
                put32(c, INSTS + 0x200 * k + INST_ORDER, order);
            }
            // The rider: the overlap list, the sphere tree and its centre, the id list prefilled.
            put32(c, RIDER + R_OVERLAP_LIST, LIST);
            put32(c, RIDER + R_SPHERE_TREE, TREE);
            let centre = quad(r, 10.0);
            putq(c, TREE + TREE_CENTER, centre);
            for i in 0..0x42 {
                let w = r.next_u32();
                put32(c, RIDER + R_WALL_IDS + 4 * i, w);
            }
            // The hull.
            put32(c, HULL + HULL_VTABLE, HULL_VT);
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(HULL_VT + HULL_VT_HEIGHT, delta as u16);
            put32(c, HULL_VT + HULL_VT_HEIGHT + 4, HEIGHT_FN);
            let height = match seed % 4 {
                0 => 0,
                1 => 0x3f80_0000,
                2 => r.edge_f32(),
                _ => rf(r, 3.0),
            };
            put32(c, FX_HEIGHT, height);
            let h = f32::from_bits(height);
            // The contacts.
            let n = if seed % 41 == 7 {
                64
            } else if seed % 8 == 1 {
                0
            } else if seed % 8 == 2 {
                1
            } else {
                2 + r.next_u32() % 9
            };
            put32(c, FX_N, n);
            for i in 0..n {
                let k = CSRC + 0x80 * i;
                for w in 0..0x20 {
                    let v = r.next_u32();
                    put32(c, k + 4 * w, v);
                }
                let pos = quad(r, 12.0);
                putq(c, k + CONTACT_POS, pos);
                let mut nrm = quad(r, 1.0);
                nrm[3] = 0;
                putq(c, k + CONTACT_NORMAL, nrm);
                let delta = [0.0f32, 1.0, -1.0, 2.0, -2.0, 0.5][(r.next_u32() % 6) as usize];
                let depth = if seed % 5 == 0 {
                    r.next_u32()
                } else {
                    (h + delta).to_bits()
                };
                put32(c, k + CONTACT_DEPTH, depth);
                let surf = if r.next_u32() % 6 == 0 {
                    0
                } else {
                    SURFS + 0x100 * (r.next_u32() % 4)
                };
                put32(c, k + CONTACT_SURFACE, surf);
                put32(c, k + CONTACT_INSTANCE, INSTS + 0x200 * (r.next_u32() % 3));
                put32(c, k + CONTACT_MATERIAL, r.next_u32() % 4);
            }
            let thresholds = [0x3a83_126f, 0, 0x4479_6000];
            put32(
                c,
                GAME_GP - LIT_SHORT_SUM,
                thresholds[(seed / 3 % 3) as usize],
            );
            c.g[A0][0] = sx(RIDER);
            c.g[A1][0] = sx(HULL);
            c.g[A2][0] = sx(OUT + 0x10 * (seed % 3));
        });
    }

    /// `Rider_HandleWallCollision`. By seed: sub-state 9 (1 in 9: nothing else happens); a depth
    /// of zero, minus zero, 1.5 (a hit), -1 or NaN (no hit); on the ground (the up vector is the
    /// ground normal) or not; a ground-normal argument or none; main state 4 (grinding: the
    /// board normal, facing the contact or against) or not; a contact normal parallel to the
    /// ground normal (the flattened vector is zero: the ground normal is taken) or random, and a
    /// threshold of 0.001, zero or huge; the speed into the wall positive or not (velocity and
    /// surface velocity random); a material of the four (flags 0..7: bouncy, remembers the
    /// contact), a surface flagged 0x2000 or not (no saved contact, no sound); the ground-normal
    /// argument the rider's own `ground_normal` (1 in 3 of those given); the rider typed in half
    /// the seeds. Every `w` lane is zero, one, small or an edge float. Not reachable: a callee
    /// unwinding.
    #[test]
    fn rider_handle_wall_collision_boundary() {
        run(new_wall, 0x105398, 900, &|c, r, seed| {
            c.pc = 0x0010_5398;
            put_surfaces(c, r, &[0, 0x2000, 0, 1]);
            // The old body's frame: the impact record's tail it never writes is zero.
            for i in 0..4u32 {
                put32(c, TEST_SP - WALL_FRAME + FR_IMPACT + 0x30 + 4 * i, 0);
            }
            // The rider.
            put32(c, RIDER + R_SPHERE_TREE, TREE);
            for i in 0..0x30 {
                let w = r.next_u32();
                put32(c, RIDER + R_SAVED_CONTACT + 4 * i, w);
            }
            let vel = match seed % 7 {
                0 => [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                1 => [0, 0, 0, 0],
                _ => quad(r, 10.0),
            };
            putq(c, RIDER + R_VELOCITY, vel);
            let parallel = seed % 6 == 0;
            let up = if parallel {
                [0, 0x3f80_0000, 0, 0]
            } else {
                quad(r, 1.0)
            };
            putq(c, RIDER + R_UP, up);
            put32(c, RIDER + R_BOARD, BOARD);
            let board = quad(r, 1.0);
            putq(c, BOARD + BOARD_NORMAL, board);
            let garg = if parallel {
                [0, 0x3f80_0000, 0, 0]
            } else {
                quad(r, 1.0)
            };
            putq(c, GROUND_ARG, garg);
            // The contact the fake wall search hands out.
            for w in 0..0x20 {
                let v = r.next_u32();
                put32(c, CSRC + 4 * w, v);
            }
            let pos = quad(r, 12.0);
            putq(c, CSRC + CONTACT_POS, pos);
            let normal = if parallel {
                let y = [0x3f80_0000, 0xbf80_0000, 0x4000_0000][(seed / 6 % 3) as usize];
                [0, y, 0, 0]
            } else {
                let mut n = quad(r, 1.0);
                n[3] = 0;
                n
            };
            putq(c, CSRC + CONTACT_NORMAL, normal);
            let svel = quad(r, 5.0);
            putq(c, CSRC + CONTACT_VEL, svel);
            put32(
                c,
                CSRC + CONTACT_SURFACE,
                SURFS + 0x100 * (r.next_u32() % 4),
            );
            put32(c, CSRC + CONTACT_MATERIAL, r.next_u32() % 4);
            // The globals: the threshold, the audio pointer.
            let thresholds = [0x3a83_126f, 0, 0x4479_6000];
            put32(
                c,
                GAME_GP - LIT_SHORT_NORMAL,
                thresholds[(seed / 3 % 3) as usize],
            );
            let audio = r.next_u32();
            put32(c, GAME_GP + GP_AUDIO, audio);
            // The fakes' answers.
            put32(c, FX_SUB, if seed % 9 == 0 { 9 } else { seed % 3 });
            put32(c, FX_MAIN, if seed % 5 < 3 { 4 } else { seed % 4 });
            put32(c, FX_GROUND, (seed / 2 % 2) as u32);
            let depth =
                [0, 0x8000_0000, 0x3fc0_0000, 0xbf80_0000, 0x7fc0_0000][(seed / 4 % 5) as usize];
            put32(c, FX_DEPTH, if seed % 4 == 3 { 0x3fc0_0000 } else { depth });
            c.g[A0][0] = sx(RIDER);
            c.g[A1][0] = match seed % 3 {
                0 => 0,
                1 if seed % 9 == 7 => sx(RIDER + R_UP),
                _ => sx(GROUND_ARG),
            };
            if (seed / 9) % 2 == 1 {
                crate::difftest::hold_live::<ssx3_game_base::race::Rider>(c, RIDER);
            }
        });
    }
}
