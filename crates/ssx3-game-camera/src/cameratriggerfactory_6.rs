//! `src/camera/trigger/cameratriggerfactory.cpp` and `src/camera/camera.cpp`, native (cluster
//! n32, list `list-n32-camera-cameratriggerfactory-6`): `ChaseCameraAlgorithm_GatherRiderState`,
//! `Default_3ChaseCameraAlgorithm_Update` and `CameraTrigger_ReadAction`.
//!
//! The chase algorithm, the rider camera target and the camera trigger action records stay in
//! guest RAM where register-level code still reads them, through named offsets. Calls into code
//! that is still register-level (the target's virtual methods, the rider's motion-state getter,
//! the chase-camera update passes, the allocation and action readers) stay `gcall`s / `call_ptr`s
//! by address, so the call logs match the old bodies'; the float arguments those callees read
//! (`f12`..`f19`) are set where the old bodies set them and left alone where they did not.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order; the VU0 macro code
//! (vector subtract, add, scale by a broadcast lane, the four-lane dot product built from `adda`
//! / `madda` / `madd` with `vf6.x = 1`, `sqrt` and `rsqrt` by `vf0.w`) through [`VuF32`] lane by
//! lane in the old instruction order. The gathered rider state stays in a scratch frame of the
//! old size at the old offsets because the virtual methods fill it through pointers.
//!
//! Not reproduced on purpose: cycle charges, stack frames (except the gathered-state/update-info
//! and trigger-type scratch buffers), VU0 register and accumulator leftovers, FCC leftovers, the
//! scratch values left in registers and the argument registers the old bodies left stale for
//! callees that do not read them.

