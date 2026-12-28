//! `flagset` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flagset-1`): the flag-manager lifecycle and group loader, the flag-add
//! search, and the fence update/impulse helpers.
//!
//! The flag manager's head and its fifteen flag groups are typed state
//! ([`crate::flagstate`]): the manager and group fields are reached through them, and the
//! offsets below are only the view's layout and the fixtures'. The vtable words, the fence
//! fields, the stream/object vtables and the `gp`-relative constants stay in guest RAM.
//! `cFlagManager_Load` releases a group before the stream reads its header from the block.
//! Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated bodies' (same-unit calls included). The whole 64-bit `a1` of `cFlagManager_ctor`,
//! `cFlagManager_dtor`'s flags and `cFlagManager_AddFlag`'s node/desc are forwarded unchanged.
//!
//! `cFlagManager_GroupUpdate` (0x0034b818) and `cFlagManager_GroupRender` (0x0034b9b0) are typed
//! here. `GroupUpdate` lends (`scratch::lend`) a `0x280`-byte vertex buffer to
//! `cFlagManager_GroupComputeVerts` (called by address: the owned core still lives in `flagset_3`)
//! and passes it on to the group mesh's virtual slot 3; the phase, blend and scroll arithmetic runs
//! on [`FpuF32`]. `GroupRender` lends `0x60` bytes: the culling box at `+0`/`+0x10`, the hidden
//! view data the render context's slot 43 writes at `+0x20` (passed on in `a3` to the cull slot
//! 93), and the identity-plus-offset matrix at `+0` handed to the group mesh's draw slot 7.
//!
//! Floats: fence scalar arithmetic runs on [`FpuF32`] in the old FPU operation order; the fence
//! impact dot product uses [`VuF32`] in the old VU0 lane order and publishes the old VF3/VF4/
//! VF5/VF6.x/ACC.x leftovers through `vu0_scratch` (matching the old VU state). `Fence_Update`,
//! `Fence_v40` and `Fence_KickFromNeighbour` keep the 60 Hz tick conversion (`rate_step_60` /
//! `ticks_from_frames60(4)`), which is exact at 60 Hz. `cFlagManager_ctor`'s 0.5/0.25 stores use
//! the raw float bit patterns. Not reproduced on purpose: cycle charges, guest stack frames and
//! saved registers, stale argument registers for callees that ignore them, volatile FPU register
//! leftovers, the `qmfc2` GPR leftovers of `Fence_v40`, and event back-edge delivery timing (native
//! code charges no cycles, so the 60 Hz fixtures never make an event due). The held group
//! functions are typed above (the event back edges of their loops are not delivered either). Kernel services: none.

