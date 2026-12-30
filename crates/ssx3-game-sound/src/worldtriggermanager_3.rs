//! `worldtriggermanager_3` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-worldtriggermanager-3`):
//! `cWorldSound_ProcessEmitter` (the per-frame emitter record walk: spheres, ellipsoids, cones and
//! ambient zones), `cWorldSound_RefreshNearbyEmitters` (the listener's nearby-emitter list rebuild
//! from the spatial hash) and `WorldTriggerManager_Update` (the per-frame trigger instance walk).
//!
//! The world sound/trigger objects stay in guest RAM at their addresses and layout because other
//! areas are still register-level; fields are accessed through named offsets. Calls to every other
//! function stay `gcall`s by address, so the call logs match the old bodies' (same-unit calls
//! included).
//!
//! Floats: all shape math goes through `FpuF32` in the exact operation order of the twin (the
//! listener delta and the zone/refresh lengths are `VuF32` math in the old VU0 operation order:
//! `vsub`, `vmul`, `adda`/`madda`/`madd` with `vf6.x = 1.0`, `vsqrt`; the VF registers, `ACC.x`
//! and `Q` they wrote are left in VU0 with the old body's values before each later call); the
//! raw bits of curve fields and `f12`/`f13` arguments are passed on where the old body leaves
//! them. The emitter position that
//! `WorldTriggerManager_AddTrigger` is given the address of is lent in guest memory
//! (`scratch::lend`); the record-pointer arrays and point lists are Rust values.
//!
//! Not reproduced on purpose: cycle charges, stack frames and register saves (apart from the
//! lent position), the old bodies' stack copies of the vectors, event delivery in the loops
//! (native code charges no cycles), the stale argument registers left for callees that ignore
//! them, FPU scratch residue (the `cfc2`/`mtc1` copies of the lengths in `v1` and `f0`), the VU0
//! MAC/status flags and the `v0` leftovers of void functions. Kernel services: none.

const SSX_AUDIO_SYSTEM_EMPTY_TRIGGER_UPDATE: u32 = 0x0029_b960;
const WORLD_TRIGGER_INSTANCE_UPDATE: u32 = 0x002b_4c38;
const WORLD_SOUND_COMPUTE_FALLOFF: u32 = 0x002b_82b8;
const MATH_ASIN: u32 = 0x0031_c128;
use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, Vec4, VuF32, mul4, sub4, vu0_scratch};
use crate::sound_state::{WorldSoundList, WorldTriggerInstance, WorldTriggerManager};
use ssx3_ee_rt::Cpu;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::read_audio;
use ssx3_game_base::race::{GameCamera, GameModule};
use ssx3_game_base::scratch;
use ssx3_game_intersect::cell_walk::cells_at;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_TRIGGER_MANAGER_ADD_TRIGGER: u32 = 0x002b_5c68;

// --- Guest layouts. ----------------------------------------------------------------------------

/// `SSXAudioSystem::mSFXPaused` (typed, through the audio system the app is): the old offset,
/// for the fixtures that write it as a guest word.
#[cfg(test)]
const APP_PAUSED: u32 = 0x5fb0;
const EMPTY_TRIGGER_NAME: u32 = 0x004a_35a8;

/// `WorldTriggerInstance`: active flag (`+0`), "touched this frame" (`+0x34`), sound name
/// (`+0x40`); 40 instances of 0x70 bytes through the pointer at `self+0`.
const TRIGGER_SIZE: u32 = 0x70;
const TRIGGER_COUNT: u32 = 40;
#[cfg(test)]
const TRIGGER_TOUCHED: u32 = 0x34;
const TRIGGER_NAME: u32 = 0x40;

/// `cWorldSound`'s nearby-emitter list for one listener: count (`+0`), the position it was built
/// for (`+0x110`) and its refresh flag (`+0x11c`, 0 = always).
#[cfg(test)]
const NEAR_COUNT: u32 = 0x0;
#[cfg(test)]
const NEAR_POS: u32 = 0x110;
#[cfg(test)]
const NEAR_REFRESH: u32 = 0x11c;
/// The game module's spatial hash.
#[cfg(test)]
const SOUND_TREE: u32 = 0x20;
/// An item of the hash: the next one, its kind, and the kind of the sound emitters.
const ITEM_NEXT: u32 = 0x0;
const ITEM_KIND: u32 = 0x8;
const KIND_SOUND: u32 = 5;

/// An emitter source (`a3`): the placed object (`+0xc`) and the data block (`+0x10`); the
/// object's world position is at `+0x40`.
const EMITTER_OBJECT: u32 = 0xc;
const EMITTER_DATA: u32 = 0x10;
const OBJECT_POS: u32 = 0x40;

/// Emitter data block: header (words to skip, record count), then records whose sizes depend on
/// the kind (0 sphere 0x1c, 1 ellipsoid 0x30, 2 cone 0x30, 3 zone 0x18).
const EMITTER_SKIP_WORDS: u32 = 0x0;
const EMITTER_COUNT: u32 = 0x4;
const EMITTER_RECORDS: u32 = 0x8;
const EMITTER_KIND: u32 = 0x0;
const EMITTER_ID: u32 = 0x4;
const EMITTER_OFFSET: u32 = 0x8;
const EMITTER_RADIUS: u32 = 0x14;
const EMITTER_SPHERE_CURVE: u32 = 0x18;
const EMITTER_ELL_RADIUS_N: u32 = 0x18;
const EMITTER_ELL_RADIUS_M: u32 = 0x1c;
const EMITTER_ELL_AXIS: u32 = 0x20;
const EMITTER_ELL_CURVE: u32 = 0x2c;
const EMITTER_CONE_DIR: u32 = 0x18;
const EMITTER_CONE_DIST_CURVE: u32 = 0x24;
const EMITTER_CONE_COS_LIMIT: u32 = 0x28;
const EMITTER_CONE_ANGLE_CURVE: u32 = 0x2c;
const EMITTER_SIZE_SPHERE: u32 = 0x1c;
const EMITTER_SIZE_ELLIPSOID: u32 = 0x30;
const EMITTER_SIZE_CONE: u32 = 0x30;
const EMITTER_SIZE_ZONE: u32 = 0x18;

/// `.lit4` constants: pi/2 and the zone's full-volume distance (both `gp - constant`), and the
/// world trigger manager pointer (`gp + 0x21e4`).
const GP_HALF_PI: u32 = 0x453c;
const GP_ZONE_NEAR: u32 = 0x4538;
const GP_TRIGGER_MANAGER: u32 = 0x21e4;

const ONE_F32: u32 = 0x3f80_0000;
const TEN_F32: u32 = 0x4120_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn rf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn vec3(c: &mut Cpu, a: u32) -> [FpuF32; 3] {
    [rf(c, a), rf(c, a.wrapping_add(4)), rf(c, a.wrapping_add(8))]
}

#[inline]
fn put_vec3(c: &mut Cpu, a: u32, v: [FpuF32; 3]) {
    wr32(c, a, v[0].0);
    wr32(c, a.wrapping_add(4), v[1].0);
    wr32(c, a.wrapping_add(8), v[2].0);
}

