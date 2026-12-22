//! Walking the section manager's queue of sections to load.

use crate::abi::{arg, arg64, ret, set_ret};
use ssx3_ee_rt::{funcs::GuestFn, Cpu};

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0022_e348, a_next_queued, "SectionMan_NextQueued")];

const QUEUE_HEAD: u32 = 0x19c;
const NODE_NEXT: u32 = 4;

/// The node after `current`, or the first one when `current` is null. The
/// null test covers the whole register.
fn next_queued(c: &mut Cpu, manager: u32, current: u64) -> u32 {
    let link = if current != 0 {
        (current as u32).wrapping_add(NODE_NEXT)
    } else {
        manager.wrapping_add(QUEUE_HEAD)
    };
    c.lw(link) as u32
}

fn a_next_queued(c: &mut Cpu) {
    let node = next_queued(c, arg(c, 0), arg64(c, 1));
    set_ret(c, node);
    ret(c);
}

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::{fakes, fill, DATA, RA};
    use ssx3_ee_rt::cpu::reg::{A0, A1, SP, V0};
    use ssx3_ee_rt::cpu::sx;

    const MANAGER: u32 = DATA;
    const NODE: u32 = DATA + 0x800;
    const RESULT: u32 = DATA + 0x30000;
    const EXPECTED: u32 = RESULT + 0x10;

    /// Both arms cost the same cycles, so the fixture's answer tells which
    /// link was followed.
    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        assert_eq!(c.g[V0][0], c.bus.read64(EXPECTED));
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
    }

    #[test]
    fn next_queued_boundary() {
        // The current node and the link it leads to. The last two are null
        // in the low word only, so the old body reads through address 4.
        const CASES: [(u64, u32); 5] = [
            (0, MANAGER + 0x19c),
            (NODE as u64, NODE + 4),
            (0x1234_5678_0000_0000 | NODE as u64, NODE + 4),
            (1 << 40, 4),
            (0xffff_ffff_0000_0000, 4),
        ];
        const LINKS: [u32; 4] = [0, NODE + 0x40, 0x8000_0000, u32::MAX];
        fakes::boundary_mapped(
            |c| {
                ssx3_ee::s05::f_0022e348__generated(c);
                journal(c)
            },
            |c| {
                a_next_queued(c);
                journal(c)
            },
            (CASES.len() * LINKS.len()) as u32,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x22e348, 0);
                c.pc = 0x0022_e348;
                fill(c, &mut r, 0, 4);
                fill(c, &mut r, MANAGER, 0x1000 / 4);
                let (current, link) = CASES[seed as usize % CASES.len()];
                let next = LINKS[seed as usize % LINKS.len()];
                c.g[A0][0] = (r.next_u32() as u64) << 32 | MANAGER as u64;
                c.g[A1][0] = current;
                c.bus.write32(link, next);
                c.bus.write64(EXPECTED, sx(next));
            },
            fakes::kernel_map,
            &[],
        );
    }
}
