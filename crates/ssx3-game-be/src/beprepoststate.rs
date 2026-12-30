//! `beprepoststate` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beprepoststate-1`): the pre/post-race interface visibility flags, the
//! character-profile resets, the character backup/restore helpers and the profile copy.
//!
//! The BE interface singletons (`gp-0x1f3c` .. `gp-0x1e8c`), the remembered character slot
//! (`gp-0x1e94`), the bolt count (`gp-0x1f08`), the backup buffer at `0x004c4090` and the
//! `0xf88`-byte rider character records stay in guest RAM at their real layouts, reached
//! through the named offsets below. Calls into code that is still register-level (same-unit
//! `BE_InitCharProfile`/`BE_ResetCharRivalries` included) stay calls by address with whole
//! 64-bit argument lanes, so the call logs match the generated bodies'. `BE_InitCharProfile`
//! takes its whole 64-bit `self` and `arg` lanes unchanged (its body compares `a2` whole),
//! and the first call of each reset forwards the incoming `a0` whole; later iterations use
//! the sign-extended low word as the original does.
//!
//! Floats: none. Kernel services: none. No function here is held.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, `mult`
//! LO/HI leftovers, stale argument registers for callees that ignore them, the final stale
//! `v0` (the last loaded singleton pointer / constant `1` of the flag setters and the
//! compare result `0` at the end of the reset loops), and event back-edge delivery timing
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).

use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::profile_bolts::{ProfileBoltsMap, set_bolt_slot};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_INIT_CHAR_PROFILE: u32 = 0x0015_1600;
const BE_RESET_CHAR_RIVALRIES: u32 = 0x0015_19e0;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// BE interface singleton pointers (`gp - offset`, the globals `D_004a11b4` .. `D_004a1264`).
const D_004A11B4: u32 = 0x1f3c;
const D_004A11C0: u32 = 0x1f30;
const D_004A11C4: u32 = 0x1f2c;
const D_004A11C8: u32 = 0x1f28;
const D_004A1204: u32 = 0x1eec;
const D_004A1208: u32 = 0x1ee8;
const D_004A120C: u32 = 0x1ee4;
const D_004A1210: u32 = 0x1ee0;
const D_004A1214: u32 = 0x1edc;
const D_004A121C: u32 = 0x1ed4;
const D_004A124C: u32 = 0x1ea4;
const D_004A1264: u32 = 0x1e8c;

/// `D_004a125c` (`gp - 0x1e94`): remembered rider index for backup/restore.
const D_004A125C: u32 = 0x1e94;

/// `D_004a11e8` (`gp - 0x1f08`): number of bolt entries in a character index.
const D_004A11E8: u32 = 0x1f08;

/// `D_004c4090`: temporary saved character record.
const D_004C4090: u32 = 0x004c_4090;

/// `sBEIface::bIsActive` (`+8`).
const IFACE_ACTIVE: u32 = 0x08;

/// `sBEPlayerData` character record layout.
const RIDER_STRIDE: u32 = 0xf88;
const RIDER_COUNT: u32 = 10;
const RIDER_INDEX: u32 = 0x288;
const RIDER_BOLT_ENTRIES: u32 = 0x290;
const BOLT_ENTRY_STRIDE: u32 = 4;
const BOLT_ENTRY_COUNT: u32 = 525;

/// Loop back-edge heads of the reset loops (`event` resumes at the head).
const INIT_CHAR_PROFILE_LOOP_HEAD: u32 = 0x0015_67d8;
const RESET_RIVALRIES_LOOP_HEAD: u32 = 0x0015_6828;

/// The singleton slots whose `bIsActive` word the race state callbacks touch, in load order.
const POST_RACE_SLOTS: &[u32] = &[
    D_004A11C0, D_004A1208, D_004A11C4, D_004A120C, D_004A121C, D_004A1204, D_004A11C8, D_004A1210,
    D_004A1214, D_004A124C, D_004A1264,
];
const PRE_RACE_SLOTS: &[u32] = &[
    D_004A11B4, D_004A11C0, D_004A1208, D_004A11C4, D_004A120C, D_004A121C, D_004A1204, D_004A11C8,
    D_004A1210, D_004A1214, D_004A124C, D_004A1264,
];

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