use crate::abi::{arg, farg, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::camera_target::target_rider;
use ssx3_game_base::race::{read_chase, with_chase};

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Rider_getMotionState(rider)`: the rider's motion state.
const RIDER_GET_MOTION_STATE: u32 = 0x0011_fe98;
/// The chase-camera update passes.
const UPDATE_HANDPLANT_FADE: u32 = 0x0016_2998;
const UPDATE_AIR_TRANSITIONS: u32 = 0x0016_2a20;
const SET_LOOK_AT_FROM_RIDER: u32 = 0x0016_2b80;
const UPDATE_CHASE_HEADING: u32 = 0x0016_2c78;
const APPLY_3_3010: u32 = 0x0016_3010;
const APPLY_3_3270: u32 = 0x0016_3270;
const APPLY_3_33B0: u32 = 0x0016_33b0;
const APPLY_3_3450: u32 = 0x0016_3450;
const APPLY_3_2B90: u32 = 0x0016_2b90;
const APPLY_3_35F8: u32 = 0x0016_35f8;
const APPLY_3_4878: u32 = 0x0016_4878;
const APPLY_3_46A0: u32 = 0x0016_46a0;
const APPLY_3_41C0: u32 = 0x0016_41c0;
const APPLY_3_43A8: u32 = 0x0016_43a8;
/// `Serialize_ReadU32_2(reader, dst)`, `EA_MemAllocNamed(size, name, flags, 0)` and the four
/// action readers.
const READ_U32_2: u32 = 0x002d_2558;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const READ_ACTION_TYPE0: u32 = 0x0017_15a0;
const READ_ACTION_TYPE1: u32 = 0x0017_14e8;
const READ_ACTION_TYPE2: u32 = 0x0017_15f8;
const READ_ACTION_TYPE3: u32 = 0x0017_1680;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` as the game runs (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The default direction (`D_004FF120`) used when the velocity is zero.
const ZERO_DIRECTION: u32 = 0x004f_f120;
/// The 12-byte constant copied into a bounded-camera action (`D_004FF0D8`).
const ACTION_BOUNDED_CONST: u32 = 0x004f_f0d8;

// The rider camera target's rider (`camera_target::RiderCameraTarget`).
#[cfg(test)]
const TARGET_RIDER: u32 = 0x4;

/// The target's vtable slots (byte offsets).
const SLOT_POSITION: u32 = 0x8;
const SLOT_VELOCITY: u32 = 0x18;
const SLOT_BOOST: u32 = 0x88;
const SLOT_CROUCH: u32 = 0x90;
const SLOT_SURFACE: u32 = 0xa0;

/// The gathered rider state (`cChaseSetup` / `sCamInfo`).
const INFO_SAVED_POS: u32 = 0x0;
const INFO_TARGET_POS: u32 = 0x10;
const INFO_VELOCITY: u32 = 0x20;
const INFO_MOTION_STATE: u32 = 0x40;
const INFO_TARGET_SPEED: u32 = 0x44;
const INFO_BOOST: u32 = 0x4c;
const INFO_VISUAL_BOOST: u32 = 0x50;
const INFO_CROUCH: u32 = 0x54;
const INFO_WIPED_OUT: u32 = 0x58;
const INFO_HANDPLANT: u32 = 0x5c;
const INFO_AIRBORNE: u32 = 0x60;
const INFO_RAILSLIDE: u32 = 0x64;

/// The action record offsets and defaults written before the type-specific readers.
const ACTION_TYPE: u32 = 0x0;
const ACTION_VTABLE: u32 = 0x4;
const ACTION_FIELD_8: u32 = 0x8;
const ACTION_FIELD_C: u32 = 0xc;
const ACTION_FIELD_10: u32 = 0x10;
const ACTION_FIELD_14: u32 = 0x14;
const ACTION_FIELD_18: u32 = 0x18;
const ACTION_FIELD_1C: u32 = 0x1c;
const ACTION_FIELD_20: u32 = 0x20;
const ACTION_FIELD_24: u32 = 0x24;
const ACTION_FIELD_28: u32 = 0x28;
/// Allocation sizes and names.
const ACTION_SWITCH_SIZE: u32 = 0x10;
const ACTION_BOUNDED_SIZE: u32 = 0x34;
const ACTION_SPLINE_SIZE: u32 = 0x20;
const ACTION_NONE_SIZE: u32 = 0x8;
const NAME_SWITCH_ACTION: u32 = 0x0045_c0b0;
const NAME_BOUNDED_ACTION: u32 = 0x0045_c0c8;
const NAME_SPLINE_ACTION: u32 = 0x0045_c0e0;
const NAME_NONE_ACTION: u32 = 0x0045_c0f8;
/// The action vtables installed at `+0x4`.
const VTABLE_SWITCH_ACTION: u32 = 0x0045_c2e8;
const VTABLE_BOUNDED_ACTION: u32 = 0x0045_c1d0;
const VTABLE_SPLINE_ACTION: u32 = 0x0045_c1b8;
const VTABLE_NONE_ACTION: u32 = 0x0045_c2e8;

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

/// `vmulq.xyzw` / `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `sqrt(dot(a, a))` through the VU's `sqrt` (Q).
/// A chase algorithm's vector field (bits) as lanes, and back.
fn lanes_of(a: [u32; 4]) -> V4 {
    a.map(VuF32)
}

fn bits_of(v: V4) -> [u32; 4] {
    v.map(|l| l.0)
}

fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
}

/// Run `f` with `size` bytes of scratch below `sp`, as the old body's frame; `sp` is restored.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// The function and adjusted `this` of the target object's vtable slot (`lh vt+slot`, `lw
/// vt+slot+4`), reloading the target from `self + 0x30` as the old body does before each call.
fn target_slot(c: &mut Cpu, me: u32, slot: u32) -> (u32, u32) {
    let obj = read_chase(c, me, |a| a.target);
    let vt = rd32(c, obj);
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let f = rd32(c, vt.wrapping_add(slot + 4));
    (f, obj.wrapping_add(delta))
}

/// A hidden-output target method `fn(out, target + delta)`.
fn target_out_call(c: &mut Cpu, me: u32, slot: u32, out: u32) -> R<()> {
    let (f, this) = target_slot(c, me, slot);
    gcall(c, f, [out, this])?;
    Ok(())
}

/// A target getter `fn(target + delta)`, returning the whole 64-bit `v0` (the old bodies compare
/// the surface type as 64 bits).
fn target_getter(c: &mut Cpu, me: u32, slot: u32) -> R<u64> {
    let (f, this) = target_slot(c, me, slot);
    gcall(c, f, [this])?;
    Ok(c.g[V0][0])
}

// --- ChaseCameraAlgorithm_GatherRiderState (0x162568). ----------------------------------------

/// `void ChaseCameraAlgorithm_GatherRiderState(ChaseCameraAlgorithm* self, CamInfo* out,
/// float a..h)` (0x162568): read the target's velocity (kept from last frame below 27.8 m/s),
/// split it into its horizontal part and the vertical rest, blend the stored horizontal heading
/// towards it by a factor from the slope of the velocity (`|n.z|` mapped between two thresholds
/// onto [lo, hi]; the second set of parameters in trick/rail states 2, 3 and 13), and fill the
/// camera info: rider mode flags, two target parameters, the frame (position, matrix, velocity),
/// its speed and a 0..1 boost amount; mirror three of them into the algorithm. Returns the
/// handplant flag the old body leaves in `v0`.
pub fn chase_camera_algorithm_gather_rider_state(
    c: &mut Cpu,
    me: u32,
    out: u32,
    tuning: [FpuF32; 8],
) -> R<u32> {
    framed(c, 0x110, |c, buf| {
        // Target velocity into the frame's first quad, and the rider's motion state.
        target_out_call(c, me, SLOT_VELOCITY, buf)?;
        let obj = read_chase(c, me, |a| a.target);
        let rider = target_rider(c, obj);
        gcall(c, RIDER_GET_MOTION_STATE, [rider])?;
        let mode = c.g[V0][0];

        // Below 27.8 m/s the last frame's velocity is kept, then stored back.
        let threshold = lit(c, 0x6afc);
        let mut v = rdq(c, buf);
        if FpuF32(vlength(v).0).lt(threshold) {
            v = read_chase(c, me, |a| lanes_of(a.last_original_vel));
            wrq(c, buf, v);
        }
        let horizontal = [v[0], v[1], VuF32::ZERO, v[3]];
        with_chase(c, me, |a| a.last_original_vel = bits_of(v));
        let dz = vsub(v, horizontal);

        // Direction: the normalised velocity, or the zero-direction constant when it is zero.
        let dot = vdot(v, v);
        let dir = if FpuF32::ZERO.lt(FpuF32(dot.0)) {
            let q = VuF32::rsqrt(VuF32::ONE, dot);
            vscale(v, q)
        } else {
            rdq(c, ZERO_DIRECTION)
        };

        // Surface type picks the powder or the normal smoothing parameters.
        let surface = target_getter(c, me, SLOT_SURFACE)?;
        let powder = (surface as u32).wrapping_sub(2) < 2 || surface == 0xd;
        let (lo, hi, t0, t1) = if powder {
            (tuning[4], tuning[5], tuning[6], tuning[7])
        } else {
            (tuning[0], tuning[1], tuning[2], tuning[3])
        };
        let x = FpuF32(dir[2].0).abs();
        let frac = if !t0.le(x) {
            FpuF32::ZERO
        } else if x.le(t1) {
            (x - t0).div(t1 - t0)
        } else {
            FpuF32::ONE
        };
        let range = hi - lo;
        let step = range * frac;
        let r = lo + step;

        // While airborne (mode 1) a slow horizontal velocity keeps the stored heading.
        let mut w = horizontal;
        if mode == 1 {
            let threshold2 = lit(c, 0x6af8);
            if FpuF32(vlength(w).0).lt(threshold2) {
                w = read_chase(c, me, |a| lanes_of(a.last_horizontal_vel));
            }
        }

        // The old body leaves the smoothing factor and bounds in f12..f15 for the calls below.
        c.f[12] = r.0;
        c.f[13] = hi.0;
        c.f[14] = t0.0;
        c.f[15] = t1.0;

        // heading = heading * r + horizontal * (1 - r); position = heading + vertical rest.
        let old_heading = read_chase(c, me, |a| lanes_of(a.last_horizontal_vel));
        let heading = vadd(
            vscale(old_heading, VuF32(r.0)),
            vscale(w, VuF32((FpuF32::ONE - r).0)),
        );
        with_chase(c, me, |a| a.last_horizontal_vel = bits_of(heading));
        let p = vadd(heading, dz);

        // Mode flags in the old store order.
        wr32(c, out.wrapping_add(INFO_RAILSLIDE), (mode == 4) as u32);
        wr32(c, out.wrapping_add(INFO_WIPED_OUT), (mode == 2) as u32);
        wr32(c, out.wrapping_add(INFO_HANDPLANT), (mode == 5) as u32);
        wr32(c, out.wrapping_add(INFO_AIRBORNE), (mode == 1) as u32);
        wr32(c, out.wrapping_add(INFO_MOTION_STATE), mode as u32);

        // Boost and crouch target parameters (slots 17 and 18).
        target_getter(c, me, SLOT_BOOST)?;
        let boost = FpuF32(c.f[0]);
        wrf(c, out.wrapping_add(INFO_BOOST), boost);
        target_getter(c, me, SLOT_CROUCH)?;
        let crouch = FpuF32(c.f[0]);
        wrf(c, out.wrapping_add(INFO_CROUCH), crouch);

        // The target position (slot 1) and the frame, then speed and visual boost.
        target_out_call(c, me, SLOT_POSITION, buf.wrapping_add(0x80))?;
        let saved = read_chase(c, me, |a| lanes_of(a.position));
        let tpos = rdq(c, buf.wrapping_add(0x80));
        let boost_read = rdf(c, out.wrapping_add(INFO_BOOST));
        wrq(c, out.wrapping_add(INFO_SAVED_POS), saved);
        wrq(c, out.wrapping_add(INFO_TARGET_POS), tpos);
        let boost_positive = FpuF32::ZERO.lt(boost_read);
        wrq(c, out.wrapping_add(INFO_VELOCITY), p);
        let speed = FpuF32(vlength(rdq(c, out.wrapping_add(INFO_VELOCITY))).0);
        wrf(c, out.wrapping_add(INFO_TARGET_SPEED), speed);
        let visual = if boost_positive {
            (boost_read + FpuF32::ONE) * FpuF32(0x3f00_0000)
        } else {
            FpuF32::ZERO
        };

        // Mirror the three values into the algorithm, in the old read/write order.
        let boost_out = rdf(c, out.wrapping_add(INFO_BOOST));
        wrf(c, out.wrapping_add(INFO_VISUAL_BOOST), visual);
        with_chase(c, me, |a| a.setup_boost = boost_out.0);
        let visual_out = rdf(c, out.wrapping_add(INFO_VISUAL_BOOST));
        with_chase(c, me, |a| a.setup_visual_boost = visual_out.0);
        let flag = rd32(c, out.wrapping_add(INFO_HANDPLANT));
        with_chase(c, me, |a| a.setup_target_handplanting = flag as i32);
        Ok(flag)
    })
}

// --- Default_3ChaseCameraAlgorithm_Update (0x176e10). ----------------------------------------

/// Load the float registers a register-level callee reads (`f12`..`f19`): the values are all
/// evaluated before the first register is written.
macro_rules! setf {
    ($c:ident, [$(($r:expr, $v:expr)),* $(,)?] $(,)?) => {{
        let regs = [$(($r as usize, $v)),*];
        for (r, v) in regs.iter() {
            $c.f[*r] = v.0;
        }
    }};
}

/// `void Default_3ChaseCameraAlgorithm_Update(this)` (0x176e10): gather the rider state into a
/// local info block, then run the shared chase-camera passes with this camera's `.lit4` tuning
/// constants and the fixed look-ahead, collision pull and low-speed-hold literals.
pub fn default_3_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    framed(c, 0xa0, |c, info| {
        let f19 = lit(c, 0x6120);
        let f12 = lit(c, 0x611c);
        let f13 = lit(c, 0x6118);
        let f14 = lit(c, 0x6114);
        let f15 = lit(c, 0x6110);
        let f16 = lit(c, 0x610c);
        let f17 = lit(c, 0x6108);
        let f18 = lit(c, 0x6104);
        setf!(
            c,
            [
                (19, f19),
                (12, f12),
                (13, f13),
                (14, f14),
                (15, f15),
                (16, f16),
                (17, f17),
                (18, f18),
            ],
        );
        gcall(c, 0x0016_2568, [this, info])?;

        gcall(c, UPDATE_HANDPLANT_FADE, [this, info])?;
        let f21 = lit(c, 0x6100);
        gcall(c, UPDATE_AIR_TRANSITIONS, [this, info])?;
        gcall(c, SET_LOOK_AT_FROM_RIDER, [this, info])?;
        gcall(c, UPDATE_CHASE_HEADING, [this, info])?;

        setf!(
            c,
            [
                (17, lit(c, 0x60fc)),
                (18, lit(c, 0x60f8)),
                (12, lit(c, 0x60f4)),
                (13, lit(c, 0x60f0)),
                (14, lit(c, 0x60ec)),
                (15, lit(c, 0x60e8)),
                (16, lit(c, 0x60e4)),
            ],
        );
        gcall(c, APPLY_3_3010, [this, info])?;

        setf!(
            c,
            [
                (16, lit(c, 0x60e0)),
                (12, lit(c, 0x60dc)),
                (13, lit(c, 0x60d8)),
                (14, lit(c, 0x60d4)),
                (15, lit(c, 0x60d0)),
            ],
        );
        gcall(c, APPLY_3_3270, [this, info])?;

        setf!(
            c,
            [
                (13, lit(c, 0x60cc)),
                (14, FpuF32::ONE),
                (15, lit(c, 0x60c8)),
                (12, FpuF32::ZERO),
            ],
        );
        gcall(c, APPLY_3_33B0, [this, info])?;

        setf!(
            c,
            [
                (18, lit(c, 0x60c4)),
                (19, lit(c, 0x60c0)),
                (17, f21),
                (12, lit(c, 0x60bc)),
                (16, FpuF32::ZERO),
                (13, lit(c, 0x60b8)),
                (14, lit(c, 0x60b4)),
                (15, lit(c, 0x60b0)),
            ],
        );
        gcall(c, APPLY_3_3450, [this, info])?;

        setf!(
            c,
            [
                (16, lit(c, 0x60ac)),
                (12, lit(c, 0x60a8)),
                (13, lit(c, 0x60a4)),
                (14, lit(c, 0x60a0)),
                (15, lit(c, 0x609c)),
            ],
        );
        gcall(c, APPLY_3_2B90, [this, info])?;

        setf!(
            c,
            [
                (14, lit(c, 0x6098)),
                (15, lit(c, 0x6094)),
                (13, lit(c, 0x6090)),
                (12, lit(c, 0x608c)),
            ],
        );
        gcall(c, APPLY_3_35F8, [this, info])?;

        setf!(c, [(12, lit(c, 0x6088))]);
        gcall(c, APPLY_3_4878, [this, info])?;

        setf!(c, [(12, lit(c, 0x6084)), (13, lit(c, 0x6080))]);
        gcall(c, APPLY_3_46A0, [this, info])?;

        setf!(
            c,
            [
                (12, FpuF32(0x4416_0000)),
                (15, f21),
                (13, FpuF32(0x4396_0000)),
                (14, FpuF32(0x42c8_0000)),
            ],
        );
        gcall(c, APPLY_3_41C0, [this, info])?;

        setf!(
            c,
            [
                (13, FpuF32(0x3fc0_0000)),
                (12, FpuF32(0x4170_0000)),
                (14, FpuF32(0x3fc0_0000)),
            ],
        );
        gcall(c, APPLY_3_43A8, [this, info])?;
        Ok(())
    })
}

