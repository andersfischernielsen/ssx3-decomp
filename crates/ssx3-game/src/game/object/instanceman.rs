//! `src/object/instanceman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0035_2168, mesh_anim_ctor, "MeshAnim_ctor"),
    (0x0035_2780, mesh_anim_kill_2, "MeshAnim_Kill"),
];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Intersect info.

// ---------------------------------------------------------------------------
// Instance manager.

// ---------------------------------------------------------------------------
// IntersectInfo_Evaluate (0x351538)

// ---------------------------------------------------------------------------
// MeshAnim_Render (0x352810)

// ---------------------------------------------------------------------------
// MeshAnim_Update (0x352500)

// ---------------------------------------------------------------------------
// IntersectInfo_FindKeySegment (0x351a80)

// ---------------------------------------------------------------------------
// MeshAnim_ctor_2 (0x351b40)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// MeshAnim_RandomizeNodes (0x352230)

// ---------------------------------------------------------------------------
// IntersectInfo_Clear (0x3513d0)

/// Object vtable pointer offset (all `WorldObj`-derived classes).
pub(crate) const OC339_OBJ_VTABLE: u32 = 0xc;

// ---------------------------------------------------------------------------
// MeshAnim_v01 (0x352208)

pub(crate) const WORLD_OBJ_REPLACE_DEAD_CALLEE: Callee = Callee {
    addr: 0x0034_fe28,
    f: ee::s11::f_0034fe28,
};

pub(crate) const WORLD_OBJ_CTOR_2_CALLEE: Callee = Callee {
    addr: 0x0034_fb90,
    f: ee::s11::f_0034fb90,
};

