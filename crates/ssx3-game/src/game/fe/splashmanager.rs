//! `src/fe/splashmanager.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Splash manager.

// ---------------------------------------------------------------------------
// Tick rate helpers for the lens particles.

/// `cSplashManager` fields used by the update.
mod splash {}

/// Direct callees of the splash manager update.
mod callee {}

/// `gp + off` (a `.lit4` constant or a global).
#[inline(always)]
pub(crate) fn gpo(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

// ----------------------------------------------------- cSplashManager_Render

pub(crate) mod oc230_splash {}

// ---------------------------------------------------------------------------
// cSplashManager_AddSplashAllViews (0x2f4118)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) use crate::game::ai::ai::rider_cruise_sub_handle_input;

    // -- 0x00131620 RiderCruiseSub_HandleInput --------------------------------

    pub(crate) mod cruise_input {
        use super::*;
        use crate::difftest::fakes::{FAKE, fake_call, machine};
        use crate::difftest::{DATA, GAME_GP, Rng, check, elf_image, put_vec};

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
        /// The static animation table (28-byte entries; `+0` the kind
        /// `AnimController_GetLayerAnimEntry` returns).
        const ANIM_TABLE: u32 = 0x0044_6990;
        const BE_INTERFACES: u32 = 0x0053_08a8;
        /// "No animation" (kind 0 without a table lookup).
        const NO_ANIM: u32 = 0x1b6;
        const FAKE_BE: u32 = FAKE;
        /// The controller's "current animation kind": 0x207 makes
        /// `AnimController_PlayAnim` stop early.
        const FAKE_ANIM_KIND: u32 = FAKE + 0x10;

        fn f(x: f32) -> u32 {
            x.to_bits()
        }

        fn miss(c: &mut Cpu, target: u32) {
            fake_call(c, target);
            if target == FAKE_ANIM_KIND {
                c.g[V0][0] = 0x207;
            }
        }

        /// A 6-bit signed stick field: centred a third of the time.
        fn axis(r: &mut Rng) -> u32 {
            if r.next_u32() % 3 == 0 {
                0
            } else {
                r.next_u32() & 0x3f
            }
        }

        /// A float that is 0 a third of the time.
        fn maybe0(r: &mut Rng, range: f32) -> u32 {
            if r.next_u32() % 3 == 0 {
                0
            } else {
                r.f32(range)
            }
        }

        fn setup(c: &mut Cpu, seed: u32) {
            let mut r = machine(c, seed, 0x0013_1620, 0);
            let r = &mut r;
            c.hooks.miss = miss;
            elf_image(c);
            let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
            // The behaviour library and the world chain (as in the spin
            // sub-state's fixture).
            w(c, GAME_GP - 0x1f04, BE_LIBRARY);
            w(c, GAME_GP - 0x1efc, 0);
            w(c, BE_INTERFACES, BE_OBJ);
            w(c, BE_OBJ + 4, BE_VT);
            w(c, BE_VT + 0xc, FAKE_BE);
            w(c, GAME_GP - 0x848, WORLD);
            w(c, WORLD + 0x84, WORLD_84);
            w(c, WORLD_84 + 0x44, WORLD_TABLE);

            // The pad: never reset (12) or the cheat jump (14); the other
            // buttons and the axes at random.
            let buttons = (r.next_u32() & !0xfff0_5000) | axis(r) << 20 | axis(r) << 26;
            let sticks = axis(r) | axis(r) << 6 | (r.next_u32() & 0xffff_f000);
            w(c, PAD, buttons);
            w(c, PAD + 4, sticks);
            w(c, THIS, RIDER);

            // The rider: main state 2 (not in the air: no airborne switch,
            // no rail search), racing (finish timer -1), jump re-armed (no
            // prewind), board-press blocked (+0x328 = 3), no timed event,
            // the idle clock at 0.
            w(c, RIDER + 0x77c, STATE);
            w(c, STATE + 0xde0, 2);
            w(c, RIDER + 0x470, f(-1.0));
            w(c, RIDER + 0x360, f(1.0));
            w(c, RIDER + 0x328, 3 + r.next_u32() % 2);
            w(c, RIDER + 0x358, 0);
            w(c, RIDER + 0x35c, 0);
            w(c, RIDER + 0x784, CTRL);
            w(c, RIDER + 0x788, ANIM_STATE);
            w(c, RIDER + 0x790, METRIX);
            w(c, RIDER + 0x860, OVERLAPS);
            w(c, RIDER + 0x304, 3);
            w(c, RIDER + 0x2f4, r.next_u32() % 10);
            w(c, RIDER + 0x86c, 0);
            w(c, RIDER + 0x28c, maybe0(r, 1.0));
            w(c, RIDER + 0x298, maybe0(r, 1.0));
            // The fields the animation choice reads.
            let speed = (r.next_u32() % 2600) as f32;
            let turn = maybe0(r, 1.6);
            let spin = maybe0(r, 1.0);
            // Backwards only when `Rider_TurnAroundIfBackward` (spin speed 0)
            // gives up on its own (turn != 0): it would rebuild the matrix.
            let backwards = (turn != 0 || spin != 0) && r.next_u32() % 3 == 0;
            put_vec(c, RIDER + 0x1e0, [f(speed * 0.6), f(speed * 0.8), 0, 0]);
            let s = if backwards { -1.0 } else { 1.0 };
            put_vec(
                c,
                RIDER + 0x3a0,
                [f(0.6 * s), f(0.8 * s), 0, f(r.next_u32() as f32 * 1e-9)],
            );
            w(c, RIDER + 0x214, turn);
            w(c, RIDER + 0x2dc, spin);
            w(c, RIDER + 0x1f0, maybe0(r, 1.0));
            w(c, RIDER + 0x1fc, maybe0(r, 1.0));
            w(c, RIDER + 0x220, maybe0(r, 1.0));
            w(c, RIDER + 0x3b8, maybe0(r, 1.0));
            w(c, RIDER + 0x320, r.next_u32() % 2);
            w(
                c,
                RIDER + 0x438,
                [2, 3, 4, 4, 0, 1][(r.next_u32() % 6) as usize],
            );
            put_vec(c, RIDER + 0x180, [f(1.0), 0, 0, 0]);
            put_vec(c, ANIM_STATE + 0x20, [f(-1.0), 0, 0, 0]);
            w(c, METRIX + 0x14, r.f32(1.0));

            // The animation controller: layers 0/1 idle ("no animation"),
            // layer 2 on 0x16, 0x15, a choice result (0x5..0x11) or another
            // id, whose table kind is 10, 5 or other.
            let id = match r.next_u32() % 5 {
                0 => 0x16,
                1 => 0x15,
                2 => 0x200,
                _ => 0x5 + r.next_u32() % 0xd,
            };
            w(c, CTRL, NO_ANIM);
            w(c, CTRL + 4, NO_ANIM);
            w(c, CTRL + 8, id);
            const KINDS: [u32; 5] = [10, 5, 0, 2, 0];
            w(
                c,
                ANIM_TABLE + id * 0x1c,
                KINDS[(r.next_u32() % 5) as usize],
            );
            w(c, CTRL + 0x1c, f(1.0));
            w(c, CTRL + 0x50, SEQ_LISTS);
            w(c, CTRL + 0x58, CTRL_VT);
            w(c, CTRL_VT + 0x24, FAKE_ANIM_KIND);
            for layer in 0..3 {
                w(c, SEQ_LISTS + 8 * layer + 4, SEQ);
            }
            w(c, SEQ + 0xc0, r.next_u32() % 2);

            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(PAD);
            // The generated body (no override slot yet) dispatches on `pc`.
            c.pc = 0x0013_1620;
        }

        /// `RiderCruiseSub_HandleInput` against the generated body: random
        /// pad input (handplant attempts, jumps, tweaks, boosts), moving
        /// forward or backwards at speeds around every threshold, turning or
        /// not, every surface class and layer-2 animation (0x16, 0x15, kinds
        /// 10 and 5, the choice results), with the real callees on short
        /// paths (no state change: the rider is never airborne, re-armed,
        /// board-press blocked, racing).
        #[test]
        fn rider_cruise_sub_handle_input_matches() {
            check(
                ssx3_ee::s00::f_00131620__generated,
                rider_cruise_sub_handle_input,
                300,
                &setup,
            );
        }
    }

    // -- 0x002f3e28 cSplashManager_Render -------------------------------------

    // ----------------------------------------- cSplashManager_AddSplashAllViews

    // ---- cSplashManager_InitDrop / InitCrystal --------------------------
}
