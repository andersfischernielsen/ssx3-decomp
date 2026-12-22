//! Links of a UI list node. A node linked to itself is at an end of its list,
//! or in none. Links are compared with the whole node register, so a pointer
//! that is not sign-extended never equals a link.

use crate::abi::{arg64, ret, set_ret};
use ssx3_ee_rt::{
    cpu::reg::{V0, V1},
    funcs::GuestFn,
    Cpu,
};

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_7718, a_is_sentinel, "UIListNode_IsSentinel"),
    (0x0039_7740, a_unlink, "UIListNode_Unlink"),
];

const PREV: u32 = 0;
const NEXT: u32 = 4;

/// Whether either link points back at the node.
fn is_sentinel(c: &mut Cpu, node: u64) -> bool {
    let at = node as u32;
    c.lw(at.wrapping_add(NEXT)) == node || c.lw(at.wrapping_add(PREV)) == node
}

/// Join the node's neighbours, leave the node linked to itself and return its
/// old `prev` and `next`. Where one link is the node itself, the neighbour on the other
/// side is linked to itself instead.
fn unlink(c: &mut Cpu, node: u64) -> (u64, u64) {
    let at = node as u32;
    let prev = c.lw(at.wrapping_add(PREV));
    let next = c.lw(at.wrapping_add(NEXT));
    if prev != 0 && prev != node {
        let link = if next != node { next } else { prev };
        c.sw((prev as u32).wrapping_add(NEXT), link);
    }
    if next != 0 && next != node {
        let link = if prev != node { prev } else { next };
        c.sw((next as u32).wrapping_add(PREV), link);
    }
    c.sw(at.wrapping_add(PREV), node);
    c.sw(at.wrapping_add(NEXT), node);
    (prev, next)
}

fn a_is_sentinel(c: &mut Cpu) {
    let sentinel = is_sentinel(c, arg64(c, 0));
    set_ret(c, sentinel as u32);
    ret(c);
}

/// The old links stay in `v0` and `v1`.
fn a_unlink(c: &mut Cpu) {
    (c.g[V0][0], c.g[V1][0]) = unlink(c, arg64(c, 0));
    ret(c);
}

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::{fakes, fill, require_paths, DATA, RA};
    use ssx3_ee_rt::cpu::reg::{A0, SP};
    use ssx3_ee_rt::cpu::sx;

    const NODE: u32 = DATA + 0x100;
    /// The same node through its cached address, whose top bit is set.
    const HIGH_NODE: u32 = 0x8000_0000 | NODE;
    const OTHER: u32 = DATA + 0x200;
    const RESULT: u32 = DATA + 0x30000;
    const SEEDS: u32 = 100;

    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
    }

    /// Every pair of links for a node register that is sign-extended, has a
    /// noisy upper half, or is a high address extended either way. `OTHER + 4`
    /// makes the two neighbours share a word, so the store order shows.
    fn links(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x397718, 0);
        fill(c, &mut r, DATA, 0x400 / 4);
        let node = [
            sx(NODE),
            (r.next_u32() as u64) << 32 | NODE as u64,
            sx(HIGH_NODE),
            HIGH_NODE as u64,
        ][seed as usize / 25];
        let of = [0, node as u32, OTHER, OTHER + 4, DATA + 0x300];
        c.g[A0][0] = node;
        c.bus.write32(NODE, of[seed as usize % 5]);
        c.bus.write32(NODE + 4, of[seed as usize / 5 % 5]);
    }

    /// Compare both bodies on [`links`]. The old one must take every path in
    /// `paths`, named by its cycle cost.
    fn compare(entry: u32, old: fn(&mut Cpu), typed: fn(&mut Cpu), paths: &[u64]) {
        let setup = |c: &mut Cpu, seed: u32| {
            links(c, seed);
            c.pc = entry;
        };
        fakes::boundary_mapped(old, typed, SEEDS, &setup, fakes::kernel_map, &[]);
        require_paths(old, SEEDS, paths, &setup);
    }

    #[test]
    fn is_sentinel_boundary() {
        compare(
            0x0039_7718,
            |c| {
                ssx3_ee::s13::f_00397718__generated(c);
                journal(c)
            },
            |c| {
                a_is_sentinel(c);
                journal(c)
            },
            &[6, 8, 9],
        );
    }

    #[test]
    fn unlink_boundary() {
        compare(
            0x0039_7740,
            |c| {
                ssx3_ee::s13::f_00397740__generated(c);
                c.bus.write64(RESULT + 16, c.g[V1][0]);
                journal(c)
            },
            |c| {
                a_unlink(c);
                c.bus.write64(RESULT + 16, c.g[V1][0]);
                journal(c)
            },
            &[7, 9, 11, 12, 14, 15, 16],
        );
    }
}