/// The steps of the old VU0 length sequence (`vlen_vf3`) on `vf3`: `vf6.x = vf0.x + vf0.w`
/// (1.0), `vf4 = vf3 * vf3`, `ACC.x = vf4.x + vf4.y`, `ACC.x += vf6.x * vf4.z`, `vf4.x = ACC.x +
/// vf6.x * vf4.w`, `Q = sqrt(vf4.x)` (all four lanes are summed; the callers' w is 0 or the
/// difference of two w lanes).
#[derive(Clone, Copy)]
struct VuLength {
    /// `vf6.x`.
    one: VuF32,
    /// `vf4`: the lane squares, with their sum in x.
    prod: [VuF32; 4],
    /// `ACC.x`.
    acc: VuF32,
    /// `Q`: the length.
    q: VuF32,
}

/// The length of `v` in the old VU0 order.
fn vlen_vf3(v: [VuF32; 4]) -> VuLength {
    let one = VuF32::ZERO + VuF32::ONE;
    let p = mul4(v, v);
    let acc = VuF32::madd(p[0] + p[1], one, p[2]);
    let sum = VuF32::madd(acc, one, p[3]);
    VuLength {
        one,
        prod: [sum, p[1], p[2], p[3]],
        acc,
        q: VuF32::sqrt(sum),
    }
}

/// The quadword `lq` leaves in `v0` (the old bodies move a vector through it).
fn set_v0_quad(c: &mut Cpu, v: [u32; 4]) {
    c.g[V0][0] = u64::from(v[0]) | (u64::from(v[1]) << 32);
    c.g[V0][1] = u64::from(v[2]) | (u64::from(v[3]) << 32);
}

/// A `vsub` of two vectors as the old bodies do it: `a` in `vf3`, `b` in `vf4`, the difference
/// in `vf5` (all four lanes).
#[derive(Clone, Copy)]
struct Delta {
    a: [VuF32; 4],
    b: [VuF32; 4],
    d: [VuF32; 4],
}

fn vsub(a: [VuF32; 4], b: [VuF32; 4]) -> Delta {
    Delta {
        a,
        b,
        d: sub4(a, b),
    }
}

impl Delta {
    fn bits(&self) -> [u32; 4] {
        self.d.map(|x| x.0)
    }

    /// Leave `vf3`, `vf4` and `vf5` as the `vsub` does, and the difference in `v0` (the old
    /// `sqc2`/`lq` copy).
    fn leave(&self, c: &mut Cpu) {
        vu0_scratch::set_vf(c, 3, 0b1111, vec4(self.a));
        vu0_scratch::set_vf(c, 4, 0b1111, vec4(self.b));
        vu0_scratch::set_vf(c, 5, 0b1111, vec4(self.d));
        set_v0_quad(c, self.bits());
    }

    /// The difference's length (`vlen_vf3` on it, moved through `cfc2`/`mtc1` into an FPU
    /// value). VU0 is left as the old bodies leave it: `vf3` and `vf5` the difference, `vf4`,
    /// `vf6.x` and `ACC.x` the steps of the length, `Q` the length; `v0` holds the difference.
    fn length(&self, c: &mut Cpu) -> FpuF32 {
        let len = vlen_vf3(self.d);
        vu0_scratch::set_vf(c, 3, 0b1111, vec4(self.d));
        vu0_scratch::set_vf(c, 4, 0b1111, vec4(len.prod));
        vu0_scratch::set_vf(c, 5, 0b1111, vec4(self.d));
        vu0_scratch::set_vf(c, 6, 0b1000, x_lane(len.one));
        vu0_scratch::set_acc(c, 0b1000, x_lane(len.acc));
        vu0_scratch::set_q(c, len.q);
        set_v0_quad(c, self.bits());
        FpuF32(len.q.0)
    }
}

/// `listener - pos` as the old bodies' `vsub` makes it: the listener in `vf3`, the position
/// (w = 0) in `vf4`.
fn listener_delta(listener: [u32; 4], pos: [FpuF32; 3]) -> Delta {
    vsub(
        listener.map(VuF32),
        [
            VuF32(pos[0].0),
            VuF32(pos[1].0),
            VuF32(pos[2].0),
            VuF32::ZERO,
        ],
    )
}

fn vec4(v: [VuF32; 4]) -> Vec4 {
    let [x, y, z, w] = v;
    Vec4 { x, y, z, w }
}

/// A vector with `x` in its x lane (for a write of the x lane alone).
fn x_lane(x: VuF32) -> Vec4 {
    Vec4 {
        x,
        ..Vec4::default()
    }
}

/// The xyz of a quadword as floats.
fn xyz(v: [u32; 4]) -> [FpuF32; 3] {
    [FpuF32(v[0]), FpuF32(v[1]), FpuF32(v[2])]
}

// --- cWorldSound_ProcessEmitter (0x002b7908). ---------------------------------------------------

fn emitter_pos(c: &mut Cpu, base: [FpuF32; 3], rec: u32) -> [FpuF32; 3] {
    let off = vec3(c, rec.wrapping_add(EMITTER_OFFSET));
    [base[0] + off[0], base[1] + off[1], base[2] + off[2]]
}

/// `WorldTriggerManager_AddTrigger`, which is given the address of the emitter position: the
/// position is lent to it in guest memory.
fn add_trigger(
    c: &mut Cpu,
    source: u32,
    index: u32,
    a2: u32,
    id: u32,
    flag: u32,
    pos: [FpuF32; 3],
) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let manager = rd32(c, gp.wrapping_add(GP_TRIGGER_MANAGER));
    let object = rd32(c, source.wrapping_add(EMITTER_OBJECT));
    scratch::lend(c, 0x10, |c, pos_ptr| -> R<()> {
        put_vec3(c, pos_ptr, pos);
        gcall(
            c,
            WORLD_TRIGGER_MANAGER_ADD_TRIGGER,
            [manager, object, index, a2, id, flag, pos_ptr],
        )?;
        Ok(())
    })
}

fn process_sphere(
    c: &mut Cpu,
    _self_: u32,
    listener: [u32; 4],
    source: u32,
    index: u32,
    a2: u32,
    rec: u32,
    base: [FpuF32; 3],
) -> R<()> {
    let pos = emitter_pos(c, base, rec);
    let delta = listener_delta(listener, pos);
    delta.leave(c);
    let d = xyz(delta.bits());
    let dist = (((d[0] * d[0]) + (d[1] * d[1])) + (d[2] * d[2])).sqrt();
    let radius = rf(c, rec.wrapping_add(EMITTER_RADIUS));
    let adist = dist.abs();
    if !adist.lt(radius) {
        return Ok(());
    }
    let arg2 = rd32(c, rec.wrapping_add(EMITTER_SPHERE_CURVE));
    crate::worldtriggermanager_4::call_world_sound_compute_falloff(c, arg2, adist.div(radius).0)?;
    c.f[12] = c.f[0];
    let id = rd32(c, rec.wrapping_add(EMITTER_ID));
    add_trigger(c, source, index, a2, id, 1, pos)
}

