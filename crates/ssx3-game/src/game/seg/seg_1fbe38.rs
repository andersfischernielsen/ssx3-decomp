//! `src/seg/seg_1fbe38.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;

#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// WorldObjFactory_DeadNode (0x2fc2c0)

// ---------------------------------------------------------------------------
// 0x002fae38 WorldObjFactory_AttachModifier

// ---------------------------------------------------------------------------
// WorldObjFactory_Hide (0x2ffb50)

// ---------------------------------------------------------------------------
// WScriptFn_ObjectExists (0x303130)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 0x003061b0 WScriptFn_GetProgressFlagBit

// ---------------------------------------------------------------------------
// 0x003012f0 WScriptFn_MissionCommand

// ---------------------------------------------------------------------------
// 0x002fcff0 WorldObjFactory_MeshAnim

// ---------------------------------------------------------------------------
// World object factory.

// ---------------------------------------------------------------------------
// WScriptFn_AddHaloModifier (0x3057c0)

// ---------------------------------------------------------------------------
// WScriptFn_AddRailModifier (0x2ff1c8)

// ---------------------------------------------------------------------------
// WorldObjFactory_ParticleNode (0x2fd420, worldobjfactory.cpp)

// ---------------------------------------------------------------------------
// WScriptFn_GetObjectSlot30 (0x301680)

// ---------------------------------------------------------------------------
// WScriptFn_CreateFlag (0x002fc9c8)

// ---------------------------------------------------------------------------
// Small register-relative accessors (`lw off(reg)` and friends). They read the
// base register themselves, so the call never borrows `c` twice.

// ---------------------------------------------------------------------------
// WScriptFn_EventTypeMatches (0x303df8)

// ---------------------------------------------------------------------------
// WScriptFn_MultiParticleControl (0x306cb0) and WScriptFn_AddMagnetModifier
// (0x305478): the same world-script argument decoding.

// ---------------------------------------------------------------------------
// Shared pieces of the WScriptFn_* argument decoders.

// ---------------------------------------------------------------------------
// WScriptFn_RandRange.

// ---------------------------------------------------------------------------
// WScriptFn_StopObjectLoop.

// ---------------------------------------------------------------------------
// WScriptFn_AddParentModifierRev.

// ---------------------------------------------------------------------------
// Shared tail of the two factories below (same shape as the counter-style
// factories, but each has its own constants and constructor call).

// ---------------------------------------------------------------------------
// 0x002fc5d8 WorldObjFactory_DeadFade

// ---------------------------------------------------------------------------
// 0x002fcdc8 WorldObjFactory_FlexBridge

#[cfg(test)]
pub(crate) mod tests {

    use super::*;

    use crate::difftest::DATA;

    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::GAME_GP;

    use std::sync::atomic::AtomicUsize;

    // -- WScriptFn_AddHaloModifier / AddRailModifier ----------------------

    use crate::difftest::fakes;

    // Fake ids (index into the forced-result table).

    // ----------------------------------------------------------------------
    // WScriptFn_EventTypeMatches

    // ----------------------------------------------------------------------
    // WScriptFn_MultiParticleControl / WScriptFn_AddMagnetModifier

    // ------------------------------------------------------ WScriptFn_RandRange

    // ----------------------------------------- the WScriptFn_* decoder fixture

    // ------------------------------------------------ WScriptFn_StopObjectLoop

    // -------------------------------------------- WScriptFn_AddParentModifierRev

    use crate::game::ui::uistate::tests as hide;
    use std::ptr::addr_of_mut;

    // Fixture objects, all in DATA+0x200000 and up (clear of the fake log).

    // Fixture objects, all in DATA+0x200000 and up (clear of the fake log).

    // Fixture objects, in DATA+0x200000 and up (clear of the fake log).

    // Fixture objects, in DATA+0x200000 and up (clear of the fake log).

