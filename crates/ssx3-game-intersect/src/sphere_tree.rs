//! Rider collision spheres follow bone translations. World-object sphere trees
//! instead combine a definition's offset and radius with a position and scale.

use crate::abi;
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, add4, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::record;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{read_sphere_tree, with_sphere_tree};

// RiderSphereTree (typed: `ssx3_game_base::race::RiderSphereTree`). A bone transform consists
// of a position and a quaternion. Spheres past the declared 20 (a count over 20 reaches words
// the struct does not name) stay raw.
const SPHERES: u32 = 0x30;
const SPHERE_COUNT: usize = 20;
const SPHERE_STRIDE: u32 = 0x20;
const SPHERE_BONE: u32 = 0x14;
const BONE_STRIDE: u32 = 0x20;

const UPDATE_FROM_BONES_ENTRY: u32 = 0x0032_9ae0;

/// Bone `index`'s position (four raw words) of the skeleton at `bones`; a pointer in no live
/// block or a bone past the block halts.
fn bone_position(c: &mut Cpu, bones: u32, index: u32) -> Vec4 {
    match record::<8>(c, bones, index) {
        Some(p) => Vec4::from_bits(
            u128::from(p[0])
                | u128::from(p[1]) << 32
                | u128::from(p[2]) << 64
                | u128::from(p[3]) << 96,
        ),
        _ => {
            (c.hooks.fatal)(
                c,
                UPDATE_FROM_BONES_ENTRY,
                "RiderSphereTree_UpdateFromBones: skeleton array missing or bone past its block",
            );
            Vec4::from_bits(0)
        }
    }
}

fn rider_sphere_tree_ctor(c: &mut Cpu, tree: Addr) {
    with_sphere_tree(c, tree.0, |t| {
        t.bound_bone = -1;
        t.sph_mask = u32::MAX;
    });
}

fn a_rider_sphere_tree_ctor(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    rider_sphere_tree_ctor(c, Addr(this as u32));
    abi::set_reg(c, V0, this);
    abi::set_reg(c, V1, u64::MAX);
    abi::ret(c);
}

struct BoneUpdate {
    root: Addr,
    position: Vec4,
    last: Option<Vec4>,
}

/// Read each bone after the preceding position store (the skeleton is a block of its own, never
/// the tree's words).
fn rider_sphere_tree_update_from_bones(c: &mut Cpu, tree: Addr) -> BoneUpdate {
    let mut copied = 0u32;
    let mut last = None;
    while (copied as i32) < read_sphere_tree(c, tree.0, |t| t.list_len) {
        let slot = copied as usize;
        let (index, bones) = read_sphere_tree(c, tree.0, |t| {
            (t.sph_list.get(slot).map(|s| s.bone as u32), t.bone_poses)
        });
        let sphere = tree.off(SPHERES).off(copied.wrapping_mul(SPHERE_STRIDE));
        let index = index.unwrap_or_else(|| sphere.off(SPHERE_BONE).read_u32(c));
        let position = bone_position(c, bones, index);
        if slot < SPHERE_COUNT {
            with_sphere_tree(c, tree.0, |t| t.sph_list[slot].cen = position.to_f32s());
        } else {
            sphere.write_vec4(c, position);
        }
        last = Some(position);
        copied += 1;
    }

    // The root is copied even for an empty tree and for index -1.
    let (index, bones) = read_sphere_tree(c, tree.0, |t| (t.bound_bone as u32, t.bone_poses));
    let root = Addr(bones).off(index.wrapping_mul(BONE_STRIDE));
    let position = bone_position(c, bones, index);
    with_sphere_tree(c, tree.0, |t| t.bound_cen = position.to_f32s());
    BoneUpdate {
        root,
        position,
        last,
    }
}

fn a_rider_sphere_tree_update_from_bones(c: &mut Cpu) {
    let tree = Addr(abi::arg(c, 0));
    let update = rider_sphere_tree_update_from_bones(c, tree);
    // The root address replaces only the low half of the last position copy.
    if let Some(last) = update.last {
        abi::set_gpr128(c, V0, last.to_bits());
    }
    abi::set_ret(c, update.root.0);
    abi::set_gpr128(c, V1, update.position.to_bits());
    abi::ret(c);
}

