//! `flagset_4` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flagset-4`): the fence constructors and neighbour propagation.
//!
//! `cFenceNode` stays in guest RAM at its original layout: the v-table at `+0xc`, the instance /
//! board pointer at `+0x18`, the 16-byte `tMakeFenceData` block at `+0x1c`, the sway amplitude and
//! velocity at `+0x30`/`+0x34`, the two neighbour timers at `+0x38`/`+0x3c`, the mesh pointer at
//! `+0x40`, and the left/right neighbour pointers at `+0x104`/`+0x108`. Calls into code that is
//! still register-level stay `call_full` calls by address with whole 64-bit argument lanes
//! (same-unit calls included), so the call logs match the generated bodies'.
//!
//! The flag groups are typed state ([`crate::flagstate`]); `cFlagManager_GroupBuildMesh`
//! (0x0034_b228) is typed here: the manager's virtual `GetQuad` call (slot 97 at
//! `vt+0x308`/`0x30c`) is lent (`scratch::lend`) a `0x90`-byte quad as `a3 = +0x60` (positions),
//! `t0 = +0` (texture coordinates) and `t1 = +0x20` (colours), read back once as Rust values. The
//! bilinear rest positions go to the heap array `self->verts`, a typed array whose length the
//! allocator's record of the block gives (a result nothing tracks is stored into the block, as the
//! old body did); the texture coordinates and colours are Rust arrays copied into a second lent
//! block (`50 x 8`-byte uv array at `+0`, `50 x 16`-byte colour array at `+0x190`),
//! `cFlagManager_GroupComputeVerts` (called by address; its owned core is in `flagset_3`) writes
//! the `50 x 12`-byte animated vertices into it at `+0x4b0`, and the three are lent to the mesh's
//! virtual vertex-fill call (slot 6 at `mesh->vt + 0x30`/`0x34`). The grid arithmetic runs on
//! [`FpuF32`] in the old order; the old body's `f12`/`f13` leftovers at the last two calls are set
//! as the old last vertex left them.
//!
//! Floats: `Fence_ctor_3`'s norm/dot products run on [`VuF32`] in the old VU0 operation order and
//! publish the old VF3/VF4/VF5/VF6.x/VF7/VF8/VF12/ACC/Q leftovers through `vu0_scratch`;
//! `Fence_ctor_3`'s scalar force arithmetic and `Fence_PropagateToNeighbour`'s `0.4f * field`
//! force run on [`FpuF32`] in the old FPU operation order. The two constructors' 16-byte
//! descriptor copies (`ldl`/`ldr` + `sdl`/`sdr`) copy the same bytes bytewise after snapshotting
//! the source, so unaligned descriptors behave the same. `Fence_ctor_2`'s sixteen-step empty
//! constructor loop only has its event back-edge check preserved. Not reproduced on purpose:
//! cycle charges, guest stack frames and saved registers, stale argument registers for callees
//! that ignore them, the `qmfc2` GPR leftovers of `Fence_ctor_3`, VU0 MAC/clip flags, and
//! incidental `v0` leftovers on void paths. Kernel services: none.

