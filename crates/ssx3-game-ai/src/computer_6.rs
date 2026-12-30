//! `src/ai/computer.cpp` (`ComputerActorRider`, the rider AI) and `RiderBase`, native
//! (`docs/plans/single-loop.md`, cluster n7, list `list-n7-ai-computer-6`): the AI path selection
//! (`Rider_SelectAIPath`), the path class weight, the two `RiderBase` sub-state switches
//! (`ExitSubState`, `EnterSubState`), the dynamic spray trigger, the AI state save, the crouch and
//! boost pad press, and the trick choice with its two pickers (the fitted and the uber trick).
//!
//! The AI's own fields (`ComputerFields`, `+0xdf0`) and the rider handler's state word go through
//! the typed parts, the AI actor's virtual-base pointer (`+0x18`, `_vb$6cRider`) through
//! `ssx3_game_base::vbase`; the rider fields handed out by address and the paths stay in guest
//! RAM where the register-level code still reads them, through the named offsets below. Everything the bodies call (the path queries, the
//! BE trick tables, the animation controller, the state objects' methods, the rider's virtual
//! methods) is still register-level and stays a `gcall` / `gvcall` by address, so the call logs
//! match the old bodies'. The boundary oracle compares `f12` and `f13` at every call, so the typed
//! bodies set `f12` exactly where the old ones did (and nowhere else).
//!
//! Floats: the FPU arithmetic goes through [`FpuF32`] in the old operation order; the VU0 macro
//! code (the vector length, the four-lane dot product, the vector add / subtract / scale) goes
//! through [`VuF32`] lane by lane in the old instruction order. The `.lit4` constants of the old
//! bodies are read from guest memory (`gp - off`, the tick pass patches that pool) except the ones
//! the old bodies built with `li` (200, 796, 0.75, 1, 100, 31, -1, 0).
//!
//! Tick rate: none of these bodies depends on the rate (the look-ahead and the trick timings are
//! distances and animation times, and the counters count picks).
//!
//! Not reproduced on purpose: cycle charges, event delivery in the loops, stack frames (the
//! buffers `Rider_SelectAIPath` hands to register-level callees are lent guest memory,
//! `scratch::lend`), register and FCC leftovers, the VU register and accumulator leftovers,
//! and the stale argument registers of calls whose callee does not take them (the vtable pointer
//! left in `a1` of the virtual calls, the zero-argument BE calls).

