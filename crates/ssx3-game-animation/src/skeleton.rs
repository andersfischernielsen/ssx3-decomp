//! Rider skeleton transforms (cAnimModel) and animation sequence list operations.
//! Transforms stay in their guest arrays. The quaternion and position intermediates
//! are values, with VU arithmetic in the original order for ACC, MAC and status.

use crate::abi;
use crate::animmodel::{
    BonePose, MODEL_SKEL, MODEL_SKEL_SCALED, set_skel_bone, set_skel_matrix, skel_bone, skel_matrix,
};
use crate::bone_matrix::BoneTransform;
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, SP, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::{Src, Vu0, W, X, Y, Z};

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

const SEGMENT_COUNT: u32 = 8;
const SEGMENTS: u32 = 0xc;
const BONE_COUNT: u32 = 0x10;
const TRANSLATIONS: u32 = 0x24;
const ROTATIONS: u32 = 0x28;
const BONES: u32 = 0x2c;
const SCALE: u32 = 0x140;

const SEGMENT_SIZE: u32 = 0x58;
const FIRST_BONE: u32 = 4;
const DEFS: u32 = 0x38;
const SEGMENT_BONES: u32 = 0x44;
const DEF_SIZE: u32 = 0x50;
const PARENT: u32 = 0x12;
const ROTATION: u32 = 0x10;
const ORIGIN: Addr = Addr(0x004f_f130);

fn base(c: &mut Cpu, object: Addr, field: u32) -> Addr {
    Addr(object.off(field).read_u32(c))
}

/// A segment's definitions are fixed on entry. The pose and matrix stores can
/// overwrite any of the other pointers, first indices or loop bounds.
enum Walk {
    Empty(u32),
    Visited { segments: u32, last: Addr },
}

fn walk_bones<const POSE: bool>(
    c: &mut Cpu,
    model: Addr,
    mut visit: impl FnMut(&mut Cpu, u32, Addr),
) -> Walk {
    let count = model.off(SEGMENT_COUNT).read_u32(c);
    if count as i32 <= 0 {
        return Walk::Empty(count);
    }
    let mut index = 0u32;
    loop {
        let offset = index.wrapping_mul(SEGMENT_SIZE);
        let mut segment = base(c, model, SEGMENTS).off(offset);
        let mut n = segment.off(SEGMENT_BONES).read_u32(c) as i32;
        let mut def = if POSE {
            base(c, segment, DEFS)
        } else {
            Addr(0)
        };
        let mut i = 0i32;
        while i < n {
            let bone = segment.off(FIRST_BONE).read_u32(c).wrapping_add(i as u32);
            visit(c, bone, def);
            i += 1;
            def = def.off(DEF_SIZE);
            segment = base(c, model, SEGMENTS).off(offset);
            n = segment.off(SEGMENT_BONES).read_u32(c) as i32;
        }
        index += 1;
        if index as i32 >= model.off(SEGMENT_COUNT).read_u32(c) as i32 {
            return Walk::Visited {
                segments: index,
                last: segment,
            };
        }
    }
}

fn load(vu: &mut dyn Vu0, reg: usize, v: Vec4) {
    vu.set_vf(reg, [v.x.0, v.y.0, v.z.0, v.w.0]);
}

fn vector(vu: &dyn Vu0, reg: usize) -> Vec4 {
    let [x, y, z, w] = vu.vf(reg).map(VuF32);
    Vec4 { x, y, z, w }
}

fn add(vu: &mut dyn Vu0, lhs: Vec4, rhs: Vec4) -> Vec4 {
    load(vu, 3, lhs);
    load(vu, 4, rhs);
    vu.add(0b1111, 5, 3, Src::Vec(4));
    vector(vu, 5)
}

/// Parent times local. No normalization. ACC.w retains the partial dot
/// product and the cross product writes only vf6.xyz.
fn compose_rotation(vu: &mut dyn Vu0, parent: Vec4, local: Vec4) -> Vec4 {
    load(vu, 4, parent);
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
    vector(vu, 8)
}

/// Rotate the displacement d by q. Add w*(q × d) twice, then
/// q × (q × d) twice, rounding at each step.
fn rotate_offset(vu: &mut dyn Vu0, scaled: Vec4, origin: Vec4, q: Vec4) -> Vec4 {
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
    vector(vu, 8)
}

const APPLY_POSE: u32 = 0x0031_0200;
const TRANSLATE: u32 = 0x0031_0530;

