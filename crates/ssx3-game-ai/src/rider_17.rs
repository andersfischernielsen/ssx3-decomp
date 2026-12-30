//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-17`): `Rider_TryStartHandplant`,
//! `Rider_ResolveRiderCollision` and `Rider_PlayBumpAnim`.
//!
//! The rider's named fields go through the typed `Rider`; its input/state objects and the records
//! the register-level code still reads stay in guest RAM at their layout, through the named
//! offsets below. Every temporary of the old bodies
//! (the board axes, the dot products, the speed factor, the clamped impulse, the dead-end
//! scratch quadwords they parked on their frames) is a Rust value. The buffers register-level
//! callees fill or read are lent guest memory ([`ssx3_game_base::scratch::lend`]): the rail record
//! and probe point of `Rider_TryStartHandplant` (record at `+0`, 0x80 bytes, probe at `+0x80`),
//! lent from the probe on, and the hit record of `Rider_ResolveRiderCollision` (0x40 bytes),
//! lent for the bump or wipeout call. `Rider_PlayBumpAnim`'s old frame held nothing a callee
//! reads: it is gone.
//!
//! Floats: the FPU code (the clamps, every compare, the spin step) goes through [`FpuF32`] and
//! the VU0 macro code (the four-lane dot product, vector add/sub, the scale by a register, the
//! `sqrt`, `rsqrt` and `div` into Q) through [`VuF32`], lane by lane in the old instruction
//! order; all four lanes (`w` included) take part, as the `xyzw` operations did. `.lit4`
//! constants are read through `gp` as the old bodies do.
//!
//! `f12` is what the old bodies leave in it: the argument of `Rider_ResolveRiderCollision`
//! (replaced by the launch speed before the air predictor call), 300.0 and then 0.5 and the
//! handplant speed factor in `Rider_TryStartHandplant`, -1.0 after each animation start in
//! `Rider_PlayBumpAnim`.
//!
//! Not reproduced on purpose: cycle charges, the old frames' callee-saved register and FPR saves
//! and return address slot, VU0 register/accumulator/Q leftovers, FCC and FPR leftovers, the
//! scratch quadwords on the old frames that no callee reads, and the argument registers the old
//! bodies leave stale for callees that do not read them. Kernel services: none.

use crate::abi::{arg, farg};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{
    BOARD_PRESS_CONTROL, CHEAT_FX, HANDPLANT_CONTROL, HANDPLANT_MOTION, WIPEOUT_MOTION,
    read_handplant_motion, read_wipeout_motion,
};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `void RiderBase_RecordCheatCodeInput(RiderBase*, int code)`.
const RECORD_CHEAT_CODE_INPUT: u32 = 0x002f_6ac8;
/// `bool OverlapList_FindNearestRail(OverlapList*, vec4* probe, RailHit* out, int mask)`, the
/// search radius in `f12`.
const FIND_NEAREST_RAIL: u32 = 0x0033_4680;
/// `void RiderHandplantState_Setup(HandplantState*, RailHit*)`, the speed factor in `f12`.
const HANDPLANT_STATE_SETUP: u32 = 0x0013_8ba0;
/// `void RiderHandplantSub_Init(HandplantSub*, RailHit*, int flag)`, the speed factor in `f12`.
const HANDPLANT_SUB_INIT: u32 = 0x0013_29b0;
/// `bool Rider_IsOnGround(Rider*)`.
const IS_ON_GROUND: u32 = 0x0012_31a8;
/// `void AirPredictor_Prime(AirPredictor*, vec4* pos, vec4* dir)`, the launch speed in `f12`.
const AIR_PREDICTOR_PRIME: u32 = 0x0011_35b8;
/// `void Rider_StartWipeout(Rider*, int anim, int flag, int 0, HitInfo* /*t0*/)`.
const START_WIPEOUT: u32 = 0x0010_eb30;
/// `void Rider_ReportRiderHit0..3(Rider*, Rider* other)`.
const REPORT_RIDER_HIT0: u32 = 0x0010_e228;
const REPORT_RIDER_HIT1: u32 = 0x0010_e2e8;
const REPORT_RIDER_HIT2: u32 = 0x0010_e3a8;
const REPORT_RIDER_HIT3: u32 = 0x0010_e468;
/// `unsigned Rand_NextGame()` (AIrand).
const RAND_NEXT_GAME: u32 = 0x0031_7810;
/// `void AnimController_PlayAnim(AnimController*, int anim, int flags, float blend /*f12*/)`.
const PLAY_ANIM: u32 = 0x0031_28e8;
/// `SSXAudioSystem* SSXAudioSystem_GetInstance()`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `void SSXAudioSystem_RiderSay2077(SSXAudioSystem*, Rider*, int played)` (the bump speech).
const SPEECH_RIDER_BUMP: u32 = 0x002a_0e70;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The rider's actor subobject (its vtable pointer first, `+0x6c0`: left in guest RAM) handed to
/// the vtable calls; the collision records of the rider (`relations`, 0x24 bytes each from the
/// object's start, the distance at `+8`; `RECORDS` of them).
const R_ACTOR: u32 = 0x6c0;
const RECORDS: u32 = 6;
const RECORD_SIZE: u32 = 0x24;
const RECORD_DIST: u32 = 8;
/// The actor's vtable slots: `getDirection` (slot 2) and `getPosition` (slot 5).
const ACTOR_GET_DIRECTION: u32 = 2;
const ACTOR_GET_POSITION: u32 = 5;
/// Debug flags word (bit 5: every rider hit wipes out).
const DEBUG_FLAGS: u32 = 0x0053_08d0;

/// The hit info record: the contact point, the velocity direction, the normal and the impulse.
const HIT_POINT: u32 = 0x00;
const HIT_DIR: u32 = 0x10;
const HIT_NORMAL: u32 = 0x20;
const HIT_SPEED: u32 = 0x30;
/// The hit record's size; the handplant's lent block: the rail record (position, then
/// direction) at `+0` and the probe after it.
const HIT_RECORD: u32 = 0x40;
const RAIL_BLOCK: u32 = 0x90;
const RAIL_OUT: u32 = 0x00;
const RAIL_DIR: u32 = 0x10;
const RAIL_DIR_Z: u32 = 0x18;
const RAIL_PROBE: u32 = 0x80;

/// `.lit4` words (`gp`-relative, subtracted) of `Rider_TryStartHandplant`: the lowest height
/// (-555.56), the speed above which the velocity gives the probe direction (27.78), the steepest
/// rail (0.9), the speed floor (277.78) and the speed factor's numerator (1388.89).
const LIT_MIN_HEIGHT: u32 = 0x7e94;
const LIT_MOVING: u32 = 0x7e90;
const LIT_RAIL_Z: u32 = 0x7e8c;
const LIT_SPEED_FLOOR: u32 = 0x7e88;
const LIT_FACTOR_NUMERATOR: u32 = 0x7e84;
/// The rail search radius (300.0), the factor's limits (0.5, 1.5) and -1.0.
const RADIUS: FpuF32 = FpuF32(0x4396_0000);
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const ONE_AND_HALF: FpuF32 = FpuF32(0x3fc0_0000);
const MINUS_ONE: u32 = 0xbf80_0000;
/// The handplant sub states and the main state it enters, the main state it starts in.
const SUB_STATE_HANDPLANT_START: u32 = 0xd;
const SUB_STATE_HANDPLANT: u32 = 0xb;
const MAIN_STATE_HANDPLANT: u32 = 5;
const MAIN_STATE_AIR: u32 = 1;
/// The layer whose animation entry tells a handplant is already playing, and its range
/// (`entry - 0x12 < 3`).
const HANDPLANT_ANIM_LAYER: u32 = 2;
const HANDPLANT_ANIM_FIRST: u32 = 0x12;
const HANDPLANT_ANIM_COUNT: u32 = 3;
/// The rail search mask.
const RAIL_MASK: u32 = 2;