use crate::abi::{set_fret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{
    DYNAMIC_SPRAY_FX, RIDER_HANDLER_STATE, read_rider_handler_state,
};
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_computer_fields, with_computer_fields};
use ssx3_game_base::race::{read_rider, with_path_info, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ----------------------------------------------------

/// `int PathData_FindNearAIPaths(set, pos, void **paths, int max, 0)` (0x26afb8).
const PATH_QUERY: u32 = 0x0026_afb8;
/// `float Path_GetClosestPoint(path, pos, out, float *t_out, hint)` (0x26a428): `f0` out.
const PATH_GET_CLOSEST: u32 = 0x0026_a428;
/// `float Path_GetClosestPointFrom(path, pos, out, search, hint, flag)` (0x26a638): `f0` out.
const PATH_GET_CLOSEST_FROM: u32 = 0x0026_a638;
/// `BELibrary_GetInstance()` (0x14dc80).
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
/// `ComputerActorRider_RollUberTrick(self)` (0x10c258).
const ROLL_UBER_TRICK: u32 = 0x0010_c258;
/// `ComputerActorRider_RollFittedTrick(self)` (0x10c320).
const ROLL_FITTED_TRICK: u32 = 0x0010_c320;
/// `ComputerActorRider_RollRandomTrick(self)` (0x10c3b8).
const ROLL_RANDOM_TRICK: u32 = 0x0010_c3b8;
/// `cDynamicSprayFX_QueueBurst(fx, ...)` (0x2e23e0).
const QUEUE_BURST: u32 = 0x002e_23e0;

// --- Guest data. ---------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals and `.lit4` constants are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The path set the AI path query searches (`D_004D33A0`).
const PATH_SET: u32 = 0x004d_33a0;

// --- Field offsets. ------------------------------------------------------------------------------

/// The rider fields handed to register-level callees (pointers into the rider) and the rider's
/// embedded interface object (vtable pointer, not a named field).
const R_POSITION: u32 = 0x110;
const R_AI_POINT_TARGET: u32 = 0x490;
const R_AI_SEARCH_DIST: u32 = 0x4c8;
const R_IFACE: u32 = 0x6c0;
/// The rider's interface object: virtual slot 7 answers the trick kind, slot 9 whether the path
/// choice is weighted (the answer 1), slot 20 the path weight.
const SLOT_TRICK_KIND: u32 = 7;
const SLOT_PATH_MODE: u32 = 9;
const SLOT_PATH_WEIGHT: u32 = 20;
/// The path cursor's "last" word a path switch resets.

/// The `RiderBase` sub-state word, its dynamic spray effect, and the replay stream's write method
/// (virtual slot 1).
#[cfg(test)]
const RB_SUB_STATE: u32 = 0xde4;
/// The size of the dynamic spray part (`+0xb40..+0xc70`), what the burst may reach through `fx`.
const DYNAMIC_SPRAY_LEN: u32 = 0x130;
const SLOT_STREAM_WRITE: u32 = 1;

/// The AI actor (`ComputerActorRider`): its rider (the `_vb$6cRider` word, read through `vbase`) and
/// the size of the AI state block saved with the rider (`ComputerFields`, `+0xdf0`).
const AI_RIDER: u32 = 0x18;
const AI_STATE_SIZE: u32 = 0x150;
/// The AI's fields the tests place by offset: the path class, the skip flag, the pick counters
/// (15 words each).
#[cfg(test)]
const AI_PATH_CLASS: u32 = 0xe00;
#[cfg(test)]
const AI_SKIP_PICK: u32 = 0xe20;
#[cfg(test)]
const AI_UBER_COUNTS: u32 = 0xeb8;
#[cfg(test)]
const AI_FITTED_COUNTS: u32 = 0xef4;
const TRICK_KINDS: i32 = 15;
const COUNT_LIMIT: i32 = 10000;
/// The animation id the trick tables answer for "no trick".
const NO_ANIM: u32 = 0x1b6;
/// The BE interface of the trick tables.
const BE_TRICK_INTERFACE: u32 = 6;

/// `.lit4`: the path weight step (`gp - 0x7ce8`), the speed below which the AI crouches fully and
/// the crouch scale above it (`gp - 0x7ddc`, `gp - 0x7dd8`), the initial best path distance
/// (`gp - 0x7c7c`).
const LIT_PATH_WEIGHT_STEP: u32 = 0x7ce8;
const LIT_CROUCH_FULL_BELOW: u32 = 0x7ddc;
const LIT_CROUCH_FAST_SCALE: u32 = 0x7dd8;
const LIT_BEST_DIST: u32 = 0x7c7c;

/// The AI pad word: the low 26 bits are kept, the crouch amount (0..31) goes into bits 26..31, and
/// bits 16 / 17 (crouch and boost) are set.
const PAD_KEEP_MASK: u32 = 0x03ff_ffff;
const PAD_CROUCH: u32 = 0x1_0000;
const PAD_BOOST: u32 = 0x2_0000;

// --- Helpers. ------------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// An FPU constant.
fn fc(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

/// A VU result as an FPU value (the bits move through `cfc2` / `mtc1`).
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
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

/// A quadword store (`sq` / `sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `vadd.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// `vsub.xyzw`.
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar.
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

// --- Rider_SelectAIPath. -------------------------------------------------------------------------

/// The lent buffers the path queries read and fill: the path list (6 words at `+0`), the closest
/// point (`+0x20`), the look-ahead position (`+0x30`), the look-ahead point of the final switch
/// (`+0x40`), the point 796 units on while scoring (`+0x50`) and the closest point's `t` (`+0x60`).
const SEL_PATHS: u32 = 0;
const SEL_CLOSEST: u32 = 0x20;
const SEL_POS: u32 = 0x30;
const SEL_FINAL_POINT: u32 = 0x40;
const SEL_POINT: u32 = 0x50;
const SEL_T_OUT: u32 = 0x60;
const SEL_BYTES: u32 = 0x70;

/// `void Rider_SelectAIPath(Rider *rider, int keep)` (0x112a50): look 796 units ahead along the
/// rider's velocity (the rider's own position when it stands still), ask the path set for the AI
/// paths near that point (up to 6), score each one that is not the current path (the current one
/// too unless `keep`) and that is not about to end (200 units before its end), and switch to the
/// best: with a weighted rider (interface slot 9 answers 1) the highest weight of slot 20,
/// otherwise the smallest distance (the closest point's and the point 796 units on from it to the
/// look-ahead position). A switch resets the cursor, re-reads the progress and the look-ahead
/// point. `keep` is the whole 64-bit register (the old body tests it whole).
pub fn rider_select_ai_path(c: &mut Cpu, rider: u32, keep: u64) -> R<()> {
    lend(c, SEL_BYTES, |c, buf| {
        select_ai_path(c, rider, keep != 0, buf)
    })
}

fn select_ai_path(c: &mut Cpu, rider: u32, keep: bool, buf: u32) -> R<()> {
    let at = |off: u32| rider.wrapping_add(off);
    let pos_at = buf.wrapping_add(SEL_POS);

    // The look-ahead position: the rider's position plus its velocity scaled to 796 units.
    let best_dist_init = lit(c, LIT_BEST_DIST);
    let (velocity, position) = read_rider(c, rider, |r| (lanes(r.velocity), lanes(r.position)));
    let length = fp(vlength(velocity));
    let look = if length.eq_s(FpuF32::ZERO) {
        position
    } else {
        let scale = fc(796.0).div(length);
        let step = vscale(velocity, VuF32(scale.0));
        vadd(position, step)
    };
    wrq(c, pos_at, look);

    c.g[T0][0] = 0;
    let found = gcall(
        c,
        PATH_QUERY,
        [PATH_SET, pos_at, buf.wrapping_add(SEL_PATHS), 6],
    )? as i32;

    let mut best: u32 = 0;
    let mut best_dist = best_dist_init;
    let mut best_weight = fc(-1.0);
    if found > 0 {
        for i in 0..found as u32 {
            let slot = buf.wrapping_add(SEL_PATHS).wrapping_add(i << 2);
            let path = rd32(c, slot);
            let current = read_rider(c, rider, |r| r.ai_path);
            if path == current && keep {
                continue;
            }

            // The closest point on the path and how far along it is.
            c.g[T0][0] = 1;
            gcall(
                c,
                PATH_GET_CLOSEST,
                [
                    path,
                    pos_at,
                    buf.wrapping_add(SEL_CLOSEST),
                    buf.wrapping_add(SEL_T_OUT),
                ],
            )?;
            let along = FpuF32(c.f[0]);
            let path_again = rd32(c, slot);
            ssx3_game_path::path_data::call_path_get_length(c, path_again)?;
            let path_length = FpuF32(c.f[0]);
            if (path_length - fc(200.0)).lt(along) {
                continue;
            }

            // The point 796 units on from the closest point.
            c.f[12] = (along + fc(796.0)).0;
            let path_again = rd32(c, slot);
            ssx3_game_bx::bxstringctor_3::call_path_get_point_at_distance(
                c,
                buf.wrapping_add(SEL_POINT),
                path_again,
                0,
                c.f[12],
            )?;
            let ahead = rdq(c, buf.wrapping_add(SEL_POINT));
            let look = rdq(c, pos_at);
            let to_ahead = vsub(look, ahead);
            let closest = rdq(c, buf.wrapping_add(SEL_CLOSEST));
            let position = read_rider(c, rider, |r| lanes(r.position));
            let to_closest = vsub(position, closest);
            let dot_ahead = fp(vdot(to_ahead, to_ahead));
            let dot_closest = fp(vdot(to_closest, to_closest));
            let dist = dot_closest + dot_ahead;

            let mode = gvcall(c, at(R_IFACE), 0, SLOT_PATH_MODE, &[])?;
            if mode == 1 {
                let weighted = rd32(c, slot);
                gvcall(c, rider, R_IFACE, SLOT_PATH_WEIGHT, &[weighted])?;
                let weight = FpuF32(c.f[0]);
                if !best_weight.lt(weight) {
                    continue;
                }
                best = rd32(c, slot);
                best_weight = weight;
            } else {
                if !dist.lt(best_dist) {
                    continue;
                }
                best = rd32(c, slot);
                best_dist = dist;
            }
            if best == read_rider(c, rider, |r| r.ai_path) {
                best = 0;
            }
        }
    }

    if best != 0 {
        // Switch to the new path: reset its cursor, find where the rider is on it, and the point
        // 796 units ahead.
        let cursor = read_rider(c, rider, |r| r.ai_path_hint);
        with_rider(c, rider, |r| r.ai_path = best);
        with_path_info(c, cursor, |p| p.node_id = -1);
        let (path, hint) = read_rider(c, rider, |r| (r.ai_path, r.ai_path_hint));
        c.g[T0][0] = sx(hint);
        c.g[T1][0] = 1;
        gcall(
            c,
            PATH_GET_CLOSEST_FROM,
            [
                path,
                at(R_POSITION),
                at(R_AI_POINT_TARGET),
                at(R_AI_SEARCH_DIST),
            ],
        )?;
        let progress = FpuF32(c.f[0]);
        c.f[12] = (progress + fc(796.0)).0;
        let point = buf.wrapping_add(SEL_FINAL_POINT);
        let path = read_rider(c, rider, |r| r.ai_path);
        with_rider(c, rider, |r| r.path_param = progress.to_f32());
        ssx3_game_bx::bxstringctor_3::call_path_get_point_at_distance(c, point, path, 0, c.f[12])?;
        let ahead = floats(rdq(c, point));
        with_rider(c, rider, |r| {
            r.intersect_pos = ahead;
            r.prev_path_param = r.path_param;
        });
    }
    Ok(())
}

// --- ComputerActorRider_GetPathClassWeight. ------------------------------------------------------

/// `float ComputerActorRider_GetPathClassWeight(ComputerActorRider *self, long a, long b, long c)`
/// (0x10d870): the weight of a path of the AI's path class (`+0xe00`, a halfword). Class 0 accepts
/// a path when `a` is set, class 1 when `b`, class 2 when `c`, any other class when
/// `(a == b) == c`; the three flags are whole 64-bit registers. An accepted path weighs
/// `(4 - number of set flags)` times the `.lit4` step, a refused one 0.
pub fn computer_actor_rider_get_path_class_weight(
    c: &mut Cpu,
    this: u32,
    a: u64,
    b: u64,
    flag_c: u64,
) -> FpuF32 {
    let class =
        read_computer_fields(c, this.wrapping_add(OWN_FIELDS), |f| f.path_difficulty) as i64;
    let accepted = match class {
        0 => a != 0,
        1 => b != 0,
        2 => flag_c != 0,
        _ => ((a ^ b) == 0) as u64 == flag_c,
    };
    if !accepted {
        return FpuF32::ZERO;
    }
    let set = (a != 0) as i32 + (b != 0) as i32 + (flag_c != 0) as i32;
    let step = lit(c, LIT_PATH_WEIGHT_STEP);
    FpuF32::from_i32(4 - set) * step
}

// --- RiderBase_ExitSubState / RiderBase_EnterSubState. -------------------------------------------

/// The `Exit` handler of each sub-state 0..13 (offset of the sub-state object in the rider base,
/// handler; 0 for a sub-state without one), from the old body's jump table at `0x456b90`.
const EXIT_SUB_STATE: [(u32, u32); 14] = [
    (0x1c0, 0x0013_1c30),
    (0x1d0, 0x0012_fe98),
    (0x1f0, 0x0012_e9b0),
    (0, 0),
    (0x210, 0x0012_fb68),
    (0x230, 0x0013_4cb0),
    (0, 0),
    (0x2b0, 0x0013_2048),
    (0x2c0, 0x0012_e690),
    (0, 0),
    (0, 0),
    (0x370, 0x0013_2f98),
    (0, 0),
    (0, 0),
];

/// The `Enter` handler of each sub-state 0..13, from the jump table at `0x456bd0`.
const ENTER_SUB_STATE: [(u32, u32); 14] = [
    (0x1c0, 0x0013_1608),
    (0x1d0, 0x0012_fc60),
    (0x1f0, 0x0012_e980),
    (0, 0),
    (0x210, 0x0012_f620),
    (0x230, 0x0013_3128),
    (0x290, 0x0012_be20),
    (0x2b0, 0x0013_1d08),
    (0x2c0, 0x0012_ca30),
    (0x350, 0x0012_f230),
    (0x360, 0x0012_c5c8),
    (0x370, 0x0013_28b0),
    (0x390, 0x0013_6268),
    (0, 0),
];

/// Call the handler of the current sub-state (`+0xde4`; 14 and above, and the states without a
/// handler, do nothing) on the sub-state object. The old body copies `self` into `a2` and leaves
/// `a1` and `a3` alone: the handler gets `(object, a1, self, a3)`.
fn call_sub_state(c: &mut Cpu, this: u32, table: &[(u32, u32); 14], a1: u32, a3: u32) -> R<()> {
    let state = read_rider_handler_state(c, this.wrapping_add(RIDER_HANDLER_STATE), |s| {
        s.control_state
    }) as u32 as usize;
    if let Some(&(off, f)) = table.get(state)
        && f != 0
    {
        let part = this.wrapping_add(off);
        c.lend_span(part, sub_state_len(off), |c| {
            gcall(c, f, [part, a1, this, a3])
        })?;
    }
    Ok(())
}

/// The size of the sub-state part at handler offset `off` (what its handler may reach through its
/// `this`): the distance to the next part.
fn sub_state_len(off: u32) -> u32 {
    match off {
        0x230 => 0x60,
        0x2c0 => 0x90,
        0x1d0 | 0x1f0 | 0x210 | 0x290 | 0x370 => 0x20,
        _ => 0x10,
    }
}

/// `void RiderBase_ExitSubState(RiderBase *self, ...)` (0x111578): the `Exit` of the current
/// sub-state.
pub fn rider_base_exit_sub_state(c: &mut Cpu, this: u32, a1: u32, a3: u32) -> R<()> {
    call_sub_state(c, this, &EXIT_SUB_STATE, a1, a3)
}

/// `void RiderBase_EnterSubState(RiderBase *self, ...)` (0x111630): the `Enter` of the current
/// sub-state.
pub fn rider_base_enter_sub_state(c: &mut Cpu, this: u32, a1: u32, a3: u32) -> R<()> {
    call_sub_state(c, this, &ENTER_SUB_STATE, a1, a3)
}

// --- RiderBase_TriggerDynamicSpray. --------------------------------------------------------------

/// `void RiderBase_TriggerDynamicSpray(RiderBase *self, ...)` (0x111aa0): queue a burst on the
/// rider's dynamic spray effect (`self + 0xb40`, `t0 = 0`); `a1`..`a3` are left as the caller had
/// them and reach the callee.
pub fn rider_base_trigger_dynamic_spray(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    a2: u32,
    a3: u32,
) -> R<()> {
    c.g[T0][0] = 0;
    let fx = this.wrapping_add(DYNAMIC_SPRAY_FX);
    c.lend_span(fx, DYNAMIC_SPRAY_LEN, |c| {
        gcall(c, QUEUE_BURST, [fx, a1, a2, a3])
    })?;
    Ok(())
}

// --- ComputerActorRider_SaveState. ---------------------------------------------------------------

/// `void ComputerActorRider_SaveState(ComputerActorRider *self, Stream *stream)` (0x10a898): the
/// rider base saves its state, then the AI state block (`self + 0xdf0`, 0x150 bytes) goes through
/// the stream's write method (virtual slot 1).
pub fn computer_actor_rider_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    crate::computer_5::call_rider_base_save_state(c, this, stream)?;
    let state = this.wrapping_add(OWN_FIELDS);
    c.peek_span(state, AI_STATE_SIZE, |c| {
        gvcall(c, stream, 0, SLOT_STREAM_WRITE, &[state, AI_STATE_SIZE])
    })?;
    Ok(())
}

// --- ComputerActorRider_CrouchAndBoost. ----------------------------------------------------------

/// `void ComputerActorRider_CrouchAndBoost(ComputerActorRider *self, Pad *pad)` (0x10c140): press
/// crouch and boost on the AI's pad, with a crouch amount of 31 (scaled by the `.lit4` 0.97 when
/// the rider's speed is at least the `.lit4` 833.33). The speed is the VU0 length of the rider's
/// velocity (Q, as the old body).
pub fn computer_actor_rider_crouch_and_boost(c: &mut Cpu, this: u32, pad: u32) {
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    let full_below = lit(c, LIT_CROUCH_FULL_BELOW);
    let velocity = read_rider(c, rider, |r| lanes(r.velocity));
    let speed = fp(vlength(velocity));
    let mut scale = lit(c, LIT_CROUCH_FAST_SCALE);
    if speed.lt(full_below) {
        scale = FpuF32::ONE;
    }
    let amount = scale * fc(31.0);
    let level = amount.to_i32() as u32;
    let word = rd32(c, pad) & PAD_KEEP_MASK;
    wr32(c, pad, word | (level << 26) | PAD_CROUCH | PAD_BOOST);
}

// --- ComputerActorRider_ChooseTrick. -------------------------------------------------------------

/// `int ComputerActorRider_ChooseTrick(ComputerActorRider *ai, float height)` (0x10cad8): the trick
/// to start at `height` above the ground, or -1. No pick when the AI is told to skip (`+0xe20`) and
/// is below 1 unit, at or below 0.75 units, or at exactly 100 units; otherwise the uber, the
/// fitted and the random trick are rolled in turn, and the first roll that succeeds picks (its
/// picker may still answer -1, which moves on to the next roll). The pickers get the height in
/// `f12`.
pub fn computer_actor_rider_choose_trick(c: &mut Cpu, this: u32, height: FpuF32) -> R<u32> {
    const NONE: u32 = u32::MAX;
    let skip = read_computer_fields(c, this.wrapping_add(OWN_FIELDS), |f| f.to_rail);
    if skip != 0 && height.lt(fc(1.0)) {
        return Ok(NONE);
    }
    if !fc(0.75).lt(height) || height.eq_s(fc(100.0)) {
        return Ok(NONE);
    }

    let mut pick = NONE;
    if gcall(c, ROLL_UBER_TRICK, [this])? != 0 {
        pick = call_computer_actor_rider_pick_uber_trick(c, this, height.0)?;
    }
    if pick != NONE {
        return Ok(pick);
    }
    if gcall(c, ROLL_FITTED_TRICK, [this])? != 0 {
        pick = call_computer_actor_rider_pick_fitted_trick(c, this, height.0)?;
    }
    if pick != NONE {
        return Ok(pick);
    }
    if gcall(c, ROLL_RANDOM_TRICK, [this])? != 0 {
        pick = crate::computer_8::call_computer_actor_rider_pick_random_trick(c, this, height.0)?;
    }
    Ok(pick)
}

// --- The two trick pickers. ----------------------------------------------------------------------

/// The BE trick-table interface and the rider's trick skill factor (the divisor of the animation
/// times).
fn trick_tables(c: &mut Cpu, this: u32) -> R<(u32, FpuF32)> {
    let _instance = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    let iface = ssx3_game_be::library::call_be_library_get_interface(c, BE_TRICK_INTERFACE)?;
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    crate::rider_16::call_rider_get_trick_skill_factor(c, rider)?;
    Ok((iface, FpuF32(c.f[0])))
}

/// The rider interface's trick kind (virtual slot 7 of `rider + 0x6c0`).
fn trick_kind(c: &mut Cpu, rider: u32) -> R<u32> {
    gvcall(c, rider.wrapping_add(R_IFACE), 0, SLOT_TRICK_KIND, &[])
}

/// Whether the rider's trick level (`+0x2f4`) is 5 or more (the "uber" argument of the animation
/// table).
fn high_level(c: &mut Cpu, this: u32) -> u32 {
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    (read_rider(c, rider, |r| r.uber_level) >= 5) as u32
}

/// The three animation times of trick `index` with animation `anim`, each divided by the skill
/// factor: the field-0 animation's first trigger time (`a`), the trick animation's first (`b`) and
/// second (`end`) trigger times.
fn trick_times(
    c: &mut Cpu,
    this: u32,
    _iface: u32,
    skill: FpuF32,
    index: u32,
    anim: u32,
) -> R<(FpuF32, FpuF32, FpuF32)> {
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    let _kind = trick_kind(c, rider)?;
    let anim2 = ssx3_game_be::beintbagt::call_bebagtint_get_trick_field0(c, index)?;
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    let ctl = read_rider(c, rider, |r| r.rider_anim);
    ssx3_game_animation::rideranimbase::call_anim_controller_get_current_anim_trigger_time(
        c, ctl, anim2, 1,
    )?;
    let a = FpuF32(c.f[0]).div(skill);
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    let ctl = read_rider(c, rider, |r| r.rider_anim);
    ssx3_game_animation::rideranimbase::call_anim_controller_get_current_anim_trigger_time(
        c, ctl, anim, 1,
    )?;
    let b = FpuF32(c.f[0]).div(skill);
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    let ctl = read_rider(c, rider, |r| r.rider_anim);
    ssx3_game_animation::rideranimbase::call_anim_controller_get_current_anim_trigger_time(
        c, ctl, anim, 2,
    )?;
    let end = FpuF32(c.f[0]).div(skill);
    Ok((a, b, end))
}

/// Whether trick `index` fits the height (`end + a < height`) and has been picked less often than
/// the best so far (the uber or the fitted counter at `index` `< best`); when it does, record it
/// (the picked flag set to 1, the wait `end - b` and the slack `height - sum`) and answer the new
/// best count.
fn record_pick(
    c: &mut Cpu,
    this: u32,
    uber: bool,
    index: u32,
    best: i32,
    height: FpuF32,
    times: (FpuF32, FpuF32, FpuF32),
) -> Option<i32> {
    let (a, b, end) = times;
    let sum = end + a;
    if !sum.lt(height) {
        return None;
    }
    with_computer_fields(c, this.wrapping_add(OWN_FIELDS), |f| {
        let counts = if uber {
            &f.uber_history_counter
        } else {
            &f.tweak_history_counter
        };
        let count = counts[index as usize];
        if count >= best {
            return None;
        }
        if uber {
            f.is_uber = 1;
        } else {
            f.is_tweak = 1;
        }
        f.hold_to_land_time = (end - b).to_f32();
        f.grab_end_time = (height - sum).to_f32();
        Some(count)
    })
}

/// Count the pick of trick `found` (nothing for -1 or an index past the table).
fn count_pick(c: &mut Cpu, this: u32, uber: bool, found: i32) {
    if found != -1 && found < TRICK_KINDS {
        with_computer_fields(c, this.wrapping_add(OWN_FIELDS), |f| {
            let counts = if uber {
                &mut f.uber_history_counter
            } else {
                &mut f.tweak_history_counter
            };
            let n = &mut counts[found as usize];
            *n = n.wrapping_add(1);
        });
    }
}

/// `int ComputerActorRider_PickFittedTrick(ComputerActorRider *self, float height)` (0x10cd20): the
/// least used fitted trick (indices 1..14) whose animation fits in `height` (`end + a < height`):
/// kinds whose table animation is the "none" id are skipped, and while the rider's trick skill
/// (`+0x2f0`) is positive so are those with a trick-level alternative. Records the pick (`+0xe28`
/// set, the wait and slack), counts it in `+0xef4` and answers its index, or -1.
pub fn computer_actor_rider_pick_fitted_trick(c: &mut Cpu, this: u32, height: FpuF32) -> R<u32> {
    with_computer_fields(c, this.wrapping_add(OWN_FIELDS), |f| {
        f.is_uber = 0;
        f.grab_start_time = height.to_f32();
    });
    let mut found: i32 = -1;
    let mut best: i32 = COUNT_LIMIT;
    let (iface, skill) = trick_tables(c, this)?;
    for index in 1..TRICK_KINDS as u32 {
        let rider = vbase(c, this.wrapping_add(AI_RIDER));
        let _kind = trick_kind(c, rider)?;
        let anim = ssx3_game_be::beintbagt::call_bebagtint_get_trick_field6(c, index)?;
        if anim == NO_ANIM {
            continue;
        }
        let rider = vbase(c, this.wrapping_add(AI_RIDER));
        let alt = if read_rider(c, rider, |r| r.uber_flags) & 1 != 0 {
            let kind = trick_kind(c, rider)?;
            let level = high_level(c, this);
            ssx3_game_be::beintbagt::call_bebagt_int_get_trick_anim(c, iface, kind, index, level)?
        } else {
            NO_ANIM
        };
        let rider = vbase(c, this.wrapping_add(AI_RIDER));
        let skill_now = FpuF32::from_f32(read_rider(c, rider, |r| r.uber_timer));
        if FpuF32::ZERO.lt(skill_now) && alt != NO_ANIM {
            continue;
        }
        let times = trick_times(c, this, iface, skill, index, anim)?;
        if let Some(count) = record_pick(c, this, false, index, best, height, times) {
            found = index as i32;
            best = count;
        }
    }
    count_pick(c, this, false, found);
    Ok(found as u32)
}

/// `int ComputerActorRider_PickUberTrick(ComputerActorRider *self, float height)` (0x10cf68): the
/// least used uber trick (indices 0..14) whose animation fits in `height`; -1 at once when the
/// rider's trick skill (`+0x2f0`) is not positive. Records the pick (`+0xe24` set, the wait and
/// slack), counts it in `+0xeb8` and answers its index, or -1.
pub fn computer_actor_rider_pick_uber_trick(c: &mut Cpu, this: u32, height: FpuF32) -> R<u32> {
    with_computer_fields(c, this.wrapping_add(OWN_FIELDS), |f| f.is_tweak = 0);
    let rider = vbase(c, this.wrapping_add(AI_RIDER));
    let skill_now = FpuF32::from_f32(read_rider(c, rider, |r| r.uber_timer));
    if skill_now.le(FpuF32::ZERO) {
        return Ok(u32::MAX);
    }
    with_computer_fields(c, this.wrapping_add(OWN_FIELDS), |f| {
        f.grab_start_time = height.to_f32()
    });
    let mut found: i32 = -1;
    let mut best: i32 = COUNT_LIMIT;
    let (iface, skill) = trick_tables(c, this)?;
    for index in 0..TRICK_KINDS as u32 {
        let rider = vbase(c, this.wrapping_add(AI_RIDER));
        let kind = trick_kind(c, rider)?;
        let level = high_level(c, this);
        let anim =
            ssx3_game_be::beintbagt::call_bebagt_int_get_trick_anim(c, iface, kind, index, level)?;
        if anim == NO_ANIM {
            continue;
        }
        let times = trick_times(c, this, iface, skill, index, anim)?;
        if let Some(count) = record_pick(c, this, true, index, best, height, times) {
            found = index as i32;
            best = count;
        }
    }
    count_pick(c, this, true, found);
    Ok(found as u32)
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Put the caller's return address back (nothing if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_ret(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_select_ai_path(c: &mut Cpu) {
    adapt(c, e_rider_select_ai_path)
}

fn e_rider_select_ai_path(c: &mut Cpu, a: &Args) -> Done {
    rider_select_ai_path(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_get_path_class_weight(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_get_path_class_weight)
}

fn e_computer_actor_rider_get_path_class_weight(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(computer_actor_rider_get_path_class_weight(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )))
}

fn a_rider_base_exit_sub_state(c: &mut Cpu) {
    adapt(c, e_rider_base_exit_sub_state)
}

fn e_rider_base_exit_sub_state(c: &mut Cpu, a: &Args) -> Done {
    rider_base_exit_sub_state(c, a.w(0), a.w(1), a.w(3))?;
    Ok(Out::VOID)
}

fn a_rider_base_enter_sub_state(c: &mut Cpu) {
    adapt(c, e_rider_base_enter_sub_state)
}

fn e_rider_base_enter_sub_state(c: &mut Cpu, a: &Args) -> Done {
    rider_base_enter_sub_state(c, a.w(0), a.w(1), a.w(3))?;
    Ok(Out::VOID)
}

fn a_rider_base_trigger_dynamic_spray(c: &mut Cpu) {
    adapt(c, e_rider_base_trigger_dynamic_spray)
}

fn e_rider_base_trigger_dynamic_spray(c: &mut Cpu, a: &Args) -> Done {
    rider_base_trigger_dynamic_spray(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_save_state(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_save_state)
}

fn e_computer_actor_rider_save_state(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_save_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_computer_actor_rider_crouch_and_boost(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_crouch_and_boost)
}

fn e_computer_actor_rider_crouch_and_boost(c: &mut Cpu, a: &Args) -> Done {
    computer_actor_rider_crouch_and_boost(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_computer_actor_rider_choose_trick(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_choose_trick)
}

fn e_computer_actor_rider_choose_trick(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_choose_trick(
        c,
        a.w(0),
        a.f(0),
    )?))
}

fn a_computer_actor_rider_pick_fitted_trick(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_pick_fitted_trick)
}

