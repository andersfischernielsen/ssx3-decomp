//! `RiderModel_BuildBoneMatrix(model, bone, xform)` (0x310120, `cAnimModel::setSkelMatrix`),
//! native (`docs/plans/single-loop.md`, cluster n10, list `list-n10-animation-bone-matrix`).
//!
//! The old body is VU0 macro code: it turns a bone's transform (`{pos, quat}`) into the bone's
//! local 4x4 matrix and the scaled skinning matrix next to it,
//!
//! ```text
//! L[bone] = | R(xform.rot) |      S[bone] = | L.row0 * scale.x |
//!           | xform.pos    |                | L.row1 * scale.y |
//!                                           | L.row2 * scale.z |
//!                                           | L.row3 * scale.w |
//! ```
//!
//! [`set_skel_matrix`] is the typed core: model, bone index and transform in, the two matrices
//! stored in the model's arrays (their guest layouts are unchanged: register-level skeleton
//! code still reads them), and the typed [`Leftovers`] out. The arithmetic goes through
//! [`VuF32`] in the old operation order (every MADD/MSUB rounds once, results truncate, no
//! infinities or NaNs), and the loads and stores keep the old order and pointer reloads: the
//! translation row and the rotation rows are stored before the model's matrix pointers and the
//! scale are read again, so a matrix that overlaps the model (or its own skinning matrix)
//! behaves as before.
//!
//! [`build_bone_matrix`] is the thin register adapter (the override table, and the old skeleton
//! module's direct Rust callers). It keeps, until the register-level callers are converted, the
//! registers and VU0 state the old body left behind ([`Leftovers::write_compat`]): `v0`, `v1`,
//! `a1`, `vf1`, `vf3..vf12` and the `ACC` lanes it wrote.
//!
//! Not reproduced on purpose: the 55-cycle charge, and the VU0 MAC/status/clip flags (the
//! register-level body that this replaces did not leave them either).

