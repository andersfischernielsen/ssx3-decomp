//! `src/render/lightman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::Callee;
use crate::call::call_ptr;
use crate::call::guest;

pub(crate) use crate::game::render::particle::p;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees the generator emitted as direct calls (the readable alias, which
// dispatches through the override slot) and as cross-shard `call_indirect`s.

pub(crate) mod callee {
    use super::Callee;
    use super::ee;

    pub const WORLD_GET_NASH: Callee = Callee {
        addr: 0x002d_1be0,
        f: ee::s09::World_GetNash,
    };

    pub const SPATIAL_HASH_UPDATE: Callee = Callee {
        addr: 0x0032_91e0,
        f: ee::s10::SpatialHash_Update,
    };
}

// ---------------------------------------------------------------------------
// VfxScreenTint_Update (0x390c60).

/// The screen-tint animation state (`gp` globals, `D_004A46xx`).
pub(crate) mod tint {}

// ---------------------------------------------------------------------------
// PS2 graphics manager (colour filter)

// ---------------------------------------------------------------------------
// Screen tint

// ---------------------------------------------------------------------------
// SprStream_Download.

// ---------------------------------------------------------------------------
// DMA.

// ---------------------------------------------------------------------------
// Register and memory helpers.

/// `a + off`, 32-bit wrap.
#[inline(always)]
pub(crate) fn off(a: u32, o: u32) -> u32 {
    a.wrapping_add(o)
}

/// Loads and stores as methods: a method's receiver borrow is two-phased, so
/// an argument may read `c.g` as the original's address arithmetic does.
pub(crate) trait Oc49Mem {
    fn ldw(&mut self, a: u32) -> u64;
    fn ldh(&mut self, a: u32) -> u64;
    fn stw(&mut self, a: u32, v: u64);
}

impl Oc49Mem for Cpu {
    #[inline(always)]
    fn ldw(&mut self, a: u32) -> u64 {
        Addr(a).lw(self)
    }
    #[inline(always)]
    fn ldh(&mut self, a: u32) -> u64 {
        Addr(a).lh(self)
    }
    #[inline(always)]
    fn stw(&mut self, a: u32, v: u64) {
        Addr(a).sw(self, v);
    }
}

/// `addu`: 32-bit add, sign-extended into the 64-bit register.
#[inline(always)]
pub(crate) fn addu(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

// ---------------------------------------------------------------------------
// DMA.

/// `gp_2 + off` (a gp_2-relative global) as a guest address.
#[inline(always)]
pub(crate) fn gp_2(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Texture swizzling.

// ---------------------------------------------------------------------------
// VU0 microcode upload.

// ---------------------------------------------------------------------------
// Font.

/// `Font* Font_ctor(Font* self, char* name, int flags)` (0x3915e8): set the
/// default UV transforms and colours, then load the font.
pub fn font_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 54;
        c.g[SP][0] = sx(r32(c, SP).wrapping_sub(0x40));
        c.g[AT][0] = 0x3f800000;
        c.mtc1(1, 0);
        c.sq(S0, p(r32(c, SP), 0x30));
        c.sw(r32(c, SP), 0);
        c.g[S0][0] = c.g[A0][0];
        Addr(p(r32(c, SP), 4)).sw(c, 0);
        c.sd(p(r32(c, SP), 0x20), c.g[RA][0]);
        Addr(p(r32(c, S0), 8)).sw(c, 0);
        c.ldl(2, p(r32(c, SP), 7));
        c.ldr(2, r32(c, SP));
        c.sdl(2, p(r32(c, S0), 0x2f));
        c.sdr(2, p(r32(c, S0), 0x28));
        c.swc1(0, r32(c, SP));
        c.swc1(0, p(r32(c, SP), 4));
        c.ldl(2, p(r32(c, SP), 7));
        c.ldr(2, r32(c, SP));
        c.sdl(2, p(r32(c, S0), 0x37));
        c.sdr(2, p(r32(c, S0), 0x30));
        c.swc1(0, p(r32(c, SP), 0x10));
        c.swc1(0, p(r32(c, SP), 0x14));
        c.swc1(0, p(r32(c, SP), 0x18));
        c.swc1(0, p(r32(c, SP), 0x1c));
        c.ldl(2, p(r32(c, S0), 0x37));
        c.ldr(2, p(r32(c, S0), 0x30));
        c.sdl(2, p(r32(c, S0), 0x3f));
        c.sdr(2, p(r32(c, S0), 0x38));
        c.ldl(2, p(r32(c, SP), 0x17));
        c.ldr(2, p(r32(c, SP), 0x10));
        c.ldl(3, p(r32(c, SP), 0x1f));
        c.ldr(3, p(r32(c, SP), 0x18));
        c.sdl(2, p(r32(c, S0), 0x47));
        c.sdr(2, p(r32(c, S0), 0x40));
        c.sdl(3, p(r32(c, S0), 0x4f));
        c.sdr(3, p(r32(c, S0), 0x48));
        c.swc1(0, r32(c, SP));
        Addr(p(r32(c, SP), 4)).sw(c, 0);
        Addr(p(r32(c, SP), 8)).sw(c, 0);
        Addr(p(r32(c, SP), 0xc)).sw(c, 0);
        c.ldl(2, p(r32(c, SP), 7));
        c.ldr(2, r32(c, SP));
        c.ldl(3, p(r32(c, SP), 0xf));
        c.ldr(3, p(r32(c, SP), 8));
        c.sdl(2, p(r32(c, S0), 0x57));
        c.sdr(2, p(r32(c, S0), 0x50));
        c.sdl(3, p(r32(c, S0), 0x5f));
        c.sdr(3, p(r32(c, S0), 0x58));
        Addr(p(r32(c, S0), 0x64)).sb(c, 0);
        call_ptr(c, 0x0039_1708, 0x0039_16ac)?;
        c.g[V0][0] = c.g[S0][0];
        c.g[RA][0] = c.ld(p(r32(c, SP), 0x20));
        c.lq(S0, p(r32(c, SP), 0x30));
        let ra = r32(c, RA);
        c.g[SP][0] = sx(r32(c, SP).wrapping_add(0x40));
        c.pc = ra;
        Ok(())
    })
}

