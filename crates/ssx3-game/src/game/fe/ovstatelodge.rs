//! `src/fe/ovstatelodge.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;

use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::festatetrophyroom::oc945_at;
pub(crate) use crate::game::fe::festatetrophyroom::oc945_lb;
pub(crate) use crate::game::fe::festatetrophyroom::oc945_lh;
pub(crate) use crate::game::fe::festatetrophyroom::oc945_lw;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x001d_4268,
    cfe_state_trophy_room_ctor,
    "cFEStateTrophyRoom_ctor",
)];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// `cFEStatePeakRoom_OnWidgetNotify` (0x001d3e08).
//
// `int cFEStatePeakRoom::OnWidgetNotify(cFEState* self, UIWidget* item,
//  int key, int id)`: keys 8 and 9 report "handled with 0x100"; key 6 routes
// the selection into the lodge screen and reports 0x10/0x101 by whether the
// comparison succeeded; everything else reports 0x101.

/// `lw` of the world pointer at `gp - 0x848`.
pub(crate) fn fe_state_world(c: &mut Cpu) -> u64 {
    c.lw((c.g[GP][0] as u32).wrapping_sub(0x848))
}

// ---------------------------------------------------------------------------
// cFEStatePeakRoom::OnWidgetAction (0x1d3c80, 388 bytes)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFEStatePeakRoom::UpdateHelpText (0x1d3ec8, 184 bytes)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFEStateTrophyRoom (0x1d4268 .. 0x1d4a20)
// ---------------------------------------------------------------------------

