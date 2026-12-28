//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-16`): the spline reader, the debug-menu world check,
//! the trigger volume boundary-point search, the bounded-camera rider reset and the debug-menu
//! item dispatch.
//!
//! Guest objects stay in RAM where the register-level code reads them, through named offsets;
//! the camera target's rider is typed state (`camera_target::target_rider`, adopted in
//! `GameCamera_Init`).
//! Calls into code that is still register-level (the trigger volume's virtual slots, the
//! target's virtual slots, the rider's index query, `Math_Atan`, `Math_SinCos`, `logf`, the
//! string/BigFile constructors and destructors, `World_SdbHasSections` and the BE queries) stay
//! `gcall`/`call_ptr`s by address so the call logs match the old bodies'. Scratch buffers that
//! a callee fills (`boundBox`, the target position/forward vectors, the sine/cosine pair, the
//! BXString/BigFile/section-name records) live in a frame of the old size and offsets below
//! `sp`; `sp` is restored afterwards.
//!
//! Floats: the FPU arithmetic and the inlined `atan2`/wrap sequences go through [`FpuF32`] in
//! the old operation order; the VU0 macro vector arithmetic goes through [`VuF32`] lane by lane
//! in the old instruction order. The `.gp` constants are read from guest memory where the old
//! bodies read them. Whole 64-bit lanes are kept where the old bodies compare or forward them
//! (the spline reader results, the full `containsPoint`/`strcasecmp`/`World_SdbHasSections`
//! answers, the boundary return pointer, the rider index key, the BE pointers and the update
//! answers).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside guest-state loops, stack
//! frames except the scratch buffers above, callee-saved spills, VU0 register/accumulator
//! leftovers, FCC leftovers and the stale argument registers the old bodies leave for callees
//! that do not read them. Kernel services: none.