pub(crate) mod plants {}

// ---------------------------------------------------------------------------
// VfxPlants_Update (0x38ee78)

pub(crate) mod oc230_renderer {}

// ---------------------------------------------------------------------------
// VfxRenderToggles_Update (0x390c20)

// ---------------------------------------------------------------------------
// VfxVisualEffectsTest_Render (0x38f800)

// ---------------------------------------------------------------------------
// 0x00391480 Vu0_CopyOutputMem

// ---------------------------------------------------------------------------
// Vu0_LoadRegsAndCall (0x391418)

// ---------------------------------------------------------------------------
// 2D rendering

pub(crate) mod light_record {}

// ---------------------------------------------------------------------------
// The light manager (render/lightman.cpp, render/font.cpp).
//
// A LightMan is 0x14 bytes: the vtable at +0, the instance table (one word
// per light id) at +0x4, then the base id (+0x8), the next index (+0xc) and
// the table's capacity (+0x10).

// ---------------------------------------------------------------------------
// 2D quads

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::events::Events;
    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;
    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;
    use crate::difftest::Rng;

    use crate::difftest::RA as TEST_RA;

    use ssx3_ee as ee;

    // ------------------------------------------------------------- cameras

    // ------------------------------------------------------------ VU0

    // ------------------------------------------------- screen tint at a rate

    use crate::difftest::elf_image;

    use crate::difftest::check_paths;

    use std::ptr::addr_of_mut;

    // ------------------------------------------------ light manager

    driven!(
        render2d_gen_draw_filled_rect,
        ee::s12::f_0038ec40__generated
    );

    pub(crate) use crate::game::mem::memstd::tests::gated;
    pub(crate) use crate::game::ui::uitext::render2d_draw_sprite_xform;
    pub(crate) use crate::game::ui::uitext::render2d_draw_wipe_quad;

    /// Control block for this module's submit-path fakes: the magic
    /// word (without it they fall back to the generated bodies).
    pub(crate) const SUBMIT_FAKE_BASE: u32 = DATA + 0x6_3000;

    pub(crate) const SUBMIT_DRAWQUAD_GATE: u32 = SUBMIT_FAKE_BASE;

    pub(crate) const SUBMIT_DRAWQUADROT90_GATE: u32 = SUBMIT_FAKE_BASE + 4;

    pub(crate) const SUBMIT_DRAWQUADXFORM_GATE: u32 = SUBMIT_FAKE_BASE + 8;

    pub(crate) const SUBMIT_DRAWQUADROT90XFORM_GATE: u32 = SUBMIT_FAKE_BASE + 12;

    pub(crate) const SUBMIT_FAKE_MAGIC: u32 = 0x5eed_0004;

    /// Submit-path fakes: results ignored, fixed cost each.
    pub(crate) fn submit_drawquad_fake(c: &mut Cpu) {
        if !gated(c, SUBMIT_DRAWQUAD_GATE, SUBMIT_FAKE_MAGIC) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(submit_drawquad_fake),
                ee::s12::f_0038e118__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    pub(crate) fn submit_drawquadrot90_fake(c: &mut Cpu) {
        if !gated(c, SUBMIT_DRAWQUADROT90_GATE, SUBMIT_FAKE_MAGIC) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(submit_drawquadrot90_fake),
                ee::s12::f_0038e200__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    pub(crate) fn submit_drawquadxform_fake(c: &mut Cpu) {
        if !gated(c, SUBMIT_DRAWQUADXFORM_GATE, SUBMIT_FAKE_MAGIC) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(submit_drawquadxform_fake),
                ee::s12::f_0038e2e8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    pub(crate) fn submit_drawquadrot90xform_fake(c: &mut Cpu) {
        if !gated(c, SUBMIT_DRAWQUADROT90XFORM_GATE, SUBMIT_FAKE_MAGIC) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(submit_drawquadrot90xform_fake),
                ee::s12::f_0038e468__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    pub(crate) fn install_submit_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038E118),
            submit_drawquad_fake,
            fakes::prev_cell(submit_drawquad_fake),
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038E200),
            submit_drawquadrot90_fake,
            fakes::prev_cell(submit_drawquadrot90_fake),
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038E2E8),
            submit_drawquadxform_fake,
            fakes::prev_cell(submit_drawquadxform_fake),
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038E468),
            submit_drawquadrot90xform_fake,
            fakes::prev_cell(submit_drawquadrot90xform_fake),
        );
    }

    #[test]
    fn render2d_draw_sprite_xform_matches() {
        // flip/u-swap/v-swap x plain/rotated submit: 2 x 2 x 2 arms.
        const PATHS: &[u64] = &[191, 192, 193, 194, 195, 196];
        check_paths(
            ee::s13::f_003a2a00__generated,
            render2d_draw_sprite_xform,
            96,
            PATHS,
            &|c, seed| {
                install_submit_fakes();
                sprite_fixture(c, seed, 0x003a_2a00, (seed % 8) as u64);
                c.bus.write32(SUBMIT_DRAWQUADXFORM_GATE, SUBMIT_FAKE_MAGIC);
                c.bus
                    .write32(SUBMIT_DRAWQUADROT90XFORM_GATE, SUBMIT_FAKE_MAGIC);
            },
        );
    }

    #[test]
    fn render2d_draw_wipe_quad_matches() {
        // plain/rotated submit arms.
        const PATHS: &[u64] = &[182, 183];
        check_paths(
            ee::s13::f_003a2220__generated,
            render2d_draw_wipe_quad,
            64,
            PATHS,
            &|c, seed| {
                install_submit_fakes();
                sprite_fixture(c, seed, 0x003a_2220, [0, 4][seed as usize % 2] as u64);
                // Wipe reads the flags from `A3`, not `T0`.
                c.g[A3][0] = [0, 4][seed as usize % 2] as u64;
                c.bus.write32(SUBMIT_DRAWQUAD_GATE, SUBMIT_FAKE_MAGIC);
                c.bus.write32(SUBMIT_DRAWQUADROT90_GATE, SUBMIT_FAKE_MAGIC);
            },
        );
    }

    /// Sprite fixture words: context (tex + 4 colour floats), two
    /// rects (the second with different words, so an `A1`/`A2` swap
    /// would show), and the 4 matrix floats, all nonzero and
    /// seed-varying.
    pub(crate) fn sprite_fixture(c: &mut Cpu, seed: u32, entry: u32, flags: u64) {
        machine(c, seed, entry as u64, 0);
        elf_image(c);
        let ctx = DATA + 0x300;
        c.bus.write32(ctx, 0x0a0b_0c00 | (seed + 1));
        c.bus.write32(ctx + 0xc, 0x3f80_0001 + seed);
        c.bus.write32(ctx + 0x10, 0x4000_0001 + seed);
        c.bus.write32(ctx + 0x14, 0xbf80_0001 + seed);
        c.bus.write32(ctx + 0x18, 0x3f00_0001 + seed);
        let rect = DATA + 0x340;
        for i in 0..8u32 {
            c.bus.write32(rect + 4 * i, 0x3f80_0000 + 0x10 * i + seed);
        }
        c.bus.write32(rect + 0x20, 0x0708_0900 | (seed + 2));
        let rect2 = DATA + 0x368;
        for i in 0..8u32 {
            c.bus.write32(rect2 + 4 * i, 0x3f00_0000 + 0x10 * i + seed);
        }
        c.bus.write32(rect2 + 0x20, 0x0607_0800 | (seed + 3));
        let mat = DATA + 0x3c0;
        for i in 0..4u32 {
            c.bus.write32(mat + 4 * i, 0x3f80_0000 + 0x20 * i + seed);
        }
        c.g[A0][0] = ctx as u64;
        c.g[A1][0] = rect as u64;
        c.g[A2][0] = rect2 as u64;
        c.g[A3][0] = mat as u64;
        c.g[T0][0] = flags;
        c.g[RA][0] = TEST_RA as u64;
        c.pc = entry;
    }

    driven!(sprite_xform_generated, ee::s13::f_003a2a00__generated);

    driven!(sprite_xform_hand, render2d_draw_sprite_xform);

    driven!(sprite_wipe_generated, ee::s13::f_003a2220__generated);

    driven!(sprite_wipe_hand, render2d_draw_wipe_quad);

    /// Sprite event hook: service only the two loop heads of the
    /// sprite under test; every other check reports no event.
    pub(crate) fn sprite_rerun_event(c: &mut Cpu) -> bool {
        if c.pc != 0x003a_2af0 && c.pc != 0x003a_2b30 && c.pc != 0x003a_22d8 && c.pc != 0x003a_2318
        {
            return false;
        }
        if c.cycles >= crate::difftest::CYCLE_BUDGET {
            panic!(
                "cycle budget exceeded ({} cycles, pc {:#x}): runaway on test data",
                c.cycles, c.pc
            );
        }
        (ssx3_ps2::platform::HOOKS.event)(c)
    }

    pub(crate) fn sprite_events(
        c: &mut Cpu,
        seed: u32,
        entry: u32,
        flags: u64,
        loop2_at: u64,
        a3: u32,
    ) -> Events {
        install_submit_fakes();
        sprite_fixture(c, seed, entry, flags);
        c.g[A3][0] = a3 as u64;
        c.bus.write32(SUBMIT_DRAWQUAD_GATE, SUBMIT_FAKE_MAGIC);
        c.bus.write32(SUBMIT_DRAWQUADROT90_GATE, SUBMIT_FAKE_MAGIC);
        c.bus.write32(SUBMIT_DRAWQUADXFORM_GATE, SUBMIT_FAKE_MAGIC);
        c.bus
            .write32(SUBMIT_DRAWQUADROT90XFORM_GATE, SUBMIT_FAKE_MAGIC);
        let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed as u64) << 8 ^ entry as u64);
        let mode = schedule(c, &mut r, seed, entry);
        if mode == Events::Unwind {
            // Steer the unwind into loop 1 (offset 0) or loop 2 by seed.
            c.next_event = c.cycles + [0, loop2_at][seed as usize / 3 % 2];
            ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                .sched
                .next_vblank = c.cycles;
            c.hooks.event = sprite_rerun_event;
        }
        mode
    }

    #[test]
    fn render2d_draw_sprite_xform_events_matches() {
        // Carry-on structured loop (see the tiled test): no resumes.
        let _resumes = check_events(sprite_xform_generated, sprite_xform_hand, 48, &|c, seed| {
            sprite_events(c, seed, 0x003a_2a00, (seed % 8) as u64, 87, DATA + 0x3c0)
        });
    }

    #[test]
    fn render2d_draw_wipe_quad_events_matches() {
        // Carry-on structured loop (see the tiled test): no resumes.
        let _resumes = check_events(sprite_wipe_generated, sprite_wipe_hand, 48, &|c, seed| {
            sprite_events(c, seed, 0x003a_2220, 0, 83, 0)
        });
    }
}
