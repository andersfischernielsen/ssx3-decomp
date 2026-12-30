//! `src/scripter/scsndmgr.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-scsndmgr-1`): the script sound bank manager (`cScriptSoundBankManager`) and
//! the constructor and destructor of the script movie object (`ScriptMovie`).
//!
//! The manager (engine + 0xa38) is a typed `ssx3_game_base::script_engine::BankManager`, adopted
//! by the constructor: the memory flags, the entry count and the entry array. Its vtable (`+0xc`;
//! slot 2, at `+0x10`, unlinks an entry) stays guest, and so does the entry array (its own
//! allocation, handed out by entry address). An entry (0xc bytes) is the user id
//! (`+0x0`, -1 free), the sound bank's number (`+0x4`) and the bank data (`+0x8`, null when the
//! entry is free). The audio system (`SSXAudioSystem_GetInstance`) keeps its sound bank manager
//! behind `+0x118` (a pointer to a pointer).
//!
//! The movie object is the engine's `cVidEngine` (engine + 0x500), a typed
//! `ssx3_game_base::script_engine::VidEngine` adopted by `ScriptMovie_ctor`; its vtable (`+0x18`)
//! stays guest.
//!
//! Calls into code that is still register-level (the allocator, the audio system, the movie's
//! `Stop`) and the functions of this file that call each other are `gcall`s / `gvcall`s by
//! address, so the call logs match the old bodies'. An argument register is passed on only where
//! the old body leaves it set straight from its own entry (a callee in between may clobber the
//! others, and the callees here ignore them).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers, the scratch values the old bodies left in registers.

/// `SSXAudioSystem_GetInstance()`.
#[cfg(test)]
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `EA_MemFree(ptr)`.
#[cfg(test)]
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `__builtin_delete(ptr)`.
#[cfg(test)]
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `operator new(size, tag, flags, 0)` (`operator_new_named`).
#[cfg(test)]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::script_engine::{
    adopt_bank_manager, adopt_vid_engine, read_bank_manager, with_bank_manager,
};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

/// `SndBankMan_LoadBankFromMemory(banks, number, data, a3)`.
#[cfg(test)]
const LOAD_BANK_FROM_MEMORY: u32 = 0x0028_be60;
/// `SndBankMan_UnloadMemoryBank(banks, number)`.
#[cfg(test)]
const UNLOAD_MEMORY_BANK: u32 = 0x0028_be90;
/// `ScriptMovie_Stop(self)`.
#[cfg(test)]
const MOVIE_STOP: u32 = 0x0028_3818;

// --- Guest data. -------------------------------------------------------------------------------

/// The manager's vtable (installed by the constructor and the destructor, 0x482240).
const VTABLE: u32 = 0x0048_2240;
/// The allocation tag `tScriptSoundBankInfo`.
const STR_BANK_INFO: u32 = 0x0048_1fb0;
/// The movie's vtable (0x482228).
const MOVIE_VTABLE: u32 = 0x0048_2228;

// The manager's vtable word (guest: virtual calls read it).
const M_VTABLE: u32 = 0xc;
/// The vtable slot that unlinks an entry (`slot * 8` = `+0x10`: `{ i16 delta; i16; u32 fn }`).
const SLOT_UNLINK: u32 = 2;

// An entry.
const ENTRY_SIZE: u32 = 0xc;
const E_ID: u32 = 0x0;
const E_BANK_NUM: u32 = 0x4;
const E_DATA: u32 = 0x8;

/// The audio system's pointer to its sound bank manager (a pointer to a pointer: the music
/// system's `_vb$10cStreamSys`, then the stream system's `_vb$12cBankManager`, both typed
/// virtual-base words).
#[cfg(test)]
const AUDIO_BANKS: u32 = 0x118;

// The movie's vtable word (guest).
const MOVIE_VTABLE_FIELD: u32 = 0x18;

// --- Entry scans. ------------------------------------------------------------------------------

/// `Entry* ScriptSoundBankMan_FindFreeEntry(ScriptSoundBankMan* self)` (0x283760): the first
/// entry whose data pointer is null, or 0.
pub fn script_sound_bank_man_find_free_entry(c: &mut Cpu, this: u32) -> u32 {
    let (count, mut entry) = read_bank_manager(c, this, |m| (m.max_banks, m.bank_info));
    for _ in 0..count.max(0) {
        if rd32(c, entry.wrapping_add(E_DATA)) == 0 {
            return entry;
        }
        entry = entry.wrapping_add(ENTRY_SIZE);
    }
    0
}

