//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-2`): `Rider_TryStartRailslide`.
//!
//! The rider's fields go through the typed `Rider` (`read_rider`/`with_rider`); the rail record,
//! the owner objects and the animation controller stay in guest RAM at their layout, through the
//! named offsets below. State only this function uses (the board axes,
//! the angle to the rail, the clamped speed, the previous stance) is Rust values. Callees that are
//! still register-level are `gcall`s by address, with every argument register the old body left
//! set for them (`t0` through `c.g[T0]`, which `gcall` does not touch); the floats they read
//! (`f12`, and the `f0` the landing call answers) are set where the old body set them. The rail
//! record `Rider_FindRail` fills is lent guest memory ([`ssx3_game_base::scratch::lend`], 0x80
//! bytes) for the whole slide start; the vectors and the sine/cosine pair a callee reads or fills
//! are lent for their calls.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] (the board axes from the bone quaternion, in
//! the order the compiler scheduled them) and the VU0 macro code (the four-lane dot product, the
//! scale by a register, vector subtract, `sqrt`) through [`VuF32`], lane by lane. All four lanes
//! of every vector take part, exactly as the old body's `xyzw` operations did.
//!
//! Not reproduced on purpose: cycle charges, event delivery, the old frame's callee-saved
//! register and FPR saves, VU0 register/accumulator/Q leftovers, FCC leftovers, the scratch
//! vectors the old body parked on its stack (`sp+0x80..0xbc`) that no callee reads, and the
//! argument registers it left stale for callees that do not read them. Kernel services: none.

use crate::abi::{arg, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::skel_bone;
use ssx3_game_base::anim::with_anim;
use ssx3_game_base::audio::with_audio;
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `bool Rider_FindRail(Rider*, RailRecord* out)`.
const FIND_RAIL: u32 = 0x0010_8a48;
/// `Rider_BankTrickBoost(Rider*, 0, stance, side, RailRecord*)`, the speed in `f12`.
const BANK_TRICK_BOOST: u32 = 0x0010_e910;
/// `float RiderMetrix_LandTrick(trick, differs, 0, stance, side)`, the boost in `f0`.
const LAND_TRICK: u32 = 0x0011_9d40;
/// `void Rider_AddBoost(Rider*, int)`, the amount in `f12`.
const ADD_BOOST: u32 = 0x0010_e098;
/// `void Rider_RotateAroundAxis(Rider*, Vec4* axis)`, the angle in `f12`.
const ROTATE_AROUND_AXIS: u32 = 0x0011_dfe0;
/// `float Math_Atan(float)` (`f12` in, `f0` out).
const MATH_ATAN: u32 = 0x0031_c228;
/// `void Math_SinCos(float angle, float* sin, float* cos)`, the angle in `f12`.
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `AnimController_PlayAnim(anim, id, 0)`, the blend in `f12`.
const ANIM_PLAY_ANIM: u32 = 0x0031_28e8;
/// `AnimController_RotateRoots(anim)`, the angle in `f12`.
const ANIM_ROTATE_ROOTS: u32 = 0x0031_1b48;
/// `RiderRailslideSub_PlayEnterAnim(state + 0x2b0, from_trick)`.
const PLAY_ENTER_ANIM: u32 = 0x0013_26c8;
/// `RiderRailslideState_ComputeEntryAngle(state + 0xb0, &rail_dir)`.
const COMPUTE_ENTRY_ANGLE: u32 = 0x0013_adc0;

// --- Guest data and struct offsets. ------------------------------------------------------------

#[cfg(test)]
const SKEL_BONES: u32 = 0x2c;
#[cfg(test)]
const BONE_QUAT: u32 = 0x10;

/// The rail record `Rider_FindRail` fills (0x80 bytes): the rail direction (`+0x10`), the ground
/// material (`+0x4c`) and the instance record (`+0x50`).
const RR_DIR: u32 = 0x10;
const RR_MATERIAL: u32 = 0x4c;
const RR_INST: u32 = 0x50;
/// The instance record's owner object (`+0xc`), the owner's method table (`+0xc` again) and its
/// slot `{ i16 delta; i16; fn }` told of the velocity change.
const INST_OWNER: u32 = 0xc;
const OWNER_VTABLE: u32 = 0xc;
const VT_VELOCITY_CHANGE: u32 = 0x158;
/// The audio singleton (`gp + 0x410`); its rail material word is `SsxAudio::rail_type`.
const GP_AUDIO: u32 = 0x410;
/// The animation controller's two quadwords the board turn writes (an axis, a quaternion).
/// The state object's rail-slide sub-object and the entry-angle record inside it.
const STATE_ENTER_ANIM: u32 = 0x2b0;
const STATE_ENTRY: u32 = 0xb0;

/// `.rodata`: the board animation's rotation axis (a quadword) and the up vector (x, y, z).
const RODATA_ANIM_AXIS: u32 = 0x004f_f130;
const RODATA_UP: u32 = 0x004f_f160;

/// `.lit4` words (`gp - off`): the least rail speed, the factor of the vertical velocity, the
/// angle constants of the rail's side (`0x7ecc` and `0x7ec8` for a rail straight along the board
/// axis, `0x7ec4` and `0x7ec0` added to the arc tangent), the angle limits that pick the stance
/// (`0x7ebc`; `0x7eb8`, `0x7eb4`, `0x7eb0`) and the quarter turns of the board (`0x7eac`,
/// `0x7ea8`).
const LIT_MIN_SPEED: u32 = 0x7ed4;
const LIT_VERTICAL: u32 = 0x7ed0;
const LIT_ALONG_NEG: u32 = 0x7ecc;
const LIT_ALONG_POS: u32 = 0x7ec8;
const LIT_ATAN_ADD: u32 = 0x7ec4;
const LIT_ATAN_SUB: u32 = 0x7ec0;
const LIT_SIDE_LIMIT: u32 = 0x7ebc;
const LIT_WIDE: u32 = 0x7eb8;
const LIT_NARROW: u32 = 0x7eb4;
const LIT_TURN_LIMIT: u32 = 0x7eb0;
const LIT_TURN_FROM_3: u32 = 0x7eac;
const LIT_TURN_FROM_4: u32 = 0x7ea8;

/// -1.0 (as the VU scale register's bits).
const MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);
/// The main state `Rider_GetMainState` answers while the rider is on the ground (trick boost).
const STATE_TRICKING: u32 = 1;
/// The main state of a rail slide (grinding) and its sub-states.
const STATE_GRINDING: u32 = 4;
const SUB_ENTER: u32 = 0xd;
const SUB_CENTRED: u32 = 7;
const SUB_SIDE: u32 = 1;
/// The animations of a rail slide entered from the side.
const ANIM_SIDE_LEFT: u32 = 0x1a;
const ANIM_SIDE_RIGHT: u32 = 0x22;

