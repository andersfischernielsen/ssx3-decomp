//! `src/visualfx/boardwakefx.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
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

    pub(crate) use crate::game::ai::ai::rider_spin_sub_handle_input;

    // -- 0x00133308 RiderSpinSub_HandleInput -------------------------------

    pub(crate) mod spin_input {
        use super::*;
        use crate::difftest::fakes::{fake_call, machine, FAKE};
        use crate::difftest::{check, elf_image, put_vec, Rng, DATA, GAME_GP};

        /// The objects (zeroed RAM except the fields written below).
        const THIS: u32 = DATA + 0x5_0000;
        const PAD: u32 = DATA + 0x5_0100;
        const RIDER: u32 = DATA + 0x5_1000;
        const STATE: u32 = DATA + 0x5_2000;
        const CTRL: u32 = DATA + 0x5_3000;
        const CTRL_VT: u32 = DATA + 0x5_3100;
        const SEQ_LISTS: u32 = DATA + 0x5_3200;
        const SEQ: u32 = DATA + 0x5_3300;
        const ANIM_STATE: u32 = DATA + 0x5_4000;
        const METRIX: u32 = DATA + 0x5_5000;
        const OVERLAPS: u32 = DATA + 0x5_6000;
        const BE_LIBRARY: u32 = DATA + 0x5_7000;
        const BE_OBJ: u32 = DATA + 0x5_7100;
        const BE_VT: u32 = DATA + 0x5_7200;
        const WORLD: u32 = DATA + 0x5_8000;
        const WORLD_84: u32 = DATA + 0x5_8100;
        const WORLD_TABLE: u32 = DATA + 0x5_8200;
        /// The static animation table (28-byte entries; `+0` the entry kind
        /// `AnimController_GetLayerAnimEntry` returns).
        const ANIM_TABLE: u32 = 0x0044_6990;
        /// The behaviour library's interface objects (`BELibrary_GetInterface`).
        const BE_INTERFACES: u32 = 0x0053_08a8;
        /// Fake methods: the behaviour interface getter, and the controller's
        /// "current animation kind" (answers 0x207: `PlayAnim` and
        /// `GetCurrentAnimLength` stop there).
        const FAKE_BE: u32 = FAKE;
        const FAKE_ANIM_KIND: u32 = FAKE + 0x10;

        fn f(x: f32) -> u32 {
            x.to_bits()
        }

        /// The fake hook: the animation-kind method answers 0x207.
        fn miss(c: &mut Cpu, target: u32) {
            fake_call(c, target);
            if target == FAKE_ANIM_KIND {
                c.g[V0][0] = 0x207;
            }
        }

        /// A 6-bit signed stick field: centred half of the time.
        fn axis(r: &mut Rng) -> u32 {
            if r.next_u32() % 2 == 0 {
                0
            } else {
                r.next_u32() & 0x3f
            }
        }

        /// An angle-like float: 0, a half / whole turn, or random.
        fn angle(r: &mut Rng) -> u32 {
            match r.next_u32() % 6 {
                0 | 1 => 0,
                2 => f(std::f32::consts::PI),
                3 => f(-std::f32::consts::PI),
                4 => f(2.0 * std::f32::consts::PI),
                _ => r.f32(7.0),
            }
        }

        fn setup(c: &mut Cpu, seed: u32) {
            let mut r = machine(c, seed, 0x0013_3308, 6);
            let r = &mut r;
            c.hooks.miss = miss;
            elf_image(c);
            let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
            // Runtime-computed globals past the image (gp+0x1ba0..): half
            // turn, epsilon, lean limits, gains, full turns, clamp.
            for (off, v) in [
                (0x1ba0, std::f32::consts::PI),
                (0x1ba4, 0.01),
                (0x1ba8, 0.6),
                (0x1bac, 0.5),
                (0x1bb0, 0.3),
                (0x1bb4, 2.0 * std::f32::consts::PI),
                (0x1bb8, 2.0 * std::f32::consts::PI),
                (0x1bbc, 1.0),
            ] {
                w(c, GAME_GP + off, f(v));
            }
            // The behaviour library: the singleton exists, interface 0 is an
            // object whose getter is a fake; the character tables give a
            // divisor (character 0 of player 0).
            w(c, GAME_GP - 0x1f04, BE_LIBRARY);
            w(c, GAME_GP - 0x1efc, 0);
            w(c, BE_INTERFACES, BE_OBJ);
            w(c, BE_OBJ + 4, BE_VT);
            w(c, BE_VT + 0xc, FAKE_BE);
            c.bus.write8(0x0053_08e2, 10);
            c.bus.write8(0x0053_08e4, 10);
            // The world chain `Rider_TryAirReverse` reads (entry 0: zero).
            w(c, GAME_GP - 0x848, WORLD);
            w(c, WORLD + 0x84, WORLD_84);
            w(c, WORLD_84 + 0x44, WORLD_TABLE);

            // The pad: never the reset bit (12); the other buttons, the
            // trick byte and the axes at random, centred often. Every third
            // seed has no lean input at all (and no lean): the animation
            // choice at the end runs only then.
            let calm = seed % 3 == 0;
            let buttons = (r.next_u32() & !0x3f00_1000) | axis(r) << 24;
            let mut sticks = axis(r) | axis(r) << 6 | axis(r) << 12 | (r.next_u32() & 3) << 18;
            sticks |= r.next_u32() & 0xfff0_0000;
            if calm {
                sticks &= !0x000f_ffc0;
            }
            w(c, PAD, buttons);
            w(c, PAD + 4, sticks);

            // The spin sub-state.
            w(c, THIS + 0x0, r.next_u32() % 5); // MODE
            w(c, THIS + 0x4, 6); // trick state: `UpdateTrick` only reads the layer
            w(c, THIS + 0x8, r.next_u32());
            w(c, THIS + 0xc, r.next_u32() % 5); // PHASE
            let spin_target = angle(r);
            let flip_target = angle(r);
            w(c, THIS + 0x10, flip_target);
            w(c, THIS + 0x14, spin_target);
            w(
                c,
                THIS + 0x18,
                if r.next_u32() % 2 == 0 {
                    flip_target
                } else {
                    angle(r)
                },
            );
            w(
                c,
                THIS + 0x1c,
                if r.next_u32() % 2 == 0 {
                    spin_target
                } else {
                    angle(r)
                },
            );
            for off in [0x20, 0x24, 0x30, 0x34] {
                w(c, THIS + off, r.f32(10.0));
            }
            let (lean_x, lean_y) = if calm { (0, 0) } else { (angle(r), angle(r)) };
            w(c, THIS + 0x28, lean_x);
            w(c, THIS + 0x2c, lean_y);
            w(c, THIS + 0x38, r.f32(8.0));
            w(c, THIS + 0x3c, r.f32(8.0));
            w(c, THIS + 0x44, r.next_u32() % 2);
            for off in [0x48, 0x4c, 0x50, 0x54] {
                w(
                    c,
                    THIS + off,
                    if r.next_u32() % 3 == 0 { 0 } else { r.f32(1.0) },
                );
            }
            w(c, THIS + 0x58, RIDER);

            // The rider: in the air (main state 2: no rail or handplant
            // search), no boost (`Rider_AddBoost` returns at once).
            w(c, RIDER + 0x77c, STATE);
            w(c, STATE + 0xde0, 2);
            w(c, RIDER + 0x784, CTRL);
            w(c, RIDER + 0x788, ANIM_STATE);
            w(c, RIDER + 0x790, METRIX);
            w(c, RIDER + 0x860, OVERLAPS);
            w(c, RIDER + 0x304, 3);
            w(c, RIDER + 0x2f4, r.next_u32() % 10);
            w(c, RIDER + 0x86c, 0);
            w(c, RIDER + 0xb34, 1 + r.next_u32() % 5);
            w(c, RIDER + 0x2dc, r.f32(5.0));
            w(c, RIDER + 0x2e0, r.f32(5.0));
            w(
                c,
                RIDER + 0x2ec,
                if r.next_u32() % 2 == 0 { 0 } else { r.f32(1.0) },
            );
            w(c, RIDER + 0x320, r.next_u32() % 2);
            w(c, RIDER + 0x324, r.next_u32() % 2);
            w(
                c,
                RIDER + 0x28c,
                if r.next_u32() % 3 == 0 { 0 } else { r.f32(1.0) },
            );
            w(
                c,
                RIDER + 0x298,
                if r.next_u32() % 3 == 0 { 0 } else { r.f32(1.0) },
            );
            // `Rider_TryAirReverse` (anim kinds 1 and 3) gives up: the
            // rider's up vector points against the reference.
            put_vec(c, RIDER + 0x180, [f(1.0), 0, 0, 0]);
            put_vec(c, ANIM_STATE + 0x20, [f(-1.0), 0, 0, 0]);
            w(c, ANIM_STATE + 0xac, r.next_u32() % 4);
            w(c, ANIM_STATE + 0x98, r.f32(2.0));
            w(c, ANIM_STATE + 0xa0, r.f32(2.0));
            // The metrix: zeroed (no trick to announce); the spin flag.
            w(c, METRIX + 0x14, r.f32(1.0));

            // The animation controller: layer 2 plays `id` (spin poses
            // 0x10d..0x128, 0x11f, 0x120, 0x131, tweaks, "none"), whose
            // table kind is a trick (0x12..0x14), 2, 9 or other.
            const IDS: [u32; 6] = [0x11f, 0x120, 0x131, 0x129, 0x1b6, 0x200];
            let id = if r.next_u32() % 2 == 0 {
                0x10d + r.next_u32() % 0x1c
            } else {
                IDS[(r.next_u32() % 6) as usize]
            };
            const KINDS: [u32; 7] = [0x12, 0x13, 0x14, 2, 2, 9, 0];
            w(
                c,
                ANIM_TABLE + id * 0x1c,
                KINDS[(r.next_u32() % 7) as usize],
            );
            w(c, CTRL + 8, id);
            w(c, CTRL + 0x1c, f(1.0));
            w(c, CTRL + 0x50, SEQ_LISTS);
            w(c, CTRL + 0x58, CTRL_VT);
            w(c, CTRL_VT + 0x24, FAKE_ANIM_KIND);
            w(c, SEQ_LISTS + 0x14, SEQ);
            w(c, SEQ + 0xc0, r.next_u32() % 2);

            // Rare paths made common (on top of the random state, all with
            // no lean and no trick on the layer):
            match seed % 9 {
                // The spin settles this tick (phase 1 → 2, stick centred,
                // rotation at its targets): the landing-blend jump table on
                // a spin pose (or the default).
                3 => {
                    w(c, THIS + 0xc, 1);
                    w(c, PAD, buttons & !0x3f00_0000);
                    w(c, PAD + 4, sticks & !0x3f);
                    w(c, THIS + 0x18, flip_target);
                    w(c, THIS + 0x1c, spin_target);
                    w(c, THIS + 0x54, f(10.0));
                    let id = if seed % 2 == 0 {
                        0x10d + r.next_u32() % 0x1c
                    } else {
                        0x200
                    };
                    w(c, CTRL + 8, id);
                    w(c, ANIM_TABLE + id * 0x1c, if seed % 4 == 1 { 0 } else { 2 });
                }
                // A further half turn queued in phase 1 with the layer on a
                // kind-2 entry: the flip-pose choice.
                6 => {
                    w(c, THIS + 0xc, 1);
                    w(c, THIS + 0x44, 1);
                    let id = 0x10d + r.next_u32() % 0x1c;
                    w(c, CTRL + 8, id);
                    w(c, ANIM_TABLE + id * 0x1c, 2);
                }
                _ => {}
            }

            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(PAD);
            // The generated body (no override slot yet) dispatches on `pc`:
            // enter at the start.
            c.pc = 0x0013_3308;
        }

        /// `RiderSpinSub_HandleInput`: every hold mode and spin phase,
        /// centred and pushed stick axes, targets reached or not, with and
        /// without a trick on the layer, the animation choices (including
        /// the landing-blend jump table) and fake callees that unwind.
        #[test]
        fn rider_spin_sub_handle_input_matches() {
            check(
                ssx3_ee::s01::f_00133308__generated,
                rider_spin_sub_handle_input,
                300,
                &setup,
            );
        }
    }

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
