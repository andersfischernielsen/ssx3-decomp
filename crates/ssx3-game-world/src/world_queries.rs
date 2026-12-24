//! The world's Nash index and quadtree lookup.
//!
//! The native queries omit cycle charges and caller-saved scratch, including
//! GetNash's intermediate module pointer in v1. Without cycle charges no event
//! becomes due during descent. FindLeaf drops the loop event check and the
//! null fallback that requires the leaf flag to change between adjacent reads.

use crate::abi::{arg, farg, ret, set_ret};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::{Cpu, cpu::reg::GP, funcs::GuestFn};
use ssx3_game_base::race::GameModule;

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002d_1be0, get_nash, "World_GetNash"),
    (0x002c_1cd8, find_leaf, "QuadTree_FindLeaf"),
];

const APP_GP: u32 = 0x848;
const APP_GAME_MODULE: u32 = 0x84;

/// Return the current game module's Nash spatial index.
fn world_get_nash(c: &mut Cpu, gp: u32) -> u32 {
    let app = c.bus.read32(gp.wrapping_sub(APP_GP));
    let module = c.bus.read32(app.wrapping_add(APP_GAME_MODULE));
    c.read_object::<GameModule, _>(module, |g| g.nash)
}

fn get_nash(c: &mut Cpu) {
    let nash = world_get_nash(c, c.g[GP][0] as u32);
    set_ret(c, nash);
    ret(c);
}

/// Find the leaf at (x,z) or the tree's outside cell. The quadrant
/// selects a halfword link, whose low bit belongs to the node flags.
fn quad_tree_find_leaf(c: &mut Cpu, tree: u32, x: FpuF32, z: FpuF32) -> u32 {
    const ROOT: u32 = 0x14;
    const OUTSIDE: u32 = 0x18;
    const NODES: u32 = 0x20;
    let x = x - FpuF32(c.bus.read32(tree.wrapping_add(4)));
    let z = z - FpuF32(c.bus.read32(tree.wrapping_add(8)));
    let inverse = FpuF32(c.bus.read32(tree));
    let mut x = (x * inverse).to_i32() as u32;
    let mut z = (z * inverse).to_i32() as u32;
    if x > 0x7fff || z > 0x7fff {
        return tree.wrapping_add(OUTSIDE);
    }
    let root = c.lhu(tree.wrapping_add(ROOT)) as u32;
    let nodes = c.bus.read32(tree.wrapping_add(NODES));
    let mut node = nodes.wrapping_add(8 * root);
    while c.lhu(node) & 1 != 0 {
        let quadrant = ((x >> 14) << 1) | (z >> 14);
        let child = c.lhu(node.wrapping_add(2 * quadrant)) as u32 >> 1;
        node = nodes.wrapping_add(8 * child);
        x = (x << 1) & 0x7fff;
        z = (z << 1) & 0x7fff;
    }
    node
}

