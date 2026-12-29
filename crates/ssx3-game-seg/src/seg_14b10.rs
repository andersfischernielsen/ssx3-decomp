//! `seg_14b10` (segment loader), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_14b10-1`): the trick-name builder and the AI race-state handler
//! enter/update/exit methods (`PreRace`, `EndRace`, `Shutdown`).
//!
//! The trick-name tables (`0x43cf40..0x43d3a0`, the `gp - 0x2100` grab table and the
//! `t0 - 0x2ea0` table with `t0 = 0x440000`) and the `cGameComm` pointer (`gp - 0x204`) stay in
//! guest RAM at their real layouts, reached through the named offsets below. The handler methods
//! write the AI's `raceTicks` (`+0x0c`) and the handler's `mState` (`+0x04`); the empty update and
//! exit handlers preserve every register, including `v0`. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (the
//! `RaceStateShutdown_Enter` forward of the whole incoming `a1` to `AI_DestroyAllRiders`), so
//! the call logs match the generated bodies'.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, event back-edge delivery timing (native code charges no cycles, so the 60 Hz
//! boundary fixtures never make an event due), and stale argument registers for callees that
//! ignore them. Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::Ai;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cGameComm_OnRaceEnd` (`0x00258a48`).
const C_GAME_COMM_ON_RACE_END: u32 = 0x0025_8a48;
/// `AI_DestroyAllRiders` (`0x0012b090`).
const AI_DESTROY_ALL_RIDERS: u32 = 0x0012_b090;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp - 0x204`: `cGameComm_mGameComm` (`D_004A2EEC`).
const GP_GAME_COMM_POINTER: u32 = 0x0204;

/// `Trick_BuildName`'s table base registers: `t0 = 0x0044_0000` (`D_0043D160` at
/// `t0 - 0x2ea0`) and the grab-name table at `gp - 0x2100` (`D_004A0FF0`).
const TRICK_TABLE_T0: u32 = 0x0044_0000;
const TRICK_TABLE_T0_OFFSET: u32 = 0x2ea0;
const TRICK_TABLE_GP_OFFSET: u32 = 0x2100;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Trick_BuildName (0x116950). ---------------------------------------------------------------

/// A trick-id field load (byte offset in the 8-byte id).
#[derive(Clone, Copy)]
enum NameLoad {
    Word(u32),
    Half(u32),
    Byte(u32),
}

/// The pointer table a name field indexes.
#[derive(Clone, Copy)]
enum NameTable {
    Abs(u32),
    /// `t0 - 0x2ea0` with `t0 = 0x0044_0000` (`D_0043D160`).
    T0,
    /// `gp - 0x2100` (`D_004A0FF0`).
    Gp,
}

/// One display-name part: the id field and the indexed pointer table.
#[derive(Clone, Copy)]
struct NamePart {
    load: NameLoad,
    table: NameTable,
    shift: u32,
    mask: Option<u32>,
    shl2: bool,
}

/// The seventeen name parts: the stance (part 1) followed by the sixteen remaining parts.
const NAME_PARTS: [NamePart; 17] = {
    use NameLoad::*;
    use NameTable::*;
    [
        NamePart {
            load: Word(0),
            table: Abs(0x0043_d118),
            shift: 0,
            mask: Some(0x7),
            shl2: true,
        },
        NamePart {
            load: Word(0),
            table: Abs(0x0043_d130),
            shift: 1,
            mask: Some(0x3c),
            shl2: false,
        },
        NamePart {
            load: Word(0),
            table: Abs(0x0043_cf40),
            shift: 5,
            mask: Some(0x1c),
            shl2: false,
        },
        NamePart {
            load: Word(0),
            table: Abs(0x0043_cf60),
            shift: 8,
            mask: Some(0xc),
            shl2: false,
        },
        NamePart {
            load: Word(0),
            table: Abs(0x0043_cf70),
            shift: 10,
            mask: Some(0x3c),
            shl2: false,
        },
        NamePart {
            load: Half(2),
            table: Abs(0x0043_cfb0),
            shift: 0,
            mask: Some(0x7),
            shl2: true,
        },
        NamePart {
            load: Word(0),
            table: Abs(0x0043_cfc8),
            shift: 17,
            mask: Some(0x1c),
            shl2: false,
        },
        NamePart {
            load: Word(0),
            table: Abs(0x0043_cfe0),
            shift: 20,
            mask: Some(0xfc),
            shl2: false,
        },
        NamePart {
            load: Word(0),
            table: Abs(0x0043_d0c0),
            shift: 28,
            mask: None,
            shl2: true,
        },
        NamePart {
            load: Word(4),
            table: T0,
            shift: 1,
            mask: Some(0x1fc),
            shl2: false,
        },
        NamePart {
            load: Word(4),
            table: Gp,
            shift: 8,
            mask: Some(0x4),
            shl2: false,
        },
        NamePart {
            load: Word(4),
            table: T0,
            shift: 9,
            mask: Some(0x1fc),
            shl2: false,
        },
        NamePart {
            load: Word(4),
            table: Abs(0x0043_d2b8),
            shift: 0,
            mask: Some(0x7),
            shl2: true,
        },
        NamePart {
            load: Half(6),
            table: Abs(0x0043_d2d0),
            shift: 0,
            mask: Some(0xc),
            shl2: false,
        },
        NamePart {
            load: Word(4),
            table: Abs(0x0043_d2e0),
            shift: 18,
            mask: Some(0x3c),
            shl2: false,
        },
        NamePart {
            load: Byte(7),
            table: Abs(0x0043_d100),
            shift: 0,
            mask: Some(0x7),
            shl2: true,
        },
        NamePart {
            load: Word(4),
            table: Abs(0x0043_d320),
            shift: 27,
            mask: None,
            shl2: true,
        },
    ]
};

/// The pointer-table slot a part selects for `id`.
fn name_part_slot(c: &mut Cpu, id: u32, part: NamePart) -> u32 {
    let raw = match part.load {
        NameLoad::Word(off) => c.lw(id.wrapping_add(off)) as u32,
        NameLoad::Half(off) => c.lhu(id.wrapping_add(off)) as u32,
        NameLoad::Byte(off) => c.lbu(id.wrapping_add(off)) as u32,
    };
    let base = match part.table {
        NameTable::Abs(a) => a,
        NameTable::T0 => TRICK_TABLE_T0.wrapping_sub(TRICK_TABLE_T0_OFFSET),
        NameTable::Gp => (c.g[GP][0] as u32).wrapping_sub(TRICK_TABLE_GP_OFFSET),
    };
    let mut index = raw;
    if part.shift != 0 {
        index >>= part.shift;
    }
    if let Some(mask) = part.mask {
        index &= mask;
    }
    if part.shl2 {
        index <<= 2;
    }
    base.wrapping_add(index)
}

/// The owned result of `Trick_BuildName`: the name text (no NUL) and the old body's `v0`.
pub struct TrickName {
    /// The concatenated name parts, without the terminating NUL.
    pub bytes: Vec<u8>,
    /// `v0` as the old body leaves it: the final part's slot address (sign-extended) when its
    /// string is empty, `0` otherwise. Only the register-level adapter returns it.
    pub residue_v0: u64,
}

/// Owned core of `Trick_BuildName`: the display name for the trick id at `id` (the seventeen name
/// parts selected by the id's fields, concatenated), read from the name tables. Touches no output
/// buffer; typed callers use `.bytes` directly.
pub fn trick_build_name_value(c: &mut Cpu, id: u32) -> TrickName {
    let mut bytes = Vec::new();
    let mut residue_v0 = 0u64;
    for part in NAME_PARTS {
        let slot = name_part_slot(c, id, part);
        let mut src = c.lw(slot) as u32;
        let empty = c.lb(src) == 0;
        while c.lb(src) != 0 {
            bytes.push(c.lbu(src) as u8);
            src = src.wrapping_add(1);
        }
        residue_v0 = if empty { sx(slot) } else { 0 };
    }
    TrickName { bytes, residue_v0 }
}

/// `void Trick_BuildName(char* out, const TrickId* id)` (0x116950; `gGenTrickName`): build the
/// display name by concatenating the seventeen name parts selected by the trick id's fields, then
/// NUL-terminate. `v0` is left as the final part's slot address (sign-extended) when its string is
/// empty (the branch taken before `lb` reloads `v0`), and `0` otherwise, as the old body does.
/// Calls the owned core and stores its bytes plus the NUL in order.
pub fn trick_build_name(c: &mut Cpu, out: u32, id: u32) -> u64 {
    let name = trick_build_name_value(c, id);
    for (i, &b) in name.bytes.iter().enumerate() {
        c.sb(out.wrapping_add(i as u32), b as u64);
    }
    c.sb(out.wrapping_add(name.bytes.len() as u32), 0);
    name.residue_v0
}

// --- RaceStateEndRace_Enter (0x113e18). --------------------------------------------------------

/// `void cEndRaceHandler::OnGainState(cAI&)` (0x113e18): if the game-comm singleton
/// (`gp - 0x204`) exists, call `cGameComm_OnRaceEnd` with the loaded whole word lane.
pub fn race_state_end_race_enter(c: &mut Cpu) -> R<()> {
    let comm = c.lw((c.g[GP][0] as u32).wrapping_sub(GP_GAME_COMM_POINTER));
    if comm != 0 {
        call_full(c, C_GAME_COMM_ON_RACE_END, [comm, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- RaceStatePreRace_Enter (0x113d18). --------------------------------------------------------

/// `void cPreRaceHandler::OnGainState(cAI& ai)` (0x113d18): clear the AI's `raceTicks`
/// (`Ai::event_timer_tick`) and the handler's `mState` (`Ai::pre_race_state`, `this` is the
/// embedded handler `ai + Ai::PRE_RACE_HANDLER`).
pub fn race_state_pre_race_enter_00113d18(c: &mut Cpu, this: u32, ai: u32) {
    c.object::<Ai>(ai).event_timer_tick = 0;
    let handler_ai = Ai::of_handler(this, Ai::PRE_RACE_HANDLER);
    c.object::<Ai>(handler_ai).pre_race_state = 0;
}

// --- RaceStatePreRace_Update (0x113d28). -------------------------------------------------------

/// `void cPreRaceHandler::OnUpdate(cAI&)` (0x113d28): empty handler.
pub fn race_state_pre_race_update_00113d28(_c: &mut Cpu) {}

// --- RaceStatePreRace_Exit (0x113d30). ---------------------------------------------------------

/// `void cPreRaceHandler::OnLoseState(cAI&)` (0x113d30): empty handler.
pub fn race_state_pre_race_exit_00113d30(_c: &mut Cpu) {}

// --- RaceStateEndRace_Update (0x113e40). -------------------------------------------------------

/// `void cEndRaceHandler::OnUpdate(cAI&)` (0x113e40): empty handler.
pub fn race_state_end_race_update_00113e40(_c: &mut Cpu) {}

// --- RaceStateEndRace_Exit (0x113e48). ---------------------------------------------------------

/// `void cEndRaceHandler::OnLoseState(cAI&)` (0x113e48): empty handler.
pub fn race_state_end_race_exit_00113e48(_c: &mut Cpu) {}

// --- RaceStateShutdown_Enter (0x113e50). -------------------------------------------------------

/// `void cShutdownHandler::OnGainState(cAI& ai)` (0x113e50): forward the whole incoming `a1`
/// lane to `AI_DestroyAllRiders(ai)`.
pub fn race_state_shutdown_enter_00113e50(c: &mut Cpu, ai_full: u64) -> R<()> {
    call_full(c, AI_DESTROY_ALL_RIDERS, [ai_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- RaceStateShutdown_Update (0x113e70). ------------------------------------------------------

/// `void cShutdownHandler::OnUpdate(cAI&)` (0x113e70): empty handler.
pub fn race_state_shutdown_update_00113e70(_c: &mut Cpu) {}

// --- RaceStateShutdown_Exit (0x113e78). --------------------------------------------------------

/// `void cShutdownHandler::OnLoseState(cAI&)` (0x113e78): empty handler.
pub fn race_state_shutdown_exit_00113e78(_c: &mut Cpu) {}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_trick_build_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let out = arg(c, 0);
    let id = arg(c, 1);
    let v = trick_build_name(c, out, id);
    done_u64(c, ra, v);
}

fn a_race_state_end_race_enter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = race_state_end_race_enter(c);
    done_void(c, ra, r);
}

fn a_race_state_pre_race_enter_00113d18(c: &mut Cpu) {
    let this = arg(c, 0);
    let ai = arg(c, 1);
    race_state_pre_race_enter_00113d18(c, this, ai);
    ret(c);
}

fn a_race_state_pre_race_update_00113d28(c: &mut Cpu) {
    race_state_pre_race_update_00113d28(c);
    ret(c);
}

fn a_race_state_pre_race_exit_00113d30(c: &mut Cpu) {
    race_state_pre_race_exit_00113d30(c);
    ret(c);
}

fn a_race_state_end_race_update_00113e40(c: &mut Cpu) {
    race_state_end_race_update_00113e40(c);
    ret(c);
}

fn a_race_state_end_race_exit_00113e48(c: &mut Cpu) {
    race_state_end_race_exit_00113e48(c);
    ret(c);
}

fn a_race_state_shutdown_enter_00113e50(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let ai = arg64(c, 1);
    let r = race_state_shutdown_enter_00113e50(c, ai);
    done_void(c, ra, r);
}

fn a_race_state_shutdown_update_00113e70(c: &mut Cpu) {
    race_state_shutdown_update_00113e70(c);
    ret(c);
}

fn a_race_state_shutdown_exit_00113e78(c: &mut Cpu) {
    race_state_shutdown_exit_00113e78(c);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_6950, a_trick_build_name, "Trick_BuildName"),
    (
        0x0011_3e18,
        a_race_state_end_race_enter,
        "RaceStateEndRace_Enter",
    ),
    (
        0x0011_3d18,
        a_race_state_pre_race_enter_00113d18,
        "RaceStatePreRace_Enter",
    ),
    (
        0x0011_3d28,
        a_race_state_pre_race_update_00113d28,
        "RaceStatePreRace_Update",
    ),
    (
        0x0011_3d30,
        a_race_state_pre_race_exit_00113d30,
        "RaceStatePreRace_Exit",
    ),
    (
        0x0011_3e40,
        a_race_state_end_race_update_00113e40,
        "RaceStateEndRace_Update",
    ),
    (
        0x0011_3e48,
        a_race_state_end_race_exit_00113e48,
        "RaceStateEndRace_Exit",
    ),
    (
        0x0011_3e50,
        a_race_state_shutdown_enter_00113e50,
        "RaceStateShutdown_Enter",
    ),
    (
        0x0011_3e70,
        a_race_state_shutdown_update_00113e70,
        "RaceStateShutdown_Update",
    ),
    (
        0x0011_3e78,
        a_race_state_shutdown_exit_00113e78,
        "RaceStateShutdown_Exit",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_14b10`).
    const GATE: u32 = DATA + 0x4430;
    const MAGIC: u32 = 0x5e31_0001;

    // Fixture words: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIXTURE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIXTURE;
    const RESULT_PC: u32 = FIXTURE + 8;
    const CFG: u32 = FIXTURE + 0x10;
    const CFG_UNWIND: u32 = CFG;
    const HANDLER: u32 = FIXTURE + 0x100;
    const AI: u32 = FIXTURE + 0x200;
    const COMM: u32 = FIXTURE + 0x300;
    const ID: u32 = FIXTURE + 0x1000;
    const OUT: u32 = FIXTURE + 0x2000;
    const STRINGS: u32 = FIXTURE + 0x4000;

    const ENTRY_TRICK_BUILD_NAME: u32 = 0x0011_6950;
    const ENTRY_END_RACE_ENTER: u32 = 0x0011_3e18;
    const ENTRY_PRE_RACE_ENTER: u32 = 0x0011_3d18;
    const ENTRY_PRE_RACE_UPDATE: u32 = 0x0011_3d28;
    const ENTRY_PRE_RACE_EXIT: u32 = 0x0011_3d30;
    const ENTRY_END_RACE_UPDATE: u32 = 0x0011_3e40;
    const ENTRY_END_RACE_EXIT: u32 = 0x0011_3e48;
    const ENTRY_SHUTDOWN_ENTER: u32 = 0x0011_3e50;
    const ENTRY_SHUTDOWN_UPDATE: u32 = 0x0011_3e70;
    const ENTRY_SHUTDOWN_EXIT: u32 = 0x0011_3e78;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(CFG_UNWIND, 0);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_game_comm_on_race_end(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_game_comm_on_race_end),
                ssx3_ee::s06::f_00258a48__generated,
            );
        }
        fakes::fake_call(c, C_GAME_COMM_ON_RACE_END);
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        }
    }

    fn fake_ai_destroy_all_riders(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ai_destroy_all_riders),
                ssx3_ee::s00::f_0012b090__generated,
            );
        }
        fakes::fake_call(c, AI_DESTROY_ALL_RIDERS);
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        }
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s06::OVERRIDE_00258A48),
            fake_game_comm_on_race_end,
            prev_cell(fake_game_comm_on_race_end),
        );
        hook(
            addr_of_mut!(ssx3_ee::s00::OVERRIDE_0012B090),
            fake_ai_destroy_all_riders,
            prev_cell(fake_ai_destroy_all_riders),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- Trick_BuildName. ---------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches: every
    // one of the seventeen name parts takes the empty-string skip (all tables point at an empty
    // string) and the copy loop (all tables point at length 1, 5 and 8 strings); mixed tables
    // give each part zero-length and multi-byte names in the same seed; ids cover zero, all ones,
    // sign bit and random fields for every mask/shift table; one seed in seven loads the real
    // game image and all-zero id (real tables/strings); high register bits of out/id/GP are
    // ignored; output pre-filled to check exact bytes and the final NUL. Not reached: the event
    // back edges (native code charges no cycles, so the fixture never makes an event due).

    pair!(
        old_trick_build_name,
        new_trick_build_name,
        ssx3_ee::s00::f_00116950__generated,
        a_trick_build_name
    );

    #[test]
    fn trick_build_name_boundary() {
        fakes::boundary_mapped(
            old_trick_build_name,
            new_trick_build_name,
            120,
            &trick_setup,
            fakes::kernel_map,
            &[],
        );
    }

    fn trick_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_TRICK_BUILD_NAME);
        if seed % 4 == 0 {
            c.g[GP][0] = 0xdead_beef_0000_0000u64 | GAME_GP as u64;
        }
        let lengths = [0u32, 1, 2, 4, 5, 8];
        for (k, &len) in lengths.iter().enumerate() {
            let s = STRINGS + 0x20 * k as u32;
            for i in 0..len {
                c.bus.write8(s + i, b'A' + (r.next_u32() % 26) as u8);
            }
            c.bus.write8(s + len, 0);
        }
        fill(c, &mut r, OUT, 0x200 / 4);
        if seed % 7 == 0 {
            // The real game image has the real name tables and strings.
            elf_image(c);
            c.bus.write32(ID, 0);
            c.bus.write32(ID + 4, 0);
        } else {
            let fixed = match seed % 6 {
                0 => Some(0usize),
                1 => Some(1),
                2 => Some(4),
                3 => Some(5),
                _ => None,
            };
            let mut table = 0x0043_cf40u32;
            while table < 0x0043_d3a0 {
                let idx = match fixed {
                    Some(i) => i,
                    None => (r.next_u32() % 6) as usize,
                };
                c.bus.write32(table, STRINGS + 0x20 * idx as u32);
                table += 4;
            }
            for k in 0..2u32 {
                let idx = match fixed {
                    Some(i) => i,
                    None => (r.next_u32() % 6) as usize,
                };
                c.bus.write32(
                    (GAME_GP - TRICK_TABLE_GP_OFFSET).wrapping_add(4 * k),
                    STRINGS + 0x20 * idx as u32,
                );
            }
            let id_lo = match seed % 8 {
                0 => 0,
                1 => 0xffff_ffff,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            let id_hi = match seed % 8 {
                0 => 0,
                1 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            c.bus.write32(ID, id_lo);
            c.bus.write32(ID + 4, id_hi);
        }
        let out_hi = if seed % 5 == 0 {
            0x1234_5678_0000_0000u64
        } else {
            0
        };
        let id_hi_reg = if seed % 3 == 0 {
            0xdead_beef_0000_0000u64
        } else {
            0
        };
        c.g[A0][0] = out_hi | OUT as u64;
        c.g[A1][0] = id_hi_reg | ID as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
    }

    /// Owned core vs the old body: the name bytes the old body wrote (up to its NUL, which must
    /// be the first NUL) equal `trick_build_name_value(..).bytes`, over the same seeds and
    /// fixtures as the boundary test (branches: empty and multi-byte parts, real game tables).
    /// Without the oracle the core's bytes and residue are the seed's outcome.
    #[test]
    fn trick_build_name_value_matches_old_body() {
        use crate::difftest::vectors::{self, Digest};
        for seed in 0..crate::difftest::seed_count(120) {
            let old = (!vectors::replay()).then(|| {
                let mut old = crate::difftest::fresh();
                trick_setup(&mut old, seed);
                old_trick_build_name(&mut old);
                let mut written = Vec::new();
                let mut at = OUT;
                while old.bus.read8(at) != 0 {
                    written.push(old.bus.read8(at));
                    at += 1;
                }
                (written, old.bus.read64(RESULT))
            });
            let mut new = crate::difftest::fresh();
            trick_setup(&mut new, seed);
            let id = new.g[A1][0] as u32;
            let name = trick_build_name_value(&mut new, id);
            if let Some((written, residue)) = old {
                assert_eq!(name.bytes, written, "seed {seed}");
                assert_eq!(name.residue_v0, residue, "seed {seed}");
            }
            let mut d = Digest::default();
            d.u64(name.residue_v0);
            d.u64(name.bytes.len() as u64);
            for &b in &name.bytes {
                d.u64(b as u64);
            }
            vectors::check_outcome(seed, &d);
        }
    }

    // --- RaceStateEndRace_Enter. --------------------------------------------------------------
    // Branches: the game-comm pointer (`gp - 0x204`) zero (no call) and nonzero words (fixture,
    // 0x7fffffff, 0x80000000, 0xffffffff, random; loaded word passed whole to the callee), GP
    // high bits ignored, and the fake callee unwinding (seed % 8 == 0) so the call's early return
    // is covered; the gated fake records the call and its whole a0 lane.

    pair!(
        old_end_race_enter,
        new_end_race_enter,
        ssx3_ee::s00::f_00113e18__generated,
        a_race_state_end_race_enter
    );

    #[test]
    fn race_state_end_race_enter_boundary() {
        fakes::boundary(old_end_race_enter, new_end_race_enter, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_END_RACE_ENTER);
            arm(c);
            if seed % 3 == 0 {
                c.g[GP][0] = 0xdead_beef_0000_0000u64 | GAME_GP as u64;
            }
            c.bus.write32(CFG_UNWIND, (seed % 8 == 0) as u32);
            let comm = match seed % 6 {
                0 => 0,
                1 => COMM,
                2 => 0x8000_0000,
                3 => 0xffff_ffff,
                4 => 0x7fff_ffff,
                _ => r.next_u32(),
            };
            c.bus
                .write32(GAME_GP.wrapping_sub(GP_GAME_COMM_POINTER), comm);
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- RaceStatePreRace_Enter. --------------------------------------------------------------
    // Leaf (no calls; boundary_mapped). Straight-line: clears ai+0x0c then this+0x04; fixed and
    // overlapping handler/AI placements (this+0x04 == ai+0x0c) and high argument bits ignored;
    // v0 preserved and compared through RESULT, return pc through RESULT_PC.

    pair!(
        old_pre_race_enter,
        new_pre_race_enter,
        ssx3_ee::s00::f_00113d18__generated,
        a_race_state_pre_race_enter_00113d18
    );

    #[test]
    fn race_state_pre_race_enter_00113d18_boundary() {
        fakes::boundary_mapped(
            old_pre_race_enter,
            new_pre_race_enter,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_PRE_RACE_ENTER);
                fill(c, &mut r, HANDLER, 0x40 / 4);
                fill(c, &mut r, AI, 0x40 / 4);
                // The handler is embedded in the AI block (`this = ai + 0xb4`): a typed AI view
                // is one block, so every placement keeps that relation.
                let (this, ai) = match seed % 2 {
                    0 => (AI + Ai::PRE_RACE_HANDLER, AI),
                    _ => (HANDLER + Ai::PRE_RACE_HANDLER, HANDLER),
                };
                let this_hi = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let ai_hi = if seed % 5 == 0 {
                    0xffff_ffff_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = this_hi | this as u64;
                c.g[A1][0] = ai_hi | ai as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RaceStatePreRace_Update / RaceStatePreRace_Exit / RaceStateEndRace_Update /
    //     RaceStateEndRace_Exit / RaceStateShutdown_Update / RaceStateShutdown_Exit. ------------
    // Leaf (no calls; boundary_mapped). Each is a straight-line `jr ra`: no writes, no calls, v0
    // and all incoming registers preserved; RESULT/RESULT_PC compare v0 and the return target.

    pair!(
        old_pre_race_update,
        new_pre_race_update,
        ssx3_ee::s00::f_00113d28__generated,
        a_race_state_pre_race_update_00113d28
    );
    pair!(
        old_pre_race_exit,
        new_pre_race_exit,
        ssx3_ee::s00::f_00113d30__generated,
        a_race_state_pre_race_exit_00113d30
    );
    pair!(
        old_end_race_update,
        new_end_race_update,
        ssx3_ee::s00::f_00113e40__generated,
        a_race_state_end_race_update_00113e40
    );
    pair!(
        old_end_race_exit,
        new_end_race_exit,
        ssx3_ee::s00::f_00113e48__generated,
        a_race_state_end_race_exit_00113e48
    );
    pair!(
        old_shutdown_update,
        new_shutdown_update,
        ssx3_ee::s00::f_00113e70__generated,
        a_race_state_shutdown_update_00113e70
    );
    pair!(
        old_shutdown_exit,
        new_shutdown_exit,
        ssx3_ee::s00::f_00113e78__generated,
        a_race_state_shutdown_exit_00113e78
    );

    #[test]
    fn race_state_pre_race_update_00113d28_boundary() {
        fakes::boundary_mapped(
            old_pre_race_update,
            new_pre_race_update,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY_PRE_RACE_UPDATE);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn race_state_pre_race_exit_00113d30_boundary() {
        fakes::boundary_mapped(
            old_pre_race_exit,
            new_pre_race_exit,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY_PRE_RACE_EXIT);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn race_state_end_race_update_00113e40_boundary() {
        fakes::boundary_mapped(
            old_end_race_update,
            new_end_race_update,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY_END_RACE_UPDATE);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn race_state_end_race_exit_00113e48_boundary() {
        fakes::boundary_mapped(
            old_end_race_exit,
            new_end_race_exit,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY_END_RACE_EXIT);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn race_state_shutdown_update_00113e70_boundary() {
        fakes::boundary_mapped(
            old_shutdown_update,
            new_shutdown_update,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY_SHUTDOWN_UPDATE);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn race_state_shutdown_exit_00113e78_boundary() {
        fakes::boundary_mapped(
            old_shutdown_exit,
            new_shutdown_exit,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY_SHUTDOWN_EXIT);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RaceStateShutdown_Enter. -------------------------------------------------------------
    // Branches: the `AI_DestroyAllRiders` call always runs (gated fake); the whole incoming 64-bit
    // a1 lane is forwarded unchanged to a0 (canonical pointer, sign-extended high word, random
    // high word); the fake unwinds for seed % 6 == 0 so the early return after the call is
    // covered; incoming a0/a2/a3 are not arguments of the callee.

    pair!(
        old_shutdown_enter,
        new_shutdown_enter,
        ssx3_ee::s00::f_00113e50__generated,
        a_race_state_shutdown_enter_00113e50
    );

    #[test]
    fn race_state_shutdown_enter_00113e50_boundary() {
        fakes::boundary(old_shutdown_enter, new_shutdown_enter, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SHUTDOWN_ENTER);
            arm(c);
            c.bus.write32(CFG_UNWIND, (seed % 6 == 0) as u32);
            let ai = match seed % 4 {
                0 => 0xdead_beef_0000_0000u64 | AI as u64,
                1 => 0xffff_ffff_0000_0000u64 | AI as u64,
                2 => AI as u64,
                _ => ((r.next_u32() as u64) << 32) | AI as u64,
            };
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = ai;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }
}