/// `Entry* ScriptSoundBankMan_FindBank(ScriptSoundBankMan* self, int id)` (0x2836d8): the first
/// entry with data whose user id is `id`, or 0.
pub fn script_sound_bank_man_find_bank(c: &mut Cpu, this: u32, id: u32) -> u32 {
    let (count, mut entry) = read_bank_manager(c, this, |m| (m.max_banks, m.bank_info));
    for _ in 0..count.max(0) {
        if rd32(c, entry.wrapping_add(E_DATA)) != 0 && rd32(c, entry.wrapping_add(E_ID)) == id {
            return entry;
        }
        entry = entry.wrapping_add(ENTRY_SIZE);
    }
    0
}

// --- The manager. ------------------------------------------------------------------------------

/// `ScriptSoundBankMan* ScriptSoundBankMan_ctor(ScriptSoundBankMan* self, int flags, int count,
/// int base)` (0x283450): the manager adopted, the flags, the count and the vtable stored, `count`
/// entries allocated and initialised (id -1, bank number `base + i`, no data). Gives `self`.
pub fn script_sound_bank_man_ctor(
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
        wr32(c, entry.wrapping_add(E_DATA), 0);
    }
    Ok(this)
}

/// `ScriptSoundBankMan_dtor(ScriptSoundBankMan* self, int flags)` (0x283518): the vtable back to
/// the class's own, unlink everything, free the entry array and delete the object when the low
/// flag bit is set.
pub fn script_sound_bank_man_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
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

/// `int ScriptSoundBankMan_AddBank(ScriptSoundBankMan* self, int id, void* data, int a3)`
/// (0x283580): the sound bank number of the entry for `id`. A bank not yet loaded takes the
/// first free entry and is loaded into the audio system's sound bank manager (`a3` goes on to
/// the loader).
pub fn script_sound_bank_man_add_bank(
    c: &mut Cpu,
    this: u32,
    id: u32,
    data: u32,
    a3: u32,
) -> R<u32> {
    let found = call_find_bank(c, this, id)?;
    if found != 0 {
        return Ok(rd32(c, found.wrapping_add(E_BANK_NUM)));
    }
    let entry = call_find_free_entry(c, this)?;
    wr32(c, entry.wrapping_add(E_ID), id);
    wr32(c, entry.wrapping_add(E_DATA), data);
    let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let banks_ptr = audio_vbase(c, audio, SsxAudio::MUSIC_SYS_VBASE);
    let banks = vbase(c, banks_ptr);
    let number = rd32(c, entry.wrapping_add(E_BANK_NUM));
    ssx3_game_sound::bankmanager_3::call_snd_bank_man_load_bank_from_memory(
        c, banks, number, data, a3,
    )?;
    Ok(rd32(c, entry.wrapping_add(E_BANK_NUM)))
}

/// `void ScriptSoundBankMan_RemoveBank(ScriptSoundBankMan* self, int id)` (0x283610): when the
/// bank exists, unlink it through the manager's vtable (slot 2, called with the entry).
pub fn script_sound_bank_man_remove_bank(c: &mut Cpu, this: u32, id: u32) -> R<()> {
    let entry = call_find_bank(c, this, id)?;
    if entry != 0 {
        gvcall(c, this, M_VTABLE, SLOT_UNLINK, &[entry])?;
    }
    Ok(())
}