fn process_ellipsoid(
    c: &mut Cpu,
    self_: u32,
    listener: [u32; 4],
    source: u32,
    index: u32,
    a2: u32,
    rec: u32,
    base: [FpuF32; 3],
) -> R<()> {
    let pos = emitter_pos(c, base, rec);
    let delta = listener_delta(listener, pos);
    delta.leave(c);
    let d = xyz(delta.bits());
    let one = FpuF32(ONE_F32);
    let zero = FpuF32::ZERO;
    let a = vec3(c, rec.wrapping_add(EMITTER_ELL_AXIS));
    let up = [zero, zero, one];
    let b = [
        (up[1] * a[2]) - (up[2] * a[1]),
        (up[2] * a[0]) - (up[0] * a[2]),
        (up[0] * a[1]) - (up[1] * a[0]),
    ];
    let len = (((b[0] * b[0]) + (b[1] * b[1])) + (b[2] * b[2])).sqrt();
    let inv = one.div(len);
    let n = [b[0] * inv, b[1] * inv, b[2] * inv];
    let m = [
        (a[1] * n[2]) - (a[2] * n[1]),
        (a[2] * n[0]) - (a[0] * n[2]),
        (a[0] * n[1]) - (a[1] * n[0]),
    ];
    let da = ((a[0] * d[0]) + (a[1] * d[1])) + (a[2] * d[2]);
    let dn = ((n[0] * d[0]) + (n[1] * d[1])) + (n[2] * d[2]);
    let dm = ((m[0] * d[0]) + (m[1] * d[1])) + (m[2] * d[2]);
    let ra = rf(c, rec.wrapping_add(EMITTER_RADIUS));
    let rn = rf(c, rec.wrapping_add(EMITTER_ELL_RADIUS_N));
    let rm = rf(c, rec.wrapping_add(EMITTER_ELL_RADIUS_M));
    let term_a = if ra.eq_s(zero) {
        zero
    } else {
        (da * da).div(ra * ra)
    };
    let term_n = if rn.eq_s(zero) {
        zero
    } else {
        (dn * dn).div(rn * rn)
    };
    let term_m = if rm.eq_s(zero) {
        zero
    } else {
        (dm * dm).div(rm * rm)
    };
    let an = term_a + term_n;
    let total = an + term_m;
    if !total.lt(one) {
        return Ok(());
    }
    c.f[12] = rd32(c, rec.wrapping_add(EMITTER_ELL_CURVE));
    c.f[13] = total.0;
    gcall(c, WORLD_SOUND_COMPUTE_FALLOFF, [self_])?;
    c.f[12] = c.f[0];
    let id = rd32(c, rec.wrapping_add(EMITTER_ID));
    add_trigger(c, source, index, a2, id, 1, pos)
}

fn process_cone(
    c: &mut Cpu,
    self_: u32,
    listener: [u32; 4],
    source: u32,
    index: u32,
    a2: u32,
    rec: u32,
    base: [FpuF32; 3],
    half_pi: FpuF32,
) -> R<()> {
    let pos = emitter_pos(c, base, rec);
    let l = [
        FpuF32(listener[0]),
        FpuF32(listener[1]),
        FpuF32(listener[2]),
    ];
    let d = [l[0] - pos[0], l[1] - pos[1], l[2] - pos[2]];
    let dist = (((d[0] * d[0]) + (d[1] * d[1])) + (d[2] * d[2])).sqrt();
    let radius = rf(c, rec.wrapping_add(EMITTER_RADIUS));
    let adist = dist.abs();
    if !adist.lt(radius) {
        return Ok(());
    }
    let one = FpuF32(ONE_F32);
    let inv = one.div(adist);
    let to = [d[0] * inv, d[1] * inv, d[2] * inv];
    let dir = vec3(c, rec.wrapping_add(EMITTER_CONE_DIR));
    let xy = (to[0] * dir[0]) + (to[1] * dir[1]);
    let cos = xy + (to[2] * dir[2]);
    let limit = rf(c, rec.wrapping_add(EMITTER_CONE_COS_LIMIT));
    if !limit.lt(cos) {
        return Ok(());
    }
    // Distance falloff.
    let radius = rf(c, rec.wrapping_add(EMITTER_RADIUS));
    let arg1 = rd32(c, rec.wrapping_add(EMITTER_CONE_DIST_CURVE));
    crate::worldtriggermanager_4::call_world_sound_compute_falloff(c, arg1, adist.div(radius).0)?;
    let dist_falloff = FpuF32(c.f[0]);
    // Angle falloff: (pi/2 - acos(cos)) / (pi/2 - acos(cos_limit)).
    let arg0 = rd32(c, rec.wrapping_add(EMITTER_CONE_COS_LIMIT));
    ssx3_game_util::math_arc::call_asin(c, arg0)?;
    let limit_angle = half_pi - FpuF32(c.f[0]);
    c.f[12] = cos.0;
    gcall(c, MATH_ASIN, [])?;
    let angle = half_pi - FpuF32(c.f[0]);
    c.f[12] = rd32(c, rec.wrapping_add(EMITTER_CONE_ANGLE_CURVE));
    c.f[13] = angle.div(limit_angle).0;
    gcall(c, WORLD_SOUND_COMPUTE_FALLOFF, [self_])?;
    c.f[12] = (dist_falloff * FpuF32(c.f[0])).0;
    let id = rd32(c, rec.wrapping_add(EMITTER_ID));
    add_trigger(c, source, index, a2, id, 1, pos)
}

fn process_zone(
    c: &mut Cpu,
    _self_: u32,
    listener: [u32; 4],
    source: u32,
    index: u32,
    a2: u32,
    rec: u32,
    base: [FpuF32; 3],
) -> R<()> {
    let pos = emitter_pos(c, base, rec);
    let dist = listener_delta(listener, pos).length(c);
    let radius = rf(c, rec.wrapping_add(EMITTER_RADIUS));
    let adist = dist.abs();
    if !adist.lt(radius) {
        return Ok(());
    }
    let gp = c.g[GP][0] as u32;
    let near = rf(c, gp.wrapping_sub(GP_ZONE_NEAR));
    let one = FpuF32(ONE_F32);
    let full = adist.le(near);
    let id = rd32(c, rec.wrapping_add(EMITTER_ID));
    let volume = if full {
        one
    } else {
        let ten = FpuF32(TEN_F32);
        (one - adist) * ten
    };
    c.f[12] = volume.0;
    add_trigger(c, source, index, a2, id, 0, pos)
}

/// `void cWorldSound_ProcessEmitter(cWorldSound* self, Vec4* listener, int a2, Emitter* source)`
/// (0x002b7908): gather the emitter data block's record pointers, then test the listener against
/// each sphere/ellipsoid/cone/zone record and, when inside, compute its volume through
/// `WorldSound_ComputeFalloff` and register it with `WorldTriggerManager_AddTrigger`.
pub fn c_world_sound_process_emitter(
    c: &mut Cpu,
    self_: u32,
    listener: u32,
    index: u32,
    source: u32,
) -> R<()> {
    let listener = listener_eye(c, listener);
    c_world_sound_process_emitter_at(c, self_, listener, index, source)
}