    /// `UIState_HideObject(state, name)`: walks the state's object list for the
    /// first screen object whose hash name matches and calls its virtual
    /// `hide` (slot `+0x4c`, this adjusted by the `lh` at `+0x48`). Paths:
    /// empty list, a matching node, a node without a screen (list end).
    #[test]
    fn ui_state_hide_object_matches() {
        check(
            ee::s13::f_0039e8b8__generated,
            crate::game::ui::uistate::ui_state_hide_object,
            hide::SEEDS,
            &|c, seed| {
                machine(c, seed, 0x39e8, 0);
                c.pc = 0x0039_e8b8;
                hide::env(c);
                let this = DATA + 0x400;
                let name = DATA + 0x800;
                hide::cstr(c, name, "OBJ_HELLO");
                let list = this + 0x24;
                let sentinel = DATA + 0x1000;
                let node = DATA + 0x1100;
                hide::w32(c, sentinel + 4, sentinel);
                match seed % 3 {
                    0 => {
                        hide::w32(c, list + 4, sentinel);
                    }
                    1 => {
                        let obj = DATA + 0x1200;
                        let vt = DATA + 0x1300;
                        hide::w32(c, node, sentinel);
                        hide::w32(c, node + 4, sentinel);
                        hide::w32(c, list + 4, node);
                        hide::w32(c, node + 0x38, DATA + 0x1400);
                        hide::w32(c, node + 0x3c, 1);
                        hide::w32(c, DATA + 0x1400, obj);
                        let hv = hide::hash(c, name);
                        hide::w32(c, obj + 0x38, hv);
                        hide::w32(c, obj + 8, vt);
                        hide::slot(c, vt, 0x48, hide::EMPTY);
                    }
                    _ => {
                        hide::w32(c, node, sentinel);
                        hide::w32(c, node + 4, sentinel);
                        hide::w32(c, list + 4, node);
                        hide::w32(c, node + 0x3c, 0);
                    }
                }
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(name);
            },
        );
    }

    use crate::difftest::elf_image;

    use crate::difftest::fakes::fake;
    use crate::difftest::fakes::fall_back;

    /// Gate word of this module's fakes (own address and magic in the machine's
    /// RAM: other tests' machines run the real bodies).
    pub(crate) const OC1476_CTRL: u32 = DATA + 0xf_0000;

    pub(crate) const OC1476_MAGIC: u32 = 0x1476_f00d;

    /// Fixture objects, clear of the allocator pools, the arena and the call log.
    pub(crate) const OC1476_BASE: u32 = DATA + 0x9_0000;

    /// The static particle-type record the function copies into its new object.
    pub(crate) const OC1476_STATIC: u32 = 0x004b_8858;

