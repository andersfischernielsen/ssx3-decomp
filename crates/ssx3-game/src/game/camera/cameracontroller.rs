//! `src/camera/cameracontroller.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::Flow;
pub(crate) use crate::game::wscript::wscriptman::p;
use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Camera algorithms.

// ---------------------------------------------------------------------------
// Camera controller / algorithm constructors.

/// The `sDeleteTarget` sequence of the UI destructors: `v0 = lw(a2+slot)`,
/// `delta = lh(v0+8)`, `fn = lw(v0+0xc)`, `a0 = a2 + delta`, `jalr fn`. `a1`
/// (the delete kind, 3) must already be set.
pub(crate) fn delete_owner(c: &mut Cpu, slot: u32, ret: u32) -> Flow {
    c.g[V0][0] = Addr(p(r32(c, A2), slot)).lw(c);
    c.g[A0][0] = Addr(p(r32(c, V0), 8)).lh(c);
    c.g[V1][0] = Addr(p(r32(c, V0), 0xc)).lw(c);
    let target = r32(c, V1);
    c.g[RA][0] = sx(ret);
    c.g[A0][0] = sx(p(r32(c, A2), r32(c, A0)));
    call_ptr(c, target, ret)
}

// ---------------------------------------------------------------------------
// Camera controllers.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::be::bedbreward::tests::call_setup;

    pub(crate) use crate::game::fe::feasyncfile::tests::slot_5 as slot_2;
    pub(crate) use crate::game::fe::feasyncfile::tests::w;

    pub(crate) use crate::game::fe::festateloadhint::tests::w32;

    // -----------------------------------------------------------------------
    // Camera controller / algorithm constructors.

    // -----------------------------------------------------------------------
    // 0x15ce98 ManualCamController_ResetForRider.

    pub(crate) fn heap_block(c: &mut Cpu, size: u32) -> u32 {
        const MEM_HEAP: u32 = 0x004f_f250;
        call_setup(
            c,
            0x0032_0058,
            ssx3_ee::s10::f_00320058,
            &[MEM_HEAP as u64, 16, size as u64],
        ) as u32
    }

    /// A v-table at `at` with `{delta = 0, fake}` at each slot.
    pub(crate) fn put_vtable(c: &mut Cpu, at: u32, slots: &[u32]) {
        for (i, &off) in slots.iter().enumerate() {
            c.bus.write16(at + off, 0);
            c.bus.write32(at + off + 4, FAKE + 0x10 * i as u32);
        }
    }

    /// The engine's size-class pool allocator, as in `oc106`: the "pools
    /// ready" flag plus eight free nodes per size class.
    pub(crate) fn pool(c: &mut Cpu) {
        const POOLS: [(u32, u32); 7] = [
            (0x2a70, 0x800),
            (0x2a60, 0x2000),
            (0x2a6c, 0x6000),
            (0x2a7c, 0x32000),
            (0x2a84, 0x25800),
            (0x2a78, 0x20000),
            (0x2a68, 0x20000),
        ];
        w32(c, GAME_GP.wrapping_add(0xdd8), 1);
        for (i, (slot, head)) in POOLS.into_iter().enumerate() {
            let i = i as u32;
            let pool = DATA + 0x40_0000 + 0x4_0000 * i;
            let base = DATA + 0x80_0000 + 0x4000 * i;
            for n in 0..8u32 {
                let node = base + 0x400 * n;
                w32(c, node, if n == 7 { 0 } else { node + 0x400 });
            }
            w32(c, pool + head, base);
            w32(c, GAME_GP + slot, pool);
        }
    }

    /// A child object `obj+field` whose vtable (at `child+vt_field`) dispatches
    /// slot_2 8 to a fake.
    pub(crate) fn fake_child(c: &mut Cpu, obj: u32, field: u32, vt_field: u32, n: u32) {
        let child = DATA + 0x400 + 0x40 * n;
        let vt = DATA + 0x800 + 0x40 * n;
        w(c, obj + field, child);
        w(c, child + vt_field, vt);
        slot_2(c, vt, 8, 0, FAKE + 0x10 * n);
    }

    use crate::difftest::fakes::ptr;

    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::oc437_setup;

    /// Like [`oc437_covered`] but only `check`: for callees whose gated fake is
    /// not reached through the override slot; the real callee runs on the
    /// fixture, which keeps it short (zeroed list heads, negative counts).
    pub(crate) fn oc437_checked(
        generated: fn(&mut Cpu),
        hand: fn(&mut Cpu),
        entry: u32,
        init: &dyn Fn(&mut Cpu, &mut crate::difftest::Rng, u32),
    ) {
        check(generated, hand, 300, &|c, seed| {
            let mut r = oc437_setup(c, seed, entry, 0);
            let obj = ptr(&mut r);
            c.g[A0][0] = obj as u64;
            crate::difftest::fill(c, &mut r, obj, 0x300 / 4);
            init(c, &mut r, seed);
        });
    }
}
