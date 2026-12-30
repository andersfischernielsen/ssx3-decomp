//! `beintecon` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintecon-1`): the economy interface getters/mutators, the character-profile
//! lifecycle helpers, the bolt ownership/equipment flags and the default-bolt application.
//!
//! The economy records (`D_004A6CA8`, `profile * 0x9b50`, `character * 0xf88`, money at `+0xac4`,
//! total earned at `+0xac8`, peak bits at `+0x278`), the attribute cost table (`0x440554`), the
//! rivalry colour tables (`0x4406fc` / `0x440700` and `0x4a1218`), the character profile fields
//! (`lookup` pointer at `+0x288`, `count` at `+0x28c`, items at `+0x290` flags at `+2`, kind
//! byte at `+0xbc0`), the bolt database (`D_004A6750`, definitions at `+4`), and the rider
//! profile / character lookup tables (`0x5305b0`, `0x535b20`) stay in guest RAM at their real
//! layouts and are reached through the named offsets below. The lookup itself (`mpBoltsMap`,
//! "Profile Bolts Map") is typed state: its slots are read through
//! `ssx3_game_base::profile_bolts::bolt_slot`.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (`a0`..`a3`, `t0`..`t3`), so the call logs match the generated bodies'
//! (same-unit calls included: `BEEconInt_AddMoney` and `BE_SetCharProfileBoltEquipped`).
//! Whole incoming argument lanes that the old bodies compare (`rider` against 2, `player`,
//! `peak`, `unlocked`, `on`) or forward unchanged are passed on whole; 32-bit fields and
//! addresses use the low word. Event back-edge checks are kept in the restore and rivalry loops;
//! the bolt equip and default-bolt loops have none (native code charges no cycles, and the 60 Hz
//! boundary fixtures never make an event due).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, LO/HI leftovers of `mult`, and the private
//! stack copy of the three rivalry source bytes (read once from `0x4a1218` into Rust bytes).
//! Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::profile_bolts::bolt_slot;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BEE_CON_INT_ADD_MONEY: u32 = 0x0015_0a90;
const BEE_CON_INT_SET_BOLT_EQUIPPED: u32 = 0x0015_1c90;
const BEE_CON_INT_APPLY_BOLT_DEPS: u32 = 0x0015_1ef0;
const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const BOLTS_GET_DB: u32 = 0x0014_bdb8;
const BOLTS_FIND_BOLT_INDEX: u32 = 0x0014_d448;
const BOLTS_FIND_FIRST_CHILD: u32 = 0x0014_d558;
const BOLTS_COUNT_CHILDREN: u32 = 0x0014_d4c8;
const BOLTS_GET_CHAR_TABLE4_COUNT: u32 = 0x0014_dc40;
const BOLTS_GET_CHAR_TABLE4: u32 = 0x0014_dc50;
const BOLTS_GET_CHAR_BOLT_COUNT: u32 = 0x0014_d988;
const BOLTS_GET_CHAR_BOLTS: u32 = 0x0014_d998;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `D_004A6CA8`: economy records (`profile * 0x9b50 + character * 0xf88`).
const ECON_RECORDS: u32 = 0x004a_6ca8;
const ECON_PROFILE_STRIDE: u32 = 0x9b50;
const ECON_CHAR_STRIDE: u32 = 0xf88;
const ECON_MONEY: u32 = 0xac4;
const ECON_TOTAL_EARNED: u32 = 0xac8;
const ECON_PEAK_BITS: u32 = 0x278;

/// `gp - 0x1edc`: the `BEEconInt` singleton pointer.
const GP_ECON_INSTANCE_OFFSET: u32 = 0x1edc;

/// `BEEconInt_GetInstance` allocation constants.
const ECON_INSTANCE_SIZE: u64 = 0x10;
const ECON_INSTANCE_NAME: u32 = 0x460000 - 0x58e8;
const ECON_INSTANCE_VTABLE: u32 = 0x460000 - 0x5388;
const ECON_INSTANCE_VTABLE_OFF: u32 = 0x0c;
const ECON_INSTANCE_FLAG_OFF: u32 = 0x08;

/// Attribute cost table: `D_00440554` + `attribute * 8`.
const ECON_ATTRIBUTE_COST: u32 = 0x0044_0554;

/// Rivalry colour source (`D_004A1218`, three bytes) and the two tables at `0x4406fc` / `0x440700`.
const RIVALRY_COLOUR_SOURCE: u32 = 0x004a_1218;
const RIVALRY_TABLE1: u32 = 0x0044_06fc;
const RIVALRY_TABLE2: u32 = 0x0044_0700;
const RIVALRY_TABLE_STRIDE: u32 = 0x0c;
const RIVALRY_COLOURS: u64 = 10;
const RIVALRY_RECORD_BYTES: u32 = 3;
const RIVALRY_COLOUR_BASE: u32 = 0xbc1;

/// Character profile fields.
const PROFILE_LOOKUP: u32 = 0x288;
const PROFILE_COUNT: u32 = 0x28c;
const PROFILE_ITEMS: u32 = 0x290;
const ITEM_FLAGS: u32 = 0x02;

/// Item flags.
const ITEM_OWNED: u16 = 0x10;
const ITEM_BOUGHT: u16 = 0x02;
const ITEM_EQUIPPED: u16 = 0x10;
const ITEM_RELATED: u16 = 0x04;
const ITEM_VISIBLE_MASK: u16 = 0xfffd;

/// `D_004A6750`: the bolt database.
const BOLT_DB: u32 = 0x004a_6750;
const BOLT_DB_DEFS: u32 = 0x04;
const BOLT_DEFS_STRIDE: u32 = 0x38;
const BOLT_DEF_ID: u32 = 0x04;
const BOLT_DEF_REL: u32 = 0x06;
const BOLT_DEF_PRICE: u32 = 0x0e;
const BOLT_DEF_FLAGS: u32 = 0x34;
const BOLT_DEF_EXCLUSIVE: u32 = 0x01;
const BOLT_DEF_FORCED: u32 = 0x08;
const BOLT_REL_OTHER: u32 = 0x04;
const BOLT_REL_FLAGS: u32 = 0x34;
const BOLT_REL_FORCED: u32 = 0x08;
const BOLT_CHILD_STRIDE: u32 = 0x38;
const BOLT_KIND: u32 = 0xbc0;

/// Loop back-edge heads.
const RESTORE_FLAGS_LOOP_HEAD: u32 = 0x0015_15d0;
const RIVALRIES_LOOP_HEAD: u32 = 0x0015_1a30;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

#[inline]
fn econ_address(profile: u32, character: u32) -> u32 {
    ECON_RECORDS
        .wrapping_add(profile.wrapping_mul(ECON_PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(ECON_CHAR_STRIDE))
}

/// The profile's item pointer for `id`, or 0 when the lookup entry is negative. The lookup is
/// the profile's "Profile Bolts Map" (`ssx3_game_base::profile_bolts`).
#[inline]
fn profile_item(c: &mut Cpu, profile: u32, id: u32) -> u32 {
    let lookup = c.lw(profile.wrapping_add(PROFILE_LOOKUP)) as u32;
    let index = bolt_slot(c, lookup, id);
    if index < 0 {
        0
    } else {
        profile
            .wrapping_add((index as u32).wrapping_shl(2))
            .wrapping_add(PROFILE_ITEMS)
    }
}

// --- BEEconInt_GetInstance (0x001508d8). -------------------------------------------------------

/// `BEEconInt *BEEconInt_GetInstance(void)` (0x1508d8): the `gp - 0x1edc` singleton, allocated
/// (`0x10` bytes, named `0x45a718`) and linked with `+8 = 0`, `+0xc = 0x45ac78` on first use.
/// Returns the sign-extended low word of the singleton word.
pub fn be_econ_int_get_instance(c: &mut Cpu) -> R<u32> {
    let global = (c.g[GP][0] as u32).wrapping_sub(GP_ECON_INSTANCE_OFFSET);
    if c.lw(global) != 0 {
        return Ok(c.lw(global) as u32);
    }
    let ptr_full = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [
            ECON_INSTANCE_SIZE,
            ECON_INSTANCE_NAME as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let ptr = ptr_full as u32;
    c.sw(ptr.wrapping_add(ECON_INSTANCE_FLAG_OFF), 0);
    c.sw(
        ptr.wrapping_add(ECON_INSTANCE_VTABLE_OFF),
        ECON_INSTANCE_VTABLE as u64,
    );
    c.sw(global, ptr as u64);
    Ok(c.lw(global) as u32)
}

// --- BEEconInt_GetMoney (0x00150928). ---------------------------------------------------------

/// `int BEEconInt_GetMoney(BEEconInt* self, int rider, int character)` (0x150928): 0 when the
/// whole 64-bit `rider` is signed `>= 2`, else the money word at `+0xac4`.
pub fn be_econ_int_get_money(c: &mut Cpu, rider_full: u64, character: u32) -> u32 {
    if (rider_full as i64) >= 2 {
        return 0;
    }
    let at = econ_address(rider_full as u32, character);
    c.lw(at.wrapping_add(ECON_MONEY)) as u32
}

// --- BEEconInt_GetRiderMoney (0x00150960). ----------------------------------------------------

/// `int BEEconInt_GetRiderMoney(BEEconInt* self, int rider)` (0x150960): resolve the rider's
/// profile/character with `BE_GetRiderProfile` / `BE_GetRiderCharacter`, then read the money
/// word at `0x4a6ca8 + profile * 0x9b50 + character * 0xf88 + 0xac4`.
pub fn be_econ_int_get_rider_money(c: &mut Cpu, rider_full: u64) -> R<u32> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let at = econ_address(profile as u32, character as u32);
    Ok(c.lw(at.wrapping_add(ECON_MONEY)) as u32)
}

// --- BEEconInt_GetTotalEarned (0x001509c0). ---------------------------------------------------

/// `int BEEconInt_GetTotalEarned(BEEconInt* self, int rider, int character)` (0x1509c0): as
/// `GetMoney`, the total-earned word at `+0xac8`.
pub fn be_econ_int_get_total_earned(c: &mut Cpu, rider_full: u64, character: u32) -> u32 {
    if (rider_full as i64) >= 2 {
        return 0;
    }
    let at = econ_address(rider_full as u32, character);
    c.lw(at.wrapping_add(ECON_TOTAL_EARNED)) as u32
}

// --- BEEconInt_GetRiderTotalEarned (0x001509f8). ----------------------------------------------

/// `int BEEconInt_GetRiderTotalEarned(BEEconInt* self, int rider)` (0x1509f8): as
/// `GetRiderMoney`, the total-earned word at `+0xac8`.
pub fn be_econ_int_get_rider_total_earned(c: &mut Cpu, rider_full: u64) -> R<u32> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let at = econ_address(profile as u32, character as u32);
    Ok(c.lw(at.wrapping_add(ECON_TOTAL_EARNED)) as u32)
}

