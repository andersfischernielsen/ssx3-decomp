//! Nash octree visibility and instance collection. The node walk preserves
//! child order, inherited occlusion masks and the VU results seen by the next
//! collector. Instance clipping runs the same 0xef0 program as patches and effects.
//!
//! Native code omits guest stack frames, GPR/FPU scratch, HI/LO from the
//! logical-section multiply, cycle charges and the three loop event checks.
//! No event can become due during the walk. The value-based box and plane
//! tests omit VU0 MAC and status flags and the microprogram counter.

use crate::abi::{arg, arg64, ret};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::ssxapp_2::{
    NASH_SECTION_HOLDER, PAIR_CLIP, PAIR_NODE, PAIR_SIZE, SRC_INSTANCE_HEAD, read_vi,
    section_active, write_vi,
};
use ssx3_ee_rt::{Cpu, cpu::reg::GP, funcs::GuestFn};
use ssx3_vu::vu::{fast, vu0lib};

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0022_a830, cull_node, "Nash_CullNode"),
    (0x0022_a5a0, collect_instances, "Nash_CollectInstances"),
];

const CLIP: u32 = 18;
const CMSAR0: u32 = 27;
const XYZ: u8 = 0b1110;
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const PLANE_TEST: u32 = 0x948;
const VOLUME_INSIDE: u16 = 0;
const VOLUME_CROSSING: u16 = 2;

type Vector = [u32; 4];
const VIEW: u32 = 0x10;
const MARGIN_LO: u32 = 0x0044_2130;
const MARGIN_HI: u32 = 0x0044_2140;
const RADIUS_INSIDE_GP: u32 = 0x51ec;
const RADIUS_TESTED_GP: u32 = 0x51e8;
const OCCLUDER_COUNT: u32 = 0x10c;
const OCCLUDERS: u32 = 8;
const PLANES: u32 = 0x50;
const VISIBLE_COUNT: u32 = 0x94;
const PARTIAL_COUNT: u32 = 0x1098;
const LAST_LEVEL: u32 = 11;

fn vector(c: &mut Cpu, addr: u32) -> Vector {
    let v = Addr(addr).read_vec4(c);
    [v.x.0, v.y.0, v.z.0, v.w.0]
}

#[derive(Clone, Copy)]
struct Cell {
    level: u32,
    xyz: [u32; 3],
}

impl Cell {
    fn load(c: &mut Cpu, ptr: u32) -> Self {
        Self {
            level: c.bus.read32(ptr),
            xyz: std::array::from_fn(|i| c.bus.read32(ptr.wrapping_add(4 + 4 * i as u32))),
        }
    }

    fn size(self) -> u32 {
        self.level.wrapping_add(127) << 23
    }

    fn child(self, index: u32) -> Self {
        Self {
            level: self.level.wrapping_sub(1),
            xyz: std::array::from_fn(|i| (self.xyz[i] << 1) | ((index >> (2 - i)) & 1)),
        }
    }

    fn sphere(self, radius: FpuF32) -> Vector {
        let size = FpuF32(self.size());
        let [x, y, z] = self
            .xyz
            .map(|n| ((FpuF32::from_i32(n as i32) + HALF) * size).0);
        [x, y, z, (size * radius).0]
    }
}

#[derive(Clone, Copy)]
struct Context {
    world: u32,
    occlusion: u32,
    mask: u32,
    inside: bool,
}

/// Both tests write overlapping registers. No guest code runs between
/// nodes, so the last writer of each lane determines what the caller sees.
/// Index VF and VI by register number, including the read-only zero slot.
struct CullVu {
    vf: [Vector; 9],
    vi: [u16; 6],
    acc: Vector,
    clip: u32,
    lo: Vector,
    hi: Vector,
    matrix: [Vector; 4],
    tested_box: bool,
    tested_planes: bool,
}

impl CullVu {
    fn load(c: &mut Cpu) -> Self {
        let v = c.vu0();
        let mut vf = [[0; 4]; 9];
        vf[0] = v.vf(0);
        vf[7] = v.vf(7);
        Self {
            vf,
            vi: [0; 6],
            acc: v.acc(),
            clip: v.read_ctrl(CLIP),
            lo: v.vf(15),
            hi: v.vf(16),
            matrix: [[0; 4]; 4],
            tested_box: false,
            tested_planes: false,
        }
    }

