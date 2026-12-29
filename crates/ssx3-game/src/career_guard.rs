//! Keeps plugin events out of the player's career (`docs/plugins.md`, "Career
//! and saves").
//!
//! A plugin event runs on its template native event (say ARA1), so the game
//! would record its result as that event's: high-score table, best times,
//! medals, rewards and unlocks, which the next save writes to the memory card.
//! While a plugin event is the one being played (`event_boot::plugin_event_active`)
//! the hooks here skip those writes and keep the rest of the flow: the race
//! result is still stored for the results screen, Restart, Next Event and Quit
//! work as always. An event opts out with `career = true` in its manifest, a
//! code plugin with [`set_career_allowed`] (from its event listener's `started`).
//!
//! Hooks (installed only when plugins add events; the game without plugins runs
//! its own code, bit for bit):
//!
//! | function | guarded behaviour |
//! | --- | --- |
//! | `BEScoreInt_SubmitRaceResult` 0x154ab8 (via `GameModeMan_OnRiderFinished` 0x238358) | copies the rider's race stats into the score object (the results screen reads them), best = 0, rank = -1; no best stats, no high-score table, no records, no profile score |
//! | `BEScoreInt_SubmitPlacement` 0x154ee8 | stores the place for the results screen; no event-result messages, no medal, no reward |
//! | `BERewardInt_GrantReward` 0x159cd0 (mountain conquered award in `OnRiderFinished`) | nothing granted |
//! | `BERewardInt_OnCollectibleCollected` 0x1599a0, `OnMissionCompleted` 0x159b08 | nothing recorded |
//!
//! The card is written from the career RAM (`BESaveInt_BuildProfileSave`,
//! `BuildSystemSave`), so a save made while or after a plugin event writes what
//! the career was before it. Nothing writes the card on its own in these flows.

use std::sync::atomic::{AtomicBool, Ordering};

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_plugin::hooks::Prev;

use crate::event_boot::call;

const SUBMIT_RACE_RESULT: u32 = 0x0015_4ab8;
const SUBMIT_PLACEMENT: u32 = 0x0015_4ee8;
const GRANT_REWARD: u32 = 0x0015_9cd0;
const ON_COLLECTIBLE: u32 = 0x0015_99a0;
const ON_MISSION: u32 = 0x0015_9b08;
const GET_RIDER_PROFILE: u32 = 0x0014_a0e0;

/// The score object: `best[2]` at +0x10, `rank[2]` at +0x18, two slots at +0x20
/// (0xb0 each: 0xac bytes of race stats, then the place).
const SLOT_BASE: u32 = 0x20;
const SLOT_SIZE: u32 = 0xb0;
const STATS_SIZE: u32 = 0xac;
const PLACE: u32 = 0xac;

static ALLOWED: AtomicBool = AtomicBool::new(false);

/// The plugin event being played may write the template's career record (the
/// guard is off until the event ends). Reset when the event ends.
pub fn set_career_allowed(allowed: bool) {
    ALLOWED.store(allowed, Ordering::Relaxed);
}

/// Career writes are skipped now: a plugin event is being played and did not
/// opt out.
pub fn guarded() -> bool {
    #[cfg(test)]
    if let Some(g) = tests::FORCE.with(|f| f.get()) {
        return g;
    }
    decide(
        crate::event_boot::plugin_event_active(),
        ALLOWED.load(Ordering::Relaxed),
    )
}

/// A plugin event is active and did not opt out.
fn decide(active: bool, allowed: bool) -> bool {
    active && !allowed
}

static RACE_RESULT: Prev = Prev::new();
static PLACEMENT: Prev = Prev::new();
static REWARD: Prev = Prev::new();
static COLLECTIBLE: Prev = Prev::new();
static MISSION: Prev = Prev::new();

/// Install the hooks (call once at boot, only when the plugins add events).
pub fn install() {
    if crate::plugin_host::catalog().events.is_empty() {
        return;
    }
    chain(SUBMIT_RACE_RESULT, submit_race_result, &RACE_RESULT);
    chain(SUBMIT_PLACEMENT, submit_placement, &PLACEMENT);
    chain(GRANT_REWARD, skip_when_guarded, &REWARD);
    chain(ON_COLLECTIBLE, skip_collectible, &COLLECTIBLE);
    chain(ON_MISSION, skip_mission, &MISSION);
}