fn e_computer_actor_rider_pick_fitted_trick(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_pick_fitted_trick(
        c,
        a.w(0),
        a.f(0),
    )?))
}

fn a_computer_actor_rider_pick_uber_trick(c: &mut Cpu) {
    adapt(c, e_computer_actor_rider_pick_uber_trick)
}

fn e_computer_actor_rider_pick_uber_trick(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(computer_actor_rider_pick_uber_trick(
        c,
        a.w(0),
        a.f(0),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// ComputerActorRider_CrouchAndBoost called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_crouch_and_boost(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010c140;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_crouch_and_boost)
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
        computer_actor_rider_crouch_and_boost(c, x0, x1);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_SelectAIPath called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_select_ai_path(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00112a50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_select_ai_path)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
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
        let r = rider_select_ai_path(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBase_ExitSubState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_exit_sub_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00111578;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_exit_sub_state)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, 0, x3]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_base_exit_sub_state(c, x0, x1, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBase_EnterSubState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_enter_sub_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00111630;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_enter_sub_state)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, 0, x3]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_base_enter_sub_state(c, x0, x1, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBase_TriggerDynamicSpray called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_trigger_dynamic_spray(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00111aa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_trigger_dynamic_spray)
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
        let r = rider_base_trigger_dynamic_spray(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_ChooseTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_choose_trick(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010cad8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_choose_trick)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = computer_actor_rider_choose_trick(c, x0, ssx3_game_base::ps2f::FpuF32(f0));
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_PickFittedTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_pick_fitted_trick(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010cd20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_pick_fitted_trick)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = computer_actor_rider_pick_fitted_trick(c, x0, ssx3_game_base::ps2f::FpuF32(f0));
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_PickUberTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_pick_uber_trick(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010cf68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_pick_uber_trick)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = computer_actor_rider_pick_uber_trick(c, x0, ssx3_game_base::ps2f::FpuF32(f0));
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ComputerActorRider_GetPathClassWeight called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_computer_actor_rider_get_path_class_weight(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010d870;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_computer_actor_rider_get_path_class_weight)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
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
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = computer_actor_rider_get_path_class_weight(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        set_fret(c, v);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_a898,
        a_computer_actor_rider_save_state,
        "ComputerActorRider_SaveState",
    ),
    (
        0x0010_c140,
        a_computer_actor_rider_crouch_and_boost,
        "ComputerActorRider_CrouchAndBoost",
    ),
    (
        0x0010_cad8,
        a_computer_actor_rider_choose_trick,
        "ComputerActorRider_ChooseTrick",
    ),
    (
        0x0010_cd20,
        a_computer_actor_rider_pick_fitted_trick,
        "ComputerActorRider_PickFittedTrick",
    ),
    (
        0x0010_cf68,
        a_computer_actor_rider_pick_uber_trick,
        "ComputerActorRider_PickUberTrick",
    ),
    (
        0x0010_d870,
        a_computer_actor_rider_get_path_class_weight,
        "ComputerActorRider_GetPathClassWeight",
    ),
    (
        0x0011_1578,
        a_rider_base_exit_sub_state,
        "RiderBase_ExitSubState",
    ),
    (
        0x0011_1630,
        a_rider_base_enter_sub_state,
        "RiderBase_EnterSubState",
    ),
    (
        0x0011_1aa0,
        a_rider_base_trigger_dynamic_spray,
        "RiderBase_TriggerDynamicSpray",
    ),
    (0x0011_2a50, a_rider_select_ai_path, "Rider_SelectAIPath"),
];

#[cfg(test)]
mod tests {
    use super::*;
    const R_VELOCITY: u32 = 0x1e0;
    const R_TRICK_SKILL: u32 = 0x2f0;
    const R_TRICK_LEVEL: u32 = 0x2f4;
    const R_ANIM_CTL: u32 = 0x784;
    const R_AI_PATH: u32 = 0xab8;
    const R_AI_PATH_CURSOR: u32 = 0xabc;
    const R_TRICK_FLAGS: u32 = 0xb2c;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, SP as STACK, fill, put_vec};

    /// The gate word of this unit's fakes (the real bodies run when it is off); the words where
    /// the wrappers store `f0` and `v0` and the call counters of the fakes live in the fixture
    /// range.
    const GATE: u32 = DATA + 0x6700;
    const MAGIC: u32 = 0x5e07_0070;
    const RESF: u32 = DATA + 0x3f000;
    const RES: u32 = DATA + 0x3f008;
    const CNT: u32 = DATA + 0x3f040;
    /// Fixture data (`DATA + 0x10000..0x40000`): the answers the fakes give.
    const ANS: u32 = DATA + 0x30000;
    const A_COUNT: u32 = ANS;
    const A_CLOSEST_FROM: u32 = ANS + 4;
    const A_INST: u32 = ANS + 8;
    const A_IFACE: u32 = ANS + 12;
    const A_SKILL: u32 = ANS + 16;
    const A_ROLL_UBER: u32 = ANS + 20;
    const A_ROLL_FITTED: u32 = ANS + 24;
    const A_ROLL_RANDOM: u32 = ANS + 28;
    const A_PICK_UBER: u32 = ANS + 32;
    const A_PICK_FITTED: u32 = ANS + 36;
    const A_PICK_RANDOM: u32 = ANS + 40;
    /// Tables the fakes index by their call counter.
    const T_PATHS: u32 = ANS + 0x40;
    const T_LEN: u32 = ANS + 0x60;
    const T_ALONG: u32 = ANS + 0x70;
    const T_OUT: u32 = ANS + 0x80;
    const T_MODE: u32 = ANS + 0xc0;
    const T_WEIGHT: u32 = ANS + 0xd0;
    const T_KIND: u32 = ANS + 0x100;
    const T_ANIM: u32 = ANS + 0x140;
    const T_ALT: u32 = ANS + 0x180;
    const T_FIELD0: u32 = ANS + 0x1c0;
    const T_TIME: u32 = ANS + 0x200;
    const T_POINT: u32 = ANS + 0x300;
    /// The objects.
    const F: u32 = DATA + 0x10000;
    const RIDER: u32 = F;
    const AI: u32 = F + 0x2000;
    const PATHS: u32 = F + 0x4000;
    const CURSOR: u32 = F + 0x4100;
    const VT_RIDER: u32 = F + 0x4200;
    const STREAM: u32 = F + 0x4400;
    const VT_STREAM: u32 = F + 0x4500;
    const PAD: u32 = F + 0x4600;
    const SPRAY: u32 = F + 0x4700;
    const CTL: u32 = F + 0x4800;
    /// Guest functions with an override slot, used as the targets of the virtual methods.
    const FN_V7: u32 = 0x0010_c1d0;
    const FN_MODE: u32 = 0x0010_d8f8;
    const FN_WEIGHT: u32 = 0x0010_d9e8;
    const FN_WRITE: u32 = 0x0011_1538;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A `.lit4` word's address (`gp - off`).
    fn lit_at(off: u32) -> u32 {
        GP_BASE - off
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i].to_bits()
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 10 == 0 {
            r.edge_f32()
        } else {
            pickf(
                r,
                &[
                    0.0, -0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 199.0, 200.0, 201.0, 300.0,
                    499.0, 500.0, 501.0, 800.0, 1000.0, 5.0, -2.5,
                ],
            )
        }
    }

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RESF, v);
            }
        };
    }

    /// About half of the runs (a hash of the seed, so it does not follow the fixtures' cases):
    /// when the actor names `RIDER`, its `_vb$6cRider` word is a live typed word with wrong bytes
    /// behind it (after every raw write of the fixture).
    fn maybe_adopt_vbase(c: &mut Cpu, seed: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 && c.bus.read32(AI + AI_RIDER) == RIDER {
            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, AI + AI_RIDER);
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the stack
    /// window zeroed (words the old body reads but never writes), then `fix`, then
    /// [`maybe_adopt_vbase`].
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0070_0000 ^ entry as u64, 0);
                c.pc = entry;
                for a in (STACK - 0x400..STACK).step_by(4) {
                    c.bus.write32(a, 0);
                }
                c.bus.write32(RESF, 0);
                c.bus.write64(RES, 0);
                fix(c, &mut r, seed);
                maybe_adopt_vbase(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ---------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    /// The next call index of fake counter `k`.
    fn next_call(c: &mut Cpu, k: u32) -> u32 {
        let n = c.bus.read32(CNT + 4 * k);
        c.bus.write32(CNT + 4 * k, n + 1);
        n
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

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
                for k in 0..16 {
                    c.bus.write32(CNT + 4 * k, 0);
                }
            }
        };
    }

    gated_fakes! {
        fake_query s07 OVERRIDE_0026AFB8 f_0026afb8__generated |c| {
            let out = c.g[A2][0] as u32;
            for i in 0..6 {
                let p = c.bus.read32(T_PATHS + 4 * i);
                c.bus.write32(out + 4 * i, p);
            }
            let n = c.bus.read32(A_COUNT);
            answer(c, n)
        };
        fake_closest s07 OVERRIDE_0026A428 f_0026a428__generated |c| {
            let n = next_call(c, 0);
            let out = c.g[A2][0] as u32;
            let base = T_OUT + 16 * (n % 4);
            let w = [
                c.bus.read32(base),
                c.bus.read32(base + 4),
                c.bus.read32(base + 8),
                c.bus.read32(base + 12),
            ];
            put_vec(c, out, w);
            let v = c.bus.read32(T_ALONG + 4 * (n % 4));
            answer_f(c, v)
        };
        fake_length s07 OVERRIDE_0026AC48 f_0026ac48__generated |c| {
            let k = (c.g[A0][0] as u32).wrapping_sub(PATHS) / 0x10;
            let v = c.bus.read32(T_LEN + 4 * (k & 3));
            answer_f(c, v)
        };
        fake_point s07 OVERRIDE_0026AB20 f_0026ab20__generated |c| {
            let n = next_call(c, 1);
            let out = c.g[A0][0] as u32;
            let base = T_POINT + 12 * (n % 4);
            let w = [
                c.f[12],
                c.bus.read32(base),
                c.bus.read32(base + 4),
                c.bus.read32(base + 8),
            ];
            put_vec(c, out, w);
            answer(c, 0)
        };
        fake_closest_from s07 OVERRIDE_0026A638 f_0026a638__generated |c| {
            let v = c.bus.read32(A_CLOSEST_FROM);
            answer_f(c, v)
        };
        fake_mode s00 OVERRIDE_0010D8F8 f_0010d8f8__generated |c| {
            let n = next_call(c, 2);
            let v = c.bus.read32(T_MODE + 4 * (n % 4));
            answer(c, v)
        };
        fake_weight s00 OVERRIDE_0010D9E8 f_0010d9e8__generated |c| {
            let n = next_call(c, 3);
            let v = c.bus.read32(T_WEIGHT + 4 * (n % 4));
            answer_f(c, v)
        };
        fake_save_base s00 OVERRIDE_00111AC0 f_00111ac0__generated |c| answer(c, 0);
        fake_write s00 OVERRIDE_00111538 f_00111538__generated |c| answer(c, 0);
        fake_burst s09 OVERRIDE_002E23E0 f_002e23e0__generated |c| answer(c, 0);
        fake_roll_uber s00 OVERRIDE_0010C258 f_0010c258__generated |c| {
            let v = c.bus.read32(A_ROLL_UBER);
            answer(c, v)
        };
        fake_roll_fitted s00 OVERRIDE_0010C320 f_0010c320__generated |c| {
            let v = c.bus.read32(A_ROLL_FITTED);
            answer(c, v)
        };
        fake_roll_random s00 OVERRIDE_0010C3B8 f_0010c3b8__generated |c| {
            let v = c.bus.read32(A_ROLL_RANDOM);
            answer(c, v)
        };
        fake_pick_uber s00 OVERRIDE_0010CF68 f_0010cf68__generated |c| {
            let v = c.bus.read32(A_PICK_UBER);
            answer(c, v)
        };
        fake_pick_fitted s00 OVERRIDE_0010CD20 f_0010cd20__generated |c| {
            let v = c.bus.read32(A_PICK_FITTED);
            answer(c, v)
        };
        fake_pick_random s00 OVERRIDE_0010CBE0 f_0010cbe0__generated |c| {
            let v = c.bus.read32(A_PICK_RANDOM);
            answer(c, v)
        };
        fake_be_inst s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = c.bus.read32(A_INST);
            answer(c, v)
        };
        fake_be_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let v = c.bus.read32(A_IFACE);
            answer(c, v)
        };
        fake_skill s00 OVERRIDE_00120038 f_00120038__generated |c| {
            let v = c.bus.read32(A_SKILL);
            answer_f(c, v)
        };
        fake_kind s00 OVERRIDE_0010C1D0 f_0010c1d0__generated |c| {
            let n = next_call(c, 4);
            let v = c.bus.read32(T_KIND + 4 * (n % 16));
            answer(c, v)
        };
        fake_field6 s01 OVERRIDE_00150138 f_00150138__generated |c| {
            let n = next_call(c, 5);
            let v = c.bus.read32(T_ANIM + 4 * (n % 16));
            answer(c, v)
        };
        fake_trick_anim s01 OVERRIDE_00150198 f_00150198__generated |c| {
            let n = next_call(c, 6);
            let v = c.bus.read32(T_ALT + 4 * (n % 16));
            answer(c, v)
        };
        fake_field0 s01 OVERRIDE_001500D8 f_001500d8__generated |c| {
            let n = next_call(c, 7);
            let v = c.bus.read32(T_FIELD0 + 4 * (n % 16));
            answer(c, v)
        };
        // The sub-state Enter handlers the jump-table arms reach (their real bodies loop on
        // fixture data).
        fake_enter_00131608 s00 OVERRIDE_00131608 f_00131608__generated |c| answer(c, 0);
        fake_enter_0012fc60 s00 OVERRIDE_0012FC60 f_0012fc60__generated |c| answer(c, 0);
        fake_enter_0012e980 s00 OVERRIDE_0012E980 f_0012e980__generated |c| answer(c, 0);
        fake_enter_0012f620 s00 OVERRIDE_0012F620 f_0012f620__generated |c| answer(c, 0);
        fake_enter_00133128 s01 OVERRIDE_00133128 f_00133128__generated |c| answer(c, 0);
        fake_enter_0012be20 s00 OVERRIDE_0012BE20 f_0012be20__generated |c| answer(c, 0);
        fake_enter_00131d08 s00 OVERRIDE_00131D08 f_00131d08__generated |c| answer(c, 0);
        fake_enter_0012ca30 s00 OVERRIDE_0012CA30 f_0012ca30__generated |c| answer(c, 0);
        fake_enter_0012f230 s00 OVERRIDE_0012F230 f_0012f230__generated |c| answer(c, 0);
        fake_enter_0012c5c8 s00 OVERRIDE_0012C5C8 f_0012c5c8__generated |c| answer(c, 0);
        fake_enter_001328b0 s01 OVERRIDE_001328B0 f_001328b0__generated |c| answer(c, 0);
        fake_enter_00136268 s01 OVERRIDE_00136268 f_00136268__generated |c| answer(c, 0);
        fake_time s10 OVERRIDE_00312820 f_00312820__generated |c| {
            let n = next_call(c, 8);
            let v = c.bus.read32(T_TIME + 4 * (n % 32));
            answer_f(c, v)
        };
    }

    /// The given slots of the vtable at `vt` (`{ short delta; short; fn }`, each at a random
    /// aligned `this` delta) pointing at the given functions.
    fn put_vt(c: &mut Cpu, r: &mut Rng, vt: u32, slots: &[(u32, u32)]) {
        for &(slot, f) in slots {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(vt + slot * 8, delta as u16);
            put32(c, vt + slot * 8 + 4, f);
        }
    }

    // --- Rider_SelectAIPath. -----------------------------------------------------------------------

    /// Every branch: the velocity zero (the rider's own position) or not; no paths found, a
    /// negative count, one to six; the current path in the list with `keep` (skipped) or not
    /// (zero, one, upper-half-only); the path length minus 200 below or above the closest point's
    /// distance; the interface's mode 1 (the weight beats the best or not) or not (the distance
    /// beats the best or not); the best being the current path (reset to none); and the final
    /// switch (the cursor's last word reset, the progress and look-ahead point re-read).
    #[test]
    fn rider_select_ai_path_boundary() {
        run(a_rider_select_ai_path, 0x0011_2a50, 3000, &|c, r, _| {
            arm(c);
            fill(c, r, RIDER, 0x400);
            fill(c, r, CURSOR, 0x10);
            let pool = [0.0, 1.0, -1.0, 5.0, 100.0, -60.0, 300.0];
            let velocity = if r.next_u32() % 4 == 0 {
                [0; 4]
            } else {
                [rf(r), rf(r), rf(r), 0]
            };
            put_vec(c, RIDER + R_VELOCITY, velocity);
            put_vec(
                c,
                RIDER + R_POSITION,
                [pickf(r, &pool), pickf(r, &pool), pickf(r, &pool), rf(r)],
            );
            put32(c, RIDER + R_IFACE, VT_RIDER);
            put_vt(
                c,
                r,
                VT_RIDER,
                &[(SLOT_PATH_MODE, FN_MODE), (SLOT_PATH_WEIGHT, FN_WEIGHT)],
            );
            put32(c, RIDER + R_AI_PATH_CURSOR, CURSOR);
            let paths = [PATHS, PATHS + 0x10, PATHS + 0x20, PATHS + 0x30];
            put32(
                c,
                RIDER + R_AI_PATH,
                pick(r, &[PATHS, PATHS + 0x10, 0, 0x1234]),
            );
            for i in 0..6 {
                put32(c, T_PATHS + 4 * i, pick(r, &paths));
            }
            put32(c, A_COUNT, pick(r, &[0, 1, 2, 3, 4, 6, 0xffff_ffff, 5]));
            for i in 0..4 {
                put32(
                    c,
                    T_LEN + 4 * i,
                    pickf(r, &[100.0, 199.0, 300.0, 1000.0, 5000.0]),
                );
                put32(
                    c,
                    T_ALONG + 4 * i,
                    pickf(r, &[0.0, 50.0, 100.0, 500.0, 1000.0, 4000.0]),
                );
                put32(c, T_MODE + 4 * i, pick(r, &[0, 1, 1, 2]));
                put32(
                    c,
                    T_WEIGHT + 4 * i,
                    pickf(r, &[-2.0, -0.5, 0.0, 1.0, 3.0, 7.0]),
                );
                for k in 0..4 {
                    put32(c, T_OUT + 16 * i + 4 * k, rf(r));
                }
                for k in 0..3 {
                    put32(c, T_POINT + 12 * i + 4 * k, rf(r));
                }
            }
            put32(c, A_CLOSEST_FROM, rf(r));
            put32(
                c,
                lit_at(LIT_BEST_DIST),
                pickf(r, &[1.0e37, 1.0e5, 1000.0, 1.0e38]),
            );
            let keep = pick(r, &[0, 1, 5, 0xffff_ffff]);
            args(c, &[RIDER, keep]);
            if r.next_u32() % 5 == 0 {
                // A nonzero upper half with a zero lower half (the old body tests it whole).
                c.g[A1][0] = 0x1_0000_0000;
            }
        });
    }

    // --- ComputerActorRider_GetPathClassWeight. ---------------------------------------------------

    /// Every class (0, 1, 2, others and negative ones) with every flag combination (zero, one,
    /// other values, and upper-half-only words), the `(a == b) == c` rule with `c` zero, one and
    /// another value.
    #[test]
    fn get_path_class_weight_boundary() {
        store_f0!(t, a_computer_actor_rider_get_path_class_weight);
        run(t, 0x0010_d870, 1200, &|c, r, _| {
            fill(c, r, AI, 0x400);
            let class = pick(r, &[0, 1, 2, 3, 4, 0xffff, 0x8000, 0x7fff]);
            c.bus.write16(AI + AI_PATH_CLASS, class as u16);
            put32(
                c,
                lit_at(LIT_PATH_WEIGHT_STEP),
                pickf(r, &[0.0166667, 1.0, 0.5, 3.0]),
            );
            let flags: [u64; 7] = [0, 1, 2, 0x1_0000_0000, 0xffff_ffff, u64::MAX, 0x8000_0000];
            let f = |r: &mut Rng| flags[r.next_u32() as usize % flags.len()];
            let a = f(r);
            // Make the flags equal now and then, and `c` a boolean.
            let b = if r.next_u32() % 3 == 0 { a } else { f(r) };
            let third = if r.next_u32() % 2 == 0 {
                (a == b) as u64
            } else {
                f(r)
            };
            args(c, &[AI]);
            c.g[A1][0] = a;
            c.g[A2][0] = b;
            c.g[A3][0] = third;
        });
    }

    // --- RiderBase_ExitSubState / EnterSubState. --------------------------------------------------

    /// The old bodies' jump tables (`.rodata` is zero in the test machine).
    fn put_tables(c: &mut Cpu) {
        let tables: [(u32, [u32; 14]); 2] = [
            (
                0x0045_6b90,
                [
                    0x0011_15ac,
                    0x0011_15bc,
                    0x0011_15cc,
                    0x0011_1624,
                    0x0011_15dc,
                    0x0011_15ec,
                    0x0011_1624,
                    0x0011_15fc,
                    0x0011_160c,
                    0x0011_1624,
                    0x0011_1624,
                    0x0011_161c,
                    0x0011_1624,
                    0x0011_1624,
                ],
            ),
            (
                0x0045_6bd0,
                [
                    0x0011_1664,
                    0x0011_1674,
                    0x0011_1684,
                    0x0011_171c,
                    0x0011_1694,
                    0x0011_16a4,
                    0x0011_16b4,
                    0x0011_16c4,
                    0x0011_16d4,
                    0x0011_16e4,
                    0x0011_16f4,
                    0x0011_1704,
                    0x0011_1714,
                    0x0011_171c,
                ],
            ),
        ];
        for (base, words) in tables {
            for (i, w) in words.iter().enumerate() {
                put32(c, base + 4 * i as u32, *w);
            }
        }
    }

    /// Every sub-state 0..13 (3, 6, 9, 10, 12 and 13 have no exit handler, 3 and 13 no enter
    /// handler), 14, 100 and -1; the input pointer and the other argument registers are random
    /// words the handlers must get as they are.
    fn sub_state_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        put_tables(c);
        fill(c, r, RIDER, 0x400);
        let state = match seed % 20 {
            s @ 0..=13 => s,
            14 => 14,
            15 => 0xffff_ffff,
            16 => 100,
            s => s - 17,
        };
        put32(c, RIDER + RB_SUB_STATE, state);
        let (a1, a2, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
        args(c, &[RIDER, a1, a2, a3]);
    }

    #[test]
    fn rider_base_exit_sub_state_boundary() {
        run(
            a_rider_base_exit_sub_state,
            0x0011_1578,
            400,
            &sub_state_fixture,
        );
    }

    #[test]
    fn rider_base_enter_sub_state_boundary() {
        run(
            a_rider_base_enter_sub_state,
            0x0011_1630,
            400,
            &sub_state_fixture,
        );
    }

    // --- RiderBase_TriggerDynamicSpray. -----------------------------------------------------------

    #[test]
    fn rider_base_trigger_dynamic_spray_boundary() {
        run(
            a_rider_base_trigger_dynamic_spray,
            0x0011_1aa0,
            80,
            &|c, r, _| {
                arm(c);
                let (a1, a2, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
                args(c, &[SPRAY, a1, a2, a3]);
            },
        );
    }

    // --- ComputerActorRider_SaveState. -------------------------------------------------------------

    /// The rider base save and the stream's write method through its vtable (random `this` delta).
    #[test]
    fn computer_actor_rider_save_state_boundary() {
        run(
            a_computer_actor_rider_save_state,
            0x0010_a898,
            100,
            &|c, r, _| {
                arm(c);
                put32(c, STREAM, VT_STREAM);
                put_vt(c, r, VT_STREAM, &[(SLOT_STREAM_WRITE, FN_WRITE)]);
                args(c, &[AI, STREAM]);
            },
        );
    }

    // --- ComputerActorRider_CrouchAndBoost. --------------------------------------------------------

    /// Speeds below and above the full-crouch threshold (and the zero vector), every pad word.
    #[test]
    fn computer_actor_rider_crouch_and_boost_boundary() {
        fakes::boundary_mapped(
            a_computer_actor_rider_crouch_and_boost,
            1200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0070_0001, 0);
                c.pc = 0x0010_c140;
                for a in (STACK - 0x400..STACK).step_by(4) {
                    c.bus.write32(a, 0);
                }
                fill(c, &mut r, AI, 0x40);
                fill(c, &mut r, RIDER, 0x400);
                put32(c, AI + AI_RIDER, RIDER);
                let pool = [
                    0.0, 100.0, 500.0, 590.0, 600.0, 833.0, 900.0, -700.0, -1000.0,
                ];
                put_vec(
                    c,
                    RIDER + R_VELOCITY,
                    [
                        pickf(&mut r, &pool),
                        pickf(&mut r, &pool),
                        pickf(&mut r, &pool),
                        pickf(&mut r, &pool),
                    ],
                );
                put32(
                    c,
                    lit_at(LIT_CROUCH_FULL_BELOW),
                    pickf(&mut r, &[833.33, 0.0, 1000.0]),
                );
                put32(
                    c,
                    lit_at(LIT_CROUCH_FAST_SCALE),
                    pickf(&mut r, &[0.97, 0.5, 1.0, 2.0]),
                );
                let word = r.next_u32();
                put32(c, PAD, word);
                maybe_adopt_vbase(c, seed);
                args(c, &[AI, PAD]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ComputerActorRider_ChooseTrick. -----------------------------------------------------------

    /// The skip flag set / clear with the height below / above 1, at or below 0.75, exactly 100;
    /// every roll answer (zero or not) and picker answer (-1, 0, positive) in every combination,
    /// so every stage picks, moves on or ends with the last one.
    #[test]
    fn computer_actor_rider_choose_trick_boundary() {
        run(
            a_computer_actor_rider_choose_trick,
            0x0010_cad8,
            1500,
            &|c, r, _| {
                arm(c);
                fill(c, r, AI, 0x400);
                put32(c, AI + AI_SKIP_PICK, pick(r, &[0, 1, 2]));
                for a in [A_ROLL_UBER, A_ROLL_FITTED, A_ROLL_RANDOM] {
                    put32(c, a, pick(r, &[0, 1, 0xffff_ffff, 7]));
                }
                for a in [A_PICK_UBER, A_PICK_FITTED, A_PICK_RANDOM] {
                    put32(c, a, pick(r, &[0xffff_ffff, 0xffff_ffff, 0, 5, 14]));
                }
                let h = pickf(
                    r,
                    &[
                        0.5, 0.75, 0.76, 0.9, 1.0, 1.5, 100.0, 99.0, 50.0, -1.0, 0.0, 300.0,
                    ],
                );
                args(c, &[AI]);
                c.f[12] = h;
                c.f[13] = rf(r);
            },
        );
    }

    // --- The two trick pickers. --------------------------------------------------------------------

    /// The pickers' world: the rider with its skill fields and animation controller, the AI actor
    /// with its counters, the BE tables' answers per call and the animation times per call.
    fn picker_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        fill(c, r, AI, 0x400);
        fill(c, r, RIDER, 0x400);
        put32(c, AI + AI_RIDER, RIDER);
        put32(c, RIDER + R_IFACE, VT_RIDER);
        put_vt(c, r, VT_RIDER, &[(SLOT_TRICK_KIND, FN_V7)]);
        put32(c, RIDER + R_ANIM_CTL, CTL);
        // The skill: positive mostly (the uber picker answers -1 at once otherwise).
        let skill = pickf(r, &[1.0, 2.0, 0.5, 1.0, 1.0, 0.0, -1.0]);
        put32(c, RIDER + R_TRICK_SKILL, skill);
        put32(
            c,
            RIDER + R_TRICK_LEVEL,
            pick(r, &[0, 4, 5, 6, 0xffff_ffff, 100]),
        );
        put32(c, RIDER + R_TRICK_FLAGS, pick(r, &[0, 1, 2, 3]));
        put32(c, A_INST, pick(r, &[F + 0x5000, 0x1234]));
        put32(c, A_IFACE, pick(r, &[F + 0x5100, 0x4321]));
        put32(c, A_SKILL, pickf(r, &[1.0, 2.0, 0.5, 4.0, 1.0, 0.0, -1.0]));
        for i in 0..16 {
            put32(c, T_KIND + 4 * i, pick(r, &[0, 1, 2, 3, 9]));
            put32(
                c,
                T_ANIM + 4 * i,
                pick(r, &[0x1b6, 0x1b6, 0x100, 5, 0x2000, 0x1b7]),
            );
            put32(c, T_ALT + 4 * i, pick(r, &[0x1b6, 0x1b6, 0x100, 7, 0x1b5]));
            put32(c, T_FIELD0 + 4 * i, pick(r, &[0, 3, 9, 0x1b6]));
        }
        for i in 0..32 {
            put32(
                c,
                T_TIME + 4 * i,
                pickf(r, &[0.0, 0.1, 0.25, 0.5, 1.0, 1.5, 2.0, 3.0, -0.5, 10.0]),
            );
        }
        // The pick counters (both tables) around the limit.
        for i in 0..15 {
            let pool = [0, 1, 2, 5, 9999, 10000, 10001, 0xffff_ffff, 0x7fff_ffff];
            put32(c, AI + AI_UBER_COUNTS + 4 * i, pick(r, &pool));
            put32(c, AI + AI_FITTED_COUNTS + 4 * i, pick(r, &pool));
        }
        let h = pickf(r, &[0.0, 0.5, 1.0, 2.0, 3.5, 5.0, 10.0, 100.0, -1.0]);
        args(c, &[AI]);
        c.f[12] = h;
    }

    /// Every branch: kinds with the "none" animation skipped, the trick-flag bit (the alternative
    /// animation asked for, with the level below / at 5), the positive skill with an alternative
    /// (skipped) or none, the times fitting the height or not, the counters below / at / above the
    /// best, a pick or none (-1), the pick counted (index below 15).
    #[test]
    fn computer_actor_rider_pick_fitted_trick_boundary() {
        run(
            a_computer_actor_rider_pick_fitted_trick,
            0x0010_cd20,
            3000,
            &|c, r, _| picker_fixture(c, r),
        );
    }

    /// Every branch: the skill not positive (-1 at once), kinds with the "none" animation skipped,
    /// the level below / at 5, the times fitting the height or not, the counters below / at /
    /// above the best, a pick or none (-1), the pick counted.
    #[test]
    fn computer_actor_rider_pick_uber_trick_boundary() {
        run(
            a_computer_actor_rider_pick_uber_trick,
            0x0010_cf68,
            3000,
            &|c, r, _| picker_fixture(c, r),
        );
    }
}
