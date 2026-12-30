//! `be` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-be-1`): the profile reset, replay-frame save/load, save-data
//! size/write/read and the empty-stub wrapper.
//!
//! The BE globals (`gp-0x1ef8` library, `gp-0x1efc` current state), the stream
//! and interface objects and their vtables stay in guest RAM at their real
//! addresses through the named offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes (same-unit calls included, so the call logs match the generated
//! bodies'). Whole incoming argument lanes the old bodies forward unchanged
//! (`self`, `stream`, `buf`, `data`) are passed on whole. Virtual slots are
//! read fresh at each call and called with their gcc 2.9x `this` delta.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, the dead stack word the old write-save body copied the CRC
//! through, event back-edge delivery timing (native code charges no cycles;
//! the 60 Hz boundary fixtures never make an event due), stale argument
//! registers for callees that ignore them, and the stale function pointer the
//! old virtual call sites leave in `a2`. The two loop functions leave the
//! final loop-condition word (`0`) in `v0` on their normal exit, and
//! `BELibrary_WriteSaveData` leaves the sign-extended CRC word its old
//! `lwl`/`lwr` epilogue left in `v0`; the adapters reproduce those values.
//! Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `BELibrary_ResetPlayerProfile` / cBELibrary_newProfile (0x149a88).
const BE_LIBRARY_RESET_PROFILE: u32 = 0x0014_9a88;
/// `BEBAGTInt_ResetProfile` / cBEBAGTInterface_reloadProfileTricks (0x14fc40).
const BEBAGT_RESET_PROFILE: u32 = 0x0014_fc40;
/// `BELibrary_GetInterface` (0x14dd58).
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
/// `BELibrary_SerializeSave` / cBELibrary_writeToData (0x14a188).
const BELIBRARY_SERIALIZE_SAVE: u32 = 0x0014_a188;
/// `BELibrary_GetSaveDataSize` (0x14e048).
const BELIBRARY_GET_SAVE_SIZE: u32 = 0x0014_e048;
/// `MEM_crc16` (0x3e62d0).
const MEM_CRC16: u32 = 0x003e_62d0;
/// `BELibrary_DeserializeSave` / cBELibrary_readFromData (0x14a5e0).
const BELIBRARY_DESERIALIZE_SAVE: u32 = 0x0014_a5e0;
/// `BE_EmptyStub_a078` / cBELibrary_debugReloadData (0x14a078).
const BELIBRARY_DEBUG_RELOAD_DATA: u32 = 0x0014_a078;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `gp-0x1ef8`: the `cBE_library` singleton pointer (`D_004A11F8`).
const BE_LIBRARY_GP: u32 = 0x1ef8;
/// `gp-0x1efc`: the current state index / replay-frame state word (`D_004A11F4`).
const BE_CURRENT_STATE_GP: u32 = 0x1efc;

/// The always-0xbb78-byte save image.
const SAVE_DATA_SIZE: u32 = 0xbb78;
/// `MEM_crc16` seed for the save image.
const SAVE_CRC_SEED: u64 = 0xfbea;
/// The replay stream's `write` (`vt+0x8`) and `read` (`vt+0x10`) vtable slots.
const STREAM_WRITE_SLOT: u32 = 0x08;
const STREAM_READ_SLOT: u32 = 0x10;
/// The interface's vtable pointer field (`obj+0xc`) and its
/// `writeToReplayFrame` (`0x18`) / `readFromReplayFrame` (`0x20`) slots.
const IFACE_VTABLE: u32 = 0x0c;
const IFACE_WRITE_SLOT: u32 = 0x18;
const IFACE_READ_SLOT: u32 = 0x20;
/// Number of BE interfaces a replay frame carries.
const INTERFACE_COUNT: i64 = 14;

// --- Helpers. ----------------------------------------------------------------------------------

