//! `src/fe/ovstateprofile.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;

use crate::call::Frame;

pub(crate) use crate::game::fe::feasyncfile::lw_5 as lw_4;

pub(crate) use crate::game::fe::feasyncfile::sw_4 as sw_2;

use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {
    pub(crate) use crate::game::fe::feasyncfile::table::STR_HASH;
    pub(crate) use crate::game::fe::feasyncfile::table::UI_SCREEN_FIND_OBJECT;
}

// ---------------------------------------------------------------------------
// Front end / profile save.

// ---------------------------------------------------------------------------
// Profile / PDA overlay.

/// `u32 OVScreenSaveReplay_v39(self, _, visible)` (0x1fe648) and
/// `OVScreenSaveRecords_v39` (0x1ff310): show/hide the screen's replay and
/// records widgets and store the inverted visibility.
pub(crate) fn ov_screen_set_widget_visibility(c: &mut Cpu, visible: u64) -> crate::call::Flow {
    let frame = Frame::open(c, 0x40);
    frame.save(c, S1, 0x20);
    c.g[S1][0] = c.g[A0][0];
    frame.save(c, S0, 0x30);
    frame.save(c, S2, 0x10);
    frame.save_ra(c, 0);
    c.g[S0][0] = visible;
    c.g[A0][0] = 0x004a_2090;
    c.g[S0][0] ^= 1;
    call_ptr(c, table::STR_HASH, 0x001f_e674)?;
    c.g[A0][0] = lw_4(c, S1, 0x40);
    c.g[A1][0] = c.g[V0][0];
    call_ptr(c, table::UI_SCREEN_FIND_OBJECT, 0x001f_e680)?;
    c.g[A0][0] = 0x004a_2568;
    c.g[S2][0] = c.g[V0][0];
    call_ptr(c, table::STR_HASH, 0x001f_e690)?;
    c.g[A0][0] = lw_4(c, S1, 0x40);
    c.g[A1][0] = c.g[V0][0];
    call_ptr(c, table::UI_SCREEN_FIND_OBJECT, 0x001f_e69c)?;
    c.g[V1][0] = Addr(c.g[V0][0] as u32).off(8).lw(c);
    c.g[A1][0] = c.g[S0][0];
    c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x48).lh(c);
    c.g[A2][0] = lw_4(c, V1, 0x4c);
    let target = c.g[A2][0] as u32;
    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, 0x001f_e6b4)?;
    sw_2(c, S1, 0x224, c.g[S0][0]);
    c.g[A1][0] = c.g[S0][0];
    c.g[V0][0] = Addr(c.g[S2][0] as u32).off(8).lw(c);
    c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x48).lh(c);
    c.g[V1][0] = lw_4(c, V0, 0x4c);
    let target = c.g[V1][0] as u32;
    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, 0x001f_e6d0)?;
    frame.restore(c, S0, 0x30);
    frame.restore(c, S1, 0x20);
    frame.restore(c, S2, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------- OVScreenProfileSavePDA_ResetSlotList

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use crate::difftest::fakes::FAKE;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // ------------------------------------------------------------------
    // Front end / profile save.

    use crate::difftest::elf_image;
    use crate::difftest::fakes::machine_rt;

    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    /// `__sti__all_in_one_fe_cpp(a0, a1)`: the front end's static initialiser.
    /// With `a1 == 0xffff` and `a0 != 0` it builds the overlay constant tables
    /// (float vectors, hashes, records); otherwise it returns at once.
    pub(crate) fn oc995_sti_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine_rt(c, seed, 0x2_127e8, 0);
        elf_image(c);
        let (a0, a1) = match seed % 4 {
            0 => (0, 0xffff),
            1 => (1, 0x1234),
            _ => (1 + r.next_u32() % 5, 0xffff),
        };
        c.g[A0][0] = sx(a0);
        c.g[A1][0] = a1 as u64;
        c.pc = 0x0021_27e8;
    }

    #[test]
    fn c_ov_state_overlay_static_init_destroy_covers_paths() {
        let mut costs = std::collections::BTreeSet::new();
        for seed in 0..8 {
            let mut c = fresh();
            oc995_sti_setup(&mut c, seed);
            run_generated(&mut c, ee::s05::f_002127e8__generated);
            costs.insert(c.cycles);
        }
        assert!(costs.len() >= 3, "only {} paths: {costs:?}", costs.len());
    }

    use std::ptr::addr_of_mut;

    /// Gate word of this module's callee fakes (the machine's RAM, never
    /// `DATA+0x100000`).
    pub(crate) const OC1021_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC1021_MAGIC: u32 = 0x1021_c0de;

    /// Per-callee result mailbox: 0 keeps the fake's own result, 1 returns 0,
    /// anything else is returned as it is.
    pub(crate) const OC1021_MAIL: u32 = DATA + 0x20_0100;

    pub(crate) const OC1021_ZERO: u32 = 1;

    // Fixture layout.
    /// The state (`this`, a0).
    pub(crate) const OC1021_SELF: u32 = DATA + 0x1000;

    /// The MC manager returned by `MCManager_Get`.
    pub(crate) const OC1021_MC: u32 = DATA + 0x2000;

    pub(crate) const OC1021_WORLD: u32 = DATA + 0x3000;

    pub(crate) const OC1021_WOBJ: u32 = DATA + 0x3100;

    pub(crate) const OC1021_WOBJ2: u32 = DATA + 0x3200;

    pub(crate) const OC1021_A2OBJ: u32 = DATA + 0x3400;

    pub(crate) const OC1021_A2VT: u32 = DATA + 0x3500;

    pub(crate) const OC1021_WV: u32 = DATA + 0x3600;

    /// The widget event (a1).
    pub(crate) const OC1021_EV: u32 = DATA + 0x3800;

    pub(crate) const OC1021_CHAIN: u32 = DATA + 0x3900;

    pub(crate) const OC1021_CHAIN2: u32 = DATA + 0x3a00;

    /// Objects the faked constructor and allocator return.
    pub(crate) const OC1021_KEYBOARD: u32 = DATA + 0x5000;

    pub(crate) const OC1021_ALLOC: u32 = DATA + 0x5800;

    /// A real leaf that returns 0.
    pub(crate) const OC1021_LEAF0: u32 = 0x0014_06c0;

    /// Every direct callee: index, address.
    pub(crate) const OC1021_CALLEES: [u32; 21] = [
        0x002c_2540,
        0x0014_dc80,
        0x0014_dd58,
        0x0041_6810,
        0x0014_7138,
        0x002c_2580,
        0x0041_7828,
        0x0023_cae8,
        0x001c_b030,
        0x0031_7d70,
        0x001c_d088,
        0x001c_e3c8,
        0x001c_e408,
        0x001c_d0b0,
        0x001c_cf70,
        0x0014_7170,
        0x001c_b418,
        0x0039_f290,
        0x0023_d570,
        0x0031_7670,
        0x0022_7f80,
    ];

    pub(crate) const OC1021_IDX_STRLEN: u32 = 3;

    pub(crate) const OC1021_IDX_CTOR: u32 = 8;

    pub(crate) const OC1021_IDX_ALLOC: u32 = 9;

    pub(crate) const OC1021_IDX_MCGET: u32 = 20;

    pub(crate) fn oc1021_apply_mail(c: &mut Cpu, idx: u32) {
        match c.bus.read32(OC1021_MAIL + 4 * idx) {
            0 => {}
            OC1021_ZERO => c.g[V0][0] = 0,
            m => c.g[V0][0] = sx(m),
        }
    }

    /// Gated fakes in the override slots of the direct callees: each logs its
    /// call like `fakes::fake`, then answers from its mailbox; gate off, the
    /// slot runs the body it held.
    macro_rules! oc1021_gated {
        ($($fake:ident => $idx:literal, $slot:path, $generated:path;)*) => {
            $(
                pub(crate) fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1021_CTRL) != OC1021_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $generated);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, OC1021_CALLEES[$idx], ra);
                    if c.pc == ra {
                        oc1021_apply_mail(c, $idx);
                    }
                }
            )*

            pub(crate) fn oc1021_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake)); )*
            }
        };
    }

    oc1021_gated! {
        oc1021_fake_2c2540 => 0, ee::s08::OVERRIDE_002C2540, ee::s08::f_002c2540__generated;
        oc1021_fake_14dc80 => 1, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated;
        oc1021_fake_14dd58 => 2, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated;
        oc1021_fake_416810 => 3, ee::s15::OVERRIDE_00416810, ee::s15::f_00416810__generated;
        oc1021_fake_147138 => 4, ee::s01::OVERRIDE_00147138, ee::s01::f_00147138__generated;
        oc1021_fake_2c2580 => 5, ee::s08::OVERRIDE_002C2580, ee::s08::f_002c2580__generated;
        oc1021_fake_417828 => 6, ee::s15::OVERRIDE_00417828, ee::s15::f_00417828__generated;
        oc1021_fake_23cae8 => 7, ee::s06::OVERRIDE_0023CAE8, ee::s06::f_0023cae8__generated;
        oc1021_fake_1cb030 => 8, ee::s04::OVERRIDE_001CB030, ee::s04::f_001cb030__generated;
        oc1021_fake_317d70 => 9, ee::s10::OVERRIDE_00317D70, ee::s10::f_00317d70__generated;
        oc1021_fake_1cd088 => 10, ee::s04::OVERRIDE_001CD088, ee::s04::f_001cd088__generated;
        oc1021_fake_1ce3c8 => 11, ee::s04::OVERRIDE_001CE3C8, ee::s04::f_001ce3c8__generated;
        oc1021_fake_1ce408 => 12, ee::s04::OVERRIDE_001CE408, ee::s04::f_001ce408__generated;
        oc1021_fake_1cd0b0 => 13, ee::s04::OVERRIDE_001CD0B0, ee::s04::f_001cd0b0__generated;
        oc1021_fake_1ccf70 => 14, ee::s04::OVERRIDE_001CCF70, ee::s04::f_001ccf70__generated;
        oc1021_fake_147170 => 15, ee::s01::OVERRIDE_00147170, ee::s01::f_00147170__generated;
        oc1021_fake_1cb418 => 16, ee::s04::OVERRIDE_001CB418, ee::s04::f_001cb418__generated;
        oc1021_fake_39f290 => 17, ee::s13::OVERRIDE_0039F290, ee::s13::f_0039f290__generated;
        oc1021_fake_23d570 => 18, ee::s06::OVERRIDE_0023D570, ee::s06::f_0023d570__generated;
        oc1021_fake_317670 => 19, ee::s10::OVERRIDE_00317670, ee::s10::f_00317670__generated;
        oc1021_fake_227f80 => 20, ee::s05::OVERRIDE_00227F80, ee::s05::f_00227f80__generated;
    }

    pub(crate) fn oc1021_w(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    /// `OVScreenProfileSavePDA_OnWidgetAction(this, event, action)`: the PDA
    /// profile-save screen's widget handler. `action - 5` (0..9) picks one of
    /// five arms through the jump table (name edit, keyboard popup, MC result
    /// polling), anything else does nothing. The seed varies the action (also
    /// out of range), the state machine fields (`+0x1a8`, `+0x1c0`, `+0x214`),
    /// whether the keyboard popup exists, and what the memory-card manager's
    /// vtable calls and `strlen` answer.
    pub(crate) fn oc1021_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine_rt(c, seed, 0x211bc8, 16);
        elf_image(c);
        oc1021_install_fakes();
        c.bus.write32(OC1021_CTRL, OC1021_MAGIC);
        c.pc = 0x0021_1bc8;
        let gp = GAME_GP;
        let pick =
            |r: &mut crate::difftest::Rng, set: &[u32]| set[(r.next_u32() as usize) % set.len()];

        // Action 3..=16: the ten table entries and both out-of-range sides.
        let action = 3 + seed % 14;
        let event = if r.next_u32() % 5 == 0 { 0 } else { OC1021_EV };
        oc1021_w(c, gp - 0x848, OC1021_WORLD);
        oc1021_w(c, OC1021_WORLD + 0x8c, OC1021_WOBJ);
        oc1021_w(c, OC1021_WOBJ + 4, OC1021_WOBJ2);
        c.bus.write16(OC1021_WOBJ2 + 0x20, 0);
        oc1021_w(c, OC1021_WOBJ2 + 0x24, FAKE + 0x10);

        let this = OC1021_SELF;
        oc1021_w(c, this + 0x10, DATA + 0x6000);
        c.bus.write8(this + 0x15, r.next_u32() as u8);
        oc1021_w(c, this + 0x19c, r.next_u32());
        oc1021_w(c, this + 0x1a0, r.next_u32());
        let keyboard = if r.next_u32() % 2 == 0 {
            0
        } else {
            OC1021_KEYBOARD
        };
        oc1021_w(c, this + 0x1a4, keyboard);
        oc1021_w(c, this + 0x1a8, pick(&mut r, &[0, 1, 1, 2]));
        oc1021_w(c, this + 0x1c0, pick(&mut r, &[0, 1, 1, 2, 3, 6, 6]));
        oc1021_w(c, this + 0x1c4, r.next_u32());
        oc1021_w(c, this + 0x1cc, r.next_u32() % 16);
        oc1021_w(c, this + 0x1dc, r.next_u32());
        oc1021_w(c, this + 0x214, pick(&mut r, &[3, 3, 0]));
        oc1021_w(c, this + 0x40, OC1021_CHAIN);
        oc1021_w(c, OC1021_CHAIN + 0xd0, OC1021_CHAIN2);
        oc1021_w(c, OC1021_KEYBOARD + 0x58, 0);

        // The memory-card manager and the objects its vtable calls reach.
        oc1021_w(c, OC1021_MC + 0x434, OC1021_A2OBJ);
        oc1021_w(c, OC1021_MC + 0x428, r.next_u32());
        oc1021_w(c, OC1021_MC + 0x748, OC1021_WV);
        oc1021_w(c, OC1021_WV + 0xc, FAKE + 0x20);
        oc1021_w(c, OC1021_A2OBJ, OC1021_A2VT);
        oc1021_w(c, OC1021_EV + 0x18, r.next_u32() % 4);
        for off in [0x1b4, 0x21c] {
            let f = if r.next_u32() % 2 == 0 {
                OC1021_LEAF0
            } else {
                FAKE + 0x30
            };
            oc1021_w(c, OC1021_A2VT + off, f);
        }

        // Callee answers.
        let mail = |c: &mut Cpu, idx: u32, v: u32| oc1021_w(c, OC1021_MAIL + 4 * idx, v);
        mail(c, OC1021_IDX_MCGET, OC1021_MC);
        mail(c, OC1021_IDX_ALLOC, OC1021_ALLOC);
        mail(c, OC1021_IDX_CTOR, OC1021_KEYBOARD);
        mail(
            c,
            OC1021_IDX_STRLEN,
            if r.next_u32() % 2 == 0 {
                OC1021_ZERO
            } else {
                5
            },
        );

        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(event);
        c.g[A2][0] = sx(action);
    }

    /// The fixture reaches many distinct paths (total cycle costs of the
    /// generated body over the seeds).
    #[test]
    fn ov_screen_profile_save_pda_on_widget_action_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..420u32 {
            let mut c = fresh();
            oc1021_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s05::f_00211bc8__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 12, "only {} paths: {seen:?}", seen.len());
    }
}
