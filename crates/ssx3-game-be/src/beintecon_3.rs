//! `beintecon_3` (be), native (`docs/plans/single-loop.md`, cluster n47, list
//! `list-n47-be`): `BE_EnsureDefaultBoltsEquipped`.
//!
//! The character profile (kind byte, key table and items), the bolt database and its group table
//! stay in guest RAM at their real layouts through the named offsets below. Calls into code that
//! is still register-level stay `call_full` calls by address with whole 64-bit argument lanes.
//!
//! `Bolts_CollectChildren` is the typed owned core `crate::belibrary_5::bolts_collect_children_value`,
//! called directly: it returns the bolt pointer list as a Rust `Vec`, so no guest buffer is lent.
//!
//! Not reproduced on purpose: cycle charges, the `0x8b0`-byte guest frame and saved registers,
//! stale argument registers for callees that ignore them, and the event back edges (native code
//! charges no cycles). Kernel services: none.

use crate::abi::{arg64, set_ret};
use crate::belibrary_5::bolts_collect_children_value;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::profile_bolts::bolt_slot;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BOLTS_GET_DB: u32 = 0x0014_bdb8;
const BOLTS_GET_CHAR_TABLE4: u32 = 0x0014_dc50;
const BOLTS_GET_CHAR_TABLE4_COUNT: u32 = 0x0014_dc40;
const BE_SET_CHAR_PROFILE_BOLT_EQUIPPED: u32 = 0x0015_1c90;

// --- Guest data and field offsets. -------------------------------------------------------------

/// Character profile: kind byte, bolt id lookup (shorts) and items (4 bytes: id, flags).
const PROFILE_KIND: u32 = 0xbc0;
const PROFILE_LOOKUP: u32 = 0x288;
const PROFILE_ITEMS: u32 = 0x290;
const ITEM_FLAGS: u32 = 0x2;
const ITEM_OWNED: u64 = 0x10;
/// Bolt definition: id at `+4`, flags at `+0x34` (bit `0x10`: the default of its group).
const BOLT_DEF_ID: u32 = 0x4;
const BOLT_DEF_FLAGS: u32 = 0x34;
const BOLT_DEF_DEFAULT: u64 = 0x10;
/// Equipment group (8 bytes): id at `+4`, default bolt (prize) at `+6`.
const GROUP_STRIDE: u32 = 0x8;
const GROUP_ID: u32 = 0x4;
const GROUP_PRIZE: u32 = 0x6;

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

// --- BE_EnsureDefaultBoltsEquipped (0x1521f0). -------------------------------------------------