use crate::abi::{arg, ret, set_word};
use crate::guest::Addr;
use crate::ps2f::{vu0_scratch, Vec4, VuF32};
use ssx3_ee_rt::cpu::reg::{A1, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// `cAnimModel::unk_030`: the local bone matrices, 0x40 bytes per bone.
const LOCAL_MATRICES: u32 = 0x30;
/// `cAnimModel::unk_034`: the scaled (skinning) bone matrices, 0x40 bytes per bone.
const SKIN_MATRICES: u32 = 0x34;
/// The scale vector: one lane per matrix row.
const SCALE: u32 = 0x140;
/// `sAnimModelBone`: the translation (a vec4, `w` is kept) and the rotation quaternion.
const BONE_POS: u32 = 0x00;
const BONE_ROT: u32 = 0x10;

/// A 4x4 matrix as four quadword rows, as it lies in guest memory.
pub type Matrix = [Vec4; 4];

/// A bone's transform: translation and rotation quaternion (not renormalised).
#[derive(Clone, Copy, Debug)]
pub struct BoneTransform {
    pub pos: Vec4,
    pub rot: Vec4,
}

/// A bone's local matrix and the accumulator lanes the code that built it leaves behind.
#[derive(Clone, Copy, Debug)]
pub struct LocalMatrix {
    /// Rows 0..2: the rotation (`w` = 0); row 3: the translation as given (`w` kept).
    pub rows: Matrix,
    /// `ACC.xyz` after the last ADDAs of the row code: `(0 + zx, 0 + yz, 0 + zx)` of the doubled
    /// cross terms `(2yz, 2zx, 2xy)`.
    pub acc: [VuF32; 3],
}

/// What the old body left in registers and VU0 (the compatibility bridge for register-level
/// callers; see [`Leftovers::write_compat`]).
#[derive(Clone, Copy, Debug)]
pub struct Leftovers {
    /// `v0`: the skinning matrix array (`unk_034`, read again after the first stores).
    pub skin_base: u32,
    /// `v1`: this bone's local matrix.
    pub local_ptr: u32,
    /// `a1`: this bone's skinning matrix.
    pub skin_ptr: u32,
    /// `vf1`: the scale.
    pub scale: Vec4,
    /// `vf3`: the transform's translation.
    pub pos: Vec4,
    /// `vf4..vf7`: the local matrix as read back from memory.
    pub local_rows: Matrix,
    /// `vf8..vf11`: the skinning matrix.
    pub skin_rows: Matrix,
    /// `vf12`: the third rotation row (`w` = 0).
    pub rotation_row2: Vec4,
    /// `ACC.xyz` (`ACC.w` is not written).
    pub acc: [VuF32; 3],
}

impl Leftovers {
    /// Leave the registers and VU0 lanes the old body wrote as register-level callers might
    /// still read them (only the lanes it wrote; nothing else is touched).
    pub fn write_compat(&self, c: &mut Cpu) {
        set_word(c, V0, self.skin_base);
        set_word(c, V1, self.local_ptr);
        set_word(c, A1, self.skin_ptr);
        vu0_scratch::set_vf(c, 1, 0b1111, self.scale);
        vu0_scratch::set_vf(c, 3, 0b1111, self.pos);
        for (i, row) in self.local_rows.iter().enumerate() {
            vu0_scratch::set_vf(c, 4 + i, 0b1111, *row);
        }
        for (i, row) in self.skin_rows.iter().enumerate() {
            vu0_scratch::set_vf(c, 8 + i, 0b1111, *row);
        }
        vu0_scratch::set_vf(c, 12, 0b1111, self.rotation_row2);
        let [x, y, z] = self.acc;
        let acc = Vec4 {
            x,
            y,
            z,
            w: VuF32::ZERO,
        };
        vu0_scratch::set_acc(c, 0b1110, acc);
    }
}

/// The game's quaternion-to-rotation sequence (row-vector convention) and the bone's
/// translation as row 3:
///
/// ```text
/// row0 = (1 - 2y² - 2z²,  2xy + 2zw,      2zx - 2yw,     0)
/// row1 = (2xy - 2zw,      1 - 2z² - 2x²,  2yz + 2xw,     0)
/// row2 = (2zx + 2yw,      2yz - 2xw,      1 - 2x² - 2y², 0)
/// row3 = pos
/// ```
///
/// Operation order: `d = q + q`, squares `d*q`, w products `d*q.w`, the cross products by OPMULA
/// then `MADD + 0*0`; diagonals `(1 - a) - 1*b` (SUBA, MSUB), off-diagonals `(0 + c) ± 1*e`
/// (ADDA, MADD/MSUB).
pub fn local_matrix(t: BoneTransform) -> LocalMatrix {
    let (zero, one) = (VuF32::ZERO, VuF32::ONE);
    let q = t.rot;
    let (x2, y2, z2) = (q.x + q.x, q.y + q.y, q.z + q.z);
    let (sx, sy, sz) = (x2 * q.x, y2 * q.y, z2 * q.z);
    let (xw, yw, zw) = (x2 * q.w, y2 * q.w, z2 * q.w);
    let yz = VuF32::madd(y2 * q.z, zero, zero);
    let zx = VuF32::madd(z2 * q.x, zero, zero);
    let xy = VuF32::madd(x2 * q.y, zero, zero);
    let row = |x, y, z| Vec4 { x, y, z, w: zero };
    LocalMatrix {
        rows: [
            row(
                VuF32::msub(one - sy, one, sz),
                VuF32::madd(zero + xy, one, zw),
                VuF32::msub(zero + zx, one, yw),
            ),
            row(
                VuF32::msub(zero + xy, one, zw),
                VuF32::msub(one - sz, one, sx),
                VuF32::madd(zero + yz, one, xw),
            ),
            row(
                VuF32::madd(zero + zx, one, yw),
                VuF32::msub(zero + yz, one, xw),
                VuF32::msub(one - sx, one, sy),
            ),
            t.pos,
        ],
        acc: [zero + zx, zero + yz, zero + zx],
    }
}

/// Each row of `local` times one lane of `scale` (`vmulx/y/z/w.xyzw`).
pub fn skin_matrix(local: &Matrix, scale: Vec4) -> Matrix {
    let by = |v: Vec4, s: VuF32| Vec4 {
        x: v.x * s,
        y: v.y * s,
        z: v.z * s,
        w: v.w * s,
    };
    [
        by(local[0], scale.x),
        by(local[1], scale.y),
        by(local[2], scale.z),
        by(local[3], scale.w),
    ]
}

fn read_matrix(c: &mut Cpu, at: Addr) -> Matrix {
    std::array::from_fn(|i| at.off(0x10 * i as u32).read_vec4(c))
}

/// The typed core: build `bone`'s local and skinning matrices of `model` from the transform at
/// `xform`. `bone` is the low word of the index register: only `bone << 6` (32 bits) matters.
pub fn set_skel_matrix(c: &mut Cpu, model: Addr, bone: u32, xform: Addr) -> Leftovers {
    let offset = bone << 6;

    let local = Addr((model.off(LOCAL_MATRICES).lw(c) as u32).wrapping_add(offset));
    let rot = xform.off(BONE_ROT).read_vec4(c);
    let pos = xform.off(BONE_POS).read_vec4(c);
    let built = local_matrix(BoneTransform { pos, rot });
    // The translation row goes first, then the rotation rows.
    local.off(0x30).write_vec4(c, built.rows[3]);
    for (i, row) in built.rows[..3].iter().enumerate() {
        local.off(0x10 * i as u32).write_vec4(c, *row);
    }

    // The stores can land on the model (the matrix pointers, the scale): reload everything.
    let local_ptr = (model.off(LOCAL_MATRICES).lw(c) as u32).wrapping_add(offset);
    let skin_base = model.off(SKIN_MATRICES).lw(c) as u32;
    let skin_ptr = skin_base.wrapping_add(offset);
    let scale = model.off(SCALE).read_vec4(c);
    let local_rows = read_matrix(c, Addr(local_ptr));
    let skin_rows = skin_matrix(&local_rows, scale);
    for (i, row) in skin_rows.iter().enumerate() {
        Addr(skin_ptr).off(0x10 * i as u32).write_vec4(c, *row);
    }

    Leftovers {
        skin_base,
        local_ptr,
        skin_ptr,
        scale,
        pos,
        local_rows,
        skin_rows,
        rotation_row2: built.rows[2],
        acc: built.acc,
    }
}

/// The register adapter: `RiderModel_BuildBoneMatrix(model = a0, bone = a1, xform = a2)`. Also
/// the entry the old skeleton module re-exports for its direct Rust callers.
pub fn build_bone_matrix(c: &mut Cpu) {
    let (model, bone, xform) = (Addr(arg(c, 0)), arg(c, 1), Addr(arg(c, 2)));
    let left = set_skel_matrix(c, model, bone, xform);
    left.write_compat(c);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0031_0120, build_bone_matrix, "RiderModel_BuildBoneMatrix")];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, fresh, put_vec, scramble, Rng, DATA};
    use ssx3_ee_rt::cpu::reg::{A0, A2};

    // Fixture memory, all inside DATA+0x10000..0x40000.
    const MODEL: u32 = DATA + 0x1_0000;
    const XFORMS: u32 = DATA + 0x1_1000;
    const LOCAL: u32 = DATA + 0x1_2000;
    const SKIN: u32 = DATA + 0x1_3000;
    // Where the pointer-clobbering shape sends the second pass.
    const ALT_LOCAL: u32 = DATA + 0x1_4000;
    const ALT_SKIN: u32 = DATA + 0x1_5000;
    // The capture of the compatibility outputs: 32 GPRs (both halves), VF0..31, ACC, pc.
    const OUT: u32 = DATA + 0x3_0000;
    const OUT_VF: u32 = OUT + 0x200;

    const SEEDS: u32 = 400;
    const SHAPES: u32 = 10;

    /// Where one seed puts its bone's matrices and transform (`seed % SHAPES` is the shape,
    /// `seed / SHAPES % 4` the float flavour).
    #[derive(Clone, Copy)]
    struct Plan {
        shape: u32,
        flavour: u32,
        bone: u32,
        local: u32,
        skin: u32,
        xform: u32,
    }

    /// Shapes: 0 separate arrays; 1 skinning matrix is the local one; 2 skinning matrix shifted
    /// by 1..3 rows; 3 transform is the local matrix's rows 0/1; 4 the rotation lies where the
    /// translation row is stored; 5 the rotation lies where row 0 is stored; 6 the local matrix
    /// is the model itself, so the translation row overwrites the matrix pointers (the second
    /// pass must use them); 7 and 8 the local matrix ends on the scale (it becomes the
    /// translation, resp. the third rotation row); 9 word-aligned but not quad-aligned pointers.
    fn plan(seed: u32) -> Plan {
        let mut r = Rng(0x5e0a_002b_9e37_79b9 ^ (seed as u64) << 8);
        let (shape, flavour) = (seed % SHAPES, seed / SHAPES % 4);
        let bone = r.next_u32() % 16;
        let off = bone << 6;
        let (mut local, mut skin, mut xform) = (LOCAL + off, SKIN + off, XFORMS + 0x20 * bone);
        match shape {
            1 => skin = local,
            2 => {
                let d = 0x10 * (1 + r.next_u32() % 3);
                skin = if r.next_u32() & 1 == 0 {
                    local + d
                } else {
                    local - d
                };
            }
            3 => xform = local,
            4 => xform = local + 0x20,
            5 => xform = local - 0x10,
            6 => local = MODEL,
            7 => local = MODEL + 0x110,
            8 => local = MODEL + 0x120,
            9 => {
                local += 4 * (1 + r.next_u32() % 3);
                skin += 4 * (1 + r.next_u32() % 3);
                xform += 4 * (1 + r.next_u32() % 3);
            }
            _ => {}
        }
        Plan {
            shape,
            flavour,
            bone,
            local,
            skin,
            xform,
        }
    }

    /// A float lane: normal values, edge cases (zeros, denormals, exponent 255, small integers),
    /// raw bits, or large magnitudes (squares overflow).
    fn lane(r: &mut Rng, flavour: u32, range: f32) -> u32 {
        match flavour {
            0 => r.f32(range),
            1 => r.edge_f32(),
            2 => r.next_u32(),
            _ => {
                ((r.next_u32() & 1) << 31)
                    | ((0x60 + r.next_u32() % 0xa0) << 23)
                    | (r.next_u32() & 0x007f_ffff)
            }
        }
    }

    /// A scrambled machine (random GPRs, VF1..31 and ACC: nonzero initial VU state), random
    /// memory around the model, and the plan's layout.
    fn fixture(c: &mut Cpu, seed: u32) {
        let p = plan(seed);
        let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed as u64) << 8 ^ 0x5e0a_002b);
        scramble(c, &mut r);
        fill(c, &mut r, MODEL, 0x6000 / 4);
        let off = p.bone << 6;
        let mut vec = |range| {
            [
                lane(&mut r, p.flavour, range),
                lane(&mut r, p.flavour, range),
                lane(&mut r, p.flavour, range),
                lane(&mut r, p.flavour, range),
            ]
        };
        let (mut pos, rot, scale) = (vec(1e4), vec(1.0), vec(2.0));
        if p.shape == 6 {
            // The stored translation row becomes the model's two matrix pointers.
            pos[0] = ALT_LOCAL;
            pos[1] = ALT_SKIN;
        }
        c.bus.write32(MODEL + 0x30, p.local.wrapping_sub(off));
        c.bus.write32(MODEL + 0x34, p.skin.wrapping_sub(off));
        put_vec(c, MODEL + 0x140, scale);
        put_vec(c, p.xform & !0xf, pos);
        put_vec(c, (p.xform & !0xf) + 0x10, rot);
        // Upper words of the argument registers are garbage; bits 26..31 of the index vanish
        // in `<< 6`.
        c.g[A0][0] = (r.next_u32() as u64) << 32 | MODEL as u64;
        c.g[A1][0] = (r.next_u32() as u64) << 32 | (p.bone | r.next_u32() & 0xfc00_0000) as u64;
        c.g[A2][0] = (r.next_u32() as u64) << 32 | p.xform as u64;
    }

    /// Everything the old body leaves that a register-level caller could read, into RAM: all GPRs
    /// (both halves), VF0..31, ACC and the return pc.
    fn capture(c: &mut Cpu) {
        let mut at = OUT;
        for r in 0..32 {
            c.bus.write64(at, c.g[r][0]);
            c.bus.write64(at + 8, c.g[r][1]);
            at += 16;
        }
        for r in 0..32 {
            let v = c.bus.plat.vf(r);
            put_vec(c, at, v);
            at += 16;
        }
        let acc = c.bus.plat.acc();
        put_vec(c, at, acc);
        c.bus.write32(at + 16, c.pc);
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s10::f_00310120__generated(c);
        capture(c);
    }

    fn typed(c: &mut Cpu) {
        build_bone_matrix(c);
        capture(c);
    }

    fn word(c: &mut Cpu, reg: usize) -> u32 {
        c.bus.read32(OUT + 16 * reg as u32)
    }

    fn vf(c: &mut Cpu, reg: u32) -> u128 {
        c.bus.read128(OUT_VF + 16 * reg)
    }

    /// Same RAM (matrices, model, and the captured registers/VF/ACC/pc) as the generated body for
    /// every shape and float flavour above.
    #[test]
    fn build_bone_matrix_boundary() {
        fakes::boundary_mapped(old, typed, SEEDS, &fixture, fakes::kernel_map, &[]);

        // The alias shapes reach what they are for (checked on the old body).
        let run = |seed: u32| {
            let mut c = fresh();
            fixture(&mut c, seed);
            old(&mut c);
            (plan(seed), c)
        };
        let (p, mut c) = run(6);
        assert_eq!(p.shape, 6);
        assert_eq!(word(&mut c, V1), ALT_LOCAL + (p.bone << 6));
        assert_eq!(word(&mut c, A1), ALT_SKIN + (p.bone << 6));
        let (p, mut c) = run(7);
        assert_eq!(p.shape, 7);
        let pos = c.bus.read128(p.xform);
        assert_eq!(vf(&mut c, 1), pos);
        let (p, mut c) = run(8);
        assert_eq!(p.shape, 8);
        let (scale, row2) = (vf(&mut c, 1), vf(&mut c, 12));
        assert_eq!(scale, row2);
    }
}