    fn publish(self, c: &mut Cpu) {
        if !self.tested_box && !self.tested_planes {
            return;
        }
        let v = c.vu0();
        // A plane test leaves VF8, VI4 and VI5 from the last box intact.
        let (last_vf, last_vi) = if self.tested_box {
            for (i, row) in self.matrix.into_iter().enumerate() {
                v.set_vf(10 + i, row);
            }
            v.set_vf(15, self.lo);
            v.set_vf(16, self.hi);
            v.write_ctrl(CLIP, self.clip);
            (8, 5)
        } else {
            (7, 3)
        };
        if self.tested_planes {
            v.write_ctrl(CMSAR0, PLANE_TEST >> 3);
        }
        for i in 1..=last_vf {
            v.set_vf(i, self.vf[i]);
        }
        for i in 1..=last_vi {
            v.write_ctrl(i as u32, self.vi[i] as u32);
        }
        v.set_acc(self.acc);
    }

    /// Clip eight corners against the view. A common outside plane rejects
    /// the cell. Otherwise only an empty union lets children skip this test.
    fn in_view(&mut self, c: &mut Cpu, world: u32, cell: Cell) -> Option<bool> {
        let [x, y, z] = cell.xyz;
        let position = fast::itof4::<0>(&[x, y, z, 0]);
        let size = [cell.size(); 4];
        let origin = fast::mul4::<XYZ, true, true>(&position, &size).0;
        let mut bound =
            |addr| fast::madd4::<XYZ, true, true, true>(&origin, &vector(c, addr), &size).0;
        let mut lo = bound(MARGIN_LO);
        let mut hi = bound(MARGIN_HI);
        let matrix = std::array::from_fn(|i| vector(c, world.wrapping_add(VIEW + 16 * i as u32)));
        // The bounds are written with XYZ masks, so both W lanes survive.
        lo[3] = self.lo[3];
        hi[3] = self.hi[3];
        let result = vu0lib::box_clip_typed(lo, hi, matrix, self.vf[0], self.clip);
        self.tested_box = true;
        self.matrix = matrix;
        self.lo = lo;
        self.hi = hi;
        self.vf[1..=8].copy_from_slice(&result.corners);
        self.vi[1..=5].copy_from_slice(&result.vi);
        self.acc = result.acc;
        self.clip = result.clip;
        (result.vi[1] == 0).then_some(result.vi[0] == 0)
    }

    /// Reject a cell hidden by a volume. A volume clear of the sphere
    /// cannot hide a descendant, so remove its bit from the inherited mask.
    fn remaining_mask(&mut self, c: &mut Cpu, ctx: Context, sphere: Vector) -> Option<u32> {
        let mut mask = ctx.mask;
        let count = c.bus.read32(ctx.occlusion.wrapping_add(OCCLUDER_COUNT)) as i32;
        for i in 0..count {
            let bit = 1u32.wrapping_shl(i as u32);
            if mask & bit == 0 {
                continue;
            }
            let entry = ctx
                .occlusion
                .wrapping_add(OCCLUDERS)
                .wrapping_add((i as u32) << 3);
            let volume = c.bus.read32(entry);
            let planes =
                std::array::from_fn(|k| vector(c, volume.wrapping_add(PLANES + 16 * k as u32)));
            let r = vu0lib::sphere_against_planes_typed(
                planes, sphere, self.vf[7], self.acc, self.vf[0],
            );
            self.tested_planes = true;
            self.vf[1..=5].copy_from_slice(&r.planes);
            self.vf[6] = sphere;
            self.vf[7] = r.vf7;
            self.vi[1..=3].copy_from_slice(&r.vi);
            self.acc = r.acc;
            match r.vi[0] {
                VOLUME_INSIDE => return None,
                VOLUME_CROSSING => (),
                _ => mask &= !bit, // Clear of this volume, including all descendants.
            }
        }
        Some(mask)
    }
}

struct Children {
    node: u32,
    cell: Cell,
    context: Context,
    next: usize,
}

