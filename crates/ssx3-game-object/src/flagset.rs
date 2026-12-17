//! `flagset` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flagset-1`): the flag-manager lifecycle and group loader, the flag-add
//! search, and the fence update/impulse helpers.
//!
//! `cFlagManager` and its fifteen `0x188`-byte flag groups, the fence fields, the stream/object
//! vtables and the `gp`-relative constants stay in guest RAM at their real addresses and layouts,
//! reached through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated bodies' (same-unit calls included). The whole 64-bit `a1` of `cFlagManager_ctor`,
//! `cFlagManager_dtor`'s flags and `cFlagManager_AddFlag`'s node/desc are forwarded unchanged.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! passed on/read across calls; the old register-level bodies stay in `ssx3-game`):
//!
//! - `cFlagManager_GroupUpdate` (0x0034b818): its `0x280`-byte frame holds the `0x280`-byte
//!   vertex buffer at `frame+0` written by legacy `cFlagManager_GroupComputeVerts`
//!   (0x0034bca0) with `a1 = frame+0`, then passed as `a1 = frame+0` to the group mesh's virtual
//!   slot at `mesh->vt[3]` (call return 0x0034b928). Frontier: the callee-written vertex buffer
//!   at `frame+0`.
//! - `cFlagManager_GroupRender` (0x0034b9b0): its `0x110`-byte frame holds the hidden
//!   `0x40`-byte matrix at `frame+0x20` written through `a0 = frame+0x20` by the render
//!   context's virtual slot 43 and then passed as `a3 = frame+0x20` to the cull slot 93; the
//!   min/max vectors at `frame+0`/`frame+0x10` are typed-fillable. Frontier: the callee-written
//!   matrix at `frame+0x20`.
//!
//! Floats: fence scalar arithmetic runs on [`FpuF32`] in the old FPU operation order; the fence
//! impact dot product uses [`VuF32`] in the old VU0 lane order and publishes the old VF3/VF4/
//! VF5/VF6.x/ACC.x leftovers through `vu0_scratch` (matching the old VU state). `Fence_Update`,
//! `Fence_v40` and `Fence_KickFromNeighbour` keep the 60 Hz tick conversion (`rate_step_60` /
//! `ticks_from_frames60(4)`), which is exact at 60 Hz. `cFlagManager_ctor`'s 0.5/0.25 stores use
//! the raw float bit patterns. Not reproduced on purpose: cycle charges, guest stack frames and
//! saved registers, stale argument registers for callees that ignore them, volatile FPU register
//! leftovers, the `qmfc2` GPR leftovers of `Fence_v40`, and event back-edge delivery timing (native
//! code charges no cycles, so the 60 Hz fixtures never make an event due). The two held functions
//! above are untouched. Kernel services: none.

