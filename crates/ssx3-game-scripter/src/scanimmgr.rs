//! `src/scripter/scanimmgr.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-scanimmgr-1`): the script animation bank manager (`cScriptAnimBankManager`).
//!
//! The manager (engine + 0xa28) is a typed `ssx3_game_base::script_engine::BankManager`, adopted
//! by the constructor: the memory flags, the entry count and the entry array. Its vtable (`+0xc`;
//! slot 2, at `+0x10`, unlinks an entry) stays guest, and so does the entry array (its own
//! allocation, handed out by entry address). An entry (0x14 bytes) is the user id
//! (`+0x0`, -1 free), the bank number (`+0x4`, its low byte indexes the animation database's bank
//! table), the bank data (`+0x8`, null when the entry is free), the count of non-empty animations
//! (`+0xc`) and the table of their indices (`+0x10`).
//!
//! Calls into code that is still register-level (the allocator, the animation database, the
//! `cAdfDataSource` constructor and destructor) and the functions of this file that call each
//! other are `gcall`s / `gvcall`s by address, so the call logs match the old bodies'. An argument
//! register is passed on only where the old body leaves it set straight from its own entry (a
//! callee in between may clobber the others, and the callees here ignore them).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers, the scratch values the old bodies left in registers.

/// `operator new(size, tag, flags, 0)` (`operator_new_named`).
#[cfg(test)]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{read_database, read_source, with_database};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::script_engine::{adopt_bank_manager, read_bank_manager, with_bank_manager};

type R<T> = Result<T, Unwound>;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The bank object of bank `bank_num` in the animation database `db`. The database holds 255
/// banks; the entry's bank number is a byte, and 255 reads the word past the table as before.
fn db_source(c: &mut Cpu, db: u32, bank_num: u32) -> u32 {
    match bank_num {
        0..=254 => read_database(c, db, |d| d.data_sources[bank_num as usize]),
        _ => rd32(c, db.wrapping_add(bank_num << 2)),
    }
}

/// Store the bank object of bank `bank_num` (see [`db_source`]).
fn set_db_source(c: &mut Cpu, db: u32, bank_num: u32, source: u32) {
    match bank_num {
        0..=254 => with_database(c, db, |d| d.data_sources[bank_num as usize] = source),
        _ => wr32(c, db.wrapping_add(bank_num << 2), source),
    }
}

/// Finish a function that made calls: its result and the caller's return address back (nothing
/// if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`], for a function with no result (`v0` is not touched).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Guest functions still called by address. ------------------------------------------------