/// A `gp`-relative guest address.
#[inline]
fn global(c: &Cpu, offset: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(offset)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`)
/// and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- BE_ResetPlayerProfile (0x14de28). --------------------------------------------------------

/// `void BE_ResetPlayerProfile(int player)` (0x14de28): sign-extend the low
/// byte of `player`, reset the BE library profile when the library exists,
/// then reset that player's BAGT profile.
pub fn be_reset_player_profile(c: &mut Cpu, player: i8) -> R<()> {
    let player_word = sx(player as i32 as u32);
    let library = c.lw(global(c, BE_LIBRARY_GP));
    if library != 0 {
        let _ = call_full(
            c,
            BE_LIBRARY_RESET_PROFILE,
            [library, player_word, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let _ = call_full(c, BEBAGT_RESET_PROFILE, [player_word, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- BELibrary_LoadState (0x14dfa8). ----------------------------------------------------------

/// `void BELibrary_LoadState(void* self, void* stream)` (0x14dfa8, really
/// cBE_readFromReplayFrame): read the 4-byte state index through the stream's
/// `read` slot, then for each of the 14 interface kinds call `GetInterface`
/// and, when it is present, call the interface's `readFromReplayFrame` slot.
pub fn be_library_load_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    let state_word = sx(global(c, BE_CURRENT_STATE_GP));
    let vt = c.lw(stream as u32);
    let read = VSlot::read(c, vt, STREAM_READ_SLOT);
    let _ = call_full(
        c,
        read.func as u32,
        [read.this(stream), state_word, 4, 0, 0, 0, 0, 0],
    )?;

    let mut i: i64 = 0;
    loop {
        let iface_full = call_full(
            c,
            BELIBRARY_GET_INTERFACE,
            [this, sx(i as u32), 0, 0, 0, 0, 0, 0],
        )?;
        let index = i;
        i = sx((i as u32).wrapping_add(1)) as i64;
        if iface_full != 0 {
            let iface_full = call_full(
                c,
                BELIBRARY_GET_INTERFACE,
                [this, sx(index as u32), 0, 0, 0, 0, 0, 0],
            )?;
            let iface = iface_full as u32;
            let vt = c.lw(iface.wrapping_add(IFACE_VTABLE));
            let load = VSlot::read(c, vt, IFACE_READ_SLOT);
            let _ = call_full(
                c,
                load.func as u32,
                [load.this(sx(iface)), stream, 0, 0, 0, 0, 0, 0],
            )?;
        }
        if i >= INTERFACE_COUNT {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0014_dfe8);
        }
    }
    Ok(())
}

// --- BELibrary_GetSaveDataSize (0x14e048). ----------------------------------------------------

/// `int BELibrary_GetSaveDataSize(void* self)` (0x14e048): the save image is
/// always `0xbb78` bytes.
pub fn be_library_get_save_data_size() -> u32 {
    SAVE_DATA_SIZE
}

// --- BELibrary_WriteSaveData (0x14e050). ------------------------------------------------------

/// `void BELibrary_WriteSaveData(void* self, void* buf)` (0x14e050): fill the
/// save buffer, checksum its first `size - 4` bytes with seed `0xfbea`, and
/// write the CRC word little-endian at `buf + size - 4`. Returns the
/// sign-extended CRC the old epilogue left in `v0`.
pub fn be_library_write_save_data(c: &mut Cpu, this: u64, buf: u64) -> R<u32> {
    let _ = call_full(c, BELIBRARY_SERIALIZE_SAVE, [buf, 0, 0, 0, 0, 0, 0, 0])?;
    let size = call_full(c, BELIBRARY_GET_SAVE_SIZE, [this, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let crc = call_full(
        c,
        MEM_CRC16,
        [buf, sx(size.wrapping_sub(4)), SAVE_CRC_SEED, 0, 0, 0, 0, 0],
    )? as u32;
    let size = call_full(c, BELIBRARY_GET_SAVE_SIZE, [this, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let at = (buf as u32).wrapping_add(size.wrapping_sub(4));
    for i in 0..4u32 {
        c.bus.write8(at.wrapping_add(i), (crc >> (8 * i)) as u8);
    }
    Ok(crc)
}

// --- BELibrary_ReadSaveData (0x14e0c0). -------------------------------------------------------

/// `void BELibrary_ReadSaveData(void* self, void* data)` (0x14e0c0):
/// tail-call the save deserializer with `data` in `a0`.
pub fn be_library_read_save_data(c: &mut Cpu, data: u64) -> R<()> {
    let _ = call_full(c, BELIBRARY_DESERIALIZE_SAVE, [data, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- BELibrary_SaveState (0x14df08). ----------------------------------------------------------

/// `void BELibrary_SaveState(void* self, void* stream)` (0x14df08, really
/// cBE_writeToReplayFrame): write the 4-byte current state word through the
/// stream's `write` slot, then for each of the 14 interface kinds call
/// `GetInterface` and, when it is present, call the interface's
/// `writeToReplayFrame` slot.
pub fn be_library_save_state(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    let state_word = sx(global(c, BE_CURRENT_STATE_GP));
    let vt = c.lw(stream as u32);
    let write = VSlot::read(c, vt, STREAM_WRITE_SLOT);
    let _ = call_full(
        c,
        write.func as u32,
        [write.this(stream), state_word, 4, 0, 0, 0, 0, 0],
    )?;

    let mut i: i64 = 0;
    loop {
        let iface_full = call_full(
            c,
            BELIBRARY_GET_INTERFACE,
            [this, sx(i as u32), 0, 0, 0, 0, 0, 0],
        )?;
        let index = i;
        i = sx((i as u32).wrapping_add(1)) as i64;
        if iface_full != 0 {
            let iface_full = call_full(
                c,
                BELIBRARY_GET_INTERFACE,
                [this, sx(index as u32), 0, 0, 0, 0, 0, 0],
            )?;
            let iface = iface_full as u32;
            let vt = c.lw(iface.wrapping_add(IFACE_VTABLE));
            let save = VSlot::read(c, vt, IFACE_WRITE_SLOT);
            let _ = call_full(
                c,
                save.func as u32,
                [save.this(sx(iface)), stream, 0, 0, 0, 0, 0, 0],
            )?;
        }
        if i >= INTERFACE_COUNT {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0014_df48);
        }
    }
    Ok(())
}

// --- BE_CallEmptyStub_dee8 (0x14dee8). --------------------------------------------------------

/// `void BE_CallEmptyStub_dee8(void)` (0x14dee8, really cBE_reloadData):
/// call the empty stub with the `cBE_library` singleton word.
pub fn be_call_empty_stub_dee8(c: &mut Cpu) -> R<()> {
    let library = c.lw(global(c, BE_LIBRARY_GP));
    let _ = call_full(
        c,
        BELIBRARY_DEBUG_RELOAD_DATA,
        [library, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Normal exit of the two interface loops leaves the final `i < 14` result
/// (`0`) in `v0`.
fn done_void_zero(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[V0][0] = 0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: u32) {
    set_ret(c, r);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_u32_result(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_reset_player_profile(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let player = arg(c, 1) as u8 as i8;
    let r = be_reset_player_profile(c, player);
    done_void(c, ra, r);
}

fn a_be_library_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let stream = arg64(c, 1);
    let r = be_library_load_state(c, this, stream);
    done_void_zero(c, ra, r);
}

fn a_be_library_get_save_data_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_library_get_save_data_size();
    done_u32(c, ra, r);
}

fn a_be_library_write_save_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let buf = arg64(c, 1);
    let r = be_library_write_save_data(c, this, buf);
    done_u32_result(c, ra, r);
}

fn a_be_library_read_save_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let data = arg64(c, 1);
    let r = be_library_read_save_data(c, data);
    done_void(c, ra, r);
}

fn a_be_library_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let stream = arg64(c, 1);
    let r = be_library_save_state(c, this, stream);
    done_void_zero(c, ra, r);
}

fn a_be_call_empty_stub_dee8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_call_empty_stub_dee8(c);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// BELibrary_SaveState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_library_save_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014df08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_library_save_state)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let stream = ssx3_ee_rt::cpu::sx(x1);
        let r = be_library_save_state(c, this, stream);
        done_void_zero(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BELibrary_LoadState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_library_load_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014dfa8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_library_load_state)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let stream = ssx3_ee_rt::cpu::sx(x1);
        let r = be_library_load_state(c, this, stream);
        done_void_zero(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BELibrary_GetSaveDataSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_library_get_save_data_size(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014e048;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_library_get_save_data_size)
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
        let r = be_library_get_save_data_size();
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_de28,
        a_be_reset_player_profile,
        "BE_ResetPlayerProfile",
    ),
    (0x0014_dfa8, a_be_library_load_state, "BELibrary_LoadState"),
    (
        0x0014_e048,
        a_be_library_get_save_data_size,
        "BELibrary_GetSaveDataSize",
    ),
    (
        0x0014_e050,
        a_be_library_write_save_data,
        "BELibrary_WriteSaveData",
    ),
    (
        0x0014_e0c0,
        a_be_library_read_save_data,
        "BELibrary_ReadSaveData",
    ),
    (0x0014_df08, a_be_library_save_state, "BELibrary_SaveState"),
    (
        0x0014_dee8,
        a_be_call_empty_stub_dee8,
        "BE_CallEmptyStub_dee8",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv`
    /// row `be`).
    const GATE: u32 = DATA + 0x3000;
    const MAGIC: u32 = 0x5e23_0001;

    // Fixture range: DATA + 0x70_0000 .. DATA + 0x74_0000.
    const F: u32 = DATA + 0x70_0000;
    const CFG: u32 = F;
    const RESULT: u32 = F + 0x200;

    const LIB: u32 = F + 0x3000;
    const STREAM: u32 = F + 0x1000;
    const STREAM_VT: u32 = F + 0x1100;
    const IFACE: u32 = F + 0x2000;
    const IFACE_VT: u32 = F + 0x2100;
    const BUF: u32 = F + 0x1_0000;
    const SAVE_DATA: u32 = F + 0x4000;

    // CFG words.
    const CFG_IFACE_MODE: u32 = 0x00;
    const CFG_IFACE_PTR: u32 = 0x04;
    const CFG_STREAM_UNWIND: u32 = 0x08;
    const CFG_IFACE_UNWIND_CALL: u32 = 0x0c;
    const CFG_IFACE_UNWIND_KIND: u32 = 0x10;
    const CFG_IFACE_CALLS: u32 = 0x14;
    const CFG_HANDLER_UNWIND: u32 = 0x18;
    const CFG_RESET_UNWIND: u32 = 0x1c;
    const CFG_BAGT_UNWIND: u32 = 0x20;
    const CFG_SERIALIZE_UNWIND: u32 = 0x24;
    const CFG_SIZE_RET: u32 = 0x28;
    const CFG_SIZE_UNWIND_CALL: u32 = 0x2c;
    const CFG_SIZE_CALLS: u32 = 0x30;
    const CFG_CRC_RET: u32 = 0x34;
    const CFG_CRC_UNWIND: u32 = 0x38;
    const CFG_DESERIALIZE_UNWIND: u32 = 0x3c;
    const CFG_STUB_UNWIND: u32 = 0x40;

    const NEVER: u32 = 0xffff_ffff;

    // Real implementations the virtual slots point at.
    const REPLAY_STREAM_WRITE: u32 = 0x0026_e9d0;
    const REPLAY_STREAM_READ: u32 = 0x0026_ea20;
    const BE_INTERFACE_WRITE_REPLAY: u32 = 0x0015_bb10;
    const BE_INTERFACE_READ_REPLAY: u32 = 0x0015_bb18;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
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

    fn unwind(c: &mut Cpu) {
        c.pc = 0xdead_0000;
    }

    /// This module's gated fake callees: each fake answers only while the
    /// machine's gate word is this module's magic, otherwise falls back to
    /// the previous override.
    ///
    /// Each fake `black_box`es its own name: in the skeleton build every `__generated` body is
    /// the same panic stub, so fakes with the same body (the two replay-stream fakes, the two
    /// interface-handler fakes) would be folded into one function, and `hook`, which
    /// knows a fake by its address, would leave the second slot running its port. `arm` asserts
    /// that the addresses differ.
    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    std::hint::black_box(concat!(module_path!(), "::", stringify!($name)));
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                let all: &[fn(&mut Cpu)] = &[$($name),*];
                for (i, f) in all.iter().enumerate() {
                    for g in &all[..i] {
                        assert_ne!(*f as usize, *g as usize, "two be fakes were folded into one");
                    }
                }
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_reset_profile s01 OVERRIDE_00149A88 f_00149a88__generated |c| {
            if c.bus.read32(CFG + CFG_RESET_UNWIND) != 0 {
                unwind(c);
                return;
            }
            c.pc = c.g[RA][0] as u32;
        };
        fake_bagt_reset s01 OVERRIDE_0014FC40 f_0014fc40__generated |c| {
            if c.bus.read32(CFG + CFG_BAGT_UNWIND) != 0 {
                unwind(c);
                return;
            }
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let kind = c.g[A1][0] as u32;
            let call = c.bus.read32(CFG + CFG_IFACE_CALLS);
            c.bus.write32(CFG + CFG_IFACE_CALLS, call.wrapping_add(1));
            if kind == c.bus.read32(CFG + CFG_IFACE_UNWIND_KIND)
                || call == c.bus.read32(CFG + CFG_IFACE_UNWIND_CALL)
            {
                unwind(c);
                return;
            }
            let iface = c.bus.read32(CFG + CFG_IFACE_PTR);
            let mode = c.bus.read32(CFG + CFG_IFACE_MODE);
            let value = match mode {
                0 => 0,
                1 => sx(iface),
                2 => match kind {
                    3 => 1u64 << 32,
                    k if k % 2 == 1 => sx(iface),
                    _ => 0,
                },
                _ => if kind < 5 { sx(iface) } else { 0 },
            };
            c.g[V0][0] = value;
            c.pc = c.g[RA][0] as u32;
        };
        fake_replay_write s07 OVERRIDE_0026E9D0 f_0026e9d0__generated |c| {
            if c.bus.read32(CFG + CFG_STREAM_UNWIND) != 0 {
                unwind(c);
                return;
            }
            c.pc = c.g[RA][0] as u32;
        };
        fake_replay_read s07 OVERRIDE_0026EA20 f_0026ea20__generated |c| {
            if c.bus.read32(CFG + CFG_STREAM_UNWIND) != 0 {
                unwind(c);
                return;
            }
            c.pc = c.g[RA][0] as u32;
        };
        fake_iface_write_replay s01 OVERRIDE_0015BB10 f_0015bb10__generated |c| {
            if c.bus.read32(CFG + CFG_HANDLER_UNWIND) != 0 {
                unwind(c);
                return;
            }
            c.pc = c.g[RA][0] as u32;
        };
        fake_iface_read_replay s01 OVERRIDE_0015BB18 f_0015bb18__generated |c| {
            if c.bus.read32(CFG + CFG_HANDLER_UNWIND) != 0 {
                unwind(c);
                return;
            }
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_save_size s01 OVERRIDE_0014E048 f_0014e048__generated |c| {
            let call = c.bus.read32(CFG + CFG_SIZE_CALLS);
            c.bus.write32(CFG + CFG_SIZE_CALLS, call.wrapping_add(1));
            if call == c.bus.read32(CFG + CFG_SIZE_UNWIND_CALL) {
                unwind(c);
                return;
            }
            c.g[V0][0] = c.bus.read32(CFG + CFG_SIZE_RET) as u64;
            c.pc = c.g[RA][0] as u32;
        };
        fake_mem_crc16 s14 OVERRIDE_003E62D0 f_003e62d0__generated |c| {
            if c.bus.read32(CFG + CFG_CRC_UNWIND) != 0 {
                unwind(c);
                return;
            }
            c.g[V0][0] = sx(c.bus.read32(CFG + CFG_CRC_RET));
            c.pc = c.g[RA][0] as u32;
        };
        fake_serialize_save s01 OVERRIDE_0014A188 f_0014a188__generated |c| {
            if c.bus.read32(CFG + CFG_SERIALIZE_UNWIND) != 0 {
                unwind(c);
                return;
            }
            c.pc = c.g[RA][0] as u32;
        };
        fake_deserialize_save s01 OVERRIDE_0014A5E0 f_0014a5e0__generated |c| {
            if c.bus.read32(CFG + CFG_DESERIALIZE_UNWIND) != 0 {
                unwind(c);
                return;
            }
            c.pc = c.g[RA][0] as u32;
        };
        fake_empty_stub s01 OVERRIDE_0014A078 f_0014a078__generated |c| {
            if c.bus.read32(CFG + CFG_STUB_UNWIND) != 0 {
                unwind(c);
                return;
            }
            c.pc = c.g[RA][0] as u32;
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, calls);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..(0x60u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    fn prepare_replay(c: &mut Cpu, seed: u32, entry: u32, write: bool) -> Rng {
        let mut r = prepare(c, seed, entry, 0);
        fill(c, &mut r, F + 0x1000, 0x500);
        put32(c, STREAM, STREAM_VT);
        let sdelta = match seed % 5 {
            0 => 0,
            1 => 4,
            2 => (-4i32) as u32,
            3 => 0x7ffc,
            _ => (r.next_u32() as i16 as i32 & !3) as u32,
        };
        let (stream_slot, handler_slot, handler) = if write {
            (
                STREAM_WRITE_SLOT,
                IFACE_WRITE_SLOT,
                BE_INTERFACE_WRITE_REPLAY,
            )
        } else {
            (STREAM_READ_SLOT, IFACE_READ_SLOT, BE_INTERFACE_READ_REPLAY)
        };
        put16(c, STREAM_VT + stream_slot, sdelta as u16);
        put32(
            c,
            STREAM_VT + stream_slot + 4,
            if write {
                REPLAY_STREAM_WRITE
            } else {
                REPLAY_STREAM_READ
            },
        );
        put32(c, IFACE + IFACE_VTABLE, IFACE_VT);
        let idelta = match seed % 4 {
            0 => 0,
            1 => 8,
            2 => (-8i32) as u32,
            _ => (r.next_u32() as i16 as i32 & !3) as u32,
        };
        put16(c, IFACE_VT + handler_slot, idelta as u16);
        put32(c, IFACE_VT + handler_slot + 4, handler);
        put32(c, CFG + CFG_IFACE_MODE, seed % 4);
        put32(c, CFG + CFG_IFACE_PTR, IFACE);
        put32(c, CFG + CFG_STREAM_UNWIND, (seed % 9 == 7) as u32);
        // Mode 2 returns a noncanonical pointer (high word set, low word 0)
        // for kind 3 on the first lookup; its second lookup unwinds, so the
        // whole-64-bit presence branch is visible in the call log without
        // dereferencing object address 0.
        let unwind_call = if seed % 4 == 2 {
            5
        } else if seed % 11 == 8 {
            1
        } else {
            NEVER
        };
        put32(c, CFG + CFG_IFACE_UNWIND_CALL, unwind_call);
        put32(
            c,
            CFG + CFG_IFACE_UNWIND_KIND,
            if seed % 13 == 10 { 3 } else { NEVER },
        );
        put32(c, CFG + CFG_HANDLER_UNWIND, (seed % 17 == 15) as u32);
        put32(c, GAME_GP - BE_CURRENT_STATE_GP, r.next_u32());
        c.g[A0][0] = high_bits(&mut r, seed) | LIB as u64;
        c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | STREAM as u64;
        r
    }

    // --- BE_ResetPlayerProfile. ----------------------------------------------------------------
    // Branches reached: library word null (skip the reset-profile call),
    // library word nonzero (reset-profile call with the sign-extended low
    // byte of `player`), unwind out of the reset-profile call, unwind out of
    // the BAGT reset call. Not reached: none (the char truncation has no
    // branch).

    fn new_reset(c: &mut Cpu) {
        a_be_reset_player_profile(c);
    }

    #[test]
    fn be_reset_player_profile_boundary() {
        fakes::boundary(new_reset, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_de28, 0);
            let library = match seed % 4 {
                0 => 0,
                1 => LIB,
                2 => 0x8000_0000 | LIB,
                _ => r.next_u32(),
            };
            put32(c, GAME_GP - BE_LIBRARY_GP, library);
            put32(c, CFG + CFG_RESET_UNWIND, (seed % 12 == 1) as u32);
            put32(c, CFG + CFG_BAGT_UNWIND, (seed % 12 == 3) as u32);
            c.g[A1][0] = (full64(&mut r) & 0xffff_ffff_0000_0000) | r.next_u32() as u64;
        });
    }

    // --- BELibrary_LoadState. ------------------------------------------------------------------
    // Branches reached: stream virtual `read` call, GetInterface missing and
    // present arms for each of the 14 kinds, second GetInterface lookup and
    // virtual `readFromReplayFrame` call with positive/negative/garbage signed
    // delta, whole-64-bit interface presence test (a pointer with high word
    // set and low word zero takes the second lookup), loop termination after
    // 14 kinds, unwind at the stream read, at a first/second GetInterface
    // lookup and at the interface handler. Not reached: event back-edge
    // delivery (the 60 Hz fixtures never make an event due).

    fn new_load(c: &mut Cpu) {
        a_be_library_load_state(c);
    }

    #[test]
    fn be_library_load_state_boundary() {
        fakes::boundary(new_load, 32, &|c, seed| {
            prepare_replay(c, seed, 0x0014_dfa8, false);
        });
    }

    // --- BELibrary_GetSaveDataSize. ------------------------------------------------------------
    // Straight line, no branches and no guest calls: returns 0xbb78.

    fn new_size(c: &mut Cpu) {
        a_be_library_get_save_data_size(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
    }

    #[test]
    fn be_library_get_save_data_size_boundary() {
        fakes::boundary_mapped(
            new_size,
            16,
            &|c, seed| {
                c.pc = 0x0014_e048;
                let _r = fakes::machine(c, seed, MAGIC as u64 ^ 0xe048, 0);
                put64(c, RESULT, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BELibrary_WriteSaveData. --------------------------------------------------------------
    // Branches reached: the four calls (serialize, first get-size, CRC with
    // size-4 and seed 0xfbea, second get-size), the unaligned little-endian
    // CRC store at `buf + size - 4` (all four buffer alignments), four size
    // values, noncanonical high halves on `self` and `buf`, and an unwind at
    // each of the four calls. Not reached: none.

    fn new_write(c: &mut Cpu) {
        a_be_library_write_save_data(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
    }

    #[test]
    fn be_library_write_save_data_boundary() {
        fakes::boundary(new_write, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_e050, 0);
            fill(c, &mut r, BUF - 0x10, 0x3004);
            let this = high_bits(&mut r, seed) | LIB as u64;
            let align = (seed % 4) as u32;
            let buf = high_bits(&mut r, seed.wrapping_add(1)) | (BUF + align) as u64;
            let size = match seed % 8 {
                0 => 4,
                1 => 0,
                2 => 0x1000,
                _ => SAVE_DATA_SIZE,
            };
            let crc = match seed % 6 {
                0 => 0,
                1 => 0xffff_ffff,
                2 => 0xdead_beef,
                3 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, CFG + CFG_SIZE_RET, size);
            put32(c, CFG + CFG_CRC_RET, crc);
            let (size_unwind, serialize_unwind, crc_unwind) = match seed % 12 {
                2 => (NEVER, 1, 0),
                4 => (0, 0, 0),
                5 => (1, 0, 0),
                8 => (NEVER, 0, 1),
                _ => (NEVER, 0, 0),
            };
            put32(c, CFG + CFG_SIZE_UNWIND_CALL, size_unwind);
            put32(c, CFG + CFG_SERIALIZE_UNWIND, serialize_unwind);
            put32(c, CFG + CFG_CRC_UNWIND, crc_unwind);
            c.g[A0][0] = this;
            c.g[A1][0] = buf;
        });
    }

    // --- BELibrary_ReadSaveData. ---------------------------------------------------------------
    // Branches reached: the deserialize call with the whole incoming `data`
    // lane in `a0`, and an unwind out of it. Not reached: none.

    fn new_read(c: &mut Cpu) {
        a_be_library_read_save_data(c);
    }

    #[test]
    fn be_library_read_save_data_boundary() {
        fakes::boundary(new_read, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_e0c0, 0);
            put32(c, CFG + CFG_DESERIALIZE_UNWIND, (seed % 6 == 4) as u32);
            let data = high_bits(&mut r, seed) | (SAVE_DATA + 4 * (seed % 8)) as u64;
            let data = if seed % 7 == 6 { 0 } else { data };
            c.g[A1][0] = data;
        });
    }

    // --- BELibrary_SaveState. ------------------------------------------------------------------
    // Branches reached: stream virtual `write` call with the state word
    // pointer and size 4, GetInterface missing and present arms for each of
    // the 14 kinds, second GetInterface lookup and virtual
    // `writeToReplayFrame` call with positive/negative/garbage signed delta,
    // whole-64-bit interface presence test (a pointer with high word set and
    // low word zero takes the second lookup), loop termination after 14
    // kinds, unwind at the stream write, at a first/second GetInterface
    // lookup and at the interface handler. Not reached: event back-edge
    // delivery (the 60 Hz fixtures never make an event due).

    fn new_save(c: &mut Cpu) {
        a_be_library_save_state(c);
    }

    #[test]
    fn be_library_save_state_boundary() {
        fakes::boundary(new_save, 32, &|c, seed| {
            prepare_replay(c, seed, 0x0014_df08, true);
        });
    }

    // --- BE_CallEmptyStub_dee8. ----------------------------------------------------------------
    // Branches reached: the empty-stub call with a zero and nonzero
    // `cBE_library` word, and an unwind out of it. Not reached: none.

    fn new_stub(c: &mut Cpu) {
        a_be_call_empty_stub_dee8(c);
    }

    #[test]
    fn be_call_empty_stub_dee8_boundary() {
        fakes::boundary(new_stub, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_dee8, 0);
            let library = match seed % 4 {
                0 => 0,
                1 => LIB,
                2 => 0x8000_0000 | LIB,
                _ => r.next_u32(),
            };
            put32(c, GAME_GP - BE_LIBRARY_GP, library);
            put32(c, CFG + CFG_STUB_UNWIND, (seed % 5 == 3) as u32);
        });
    }
}
