//! `instancenode` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-instancenode-1`): the instance-node tree helpers, the mesh-matrix builder,
//! the bound-box query and the small script tail wrappers.
//!
//! `tInstanceRecord` (`0x0c` active node, `0x10` transform, `0x60`/`0x6c` bounds, `0x80` model,
//! `0x84` scale), `tModelRecord` (`+4` mesh count, `+8` hierarchy), `tMeshHeirarchyRecord`
//! (`0x10` bytes: parent, mesh, anim, matrix) and `cInstanceNode` (`0x0c` v-table, `0x18`
//! record) stay in guest RAM at their real addresses and layouts, reached through the named
//! offsets below. Calls to every other function stay `call_full` calls by address (whole 64-bit
//! argument lanes, whole `v0`) so the call logs match the generated twins'. Object v-table
//! methods use the slot's signed halfword `this` adjustment and whole `v0`.
//!
//! Floats: the translation-row scaling is FPU `mul_s` and the bound-box distance uses FPU
//! `mul_s`/`c.lt.s`/`sqrt.s` semantics; matrix products, VU subtractions, dot products and
//! accumulations keep the VU0 `mula`/`madda`/`madda`/`madd` order through `VuF32`/`FpuF32`
//! (`ps2f`). The old VU0 scratch state left by the matrix bodies is published at the points the
//! old bodies wrote it (`vu0_scratch`): `Instance_GetNodeMatrix` leaves VF1..VF4 for a matrix
//! copy or VF1..VF15 and ACC after its multiplies; `WorldObj_GetBoundBox` leaves VF3/VF4/VF5,
//! VF6.x and ACC.x; `WorldObj_BuildMatrices` leaves VF1..VF15 and ACC after each bone. Q, I and
//! the other VU registers are never written. The VU0 MAC/status flags, the FPU scratch registers
//! (`f0`..`f4`; the bound box still sets the compare's FCC bit) and the old stack frames are not
//! reproduced on purpose.
//!
//! Typed state (area `ob`, list O4-4): `WorldObj_GetBoundBox` writes and reads the box it is
//! handed through `with_box`/`read_box` (a `tBoundBox` part keyed at its address when one lives
//! there, else the caller's guest bytes); its loop's event back-edge is gone (native code charges
//! no cycles).
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers; the stale
//! argument registers for callees that ignore them (v-table methods other than `this`/index,
//! the allocator and script hooks); `Instance_GetNodeMatrix`'s void leftover `v0` (its stack
//! pointer on the mesh path; its return value is not an output); `getBoundBox`'s final `v0`
//! compare result is explicitly returned as zero. Kernel services: none. No function is held
//! out of `TYPED`.