// --- BEEconInt_AddMoney (0x00150a90). ---------------------------------------------------------

/// `int BEEconInt_AddMoney(BEEconInt* self, int rider, int character, int amount)` (0x150a90):
/// add `amount` to money (`+0xac4`) and total earned (`+0xac8`), returning the new money value.
pub fn be_econ_int_add_money(c: &mut Cpu, rider_full: u64, character: u32, amount: u32) -> u32 {
    if (rider_full as i64) >= 2 {
        return 0;
    }
    let at = econ_address(rider_full as u32, character);
    let money = c.lw(at.wrapping_add(ECON_MONEY)) as u32;
    let earned = c.lw(at.wrapping_add(ECON_TOTAL_EARNED)) as u32;
    let new_money = money.wrapping_add(amount);
    let new_earned = earned.wrapping_add(amount);
    c.sw(at.wrapping_add(ECON_TOTAL_EARNED), new_earned as u64);
    c.sw(at.wrapping_add(ECON_MONEY), new_money as u64);
    new_money
}

// --- BEEconInt_AddRiderMoney (0x00150ae0). ----------------------------------------------------

/// `void BEEconInt_AddRiderMoney(BEEconInt* self, int rider, int amount)` (0x150ae0): resolve
/// profile/character and call `BEEconInt_AddMoney(self, profile, character, amount)`, forwarding
/// the whole 64-bit `self`, `amount` and the callee's whole 64-bit answers. Leaves its `v0`.
pub fn be_econ_int_add_rider_money(
    c: &mut Cpu,
    self_full: u64,
    rider_full: u64,
    amount_full: u64,
) -> R<()> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        BEE_CON_INT_ADD_MONEY,
        [self_full, profile, character, amount_full, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- BEEconInt_SpendMoney (0x00150b48). -------------------------------------------------------

/// `int BEEconInt_SpendMoney(BEEconInt* self, int rider, int character, int amount)`
/// (0x150b48): subtract `amount` from money (`+0xac4`), returning the new value.
pub fn be_econ_int_spend_money(c: &mut Cpu, rider_full: u64, character: u32, amount: u32) -> u32 {
    if (rider_full as i64) >= 2 {
        return 0;
    }
    let at = econ_address(rider_full as u32, character);
    let money = c.lw(at.wrapping_add(ECON_MONEY)) as u32;
    let new_money = money.wrapping_sub(amount);
    c.sw(at.wrapping_add(ECON_MONEY), new_money as u64);
    new_money
}

// --- BE_SetCharStateFlagCheat (0x00150b88). ---------------------------------------------------

/// `int BE_SetCharStateFlagCheat(self, player, character, peak, unlocked)` (0x150b88): for a
/// signed 64-bit `player < 2`, toggle peak bit 1 (`peak == 1`, bit `0x1000`) or bit 2
/// (`peak == 2`, bit `0x2000`) of the economy record at `+0x278` to `(unlocked ^ 1) & 1`,
/// returning 1; other `peak` values return 1 untouched, `player >= 2` returns 0.
pub fn be_set_char_state_flag_cheat(
    c: &mut Cpu,
    player_full: u64,
    character: u32,
    peak_full: u64,
    unlocked_full: u64,
) -> u32 {
    if (player_full as i64) >= 2 {
        return 0;
    }
    let bit = (unlocked_full ^ 1) & 1;
    let (shift, mask): (u32, u64) = if peak_full == 1 {
        (12, !0x1000u64)
    } else if peak_full == 2 {
        (13, !0x2000u64)
    } else {
        return 1;
    };
    let at = econ_address(player_full as u32, character);
    let old = c.ld(at.wrapping_add(ECON_PEAK_BITS));
    c.sd(
        at.wrapping_add(ECON_PEAK_BITS),
        (old & mask) | (bit << shift),
    );
    1
}

// --- BEEconInt_GetAttributeCost (0x00150e50). -------------------------------------------------

/// `int BEEconInt_GetAttributeCost(BEEconInt* self, int attribute)` (0x150e50): the cost at
/// `0x440554 + attribute * 8`.
pub fn be_econ_int_get_attribute_cost(c: &mut Cpu, attribute: u32) -> u32 {
    let at = ECON_ATTRIBUTE_COST.wrapping_add(attribute.wrapping_shl(3));
    c.lw(at) as u32
}

// --- BERewardInt_GetCollectItemPoints (0x00151178). ------------------------------------------

/// `int BERewardInt_GetCollectItemPoints(BERewardInt* self, int level)` (0x151178): 1000 points
/// for whole 64-bit level 1, 2000 for level 2, else 500.
pub fn reward_get_collect_item_points(level_full: u64) -> u32 {
    if level_full == 1 {
        return 1000;
    }
    if (level_full as i64) >= 2 && level_full == 2 {
        return 2000;
    }
    500
}

// --- BERewardInt_GetMissionPoints (0x001511b0). ----------------------------------------------

/// `int BERewardInt_GetMissionPoints(BERewardInt* self, int level)` (0x1511b0): 4000 points for
/// whole 64-bit level 2, 6000 for level 3, else 2000.
pub fn reward_get_mission_points(level_full: u64) -> u32 {
    if level_full == 2 {
        return 4000;
    }
    if (level_full as i64) >= 3 && level_full == 3 {
        return 6000;
    }
    2000
}

// --- BE_CharProfile_dtor (0x00151368). --------------------------------------------------------

/// `void BE_CharProfile_dtor(BE_CharProfile* self, int flags)` (0x151368): free the owned block
/// at `self + 0x288` when nonzero, clear the field, and when bit 0 of whole `flags` is set
/// delete the object. Leaves the delete answer in `v0` when delete ran, else `flags & 1`.
pub fn be_char_profile_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let self_low = self_full as u32;
    let owned = c.lw(self_low.wrapping_add(PROFILE_LOOKUP));
    if owned != 0 {
        call_full(c, EA_MEM_FREE, [owned, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(self_low.wrapping_add(PROFILE_LOOKUP), 0);
    if flags_full & 1 != 0 {
        call_full(c, OPERATOR_DELETE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- BE_RestoreCharProfileEquipFlags (0x001515b8). ------------------------------------------

/// `void BE_RestoreCharProfileEquipFlags(Profile* self)` (0x1515b8): for `count` at `+0x28c`
/// items (stride 4, flags halfword at `+0x292`), set bit 4 when bit 2 is set, clear it
/// otherwise.
pub fn be_restore_char_profile_equip_flags(c: &mut Cpu, profile: u32) {
    let count = c.lw(profile.wrapping_add(PROFILE_COUNT)) as i64;
    if count <= 0 {
        return;
    }
    let mut remaining = count as u64;
    let mut at = profile.wrapping_add(PROFILE_ITEMS);
    loop {
        let flags = c.lhu(at.wrapping_add(ITEM_FLAGS)) as u32;
        let next = if flags & (ITEM_RELATED as u32) != 0 {
            flags | (ITEM_EQUIPPED as u32)
        } else {
            flags & !(ITEM_EQUIPPED as u32)
        };
        c.sh(at.wrapping_add(ITEM_FLAGS), next as u64);
        remaining = sx((remaining as u32).wrapping_sub(1));
        let more = remaining != 0;
        at = at.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, RESTORE_FLAGS_LOOP_HEAD);
        }
    }
}

// --- BE_ResetCharRivalries (0x001519e0). ------------------------------------------------------

/// `void BE_ResetCharRivalries(void* self, int index)` (0x1519e0): fill ten 3-byte colour
/// records from `PROFILE_BASE + 0xbc1` with the three source bytes at `0x4a1218`, zeroing fields
/// 0/1 for the record index matching table 1 (`0x4406fc + index*0xc`) and writing 3/2 when it
/// matches table 2 (`0x440700 + index*0xc`).
pub fn be_reset_char_rivalries(c: &mut Cpu, self_low: u32, index: u32) {
    let source = RIVALRY_COLOUR_SOURCE;
    let colour0 = c.bus.read8(source) as u64;
    let colour1 = c.bus.read8(source + 1) as u64;
    let colour2 = c.bus.read8(source + 2) as u64;
    let colours = [colour0, colour1, colour2];
    let scaled = index.wrapping_mul(RIVALRY_TABLE_STRIDE);
    let table1 = RIVALRY_TABLE1.wrapping_add(scaled);
    let table2 = RIVALRY_TABLE2.wrapping_add(scaled);
    let mut dest = self_low.wrapping_add(RIVALRY_COLOUR_BASE);
    let mut i: u64 = 0;
    loop {
        c.sb(dest, colours[0]);
        c.sb(dest.wrapping_add(1), colours[1]);
        c.sb(dest.wrapping_add(2), colours[2]);
        if i != c.lw(table1) {
            if i != c.lw(table2) {
                // Keep the source colour.
            } else {
                c.sb(dest, 3);
                c.sb(dest.wrapping_add(1), 2);
            }
        } else {
            c.sb(dest, 0);
            c.sb(dest.wrapping_add(1), 0);
        }
        i = sx((i as u32).wrapping_add(1));
        dest = dest.wrapping_add(RIVALRY_RECORD_BYTES);
        if !((i as i64) < RIVALRY_COLOURS as i64) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, RIVALRIES_LOOP_HEAD);
        }
    }
}

// --- BE_SetCharProfileBoltOwned (0x00151c48). -------------------------------------------------

/// `void BE_SetCharProfileBoltOwned(Profile* p, int id, bool on)` (0x151c48): look `id` up in
/// the u16 table at `+0x288`, set/clear bit 1 of the item's flags at `+0x290 + idx*4 + 2`
/// (address 2 when the table entry is negative), and return the zero-extended written word.
pub fn be_set_char_profile_bolt_owned(c: &mut Cpu, profile: u32, id: u32, on_full: u64) -> u32 {
    let item = profile_item(c, profile, id);
    let flags = c.lhu(item.wrapping_add(ITEM_FLAGS)) as u32;
    let next = if on_full == 0 {
        flags & ITEM_VISIBLE_MASK as u32
    } else {
        flags | ITEM_BOUGHT as u32
    };
    c.sh(item.wrapping_add(ITEM_FLAGS), next as u64);
    next
}

// --- BE_SetCharProfileBoltEquipped (0x00151c90). ---------------------------------------------

/// Apply the bolt's dependency links and normalise the result to 0/1.
fn bolt_equip_apply_deps(c: &mut Cpu, prof_full: u64, id_full: u64, on_full: u64) -> R<u32> {
    let answer = call_full(
        c,
        BEE_CON_INT_APPLY_BOLT_DEPS,
        [prof_full, id_full, on_full, 0, 0, 0, 0, 0],
    )?;
    Ok(if answer != 0 { 1 } else { 0 })
}

/// `int BE_SetCharProfileBoltEquipped(CharProfile* prof, int id, int on)` (0x151c90): set or
/// clear bolt `id`'s owned flag (`0x10`), unequip the other owned/forced members of an exclusive
/// bolt's group, unequip children when clearing an owned/forced bolt, and apply dependency links
/// when the owned state really changed. Returns 0 when a nested call or dependency call failed,
/// else 1.
pub fn be_set_char_profile_bolt_equipped(
    c: &mut Cpu,
    prof_full: u64,
    id_full: u64,
    on_full: u64,
) -> R<u32> {
    let prof = prof_full as u32;
    let id = id_full as u32;
    let db = call_full(c, BOLTS_GET_DB, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let db_low = db as u32;
    let kind = c.lb(prof.wrapping_add(BOLT_KIND));
    let index = call_full(c, BOLTS_FIND_BOLT_INDEX, [db, kind, id_full, 0, 0, 0, 0, 0])?;
    let def = if (index as i64) >= 0 {
        let defs = c.lw(db_low.wrapping_add(BOLT_DB_DEFS)) as u32;
        defs.wrapping_add((index as u32).wrapping_mul(BOLT_DEFS_STRIDE))
    } else {
        0
    };

    let item = profile_item(c, prof, id);
    let def_flags = c.lw(def.wrapping_add(BOLT_DEF_FLAGS)) as u32;
    let item_flags = c.lhu(item.wrapping_add(ITEM_FLAGS)) as u32;
    let exclusive = def_flags & BOLT_DEF_EXCLUSIVE;
    let forced = def_flags & BOLT_DEF_FORCED != 0;
    let was_on = item_flags & ITEM_OWNED as u32 != 0;
    let next_flags = if on_full != 0 {
        item_flags | ITEM_OWNED as u32
    } else {
        item_flags & !(ITEM_OWNED as u32)
    };
    c.sh(item.wrapping_add(ITEM_FLAGS), next_flags as u64);

    if on_full != 0 {
        if was_on {
            return Ok(1);
        }
        if exclusive == 0 {
            return bolt_equip_apply_deps(c, prof_full, id_full, on_full);
        }
        let rel_id = c.lh(def.wrapping_add(BOLT_DEF_REL)) as u64;
        let kind = c.lb(prof.wrapping_add(BOLT_KIND));
        let mut rel = call_full(c, BOLTS_FIND_FIRST_CHILD, [db, kind, rel_id, 0, 0, 0, 0, 0])?;
        let kind = c.lb(prof.wrapping_add(BOLT_KIND));
        let count = call_full(c, BOLTS_COUNT_CHILDREN, [db, kind, rel_id, 0, 0, 0, 0, 0])?;
        let mut i: u64 = 0;
        if (0i64) < (count as i64) {
            loop {
                let child_id = c.lh((rel as u32).wrapping_add(BOLT_REL_OTHER)) as u64;
                let mut recurse = false;
                if child_id != id_full {
                    let lookup = c.lw(prof.wrapping_add(PROFILE_LOOKUP)) as u32;
                    let child_index = bolt_slot(c, lookup, child_id as u32);
                    if child_index >= 0 {
                        let item_at = prof
                            .wrapping_add((child_index as u32).wrapping_shl(2))
                            .wrapping_add(PROFILE_ITEMS + ITEM_FLAGS);
                        let equipped = c.lhu(item_at) as u32 & ITEM_OWNED as u32 != 0;
                        if equipped {
                            recurse = true;
                        } else {
                            let rel_flags = c.lw((rel as u32).wrapping_add(BOLT_REL_FLAGS)) as u32;
                            if rel_flags & BOLT_REL_FORCED != 0 {
                                recurse = true;
                            }
                        }
                    }
                }
                if recurse {
                    let answer = call_full(
                        c,
                        BEE_CON_INT_SET_BOLT_EQUIPPED,
                        [prof_full, child_id, 0, 0, 0, 0, 0, 0],
                    )?;
                    if answer == 0 {
                        return Ok(0);
                    }
                }
                i = sx((i as u32).wrapping_add(1));
                let more = (i as i64) < (count as i64);
                if !more {
                    break;
                }
                rel = sx((rel as u32).wrapping_add(BOLT_CHILD_STRIDE));
            }
        }
        return bolt_equip_apply_deps(c, prof_full, id_full, on_full);
    }

    if !was_on && !forced {
        return Ok(1);
    }
    let kind = c.lb(prof.wrapping_add(BOLT_KIND));
    let mut rel = call_full(
        c,
        BOLTS_FIND_FIRST_CHILD,
        [db, kind, id_full, 0, 0, 0, 0, 0],
    )?;
    let kind = c.lb(prof.wrapping_add(BOLT_KIND));
    let count = call_full(c, BOLTS_COUNT_CHILDREN, [db, kind, id_full, 0, 0, 0, 0, 0])?;
    let mut i: u64 = 0;
    if (0i64) < (count as i64) {
        loop {
            let child_id = c.lh((rel as u32).wrapping_add(BOLT_REL_OTHER)) as u64;
            let answer = call_full(
                c,
                BEE_CON_INT_SET_BOLT_EQUIPPED,
                [prof_full, child_id, 0, 0, 0, 0, 0, 0],
            )?;
            i = sx((i as u32).wrapping_add(1));
            if answer == 0 {
                return Ok(0);
            }
            let more = (i as i64) < (count as i64);
            if !more {
                break;
            }
            rel = sx((rel as u32).wrapping_add(BOLT_CHILD_STRIDE));
        }
    }
    if !was_on {
        return Ok(1);
    }
    bolt_equip_apply_deps(c, prof_full, id_full, on_full)
}

// --- BE_ApplyDefaultCharProfileBolts (0x001513b8). -------------------------------------------

/// `void BE_ApplyDefaultCharProfileBolts(self)` (0x1513b8): equip the kind's group prizes, mark
/// owned items with `0x26`, apply the kind's priced bolt definitions (owned flag on price 0/-1,
/// equipping price -1 bolts and setting `changed`), and when changed normalise all item flags
/// (owned: `|6`, else clear bit 2).
pub fn be_apply_default_char_profile_bolts(c: &mut Cpu, self_full: u64) -> R<()> {
    let prof = self_full as u32;
    let db: u64 = BOLT_DB as u64;

    let kind = c.lb(prof.wrapping_add(BOLT_KIND));
    let group_count = call_full(c, BOLTS_GET_CHAR_TABLE4_COUNT, [db, kind, 0, 0, 0, 0, 0, 0])?;
    let kind = c.lb(prof.wrapping_add(BOLT_KIND));
    let mut group = call_full(c, BOLTS_GET_CHAR_TABLE4, [db, kind, 0, 0, 0, 0, 0, 0])?;
    if (group_count as i64) > 0 {
        let mut remaining = group_count;
        loop {
            let prize = c.lh((group as u32).wrapping_add(6)) as u64;
            call_full(
                c,
                BEE_CON_INT_SET_BOLT_EQUIPPED,
                [self_full, prize, 1, 0, 0, 0, 0, 0],
            )?;
            remaining = sx((remaining as u32).wrapping_sub(1));
            let more = remaining != 0;
            group = sx((group as u32).wrapping_add(8));
            if !more {
                break;
            }
        }
    }

    let count = c.lw(prof.wrapping_add(PROFILE_COUNT));
    if (count as i64) > 0 {
        let mut index: u64 = 0;
        let mut at = prof.wrapping_add(PROFILE_ITEMS);
        loop {
            let flags = c.lhu(at.wrapping_add(ITEM_FLAGS)) as u32;
            if flags & ITEM_OWNED as u32 != 0 {
                c.sh(at.wrapping_add(ITEM_FLAGS), (flags | 0x26) as u64);
            }
            let count = c.lw(prof.wrapping_add(PROFILE_COUNT));
            index = sx((index as u32).wrapping_add(1));
            let more = (index as i64) < (count as i64);
            at = at.wrapping_add(4);
            if !more {
                break;
            }
        }
    }

    let kind = c.lb(prof.wrapping_add(BOLT_KIND));
    let mut remaining = call_full(c, BOLTS_GET_CHAR_BOLT_COUNT, [db, kind, 0, 0, 0, 0, 0, 0])?;
    let kind = c.lb(prof.wrapping_add(BOLT_KIND));
    let mut def = call_full(c, BOLTS_GET_CHAR_BOLTS, [db, kind, 0, 0, 0, 0, 0, 0])?;
    let mut changed = false;
    if (remaining as i64) > 0 {
        loop {
            let raw = c.lh((def as u32).wrapping_add(BOLT_DEF_PRICE)) as i64;
            let price_v1: u64 = if raw > 0 {
                sx((raw as u32).wrapping_mul(10))
            } else {
                raw as u64
            };
            if price_v1 == 0 {
                let id = c.lh((def as u32).wrapping_add(BOLT_DEF_ID)) as u64;
                let item = profile_item(c, prof, id as u32);
                let flags = c.lhu(item.wrapping_add(ITEM_FLAGS)) as u32;
                c.sh(
                    item.wrapping_add(ITEM_FLAGS),
                    (flags | ITEM_BOUGHT as u32) as u64,
                );
            } else {
                let mut price_v0 = raw as u64;
                if (price_v0 as i64) > 0 {
                    price_v0 = sx((price_v0 as u32).wrapping_mul(10));
                }
                if price_v0 == u64::MAX {
                    let id = c.lh((def as u32).wrapping_add(BOLT_DEF_ID)) as u64;
                    let item = profile_item(c, prof, id as u32);
                    let flags = c.lhu(item.wrapping_add(ITEM_FLAGS)) as u32;
                    c.sh(
                        item.wrapping_add(ITEM_FLAGS),
                        (flags | ITEM_BOUGHT as u32) as u64,
                    );
                    call_full(
                        c,
                        BEE_CON_INT_SET_BOLT_EQUIPPED,
                        [self_full, id, 1, 0, 0, 0, 0, 0],
                    )?;
                    changed = true;
                }
            }
            remaining = sx((remaining as u32).wrapping_sub(1));
            let more = remaining != 0;
            def = sx((def as u32).wrapping_add(BOLT_DEFS_STRIDE));
            if !more {
                break;
            }
        }
    }

    if changed {
        let count = c.lw(prof.wrapping_add(PROFILE_COUNT));
        if (count as i64) > 0 {
            let mut index: u64 = 0;
            let mut at = prof.wrapping_add(PROFILE_ITEMS);
            loop {
                let flags = c.lhu(at.wrapping_add(ITEM_FLAGS)) as u32;
                let next = if flags & ITEM_OWNED as u32 != 0 {
                    flags | 0x06
                } else {
                    flags & !(ITEM_RELATED as u32)
                };
                c.sh(at.wrapping_add(ITEM_FLAGS), next as u64);
                let count = c.lw(prof.wrapping_add(PROFILE_COUNT));
                index = sx((index as u32).wrapping_add(1));
                let more = (index as i64) < (count as i64);
                at = at.wrapping_add(4);
                if !more {
                    break;
                }
            }
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_value(c: &mut Cpu, ra: u64, value: u32) {
    set_ret(c, value);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        done_value(c, ra, v);
    }
}

fn a_be_econ_int_get_instance(c: &mut Cpu) {
    adapt(c, e_be_econ_int_get_instance)
}

fn e_be_econ_int_get_instance(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(be_econ_int_get_instance(c)?))
}

fn a_be_econ_int_get_money(c: &mut Cpu) {
    adapt(c, e_be_econ_int_get_money)
}

fn e_be_econ_int_get_money(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_econ_int_get_money(c, a.d(1), a.w(2))))
}

fn a_be_econ_int_get_rider_money(c: &mut Cpu) {
    adapt(c, e_be_econ_int_get_rider_money)
}

fn e_be_econ_int_get_rider_money(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_econ_int_get_rider_money(c, a.d(1))?))
}

