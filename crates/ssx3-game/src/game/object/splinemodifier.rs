//! `src/object/splinemodifier.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Frame;
use crate::call::call_ptr;
use crate::call::guest;
use crate::events::deliver_event_here;
use crate::events::event_due;
use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;

use ssx3_ee_rt::Cpu;

/// Loads and stores as methods: a method's receiver borrow is two-phased, so
/// an argument may read `c.g` as the original's address arithmetic does.
pub(crate) trait Oc49Mem {
    fn ldw(&mut self, a: u32) -> u64;
    fn ldh(&mut self, a: u32) -> u64;
    fn stw(&mut self, a: u32, v: u64);
}

impl Oc49Mem for Cpu {
    #[inline(always)]
    fn ldw(&mut self, a: u32) -> u64 {
        Addr(a).lw(self)
    }
    #[inline(always)]
    fn ldh(&mut self, a: u32) -> u64 {
        Addr(a).lh(self)
    }
    #[inline(always)]
    fn stw(&mut self, a: u32, v: u64) {
        Addr(a).sw(self, v);
    }
}

/// `addu`: 32-bit add, sign-extended into the 64-bit register.
#[inline(always)]
pub(crate) fn addu(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

/// `a + off`, 32-bit wrap.
#[inline(always)]
pub(crate) fn off(a: u32, o: u32) -> u32 {
    a.wrapping_add(o)
}

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Intra-shard callees the generator called directly (its `jal` aliases).

pub(crate) mod callee {
    use crate::call::Callee;
    use ssx3_ee as ee;
    pub const SPATIAL_HASH_UPDATE: Callee = Callee {
        addr: 0x0032_91e0,
        f: ee::s10::SpatialHash_Update,
    };

    pub const WORLD_GET_NASH: Callee = Callee {
        addr: 0x002d_1be0,
        f: ee::s09::World_GetNash,
    };
}

/// `MultiSplineModifier` fields: the element array (`+0x3c`, stride 0x60) and
/// instance pointer array (`+0x44`) are parallel; the box is `{min, max}` at
/// `+0x30`/`+0x40`.
pub(crate) mod spline {

    pub const COUNT: u32 = 0x4;

    pub const DIRTY: u32 = 0x30;

    pub const BOXES: u32 = 0x3c;

    pub const INSTS: u32 = 0x44;

    pub const RADIUS: u32 = 0x18;

    pub const ELEM_SIZE: u32 = 0x60;
}

/// `void MultiSplineModifier_v24(MultiSplineModifier *self)` (0x0035a918):
/// rebuild when dirty, then for every element recompute the world-space box
/// from the instance position and update the instance and spatial hash.
pub fn multi_spline_modifier_v24(c: &mut Cpu) {
    use spline::*;
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0xc0);
        frame.save(c, S3, 0x80);
        frame.save(c, S0, 0xb0);
        frame.save(c, S1, 0xa0);
        frame.save(c, S2, 0x90);
        frame.save(c, S4, 0x70);
        c.g[S3][0] = c.g[A0][0];
        frame.save_ra(c, 0x60);
        c.g[V0][0] = c.ldw(off(c.g[S3][0] as u32, DIRTY));
        if c.g[V0][0] == 0 {
            c.g[V0][0] = c.ldw(off(c.g[S3][0] as u32, COUNT));
        } else {
            c.cycles += 6;
            c.g[V0][0] = c.ldw(c.g[S3][0] as u32);
            c.g[A0][0] = c.ldh(off(c.g[V0][0] as u32, 0x18));
            c.g[V1][0] = c.ldw(off(c.g[V0][0] as u32, 0x1c));
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = addu(c.g[S3][0], c.g[A0][0]);
            call_ptr(c, target, 0x0035_a958)?;
            c.g[V0][0] = c.ldw(off(c.g[S3][0] as u32, COUNT));
        }
        c.cycles += 4;
        c.g[S4][0] = 1;
        c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
        let no_elems = c.g[V0][0] == 0;
        frame.restore(c, S0, 0xb0);
        if !no_elems {
            c.cycles += 1;
            c.g[S1][0] = ELEM_SIZE as u64;
            loop {
                c.cycles += 80;
                c.g[A1][0] = c.ldw(off(c.g[S3][0] as u32, BOXES));
                c.mult(0, S1, S4, S1);
                c.lwc1(0, off(c.g[S3][0] as u32, RADIUS));
                c.g[A0][0] = c.ldw(off(c.g[S3][0] as u32, INSTS));
                c.g[S2][0] = sx((c.g[S4][0] as u32) << 2);
                c.g[S4][0] = sx(off(c.g[S4][0] as u32, 1));
                c.g[A0][0] = addu(c.g[S2][0], c.g[A0][0]);
                c.g[A1][0] = addu(c.g[S1][0], c.g[A1][0]);
                c.lq(2, off(c.g[A1][0] as u32, 0x30));
                c.sq(2, c.g[SP][0] as u32);
                c.lq(3, off(c.g[A1][0] as u32, 0x40));
                c.swc1(0, off(c.g[SP][0] as u32, 0x28));
                c.swc1(0, off(c.g[SP][0] as u32, 0x20));
                c.swc1(0, off(c.g[SP][0] as u32, 0x24));
                c.sq(3, off(c.g[SP][0] as u32, 0x10));
                c.stw(off(c.g[SP][0] as u32, 0x2c), 0);
                c.g[V1][0] = c.ldw(c.g[A0][0] as u32);
                c.lq(2, off(c.g[V1][0] as u32, 0x40));
                c.sq(2, off(c.g[SP][0] as u32, 0x40));
                c.lqc2(3, off(c.g[SP][0] as u32, 0x40));
                c.lqc2(4, off(c.g[SP][0] as u32, 0x20));
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, off(c.g[SP][0] as u32, 0x50));
                c.lq(2, off(c.g[SP][0] as u32, 0x50));
                c.sq(2, off(c.g[SP][0] as u32, 0x30));
                c.sq(2, off(c.g[A1][0] as u32, 0x30));
                c.g[V1][0] = c.ldw(off(c.g[S3][0] as u32, INSTS));
                c.g[A1][0] = c.ldw(off(c.g[S3][0] as u32, BOXES));
                c.g[V1][0] = addu(c.g[S2][0], c.g[V1][0]);
                c.g[A0][0] = c.ldw(c.g[V1][0] as u32);
                c.g[A1][0] = addu(c.g[S1][0], c.g[A1][0]);
                c.lq(2, off(c.g[A0][0] as u32, 0x40));
                c.sq(2, off(c.g[SP][0] as u32, 0x40));
                c.lqc2(3, off(c.g[SP][0] as u32, 0x40));
                c.lqc2(4, off(c.g[SP][0] as u32, 0x20));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, off(c.g[SP][0] as u32, 0x50));
                c.lq(2, off(c.g[SP][0] as u32, 0x50));
                c.sq(2, off(c.g[SP][0] as u32, 0x30));
                c.sq(2, off(c.g[A1][0] as u32, 0x40));
                c.g[V1][0] = c.ldw(off(c.g[S3][0] as u32, INSTS));
                c.g[V1][0] = addu(c.g[S2][0], c.g[V1][0]);
                c.g[S0][0] = c.ldw(c.g[V1][0] as u32);
                callee::WORLD_GET_NASH.call(c, 0x0035_aa20)?;
                c.g[A3][0] = c.ldw(off(c.g[S3][0] as u32, BOXES));
                c.g[A0][0] = c.g[V0][0];
                c.g[A2][0] = c.g[S0][0];
                c.g[A1][0] = 0;
                c.g[A3][0] = addu(c.g[A3][0], c.g[S1][0]);
                c.g[T0][0] = c.g[SP][0];
                c.g[A3][0] = sx(off(c.g[A3][0] as u32, 0x30));
                callee::SPATIAL_HASH_UPDATE.call(c, 0x0035_aa40)?;
                c.g[V0][0] = c.ldw(off(c.g[S3][0] as u32, BOXES));
                c.g[V1][0] = c.ldw(off(c.g[S3][0] as u32, INSTS));
                c.g[V0][0] = addu(c.g[S1][0], c.g[V0][0]);
                c.g[V0][0] = sx(off(c.g[V0][0] as u32, 0x30));
                c.g[V1][0] = addu(c.g[S2][0], c.g[V1][0]);
                c.lwc1(0, c.g[V0][0] as u32);
                c.g[A0][0] = c.ldw(c.g[V1][0] as u32);
                c.swc1(0, off(c.g[A0][0] as u32, 0x60));
                c.lwc1(1, off(c.g[V0][0] as u32, 4));
                c.swc1(1, off(c.g[A0][0] as u32, 0x64));
                c.lwc1(0, off(c.g[V0][0] as u32, 8));
                c.swc1(0, off(c.g[A0][0] as u32, 0x68));
                c.g[V0][0] = c.ldw(off(c.g[S3][0] as u32, BOXES));
                c.g[V1][0] = c.ldw(off(c.g[S3][0] as u32, INSTS));
                c.g[S1][0] = addu(c.g[S1][0], c.g[V0][0]);
                c.g[S1][0] = sx(off(c.g[S1][0] as u32, 0x40));
                c.g[S2][0] = addu(c.g[S2][0], c.g[V1][0]);
                c.lwc1(0, c.g[S1][0] as u32);
                c.g[V1][0] = c.ldw(c.g[S2][0] as u32);
                c.swc1(0, off(c.g[V1][0] as u32, 0x6c));
                c.lwc1(1, off(c.g[S1][0] as u32, 4));
                c.swc1(1, off(c.g[V1][0] as u32, 0x70));
                c.lwc1(0, off(c.g[S1][0] as u32, 8));
                c.swc1(0, off(c.g[V1][0] as u32, 0x74));
                c.g[V0][0] = c.ldw(off(c.g[S3][0] as u32, COUNT));
                c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let more = c.g[V0][0] != 0;
                c.g[S1][0] = ELEM_SIZE as u64;
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0035_a970);
                }
            }
            c.cycles += 1;
            frame.restore(c, S0, 0xb0);
        }
        c.cycles += 7;
        frame.restore(c, S1, 0xa0);
        frame.restore(c, S2, 0x90);
        frame.restore(c, S3, 0x80);
        frame.restore(c, S4, 0x70);
        frame.restore_ra(c, 0x60);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// MultiSplineModifier_Update.