use crate::abi::{arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::flagstate::{FlagGroup, FlagVerts};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_OBJ_CTOR: u32 = 0x0034_fb00;
const WORLD_OBJ_CTOR_2: u32 = 0x0034_fb90;
const FENCE_BUILD_MESH: u32 = 0x0034_d1e8;
const FENCE_ADD_IMPULSE: u32 = 0x0034_d6f0;
const FENCE_PROPAGATE_TO_NEIGHBOUR: u32 = 0x0034_cc80;
const FENCE_KICK_FROM_NEIGHBOUR: u32 = 0x0034_cde8;
const FENCE_CTOR: u32 = 0x0034_cab8;
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cFenceNode` fields.
const FENCE_VTABLE: u32 = 0x0c;
const FENCE_VTABLE_VALUE: u32 = 0x0048_fa00;
const FENCE_INSTANCE: u32 = 0x18;
const FENCE_BLOCK: u32 = 0x1c;
const FENCE_SWAY: u32 = 0x2c;
const FENCE_AMPLITUDE: u32 = 0x30;
const FENCE_VELOCITY: u32 = 0x34;
const FENCE_LEFT_TIMER: u32 = 0x38;
const FENCE_RIGHT_TIMER: u32 = 0x3c;
const FENCE_MESH: u32 = 0x40;
const FENCE_LEFT_NEIGHBOUR: u32 = 0x104;
const FENCE_RIGHT_NEIGHBOUR: u32 = 0x108;

/// Stream virtual slot 2 (`read(this, dst, size)`): delta at `+0x10`, method at `+0x14`.
const STREAM_READ_SLOT: u32 = 0x10;
const FENCE_BLOCK_LEN: u64 = 0x24;

/// The `cFlagObj` v-table slot 10 (`isA(type)`): delta at `+0x50`, method at `+0x54`.
const OBJ_IS_A_SLOT: u32 = 0x50;
const OBJ_TYPE_FENCE: u64 = 9;
const OBJ_CHILD_PTR: u32 = 0x0c;

/// `D_004FF140`: the static axis vector read by the mesh-present force path.
const AXIS_VECTOR: u32 = 0x004f_f140;

/// `gp - offset` float constants: the two 0.001 factors of `Fence_ctor_3` and the two 0.4 factors
/// of `Fence_PropagateToNeighbour`.
const GP_CTOR_MESH_SCALE: u32 = 0x2ad8;
const GP_CTOR_AXIS_SCALE: u32 = 0x2ad4;
const GP_PROPAGATE_UP: u32 = 0x2ad0;
const GP_PROPAGATE_DOWN: u32 = 0x2acc;

/// `Fence_PropagateToNeighbour`: the fence allocation (`0x10c` bytes, `D_004A4018`, pool flags).
const FENCE_ALLOC_SIZE: u64 = 0x10c;
const FENCE_ALLOC_NAME: u64 = 0x004a_4018;
const FENCE_ALLOC_FLAGS: u64 = 0x2000_0000;
const FENCE_QUARTER: FpuF32 = FpuF32(0x3e80_0000);
const FENCE_CTOR_BUCKET: u64 = 1;

const BX_RAND: u32 = 0x0031_77f0;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const FLAG_MANAGER_GROUP_COMPUTE_VERTS: u32 = 0x0034_bca0;

/// The render context (`gp + 0x2a90`) and its virtual table (`+0x10d8`): slot 76 (`CreateMesh`)
/// at `+0x260`, slot 97 (`GetQuad`) at `+0x308`; the mesh's vertex-fill slot 6 at `vt + 0x30`.
const GP_RENDER_CTX: u32 = 0x2a90;
const CTX_VTABLE: u32 = 0x10d8;
const CTX_SLOT_CREATE_MESH: u32 = 0x260;
const CTX_SLOT_GET_QUAD: u32 = 0x308;
const MESH_VTABLE: u32 = 0x04;
const MESH_FILL_SLOT: u32 = 0x30;
/// `gp - 0x2b04`: the calm-wind threshold (0.01).
const GP_CALM_WIND: u32 = 0x2b04;
const GRID_COLS: u32 = 8;
const GRID_FLAGS: u64 = 0x6000_0000;
/// `D_0048E850` (`"Flag_Verts"`) and the pool flags of the vertex array allocation.
const VERTS_NAME: u64 = 0x0048_e850;
const VERTS_POOL_FLAGS: u64 = 0x2000_0000;
const VERTEX_BYTES: u32 = 12;

/// The quad lent to `GetQuad` (`0x90` bytes): `quv[4]` at `+0`, `qcol[4]` at `+0x20`, `pos[4]`
/// at `+0x60`.
const QUAD_BYTES: u32 = 0x90;
const QUAD_UV: u32 = 0x00;
const QUAD_COL: u32 = 0x20;
const QUAD_POS: u32 = 0x60;
/// The arrays lent to the mesh's vertex fill, 50 entries each as in the old frame: `uv[50]`
/// (8 bytes each) at `+0`, `col[50]` (16 bytes) at `+0x190` and the animated vertices
/// (12 bytes, filled by `GroupComputeVerts`) at `+0x4b0`.
const MESH_UV: u32 = 0x000;
const MESH_COL: u32 = 0x190;
const MESH_VERTS: u32 = 0x4b0;
const MESH_BYTES: u32 = MESH_VERTS + 50 * VERTEX_BYTES;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

fn leave_acc(c: &mut Cpu, dest: u8, v: [VuF32; 4]) {
    vu0_scratch::set_acc(c, dest, vec4(v));
}

/// `gp - off` as an FPU float (the old `lwc1` from a `gp`-relative literal).
fn gp_float(c: &mut Cpu, off: u32) -> FpuF32 {
    let at = (c.g[GP][0] as u32).wrapping_sub(off);
    FpuF32(rd32(c, at))
}

/// The VU0 `mula` / `madda` / `madda` / `madd` row combination: lane `l` is
/// `rows[0][l]*v.x + rows[1][l]*v.y + rows[2][l]*v.z + rows[3][l]*v.w`.
fn row_combine(rows: [[VuF32; 4]; 4], v: [VuF32; 4]) -> [VuF32; 4] {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

/// Copy 16 bytes from `src` to `dst` after snapshotting the source (the old `ldl`/`ldr` pair of
/// loads followed by the two `sdl`/`sdr` stores, which tolerates unaligned pointers).
fn copy_bytes16(c: &mut Cpu, src: u32, dst: u32) {
    let mut bytes = [0u8; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), b);
    }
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

// --- Fence_ctor_3 (0x0034c8e8). ----------------------------------------------------------------

/// `cFenceNode* Fence_ctor_3(self, bucket, obj, desc, wind)` (0x34c8e8): build the world object
/// kind 9, install the fence v-table, copy the 16-byte descriptor into `+0x1c`, clear the sway,
/// build the mesh and compute the impulse force from either the transformed static axis (mesh
/// present) or `wind->axis` dotted with `wind->dir` (no mesh), scaled by `|wind->strength|`.
/// Then call `Fence_AddImpulse` and propagate to the left (`+0x104`, flag 1) and right (`+0x108`,
/// flag 0) neighbours when present. Returns the whole incoming `self`.
pub fn fence_ctor_3(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    obj_full: u64,
    desc_full: u64,
    wind_full: u64,
) -> R<u64> {
    let this = self_full as u32;
    call_full(
        c,
        WORLD_OBJ_CTOR,
        [self_full, a1_full, 9, obj_full, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(FENCE_BLOCK), 0xffff_ffff);
    wr32(c, this.wrapping_add(FENCE_VTABLE), FENCE_VTABLE_VALUE);
    copy_bytes16(c, desc_full as u32, this.wrapping_add(FENCE_BLOCK));
    wr32(c, this.wrapping_add(FENCE_AMPLITUDE), 0);
    wr32(c, this.wrapping_add(FENCE_SWAY), 0);
    wr32(c, this.wrapping_add(FENCE_VELOCITY), 0);
    wr32(c, this.wrapping_add(FENCE_BLOCK), 0xffff_ffff);
    call_full(c, FENCE_BUILD_MESH, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let mesh_present = rd32(c, this.wrapping_add(FENCE_MESH)) != 0;
    wr32(c, this.wrapping_add(FENCE_LEFT_TIMER), 0);
    wr32(c, this.wrapping_add(FENCE_RIGHT_TIMER), 0);

    let wind = wind_full as u32;
    let force = if mesh_present {
        let board = rd32(c, this.wrapping_add(FENCE_INSTANCE));
        let board = board.wrapping_add(0x10);
        let rows = [
            rdq(c, board),
            rdq(c, board.wrapping_add(0x10)),
            rdq(c, board.wrapping_add(0x20)),
            rdq(c, board.wrapping_add(0x30)),
        ];
        let axis = rdq(c, AXIS_VECTOR);
        let n = row_combine(rows, axis);
        // ACC after the row combination (before the norm reduction overwrites its x lane).
        let row_acc: [VuF32; 4] = std::array::from_fn(|l| {
            let acc = rows[0][l] * axis[0];
            let acc = VuF32::madd(acc, rows[1][l], axis[1]);
            VuF32::madd(acc, rows[2][l], axis[2])
        });
        let n2 = [n[0] * n[0], n[1] * n[1], n[2] * n[2], n[3] * n[3]];
        let acc = n2[0] + n2[1];
        let acc = VuF32::madd(acc, VuF32::ONE, n2[2]);
        let norm2 = VuF32::madd(acc, VuF32::ONE, n2[3]);
        let q = VuF32::rsqrt(VuF32::ONE, norm2);
        let norm = [n[0] * q, n[1] * q, n[2] * q, n[3] * q];
        let dir = rdq(c, wind.wrapping_add(0x10));
        let p = [
            norm[0] * dir[0],
            norm[1] * dir[1],
            norm[2] * dir[2],
            norm[3] * dir[3],
        ];
        let acc = p[0] + p[1];
        let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
        let dot = VuF32::madd(acc, VuF32::ONE, p[3]);
        leave_vf(c, 3, norm);
        leave_vf(c, 4, [dot, p[1], p[2], p[3]]);
        leave_vf(c, 5, dir);
        leave_vf(c, 6, [VuF32::ONE, rows[2][1], rows[2][2], rows[2][3]]);
        leave_vf(c, 7, rows[3]);
        leave_vf(c, 8, axis);
        leave_vf(c, 12, n);
        leave_acc(c, 0b1111, [acc, row_acc[1], row_acc[2], row_acc[3]]);
        vu0_scratch::set_q(c, q);
        let strength = FpuF32(rd32(c, wind.wrapping_add(0x30))).abs();
        let scale = gp_float(c, GP_CTOR_MESH_SCALE);
        let t = FpuF32(dot.0) * scale;
        strength * t
    } else {
        let axis = rdq(c, wind.wrapping_add(0x20));
        let dir = rdq(c, wind.wrapping_add(0x10));
        let p = [
            axis[0] * dir[0],
            axis[1] * dir[1],
            axis[2] * dir[2],
            axis[3] * dir[3],
        ];
        let acc = p[0] + p[1];
        let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
        let dot = VuF32::madd(acc, VuF32::ONE, p[3]);
        leave_vf(c, 3, axis);
        leave_vf(c, 4, [dot, p[1], p[2], p[3]]);
        leave_vf(c, 5, dir);
        leave_vf_lanes(
            c,
            6,
            0b1000,
            [VuF32::ONE, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO],
        );
        leave_acc(c, 0b1000, [acc, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO]);
        let cst = gp_float(c, GP_CTOR_AXIS_SCALE);
        let f0 = FpuF32(dot.0) * cst;
        let strength = FpuF32(rd32(c, wind.wrapping_add(0x30))).abs();
        f0 * strength
    };

    c.f[12] = force.0;
    call_full(c, FENCE_ADD_IMPULSE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let left = c.lw(this.wrapping_add(FENCE_LEFT_NEIGHBOUR));
    if left != 0 {
        call_full(
            c,
            FENCE_PROPAGATE_TO_NEIGHBOUR,
            [self_full, left, 1, 0, 0, 0, 0, 0],
        )?;
    }
    let right = c.lw(this.wrapping_add(FENCE_RIGHT_NEIGHBOUR));
    if right != 0 {
        call_full(
            c,
            FENCE_PROPAGATE_TO_NEIGHBOUR,
            [self_full, right, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(self_full)
}

// --- Fence_ctor (0x0034cab8). -----------------------------------------------------------------

/// `cFenceNode* Fence_ctor(self, bucket, obj, desc, force)` (0x34cab8): build the world object
/// kind 9, install the fence v-table, copy the 16-byte descriptor into `+0x1c`, reset the sway
/// and the first block word, build the mesh, apply the forced impulse, and arm both neighbour
/// timers to 4. Returns the whole incoming `self`.
pub fn fence_ctor(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    obj_full: u64,
    desc_full: u64,
    force: FpuF32,
) -> R<u64> {
    let this = self_full as u32;
    call_full(
        c,
        WORLD_OBJ_CTOR,
        [self_full, a1_full, 9, obj_full, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(FENCE_BLOCK), 0xffff_ffff);
    wr32(c, this.wrapping_add(FENCE_VTABLE), FENCE_VTABLE_VALUE);
    copy_bytes16(c, desc_full as u32, this.wrapping_add(FENCE_BLOCK));
    wr32(c, this.wrapping_add(FENCE_AMPLITUDE), 0);
    wr32(c, this.wrapping_add(FENCE_SWAY), 0);
    wr32(c, this.wrapping_add(FENCE_VELOCITY), 0);
    wr32(c, this.wrapping_add(FENCE_BLOCK), 0xffff_ffff);
    call_full(c, FENCE_BUILD_MESH, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.f[12] = force.0;
    call_full(c, FENCE_ADD_IMPULSE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(FENCE_RIGHT_TIMER), 4);
    wr32(c, this.wrapping_add(FENCE_LEFT_TIMER), 4);
    Ok(self_full)
}

// --- Fence_ctor_2 (0x0034cbe8). ---------------------------------------------------------------

/// `cFenceNode* Fence_ctor_2(self, bucket, stream, a3)` (0x34cbe8): the replay constructor.
/// Build `WorldObj_ctor_2` (forwarding all four incoming lanes), install the fence v-table and
/// block word, run the empty sixteen-step constructor loop, then call the stream's virtual
/// `read(this, self+0x1c, 0x24)` slot and build the mesh. Returns the whole incoming `self`.
pub fn fence_ctor_2(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    stream_full: u64,
    a3_full: u64,
) -> R<u64> {
    let this = self_full as u32;
    let stream = stream_full as u32;
    call_full(
        c,
        WORLD_OBJ_CTOR_2,
        [self_full, a1_full, stream_full, a3_full, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(FENCE_BLOCK), 0xffff_ffff);
    wr32(c, this.wrapping_add(FENCE_VTABLE), FENCE_VTABLE_VALUE);
    // The compiler's empty constructor loop for the embedded `sFlagElem` array: it only
    // decrements the counter and performs the loop back-edge event check.
    let mut count: u32 = 0xf;
    loop {
        count = count.wrapping_sub(1);
        let more = sx(count) != u64::MAX;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0034_cc28);
        }
    }
    let vt = rd32(c, stream);
    let delta = c.lh(vt.wrapping_add(STREAM_READ_SLOT)) as u32;
    let target = rd32(c, vt.wrapping_add(STREAM_READ_SLOT + 4));
    let a0 = sx(stream.wrapping_add(delta));
    let a1 = sx(this.wrapping_add(FENCE_BLOCK));
    call_full(c, target, [a0, a1, FENCE_BLOCK_LEN, 0, 0, 0, 0, 0])?;
    call_full(c, FENCE_BUILD_MESH, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(self_full)
}

// --- Fence_PropagateToNeighbour (0x0034cc80). -------------------------------------------------

/// `void Fence_PropagateToNeighbour(fence, obj, flag)` (0x34cc80): when the fence has a mesh and
/// `obj` is non-null, compute its sway force (`+0x30 * +-0.4f` from the sign of `+0x34`); for a
/// non-null child object (`obj+0xc`) require its virtual `isA(9)` and `0.25f <= |force|`; if the
/// child is null and the force is large enough, allocate a fence and construct it with
/// `Fence_ctor`. A large enough force then propagates to the left (`+0x104`) or right (`+0x108`)
/// neighbour's child object (`Fence_KickFromNeighbour`).
pub fn fence_propagate_to_neighbour(
    c: &mut Cpu,
    self_full: u64,
    obj_full: u64,
    flag_full: u64,
) -> R<()> {
    let this = self_full as u32;
    if rd32(c, this.wrapping_add(FENCE_MESH)) == 0 {
        return Ok(());
    }
    if obj_full == 0 {
        return Ok(());
    }
    let velocity = FpuF32(rd32(c, this.wrapping_add(FENCE_VELOCITY)));
    let factor = if velocity.lt(FpuF32::ZERO) {
        gp_float(c, GP_PROPAGATE_UP)
    } else {
        gp_float(c, GP_PROPAGATE_DOWN)
    };
    let amplitude = FpuF32(rd32(c, this.wrapping_add(FENCE_AMPLITUDE)));
    let force = amplitude * factor;

    let obj = obj_full as u32;
    let inner_full = c.lw(obj.wrapping_add(OBJ_CHILD_PTR));
    if inner_full != 0 {
        let inner = inner_full as u32;
        let vt = rd32(c, inner.wrapping_add(OBJ_CHILD_PTR));
        let delta = c.lh(vt.wrapping_add(OBJ_IS_A_SLOT)) as u32;
        let target = rd32(c, vt.wrapping_add(OBJ_IS_A_SLOT + 4));
        let a0 = sx(inner.wrapping_add(delta));
        let answer = call_full(c, target, [a0, OBJ_TYPE_FENCE, 0, 0, 0, 0, 0, 0])?;
        if answer == 0 {
            return Ok(());
        }
        if !FENCE_QUARTER.le(force.abs()) {
            return Ok(());
        }
        if flag_full == 0 {
            let p = c.lw(this.wrapping_add(FENCE_RIGHT_NEIGHBOUR));
            if p == 0 {
                return Ok(());
            }
            let q = c.lw((p as u32).wrapping_add(OBJ_CHILD_PTR));
            c.f[12] = force.0;
            if q == 0 {
                return Ok(());
            }
            call_full(c, FENCE_KICK_FROM_NEIGHBOUR, [q, 0, 0, 0, 0, 0, 0, 0])?;
        } else {
            let p = c.lw(this.wrapping_add(FENCE_LEFT_NEIGHBOUR));
            if p == 0 {
                return Ok(());
            }
            let q = c.lw((p as u32).wrapping_add(OBJ_CHILD_PTR));
            if q == 0 {
                return Ok(());
            }
            c.f[12] = force.0;
            call_full(
                c,
                FENCE_KICK_FROM_NEIGHBOUR,
                [q, flag_full, 0, 0, 0, 0, 0, 0],
            )?;
        }
        return Ok(());
    }

    if !FENCE_QUARTER.le(force.abs()) {
        return Ok(());
    }
    let alloc = call_full(
        c,
        MEM_MAN_ALLOC,
        [
            FENCE_ALLOC_SIZE,
            FENCE_ALLOC_NAME,
            FENCE_ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let block = sx(this.wrapping_add(FENCE_BLOCK));
    c.f[12] = force.0;
    call_full(
        c,
        FENCE_CTOR,
        [
            alloc,
            FENCE_CTOR_BUCKET,
            obj_full,
            block,
            flag_full,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- cFlagManager_GroupBuildMesh (0x0034b228). ------------------------------------------------

/// `(a * wc + b * fc) * wr + (c * wc + d * fc) * fr`: the bilinear blend of one component of the
/// quad's four corners at grid position (`fc`, `fr`), with `wc = 1 - fc` and `wr = 1 - fr`.
fn bilinear(corners: [FpuF32; 4], fc: FpuF32, fr: FpuF32, wc: FpuF32, wr: FpuF32) -> FpuF32 {
    let top = corners[0] * wc + corners[1] * fc;
    let bottom = corners[2] * wc + corners[3] * fc;
    top * wr + bottom * fr
}

/// `void cFlagManager_GroupBuildMesh(cFlagGroup* group, Item* item)` (0x34b228): set up a flag
/// group's cloth mesh. Four random phases in [0, 1) (`+0x78`), the scroll cleared, the item's
/// quad from `GetQuad`, an 8x2 grid (calm wind: both amounts below the threshold) or 8x5, the
/// mesh (`CreateMesh`; none means done) and the heap vertex array, the bilinear fill of
/// positions, texture coordinates and colours (alpha 1.0), `GroupComputeVerts` into a lent
/// block and the mesh's vertex-fill slot with the animated vertices, colours and texture
/// coordinates.
///
/// Not reproduced on purpose: cycle charges, the empty constructor delay loops and the event
/// back-edge delivery of the phase and grid loops.
pub fn c_flag_manager_group_build_mesh(c: &mut Cpu, group_full: u64, item_full: u64) -> R<()> {
    let group = group_full as u32;
    let mut phases = [0u32; 4];
    for phase in phases.iter_mut() {
        let raw = call_full(c, BX_RAND, [0; 8])?;
        let random = FpuF32((raw as u32 & 0x7f_ffff) | 0x3f80_0000);
        *phase = (random - FpuF32::ONE).0;
    }
    {
        let g = c.object::<FlagGroup>(group);
        g.phases = phases;
        g.tex_v = 0;
        g.tex_u = 0;
    }

    let gp = c.g[GP][0] as u32;
    let mgr = rd32(c, gp.wrapping_add(GP_RENDER_CTX));
    let vt = rd32(c, mgr.wrapping_add(CTX_VTABLE));
    // item->GetQuad(0, pos, quv, qcol): the callee fills the three arrays of the lent quad,
    // read back once.
    let quad = lend(
        c,
        QUAD_BYTES,
        |c, q| -> R<[u32; (QUAD_BYTES / 4) as usize]> {
            let delta = c.lh(vt.wrapping_add(CTX_SLOT_GET_QUAD)) as u32;
            let get_quad = rd32(c, vt.wrapping_add(CTX_SLOT_GET_QUAD + 4));
            call_full(
                c,
                get_quad,
                [
                    sx(mgr.wrapping_add(delta)),
                    item_full,
                    0,
                    sx(q.wrapping_add(QUAD_POS)),
                    sx(q.wrapping_add(QUAD_UV)),
                    sx(q.wrapping_add(QUAD_COL)),
                    0,
                    0,
                ],
            )?;
            Ok(std::array::from_fn(|i| {
                rd32(c, q.wrapping_add(4 * i as u32))
            }))
        },
    )?;
    let qf = |off: u32| FpuF32(quad[(off / 4) as usize]);

    // 8x2 in a calm wind, else 8x5.
    let calm = gp_float(c, GP_CALM_WIND);
    let amps = c.read_object::<FlagGroup, _>(group, |g| g.amps);
    let wind_x = FpuF32(amps[2]);
    let rows: u32 = if wind_x.lt(calm) && FpuF32(amps[3]).lt(calm) {
        2
    } else {
        5
    };
    let cols = GRID_COLS as i32;
    let rows = rows as i32;
    let col_scale = FpuF32::from_i32(cols.wrapping_sub(1));
    let row_scale = FpuF32::from_i32(rows.wrapping_sub(1));
    {
        let g = c.object::<FlagGroup>(group);
        g.cols = cols;
        g.rows = rows;
        g.col_span = col_scale.0;
        g.row_span = row_scale.0;
    }

    // mesh = ctx->CreateMesh(cols, rows, 0x60000000); none means done.
    let vt = rd32(c, mgr.wrapping_add(CTX_VTABLE));
    let delta = c.lh(vt.wrapping_add(CTX_SLOT_CREATE_MESH)) as u32;
    let create = rd32(c, vt.wrapping_add(CTX_SLOT_CREATE_MESH + 4));
    let mesh = call_full(
        c,
        create,
        [
            sx(mgr.wrapping_add(delta)),
            sx(cols as u32),
            sx(rows as u32),
            GRID_FLAGS,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.object::<FlagGroup>(group).mesh = mesh as u32;
    if mesh == 0 {
        return Ok(());
    }

    // verts = new("Flag_Verts", 0x20000000) V3[cols * rows].
    let (cols, rows) = c.read_object::<FlagGroup, _>(group, |g| (g.cols, g.rows));
    let count = cols.wrapping_mul(rows);
    let size = count.wrapping_mul(VERTEX_BYTES as i32);
    let verts = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [sx(size as u32), VERTS_NAME, VERTS_POOL_FLAGS, 0, 0, 0, 0, 0],
    )?;
    c.object::<FlagGroup>(group).verts = verts as u32;
    let verts_base = verts as u32;

    // The bilinear fill over the grid: the group's typed rest vertices, the texture coordinates
    // and the colours (alpha 1.0).
    let cells = (cols.max(0) * rows.max(0)) as usize;
    let mut last = (FpuF32::ZERO, FpuF32::ZERO);
    let mut rest = vec![[0u32; 3]; cells];
    let mut uv = vec![[0u32; 2]; cells];
    let mut col = vec![[0u32; 4]; cells];
    let mut index = 0usize;
    for row in 0..rows.max(0) {
        for column in 0..cols.max(0) {
            let fc = FpuF32::from_i32(column).div(col_scale);
            let fr = FpuF32::from_i32(row).div(row_scale);
            let wc = FpuF32::ONE - fc;
            let wr = FpuF32::ONE - fr;
            for k in 0..3u32 {
                let corners = std::array::from_fn(|j| qf(QUAD_POS + 12 * j as u32 + 4 * k));
                rest[index][k as usize] = bilinear(corners, fc, fr, wc, wr).0;
                if k == 2 {
                    last = (wr, corners[1] * fc);
                }
            }
            for k in 0..2u32 {
                let corners = std::array::from_fn(|j| qf(QUAD_UV + 8 * j as u32 + 4 * k));
                uv[index][k as usize] = bilinear(corners, fc, fr, wc, wr).0;
            }
            col[index][0] = FpuF32::ONE.0;
            for k in 1..4u32 {
                let corners = std::array::from_fn(|j| qf(QUAD_COL + 16 * j as u32 + 4 * k));
                col[index][k as usize] = bilinear(corners, fc, fr, wc, wr).0;
            }
            index += 1;
        }
    }
    // The old grid loop's last vertex left `1 - fr` in f12 and `pos1.z * fc` in f13.
    c.f[12] = last.0.0;
    c.f[13] = last.1.0;
    // The allocator's record of the block gives the typed rest array its length. A result
    // nothing tracks (no allocator handed it out) gets the old stores into the block.
    if let Some(a) = c.array::<FlagVerts>(verts_base) {
        a.0 = rest;
    } else {
        for (i, v) in rest.iter().enumerate() {
            let at = verts_base.wrapping_add(VERTEX_BYTES * i as u32);
            wr32(c, at, v[0]);
            wr32(c, at.wrapping_add(4), v[1]);
            wr32(c, at.wrapping_add(8), v[2]);
        }
    }

    // The texture coordinates, the colours and the animated vertices (`GroupComputeVerts`) are
    // lent to the mesh's vertex fill.
    lend(c, MESH_BYTES, |c, arrays| {
        let at = |off: u32| arrays.wrapping_add(off);
        for (i, w) in uv.iter().enumerate() {
            for (k, v) in w.iter().enumerate() {
                wr32(c, at(MESH_UV + 8 * i as u32 + 4 * k as u32), *v);
            }
        }
        for (i, w) in col.iter().enumerate() {
            for (k, v) in w.iter().enumerate() {
                wr32(c, at(MESH_COL + 16 * i as u32 + 4 * k as u32), *v);
            }
        }
        call_full(
            c,
            FLAG_MANAGER_GROUP_COMPUTE_VERTS,
            [group_full, sx(at(MESH_VERTS)), 0, 0, 0, 0, 0, 0],
        )?;
        let mesh = c.read_object::<FlagGroup, _>(group, |g| g.mesh);
        let mesh_vt = rd32(c, mesh.wrapping_add(MESH_VTABLE));
        let delta = c.lh(mesh_vt.wrapping_add(MESH_FILL_SLOT)) as u32;
        let fill = rd32(c, mesh_vt.wrapping_add(MESH_FILL_SLOT + 4));
        call_full(
            c,
            fill,
            [
                sx(mesh.wrapping_add(delta)),
                sx(at(MESH_VERTS)),
                sx(at(MESH_COL)),
                sx(at(MESH_UV)),
                0,
                0,
                0,
                0,
            ],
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
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_flag_manager_group_build_mesh(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_group_build_mesh(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_fence_ctor_3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_ctor_3(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_fence_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_ctor(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        farg(c, 0),
    );
    done_u64(c, ra, r);
}

fn a_fence_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_fence_propagate_to_neighbour(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_propagate_to_neighbour(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_b228,
        a_c_flag_manager_group_build_mesh,
        "cFlagManager_GroupBuildMesh",
    ),
    (0x0034_c8e8, a_fence_ctor_3, "Fence_ctor_3"),
    (0x0034_cab8, a_fence_ctor, "Fence_ctor"),
    (0x0034_cbe8, a_fence_ctor_2, "Fence_ctor_2"),
    (
        0x0034_cc80,
        a_fence_propagate_to_neighbour,
        "Fence_PropagateToNeighbour",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::flagset_3::group_compute_verts;
    use crate::flagstate::{FlagGroup, FlagManager, FlagVerts};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::difftest::Portable as _;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `flagset_4`).
    const GATE: u32 = DATA + 0x2bc0;
    const MAGIC: u32 = 0x5e22_000d;

    /// Group fields the fixtures write.
    const GROUP_WIND_X: u32 = 0x1c;
    const GROUP_WIND_Y: u32 = 0x20;
    const GROUP_ROWS: u32 = 0x68;

    // This module's fixture range: DATA + 0x80000 .. 0x81000.
    const RESULT: u32 = DATA + 0x80000;
    const FENCE: u32 = DATA + 0x80100;
    const BOARD: u32 = DATA + 0x80300;
    const DESC: u32 = DATA + 0x80400;
    const WIND: u32 = DATA + 0x80500;
    const STREAM: u32 = DATA + 0x80600;
    const STREAM_VT: u32 = DATA + 0x80700;
    const OBJ: u32 = DATA + 0x80800;
    const INNER: u32 = DATA + 0x80900;
    const NEIGH_L: u32 = DATA + 0x80a00;
    const NEIGH_R: u32 = DATA + 0x80b00;
    const KICK_OBJ_L: u32 = DATA + 0x80c00;
    const KICK_OBJ_R: u32 = DATA + 0x80d00;
    const OBJ_VT: u32 = DATA + 0x80e00;
    const MESH: u32 = DATA + 0x80f00;
    const RETURN_ZERO_LEAF: u32 = 0x0014_06c0;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $addr:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_world_obj_ctor s11 OVERRIDE_0034FB00 f_0034fb00__generated 0x0034_fb00;
        fake_world_obj_ctor_2 s11 OVERRIDE_0034FB90 f_0034fb90__generated 0x0034_fb90;
        fake_fence_build_mesh s11 OVERRIDE_0034D1E8 f_0034d1e8__generated 0x0034_d1e8;
        fake_fence_add_impulse s11 OVERRIDE_0034D6F0 f_0034d6f0__generated 0x0034_d6f0;
        fake_fence_propagate s11 OVERRIDE_0034CC80 f_0034cc80__generated 0x0034_cc80;
        fake_fence_kick s11 OVERRIDE_0034CDE8 f_0034cde8__generated 0x0034_cde8;
        fake_fence_ctor s11 OVERRIDE_0034CAB8 f_0034cab8__generated 0x0034_cab8;
        fake_mem_alloc s10 OVERRIDE_00317D70 f_00317d70__generated 0x0031_7d70;
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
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

    // --- Fence_ctor_3. ------------------------------------------------------------------------
    // Branches: mesh present (transformed static axis normalized then dotted with wind->dir,
    // scaled by |wind->strength|) vs mesh absent (wind->axis dotted with wind->dir, scaled by
    // 0.001f * |wind->strength|); left neighbour present/absent and right neighbour
    // present/absent; unaligned descriptor pointers (0..7) copied through ldl/ldr and sdl/sdr;
    // high bits in a0..a3/t0; edge/random VU vector lanes and gp scale floats; both
    // PropagateToNeighbour calls carry flag 1 (left) and 0 (right).

    pair!(
        old_fence_ctor_3,
        new_fence_ctor_3,
        ssx3_ee::s11::f_0034c8e8__generated,
        a_fence_ctor_3
    );

    #[test]
    fn fence_ctor_3_boundary() {
        fakes::boundary(old_fence_ctor_3, new_fence_ctor_3, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_c8e8);
            let fence = FENCE;
            let board = BOARD;
            let wind = WIND;
            fill(c, &mut r, fence, 0x120 / 4);
            fill(c, &mut r, board, 0x90 / 4);
            fill(c, &mut r, wind, 0x40 / 4);
            put32(c, fence + FENCE_INSTANCE, board);
            put32(c, fence + FENCE_MESH, if seed % 3 == 0 { 0 } else { MESH });
            let desc = DESC + (seed % 8);
            for i in 0..16u32 {
                let b = (r.next_u32() & 0xff) as u8;
                c.bus.write8(desc.wrapping_add(i), b);
            }
            for k in 0..4u32 {
                put32(
                    c,
                    wind + 0x10 + 4 * k,
                    if seed % 11 == 0 {
                        r.next_u32()
                    } else {
                        r.edge_f32()
                    },
                );
                put32(
                    c,
                    wind + 0x20 + 4 * k,
                    if seed % 13 == 0 {
                        r.next_u32()
                    } else {
                        r.edge_f32()
                    },
                );
            }
            put32(c, wind + 0x30, r.edge_f32());
            for k in 0..16u32 {
                put32(
                    c,
                    board + 0x10 + 4 * k,
                    if (seed + k) % 5 == 0 {
                        r.next_u32()
                    } else {
                        r.edge_f32()
                    },
                );
            }
            for k in 0..4u32 {
                put32(
                    c,
                    AXIS_VECTOR + 4 * k,
                    if (seed + k) % 7 == 0 {
                        r.next_u32()
                    } else {
                        r.edge_f32()
                    },
                );
            }
            put32(
                c,
                GAME_GP.wrapping_sub(GP_CTOR_MESH_SCALE),
                if seed % 4 == 0 {
                    0.001f32.to_bits()
                } else {
                    r.edge_f32()
                },
            );
            put32(
                c,
                GAME_GP.wrapping_sub(GP_CTOR_AXIS_SCALE),
                if seed % 3 == 0 {
                    0.001f32.to_bits()
                } else {
                    r.edge_f32()
                },
            );
            let left = if seed % 4 == 0 {
                0
            } else {
                0x8000_0000 | NEIGH_L
            };
            let right = if seed % 5 == 0 {
                0
            } else {
                0x7fff_0000 | (NEIGH_R & 0xffff)
            };
            put32(c, fence + FENCE_LEFT_NEIGHBOUR, left);
            put32(c, fence + FENCE_RIGHT_NEIGHBOUR, right);
            c.g[A0][0] = high_bits(&mut r, seed) | fence as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = high_bits(&mut r, seed / 2) | desc as u64;
            c.g[T0][0] = high_bits(&mut r, seed / 3) | wind as u64;
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- Fence_ctor. --------------------------------------------------------------------------
    // Branches: the WorldObj_ctor call (forwarding a1 and the object pointer), the 16-byte
    // descriptor copy from an unaligned pointer (offsets 0..7), the Fence_BuildMesh and
    // Fence_AddImpulse calls (the incoming f12 force is restored after the constructors), the
    // two neighbour timers set to 4, and the whole incoming self returned.

    pair!(
        old_fence_ctor,
        new_fence_ctor,
        ssx3_ee::s11::f_0034cab8__generated,
        a_fence_ctor
    );

    #[test]
    fn fence_ctor_boundary() {
        fakes::boundary(old_fence_ctor, new_fence_ctor, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_cab8);
            let fence = FENCE;
            fill(c, &mut r, fence, 0x120 / 4);
            let desc = DESC + (seed % 8);
            for i in 0..16u32 {
                let b = (r.next_u32() & 0xff) as u8;
                c.bus.write8(desc.wrapping_add(i), b);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | fence as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = high_bits(&mut r, seed / 2) | desc as u64;
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- Fence_ctor_2. ------------------------------------------------------------------------
    // Branches: the WorldObj_ctor_2 call forwards all four incoming lanes (whole 64-bit a1..a3);
    // the sixteen-step empty loop; the stream's virtual read slot with signed deltas (0, +4,
    // -4, 0x7ffc, i16::MIN, random aligned) receives `a1 = self+0x1c` and `a2 = 0x24`; the
    // Fence_BuildMesh call; the whole incoming self returned.

    pair!(
        old_fence_ctor_2,
        new_fence_ctor_2,
        ssx3_ee::s11::f_0034cbe8__generated,
        a_fence_ctor_2
    );

    #[test]
    fn fence_ctor_2_boundary() {
        fakes::boundary(old_fence_ctor_2, new_fence_ctor_2, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_cbe8);
            let fence = FENCE;
            let stream = STREAM;
            let vt = STREAM_VT;
            fill(c, &mut r, fence, 0x120 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x80 / 4);
            put32(c, stream, vt);
            put16(c, vt + STREAM_READ_SLOT, delta_for(seed, &mut r) as u16);
            put32(
                c,
                vt + STREAM_READ_SLOT + 4,
                if seed % 3 == 0 {
                    fakes::FAKE
                } else {
                    fakes::FAKE + 0x10
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | fence as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- Fence_PropagateToNeighbour. ----------------------------------------------------------
    // Branches: mesh null (early return) / mesh present; obj null / non-null; the field-0x34 sign
    // selecting gp-0x2ad0 vs gp-0x2acc; child null -> threshold fail / allocate + Fence_ctor;
    // child non-null -> isA(9) zero (real return-0 leaf 0x1406c0) / nonzero, threshold fail /
    // pass, flag whole-word zero vs high-half nonzero, left/right neighbour null, child pointer
    // null, and Fence_KickFromNeighbour with the sign-extended child pointer and the whole flag
    // word. The force in f12 is compared on each KickFromNeighbour and Fence_ctor call.

    pair_void!(
        old_fence_propagate,
        new_fence_propagate,
        ssx3_ee::s11::f_0034cc80__generated,
        a_fence_propagate_to_neighbour
    );

    #[test]
    fn fence_propagate_to_neighbour_boundary() {
        fakes::boundary(old_fence_propagate, new_fence_propagate, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_cc80);
            let fence = FENCE;
            fill(c, &mut r, fence, 0x120 / 4);
            fill(c, &mut r, OBJ, 0x40 / 4);
            fill(c, &mut r, INNER, 0x40 / 4);
            fill(c, &mut r, NEIGH_L, 0x20 / 4);
            fill(c, &mut r, NEIGH_R, 0x20 / 4);
            fill(c, &mut r, KICK_OBJ_L, 0x20 / 4);
            fill(c, &mut r, KICK_OBJ_R, 0x20 / 4);
            fill(c, &mut r, OBJ_VT, 0x80 / 4);
            put32(c, GAME_GP.wrapping_sub(GP_PROPAGATE_UP), 0.4f32.to_bits());
            put32(
                c,
                GAME_GP.wrapping_sub(GP_PROPAGATE_DOWN),
                (-0.4f32).to_bits(),
            );
            let case = seed % 16;
            let mesh_present = case != 0;
            let obj_zero = case == 1;
            let inner_zero = matches!(case, 2 | 3 | 4);
            put32(c, fence + FENCE_MESH, if mesh_present { MESH } else { 0 });
            let (f30, f34) = match case {
                2 | 6 => (0.5f32.to_bits(), 0.0f32.to_bits()),
                3 => (1.0f32.to_bits(), (-0.5f32).to_bits()),
                4 => ((-1.0f32).to_bits(), 0.0f32.to_bits()),
                5 => (1.0f32.to_bits(), 0.0f32.to_bits()),
                7 | 8 => (1.0f32.to_bits(), 0.0f32.to_bits()),
                9 | 13 => (1.0f32.to_bits(), (-0.5f32).to_bits()),
                10 | 11 => ((-1.0f32).to_bits(), (-0.5f32).to_bits()),
                12 => ((-1.0f32).to_bits(), 0.0f32.to_bits()),
                _ => (r.edge_f32(), r.edge_f32()),
            };
            put32(c, fence + FENCE_AMPLITUDE, f30);
            put32(c, fence + FENCE_VELOCITY, f34);
            put32(c, OBJ + OBJ_CHILD_PTR, if inner_zero { 0 } else { INNER });
            if !inner_zero {
                put32(c, INNER + OBJ_CHILD_PTR, OBJ_VT);
                put16(c, OBJ_VT + OBJ_IS_A_SLOT, delta_for(seed, &mut r) as u16);
                let target = if case == 5 {
                    RETURN_ZERO_LEAF
                } else if case == 14 {
                    fakes::FAKE + 0x10
                } else {
                    fakes::FAKE
                };
                put32(c, OBJ_VT + OBJ_IS_A_SLOT + 4, target);
            }
            let flag = match case {
                4 | 10 => 0xdead_beef_0000_0000u64,
                11 => 0x0000_0001_0000_0000u64,
                12 => 0x0000_0001_0000_0001u64,
                _ => 0u64,
            };
            // Neighbour pointers/paths: cases 7..9 exercise the zero-flag (right) path,
            // 10..12 the nonzero-flag (left) path; cases 13/14/15 vary p/q.
            let (left, right) = match case {
                7 | 10 => (0u32, 0u32),
                8 => (0, NEIGH_R),
                9 | 13 | 15 => (0, NEIGH_R),
                11 => (NEIGH_L, 0),
                12 | 14 => (NEIGH_L, 0),
                _ => (NEIGH_L, NEIGH_R),
            };
            put32(c, fence + FENCE_LEFT_NEIGHBOUR, left);
            put32(c, fence + FENCE_RIGHT_NEIGHBOUR, right);
            if !inner_zero {
                put32(
                    c,
                    NEIGH_L + OBJ_CHILD_PTR,
                    if case == 11 { 0 } else { KICK_OBJ_L },
                );
                put32(
                    c,
                    NEIGH_R + OBJ_CHILD_PTR,
                    if case == 8 { 0 } else { KICK_OBJ_R },
                );
            } else {
                put32(c, NEIGH_L + OBJ_CHILD_PTR, KICK_OBJ_L);
                put32(c, NEIGH_R + OBJ_CHILD_PTR, KICK_OBJ_R);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | fence as u64;
            c.g[A1][0] = if obj_zero {
                0
            } else {
                high_bits(&mut r, seed / 2) | OBJ as u64
            };
            c.g[A2][0] = flag;
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- n47: cFlagManager_GroupBuildMesh. -----------------------------------------------------

    /// Second gate for the real-address fakes of the group mesh builder.
    const GATE2: u32 = DATA + 0x2bc8;
    const MAGIC2: u32 = 0x5e47_0004;
    const G_CFG: u32 = DATA + 0x81800;
    const G_CFG_RAND_N: u32 = G_CFG;
    const G_CFG_NEW_RET: u32 = G_CFG + 0x08;
    const G_CFG_MESH: u32 = G_CFG + 0x10;
    /// The flag manager `World_GetFlagManager` answers for the rest-grid fixtures, and the
    /// switch that leaves the fake allocation unnoted.
    const G_CFG_WIND_MANAGER: u32 = G_CFG + 0x18;
    const G_CFG_NEW_UNTRACKED: u32 = G_CFG + 0x20;
    /// The grid's cell count (`cols * rows`, from the `CreateMesh` arguments): how many entries
    /// of each lent array the fill fake copies out.
    const G_CFG_CELLS: u32 = G_CFG + 0x28;
    const G_JOURNAL: u32 = DATA + 0x81900;
    const G_GROUP: u32 = DATA + 0x81000;
    const G_ITEM: u32 = DATA + 0x81400;
    const G_CTX: u32 = DATA + 0x82000;
    /// An untracked rest grid, the flag manager and the animated vertices of the rest-grid
    /// fixtures.
    const G_PLAIN: u32 = DATA + 0x82800;
    const G_MANAGER: u32 = DATA + 0x83000;
    const G_OUT: u32 = DATA + 0x87800;
    const G_CVT: u32 = DATA + 0x84000;
    const G_MESH: u32 = DATA + 0x84400;
    const G_MVT: u32 = DATA + 0x84500;
    const G_HEAP: u32 = DATA + 0x85000;
    const G_LOG: u32 = DATA + 0x86000;
    /// Real function addresses standing in for the `CreateMesh` and mesh vertex-fill slots.
    const CREATE_FN: u32 = 0x0034_e348;
    const FILL_FN: u32 = 0x0034_c2e0;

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

    /// A journaled register: a pointer into the stack window below the fixture's `sp` (the two
    /// sides lay their lent buffers out differently there) is one token, as in the call log.
    fn stack_token(v: u64) -> u64 {
        let sp = crate::difftest::SP;
        crate::difftest::vectors::value_or_stack(v, &(sp.wrapping_sub(0x4000)..sp))
    }

    fn journal2(c: &mut Cpu, slot: u32, vals: [u64; 4]) {
        for (i, v) in vals.into_iter().enumerate() {
            c.bus
                .write64(G_JOURNAL + 0x20 * slot + 8 * i as u32, stack_token(v));
        }
    }

    gated2!(fake_rand s10 f_003177f0__generated |c| {
        let n = c.bus.read32(G_CFG_RAND_N);
        c.bus.write32(G_CFG_RAND_N, n + 1);
        c.g[V0][0] = fakes::mix(0x5e47_0000 ^ n as u64);
        c.pc = c.g[RA][0] as u32;
    });

    gated2!(fake_new_named s10 f_00317e30__generated |c| {
        journal2(c, 0, [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        let v = c.bus.read64(G_CFG_NEW_RET);
        // As the allocator does: a block it hands out is noted, so a typed array in it
        // learns its length from the allocation (not when `G_CFG_NEW_UNTRACKED` is set).
        if v != 0 && c.bus.read32(G_CFG_NEW_UNTRACKED) == 0 {
            c.note_block(v as u32, c.g[A0][0] as u32);
        }
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    });

    gated2!(fake_world_wind s09 f_002d1cb0__generated |c| {
        c.g[V0][0] = c.bus.read64(G_CFG_WIND_MANAGER);
        c.pc = c.g[RA][0] as u32;
    });

    gated2!(fake_compute_verts s11 f_0034bca0__generated |c| {
        journal2(c, 1, [c.g[A0][0], c.g[A1][0], 0, 0]);
        // Fifty animated vertices of known words, so the fill fake logs no stale stack bytes.
        let verts = c.g[A1][0] as u32;
        for i in 0..(50 * VERTEX_BYTES / 4) {
            c.bus
                .write32(verts.wrapping_add(4 * i), fakes::mix(0x5e47_1000 ^ i as u64) as u32);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    gated2!(fake_create_mesh s11 f_0034e348__generated |c| {
        journal2(c, 2, [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        let cells = (c.g[A1][0] as u32).wrapping_mul(c.g[A2][0] as u32);
        c.bus.write32(G_CFG_CELLS, cells);
        let v = c.bus.read64(G_CFG_MESH);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    });

    gated2!(fake_fill s11 f_0034c2e0__generated |c| {
        journal2(c, 3, [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        // The grid's entries of verts (a1, 12 bytes each), col (a2, 16 bytes) and uv (a3, 8
        // bytes), copied out of the stack window (the entries past the grid are stale words).
        let cells = c.bus.read32(G_CFG_CELLS).min(50);
        for (src, dst, len) in [
            (c.g[A1][0] as u32, G_LOG, 12 * cells),
            (c.g[A2][0] as u32, G_LOG + 0x400, 16 * cells),
            (c.g[A3][0] as u32, G_LOG + 0x800, 8 * cells),
        ] {
            for i in 0..len {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
            }
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    fn arm2(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003177F0),
                fake_rand,
                prev_cell(fake_rand),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1CB0),
                fake_world_wind,
                prev_cell(fake_world_wind),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_new_named,
                prev_cell(fake_new_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034BCA0),
                fake_compute_verts,
                prev_cell(fake_compute_verts),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034E348),
                fake_create_mesh,
                prev_cell(fake_create_mesh),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034C2E0),
                fake_fill,
                prev_cell(fake_fill),
            );
        });
        c.bus.write32(GATE2, MAGIC2);
    }

    fn old_group_build_mesh(c: &mut Cpu) {
        ssx3_ee::s11::f_0034b228__generated(c);
    }

    fn new_group_build_mesh(c: &mut Cpu) {
        a_c_flag_manager_group_build_mesh(c);
    }

    // --- cFlagManager_GroupBuildMesh. ----------------------------------------------------------
    // Branches: wind amounts (0, 0.005, 0.01, 0.5, random) in both lanes (calm 8x2: both below
    // the 0.01 threshold; 8x5 otherwise, including only X or only Y calm); CreateMesh answering
    // 0 (stops after storing the null mesh: no vertex allocation, grid or fill) and a mesh; the
    // four rand calls (whole v0 masked to 23 bits) into the phases; the scroll cleared; the quad
    // arrays pre-filled in the stack window as GetQuad would have written them (edge and random
    // floats), so the bilinear positions (heap array, RAM), uv/col/animated-vertex arrays (the
    // grid's entries copied out of the stack window by the fill fake; the compute fake writes
    // known vertices) are compared; the compute-verts call with the whole
    // group pointer and the fill call with the mesh delta; signed deltas; high bits in both
    // incoming pointers (the item is forwarded whole to GetQuad).

    #[test]
    fn c_flag_manager_group_build_mesh_boundary() {
        fakes::boundary(
            old_group_build_mesh,
            new_group_build_mesh,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_b228);
                arm2(c);
                fill(c, &mut r, G_GROUP, 0x100 / 4);
                fill(c, &mut r, G_HEAP, 0x400 / 4);
                put32(c, GAME_GP + GP_RENDER_CTX, G_CTX);
                put32(c, G_CTX + CTX_VTABLE, G_CVT);
                put16(c, G_CVT + CTX_SLOT_GET_QUAD, delta_for(seed, &mut r) as u16);
                put32(c, G_CVT + CTX_SLOT_GET_QUAD + 4, fakes::FAKE);
                put16(
                    c,
                    G_CVT + CTX_SLOT_CREATE_MESH,
                    delta_for(seed / 2, &mut r) as u16,
                );
                put32(c, G_CVT + CTX_SLOT_CREATE_MESH + 4, CREATE_FN);
                put32(c, G_MESH + MESH_VTABLE, G_MVT);
                put16(
                    c,
                    G_MVT + MESH_FILL_SLOT,
                    delta_for(seed / 3, &mut r) as u16,
                );
                put32(c, G_MVT + MESH_FILL_SLOT + 4, FILL_FN);
                c.bus
                    .write64(G_CFG_MESH, if seed % 7 == 3 { 0 } else { sx(G_MESH) });
                c.bus.write64(G_CFG_NEW_RET, sx(G_HEAP));
                put32(c, GAME_GP - GP_CALM_WIND, 0.01f32.to_bits());
                let wind = |k: u32, r: &mut Rng| match k % 5 {
                    0 => 0.0f32.to_bits(),
                    1 => 0.005f32.to_bits(),
                    2 => 0.01f32.to_bits(),
                    3 => 0.5f32.to_bits(),
                    _ => r.edge_f32(),
                };
                let wx = wind(seed / 5, &mut r);
                let wy = wind(seed / 25 + seed, &mut r);
                put32(c, G_GROUP + GROUP_WIND_X, wx);
                put32(c, G_GROUP + GROUP_WIND_Y, wy);

                // What GetQuad would have written: quv[4], qcol[4], pos[4] (0x90 bytes), at the
                // old body's frame (`sp - 0x900`) and in the quad the typed side lends
                // (`sp - QUAD_BYTES`, aligned).
                let sp = c.g[SP][0] as u32;
                let frame = sp.wrapping_sub(0x900);
                let lent = sp.wrapping_sub(QUAD_BYTES) & !0xf;
                for i in 0..QUAD_BYTES / 4 {
                    let v = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(200.0)
                    };
                    put32(c, frame + 4 * i, v);
                    put32(c, lent + 4 * i, v);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | G_GROUP as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | G_ITEM as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    /// A machine with the mesh builder's fakes armed, a context whose `GetQuad` and
    /// `CreateMesh` are fakes, a mesh to create and `G_HEAP` for the vertex array.
    fn build_fixture() -> Box<Cpu> {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0034_b228);
        arm2(&mut c);
        put32(&mut c, GAME_GP + GP_RENDER_CTX, G_CTX);
        put32(&mut c, G_CTX + CTX_VTABLE, G_CVT);
        put16(&mut c, G_CVT + CTX_SLOT_GET_QUAD, 0);
        put32(&mut c, G_CVT + CTX_SLOT_GET_QUAD + 4, fakes::FAKE);
        put16(&mut c, G_CVT + CTX_SLOT_CREATE_MESH, 0);
        put32(&mut c, G_CVT + CTX_SLOT_CREATE_MESH + 4, CREATE_FN);
        put32(&mut c, G_MESH + MESH_VTABLE, G_MVT);
        put16(&mut c, G_MVT + MESH_FILL_SLOT, 0);
        put32(&mut c, G_MVT + MESH_FILL_SLOT + 4, FILL_FN);
        c.bus.write64(G_CFG_MESH, sx(G_MESH));
        c.bus.write64(G_CFG_NEW_RET, sx(G_HEAP));
        put32(&mut c, GAME_GP - GP_CALM_WIND, 0.01f32.to_bits());
        write_build_quad(&mut c);
        c
    }

    /// The quad `GetQuad` fills (the fake writes nothing), where the typed side lends it:
    /// positions, texture coordinates and colours. Written before every build: the vertex
    /// block an earlier build lent overlaps it.
    fn write_build_quad(c: &mut Cpu) {
        let lent = (c.g[SP][0] as u32).wrapping_sub(QUAD_BYTES) & !0xf;
        for i in 0..QUAD_BYTES / 4 {
            put32(c, lent + 4 * i, (3.0 + i as f32).to_bits());
        }
    }

    /// Run the typed `GroupBuildMesh` on `G_GROUP`: the calls of an earlier build leave other
    /// arguments in the registers.
    fn build_again(c: &mut Cpu) {
        write_build_quad(c);
        c.g[A0][0] = G_GROUP as u64;
        c.g[A1][0] = G_ITEM as u64;
        new_group_build_mesh(c);
    }

    /// `GroupBuildMesh` builds from a live group whose block holds other bytes: the calm
    /// live amplitudes give an 8x2 grid, where the block's windy ones would give 8x5.
    #[test]
    fn group_build_mesh_reads_the_live_group() {
        let mut c = build_fixture();
        {
            let g = c.object::<FlagGroup>(G_GROUP);
            g.amps = [0, 0, 0, 0];
        }
        put32(&mut c, G_GROUP + GROUP_WIND_X, 0.5f32.to_bits());
        put32(&mut c, G_GROUP + GROUP_WIND_Y, 0.5f32.to_bits());
        build_again(&mut c);
        assert_eq!(
            c.read_object::<FlagGroup, _>(G_GROUP, |g| (g.cols, g.rows, g.mesh, g.verts)),
            (8, 2, G_MESH, G_HEAP)
        );
        // The rest grid is the typed array, its length from the allocation.
        assert_eq!(
            c.live_array::<FlagVerts>(G_HEAP).map(|a| a.0.len()),
            Some(16)
        );
        assert_eq!(c.bus.read64(G_JOURNAL), 192, "8x2 vertices were allocated");
        c.flush_objects();
        assert_eq!(c.bus.read32(G_GROUP + GROUP_ROWS), 2);
    }

    /// `GroupBuildMesh` leaves the rest grid to the allocator: the typed array exists because
    /// the allocation was noted, with the allocation's length (16 vertices for the calm 8x2
    /// grid, 40 for the windy 8x5 one), and a freed address starts a new array. An allocation
    /// nothing tracks gets the old stores into the block.
    #[test]
    fn group_build_mesh_leaves_the_rest_grid_to_the_allocator() {
        let mut c = build_fixture();
        c.object::<FlagGroup>(G_GROUP).amps = [0; 4];
        build_again(&mut c);
        let calm = c.live_array::<FlagVerts>(G_HEAP).unwrap().0.clone();
        assert_eq!(calm.len(), 16);
        assert_eq!(c.block_len(G_HEAP), Some(192));
        c.free_block(G_HEAP);
        assert!(
            c.live_array::<FlagVerts>(G_HEAP).is_none(),
            "the free ends the array"
        );

        c.object::<FlagGroup>(G_GROUP).amps = [0.5f32.to_bits(); 4];
        build_again(&mut c);
        let windy = c.live_array::<FlagVerts>(G_HEAP).unwrap().0.clone();
        assert_eq!(windy.len(), 40);
        assert_eq!(c.block_len(G_HEAP), Some(480));
        assert_ne!(
            &windy[..16],
            &calm[..],
            "the reused address holds the 8x5 grid"
        );

        // Untracked: no typed array; the grid goes into the block as before.
        c.free_block(G_HEAP);
        put32(&mut c, G_CFG_NEW_UNTRACKED, 1);
        c.object::<FlagGroup>(G_GROUP).amps = [0; 4];
        build_again(&mut c);
        assert!(c.live_array::<FlagVerts>(G_HEAP).is_none());
        let stored: Vec<u8> = calm
            .iter()
            .flat_map(|v| v.iter().flat_map(|w| w.to_le_bytes()))
            .collect();
        assert_eq!(c.bus.read_bytes(G_HEAP, stored.len()), stored);
    }

    /// A machine for the rest-grid fixtures: the wave table and the `.lit4` constants
    /// `GroupComputeVerts` reads, and a live flag manager whose gust strength is `wind`
    /// while its block says 0.
    fn rest_grid_machine(wind: u32) -> Box<Cpu> {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0034_b228);
        arm2(&mut c);
        for i in 0..0x200u32 {
            let v = (i as f32 * 0.0123).psin();
            c.bus.write32(0x0050_4fb8 + 4 * i, v.to_bits());
        }
        let f = |x: f32| x.to_bits();
        for (off, v) in [
            (0x2afcu32, f(-6.2832)),
            (0x2af8, f(6.2832)),
            (0x2af4, f(81.4873)),
            (0x2af0, f(0.01)),
            (0x2aec, f(6.2832)),
            (0x2ae8, f(81.4873)),
        ] {
            put32(&mut c, GAME_GP.wrapping_sub(off), v);
        }
        c.object::<FlagManager>(G_MANAGER).wind = wind;
        put32(&mut c, G_MANAGER + 0x10, 0);
        c.bus.write64(G_CFG_WIND_MANAGER, sx(G_MANAGER) as u64);
        c
    }

    /// The typed group `GroupComputeVerts` animates: a pinned, not mirrored 8-column cloth
    /// with `rows` rows whose rest vertices are at `verts`.
    fn cloth_group(c: &mut Cpu, rows: i32, verts: u32) {
        let f = |x: f32| x.to_bits();
        let g = c.object::<FlagGroup>(G_GROUP);
        g.pinned = 1;
        g.amps = [f(0.2), f(0.15), f(0.05), f(0.04)];
        g.freq = [f(1.5), f(2.5)];
        g.ripple_freq = [f(3.0), f(4.0)];
        g.shape_calm = [f(0.1), f(0.2), f(0.3)];
        g.shape_wind = [f(-0.1), f(-0.2), f(0.4)];
        g.wind_blend = f(0.5);
        g.cols = 8;
        g.rows = rows;
        g.col_span = f(7.0);
        g.row_span = f((rows - 1) as f32);
        g.verts = verts;
        g.phases = [f(0.1), f(0.2), f(0.3), f(0.4)];
    }

    /// A rest grid of `8 * rows` vertices; every vertex depends on the grid's `rows` and `tag`.
    fn rest_grid(rows: u32, tag: u32) -> Vec<[u32; 3]> {
        let f = |x: f32| x.to_bits();
        (0..rows)
            .flat_map(|row| {
                (0..8u32).map(move |col| {
                    [
                        f(col as f32 + 0.5 * rows as f32),
                        f(row as f32 - 0.25 * tag as f32),
                        f(10.0 * tag as f32 + rows as f32 + 0.125 * col as f32 * row as f32),
                    ]
                })
            })
            .collect()
    }

    fn write_grid(c: &mut Cpu, at: u32, grid: &[[u32; 3]]) {
        for (i, v) in grid.iter().enumerate() {
            for k in 0..3 {
                c.bus.write32(at + 12 * i as u32 + 4 * k, v[k as usize]);
            }
        }
    }

    /// What `GroupComputeVerts` writes for a cloth whose rest grid sits in an untracked block.
    fn animated_vertices(rows: u32, grid: &[[u32; 3]], wind: u32) -> Vec<u8> {
        let mut c = rest_grid_machine(wind);
        write_grid(&mut c, G_PLAIN, grid);
        cloth_group(&mut c, rows as i32, G_PLAIN);
        for i in 0..8 * 5 * 3 {
            c.bus.write32(G_OUT + 4 * i, 0xdead_beef);
        }
        group_compute_verts(&mut c, G_GROUP, G_OUT).unwrap();
        c.bus.read_bytes(G_OUT, 12 * 8 * rows as usize)
    }

    /// The rest grid `GroupComputeVerts` animates is the typed array where one is live, not
    /// the block under it (an 8x2 grid over an 8x5 one, and the other way round), and the gust
    /// strength is the live manager's; a freed address starts a new array when it is reused.
    #[test]
    fn compute_verts_reads_the_live_rest_grid() {
        let (calm, windy) = (rest_grid(2, 1), rest_grid(5, 2));
        let gust = 0.75f32.to_bits();
        let expected = [
            animated_vertices(2, &calm, gust),
            animated_vertices(5, &windy, gust),
        ];
        // The other grid under the same cloth, or the other gust strength, gives other vertices.
        assert_ne!(animated_vertices(2, &windy[..16], gust), expected[0]);
        assert_ne!(
            animated_vertices(5, &calm, gust)[..12 * 8],
            expected[1][..12 * 8]
        );
        assert_ne!(animated_vertices(2, &calm, 0), expected[0]);

        for (rows, mine, other, want) in [
            (2u32, &calm, &windy, &expected[0]),
            (5, &windy, &calm, &expected[1]),
        ] {
            let mut c = rest_grid_machine(gust);
            c.note_block(G_HEAP, 12 * 8 * rows);
            write_grid(&mut c, G_HEAP, other);
            c.array::<FlagVerts>(G_HEAP).unwrap().0 = mine.clone();
            cloth_group(&mut c, rows as i32, G_HEAP);
            group_compute_verts(&mut c, G_GROUP, G_OUT).unwrap();
            assert_eq!(c.bus.read_bytes(G_OUT, want.len()), *want);
            // The free writes the array back and ends it: the block holds the typed grid.
            c.free_block(G_HEAP);
            assert!(c.live_array::<FlagVerts>(G_HEAP).is_none());
            let typed: Vec<u8> = mine
                .iter()
                .flat_map(|v| v.iter().flat_map(|w| w.to_le_bytes()))
                .collect();
            assert_eq!(c.bus.read_bytes(G_HEAP, typed.len()), typed);
        }

        // The allocator hands the freed address out again, for the other grid.
        let mut c = rest_grid_machine(gust);
        c.note_block(G_HEAP, 12 * 8 * 2);
        c.array::<FlagVerts>(G_HEAP).unwrap().0 = calm.clone();
        c.free_block(G_HEAP);
        c.note_block(G_HEAP, 12 * 8 * 5);
        write_grid(&mut c, G_HEAP, &windy);
        cloth_group(&mut c, 5, G_HEAP);
        group_compute_verts(&mut c, G_GROUP, G_OUT).unwrap();
        assert_eq!(c.bus.read_bytes(G_OUT, expected[1].len()), expected[1]);
        assert!(
            c.live_array::<FlagVerts>(G_HEAP).is_none(),
            "the reader took the block without adopting it"
        );
    }
}
