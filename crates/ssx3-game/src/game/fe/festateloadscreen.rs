//! `src/fe/festateloadscreen.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees the generator emitted as direct calls (the readable alias, which
// dispatches through the override slot) and as cross-shard `call_indirect`s.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Game-state constructors. Each installs two vtables back to back (only the
// second survives at the same slot), clears the global game-state pointer at
// `gp-0x488`, and fills a small set of state words.

// ---------------------------------------------------------------------------
// Screen rendering.

// ---------------------------------------------------------------------------
// Game state.

// ---------------------------------------------------------------------------
// `GameStateFinish_Exit` (0x234008): restore the default camera on every
// rider, then arm the script engine's skip delay/list and set the finish
// state.

// ---------------------------------------------------------------------------
// Load screen, avalanche init, menu cursor, transition and standings helpers.

// ---------------------------------------------------------------------------
// GameState_SaveState (0x233af0)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// GameStatePreRaceLoad_SaveState (0x234990).

// ------------------------------------------------ GameStateFinish_SaveState

// ---------------------------------------------------------------------------
// cFELoadScreen_Load (0x233438)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFELoadScreen_LoadPictures (0x233640)
// ---------------------------------------------------------------------------

/// `GameState_LoadState(self, obj)` (0x233b28): the load-state hook of a
/// game state. `obj` is the loader; its vtable (`*obj`) holds a half-word
/// offset at `+0x10` (added to `obj` to make the `this` of the call) and the
/// function at `+0x14`, called with `(this, self, 4)`.
pub fn game_state_load_state(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x10);
        c.g[A3][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        c.g[A1][0] = c.g[A0][0];
        c.g[A2][0] = 0x4;
        let obj = c.g[A3][0] as u32;
        c.g[V1][0] = c.lw(obj);
        let vt = c.g[V1][0] as u32;
        c.g[A0][0] = c.lh(vt.wrapping_add(0x10));
        c.g[V0][0] = c.lw(vt.wrapping_add(0x14));
        let target = c.g[V0][0] as u32;
        c.g[A0][0] = sx(obj.wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0023_3b50)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // ------------------------------------------------------------- AI / riders

    // ------------------------------------------------------------------
    // Game state.

    use crate::difftest::elf_image;
    use crate::difftest::fakes::LOG_RESULTS;

    // ------------------------------------------------------------ fixture.
    //
    // The functions here are BE/game-state glue: they walk a graph of game
    // objects (world, game, replay, game-mode manager, BE interfaces) and call
    // already ported and generated helpers. The fixture is a small, acyclic
    // object graph: level 2 holds small integers only, level 1 holds small
    // integers or pointers to level 2, so a dereference chain always ends and
    // no list or counter runs away. The BE interfaces come from the fake
    // calls (`BELibrary_GetInterface` ends in a vtable call the fakes answer
    // with a level-1 pointer).

    pub(crate) const OC444_L1: u32 = DATA;

    pub(crate) const OC444_L2: u32 = DATA + 0x4000;

    pub(crate) const OC444_WORLD: u32 = DATA + 0x8000;

    /// The test object most functions take as `self` (0x1000 bytes).
    pub(crate) const OC444_OBJ: u32 = DATA + 0x9000;

    /// A second object (stream, stats, texture data; 0x1000 bytes).
    pub(crate) const OC444_OBJ2: u32 = DATA + 0xa000;

    pub(crate) const OC444_GAME: u32 = DATA + 0xb000;

    pub(crate) const OC444_REPLAY: u32 = DATA + 0xb400;

    pub(crate) const OC444_AI: u32 = DATA + 0xb800;

    pub(crate) const OC444_GM: u32 = DATA + 0xc000;

    pub(crate) const OC444_SCRIPT: u32 = DATA + 0xc800;

    pub(crate) const OC444_ASYNC: u32 = DATA + 0xd000;

    pub(crate) const OC444_HANDLER: u32 = DATA + 0xd800;

    pub(crate) const OC444_VTABLE: u32 = DATA + 0xdc00;

    /// `D_005305B0`: the BE profile and race table (rider slots at +0..+0xc).
    pub(crate) const OC444_RACEDB: u32 = 0x0053_05b0;

    /// `cBENewRaceInterface_newRace` (`D_00535BC8`).
    pub(crate) const OC444_NEWRACE: u32 = 0x0053_5bc8;

    /// A word of the fixture graph: a small integer or a pointer into `base`.
    pub(crate) fn oc444_word(r: &mut Rng, base: u32) -> u32 {
        if r.next_u32() % 3 == 0 {
            base + (r.next_u32() & 0x3ff0)
        } else {
            r.next_u32() % 6
        }
    }

    /// `words` small integers (0..6) from `base`.
    pub(crate) fn oc444_small(c: &mut Cpu, r: &mut Rng, base: u32, words: u32) {
        for i in 0..words {
            let v = r.next_u32() % 6;
            c.bus.write32(base + 4 * i, v);
        }
    }

    /// The machine every test starts from: game image, fake calls, the object
    /// graph described above, the BE singletons and the race tables.
    pub(crate) fn oc444_env(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        elf_image(c);
        for i in 0..0x1000u32 {
            let v = r.next_u32() % 6;
            c.bus.write32(OC444_L2 + 4 * i, v);
        }
        for i in 0..0x1000u32 {
            let w = oc444_word(&mut r, OC444_L2);
            c.bus.write32(OC444_L1 + 4 * i, w);
        }
        for n in 0..8u32 {
            let p = OC444_L1 + (r.next_u32() & 0x3ff0);
            c.bus.write32(LOG_RESULTS + 4 * n, p);
        }
        for base in [
            OC444_WORLD,
            OC444_OBJ,
            OC444_OBJ2,
            OC444_GAME,
            OC444_REPLAY,
            OC444_AI,
            OC444_GM,
            OC444_SCRIPT,
            OC444_ASYNC,
        ] {
            oc444_small(c, &mut r, base, 0x100);
        }
        oc444_small(c, &mut r, OC444_OBJ, 0x400);
        oc444_small(c, &mut r, OC444_OBJ2, 0x400);
        // World -> game -> (replay, AI, ...), game-mode manager, FE async.
        c.bus.write32(OC444_WORLD + 0x84, OC444_GAME);
        c.bus.write32(OC444_WORLD + 0xc0, OC444_GM);
        c.bus.write32(OC444_WORLD + 0x11c, OC444_ASYNC);
        c.bus.write32(OC444_GAME + 0xc, OC444_AI);
        c.bus.write32(OC444_GAME + 0x28, OC444_REPLAY);
        let replay_mode = [0, 3, 10, 0][r.next_u32() as usize % 4];
        c.bus.write32(OC444_REPLAY, replay_mode);
        let ai_count = r.next_u32() % 4;
        c.bus.write32(OC444_AI + 0x7c, ai_count);
        for i in 0..4u32 {
            c.bus.write32(OC444_AI + 0x40 + 4 * i, OC444_L2 + 0x40 * i);
        }
        let gm_total = 3 + r.next_u32() % 3;
        c.bus.write32(OC444_GM + 0x10, gm_total);
        let gm_humans = r.next_u32() % 3;
        c.bus.write32(OC444_GM + 0x14, gm_humans);
        let gm_flag = r.next_u32() % 2;
        c.bus.write32(OC444_GM + 0x98, gm_flag);
        c.bus.write32(OC444_GM + 0x9c, r.next_u32() % 2);
        // gp singletons.
        for off in [
            0x1e74u32,
            0x2a90,
            0x304,
            0xce8,
            0xffff_e138,
            0xffff_fdfc,
            0xffff_fa4c,
            0xffff_f7b4,
            0xffff_f7ac,
        ] {
            let w = oc444_word(&mut r, OC444_L1);
            c.bus.write32(GAME_GP.wrapping_add(off), w);
        }
        c.bus.write32(GAME_GP - 0x848, OC444_WORLD);
        c.bus.write32(GAME_GP - 0x84c, OC444_SCRIPT);
        c.bus.write32(GAME_GP - 0x488, OC444_GAME);
        c.bus.write32(GAME_GP - 0x1f04, OC444_L1 + 0x3000);
        c.bus.write32(GAME_GP - 0x1efc, 0);
        let map_state = r.next_u32() % 2;
        c.bus.write32(GAME_GP - 0xb54, map_state);
        let map_style = r.next_u32() % 4;
        c.bus.write32(GAME_GP - 0xb5c, map_style);
        // Race tables: BE rider -> profile, profile slots, race setup.
        oc444_small(c, &mut r, OC444_RACEDB, 0x18);
        oc444_small(c, &mut r, OC444_NEWRACE, 0x14);
        for k in 0..4u32 {
            let p = r.next_u32() % 3;
            c.bus.write32(OC444_RACEDB + 4 * k, p);
        }
        for p in 0..3u32 {
            let slot = 0x0053_5b20 + 0x1c * p;
            let unused = if r.next_u32() % 6 == 0 { u32::MAX } else { 0 };
            c.bus.write32(slot + 0xc, unused);
            let bits = r.next_u32();
            c.bus.write32(slot + 0x10, bits & 1);
            c.bus.write8(slot + 0x11, (bits >> 8) as u8 % 4);
        }
        let racedb_mode = [0u8, 5, 4, 1, 2, 3][r.next_u32() as usize % 6];
        c.bus.write8(OC444_RACEDB + 0x48, racedb_mode);
        let racedb_flag = (r.next_u32() % 5 == 0) as u8;
        c.bus.write8(OC444_RACEDB + 0x49, racedb_flag);
        c.bus.write8(OC444_NEWRACE + 0x48, (r.next_u32() % 7) as u8);
        c.bus.write8(OC444_NEWRACE + 0x49, (r.next_u32() % 2) as u8);
        c.bus
            .write8(OC444_NEWRACE + 0x4a, (r.next_u32() % 12) as u8);
        let humans = r.next_u32() % 4;
        c.bus.write32(OC444_NEWRACE + 0x34, humans);
        oc444_small(c, &mut r, 0x0053_5c18, 0x280);
        oc444_small(c, &mut r, 0x0053_6640, 0x40);
        // Game-mode handlers: vtable slot at +0x44 is a fake method.
        c.bus.write32(OC444_VTABLE + 0x40, 0);
        c.bus.write32(OC444_VTABLE + 0x44, FAKE);
        c.bus.write32(OC444_HANDLER, OC444_VTABLE);
        for h in 0..4u32 {
            c.bus.write32(0x0053_6668 + 4 * h, OC444_HANDLER);
        }
        let aux = r.next_u32() % 2;
        c.bus.write32(0x0053_66a8, aux);
        r
    }

    // ----------------------------------- GameModule_QuitToLoadScreen etc.

    /// The setup of the three load-state functions: `self` in a0, the loader
    /// object pointer in a1 whose vtable has a half-word offset and the fake
    /// call target (outside the table: the machine's miss hook).
    pub(crate) fn load_state_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = machine(c, seed, salt, 8);
        let this = DATA + 0x1000;
        let slot = DATA + 0x2000;
        let obj = DATA + 0x3000;
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(slot);
        c.bus.write32(slot, obj);
        c.bus.write16(obj + 0x10, (r.next_u32() & 0xffff) as u16);
        c.bus.write32(obj + 0x14, fakes::FAKE);
    }

    #[test]
    fn game_state_load_state_matches() {
        check(
            ee::s06::f_00233b28__generated,
            game_state_load_state,
            300,
            &|c, seed| load_state_setup(c, seed, 0x233b28),
        );
    }
}
