//! `instanceman_2` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-instanceman-2`): the `MeshAnim` constructor/randomizer/destructor, the
//! `InstancesMan` instance copy and the `IntersectInfo` constructors/channel serialisers.
//!
//! Object state stays in guest RAM at the game's layout, reached through the named offsets
//! below. Calls into code that is still register-level stay `call_full` calls by address with
//! whole 64-bit argument lanes (same-unit calls included so the call logs match the generated
//! bodies'). The constructor's `Mat4_ToPosQuat` / `Quat_FromMatrix` calls are folded into a
//! pure `FpuF32` core here (`mat4_to_pos_quat`), so no legacy callee writes a scratch buffer
//! that the typed body reads back; the boundary test drops those two real-callee records from
//! the old call log and still compares the RAM the old body wrote from them.
//!
//! Floats: the spin scaling, per-node random ranges and the matrix translation-row scaling use
//! [`FpuF32`] in the old operation order (the `Quat_FromMatrix` core too); the matrix products,
//! the axis normalization and the dispersion/velocity vector products use [`VuF32`] in the old
//! VU0 MAC order. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, the old VU0/FPU register leftovers, event back-edge delivery timing (native code
//! charges no cycles, so the 60 Hz boundary fixtures never make an event due), the effect of the
//! two no-op array-constructor countdown loops, and stale argument registers for callees that
//! ignore them. Kernel services: none.

use crate::abi::{arg64, farg};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{AnimFrame, with_frame, with_frame_matrix};
use ssx3_game_base::world::{Resource, world_resource};

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_OBJ_CTOR: u32 = 0x0034_fb00;
const WORLD_OBJ_DTOR: u32 = 0x0034_fbf0;
const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const WORLD_GET_SECONDS_PER_TICK: u32 = 0x002d_1c70;
const MESH_ANIM_RANDOMIZE_NODES: u32 = 0x0035_2230;
const MESH_RAND: u32 = 0x0031_77f0;
const MEM_FILL: u32 = 0x003e_6448;
const MEM_COPY: u32 = 0x003e_6574;
const INTERSECT_INFO_CLEAR: u32 = 0x0035_13d0;
const INTERSECT_INFO_SET_SOURCE: u32 = 0x0035_1398;
const INTERSECT_INFO_EVALUATE: u32 = 0x0035_1538;
const INTERSECT_INFO_CTOR: u32 = 0x0035_1330;
const INTERSECT_INFO_EVALUATE_MATRIX: u32 = 0x0035_1800;
const INTERSECT_INFO_EVALUATE_CHANNELS: u32 = 0x0035_1a60;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `MeshAnim` vtable and fields.
const MESH_ANIM_VTABLE: u32 = 0x0048_f6d8;
const NODE_VTABLE: u32 = 0x0c;
const NODE_MODEL: u32 = 0x18;
const MA_FADE_TIME: u32 = 0x1c;
const MA_SPIN: u32 = 0x20;
const MA_LIFE: u32 = 0x24;
const MA_QUATS: u32 = 0x30;
const MA_VEC_A: u32 = 0x390;
const MA_VEC_B: u32 = 0x3a0;
const MA_POSITIONS: u32 = 0x3b0;
const MA_TYPE: u32 = 0x6b0;
const MA_DRAG: u32 = 0x6b4;

/// Mesh-animation definition fields.
const DEF_TYPE: u32 = 0x04;
const DEF_DRAG: u32 = 0x08;
const DEF_VEL_SCALE: u32 = 0x0c;
const DEF_FADE_TIME: u32 = 0x10;
const DEF_VEC_A: u32 = 0x14;
const DEF_VEC_B: u32 = 0x20;
const DEF_ANGLE: u32 = 0x2c;
const DEF_LIFE: u32 = 0x30;
const DEF_MODEL: u32 = 0x34;
const DEF_BONE: u32 = 0x38;

/// Model / skeleton / bone records.
const MODEL_FLAGS: u32 = 0x08;
const MODEL_ROOT: u32 = 0x10;
const MODEL_SKEL: u32 = 0x80;
const MODEL_SCALE: u32 = 0x84;
const SKEL_COUNT: u32 = 0x04;
const SKEL_BONES: u32 = 0x08;
const BONE_PARENT: u32 = 0x00;
const BONE_MATRIX: u32 = 0x0c;
const BONE_STRIDE: u32 = 0x10;
const MATRIX_ROW: u32 = 0x10;
const NO_PARENT: u32 = 0xffff_ffff;
const NO_ROOT_MESH: u32 = 0xffff_ffff;

/// Owner object vtable slots.
const OWNER_VTABLE: u32 = 0x0c;
const OWNER_NOTIFY_SLOT: u32 = 0x08;
const OWNER_ROOT_SLOT: u32 = 0xc0;
const OWNER_HAS_MATS_SLOT: u32 = 0xd0;
const OWNER_MATS_SLOT: u32 = 0xd8;

/// `gp`-relative literals and frame-rate struct.
const GP_DEG_TO_RAD: u32 = 0x2a8c;
const GP_FRAME_RATE: u32 = 0x2a74;
const FRAME_DIVISOR: u32 = 0x10;
const FRAME_VEL_SCALE: u32 = 0x14;

/// `MeshAnim_RandomizeNodes`: the model node list and the per-node fields.
const RAND_MODEL: u32 = 0x18;
const RAND_SPIN_SCALE: u32 = 0x20;
const RAND_AXIS: u32 = 0x1b0;
const RAND_SPIN: u32 = 0x330;
const RAND_VMAX: u32 = 0x390;
const RAND_VBASE: u32 = 0x3a0;
const RAND_VEL: u32 = 0x530;
const RAND_NODE_LIST: u32 = 0x80;
const RAND_NODE_COUNT: u32 = 0x04;
const RAND_MASK: u32 = 0x7f_ffff;
const RAND_ONE_BITS: u32 = 0x3f80_0000;
const RAND_HALF_BITS: u32 = 0x3f00_0000;
const RAND_NEG_ONE_BITS: u32 = 0xbf80_0000;

/// `IntersectInfo` / `InstancesMan` fields and static tables/matrix.
#[cfg(test)]
const INFO_SOURCE: u32 = 0x40;
#[cfg(test)]
const INFO_VALS: u32 = 0x44;
const INFO_TABLE: u32 = 0x84;
#[cfg(test)]
const INFO_MATRIX: u32 = 0x90;
const INFO_CLEAR_UPPER: u32 = 0x44;
const INFO_BYTES: u32 = 0x40;
const INFO_TABLE_CTOR: u32 = 0x0049_0af0;
const INFO_TABLE_CTOR_2: u32 = 0x0049_0ad0;
const INFO_TABLE_CTOR_3: u32 = 0x0049_0ab0;
const DEFAULT_MATRIX: u32 = 0x004f_f1a0;
const SAVE_SLOT: u32 = 0x08;
const LOAD_SLOT: u32 = 0x10;
const INSTANCE_BYTES: u32 = 0xa0;
const INSTANCE_FLAGS: u32 = 0x08;
const INSTANCE_RID: u32 = 0x78;
const INSTANCE_FLAG_IN_USE: u32 = 0x2000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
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
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
    c.bus.write128(a, q);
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

/// The old `{ i16 delta; i16; u32 fn }` virtual call with the object's vtable at `obj + vt_off`.
fn vcall4(
    c: &mut Cpu,
    obj_full: u64,
    vt_off: u32,
    slot_off: u32,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let obj = obj_full as u32;
    let vt = rd32(c, obj.wrapping_add(vt_off));
    let slot = VSlot::read(c, vt as u64, slot_off);
    let a0 = sx(obj.wrapping_add(slot.delta as u32));
    call_full(c, slot.func as u32, [a0, a1, a2, a3, 0, 0, 0, 0])
}

#[inline]
fn rows_at(c: &mut Cpu, a: u32) -> Mat4 {
    [
        rdq(c, a),
        rdq(c, a.wrapping_add(MATRIX_ROW)),
        rdq(c, a.wrapping_add(2 * MATRIX_ROW)),
        rdq(c, a.wrapping_add(3 * MATRIX_ROW)),
    ]
}