/// `.lit4` words of `Rider_ResolveRiderCollision`: the impulse clamp (555.56), the bump minimum
/// (40.0), the forced hit strength and the wipeout threshold (both 599.97); and the word at
/// `gp + 0x1b94`: the speed past which a front hit picks from all six falls.
const LIT_CLAMP: u32 = 0x7e6c;
const LIT_BUMP_MIN: u32 = 0x7e68;
const LIT_FORCED: u32 = 0x7e64;
const LIT_WIPEOUT_MIN: u32 = 0x7e60;
const GP_FAST_FALL: u32 = 0x1b94;
/// The sub state that ends the collision early (10), the sub state (9) and main state (2) that
/// stop it after the impulse.
const SUB_STATE_IGNORE: u32 = 10;
const SUB_STATE_NO_HIT: u32 = 9;
const MAIN_STATE_NO_HIT: u32 = 2;
/// The air state (`handler + 0x30`) that primes the predictor in main state 2.
const AIR_STATE_PRIME: u32 = 1;
/// Debug flag bit 5.
const DEBUG_ALL_WIPEOUTS_SHIFT: u32 = 5;
/// The wipeout animations: forward falls (picked by `rand % 3`, or `% 6` when fast), back falls
/// (`rand & 1`), the sideways one and the two by the sign of the forward axis part.
const FALL_FORWARD: [u32; 6] = [0x14e, 0x14f, 0x151, 0x14d, 0x150, 0x150];
const FALL_BACK: [u32; 2] = [0x14a, 0x14b];
const FALL_SIDE: u32 = 0x14b;
const FALL_FRONT: [u32; 2] = [0x148, 0x149];

/// `.lit4` words of `Rider_PlayBumpAnim`: the front/back limit (+-0.7071), the speed below which
/// a side bump is hard (1111.11), the velocity above which it is (1388.89), 2 pi and the three
/// spin steps (-pi, pi, pi).
const LIT_FRONT: u32 = 0x7e5c;
const LIT_BACK: u32 = 0x7e58;
const LIT_HARD_SPEED: u32 = 0x7e54;
const LIT_HARD_VEL: u32 = 0x7e50;
const LIT_TWO_PI: u32 = 0x7e4c;
const LIT_STEP_NEG: u32 = 0x7e48;
const LIT_STEP_POS: u32 = 0x7e44;
const LIT_STEP_ZERO: u32 = 0x7e40;
/// The main states in which a bump plays (0 or 4), the sub state 1's cancel, and the sub state
/// it ends in.
const MAIN_STATE_BUMP: [u32; 2] = [0, 4];
const SUB_STATE_PRESS: u32 = 1;
const SUB_STATE_BUMP_AFTER: u32 = 3;
/// The bump animations: front, back, soft side (by sign: right, left), hard side (right, left).
const BUMP_FRONT: u32 = 0x37;
const BUMP_BACK: u32 = 0x38;
const BUMP_SOFT: [u32; 2] = [0x3b, 0x39];
const BUMP_HARD: [u32; 2] = [0x3c, 0x3a];

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

fn fpu(v: VuF32) -> FpuF32 {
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

/// `vmulx.xyzw` / `vmulq.xyzw`: every lane times a scalar.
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
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
}

/// `a * rsqrt(dot(a, a))`: `rsqrt` (Q = `vf0.w / sqrt(x)`) then `vmul` by Q on all four lanes.
fn vnormalize(a: V4) -> V4 {
    vscale(a, VuF32::rsqrt(VuF32::ONE, vdot(a, a)))
}

// --- Rider_TryStartHandplant. -------------------------------------------------------------------

/// `bool Rider_TryStartHandplant(Rider* r)` (0x107578): record the handplant cheat input
/// (`RiderBase_RecordCheatCodeInput(ai + 0xd20, 2)`). In the air (main state 1) the rider must be
/// high enough (`+0x1e8`), upright (`up.z >= 0`) and not in a handplant animation (layer-2 entries
/// 0x12..0x14). Then look for the nearest rail 300 units ahead along the velocity (the forward
/// vector when slower than 27.78): the rail must be flat enough, within 300 of the probe point
/// and ahead of the rider. On success start the handplant control (`ai + 0x110`, speed factor
/// `clamp(1388.89 / max(speed, 277.78), 0.5, 1.5) * 0.5`, the rail direction flipped to face the
/// velocity), arm its sub (`ai + 0x370`), set sub states 0xd then 0xb and main state 5, and
/// return 1; otherwise return 0.
pub fn rider_try_start_handplant(c: &mut Cpu, r: u32) -> R<u32> {
    let ai = read_rider(c, r, |x| x.rider_handler);
    let cheat = ai.wrapping_add(CHEAT_FX);
    c.lend_at(&[cheat], |c| gcall(c, RECORD_CHEAT_CODE_INPUT, [cheat, 2]))?;
    if crate::rider_accessors::call_get_main_state(c, r)? == MAIN_STATE_AIR {
        // In the air: high enough, upright, not already planting.
        let lowest = lit(c, LIT_MIN_HEIGHT);
        let height = read_rider(c, r, |x| FpuF32::from_f32(x.velocity[2]));
        if height.lt(lowest) {
            return Ok(0);
        }
        let up_z = read_rider(c, r, |x| FpuF32::from_f32(x.rider_root[2][2]));
        if up_z.lt(FpuF32::ZERO) {
            return Ok(0);
        }
        let anim = read_rider(c, r, |x| x.rider_anim);
        let entry = ssx3_game_animation::root_rotation::call_layer_anim_entry(
            c,
            anim,
            HANDPLANT_ANIM_LAYER,
        )?;
        if entry.wrapping_sub(HANDPLANT_ANIM_FIRST) < HANDPLANT_ANIM_COUNT {
            return Ok(0);
        }
    }

    // The speed, and the probe direction (the normalised velocity when moving, else the
    // forward vector).
    let (vel, forward, pos) = read_rider(c, r, |x| {
        (lanes(x.velocity), lanes(x.matrix[1]), lanes(x.position))
    });
    let speed = fpu(vlength(vel));
    let moving = lit(c, LIT_MOVING);
    let dir = if moving.lt(speed) {
        vscale(vel, VuF32::div(VuF32::ONE, vu(speed)))
    } else {
        forward
    };

    // The rail record and the probe are lent from here on.
    lend(c, RAIL_BLOCK, |c, buf| {
        // probe = pos + dir * 300; the nearest rail to the probe.
        let probe = vadd(pos, vscale(dir, vu(RADIUS)));
        wrq(c, buf.wrapping_add(RAIL_PROBE), probe);
        c.f[12] = RADIUS.0;
        let overlaps = read_rider(c, r, |x| x.overlap_list);
        let out = buf.wrapping_add(RAIL_OUT);
        let found = gcall(
            c,
            FIND_NEAREST_RAIL,
            [overlaps, buf.wrapping_add(RAIL_PROBE), out, RAIL_MASK],
        )?;
        if found == 0 {
            return Ok(0);
        }
        // The rail must be flat enough (|dir.z| <= k).
        let rail_z = rdf(c, out.wrapping_add(RAIL_DIR_Z));
        let steepest = lit(c, LIT_RAIL_Z);
        if steepest.lt(rail_z.abs()) {
            return Ok(0);
        }
        // Within 300 of the probe.
        let rail_pos = rdq(c, out);
        let probe_now = rdq(c, buf.wrapping_add(RAIL_PROBE));
        let off = vsub(rail_pos, probe_now);
        if RADIUS.lt(fpu(vlength(off))) {
            return Ok(0);
        }
        // Ahead of the rider: (rail - pos) . vel >= 0.
        let rail_pos = rdq(c, out);
        let (pos, vel_now) = read_rider(c, r, |x| (lanes(x.position), lanes(x.velocity)));
        let to_rail = vsub(rail_pos, pos);
        if fpu(vdot(vel_now, to_rail)).lt(FpuF32::ZERO) {
            return Ok(0);
        }

        // The speed factor clamp(1388.89 / max(speed, 277.78), 0.5, 1.5), halved.
        let floor = lit(c, LIT_SPEED_FLOOR);
        let numerator = lit(c, LIT_FACTOR_NUMERATOR);
        let ratio = numerator.div(speed.max(floor));
        c.f[12] = HALF.0;
        let clamped = if HALF.le(ratio) {
            ratio.min(ONE_AND_HALF)
        } else {
            HALF
        };
        // The rail direction, flipped to face the velocity.
        let rail_dir = rdq(c, out.wrapping_add(RAIL_DIR));
        let factor = clamped * HALF;
        if fpu(vdot(rail_dir, vel_now)).lt(FpuF32::ZERO) {
            let flipped = vscale(rail_dir, VuF32(MINUS_ONE));
            wrq(c, out.wrapping_add(RAIL_DIR), flipped);
        }

        // Start the handplant.
        crate::rider_main_state::call_rider_set_sub_state(c, r, SUB_STATE_HANDPLANT_START)?;
        c.f[12] = factor.0;
        let ai = read_rider(c, r, |x| x.rider_handler);
        let state = ai.wrapping_add(HANDPLANT_MOTION);
        c.lend_at(&[state], |c| gcall(c, HANDPLANT_STATE_SETUP, [state, out]))?;
        let ai = read_rider(c, r, |x| x.rider_handler);
        let flag =
            read_handplant_motion(c, ai.wrapping_add(HANDPLANT_MOTION), |m| m.is_toeside) as u32;
        let sub = ai.wrapping_add(HANDPLANT_CONTROL);
        c.f[12] = factor.0;
        c.lend_at(&[sub], |c| gcall(c, HANDPLANT_SUB_INIT, [sub, out, flag]))?;
        crate::rider_main_state::call_rider_set_sub_state(c, r, SUB_STATE_HANDPLANT)?;
        crate::rider_main_state::call_rider_set_main_state(c, r, MAIN_STATE_HANDPLANT)?;
        Ok(1)
    })
}