/// Bone `bone`'s entry of the model's local pose array at `field` (`localPos` / `localRot`).
/// The bone stores can land on the array's own block, so the array is read as it is when the
/// bone is posed. A pointer in no live block, or a bone past the block, halts.
fn pose_entry(c: &mut Cpu, model: Addr, field: u32, bone: u32) -> [u32; 4] {
    let array = base(c, model, field).0;
    match c.read_array::<BonePose, _>(array, |t| t.get(bone).copied()) {
        Some(Some(entry)) => entry,
        _ => {
            (c.hooks.fatal)(
                c,
                APPLY_POSE,
                "RiderModel_ApplyPose: local pose array missing or bone past its block",
            );
            [0; 4]
        }
    }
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

fn pose_bone(c: &mut Cpu, model: Addr, bone: u32, parent: Parent) -> BoneTransform {
    let translation = pose_entry(c, model, TRANSLATIONS, bone);
    let scale = model.off(SCALE);
    let [sx, sy, sz, sw] = [0, 4, 8, 12].map(|offset| scale.off(offset).read_fpu(c));
    let [tx, ty, tz, tw] = translation.map(FpuF32);
    let [x, y, z, w] = [tx * sx, ty * sy, tz * sz, tw * sw];
    let scaled = Vec4 {
        x: VuF32(x.0),
        y: VuF32(y.0),
        z: VuF32(z.0),
        w: VuF32(w.0),
    };
    let [lx, ly, lz, lw] = pose_entry(c, model, ROTATIONS, bone).map(VuF32);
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
    let rot = compose_rotation(c.vu0(), q, local);
    let origin = ORIGIN.read_vec4(c);
    let displacement = rotate_offset(c.vu0(), scaled, origin, q);
    let pos = add(c.vu0(), displacement, parent_pos);
    let rec = [
        pos.x.0, pos.y.0, pos.z.0, pos.w.0, rot.x.0, rot.y.0, rot.z.0, rot.w.0,
    ];
    if !set_skel_bone(c, model.0, skel_index(bone), rec) {
        (c.hooks.fatal)(c, APPLY_POSE, MSG);
    }
    BoneTransform { pos, rot }
}

/// Compose local bone transforms with their parents, consuming one root per negative parent.
fn apply_pose(c: &mut Cpu, model: Addr, mut roots: Addr) -> (Walk, Option<BoneTransform>) {
    let mut last = None;
    let walk = walk_bones::<true>(c, model, |c, bone, def| {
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
    let walk = walk_bones::<false>(c, model, |c, bone, _| {
        const MSG: &str =
            "RiderModel_Translate: skeleton or matrix array missing or bone past its block";
        let index = skel_index(bone);
        let mut rec = skel_record(c, TRANSLATE, MSG, model, bone);
        let old = vec4_of([rec[0], rec[1], rec[2], rec[3]]);
        let shift = c.peek_at(&[delta.0], |c| delta.read_vec4(c));
        let sum = add(c.vu0(), old, shift);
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
            let sum = add(c.vu0(), old, shift);
            m[12..].copy_from_slice(&[sum.x.0, sum.y.0, sum.z.0, sum.w.0]);
            if !set_skel_matrix(c, model.0, field, mindex, m) {
                (c.hooks.fatal)(c, TRANSLATE, MSG);
            }
            last = Some(sum);
        }
    });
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
const FREE_TRIGGERS: u32 = 0x0031_3c08;
const DELETE: u32 = 0x0031_7e50;

/// Both non-leaf entries expose a 0x30-byte save area to the callees.
/// The caller's values live in Rust. On unwind keep the callee's SP and PC.
fn with_stack(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> Result<u32, Unwound>) {
    let ra = abi::reg(c, RA);
    let sp = abi::r32(c, SP);
    abi::set_word(c, SP, sp.wrapping_sub(0x30));
    if let Ok(result) = body(c) {
        abi::set_ret(c, result);
        abi::set_word(c, SP, sp);
        abi::set_reg(c, RA, ra);
        abi::ret(c);
    }
}

/// Build the local and skin matrices in bone order. The callee can replace the array.
fn build_matrices(c: &mut Cpu, model: Addr) -> Result<u32, Unwound> {
    let count = model.off(BONE_COUNT).read_u32(c);
    if count as i32 <= 0 {
        return Ok(count);
    }
    let mut index = 0u32;
    loop {
        let bones = base(c, model, BONES);
        let transform = bones.off(index << 5);
        // A callee that unwinds before writing its result still sees the array.
        abi::set_ret(c, bones.0);
        gcall(c, BUILD_MATRIX, [model.0, index, transform.0])?;
        index += 1;
        if index as i32 >= model.off(BONE_COUNT).read_u32(c) as i32 {
            return Ok(0);
        }
    }
}

fn a_build_matrices(c: &mut Cpu) {
    let model = Addr(abi::arg(c, 0));
    with_stack(c, |c| build_matrices(c, model));
}

const LIST_COUNT: u32 = 0;
const LIST_HEAD: u32 = 4;
const NEXT: u32 = 0xc8;

/// Unlink a sequence before freeing its triggers and releasing it, then update the list count.
fn remove(c: &mut Cpu, list: Addr, target: u64) -> Result<u32, Unwound> {
    let mut link = list.off(LIST_HEAD);
    let mut successor = link.lw(c);
    while successor != 0 {
        let node = link.lw(c);
        let next = Addr(node as u32).off(NEXT);
        successor = next.lw(c);
        if node == target {
            link.sw(c, successor);
            // Preserve both results across calls that can leave either untouched.
            abi::set_reg(c, V0, successor);
            abi::set_word(c, V1, link.0);
            if node != 0 {
                gcall(c, FREE_TRIGGERS, [node as u32])?;
                gcall(c, DELETE, [node as u32])?;
            }
            let count = list.off(LIST_COUNT);
            let remaining = count.read_u32(c).wrapping_sub(1);
            count.write_u32(c, remaining);
            return Ok(remaining);
        }
        link = next;
    }
    abi::set_word(c, V1, link.0);
    Ok(0)
}

fn a_remove(c: &mut Cpu) {
    let list = Addr(abi::arg(c, 0));
    let target = abi::arg64(c, 1);
    with_stack(c, |c| remove(c, list, target));
}

/// Start with the list head link, or a sequence's next link after a resume.
/// Only the first test sees the full index. Each non-null node consumes one
/// signed word decrement when following its link.
fn get_at(c: &mut Cpu, mut link: Addr, mut index: i64) -> u64 {
    loop {
        let node = link.lw(c);
        if node == 0 || index <= 0 {
            return node;
        }
        index = (index as i32).wrapping_sub(1) as i64;
        link = Addr(node as u32).off(NEXT);
    }
}

fn a_get_at(c: &mut Cpu) {
    let link = match c.pc {
        0x0031_4760 => Addr(abi::arg(c, 0)).off(LIST_HEAD),
        0x0031_4768 => Addr(abi::r32(c, V1)).off(NEXT),
        pc => return c.jump_out(pc, 0x0031_4760, 0x0031_4784),
    };
    let index = abi::arg64(c, 1) as i64;
    let node = get_at(c, link, index);
    abi::set_reg(c, V0, node);
    abi::set_reg(c, V1, node);
    abi::ret(c);
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{DATA, Rng, SP as STACK, fakes, put_vec};
    use ssx3_ee::s10;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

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

    fn journal(c: &mut Cpu) {
        for (i, reg) in [V0, V1, SP].into_iter().enumerate() {
            c.bus.write128(OUT + 16 * i as u32, abi::gpr128(c, reg));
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
                assert_eq!(abi::reg(c, SP), (STACK - 0x30) as u64);
            }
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

    // Nonpositive segment/bone counts, multiple roots, parent zero, trailing
    // empty segments and stores over the next bone's input or segment fields.
    #[test]
    fn apply_pose_boundary() {
        fn old(c: &mut Cpu) {
            s10::f_00310200__generated(c);
            journal(c);
        }
        fn typed(c: &mut Cpu) {
            a_apply_pose(c);
            journal(c);
        }
        fakes::boundary_mapped(
            old,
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
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Delta in guest memory of its own, the matrix pointers distinct or one block; zero and
    // negative counts.
    #[test]
    fn translate_boundary() {
        fn old(c: &mut Cpu) {
            s10::f_00310530__generated(c);
            journal(c);
        }
        fn typed(c: &mut Cpu) {
            a_translate(c);
            journal(c);
        }
        fakes::boundary_mapped(
            old,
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
        c.bus.write64(at + 8, abi::reg(c, SP));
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

    static PREV_BUILD: AtomicUsize = AtomicUsize::new(0);
    fn fake_build(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_BUILD, s10::f_00310120__generated);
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
        fn old(c: &mut Cpu) {
            s10::f_003103f0__generated(c);
            journal(c);
        }
        fn typed(c: &mut Cpu) {
            a_build_matrices(c);
            journal(c);
        }
        fakes::hook(
            addr_of_mut!(s10::OVERRIDE_00310120),
            fake_build,
            &PREV_BUILD,
        );
        fakes::boundary(old, typed, 64, &|c, seed| {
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

    static PREV_FREE: AtomicUsize = AtomicUsize::new(0);
    static PREV_DELETE: AtomicUsize = AtomicUsize::new(0);

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_FREE, s10::f_00313c08__generated);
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
            return fakes::fall_back(c, &PREV_DELETE, s10::f_00317e50__generated);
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
        fn old(c: &mut Cpu) {
            s10::f_003145f8__generated(c);
            journal(c);
        }
        fn typed(c: &mut Cpu) {
            a_remove(c);
            journal(c);
        }
        fakes::hook(addr_of_mut!(s10::OVERRIDE_00313C08), fake_free, &PREV_FREE);
        fakes::hook(
            addr_of_mut!(s10::OVERRIDE_00317E50),
            fake_delete,
            &PREV_DELETE,
        );
        fakes::boundary(old, typed, 64, &|c, seed| {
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
        fn old(c: &mut Cpu) {
            s10::f_00314760__generated(c);
            journal(c);
        }
        fn typed(c: &mut Cpu) {
            a_get_at(c);
            journal(c);
        }
        fakes::boundary_mapped(
            old,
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
