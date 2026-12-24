//! `misc_9` (misc), native (cluster n32, list `list-n32-misc-misc-9`):
//! `Rider_BounceOffWall`.
//!
//! The rider is the typed `Rider` (`read_rider`/`with_rider`); the collision object, wall hit,
//! surface table, handler and interface stay in guest RAM at their real layouts, reached through
//! the named offsets below. Calls into code that is
//! still register-level stay `gcall`s by address, and the rider's virtual methods are called by
//! the slot's `{ i16 delta; i32 fn }` entry with `this = object + delta`; the old body's stack
//! frame is a lowered scratch frame of the same size (`0xb0`) so `Rider_Translate` sees the same
//! vector pointer. Floats: the VU0 vector arithmetic (subtracts, broadcast scales, adds, the
//! four-lane dot products and `sqrt` lengths) goes through [`VuF32`] lane by lane in the old
//! instruction order; FPU arithmetic (surface grip, soft rebound, launch scaling, impact
//! accumulation) goes through [`FpuF32`] in the old operation order. The `.lit4` constants are
//! read through `gp` as the old body does.
//!
//! Tick rate (`ssx3_game_base::tick`): the slow-hit gain to `rider + 0x3f4` is a per-60-Hz-tick
//! amount, scaled by `60 / rate` off 60 (unchanged at 60). Not reproduced on purpose: cycle
//! charges, guest stack frames and saved registers (apart from keeping the lowered scratch frame
//! on an unwind), VU0 register/accumulator/Q leftovers, FPU scratch leftovers and stale argument
//! registers of callees that ignore them. Kernel services: none. No function is held out of
//! `TYPED`.

use crate::abi::{arg, farg};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, RA, SP};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{WIPEOUT_MOTION, read_wipeout_motion};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `int Rider_GetSubState(Rider*)`.
const GET_SUB_STATE: u32 = 0x0011_fee8;
/// `int Rider_GetMainState(Rider*)`.
const GET_MAIN_STATE: u32 = 0x0011_fe98;
/// `void Rider_SetSubState(Rider*, int state)`.
const SET_SUB_STATE: u32 = 0x0011_fec8;
/// `void Rider_PlayBumpAnim(Rider*, void* info, int flag)`.
const PLAY_BUMP_ANIM: u32 = 0x0010_8388;
/// `void Rider_Translate(Rider*, sVec4 offset)`.
const TRANSLATE: u32 = 0x0010_6538;
/// `void Rider_DeflectAlongWall(Rider*, WallHit*)`.
const DEFLECT_ALONG_WALL: u32 = 0x0010_65b0;
/// `void Rider_BuildWorldMatrix(Rider*)`.
const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
/// `void Rider_BankTrickBoost(Rider*, int, int, int, WallHit*, float)` (the hit is in `t0`).
const BANK_TRICK_BOOST: u32 = 0x0010_e910;
/// `void RiderMetrix_InterruptTrick(RiderMetrix*, bool switched, int arg)`.
const INTERRUPT_TRICK: u32 = 0x0011_9e38;
/// `void AirPredictor_Prime(AirPredictor*, sVec4* pos, sVec4* vel, float arg)`.
const AIR_PREDICTOR_PRIME: u32 = 0x0011_35b8;
/// `void Rider_HandleImpact(Rider*, void* info, int material)`.
const HANDLE_IMPACT: u32 = 0x0010_5d98;
/// `int AnimController_GetLayerAnimEntry(AnimController*, int layer)`.
const ANIM_CURRENT: u32 = 0x0031_1ae8;
/// `int AnimController_GetLayerAnimId(AnimController*, int layer)`.
const ANIM_STATE: u32 = 0x0031_2aa0;
/// `float AnimController_GetLayerProgress(AnimController*, int layer)` (f0).
const ANIM_BLEND: u32 = 0x0031_2ab0;
/// `void AnimController_PlayAnim(AnimController*, int id, int layer, float speed)`.
const ANIM_PLAY: u32 = 0x0031_28e8;

// --- Guest data and named offsets. -------------------------------------------------------------

