//! `src/visualfx/boardwakefx.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// cSpeedBoostStreamerFX_Render.

/// `cSpeedBoostStreamerFX` fields.
pub(crate) mod boost {}

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    // Cross-shard direct calls the generator emitted as `call_indirect`.
}

// ---------------------------------------------------------------------------
// Snow box wrapping.

/// `SnowBox` fields used by the wrap.
pub(crate) mod snow_box {}

// ---------------------------------------------------------------------------
// Board wake strip rendering.

/// The renderer object (`cGfx`) at gp-0x854.
pub(crate) mod gfx {}

/// `sWake_DAB8`: the board wake trail.
pub(crate) mod wake_dab8 {}

// ---------------------------------------------------------------------------
// Spray emitters.

pub(crate) mod spray {}

// ---------------------------------------------------------------------------
// Snow box cell rendering.

/// `SnowBox` cell fields read by the renderer.
pub(crate) mod snow_cell {}

// ---------------------------------------------------------------------------
// Spray FX emitter update (the main spray, emitter slot 5).

/// `cDynamicSprayFX` fields used by the main emitter update.
pub(crate) mod spray5 {}

/// The spray's configuration object.
pub(crate) mod spray_cfg {}

/// The game's render-context singleton (`gp+0x2a90`, `D_004A5B80`): its
/// vtable (`+0x10d8`), the render-state stack pointer (`+0xe84`) and the
/// texture-id table (`+0xf50`).
#[allow(dead_code)]
pub(crate) mod ctx {

    pub const VTABLE: u32 = 0x10d8;

    pub const TOP: u32 = 0xe84;

    pub const TEX_IDS: u32 = 0xf50;
}

/// `sAmCtx` (`D_004A289C`) used by `Rider_RenderModel`, and the world
/// pointer (`gp-0x848`) whose `+0x84 -> +0x84 -> +0x14` is the active rider.
#[allow(dead_code)]
pub(crate) mod globals {

    pub const AM_CTX: i32 = -0x854;

    pub const WORLD: i32 = -0x848;

    /// `D_0044B420`: billboard blend mode by emitter kind.
    pub const EMITTER_BLEND: u32 = 0x0044_b420;

    /// `D_004FF1A0`: the identity matrix flag groups start from.
    pub const IDENTITY_MAT: u32 = 0x004f_f1a0;

    /// `D_00501420`: the base flag render state.
    pub const FLAG_STATE: u32 = 0x0050_1420;

    /// The two global bone-matrix arrays the renderers build.
    pub const BONE_MATRICES: u32 = 0x004f_c420;

    pub const BONE_MATRICES_SHADOW: u32 = 0x004f_d420;

    /// `D_004A4244` (flag manager) and the flag/model table behind it.
    pub const FLAG_MANAGER: i32 = 0x1154;

    pub const FLAG_TABLE: i32 = 0x16c8;
}

/// `Rider` fields the renderer wrapper reads.
#[allow(dead_code)]
pub(crate) mod rider {

    pub const MODEL: u32 = 0x780;

    pub const ANIM: u32 = 0x784;

    pub const LOD: u32 = 0x898;

    pub const ON_SCREEN: u32 = 0xb18;

    pub const HIDDEN: u32 = 0xb1c;

    pub const HANDLER: u32 = 0x77c;

    pub const SUB_STATE: u32 = 0x2f4;

    pub const MATRIX: u32 = 0x7c0;

    pub const POSITION: u32 = 0x110;
}

/// The wake-trail object's fields (reference `sWakeDCF28` in
/// `src/visualfx/boardwakefx.cpp`).
#[allow(dead_code)]
pub(crate) mod wake {

    pub const EMITTER: u32 = 0x174;

    pub const LIVE: u32 = 0x1e0;

    /// The rider this trail belongs to.
    pub const OBJ: u32 = 0x00;

    /// Number of live sections (the outer loop bound).
    pub const LIVE_2: u32 = 0x04;

    /// Section cursor: `(first + i) % max` picks the section slot.
    pub const CURSOR: u32 = 0x08;

    /// `sWakeStrip[5]`: the cross-sections, 0x70 bytes each.
    pub const STRIPS: u32 = 0x0c;

    /// Five element rings, one per point of a section (`sWakeElemBW`).
    pub const ROWS: u32 = 0x10;

    /// Five per-ring weights (the points fade out down the section).
    pub const VALS: u32 = 0x24;

    /// Ring time (advanced by `cBoardWakeFX_AdvanceRing`).
    pub const RING: u32 = 0x38;

    /// Set once the current trail mesh has been built.
    pub const BUILT: u32 = 0x3c;

    /// Scratch float.
    pub const F40: u32 = 0x40;

    /// A 0x40-byte sub-object.
    pub const SUB: u32 = 0x60;

    /// Trail colour (four floats).
    pub const COL: u32 = 0xa0;

    /// Non-zero while a previous point exists.
    pub const HAS_PREV: u32 = 0xb0;

