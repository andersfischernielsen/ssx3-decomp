//! `src/intersect/riderspheretree.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::guest;
use crate::call::Callee;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub(crate) use crate::game::fe::ovstateprofile::ov_screen_set_widget_visibility;

pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Sphere tree (`sSphereBox_9DC8`, 0x20-byte nodes).

pub(crate) mod sphere_tree {}

/// A cache cell (0x40 bytes): two triangle normals (`+0`, `+0x10`; x =
/// the "not computed" sentinel `gp-0x2d94`, or the "degenerate" value
/// `gp-0x2d90`) and the cell's box (`+0x20` min, `+0x30` max).
pub(crate) mod cell {}

/// The hint (`t3`): `{key, u16 row, u16 col, first_triangle, kind}`.
pub(crate) mod hint {}

/// The volume (`a0`): kind (`+0`), facing test (`+8`) with its direction
/// (`+0x10`), box (`+0x20` max, `+0x30` min... compared as the original),
/// vtable (`+0x50`: 0x20 triangle test, 0x40 UV refine).
pub(crate) mod volume {}

/// Direct-call targets (dossier callees, found by address in `generated/ee`).
pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    /// `Dma_FromScratchpad` (0x371dd8): programs a scratchpad → RAM transfer.
    pub const DMA_FROM_SCRATCHPAD: Callee = Callee {
        addr: 0x0037_1dd8,
        f: ee::s12::f_00371dd8,
    };
}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Sphere tree.

// ---------------------------------------------------------------------------
// Forward-difference cache.

// ---------------------------------------------------------------------------
// Segment against a triangle (inlined VU0 dot/add/scale sequences).

// ---------------------------------------------------------------------------
// CollSegment_ctor.

// ---------------------------------------------------------------------------
// CollHull_ctor.

// ---------------------------------------------------------------------------
// VU0_TriangleIntersect.

// ---------------------------------------------------------------------------
// RiderSphereTree_dtor / CollHull_dtor.

// ---------------------------------------------------------------------------
// Sphere tree helpers.

/// `base + off` (32-bit address arithmetic).
#[inline(always)]
pub(crate) fn p_2(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

// ---------------------------------------------------------------------------
// Collision.

// ---------------------------------------------------------------------------
// Collision.

// ---------------------------------------------------------------------------
// Sphere tree collision.

pub fn ov_screen_save_records_v39(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 40;
        ov_screen_set_widget_visibility(c, c.g[A2][0])
    })
}

// ---------------------------------------------------------------------------
// Collision queries (VU0: the original's COP2 ops are issued in order).

// ---------------------------------------------------------------------------
// Collision objects.

// ---------------------------------------------------------------------------
// Sphere tree.

// ---------------------------------------------------------------------------
// Collision.

pub(crate) mod stree {}

// ---------------------------------------------------------------------------
// RiderSphereTree_CollideTriangle

pub(crate) mod oc230_tree {}

pub(crate) mod vu {}

pub(crate) mod leaf {}

// ------------------------------------------------- RiderSphereTree_CollideBox

// ---------------------------------------------------------------------------
// RiderSphereTree_Scale (0x329b90)

/// `sw reg, addr`.
#[inline]
pub(crate) fn sw_reg(c: &mut Cpu, addr: u32, reg: usize) {
    let v = c.g[reg][0];
    Addr(addr).sw(c, v);
}

// ---------------------------------------------------------------------------
// CollHull_CollideTriangle (0x32f8f0)

// ---------------------------------------------------------------------------
// CollHull_Transform (0x32f840).

// ---------------------------------------------------------------------------
// RiderSphereTree_Assign (0x329a28, riderspheretree.cpp)

// ---------------------------------------------------------------------------
// CollHull_OverlapsAABB (0x32f760)

// ---------------------------------------------------------------------------
// CollHull_CollideAABB (0x32fac0)

pub(crate) mod sphere_tree_f {}

pub(crate) mod collide_plane_node {}

// Field offsets of the sphere tree node (`self`) and of its tree info.

// SphereTree (`self`): the sphere centres of the eight children at +0x00
// (t4Vector each), the scale at +0x90, the tree info pointer at +0x98.

// SphereTreeInfo: depth at +0x0c, level table at +0x20, bit tree at +0x28.

// Level entries are 12 bytes: radius (f32) at +0, cenOffset (f32) at +4,
// indexOffset (int) at +8. The loaded cenOffset is `levels[depth + 1]`.

// Stack slots of the frame (0x110 bytes).

// Calls and return addresses (from the generated body).

// ---------------------------------------------------------------------------
// Vector transform.

#[cfg(test)]
pub(crate) mod tests {

    use crate::difftest::events::driven;

    use ssx3_ee as ee;

    driven!(gen_sphere_tree, ee::s10::f_00329f98__generated);

    // -----------------------------------------------------------------
    // Forward-difference cache.

    // CollSegment_ctor -----------------------------------------------------

    // CollHull_ctor --------------------------------------------------------

    // -----------------------------------------------------------------------
    // Sphere tree helpers.

    // ---------------------------------------------------------- collision

    // ----------------------------------------------------------------- front end

    // ------------------------------------------------------------------
    // Collision.

    // ------------------------------------------------------------ Collision.

    // --------------------------------------------------- RiderSphereTree_Scale

    // (fakes imported above)

    // ------------------------------------------------------- CollHull_OverlapsAABB

    pub(crate) use crate::game::be::beintaggression::be_aggression_step;

    /// The aggression state machine against a plain restatement of the
    /// C++ switch (state / level / points transitions).
    #[test]
    fn be_aggression_step_matches_switch() {
        for st in -2..6i64 {
            for lvl in 0..8i64 {
                let (_, s, l, p) = be_aggression_step(st, lvl, 7);
                let (mut es, mut el, mut ep) = (st, lvl, 7u64);
                match st {
                    0 if lvl >= 3 => (el, ep) = (2, 10),
                    1 if lvl >= 4 => (el, ep, es) = (2, 10, 3),
                    2 if lvl <= 0 => el = 1,
                    2 if lvl >= 4 => (el, ep) = (3, 15),
                    3 if lvl == 0 => (es, el, ep) = (1, 3, 15),
                    3 if lvl >= 5 => (el, ep) = (4, 20),
                    _ => {}
                }
                assert_eq!((s, l, p), (es, el, ep), "st {st} lvl {lvl}");
            }
        }
    }

    // ShellSortDesc_KeyVal is bounded only by its input: the gated fake logs the
    // call and returns, the generated body runs otherwise.
}
