//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-3`): `RiderRailslideState_Update` (0x13af28), the grind state's
//! per-tick update: find the nearest rail from the board's pose point, record the contact
//! (material id, moving rail, rail point and velocity), then either align and balance the rider
//! on the rail (relative velocity pulled towards the rail, gravity along it, boost, the lean and
//! roll of the board, the orientation update) or, when the probe rejects the contact, push the
//! rider away from the rail.
//!
//! Guest state stays in guest RAM at its address and layout (the register-level rider code still
//! reads it), through the named offsets below; the part's rider is its virtual-base pointer
//! (`vbase`). The rail search is its value core (`overlap_list_find_nearest_rail_at`: the board's
//! pose point read typed and passed by value, no exposed bone). Calls into code that is still
//! register-level (the probe, the contact handlers, `Math_SinCos`, the rail frame, the attribute
//! lookup, `Rider_UpdateOrientation`, the world matrix) are `gcall`s by address, so the call logs
//! match the old body's.
//!
//! Floats: FPU arithmetic and compares go through [`FpuF32`] (the old operation order, the PS2
//! compare order), the VU0 macro code (vector add/subtract/scale, the four-lane dot, the length,
//! `vdiv`/`vrsqrt` normalise, the cross product) through [`VuF32`] lane by lane in the old
//! instruction order. `f12`/`f13` are set exactly where the old body sets them (callees read them
//! and the boundary oracle compares them at every call): `f12 = 300` at the rail search (it stays
//! set for the later calls), the lean angle at the first `Math_SinCos`, the roll at the second,
//! the orientation gain and `f13 = 1e10` at `Rider_UpdateOrientation`.
//!
//! Buffers a register-level callee reads or fills keep the old frame's size (0x1b0) and offsets:
//! the hit record at `sp+0` (filled by the rail search; `+0x10` is the rail direction, which this
//! function also rewrites), the vector handed to the moving rail's force method (`sp+0xc0`), the
//! rail frame's result (`sp+0xc0`), the `Math_SinCos` outputs (`sp+0x130/0x138`, cos at `+4`),
//! and the orientation vector and axis (`sp+0xe0`, `sp+0x100`). All other scratch of the old
//! frame (the VU spill slots) is Rust values.
//!
//! Tick rate: the alignment share is `time scale * step * 30` per tick, compounded to the 60 Hz
//! result over equal game time ([`alignment_weight`], as the old port did; the stock value at
//! 60 Hz). The step (`.lit4`) follows the rate; the detach impulse, the balance update and the
//! orientation rate stay per update.
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0`-`s2`/`f20`-`f24`, VU0
//! register/accumulator, FCC and HI/LO leftovers, the VU spill scratch, and stale argument
//! registers the callees do not read. Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::skel_bone;
use ssx3_game_base::race::rider_handler::{read_railslide_motion, with_railslide_motion};
use ssx3_game_base::race::{Rider, read_rider, with_rider};
use ssx3_game_base::tick;
use ssx3_game_base::vbase::vbase;
use ssx3_game_intersect::worldsphtree_8::overlap_list_find_nearest_rail_at;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Rider_GetSubState(rider)`.
const GET_SUB_STATE: u32 = 0x0011_fee8;
/// `OverlapList_FindNearestRail(list, point, hit, 1)` (the radius in `f12`): the answer is
/// non-zero when a rail was found (and `hit` filled). Called through its value core (the pose
/// point by value); the tests drop the old body's call.
#[cfg(test)]
const FIND_NEAREST_RAIL: u32 = 0x0033_4680;
/// `Rider_ProbeRail(rider, &hit.pos, &hit.normal)`: non-zero when the rail is taken.
const PROBE_RAIL: u32 = 0x0010_86b8;
/// `BELibrary_GetInstance()`.
const BE_INSTANCE: u32 = 0x0014_dc80;
/// `BELibrary_GetInterface(instance, 3)`.
const BE_INTERFACE: u32 = 0x0014_dd58;
/// `BECharInt_GetAttrib6Factor(interface, character, context)`: the factor in `f0`.
const ATTRIB6_FACTOR: u32 = 0x0014_9208;
/// `Math_SinCos(&sin, &cos)` (the angle in `f12`).
const SIN_COS: u32 = 0x0031_be50;
/// `RiderRailslideState_ComputeRailFrame(&result, state, &normal)`.
const COMPUTE_RAIL_FRAME: u32 = 0x0013_bd80;
/// `Rider_UpdateOrientation(rider, &target_row, &axis)` (the gain in `f12`, the limit in `f13`).
const UPDATE_ORIENTATION: u32 = 0x0012_1aa0;
/// `Rider_BuildWorldMatrix(rider)`.
const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp + 0x1b14`: non-zero once the shared gravity vector is set up.
const GP_GRAVITY_READY: u32 = 0x1b14;
/// The shared gravity vector, `(0, 0, -980, 0)`, written once.
const GRAVITY: u32 = 0x004a_5e50;

/// `.lit4` constants at `gp - off`.
const LIT_STEP: u32 = 0x716c;
const LIT_SPEED_THRESHOLD: u32 = 0x7168;
const LIT_SPEED_GAIN: u32 = 0x7164;
const LIT_SNAP_TIME: u32 = 0x7160;
const LIT_NORM_EPSILON: u32 = 0x715c;
const LIT_REVERSE_BOOST: u32 = 0x7158;
const LIT_FORWARD_BOOST: u32 = 0x7154;
const LIT_STEEP: u32 = 0x7150;
const LIT_EARLY_TIME: u32 = 0x714c;
const LIT_BALANCE_GAIN: u32 = 0x7148;
const LIT_SPECIAL_GAIN: u32 = 0x7144;
const LIT_ATTRIB_GAIN: u32 = 0x7140;
const LIT_SPECIAL_SCALE: u32 = 0x713c;
const LIT_SPECIAL_ROLL_LIMIT: u32 = 0x7138;
const LIT_SPECIAL_LEAN_LIMIT: u32 = 0x7134;
const LIT_BALANCE_SCALE: u32 = 0x7130;
const LIT_LEAN_LIMIT: u32 = 0x712c;
const LIT_ORIENT_LIMIT: u32 = 0x7128;
const LIT_POSITION_EPSILON: u32 = 0x7124;
const LIT_SPEED_EPSILON: u32 = 0x7120;
const LIT_DETACH_IMPULSE: u32 = 0x711c;

/// The state is the railslide motion part; its `_vb$6cRider` word (`+0x50`, a [`vbase`]) names
/// the rider.
const ST_RIDER: u32 = 0x50;

/// The hit record (`sp+0`): position, rail normal, contact velocity, kind, object, material.
const H_POS: u32 = 0x0;
const H_NORMAL: u32 = 0x10;
const H_VELOCITY: u32 = 0x20;
const H_KIND: u32 = 0x4c;
const H_OBJECT: u32 = 0x50;
const H_MATERIAL: u32 = 0x58;
/// The material's flags (bit 2 doubles the balance gain).
const MAT_FLAGS: u32 = 0x1c;
/// The contact object's owner (`+0xc`) whose vtable (`+0xc`) has slot 42 (contact), 43 (force)
/// and 46 (moving rail).
const O_OWNER: u32 = 0xc;
const OWNER_VTABLE: u32 = 0xc;
const VT_CONTACT: u32 = 42;
const VT_FORCE: u32 = 43;
const VT_MOVING: u32 = 46;

/// The frame of the old body and the buffers in it.
const FRAME: u32 = 0x1b0;
const SP_VECTOR: u32 = 0xc0;
const SP_ORIENT_TARGET: u32 = 0xe0;
const SP_AXIS: u32 = 0x100;
const SP_LEAN_SIN: u32 = 0x130;
const SP_LEAN_COS: u32 = 0x134;
const SP_ROLL_SIN: u32 = 0x138;
const SP_ROLL_COS: u32 = 0x13c;

/// The rider sub state the grind enters (the roll accumulator is cleared).
const SUB_STATE_GRIND: u32 = 0xc;

/// Stances 3 and 4 are the special (grind) stances.
fn special_stance(s: u32) -> bool {
    s == 3 || s == 4
}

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

/// `vmulx.xyzw` / `vmulq.xyzw`: every lane times a scalar.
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

/// `a / s` through `vdiv` (Q = 1 / s) and a scale by Q.
fn vdivide(a: V4, s: FpuF32) -> V4 {
    vscale(a, VuF32::div(VuF32::ONE, vu(s)))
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

/// `rider = state->rider` (the part's virtual-base pointer).
fn rider_of(c: &mut Cpu, this: u32) -> u32 {
    vbase(c, this.wrapping_add(ST_RIDER))
}

/// The per-update share of the rail alignment that keeps the 60 Hz blend over equal game time.
///
/// Each update replaces a share `k` of the velocity's cross-rail component, keeping `1 - k`. At
/// 60 Hz that share is `k60 = time_scale * (1/60) * 30` (the stock value, returned unchanged).
/// Off 60 Hz the `n = hz/60` updates in one sixtieth must compound to the same remainder:
/// `(1 - w)^n = 1 - k60`, so `w = 1 - (1 - k60)^(60/hz)` (in f64, back to f32 bits). Above 1 (or
/// negative or NaN) no real share reproduces the stock result, so the stock one is kept.
fn alignment_weight(c: &mut Cpu, stock: FpuF32, timescale: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        return stock;
    }
    let k60 = (timescale * FpuF32(tick::STEP_60) * fc(30.0)).to_f32();
    if (0.0..=1.0).contains(&k60) {
        let w = 1.0 - (1.0 - f64::from(k60)).powf(60.0 / f64::from(hz));
        FpuF32((w as f32).to_bits())
    } else {
        stock
    }
}

// --- RiderRailslideState_Update. ---------------------------------------------------------------

/// The values the contact paths carry from the search.
struct Search {
    /// The tick step (`time scale * step`).
    dt: FpuF32,
    /// The rider's raw time scale.
    timescale: FpuF32,
    /// The base balance gain squared.
    speed_squared: FpuF32,
    /// The model and bone of the pose point the rail is searched from (`pose table + node * 32`).
    model: u32,
    node: u32,
}

/// The position quad of the pose point of `search`; a pointer in no live block or a bone past
/// the block halts.
fn search_point(c: &mut Cpu, search: &Search) -> V4 {
    pose_point(c, search.model, search.node)
}

/// The position quad of bone `node` of the skeleton `model`; a pointer in no live block or a
/// bone past the block halts.
fn pose_point(c: &mut Cpu, model: u32, node: u32) -> V4 {
    match skel_bone(c, model, node) {
        Some(r) => [VuF32(r[0]), VuF32(r[1]), VuF32(r[2]), VuF32(r[3])],
        None => {
            (c.hooks.fatal)(
                c,
                0x0013_af28,
                "RiderRailslideState_Update: skeleton array missing or bone past its block",
            );
            [VuF32::ZERO; 4]
        }
    }
}

/// `void RiderRailslideState_Update(RiderRailslideState* this)` (0x13af28).
pub fn rider_railslide_state_update(c: &mut Cpu, this: u32) -> R<()> {
    framed(c, FRAME, |c, sp| update_body(c, this, sp))
}

fn update_body(c: &mut Cpu, this: u32, sp: u32) -> R<()> {
    // The roll accumulator restarts when entering the grind sub state.
    let rider = rider_of(c, this);
    let sub = gcall(c, GET_SUB_STATE, [rider])?;
    if sub == SUB_STATE_GRIND {
        with_railslide_motion(c, this, |m| m.crooked_slide_angle = 0.0);
    }

    // Clamp the speed to the rider's maximum before searching.
    let rider = rider_of(c, this);
    let vel = rvec(c, rider, |r| r.velocity);
    let speed = fp(vlength(vel));
    let max = rfl(c, rider, |r| r.terminal_velocity);
    if max.lt(speed) {
        let ratio = max.div(speed);
        wvec(c, rider, vscale(vel, vu(ratio)), |r, v| r.velocity = v);
    }

    // Search the rail from the board's pose point.
    let rider = rider_of(c, this);
    let timescale = rfl(c, rider, |r| r.time_scale);
    let step = lit(c, LIT_STEP);
    with_railslide_motion(c, this, |m| m.force_natural_air = 1);
    with_rider(c, rider, |r| r.riding_flex_rail = 0);
    let dt = timescale * step;
    let rider = rider_of(c, this);
    let (pose, node, list) = read_rider(c, rider, |r| {
        (r.anim_model, r.bone_board_root as u32, r.overlap_list)
    });
    let hit = sp;
    // The pose point by value (the core lends it to the rail searches); the core leaves the
    // radius 300 in `f12` for the later calls.
    let point = pose_point(c, pose, node);
    let found = overlap_list_find_nearest_rail_at(c, sx(list), point, sx(hit), 1, fc(300.0))?;
    if found != 0 {
        let search = Search {
            dt,
            timescale,
            speed_squared: FpuF32::ZERO,
            model: pose,
            node,
        };
        contact(c, this, sp, search)?;
    }
    let rider = rider_of(c, this);
    gcall(c, BUILD_WORLD_MATRIX, [rider])?;
    Ok(())
}

/// The rail was found: dispatch the contact objects, record the contact, probe the rail, then
/// align or push away.
fn contact(c: &mut Cpu, this: u32, sp: u32, mut search: Search) -> R<()> {
    let hit = sp;
    let dir = sp + H_NORMAL;

    // The contact object tells whether the rail moves.
    let object = rd32(c, sp + H_OBJECT);
    if object != 0 {
        let owner = rd32(c, object + O_OWNER);
        if owner != 0 {
            let moving = gvcall(c, owner, OWNER_VTABLE, VT_MOVING, &[])?;
            if moving != 0 {
                let rider = rider_of(c, this);
                with_rider(c, rider, |r| r.riding_flex_rail = 1);
            }
        }
    }
    // The material id, or -1 when the rail has none.
    let material = rd32(c, sp + H_MATERIAL);
    let id = if material != 0 {
        rd32(c, material)
    } else {
        0xffff_ffff
    };
    with_railslide_motion(c, this, |m| m.spline_id = id);
    // The contact handler sees the hit.
    let object = rd32(c, sp + H_OBJECT);
    if object != 0 {
        let owner = rd32(c, object + O_OWNER);
        if owner != 0 {
            gvcall(c, owner, OWNER_VTABLE, VT_CONTACT, &[hit])?;
        }
    }

    // The rider takes the contact kind, the rail point and the contact velocity.
    let rider = rider_of(c, this);
    let kind = rd32(c, sp + H_KIND);
    with_rider(c, rider, |r| r.surface_type = kind as i32);
    let rider = rider_of(c, this);
    let point = rdq(c, sp + H_POS);
    wvec(c, rider, point, |r, v| r.ground_contact_point = v);
    let rider = rider_of(c, this);
    let contact_velocity = rdq(c, sp + H_VELOCITY);
    wvec(c, rider, contact_velocity, |r, v| r.ground_velocity = v);

    // The base gain: 0.5 below the speed threshold, `speed * 0.0009` from it.
    let rider = rider_of(c, this);
    let speed = fp(vlength(rvec(c, rider, |r| r.velocity)));
    let threshold = lit(c, LIT_SPEED_THRESHOLD);
    let mut gain = fc(0.5);
    if !speed.lt(threshold) {
        let per = lit(c, LIT_SPEED_GAIN);
        gain = speed * per;
    }
    // Attached for less than the snap time resets the probe blend.
    let attached = FpuF32::from_f32(read_railslide_motion(c, this, |m| m.rail_time));
    let snap = lit(c, LIT_SNAP_TIME);
    search.speed_squared = gain * gain;
    if attached.lt(snap) {
        with_rider(c, rider, |r| r.slewed[9].cur = fc(2.0).to_f32());
    }

    let rider = rider_of(c, this);
    let taken = gcall(c, PROBE_RAIL, [rider, hit, dir])?;
    if taken == 0 {
        detach_push(c, this, sp, &search)
    } else {
        attach(c, this, sp, &search, gain)
    }
}

/// The probe took the rail: align the relative velocity, gravity and boost along it, balance
/// and lean the board, rebuild the orientation.
fn attach(c: &mut Cpu, this: u32, sp: u32, search: &Search, base_gain: FpuF32) -> R<()> {
    let hit = sp;
    let dir = sp + H_NORMAL;
    let dt = search.dt;
    let zero = FpuF32::ZERO;
    let one = FpuF32::ONE;

    // --- Alignment blend. ---
    let rider = rider_of(c, this);
    let attached = FpuF32::from_f32(read_railslide_motion(c, this, |m| m.rail_time)) + dt;
    with_railslide_motion(c, this, |m| m.force_natural_air = 0);
    with_railslide_motion(c, this, |m| m.rail_time = attached.to_f32());
    // The relative velocity, projected onto the rail direction (flipped when it points back).
    let (rider_velocity, base_velocity) =
        read_rider(c, rider, |r| (lanes(r.velocity), lanes(r.ground_velocity)));
    let relative = vsub(rider_velocity, base_velocity);
    let mut along = fp(vdot(relative, rdq(c, dir)));
    if along.lt(zero) {
        along = -along;
        let flipped = vscale(rdq(c, dir), VuF32::from_f32(-1.0));
        wrq(c, dir, flipped);
    }
    let normal = rdq(c, dir);
    with_railslide_motion(c, this, |m| m.rail_norm = floats(normal));

    // The rider is pulled towards the rail, at most `dt * 1000` along its up row.
    let limit = dt * fc(1000.0);
    let offset = vsub(rdq(c, hit + H_POS), search_point(c, search));
    let neg_limit = -limit;
    let rider = rider_of(c, this);
    let (side_row, up_row) = read_rider(c, rider, |r| (lanes(r.matrix[0]), lanes(r.matrix[2])));
    let side = fp(vdot(side_row, offset));
    let up = fp(vdot(offset, up_row));
    let up = if neg_limit.le(up) {
        up.min(limit)
    } else {
        neg_limit
    };
    let rider = rider_of(c, this);
    let pull = vscale(rvec(c, rider, |r| r.matrix[2]), vu(up));
    let share = dt * fc(30.0);
    let weight = alignment_weight(c, share, search.timescale);
    let pos = rvec(c, rider, |r| r.position);
    wvec(c, rider, vadd(pos, pull), |r, v| r.position = v);
    // The cross-rail component keeps `1 - w`; the velocity is restored to its speed.
    let along_dir = vscale(rdq(c, dir), vu(along));
    let keep = one - weight;
    let relative_speed = fp(vlength(relative));
    let blended = vadd(vscale(along_dir, vu(weight)), vscale(relative, vu(keep)));
    let epsilon = lit(c, LIT_NORM_EPSILON);
    let blended_speed = fp(vlength(blended));
    let velocity = if epsilon.lt(blended_speed) {
        vscale(blended, vu(relative_speed.div(blended_speed)))
    } else {
        blended
    };

    // --- Gravity, boost and the moving rail's force. ---
    let rider = rider_of(c, this);
    let base_velocity = rvec(c, rider, |r| r.ground_velocity);
    wvec(c, rider, vadd(velocity, base_velocity), |r, v| {
        r.velocity = v
    });
    if rd32(c, GP_BASE + GP_GRAVITY_READY) == 0 {
        wrf(c, GRAVITY + 0xc, zero);
        wrf(c, GRAVITY + 0x8, fc(-980.0));
        wr32(c, GP_BASE + GP_GRAVITY_READY, 1);
        wrf(c, GRAVITY, zero);
        wrf(c, GRAVITY + 0x4, zero);
    }
    let gravity = rdq(c, GRAVITY);
    let g_along = vdot(gravity, rdq(c, dir));
    let g_pull = vscale(rdq(c, dir), g_along);
    let no_along = vscale(along_dir, VuF32::ZERO);
    let mut acc = vsub(g_pull, no_along);
    let rider = rider_of(c, this);
    let boost = rfl(c, rider, |r| r.boost_strength);
    if zero.lt(boost) {
        let strength = if zero.lt(along) {
            lit(c, LIT_FORWARD_BOOST)
        } else {
            lit(c, LIT_REVERSE_BOOST)
        };
        let amount = boost * strength;
        acc = vadd(acc, vscale(rdq(c, dir), vu(amount)));
    }
    let object = rd32(c, sp + H_OBJECT);
    if object != 0 {
        let owner = rd32(c, object + O_OWNER);
        if owner != 0 {
            let gravity = rdq(c, GRAVITY);
            wrq(c, sp + SP_VECTOR, vsub(gravity, no_along));
            gvcall(c, owner, OWNER_VTABLE, VT_FORCE, &[hit, sp + SP_VECTOR])?;
        }
    }
    // Integrate velocity and position.
    let rider = rider_of(c, this);
    let impulse = vscale(acc, vu(dt));
    let vel = vadd(rvec(c, rider, |r| r.velocity), impulse);
    wvec(c, rider, vel, |r, v| r.velocity = v);
    let rider = rider_of(c, this);
    let step = vscale(rvec(c, rider, |r| r.velocity), vu(dt));
    let pos = rvec(c, rider, |r| r.position);
    wvec(c, rider, vadd(pos, step), |r, v| r.position = v);
    let clamped = if fc(0.5).le(base_gain) {
        base_gain.min(fc(2.0))
    } else {
        fc(0.5)
    };

    // The turn: the steer value times the clamped speed in degrees, sign by the up row's z.
    let rider = rider_of(c, this);
    let angle = clamped * fc(180.0);
    let up_z = rfl(c, rider, |r| r.matrix[2][2]);
    let mut steer = rfl(c, rider, |r| r.slewed[5].cur);
    if up_z.lt(zero) {
        steer = -steer;
    }
    let mut turn = steer * angle;
    let normal_z = rdf(c, dir + 8).abs();
    let steep = lit(c, LIT_STEEP).lt(normal_z);

    // --- Balance gain. ---
    let attached = FpuF32::from_f32(read_railslide_motion(c, this, |m| m.rail_time));
    let early = lit(c, LIT_EARLY_TIME);
    let gain = if !attached.lt(early) && !steep {
        let rider = rider_of(c, this);
        let mut gain = lit(c, LIT_BALANCE_GAIN);
        let stance = read_rider(c, rider, |r| r.railslide_mode) as u32;
        let material = rd32(c, sp + H_MATERIAL);
        if special_stance(stance) {
            gain = lit(c, LIT_SPECIAL_GAIN);
        }
        let doubled = material != 0 && rd32(c, material + MAT_FLAGS) & 4 != 0;
        if doubled {
            gain = gain + gain;
        } else if side.abs().lt(fc(2.5)) {
            gain = gain.min(fc(-1.0));
        }
        let instance = gcall(c, BE_INSTANCE, [])?;
        let interface = gcall(c, BE_INTERFACE, [instance, 3])?;
        let rider = rider_of(c, this);
        let (context, character) =
            read_rider(c, rider, |r| (r.stats_index as u32, r.ai_index as u32));
        gcall(c, ATTRIB6_FACTOR, [interface, character, context])?;
        let factor = FpuF32(c.f[0]);
        let scaled = factor * lit(c, LIT_ATTRIB_GAIN);
        let denominator = scaled + one;
        gain * one.div(denominator)
    } else {
        fc(-5.0)
    };

    // --- Lean and roll targets. ---
    let side_used = if zero.le(gain) {
        let low = fc(-20.0);
        if low.le(side) {
            side.min(fc(20.0))
        } else {
            low
        }
    } else {
        side
    };
    let inverse = one.div(search.speed_squared);
    let spread = if one.le(inverse) {
        inverse.min(fc(4.0))
    } else {
        one
    };
    let product = side_used * (gain * spread);
    let rider = rider_of(c, this);
    let up_z = rfl(c, rider, |r| r.matrix[2][2]);
    turn = turn - product;
    if up_z.lt(zero) && side.abs().lt(fc(20.0)) {
        turn = if zero.lt(side) {
            turn.min(fc(-360.0))
        } else {
            turn.max(fc(360.0))
        };
    }
    // The lateral move.
    let rider = rider_of(c, this);
    let lateral = vscale(rvec(c, rider, |r| r.matrix[0]), vu(turn * dt));
    let rider = rider_of(c, this);
    let pos = rvec(c, rider, |r| r.position);
    wvec(c, rider, vadd(pos, lateral), |r, v| r.position = v);

    let rider = rider_of(c, this);
    let stance = read_rider(c, rider, |r| r.railslide_mode) as u32;
    let minus_one = fc(-1.0);

    let (target, roll) = if special_stance(stance) {
        let scaled = side * lit(c, LIT_SPECIAL_SCALE);
        let lean = if minus_one.le(scaled) {
            scaled.min(one)
        } else {
            minus_one
        };
        let roll_limit = lit(c, LIT_SPECIAL_ROLL_LIMIT);
        let old_roll = FpuF32::from_f32(read_railslide_motion(c, this, |m| m.crooked_slide_angle));
        let negative = -roll_limit;
        let lean_limit = lit(c, LIT_SPECIAL_LEAN_LIMIT);
        with_railslide_motion(c, this, |m| m.rail_off_center = lean.to_f32());
        (
            lean * lean_limit,
            if negative.le(old_roll) {
                old_roll.min(roll_limit)
            } else {
                negative
            },
        )
    } else {
        let scaled = side * lit(c, LIT_BALANCE_SCALE);
        let lean = if minus_one.le(scaled) {
            scaled.min(one)
        } else {
            minus_one
        };
        let lean_limit = lit(c, LIT_LEAN_LIMIT);
        let old_roll = FpuF32::from_f32(read_railslide_motion(c, this, |m| m.crooked_slide_angle));
        let negative = -lean_limit;
        with_railslide_motion(c, this, |m| m.rail_off_center = lean.to_f32());
        (
            lean * lean_limit,
            if negative.le(old_roll) {
                old_roll.min(lean_limit)
            } else {
                negative
            },
        )
    };
    // Slew the lean angle towards the target (`300` per second).
    let rider = rider_of(c, this);
    let up_z = rfl(c, rider, |r| r.matrix[2][2]);
    let target = if up_z.lt(zero) { -target } else { target };
    let slew = dt * fc(300.0);
    let current = FpuF32::from_f32(read_railslide_motion(c, this, |m| m.rail_lean_angle));
    let lean_angle = if (target + slew).lt(current) {
        current - slew
    } else if current.lt(target - slew) {
        current + slew
    } else {
        target
    };

    // --- Orientation rebuild. ---
    with_railslide_motion(c, this, |m| m.rail_lean_angle = lean_angle.to_f32());
    c.f[12] = lean_angle.0;
    gcall(c, SIN_COS, [sp + SP_LEAN_SIN, sp + SP_LEAN_COS])?;
    c.peek_at(&[this], |c| {
        gcall(c, COMPUTE_RAIL_FRAME, [sp + SP_VECTOR, this, dir])
    })?;
    let rider = rider_of(c, this);
    c.f[12] = roll.0;
    let frame_dir = rdq(c, sp + SP_VECTOR);
    wvec(c, rider, frame_dir, |r, v| r.ground_normal = v);
    let normal = rdq(c, dir);
    let cross = vcross(frame_dir, normal);
    let lean_cos = VuF32(rd32(c, sp + SP_LEAN_COS));
    let lean_sin = VuF32(rd32(c, sp + SP_LEAN_SIN));
    let target_row = vadd(vscale(frame_dir, lean_cos), vscale(cross, lean_sin));
    wrq(c, sp + SP_ORIENT_TARGET, target_row);
    gcall(c, SIN_COS, [sp + SP_ROLL_SIN, sp + SP_ROLL_COS])?;
    let roll_cos = VuF32(rd32(c, sp + SP_ROLL_COS));
    let roll_sin = VuF32(rd32(c, sp + SP_ROLL_SIN));
    let normal = rdq(c, dir);
    let second = vsub(vscale(cross, roll_cos), vscale(normal, roll_sin));
    c.f[13] = lit(c, LIT_ORIENT_LIMIT).0;
    let axis = vnormalize(vcross(second, target_row));
    wrq(c, sp + SP_AXIS, axis);
    let rider = rider_of(c, this);
    let (facing, time_scale) = read_rider(c, rider, |r| {
        (lanes(r.matrix[1]), FpuF32::from_f32(r.time_scale))
    });
    let alignment = fp(vdot(axis, facing));
    let f = alignment * fc(0.5) + fc(0.5);
    let rest = one - f;
    let gain = (f * fc(15.0) + rest) * time_scale;
    c.f[12] = gain.0;
    gcall(
        c,
        UPDATE_ORIENTATION,
        [rider, sp + SP_ORIENT_TARGET, sp + SP_AXIS],
    )?;
    Ok(())
}

/// The probe rejected the contact: push the rider away from the rail along the separation
/// direction (the rail normal when the board sits on the rail or the separation lines up with
/// it), kept off the velocity direction, and add the detach impulse.
fn detach_push(c: &mut Cpu, this: u32, sp: u32, search: &Search) -> R<()> {
    let hit = sp;
    let dir = sp + H_NORMAL;
    let zero = FpuF32::ZERO;
    let separation = vsub(search_point(c, search), rdq(c, hit + H_POS));
    let length = fp(vlength(separation));
    let epsilon = lit(c, LIT_POSITION_EPSILON);
    let normal = rdq(c, dir);
    let mut push = normal;
    if !length.lt(epsilon) {
        let unit = vdivide(separation, length);
        let alignment = fp(vdot(unit, normal)).abs();
        push = if fc(0.5).lt(alignment) { normal } else { unit };
    }
    let rider = rider_of(c, this);
    let vel = rvec(c, rider, |r| r.velocity);
    let approach = fp(vdot(vel, push));
    if approach.lt(zero) {
        let epsilon = lit(c, LIT_SPEED_EPSILON);
        let speed = fp(vlength(vel));
        if speed.lt(epsilon) {
            push = normal;
        } else {
            let along = approach.div(speed);
            let rest = vsub(push, vscale(vel, vu(along)));
            let rest_length = fp(vlength(rest));
            if !epsilon.lt(rest_length) {
                push = vdivide(vel, speed);
            } else {
                push = vdivide(rest, rest_length);
            }
        }
    }
    let impulse = lit(c, LIT_DETACH_IMPULSE);
    let add = vscale(push, vu(impulse));
    let rider = rider_of(c, this);
    let vel = rvec(c, rider, |r| r.velocity);
    wvec(c, rider, vadd(vel, add), |r, v| r.velocity = v);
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

fn a_rider_railslide_state_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_railslide_state_update(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0013_af28,
    a_rider_railslide_state_update,
    "RiderRailslideState_Update",
)];

#[cfg(test)]
mod tests {
    use ssx3_game_base::difftest::Portable as _;
    const ST_ATTACHED: u32 = 0x14;
    const ST_LEAN: u32 = 0x10;
    const ST_ROLL: u32 = 0x1c;
    use super::*;

    /// The pose source's bone list (the model's bone table).
    const POSE_LIST: u32 = ssx3_game_animation::animmodel::MODEL_BONES;

    /// The rider offsets the fixtures write raw.
    const R_POS: u32 = 0x110;
    const R_VEL: u32 = 0x1e0;
    const R_SIDE: u32 = 0x1a0;
    const R_FWD: u32 = 0x1b0;
    const R_UP: u32 = 0x1c0;
    const R_STEER: u32 = 0x22c;
    const R_PROBE_BLEND: u32 = 0x25c;
    const R_MAX_SPEED: u32 = 0x2e4;
    const R_BOOST: u32 = 0x2fc;
    const R_TIME_SCALE: u32 = 0x300;
    const R_SUBTYPE: u32 = 0x328;
    const R_RAIL_UP: u32 = 0x370;
    const R_BASE_VELOCITY: u32 = 0x3d0;
    const R_SURFACE: u32 = 0x438;
    const R_RAIL_POINT: u32 = 0x460;
    const R_MOVING_RAIL: u32 = 0x5ac;
    const R_POSE_SOURCE: u32 = 0x780;
    const R_OVERLAP: u32 = 0x860;
    const R_CHARACTER: u32 = 0x86c;
    const R_BOARD_NODE: u32 = 0x8a0;
    const R_ATTRIB_CONTEXT: u32 = 0xb34;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, put_vec};
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    /// This module's gate word and magic (other modules of the crate hook the same slots), and
    /// its fixture data in `DATA+0x10000..0x40000`.
    const GATE: u32 = DATA + 0x6380;
    const MAGIC: u32 = 0x5e07_0038;
    /// The state, the scripts of the fakes (eight answers per kind, 0x40 bytes each), the rider.
    const THIS: u32 = DATA + 0x1_0000;
    const SCRIPT: u32 = DATA + 0x1_0100;
    const RIDER: u32 = DATA + 0x1_1000;
    /// The pose source, its origin table (entries of 32 bytes).
    const POSE: u32 = DATA + 0x1_2000;
    const TABLE: u32 = DATA + 0x1_2100;
    /// The hit record the fake search copies, the material, the contact object, its owner and
    /// the owner's vtable.
    const HITSRC: u32 = DATA + 0x1_3000;
    const MAT: u32 = DATA + 0x1_3200;
    const OBJ: u32 = DATA + 0x1_3300;
    const OWNER: u32 = DATA + 0x1_3400;
    const VT: u32 = DATA + 0x1_3500;
    /// What the fakes record (the orientation call's `f12`, `f13` and vectors, the force
    /// method's vector).
    const REC: u32 = DATA + 0x1_4000;
    /// The fakes' answers for the BE library and the overlap list.
    const INST: u32 = DATA + 0x1_5000;
    const IFACE: u32 = DATA + 0x1_5100;
    const LIST: u32 = DATA + 0x1_5200;
    /// The overlap list's one rail modifier record (the list itself, `OverlapList`, is 0xa14
    /// bytes at `LIST` plus up to 0xff0).
    const RAIL_OBJ: u32 = DATA + 0x1_7000;
    /// The overlap list's typed table (count and records), a record's type and data words.
    const LIST_TYPED_COUNT: u32 = 0x210;
    const LIST_TYPED: u32 = 0x214;
    const OBJ_TYPE: u32 = 0x08;
    const OBJ_DATA: u32 = 0x0c;
    /// `RailModifier_FindClosestPoint(data, box, box, pos, mask, &count, &dist, out)`: what the
    /// real rail search asks the fixture's record.
    const RAIL_SEARCH: u32 = 0x0035_c698;
    /// What the rail search's position lane is compared as: the old body hands on the bone's
    /// address, the value core a copy in its frame; the fake records the four words.
    const POS_MARK: u64 = 0x0b0e;

    /// The methods of the owner's vtable: real addresses whose slots the fakes hook.
    const METH_MOVING: u32 = 0x0012_5970;
    const METH_CONTACT: u32 = 0x0011_3648;
    const METH_FORCE: u32 = 0x0011_fa10;

    const K_SUB: u32 = 0;
    const K_FOUND: u32 = 1;
    const K_MOVING: u32 = 2;
    const K_PROBE: u32 = 3;
    const K_ATTR: u32 = 4;
    const K_FRAME: u32 = 5;
    const SEEDS: u32 = 1500;

    thread_local! {
        /// (callee, key) of every gated fake call made in this test thread.
        static HITS: RefCell<BTreeSet<(u32, u32)>> = const { RefCell::new(BTreeSet::new()) };
    }

    fn record(target: u32, key: u32) {
        HITS.with(|h| {
            h.borrow_mut().insert((target, key));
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

    gated_fakes! {
        fake_sub s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let v = next(c, K_SUB);
            record(0x0011_fee8, v);
            answer(c, v)
        };
        fake_rail s11 OVERRIDE_0035C698 f_0035c698__generated |c| {
            // The real rail search's one record: the hit record copied from the fixture, the
            // scripted count, and the position it was handed recorded.
            let (pos, count_at, hit) =
                (c.g[A3][0] as u32, c.g[T1][0] as u32, c.g[T3][0] as u32);
            let q = c.bus.read128(pos);
            c.bus.write128(REC + 0x80, q);
            for i in 0..0x20 {
                let w = c.bus.read32(HITSRC + 4 * i);
                c.bus.write32(hit + 4 * i, w);
            }
            let v = next(c, K_FOUND);
            c.bus.write32(count_at, v);
            record(RAIL_SEARCH, v);
            answer(c, 0)
        };
        fake_probe s00 OVERRIDE_001086B8 f_001086b8__generated |c| {
            let v = next(c, K_PROBE);
            record(0x0010_86b8, v);
            answer(c, v)
        };
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            // Sine and cosine of the angle, written through the pointers.
            let x = f32::from_bits(c.f[12]);
            let (s, k) = (x.psin(), x.pcos());
            let (ps, pk) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            c.bus.write32(ps, s.to_bits());
            c.bus.write32(pk, k.to_bits());
            answer(c, 0)
        };
        fake_frame s01 OVERRIDE_0013BD80 f_0013bd80__generated |c| {
            // The rail frame: a scripted vector written through the result pointer.
            let out = c.g[A0][0] as u32;
            let q = [next(c, K_FRAME), next(c, K_FRAME), next(c, K_FRAME), next(c, K_FRAME)];
            put_vec(c, out, q);
            record(0x0013_bd80, 0);
            answer(c, 0)
        };
        fake_inst s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| answer(c, INST);
        fake_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| answer(c, IFACE);
        fake_attr s01 OVERRIDE_00149208 f_00149208__generated |c| {
            let bits = next(c, K_ATTR);
            record(0x0014_9208, 0);
            answer_f(c, bits)
        };
        fake_orient s00 OVERRIDE_00121AA0 f_00121aa0__generated |c| {
            let f12 = c.f[12];
            let f13 = c.f[13];
            c.bus.write32(REC + 0x40, f12);
            c.bus.write32(REC + 0x44, f13);
            let (a1, a2) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
            let (q1, q2) = (c.bus.read128(a1), c.bus.read128(a2));
            c.bus.write128(REC + 0x50, q1);
            c.bus.write128(REC + 0x60, q2);
            record(0x0012_1aa0, 0);
            answer(c, 0)
        };
        fake_matrix s00 OVERRIDE_0011E098 f_0011e098__generated |c| answer(c, 0);
        fake_moving s00 OVERRIDE_00125970 f_00125970__generated |c| {
            let v = next(c, K_MOVING);
            record(METH_MOVING, v);
            answer(c, v)
        };
        fake_contact s00 OVERRIDE_00113648 f_00113648__generated |c| {
            record(METH_CONTACT, 0);
            answer(c, 0)
        };
        fake_force s00 OVERRIDE_0011FA10 f_0011fa10__generated |c| {
            let a2 = c.g[A2][0] as u32;
            let q = c.bus.read128(a2);
            c.bus.write128(REC + 0x70, q);
            record(METH_FORCE, 0);
            answer(c, 0)
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_lit(c: &mut Cpu, off: u32, x: f32) {
        put32(c, GAME_GP - off, x.to_bits());
    }

    fn put_f(c: &mut Cpu, a: u32, x: f32) {
        put32(c, a, x.to_bits());
    }

    /// A random lane: small and large magnitudes of both signs.
    fn lane(r: &mut Rng) -> u32 {
        pick(
            r,
            &[
                3.0f32, -2.0, 0.5, -0.25, 7.0, -40.0, 400.0, -300.0, 0.0, 1.5,
            ],
        )
        .to_bits()
    }

    fn rand_vec(r: &mut Rng) -> [u32; 4] {
        let w = pick(r, &[0.0f32, 1.0]).to_bits();
        [lane(r), lane(r), lane(r), w]
    }

    /// The `.lit4` pool the function reads.
    fn pool(c: &mut Cpu) {
        put32(c, GAME_GP - LIT_STEP, tick::step_bits(60));
        put_lit(c, LIT_SPEED_THRESHOLD, 555.56);
        put_lit(c, LIT_SPEED_GAIN, 0.0009);
        put_lit(c, LIT_SNAP_TIME, 0.6);
        put_lit(c, LIT_NORM_EPSILON, 0.001);
        put_lit(c, LIT_REVERSE_BOOST, -2450.0);
        put_lit(c, LIT_FORWARD_BOOST, 2450.0);
        put_lit(c, LIT_STEEP, 0.92);
        put_lit(c, LIT_EARLY_TIME, 0.6);
        put_lit(c, LIT_BALANCE_GAIN, 0.3);
        put_lit(c, LIT_SPECIAL_GAIN, 1.8);
        put_lit(c, LIT_ATTRIB_GAIN, 1.65);
        put_lit(c, LIT_SPECIAL_SCALE, 1.0 / 70.0);
        put_lit(c, LIT_SPECIAL_ROLL_LIMIT, 0.698_131_8);
        put_lit(c, LIT_SPECIAL_LEAN_LIMIT, 0.523_598_8);
        put_lit(c, LIT_BALANCE_SCALE, 1.0 / 30.0);
        put_lit(c, LIT_LEAN_LIMIT, 0.349_065_9);
        put_lit(c, LIT_ORIENT_LIMIT, 1.0e10);
        put_lit(c, LIT_POSITION_EPSILON, 0.001);
        put_lit(c, LIT_SPEED_EPSILON, 0.001);
        put_lit(c, LIT_DETACH_IMPULSE, 277.777_77);
    }

    fn script(c: &mut Cpu, r: &mut Rng, kind: u32, of: &[u32]) {
        put32(c, SCRIPT + kind * 0x40, r.next_u32() % 8);
        for i in 0..8u32 {
            let v = pick(r, of);
            put32(c, SCRIPT + kind * 0x40 + 4 + 4 * i, v);
        }
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_0038_0000_0000 ^ 0x13_af28, 0);
        c.pc = 0x0013_af28;
        arm(c);
        c.g[A0][0] = sx(THIS);
        pool(c);
        // The stack words neither body writes before reading are the same (zero).
        for off in (0..0x300u32).step_by(4) {
            put32(c, crate::difftest::SP - 0x300 + off, 0);
        }

        // The state: the old contents the function overwrites (so every store shows), the
        // attachment age on both sides of the snap and early times, the roll and lean.
        for off in (0..0x30u32).step_by(4) {
            let v = r.next_u32() | 1;
            put32(c, THIS + off, v);
        }
        put32(c, THIS + ST_RIDER, RIDER);
        let attached = pick(&mut r, &[0.0f32, 0.3, 0.59, 0.6, 1.0, 2.0]);
        put_f(c, THIS + ST_ATTACHED, attached);
        let roll = pick(&mut r, &[0.0f32, 0.2, -0.5, 0.9, -0.9, 1.0]);
        put_f(c, THIS + ST_ROLL, roll);
        let lean = pick(&mut r, &[0.0f32, 0.1, -0.3, 1.0, 0.4]);
        put_f(c, THIS + ST_LEAN, lean);

        // The rider.
        for off in [
            R_POS,
            R_SIDE,
            R_FWD,
            R_UP,
            R_RAIL_UP,
            R_BASE_VELOCITY,
            R_RAIL_POINT,
        ] {
            let q = rand_vec(&mut r);
            put_vec(c, RIDER + off, q);
        }
        let mut vel = rand_vec(&mut r);
        let scale = pick(&mut r, &[0.02f32, 0.5, 1.0, 3.0]);
        for lane_bits in vel.iter_mut().take(3) {
            *lane_bits = (f32::from_bits(*lane_bits) * scale).to_bits();
        }
        put_vec(c, RIDER + R_VEL, vel);
        let max = pick(&mut r, &[100.0f32, 700.0, 5000.0, 20.0]);
        put_f(c, RIDER + R_MAX_SPEED, max);
        let steer = pick(&mut r, &[0.0f32, 0.5, -1.0, 2.0]);
        put_f(c, RIDER + R_STEER, steer);
        let boost = pick(&mut r, &[0.0f32, 1.0, -1.0, 0.5]);
        put_f(c, RIDER + R_BOOST, boost);
        let ts = pick(&mut r, &[1.0f32, 0.5, 2.0, 0.9]);
        put_f(c, RIDER + R_TIME_SCALE, ts);
        let stance = pick(&mut r, &[0u32, 3, 4, 5, 3, 1]);
        put32(c, RIDER + R_SUBTYPE, stance);
        for off in [R_SURFACE, R_MOVING_RAIL, R_PROBE_BLEND] {
            let v = r.next_u32() | 1;
            put32(c, RIDER + off, v);
        }
        put32(c, RIDER + R_POSE_SOURCE, POSE);
        put32(c, POSE + POSE_LIST, TABLE);
        c.note_block(TABLE, 0x20 * 4);
        let node = r.next_u32() % 4;
        put32(c, RIDER + R_BOARD_NODE, node);
        let list = LIST + (r.next_u32() & 0xff0);
        put32(c, RIDER + R_OVERLAP, list);
        // The list: one rail modifier record (the real rail search asks it).
        put32(c, list + LIST_TYPED_COUNT, 1);
        put32(c, list + LIST_TYPED, RAIL_OBJ);
        put32(c, RAIL_OBJ + OBJ_TYPE, 2);
        put32(c, RAIL_OBJ + OBJ_DATA, 0x0da7_a5e7);
        let character = r.next_u32() % 8;
        put32(c, RIDER + R_CHARACTER, character);
        let context = 0x6000 + (r.next_u32() & 0xff0);
        put32(c, RIDER + R_ATTRIB_CONTEXT, context);
        let mut entry = [0u32; 4];
        for i in 0..4u32 {
            let q = rand_vec(&mut r);
            put_vec(c, TABLE + 0x20 * i, q);
            if i == node {
                entry = q;
            }
        }

        // The shared gravity: set up or not, with its old contents.
        let ready = pick(&mut r, &[0u32, 1, 1]);
        put32(c, GP_BASE + GP_GRAVITY_READY, ready);
        let g = rand_vec(&mut r);
        put_vec(c, GRAVITY, g);

        // The hit record the fake search copies: the position on, near and away from the
        // search point, the rail normal steep or not, the contact velocity, the kind, the
        // object and material.
        for i in 0..0x20u32 {
            let w = r.next_u32();
            put32(c, HITSRC + 4 * i, w);
        }
        let pos = match r.next_u32() % 4 {
            0 => entry,
            1 => {
                let mut e = entry;
                e[0] = (f32::from_bits(e[0]) + 0.0004).to_bits();
                e
            }
            _ => rand_vec(&mut r),
        };
        put_vec(c, HITSRC + H_POS, pos);
        let mut normal = rand_vec(&mut r);
        normal[2] = pick(&mut r, &[0.99f32, -0.99, 0.3, -0.3, 0.5, 0.92]).to_bits();
        put_vec(c, HITSRC + H_NORMAL, normal);
        let v20 = rand_vec(&mut r);
        put_vec(c, HITSRC + H_VELOCITY, v20);
        let has_object = r.next_u32() % 5 != 0;
        put32(c, HITSRC + H_OBJECT, if has_object { OBJ } else { 0 });
        let has_material = r.next_u32() % 4 != 0;
        put32(c, HITSRC + H_MATERIAL, if has_material { MAT } else { 0 });
        let id = r.next_u32() | 1;
        put32(c, MAT, id);
        let flags = pick(&mut r, &[0u32, 4, 5, 1, 0xc]);
        put32(c, MAT + MAT_FLAGS, flags);
        let has_owner = r.next_u32() % 5 != 0;
        put32(c, OBJ + O_OWNER, if has_owner { OWNER } else { 0 });
        put32(c, OWNER + OWNER_VTABLE, VT);
        for (slot, method) in [
            (VT_MOVING, METH_MOVING),
            (VT_CONTACT, METH_CONTACT),
            (VT_FORCE, METH_FORCE),
        ] {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(VT + slot * 8, delta as u16);
            put32(c, VT + slot * 8 + 4, method);
        }

        // The scripted answers.
        script(c, &mut r, K_SUB, &[0xc, 5, 0, 3, 0xc, 1]);
        script(c, &mut r, K_FOUND, &[1, 1, 1, 1, 0, 1, 1, 1]);
        script(c, &mut r, K_MOVING, &[0, 1, 1, 0]);
        script(c, &mut r, K_PROBE, &[1, 1, 1, 0, 1, 1, 0, 1]);
        let attrs = [0.0f32, 1.0, 0.3, 2.0, -0.2].map(|x| x.to_bits());
        script(c, &mut r, K_ATTR, &attrs);
        let frame = [1.0f32, 0.0, -1.0, 0.5, 0.25].map(|x| x.to_bits());
        script(c, &mut r, K_FRAME, &frame);
        for off in (0..0x90u32).step_by(4) {
            put32(c, REC + off, 0);
        }
        // Odd seeds: the part's `_vb$6cRider` word is a live typed word with wrong bytes behind
        // it, and the skeleton is typed (after every raw write).
        if seed % 2 == 1 {
            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, THIS + ST_RIDER);
            c.array::<ssx3_game_animation::animmodel::SkelPoses>(TABLE)
                .expect("the fixture's skeleton block");
        }
    }

    /// The old body's `OverlapList_FindNearestRail` runs the real port and is not compared (the
    /// typed body calls its value core); the rail search's position lane is compared through
    /// the words the fake records.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            FIND_NEAREST_RAIL => fakes::Map::Drop(0),
            RAIL_SEARCH => {
                let mut m = *r;
                m[4] = POS_MARK;
                fakes::Map::As(m)
            }
            _ => fakes::kernel_map(c, r),
        }
    }

    /// Whether the run uses every seed (the coverage checks need them).
    fn full_run() -> bool {
        matches!(
            std::env::var("SSX3_DIFF_SEEDS").as_deref(),
            Err(_) | Ok("all")
        )
    }

    /// `Update`: the rail not found (only the world matrix) and found; sub state 0xc (roll
    /// cleared) and others; the speed clamp (max below and above the speed); the contact object
    /// with and without an owner, the moving answer 0 and 1, the material with and without (id
    /// -1), flags with and without bit 2, the speed gain below and above the threshold; the
    /// probe taking the rail (gravity set up or not, boost forward / reverse / none, the force
    /// method, steep and shallow rail, the attachment age on both sides of the early time, the
    /// special stances, the attribute lookup, the lean slew arms, the rail frame, both sines) and
    /// rejecting it (the board on the rail or the separation lined up with the normal, the
    /// velocity approaching or not, the normalisations). With every seed the run asserts that
    /// each call kind was reached; the sub branches of the rejected probe are reached by the
    /// random fixtures (they show in the RAM comparison) and not asserted separately.
    #[test]
    fn rider_railslide_state_update_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(
            ssx3_ee::s01::f_0013af28__generated,
            a_rider_railslide_state_update,
            SEEDS,
            &setup,
            map,
            &[],
        );
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for key in [
                (0x0011_fee8u32, 0xc),
                (0x0011_fee8, 5),
                (RAIL_SEARCH, 0),
                (RAIL_SEARCH, 1),
                (METH_MOVING, 0),
                (METH_MOVING, 1),
                (0x0010_86b8, 0),
                (0x0010_86b8, 1),
                (METH_CONTACT, 0),
                (METH_FORCE, 0),
                (0x0014_9208, 0),
                (0x0013_bd80, 0),
                (0x0012_1aa0, 0),
            ] {
                assert!(h.contains(&key), "{key:x?} not reached");
            }
        });
    }

    /// Typed side only: the alignment share is the stock value at 60 Hz and compounds to the 60
    /// Hz result over equal game time off 60 Hz (`1 - (1 - k60)^(60/hz)`; the stock value when
    /// `k60` is above 1).
    #[test]
    fn rider_railslide_state_update_rate() {
        let weight = |hz: u32, stock: f32, ts: f32| {
            let mut c = crate::difftest::fresh();
            tick::set_for_test(&mut c, hz);
            alignment_weight(&mut c, fc(stock), fc(ts)).to_f32()
        };
        let k60 = (1.0f32 * f32::from_bits(tick::STEP_60) * 30.0) as f64;
        let stock = 0.5f32;
        assert_eq!(weight(60, stock, 1.0), stock);
        let expect = |hz: f64| (1.0 - (1.0 - k60).ppowf(60.0 / hz)) as f32;
        assert!((weight(120, stock, 1.0) - expect(120.0)).abs() < 1e-6);
        assert!((weight(240, stock, 1.0) - expect(240.0)).abs() < 1e-6);
        // Above 1 the stock coefficient is kept.
        assert_eq!(weight(120, 0.7, 4.0), 0.7);
    }
}