fn a_rider_try_start_handplant(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_try_start_handplant(c, arg(c, 0));
    if let Ok(v) = r {
        crate::abi::set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_ResolveRiderCollision. ---------------------------------------------------------------

/// The wipeout animation from the board axis most aligned with the normal `n`: the up axis (dy)
/// falls forward (a random one of three, or of six when moving fast) or back (0x14a / 0x14b at
/// random), the side axis 0x14b, the forward axis 0x149 / 0x148 by its sign.
fn pick_wipeout(c: &mut Cpu, me: u32, n: u32) -> R<u32> {
    let nq = rdq(c, n);
    let (axis_z, axis_y, axis_x) = read_rider(c, me, |x| {
        (
            lanes(x.rider_root[0]),
            lanes(x.rider_root[1]),
            lanes(x.rider_root[2]),
        )
    });
    let dz = fpu(vdot(axis_z, nq));
    let dy = fpu(vdot(axis_y, nq));
    let dx = fpu(vdot(axis_x, nq));
    let (adz, ady, adx) = (dz.abs(), dy.abs(), dx.abs());
    if adz.lt(ady) && adx.lt(ady) {
        if dy.lt(FpuF32::ZERO) {
            // Falling forward: six falls when fast, else three.
            let speed = fpu(vlength(lanes(read_rider(c, me, |x| x.velocity))));
            let gp = c.g[GP][0] as u32;
            let fast_limit = rdf(c, gp.wrapping_add(GP_FAST_FALL));
            let modulus = if fast_limit.lt(speed) { 6 } else { 3 };
            let k = gcall(c, RAND_NEXT_GAME, [0u32; 0])? % modulus;
            return Ok(FALL_FORWARD[k as usize]);
        }
        let k = gcall(c, RAND_NEXT_GAME, [0u32; 0])? & 1;
        return Ok(FALL_BACK[k as usize]);
    }
    if adz.lt(adx) && ady.lt(adx) {
        return Ok(FALL_SIDE);
    }
    Ok(FALL_FRONT[dz.lt(FpuF32::ZERO) as usize])
}

/// `void Rider_ResolveRiderCollision(Rider* self, Rider* other, vec4* n, bool flag, float speed)`
/// (0x107e70): pushes the rider away from another rider along the normal `n` with the clamped
/// impulse `speed` (|speed| <= 555.56; on the ground without the part along the ground normal;
/// in the air it primes the air predictor and, when moving into the hit, ignores the speed).
/// Unless the rider is in the air state 2 or sub state 9 (10 skips everything), a hit of at least
/// 40 plays a bump animation and a hit past 599.97 (or always, with debug flag bit 5) a wipeout
/// picked from the board axis closest to `n`; then reports the hit to the other rider
/// (`Rider_ReportRiderHit0..3`, by kind and `flag`).
pub fn rider_resolve_rider_collision(
    c: &mut Cpu,
    me: u32,
    other: u32,
    n: u32,
    flag: u32,
    speed: FpuF32,
) -> R<()> {
    if crate::rider_accessors::call_get_sub_state(c, me)? == SUB_STATE_IGNORE {
        return Ok(());
    }
    // The hit strength is |speed|, the impulse speed clamped to +-555.56.
    let mut strength = speed.abs();
    let limit = lit(c, LIT_CLAMP);
    let lowest = -limit;
    let clamped = if lowest.le(speed) {
        speed.min(limit)
    } else {
        lowest
    };
    let normal = rdq(c, n);
    let impulse = vscale(normal, vu(clamped));
    if gcall(c, IS_ON_GROUND, [me])? != 0 {
        // vel += impulse - ground_normal * (impulse . ground_normal).
        with_rider(c, me, |x| {
            let ground = lanes(x.ground_normal);
            let along = vdot(impulse, ground);
            let rest = vsub(impulse, vscale(ground, along));
            x.velocity = floats(vadd(lanes(x.velocity), rest));
        });
    } else {
        // vel += impulse; in the air (main state 1, or 2 with air state 1) prime the air
        // predictor.
        with_rider(c, me, |x| {
            x.velocity = floats(vadd(lanes(x.velocity), impulse))
        });
        let air = if crate::rider_accessors::call_get_main_state(c, me)? == MAIN_STATE_AIR {
            true
        } else if crate::rider_accessors::call_get_main_state(c, me)? == MAIN_STATE_NO_HIT {
            let handler = read_rider(c, me, |x| x.rider_handler);
            read_wipeout_motion(c, handler.wrapping_add(WIPEOUT_MOTION), |m| {
                m.wipeout_motion_state
            }) as u32
                == AIR_STATE_PRIME
        } else {
            false
        };
        if air {
            // AirPredictor_Prime(predictor, actor->getPosition(), actor->getDirection(),
            // self->launch), then the hit strength drops to 0 when the rider moves into the
            // hit ((n . facing) * impulse > 0).
            let actor = me.wrapping_add(R_ACTOR);
            let pos = gvcall(c, actor, 0, ACTOR_GET_POSITION, &[])?;
            let dir = gvcall(c, actor, 0, ACTOR_GET_DIRECTION, &[])?;
            let (predictor, launch) =
                read_rider(c, me, |x| (x.air_predictor, x.terminal_velocity.to_bits()));
            c.f[12] = launch;
            gcall(c, AIR_PREDICTOR_PRIME, [predictor, pos, dir])?;
            let facing = lanes(read_rider(c, me, |x| x.matrix[2]));
            let n_now = rdq(c, n);
            let moving_into = fpu(vdot(n_now, facing)) * clamped;
            if FpuF32::ZERO.lt(moving_into) {
                strength = FpuF32::ZERO;
            }
        }
    }

    // Air state 2 and sub state 9 stop here; so do hits under 40.
    if crate::rider_accessors::call_get_main_state(c, me)? == MAIN_STATE_NO_HIT {
        return Ok(());
    }
    if crate::rider_accessors::call_get_sub_state(c, me)? == SUB_STATE_NO_HIT {
        return Ok(());
    }
    let bump_min = lit(c, LIT_BUMP_MIN);
    if strength.lt(bump_min) {
        return Ok(());
    }

    // The hit record: contact point `pos + n * record.dist`, velocity direction, `n`, impulse
    // (lent for the bump or wipeout call).
    let index = read_rider(c, other, |x| x.ai_index) as u32;
    let dist = if index < RECORDS {
        read_rider(c, me, |x| x.relations[index as usize].distance.to_bits())
    } else {
        // An index past the six records reads whatever the rider holds there.
        let record = me.wrapping_add(index.wrapping_mul(RECORD_SIZE));
        rd32(c, record.wrapping_add(RECORD_DIST))
    };
    let n_now = rdq(c, n);
    let position = read_rider(c, me, |x| lanes(x.position));
    let contact = vadd(position, vscale(n_now, VuF32(dist)));
    let velocity_dir = vnormalize(lanes(read_rider(c, me, |x| x.velocity)));
    let debug = rd32(c, DEBUG_FLAGS);
    let n_now = rdq(c, n);
    let write_info = |c: &mut Cpu, info: u32| {
        wrq(c, info.wrapping_add(HIT_POINT), contact);
        wrq(c, info.wrapping_add(HIT_DIR), velocity_dir);
        wrq(c, info.wrapping_add(HIT_NORMAL), n_now);
        wr32(c, info.wrapping_add(HIT_SPEED), clamped.0);
    };
    if (debug as i32 >> DEBUG_ALL_WIPEOUTS_SHIFT) & 1 != 0 {
        strength = lit(c, LIT_FORCED);
    }

    let wipeout_min = lit(c, LIT_WIPEOUT_MIN);
    if !wipeout_min.lt(strength) {
        // A bump, then report hit 2 / 0.
        lend(c, HIT_RECORD, |c, info| {
            write_info(c, info);
            call_rider_play_bump_anim(c, me, info, 0)
        })?;
        let report = if flag != 0 {
            REPORT_RIDER_HIT2
        } else {
            REPORT_RIDER_HIT0
        };
        gcall(c, report, [me, other])?;
        return Ok(());
    }
    // A wipeout, then report hit 3 / 1.
    let anim = pick_wipeout(c, me, n)?;
    lend(c, HIT_RECORD, |c, info| {
        write_info(c, info);
        c.g[T0][0] = sx(info);
        gcall(c, START_WIPEOUT, [me, anim, flag, 0])
    })?;
    let report = if flag != 0 {
        REPORT_RIDER_HIT3
    } else {
        REPORT_RIDER_HIT1
    };
    gcall(c, report, [me, other])?;
    Ok(())
}

fn a_rider_resolve_rider_collision(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let speed = farg(c, 0);
    let r = rider_resolve_rider_collision(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), speed);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_PlayBumpAnim. ------------------------------------------------------------------------

/// Start the bump animation `id` on the rider's animation controller (blend -1.0 in `f12`).
fn play(c: &mut Cpu, me: u32, id: u32) -> R<()> {
    let anim = read_rider(c, me, |x| x.rider_anim);
    c.f[12] = MINUS_ONE;
    gcall(c, PLAY_ANIM, [anim, id, 0])?;
    Ok(())
}

/// `void Rider_PlayBumpAnim(Rider* self, BumpInfo* info, int speak)` (0x108388): in main state 0
/// or 4 and sub state 0, 1 (cancels the board press), 2 or 7, plays the bump animation for the
/// bump normal: front (0x37) or back (0x38) bumps, else a side bump by the side of the hit
/// (flipped for goofy riders): a hard one (0x3a/0x3c, with a random half turn added to a small
/// spin) for slow-ish bumps at speed outside main state 4, a soft one (0x39/0x3b) otherwise.
/// Then the bump speech (if `speak`) and sub state 3.
pub fn rider_play_bump_anim(c: &mut Cpu, me: u32, info: u32, speak: u32) -> R<()> {
    // Main state 0, or 4.
    if crate::rider_accessors::call_get_main_state(c, me)? != MAIN_STATE_BUMP[0]
        && crate::rider_accessors::call_get_main_state(c, me)? != MAIN_STATE_BUMP[1]
    {
        return Ok(());
    }
    // Sub state 1 (cancel the board press), 0, 2 or 7.
    if crate::rider_accessors::call_get_sub_state(c, me)? == SUB_STATE_PRESS {
        let ai = read_rider(c, me, |x| x.rider_handler);
        let press = ai.wrapping_add(BOARD_PRESS_CONTROL);
        c.lend_at(&[press], |c| {
            crate::ai_3::call_rider_board_press_sub_cancel(c, press)
        })?;
    } else {
        let plays = crate::rider_accessors::call_get_sub_state(c, me)? == 0
            || crate::rider_accessors::call_get_sub_state(c, me)? == 2
            || crate::rider_accessors::call_get_sub_state(c, me)? == 7;
        if !plays {
            return Ok(());
        }
    }

    // d = dot(forward, normal): front and back bumps by the limits.
    let normal = rdq(c, info.wrapping_add(HIT_NORMAL));
    let forward = lanes(read_rider(c, me, |x| x.matrix[1]));
    let d = fpu(vdot(forward, normal));
    let mut played = 0;
    let front = lit(c, LIT_FRONT);
    if front.lt(d) {
        play(c, me, BUMP_FRONT)?;
    } else {
        let back = lit(c, LIT_BACK);
        if d.lt(back) {
            play(c, me, BUMP_BACK)?;
        } else {
            // The side bump: side = dot(side axis, normal), negated for goofy riders.
            let (side_axis, goofy) =
                read_rider(c, me, |x| (lanes(x.matrix[0]), x.is_riding_fakie as u32));
            let normal = rdq(c, info.wrapping_add(HIT_NORMAL));
            let mut side = fpu(vdot(side_axis, normal));
            if goofy != 0 {
                side = -side;
            }
            let bump_speed = rdf(c, info.wrapping_add(HIT_SPEED));
            let hard_speed = lit(c, LIT_HARD_SPEED);
            let hard = bump_speed.lt(hard_speed)
                && {
                    let hard_vel = lit(c, LIT_HARD_VEL);
                    let vel = lanes(read_rider(c, me, |x| x.velocity));
                    hard_vel.lt(fpu(vlength(vel)))
                }
                && crate::rider_accessors::call_get_main_state(c, me)? != MAIN_STATE_BUMP[1];
            let negative = side.lt(FpuF32::ZERO) as usize;
            if hard {
                // A small spin (|a| < 2 pi) gets a random number of half turns.
                let spin = read_rider(c, me, |x| FpuF32::from_f32(x.spin_rate));
                let two_pi = lit(c, LIT_TWO_PI);
                if spin.abs().lt(two_pi) {
                    let (modulus, step, bias) = if spin.lt(FpuF32::ZERO) {
                        (3, LIT_STEP_NEG, 0)
                    } else if FpuF32::ZERO.lt(spin) {
                        (3, LIT_STEP_POS, 0)
                    } else {
                        (5, LIT_STEP_ZERO, 2)
                    };
                    let k = (gcall(c, RAND_NEXT_GAME, [0u32; 0])? % modulus).wrapping_sub(bias);
                    let spin = read_rider(c, me, |x| FpuF32::from_f32(x.spin_rate));
                    let step = lit(c, step);
                    let turned = spin + FpuF32::from_i32(k as i32) * step;
                    with_rider(c, me, |x| x.spin_rate = turned.to_f32());
                }
                played = 1;
                play(c, me, BUMP_HARD[negative])?;
            } else {
                play(c, me, BUMP_SOFT[negative])?;
            }
        }
    }

    if speak != 0 {
        let audio = gcall(c, AUDIO_GET_INSTANCE, [0u32; 0])?;
        gcall(c, SPEECH_RIDER_BUMP, [audio, me, played])?;
    }
    crate::rider_main_state::call_rider_set_sub_state(c, me, SUB_STATE_BUMP_AFTER)?;
    Ok(())
}

fn a_rider_play_bump_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_play_bump_anim(c, arg(c, 0), arg(c, 1), arg(c, 2));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_PlayBumpAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_play_bump_anim(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00108388;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_play_bump_anim)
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
        let r = rider_play_bump_anim(c, x0, x1, x2);
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_TryStartHandplant called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_try_start_handplant(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00107578;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_try_start_handplant)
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
        let r = rider_try_start_handplant(c, x0);
        if let Ok(v) = r {
            crate::abi::set_ret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_ResolveRiderCollision called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_resolve_rider_collision(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00107e70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_resolve_rider_collision)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let speed = ssx3_game_base::ps2f::FpuF32(f0);
        let r = rider_resolve_rider_collision(c, x0, x1, x2, x3, speed);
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
        0x0010_7578,
        a_rider_try_start_handplant,
        "Rider_TryStartHandplant",
    ),
    (
        0x0010_7e70,
        a_rider_resolve_rider_collision,
        "Rider_ResolveRiderCollision",
    ),
    (0x0010_8388, a_rider_play_bump_anim, "Rider_PlayBumpAnim"),
];

#[cfg(test)]
mod tests {
    use ssx3_game_base::difftest::Portable as _;
    /// The handler's wipeout motion state (`+0x30`).
    const H_AIR_STATE: u32 = 0x30;
    use super::*;

    // The rider's fields the fixtures fill: the position, the board axes (`rider_root` rows, the
    // up vector's z at `+0x188`), the side, forward and facing rows of the matrix, the velocity
    // (the height at `+0x1e8`), the launch speed (`terminal_velocity`), the spin, the stance
    // flag (`is_riding_fakie`), the ground normal, the handler, the animation controller, the air
    // predictor, the overlap list and the index into the other rider's collision records
    // (`ai_index`).
    const R_POS: u32 = 0x110;
    const R_AXIS_Z: u32 = 0x160;
    const R_AXIS_Y: u32 = 0x170;
    const R_AXIS_X: u32 = 0x180;
    const R_SIDE: u32 = 0x1a0;
    const R_FORWARD: u32 = 0x1b0;
    const R_FACING: u32 = 0x1c0;
    const R_VEL: u32 = 0x1e0;
    const R_LAUNCH: u32 = 0x2e4;
    const R_SPIN: u32 = 0x2dc;
    const R_GOOFY: u32 = 0x320;
    const R_GROUND_NORMAL: u32 = 0x370;
    const R_HANDLER: u32 = 0x77c;
    const R_ANIM: u32 = 0x784;
    const R_PREDICTOR: u32 = 0x788;
    const R_OVERLAPS: u32 = 0x860;
    const R_RECORD_INDEX: u32 = 0x86c;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, put_floats};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6460;
    const MAGIC: u32 = 0x5e07_0046;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const ME: u32 = DATA + 0x11000;
    const OTHER: u32 = DATA + 0x12000;
    const NORMAL: u32 = DATA + 0x13000;
    const VT: u32 = DATA + 0x13100;
    const HANDLER: u32 = DATA + 0x14000;
    const PREDICTOR: u32 = DATA + 0x15000;
    const ANIM: u32 = DATA + 0x15100;
    const OVERLAPS: u32 = DATA + 0x15200;
    const INFO: u32 = DATA + 0x15300;
    const INSTANCE: u32 = DATA + 0x15400;
    /// The vectors the actor's vtable methods answer.
    const POS_VEC: u32 = DATA + 0x15500;
    const DIR_VEC: u32 = DATA + 0x15510;
    /// The rail record source the fake rail search copies from (the position offset from the
    /// probe, then the direction at `+0x10` and more words).
    const RAILSRC: u32 = DATA + 0x15600;
    /// The answers of the fakes: scripts (a counter, then the answers), single values.
    const FX: u32 = DATA + 0x20000;
    const FX_MAIN_N: u32 = FX;
    const FX_MAIN: u32 = FX + 0x10;
    const FX_SUB_N: u32 = FX + 0x100;
    const FX_SUB: u32 = FX + 0x110;
    const FX_RAND_N: u32 = FX + 0x200;
    const FX_RAND: u32 = FX + 0x210;
    const FX_ENTRY: u32 = FX + 0x300;
    const FX_FOUND: u32 = FX + 0x304;
    const FX_GROUND: u32 = FX + 0x308;
    /// What the fakes record their calls to, and where the wrappers store `v0`.
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;
    const RES: u32 = DATA + 0x37fe0;
    /// The functions the actor's vtable points at (real functions with gated fakes).
    const POS_FN: u32 = 0x0012_41c0;
    const DIR_FN: u32 = 0x0012_42b0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn putq(c: &mut Cpu, a: u32, q: [u32; 4]) {
        for (i, w) in q.iter().enumerate() {
            c.bus.write32(a + 4 * i as u32, *w);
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

    /// A stack pointer (the two sides lay their buffers out differently) as one marker.
    fn np(v: u32) -> u32 {
        if (crate::difftest::SP.wrapping_sub(0x4000)..crate::difftest::SP).contains(&v) {
            0x5757_0000
        } else {
            v
        }
    }

    fn rec_mem(c: &mut Cpu, a: u32, len: u32) {
        let words: Vec<u32> = (0..len / 4).map(|i| c.bus.read32(a + 4 * i)).collect();
        rec_words(c, &words);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// The next answer of a script: a counter, then the answers (the last one repeats).
    fn scripted(c: &mut Cpu, counter: u32, answers: u32, last: u32) -> u32 {
        let n = c.bus.read32(counter);
        c.bus.write32(counter, n + 1);
        c.bus.read32(answers + 4 * n.min(last))
    }

    fn f32_at(c: &mut Cpu, a: u32) -> f32 {
        f32::from_bits(c.bus.read32(a))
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

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Each fake records only the registers its callee reads, and `f12` (the value the old body
    // leaves in it is part of what is compared).
    gated_fakes! {
        fake_cheat s09 OVERRIDE_002F6AC8 f_002f6ac8__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[1, a0, a1, f12]);
            0
        }
        fake_main s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[2, a0, f12]);
            scripted(c, FX_MAIN_N, FX_MAIN, 7)
        }
        fake_sub s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[3, a0, f12]);
            scripted(c, FX_SUB_N, FX_SUB, 7)
        }
        fake_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[4, a0, a1, f12]);
            c.bus.read32(FX_ENTRY)
        }
        // OverlapList_FindNearestRail: fills the rail record (position near the probe, then
        // the fixture's direction and words) and answers whether a rail was found.
        fake_rail s11 OVERRIDE_00334680 f_00334680__generated |c| {
            let (a0, a1, a2, a3, f12) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3), c.f[12]);
            rec_words(c, &[5, a0, np(a1), np(a2), a3, f12]);
            rec_mem(c, a1, 0x10);
            for i in 0..0x1c {
                let w = c.bus.read32(RAILSRC + 0x10 + 4 * i);
                c.bus.write32(a2 + 0x10 + 4 * i, w);
            }
            for lane in 0..4u32 {
                let probe = f32_at(c, a1 + 4 * lane);
                let off = f32_at(c, RAILSRC + 4 * lane);
                c.bus.write32(a2 + 4 * lane, (probe + off).to_bits());
            }
            c.bus.read32(FX_FOUND)
        }
        fake_set_sub s00 OVERRIDE_0011FEC8 f_0011fec8__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[6, a0, a1, f12]);
            0
        }
        fake_set_main s00 OVERRIDE_0011FE78 f_0011fe78__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[7, a0, a1, f12]);
            0
        }
        fake_hp_setup s01 OVERRIDE_00138BA0 f_00138ba0__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[8, a0, np(a1), f12]);
            rec_mem(c, a1, 0x70);
            // The real one uses `f12` for its own work.
            c.f[12] = 0xdead_beef;
            0
        }
        fake_hp_init s01 OVERRIDE_001329B0 f_001329b0__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[9, a0, np(a1), a2, f12]);
            rec_mem(c, a1, 0x70);
            0
        }
        fake_ground s00 OVERRIDE_001231A8 f_001231a8__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[10, a0, f12]);
            c.bus.read32(FX_GROUND)
        }
        fake_prime s00 OVERRIDE_001135B8 f_001135b8__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[11, a0, a1, a2, f12]);
            0
        }
        fake_wipeout s00 OVERRIDE_0010EB30 f_0010eb30__generated |c| {
            let (a0, a1, a2, a3, t0, f12) = (
                reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3), reg32(c, T0), c.f[12],
            );
            rec_words(c, &[12, a0, a1, a2, a3, np(t0), f12]);
            rec_mem(c, t0, 0x40);
            0
        }
        fake_bump s00 OVERRIDE_00108388 f_00108388__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[13, a0, np(a1), a2, f12]);
            rec_mem(c, a1, 0x40);
            0
        }
        fake_report0 s00 OVERRIDE_0010E228 f_0010e228__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[14, a0, a1, f12]);
            0
        }
        fake_report1 s00 OVERRIDE_0010E2E8 f_0010e2e8__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[15, a0, a1, f12]);
            0
        }
        fake_report2 s00 OVERRIDE_0010E3A8 f_0010e3a8__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[16, a0, a1, f12]);
            0
        }
        fake_report3 s00 OVERRIDE_0010E468 f_0010e468__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[17, a0, a1, f12]);
            0
        }
        // AIrand reads no argument.
        fake_rand s10 OVERRIDE_00317810 f_00317810__generated |c| {
            let f12 = c.f[12];
            rec_words(c, &[18, f12]);
            scripted(c, FX_RAND_N, FX_RAND, 7)
        }
        fake_pos s00 OVERRIDE_001241C0 f_001241c0__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[19, a0, f12]);
            POS_VEC
        }
        fake_dir s00 OVERRIDE_001242B0 f_001242b0__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[20, a0, f12]);
            DIR_VEC
        }
        fake_cancel s00 OVERRIDE_00131348 f_00131348__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[21, a0, f12]);
            0
        }
        fake_play s10 OVERRIDE_003128E8 f_003128e8__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[22, a0, a1, a2, f12]);
            0
        }
        // SSXAudioSystem_GetInstance reads no argument.
        fake_instance s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            let f12 = c.f[12];
            rec_words(c, &[23, f12]);
            INSTANCE
        }
        fake_speech s08 OVERRIDE_002A0E70 f_002a0e70__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[24, a0, a1, a2, f12]);
            0
        }
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RES, v);
    }

    /// A random float in `[-range, range)` as `f32`.
    fn rf(r: &mut Rng, range: f32) -> f32 {
        f32::from_bits(r.f32(range))
    }

    /// A quadword whose `w` lane is zero, one, a small value or an edge float.
    fn quad(r: &mut Rng, range: f32) -> [u32; 4] {
        let w = match r.next_u32() % 4 {
            0 => 0,
            1 => 0x3f80_0000,
            2 => r.f32(2.0),
            _ => r.edge_f32(),
        };
        [r.f32(range), r.f32(range), r.f32(range), w]
    }

    /// A vector of the given length in a random direction, `w` as `quad` does.
    fn vector(r: &mut Rng, len: f32) -> [u32; 4] {
        let d = [rf(r, 1.0), rf(r, 1.0), rf(r, 1.0)];
        let norm = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-3);
        let q = quad(r, 1.0);
        [
            (d[0] / norm * len).to_bits(),
            (d[1] / norm * len).to_bits(),
            (d[2] / norm * len).to_bits(),
            q[3],
        ]
    }

    /// The common machine: gp, the image's constants, the fakes armed, a clean stack window.
    fn machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        elf_image(c);
        arm(c);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        for a in (crate::difftest::SP - 0x400..crate::difftest::SP).step_by(4) {
            c.bus.write32(a, 0);
        }
        r
    }

    /// Fill `len` bytes at `at` with random finite floats (an edge float now and then).
    fn fill_floats(c: &mut Cpu, r: &mut Rng, at: u32, len: u32) {
        for i in 0..len / 4 {
            let w = if r.next_u32() % 16 == 0 {
                r.edge_f32()
            } else {
                r.f32(100.0)
            };
            c.bus.write32(at + 4 * i, w);
        }
    }

    // ----------------------------------------------------------------------------------------
    // Rider_TryStartHandplant.

    fn new_handplant(c: &mut Cpu) {
        a_rider_try_start_handplant(c);
        store_v0(c);
    }

    /// `Rider_TryStartHandplant`. By seed: main state 1 (air, 3 in 4 seeds) or 0, 3 or 2; the
    /// height (the velocity's z) below -555.56 or above; the up vector's z negative, zero or positive; the layer-2
    /// animation entry in 0x12..0x14 (planting) or not; the velocity zero, 10, 27, 30, 100, 300,
    /// 1500 or 3000 long (the forward vector is the probe direction when slow; the factor clamps
    /// at 1.5 for slow riders and at 0.5 for fast ones); no rail found (1 in 6); the rail
    /// direction steep (|z| > 0.9) or flat, against the velocity (flipped) or along it; the rail
    /// within 300 of the probe or beyond (offset 10, 200, 299, 301, 500), behind the rider or
    /// ahead. Every `w` lane is zero, one, small or an edge float. Not reachable: a callee
    /// unwinding.
    #[test]
    fn rider_try_start_handplant_boundary() {
        fakes::boundary_mapped(
            new_handplant,
            1500,
            &|c, seed| {
                c.pc = 0x0010_7578;
                let mut r = machine(c, seed, 0x5e07_0046_0000 ^ 0x107578);
                put_floats(
                    c,
                    &[
                        (GAME_GP - LIT_MIN_HEIGHT, -555.56),
                        (GAME_GP - LIT_MOVING, 27.78),
                        (GAME_GP - LIT_RAIL_Z, 0.9),
                        (GAME_GP - LIT_SPEED_FLOOR, 1000.0),
                        (GAME_GP - LIT_FACTOR_NUMERATOR, 1388.89),
                    ],
                );
                fill_floats(c, &mut r, ME, 0x1000);
                fill_floats(c, &mut r, HANDLER, 0x1000);
                c.g[A0][0] = sx(ME);
                put32(c, ME + R_HANDLER, HANDLER);
                put32(c, ME + R_ANIM, ANIM);
                put32(c, ME + R_OVERLAPS, OVERLAPS);
                let main = if seed % 4 == 3 {
                    [0, 3, 2][(seed / 4 % 3) as usize]
                } else {
                    1
                };
                put32(c, FX_MAIN, main);
                let entries = [0x11, 0x12, 0x13, 0x14, 0x15, 0x13, r.next_u32() % 0x30];
                put32(c, FX_ENTRY, entries[(seed / 5 % 7) as usize]);
                put32(c, FX_FOUND, (seed % 6 != 0) as u32);
                let mut up = quad(&mut r, 1.0);
                up[2] = match r.next_u32() % 4 {
                    0 => (-0.5f32).to_bits(),
                    1 => 0,
                    _ => rf(&mut r, 1.0).abs().to_bits(),
                };
                putq(c, ME + R_AXIS_X, up);
                let len = [0.0, 10.0, 27.0, 30.0, 100.0, 300.0, 1500.0, 3000.0]
                    [(r.next_u32() % 8) as usize];
                let vel = vector(&mut r, len);
                // The height (`+0x1e8`) is the velocity's z lane.
                putq(c, ME + R_VEL, vel);
                let fwd = vector(&mut r, 1.0);
                putq(c, ME + R_FORWARD, fwd);
                let pos = quad(&mut r, 500.0);
                putq(c, ME + R_POS, pos);
                // The rail the fake search hands out: the position is the probe plus `off`.
                let off_len = [10.0, 200.0, 299.0, 301.0, 500.0][(r.next_u32() % 5) as usize];
                let off = vector(&mut r, off_len);
                putq(c, RAILSRC, [off[0], off[1], off[2], 0]);
                for i in 0..0x20 {
                    put32(c, RAILSRC + 0x10 + 4 * i, r.next_u32());
                }
                let mut dir = vector(&mut r, 1.0);
                dir[2] = if r.next_u32() % 3 == 0 {
                    rf(&mut r, 2.0).to_bits()
                } else {
                    rf(&mut r, 0.85).to_bits()
                };
                putq(c, RAILSRC + RAIL_DIR, dir);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // ----------------------------------------------------------------------------------------
    // Rider_ResolveRiderCollision.

    fn new_collision(c: &mut Cpu) {
        a_rider_resolve_rider_collision(c);
    }

    /// `Rider_ResolveRiderCollision`. By seed: the first sub state 10 (1 in 8: nothing happens),
    /// the second 9 (1 in 6); on the ground (half) or in the air with the main-state script
    /// {0, 1, 2, 4}^8 (the air and the handler-air-state paths, the final main state 2 stopping
    /// the hit); the handler's air state 0, 1 or 2; the speed 0, +-10, 40, +-100, +-555.5,
    /// +-556, +-600, +-1000 or random (the clamp at both ends, the strength under 40, between
    /// and past 599.97), the launch speed random; the debug word with bit 5 set (1 in 6, forced
    /// strength) or clear; the collision record distance random; the flag 0 or 1; the board axes
    /// and normal random (all axis majors, both signs of dy and dz, the forward and back falls
    /// with rand answers over all residues, the fast-fall limit against the velocity length 0,
    /// 100, 500, 1000, 3000); the moving-into-the-hit test by the facing's sign. Every `w` lane
    /// is zero, one, small or an edge float. Not reachable: a callee unwinding.
    #[test]
    fn rider_resolve_rider_collision_boundary() {
        fakes::boundary_mapped(
            new_collision,
            2400,
            &|c, seed| {
                c.pc = 0x0010_7e70;
                let mut r = machine(c, seed, 0x5e07_0046_0000 ^ 0x107e70);
                put_floats(
                    c,
                    &[
                        (GAME_GP - LIT_CLAMP, 555.56),
                        (GAME_GP - LIT_BUMP_MIN, 40.0),
                        (GAME_GP - LIT_WIPEOUT_MIN, 599.97),
                    ],
                );
                // The threshold itself, as in the game (a bump), or above it (a wipeout).
                let forced = if seed % 4 == 0 { 650.0f32 } else { 599.97 };
                put32(c, GAME_GP - LIT_FORCED, forced.to_bits());
                fill_floats(c, &mut r, ME, 0x1000);
                fill_floats(c, &mut r, OTHER, 0x1000);
                fill_floats(c, &mut r, HANDLER, 0x100);
                put32(c, OTHER + R_RECORD_INDEX, r.next_u32() % 12);
                put32(c, ME + R_ACTOR, VT);
                put32(c, ME + R_HANDLER, HANDLER);
                put32(c, ME + R_PREDICTOR, PREDICTOR);
                put32(
                    c,
                    HANDLER + H_AIR_STATE,
                    [1, 1, 0, 2][(r.next_u32() % 4) as usize],
                );
                put32(c, VT + 0x10, [0, 0x10, 0x20][(seed % 3) as usize]);
                put32(c, VT + 0x14, DIR_FN);
                put32(c, VT + 0x28, [0, 0x10, 0x30][(seed / 3 % 3) as usize]);
                put32(c, VT + 0x2c, POS_FN);
                let nq = vector(&mut r, 1.0);
                putq(c, NORMAL, nq);
                let vlen = [0.0, 100.0, 500.0, 1000.0, 3000.0][(r.next_u32() % 5) as usize];
                let vel = vector(&mut r, vlen);
                putq(c, ME + R_VEL, vel);
                for off in [R_POS, R_GROUND_NORMAL, R_FACING] {
                    let q = vector(&mut r, if off == R_POS { 300.0 } else { 1.0 });
                    putq(c, ME + off, q);
                }
                for off in [R_AXIS_Z, R_AXIS_Y, R_AXIS_X] {
                    let q = vector(&mut r, 1.0);
                    putq(c, ME + off, q);
                }
                put32(c, ME + R_LAUNCH, rf(&mut r, 3000.0).to_bits());
                let fast = [0.0f32, 50.0, 400.0, 900.0, 2000.0][(r.next_u32() % 5) as usize];
                put32(c, GAME_GP + GP_FAST_FALL, fast.to_bits());
                let debug = if seed % 6 == 0 {
                    r.next_u32() | 0x20
                } else {
                    r.next_u32() & !0x20
                };
                put32(c, DEBUG_FLAGS, debug);
                // The scripts.
                for i in 0..8u32 {
                    let main = [0, 1, 2, 4, 1, 0][(r.next_u32() % 6) as usize];
                    put32(c, FX_MAIN + 4 * i, main);
                    put32(c, FX_RAND + 4 * i, r.next_u32());
                }
                let first = if seed % 8 == 0 {
                    10
                } else {
                    [0, 1, 2, 3, 9, 11][(r.next_u32() % 6) as usize]
                };
                put32(c, FX_SUB, first);
                let second = if seed % 6 == 1 {
                    9
                } else {
                    [0, 1, 2, 5][(r.next_u32() % 4) as usize]
                };
                put32(c, FX_SUB + 4, second);
                put32(c, FX_GROUND, r.next_u32() % 2);
                let sign = if r.next_u32() % 2 == 0 { 1.0f32 } else { -1.0 };
                let speed = match r.next_u32() % 12 {
                    0 => 0.0,
                    1 => 10.0,
                    2 => -10.0,
                    3 => 40.0,
                    4 => -100.0,
                    5 => 100.0,
                    6 => 555.5 * sign,
                    7 => 556.0 * sign,
                    8 => 600.0 * sign,
                    9 => 1000.0 * sign,
                    _ => rf(&mut r, 1200.0),
                };
                c.f[12] = speed.to_bits();
                c.g[A0][0] = sx(ME);
                c.g[A1][0] = sx(OTHER);
                c.g[A2][0] = sx(NORMAL);
                c.g[A3][0] = (seed % 2) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // ----------------------------------------------------------------------------------------
    // Rider_PlayBumpAnim.

    fn new_bump(c: &mut Cpu) {
        a_rider_play_bump_anim(c);
    }

    /// `Rider_PlayBumpAnim`. By seed: the main-state script (0 first, or non-zero first with the
    /// second 4 or not: the early return), the sub-state script (1 first with the cancel, 0, 2, 7
    /// at each position, none of them: the early return); the normal at angles all around the
    /// forward vector (front, back and side bumps); the goofy flag; the bump speed 0, 500, 1100,
    /// 1111.2, 1200 or 3000 and the velocity length 0, 1000, 1388, 1389, 2000 or 5000 (hard and
    /// soft side bumps; two seeds in three sit in the hard region), main state 4 at the hard
    /// check; the spin 0, tiny, +-3, +-6.3, +-7, +-100 (the negative, positive and zero
    /// branches of the random half turn, none for large spins); the rand answers over all
    /// residues; speak 0 or 1 (the speech with the played flag). Every `w` lane is zero, one,
    /// small or an edge float. Not reachable: a callee unwinding.
    #[test]
    fn rider_play_bump_anim_boundary() {
        fakes::boundary_mapped(
            new_bump,
            2400,
            &|c, seed| {
                c.pc = 0x0010_8388;
                let mut r = machine(c, seed, 0x5e07_0046_0000 ^ 0x108388);
                put_floats(
                    c,
                    &[
                        (GAME_GP - LIT_FRONT, std::f32::consts::FRAC_1_SQRT_2),
                        (GAME_GP - LIT_BACK, -std::f32::consts::FRAC_1_SQRT_2),
                        (GAME_GP - LIT_HARD_SPEED, 1111.11),
                        (GAME_GP - LIT_HARD_VEL, 1388.89),
                        (GAME_GP - LIT_TWO_PI, std::f32::consts::TAU),
                        (GAME_GP - LIT_STEP_NEG, -std::f32::consts::PI),
                        (GAME_GP - LIT_STEP_POS, std::f32::consts::PI),
                        (GAME_GP - LIT_STEP_ZERO, std::f32::consts::PI),
                    ],
                );
                fill_floats(c, &mut r, ME, 0x1000);
                fill_floats(c, &mut r, HANDLER, 0x1000);
                fill_floats(c, &mut r, INFO, 0x100);
                put32(c, ME + R_HANDLER, HANDLER);
                put32(c, ME + R_ANIM, ANIM);
                let main0 = [0, 0, 0, 4, 1, 2][(r.next_u32() % 6) as usize];
                put32(c, FX_MAIN, main0);
                put32(c, FX_MAIN + 4, [4, 4, 0, 1][(r.next_u32() % 4) as usize]);
                put32(c, FX_MAIN + 8, [4, 0, 4, 2][(r.next_u32() % 4) as usize]);
                put32(c, FX_MAIN + 12, [4, 0, 4, 2][(r.next_u32() % 4) as usize]);
                let sub0 = [1, 1, 0, 2, 7, 3][(r.next_u32() % 6) as usize];
                put32(c, FX_SUB, sub0);
                for i in 1..4u32 {
                    put32(
                        c,
                        FX_SUB + 4 * i,
                        [0, 2, 7, 3, 5][(r.next_u32() % 5) as usize],
                    );
                }
                // The normal at angle t from the forward vector; the side axis is 90 degrees
                // from it.
                let t = (r.next_u32() % 3600) as f32 / 3600.0 * std::f32::consts::TAU;
                let w = [0, 0x3f80_0000, r.f32(1.0)][(r.next_u32() % 3) as usize];
                let w2 = [0, 0x3f80_0000, r.f32(1.0)][(r.next_u32() % 3) as usize];
                putq(c, ME + R_FORWARD, [1.0f32.to_bits(), 0, 0, w]);
                putq(c, ME + R_SIDE, [0, 1.0f32.to_bits(), 0, w2]);
                putq(
                    c,
                    INFO + HIT_NORMAL,
                    [t.pcos().to_bits(), t.psin().to_bits(), 0, w],
                );
                put32(c, ME + R_GOOFY, r.next_u32() % 2);
                let speed =
                    [0.0f32, 500.0, 1100.0, 1111.2, 1200.0, 3000.0][(r.next_u32() % 6) as usize];
                let vlen =
                    [0.0f32, 1000.0, 1388.0, 1389.0, 2000.0, 5000.0][(r.next_u32() % 6) as usize];
                let (speed, vlen) = if seed % 3 != 0 {
                    (500.0, 2000.0)
                } else {
                    (speed, vlen)
                };
                put32(c, INFO + HIT_SPEED, speed.to_bits());
                let vel = vector(&mut r, vlen);
                putq(c, ME + R_VEL, vel);
                let spin = [
                    0.0f32, 1e-3, -1e-3, 3.0, -3.0, 6.3, -6.3, 7.0, -7.0, 100.0, -100.0,
                ][(r.next_u32() % 11) as usize];
                put32(c, ME + R_SPIN, spin.to_bits());
                for i in 0..8u32 {
                    put32(c, FX_RAND + 4 * i, r.next_u32());
                }
                c.f[12] = r.f32(100.0);
                c.g[A0][0] = sx(ME);
                c.g[A1][0] = sx(INFO);
                c.g[A2][0] = (seed % 2) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
