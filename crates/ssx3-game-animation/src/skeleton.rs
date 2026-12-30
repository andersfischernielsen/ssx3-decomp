//! Rider skeleton transforms (cAnimModel) and animation sequence list operations.
//! The skeleton, the two bone matrix arrays and the local pose are typed arrays (`skel_bone`,
//! `skel_matrix`, `local_pose_entry` and their setters). The quaternion and position math runs on
//! values, with VU arithmetic in the original order. `RiderModel_ApplyPose` and
//! `RiderModel_Translate` leave the last bone's vectors and ACC in VU0 as the old bodies did
//! (`vu0_scratch`); the MAC and status flags their operations set are not kept.

use crate::abi;
use crate::animmodel::{
    MODEL_BONES, MODEL_LOCAL_POS, MODEL_LOCAL_ROT, MODEL_SKEL, MODEL_SKEL_SCALED, local_pose_entry,
    model_array, set_skel_bone, set_skel_matrix, skel_bone, skel_matrix,
};
use crate::bone_matrix::BoneTransform;
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, add4, madd4, msub4, mul4, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{read_sequence, read_sequencer, with_sequence, with_sequencer};
use ssx3_game_base::anim_model::{ModelPart, read_model, read_record};

/// RiderModel_Translate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_translate(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00310530;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_translate)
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
        let model = Addr(x0);
        let delta = Addr(x1);
        let (walk, last) = translate(c, model, delta);
        if let Some(row) = last {
            abi::set_gpr128(c, V0, row.to_bits());
        }
        match walk {
            Walk::Empty(n) => abi::set_ret(c, n),
            Walk::Visited { segments, .. } => {
                // The final multiply is in the branch delay slot.
                let offset = abi::mult(c, segments, SEGMENT_SIZE);
                abi::set_word(c, V1, offset);
                abi::set_ret(c, 0);
            }
        }
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderModel_ApplyPose called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_apply_pose(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00310200;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_apply_pose)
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
        let model = Addr(x0);
        let roots = Addr(x1);
        let (walk, last) = apply_pose(c, model, roots);
        if let Some(pose) = last {
            abi::set_gpr128(c, V0, pose.rot.to_bits());
            abi::set_gpr128(c, V1, pose.pos.to_bits());
        }
        match walk {
            Walk::Empty(n) => abi::set_ret(c, n),
            Walk::Visited { segments, last } => {
                abi::mult(c, segments - 1, SEGMENT_SIZE);
                abi::set_word(c, V1, last.0);
                abi::set_ret(c, 0);
            }
        }
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderModel_BuildBoneMatrices called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_build_matrices(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003103f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_build_matrices)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let model = Addr(x0);
        let ra = abi::reg(c, RA);
        let result = build_matrices(c, model);
        finish(c, ra, result);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_Remove called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003145f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_remove)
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
        let list = x0;
        let target = ssx3_ee_rt::cpu::sx(x1);
        let ra = abi::reg(c, RA);
        let result = remove(c, list, target);
        finish(c, ra, result);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimSeqList_GetAt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_at(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314760;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_at)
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
        let link = match c.pc {
            0x0031_4760 => Link::Head(x0),
            0x0031_4768 => Link::Next(c.g[V1][0] as u32),
            pc => return c.jump_out(pc, 0x0031_4760, 0x0031_4784),
        };
        let index = ssx3_ee_rt::cpu::sx(x1) as i64;
        let node = get_at(c, link, index);
        abi::set_reg(c, V0, node);
        abi::set_reg(c, V1, node);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_0200, a_apply_pose, "RiderModel_ApplyPose"),
    (
        0x0031_03f0,
        a_build_matrices,
        "RiderModel_BuildBoneMatrices",
    ),
    (0x0031_0530, a_translate, "RiderModel_Translate"),
    (0x0031_45f8, a_remove, "AnimSeqList_Remove"),
    (0x0031_4760, a_get_at, "AnimSeqList_GetAt"),
];

const SEGMENT_SIZE: u32 = 0x58;
const DEF_SIZE: u32 = 0x50;
const PARENT: u32 = 0x12;
const ROTATION: u32 = 0x10;
const ORIGIN: Addr = Addr(0x004f_f130);

/// A segment's definitions are fixed on entry. The pose and matrix stores can
/// overwrite any of the other pointers, first indices or loop bounds.
enum Walk {
    Empty(u32),
    Visited { segments: u32, last: Addr },
}

/// Part `index`'s first bone, bone names and bone count; a missing parts array or a part past
/// it halts.
fn part_bones(
    c: &mut Cpu,
    parts: u32,
    index: u32,
    entry: u32,
    what: &'static str,
) -> (u32, u32, i32) {
    match read_record(c, parts, index, |p: &ModelPart| {
        (p.first_bone as u32, p.bone_names, p.num_bones)
    }) {
        Some(fields) => fields,
        None => {
            (c.hooks.fatal)(c, entry, what);
            (0, 0, 0)
        }
    }
}