/// `cWorldSound_ProcessEmitter` with the listener position (a `Vec4`, e.g. `GameCamera.eye`) as
/// a value.
pub fn c_world_sound_process_emitter_at(
    c: &mut Cpu,
    self_: u32,
    listener: [u32; 4],
    index: u32,
    source: u32,
) -> R<()> {
    let object = rd32(c, source.wrapping_add(EMITTER_OBJECT));
    let data = rd32(c, source.wrapping_add(EMITTER_DATA));
    let base = vec3(c, object.wrapping_add(OBJECT_POS));
    let skip = rd32(c, data.wrapping_add(EMITTER_SKIP_WORDS));
    let count = rd32(c, data.wrapping_add(EMITTER_COUNT)) as i32;
    let mut rec_ptr = data
        .wrapping_add(EMITTER_RECORDS)
        .wrapping_add(skip.wrapping_mul(4));
    let mut records: Vec<u32> = Vec::new();
    if count > 0 {
        records.push(rec_ptr);
        let mut remaining = count;
        loop {
            let kind = rd32(c, rec_ptr.wrapping_add(EMITTER_KIND)) as i32;
            let size = match kind {
                0 => EMITTER_SIZE_SPHERE,
                1 => EMITTER_SIZE_ELLIPSOID,
                2 => EMITTER_SIZE_CONE,
                3 => EMITTER_SIZE_ZONE,
                _ => 0,
            };
            rec_ptr = rec_ptr.wrapping_add(size);
            remaining -= 1;
            if remaining == 0 {
                break;
            }
            records.push(rec_ptr);
        }
    }
    if count <= 0 {
        return Ok(());
    }
    let half_pi = rf(c, (c.g[GP][0] as u32).wrapping_sub(GP_HALF_PI));
    let mut i: u32 = 0;
    while (i as i64) < (count as i64) {
        let rec = records[i as usize];
        let kind = rd32(c, rec.wrapping_add(EMITTER_KIND)) as i32;
        match kind {
            0 => {
                process_sphere(c, self_, listener, source, i, index, rec, base)?;
            }
            1 => {
                process_ellipsoid(c, self_, listener, source, i, index, rec, base)?;
            }
            2 => {
                process_cone(c, self_, listener, source, i, index, rec, base, half_pi)?;
            }
            3 => {
                process_zone(c, self_, listener, source, i, index, rec, base)?;
            }
            _ => {}
        }
        i = i.wrapping_add(1);
    }
    Ok(())
}

/// The listener position behind `pos`. The only caller, `GameModule_Update`'s
/// `cWorldSound_Update(worldSound, view + 0x20, i)`, passes a view camera's eye
/// (`GameCamera.eye`), so it is read through the typed camera; a camera that is not adopted
/// reads the same guest words.
fn listener_eye(c: &mut Cpu, pos: u32) -> [u32; 4] {
    c.read_object::<GameCamera, _>(pos.wrapping_sub(0x20), |g| g.eye)
}

// --- cWorldSound_RefreshNearbyEmitters (0x002b75d0). -------------------------------------------

/// `void cWorldSound_RefreshNearbyEmitters(NearList* list, const Vec4* pos)` (0x002b75d0):
/// rebuild the listener's nearby-emitter list when the flag is 0 or the listener moved more than
/// 10 units since the last build: it gets the emitters of the cells of the spatial hash that hold
/// `pos`, then `pos` itself.
pub fn world_sound_refresh_nearby_emitters(c: &mut Cpu, list: u32, pos: u32) -> R<()> {
    let pos = listener_eye(c, pos);
    world_sound_refresh_nearby_emitters_at(c, list, pos)
}

/// `cWorldSound_RefreshNearbyEmitters` with the listener position (e.g. `GameCamera.eye`) as a
/// value.
pub fn world_sound_refresh_nearby_emitters_at(c: &mut Cpu, list: u32, pos: [u32; 4]) -> R<()> {
    let flag = FpuF32(c.read_object::<WorldSoundList, _>(list, |l| l.pos[3]));
    if !flag.eq_s(FpuF32::ZERO) && !refresh_moved(c, list, pos) {
        return Ok(());
    }
    refresh_query(c, list, pos)
}

/// Whether the listener moved more than 10 units since the last build (the old body's VU0
/// vector math as `VuF32` values: `pos - near` (all four lanes), then its length).
fn refresh_moved(c: &mut Cpu, list: u32, pos: [u32; 4]) -> bool {
    c.sync_object(list);
    let near = c.read_object::<WorldSoundList, _>(list, |l| l.pos);
    let dist = vsub(pos.map(VuF32), near.map(VuF32)).length(c);
    let ten = FpuF32(TEN_F32);
    ten.lt(dist)
}

/// Fill the list again: the emitters of the cells that hold `pos`.
fn refresh_query(c: &mut Cpu, list: u32, pos: [u32; 4]) -> R<()> {
    c.object::<WorldSoundList>(list).count = 0;
    let module = crate::audio_update::call_get_game_module(c)?;
    let nash = c.read_object::<GameModule, _>(module, |g| g.nash);
    let point = [pos[0], pos[1], pos[2]].map(FpuF32);
    cells_at(c, nash, |_| point, &mut |c, _, cell| {
        add_emitters(c, list, cell.others);
        Ok(false)
    })?;
    c.object::<WorldSoundList>(list).pos = pos;
    Ok(())
}

/// Add the sound emitters among a cell's items to the list.
fn add_emitters(c: &mut Cpu, list: u32, mut item: u32) {
    while item != 0 {
        if rd32(c, item.wrapping_add(ITEM_KIND)) == KIND_SOUND {
            let near = c.object::<WorldSoundList>(list);
            let n = near.count;
            match near.ids.get_mut(n as usize) {
                Some(id) => *id = item,
                // Past the ids the word is the list's position, then the next list.
                None => {
                    let at = list.wrapping_add(4).wrapping_add(n.wrapping_mul(4));
                    c.lend_at(&[at], |c| wr32(c, at, item));
                }
            }
            c.object::<WorldSoundList>(list).count = n.wrapping_add(1);
        }
        item = rd32(c, item.wrapping_add(ITEM_NEXT));
    }
}

// --- WorldTriggerManager_Update (0x002b5d78). ---------------------------------------------------