/// `EA_MemAllocNamed(size, tag, flags, 0)`.
#[cfg(test)]
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `EA_MemFree(ptr)`.
#[cfg(test)]
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `__builtin_delete(ptr)`.
#[cfg(test)]
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `cAdfDataSource_ctor(mem, data)`: the bank object.
#[cfg(test)]
const ADF_CTOR: u32 = 0x0031_1220;
/// `AdfDataSource_dtor(obj, 3)`.
#[cfg(test)]
const ADF_DTOR: u32 = 0x0031_12c8;
/// `AnimDataBase_FreeChanCaches(table)`.
#[cfg(test)]
const ANIM_DB_FREE_CHAN_CACHES: u32 = 0x0031_1110;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp + 0xd08`: the animation database (`cAnimDataBase_TheAnimDataBase`), a table of bank
/// objects indexed by the entries' bank number.
const GP_ANIM_DB: u32 = 0xd08;
/// The manager's vtable (installed by the constructor, `ScriptAnimBankMan` at 0x4825d8).
const VTABLE: u32 = 0x0048_25d8;
/// The allocation tags: `tScriptAnimBankInfo`, `cAdfDataSource`, `pTableAnimID`.
const STR_BANK_INFO: u32 = 0x0048_1a80;
const STR_ADF_DATA_SOURCE: u32 = 0x0048_1a98;
const STR_TABLE_ANIM_ID: u32 = 0x0048_1aa8;

// The manager's vtable word (guest: virtual calls read it).
const M_VTABLE: u32 = 0xc;
/// The vtable slot that unlinks an entry (`slot * 8` = `+0x10`: `{ i16 delta; i16; u32 fn }`).
const SLOT_UNLINK: u32 = 2;

// An entry.
const ENTRY_SIZE: u32 = 0x14;
const E_ID: u32 = 0x0;
const E_BANK_NUM: u32 = 0x4;
const E_DATA: u32 = 0x8;
const E_USED: u32 = 0xc;
const E_MAP: u32 = 0x10;

// The bank object (`cAdfDataSource`): the header (`+0x4`, whose halfword at `+0x2` counts the
// items) and the items (`+0x8`, 0x14 bytes each, the pointer first).
#[cfg(test)]
const B_HEADER: u32 = 0x4;
#[cfg(test)]
const B_ITEMS: u32 = 0x8;
const H_COUNT: u32 = 0x2;
const ITEM_SIZE: u32 = 0x14;

// --- Entry scans. ------------------------------------------------------------------------------

/// `ScriptAnimBank* ScriptAnimBankMan_FindFreeEntry(ScriptAnimBankMan* self)` (0x2757f0): the
/// first entry whose data pointer is null, or 0.
pub fn script_anim_bank_man_find_free_entry(c: &mut Cpu, this: u32) -> u32 {
    let (count, mut entry) = read_bank_manager(c, this, |m| (m.max_banks, m.bank_info));
    for _ in 0..count.max(0) {
        if rd32(c, entry.wrapping_add(E_DATA)) == 0 {
            return entry;
        }
        entry = entry.wrapping_add(ENTRY_SIZE);
    }
    0
}

/// `ScriptAnimBank* ScriptAnimBankMan_FindBank(ScriptAnimBankMan* self, int id)` (0x275718): the
/// first entry with data whose user id is `id`, or 0.
pub fn script_anim_bank_man_find_bank(c: &mut Cpu, this: u32, id: u32) -> u32 {
    let (count, mut entry) = read_bank_manager(c, this, |m| (m.max_banks, m.bank_info));
    for _ in 0..count.max(0) {
        if rd32(c, entry.wrapping_add(E_DATA)) != 0 && rd32(c, entry.wrapping_add(E_ID)) == id {
            return entry;
        }
        entry = entry.wrapping_add(ENTRY_SIZE);
    }
    0
}

// --- Removal. ----------------------------------------------------------------------------------

/// `void ScriptAnimBankMan_RemoveBank(ScriptAnimBankMan* self, int id)` (0x275650): when the bank
/// exists, unlink it through the manager's vtable (slot 2, called with the entry).
pub fn script_anim_bank_man_remove_bank(c: &mut Cpu, this: u32, id: u32) -> R<()> {
    let entry = call_find_bank(c, this, id)?;
    if entry != 0 {
        gvcall(c, this, M_VTABLE, SLOT_UNLINK, &[entry])?;
    }
    Ok(())
}

/// `void ScriptAnimBankMan_RemoveAll(ScriptAnimBankMan* m)` (0x275698): unlink (vtable slot 2)
/// every entry that has data. The count and the entry array are read afresh each round (the
/// unlink may change them).
pub fn script_anim_bank_man_remove_all(c: &mut Cpu, this: u32) -> R<()> {
    let mut i: i32 = 0;
    let mut offset: u32 = 0;
    loop {
        let (count, entries) = read_bank_manager(c, this, |m| (m.max_banks, m.bank_info));
        if i >= count {
            return Ok(());
        }
        let entry = offset.wrapping_add(entries);
        if rd32(c, entry.wrapping_add(E_DATA)) != 0 {
            gvcall(c, this, M_VTABLE, SLOT_UNLINK, &[entry])?;
        }
        i = i.wrapping_add(1);
        offset = offset.wrapping_add(ENTRY_SIZE);
    }
}

/// `ScriptAnimBankMan_dtor(ScriptAnimBankMan* self, int flags)` (0x275498): the vtable back to
/// the class's own, unlink everything, free the entry array and delete the object when the low
/// flag bit is set.
pub fn script_anim_bank_man_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(M_VTABLE), VTABLE);
    call_remove_all(c, this)?;
    let entries = read_bank_manager(c, this, |m| m.bank_info);
    if entries != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, entries)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void ScriptAnimBankMan_FreeEntry(ScriptAnimBankMan* self, Entry* e)` (0x275760): take the