use crate::abi::{arg, arg64, farg};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{vu0_scratch, FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const FLAG_MANAGER_GROUP_BUILD_MESH: u32 = 0x0034_b228;
const C_FLAG_MANAGER_GROUP_LOAD: u32 = 0x0034_c378;
const GAME_PROCESS_CTOR: u32 = 0x0035_4648;
const C_FLAG_MANAGER_GROUP_CTOR: u32 = 0x0034_af38;
const GAME_PROCESS_DTOR: u32 = 0x0035_46c8;
const C_FLAG_MANAGER_GROUP_MATCHES: u32 = 0x0034_afe8;
const C_FLAG_MANAGER_GROUP_ADD_FLAG: u32 = 0x0034_b038;
const FENCE_ADD_IMPULSE: u32 = 0x0034_d6f0;
const FENCE_PROPAGATE_TO_NEIGHBOUR: u32 = 0x0034_cc80;
const FENCE_UPDATE_VERTS: u32 = 0x0034_cf98;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cFlagManager` / `sFlagSetList` fields.
const MANAGER_VTABLE: u32 = 0x0c;
const MANAGER_LEVEL: u32 = 0x10;
const MANAGER_BASE: u32 = 0x14;
const MANAGER_DELTA: u32 = 0x18;
const MANAGER_T: u32 = 0x1c;
const MANAGER_ELEMS: u32 = 0x20;
const MANAGER_VTABLE_VALUE: u32 = 0x0048_fb80;

/// The fifteen flag groups embedded from `+0x20`.
const GROUP_STRIDE: u32 = 0x188;
const GROUP_ACTIVE: u32 = 0x5c;
const GROUP_ITEMS: u32 = 0x94;
const GROUP_VTABLE: u32 = 0x184;
const GROUPS: i32 = 15;

/// `Fence` fields.
const FENCE_VTABLE: u32 = 0x0c;
const FENCE_ANGLE: u32 = 0x2c;
const FENCE_AMPLITUDE: u32 = 0x30;
const FENCE_VELOCITY: u32 = 0x34;
const FENCE_LEFT_TIMER: u32 = 0x38;
const FENCE_RIGHT_TIMER: u32 = 0x3c;
const FENCE_LEFT_NEIGHBOUR: u32 = 0x104;
const FENCE_RIGHT_NEIGHBOUR: u32 = 0x108;

/// Fence vtable slot 34 (`settle`): delta at `+0x110`, method at `+0x114`.
const VT_SETTLE: u32 = 0x110;

/// Stream virtual slots (`{ i16 delta; i16; u32 fn }`): slot 2 `read(self, size)` and slot 3
/// `readItem(self)`.
const STREAM_SLOT2: u32 = 0x10;
const STREAM_SLOT3: u32 = 0x18;

/// Group element vtable slot 1 (destructor): delta at `+8`, method at `+0xc`.
const ELEM_DTOR_SLOT: u32 = 0x08;

/// `gp`-relative constants (`gp - offset`).
const GP_IMPULSE_POS: u32 = 0x2aac;
const GP_FENCE_NEG_VEL: u32 = 0x2ab0;
const GP_FENCE_NEG_IMPULSE: u32 = 0x2ab4;
const GP_IMPACT_SCALE: u32 = 0x2ab8;
const GP_FENCE_NEG: u32 = 0x2ac0;
const GP_FENCE_NEG_UP: u32 = 0x2ac4;
const GP_FENCE_EPS: u32 = 0x2ac8;

/// Loop back-edge heads of the loops (`event` resumes at the loop head).
const GROUP_LOAD_LOOP_HEAD: u32 = 0x0034_c3c8;
const CTOR_LOOP_HEAD: u32 = 0x0034_c460;
const DTOR_LOOP_HEAD: u32 = 0x0034_c500;
const ADD_FLAG_FIRST_HEAD: u32 = 0x0034_c578;
const ADD_FLAG_SECOND_HEAD: u32 = 0x0034_c5b0;
const LOAD_LOOP_HEAD: u32 = 0x0034_c8b8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

/// Read a `gp - off` float constant (the old `gp_float(c, off)`).
#[inline]
fn gp_float(c: &mut Cpu, off: u32) -> FpuF32 {
    let at = (c.g[GP][0] as u32).wrapping_sub(off);
    rdf(c, at)
}

/// The old `fence_kick_delay`: 4 frames at 60 Hz in the current tick rate.
fn fence_kick_delay(c: &mut Cpu) -> u64 {
    ssx3_game_base::tick::ticks_from_frames60(c, 4) as u64
}

/// A per-60-Hz-tick amount as the amount per tick at the game's rate.
fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = ssx3_game_base::tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

fn rdq(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn vec4(v: [VuF32; 4]) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn leave_vf(c: &mut Cpu, reg: usize, v: [VuF32; 4]) {
    vu0_scratch::set_vf(c, reg, 0b1111, vec4(v));
}

fn leave_vf_lanes(c: &mut Cpu, reg: usize, dest: u8, v: [VuF32; 4]) {
    vu0_scratch::set_vf(c, reg, dest, vec4(v));
}

fn leave_acc_lanes(c: &mut Cpu, dest: u8, v: [VuF32; 4]) {
    vu0_scratch::set_acc(c, dest, vec4(v));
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

// --- cFlagManager_GroupLoad (0x34c378). -------------------------------------------------------

/// `void cFlagManager_GroupLoad(cFlagGroup* self, Stream* stream)` (0x34c378): let the stream's
/// virtual slot 2 create the mesh data `(self, 0x60)`, read `count` items through slot 3 into
/// `self + 0x94`, then build the mesh for the first item when the re-read count is positive.
pub fn cflag_manager_group_load(c: &mut Cpu, group_full: u64, stream_full: u64) -> R<()> {
    let group = group_full as u32;
    let stream = stream_full as u32;

    // stream->vt[2](stream + delta, self, 0x60)
    let vt = rd32(c, stream);
    let delta = c.lh(vt.wrapping_add(STREAM_SLOT2)) as u32;
    let target = rd32(c, vt.wrapping_add(STREAM_SLOT2 + 4));
    let a0 = sx(stream.wrapping_add(delta));
    call_full(c, target, [a0 as u64, group_full, 0x60, 0, 0, 0, 0, 0])?;

    if (c.lw(group.wrapping_add(GROUP_ACTIVE)) as i64) > 0 {
        let mut index: u32 = 0;
        loop {
            index = index.wrapping_add(1);
            let vt = rd32(c, stream);
            let delta = c.lh(vt.wrapping_add(STREAM_SLOT3)) as u32;
            let target = rd32(c, vt.wrapping_add(STREAM_SLOT3 + 4));
            let a0 = sx(stream.wrapping_add(delta));
            let item = call_full(c, target, [a0 as u64, 0, 0, 0, 0, 0, 0, 0])?;
            let slot = group
                .wrapping_add(GROUP_ITEMS)
                .wrapping_add(index.wrapping_sub(1).wrapping_mul(4));
            c.sw(slot, item);
            let count = c.lw(group.wrapping_add(GROUP_ACTIVE)) as i64;
            let more = ((index as i32) as i64) < count;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, GROUP_LOAD_LOOP_HEAD);
            }
        }
    }

    if (c.lw(group.wrapping_add(GROUP_ACTIVE)) as i64) > 0 {
        let first = c.lw(group.wrapping_add(GROUP_ITEMS));
        call_full(
            c,
            FLAG_MANAGER_GROUP_BUILD_MESH,
            [group_full, first, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- cFlagManager_ctor (0x34c428). ------------------------------------------------------------

/// `cFlagManager* cFlagManager_ctor(cFlagManager* self, int bucket)` (0x34c428): construct the
/// game process (forwarding the whole incoming `a1`), install the flag-manager vtable, construct
/// the fifteen groups at `self + 0x20`, set `base = 0.5`, `delta = 0.25`, clear `t` and `level`,
/// and return the whole incoming `self`.
pub fn c_flag_manager_ctor(c: &mut Cpu, self_full: u64, a1_full: u64) -> R<u64> {
    let this = self_full as u32;
    call_full(c, GAME_PROCESS_CTOR, [self_full, a1_full, 0, 0, 0, 0, 0, 0])?;
    c.sw(
        this.wrapping_add(MANAGER_VTABLE),
        MANAGER_VTABLE_VALUE as u64,
    );
    let mut group = sx(this.wrapping_add(MANAGER_ELEMS)) as u64;
    let mut remaining: u32 = 14;
    loop {
        call_full(c, C_FLAG_MANAGER_GROUP_CTOR, [group, 0, 0, 0, 0, 0, 0, 0])?;
        remaining = remaining.wrapping_sub(1);
        let more = remaining != u32::MAX;
        group = sx((group as u32).wrapping_add(GROUP_STRIDE)) as u64;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, CTOR_LOOP_HEAD);
        }
    }
    c.sw(this.wrapping_add(MANAGER_BASE), 0x3f00_0000u64);
    c.sw(this.wrapping_add(MANAGER_DELTA), 0x3e80_0000u64);
    c.sw(this.wrapping_add(MANAGER_T), 0);
    c.sw(this.wrapping_add(MANAGER_LEVEL), 0);
    Ok(self_full)
}

// --- cFlagManager_dtor (0x34c4b8). ------------------------------------------------------------

/// `void cFlagManager_dtor(cFlagManager* self, int flags)` (0x34c4b8): install the flag-manager
/// vtable, call each embedded group's virtual destructor slot backwards from group 14 to 0 with
/// the delete flag 0, then destroy the game process with the whole 64-bit flags word.
pub fn c_flag_manager_dtor(c: &mut Cpu, self_low: u32, flags_full: u64) -> R<()> {
    c.sw(
        self_low.wrapping_add(MANAGER_VTABLE),
        MANAGER_VTABLE_VALUE as u64,
    );
    let elems = self_low.wrapping_add(MANAGER_ELEMS);
    let end = self_low.wrapping_add(0x1718);
    if elems != 0 && elems != end {
        let start = elems;
        let mut group = end.wrapping_sub(GROUP_STRIDE);
        loop {
            let vt = c.lw(group.wrapping_add(GROUP_VTABLE)) as u32;
            let delta = c.lh(vt.wrapping_add(ELEM_DTOR_SLOT)) as u32;
            let target = c.lw(vt.wrapping_add(ELEM_DTOR_SLOT + 4)) as u32;
            let a0 = sx(group.wrapping_add(delta));
            call_full(c, target, [a0 as u64, 0, 0, 0, 0, 0, 0, 0])?;
            let more = start != group;
            group = group.wrapping_sub(GROUP_STRIDE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, DTOR_LOOP_HEAD);
            }
        }
    }
    call_full(
        c,
        GAME_PROCESS_DTOR,
        [sx(self_low) as u64, flags_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cFlagManager_AddFlag (0x34c548). ---------------------------------------------------------

/// `void cFlagManager_AddFlag(cFlagManager* self, void* node, void* desc)` (0x34c548): scan the
/// fifteen groups for an active group whose `GroupMatches(group, desc, node)` returns nonzero and
/// call `GroupAddFlag` on it, or if none matches call `GroupAddFlag` on the first inactive group.
pub fn cflag_manager_add_flag(c: &mut Cpu, this_low: u32, node_full: u64, desc_full: u64) -> R<()> {
    let mut group = this_low.wrapping_add(MANAGER_ELEMS);
    let mut step = 0u32;
    loop {
        step = step.wrapping_add(1);
        if rd32(c, group.wrapping_add(GROUP_ACTIVE)) != 0 {
            let matched = call_full(
                c,
                C_FLAG_MANAGER_GROUP_MATCHES,
                [sx(group) as u64, desc_full, node_full, 0, 0, 0, 0, 0],
            )?;
            if matched != 0 {
                call_full(
                    c,
                    C_FLAG_MANAGER_GROUP_ADD_FLAG,
                    [sx(group) as u64, desc_full, node_full, 0, 0, 0, 0, 0],
                )?;
                return Ok(());
            }
        }
        group = group.wrapping_add(GROUP_STRIDE);
        let more = ((step as i32) as i64) < (GROUPS as i64);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, ADD_FLAG_FIRST_HEAD);
        }
    }

    let mut group = this_low.wrapping_add(MANAGER_ELEMS);
    let mut step = 0u32;
    loop {
        step = step.wrapping_add(1);
        if rd32(c, group.wrapping_add(GROUP_ACTIVE)) == 0 {
            call_full(
                c,
                C_FLAG_MANAGER_GROUP_ADD_FLAG,
                [sx(group) as u64, desc_full, node_full, 0, 0, 0, 0, 0],
            )?;
            return Ok(());
        }
        group = group.wrapping_add(GROUP_STRIDE);
        let more = ((step as i32) as i64) < (GROUPS as i64);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, ADD_FLAG_SECOND_HEAD);
        }
    }
    Ok(())
}

// --- cFlagManager_Load (0x34c898). ------------------------------------------------------------

/// `void cFlagManager_Load(cFlagManager* self, void* arg)` (0x34c898): load all fifteen embedded
/// groups from `self + 0x20` with stride `0x188`, forwarding the whole incoming `a1`.
pub fn c_flag_manager_load(c: &mut Cpu, self_low: u32, arg_full: u64) -> R<()> {
    let mut group = sx(self_low.wrapping_add(MANAGER_ELEMS)) as u64;
    let mut remaining: i32 = 14;
    loop {
        call_full(
            c,
            C_FLAG_MANAGER_GROUP_LOAD,
            [group, arg_full, 0, 0, 0, 0, 0, 0],
        )?;
        remaining -= 1;
        let more = remaining >= 0;
        group = sx((group as u32).wrapping_add(GROUP_STRIDE)) as u64;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, LOAD_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- Fence_KickFromNeighbour (0x34cde8). ------------------------------------------------------

/// `void Fence_KickFromNeighbour(Fence* self, int on, float force)` (0x34cde8): pass the impulse
/// to `Fence_AddImpulse`, then arm the right (`+0x3c`) or left (`+0x38`) neighbour timer when the
/// corresponding timer was zero. The `on` branch compares the whole 64-bit register.
pub fn fence_kick_from_neighbour(
    c: &mut Cpu,
    this_full: u64,
    on_full: u64,
    force: FpuF32,
) -> R<()> {
    let fence = this_full as u32;
    c.f[12] = force.0;
    call_full(c, FENCE_ADD_IMPULSE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    if on_full == 0 {
        if c.lw(fence.wrapping_add(FENCE_RIGHT_TIMER)) == 0 {
            let delay = fence_kick_delay(c);
            c.sw(fence.wrapping_add(FENCE_RIGHT_TIMER), delay);
        }
    } else if c.lw(fence.wrapping_add(FENCE_LEFT_TIMER)) == 0 {
        let delay = fence_kick_delay(c);
        c.sw(fence.wrapping_add(FENCE_LEFT_TIMER), delay);
    }
    Ok(())
}

// --- Fence_Update (0x34ce48). -----------------------------------------------------------------

/// `void Fence_Update(Fence* self)` (0x34ce48): tick down the neighbour timers (propagating the
/// wobble at zero), advance the sway angle by the per-tick velocity, put the fence to sleep
/// through vtable slot 34 when settled, otherwise bounce at `+-amplitude` (halving it and
/// reversing the velocity) and rebuild the vertices.
pub fn fence_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let fence = this_full as u32;

    let left = c.lw(fence.wrapping_add(FENCE_LEFT_TIMER)) as i64;
    if left > 0 {
        let next = sx((left as u32).wrapping_sub(1));
        c.sw(fence.wrapping_add(FENCE_LEFT_TIMER), next);
        if next == 0 {
            let neighbour = c.lw(fence.wrapping_add(FENCE_LEFT_NEIGHBOUR));
            call_full(
                c,
                FENCE_PROPAGATE_TO_NEIGHBOUR,
                [this_full, neighbour, 1, 0, 0, 0, 0, 0],
            )?;
        }
    }

    let right = c.lw(fence.wrapping_add(FENCE_RIGHT_TIMER)) as i64;
    if right > 0 {
        let next = sx((right as u32).wrapping_sub(1));
        c.sw(fence.wrapping_add(FENCE_RIGHT_TIMER), next);
        if next == 0 {
            let neighbour = c.lw(fence.wrapping_add(FENCE_RIGHT_NEIGHBOUR));
            call_full(
                c,
                FENCE_PROPAGATE_TO_NEIGHBOUR,
                [this_full, neighbour, 0, 0, 0, 0, 0, 0],
            )?;
        }
    }

    let angle = rdf(c, fence.wrapping_add(FENCE_ANGLE));
    let velocity = rdf(c, fence.wrapping_add(FENCE_VELOCITY));
    let amplitude = rdf(c, fence.wrapping_add(FENCE_AMPLITUDE));
    let eps = gp_float(c, GP_FENCE_EPS);
    let new_angle = angle + rate_step_60(c, velocity);
    let small = amplitude.lt(eps);
    wrf(c, fence.wrapping_add(FENCE_ANGLE), new_angle);

    if small {
        let angle_now = rdf(c, fence.wrapping_add(FENCE_ANGLE));
        if angle_now.abs().lt(eps) {
            let vtable = c.lw(fence.wrapping_add(FENCE_VTABLE)) as u32;
            let delta = c.lh(vtable.wrapping_add(VT_SETTLE)) as u32;
            let target = c.lw(vtable.wrapping_add(VT_SETTLE + 4)) as u32;
            let a0 = sx(fence.wrapping_add(delta));
            call_full(c, target, [a0 as u64, 1, 0, 0, 0, 0, 0, 0])?;
            return Ok(());
        }
    }

    let velocity_now = rdf(c, fence.wrapping_add(FENCE_VELOCITY));
    let bounced_velocity;
    let bounced;
    if FpuF32::ZERO.le(velocity_now) {
        let angle_now = rdf(c, fence.wrapping_add(FENCE_ANGLE));
        let amp_now = rdf(c, fence.wrapping_add(FENCE_AMPLITUDE));
        if amp_now.le(angle_now) {
            let half = amp_now * FpuF32(0x3f00_0000);
            wrf(c, fence.wrapping_add(FENCE_ANGLE), amp_now);
            wrf(c, fence.wrapping_add(FENCE_AMPLITUDE), half);
            bounced_velocity = (-half) * gp_float(c, GP_FENCE_NEG_UP);
            bounced = true;
        } else {
            bounced_velocity = FpuF32::ZERO;
            bounced = false;
        }
    } else {
        let amp_now = rdf(c, fence.wrapping_add(FENCE_AMPLITUDE));
        let angle_now = rdf(c, fence.wrapping_add(FENCE_ANGLE));
        let neg_amp = -amp_now;
        if angle_now.le(neg_amp) {
            let half = amp_now * FpuF32(0x3f00_0000);
            wrf(c, fence.wrapping_add(FENCE_ANGLE), neg_amp);
            wrf(c, fence.wrapping_add(FENCE_AMPLITUDE), half);
            bounced_velocity = half * gp_float(c, GP_FENCE_NEG);
            bounced = true;
        } else {
            bounced_velocity = FpuF32::ZERO;
            bounced = false;
        }
    }
    if bounced {
        wrf(c, fence.wrapping_add(FENCE_VELOCITY), bounced_velocity);
    }

    call_full(c, FENCE_UPDATE_VERTS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Fence_v40 (0x34d650). --------------------------------------------------------------------

/// `void Fence_v40(Fence* self, Vec4* impulse)` (0x34d650): when the fence is below full
/// strength, compute the impact `dot(impulse+0x20, impulse+0x10) * const * impulse->+0x30` in the
/// old VU0 lane order, call `Fence_AddImpulse`, and arm each zero neighbour timer. The VU0
/// leftovers (VF3, VF5, VF6.x = 1.0, VF4 = [dot, p.y, p.z, p.w], ACC.x) are published.
pub fn fence_v40(c: &mut Cpu, this_full: u64, impulse_full: u64) -> R<()> {
    let fence = this_full as u32;
    let obj = impulse_full as u32;
    let amplitude = rdf(c, fence.wrapping_add(FENCE_AMPLITUDE));
    if FpuF32::ONE.le(amplitude) {
        return Ok(());
    }

    let a = rdq(c, obj.wrapping_add(0x20));
    let b = rdq(c, obj.wrapping_add(0x10));
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc0 = p[0] + p[1];
    let acc1 = VuF32::madd(acc0, VuF32::ONE, p[2]);
    let dot = VuF32::madd(acc1, VuF32::ONE, p[3]);

    leave_vf(c, 3, a);
    leave_vf(c, 5, b);
    leave_vf_lanes(
        c,
        6,
        0b1000,
        [VuF32::ONE, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO],
    );
    leave_vf(c, 4, [dot, p[1], p[2], p[3]]);
    leave_acc_lanes(c, 0b1000, [acc1, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO]);

    let scale = rdf(c, obj.wrapping_add(0x30));
    let force = FpuF32(dot.0) * gp_float(c, GP_IMPACT_SCALE) * scale;
    c.f[12] = force.0;
    call_full(c, FENCE_ADD_IMPULSE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;

    if c.lw(fence.wrapping_add(FENCE_LEFT_TIMER)) == 0 {
        let delay = fence_kick_delay(c);
        c.sw(fence.wrapping_add(FENCE_LEFT_TIMER), delay);
    }
    if c.lw(fence.wrapping_add(FENCE_RIGHT_TIMER)) == 0 {
        let delay = fence_kick_delay(c);
        c.sw(fence.wrapping_add(FENCE_RIGHT_TIMER), delay);
    }
    Ok(())
}

// --- Fence_AddImpulse (0x34d6f0). -------------------------------------------------------------

/// `void Fence_AddImpulse(Fence* self, float impulse)` (0x34d6f0): add `|impulse|` to the wind
/// amplitude (clamped at 1.0) and set the sway speed from the wind amplitude and the sign of the
/// impulse (when speed is zero) or of the old speed.
pub fn fence_add_impulse(c: &mut Cpu, this: u32, impulse: FpuF32) -> R<()> {
    let wind = rdf(c, this.wrapping_add(FENCE_AMPLITUDE));
    let added = wind + impulse.abs();
    let one = FpuF32::ONE;
    let clamp = one.lt(added);
    wrf(c, this.wrapping_add(FENCE_AMPLITUDE), added);
    if clamp {
        wrf(c, this.wrapping_add(FENCE_AMPLITUDE), one);
    }

    let speed = rdf(c, this.wrapping_add(FENCE_VELOCITY));
    let factor = if speed.eq_s(FpuF32::ZERO) {
        if impulse.lt(FpuF32::ZERO) {
            gp_float(c, GP_FENCE_NEG_IMPULSE)
        } else {
            gp_float(c, GP_IMPULSE_POS)
        }
    } else if speed.lt(FpuF32::ZERO) {
        gp_float(c, GP_FENCE_NEG_VEL)
    } else {
        gp_float(c, GP_IMPULSE_POS)
    };
    let wind_now = rdf(c, this.wrapping_add(FENCE_AMPLITUDE));
    wrf(c, this.wrapping_add(FENCE_VELOCITY), wind_now * factor);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_cflag_manager_group_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cflag_manager_group_load(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_flag_manager_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_flag_manager_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_dtor(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cflag_manager_add_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cflag_manager_add_flag(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_flag_manager_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_load(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_fence_kick_from_neighbour(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_kick_from_neighbour(c, arg64(c, 0), arg64(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_fence_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_fence_v40(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_v40(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_fence_add_impulse(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_add_impulse(c, arg(c, 0), farg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_c378,
        a_cflag_manager_group_load,
        "cFlagManager_GroupLoad",
    ),
    (0x0034_c428, a_c_flag_manager_ctor, "cFlagManager_ctor"),
    (0x0034_c4b8, a_c_flag_manager_dtor, "cFlagManager_dtor"),
    (
        0x0034_c548,
        a_cflag_manager_add_flag,
        "cFlagManager_AddFlag",
    ),
    (0x0034_c898, a_c_flag_manager_load, "cFlagManager_Load"),
    (
        0x0034_cde8,
        a_fence_kick_from_neighbour,
        "Fence_KickFromNeighbour",
    ),
    (0x0034_ce48, a_fence_update, "Fence_Update"),
    (0x0034_d650, a_fence_v40, "Fence_v40"),
    (0x0034_d6f0, a_fence_add_impulse, "Fence_AddImpulse"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `flagset`).
    const GATE: u32 = DATA + 0x2b90;
    const MAGIC: u32 = 0x5e22_000a;

    // This module's fixture range: DATA + 0x60000 .. 0x67000.
    const RESULT: u32 = DATA + 0x60000;
    const CFG: u32 = DATA + 0x60100;
    const JOURNAL: u32 = DATA + 0x60400;
    const SELF: u32 = DATA + 0x62000;
    const STREAM: u32 = DATA + 0x63000;
    const VT: u32 = DATA + 0x64000;
    const OBJ: u32 = DATA + 0x65000;
    const NEIGH: u32 = DATA + 0x66000;

    const ENTRY_GROUP_LOAD: u32 = 0x0034_c378;
    const ENTRY_CTOR: u32 = 0x0034_c428;
    const ENTRY_DTOR: u32 = 0x0034_c4b8;
    const ENTRY_ADD_FLAG: u32 = 0x0034_c548;
    const ENTRY_LOAD: u32 = 0x0034_c898;
    const ENTRY_KICK: u32 = 0x0034_cde8;
    const ENTRY_UPDATE: u32 = 0x0034_ce48;
    const ENTRY_V40: u32 = 0x0034_d650;
    const ENTRY_ADD_IMPULSE: u32 = 0x0034_d6f0;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at.wrapping_add(4 * i), 0);
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn journal(c: &mut Cpu, vals: &[u64]) {
        let n = c.bus.read32(JOURNAL);
        let at = JOURNAL + 0x20 + n * 0x20;
        for (i, v) in vals.iter().take(4).enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
        c.bus.write32(JOURNAL, n + 1);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_build_mesh(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_build_mesh),
                ssx3_ee::s11::f_0034b228__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_game_process_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_game_process_ctor),
                ssx3_ee::s11::f_00354648__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_group_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_group_ctor),
                ssx3_ee::s11::f_0034af38__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_game_process_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_game_process_dtor),
                ssx3_ee::s11::f_003546c8__generated,
            );
        }
        journal(c, &[(c.g[A0][0] as u32) as u64, c.g[A1][0]]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_group_matches(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_group_matches),
                ssx3_ee::s11::f_0034afe8__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        journal(c, &[a0, a1, a2]);
        let target = c.bus.read32(CFG);
        let matched = target != 0 && (a0 as u32) == target;
        c.g[V0][0] = matched as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_group_add_flag(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_group_add_flag),
                ssx3_ee::s11::f_0034b038__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_group_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_group_load),
                ssx3_ee::s11::f_0034c378__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_fence_add_impulse(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_fence_add_impulse),
                ssx3_ee::s11::f_0034d6f0__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.f[12] as u64, c.f[13] as u64, 0]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_fence_propagate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_fence_propagate),
                ssx3_ee::s11::f_0034cc80__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_fence_update_verts(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_fence_update_verts),
                ssx3_ee::s11::f_0034cf98__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034B228),
            fake_build_mesh,
            prev_cell(fake_build_mesh),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_00354648),
            fake_game_process_ctor,
            prev_cell(fake_game_process_ctor),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034AF38),
            fake_group_ctor,
            prev_cell(fake_group_ctor),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_003546C8),
            fake_game_process_dtor,
            prev_cell(fake_game_process_dtor),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034AFE8),
            fake_group_matches,
            prev_cell(fake_group_matches),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034B038),
            fake_group_add_flag,
            prev_cell(fake_group_add_flag),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034C378),
            fake_group_load,
            prev_cell(fake_group_load),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034D6F0),
            fake_fence_add_impulse,
            prev_cell(fake_fence_add_impulse),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034CC80),
            fake_fence_propagate,
            prev_cell(fake_fence_propagate),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034CF98),
            fake_fence_update_verts,
            prev_cell(fake_fence_update_verts),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        clear(c, CFG, 0x40);
        clear(c, JOURNAL, 0x100);
        arm(c);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- cFlagManager_GroupLoad. ---------------------------------------------------------------
    // Branches: count <= 0 (-1, 0) skips the item loop and build-mesh call; count 1..5 runs the
    // slot-3 loop that many times, stores each whole returned item pointer at self+0x94+i*4, and
    // calls GroupBuildMesh with the whole group pointer and the first item; the slot-2 call gets
    // the whole group pointer in a1 and 0x60 in a2; signed slot deltas (0, +-, extremes, random).

    pair_void!(
        old_group_load,
        new_group_load,
        ssx3_ee::s11::f_0034c378__generated,
        a_cflag_manager_group_load
    );

    #[test]
    fn cflag_manager_group_load_boundary() {
        fakes::boundary(old_group_load, new_group_load, 72, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_GROUP_LOAD);
            let group = SELF;
            let stream = STREAM;
            let vt = VT;
            fill(c, &mut r, group, 0x100 / 4);
            fill(c, &mut r, stream, 0x10 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            let count = [0xffff_ffffu32, 0, 1, 2, 3, 5][(seed % 6) as usize];
            put32(c, group + GROUP_ACTIVE, count);
            put32(c, stream, vt);
            put16(c, vt + STREAM_SLOT2, delta_for(seed, &mut r) as u16);
            put32(c, vt + STREAM_SLOT2 + 4, fakes::FAKE);
            put16(c, vt + STREAM_SLOT3, delta_for(seed / 3, &mut r) as u16);
            put32(c, vt + STREAM_SLOT3 + 4, fakes::FAKE + 0x10);
            c.g[A0][0] = high_bits(&mut r, seed) | group as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cFlagManager_ctor. --------------------------------------------------------------------
    // Branches: the fifteen-group constructor loop (15 calls with the advancing group pointer)
    // and the final constants; whole incoming self is passed to GameProcess_ctor and returned,
    // and the whole incoming a1 is forwarded to it.

    pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s11::f_0034c428__generated,
        a_c_flag_manager_ctor
    );

    #[test]
    fn c_flag_manager_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CTOR);
            let this = SELF;
            fill(c, &mut r, this, 0x20 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r) | 1;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cFlagManager_dtor. --------------------------------------------------------------------
    // Branches: the backward element-destructor loop (15 elements, each with its own vtable slot
    // and signed delta, target alternating between two miss-fake addresses, a1 = 0), then
    // GameProcess_dtor with the sign-extended self and the whole 64-bit flags word.

    pair_void!(
        old_dtor,
        new_dtor,
        ssx3_ee::s11::f_0034c4b8__generated,
        a_c_flag_manager_dtor
    );

    #[test]
    fn c_flag_manager_dtor_boundary() {
        fakes::boundary(old_dtor, new_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_DTOR);
            let this = SELF;
            let vt_base = VT;
            fill(c, &mut r, this, 0x1740 / 4);
            for i in 0..15u32 {
                let group = this + 0x20 + i * 0x188;
                let slot = vt_base + i * 0x10;
                let delta = delta_for(seed + i, &mut r);
                put16(c, slot + 8, delta as u16);
                let target = if (seed + i) % 2 == 0 {
                    fakes::FAKE
                } else {
                    fakes::FAKE + 0x10
                };
                put32(c, slot + 0xc, target);
                put32(c, group + 0x184, slot);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cFlagManager_AddFlag. -----------------------------------------------------------------
    // Branches: active group skipped when empty, GroupMatches nonzero (direct add), GroupMatches
    // zero for all active groups, inactive groups skipped in the first scan, first inactive group
    // in the second scan, and all groups active so the second scan finds no free group. Arguments
    // `desc`/`node` are forwarded in whole 64-bit lanes in swapped order.

    pair_void!(
        old_add_flag,
        new_add_flag,
        ssx3_ee::s11::f_0034c548__generated,
        a_cflag_manager_add_flag
    );

    #[test]
    fn cflag_manager_add_flag_boundary() {
        fakes::boundary(old_add_flag, new_add_flag, 80, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_ADD_FLAG);
            let this = SELF;
            fill(c, &mut r, this, 0x1740 / 4);
            let group_at = |i: u32| this + 0x20 + i * 0x188;
            let mut active = [true; 15];
            let mut match_group = 0u32;
            match seed % 8 {
                0 => {}
                1 => match_group = group_at(0),
                2 => match_group = group_at(7),
                3 => active[0] = false,
                4 => active[14] = false,
                5 => {
                    active[0] = false;
                    active[3] = false;
                    match_group = group_at(5);
                }
                6 => {
                    active[5] = false;
                    match_group = group_at(5);
                }
                _ => active = [false; 15],
            }
            for i in 0..15u32 {
                put32(
                    c,
                    group_at(i) + GROUP_ACTIVE,
                    if active[i as usize] { 1 } else { 0 },
                );
            }
            put32(c, CFG, match_group);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r) | 1;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cFlagManager_Load. --------------------------------------------------------------------
    // Branches: the fixed fifteen-iteration load loop, with the advancing sign-extended group
    // pointer and the whole incoming a1 forwarded to every GroupLoad call.

    pair_void!(
        old_load,
        new_load,
        ssx3_ee::s11::f_0034c898__generated,
        a_c_flag_manager_load
    );

    #[test]
    fn c_flag_manager_load_boundary() {
        fakes::boundary(old_load, new_load, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_LOAD);
            let this = SELF;
            fill(c, &mut r, this, 0x20 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Fence_KickFromNeighbour. --------------------------------------------------------------
    // Branches: whole 64-bit `on` zero (right timer +0x3c) vs nonzero (left timer +0x38), including
    // high-half-only values, and each timer already nonzero (left untouched) vs zero (armed with
    // the 60 Hz delay 4); Fence_AddImpulse gets the whole self and the incoming f12/f13.

    pair_void!(
        old_kick,
        new_kick,
        ssx3_ee::s11::f_0034cde8__generated,
        a_fence_kick_from_neighbour
    );

    #[test]
    fn fence_kick_from_neighbour_boundary() {
        fakes::boundary(old_kick, new_kick, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_KICK);
            let this = SELF;
            fill(c, &mut r, this, 0x80 / 4);
            let (on, timer38, timer3c) = match seed % 8 {
                0 => (0u64, 3u32, 0u32),
                1 => (0, 5, 7),
                2 => (1, 0, 9),
                3 => (1, 7, 9),
                4 => (0xdead_beef_0000_0000, 0, 9),
                5 => (0xffff_ffff_0000_0000, 7, 0),
                6 => (0x0000_0001_0000_0000, 0, 9),
                _ => (0, 2, 4),
            };
            put32(c, this + FENCE_LEFT_TIMER, timer38);
            put32(c, this + FENCE_RIGHT_TIMER, timer3c);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = on;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- Fence_Update. -------------------------------------------------------------------------
    // Branches (81 seeds = 9 timer combinations x 9 sway cases): left/right timer <= 0, > 0 with
    // a nonzero remainder, and > 0 reaching zero (PropagateToNeighbour with side 1/0 and the
    // sign-extended neighbour pointer); small amplitude, settled virtual slot 34 with a1 = 1
    // (returns without UpdateVerts), non-settled small amplitude, velocity >= 0 vs < 0, up clamp
    // taken/skipped, down clamp taken/skipped, bounce storing/not storing velocity, and
    // UpdateVerts; the sway cases use exact PS2 FPU additions/multiplications.

    pair_void!(
        old_update,
        new_update,
        ssx3_ee::s11::f_0034ce48__generated,
        a_fence_update
    );

    #[test]
    fn fence_update_boundary() {
        fakes::boundary(old_update, new_update, 81, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_UPDATE);
            let this = SELF;
            let vt = VT;
            fill(c, &mut r, this, 0x120 / 4);
            fill(c, &mut r, vt, 0x120 / 4);
            put16(c, vt + VT_SETTLE, delta_for(seed, &mut r) as u16);
            put32(c, vt + VT_SETTLE + 4, fakes::FAKE);
            put32(c, this + FENCE_VTABLE, vt);

            let left_neighbour = if seed % 2 == 0 {
                0x8000_0000u32 | NEIGH
            } else {
                NEIGH
            };
            let right_neighbour = if seed % 3 == 0 {
                0x8000_0000u32 | (NEIGH + 0x100)
            } else {
                NEIGH + 0x100
            };
            put32(c, this + FENCE_LEFT_NEIGHBOUR, left_neighbour);
            put32(c, this + FENCE_RIGHT_NEIGHBOUR, right_neighbour);

            let timers = seed % 9;
            let lval = match timers % 3 {
                0 => 0xffff_fffeu32,
                1 => 1,
                _ => 4,
            };
            let rval = match (timers / 3) % 3 {
                0 => 0,
                1 => 1,
                _ => 5,
            };
            put32(c, this + FENCE_LEFT_TIMER, lval);
            put32(c, this + FENCE_RIGHT_TIMER, rval);

            let (amplitude, angle, velocity) = match (seed / 9) % 9 {
                0 => (0.005f32, 0.0f32, 0.0f32),
                1 => (0.005, 0.0, 0.02),
                2 => (0.005, -0.03, 0.01),
                3 => (0.005, -0.04, -0.02),
                4 => (0.005, 0.02, -0.005),
                5 => (0.5, 0.8, 0.1),
                6 => (0.9, 0.0, 0.1),
                7 => (0.5, -0.4, -0.2),
                _ => (0.5, 0.0, -0.1),
            };
            put32(c, this + FENCE_AMPLITUDE, amplitude.to_bits());
            put32(c, this + FENCE_ANGLE, angle.to_bits());
            put32(c, this + FENCE_VELOCITY, velocity.to_bits());

            put32(c, GAME_GP - GP_FENCE_EPS, 0.01f32.to_bits());
            put32(c, GAME_GP - GP_FENCE_NEG_UP, (-0.1f32).to_bits());
            put32(c, GAME_GP - GP_FENCE_NEG, 0.1f32.to_bits());
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- Fence_v40. ----------------------------------------------------------------------------
    // Branches: amplitude >= 1.0 (early return: no impulse call and no timer writes) and < 1.0
    // (VU dot product with edge/random lanes, scalar scale from obj+0x30, Fence_AddImpulse with
    // the whole self and computed f12); each timer zero (armed with delay 4) vs nonzero (kept).

    pair_void!(
        old_v40,
        new_v40,
        ssx3_ee::s11::f_0034d650__generated,
        a_fence_v40
    );

    #[test]
    fn fence_v40_boundary() {
        fakes::boundary(old_v40, new_v40, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_V40);
            let this = SELF;
            let obj = OBJ;
            fill(c, &mut r, this, 0x80 / 4);
            fill(c, &mut r, obj, 0x60 / 4);
            for i in 0..8u32 {
                let v = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.next_u32()
                };
                put32(c, obj + 0x10 + 4 * i, v);
            }
            let early = seed % 8 < 2;
            let amp = if early {
                if seed % 2 == 0 {
                    1.0f32.to_bits()
                } else {
                    2.0f32.to_bits()
                }
            } else {
                0.5f32.to_bits()
            };
            put32(c, this + FENCE_AMPLITUDE, amp);
            put32(
                c,
                obj + 0x30,
                if seed % 4 == 0 {
                    0.001f32.to_bits()
                } else {
                    r.f32(2.0)
                },
            );
            let pat = (seed / 8) % 4;
            let (t38, t3c) = match pat {
                0 => (0u32, 0u32),
                1 => (5, 0),
                2 => (0, 7),
                _ => (5, 7),
            };
            put32(c, this + FENCE_LEFT_TIMER, t38);
            put32(c, this + FENCE_RIGHT_TIMER, t3c);
            put32(c, GAME_GP - GP_IMPACT_SCALE, 0.001f32.to_bits());
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- Fence_AddImpulse. ---------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches: clamp
    // at 1.0 (strict > 1.0 vs not, including exact 1.0), speed zero vs nonzero, impulse < 0 vs >=
    // 0 in the zero-speed branch, velocity < 0 vs >= 0 in the nonzero branch, and edge/random
    // floats. The three gp-relative factors have distinct values so a wrong offset shows in RAM.

    pair_void!(
        old_add_impulse,
        new_add_impulse,
        ssx3_ee::s11::f_0034d6f0__generated,
        a_fence_add_impulse
    );

    #[test]
    fn fence_add_impulse_boundary() {
        fakes::boundary_mapped(
            old_add_impulse,
            new_add_impulse,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ADD_IMPULSE);
                let this = SELF;
                fill(c, &mut r, this, 0x40 / 4);
                let (wind, impulse, velocity) = match seed % 8 {
                    0 => (0.2f32.to_bits(), 0.3f32.to_bits(), 0.0f32.to_bits()),
                    1 => (0.9f32.to_bits(), (-0.5f32).to_bits(), 0.0f32.to_bits()),
                    2 => (0.0f32.to_bits(), 0.0f32.to_bits(), 0.0f32.to_bits()),
                    3 => (0.5f32.to_bits(), 1.0f32.to_bits(), 2.0f32.to_bits()),
                    4 => (0.3f32.to_bits(), (-0.1f32).to_bits(), (-2.0f32).to_bits()),
                    5 => (1.0f32.to_bits(), 0.0f32.to_bits(), 0.0f32.to_bits()),
                    6 => (r.edge_f32(), r.edge_f32(), r.edge_f32()),
                    _ => (r.edge_f32(), r.edge_f32(), r.edge_f32()),
                };
                put32(c, this + FENCE_AMPLITUDE, wind);
                put32(c, this + FENCE_VELOCITY, velocity);
                put32(c, GAME_GP - GP_FENCE_NEG_IMPULSE, (-0.1f32).to_bits());
                put32(c, GAME_GP - GP_FENCE_NEG_VEL, (-0.2f32).to_bits());
                put32(c, GAME_GP - GP_IMPULSE_POS, 0.1f32.to_bits());
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.f[12] = impulse;
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }
}