/// The rail record `Rider_FindRail` fills (lent).
const RAIL_RECORD: u32 = 0x80;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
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

/// A VU result as an FPU value (the bits move through `qmfc2`/`mtc1`) and back.
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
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

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar (the scalar's bits come from a GPR).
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

/// `sqrt(dot(a, a))` through the VU's `sqrt`.
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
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

/// The bone's orientation quaternion (x, y, z, w).
struct Quat {
    x: FpuF32,
    y: FpuF32,
    z: FpuF32,
    w: FpuF32,
}

/// Bone `index`'s quaternion from the skeleton object's bone array; a pointer in no live block
/// or a bone past the block halts.
fn bone_quat(c: &mut Cpu, skeleton: u32, index: u32) -> Quat {
    match skel_bone(c, skeleton, index) {
        Some(r) => Quat {
            x: FpuF32(r[4]),
            y: FpuF32(r[5]),
            z: FpuF32(r[6]),
            w: FpuF32(r[7]),
        },
        None => {
            (c.hooks.fatal)(
                c,
                0x0010_6848,
                "Rider_TryStartRailslide: skeleton array missing or bone past its block",
            );
            Quat {
                x: FpuF32::ZERO,
                y: FpuF32::ZERO,
                z: FpuF32::ZERO,
                w: FpuF32::ZERO,
            }
        }
    }
}

/// The board's x axis `(1 - 2 (yy + zz), 2 (xy + wz), 2 (xz - wy), 0)`, in the order the compiler
/// scheduled it.
fn board_axis_x(q: &Quat) -> V4 {
    let yy = q.y * q.y;
    let zz = q.z * q.z;
    let xz = q.x * q.z;
    let wy = q.w * q.y;
    let wz = q.w * q.z;
    let yy_zz = yy + zz;
    let xy = q.x * q.y;
    let xz_wy = xz - wy;
    let two_yy_zz = yy_zz + yy_zz;
    let xy_wz = xy + wz;
    let z = xz_wy + xz_wy;
    let x = FpuF32::ONE - two_yy_zz;
    let y = xy_wz + xy_wz;
    [vu(x), vu(y), vu(z), VuF32::ZERO]
}

/// The board's z axis `(2 (zx + wy), 2 (zy - wx), 1 - 2 (xx + yy), 0)`.
fn board_axis_z(q: &Quat) -> V4 {
    let xx = q.x * q.x;
    let yy = q.y * q.y;
    let zy = q.z * q.y;
    let wx = q.w * q.x;
    let xx_yy = xx + yy;
    let zx = q.z * q.x;
    let wy = q.w * q.y;
    let zy_wx = zy - wx;
    let two_xx_yy = xx_yy + xx_yy;
    let zx_wy = zx + wy;
    let y = zy_wx + zy_wx;
    let z = FpuF32::ONE - two_xx_yy;
    let x = zx_wy + zx_wy;
    [vu(x), vu(y), vu(z), VuF32::ZERO]
}

/// The z lane of the board's y axis, `2 (yz + wx)` (its sign says the board faces down).
fn board_axis_y_z(q: &Quat) -> FpuF32 {
    let yz = q.y * q.z;
    let wx = q.w * q.x;
    let s = yz + wx;
    s + s
}

// --- Rider_TryStartRailslide. -------------------------------------------------------------------

/// `bool Rider_TryStartRailslide(Rider* r)` (0x106848): when `Rider_FindRail` finds a rail, puts
/// the rider on it: the velocity along the rail (speed clamped, vertical part damped), the owner
/// told, the board's angle to the rail picks the stance (`r+0x328`: 1-4, from the trick state and
/// the angle), tricks landed or the bank boost, main state 4 (grinding), the sub-state and
/// animation for the rail kind, the board turned for a sideways stance, and the look direction
/// set. Returns whether the rider got on.
pub fn rider_try_start_railslide(c: &mut Cpu, r: u32) -> R<u32> {
    lend(c, RAIL_RECORD, |c, buf| railslide(c, r, buf))
}

/// The slide start with the lent rail record at `buf`.
fn railslide(c: &mut Cpu, r: u32, buf: u32) -> R<u32> {
    if gcall(c, FIND_RAIL, [r, buf])? == 0 {
        return Ok(0);
    }
    let speed = rail_velocity(c, r, buf)?;
    let previous = rail_stance(c, r, buf)?;
    rail_enter(c, r, buf, speed, previous)?;
    Ok(1)
}

/// The rail direction (`buf+0x10`) along the velocity; the velocity along it with the speed
/// clamped (the result), the vertical part damped; the owner of the rail told with the velocity
/// change.
fn rail_velocity(c: &mut Cpu, r: u32, buf: u32) -> R<FpuF32> {
    let dir_at = buf + RR_DIR;
    let mut dir = rdq(c, dir_at);
    let vel = lanes(read_rider(c, r, |x| x.velocity));

    // The direction faces the velocity; `along` is the speed along it, at least the minimum.
    let mut along = fp(vdot(vel, dir));
    if along.lt(FpuF32::ZERO) {
        along = -along;
        dir = vscale(dir, vu(MINUS_ONE));
        wrq(c, dir_at, dir);
    }
    let least = lit(c, LIT_MIN_SPEED);
    let along = if along.le(least) { least } else { along };
    c.f[12] = along.0;
    let length = fp(vlength(vel));
    let speed = if length.le(along) { length } else { along };

    // The velocity becomes the rail direction times the clamped speed, its vertical part damped.
    let mut now = vscale(dir, vu(speed));
    let damp = lit(c, LIT_VERTICAL);
    now[2] = vu(fp(now[2]) * damp);
    with_rider(c, r, |x| x.velocity = floats(now));
    let change = vsub(now, vel);

    // The rail's owner is told the opposite change (`owner->slot(rail, -change)`).
    let inst = rd32(c, buf + RR_INST);
    if inst != 0 {
        let owner = rd32(c, inst.wrapping_add(INST_OWNER));
        if owner != 0 {
            let vt = rd32(c, owner.wrapping_add(OWNER_VTABLE));
            let delta = rd16s(c, vt.wrapping_add(VT_VELOCITY_CHANGE));
            let func = rd32(c, vt.wrapping_add(VT_VELOCITY_CHANGE + 4));
            lend(c, 0x10, |c, neg| {
                wrq(c, neg, vscale(change, vu(MINUS_ONE)));
                c.g[T0][0] = sx(owner);
                gcall(c, func, [owner.wrapping_add(delta), buf, neg, vt])
            })?;
        }
    }
    Ok(speed)
}

/// The board's angle to the rail and the stance (`r+0x328`); answers the previous stance.
fn rail_stance(c: &mut Cpu, r: u32, buf: u32) -> R<u32> {
    let (skeleton, index) = read_rider(c, r, |x| (x.anim_model, x.bone_board_root as u32));

    // The board's x and z axes against the rail direction.
    let q = bone_quat(c, skeleton, index);
    let ax = board_axis_x(&q);
    let q = bone_quat(c, skeleton, index);
    let az = board_axis_z(&q);
    let dir = rdq(c, buf + RR_DIR);
    let along_x = fp(vdot(ax, dir));
    let along_z = fp(vdot(az, dir));

    // The angle: the arc tangent of z over x, quadrant corrected; a rail straight along an axis
    // gets a constant.
    let angle = if !along_x.eq_s(FpuF32::ZERO) {
        c.f[12] = along_z.div(along_x).0;
        gcall(c, MATH_ATAN, [0u32; 0])?;
        let mut a = FpuF32(c.f[0]);
        if along_x.lt(FpuF32::ZERO) {
            if FpuF32::ZERO.lt(along_z) {
                a = a + lit(c, LIT_ATAN_ADD);
            } else {
                a = a - lit(c, LIT_ATAN_SUB);
            }
        }
        a
    } else if along_z.eq_s(FpuF32::ZERO) {
        along_z
    } else if FpuF32::ZERO.le(along_z) {
        lit(c, LIT_ALONG_POS)
    } else {
        lit(c, LIT_ALONG_NEG)
    };
    let previous = read_rider(c, r, |x| x.railslide_mode as u32);

    // The stance, from the sub-state, the kind, the side and the angle.
    let stance = if crate::rider_accessors::call_get_sub_state(c, r)? == 1 {
        if read_rider(c, r, |x| x.is_riding_fakie) == 0 {
            1
        } else {
            2
        }
    } else if read_rider(c, r, |x| x.press_mode) != 0 {
        if lit(c, LIT_SIDE_LIMIT).lt(angle.abs()) {
            2
        } else {
            1
        }
    } else if crate::rider_accessors::call_get_sub_state(c, r)? == 0xc {
        3
    } else {
        let q = bone_quat(c, skeleton, index);
        let facing_down = board_axis_y_z(&q).lt(FpuF32::ZERO);
        let magnitude = angle.abs();
        if facing_down {
            if along_z.lt(FpuF32::ZERO) { 4 } else { 3 }
        } else if lit(c, LIT_WIDE).lt(magnitude) {
            2
        } else if magnitude.lt(lit(c, LIT_NARROW)) {
            1
        } else if angle.lt(lit(c, LIT_TURN_LIMIT)) {
            4
        } else {
            3
        }
    };
    with_rider(c, r, |x| x.railslide_mode = stance as i32);
    Ok(previous)
}

/// Tricks or the bank boost, main state 4, sub-state, animation, the board turned for a sideways
/// stance, the look direction.
fn rail_enter(c: &mut Cpu, r: u32, buf: u32, speed: FpuF32, previous: u32) -> R<()> {
    // The ground material from the rail contact; land a trick, or the bank boost.
    let material = rd32(c, buf + RR_MATERIAL);
    with_rider(c, r, |x| x.surface_type = material as i32);
    if crate::rider_accessors::call_get_main_state(c, r)? == STATE_TRICKING {
        let (stance, side) = read_rider(c, r, |x| (x.railslide_mode as u32, x.press_mode as u32));
        c.f[12] = speed.0;
        c.g[T0][0] = sx(buf);
        gcall(c, BANK_TRICK_BOOST, [r, 0, stance, side])?;
    } else {
        let (kind, trick, dir_flag, stance, side) = read_rider(c, r, |x| {
            (
                x.is_riding_fakie as u32,
                x.metrix,
                x.is_goofy_stance as u32,
                x.railslide_mode as u32,
                x.press_mode as u32,
            )
        });
        c.g[T0][0] = sx(side);
        gcall(
            c,
            LAND_TRICK,
            [trick, (kind ^ dir_flag != 0) as u32, 0, stance],
        )?;
        c.f[12] = c.f[0];
        gcall(c, ADD_BOOST, [r, 1])?;
    }
    // audio->rail_material = material; Rider_SetMainState(r, 4)
    let gp = c.g[GP][0] as u32;
    let audio = rd32(c, gp.wrapping_add(GP_AUDIO));
    let material = rd32(c, buf + RR_MATERIAL);
    with_audio(c, audio, |a| a.rail_type = material as i32);
    crate::rider_main_state::call_rider_set_main_state(c, r, STATE_GRINDING)?;

    // From a sub-state a fresh slide starts in (0, 4, 5, 0xb) the stance is aligned and the entry
    // animation played; from any other the board is only turned for the stance change.
    let enter = if crate::rider_accessors::call_get_sub_state(c, r)? == 0 {
        true
    } else if crate::rider_accessors::call_get_sub_state(c, r)? == 4 {
        true
    } else if crate::rider_accessors::call_get_sub_state(c, r)? == 5 {
        true
    } else {
        crate::rider_accessors::call_get_sub_state(c, r)? == 0xb
    };
    if enter {
        let from_trick = if crate::rider_accessors::call_get_sub_state(c, r)? == 5 {
            1
        } else if crate::rider_accessors::call_get_sub_state(c, r)? == 4 {
            1
        } else {
            0
        };
        crate::rider_main_state::call_rider_set_sub_state(c, r, SUB_ENTER)?;
        crate::rider_29::call_rider_align_stance_to_rail(c, r)?;
        let side = read_rider(c, r, |x| x.press_mode as u32);
        if side == 0 {
            let state = read_rider(c, r, |x| x.rider_handler);
            gcall(
                c,
                PLAY_ENTER_ANIM,
                [state.wrapping_add(STATE_ENTER_ANIM), from_trick],
            )?;
            crate::rider_main_state::call_rider_set_sub_state(c, r, SUB_CENTRED)?;
        } else {
            let anim = read_rider(c, r, |x| x.rider_anim);
            let id = if side == 1 {
                ANIM_SIDE_LEFT
            } else {
                ANIM_SIDE_RIGHT
            };
            c.f[12] = MINUS_ONE.0;
            gcall(c, ANIM_PLAY_ANIM, [anim, id, 0])?;
            crate::rider_main_state::call_rider_set_sub_state(c, r, SUB_SIDE)?;
        }
    } else {
        let stance = read_rider(c, r, |x| x.railslide_mode as u32);
        turn_board(c, r, previous, stance)?;
    }

    // RiderRailslideState_ComputeEntryAngle(r->state + 0xb0, &rail_dir)
    let state = read_rider(c, r, |x| x.rider_handler);
    gcall(
        c,
        COMPUTE_ENTRY_ANGLE,
        [state.wrapping_add(STATE_ENTRY), buf + RR_DIR],
    )?;
    Ok(())
}

/// A stance change from 3 or 4 turns the board by a quarter turn and its animation; every change
/// ends with the stance aligned to the rail. No change does nothing.
fn turn_board(c: &mut Cpu, r: u32, previous: u32, stance: u32) -> R<()> {
    if previous == stance {
        return Ok(());
    }
    if previous == 3 {
        let angle = lit(c, LIT_TURN_FROM_3);
        turn(c, r, angle)?;
    } else if previous == 4 {
        let angle = lit(c, LIT_TURN_FROM_4);
        turn(c, r, angle)?;
    }
    crate::rider_29::call_rider_align_stance_to_rail(c, r)?;
    Ok(())
}

/// Turn the rider and the animation roots by `angle`, and write the animation's rotation
/// quaternion (the up axis times the sine, the cosine); the axis and the sine/cosine pair are
/// lent for their calls.
fn turn(c: &mut Cpu, r: u32, angle: FpuF32) -> R<()> {
    let axis = lanes(read_rider(c, r, |x| x.matrix[2]));
    c.f[12] = angle.0;
    lend(c, 0x10, |c, at| {
        wrq(c, at, axis);
        gcall(c, ROTATE_AROUND_AXIS, [r, at])
    })?;
    let anim = read_rider(c, r, |x| x.rider_anim);
    c.f[12] = angle.0;
    gcall(c, ANIM_ROTATE_ROOTS, [anim])?;
    // The old body negates a zero here: the sine and cosine are asked for -0.0.
    c.f[12] = (-FpuF32::ZERO).0;
    let anim = read_rider(c, r, |x| x.rider_anim);
    let anim_axis = rdq(c, RODATA_ANIM_AXIS);
    with_anim(c, anim, |a| a.orientation_offset[0] = floats(anim_axis));
    let (sin, cos) = lend(c, 0x10, |c, at| {
        gcall(c, MATH_SIN_COS, [at, at + 4])?;
        Ok((rdf(c, at), rdf(c, at + 4)))
    })?;
    let up_x = rdf(c, RODATA_UP);
    let up_y = rdf(c, RODATA_UP + 4);
    let up_z = rdf(c, RODATA_UP + 8);
    let z = sin * up_z;
    let x = sin * up_x;
    let y = sin * up_y;
    with_anim(c, anim, |a| {
        a.orientation_offset[1] = floats([vu(x), vu(y), vu(z), vu(cos)])
    });
    Ok(())
}

fn a_rider_try_start_railslide(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_try_start_railslide(c, arg(c, 0));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_TryStartRailslide called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_try_start_railslide(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00106848;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_try_start_railslide)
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
        let r = rider_try_start_railslide(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0010_6848,
    a_rider_try_start_railslide,
    "Rider_TryStartRailslide",
)];

#[cfg(test)]
mod tests {
    use super::*;

    /// The rider's velocity (`mVelocity`, a Vec4).
    const R_VELOCITY: u32 = 0x1e0;
    /// The rider's rotation axis quadword the board turn starts from.
    const R_TURN_AXIS: u32 = 0x1c0;
    /// Rail kind, direction flag, stance and side of the rail slide (`r + 0x320..0x330`).
    const R_RAIL_KIND: u32 = 0x320;
    const R_RAIL_DIR_FLAG: u32 = 0x324;
    const R_RAIL_STANCE: u32 = 0x328;
    const R_RAIL_SIDE: u32 = 0x330;
    /// The ground material the rider stands on.
    const R_GROUND_MATERIAL: u32 = 0x438;
    /// The rider's state object (`+0x77c`), animation controller (`+0x784`), skeleton object
    /// (`+0x780`) and the trick record the landing call reads (`+0x790`).
    const R_STATE: u32 = 0x77c;
    const R_ANIM: u32 = 0x784;
    const R_SKELETON: u32 = 0x780;
    const R_TRICK: u32 = 0x790;
    /// The index of the board bone; the skeleton's bone array is at `+0x2c`, 32 bytes a bone, the
    /// orientation quaternion at `+0x10`.
    const R_BONE_INDEX: u32 = 0x8a0;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6490;
    const MAGIC: u32 = 0x5e07_0049;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    /// The rider, its skeleton and bones, the state object, the animation controller, the record
    /// the fake rail search hands out, its instance record, the owner, the owner's method table
    /// and the audio singleton.
    const THIS: u32 = DATA + 0x11000;
    const SKEL: u32 = DATA + 0x12000;
    const BONES: u32 = DATA + 0x12100;
    const STATE: u32 = DATA + 0x12400;
    const ANIM: u32 = DATA + 0x12600;
    const RAILSRC: u32 = DATA + 0x13000;
    const INST: u32 = DATA + 0x13100;
    const OWNER: u32 = DATA + 0x13200;
    const VT: u32 = DATA + 0x13300;
    const AUDIO: u32 = DATA + 0x14000;
    /// The answers and counters of the fakes.
    const FX: u32 = DATA + 0x20000;
    const FX_FOUND: u32 = FX;
    const FX_MAIN: u32 = FX + 4;
    const FX_SUB_COUNT: u32 = FX + 8;
    const FX_SUB: u32 = FX + 0x10;
    /// The record the fakes write what they were handed to (and its next-free pointer).
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x37fe0;
    /// The function the owner's method table points at (a real function with a gated fake).
    const SLOT_FN: u32 = 0x0011_d640;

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

    /// A float that depends only on `x` (finite, sign kept).
    fn float_of(x: u32) -> u32 {
        (x & 0x8000_0000) | 0x3f00_0000 | ((x >> 9) & 0x007f_ffff)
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
        // Rider_FindRail: fills the rail record from the fixture's.
        fake_find_rail s00 OVERRIDE_00108A48 f_00108a48__generated |c| {
            let (r, out) = (reg32(c, A0), reg32(c, A1));
            copy_mem(c, RAILSRC, out, 0x80);
            let f12 = c.f[12];
            rec_words(c, &[1, r, f12]);
            c.bus.read32(FX_FOUND)
        }
        // The owner's velocity-change method: records what it was handed and the rail record.
        fake_owner s00 OVERRIDE_0011D640 f_0011d640__generated |c| {
            let (a0, a1, a2, a3, t0) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3), reg32(c, T0));
            let f12 = c.f[12];
            rec_words(c, &[2, a0, a3, t0, f12]);
            rec_mem(c, a1, 0x80);
            rec_mem(c, a2, 0x10);
            0
        }
        // Rider_GetSubState: the fixture's answers in order (the last one repeats).
        fake_sub_state s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let n = c.bus.read32(FX_SUB_COUNT);
            c.bus.write32(FX_SUB_COUNT, n + 1);
            let (r, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[3, r, f12]);
            c.bus.read32(FX_SUB + 4 * n.min(11))
        }
        fake_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let (r, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[4, r, f12]);
            c.bus.read32(FX_MAIN)
        }
        fake_set_main_state s00 OVERRIDE_0011FE78 f_0011fe78__generated |c| {
            let (r, s, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[5, r, s, f12]);
            0
        }
        fake_set_sub_state s00 OVERRIDE_0011FEC8 f_0011fec8__generated |c| {
            let (r, s, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[6, r, s, f12]);
            0
        }
        // Rider_BankTrickBoost: records the arguments, f12 and the rail record at t0.
        fake_bank s00 OVERRIDE_0010E910 f_0010e910__generated |c| {
            let (a0, a1, a2, a3, t0) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3), reg32(c, T0));
            let f12 = c.f[12];
            rec_words(c, &[7, a0, a1, a2, a3, f12]);
            rec_mem(c, t0, 0x80);
            0
        }
        // RiderMetrix_LandTrick: answers a float in f0 that depends on its arguments.
        fake_land_trick s00 OVERRIDE_00119D40 f_00119d40__generated |c| {
            let (a0, a1, a2, a3, t0) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3), reg32(c, T0));
            let f12 = c.f[12];
            rec_words(c, &[8, a0, a1, a2, a3, t0, f12]);
            c.f[0] = float_of(a0 ^ a1.rotate_left(7) ^ a3.rotate_left(13) ^ t0.rotate_left(21));
            0
        }
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[9, a0, a1, f12]);
            0
        }
        fake_align s00 OVERRIDE_00115358 f_00115358__generated |c| {
            let (r, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[10, r, f12]);
            0
        }
        fake_rotate s00 OVERRIDE_0011DFE0 f_0011dfe0__generated |c| {
            let (r, axis, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[11, r, f12]);
            rec_mem(c, axis, 0x10);
            0
        }
        fake_entry_angle s01 OVERRIDE_0013ADC0 f_0013adc0__generated |c| {
            let (s, dir, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[12, s, f12]);
            rec_mem(c, dir, 0x10);
            0
        }
        fake_play_enter s01 OVERRIDE_001326C8 f_001326c8__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[13, a0, a1, f12]);
            0
        }
        // Math_Atan: a float from the argument in f0.
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let f12 = c.f[12];
            rec_words(c, &[14, f12]);
            c.f[0] = float_of(f12);
            0
        }
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[15, a0, a1, a2, f12]);
            0
        }
        fake_roots s10 OVERRIDE_00311B48 f_00311b48__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[16, a0, f12]);
            0
        }
        // Math_SinCos: a sine and a cosine that depend on the angle, written through a0 and a1.
        fake_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (sin_at, cos_at, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[17, f12]);
            c.bus.write32(sin_at, 0x3e00_0000 | (f12 & 0xffff));
            c.bus.write32(cos_at, 0x3f40_0000 | ((f12 >> 3) & 0xffff));
            0
        }
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RES, v);
    }

    fn new_body(c: &mut Cpu) {
        a_rider_try_start_railslide(c);
        store_v0(c);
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

    /// `Rider_TryStartRailslide`. By seed: no rail found (1 in 10); the velocity against the rail
    /// direction (the direction is flipped) or along it, and the clamp above the speed along the
    /// rail or below; no instance, an instance without owner, or an owner (told the opposite
    /// change); the board bone identity (1 in 5: the angle's `x` or `z` part is zero for some
    /// seeds, which reaches the constant angles) or random (the arc tangent with a negative or
    /// positive `x`, a negative or positive `z`); every `Rider_GetSubState` answer from
    /// {0, 1, 4, 5, 7, 0xb, 0xc} (the stance by kind, by side, by the second sub-state 0xc, by
    /// the board facing down or not and the angle limits; the enter path from sub-state 0, 4, 5
    /// or 0xb, with the sub-state 5 or 4 flag; the turn path); the main state 1 (bank boost) or
    /// not (the landed trick, `f0` of it as the boost); the previous stance 0..5 (the turn from
    /// 3, from 4, none, or the same stance); the side 0, 1 or 2; the limits of the stance random
    /// floats. Every `w` lane is zero, one, small or an edge float. Not reachable: a callee
    /// unwinding.
    #[test]
    fn rider_try_start_railslide_boundary() {
        fakes::boundary_mapped(
            new_body,
            1200,
            &|c, seed| {
                c.pc = 0x0010_6848;
                let mut r = fakes::machine(c, seed, 0x5e07_0049_0000 ^ 0x106848, 0);
                elf_image(c);
                arm(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                let identity = seed % 5 == 0;
                // The rider.
                put32(c, THIS + R_SKELETON, SKEL);
                put32(c, SKEL + SKEL_BONES, BONES);
                c.note_block(BONES, 32 * 4);
                let idx = seed % 4;
                put32(c, THIS + R_BONE_INDEX, idx);
                put32(c, THIS + R_STATE, STATE);
                put32(c, THIS + R_ANIM, ANIM);
                put32(c, THIS + R_TRICK, 0x1234_0000 | seed);
                put32(c, THIS + R_RAIL_KIND, [0, 1, 5][(seed / 3 % 3) as usize]);
                put32(c, THIS + R_RAIL_DIR_FLAG, r.next_u32() % 2);
                put32(c, THIS + R_RAIL_STANCE, r.next_u32() % 6);
                put32(c, THIS + R_RAIL_SIDE, [0, 1, 2][(seed / 7 % 3) as usize]);
                put32(c, THIS + R_GROUND_MATERIAL, r.next_u32());
                let vel = if seed % 11 == 0 {
                    [0, 0, 0, 0]
                } else if seed % 17 == 0 {
                    [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()]
                } else {
                    quad(&mut r, 10.0)
                };
                putq(c, THIS + R_VELOCITY, vel);
                let turn_axis = quad(&mut r, 1.0);
                putq(c, THIS + R_TURN_AXIS, turn_axis);
                // The bones: the board bone's orientation (identity for some seeds).
                for b in 0..4u32 {
                    let at = BONES + 32 * b;
                    let p = quad(&mut r, 5.0);
                    putq(c, at, p);
                    let q = if identity && b == idx {
                        [0, 0, 0, 0x3f80_0000]
                    } else {
                        quad(&mut r, 1.0)
                    };
                    putq(c, at + BONE_QUAT, q);
                }
                // The rail record: direction, material, instance.
                for i in 0..0x20 {
                    let w = r.next_u32();
                    put32(c, RAILSRC + 4 * i, w);
                }
                let mut dir = quad(&mut r, 1.0);
                if identity {
                    if seed % 3 == 0 {
                        dir[0] = 0;
                    }
                    if seed % 7 == 0 {
                        dir[2] = 0;
                    }
                    if seed % 15 == 0 {
                        dir[0] = 0;
                        dir[2] = 0;
                    }
                }
                putq(c, RAILSRC + RR_DIR, dir);
                put32(c, RAILSRC + RR_MATERIAL, r.next_u32());
                let inst_mode = seed / 4 % 4;
                put32(c, RAILSRC + RR_INST, if inst_mode == 0 { 0 } else { INST });
                put32(c, INST + INST_OWNER, if inst_mode == 1 { 0 } else { OWNER });
                put32(c, OWNER + OWNER_VTABLE, VT);
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(VT + VT_VELOCITY_CHANGE, delta as u16);
                put32(c, VT + VT_VELOCITY_CHANGE + 4, SLOT_FN);
                // The audio singleton.
                put32(c, GAME_GP + GP_AUDIO, AUDIO);
                // The limits and factors the function reads.
                for off in [
                    LIT_MIN_SPEED,
                    LIT_VERTICAL,
                    LIT_ALONG_NEG,
                    LIT_ALONG_POS,
                    LIT_ATAN_ADD,
                    LIT_ATAN_SUB,
                    LIT_SIDE_LIMIT,
                    LIT_WIDE,
                    LIT_NARROW,
                    LIT_TURN_LIMIT,
                    LIT_TURN_FROM_3,
                    LIT_TURN_FROM_4,
                ] {
                    let v = rf(&mut r, 2.0);
                    put32(c, GAME_GP.wrapping_sub(off), v);
                }
                // The fakes' answers.
                put32(c, FX_FOUND, if seed % 10 == 3 { 0 } else { 1 + seed });
                put32(c, FX_MAIN, if seed % 3 == 0 { 1 } else { seed % 5 });
                for i in 0..12 {
                    let table = [0u32, 1, 4, 5, 7, 0xb, 0xc, 1, 2];
                    let a = table[(r.next_u32() % table.len() as u32) as usize];
                    put32(c, FX_SUB + 4 * i, a);
                }
                c.g[A0][0] = sx(THIS);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