fn mat_to_bits(m: &Mat4) -> [[u32; 4]; 4] {
    std::array::from_fn(|r| std::array::from_fn(|col| m[r][col].0))
}

/// The old VU0 `mula`/`madda`/`madda`/`madd` row combination of a matrix by a vector.
fn row_combine(rows: Mat4, v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

fn mul_mat(a: Mat4, b: Mat4) -> Mat4 {
    std::array::from_fn(|k| row_combine(a, b[k]))
}

/// The bone matrix translation row scaled through the FPU multiply by `(s, s, s, 1)`.
fn scale_translation(row: V4, scale: FpuF32) -> V4 {
    let one = FpuF32::ONE;
    [
        VuF32((FpuF32(row[0].0) * scale).0),
        VuF32((FpuF32(row[1].0) * scale).0),
        VuF32((FpuF32(row[2].0) * scale).0),
        VuF32((FpuF32(row[3].0) * one).0),
    ]
}

/// Normalise a VU vector with `vrsqrt Q, vf0.w, sum` and `vmulq.xyzw`.
fn vnormalize(v: V4) -> V4 {
    let sq = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let norm = VuF32::madd(acc, VuF32::ONE, sq[3]);
    let inv = VuF32::rsqrt(VuF32::ONE, norm);
    [v[0] * inv, v[1] * inv, v[2] * inv, v[3] * inv]
}

/// The pure folded `Mat4_ToPosQuat` / `Quat_FromMatrix` core (row-major 4x4 matrix bits):
/// returns `(pos, quat)`, where `pos` is matrix row 3 and `quat` is the rotation quaternion.
fn mat4_to_pos_quat(m: &[[u32; 4]; 4]) -> ([u32; 4], [u32; 4]) {
    let pos = [m[3][0], m[3][1], m[3][2], m[3][3]];
    let one = FpuF32::ONE;
    let half = FpuF32(0x3f00_0000);
    let zero = FpuF32::ZERO;
    let el = |r: usize, col: usize| FpuF32(m[r][col]);
    let m00 = el(0, 0);
    let m11 = el(1, 1);
    let m22 = el(2, 2);
    let tr = (m00 + m11) + m22;
    let quat = if zero.lt(tr) {
        let s = (tr + one).sqrt();
        let w = s * half;
        let k = half.div(s);
        let x = (el(1, 2) - el(2, 1)) * k;
        let y = (el(2, 0) - el(0, 2)) * k;
        let z = (el(0, 1) - el(1, 0)) * k;
        [x.0, y.0, z.0, w.0]
    } else {
        let mut i = 0usize;
        if m00.lt(m11) {
            i = 1;
        }
        let mii = el(i, i);
        if mii.lt(m22) {
            i = 2;
        }
        let j = (i + 1) % 3;
        let k = (j + 1) % 3;
        let s = (((el(i, i) - el(j, j)) - el(k, k)) + one).sqrt();
        let qi = s * half;
        let scale = if s.eq_s(zero) { s } else { half.div(s) };
        let w = (el(j, k) - el(k, j)) * scale;
        let qj = (el(i, j) + el(j, i)) * scale;
        let qk = (el(i, k) + el(k, i)) * scale;
        let mut q = [0u32; 4];
        q[3] = w.0;
        q[i] = qi.0;
        q[j] = qj.0;
        q[k] = qk.0;
        q
    };
    (pos, quat)
}

// --- MeshAnim_ctor_2 (0x351b40). ----------------------------------------------------------------

/// `MeshAnim* MeshAnim_ctor_2(MeshAnim* self, int list, Node* model, MeshAnimDef* def,
/// Source* src, Owner* owner)` (0x351b40): construct the kind-0xb world object, install the
/// `MeshAnim` vtable, copy the def's parameters (turning the degree/second spin into radians per
/// tick), resolve the root owner/model, build every bone's local bind matrix (owner bone matrices
/// or local matrices from the skeleton chain and model scale), store each as position and
/// quaternion, notify the constructing owner, copy the two def vectors (second one pushed along
/// the source), update the model flags and randomise the nodes. Returns the whole incoming
/// `self`.
pub fn mesh_anim_ctor_2(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    model_full: u64,
    def_full: u64,
    src_full: u64,
    owner_full: u64,
) -> R<u64> {
    let this = self_full as u32;
    let def = def_full as u32;
    call_full(
        c,
        WORLD_OBJ_CTOR,
        [self_full, a1_full, 0x0b, model_full, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(NODE_VTABLE), MESH_ANIM_VTABLE);
    // The two 24-step array-constructor countdown loops have no effect besides cycles.

    let type_word = rd32(c, def.wrapping_add(DEF_TYPE));
    wr32(c, this.wrapping_add(MA_TYPE), type_word);
    let deg_to_rad = rdf(c, (c.g[GP][0] as u32).wrapping_sub(GP_DEG_TO_RAD));
    let spin_rad = rdf(c, def.wrapping_add(DEF_ANGLE)) * deg_to_rad;
    let fade = rd32(c, def.wrapping_add(DEF_FADE_TIME));
    wr32(c, this.wrapping_add(MA_FADE_TIME), fade);
    let life = rd32(c, def.wrapping_add(DEF_LIFE));
    wr32(c, this.wrapping_add(MA_LIFE), life);
    let drag = rd32(c, def.wrapping_add(DEF_DRAG));
    wr32(c, this.wrapping_add(MA_DRAG), drag);
    call_full(c, WORLD_GET_SECONDS_PER_TICK, [0; 8])?;
    let spin = spin_rad * FpuF32(c.f[0]);
    wr32(c, this.wrapping_add(MA_SPIN), spin.0);
    let model = rd32(c, this.wrapping_add(NODE_MODEL));
    let skel = rd32(c, model.wrapping_add(MODEL_SKEL));

    // Pick the owner the bones hang off (the constructor owner, or the resolved model's owner)
    // and the default root matrix (model + 0x10).
    let mut owner = owner_full;
    let mut root = model.wrapping_add(MODEL_ROOT);
    let def_model = rd32(c, def.wrapping_add(DEF_MODEL));
    if def_model != NO_PARENT {
        let world = call_full(c, WORLD_GET_INSTANCE, [0; 8])? as u32;
        let resolved = world_resource(c, world, Resource::Instance, def_model);
        if resolved != 0 {
            let resolved_owner = c.lw(resolved.wrapping_add(0x0c));
            if resolved_owner != 0 {
                owner = resolved_owner;
            }
        }
    }

    // The owner's root matrix / bone matrices, or local matrices built from the skeleton.
    let mut local_matrices = true;
    let mut mats_ptr = 0u32;
    if owner != 0 {
        let root_v = vcall4(c, owner, OWNER_VTABLE, OWNER_ROOT_SLOT, 0, 0, 0)?;
        root = root_v as u32;
        let has_mats = vcall4(c, owner, OWNER_VTABLE, OWNER_HAS_MATS_SLOT, 0, 0, 0)?;
        if has_mats != 0 {
            let mats_v = vcall4(c, owner, OWNER_VTABLE, OWNER_MATS_SLOT, 0, 0, 0)?;
            let bone = rd32(c, def.wrapping_add(DEF_BONE));
            if bone == NO_ROOT_MESH {
                local_matrices = false;
                mats_ptr = mats_v as u32;
            } else {
                root = (mats_v as u32).wrapping_add(bone.wrapping_shl(6));
                local_matrices = true;
            }
        }
    }

    let mut local: Vec<Mat4> = Vec::new();
    if local_matrices {
        let model_now = rd32(c, this.wrapping_add(NODE_MODEL));
        let scale = rdf(c, model_now.wrapping_add(MODEL_SCALE));
        let bones = rd32(c, skel.wrapping_add(SKEL_BONES));
        let count = c.lw(skel.wrapping_add(SKEL_COUNT)) as i64;
        if count > 0 {
            local = vec![[[VuF32::ZERO; 4]; 4]; count as usize];
            let mut bone_ptr = bones;
            let mut i: i64 = 0;
            loop {
                let parent_word = rd32(c, bone_ptr.wrapping_add(BONE_PARENT));
                let is_root = parent_word == NO_PARENT;
                let bind_ptr = rd32(c, bone_ptr.wrapping_add(BONE_MATRIX));
                let bind = rows_at(c, bind_ptr);
                let scaled = [bind[0], bind[1], bind[2], scale_translation(bind[3], scale)];
                let parent_mat = if is_root {
                    rows_at(c, root)
                } else {
                    local[parent_word as usize]
                };
                local[i as usize] = mul_mat(parent_mat, scaled);
                i = sx((i as u32).wrapping_add(1)) as i64;
                let n = c.lw(skel.wrapping_add(SKEL_COUNT)) as i64;
                bone_ptr = bone_ptr.wrapping_add(BONE_STRIDE);
                if i >= n {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0035_1d70);
                }
            }
        }
    }

    // Store each bind matrix as its translation position and rotation quaternion.
    let count = c.lw(skel.wrapping_add(SKEL_COUNT)) as i64;
    if count > 0 {
        let mut slot = this;
        let mut src_ptr = mats_ptr;
        let mut i: i64 = 0;
        loop {
            let bits = if local_matrices {
                mat_to_bits(&local[i as usize])
            } else {
                let m = rows_at(c, src_ptr);
                mat_to_bits(&m)
            };
            let (pos, quat) = mat4_to_pos_quat(&bits);
            wrq(
                c,
                slot.wrapping_add(MA_POSITIONS),
                [VuF32(pos[0]), VuF32(pos[1]), VuF32(pos[2]), VuF32(pos[3])],
            );
            wrq(
                c,
                slot.wrapping_add(MA_QUATS),
                [
                    VuF32(quat[0]),
                    VuF32(quat[1]),
                    VuF32(quat[2]),
                    VuF32(quat[3]),
                ],
            );
            i = sx((i as u32).wrapping_add(1)) as i64;
            slot = slot.wrapping_add(0x10);
            if !local_matrices {
                src_ptr = src_ptr.wrapping_add(0x40);
            }
            let n = c.lw(skel.wrapping_add(SKEL_COUNT)) as i64;
            if i >= n {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_2008);
            }
        }
    }

    if owner_full != 0 {
        vcall4(c, owner_full, OWNER_VTABLE, OWNER_NOTIFY_SLOT, 3, 0, 0)?;
    }

    // The two def vectors; the second receives the source's scaled velocity.
    let a = [
        rd32(c, def.wrapping_add(DEF_VEC_A)),
        rd32(c, def.wrapping_add(DEF_VEC_A + 4)),
        rd32(c, def.wrapping_add(DEF_VEC_A + 8)),
    ];
    wrq(
        c,
        this.wrapping_add(MA_VEC_A),
        [VuF32(a[0]), VuF32(a[1]), VuF32(a[2]), VuF32::ZERO],
    );
    let b = [
        rd32(c, def.wrapping_add(DEF_VEC_B)),
        rd32(c, def.wrapping_add(DEF_VEC_B + 4)),
        rd32(c, def.wrapping_add(DEF_VEC_B + 8)),
    ];
    wrq(
        c,
        this.wrapping_add(MA_VEC_B),
        [VuF32(b[0]), VuF32(b[1]), VuF32(b[2]), VuF32::ZERO],
    );
    if src_full != 0 {
        let src = src_full as u32;
        let abs_s = rdf(c, src.wrapping_add(0x30)).abs();
        let v = rdq(c, src.wrapping_add(0x10));
        let abs_s = VuF32(abs_s.0);
        let scaled1 = [v[0] * abs_s, v[1] * abs_s, v[2] * abs_s, v[3] * abs_s];
        let vel_scale = VuF32(rd32(c, def.wrapping_add(DEF_VEL_SCALE)));
        let scaled2 = [
            scaled1[0] * vel_scale,
            scaled1[1] * vel_scale,
            scaled1[2] * vel_scale,
            scaled1[3] * vel_scale,
        ];
        let old = rdq(c, this.wrapping_add(MA_VEC_B));
        wrq(
            c,
            this.wrapping_add(MA_VEC_B),
            [
                old[0] + scaled2[0],
                old[1] + scaled2[1],
                old[2] + scaled2[2],
                old[3] + scaled2[3],
            ],
        );
    }

    // Model flags: clear 2 and 0x60, set 4.
    let model1 = rd32(c, this.wrapping_add(NODE_MODEL));
    let flags1 = rd32(c, model1.wrapping_add(MODEL_FLAGS));
    wr32(c, model1.wrapping_add(MODEL_FLAGS), (flags1 & !2) | 4);
    let model2 = rd32(c, this.wrapping_add(NODE_MODEL));
    let flags2 = rd32(c, model2.wrapping_add(MODEL_FLAGS));
    wr32(c, model2.wrapping_add(MODEL_FLAGS), flags2 & !0x60);

    call_full(
        c,
        MESH_ANIM_RANDOMIZE_NODES,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(self_full)
}

// --- IntersectInfo_Clear (0x3513d0). -----------------------------------------------------------

/// `void IntersectInfo_Clear(IntersectInfo* self)` (0x3513d0): clear the two 0x40-byte blocks
/// at `+0` and `+0x44` with `MEM_fill`, then the word between them at `+0x40`.
pub fn intersect_info_clear(c: &mut Cpu, this_full: u64, a3_full: u64) -> R<()> {
    let this = this_full as u32;
    c.lend_span(this, INFO_BYTES, |c| {
        call_full(
            c,
            MEM_FILL,
            [this_full, 0, INFO_BYTES as u64, a3_full, 0, 0, 0, 0],
        )
    })?;
    let upper = sx(this.wrapping_add(INFO_CLEAR_UPPER));
    c.lend_span(this.wrapping_add(INFO_CLEAR_UPPER), INFO_BYTES, |c| {
        call_full(
            c,
            MEM_FILL,
            [upper, 0, INFO_BYTES as u64, a3_full, 0, 0, 0, 0],
        )
    })?;
    with_frame(c, this, |f| f.record = 0);
    Ok(())
}

// --- MeshAnim_RandomizeNodes (0x352230). -------------------------------------------------------

/// `void MeshAnim_RandomizeNodes(MeshAnim* self)` (0x352230): for every node of the model,
/// give the debris a random spin (`spinScale * (0.5 + 0.5 * rand[0,1))`) and a normalised random
/// axis (`(2*rand-1)` per axis, stored in `(y, z, x, 0)` lane order); then give each node a
/// velocity: `vbase * velocityScale + (vmax * (rand[0,1)-1) / frameDivisor)` with the x/y sign
/// from another random bit.
pub fn mesh_anim_randomize_nodes(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let model = rd32(c, this.wrapping_add(RAND_MODEL));
    let nodes = rd32(c, model.wrapping_add(RAND_NODE_LIST));
    let count = c.lw(nodes.wrapping_add(RAND_NODE_COUNT)) as i64;
    let mut seen: i64 = 0;
    if count > 0 {
        let half = FpuF32(RAND_HALF_BITS);
        let one = FpuF32(RAND_ONE_BITS);
        let neg_one = FpuF32(RAND_NEG_ONE_BITS);
        let mut slot = this;
        let mut spin_ptr = this.wrapping_add(RAND_SPIN);
        loop {
            seen = sx((seen as u32).wrapping_add(1)) as i64;
            let rand_bits = |v: u32| FpuF32((v & RAND_MASK) | RAND_ONE_BITS);
            let r = call_full(c, MESH_RAND, [0; 8])? as u32;
            let spin =
                rdf(c, this.wrapping_add(RAND_SPIN_SCALE)) * (((rand_bits(r) - one) * half) + half);
            wr32(c, spin_ptr, spin.0);

            let r = call_full(c, MESH_RAND, [0; 8])? as u32;
            let t = rand_bits(r) - one;
            let y = (t + t) + neg_one;
            let r = call_full(c, MESH_RAND, [0; 8])? as u32;
            let t = rand_bits(r) - one;
            let z = (t + t) + neg_one;
            let r = call_full(c, MESH_RAND, [0; 8])? as u32;
            let t = rand_bits(r) - one;
            let x = (t + t) + neg_one;
            let axis = [VuF32(y.0), VuF32(z.0), VuF32(x.0), VuF32::ZERO];
            let normalized = vnormalize(axis);
            wrq(c, slot.wrapping_add(RAND_AXIS), normalized);

            let n = c.lw(nodes.wrapping_add(RAND_NODE_COUNT)) as i64;
            let more = seen < n;
            slot = slot.wrapping_add(0x10);
            spin_ptr = spin_ptr.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_22b0);
            }
        }
    }

    let count_word = c.lw(nodes.wrapping_add(RAND_NODE_COUNT));
    let count_v = count_word as i64;
    let mut index: i64 = 0;
    if count_v > 0 {
        let one = FpuF32(RAND_ONE_BITS);
        let mut slot = this;
        loop {
            // vx
            let vmax_x = rdf(c, this.wrapping_add(RAND_VMAX));
            let r = call_full(c, MESH_RAND, [0; 8])? as u32;
            let rate = rd32(c, (c.g[GP][0] as u32).wrapping_add(GP_FRAME_RATE));
            let inv_div = one.div(FpuF32::from_i32(
                rd32(c, rate.wrapping_add(FRAME_DIVISOR)) as i32
            ));
            let rf = FpuF32((r & RAND_MASK) | RAND_ONE_BITS);
            let mag = (vmax_x * (rf - one)) * inv_div;
            let sign = call_full(c, MESH_RAND, [0; 8])? as u32;
            let vx = if (sign & 1) != 0 {
                FpuF32(mag.0 ^ 0x8000_0000)
            } else {
                mag
            };

            // vy
            let vmax_y = rdf(c, this.wrapping_add(RAND_VMAX + 4));
            let r = call_full(c, MESH_RAND, [0; 8])? as u32;
            let rate = rd32(c, (c.g[GP][0] as u32).wrapping_add(GP_FRAME_RATE));
            let inv_div = one.div(FpuF32::from_i32(
                rd32(c, rate.wrapping_add(FRAME_DIVISOR)) as i32
            ));
            let rf = FpuF32((r & RAND_MASK) | RAND_ONE_BITS);
            let mag = (vmax_y * (rf - one)) * inv_div;
            let sign = call_full(c, MESH_RAND, [0; 8])? as u32;
            let vy = if (sign & 1) != 0 {
                FpuF32(mag.0 ^ 0x8000_0000)
            } else {
                mag
            };

            // vz and the base velocity
            let vmax_z = rdf(c, this.wrapping_add(RAND_VMAX + 8));
            index = sx((index as u32).wrapping_add(1)) as i64;
            let r = call_full(c, MESH_RAND, [0; 8])? as u32;
            let rate = rd32(c, (c.g[GP][0] as u32).wrapping_add(GP_FRAME_RATE));
            let divisor = FpuF32::from_i32(rd32(c, rate.wrapping_add(FRAME_DIVISOR)) as i32);
            let vel_scale = VuF32(rd32(c, rate.wrapping_add(FRAME_VEL_SCALE)));
            let rf = FpuF32((r & RAND_MASK) | RAND_ONE_BITS);
            let inv_div = one.div(divisor);
            let vbase = rdq(c, this.wrapping_add(RAND_VBASE));
            let base = [
                vbase[0] * vel_scale,
                vbase[1] * vel_scale,
                vbase[2] * vel_scale,
                vbase[3] * vel_scale,
            ];
            let vz = (vmax_z * (rf - one)) * inv_div;
            let offset = [VuF32(vx.0), VuF32(vy.0), VuF32(vz.0), VuF32::ZERO];
            wrq(
                c,
                slot.wrapping_add(RAND_VEL),
                [
                    base[0] + offset[0],
                    base[1] + offset[1],
                    base[2] + offset[2],
                    base[3] + offset[3],
                ],
            );

            let n = c.lw(nodes.wrapping_add(RAND_NODE_COUNT)) as i64;
            let more = index < n;
            slot = slot.wrapping_add(0x10);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_23b8);
            }
        }
    }
    Ok(if count_v <= 0 { count_word } else { 0 })
}