fn walk_bones<const POSE: bool>(
    c: &mut Cpu,
    model: Addr,
    entry: u32,
    what: &'static str,
    mut visit: impl FnMut(&mut Cpu, u32, Addr),
) -> Walk {
    let count = read_model(c, model.0, |m| m.num_parts as u32);
    if count as i32 <= 0 {
        return Walk::Empty(count);
    }
    let mut index = 0u32;
    loop {
        let offset = index.wrapping_mul(SEGMENT_SIZE);
        let parts = read_model(c, model.0, |m| m.parts);
        let mut segment = Addr(parts).off(offset);
        let (mut first, names, mut n) = part_bones(c, parts, index, entry, what);
        let mut def = if POSE { Addr(names) } else { Addr(0) };
        let mut i = 0i32;
        while i < n {
            let bone = first.wrapping_add(i as u32);
            visit(c, bone, def);
            i += 1;
            def = def.off(DEF_SIZE);
            let parts = read_model(c, model.0, |m| m.parts);
            segment = Addr(parts).off(offset);
            (first, _, n) = part_bones(c, parts, index, entry, what);
        }
        index += 1;
        if index as i32 >= read_model(c, model.0, |m| m.num_parts) {
            return Walk::Visited {
                segments: index,
                last: segment,
            };
        }
    }
}

type Lanes = [VuF32; 4];
const ONES: Lanes = [VuF32::ONE; 4];

fn lanes(v: Vec4) -> Lanes {
    [v.x, v.y, v.z, v.w]
}

fn with_w([x, y, z, _]: Lanes, w: VuF32) -> Vec4 {
    Vec4 { x, y, z, w }
}

/// All four lanes added in VU float math (the old `vadd.xyzw vf5, vf3, vf4`).
fn add(lhs: Vec4, rhs: Vec4) -> Vec4 {
    let [x, y, z, w] = add4(lanes(lhs), lanes(rhs));
    Vec4 { x, y, z, w }
}

/// One of the old bodies' additions: the operands went through VF3 and VF4, the sum through VF5.
#[derive(Clone, Copy)]
struct Addition {
    lhs: Vec4,
    rhs: Vec4,
    sum: Vec4,
}

impl Addition {
    fn of(lhs: Vec4, rhs: Vec4) -> Addition {
        Addition {
            lhs,
            rhs,
            sum: add(lhs, rhs),
        }
    }

    /// The registers the addition leaves in VU0.
    fn publish(&self, c: &mut Cpu) {
        vu0_scratch::set_vf(c, 3, 0b1111, self.lhs);
        vu0_scratch::set_vf(c, 4, 0b1111, self.rhs);
        vu0_scratch::set_vf(c, 5, 0b1111, self.sum);
    }
}

/// The cross product in x, y and z; w is of no use.
fn cross(a: Lanes, b: Lanes) -> Lanes {
    let yzx = |[x, y, z, w]: Lanes| [y, z, x, w];
    let zxy = |[x, y, z, w]: Lanes| [z, x, y, w];
    msub4(mul4(yzx(a), zxy(b)), yzx(b), zxy(a))
}

/// What posing a bone leaves in VU0 besides its results.
struct PoseLeftovers {
    displacement: Vec4,
    parent: Vec4,
    /// `q × d` and `q × (q × d)`, the latter with the rotations' product of w.
    cross: Lanes,
    cross_twice: Vec4,
    acc: Vec4,
}

impl PoseLeftovers {
    /// VF6.w is not written. The addition of the position comes last, and sets
    /// VF3 to VF5.
    fn publish(&self, c: &mut Cpu) {
        vu0_scratch::set_vf(c, 6, 0b1110, with_w(self.cross, VuF32::ZERO));
        vu0_scratch::set_vf(c, 7, 0b1111, self.cross_twice);
        vu0_scratch::set_vf(c, 8, 0b1111, self.displacement);
        vu0_scratch::set_acc(c, 0b1111, self.acc);
        Addition::of(self.displacement, self.parent).publish(c);
    }
}

struct Rotation {
    value: Vec4,
    product_w: VuF32,
    /// The partial dot product, left in ACC.w.
    acc_w: VuF32,
}

/// Parent times local. No normalization.
fn compose_rotation(parent: Vec4, local: Vec4) -> Rotation {
    let (p, l) = (lanes(parent), lanes(local));
    let [x, y, z, w] = mul4(p, l);
    let acc = madd4(mul4(p, [l[3]; 4]), l, [p[3]; 4]);
    let acc_w = VuF32::msub(w - x, VuF32::ONE, y);
    Rotation {
        value: with_w(
            madd4(acc, cross(p, l), ONES),
            VuF32::msub(acc_w, VuF32::ONE, z),
        ),
        product_w: w,
        acc_w,
    }
}

struct Displacement {
    value: Vec4,
    cross: Lanes,
    cross_twice: Lanes,
    acc: Lanes,
}

/// Rotate the displacement d by q. Add w*(q × d) twice, then
/// q × (q × d) twice, rounding at each step.
fn rotate_offset(scaled: Vec4, origin: Vec4, q: Vec4) -> Displacement {
    let (s, o, q) = (lanes(scaled), lanes(origin), lanes(q));
    let d = std::array::from_fn(|i| s[i] - o[i]);
    let once = cross(q, d);
    let twice = cross(q, once);
    let w = [q[3]; 4];
    let acc = madd4(madd4(mul4(d, ONES), once, w), once, w);
    let acc = madd4(acc, twice, ONES);
    Displacement {
        value: with_w(madd4(acc, twice, ONES), VuF32::ZERO),
        cross: once,
        cross_twice: twice,
        acc,
    }
}

const APPLY_POSE: u32 = 0x0031_0200;
const WALK_MSG_POSE: &str = "RiderModel_ApplyPose: parts array missing or part past its block";
const WALK_MSG_TRANSLATE: &str = "RiderModel_Translate: parts array missing or part past its block";
const TRANSLATE: u32 = 0x0031_0530;

