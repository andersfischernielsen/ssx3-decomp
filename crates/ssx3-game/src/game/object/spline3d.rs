//! `src/object/spline3d.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::addu;
use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Frame;
use crate::call::VSlot;

pub(crate) use crate::game::object::movenode::GFX_MAN;
pub(crate) use crate::game::object::movenode::ONE;

use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x0034_5638,
    spline_modifier_is_node_visible,
    "SplineModifier_IsNodeVisible",
)];

/// Same-shard direct callees used above.
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Spline modifier.

/// `bool SplineModifier_IsNodeVisible(SplineNode *node)` (0x345638): build
/// the node's box `{min (+0x6c), 1; max (+0x78), 1}` on the stack, ask the
/// camera (graphics manager method 0x158) for its view data, then run the
/// visibility test (method 0x2e8 on the box and the view data); true unless
/// the test answered exactly 1.
pub fn spline_modifier_is_node_visible(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 50;
        let frame = Frame::open(c, 0xb0);
        let gfx = Addr(r32(c, GP).wrapping_add(GFX_MAN)).lw(c);
        c.g[A2][0] = gfx;
        frame.save(c, S2, 0x80);
        let node = c.g[A0][0];
        c.g[V0][0] = node;
        frame.save(c, S3, 0x70);
        let (min, max, view) = (frame.at(c, 0), frame.at(c, 0x10), frame.at(c, 0x20));
        c.g[S2][0] = sx(view);
        frame.save_ra(c, 0x60);
        c.g[S3][0] = sx(max);
        frame.save(c, S0, 0xa0);
        c.g[A0][0] = sx(view);
        frame.save(c, S1, 0x90);
        let cam_vt = Addr((gfx as u32).wrapping_add(0x10d8)).lw(c);
        c.g[S1][0] = cam_vt;
        let n = Addr(node as u32);
        let corner = [
            n.off(0x6c).read_u32(c),
            n.off(0x70).read_u32(c),
            n.off(0x74).read_u32(c),
            n.off(0x78).read_u32(c),
            n.off(0x7c).read_u32(c),
            n.off(0x80).read_u32(c),
        ];
        c.f[..5].copy_from_slice(&corner[..5]);
        c.f[6] = corner[5];
        c.g[AT][0] = ONE as u64;
        c.f[5] = ONE;
        let test_delta = Addr((cam_vt as u32).wrapping_add(0x2e8)).lh(c);
        c.g[S0][0] = addu(gfx, test_delta);
        for (i, &w) in corner[..3].iter().enumerate() {
            Addr(min).off(4 * i as u32).write_u32(c, w);
            Addr(max).off(4 * i as u32).write_u32(c, corner[3 + i]);
        }
        Addr(min).off(0xc).write_u32(c, ONE);
        Addr(max).off(0xc).write_u32(c, ONE);
        // The camera's view data, into the buffer at sp+0x20.
        let vt = Addr((gfx as u32).wrapping_add(0x10d8)).lw(c);
        c.g[V0][0] = vt;
        let query = VSlot::read(c, vt, 0x158);
        c.g[A1][0] = query.this(gfx);
        c.g[V1][0] = query.func;
        call_ptr(c, query.func as u32, 0x0034_56c4)?;
        // test(this, box, max, view).
        let test = Addr((cam_vt as u32).wrapping_add(0x2ec)).lw(c);
        c.g[V0][0] = test;
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S3][0];
        c.g[A3][0] = c.g[S2][0];
        c.g[A1][0] = c.g[SP][0];
        call_ptr(c, test as u32, 0x0034_56dc)?;
        let answer = c.g[V0][0] ^ 1;
        frame.restore(c, S0, 0xa0);
        frame.restore(c, S1, 0x90);
        c.g[V0][0] = (answer != 0) as u64;
        frame.restore(c, S2, 0x80);
        frame.restore(c, S3, 0x70);
        frame.restore_ra(c, 0x60);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Spline paths.

// ---------------------------------------------------------------------------
// SplineModifier_GetPathLength (0x3454e8).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::LOG_RESULTS;
    use crate::difftest::fill;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::object::movenode::tests::delta;
    pub(crate) use crate::game::object::movenode::tests::slot;
    use ssx3_ee as ee;

    // ------------------------------------------------------ spline modifier

    #[test]
    fn spline_modifier_is_node_visible_matches() {
        covered(
            ssx3_ee::s11::f_00345638__generated,
            spline_modifier_is_node_visible,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3456_3800, 2);
                let (gfx, cam_vt, node) = (DATA + 0x2000, DATA + 0x3000, DATA + 0x100);
                c.bus.write32(GAME_GP + GFX_MAN, gfx);
                c.bus.write32(gfx + 0x10d8, cam_vt);
                slot(c, cam_vt, 0x158, delta(&mut r), FAKE);
                slot(c, cam_vt, 0x2e8, delta(&mut r), FAKE + 0x10);
                fill(c, &mut r, node, 0x30);
                c.g[A0][0] = sx(node);
                // The test answers 1 (hidden) or a pointer.
                c.bus
                    .write32(LOG_RESULTS + 4, if seed % 2 == 0 { 1 } else { 0 });
            },
        );
    }

    use crate::difftest::events::driven;

    // -- SplineModifier_GetPathLength ---------------------------------------

    driven!(oc337_gen_path_length, ee::s11::f_003454e8__generated);
}
