//! `rider` (rider AI and physics), native (cluster n7, list `list-n7-ai-rider-22`):
//! `Rider_LoadStep` (0x11c298, `cRider::loadRider`).
//!
//! One step of the rider's asynchronous load, switched on the load state at `+0x880`. The old
//! body is a fall-through chain, kept here as the same chain of steps: state 0 allocates the air
//! predictor and the model and goes on to state 1, which queues the equipped bolts' names and
//! files and goes on to state 2, which polls the file loads (releasing finished ones, loading
//! the bolt models, starting at most ten new loads) and sets state 3 once nothing is pending.
//! State 3 registers the model names, then state 5 compiles the model and state 4 frees the load
//! list (each also runs alone when the state says so) and ends with state 6; state 6 builds the
//! rider (animation player, node and bone indices, the bone-relative transforms, part flags, the
//! physics object), sets state 7 and ends in `Rider_Reset`. State 7 and above (and a negative
//! state) return at once.
//!
//! The rider is the typed `Rider` (`read_rider` / `with_rider`); its load list, its model and its
//! animation player stay in guest RAM at their layout (other areas still read them), through the
//! named offsets below. Every counter, flag, vector and
//! quaternion of the old body (it kept them in `s` registers and its frame) is a Rust value; the
//! buffers a register-level callee reads or fills (the equipped-bolt list, the file size word, the
//! pose matrix, the sine/cosine pair, the physics object's index and weight arrays) live in a
//! scratch frame below `sp` (`framed`), as large as the old frame gave the callee.
//!
//! Floats: the VU0 macro code (vector subtract and add, the quaternion product and the
//! rotation) goes through [`VuF32`] in the old instruction order; the FPU code (the negated
//! quaternions, the half-angle quaternion, the physics scale) through [`FpuF32`]. `.lit4`
//! constants and the identity / origin data are read from RAM as the old body does. `f12` and `f13`
//! are left as the old body leaves them at every call (`f12 = f13 =` the rider scale before
//! `RiderModel_SetColorScale`, `-1.0` before each `PlayAnim` and from there on, the angle before
//! `Math_SinCos`, the scaled physics factor before the physics init).
//!
//! The jump tables of the old body (`0x457c30` load state, `0x457c50` character id) are `match`es.
//!
//! Not reproduced on purpose: cycle charges, the old frame and its callee-saved register saves,
//! the empty two-round loop at `0x11c9e8`, the event-delivery checks on the backward branches,
//! VU0/FPU register leftovers, stale argument registers for callees that do not read them.
//! Kernel services: none.

use crate::abi::arg;
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::{FpuF32, VuF32, floats};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{BoneRecord, skel_bone};
use ssx3_game_base::anim::with_anim;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::race::{AirPredictor, Rider, RiderSphereTree, read_rider, with_rider};
use ssx3_game_intersect::overlap_gather::overlap_list_gather_all_box;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `EA_MemAllocTagged(size, name, align, flags)`.
const ALLOC_TAGGED: u32 = 0x0031_7d70;
/// `AirPredictor_ctor(this)` (answers `this`).
const AIR_PREDICTOR_CTOR: u32 = 0x0011_3138;
/// The model constructor (`this`, answers `this`) and the attach call `(emitterOwner, model)`.
const MODEL_CTOR: u32 = 0x0030_d4b8;
const ATTACH_MODEL: u32 = 0x002f_19f0;
/// `Rider_GetEquippedBolts(rider, out)` (the count), `Rider_AddBoltNamesToLoadList(rider, bolts,
/// n)`, `Rider_AddBoltFilesToLoadList(rider, bolts, n)`, `Rider_LoadBoltModels(rider, name)`.
const GET_EQUIPPED_BOLTS: u32 = 0x0011_bbe8;
const ADD_BOLT_NAMES: u32 = 0x0011_bd60;
const ADD_BOLT_FILES: u32 = 0x0011_be88;
const LOAD_BOLT_MODELS: u32 = 0x0011_c138;
/// `RiderModel_SetPartCount(model, n, 1)`, `RiderModel_AddModelRef(model, name)`,
/// `RiderModel_Setup(model, 0)`, `BoaderShadow_dtor(shadow)`, `__builtin_delete(p)`.
const MODEL_SET_COUNT: u32 = 0x0030_d840;
const MODEL_ADD_REF: u32 = 0x0030_db70;
const MODEL_SETUP: u32 = 0x0030_dbd0;
const SHADOW_DTOR: u32 = 0x0037_5990;
const DELETE: u32 = 0x0031_7e50;
/// `AsyncFile_IsDone(handle)`, `AsyncFile_Take(handle, &name, &size)`, `AsyncFile_Load(entry,
/// 0x100)` (the handle).
const FILE_IS_DONE: u32 = 0x003d_f980;
const FILE_TAKE: u32 = 0x003d_f9d8;
const FILE_LOAD: u32 = 0x003d_f690;
/// `EAC_GetUnpackedSize(name)`, `MEM_AllocNamed128(entry, size, 0x100)`, `RefPack_Unpack(name,
/// dst)`, `MEM_Free(p)`.
const UNPACKED_SIZE: u32 = 0x003b_4818;
const ALLOC_128: u32 = 0x0025_2fa0;
const UNPACK: u32 = 0x003b_47f8;
const MEM_FREE: u32 = 0x0025_23a8;
/// `RiderModel_HidePart(model, part, -1)`, `RiderModel_LockPart(model, part)`,
/// `RiderModel_IsPartVisible(model, id, 0)`, `RiderModel_ApplyPose(model, matrix)`.
const HIDE_PART: u32 = 0x0030_ea80;
const LOCK_PART: u32 = 0x0030_eca0;
const IS_PART_VISIBLE: u32 = 0x0030_ebc0;
const APPLY_POSE: u32 = 0x0031_0200;
/// `RiderModel_FindNode(model, flag, name)` (index), `RiderModel_FindBone(model, flag, name)` (a
/// 64-bit mask in `v0`).
const FIND_NODE: u32 = 0x0031_0c48;
const FIND_BONE: u32 = 0x0031_0ce8;
/// `AnimController_ctor(this)`, `RiderAnim_SetRider(anim, rider)`, `AnimController_Reset(this)`,
/// `AnimController_PlayAnim(this, id, 0)` (`f12` = blend), `AnimController_EvaluatePose(this, 0)`.
const ANIM_CTOR: u32 = 0x0031_18d0;
const ANIM_SET_RIDER: u32 = 0x0010_4d38;
const ANIM_RESET: u32 = 0x0031_1a50;
const PLAY_ANIM: u32 = 0x0031_28e8;
const EVAL_POSE: u32 = 0x0031_2598;
/// The back end: `BE_GetCharId(aiIndex)`, `BELibrary_GetInstance()`, `BELibrary_GetInterface(lib,
/// id)`, `BE_GetRiderScale(iface, aiIndex)` (float in `f0`).
const BE_CHAR_ID: u32 = 0x0014_a080;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_SCALE: u32 = 0x0014_efa8;
/// `RiderModel_SetColorScale(x /*f12*/, y /*f13*/, model)`.
const SET_COLOR_SCALE: u32 = 0x0030_dba0;
/// `BoaderShadow_SetParams(shadow, a1, a2, a3, t0, t1, t2)`.
const SHADOW_SET_PARAMS: u32 = 0x0037_4ce0;
/// `Math_SinCos(&sin, &cos)` (`f12` = angle).
const SIN_COS: u32 = 0x0031_be50;
/// The bounds update `(rider, 0)`, `OverlapList_GatherAll(list, bounds)` (called by value:
/// the box core), `Rider_FindNearbyLights(rider)`.
const UPDATE_BOUNDS: u32 = 0x0011_e150;
#[cfg(test)]
const GATHER_ALL: u32 = 0x0033_2db8;
const FIND_NEARBY_LIGHTS: u32 = 0x0012_2088;
/// The physics object: its constructor and `RiderSphereTree_Init(obj, bones, n, indices, weights,
/// first, scale /*f12*/)`.
const PHYS_CTOR: u32 = 0x0032_9910;
const PHYS_INIT: u32 = 0x0032_99c8;
/// `Rider_Reset(rider)`.
const RIDER_RESET: u32 = 0x0011_d390;