/// Bone `bone`'s entry of the model's local pose array at `field` (`MODEL_LOCAL_POS` or
/// `MODEL_LOCAL_ROT`); a missing array or a bone past it halts.
fn pose_entry(c: &mut Cpu, model: Addr, field: u32, bone: u32) -> [u32; 4] {
    match local_pose_entry(c, model.0, field, bone) {
        Some(entry) => entry,
        None => {
            (c.hooks.fatal)(
                c,
                APPLY_POSE,
                "RiderModel_ApplyPose: local pose array missing or bone past its block",
            );
            [0; 4]
        }
    }
}

/// A bone's rotation and position: its own transform (`local`, `scaled`) in its
/// parent's (`q`, `parent`).
fn pose(
    q: Vec4,
    local: Vec4,
    scaled: Vec4,
    origin: Vec4,
    parent: Vec4,
) -> (Vec4, Vec4, PoseLeftovers) {
    let rotation = compose_rotation(q, local);
    let offset = rotate_offset(scaled, origin, q);
    let displacement = offset.value;
    let pos = Vec4 {
        x: displacement.x + parent.x,
        y: displacement.y + parent.y,
        z: displacement.z + parent.z,
        w: displacement.w + parent.w,
    };
    let leftovers = PoseLeftovers {
        displacement,
        parent,
        cross: offset.cross,
        cross_twice: with_w(offset.cross_twice, rotation.product_w),
        acc: with_w(offset.acc, rotation.acc_w),
    };
    (rotation.value, pos, leftovers)
}

/// The parent of a posed bone: a root transform in guest memory, or a bone of the model's own
/// skeleton (a typed array).
#[derive(Clone, Copy)]
enum Parent {
    Root(Addr),
    Bone(u32),
}

/// Record index of a bone: `bone << 5` wraps in 32 bits on the old byte offset.
fn skel_index(bone: u32) -> u32 {
    (bone << 5) >> 5
}

/// Bone `bone`'s record of the skeleton; a missing array or a bone past it halts.
fn skel_record(c: &mut Cpu, entry: u32, what: &'static str, model: Addr, bone: u32) -> [u32; 8] {
    match skel_bone(c, model.0, skel_index(bone)) {
        Some(rec) => rec,
        None => {
            (c.hooks.fatal)(c, entry, what);
            [0; 8]
        }
    }
}

fn vec4_of(w: [u32; 4]) -> Vec4 {
    Vec4 {
        x: VuF32(w[0]),
        y: VuF32(w[1]),
        z: VuF32(w[2]),
        w: VuF32(w[3]),
    }
}

fn pose_bone(
    c: &mut Cpu,
    model: Addr,
    bone: u32,
    parent: Parent,
) -> (BoneTransform, PoseLeftovers) {
    let translation = pose_entry(c, model, MODEL_LOCAL_POS, bone);
    let [sx, sy, sz] = read_model(c, model.0, |m| {
        [m.scale[0], m.scale[1], m.scale[2]].map(|x| FpuF32(x.to_bits()))
    });
    let [tx, ty, tz, _] = translation.map(FpuF32);
    // The original scales w too, and nothing uses it.
    let scaled = Vec4 {
        x: VuF32((tx * sx).0),
        y: VuF32((ty * sy).0),
        z: VuF32((tz * sz).0),
        w: VuF32::ZERO,
    };
    let [lx, ly, lz, lw] = pose_entry(c, model, MODEL_LOCAL_ROT, bone).map(VuF32);
    let local = Vec4 {
        x: lx,
        y: ly,
        z: lz,
        w: lw,
    };
    const MSG: &str = "RiderModel_ApplyPose: skeleton array missing or bone past its block";
    // Nothing between the two parent reads writes the skeleton: read the parent once.
    let (parent_pos, q) = match parent {
        Parent::Root(root) => {
            let q = root.off(ROTATION).read_vec4(c);
            (root.read_vec4(c), q)
        }
        Parent::Bone(index) => {
            let rec = skel_record(c, APPLY_POSE, MSG, model, index);
            (
                vec4_of([rec[0], rec[1], rec[2], rec[3]]),
                vec4_of([rec[4], rec[5], rec[6], rec[7]]),
            )
        }
    };
    let origin = ORIGIN.read_vec4(c);
    let (rot, pos, leftovers) = pose(q, local, scaled, origin, parent_pos);
    let rec = [
        pos.x.0, pos.y.0, pos.z.0, pos.w.0, rot.x.0, rot.y.0, rot.z.0, rot.w.0,
    ];
    if !set_skel_bone(c, model.0, skel_index(bone), rec) {
        (c.hooks.fatal)(c, APPLY_POSE, MSG);
    }
    (BoneTransform { pos, rot }, leftovers)
}

/// Compose local bone transforms with their parents, consuming one root per negative parent.
fn apply_pose(c: &mut Cpu, model: Addr, mut roots: Addr) -> (Walk, Option<BoneTransform>) {
    let mut last = None;
    let walk = walk_bones::<true>(c, model, APPLY_POSE, WALK_MSG_POSE, |c, bone, def| {
        let parent_index = def.off(PARENT).read_u16(c) as i16;
        let parent = if parent_index < 0 {
            let root = roots;
            roots = roots.off(0x20);
            Parent::Root(root)
        } else {
            Parent::Bone(parent_index as u32)
        };
        last = Some(pose_bone(c, model, bone, parent));
    });
    let last = last.map(|(pose, leftovers)| {
        leftovers.publish(c);
        pose
    });
    (walk, last)
}