use crate::abi::{arg, arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::flagstate::{FlagGroup, FlagManager, ROSTER_LEN};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;
use ssx3_game_base::world::{current_cache, instance_loaded};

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

/// `cFlagManager`'s guest vtable word: its offset and the value the constructor installs.
const MANAGER_VTABLE: u32 = 0x0c;
const MANAGER_VTABLE_VALUE: u32 = 0x0048_fb80;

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

/// Group mesh vtable (`mesh+4`): slot 3 (`setVertices`) `{i16 delta; u16; u32 fn}` at `+0x18`;
/// the model draw handler's slot 7 at `+0x38`.
const MESH_VTABLE: u32 = 0x04;
const MESH_SET_VERTS_SLOT: u32 = 0x18;
const HANDLER_DRAW_SLOT: u32 = 0x38;

/// A flag model (`sFsModel`): its draw argument at `+0x94`, position at `+0x10`, culling box at
/// `+0x60..+0x78`, the load state byte at `+0x7d` and the load table slot at `+0x7e`.
const MODEL_POS: u32 = 0x10;
const MODEL_BOX_MIN: u32 = 0x60;
const MODEL_BOX_MAX: u32 = 0x6c;
const MODEL_DRAW_ARG: u32 = 0x94;

/// The render context (`D_004A5B80`): render-state stack top at `+0xe84`, virtual table at
/// `+0x10d8` (slot 43 `+0x158`, cull slot 93 `+0x2e8`, draw slot 96 `+0x300`).
const CTX_STACK_TOP: u32 = 0xe84;
const CTX_VTABLE: u32 = 0x10d8;
const CTX_SLOT_MATRIX: u32 = 0x158;
const CTX_SLOT_CULL: u32 = 0x2e8;
const CTX_SLOT_DRAW: u32 = 0x300;
const RENDER_STATE_SIZE: u32 = 0x14;

/// `D_00501420` (the base flag render state) and `D_004FF1A0` (the identity matrix).
const FLAG_RENDER_STATE: u32 = 0x0050_1420;
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;

/// `gp`-relative words: `gp + off` (the update/render enables and the load table) and the
/// render-context pointer; `gp - 0x2b00` is the scroll threshold (0.001).
const GP_UPDATE_ON: u32 = 0x1150;
const GP_RENDER_ON: u32 = 0x1154;
const GP_RENDER_CTX: u32 = 0x2a90;
const GP_SCROLL_EPS: u32 = 0x2b00;

/// The vertex buffer lent to `GroupComputeVerts` and the mesh (the old `GroupUpdate` frame's
/// size, an upper bound of the grid), and the render buffer lent per group render: the culling
/// boxes (`+0`, `+0x10`), the view data slot 43 writes (`+0x20..0x60`) and the draw matrix (`+0`).
const GROUP_VERTS_BYTES: u32 = 0x280;
const GROUP_RENDER_BYTES: u32 = 0x60;

const WORLD_GET_FLAG_MANAGER: u32 = 0x002d_1cb0;
const WORLD_GET_AI_FRAME_COUNT: u32 = 0x002d_1c98;
const GROUP_COMPUTE_VERTS: u32 = 0x0034_bca0;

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

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- cFlagManager_GroupLoad (0x34c378). -------------------------------------------------------

/// `void cFlagManager_GroupLoad(cFlagGroup* self, Stream* stream)` (0x34c378): let the stream's
/// virtual slot 2 create the mesh data `(self, 0x60)` (the descriptor, the track key and the
/// member count), read `count` items through slot 3 into `self + 0x94`, then build the mesh for
/// the first item when the re-read count is positive. A stream count above 60 halts: the
/// roster holds 60 flags.
pub fn cflag_manager_group_load(c: &mut Cpu, group_full: u64, stream_full: u64) -> R<()> {
    let group = group_full as u32;
    let stream = stream_full as u32;
    // The stream reads and writes the group's header in the block: hand it the bytes.
    c.release_object(group);

    // stream->vt[2](stream + delta, self, 0x60)
    let vt = rd32(c, stream);
    let delta = c.lh(vt.wrapping_add(STREAM_SLOT2)) as u32;
    let target = rd32(c, vt.wrapping_add(STREAM_SLOT2 + 4));
    let a0 = sx(stream.wrapping_add(delta));
    call_full(
        c,
        target,
        [
            a0 as u64,
            group_full,
            FlagGroup::STREAM_BYTES as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    // The header the stream just wrote is loaded as the typed group from here on.
    let mut count = c.read_object::<FlagGroup, _>(group, |g| g.count);
    if count as i64 > ROSTER_LEN as i64 {
        (c.hooks.fatal)(
            c,
            C_FLAG_MANAGER_GROUP_LOAD,
            &format!(
                "cFlagManager_GroupLoad: roster count {count} is above the {} flags a group holds",
                ROSTER_LEN
            ),
        );
        return Err(Unwound);
    }
    if (count as i64) > 0 {
        let mut index: u32 = 0;
        loop {
            index = index.wrapping_add(1);
            let vt = rd32(c, stream);
            let delta = c.lh(vt.wrapping_add(STREAM_SLOT3)) as u32;
            let target = rd32(c, vt.wrapping_add(STREAM_SLOT3 + 4));
            let a0 = sx(stream.wrapping_add(delta));
            let item = call_full(c, target, [a0 as u64, 0, 0, 0, 0, 0, 0, 0])?;
            c.object::<FlagGroup>(group).roster[(index - 1) as usize] = item as u32;
            // The reread is trusted: no item reader writes this group's count (the replay resolver writes a separate instance slot).
            count = c.read_object::<FlagGroup, _>(group, |g| g.count);
            let more = ((index as i32) as i64) < (count as i64);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, GROUP_LOAD_LOOP_HEAD);
            }
        }
    }

    // The old body loaded the count once more before this decision.
    count = c.read_object::<FlagGroup, _>(group, |g| g.count);
    if (count as i64) > 0 {
        let first = c.read_object::<FlagGroup, _>(group, |g| g.roster[0]);
        call_full(
            c,
            FLAG_MANAGER_GROUP_BUILD_MESH,
            [group_full, sx(first), 0, 0, 0, 0, 0, 0],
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
    // The vtable word stays guest.
    c.bus
        .write32(this.wrapping_add(MANAGER_VTABLE), MANAGER_VTABLE_VALUE);
    // Typed before its groups are: the load reads the whole block, theirs included.
    c.object::<FlagManager>(this);
    let mut group = sx(FlagManager::group_addr(this, 0)) as u64;
    let mut remaining: u32 = FlagManager::LAST_GROUP;
    loop {
        call_full(c, C_FLAG_MANAGER_GROUP_CTOR, [group, 0, 0, 0, 0, 0, 0, 0])?;
        remaining = remaining.wrapping_sub(1);
        let more = remaining != u32::MAX;
        group = sx((group as u32).wrapping_add(FlagGroup::SIZE)) as u64;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, CTOR_LOOP_HEAD);
        }
    }
    {
        let m = c.object::<FlagManager>(this);
        m.base = 0x3f00_0000;
        m.delta = 0x3e80_0000;
        m.phase = 0;
        m.wind = 0;
    }
    Ok(self_full)
}

// --- cFlagManager_dtor (0x34c4b8). ------------------------------------------------------------

/// `void cFlagManager_dtor(cFlagManager* self, int flags)` (0x34c4b8): install the flag-manager
/// vtable, call each embedded group's virtual destructor slot backwards from group 14 to 0 with
/// the delete flag 0, then destroy the game process with the whole 64-bit flags word.
pub fn c_flag_manager_dtor(c: &mut Cpu, self_low: u32, flags_full: u64) -> R<()> {
    // The vtable word stays guest.
    c.bus
        .write32(self_low.wrapping_add(MANAGER_VTABLE), MANAGER_VTABLE_VALUE);
    let end = self_low.wrapping_add(FlagManager::SIZE);
    let first_group = FlagManager::group_addr(self_low, 0);
    if first_group != 0 && first_group != end {
        let mut group = end.wrapping_sub(FlagGroup::SIZE);
        loop {
            let vt = c.lw(group.wrapping_add(FlagGroup::VTABLE)) as u32;
            let delta = c.lh(vt.wrapping_add(ELEM_DTOR_SLOT)) as u32;
            let target = c.lw(vt.wrapping_add(ELEM_DTOR_SLOT + 4)) as u32;
            let a0 = sx(group.wrapping_add(delta));
            call_full(c, target, [a0 as u64, 0, 0, 0, 0, 0, 0, 0])?;
            let more = first_group != group;
            group = group.wrapping_sub(FlagGroup::SIZE);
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
    let mut group = FlagManager::group_addr(this_low, 0);
    let mut step = 0u32;
    loop {
        step = step.wrapping_add(1);
        if c.read_object::<FlagGroup, _>(group, |g| g.count) != 0 {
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
        group = group.wrapping_add(FlagGroup::SIZE);
        let more = ((step as i32) as i64) < (FlagManager::GROUP_COUNT as i64);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, ADD_FLAG_FIRST_HEAD);
        }
    }

    let mut group = FlagManager::group_addr(this_low, 0);
    let mut step = 0u32;
    loop {
        step = step.wrapping_add(1);
        if c.read_object::<FlagGroup, _>(group, |g| g.count) == 0 {
            call_full(
                c,
                C_FLAG_MANAGER_GROUP_ADD_FLAG,
                [sx(group) as u64, desc_full, node_full, 0, 0, 0, 0, 0],
            )?;
            return Ok(());
        }
        group = group.wrapping_add(FlagGroup::SIZE);
        let more = ((step as i32) as i64) < (FlagManager::GROUP_COUNT as i64);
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
/// groups in order, forwarding the whole incoming `a1`.
pub fn c_flag_manager_load(c: &mut Cpu, self_low: u32, arg_full: u64) -> R<()> {
    let mut group = sx(FlagManager::group_addr(self_low, 0)) as u64;
    let mut remaining: i32 = FlagManager::LAST_GROUP as i32;
    loop {
        call_full(
            c,
            C_FLAG_MANAGER_GROUP_LOAD,
            [group, arg_full, 0, 0, 0, 0, 0, 0],
        )?;
        remaining -= 1;
        let more = remaining >= 0;
        group = sx((group as u32).wrapping_add(FlagGroup::SIZE)) as u64;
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

// --- cFlagManager_GroupUpdate (0x0034b818). -----------------------------------------------------

/// `void cFlagManager_GroupUpdate(cFlagGroup* self)` (0x0034b818): return when the flag manager
/// is not enabled, the group inactive or its mesh missing; otherwise advance the four phase
/// accumulators by `blend + wind * (1 - blend)` times their steps (wrapping at 1.0), rebuild the
/// vertices when the frame parity matches (`GroupComputeVerts` into a `0x280`-byte frame buffer,
/// then the mesh's slot 3 with that buffer) and scroll `v`/`u` when either speed exceeds 0.001.
///
/// Not reproduced on purpose: cycle charges, the empty `0x31`-step delay loop and the event
/// back-edge delivery of the phase loop.
pub fn cflag_manager_group_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    if rd32(c, gp.wrapping_add(GP_UPDATE_ON)) == 0 {
        return Ok(());
    }
    // The group's values are taken once for the whole update.
    let (count, mesh, blend, speeds, mut phases, scroll_speeds, tex_v, tex_u, parity) = c
        .read_object::<FlagGroup, _>(this, |g| {
            (
                g.count,
                g.mesh,
                g.wind_blend,
                g.speeds,
                g.phases,
                g.scroll_speeds,
                g.tex_v,
                g.tex_u,
                g.parity,
            )
        });
    if count == 0 {
        return Ok(());
    }
    if mesh == 0 {
        return Ok(());
    }
    let wind_object = call_full(c, WORLD_GET_FLAG_MANAGER, [0; 8])? as u32;

    // step = blend + wind * (1 - blend); phase[i] += speed[i] * step, wrapping at 1.0.
    let blend = FpuF32(blend);
    let wind = FpuF32(c.read_object::<FlagManager, _>(wind_object, |m| m.wind));
    let step = blend + wind * (FpuF32::ONE - blend);
    for i in 0..4usize {
        let speed = FpuF32(speeds[i]);
        let acc = FpuF32(phases[i]);
        let mut phase = acc + speed * step;
        if FpuF32::ONE.le(phase) {
            phase = phase - FpuF32::ONE;
        }
        phases[i] = phase.0;
    }
    c.object::<FlagGroup>(this).phases = phases;

    // Rebuild the vertices on the frames whose parity the group was set up for.
    let frame = call_full(c, WORLD_GET_AI_FRAME_COUNT, [0; 8])? as u32 as i32;
    if frame.wrapping_rem(2) == parity {
        lend(c, GROUP_VERTS_BYTES, |c, buf| -> R<()> {
            call_full(
                c,
                GROUP_COMPUTE_VERTS,
                [this_full, sx(buf), 0, 0, 0, 0, 0, 0],
            )?;
            let vt = rd32(c, mesh.wrapping_add(MESH_VTABLE));
            let delta = c.lh(vt.wrapping_add(MESH_SET_VERTS_SLOT)) as u32;
            let target = rd32(c, vt.wrapping_add(MESH_SET_VERTS_SLOT + 4));
            call_full(
                c,
                target,
                [
                    sx(mesh.wrapping_add(delta)),
                    sx(buf),
                    sx(mesh),
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            Ok(())
        })?;
    }

    // Scroll the texture offsets while either speed is above the threshold.
    let scroll_v = FpuF32(scroll_speeds[0]);
    let scroll_u = FpuF32(scroll_speeds[1]);
    let eps = gp_float(c, GP_SCROLL_EPS);
    if eps.lt(scroll_v) || eps.lt(scroll_u) {
        let mut v = FpuF32(tex_v) + scroll_v;
        if FpuF32::ONE.lt(v) {
            v = v - FpuF32::ONE;
        }
        let mut u = FpuF32(tex_u) + scroll_u;
        if FpuF32::ONE.lt(u) {
            u = u - FpuF32::ONE;
        }
        let g = c.object::<FlagGroup>(this);
        g.tex_v = v.0;
        g.tex_u = u.0;
    }
    Ok(())
}

// --- cFlagManager_GroupRender (0x0034b9b0). -----------------------------------------------------

/// Copy a `0x14`-byte render state: read all bytes first (the old `ldl`/`ldr` pairs read both
/// doublewords and the trailing word before the `sdl`/`sdr` stores), then write them.
pub(crate) fn copy_render_state(c: &mut Cpu, src: u32, dst: u32) {
    let mut bytes = [0u8; RENDER_STATE_SIZE as usize];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    for (i, b) in bytes.iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), *b);
    }
}

/// Cull one model against the context's box test (slot 93, with the camera matrix slot 43 wrote
/// into the hidden buffer at `frame+0x20`) and draw it through the group mesh (slot 7) or the
/// context (slot 96).
fn render_group_model(
    c: &mut Cpu,
    ctx: u32,
    tex: (u32, u32, u32),
    model: u32,
    frame: u32,
) -> R<()> {
    let vt = rd32(c, ctx.wrapping_add(CTX_VTABLE));
    let cull_delta = c.lh(vt.wrapping_add(CTX_SLOT_CULL)) as u32;
    let cull_this = ctx.wrapping_add(cull_delta);
    for k in 0..3u32 {
        let lo = rd32(c, model.wrapping_add(MODEL_BOX_MIN + 4 * k));
        wr32(c, frame.wrapping_add(4 * k), lo);
        let hi = rd32(c, model.wrapping_add(MODEL_BOX_MAX + 4 * k));
        wr32(c, frame.wrapping_add(0x10 + 4 * k), hi);
    }
    wr32(c, frame.wrapping_add(0xc), FpuF32::ONE.0);
    wr32(c, frame.wrapping_add(0x1c), FpuF32::ONE.0);

    let matrix_vt = rd32(c, ctx.wrapping_add(CTX_VTABLE));
    let matrix_delta = c.lh(matrix_vt.wrapping_add(CTX_SLOT_MATRIX)) as u32;
    let matrix_fn = rd32(c, matrix_vt.wrapping_add(CTX_SLOT_MATRIX + 4));
    call_full(
        c,
        matrix_fn,
        [
            sx(frame.wrapping_add(0x20)),
            sx(ctx.wrapping_add(matrix_delta)),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let cull_fn = rd32(c, vt.wrapping_add(CTX_SLOT_CULL + 4));
    let culled = call_full(
        c,
        cull_fn,
        [
            sx(cull_this),
            sx(frame),
            sx(frame.wrapping_add(0x10)),
            sx(frame.wrapping_add(0x20)),
            0,
            0,
            0,
            0,
        ],
    )?;
    if culled == 1 {
        return Ok(());
    }

    // The identity matrix with the group's texture offset in row 3, lent to the draw call.
    for row in 0..4u32 {
        let q = c.bus.read128(IDENTITY_MATRIX.wrapping_add(16 * row));
        c.bus.write128(frame.wrapping_add(16 * row), q);
    }
    let (offset_x, offset_y, handler) = tex;
    wr32(c, frame.wrapping_add(0x30), offset_x);
    wr32(c, frame.wrapping_add(0x34), offset_y);
    let pos = model.wrapping_add(MODEL_POS);
    if handler != 0 {
        let handler_vt = rd32(c, handler.wrapping_add(MESH_VTABLE));
        let draw_arg = rd32(c, model.wrapping_add(MODEL_DRAW_ARG));
        let delta = c.lh(handler_vt.wrapping_add(HANDLER_DRAW_SLOT)) as u32;
        let target = rd32(c, handler_vt.wrapping_add(HANDLER_DRAW_SLOT + 4));
        call_full(
            c,
            target,
            [
                sx(handler.wrapping_add(delta)),
                sx(pos),
                sx(draw_arg),
                sx(frame),
                0,
                0,
                0,
                0,
            ],
        )?;
    } else {
        let draw_vt = rd32(c, ctx.wrapping_add(CTX_VTABLE));
        let delta = c.lh(draw_vt.wrapping_add(CTX_SLOT_DRAW)) as u32;
        let target = rd32(c, draw_vt.wrapping_add(CTX_SLOT_DRAW + 4));
        call_full(
            c,
            target,
            [sx(ctx.wrapping_add(delta)), sx(model), 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void cFlagManager_GroupRender(cFlagGroup* self)` (0x0034b9b0): return when the flag manager
/// is not enabled; otherwise push the base flag render state on the render context's state
/// stack (blend words `0xff000`/`0x2c` when the group's mode byte is set, else `0x14`), render
/// every loaded model of the group and pop the state.
///
/// Not reproduced on purpose: cycle charges and the event back-edge delivery of the model loop.
pub fn cflag_manager_group_render(c: &mut Cpu, group_full: u64) -> R<()> {
    let group = group_full as u32;
    let gp = c.g[GP][0] as u32;
    if rd32(c, gp.wrapping_add(GP_RENDER_ON)) == 0 {
        return Ok(());
    }
    let ctx = rd32(c, gp.wrapping_add(GP_RENDER_CTX));
    let top_at = ctx.wrapping_add(CTX_STACK_TOP);

    // `*(top + 1) = *top; *++top = D_00501420;`
    let top = rd32(c, top_at);
    copy_render_state(c, top, top.wrapping_add(RENDER_STATE_SIZE));
    let top = rd32(c, top_at);
    let pushed = top.wrapping_add(RENDER_STATE_SIZE);
    wr32(c, top_at, pushed);
    copy_render_state(c, FLAG_RENDER_STATE, pushed);
    // The group's values are taken once for the whole render.
    let (modeled, count, roster, tex_v, tex_u, mesh) = c.read_object::<FlagGroup, _>(group, |g| {
        (g.mode != 0, g.count, g.roster, g.tex_v, g.tex_u, g.mesh)
    });
    if !modeled {
        let state = rd32(c, top_at);
        let w = rd32(c, state.wrapping_add(4));
        wr32(c, state.wrapping_add(4), (w & !0x7c) | 0x14);
    } else {
        let state = rd32(c, top_at);
        let w = rd32(c, state);
        wr32(c, state, (w & 0xfff0_0fff) | 0x000f_f000);
        let state = rd32(c, top_at);
        let w = rd32(c, state.wrapping_add(4));
        wr32(c, state.wrapping_add(4), (w & !0x7c) | 0x2c);
    }

    lend(c, GROUP_RENDER_BYTES, |c, frame| -> R<()> {
        if count > 0 {
            let mut i: u32 = 0;
            loop {
                let model = roster[i as usize];
                let cache = current_cache(c);
                if instance_loaded(c, cache, model) {
                    render_group_model(c, ctx, (tex_v, tex_u, mesh), model, frame)?;
                }
                i += 1;
                if (i as i32) >= count {
                    break;
                }
            }
        }
        Ok(())
    })?;

    let top = rd32(c, top_at);
    wr32(c, top_at, top.wrapping_sub(RENDER_STATE_SIZE));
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

fn a_cflag_manager_group_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cflag_manager_group_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_cflag_manager_group_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cflag_manager_group_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_b818,
        a_cflag_manager_group_update,
        "cFlagManager_GroupUpdate",
    ),
    (
        0x0034_b9b0,
        a_cflag_manager_group_render,
        "cFlagManager_GroupRender",
    ),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;

    const MODEL_LOAD_BYTE: u32 = 0x7d;
    const MODEL_TABLE_SLOT: u32 = 0x7e;
    const GP_LOAD_TABLE: u32 = 0x16c8;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `flagset`).
    const GATE: u32 = DATA + 0x2b90;
    const MAGIC: u32 = 0x5e22_000a;

    /// Group fields the fixtures write.
    const GROUP_TRACK: u32 = 0x58;
    const GROUP_ACTIVE: u32 = 0x5c;
    const GROUP_ITEMS: u32 = 0x94;
    const GROUP_FLAG_MODE: u32 = 0x03;
    const GROUP_PHASE_STEP: u32 = 0x04;
    const GROUP_BLEND: u32 = 0x4c;
    const GROUP_SCROLL_V: u32 = 0x50;
    const GROUP_SCROLL_U: u32 = 0x54;
    const GROUP_MESH: u32 = 0x60;
    const GROUP_PHASE_ACC: u32 = 0x78;
    const GROUP_V: u32 = 0x88;
    const GROUP_U: u32 = 0x8c;
    const GROUP_PARITY: u32 = 0x90;
    /// The manager's gust strength (`FlagManager::wind`).
    const WIND_STRENGTH: u32 = 0x10;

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

    /// A journaled register: a pointer into the stack window below the fixture's `sp` (the two
    /// sides lay their lent buffers out differently there) is one token, as in the call log.
    fn stack_token(v: u64) -> u64 {
        let sp = crate::difftest::SP;
        crate::difftest::vectors::value_or_stack(v, &(sp.wrapping_sub(0x4000)..sp))
    }

    fn journal(c: &mut Cpu, vals: &[u64]) {
        let n = c.bus.read32(JOURNAL);
        let at = JOURNAL + 0x20 + n * 0x20;
        for (i, v) in vals.iter().take(4).enumerate() {
            c.bus.write64(at + 8 * i as u32, stack_token(*v));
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
    // Every third seed starts from a live typed group with no flags whose block claims nine:
    // the stream's slot 2 then writes a header of 1..3 items, which the old body sees because
    // `old_group_load` releases the group first.

    /// `CFG + 0x10`: one more than the member count the load fixtures' slot-2 fake writes
    /// (0: it writes nothing, and the body reads the count in the block).
    const CFG_LOAD_COUNT: u32 = CFG + 0x10;
    /// `CFG + 0x14`: the track key the same fake writes.
    const CFG_LOAD_TRACK: u32 = CFG + 0x14;

    thread_local! {
        /// Whether a `FlagGroup` was live when the load fixtures' stream was last called.
        static LIVE_AT_STREAM: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }

    /// The load fixtures' stream slot 2 (`Read(this, group, 0x60)`): writes the header a real
    /// stream would, then answers like the other fakes. Records whether the group was live.
    fn stream_reads_header(c: &mut Cpu, target: u32) {
        if target == fakes::FAKE {
            let group = c.g[A1][0] as u32;
            LIVE_AT_STREAM.with(|l| l.set(Some(c.live_object::<FlagGroup>(group).is_some())));
            let count = c.bus.read32(CFG_LOAD_COUNT);
            if count != 0 {
                let track = c.bus.read32(CFG_LOAD_TRACK);
                c.bus.write32(group + GROUP_TRACK, track);
                c.bus.write32(group + GROUP_ACTIVE, count - 1);
            }
        }
        fakes::fake_call(c, target);
    }

    /// A live group with no flags (typed track `0x1111`) whose block claims nine flags on
    /// another track; the stream's slot 2 then writes `count` items on track `0x3333`.
    fn live_group_loaded_from(
        c: &mut Cpu,
        group: u32,
        stream: u32,
        vt: u32,
        r: &mut Rng,
        seed: u32,
        count: u32,
    ) {
        fill(c, r, group, 0x100 / 4);
        fill(c, r, stream, 0x10 / 4);
        fill(c, r, vt, 0x40 / 4);
        {
            let g = c.object::<FlagGroup>(group);
            g.count = 0;
            g.track = 0x1111;
            g.roster = [0; 60];
        }
        put32(c, group + GROUP_TRACK, 0x2222);
        put32(c, group + GROUP_ACTIVE, 9);
        put32(c, stream, vt);
        put16(c, vt + STREAM_SLOT2, delta_for(seed, r) as u16);
        put32(c, vt + STREAM_SLOT2 + 4, fakes::FAKE);
        put16(c, vt + STREAM_SLOT3, delta_for(seed / 3, r) as u16);
        put32(c, vt + STREAM_SLOT3 + 4, fakes::FAKE + 0x10);
        put32(c, CFG_LOAD_COUNT, count.wrapping_add(1));
        put32(c, CFG_LOAD_TRACK, 0x3333);
        c.hooks.miss = stream_reads_header;
    }

    fn new_group_load(c: &mut Cpu) {
        a_cflag_manager_group_load(c);
    }

    fn old_group_load(c: &mut Cpu) {
        // The old body reads the block: it gets the live group's bytes.
        c.release_object(SELF);
        ssx3_ee::s11::f_0034c378__generated(c);
    }

    #[test]
    fn cflag_manager_group_load_boundary() {
        fakes::boundary(old_group_load, new_group_load, 72, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_GROUP_LOAD);
            let group = SELF;
            let stream = STREAM;
            let vt = VT;
            if seed % 3 == 0 {
                live_group_loaded_from(c, group, stream, vt, &mut r, seed, 1 + (seed / 3) % 3);
            } else {
                fill(c, &mut r, group, 0x100 / 4);
                fill(c, &mut r, stream, 0x10 / 4);
                fill(c, &mut r, vt, 0x40 / 4);
                let count = [0xffff_ffffu32, 0, 1, 2, 3, 5][((seed / 3) % 6) as usize];
                put32(c, group + GROUP_ACTIVE, count);
                put32(c, stream, vt);
                put16(c, vt + STREAM_SLOT2, delta_for(seed, &mut r) as u16);
                put32(c, vt + STREAM_SLOT2 + 4, fakes::FAKE);
                put16(c, vt + STREAM_SLOT3, delta_for(seed / 3, &mut r) as u16);
                put32(c, vt + STREAM_SLOT3 + 4, fakes::FAKE + 0x10);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | group as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// `GroupLoad` hands the stream a released group and takes the header the stream wrote
    /// back: the live count of zero gives way to the stream's items, which reach the roster,
    /// and the mesh is rebuilt from the first.
    #[test]
    fn group_load_takes_the_header_the_stream_wrote() {
        let mut c = crate::difftest::fresh();
        let mut r = prepare(&mut c, 1, ENTRY_GROUP_LOAD);
        LIVE_AT_STREAM.with(|l| l.set(None));
        live_group_loaded_from(&mut c, SELF, STREAM, VT, &mut r, 1, 2);
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = STREAM as u64;
        new_group_load(&mut c);
        assert_eq!(
            LIVE_AT_STREAM.with(|l| l.get()),
            Some(false),
            "the group was released before the stream call"
        );
        let (count, track, first, second) =
            c.read_object::<FlagGroup, _>(SELF, |g| (g.count, g.track, g.roster[0], g.roster[1]));
        assert_eq!((count, track), (2, 0x3333));
        assert_ne!(first, 0, "the stream's first item is in the roster");
        assert_ne!(second, 0, "and its second");
        assert_eq!(c.bus.read32(JOURNAL), 1, "the mesh was rebuilt");
        assert_eq!(c.bus.read64(JOURNAL + 0x20), SELF as u64);
        assert_eq!(c.bus.read64(JOURNAL + 0x28), sx(first) as u64);
    }

    /// Three loads in a row, seeded once: only the stream changes between loads (3, then 1,
    /// then 0 items, on new tracks). Each load replaces the active prefix; the slots past the
    /// new count keep the earlier load's items, as the generated body leaves them, and a
    /// flush writes the result to the block.
    #[test]
    fn group_load_reloads_and_flushes() {
        let mut c = crate::difftest::fresh();
        let mut r = prepare(&mut c, 0, ENTRY_GROUP_LOAD);
        live_group_loaded_from(&mut c, SELF, STREAM, VT, &mut r, 0, 3);
        put32(&mut c, CFG_LOAD_TRACK, 0x3333);
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = STREAM as u64;
        new_group_load(&mut c);
        let first = c.read_object::<FlagGroup, _>(SELF, |g| {
            (g.count, g.track, [g.roster[0], g.roster[1], g.roster[2]])
        });
        assert_eq!((first.0, first.1), (3, 0x3333));
        assert!(first.2.iter().all(|&i| i != 0), "the items were read");
        let mut previous = first.2;
        for (count, track) in [(1u32, 0x4444u32), (0, 0x5555)] {
            // Only the stream changes: the group is not reseeded between loads.
            put32(&mut c, CFG_LOAD_COUNT, count + 1);
            put32(&mut c, CFG_LOAD_TRACK, track);
            c.g[A0][0] = SELF as u64;
            c.g[A1][0] = STREAM as u64;
            new_group_load(&mut c);
            let (loaded, key, items) = c.read_object::<FlagGroup, _>(SELF, |g| {
                (g.count, g.track, [g.roster[0], g.roster[1], g.roster[2]])
            });
            assert_eq!((loaded, key), (count as i32, track));
            assert!(
                items[..count as usize].iter().all(|&i| i != 0),
                "the items were read"
            );
            assert_eq!(
                &items[count as usize..],
                &previous[count as usize..],
                "the slots past the new count keep the earlier items: {items:x?}"
            );
            if count > 0 {
                assert_ne!(items[0], previous[0], "the new load's items are its own");
            }
            previous = items;
            c.flush_objects();
            assert_eq!(c.bus.read32(SELF + GROUP_ACTIVE), count);
            assert_eq!(c.bus.read32(SELF + GROUP_TRACK), track);
            assert_eq!(
                c.bus.read32(SELF + GROUP_ITEMS + 8),
                first.2[2],
                "the third slot still holds the first load's item in the block"
            );
        }
        assert_eq!(c.bus.read32(JOURNAL), 2, "a mesh per load that had items");
    }

    /// A stream count above the 60 flags a group holds halts before any item is read, naming
    /// the function and the count; 60 flags load.
    #[test]
    fn group_load_halts_on_a_count_above_the_roster() {
        thread_local! {
            static HALT: std::cell::RefCell<Option<(u32, String)>> = const { std::cell::RefCell::new(None) };
        }
        fn halting(_: &mut Cpu, pc: u32, msg: &str) {
            HALT.with(|h| *h.borrow_mut() = Some((pc, msg.to_string())));
        }
        let mut halts = 0;
        for count in [60u32, 61, 0x7fff_ffff] {
            let mut c = crate::difftest::fresh();
            let mut r = prepare(&mut c, 0, ENTRY_GROUP_LOAD);
            live_group_loaded_from(&mut c, SELF, STREAM, VT, &mut r, 0, count);
            c.hooks.fatal = halting;
            c.g[A0][0] = SELF as u64;
            c.g[A1][0] = STREAM as u64;
            let loaded = cflag_manager_group_load(&mut c, sx(SELF) as u64, STREAM as u64);
            let halt = HALT.with(|h| h.borrow().clone());
            HALT.with(|h| *h.borrow_mut() = None);
            if count <= 60 {
                assert!(loaded.is_ok(), "count {count} loads");
                assert_eq!(halt, None);
                assert_eq!(c.bus.read32(JOURNAL), 1, "the mesh was rebuilt");
                assert_eq!(
                    c.read_object::<FlagGroup, _>(SELF, |g| g.count),
                    60,
                    "every roster slot holds an item"
                );
                assert_ne!(
                    c.read_object::<FlagGroup, _>(SELF, |g| g.roster[59]),
                    0,
                    "the sixtieth slot holds the last item read"
                );
                assert_eq!(
                    c.bus.read32(fakes::LOG_COUNT),
                    61,
                    "the header read and sixty item reads"
                );
            } else {
                halts += 1;
                assert!(loaded.is_err(), "count {count} halted");
                assert_eq!(halt.as_ref().map(|(pc, _)| *pc), Some(ENTRY_GROUP_LOAD));
                assert_eq!(
                    halt.as_ref()
                        .map(|(_, m)| m.contains(&format!("roster count {count}"))),
                    Some(true),
                    "{halt:?}"
                );
                assert_eq!(
                    c.bus.read32(JOURNAL),
                    0,
                    "no item was read and no mesh built"
                );
                assert_eq!(c.bus.read32(fakes::LOG_COUNT), 1, "only the header read");
            }
        }
        assert_eq!(halts, 2);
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

    // --- n47: cFlagManager_GroupUpdate and cFlagManager_GroupRender. ----------------------------

    /// Second gate for the fakes below (the real-address fakes of the group functions).
    const GATE2: u32 = DATA + 0x2b98;
    const MAGIC2: u32 = 0x5e47_0001;
    // Words in the cleared `CFG` block: the wind object, the frame count, the cull answers.
    const CFG_WIND: u32 = CFG + 0x80;
    const CFG_FRAME: u32 = CFG + 0x88;
    const CFG_CULL_N: u32 = CFG + 0x90;
    const CFG_CULL: u32 = CFG + 0xa0;
    const CFG_DRAW_N: u32 = CFG + 0xe8;
    /// The copies of the lent stack buffers the real-address fakes make.
    const R_LOG: u32 = DATA + 0x6e000;

    const ENTRY_GROUP_UPDATE: u32 = 0x0034_b818;
    const ENTRY_GROUP_RENDER: u32 = 0x0034_b9b0;
    /// A real function address standing in for the render context's cull slot (its fake answers
    /// from `CFG_CULL`).
    const CULL_FN: u32 = 0x0034_b168;
    /// The same for the handler's draw slot.
    const DRAW_FN: u32 = 0x0034_c2e0;

    const R_CTX: u32 = DATA + 0x68000;
    const R_CVT: u32 = DATA + 0x6a000;
    const R_STATES: u32 = DATA + 0x6a400;
    const R_HOLDER: u32 = DATA + 0x6a800;
    const R_GROUP: u32 = DATA + 0x6b000;
    const R_MODEL: u32 = DATA + 0x6b400;
    const R_BASE: u32 = DATA + 0x6c000;
    const R_HANDLER: u32 = DATA + 0x6d000;
    const R_HVT: u32 = DATA + 0x6d100;

    macro_rules! gated2 {
        ($name:ident $shard:ident $gen:ident |$c:ident| $body:expr) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE2) != MAGIC2 {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body;
            }
        };
    }

    gated2!(fake_world_wind s09 f_002d1cb0__generated |c| {
        let v = c.bus.read64(CFG_WIND);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    });

    gated2!(fake_world_frame s09 f_002d1c98__generated |c| {
        let v = c.bus.read64(CFG_FRAME);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    });

    gated2!(fake_compute_verts s11 f_0034bca0__generated |c| {
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    /// Copy `len` guest bytes (the stack buffers a typed body fills and lends to a callee) out of
    /// the stack window, where the RAM comparison can see them.
    fn copy_guest(c: &mut Cpu, src: u32, dst: u32, len: u32) {
        for i in 0..len {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
    }

    gated2!(fake_cull s11 f_0034b168__generated |c| {
        let n = c.bus.read32(CFG_CULL_N);
        let answer = c.bus.read64(CFG_CULL + 8 * (n % 8));
        c.bus.write32(CFG_CULL_N, n + 1);
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        // The box (`a1`, `a2` = `a1 + 0x10`) and the hidden matrix (`a3`).
        let (box_at, matrix_at) = (c.g[A1][0] as u32, c.g[A3][0] as u32);
        copy_guest(c, box_at, R_LOG + 0x80 * (n % 8), 0x20);
        copy_guest(c, matrix_at, R_LOG + 0x80 * (n % 8) + 0x20, 0x40);
        c.g[V0][0] = answer;
        c.pc = c.g[RA][0] as u32;
    });

    gated2!(fake_draw s11 f_0034c2e0__generated |c| {
        let n = c.bus.read32(CFG_DRAW_N);
        c.bus.write32(CFG_DRAW_N, n + 1);
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        // The matrix lent in `a3`.
        let matrix_at = c.g[A3][0] as u32;
        copy_guest(c, matrix_at, R_LOG + 0x400 + 0x40 * (n % 8), 0x40);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    fn arm2(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1CB0),
                fake_world_wind,
                prev_cell(fake_world_wind),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1C98),
                fake_world_frame,
                prev_cell(fake_world_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034BCA0),
                fake_compute_verts,
                prev_cell(fake_compute_verts),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034B168),
                fake_cull,
                prev_cell(fake_cull),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034C2E0),
                fake_draw,
                prev_cell(fake_draw),
            );
        });
        c.bus.write32(GATE2, MAGIC2);
    }

    fn prepare2(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = prepare(c, seed, entry);
        arm2(c);
        r
    }

    fn pick_f32(k: u32, r: &mut Rng) -> u32 {
        match k % 5 {
            0 => 0.0f32.to_bits(),
            1 => 0.0005f32.to_bits(),
            2 => 0.02f32.to_bits(),
            3 => 0.5f32.to_bits(),
            _ => r.edge_f32(),
        }
    }

    // --- cFlagManager_GroupUpdate. -------------------------------------------------------------
    // Branches: update disabled (gp+0x1150 == 0), group inactive (+0x5c == 0) and mesh missing
    // (+0x60 == 0) early returns; blend 0, 0.5, 1, random; four phases with and without the 1.0
    // wrap; frame count 0, 1, 2, 3, -1, -2, i32::MAX, i32::MIN (sign-extended whole v0), 100,
    // 101 against a matching and a non-matching parity (compute-verts call with the whole group
    // pointer and the frame buffer, then the slot-3 call with the mesh in a2); scroll speeds
    // 0 / 0.0005 / 0.02 / 0.5 / random in both lanes (neither above the threshold, only v, only
    // u, both; v and u wrapping past 1.0); signed slot deltas; high bits in the incoming self.
    // Not reached: nothing known.

    pair_void!(
        old_group_update,
        new_group_update,
        ssx3_ee::s11::f_0034b818__generated,
        a_cflag_manager_group_update
    );

    #[test]
    fn cflag_manager_group_update_boundary() {
        fakes::boundary(old_group_update, new_group_update, 120, &|c, seed| {
            let mut r = prepare2(c, seed, ENTRY_GROUP_UPDATE);
            let group = SELF;
            let mesh = OBJ;
            let mvt = VT;
            fill(c, &mut r, group, 0x100 / 4);
            fill(c, &mut r, mesh, 0x20 / 4);
            fill(c, &mut r, mvt, 0x40 / 4);
            put32(
                c,
                GAME_GP + GP_UPDATE_ON,
                if seed % 11 == 0 { 0 } else { 1 + seed % 3 },
            );
            put32(
                c,
                group + GROUP_ACTIVE,
                if seed % 13 == 1 { 0 } else { 1 + seed % 3 },
            );
            put32(c, group + GROUP_MESH, if seed % 17 == 2 { 0 } else { mesh });
            put32(c, mesh + MESH_VTABLE, mvt);
            put16(c, mvt + MESH_SET_VERTS_SLOT, delta_for(seed, &mut r) as u16);
            put32(c, mvt + MESH_SET_VERTS_SLOT + 4, fakes::FAKE);
            put32(c, NEIGH + WIND_STRENGTH, r.edge_f32());
            c.bus.write64(CFG_WIND, sx(NEIGH));
            let frame: i32 =
                [0, 1, 2, 3, -1, -2, 0x7fff_ffff, i32::MIN, 100, 101][(seed % 10) as usize];
            c.bus.write64(CFG_FRAME, frame as i64 as u64);
            let rem = frame.wrapping_rem(2);
            let parity = if (seed / 10) % 2 == 0 {
                rem
            } else {
                rem.wrapping_add(1)
            };
            put32(c, group + GROUP_PARITY, parity as u32);
            let blend = match seed % 5 {
                0 => 0.0f32.to_bits(),
                1 => 0.5f32.to_bits(),
                2 => 1.0f32.to_bits(),
                _ => r.edge_f32(),
            };
            put32(c, group + GROUP_BLEND, blend);
            for i in 0..4u32 {
                put32(c, group + GROUP_PHASE_STEP + 4 * i, r.f32(2.0));
                let acc = (r.next_u32() % 1200) as f32 / 1000.0;
                put32(c, group + GROUP_PHASE_ACC + 4 * i, acc.to_bits());
            }
            put32(c, GAME_GP - GP_SCROLL_EPS, 0.001f32.to_bits());
            let sv = pick_f32(seed / 3, &mut r);
            let su = pick_f32(seed / 7, &mut r);
            put32(c, group + GROUP_SCROLL_V, sv);
            put32(c, group + GROUP_SCROLL_U, su);
            put32(
                c,
                group + GROUP_V,
                ((r.next_u32() % 2000) as f32 / 1000.0).to_bits(),
            );
            put32(
                c,
                group + GROUP_U,
                ((r.next_u32() % 2000) as f32 / 1000.0).to_bits(),
            );
            c.g[A0][0] = high_bits(&mut r, seed) | group as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// The group update advances a live group (and reads the live manager's wind) whose
    /// blocks hold other bytes: the phase advances from the live values and the vertices
    /// are rebuilt, where the block alone would have returned at once.
    #[test]
    fn group_update_reads_the_live_group() {
        use crate::flagstate::{FlagGroup, FlagManager};
        let mut c = crate::difftest::fresh();
        let mut r = prepare2(&mut c, 0, ENTRY_GROUP_UPDATE);
        let _ = &mut r;
        let group = SELF;
        put32(&mut c, GAME_GP + GP_UPDATE_ON, 1);
        put32(&mut c, OBJ + MESH_VTABLE, VT);
        put16(&mut c, VT + MESH_SET_VERTS_SLOT, 0);
        put32(&mut c, VT + MESH_SET_VERTS_SLOT + 4, fakes::FAKE);
        c.bus.write64(CFG_WIND, sx(NEIGH));
        c.bus.write64(CFG_FRAME, 1);
        put32(&mut c, GAME_GP - GP_SCROLL_EPS, 0.001f32.to_bits());
        {
            let g = c.object::<FlagGroup>(group);
            g.count = 1;
            g.mesh = OBJ;
            g.wind_blend = 0;
            g.speeds = [0.5f32.to_bits(), 0, 0, 0];
            g.phases = [0, 0, 0, 0];
            g.parity = 1;
        }
        c.object::<FlagManager>(NEIGH).wind = 1.0f32.to_bits();
        // The blocks now hold other bytes: inactive, and a different phase.
        put32(&mut c, group + GROUP_ACTIVE, 0);
        put32(&mut c, group + GROUP_PHASE_ACC, 0.9f32.to_bits());
        put32(&mut c, NEIGH + WIND_STRENGTH, 0);
        c.g[A0][0] = group as u64;
        new_group_update(&mut c);
        assert!(c.bus.read32(JOURNAL) > 0, "the vertices were rebuilt");
        assert_eq!(
            c.read_object::<FlagGroup, _>(group, |g| g.phases[0]),
            0.5f32.to_bits()
        );
        c.flush_objects();
        assert_eq!(c.bus.read32(group + GROUP_PHASE_ACC), 0.5f32.to_bits());
    }

    // --- cFlagManager_GroupRender. -------------------------------------------------------------
    // Branches: render disabled (gp+0x1154 == 0); the mode byte zero (blend word 0x14) and
    // non-zero (0xff000 / 0x2c); model counts 0, 1, 2, 3 and -1; models loaded by the 0xff byte
    // or through the table (state 6 and slot state 3), not loaded by either table word; the cull
    // slot answering 1 (skipped), 0, 2 and 0x1_0000_0001 (drawn: the whole v0 is compared with
    // 1); the draw handler present (slot 7 with the model position, the draw argument and the
    // matrix) and absent (context slot 96); signed slot deltas; high bits in the group pointer.

    pair_void!(
        old_group_render,
        new_group_render,
        ssx3_ee::s11::f_0034b9b0__generated,
        a_cflag_manager_group_render
    );

    #[test]
    fn cflag_manager_group_render_boundary() {
        fakes::boundary(old_group_render, new_group_render, 120, &|c, seed| {
            let mut r = prepare2(c, seed, ENTRY_GROUP_RENDER);
            fill(c, &mut r, R_STATES, 0x80 / 4);
            fill(c, &mut r, 0x0050_1420, 5);
            fill(c, &mut r, 0x004f_f1a0, 16);
            put32(c, GAME_GP + GP_RENDER_ON, if seed % 9 == 0 { 0 } else { 1 });
            put32(c, GAME_GP + GP_RENDER_CTX, R_CTX);
            put32(c, R_CTX + CTX_STACK_TOP, R_STATES + RENDER_STATE_SIZE);
            put32(c, R_CTX + CTX_VTABLE, R_CVT);
            put16(c, R_CVT + CTX_SLOT_MATRIX, delta_for(seed, &mut r) as u16);
            put32(c, R_CVT + CTX_SLOT_MATRIX + 4, fakes::FAKE);
            put16(c, R_CVT + CTX_SLOT_CULL, delta_for(seed / 2, &mut r) as u16);
            put32(c, R_CVT + CTX_SLOT_CULL + 4, CULL_FN);
            put16(c, R_CVT + CTX_SLOT_DRAW, delta_for(seed / 3, &mut r) as u16);
            put32(c, R_CVT + CTX_SLOT_DRAW + 4, fakes::FAKE + 0x10);
            for k in 0..8u32 {
                let answer: u64 = [1, 0, 2, 0x1_0000_0001, 0][((seed + k) % 5) as usize];
                c.bus.write64(CFG_CULL + 8 * k, answer);
            }

            // The load table: `gp+0x16c8` -> holder -> base.
            put32(c, GAME_GP + GP_LOAD_TABLE, R_HOLDER);
            put32(c, R_HOLDER, R_BASE);
            hold_live::<World>(c, R_HOLDER);
            for b in 0..4u32 {
                let state = if (seed + b) % 3 == 0 { 5 } else { 6 };
                put32(c, R_BASE + 8 * b + 0x24, state);
            }
            for h in -1i32..=2 {
                let state = if ((seed / 3) as i32 + h).rem_euclid(2) == 0 {
                    3
                } else {
                    4
                };
                put32(c, R_BASE.wrapping_add((0x3f0 + 0x18 * h) as u32), state);
            }

            // The group and its models.
            fill(c, &mut r, R_GROUP, 0x200 / 4);
            let count = [0u32, 1, 2, 3, 0xffff_ffff][(seed % 5) as usize];
            put32(c, R_GROUP + GROUP_ACTIVE, count);
            c.bus.write8(
                R_GROUP + GROUP_FLAG_MODE,
                [0u8, 1, 0x80][(seed % 3) as usize],
            );
            let handler = if seed % 2 == 0 { R_HANDLER } else { 0 };
            put32(c, R_GROUP + GROUP_MESH, handler);
            put32(c, R_HANDLER + MESH_VTABLE, R_HVT);
            put16(
                c,
                R_HVT + HANDLER_DRAW_SLOT,
                delta_for(seed / 5, &mut r) as u16,
            );
            put32(c, R_HVT + HANDLER_DRAW_SLOT + 4, DRAW_FN);
            for i in 0..3u32 {
                let model = R_MODEL + 0x100 * i;
                fill(c, &mut r, model, 0x100 / 4);
                put32(c, R_GROUP + GROUP_ITEMS + 4 * i, model);
                let byte = [0xffu8, 1, 2, 3][((seed / 4 + i) % 4) as usize];
                c.bus.write8(model + MODEL_LOAD_BYTE, byte);
                let slot = [-1i16, 0, 1, 2][((seed / 7 + i) % 4) as usize];
                put16(c, model + MODEL_TABLE_SLOT, slot as u16);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | R_GROUP as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            // The slot-43 fake writes no view data, so the cull fake logs the stale words: the
            // old body's at its frame (`sp - 0x110 + 0x20`), the typed side's in the buffer it
            // lends (`sp - GROUP_RENDER_BYTES`, aligned, `+ 0x20`). Give both the same words.
            let sp = crate::difftest::SP;
            let old_view = sp - 0x110 + 0x20;
            let new_view = (sp.wrapping_sub(GROUP_RENDER_BYTES) & !0xf) + 0x20;
            for k in 0..0x10u32 {
                let w = c.bus.read32(old_view + 4 * k);
                c.bus.write32(new_view + 4 * k, w);
            }
        });
    }
}
