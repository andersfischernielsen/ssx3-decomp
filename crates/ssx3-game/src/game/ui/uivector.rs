//! `src/ui/uivector.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::guest;

pub(crate) use crate::game::object::railmodifier::reset_vtable_and_delete;

pub(crate) use crate::game::wscript::wscriptman::p;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::call_indirect;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_0274,
        ui_object_anim_loop_tail,
        "UIObject_AnimLoopTail",
    ),
    (
        0x003a_3808,
        ui_vector_set_anim_params,
        "UIVector_SetAnimParams",
    ),
];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Field offsets.

/// The low 32 bits of a register (a pointer).
#[inline(always)]
pub(crate) fn r(c: &Cpu, reg: usize) -> u32 {
    c.g[reg][0] as u32
}

// ---------------------------------------------------------------------------
// UI widget flags.

// ---------------------------------------------------------------------------
// UI vec3 accessors and colour.

// ---------------------------------------------------------------------------
// UI construction / teardown.

// ---------------------------------------------------------------------------
// UI groups / menus.

// ---------------------------------------------------------------------------
// UIVector_Render (0x3a39f8)

// ---------------------------------------------------------------------------
// UIVector_SetAnimParam (0x3a36d0)

// ---------------------------------------------------------------------------
// UIIcon_dtor

/// `UISound_BaseDtor(self, flags)` (0x3a4da8): publish the sound base
/// vtable (`0x46dd60`) in word 0 and free the object when bit 0 of `flags`
/// is set.
pub fn ui_sound_base_dtor(c: &mut Cpu) {
    guest(c, |c| {
        reset_vtable_and_delete(c, 0x003a_4dcc, 0x0046_dd60, 0)
    });
}

/// Vtables the constructors store at +8 (or +0x48 for the list links), as
/// `0x490000 + the immediate` in the generated bodies.
#[allow(dead_code)]
pub(crate) const CT_VT_LISTBOX: u32 = 0x0049_4798;

#[allow(dead_code)]
pub(crate) const CT_VT_STATE: u32 = 0x0049_46c8;

#[allow(dead_code)]
pub(crate) const CT_VT_SCREEN: u32 = 0x0049_4670;

#[allow(dead_code)]
pub(crate) const CT_VT_TEXT: u32 = 0x0049_4588;

#[allow(dead_code)]
pub(crate) const CT_VT_SCROLL: u32 = 0x0049_44c8;

/// The vtable a screen's child lists point at (`+0x48`, `+0xb4` list).
#[allow(dead_code)]
pub(crate) const CT_VT_SCREEN_LIST: u32 = 0x0049_49e8;

/// `UIObject_AnimLoopTail` (0x003a0274): the shared loop tail of the `setChannelDataKCP`
/// style loops: `t0 += 1`, `a2 += 4`, again from 0x3a0168 while `t0 < count`, else return.
pub fn ui_object_anim_loop_tail(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003a0274 => {
                    c.cycles += 4;
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = (c.g[T0][0] < c.g[A1][0]) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x4));
                    if t {
                        c.pc = 0x003a0168;
                        call_indirect(c, 0x003a0168);
                        return Ok(());
                    }
                    pc = 0x003a0284;
                    continue;
                }
                0x003a0284 => {
                    c.cycles += 2;
                    let t = c.g[RA][0] as u32;

                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003a0274, 0x003a028c);
                    return Ok(());
                }
            }
        }
    });
}