fn a_be_econ_int_get_total_earned(c: &mut Cpu) {
    adapt(c, e_be_econ_int_get_total_earned)
}

fn e_be_econ_int_get_total_earned(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_econ_int_get_total_earned(c, a.d(1), a.w(2))))
}

fn a_be_econ_int_get_rider_total_earned(c: &mut Cpu) {
    adapt(c, e_be_econ_int_get_rider_total_earned)
}

fn e_be_econ_int_get_rider_total_earned(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_econ_int_get_rider_total_earned(c, a.d(1))?))
}

fn a_be_econ_int_add_money(c: &mut Cpu) {
    adapt(c, e_be_econ_int_add_money)
}

fn e_be_econ_int_add_money(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_econ_int_add_money(c, a.d(1), a.w(2), a.w(3))))
}

fn a_be_econ_int_add_rider_money(c: &mut Cpu) {
    adapt(c, e_be_econ_int_add_rider_money)
}

fn e_be_econ_int_add_rider_money(c: &mut Cpu, a: &Args) -> Done {
    be_econ_int_add_rider_money(c, a.d(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_be_econ_int_spend_money(c: &mut Cpu) {
    adapt(c, e_be_econ_int_spend_money)
}

fn e_be_econ_int_spend_money(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_econ_int_spend_money(
        c,
        a.d(1),
        a.w(2),
        a.w(3),
    )))
}

fn a_be_set_char_state_flag_cheat(c: &mut Cpu) {
    adapt(c, e_be_set_char_state_flag_cheat)
}

fn e_be_set_char_state_flag_cheat(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_set_char_state_flag_cheat(
        c,
        a.d(1),
        a.w(2),
        a.d(3),
        a.d(4),
    )))
}