/// entry's bank object out of the animation database, purge the database's channel caches,
/// destroy the object, free the index table (when there are animations) and reset the entry
/// (id -1, no data, no animations, no table).
pub fn script_anim_bank_man_free_entry(c: &mut Cpu, _this: u32, entry: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let db = rd32(c, gp.wrapping_add(GP_ANIM_DB));
    let bank_num = c.lbu(entry.wrapping_add(E_BANK_NUM)) as u32;
    let object = db_source(c, db, bank_num);
    set_db_source(c, db, bank_num, 0);
    ssx3_game_animation::animmodel::call_free_chan_caches(c, db, entry)?;
    if object != 0 {
        ssx3_game_animation::animmodel::call_adf_dtor(c, object, 3)?;
    }
    if rd32(c, entry.wrapping_add(E_USED)) != 0 {
        let map = rd32(c, entry.wrapping_add(E_MAP));
        if map != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, map)?;
        }
    }
    wr32(c, entry.wrapping_add(E_MAP), 0);
    wr32(c, entry.wrapping_add(E_ID), 0xffff_ffff);
    wr32(c, entry.wrapping_add(E_USED), 0);
    wr32(c, entry.wrapping_add(E_DATA), 0);
    Ok(())
}

// --- Linking. ----------------------------------------------------------------------------------

/// Whether item `i` of the bank object has its pointer set (the items are read afresh: the
/// old body walked them through the object's pointer each time).
fn item_set(c: &mut Cpu, bank: u32, i: u32) -> bool {
    let items = read_source(c, bank, |b| b.anims);
    rd32(c, items.wrapping_add(i.wrapping_mul(ITEM_SIZE))) != 0
}

/// `int ScriptAnimBankMan_AddBank(ScriptAnimBankMan* self, int id, void* data)` (0x275500,
/// `cScriptAnimBankManager::LinkBank`): the bank number of the entry for `id`. A bank not yet
/// linked takes the first free entry, is wrapped in a new `cAdfDataSource`, gets its count of
/// non-empty items and (when there are any) the table of their indices, and is entered in the
/// animation database at the entry's bank number.
pub fn script_anim_bank_man_add_bank(c: &mut Cpu, this: u32, id: u32, data: u32) -> R<u32> {
    let found = call_find_bank(c, this, id)?;
    if found != 0 {
        return Ok(rd32(c, found.wrapping_add(E_BANK_NUM)));
    }
    let entry = call_find_free_entry(c, this)?;
    wr32(c, entry.wrapping_add(E_ID), id);
    wr32(c, entry.wrapping_add(E_DATA), data);
    let flags = read_bank_manager(c, this, |m| m.mem_flags) as u32;
    let mem =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x18, STR_ADF_DATA_SOURCE, flags, 0)?;
    let entry_data = rd32(c, entry.wrapping_add(E_DATA));
    let bank = ssx3_game_animation::animmodel::call_cadf_ctor(c, mem, entry_data)?;
    let header = read_source(c, bank, |b| b.archive);
    let n = c.lh(header.wrapping_add(H_COUNT)) as u16 as i16 as i32;
    wr32(c, entry.wrapping_add(E_USED), 0);
    if n > 0 {
        for i in 0..n as u32 {
            if item_set(c, bank, i) {
                let used = rd32(c, entry.wrapping_add(E_USED));
                wr32(c, entry.wrapping_add(E_USED), used.wrapping_add(1));
            }
        }
    }
    let used = rd32(c, entry.wrapping_add(E_USED));
    if used != 0 {
        let flags = read_bank_manager(c, this, |m| m.mem_flags) as u32;
        let map = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            used << 2,
            STR_TABLE_ANIM_ID,
            flags,
            0,
        )?;
        wr32(c, entry.wrapping_add(E_MAP), map);
        if n > 0 {
            let mut k: u32 = 0;
            for i in 0..n as u32 {
                if item_set(c, bank, i) {
                    let map = rd32(c, entry.wrapping_add(E_MAP));
                    wr32(c, map.wrapping_add(k << 2), i);
                    k = k.wrapping_add(1);
                }
            }
        }
    }
    let bank_num = c.lbu(entry.wrapping_add(E_BANK_NUM)) as u32;
    let gp = c.g[GP][0] as u32;
    let db = rd32(c, gp.wrapping_add(GP_ANIM_DB));
    set_db_source(c, db, bank_num, bank);
    Ok(rd32(c, entry.wrapping_add(E_BANK_NUM)))
}