/// `UIVector_SetAnimParams(this, count, shorts)` (0x003a3808): like the `UIObject` one with
/// a divide by 9 of the index and a bound from `this+0x74`; jump table at 0x494140.
pub fn ui_vector_set_anim_params(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003a3808 => {
                    c.cycles += 4;
                    c.g[T0][0] = c.g[A0][0];
                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x80));
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        c.pc = 0x003a39f0;
                        call_indirect(c, 0x003a39f0);
                        return Ok(());
                    }
                    pc = 0x003a3818;
                    continue;
                }
                0x003a3818 => {
                    c.cycles += 2;
                    let t = c.g[A1][0] == 0u64;
                    c.g[T2][0] = 0u64;
                    if t {
                        c.pc = 0x003a39f0;
                        call_indirect(c, 0x003a39f0);
                        return Ok(());
                    }
                    pc = 0x003a3820;
                    continue;
                }
                0x003a3820 => {
                    c.cycles += 7;
                    c.g[V1][0] = c.lh((c.g[A2][0] as u32).wrapping_add(0x2));
                    c.g[A0][0] = c.lh(c.g[A2][0] as u32);
                    c.mtc1(3, 1);
                    c.cvt_s_w(1, 1);
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 21i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = (c.g[A0][0] < 0x11u64) as u64;
                    if t {
                        c.pc = 0x003a3918;
                        call_indirect(c, 0x003a3918);
                        return Ok(());
                    }
                    pc = 0x003a383c;
                    continue;
                }
                0x003a383c => {
                    c.cycles += 5;
                    c.g[V0][0] = 0x9;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x15));
                    c.div(0, 4, 2);

                    if c.g[V0][0] == 0u64 {
                        pc = 0x003a3850;
                        continue;
                    }
                    pc = 0x003a3850;
                    continue;
                }
                0x003a3850 => {
                    c.cycles += 8;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x74));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 17);
                    c.g[A0][0] = c.lo[0];
                    c.g[T1][0] = c.hi[0];
                    c.g[A3][0] = c.g[A0][0] & 0xffff;
                    c.g[V1][0] = (c.g[A3][0] < c.g[V1][0]) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V1][0] = (c.g[T1][0] < 0x9u64) as u64;
                    if t {
                        c.pc = 0x003a39e0;
                        ee::s13::f_003a39e0(c);
                        return Ok(());
                    }
                    pc = 0x003a3870;
                    continue;
                }
                0x003a3870 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        pc = 0x003a3878;
                        continue;
                    }
                    pc = 0x003a3878;
                    continue;
                }
                0x003a3878 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        c.pc = 0x003a39e0;
                        ee::s13::f_003a39e0(c);
                        return Ok(());
                    }
                    pc = 0x003a3880;
                    continue;
                }
                0x003a3880 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[T1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4140));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                _ => {
                    c.jump_out(pc, 0x003a3808, 0x003a3898);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fill;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::object::railmodifier::tests::destructor_setup;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // 0x3a54b8 UIPair_dtor / 0x3a5658 UIListBox_dtor / 0x3a5da8 UIText_dtor.

    /// A fixture with `gp` set to the game's value and scrambled registers.
    pub(crate) fn start(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(0x2545_f491_4f6c_dd1d ^ (seed as u64) << 4 ^ salt);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        r
    }

    // -------------------------------------------------------------- UI flags

    // ------------------------------------------------------- UI vec3 copies

    // --------------------------------------------------------- UI vectors

    use crate::difftest::fakes;

    use crate::difftest::events::driven;

    #[test]
    fn ui_sound_base_dtor_matches() {
        check(
            ee::s13::f_003a4da8__generated,
            ui_sound_base_dtor,
            200,
            &|c, seed| destructor_setup(c, seed, 0x003a_4da8),
        );
    }

    driven!(gen_ui_list_box_ctor_2, ee::s13::f_003a55d8__generated);

    pub(crate) const SEEDS_7: u32 = 200;

    use crate::difftest::check_lohi;
    use crate::difftest::elf_image;

    /// The distinct cycle totals the generated body takes over the seeds.
    pub(crate) fn oc1477_paths(
        generated: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) -> usize {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        seen.len()
    }

    // ------------------------------------------------------------------
    // The (index, value) short-pair loops: 0x3a0158, 0x3a0274, 0x3a3808.

    pub(crate) const OC1477_SHORTS: u32 = DATA + 0x1000;

    pub(crate) const OC1477_OBJ: u32 = DATA + 0x2000;

    /// A machine with the game image (the jump tables) and the pair array.
    pub(crate) fn oc1477_pairs_machine(c: &mut Cpu, seed: u32, salt: u64) -> crate::difftest::Rng {
        let mut r = fakes::machine(c, seed, salt, 6);
        elf_image(c);
        fill(c, &mut r, OC1477_SHORTS, 16);
        fill(c, &mut r, OC1477_OBJ, 64);
        r
    }

    /// `UIObject_AnimLoopTail`: a counter below and at the count, and the return
    /// entry 0x3a0284.
    pub(crate) fn oc1477_tail_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc1477_pairs_machine(c, seed, 0x3a0274);
        for i in 0..4u32 {
            let idx = 0x11 + r.next_u32() % 0x20;
            c.bus.write16(OC1477_SHORTS + 4 * i, idx as u16);
        }
        c.g[A0][0] = OC1477_OBJ as u64;
        c.g[A1][0] = (seed % 5) as u64;
        c.g[A2][0] = OC1477_SHORTS as u64;
        c.g[T0][0] = (seed / 5 % 4) as u64;
        c.pc = if seed % 7 == 6 {
            0x003a_0284
        } else {
            0x003a_0274
        };
    }

    #[test]
    fn ui_object_anim_loop_tail_matches() {
        check(
            ee::s13::f_003a0274__generated,
            ui_object_anim_loop_tail,
            140,
            &oc1477_tail_setup,
        );
        assert!(
            oc1477_paths(ee::s13::f_003a0274__generated, 140, &oc1477_tail_setup) >= 3,
            "fixture reaches too few paths"
        );
    }

    /// `UIVector_SetAnimParams` fixture: the object's channel word (zero or
    /// not), the bound in `this+0x74`, indices below 21 and `21 + 9 q + r`,
    /// every resume entry.
    pub(crate) fn oc1477_vector_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc1477_pairs_machine(c, seed, 0x3a3808);
        c.bus
            .write32(OC1477_OBJ + 0x80, if seed % 7 == 0 { 0 } else { 0x1234 });
        c.bus.write32(
            OC1477_OBJ + 0x74,
            (r.next_u32() % 5) << 17 | 0x1_ffff & r.next_u32(),
        );
        for i in 0..4u32 {
            let idx = if r.next_u32() % 6 == 0 {
                r.next_u32() % 21
            } else {
                21 + 9 * (r.next_u32() % 5) + r.next_u32() % 9
            };
            c.bus.write16(OC1477_SHORTS + 4 * i, idx as u16);
            c.bus
                .write16(OC1477_SHORTS + 4 * i + 2, r.next_u32() as u16);
        }
        c.g[A0][0] = OC1477_OBJ as u64;
        c.g[A1][0] = (seed / 8 % 5) as u64;
        c.g[A2][0] = OC1477_SHORTS as u64;
        c.g[T0][0] = OC1477_OBJ as u64;
        c.g[T2][0] = (seed / 40 % 3) as u64;
        let idx21 = 21 + 9 * (r.next_u32() % 5) as u64 + (r.next_u32() % 9) as u64;
        c.pc = match seed % 8 {
            0 => 0x003a_3808,
            1 => 0x003a_3818,
            2 => 0x003a_3820,
            3 => {
                c.g[A0][0] = idx21;
                0x003a_383c
            }
            4 => {
                c.g[V0][0] = 9;
                c.lo[0] = r.next_u32() as u64 % 6;
                c.hi[0] = r.next_u32() as u64 % 9;
                0x003a_3850
            }
            5 => {
                c.g[V1][0] = (seed / 8 % 2) as u64;
                c.g[T1][0] = (r.next_u32() % 9) as u64;
                0x003a_3870
            }
            6 => {
                c.g[V1][0] = (seed / 8 % 2) as u64;
                c.g[T1][0] = (r.next_u32() % 9) as u64;
                0x003a_3878
            }
            _ => {
                c.g[T1][0] = (r.next_u32() % 9) as u64;
                0x003a_3880
            }
        };
    }

    #[test]
    fn ui_vector_set_anim_params_matches() {
        check_lohi(
            ee::s13::f_003a3808__generated,
            ui_vector_set_anim_params,
            320,
            &oc1477_vector_setup,
        );
        assert!(
            oc1477_paths(ee::s13::f_003a3808__generated, 320, &oc1477_vector_setup) >= 8,
            "fixture reaches too few paths"
        );
    }

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Fill `size` bytes at `start` with zero / small / random words, or, when
    /// `chase` is set, with pointers (16-byte aligned) into `ptr_lo..ptr_lo + 0x200`.
    #[allow(dead_code)]
    pub(crate) fn leaf_fill(
        c: &mut Cpu,
        r: &mut Rng,
        start: u32,
        size: u32,
        chase: bool,
        ptr_lo: u32,
    ) {
        for i in 0..size / 4 {
            let w = if chase {
                ptr_lo + 16 * (r.next_u32() % 32)
            } else {
                match r.next_u32() % 4 {
                    0 => 0,
                    1 => r.next_u32() % 16,
                    _ => r.next_u32(),
                }
            };
            c.bus.write32(start + 4 * i, w);
        }
    }
}