// --- CameraTrigger_ReadAction (0x1712b0). -----------------------------------------------------

/// Call `target(a0, a1)` with the whole 64-bit `a1` and return the low word of `v0`.
fn call_with_whole_a1(c: &mut Cpu, target: u32, a0: u32, a1: u64) -> R<u32> {
    c.g[A0][0] = sx(a0);
    c.g[A1][0] = a1;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

/// Copy `len` bytes from `src` to `dst` (the old body's `ldl`/`ldr`+`sdl`/`sdr` pair plus word).
fn copy_bytes(c: &mut Cpu, dst: u32, src: u32, len: u32) {
    for i in 0..len {
        let b = c.bus.read8(src.wrapping_add(i));
        c.bus.write8(dst.wrapping_add(i), b);
    }
}

/// Allocate an action object of `size` bytes with `name`, returning the whole 64-bit pointer.
fn alloc_action(c: &mut Cpu, size: u32, name: u32) -> R<u64> {
    gcall(c, MEM_ALLOC_NAMED, [size, name, 0, 0])?;
    Ok(c.g[V0][0])
}

/// `int CameraTrigger::ReadAction(reader, out**)` (0x1712b0): read the action type (`get_uint`),
/// allocate the matching action object (switch 0x10 bytes, bounded 0x34, spline 0x20, none 8)
/// with its default fields, let the type-specific reader fill it, store it in `*out` and return
/// the bytes consumed. Unknown types read nothing and return the `get_uint` result whole.
pub fn camera_trigger_read_action_2(c: &mut Cpu, reader: u32, out: u32) -> R<u64> {
    framed(c, 0x70, |c, buf| {
        gcall(c, READ_U32_2, [reader, buf])?;
        let n_raw = c.g[V0][0];
        let ty = rd32(c, buf) as i32 as i64;
        let n = n_raw as u32;

        let add = |bytes: u32| -> u64 { sx(n.wrapping_add(bytes)) };

        match ty {
            1 => {
                let obj64 = alloc_action(c, ACTION_BOUNDED_SIZE, NAME_BOUNDED_ACTION)?;
                let obj = obj64 as u32;
                wr32(c, obj.wrapping_add(ACTION_VTABLE), VTABLE_BOUNDED_ACTION);
                wr32(c, obj.wrapping_add(ACTION_TYPE), 1);
                wr32(c, obj.wrapping_add(ACTION_FIELD_C), 0x3f80_0000);
                let gp_val = rd32(c, GP_BASE.wrapping_sub(0x643c));
                wr32(c, obj.wrapping_add(ACTION_FIELD_14), gp_val);
                wr32(c, obj.wrapping_add(ACTION_FIELD_10), 0x43c8_0000);
                wr32(c, obj.wrapping_add(ACTION_FIELD_1C), 0x41c8_0000);
                wr32(c, obj.wrapping_add(ACTION_FIELD_18), 0x428c_0000);
                wr32(c, obj.wrapping_add(ACTION_FIELD_8), 0);
                wr32(c, obj.wrapping_add(ACTION_FIELD_24), 0);
                copy_bytes(
                    c,
                    obj.wrapping_add(ACTION_FIELD_28),
                    ACTION_BOUNDED_CONST,
                    12,
                );
                wr32(c, obj.wrapping_add(ACTION_FIELD_20), 0);
                let bytes = call_with_whole_a1(c, READ_ACTION_TYPE1, reader, obj64)?;
                wr32(c, out, obj64 as u32);
                Ok(add(bytes))
            }
            0 => {
                let obj64 = alloc_action(c, ACTION_SWITCH_SIZE, NAME_SWITCH_ACTION)?;
                let obj = obj64 as u32;
                wr32(c, obj.wrapping_add(ACTION_VTABLE), VTABLE_SWITCH_ACTION);
                wr32(c, obj.wrapping_add(ACTION_FIELD_C), 0x3f80_0000);
                wr32(c, obj.wrapping_add(ACTION_TYPE), 0);
                wr32(c, obj.wrapping_add(ACTION_FIELD_8), 0);
                let bytes = call_with_whole_a1(c, READ_ACTION_TYPE0, reader, obj64)?;
                wr32(c, out, obj64 as u32);
                Ok(add(bytes))
            }
            2 => {
                let obj64 = alloc_action(c, ACTION_SPLINE_SIZE, NAME_SPLINE_ACTION)?;
                let obj = obj64 as u32;
                let gp_val = rd32(c, GP_BASE.wrapping_sub(0x6438));
                wr32(c, obj.wrapping_add(ACTION_VTABLE), VTABLE_SPLINE_ACTION);
                wr32(c, obj.wrapping_add(ACTION_TYPE), 2);
                wr32(c, obj.wrapping_add(ACTION_FIELD_C), 0x3f80_0000);
                wr32(c, obj.wrapping_add(ACTION_FIELD_10), gp_val);
                wr32(c, obj.wrapping_add(ACTION_FIELD_18), 0x4080_0000);
                wr32(c, obj.wrapping_add(ACTION_FIELD_8), 0);
                wr32(c, obj.wrapping_add(ACTION_FIELD_14), 0);
                wr32(c, obj.wrapping_add(ACTION_FIELD_1C), 0);
                let bytes = call_with_whole_a1(c, READ_ACTION_TYPE2, reader, obj64)?;
                wr32(c, out, obj64 as u32);
                Ok(add(bytes))
            }
            3 => {
                let obj64 = alloc_action(c, ACTION_NONE_SIZE, NAME_NONE_ACTION)?;
                let obj = obj64 as u32;
                wr32(c, obj.wrapping_add(ACTION_TYPE), 3);
                wr32(c, obj.wrapping_add(ACTION_VTABLE), VTABLE_NONE_ACTION);
                let bytes = call_with_whole_a1(c, READ_ACTION_TYPE3, reader, obj64)?;
                wr32(c, out, obj64 as u32);
                Ok(add(bytes))
            }
            _ => Ok(n_raw),
        }
    })
}

// --- Adapters. --------------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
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

fn a_chase_camera_algorithm_gather_rider_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let tuning = [
        farg(c, 0),
        farg(c, 1),
        farg(c, 2),
        farg(c, 3),
        farg(c, 4),
        farg(c, 5),
        farg(c, 6),
        farg(c, 7),
    ];
    let r = chase_camera_algorithm_gather_rider_state(c, arg(c, 0), arg(c, 1), tuning);
    done(c, ra, r);
}