/// `void MeshAnim_ctor(MeshAnim *self, Obj **a2)` (0x352168): run the
/// world-object constructor, store the vtable word at `+0xc`, count down 24
/// steps (no effect), call the hook at `*(*a2 + 0x14)` with
/// `a0 = a2 + lh(*a2 + 0x10)`, and set the float at `self+0x1c` to -1.0.
pub fn mesh_anim_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[S1][0] = c.g[A2][0];
        WORLD_OBJ_CTOR_2_CALLEE.call(c, 0x0035_2184)?;
        c.g[V0][0] = sx(0x0049_0000u32.wrapping_sub(0x928));
        c.g[A0][0] = u64::MAX;
        let vt = c.g[V0][0];
        Addr((c.g[S0][0] as u32).wrapping_add(0xc)).sw(c, vt);
        c.g[V1][0] = 0x17;
        loop {
            c.cycles += 7;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
            let more = c.g[V1][0] != c.g[A0][0];
            c.g[V0][0] = 0x17;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_2198);
            }
        }
        c.cycles += 21;
        c.g[A2][0] = Addr(c.g[S1][0] as u32).lw(c);
        c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = u64::MAX;
        c.g[A0][0] = Addr(c.g[A2][0] as u32).off(0x10).lh(c);
        c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0x14).lw(c);
        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        let target = c.g[V0][0] as u32;
        c.g[A2][0] = 0xc;
        call_ptr(c, target, 0x0035_21e4)?;
        c.g[AT][0] = 0xffff_ffff_bf80_0000;
        c.f[0] = 0xbf80_0000;
        c.g[V0][0] = c.g[S0][0];
        let bits = c.f[0];
        Addr((c.g[S0][0] as u32).wrapping_add(0x1c)).write_u32(c, bits);
        frame.restore(c, S1, 0x10);
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void MeshAnim_Kill(MeshAnim *self)` (0x352780): when `self+0x6b0` is set,
/// rewrite the flags word at `+8` of the block at `self+0x18` (keep the
/// masked bits, or in the sign-extended high half, then set bit 1), and if
/// `self` is non-null call the hook at `*(self+0xc)`; when it is clear,
/// replace the node with a dead one.
pub fn mesh_anim_kill_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 6;
        let frame = Frame::open(c, 0x10);
        c.g[A2][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0x6b0).lw(c);
        if c.g[V0][0] != 0 {
            c.cycles += 16;
            c.g[A1][0] = Addr(c.g[A2][0] as u32).off(0x18).lw(c);
            c.g[V1][0] = 0xffff_ffff_ffff_0300;
            c.g[V0][0] = Addr(c.g[A1][0] as u32).off(0x8).lw(c);
            let mask = c.g[V1][0];
            c.g[V0][0] &= mask;
            let v = c.g[V0][0];
            Addr(c.g[A1][0] as u32).off(0x8).sw(c, v);
            c.g[A0][0] = Addr(c.g[A2][0] as u32).off(0x18).lw(c);
            c.g[V0][0] = Addr(c.g[A0][0] as u32).off(0x8).lw(c);
            c.g[V1][0] = sx(((c.g[V0][0] as u32) as i32 >> 16) as u32);
            let hi = c.g[V1][0];
            c.g[V0][0] |= hi;
            let v = c.g[V0][0];
            Addr(c.g[A0][0] as u32).off(0x8).sw(c, v);
            c.g[V1][0] = Addr(c.g[A2][0] as u32).off(0x18).lw(c);
            c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x8).lw(c);
            c.g[V0][0] |= 0x2;
            let v = c.g[V0][0];
            Addr(c.g[V1][0] as u32).off(0x8).sw(c, v);
            if c.g[A2][0] == 0 {
                c.cycles += 1;
                frame.restore_ra(c, 0);
            } else {
                c.cycles += 8;
                c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0xc).lw(c);
                c.g[A1][0] = 0x3;
                c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x8).lh(c);
                c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0xc).lw(c);
                let target = c.g[V1][0] as u32;
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, target, 0x0035_27f0)?;
                frame.restore_ra(c, 0);
            }
        } else {
            c.cycles += 2;
            c.g[A0][0] = c.g[A2][0];
            WORLD_OBJ_REPLACE_DEAD_CALLEE.call(c, 0x0035_2800)?;
            c.cycles += 1;
            frame.restore_ra(c, 0);
        }
        c.cycles += 2;
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    use crate::difftest::fill;

    /// A `WorldObj` at `obj` with an instance at `inst` (random flags,
    /// pointing back or not) and process-list neighbours or not, as
    /// `world_obj_dtor_matches` builds it. Flags in `a1` without the delete
    /// bit, so nothing is freed.
    pub(crate) fn oc339_world_obj(c: &mut Cpu, r: &mut Rng, seed: u32, obj: u32) {
        let inst = obj + 0x100;
        fill(c, r, obj, 8);
        c.bus.write16(obj + 0x10, (r.next_u32() % 8) as u16);
        if seed % 3 == 0 {
            c.bus.write32(obj + 4, 0);
        } else {
            c.bus.write32(obj + 4, obj + 0x200);
            c.bus
                .write32(obj + 8, if seed % 3 == 1 { 0 } else { obj + 0x300 });
        }
        c.bus
            .write32(obj + 0x18, if seed % 7 == 0 { 0 } else { inst });
        c.bus.write32(inst + 0x8, r.next_u32());
        c.bus
            .write32(inst + 0xc, if seed % 2 == 0 { obj } else { r.next_u32() });
        c.g[A0][0] = obj as u64;
        c.g[A1][0] = (r.next_u32() & !1) as u64;
    }

    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Gate word of the no-op callee fakes (test RAM, away from the fixtures).
    pub(crate) const GATE: u32 = DATA + 0x20_0000;

    pub(crate) const GATE_ON: u32 = 0x0587_0587;

    pub(crate) const SEEDS: u32 = 64;

    pub(crate) fn gate_on(c: &mut Cpu) {
        c.bus.write32(GATE, GATE_ON);
    }

    /// A callee that returns at once with the registers as they are while
    /// the gate is on; otherwise the body it replaced.
    macro_rules! noop_fake {
        ($fake:ident, $prev:ident, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != GATE_ON {
                    return fall_back(c, &$prev, $gen);
                }
                crate::abi::ret(c);
            }
        };
    }

    noop_fake!(
        oc587_fake_world_obj_save,
        OC587_PREV_WORLD_OBJ_SAVE,
        ee::s11::f_0034fe90__generated
    );

    noop_fake!(
        oc587_fake_game_process_dtor,
        OC587_PREV_GAME_PROCESS_DTOR,
        ee::s11::f_003546c8__generated
    );

    noop_fake!(
        oc587_fake_evaluate,
        OC587_PREV_EVALUATE,
        ee::s11::f_00351538__generated
    );

    noop_fake!(
        oc587_fake_clear,
        OC587_PREV_CLEAR,
        ee::s11::f_003513d0__generated
    );

    noop_fake!(
        oc587_fake_set_source,
        OC587_PREV_SET_SOURCE,
        ee::s11::f_00351398__generated
    );

    noop_fake!(
        oc587_fake_evaluate_matrix,
        OC587_PREV_EVALUATE_MATRIX,
        ee::s11::f_00351800__generated
    );

    noop_fake!(
        oc587_fake_world_obj_ctor_2,
        OC587_PREV_WORLD_OBJ_CTOR_2,
        ee::s11::f_0034fb90__generated
    );

    noop_fake!(
        oc587_fake_replace_dead,
        OC587_PREV_REPLACE_DEAD,
        ee::s11::f_0034fe28__generated
    );

    noop_fake!(
        oc587_fake_run_update_hook,
        OC587_PREV_RUN_UPDATE_HOOK,
        ee::s09::f_002d1a30__generated
    );

    /// Hook the gated fakes (once per process).
    pub(crate) fn install_fakes() {
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_0034FE90),
            oc587_fake_world_obj_save,
            &OC587_PREV_WORLD_OBJ_SAVE,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_003546C8),
            oc587_fake_game_process_dtor,
            &OC587_PREV_GAME_PROCESS_DTOR,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_00351538),
            oc587_fake_evaluate,
            &OC587_PREV_EVALUATE,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_003513D0),
            oc587_fake_clear,
            &OC587_PREV_CLEAR,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_00351398),
            oc587_fake_set_source,
            &OC587_PREV_SET_SOURCE,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_00351800),
            oc587_fake_evaluate_matrix,
            &OC587_PREV_EVALUATE_MATRIX,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_0034FB90),
            oc587_fake_world_obj_ctor_2,
            &OC587_PREV_WORLD_OBJ_CTOR_2,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_0034FE28),
            oc587_fake_replace_dead,
            &OC587_PREV_REPLACE_DEAD,
        );
        hook(
            addr_of_mut!(ee::s09::OVERRIDE_002D1A30),
            oc587_fake_run_update_hook,
            &OC587_PREV_RUN_UPDATE_HOOK,
        );
    }

    /// A table-call leaf: returns v0 = 0 with no other effect (0x1406c0).
    pub(crate) const LEAF: u32 = 0x0014_06c0;

    #[test]
    fn mesh_anim_ctor_matches() {
        install_fakes();
        check(
            ee::s11::f_00352168__generated,
            mesh_anim_ctor,
            SEEDS,
            &|c, seed| {
                let mut r = Rng(0x587_2168 ^ seed as u64);
                scramble(c, &mut r);
                gate_on(c);
                c.pc = 0x0035_2168;
                c.g[A0][0] = sx(DATA + 0x100);
                c.g[A2][0] = sx(DATA + 0x500);
                c.bus.write32(DATA + 0x500, DATA + 0x600);
                c.bus.write16(DATA + 0x610, ((seed % 4) * 0x10) as u16);
                c.bus.write32(DATA + 0x614, LEAF);
            },
        );
    }

    #[test]
    fn mesh_anim_kill_matches() {
        install_fakes();
        check(
            ee::s11::f_00352780__generated,
            mesh_anim_kill_2,
            SEEDS,
            &|c, seed| {
                let mut r = Rng(0x587_2780 ^ seed as u64);
                scramble(c, &mut r);
                gate_on(c);
                c.pc = 0x0035_2780;
                // mode 0: node already dead (replace), 1: live node with a hook,
                // 2: a null self (the store path with the null test taken)
                let mode = seed % 3;
                let this = if mode == 2 { 0 } else { DATA + 0x400 };
                c.g[A0][0] = sx(this);
                if mode == 2 {
                    c.bus.write32(0x6b0, 1);
                } else {
                    c.bus
                        .write32(DATA + 0x400 + 0x6b0, if mode == 0 { 0 } else { 1 });
                    c.bus.write32(DATA + 0x400 + 0x18, DATA + 0x800);
                    c.bus.write32(DATA + 0x400 + 0xc, DATA + 0x900);
                    c.bus.write32(DATA + 0x800 + 0x8, r.next_u32());
                    c.bus.write32(DATA + 0x800, 0x1234_5678);
                    c.bus.write16(DATA + 0x908, 0x20);
                    c.bus.write32(DATA + 0x90c, LEAF);
                }
            },
        );
    }
}