/// `void WorldTriggerManager_Update(WorldTriggerManager* self)` (0x002b5d78): unless the audio app
/// is paused, for each of the 40 trigger instances: keep an active touched instance playing
/// (`WorldTriggerInstance_Update`), else (for an untouched active instance, telling the audio
/// system about an "empty" trigger when the name differs) deactivate and stop it; then clear the
/// touched flag.
pub fn world_trigger_manager_update(c: &mut Cpu, self_: u32) -> R<()> {
    let app = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let paused = read_audio(c, app, |a| a.sfx_paused) != 0;
    if paused {
        return Ok(());
    }
    for i in 0..TRIGGER_COUNT {
        let off = TRIGGER_SIZE.wrapping_mul(i);
        // The old body reloads the instance list on every pass; a callee in the loop
        // can repoint it.
        let list = c.read_object::<WorldTriggerManager, _>(self_, |m| m.instances);
        let inst = list.wrapping_add(off);
        if c.read_object::<WorldTriggerInstance, _>(inst, |x| x.in_use) != 1 {
            continue;
        }
        if c.read_object::<WorldTriggerInstance, _>(inst, |x| x.touch) != 0 {
            gcall(c, WORLD_TRIGGER_INSTANCE_UPDATE, [inst])?;
        } else {
            // `strcmp` of the swap name against the empty name, in Rust.
            if crate::sound_state::world_trigger_name_cmp(c, inst, EMPTY_TRIGGER_NAME) != 0 {
                let _app = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
                let list = c.read_object::<WorldTriggerManager, _>(self_, |m| m.instances);
                let name = list.wrapping_add(off).wrapping_add(TRIGGER_NAME);
                gcall(c, SSX_AUDIO_SYSTEM_EMPTY_TRIGGER_UPDATE, [app, name])?;
            }
            let list = c.read_object::<WorldTriggerManager, _>(self_, |m| m.instances);
            let inst = list.wrapping_add(off);
            c.object::<WorldTriggerInstance>(inst).in_use = 0;
            crate::worldtriggermanager_4::call_world_trigger_instance_stop(
                c,
                list.wrapping_add(off),
            )?;
        }
        let list = c.read_object::<WorldTriggerManager, _>(self_, |m| m.instances);
        let inst = list.wrapping_add(off);
        c.object::<WorldTriggerInstance>(inst).touch = 0;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_c_world_sound_process_emitter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_world_sound_process_emitter(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_sound_refresh_nearby_emitters(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_sound_refresh_nearby_emitters(c, arg(c, 0), arg(c, 1));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_trigger_manager_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_trigger_manager_update(c, arg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// cWorldSound_RefreshNearbyEmitters called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_sound_refresh_nearby_emitters(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b75d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_sound_refresh_nearby_emitters)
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
        let r = world_sound_refresh_nearby_emitters(c, x0, x1);
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cWorldSound_ProcessEmitter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_world_sound_process_emitter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b7908;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_world_sound_process_emitter)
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
        let r = c_world_sound_process_emitter(c, x0, x1, x2, x3);
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_7908,
        a_c_world_sound_process_emitter,
        "cWorldSound_ProcessEmitter",
    ),
    (
        0x002b_75d0,
        a_world_sound_refresh_nearby_emitters,
        "cWorldSound_RefreshNearbyEmitters",
    ),
    (
        0x002b_5d78,
        a_world_trigger_manager_update,
        "WorldTriggerManager_Update",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::cells::{self, Trees};
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::sound_state::adopt_stale;
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2600;
    const MAGIC: u32 = 0x5e20_0051;

    const CFG: u32 = DATA + 0x10000;
    const CFG_APP: u32 = 0x0;
    const CFG_MODULE: u32 = 0x4;
    const CFG_FALLOFF_COUNT: u32 = 0x8;
    const CFG_ACOS_COUNT: u32 = 0xc;
    const CFG_FALLOFF_OUT: u32 = 0x10;
    const CFG_ACOS_OUT: u32 = 0x20;
    const CFG_FALLOFF_CLOBBER12: u32 = 0x30;
    const CFG_FALLOFF_CLOBBER13: u32 = 0x34;
    const CFG_ACOS_CLOBBER12: u32 = 0x38;
    const CFG_ACOS_CLOBBER13: u32 = 0x3c;

    const JOURNAL_ADD: u32 = DATA + 0x30000;

    // ProcessEmitter fixture.
    const SOURCE: u32 = DATA + 0x11000;
    const OBJECT: u32 = DATA + 0x11100;
    const BLOCK: u32 = DATA + 0x11200;
    const LISTENER: u32 = DATA + 0x11400;
    const MANAGER: u32 = DATA + 0x11500;

    // RefreshNearbyEmitters fixture.
    const LIST: u32 = DATA + 0x12000;
    const POS: u32 = DATA + 0x12300;
    const MODULE: u32 = DATA + 0x12400;
    const TREE: u32 = DATA + 0x12600;
    const CELLS: u32 = DATA + 0x20000;
    const ITEMS: u32 = DATA + 0x28000;

    const REFRESH_NEARBY_EMITTERS: u32 = 0x002b_75d0;
    /// The old walk, which called itself.
    const QUERY_TREE_NODE: u32 = 0x002b_83f8;

    // WorldTriggerManager_Update fixture.
    const THIS: u32 = DATA + 0x14000;
    const TRIGGERS: u32 = DATA + 0x15000;
    const APP: u32 = DATA + 0x17000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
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

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_app s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            let app = c.bus.read32(CFG + CFG_APP);
            answer(c, app)
        };
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated |c| {
            let name = c.g[A0][0] as u32;
            let v = if c.bus.read8(name) == 0 { 0 } else { 1 };
            answer(c, v)
        };
        fake_empty_update s08 OVERRIDE_0029B960 f_0029b960__generated |c| answer(c, 0);
        fake_stop s08 OVERRIDE_002B5758 f_002b5758__generated |c| answer(c, 0);
        fake_update s08 OVERRIDE_002B4C38 f_002b4c38__generated |c| answer(c, 0);
        fake_get_game_module s07 OVERRIDE_0028B1C8 f_0028b1c8__generated |c| {
            let module = c.bus.read32(CFG + CFG_MODULE);
            answer(c, module)
        };
        fake_falloff s08 OVERRIDE_002B82B8 f_002b82b8__generated |c| {
            let n = c.bus.read32(CFG + CFG_FALLOFF_COUNT);
            c.bus.write32(CFG + CFG_FALLOFF_COUNT, n.wrapping_add(1));
            let idx = n % 4;
            c.f[0] = c.bus.read32(CFG + CFG_FALLOFF_OUT + 4 * idx);
            c.f[12] = c.bus.read32(CFG + CFG_FALLOFF_CLOBBER12);
            c.f[13] = c.bus.read32(CFG + CFG_FALLOFF_CLOBBER13);
            answer(c, 0)
        };
        fake_asin s10 OVERRIDE_0031C128 f_0031c128__generated |c| {
            let n = c.bus.read32(CFG + CFG_ACOS_COUNT);
            c.bus.write32(CFG + CFG_ACOS_COUNT, n.wrapping_add(1));
            let idx = n % 4;
            c.f[0] = c.bus.read32(CFG + CFG_ACOS_OUT + 4 * idx);
            c.f[12] = c.bus.read32(CFG + CFG_ACOS_CLOBBER12);
            c.f[13] = c.bus.read32(CFG + CFG_ACOS_CLOBBER13);
            answer(c, 0)
        };
        fake_add_trigger s08 OVERRIDE_002B5C68 f_002b5c68__generated |c| {
            let n = c.bus.read32(JOURNAL_ADD);
            c.bus.write32(JOURNAL_ADD, n.wrapping_add(1));
            if n < 32 {
                let at = JOURNAL_ADD + 0x10 + 0x20 * n;
                let pos = c.g[T2][0] as u32;
                c.bus.write32(at, c.g[T0][0] as u32);
                c.bus.write32(at + 4, c.g[T1][0] as u32);
                let p0 = c.bus.read32(pos);
                let p1 = c.bus.read32(pos.wrapping_add(4));
                let p2 = c.bus.read32(pos.wrapping_add(8));
                c.bus.write32(at + 8, p0);
                c.bus.write32(at + 12, p1);
                c.bus.write32(at + 16, p2);
            }
            answer(c, 0)
        };
    }

    fn seed_machine(c: &mut Cpu, seed: u32, salt: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt as u64, 0);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        r
    }

    fn clear_cfg(c: &mut Cpu) {
        put32(c, CFG + CFG_APP, 0);
        put32(c, CFG + CFG_MODULE, 0);
        put32(c, CFG + CFG_FALLOFF_COUNT, 0);
        put32(c, CFG + CFG_ACOS_COUNT, 0);
        for (i, v) in [0.25f32, 0.5, 0.75, 1.0].iter().enumerate() {
            put32(c, CFG + CFG_FALLOFF_OUT + 4 * i as u32, v.to_bits());
        }
        for (i, v) in [0.3f32, 0.7, 0.45, 0.9].iter().enumerate() {
            put32(c, CFG + CFG_ACOS_OUT + 4 * i as u32, v.to_bits());
        }
        put32(c, CFG + CFG_FALLOFF_CLOBBER12, 0x3e4c_cccd);
        put32(c, CFG + CFG_FALLOFF_CLOBBER13, 0x3f4c_cccd);
        put32(c, CFG + CFG_ACOS_CLOBBER12, 0x3dcc_cccd);
        put32(c, CFG + CFG_ACOS_CLOBBER13, 0x3f19_999a);
        put32(c, JOURNAL_ADD, 0);
    }

    // --- WorldTriggerManager_Update. ------------------------------------------------------------

    // Branches: audio paused (skip the whole walk); for each of the 40 instances active flag
    // 0/1/2; active touched (Update); active untouched with strcmp equal (skip EmptyTriggerUpdate,
    // still clear active and Stop) and unequal (second GetApp + EmptyTriggerUpdate, clear active,
    // Stop); touched flag cleared after both paths; instance pointer list re-read after each call.
    fn update_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0041_65a8 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    #[test]
    fn world_trigger_manager_update_boundary() {
        // `strcmp` is done in Rust on the typed side: its call is not compared.
        fakes::boundary_mapped(
            a_world_trigger_manager_update,
            120,
            &|c, seed| {
                c.pc = 0x002b_5d78;
                let mut r = seed_machine(c, seed, 0x5d78);
                clear_cfg(c);
                put32(c, CFG + CFG_APP, APP);
                put32(c, APP + APP_PAUSED, if seed % 10 == 0 { 1 } else { 0 });
                put32(c, THIS, TRIGGERS);
                for i in 0..TRIGGER_COUNT {
                    let t = TRIGGERS + TRIGGER_SIZE * i;
                    let active = if r.next_u32() % 3 == 0 {
                        r.next_u32() % 3
                    } else {
                        1
                    };
                    put32(c, t, active);
                    put32(
                        c,
                        t + TRIGGER_TOUCHED,
                        if r.next_u32() % 2 == 0 {
                            0
                        } else {
                            r.next_u32() | 1
                        },
                    );
                    let name = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        0x7878_7878
                    };
                    put32(c, t + TRIGGER_NAME, name);
                }
                c.g[A0][0] = sx(THIS);
            },
            update_map,
            &[],
        );
    }

    // --- cWorldSound_RefreshNearbyEmitters. -----------------------------------------------------

    // The list is live, as in the game.

    /// The walk is one function here: of the old one's calls only the one for the module counts.
    fn refresh_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            QUERY_TREE_NODE => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// The list, built where the listener was, and the listener.
    fn refresh_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, pos: [f32; 3]) {
        put32(c, CFG + CFG_MODULE, MODULE);
        put32(c, MODULE + SOUND_TREE, TREE);
        cells::put_margins(c);
        // The distance to rebuild at is 10.
        let delta = match (seed / 3) % 7 {
            0 => [0.0f32, 0.0, 0.0],
            1 => [3.0, 4.0, 0.0],
            2 => [6.0, 8.0, 0.0],
            3 => [10.5, 0.0, 0.0],
            4 => [0.0, 12.0, 0.0],
            5 => [0.0, 0.0, 11.0],
            _ => [7.0, 7.0, 7.0],
        };
        for (i, at) in (0..3).zip((0u32..).step_by(4)) {
            put32(c, POS + at, pos[i].to_bits());
            put32(c, LIST + NEAR_POS + at, (pos[i] - delta[i]).to_bits());
        }
        put32(c, POS + 12, r.next_u32());
        let always = seed % 3 == 0;
        let flag = if always { 0 } else { r.next_u32() | 1 };
        put32(c, LIST + NEAR_REFRESH, flag);
        put32(c, LIST + NEAR_COUNT, r.next_u32() % 8);
        c.g[A0][0] = sx(LIST);
        c.g[A1][0] = sx(POS);
    }

    fn setup_refresh(c: &mut Cpu, seed: u32) {
        c.pc = REFRESH_NEARBY_EMITTERS;
        let mut r = seed_machine(c, seed, 0x75d0);
        clear_cfg(c);
        let levels = (seed % 4) as i32;
        let emitter = |c: &mut Cpu, r: &mut Rng, item: u32| {
            let kind = cells::pick(r, &[4, KIND_SOUND, KIND_SOUND]);
            put32(c, item + ITEM_KIND, kind);
        };
        Trees::put(c, &mut r, levels, [TREE, CELLS, ITEMS, 0x10], &emitter);
        let pos = cells::pick_point(&mut r, levels);
        refresh_fixture(c, &mut r, seed, pos);
        adopt_stale::<WorldSoundList>(c, LIST);
    }

    #[test]
    fn world_sound_refresh_nearby_emitters_boundary() {
        fakes::boundary_mapped(
            a_world_sound_refresh_nearby_emitters,
            400,
            &setup_refresh,
            refresh_map,
            &[],
        );
    }

    /// The fixture has listeners that stay, and lists of no, some and many emitters.
    #[test]
    fn the_refresh_fixture_reaches_every_case() {
        let (mut kept, mut none, mut many) = (0, 0, 0);
        for seed in 0..crate::difftest::seed_count(400) {
            let mut c = crate::difftest::fresh();
            setup_refresh(&mut c, seed);
            a_world_sound_refresh_nearby_emitters(&mut c);
            let near = c.object::<WorldSoundList>(LIST);
            let moved = near.pos[3] == c.bus.read32(POS + 12);
            let count = c.object::<WorldSoundList>(LIST).count;
            kept += !moved as u32;
            none += (moved && count == 0) as u32;
            many += (moved && count > 5) as u32;
        }
        let all = [kept, none, many];
        assert!(all.iter().all(|&n| n > 5), "{all:?}");
    }

    /// More emitters than the list has room for: the next words are its position, then the list of
    /// the next listener, which is live.
    #[test]
    fn an_emitter_past_the_list_goes_to_the_object_there() {
        const NEXT: u32 = LIST + 0x120;
        fakes::boundary_mapped(
            a_world_sound_refresh_nearby_emitters,
            8,
            &|c, seed| {
                c.pc = REFRESH_NEARBY_EMITTERS;
                let mut r = seed_machine(c, seed, 0x75d1);
                clear_cfg(c);
                refresh_fixture(c, &mut r, 0, [1.0; 3]);
                cells::put_root(c, TREE, 7, 0, CELLS);
                put32(c, CELLS + cells::OTHERS, ITEMS);
                let count = [66, 67, 68, 71, 72, 73, 90, 139][seed as usize];
                for i in 0..count {
                    let item = ITEMS + 0x10 * i;
                    put32(c, item, if i + 1 < count { item + 0x10 } else { 0 });
                    put32(c, item + ITEM_KIND, KIND_SOUND);
                }
                adopt_stale::<WorldSoundList>(c, LIST);
                adopt_stale::<WorldSoundList>(c, NEXT);
            },
            refresh_map,
            &[],
        );
    }

    // --- cWorldSound_ProcessEmitter. ------------------------------------------------------------

    fn emit_record(c: &mut Cpu, at: u32, kind: i32, id: u32, pos: [f32; 3]) -> u32 {
        let size = match kind {
            0 => EMITTER_SIZE_SPHERE,
            1 => EMITTER_SIZE_ELLIPSOID,
            2 => EMITTER_SIZE_CONE,
            3 => EMITTER_SIZE_ZONE,
            _ => 0,
        };
        for i in 0..(size / 4) {
            put32(c, at + 4 * i, 0);
        }
        put32(c, at, kind as u32);
        put32(c, at + EMITTER_ID, id);
        for i in 0..3usize {
            put32(c, at + EMITTER_OFFSET + 4 * i as u32, pos[i].to_bits());
        }
        at.wrapping_add(size)
    }

    fn sphere_rec(c: &mut Cpu, at: u32, id: u32, pos: [f32; 3], radius: f32) -> u32 {
        let next = emit_record(c, at, 0, id, pos);
        put32(c, at + EMITTER_RADIUS, radius.to_bits());
        put32(c, at + EMITTER_SPHERE_CURVE, 1.0f32.to_bits());
        next
    }

    fn ellipsoid_rec(
        c: &mut Cpu,
        at: u32,
        id: u32,
        pos: [f32; 3],
        radii: [f32; 3],
        axis: [f32; 3],
    ) -> u32 {
        let next = emit_record(c, at, 1, id, pos);
        put32(c, at + EMITTER_RADIUS, radii[0].to_bits());
        put32(c, at + EMITTER_ELL_RADIUS_N, radii[1].to_bits());
        put32(c, at + EMITTER_ELL_RADIUS_M, radii[2].to_bits());
        for i in 0..3usize {
            put32(c, at + EMITTER_ELL_AXIS + 4 * i as u32, axis[i].to_bits());
        }
        put32(c, at + EMITTER_ELL_CURVE, 2.0f32.to_bits());
        next
    }

    fn cone_rec(
        c: &mut Cpu,
        at: u32,
        id: u32,
        pos: [f32; 3],
        radius: f32,
        dir: [f32; 3],
        cos_limit: f32,
    ) -> u32 {
        let next = emit_record(c, at, 2, id, pos);
        put32(c, at + EMITTER_RADIUS, radius.to_bits());
        for i in 0..3usize {
            put32(c, at + EMITTER_CONE_DIR + 4 * i as u32, dir[i].to_bits());
        }
        put32(c, at + EMITTER_CONE_DIST_CURVE, 3.0f32.to_bits());
        put32(c, at + EMITTER_CONE_COS_LIMIT, cos_limit.to_bits());
        put32(c, at + EMITTER_CONE_ANGLE_CURVE, 4.0f32.to_bits());
        next
    }

    fn zone_rec(c: &mut Cpu, at: u32, id: u32, pos: [f32; 3], radius: f32) -> u32 {
        let next = emit_record(c, at, 3, id, pos);
        put32(c, at + EMITTER_RADIUS, radius.to_bits());
        next
    }

    // Branches: count 0 and negative (skip gather and test loop); skip words 0..3; record kinds
    // 0 sphere, 1 ellipsoid, 2 cone, 3 zone, negative and >=4 unknown kinds (gather stalls and
    // each unknown is skipped); sphere inside/outside; ellipsoid with each of the three radii zero
    // (term 0) and degenerate parallel-to-up axis, inside/outside; cone outside radius, inside
    // radius but outside cone angle, inside both (distance falloff, two acosf calls, angle
    // falloff); zone outside radius, inside full volume (adist <= gp-0x4538) and inside falloff;
    // multi-record loops mixing kinds and inside/outside.
    #[test]
    fn c_world_sound_process_emitter_boundary() {
        fakes::boundary(a_c_world_sound_process_emitter, 160, &|c, seed| {
            c.pc = 0x002b_7908;
            let _ = seed_machine(c, seed, 0x7908);
            clear_cfg(c);
            let gp = GAME_GP;
            put32(c, gp.wrapping_sub(GP_HALF_PI), 0x3fc9_0fdb);
            put32(c, gp.wrapping_sub(GP_ZONE_NEAR), 0x3f66_6666);
            put32(c, gp.wrapping_add(GP_TRIGGER_MANAGER), MANAGER);
            put32(c, SOURCE + EMITTER_OBJECT, OBJECT);
            put32(c, SOURCE + EMITTER_DATA, BLOCK);
            for i in 0..3 {
                put32(c, OBJECT + OBJECT_POS + 4 * i, 0);
            }
            for i in 0..3 {
                put32(c, LISTENER + 4 * i, 0);
            }
            put32(c, LISTENER + 0xc, 0);
            let skip: u32 = seed % 4;
            put32(c, BLOCK + EMITTER_SKIP_WORDS, skip);
            for i in 0..skip {
                put32(c, BLOCK + EMITTER_RECORDS + 4 * i, 0x1111_0000 + i);
            }
            let mut at = BLOCK + EMITTER_RECORDS + 4 * skip;
            let case = seed % 16;
            let var = (seed / 16) % 10;
            let count: u32 = match case {
                0 => 0,
                1 => 0xffff_ffff,
                2..=11 => 1,
                12 | 13 => 2,
                14 => 3,
                _ => 4,
            };
            match case {
                0 | 1 => {}
                2 => {
                    at = sphere_rec(c, at, 1, [-2.0, 0.0, 0.0], 1.0);
                }
                3 => {
                    at = sphere_rec(c, at, 2, [0.0, 0.0, 0.0], 1.0);
                }
                4 | 5 => {
                    let inside = case == 5;
                    let (radii, axis, d) = match var % 5 {
                        0 => (
                            [1.0f32, 1.0, 1.0],
                            [1.0f32, 0.0, 0.0],
                            if inside {
                                [0.5f32, 0.0, 0.0]
                            } else {
                                [2.0f32, 0.0, 0.0]
                            },
                        ),
                        1 => (
                            [0.0f32, 1.0, 1.0],
                            [1.0f32, 0.0, 0.0],
                            if inside {
                                [0.0f32, 0.5, 0.0]
                            } else {
                                [0.0f32, 2.0, 0.0]
                            },
                        ),
                        2 => (
                            [1.0f32, 0.0, 1.0],
                            [1.0f32, 0.0, 0.0],
                            if inside {
                                [0.5f32, 0.0, 0.0]
                            } else {
                                [2.0f32, 0.0, 0.0]
                            },
                        ),
                        3 => (
                            [1.0f32, 1.0, 0.0],
                            [1.0f32, 0.0, 0.0],
                            if inside {
                                [0.5f32, 0.0, 0.0]
                            } else {
                                [2.0f32, 0.0, 0.0]
                            },
                        ),
                        _ => (
                            [1.0f32, 1.0, 1.0],
                            [0.0f32, 0.0, 1.0],
                            if inside {
                                [0.0f32, 0.0, 0.5]
                            } else {
                                [0.0f32, 0.0, 2.0]
                            },
                        ),
                    };
                    // d = listener - pos and listener is zero, so pos = -d.
                    let pos = [-d[0], -d[1], -d[2]];
                    at = ellipsoid_rec(c, at, 3, pos, radii, axis);
                }
                6 => {
                    at = cone_rec(c, at, 4, [0.0, 0.0, -3.0], 1.0, [0.0, 0.0, 1.0], 0.5);
                }
                7 => {
                    at = cone_rec(c, at, 5, [0.0, 0.0, -1.0], 2.0, [1.0, 0.0, 0.0], 0.5);
                }
                8 => {
                    let (pos, radius, dir, limit) = match var % 3 {
                        0 => ([0.0f32, 0.0, -1.0], 2.0f32, [0.0f32, 0.0, 1.0], 0.5f32),
                        1 => ([-1.0f32, -2.0, -3.0], 5.0f32, [0.3f32, 0.4, 0.5], 0.2f32),
                        _ => ([0.0f32, 0.0, -1.0], 2.0f32, [1.0f32, 2.0, 3.0], 0.2f32),
                    };
                    at = cone_rec(c, at, 6, pos, radius, dir, limit);
                }
                9 => {
                    at = zone_rec(c, at, 7, [0.0, 0.0, -2.0], 1.0);
                }
                10 => {
                    at = zone_rec(c, at, 8, [0.0, 0.0, -0.5], 1.0);
                }
                11 => {
                    at = zone_rec(c, at, 9, [0.0, 0.0, -1.2], 2.0);
                }
                12 => {
                    at = emit_record(c, at, -1, 10, [0.0, 0.0, 0.0]);
                }
                13 => {
                    at = emit_record(c, at, 4 + (var % 4) as i32, 11, [0.0, 0.0, 0.0]);
                }
                14 => {
                    at = sphere_rec(c, at, 20, [0.0, 0.0, 0.0], 1.0);
                    at =
                        ellipsoid_rec(c, at, 21, [0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [1.0, 0.0, 0.0]);
                    at = cone_rec(c, at, 22, [0.0, 0.0, -1.0], 2.0, [0.0, 0.0, 1.0], 0.5);
                }
                _ => {
                    at = zone_rec(c, at, 30, [0.0, 0.0, -0.5], 1.0);
                    at = sphere_rec(c, at, 31, [-2.0, 0.0, 0.0], 1.0);
                    at = zone_rec(c, at, 32, [0.0, 0.0, -1.2], 2.0);
                    at = cone_rec(c, at, 33, [0.0, 0.0, -1.0], 2.0, [1.0, 0.0, 0.0], 0.5);
                }
            }
            let _ = at;
            put32(c, BLOCK + EMITTER_COUNT, count);
            c.g[A0][0] = sx(DATA + 0x11600);
            c.g[A1][0] = sx(LISTENER);
            c.g[A2][0] = (7 + seed % 5) as u64;
            c.g[A3][0] = sx(SOURCE);
        });
    }
}

