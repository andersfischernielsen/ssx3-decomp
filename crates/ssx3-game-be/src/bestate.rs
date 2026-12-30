//! `bestate` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-bestate-1`): entering and leaving the race back-end state.
//!
//! The `cBEInterface` singleton pointers live in the `gp`-relative BE globals (`D_004A11B4` ..
//! `D_004A1264`) and their objects stay in guest RAM; both functions only set or clear the
//! `bIsActive` word (`+0x8`) of the singletons they name, in the order the old bodies load them.
//!
//! Not reproduced on purpose: cycle charges, and the incidental `v0`/`v1`/`a0` register leftovers
//! of the old pointer-load chains (both functions are void state callbacks and no caller reads
//! them). Kernel services: none.

use ssx3_ee_rt::cpu::{Cpu, reg::GP};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cBEInterface::bIsActive` (`+0x8`).
const BE_IFACE_ACTIVE: u32 = 0x08;

/// The ten `cBEInterface` singleton globals cleared by `cBERaceState::onExit`, as `gp - offset`:
/// option (`D_004A120C`), score (`D_004A1248`), bolt (`D_004A11C8`), new player (`D_004A11C0`),
/// new race (`D_004A11B4`), mission (`D_004A1238`), econ (`D_004A1214`), aggression
/// (`D_004A124C`), reward (`D_004A1264`) and save (`D_004A121C`), in load order.
const EXIT_SINGLETONS: [u32; 10] = [
    0x1ee4, 0x1ea8, 0x1f28, 0x1f30, 0x1f3c, 0x1eb8, 0x1edc, 0x1ea4, 0x1e8c, 0x1ed4,
];

/// The eight `cBEInterface` singleton globals set by `cBERaceState::onEnter`: option, score,
/// bolt, mission (`D_004A1238`), econ, aggression, reward and save, in load order.
const ENTER_SINGLETONS: [u32; 8] = [
    0x1ee4, 0x1ea8, 0x1f28, 0x1eb8, 0x1edc, 0x1ea4, 0x1e8c, 0x1ed4,
];

// --- Helpers. ----------------------------------------------------------------------------------

/// A `gp`-relative guest address.
#[inline]
fn global(c: &Cpu, offset: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(offset)
}

// --- cBERaceState_onExit (0x153200). -----------------------------------------------------------

/// `void cBERaceState::onExit()` (0x153200): clear `bIsActive` (`+0x8`) on the ten
/// `cBEInterface` singletons.
pub fn be_race_state_on_exit(c: &mut Cpu) {
    for off in EXIT_SINGLETONS {
        let slot = global(c, off);
        let iface = c.lw(slot) as u32;
        c.sw(iface.wrapping_add(BE_IFACE_ACTIVE), 0);
    }
}

// --- cBERaceState_onEnter (0x153258). ----------------------------------------------------------

/// `void cBERaceState::onEnter()` (0x153258): set `bIsActive` (`+0x8`) to 1 on the eight
/// `cBEInterface` singletons the race state uses.
pub fn be_race_state_on_enter(c: &mut Cpu) {
    for off in ENTER_SINGLETONS {
        let slot = global(c, off);
        let iface = c.lw(slot) as u32;
        c.sw(iface.wrapping_add(BE_IFACE_ACTIVE), 1);
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_be_race_state_on_exit(c: &mut Cpu) {
    adapt(c, e_be_race_state_on_exit)
}

fn e_be_race_state_on_exit(c: &mut Cpu, _: &Args) -> Done {
    be_race_state_on_exit(c);
    Ok(Out::VOID)
}

fn a_be_race_state_on_enter(c: &mut Cpu) {
    adapt(c, e_be_race_state_on_enter)
}

fn e_be_race_state_on_enter(c: &mut Cpu, _: &Args) -> Done {
    be_race_state_on_enter(c);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0015_3200, a_be_race_state_on_exit, "cBERaceState_onExit"),
    (
        0x0015_3258,
        a_be_race_state_on_enter,
        "cBERaceState_onEnter",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `bestate`).
    const GATE: u32 = DATA + 0x3280;
    const MAGIC: u32 = 0x5e23_0029;

    // Fixture range: DATA + 0x110_0000 .. DATA + 0x114_0000.
    const EXIT_OBJECTS: u32 = DATA + 0x110_0000;
    const ENTER_OBJECTS: u32 = DATA + 0x112_0000;
    const OBJECT_STRIDE: u32 = 0x80;
    const OBJECT_WORDS: u32 = 0x80 / 4;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0)
    }

    /// Fill one object per singleton with random words and store its pointer into the matching
    /// `gp` global. For some seeds several singletons alias one object, and for others every
    /// singleton has its own; object words around `+0x8` stay random and must be untouched.
    fn singleton_fixture(c: &mut Cpu, r: &mut Rng, base: u32, offs: &[u32], seed: u32) {
        for (k, &off) in offs.iter().enumerate() {
            let obj = match seed % 4 {
                0 => base,
                1 => base + OBJECT_STRIDE * ((k % 2) as u32),
                2 => base + OBJECT_STRIDE * ((k / 2) as u32),
                _ => base + OBJECT_STRIDE * k as u32,
            };
            fill(c, r, obj, OBJECT_WORDS);
            c.bus.write32(GAME_GP.wrapping_sub(off), obj);
        }
    }

    // --- cBERaceState_onExit. ------------------------------------------------------------------
    // Leaf, straight line (no branches, no calls): loads each of the ten singleton pointers
    // and clears its `bIsActive` word, with distinct and aliased singletons.

    fn new_exit(c: &mut Cpu) {
        a_be_race_state_on_exit(c);
    }

    #[test]
    fn be_race_state_on_exit_boundary() {
        fakes::boundary_mapped(
            new_exit,
            32,
            &|c, seed| {
                c.pc = 0x0015_3200;
                let mut r = prepare(c, seed, 0x0015_3200);
                singleton_fixture(c, &mut r, EXIT_OBJECTS, &EXIT_SINGLETONS, seed);
                c.bus.write32(GATE, MAGIC);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cBERaceState_onEnter. -----------------------------------------------------------------
    // Leaf, straight line (no branches, no calls): loads each of the eight singleton pointers
    // and sets its `bIsActive` word to 1, with distinct and aliased singletons.

    fn new_enter(c: &mut Cpu) {
        a_be_race_state_on_enter(c);
    }

    #[test]
    fn be_race_state_on_enter_boundary() {
        fakes::boundary_mapped(
            new_enter,
            32,
            &|c, seed| {
                c.pc = 0x0015_3258;
                let mut r = prepare(c, seed, 0x0015_3258);
                singleton_fixture(c, &mut r, ENTER_OBJECTS, &ENTER_SINGLETONS, seed);
                c.bus.write32(GATE, MAGIC);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
