//! `src/animation/mdfarchive.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-animation-mdfarchive-1`): the animation map (`cGameAnimMap`: the name index, the
//! hash lookup, the handle table and its bank registration) and `MdfFile_CreateModel`.
//!
//! State:
//!
//! - `GameAnimMap` (typed, adopted by its constructor): the 0x206 name hashes, the order of the
//!   hashes (indices sorted by hash) and the handle table (one word per animation, -1 when
//!   unset). The map is published in a global (`gp + 0xd8c`); the guest comparator
//!   `GameAnimMap_CompareNameIndex` reads a raw hash table through another one (`gp + 0xd88`);
//!   the name index sorts natively and leaves that word 0.
//! - `MdfFile`: the model records (0x60 bytes each) at `+8` and the second section (the packed
//!   extra data of a model) at `+0xc`.
//! - A bank (`AdfDataSource`, typed): the archive header (the entry count is the halfword at
//!   `+2` of it, guest data) and the clip headers (0x14 bytes each, the name hash first).
//!
//! Calls into code that is still register-level are `gcall`s by address (also the functions of
//! this file that call each other, so the call logs match the old bodies'). An argument
//! register that the old body leaves set for a callee is passed on (the entry `a2`/`a3` to the
//! lookup of `SetHandle`, `flags & 1` to `delete`).
//!
//! No float arithmetic here.
//!
//! The model name `MdfFile_CreateModel` prints and hands to the allocator is lent guest memory
//! (`scratch::lend`, 0x80 bytes, as the old frame held it).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers, the scratch values the old bodies left in
//! registers (`RegisterBank` also carried garbage upper bits of `s0` through its loop; only the
//! low byte is ever used; the argument registers a callee left behind, which the next call of
//! the old body saw, are zero in the typed calls).

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{
    GameAnimMap, NUM_GAME_ANIMS, read_game_anim_map, read_source, with_game_anim_map,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::qsort::bsd_qsort;
use ssx3_game_base::scratch::lend;
use std::cmp::Ordering;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `StrHash(string)`.
const STR_HASH: u32 = 0x0031_7670;
/// `EAC_Unpack(source, dest)`.
const EAC_UNPACK: u32 = 0x003b_47f8;
/// `sprintf(buf, format, ...)`.
const SPRINTF: u32 = 0x0041_7828;

// --- Guest data. -------------------------------------------------------------------------------

/// The number of animations (names, hashes, handles).
const ANIM_COUNT: u32 = 0x206;
/// The table of the animation names (`char*[0x206]`, `0x490000 - 0x3040`).
const NAME_TABLE: u32 = 0x0048_cfc0;
/// The published map (`gp + 0xd8c`).
const GAME_ANIM_MAP: u32 = 0x004a_3e7c;
/// The hash table the comparator reads (`gp + 0xd88`).
const SORT_HASHES: u32 = 0x004a_3e78;
/// The handle `UnregisterBank` stores (`D_004A5950`, `gp + 0x2860`).
const UNSET_HANDLE: u32 = 0x004a_5950;

// A bank's archive header and clip headers.
/// The entry count in the bank's header (a halfword).
const HEADER_COUNT: u32 = 0x2;
const ENTRY_SIZE: u32 = 0x14;

// `MdfFile` and its model records.
const MDF_MODELS: u32 = 0x8;
const MDF_SECOND: u32 = 0xc;
const MODEL_SIZE: u32 = 0x60;
/// The offset of the packed extra data in the second section.
const MODEL_EXTRA_OFFSET: u32 = 0x10;
/// The size of the extra data (0: none).
const MODEL_EXTRA_SIZE: u32 = 0x14;
/// The format `sprintf` names the model with (`0x490000 - 0x5a30`).
const MODEL_NAME_FORMAT: u32 = 0x0048_a5d0;
/// The flags of the model allocation.
const MODEL_ALLOC_FLAGS: u32 = 0x0300_0000;
/// The size of the lent memory that holds the model's name (the old frame's).
const NAME_LENT: u32 = 0x80;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The halfword at `a`, sign-extended.
fn rd16s(c: &mut Cpu, a: u32) -> i32 {
    c.lh(a) as i32
}

/// The entry count of a bank.
fn bank_count(c: &mut Cpu, bank: u32) -> i32 {
    let header = read_source(c, bank, |s| s.archive);
    rd16s(c, header + HEADER_COUNT)
}

// --- The animation map. ------------------------------------------------------------------------

/// `GameAnimMap* GameAnimMap_ctor(GameAnimMap* this)` (0x314d98): publish the map.
pub fn game_anim_map_ctor(c: &mut Cpu, this: u32) -> u32 {
    c.object::<GameAnimMap>(this);
    wr32(c, GAME_ANIM_MAP, this);
    this
}

/// `GameAnimMap::~GameAnimMap(int flags)` (0x314db0): unpublish the map and free `this` when
/// flag bit 0 is set.
pub fn game_anim_map_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, GAME_ANIM_MAP, 0);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `int GameAnimMap_CompareNameIndex(int* a, int* b)` (0x314d60): the `qsort` comparator over
/// the hash table at `gp + 0xd88`, ordering the indices by hash; -1 when `*a` has the smaller
/// hash, else 1 (also for equal hashes).
pub fn game_anim_map_compare_name_index(c: &mut Cpu, a: u32, b: u32) -> i32 {
    let ia = rd32(c, a);
    let ib = rd32(c, b);
    let hashes = rd32(c, SORT_HASHES);
    let ha = rd32(c, ia.wrapping_shl(2).wrapping_add(hashes));
    let hb = rd32(c, ib.wrapping_shl(2).wrapping_add(hashes));
    if ha < hb { -1 } else { 1 }
}