/// The VU0 math of this unit against the VU0 model's macro ops: edge-valued and random lanes,
/// with leftovers in every register the sequences touch, compared over VF0..VF7, ACC and Q.
#[cfg(test)]
mod vu0_tests {
    use super::*;
    use crate::difftest::Rng;
    use ssx3_ee_rt::vu0::{Src, W, Y, Z};

    /// Zeros, denormals, one, the smallest and largest normals, the PS2's largest values (no
    /// infinities or NaNs), and values whose differences or squares overflow or underflow.
    const EDGE: [u32; 13] = [
        0,
        0x8000_0000,
        1,
        0x807f_ffff,
        0x3f80_0000,
        0xbf80_0000,
        0x0080_0000,
        0x7f7f_ffff,
        0xff7f_ffff,
        0x7fff_ffff,
        0xffff_ffff,
        0x5f80_0000,
        0x1f80_0000,
    ];

    fn lane(r: &mut Rng) -> u32 {
        match r.next_u32() % 4 {
            0 => EDGE[(r.next_u32() % EDGE.len() as u32) as usize],
            1 => (r.next_u32() & 0x807f_ffff) | ((0x76 + r.next_u32() % 20) << 23),
            _ => r.next_u32(),
        }
    }

    fn vector(r: &mut Rng) -> [u32; 4] {
        [lane(r), lane(r), lane(r), lane(r)]
    }

