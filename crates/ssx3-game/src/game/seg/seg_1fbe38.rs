//! `src/seg/seg_1fbe38.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::guest::Addr;
#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;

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

/// `lw dst, off(reg)` (sign-extended).
#[inline]
pub(crate) fn oc417_lw(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    let a = (c.g[reg][0] as u32).wrapping_add(off);
    Addr(a).lw(c)
}

/// `lh dst, off(reg)` (sign-extended).
#[inline]
pub(crate) fn oc417_lh(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    let a = (c.g[reg][0] as u32).wrapping_add(off);
    Addr(a).lh(c)
}

/// `sw zero, off(reg)`.
#[inline]
pub(crate) fn oc417_sw0(c: &mut Cpu, reg: usize, off: u32) {
    let a = (c.g[reg][0] as u32).wrapping_add(off);
    Addr(a).sw(c, 0);
}

/// `addu` of two registers' low words, sign-extended.
#[inline]
pub(crate) fn oc417_add(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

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

    /// Control block of the gated fakes: the gate word, the call counter, the
    /// call index that unwinds, forced results (`+0x10 + 4 * id`), forced
    /// `f0` results (`+0x80 + 4 * id`) and the call log (`+0x100`).
    pub(crate) const OC417_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC417_MAGIC: u32 = 0x0c41_7a17;

    /// A gated fake callee: records its arguments, returns the forced result
    /// of its id, and unwinds at the chosen call index.
    pub(crate) fn oc417_fake(c: &mut Cpu, id: u32) {
        let n = c.bus.read32(OC417_CTRL + 4);
        c.bus.write32(OC417_CTRL + 4, n.wrapping_add(1));
        let p = OC417_CTRL + 0x100 + (n & 0x3f) * 0x40;
        c.bus.write32(p, id);
        c.bus.write32(p + 4, c.pc);
        for i in 0..4usize {
            let v = c.g[A0 + i][0];
            c.bus.write64(p + 8 + 8 * i as u32, v);
        }
        let (f12, f13) = (c.f[12], c.f[13]);
        c.bus.write32(p + 0x28, f12);
        c.bus.write32(p + 0x2c, f13);
        let (ra, spv, cyc) = (
            c.g[RA][0] as u32,
            c.g[ssx3_ee_rt::cpu::reg::SP][0] as u32,
            c.cycles,
        );
        c.bus.write32(p + 0x30, ra);
        c.bus.write32(p + 0x34, spv);
        c.bus.write64(p + 0x38, cyc);
        let forced = c.bus.read32(OC417_CTRL + 0x10 + 4 * id);
        c.g[V0][0] = sx(forced);
        c.g[V1][0] = 0x5151_0000 + n as u64;
        c.f[0] = c.bus.read32(OC417_CTRL + 0x80 + 4 * id);
        c.cycles += 5;
        if n == c.bus.read32(OC417_CTRL + 8) {
            c.pc = 0xdead_0000 | n << 4;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    macro_rules! oc417_gated {
        ($name:ident, $prev:ident, $id:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC417_CTRL) == OC417_MAGIC {
                    return oc417_fake(c, $id);
                }
                fakes::fall_back(c, &$prev, $gen)
            }
        };
    }

    // Fake ids (index into the forced-result table).
    pub(crate) const FK_BE_INSTANCE: u32 = 0;

    pub(crate) const FK_BE_INTERFACE: u32 = 1;

    pub(crate) const FK_READ_U32: u32 = 2;

    pub(crate) const FK_NEW_NAMED: u32 = 3;

    pub(crate) const FK_BOLT_COUNT: u32 = 4;

    pub(crate) const FK_BOLTS: u32 = 5;

    pub(crate) const FK_HEAP_FREE: u32 = 6;

    pub(crate) const FK_QUEUE_SECTION: u32 = 7;

    pub(crate) const FK_ADD_MAGNET: u32 = 8;

    pub(crate) const FK_LUNO_DTOR: u32 = 9;

    pub(crate) const FK_LUNO_ASSIGN: u32 = 10;

    pub(crate) const FK_MEM_ALLOC: u32 = 11;

    pub(crate) const FK_BE_TABLE: u32 = 12;

    pub(crate) const FK_BE_DB_ENTRY: u32 = 13;

    pub(crate) const FK_GET_CHARACTER: u32 = 14;

    pub(crate) const FK_SET_SUB_STATE: u32 = 15;

    pub(crate) const FK_SET_MAIN_STATE: u32 = 16;

    pub(crate) const FK_RESET_FX: u32 = 17;

    pub(crate) const FK_BOOST_INPUT: u32 = 18;

    pub(crate) const FK_BUILD_MATRIX: u32 = 19;

    pub(crate) const FK_QUAT_EULER: u32 = 20;

    pub(crate) const FK_ANIM_LAYER_A: u32 = 21;

    pub(crate) const FK_ANIM_LAYER_B: u32 = 22;

    pub(crate) const FK_ANIM_RESET: u32 = 23;

    pub(crate) const FK_ANIM_PLAY: u32 = 24;

    pub(crate) const FK_SINCOS: u32 = 25;

    oc417_gated!(
        fake_be_instance,
        PREV_BE_INSTANCE,
        FK_BE_INSTANCE,
        ee::s01::f_0014dc80__generated
    );

    oc417_gated!(
        fake_be_interface,
        PREV_BE_INTERFACE,
        FK_BE_INTERFACE,
        ee::s01::f_0014dd58__generated
    );

    oc417_gated!(
        fake_read_u32,
        PREV_READ_U32,
        FK_READ_U32,
        ee::s09::f_002d2510__generated
    );

    oc417_gated!(
        fake_new_named,
        PREV_NEW_NAMED,
        FK_NEW_NAMED,
        ee::s10::f_00317e30__generated
    );

    oc417_gated!(
        fake_bolt_count,
        PREV_BOLT_COUNT,
        FK_BOLT_COUNT,
        ee::s01::f_0014d988__generated
    );

    oc417_gated!(
        fake_bolts,
        PREV_BOLTS,
        FK_BOLTS,
        ee::s01::f_0014d998__generated
    );

    oc417_gated!(
        fake_heap_free,
        PREV_HEAP_FREE,
        FK_HEAP_FREE,
        ee::s07::f_002723a8__generated
    );

    oc417_gated!(
        fake_queue_section,
        PREV_QUEUE_SECTION,
        FK_QUEUE_SECTION,
        ee::s05::f_0022e298__generated
    );

    oc417_gated!(
        fake_add_magnet,
        PREV_ADD_MAGNET,
        FK_ADD_MAGNET,
        ee::s11::f_003559f8__generated
    );

    oc417_gated!(
        fake_luno_dtor,
        PREV_LUNO_DTOR,
        FK_LUNO_DTOR,
        ee::s05::f_00224df0__generated
    );

    oc417_gated!(
        fake_luno_assign,
        PREV_LUNO_ASSIGN,
        FK_LUNO_ASSIGN,
        ee::s05::f_00225068__generated
    );

    oc417_gated!(
        fake_mem_alloc,
        PREV_MEM_ALLOC,
        FK_MEM_ALLOC,
        ee::s10::f_00317d70__generated
    );

    oc417_gated!(
        fake_be_table,
        PREV_BE_TABLE,
        FK_BE_TABLE,
        ee::s01::f_0014bdb8__generated
    );

    oc417_gated!(
        fake_be_db_entry,
        PREV_BE_DB_ENTRY,
        FK_BE_DB_ENTRY,
        ee::s01::f_0014ad50__generated
    );

    oc417_gated!(
        fake_get_character,
        PREV_GET_CHARACTER,
        FK_GET_CHARACTER,
        ee::s00::f_00123128__generated
    );

    oc417_gated!(
        fake_set_sub_state,
        PREV_SET_SUB_STATE,
        FK_SET_SUB_STATE,
        ee::s00::f_0011fec8__generated
    );

    oc417_gated!(
        fake_set_main_state,
        PREV_SET_MAIN_STATE,
        FK_SET_MAIN_STATE,
        ee::s00::f_0011fe78__generated
    );

    oc417_gated!(
        fake_reset_fx,
        PREV_RESET_FX,
        FK_RESET_FX,
        ee::s00::f_00111890__generated
    );

    oc417_gated!(
        fake_boost_input,
        PREV_BOOST_INPUT,
        FK_BOOST_INPUT,
        ee::s00::f_00114130__generated
    );

    oc417_gated!(
        fake_build_matrix,
        PREV_BUILD_MATRIX,
        FK_BUILD_MATRIX,
        ee::s00::f_0011e098__generated
    );

    oc417_gated!(
        fake_quat_euler,
        PREV_QUAT_EULER,
        FK_QUAT_EULER,
        ee::s00::f_001241c0__generated
    );

    oc417_gated!(
        fake_anim_layer_a,
        PREV_ANIM_LAYER_A,
        FK_ANIM_LAYER_A,
        ee::s10::f_0030e9e0__generated
    );

    oc417_gated!(
        fake_anim_layer_b,
        PREV_ANIM_LAYER_B,
        FK_ANIM_LAYER_B,
        ee::s10::f_0030ea80__generated
    );

    oc417_gated!(
        fake_anim_reset,
        PREV_ANIM_RESET,
        FK_ANIM_RESET,
        ee::s10::f_00311a50__generated
    );

    oc417_gated!(
        fake_anim_play,
        PREV_ANIM_PLAY,
        FK_ANIM_PLAY,
        ee::s10::f_003128e8__generated
    );

    oc417_gated!(
        fake_sincos,
        PREV_SINCOS,
        FK_SINCOS,
        ee::s10::f_0031be50__generated
    );

    /// Put every fake of this module in its override slot (once per
    /// process; with the gate word clear they run what the slot held).
    pub(crate) fn oc417_hook_fakes() {
        use std::ptr::addr_of_mut;
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu), &AtomicUsize); 26] = [
            (
                addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
                fake_be_instance,
                &PREV_BE_INSTANCE,
            ),
            (
                addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
                fake_be_interface,
                &PREV_BE_INTERFACE,
            ),
            (
                addr_of_mut!(ee::s09::OVERRIDE_002D2510),
                fake_read_u32,
                &PREV_READ_U32,
            ),
            (
                addr_of_mut!(ee::s10::OVERRIDE_00317E30),
                fake_new_named,
                &PREV_NEW_NAMED,
            ),
            (
                addr_of_mut!(ee::s01::OVERRIDE_0014D988),
                fake_bolt_count,
                &PREV_BOLT_COUNT,
            ),
            (
                addr_of_mut!(ee::s01::OVERRIDE_0014D998),
                fake_bolts,
                &PREV_BOLTS,
            ),
            (
                addr_of_mut!(ee::s07::OVERRIDE_002723A8),
                fake_heap_free,
                &PREV_HEAP_FREE,
            ),
            (
                addr_of_mut!(ee::s05::OVERRIDE_0022E298),
                fake_queue_section,
                &PREV_QUEUE_SECTION,
            ),
            (
                addr_of_mut!(ee::s11::OVERRIDE_003559F8),
                fake_add_magnet,
                &PREV_ADD_MAGNET,
            ),
            (
                addr_of_mut!(ee::s05::OVERRIDE_00224DF0),
                fake_luno_dtor,
                &PREV_LUNO_DTOR,
            ),
            (
                addr_of_mut!(ee::s05::OVERRIDE_00225068),
                fake_luno_assign,
                &PREV_LUNO_ASSIGN,
            ),
            (
                addr_of_mut!(ee::s10::OVERRIDE_00317D70),
                fake_mem_alloc,
                &PREV_MEM_ALLOC,
            ),
            (
                addr_of_mut!(ee::s01::OVERRIDE_0014BDB8),
                fake_be_table,
                &PREV_BE_TABLE,
            ),
            (
                addr_of_mut!(ee::s01::OVERRIDE_0014AD50),
                fake_be_db_entry,
                &PREV_BE_DB_ENTRY,
            ),
            (
                addr_of_mut!(ee::s00::OVERRIDE_00123128),
                fake_get_character,
                &PREV_GET_CHARACTER,
            ),
            (
                addr_of_mut!(ee::s00::OVERRIDE_0011FEC8),
                fake_set_sub_state,
                &PREV_SET_SUB_STATE,
            ),
            (
                addr_of_mut!(ee::s00::OVERRIDE_0011FE78),
                fake_set_main_state,
                &PREV_SET_MAIN_STATE,
            ),
            (
                addr_of_mut!(ee::s00::OVERRIDE_00111890),
                fake_reset_fx,
                &PREV_RESET_FX,
            ),
            (
                addr_of_mut!(ee::s00::OVERRIDE_00114130),
                fake_boost_input,
                &PREV_BOOST_INPUT,
            ),
            (
                addr_of_mut!(ee::s00::OVERRIDE_0011E098),
                fake_build_matrix,
                &PREV_BUILD_MATRIX,
            ),
            (
                addr_of_mut!(ee::s00::OVERRIDE_001241C0),
                fake_quat_euler,
                &PREV_QUAT_EULER,
            ),
            (
                addr_of_mut!(ee::s10::OVERRIDE_0030E9E0),
                fake_anim_layer_a,
                &PREV_ANIM_LAYER_A,
            ),
            (
                addr_of_mut!(ee::s10::OVERRIDE_0030EA80),
                fake_anim_layer_b,
                &PREV_ANIM_LAYER_B,
            ),
            (
                addr_of_mut!(ee::s10::OVERRIDE_00311A50),
                fake_anim_reset,
                &PREV_ANIM_RESET,
            ),
            (
                addr_of_mut!(ee::s10::OVERRIDE_003128E8),
                fake_anim_play,
                &PREV_ANIM_PLAY,
            ),
            (
                addr_of_mut!(ee::s10::OVERRIDE_0031BE50),
                fake_sincos,
                &PREV_SINCOS,
            ),
        ];
        for (slot, fake, prev) in slots {
            fakes::hook(slot, fake, prev);
        }
    }

    /// Scrambled machine with a game gp, the fakes' gate open and (one seed
    /// in three, if `calls > 0`) a gated fake call that unwinds. The
    /// generic fakes (`fakes::machine`) take the vtable calls; their own
    /// unwinding is chosen with the same `calls`.
    pub(crate) fn oc417_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc417_hook_fakes();
        let mut r = machine(c, seed, salt, calls);
        c.bus.write32(OC417_CTRL, OC417_MAGIC);
        let unwind = if calls > 0 && seed % 3 == 1 {
            r.next_u32() % calls
        } else {
            u32::MAX
        };
        c.bus.write32(OC417_CTRL + 8, unwind);
        for id in 0..32 {
            c.bus.write32(OC417_CTRL + 0x10 + 4 * id, 0);
        }
        r
    }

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