fn chain(addr: u32, f: ssx3_ee_rt::funcs::GuestFn, prev: &Prev) {
    let was = ssx3_ee::get_override(addr).expect("career guard: no function to wrap");
    prev.set_for_host(was);
    assert!(
        ssx3_ee::set_override(addr, f),
        "career guard: {addr:#x} has no override slot (hookable.txt)"
    );
}

/// The rider's profile index (0 or 1; 2 and up: not a human profile).
fn profile_of(c: &mut Cpu, rider: u32, back: u32) -> Option<u32> {
    call(c, GET_RIDER_PROFILE, &[rider], back).ok()?;
    Some(c.g[V0][0] as u32)
}

/// Return from a hook that replaced its function: `v0` as given.
fn leave(c: &mut Cpu, back: u32, v0: u64) {
    c.g[RA][0] = back as u64;
    c.g[V0][0] = v0;
    c.pc = back;
}

/// `(self, rider, stats, score)`: the stats go where the results screen reads
/// them; nothing persistent is touched.
fn submit_race_result(c: &mut Cpu) {
    if !guarded() {
        eprintln!(
            "[career-guard] race result of rider {} recorded",
            c.g[A1][0] as u32
        );
        return RACE_RESULT.call(c);
    }
    eprintln!(
        "[career-guard] plugin event: race result of rider {} kept out of the career",
        c.g[A1][0] as u32
    );
    let (this, rider, stats) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
    let back = c.g[RA][0] as u32;
    let Some(p) = profile_of(c, rider, back) else {
        return;
    };
    if p < 2 {
        let slot = this + SLOT_BASE + p * SLOT_SIZE;
        for i in 0..STATS_SIZE {
            let b = c.bus.read8(stats + i);
            c.bus.write8(slot + i, b);
        }
        c.bus.write32(slot + PLACE, u32::MAX);
        c.bus.write32(this + 0x10 + 4 * p, 0);
        c.bus.write32(this + 0x18 + 4 * p, u32::MAX);
    }
    leave(c, back, 0);
}

/// `(self, rider, place, score)`.
fn submit_placement(c: &mut Cpu) {
    if !guarded() {
        eprintln!(
            "[career-guard] placement of rider {} recorded",
            c.g[A1][0] as u32
        );
        return PLACEMENT.call(c);
    }
    eprintln!(
        "[career-guard] plugin event: placement of rider {} kept out of the career",
        c.g[A1][0] as u32
    );
    let (this, rider, place) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
    let back = c.g[RA][0] as u32;
    let Some(p) = profile_of(c, rider, back) else {
        return;
    };
    if p < 2 {
        c.bus
            .write32(this + SLOT_BASE + p * SLOT_SIZE + PLACE, place);
    }
    leave(c, back, 0);
}

fn skip_when_guarded(c: &mut Cpu) {
    if guarded() {
        let back = c.g[RA][0] as u32;
        return leave(c, back, 0);
    }
    REWARD.call(c)
}

fn skip_collectible(c: &mut Cpu) {
    if guarded() {
        let back = c.g[RA][0] as u32;
        return leave(c, back, 0);
    }
    COLLECTIBLE.call(c)
}

fn skip_mission(c: &mut Cpu) {
    if guarded() {
        let back = c.g[RA][0] as u32;
        return leave(c, back, 0);
    }
    MISSION.call(c)
}

/// A career-mode race to run the hooks on.
#[cfg(test)]
mod fixture {
    //! The score functions are BE/game-state glue: they walk a graph of game
    //! objects (world, game, replay, game-mode manager, BE interfaces) and call
    //! already ported and generated helpers. The fixture is a small, acyclic
    //! object graph: level 2 holds small integers only, level 1 holds small
    //! integers or pointers to level 2, so a dereference chain always ends and
    //! no list or counter runs away. The BE interfaces come from the fake
    //! calls (`BELibrary_GetInterface` ends in a vtable call the fakes answer
    //! with a level-1 pointer).

    use ssx3_ee_rt::Cpu;