fn find_leaf(c: &mut Cpu) {
    let leaf = quad_tree_find_leaf(c, arg(c, 0), farg(c, 0), farg(c, 1));
    set_ret(c, leaf);
    ret(c);
}

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::{DATA, GAME_GP, RA, Rng, fakes, put_words, scramble};
    use ssx3_ee_rt::cpu::reg::{A0, V0};

    const WORLD: u32 = DATA + 0x10000;
    const CTX: u32 = DATA + 0x200;
    const NODE: u32 = DATA + 0x4000;
    const RESULT: u32 = DATA + 0x30000;

    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn world_get_nash_boundary() {
        fakes::boundary_mapped(
            |c| {
                ssx3_ee::s09::f_002d1be0__generated(c);
                journal(c)
            },
            |c| {
                get_nash(c);
                journal(c)
            },
            8,
            &|c, seed| {
                fakes::machine(c, seed, 0xc011, 0);
                c.pc = 0x2d1be0;
                let gp = GAME_GP + seed * 4;
                c.g[GP][0] = gp as u64;
                c.bus.write32(gp - 0x848, CTX);
                c.bus.write32(
                    CTX + 0x84,
                    if seed & 1 == 0 {
                        WORLD
                    } else {
                        WORLD | 0x8000_0000
                    },
                );
                c.bus.write32(
                    WORLD + 0x20,
                    [0, 0xffff_ffff, 0x8000_0000, DATA][seed as usize / 2],
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Root leaf, all four quadrants twice, out-of-grid on each axis,
    // fractional negatives, exact endpoints and saturated conversions.
    #[test]
    fn quad_tree_find_leaf_boundary() {
        fakes::boundary_mapped(
            |c| {
                ssx3_ee::s08::f_002c1cd8__generated(c);
                journal(c)
            },
            |c| {
                find_leaf(c);
                journal(c)
            },
            100 + 600,
            &|c, seed| {
                c.pc = 0x2c1cd8;
                if seed >= 100 {
                    let mut r = Rng(0x7175_6164 ^ ((seed - 100) as u64) << 20);
                    scramble(c, &mut r);
                    quad_tree(c, &mut r);
                    return;
                }
                fakes::machine(c, seed, 0xc011, 0);
                c.g[A0][0] = CTX as u64;
                put_words(c, CTX, &[2f32.to_bits(), 3f32.to_bits(), (-7f32).to_bits()]);
                c.bus.write16(CTX + 0x14, 1);
                c.bus.write32(CTX + 0x20, NODE);
                for parent in 1..=5u32 {
                    for i in 0..4 {
                        let child = (parent - 1) * 4 + i + 2;
                        c.bus
                            .write16(NODE + 8 * parent + 2 * i, (2 * child + 1) as u16);
                    }
                }
                if seed == 0 {
                    c.bus.write16(NODE + 8, 0);
                }
                let cells = [
                    0., 8192., 16384., 24576., 32767., 32768., -1., -0.5, 1e30, -1e30,
                ];
                c.f[12] = (3f32 + cells[seed as usize % 10] * 0.5).to_bits();
                c.f[13] = (-7f32 + cells[seed as usize / 10] * 0.5).to_bits();
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn quad_tree(c: &mut Cpu, r: &mut Rng) {
        let tree = DATA;
        let nodes = DATA + 0x100;
        let inv_cell = [1.0f32, 0.25, 2.0, 1.0 / 64.0][(r.next_u32() % 4) as usize];
        let ox = (r.next_u32() % 2000) as f32 - 1000.0;
        let oz = (r.next_u32() % 2000) as f32 - 1000.0;
        c.bus.write32(tree, inv_cell.to_bits());
        c.bus.write32(tree + 4, ox.to_bits());
        c.bus.write32(tree + 8, oz.to_bits());
        let count = 64u32;
        c.bus.write16(tree + 0x14, (r.next_u32() % 4) as u16);
        c.bus.write32(tree + 0x20, nodes);
        for k in 0..count {
            for e in 0..4 {
                let child = if k + 1 < count {
                    k + 1 + r.next_u32() % (count - k - 1).min(3)
                } else {
                    k
                };
                let branch = k + 4 < count && r.next_u32() % 10 < 9;
                c.bus
                    .write16(nodes + 8 * k + 2 * e, (child << 1 | branch as u32) as u16);
            }
        }
        // Points: cells mostly in range, sometimes outside on either axis.
        let cell = |r: &mut Rng| -> f32 {
            match r.next_u32() % 8 {
                0 => -((r.next_u32() % 100) as f32) - 1.5,
                1 => 0x8000 as f32 + (r.next_u32() % 100) as f32,
                _ => (r.next_u32() % 0x8000) as f32 + 0.25,
            }
        };
        let (cx, cz) = (cell(r), cell(r));
        c.f[12] = (ox + cx / inv_cell).to_bits();
        c.f[13] = (oz + cz / inv_cell).to_bits();
        c.g[A0][0] = tree as u64;
    }
}