/// `int BE_EnsureDefaultBoltsEquipped(self)` (0x1521f0): for each equipment group of the
/// character's kind, when none of the group's bolts (`Bolts_CollectChildren`, all depths) is
/// both owned (item flag `0x10`, an item-less bolt reads address 2) and a default (definition
/// flag `0x10`), equip the group's default bolt through `BE_SetCharProfileBoltEquipped`. Returns
/// 0 as soon as an equip fails, else 1. The profile's id lookup (`+0x288`, the "Profile Bolts
/// Map") is read through `ssx3_game_base::profile_bolts`.
pub fn be_ensure_default_bolts_equipped(c: &mut Cpu, this: u64) -> R<u32> {
    let at = this as u32;
    let db = call_full(c, BOLTS_GET_DB, [0; 8])?;
    let kind = c.lb(at.wrapping_add(PROFILE_KIND));
    let mut group = call_full(c, BOLTS_GET_CHAR_TABLE4, [db, kind, 0, 0, 0, 0, 0, 0])? as u32;
    let kind = c.lb(at.wrapping_add(PROFILE_KIND));
    let count = call_full(c, BOLTS_GET_CHAR_TABLE4_COUNT, [db, kind, 0, 0, 0, 0, 0, 0])?;
    if (count as i64) <= 0 {
        return Ok(1);
    }
    let mut i: i64 = 0;
    loop {
        let kind = c.lb(at.wrapping_add(PROFILE_KIND));
        let group_id = c.lh(group.wrapping_add(GROUP_ID));
        let list = bolts_collect_children_value(c, db, kind, group_id, u64::MAX, 1)?;
        let found = list.len() as i64;
        let lookup = c.lw(at.wrapping_add(PROFILE_LOOKUP)) as u32;
        let mut j: i64 = 0;
        while j < found {
            let bolt = list[j as usize];
            let id = c.lh(bolt.wrapping_add(BOLT_DEF_ID));
            let index = bolt_slot(c, lookup, id as u32);
            let item = if index < 0 {
                0
            } else {
                at.wrapping_add(PROFILE_ITEMS)
                    .wrapping_add((index as u32).wrapping_shl(2))
            };
            if c.lhu(item.wrapping_add(ITEM_FLAGS)) & ITEM_OWNED != 0
                && c.lw(bolt.wrapping_add(BOLT_DEF_FLAGS)) & BOLT_DEF_DEFAULT != 0
            {
                break;
            }
            j += 1;
        }
        if j == found {
            let prize = c.lh(group.wrapping_add(GROUP_PRIZE));
            let ok = call_full(
                c,
                BE_SET_CHAR_PROFILE_BOLT_EQUIPPED,
                [this, prize, 1, 0, 0, 0, 0, 0],
            )?;
            if ok == 0 {
                return Ok(0);
            }
        }
        i += 1;
        if i >= count as i64 {
            return Ok(1);
        }
        group = group.wrapping_add(GROUP_STRIDE);
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_be_ensure_default_bolts_equipped(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = be_ensure_default_bolts_equipped(c, arg64(c, 0)) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0015_21f0,
    a_be_ensure_default_bolts_equipped,
    "BE_EnsureDefaultBoltsEquipped",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
    use ssx3_game_base::profile_bolts::adopt_profile_bolts_map;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (n47, list `list-n47-be`).
    const GATE: u32 = DATA + 0x3e90;
    const MAGIC: u32 = 0x5e47_be03;

    /// Private fixture range: DATA + 0x11c_0000 .. DATA + 0x120_0000.
    const F: u32 = DATA + 0x11c_0000;
    const RESULT: u32 = F;
    const CFG_DB: u32 = F + 0x20;
    const CFG_TABLE4: u32 = F + 0x28;
    const CFG_COUNT: u32 = F + 0x30;
    const CFG_EQUIP: u32 = F + 0x38;
    const CFG_CALLS: u32 = F + 0x40;
    const CFG_UNWIND: u32 = F + 0x44;
    const JOURNAL: u32 = F + 0x100;
    const PROFILE: u32 = F + 0x1_0000;
    const LOOKUP: u32 = F + 0x2_0000;
    const DBX: u32 = F + 0x3_0000;
    const ENTRIES: u32 = F + 0x4_0000;
    const GROUPS: u32 = F + 0x5_0000;
    const RETURN: u32 = 0x0040_0000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn check_unwind(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND) {
            c.pc = 0xdead_0000 | (n << 4);
            true
        } else {
            false
        }
    }

    macro_rules! answer_fake {
        ($fake:ident, $gen:ident, $cfg:expr) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), ssx3_ee::s01::$gen);
                }
                if check_unwind(c) {
                    return;
                }
                c.g[V0][0] = c.bus.read64($cfg);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    answer_fake!(fake_get_db, f_0014bdb8__generated, CFG_DB);
    answer_fake!(fake_table4, f_0014dc50__generated, CFG_TABLE4);
    answer_fake!(fake_table4_count, f_0014dc40__generated, CFG_COUNT);

    fn fake_set_equipped(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_equipped),
                ssx3_ee::s01::f_00151c90__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        let n = c.bus.read32(JOURNAL);
        c.bus.write32(JOURNAL, n.wrapping_add(1));
        let a1 = c.g[A1][0];
        c.bus.write64(JOURNAL + 8 + 8 * (n & 7), a1);
        c.g[V0][0] = c.bus.read64(CFG_EQUIP);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014BDB8),
                fake_get_db,
                prev_cell(fake_get_db),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC50),
                fake_table4,
                prev_cell(fake_table4),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC40),
                fake_table4_count,
                prev_cell(fake_table4_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00151C90),
                fake_set_equipped,
                prev_cell(fake_set_equipped),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(RETURN);
        for i in 0..0x80u32 {
            put32(c, F + 4 * i, 0);
        }
        for i in 0..0x40u32 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        put32(c, CFG_UNWIND, u32::MAX);
        arm(c);
        r
    }

    fn record_result(c: &mut Cpu) {
        if c.pc == RETURN {
            let v = c.g[V0][0];
            put64(c, RESULT, v);
        }
    }

    fn old_ensure(c: &mut Cpu) {
        ssx3_ee::s01::f_001521f0__generated(c);
        record_result(c);
    }

    fn new_ensure(c: &mut Cpu) {
        a_be_ensure_default_bolts_equipped(c);
        record_result(c);
    }

    /// The old body's `Bolts_CollectChildren` (and its recursion) runs for real on the old side;
    /// the typed side calls the Rust function: those entries are not compared.
    fn map_drop_collect(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x0014_d608 {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    /// `BE_EnsureDefaultBoltsEquipped` against the generated body. Branches reached: group count
    /// zero / negative (early return 1) and 1..3 groups; per group no bolts (equip the default),
    /// bolts none owned (equip), an owned bolt that is a default (skip), owned but not default
    /// (continue, then equip), item-less bolts (lookup -1: flags read at address 2), the equip
    /// answer zero (return 0 at once) / nonzero, each fake call unwound, a high-bits profile
    /// lane, the id lookup a live typed "Profile Bolts Map" (half of the seeds) or guest
    /// halfwords. Not reached: lookup-mode collection (the group's lookup counts are zero).
    #[test]
    fn be_ensure_default_bolts_equipped_boundary() {
        fakes::boundary_mapped(
            old_ensure,
            new_ensure,
            400,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_21f0);
                fill(c, &mut r, PROFILE, 0x400);
                for i in 0..0x400u32 {
                    put32(c, DBX + 4 * i, 0);
                }
                let kind = (seed % 3) as u8;
                c.bus.write8(PROFILE + PROFILE_KIND, kind);
                put32(c, PROFILE + PROFILE_LOOKUP, LOOKUP);
                // Groups: ids 0..2, prizes 20.. (the bolt `id` field doubles as the child key of
                // the collection: ids 10.. never match a group key, so child frames are empty).
                let ngroups = [3i32, 1, 2, 0, -1, 2, 3][((seed / 3) % 7) as usize];
                for g in 0..3u32 {
                    put32(c, GROUPS + GROUP_STRIDE * g, r.next_u32());
                    c.bus
                        .write16(GROUPS + GROUP_STRIDE * g + GROUP_ID, g as u16);
                    c.bus
                        .write16(GROUPS + GROUP_STRIDE * g + GROUP_PRIZE, 20 + g as u16);
                }
                // Bolts of `kind`, sorted by key: group g has (seed / 5 + g) % 3 of them.
                let mut n = 0u32;
                for g in 0..3u32 {
                    for _ in 0..((seed / 5 + g) % 3) {
                        let e = ENTRIES + 0x38 * n;
                        for k in 0..0x38 / 4 {
                            put32(c, e + 4 * k, 0);
                        }
                        let id = 10 + n as u16;
                        c.bus.write16(e + BOLT_DEF_ID, id);
                        c.bus.write16(e + 6, g as u16);
                        let default = (seed / 7 + n) % 3 == 0;
                        put32(c, e + BOLT_DEF_FLAGS, if default { 0x10 } else { 0 });
                        let missing = (seed / 11 + n) % 5 == 0;
                        c.bus.write16(
                            LOOKUP + 2 * id as u32,
                            if missing { 0xffff } else { n as u16 },
                        );
                        c.bus.write16(PROFILE + PROFILE_ITEMS + 4 * n, id);
                        let owned = (seed / 13 + n) % 2 == 0;
                        c.bus.write16(
                            PROFILE + PROFILE_ITEMS + 4 * n + ITEM_FLAGS,
                            if owned { 0x10 } else { 0 },
                        );
                        n += 1;
                    }
                }
                // Half of the seeds read the id lookup from a live typed map, adopted after its
                // last raw write.
                if (seed / 23) % 2 == 1 {
                    c.note_block(LOOKUP, 0x40);
                    adopt_profile_bolts_map(c, LOOKUP);
                }
                // The group's table: `kind` selects the lookup/first/count words (group slot
                // `kind`), entries start at 0.
                put32(c, DBX + 4, ENTRIES);
                put32(c, DBX + 4 * kind as u32 + 0xa4, 0);
                put32(c, DBX + 4 * kind as u32 + 0x2c, n);
                put32(c, DBX + 4 * kind as u32 + 0x11c, 0);
                put64(c, CFG_DB, DBX as u64 | high_bits(&mut r, seed / 2));
                put64(c, CFG_TABLE4, GROUPS as u64 | high_bits(&mut r, seed / 3));
                put64(c, CFG_COUNT, ngroups as i64 as u64);
                put64(
                    c,
                    CFG_EQUIP,
                    [1u64, 1, 0, 1u64 << 32][((seed / 17) % 4) as usize],
                );
                put32(
                    c,
                    CFG_UNWIND,
                    if seed % 9 == 8 {
                        (seed / 9) % 6
                    } else {
                        u32::MAX
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed / 5) | PROFILE as u64;
            },
            map_drop_collect,
            &[],
        );
    }
}