    use crate::difftest::fakes::{FAKE, LOG_RESULTS, machine};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image};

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
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::Cell;

    use ssx3_ee::s01;

    use super::fixture::{OC444_OBJ, OC444_OBJ2, oc444_env};
    use super::*;
    use crate::difftest::{SP, fresh, run_generated};

    thread_local! {
        /// Forces `guarded()` on this thread (the process-wide state belongs to
        /// the other tests).
        pub(crate) static FORCE: Cell<Option<bool>> = const { Cell::new(None) };
    }

    /// Career memory: the two profiles and the score tables.
    const CAREER: [(u32, u32); 2] = [(0x4a_6ca8, 2 * 0x9b50), (0x53_5c18, 0xa28)];

    fn in_career(a: u32) -> bool {
        CAREER.iter().any(|(s, n)| (*s..*s + *n).contains(&a))
    }

    /// Addresses whose byte differs, the stack frame of the call left out.
    fn changed(before: &[u8], c: &Cpu) -> Vec<u32> {
        let (lo, hi) = (SP as usize - 0x800, SP as usize + 0x40);
        before
            .iter()
            .zip(c.bus.ram.iter())
            .enumerate()
            .filter(|(i, (a, b))| a != b && !(lo..hi).contains(i))
            .map(|(i, _)| i as u32)
            .collect()
    }

    /// Build the fixture machine for one seed: a career-mode race (`b49` = 0)
    /// with `args` set.
    fn machine(
        seed: u32,
        entry: u32,
        args: &dyn Fn(&mut Cpu, &mut crate::difftest::Rng, u32),
    ) -> Box<Cpu> {
        let mut c = fresh();
        let mut r = oc444_env(&mut c, seed, 0xca_ee, 4);
        c.bus.write8(0x0053_05f9, 0);
        args(&mut c, &mut r, seed);
        c.pc = entry;
        c
    }

    /// The guarded `SubmitRaceResult` leaves the career alone, and keeps what
    /// the results screen reads; the original (the control) does write it.
    #[test]
    fn a_plugin_event_keeps_its_race_result_out_of_the_career() {
        let args = |c: &mut Cpu, r: &mut crate::difftest::Rng, seed: u32| {
            c.g[A0][0] = OC444_OBJ as u64;
            c.g[A1][0] = (r.next_u32() % 4) as u64;
            c.g[A2][0] = (OC444_OBJ2 + 4 * (seed % 2)) as u64;
            c.g[A3][0] = [1u64, 59, 600, 5000][seed as usize % 4];
        };
        // Without the oracle (replay, record) the guarded side runs alone: what it writes (the
        // bytes it changed, all inside the score object) and where it returns are its outcome.
        // The live run compared the copied stats with the original's and saw the control.
        if crate::difftest::vectors::replay() {
            use crate::difftest::vectors::{Digest, check_outcome};
            for seed in 0..60 {
                let mut hook = machine(seed, 0x15_4ab8, &args);
                let before = hook.bus.ram.clone();
                FORCE.with(|f| f.set(Some(true)));
                submit_race_result(&mut hook);
                FORCE.with(|f| f.set(None));
                let hook_changes = changed(&before, &hook);
                assert!(
                    hook_changes
                        .iter()
                        .all(|a| (OC444_OBJ + 0x10..OC444_OBJ + 0x180).contains(a)),
                    "seed {seed}: the guard wrote outside the score object: {hook_changes:x?}"
                );
                assert_eq!(
                    hook.pc,
                    crate::difftest::RA,
                    "seed {seed}: returns to the caller"
                );
                let mut d = Digest::default();
                for &a in &hook_changes {
                    d.u64((a as u64) << 8 | hook.bus.ram[a as usize] as u64);
                }
                d.u64(hook.pc as u64);
                check_outcome(seed, &d);
            }
            return;
        }
        let (mut original_wrote, mut kept_stats) = (0, 0);
        for seed in 0..60 {
            let mut orig = machine(seed, 0x15_4ab8, &args);
            let before = orig.bus.ram.clone();
            FORCE.with(|f| f.set(Some(false)));
            run_generated(&mut orig, s01::f_00154ab8__generated);
            let mut hook = machine(seed, 0x15_4ab8, &args);
            FORCE.with(|f| f.set(Some(true)));
            submit_race_result(&mut hook);
            FORCE.with(|f| f.set(None));
            let orig_changes = changed(&before, &orig);
            let hook_changes = changed(&before, &hook);
            if orig_changes.iter().any(|a| in_career(*a)) {
                original_wrote += 1;
            }
            assert!(
                hook_changes
                    .iter()
                    .all(|a| (OC444_OBJ + 0x10..OC444_OBJ + 0x180).contains(a)),
                "seed {seed}: the guard wrote outside the score object: {:x?}",
                hook_changes
                    .iter()
                    .filter(|a| !(OC444_OBJ + 0x10..OC444_OBJ + 0x180).contains(a))
                    .collect::<Vec<_>>()
            );
            // The stats the results screen reads are what the game copies.
            let slot = |c: &Cpu, p: u32| {
                (0..0xac)
                    .map(|i| c.bus.ram[(OC444_OBJ + 0x20 + p * 0xb0 + i) as usize])
                    .collect::<Vec<_>>()
            };
            for p in 0..2 {
                if orig.bus.read32(OC444_OBJ + 0x20 + p * 0xb0 + 0xac) == u32::MAX
                    && slot(&orig, p) != slot(&before_cpu(&before), p)
                {
                    assert_eq!(slot(&orig, p), slot(&hook, p), "seed {seed}: slot {p}");
                    kept_stats += 1;
                }
            }
            assert_eq!(
                hook.pc,
                crate::difftest::RA,
                "seed {seed}: returns to the caller"
            );
        }
        assert!(
            original_wrote > 0,
            "the control: the original never wrote the career"
        );
        assert!(kept_stats > 0, "the stats copy was never exercised");
    }

    fn before_cpu(ram: &[u8]) -> Box<Cpu> {
        let mut c = fresh();
        c.bus.ram.copy_from_slice(ram);
        c
    }

    /// The score object of the placement test, outside the window fake calls
    /// answer pointers in after their first eight (`DATA..DATA + 0x40000`,
    /// `fakes::fake_call`), so no fake-returned interface aliases it.
    const PLACEMENT_SELF: u32 = crate::difftest::DATA + 0xc_0000;

    /// `cBE_getBE` (`BELibrary_GetInstance`): the original's first call after
    /// it stores the place (return address 0x154f54), and a call most of its
    /// later callees make.
    const GET_BE: u32 = 0x0014_dc80;
    const AFTER_STORE: u32 = 0x0015_4f54;

    thread_local! {
        /// The place words [`watch_get_be`] reads while the original runs.
        static WATCH: Cell<Option<[u32; 2]>> = const { Cell::new(None) };
        /// Per `cBE_getBE` call: its return address and the place words then.
        static SEEN: std::cell::RefCell<Vec<(u32, [u32; 2])>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Chained onto `cBE_getBE`: with [`WATCH`] set (only this thread, only
    /// while the original runs) it notes the place words, then runs the port.
    fn watch_get_be(c: &mut Cpu) {
        if let Some(at) = WATCH.with(|w| w.get()) {
            let v = at.map(|a| c.bus.read32(a));
            SEEN.with(|s| s.borrow_mut().push((c.g[RA][0] as u32, v)));
        }
        crate::difftest::fakes::fall_back(
            c,
            crate::difftest::fakes::prev_cell(watch_get_be),
            |_| panic!("cBE_getBE ({GET_BE:#x}) has no port in its slot"),
        )
    }

    /// The guarded `SubmitPlacement` stores the place for the results screen
    /// and nothing else; the original does more (the control).
    #[test]
    fn a_plugin_event_keeps_its_placement_out_of_the_career() {
        let args = |c: &mut Cpu, r: &mut crate::difftest::Rng, seed: u32| {
            c.g[A0][0] = PLACEMENT_SELF as u64;
            c.g[A1][0] = (r.next_u32() % 4) as u64;
            c.g[A2][0] = [0u64, 1, 2, 3, 5][seed as usize % 5];
            c.g[A3][0] = [100u64, 6000][seed as usize % 2];
        };
        let place_words = |p: u32| PLACEMENT_SELF + 0x20 + p * 0xb0 + 0xac;
        let in_place = |a: &u32| (0..2).any(|p| (place_words(p)..place_words(p) + 4).contains(a));
        // Without the oracle (replay, record) the guarded side runs alone: the
        // bytes it changed (only place words) and where it returns are its
        // outcome. The live run compared the stored place with the original's
        // and saw the control.
        if crate::difftest::vectors::replay() {
            use crate::difftest::vectors::{Digest, check_outcome};
            for seed in 0..60 {
                let mut hook = machine(seed, 0x15_4ee8, &args);
                let before = hook.bus.ram.clone();
                FORCE.with(|f| f.set(Some(true)));
                submit_placement(&mut hook);
                FORCE.with(|f| f.set(None));
                let hook_changes = changed(&before, &hook);
                for a in &hook_changes {
                    assert!(in_place(a), "seed {seed}: the guard wrote {a:#x}");
                }
                let mut d = Digest::default();
                for &a in &hook_changes {
                    d.u64((a as u64) << 8 | hook.bus.ram[a as usize] as u64);
                }
                d.u64(hook.pc as u64);
                check_outcome(seed, &d);
            }
            return;
        }
        // The original is compared by what it stores as the place, read at its
        // first call after the store: none of its later callees is given
        // `self`, but on the fixture's data (fake interfaces, hash-word event
        // ids) one of them can still scribble on the place word (seed 12).
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(s01::OVERRIDE_0014DC80),
            watch_get_be,
            crate::difftest::fakes::prev_cell(watch_get_be),
        );
        let mut original_wrote_more = 0;
        let mut stored = 0;
        for seed in 0..60 {
            let mut orig = machine(seed, 0x15_4ee8, &args);
            let before = orig.bus.ram.clone();
            FORCE.with(|f| f.set(Some(false)));
            SEEN.with(|s| s.borrow_mut().clear());
            WATCH.with(|w| w.set(Some([place_words(0), place_words(1)])));
            run_generated(&mut orig, s01::f_00154ee8__generated);
            WATCH.with(|w| w.set(None));
            let seen = SEEN.with(|s| std::mem::take(&mut *s.borrow_mut()));
            let last = [place_words(0), place_words(1)].map(|a| orig.bus.read32(a));
            // No call: the rider has no profile slot and nothing was stored.
            let at_store = match seen.first() {
                Some(&(ra, v)) => {
                    assert_eq!(ra, AFTER_STORE, "seed {seed}: the first cBE_getBE call");
                    v
                }
                None => last,
            };
            if at_store != last {
                let by = seen.iter().position(|(_, v)| *v != at_store);
                let between = by.map(|i| (seen[i - 1].0, seen[i].0));
                eprintln!(
                    "seed {seed}: the original's later callees changed the place words \
                     {at_store:x?} to {last:x?} (between the cBE_getBE calls returning to \
                     {between:x?}; None: after the last one)"
                );
            }
            let mut hook = machine(seed, 0x15_4ee8, &args);
            FORCE.with(|f| f.set(Some(true)));
            submit_placement(&mut hook);
            FORCE.with(|f| f.set(None));
            let orig_changes = changed(&before, &orig);
            let hook_changes = changed(&before, &hook);
            if orig_changes.iter().any(|a| !in_place(a)) {
                original_wrote_more += 1;
            }
            for a in &hook_changes {
                assert!(in_place(a), "seed {seed}: the guard wrote {a:#x}");
            }
            for p in 0..2 {
                if hook.bus.read32(place_words(p)) != orig_value(&before, place_words(p)) {
                    assert_eq!(
                        hook.bus.read32(place_words(p)),
                        at_store[p as usize],
                        "seed {seed}: place {p}"
                    );
                    stored += 1;
                }
            }
        }
        assert!(
            original_wrote_more > 0,
            "the control: the original never wrote more than the place"
        );
        assert!(stored > 0);
    }

    fn orig_value(ram: &[u8], a: u32) -> u32 {
        u32::from_le_bytes(ram[a as usize..a as usize + 4].try_into().unwrap())
    }

    #[test]
    fn the_guard_needs_an_active_plugin_event_that_did_not_opt_out() {
        assert!(decide(true, false));
        assert!(!decide(true, true), "opted out");
        assert!(!decide(false, false), "a game event");
        assert!(!decide(false, true));
    }
}
