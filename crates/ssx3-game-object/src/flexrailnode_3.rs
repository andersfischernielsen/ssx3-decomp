//! `flexrailnode_3` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flexrailnode-3`): the spring rail's node physics step, the float rail's two
//! constructors and node placement, the spring rail's two constructors and the float rail's
//! stream constructor.
//!
//! The rail, node array, stream record and the shared zero quad at `0x004f_f120` stay in guest
//! RAM at their real layouts and are reached through the named offsets below. Calls into code
//! that is still register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes (same-unit calls included), so the call logs match the generated bodies'. Whole incoming
//! lanes the old bodies forward unchanged (`this`, `a1`, `a3`) are passed on.
//!
//! `SpringRail_v47` reproduces the old VU0 operation order lane by lane through [`VuF32`]:
//! negated spring constants (sign bit), `vmulx`/`vadd`, the length/normalise sequences including
//! the `vf0` ones and `sqrt`/`rsqrt`, the cross product's `opmula`/`opmsub`/`vsub.w`, and the
//! final `pos + norm(vel + vel x acc) * len(vel)` propagation.
//!
//! Accepted Rule 4 bridge: `FloatRail_ResetPosFromInstance` builds the old `0x70`-byte frame and
//! lends its `0x40`-byte matrix area to `Instance_GetNodeMatrix` (0x0034_fed8), whose installed
//! typed owner (`instancenode`) always writes all `0x40` bytes on every path; the body reads the
//! translation row at `frame+0x30..frame+0x3f` and stores it to `node+0x20`/`node+0x30`.
//!
//! `FlexRail_UnregisterSpaceNode` (0x00348c48) is native since n45: the spatial key of the
//! rail's box is the owned result of `ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value`
//! (the core of `SpatialKey_FromAABB`, which stays installed in its own unit), so the 16-byte key
//! record the legacy callee wrote into the frame is a Rust value. The key lent to the one
//! register-level `SpatialHash_Remove` call is a one-call cell that typed code fills
//! (`multiparticle::remove_from_cell`, shared with `RailMan_DisableRail`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the accepted reset matrix frame), the old VU0/FPU register and condition-bit leftovers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), and stale argument registers for callees that ignore them. Kernel
//! services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::multiparticle::{bump_cell_counter, remove_from_cell};
use crate::ps2f::VuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const FLEX_RAIL_CTOR: u32 = 0x0034_7d90;
const FLEX_RAIL_CTOR_2: u32 = 0x0034_7ea8;
const FLEX_RAIL_REGISTER_SPACE_NODE: u32 = 0x0034_8b90;
const FLOAT_RAIL_V50: u32 = 0x0034_9110;
const FLOAT_RAIL_RESET_POS: u32 = 0x0034_9220;
const FLOAT_RAIL_UPDATE_MATS: u32 = 0x0034_92a8;
const SPRING_RAIL_V50: u32 = 0x0034_9f18;
const SPRING_RAIL_INIT_POS: u32 = 0x0034_a028;
const SPRING_RAIL_V48: u32 = 0x0034_a0b0;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const WORLD_GET_SECONDS_PER_TICK: u32 = 0x002d_1c70;
const INSTANCE_GET_NODE_MATRIX: u32 = 0x0034_fed8;
const WORLD_CELL_GET: u32 = 0x002d_1be0;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Installed rail vtables (`0x490000 - 0xd0` / `0x490000 - 0x270`) and allocator tags.
const FLOAT_RAIL_VTABLE: u32 = 0x0048_ff30;
const SPRING_RAIL_VTABLE: u32 = 0x0048_fd90;
const FLOAT_ALLOC_TAG: u32 = 0x0048_e820;
const SPRING_ALLOC_TAG: u32 = 0x0048_e830;
const ALLOC_FLAGS: u32 = 0x2000_0000;
const ZERO_QUAD: u32 = 0x004f_f120;

/// `FlexRail` / `FloatRail` / `SpringRail` fields.
const RAIL_VTABLE: u32 = 0x0c;
const RAIL_COUNT: u32 = 0x20;
const RAIL_BLOCK_60: u32 = 0x60;
const RAIL_K1: u32 = 0x64;
const RAIL_ELEMS: u32 = 0x70;

/// Stream vtable slot 2 (`{ i16 delta; i16; u32 fn }` at `vt + 0x10`).
const STREAM_SLOT_DELTA: u32 = 0x10;
const STREAM_SLOT_FN: u32 = 0x14;

/// `SpringRail_v47` nodes: 0x60 bytes each, `pos`/`vel`/`posA`/`posB`/`force`.
const SPRING_NODE_STRIDE: u32 = 0x60;
const SPRING_NODE_POS: u32 = 0x00;
const SPRING_NODE_VEL: u32 = 0x10;
const SPRING_NODE_POS_A: u32 = 0x20;
const SPRING_NODE_POS_B: u32 = 0x30;
const SPRING_NODE_FORCE: u32 = 0x40;
const SPRING_NODE_LINK_ID: u32 = 0x50;
const SPRING_NODE_BONE: u32 = 0x54;

/// The rail's space-hash node (`+0x54`) and the box it was hashed with (`+0x30` minimum, `+0x40`
/// maximum corner).
const RAIL_SPACE_NODE: u32 = 0x54;
const RAIL_SPACE_BOX_MIN: u32 = 0x30;
const RAIL_SPACE_BOX_MAX: u32 = 0x40;

/// Float-rail nodes: 0x50 bytes each; the spring-rail constructor's nodes are 0x60 bytes with
/// the link at `+0x50` and the bone at `+0x54`.
const FLOAT_NODE_STRIDE: u32 = 0x50;
const FLOAT_NODE_FORCE: u32 = 0x00;
const FLOAT_NODE_VEL: u32 = 0x10;
const NODE_POS_A: u32 = 0x20;
const NODE_POS_B: u32 = 0x30;
const NODE_LINK_ID: u32 = 0x40;
const NODE_BONE: u32 = 0x44;

/// Loops' back-edge heads (the old bodies deliver a due event there).
const SPRING_UPDATE_LOOP_1: u32 = 0x0034_a900;
const SPRING_UPDATE_LOOP_2: u32 = 0x0034_a9a0;
const SPRING_UPDATE_LOOP_3: u32 = 0x0034_a9f0;
const SPRING_UPDATE_LOOP_4: u32 = 0x0034_aaa8;
const SPRING_UPDATE_LOOP_5: u32 = 0x0034_abd8;
const FLOAT_PACK_LOOP: u32 = 0x0034_8e40;
const FLOAT_INIT_LOOP: u32 = 0x0034_8ea8;
const FLOAT_NODE_LOOP: u32 = 0x0034_8ee8;
const FLOAT_CTOR_2_LOOP: u32 = 0x0034_9030;
const SPRING_PACK_LOOP: u32 = 0x0034_9bf0;
const SPRING_INIT_LOOP: u32 = 0x0034_9c58;
const SPRING_NODE_LOOP: u32 = 0x0034_9c98;
const SPRING_DIR_LOOP: u32 = 0x0034_9d38;
const SPRING_CTOR_2_LOOP: u32 = 0x0034_9e40;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline]
fn vmul(a: V4, b: V4) -> V4 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]]
}

