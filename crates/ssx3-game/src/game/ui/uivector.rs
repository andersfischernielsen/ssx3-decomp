//! `src/ui/uivector.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::call_ptr;
use crate::call::guest;
use crate::guest::Addr;

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::funcs::call_indirect;

/// `*(void**)((char*)self + DISP) = VTABLE; if (flags & 1) operator delete(self);`
/// — the body of the seventeen object/table destructors below. The `0x490000`
/// page is loaded into `v0` first (the literal the compiler shared across the
/// object files), then the final vtable address.
pub(crate) fn reset_vtable_and_delete(c: &mut Cpu, ret: u32, vtable: u32, disp: u32) -> Flow {
    c.cycles += 7;
    c.g[V0][0] = 0x0049_0000;
    let frame = Frame::open(c, 0x10);
    c.g[V0][0] = sx(vtable);
    frame.save_ra(c, 0);
    c.g[A1][0] &= 0x1;
    let keep = c.g[A1][0] == 0;
    Addr(r32(c, A0).wrapping_add(disp)).sw(c, c.g[V0][0]);
    if !keep {
        c.cycles += 2;
        call_ptr(c, 0x0031_7e50, ret)?;
    }
    c.cycles += 3;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x003a_0274,
    ui_object_anim_loop_tail,
    "UIObject_AnimLoopTail",
)];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Field offsets.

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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::fakes::machine;
    use crate::game::bx::bxstringctor::tests::be_library;

    use crate::difftest::fill;

    use crate::difftest::DATA;
    use crate::difftest::Rng;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // 0x3a54b8 UIPair_dtor / 0x3a5658 UIListBox_dtor / 0x3a5da8 UIText_dtor.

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

    use crate::difftest::elf_image;

    /// The shared destructor fixture: half the seeds free a null object (the
    /// `operator delete` path stays off the heap manager) and half keep a real
    /// pointer with the flag cleared.
    pub(crate) fn destructor_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = machine(c, seed, salt, 2);
        be_library(c);
        if seed % 2 == 1 {
            c.g[A0][0] = 0;
            c.g[A1][0] = 1;
        } else {
            c.g[A0][0] = sx(DATA + (r.next_u32() & 0xfff0));
            c.g[A1][0] = sx(r.next_u32() & !1);
        }
    }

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