// ---------------------------------------------------------------------------
// Spline modifier.

// ---------------------------------------------------------------------------
// MultiSplineModifier_UpdateNodes (0x35ac20, splinemodifier.cpp)

// ---------------------------------------------------------------------------
// SplineModifier_UpdateTransform (0x359830, splinemodifier.cpp)

pub(crate) mod spline_mod {}

// ---------------------------------------------------------------------------
// SpatialHash_Remove (0x3284b8)

// ---------------------------------------------------------------------------
// SplineModifier_Save (0x359f30)

// ------------------------------------------------ MultiSplineModifier_AddRef

// ---------------------------------------------------------------------------
// RailModifier_ctor
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {

    use super::*;

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::vtable;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::input::inputmap::tests::put_f32;

    #[test]
    fn multi_spline_modifier_v24_matches() {
        covered(
            ssx3_ee::s11::f_0035a918__generated,
            multi_spline_modifier_v24,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x35a918, 1);
                let vt = vtable(c, &mut r, &[0x18]);
                let selfp = DATA;
                let world = DATA + 0x4000;
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                c.bus.write32(world + 0x84, DATA + 0x4100);
                c.bus.write32(DATA + 0x4100 + 0x20, DATA + 0x4400);
                let elems = DATA + 0x1000;
                let insts = DATA + 0x3000;
                c.g[A0][0] = selfp as u64;
                c.bus
                    .write32(selfp + 0x30, if seed % 2 == 0 { 0 } else { 1 });
                c.bus.write32(selfp + 4, if seed % 3 == 0 { 1 } else { 2 });
                c.bus.write32(selfp + 0x3c, elems);
                c.bus.write32(selfp + 0x44, insts);
                put_f32(c, selfp + 0x18, 0);
                if seed % 2 != 0 {
                    c.bus.write32(selfp, vt);
                }
                for i in 0..2 {
                    c.bus
                        .write32(insts + 4 * i, DATA + 0x5000 + 0x100 * i as u32);
                }
            },
        );
    }

    // -------------------------------------------------- MultiSplineModifier_Update

    // ------------------------------------------------------ SplineModifier_Save
}