#[inline]
fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

/// The old `vu0Len_A8C8`: `sqrt(x^2 + y^2 + z^2 + w^2)` as the VU0 sequence did it.
fn vlen(v: V4) -> VuF32 {
    let one = VuF32::ZERO + VuF32::ONE;
    let sq = vmul(v, v);
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, one, sq[2]);
    let res = VuF32::madd(acc, one, sq[3]);
    VuF32::sqrt(res)
}

/// The old `vu0Norm_A8C8`: `v * rsqrt(1, x^2 + y^2 + z^2 + w^2)`.
fn vnorm(v: V4) -> V4 {
    let one = VuF32::ZERO + VuF32::ONE;
    let sq = vmul(v, v);
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, one, sq[2]);
    let res = VuF32::madd(acc, one, sq[3]);
    let q = VuF32::rsqrt(one, res);
    vscale(v, q)
}

/// The old cross product (`opmula`/`opmsub` + `vsub.w` with `a = vel`, `b = acc`).
fn vcross(a: V4, b: V4) -> V4 {
    let acc_x = a[1] * b[2];
    let acc_y = a[2] * b[0];
    let acc_z = a[0] * b[1];
    [
        VuF32::msub(acc_x, b[1], a[2]),
        VuF32::msub(acc_y, b[2], a[0]),
        VuF32::msub(acc_z, b[0], a[1]),
        // A lane minus itself: +0 - +0 is +0.
        VuF32::ZERO,
    ]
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

// --- SpringRail_v47. ---------------------------------------------------------------------------

/// `void cSpringRailNode_updateNodes(self)` (0x34a8c8, `SpringRail_v47`): one spring step of the
/// rail's nodes. Reads `dt` from `World_GetSecondsPerTick` (`f0`), then for `NumNodes - 1`
/// segments builds the force accumulator into the old frame's `f[]` array, adds the node force,
/// updates `posA += posB * dt` and `posB += f * dt`, propagates `pos = pos + norm(vel + vel x acc) *
/// len(vel)` into the next node while accumulating `posA`, and finally clears every node's
/// force to the shared zero quad.
pub fn spring_rail_node_update_nodes(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    call_full(c, WORLD_GET_SECONDS_PER_TICK, [0; 8])?;
    let dt = VuF32(c.f[0]);

    // Loop 1: f[i] = posA * (-k0) + posB * (-k1), one per segment.
    let mut f: Vec<V4> = Vec::new();
    let mut limit = sx((c.lw(this.wrapping_add(RAIL_COUNT)) as u32).wrapping_sub(1)) as i64;
    if limit > 0 {
        let mut i: i64 = 0;
        loop {
            let nodes = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node = nodes.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let k0 = c.lw(this.wrapping_add(RAIL_BLOCK_60)) as u32;
            let pos_a = rdq(c, node.wrapping_add(SPRING_NODE_POS_A));
            let term0 = vscale(pos_a, VuF32(k0 ^ 0x8000_0000));
            let k1 = c.lw(this.wrapping_add(RAIL_K1)) as u32;
            let pos_b = rdq(c, node.wrapping_add(SPRING_NODE_POS_B));
            let term1 = vscale(pos_b, VuF32(k1 ^ 0x8000_0000));
            f.push(vadd(term0, term1));
            i += 1;
            limit = sx((c.lw(this.wrapping_add(RAIL_COUNT)) as u32).wrapping_sub(1)) as i64;
            if i >= limit {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, SPRING_UPDATE_LOOP_1);
            }
        }
    }

    // Loop 2: f[i] += node.force.
    limit = sx((c.lw(this.wrapping_add(RAIL_COUNT)) as u32).wrapping_sub(1)) as i64;
    if limit > 0 {
        let mut i: i64 = 0;
        loop {
            let nodes = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node = nodes.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let force = rdq(c, node.wrapping_add(SPRING_NODE_FORCE));
            f[i as usize] = vadd(f[i as usize], force);
            i += 1;
            limit = sx((c.lw(this.wrapping_add(RAIL_COUNT)) as u32).wrapping_sub(1)) as i64;
            if i >= limit {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, SPRING_UPDATE_LOOP_2);
            }
        }
    }

    // Loop 3: posA += posB * dt; posB += f[i] * dt.
    limit = sx((c.lw(this.wrapping_add(RAIL_COUNT)) as u32).wrapping_sub(1)) as i64;
    if limit > 0 {
        let mut i: i64 = 0;
        loop {
            let a = vscale(f[i as usize], dt);
            let nodes1 = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node1 = nodes1.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let pos_b = rdq(c, node1.wrapping_add(SPRING_NODE_POS_B));
            let pos_b_dt = vscale(pos_b, dt);
            let nodes2 = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node2 = nodes2.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let pos_a = rdq(c, node2.wrapping_add(SPRING_NODE_POS_A));
            wrq(
                c,
                node2.wrapping_add(SPRING_NODE_POS_A),
                vadd(pos_a, pos_b_dt),
            );
            let nodes3 = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node3 = nodes3.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let pos_b2 = rdq(c, node3.wrapping_add(SPRING_NODE_POS_B));
            wrq(c, node3.wrapping_add(SPRING_NODE_POS_B), vadd(pos_b2, a));
            let next = i + 1;
            let lim = sx((c.lw(this.wrapping_add(RAIL_COUNT)) as u32).wrapping_sub(1)) as i64;
            if next >= lim {
                break;
            }
            i = next;
            if event_due(c) {
                deliver_event_here(c, SPRING_UPDATE_LOOP_3);
            }
        }
    }

    // Loop 4: accumulate posA; place the next node from the current pos and the normalised
    // velocity-plus-cross term scaled by the velocity length.
    let mut acc = rdq(c, ZERO_QUAD);
    limit = sx((c.lw(this.wrapping_add(RAIL_COUNT)) as u32).wrapping_sub(1)) as i64;
    if limit > 0 {
        let mut i: i64 = 0;
        loop {
            let nodes1 = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node1 = nodes1.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let pos_a = rdq(c, node1.wrapping_add(SPRING_NODE_POS_A));
            acc = vadd(acc, pos_a);
            let vel = rdq(c, node1.wrapping_add(SPRING_NODE_VEL));
            let len = vlen(vel);
            let cross = vcross(vel, acc);
            let vel_cross = vadd(vel, cross);
            let norm = vnorm(vel_cross);
            let step = vscale(norm, len);
            let nodes2 = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node2 = nodes2.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let pos_cur = rdq(c, node2.wrapping_add(SPRING_NODE_POS));
            let next_pos = vadd(pos_cur, step);
            wrq(
                c,
                node2
                    .wrapping_add(SPRING_NODE_POS)
                    .wrapping_add(SPRING_NODE_STRIDE),
                next_pos,
            );
            let next = i + 1;
            let lim = sx((c.lw(this.wrapping_add(RAIL_COUNT)) as u32).wrapping_sub(1)) as i64;
            if next >= lim {
                break;
            }
            i = next;
            if event_due(c) {
                deliver_event_here(c, SPRING_UPDATE_LOOP_4);
            }
        }
    }

    // Loop 5: every node's force is the shared zero quad.
    let count = c.lw(this.wrapping_add(RAIL_COUNT)) as i64;
    if count > 0 {
        let mut i: i64 = 0;
        loop {
            let nodes = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node = nodes.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let zero = rdq(c, ZERO_QUAD);
            wrq(c, node.wrapping_add(SPRING_NODE_FORCE), zero);
            let next = i + 1;
            let lim_now = c.lw(this.wrapping_add(RAIL_COUNT)) as i64;
            if next >= lim_now {
                break;
            }
            i = next;
            if event_due(c) {
                deliver_event_here(c, SPRING_UPDATE_LOOP_5);
            }
        }
    }
    Ok(())
}

