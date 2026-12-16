//! `src/object/deadfadenode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

pub(crate) use crate::game::object::floatingnode::oc604_ea;
pub(crate) use crate::game::object::floatingnode::oc604_quad_load;
pub(crate) use crate::game::object::floatingnode::oc604_quad_store;

use crate::guest::Addr;
#[cfg(test)]
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] =
    &[(0x0035_0cb8, dead_fade_render, "DeadFade_Render")];

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Intra-shard callees the generator called directly (its `jal` aliases).

pub(crate) mod callee {}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Derived-class constructors: base constructor, then the class vtable.

/// `self = BaseCtor(self); self->vptr = vtable; return self`: the shape of the
/// five node constructors (0x34ae68, 0x350f08, 0x350fd8, 0x356e60, 0x357918).
pub(crate) fn ctor_with_vtable(c: &mut Cpu, ret: u32, base: Callee, vtable: u32) -> Flow {
    c.cycles += 13;
    let frame = Frame::open(c, 0x20);
    frame.save(c, S0, 0x10);
    frame.save_ra(c, 0);
    let obj = c.g[A0][0];
    c.g[S0][0] = obj;
    base.call(c, ret)?;
    c.g[V1][0] = sx(vtable);
    c.g[V0][0] = c.g[S0][0];
    frame.restore_ra(c, 0);
    Addr(obj as u32).off(0xc).sw(c, c.g[V1][0]);
    frame.restore(c, S0, 0x10);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// Hide_Save (0x350f40).

// ---------------------------------------------------------------------------
// RestoreNode_Save (0x351010).

// ---------------------------------------------------------------------------
// RestoreNode_ctor (0x350f60)

// Callees (direct calls go through the readable alias, which dispatches
// through the callee's override slot).

// ---------------------------------------------------------------------------
// DeadFade_Render (0x350cb8)
// ---------------------------------------------------------------------------

/// `DeadFade_Render` (0x350cb8): draws the fade of the dead-rider overlay.
/// The frame is checked first (byte at +0x7d of the state, the table entry
/// at `[GP+0x16c8]`); when the fade is active it reads the timing from the
/// game table at `[S4+0x10d8]` (`S4` = `[GP+0x2a90]`), computes the fade
/// colour, and calls the two draw hooks through the function table.
pub(crate) fn dead_fade_render_body(c: &mut Cpu) -> Flow {
    c.cycles += 17;
    c.g[SP][0] = sx(sp(c).wrapping_sub(0xe0));
    c.g[V0][0] = c.lw(oc604_ea(c.g[GP][0], 0x16c8));
    c.sq(21, sp(c).wrapping_add(0x70));
    c.sq(16, sp(c).wrapping_add(0xc0));
    c.g[S5][0] = c.g[A0][0];
    c.sq(17, sp(c).wrapping_add(0xb0));
    c.g[A0][0] = 0xff;
    c.sq(18, sp(c).wrapping_add(0xa0));
    c.sq(19, sp(c).wrapping_add(0x90));
    c.sq(20, sp(c).wrapping_add(0x80));
    c.sd(sp(c).wrapping_add(0x60), c.g[RA][0]);
    c.swc1(20, sp(c).wrapping_add(0xd0));
    c.g[A1][0] = c.lw(oc604_ea(c.g[S5][0], 0x18));
    c.g[A2][0] = c.lw(c.g[V0][0] as u32);
    c.g[V1][0] = c.lbu(oc604_ea(c.g[A1][0], 0x7d));
    let t = c.g[V1][0] == c.g[A0][0];
    c.g[V0][0] = 0x1;
    if !t {
        c.cycles += 7;
        c.g[V0][0] = c.lbu(oc604_ea(c.g[A1][0], 0x7d));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
        c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[V1][0] = c.lw(oc604_ea(c.g[V0][0], 0x24));
        c.g[V1][0] ^= 0x6;
        if c.g[V1][0] != 0 {
            c.g[V0][0] = 0;
        } else {
            c.cycles += 7;
            c.g[V0][0] = c.lh(oc604_ea(c.g[A1][0], 0x7e));
            c.g[A0][0] = 0x18;
            c.mult(0, 3, 2, 4);
            c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A2][0] as u32));
            c.g[V1][0] = c.lw(oc604_ea(c.g[V0][0], 0x3f0));
            c.g[V1][0] ^= 0x3;
            c.g[V0][0] = (c.g[V1][0] < 0x1) as u64;
        }
    }

    // The fade itself, when the first stage returned non-zero.
    c.cycles += 2;
    let active = c.g[V0][0] != 0;
    c.g[S4][0] = c.lw(oc604_ea(c.g[GP][0], 0x2a90));
    if active {
        c.cycles += 37;
        c.g[S2][0] = sx(sp(c).wrapping_add(0x20));
        c.g[V0][0] = c.lw(oc604_ea(c.g[S5][0], 0x18));
        c.g[S3][0] = sx(sp(c).wrapping_add(0x10));
        c.g[S1][0] = c.lw(oc604_ea(c.g[S4][0], 0x10d8));
        c.g[A0][0] = c.g[S2][0];
        c.lwc1(0, oc604_ea(c.g[V0][0], 0x60));
        c.g[S0][0] = c.lh(oc604_ea(c.g[S1][0], 0x2e8));
        c.swc1(0, sp(c));
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(1, 20);
        c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[S0][0] as u32));
        c.lwc1(0, oc604_ea(c.g[V0][0], 0x64));
        c.swc1(0, sp(c).wrapping_add(0x4));
        c.lwc1(1, oc604_ea(c.g[V0][0], 0x68));
        c.swc1(20, sp(c).wrapping_add(0xc));
        c.swc1(1, sp(c).wrapping_add(0x8));
        c.lwc1(0, oc604_ea(c.g[V0][0], 0x6c));
        c.swc1(0, sp(c).wrapping_add(0x10));
        c.lwc1(1, oc604_ea(c.g[V0][0], 0x70));
        c.swc1(1, sp(c).wrapping_add(0x14));
        c.lwc1(0, oc604_ea(c.g[V0][0], 0x74));
        c.swc1(20, sp(c).wrapping_add(0x1c));
        c.swc1(0, sp(c).wrapping_add(0x18));
        c.g[V0][0] = c.lw(oc604_ea(c.g[S4][0], 0x10d8));
        c.g[A1][0] = c.lh(oc604_ea(c.g[V0][0], 0x158));
        c.g[V1][0] = c.lw(oc604_ea(c.g[V0][0], 0x15c));
        let t = c.g[V1][0] as u32;
        c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[A1][0] as u32));
        call_ptr(c, t, 0x0035_0dac)?;
        c.g[V0][0] = c.lw(oc604_ea(c.g[S1][0], 0x2ec));
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S3][0];
        c.g[A3][0] = c.g[S2][0];
        let t = c.g[V0][0] as u32;
        c.g[A1][0] = c.g[SP][0];
        call_ptr(c, t, 0x0035_0dc4)?;
        c.g[V1][0] = 0x1;
        let not_one = c.g[V0][0] != c.g[V1][0];
        c.g[V0][0] = 0x500000;
        if not_one {
            c.cycles += 29;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xe60));
            oc604_quad_load(c, 1, V0);
            oc604_quad_store(c, 1, SP);
            c.lwc1(0, oc604_ea(c.g[S5][0], 0x30));
            c.g[A3][0] = c.g[SP][0];
            c.swc1(20, sp(c).wrapping_add(0x4c));
            c.g[T1][0] = 0;
            c.sw(sp(c).wrapping_add(0x40), 0u64);
            c.neg_s(0, 0);
            c.sw(sp(c).wrapping_add(0x44), 0u64);
            c.g[T2][0] = 0;
            c.g[A1][0] = c.lw(oc604_ea(c.g[S5][0], 0x18));
            c.swc1(0, sp(c).wrapping_add(0x48));
            c.lq(2, sp(c).wrapping_add(0x40));
            c.g[T0][0] = c.lw(oc604_ea(c.g[S5][0], 0x38));
            c.lwc1(12, oc604_ea(c.g[S5][0], 0x28));
            c.sq(2, sp(c).wrapping_add(0x30));
            c.g[V1][0] = c.lw(oc604_ea(c.g[S4][0], 0x10d8));
            c.g[A2][0] = c.lw(oc604_ea(c.g[A1][0], 0x94));
            c.g[A0][0] = c.lh(oc604_ea(c.g[V1][0], 0x2f8));
            c.g[V0][0] = c.lw(oc604_ea(c.g[V1][0], 0x2fc));
            let t = c.g[V0][0] as u32;
            c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x0035_0e44)?;
        }
    }
    c.cycles += 10;
    c.lq(16, sp(c).wrapping_add(0xc0));
    c.lq(17, sp(c).wrapping_add(0xb0));
    c.lq(18, sp(c).wrapping_add(0xa0));
    c.lq(19, sp(c).wrapping_add(0x90));
    c.lq(20, sp(c).wrapping_add(0x80));
    c.lq(21, sp(c).wrapping_add(0x70));
    c.g[RA][0] = c.ld(sp(c).wrapping_add(0x60));
    c.lwc1(20, sp(c).wrapping_add(0xd0));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx(sp(c).wrapping_add(0xe0));
    c.pc = t;
    Ok(())
}

