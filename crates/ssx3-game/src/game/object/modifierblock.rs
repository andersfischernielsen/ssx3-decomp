//! `src/object/modifierblock.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;

use crate::call::Flow;
use crate::call::Frame;

pub(crate) use crate::game::world::world::oc435_callee;
pub(crate) use crate::game::wscript::wscriptman::p;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Callees (generated shard functions, reached through their override slots).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// World.

// ---------------------------------------------------------------------------
// World camera

// ---------------------------------------------------------------------------
// Assorted constructors.

// ---------------------------------------------------------------------------
// Modifier blocks.

/// `void SkyBox_SetSection(self, int id)` (0x353cf0): set the section id and,
/// when it is valid, look up the model reference's index.
pub fn sky_box_set_section(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        c.g[S1][0] = c.g[A0][0];
        let valid = (c.g[S0][0] as i64) >= 0;
        Addr(p(r32(c, S1), 0x10)).sw(c, c.g[S0][0]);
        let mut one = false;
        if !valid {
            c.cycles += 4;
            call_ptr(c, 0x0035_3d98, 0x00353d18)?;
        } else {
            one = true;
            c.cycles += 11;
            call_ptr(c, 0x002d_1bd8, 0x00353d28)?;
            c.g[A2][0] = Addr(r32(c, V0)).lw(c);
            c.g[V0][0] = 0x58;
            c.g[V1][0] = Addr(r32(c, A2)).lw(c);
            c.mult(0, 2, 16, 2);
            c.g[A0][0] = Addr(p(r32(c, V1), 0x14)).lw(c);
            c.g[V0][0] = sx(p(r32(c, V0), r32(c, A0)));
            c.g[V1][0] = Addr(p(r32(c, V0), 0x26)).lh(c);
            let none = (c.g[V1][0] as i64) <= 0;
            c.g[A1][0] = c.g[S0][0] & 0xff;
            if !none {
                c.cycles += 6;
                c.g[V1][0] = Addr(p(r32(c, A2), 8)).lw(c);
                c.g[V0][0] = sx(r32(c, A1) << 2);
                c.g[V0][0] = sx(p(r32(c, V0), r32(c, V1)));
                c.g[V0][0] = Addr(r32(c, V0)).lw(c);
                if c.g[V0][0] == 0 {
                    c.g[V0][0] = 0;
                } else {
                    c.cycles += 5;
                    c.g[V1][0] = Addr(p(r32(c, V0), 0x1c)).lw(c);
                    c.g[V0][0] = Addr(r32(c, V1)).lw(c);
                    c.g[V0][0] = sx(r32(c, V0) >> 8);
                    let nonzero = c.g[V0][0] != 0;
                    c.g[V0][0] = sx(r32(c, V0) << 2);
                    if !nonzero {
                        c.cycles += 1;
                        c.g[V0][0] = 0;
                    }
                }
                c.cycles += 1;
                Addr(p(r32(c, S1), 0x14)).sw(c, c.g[V0][0]);
            }
        }
        if one {
            c.cycles += 1;
            frame.restore(c, S0, 0x20);
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// ModifierBlock_HandleEvent (0x0000352f40).

pub(crate) mod skybox {}

// ------------------------------------------ ModifierBlock_SetTransformBounds

// ---------------------------------------------------------------------------
// 0x00352ae8 ModifierBlock_dtor

// ---------------------------------------------------------------------------
// ModifierBlock_TakeParticleList (0x353398).

// ----------------------------------- ModifierBlock_ClearTransformFinished

/// `void SkyBox_SetSection(SkyBox *self, int section)` (0x353cf0): stores the
/// section at `+0x10`; a negative one clears the box (`SkyBox_Clear`), else
/// looks the section's world mesh up (via 0x2d1bd8 -> manager, entry `section *
/// 0x58`) and, when it has meshes (`+0x26 > 0`) and the table entry
/// `table[section & 0xff]` exists, stores `(entry->+0x1c->word >> 8) * 4` (or
/// 0) at `+0x14`. Frame 0x30 (s0, s1).
pub fn sky_box_set_section_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        c.g[S1][0] = c.g[A0][0];
        let non_negative = (c.g[S0][0] as i64) >= 0;
        Addr(r32(c, S1).wrapping_add(0x10)).sw(c, c.g[S0][0]);
        if !non_negative {
            c.cycles += 4;
            oc435_callee!(0x0035_3d98, ee::s11::SkyBox_Clear).call(c, 0x0035_3d18)?;
            frame.restore(c, S0, 0x20);
        } else {
            c.cycles += 11;
            call_ptr(c, 0x002d_1bd8, 0x0035_3d28)?;
            c.g[A2][0] = Addr(r32(c, V0)).lw(c);
            c.g[V0][0] = 0x58;
            c.g[V1][0] = Addr(r32(c, A2)).lw(c);
            c.mult(0, 2, 16, 2);
            c.g[A0][0] = Addr(r32(c, V1).wrapping_add(0x14)).lw(c);
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
            c.g[V1][0] = Addr(r32(c, V0).wrapping_add(0x26)).lh(c);
            let no_meshes = (c.g[V1][0] as i64) <= 0;
            c.g[A1][0] = c.g[S0][0] & 0xff;
            if !no_meshes {
                c.cycles += 6;
                c.g[V1][0] = Addr(r32(c, A2).wrapping_add(8)).lw(c);
                c.g[V0][0] = sx(r32(c, A1) << 2);
                c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, V1)));
                c.g[V0][0] = Addr(r32(c, V0)).lw(c);
                if c.g[V0][0] == 0 {
                    c.g[V0][0] = 0;
                } else {
                    c.cycles += 5;
                    c.g[V1][0] = Addr(r32(c, V0).wrapping_add(0x1c)).lw(c);
                    c.g[V0][0] = Addr(r32(c, V1)).lw(c);
                    c.g[V0][0] = sx(r32(c, V0) >> 8);
                    let nonzero = c.g[V0][0] != 0;
                    c.g[V0][0] = sx(r32(c, V0) << 2);
                    if !nonzero {
                        c.cycles += 1;
                        c.g[V0][0] = 0;
                    }
                }
                c.cycles += 1;
                Addr(r32(c, S1).wrapping_add(0x14)).sw(c, c.g[V0][0]);
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x20);
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// ModifierBlock_Load (0x3536d8): not installed yet (see the note below).
// ---------------------------------------------------------------------------