fn a_apply_pose(c: &mut Cpu) {
    let model = Addr(abi::arg(c, 0));
    let roots = Addr(abi::arg(c, 1));
    let (walk, last) = apply_pose(c, model, roots);
    if let Some(pose) = last {
        abi::set_gpr128(c, V0, pose.rot.to_bits());
        abi::set_gpr128(c, V1, pose.pos.to_bits());
    }
    match walk {
        Walk::Empty(n) => abi::set_ret(c, n),
        Walk::Visited { segments, last } => {
            abi::mult(c, segments - 1, SEGMENT_SIZE);
            abi::set_word(c, V1, last.0);
            abi::set_ret(c, 0);
        }
    }
    abi::ret(c);
}

/// The delta can itself be a position. The two matrix arrays can also
/// refer to the same rows, in which case each row receives both adds.
fn translate(c: &mut Cpu, model: Addr, delta: Addr) -> (Walk, Option<Vec4>) {
    let mut last = None;
    // The last addition, whose registers stay in VU0 (nothing in the walk reads them).
    let mut last_add: Option<Addition> = None;
    let walk = walk_bones::<false>(c, model, TRANSLATE, WALK_MSG_TRANSLATE, |c, bone, _| {
        const MSG: &str =
            "RiderModel_Translate: skeleton or matrix array missing or bone past its block";
        let index = skel_index(bone);
        let mut rec = skel_record(c, TRANSLATE, MSG, model, bone);
        let old = vec4_of([rec[0], rec[1], rec[2], rec[3]]);
        let shift = c.peek_at(&[delta.0], |c| delta.read_vec4(c));
        let addition = Addition::of(old, shift);
        last_add = Some(addition);
        let sum = addition.sum;
        rec[..4].copy_from_slice(&[sum.x.0, sum.y.0, sum.z.0, sum.w.0]);
        if !set_skel_bone(c, model.0, index, rec) {
            (c.hooks.fatal)(c, TRANSLATE, MSG);
        }
        // The matrix row is the translation row (`+0x30`) of the bone's `bone << 6` matrix.
        let mindex = (bone << 6) >> 6;
        for field in [MODEL_SKEL, MODEL_SKEL_SCALED] {
            let Some(mut m) = skel_matrix(c, model.0, field, mindex) else {
                (c.hooks.fatal)(c, TRANSLATE, MSG);
                continue;
            };
            let old = vec4_of([m[12], m[13], m[14], m[15]]);
            let shift = c.peek_at(&[delta.0], |c| delta.read_vec4(c));
            let addition = Addition::of(old, shift);
            last_add = Some(addition);
            let sum = addition.sum;
            m[12..].copy_from_slice(&[sum.x.0, sum.y.0, sum.z.0, sum.w.0]);
            if !set_skel_matrix(c, model.0, field, mindex, m) {
                (c.hooks.fatal)(c, TRANSLATE, MSG);
            }
            last = Some(sum);
        }
    });
    if let Some(addition) = last_add {
        addition.publish(c);
    }
    (walk, last)
}

fn a_translate(c: &mut Cpu) {
    let model = Addr(abi::arg(c, 0));
    let delta = Addr(abi::arg(c, 1));
    let (walk, last) = translate(c, model, delta);
    if let Some(row) = last {
        abi::set_gpr128(c, V0, row.to_bits());
    }
    match walk {
        Walk::Empty(n) => abi::set_ret(c, n),
        Walk::Visited { segments, .. } => {
            // The final multiply is in the branch delay slot.
            let offset = abi::mult(c, segments, SEGMENT_SIZE);
            abi::set_word(c, V1, offset);
            abi::set_ret(c, 0);
        }
    }
    abi::ret(c);
}

const BUILD_MATRIX: u32 = 0x0031_0120;

/// Return `result` to the caller at `ra` (the calls in between set `ra`); after an unwind leave
/// the callee's `pc`.
fn finish(c: &mut Cpu, ra: u64, result: Result<u32, Unwound>) {
    if let Ok(result) = result {
        abi::set_ret(c, result);
        abi::set_reg(c, RA, ra);
        abi::ret(c);
    }
}

/// Build the local and skin matrices in bone order. The callee can replace the array.
fn build_matrices(c: &mut Cpu, model: Addr) -> Result<u32, Unwound> {
    let count = read_model(c, model.0, |m| m.num_bones as u32);
    if count as i32 <= 0 {
        return Ok(count);
    }
    let mut index = 0u32;
    loop {
        let bones = Addr(model_array(c, model.0, MODEL_BONES));
        let transform = bones.off(index << 5);
        // A callee that unwinds before writing its result still sees the array.
        abi::set_ret(c, bones.0);
        gcall(c, BUILD_MATRIX, [model.0, index, transform.0])?;
        index += 1;
        if index as i32 >= read_model(c, model.0, |m| m.num_bones) {
            return Ok(0);
        }
    }
}

fn a_build_matrices(c: &mut Cpu) {
    let model = Addr(abi::arg(c, 0));
    let ra = abi::reg(c, RA);
    let result = build_matrices(c, model);
    finish(c, ra, result);
}

/// A link of a sequencer's list: the sequencer's first sequence or a sequence's next one.
#[derive(Clone, Copy)]
enum Link {
    Head(u32),
    Next(u32),
}

impl Link {
    /// The guest address of the link word.
    fn addr(self) -> u32 {
        match self {
            Link::Head(list) => list.wrapping_add(4),
            Link::Next(node) => node.wrapping_add(0xc8),
        }
    }

    /// The sequence it points to, sign-extended as a loaded word.
    fn load(self, c: &mut Cpu) -> u64 {
        let word = match self {
            Link::Head(list) => read_sequencer(c, list, |s| s.play_list),
            Link::Next(node) => read_sequence(c, node, |s| s.next),
        };
        word as i32 as i64 as u64
    }