/// `void GameAnimMap_BuildNameIndex(GameAnimMap* this)` (0x314dd8): hash the 0x206 fixed
/// animation names into the map, fill the order with their indices, sort the order by hash
/// (natively, as `qsort` with the comparator did; `gp + 0xd88` ends 0) and clear the handles.
pub fn game_anim_map_build_name_index(c: &mut Cpu, this: u32) -> R<()> {
    for i in 0..ANIM_COUNT {
        let name = rd32(c, NAME_TABLE + 4 * i);
        let hash = gcall(c, STR_HASH, [name])?;
        with_game_anim_map(c, this, |m| {
            m.sort[i as usize] = i;
            m.hashes[i as usize] = hash;
        });
    }
    with_game_anim_map(c, this, |m| {
        let hashes = m.hashes;
        // EA's comparator never answers equal: ties order as `bsd_qsort` leaves them.
        bsd_qsort(&mut m.sort, &mut |a, b| {
            if hashes[*a as usize] < hashes[*b as usize] {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        });
        m.map = [0xffff_ffff; NUM_GAME_ANIMS];
    });
    wr32(c, SORT_HASHES, 0);
    Ok(())
}

/// `int GameAnimMap_FindHash(GameAnimMap* this, u32 hash)` (0x314e88): binary search of the
/// order (indices sorted by hash) for `hash`; the animation's index, or -1.
pub fn game_anim_map_find_hash(c: &mut Cpu, this: u32, hash: u32) -> i32 {
    let mut lo: i32 = 0;
    let mut hi: i32 = ANIM_COUNT as i32;
    loop {
        let mid = (lo + hi) / 2;
        let (index, found) = read_game_anim_map(c, this, |m| {
            let index = m.sort[mid as usize];
            (index, m.hashes.get(index as usize).copied())
        });
        // An index past the table reads the words behind it, as before.
        let found = found.unwrap_or_else(|| rd32(c, this.wrapping_add(index.wrapping_shl(2))));
        if hash == found {
            return index as i32;
        }
        if hash < found {
            hi = mid;
        } else {
            lo = mid + 1;
        }
        if lo >= hi {
            return -1;
        }
    }
}

/// `void GameAnimMap_SetHandle(GameAnimMap* this, u32 hash, void* value)` (0x314ef0): store
/// `value` in the handle of the animation named `hash`, when there is one. `a3` is the entry
/// `a3` (the lookup is called with the registers as they stand).
pub fn game_anim_map_set_handle(c: &mut Cpu, this: u32, hash: u32, value: u32, _a3: u32) -> R<()> {
    let index = call_find_hash(c, this, hash)? as i32;
    if index >= 0 {
        let stored = with_game_anim_map(c, this, |m| match m.map.get_mut(index as usize) {
            Some(slot) => {
                *slot = value;
                true
            }
            None => false,
        });
        if !stored {
            let handle = this
                .wrapping_add((index as u32).wrapping_shl(2))
                .wrapping_add(0x1030);
            wr32(c, handle, value);
        }
    }
    Ok(())
}

/// `void GameAnimMap_RegisterBank(GameAnimMap* this, int kind, AnimBank* bank)` (0x314f30): for
/// each entry `i` of the bank (the count is re-read every round), set the handle of the entry's
/// hash to `(kind & 0xff) | i << 8`.
pub fn game_anim_map_register_bank(c: &mut Cpu, this: u32, kind: u32, bank: u32) -> R<()> {
    let kind = kind & 0xff;
    let mut i: i32 = 0;
    if bank_count(c, bank) > 0 {
        loop {
            let entries = read_source(c, bank, |s| s.anims);
            let hash = rd32(c, entries.wrapping_add((i as u32).wrapping_mul(ENTRY_SIZE)));
            let handle = kind | ((i as u32) << 8);
            i += 1;
            call_set_handle(c, this, hash, handle, 0)?;
            if i >= bank_count(c, bank) {
                break;
            }
        }
    }
    Ok(())
}

/// `void GameAnimMap_UnregisterBank(GameAnimMap* this, AnimBank* bank)` (0x314fe8): reset the
/// handle of every entry of the bank (the count is re-read every round) to `D_004A5950`.
pub fn game_anim_map_unregister_bank(c: &mut Cpu, this: u32, bank: u32) -> R<()> {
    let mut i: i32 = 0;
    if bank_count(c, bank) > 0 {
        loop {
            let entries = read_source(c, bank, |s| s.anims);
            let hash = rd32(c, entries.wrapping_add((i as u32).wrapping_mul(ENTRY_SIZE)));
            let unset = rd32(c, UNSET_HANDLE);
            i += 1;
            call_set_handle(c, this, hash, unset, 0)?;
            if i >= bank_count(c, bank) {
                break;
            }
        }
    }
    Ok(())
}

// --- The model archive. -------------------------------------------------------------------------

/// `void* MdfFile_CreateModel(MdfFile* this, int index)` (0x314cb0): name a new model after the
/// record (`sprintf` into lent memory), allocate the record plus its extra data under that
/// name, copy the 0x60-byte record and unpack the extra data behind it (when there is any).
/// Returns the new model.
pub fn mdf_file_create_model(c: &mut Cpu, this: u32, index: i32) -> R<u32> {
    let offset = (index as u32).wrapping_mul(MODEL_SIZE);
    // The name the allocator gets.
    let model = lend(c, NAME_LENT, |c, name| {
        let record = rd32(c, this + MDF_MODELS).wrapping_add(offset);
        gcall(c, SPRINTF, [name, MODEL_NAME_FORMAT, record])?;
        let record = rd32(c, this + MDF_MODELS).wrapping_add(offset);
        let size = rd32(c, record + MODEL_EXTRA_SIZE).wrapping_add(MODEL_SIZE);
        ssx3_game_mem::allocate::call_operator_new_named_a(c, size, name, MODEL_ALLOC_FLAGS, 0)
    })?;
    let record = rd32(c, this + MDF_MODELS).wrapping_add(offset);
    ssx3_game_libc::mem::call_ea_mem_copy(c, model, record, MODEL_SIZE)?;
    let record = rd32(c, this + MDF_MODELS).wrapping_add(offset);
    if rd32(c, record + MODEL_EXTRA_SIZE) != 0 {
        let packed = rd32(c, this + MDF_SECOND).wrapping_add(rd32(c, record + MODEL_EXTRA_OFFSET));
        gcall(c, EAC_UNPACK, [packed, model.wrapping_add(MODEL_SIZE)])?;
    }
    Ok(model)
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_create_model(c: &mut Cpu) {
    adapt(c, e_create_model)
}

fn e_create_model(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mdf_file_create_model(c, a.w(0), a.w(1) as i32)?))
}