use crate::abi::{arg, arg64, farg, set_reg, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::camera_target::target_rider;

type R<T> = Result<T, Unwound>;
/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

const NO_ARGS: [u32; 0] = [];

// --- Shared helpers. ---------------------------------------------------------------------------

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

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x
/// plus lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the old body's frame base); `sp`
/// is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

fn gp_f32(c: &mut Cpu, off: u32) -> FpuF32 {
    let a = (c.g[GP][0] as u32).wrapping_sub(off);
    rdf(c, a)
}

/// Call `f` with four whole 64-bit register arguments and keep its whole `v0`.
fn call_full_args(c: &mut Cpu, f: u32, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    c.g[A0][0] = a0;
    c.g[A1][0] = a1;
    c.g[A2][0] = a2;
    c.g[A3][0] = a3;
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call `f(a0, a1)` with sign-extended 32-bit arguments and keep its whole `v0`.
fn call_full2(c: &mut Cpu, f: u32, a0: u32, a1: u32) -> R<u64> {
    call_full_args(c, f, sx(a0), sx(a1), 0, 0)
}

/// Call `f(a0, a1, a2)` with sign-extended 32-bit arguments and keep its whole `v0`.
fn call_full3(c: &mut Cpu, f: u32, a0: u32, a1: u32, a2: u32) -> R<u64> {
    call_full_args(c, f, sx(a0), sx(a1), sx(a2), 0)
}

// --- CameraTrigger_ReadSpline (0x171d58). ------------------------------------------------------

/// `cCTSpline*` allocation (`operator new`, `0x00317d70`), the zero/scale constants and the
/// `get_t3Vector` / `get_float` stream readers.
const SPLINE_ALLOC: u32 = 0x0031_7d70;
const SPLINE_TAG: u32 = 0x0045_c170; // 0x460000 - 0x3e90
const SPLINE_VTABLE: u32 = 0x0045_c3f0; // 0x460000 - 0x3c10
const ZERO_VECTOR: u32 = 0x004f_f0d8; // 0x500000 - 0xf28
const GET_T3_VECTOR: u32 = 0x002d_25a0;
const GET_FLOAT: u32 = 0x002d_2510;

// The cCTSpline object (`sCTBoundObjG` + four points): centre/position at +0, orientation at
// +0xc..+0x14, scale at +0x18, vtable at +0x24, points at +0x28, +0x34, +0x40, +0x4c.
const SPLINE_OBJECT_VTABLE: u32 = 0x24;
const SPLINE_POINT0: u32 = 0x28;
const POINT_BYTES: u32 = 12;

fn copy12(c: &mut Cpu, dst: u32, src: u32) {
    let w0 = rd32(c, src);
    let w1 = rd32(c, src.wrapping_add(4));
    let w2 = rd32(c, src.wrapping_add(8));
    wr32(c, dst, w0);
    wr32(c, dst.wrapping_add(4), w1);
    wr32(c, dst.wrapping_add(8), w2);
}

/// The vtable accessor at `slot_off` (delta at `slot_off`, function at `slot_off + 4`): call it
/// with `this = obj + delta` and keep its whole 64-bit answer.
fn spline_accessor_full(c: &mut Cpu, obj: u32, slot_off: u32) -> R<u64> {
    let vt = rd32(c, obj.wrapping_add(SPLINE_OBJECT_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot_off)) as u32;
    let f = rd32(c, vt.wrapping_add(slot_off).wrapping_add(4));
    call_full_args(c, f, sx(obj.wrapping_add(delta)), 0, 0, 0)
}

/// `int get_camspline(reader, out)` (0x171d58): allocate and construct a spline trigger
/// (`str_Camera_Trigger_Spline`, 0x58 bytes: zero position, zero angles, scale 1, vtable
/// 0x45c3f0, four zero points), store it in `*out`, then read position, scale, heading, pitch,
/// roll and the four points through the object's accessors and return the bytes read sum.
pub fn camera_trigger_read_spline(c: &mut Cpu, reader: u32, out: u32) -> R<u32> {
    let obj = gcall(c, SPLINE_ALLOC, [0x58, SPLINE_TAG, 0, 0])?;

    // Constructor: vtable first, zero position, zero angles, scale 1 (stored through the old
    // stack words), vtable again, then the four zero points.
    wr32(c, obj.wrapping_add(SPLINE_OBJECT_VTABLE), SPLINE_VTABLE);
    copy12(c, obj, ZERO_VECTOR);
    wr32(c, obj.wrapping_add(0x0c), 0);
    wr32(c, obj.wrapping_add(0x10), 0);
    wr32(c, obj.wrapping_add(0x14), 0);
    for off in [0x18u32, 0x1c, 0x20] {
        wr32(c, obj.wrapping_add(off), 0x3f80_0000);
    }
    wr32(c, obj.wrapping_add(SPLINE_OBJECT_VTABLE), SPLINE_VTABLE);
    for i in 0..4u32 {
        let at = SPLINE_POINT0.wrapping_add(i * POINT_BYTES);
        copy12(c, obj.wrapping_add(at), ZERO_VECTOR);
    }
    wr32(c, out, obj);

    let p = spline_accessor_full(c, obj, 0x08)?;
    let mut n = call_full_args(c, GET_T3_VECTOR, sx(reader), p, 0, 0)? as u32;
    let obj = rd32(c, out);
    let p = spline_accessor_full(c, obj, 0x28)?;
    n = n.wrapping_add(call_full_args(c, GET_T3_VECTOR, sx(reader), p, 0, 0)? as u32);
    for slot in [0x10u32, 0x18, 0x20] {
        let obj = rd32(c, out);
        let p = spline_accessor_full(c, obj, slot)?;
        n = n.wrapping_add(call_full_args(c, GET_FLOAT, sx(reader), p, 0, 0)? as u32);
    }
    for i in 0..4u32 {
        let obj = rd32(c, out);
        let dst = obj.wrapping_add(SPLINE_POINT0.wrapping_add(i * POINT_BYTES));
        let v = call_full_args(c, GET_T3_VECTOR, sx(reader), sx(dst), 0, 0)? as u32;
        n = n.wrapping_add(v);
    }
    Ok(n)
}

// --- DebugMenu_AddWorldIfMissing (0x17a830). ---------------------------------------------------

const STRCASECMP: u32 = 0x0041_aa88;
const BXSTRING_COPY: u32 = 0x0031_82d8;
const BXSTRING_PREFIX: u32 = 0x0031_86d0;
const BXSTRING_DTOR: u32 = 0x0031_8260;
const BXSTRING_ADD_BIG: u32 = 0x0031_8630;
const BIGFILE_CTOR: u32 = 0x0031_68b0;
const BIGFILE_DTOR: u32 = 0x0031_68e8;
const VALID_MAP: u32 = 0x003a_6948;
const WORLD_PREFIX: u32 = 0x0045_ce20; // 0x460000 - 0x31e0
const BIG_SUFFIX: u32 = 0x004a_1298;

const LOCATION_ROW_BYTES: u32 = 0x8c;
const LOCATION_FILE: u32 = 0x04;
const LOCATION_BIGFILE: u32 = 0x44;

/// `int DebugMenu_AddWorldIfMissing(self, name, tag)` (0x17a830; reference
/// `cTrackFileMan_checkLocation`): return 0 when a location row already lists `name` and `tag`
/// (case-insensitive, rows 0x8c bytes with the inline names at +4/+0x44). Otherwise build
/// `data/worlds/<tag>` and `data/worlds/<tag>.big` with the BXString helpers, open the big file,
/// ask `World_SdbHasSections` about the one section `name` and return its `bFound` word (0 when
/// the lookup fails).
pub fn debug_menu_add_world_if_missing(c: &mut Cpu, this: u32, name: u32, tag: u32) -> R<u32> {
    framed(c, 0xb0, |c, frame| {
        let base = frame;
        let s = frame.wrapping_add(0x10);
        let bf = frame.wrapping_add(0x20);
        let nm = frame.wrapping_add(0x30);

        let count = c.lw(this) as i64;
        if count > 0 {
            let mut i: u32 = 0;
            let mut file = this.wrapping_add(LOCATION_FILE);
            let mut big = this.wrapping_add(LOCATION_BIGFILE);
            loop {
                let r = call_full2(c, STRCASECMP, name, file)?;
                if r == 0 {
                    let r2 = call_full2(c, STRCASECMP, tag, big)?;
                    if r2 == 0 {
                        return Ok(0);
                    }
                }
                let count = c.lw(this) as i64;
                i = i.wrapping_add(1);
                file = file.wrapping_add(LOCATION_ROW_BYTES);
                big = big.wrapping_add(LOCATION_ROW_BYTES);
                if !((sx(i) as i64) < count) {
                    break;
                }
            }
        }

        gcall(c, BXSTRING_COPY, [s, tag])?;
        gcall(c, BXSTRING_PREFIX, [base, WORLD_PREFIX, s])?;
        gcall(c, BXSTRING_DTOR, [s, 2])?;
        gcall(c, BXSTRING_ADD_BIG, [s, base, BIG_SUFFIX])?;
        let work_str = rd32(c, s);
        gcall(c, BIGFILE_CTOR, [bf, work_str, 0x100])?;
        gcall(c, BXSTRING_DTOR, [s, 2])?;

        let base_ptr = rd32(c, base);
        wr32(c, nm, name);
        let any = call_full3(c, VALID_MAP, base_ptr, 1, nm)?;
        let found = rd32(c, nm.wrapping_add(4));
        let result = if any == 0 { 0 } else { found };
        gcall(c, BIGFILE_DTOR, [bf, 2])?;
        gcall(c, BXSTRING_DTOR, [base, 2])?;
        Ok(result)
    })
}

// --- CameraTrigger_FindBoundaryPoint (0x171fa8). -----------------------------------------------

const LOGF: u32 = 0x0040_da10;
const VOLUME_VTABLE: u32 = 0x24;
const VOLUME_BOX_SLOT: u32 = 0x30;
const VOLUME_CONTAINS_SLOT: u32 = 0x38;

/// `t4Vector* CameraTrigger_FindBoundaryPoint(out, vol, pos, step)` (0x171fa8): get the volume's
/// bounding box (slot 6), take its centre, grow a probe from `pos` along `pos - centre` in
/// doublings while the volume contains it (slot 7), then bisect the last-inside/first-outside
/// bracket `(int)logf(distance / step) + 1` times and write the outside endpoint to `out`.
pub fn camera_trigger_find_boundary_point(
    c: &mut Cpu,
    out: u32,
    vol: u32,
    pos: u32,
    step: FpuF32,
) -> R<()> {
    framed(c, 0xc0, |c, frame| {
        // Volume box into frame+0x10 (min) and frame+0x20 (max).
        let vt = rd32(c, vol.wrapping_add(VOLUME_VTABLE));
        let box_delta = c.lh(vt.wrapping_add(VOLUME_BOX_SLOT)) as u32;
        let box_fn = rd32(c, vt.wrapping_add(VOLUME_BOX_SLOT).wrapping_add(4));
        let box_out = frame.wrapping_add(0x10);
        gcall(c, box_fn, [box_out, vol.wrapping_add(box_delta)])?;

        let min = rdq(c, frame.wrapping_add(0x10));
        let max = rdq(c, frame.wrapping_add(0x20));
        let center = vscale(vadd(min, max), VuF32(0x3f00_0000));
        let pos_v = rdq(c, pos);
        let dir = vsub(pos_v, center);
        let mut a = pos_v;
        let mut b = center;
        let mut k = FpuF32(0x4000_0000);

        loop {
            wrq(c, frame.wrapping_add(0x20), a);
            let vt = rd32(c, vol.wrapping_add(VOLUME_VTABLE));
            let delta = c.lh(vt.wrapping_add(VOLUME_CONTAINS_SLOT)) as u32;
            let f = rd32(c, vt.wrapping_add(VOLUME_CONTAINS_SLOT).wrapping_add(4));
            let inside = call_full2(c, f, vol.wrapping_add(delta), frame.wrapping_add(0x20))? != 0;
            if !inside {
                break;
            }
            b = a;
            let off = vscale(dir, VuF32(k.0));
            k = k + k;
            a = vadd(center, off);
        }

        let diff = vsub(a, b);
        let len = VuF32::sqrt(vdot(diff, diff));
        let quotient = FpuF32(len.0).div(step);
        c.f[12] = quotient.0;
        gcall(c, LOGF, NO_ARGS)?;
        let n = FpuF32(c.f[0]).to_i32().wrapping_add(1);

        if n > 0 {
            let mut steps = n;
            while steps > 0 {
                let mid = vscale(vadd(a, b), VuF32(0x3f00_0000));
                let mid_at = frame.wrapping_add(0x40);
                wrq(c, mid_at, mid);
                let vt = rd32(c, vol.wrapping_add(VOLUME_VTABLE));
                let delta = c.lh(vt.wrapping_add(VOLUME_CONTAINS_SLOT)) as u32;
                let f = rd32(c, vt.wrapping_add(VOLUME_CONTAINS_SLOT).wrapping_add(4));
                let r = call_full2(c, f, vol.wrapping_add(delta), mid_at)?;
                if r == 0 {
                    a = mid;
                } else {
                    b = mid;
                }
                steps -= 1;
            }
        }

        wrq(c, out, a);
        Ok(())
    })
}

// --- BoundedCameraAlgorithmBase_ResetForRider (0x1732e8). --------------------------------------

const MATH_ATAN: u32 = 0x0031_c228;
const MATH_SIN_COS: u32 = 0x0031_be50;
const WORLD_UP: u32 = 0x004f_f160;

const SELF_TARGET: u32 = 0x30;
const SELF_VTABLE: u32 = 0x10;
const SELF_EYE: u32 = 0x40;
const SELF_HEADING: u32 = 0x50;
const SELF_PITCH: u32 = 0x54;
const SELF_PITCH_SCALE: u32 = 0x58;
const SELF_HEIGHT: u32 = 0x6c;
const SELF_IDEAL_DIST: u32 = 0x70;
const SELF_LEAD_DIST: u32 = 0x74;
const SELF_PITCH_LIMIT: u32 = 0x78;

/// The camera target's rider (`RiderCameraTarget::rider`, `+0x4`); only fixtures write it raw.
#[cfg(test)]
const TARGET_OWNER: u32 = 0x4;
const RIDER_OBJECT: u32 = 0x6c0;
const RIDER_INDEX_SLOT: u32 = 0x38;
const TARGET_POSITION_SLOT: u32 = 0x08;
const TARGET_FORWARD_SLOT: u32 = 0x20;
const UPDATE_SLOT: u32 = 0x28;

// `.gp`-relative angle constants (offsets below `gp`).
const LIT_HEADING_NEG_HALF_PI: u32 = 0x6428;
const LIT_HEADING_POS_HALF_PI: u32 = 0x6424;
const LIT_HEADING_PI_ADD: u32 = 0x6420;
const LIT_HEADING_PI_SUB: u32 = 0x641c;
const LIT_HEADING_INV_2PI: u32 = 0x6418;
const LIT_2PI: u32 = 0x6414;
const LIT_PITCH_NEG_HALF_PI: u32 = 0x6410;
const LIT_PITCH_POS_HALF_PI: u32 = 0x640c;
const LIT_PITCH_PI_ADD: u32 = 0x6408;
const LIT_PITCH_PI_SUB: u32 = 0x6404;
const LIT_DEG_TO_RAD: u32 = 0x6400;
const LIT_INV_2PI: u32 = 0x63fc;
const LIT_WRAP_2PI: u32 = 0x63f8;

/// `void BoundedCameraAlgorithmBase_ResetForRider(this, key)` (0x1732e8): if the rider's AI
/// index (`key`, compared as the whole 64-bit value) matches, read the target position (slot 1)
/// and forward vector (slot 4), place the focus at position + worldUp*HeightOffset +
/// forward*LeadDistance, derive heading/pitch from the forward vector with the two inlined
/// `atan2`s and angle wraps, place the eye at focus - dir*IdealDist and call update (slot 5).
pub fn bounded_camera_algorithm_base_reset_for_rider(c: &mut Cpu, this: u32, key: u64) -> R<()> {
    framed(c, 0xc0, |c, frame| {
        let target = rd32(c, this.wrapping_add(SELF_TARGET));
        let owner = target_rider(c, target);
        let rider = owner.wrapping_add(RIDER_OBJECT);
        let rider_vt = rd32(c, rider);
        let rider_delta = c.lh(rider_vt.wrapping_add(RIDER_INDEX_SLOT)) as u32;
        let index_fn = rd32(c, rider_vt.wrapping_add(RIDER_INDEX_SLOT).wrapping_add(4));
        let got = call_full_args(c, index_fn, sx(rider.wrapping_add(rider_delta)), 0, 0, 0)?;
        if got != key {
            return Ok(());
        }

        let out_buf = frame.wrapping_add(0x30);

        let target = rd32(c, this.wrapping_add(SELF_TARGET));
        let vt = rd32(c, target);
        let delta = c.lh(vt.wrapping_add(TARGET_POSITION_SLOT)) as u32;
        let fn_pos = rd32(c, vt.wrapping_add(TARGET_POSITION_SLOT).wrapping_add(4));
        gcall(c, fn_pos, [out_buf, target.wrapping_add(delta)])?;
        let pos_v = rdq(c, out_buf);

        let target = rd32(c, this.wrapping_add(SELF_TARGET));
        wrq(c, frame, pos_v);
        let vt = rd32(c, target);
        let delta = c.lh(vt.wrapping_add(TARGET_FORWARD_SLOT)) as u32;
        let fn_fwd = rd32(c, vt.wrapping_add(TARGET_FORWARD_SLOT).wrapping_add(4));
        gcall(c, fn_fwd, [out_buf, target.wrapping_add(delta)])?;
        let front = rdq(c, out_buf);
        let height = rdf(c, this.wrapping_add(SELF_HEIGHT));
        wrq(c, frame.wrapping_add(0x10), front);

        let up = rdq(c, WORLD_UP);
        let mut a = vadd(pos_v, vscale(up, VuF32(height.0)));
        let lead = rdf(c, this.wrapping_add(SELF_LEAD_DIST));
        a = vadd(a, vscale(front, VuF32(lead.0)));

        let bx = FpuF32(front[0].0);
        let by = FpuF32(front[1].0);
        let bz = FpuF32(front[2].0);
        let zero = FpuF32::ZERO;

        // Heading: atan2(b.y, b.x) with the zero-x and negative-x quadrant corrections.
        let heading = if bx.eq_s(zero) {
            if by.eq_s(zero) {
                by
            } else if zero.le(by) {
                gp_f32(c, LIT_HEADING_POS_HALF_PI)
            } else {
                gp_f32(c, LIT_HEADING_NEG_HALF_PI)
            }
        } else {
            c.f[12] = by.div(bx).0;
            gcall(c, MATH_ATAN, NO_ARGS)?;
            let atan = FpuF32(c.f[0]);
            if bx.lt(zero) {
                if zero.lt(by) {
                    atan + gp_f32(c, LIT_HEADING_PI_ADD)
                } else {
                    atan - gp_f32(c, LIT_HEADING_PI_SUB)
                }
            } else {
                atan
            }
        };

        // Heading wrap: h - floor(h / 2pi + 0.5) * 2pi.
        let scaled = heading * gp_f32(c, LIT_HEADING_INV_2PI) + FpuF32(0x3f00_0000);
        let trunc = FpuF32::from_i32(scaled.to_i32());
        let floor = if scaled.lt(trunc) {
            trunc - FpuF32(0x3f80_0000)
        } else {
            trunc
        };
        let wrapped_heading = heading - floor * gp_f32(c, LIT_2PI);

        // Horizontal length and the pitch atan2.
        let len = (bx * bx + by * by).sqrt();
        wrf(c, this.wrapping_add(SELF_HEADING), wrapped_heading);

        let pitch_angle = if !len.eq_s(zero) {
            c.f[12] = bz.div(len).0;
            gcall(c, MATH_ATAN, NO_ARGS)?;
            let atan = FpuF32(c.f[0]);
            if len.lt(zero) {
                if zero.lt(bz) {
                    atan + gp_f32(c, LIT_PITCH_PI_ADD)
                } else {
                    atan - gp_f32(c, LIT_PITCH_PI_SUB)
                }
            } else {
                atan
            }
        } else if bz.eq_s(zero) {
            bz
        } else if zero.le(bz) {
            gp_f32(c, LIT_PITCH_POS_HALF_PI)
        } else {
            gp_f32(c, LIT_PITCH_NEG_HALF_PI)
        };

        // Pitch wrap and store.
        let pitch_limit = rdf(c, this.wrapping_add(SELF_PITCH_LIMIT));
        let pitch_scale = rdf(c, this.wrapping_add(SELF_PITCH_SCALE));
        let mm = (-pitch_limit) * gp_f32(c, LIT_DEG_TO_RAD);
        let raw_pitch = pitch_angle * (-pitch_scale) + mm;
        let shifted = raw_pitch * gp_f32(c, LIT_INV_2PI) + FpuF32(0x3f00_0000);
        let trunc = FpuF32::from_i32(shifted.to_i32());
        let floor = if shifted.lt(trunc) {
            trunc - FpuF32(0x3f80_0000)
        } else {
            trunc
        };
        let wrapped_pitch = raw_pitch - floor * gp_f32(c, LIT_WRAP_2PI);

        let heading_now = rdf(c, this.wrapping_add(SELF_HEADING));
        wrf(c, this.wrapping_add(SELF_PITCH), wrapped_pitch);

        // SinCos(heading) and SinCos(-pitch) into the scratch frame.
        let sin_cos = frame.wrapping_add(0x60);
        c.f[12] = heading_now.0;
        gcall(c, MATH_SIN_COS, [sin_cos, frame.wrapping_add(0x64)])?;
        let pitch_now = rdf(c, this.wrapping_add(SELF_PITCH));
        c.f[12] = (-pitch_now).0;
        gcall(
            c,
            MATH_SIN_COS,
            [frame.wrapping_add(0x68), frame.wrapping_add(0x6c)],
        )?;

        let c1 = rdf(c, frame.wrapping_add(0x6c));
        let c0 = rdf(c, frame.wrapping_add(0x64));
        let s0 = rdf(c, frame.wrapping_add(0x60));
        let s1 = rdf(c, frame.wrapping_add(0x68));
        let dir_x = c1 * c0;
        let dir_y = c1 * s0;
        let dir_z = -s1;
        let ideal = rdf(c, this.wrapping_add(SELF_IDEAL_DIST));
        let dir = [VuF32(dir_x.0), VuF32(dir_y.0), VuF32(dir_z.0), VuF32::ZERO];
        let scaled_dir = vscale(dir, VuF32(ideal.0));
        let eye = vsub(a, scaled_dir);

        let vt = rd32(c, this.wrapping_add(SELF_VTABLE));
        wrq(c, this.wrapping_add(SELF_EYE), eye);
        let update_delta = c.lh(vt.wrapping_add(UPDATE_SLOT)) as u32;
        let update_fn = rd32(c, vt.wrapping_add(UPDATE_SLOT).wrapping_add(4));
        gcall(c, update_fn, [this.wrapping_add(update_delta)])?;
        Ok(())
    })
}

// --- DebugMenu_DispatchItemOp (0x17a158). ------------------------------------------------------

const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const STATION_TRACK_BY_INDEX: u32 = 0x0014_4cc0;

/// `int DebugMenu_DispatchItemOp(menu, index, kind)` (0x17a158; reference
/// `cTrackFileMan_legalTrackMode`): for a valid index, return whether the row's location id is
/// legal for `kind` (0: <5, 1: 5..7, 2: 8..10, 3: 11..13, 5/6: 14..16, 4: the BE station-track
/// test returns 0). Invalid index or kind returns 0.
pub fn debug_menu_dispatch_item_op(c: &mut Cpu, this: u32, idx: i64, kind: u64) -> R<u32> {
    if idx < 0 {
        return Ok(0);
    }
    let count = c.lw(this) as i64;
    if !(idx < count) {
        return Ok(0);
    }
    if !(kind < 7) {
        return Ok(0);
    }
    let row = this.wrapping_add((idx as i32 as u32).wrapping_mul(LOCATION_ROW_BYTES));
    let loc_id = c.lw(row.wrapping_add(0x84));
    let ok = match kind {
        0 => loc_id < 5,
        1 => sx((loc_id as u32).wrapping_sub(5)) < 3,
        2 => sx((loc_id as u32).wrapping_sub(8)) < 3,
        3 => sx((loc_id as u32).wrapping_sub(11)) < 3,
        5 | 6 => sx((loc_id as u32).wrapping_sub(14)) < 3,
        4 => {
            let be = call_full_args(c, BELIBRARY_GET_INSTANCE, 0, 0, 0, 0)?;
            let iface = call_full_args(c, BELIBRARY_GET_INTERFACE, be, 0, 0, 0)?;
            let matched = call_full_args(c, STATION_TRACK_BY_INDEX, iface, loc_id, 0, 0)?;
            matched == 0
        }
        _ => false,
    };
    Ok(if ok { 1 } else { 0 })
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_camera_trigger_read_spline(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_read_spline(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_debug_menu_add_world_if_missing(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debug_menu_add_world_if_missing(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_camera_trigger_find_boundary_point(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let out_full = arg64(c, 0);
    let r =
        camera_trigger_find_boundary_point(c, out_full as u32, arg(c, 1), arg(c, 2), farg(c, 0));
    if r.is_ok() {
        set_reg(c, V0, out_full);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bounded_camera_algorithm_base_reset_for_rider(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bounded_camera_algorithm_base_reset_for_rider(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_debug_menu_dispatch_item_op(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debug_menu_dispatch_item_op(c, arg(c, 0), arg64(c, 1) as i64, arg64(c, 2));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_1d58,
        a_camera_trigger_read_spline,
        "CameraTrigger_ReadSpline",
    ),
    (
        0x0017_a830,
        a_debug_menu_add_world_if_missing,
        "DebugMenu_AddWorldIfMissing",
    ),
    (
        0x0017_1fa8,
        a_camera_trigger_find_boundary_point,
        "CameraTrigger_FindBoundaryPoint",
    ),
    (
        0x0017_32e8,
        a_bounded_camera_algorithm_base_reset_for_rider,
        "BoundedCameraAlgorithmBase_ResetForRider",
    ),
    (
        0x0017_a158,
        a_debug_menu_dispatch_item_op,
        "DebugMenu_DispatchItemOp",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::camera_target::RiderCameraTarget;

    const GATE: u32 = DATA + 0x4840;
    const MAGIC: u32 = 0x5e32_0015;
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;

    // --- Shared fakes --------------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident, $target:expr, $shard:ident, $slot:ident, $gen:ident, $after:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), ssx3_ee::$shard::$gen);
                }
                let ra = c.g[RA][0] as u32;
                $after(c, ra);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    // ReadSpline fakes.
    const RSPL_BLOCK: u32 = FIX + 0x1000;

    fn after_alloc(c: &mut Cpu, _ra: u32) {
        c.g[V0][0] = RSPL_BLOCK as u64;
    }

    fn after_t3vec(c: &mut Cpu, _ra: u32) {
        c.g[V0][0] = 12;
    }

    fn after_float(c: &mut Cpu, _ra: u32) {
        c.g[V0][0] = 4;
    }

    gated!(
        fake_alloc,
        0x0031_7d70,
        s10,
        OVERRIDE_00317D70,
        f_00317d70__generated,
        after_alloc
    );
    gated!(
        fake_t3vec,
        0x002d_25a0,
        s09,
        OVERRIDE_002D25A0,
        f_002d25a0__generated,
        after_t3vec
    );
    gated!(
        fake_float,
        0x002d_2510,
        s09,
        OVERRIDE_002D2510,
        f_002d2510__generated,
        after_float
    );

    // AddWorldIfMissing fakes.
    const ADW_CTRL: u32 = FIX + 0x500;
    const ADW_PATH: u32 = FIX + 0x600;

    fn read64_at(c: &mut Cpu, a: u32) -> u64 {
        let lo = c.bus.read32(a) as u64;
        let hi = c.bus.read32(a.wrapping_add(4)) as u64;
        lo | (hi << 32)
    }

    fn cstr_eq_ci(c: &mut Cpu, mut a: u32, mut b: u32) -> bool {
        for _ in 0..256 {
            let x = c.bus.read8(a);
            let y = c.bus.read8(b);
            let lx = if x.is_ascii_uppercase() { x + 32 } else { x };
            let ly = if y.is_ascii_uppercase() { y + 32 } else { y };
            if lx != ly {
                return false;
            }
            if x == 0 {
                return true;
            }
            a = a.wrapping_add(1);
            b = b.wrapping_add(1);
        }
        false
    }

    fn after_strcasecmp(c: &mut Cpu, _ra: u32) {
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let eq = cstr_eq_ci(c, a0, a1);
        let v = if eq {
            read64_at(c, ADW_CTRL + 0x10)
        } else {
            read64_at(c, ADW_CTRL + 0x18)
        };
        c.g[V0][0] = v;
    }

    fn after_bx_copy(c: &mut Cpu, _ra: u32) {
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        wr32(c, a0, a1);
        c.g[V0][0] = 0;
    }

    fn after_bx_prefix(c: &mut Cpu, _ra: u32) {
        let a0 = c.g[A0][0] as u32;
        let s = c.g[A2][0] as u32;
        let sv = c.bus.read32(s);
        wr32(c, a0, sv ^ ADW_PATH);
        c.g[V0][0] = 0;
    }

    fn after_bx_dtor(c: &mut Cpu, _ra: u32) {
        let a0 = c.g[A0][0] as u32;
        wr32(c, a0, 0);
        c.g[V0][0] = 0;
    }

    fn after_bx_add_big(c: &mut Cpu, _ra: u32) {
        let a0 = c.g[A0][0] as u32;
        wr32(c, a0, ADW_PATH);
        c.g[V0][0] = 0;
    }

    fn after_big_ctor(c: &mut Cpu, _ra: u32) {
        let a0 = c.g[A0][0] as u32;
        wr32(c, a0, 0);
        c.g[V0][0] = 0;
    }

    fn after_big_dtor(c: &mut Cpu, _ra: u32) {
        let a0 = c.g[A0][0] as u32;
        wr32(c, a0, 0);
        c.g[V0][0] = 0;
    }

    fn after_valid_map(c: &mut Cpu, _ra: u32) {
        let a2 = c.g[A2][0] as u32;
        let bfound = c.bus.read32(ADW_CTRL + 0x20);
        wr32(c, a2.wrapping_add(4), bfound);
        c.g[V0][0] = read64_at(c, ADW_CTRL + 0x28);
    }

    gated!(
        fake_strcasecmp,
        0x0041_aa88,
        s15,
        OVERRIDE_0041AA88,
        f_0041aa88__generated,
        after_strcasecmp
    );
    gated!(
        fake_bx_copy,
        0x0031_82d8,
        s10,
        OVERRIDE_003182D8,
        f_003182d8__generated,
        after_bx_copy
    );
    gated!(
        fake_bx_prefix,
        0x0031_86d0,
        s10,
        OVERRIDE_003186D0,
        f_003186d0__generated,
        after_bx_prefix
    );
    gated!(
        fake_bx_dtor,
        0x0031_8260,
        s10,
        OVERRIDE_00318260,
        f_00318260__generated,
        after_bx_dtor
    );
    gated!(
        fake_bx_add_big,
        0x0031_8630,
        s10,
        OVERRIDE_00318630,
        f_00318630__generated,
        after_bx_add_big
    );
    gated!(
        fake_big_ctor,
        0x0031_68b0,
        s10,
        OVERRIDE_003168B0,
        f_003168b0__generated,
        after_big_ctor
    );
    gated!(
        fake_big_dtor,
        0x0031_68e8,
        s10,
        OVERRIDE_003168E8,
        f_003168e8__generated,
        after_big_dtor
    );
    gated!(
        fake_valid_map,
        0x003a_6948,
        s13,
        OVERRIDE_003A6948,
        f_003a6948__generated,
        after_valid_map
    );

    // FindBoundaryPoint / ResetForRider logf, Math_Atan and Math_SinCos fakes.
    const FIND_CTRL: u32 = FIX + 0x1800;

    fn after_logf(c: &mut Cpu, _ra: u32) {
        c.f[0] = c.bus.read32(FIND_CTRL + 0x10);
    }

    gated!(
        fake_logf,
        0x0040_da10,
        s15,
        OVERRIDE_0040DA10,
        f_0040da10__generated,
        after_logf
    );

    fn after_atan(c: &mut Cpu, _ra: u32) {
        let x = FpuF32(c.f[12]);
        let y = x * FpuF32(0x3f00_0000) + FpuF32(0x3e80_0000);
        c.f[0] = y.0;
    }

    fn after_sincos(c: &mut Cpu, _ra: u32) {
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let a = FpuF32(c.f[12]);
        let sin = a * FpuF32(0x3e80_0000) + FpuF32(0x3e00_0000);
        let cos = FpuF32(0x3f40_0000) - a * FpuF32(0x3e00_0000);
        wr32(c, a0, sin.0);
        wr32(c, a1, cos.0);
    }

    gated!(
        fake_atan,
        0x0031_c228,
        s10,
        OVERRIDE_0031C228,
        f_0031c228__generated,
        after_atan
    );
    gated!(
        fake_sincos,
        0x0031_be50,
        s10,
        OVERRIDE_0031BE50,
        f_0031be50__generated,
        after_sincos
    );

    // DispatchItemOp fakes.
    const DSP_CTRL: u32 = FIX + 0x2000;

    fn after_getbe(c: &mut Cpu, _ra: u32) {
        c.g[V0][0] = read64_at(c, DSP_CTRL);
    }

    fn after_getiface(c: &mut Cpu, _ra: u32) {
        c.g[V0][0] = read64_at(c, DSP_CTRL + 8);
    }

    fn after_station(c: &mut Cpu, _ra: u32) {
        c.g[V0][0] = read64_at(c, DSP_CTRL + 16);
    }

    gated!(
        fake_getbe,
        0x0014_dc80,
        s01,
        OVERRIDE_0014DC80,
        f_0014dc80__generated,
        after_getbe
    );
    gated!(
        fake_getiface,
        0x0014_dd58,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        after_getiface
    );
    gated!(
        fake_station,
        0x0014_4cc0,
        s01,
        OVERRIDE_00144CC0,
        f_00144cc0__generated,
        after_station
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                fakes::prev_cell(fake_alloc),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D25A0),
                fake_t3vec,
                fakes::prev_cell(fake_t3vec),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D2510),
                fake_float,
                fakes::prev_cell(fake_float),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041AA88),
                fake_strcasecmp,
                fakes::prev_cell(fake_strcasecmp),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_003182D8),
                fake_bx_copy,
                fakes::prev_cell(fake_bx_copy),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_003186D0),
                fake_bx_prefix,
                fakes::prev_cell(fake_bx_prefix),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00318260),
                fake_bx_dtor,
                fakes::prev_cell(fake_bx_dtor),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00318630),
                fake_bx_add_big,
                fakes::prev_cell(fake_bx_add_big),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_003168B0),
                fake_big_ctor,
                fakes::prev_cell(fake_big_ctor),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_003168E8),
                fake_big_dtor,
                fakes::prev_cell(fake_big_dtor),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A6948),
                fake_valid_map,
                fakes::prev_cell(fake_valid_map),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040DA10),
                fake_logf,
                fakes::prev_cell(fake_logf),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031C228),
                fake_atan,
                fakes::prev_cell(fake_atan),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031BE50),
                fake_sincos,
                fakes::prev_cell(fake_sincos),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_getbe,
                fakes::prev_cell(fake_getbe),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_getiface,
                fakes::prev_cell(fake_getiface),
            );
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144CC0),
                fake_station,
                fakes::prev_cell(fake_station),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Helpers -------------------------------------------------------------------------------

    fn put_cstr(c: &mut Cpu, at: u32, s: &str) {
        for (i, b) in s.bytes().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write32(at, v as u32);
        c.bus.write32(at.wrapping_add(4), (v >> 32) as u32);
    }

    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 8 == 0 {
            r.edge_f32()
        } else {
            const POOL: [f32; 12] = [
                0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 0.25, 3.5, 300.0, 0.0078125, 127.0,
            ];
            POOL[(r.next_u32() as usize) % POOL.len()].to_bits()
        }
    }

    // --- CameraTrigger_ReadSpline --------------------------------------------------------------

    const RSPL_OUT: u32 = FIX + 0x100;
    const RSPL_READER: u32 = FIX + 0x200;

    fn rspl_fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x0161_0001, 0);
        arm(c);
        c.pc = 0x0017_1d58;
        c.g[RA][0] = 0x0012_3450;
        c.g[A0][0] = sx(RSPL_READER);
        c.g[A1][0] = sx(RSPL_OUT);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.bus.write32(RSPL_OUT, r.next_u32());
        fill(c, &mut r, RSPL_BLOCK, 0x58 / 4);
        // The real zero vector global and the real cCTObject vtable.
        for i in 0..3u32 {
            c.bus.write32(0x004f_f0d8 + 4 * i, r.next_u32());
        }
        let deltas: [i16; 8] = [0, 4, -4, 0x10, -0x10, 0x40, -0x100, 0x200];
        let vt = 0x0045_c3f0;
        for (i, off) in [0x08u32, 0x28, 0x10, 0x18, 0x20].into_iter().enumerate() {
            let d = deltas[((seed as usize) + i * 3) % deltas.len()];
            c.bus.write16(vt + off, d as u16);
            c.bus.write32(vt + off + 4, fakes::FAKE + 0x10 * i as u32);
        }
    }

    fn old_read_spline(c: &mut Cpu) {
        ssx3_ee::s02::f_00171d58__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_read_spline(c: &mut Cpu) {
        a_camera_trigger_read_spline(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// `CameraTrigger_ReadSpline` against the generated body. Straight-line: allocator returns
    /// the fixture block, the constructor writes the vtable, zero vector, zero angles, scale 1
    /// and four zero points, `*out` is written, then the five accessors (deltas zero, positive
    /// and negative) and the six `get_t3Vector` and three `get_float` readers are called in the
    /// old order and their whole return values summed. Branches: none.
    #[test]
    fn camera_trigger_read_spline_boundary() {
        fakes::boundary(old_read_spline, new_read_spline, 150, &|c, seed| {
            rspl_fixture(c, seed);
        });
    }

    // --- DebugMenu_AddWorldIfMissing -----------------------------------------------------------

    const ADW_SELF: u32 = FIX + 0x100;
    const ADW_NAME: u32 = FIX + 0x400;
    const ADW_TAG: u32 = FIX + 0x420;

    fn adw_fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x0161_0002, 0);
        arm(c);
        c.pc = 0x0017_a830;
        c.g[RA][0] = 0x0012_3450;

        let rows = seed % 4;
        c.bus.write32(ADW_SELF, rows);
        put_cstr(c, ADW_NAME, "snow");
        put_cstr(c, ADW_TAG, "big");

        let mode = (seed / 4) % 5;
        for i in 0..rows {
            let (file, big) = match mode {
                0 => ("other", "other"),
                1 => ("snow", "other"),
                2 => ("other", "big"),
                3 => ("SNOW", "BIG"),
                _ => {
                    if i + 1 == rows {
                        ("sNow", "bIg")
                    } else {
                        ("other", "other")
                    }
                }
            };
            let row = ADW_SELF + 0x8c * i;
            put_cstr(c, row + LOCATION_FILE, file);
            put_cstr(c, row + LOCATION_BIGFILE, big);
        }

        put_cstr(c, ADW_PATH, "data/worlds/big.big");
        c.bus.write32(ADW_CTRL, ADW_PATH);
        let eq_ret = if seed % 13 == 0 {
            0x0000_0001_0000_0000u64
        } else {
            0
        };
        put64(c, ADW_CTRL + 0x10, eq_ret);
        put64(c, ADW_CTRL + 0x18, 1);
        let found = [0u32, 1, 2, 0xffff_ffff][((seed / 7) % 4) as usize];
        c.bus.write32(ADW_CTRL + 0x20, found);
        let any = if seed % 5 == 0 {
            0
        } else if seed % 11 == 0 {
            0x0000_0001_0000_0000u64
        } else {
            1
        };
        put64(c, ADW_CTRL + 0x28, any);
        let _ = r.next_u32();

        c.g[A0][0] = sx(ADW_SELF);
        c.g[A1][0] = sx(ADW_NAME);
        c.g[A2][0] = sx(ADW_TAG);
    }

    fn old_add_world(c: &mut Cpu) {
        ssx3_ee::s02::f_0017a830__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_add_world(c: &mut Cpu) {
        a_debug_menu_add_world_if_missing(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// `DebugMenu_AddWorldIfMissing` against the generated body. Branches: no rows / negative
    /// count guard; rows whose file differs (first strcasecmp nonzero), whose file matches but
    /// tag differs, and whose file and tag both match (early return 0); scan running off the end
    /// into the big-file path; `World_SdbHasSections` answering 0 (result 0) or nonzero with
    /// `bFound` 0/1/2/0xffffffff; whole 64-bit nonzero-only answers from strcasecmp and
    /// `World_SdbHasSections` (high word set). Not reached: event delivery at the loop back edge.
    #[test]
    fn debug_menu_add_world_if_missing_boundary() {
        fakes::boundary(old_add_world, new_add_world, 240, &|c, seed| {
            adw_fixture(c, seed);
        });
    }

    // --- CameraTrigger_FindBoundaryPoint -------------------------------------------------------

    const FND_OUT: u32 = FIX + 0x100;
    const FND_VOL: u32 = FIX + 0x200;
    const FND_POS: u32 = FIX + 0x300;
    const FND_VT: u32 = FIX + 0x400;
    const FND_POINT_LOG: u32 = FIX + 0x1c00;

    fn find_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        if c.pc != ra {
            return;
        }
        if target == fakes::FAKE {
            let out = c.g[A0][0] as u32;
            for i in 0..8u32 {
                let w = c.bus.read32(FIND_CTRL + 0x20 + 4 * i);
                c.bus.write32(out + 4 * i, w);
            }
        } else if target == fakes::FAKE + 0x10 {
            let k = c.bus.read32(FIND_CTRL);
            c.bus.write32(FIND_CTRL, k.wrapping_add(1));
            if k < 16 {
                let point = c.g[A1][0] as u32;
                for i in 0..4u32 {
                    let w = c.bus.read32(point + 4 * i);
                    c.bus.write32(FND_POINT_LOG + 16 * k + 4 * i, w);
                }
            }
            let inside_calls = c.bus.read32(FIND_CTRL + 4);
            let salt = c.bus.read32(FIND_CTRL + 8) as u64;
            let inside = if k < inside_calls {
                true
            } else if k == inside_calls {
                false
            } else {
                (fakes::mix(salt.wrapping_add(k as u64)) & 1) != 0
            };
            let v = if inside {
                if salt & 1 == 0 {
                    0x0000_0001_0000_0000u64
                } else {
                    1
                }
            } else {
                0
            };
            c.g[V0][0] = v;
        }
    }

    fn fnd_fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x0161_0003, 0);
        arm(c);
        c.hooks.miss = find_miss;
        c.pc = 0x0017_1fa8;
        c.g[RA][0] = 0x0012_3450;
        let out_full: u64 = FND_OUT as u64
            | if seed % 2 == 0 {
                0x0000_0001_0000_0000u64
            } else {
                0
            };
        c.g[A0][0] = out_full;
        c.g[A1][0] = sx(FND_VOL);
        c.g[A2][0] = sx(FND_POS);
        let steps = [0.5f32, 1.0, 0.25, 2.0, 0.125];
        c.f[12] = steps[(seed % 5) as usize].to_bits();

        c.bus.write32(FIND_CTRL, 0);
        c.bus.write32(FIND_CTRL + 4, seed % 4);
        let salt = r.next_u32();
        c.bus.write32(FIND_CTRL + 8, salt);
        let logf = [-3.0f32, 0.0, 0.4, 2.5, 5.0][((seed / 4) % 5) as usize];
        c.bus.write32(FIND_CTRL + 0x10, logf.to_bits());
        for i in 0..8u32 {
            let v = if i == 3 || i == 7 {
                1.0
            } else {
                ((r.next_u32() % 21) as f32) - 10.0
            };
            c.bus.write32(FIND_CTRL + 0x20 + 4 * i, v.to_bits());
        }
        for i in 0..4u32 {
            let v = if i == 3 {
                1.0
            } else {
                ((r.next_u32() % 41) as f32) - 20.0
            };
            c.bus.write32(FND_POS + 4 * i, v.to_bits());
        }

        c.bus.write32(FND_VOL + VOLUME_VTABLE, FND_VT);
        let deltas: [i16; 8] = [0, 4, -4, 0x10, -0x10, 0x20, -0x20, 0x40];
        let d1 = deltas[((seed as usize) + 1) % deltas.len()];
        let d2 = deltas[((seed as usize) * 3 + 2) % deltas.len()];
        c.bus.write16(FND_VT + VOLUME_BOX_SLOT, d1 as u16);
        c.bus.write32(FND_VT + VOLUME_BOX_SLOT + 4, fakes::FAKE);
        c.bus.write16(FND_VT + VOLUME_CONTAINS_SLOT, d2 as u16);
        c.bus
            .write32(FND_VT + VOLUME_CONTAINS_SLOT + 4, fakes::FAKE + 0x10);
    }

    fn old_find_boundary(c: &mut Cpu) {
        ssx3_ee::s02::f_00171fa8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_find_boundary(c: &mut Cpu) {
        a_camera_trigger_find_boundary_point(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// `CameraTrigger_FindBoundaryPoint` against the generated body. Branches: `boundBox` box
    /// into stack scratch; the doubling loop with 0, 1, 2 and 3 leading inside answers before
    /// the first outside; `containsPoint` answering nonzero with the high word only as well as
    /// with 1 (full 64-bit compare); `logf` giving n <= 0, n = 1 and positive n (3 and 6
    /// iterations); bisection inside (b = mid) and outside (a = mid) arms; final `*out` write
    /// and whole `out` pointer return. Not reached: the event delivery/unwind path and callee
    /// unwinds (the deterministic boundary fakes do not unwind).
    #[test]
    fn camera_trigger_find_boundary_point_boundary() {
        fakes::boundary(old_find_boundary, new_find_boundary, 200, &|c, seed| {
            fnd_fixture(c, seed);
        });
    }

    // --- BoundedCameraAlgorithmBase_ResetForRider ----------------------------------------------

    const RST_THIS: u32 = FIX + 0x100;
    const RST_TARGET: u32 = FIX + 0x300;
    const RST_RIDER: u32 = FIX + 0x400;
    const RST_VT_R: u32 = FIX + 0x1000;
    const RST_VT_T: u32 = FIX + 0x1100;
    const RST_VT_S: u32 = FIX + 0x1200;
    const RST_CTRL: u32 = FIX + 0x2000;

    fn reset_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        if c.pc != ra {
            return;
        }
        if target == fakes::FAKE {
            c.g[V0][0] = read64_at(c, RST_CTRL);
        } else if target == fakes::FAKE + 0x10 || target == fakes::FAKE + 0x20 {
            let out = c.g[A0][0] as u32;
            let src = RST_CTRL + (target - fakes::FAKE);
            for i in 0..4u32 {
                let w = c.bus.read32(src + 4 * i);
                c.bus.write32(out + 4 * i, w);
            }
        }
    }

    fn pick_sign(k: u32, v: f32) -> u32 {
        [0.0f32, v, -v][(k % 3) as usize].to_bits()
    }

    fn rst_fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x0161_0004, 0);
        arm(c);
        c.hooks.miss = reset_miss;
        c.pc = 0x0017_32e8;
        c.g[RA][0] = 0x0012_3450;

        c.bus.write32(RST_THIS + SELF_TARGET, RST_TARGET);
        c.bus.write32(RST_THIS + SELF_VTABLE, RST_VT_S);
        c.bus.write32(RST_TARGET, RST_VT_T);
        c.bus.write32(RST_TARGET + TARGET_OWNER, RST_RIDER);
        c.bus.write32(RST_RIDER + RIDER_OBJECT, RST_VT_R);

        let deltas: [i16; 8] = [0, 4, -4, 0x10, -0x10, 0x20, -0x20, 0x40];
        for (i, vt, off) in [
            (0u32, RST_VT_R, RIDER_INDEX_SLOT),
            (1, RST_VT_T, TARGET_POSITION_SLOT),
            (2, RST_VT_T, TARGET_FORWARD_SLOT),
            (3, RST_VT_S, UPDATE_SLOT),
        ] {
            let d = deltas[((seed as usize) + i as usize * 3) % deltas.len()];
            c.bus.write16(vt + off, d as u16);
            c.bus.write32(vt + off + 4, fakes::FAKE + 0x10 * i);
        }

        for (off, v) in [
            (SELF_HEIGHT, 1.5f32),
            (SELF_IDEAL_DIST, 2.0),
            (SELF_LEAD_DIST, 3.0),
            (SELF_PITCH_LIMIT, 0.5),
            (SELF_PITCH_SCALE, 0.25),
        ] {
            let scale = 1.0 + (seed % 7) as f32;
            c.bus.write32(RST_THIS + off, (v * scale).to_bits());
        }

        // World Z axis at 0x4ff160 and the angle constants of the gp pool.
        for i in 0..4u32 {
            c.bus.write32(WORLD_UP + 4 * i, rf(&mut r));
        }
        let pi = std::f32::consts::PI;
        for (off, v) in [
            (0x6428u32, -pi / 2.0),
            (0x6424, pi / 2.0),
            (0x6420, pi),
            (0x641c, pi),
            (0x6418, 0.159_154_94),
            (0x6414, 2.0 * pi),
            (0x6410, -pi / 2.0),
            (0x640c, pi / 2.0),
            (0x6408, pi),
            (0x6404, pi),
            (0x6400, 0.017_453_292),
            (0x63fc, 0.159_154_94),
            (0x63f8, 2.0 * pi),
        ] {
            c.bus.write32(GAME_GP - off, v.to_bits());
        }

        // Rider index: whole 64-bit key, with low-word and high-word mismatches.
        let key: u64 = (if seed % 7 == 0 {
            0x0000_0001_0000_0000u64
        } else {
            0
        }) | (r.next_u32() & 0xff) as u64;
        let got: u64 = match seed % 6 {
            0 => key ^ 1,
            1 => key ^ (1u64 << 32),
            2 => key ^ (1u64 << 63),
            _ => key,
        };
        put64(c, RST_CTRL, got);

        let combo = seed % 27;
        let front = [
            pick_sign(combo, 2.0),
            pick_sign(combo / 3, 3.0),
            pick_sign(combo / 9, 1.5),
            0,
        ];
        for i in 0..4u32 {
            c.bus.write32(RST_CTRL + 0x10 + 4 * i, rf(&mut r));
            c.bus.write32(RST_CTRL + 0x20 + 4 * i, front[i as usize]);
        }

        c.g[A0][0] = sx(RST_THIS);
        c.g[A1][0] = key;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        // Half the seeds: the target is a live typed object with a wrong rider word behind it.
        maybe_stale::<RiderCameraTarget>(c, &mut r, RST_TARGET);
    }

    fn old_reset_for_rider(c: &mut Cpu) {
        ssx3_ee::s02::f_001732e8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_reset_for_rider(c: &mut Cpu) {
        a_bounded_camera_algorithm_base_reset_for_rider(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// `BoundedCameraAlgorithmBase_ResetForRider` against the generated body. Branches: the
    /// rider index matching or differing in the low word, the high word or the sign bit (early
    /// return); target slot 1/4 with zero, positive and negative vtable deltas; all 27 sign
    /// combinations of the forward vector for the two inlined `atan2`s (zero x, positive /
    /// non-positive y, negative x corrections), the zero horizontal length with z zero/positive/
    /// negative, the heading and pitch wrap floor corrections, both `Math_SinCos` calls, the eye
    /// write at `+0x40` and the update slot call; half the seeds read the target's rider from a
    /// live typed object. Not reached: the pitch atan2's negative-length
    /// correction (the square root is non-negative) and callee unwind/event paths.
    #[test]
    fn bounded_camera_algorithm_base_reset_for_rider_boundary() {
        fakes::boundary(old_reset_for_rider, new_reset_for_rider, 270, &|c, seed| {
            rst_fixture(c, seed);
        });
    }

    // --- DebugMenu_DispatchItemOp --------------------------------------------------------------

    const DSP_SELF: u32 = FIX + 0x100;
    const JUMP_TABLE: u32 = 0x0045_ce00;

    fn dsp_fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x0161_0005, 0);
        arm(c);
        c.pc = 0x0017_a158;
        c.g[RA][0] = 0x0012_3450;

        // The real jump table at 0x45ce00 (entry -> handler address).
        const TABLE: [u32; 7] = [
            0x0017_a1a8,
            0x0017_a1b0,
            0x0017_a1b8,
            0x0017_a1c0,
            0x0017_a1e0,
            0x0017_a1c8,
            0x0017_a1c8,
        ];
        for (i, w) in TABLE.into_iter().enumerate() {
            c.bus.write32(JUMP_TABLE + 4 * i as u32, w);
        }

        let count: u32 = if seed % 17 == 0 {
            0
        } else if seed % 19 == 0 {
            0xffff_ffff
        } else {
            5
        };
        c.bus.write32(DSP_SELF, count);

        let loc_ids = [
            0u32,
            1,
            4,
            5,
            7,
            8,
            10,
            11,
            13,
            14,
            16,
            17,
            21,
            0xffff_ffff,
            0x8000_0000,
            0x7fff_ffff,
        ];
        for i in 0..5u32 {
            let v = loc_ids[((seed as usize) + i as usize * 3) % loc_ids.len()];
            c.bus.write32(DSP_SELF + 0x84 + 0x8c * i, v);
        }

        let idx: i64 = match ((seed / 5) % 8) as u32 {
            0 => -1,
            1 => 0,
            2 => 1,
            3 => 2,
            4 => count as i64,
            5 => count as i64 - 1,
            6 => 0x0000_0001_0000_0000i64,
            _ => -3i64,
        };
        let kind: u64 = match seed % 12 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => 5,
            6 => 6,
            7 => 4,
            8 => 4,
            9 => 7,
            10 => 0x0000_0001_0000_0004,
            _ => 4,
        };
        let _ = r.next_u32();

        let be = 0x0000_0002_0000_0000u64 | (seed as u64 & 0xff) << 8;
        let iface = 0x0000_0003_0000_0000u64 | (seed as u64 & 0xff);
        let matched = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0x0000_0001_0000_0000,
            _ => 0,
        };
        put64(c, DSP_CTRL, be);
        put64(c, DSP_CTRL + 8, iface);
        put64(c, DSP_CTRL + 16, matched);

        c.g[A0][0] = sx(DSP_SELF);
        c.g[A1][0] = idx as u64;
        c.g[A2][0] = kind;
        c.g[A3][0] = 0xdead_beef;
    }

    fn old_dispatch(c: &mut Cpu) {
        ssx3_ee::s02::f_0017a158__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_dispatch(c: &mut Cpu) {
        a_debug_menu_dispatch_item_op(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// `DebugMenu_DispatchItemOp` against the generated body. Branches: negative index, index
    /// past the count (including high-word-only and negative full-64 indices), negative/zero
    /// count; kind 7 and high-word-only kind rejected by the unsigned full-64 test; kinds 0..3
    /// and 5/6 with location ids inside and outside each range, on the boundaries and with the
    /// high bit set (sign-extended comparison); kind 4 calling `cBE_getBE`, `cBE_getInterface`
    /// (full 64-bit pointers forwarded) and `getLocationType` with answers 0, 1 and high-word-only
    /// nonzero. Not reached: the jump table default arm (kind is bounded by the <7 test).
    #[test]
    fn debug_menu_dispatch_item_op_boundary() {
        fakes::boundary(old_dispatch, new_dispatch, 360, &|c, seed| {
            dsp_fixture(c, seed);
        });
    }
}
