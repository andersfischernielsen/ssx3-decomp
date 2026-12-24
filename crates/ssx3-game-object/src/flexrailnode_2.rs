//! `flexrailnode_2` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flexrailnode-2`): the flag destructor/save writer, the flag-set group's
//! add-flag member, the float rail's matrix rebuild and node physics step.
//!
//! The flag objects, flag-set groups, float-rail nodes, matrices, node arrays and the shared
//! zero vector at `0x004f_f120` stay in guest RAM at their real layouts and are reached through
//! the named offsets below. Calls into code that is still register-level stay `call_full` calls
//! by address with whole 64-bit argument lanes (same-unit calls included), so the call logs
//! match the generated bodies'.
//!
//! `FlexRail_RegisterSpaceNode` (0x00348b90) is typed here too: the 16-byte key record the old
//! body had `nash_Nash_findkey` (`SpatialKey_FromAABB`, 0x00328f28) write at `sp+0` is now the
//! owned result of `ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value` (the node's
//! box read as Rust values); the octant cell is picked from its sign bits, and the key is lent to
//! `nash_Octant_addnode` (`SpatialHash_Insert`, 0x00328c20) in a one-call `with_frame` buffer
//! (accepted bridge). The old body's `findkey` call is no longer made: a key no cell holds halts
//! with a message instead of spinning.
//!
//! Floats: `cFloatRailNode_updateMats` performs the old three VU0 MAC passes (`mula`, `madda`,
//! `madda`, `madd`) through [`VuF32`] in the original lane order and transposes the completed
//! 4x4 matrix; the basis rows are read from guest RAM at `0x004f_fac0` each pass. The
//! `cFloatRailNode_updateNodes` spring step reproduces the old VU0 `sub`/`mul`/`add` chain lane by
//! lane through [`VuF32`] (including the sign-bit negation of `LSpring`/`LDamp` and the shared
//! zero quad at `0x004f_f120` cleared into `Force`). `dt` is the `f0` bits returned by
//! `World_GetSecondsPerTick` and held in the old body's `f20` across the per-node refresh calls.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old
//! VU0/VF/ACC leftovers and scratch stack spills of `updateMats`/`updateNodes`, event back-edge
//! delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an
//! event due), stale argument registers for callees that ignore them, and incidental `v0`
//! leftovers on void paths. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::VuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_GET_FLAG_MANAGER: u32 = 0x002d_1cb0;
const FLAG_MANAGER_REMOVE_FLAG: u32 = 0x0034_c600;
const WORLD_OBJ_DTOR: u32 = 0x0034_fbf0;
const WORLD_OBJ_SAVE: u32 = 0x0034_fe90;
const FLAG_MANAGER_GROUP_BUILD_MESH: u32 = 0x0034_b228;
const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const WORLD_GET_SECONDS_PER_TICK: u32 = 0x002d_1c70;
const FLOAT_RAIL_RESET_POS: u32 = 0x0034_9220;
const MEM_ALLOC: u32 = 0x0031_7d70;
const WORLD_GET_NASH: u32 = 0x002d_1be0;
const SPATIAL_HASH_INSERT: u32 = 0x0032_8c20;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The flag / flag-set / rail vtables installed by the destructor and `Flag_ctor`.
const FLAG_VTABLE_VALUE: u32 = 0x0048_fc10;

/// `Flag` / `cFlagNode` fields.
const FLAG_VTABLE: u32 = 0x0c;
const FLAG_INSTANCE: u32 = 0x18;

/// `cFlagSet` fields.
const SET_COUNT: u32 = 0x5c;
const SET_TRACK: u32 = 0x58;
const SET_ROSTER: u32 = 0x94;
const SET_DEF_BYTES: u32 = 0x40;
const SET_CHUNK_BYTES: u32 = 0x20;
const SET_UNALIGNED_LOOP_HEAD: u32 = 0x0034_b06c;
const SET_ALIGNED_LOOP_HEAD: u32 = 0x0034_b0c4;

/// `cFloatRailNode` / `cSpringRailNode` fields and node stride.
const RAIL_MATS: u32 = 0x50;
const RAIL_SPRING: u32 = 0x60;
const RAIL_DAMP: u32 = 0x64;
const RAIL_FORCE_SCALE: u32 = 0x68;
const RAIL_NODES: u32 = 0x70;
const RAIL_NUM_NODES: u32 = 0x20;
const NODE_STRIDE: u32 = 0x50;
const NODE_FORCE: u32 = 0x00;
const NODE_VEL: u32 = 0x10;
const NODE_POS: u32 = 0x20;
const NODE_OPOS: u32 = 0x30;
const NODE_INST_ID: u32 = 0x40;
const NODE_COMPONENT_STRIDE: u32 = 0x04;
const MATRIX_ROW_BYTES: u32 = 0x10;

/// The static spline basis matrix (`0x500000 - 0x540`) and the shared zero quad
/// (`0x500000 - 0xee0`).
const SPLINE_BASIS: u32 = 0x004f_fac0;
const ZERO_QUAD: u32 = 0x004f_f120;
const ONE_BITS: u32 = 0x3f80_0000;
const UPDATE_MATS_LOOP_HEAD: u32 = 0x0034_9440;
const UPDATE_NODES_LOOP_HEAD: u32 = 0x0034_9930;

