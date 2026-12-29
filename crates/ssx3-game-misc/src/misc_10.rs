//! `misc_10` (misc), native (cluster n32, list `list-n32-misc-misc-10`):
//! `Rider_HandleImpact`, `ComputerActorRider_PlanAirTricks` and
//! `WorldObjFactory_AnimObject`.
//!
//! The rider is the typed `Rider` (`read_rider`/`with_rider`, but for the interface vtable pointer
//! at `+0x6c0`). Other guest objects stay in guest RAM at their real layouts through named offsets:
//! the impact info (`pos`, `normal`, `speed`), the handler's hit fields,
//! the global surface table (`gp - 0x848` -> world -> game -> surfaces), the ComputerActorRider
//! trick fields (`+0xe0c..+0xe3f`), the static anim-object defaults (`0x004f_b498`, guard
//! `gp + 0x24e8`), the parameter-kind table (`0x0044_5f48`), the object directory and the world's
//! default object. Calls into code that is still register-level are `gcall`s / whole-register
//! `call_full`s by address, so the call logs match the old bodies'. `WorldObjFactory_AnimObject`
//! keeps the old `EA_MemCopy` call into a lent block (`scratch::lend`), but its destination is
//! never read back: the 11-word parameter block comes from the defaults source in guest RAM and
//! the script arguments, and the block is filled by typed code into a buffer lent to
//! `WorldObjFactory_AttachModifier` / the anim-object constructor (and the buffer stays live
//! across both calls, as in the old frame).
//!
//! Floats: the impact dot products and vector arithmetic use [`VuF32`] lane by lane in the old VU0
//! instruction order; the impact/acceleration arithmetic uses [`FpuF32`] in the old operation
//! order (including the per-tick gain scaling through `ssx3_game_base::tick::rate`). The `1/60`
//! tick rate check is the same as the old hand-written body.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the lent parameter blocks handed to the factory callees),
//! VU0/FPU register leftovers, stale argument registers for callees that ignore them, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), and the static-default trailing stack tag byte. Kernel services: none. No
//! function is held out of `TYPED`.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{
    WIPEOUT_CONTROL, WIPEOUT_MOTION, read_wipeout_motion, with_wipeout_control,
};
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_computer_fields, with_computer_fields};
use ssx3_game_base::race::{GameModule, read_rider, read_surf_prop, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::world::find_instance;
use ssx3_game_base::wscript_state::wscript_inst;
use std::ops::Neg;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions called by address. --------------------------------------------------------

/// `Rider_GetSubState` (`0x0011_fee8`) / `Rider_GetMainState` (`0x0011_fe98`).
const RIDER_GET_SUB_STATE: u32 = 0x0011_fee8;
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
/// `Rider_CheckResetPath` (`0x0011_6120`).
const RIDER_CHECK_RESET_PATH: u32 = 0x0011_6120;
/// `AirPredictor_Prime` (`0x0011_35b8`).
const AIR_PREDICTOR_PRIME: u32 = 0x0011_35b8;
/// `AnimController_GetLayerAnimEntry` (`0x0031_1ae8`, through the table).
const ANIM_LAYER_ANIM_ENTRY: u32 = 0x0031_1ae8;
/// `Rand_NextGame` (`0x0031_7810`, through the table).
const RAND_NEXT_GAME: u32 = 0x0031_7810;
/// `Rider_StartWipeout` (`0x0010_eb30`) / `Rider_PlayBumpAnim` (`0x0010_8388`).
const RIDER_START_WIPEOUT: u32 = 0x0010_eb30;
const RIDER_PLAY_BUMP_ANIM: u32 = 0x0010_8388;
/// `ComputerActorRider_RollSkipTricks` (`0x0010_c1d0`).
const ROLL_SKIP_TRICKS: u32 = 0x0010_c1d0;
/// `EA_MemCopy` (`0x003e_6574`).
#[cfg(test)]
const MEM_COPY: u32 = 0x003e_6574;
/// `WorldObjFactory_AttachModifier` / `checkActiveNode` (`0x002f_ae38`).
const ATTACH_MODIFIER: u32 = 0x002f_ae38;
/// `EA_MemAllocNamed` (`0x0031_7d70`) and the anim-object constructor (`0x0034_1aa0`).
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const ANIM_OBJECT_CTOR: u32 = 0x0034_1aa0;

// --- Guest data and named offsets. -------------------------------------------------------------

/// Impact info fields: contact point, normal, impact speed.
const INFO_POS: u32 = 0x0;
const INFO_NORMAL: u32 = 0x20;
const INFO_NORMAL_Z: u32 = 0x28;
const INFO_SPEED: u32 = 0x30;

/// The rider's interface subobject (vtable pointer first), reached through calls.
const VTBL: u32 = 0x6c0;

/// Vtable slots (`{short delta; short; fn}`): `Rider_GetVelocity`, `Rider_GetPosition`,
/// `Rider_PulseRumble` (the old body's vibration bump).
const VT_GET_VELOCITY: u32 = 0x10;
const VT_GET_POSITION: u32 = 0x28;
const VT_VIBRATION_BUMP: u32 = 0x88;

/// Animation id meaning "no wipeout: just bump".
const NO_ANIM: u64 = 0x1b6;

/// gp-relative constants (`gp - off` unless noted).
const GP_SURFACE_WORLD: u32 = 0x848;
const WORLD_GAME: u32 = 0x84;
const SURFACE_STRIDE: u32 = 0xb0;
const SURFACE_FATAL: u32 = 0x44;
const GP_STEEP_NORMAL_Z: u32 = 0x7f08;
const GP_AIR_SIDE_SPEED: u32 = 0x7f04;
const GP_AIR_FRONT_SPEED: u32 = 0x7f00;
const GP_CLAMP_MIN: u32 = 0x7efc;
const GP_CLAMP_MAX: u32 = 0x7ef8;
const GP_GROUND_SIDE_SPEED: u32 = 0x7ef4;
const GP_GROUND_FRONT_SPEED: u32 = 0x7ef0;
/// `gp + 0x1b94`.
const GP_FAST_SPEED_POS: u32 = 0x1b94;

/// `1.0`.
const ONE_BITS: u32 = 0x3f80_0000;

/// Anim-object factory statics and layouts.
const WOFA_DEFAULTS_READY_GP: u32 = 0x24e8;
const WOFA_DEFAULTS: u32 = 0x004f_b498;
const WOFA_BLOCK_BYTES: u32 = 0x2c;
const WOFA_BLOCK_WORDS: usize = 11;
const WOFA_PARAM_KINDS: u32 = 0x0044_5f48;
const WOFA_OBJECT_NODE: u32 = 0xc;
const WOFA_RESULT: u32 = 0x004c_9098;
const WOFA_ANIM_OBJECT_SIZE: u32 = 0x6c;
const WOFA_ALLOC_TAG: u32 = 0x0048_96a8;
const WOFA_ALLOC_FLAGS: u32 = 0x2000_0000;
const SCRIPT_ARG_STRIDE: u32 = 0x10;
const SCRIPT_ARG_TYPE: u32 = 0xc;
const SCRIPT_KIND_FLOAT: u32 = 2;
const WOFA_LOOP_HEAD: u32 = 0x002f_bd80;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `gcall` whose result is the callee's whole 64-bit `v0`.
fn gcall64(c: &mut Cpu, target: u32, args: &[u32]) -> R<u64> {
    gcall(c, target, args)?;
    Ok(c.g[V0][0])
}

/// `addu` of a 32-bit address and a 32-bit offset, sign-extended.
fn addr_add(a: u32, b: u32) -> u32 {
    a.wrapping_add(b)
}

fn sx32(v: u32) -> u64 {
    sx(v)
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

/// The four-lane dot product the old VU0 bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x
/// plus lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// A gp-relative float constant at `gp - neg_off`.
fn gp_f32(c: &mut Cpu, neg_off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    FpuF32(rd32(c, gp.wrapping_sub(neg_off)))
}

/// A gp-relative float constant at `gp + off`.
fn gp_f32_pos(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    FpuF32(rd32(c, gp.wrapping_add(off)))
}

/// Apply a script argument list to an 11-word parameter block. The old loop has no explicit
/// bounds check; an out-of-range slot would write past its stack block, so the native body halts
/// with a message instead.
fn apply_anim_args(
    c: &mut Cpu,
    block: &mut [u32; WOFA_BLOCK_WORDS],
    count_full: u64,
    params: u32,
) -> R<()> {
    let mut remaining = count_full;
    let mut p = params;
    if (remaining as i64) > 0 {
        loop {
            let slot = c.lw(p) as u32;
            let given = c.lw(p.wrapping_add(SCRIPT_ARG_TYPE)) as u32;
            let idx = slot as usize;
            if idx >= block.len() {
                (c.hooks.fatal)(
                    c,
                    0x002f_bcb8,
                    "WorldObjFactory_AnimObject: argument slot out of range",
                );
                return Err(Unwound);
            }
            let off = slot.wrapping_mul(4);
            let declared = c.lw(WOFA_PARAM_KINDS.wrapping_add(off)) as u32;
            let raw = c.lw(p.wrapping_add(4)) as u32;
            let value = if given != declared && declared == SCRIPT_KIND_FLOAT {
                FpuF32::from_i32(raw as i32).0
            } else {
                raw
            };
            block[idx] = value;
            remaining = sx((remaining as u32).wrapping_sub(1));
            p = p.wrapping_add(SCRIPT_ARG_STRIDE);
            if remaining == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, WOFA_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

// --- Rider_HandleImpact (0x00105d98). ---------------------------------------------------------

#[derive(Clone, Copy)]
struct ImpactDots {
    /// `normal . side` (`f22`).
    side: FpuF32,
    /// `normal . forward` (`f20`).
    forward: FpuF32,
    /// `normal . up` (`f21`).
    up: FpuF32,
}

#[derive(Clone, Copy)]
struct AbsDots {
    forward: FpuF32,
    side: FpuF32,
    up: FpuF32,
}

/// The old `impact_abs_dots`: `f0 = |forward|`, `f1 = |side|`, `f2 = |up|`; the condition is
/// `|side| < |forward|`.
fn abs_dots(d: ImpactDots) -> AbsDots {
    let forward = d.forward.abs();
    let side = d.side.abs();
    let up = d.up.abs();
    AbsDots { forward, side, up }
}

/// The animation ids of a hard forward-axis hit (the riding and ground sets).
struct SideHitIds {
    close: u64,
    roll: [u64; 5],
    glance: u64,
    glance_even: u64,
}

const RIDING_SIDE: SideHitIds = SideHitIds {
    close: 0x156,
    roll: [0x15b, 0x157, 0x158, 0x15a, 0x159],
    glance: 0x155,
    glance_even: 0x154,
};

const GROUND_SIDE: SideHitIds = SideHitIds {
    close: 0x14c,
    roll: [0x14e, 0x14f, 0x151, 0x14d, 0x150],
    glance: 0x14b,
    glance_even: 0x14a,
};

/// `impactAccum (+0x3f0) += (1 - max(info.normal . impulse, 0))`, scaled per 60 Hz tick off the
/// game's rate as the old hand-written body did through `per_tick_60`.
fn impact_accumulate(c: &mut Cpu, rider: u32, info: u32) {
    let normal = rdq(c, info.wrapping_add(INFO_NORMAL));
    let (impulse, acc_in) = read_rider(c, rider, |r| (lanes(r.impulse), r.impact_accum));
    let dot = FpuF32(vdot(normal, impulse).0);
    let acc_in = FpuF32::from_f32(acc_in);
    let mut gain = FpuF32::ONE - dot.max(FpuF32::ZERO);
    let hz = ssx3_game_base::tick::rate(c);
    if hz != 60 {
        let factor = FpuF32::from_f32(60.0f32 / hz as f32);
        gain = gain * factor;
    }
    let accum = acc_in + gain;
    with_rider(c, rider, |r| r.impact_accum = accum.to_f32());
}

/// `AirPredictor_Prime(rider->airPredictor, getPosition(), getVelocity(),
/// rider->launchArg)` through the rider interface vtable (`rider + 0x6c0`).
fn impact_prime_air_predictor(c: &mut Cpu, rider: u32, iface_base: u32) -> R<()> {
    let vt = rd32(c, rider.wrapping_add(VTBL));
    let delta = c.lh(vt.wrapping_add(VT_GET_POSITION)) as i32;
    let method = rd32(c, vt.wrapping_add(VT_GET_POSITION + 4));
    let pos = gcall64(c, method, &[addr_add(iface_base, delta as u32)])?;

    let vt = rd32(c, rider.wrapping_add(VTBL));
    let delta = c.lh(vt.wrapping_add(VT_GET_VELOCITY)) as i32;
    let method = rd32(c, vt.wrapping_add(VT_GET_VELOCITY + 4));
    let vel = gcall64(c, method, &[addr_add(iface_base, delta as u32)])?;

    let (pred, launch_arg) = read_rider(c, rider, |r| (r.air_predictor, r.terminal_velocity));
    c.f[12] = launch_arg.to_bits();
    call_full(
        c,
        AIR_PREDICTOR_PRIME,
        [ssx3_ee_rt::cpu::sx(pred), pos, vel, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// A hard hit on the forward axis: facing it (`d1 >= 0`) a random glance; head-on a close/fast
/// wipeout or a random roll out of 6 (fast) or 3. Returns the chosen animation id.
fn impact_side_hit(
    c: &mut Cpu,
    rider: u32,
    dots: ImpactDots,
    height: FpuF32,
    ids: &SideHitIds,
) -> R<u64> {
    if !dots.forward.lt(FpuF32::ZERO) {
        let r = gcall64(c, RAND_NEXT_GAME, &[])?;
        return Ok(if (r & 1) == 0 {
            ids.glance_even
        } else {
            ids.glance
        });
    }
    let vel = read_rider(c, rider, |r| lanes(r.velocity));
    let speed = FpuF32(VuF32::sqrt(vdot(vel, vel)).0);
    let close = height.lt(FpuF32(0x4270_0000)); // 60.0
    let fast = gp_f32_pos(c, GP_FAST_SPEED_POS).lt(speed);
    if close && fast {
        return Ok(ids.close);
    }
    let modulus = if fast { 6 } else { 3 };
    let r = gcall64(c, RAND_NEXT_GAME, &[])?;
    let rem = (r as u32) % modulus;
    Ok(if rem == 0 {
        ids.roll[0]
    } else if rem == 1 {
        ids.roll[1]
    } else if rem == 2 {
        ids.roll[2]
    } else if rem == 3 {
        ids.roll[3]
    } else {
        ids.roll[4]
    })
}

/// Riding into a steep wall (`normal.z > 0.8`): sequences 0x14/0x15 become 0x169; else by the
/// dominant axis: forward 0x162/0x163, up 0x15e (or 0x15f from sequences 0x12/0x13), side
/// 0x165/0x164.
fn impact_pick_steep(seq: u32, dots: ImpactDots) -> u64 {
    let diff14 = sx32(seq.wrapping_sub(0x14));
    if diff14 < 2 {
        return 0x169;
    }
    let a = abs_dots(dots);
    if a.side.lt(a.forward) && a.up.lt(a.forward) {
        return if dots.forward.lt(FpuF32::ZERO) {
            0x162
        } else {
            0x163
        };
    }
    if a.side.lt(a.up) && a.forward.lt(a.up) {
        if dots.up.lt(FpuF32::ZERO) {
            return 0x15e;
        }
        let diff12 = sx32(seq.wrapping_sub(0x12));
        return if !(1u64 < diff12) { 0x15f } else { NO_ANIM };
    }
    if dots.side.lt(FpuF32::ZERO) {
        0x165
    } else {
        0x164
    }
}

/// Riding (main state 1), not steep: forward-axis hits above 416.5 (side set), up hits
/// 0x15e / 0x15f (sequences 0x12..0x15), side-axis hits above 833.3 -> 0x153/0x152; any
/// wipeout from sequences 0x14/0x15 becomes 0x169.
fn impact_pick_riding(
    c: &mut Cpu,
    rider: u32,
    info: u32,
    seq: u32,
    dots: ImpactDots,
    height: FpuF32,
) -> R<u64> {
    let a = abs_dots(dots);
    let speed = FpuF32(rd32(c, info.wrapping_add(INFO_SPEED)));
    let mut anim = NO_ANIM;
    if a.side.lt(a.forward) && a.up.lt(a.forward) {
        let threshold = gp_f32(c, GP_AIR_SIDE_SPEED);
        if threshold.lt(speed) {
            anim = impact_side_hit(c, rider, dots, height, &RIDING_SIDE)?;
        }
    } else if a.side.lt(a.up) && a.forward.lt(a.up) {
        if dots.up.lt(FpuF32::ZERO) {
            anim = 0x15e;
        } else {
            let diff12 = sx32(seq.wrapping_sub(0x12));
            if !(3u64 < diff12) {
                anim = 0x15f;
            }
        }
    } else {
        let threshold = gp_f32(c, GP_AIR_FRONT_SPEED);
        if threshold.lt(speed) {
            anim = if dots.side.lt(FpuF32::ZERO) {
                0x153
            } else {
                0x152
            };
        }
    }
    if anim != NO_ANIM {
        let diff14 = sx32(seq.wrapping_sub(0x14));
        if !(1u64 < diff14) {
            anim = 0x169;
        }
    }
    Ok(anim)
}

/// Other main states: `k = clamp(row2.z + 1 - |normal.z|, 0.2, 1.4)`; forward-axis hits above
/// `k * 1388.9` (side set), up hits nothing, side-axis hits above `k * 2083.2` -> 0x149/0x148.
fn impact_pick_ground(
    c: &mut Cpu,
    rider: u32,
    info: u32,
    dots: ImpactDots,
    height: FpuF32,
    row2_z: FpuF32,
) -> R<u64> {
    let a = abs_dots(dots);
    let normal_z = FpuF32(rd32(c, info.wrapping_add(INFO_NORMAL_Z)));
    let clamp_min = gp_f32(c, GP_CLAMP_MIN);
    let clamp_max = gp_f32(c, GP_CLAMP_MAX);
    let val = (row2_z + FpuF32::ONE) - normal_z.abs();
    let k = if clamp_min.le(val) {
        val.min(clamp_max)
    } else {
        clamp_min
    };
    let speed = FpuF32(rd32(c, info.wrapping_add(INFO_SPEED)));
    let mut anim = NO_ANIM;
    if a.side.lt(a.forward) && a.up.lt(a.forward) {
        let threshold = k * gp_f32(c, GP_GROUND_SIDE_SPEED);
        if threshold.lt(speed) {
            anim = impact_side_hit(c, rider, dots, height, &GROUND_SIDE)?;
        }
    } else if a.side.lt(a.up) && a.forward.lt(a.up) {
        return Ok(NO_ANIM);
    } else {
        let threshold = k * gp_f32(c, GP_GROUND_FRONT_SPEED);
        if threshold.lt(speed) {
            anim = if dots.side.lt(FpuF32::ZERO) {
                0x149
            } else {
                0x148
            };
        }
    }
    Ok(anim)
}

/// The animation choice when the rider is not already wiping out.
fn impact_pick(
    c: &mut Cpu,
    rider: u32,
    rider_full: u64,
    info: u32,
    seq: u32,
    dots: ImpactDots,
    height: FpuF32,
) -> R<u64> {
    let main = call_full(c, RIDER_GET_MAIN_STATE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    if main == 1u64 {
        let normal_z = FpuF32(rd32(c, info.wrapping_add(INFO_NORMAL_Z)));
        let steep = gp_f32(c, GP_STEEP_NORMAL_Z).lt(normal_z);
        if steep {
            return Ok(impact_pick_steep(seq, dots));
        }
    }
    let main2 = call_full(c, RIDER_GET_MAIN_STATE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    if main2 != 1u64 {
        let row2_z = read_rider(c, rider, |r| r.matrix[2][2]);
        impact_pick_ground(c, rider, info, dots, height, FpuF32::from_f32(row2_z))
    } else {
        impact_pick_riding(c, rider, info, seq, dots, height)
    }
}

/// `void Rider_HandleImpact(Rider* rider, ImpactInfo* info, int surface)` (0x105d98): the rider
/// hit something. Whole incoming pointer/surface lanes are preserved where the old body forwards
/// them to its callees. Returns `Err(Unwound)` when a callee unwinds.
pub fn rider_handle_impact(
    c: &mut Cpu,
    rider_full: u64,
    info_full: u64,
    surface_full: u64,
) -> R<()> {
    let rider = rider_full as u32;
    let info = info_full as u32;
    let sub = call_full(c, RIDER_GET_SUB_STATE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    if sub == 9u64 {
        return Ok(());
    }

    impact_accumulate(c, rider, info);
    let normal = rdq(c, info.wrapping_add(INFO_NORMAL));
    with_rider(c, rider, |r| r.impulse = floats(normal));
    if surface_full != u64::MAX {
        let gp = c.g[GP][0] as u32;
        let world = rd32(c, gp.wrapping_sub(GP_SURFACE_WORLD));
        let game = rd32(c, world.wrapping_add(WORLD_GAME));
        let surfaces = c.read_object::<GameModule, _>(game, |g| g.surf_prop_cache);
        let index = surface_full as u32;
        let fatal = if index < 19 {
            read_surf_prop(c, surfaces, |x| {
                x.surf_data[index as usize].is_reset_surface != 0
            })
        } else {
            // Past the cache's 19 rows: not the struct's bytes.
            let entry = surfaces.wrapping_add(index.wrapping_mul(SURFACE_STRIDE));
            c.lw(entry.wrapping_add(SURFACE_FATAL)) != 0
        };
        if fatal {
            call_full(c, RIDER_CHECK_RESET_PATH, [rider_full, 0, 1, 0, 0, 0, 0, 0])?;
            return Ok(());
        }
    }

    let iface_base = rider.wrapping_add(VTBL);
    let vt = rd32(c, iface_base);
    c.f[12] = rd32(c, info.wrapping_add(INFO_SPEED));
    let delta = c.lh(vt.wrapping_add(VT_VIBRATION_BUMP)) as i32;
    let method = rd32(c, vt.wrapping_add(VT_VIBRATION_BUMP + 4));
    // The vibration slot's `this` adjustment is relative to the rider, not the interface
    // subobject (`rider + 0x6c0` is only the base for the get-position/get-velocity calls).
    gcall(c, method, [addr_add(rider, delta as u32)])?;

    let main_state = call_full(c, RIDER_GET_MAIN_STATE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    if main_state == 2u64 {
        let handler = read_rider(c, rider, |r| r.rider_handler);
        let mut handler_now = handler;
        let air_state = read_wipeout_motion(c, handler.wrapping_add(WIPEOUT_MOTION), |m| {
            m.wipeout_motion_state
        });
        if air_state == 1 {
            impact_prime_air_predictor(c, rider, iface_base)?;
            handler_now = read_rider(c, rider, |r| r.rider_handler);
        }
        let vel = read_rider(c, rider, |r| r.velocity);
        with_wipeout_control(c, handler_now.wrapping_add(WIPEOUT_CONTROL), |w| {
            w.is_new_impact = 1;
            w.latest_impact = vel;
        });
        return Ok(());
    }

    let main_state2 = call_full(c, RIDER_GET_MAIN_STATE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    if main_state2 == 1u64 {
        impact_prime_air_predictor(c, rider, iface_base)?;
    }

    let (side_axis, forward_axis, up_axis) = read_rider(c, rider, |r| {
        (
            lanes(r.rider_root[0]),
            lanes(r.rider_root[1]),
            lanes(r.rider_root[2]),
        )
    });
    let normal = rdq(c, info.wrapping_add(INFO_NORMAL));
    let dots = ImpactDots {
        side: FpuF32(vdot(side_axis, normal).0),
        forward: FpuF32(vdot(forward_axis, normal).0),
        up: FpuF32(vdot(up_axis, normal).0),
    };
    let pos = rdq(c, info.wrapping_add(INFO_POS));
    let origin = read_rider(c, rider, |r| lanes(r.rider_root[3]));
    let rel: V4 = [
        pos[0] - origin[0],
        pos[1] - origin[1],
        pos[2] - origin[2],
        pos[3] - origin[3],
    ];
    let height = FpuF32(vdot(rel, up_axis).0);

    let anim_ptr = read_rider(c, rider, |r| r.rider_anim);
    let seq_full = gcall64(c, ANIM_LAYER_ANIM_ENTRY, &[anim_ptr, 2])?;
    let seq = seq_full as u32;
    let sub2 = call_full(c, RIDER_GET_SUB_STATE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let anim = if sub2 != 0xb_u64 {
        impact_pick(c, rider, rider_full, info, seq, dots, height)?
    } else {
        NO_ANIM
    };
    if anim != NO_ANIM {
        call_full(
            c,
            RIDER_START_WIPEOUT,
            [rider_full, anim, 0, surface_full, info_full, 0, 0, 0],
        )?;
    } else {
        call_full(
            c,
            RIDER_PLAY_BUMP_ANIM,
            [rider_full, info_full, 1, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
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

fn a_rider_handle_impact(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_handle_impact(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

// --- ComputerActorRider_PlanAirTricks (0x0010bfa8). --------------------------------------------

/// `void ComputerActorRider_PlanAirTricks(ComputerActorRider* self, int spin, int flip, int a3,
/// int t0)` (0x10bfa8): reset the planned trick (-1), set planned = spin||flip, roll whether to
/// skip tricks (storing the answer, a3 and t0), clear done, and when still planned store the two
/// wanted axes as 1.0 or 0 and apply the two random signs (+-1.0) to them.
pub fn computer_actor_rider_plan_air_tricks(
    c: &mut Cpu,
    this_full: u64,
    spin_full: u64,
    flip_full: u64,
    a3_full: u64,
    t0_full: u64,
) -> R<()> {
    let this = this_full as u32;
    let own = this.wrapping_add(OWN_FIELDS);
    with_computer_fields(c, own, |f| f.grab_id = -1);
    let planned = spin_full != 0 || flip_full != 0;
    with_computer_fields(c, own, |f| f.is_spin_trick = planned as i32);
    let skip = call_full(c, ROLL_SKIP_TRICKS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let planned_after = read_computer_fields(c, own, |f| f.is_spin_trick);
    with_computer_fields(c, own, |f| {
        f.is_gonna_mess_up = skip as u32 as i32;
        f.to_rail = a3_full as u32 as i32;
        f.to_pipe = t0_full as u32 as i32;
        f.is_natural_air = 0;
    });
    if planned_after == 0 {
        return Ok(());
    }

    // The two wanted axes: the planned spin in `mSpinAxis`, the planned flip in `mFlipAxis`.
    with_computer_fields(c, own, |f| {
        f.spin_axis = f32::from_bits(if spin_full == 0 { 0 } else { ONE_BITS });
        f.flip_axis = f32::from_bits(if flip_full == 0 { 0 } else { ONE_BITS });
    });
    let r0 = gcall64(c, RAND_NEXT_GAME, &[])?;
    if (r0 & 1) != 0 {
        with_computer_fields(c, own, |f| {
            f.spin_axis = FpuF32::from_f32(f.spin_axis).neg().to_f32();
        });
    }
    let r1 = gcall64(c, RAND_NEXT_GAME, &[])?;
    if (r1 & 1) != 0 {
        with_computer_fields(c, own, |f| {
            f.flip_axis = FpuF32::from_f32(f.flip_axis).neg().to_f32();
        });
    }
    Ok(())
}

fn a_computer_actor_rider_plan_air_tricks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = computer_actor_rider_plan_air_tricks(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_void(c, ra, r);
}

// --- WorldObjFactory_AnimObject (0x002fbcb8). --------------------------------------------------

/// `Result WorldObjFactory_AnimObject(Param* params, int count)` (0x2fbcb8; hidden result slot in
/// `a0`, `a1` = count, `a2` = params): fills an 11-word anim parameter block from the lazily
/// initialised defaults and the `{slot, value, -, kind}` parameters (an int for a float slot is
/// converted), looks the object id up (-1: the world's default object), and unless the object
/// already has an active node that `WorldObjFactory_AttachModifier` keeps, allocates and
/// constructs a 0x6c-byte `AnimObject` from the block. Returns the hidden result slot pointer
/// whole after copying the 12-byte factory result into it.
pub fn world_obj_factory_anim_object(
    c: &mut Cpu,
    result_full: u64,
    count_full: u64,
    params: u32,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(WOFA_DEFAULTS_READY_GP)) == 0 {
        let d = WOFA_DEFAULTS;
        let tag = c.lbu(d.wrapping_add(0x28));
        wr32(c, d, u32::MAX);
        c.sb(d.wrapping_add(0x28), tag);
        wr32(c, d.wrapping_add(0x14), 0x41f0_0000); // 30.0
        wr32(c, d.wrapping_add(0x1c), 0xbf80_0000); // -1.0
        wr32(c, gp.wrapping_add(WOFA_DEFAULTS_READY_GP), 1);
        wr32(c, d.wrapping_add(0x4), 1);
        wr32(c, d.wrapping_add(0x8), 0);
        wr32(c, d.wrapping_add(0xc), 0xbf80_0000);
        wr32(c, d.wrapping_add(0x10), 0xbf80_0000);
        wr32(c, d.wrapping_add(0x18), 0);
        wr32(c, d.wrapping_add(0x20), 0);
        wr32(c, d.wrapping_add(0x24), 0);
    }

    // The old EA_MemCopy call is kept, into a lent block; its destination is not read back (the
    // block words come from the defaults source in guest RAM).
    lend(c, WOFA_BLOCK_BYTES, |c, block| {
        ssx3_game_libc::mem::call_ea_mem_copy(c, block, WOFA_DEFAULTS, WOFA_BLOCK_BYTES)
    })?;

    let mut block = [0u32; WOFA_BLOCK_WORDS];
    for (i, w) in block.iter_mut().enumerate() {
        *w = rd32(c, WOFA_DEFAULTS.wrapping_add(4 * i as u32));
    }
    apply_anim_args(c, &mut block, count_full, params)?;

    let id = block[0];
    let obj = if id == u32::MAX {
        // `TheWScriptMan->Inst`.
        wscript_inst(c)
    } else {
        find_instance(c, id)
    };

    if obj != 0 {
        // The modifier check and the constructor read the block through its address.
        lend(c, WOFA_BLOCK_BYTES, |c, buf| -> R<()> {
            for (i, w) in block.iter().enumerate() {
                wr32(c, buf.wrapping_add(4 * i as u32), *w);
            }
            let node = c.lw(obj.wrapping_add(WOFA_OBJECT_NODE));
            let mut create = true;
            if node != 0 {
                let res = gcall64(c, ATTACH_MODIFIER, &[node as u32, 1, buf])?;
                create = res == 0;
            }
            if create {
                let alloc = gcall64(
                    c,
                    MEM_ALLOC_NAMED,
                    &[WOFA_ANIM_OBJECT_SIZE, WOFA_ALLOC_TAG, WOFA_ALLOC_FLAGS, 0],
                )?;
                call_full(
                    c,
                    ANIM_OBJECT_CTOR,
                    [alloc, 1, 1, sx(obj), sx(buf), 0, 0, 0],
                )?;
            }
            Ok(())
        })?;
    }

    let src = WOFA_RESULT;
    let head = Addr(src).read_u64_unaligned(c);
    let tail = c.lw(src.wrapping_add(8));
    let out = result_full as u32;
    Addr(out).write_u64_unaligned(c, head);
    c.sw(out.wrapping_add(8), tail);
    Ok(result_full)
}

fn a_world_obj_factory_anim_object(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_factory_anim_object(c, arg64(c, 0), arg64(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// ComputerActorRider_PlanAirTricks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_plan_air_tricks(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010bfa8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_plan_air_tricks)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = computer_actor_rider_plan_air_tricks(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_HandleImpact called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_handle_impact(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00105d98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_handle_impact)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let r = rider_handle_impact(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0010_5d98, a_rider_handle_impact, "Rider_HandleImpact"),
    (
        0x0010_bfa8,
        a_computer_actor_rider_plan_air_tricks,
        "ComputerActorRider_PlanAirTricks",
    ),
    (
        0x002f_bcb8,
        a_world_obj_factory_anim_object,
        "WorldObjFactory_AnimObject",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const CAPAT_PLANNED: u32 = 0xe10;
    const HANDLER_AIR_STATE: u32 = 0x30;
    /// `GameModule.surf_prop_cache`.
    const GAME_SURFACES: u32 = 0x44;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, fill, maybe_stale};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::{GP_WSCRIPT_MAN, WScriptMan};

    const WOFA_DIRECTORY_GP: u32 = 0x16c8;
    /// `TheWScriptMan->Inst` (written raw by the fixture; half the seeds adopt the manager).
    const MAN_INST: u32 = 0x290;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_10`).
    const GATE: u32 = DATA + 0x49a0;
    const MAGIC: u32 = 0x5e32_002b;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;

    /// Rider offsets the fixtures write raw (the layout the old body reads).
    const AXIS_SIDE: u32 = 0x160;
    const AXIS_FORWARD: u32 = 0x170;
    const AXIS_UP: u32 = 0x180;
    const ORIGIN: u32 = 0x190;
    const MATRIX_ROW2: u32 = 0x1c0;
    const VELOCITY: u32 = 0x1e0;
    const LAUNCH_ARG: u32 = 0x2e4;
    const IMPULSE: u32 = 0x3e0;
    const IMPACT_ACCUM: u32 = 0x3f0;
    const RIDER_HANDLER: u32 = 0x77c;
    const ANIM: u32 = 0x784;
    const AIR_PREDICTOR: u32 = 0x788;

    /// Shared fixture controls.
    const UNWIND: u32 = F + 0x0020;
    const RAND_CTR: u32 = F + 0x0030;
    const RAND_TABLE: u32 = F + 0x0040;

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn unwinding(c: &mut Cpu, addr: u32) -> bool {
        if c.bus.read32(UNWIND) == addr {
            c.g[V0][0] = sx(0x7777_0000 ^ addr);
            c.pc = 0xdead_0000 | (addr & 0xff);
            true
        } else {
            false
        }
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn putq(c: &mut Cpu, a: u32, q: [f32; 4]) {
        for (i, v) in q.into_iter().enumerate() {
            c.bus.write32(a.wrapping_add(4 * i as u32), v.to_bits());
        }
    }

    fn journal64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write64(at, v);
    }

    fn journal32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    // --- Rider_HandleImpact fixture. -----------------------------------------------------------
    const T1_CTRL: u32 = F + 0x0100;
    const T1_CFG_SUB: u32 = T1_CTRL;
    const T1_CFG_MAIN: u32 = T1_CTRL + 8;
    const T1_CFG_SEQ: u32 = T1_CTRL + 16;
    const T1_CFG_POS: u32 = T1_CTRL + 24;
    const T1_CFG_VEL: u32 = T1_CTRL + 32;
    const T1_JOURNAL: u32 = F + 0x3_0000;
    const J_SUB_A0: u32 = 0x00;
    const J_MAIN_A0: u32 = 0x08;
    const J_RESET_A0: u32 = 0x10;
    const J_RESET_A1: u32 = 0x18;
    const J_RESET_A2: u32 = 0x20;
    const J_PULSE_A0: u32 = 0x28;
    const J_PULSE_F12: u32 = 0x30;
    const J_POS_A0: u32 = 0x38;
    const J_VEL_A0: u32 = 0x40;
    const J_AIR_A0: u32 = 0x48;
    const J_AIR_A1: u32 = 0x50;
    const J_AIR_A2: u32 = 0x58;
    const J_AIR_F12: u32 = 0x60;
    const J_ANIM_A0: u32 = 0x68;
    const J_ANIM_A1: u32 = 0x70;
    const J_WIPE_A0: u32 = 0x78;
    const J_WIPE_A1: u32 = 0x80;
    const J_WIPE_A2: u32 = 0x88;
    const J_WIPE_A3: u32 = 0x90;
    const J_WIPE_T0: u32 = 0x98;
    const J_WIPE_F12: u32 = 0xa0;
    const J_BUMP_A0: u32 = 0xa8;
    const J_BUMP_A1: u32 = 0xb0;
    const J_BUMP_A2: u32 = 0xb8;
    const J_BUMP_F12: u32 = 0xc0;

    const RIDER: u32 = F + 0x1000;
    const INFO: u32 = F + 0x2000;
    const HANDLER: u32 = F + 0x3000;
    const ANIM_PTR: u32 = F + 0x4000;
    const PRED_PTR: u32 = F + 0x4800;
    const RIDER_VT: u32 = F + 0x5000;
    const WORLD: u32 = F + 0x6000;
    const GAME: u32 = F + 0x6100;
    const SURFACES: u32 = F + 0x7000;
    const POS_RET: u32 = F + 0x8000;
    const VEL_RET: u32 = F + 0x8100;

    fn fake_get_sub_state(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_get_sub_state));
        }
        journal64(c, T1_JOURNAL + J_SUB_A0, c.g[A0][0]);
        let v = c.bus.read64(T1_CFG_SUB);
        c.g[V0][0] = v;
        if !unwinding(c, 0x0011_fee8) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_get_main_state(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_get_main_state));
        }
        journal64(c, T1_JOURNAL + J_MAIN_A0, c.g[A0][0]);
        let v = c.bus.read64(T1_CFG_MAIN);
        c.g[V0][0] = v;
        if !unwinding(c, 0x0011_fe98) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_check_reset_path(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_check_reset_path));
        }
        journal64(c, T1_JOURNAL + J_RESET_A0, c.g[A0][0]);
        journal64(c, T1_JOURNAL + J_RESET_A1, c.g[A1][0]);
        journal64(c, T1_JOURNAL + J_RESET_A2, c.g[A2][0]);
        c.g[V0][0] = 0;
        if !unwinding(c, 0x0011_6120) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_pulse_rumble(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_pulse_rumble));
        }
        journal64(c, T1_JOURNAL + J_PULSE_A0, c.g[A0][0]);
        journal32(c, T1_JOURNAL + J_PULSE_F12, c.f[12]);
        c.g[V0][0] = 0;
        if !unwinding(c, 0x0014_0c70) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_get_position(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_get_position));
        }
        journal64(c, T1_JOURNAL + J_POS_A0, c.g[A0][0]);
        let v = c.bus.read64(T1_CFG_POS);
        c.g[V0][0] = v;
        if !unwinding(c, 0x0014_08f0) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_get_velocity(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_get_velocity));
        }
        journal64(c, T1_JOURNAL + J_VEL_A0, c.g[A0][0]);
        let v = c.bus.read64(T1_CFG_VEL);
        c.g[V0][0] = v;
        if !unwinding(c, 0x0014_0910) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_air_predictor_prime(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_air_predictor_prime));
        }
        journal64(c, T1_JOURNAL + J_AIR_A0, c.g[A0][0]);
        journal64(c, T1_JOURNAL + J_AIR_A1, c.g[A1][0]);
        journal64(c, T1_JOURNAL + J_AIR_A2, c.g[A2][0]);
        journal32(c, T1_JOURNAL + J_AIR_F12, c.f[12]);
        c.g[V0][0] = 0;
        if !unwinding(c, 0x0011_35b8) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_anim_layer(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_anim_layer));
        }
        journal64(c, T1_JOURNAL + J_ANIM_A0, c.g[A0][0]);
        journal64(c, T1_JOURNAL + J_ANIM_A1, c.g[A1][0]);
        let v = c.bus.read64(T1_CFG_SEQ);
        c.g[V0][0] = v;
        if !unwinding(c, 0x0031_1ae8) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_start_wipeout(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_start_wipeout));
        }
        journal64(c, T1_JOURNAL + J_WIPE_A0, c.g[A0][0]);
        journal64(c, T1_JOURNAL + J_WIPE_A1, c.g[A1][0]);
        journal64(c, T1_JOURNAL + J_WIPE_A2, c.g[A2][0]);
        journal64(c, T1_JOURNAL + J_WIPE_A3, c.g[A3][0]);
        journal64(c, T1_JOURNAL + J_WIPE_T0, c.g[T0][0]);
        journal32(c, T1_JOURNAL + J_WIPE_F12, c.f[12]);
        c.g[V0][0] = 0;
        if !unwinding(c, 0x0010_eb30) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_play_bump_anim(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_play_bump_anim));
        }
        journal64(c, T1_JOURNAL + J_BUMP_A0, c.g[A0][0]);
        journal64(c, T1_JOURNAL + J_BUMP_A1, c.g[A1][0]);
        journal64(c, T1_JOURNAL + J_BUMP_A2, c.g[A2][0]);
        journal32(c, T1_JOURNAL + J_BUMP_F12, c.f[12]);
        c.g[V0][0] = 0;
        if !unwinding(c, 0x0010_8388) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// `Rand_NextGame` (shared by the impact and trick fixtures): answer entry `n` of the
    /// fixture's eight-word full-64 table.
    fn fake_rand_next_game(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_rand_next_game));
        }
        let n = c.bus.read32(RAND_CTR);
        c.bus.write32(RAND_CTR, n.wrapping_add(1));
        let idx = (n & 7) as u32;
        let v = c.bus.read64(RAND_TABLE.wrapping_add(8 * idx));
        c.g[V0][0] = v;
        if !unwinding(c, 0x0031_7810) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    // --- ComputerActorRider_PlanAirTricks fixture. ---------------------------------------------
    const T2_CTRL: u32 = F + 0x0200;
    const T2_ROLL_RET: u32 = T2_CTRL;
    const T2_ROLL_MUTATE: u32 = T2_CTRL + 8;
    const T2_ROLL_PLANNED: u32 = T2_CTRL + 12;
    const T2_JOURNAL: u32 = F + 0x3000;

    fn fake_roll_skip_tricks(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_roll_skip_tricks));
        }
        journal64(c, T2_JOURNAL, c.g[A0][0]);
        journal32(c, T2_JOURNAL + 8, c.f[12]);
        if c.bus.read32(T2_ROLL_MUTATE) != 0 {
            let this = c.g[A0][0] as u32;
            let planned = c.bus.read32(T2_ROLL_PLANNED);
            c.bus.write32(this.wrapping_add(CAPAT_PLANNED), planned);
        }
        let v = c.bus.read64(T2_ROLL_RET);
        c.g[V0][0] = v;
        if !unwinding(c, 0x0010_c1d0) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    // --- WorldObjFactory_AnimObject fixture. ---------------------------------------------------
    const T3_CTRL: u32 = F + 0x0300;
    const T3_ATTACH_RET: u32 = T3_CTRL;
    const T3_ALLOC_RET: u32 = T3_CTRL + 8;
    const T3_RESULT: u32 = F + 0x0800;
    const T3_RESULT_PC: u32 = F + 0x0808;
    const T3_RESULT_SLOT: u32 = F + 0x0c00;
    const T3_PARAMS: u32 = F + 0x1000;
    const T3_DIR: u32 = F + 0x2000;
    const T3_SECTIONS: u32 = T3_DIR + 0x100;
    const T3_TABLE: u32 = T3_DIR + 0x200;
    const T3_SECTION: u32 = T3_DIR + 0x300;
    const T3_ENTRIES: u32 = T3_DIR + 0x400;
    /// The world-script manager (0x498 bytes, nothing else inside it).
    const T3_MAN: u32 = F + 0x5000;
    const T3_NODE: u32 = T3_DIR + 0x800;
    const T3_OBJS: u32 = F + 0x4000;
    const T3_JOURNAL: u32 = F + 0x3_1000;
    const J3_MEMCPY: u32 = 0x160;
    const J3_ATTACH: u32 = 0x000;
    const J3_ATTACH_BLOCK: u32 = 0x020;
    const J3_ALLOC: u32 = 0x080;
    const J3_CTOR: u32 = 0x0c0;
    const J3_CTOR_BLOCK: u32 = 0x100;

    /// A pointer into the fixture's stack window as one token (the typed side lends its buffers
    /// at other offsets than the old frame), anything else as it is.
    fn stack_token(v: u64) -> u64 {
        let sp = crate::difftest::SP;
        crate::difftest::vectors::value_or_stack(v, &(sp.wrapping_sub(0x4000)..sp))
    }

    fn fake_mem_copy(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_mem_copy));
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let len = c.g[A2][0] as u32;
        journal64(c, T3_JOURNAL + J3_MEMCPY, stack_token(c.g[A0][0]));
        journal64(c, T3_JOURNAL + J3_MEMCPY + 8, c.g[A1][0]);
        journal64(c, T3_JOURNAL + J3_MEMCPY + 16, c.g[A2][0]);
        for i in 0..len {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = sx(dst);
        if !unwinding(c, 0x003e_6574) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_attach_modifier(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_attach_modifier));
        }
        journal64(c, T3_JOURNAL + J3_ATTACH, c.g[A0][0]);
        journal64(c, T3_JOURNAL + J3_ATTACH + 8, c.g[A1][0]);
        journal64(c, T3_JOURNAL + J3_ATTACH + 16, stack_token(c.g[A2][0]));
        let block = c.g[A2][0] as u32;
        if block != 0 {
            for i in 0..WOFA_BLOCK_WORDS as u32 {
                let w = c.bus.read32(block.wrapping_add(4 * i));
                c.bus.write32(T3_JOURNAL + J3_ATTACH_BLOCK + 4 * i, w);
            }
        }
        let v = c.bus.read64(T3_ATTACH_RET);
        c.g[V0][0] = v;
        if !unwinding(c, 0x002f_ae38) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_alloc_named(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_alloc_named));
        }
        journal64(c, T3_JOURNAL + J3_ALLOC, c.g[A0][0]);
        journal64(c, T3_JOURNAL + J3_ALLOC + 8, c.g[A1][0]);
        journal64(c, T3_JOURNAL + J3_ALLOC + 16, c.g[A2][0]);
        journal64(c, T3_JOURNAL + J3_ALLOC + 24, c.g[A3][0]);
        let v = c.bus.read64(T3_ALLOC_RET);
        c.g[V0][0] = v;
        if !unwinding(c, 0x0031_7d70) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_anim_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_anim_ctor));
        }
        journal64(c, T3_JOURNAL + J3_CTOR, c.g[A0][0]);
        journal64(c, T3_JOURNAL + J3_CTOR + 8, c.g[A1][0]);
        journal64(c, T3_JOURNAL + J3_CTOR + 16, c.g[A2][0]);
        journal64(c, T3_JOURNAL + J3_CTOR + 24, c.g[A3][0]);
        journal64(c, T3_JOURNAL + J3_CTOR + 32, stack_token(c.g[T0][0]));
        let block = c.g[T0][0] as u32;
        if block != 0 {
            for i in 0..WOFA_BLOCK_WORDS as u32 {
                let w = c.bus.read32(block.wrapping_add(4 * i));
                c.bus.write32(T3_JOURNAL + J3_CTOR_BLOCK + 4 * i, w);
            }
        }
        c.g[V0][0] = 0;
        if !unwinding(c, 0x0034_1aa0) {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                0x0011_fee8,
                fake_get_sub_state,
                prev_cell(fake_get_sub_state),
            );
            hook(
                0x0011_fe98,
                fake_get_main_state,
                prev_cell(fake_get_main_state),
            );
            hook(
                0x0011_6120,
                fake_check_reset_path,
                prev_cell(fake_check_reset_path),
            );
            hook(
                0x0011_35b8,
                fake_air_predictor_prime,
                prev_cell(fake_air_predictor_prime),
            );
            hook(
                0x0010_eb30,
                fake_start_wipeout,
                prev_cell(fake_start_wipeout),
            );
            hook(
                0x0010_8388,
                fake_play_bump_anim,
                prev_cell(fake_play_bump_anim),
            );
            hook(
                0x0010_c1d0,
                fake_roll_skip_tricks,
                prev_cell(fake_roll_skip_tricks),
            );
            hook(0x0014_0c70, fake_pulse_rumble, prev_cell(fake_pulse_rumble));
            hook(0x0014_08f0, fake_get_position, prev_cell(fake_get_position));
            hook(0x0014_0910, fake_get_velocity, prev_cell(fake_get_velocity));
            hook(0x0031_1ae8, fake_anim_layer, prev_cell(fake_anim_layer));
            hook(
                0x0031_7810,
                fake_rand_next_game,
                prev_cell(fake_rand_next_game),
            );
            hook(
                0x002f_ae38,
                fake_attach_modifier,
                prev_cell(fake_attach_modifier),
            );
            hook(0x0031_7d70, fake_alloc_named, prev_cell(fake_alloc_named));
            hook(0x0034_1aa0, fake_anim_ctor, prev_cell(fake_anim_ctor));
            hook(0x003e_6574, fake_mem_copy, prev_cell(fake_mem_copy));
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Rider_HandleImpact branches. ----------------------------------------------------------

    #[derive(Clone, Copy)]
    struct RiderSc {
        main_case: u8,
        air_state: u32,
        axes_kind: u8,
        seq: u32,
        d0: f32,
        d1: f32,
        d2: f32,
        row2_z: f32,
        height: f32,
        info_speed: f32,
        vel_speed: f32,
    }

    const RS: RiderSc = RiderSc {
        main_case: 2,
        air_state: 0,
        axes_kind: 0,
        seq: 0x12,
        d0: 0.0,
        d1: 0.0,
        d2: 0.0,
        row2_z: 0.0,
        height: 0.0,
        info_speed: 0.0,
        vel_speed: 0.0,
    };

    const RIDER_SCENARIOS: &[RiderSc] = &[
        RiderSc {
            main_case: 0,
            air_state: 1,
            ..RS
        },
        RiderSc {
            main_case: 0,
            air_state: 0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            axes_kind: 0,
            seq: 0x12,
            d0: 0.2,
            d1: 2.0,
            d2: 0.9,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 1000.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            axes_kind: 0,
            seq: 0x12,
            d0: 0.2,
            d1: -2.0,
            d2: 0.9,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 1000.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            axes_kind: 1,
            seq: 0x12,
            d0: 0.5,
            d1: 0.5,
            d2: -1.5,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            axes_kind: 0,
            seq: 0x12,
            d0: 0.5,
            d1: 0.5,
            d2: 1.5,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            axes_kind: 0,
            seq: 0x16,
            d0: 0.5,
            d1: 0.5,
            d2: 1.5,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            axes_kind: 0,
            seq: 0x12,
            d0: 2.0,
            d1: 0.2,
            d2: 0.9,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            axes_kind: 0,
            seq: 0x12,
            d0: -2.0,
            d1: 0.2,
            d2: 0.9,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            axes_kind: 0,
            seq: 0x14,
            d0: 0.2,
            d1: 2.0,
            d2: 0.9,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 1000.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            seq: 0x12,
            d0: 0.2,
            d1: 2.0,
            d2: 0.1,
            height: 10.0,
            info_speed: 100.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            seq: 0x12,
            d0: 0.2,
            d1: 2.0,
            d2: 0.1,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            seq: 0x12,
            d0: 0.2,
            d1: -2.0,
            d2: 0.1,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 1000.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            seq: 0x12,
            d0: 0.2,
            d1: -2.0,
            d2: 0.1,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            seq: 0x12,
            d0: 0.2,
            d1: -2.0,
            d2: 0.1,
            height: 100.0,
            info_speed: 1000.0,
            vel_speed: 1000.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            axes_kind: 1,
            seq: 0x12,
            d0: 0.1,
            d1: 0.1,
            d2: -0.5,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            seq: 0x12,
            d0: 0.1,
            d1: 0.1,
            d2: 0.5,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            seq: 0x16,
            d0: 0.1,
            d1: 0.1,
            d2: 0.5,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            seq: 0x12,
            d0: 2.0,
            d1: 0.2,
            d2: 0.1,
            height: 10.0,
            info_speed: 100.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            seq: 0x12,
            d0: 2.0,
            d1: 0.2,
            d2: 0.1,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            seq: 0x12,
            d0: -2.0,
            d1: 0.2,
            d2: 0.1,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 1,
            seq: 0x14,
            d0: 0.2,
            d1: 2.0,
            d2: 0.1,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 2,
            seq: 0x12,
            d0: 0.2,
            d1: 2.0,
            d2: 0.1,
            row2_z: 0.0,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 2,
            seq: 0x12,
            d0: 0.2,
            d1: 2.0,
            d2: 0.1,
            row2_z: 0.0,
            height: 10.0,
            info_speed: 2000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 2,
            seq: 0x12,
            d0: 0.2,
            d1: -2.0,
            d2: 0.1,
            row2_z: 0.0,
            height: 10.0,
            info_speed: 2000.0,
            vel_speed: 1000.0,
            ..RS
        },
        RiderSc {
            main_case: 2,
            seq: 0x12,
            d0: 0.2,
            d1: -2.0,
            d2: 0.1,
            row2_z: 0.0,
            height: 100.0,
            info_speed: 2000.0,
            vel_speed: 1000.0,
            ..RS
        },
        RiderSc {
            main_case: 2,
            seq: 0x12,
            d0: 0.2,
            d1: -2.0,
            d2: 0.1,
            row2_z: 0.0,
            height: 10.0,
            info_speed: 2000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 2,
            seq: 0x12,
            d0: 0.1,
            d1: 0.1,
            d2: 2.0,
            row2_z: 0.0,
            height: 100.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 2,
            seq: 0x12,
            d0: 2.0,
            d1: 0.2,
            d2: 0.1,
            row2_z: 0.0,
            height: 10.0,
            info_speed: 1000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 2,
            seq: 0x12,
            d0: 2.0,
            d1: 0.2,
            d2: 0.1,
            row2_z: 0.0,
            height: 10.0,
            info_speed: 3000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 2,
            seq: 0x12,
            d0: -2.0,
            d1: 0.2,
            d2: 0.1,
            row2_z: 0.0,
            height: 10.0,
            info_speed: 3000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 2,
            seq: 0x12,
            d0: 2.0,
            d1: 0.2,
            d2: 0.1,
            row2_z: 2.0,
            height: 10.0,
            info_speed: 3500.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 3,
            seq: 0x12,
            d0: 0.2,
            d1: 2.0,
            d2: 0.1,
            row2_z: 0.0,
            height: 10.0,
            info_speed: 2000.0,
            vel_speed: 100.0,
            ..RS
        },
        RiderSc {
            main_case: 5,
            seq: 0x12,
            d0: 0.2,
            d1: -2.0,
            d2: 0.1,
            row2_z: 0.0,
            height: 10.0,
            info_speed: 2000.0,
            vel_speed: 1000.0,
            ..RS
        },
    ];

    fn rider_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0010_5d98, 0);
        c.pc = 0x0010_5d98;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        arm(c);
        c.bus.write32(UNWIND, 0);

        for (off, val) in [
            (GP_STEEP_NORMAL_Z, 0.8f32),
            (GP_AIR_SIDE_SPEED, 416.532f32),
            (GP_AIR_FRONT_SPEED, 833.337_6f32),
            (GP_CLAMP_MIN, 0.2f32),
            (GP_CLAMP_MAX, 1.4f32),
            (GP_GROUND_SIDE_SPEED, 1388.880_9f32),
            (GP_GROUND_FRONT_SPEED, 2083.227_3f32),
        ] {
            c.bus.write32(GAME_GP.wrapping_sub(off), val.to_bits());
        }
        c.bus
            .write32(GAME_GP.wrapping_add(GP_FAST_SPEED_POS), 500.0f32.to_bits());

        c.bus.write32(RAND_CTR, 0);
        let rand_full = 0x0000_0001_0000_0000u64 | (seed as u64 & 0xffff_ffff);
        for i in 0..8u32 {
            c.bus.write64(RAND_TABLE + 8 * i, rand_full);
        }

        fill(c, &mut r, RIDER, 0x900 / 4);
        fill(c, &mut r, INFO, 0x40 / 4);
        fill(c, &mut r, HANDLER, 0x400 / 4);
        fill(c, &mut r, RIDER_VT, 0x100 / 4);

        let sc = RIDER_SCENARIOS.get((seed / 20) as usize).copied();
        let (
            main_case,
            air_state,
            axes_kind,
            seq,
            d0,
            d1,
            d2,
            row2_z,
            height,
            info_speed,
            vel_speed,
        ) = match sc {
            Some(sc) => (
                sc.main_case,
                sc.air_state,
                sc.axes_kind,
                sc.seq,
                sc.d0,
                sc.d1,
                sc.d2,
                sc.row2_z,
                sc.height,
                sc.info_speed,
                sc.vel_speed,
            ),
            None => (
                [0u8, 1, 2, 3, 4, 5][(r.next_u32() % 6) as usize],
                r.next_u32() % 3,
                (r.next_u32() % 2) as u8,
                [0x12u32, 0x13, 0x14, 0x15, 0x16, 0x11, 0x40][(r.next_u32() % 7) as usize],
                f32::from_bits(r.f32(2.0)),
                f32::from_bits(r.f32(2.0)),
                f32::from_bits(r.f32(2.0)),
                f32::from_bits(r.f32(2.0)),
                f32::from_bits(r.f32(200.0)),
                f32::from_bits(r.f32(2000.0)).abs(),
                f32::from_bits(r.f32(1500.0)).abs(),
            ),
        };

        let k = seed % 20;
        let sub_sel = k % 5;
        let surf_sel = (k / 5) % 4;
        let sub_val = match sub_sel {
            0 => 9u64,
            1 => 0xbu64,
            2 => 0x0000_0001_0000_0009u64,
            3 => 0u64,
            _ => 5u64,
        };
        let surface_full = match surf_sel {
            0 => u64::MAX,
            1 => 0xdead_beef_0000_0002u64,
            2 => 3u64,
            _ => 5u64,
        };
        c.bus.write64(T1_CFG_SUB, sub_val);
        let main_full = match main_case {
            0 => 2u64,
            1 => 1u64,
            2 => 3u64,
            3 => 0x0000_0001_0000_0001u64,
            4 => 0u64,
            _ => 0x0000_0002_0000_0002u64,
        };
        c.bus.write64(T1_CFG_MAIN, main_full);
        c.bus
            .write64(T1_CFG_SEQ, 0xdead_beef_0000_0000u64 | seq as u64);
        let hi = if seed % 3 == 0 {
            0xdead_beef_0000_0000u64
        } else {
            0
        };
        c.bus.write64(T1_CFG_POS, hi | POS_RET as u64);
        let vhi = if seed % 4 == 0 {
            0x0000_0001_0000_0000u64
        } else {
            0
        };
        c.bus.write64(T1_CFG_VEL, vhi | VEL_RET as u64);

        c.bus.write32(GAME_GP.wrapping_sub(GP_SURFACE_WORLD), WORLD);
        c.bus.write32(WORLD + WORLD_GAME, GAME);
        c.bus.write32(GAME + GAME_SURFACES, SURFACES);
        for i in 0..0x12u32 {
            c.bus
                .write32(SURFACES + i * SURFACE_STRIDE + SURFACE_FATAL, 0);
        }
        if surf_sel == 2 {
            c.bus
                .write32(SURFACES + 3 * SURFACE_STRIDE + SURFACE_FATAL, 1);
        }

        let (up_z, nz) = if axes_kind == 0 {
            (1.0f32, d2)
        } else {
            (-1.0f32, -d2)
        };
        let pos_z = if axes_kind == 0 { height } else { -height };
        putq(c, RIDER + AXIS_SIDE, [1.0, 0.0, 0.0, 0.0]);
        putq(c, RIDER + AXIS_FORWARD, [0.0, 1.0, 0.0, 0.0]);
        putq(c, RIDER + AXIS_UP, [0.0, 0.0, up_z, 0.0]);
        putq(c, RIDER + ORIGIN, [0.0, 0.0, 0.0, 1.0]);
        putq(c, RIDER + MATRIX_ROW2, [0.0, 0.0, row2_z, 0.0]);
        putq(c, RIDER + VELOCITY, [vel_speed, 0.0, 0.0, 0.0]);
        putq(c, RIDER + IMPULSE, [1.0, 1.0, 1.0, 1.0]);
        c.bus.write32(RIDER + IMPACT_ACCUM, 3.0f32.to_bits());
        let launch = r.edge_f32();
        c.bus.write32(RIDER + LAUNCH_ARG, launch);
        putq(c, INFO + INFO_POS, [0.0, 0.0, pos_z, 1.0]);
        putq(c, INFO + INFO_NORMAL, [d0, d1, nz, 0.0]);
        c.bus.write32(INFO + INFO_SPEED, info_speed.to_bits());
        c.bus.write32(HANDLER + HANDLER_AIR_STATE, air_state);
        c.bus.write32(RIDER + VTBL, RIDER_VT);
        c.bus.write32(RIDER + RIDER_HANDLER, HANDLER);
        c.bus.write32(RIDER + ANIM, ANIM_PTR);
        c.bus.write32(RIDER + AIR_PREDICTOR, PRED_PTR);

        let d88: i16 = match seed % 4 {
            0 => 0,
            1 => -0x6c0,
            2 => 0x1234,
            _ => (r.next_u32() as i16) & !3,
        };
        let d28: i16 = match seed % 5 {
            0 => -0x6c0,
            1 => 0,
            2 => 4,
            _ => (r.next_u32() as i16) & !3,
        };
        let d10: i16 = match (seed / 4) % 4 {
            0 => -0x6c0,
            1 => 0,
            2 => -4,
            _ => (r.next_u32() as i16) & !3,
        };
        put16(c, RIDER_VT + VT_VIBRATION_BUMP, d88 as u16);
        put32(c, RIDER_VT + VT_VIBRATION_BUMP + 4, 0x0014_0c70);
        put16(c, RIDER_VT + VT_GET_POSITION, d28 as u16);
        put32(c, RIDER_VT + VT_GET_POSITION + 4, 0x0014_08f0);
        put16(c, RIDER_VT + VT_GET_VELOCITY, d10 as u16);
        put32(c, RIDER_VT + VT_GET_VELOCITY + 4, 0x0014_0910);

        if seed % 17 == 0 {
            let targets = [
                0x0011_fee8u32,
                0x0011_fe98,
                0x0011_6120,
                0x0014_0c70,
                0x0014_08f0,
                0x0014_0910,
                0x0011_35b8,
                0x0031_1ae8,
                0x0031_7810,
                0x0010_eb30,
                0x0010_8388,
            ];
            let t = targets[((seed / 17) as usize) % targets.len()];
            c.bus.write32(UNWIND, t);
        }

        c.g[A0][0] = hi | RIDER as u64;
        c.g[A1][0] = vhi | INFO as u64;
        c.g[A2][0] = surface_full;
        c.g[A3][0] = r.next_u32() as u64;
    }

    fn new_impact(c: &mut Cpu) {
        a_rider_handle_impact(c);
    }

    /// `Rider_HandleImpact` against the generated body.
    ///
    /// Branches reached: frozen sub state 9; fatal surface (reset path); surface -1 / noncanonical
    /// / non-fatal; main state 2 (air, handler flying or not; full compares), 1 (riding, primes the
    /// air predictor), other/noncanonical (ground); wiping-out sub state 0xb (bump); steep riding
    /// (sequences 0x14/0x15 -> 0x169; forward 0x162/0x163; up 0x15e / 0x15f or no wipeout; side
    /// 0x164/0x165); non-steep riding (forward hit hard/soft and glance/close/roll, up 0x15e /
    /// 0x15f or no wipeout, side 0x152/0x153 and soft, sequence 0x14 override); ground (low and
    /// high clamp, forward-axis hit hard/soft with glance/close/roll, up returns no wipeout, side
    /// 0x148/0x149 hard/soft); both side-hit animation sets; all roll remainders 0..5 and glance
    /// parities; whole 64-bit rider/info/surface/returned-pointer lanes; unwinds at the callees.
    /// Not reached: a return value (the function is void).
    #[test]
    fn rider_handle_impact_boundary() {
        fakes::boundary(new_impact, 760, &|c, seed| {
            rider_setup(c, seed);
        });
    }

    // --- ComputerActorRider_PlanAirTricks branches. --------------------------------------------

    fn plan_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0010_bfa8, 0);
        c.pc = 0x0010_bfa8;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        arm(c);
        c.bus.write32(UNWIND, 0);

        const THIS: u32 = F + 0x1000;
        fill(c, &mut r, THIS, 0xe60 / 4);

        let spin_sel = (seed % 6) as usize;
        let flip_sel = ((seed / 6) % 6) as usize;
        let unwind_sel = ((seed / 36) % 3) as usize;
        let rand_bits = ((seed / 108) % 4) as u32;
        let pool: [u64; 6] = [0, 1, 0x1_0000_0000, u64::MAX, 0xdead_beef_0000_0001, 2];
        let spin = pool[spin_sel];
        let flip = pool[flip_sel];

        c.bus.write32(RAND_CTR, 0);
        let high = 0x0000_0001_0000_0000u64;
        for i in 0..8u32 {
            let v = if i == 0 {
                high | (rand_bits & 1) as u64
            } else if i == 1 {
                high | ((rand_bits >> 1) & 1) as u64
            } else {
                high
            };
            c.bus.write64(RAND_TABLE + 8 * i, v);
        }

        c.bus.write64(
            T2_ROLL_RET,
            0x0000_0002_0000_0000u64 | (r.next_u32() as u64),
        );
        c.bus.write32(T2_ROLL_MUTATE, 0);
        c.bus.write32(T2_ROLL_PLANNED, 0);
        if seed % 7 == 0 {
            c.bus.write32(T2_ROLL_MUTATE, 1);
            c.bus
                .write32(T2_ROLL_PLANNED, if (seed / 7) % 2 == 0 { 0 } else { 1 });
        }
        c.bus.write32(
            UNWIND,
            match unwind_sel {
                1 => 0x0010_c1d0,
                2 => 0x0031_7810,
                _ => 0,
            },
        );

        let a3 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        let t0 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        let this_high = if seed % 3 == 0 {
            0xdead_beef_0000_0000u64
        } else {
            0
        };
        c.g[A0][0] = this_high | THIS as u64;
        c.g[A1][0] = spin;
        c.g[A2][0] = flip;
        c.g[A3][0] = a3;
        c.g[T0][0] = t0;
    }

    fn new_plan(c: &mut Cpu) {
        a_computer_actor_rider_plan_air_tricks(c);
    }

    /// `ComputerActorRider_PlanAirTricks` against the generated body.
    ///
    /// Branches reached: spin/flip zero/nonzero (including high-word-only and full -1), planned
    /// 0/1, RollSkipTricks return whole/low word, planned re-read after the call (including the
    /// callee changing it), both wanted-axis stores (0 / +1.0), all four random sign parity
    /// combinations (including -0.0 from negating an unwanted axis), and unwinds at RollSkipTricks
    /// and Rand_NextGame.
    #[test]
    fn computer_actor_rider_plan_air_tricks_boundary() {
        fakes::boundary(new_plan, 432, &|c, seed| {
            plan_setup(c, seed);
        });
    }

    // --- WorldObjFactory_AnimObject branches. --------------------------------------------------

    fn anim_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002f_bcb8, 0);
        c.pc = 0x002f_bcb8;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        arm(c);

        let id_sel = seed % 6;
        let count_sel = (seed / 6) % 8;
        let behavior = (seed / 48) % 10;
        let ready = !matches!(behavior, 0 | 3 | 5);
        let node = matches!(behavior, 2 | 3 | 4 | 7);
        let attach_nonzero = behavior == 2;
        let unwind = match behavior {
            6 => MEM_COPY,
            7 => ATTACH_MODIFIER,
            8 => MEM_ALLOC_NAMED,
            9 => ANIM_OBJECT_CTOR,
            _ => 0,
        };
        c.bus.write32(UNWIND, unwind);

        c.bus
            .write32(GAME_GP.wrapping_add(WOFA_DEFAULTS_READY_GP), ready as u32);
        fill(c, &mut r, WOFA_DEFAULTS, WOFA_BLOCK_WORDS as u32);
        let id = match id_sel {
            0 => u32::MAX,
            1 => (1u32 << 8) | 1,
            2 => (2u32 << 8) | 0,
            3 => (0u32 << 8) | 3,
            4 => (3u32 << 8) | 1,
            _ => ((r.next_u32() % 4) << 8) | (r.next_u32() % 4),
        };
        c.bus.write32(WOFA_DEFAULTS, id);
        for i in 0..WOFA_BLOCK_WORDS as u32 {
            c.bus.write32(WOFA_PARAM_KINDS + 4 * i, r.next_u32() % 4);
        }

        c.bus
            .write32(GAME_GP.wrapping_add(WOFA_DIRECTORY_GP), T3_DIR);
        c.bus.write32(T3_DIR, T3_SECTIONS);
        hold_live::<World>(c, T3_DIR);
        c.bus.write32(T3_SECTIONS + 8, T3_TABLE);
        c.bus.write32(T3_SECTION + 0x1c, T3_ENTRIES);
        for i in 0..4u32 {
            c.bus
                .write32(T3_TABLE + 4 * i, if i == 3 { 0 } else { T3_SECTION });
            let obj = T3_OBJS + 0x100 * i;
            let word = if i == 3 {
                r.next_u32() & 0xff
            } else {
                ((obj >> 2) << 8) | (r.next_u32() & 0xff)
            };
            c.bus.write32(T3_ENTRIES + 4 * i, word);
            c.bus
                .write32(obj + WOFA_OBJECT_NODE, if node { T3_NODE } else { 0 });
        }
        c.bus.write32(GAME_GP.wrapping_add(GP_WSCRIPT_MAN), T3_MAN);
        let default_obj = if count_sel % 2 == 0 {
            T3_OBJS + 0x100
        } else {
            0
        };
        c.bus.write32(T3_MAN + MAN_INST, default_obj);

        let count_full = match count_sel {
            0 => 0u64,
            1 => 1u64,
            2 => 2u64,
            3 => 3u64,
            4 => 4u64,
            5 => u64::MAX,
            6 => 0x0000_0001_0000_0001u64,
            _ => 0xffff_ffff_0000_0002u64,
        };
        for i in 0..4u32 {
            let p = T3_PARAMS + 0x10 * i;
            let slot = if i == 0 && seed % 7 == 0 {
                0
            } else {
                1 + (r.next_u32() % 10)
            };
            let val = if slot == 0 {
                match r.next_u32() % 4 {
                    0 => u32::MAX,
                    1 => (1u32 << 8) | 1,
                    2 => 3,
                    _ => ((r.next_u32() % 4) << 8) | (r.next_u32() % 4),
                }
            } else {
                r.next_u32()
            };
            c.bus.write32(p, slot);
            c.bus.write32(p + 4, val);
            c.bus.write32(p + 8, r.next_u32());
            c.bus.write32(p + 0xc, r.next_u32() % 4);
        }

        c.bus.write64(
            T3_ATTACH_RET,
            if attach_nonzero {
                0x0000_0002_0000_0001u64
            } else {
                0
            },
        );
        let alloc_high = if seed % 5 == 0 {
            0xdead_beef_0000_0000u64
        } else {
            0
        };
        c.bus
            .write64(T3_ALLOC_RET, alloc_high | (T3_OBJS + 0x400) as u64);
        fill(c, &mut r, WOFA_RESULT, 3);

        let dst = T3_RESULT_SLOT + 4 * (seed % 4);
        let res_high = if seed % 5 == 0 {
            0xdead_beef_0000_0000u64
        } else {
            0
        };
        let params_high = if seed % 6 == 0 {
            0x1234_5678_0000_0000u64
        } else {
            0
        };
        c.g[A0][0] = res_high | dst as u64;
        c.g[A1][0] = count_full;
        c.g[A2][0] = params_high | T3_PARAMS as u64;
        c.g[A3][0] = r.next_u32() as u64;
        maybe_stale::<WScriptMan>(c, &mut r, T3_MAN);
    }

    fn new_anim_factory(c: &mut Cpu) {
        a_world_obj_factory_anim_object(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(T3_RESULT, v);
        c.bus.write64(T3_RESULT_PC, pc as u64);
    }

    /// `WorldObjFactory_AnimObject` against the generated body.
    ///
    /// Branches reached: static defaults fresh (init) and already initialised; counts 0..4, -1,
    /// noncanonical full-64 positive and negative; parameter slots 1..10 and slot 0 overriding the
    /// id, declared kinds 0..3 with int-for-float conversions and raw stores; object id -1 (world
    /// default object present/absent), section present/missing, entry present/empty; object absent
    /// (skip create), node absent (create), node present with AttachModifier returning 0 (create)
    /// or nonzero (skip), allocation/constructor path; result copy at aligned/unaligned and
    /// noncanonical hidden result pointers, whole v0; unwinds at EA_MemCopy, AttachModifier,
    /// EA_MemAllocNamed and the constructor. Not reached: an out-of-range parameter slot (the
    /// old body would write past its stack block; the native body halts by design).
    #[test]
    fn world_obj_factory_anim_object_boundary() {
        fakes::boundary(new_anim_factory, 480, &|c, seed| {
            anim_setup(c, seed);
        });
    }
}