/// `stream->read(a1, a2)` through the stream's vtable entry 2 (`{short delta;
/// fn}` at +0x10). The vtable pointer goes to register `vt`, the method to
/// `method`, and a0 = stream + delta; the caller sets a1 and a2 first. Which
/// registers hold them differs per call site in the generated code.
pub(crate) fn oc664_stream_read(
    c: &mut Cpu,
    stream: u32,
    vt: usize,
    method: usize,
    back: u32,
) -> Flow {
    c.g[vt][0] = Addr(stream).lw(c);
    let table = c.g[vt][0] as u32;
    c.g[A0][0] = Addr(table.wrapping_add(0x10)).lh(c);
    c.g[method][0] = Addr(table.wrapping_add(0x14)).lw(c);
    let target = c.g[method][0] as u32;
    c.g[A0][0] = sx(stream.wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, back)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    use ssx3_ee as ee;

    /// A generated function that returns 0 (a `bool`-returning callee).
    pub(crate) const RETURNS_ZERO: u32 = 0x0032_e688;

    // ------------------------------------------------------------ SkyBox_Render

    // ------------------------- ModifierBlock_SetTransformRadius

    use crate::difftest::fakes::fake_call;
    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;
    use crate::difftest::fakes::prev_cell;
    use std::ptr::addr_of_mut;

    /// Gate word for the callee fakes (a magic word in the machine's RAM).
    pub(crate) const OC664_CTRL: u32 = DATA + 0x3f00;

    pub(crate) const OC664_MAGIC: u32 = 0x6f63_3634;

    /// The objects under test.
    #[allow(dead_code)]
    pub(crate) const OC664_OBJ: u32 = DATA + 0x3000;

    #[allow(dead_code)]
    pub(crate) const OC664_NODE: u32 = DATA + 0x3a00;

    /// A vtable whose slot at +0x110 is a fake (the dead branch of the update).
    #[allow(dead_code)]
    pub(crate) const OC664_VT2: u32 = DATA + 0x3d00;

    /// A 52-byte modifier-block header at `at`: flags (the low nibble of the
    /// seed), transform type (0..8), kind (1 or 2), numA and numB, effect types.
    #[allow(dead_code)]
    pub(crate) fn oc664_header(c: &mut Cpu, at: u32, seed: u32, r: &mut Rng) {
        c.bus.write32(at, seed & 0xf);
        c.bus.write32(at + 4, (seed >> 4) % 9);
        c.bus.write32(at + 8, if seed % 5 == 0 { 2 } else { 1 });
        c.bus.write32(at + 0xc, r.next_u32() % 4);
        c.bus.write32(at + 0x10, r.next_u32() % 3);
        for i in 0..4 {
            c.bus.write8(at + 0x14 + i, (r.next_u32() % 4) as u8);
        }
    }

    /// Gated fakes for the callees that have an override slot: while the gate
    /// is set, a call is logged and returns; otherwise the body it replaced runs.
    macro_rules! oc664_callees {
        ($($fake:ident => $shard:ident :: $slot:ident, $gen:ident, $addr:expr;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC664_CTRL) != OC664_MAGIC {
                        return fall_back(c, prev_cell($fake), ee::$shard::$gen);
                    }
                    fake_call(c, $addr);
                }
            )*

            pub(crate) fn oc664_install_slots() {
                $(hook(addr_of_mut!(ee::$shard::$slot), $fake, prev_cell($fake));)*
            }
        };
    }

    oc664_callees! {
        oc664_fake_alloc => s10::OVERRIDE_00317D70, f_00317d70__generated, 0x0031_7d70;
        oc664_fake_spline => s11::OVERRIDE_003595D8, f_003595d8__generated, 0x0035_95d8;
        oc664_fake_multi_spline => s11::OVERRIDE_0035A118, f_0035a118__generated, 0x0035_a118;
        oc664_fake_parent => s11::OVERRIDE_00357090, f_00357090__generated, 0x0035_7090;
        oc664_fake_position => s11::OVERRIDE_00356F68, f_00356f68__generated, 0x0035_6f68;
        oc664_fake_magnet => s11::OVERRIDE_00357358, f_00357358__generated, 0x0035_7358;
        oc664_fake_ava => s11::OVERRIDE_00357798, f_00357798__generated, 0x0035_7798;
        oc664_fake_uv => s12::OVERRIDE_0035F788, f_0035f788__generated, 0x0035_f788;
        oc664_fake_tex_flip => s12::OVERRIDE_0035F1A8, f_0035f1a8__generated, 0x0035_f1a8;
        oc664_fake_boost => s11::OVERRIDE_00342808, f_00342808__generated, 0x0034_2808;
        oc664_fake_particle => s11::OVERRIDE_003459A8, f_003459a8__generated, 0x0034_59a8;
        oc664_fake_dyn_particle => s11::OVERRIDE_00345D80, f_00345d80__generated, 0x0034_5d80;
        oc664_fake_halo => s11::OVERRIDE_003461C0, f_003461c0__generated, 0x0034_61c0;
        oc664_fake_effect => s11::OVERRIDE_00345720, f_00345720__generated, 0x0034_5720;
        oc664_fake_rail_link => s11::OVERRIDE_0035B690, f_0035b690__generated, 0x0035_b690;
        oc664_fake_world => s11::OVERRIDE_0034FB90, f_0034fb90__generated, 0x0034_fb90;
        oc664_fake_setup_overlap => s11::OVERRIDE_00356780, f_00356780__generated, 0x0035_6780;
        oc664_fake_anim_ctor => s11::OVERRIDE_00341C80, f_00341c80__generated, 0x0034_1c80;
        oc664_fake_anim_v15 => s11::OVERRIDE_00341D48, f_00341d48__generated, 0x0034_1d48;
    }
}