    /// Points per section (`count` in the reference struct).
    pub const SPAN: u32 = 0xb4;

    /// Slots in a cross-section ring (`fB8`).
    pub const MAX: u32 = 0xb8;

    /// Section lifetime in seconds (`fBC`).
    pub const LIFE: u32 = 0xbc;
}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

pub(crate) mod spray_callee {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

/// Cross-shard calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Transition managers.

// ---------------------------------------------------------------------------
// Speed-boost streamer.

// ---------------------------------------------------------------------------
// The graphics manager and its GS state stack.

// ---------------------------------------------------------------------------
// Streamers (cAirStreamerFX, cSpeedBoostStreamerFX).

// ---------------------------------------------------------------------------
// cPlayerPulseFX_Render.

// ---------------------------------------------------------------------------
// Small helpers.

/// A `gp`-relative global.
#[inline(always)]
pub(crate) fn gp(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Spray FX random velocity.

// ---------------------------------------------------------------------------
// cPlayerPulseFX_Update (0x2e39d8).

// ---------------------------------------------------------------------------
// cTransitionMan_Render (0x2e47e8).

// ---------------------------------------------------------------------------
// cTransitionMan_Update.

// ---------------------------------------------------------------------------
// cTransitionMan_StartCaptured.

// ---------------------------------------------------------------------------
// Script engine: object teardown and the script sound-bank list.

// ---------------------------------------------------------------------------
// Transitions and lights.

// ---------------------------------------------------------------------------
// Lens FX (graphics/lensfx.cpp).

// ---------------------------------------------------------------------------
// Transitions.

// ---------------------------------------------------------------------------
// Visual FX.

// ---------------------------------------------------------------------------
// 0x0034d778 Fence_Render
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 0x002e4d88 SnowBox_ctor
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cSpeedBoostStreamerFX_UpdatePoints.
//
// The original is a dispatcher (it has an `__entries` twin): most of its blocks
// are separate resume points. Per docs/investigation/phase2-overrides.md the
// override stub sends every entry other than the function start to the
// generated twin, so this replacement handles the start only (`pc` is left at_7
// the loop head when an event asks to unwind, and the stub resumes there).
// The VU0 work is issued as the original's own COP2 macro ops.

pub(crate) mod snow_update {}

pub(crate) mod spray_fx {}

pub(crate) mod spray_rider {}

pub(crate) mod spray7 {}

pub(crate) mod rctx {}

pub(crate) mod spray8 {}

pub(crate) mod snowfall {}

// ---------------------------------------------------------------------------
// LensFX_ProjectSource (0x2e2b00)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// VU0 macro sequences shared by the ports below (the original's exact ops)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cBoardWakeFX_BuildTrail (0x2ddd30)
// ---------------------------------------------------------------------------

// ------------------------------------------- LensFX_UpdateSourceVisibility

// ------------------------------------------------- LensFX_DrawFlareQuad

pub(crate) mod flare_set {}

pub(crate) mod spray9 {}

pub(crate) mod lens_prep {}

// ---------------------------------------------------------------------------
// cBoardWakeFX_AdvanceRing (0x2de058)

// -------------------------------------------------------- LensFX_DrawFlares

// ---------------------------------------------------------------------------
// cDynamicSprayFX_QueueBurst (0x2e23e0)

// ---------------------------------------------------------------------------
// WorldPainter_GetWeather48 (0x2ee600)

// ---------------------------------------------------------------------------
// LensFX_Render (0x2e30d0)

// ---------------------------------------------------------------------------
// LensFX_AddSources (0x2e2ff8, boardwakefx.cpp)

// ---------------------------------------------------------------------------
// LensFX_UpdateCallback (0x2e3110)

// ---------------------------------------------------------------------------
// cDynamicSprayFX_UpdateEmitterEnables (0x2e2550)

pub(crate) mod spray_emitter1 {}

// ---------------------------------------------------------------------------
// cBoardWakeFX_Reset

// ---------------------------------------------------------------------------
// cDynamicSprayFX_ConfigureForRider (0x2e26b8)

// ---------------------------------------------------------------------------
// RiderBase_CtorCheatCode (0x2f6238) and cPlayerPulseFX_ctor (0x2e3680)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::elf_image;

    use crate::difftest::events::schedule;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    // --------------------------------------------------- cTransitionMan_Update

    // -----------------------------------------------------------------------
    // cTransitionMan_StartCaptured.

    // ------------------------------------------------------------------
    // Transitions and lights.

    // ------------------------------------------------------------------
    // Lens FX.

    // ------------------------------------------------------------ transitions

    // ---------------------------------------------------------------- effects

    // ------------------------------------------------------------- VisualFX.

    // -- 0x002e4d88 SnowBox_ctor ----------------------------------------

    // Fixture layout (all inside RAM, away from the stack).

    // -- 0x00133308 RiderSpinSub_HandleInput -------------------------------

    // -- 0x002e4f50 SnowBox_Update ------------------------------------------

    // ------------------------------------------- cDynamicSprayFX_Update

    use crate::difftest::events::Events;

    // ------------------------------------------- cDynamicSprayFX_UpdateEmitter8

    // ------------------------------------------- LensFX_UpdateSourceVisibility

    // ---------------------------------------------------------- SnowFall_Update

    // ------------------------------------------- cDynamicSprayFX_UpdateEmitter9

    // -------------------------------------------------------- LensFX_DrawFlares

    // ------------------------------------------------ cDynamicSprayFX_QueueBurst

    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    pub(crate) const OC1062_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC1062_OBJ: u32 = DATA + 0x2000;

    /// `cSpeedBoostStreamerFX_dtor(self, flags)`: resets the vtables of the
    /// owner, copies the base vtable block when `flags == 0`, releases the
    /// streamer when `+0x3ac` is set, and frees `self` for flag bit 0.
    pub(crate) fn oc1062_dtor_setup(c: &mut Cpu, seed: u32) -> Events {
        let mut r = machine(c, seed, 0x2e64c0, 4);
        elf_image(c);
        c.bus.write32(OC1062_SELF, OC1062_OBJ);
        c.bus.write32(
            OC1062_SELF + 0x3ac,
            if (seed / 4) % 2 == 0 { 0 } else { 0x1234 },
        );
        c.g[A0][0] = OC1062_SELF as u64;
        c.g[A1][0] = [0u64, 0, 1, 2, 3, 0][(seed % 6) as usize];
        let mode = schedule(c, &mut r, seed, 0x002e_64c0);
        if mode != Events::Off {
            c.next_event = c.cycles;
        }
        mode
    }

    #[test]
    fn c_speed_boost_streamer_fx_dtor_paths() {
        let mut totals = std::collections::BTreeSet::new();
        for seed in 0..120 {
            let mut c = fresh();
            oc1062_dtor_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ssx3_ee::s09::f_002e64c0__generated);
            totals.insert(c.cycles - before);
        }
        assert!(totals.len() >= 4, "only {} distinct paths", totals.len());
    }