/// `gp`-relative `.lit4` constants (addresses are `gp - offset`).
const GP_PUSH_SCALE: u32 = 0x7f30; // 1.1
const GP_REBOUND_MIN: u32 = 0x7f2c; // 55.555557
const GP_REBOUND_MAX: u32 = 0x7f28; // 1388.8889
const GP_SLOW_SPEED: u32 = 0x7f24; // 833.3334
const GP_MIN_NORMAL_Z: u32 = 0x7f20; // 0.2
const GP_LAUNCH_FACING: u32 = 0x7f1c; // 0.3
const GP_LAUNCH_MIN_OUT: u32 = 0x7f18; // 277.77777
const GP_LAUNCH_SPEED_ADD: u32 = 0x7f14; // 555.55554
const GP_LAUNCH_SPEED_MIN: u32 = 0x7f10; // 27.777779
const GP_BAIL_BLEND: u32 = 0x7f0c; // 0.2

/// The rider's interface subobject (vtable pointer first), reached through calls.
const RIDER_IFACE: u32 = 0x6c0;

/// `WallHit` fields.
const HIT_NORMAL: u32 = 0x10;
const HIT_NORMAL_Z: u32 = 0x18;
const HIT_VEL: u32 = 0x20;
const HIT_MATERIAL: u32 = 0x4c;
const HIT_SURFACE: u32 = 0x5c;

/// `CollObj` and its handle.
const HANDLE_VTABLE: u32 = 0xc;
const OBJ_HANDLE: u32 = 0xc;
const OBJ_SURFACES: u32 = 0x88;
const HANDLE_PUSH_SLOT: u32 = 0x70;

/// Surface table entries: `0x10` header, then `12`-byte entries with bounce and grip.
const SURFACE_BASE: u32 = 0x10;
const SURFACE_STRIDE: u32 = 12;
const SURFACE_GRIP: u32 = 0x4;

/// Vtable slots (`{ i16 delta; i32 fn }`).
const IFACE_VIBRATION_BUMP: u32 = 0x88;
const IFACE_GET_POSITION: u32 = 0x28;
const IFACE_GET_VELOCITY: u32 = 0x10;

/// Animation/state ids and frame constants.
const SUB_STATE_NO_BOUNCE: u32 = 9;
const MAIN_STATE_RIDING: u32 = 1;
const MAIN_STATE_AIR: u32 = 2;
const MAIN_STATE_GROUND: u32 = 0;
const ANIM_LAYER: u32 = 2;
const ANIM_ID_9: u32 = 9;
const ANIM_ID_2: u32 = 2;
const ANIM_ID_0B: u32 = 0xb;
const BAIL_ANIM: u32 = 0x10c;
const SUB_STATE_BAIL: u32 = 0xd;
const SUB_STATE_5: u32 = 5;
const PLAY_BUMP_FLAG: u32 = 1;
const PLAY_LAYER: u32 = 1;

/// Old frame size (`addiu sp, sp, -0xb0`).
const FRAME_SIZE: u32 = 0xb0;