// --- FloatRail_ctor_2. -------------------------------------------------------------------------

/// `void* FloatRail_ctor_2(FloatRail* self, void* bucket, Stream* stream)` (0x348fa0): run the
/// stream base constructor, install the float vtable, read the `0xc`-byte header at
/// `self + 0x60` through the stream's slot 2, allocate `count * 0x50` bytes for the nodes, fill
/// the node link ids with -1, read the whole node block through the stream, then rebuild the
/// matrices, the bound box and the space hash. Returns the whole incoming `self`.
pub fn float_rail_ctor_2(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    stream_full: u64,
    a3_full: u64,
) -> R<u64> {
    call_full(
        c,
        FLEX_RAIL_CTOR_2,
        [this_full, a1_full, stream_full, a3_full, 0, 0, 0, 0],
    )?;
    let this = this_full as u32;
    let stream = stream_full as u32;
    c.sw(this.wrapping_add(RAIL_VTABLE), FLOAT_RAIL_VTABLE as u64);
    let vt = c.lw(stream) as u32;
    let delta = c.lh(vt.wrapping_add(STREAM_SLOT_DELTA));
    let read_fn = c.lw(vt.wrapping_add(STREAM_SLOT_FN)) as u32;
    call_full(
        c,
        read_fn,
        [
            sx(stream.wrapping_add(delta as u32)),
            sx(this.wrapping_add(RAIL_BLOCK_60)),
            0xc,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let count_full = c.lw(this.wrapping_add(RAIL_COUNT));
    let size = sx((count_full as u32).wrapping_mul(FLOAT_NODE_STRIDE));
    let block = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, sx(FLOAT_ALLOC_TAG), ALLOC_FLAGS as u64, 0, 0, 0, 0, 0],
    )?;
    if count_full != 0 {
        let mut a0 = sx((count_full as u32).wrapping_sub(1));
        let mut ptr = sx(block as u32);
        let stop = u64::MAX;
        loop {
            c.sw((ptr as u32).wrapping_add(NODE_LINK_ID), stop);
            a0 = sx((a0 as u32).wrapping_sub(1));
            let more = a0 != stop;
            ptr = sx((ptr as u32).wrapping_add(FLOAT_NODE_STRIDE));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FLOAT_CTOR_2_LOOP);
            }
        }
    }
    c.sw(this.wrapping_add(RAIL_ELEMS), block);
    let count2 = c.lw(this.wrapping_add(RAIL_COUNT));
    let size2 = sx((count2 as u32).wrapping_mul(FLOAT_NODE_STRIDE));
    let vt2 = c.lw(stream) as u32;
    let delta2 = c.lh(vt2.wrapping_add(STREAM_SLOT_DELTA));
    let fill_fn = c.lw(vt2.wrapping_add(STREAM_SLOT_FN)) as u32;
    let elems = c.lw(this.wrapping_add(RAIL_ELEMS));
    call_full(
        c,
        fill_fn,
        [
            sx(stream.wrapping_add(delta2 as u32)),
            elems,
            size2,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(c, FLOAT_RAIL_UPDATE_MATS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, FLOAT_RAIL_V50, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        FLEX_RAIL_REGISTER_SPACE_NODE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- FloatRail_ctor. ---------------------------------------------------------------------------

/// `void* FloatRail_ctor(FloatRail* self, void* bucket, Desc* desc)` (0x348d98): construct the
/// flex-rail base (type 0x14, forwarding the whole incoming `self`/`bucket`/`desc`), install the
/// float vtable, copy the three spring constants from `desc + 0x48`, pack the descriptor's used
/// instance ids and bones, allocate `count * 0x50` bytes for the nodes, initialise each node
/// (link id, bone, zero force/velocity, placement through `FloatRail_ResetPosFromInstance`,
/// `posB = posA`), then rebuild the matrices, the bound box and the space hash. Returns the whole
/// incoming `self`.
pub fn float_rail_ctor(c: &mut Cpu, this_full: u64, a1_full: u64, desc_full: u64) -> R<u64> {
    let this = this_full as u32;
    let desc = desc_full as u32;
    call_full(
        c,
        FLEX_RAIL_CTOR,
        [this_full, sx(0x14), a1_full, desc_full, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(RAIL_VTABLE), FLOAT_RAIL_VTABLE as u64);
    for k in 0..3u32 {
        let v = c.lw(desc.wrapping_add(0x48).wrapping_add(4 * k));
        c.sw(this.wrapping_add(RAIL_BLOCK_60).wrapping_add(4 * k), v);
    }
    // Pack the non-(-1) descriptor ids and their bones (slots 0..7 at desc+4 / desc+0x24).
    let mut refs: Vec<(u32, u32)> = Vec::new();
    let mut ids = desc.wrapping_add(4);
    let mut bones = desc.wrapping_add(0x24);
    let mut t0: i32 = 7;
    for _ in 0..8 {
        let id = c.lw(ids);
        t0 = t0.wrapping_sub(1);
        if id != u64::MAX {
            let bone = c.lw(bones) as u32;
            refs.push((id as u32, bone));
        }
        ids = ids.wrapping_add(4);
        let more = t0 >= 0;
        bones = bones.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, FLOAT_PACK_LOOP);
        }
    }
    let count_full = c.lw(this.wrapping_add(RAIL_COUNT));
    let size = sx((count_full as u32).wrapping_mul(FLOAT_NODE_STRIDE));
    let block = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, sx(FLOAT_ALLOC_TAG), ALLOC_FLAGS as u64, 0, 0, 0, 0, 0],
    )?;
    if count_full != 0 {
        let mut a0 = sx((count_full as u32).wrapping_sub(1));
        let mut ptr = sx(block as u32);
        let stop = u64::MAX;
        loop {
            c.sw((ptr as u32).wrapping_add(NODE_LINK_ID), stop);
            a0 = sx((a0 as u32).wrapping_sub(1));
            let more = a0 != stop;
            ptr = sx((ptr as u32).wrapping_add(FLOAT_NODE_STRIDE));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FLOAT_INIT_LOOP);
            }
        }
    }
    c.sw(this.wrapping_add(RAIL_ELEMS), block);
    let node_count = c.lw(this.wrapping_add(RAIL_COUNT)) as i64;
    if node_count > 0 {
        let mut i: i64 = 0;
        loop {
            let (id, bone) = refs[i as usize];
            let nodes = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node = nodes.wrapping_add((i as u32).wrapping_mul(FLOAT_NODE_STRIDE));
            c.sw(node.wrapping_add(NODE_LINK_ID), id as u64);
            let nodes_b = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node_b = nodes_b.wrapping_add((i as u32).wrapping_mul(FLOAT_NODE_STRIDE));
            c.sw(node_b.wrapping_add(NODE_BONE), bone as u64);
            let nodes_c = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node_c = nodes_c.wrapping_add((i as u32).wrapping_mul(FLOAT_NODE_STRIDE));
            let zero1 = rdq(c, ZERO_QUAD);
            wrq(c, node_c.wrapping_add(FLOAT_NODE_VEL), zero1);
            let nodes_d = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node_d = nodes_d.wrapping_add((i as u32).wrapping_mul(FLOAT_NODE_STRIDE));
            let zero2 = rdq(c, ZERO_QUAD);
            wrq(c, node_d.wrapping_add(FLOAT_NODE_FORCE), zero2);
            let nodes_e = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node_e = nodes_e.wrapping_add((i as u32).wrapping_mul(FLOAT_NODE_STRIDE));
            let node_full = sx(node_e);
            call_full(
                c,
                FLOAT_RAIL_RESET_POS,
                [this_full, node_full, 0, 0, 0, 0, 0, 0],
            )?;
            let nodes_f = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node_f = nodes_f.wrapping_add((i as u32).wrapping_mul(FLOAT_NODE_STRIDE));
            let pos_a = rdq(c, node_f.wrapping_add(NODE_POS_A));
            wrq(c, node_f.wrapping_add(NODE_POS_B), pos_a);
            let next = i + 1;
            let lim_now = c.lw(this.wrapping_add(RAIL_COUNT)) as i64;
            if next >= lim_now {
                break;
            }
            i = next;
            if event_due(c) {
                deliver_event_here(c, FLOAT_NODE_LOOP);
            }
        }
    }
    call_full(c, FLOAT_RAIL_UPDATE_MATS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, FLOAT_RAIL_V50, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        FLEX_RAIL_REGISTER_SPACE_NODE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- FlexRail_UnregisterSpaceNode. ---------------------------------------------------------------

/// `void cFlexRailNode::remSpaceHash()` (0x00348c48, `FlexRail_UnregisterSpaceNode`): take the
/// rail out of the world's spatial hash: bump the spatial cell's counter, take the key of the
/// rail's box (a Rust value), remove the space node from the octant root the key picks (freeing
/// that root's table when it is left empty), then free the node and clear `+0x54`.
pub fn flex_rail_unregister_space_node(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let cell = call_full(c, WORLD_CELL_GET, [0; 8])? as u32;
    let node = c.lw(this.wrapping_add(RAIL_SPACE_NODE)) as u32;
    bump_cell_counter(c, cell);
    let min = [0, 4, 8].map(|o| c.lw(this.wrapping_add(RAIL_SPACE_BOX_MIN + o)) as u32);
    let max = [0, 4, 8].map(|o| c.lw(this.wrapping_add(RAIL_SPACE_BOX_MAX + o)) as u32);
    let key = spatial_key_from_aabb_value(c, min, max)?;
    remove_from_cell(c, cell, node, key)?;
    let node = c.lw(this.wrapping_add(RAIL_SPACE_NODE));
    call_full(c, BUILTIN_DELETE, [node, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(RAIL_SPACE_NODE), 0);
    Ok(())
}

// --- FloatRail_ResetPosFromInstance. ----------------------------------------------------------

/// `void FloatRail_ResetPosFromInstance(FloatRail* self, Node* node)` (0x349220): look the
/// node's instance id (`node + 0x40`) up through the world's two-level table, fetch its bone
/// matrix (`node + 0x44`) into the old frame's matrix area through `Instance_GetNodeMatrix`
/// (accepted Rule 4 bridge: the installed typed owner writes all 0x40 bytes), and store the
/// translation row to both `node + 0x20` and `node + 0x30`.
pub fn float_rail_reset_pos_from_instance_2(c: &mut Cpu, _this_full: u64, node_full: u64) -> R<()> {
    let node = node_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let world_ptr = call_full(c, WORLD_GET_INSTANCE, [0; 8])?;
        let world = c.lw(world_ptr as u32);
        let inst_id = c.lw(node.wrapping_add(NODE_LINK_ID));
        let sets = c.lw((world as u32).wrapping_add(0x8));
        let idx0 = ((inst_id as u32) & 0xff).wrapping_shl(2);
        let set_ptr = c.lw((sets as u32).wrapping_add(idx0));
        let mut model: u64 = 0;
        if set_ptr != 0 {
            let refs = c.lw((set_ptr as u32).wrapping_add(0x1c));
            let idx1 = ((inst_id as u32) >> 8).wrapping_shl(2);
            let ref_val = c.lw((refs as u32).wrapping_add(idx1));
            let p = (ref_val as u32) >> 8;
            if p != 0 {
                model = sx(p.wrapping_shl(2));
            }
        }
        let bone = c.lw(node.wrapping_add(NODE_BONE));
        call_full(
            c,
            INSTANCE_GET_NODE_MATRIX,
            [model, bone, sx(frame), 0, 0, 0, 0, 0],
        )?;
        let row3 = rdq(c, frame.wrapping_add(0x30));
        wrq(c, node.wrapping_add(NODE_POS_A), row3);
        wrq(c, node.wrapping_add(NODE_POS_B), row3);
        Ok(())
    })
}