/// `ScriptAnimBankMan* ScriptAnimBankMan_ctor(ScriptAnimBankMan* self, int flags, int count, int
/// base)` (0x2753b8): the manager adopted, the flags, the count and the vtable stored, `count`
/// entries allocated and initialised (id -1, bank number `base + i`, the rest 0). Gives `self`.
pub fn script_anim_bank_man_ctor_2(
    c: &mut Cpu,
    this: u32,
    flags: u32,
    count: u32,
    base: u32,
) -> R<u32> {
    let size = count.wrapping_mul(ENTRY_SIZE);
    let m = adopt_bank_manager(c, this);
    m.mem_flags = flags as i32;
    m.max_banks = count as i32;
    wr32(c, this.wrapping_add(M_VTABLE), VTABLE);
    let entries =
        ssx3_game_mem::allocate::call_operator_new_named_a(c, size, STR_BANK_INFO, flags, 0)?;
    with_bank_manager(c, this, |m| m.bank_info = entries);
    for i in 0..(count as i32).max(0) as u32 {
        let entry = entries.wrapping_add(i.wrapping_mul(ENTRY_SIZE));
        wr32(c, entry.wrapping_add(E_ID), 0xffff_ffff);
        wr32(c, entry.wrapping_add(E_BANK_NUM), base.wrapping_add(i));
        for field in [E_DATA, E_USED, E_MAP] {
            wr32(c, entry.wrapping_add(field), 0);
        }
    }
    Ok(this)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_dtor(c: &mut Cpu) {
    adapt(c, e_dtor)
}

fn e_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_anim_bank_man_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_remove_bank(c: &mut Cpu) {
    adapt(c, e_remove_bank)
}

fn e_remove_bank(c: &mut Cpu, a: &Args) -> Done {
    script_anim_bank_man_remove_bank(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_remove_all(c: &mut Cpu) {
    adapt(c, e_remove_all)
}

fn e_remove_all(c: &mut Cpu, a: &Args) -> Done {
    script_anim_bank_man_remove_all(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_find_bank(c: &mut Cpu) {
    adapt(c, e_find_bank)
}

fn e_find_bank(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_anim_bank_man_find_bank(c, a.w(0), a.w(1))))
}

fn a_free_entry(c: &mut Cpu) {
    adapt(c, e_free_entry)
}

fn e_free_entry(c: &mut Cpu, a: &Args) -> Done {
    script_anim_bank_man_free_entry(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_find_free_entry(c: &mut Cpu) {
    adapt(c, e_find_free_entry)
}

fn e_find_free_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_anim_bank_man_find_free_entry(c, a.w(0))))
}

fn a_add_bank(c: &mut Cpu) {
    adapt(c, e_add_bank)
}

fn e_add_bank(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_anim_bank_man_add_bank(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_ctor(c: &mut Cpu) {
    adapt(c, e_ctor)
}

fn e_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_anim_bank_man_ctor_2(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptAnimBankMan_AddBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275500;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_bank)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_anim_bank_man_add_bank(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptAnimBankMan_FindBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_bank(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275718;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_bank)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = script_anim_bank_man_find_bank(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptAnimBankMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002753b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_anim_bank_man_ctor_2(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptAnimBankMan_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dtor(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275498;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = script_anim_bank_man_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptAnimBankMan_RemoveBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275650;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_remove_bank)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = script_anim_bank_man_remove_bank(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptAnimBankMan_RemoveAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove_all(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275698;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_remove_all)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let r = script_anim_bank_man_remove_all(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptAnimBankMan_FindFreeEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_free_entry(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002757f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_free_entry)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = script_anim_bank_man_find_free_entry(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0027_5498, a_dtor, "ScriptAnimBankMan_dtor"),
    (0x0027_5650, a_remove_bank, "ScriptAnimBankMan_RemoveBank"),
    (0x0027_5698, a_remove_all, "ScriptAnimBankMan_RemoveAll"),
    (0x0027_5718, a_find_bank, "ScriptAnimBankMan_FindBank"),
    (0x0027_5760, a_free_entry, "ScriptAnimBankMan_FreeEntry"),
    (
        0x0027_57f0,
        a_find_free_entry,
        "ScriptAnimBankMan_FindFreeEntry",
    ),
    (0x0027_5500, a_add_bank, "ScriptAnimBankMan_AddBank"),
    (0x0027_53b8, a_ctor, "ScriptAnimBankMan_ctor"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::script_engine::BankManager;

    /// The manager's entry count and entry array (the fixtures write the block raw).
    const M_COUNT: u32 = 0x4;
    const M_ENTRIES: u32 = 0x8;

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    const MAGIC: u32 = 0x5d00_00c7;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended); the
    /// others are zero.
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn keep(_c: &mut Cpu, _r: &[u64; 7]) -> Map {
        Map::Keep
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run_skip(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        skip: &[std::ops::Range<u32>],
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_c700 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            keep,
            skip,
        );
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_skip(typed, entry, seeds, &[], fix)
    }

    /// Fill `words` words at `at` with random data.
    fn noise(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    /// The gate of the fake callees (the real bodies run when it is off), their call counter and
    /// the answers the fixture scripts: the allocator's blocks and the bank object the data
    /// source constructor gives. Every other fake answers a hash of the call index and target.
    const GATE: u32 = DATA + 0x5c00;
    const COUNTER: u32 = GATE + 4;
    const ANS_OBJ: u32 = GATE + 8;
    const ANS_ALLOC: u32 = GATE + 0xc;
    const ANS_BANK: u32 = GATE + 0x10;
    /// The manager, its entries (ten fit), the vtable, the bank object with its header and items
    /// (ten fit), the blocks the allocator hands out, the animation database (256 words).
    const MAN: u32 = DATA + 0x1000;
    const ENTRIES: u32 = DATA + 0x1100;
    const VT: u32 = DATA + 0x1400;
    const BANK: u32 = DATA + 0x1800;
    const HEADER: u32 = DATA + 0x1840;
    const ITEMS: u32 = DATA + 0x1900;
    const BLOCK_OBJ: u32 = DATA + 0x2000;
    const DB: u32 = DATA + 0x2400;
    const BLOCK: u32 = DATA + 0x3000;

    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let v0 = match addr {
            EA_MEM_ALLOC_NAMED => c.bus.read32(ANS_OBJ),
            OPERATOR_NEW_NAMED => c.bus.read32(ANS_ALLOC),
            ADF_CTOR => c.bus.read32(ANS_BANK),
            _ => 0x0080_0000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    gate_fakes! {
        (fk_new, PV_NEW, OPERATOR_NEW_NAMED, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_alloc, PV_ALLOC, EA_MEM_ALLOC_NAMED, ssx3_ee::s10::OVERRIDE_00317D70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_free, PV_FREE, EA_MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_delete, PV_DELETE, BUILTIN_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_adf_ctor, PV_ADF_CTOR, ADF_CTOR, ssx3_ee::s10::OVERRIDE_00311220, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_adf_dtor, PV_ADF_DTOR, ADF_DTOR, ssx3_ee::s10::OVERRIDE_003112C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_purge, PV_PURGE, ANIM_DB_FREE_CHAN_CACHES, ssx3_ee::s10::OVERRIDE_00311110, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// The manager at `MAN` with `count` entries at `ENTRIES` (ids from a small set, data set or
    /// not, random bank numbers, animation counts and tables), the vtable (slot 2 is `{ delta,
    /// FAKE }`), the database and the scripted answers. The fakes are armed.
    fn manager(c: &mut Cpu, r: &mut Rng, count: u32) {
        arm(c);
        noise(c, r, MAN, 8);
        put32(c, MAN + M_COUNT, count);
        put32(c, MAN + M_ENTRIES, ENTRIES);
        put32(c, MAN + M_VTABLE, VT);
        let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0xffe0]);
        c.bus.write16(VT + 8 * SLOT_UNLINK, delta as u16);
        put32(c, VT + 8 * SLOT_UNLINK + 4, fakes::FAKE);
        for e in 0..10u32 {
            let at = ENTRIES + ENTRY_SIZE * e;
            noise(c, r, at, 5);
            let id = pick(r, &[0xffff_ffff, 0, 1, 2, 3]);
            put32(c, at + E_ID, id);
            let data = pick(r, &[0, 0, 0x0083_0000 + 0x40 * e]);
            put32(c, at + E_DATA, data);
            let bank_num = pick(r, &[0, 1, 5, 0x1fe, 0xabcd_0003, 0xff]);
            put32(c, at + E_BANK_NUM, bank_num);
            let used = pick(r, &[0, 1, 3]);
            put32(c, at + E_USED, used);
            let map = pick(r, &[0, BLOCK + 0x300]);
            put32(c, at + E_MAP, map);
        }
        noise(c, r, DB, 0x100);
        put32(c, crate::difftest::GAME_GP + GP_ANIM_DB, DB);
        put32(c, ANS_OBJ, BLOCK_OBJ);
        put32(c, ANS_ALLOC, BLOCK);
        put32(c, ANS_BANK, BANK);
    }

    /// Odd seeds: the manager adopted after the fixture's last raw write, its block wrong.
    fn stale(c: &mut Cpu, seed: u32) {
        if seed % 2 == 1 {
            adopt_stale::<BankManager>(c, MAN);
        }
    }

    /// Counts 0 and below, and up to five entries; a miss, a first, a middle and a last hit.
    #[test]
    fn find_free_entry_boundary() {
        store_v0!(t, a_find_free_entry);
        run(t, 0x0027_57f0, SEEDS, &|c, r, seed| {
            let count = pick(r, &[0, 1, 3, 5, 10, 0xffff_ffff]);
            manager(c, r, count);
            stale(c, seed);
            args(c, &[MAN]);
        });
    }

    /// Ids present or not, entries without data (a matching id with no data is skipped).
    #[test]
    fn find_bank_boundary() {
        store_v0!(t, a_find_bank);
        run(t, 0x0027_5718, SEEDS, &|c, r, seed| {
            let count = pick(r, &[0, 1, 3, 5, 10, 0xffff_ffff]);
            manager(c, r, count);
            let id = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4]);
            stale(c, seed);
            args(c, &[MAN, id]);
        });
    }

    /// The bank missing (nothing happens) or found (the vtable's unlink slot called with it).
    #[test]
    fn remove_bank_boundary() {
        run(a_remove_bank, 0x0027_5650, SEEDS, &|c, r, seed| {
            let count = pick(r, &[0, 1, 3, 5, 10]);
            manager(c, r, count);
            let id = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4]);
            stale(c, seed);
            args(c, &[MAN, id]);
        });
    }

    /// Entries with and without data; counts 0 and below.
    #[test]
    fn remove_all_boundary() {
        run(a_remove_all, 0x0027_5698, SEEDS, &|c, r, seed| {
            let count = pick(r, &[0, 1, 3, 5, 10, 0xffff_ffff]);
            manager(c, r, count);
            stale(c, seed);
            args(c, &[MAN]);
        });
    }

    /// The entry array set or null; all four flag combinations (bit 0 deletes the object).
    #[test]
    fn dtor_boundary() {
        run(a_dtor, 0x0027_5498, SEEDS, &|c, r, seed| {
            let count = pick(r, &[0, 1, 3, 5]);
            manager(c, r, count);
            let entries = pick(r, &[0, ENTRIES, ENTRIES]);
            put32(c, MAN + M_ENTRIES, entries);
            // The class's own vtable (the destructor installs it before unlinking).
            c.bus.write16(VTABLE + 8 * SLOT_UNLINK, 0);
            put32(c, VTABLE + 8 * SLOT_UNLINK + 4, fakes::FAKE);
            let flags = pick(r, &[0, 1, 2, 3]);
            stale(c, seed);
            args(c, &[MAN, flags]);
        });
    }

    /// A bank object in the database slot or not; no animations, animations with no table, and
    /// animations with one (the table is freed); bank numbers with junk above the low byte.
    #[test]
    fn free_entry_boundary() {
        run(a_free_entry, 0x0027_5760, SEEDS, &|c, r, seed| {
            manager(c, r, 4);
            let k = r.next_u32() % 10;
            let entry = ENTRIES + ENTRY_SIZE * k;
            // The database slot of the entry's bank number empty now and then.
            let low = c.bus.read32(entry + E_BANK_NUM) & 0xff;
            if r.next_u32() % 3 == 0 {
                put32(c, DB + 4 * low, 0);
            }
            stale(c, seed);
            args(c, &[MAN, entry]);
        });
    }

    /// A bank already linked (its number answered); a new one with 0, 1, 3 and 6 items (some
    /// empty, so with and without the index table) and a negative item count (the halfword
    /// sign-extends).
    #[test]
    fn add_bank_boundary() {
        store_v0!(t, a_add_bank);
        run(t, 0x0027_5500, SEEDS, &|c, r, seed| {
            let count = pick(r, &[1, 3, 5, 10]);
            manager(c, r, count);
            // A free entry always exists (the last one), so the table is never full.
            put32(c, ENTRIES + ENTRY_SIZE * (count - 1) + E_DATA, 0);
            put32(c, BANK + B_HEADER, HEADER);
            put32(c, BANK + B_ITEMS, ITEMS);
            let n = pick(r, &[0, 1, 3, 6, 0xffff_ffff]);
            c.bus.write16(HEADER + H_COUNT, n as u16);
            for i in 0..10 {
                let any = r.next_u32() | 1;
                let p = pick(r, &[0, any]);
                put32(c, ITEMS + ITEM_SIZE * i, p);
            }
            let id = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4]);
            let data = r.next_u32() | 1;
            stale(c, seed);
            args(c, &[MAN, id, data]);
        });
    }

    /// Counts 0, 1, 2, 5 and -1 (no entries initialised); a random base and flags.
    #[test]
    fn ctor_boundary() {
        store_v0!(t, a_ctor);
        run(t, 0x0027_53b8, SEEDS, &|c, r, _| {
            manager(c, r, 0);
            let flags = r.next_u32();
            let count = pick(r, &[0, 1, 2, 5, 0xffff_ffff]);
            let any = r.next_u32();
            let base = pick(r, &[0, 1, 0xfe, any]);
            args(c, &[MAN, flags, count, base]);
        });
    }
}