    fn store(self, c: &mut Cpu, to: u64) {
        let to = to as u32;
        match self {
            Link::Head(list) => with_sequencer(c, list, |s| s.play_list = to),
            Link::Next(node) => with_sequence(c, node, |s| s.next = to),
        }
    }
}

/// Unlink a sequence before freeing its triggers and releasing it, then update the list count.
fn remove(c: &mut Cpu, list: u32, target: u64) -> Result<u32, Unwound> {
    let mut link = Link::Head(list);
    let mut successor = link.load(c);
    while successor != 0 {
        let node = link.load(c);
        let next = Link::Next(node as u32);
        successor = next.load(c);
        if node == target {
            link.store(c, successor);
            // Preserve both results across calls that can leave either untouched.
            abi::set_reg(c, V0, successor);
            abi::set_word(c, V1, link.addr());
            if node != 0 {
                crate::animsequencer::call_free_triggers(c, node as u32)?;
                ssx3_game_mem::delete::call_builtin_delete_a(c, node as u32)?;
            }
            let remaining = with_sequencer(c, list, |s| {
                s.num_playing = s.num_playing.wrapping_sub(1);
                s.num_playing as u32
            });
            return Ok(remaining);
        }
        link = next;
    }
    abi::set_word(c, V1, link.addr());
    Ok(0)
}

fn a_remove(c: &mut Cpu) {
    let list = abi::arg(c, 0);
    let target = abi::arg64(c, 1);
    let ra = abi::reg(c, RA);
    let result = remove(c, list, target);
    finish(c, ra, result);
}

/// Start with the list head link, or a sequence's next link after a resume.
/// Only the first test sees the full index. Each non-null node consumes one
/// signed word decrement when following its link.
fn get_at(c: &mut Cpu, mut link: Link, mut index: i64) -> u64 {
    loop {
        let node = link.load(c);
        if node == 0 || index <= 0 {
            return node;
        }
        index = (index as i32).wrapping_sub(1) as i64;
        link = Link::Next(node as u32);
    }
}