/// `cFEStateTrophyRoom::cFEStateTrophyRoom` (0x1d4268, 252 bytes): the UI state
/// base constructor, then the trophy widget's text fields, the eight slots at
/// `self+0x74` set to -1, and the trophy image request.
pub fn cfe_state_trophy_room_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 44;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        frame.save(c, S3, 0x10);
        c.g[S0][0] = sx((c.g[A2][0] as u32) << 24);
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S1, 0x30);
        frame.save(c, S2, 0x20);
        c.g[S1][0] = c.g[A3][0];
        c.g[S2][0] = c.g[T0][0];
        frame.save_ra(c, 0);
        c.g[S0][0] = sx(((c.g[S0][0] as u32) as i32 >> 24) as u32);
        call_ptr(c, 0x0039_e2a0, 0x001d_4298)?;
        c.g[V0][0] = 0x2d;
        c.g[V1][0] = sx(0x0047_0000u32.wrapping_sub(0x6948));
        let a = oc945_at(c, S3, 0xc);
        c.sw(a, c.g[V0][0]);
        let a = oc945_at(c, S3, 0x8);
        c.sw(a, c.g[V1][0]);
        c.g[A1][0] = c.g[S0][0];
        let a = oc945_at(c, S3, 0x44);
        c.sb(a, c.g[S0][0]);
        c.g[V0][0] = oc945_lw(c, S3, 0x10);
        c.g[A0][0] = oc945_lw(c, V0, 0);
        call_ptr(c, 0x001a_1cd0, 0x001d_42c0)?;
        let a = oc945_at(c, S3, 0x48);
        c.sw(a, 0);
        let a = oc945_at(c, S3, 0x15);
        c.sb(a, c.g[V0][0]);
        call_ptr(c, 0x0014_dc80, 0x001d_42cc)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 1;
        call_ptr(c, 0x0014_dd58, 0x001d_42d8)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[A1][0] = oc945_lb(c, S3, 0x44);
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0014_7488, 0x001d_42e8)?;
        let a = oc945_at(c, S3, 0x50);
        c.sw(a, c.g[V0][0]);
        c.g[V0][0] = oc945_lw(c, S0, 0xc);
        c.g[A0][0] = oc945_lh(c, V0, 0x10);
        c.g[V1][0] = oc945_lw(c, V0, 0x14);
        let target = r32(c, V1);
        c.g[A0][0] = sx(r32(c, S0).wrapping_add(r32(c, A0)));
        call_ptr(c, target, 0x001d_4300)?;
        let a = oc945_at(c, S3, 0x54);
        c.sw(a, c.g[S1][0]);
        c.g[A0][0] = u64::MAX;
        let a = oc945_at(c, S3, 0x58);
        c.sw(a, c.g[S2][0]);
        c.g[V0][0] = sx(oc945_at(c, S3, 0x74));
        let a = oc945_at(c, S3, 0x5c);
        c.sw(a, 0);
        c.g[V1][0] = 4;
        loop {
            c.cycles += 7;
            let a = r32(c, V0).wrapping_sub(0x14);
            c.sw(a, c.g[A0][0]);
            c.g[V1][0] = sx(r32(c, V1).wrapping_sub(1));
            let a = r32(c, V0);
            c.sw(a, c.g[A0][0]);
            let more = (c.g[V1][0] as i64) >= 0;
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(4));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x001d_4318);
            }
        }
        c.cycles += 12;
        c.g[V0][0] = u64::MAX;
        c.g[A0][0] = c.g[S3][0];
        let a = oc945_at(c, S3, 0x9c);
        c.sw(a, c.g[V0][0]);
        Callee {
            addr: 0x001d_4918,
            f: ee::s04::f_001d4918,
        }
        .call(c, 0x001d_4344)?;
        c.g[V0][0] = c.g[S3][0];
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore(c, S3, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    pub(crate) use crate::game::fe::festaterewards::tests::oc942_install;

    use crate::difftest::fakes;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    /// A fake vtable page.
    pub(crate) const VT: u32 = DATA + 0x8000;

    /// A vtable slot `{ short delta; short; fn }` at `vt + off`.
    pub(crate) fn slot(c: &mut Cpu, vt: u32, off: u32, delta: i16) {
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, fakes::FAKE);
    }

    use crate::difftest::fakes::machine_rt;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::oc945_force;
    pub(crate) use crate::game::fe::festatetrophyroom::tests::oc945_machine;
    pub(crate) use crate::game::fe::festatetrophyroom::tests::oc945_zeros;

    /// Gate word of the fakes (their result cells follow it).
    pub(crate) const OC942_GATE: u32 = DATA + 0x20_0000;

    pub(crate) const OC942_MAGIC: u32 = 0x4f43_3942;

    /// One 32-bit result cell per fake, indexed by the fake's number.
    pub(crate) const OC942_RES: u32 = DATA + 0x20_0010;

    pub(crate) const WORLD: u32 = DATA + 0x1000;

    /// The bolt manager holder: the manager is `MGR + 0x1a70`.
    pub(crate) const MGR: u32 = DATA + 0x2000;

    /// `*(gp - 0x854)`: the render context, with its vtable at `+0x10d8`.
    pub(crate) const RENDER: u32 = DATA + 0x4000;

    pub(crate) const VT_2: u32 = DATA + 0x5000;

    pub(crate) const VT2: u32 = DATA + 0x6000;

    pub(crate) const OBJ2_2: u32 = DATA + 0x7000;

    /// The bolt entry returned by 0x19e2b0 (its table offset at +0x14).
    pub(crate) const ENTRY: u32 = DATA + 0x8000;

    pub(crate) const OBJ_2: u32 = DATA + 0x9000;

    pub(crate) const SELF: u32 = DATA + 0x400;

    pub(crate) fn oc942_install_base(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        oc942_install();
        let r = machine_rt(c, seed, salt, 6);
        c.bus.write32(OC942_GATE, OC942_MAGIC);
        c.bus.write32(GAME_GP - 0x848, WORLD);
        c.bus.write32(WORLD + 0x7c, MGR);
        c.bus.write32(GAME_GP - 0x854, RENDER);
        c.bus.write32(RENDER + 0x10d8, VT_2);
        c.bus.write32(VT_2 + 0x174, FAKE);
        c.bus.write32(VT2 + 0x4c, FAKE);
        c.bus.write32(OBJ2_2 + 8, VT2);
        r
    }

    pub(crate) fn oc942_cell(c: &mut Cpu, idx: u32, v: u32) {
        c.bus.write32(OC942_RES + 4 * idx, v);
    }

    /// Fill the bolt entry the poll reads: the table offset at +0x14 and the
    /// two 16-bit values at +4 and +6 (the three orders of the state).
    pub(crate) fn oc942_entry(c: &mut Cpu, seed: u32) {
        c.bus.write32(ENTRY + 0x14, 0x40);
        let (a, b) = match seed % 3 {
            0 => (5u16, 2u16),
            1 => (2, 5),
            _ => (3, 3),
        };
        c.bus.write16(ENTRY + 0x40 + 4, a);
        c.bus.write16(ENTRY + 0x40 + 6, b);
    }

    #[test]
    fn cfe_state_trophy_room_ctor_matches() {
        check(
            ee::s04::f_001d4268__generated,
            cfe_state_trophy_room_ctor,
            300,
            &|c, seed| {
                let mut r = oc945_machine(c, seed, 0x4268);
                let obj = DATA + 0xa_a000;
                let p = DATA + 0xa_b000;
                let text = DATA + 0xa_c000;
                let q = DATA + 0xa_d000;
                c.g[A0][0] = sx(obj);
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = sx(r.next_u32());
                c.g[T0][0] = sx(r.next_u32());
                c.pc = 0x001d_4268;
                c.bus.write32(obj + 0x10, p);
                c.bus.write32(p, r.next_u32());
                // The string object returned by the BE lookup (call 3).
                c.bus.write32(text + 0xc, q);
                c.bus.write16(q + 0x10, 0x10);
                c.bus.write32(q + 0x14, 0x0019_da10);
                oc945_zeros(c, &mut r);
                oc945_force(c, 3, text);
            },
        );
    }
}