    /// `TexMan_EmitImageUpload(man, index, window, gif)`: emits the GIF upload
    /// packets (one 0xb0-byte block per mip level) for the image, whose
    /// format, size logs and bits per pixel pick the block shapes.
    pub(crate) fn oc1062_upload_setup(c: &mut Cpu, seed: u32) -> Events {
        let mut r = machine(c, seed, 0x368170, 4);
        elf_image(c);
        let man = DATA + 0x100;
        let img = DATA + 0x800;
        let idx = seed % 3;
        c.bus.write32(man + idx * 4 + 8, img);
        let fmt = [0xau32, 9, 0xc, 0xc, 1, 0xa][((seed / 3) % 6) as usize];
        let wlog = r.next_u32() % 8;
        let hlog = if seed % 5 < 2 { wlog } else { r.next_u32() % 8 };
        let bits = ((wlog as u64) << 30)
            | ((hlog as u64) << 26)
            | (((r.next_u32() % 64) as u64) << 20)
            | (r.next_u32() as u64 & 0xf_ffff)
            | (((r.next_u32() & 0xf) as u64) << 34);
        let bpp = [4u32, 8, 16, 24, 32, 5, 12, 20, 28, 0, 3, 40][(r.next_u32() % 12) as usize];
        c.bus.write32(img + 0xc, fmt);
        c.bus.write64(img + 0x38, bits);
        c.bus.write32(img + 0x18, bpp);
        c.bus.write32(img + 0x1c, r.next_u32());
        c.bus.write32(img + 0x28, r.next_u32());
        let mips = if seed % 7 == 6 {
            u32::MAX
        } else {
            r.next_u32() % 4
        };
        c.bus.write32(img + 0x24, mips);
        // The window cursor cell and the GIF cursor cell.
        c.bus.write32(DATA + 0x1000, DATA + 0x6000);
        c.bus.write32(DATA + 0x1008, DATA + 0x4000);
        c.g[A0][0] = man as u64;
        c.g[A1][0] = idx as u64;
        c.g[A2][0] = (DATA + 0x1000) as u64;
        c.g[A3][0] = (DATA + 0x1008) as u64;
        let mode = schedule(c, &mut r, seed, 0x0036_8170);
        if mode != Events::Off {
            c.next_event = c.cycles;
        }
        mode
    }

    #[test]
    fn tex_man_emit_image_upload_paths() {
        let mut totals = std::collections::BTreeSet::new();
        for seed in 0..240 {
            let mut c = fresh();
            oc1062_upload_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ssx3_ee::s12::f_00368170__generated);
            totals.insert(c.cycles - before);
        }
        assert!(totals.len() >= 8, "only {} distinct paths", totals.len());
    }

    // LensFX_InitFlareSet: callees the flare constructor stub and SetDefaultFlares.
}