/// `DeadFade_Render` (0x350cb8), see [`dead_fade_render_body`].
pub fn dead_fade_render(c: &mut Cpu) {
    guest(c, dead_fade_render_body)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::fill;

    use crate::difftest::DATA;

    use crate::difftest::SP as STACK_TOP;

    pub(crate) use crate::game::worldpainter::quadtree::tests::put_vtable;

    // ---------------------------------------------- node constructors

    pub(crate) fn ctor_setup(c: &mut Cpu, seed: u32, salt: u64, slot: u32, src: u32) {
        let mut r = machine(c, seed, salt, 0);
        let vt = put_vtable(c, &mut r, DATA + 0x800, &[slot]);
        c.bus.write32(src, vt);
        c.g[A0][0] = sx(DATA + 0x1000);
        c.g[A1][0] = sx(r.next_u32());
        c.g[A2][0] = sx(src);
        fill(c, &mut r, DATA + 0x1000, 0x100);
        // ModObj's ctor reads a word the fake read leaves alone; keep it zero
        // so the modifier-block path is skipped.
        c.bus.write32(STACK_TOP - 0x60, 0);
    }

    // -- RestoreNode_ctor -------------------------------------------------

    use crate::difftest::scramble;
    use crate::difftest::Rng;

    pub(crate) use crate::game::object::floatingnode::tests::LEAF;

    #[test]
    fn dead_fade_render_matches() {
        check(
            ee::s11::f_00350cb8__generated,
            dead_fade_render,
            200,
            &|c, seed| {
                let mut r = Rng(0xdead ^ seed as u64);
                scramble(c, &mut r);
                let gp = crate::difftest::GAME_GP;
                let state = DATA + 0x100;
                let table = DATA + 0x2000;
                let timing = DATA + 0x2400;
                c.g[GP][0] = sx(gp);
                c.g[S5][0] = sx(state);
                c.bus.write32(gp + 0x16c8, DATA + 0x2800);
                c.bus.write32(gp + 0x2a90, DATA + 0x2c00);
                c.bus.write32(DATA + 0x2800, table);
                c.bus.write32(state + 0x18, DATA + 0x200);
                c.bus.write8(
                    DATA + 0x200 + 0x7d,
                    if seed % 4 == 0 {
                        0xff
                    } else {
                        (seed % 3) as u8
                    },
                );
                c.bus.write16(DATA + 0x200 + 0x7e, (seed % 5) as u16);
                c.bus.write32(table, table + 0x100);
                c.bus.write32(table + 0x100 + 0x24, (seed % 2) as u32 * 6);
                c.bus.write32(DATA + 0x2c00 + 0x10d8, timing);
                c.bus.write16(timing + 0x2e8, 0);
                c.bus.write16(timing + 0x158, 0);
                c.bus.write32(timing + 0x15c, LEAF);
                c.bus.write16(timing + 0x2f8, 0);
                c.bus.write32(timing + 0x2fc, LEAF);
                c.bus.write32(timing + 0x2ec, LEAF);
                c.bus.write32(DATA + 0x200 + 0x94, DATA + 0x2400);
                for k in 0..0x40 {
                    c.bus.write32(DATA + 0x200 + 4 * k, r.next_u32());
                }
            },
        );
    }
}