    macro_rules! oc1476_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1476_CTRL) != OC1476_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            fn oc1476_hook() {
                $( fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    oc1476_fakes! {
        oc1476_fake_add_modifier, 0x0035_5cb0, ee::s11::OVERRIDE_00355CB0, ee::s11::f_00355cb0__generated;
        oc1476_fake_particle_ctor, 0x0035_78a8, ee::s11::OVERRIDE_003578A8, ee::s11::f_003578a8__generated;
    }

    /// A fixture for `WorldObjFactory_AddParticleData`: the static-init flag, the
    /// type lookup (direct or through the index chain, or an empty entry), the
    /// object with or without a source, the two virtual probes (the first one
    /// may answer 0), the viewer-distance loops over the world's two object
    /// lists, and the entry table. The seed's hash picks each choice.
    pub(crate) fn oc1476_setup(c: &mut Cpu, seed: u32) -> crate::difftest::Rng {
        oc1476_hook();
        let mut r = fakes::machine_rt(c, seed, 0x1476, 8);
        elf_image(c);
        c.bus.write32(OC1476_CTRL, OC1476_MAGIC);
        let h = fakes::mix(seed as u64 ^ 0x1476_0000);
        let bit = |n: u32| (h >> n) & 1 != 0;
        let gp = GAME_GP;
        let b = OC1476_BASE;
        c.bus.write32(gp + 0x2538, bit(0) as u32);
        // Type lookup.
        let obj4 = b + 0x1000;
        let s2obj = b + 0x2000;
        let vt = b + 0x3000;
        let (p16, root, tab, ent, subt, g) = (
            b + 0x6000,
            b + 0x6100,
            b + 0x6200,
            b + 0x6300,
            b + 0x6400,
            b + 0x6500,
        );
        let a2val: u32 = if bit(1) { 0xffff_ffff } else { 0x201 };
        c.bus.write32(OC1476_STATIC + 0xd8, a2val);
        c.bus.write32(gp + 0x16c8, p16);
        c.bus.write32(p16, root);
        c.bus.write32(root + 8, tab);
        c.bus.write32(tab + 4, if bit(2) { 0 } else { ent });
        c.bus.write32(ent + 0x1c, subt);
        c.bus.write32(subt + 8, (obj4 >> 2) << 8);
        c.bus.write32(gp + 0xce8, g);
        c.bus.write32(g + 0x290, obj4);
        // The type object and its source.
        c.bus.write32(obj4 + 0xc, if bit(3) { 0 } else { s2obj });
        for i in 0..4 {
            let q = r.f32(50.0);
            c.bus.write32(obj4 + 0x40 + 4 * i, q);
        }
        c.bus.write32(s2obj + 0xc, vt);
        c.bus.write16(vt + 0x80, 0);
        c.bus.write32(
            vt + 0x84,
            if bit(4) {
                0x0014_06c0
            } else {
                fakes::FAKE + 0x10
            },
        );
        c.bus.write16(vt + 0xc0, 0);
        c.bus.write32(vt + 0xc4, fakes::FAKE + 0x20);
        // The renderer flag object and the world's object lists.
        let o = b + 0x4000;
        c.bus.write32(gp.wrapping_sub(0x84c), o);
        c.bus.write32(o + 0x550, if bit(5) { 2 } else { 0 });
        let world = b + 0x5000;
        let (wa, wb, fobj, xobj) = (b + 0x5100, b + 0x5200, b + 0x5800, b + 0x5900);
        c.bus.write32(gp.wrapping_sub(0x848), world);
        c.bus.write32(world + 0x84, wa);
        c.bus.write32(wa + 0xc, wb);
        c.bus.write32(wb + 0x7c, ((h >> 8) % 4) as u32);
        c.bus.write32(wb + 0x88, ((h >> 10) % 4) as u32);
        // Three entries per list at most: slot 3 of the second list (wb+0x7c) is the first count.
        for i in 0..3u32 {
            c.bus.write32(wb + 0x40 + 4 * i, b + 0x5400 + 0x40 * i);
            c.bus.write32(wb + 0x70 + 4 * i, b + 0x5600 + 0x40 * i);
            c.bus.write32(b + 0x5400 + 0x40 * i + 0x18, fobj);
            c.bus.write32(b + 0x5600 + 0x40 * i + 0x18, fobj);
        }
        c.bus.write32(fobj + 0x6c0, xobj);
        c.bus.write16(xobj + 0x28, 0);
        c.bus.write32(xobj + 0x2c, fakes::FAKE + 0x30);
        // The distance thresholds the loops load into f20 (a pool constant per
        // loop): huge ends the loop at once, negative lets it run through.
        let lim = |on: bool| {
            if on {
                1.0e30f32.to_bits()
            } else {
                (-1.0f32).to_bits()
            }
        };
        for (off, on) in [
            (0x337c, bit(6)),
            (0x3378, bit(7)),
            (0x3374, bit(6)),
            (0x3370, bit(7)),
        ] {
            c.bus.write32(gp.wrapping_sub(off), lim(on));
        }
        // The entry table (16-byte entries: slot, value, -, expected table word).
        let count = 1 + ((h >> 12) % 3) as u32;
        let entries = b + 0x7100;
        let tbl = 0x0044_62a0u32;
        let mut idx = [0u32; 3];
        for slot in idx.iter_mut().take(count as usize) {
            *slot = r.next_u32() % 8;
            let tv = [1u32, 2, 5][(r.next_u32() % 3) as usize];
            c.bus.write32(tbl + 4 * *slot, tv);
        }
        for i in 0..count {
            let e = entries + 16 * i;
            let tv = c.bus.read32(tbl + 4 * idx[i as usize]);
            c.bus.write32(e, idx[i as usize]);
            let v = r.next_u32();
            c.bus.write32(e + 4, v);
            c.bus
                .write32(e + 0xc, if r.next_u32() % 2 == 0 { tv } else { tv + 1 });
        }
        c.g[A0][0] = (b + 0x7000) as u64;
        c.g[A1][0] = count as u64;
        c.g[A2][0] = entries as u64;
        c.pc = 0x002f_e840;
        r
    }

    /// The seeds take many distinct paths.
    #[test]
    fn wof_add_particle_data_path_count() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..64 {
            let mut c = crate::difftest::fresh();
            oc1476_setup(&mut c, seed);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s10::f_002fe840__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 8, "only {} distinct paths", seen.len());
    }

    // ------------------------------------------------------------ gated fakes

    /// Control word of this module's gated fakes (in the machine's RAM).
    pub(crate) const OC1567_CTRL: u32 = DATA + 0x3d_0000;

    pub(crate) const OC1567_MAGIC: u32 = 0x0c15_6700;

    /// One forced result word per fake.
    pub(crate) const OC1567_RET: u32 = DATA + 0x3d_0010;

    /// A logging fake when the control word is set, otherwise whatever was
    /// installed before (chained).
    pub(crate) fn oc1567_gated(
        c: &mut Cpu,
        addr: u32,
        ret_idx: u32,
        prev: &AtomicUsize,
        fallback: fn(&mut Cpu),
    ) {
        if c.bus.read32(OC1567_CTRL) == OC1567_MAGIC {
            let ra = c.g[RA][0] as u32;
            fake(c, addr, ra);
            if c.pc == ra {
                c.g[V0][0] = sx(c.bus.read32(OC1567_RET + 4 * ret_idx));
            }
            return;
        }
        fall_back(c, prev, fallback)
    }

    /// Gate word of this module's callee fakes (a unique cell of the machine's
    /// RAM): the fakes answer only when a fixture sets it.
    pub(crate) const OC1601_GATE: u32 = DATA + 0x21_6010;

    pub(crate) const OC1601_MAGIC: u32 = 0x1601_f001;

    /// A gated fake for the real callee at `$addr`: with the gate off it runs
    /// whatever the slot held before, with the gate on it logs the call and
    /// returns (or unwinds) like `fakes::fake_call`.
    macro_rules! oc1601_fake {
        ($name:ident, $gen:path, $addr:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC1601_GATE) != OC1601_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                }
                fakes::fake_call(c, $addr);
            }
        };
    }

    oc1601_fake!(
        oc1601_fake_mem_copy,
        ee::s14::f_003e6574__generated,
        0x003e_6574
    );

    oc1601_fake!(
        oc1601_fake_add_roller,
        ee::s11::f_00355db8__generated,
        0x0035_5db8
    );

    oc1601_fake!(
        oc1601_fake_invoke_exec,
        ee::s10::f_00317328__generated,
        0x0031_7328
    );

    oc1601_fake!(
        oc1601_fake_module_loop,
        ee::s10::f_00316f00__generated,
        0x0031_6f00
    );

    oc1601_fake!(
        oc1601_fake_service_timers,
        ee::s14::f_003e5928__generated,
        0x003e_5928
    );

    oc1601_fake!(
        oc1601_fake_wait_sema,
        ee::s15::f_00423de0__generated,
        0x0042_3de0
    );

    oc1601_fake!(
        oc1601_fake_wakeup,
        ee::s15::f_00423cd0__generated,
        0x0042_3cd0
    );

    oc1601_fake!(
        oc1601_fake_rotate,
        ee::s15::f_00423c50__generated,
        0x0042_3c50
    );

    oc1601_fake!(
        oc1601_fake_suspend,
        ee::s15::f_00423d10__generated,
        0x0042_3d10
    );

    oc1601_fake!(
        oc1601_fake_printf,
        ee::s15::f_00425c28__generated,
        0x0042_5c28
    );

    /// Hook every fake of this module into its callee's slot (once per process).
    pub(crate) fn oc1601_install() {
        macro_rules! hook {
            ($slot:path, $fake:ident) => {
                fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));
            };
        }
        hook!(ee::s14::OVERRIDE_003E6574, oc1601_fake_mem_copy);
        hook!(ee::s11::OVERRIDE_00355DB8, oc1601_fake_add_roller);
        hook!(ee::s10::OVERRIDE_00317328, oc1601_fake_invoke_exec);
        hook!(ee::s10::OVERRIDE_00316F00, oc1601_fake_module_loop);
        hook!(ee::s14::OVERRIDE_003E5928, oc1601_fake_service_timers);
        hook!(ee::s15::OVERRIDE_00423DE0, oc1601_fake_wait_sema);
        hook!(ee::s15::OVERRIDE_00423CD0, oc1601_fake_wakeup);
        hook!(ee::s15::OVERRIDE_00423C50, oc1601_fake_rotate);
        hook!(ee::s15::OVERRIDE_00423D10, oc1601_fake_suspend);
        hook!(ee::s15::OVERRIDE_00425C28, oc1601_fake_printf);
    }

    /// `fakes::machine` with this module's fake gate switched on.
    pub(crate) fn oc1601_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, calls);
        c.bus.write32(OC1601_GATE, OC1601_MAGIC);
        r
    }
}