// --- Guest data. -------------------------------------------------------------------------------

/// Rider words the typed rider does not name: the node indices (`+0x8ac`, `+0x8b4`, `+0x8bc`), the
/// conjugate quaternions and the part flags.
const R_NODE_8AC: u32 = 0x8ac;
const R_CONJ: [u32; 3] = [0x950, 0x980, 0x9b0];
const R_CONJ_POSED: [u32; 3] = [0x960, 0x990, 0x9c0];
const R_FLAG_A: u32 = 0x940;
const R_FLAG_B: u32 = 0x970;
const R_FLAG_C: u32 = 0x9a0;
/// The load list: `0x108`-byte entries from `+0` (file handle at `+0x100`, name at `+0x104`), the
/// first group's count (bolt models) and the second group's count at the end.
const ENT_SIZE: u32 = 0x108;
const ENT_HANDLE: u32 = 0x100;
const ENT_NAME: u32 = 0x104;
const LIST_COUNT_A: u32 = 0x2940;
const LIST_COUNT_B: u32 = 0x2944;
const LIST_SIZE: u32 = 0x2948;
/// The animation player's fields the build sets.
const ANIM_VTABLE: u32 = 0x58;
/// Constant data: what the animation player's `+0x58` points to; the origin quad, the root axis,
/// the identity pose; the `.lit4` angle (`gp - 0x79b4`).
const ANIM_VTABLE_DATA: u32 = 0x0045_8458;
const ORIGIN: u32 = 0x004f_f130;
const ROOT_AXIS: u32 = 0x004f_f160;
const POSE_DATA: u32 = 0x004f_f230;
const LIT_ANGLE: u32 = 0x79b4;
/// Names (the allocator's tags).
const NAME_PREDICTOR: u32 = 0x0045_7980;
const NAME_MODEL: u32 = 0x0045_7990;
const NAME_LIST: u32 = 0x0045_79a0;
const NAME_ANIM: u32 = 0x0045_79b0;
const NAME_PHYS: u32 = 0x0045_7c20;

/// Where a node lookup goes: a named rider field, or an offset the typed rider does not name.
#[derive(Clone, Copy)]
enum Node {
    Field(fn(&mut Rider, i32)),
    Raw(u32),
}

/// The node lookups of the build: (flag, name, destination in the rider).
const NODE_LOOKUPS: [(u32, u32, Node); 15] = [
    (1, 0x0045_79c0, Node::Field(|x, v| x.bone_board_root = v)),
    (1, 0x0045_79d0, Node::Field(|x, v| x.bone_board_child = v)),
    (0, 0x004a_1080, Node::Field(|x, v| x.bone_hips = v)),
    (0, 0x004a_1088, Node::Field(|x, v| x.bone_head = v)),
    (0, 0x0045_79e0, Node::Raw(0x8ac)),
    (0, 0x0045_79f0, Node::Field(|x, v| x.l_hand_skel_index = v)),
    (0, 0x0045_7a00, Node::Raw(0x8b4)),
    (0, 0x0045_7a10, Node::Field(|x, v| x.r_hand_skel_index = v)),
    (0, 0x0045_7a20, Node::Raw(0x8bc)),
    (
        0,
        0x0045_7a30,
        Node::Field(|x, v| x.right_leg.thigh_skel_index = v),
    ),
    (
        0,
        0x0045_7a40,
        Node::Field(|x, v| x.right_leg.calf_skel_index = v),
    ),
    (
        0,
        0x0045_7a50,
        Node::Field(|x, v| x.right_leg.foot_skel_index = v),
    ),
    (
        0,
        0x0045_7a60,
        Node::Field(|x, v| x.left_leg.thigh_skel_index = v),
    ),
    (
        0,
        0x0045_7a70,
        Node::Field(|x, v| x.left_leg.calf_skel_index = v),
    ),
    (
        0,
        0x0045_7a80,
        Node::Field(|x, v| x.left_leg.foot_skel_index = v),
    ),
];
/// The bone lookups: (flag, name, destination) for the three masks, then the one OR-ed into the
/// first two.
const BONE_LOOKUPS: [(u32, u32, fn(&mut Rider, u64)); 3] = [
    (0, 0x0045_7a90, |x, v| x.upper_body_bone_mask = v),
    (0, 0x0045_7b38, |x, v| x.graft_from_upper_spine = v),
    (0, 0x0045_7bc8, |x, v| x.head_bone_mask = v),
];
const BONE_OR_LOOKUP: (u32, u32) = (7, 0x004a_1090);
/// The physics object's ten nodes and the weights it gets (25, 20 and 15).
const PHYS_NAMES: [u32; 10] = [
    0x0045_7bf0,
    0x004a_1088,
    0x0045_7c00,
    0x0045_7a00,
    0x0045_7c10,
    0x0045_7a20,
    0x0045_7a60,
    0x0045_7a70,
    0x0045_7a30,
    0x0045_7a40,
];
const W25: u32 = 0x41c8_0000;
const W20: u32 = 0x41a0_0000;
const W15: u32 = 0x4170_0000;
const PHYS_WEIGHTS: [u32; 10] = [W25, W20, W15, W15, W15, W15, W25, W20, W25, W20];
/// `-1.0` and the physics scale factor `92.0`.
const MINUS_ONE: u32 = 0xbf80_0000;
const PHYS_SCALE: u32 = 0x42b8_0000;
/// The part-visibility chains.
const PARTS_A: [u32; 14] = [
    0xf, 0x10, 0x11, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d,
];
const PARTS_B: [u32; 4] = [0x1e, 0x1f, 0x20, 0x22];
const PARTS_C: [u32; 4] = [0x24, 0x26, 0x27, 0x2a];
/// The character mask by character id (`0x457c50`); anything else gives `-1`.
const CHAR_MASKS: [u32; 10] = [1, 4, 0x20, 2, 8, 0x100, 0x200, 0x80, 0x10, 0x40];

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a & !15);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// `sq` / `sqc2`.
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a & !15, q);
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// `opmula` then `opmsub`: the cross product `a x b` (xyz).
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The quaternion product `a (x) b` the old body builds in `vf8`: the vector part is
/// `a.xyz * b.w + b.xyz * a.w + a.xyz x b.xyz` (accumulated in that order), `w` is
/// `a.w b.w - a.x b.x - a.y b.y - a.z b.z`.
fn qmul(a: V4, b: V4) -> V4 {
    let one = VuF32::ONE;
    let prod = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cross = vcross(a, b);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = a[i] * b[3];
        let acc = VuF32::madd(acc, b[i], a[3]);
        out[i] = VuF32::madd(acc, cross[i], one);
    }
    let acc = prod[3] - prod[0];
    let acc = VuF32::msub(acc, one, prod[1]);
    out[3] = VuF32::msub(acc, one, prod[2]);
    out
}