/// `void ScriptSoundBankMan_RemoveAll(ScriptSoundBankMan* self)` (0x283658): unlink (vtable slot
/// 2) every entry that has data. The count and the entry array are read afresh each round (the
/// unlink may change them).
pub fn script_sound_bank_man_remove_all(c: &mut Cpu, this: u32) -> R<()> {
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

/// `void ScriptSoundBankMan_FreeEntry(ScriptSoundBankMan* self, Entry* e)` (0x283720): unload the
/// entry's sound bank from the audio system's sound bank manager and reset the entry (id -1, no
/// data).
pub fn script_sound_bank_man_free_entry(c: &mut Cpu, _this: u32, entry: u32) -> R<()> {
    let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let banks_ptr = audio_vbase(c, audio, SsxAudio::MUSIC_SYS_VBASE);
    let number = rd32(c, entry.wrapping_add(E_BANK_NUM));
    let banks = vbase(c, banks_ptr);
    ssx3_game_sound::bankmanager::call_snd_bank_man_unload_memory_bank(c, banks, number)?;
    wr32(c, entry.wrapping_add(E_DATA), 0);
    wr32(c, entry.wrapping_add(E_ID), 0xffff_ffff);
    Ok(())
}

// --- The movie. --------------------------------------------------------------------------------

/// `ScriptMovie* ScriptMovie_ctor(ScriptMovie* self)` (0x283798, `cVidEngine::cVidEngine`): the
/// video engine adopted, the vtable set and every field cleared. Gives `self`.
pub fn script_movie_ctor(c: &mut Cpu, this: u32) -> u32 {
    let v = adopt_vid_engine(c, this);
    v.player = 0;
    v.is_playing = 0;
    v.frame_updated = 0;
    v.num_pause = 0;
    v.saved_display_format = 0;
    v.restore_cut_scene_mode = 0;
    wr32(c, this.wrapping_add(MOVIE_VTABLE_FIELD), MOVIE_VTABLE);
    this
}

/// `void ScriptMovie_dtor(ScriptMovie* self, int flags)` (0x2837c8): the vtable back to the
/// class's own, stop the movie and delete the object when the low flag bit is set.
pub fn script_movie_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(MOVIE_VTABLE_FIELD), MOVIE_VTABLE);
    crate::datamanager::call_script_movie_stop(c, this, 0, 0)?;
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_ctor(c: &mut Cpu) {
    adapt(c, e_ctor)
}

fn e_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_sound_bank_man_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_dtor(c: &mut Cpu) {
    adapt(c, e_dtor)
}

fn e_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_sound_bank_man_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_add_bank(c: &mut Cpu) {
    adapt(c, e_add_bank)
}

