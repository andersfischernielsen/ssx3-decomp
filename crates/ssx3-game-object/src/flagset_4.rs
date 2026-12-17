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
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back / passed on by the caller; the old register-level body stays in `ssx3-game`):
//!
//! - `cFlagManager_GroupBuildMesh` (0x0034_b228): the manager's virtual `GetQuad` call (slot 97
//!   at `vt+0x308`/`0x30c`) receives `a3 = frame+0x60` (positions), `t0 = frame` (texture
//!   coordinates) and `t1 = frame+0x20` (colours) and writes the `0x90` bytes of arrays at
//!   `frame+0..frame+0x90`; the body reads those arrays back to bilinearly interpolate the
//!   rest positions (written to the heap `self->verts`), the `50 x 8`-byte uv array at
//!   `frame+0x90..frame+0x220` and the `50 x 16`-byte colour array at `frame+0x220..frame+0x540`.
//!   `cFlagManager_GroupComputeVerts` (0x0034_bca0) then writes the `50 x 12`-byte animated
//!   vertex array at `frame+0x600..frame+0x858` (just below the saved `ra` at `frame+0x860`), and
//!   the mesh's virtual vertex-fill call (slot 6 at `mesh->vt` + `0x30`/`0x34`) receives
//!   `verts = frame+0x600` in `a1`, `col = frame+0x220` in `a2` and `uv = frame+0x90` in `a3`.
//!   Frontier: the 0x90-byte callee-written `GetQuad` arrays at `frame+0..frame+0x90` and the
//!   0x258-byte `GroupComputeVerts`-written vertex buffer at `frame+0x600..frame+0x858` (with the
//!   typed-filled colour/uv arrays that are passed alongside it to the mesh setter).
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
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{vu0_scratch, FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `flagset_4`).
    const GATE: u32 = DATA + 0x2bc0;
    const MAGIC: u32 = 0x5e22_000d;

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
}