// --- SpringRail_ctor. --------------------------------------------------------------------------

/// `void* SpringRail_ctor(SpringRail* self, void* bucket, Desc* desc)` (0x349b48): construct
/// the flex-rail base (type 0x15, forwarding whole incoming `self`/`bucket`/`desc`), install the
/// spring vtable, copy the three spring constants from `desc + 0x48`, pack the descriptor's used
/// instance ids and bones, allocate `count * 0x60` bytes for the nodes, initialise each node
/// (link id, bone, the four constant quads, placement through `SpringRail_InitPosFromInstance`),
/// build each segment's `dir = next.pos - pos`, then rebuild the matrices, the bound box and the
/// space hash. Returns the whole incoming `self`.
pub fn spring_rail_ctor_3(c: &mut Cpu, this_full: u64, a1_full: u64, desc_full: u64) -> R<u64> {
    let this = this_full as u32;
    let desc = desc_full as u32;
    call_full(
        c,
        FLEX_RAIL_CTOR,
        [this_full, sx(0x15), a1_full, desc_full, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(RAIL_VTABLE), SPRING_RAIL_VTABLE as u64);
    for k in 0..3u32 {
        let v = c.lw(desc.wrapping_add(0x48).wrapping_add(4 * k));
        c.sw(this.wrapping_add(RAIL_BLOCK_60).wrapping_add(4 * k), v);
    }
    let mut refs: Vec<(u32, u32)> = Vec::new();
    let mut ids = desc.wrapping_add(4);
    let mut bones = desc.wrapping_add(0x24);
    let mut t0: i32 = 7;
    for _ in 0..8 {
        let id = c.lw(ids);
        t0 = t0.wrapping_sub(1);
        if id != u64::MAX {
            let bone = c.lw(bones) as u32;
            refs.push((id as u32, bone));
        }
        ids = ids.wrapping_add(4);
        let more = t0 >= 0;
        bones = bones.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, SPRING_PACK_LOOP);
        }
    }
    let count_full = c.lw(this.wrapping_add(RAIL_COUNT));
    let size = sx((count_full as u32).wrapping_mul(SPRING_NODE_STRIDE));
    let block = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            size,
            sx(SPRING_ALLOC_TAG),
            ALLOC_FLAGS as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    if count_full != 0 {
        let mut a0 = sx((count_full as u32).wrapping_sub(1));
        let mut ptr = sx(block as u32);
        let stop = u64::MAX;
        loop {
            c.sw((ptr as u32).wrapping_add(SPRING_NODE_LINK_ID), stop);
            a0 = sx((a0 as u32).wrapping_sub(1));
            let more = a0 != stop;
            ptr = sx((ptr as u32).wrapping_add(SPRING_NODE_STRIDE));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, SPRING_INIT_LOOP);
            }
        }
    }
    c.sw(this.wrapping_add(RAIL_ELEMS), block);
    let node_count = c.lw(this.wrapping_add(RAIL_COUNT)) as i64;
    if node_count > 0 {
        let mut i: i64 = 0;
        loop {
            let (id, bone) = refs[i as usize];
            let nodes1 = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node1 = nodes1.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            c.sw(node1.wrapping_add(SPRING_NODE_LINK_ID), id as u64);
            let nodes2 = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node2 = nodes2.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            c.sw(node2.wrapping_add(SPRING_NODE_BONE), bone as u64);
            let nodes3 = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node3 = nodes3.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let zero1 = rdq(c, ZERO_QUAD);
            wrq(c, node3.wrapping_add(SPRING_NODE_POS_B), zero1);
            let nodes4 = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node4 = nodes4.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let zero2 = rdq(c, ZERO_QUAD);
            wrq(c, node4.wrapping_add(SPRING_NODE_FORCE), zero2);
            let nodes5 = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node5 = nodes5.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let zero3 = rdq(c, ZERO_QUAD);
            wrq(c, node5.wrapping_add(SPRING_NODE_POS_A), zero3);
            let nodes6 = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node6 = nodes6.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let zero4 = rdq(c, ZERO_QUAD);
            wrq(c, node6.wrapping_add(SPRING_NODE_VEL), zero4);
            let nodes7 = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node7 = nodes7.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let node_full = sx(node7);
            call_full(
                c,
                SPRING_RAIL_INIT_POS,
                [this_full, node_full, 0, 0, 0, 0, 0, 0],
            )?;
            let next = i + 1;
            let lim_now = c.lw(this.wrapping_add(RAIL_COUNT)) as i64;
            if next >= lim_now {
                break;
            }
            i = next;
            if event_due(c) {
                deliver_event_here(c, SPRING_NODE_LOOP);
            }
        }
    }
    // Segment directions: dir[k] = next.pos - pos[k].
    let mut limit = sx((c.lw(this.wrapping_add(RAIL_COUNT)) as u32).wrapping_sub(1)) as i64;
    if limit > 0 {
        let mut i: i64 = 0;
        loop {
            let nodes = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
            let node = nodes.wrapping_add((i as u32).wrapping_mul(SPRING_NODE_STRIDE));
            let next_pos = rdq(c, node.wrapping_add(SPRING_NODE_STRIDE));
            let pos = rdq(c, node);
            wrq(c, node.wrapping_add(SPRING_NODE_VEL), vsub(next_pos, pos));
            let next = i + 1;
            limit = sx((c.lw(this.wrapping_add(RAIL_COUNT)) as u32).wrapping_sub(1)) as i64;
            if next >= limit {
                break;
            }
            i = next;
            if event_due(c) {
                deliver_event_here(c, SPRING_DIR_LOOP);
            }
        }
    }
    call_full(c, SPRING_RAIL_V48, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, SPRING_RAIL_V50, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        FLEX_RAIL_REGISTER_SPACE_NODE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- SpringRail_ctor_2. ------------------------------------------------------------------------

/// `void* SpringRail_ctor_2(SpringRail* self, void* bucket, Stream* stream)` (0x349db0): run
/// the stream base constructor (forwarding all four incoming lanes), install the spring vtable,
/// read the `0xc`-byte header at `self + 0x60` through the stream's slot 2, allocate
/// `count * 0x60` bytes for the nodes, fill the node link ids with -1, read the whole node block
/// through the stream, rebuild the matrices and register the space hash. Returns the whole
/// incoming `self`.
pub fn spring_rail_ctor_2_2(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    stream_full: u64,
    a3_full: u64,
) -> R<u64> {
    call_full(
        c,
        FLEX_RAIL_CTOR_2,
        [this_full, a1_full, stream_full, a3_full, 0, 0, 0, 0],
    )?;
    let this = this_full as u32;
    let stream = stream_full as u32;
    let elems_field = sx(this.wrapping_add(RAIL_ELEMS));
    c.sw(this.wrapping_add(RAIL_VTABLE), SPRING_RAIL_VTABLE as u64);
    let vt = c.lw(stream) as u32;
    let delta = c.lh(vt.wrapping_add(STREAM_SLOT_DELTA));
    let read_fn = c.lw(vt.wrapping_add(STREAM_SLOT_FN)) as u32;
    call_full(
        c,
        read_fn,
        [
            sx(stream.wrapping_add(delta as u32)),
            sx(this.wrapping_add(RAIL_BLOCK_60)),
            0xc,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let count_full = c.lw(this.wrapping_add(RAIL_COUNT));
    let size = sx((count_full as u32).wrapping_mul(SPRING_NODE_STRIDE));
    let block = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            size,
            sx(SPRING_ALLOC_TAG),
            ALLOC_FLAGS as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    if count_full != 0 {
        let mut a0 = sx((count_full as u32).wrapping_sub(1));
        let mut ptr = sx(block as u32);
        let stop = u64::MAX;
        loop {
            c.sw((ptr as u32).wrapping_add(SPRING_NODE_LINK_ID), stop);
            a0 = sx((a0 as u32).wrapping_sub(1));
            let more = a0 != stop;
            ptr = sx((ptr as u32).wrapping_add(SPRING_NODE_STRIDE));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, SPRING_CTOR_2_LOOP);
            }
        }
    }
    c.sw(elems_field as u32, block);
    let count2 = c.lw(this.wrapping_add(RAIL_COUNT));
    let size2 = sx((count2 as u32).wrapping_mul(SPRING_NODE_STRIDE));
    let vt2 = c.lw(stream) as u32;
    let delta2 = c.lh(vt2.wrapping_add(STREAM_SLOT_DELTA));
    let fill_fn = c.lw(vt2.wrapping_add(STREAM_SLOT_FN)) as u32;
    let elems = c.lw(this.wrapping_add(RAIL_ELEMS));
    call_full(
        c,
        fill_fn,
        [
            sx(stream.wrapping_add(delta2 as u32)),
            elems,
            size2,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(c, SPRING_RAIL_V48, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        FLEX_RAIL_REGISTER_SPACE_NODE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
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

fn a_flex_rail_unregister_space_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_unregister_space_node(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_spring_rail_node_update_nodes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spring_rail_node_update_nodes(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_float_rail_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = float_rail_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_float_rail_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = float_rail_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_float_rail_reset_pos_from_instance_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = float_rail_reset_pos_from_instance_2(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_spring_rail_ctor_3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spring_rail_ctor_3(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_spring_rail_ctor_2_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spring_rail_ctor_2_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_a8c8,
        a_spring_rail_node_update_nodes,
        "SpringRail_v47",
    ),
    (
        0x0034_8c48,
        a_flex_rail_unregister_space_node,
        "FlexRail_UnregisterSpaceNode",
    ),
    (0x0034_8fa0, a_float_rail_ctor_2, "FloatRail_ctor_2"),
    (0x0034_8d98, a_float_rail_ctor, "FloatRail_ctor"),
    (
        0x0034_9220,
        a_float_rail_reset_pos_from_instance_2,
        "FloatRail_ResetPosFromInstance",
    ),
    (0x0034_9b48, a_spring_rail_ctor_3, "SpringRail_ctor"),
    (0x0034_9db0, a_spring_rail_ctor_2_2, "SpringRail_ctor_2"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word, magic and fixture range (DATA + 0xa0000 .. DATA + 0xad000).
    const GATE: u32 = DATA + 0x2c30;
    const MAGIC: u32 = 0x5e22_0014;
    const F: u32 = DATA + 0xa_0000;
    const RESULT: u32 = F;
    const ALLOC: u32 = F + 0x8000;
    const WCELL: u32 = F + 0xa200;
    const U_THIS: u32 = F + 0xd000;
    const U_NODE: u32 = F + 0xd200;
    const U_CELL: u32 = F + 0xd800;
    const U_OCTS: u32 = F + 0xe000;
    const GP_KEY_SCALE: u32 = 0x2df8;
    const GP_KEY_MARGIN: u32 = 0x2df4;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_void_body(c: &mut Cpu) {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_new_body(c: &mut Cpu) {
        c.g[V0][0] = sx(ALLOC);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_body(c: &mut Cpu) {
        c.g[V0][0] = sx(WCELL);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_cell_body(c: &mut Cpu) {
        c.g[V0][0] = sx(U_CELL);
        c.pc = c.g[RA][0] as u32;
    }

    /// The real `SpatialKey_FromAABB`, folded: the typed side takes the key from its
    /// owned-result core (proven against the generated body in the intersect crate).
    fn fake_findkey_body(c: &mut Cpu) {
        fakes::fold(c, ssx3_ee::s10::f_00328f28__generated);
    }

    fn fake_node_matrix_body(c: &mut Cpu) {
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let out = c.g[A2][0] as u32;
        for i in 0..16u32 {
            let w = fakes::mix(a0 ^ (a1.rotate_left(17)) ^ i as u64) as u32;
            c.bus.write32(out.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, $body:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body(c);
            }
        };
    }

    gated_fake!(
        fake_flex_ctor,
        s11,
        OVERRIDE_00347D90,
        f_00347d90__generated,
        fake_void_body
    );
    gated_fake!(
        fake_flex_ctor_2,
        s11,
        OVERRIDE_00347EA8,
        f_00347ea8__generated,
        fake_void_body
    );
    gated_fake!(
        fake_float_mats,
        s11,
        OVERRIDE_003492A8,
        f_003492a8__generated,
        fake_void_body
    );
    gated_fake!(
        fake_float_bounds,
        s11,
        OVERRIDE_00349110,
        f_00349110__generated,
        fake_void_body
    );
    gated_fake!(
        fake_space_register,
        s11,
        OVERRIDE_00348B90,
        f_00348b90__generated,
        fake_void_body
    );
    gated_fake!(
        fake_reset_pos,
        s11,
        OVERRIDE_00349220,
        f_00349220__generated,
        fake_void_body
    );
    gated_fake!(
        fake_spring_init,
        s11,
        OVERRIDE_0034A028,
        f_0034a028__generated,
        fake_void_body
    );
    gated_fake!(
        fake_spring_v48,
        s11,
        OVERRIDE_0034A0B0,
        f_0034a0b0__generated,
        fake_void_body
    );
    gated_fake!(
        fake_spring_v50,
        s11,
        OVERRIDE_00349F18,
        f_00349f18__generated,
        fake_void_body
    );
    gated_fake!(
        fake_new,
        s10,
        OVERRIDE_00317E30,
        f_00317e30__generated,
        fake_new_body
    );
    gated_fake!(
        fake_world,
        s09,
        OVERRIDE_002D1BD8,
        f_002d1bd8__generated,
        fake_world_body
    );
    gated_fake!(
        fake_cell,
        s09,
        OVERRIDE_002D1BE0,
        f_002d1be0__generated,
        fake_cell_body
    );
    gated_fake!(
        fake_findkey,
        s10,
        OVERRIDE_00328F28,
        f_00328f28__generated,
        fake_findkey_body
    );
    gated_fake!(
        fake_hash_remove,
        s10,
        OVERRIDE_003284B8,
        f_003284b8__generated,
        fake_void_body
    );
    gated_fake!(
        fake_delete,
        s10,
        OVERRIDE_00317E50,
        f_00317e50__generated,
        fake_void_body
    );
    gated_fake!(
        fake_node_matrix,
        s11,
        OVERRIDE_0034FED8,
        f_0034fed8__generated,
        fake_node_matrix_body
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00347D90),
                fake_flex_ctor,
                prev_cell(fake_flex_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00347EA8),
                fake_flex_ctor_2,
                prev_cell(fake_flex_ctor_2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003492A8),
                fake_float_mats,
                prev_cell(fake_float_mats),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00349110),
                fake_float_bounds,
                prev_cell(fake_float_bounds),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00348B90),
                fake_space_register,
                prev_cell(fake_space_register),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00349220),
                fake_reset_pos,
                prev_cell(fake_reset_pos),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034A028),
                fake_spring_init,
                prev_cell(fake_spring_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034A0B0),
                fake_spring_v48,
                prev_cell(fake_spring_v48),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00349F18),
                fake_spring_v50,
                prev_cell(fake_spring_v50),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_new,
                prev_cell(fake_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BD8),
                fake_world,
                prev_cell(fake_world),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BE0),
                fake_cell,
                prev_cell(fake_cell),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00328F28),
                fake_findkey,
                prev_cell(fake_findkey),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003284B8),
                fake_hash_remove,
                prev_cell(fake_hash_remove),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FED8),
                fake_node_matrix,
                prev_cell(fake_node_matrix),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_u64 {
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

    // --- SpringRail_v47. ----------------------------------------------------------------------
    // Branches: count 0/1 (all five loops skipped), 2..5 (loops run 1..4 segments); sign-bit
    // negation of k0/k1; full VU0 length/normalise/cross chain with random edge floats; each
    // node's force cleared to the zero quad. Event back-edges are not reached at 60 Hz.

    pair_void!(
        old_spring_rail_node_update_nodes,
        new_spring_rail_node_update_nodes,
        ssx3_ee::s11::f_0034a8c8__generated,
        a_spring_rail_node_update_nodes
    );

    #[test]
    fn spring_rail_node_update_nodes_boundary() {
        const ENTRY: u32 = 0x0034_a8c8;
        fakes::boundary(
            old_spring_rail_node_update_nodes,
            new_spring_rail_node_update_nodes,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let nodes = F + 0x2000;
                let world = F + 0x3000;
                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, nodes, 8 * 0x60 / 4);
                fill(c, &mut r, ZERO_QUAD, 4);
                let count = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    _ => 5,
                };
                c.bus.write32(this + RAIL_COUNT, count);
                c.bus.write32(this + RAIL_BLOCK_60, r.edge_f32());
                c.bus.write32(this + RAIL_K1, r.edge_f32());
                c.bus.write32(this + RAIL_ELEMS, nodes);
                c.bus.write32(GAME_GP - 0x848, world);
                c.bus.write32(world + 0x14, r.edge_f32());
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- FloatRail_ctor_2. --------------------------------------------------------------------
    // Branches: node count 0 (allocation block not initialised) and 1..4 (link-id loop runs);
    // signed stream slot delta (0, +4, -4, random aligned); both stream virtual reads reload the
    // stream v-table; the whole incoming a0..a3 forwarded to the base constructor; returns the
    // whole incoming self.

    pair_u64!(
        old_float_rail_ctor_2,
        new_float_rail_ctor_2,
        ssx3_ee::s11::f_00348fa0__generated,
        a_float_rail_ctor_2
    );

    #[test]
    fn float_rail_ctor_2_boundary() {
        const ENTRY: u32 = 0x0034_8fa0;
        fakes::boundary(
            old_float_rail_ctor_2,
            new_float_rail_ctor_2,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x6000;
                let stream = F + 0x7000;
                let record = F + 0x7100;
                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, stream, 0x10 / 4);
                fill(c, &mut r, record, 0x20 / 4);
                fill(c, &mut r, ALLOC, 0x400 / 4);
                c.bus.write32(this + RAIL_COUNT, seed % 5);
                c.bus.write32(stream, record);
                let delta: i32 = match seed % 4 {
                    0 => 0,
                    1 => 4,
                    2 => -4,
                    _ => ((r.next_u32() as i16) & !3_i16) as i32,
                };
                c.bus.write16(record + STREAM_SLOT_DELTA, delta as u16);
                c.bus.write32(record + STREAM_SLOT_FN, fakes::FAKE + 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = high_bits(&mut r, seed / 2) | stream as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- FloatRail_ctor. ----------------------------------------------------------------------
    // Branches: used instance count 0..8 (descriptor packing skip/take, allocation link-id loop
    // 0 vs nonzero, node loop 0 vs nonzero, reset-position call per node, posB = posA copy);
    // whole incoming self/bucket/desc forwarded to the base; signed edge spring constants.

    pair_u64!(
        old_float_rail_ctor,
        new_float_rail_ctor,
        ssx3_ee::s11::f_00348d98__generated,
        a_float_rail_ctor
    );

    #[test]
    fn float_rail_ctor_boundary() {
        const ENTRY: u32 = 0x0034_8d98;
        fakes::boundary(old_float_rail_ctor, new_float_rail_ctor, 200, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x9000;
            let desc = F + 0x9400;
            fill(c, &mut r, this, 0x80 / 4);
            fill(c, &mut r, desc, 0x58 / 4);
            fill(c, &mut r, ALLOC, 0x400 / 4);
            fill(c, &mut r, ZERO_QUAD, 4);
            let used = seed % 9;
            let mut left = used;
            for i in 0..8u32 {
                let take = left > 0 && r.next_u32() % (8 - i) < left;
                let id = if take {
                    left -= 1;
                    (r.next_u32() & 0xffff) | 1
                } else {
                    0xffff_ffff
                };
                c.bus.write32(desc + 4 + 4 * i, id);
                c.bus.write32(desc + 0x24 + 4 * i, r.next_u32());
            }
            for k in 0..3u32 {
                c.bus.write32(desc + 0x48 + 4 * k, r.edge_f32());
            }
            c.bus.write32(this + RAIL_COUNT, used);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = high_bits(&mut r, seed / 3) | desc as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- FloatRail_ResetPosFromInstance. ------------------------------------------------------
    // Branches: world set slot null (model 0), set present but second-level entry's high bits
    // zero (model 0), and a valid model pointer (low two bits of the marker discarded by the
    // `p << 2` lookup); the matrix call receives the sign-extended bone and frame pointer; the
    // translation row is written to node+0x20 and node+0x30.

    pair_void!(
        old_float_rail_reset_pos_from_instance,
        new_float_rail_reset_pos_from_instance,
        ssx3_ee::s11::f_00349220__generated,
        a_float_rail_reset_pos_from_instance_2
    );

    #[test]
    fn float_rail_reset_pos_from_instance_boundary() {
        const ENTRY: u32 = 0x0034_9220;
        fakes::boundary(
            old_float_rail_reset_pos_from_instance,
            new_float_rail_reset_pos_from_instance,
            200,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0xa000;
                let node = F + 0xa100;
                let world_obj = F + 0xa300;
                let sets = F + 0xa400;
                let set_obj = F + 0xa500;
                let refs = F + 0xa600;
                let model_marker = F + 0xa707;
                fill(c, &mut r, this, 0x40 / 4);
                fill(c, &mut r, node, 0x60 / 4);
                fill(c, &mut r, world_obj, 0x20 / 4);
                fill(c, &mut r, sets, 4);
                fill(c, &mut r, set_obj, 0x40 / 4);
                fill(c, &mut r, refs, 4);
                fill(c, &mut r, WCELL, 4);
                let lo = (seed % 4) as u32;
                let hi = ((seed / 4) % 4) as u32;
                c.bus.write32(node + NODE_LINK_ID, (hi << 8) | lo);
                c.bus.write32(node + NODE_BONE, r.next_u32());
                c.bus.write32(WCELL, world_obj);
                c.bus.write32(world_obj + 8, sets);
                let mode = seed % 5;
                for i in 0..4u32 {
                    c.bus.write32(sets + 4 * i, 0);
                }
                if mode != 0 {
                    c.bus.write32(sets + 4 * lo, set_obj);
                }
                c.bus.write32(set_obj + 0x1c, refs);
                for h in 0..4u32 {
                    let word = match mode {
                        0 => 0,
                        1 => r.next_u32() & 0xff,
                        2 => 0,
                        _ => ((model_marker >> 2) << 8) | (r.next_u32() & 0xff),
                    };
                    // Modes 1 and 2 both have the second level's high bits zero (a nonzero low
                    // byte and zero respectively); modes 3 and 4 give a valid model pointer with
                    // a low byte below the shifted model field.
                    c.bus.write32(refs + 4 * h, word);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | node as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- SpringRail_ctor. ---------------------------------------------------------------------
    // Branches: used instance count 0..8; descriptor packing skip/take; allocation link-id loop
    // 0 vs nonzero; node initialisation loop with all four constant quads and the init-position
    // call; the direction loop skipped for count <= 1 and run count-1 times for count >= 2;
    // matrices, bound box and space-registration calls; returns the whole incoming self.

    pair_u64!(
        old_spring_rail_ctor,
        new_spring_rail_ctor,
        ssx3_ee::s11::f_00349b48__generated,
        a_spring_rail_ctor_3
    );

    #[test]
    fn spring_rail_ctor_boundary() {
        const ENTRY: u32 = 0x0034_9b48;
        fakes::boundary(
            old_spring_rail_ctor,
            new_spring_rail_ctor,
            200,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0xb000;
                let desc = F + 0xb400;
                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, desc, 0x58 / 4);
                fill(c, &mut r, ALLOC, 0x400 / 4);
                fill(c, &mut r, ZERO_QUAD, 4);
                let used = seed % 9;
                let mut left = used;
                for i in 0..8u32 {
                    let take = left > 0 && r.next_u32() % (8 - i) < left;
                    let id = if take {
                        left -= 1;
                        (r.next_u32() & 0xffff) | 1
                    } else {
                        0xffff_ffff
                    };
                    c.bus.write32(desc + 4 + 4 * i, id);
                    c.bus.write32(desc + 0x24 + 4 * i, r.next_u32());
                }
                for k in 0..3u32 {
                    c.bus.write32(desc + 0x48 + 4 * k, r.edge_f32());
                }
                c.bus.write32(this + RAIL_COUNT, used);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = high_bits(&mut r, seed / 3) | desc as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- SpringRail_ctor_2. -------------------------------------------------------------------
    // Branches: node count 0 (no link-id fill) and 1..6; signed stream slot delta; both stream
    // virtual reads reload the v-table; all four incoming lanes forwarded to the base
    // constructor; matrices and space registration called; returns the whole incoming self.

    pair_u64!(
        old_spring_rail_ctor_2,
        new_spring_rail_ctor_2,
        ssx3_ee::s11::f_00349db0__generated,
        a_spring_rail_ctor_2_2
    );

    #[test]
    fn spring_rail_ctor_2_boundary() {
        const ENTRY: u32 = 0x0034_9db0;
        fakes::boundary(
            old_spring_rail_ctor_2,
            new_spring_rail_ctor_2,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0xc000;
                let stream = F + 0xc400;
                let record = F + 0xc500;
                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, stream, 0x10 / 4);
                fill(c, &mut r, record, 0x20 / 4);
                fill(c, &mut r, ALLOC, 0x400 / 4);
                c.bus.write32(this + RAIL_COUNT, seed % 7);
                c.bus.write32(stream, record);
                let delta: i32 = match seed % 4 {
                    0 => 0,
                    1 => 4,
                    2 => -4,
                    _ => ((r.next_u32() as i16) & !3_i16) as i32,
                };
                c.bus.write16(record + STREAM_SLOT_DELTA, delta as u16);
                c.bus.write32(record + STREAM_SLOT_FN, fakes::FAKE + 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = high_bits(&mut r, seed / 2) | stream as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- FlexRail_UnregisterSpaceNode. ----------------------------------------------------------
    // A rail whose box (`+0x30` minimum, `+0x40` maximum) is hashed into the spatial cell
    // (`func_002D1BE0`'s fake) and whose space node is at `+0x54`; eight roots whose tables are
    // empty (freed after the removal) or hold one live word. The old body's
    // `SpatialKey_FromAABB` runs real code, folded; `SpatialHash_Remove` and the deletes are
    // recording fakes.
    // Branches: all eight octants (the centre's signs follow the seed), boxes that straddle a
    // cell border (the key grows), empty and non-empty root tables, whole-register junk in the
    // high lanes of `a0`. Not reached: a key no cell holds (the old body would not end either).

    #[test]
    fn flex_rail_unregister_space_node_boundary() {
        pair_void!(
            old_unregister,
            new_unregister,
            ssx3_ee::s11::f_00348c48__generated,
            a_flex_rail_unregister_space_node
        );
        fakes::boundary(old_unregister, new_unregister, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_8c48);
            let factor = [0.714_285_7f32, 1.0, 0.5, 2.0][(seed % 4) as usize];
            let margin = [0.2f32, 0.05, 0.5][((seed / 4) % 3) as usize];
            let span = [10.0f32, 3000.0, 40000.0][((seed / 12) % 3) as usize];
            c.bus.write32(GAME_GP - GP_KEY_SCALE, factor.to_bits());
            c.bus.write32(GAME_GP - GP_KEY_MARGIN, margin.to_bits());
            fill(c, &mut r, U_THIS, 0x80 / 4);
            c.bus.write32(U_THIS + 0x54, U_NODE);
            fill(c, &mut r, U_NODE, 0x40 / 4);
            for ax in 0..3u32 {
                let sign = if (seed >> ax) & 1 == 0 { 1.0f32 } else { -1.0 };
                let centre = sign * (span * 0.25 + f32::from_bits(r.f32(span * 0.25)).abs());
                let half = 0.5 + f32::from_bits(r.f32(span * 0.1)).abs();
                c.bus
                    .write32(U_THIS + 0x30 + 4 * ax, (centre - half).to_bits());
                c.bus
                    .write32(U_THIS + 0x40 + 4 * ax, (centre + half).to_bits());
            }
            c.bus.write32(U_CELL + 0xa0, r.next_u32());
            for root in 0..8u32 {
                let at = U_CELL
                    + if root & 1 != 0 { 0x50 } else { 0 }
                    + if root & 2 != 0 { 0x28 } else { 0 }
                    + if root & 4 != 0 { 0x14 } else { 0 };
                let table = U_OCTS + 0x100 * root;
                c.bus.write32(at + 0x10, table);
                for w in 0..12u32 {
                    c.bus.write32(table + 4 * w, 0);
                }
                if (seed + root) % 3 == 0 {
                    c.bus.write32(table + 4 * ((seed + root) % 11), 0x1234_5678);
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | U_THIS as u64;
        });
    }
}
