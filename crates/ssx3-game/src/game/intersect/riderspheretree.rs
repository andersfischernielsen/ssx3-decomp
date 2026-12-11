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

    /// `ModObj_Update` (0x356198): the base object update.
    pub const MOD_OBJ_UPDATE: Callee = Callee {
        addr: 0x0035_6198,
        f: ee::s11::f_00356198,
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
    use super::*;

    use crate::difftest::events::driven;

    use crate::difftest::DATA;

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

    use crate::difftest::fakes;

    pub(crate) use crate::game::be::beintaggression::be_aggression_step;
    use std::ptr::addr_of_mut;

    /// Fakes are live only in machines that hold `OC430_MAGIC` at `OC430_CTRL`.
    pub(crate) const OC430_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC430_MAGIC: u32 = 0x4f43_4330;

    /// Result a fake callee returns instead of the hashed pointer, where the
    /// function under test needs a usable value (call index `n`, `a0` as set by
    /// the caller).
    pub(crate) fn oc430_result(addr: u32, a0: u64, n: u32) -> Option<u64> {
        match addr {
            0x0031_7d70 => Some((DATA + 0x1_0000 + 0x1000 * (n & 15)) as u64),
            0x0031_7e30 => Some((DATA + 0x6000 + 0x800 * (n & 7)) as u64),
            0x0039_7b08 => Some(a0),
            0x0014_a0e0 => Some(a0 % 3),
            0x0014_a080 => Some((a0 * 3 + 1) % 10),
            _ => None,
        }
    }

    /// One logged fake call (`fakes::fake`), with `oc430_result` applied.
    pub(crate) fn oc430_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let a0 = c.g[A0][0];
        let n = c.bus.read32(fakes::LOG_COUNT);
        fakes::fake(c, addr, ra);
        if c.pc == ra {
            if let Some(v) = oc430_result(addr, a0, n) {
                c.g[V0][0] = v;
            }
        }
    }

    macro_rules! oc430_fakes {
        ($(($name:ident, $addr:expr, $shard:ident, $slot:ident, $gen:ident)),* $(,)?) => {
            $(
                pub(crate) fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC430_CTRL) != OC430_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$shard::$gen);
                    }
                    oc430_fake_call(c, $addr);
                }
            )*

            /// Hooks the gated fakes into the callees' override slots (once per
            /// process; with the gate off they run what the slots held).
            pub(crate) fn oc430_install_fakes() {
                $( fakes::hook(addr_of_mut!(ee::$shard::$slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    oc430_fakes! {
        (oc430_fake_317d70, 0x0031_7d70, s10, OVERRIDE_00317D70, f_00317d70__generated),
        (oc430_fake_3554b0, 0x0035_54b0, s11, OVERRIDE_003554B0, f_003554b0__generated),
        (oc430_fake_359f88, 0x0035_9f88, s11, OVERRIDE_00359F88, f_00359f88__generated),
        (oc430_fake_31d790, 0x0031_d790, s10, OVERRIDE_0031D790, f_0031d790__generated),
        (oc430_fake_317e50, 0x0031_7e50, s10, OVERRIDE_00317E50, f_00317e50__generated),
        (oc430_fake_317e98, 0x0031_7e98, s10, OVERRIDE_00317E98, f_00317e98__generated),
        (oc430_fake_274918, 0x0027_4918, s07, OVERRIDE_00274918, f_00274918__generated),
        (oc430_fake_273a00, 0x0027_3a00, s07, OVERRIDE_00273A00, f_00273a00__generated),
        (oc430_fake_273970, 0x0027_3970, s07, OVERRIDE_00273970, f_00273970__generated),
        (oc430_fake_2724e8, 0x0027_24e8, s07, OVERRIDE_002724E8, f_002724e8__generated),
        (oc430_fake_152ba8, 0x0015_2ba8, s01, OVERRIDE_00152BA8, f_00152ba8__generated),
        (oc430_fake_416ce0, 0x0041_6ce0, s15, OVERRIDE_00416CE0, f_00416ce0__generated),
        (oc430_fake_145970, 0x0014_5970, s01, OVERRIDE_00145970, f_00145970__generated),
        (oc430_fake_147f78, 0x0014_7f78, s01, OVERRIDE_00147F78, f_00147f78__generated),
        (oc430_fake_14f900, 0x0014_f900, s01, OVERRIDE_0014F900, f_0014f900__generated),
        (oc430_fake_1515b8, 0x0015_15b8, s01, OVERRIDE_001515B8, f_001515b8__generated),
        (oc430_fake_14a0e0, 0x0014_a0e0, s01, OVERRIDE_0014A0E0, f_0014a0e0__generated),
        (oc430_fake_14a080, 0x0014_a080, s01, OVERRIDE_0014A080, f_0014a080__generated),
        (oc430_fake_317e30, 0x0031_7e30, s10, OVERRIDE_00317E30, f_00317e30__generated),
        (oc430_fake_283298, 0x0028_3298, s07, OVERRIDE_00283298, f_00283298__generated),
        (oc430_fake_275d10, 0x0027_5d10, s07, OVERRIDE_00275D10, f_00275d10__generated),
        (oc430_fake_120d58, 0x0012_0d58, s00, OVERRIDE_00120D58, f_00120d58__generated),
        (oc430_fake_125958, 0x0012_5958, s00, OVERRIDE_00125958, f_00125958__generated),
        (oc430_fake_14f7a8, 0x0014_f7a8, s01, OVERRIDE_0014F7A8, f_0014f7a8__generated),
        (oc430_fake_14dd58, 0x0014_dd58, s01, OVERRIDE_0014DD58, f_0014dd58__generated),
        (oc430_fake_117520, 0x0011_7520, s00, OVERRIDE_00117520, f_00117520__generated),
        (oc430_fake_397b08, 0x0039_7b08, s13, OVERRIDE_00397B08, f_00397b08__generated),
        (oc430_fake_397c40, 0x0039_7c40, s13, OVERRIDE_00397C40, f_00397c40__generated),
        (oc430_fake_39e2a0, 0x0039_e2a0, s13, OVERRIDE_0039E2A0, f_0039e2a0__generated),
        (oc430_fake_39f400, 0x0039_f400, s13, OVERRIDE_0039F400, f_0039f400__generated),
        (oc430_fake_14dc80, 0x0014_dc80, s01, OVERRIDE_0014DC80, f_0014dc80__generated),
        (oc430_fake_231cd0, 0x0023_1cd0, s06, OVERRIDE_00231CD0, f_00231cd0__generated),
        (oc430_fake_233c10, 0x0023_3c10, s06, OVERRIDE_00233C10, f_00233c10__generated),
        (oc430_fake_234188, 0x0023_4188, s06, OVERRIDE_00234188, f_00234188__generated),
        (oc430_fake_234ef8, 0x0023_4ef8, s06, OVERRIDE_00234EF8, f_00234ef8__generated),
        (oc430_fake_236208, 0x0023_6208, s06, OVERRIDE_00236208, f_00236208__generated),
        (oc430_fake_236868, 0x0023_6868, s06, OVERRIDE_00236868, f_00236868__generated),
        (oc430_fake_244240, 0x0024_4240, s06, OVERRIDE_00244240, f_00244240__generated),
        (oc430_fake_10fcd8, 0x0010_fcd8, s00, OVERRIDE_0010FCD8, f_0010fcd8__generated),
        (oc430_fake_11b698, 0x0011_b698, s00, OVERRIDE_0011B698, f_0011b698__generated),
        (oc430_fake_270070, 0x0027_0070, s07, OVERRIDE_00270070, f_00270070__generated),
        (oc430_fake_26afb8, 0x0026_afb8, s07, OVERRIDE_0026AFB8, f_0026afb8__generated),
        (oc430_fake_26a428, 0x0026_a428, s07, OVERRIDE_0026A428, f_0026a428__generated),
        (oc430_fake_26ac48, 0x0026_ac48, s07, OVERRIDE_0026AC48, f_0026ac48__generated),
        (oc430_fake_269f18, 0x0026_9f18, s07, OVERRIDE_00269F18, f_00269f18__generated),
        (oc430_fake_26a638, 0x0026_a638, s07, OVERRIDE_0026A638, f_0026a638__generated),
    }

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