#[inline]
fn slot_addr(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// Set the `bIsActive` word of each singleton in `slots` to `value`. The original pipelines
/// the loads one singleton ahead of the stores; keep that order for aliasing slots.
fn set_race_flags(c: &mut Cpu, value: u32, slots: &[u32]) {
    let at = slot_addr(c, slots[0]);
    let mut prev = c.lw(at) as u32;
    for &off in &slots[1..] {
        let at = slot_addr(c, off);
        let next = c.lw(at) as u32;
        c.sw(prev.wrapping_add(IFACE_ACTIVE), value as u64);
        prev = next;
    }
    c.sw(prev.wrapping_add(IFACE_ACTIVE), value as u64);
}

// --- BEPostRace_Exit / Enter and BEPreRace_Exit / Enter (0x1564b0 .. 0x156750). ----------------

/// `void BEPostRace_Exit()` (0x1564b0): clear `bIsActive` on the eleven post-race singletons.
pub fn be_post_race_exit(c: &mut Cpu) {
    set_race_flags(c, 0, POST_RACE_SLOTS);
}

/// `void BEPostRace_Enter()` (0x156510): set `bIsActive` on the eleven post-race singletons.
pub fn be_post_race_enter(c: &mut Cpu) {
    set_race_flags(c, 1, POST_RACE_SLOTS);
}

/// `void BEPreRace_Exit()` (0x1566e8): clear `bIsActive` on the twelve pre-race singletons.
pub fn be_pre_race_exit(c: &mut Cpu) {
    set_race_flags(c, 0, PRE_RACE_SLOTS);
}

/// `void BEPreRace_Enter()` (0x156750): set `bIsActive` on the twelve pre-race singletons.
pub fn be_pre_race_enter(c: &mut Cpu) {
    set_race_flags(c, 1, PRE_RACE_SLOTS);
}

// --- BE_ResetProfileCharacters (0x1567b8). ------------------------------------------------------

/// `void BE_ResetProfileCharacters(sBEPlayerData* self, int arg)` (0x1567b8): call
/// `BE_InitCharProfile(self + i*0xf88, i, arg)` for `i = 0..9`.
pub fn be_reset_profile_characters(c: &mut Cpu, self_full: u64, arg: u64) -> R<()> {
    let mut record = self_full;
    for i in 0..RIDER_COUNT {
        let _ = call_full(c, BE_INIT_CHAR_PROFILE, [record, sx(i), arg, 0, 0, 0, 0, 0])?;
        record = sx((record as u32).wrapping_add(RIDER_STRIDE));
        if i + 1 < RIDER_COUNT && event_due(c) {
            deliver_event_here(c, INIT_CHAR_PROFILE_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- BE_ResetProfileRivalries (0x156810). ------------------------------------------------------

/// `void BE_ResetProfileRivalries(sBEPlayerData* self)` (0x156810): call
/// `BE_ResetCharRivalries(self + i*0xf88, i)` for `i = 0..9`.
pub fn be_reset_profile_rivalries(c: &mut Cpu, self_full: u64) -> R<()> {
    let mut record = self_full;
    for i in 0..RIDER_COUNT {
        let _ = call_full(
            c,
            BE_RESET_CHAR_RIVALRIES,
            [record, sx(i), 0, 0, 0, 0, 0, 0],
        )?;
        record = sx((record as u32).wrapping_add(RIDER_STRIDE));
        if i + 1 < RIDER_COUNT && event_due(c) {
            deliver_event_here(c, RESET_RIVALRIES_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- BE_BackupCharacter / BE_RestoreCharacter (0x156950 / 0x156988). ---------------------------

/// `void BE_BackupCharacter(sBEPlayerData* data, int charID)` (0x156950): remember the low
/// byte of `charID` at `gp-0x1e94`, then copy the rider's 0xf88-byte record to `0x4c4090`.
pub fn be_backup_character(c: &mut Cpu, self_addr: u32, rider: u32) -> R<()> {
    let slot = slot_addr(c, D_004A125C);
    c.sb(slot, rider as u64);
    let record = self_addr.wrapping_add(rider.wrapping_mul(RIDER_STRIDE));
    let _ = ssx3_game_libc::mem::call_ea_mem_copy(c, D_004C4090, record, RIDER_STRIDE)?;
    Ok(())
}

/// `void BE_RestoreCharacter(sBEPlayerData* data)` (0x156988): copy `0x4c4090` back to the
/// character record of the remembered (signed `lb`) rider index.
pub fn be_restore_character(c: &mut Cpu, self_addr: u32) -> R<()> {
    let slot = slot_addr(c, D_004A125C);
    let index = c.lb(slot) as i32;
    let record = self_addr.wrapping_add((index as u32).wrapping_mul(RIDER_STRIDE));
    let _ = ssx3_game_libc::mem::call_ea_mem_copy(c, record, D_004C4090, RIDER_STRIDE)?;
    Ok(())
}

// --- BE_CopyProfileCharacters (0x156858). ------------------------------------------------------

/// `void cBEProfileLib_copy(sBEPlayerData* dst, sBEPlayerData* src)` (0x156858): copy each of
/// the ten 0xf88-byte rider records, keep the destination's old `+0x288` index pointer (its
/// "Profile Bolts Map"), fill that map with `-1` for `bolt_count` entries (signed `lw` of
/// `gp-0x1f08`), then walk the 525 copied 4-byte bolt entries at `+0x290` and write the entry
/// number into `map[id]` for each non-negative signed `lh` id. The map's slots go through
/// `ssx3_game_base::profile_bolts` (the typed map when one holds the address, else the guest
/// halfwords). The old body re-read the count on every pass; nothing in the loop writes it.
pub fn be_copy_profile_characters(c: &mut Cpu, dst: u32, src: u32) -> R<()> {
    for i in 0..RIDER_COUNT {
        let offset = i.wrapping_mul(RIDER_STRIDE);
        let record = dst.wrapping_add(offset);
        let map = c.lw(record.wrapping_add(RIDER_INDEX)) as u32;
        let src_record = src.wrapping_add(offset);
        let _ = ssx3_game_libc::mem::call_ea_mem_copy(c, record, src_record, RIDER_STRIDE)?;
        let at = slot_addr(c, D_004A11E8);
        let count = c.lw(at) as i64;
        c.sw(record.wrapping_add(RIDER_INDEX), map as u64);
        if count > 0 {
            fill_unset(c, map, count as u32);
        }
        for n in 0..BOLT_ENTRY_COUNT {
            let entry = record.wrapping_add(RIDER_BOLT_ENTRIES + n * BOLT_ENTRY_STRIDE);
            let id = c.lh(entry) as i64;
            if id >= 0 {
                set_bolt_slot(c, map, id as u32, n as i16);
            }
        }
    }
    Ok(())
}

/// `map[0..n] = -1`: in one pass over the typed slots when a live map holds them all, else slot
/// by slot (the guest halfwords past a typed map's end).
fn fill_unset(c: &mut Cpu, map: u32, n: u32) {
    let filled = c.live_array::<ProfileBoltsMap>(map).is_some_and(|m| {
        let fits = m.len() >= n;
        if fits {
            m.slots_mut()[..n as usize].fill(-1);
        }
        fits
    });
    if !filled {
        for j in 0..n {
            set_bolt_slot(c, map, j, -1);
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_post_race_exit(c: &mut Cpu) {
    adapt(c, e_be_post_race_exit)
}

fn e_be_post_race_exit(c: &mut Cpu, _: &Args) -> Done {
    be_post_race_exit(c);
    Ok(Out::VOID)
}

fn a_be_post_race_enter(c: &mut Cpu) {
    adapt(c, e_be_post_race_enter)
}

fn e_be_post_race_enter(c: &mut Cpu, _: &Args) -> Done {
    be_post_race_enter(c);
    Ok(Out::VOID)
}

fn a_be_pre_race_exit(c: &mut Cpu) {
    adapt(c, e_be_pre_race_exit)
}

fn e_be_pre_race_exit(c: &mut Cpu, _: &Args) -> Done {
    be_pre_race_exit(c);
    Ok(Out::VOID)
}

fn a_be_pre_race_enter(c: &mut Cpu) {
    adapt(c, e_be_pre_race_enter)
}

fn e_be_pre_race_enter(c: &mut Cpu, _: &Args) -> Done {
    be_pre_race_enter(c);
    Ok(Out::VOID)
}

fn a_be_reset_profile_characters(c: &mut Cpu) {
    adapt(c, e_be_reset_profile_characters)
}

fn e_be_reset_profile_characters(c: &mut Cpu, a: &Args) -> Done {
    be_reset_profile_characters(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_be_reset_profile_rivalries(c: &mut Cpu) {
    adapt(c, e_be_reset_profile_rivalries)
}

fn e_be_reset_profile_rivalries(c: &mut Cpu, a: &Args) -> Done {
    be_reset_profile_rivalries(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_be_backup_character(c: &mut Cpu) {
    adapt(c, e_be_backup_character)
}

fn e_be_backup_character(c: &mut Cpu, a: &Args) -> Done {
    be_backup_character(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_be_restore_character(c: &mut Cpu) {
    adapt(c, e_be_restore_character)
}

fn e_be_restore_character(c: &mut Cpu, a: &Args) -> Done {
    be_restore_character(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_be_copy_profile_characters(c: &mut Cpu) {
    adapt(c, e_be_copy_profile_characters)
}

fn e_be_copy_profile_characters(c: &mut Cpu, a: &Args) -> Done {
    be_copy_profile_characters(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// BE_ResetProfileRivalries called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_reset_profile_rivalries(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00156810;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_reset_profile_rivalries)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_reset_profile_rivalries(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0015_64b0, a_be_post_race_exit, "BEPostRace_Exit"),
    (0x0015_6510, a_be_post_race_enter, "BEPostRace_Enter"),
    (0x0015_66e8, a_be_pre_race_exit, "BEPreRace_Exit"),
    (0x0015_6750, a_be_pre_race_enter, "BEPreRace_Enter"),
    (
        0x0015_67b8,
        a_be_reset_profile_characters,
        "BE_ResetProfileCharacters",
    ),
    (
        0x0015_6810,
        a_be_reset_profile_rivalries,
        "BE_ResetProfileRivalries",
    ),
    (0x0015_6950, a_be_backup_character, "BE_BackupCharacter"),
    (0x0015_6988, a_be_restore_character, "BE_RestoreCharacter"),
    (
        0x0015_6858,
        a_be_copy_profile_characters,
        "BE_CopyProfileCharacters",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::profile_bolts::adopt_profile_bolts_map;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beprepoststate`).
    const GATE: u32 = DATA + 0x3270;
    const MAGIC: u32 = 0x5e23_0028;

    /// Private fixture range: DATA + 0x10c_0000 .. DATA + 0x110_0000.
    const F: u32 = DATA + 0x10c_0000;
    const CFG_MARKER: u32 = F + 0x3f000;

    // --- Gated fake callees (the real bodies run when the gate is off). ----------------------

    fn fake_init_char_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_reset_char_rivalries(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if c.bus.read32(CFG_MARKER) == MAGIC {
            let dst = c.g[A0][0] as u32;
            c.sw(dst.wrapping_add(RIDER_INDEX), 0xdead_beef);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0015_1600, fake_init_char_profile);
            hook(0x0015_19e0, fake_reset_char_rivalries);
            hook(0x003e_6574, fake_mem_copy);
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CFG_MARKER, 0);
        arm();
        r
    }

    // --- Race visibility flags. ----------------------------------------------------------------

    fn race_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let base = F + 0x1000 + (seed % 4) * 0x200;
        let slots = [
            D_004A11B4, D_004A11C0, D_004A1208, D_004A11C4, D_004A120C, D_004A121C, D_004A1204,
            D_004A11C8, D_004A1210, D_004A1214, D_004A124C, D_004A1264,
        ];
        for (i, off) in slots.into_iter().enumerate() {
            let obj = base + 0x40 * i as u32;
            for k in 0..8u32 {
                c.bus.write32(obj + 4 * k, r.next_u32());
            }
            c.bus.write32(GAME_GP.wrapping_sub(off), obj);
        }
    }

    // Branch coverage: straight-line leaf (no branches); all 11/12 pipeline loads and stores
    // execute for every seed. Not reached: none.
    #[test]
    fn be_post_race_exit_boundary() {
        fakes::boundary_mapped(
            a_be_post_race_exit,
            8,
            &|c, seed| race_fixture(c, seed, 0x0015_64b0),
            fakes::kernel_map,
            &[],
        );
    }

    // Branch coverage: straight-line leaf (no branches); all 11 loads and stores execute.
    #[test]
    fn be_post_race_enter_boundary() {
        fakes::boundary_mapped(
            a_be_post_race_enter,
            8,
            &|c, seed| race_fixture(c, seed, 0x0015_6510),
            fakes::kernel_map,
            &[],
        );
    }

    // Branch coverage: straight-line leaf (no branches); all 12 loads and stores execute.
    #[test]
    fn be_pre_race_exit_boundary() {
        fakes::boundary_mapped(
            a_be_pre_race_exit,
            8,
            &|c, seed| race_fixture(c, seed, 0x0015_66e8),
            fakes::kernel_map,
            &[],
        );
    }

    // Branch coverage: straight-line leaf (no branches); all 12 loads and stores execute.
    #[test]
    fn be_pre_race_enter_boundary() {
        fakes::boundary_mapped(
            a_be_pre_race_enter,
            8,
            &|c, seed| race_fixture(c, seed, 0x0015_6750),
            fakes::kernel_map,
            &[],
        );
    }

    // --- BE_ResetProfileCharacters. -------------------------------------------------------------
    // Branches reached: all ten loop iterations (nine back-edge tests), whole 64-bit `self`
    // and `arg` forwarded (zero, small, high-word and all-ones values; non-canonical high word
    // on the first forwarded `self`). Not reached: the event back edge (never due natively at
    // 60 Hz) and the callee-unwind early return (the fakes return to `ra`).
    #[test]
    fn be_reset_profile_characters_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0015_67b8);
            let self_addr = F + 0x1000 + (seed % 8) * 0x1000;
            let self_full = if seed & 1 != 0 {
                0xdead_beef_0000_0000 | self_addr as u64
            } else {
                self_addr as u64
            };
            let arg = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0x1_0000_0000,
                3 => 0xffff_ffff_ffff_ffff,
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
            for k in 0..0x100 / 4 {
                c.bus.write32(self_addr + 4 * k, r.next_u32());
            }
            c.g[A0][0] = self_full;
            c.g[A1][0] = arg;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        };
        fakes::boundary(a_be_reset_profile_characters, 20, &setup);
    }

    // --- BE_ResetProfileRivalries. --------------------------------------------------------------
    // Branches reached: all ten loop iterations (nine back-edge tests), whole 64-bit `self`
    // forwarded (canonical and non-canonical high word), `a1 = 0..9`. Not reached: the event
    // back edge (never due natively at 60 Hz) and the callee-unwind early return.
    #[test]
    fn be_reset_profile_rivalries_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0015_6810);
            let self_addr = F + 0x1000 + (seed % 4) * 0x1000;
            for k in 0..0x100 / 4 {
                c.bus.write32(self_addr + 4 * k, r.next_u32());
            }
            c.g[A0][0] = if seed & 1 != 0 {
                0xdead_beef_0000_0000 | self_addr as u64
            } else {
                self_addr as u64
            };
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        };
        fakes::boundary(a_be_reset_profile_rivalries, 12, &setup);
    }

    // --- BE_BackupCharacter / BE_RestoreCharacter. ----------------------------------------------
    // Branches reached: the byte store/load at `gp-0x1e94` and the signed `lb`/`mult` address
    // path (positive and negative rider indexes including 0xff/-1, 0x80000000 and 0x1ff; high
    // halves varied on the incoming words). Not reached: the callee-unwind early return.
    #[test]
    fn be_backup_character_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0015_6950);
            let self_addr = F + 0x8000 + (seed % 8) * 0x100;
            let rider = match seed % 8 {
                0 => 0u32,
                1 => 1,
                2 => 7,
                3 => 0x1ff,
                4 => 0xffff_ffff,
                5 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | self_addr as u64;
            c.g[A1][0] = ((r.next_u32() as u64) << 32) | rider as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        };
        fakes::boundary(a_be_backup_character, 16, &setup);
    }

    // Branch coverage: signed byte values 0, positive and negative (0, 1, 7, -1, -2, -4..4).
    #[test]
    fn be_restore_character_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0015_6988);
            let self_addr = F + 0x1_0000 + (seed % 4) * 0x100;
            let idx: i8 = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 7,
                3 => -1,
                4 => -2,
                _ => ((r.next_u32() % 9) as i8) - 4,
            };
            c.bus.write8(GAME_GP.wrapping_sub(D_004A125C), idx as u8);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | self_addr as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        };
        fakes::boundary(a_be_restore_character, 16, &setup);
    }

    // --- BE_CopyProfileCharacters. --------------------------------------------------------------
    // Branches reached: ten record iterations, bolt count <= 0 (negative and zero) and > 0
    // (1, 2, 7 and 525 index-fill iterations), both the negative-id skip and non-negative-id
    // store paths of the 525-entry scan, index pointer saved before MEM_copy and restored after
    // the fake clobbers `record+0x288`, record strides varied by seed, and the ten maps typed
    // (live "Profile Bolts Map"s, seeds 6..11: every count once each way) or guest halfwords.
    // Not reached: the callee-unwind early return.
    #[test]
    fn be_copy_profile_characters_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0015_6858);
            c.bus.write32(CFG_MARKER, MAGIC);
            let dst = F + (seed % 4) * 0x800;
            let src = F + 0x1_0000 + (seed % 4) * 0x800;
            fill(c, &mut r, dst, RIDER_COUNT * RIDER_STRIDE / 4);
            fill(c, &mut r, src, RIDER_COUNT * RIDER_STRIDE / 4);
            for i in 0..RIDER_COUNT {
                let rec = dst + i * RIDER_STRIDE;
                let idx = F + 0x2_0000 + i * 0xb00;
                for k in 0..0xb00 / 2 {
                    c.bus.write16(idx + 2 * k, 0x55aa);
                }
                c.bus.write32(rec + RIDER_INDEX, idx);
                for n in 0..BOLT_ENTRY_COUNT {
                    let id: i16 = match (n + i + seed) % 7 {
                        0 => -1,
                        1 => i16::MIN,
                        2 => 0,
                        3 => (r.next_u32() % 8) as i16,
                        4 => (r.next_u32() % BOLT_ENTRY_COUNT) as i16,
                        5 => (r.next_u32() % 3) as i16 - 1,
                        _ => -((r.next_u32() % 3) as i16) - 1,
                    };
                    c.bus
                        .write16(rec + RIDER_BOLT_ENTRIES + BOLT_ENTRY_STRIDE * n, id as u16);
                }
            }
            let count: i32 = match seed % 6 {
                0 => -1,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 7,
                _ => 525,
            };
            c.bus
                .write32(GAME_GP.wrapping_sub(D_004A11E8), count as u32);
            // Half of the seeds give each map its block and adopt it, after its last raw write.
            if (seed / 6) % 2 == 1 {
                for i in 0..RIDER_COUNT {
                    let idx = F + 0x2_0000 + i * 0xb00;
                    c.note_block(idx, 0xb00);
                    adopt_profile_bolts_map(c, idx);
                }
            }
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | dst as u64;
            c.g[A1][0] = ((r.next_u32() as u64) << 32) | src as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        };
        fakes::boundary(a_be_copy_profile_characters, 12, &setup);
    }
}
