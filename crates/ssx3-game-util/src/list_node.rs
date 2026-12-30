//! Links of a UI list node. A node linked to itself is at an end of its list,
//! or in none. Links are compared with the whole node register, so a pointer
//! that is not sign-extended never equals a link.

use crate::abi::{arg64, ret, set_ret};
use ssx3_ee_rt::{
    Cpu,
    cpu::reg::{V0, V1},
    funcs::GuestFn,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// UIListNode_IsSentinel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_sentinel(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00397718;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_sentinel)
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
        let sentinel = is_sentinel(c, ssx3_ee_rt::cpu::sx(x0));
        set_ret(c, sentinel as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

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
    adapt(c, e_is_sentinel)
}

fn e_is_sentinel(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(is_sentinel(c, a.d(0)) as u32))
}

/// The old links stay in `v0` and `v1`.
fn a_unlink(c: &mut Cpu) {
    (c.g[V0][0], c.g[V1][0]) = unlink(c, arg64(c, 0));
    ret(c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, RA, fakes, fill, require_paths};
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
    fn compare(entry: u32, typed: fn(&mut Cpu)) {
        let setup = |c: &mut Cpu, seed: u32| {
            links(c, seed);
            c.pc = entry;
        };
        fakes::boundary_mapped(typed, SEEDS, &setup, fakes::kernel_map, &[]);
        require_paths(SEEDS, &setup);
    }

    #[test]
    fn is_sentinel_boundary() {
        compare(0x0039_7718, |c| {
            a_is_sentinel(c);
            journal(c)
        });
    }

    #[test]
    fn unlink_boundary() {
        compare(0x0039_7740, |c| {
            a_unlink(c);
            c.bus.write64(RESULT + 16, c.g[V1][0]);
            journal(c)
        });
    }
}