/// Float constants the old body keeps in registers.
const HALF: u32 = 0x3f00_0000; // 0.5
const TWO_AND_HALF: u32 = 0x4020_0000; // 2.5
const SOFT_HUNDRED: u32 = 0x42c8_0000; // 100.0
const NEG_ONE: u32 = 0xbf80_0000; // -1.0

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn gp_f(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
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

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vf5 = vf4 * broadcast(s)` (the old `mfc1`/`qmtc2`/`vmul` scale).
fn vscale(v: V4, s: FpuF32) -> V4 {
    let k = VuF32(s.0);
    [v[0] * k, v[1] * k, v[2] * k, v[3] * k]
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

/// Run `f` in the old body's `0xb0`-byte frame; restored on normal completion and left lowered
/// when `f` unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(FRAME_SIZE);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

fn rider_velocity(c: &mut Cpu, rider: u32) -> V4 {
    read_rider(c, rider, |r| lanes(r.velocity))
}

/// `n . (hit.vel - rider.vel)` through the VU subtract and dot product.
fn closing_speed(c: &mut Cpu, rider: u32, hit: u32) -> FpuF32 {
    let normal = rdq(c, hit.wrapping_add(HIT_NORMAL));
    let diff = vsub(rdq(c, hit.wrapping_add(HIT_VEL)), rider_velocity(c, rider));
    FpuF32(vdot(normal, diff).0)
}

/// A vtable call at byte slot `off`: `{ i16 delta; i32 fn }` in the table at `vt`, called with
/// `this = object + delta`.
fn vcall(c: &mut Cpu, this: u32, vt: u32, off: u32) -> R<u32> {
    let at = vt.wrapping_add(off);
    let delta = c.lh(at) as u32;
    let f = c.lw(at.wrapping_add(4)) as u32;
    gcall(c, f, [this.wrapping_add(delta)])
}

/// An amount per 60 Hz tick as the amount per tick at the game's rate (`x * 60 / rate`); the
/// value itself at 60.
fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

// --- Launch off the wall. ----------------------------------------------------------------------

/// The launch branch of `Rider_BounceOffWall`: keep the along-wall velocity rescaled to
/// `(speed + 555.6) / 2 / max(speed, 27.8)`, push out at `max(rebound - vn, 277.8)`, bump the
/// interface, restart the bail animation (clearing `mSurfaceType`) unless the bail animation is
/// already playing early, then prime the air predictor with the interface's position/velocity.
fn launch_off_wall(c: &mut Cpu, rider: u32, hit: u32, bounce: FpuF32, vn: FpuF32) -> R<()> {
    let normal = rdq(c, hit.wrapping_add(HIT_NORMAL));
    let diff = vsub(rider_velocity(c, rider), rdq(c, hit.wrapping_add(HIT_VEL)));
    let out = bounce - vn;
    let min_out = gp_f(c, GP_LAUNCH_MIN_OUT);
    let w = vadd(diff, vscale(normal, vn));
    let along_speed = FpuF32(vlength(w).0);
    let out_max = if min_out.lt(out) { out } else { min_out };
    let add = gp_f(c, GP_LAUNCH_SPEED_ADD);
    let min_speed = gp_f(c, GP_LAUNCH_SPEED_MIN);
    let half = (along_speed + add) * FpuF32(HALF);
    let scale = if along_speed.le(min_speed) {
        half.div(min_speed)
    } else {
        half.div(along_speed)
    };
    let new_vel = vadd(vscale(w, scale), vscale(normal, out_max));
    c.f[12] = vn.0;
    let vt = rd32(c, rider.wrapping_add(RIDER_IFACE));
    with_rider(c, rider, |r| r.velocity = floats(new_vel));
    vcall(c, rider, vt, IFACE_VIBRATION_BUMP)?;

    let anim_id = read_rider(c, rider, |r| r.rider_anim);
    let anim_state = gcall(c, ANIM_STATE, [anim_id, ANIM_LAYER])?;
    let restart = if anim_state != BAIL_ANIM {
        true
    } else {
        let anim_id = read_rider(c, rider, |r| r.rider_anim);
        gcall(c, ANIM_BLEND, [anim_id, ANIM_LAYER])?;
        let blend = FpuF32(c.f[0]);
        let limit = gp_f(c, GP_BAIL_BLEND);
        limit.lt(blend)
    };
    if restart {
        with_rider(c, rider, |r| r.surface_type = 0);
        c.f[12] = along_speed.0;
        gcall(c, BANK_TRICK_BOOST, [rider, 0, 0, 0, hit])?;
        let (natural, stance, metrix) = read_rider(c, rider, |r| {
            (r.is_goofy_stance as u32, r.is_riding_fakie as u32, r.metrix)
        });
        let switched = ((stance ^ natural) != 0) as u32;
        gcall(c, INTERRUPT_TRICK, [metrix, switched, 0])?;
        gcall(c, SET_SUB_STATE, [rider, SUB_STATE_BAIL])?;
        gcall(c, SET_SUB_STATE, [rider, SUB_STATE_5])?;
        let anim_id = read_rider(c, rider, |r| r.rider_anim);
        c.f[12] = NEG_ONE;
        gcall(c, ANIM_PLAY, [anim_id, BAIL_ANIM, PLAY_LAYER])?;
    }

    let iface = rider.wrapping_add(RIDER_IFACE);
    let vt = rd32(c, rider.wrapping_add(RIDER_IFACE));
    let pos = vcall(c, iface, vt, IFACE_GET_POSITION)?;
    let vt = rd32(c, rider.wrapping_add(RIDER_IFACE));
    let vel = vcall(c, iface, vt, IFACE_GET_VELOCITY)?;
    let (prime, predictor) = read_rider(c, rider, |r| {
        (FpuF32::from_f32(r.terminal_velocity), r.air_predictor)
    });
    c.f[12] = prime.0;
    gcall(c, AIR_PREDICTOR_PRIME, [predictor, pos, vel])?;
    Ok(())
}

// --- Rider_BounceOffWall (0x001057b8). ---------------------------------------------------------

/// `void Rider_BounceOffWall(Rider* rider, CollObj* obj, void* info, WallHit* hit, float depth)`
/// (0x1057b8): the rider's response to a wall hit. Nothing in sub state 9; a surface without
/// bounce only plays the bump animation. Otherwise the closing speed `vn` gives either a push
/// out of a solid wall (rebound `vn + clamp(grip * vn)`) or a soft rebound; slow hits feed the
/// impact accumulator; in main state 1 with a cruising animation and the board facing the wall,
/// the rider launches off it into the air; else the rebound is added along the normal and
/// `Rider_HandleImpact` runs.
pub fn rider_bounce_off_wall(
    c: &mut Cpu,
    rider: u32,
    obj: u32,
    info: u32,
    hit: u32,
    depth: FpuF32,
) -> R<()> {
    with_frame(c, |c, frame| {
        let sub_state = gcall(c, GET_SUB_STATE, [rider])?;
        if sub_state == SUB_STATE_NO_BOUNCE {
            return Ok(());
        }
        let surf = rd32(c, hit.wrapping_add(HIT_SURFACE));
        let surfaces = rd32(c, obj.wrapping_add(OBJ_SURFACES));
        let entry = surfaces
            .wrapping_add(surf.wrapping_mul(SURFACE_STRIDE))
            .wrapping_add(SURFACE_BASE);
        c.f[12] = 0;
        let raw = rdf(c, entry.wrapping_add(SURFACE_GRIP));
        let grip = if FpuF32::ZERO.le(raw) {
            raw.min(FpuF32::ONE)
        } else {
            FpuF32::ZERO
        };
        let bounce0 = rdf(c, entry);
        if bounce0.eq_s(FpuF32::ZERO) {
            gcall(c, PLAY_BUMP_ANIM, [rider, info, PLAY_BUMP_FLAG])?;
            return Ok(());
        }

        let dot = closing_speed(c, rider, hit);
        let mut vn = if FpuF32::ZERO.le(dot) {
            dot
        } else {
            FpuF32::ZERO
        };
        let handle = rd32(c, obj.wrapping_add(OBJ_HANDLE));
        let solid = if handle == 0 {
            true
        } else {
            let vt = rd32(c, handle.wrapping_add(HANDLE_VTABLE));
            vcall(c, handle, vt, HANDLE_PUSH_SLOT)? != 0
        };
        let bounce;
        if solid {
            let scale = gp_f(c, GP_PUSH_SCALE);
            let push = depth * scale;
            let normal = rdq(c, hit.wrapping_add(HIT_NORMAL));
            wrq(c, frame, vscale(normal, push));
            gcall(c, TRANSLATE, [rider, frame])?;
            if vn.lt(FpuF32::ZERO) {
                vn = FpuF32::ZERO;
            }
            let rebound = grip * vn;
            let lo = gp_f(c, GP_REBOUND_MIN);
            let hi = gp_f(c, GP_REBOUND_MAX);
            let clamped = if lo.le(rebound) { rebound.min(hi) } else { lo };
            bounce = vn + clamped;
            let state = gcall(c, GET_MAIN_STATE, [rider])?;
            if state == MAIN_STATE_GROUND {
                gcall(c, DEFLECT_ALONG_WALL, [rider, hit])?;
            }
            gcall(c, BUILD_WORLD_MATRIX, [rider])?;
        } else {
            let hundred = FpuF32(SOFT_HUNDRED);
            let one = FpuF32::ONE;
            let q = hundred.div(bounce0);
            let slip = one - grip;
            let q = q + one;
            let k = one.div(q);
            let b = vn * k;
            let cterm = slip * k;
            let d = (b * b - cterm).max(FpuF32::ZERO).sqrt();
            bounce = d - b;
        }

        let facing = FpuF32(
            vdot(
                read_rider(c, rider, |r| lanes(r.rider_root[2])),
                rdq(c, hit.wrapping_add(HIT_NORMAL)),
            )
            .0,
        );
        let state = gcall(c, GET_MAIN_STATE, [rider])?;
        let slow_hit_state = if state == MAIN_STATE_RIDING {
            true
        } else {
            let state2 = gcall(c, GET_MAIN_STATE, [rider])?;
            if state2 != MAIN_STATE_AIR {
                false
            } else {
                let handler = read_rider(c, rider, |r| r.rider_handler);
                read_wipeout_motion(c, handler.wrapping_add(WIPEOUT_MOTION), |m| {
                    m.wipeout_motion_state
                }) == 1
            }
        };
        if slow_hit_state {
            let limit = gp_f(c, GP_SLOW_SPEED);
            let speed = FpuF32(vlength(rider_velocity(c, rider)).0);
            if speed.lt(limit) {
                let nz = rdf(c, hit.wrapping_add(HIT_NORMAL_Z));
                let floor = gp_f(c, GP_MIN_NORMAL_Z);
                let steep = floor.le(nz);
                let old = FpuF32::from_f32(read_rider(c, rider, |r| r.impact_accum2));
                let weight = FpuF32(TWO_AND_HALF) - facing;
                let add = if steep { weight * nz } else { weight * floor };
                let add = if tick::rate(c) != 60 {
                    rate_step_60(c, add)
                } else {
                    add
                };
                with_rider(c, rider, |r| r.impact_accum2 = (old + add).to_f32());
            }
        }

        let anim_id = read_rider(c, rider, |r| r.rider_anim);
        let anim = gcall(c, ANIM_CURRENT, [anim_id, ANIM_LAYER])?;
        let launch_state = gcall(c, GET_MAIN_STATE, [rider])?;
        let launch = if launch_state == MAIN_STATE_RIDING {
            let cruising = anim == ANIM_ID_9
                || anim == ANIM_ID_2
                || anim == ANIM_ID_0B
                || anim == launch_state;
            if cruising {
                let threshold = gp_f(c, GP_LAUNCH_FACING);
                threshold.lt(facing)
            } else {
                false
            }
        } else {
            false
        };
        if launch {
            launch_off_wall(c, rider, hit, bounce, vn)?;
        } else {
            let normal = rdq(c, hit.wrapping_add(HIT_NORMAL));
            let vel = vadd(rider_velocity(c, rider), vscale(normal, bounce));
            with_rider(c, rider, |r| r.velocity = floats(vel));
            let material = rd32(c, hit.wrapping_add(HIT_MATERIAL));
            gcall(c, HANDLE_IMPACT, [rider, info, material])?;
        }
        Ok(())
    })
}

// --- Register adapter. -------------------------------------------------------------------------

fn a_rider_bounce_off_wall(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg(c, 0);
    let obj = arg(c, 1);
    let info = arg(c, 2);
    let hit = arg(c, 3);
    let depth = farg(c, 0);
    if rider_bounce_off_wall(c, rider, obj, info, hit, depth).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0010_57b8, a_rider_bounce_off_wall, "Rider_BounceOffWall")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;

    /// Rider offsets the fixtures write raw (the layout the old body reads).
    const RIDER_FACING: u32 = 0x180;
    const RIDER_VEL: u32 = 0x1e0;
    const RIDER_AIR_PRIME_ARG: u32 = 0x2e4;
    const RIDER_STANCE: u32 = 0x320;
    const RIDER_NATURAL_STANCE: u32 = 0x324;
    const RIDER_IMPACT_ACCUM: u32 = 0x3f4;
    const RIDER_SURFACE_TYPE: u32 = 0x438;
    const RIDER_HANDLER: u32 = 0x77c;
    const RIDER_ANIM: u32 = 0x784;
    const RIDER_AIR_PREDICTOR: u32 = 0x788;
    const RIDER_METRIX: u32 = 0x790;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, put_vec, put_words};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_9`).
    const GATE: u32 = DATA + 0x4990;
    const MAGIC: u32 = 0x5e32_002a;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const SUB_NEXT: u32 = FIX + 0x10;
    const MAIN_NEXT: u32 = FIX + 0x14;
    const ANIM_CUR: u32 = FIX + 0x18;
    const ANIM_STATE_WORD: u32 = FIX + 0x1c;
    const ANIM_BLEND_WORD: u32 = FIX + 0x20;
    const JOURNAL: u32 = FIX + 0x30;
    const SUB_QUEUE: u32 = FIX + 0x80;
    const MAIN_QUEUE: u32 = FIX + 0xa0;

    const FIX_IFACE_VT: u32 = FIX + 0x0800;
    const FIX_HANDLER: u32 = FIX + 0x0c00;
    const FIX_RIDER: u32 = FIX + 0x1000;
    const FIX_METRIX: u32 = FIX + 0x2000;
    const FIX_OBJ: u32 = FIX + 0x3000;
    const FIX_HIT: u32 = FIX + 0x3400;
    const FIX_SURFACES: u32 = FIX + 0x3800;
    const FIX_HANDLE: u32 = FIX + 0x3c00;
    const FIX_HANDLE_VT: u32 = FIX + 0x3d00;
    const FIX_INFO: u32 = FIX + 0x5000;
    const FIX_ANIM: u32 = FIX + 0x6000;
    const FIX_PRED: u32 = FIX + 0x7000;

    const ENTRY: u32 = 0x0010_57b8;
    const RETURNS_ZERO: u32 = 0x0014_06c0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_f32(c: &mut Cpu, a: u32, v: f32) {
        c.bus.write32(a, v.to_bits());
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn finish(c: &mut Cpu) {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn next_answer(c: &mut Cpu, cursor: u32, queue: u32) -> u32 {
        let n = c.bus.read32(cursor);
        c.bus.write32(cursor, n.wrapping_add(1));
        c.bus.read32(queue + 4 * n.min(7))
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

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_sub_state s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let v = next_answer(c, SUB_NEXT, SUB_QUEUE);
            answer(c, v);
        };
        fake_get_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let v = next_answer(c, MAIN_NEXT, MAIN_QUEUE);
            answer(c, v);
        };
        fake_set_sub_state s00 OVERRIDE_0011FEC8 f_0011fec8__generated |c| {
            finish(c);
        };
        fake_play_bump_anim s00 OVERRIDE_00108388 f_00108388__generated |c| {
            finish(c);
        };
        fake_translate s00 OVERRIDE_00106538 f_00106538__generated |c| {
            finish(c);
        };
        fake_deflect s00 OVERRIDE_001065B0 f_001065b0__generated |c| {
            finish(c);
        };
        fake_build_world_matrix s00 OVERRIDE_0011E098 f_0011e098__generated |c| {
            finish(c);
        };
        fake_bank_trick_boost s00 OVERRIDE_0010E910 f_0010e910__generated |c| {
            let vals = [
                c.g[A0][0] as u32,
                c.g[A1][0] as u32,
                c.g[A2][0] as u32,
                c.g[A3][0] as u32,
                c.g[T0][0] as u32,
                c.f[12],
            ];
            for (i, v) in vals.iter().enumerate() {
                c.bus.write32(JOURNAL + 4 * i as u32, *v);
            }
            finish(c);
        };
        fake_interrupt_trick s00 OVERRIDE_00119E38 f_00119e38__generated |c| {
            finish(c);
        };
        fake_air_predictor_prime s00 OVERRIDE_001135B8 f_001135b8__generated |c| {
            finish(c);
        };
        fake_handle_impact s00 OVERRIDE_00105D98 f_00105d98__generated |c| {
            finish(c);
        };
        fake_anim_current s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            let v = c.bus.read32(ANIM_CUR);
            answer(c, v);
        };
        fake_anim_state s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| {
            let v = c.bus.read32(ANIM_STATE_WORD);
            answer(c, v);
        };
        fake_anim_blend s10 OVERRIDE_00312AB0 f_00312ab0__generated |c| {
            c.f[0] = c.bus.read32(ANIM_BLEND_WORD);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_anim_play s10 OVERRIDE_003128E8 f_003128e8__generated |c| {
            finish(c);
        };
    }

    fn old_bounce(c: &mut Cpu) {
        ssx3_ee::s00::f_001057b8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_bounce(c: &mut Cpu) {
        a_rider_bounce_off_wall(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Boundary test against the generated old body.
    ///
    /// Branches reached: sub state 9 early return; bounceless surface (bump animation) and
    /// bouncing surfaces; grip raw below 0, in [0, 1], above 1 and 0; closing speed toward the
    /// wall (positive `vn`) and away (`vn = 0`); null handle, solid handle (push slot non-zero)
    /// and soft handle (slot returns 0); push-out on ground (main state 0: `DeflectAlongWall`)
    /// and off ground; the rebound clamp below, inside and above [55.6, 1388.9]; soft rebound
    /// with a positive discriminant and with `max(..., 0) = 0`; facing above and below 0.3;
    /// slow-hit main state 1, main state 2 with handler mode 1 and 0, and other states; slow-hit
    /// speed below and above 833.3; normal z steep and flat; launch test main state 1 or not,
    /// cruising animations 9 / 2 / 0xb / 1 and other, facing above and below 0.3; launch
    /// with the bail animation already playing early (no restart), already playing late
    /// (restart) and another animation (restart); launch speed below and above 27.8; launch
    /// outward speed below and above 277.8; stance/natural stance equal and different; the plain
    /// rebound path with `Rider_HandleImpact`.
    ///
    /// Not reached: the `vn < 0` clamp inside the push-out is dead here because `vn` was already
    /// clamped to non-negative values at entry; the tick-rate scaling branch is not taken at the
    /// 60 Hz boundary rate.
    #[test]
    fn rider_bounce_off_wall_boundary() {
        fakes::boundary(old_bounce, new_bounce, 384, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
            c.pc = ENTRY;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.bus.write64(RESULT, 0);
            arm(c);

            // .lit4 constants at gp-0x7f30 .. gp-0x7f0c.
            put_words(
                c,
                GAME_GP - GP_PUSH_SCALE,
                &[
                    0x3f8c_cccd, // 1.1
                    0x425e_38e4, // 55.555557
                    0x44ad_9c72, // 1388.8889
                    0x4450_5556, // 833.3334
                    0x3e4c_cccd, // 0.2
                    0x3e99_999a, // 0.3
                    0x438a_e38e, // 277.77777
                    0x440a_e38e, // 555.55554
                    0x41de_38e4, // 27.777779
                    0x3e4c_cccd, // 0.2
                ],
            );

            let mode = seed % 16;
            let var = (seed / 16) % 8;
            let (
                sub9,
                no_bounce,
                handle_kind,
                push_state,
                slow_first,
                slow_second,
                handler_mode,
                launch_state,
                anim_cur,
                facing_true,
                anim_state,
                blend_late,
            ): (
                bool,
                bool,
                u32,
                u32,
                u32,
                u32,
                u32,
                u32,
                u32,
                bool,
                u32,
                bool,
            ) = match mode {
                0 => (true, false, 0, 0, 1, 0, 0, 0, 0, false, 0, false),
                1 => (false, true, 0, 0, 1, 0, 0, 1, 0, false, 0, false),
                2 => (false, false, 0, 0, 1, 0, 0, 1, 9, true, 0x10b, false),
                3 => (false, false, 1, 1, 1, 0, 0, 1, 2, false, 0x10b, false),
                4 => (false, false, 2, 0, 2, 2, 1, 3, 9, false, 0x10b, false),
                5 => (false, false, 2, 0, 2, 3, 0, 1, 0xb, true, 0x10c, true),
                6 => (false, false, 0, 0, 2, 2, 0, 1, 1, true, 0x10c, false),
                7 => (false, false, 1, 1, 3, 0, 0, 2, 2, false, 0x10b, false),
                8 => (false, false, 0, 1, 1, 0, 0, 1, 5, true, 0x10b, false),
                9 => (false, false, 2, 0, 1, 0, 0, 1, 9, true, 0x10c, true),
                10 => (false, false, 1, 0, 1, 0, 0, 1, 9, false, 0x10b, false),
                11 => (false, false, 0, 1, 2, 2, 1, 1, 2, true, 0x10b, false),
                12 => (false, false, 2, 0, 1, 0, 0, 1, 0xb, true, 0x10c, false),
                13 => (false, false, 0, 0, 1, 0, 0, 1, 9, true, 0x10c, true),
                14 => (false, true, 1, 1, 1, 0, 0, 1, 9, true, 0x10b, false),
                _ => (false, false, 1, 1, 1, 0, 0, 1, 1, true, 0x10b, false),
            };

            let solid = handle_kind != 2;
            let mut main_q = [0u32; 8];
            let mut n = 0usize;
            if solid {
                main_q[n] = push_state;
                n += 1;
            }
            main_q[n] = slow_first;
            n += 1;
            if slow_first != 1 {
                main_q[n] = slow_second;
                n += 1;
            }
            main_q[n] = launch_state;
            let mut sub_q = [9u32; 8];
            sub_q[0] = if sub9 {
                9
            } else {
                [0u32, 1, 2, 5][((seed / 16) as usize) % 4]
            };
            put_words(c, SUB_QUEUE, &sub_q);
            put_words(c, MAIN_QUEUE, &main_q);
            put32(c, SUB_NEXT, 0);
            put32(c, MAIN_NEXT, 0);
            put32(c, ANIM_CUR, anim_cur);
            put32(c, ANIM_STATE_WORD, anim_state);
            put_f32(c, ANIM_BLEND_WORD, if blend_late { 0.5 } else { 0.1 });
            for i in 0..6u32 {
                put32(c, JOURNAL + 4 * i, 0);
            }

            let one = 1.0f32.to_bits();
            let minus_one = (-1.0f32).to_bits();
            let nx = if var & 1 == 0 { one } else { minus_one };
            let ny = if var & 2 == 0 { one } else { minus_one };
            let nz = if var & 2 == 0 { one } else { minus_one };
            let nw = if var & 4 == 0 { one } else { minus_one };
            put_vec(c, FIX_HIT + HIT_NORMAL, [nx, ny, nz, nw]);
            put_vec(c, FIX_HIT + HIT_VEL, [0, 0, 0, 0]);
            put32(c, FIX_HIT + HIT_SURFACE, var % 4);
            put32(c, FIX_HIT + HIT_MATERIAL, r.next_u32());

            let bounce = if no_bounce {
                0.0f32
            } else {
                [80.0f32, 500.0, 2000.0, 100.0, 400.0, 1000.0, 300.0, 700.0][var as usize]
            };
            let grip_raw = match (var + mode) % 4 {
                0 => -0.5f32,
                1 => 0.5,
                2 => 1.5,
                _ => 0.0,
            };
            for i in 0..4u32 {
                let e = FIX_SURFACES + SURFACE_BASE + SURFACE_STRIDE * i;
                put_f32(c, e, bounce);
                put_f32(c, e + SURFACE_GRIP, grip_raw);
            }
            put32(c, FIX_OBJ + OBJ_SURFACES, FIX_SURFACES);
            put32(
                c,
                FIX_OBJ + OBJ_HANDLE,
                if handle_kind == 0 { 0 } else { FIX_HANDLE },
            );
            let hdelta = ((((r.next_u32() % 9) as i32) - 4) * 4) as i16;
            c.bus
                .write16(FIX_HANDLE_VT + HANDLE_PUSH_SLOT, hdelta as u16);
            put32(
                c,
                FIX_HANDLE_VT + HANDLE_PUSH_SLOT + 4,
                if handle_kind == 1 {
                    fakes::FAKE + 0x80
                } else {
                    RETURNS_ZERO
                },
            );
            put32(c, FIX_HANDLE + HANDLE_VTABLE, FIX_HANDLE_VT);

            let facing_vec = if facing_true {
                [nx, ny, nz, nw]
            } else {
                [0, 0, 0, 0]
            };
            put_vec(c, FIX_RIDER + RIDER_FACING, facing_vec);
            let vx = [10.0f32, 300.0, 1200.0, 500.0, 60.0, 900.0, 20.0, 1500.0][var as usize];
            put_vec(c, FIX_RIDER + RIDER_VEL, [vx.to_bits(), 0, 0, 0]);
            put32(c, FIX_RIDER + RIDER_AIR_PRIME_ARG, r.f32(5.0));
            put32(c, FIX_RIDER + RIDER_STANCE, var & 1);
            put32(c, FIX_RIDER + RIDER_NATURAL_STANCE, (var >> 1) & 1);
            put_f32(c, FIX_RIDER + RIDER_IMPACT_ACCUM, 10.0 + var as f32);
            put32(c, FIX_RIDER + RIDER_SURFACE_TYPE, r.next_u32() | 1);
            put32(c, FIX_RIDER + RIDER_IFACE, FIX_IFACE_VT);
            put32(c, FIX_RIDER + RIDER_HANDLER, FIX_HANDLER);
            put32(c, FIX_HANDLER + WIPEOUT_MOTION, handler_mode);
            put32(c, FIX_RIDER + RIDER_ANIM, FIX_ANIM + 0x20 * (var % 4));
            put32(c, FIX_RIDER + RIDER_AIR_PREDICTOR, FIX_PRED);
            put32(c, FIX_RIDER + RIDER_METRIX, FIX_METRIX);

            for (i, off) in [IFACE_VIBRATION_BUMP, IFACE_GET_POSITION, IFACE_GET_VELOCITY]
                .into_iter()
                .enumerate()
            {
                let delta = ((((r.next_u32() % 9) as i32) - 4) * 4) as i16;
                c.bus.write16(FIX_IFACE_VT + off, delta as u16);
                put32(c, FIX_IFACE_VT + off + 4, fakes::FAKE + 0x10 * i as u32);
            }

            c.g[A0][0] = FIX_RIDER as u64;
            c.g[A1][0] = FIX_OBJ as u64;
            c.g[A2][0] = FIX_INFO as u64;
            c.g[A3][0] = FIX_HIT as u64;
            c.f[12] = if var % 4 == 3 {
                r.edge_f32()
            } else {
                r.f32(20.0)
            };
        });
    }
}
