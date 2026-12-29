//! `bedbreward` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-bedbreward-1`): the rewards-file lifecycle helpers, the back-end option reset, the
//! pre-race/race/post-race singleton purges, the back-end static ctor/dtor trampolines, the camera
//! algorithm list ctor/dtor and the `cBXString` C-string assign.
//!
//! The rewards-file record and the camera algorithm list stay in guest RAM at their real layouts
//! (the named offsets below). Calls into code that is still register-level stay `call_full` calls
//! by address with whole 64-bit argument lanes, so the call logs match the generated bodies' (the
//! same-unit calls `BE_StaticInitDestroy`, `RewardsFile_Parse` and `AlgorithmList_Clear` included).
//! The `gp`-relative singletons and `SSXApp` chains are read at their original points across calls.
//!
//! Floats: none. Kernel services: none. No function here is held.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the stale
//! argument registers the old bodies leave for callees that do not read them, `v0` leftovers of the
//! void functions, and the private stack copies/restores.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cBERewardDB_init`'s file helpers and front-end bolt-file manager calls.
const BXFILE_SIZE: u32 = 0x0031_7f60;
const OPERATOR_NEW_TAG: u32 = 0x0031_7e30;
const FILE_LOAD: u32 = 0x003e_1bb8;
const REWARDS_PARSE: u32 = 0x0015_a818;
const REQUEST_FILE: u32 = 0x0019_da10;
const RELEASE_FILE: u32 = 0x0019_dc20;
const FREE_FILE: u32 = 0x0019_d4b8;
const IS_FILE_LOADED: u32 = 0x0019_e238;
const DETACH_FILE: u32 = 0x0019_e330;
/// `cMemMan_free(p)`.
const MEM_FREE: u32 = 0x0031_7e98;
/// `EA_MemSet(dst, value, size)` (`MEM_fill`).
const EA_MEM_SET: u32 = 0x003e_6448;
/// `operator delete(p)`.
const OPERATOR_DELETE: u32 = 0x0031_7e50;
/// `BE_StaticInitDestroy(init, 0xffff)`.
const BE_STATIC_INIT_DESTROY: u32 = 0x0015_b028;
/// `AlgorithmList_Clear(list)`.
const ALGORITHM_LIST_CLEAR: u32 = 0x0015_cb08;
/// `strlen(str)`.
const STRLEN: u32 = 0x0041_6810;
/// `cBXString_InitFromCString(self, len, str)`.
const BXSTRING_INIT_FROM_CSTRING: u32 = 0x0031_83d8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp - off` globals (`GP_BASE` is `0x004a_30f0`).
const G_WORLD: u32 = 0x848;
const G_REWARDS_FILE: u32 = 0x1e80;
/// The singleton pointers cleared by the three `purgeState` wrappers.
const G_PRE_RACE_STATE: u32 = 0x1e98;
const G_POST_RACE_STATE: u32 = 0x1e9c;
const G_RACE_STATE: u32 = 0x1ec4;

/// `SSXApp->RealFE` (`world + 0x7c`) and its bolt-file manager (`+0x1a70`).
const WORLD_REAL_FE: u32 = 0x7c;
const REAL_FE_BOLT_MANAGER: u32 = 0x1a70;

/// The rewards-file record (`sBEDB_0015AE00`, 0x50 bytes): the handle at `+0` and the loaded
/// buffer at `+4`, then the eight list pointers and their counts. `+0x28` (`mpStrings`) is left
/// untouched by the old unload body; `+0x4c` is its unnamed last word (`f4C` in peak3).
const RF_HANDLE: u32 = 0x00;
const RF_DATA: u32 = 0x04;
const RF_TROPHIES: u32 = 0x08;
const RF_MEDALS: u32 = 0x0c;
const RF_PEAK_PASSES: u32 = 0x10;
const RF_POSTERS: u32 = 0x14;
const RF_TRADING_CARDS: u32 = 0x18;
const RF_CONCEPT_ARTS: u32 = 0x1c;
const RF_TOYS: u32 = 0x20;
const RF_VIDEOS: u32 = 0x24;
const RF_NUM_TROPHIES: u32 = 0x2c;
const RF_NUM_MEDALS: u32 = 0x30;
const RF_NUM_PEAK_PASSES: u32 = 0x34;
const RF_NUM_POSTERS: u32 = 0x38;
const RF_NUM_TRADING_CARDS: u32 = 0x3c;
const RF_NUM_CONCEPT_ARTS: u32 = 0x40;
const RF_NUM_TOYS: u32 = 0x44;
const RF_NUM_VIDEOS: u32 = 0x48;
const RF_F4C: u32 = 0x4c;
const RF_HANDLE_NONE: u32 = 0xffff_ffff;

/// `cBERules_mRules`: the 0x20-byte option state cleared by `BE_ClearOptionState5308b8`.
const BE_RULES: u32 = 0x0053_08b8;
const BE_RULES_SIZE: u32 = 0x20;

/// The allocation tag `operator_new__FUi` receives (`D_0045AB78`).
const REWARDS_FILE_ALLOC_TAG: u64 = 0x0045_ab78;
/// The bolt-file manager asks for bank 0, priority 10, with mode in the fifth argument.
const REQUEST_PRIORITY: u64 = 0xa;

// --- Helpers. ----------------------------------------------------------------------------------

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A word at `gp - off`, sign-extended as `lw` leaves it.
fn gp_word(c: &mut Cpu, off: u32) -> u64 {
    c.lw((c.g[GP][0] as u32).wrapping_sub(off))
}

/// `*(SSXApp->RealFE->mBoltFileManager)` from a loaded world pointer.
fn sound_object(c: &mut Cpu, world: u64) -> u64 {
    let slot = c.lw((world as u32).wrapping_add(WORLD_REAL_FE)) as u32;
    sx(slot.wrapping_add(REAL_FE_BOLT_MANAGER))
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Reward database. ------------------------------------------------------------------------

/// `void RewardsFile_Unload(RewardsFile* self)` (0x15ae00): when the handle is non-negative,
/// release and free it on the front end's bolt-file manager; free the loaded data buffer when it
/// is non-zero; then mark the record unloaded (`+0` becomes `-1`, `+4..+0x4c` become zero except
/// `+0x28`). The handle is re-read between the two manager calls and the data word is read after
/// the handle branch, as in the old body.
pub fn rewards_file_unload(c: &mut Cpu, this: u64) -> R<()> {
    let at = this as u32;
    let handle = c.lw(at);
    if (handle as i64) >= 0 {
        let world = gp_word(c, G_WORLD);
        let snd = sound_object(c, world);
        call_full(c, RELEASE_FILE, [snd, 0, handle, 0, 0, 0, 0, 0])?;
        let handle = c.lw(at);
        call_full(c, FREE_FILE, [snd, 0, handle, 0, 0, 0, 0, 0])?;
    }
    let data = c.lw(at.wrapping_add(RF_DATA));
    if data != 0 {
        call_full(c, MEM_FREE, [data, 0, 0, 0, 0, 0, 0, 0])?;
    }
    wr32(c, at.wrapping_add(RF_F4C), 0);
    wr32(c, at.wrapping_add(RF_HANDLE), RF_HANDLE_NONE);
    for off in [
        RF_DATA,
        RF_TROPHIES,
        RF_MEDALS,
        RF_PEAK_PASSES,
        RF_POSTERS,
        RF_TRADING_CARDS,
        RF_CONCEPT_ARTS,
        RF_TOYS,
        RF_VIDEOS,
        RF_NUM_TROPHIES,
        RF_NUM_MEDALS,
        RF_NUM_PEAK_PASSES,
        RF_NUM_POSTERS,
        RF_NUM_TRADING_CARDS,
        RF_NUM_CONCEPT_ARTS,
        RF_NUM_TOYS,
        RF_NUM_VIDEOS,
    ] {
        wr32(c, at.wrapping_add(off), 0);
    }
    Ok(())
}

/// `void RewardsFile_Load(RewardsFile** out, int async)` (0x15ad58): with whole 64-bit `async`
/// zero, size and allocate the rewards file, read it into the buffer, parse it into `*out` and
/// mark the record `-1`; otherwise request it asynchronously from the bolt-file manager and store
/// the returned id in `*out`. The file-name global is re-read after the allocation call.
pub fn rewards_file_load(c: &mut Cpu, out: u64, async_mode: u64) -> R<()> {
    if async_mode == 0 {
        let file = gp_word(c, G_REWARDS_FILE);
        let size = call_full(c, BXFILE_SIZE, [file, 0, 0, 0, 0, 0, 0, 0])?;
        let buf = call_full(
            c,
            OPERATOR_NEW_TAG,
            [size, REWARDS_FILE_ALLOC_TAG, 0, 0, 0, 0, 0, 0],
        )?;
        let file = gp_word(c, G_REWARDS_FILE);
        call_full(c, FILE_LOAD, [file, buf, size, 0, 0, 0, 0, 0])?;
        call_full(c, REWARDS_PARSE, [out, buf, 0, 0, 0, 0, 0, 0])?;
        wr32(c, out as u32, RF_HANDLE_NONE);
    } else {
        let world = gp_word(c, G_WORLD);
        let snd = sound_object(c, world);
        let file = gp_word(c, G_REWARDS_FILE);
        let id = call_full(
            c,
            REQUEST_FILE,
            [snd, 0, file, REQUEST_PRIORITY, async_mode, 0, 0, 0],
        )?;
        wr32(c, out as u32, id as u32);
    }
    Ok(())
}

/// `void RewardsFile_PollLoad(RewardsFile* self)` (0x15aec0): when the handle is non-negative
/// and the front end reports the file loaded, detach its data, parse it into `self`, release the
/// request and mark the handle `-1`. The handle is re-read before each operation that uses it.
pub fn rewards_file_poll_load(c: &mut Cpu, this: u64) -> R<()> {
    let at = this as u32;
    let handle = c.lw(at);
    let world = gp_word(c, G_WORLD);
    if (handle as i64) >= 0 {
        let snd = sound_object(c, world);
        let loaded = call_full(c, IS_FILE_LOADED, [snd, 0, handle, 0, 0, 0, 0, 0])?;
        if loaded != 0 {
            let handle = c.lw(at);
            let data = call_full(c, DETACH_FILE, [snd, 0, handle, 0, 0, 0, 0, 0])?;
            call_full(c, REWARDS_PARSE, [this, data, 0, 0, 0, 0, 0, 0])?;
            let handle = c.lw(at);
            call_full(c, RELEASE_FILE, [snd, 0, handle, 0, 0, 0, 0, 0])?;
            wr32(c, at, RF_HANDLE_NONE);
        }
    }
    Ok(())
}

// --- Back-end singletons and option state. ---------------------------------------------------

/// `void BE_ClearOptionState5308b8(void)` (0x15c228): clear the 0x20-byte option state at
/// `0x0053_08b8` with `EA_MemSet`.
pub fn be_clear_option_state(c: &mut Cpu) -> R<()> {
    call_full(
        c,
        EA_MEM_SET,
        [BE_RULES as u64, 0, BE_RULES_SIZE as u64, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// Shared body of the three `purgeState` wrappers: load singleton `gp - gp_off`, delete it, then
/// clear the global (at the `gp` in force after the delete call, as the old body does).
fn destroy_instance(c: &mut Cpu, gp_off: u32) -> R<()> {
    let at = (c.g[GP][0] as u32).wrapping_sub(gp_off);
    let p = c.lw(at);
    call_full(c, OPERATOR_DELETE, [p, 0, 0, 0, 0, 0, 0, 0])?;
    let at = (c.g[GP][0] as u32).wrapping_sub(gp_off);
    wr32(c, at, 0);
    Ok(())
}

/// `void BEPreRace_DestroyInstance(void)` (0x15c830): delete and clear `gp - 0x1e98`.
pub fn be_pre_race_destroy_instance(c: &mut Cpu) -> R<()> {
    destroy_instance(c, G_PRE_RACE_STATE)
}

/// `void BERace_Destroy(void)` (0x15c870): delete and clear `gp - 0x1ec4`. The typed
/// race state is written back and dropped first, so the delete sees its guest bytes.
pub fn be_race_destroy(c: &mut Cpu) -> R<()> {
    let at = (c.g[GP][0] as u32).wrapping_sub(G_RACE_STATE);
    let p = c.lw(at) as u32;
    c.release_object(p);
    destroy_instance(c, G_RACE_STATE)
}

/// `void BEPostRace_DestroyInstance(void)` (0x15c8b0): delete and clear `gp - 0x1e9c`.
pub fn be_post_race_destroy_instance(c: &mut Cpu) -> R<()> {
    destroy_instance(c, G_POST_RACE_STATE)
}

/// `void BE_GlobalCtors(void)` (0x15c8f0): `BE_StaticInitDestroy(1, 0xffff)`.
pub fn be_global_ctors(c: &mut Cpu) -> R<()> {
    call_full(c, BE_STATIC_INIT_DESTROY, [1, 0xffff, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void BE_GlobalDtors(void)` (0x15c910): `BE_StaticInitDestroy(0, 0xffff)`.