// SphereTree and its shared definition.
const POSITION: u32 = 0x80;
const SCALE: u32 = 0x90;
const DEFINITION: u32 = 0x98;
const OFFSET: u32 = 0x14;
const RADIUS_PTR: u32 = 0x20;

fn sphere_tree_get_radius(c: &mut Cpu, tree: Addr) -> (FpuF32, Addr, Addr) {
    let definition = Addr(tree.off(DEFINITION).read_u32(c));
    let scale = tree.off(SCALE).read_fpu(c);
    let radius = Addr(definition.off(RADIUS_PTR).read_u32(c));
    (radius.read_fpu(c) * scale, radius, definition)
}

fn a_sphere_tree_get_radius(c: &mut Cpu) {
    let tree = Addr(abi::arg(c, 0));
    let (scaled, radius, definition) = sphere_tree_get_radius(c, tree);
    abi::set_ret(c, radius.0);
    abi::set_word(c, V1, definition.0);
    abi::set_fret(c, scaled);
    abi::ret(c);
}

/// All four lanes added in VU float math (the old `vadd.xyzw vf5, vf3, vf4`).
fn add_position(base: Vec4, delta: Vec4) -> Vec4 {
    let [x, y, z, w] = add4(
        [base.x, base.y, base.z, base.w],
        [delta.x, delta.y, delta.z, delta.w],
    );
    Vec4 { x, y, z, w }
}

/// What the old addition left in VU0: the operands in VF3 and VF4, the sum in VF5. Context
/// saves see them. (The MAC and status flags it set are not kept.)
fn leave_add(c: &mut Cpu, base: Vec4, delta: Vec4, sum: Vec4) {
    vu0_scratch::set_vf(c, 3, 0b1111, base);
    vu0_scratch::set_vf(c, 4, 0b1111, delta);
    vu0_scratch::set_vf(c, 5, 0b1111, sum);
}

fn sphere_tree_set_position(c: &mut Cpu, tree: Addr, input: Addr) -> Vec4 {
    let definition = Addr(tree.off(DEFINITION).read_u32(c));
    let xyz = definition.off(OFFSET);
    let offset = Vec4 {
        x: xyz.read_f32(c),
        y: xyz.off(4).read_f32(c),
        z: xyz.off(8).read_f32(c),
        w: VuF32::ONE,
    };
    let position = input.read_vec4(c);
    let sum = add_position(offset, position);
    leave_add(c, offset, position, sum);
    tree.off(POSITION).write_vec4(c, sum);
    sum
}

fn a_sphere_tree_set_position(c: &mut Cpu) {
    adapt(c, e_sphere_tree_set_position)
}

fn e_sphere_tree_set_position(c: &mut Cpu, a: &Args) -> Done {
    let tree = Addr(a.w(0));
    let input = Addr(a.w(1));
    let sum = sphere_tree_set_position(c, tree, input);
    abi::set_gpr128(c, V0, sum.to_bits());
    Ok(Out::VOID)
}

fn sphere_tree_translate(c: &mut Cpu, tree: Addr, delta: Addr) {
    let position = tree.off(POSITION);
    let current = position.read_vec4(c);
    let movement = delta.read_vec4(c);
    let sum = add_position(current, movement);
    leave_add(c, current, movement, sum);
    position.write_vec4(c, sum);
}

fn a_sphere_tree_translate(c: &mut Cpu) {
    adapt(c, e_sphere_tree_translate)
}

fn e_sphere_tree_translate(c: &mut Cpu, a: &Args) -> Done {
    let tree = Addr(a.w(0));
    let delta = Addr(a.w(1));
    sphere_tree_translate(c, tree, delta);
    Ok(Out::VOID)
}