fn e_add_bank(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_sound_bank_man_add_bank(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_remove_bank(c: &mut Cpu) {
    adapt(c, e_remove_bank)
}

fn e_remove_bank(c: &mut Cpu, a: &Args) -> Done {
    script_sound_bank_man_remove_bank(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_remove_all(c: &mut Cpu) {
    adapt(c, e_remove_all)
}

fn e_remove_all(c: &mut Cpu, a: &Args) -> Done {
    script_sound_bank_man_remove_all(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_find_bank(c: &mut Cpu) {
    adapt(c, e_find_bank)
}

fn e_find_bank(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_sound_bank_man_find_bank(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_free_entry(c: &mut Cpu) {
    adapt(c, e_free_entry)
}

fn e_free_entry(c: &mut Cpu, a: &Args) -> Done {
    script_sound_bank_man_free_entry(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_find_free_entry(c: &mut Cpu) {
    adapt(c, e_find_free_entry)
}

fn e_find_free_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_sound_bank_man_find_free_entry(c, a.w(0))))
}

fn a_movie_ctor(c: &mut Cpu) {
    adapt(c, e_movie_ctor)
}

fn e_movie_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_movie_ctor(c, a.w(0))))
}

fn a_movie_dtor(c: &mut Cpu) {
    adapt(c, e_movie_dtor)
}

fn e_movie_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_movie_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptSoundBankMan_AddBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283580;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_bank)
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
        let r = script_sound_bank_man_add_bank(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptSoundBankMan_FindBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_bank(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002836d8;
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
        let v = script_sound_bank_man_find_bank(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptSoundBankMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283450;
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
        let r = script_sound_bank_man_ctor(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptSoundBankMan_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dtor(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283518;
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
        let r = script_sound_bank_man_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptSoundBankMan_RemoveBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283610;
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
        let r = script_sound_bank_man_remove_bank(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptSoundBankMan_RemoveAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove_all(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283658;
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
        let r = script_sound_bank_man_remove_all(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptSoundBankMan_FindFreeEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_free_entry(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283760;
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
        let v = script_sound_bank_man_find_free_entry(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptMovie_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_movie_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283798;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_movie_ctor)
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
        let v = script_movie_ctor(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptMovie_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_movie_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002837c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_movie_dtor)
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
        let r = script_movie_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0028_3450, a_ctor, "ScriptSoundBankMan_ctor"),
    (0x0028_3518, a_dtor, "ScriptSoundBankMan_dtor"),
    (0x0028_3580, a_add_bank, "ScriptSoundBankMan_AddBank"),
    (0x0028_3610, a_remove_bank, "ScriptSoundBankMan_RemoveBank"),
    (0x0028_3658, a_remove_all, "ScriptSoundBankMan_RemoveAll"),
    (0x0028_36d8, a_find_bank, "ScriptSoundBankMan_FindBank"),
    (0x0028_3720, a_free_entry, "ScriptSoundBankMan_FreeEntry"),
    (
        0x0028_3760,
        a_find_free_entry,
        "ScriptSoundBankMan_FindFreeEntry",
    ),
    (0x0028_3798, a_movie_ctor, "ScriptMovie_ctor"),
    (0x0028_37c8, a_movie_dtor, "ScriptMovie_dtor"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::script_engine::{BankManager, VidEngine};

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
    /// the answers the fixture scripted: the allocator's block and the audio system instance.
    /// Every other fake answers a hash of the call index and target.
    const GATE: u32 = DATA + 0x5d00;
    const COUNTER: u32 = GATE + 4;
    const ANS_ALLOC: u32 = GATE + 8;
    const ANS_AUDIO: u32 = GATE + 0xc;
    /// The manager, its entries (ten fit), the vtable, the movie, the audio system instance (its
    /// pointer to the pointer to the sound bank manager), and the block the allocator hands out.
    const MAN: u32 = DATA + 0x1000;
    const ENTRIES: u32 = DATA + 0x1100;
    const VT: u32 = DATA + 0x1400;
    const MOVIE: u32 = DATA + 0x1500;
    const AUDIO: u32 = DATA + 0x2000;
    const BANKS_PTR: u32 = DATA + 0x2200;
    const BLOCK: u32 = DATA + 0x3000;

    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let v0 = match addr {
            OPERATOR_NEW_NAMED => c.bus.read32(ANS_ALLOC),
            AUDIO_GET_INSTANCE => c.bus.read32(ANS_AUDIO),
            _ => 0x0080_0000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    gate_fakes! {
        (fk_new, PV_NEW, OPERATOR_NEW_NAMED, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_free, PV_FREE, EA_MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_delete, PV_DELETE, BUILTIN_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_audio, PV_AUDIO, AUDIO_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0028B180, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_load, PV_LOAD, LOAD_BANK_FROM_MEMORY, ssx3_ee::s07::OVERRIDE_0028BE60, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_unload, PV_UNLOAD, UNLOAD_MEMORY_BANK, ssx3_ee::s07::OVERRIDE_0028BE90, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_stop, PV_STOP, MOVIE_STOP, ssx3_ee::s07::OVERRIDE_00283818, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// The manager at `MAN` with `count` entries at `ENTRIES` (ids from a small set, data set or
    /// not, random bank numbers), the vtable (slot 2 is `{ delta, FAKE }`), the audio system and
    /// the scripted answers. The fakes are armed.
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
            noise(c, r, at, 3);
            let id = pick(r, &[0xffff_ffff, 0, 1, 2, 3]);
            put32(c, at + E_ID, id);
            let data = pick(r, &[0, 0, 0x0083_0000 + 0x40 * e]);
            put32(c, at + E_DATA, data);
        }
        noise(c, r, AUDIO, 0x80);
        put32(c, AUDIO + AUDIO_BANKS, BANKS_PTR);
        let banks = r.next_u32();
        put32(c, BANKS_PTR, banks);
        put32(c, ANS_ALLOC, BLOCK);
        put32(c, ANS_AUDIO, AUDIO);
    }

    /// Odd seeds: the audio system's two virtual-base words on the way to the sound bank manager
    /// typed, their blocks wrong.
    fn adopt_vbases(c: &mut Cpu, seed: u32) {
        if seed % 2 == 1 {
            for at in [AUDIO + AUDIO_BANKS, BANKS_PTR] {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
    }

    /// Seeds with bit 1 set: the manager adopted after the fixture's last raw write, its block
    /// wrong (independent of [`adopt_vbases`], which takes the odd seeds).
    fn stale(c: &mut Cpu, seed: u32) {
        if seed & 2 != 0 {
            adopt_stale::<BankManager>(c, MAN);
        }
    }

    /// Counts 0 and below, and up to five entries; a miss, a first, a middle and a last hit.
    #[test]
    fn find_free_entry_boundary() {
        store_v0!(t, a_find_free_entry);
        run(t, 0x0028_3760, SEEDS, &|c, r, seed| {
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
        run(t, 0x0028_36d8, SEEDS, &|c, r, seed| {
            let count = pick(r, &[0, 1, 3, 5, 10, 0xffff_ffff]);
            manager(c, r, count);
            let id = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4]);
            stale(c, seed);
            args(c, &[MAN, id]);
        });
    }

    /// Entries with and without data; counts 0 and below.
    #[test]
    fn remove_all_boundary() {
        run(a_remove_all, 0x0028_3658, SEEDS, &|c, r, seed| {
            let count = pick(r, &[0, 1, 3, 5, 10, 0xffff_ffff]);
            manager(c, r, count);
            stale(c, seed);
            args(c, &[MAN]);
        });
    }

    /// The bank missing (nothing happens) or found (the vtable's unlink slot called with it).
    #[test]
    fn remove_bank_boundary() {
        run(a_remove_bank, 0x0028_3610, SEEDS, &|c, r, seed| {
            let count = pick(r, &[0, 1, 3, 5, 10]);
            manager(c, r, count);
            let id = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4]);
            stale(c, seed);
            args(c, &[MAN, id]);
        });
    }

    /// The entry array set or null; all four flag combinations (bit 0 deletes the object).
    #[test]
    fn dtor_boundary() {
        run(a_dtor, 0x0028_3518, SEEDS, &|c, r, seed| {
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

    /// An entry of the manager (random bank number, data and id): unloaded and reset.
    #[test]
    fn free_entry_boundary() {
        run(a_free_entry, 0x0028_3720, SEEDS, &|c, r, seed| {
            manager(c, r, 4);
            let k = r.next_u32() % 10;
            stale(c, seed);
            adopt_vbases(c, seed);
            args(c, &[MAN, ENTRIES + ENTRY_SIZE * k]);
        });
    }

    /// A bank already linked (its number answered); a new one loaded (a random fourth argument
    /// goes on to the loader).
    #[test]
    fn add_bank_boundary() {
        store_v0!(t, a_add_bank);
        run(t, 0x0028_3580, SEEDS, &|c, r, seed| {
            let count = pick(r, &[1, 3, 5, 10]);
            manager(c, r, count);
            // A free entry always exists (the last one), so the table is never full.
            put32(c, ENTRIES + ENTRY_SIZE * (count - 1) + E_DATA, 0);
            let id = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4]);
            let data = r.next_u32() | 1;
            let a3 = r.next_u32();
            stale(c, seed);
            adopt_vbases(c, seed);
            args(c, &[MAN, id, data, a3]);
        });
    }

    /// Counts 0, 1, 2, 5 and -1 (no entries initialised); a random base and flags.
    #[test]
    fn ctor_boundary() {
        store_v0!(t, a_ctor);
        run(t, 0x0028_3450, SEEDS, &|c, r, _| {
            manager(c, r, 0);
            let flags = r.next_u32();
            let count = pick(r, &[0, 1, 2, 5, 0xffff_ffff]);
            let any = r.next_u32();
            let base = pick(r, &[0, 1, 0xfe, any]);
            args(c, &[MAN, flags, count, base]);
        });
    }

    /// Random contents: every field cleared and the vtable set.
    #[test]
    fn movie_ctor_boundary() {
        store_v0!(t, a_movie_ctor);
        run(t, 0x0028_3798, SEEDS, &|c, r, _| {
            manager(c, r, 0);
            noise(c, r, MOVIE, 8);
            args(c, &[MOVIE]);
        });
    }

    /// All four flag combinations: the movie stopped, the object deleted when bit 0 is set.
    #[test]
    fn movie_dtor_boundary() {
        run(a_movie_dtor, 0x0028_37c8, SEEDS, &|c, r, seed| {
            manager(c, r, 0);
            noise(c, r, MOVIE, 8);
            let flags = pick(r, &[0, 1, 2, 3]);
            // Odd seeds: the video engine adopted, its block wrong.
            if seed % 2 == 1 {
                adopt_stale::<VidEngine>(c, MOVIE);
            }
            args(c, &[MOVIE, flags]);
        });
    }
}