fn a_compare_name_index(c: &mut Cpu) {
    adapt(c, e_compare_name_index)
}

fn e_compare_name_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        game_anim_map_compare_name_index(c, a.w(0), a.w(1)) as u32,
    ))
}

fn a_ctor(c: &mut Cpu) {
    adapt(c, e_ctor)
}

fn e_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(game_anim_map_ctor(c, a.w(0))))
}

fn a_dtor(c: &mut Cpu) {
    adapt(c, e_dtor)
}

fn e_dtor(c: &mut Cpu, a: &Args) -> Done {
    game_anim_map_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_build_name_index(c: &mut Cpu) {
    adapt(c, e_build_name_index)
}

fn e_build_name_index(c: &mut Cpu, a: &Args) -> Done {
    game_anim_map_build_name_index(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_find_hash(c: &mut Cpu) {
    adapt(c, e_find_hash)
}

fn e_find_hash(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(game_anim_map_find_hash(c, a.w(0), a.w(1)) as u32))
}

fn a_set_handle(c: &mut Cpu) {
    adapt(c, e_set_handle)
}

fn e_set_handle(c: &mut Cpu, a: &Args) -> Done {
    game_anim_map_set_handle(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_register_bank(c: &mut Cpu) {
    adapt(c, e_register_bank)
}

fn e_register_bank(c: &mut Cpu, a: &Args) -> Done {
    game_anim_map_register_bank(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_unregister_bank(c: &mut Cpu) {
    adapt(c, e_unregister_bank)
}

fn e_unregister_bank(c: &mut Cpu, a: &Args) -> Done {
    game_anim_map_unregister_bank(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// MdfFile_CreateModel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_create_model(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314cb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_create_model)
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
        let r = mdf_file_create_model(c, x0, x1 as i32);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameAnimMap_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314d98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ctor)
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
        let r = game_anim_map_ctor(c, x0);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameAnimMap_BuildNameIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_build_name_index(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314dd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_build_name_index)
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
        let r = game_anim_map_build_name_index(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameAnimMap_SetHandle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_handle(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314ef0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_handle)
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
        let r = game_anim_map_set_handle(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameAnimMap_RegisterBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_register_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314f30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_register_bank)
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
        let r = game_anim_map_register_bank(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameAnimMap_UnregisterBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unregister_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314fe8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_unregister_bank)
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
        let r = game_anim_map_unregister_bank(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameAnimMap_FindHash called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_hash(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00314e88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_hash)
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
        let r = game_anim_map_find_hash(c, x0, x1);
        set_ret(c, r as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_4cb0, a_create_model, "MdfFile_CreateModel"),
    (
        0x0031_4d60,
        a_compare_name_index,
        "GameAnimMap_CompareNameIndex",
    ),
    (0x0031_4d98, a_ctor, "GameAnimMap_ctor"),
    (0x0031_4db0, a_dtor, "GameAnimMap_dtor"),
    (
        0x0031_4dd8,
        a_build_name_index,
        "GameAnimMap_BuildNameIndex",
    ),
    (0x0031_4e88, a_find_hash, "GameAnimMap_FindHash"),
    (0x0031_4ef0, a_set_handle, "GameAnimMap_SetHandle"),
    (0x0031_4f30, a_register_bank, "GameAnimMap_RegisterBank"),
    (0x0031_4fe8, a_unregister_bank, "GameAnimMap_UnregisterBank"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 120;
    /// The gate of the fake callees (the real bodies run when it is off) and where the wrappers
    /// store `v0`.
    const GATE: u32 = DATA + 0x5800;
    const MAGIC: u32 = 0x5d00_0006;
    // `GameAnimMap` offsets, and a bank's.
    const MAP_HASHES: u32 = 0x0;
    const MAP_ORDER: u32 = 0x818;
    const MAP_HANDLES: u32 = 0x1030;
    const BANK_HEADER: u32 = 0x4;
    const BANK_ENTRIES: u32 = 0x8;
    const RES: u32 = DATA + 0x5808;
    /// The memory the faked allocator hands out.
    const NEWMEM: u32 = DATA + 0x4000;
    /// The map, a bank with its header and entries, the file, its models and second section.
    const MAP: u32 = DATA + 0x10000;
    const BANK: u32 = DATA + 0x200;
    const BHDR: u32 = DATA + 0x300;
    const ENTRIES: u32 = DATA + 0x400;
    const FILE: u32 = DATA + 0x100;
    const MODELS: u32 = DATA + 0x1000;
    const SECOND: u32 = DATA + 0x2000;
    /// The names (8 bytes each) of the name-index fixture.
    const NAMES: u32 = DATA + 0x20000;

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
    /// others are zero (the old bodies pass entry registers on to their callees, which the call
    /// log compares).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_mapped(typed, entry, seeds, fakes::kernel_map, fix);
    }

    fn run_mapped(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d06_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------
    //
    // They only set `v0`, and leave `a1..a3` zero on return (a real callee leaves them dead; the
    // old bodies' next call would see that residue, the typed calls pass zero).

    fn finish(c: &mut Cpu, v0: u32) {
        c.g[V0][0] = sx(v0);
        for r in [A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fk_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        finish(c, NEWMEM);
    }

    fn fk_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        finish(c, 0);
    }

    /// `StrHash`: FNV-1a over the string's bytes (at most 32).
    fn fk_str_hash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let s = c.g[A0][0] as u32;
        let mut h: u32 = 0x811c_9dc5;
        for k in 0..32 {
            let b = c.bus.read8(s + k);
            if b == 0 {
                break;
            }
            h = (h ^ b as u32).wrapping_mul(0x0100_0193);
        }
        finish(c, h);
    }

    fn fk_unpack(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        finish(c, 0);
    }

    /// `EA_MemCopy`: copies `a2` bytes (at most 0x100).
    fn fk_mem_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let (d, s, n) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        for k in 0..n.min(0x100) {
            let b = c.bus.read8(s.wrapping_add(k));
            c.bus.write8(d.wrapping_add(k), b);
        }
        finish(c, d);
    }

    fn fk_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        finish(c, 0);
    }

    /// `SetHandle`, for the two bank walkers (its own test leaves the gate off).
    fn fk_set_handle(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        finish(c, 0);
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 7] = [
            (0x0031_7e30, fk_new),
            (0x0031_7e50, fk_delete),
            (0x0031_7670, fk_str_hash),
            (0x003b_47f8, fk_unpack),
            (0x003e_6574, fk_mem_copy),
            (0x0041_7828, fk_sprintf),
            (0x0031_4ef0, fk_set_handle),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// The hash of position `m` of a [`sorted_map`].
    fn nth(start: u32, m: u32) -> u32 {
        start + m * 0x0030_0000
    }

    /// A map whose 0x206 hashes ascend along the order: the `m`th hash (from `start`, 0x300000
    /// apart) belongs to index `(5 m + k) mod 0x206` (a permutation, as 5 and 0x206 are coprime).
    fn sorted_map(c: &mut Cpu, k: u32, start: u32) {
        for m in 0..ANIM_COUNT {
            let index = (5 * m + k) % ANIM_COUNT;
            put32(c, MAP + MAP_ORDER + 4 * m, index);
            put32(c, MAP + MAP_HASHES + 4 * index, nth(start, m));
        }
    }

    /// A query: a hit (first, last, any), a miss between two hashes, below and above all.
    fn query(r: &mut Rng, start: u32) -> u32 {
        let m = r.next_u32() % ANIM_COUNT;
        match r.next_u32() % 7 {
            0 => nth(start, 0),
            1 => nth(start, ANIM_COUNT - 1),
            2 | 3 => nth(start, m),
            4 => nth(start, m) + 1,
            5 => start.wrapping_sub(1),
            _ => nth(start, ANIM_COUNT - 1) + 1,
        }
    }

    /// Starts that put the hashes below, across and above 0x80000000.
    const STARTS: [u32; 4] = [0, 0x3000_0000, 0x7000_0000, 0x9e00_0000];

    /// Hash ties (the comparator answers 1), smaller, larger, hashes with the top bit set (an
    /// unsigned compare), the same index on both sides.
    #[test]
    fn compare_name_index_boundary() {
        store_v0!(t, a_compare_name_index);
        run(t, 0x0031_4d60, SEEDS, &|c, r, _| {
            let table = DATA + 0x2000;
            put32(c, SORT_HASHES, table);
            for i in 0..8 {
                let v = pick(r, &[0, 5, 5, 0x8000_0000, 0xffff_ffff, 7, 0x7fff_ffff]);
                put32(c, table + 4 * i, v);
            }
            put32(c, DATA + 0x100, r.next_u32() % 8);
            put32(c, DATA + 0x104, r.next_u32() % 8);
            args(c, &[DATA + 0x100, DATA + 0x104]);
        });
    }

    /// Any previous map; `this` comes back.
    #[test]
    fn ctor_boundary() {
        store_v0!(t, a_ctor);
        run(t, 0x0031_4d98, SEEDS, &|c, r, _| {
            put32(c, GAME_ANIM_MAP, r.next_u32());
            args(c, &[MAP]);
        });
    }

    /// Flag bit 0 clear (no delete) and set (delete with `this` and 1), other bits set or not.
    #[test]
    fn dtor_boundary() {
        run(a_dtor, 0x0031_4db0, SEEDS, &|c, r, _| {
            arm(c);
            put32(c, GAME_ANIM_MAP, r.next_u32());
            let flags = pick(r, &[0, 1, 2, 3, 0x1234_5678, 0xffff_ffff]);
            args(c, &[MAP, flags]);
        });
    }

    /// The 0x206 names (distinct short strings, a few equal, so equal hashes tie): the hash
    /// words, the order, the comparator table word cleared after the sort, the handle table
    /// cleared (the map starts with random words). The old side runs the real `qsort` (with the
    /// guest comparator) and `memset`, which the typed side replaced by the native sort and a
    /// typed fill: their calls are not compared, their effects are (the order of equal hashes
    /// too).
    #[test]
    fn build_name_index_boundary() {
        /// The old side's `qsort` (and the comparator calls under it) and `memset`.
        fn without_the_sort(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
            match r[0] as u32 {
                0x0041_8ef8 | 0x0031_4d60 | 0x0041_6210 => fakes::Map::Drop(0),
                _ => fakes::kernel_map(c, r),
            }
        }
        run_mapped(
            a_build_name_index,
            0x0031_4dd8,
            40,
            without_the_sort,
            &|c, r, _| {
                arm(c);
                for i in 0..ANIM_COUNT {
                    let s = NAMES + 8 * i;
                    put32(c, NAME_TABLE + 4 * i, s);
                    let v = if i % 50 == 0 {
                        0x0061_6161
                    } else {
                        0x0061_6161 + (i << 8)
                    };
                    put32(c, s, v | 0x0100_0000);
                    put32(c, s + 4, 0);
                }
                for k in 0..0x612u32 {
                    put32(c, MAP + 4 * k, r.next_u32());
                }
                put32(c, SORT_HASHES, r.next_u32());
                args(c, &[MAP]);
            },
        );
    }

    /// Hits at the first, last and other positions of the order (a permuted order), misses
    /// between, below and above, hashes straddling 0x80000000.
    #[test]
    fn find_hash_boundary() {
        store_v0!(t, a_find_hash);
        run(t, 0x0031_4e88, 250, &|c, r, _| {
            let start = pick(r, &STARTS);
            let k = r.next_u32() % ANIM_COUNT;
            sorted_map(c, k, start);
            let q = query(r, start);
            args(c, &[MAP, q]);
        });
    }

    /// A hit (the handle is stored at the found index) and a miss (nothing is stored); the real
    /// lookup runs, so the call log has its arguments (`a2` is the value).
    #[test]
    fn set_handle_boundary() {
        run(a_set_handle, 0x0031_4ef0, 250, &|c, r, _| {
            let start = pick(r, &STARTS);
            let k = r.next_u32() % ANIM_COUNT;
            sorted_map(c, k, start);
            for h in 0..ANIM_COUNT {
                put32(c, MAP + MAP_HANDLES + 4 * h, 0xffff_ffff);
            }
            let q = query(r, start);
            let value = r.next_u32() | 0x1000;
            args(c, &[MAP, q, value]);
        });
    }

    /// A bank of 0 to 5 entries (or a negative halfword count) at `ENTRIES`, random hashes.
    fn bank(c: &mut Cpu, r: &mut Rng) {
        let count = pick(r, &[0, 1, 2, 3, 5, 0xffff, 0x8000]);
        put32(c, BANK + BANK_HEADER, BHDR);
        c.bus.write16(BHDR + HEADER_COUNT, count as u16);
        put32(c, BANK + BANK_ENTRIES, ENTRIES);
        for i in 0..6 {
            put32(c, ENTRIES + ENTRY_SIZE * i, r.next_u32());
        }
    }

    /// Empty, negative (halfword 0xffff, 0x8000) and several entries; kinds with and without
    /// bits above the low byte; one `SetHandle` call per entry with `kind | i << 8`.
    #[test]
    fn register_bank_boundary() {
        run(a_register_bank, 0x0031_4f30, SEEDS, &|c, r, _| {
            arm(c);
            bank(c, r);
            let wide = r.next_u32();
            let kind = pick(r, &[0, 1, 3, 0xff, 0x1ab, wide]);
            args(c, &[MAP, kind, BANK]);
        });
    }

    /// As `register_bank`; every call stores the word at `D_004A5950`.
    #[test]
    fn unregister_bank_boundary() {
        run(a_unregister_bank, 0x0031_4fe8, SEEDS, &|c, r, _| {
            arm(c);
            bank(c, r);
            put32(c, UNSET_HANDLE, r.next_u32());
            args(c, &[MAP, BANK]);
        });
    }

    /// Records with and without extra data (the unpack is made or not), the indices -1 to 3, a
    /// random record copied to the faked allocator's block.
    #[test]
    fn create_model_boundary() {
        store_v0!(t, a_create_model);
        run(t, 0x0031_4cb0, SEEDS, &|c, r, _| {
            arm(c);
            put32(c, FILE + MDF_MODELS, MODELS);
            put32(c, FILE + MDF_SECOND, SECOND);
            for i in 0..5u32 {
                let rec = MODELS + MODEL_SIZE * i - MODEL_SIZE;
                for w in 0..24 {
                    put32(c, rec + 4 * w, r.next_u32());
                }
                put32(c, rec + MODEL_EXTRA_SIZE, pick(r, &[0, 0x40, 0x1000]));
                put32(c, rec + MODEL_EXTRA_OFFSET, r.next_u32() & 0xfff);
            }
            let index = pick(r, &[0xffff_ffff, 0, 1, 2, 3]);
            args(c, &[FILE, index]);
        });
    }
}