/// RiderSphereTree_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_sphere_tree_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00329910;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_sphere_tree_ctor)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        rider_sphere_tree_ctor(c, Addr(this as u32));
        abi::set_reg(c, V0, this);
        abi::set_reg(c, V1, u64::MAX);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderSphereTree_UpdateFromBones called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_sphere_tree_update_from_bones(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00329ae0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_sphere_tree_update_from_bones)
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
        let tree = Addr(x0);
        let update = rider_sphere_tree_update_from_bones(c, tree);
        // The root address replaces only the low half of the last position copy.
        if let Some(last) = update.last {
            abi::set_gpr128(c, V0, last.to_bits());
        }
        abi::set_ret(c, update.root.0);
        abi::set_gpr128(c, V1, update.position.to_bits());
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0032_9910,
        a_rider_sphere_tree_ctor,
        "RiderSphereTree_ctor",
    ),
    (
        0x0032_9ae0,
        a_rider_sphere_tree_update_from_bones,
        "RiderSphereTree_UpdateFromBones",
    ),
    (
        0x0032_c590,
        a_sphere_tree_get_radius,
        "SphereTree_GetRadius",
    ),
    (
        0x0032_c5e0,
        a_sphere_tree_set_position,
        "SphereTree_SetPosition",
    ),
    (0x0032_c630, a_sphere_tree_translate, "SphereTree_Translate"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, SP};
    use ssx3_ee_rt::vu0::Src;

    const TREE: u32 = DATA + 0x32_9940;
    const TRANSFORMS: u32 = TREE + 0x200;
    const DEF: u32 = TREE + 0x300;
    const INPUT: u32 = TREE + 0x400;
    const JOURNAL: u32 = TREE + 0x800;

    fn setup(c: &mut Cpu, seed: u32, entry: u32, tree: u32) -> Rng {
        let mut r = fakes::machine(c, seed, entry as u64, 0);
        c.pc = entry;
        c.g[A0][0] = 0xface_600d_0000_0000 | u64::from(tree);
        c.g[SP][1] = 0xfeed_8765_0123_4321;
        // Dirty the root, all child destinations and the surrounding words.
        difftest::fill(c, &mut r, TREE, 0x110);
        // machine scrambles both halves of the GPRs, FPRs, VF and ACC.
        // Seed MAC via arithmetic because VI17 ignores control writes.
        let saved = c.vu0().vf(31);
        c.vu0().sub(0b1111, 31, 31, Src::Vec(31));
        c.vu0().set_vf(31, saved);
        for reg in (1..=16).chain([18, 20, 21, 22, 27]) {
            c.vu0().write_ctrl(reg, r.next_u32());
        }
        r
    }

    fn run(c: &mut Cpu, f: GuestFn) {
        let entry = c.pc;
        f(c);
        assert_eq!(c.pc, difftest::RA);
        assert_eq!(c.g[SP][0], u64::from(difftest::SP));
        for (i, reg) in [V0, V1, SP, RA].into_iter().enumerate() {
            let addr = JOURNAL + 16 * i as u32;
            c.sd(addr, c.g[reg][0]);
            c.sd(addr + 8, c.g[reg][1]);
        }
        c.bus.write32(JOURNAL + 0x90, c.pc);
        if entry == 0x0032_c590 {
            c.bus.write32(JOURNAL + 0x94, c.f[0]);
        }
        for reg in 1..32 {
            let vf = c.vu0().vf(reg);
            difftest::put_words(c, JOURNAL + 0x100 + 16 * reg as u32, &vf);
        }
        let acc = c.vu0().acc();
        difftest::put_words(c, JOURNAL + 0x300, &acc);
        // The typed additions do not keep the MAC, status and clip flags (16..=18).
        let typed_vu = matches!(entry, 0x0032_c5e0 | 0x0032_c630);
        for reg in (1..=23).chain([27]) {
            if typed_vu && (16..=18).contains(&reg) {
                continue;
            }
            let bits = c.vu0().read_ctrl(reg);
            c.bus.write32(JOURNAL + 0x310 + 4 * reg, bits);
        }
    }

    // No branches. Both fields start dirty and the whole incoming pointer is returned.
    #[test]
    fn rider_sphere_tree_ctor_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_rider_sphere_tree_ctor),
            8,
            &|c, seed| {
                let alias = if seed & 1 == 0 { 0 } else { 0xa000_0000 };
                setup(c, seed, 0x0032_9910, TREE | alias);
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // Negative, zero, one and multiple spheres. Last-copy high bits survive
    // only when the loop runs. The skeleton is a block of its own (the typed array), so no
    // bone index leaves it and the position stores never reach it.
    #[test]
    fn rider_sphere_tree_update_from_bones_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_rider_sphere_tree_update_from_bones),
            32,
            &|c, seed| {
                // Start with a positive count so a reversed comparison exits immediately.
                let mode = (seed + 4) % 8;
                setup(c, seed, 0x0032_9ae0, TREE);
                c.note_block(TRANSFORMS, 0x100);
                let count = [u32::MAX, 0, 1, 3, 4, 3, 3, 1][mode as usize];
                // Bounded values on either side of count, including the dirty first position.
                c.bus.write32(TREE + 0x28, 2);
                c.bus.write32(TREE + 0x30, 3);
                let root = [0, 3, 2, 3, 1, 1, 1, 1][mode as usize];
                c.bus.write32(TREE, TRANSFORMS);
                c.bus.write32(TREE + 0x24, root);
                c.bus.write32(TREE + 0x2c, count);
                for (i, index) in [2, 0, 1, 3].into_iter().enumerate() {
                    c.bus.write32(TREE + 0x44 + 0x20 * i as u32, index);
                }
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // Straight-line COP1 multiply. Sign-extend each pointer independently.
    // The radius can share storage with the scale.
    #[test]
    fn sphere_tree_get_radius_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_sphere_tree_get_radius),
            32,
            &|c, seed| {
                let mut r = setup(c, seed, 0x0032_c590, TREE);
                let def = if seed & 1 == 0 {
                    DEF
                } else {
                    DEF | 0xa000_0000
                };
                let radius = if seed & 4 == 0 { INPUT } else { TREE + 0x90 };
                let alias = if seed & 2 == 0 { 0 } else { 0x8000_0000 };
                c.bus.write32(TREE + 0x98, def);
                c.bus.write32(DEF + 0x20, radius | alias);
                let (scale, value) = match seed / 8 {
                    0 => (0xbf40_0000, 0x4050_0000),
                    1 => (0x8000_0000, 0x0000_0001),
                    2 => (0x4000_0000, 0xffff_ffff),
                    _ => (r.edge_f32(), r.edge_f32()),
                };
                c.bus.write32(TREE + 0x90, scale);
                c.bus.write32(radius, value);
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    fn vectors(r: &mut Rng, mode: u32) -> ([u32; 4], [u32; 4]) {
        match mode % 4 {
            0 => (
                [0x3f80_0000, 0xc000_0000, 0x4060_0000, 0xbf00_0000],
                [0xbf80_0000, 0x3f00_0000, 0xc060_0000, 0x40a0_0000],
            ),
            1 => (
                [0x8000_0000, 1, 0x7fff_ffff, 0xffff_ffff],
                [0x8000_0000, 0x8000_0001, 0x7fff_ffff, 0xffff_ffff],
            ),
            2 => (
                std::array::from_fn(|_| r.edge_f32()),
                std::array::from_fn(|_| r.edge_f32()),
            ),
            _ => (
                std::array::from_fn(|_| r.f32(100.0)),
                std::array::from_fn(|_| r.f32(100.0)),
            ),
        }
    }

    // All four alias combinations of offset and input with the destination.
    // The fourth offset lane is a literal +1 even when adjacent RAM differs.
    #[test]
    fn sphere_tree_set_position_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_sphere_tree_set_position),
            32,
            &|c, seed| {
                let mut r = setup(c, seed, 0x0032_c5e0, TREE);
                let def = if seed & 1 == 0 { DEF } else { TREE + 0x6c };
                let input = if seed & 2 == 0 { INPUT } else { TREE + 0x80 };
                let (offset, position) = vectors(&mut r, seed / 4);
                c.bus.write32(TREE + 0x98, def);
                difftest::put_words(c, def + 0x14, &offset);
                difftest::put_words(c, input, &position);
                c.g[A1][0] = 0xabcd_9876_0000_0000 | u64::from(input);
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // No branches. Test a separate displacement and self-add, including
    // cancellation, negative zero, denormals and saturated lanes.
    #[test]
    fn sphere_tree_translate_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_sphere_tree_translate),
            24,
            &|c, seed| {
                let mut r = setup(c, seed, 0x0032_c630, TREE);
                let delta = if seed & 1 == 0 { INPUT } else { TREE + 0x80 };
                let (current, movement) = vectors(&mut r, seed / 2);
                difftest::put_words(c, delta, &movement);
                difftest::put_words(c, TREE + 0x80, &current);
                c.g[A1][0] = 0x8765_abcd_0000_0000 | u64::from(delta);
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }
}