use crate::abi::set_fcc;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32, floats, lanes, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::obj_node::{node_instance, read_box, with_box};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cMemMan_alloc(size, tag, flags, d)`.
const CMEM_ALLOC: u32 = 0x0031_7d70;
/// `cDeadNode::cDeadNode(mem, inst)`.
const DEAD_NODE_CTOR: u32 = 0x0035_06d8;
/// `WScriptMan_ObjTriggerHook(obj, a, b)`.
const WSCRIPT_OBJ_TRIGGER_HOOK: u32 = 0x002d_19b8;
/// `WScriptMan_RunObjScript0Hook(inst)`.
const WSCRIPT_RUN_OBJ_SCRIPT0_HOOK: u32 = 0x002d_1a78;
/// `WScriptMan_TryRunObjScript3(obj)`.
const WSCRIPT_RUN_OBJ_SCRIPT3_HOOK: u32 = 0x002d_1a30;

// --- Guest layouts. ----------------------------------------------------------------------------

/// `tInstanceRecord`: the active node (`m_pActiveNode`), the transform and bound box, the model
/// and the scale.
const RECORD_ACTIVE_NODE: u32 = 0x0c;
const RECORD_TRANSFORM: u32 = 0x10;
const RECORD_CENTRE: u32 = 0x40;
const RECORD_MIN: u32 = 0x60;
const RECORD_MAX: u32 = 0x6c;
const RECORD_MODEL: u32 = 0x80;
const RECORD_SCALE: u32 = 0x84;

/// `tModelRecord`: the mesh count and hierarchy pointer, and a hierarchy entry.
const MODEL_MESH_COUNT: u32 = 0x04;
const MODEL_MESH_HEIRARCHY: u32 = 0x08;
const MESH_PARENT: u32 = 0x00;
const MESH_ANIM: u32 = 0x08;
const MESH_MATRIX: u32 = 0x0c;
const MESH_STRIDE: u32 = 0x10;
const MATRIX_SIZE: u32 = 0x40;

/// `cInstanceNode`: the v-table pointer and the instance record.
const NODE_VTABLE: u32 = 0x0c;
/// The instance word (now `NodePart::instance`), for the fixtures.
#[cfg(test)]
const NODE_INSTANCE: u32 = 0x18;

/// Instance record flags (`m_iFlags`).
const RECORD_FLAGS: u32 = 0x08;

/// `cInstanceNode` v-table slots (8-byte entries: signed halfword delta, padding, method).
const VT_DELETE: u32 = 0x08;
const VT_ROOT_TRANSFORM: u32 = 0xc0;
const VT_HAS_ANIM_MATS: u32 = 0xd0;
const VT_GET_ANIM_MAT: u32 = 0xe8;

/// `cMemMan_alloc` tag and flags for `DeadNode`.
const DEAD_NODE_SIZE: u64 = 0x1c;
const DEAD_NODE_TAG: u64 = 0x0048_e738;
const DEAD_NODE_FLAGS: u64 = 0x2000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// A guest v-table method: the slot's signed halfword `this` adjustment and method, called with
/// the adjusted `this` and any extra whole arguments.
fn call_virtual(c: &mut Cpu, vtable: u64, slot: u32, object: u64, extra: &[u64]) -> R<u64> {
    let at = (vtable as u32).wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let method = c.lw(at.wrapping_add(4)) as u32;
    let mut regs = [0u64; 8];
    regs[0] = sx((object as u32).wrapping_add(delta));
    for (i, v) in extra.iter().enumerate() {
        regs[1 + i] = *v;
    }
    call_full(c, method, regs)
}

/// The node's instance record, widened like the old sign-extending `lw`.
fn inst_of(c: &mut Cpu, node: u32) -> u64 {
    node_instance(c, node) as i32 as i64 as u64
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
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

fn wrq(c: &mut Cpu, a: u32, v: [VuF32; 4]) {
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
    c.bus.write128(a, q);
}

fn read_mat(c: &mut Cpu, at: u32) -> [[VuF32; 4]; 4] {
    [
        rdq(c, at),
        rdq(c, at.wrapping_add(0x10)),
        rdq(c, at.wrapping_add(0x20)),
        rdq(c, at.wrapping_add(0x30)),
    ]
}

fn write_mat(c: &mut Cpu, at: u32, rows: [[VuF32; 4]; 4]) {
    for (i, row) in rows.into_iter().enumerate() {
        wrq(c, at.wrapping_add(0x10 * i as u32), row);
    }
}

/// The matrix product the game's VU helper computes: `lqc2` `a` into VF4..VF7 and `b` into
/// VF8..VF11, then for row `i` the `mula`/`madda`/`madda`/`madd` sequence with `b[i]` broadcast:
/// `((a0 * b[i].x + a1 * b[i].y) + a2 * b[i].z) + a3 * b[i].w` per lane. The product is `b * a`
/// in row-major terms; `acc` is the accumulator after the third term of the last row.
struct Product {
    rows: [[VuF32; 4]; 4],
    acc: [VuF32; 4],
}

fn mat_mul_acc(rows: [[VuF32; 4]; 4], v: [VuF32; 4]) -> ([VuF32; 4], [VuF32; 4]) {
    let acc: [VuF32; 4] = std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        VuF32::madd(VuF32::madd(acc, rows[1][l], v[1]), rows[2][l], v[2])
    });
    let product: [VuF32; 4] = std::array::from_fn(|l| VuF32::madd(acc[l], rows[3][l], v[3]));
    (acc, product)
}

fn mul_vu(a: [[VuF32; 4]; 4], b: [[VuF32; 4]; 4]) -> Product {
    let mut rows = [[VuF32::ZERO; 4]; 4];
    let mut acc = [VuF32::ZERO; 4];
    for i in 0..4 {
        let (a_i, row) = mat_mul_acc(a, b[i]);
        acc = a_i;
        rows[i] = row;
    }
    Product { rows, acc }
}

/// Scale a matrix translation row by `(scale, scale, scale, 1)` through the FPU multiply.
fn scale_row(row: [VuF32; 4], scale: FpuF32) -> [VuF32; 4] {
    let one = FpuF32::ONE;
    [
        VuF32((FpuF32(row[0].0) * scale).0),
        VuF32((FpuF32(row[1].0) * scale).0),
        VuF32((FpuF32(row[2].0) * scale).0),
        VuF32((FpuF32(row[3].0) * one).0),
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

/// Publish the VU0 state the matrix helper leaves: VF1..VF4 are the product rows (the last copy
/// overwrote VF4), VF5..VF7 the first operand's rows 1..3, VF8..VF11 the second operand's rows,
/// VF12..VF15 the product rows and ACC the last row's partial sum.
fn publish_mul(c: &mut Cpu, a: [[VuF32; 4]; 4], b: [[VuF32; 4]; 4], p: &Product) {
    for i in 0..4 {
        leave_vf(c, 1 + i, p.rows[i]);
        leave_vf(c, 12 + i, p.rows[i]);
        leave_vf(c, 8 + i, b[i]);
    }
    leave_vf(c, 5, a[1]);
    leave_vf(c, 6, a[2]);
    leave_vf(c, 7, a[3]);
    leave_acc_lanes(c, 0b1111, p.acc);
}

/// Publish a plain VU0 matrix copy's leftover rows (VF1..VF4).
fn publish_copy(c: &mut Cpu, rows: [[VuF32; 4]; 4]) {
    for i in 0..4 {
        leave_vf(c, 1 + i, rows[i]);
    }
}

// --- WorldObj_ReplaceWithDeadNode. -------------------------------------------------------------

/// `void cInstanceNode::makeThisDead()` (0x34fe28): save the node's instance record, delete the
/// node through v-table slot 1 with flags 3 when `this` is non-null, allocate the 0x1c-byte
/// "DeadNode" block with tag D_0048E738 and construct it for the saved record. Returns the
/// constructor's whole `v0`.
pub fn world_obj_replace_with_dead_node(c: &mut Cpu, this: u64) -> R<u64> {
    let this_lo = this as u32;
    let instance = inst_of(c, this_lo);
    if this != 0 {
        let vtable = c.lw(this_lo.wrapping_add(NODE_VTABLE));
        call_virtual(c, vtable, VT_DELETE, this, &[3])?;
    }
    let node = call_full(
        c,
        CMEM_ALLOC,
        [
            DEAD_NODE_SIZE,
            DEAD_NODE_TAG,
            DEAD_NODE_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(c, DEAD_NODE_CTOR, [node, instance, 0, 0, 0, 0, 0, 0])
}

// --- Instance_HasAnimNodes. --------------------------------------------------------------------

/// `bool Instance_HasAnimNodes(Instance* self)` (0x350698): true when any mesh in the model's
/// hierarchy (count at `model+4`, entries at `model+8`, stride 0x10, animation at entry+8) has
/// a nonzero animation pointer; an empty or negative count answers false. The old `v0`
/// (`0`/`1`) is returned whole.
pub fn instance_has_anim_nodes(c: &mut Cpu, this: u64) -> R<u64> {
    let model = c.lw((this as u32).wrapping_add(RECORD_MODEL)) as u32;
    let count = c.lw(model.wrapping_add(MODEL_MESH_COUNT)) as i64;
    let mut entry = c.lw(model.wrapping_add(MODEL_MESH_HEIRARCHY));
    if count <= 0 {
        return Ok(0);
    }
    let mut i: u32 = 0;
    loop {
        let anim = c.lw((entry as u32).wrapping_add(MESH_ANIM));
        i = i.wrapping_add(1);
        if anim != 0 {
            return Ok(1);
        }
        let more = (i as i32 as i64) < count;
        entry = sx((entry as u32).wrapping_add(MESH_STRIDE));
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0035_06b0);
        }
    }
    Ok(0)
}

// --- Instance_GetNodeMatrix. -------------------------------------------------------------------

/// `void cInstanceNode::buildMeshMat(Instance* inst, int mesh, Mat4* out)` (0x34fed8): the world
/// matrix of one mesh, stored to `out`. A thin wrapper over [`instance_node_matrix_value`].
pub fn instance_get_node_matrix(c: &mut Cpu, inst: u64, mesh: u64, out: u64) -> R<()> {
    let rows = instance_node_matrix_value(c, inst, mesh)?;
    write_mat(c, out as u32, rows);
    Ok(())
}

/// The owned core of `Instance_GetNodeMatrix`: the world matrix of one mesh as four rows, kept in
/// Rust (a typed caller needs no guest `out` buffer). With an active node, `mesh != -1` and
/// `hasAnimMats()` (slot 26) true, it is the copy of `getAnimMat(mesh)` (slot 29, `this` and the
/// whole mesh index). Otherwise the base is the node's `getRootTransform()` (slot 24) or the
/// record's own transform (`inst+0x10`). A negative mesh is the base; a mesh index copies its
/// local matrix, scales the translation row by the record scale, walks the parent chain
/// multiplying `out = out * parent_scaled`, then multiplies `out = out * base`. The old VU0
/// scratch state is published as the old copies and multiplies wrote it. (The old body read its
/// own `out` rows back between steps; the rows are the same Rust values here, the buffer never
/// aliases the sources.)
pub fn instance_node_matrix_value(c: &mut Cpu, inst: u64, mesh: u64) -> R<[[VuF32; 4]; 4]> {
    let inst_lo = inst as u32;
    let mut base: u64 = sx(inst_lo.wrapping_add(RECORD_TRANSFORM));
    let owner = c.lw(inst_lo.wrapping_add(RECORD_ACTIVE_NODE));
    let model = c.lw(inst_lo.wrapping_add(RECORD_MODEL)) as u32;
    if owner != 0 {
        let owner_lo = owner as u32;
        let vtable = c.lw(owner_lo.wrapping_add(NODE_VTABLE));
        if mesh == u64::MAX {
            base = call_virtual(c, vtable, VT_ROOT_TRANSFORM, owner, &[])?;
        } else {
            let has = call_virtual(c, vtable, VT_HAS_ANIM_MATS, owner, &[])?;
            if has != 0 {
                let owner2 = c.lw(inst_lo.wrapping_add(RECORD_ACTIVE_NODE));
                let vtable2 = c.lw((owner2 as u32).wrapping_add(NODE_VTABLE));
                let anim = call_virtual(c, vtable2, VT_GET_ANIM_MAT, owner2, &[mesh])?;
                let rows = read_mat(c, anim as u32);
                publish_copy(c, rows);
                return Ok(rows);
            }
            let owner2 = c.lw(inst_lo.wrapping_add(RECORD_ACTIVE_NODE));
            let vtable2 = c.lw((owner2 as u32).wrapping_add(NODE_VTABLE));
            base = call_virtual(c, vtable2, VT_ROOT_TRANSFORM, owner2, &[])?;
        }
    }
    let nodes = c.lw(model.wrapping_add(MODEL_MESH_HEIRARCHY)) as u32;
    if (mesh as i64) < 0 {
        let base_rows = read_mat(c, base as u32);
        publish_copy(c, base_rows);
        return Ok(base_rows);
    }

    let scale = FpuF32(c.lw(inst_lo.wrapping_add(RECORD_SCALE)) as u32);
    let entry = (mesh as u32).wrapping_shl(4).wrapping_add(nodes);
    let mesh_matrix = c.lw(entry.wrapping_add(MESH_MATRIX)) as u32;
    let mut out_rows = read_mat(c, mesh_matrix);
    // Scale the copy's translation row.
    out_rows[3] = scale_row(out_rows[3], scale);

    let mut parent = c.lw(entry);
    if parent != u64::MAX {
        let mut parent_entry = nodes.wrapping_add((parent as u32).wrapping_shl(4));
        loop {
            let matrix = c.lw(parent_entry.wrapping_add(MESH_MATRIX)) as u32;
            let m_rows = read_mat(c, matrix);
            let local = [m_rows[0], m_rows[1], m_rows[2], scale_row(m_rows[3], scale)];
            let product = mul_vu(local, out_rows);
            publish_mul(c, local, out_rows, &product);
            out_rows = product.rows;
            parent = c.lw(parent_entry.wrapping_add(MESH_PARENT));
            if parent == u64::MAX {
                break;
            }
            parent_entry = nodes.wrapping_add((parent as u32).wrapping_shl(4));
            if event_due(c) {
                deliver_event_here(c, 0x0035_0058);
            }
        }
    }

    let base_rows = read_mat(c, base as u32);
    let product = mul_vu(base_rows, out_rows);
    publish_mul(c, base_rows, out_rows, &product);
    Ok(product.rows)
}

// --- WorldObj_Kill. ----------------------------------------------------------------------------

/// `void cWorldObj::Kill()` (0x34fd90): in the instance record (`this+0x18`), clear the low
/// half of the flags word, OR the high half into the low half, set bit 1, and when `this` is
/// non-null call v-table slot 1 with flags 3. Returns the old final `v0` (the flags on the null
/// path, the destructor's whole result otherwise).
pub fn world_obj_kill(c: &mut Cpu, this: u64) -> R<u64> {
    let this_lo = this as u32;
    let mut node = inst_of(c, this_lo);
    let flags = c.lw((node as u32).wrapping_add(RECORD_FLAGS)) & 0xffff_ffff_ffff_0000u64;
    c.sw((node as u32).wrapping_add(RECORD_FLAGS), flags);

    node = inst_of(c, this_lo);
    let flags = c.lw((node as u32).wrapping_add(RECORD_FLAGS));
    let high = sx(((flags as u32) as i32 >> 16) as u32);
    c.sw((node as u32).wrapping_add(RECORD_FLAGS), flags | high);

    node = inst_of(c, this_lo);
    let flags = c.lw((node as u32).wrapping_add(RECORD_FLAGS)) | 2;
    c.sw((node as u32).wrapping_add(RECORD_FLAGS), flags);
    if this == 0 {
        return Ok(flags);
    }
    let vtable = c.lw(this_lo.wrapping_add(NODE_VTABLE));
    call_virtual(c, vtable, VT_DELETE, this, &[3])
}

// --- WorldObj_GetBoundBox. ---------------------------------------------------------------------

/// `void cInstanceNode::getBoundBoxInfo(tBoundBox* box, float* radius)` (0x350570): write the
/// record's min and max corners (w = 1) into the box (a `tBoundBox` keyed at its address, typed
/// when one lives there) and the largest corner distance from the record's translation row into
/// `*radius`. The eight corners are the combinations of the two
/// box corners; distances use the VU0 subtraction/dot-product order and the FPU compare/sqrt.
/// Returns the old final `v0` (zero).
pub fn world_obj_get_bound_box(c: &mut Cpu, this: u64, bounds: u64, radius: u64) -> R<u64> {
    let this_lo = this as u32;
    let box_lo = bounds as u32;
    let radius_lo = radius as u32;

    // The box is a `tBoundBox` keyed at its address: typed when one lives there (a modifier's
    // box), else the guest bytes (the callers' stack boxes). `sq` ignores the low four bits.
    let bx = box_lo & !0xf;
    let node = inst_of(c, this_lo) as u32;
    let corner0 = [
        VuF32(rd32(c, node.wrapping_add(RECORD_MIN))),
        VuF32(rd32(c, node.wrapping_add(RECORD_MIN + 4))),
        VuF32(rd32(c, node.wrapping_add(RECORD_MIN + 8))),
        VuF32::ONE,
    ];
    with_box(c, bx, |b| b.min = floats(corner0));

    let node = inst_of(c, this_lo) as u32;
    let corner1 = [
        VuF32(rd32(c, node.wrapping_add(RECORD_MAX))),
        VuF32(rd32(c, node.wrapping_add(RECORD_MAX + 4))),
        VuF32(rd32(c, node.wrapping_add(RECORD_MAX + 8))),
        VuF32::ONE,
    ];
    with_box(c, bx, |b| b.max = floats(corner1));

    let node = inst_of(c, this_lo) as u32;
    let centre = rdq(c, node.wrapping_add(RECORD_CENTRE));

    // The corners as the loop reads them back (nothing writes the box inside it).
    let (min, max) = read_box(c, bx, |b| (lanes(b.min), lanes(b.max)));
    let mut best = FpuF32(0);
    for i in 0..8u32 {
        let x = if i & 1 == 0 { max[0] } else { min[0] };
        let y = if i & 2 == 0 { max[1] } else { min[1] };
        let z = if i & 4 == 0 { max[2] } else { min[2] };
        let corner = [x, y, z, VuF32::ONE];
        let delta: [VuF32; 4] = std::array::from_fn(|l| corner[l] - centre[l]);
        let sq: [VuF32; 4] = std::array::from_fn(|l| delta[l] * delta[l]);
        let acc = sq[0] + sq[1];
        let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
        let dot = VuF32::madd(acc, VuF32::ONE, sq[3]);
        let l = FpuF32(dot.0);
        let lt = best.lt(l);
        if lt {
            best = l;
        }
        // The old loop's FPU compare leaves the FCC bit (the branch takes it on the next step).
        set_fcc(c, lt);

        // Legacy VU0 state after this iteration's FMAC chain (x lane of VF6 and ACC only).
        leave_vf(c, 3, delta);
        leave_vf(c, 5, delta);
        leave_vf(c, 4, [dot, sq[1], sq[2], sq[3]]);
        leave_vf_lanes(
            c,
            6,
            0b1000,
            [VuF32::ONE, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO],
        );
        leave_acc_lanes(c, 0b1000, [acc, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO]);
    }
    let result = best.sqrt();
    c.bus.write32(radius_lo, result.0);
    Ok(0)
}

// --- WorldObj_BuildMatrices. -------------------------------------------------------------------

/// `void cInstanceNode::makeAnimMats(const t4Matrix* root, t4Matrix* out)` (0x350288): for each
/// mesh of the instance's model (`count` at model+4, re-read after every bone; entries at
/// model+8, stride 0x10, local matrix at entry+0xc), scale the local translation row by the
/// record scale, multiply local by the parent's matrix (`out[parent]`) or `root` when the parent
/// is -1, and store to `out[i]`. Returns the old final `v0` (the mesh count when the loop is not
/// entered, else zero). The VU0 scratch state is published after every bone.
pub fn world_obj_build_matrices_2(c: &mut Cpu, this: u64, root: u64, out: u64) -> R<u64> {
    let inst = inst_of(c, this as u32) as u32;
    let model = c.lw(inst.wrapping_add(RECORD_MODEL)) as u32;
    let scale = FpuF32(c.lw(inst.wrapping_add(RECORD_SCALE)) as u32);
    let mut bones = c.lw(model.wrapping_add(MODEL_MESH_HEIRARCHY)) as u32;
    let first_count = c.lw(model.wrapping_add(MODEL_MESH_COUNT));
    if (first_count as i64) <= 0 {
        return Ok(first_count);
    }
    let root_lo = root as u32;
    let out_base = out as u32;
    let mut out_at = out_base;
    let mut i: u32 = 0;
    loop {
        let parent = c.lw(bones.wrapping_add(MESH_PARENT));
        let bone_matrix = c.lw(bones.wrapping_add(MESH_MATRIX)) as u32;
        let bone_rows = read_mat(c, bone_matrix);
        let local = [
            bone_rows[0],
            bone_rows[1],
            bone_rows[2],
            scale_row(bone_rows[3], scale),
        ];
        let parent_at = if parent != u64::MAX {
            out_base.wrapping_add((parent as u32).wrapping_shl(6))
        } else {
            root_lo
        };
        let parent_rows = read_mat(c, parent_at);
        let product = mul_vu(parent_rows, local);
        write_mat(c, out_at, product.rows);
        publish_mul(c, parent_rows, local, &product);

        let count = c.lw(model.wrapping_add(MODEL_MESH_COUNT)) as i64;
        i = i.wrapping_add(1);
        let more = (i as i32 as i64) < count;
        bones = bones.wrapping_add(MESH_STRIDE);
        out_at = out_at.wrapping_add(MATRIX_SIZE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0035_02e0);
        }
    }
    Ok(0)
}

// --- Script entry wrappers. --------------------------------------------------------------------

/// `void cInstanceNode::runCollideScript(int, int, int)` (0x34fe00): shift the three arguments
/// down and call `WScriptMan_ObjTriggerHook(a1, a2, a3)`; returns the hook's whole `v0`.
pub fn mod_obj_run_script_event_19b8(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call_full(c, WSCRIPT_OBJ_TRIGGER_HOOK, [a1, a2, a3, 0, 0, 0, 0, 0])
}

/// `void* cInstanceNode::runInitScript()` (0x34fca0): call
/// `WScriptMan_RunObjScript0Hook(*(this + 0x18))`; returns the hook's whole `v0`.
pub fn world_obj_run_instance_script_1a78(c: &mut Cpu, this: u64) -> R<u64> {
    let instance = inst_of(c, this as u32);
    call_full(
        c,
        WSCRIPT_RUN_OBJ_SCRIPT0_HOOK,
        [instance, 0, 0, 0, 0, 0, 0, 0],
    )
}

/// `void* cInstanceNode::runOnLoseFocusScript()` (0x34fce0): call
/// `WScriptMan_TryRunObjScript3(*(this + 0x18))`; returns the hook's whole `v0`.
pub fn world_obj_run_update_script(c: &mut Cpu, this: u64) -> R<u64> {
    let instance = inst_of(c, this as u32);
    call_full(
        c,
        WSCRIPT_RUN_OBJ_SCRIPT3_HOOK,
        [instance, 0, 0, 0, 0, 0, 0, 0],
    )
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_obj_replace_with_dead_node(c: &mut Cpu) {
    adapt(c, e_world_obj_replace_with_dead_node)
}

fn e_world_obj_replace_with_dead_node(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_obj_replace_with_dead_node(c, a.d(0))?))
}

fn a_instance_has_anim_nodes(c: &mut Cpu) {
    adapt(c, e_instance_has_anim_nodes)
}

fn e_instance_has_anim_nodes(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(instance_has_anim_nodes(c, a.d(0))?))
}

fn a_instance_get_node_matrix(c: &mut Cpu) {
    adapt(c, e_instance_get_node_matrix)
}

fn e_instance_get_node_matrix(c: &mut Cpu, a: &Args) -> Done {
    instance_get_node_matrix(c, a.d(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_world_obj_kill(c: &mut Cpu) {
    adapt(c, e_world_obj_kill)
}

fn e_world_obj_kill(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_obj_kill(c, a.d(0))?))
}

fn a_world_obj_get_bound_box(c: &mut Cpu) {
    adapt(c, e_world_obj_get_bound_box)
}

fn e_world_obj_get_bound_box(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_obj_get_bound_box(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_world_obj_build_matrices_2(c: &mut Cpu) {
    adapt(c, e_world_obj_build_matrices_2)
}

fn e_world_obj_build_matrices_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_obj_build_matrices_2(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_mod_obj_run_script_event_19b8(c: &mut Cpu) {
    adapt(c, e_mod_obj_run_script_event_19b8)
}

fn e_mod_obj_run_script_event_19b8(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(mod_obj_run_script_event_19b8(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_world_obj_run_instance_script_1a78(c: &mut Cpu) {
    adapt(c, e_world_obj_run_instance_script_1a78)
}

fn e_world_obj_run_instance_script_1a78(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_obj_run_instance_script_1a78(c, a.d(0))?))
}

fn a_world_obj_run_update_script(c: &mut Cpu) {
    adapt(c, e_world_obj_run_update_script)
}

fn e_world_obj_run_update_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_obj_run_update_script(c, a.d(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// WorldObj_GetBoundBox called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_obj_get_bound_box(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00350570;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_obj_get_bound_box)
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
        let r = world_obj_get_bound_box(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Instance_HasAnimNodes called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_instance_has_anim_nodes(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00350698;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_instance_has_anim_nodes)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = instance_has_anim_nodes(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_fe28,
        a_world_obj_replace_with_dead_node,
        "WorldObj_ReplaceWithDeadNode",
    ),
    (
        0x0035_0698,
        a_instance_has_anim_nodes,
        "Instance_HasAnimNodes",
    ),
    (
        0x0034_fed8,
        a_instance_get_node_matrix,
        "Instance_GetNodeMatrix",
    ),
    (0x0034_fd90, a_world_obj_kill, "WorldObj_Kill"),
    (
        0x0035_0570,
        a_world_obj_get_bound_box,
        "WorldObj_GetBoundBox",
    ),
    (
        0x0035_0288,
        a_world_obj_build_matrices_2,
        "WorldObj_BuildMatrices",
    ),
    (
        0x0034_fe00,
        a_mod_obj_run_script_event_19b8,
        "ModObj_RunScriptEvent19b8",
    ),
    (
        0x0034_fca0,
        a_world_obj_run_instance_script_1a78,
        "WorldObj_RunInstanceScript1a78",
    ),
    (
        0x0034_fce0,
        a_world_obj_run_update_script,
        "WorldObj_RunUpdateScript",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `instancenode`).
    const GATE: u32 = DATA + 0x2ca0;
    const MAGIC: u32 = 0x5e22_001b;

    // Script/config, outcome and VU-out words: DATA + 0x101000 .. 0x101a40.
    const CFG: u32 = DATA + 0x101000;
    const CFG_ALLOC_RET: u32 = 0x00;
    const CFG_CTOR_RET: u32 = 0x08;
    const CFG_HOOK_RET: u32 = 0x10;
    const CFG_ROOT: u32 = 0x18;
    const CFG_ANIM: u32 = 0x20;
    const CFG_HAS: u32 = 0x28;
    const RESULT: u32 = DATA + 0x101400;
    const VUOUT: u32 = DATA + 0x101800;

    // Fixture ranges: DATA + 0x110000 .. 0x160000 (away from the fake pointer range).
    const INST: u32 = DATA + 0x110000;
    const NODE_OBJ: u32 = DATA + 0x111000;
    const MODEL: u32 = DATA + 0x112000;
    const NODES: u32 = DATA + 0x113000;
    const MATS: u32 = DATA + 0x120000;
    const OUT: u32 = DATA + 0x140000;
    const ROOT: u32 = DATA + 0x150000;
    const BOX: u32 = DATA + 0x151000;
    const RADIUS: u32 = DATA + 0x151100;
    const ANIM: u32 = DATA + 0x152000;
    const LOW_RAM_NODE: u32 = DATA + 0x153000;

    const ENTRY_REPLACE: u32 = 0x0034_fe28;
    const ENTRY_HAS_ANIM: u32 = 0x0035_0698;
    const ENTRY_NODE_MATRIX: u32 = 0x0034_fed8;
    const ENTRY_KILL: u32 = 0x0034_fd90;
    const ENTRY_BOUND_BOX: u32 = 0x0035_0570;
    const ENTRY_BUILD_MATRICES: u32 = 0x0035_0288;
    const ENTRY_RUN_SCRIPT: u32 = 0x0034_fe00;
    const ENTRY_INIT_SCRIPT: u32 = 0x0034_fca0;
    const ENTRY_UPDATE_SCRIPT: u32 = 0x0034_fce0;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write64(at, v);
    }

    fn pick64(r: &mut Rng, seed: u32) -> u64 {
        match seed % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => 0x0000_0001_0000_0000,
            4 => 0x8000_0000_0000_0000 | r.next_u32() as u64,
            5 => 0xdead_beef_1234_5678,
            6 => sx(r.next_u32()),
            _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
        }
    }

    /// Fill a 4x4 matrix with a mix of edge floats and small random values.
    fn filler_mat(c: &mut Cpu, r: &mut Rng, at: u32) {
        for i in 0..16u32 {
            let w = match r.next_u32() % 8 {
                0 => r.edge_f32(),
                1 => 0x3f80_0000,
                2 => r.f32(2.0),
                _ => r.next_u32(),
            };
            c.bus.write32(at.wrapping_add(4 * i), w);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..(0x100 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..(0x40 / 8) {
            c.bus.write64(RESULT + 8 * i, 0);
        }
        for i in 0..(0x240 / 4) {
            c.bus.write32(VUOUT + 4 * i, 0);
        }
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, $cfg:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let v = c.bus.read64(CFG + $cfg);
                c.g[V0][0] = v;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(
        fake_cmem_alloc,
        s10,
        OVERRIDE_00317D70,
        f_00317d70__generated,
        CFG_ALLOC_RET
    );
    gated_fake!(
        fake_dead_node_ctor,
        s11,
        OVERRIDE_003506D8,
        f_003506d8__generated,
        CFG_CTOR_RET
    );
    gated_fake!(
        fake_obj_trigger_hook,
        s09,
        OVERRIDE_002D19B8,
        f_002d19b8__generated,
        CFG_HOOK_RET
    );
    gated_fake!(
        fake_run_obj_script0_hook,
        s09,
        OVERRIDE_002D1A78,
        f_002d1a78__generated,
        CFG_HOOK_RET
    );
    gated_fake!(
        fake_run_obj_script3_hook,
        s09,
        OVERRIDE_002D1A30,
        f_002d1a30__generated,
        CFG_HOOK_RET
    );

    fn arm(c: &mut Cpu) {
        hook(0x0031_7d70, fake_cmem_alloc);
        hook(0x0035_06d8, fake_dead_node_ctor);
        hook(0x002d_19b8, fake_obj_trigger_hook);
        hook(0x002d_1a78, fake_run_obj_script0_hook);
        hook(0x002d_1a30, fake_run_obj_script3_hook);
        c.bus.write32(GATE, MAGIC);
    }

    // --- Outcome and VU0 capture. --------------------------------------------------------------

    type VuState = ([[u32; 4]; 32], [u32; 4], u32, u32);

    fn vu_state(c: &mut Cpu) -> VuState {
        let mut vf = [[0u32; 4]; 32];
        for (r, v) in vf.iter_mut().enumerate().skip(1) {
            *v = c.bus.plat.vf(r);
        }
        let acc = c.bus.plat.acc();
        (vf, acc, c.bus.plat.read_ctrl(21), c.bus.plat.read_ctrl(22))
    }

    fn store_vu(c: &mut Cpu, s: &VuState) {
        for (r, v) in s.0.iter().enumerate().skip(1) {
            for (l, w) in v.iter().enumerate() {
                c.bus.write32(VUOUT + 0x10 * r as u32 + 4 * l as u32, *w);
            }
        }
        for (l, w) in s.1.iter().enumerate() {
            c.bus.write32(VUOUT + 0x200 + 4 * l as u32, *w);
        }
        c.bus.write32(VUOUT + 0x210, s.2);
        c.bus.write32(VUOUT + 0x214, s.3);
    }

    fn finish(c: &mut Cpu, ra: u64, with_v0: bool) {
        if with_v0 {
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
        let pc = c.pc;
        c.bus.write64(RESULT + 8, pc as u64);
        if pc == ra as u32 {
            c.bus.write64(RESULT + 0x10, c.g[SP][0]);
            c.bus.write64(RESULT + 0x18, c.g[RA][0]);
        }
    }

    fn finish_vu(c: &mut Cpu, ra: u64, with_v0: bool) {
        let s = vu_state(c);
        store_vu(c, &s);
        finish(c, ra, with_v0);
    }

    // --- WorldObj_ReplaceWithDeadNode. ---------------------------------------------------------
    // Branches: this null (record index still read from low RAM address 0x18) and non-null with
    // a v-table slot-1 delta (negative/positive/zero from the fixture v-table), whole 64-bit
    // record index, allocation answer with zero/sign-extended/high-only bits, and the
    // constructor's whole answer.

    fn new_replace(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_world_obj_replace_with_dead_node(c);
        finish(c, ra, true);
    }

    #[test]
    fn world_obj_replace_with_dead_node_boundary() {
        fakes::boundary(new_replace, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_REPLACE);
            fill(c, &mut r, NODE_OBJ, 0x40 / 4);
            let vt = fakes::vtable(c, &mut r, &[VT_DELETE]);
            put32(c, NODE_OBJ + NODE_VTABLE, vt);
            if seed % 4 == 0 {
                put32(c, 0x18, r.next_u32());
                c.g[A0][0] = 0;
            } else {
                let rec = match seed % 3 {
                    0 => 0,
                    1 => sx(r.next_u32()),
                    _ => r.next_u32() as u64,
                };
                put32(c, NODE_OBJ + NODE_INSTANCE, rec as u32);
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | NODE_OBJ as u64;
            }
            put64(c, CFG + CFG_ALLOC_RET, pick64(&mut r, seed));
            put64(c, CFG + CFG_CTOR_RET, pick64(&mut r, seed / 3));
            put32(c, GATE, 0);
            arm(c);
        });
    }

    // --- Instance_HasAnimNodes. ----------------------------------------------------------------
    // Branches: model count zero or negative (early false), positive count with no animation,
    // animation on the first, a middle and the last entry, and high bits on the `this` pointer.

    fn new_has_anim(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_instance_has_anim_nodes(c);
        finish(c, ra, true);
    }

    #[test]
    fn instance_has_anim_nodes_boundary() {
        fakes::boundary_mapped(
            new_has_anim,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_HAS_ANIM);
                fill(c, &mut r, INST, 0x90 / 4);
                fill(c, &mut r, MODEL, 0x20 / 4);
                fill(c, &mut r, NODES, 6 * 0x10 / 4);
                put32(c, INST + RECORD_MODEL, MODEL);
                put32(c, MODEL + MODEL_MESH_HEIRARCHY, NODES);
                let count = match seed % 8 {
                    0 => 0u32,
                    1 => 0x8000_0000,
                    2 => 0xffff_ffff,
                    _ => ((seed / 8) % 6) as u32 + 1,
                };
                put32(c, MODEL + MODEL_MESH_COUNT, count);
                let n = (count as i32).min(6).max(0) as u32;
                for k in 0..6u32 {
                    let hit = seed % 3 != 0 && k == (seed % 6) % n.max(1);
                    put32(c, NODES + 0x10 * k + MESH_ANIM, hit as u32);
                }
                let hi = if seed % 2 == 0 {
                    0x1234_5678_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | INST as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Instance_GetNodeMatrix. ---------------------------------------------------------------
    // Branches: no active node and active node; mesh -1 (world base only, no hasAnimMats call),
    // another negative mesh (hasAnimMats decides between getAnimMat and copy of the base), mesh 0
    // (root, no parent loop), mesh 1 (one parent) and mesh 2 (two parents); hasAnimMats zero,
    // low nonzero and high-word-only nonzero; matrix copies and the two multiplies with random
    // edge floats and scales. The custom map forces the virtual answers from CFG (old and typed
    // call the same stand-in targets). Void `v0` is not compared (the old body leaves its stack
    // pointer on the mesh path).

    fn matrix_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let target = r[0] as u32;
        match target {
            fakes::FAKE => fakes::Map::AsWith(*r, c.bus.read64(CFG + CFG_ROOT)),
            t if t == fakes::FAKE + 0x10 => fakes::Map::AsWith(*r, c.bus.read64(CFG + CFG_HAS)),
            t if t == fakes::FAKE + 0x20 => fakes::Map::AsWith(*r, c.bus.read64(CFG + CFG_ANIM)),
            _ => fakes::Map::Keep,
        }
    }

    fn new_node_matrix(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_instance_get_node_matrix(c);
        finish_vu(c, ra, false);
    }

    #[test]
    fn instance_get_node_matrix_boundary() {
        fakes::boundary_mapped(
            new_node_matrix,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_NODE_MATRIX);
                fill(c, &mut r, INST, 0xac / 4);
                fill(c, &mut r, NODE_OBJ, 0x20 / 4);
                fill(c, &mut r, MODEL, 0x20 / 4);
                fill(c, &mut r, NODES, 4 * 0x10 / 4);
                for m in 0..6u32 {
                    filler_mat(c, &mut r, MATS + MATRIX_SIZE * m);
                }
                filler_mat(c, &mut r, ROOT);
                filler_mat(c, &mut r, ANIM);
                filler_mat(c, &mut r, INST + RECORD_TRANSFORM);

                put32(c, INST + RECORD_MODEL, MODEL);
                put32(c, MODEL + MODEL_MESH_HEIRARCHY, NODES);
                let scale = match seed % 5 {
                    0 => 0x3f80_0000,
                    1 => r.edge_f32(),
                    2 => 0,
                    _ => r.f32(4.0),
                };
                put32(c, INST + RECORD_SCALE, scale);
                for n in 0..4u32 {
                    let parent = match n {
                        0 => 0xffff_ffff,
                        1 => 0,
                        2 => 1,
                        _ => 0,
                    };
                    put32(c, NODES + 0x10 * n + MESH_PARENT, parent);
                    put32(c, NODES + 0x10 * n + MESH_MATRIX, MATS + MATRIX_SIZE * n);
                }
                let has_owner = seed % 5 != 0;
                if has_owner {
                    let vt = fakes::vtable(
                        c,
                        &mut r,
                        &[VT_ROOT_TRANSFORM, VT_HAS_ANIM_MATS, VT_GET_ANIM_MAT],
                    );
                    put32(c, NODE_OBJ + NODE_VTABLE, vt);
                    put32(c, INST + RECORD_ACTIVE_NODE, NODE_OBJ);
                } else {
                    put32(c, INST + RECORD_ACTIVE_NODE, 0);
                }
                let mesh = match seed % 6 {
                    0 => 0xffff_ffff_u32,
                    1 => 0xffff_fffe_u32,
                    2 => 0,
                    3 => 1,
                    4 => 2,
                    _ => 3,
                };
                let hi = if seed % 3 == 0 {
                    0x8000_0000_0000_0000u64
                } else {
                    0
                };
                put64(c, CFG + CFG_ROOT, hi | ROOT as u64);
                put64(c, CFG + CFG_ANIM, hi | ANIM as u64);
                put64(
                    c,
                    CFG + CFG_HAS,
                    match seed % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 0x0000_0001_0000_0000,
                        _ => u64::MAX,
                    },
                );
                c.g[A0][0] = INST as u64;
                c.g[A1][0] = match mesh {
                    0xffff_ffff => u64::MAX,
                    0xffff_fffe => 0xffff_ffff_ffff_fffe,
                    x => x as u64,
                };
                c.g[A2][0] = OUT as u64;
            },
            matrix_map,
            &[],
        );
    }

    // --- WorldObj_Kill. ------------------------------------------------------------------------
    // Branches: record flags with zero/sign-extended high bits (the three in-place writes),
    // this null (flags written through the low RAM pointer at 0x18, no v-table call) and
    // non-null (slot 1 called with the adjusted this and flags 3).

    fn new_kill(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_world_obj_kill(c);
        finish(c, ra, true);
    }

    #[test]
    fn world_obj_kill_boundary() {
        fakes::boundary(new_kill, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_KILL);
            fill(c, &mut r, INST, 0x40 / 4);
            fill(c, &mut r, NODE_OBJ, 0x40 / 4);
            fill(c, &mut r, LOW_RAM_NODE, 0x20 / 4);
            let vt = fakes::vtable(c, &mut r, &[VT_DELETE]);
            put32(c, NODE_OBJ + NODE_VTABLE, vt);
            put32(c, NODE_OBJ + NODE_INSTANCE, INST);
            let flags = match seed % 6 {
                0 => 0,
                1 => 0x8000_0000,
                2 => 0xffff_ffff,
                3 => 0x00ff_ffff,
                4 => 0xdead_beef,
                _ => r.next_u32(),
            };
            put32(c, INST + RECORD_FLAGS, flags);
            put32(c, LOW_RAM_NODE + RECORD_FLAGS, r.next_u32());
            if seed % 4 == 0 {
                put32(c, 0x18, LOW_RAM_NODE);
                c.g[A0][0] = 0;
            } else {
                put32(c, 0x18, r.next_u32());
                let hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | NODE_OBJ as u64;
            }
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- WorldObj_GetBoundBox. -----------------------------------------------------------------
    // Branches: all eight corner combinations (the x/y/z bit tests are walked every run),
    // best unchanged (all distances <= 0) and best updated, edge/zero/wide floats, and the
    // VU0 leftover state (VF3/VF4/VF5, VF6.x, ACC.x) compared through VUOUT.

    fn new_bound_box(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_world_obj_get_bound_box(c);
        finish_vu(c, ra, true);
    }

    #[test]
    fn world_obj_get_bound_box_boundary() {
        fakes::boundary_mapped(
            new_bound_box,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_BOUND_BOX);
                fill(c, &mut r, INST, 0x90 / 4);
                fill(c, &mut r, NODE_OBJ, 0x40 / 4);
                fill(c, &mut r, BOX, 0x40 / 4);
                // The record corners and translation row (the centre is the last row of the
                // instance transform at +0x40).
                let word = |r: &mut Rng, k: u32| match (seed as u32 + k) % 7 {
                    0 => r.edge_f32(),
                    1 => 0,
                    2 => 0x3f80_0000,
                    _ => r.f32(1e5),
                };
                for i in 0..4u32 {
                    put32(c, INST + RECORD_CENTRE + 4 * i, word(&mut r, i));
                }
                for i in 0..3u32 {
                    put32(c, INST + RECORD_MIN + 4 * i, word(&mut r, 4 + i));
                }
                for i in 0..3u32 {
                    put32(c, INST + RECORD_MAX + 4 * i, word(&mut r, 7 + i));
                }
                if seed % 4 == 0 {
                    // All eight corners coincide with the centre (w = 1): best is never updated.
                    for i in 0..3u32 {
                        let v = rd32(c, INST + RECORD_CENTRE + 4 * i);
                        put32(c, INST + RECORD_MIN + 4 * i, v);
                        put32(c, INST + RECORD_MAX + 4 * i, v);
                    }
                    put32(c, INST + RECORD_CENTRE + 0xc, 0x3f80_0000);
                }
                put32(c, NODE_OBJ + NODE_INSTANCE, INST);
                let hi = if seed % 3 == 0 {
                    0x1111_2222_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | NODE_OBJ as u64;
                c.g[A1][0] = BOX as u64;
                c.g[A2][0] = RADIUS as u64;
                c.g[A3][0] = pick64(&mut r, seed);
                // The box as a typed `tBoundBox` (a modifier's): adopted on half the seeds.
                if seed % 2 == 1 {
                    crate::difftest::adopt_stale::<ssx3_game_base::obj_node::BoundBox>(c, BOX);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldObj_BuildMatrices. ---------------------------------------------------------------
    // Branches: zero and negative mesh count (loop skipped, v0 is the count), positive counts
    // 1..6 with a root bone (parent -1) and parent bones pointing at an earlier bone's output
    // matrix, random scales and matrices, and the VU0 state after each bone compared through
    // VUOUT.

    fn new_build_matrices(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_world_obj_build_matrices_2(c);
        finish_vu(c, ra, true);
    }

    #[test]
    fn world_obj_build_matrices_boundary() {
        fakes::boundary_mapped(
            new_build_matrices,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_BUILD_MATRICES);
                fill(c, &mut r, NODE_OBJ, 0xa0 / 4);
                fill(c, &mut r, MODEL, 0x20 / 4);
                fill(c, &mut r, NODES, 6 * 0x10 / 4);
                fill(c, &mut r, OUT, 6 * MATRIX_SIZE / 4);
                filler_mat(c, &mut r, ROOT);
                for i in 0..6u32 {
                    filler_mat(c, &mut r, MATS + MATRIX_SIZE * i);
                    let parent = if i == 0 || seed % 3 == 0 || (seed as u32 + i) % 4 == 0 {
                        0xffff_ffff
                    } else {
                        (r.next_u32() % i) as u32
                    };
                    put32(c, NODES + 0x10 * i + MESH_PARENT, parent);
                    put32(c, NODES + 0x10 * i + MESH_MATRIX, MATS + MATRIX_SIZE * i);
                }
                put32(c, NODE_OBJ + NODE_INSTANCE, INST);
                put32(c, INST + RECORD_MODEL, MODEL);
                let scale = match seed % 5 {
                    0 => 0,
                    1 => r.edge_f32(),
                    2 => 0x3f80_0000,
                    _ => r.f32(4.0),
                };
                put32(c, INST + RECORD_SCALE, scale);
                let count = match seed % 11 {
                    0 => 0u32,
                    10 => 0xffff_fffe,
                    _ => (seed % 7) as u32,
                };
                put32(c, MODEL + MODEL_MESH_COUNT, count);
                put32(c, MODEL + MODEL_MESH_HEIRARCHY, NODES);
                let hi = if seed % 4 == 0 {
                    0x8000_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | NODE_OBJ as u64;
                c.g[A1][0] = hi | ROOT as u64;
                c.g[A2][0] = hi | OUT as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ModObj_RunScriptEvent19b8. ------------------------------------------------------------
    // Branches: straight forwarding of the three whole 64-bit arguments (a0 ignored) to the
    // script hook; the hook's whole 64-bit answer is returned; noncanonical high words and zero
    // values in each lane are supplied.

    fn new_run_script(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_mod_obj_run_script_event_19b8(c);
        finish(c, ra, true);
    }

    #[test]
    fn mod_obj_run_script_event_19b8_boundary() {
        fakes::boundary(new_run_script, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_RUN_SCRIPT);
            put64(c, CFG + CFG_HOOK_RET, pick64(&mut r, seed));
            c.g[A0][0] = pick64(&mut r, seed + 1);
            c.g[A1][0] = pick64(&mut r, seed + 2);
            c.g[A2][0] = pick64(&mut r, seed + 3);
            c.g[A3][0] = pick64(&mut r, seed + 4);
            put32(c, GATE, 0);
            arm(c);
        });
    }

    // --- WorldObj_RunInstanceScript1a78 / WorldObj_RunUpdateScript. ----------------------------
    // Branches: the instance pointer loaded from `this + 0x18` (negative, zero and arbitrary
    // whole values) forwarded to the script hook; the hook's whole answer returned. The caller's
    // `a1`..`a3` are stale and ignored by both hooks.

    fn new_init_script(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_world_obj_run_instance_script_1a78(c);
        finish(c, ra, true);
    }

    #[test]
    fn world_obj_run_instance_script_1a78_boundary() {
        fakes::boundary(new_init_script, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_INIT_SCRIPT);
            fill(c, &mut r, NODE_OBJ, 0x40 / 4);
            let rec = match seed % 5 {
                0 => 0,
                1 => 0xffff_ffff,
                2 => 0x8000_0000,
                3 => r.next_u32(),
                _ => r.next_u32(),
            };
            put32(c, NODE_OBJ + NODE_INSTANCE, rec);
            put64(c, CFG + CFG_HOOK_RET, pick64(&mut r, seed / 2));
            c.g[A0][0] = if seed % 2 == 0 {
                NODE_OBJ as u64
            } else {
                0xdead_beef_0000_0000u64 | NODE_OBJ as u64
            };
            c.g[A1][0] = pick64(&mut r, seed + 1);
            c.g[A2][0] = pick64(&mut r, seed + 2);
            c.g[A3][0] = pick64(&mut r, seed + 3);
            put32(c, GATE, 0);
            arm(c);
        });
    }

    fn new_update_script(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_world_obj_run_update_script(c);
        finish(c, ra, true);
    }

    #[test]
    fn world_obj_run_update_script_boundary() {
        fakes::boundary(new_update_script, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_UPDATE_SCRIPT);
            fill(c, &mut r, NODE_OBJ, 0x40 / 4);
            let rec = match seed % 5 {
                0 => 0,
                1 => 0xffff_ffff,
                2 => 0x8000_0000,
                3 => r.next_u32(),
                _ => r.next_u32(),
            };
            put32(c, NODE_OBJ + NODE_INSTANCE, rec);
            put64(c, CFG + CFG_HOOK_RET, pick64(&mut r, seed / 2));
            c.g[A0][0] = if seed % 2 == 0 {
                NODE_OBJ as u64
            } else {
                0xdead_beef_0000_0000u64 | NODE_OBJ as u64
            };
            c.g[A1][0] = pick64(&mut r, seed + 1);
            c.g[A2][0] = pick64(&mut r, seed + 2);
            c.g[A3][0] = pick64(&mut r, seed + 3);
            put32(c, GATE, 0);
            arm(c);
        });
    }
}