impl Children {
    fn next_child(&mut self, c: &mut Cpu) -> Option<(u32, Cell)> {
        const ORDER: [u32; 8] = [0, 4, 6, 2, 3, 7, 5, 1];
        while let Some(&index) = ORDER.get(self.next) {
            self.next += 1;
            let child = c.bus.read32(self.node.wrapping_add(4 * index));
            if child != 0 {
                return Some((child, self.cell.child(index)));
            }
        }
        None
    }
}

/// The root context and cell may alias a list. Descendants use owned
/// copies, just as each parent supplies a private context to its children.
fn visit(
    c: &mut Cpu,
    vu: &mut CullVu,
    mut ctx: Context,
    node: u32,
    mut cell: Cell,
    gp: u32,
    root: Option<(u32, u32)>,
) -> Option<Children> {
    let inside = ctx.inside || vu.in_view(c, ctx.world, cell)?;
    if ctx.mask != 0 {
        let scale = if ctx.inside {
            RADIUS_INSIDE_GP
        } else {
            RADIUS_TESTED_GP
        };
        let radius = FpuF32(c.bus.read32(gp.wrapping_sub(scale)));
        ctx.mask = vu.remaining_mask(c, ctx, cell.sphere(radius))?;
    }
    ctx.inside = inside;
    let count = if inside { VISIBLE_COUNT } else { PARTIAL_COUNT };
    for (offset, value) in [(4, node), (8, ctx.mask)] {
        let n = c.bus.read32(ctx.world.wrapping_add(count));
        let slot = ctx
            .world
            .wrapping_add(count + offset)
            .wrapping_add(n.wrapping_mul(PAIR_SIZE));
        c.bus.write32(slot, value);
        if let Some((ptr, _)) = root {
            ctx.world = c.bus.read32(ptr);
        }
    }
    let counter = ctx.world.wrapping_add(count);
    let n = c.bus.read32(counter);
    c.bus.write32(counter, n.wrapping_add(1));
    if let Some((ptr, coords)) = root {
        ctx.occlusion = c.bus.read32(ptr.wrapping_add(4));
        ctx.world = c.bus.read32(ptr);
        cell = Cell::load(c, coords);
    }
    (cell.level != LAST_LEVEL).then_some(Children {
        node,
        cell,
        context: ctx,
        next: 0,
    })
}

/// Depth-first traversal, reading each sibling only after the preceding
/// subtree has finished writing its lists.
fn nash_cull_node(c: &mut Cpu, context: u32, node: u32, coords: u32, gp: u32) {
    let ctx = Context {
        world: c.bus.read32(context),
        occlusion: c.bus.read32(context.wrapping_add(4)),
        mask: c.bus.read32(context.wrapping_add(8)),
        inside: c.bus.read32(context.wrapping_add(12)) != 0,
    };
    let cell = Cell::load(c, coords);
    let mut vu = CullVu::load(c);
    let root = visit(c, &mut vu, ctx, node, cell, gp, Some((context, coords)));
    let mut walk: Vec<_> = root.into_iter().collect();
    while let Some(parent) = walk.last_mut() {
        if let Some((child, cell)) = parent.next_child(c) {
            if let Some(children) = visit(c, &mut vu, parent.context, child, cell, gp, None) {
                walk.push(children);
            }
        } else {
            walk.pop();
        }
    }
    vu.publish(c);
}

fn cull_node(c: &mut Cpu) {
    nash_cull_node(c, arg(c, 0), arg(c, 1), arg(c, 2), c.g[GP][0] as u32);
    ret(c);
}

const INSTANCE_COUNT: u32 = 0x209c;
const INSTANCES: u32 = 0x20a0;
const KIND: u32 = 8;
const SECTION: u32 = 0x7d;
const LOGICAL: u32 = 0x7e;
const SPHERE: u32 = 0x50;
const ALWAYS_ACTIVE: u32 = 0xff;

fn active_instance(c: &mut Cpu, world: u32, instance: u32) -> bool {
    if c.bus.read32(instance.wrapping_add(KIND)) & 3 != 3 {
        return false;
    }
    let holder = c.bus.read32(world.wrapping_add(NASH_SECTION_HOLDER));
    let section = c.lbu(instance.wrapping_add(SECTION)) as u32;
    let tables = c.bus.read32(holder);
    section == ALWAYS_ACTIVE
        || section_active(c, tables, section, |c| {
            c.lh(instance.wrapping_add(LOGICAL)) as i32
        })
}