fn a_be_econ_int_get_attribute_cost(c: &mut Cpu) {
    adapt(c, e_be_econ_int_get_attribute_cost)
}

fn e_be_econ_int_get_attribute_cost(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_econ_int_get_attribute_cost(c, a.w(1))))
}

fn a_be_reward_get_collect_item_points(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = reward_get_collect_item_points(arg64(c, 1));
    done_value(c, ra, v);
}

fn a_be_reward_get_mission_points(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = reward_get_mission_points(arg64(c, 1));
    done_value(c, ra, v);
}

fn a_be_char_profile_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let self_full = arg64(c, 0);
    let flags_full = arg64(c, 1);
    let r = be_char_profile_dtor(c, self_full, flags_full);
    if r.is_ok() {
        if flags_full & 1 == 0 {
            c.g[V0][0] = 0;
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_restore_char_profile_equip_flags(c: &mut Cpu) {
    adapt(c, e_be_restore_char_profile_equip_flags)
}

fn e_be_restore_char_profile_equip_flags(c: &mut Cpu, a: &Args) -> Done {
    be_restore_char_profile_equip_flags(c, a.w(0));
    Ok(Out::VOID)
}

fn a_be_reset_char_rivalries(c: &mut Cpu) {
    let ra = c.g[RA][0];
    be_reset_char_rivalries(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = 0;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_be_set_char_profile_bolt_owned(c: &mut Cpu) {
    adapt(c, e_be_set_char_profile_bolt_owned)
}

fn e_be_set_char_profile_bolt_owned(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(
        be_set_char_profile_bolt_owned(c, a.w(0), a.w(1), a.d(2)) as u64,
    ))
}

fn a_be_set_char_profile_bolt_equipped(c: &mut Cpu) {
    adapt(c, e_be_set_char_profile_bolt_equipped)
}

fn e_be_set_char_profile_bolt_equipped(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_set_char_profile_bolt_equipped(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_be_apply_default_char_profile_bolts(c: &mut Cpu) {
    adapt(c, e_be_apply_default_char_profile_bolts)
}

fn e_be_apply_default_char_profile_bolts(c: &mut Cpu, a: &Args) -> Done {
    be_apply_default_char_profile_bolts(c, a.d(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// BE_CharProfile_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_char_profile_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00151368;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_char_profile_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let self_full = ssx3_ee_rt::cpu::sx(x0);
        let flags_full = ssx3_ee_rt::cpu::sx(x1);
        let r = be_char_profile_dtor(c, self_full, flags_full);
        if r.is_ok() {
            if flags_full & 1 == 0 {
                c.g[V0][0] = 0;
            }
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEEconInt_GetMoney called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_econ_int_get_money(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00150928;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_econ_int_get_money)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [0, ssx3_ee_rt::cpu::sx(x1), x2 as u64, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = be_econ_int_get_money(c, ssx3_ee_rt::cpu::sx(x1), x2);
        done_value(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEEconInt_GetRiderMoney called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_econ_int_get_rider_money(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00150960;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_econ_int_get_rider_money)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_econ_int_get_rider_money(c, ssx3_ee_rt::cpu::sx(x1));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BERewardInt_GetCollectItemPoints called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_reward_get_collect_item_points(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00151178;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_reward_get_collect_item_points)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = reward_get_collect_item_points(ssx3_ee_rt::cpu::sx(x1));
        done_value(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BERewardInt_GetMissionPoints called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_reward_get_mission_points(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001511b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_reward_get_mission_points)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = reward_get_mission_points(ssx3_ee_rt::cpu::sx(x1));
        done_value(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_08d8,
        a_be_econ_int_get_instance,
        "BEEconInt_GetInstance",
    ),
    (0x0015_0928, a_be_econ_int_get_money, "BEEconInt_GetMoney"),
    (
        0x0015_0960,
        a_be_econ_int_get_rider_money,
        "BEEconInt_GetRiderMoney",
    ),
    (
        0x0015_09c0,
        a_be_econ_int_get_total_earned,
        "BEEconInt_GetTotalEarned",
    ),
    (
        0x0015_09f8,
        a_be_econ_int_get_rider_total_earned,
        "BEEconInt_GetRiderTotalEarned",
    ),
    (0x0015_0a90, a_be_econ_int_add_money, "BEEconInt_AddMoney"),
    (
        0x0015_0ae0,
        a_be_econ_int_add_rider_money,
        "BEEconInt_AddRiderMoney",
    ),
    (
        0x0015_0b48,
        a_be_econ_int_spend_money,
        "BEEconInt_SpendMoney",
    ),
    (
        0x0015_0b88,
        a_be_set_char_state_flag_cheat,
        "BE_SetCharStateFlagCheat",
    ),
    (
        0x0015_0e50,
        a_be_econ_int_get_attribute_cost,
        "BEEconInt_GetAttributeCost",
    ),
    (
        0x0015_1178,
        a_be_reward_get_collect_item_points,
        "BERewardInt_GetCollectItemPoints",
    ),
    (
        0x0015_11b0,
        a_be_reward_get_mission_points,
        "BERewardInt_GetMissionPoints",
    ),
    (0x0015_1368, a_be_char_profile_dtor, "BE_CharProfile_dtor"),
    (
        0x0015_15b8,
        a_be_restore_char_profile_equip_flags,
        "BE_RestoreCharProfileEquipFlags",
    ),
    (
        0x0015_19e0,
        a_be_reset_char_rivalries,
        "BE_ResetCharRivalries",
    ),
    (
        0x0015_1c48,
        a_be_set_char_profile_bolt_owned,
        "BE_SetCharProfileBoltOwned",
    ),
    (
        0x0015_1c90,
        a_be_set_char_profile_bolt_equipped,
        "BE_SetCharProfileBoltEquipped",
    ),
    (
        0x0015_13b8,
        a_be_apply_default_char_profile_bolts,
        "BE_ApplyDefaultCharProfileBolts",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::profile_bolts::adopt_profile_bolts_map;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `beintecon`).
    const GATE: u32 = DATA + 0x3090;
    const MAGIC: u32 = 0x5e23_000a;

    /// Private fixture range: DATA + 0x94_0000 .. DATA + 0x98_0000.
    const F: u32 = DATA + 0x94_0000;
    const RESULT: u32 = F;
    const CFG_BOLT_ANS: u32 = F + 0x100;
    const CFG_DEP_ANS: u32 = F + 0x200;
    const CFG_FIRST_PTR: u32 = F + 0x300;
    const CFG_COUNT: u32 = F + 0x400;

    const DB: u32 = BOLT_DB;
    const BOLT_DEFS: u32 = F + 0x1_0000;
    const BOLT_IDX: u32 = F + 0x1_0200;
    const BOLT_PROF: u32 = F + 0x1_1000;
    const BOLT_LOOKUP: u32 = F + 0x1_3000;
    const BOLT_CHILD: u32 = F + 0x1_4000;
    const APPLY_TABLE4: u32 = F + 0x1_5000;

    const BOLT_DB_INDEX_TABLE: u32 = 0x4dc;
    const BOLT_DB_TABLE4_COUNT: u32 = 0x3ec;
    const BOLT_DB_TABLE4_INDEX: u32 = 0x464;
    const BOLT_DB_BOLT_COUNT: u32 = 0x2c;
    const BOLT_DB_BOLT_START: u32 = 0xa4;
    const BOLT_DB_TABLE4_BASE: u32 = 0x10;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        r
    }

    // --- Fakes for the calls the boundary fixtures exercise. ----------------------------------

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = (F + 0x3_0000) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        c.g[V0][0] = fakes::mix(a0 ^ MAGIC as u64);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_bolt_equipped(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let id = (c.g[A1][0] as u32) & 7;
        let answer = c.bus.read32(CFG_BOLT_ANS + 4 * id);
        c.g[V0][0] = sx(answer);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_apply_deps(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let id = (c.g[A1][0] as u32) & 7;
        let on = c.g[A2][0] != 0;
        let base = if on { 8u32 } else { 0u32 };
        let answer = c.bus.read32(CFG_DEP_ANS + 4 * (base + id));
        c.g[V0][0] = sx(answer);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_first_child(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let key = (c.g[A2][0] as u32) & 7;
        let answer = c.bus.read32(CFG_FIRST_PTR + 4 * key);
        c.g[V0][0] = sx(answer);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_count_children(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let key = (c.g[A2][0] as u32) & 7;
        let answer = c.bus.read32(CFG_COUNT + 4 * key);
        c.g[V0][0] = sx(answer);
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7d70, fake_alloc);
            hook(0x0031_7e98, fake_free);
            hook(0x0031_7e50, fake_delete);
            hook(0x0015_1c90, fake_bolt_equipped);
            hook(0x0015_1ef0, fake_apply_deps);
            hook(0x0014_d558, fake_first_child);
            hook(0x0014_d4c8, fake_count_children);
        });
    }

    fn arm(c: &mut Cpu) {
        install_fakes();
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    fn seed_rider_lookups(c: &mut Cpu) {
        const PROFILES: [u8; 8] = [0, 1, 2, 0, 1, 2, 0, 1];
        const CHARS: [u8; 8] = [0, 1, 2, 3, 4, 0, 1, 2];
        for i in 0..8u32 {
            put32(c, 0x0053_05b0 + 4 * i, i);
            let rec = 0x0053_5b20 + i * 0x1c;
            let p = PROFILES[i as usize];
            put32(c, rec + 0x0c, if p == 2 { u32::MAX } else { 0 });
            put32(c, rec + 0x10, p as u32);
            put8(c, rec + 0x11, CHARS[i as usize]);
        }
    }

    fn econ_args(seed: u32, r: &mut Rng) -> (u64, u32, u64) {
        let rider_full = match seed % 10 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => u64::MAX,
            5 => u64::MAX - 1,
            6 => 0x8000_0000_0000_0003,
            7 => 0x0000_0001_0000_0000,
            8 => 0x7fff_ffff_ffff_ffff,
            _ => 0x8000_0000_0000_0001,
        };
        let character = ((seed / 10) % 5) as u32;
        let char_full = high_bits(r, seed) | character as u64;
        (rider_full, character, char_full)
    }

    // --- BEEconInt_GetInstance. ---------------------------------------------------------------
    // Branches: singleton word zero (calls EA_MemAllocNamed with 0x10/0x45a718/0/0, writes
    // +8 = 0, +0xc = 0x45ac78 and links the singleton) and nonzero (returns the sign-extended
    // loaded word: positive, negative and u32::MAX).

    pair!(new_get_instance, a_be_econ_int_get_instance);

    #[test]
    fn be_econ_int_get_instance_boundary() {
        fakes::boundary(new_get_instance, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_08d8);
            arm(c);
            let global = GAME_GP.wrapping_sub(GP_ECON_INSTANCE_OFFSET);
            let existing = match seed % 4 {
                0 => 0,
                1 => F + 0x2000,
                2 => 0x8000_0000,
                _ => u32::MAX,
            };
            put32(c, global, existing);
            for i in 0..8u32 {
                put32(c, F + 0x3_0000 + 4 * i, r.next_u32());
            }
        });
    }

    // --- BEEconInt_GetMoney. ------------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: signed 64-bit rider
    // 0/1/2/3/-1/-2/negative-with-low-3/positive-high/low-0/positive-high/low-0xffffffff/
    // negative-with-low-1 against 2; character 0..4 with nonzero high word ignored; money
    // word sign extension.

    pair!(new_get_money, a_be_econ_int_get_money);

    #[test]
    fn be_econ_int_get_money_boundary() {
        fakes::boundary_mapped(
            new_get_money,
            100,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_0928);
                let (rider, character, char_full) = econ_args(seed, &mut r);
                let at = econ_address(rider as u32, character);
                put32(c, at.wrapping_add(ECON_MONEY), r.next_u32());
                put32(c, at.wrapping_add(ECON_TOTAL_EARNED), r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = rider;
                c.g[A2][0] = char_full;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEEconInt_GetRiderMoney. -------------------------------------------------------------
    // Branches: rider lookups 0..7 covering profile 0/1/2 (profile 2 returns early) and
    // characters 0..4; whole 64-bit rider forwarded to BE_GetRiderProfile and
    // BE_GetRiderCharacter with upper garbage; money word at the computed record address.

    pair!(new_get_rider_money, a_be_econ_int_get_rider_money);

    #[test]
    fn be_econ_int_get_rider_money_boundary() {
        fakes::boundary(new_get_rider_money, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_0960);
            seed_rider_lookups(c);
            let rider_low = (seed % 8) as u32;
            let rider = rider_low as u64 | high_bits(&mut r, seed);
            let profile = match rider_low {
                0 | 3 | 6 => 0u32,
                1 | 4 | 7 => 1,
                _ => 2,
            };
            let character = match rider_low {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                5 => 0,
                6 => 1,
                _ => 2,
            };
            let at = econ_address(profile, character);
            put32(c, at.wrapping_add(ECON_MONEY), r.next_u32());
            put32(c, at.wrapping_add(ECON_TOTAL_EARNED), r.next_u32());
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = rider;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BEEconInt_GetTotalEarned. ------------------------------------------------------------
    // Leaf. Branches: same rider/character cases as GetMoney, reading the +0xac8 word.

    pair!(new_get_total_earned, a_be_econ_int_get_total_earned);

    #[test]
    fn be_econ_int_get_total_earned_boundary() {
        fakes::boundary_mapped(
            new_get_total_earned,
            100,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_09c0);
                let (rider, character, char_full) = econ_args(seed, &mut r);
                let at = econ_address(rider as u32, character);
                put32(c, at.wrapping_add(ECON_MONEY), r.next_u32());
                put32(c, at.wrapping_add(ECON_TOTAL_EARNED), r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = rider;
                c.g[A2][0] = char_full;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEEconInt_GetRiderTotalEarned. -------------------------------------------------------
    // Branches: same rider lookup cases as GetRiderMoney, reading +0xac8.

    pair!(new_get_rider_total, a_be_econ_int_get_rider_total_earned);

    #[test]
    fn be_econ_int_get_rider_total_earned_boundary() {
        fakes::boundary(new_get_rider_total, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_09f8);
            seed_rider_lookups(c);
            let rider_low = (seed % 8) as u32;
            let rider = rider_low as u64 | high_bits(&mut r, seed);
            let profile = match rider_low {
                0 | 3 | 6 => 0u32,
                1 | 4 | 7 => 1,
                _ => 2,
            };
            let character = match rider_low {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                5 => 0,
                6 => 1,
                _ => 2,
            };
            let at = econ_address(profile, character);
            put32(c, at.wrapping_add(ECON_MONEY), r.next_u32());
            put32(c, at.wrapping_add(ECON_TOTAL_EARNED), r.next_u32());
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = rider;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BEEconInt_AddMoney. ------------------------------------------------------------------
    // Leaf. Branches: rider signed 64-bit <2 vs >=2; character 0..4 with upper garbage ignored;
    // low 32 bits of amount added to both words with upper amount bits ignored; stored +0xac4
    // and +0xac8; returned sign-extended new money.

    pair!(new_add_money, a_be_econ_int_add_money);

    #[test]
    fn be_econ_int_add_money_boundary() {
        fakes::boundary_mapped(
            new_add_money,
            100,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_0a90);
                let (rider, character, char_full) = econ_args(seed, &mut r);
                let at = econ_address(rider as u32, character);
                put32(c, at.wrapping_add(ECON_MONEY), r.next_u32());
                put32(c, at.wrapping_add(ECON_TOTAL_EARNED), r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = rider;
                c.g[A2][0] = char_full;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEEconInt_AddRiderMoney. -------------------------------------------------------------
    // Branches: rider lookup profile 0/1/2 and character 0..4; whole self/rider/amount lanes;
    // BEEconInt_AddMoney called by address with the whole profile/character answers and amount;
    // v0 left as AddMoney's answer.

    pair!(new_add_rider_money, a_be_econ_int_add_rider_money);

    #[test]
    fn be_econ_int_add_rider_money_boundary() {
        fakes::boundary(new_add_rider_money, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_0ae0);
            seed_rider_lookups(c);
            let rider_low = (seed % 8) as u32;
            let rider = rider_low as u64 | high_bits(&mut r, seed);
            let profile = match rider_low {
                0 | 3 | 6 => 0u32,
                1 | 4 | 7 => 1,
                _ => 2,
            };
            let character = match rider_low {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                5 => 0,
                6 => 1,
                _ => 2,
            };
            let at = econ_address(profile, character);
            put32(c, at.wrapping_add(ECON_MONEY), r.next_u32());
            put32(c, at.wrapping_add(ECON_TOTAL_EARNED), r.next_u32());
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = rider;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BEEconInt_SpendMoney. ----------------------------------------------------------------
    // Leaf. Branches: rider signed 64-bit <2 vs >=2; subtracted low word of amount with upper
    // bits ignored; money store with total-earned word untouched; sign-extended new value.

    pair!(new_spend_money, a_be_econ_int_spend_money);

    #[test]
    fn be_econ_int_spend_money_boundary() {
        fakes::boundary_mapped(
            new_spend_money,
            100,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_0b48);
                let (rider, character, char_full) = econ_args(seed, &mut r);
                let at = econ_address(rider as u32, character);
                put32(c, at.wrapping_add(ECON_MONEY), r.next_u32());
                put32(c, at.wrapping_add(ECON_TOTAL_EARNED), r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = rider;
                c.g[A2][0] = char_full;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BE_SetCharStateFlagCheat. ------------------------------------------------------------
    // Leaf. Branches: whole 64-bit player <2 (0/1/negative) vs >=2 (2/3, positive upper word);
    // peak whole 64-bit 1, 2, other (0, upper-word-1); unlocked low bit 0/1 (including 2 and
    // upper-word-only); bit set/clear in the 64-bit word at +0x278; return 1 (including peak
    // other) vs 0.

    pair!(new_cheat, a_be_set_char_state_flag_cheat);

    #[test]
    fn be_set_char_state_flag_cheat_boundary() {
        fakes::boundary_mapped(
            new_cheat,
            360,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_0b88);
                let players: [u64; 6] = [0, 1, 2, 3, u64::MAX, 0x8000_0000_0000_0001];
                let player_full = players[seed as usize % 6];
                let character = ((seed / 6) % 5) as u32;
                let char_full = high_bits(&mut r, seed) | character as u64;
                let peaks: [u64; 4] = [1, 2, 0, 0x0000_0001_0000_0001];
                let peak_full = peaks[((seed / 30) % 4) as usize];
                let unlocked = [0u64, 1, 2][((seed / 120) % 3) as usize];
                let at = econ_address(player_full as u32, character);
                put64(c, at.wrapping_add(ECON_PEAK_BITS), full64(&mut r));
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = player_full;
                c.g[A2][0] = char_full;
                c.g[A3][0] = peak_full;
                c.g[T0][0] = unlocked;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEEconInt_GetAttributeCost. ----------------------------------------------------------
    // Leaf. Branches: attributes 0..7 (table entries), high bits of a1 ignored by the 32-bit
    // shift, sign-extended loaded cost word.

    pair!(new_attr_cost, a_be_econ_int_get_attribute_cost);

    #[test]
    fn be_econ_int_get_attribute_cost_boundary() {
        fakes::boundary_mapped(
            new_attr_cost,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_0e50);
                let attribute = (seed % 8) as u32;
                let at = ECON_ATTRIBUTE_COST.wrapping_add(attribute.wrapping_shl(3));
                put32(c, at, r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | attribute as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_GetCollectItemPoints. ---------------------------------------------------
    // Leaf. Branches: whole 64-bit level 1, 2, signed <2 other (0, -1, u64::MAX), >=2 other
    // (3, 9, high-word variants of 1 and 2).

    pair!(new_collect_points, a_be_reward_get_collect_item_points);

    #[test]
    fn be_reward_get_collect_item_points_boundary() {
        fakes::boundary_mapped(
            new_collect_points,
            96,
            &|c, seed| {
                let levels: [u64; 12] = [
                    0,
                    1,
                    2,
                    3,
                    9,
                    u64::MAX,
                    0xffff_ffff,
                    0x8000_0000,
                    0x0000_0001_0000_0001,
                    0x0000_0001_0000_0002,
                    0x7fff_ffff_ffff_ffff,
                    0x8000_0000_0000_0002,
                ];
                let _ = prepare(c, seed, 0x0015_1178);
                c.g[A1][0] = levels[seed as usize % levels.len()];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_GetMissionPoints. -------------------------------------------------------
    // Leaf. Branches: whole 64-bit level 2, 3, signed <3 other (0, 1, -1), >=3 other (4, high
    // word variants).

    pair!(new_mission_points, a_be_reward_get_mission_points);

    #[test]
    fn be_reward_get_mission_points_boundary() {
        fakes::boundary_mapped(
            new_mission_points,
            96,
            &|c, seed| {
                let levels: [u64; 12] = [
                    0,
                    1,
                    2,
                    3,
                    4,
                    u64::MAX,
                    0xffff_ffff,
                    0x8000_0000,
                    0x0000_0001_0000_0002,
                    0x0000_0001_0000_0003,
                    0x7fff_ffff_ffff_ffff,
                    0x8000_0000_0000_0003,
                ];
                let _ = prepare(c, seed, 0x0015_11b0);
                c.g[A1][0] = levels[seed as usize % levels.len()];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BE_CharProfile_dtor. ----------------------------------------------------------------
    // Branches: owned block 0 vs nonzero (positive pointer, sign-extended negative word,
    // u32::MAX); whole 64-bit self with upper garbage forwarded to operator delete; flags bit 0
    // clear (no delete, v0 = 0) vs set (delete answer in v0) with upper flags bits ignored.

    pair!(new_dtor, a_be_char_profile_dtor);

    #[test]
    fn be_char_profile_dtor_boundary() {
        fakes::boundary(new_dtor, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_1368);
            arm(c);
            let self_low = F + 0x1000 + 4 * (seed % 8);
            let self_full = self_low as u64 | high_bits(&mut r, seed);
            let owned = match (seed / 8) % 4 {
                0 => 0,
                1 => F + 0x2_0000,
                2 => 0x8000_1234,
                _ => u32::MAX,
            };
            put32(c, self_low + PROFILE_LOOKUP, owned);
            let flags: [u64; 8] = [
                0,
                1,
                2,
                3,
                0x0000_0001_0000_0000,
                0xffff_ffff_ffff_fffe,
                0x8000_0000_0000_0001,
                u64::MAX,
            ];
            c.g[A0][0] = self_full;
            c.g[A1][0] = flags[seed as usize % 8];
        });
    }

    // --- BE_RestoreCharProfileEquipFlags. ----------------------------------------------------
    // Leaf. Branches: count <= 0 (-2, -1, 0) skips; counts 1, 2, 3, 5 run the loop setting bit 4
    // when bit 2 is set and clearing it otherwise; upper bits of self ignored; surrounding item
    // words and extra items past count untouched.

    pair_void!(new_restore_flags, a_be_restore_char_profile_equip_flags);

    #[test]
    fn be_restore_char_profile_equip_flags_boundary() {
        fakes::boundary_mapped(
            new_restore_flags,
            140,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_15b8);
                let profile = F + 0x2000;
                let count = [-2, -1, 0, 1, 2, 3, 5][seed as usize % 7];
                put32(c, profile + PROFILE_COUNT, count as u32);
                for i in 0..10u32 {
                    let flags = match (seed + i as u32) % 4 {
                        0 => 0x0004u16,
                        1 => 0x0010,
                        2 => 0x0014,
                        _ => r.next_u32() as u16,
                    };
                    put16(c, profile + PROFILE_ITEMS + 4 * i + 2, flags);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | profile as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BE_ResetCharRivalries. --------------------------------------------------------------
    // Leaf. Branches: index 0..9 scaling table offsets; table1 match at i=0/last/middle (zero
    // bytes), table2 match distinct/same (3,2 bytes), no match values -1/out of range; all ten
    // 3-byte records written; high bits of self/index ignored.

    pair_void!(new_rivalries, a_be_reset_char_rivalries);

    #[test]
    fn be_reset_char_rivalries_boundary() {
        fakes::boundary_mapped(
            new_rivalries,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_19e0);
                let obj = F + 0x8000;
                let index = ((seed / 8) % 10) as u32;
                let (t1, t2): (i32, i32) = match seed % 8 {
                    0 => (-1, -1),
                    1 => (0, -1),
                    2 => (9, -1),
                    3 => (-1, 0),
                    4 => (0, 9),
                    5 => (5, 5),
                    6 => (9, 0),
                    _ => (4, 6),
                };
                let rec = RIVALRY_TABLE1.wrapping_add(index * RIVALRY_TABLE_STRIDE);
                put32(c, rec, t1 as i32 as u32);
                put32(
                    c,
                    RIVALRY_TABLE2.wrapping_add(index * RIVALRY_TABLE_STRIDE),
                    t2 as i32 as u32,
                );
                put8(c, RIVALRY_COLOUR_SOURCE, 0x12);
                put8(c, RIVALRY_COLOUR_SOURCE + 1, 0x80);
                put8(c, RIVALRY_COLOUR_SOURCE + 2, 0xfe);
                for i in 0..32u32 {
                    put8(c, obj + RIVALRY_COLOUR_BASE + i, r.next_u32() as u8);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | index as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BE_SetCharProfileBoltOwned. ---------------------------------------------------------
    // Leaf. Branches: lookup indices negative (-1 -> address 2 fallback), 0..7 (items at
    // +0x290+4*idx), 0x7fff (far item); on whole 64-bit zero vs nonzero (including upper-word-
    // only); flags bit 1 set/clear with bit 15 set to check zero-extended return; high bits of
    // profile/id ignored; the lookup typed (seeds 80..159) or guest halfwords.

    pair!(new_bolt_owned, a_be_set_char_profile_bolt_owned);

    #[test]
    fn be_set_char_profile_bolt_owned_boundary() {
        fakes::boundary_mapped(
            new_bolt_owned,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_1c48);
                let prof = F + 0x9000;
                let lookup = F + 0x9200;
                put32(c, prof + PROFILE_LOOKUP, lookup);
                for j in 0..16u32 {
                    let idx: u16 = match (seed as usize + j as usize) % 8 {
                        0 => 0xffff,
                        1 => 0,
                        2 => (j % 8) as u16,
                        3 => 7,
                        4 => 1,
                        5 => 3,
                        6 => 0x7fff,
                        _ => (seed % 8) as u16,
                    };
                    put16(c, lookup + 2 * j, idx);
                }
                for j in 0..8u32 {
                    let flags = r.next_u32() as u16;
                    put16(c, prof + PROFILE_ITEMS + 4 * j + 2, flags);
                }
                let id = (seed % 16) as u32;
                let on: [u64; 5] = [0, 0x0000_0001_0000_0000, 1, 2, u64::MAX];
                c.g[A0][0] = high_bits(&mut r, seed) | prof as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | id as u64;
                c.g[A2][0] = on[((seed / 16) % 5) as usize];
                c.g[A3][0] = full64(&mut r);
                // Half of the seeds read the lookup from a live typed map (16 slots).
                if (seed / 80) % 2 == 1 {
                    c.note_block(lookup, 0x20);
                    adopt_profile_bolts_map(c, lookup);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BE_SetCharProfileBoltEquipped. ------------------------------------------------------
    // Branches: on whole 64-bit nonzero (1, upper-word-only, u64::MAX) vs zero; was-on true/false;
    // exclusive (def flag 1) false/true; forced (def flag 8) false/true; missing definition or
    // item (null fallbacks); exclusive loop skipping self, missing item, unequipped and not
    // forced, unequipping owned or forced children (call self with on=0), nested failure return
    // 0, loop counts 0/1/2/3 (including -1), apply-deps success/failure for both on states; whole
    // prof/id/on lanes forwarded; nested call returns to the caller; the lookup typed (half of
    // the seeds) or guest halfwords.

    pair!(new_bolt_equipped, a_be_set_char_profile_bolt_equipped);

    #[test]
    fn be_set_char_profile_bolt_equipped_boundary() {
        fakes::boundary(new_bolt_equipped, 300, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_1c90);
            arm(c);
            let prof = BOLT_PROF;
            let kind = (seed % 2) as u32;
            let id_low = ((seed / 2) % 8) as u32;
            let id_high = if (seed / 16) % 5 == 0 {
                0xdead_beef_0000_0000u64
            } else if (seed / 16) % 5 == 1 {
                0x0000_0001_0000_0000u64
            } else {
                0
            };
            let id_full = id_high | id_low as u64;
            let on_full = match (seed / 5) % 4 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => u64::MAX,
            };
            let prof_full = if (seed / 6) % 4 == 0 {
                high_bits(&mut r, seed) | prof as u64
            } else {
                prof as u64
            };

            put32(c, DB + BOLT_DB_DEFS, BOLT_DEFS);
            put32(c, DB + BOLT_DB_INDEX_TABLE + 4 * kind, BOLT_IDX);
            for j in 0..16u32 {
                let idx = if j == id_low && seed % 11 == 0 {
                    0xffffu16
                } else {
                    (j % 8) as u16
                };
                put16(c, BOLT_IDX + 2 * j, idx);
            }
            for j in 0..8u32 {
                let d = BOLT_DEFS + BOLT_DEFS_STRIDE * j;
                put16(c, d + BOLT_DEF_REL, j as u16);
                let exclusive = ((seed / 3 + j) % 2) == 0;
                let forced = ((seed / 5 + j) % 2) == 0;
                put32(
                    c,
                    d + BOLT_DEF_FLAGS,
                    (exclusive as u32) | ((forced as u32) << 3),
                );
            }

            put8(c, prof + BOLT_KIND, kind as u8);
            put32(c, prof + PROFILE_LOOKUP, BOLT_LOOKUP);
            for j in 0..16u32 {
                let idx = if (seed / 7 + j) % 5 == 0 {
                    0xffffu16
                } else {
                    (j % 8) as u16
                };
                put16(c, BOLT_LOOKUP + 2 * j, idx);
            }
            for j in 0..8u32 {
                let equipped = ((seed / 6 + j) % 2) == 0;
                let flags =
                    (if equipped { ITEM_OWNED } else { 0 }) | ((seed as u16 + j as u16) & 0x0004);
                put16(c, prof + PROFILE_ITEMS + 4 * j + 2, flags);
            }

            for k in 0..8u32 {
                let child_base = BOLT_CHILD + 0x100 * k;
                let count = [0u32, 1, 2, 3, 0xffff_ffff][((seed / 8 + k) % 5) as usize];
                put32(c, CFG_COUNT + 4 * k, count);
                put32(c, CFG_FIRST_PTR + 4 * k, child_base);
                for e in 0..3u32 {
                    let entry = child_base + BOLT_CHILD_STRIDE * e;
                    let other = match e {
                        0 => id_low,
                        1 => (id_low + 1 + k) % 8,
                        _ => (id_low + 3 + k) % 8,
                    };
                    put16(c, entry + BOLT_REL_OTHER, other as u16);
                    let rel_flags = if (seed + k as u32 + e) % 2 == 0 {
                        8u32
                    } else {
                        0
                    };
                    put32(c, entry + BOLT_REL_FLAGS, rel_flags);
                }
            }
            for j in 0..8u32 {
                let answer = if (seed / 9 + j) % 4 == 0 { 0 } else { 1 };
                put32(c, CFG_BOLT_ANS + 4 * j, answer);
            }
            for on_idx in 0..2u32 {
                for j in 0..8u32 {
                    let answer = if (seed / 11 + on_idx * 3 + j) % 3 == 0 {
                        0
                    } else {
                        1
                    };
                    put32(c, CFG_DEP_ANS + 4 * (on_idx * 8 + j), answer);
                }
            }

            c.g[A0][0] = prof_full;
            c.g[A1][0] = id_full;
            c.g[A2][0] = on_full;
            c.g[A3][0] = full64(&mut r);
            // Half of the seeds read the lookup from a live typed map (16 slots).
            if (seed / 37) % 2 == 1 {
                c.note_block(BOLT_LOOKUP, 0x20);
                adopt_profile_bolts_map(c, BOLT_LOOKUP);
            }
        });
    }

    // --- BE_ApplyDefaultCharProfileBolts. ----------------------------------------------------
    // Branches: kind 0..3; group prize list counts 0/1/2 (skips or calls BoltEquipped with whole
    // prof and sign-extended prize); item counts 0..4 with equipped items getting 0x26 and
    // unequipped untouched; bolt definition counts 0..3 with price 0, -1, positive (skipped), and
    // negative other (skipped); item lookup hit and missing (address 2 fallback); changed false
    // skips the final normalisation, changed true sets `|6` on owned items and clears bit 2 on
    // the rest; whole self forwarded to the bolt calls; the lookup typed (half of the seeds) or
    // guest halfwords.

    pair_void!(new_apply_defaults, a_be_apply_default_char_profile_bolts);

    #[test]
    fn be_apply_default_char_profile_bolts_boundary() {
        fakes::boundary(new_apply_defaults, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_13b8);
            arm(c);
            let prof = BOLT_PROF;
            let prof_full = if seed % 5 == 0 {
                high_bits(&mut r, seed) | prof as u64
            } else {
                prof as u64
            };
            let kind = (seed % 4) as u32;
            put8(c, prof + BOLT_KIND, kind as u8);
            put32(c, DB + BOLT_DB_DEFS, BOLT_DEFS);
            put32(c, DB + BOLT_DB_TABLE4_BASE, APPLY_TABLE4);
            for k in 0..4u32 {
                let groups = ((seed + k) % 3) as u32;
                let bolts = ((seed / 2 + k) % 4) as u32;
                put32(c, DB + BOLT_DB_TABLE4_COUNT + 4 * k, groups);
                put32(c, DB + BOLT_DB_TABLE4_INDEX + 4 * k, 0);
                put32(c, DB + BOLT_DB_BOLT_COUNT + 4 * k, bolts);
                put32(c, DB + BOLT_DB_BOLT_START + 4 * k, 0);
            }
            for i in 0..3u32 {
                let prize: i16 = match (seed + i) % 4 {
                    0 => -1,
                    1 => 2,
                    2 => 0,
                    _ => 5,
                };
                put16(c, APPLY_TABLE4 + 8 * i + 6, prize as u16);
            }
            let items = ((seed / 4) % 5) as u32;
            put32(c, prof + PROFILE_COUNT, items);
            put32(c, prof + PROFILE_LOOKUP, BOLT_LOOKUP);
            for j in 0..8u32 {
                let equipped = ((seed / 3 + j) % 2) == 0;
                let related = ((seed / 5 + j) % 2) == 0;
                let bought = ((seed / 7 + j) % 2) == 0;
                let flags = (if equipped { ITEM_OWNED } else { 0 })
                    | (if related { ITEM_RELATED } else { 0 })
                    | (if bought { ITEM_BOUGHT } else { 0 });
                put16(c, prof + PROFILE_ITEMS + 4 * j + 2, flags);
            }
            for j in 0..16u32 {
                let idx = if (seed / 8 + j) % 5 == 0 {
                    0xffffu16
                } else {
                    (j % 8) as u16
                };
                put16(c, BOLT_LOOKUP + 2 * j, idx);
            }
            for i in 0..4u32 {
                let d = BOLT_DEFS + BOLT_DEFS_STRIDE * i;
                let id = ((seed / 6 + i) % 8) as u16;
                put16(c, d + BOLT_DEF_ID, id);
                let price: i16 = match (seed / 10 + i) % 4 {
                    0 => 0,
                    1 => -1,
                    2 => 2,
                    _ => -5,
                };
                put16(c, d + BOLT_DEF_PRICE, price as u16);
            }
            for j in 0..8u32 {
                put32(c, CFG_BOLT_ANS + 4 * j, 1);
            }
            c.g[A0][0] = prof_full;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            // Half of the seeds read the lookup from a live typed map (16 slots).
            if (seed / 37) % 2 == 1 {
                c.note_block(BOLT_LOOKUP, 0x20);
                adopt_profile_bolts_map(c, BOLT_LOOKUP);
            }
        });
    }
}