/// The rotation of `v` by the quaternion `q` (VU0 macro sequence): `v + q.w * 2 * (q x v) + 2 *
/// (q x (q x v))`, each step a rounded multiply-add; `w` is cleared.
fn vrot(q: V4, v: V4) -> V4 {
    let v6 = vcross(q, v);
    let v7 = vcross(q, v6);
    let mut out = [VuF32::ZERO; 4];
    for k in 0..3 {
        let acc = v[k] * VuF32::ONE;
        let acc = VuF32::madd(acc, v6[k], q[3]);
        let acc = VuF32::madd(acc, v6[k], q[3]);
        let acc = VuF32::madd(acc, v7[k], VuF32::ONE);
        out[k] = VuF32::madd(acc, v7[k], VuF32::ONE);
    }
    out
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads and fills); the callee's own frame lies below it and `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// `gcall` for a callee that answers a 64-bit value in `v0`.
fn gcall64(c: &mut Cpu, f: u32, a: [u32; 4]) -> R<u64> {
    for (i, v) in a.iter().enumerate() {
        c.g[A0 + i][0] = sx(*v);
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The record of bone `index` of the model's skeleton (`0x20` bytes a bone); a pointer in no live
/// block or a bone past the block halts.
fn bone(c: &mut Cpu, skel: u32, index: u32) -> BoneRecord {
    match skel_bone(c, skel, index) {
        Some(r) => r,
        None => {
            (c.hooks.fatal)(
                c,
                0x0011_c298,
                "Rider_LoadStep: skeleton array missing or bone past its block",
            );
            [0; 8]
        }
    }
}

/// A bone's position quad.
fn bone_pos(b: &BoneRecord) -> V4 {
    [VuF32(b[0]), VuF32(b[1]), VuF32(b[2]), VuF32(b[3])]
}

/// A bone's rotation quaternion.
fn bone_rot(b: &BoneRecord) -> V4 {
    [VuF32(b[4]), VuF32(b[5]), VuF32(b[6]), VuF32(b[7])]
}

/// The conjugate of a bone's rotation quaternion: the three vector floats negated (FPU `neg.s`),
/// `w` as it is.
fn conj_of_bone(b: &BoneRecord) -> V4 {
    let x = -FpuF32(b[4]);
    let y = -FpuF32(b[5]);
    let z = -FpuF32(b[6]);
    [VuF32(x.0), VuF32(y.0), VuF32(z.0), VuF32(b[7])]
}

/// The pose callee rewrites the bones in guest memory: write the typed view back first.
fn release_bones(c: &mut Cpu, skel: u32) {
    let bones = read_model(c, skel, |m| m.bones);
    c.release_object(bones);
}

// --- Rider_LoadStep. ---------------------------------------------------------------------------

/// `void Rider_LoadStep(cRider* this)` (0x11c298): see the module comment.
pub fn rider_load_step(c: &mut Cpu, rider: u32) -> R<()> {
    let state = read_rider(c, rider, |x| x.load_step) as u32;
    match state {
        0 => {
            load_alloc(c, rider)?;
            load_queue(c, rider)?;
            load_poll(c, rider)
        }
        1 => {
            load_queue(c, rider)?;
            load_poll(c, rider)
        }
        2 => load_poll(c, rider),
        3 => {
            load_register_names(c, rider)?;
            load_compile(c, rider)?;
            load_free_list(c, rider)
        }
        4 => load_free_list(c, rider),
        5 => {
            load_compile(c, rider)?;
            load_free_list(c, rider)
        }
        6 => load_build(c, rider),
        _ => Ok(()),
    }
}

/// State 0: allocate the air predictor and the model, attach it; state 1.
fn load_alloc(c: &mut Cpu, rider: u32) -> R<()> {
    let mem = gcall(c, ALLOC_TAGGED, [0xb0, NAME_PREDICTOR, 0, 0])?;
    let predictor = gcall(c, AIR_PREDICTOR_CTOR, [mem])?;
    with_rider(c, rider, |x| x.air_predictor = predictor);
    // The predictor is a typed object from here on.
    c.object::<AirPredictor>(predictor);
    let mem = gcall(c, ALLOC_TAGGED, [0x160, NAME_MODEL, 0, 0])?;
    let skel = gcall(c, MODEL_CTOR, [mem])?;
    let owner = read_rider(c, rider, |x| x.attached_emitter_fx);
    with_rider(c, rider, |x| x.anim_model = skel);
    gcall(c, ATTACH_MODEL, [owner, skel])?;
    with_rider(c, rider, |x| x.load_step = 1);
    Ok(())
}

/// State 1: queue the equipped bolts' names and files on a fresh load list; state 2.
fn load_queue(c: &mut Cpu, rider: u32) -> R<()> {
    // The bolt list: the old frame gave `0x140` bytes.
    framed(c, 0x140, |c, bolts| {
        let n = gcall(c, GET_EQUIPPED_BOLTS, [rider, bolts])?;
        let skel = read_rider(c, rider, |x| x.anim_model);
        gcall(c, MODEL_SET_COUNT, [skel, n.wrapping_add(1), 1])?;
        let list = gcall(c, ALLOC_TAGGED, [LIST_SIZE, NAME_LIST, 0x100, 0])?;
        with_rider(c, rider, |x| x.load_list = list);
        wr32(c, list.wrapping_add(LIST_COUNT_A), 0);
        wr32(c, list.wrapping_add(LIST_COUNT_B), 0);
        gcall(c, ADD_BOLT_NAMES, [rider, bolts, n])?;
        gcall(c, ADD_BOLT_FILES, [rider, bolts, n])?;
        with_rider(c, rider, |x| x.load_step = 2);
        Ok(())
    })
}

/// State 2: poll the file loads of the list. A negative handle is a released (or never started)
/// load; the first `[+0x2940]` entries are bolt models, the rest other files. A finished load is
/// taken (its name becomes the file's data) and released; a bolt model is loaded, another file is
/// unpacked into its own allocation. A second pass starts the loads of entries with neither handle
/// nor name, while fewer than ten are pending. State 3 once nothing is pending.
fn load_poll(c: &mut Cpu, rider: u32) -> R<()> {
    // The size word of `AsyncFile_Take` (`sp + 0x140` of the old frame, with room behind it).
    framed(c, 0x20, |c, size_buf| {
        let list = read_rider(c, rider, |x| x.load_list);
        let a = rd32(c, list.wrapping_add(LIST_COUNT_A));
        let b = rd32(c, list.wrapping_add(LIST_COUNT_B));
        let total = a.wrapping_add(b) as i32;
        let mut pending = 0i32;
        if total > 0 {
            // Pass 1: entries with a handle.
            let mut i = 0i32;
            loop {
                let e = list.wrapping_add(ENT_SIZE.wrapping_mul(i as u32));
                let handle = rd32(c, e.wrapping_add(ENT_HANDLE));
                if (handle as i32) < 0 {
                    // Released: nothing to do.
                } else if gcall(c, FILE_IS_DONE, [handle])? != 0 {
                    let handle = rd32(c, e.wrapping_add(ENT_HANDLE));
                    gcall(c, FILE_TAKE, [handle, e.wrapping_add(ENT_NAME), size_buf])?;
                    wr32(c, e.wrapping_add(ENT_HANDLE), u32::MAX);
                    let first_group = rd32(c, list.wrapping_add(LIST_COUNT_A)) as i32;
                    if i < first_group {
                        let name = rd32(c, e.wrapping_add(ENT_NAME));
                        gcall(c, LOAD_BOLT_MODELS, [rider, name])?;
                    } else {
                        let name = rd32(c, e.wrapping_add(ENT_NAME));
                        let size = gcall(c, UNPACKED_SIZE, [name])? as i32;
                        if size > 0 {
                            let mem = gcall(c, ALLOC_128, [e, size as u32, 0x100])?;
                            let name = rd32(c, e.wrapping_add(ENT_NAME));
                            gcall(c, UNPACK, [name, mem])?;
                            let name = rd32(c, e.wrapping_add(ENT_NAME));
                            gcall(c, MEM_FREE, [name])?;
                            wr32(c, e.wrapping_add(ENT_NAME), mem);
                        }
                    }
                } else {
                    pending += 1;
                }
                i += 1;
                if i >= total {
                    break;
                }
            }
            // Pass 2: start loads for entries with neither handle nor name.
            if pending < 10 {
                let mut seen = 0i32;
                let mut e = list;
                loop {
                    let handle = rd32(c, e.wrapping_add(ENT_HANDLE));
                    if (handle as i32) < 0 && rd32(c, e.wrapping_add(ENT_NAME)) == 0 {
                        let h = gcall(c, FILE_LOAD, [e, 0x100])?;
                        pending += 1;
                        wr32(c, e.wrapping_add(ENT_HANDLE), h);
                    }
                    seen += 1;
                    e = e.wrapping_add(ENT_SIZE);
                    if seen >= total || pending >= 10 {
                        break;
                    }
                }
            }
        }
        if pending == 0 {
            with_rider(c, rider, |x| x.load_step = 3);
        }
        Ok(())
    })
}

/// The address of the name field of the list's entry `[+0x2940]` (the first of the second group)
/// and the number of entries in that group, or `None` when the second group is empty.
fn second_group(c: &mut Cpu, list: u32) -> Option<(u32, u32)> {
    let a = rd32(c, list.wrapping_add(LIST_COUNT_A));
    let b = rd32(c, list.wrapping_add(LIST_COUNT_B));
    let total = a.wrapping_add(b);
    if (a as i32) < (total as i32) {
        let first = list
            .wrapping_add(ENT_SIZE.wrapping_mul(a))
            .wrapping_add(ENT_NAME);
        Some((first, total.wrapping_sub(a)))
    } else {
        None
    }
}

/// State 3: register the second group's names with the model; state 5.
fn load_register_names(c: &mut Cpu, rider: u32) -> R<()> {
    let list = read_rider(c, rider, |x| x.load_list);
    let skel = read_rider(c, rider, |x| x.anim_model);
    if let Some((first, mut n)) = second_group(c, list) {
        let mut at = first;
        let mut name = rd32(c, at);
        loop {
            at = at.wrapping_add(ENT_SIZE);
            n = n.wrapping_sub(1);
            gcall(c, MODEL_ADD_REF, [skel, name])?;
            if n == 0 {
                break;
            }
            name = rd32(c, at);
        }
    }
    with_rider(c, rider, |x| x.load_step = 5);
    Ok(())
}

/// State 5: free the shadow and compile the model; state 4.
fn load_compile(c: &mut Cpu, rider: u32) -> R<()> {
    let shadow = read_rider(c, rider, |x| x.shadow);
    gcall(c, SHADOW_DTOR, [shadow])?;
    let skel = read_rider(c, rider, |x| x.anim_model);
    gcall(c, MODEL_SETUP, [skel, 0])?;
    with_rider(c, rider, |x| x.load_step = 4);
    Ok(())
}

/// State 4: free the second group's names and the list; no list left, state 6.
fn load_free_list(c: &mut Cpu, rider: u32) -> R<()> {
    let list = read_rider(c, rider, |x| x.load_list);
    if list != 0 {
        if let Some((first, mut n)) = second_group(c, list) {
            let mut at = first;
            let mut name = rd32(c, at);
            loop {
                n = n.wrapping_sub(1);
                at = at.wrapping_add(ENT_SIZE);
                gcall(c, MEM_FREE, [name])?;
                if n == 0 {
                    break;
                }
                name = rd32(c, at);
            }
        }
        gcall(c, DELETE, [list])?;
    }
    with_rider(c, rider, |x| x.load_list = 0);
    with_rider(c, rider, |x| x.load_step = 6);
    Ok(())
}

/// Whether any of the parts answers visible (the calls stop at the first that does).
fn any_part(c: &mut Cpu, skel: u32, parts: &[u32]) -> R<bool> {
    for &p in parts {
        if gcall(c, IS_PART_VISIBLE, [skel, p, 0])? != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// State 6: build the rider; state 7, then `Rider_Reset`.
fn load_build(c: &mut Cpu, rider: u32) -> R<()> {
    let skel = read_rider(c, rider, |x| x.anim_model);
    for part in [5u32, 6, 8, 9, 0xb] {
        gcall(c, HIDE_PART, [skel, part, u32::MAX])?;
    }
    for part in [0u32, 1] {
        gcall(c, LOCK_PART, [skel, part])?;
    }

    // The animation player.
    let anim = gcall(c, ALLOC_TAGGED, [0x70, NAME_ANIM, 0, 0])?;
    gcall(c, ANIM_CTOR, [anim])?;
    with_rider(c, rider, |x| x.rider_anim = anim);
    wr32(c, anim.wrapping_add(ANIM_VTABLE), ANIM_VTABLE_DATA);
    with_anim(c, anim, |a| {
        a.rider = 0;
        a.fe_rider = 0;
    });
    gcall(c, ANIM_SET_RIDER, [anim, rider])?;

    // The node and bone lookups.
    for (flag, name, dest) in NODE_LOOKUPS {
        let v = gcall(c, FIND_NODE, [skel, flag, name])?;
        match dest {
            Node::Field(set) => with_rider(c, rider, |x| set(x, v as i32)),
            Node::Raw(offset) => wr32(c, rider.wrapping_add(offset), v),
        }
    }
    for (flag, name, set) in BONE_LOOKUPS {
        let v = gcall64(c, FIND_BONE, [skel, flag, name, 0])?;
        with_rider(c, rider, |x| set(x, v));
    }
    let or = gcall64(c, FIND_BONE, [skel, BONE_OR_LOOKUP.0, BONE_OR_LOOKUP.1, 0])?;
    with_rider(c, rider, |x| {
        x.upper_body_bone_mask |= or;
        x.graft_from_upper_spine |= or;
    });

    // The character's mask.
    let ai = read_rider(c, rider, |x| x.ai_index) as u32;
    let char_id = gcall(c, BE_CHAR_ID, [ai])?;
    let mask = CHAR_MASKS
        .get(char_id as usize)
        .copied()
        .unwrap_or(u32::MAX);
    with_rider(c, rider, |x| x.anim_filter = mask);

    // The rider's scale from the back end.
    let lib = gcall(c, BE_GET_INSTANCE, [0u32; 0])?;
    let iface = gcall(c, BE_GET_INTERFACE, [lib, 2])?;
    let ai = read_rider(c, rider, |x| x.ai_index) as u32;
    gcall(c, BE_GET_SCALE, [iface, ai])?;
    let scale = FpuF32(c.f[0]);
    c.f[13] = scale.0;
    c.f[12] = scale.0;
    gcall(c, SET_COLOR_SCALE, [skel])?;

    let args = [
        read_rider(c, rider, |x| x.shadow),
        (read_rider(c, rider, |x| x.bone_head) as u32),
        (read_rider(c, rider, |x| x.l_hand_skel_index) as u32),
        (read_rider(c, rider, |x| x.r_hand_skel_index) as u32),
    ];
    let t0 = read_rider(c, rider, |x| x.left_leg.foot_skel_index) as u32;
    let t1 = read_rider(c, rider, |x| x.right_leg.foot_skel_index) as u32;
    let t2 = read_rider(c, rider, |x| x.bone_hips) as u32;
    c.g[T0][0] = sx(t0);
    c.g[T1][0] = sx(t1);
    c.g[T2][0] = sx(t2);
    gcall(c, SHADOW_SET_PARAMS, args)?;

    // Play animation 5 once (blend -1.0) and evaluate the pose.
    c.f[12] = MINUS_ONE;
    let anim = read_rider(c, rider, |x| x.rider_anim);
    gcall(c, PLAY_ANIM, [anim, 5, 0])?;
    gcall(c, EVAL_POSE, [anim, 0])?;

    // Scratch below `sp`: the pose matrix (0x40), the sine/cosine pair (8), the physics object's
    // ten node indices (0x28) and ten weights (0x28).
    framed(c, 0xb0, |c, buf| {
        let mat = buf;
        let sincos = buf.wrapping_add(0x40);
        let indices = buf.wrapping_add(0x50);
        let weights = buf.wrapping_add(0x80);

        // The pose matrix: the identity pose data twice.
        let q0 = rdq(c, POSE_DATA);
        let q1 = rdq(c, POSE_DATA.wrapping_add(0x10));
        wrq(c, mat, q0);
        wrq(c, mat.wrapping_add(0x10), q1);
        wrq(c, mat.wrapping_add(0x20), q0);
        wrq(c, mat.wrapping_add(0x30), q1);
        release_bones(c, skel);
        gcall(c, APPLY_POSE, [skel, mat])?;

        // The bone-relative transforms from three bones' translation and rotation.
        let i_e8 = read_rider(c, rider, |x| x.right_leg.foot_skel_index) as u32;
        let i_918 = read_rider(c, rider, |x| x.left_leg.foot_skel_index) as u32;
        let i_8a4 = read_rider(c, rider, |x| x.bone_board_child) as u32;
        let b1 = bone(c, skel, i_e8);
        let p1 = bone_pos(&b1);
        let rot1 = bone_rot(&b1);
        let b2 = bone(c, skel, i_918);
        let p2 = bone_pos(&b2);
        let rot2 = bone_rot(&b2);
        let b0 = bone(c, skel, i_8a4);
        let conj0 = conj_of_bone(&b0);
        let origin = rdq(c, ORIGIN);
        let p0 = bone_pos(&b0);
        // `R2` = origin - rotate(conj0, p0 - origin).
        let rel0 = vsub(p0, origin);
        let rotated0 = vrot(conj0, rel0);
        let flipped = vscale(rotated0, VuF32(MINUS_ONE));
        let r2 = vadd(flipped, origin);

        let quat1 = qmul(conj0, rot1);
        let rel1 = vsub(p1, origin);
        let pos1 = vadd(vrot(conj0, rel1), r2);
        with_rider(c, rider, |x| {
            x.right_leg.board_relative_pose = [floats(pos1), floats(quat1)];
        });

        let quat2 = qmul(conj0, rot2);
        let rel2 = vsub(p2, origin);
        let pos2 = vadd(vrot(conj0, rel2), r2);
        with_rider(c, rider, |x| {
            x.left_leg.board_relative_pose = [floats(pos2), floats(quat2)];
        });

        // Three conjugate rotations.
        let nodes = [
            (read_rider(c, rider, |x| x.bone_head) as u32),
            rd32(c, rider.wrapping_add(R_NODE_8AC)),
            (read_rider(c, rider, |x| x.bone_hips) as u32),
        ];
        for (k, node) in nodes.into_iter().enumerate() {
            let b = bone(c, skel, node);
            let q = conj_of_bone(&b);
            wrq(c, rider.wrapping_add(R_CONJ[k]), q);
        }

        // Reset the animation player, root at the origin, rotated by the half angle about the
        // root axis.
        let anim = read_rider(c, rider, |x| x.rider_anim);
        gcall(c, ANIM_RESET, [anim])?;
        let origin = rdq(c, ORIGIN);
        let anim = read_rider(c, rider, |x| x.rider_anim);
        with_anim(c, anim, |a| {
            a.orientation_offset[0] = origin.map(VuF32::to_f32)
        });
        let gp = c.g[GP][0] as u32;
        c.f[12] = rd32(c, gp.wrapping_sub(LIT_ANGLE));
        gcall(c, SIN_COS, [sincos, sincos.wrapping_add(4)])?;
        let sin = rdf(c, sincos);
        let cos = rdf(c, sincos.wrapping_add(4));
        let ax = rdf(c, ROOT_AXIS);
        let ay = rdf(c, ROOT_AXIS.wrapping_add(4));
        let az = rdf(c, ROOT_AXIS.wrapping_add(8));
        let (qx, qy, qz) = (sin * ax, sin * ay, sin * az);
        c.f[12] = MINUS_ONE;
        let rot = [qx, qy, qz, cos].map(FpuF32::to_f32);
        with_anim(c, anim, |a| a.orientation_offset[1] = rot);
        let anim = read_rider(c, rider, |x| x.rider_anim);
        with_anim(c, anim, |a| a.is_flipped = 1);
        gcall(c, PLAY_ANIM, [anim, 5, 0])?;
        gcall(c, EVAL_POSE, [anim, 0])?;
        release_bones(c, skel);
        gcall(c, APPLY_POSE, [skel, mat])?;

        // Conjugate rotations again, after the pose.
        let nodes = [
            (read_rider(c, rider, |x| x.bone_head) as u32),
            rd32(c, rider.wrapping_add(R_NODE_8AC)),
            (read_rider(c, rider, |x| x.bone_hips) as u32),
        ];
        for (k, node) in nodes.into_iter().enumerate() {
            let b = bone(c, skel, node);
            let q = conj_of_bone(&b);
            wrq(c, rider.wrapping_add(R_CONJ_POSED[k]), q);
        }

        // The part flags: the visibility of three groups of parts.
        let flag_a = any_part(c, skel, &PARTS_A)?;
        wr32(c, rider.wrapping_add(R_FLAG_A), flag_a as u32);
        let flag_b = any_part(c, skel, &PARTS_B)?;
        wr32(c, rider.wrapping_add(R_FLAG_B), flag_b as u32);
        let flag_c = any_part(c, skel, &PARTS_C)?;
        wr32(c, rider.wrapping_add(R_FLAG_C), flag_c as u32);

        // Bounds, the overlap list, the nearby lights.
        gcall(c, UPDATE_BOUNDS, [rider, 0])?;
        let (overlaps, min, max) =
            read_rider(c, rider, |x| (x.overlap_list, x.bounds_min, x.bounds_max));
        let corner = |v: [f32; 4]| [v[0], v[1], v[2]].map(FpuF32::from_f32);
        overlap_list_gather_all_box(c, overlaps, corner(min), corner(max))?;
        gcall(c, FIND_NEARBY_LIGHTS, [rider])?;

        // The physics object's nodes and weights.
        for (k, name) in PHYS_NAMES.into_iter().enumerate() {
            let v = gcall(c, FIND_NODE, [skel, 0, name])?;
            wr32(c, indices.wrapping_add(4 * k as u32), v);
            wr32(c, weights.wrapping_add(4 * k as u32), PHYS_WEIGHTS[k]);
        }
        let mem = gcall(c, ALLOC_TAGGED, [0x2b0, NAME_PHYS, 0, 0])?;
        let phys = gcall(c, PHYS_CTOR, [mem])?;
        with_rider(c, rider, |x| x.sphere_tree = phys);
        // The sphere tree is a typed object from here on.
        c.object::<RiderSphereTree>(phys);
        // `f12` is the rider scale times 92 (the FPU multiply).
        c.f[12] = (scale * FpuF32(PHYS_SCALE)).0;
        let skel_now = read_rider(c, rider, |x| x.anim_model);
        let bones = read_model(c, skel_now, |m| m.bones);
        let first = rd32(c, indices);
        c.g[T0][0] = sx(weights);
        c.g[T1][0] = sx(first);
        c.release_object(bones);
        gcall(c, PHYS_INIT, [phys, bones, 10, indices])?;
        Ok(())
    })?;
    with_rider(c, rider, |x| x.load_step = 7);
    gcall(c, RIDER_RESET, [rider])?;
    Ok(())
}

fn a_rider_load_step(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if rider_load_step(c, arg(c, 0)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0011_c298, a_rider_load_step, "Rider_LoadStep")];

#[cfg(test)]
mod tests {
    use super::*;
    const SKEL_BONES: u32 = 0x2c;
    use crate::difftest::fakes::{self, fall_back, hook, mix, prev_cell};
    use crate::difftest::{DATA, Rng, SP, elf_image};
    use ssx3_game_base::difftest::Portable as _;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x64c0;
    const MAGIC: u32 = 0x5e07_004c;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    /// Per-callee call counters (one word each, hashed by address).
    const COUNTERS: u32 = DATA + 0x10000;
    /// Control words: the character id, the bit scripts of `IsPartVisible` and `AsyncFile_IsDone`,
    /// the equipped-bolt count, the allocation counter, the script counter and the script.
    const CTRL: u32 = DATA + 0x11000;
    const CTRL_CHAR: u32 = CTRL;
    const CTRL_BITS: u32 = CTRL + 4;
    const CTRL_READY: u32 = CTRL + 8;
    const CTRL_BOLTS: u32 = CTRL + 12;
    const CTRL_ALLOCS: u32 = CTRL + 16;
    const CTRL_SCRIPT_N: u32 = CTRL + 20;
    const SCRIPT: u32 = CTRL + 0x40;
    // The rider's old raw offsets, for the fixture.
    const R_SKEL: u32 = 0x780;
    const R_ANIM: u32 = 0x784;
    const R_LOAD_STATE: u32 = 0x880;
    const R_EMITTER_OWNER: u32 = 0x88c;
    const R_LOAD_LIST: u32 = 0x894;
    const R_AI_INDEX: u32 = 0x86c;
    const R_OVERLAPS: u32 = 0x860;
    const R_SHADOW: u32 = 0xaa8;
    const RIDER: u32 = DATA + 0x12000;
    const SKEL: u32 = DATA + 0x13000;
    const BONES: u32 = DATA + 0x13400;
    const ANIM_PRE: u32 = DATA + 0x13e00;
    const LIST: u32 = DATA + 0x14000;
    const NAMES: u32 = DATA + 0x18000;
    /// Fake allocations: `0x3000` bytes each, four of them.
    const ALLOC: u32 = DATA + 0x20000;
    /// What the fakes record: the words their callee was handed through pointers and registers
    /// the log does not hold.
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    fn rec_words(c: &mut Cpu, words: &[u32]) {
        let mut p = c.bus.read32(REC_NEXT);
        if p == 0 {
            p = REC;
        }
        for w in words {
            c.bus.write32(p, *w);
            p += 4;
        }
        c.bus.write32(REC_NEXT, p);
    }

    /// The next word of the script.
    fn script(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CTRL_SCRIPT_N);
        c.bus.write32(CTRL_SCRIPT_N, n + 1);
        c.bus.read32(SCRIPT + 4 * (n % 16))
    }

    /// A normal float from a word.
    fn normal(w: u32) -> u32 {
        0x3f00_0000 | (w & 0x8000_0000) | (w & 0x007f_ffff)
    }

    /// How often this callee has been called in this run (and count this call).
    fn bump(c: &mut Cpu, addr: u32) -> u32 {
        let at = COUNTERS + ((addr >> 2) & 0x3ff) * 4;
        let n = c.bus.read32(at);
        c.bus.write32(at, n + 1);
        n
    }

    /// A gated fake callee: records what the log cannot hold (registers `t0`..`t2`, the
    /// contents of the buffers it is handed) into RAM, logs like `fakes::fake`, then answers
    /// from its call index and arguments alone.
    fn fake_body(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let a = [reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3)];
        let t = [reg32(c, T0), reg32(c, T1), reg32(c, T2)];
        match addr {
            // `BoaderShadow_SetParams`: seven integer arguments.
            0x0037_4ce0 => rec_words(c, &[1, t[0], t[1], t[2]]),
            // The physics init: `t0` (the weights), `t1` and the two arrays' contents.
            0x0032_99c8 => {
                let mut w = vec![2, t[1]];
                for k in 0..10 {
                    w.push(c.bus.read32(a[3].wrapping_add(4 * k)));
                }
                for k in 0..10 {
                    w.push(c.bus.read32(t[0].wrapping_add(4 * k)));
                }
                rec_words(c, &w);
            }
            // The pose matrix handed in.
            0x0031_0200 => {
                let mut w = vec![3];
                for k in 0..16 {
                    w.push(c.bus.read32(a[1].wrapping_add(4 * k)));
                }
                rec_words(c, &w);
            }
            // The bolt list handed in.
            0x0011_bd60 | 0x0011_be88 => {
                let mut w = vec![4];
                for k in 0..a[2].min(16) {
                    w.push(c.bus.read32(a[1].wrapping_add(4 * k)));
                }
                rec_words(c, &w);
            }
            _ => {}
        }
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        let n = bump(c, addr);
        // Only the callees that take a third argument may hash it (the others leave a stale
        // `a2` on the old side).
        let a2 = if matches!(addr, 0x0031_0c48 | 0x0031_0ce8 | 0x0025_2fa0) {
            a[2]
        } else {
            0
        };
        let w = mix(((n as u64) << 32) ^ addr as u64 ^ ((a2 as u64) << 8));
        match addr {
            0x0031_7d70 => {
                let k = c.bus.read32(CTRL_ALLOCS);
                c.bus.write32(CTRL_ALLOCS, k + 1);
                c.g[V0][0] = sx(ALLOC + 0x3000 * (k & 3));
            }
            // Constructors answer `this`.
            0x0011_3138 | 0x0030_d4b8 | 0x0032_9910 => c.g[V0][0] = sx(a[0]),
            0x0014_a080 => c.g[V0][0] = sx(c.bus.read32(CTRL_CHAR)),
            0x0014_efa8 => c.f[0] = normal(a[1].wrapping_mul(0x9e37_79b1) ^ script(c)),
            0x0030_ebc0 => c.g[V0][0] = ((c.bus.read32(CTRL_BITS) >> (n & 31)) & 1) as u64,
            0x003d_f980 => c.g[V0][0] = ((c.bus.read32(CTRL_READY) >> (n & 31)) & 1) as u64,
            // A node index (small: it indexes the bone table).
            0x0031_0c48 => c.g[V0][0] = w & 0x3f,
            // A 64-bit bone mask.
            0x0031_0ce8 => c.g[V0][0] = w,
            0x003d_f690 => c.g[V0][0] = w & 7,
            // The file's data pointer lands in the entry's name field.
            0x003d_f9d8 => {
                let p = NAMES + ((script(c) & 0x3ff) << 4);
                c.bus.write32(a[1], p);
            }
            0x003b_4818 => c.g[V0][0] = sx(((w % 5) as u32).wrapping_sub(1)),
            0x0025_2fa0 => c.g[V0][0] = sx(NAMES + 0x2000 + (((w & 0xff) as u32) << 4)),
            0x0011_bbe8 => {
                let count = c.bus.read32(CTRL_BOLTS);
                for k in 0..count {
                    let v = script(c);
                    c.bus.write32(a[1].wrapping_add(4 * k), v);
                }
                c.g[V0][0] = sx(count);
            }
            // The sine and cosine of the angle, written through the pointers like the real one.
            0x0031_be50 => {
                let x = f32::from_bits(c.f[12]);
                c.bus.write32(a[0], x.psin().to_bits());
                c.bus.write32(a[1], x.pcos().to_bits());
            }
            _ => {}
        }
    }

    macro_rules! gated {
        ($($name:ident $shard:ident $slot:ident $gen:ident $addr:literal;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    fake_body(c, $addr);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated! {
        fk_alloc s10 OVERRIDE_00317D70 f_00317d70__generated 0x0031_7d70;
        fk_predictor s00 OVERRIDE_00113138 f_00113138__generated 0x0011_3138;
        fk_model_ctor s10 OVERRIDE_0030D4B8 f_0030d4b8__generated 0x0030_d4b8;
        fk_attach s09 OVERRIDE_002F19F0 f_002f19f0__generated 0x002f_19f0;
        fk_bolts s00 OVERRIDE_0011BBE8 f_0011bbe8__generated 0x0011_bbe8;
        fk_bolt_names s00 OVERRIDE_0011BD60 f_0011bd60__generated 0x0011_bd60;
        fk_bolt_files s00 OVERRIDE_0011BE88 f_0011be88__generated 0x0011_be88;
        fk_bolt_models s00 OVERRIDE_0011C138 f_0011c138__generated 0x0011_c138;
        fk_set_count s10 OVERRIDE_0030D840 f_0030d840__generated 0x0030_d840;
        fk_add_ref s10 OVERRIDE_0030DB70 f_0030db70__generated 0x0030_db70;
        fk_setup s10 OVERRIDE_0030DBD0 f_0030dbd0__generated 0x0030_dbd0;
        fk_shadow_dtor s12 OVERRIDE_00375990 f_00375990__generated 0x0037_5990;
        fk_delete s10 OVERRIDE_00317E50 f_00317e50__generated 0x0031_7e50;
        fk_is_done s14 OVERRIDE_003DF980 f_003df980__generated 0x003d_f980;
        fk_take s14 OVERRIDE_003DF9D8 f_003df9d8__generated 0x003d_f9d8;
        fk_load s14 OVERRIDE_003DF690 f_003df690__generated 0x003d_f690;
        fk_unpacked s13 OVERRIDE_003B4818 f_003b4818__generated 0x003b_4818;
        fk_alloc128 s06 OVERRIDE_00252FA0 f_00252fa0__generated 0x0025_2fa0;
        fk_unpack s13 OVERRIDE_003B47F8 f_003b47f8__generated 0x003b_47f8;
        fk_free s06 OVERRIDE_002523A8 f_002523a8__generated 0x0025_23a8;
        fk_hide s10 OVERRIDE_0030EA80 f_0030ea80__generated 0x0030_ea80;
        fk_lock s10 OVERRIDE_0030ECA0 f_0030eca0__generated 0x0030_eca0;
        fk_visible s10 OVERRIDE_0030EBC0 f_0030ebc0__generated 0x0030_ebc0;
        fk_pose s10 OVERRIDE_00310200 f_00310200__generated 0x0031_0200;
        fk_node s10 OVERRIDE_00310C48 f_00310c48__generated 0x0031_0c48;
        fk_bone s10 OVERRIDE_00310CE8 f_00310ce8__generated 0x0031_0ce8;
        fk_anim_ctor s10 OVERRIDE_003118D0 f_003118d0__generated 0x0031_18d0;
        fk_set_rider s00 OVERRIDE_00104D38 f_00104d38__generated 0x0010_4d38;
        fk_anim_reset s10 OVERRIDE_00311A50 f_00311a50__generated 0x0031_1a50;
        fk_play s10 OVERRIDE_003128E8 f_003128e8__generated 0x0031_28e8;
        fk_eval s10 OVERRIDE_00312598 f_00312598__generated 0x0031_2598;
        fk_char_id s01 OVERRIDE_0014A080 f_0014a080__generated 0x0014_a080;
        fk_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated 0x0014_dc80;
        fk_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated 0x0014_dd58;
        fk_be_scale s01 OVERRIDE_0014EFA8 f_0014efa8__generated 0x0014_efa8;
        fk_color_scale s10 OVERRIDE_0030DBA0 f_0030dba0__generated 0x0030_dba0;
        fk_shadow_params s12 OVERRIDE_00374CE0 f_00374ce0__generated 0x0037_4ce0;
        fk_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated 0x0031_be50;
        fk_bounds s00 OVERRIDE_0011E150 f_0011e150__generated 0x0011_e150;
        fk_lights s00 OVERRIDE_00122088 f_00122088__generated 0x0012_2088;
        fk_phys_ctor s10 OVERRIDE_00329910 f_00329910__generated 0x0032_9910;
        fk_phys_init s10 OVERRIDE_003299C8 f_003299c8__generated 0x0032_99c8;
        fk_reset s00 OVERRIDE_0011D390 f_0011d390__generated 0x0011_d390;
    }

    fn old_body(c: &mut Cpu) {
        ssx3_ee::s00::f_0011c298__generated(c);
    }

    fn new_body(c: &mut Cpu) {
        a_rider_load_step(c);
    }

    /// A random float: mostly in `[-range, range)`, now and then an edge value.
    fn rf(r: &mut Rng, range: f32) -> u32 {
        if r.next_u32() % 12 == 0 {
            r.edge_f32()
        } else {
            r.f32(range)
        }
    }

    /// A scrambled machine at the entry, the image loaded (the data and `.lit4` the old body
    /// reads), the fakes armed with a script of random words, the stack window zeroed, a rider in
    /// load state `state` with its model and bone table, then `fix`.
    fn run(seeds: u32, state_of: &dyn Fn(u32) -> u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            old_body,
            new_body,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_004c_0000, 0);
                c.pc = 0x0011_c298;
                arm(c);
                elf_image(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, SP - 0x400 + off, 0);
                }
                for off in (0..0x100).step_by(4) {
                    put32(c, CTRL + off, 0);
                }
                put32(c, REC_NEXT, 0);
                for i in 0..16 {
                    let w = r.next_u32();
                    put32(c, SCRIPT + 4 * i, w);
                }
                put32(c, CTRL_CHAR, r.next_u32() % 14);
                let bits = r.next_u32() & r.next_u32() & r.next_u32();
                put32(c, CTRL_BITS, if seed % 3 == 0 { 0 } else { bits });
                put32(c, CTRL_READY, r.next_u32());
                put32(c, CTRL_BOLTS, r.next_u32() % 8);
                for off in (0..0xb00).step_by(4) {
                    put32(c, RIDER + off, 0);
                }
                put32(c, RIDER + R_LOAD_STATE, state_of(seed));
                put32(c, RIDER + R_SKEL, SKEL);
                put32(c, RIDER + R_ANIM, ANIM_PRE);
                put32(c, RIDER + R_LOAD_LIST, LIST);
                for off in [R_OVERLAPS, R_AI_INDEX, R_EMITTER_OWNER, R_SHADOW] {
                    let v = r.next_u32() % 4;
                    put32(c, RIDER + off, v);
                }
                put32(c, SKEL + SKEL_BONES, BONES);
                c.note_block(BONES, 0x800);
                for i in 0..0x200 {
                    let v = rf(&mut r, 50.0);
                    put32(c, BONES + 4 * i, v);
                }
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.g[A0][0] = sx(RIDER);
                fix(c, &mut r, seed);
            },
            without_gather,
            &[],
        );
    }

    /// The real `OverlapList_GatherAll` the old body calls by address is the typed side's box
    /// core, a direct call: not compared (the list it fills is).
    fn without_gather(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == GATHER_ALL {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, call)
        }
    }

    /// The overlap list state 6 gathers into, over a spatial hash of eight empty roots (the
    /// gather itself is tested with the rider's `Rider_RefreshOverlaps`).
    const OVERLAPS: u32 = DATA + 0x30000;
    const NASH: u32 = DATA + 0x31000;

    fn put_overlaps(c: &mut Cpu, r: &mut Rng) {
        put32(c, RIDER + R_OVERLAPS, OVERLAPS);
        crate::difftest::fill(c, r, OVERLAPS, ssx3_game_base::race::OverlapList::SIZE / 4);
        put32(c, OVERLAPS, NASH);
        crate::difftest::fill(c, r, NASH, 0x30);
        for k in 0..8 {
            crate::difftest::cells::put_root(c, NASH, k, 1, 0);
        }
    }

    /// The load list: `a` entries in the first group, `b` in the second. `kind` 0: poll fixture
    /// (a mix of released-with-name, released-without-name and pending handles), 1: nothing to
    /// start (all pending), 2: all released without a name (pass 2 starts loads), 3: names only.
    fn fill_list(c: &mut Cpu, r: &mut Rng, a: u32, b: u32, kind: u32) {
        put32(c, LIST + 0x2940, a);
        put32(c, LIST + 0x2944, b);
        for i in 0..a + b {
            let e = LIST + 0x108 * i;
            let name = NAMES + 0x10 * (i + 1);
            let (handle, n) = match kind {
                0 => match r.next_u32() % 4 {
                    0 => (u32::MAX, 0),
                    1 => (u32::MAX, name),
                    _ => (
                        r.next_u32() % 50,
                        if r.next_u32() % 2 == 0 { name } else { 0 },
                    ),
                },
                1 => (r.next_u32() % 50, 0),
                2 => (u32::MAX, 0),
                _ => (r.next_u32() % 3, name),
            };
            put32(c, e + 0x100, handle);
            put32(c, e + 0x104, n);
        }
    }

    /// `Rider_LoadStep`. Branches reached by group:
    /// - states 0 and 1 (alloc, queue, and the chained poll of the empty new list, state 3),
    ///   with 0 to 7 equipped bolts;
    /// - state 2: no entries, entries pending, released entries, finished loads of the first
    ///   group (bolt models) and the second (unpacked or not by the size answer), pass 2 starting
    ///   loads with the ten-pending cap (up to 13 entries), state 3 or not;
    /// - states 3, 5 and 4 (the chained tails, an empty second group, no list at all);
    /// - state 6: every character id (0..13, so the default mask too), the part chains with every
    ///   early exit (sparse and empty bit scripts), the VU0 pose math over random and edge-case
    ///   bone data;
    /// - state 7, 8, `u32::MAX` and 100: return at once.
    ///
    /// Not reachable: none known (a `FILE_TAKE` that finishes an entry whose name is then zero is
    /// reached by the script).
    #[test]
    fn rider_load_step_boundary() {
        // States 0 and 1.
        run(120, &|seed| seed % 2, &|_, _, _| {});
        // State 2.
        run(400, &|_| 2, &|c, r, seed| {
            let n = if seed % 6 == 0 { 0 } else { r.next_u32() % 14 };
            let a = if n == 0 { 0 } else { r.next_u32() % (n + 1) };
            let kind = [0, 0, 0, 1, 2, 3][(seed as usize / 6) % 6];
            let n = if kind == 2 && n > 0 { 11 + seed % 3 } else { n };
            let a = a.min(n);
            fill_list(c, r, a, n - a, kind);
        });
        // States 3, 5 and 4.
        run(300, &|seed| [3, 5, 4][seed as usize % 3], &|c, r, seed| {
            let a = r.next_u32() % 3;
            let b = if seed % 5 == 0 { 0 } else { r.next_u32() % 4 };
            fill_list(c, r, a, b, 3);
            if seed % 4 == 3 {
                put32(c, RIDER + R_LOAD_LIST, 0);
            }
        });
        // State 6.
        run(300, &|_| 6, &|c, r, _| put_overlaps(c, r));
        // Nothing to do.
        run(
            8,
            &|seed| [7, 8, u32::MAX, 100][seed as usize % 4],
            &|_, _, _| {},
        );
    }
}