fn nash_collect_instances(c: &mut Cpu, world: u32, mut pair: u32, mut count: i64) {
    while count > 0 {
        let node = c.bus.read32(pair.wrapping_add(PAIR_NODE));
        count = (count as i32).wrapping_sub(1) as i64;
        let mut instance = c.bus.read32(node.wrapping_add(SRC_INSTANCE_HEAD));
        while instance != 0 {
            let mask = c.bus.read32(pair.wrapping_add(PAIR_CLIP));
            if active_instance(c, world, instance) {
                let culled = mask != 0 && {
                    c.lqc2(22, instance.wrapping_add(SPHERE));
                    write_vi(c, 14, mask);
                    c.vcallms(0x0ef0);
                    read_vi(c, 1) == 2
                };
                if !culled {
                    let counter = world.wrapping_add(INSTANCE_COUNT);
                    let n = c.bus.read32(counter);
                    c.bus
                        .write32(world.wrapping_add(INSTANCES).wrapping_add(n << 2), instance);
                    c.bus.write32(counter, n.wrapping_add(1));
                }
            }
            instance = c.bus.read32(instance);
        }
        pair = pair.wrapping_add(PAIR_SIZE);
    }
}

fn collect_instances(c: &mut Cpu) {
    nash_collect_instances(c, arg(c, 0), arg(c, 1), arg64(c, 2) as i64);
    ret(c);
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{DATA, GAME_GP, RA, Rng, fakes, fill, put_vec, put_words, scramble};
    use ssx3_ee_rt::cpu::{
        reg::{A0, A1, A2},
        sx,
    };

    const WORLD: u32 = DATA + 0x10000;
    const CTX: u32 = DATA + 0x200;
    const CELL: u32 = DATA + 0x300;
    const OCC: u32 = DATA + 0x400;
    const NODE: u32 = DATA + 0x4000;
    const RESULT: u32 = DATA + 0x30000;

    fn setup(c: &mut Cpu, seed: u32, pc: u32) {
        let mut r = fakes::machine(c, seed, 0xc011, 0);
        c.pc = pc;
        fill(c, &mut r, WORLD, 0x8200 / 4);
        ssx3_ps2::platform::machine_of(&mut c.bus.plat)
            .hw
            .vu0
            .fallback = Some(vu0lib::run);
        for i in 1..=15 {
            c.vu0().write_ctrl(i, r.next_u32());
        }
        c.vu0().write_ctrl(18, r.next_u32());
    }

    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        for i in 0..32 {
            let lanes = c.vu0().vf(i);
            put_vec(c, RESULT + 16 * i as u32, lanes);
        }
        let acc = c.vu0().acc();
        put_vec(c, RESULT + 512, acc);
        for i in (1..=15).chain([18, 27]) {
            let n = c.vu0().read_ctrl(i);
            c.bus.write32(RESULT + 528 + 4 * i, n);
        }
    }

    /// The VU0 microprogram at 0xef0 for the tests: `vi1 = vi14` (the
    /// node's clip word), so a clip word of 2 culls.
    fn put_cull_microprogram(c: &mut Cpu) {
        // Hand-written microcode has no translation: run it on the
        // reference interpreter.
        ssx3_ps2::platform::machine_of(&mut c.bus.plat)
            .hw
            .vu0
            .fallback = Some(ssx3_ps2::vu::reference::run_program);
        let at = 0x1100_0000 + 0xef0;
        c.bus.write32(at, 0x8000_7070); // IADD vi1, vi14, vi0
        c.bus.write32(at + 4, 0x4000_02ff); // NOP, E bit
        c.bus.write32(at + 8, 0x8000_033c); // NOP
        c.bus.write32(at + 12, 0x0000_02ff); // NOP
    }

    /// Nash collection input: `nodes` visited nodes with up to `per_node`
    /// instances each. Returns `this`.
    fn nash_setup(c: &mut Cpu, r: &mut Rng, nodes: u32, per_node: u32) -> u32 {
        put_cull_microprogram(c);
        let this = DATA + 0x400;
        let tables = DATA + 0x40000;
        c.bus.write32(this + 0x90, DATA + 0x100);
        c.bus.write32(DATA + 0x100, tables);
        for s in 0..16 {
            c.bus.write32(
                tables + 8 * s + 0x24,
                if r.next_u32() % 2 == 0 {
                    6
                } else {
                    r.next_u32() % 8
                },
            );
        }
        for l in 0..32u32 {
            let e = tables.wrapping_add(((l as i32 - 8) as u32).wrapping_mul(0x18));
            c.bus.write32(
                e + 0x3f0,
                if r.next_u32() % 2 == 0 {
                    3
                } else {
                    r.next_u32() % 8
                },
            );
        }
        c.bus.write32(this + 0x209c, r.next_u32() % 10);
        let pairs = DATA + 0x200;
        let mut inst = DATA + 0x10000;
        for i in 0..nodes {
            let node = DATA + 0x8000 + 0x40 * i;
            c.bus.write32(pairs + 8 * i, node);
            c.bus.write32(
                pairs + 8 * i + 4,
                [0, 1, 2, 2, r.next_u32()][(r.next_u32() % 5) as usize],
            );
            let n = r.next_u32() % (per_node + 1);
            let mut head = 0;
            for _ in 0..n {
                fill(c, r, inst, 0x40);
                c.bus.write32(inst, head);
                if r.next_u32() % 2 == 0 {
                    c.bus.write32(inst + 8, r.next_u32() | 3);
                }
                c.bus.write8(
                    inst + 0x7d,
                    if r.next_u32() % 3 == 0 {
                        0xff
                    } else {
                        (r.next_u32() % 16) as u8
                    },
                );
                c.bus
                    .write16(inst + 0x7e, ((r.next_u32() % 32) as i32 - 8) as u16);
                head = inst;
                inst += 0x100;
            }
            c.bus.write32(node + 0x20, head);
        }
        c.g[A0][0] = this as u64;
        c.g[A1][0] = pairs as u64;
        c.g[A2][0] = if nodes == 0 && r.next_u32() % 2 == 0 {
            sx(0xffff_fff0)
        } else {
            nodes as u64
        };
        this
    }

    /// A Nash octree for `Nash_CullNode`: a world (view matrix at +0x10,
    /// visible / partial lists), the box margins at 0x442130 / 0x442140,
    /// the sphere constants at gp-0x51ec / gp-0x51e8, 0..4 axis-aligned
    /// occluders of five planes, and a tree below a root cell of level
    /// 11..13 (each child present with probability 1/2). Generated code
    /// runs the hand-written VU0 routines (`vu0lib`).
    fn cull_setup(c: &mut Cpu, r: &mut Rng) -> u32 {
        ssx3_ps2::platform::machine_of(&mut c.bus.plat)
            .hw
            .vu0
            .fallback = Some(ssx3_vu::vu::vu0lib::run);
        c.g[GP][0] = GAME_GP as u64;
        let f = |x: f32| x.to_bits();
        let unit = |r: &mut Rng| (r.next_u32() % 2001) as f32 / 1000.0 - 1.0;
        let level = 11 + r.next_u32() % 3;
        let size = (1u32 << level) as f32;
        let world = DATA + 0x1000;
        c.bus.write32(world + 0x94, r.next_u32() % 4);
        c.bus.write32(world + 0x1098, r.next_u32() % 4);
        // View: x' = X / (size · k) + t, w = 1.
        for row in 0..3u32 {
            for lane in 0..4u32 {
                let v = if lane == row {
                    1.0 / (size * (1 + r.next_u32() % 4) as f32)
                } else {
                    0.0
                };
                c.bus.write32(world + 0x10 + 0x10 * row + 4 * lane, f(v));
            }
        }
        for lane in 0..3u32 {
            c.bus.write32(world + 0x40 + 4 * lane, f(2.0 * unit(r)));
        }
        c.bus.write32(world + 0x4c, f(1.0));
        for lane in 0..4u32 {
            c.bus
                .write32(0x0044_2130 + 4 * lane, f(-0.1 * (r.next_u32() % 3) as f32));
            c.bus.write32(
                0x0044_2140 + 4 * lane,
                f(1.0 + 0.1 * (r.next_u32() % 3) as f32),
            );
        }
        c.bus.write32(GAME_GP - 0x51ec, f(0.5 + unit(r).abs()));
        c.bus.write32(GAME_GP - 0x51e8, f(0.5 + unit(r).abs()));
        // Occluders: planes ±axis, offsets within a few cells.
        let occ = DATA + 0x200;
        let n = r.next_u32() % 5;
        c.bus.write32(occ + 0x10c, n);
        for i in 0..n {
            let o = DATA + 0x8000 + 0x100 * i;
            c.bus.write32(occ + 8 + 8 * i, o);
            for k in 0..5u32 {
                let axis = r.next_u32() % 3;
                let sign = if r.next_u32() % 2 == 0 { 1.0 } else { -1.0 };
                for lane in 0..3u32 {
                    c.bus.write32(
                        o + 0x50 + 0x10 * k + 4 * lane,
                        f(if lane == axis { sign } else { 0.0 }),
                    );
                }
                c.bus.write32(o + 0x5c + 0x10 * k, f(size * 6.0 * unit(r)));
            }
        }
        // The tree.
        let mut next = DATA + 0x10000;
        fn tree(c: &mut Cpu, r: &mut Rng, next: &mut u32, depth: u32) -> u32 {
            let node = *next;
            *next += 0x20;
            for k in 0..8 {
                let child = if depth > 0 && r.next_u32() % 2 == 0 {
                    tree(c, r, next, depth - 1)
                } else {
                    0
                };
                c.bus.write32(node + 4 * k, child);
            }
            node
        }
        let root = tree(c, r, &mut next, level - 11);
        let ctx = DATA + 0x100;
        c.bus.write32(ctx, world);
        c.bus.write32(ctx + 4, occ);
        c.bus.write32(ctx + 8, r.next_u32() % 16);
        c.bus.write32(ctx + 0xc, (r.next_u32() % 3 == 0) as u32);
        let cell = DATA + 0x180;
        c.bus.write32(cell, level);
        for k in 1..4u32 {
            c.bus
                .write32(cell + 4 * k, ((r.next_u32() % 9) as i32 - 4) as u32);
        }
        c.g[A0][0] = ctx as u64;
        c.g[A1][0] = root as u64;
        c.g[A2][0] = cell as u64;
        world
    }

    fn plane_set(c: &mut Cpu, ptr: u32, plane: u32, distance: f32) {
        for k in 0..5 {
            let d = if k == plane { distance } else { 32768. };
            put_vec(c, ptr + 16 * k, [0, 0, 0, d.to_bits()]);
        }
    }

    fn tree(c: &mut Cpu, seed: u32) {
        // Preserve both old random tree streams, including the 600 whole-tree cases.
        if seed >= 128 {
            let (salt, index) = if seed < 728 {
                (0x6331, seed - 128)
            } else {
                (0x6375_6c6c, seed - 728)
            };
            let mut r = Rng(salt ^ (index as u64) << 20);
            scramble(c, &mut r);
            cull_setup(c, &mut r);
            c.pc = 0x22a830;
            return;
        }
        setup(c, seed, 0x22a830);
        c.g[A0][0] = CTX as u64;
        c.g[A1][0] = NODE as u64;
        c.g[A2][0] = CELL as u64;
        put_words(c, CTX, &[WORLD, OCC, 0, 0]);
        put_words(c, CELL, &[11, 0, 0, 0]);
        c.bus.write32(WORLD + 0x94, 511);
        c.bus.write32(WORLD + 0x1098, 511);
        put_vec(c, 0x442130, [0; 4]);
        put_vec(c, 0x442140, [1f32.to_bits(); 4]);
        c.bus.write32(GAME_GP - 0x51ec, 0.5f32.to_bits());
        c.bus.write32(GAME_GP - 0x51e8, 0.25f32.to_bits());
        for i in 0..4 {
            let mut row = [0; 4];
            row[i] = if i == 3 {
                1f32.to_bits()
            } else {
                (1f32 / 2048.).to_bits()
            };
            put_vec(c, WORLD + 0x10 + 16 * i as u32, row);
        }
        for i in 0..8 {
            let child = NODE + 0x100 + i * 0x300;
            c.bus.write32(NODE + 4 * i, child);
            for j in 0..8 {
                c.bus.write32(child + 4 * j, child + 0x40 + j * 0x40);
            }
        }
        match seed {
            // +/-W equality on each axis, straddling and wholly outside.
            0..=17 => {
                let offset: [f32; 6] = [0., -1., 0.5, -1.5, 2., -3.];
                c.bus.write32(
                    WORLD + 0x40 + 4 * (seed / 6),
                    offset[seed as usize % 6].to_bits(),
                );
            }
            // Five planes, distances on and either side of both radii.
            18..=77 => {
                let n = seed - 18;
                let inside = n / 30;
                let r = if inside == 1 { 1024. } else { 512. };
                let distance = [-r - 1., -r, -r + 1., r - 1., r, r + 1.][n as usize % 6];
                put_words(c, CTX + 8, &[0x8000_0000, inside]);
                c.bus.write32(OCC + 0x10c, 32);
                c.bus.write32(OCC + 8 + 31 * 8, DATA + 0x800);
                plane_set(c, DATA + 0x850, n / 6 % 5, distance);
            }
            // Sparse (78–85), complete (86–89) and below level 11 (90).
            // 78–79 have no occluders. In 80–90 bit 0 clears and bit 2
            // crosses the root. In 89 the box test grants inside to all children.
            78..=90 => {
                c.bus.write32(WORLD + 0x94, 3);
                c.bus.write32(WORLD + 0x1098, 4);
                c.bus.write32(CELL, if seed == 90 { 10 } else { 13 });
                if seed % 2 == 0 {
                    c.bus.write32(CTX + 12, 1);
                }
                if seed == 89 {
                    for axis in 0..3 {
                        c.bus
                            .write32(WORLD + 0x10 + 20 * axis, (1f32 / 8192.).to_bits());
                    }
                }
                if seed < 86 {
                    c.bus.write32(NODE + 4 * (seed - 78), 0);
                }
                c.bus.write32(CTX + 8, 5);
                c.bus.write32(
                    OCC + 0x10c,
                    match seed {
                        78 => 0,
                        79 => u32::MAX,
                        _ => 3,
                    },
                );
                c.bus.write32(OCC + 8, DATA + 0x800);
                c.bus.write32(OCC + 24, DATA + 0x900);
                plane_set(c, DATA + 0x850, 0, -10000.);
                plane_set(c, DATA + 0x950, 4, 0.);
                put_vec(c, DATA + 0x950, [1f32.to_bits(), 0, 0, 0]);
                put_vec(c, DATA + 0x960, [0, 1f32.to_bits(), 0, 0]);
                put_vec(c, DATA + 0x970, [0, 0, 1f32.to_bits(), 0]);
            }
            91 => {
                // First node store replaces the context's world pointer.
                let ctx = WORLD + 0x98;
                put_words(c, ctx, &[WORLD, OCC, 9, 1]);
                c.bus.write32(WORLD + 0x94, 0);
                c.g[A0][0] = ctx as u64;
            }
            92 => {
                // The count becomes eleven before the depth check.
                c.bus.write32(WORLD + 0x94, 10);
                c.g[A2][0] = (WORLD + 0x94) as u64;
                c.bus.write32(CTX + 12, 1);
            }
            _ => {
                // Nonuniform margins, signed coordinates, signed zero,
                // denormals and exponent 255 in the transform.
                let mut r = crate::difftest::Rng(12345 + seed as u64);
                for i in 0..16 {
                    c.bus.write32(WORLD + 0x10 + 4 * i, r.edge_f32());
                }
                for i in 0..8 {
                    c.bus.write32(0x442130 + 4 * i, r.edge_f32());
                }
                put_words(c, CELL + 4, &[u32::MAX, 7, 0x8000_0001]);
                put_words(c, CTX + 8, &[0x8000_0000, seed & 1]);
                c.bus.write32(OCC + 0x10c, 32);
                c.bus.write32(OCC + 8 + 31 * 8, DATA + 0x800);
                for i in 0..5 {
                    put_vec(
                        c,
                        DATA + 0x850 + 16 * i,
                        std::array::from_fn(|_| r.edge_f32()),
                    );
                }
            }
        }
    }

    #[test]
    fn nash_cull_node_boundary() {
        // Run the real recursive twin. Only the calls internal to the
        // walk disappear. All pairs, masks, counters and VU writes remain.
        fakes::boundary_mapped(
            |c| {
                ssx3_ee::s05::f_0022a830__generated(c);
                journal(c)
            },
            |c| {
                cull_node(c);
                journal(c)
            },
            128 + 2 * 600,
            &tree,
            |_, row| {
                if row[0] == 0x22a830 {
                    fakes::Map::Drop(0)
                } else {
                    fakes::Map::Keep
                }
            },
            &[],
        );
    }

    // Empty and multi-node lists, every section filter, packed signed
    // logical id, mask truncation, early group exits and an aliased mask.
    #[test]
    fn nash_collect_instances_boundary() {
        fakes::boundary_mapped(
            |c| {
                ssx3_ee::s05::f_0022a5a0__generated(c);
                journal(c)
            },
            |c| {
                collect_instances(c);
                journal(c)
            },
            96 + 2 * 600,
            &|c, seed| {
                if seed >= 96 {
                    let (salt, index, nodes, per_node) = if seed < 696 {
                        let i = seed - 96;
                        (0x6e61_7368, i, [0, 1, 3, 6][(i / 3 % 4) as usize], 6)
                    } else {
                        (0x6e31, seed - 696, 1, 1)
                    };
                    let mut r = Rng(salt ^ (index as u64) << 20);
                    scramble(c, &mut r);
                    nash_setup(c, &mut r, nodes, per_node);
                    c.pc = 0x22a5a0;
                    return;
                }
                setup(c, seed, 0x22a5a0);
                c.g[A0][0] = WORLD as u64;
                c.g[A1][0] = CTX as u64;
                c.g[A2][0] = match seed {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 1 << 32,
                    3 => 0xffff_ffff_0000_0001,
                    _ => 2,
                };
                let instance = DATA + 0x7000;
                let tables = DATA + 0x8000;
                c.bus.write32(WORLD + 0x90, CELL);
                c.bus.write32(CELL, tables);
                c.bus.write32(WORLD + 0x209c, 2046);
                let mask = match seed {
                    0..=10 => 0,
                    11 => 1 << 16,
                    12 => 0x8000,
                    13 => 0x8005,
                    _ => 1,
                };
                put_words(c, CTX, &[NODE, mask, NODE + 0x40, 0]);
                if seed != 4 {
                    c.bus.write32(NODE + 0x20, instance);
                }
                c.bus.write32(instance + 8, if seed == 5 { 2 } else { 7 });
                c.bus
                    .write8(instance + 0x7d, if seed == 6 { 255 } else { 2 });
                c.bus.write16(instance + 0x7e, 0xffff);
                c.bus
                    .write32(tables + 0x24 + 16, if seed == 7 { 5 } else { 6 });
                c.bus
                    .write32(tables + 0x3f0 - 24, if seed == 8 { 4 } else { 3 });
                put_vec(c, instance + 0x50, [2., -3., 4., 1.].map(f32::to_bits));
                let d = [0.999f32, 1., 1.001][seed as usize % 3];
                plane_set(c, 0x1100_4500, seed / 3 % 5, d);
                plane_set(c, 0x1100_4500 + 2 * 80, 0, 2.);
                plane_set(c, 0x1100_4500 + 15 * 80, 4, -2.);
                if seed == 13 {
                    plane_set(c, 0x1100_4500, 3, -2.);
                }
                if seed >= 32 {
                    let mut r = crate::difftest::Rng(0xabcd + seed as u64);
                    for i in 0..5 {
                        let mut p = [0; 4];
                        for x in &mut p {
                            *x = r.edge_f32();
                        }
                        put_vec(c, 0x1100_4500 + 16 * i, p);
                    }
                }
                if seed == 9 || seed == 10 || seed >= 12 {
                    c.bus.write32(instance, instance + 0x100);
                    c.bus.write32(instance + 0x108, 3);
                    c.bus.write8(instance + 0x17d, 255);
                    // The second masked sphere still runs after a culled first instance.
                    put_vec(c, instance + 0x150, [-4., 5., 1., 2.].map(f32::to_bits));
                    if seed == 10 {
                        // The first appended address is the next clip mask.
                        let pair = WORLD + 0x20a0 + 4 * 2046 - 4;
                        c.g[A1][0] = pair as u64;
                        put_words(c, pair, &[NODE, 0, NODE + 0x40, 0]);
                    }
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}