fn a_default_3_chase_camera_algorithm_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = default_3_chase_camera_algorithm_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_camera_trigger_read_action_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_read_action_2(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_2568,
        a_chase_camera_algorithm_gather_rider_state,
        "ChaseCameraAlgorithm_GatherRiderState",
    ),
    (
        0x0017_6e10,
        a_default_3_chase_camera_algorithm_update,
        "Default_3ChaseCameraAlgorithm_Update",
    ),
    (
        0x0017_12b0,
        a_camera_trigger_read_action_2,
        "CameraTrigger_ReadAction",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    const RIG: u32 = 0x30;
    const POSITION: u32 = 0x40;
    const SMOOTHED_VEL: u32 = 0x100;
    const LAST_VELOCITY: u32 = 0x1b0;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale, put_vec};
    use ssx3_game_base::camera_target::RiderCameraTarget;

    const SEEDS: u32 = 160;
    /// This module's gate word and magic (the real bodies run when the gate is off).
    const GATE: u32 = DATA + 0x47a0;
    const MAGIC: u32 = 0x5e32_000b;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RES: u32 = FIX;

    // The chase update's call journal (f12..f19 of every chase pass).
    const A_OBJ: u32 = FIX + 0x100;
    const A_PASS_N: u32 = FIX + 0x1000;
    const A_PASS_LOG: u32 = FIX + 0x1100;

    // GatherRiderState fixture addresses.
    const G_CAM: u32 = FIX + 0x2000;
    const G_OUT: u32 = FIX + 0x2400;
    const G_TARGET: u32 = FIX + 0x2800;
    const G_VT: u32 = FIX + 0x2900;
    const G_RIDER: u32 = FIX + 0x2a00;
    const G_VEL: u32 = FIX + 0x2b00;
    const G_POS: u32 = FIX + 0x2b10;
    const G_MODE: u32 = FIX + 0x2b20;
    const G_SURF: u32 = FIX + 0x2b30;
    const G_BOOST: u32 = FIX + 0x2b40;
    const G_CROUCH: u32 = FIX + 0x2b50;

    // ReadAction fixture addresses.
    const R_READER: u32 = FIX + 0x3000;
    const R_OUTPTR: u32 = FIX + 0x3100;
    const R_TYPE_VAL: u32 = FIX + 0x3200;
    const R_N_RAW: u32 = FIX + 0x3210;
    const R_ALLOC_N: u32 = FIX + 0x3220;
    const R_BYTES: u32 = FIX + 0x3230;
    const R_HI: u32 = FIX + 0x3240;
    const R_ALLOC_BASE: u32 = FIX + 0x4000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    macro_rules! pair_v0 {
        ($old:ident, $typed:ident, $old_fn:path, $typed_fn:path) => {
            fn $old(c: &mut Cpu) {
                store_v0(c, $old_fn);
            }
            fn $typed(c: &mut Cpu) {
                store_v0(c, $typed_fn);
            }
        };
    }

    pair_v0!(
        gather_old,
        gather_typed,
        ssx3_ee::s01::f_00162568__generated,
        a_chase_camera_algorithm_gather_rider_state
    );
    pair_v0!(
        update3_old,
        update3_typed,
        ssx3_ee::s02::f_00176e10__generated,
        a_default_3_chase_camera_algorithm_update
    );
    pair_v0!(
        read_action_old,
        read_action_typed,
        ssx3_ee::s02::f_001712b0__generated,
        a_camera_trigger_read_action_2
    );

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// A moderate float: ordinary values, zeros and signs, occasionally edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 6 == 0 {
            r.edge_f32()
        } else {
            pickf(
                r,
                &[
                    0.0, 0.25, 0.5, 1.0, -1.0, 2.0, -2.0, 5.0, 10.0, 0.125, 3.5, -0.5,
                ],
            )
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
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
                let mut r = fakes::machine(c, seed, 0x5e32_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by GATE: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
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

    /// The next call index of the counter at `at`.
    fn next_call(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n + 1);
        n
    }

    /// A chase pass: log `f12`..`f19` (they are what the pass reads) and answer.
    fn log_pass(c: &mut Cpu) {
        let n = next_call(c, A_PASS_N);
        let base = A_PASS_LOG + 0x20 * (n % 32);
        for i in 0..8 {
            let v = c.f[12 + i as usize];
            c.bus.write32(base + 4 * i, v);
        }
    }

    /// A hidden-output method that writes the quad in its fixture (velocity or position) to `a0`.
    fn write_out_quad(c: &mut Cpu, src: u32) {
        let out = c.g[A0][0] as u32;
        let q = c.bus.read128(src);
        c.bus.write128(out, q);
        answer(c, 0);
    }

    gated_fakes! {
        // Chase passes (the 176e10 update).
        fake_gather s01 OVERRIDE_00162568 f_00162568__generated |c| {
            log_pass(c);
            answer(c, 0)
        };
        fake_pass_162998 s01 OVERRIDE_00162998 f_00162998__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_162a20 s01 OVERRIDE_00162A20 f_00162a20__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_162b80 s01 OVERRIDE_00162B80 f_00162b80__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_162c78 s01 OVERRIDE_00162C78 f_00162c78__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_163010 s01 OVERRIDE_00163010 f_00163010__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_163270 s01 OVERRIDE_00163270 f_00163270__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1633b0 s01 OVERRIDE_001633B0 f_001633b0__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_163450 s01 OVERRIDE_00163450 f_00163450__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_162b90 s01 OVERRIDE_00162B90 f_00162b90__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1635f8 s01 OVERRIDE_001635F8 f_001635f8__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_164878 s01 OVERRIDE_00164878 f_00164878__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1646a0 s01 OVERRIDE_001646A0 f_001646a0__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1641c0 s01 OVERRIDE_001641C0 f_001641c0__generated |c| { log_pass(c); answer(c, 0) };
        fake_pass_1643a8 s01 OVERRIDE_001643A8 f_001643a8__generated |c| { log_pass(c); answer(c, 0) };
        // RiderCameraTarget virtual methods and the rider's motion state (GatherRiderState).
        fake_position s01 OVERRIDE_0015F568 f_0015f568__generated |c| write_out_quad(c, G_POS);
        fake_velocity s01 OVERRIDE_0015F5B0 f_0015f5b0__generated |c| write_out_quad(c, G_VEL);
        fake_boost s01 OVERRIDE_0015F700 f_0015f700__generated |c| {
            let bits = c.bus.read32(G_BOOST);
            answer_f(c, bits)
        };
        fake_crouch s01 OVERRIDE_0015F710 f_0015f710__generated |c| {
            let bits = c.bus.read32(G_CROUCH);
            answer_f(c, bits)
        };
        fake_surface s01 OVERRIDE_0015F750 f_0015f750__generated |c| {
            c.g[V0][0] = c.bus.read64(G_SURF);
            c.pc = c.g[RA][0] as u32;
        };
        fake_mode s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            c.g[V0][0] = c.bus.read64(G_MODE);
            c.pc = c.g[RA][0] as u32;
        };
        // CameraTrigger::ReadAction callees.
        fake_get_uint s09 OVERRIDE_002D2558 f_002d2558__generated |c| {
            let ty = c.bus.read32(R_TYPE_VAL);
            let dst = c.g[A1][0] as u32;
            c.bus.write32(dst, ty);
            c.g[V0][0] = c.bus.read64(R_N_RAW);
            c.pc = c.g[RA][0] as u32;
        };
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = next_call(c, R_ALLOC_N);
            let addr = R_ALLOC_BASE + 0x100 * (n % 4);
            let hi = c.bus.read64(R_HI);
            c.g[V0][0] = (addr as u64) | hi;
            c.pc = c.g[RA][0] as u32;
        };
        fake_action0 s02 OVERRIDE_001715A0 f_001715a0__generated |c| {
            c.g[V0][0] = c.bus.read64(R_BYTES);
            c.pc = c.g[RA][0] as u32;
        };
        fake_action1 s02 OVERRIDE_001714E8 f_001714e8__generated |c| {
            c.g[V0][0] = c.bus.read64(R_BYTES);
            c.pc = c.g[RA][0] as u32;
        };
        fake_action2 s02 OVERRIDE_001715F8 f_001715f8__generated |c| {
            c.g[V0][0] = c.bus.read64(R_BYTES);
            c.pc = c.g[RA][0] as u32;
        };
        fake_action3 s02 OVERRIDE_00171680 f_00171680__generated |c| {
            c.g[V0][0] = c.bus.read64(R_BYTES);
            c.pc = c.g[RA][0] as u32;
        };
    }

    // --- ChaseCameraAlgorithm_GatherRiderState --------------------------------------------------

    /// The gathered rider state: velocity around the 27.8 m/s threshold (last frame's kept), a
    /// zero velocity with a zero last velocity (the zero direction), powder and normal surface
    /// types (including noncanonical upper words), |n.z| below, between and above the thresholds,
    /// airborne mode with horizontal speed below and above 27.8, every mode flag (and a mode whose
    /// upper word is set), boost positive and not, and random f12..f19.
    #[test]
    fn chase_camera_algorithm_gather_rider_state_boundary() {
        run(
            gather_old,
            gather_typed,
            0x0016_2568,
            SEEDS,
            &|c, r, seed| {
                fill(c, r, G_CAM, 0x340 / 4);
                fill(c, r, G_OUT, 0x80 / 4);
                put32(c, G_CAM + RIG, G_TARGET);
                put32(c, G_TARGET + TARGET_RIDER, G_RIDER);
                for off in [POSITION, SMOOTHED_VEL, LAST_VELOCITY] {
                    put_vec(c, G_CAM + off, [rf(r), rf(r), rf(r), rf(r)]);
                }
                put32(c, G_TARGET, G_VT);
                let slots = [
                    (SLOT_POSITION, 0x0015_f568u32),
                    (SLOT_VELOCITY, 0x0015_f5b0),
                    (SLOT_BOOST, 0x0015_f700),
                    (SLOT_CROUCH, 0x0015_f710),
                    (SLOT_SURFACE, 0x0015_f750),
                ];
                for (slot, f) in slots {
                    let delta = (r.next_u32() as i16 as i32 & !3) as u16;
                    c.bus.write16(G_VT + slot, delta);
                    put32(c, G_VT + slot + 4, f);
                }

                // Velocity / last-velocity: slow, zero and fast with varied slopes and w lanes.
                let slow = seed % 3 == 0;
                let zero_last = seed % 6 == 0;
                let slope = (seed / 6) % 3;
                let slope_vec = match slope {
                    0 => [40.0f32, 0.0, 0.0, 0.0],
                    1 => [30.0, 0.0, 15.0, if seed % 11 == 0 { 10.0 } else { 0.0 }],
                    _ => [10.0, 0.0, 30.0, 0.0],
                };
                let (vel, last) = if slow {
                    (
                        [1.0f32, 2.0, 0.5, 0.0],
                        if zero_last { [0.0f32; 4] } else { slope_vec },
                    )
                } else {
                    (
                        slope_vec,
                        [
                            f32::from_bits(rf(r)),
                            f32::from_bits(rf(r)),
                            f32::from_bits(rf(r)),
                            f32::from_bits(rf(r)),
                        ],
                    )
                };
                put_vec(c, G_VEL, vel.map(|x| x.to_bits()));
                put_vec(c, G_CAM + LAST_VELOCITY, last.map(|x| x.to_bits()));

                let modes = [1u64, 1 | (1 << 32), 2, 4, 5, 3, 0, 0x0000_0000_ffff_ffff];
                c.bus
                    .write64(G_MODE, modes[(seed % modes.len() as u32) as usize]);
                let surfaces = [
                    0u64,
                    1,
                    2,
                    3,
                    4,
                    6,
                    12,
                    13,
                    0xffff_ffff,
                    0x1_0000_0002,
                    0x1_0000_000d,
                ];
                c.bus
                    .write64(G_SURF, surfaces[(seed % surfaces.len() as u32) as usize]);
                put32(c, G_BOOST, pickf(r, &[0.0, -0.5, 0.5, 1.0, 2.0, -0.0]));
                put32(c, G_CROUCH, rf(r));
                put_vec(c, G_POS, [rf(r), rf(r), rf(r), rf(r)]);
                put_vec(c, ZERO_DIRECTION, [rf(r), rf(r), rf(r), rf(r)]);
                put32(c, GAME_GP.wrapping_sub(0x6afc), 27.777_779_f32.to_bits());
                put32(
                    c,
                    GAME_GP.wrapping_sub(0x6af8),
                    pickf(r, &[27.777_779, 20.0, 40.0]),
                );

                // a..h: normal and powder lo/hi pairs and thresholds.
                for (i, (base, span)) in [
                    (-5.0f32, 10.0f32),
                    (-5.0, 10.0),
                    (0.1, 0.0),
                    (0.8, 0.0),
                    (-10.0, 20.0),
                    (-10.0, 20.0),
                    (0.2, 0.0),
                    (0.7, 0.0),
                ]
                .into_iter()
                .enumerate()
                {
                    let u = (r.next_u32() as f32 / u32::MAX as f32) * span + base;
                    c.f[12 + i] = u.to_bits();
                }
                args(c, &[G_CAM, G_OUT]);
                // Half the seeds: the target is a live typed object with a wrong rider word.
                maybe_stale::<RiderCameraTarget>(c, r, G_TARGET);
            },
        );
    }

    // --- Default_3ChaseCameraAlgorithm_Update ---------------------------------------------------

    /// The update passes' tuning constants the fixture seeds at `gp - off`.
    const UPDATE3_LITS: [u32; 41] = [
        0x6120, 0x611c, 0x6118, 0x6114, 0x6110, 0x610c, 0x6108, 0x6104, 0x6100, 0x60fc, 0x60f8,
        0x60f4, 0x60f0, 0x60ec, 0x60e8, 0x60e4, 0x60e0, 0x60dc, 0x60d8, 0x60d4, 0x60d0, 0x60cc,
        0x60c8, 0x60c4, 0x60c0, 0x60bc, 0x60b8, 0x60b4, 0x60b0, 0x60ac, 0x60a8, 0x60a4, 0x60a0,
        0x609c, 0x6098, 0x6094, 0x6090, 0x608c, 0x6088, 0x6084, 0x6080,
    ];

    /// No branches: every chase pass is called in order with `(this, &info)` and its `f12`..`f19`
    /// (including the `.lit4` loads and the `f20`/`f21` saved lanes), logged by the fakes.
    #[test]
    fn default_3_chase_camera_algorithm_update_boundary() {
        run(
            update3_old,
            update3_typed,
            0x0017_6e10,
            SEEDS,
            &|c, r, _| {
                fill(c, r, A_OBJ, 0x40 / 4);
                put32(c, A_PASS_N, 0);
                for off in UPDATE3_LITS {
                    put32(c, GAME_GP.wrapping_sub(off), rf(r));
                }
                // The constants the passes compare against (mostly ordinary floats).
                for off in [0x6100u32, 0x60fc, 0x60f8] {
                    put32(c, GAME_GP.wrapping_sub(off), 0.5f32.to_bits());
                }
                args(c, &[A_OBJ]);
            },
        );
    }

    // --- CameraTrigger_ReadAction ---------------------------------------------------------------

    /// All switch arms: type 1 (bounded), 0 (switch), 2 (spline), 3 (none), and unknown (4,
    /// negative, large) returning the whole `get_uint` result; allocation pointers with and
    /// without upper words; a nonzero bytes-read result summed onto `get_uint`.
    #[test]
    fn camera_trigger_read_action_boundary() {
        run(
            read_action_old,
            read_action_typed,
            0x0017_12b0,
            SEEDS,
            &|c, r, seed| {
                let types: [u32; 8] = [0, 1, 2, 3, 4, 0xffff_ffff, 0x8000_0000, 5];
                put32(c, R_TYPE_VAL, types[(seed % 8) as usize]);
                let n_raw = match seed % 4 {
                    0 => 4u64,
                    1 => 0x1_0000_0004u64,
                    2 => 0x0000_0001_ffff_fffc,
                    _ => 0x0000_0000_0000_0010,
                };
                c.bus.write64(R_N_RAW, n_raw);
                let bytes = match seed % 3 {
                    0 => 0x10u64,
                    1 => 0xffff_fff0_0000_0016u64,
                    _ => 0x0000_0000_0000_0000,
                };
                c.bus.write64(R_BYTES, bytes);
                put32(c, R_ALLOC_N, 0);
                let hi = if seed % 2 == 0 {
                    0u64
                } else {
                    0x5a5a_0000_0000_0000u64
                };
                c.bus.write64(R_HI, hi);
                fill(c, r, R_ALLOC_BASE, 0x200);
                put32(c, R_OUTPTR, r.next_u32());
                put32(c, 0x004f_f0d8, r.next_u32());
                put32(c, 0x004f_f0dc, r.next_u32());
                put32(c, 0x004f_f0e0, r.next_u32());
                put32(c, GAME_GP.wrapping_sub(0x643c), rf(r));
                put32(c, GAME_GP.wrapping_sub(0x6438), rf(r));
                args(c, &[R_READER, R_OUTPTR]);
            },
        );
    }
}