fn a_get_at(c: &mut Cpu) {
    let link = match c.pc {
        0x0031_4760 => Link::Head(abi::arg(c, 0)),
        0x0031_4768 => Link::Next(c.g[V1][0] as u32),
        pc => return c.jump_out(pc, 0x0031_4760, 0x0031_4784),
    };
    let index = abi::arg64(c, 1) as i64;
    let node = get_at(c, link, index);
    abi::set_reg(c, V0, node);
    abi::set_reg(c, V1, node);
    abi::ret(c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animmodel::{BonePose, SkelMatrices, SkelPoses};
    use crate::difftest::{DATA, Rng, SP as STACK, fakes, put_vec};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, SP};
    use ssx3_ee_rt::vu0::{Src, Vu0, W, X, Y, Z};

    const MODEL: u32 = DATA + 0x65_0040;
    const SEG: u32 = MODEL + 0x400;
    const DEF: u32 = MODEL + 0x800;
    const ROOTS: u32 = MODEL + 0x1000;
    const POSE: u32 = MODEL + 0x2000;
    const MAT: u32 = MODEL + 0x3000;
    const SCALED: u32 = MODEL + 0x4000;
    const TRANS: u32 = MODEL + 0x5000;
    const QUAT: u32 = MODEL + 0x5100;
    const LIST: u32 = MODEL + 0x6000;
    const HEAD: u32 = LIST + 0x100;
    const GATE: u32 = MODEL + 0x7000;
    const MAGIC: u32 = 0x3102_45f8;
    const CALLS: u32 = GATE + 4;
    const STOP: u32 = GATE + 8;
    const MODE: u32 = GATE + 12;
    const OUT: u32 = MODEL + 0x8000;

    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, entry as u64, 0);
        c.pc = entry;
        // Trigger a nonzero MAC via arithmetic. VI17 is read-only.
        c.vu0().sub(0b1111, 0, 0, Src::Vec(0));
        for vi in (1..=16).chain([18, 20, 21, 22, 27]) {
            c.vu0().write_ctrl(vi, r.next_u32());
        }
        c.g[A0][0] = 0x9abc_1234_0000_0000 | MODEL as u64;
        c.g[A1][0] = 0xfeed_beef_0000_0000 | ROOTS as u64;
        r
    }

    /// The stack pointer as the journals record it: anywhere in the stack window or at the
    /// fixture's `sp` is one token (the old bodies leave their frame open when a callee unwinds
    /// and call with it open; the typed ones have none).
    fn sp_token(sp: u64) -> u64 {
        if (STACK - 0x4000..=STACK).contains(&(sp as u32)) {
            STACK as u64
        } else {
            sp
        }
    }

    fn journal(c: &mut Cpu) {
        for (i, reg) in [V0, V1, SP].into_iter().enumerate() {
            let mut value = abi::gpr128(c, reg);
            if reg == SP {
                value = (value & !(u64::MAX as u128)) | sp_token(value as u64) as u128;
            }
            c.bus.write128(OUT + 16 * i as u32, value);
        }
        c.bus.write64(OUT + 0x300, c.lo[0]);
        c.bus.write64(OUT + 0x308, c.hi[0]);
        c.bus.write32(OUT + 0x30, c.pc);
        for f in 12..=15 {
            c.bus.write32(OUT + 0x40 + 4 * f as u32, c.f[f]);
        }
        for reg in 1..32 {
            let value = c.vu0().vf(reg);
            put_vec(c, OUT + 0x80 + 16 * reg as u32, value);
        }
        let acc = c.vu0().acc();
        put_vec(c, OUT + 0x280, acc);
        for vi in (1..=23).chain([27]) {
            let value = c.vu0().read_ctrl(vi);
            c.bus.write32(OUT + 0x290 + 4 * vi, value);
        }
        if c.bus.read32(GATE) == MAGIC {
            let stop = c.bus.read32(STOP);
            if stop != 0 {
                assert_eq!(c.bus.read32(CALLS), stop);
                assert_eq!(c.pc, 0xdead_0000 + stop * 16);
                assert_eq!(sp_token(abi::reg(c, SP)), STACK as u64);
            }
        }
    }

    /// The journal's MAC, status and clip words (VI16..VI18): the typed VU arithmetic does not
    /// keep the flags.
    fn drop_flags(c: &mut Cpu) {
        for vi in 16..=18 {
            c.bus.write32(OUT + 0x290 + 4 * vi, 0);
        }
    }

    fn model(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = setup(c, seed, entry);
        let shape = seed % 12;
        let segments = match shape {
            0 => 0,
            1 => u32::MAX,
            2 | 3 | 8..=11 => 1,
            _ => 3,
        };
        for (off, value) in [
            (8, segments),
            (0xc, SEG),
            (0x10, 4),
            (0x24, TRANS),
            (0x28, QUAT),
            (0x2c, POSE),
            (0x30, MAT),
            (0x34, if shape == 6 { MAT } else { SCALED }),
        ] {
            c.bus.write32(MODEL + off, value);
        }
        for i in 0..3 {
            let seg = SEG + i * 0x58;
            let defs = DEF + i * 0x200;
            let n = match (shape, i) {
                (2, _) | (_, 1) => 0,
                (3, _) | (7, 2) => u32::MAX,
                (8..=11, _) => 2,
                _ => 4,
            };
            c.bus.write32(seg + 4, i * 4);
            c.bus.write32(seg + 0x38, defs);
            c.bus.write32(seg + 0x44, n);
            for (j, parent) in [u16::MAX, 0, 0x8000, 2].into_iter().enumerate() {
                c.bus.write16(defs + 0x12 + 0x50 * j as u32, parent);
            }
        }
        let mut random = || {
            std::array::from_fn(|_| {
                if seed / 12 % 2 == 0 {
                    r.f32(3.0)
                } else {
                    r.edge_f32()
                }
            })
        };
        // The parts are a typed array of 3 records.
        c.note_block(SEG, 3 * 0x58);
        c.note_block(TRANS, 16 * 16);
        c.note_block(QUAT, 16 * 16);
        // The skeleton and the two matrix arrays are typed arrays of 16 bones, each its own block.
        c.note_block(POSE, 16 * 0x20);
        c.note_block(MAT, 16 * 0x40);
        c.note_block(SCALED, 16 * 0x40);
        for (at, n) in [
            (ROOTS, 16),
            (POSE, 32),
            (MAT, 64),
            (SCALED, 64),
            (TRANS, 16),
            (QUAT, 16),
            (MODEL + 0x140, 1),
            (0x004f_f130, 1),
        ] {
            for i in 0..n {
                put_vec(c, at + 16 * i, random());
            }
        }
    }

    /// Half of the seeds: the skeleton, the two matrix arrays and the local pose are live typed
    /// arrays, as the game's are (called after every raw write to them). Not for the bone
    /// matrices' test: its fake writes into the skeleton through a pointer.
    fn adopt_arrays(c: &mut Cpu, seed: u32) {
        if (seed / 2) % 2 == 1 {
            c.array::<SkelPoses>(POSE);
            c.array::<SkelMatrices>(MAT);
            c.array::<SkelMatrices>(SCALED);
            c.array::<BonePose>(TRANS);
            c.array::<BonePose>(QUAT);
        }
    }

    fn load(vu: &mut dyn Vu0, reg: usize, v: Vec4) {
        vu.set_vf(reg, [v.x.0, v.y.0, v.z.0, v.w.0]);
    }

    fn vector(vu: &dyn Vu0, reg: usize) -> Vec4 {
        let [x, y, z, w] = vu.vf(reg).map(VuF32);
        Vec4 { x, y, z, w }
    }

    fn add_on_vu0(vu: &mut dyn Vu0, lhs: Vec4, rhs: Vec4) -> Vec4 {
        load(vu, 3, lhs);
        load(vu, 4, rhs);
        vu.add(0b1111, 5, 3, Src::Vec(4));
        vector(vu, 5)
    }

    /// The original's operations for one bone: the rotation, the displacement and
    /// the position.
    fn pose_on_vu0(vu: &mut dyn Vu0, [q, local, scaled, origin, parent]: [Vec4; 5]) -> [Vec4; 3] {
        load(vu, 4, q);
        load(vu, 5, local);
        vu.mul(0b1111, 7, 4, Src::Vec(5));
        vu.opmula(4, 5);
        vu.opmsub(6, 5, 4);
        vu.mula(0b1110, 4, Src::Bc(5, W));
        vu.madda(0b1110, 5, Src::Bc(4, W));
        vu.suba(0b0001, 7, Src::Bc(7, X));
        vu.msuba(0b0001, 0, Src::Bc(7, Y));
        vu.msub(0b0001, 8, 0, Src::Bc(7, Z));
        vu.madd(0b1110, 8, 6, Src::Bc(0, W));
        let rotation = vector(vu, 8);
        load(vu, 3, scaled);
        load(vu, 4, origin);
        vu.sub(0b1111, 5, 3, Src::Vec(4));
        load(vu, 4, q);
        vu.sub(0b0001, 8, 8, Src::Vec(8));
        vu.opmula(4, 5);
        vu.opmsub(6, 5, 4);
        vu.opmula(4, 6);
        vu.opmsub(7, 6, 4);
        vu.mula(0b1110, 5, Src::Bc(0, W));
        vu.madda(0b1110, 6, Src::Bc(4, W));
        vu.madda(0b1110, 6, Src::Bc(4, W));
        vu.madda(0b1110, 7, Src::Bc(0, W));
        vu.madd(0b1110, 8, 7, Src::Bc(0, W));
        let displacement = vector(vu, 8);
        [rotation, displacement, add_on_vu0(vu, displacement, parent)]
    }

    /// The results, VF1-31 and ACC of one bone. (The MAC and status flags are not kept.)
    #[test]
    fn posed_bones_match_vu0() {
        let mut c = crate::difftest::fresh();
        let mut r = Rng(0x706f_7365);
        for n in 0..20_000 {
            let inputs: [Vec4; 5] = std::array::from_fn(|_| {
                vec4_of(std::array::from_fn(|_| match n % 4 {
                    0 => r.edge_f32(),
                    1 => r.next_u32(),
                    _ => r.f32(3.0),
                }))
            });
            let [q, local, scaled, origin, parent] = inputs;
            let old = std::array::from_fn(|_| r.next_u32());
            let registers = |c: &mut Cpu, pose: &dyn Fn(&mut Cpu) -> [Vec4; 3]| {
                for reg in 1..32 {
                    c.vu0().set_vf(reg, old);
                }
                c.vu0().set_acc(old);
                let results = pose(c);
                let vf: Vec<_> = (0..32).map(|reg| c.vu0().vf(reg)).collect();
                (results, vf, c.vu0().acc())
            };
            let want = registers(&mut c, &|c| pose_on_vu0(&mut *c.vu0(), inputs));
            let got = registers(&mut c, &|c| {
                let (rotation, pos, leftovers) = pose(q, local, scaled, origin, parent);
                leftovers.publish(c);
                [rotation, leftovers.displacement, pos]
            });
            assert_eq!(got, want, "case {n}: {inputs:x?}");
        }
    }

    // Nonpositive segment/bone counts, multiple roots, parent zero, trailing
    // empty segments and stores over the next bone's input or segment fields.
    #[test]
    fn apply_pose_boundary() {
        fn typed(c: &mut Cpu) {
            c.hooks.fatal = |_, at, what| panic!("{at:#x}: {what}");
            a_apply_pose(c);
            journal(c);
            drop_flags(c);
        }
        fakes::boundary_mapped(
            typed,
            96,
            &|c, seed| {
                model(c, seed, 0x0031_0200);
                // The shapes that pointed the bones, the roots or a model field at another
                // array (aliasing the typed skeleton with guest memory) are gone: the game never
                // does that. Shapes 9..=11 keep the identity displacement (a zero pose offset).
                if let 9..=11 = seed % 12 {
                    put_vec(c, 0x004f_f130, [0; 4]);
                    put_vec(c, MODEL + 0x140, [0; 4]);
                    put_vec(c, ROOTS + 0x20, [0; 4]);
                    c.bus.write16(DEF + 0x62, u16::MAX);
                }
                adopt_arrays(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Delta in guest memory of its own, the matrix pointers distinct or one block; zero and
    // negative counts.
    #[test]
    fn translate_boundary() {
        fn typed(c: &mut Cpu) {
            a_translate(c);
            journal(c);
            drop_flags(c);
        }
        fakes::boundary_mapped(
            typed,
            96,
            &|c, seed| {
                model(c, seed, 0x0031_0530);
                // The deltas and bone pointers that aliased the typed arrays are gone; the delta
                // is a guest vector of its own. Shape 6 keeps both matrix pointers on one
                // block (the same typed array: each row receives both adds).
                if let 4 | 5 | 7 = seed % 12 {
                    c.g[A1][0] = (TRANS + 0x30) as u64;
                }
                adopt_arrays(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Override slots are shared by this test binary. Fall through to the
    // previous owner on every machine except this fixture.
    fn arm(c: &mut Cpu, stop: u32, mode: u32) {
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(STOP, stop);
        c.bus.write32(MODE, mode);
    }
    fn record(c: &mut Cpu) -> u32 {
        let call = c.bus.read32(CALLS) + 1;
        c.bus.write32(CALLS, call);
        let at = GATE + 0x40 + call * 0x20;
        c.bus.write32(at, c.pc);
        c.bus.write32(at + 4, abi::arg(c, 0));
        c.bus.write64(at + 8, sp_token(abi::reg(c, SP)));
        c.bus.write32(at + 16, c.f[14]);
        c.bus.write32(at + 20, c.f[15]);
        c.bus.write64(at + 24, c.g[V0][0]);
        call
    }

    fn answer(c: &mut Cpu, call: u32) {
        // A final call may leave the preceding result in v0, even on unwind.
        let preserve = c.bus.read32(MODE) & (1 << (call - 1)) == 0;
        if !preserve {
            let bits = fakes::mix(c.pc as u64 ^ ((call as u64) << 32));
            c.g[V0] = [bits, !bits];
            c.g[V1] = [!bits, bits];
            c.f[0] = bits as u32;
            c.vu0().set_vf(9, [bits as u32; 4]);
        }
        if c.bus.read32(STOP) == call {
            c.pc = 0xdead_0000 + call * 16;
        } else {
            abi::ret(c);
        }
    }

    fn fake_build(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let call = record(c);
        let model = abi::arg(c, 0);
        let bone = abi::arg(c, 1);
        let transform = abi::r32(c, A2);
        c.bus.write32(transform + 4, bone ^ 0xfeed_f00d);
        if call == 1 {
            // Change both address and sign, preserving the same RAM mapping.
            c.bus.write32(model + 0x2c, (POSE + 0x400) | 0xa000_0000);
            c.bus.write32(model + 0x10, 3);
        }
        answer(c, call);
    }

    // Real matrix calls, zero/negative counts, and a write-through callee
    // that shrinks the array and changes its base. Unwind on calls 1 and 3.
    #[test]
    fn build_bone_matrices_boundary() {
        fn typed(c: &mut Cpu) {
            a_build_matrices(c);
            journal(c);
        }
        fakes::hook(0x0031_0120, fake_build);
        fakes::boundary(typed, 64, &|c, seed| {
            model(c, seed, 0x0031_03f0);
            match seed % 8 {
                0 => arm(c, 1, 0),
                // The first two calls clobber v0. The third preserves or replaces it.
                1 => arm(c, 3, if seed & 8 == 0 { 3 } else { 7 }),
                2 => arm(c, 0, if seed & 8 == 0 { 3 } else { 7 }),
                3 => c.bus.write32(MODEL + 0x10, 0),
                4 => c.bus.write32(MODEL + 0x10, 0xffff_fffe),
                5 => c.bus.write32(MODEL + 0x10, 1),
                6 => c.bus.write32(MODEL + 0x34, MAT),
                _ => {}
            }
        });
    }

    fn list(c: &mut Cpu, seed: u32, entry: u32, empty: bool) {
        setup(c, seed, entry);
        c.g[A0][0] = 0x7654_3210_0000_0000 | LIST as u64;
        c.bus.write32(LIST, if empty { 0 } else { 3 });
        c.bus.write32(LIST + 4, if empty { 0 } else { HEAD });
        c.bus.write32(HEAD + 0xc8, HEAD + 0x100);
        c.bus.write32(HEAD + 0x1c8, HEAD + 0x200);
        c.bus.write32(HEAD + 0x2c8, 0);
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let call = record(c);
        let node = abi::arg(c, 0);
        // Save the link as seen at FreeTriggers entry, then clobber next
        // and the argument so a late unlink or stale delete is observable.
        let link = if node & 0x1fff_ffff == HEAD {
            LIST + 4
        } else {
            node - 0x100 + 0xc8
        };
        let observed = c.bus.read32(link);
        c.bus.write32(GATE + 0x20, observed);
        c.bus.write32(node + 0xc8, 0xfade_fade);
        c.g[A0][0] = 0;
        answer(c, call);
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let call = record(c);
        let node = abi::arg(c, 0);
        c.bus.write32(node, 0xdead_beef);
        if c.bus.read32(MODE) != 0 {
            c.bus.write32(LIST, 0);
        }
        answer(c, call);
    }

    // Empty, miss, same low word with different high bits, head/middle/tail,
    // both unmodified and clobbered results, and unwind at either call.
    #[test]
    fn anim_seq_list_remove_boundary() {
        fn typed(c: &mut Cpu) {
            a_remove(c);
            journal(c);
        }
        fakes::hook(0x0031_3c08, fake_free);
        fakes::hook(0x0031_7e50, fake_delete);
        fakes::boundary(typed, 64, &|c, seed| {
            let shape = seed % 10;
            list(c, seed, 0x0031_45f8, shape == 3);
            let target = match shape {
                0 | 1 | 6 => (HEAD + 0x100) as u64,
                2 | 3 => HEAD as u64,
                4 => 0,
                5 => 0x1234_0000_0000_0000 | HEAD as u64,
                7 => (HEAD + 0x200) as u64,
                8 => (HEAD + 0x300) as u64,
                _ => {
                    c.bus.write32(LIST + 4, HEAD | 0x8000_0000);
                    (HEAD | 0x8000_0000) as i32 as i64 as u64
                }
            };
            c.g[A1][0] = target;
            arm(
                c,
                match shape {
                    0 => 1,
                    1 => 2,
                    _ => 0,
                },
                // Cross each exit with independent writes by FreeTriggers and delete.
                (seed / 10) % 4,
            );
        });
    }

    // Direct and resumed walks. The sign of the full initial index can
    // disagree with that of its low word.
    #[test]
    fn anim_seq_list_get_at_boundary() {
        fn typed(c: &mut Cpu) {
            a_get_at(c);
            journal(c);
        }
        fakes::boundary_mapped(
            typed,
            48,
            &|c, seed| {
                let shape = seed % 12;
                list(c, seed, 0x0031_4760, shape == 0);
                c.g[A1][0] = match shape {
                    0 | 1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => u64::MAX,
                    6 => 0x1_0000_0000,
                    7 => 0x8000_0000_0000_0001,
                    8 => 0x8000_0000,
                    9 | 10 => {
                        c.pc = 0x0031_4768;
                        c.g[V1][0] = 0x8888_7777_0000_0000
                            | (HEAD + if shape == 9 { 0 } else { 0x200 }) as u64;
                        1
                    }
                    _ => {
                        c.bus.write32(LIST + 4, HEAD | 0x8000_0000);
                        0
                    }
                };
            },
            fakes::kernel_map,
            &[],
        );
    }
}