// --- MeshAnim_v01 (0x352208). ------------------------------------------------------------------

/// `void MeshAnim_v01(MeshAnim* self, int flags)` (0x352208): restore the `MeshAnim` vtable,
/// then run the base `WorldObj` destructor with the forwarded `flags` (and the caller's live
/// `a2`/`a3` lanes).
pub fn mesh_anim_v01(
    c: &mut Cpu,
    this_full: u64,
    flags_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<()> {
    let this = this_full as u32;
    wr32(c, this.wrapping_add(NODE_VTABLE), MESH_ANIM_VTABLE);
    call_full(
        c,
        WORLD_OBJ_DTOR,
        [this_full, flags_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- InstancesMan_CopyInstance (0x351270). -----------------------------------------------------

/// `void InstancesMan_CopyInstance(InstancesMan* self, Instance* dst, Instance* src)`
/// (0x351270): copy the 0xa0-byte instance from `src` to `dst`, keeping `dst`'s own `+0x78`
/// word and setting flag `0x2000`. Returns the live `v0` the old body leaves (`flags | 0x2000`).
pub fn instances_man_copy_instance(
    c: &mut Cpu,
    dst_full: u64,
    src_full: u64,
    a3_full: u64,
) -> R<u64> {
    let dst = dst_full as u32;
    let saved = rd32(c, dst.wrapping_add(INSTANCE_RID));
    call_full(
        c,
        MEM_COPY,
        [
            dst_full,
            src_full,
            INSTANCE_BYTES as u64,
            a3_full,
            0,
            0,
            0,
            0,
        ],
    )?;
    let flags = rd32(c, dst.wrapping_add(INSTANCE_FLAGS));
    wr32(c, dst.wrapping_add(INSTANCE_RID), saved);
    let updated = flags | INSTANCE_FLAG_IN_USE;
    wr32(c, dst.wrapping_add(INSTANCE_FLAGS), updated);
    Ok(sx(updated))
}

// --- IntersectInfo_ctor (0x351330). ------------------------------------------------------------

/// `IntersectInfo* IntersectInfo_ctor(IntersectInfo* self, void* src, float r)` (0x351330):
/// clear the info, set its source, then evaluate it with the input float in `f12`. Every call
/// gets the constructor's `src` and live `a2`/`a3` lanes. Returns the whole incoming `self`.
pub fn intersect_info_ctor(
    c: &mut Cpu,
    self_full: u64,
    src_full: u64,
    r: FpuF32,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    let this = self_full as u32;
    wr32(c, this.wrapping_add(INFO_TABLE), INFO_TABLE_CTOR);
    call_full(
        c,
        INTERSECT_INFO_CLEAR,
        [self_full, src_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        INTERSECT_INFO_SET_SOURCE,
        [self_full, src_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    c.f[12] = r.0;
    call_full(
        c,
        INTERSECT_INFO_EVALUATE,
        [self_full, src_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    Ok(self_full)
}

// --- IntersectInfo_SaveChannels / LoadChannels (0x351410 / 0x351448). --------------------------

/// `void IntersectInfo_SaveChannels(IntersectInfo* self, Obj** obj)` (0x351410): save `0x40`
/// bytes from `self` through the object's virtual slot at `vt+8` (`a0 = obj + delta`,
/// `a1 = self`, `a2 = 0x40`, `a3 = obj`).
pub fn intersect_info_save_channels(c: &mut Cpu, self_full: u64, obj_full: u64) -> R<()> {
    let this = self_full as u32;
    let _ = c.peek_span(this, INFO_BYTES, |c| {
        vcall4(
            c,
            obj_full,
            0,
            SAVE_SLOT,
            self_full,
            INFO_BYTES as u64,
            obj_full,
        )
    })?;
    Ok(())
}

/// `void IntersectInfo_LoadChannels(IntersectInfo* self, Obj** obj)` (0x351448): the load twin
/// of [`intersect_info_save_channels`], using the slot at `vt+0x10`.
pub fn intersect_info_load_channels(c: &mut Cpu, self_full: u64, obj_full: u64) -> R<()> {
    let this = self_full as u32;
    let _ = c.lend_span(this, INFO_BYTES, |c| {
        vcall4(
            c,
            obj_full,
            0,
            LOAD_SLOT,
            self_full,
            INFO_BYTES as u64,
            obj_full,
        )
    })?;
    Ok(())
}

// --- IntersectInfo_ctor_2 (0x351480). ----------------------------------------------------------

/// `IntersectInfo* IntersectInfo_ctor_2(IntersectInfo* self, Obj* obj, float r)` (0x351480):
/// run the plain constructor (forwarding `obj` as its source and the live `a2`/`a3` lanes),
/// install the matrix table at `+0x84`, copy the 0x40-byte default matrix from `0x4ff1a0` into
/// `self+0x90`, store `obj` at `+0x40`, and evaluate the matrix with `r` in `f12`. Returns the
/// whole incoming `self`.
pub fn intersect_info_ctor_2(
    c: &mut Cpu,
    self_full: u64,
    obj_full: u64,
    r: FpuF32,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    let this = self_full as u32;
    c.f[12] = r.0;
    call_full(
        c,
        INTERSECT_INFO_CTOR,
        [self_full, obj_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(INFO_TABLE), INFO_TABLE_CTOR_2);
    let rows = [
        rdq(c, DEFAULT_MATRIX),
        rdq(c, DEFAULT_MATRIX.wrapping_add(0x10)),
        rdq(c, DEFAULT_MATRIX.wrapping_add(0x20)),
        rdq(c, DEFAULT_MATRIX.wrapping_add(0x30)),
    ];
    with_frame_matrix(c, this, |m| {
        for (i, row) in rows.into_iter().enumerate() {
            for (j, lane) in row.into_iter().enumerate() {
                m.matrix[4 * i + j] = f32::from_bits(lane.0);
            }
        }
    });
    with_frame(c, this, |f| f.record = obj_full as u32);
    c.f[12] = r.0;
    call_full(
        c,
        INTERSECT_INFO_EVALUATE_MATRIX,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(self_full)
}

// --- IntersectInfo_ctor_3 (0x351a10). ----------------------------------------------------------

/// `IntersectInfo* IntersectInfo_ctor_3(IntersectInfo* self, void* src, float r)` (0x351a10):
/// run the plain constructor (forwarding `src` and the live `a2`/`a3` lanes), install the channel
/// table at `+0x84` and evaluate the channels with `r` in `f12`. Returns the whole incoming
/// `self`.
pub fn intersect_info_ctor_3(
    c: &mut Cpu,
    self_full: u64,
    src_full: u64,
    r: FpuF32,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    let this = self_full as u32;
    c.f[12] = r.0;
    call_full(
        c,
        INTERSECT_INFO_CTOR,
        [self_full, src_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(INFO_TABLE), INFO_TABLE_CTOR_3);
    c.f[12] = r.0;
    call_full(
        c,
        INTERSECT_INFO_EVALUATE_CHANNELS,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    // Adopt the frame after the last raw write.
    c.object::<AnimFrame>(this);
    Ok(self_full)
}

// --- IntersectInfo_EvaluateChannels (0x351a60). ------------------------------------------------

/// `void IntersectInfo_EvaluateChannels(IntersectInfo* self)` (0x351a60): tail-call
/// `IntersectInfo_Evaluate(self)` with the caller's live argument lanes (and `f12` untouched).
pub fn intersect_info_evaluate_channels(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<()> {
    let _ = call_full(
        c,
        INTERSECT_INFO_EVALUATE,
        [this_full, a1_full, a2_full, a3_full, 0, 0, 0, 0],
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

fn a_mesh_anim_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mesh_anim_ctor_2(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_u64(c, ra, r);
}

fn a_intersect_info_clear(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_clear(c, arg64(c, 0), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_mesh_anim_randomize_nodes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mesh_anim_randomize_nodes(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_mesh_anim_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mesh_anim_v01(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_instances_man_copy_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = instances_man_copy_instance(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_intersect_info_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_ctor(
        c,
        arg64(c, 0),
        arg64(c, 1),
        farg(c, 0),
        arg64(c, 2),
        arg64(c, 3),
    );
    done_u64(c, ra, r);
}

fn a_intersect_info_save_channels(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_save_channels(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_intersect_info_load_channels(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_load_channels(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_intersect_info_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_ctor_2(
        c,
        arg64(c, 0),
        arg64(c, 1),
        farg(c, 0),
        arg64(c, 2),
        arg64(c, 3),
    );
    done_u64(c, ra, r);
}

fn a_intersect_info_ctor_3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_ctor_3(
        c,
        arg64(c, 0),
        arg64(c, 1),
        farg(c, 0),
        arg64(c, 2),
        arg64(c, 3),
    );
    done_u64(c, ra, r);
}

fn a_intersect_info_evaluate_channels(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_evaluate_channels(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_1b40, a_mesh_anim_ctor_2, "MeshAnim_ctor_2"),
    (0x0035_13d0, a_intersect_info_clear, "IntersectInfo_Clear"),
    (
        0x0035_2230,
        a_mesh_anim_randomize_nodes,
        "MeshAnim_RandomizeNodes",
    ),
    (0x0035_2208, a_mesh_anim_v01, "MeshAnim_v01"),
    (
        0x0035_1270,
        a_instances_man_copy_instance,
        "InstancesMan_CopyInstance",
    ),
    (0x0035_1330, a_intersect_info_ctor, "IntersectInfo_ctor"),
    (
        0x0035_1410,
        a_intersect_info_save_channels,
        "IntersectInfo_SaveChannels",
    ),
    (
        0x0035_1448,
        a_intersect_info_load_channels,
        "IntersectInfo_LoadChannels",
    ),
    (0x0035_1480, a_intersect_info_ctor_2, "IntersectInfo_ctor_2"),
    (0x0035_1a10, a_intersect_info_ctor_3, "IntersectInfo_ctor_3"),
    (
        0x0035_1a60,
        a_intersect_info_evaluate_channels,
        "IntersectInfo_EvaluateChannels",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `instanceman_2`).
    const GATE: u32 = DATA + 0x2c80;
    const MAGIC: u32 = 0x5e22_0019;

    /// `v0` result word compared outside the stack window, and fake-mutation config.
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;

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

    fn mutate_cfg(c: &mut Cpu, off: u32) {
        let addr = c.bus.read32(CFG + off);
        if addr != 0 {
            let val = c.bus.read32(CFG + off + 4);
            c.bus.write32(addr, val);
        }
    }

    macro_rules! gated {
        ($fake:ident, $target:expr, $shard:ident, $slot:ident, $gen:ident, $mut_off:expr) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$gen);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
                if c.pc == ra {
                    mutate_cfg(c, $mut_off);
                }
            }
        };
    }

    /// The random source answers with a call-index sequence that reaches both sign bits of the
    /// velocity calculation (the generic fake-det result has a zero low nibble).
    fn fake_rand(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_rand), ssx3_ee::s10::f_003177f0__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, MESH_RAND, ra);
        if c.pc == ra {
            let n = c.bus.read32(CFG + 0x20);
            c.bus.write32(CFG + 0x20, n.wrapping_add(1));
            c.g[V0][0] = 0x0080_0000u64 ^ (n.wrapping_mul(0x9e37_79b9) as u64);
            mutate_cfg(c, 0);
        }
    }

    gated!(
        fake_world_obj_ctor,
        WORLD_OBJ_CTOR,
        s11,
        OVERRIDE_0034FB00,
        f_0034fb00__generated,
        0
    );
    gated!(
        fake_world_obj_dtor,
        WORLD_OBJ_DTOR,
        s11,
        OVERRIDE_0034FBF0,
        f_0034fbf0__generated,
        0
    );
    gated!(
        fake_clear,
        INTERSECT_INFO_CLEAR,
        s11,
        OVERRIDE_003513D0,
        f_003513d0__generated,
        0
    );
    gated!(
        fake_set_source,
        INTERSECT_INFO_SET_SOURCE,
        s11,
        OVERRIDE_00351398,
        f_00351398__generated,
        0
    );
    gated!(
        fake_evaluate,
        INTERSECT_INFO_EVALUATE,
        s11,
        OVERRIDE_00351538,
        f_00351538__generated,
        0
    );
    gated!(
        fake_ctor,
        INTERSECT_INFO_CTOR,
        s11,
        OVERRIDE_00351330,
        f_00351330__generated,
        0
    );
    gated!(
        fake_evaluate_matrix,
        INTERSECT_INFO_EVALUATE_MATRIX,
        s11,
        OVERRIDE_00351800,
        f_00351800__generated,
        8
    );
    gated!(
        fake_evaluate_channels,
        INTERSECT_INFO_EVALUATE_CHANNELS,
        s11,
        OVERRIDE_00351A60,
        f_00351a60__generated,
        8
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003177F0),
                fake_rand,
                prev_cell(fake_rand),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FB00),
                fake_world_obj_ctor,
                prev_cell(fake_world_obj_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FBF0),
                fake_world_obj_dtor,
                prev_cell(fake_world_obj_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003513D0),
                fake_clear,
                prev_cell(fake_clear),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00351398),
                fake_set_source,
                prev_cell(fake_set_source),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00351538),
                fake_evaluate,
                prev_cell(fake_evaluate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00351330),
                fake_ctor,
                prev_cell(fake_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00351800),
                fake_evaluate_matrix,
                prev_cell(fake_evaluate_matrix),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00351A60),
                fake_evaluate_channels,
                prev_cell(fake_evaluate_channels),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x10u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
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

    // --- MeshAnim_ctor_2. ---------------------------------------------------------------------
    // Fixture addresses (all inside DATA, away from the gate/result/cfg words).
    const C2_SELF: u32 = DATA + 0x20000;
    const C2_NODE: u32 = DATA + 0x21000;
    const C2_SKEL: u32 = DATA + 0x22000;
    const C2_BONES: u32 = DATA + 0x23000;
    const C2_BIND: u32 = DATA + 0x24000;
    const C2_DEF: u32 = DATA + 0x25000;
    const C2_SRC: u32 = DATA + 0x26000;
    const C2_OWNER: u32 = DATA + 0x27000;
    const C2_OWNER_VT: u32 = DATA + 0x28000;
    const C2_MODEL_OWNER: u32 = DATA + 0x29000;
    const C2_MODEL_OWNER_VT: u32 = DATA + 0x2a000;
    const C2_WORLD: u32 = DATA + 0x2b000;
    const C2_INST: u32 = DATA + 0x2b100;
    const C2_HDR: u32 = DATA + 0x2b200;
    const C2_TABLE: u32 = DATA + 0x2b300;
    const C2_ENTRIES: u32 = DATA + 0x2b400;
    const C2_SLOTS: u32 = DATA + 0x2b500;
    const C2_MODELS: u32 = DATA + 0x2b800;
    const C2_RATE: u32 = DATA + 0x2ba00;
    const RETURNS_ZERO: u32 = 0x0014_06c0;

    fn ctor_2_owner(c: &mut Cpu, r: &mut Rng, obj: u32, vt: u32, no_mats: bool) {
        c.bus.write32(obj + OWNER_VTABLE, vt);
        for (i, off) in [
            OWNER_NOTIFY_SLOT,
            OWNER_ROOT_SLOT,
            OWNER_HAS_MATS_SLOT,
            OWNER_MATS_SLOT,
        ]
        .into_iter()
        .enumerate()
        {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(vt + off, delta as u16);
            c.bus.write32(vt + off + 4, fakes::FAKE + 0x10 * i as u32);
        }
        if no_mats {
            c.bus.write32(vt + OWNER_HAS_MATS_SLOT + 4, RETURNS_ZERO);
        }
    }

    fn ctor_2_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        for i in 0..0x1b0u32 {
            put32(c, C2_SELF + 4 * i, r.next_u32());
        }
        let controlled = seed % 2 == 0;
        let group = seed / 2;
        let count = match group % 7 {
            0 => 0i32,
            1 => -1,
            2 => 1,
            3 => 2,
            4 => 3,
            5 => 4,
            _ => 5,
        };
        let low = if seed % 3 == 0 {
            0x7fu32
        } else {
            r.next_u32() & 0x7f
        };
        put32(c, C2_NODE + MODEL_FLAGS, 0x100 | low);
        if controlled {
            let id = [
                1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
            ];
            for (i, v) in id.iter().enumerate() {
                put32(c, C2_NODE + MODEL_ROOT + 4 * i as u32, v.to_bits());
            }
        } else {
            for i in 0..16u32 {
                put32(c, C2_NODE + MODEL_ROOT + 4 * i, r.f32(3.0));
            }
        }
        put32(c, C2_NODE + MODEL_SKEL, C2_SKEL);
        put32(
            c,
            C2_NODE + MODEL_SCALE,
            if controlled {
                1.0f32.to_bits()
            } else {
                r.f32(2.0)
            },
        );
        put32(c, C2_SKEL + SKEL_COUNT, count as u32);
        put32(c, C2_SKEL + SKEL_BONES, C2_BONES);
        let diag_patterns: [[f32; 3]; 5] = [
            [1.0, 1.0, 1.0],
            [-1.0, -1.0, -1.0],
            [1.0, -2.0, -2.0],
            [-2.0, 1.0, -2.0],
            [-2.0, -2.0, 1.0],
        ];
        for i in 0..5u32 {
            let parent = if controlled {
                NO_PARENT
            } else if i == 0 || r.next_u32() % 3 == 0 {
                NO_PARENT
            } else {
                r.next_u32() % i
            };
            put32(c, C2_BONES + BONE_STRIDE * i + BONE_PARENT, parent);
            put32(
                c,
                C2_BONES + BONE_STRIDE * i + BONE_MATRIX,
                C2_BIND + 0x40 * i,
            );
            if controlled {
                let pat = (group as usize + i as usize) % 5;
                let d = diag_patterns[pat];
                for row in 0..4u32 {
                    for col in 0..4u32 {
                        let bits = if row == col && row < 3 {
                            d[row as usize].to_bits()
                        } else if row == 3 && col == 3 {
                            1.0f32.to_bits()
                        } else {
                            r.f32(2.0)
                        };
                        put32(c, C2_BIND + 0x40 * i + 0x10 * row + 4 * col, bits);
                    }
                }
            } else {
                for k in 0..16u32 {
                    put32(c, C2_BIND + 0x40 * i + 4 * k, r.f32(2.0));
                }
            }
        }
        for i in 0..0x0fu32 {
            put32(c, C2_DEF + 4 * i, r.f32(100.0));
        }
        for i in 0..0x10u32 {
            put32(c, C2_SRC + 4 * i, r.f32(10.0));
        }
        ctor_2_owner(
            c,
            r,
            C2_OWNER,
            C2_OWNER_VT,
            !controlled && (seed / 5) % 3 == 0,
        );
        ctor_2_owner(
            c,
            r,
            C2_MODEL_OWNER,
            C2_MODEL_OWNER_VT,
            !controlled && (seed / 7) % 3 == 0,
        );
        put32(c, GAME_GP + 0x16c8, C2_INST);
        put32(c, C2_INST, C2_HDR);
        hold_live::<World>(c, C2_INST);
        put32(c, C2_HDR + 8, C2_TABLE);
        for i in 0..4u32 {
            let entry = C2_ENTRIES + 0x40 * i;
            put32(c, C2_TABLE + 4 * i, entry);
            put32(c, entry + 0x1c, C2_SLOTS + 0x40 * i);
            for j in 0..4u32 {
                let model = C2_MODELS + 0x20 * (4 * i + j);
                let word = ((model >> 2) << 8) | (r.next_u32() & 0xff);
                put32(c, C2_SLOTS + 0x40 * i + 4 * j, word);
                put32(c, model + 0x0c, 0);
            }
        }
        let entry_idx = (seed / 13) % 4;
        let slot_idx = (seed / 17) % 4;
        let target_model = C2_MODELS + 0x20 * (4 * entry_idx + slot_idx);
        let (def_model, def_bone, owner_addr) = if controlled {
            (NO_PARENT, NO_PARENT, 0u32)
        } else {
            let mode = (seed / 5) % 4;
            match mode {
                0 => put32(c, C2_TABLE + 4 * entry_idx, 0),
                1 => put32(
                    c,
                    C2_SLOTS + 0x40 * entry_idx + 4 * slot_idx,
                    r.next_u32() & 0xff,
                ),
                2 => {}
                _ => put32(c, target_model + 0x0c, C2_MODEL_OWNER),
            }
            let bone = if (seed / 7) % 3 == 0 {
                NO_PARENT
            } else {
                r.next_u32() % 24
            };
            let owner = if seed % 3 == 0 { 0u32 } else { C2_OWNER };
            ((slot_idx << 8) | entry_idx, bone, owner)
        };
        put32(c, C2_DEF + DEF_MODEL, def_model);
        put32(c, C2_DEF + DEF_BONE, def_bone);
        put32(c, C2_SELF + NODE_MODEL, C2_NODE);
        put32(
            c,
            GAME_GP.wrapping_sub(GP_DEG_TO_RAD),
            0.017_453_292f32.to_bits(),
        );
        put32(c, GAME_GP.wrapping_sub(0x848), C2_WORLD);
        let secs = [1.0f32 / 60.0, 1.0 / 30.0, 1.0 / 120.0][(seed % 3) as usize];
        put32(c, C2_WORLD + 0x14, secs.to_bits());
        put32(c, GAME_GP + GP_FRAME_RATE, C2_RATE);
        put32(
            c,
            C2_RATE + FRAME_DIVISOR,
            match seed % 4 {
                0 => 30,
                1 => 60,
                2 => 120,
                _ => 1 + r.next_u32() % 200,
            },
        );
        put32(c, C2_RATE + FRAME_VEL_SCALE, r.f32(2.0));
        let src_addr = if seed % 4 == 0 {
            0
        } else if seed % 13 == 0 {
            C2_SELF + MA_VEC_B
        } else {
            C2_SRC
        };
        let src_full = if src_addr == 0 {
            0
        } else {
            high_bits(r, seed / 11) | src_addr as u64
        };
        let owner_full = if owner_addr == 0 {
            0
        } else {
            high_bits(r, seed / 7) | owner_addr as u64
        };
        c.pc = 0x0035_1b40;
        c.g[A0][0] = high_bits(r, seed) | C2_SELF as u64;
        c.g[A1][0] = full64(r);
        c.g[A2][0] = high_bits(r, seed / 2) | C2_NODE as u64;
        c.g[A3][0] = high_bits(r, seed / 3) | C2_DEF as u64;
        c.g[T0][0] = src_full;
        c.g[T1][0] = owner_full;
        c.g[T2][0] = 0;
        c.g[T3][0] = 0;
    }

    fn ctor_2_map(c: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
        match rec[0] as u32 {
            0x0031_b748 | 0x0031_b7a8 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, rec),
        }
    }

    pair_u64!(
        old_mesh_anim_ctor_2,
        new_mesh_anim_ctor_2,
        ssx3_ee::s11::f_00351b40__generated,
        a_mesh_anim_ctor_2
    );

    #[test]
    fn mesh_anim_ctor_2_boundary() {
        fakes::boundary_mapped(
            old_mesh_anim_ctor_2,
            new_mesh_anim_ctor_2,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_1b40);
                ctor_2_fixture(c, &mut r, seed);
            },
            ctor_2_map,
            &[],
        );
    }

    // --- IntersectInfo_Clear. -----------------------------------------------------------------
    // Branches: none (two real MEM_fill calls and the between-word clear); self high bits and
    // the forwarded live `a3` lane are checked.

    pair_void!(
        old_intersect_info_clear,
        new_intersect_info_clear,
        ssx3_ee::s11::f_003513d0__generated,
        a_intersect_info_clear
    );

    #[test]
    fn intersect_info_clear_boundary() {
        fakes::boundary_mapped(
            old_intersect_info_clear,
            new_intersect_info_clear,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_13d0);
                let info = DATA + 0x20000;
                fill(c, &mut r, info, 0x100 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | info as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MeshAnim_RandomizeNodes. --------------------------------------------------------------
    // Branches: node count zero, negative and positive (1..5); per node the spin range, the three
    // axis ranges, sign bits for vx/vy (both negative and positive from the deterministic fake
    // RNG), divisor classes 30/60/120/random and variable velocity scale; event back edges are
    // not reached at 60 Hz. The fake RNG answers from the call index, so both sides see the same
    // sequence. No typed-only branch.

    pair_u64!(
        old_mesh_anim_randomize_nodes,
        new_mesh_anim_randomize_nodes,
        ssx3_ee::s11::f_00352230__generated,
        a_mesh_anim_randomize_nodes
    );

    #[test]
    fn mesh_anim_randomize_nodes_boundary() {
        fakes::boundary_mapped(
            old_mesh_anim_randomize_nodes,
            new_mesh_anim_randomize_nodes,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_2230);
                let this = DATA + 0x20000;
                let model = DATA + 0x21000;
                let nodes = DATA + 0x22000;
                let rate = DATA + 0x23000;
                let count = match seed % 7 {
                    0 => 0i32,
                    1 => -1,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    _ => 5,
                };
                fill(c, &mut r, this, 0x700 / 4);
                put32(c, this + RAND_MODEL, model);
                put32(c, model + RAND_NODE_LIST, nodes);
                put32(c, nodes + RAND_NODE_COUNT, count as u32);
                put32(c, this + RAND_SPIN_SCALE, r.f32(4.0));
                for k in 0..3u32 {
                    put32(c, this + RAND_VMAX + 4 * k, r.f32(20.0));
                }
                for k in 0..4u32 {
                    put32(c, this + RAND_VBASE + 4 * k, r.f32(2.0));
                }
                put32(c, GAME_GP + GP_FRAME_RATE, rate);
                put32(
                    c,
                    rate + FRAME_DIVISOR,
                    match seed % 4 {
                        0 => 30,
                        1 => 60,
                        2 => 120,
                        _ => 1 + r.next_u32() % 200,
                    },
                );
                put32(c, rate + FRAME_VEL_SCALE, r.f32(2.0));
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MeshAnim_v01. ------------------------------------------------------------------------
    // Branches: none inside (vtable store then the gated destructor call); flag/full lanes and
    // high bits in `self` are forwarded to the callee.

    pair_void!(
        old_mesh_anim_v01,
        new_mesh_anim_v01,
        ssx3_ee::s11::f_00352208__generated,
        a_mesh_anim_v01
    );

    #[test]
    fn mesh_anim_v01_boundary() {
        fakes::boundary_mapped(
            old_mesh_anim_v01,
            new_mesh_anim_v01,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_2208);
                let this = DATA + 0x20000;
                fill(c, &mut r, this, 0x80 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ((seed as u64) & 3);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- InstancesMan_CopyInstance. -----------------------------------------------------------
    // Branches: none (real 0xa0-byte MEM_copy); `dst`/`src` high bits and live `a3` forwarded,
    // `dst` == `src` on every seventh seed and `dst`/`src` overlap on every fifth; the kept
    // `+0x78` word and the flag word read after the copy are compared, and the live `v0`.

    pair_u64!(
        old_instances_man_copy_instance,
        new_instances_man_copy_instance,
        ssx3_ee::s11::f_00351270__generated,
        a_instances_man_copy_instance
    );

    #[test]
    fn instances_man_copy_instance_boundary() {
        fakes::boundary_mapped(
            old_instances_man_copy_instance,
            new_instances_man_copy_instance,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_1270);
                let dst_base = DATA + 0x20000;
                let src_base = DATA + 0x21000;
                let (dst, src) = if seed % 7 == 0 {
                    (dst_base, dst_base)
                } else if seed % 5 == 0 {
                    (dst_base, dst_base.wrapping_sub(0x10))
                } else {
                    (dst_base, src_base)
                };
                fill(c, &mut r, dst_base, 0x120 / 4);
                fill(c, &mut r, src_base, 0x120 / 4);
                put32(c, dst + INSTANCE_RID, r.next_u32());
                put32(c, src + INSTANCE_FLAGS, r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | dst as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | src as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IntersectInfo_ctor. ------------------------------------------------------------------
    // Branches: none (table store, gated Clear/SetSource/Evaluate); source and live `a2`/`a3`
    // lanes forwarded to every call, `f12` set only before Evaluate, and optional cfg-driven
    // mutations from the fake callees prove the table store happens before the calls.

    pair_u64!(
        old_intersect_info_ctor,
        new_intersect_info_ctor,
        ssx3_ee::s11::f_00351330__generated,
        a_intersect_info_ctor
    );

    #[test]
    fn intersect_info_ctor_boundary() {
        fakes::boundary_mapped(
            old_intersect_info_ctor,
            new_intersect_info_ctor,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_1330);
                let info = DATA + 0x20000;
                let src = DATA + 0x21000;
                fill(c, &mut r, info, 0x100 / 4);
                fill(c, &mut r, src, 0x40 / 4);
                let mut_addr = match seed % 4 {
                    1 => info + INFO_TABLE,
                    2 => info + INFO_SOURCE,
                    3 => info + INFO_VALS,
                    _ => 0,
                };
                if mut_addr != 0 {
                    put32(c, CFG, mut_addr);
                    put32(c, CFG + 4, r.next_u32());
                }
                c.pc = 0x0035_1330;
                c.g[A0][0] = high_bits(&mut r, seed) | info as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IntersectInfo_SaveChannels / LoadChannels. -------------------------------------------
    // Branches: none (virtual slot call); signed delta extremes (0, +4, -4, 0x7ffc, -0x8000,
    // random aligned), high bits in both `self` and `obj`, `a1=obj`, `a2=0x40`, `a3=obj`.

    pair_void!(
        old_intersect_info_save_channels,
        new_intersect_info_save_channels,
        ssx3_ee::s11::f_00351410__generated,
        a_intersect_info_save_channels
    );

    #[test]
    fn intersect_info_save_channels_boundary() {
        fakes::boundary_mapped(
            old_intersect_info_save_channels,
            new_intersect_info_save_channels,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_1410);
                let this = DATA + 0x20000;
                let obj = DATA + 0x21000;
                let vt = DATA + 0x22000;
                fill(c, &mut r, this, 0x60 / 4);
                fill(c, &mut r, obj, 0x20 / 4);
                fill(c, &mut r, vt, 0x20 / 4);
                put32(c, obj, vt);
                c.bus
                    .write16(vt + SAVE_SLOT, delta_for(seed, &mut r) as u16);
                put32(
                    c,
                    vt + SAVE_SLOT + 4,
                    fakes::FAKE + 0x10 * (seed % 3) as u32,
                );
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_void!(
        old_intersect_info_load_channels,
        new_intersect_info_load_channels,
        ssx3_ee::s11::f_00351448__generated,
        a_intersect_info_load_channels
    );

    #[test]
    fn intersect_info_load_channels_boundary() {
        fakes::boundary_mapped(
            old_intersect_info_load_channels,
            new_intersect_info_load_channels,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_1448);
                let this = DATA + 0x20000;
                let obj = DATA + 0x21000;
                let vt = DATA + 0x22000;
                fill(c, &mut r, this, 0x60 / 4);
                fill(c, &mut r, obj, 0x20 / 4);
                fill(c, &mut r, vt, 0x20 / 4);
                put32(c, obj, vt);
                c.bus
                    .write16(vt + LOAD_SLOT, delta_for(seed, &mut r) as u16);
                put32(
                    c,
                    vt + LOAD_SLOT + 4,
                    fakes::FAKE + 0x10 * (seed % 3) as u32,
                );
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IntersectInfo_ctor_2. ----------------------------------------------------------------
    // Branches: none (gated constructor and matrix evaluation); the ctor gets `obj` and the live
    // `a2`/`a3` lanes, the matrix copies 0x4ff1a0 into `self+0x90`, `obj` is stored at `+0x40`,
    // `f12` reaches both calls; cfg-driven mutations check the store/copy ordering on some seeds.

    pair_u64!(
        old_intersect_info_ctor_2,
        new_intersect_info_ctor_2,
        ssx3_ee::s11::f_00351480__generated,
        a_intersect_info_ctor_2
    );

    #[test]
    fn intersect_info_ctor_2_boundary() {
        fakes::boundary_mapped(
            old_intersect_info_ctor_2,
            new_intersect_info_ctor_2,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_1480);
                let info = DATA + 0x20000;
                let obj = DATA + 0x21000;
                fill(c, &mut r, info, 0x100 / 4);
                // Fake constructor (slot 0) and matrix evaluation (slot 1) mutations.
                match seed % 5 {
                    1 => {
                        put32(c, CFG, info + INFO_TABLE);
                        put32(c, CFG + 4, 0x1111_2222);
                    }
                    2 => {
                        put32(c, CFG + 8, info + INFO_MATRIX);
                        put32(c, CFG + 12, 0x3333_4444);
                    }
                    3 => {
                        put32(c, CFG + 8, info + INFO_SOURCE);
                        put32(c, CFG + 12, 0x5555_6666);
                    }
                    _ => {}
                }
                // The default-matrix source is the real static address; the old and typed sides
                // both read it from guest RAM, so seed it too.
                for i in 0..16u32 {
                    put32(c, DEFAULT_MATRIX + 4 * i, r.next_u32());
                }
                c.pc = 0x0035_1480;
                c.g[A0][0] = high_bits(&mut r, seed) | info as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IntersectInfo_ctor_3. ----------------------------------------------------------------
    // Branches: none (gated constructor and channel evaluation); `src` and live `a2`/`a3` lanes
    // forwarded to the constructor, the channel table stored at `+0x84`, `f12` restored before
    // the channel evaluation; cfg-driven mutations check ordering on some seeds.

    pair_u64!(
        old_intersect_info_ctor_3,
        new_intersect_info_ctor_3,
        ssx3_ee::s11::f_00351a10__generated,
        a_intersect_info_ctor_3
    );

    #[test]
    fn intersect_info_ctor_3_boundary() {
        fakes::boundary_mapped(
            old_intersect_info_ctor_3,
            new_intersect_info_ctor_3,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_1a10);
                let info = DATA + 0x20000;
                let src = DATA + 0x21000;
                fill(c, &mut r, info, 0x100 / 4);
                fill(c, &mut r, src, 0x40 / 4);
                match seed % 5 {
                    1 => {
                        put32(c, CFG, info + INFO_TABLE);
                        put32(c, CFG + 4, 0x1111_2222);
                    }
                    2 => {
                        put32(c, CFG + 8, info + INFO_MATRIX);
                        put32(c, CFG + 12, 0x3333_4444);
                    }
                    3 => {
                        put32(c, CFG + 8, info + INFO_TABLE);
                        put32(c, CFG + 12, 0x5555_6666);
                    }
                    _ => {}
                }
                c.pc = 0x0035_1a10;
                c.g[A0][0] = high_bits(&mut r, seed) | info as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IntersectInfo_EvaluateChannels. ------------------------------------------------------
    // Branches: none (tail wrapper); all four incoming lanes and `f12`/`f13` reach the gated
    // `IntersectInfo_Evaluate` call, and the callee's live `v0` is passed back.

    pair_u64!(
        old_intersect_info_evaluate_channels,
        new_intersect_info_evaluate_channels,
        ssx3_ee::s11::f_00351a60__generated,
        a_intersect_info_evaluate_channels
    );

    #[test]
    fn intersect_info_evaluate_channels_boundary() {
        fakes::boundary_mapped(
            old_intersect_info_evaluate_channels,
            new_intersect_info_evaluate_channels,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_1a60);
                let info = DATA + 0x20000;
                fill(c, &mut r, info, 0x60 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | info as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }
}