    fn regs(c: &mut Cpu) -> ([[u32; 4]; 8], [u32; 4], u32, [u64; 2]) {
        let mut vf = [[0; 4]; 8];
        for (i, v) in vf.iter_mut().enumerate() {
            *v = c.vu0().vf(i);
        }
        let acc = c.vu0().acc();
        let q = c.vu0().read_ctrl(22);
        (vf, acc, q, c.g[V0])
    }

    /// The old bodies' `vsub` of `vf4` from `vf3`, and its quadword in `v0`.
    fn sub_ops(c: &mut Cpu, a: [u32; 4], b: [u32; 4]) {
        c.vu0().set_vf(3, a);
        c.vu0().set_vf(4, b);
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        let d = c.vu0().vf(5);
        set_v0_quad(c, d);
    }

    #[test]
    fn vu_math_matches_vu0() {
        let mut old = crate::difftest::fresh();
        let mut new = crate::difftest::fresh();
        let mut r = Rng(0x5e20_0103);
        for case in 0..20_000 {
            for reg in 1..8 {
                let v = vector(&mut r);
                old.vu0().set_vf(reg, v);
                new.vu0().set_vf(reg, v);
            }
            let acc = vector(&mut r);
            old.vu0().set_acc(acc);
            new.vu0().set_acc(acc);
            let q = lane(&mut r);
            old.vu0().write_ctrl(22, q);
            new.vu0().write_ctrl(22, q);
            let (a, mut b) = (vector(&mut r), vector(&mut r));
            if case % 3 != 2 {
                // `listener_delta`: the position's w is 0.
                b[3] = 0;
            }
            sub_ops(&mut old, a, b);
            let delta = vsub(a.map(VuF32), b.map(VuF32));
            if case % 3 == 0 {
                // A sphere or ellipsoid: the difference alone.
                delta.leave(&mut new);
            } else {
                // A zone, or the refresh test: then its length.
                let d = old.vu0().vf(5);
                old.vu0().set_vf(3, d);
                old.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                old.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                old.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                old.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                old.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                old.vu0().sqrt(4, 0);
                old.vu0().waitq();
                let q = old.vu0().read_ctrl(22);
                let len = delta.length(&mut new);
                assert_eq!(len.0, q, "{a:x?} {b:x?}");
            }
            assert_eq!(regs(&mut old), regs(&mut new), "{a:x?} {b:x?}");
        }
    }
}