/// `FlexRail`: the bounding box at `+0x30` (min) and `+0x40` (max), the space-node at `+0x54`.
const RAIL_BOX_MIN: u32 = 0x30;
const RAIL_BOX_MAX: u32 = 0x40;
const RAIL_SPACE_NODE: u32 = 0x54;
/// The 0x10-byte space node: the type (3) at `+8`, its owner at `+0xc`; its allocation name.
const SPACE_NODE_SIZE: u64 = 0x10;
const SPACE_NODE_NAME: u32 = 0x0049_0000 - 0x17f8;
const SPACE_NODE_TYPE: u32 = 0x08;
const SPACE_NODE_OWNER: u32 = 0x0c;
const SPACE_NODE_KIND: u32 = 3;
const ALLOC_PERSISTENT: u64 = 0x2000_0000;
/// The spatial hash's eight octant cells hang off the nash object: a negative x, y or z coordinate
/// of the key moves the cell by `0x50`, `0x28` and `0x14` bytes. `SpatialHash_Insert` type 2.
const NASH_CELL_STRIDE: [u32; 3] = [0x50, 0x28, 0x14];
const SPATIAL_TYPE_RAIL: u64 = 2;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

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
fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

/// The VU0 `mula` / `madda` / `madda` / `madd` row combination: lane `l` is
/// `rows[0][l]*v.x + rows[1][l]*v.y + rows[2][l]*v.z + rows[3][l]*v.w`.
fn row_combine(rows: [V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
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

// --- Flag_dtor. -------------------------------------------------------------------------------

/// `void Flag_dtor(Flag* self, int flags)` (0x34aea0): install the `Flag` v-table, remove the
/// flag's instance (`self+0x18`) from the world's flag manager and run `WorldObj_dtor(self,
/// flags)`; both `self` and `flags` stay whole across the calls.
pub fn flag_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let this_lo = this as u32;
    c.sw(this_lo.wrapping_add(FLAG_VTABLE), FLAG_VTABLE_VALUE as u64);
    let manager = call_full(c, WORLD_GET_FLAG_MANAGER, [this, flags, 0, 0, 0, 0, 0, 0])?;
    let instance = c.lw(this_lo.wrapping_add(FLAG_INSTANCE));
    call_full(
        c,
        FLAG_MANAGER_REMOVE_FLAG,
        [manager, instance, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(c, WORLD_OBJ_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Flag_Save. -------------------------------------------------------------------------------

/// `void Flag_Save(Flag* self, Stream* stream)` (0x34aef8): a flag saves only its world-object
/// state through `WorldObj_Save(self, stream)` (both whole lanes).
pub fn flag_save(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    call_full(c, WORLD_OBJ_SAVE, [this, stream, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cFlagManager_GroupAddFlag. ---------------------------------------------------------------

/// Copy one `0x20`-byte chunk with the old aligned `ld`/`sd` sequence (all four loads, then all
/// four stores).
fn copy_chunk_aligned(c: &mut Cpu, src: u32, dst: u32) {
    let words = [
        c.bus.read64(src),
        c.bus.read64(src.wrapping_add(8)),
        c.bus.read64(src.wrapping_add(16)),
        c.bus.read64(src.wrapping_add(24)),
    ];
    for (i, w) in words.into_iter().enumerate() {
        c.bus.write64(dst.wrapping_add(8 * i as u32), w);
    }
}

/// Copy one `0x20`-byte chunk with the old `ldl`/`ldr` then `sdl`/`sdr` pairs (all four unaligned
/// loads before the four unaligned stores).
fn copy_chunk_unaligned(c: &mut Cpu, src: u32, dst: u32) {
    let words = [
        crate::guest::Addr(src).read_u64_unaligned(c),
        crate::guest::Addr(src.wrapping_add(8)).read_u64_unaligned(c),
        crate::guest::Addr(src.wrapping_add(16)).read_u64_unaligned(c),
        crate::guest::Addr(src.wrapping_add(24)).read_u64_unaligned(c),
    ];
    for (i, w) in words.into_iter().enumerate() {
        crate::guest::Addr(dst.wrapping_add(8 * i as u32)).write_u64_unaligned(c, w);
    }
}

fn copy_definition(c: &mut Cpu, def: u32, dst: u32) {
    let aligned = ((def | dst) & 7) == 0;
    let head = if aligned {
        SET_ALIGNED_LOOP_HEAD
    } else {
        SET_UNALIGNED_LOOP_HEAD
    };
    for chunk in 0..(SET_DEF_BYTES / SET_CHUNK_BYTES) {
        let off = chunk * SET_CHUNK_BYTES;
        let s = def.wrapping_add(off);
        let d = dst.wrapping_add(off);
        if aligned {
            copy_chunk_aligned(c, s, d);
        } else {
            copy_chunk_unaligned(c, s, d);
        }
        if chunk + 1 < SET_DEF_BYTES / SET_CHUNK_BYTES && event_due(c) {
            deliver_event_here(c, head);
        }
    }
    // The old body always finishes with one 24-byte unaligned tail copy at +0x40..+0x57.
    let tail = SET_DEF_BYTES;
    let words = [
        crate::guest::Addr(def.wrapping_add(tail)).read_u64_unaligned(c),
        crate::guest::Addr(def.wrapping_add(tail).wrapping_add(8)).read_u64_unaligned(c),
        crate::guest::Addr(def.wrapping_add(tail).wrapping_add(0x10)).read_u64_unaligned(c),
    ];
    for (i, w) in words.into_iter().enumerate() {
        crate::guest::Addr(dst.wrapping_add(tail).wrapping_add(8 * i as u32))
            .write_u64_unaligned(c, w);
    }
}

/// `void cFlagManager_GroupAddFlag(FlagGroup* self, Def* def, Mesh* mesh)` (0x34b038): when the
/// group is empty, copy the `0x40`-byte flag definition into it (aligned or unaligned byte
/// copy), record the mesh's first key word at `self+0x58` and build the group mesh; then append
/// the mesh to `self+0x94[self+0x5c]` and increment the count. Returns the old body's `v0`
/// (`self + (pre-increment count << 2)`, sign-extended).
pub fn c_flag_manager_group_add_flag(c: &mut Cpu, this_full: u64, def: u64, mesh: u64) -> R<u64> {
    let this = this_full as u32;
    let def_lo = def as u32;
    let mesh_lo = mesh as u32;
    let mut count = rd32(c, this.wrapping_add(SET_COUNT));
    if count == 0 {
        copy_definition(c, def_lo, this);
        let key_ptr = rd32(c, mesh_lo.wrapping_add(0x80));
        let key = rd32(c, key_ptr);
        c.sw(this.wrapping_add(SET_TRACK), key as u64);
        call_full(
            c,
            FLAG_MANAGER_GROUP_BUILD_MESH,
            [this_full, mesh, 0, 0, 0, 0, 0, 0],
        )?;
        count = rd32(c, this.wrapping_add(SET_COUNT));
    }
    let addr = this.wrapping_add(count.wrapping_shl(2));
    c.sw(addr.wrapping_add(SET_ROSTER), mesh);
    let next = rd32(c, this.wrapping_add(SET_COUNT)).wrapping_add(1);
    c.sw(this.wrapping_add(SET_COUNT), next as u64);
    Ok(sx(addr))
}

// --- cFloatRailNode_updateMats. ---------------------------------------------------------------

/// One component pass of the spline matrix build: gather the four node-position words at
/// `sources` (each already including the component offset) and combine the four basis rows
/// loaded from guest RAM at `SPLINE_BASIS` with them in the old VU0 order.
fn spline_component(c: &mut Cpu, sources: [u32; 4]) -> V4 {
    let basis = [
        rdq(c, SPLINE_BASIS),
        rdq(c, SPLINE_BASIS.wrapping_add(MATRIX_ROW_BYTES)),
        rdq(c, SPLINE_BASIS.wrapping_add(2 * MATRIX_ROW_BYTES)),
        rdq(c, SPLINE_BASIS.wrapping_add(3 * MATRIX_ROW_BYTES)),
    ];
    let mut v = [VuF32::ZERO; 4];
    for i in 0..4 {
        v[i] = VuF32(rd32(c, sources[i]));
    }
    row_combine(basis, v)
}

/// Build the three component rows for four node position bases (`pos` addresses) and store the
/// transposed 4x4 matrix at `mat`: rows 0..2 are the x/y/z spline results and row 3 is
/// `(0, 0, 0, 1.0)`.
fn build_matrix(c: &mut Cpu, mat: u32, pos: [u32; 4]) {
    let x = spline_component(c, [pos[0], pos[1], pos[2], pos[3]]);
    let y = spline_component(
        c,
        [
            pos[0].wrapping_add(NODE_COMPONENT_STRIDE),
            pos[1].wrapping_add(NODE_COMPONENT_STRIDE),
            pos[2].wrapping_add(NODE_COMPONENT_STRIDE),
            pos[3].wrapping_add(NODE_COMPONENT_STRIDE),
        ],
    );
    let z = spline_component(
        c,
        [
            pos[0].wrapping_add(2 * NODE_COMPONENT_STRIDE),
            pos[1].wrapping_add(2 * NODE_COMPONENT_STRIDE),
            pos[2].wrapping_add(2 * NODE_COMPONENT_STRIDE),
            pos[3].wrapping_add(2 * NODE_COMPONENT_STRIDE),
        ],
    );
    let rows = [
        [x[0].0, x[1].0, x[2].0, x[3].0],
        [y[0].0, y[1].0, y[2].0, y[3].0],
        [z[0].0, z[1].0, z[2].0, z[3].0],
        [0, 0, 0, ONE_BITS],
    ];
    // The old body writes the rows to `mat`, then transposes them in place with
    // pextlw/pextuw/pcpyld/pcpyud.
    for (r, row) in rows.into_iter().enumerate() {
        wrq(
            c,
            mat.wrapping_add(MATRIX_ROW_BYTES * r as u32),
            [VuF32(row[0]), VuF32(row[1]), VuF32(row[2]), VuF32(row[3])],
        );
    }
    let mut out = [[0u32; 4]; 4];
    for r in 0..4 {
        for col in 0..4 {
            out[col][r] = rows[r][col];
        }
    }
    for (r, row) in out.into_iter().enumerate() {
        wrq(
            c,
            mat.wrapping_add(MATRIX_ROW_BYTES * r as u32),
            [VuF32(row[0]), VuF32(row[1]), VuF32(row[2]), VuF32(row[3])],
        );
    }
}

/// `void cFloatRailNode_updateMats(cFloatRailNode* self)` (0x3492a8): rebuild `Mats[i]` for
/// every node but the last two from the positions of the four nodes `i-1 .. i+2` (the first
/// matrix repeats node 0, the last repeats node `i+1`), then transpose. Basis rows come from
/// guest RAM at `SPLINE_BASIS`.
pub fn float_rail_node_update_mats(c: &mut Cpu, this: u32) {
    let nodes = rd32(c, this.wrapping_add(RAIL_NODES));
    let mats = rd32(c, this.wrapping_add(RAIL_MATS));
    let first_pos = [
        nodes.wrapping_add(NODE_POS),
        nodes.wrapping_add(NODE_POS),
        nodes.wrapping_add(NODE_STRIDE).wrapping_add(NODE_POS),
        nodes.wrapping_add(2 * NODE_STRIDE).wrapping_add(NODE_POS),
    ];
    build_matrix(c, mats, first_pos);

    let mut index: u32 = 1;
    let mut node_off: u32 = NODE_STRIDE;
    let eff = sx(rd32(c, this.wrapping_add(RAIL_NUM_NODES)).wrapping_sub(2));
    if (index as i64) < (eff as i64) {
        loop {
            let nodes = rd32(c, this.wrapping_add(RAIL_NODES));
            let mats = rd32(c, this.wrapping_add(RAIL_MATS));
            let mat = mats.wrapping_add(index.wrapping_shl(6));
            let base = nodes.wrapping_add(node_off);
            let positions = [
                base.wrapping_sub(0x30),
                base.wrapping_add(NODE_POS),
                base.wrapping_add(0x70),
                base.wrapping_add(0xc0),
            ];
            build_matrix(c, mat, positions);

            let eff = sx(rd32(c, this.wrapping_add(RAIL_NUM_NODES)).wrapping_sub(2));
            index = index.wrapping_add(1);
            let more = (index as i64) < (eff as i64);
            node_off = node_off.wrapping_add(NODE_STRIDE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, UPDATE_MATS_LOOP_HEAD);
            }
        }
    }

    // Last matrix (index = max(1, NumNodes - 2)): positions (i-1, i, i+1, i+1).
    let mats = rd32(c, this.wrapping_add(RAIL_MATS));
    let nodes = rd32(c, this.wrapping_add(RAIL_NODES));
    let mat = mats.wrapping_add(index.wrapping_shl(6));
    let base = nodes.wrapping_add(index.wrapping_mul(NODE_STRIDE));
    let positions = [
        base.wrapping_sub(0x30),
        base.wrapping_add(NODE_POS),
        base.wrapping_add(0x70),
        base.wrapping_add(0x70),
    ];
    build_matrix(c, mat, positions);
}

// --- cFloatRailNode_updateNodes. --------------------------------------------------------------

/// The node-loop refresh: `World_GetInstance()` -> world -> two-level instance table keyed by
/// the node's `InstId` low byte then `InstId >> 8`; if the selected record's `+0xc` is nonzero,
/// refresh the node from its instance (`FloatRail_ResetPosFromInstance(self, node)`).
fn refresh_node(c: &mut Cpu, this_full: u64, node_full: u64) -> R<()> {
    let node = node_full as u32;
    let world = call_full(c, WORLD_GET_INSTANCE, [0; 8])?;
    let v1 = rd32(c, world as u32);
    let inst_id = c.lw(node.wrapping_add(NODE_INST_ID));
    let table0 = rd32(c, v1.wrapping_add(8));
    let idx0 = ((inst_id as u32) & 0xff).wrapping_shl(2);
    let rail = c.lw(table0.wrapping_add(idx0));
    let mut active_base = 0u32;
    if rail != 0 {
        let table1 = rd32(c, (rail as u32).wrapping_add(0x1c));
        let idx1 = ((inst_id as u32) >> 8).wrapping_shl(2);
        let second = c.lw(table1.wrapping_add(idx1));
        let hi = (second as u32) >> 8;
        if hi != 0 {
            active_base = hi.wrapping_shl(2);
        }
    }
    let active = c.lw(active_base.wrapping_add(0x0c));
    if active != 0 {
        call_full(
            c,
            FLOAT_RAIL_RESET_POS,
            [this_full, node_full, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void cFloatRailNode_updateNodes(cFloatRailNode* self)` (0x3498e8): refresh each node from
/// its instance if active, then time-step it with the damped spring
/// `acc = -LSpring*(Pos-OPos) + Force*ForceScale - LDamp*Vel`, `Pos += Vel*dt`,
/// `Vel += acc*dt`, and clear `Force` from the shared zero quad.
pub fn float_rail_node_update_nodes(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    call_full(c, WORLD_GET_SECONDS_PER_TICK, [0; 8])?;
    let dt = VuF32(c.f[0]);
    let num = c.lw(this.wrapping_add(RAIL_NUM_NODES));
    let mut node_full = c.lw(this.wrapping_add(RAIL_NODES));
    if (num as i64) <= 0 {
        return Ok(());
    }
    let mut count: u32 = 0;
    loop {
        refresh_node(c, this_full, node_full)?;
        let node = node_full as u32;
        let lspring_raw = rd32(c, this.wrapping_add(RAIL_SPRING));
        count = count.wrapping_add(1);

        let pos = rdq(c, node.wrapping_add(NODE_POS));
        let opos = rdq(c, node.wrapping_add(NODE_OPOS));
        let diff = vsub(pos, opos);
        let lspring = VuF32(lspring_raw ^ 0x8000_0000);
        let spring_term = vscale(diff, lspring);

        let force = rdq(c, node.wrapping_add(NODE_FORCE));
        let force_scale = VuF32(rd32(c, this.wrapping_add(RAIL_FORCE_SCALE)));
        let force_term = vscale(force, force_scale);
        let acc1 = vadd(spring_term, force_term);

        let ldamp = VuF32(rd32(c, this.wrapping_add(RAIL_DAMP)) ^ 0x8000_0000);
        let vel0 = rdq(c, node.wrapping_add(NODE_VEL));
        let damp_term = vscale(vel0, ldamp);
        let acc = vadd(acc1, damp_term);

        let vel1 = rdq(c, node.wrapping_add(NODE_VEL));
        let vel_dt = vscale(vel1, dt);
        let pos2 = rdq(c, node.wrapping_add(NODE_POS));
        let new_pos = vadd(pos2, vel_dt);
        wrq(c, node.wrapping_add(NODE_POS), new_pos);

        let acc_dt = vscale(acc, dt);
        let vel2 = rdq(c, node.wrapping_add(NODE_VEL));
        let new_vel = vadd(vel2, acc_dt);
        wrq(c, node.wrapping_add(NODE_VEL), new_vel);

        let zero = rdq(c, ZERO_QUAD);
        wrq(c, node.wrapping_add(NODE_FORCE), zero);

        let more = (count as i64) < (c.lw(this.wrapping_add(RAIL_NUM_NODES)) as i64);
        node_full = sx((node_full as u32).wrapping_add(NODE_STRIDE));
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, UPDATE_NODES_LOOP_HEAD);
        }
    }
    Ok(())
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

// --- FlexRail_RegisterSpaceNode (0x348b90). ----------------------------------------------------

/// `void FlexRail_RegisterSpaceNode(FlexRail* self)` (0x348b90): allocate the 0x10-byte space
/// node (owner `self`, type 3), store it at `self + 0x54`, and add it to the octant cell of the
/// nash object that the sign bits of the key of the node's box (`self + 0x30`/`0x40`) pick; the
/// key record is lent to `SpatialHash_Insert` with type 2 and the node.
pub fn flex_rail_register_space_node(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let node = call_full(
        c,
        MEM_ALLOC,
        [
            SPACE_NODE_SIZE,
            sx(SPACE_NODE_NAME),
            ALLOC_PERSISTENT,
            0,
            0,
            0,
            0,
            0,
        ],
    )? as u32;
    c.sw(node.wrapping_add(SPACE_NODE_OWNER), this_full);
    c.sw(node.wrapping_add(SPACE_NODE_TYPE), SPACE_NODE_KIND as u64);
    c.sw(this.wrapping_add(RAIL_SPACE_NODE), node as u64);
    let cell = call_full(c, WORLD_GET_NASH, [0; 8])? as u32;
    let node = c.lw(this.wrapping_add(RAIL_SPACE_NODE));
    let mut min = [0u32; 3];
    let mut max = [0u32; 3];
    for k in 0..3u32 {
        min[k as usize] = rd32(c, this.wrapping_add(RAIL_BOX_MIN + 4 * k));
        max[k as usize] = rd32(c, this.wrapping_add(RAIL_BOX_MAX + 4 * k));
    }
    let key = spatial_key_from_aabb_value(c, min, max)?;
    let signs = key.signs();
    let root = (0..3).fold(cell, |at, k| {
        at.wrapping_add(signs[k].wrapping_mul(NASH_CELL_STRIDE[k]))
    });
    with_frame(c, 0x50, |c, frame| {
        for (i, word) in [key.level, key.x, key.y, key.z].into_iter().enumerate() {
            c.sw(frame.wrapping_add(4 * i as u32), word as u32 as u64);
        }
        call_full(
            c,
            SPATIAL_HASH_INSERT,
            [sx(root), SPATIAL_TYPE_RAIL, node, sx(frame), 0, 0, 0, 0],
        )?;
        Ok(())
    })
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
    if let Ok(()) = r {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_flex_rail_register_space_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_register_space_node(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_flag_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flag_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_flag_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flag_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_flag_manager_group_add_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_group_add_flag(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_float_rail_node_update_mats(c: &mut Cpu) {
    let ra = c.g[RA][0];
    float_rail_node_update_mats(c, arg(c, 0));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_float_rail_node_update_nodes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = float_rail_node_update_nodes(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_aea0, a_flag_dtor, "Flag_dtor"),
    (
        0x0034_8b90,
        a_flex_rail_register_space_node,
        "FlexRail_RegisterSpaceNode",
    ),
    (0x0034_aef8, a_flag_save, "Flag_Save"),
    (
        0x0034_b038,
        a_c_flag_manager_group_add_flag,
        "cFlagManager_GroupAddFlag",
    ),
    (
        0x0034_92a8,
        a_float_rail_node_update_mats,
        "cFloatRailNode_updateMats",
    ),
    (
        0x0034_98e8,
        a_float_rail_node_update_nodes,
        "cFloatRailNode_updateNodes",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `flexrailnode_2`).
    const GATE: u32 = DATA + 0x2c20;
    const MAGIC: u32 = 0x5e22_0013;

    /// This module's fixture range: DATA + 0x30000 .. DATA + 0x48000.
    const F: u32 = DATA + 0x3_0000;
    const CFG: u32 = F;
    const RESULT: u32 = F + 0x100;
    const CFG_MGR: u32 = CFG;
    const CFG_DT: u32 = CFG + 8;
    const CFG_MUT_FLAG: u32 = CFG + 0x0c;
    const CFG_MUT_COUNT: u32 = CFG + 0x10;
    const CFG_WORLD: u32 = CFG + 0x18;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    fn edge_fill(c: &mut Cpu, r: &mut Rng, addr: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(addr.wrapping_add(4 * i), r.edge_f32());
        }
    }

    fn gated_fake_generated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn fake_world_get_flag_manager(c: &mut Cpu) {
        if !gated_fake_generated(c) {
            return fall_back(
                c,
                prev_cell(fake_world_get_flag_manager),
                ssx3_ee::s09::f_002d1cb0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_MGR);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_flag_manager_remove_flag(c: &mut Cpu) {
        if !gated_fake_generated(c) {
            return fall_back(
                c,
                prev_cell(fake_flag_manager_remove_flag),
                ssx3_ee::s11::f_0034c600__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_obj_dtor(c: &mut Cpu) {
        if !gated_fake_generated(c) {
            return fall_back(
                c,
                prev_cell(fake_world_obj_dtor),
                ssx3_ee::s11::f_0034fbf0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_obj_save(c: &mut Cpu) {
        if !gated_fake_generated(c) {
            return fall_back(
                c,
                prev_cell(fake_world_obj_save),
                ssx3_ee::s11::f_0034fe90__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_build_mesh(c: &mut Cpu) {
        if !gated_fake_generated(c) {
            return fall_back(
                c,
                prev_cell(fake_build_mesh),
                ssx3_ee::s11::f_0034b228__generated,
            );
        }
        if c.bus.read32(CFG_MUT_FLAG) != 0 {
            let this = c.g[A0][0] as u32;
            let new_count = c.bus.read32(CFG_MUT_COUNT);
            c.bus.write32(this.wrapping_add(SET_COUNT), new_count);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_instance(c: &mut Cpu) {
        if !gated_fake_generated(c) {
            return fall_back(
                c,
                prev_cell(fake_world_instance),
                ssx3_ee::s09::f_002d1bd8__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_WORLD);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_seconds_per_tick(c: &mut Cpu) {
        if !gated_fake_generated(c) {
            return fall_back(
                c,
                prev_cell(fake_seconds_per_tick),
                ssx3_ee::s09::f_002d1c70__generated,
            );
        }
        c.f[0] = c.bus.read32(CFG_DT);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_reset_pos(c: &mut Cpu) {
        if !gated_fake_generated(c) {
            return fall_back(
                c,
                prev_cell(fake_reset_pos),
                ssx3_ee::s11::f_00349220__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    const OBJ: u32 = F + 0x9000;
    const NODE_BUF: u32 = F + 0x9400;
    const JOURNAL: u32 = F + 0x200;
    const CFG_NASH: u32 = CFG + 0x40;
    const CFG_ALLOC: u32 = CFG + 0x48;

    fn fake_mem_alloc(c: &mut Cpu) {
        if !gated_fake_generated(c) {
            return fall_back(
                c,
                prev_cell(fake_mem_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, MEM_ALLOC, ra);
        c.g[V0][0] = c.bus.read64(CFG_ALLOC);
    }

    fn fake_world_get_nash(c: &mut Cpu) {
        if !gated_fake_generated(c) {
            return fall_back(
                c,
                prev_cell(fake_world_get_nash),
                ssx3_ee::s09::f_002d1be0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, WORLD_GET_NASH, ra);
        c.g[V0][0] = c.bus.read64(CFG_NASH);
    }

    /// The old side's `SpatialKey_FromAABB` runs for real (its own entry is not compared: the
    /// typed side computes the key in Rust).
    fn fake_spatial_key(c: &mut Cpu) {
        if !gated_fake_generated(c) {
            return fall_back(
                c,
                prev_cell(fake_spatial_key),
                ssx3_ee::s10::f_00328f28__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s10::f_00328f28__generated)
    }

    /// `SpatialHash_Insert`: journals the key record it was handed (a3) outside the stack window.
    fn fake_hash_insert(c: &mut Cpu) {
        if !gated_fake_generated(c) {
            return fall_back(
                c,
                prev_cell(fake_hash_insert),
                ssx3_ee::s10::f_00328c20__generated,
            );
        }
        let key = c.g[A3][0] as u32;
        for i in 0..4u32 {
            let v = c.bus.read32(key.wrapping_add(4 * i));
            c.bus.write32(JOURNAL + 4 * i, v);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SPATIAL_HASH_INSERT, ra);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1CB0),
                fake_world_get_flag_manager,
                prev_cell(fake_world_get_flag_manager),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034C600),
                fake_flag_manager_remove_flag,
                prev_cell(fake_flag_manager_remove_flag),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FBF0),
                fake_world_obj_dtor,
                prev_cell(fake_world_obj_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FE90),
                fake_world_obj_save,
                prev_cell(fake_world_obj_save),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034B228),
                fake_build_mesh,
                prev_cell(fake_build_mesh),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BD8),
                fake_world_instance,
                prev_cell(fake_world_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1C70),
                fake_seconds_per_tick,
                prev_cell(fake_seconds_per_tick),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00349220),
                fake_reset_pos,
                prev_cell(fake_reset_pos),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_mem_alloc,
                prev_cell(fake_mem_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BE0),
                fake_world_get_nash,
                prev_cell(fake_world_get_nash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00328F28),
                fake_spatial_key,
                prev_cell(fake_spatial_key),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00328C20),
                fake_hash_insert,
                prev_cell(fake_hash_insert),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..0x40 / 4 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        put64(c, RESULT, 0);
        arm(c);
        r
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

    // --- Flag_dtor. ---------------------------------------------------------------------------
    // No branches. Three calls in order: World_GetFlagManager, cFlagManager_RemoveFlag with the
    // whole manager result and the sign-extended instance word, WorldObj_dtor with whole
    // self/flags; vtable word written at +0xc.

    pair_void!(
        old_flag_dtor,
        new_flag_dtor,
        ssx3_ee::s11::f_0034aea0__generated,
        a_flag_dtor
    );

    #[test]
    fn flag_dtor_boundary() {
        const ENTRY: u32 = 0x0034_aea0;
        fakes::boundary(old_flag_dtor, new_flag_dtor, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            fill(c, &mut r, this, 0x40 / 4);
            put32(c, this + FLAG_INSTANCE, r.next_u32());
            put64(c, CFG_MGR, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_fffe,
                _ => full64(&mut r),
            };
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Flag_Save. ---------------------------------------------------------------------------
    // No branches; one WorldObj_Save call with whole self/stream lanes.

    pair_void!(
        old_flag_save,
        new_flag_save,
        ssx3_ee::s11::f_0034aef8__generated,
        a_flag_save
    );

    #[test]
    fn flag_save_boundary() {
        const ENTRY: u32 = 0x0034_aef8;
        fakes::boundary(old_flag_save, new_flag_save, 16, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let stream = F + 0x2000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, stream, 0x40 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cFlagManager_GroupAddFlag. -----------------------------------------------------------
    // Branches: initial count nonzero (skip copy/build) and zero; zero path with aligned
    // definition (both pointers 8-aligned) and every unaligned definition offset 1..7; the
    // 0x40-byte copy's two chunks; group mesh build call; the BuildMesh fake can change the
    // count so the post-call reload is exercised; negative and large counts in the table append.

    pair_u64!(
        old_group_add_flag,
        new_group_add_flag,
        ssx3_ee::s11::f_0034b038__generated,
        a_c_flag_manager_group_add_flag
    );

    #[test]
    fn c_flag_manager_group_add_flag_boundary() {
        const ENTRY: u32 = 0x0034_b038;
        fakes::boundary(old_group_add_flag, new_group_add_flag, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let def_base = F + 0x2000;
            let def = def_base + (seed % 8);
            let mesh = F + 0x3000;
            let key_ptr = F + 0x4000;
            fill(c, &mut r, this, 0x200 / 4);
            fill(c, &mut r, def_base, 0x80 / 4);
            fill(c, &mut r, mesh, 0x100 / 4);
            fill(c, &mut r, key_ptr, 4);
            put32(c, mesh + 0x80, key_ptr);
            let count = if seed % 3 == 0 {
                0u32
            } else {
                match (seed / 3) % 5 {
                    0 => 1,
                    1 => 3,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32() % 8,
                }
            };
            put32(c, this + SET_COUNT, count);
            let mutate = ((seed / 2) % 2) as u32;
            put32(c, CFG_MUT_FLAG, mutate);
            put32(c, CFG_MUT_COUNT, (seed / 4) % 4);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | def as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | mesh as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cFloatRailNode_updateMats. -----------------------------------------------------------
    // Leaf. Branches: NumNodes 1 and 2 (skip loop, last matrix at index 1), 3 (one interior then
    // last), 4..6 (several interior iterations then last); all three component passes each take
    // the three VU0 MAC rows and transpose. Basis matrix and node data are random/edge floats.

    pair_void!(
        old_float_rail_node_update_mats,
        new_float_rail_node_update_mats,
        ssx3_ee::s11::f_003492a8__generated,
        a_float_rail_node_update_mats
    );

    #[test]
    fn float_rail_node_update_mats_boundary() {
        const ENTRY: u32 = 0x0034_92a8;
        fakes::boundary_mapped(
            old_float_rail_node_update_mats,
            new_float_rail_node_update_mats,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let mats = F + 0x2000;
                let nodes = F + 0x3000;
                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, mats, 0x200 / 4);
                edge_fill(c, &mut r, nodes, 0x300 / 4);
                edge_fill(c, &mut r, SPLINE_BASIS, 16);
                put32(c, this + RAIL_NUM_NODES, 1 + seed % 6);
                put32(c, this + RAIL_MATS, mats);
                put32(c, this + RAIL_NODES, nodes);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cFloatRailNode_updateNodes. ----------------------------------------------------------
    // Branches: NumNodes 0 and negative (skip loop) and 1..5 (loop iterations); per node the
    // refresh takes missing rail, present rail with empty second level, found instance with no
    // active node, and active node (calling FloatRail_ResetPosFromInstance with whole self and the
    // node pointer); all three spring/damping term multiplies, the position update, velocity
    // update and zero-force quad copy. dt covers normal and edge float bits.

    pair_void!(
        old_float_rail_node_update_nodes,
        new_float_rail_node_update_nodes,
        ssx3_ee::s11::f_003498e8__generated,
        a_float_rail_node_update_nodes
    );

    #[test]
    fn float_rail_node_update_nodes_boundary() {
        const ENTRY: u32 = 0x0034_98e8;
        fakes::boundary(
            old_float_rail_node_update_nodes,
            new_float_rail_node_update_nodes,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let nodes = F + 0x2000;
                let world = F + 0x3000;
                let world_obj = F + 0x3100;
                let table0 = F + 0x3200;
                let rail_base = F + 0x3400;
                let table2_base = F + 0x4000;
                let active = F + 0x5000;
                fill(c, &mut r, this, 0x80 / 4);
                edge_fill(c, &mut r, nodes, 0x50 * 6 / 4);
                fill(c, &mut r, world, 0x20 / 4);
                fill(c, &mut r, world_obj, 0x20 / 4);
                fill(c, &mut r, table0, 8);
                fill(c, &mut r, rail_base, 8 * 0x50 / 4);
                fill(c, &mut r, table2_base, 8 * 0x40 / 4);
                fill(c, &mut r, active, 0x20 / 4);
                edge_fill(c, &mut r, ZERO_QUAD, 4);

                put32(c, world, world_obj);
                put32(c, world_obj + 8, table0);
                for lo in 0..8u32 {
                    let has_rail = (seed + lo) % 5 != 0;
                    let rail = rail_base + lo * 0x50;
                    put32(c, table0 + 4 * lo, if has_rail { rail } else { 0 });
                    let t2 = table2_base + lo * 0x40;
                    put32(c, rail + 0x1c, t2);
                    for hi in 0..4u32 {
                        let low = r.next_u32() & 0xff;
                        let second = if (seed + hi + lo) % 3 == 0 {
                            low
                        } else {
                            ((active >> 2) << 8) | low
                        };
                        put32(c, t2 + 4 * hi, second);
                    }
                }
                put32(
                    c,
                    active + 0x0c,
                    if seed % 4 == 0 { 0 } else { 0x1234 + seed },
                );
                let num_nodes: i32 = match seed % 7 {
                    0 => 0,
                    1 => -1,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    _ => 5,
                };
                put32(c, this + RAIL_NUM_NODES, num_nodes as u32);
                put32(c, this + RAIL_NODES, nodes);
                for i in 0..6u32 {
                    let lo = (seed + i) % 8;
                    let hi = (seed / 3 + i) % 4;
                    put32(c, nodes + 0x50 * i + NODE_INST_ID, (hi << 8) | lo);
                }
                put32(c, CFG_DT, r.edge_f32());
                put64(c, CFG_WORLD, high_bits(&mut r, seed) | world as u64);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- FlexRail_RegisterSpaceNode. ----------------------------------------------------------
    // No branches in the function itself: the allocation (whole 64-bit result, the node written
    // through its low word), `World_GetNash()` (whole result, low word used for the cell), the
    // key of the node's box (in Rust on the typed side, the real `SpatialKey_FromAABB` on the old
    // side) and the octant cell the key's three sign bits pick: every one of the eight
    // combinations is reached by seed (boxes lie wholly on one side of each axis). The key record
    // `SpatialHash_Insert` receives is journaled. Not reached: a box no key holds (the old body
    // spins; the typed one halts with a message).

    pair_void!(
        old_register_space_node,
        new_register_space_node,
        ssx3_ee::s11::f_00348b90__generated,
        a_flex_rail_register_space_node
    );

    #[test]
    fn flex_rail_register_space_node_boundary() {
        fakes::boundary(
            old_register_space_node,
            new_register_space_node,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_8b90);
                fill(c, &mut r, OBJ, 0x80 / 4);
                for k in 0..3u32 {
                    let a = 1.0 + (r.next_u32() % 100) as f32;
                    let len = 1.0 + (r.next_u32() % 40) as f32;
                    let (lo, hi) = if (seed >> k) & 1 == 1 {
                        (-a - len, -a)
                    } else {
                        (a, a + len)
                    };
                    put32(c, OBJ + RAIL_BOX_MIN + 4 * k, lo.to_bits());
                    put32(c, OBJ + RAIL_BOX_MAX + 4 * k, hi.to_bits());
                }
                put64(c, CFG_NASH, full64(&mut r));
                put64(
                    c,
                    CFG_ALLOC,
                    if seed % 4 == 0 {
                        0xffff_ffff_0000_0000 | NODE_BUF as u64
                    } else {
                        NODE_BUF as u64
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