pub fn be_global_dtors(c: &mut Cpu) -> R<()> {
    call_full(c, BE_STATIC_INIT_DESTROY, [0, 0xffff, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Camera algorithm list. ------------------------------------------------------------------

/// `AlgorithmList* AlgorithmList_ctor(AlgorithmList* self)` (0x15c930): clear the head and length
/// words and return the whole incoming `self` (the old body returns all 64 bits).
pub fn algorithm_list_ctor(c: &mut Cpu, this: u64) -> u64 {
    let at = this as u32;
    wr32(c, at, 0);
    wr32(c, at.wrapping_add(4), 0);
    this
}

/// `void AlgorithmList_dtor(AlgorithmList* list, uint flags)` (0x15c940): clear the list, then
/// delete it when bit 0 of the whole 64-bit `flags` is set.
pub fn algorithm_list_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    call_full(c, ALGORITHM_LIST_CLEAR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    if flags & 1 != 0 {
        call_full(c, OPERATOR_DELETE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cBXString. ------------------------------------------------------------------------------

/// `cBXString* cBXString_assign_cstr(cBXString* self, const char* str)` (0x3184e8): with a null
/// `str` assign length 0, otherwise take `strlen(str)`; pass `(self, len, str)` to
/// `cBXString_InitFromCString` and return the whole incoming `self`.
pub fn c_bx_string_assign_cstr(c: &mut Cpu, this: u64, str: u64) -> R<u64> {
    let len = if str == 0 {
        0
    } else {
        call_full(c, STRLEN, [str, 0, 0, 0, 0, 0, 0, 0])?
    };
    call_full(
        c,
        BXSTRING_INIT_FROM_CSTRING,
        [this, len, str, 0, 0, 0, 0, 0],
    )?;
    Ok(this)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rewards_file_unload(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rewards_file_unload(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_be_clear_option_state_5308b8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_clear_option_state(c);
    done_void(c, ra, r);
}

fn a_be_pre_race_destroy_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_pre_race_destroy_instance(c);
    done_void(c, ra, r);
}

fn a_be_race_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_race_destroy(c);
    done_void(c, ra, r);
}

fn a_be_post_race_destroy_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_post_race_destroy_instance(c);
    done_void(c, ra, r);
}

fn a_be_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_global_ctors(c);
    done_void(c, ra, r);
}

fn a_be_global_dtors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_global_dtors(c);
    done_void(c, ra, r);
}

fn a_algorithm_list_ctor(c: &mut Cpu) {
    let v = algorithm_list_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_algorithm_list_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = algorithm_list_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_bx_string_assign_cstr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_bx_string_assign_cstr(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_rewards_file_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rewards_file_load(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_rewards_file_poll_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rewards_file_poll_load(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// BE_ClearOptionState5308b8 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_clear_option_state_5308b8(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015c228;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_clear_option_state_5308b8)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_clear_option_state(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cBXString_assign_cstr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_bx_string_assign_cstr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003184e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_bx_string_assign_cstr)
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
        let r = c_bx_string_assign_cstr(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AlgorithmList_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_algorithm_list_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015c930;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_algorithm_list_ctor)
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
        let v = algorithm_list_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        c.g[V0][0] = v;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AlgorithmList_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_algorithm_list_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015c940;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_algorithm_list_dtor)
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
        let r = algorithm_list_dtor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0015_ae00, a_rewards_file_unload, "RewardsFile_Unload"),
    (
        0x0015_c228,
        a_be_clear_option_state_5308b8,
        "BE_ClearOptionState5308b8",
    ),
    (
        0x0015_c830,
        a_be_pre_race_destroy_instance,
        "BEPreRace_DestroyInstance",
    ),
    (0x0015_c870, a_be_race_destroy, "BERace_Destroy"),
    (
        0x0015_c8b0,
        a_be_post_race_destroy_instance,
        "BEPostRace_DestroyInstance",
    ),
    (0x0015_c8f0, a_be_global_ctors, "BE_GlobalCtors"),
    (0x0015_c910, a_be_global_dtors, "BE_GlobalDtors"),
    (0x0015_c930, a_algorithm_list_ctor, "AlgorithmList_ctor"),
    (0x0015_c940, a_algorithm_list_dtor, "AlgorithmList_dtor"),
    (
        0x0031_84e8,
        a_c_bx_string_assign_cstr,
        "cBXString_assign_cstr",
    ),
    (0x0015_ad58, a_rewards_file_load, "RewardsFile_Load"),
    (
        0x0015_aec0,
        a_rewards_file_poll_load,
        "RewardsFile_PollLoad",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_game_base::race::BERace;

    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `bedbreward`).
    const GATE: u32 = DATA + 0x3020;
    const MAGIC: u32 = 0x5e23_0003;

    /// Private fixture range: DATA + 0x780000 .. DATA + 0x7c0000.
    const BASE: u32 = DATA + 0x78_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;
    const CFG_SIZE: u32 = CFG;
    const CFG_NEW: u32 = CFG + 0x08;
    const CFG_ACQUIRE: u32 = CFG + 0x10;
    const CFG_LOADED: u32 = CFG + 0x18;
    const CFG_DATA: u32 = CFG + 0x20;
    const CFG_STRLEN: u32 = CFG + 0x28;
    const CFG_MUTATE_AT: u32 = CFG + 0x30;
    const CFG_MUTATE_VALUE: u32 = CFG + 0x34;
    const JOURNAL: u32 = BASE + 0x200;
    /// The rewards-file word at `+0x28` the old unload body leaves untouched.
    const RF_STRINGS: u32 = 0x28;
    const SELF: u32 = BASE + 0x10000;
    const STR: u32 = BASE + 0x12000;
    const OUT: u32 = BASE + 0x13000;
    const WORLD: u32 = BASE + 0x14000;
    const SOUNDS: u32 = BASE + 0x16000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at.wrapping_add(4 * i), 0);
        }
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn journal(c: &mut Cpu, vals: &[u64]) {
        let n = c.bus.read32(JOURNAL);
        debug_assert!(n < 64);
        let at = JOURNAL
            .wrapping_add(0x10)
            .wrapping_add(n.wrapping_mul(0x48));
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at.wrapping_add(8 * i as u32), *v);
        }
        c.bus.write32(JOURNAL, n.wrapping_add(1));
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn mutate(c: &mut Cpu) {
        let at = c.bus.read32(CFG_MUTATE_AT);
        if at != 0 {
            let v = c.bus.read32(CFG_MUTATE_VALUE);
            c.bus.write32(at, v);
        }
    }

    // --- Gated fake callees (the real bodies run when the gate is off). -------------------------

    fn fake_release_file(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_release_file));
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        mutate(c);
        answer(c, 0);
    }

    fn fake_free_file(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_free_file));
        }
        journal(c, &[c.g[A0][0], c.g[A2][0]]);
        answer(c, 0);
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_mem_free));
        }
        journal(c, &[c.g[A0][0]]);
        answer(c, 0);
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_memset));
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        answer(c, 0);
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_delete));
        }
        let object = c.g[A0][0] as u32;
        let a0 = c.g[A0][0];
        let word = c.bus.read32(object) as u64;
        let live = c.live_object::<BERace>(object).is_some() as u64;
        journal(c, &[a0, word, live]);
        answer(c, 0);
    }

    fn fake_static_init_destroy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_static_init_destroy));
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        answer(c, 0);
    }

    fn fake_algorithm_list_clear(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_algorithm_list_clear));
        }
        journal(c, &[c.g[A0][0]]);
        answer(c, 0);
    }

    fn fake_rewards_parse(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_rewards_parse));
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        answer(c, 0);
    }

    fn fake_file_size(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_file_size));
        }
        journal(c, &[c.g[A0][0]]);
        let __v = c.bus.read64(CFG_SIZE);
        answer(c, __v);
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_operator_new));
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        mutate(c);
        let __v = c.bus.read64(CFG_NEW);
        answer(c, __v);
    }

    fn fake_file_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_file_load));
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        answer(c, 0);
    }

    fn fake_request_file(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_request_file));
        }
        journal(
            c,
            &[
                c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0],
            ],
        );
        let __v = c.bus.read64(CFG_ACQUIRE);
        answer(c, __v);
    }

    fn fake_is_file_loaded(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_is_file_loaded));
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let v = c.bus.read64(CFG_LOADED);
        if v != 0 {
            mutate(c);
        }
        answer(c, v);
    }

    fn fake_detach_file(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_detach_file));
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let __v = c.bus.read64(CFG_DATA);
        answer(c, __v);
    }

    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_strlen));
        }
        journal(c, &[c.g[A0][0]]);
        let __v = c.bus.read64(CFG_STRLEN);
        answer(c, __v);
    }

    fn fake_init_from_cstring(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_init_from_cstring));
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0019_dc20, fake_release_file, prev_cell(fake_release_file));
        hook(0x0019_d4b8, fake_free_file, prev_cell(fake_free_file));
        hook(0x0031_7e98, fake_mem_free, prev_cell(fake_mem_free));
        hook(0x003e_6448, fake_memset, prev_cell(fake_memset));
        hook(0x0031_7e50, fake_delete, prev_cell(fake_delete));
        hook(
            0x0015_b028,
            fake_static_init_destroy,
            prev_cell(fake_static_init_destroy),
        );
        hook(
            0x0015_cb08,
            fake_algorithm_list_clear,
            prev_cell(fake_algorithm_list_clear),
        );
        hook(
            0x0015_a818,
            fake_rewards_parse,
            prev_cell(fake_rewards_parse),
        );
        hook(0x0031_7f60, fake_file_size, prev_cell(fake_file_size));
        hook(0x0031_7e30, fake_operator_new, prev_cell(fake_operator_new));
        hook(0x003e_1bb8, fake_file_load, prev_cell(fake_file_load));
        hook(0x0019_da10, fake_request_file, prev_cell(fake_request_file));
        hook(
            0x0019_e238,
            fake_is_file_loaded,
            prev_cell(fake_is_file_loaded),
        );
        hook(0x0019_e330, fake_detach_file, prev_cell(fake_detach_file));
        hook(0x0041_6810, fake_strlen, prev_cell(fake_strlen));
        hook(
            0x0031_83d8,
            fake_init_from_cstring,
            prev_cell(fake_init_from_cstring),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        clear(c, CFG, 0x10);
        clear(c, JOURNAL, 0x400);
        arm(c);
        r
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- RewardsFile_Unload. -------------------------------------------------------------------
    // Branches: handle < 0 skips both bolt-manager calls and handle >= 0 (0, 5, high-bit word)
    // makes both; data zero skips cMemMan_free and nonzero (including a sign-extended word) calls
    // it; the handle is re-read between release and free when the release fake mutates it; the
    // sound object is reached through gp - 0x848 + 0x7c + 0x1a70 including a high-bit slot word;
    // +0x28 keeps its sentinel while the other words are cleared.

    pair_void!(new_rewards_file_unload, a_rewards_file_unload);

    #[test]
    fn rewards_file_unload_boundary() {
        fakes::boundary(new_rewards_file_unload, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_ae00);
            let this = SELF;
            fill(c, &mut r, this, 0x80 / 4);
            put32(c, this + RF_STRINGS, 0x1234_5678);
            let handle = match seed % 4 {
                0 => 0xffff_ffffu32,
                1 => 0,
                2 => 5,
                _ => 0x8000_0000u32,
            };
            put32(c, this + RF_HANDLE, handle);
            let data = match (seed / 4) % 3 {
                0 => 0,
                1 => 0x8000_1000u32,
                _ => SELF + 0x1000,
            };
            put32(c, this + RF_DATA, data);
            put32(c, GAME_GP.wrapping_sub(G_WORLD), WORLD);
            let sound_base = if seed % 2 == 0 {
                SOUNDS
            } else {
                0x8000_0000u32 | SOUNDS
            };
            put32(c, WORLD + WORLD_REAL_FE, sound_base);
            if (seed % 4) != 0 && seed % 3 == 0 {
                put32(c, CFG_MUTATE_AT, this + RF_HANDLE);
                put32(c, CFG_MUTATE_VALUE, 0x77);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_ClearOptionState5308b8. ------------------------------------------------------------
    // Branchless: one EA_MemSet call with (0x5308b8, 0, 0x20); incoming registers are random.

    pair_void!(
        new_be_clear_option_state_5308b8,
        a_be_clear_option_state_5308b8
    );

    #[test]
    fn be_clear_option_state_5308b8_boundary() {
        fakes::boundary(new_be_clear_option_state_5308b8, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_c228);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- The pre-race / race / post-race singleton purges. -------------------------------------
    // Branchless: load the singleton word (zero, a pointer, or a sign-extended high-bit word),
    // call operator delete with both words preserved as 64-bit lanes, then zero the global.

    fn destroy_instance_fixture(c: &mut Cpu, seed: u32, entry: u32, gp_off: u32) {
        let mut r = prepare(c, seed, entry);
        let v = match seed % 5 {
            0 => 0,
            1 => DATA + 0x10_0000,
            2 => 0x8000_1000,
            3 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        put32(c, GAME_GP.wrapping_sub(gp_off), v);
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = full64(&mut r);
    }

    pair_void!(
        new_be_pre_race_destroy_instance,
        a_be_pre_race_destroy_instance
    );

    #[test]
    fn be_pre_race_destroy_instance_boundary() {
        fakes::boundary(new_be_pre_race_destroy_instance, 32, &|c, seed| {
            destroy_instance_fixture(c, seed, 0x0015_c830, G_PRE_RACE_STATE)
        });
    }

    fn new_be_race_destroy(c: &mut Cpu) {
        a_be_race_destroy(c);
    }

    #[test]
    fn be_race_destroy_boundary() {
        fakes::boundary(new_be_race_destroy, 32, &|c, seed| {
            destroy_instance_fixture(c, seed, 0x0015_c870, G_RACE_STATE);
            if seed % 5 == 1 {
                // A live typed race state whose block holds other bytes: the delete fake
                // checks the released context and that no owner remains at the call.
                let block = DATA + 0x10_0000;
                put32(c, block, 0x0bad_f00d);
                put32(c, block.wrapping_add(4), 0x0045_abe8);
                c.object::<BERace>(block).context = 0x5eed_0000 | seed;
            }
        });
    }

    pair_void!(
        new_be_post_race_destroy_instance,
        a_be_post_race_destroy_instance
    );

    #[test]
    fn be_post_race_destroy_instance_boundary() {
        fakes::boundary(new_be_post_race_destroy_instance, 32, &|c, seed| {
            destroy_instance_fixture(c, seed, 0x0015_c8b0, G_POST_RACE_STATE)
        });
    }

    // --- BE_GlobalCtors / BE_GlobalDtors. ------------------------------------------------------
    // Branchless: BE_StaticInitDestroy(1 or 0, 0xffff), with incoming registers ignored.

    pair_void!(new_be_global_ctors, a_be_global_ctors);

    #[test]
    fn be_global_ctors_boundary() {
        fakes::boundary(new_be_global_ctors, 16, &|c, seed| {
            let _ = prepare(c, seed, 0x0015_c8f0);
        });
    }

    pair_void!(new_be_global_dtors, a_be_global_dtors);

    #[test]
    fn be_global_dtors_boundary() {
        fakes::boundary(new_be_global_dtors, 16, &|c, seed| {
            let _ = prepare(c, seed, 0x0015_c910);
        });
    }

    // --- AlgorithmList_ctor. -------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branchless: both
    // words clear, and the whole 64-bit incoming self (including high halves) is returned.

    pair_u64!(new_algorithm_list_ctor, a_algorithm_list_ctor);

    #[test]
    fn algorithm_list_ctor_boundary() {
        fakes::boundary_mapped(
            new_algorithm_list_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_c930);
                fill(c, &mut r, SELF, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AlgorithmList_dtor. -------------------------------------------------------------------
    // Branches: clear always; delete only when bit 0 of the whole 64-bit flags is set (flags
    // zero, 1, 2, high-half with low bit set, high-half only with low bit clear, random low bit
    // clear); whole incoming pointer/flags lanes are forwarded.

    pair_void!(new_algorithm_list_dtor, a_algorithm_list_dtor);

    #[test]
    fn algorithm_list_dtor_boundary() {
        fakes::boundary(new_algorithm_list_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_c940);
            fill(c, &mut r, SELF, 0x20 / 4);
            let flags = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0xdead_beef_0000_0001,
                4 => 0xffff_ffff_0000_0000,
                _ => r.next_u32() as u64 & !1,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cBXString_assign_cstr. ----------------------------------------------------------------
    // Branches: null str skips strlen and passes length 0; non-null str calls strlen and forwards
    // its whole 64-bit answer (zero, small, and high-word values) as the length; whole self/str
    // lanes and the whole self return are preserved.

    pair_u64!(new_c_bx_string_assign_cstr, a_c_bx_string_assign_cstr);

    #[test]
    fn c_bx_string_assign_cstr_boundary() {
        fakes::boundary(new_c_bx_string_assign_cstr, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_84e8);
            fill(c, &mut r, SELF, 0x20 / 4);
            fill(c, &mut r, STR, 0x20 / 4);
            let str_full = if seed % 4 == 0 {
                0
            } else {
                high_bits(&mut r, seed) | STR as u64
            };
            let len = match seed % 8 {
                0 | 1 => 0,
                2 | 3 => 5,
                4 => 0xdead_beef_0000_0005,
                5 => 0x0000_0001_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, CFG_STRLEN, len);
            c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
            c.g[A1][0] = str_full;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RewardsFile_Load. ---------------------------------------------------------------------
    // Branches: whole 64-bit async zero runs size/allocate/load/parse and stores -1; nonzero
    // (including 1, 10, high-word-only and random) requests the file and stores the returned id's
    // low word. The file-name global is re-read after the allocation call (the alloc fake mutates
    // it on some sync seeds); size/buffer/id high lanes are forwarded; high-bit globals and the
    // sound chain are preserved.

    pair_void!(new_rewards_file_load, a_rewards_file_load);

    #[test]
    fn rewards_file_load_boundary() {
        fakes::boundary(new_rewards_file_load, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_ad58);
            fill(c, &mut r, OUT, 0x10 / 4);
            let file = match seed % 4 {
                0 => 0x8000_2000u32,
                1 => 0x004a_1270u32,
                2 => 0xffff_ffffu32,
                _ => r.next_u32(),
            };
            put32(c, GAME_GP.wrapping_sub(G_REWARDS_FILE), file);
            put32(c, GAME_GP.wrapping_sub(G_WORLD), WORLD);
            let sound_base = match seed % 3 {
                0 => SOUNDS,
                1 => 0xffff_f000u32,
                _ => 0x8000_0000u32 | SOUNDS,
            };
            put32(c, WORLD + WORLD_REAL_FE, sound_base);
            let mode = match seed % 8 {
                0 | 1 | 2 | 3 => 0,
                4 => 1,
                5 => 0xa,
                6 => 0x0000_0001_0000_0000,
                _ => full64(&mut r),
            };
            let size = match seed % 5 {
                0 => 0x100,
                1 => 0xdead_beef_0000_0100,
                2 => 0x0000_0002_0000_0100,
                _ => full64(&mut r),
            };
            let buf = match seed % 3 {
                0 => (BASE + 0x18000) as u64,
                1 => 0x1234_5678_0000_0000 | (BASE + 0x18000) as u64,
                _ => {
                    (full64(&mut r) & 0xffff_ffff_0000_0000)
                        | (BASE + 0x18000 + (r.next_u32() & 0xff0)) as u64
                }
            };
            let acquired = match seed % 4 {
                0 => 7,
                1 => 0xdead_beef_0000_0007,
                2 => u64::MAX,
                _ => full64(&mut r),
            };
            put64(c, CFG_SIZE, size);
            put64(c, CFG_NEW, buf);
            put64(c, CFG_ACQUIRE, acquired);
            if seed % 8 < 4 && seed % 3 == 0 {
                put32(c, CFG_MUTATE_AT, GAME_GP.wrapping_sub(G_REWARDS_FILE));
                put32(c, CFG_MUTATE_VALUE, 0x1357_9bdf);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | OUT as u64;
            c.g[A1][0] = mode;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RewardsFile_PollLoad. -----------------------------------------------------------------
    // Branches: negative handle skips every call; non-negative with the loaded answer zero stops
    // after the query; nonzero (including a high-word-only value) detaches, parses, releases and
    // marks the handle -1. The handle is re-read for detach and release (the query fake mutates it
    // on some seeds), the whole 64-bit data pointer is forwarded, and high-bit sound slots and
    // whole incoming self are preserved.

    pair_void!(new_rewards_file_poll_load, a_rewards_file_poll_load);

    #[test]
    fn rewards_file_poll_load_boundary() {
        fakes::boundary(new_rewards_file_poll_load, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_aec0);
            let this = SELF;
            fill(c, &mut r, this, 0x80 / 4);
            let handle = match seed % 4 {
                0 => 0xffff_ffffu32,
                1 => 0,
                2 => 5,
                _ => 0x7fff_ffffu32,
            };
            put32(c, this + RF_HANDLE, handle);
            put32(c, GAME_GP.wrapping_sub(G_WORLD), WORLD);
            let sound_base = match seed % 3 {
                0 => SOUNDS,
                1 => 0xffff_f000u32,
                _ => 0x8000_0000u32 | SOUNDS,
            };
            put32(c, WORLD + WORLD_REAL_FE, sound_base);
            let loaded = match (seed / 4) % 6 {
                0 | 4 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                3 => 0xdead_beef_0000_0001,
                _ => full64(&mut r),
            };
            let data = match seed % 3 {
                0 => (BASE + 0x18000) as u64,
                1 => 0xdead_beef_0000_0000 | (BASE + 0x18000) as u64,
                _ => (full64(&mut r) & 0xffff_ffff_0000_0000) | (BASE + 0x18000) as u64,
            };
            put64(c, CFG_LOADED, loaded);
            put64(c, CFG_DATA, data);
            if seed % 4 != 0 && loaded != 0 && seed % 3 == 0 {
                put32(c, CFG_MUTATE_AT, this + RF_HANDLE);
                put32(c, CFG_MUTATE_VALUE, 0x66);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    fakes::child_callees! { load_callees: (0x0015_a818, s01, OVERRIDE_0015A818, f_0015a818), }

    /// Loading now (`a1 == 0`) and requesting the file; any of the calls unwinds.
    #[test]
    fn rewards_file_load_unwinds() {
        fakes::in_child(module_path!(), "rewards_file_load_unwinds", || {
            fakes::boundary_unwinding(new_rewards_file_load, 100, &|c, seed| {
                c.pc = 0x0015_ad58;
                let mut r = fakes::machine(c, seed, 0x15_ad58, 5);
                load_callees();
                let (out, world) = (DATA + 0x4_0100, DATA + 0x4_0200);
                c.g[A0][0] = out as u64;
                c.g[A1][0] = [0u64, 0, 1, 0x77][seed as usize % 4];
                put32(c, GAME_GP - G_WORLD, world);
                put32(c, world + WORLD_REAL_FE, r.next_u32());
                put32(c, GAME_GP - G_REWARDS_FILE, r.next_u32());
            });
        });
    }
}
