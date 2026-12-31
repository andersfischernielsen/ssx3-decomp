//! The SND library's small lookups: bank ids, bank patches, sound streams and MIDI handles to the
//! records behind them, the speech event id, and the short form of queueing a stream request.
//!
//! The bank table is owned Rust state ([`crate::snd::state::SndState::banks`]); the bank
//! headers, the stream pointers and the MIDI slots stay in guest memory, where the rest of the
//! sound driver reads and writes them. `SNDSTRM_QueueRequest` is called by address, with `sp`
//! lowered by the old frame and put back on a normal return only.
//!
//! Left out on purpose: cycle charges, the scratch registers (`v1`, the argument registers,
//! LO/HI) and the stack slot `SPCH_MakeId` packs its bytes in.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::Unwound;
use crate::guest_call::call_words;
use crate::snd::state::{BankSlot, snd};
use crate::snd_state::{max_banks, max_streams};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const QUEUE_REQUEST: u32 = 0x003b_76e8;

// --- Guest data. -------------------------------------------------------------------------------

#[cfg(test)]
/// The driver state block (`SNDGLOBALSTATE`, `0x510000 - 0x5718`).
const STATE: u32 = 0x0050_a8e8;
#[cfg(test)]
/// `u8`: the number of sound streams.
const ST_STREAM_COUNT: u32 = 0x46;

/// The stream records, `Stream*[]` (`0x510000 - 0x5f60`).
const STREAMS: u32 = 0x0050_a0a0;

/// The MIDI slots (`0x510000 - 0x5ee0`).
const MIDI_SLOTS: u32 = 0x0050_a120;
const MIDI_SLOT_COUNT: u32 = 16;
const MIDI_SLOT_SIZE: u32 = 0x70;
/// The handle of the sequence that owns the slot.
const MIDI_SLOT_HANDLE: u32 = 0x10;
/// The slot number inside a MIDI handle.
const MIDI_HANDLE_SLOT_MASK: u32 = 0x1f;

// Bank headers.
/// `u16`: the number of patches.
const BANK_PATCH_COUNT: u32 = 0x06;
const BANK_SIZE: u32 = 0x08;
/// The patch offsets, `s32[]`, each relative to its own place (0: no patch).
const BANK_PATCHES: u32 = 0x14;

/// No such bank or MIDI sequence.
const ERR_HANDLE: u32 = -8i32 as u32;
/// The bank is still being loaded.
const ERR_LOCKED: u32 = -18i32 as u32;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Bank `id`'s slot, or `None` past the table (no table before `SND_Init`).
fn bank_slot(c: &mut Cpu, id: u32) -> Option<BankSlot> {
    snd(c).banks.get(id as usize).copied()
}

// --- Banks. ------------------------------------------------------------------------------------

/// `int SND_BankValidate(int id)` (0x3b64d8): 0 when bank `id` is loaded and ready, -18 while it
/// is still being loaded, -8 when the id is out of range or its slot is free. The range test is
/// on the whole signed register (against `maxbanks` of the settings). An id in range with no
/// slot behind it (the table is not there: before `SND_Init`) answers as a free slot; the old
/// body read whatever its stale table pointer pointed at.
pub fn bank_validate(c: &mut Cpu, id: u64) -> u32 {
    if (id as i64) < 0 || id as i64 >= max_banks(c) as i64 {
        return ERR_HANDLE;
    }
    match bank_slot(c, id as u32) {
        Some(slot) if slot.header != 0 => {
            if slot.locked != 0 {
                ERR_LOCKED
            } else {
                0
            }
        }
        _ => ERR_HANDLE,
    }
}

/// `int SND_BankGetSize(int id)` (0x3b6528): the size word in the (guest) header of bank `id`.
/// Neither the id nor the slot is checked; an id past the table halts.
pub fn bank_get_size(c: &mut Cpu, id: u32) -> u32 {
    let Some(slot) = bank_slot(c, id) else {
        panic!("SND_BankGetSize: bank {id} is past the bank table");
    };
    rd32(c, slot.header.wrapping_add(BANK_SIZE))
}

/// `Patch* SND_BankGetPatch(SndBankHeader* bank, int index)` (0x3c6540): patch `index` of a bank,
/// or 0 when the index is past the end or the bank has no such patch. The range test is on the
/// whole signed register and has no lower bound: a negative index reads the words before the
/// offset table.
pub fn bank_get_patch(c: &mut Cpu, bank: u32, index: u64) -> u32 {
    if index as i64 >= c.lhu(bank.wrapping_add(BANK_PATCH_COUNT)) as i64 {
        return 0;
    }
    let entry = bank
        .wrapping_add((index as u32).wrapping_mul(4))
        .wrapping_add(BANK_PATCHES);
    match rd32(c, entry) {
        0 => 0,
        offset => entry.wrapping_add(offset),
    }
}

// --- Streams. ----------------------------------------------------------------------------------

/// `Stream* SNDSTRM_GetStream(int id)` (0x3b6a38): the record of sound stream `id` (0 for an
/// unused one), or 0 when the id is out of range. The range test is on the whole signed register.
pub fn get_stream(c: &mut Cpu, id: u64) -> u32 {
    if id as i64 >= max_streams(c) as i64 || (id as i64) < 0 {
        return 0;
    }
    rd32(c, STREAMS + 4 * id as u32)
}

/// `int SNDSTRM_Queue(int stream, int hold, int a2, int a3)` (0x3b78d8): queue the file range
/// (`a2`, `a3`) on a sound stream, which is `SNDSTRM_QueueRequest` with mode 0. The four
/// arguments are handed on, and the answer handed back, as whole registers.
pub fn queue(c: &mut Cpu, stream: u64, hold: u64, a2: u64, a3: u64) -> R<u64> {
    const MODE_RANGE: u64 = 0;
    call_words(c, QUEUE_REQUEST, &[stream, hold, a2, a3, MODE_RANGE])
}

// --- MIDI and speech. --------------------------------------------------------------------------

/// `int SNDMIDI_GetSlot(int handle)` (0x3b8d98): the MIDI slot (0 to 15) a sequence plays in, or
/// -8 for a stale or invalid handle. The low five bits of the handle name the slot, and the slot
/// holds the handle of its owner; sign test and comparison are on the whole register.
pub fn midi_get_slot(c: &mut Cpu, handle: u64) -> u32 {
    let slot = handle as u32 & MIDI_HANDLE_SLOT_MASK;
    if (handle as i64) < 0 || slot >= MIDI_SLOT_COUNT {
        return ERR_HANDLE;
    }
    if c.lw(MIDI_SLOTS + slot * MIDI_SLOT_SIZE + MIDI_SLOT_HANDLE) == handle {
        slot
    } else {
        ERR_HANDLE
    }
}

/// `int SPCH_MakeId(int a, int b, int c)` (0x3d8008): a speech event id, with the low byte of `a`
/// in bits 24 to 31, the low byte of `b` in bits 16 to 23 and the low half of `c` below them.
pub fn make_id(a: u32, b: u32, c: u32) -> u32 {
    a << 24 | (b & 0xff) << 16 | (c & 0xffff)
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_bank_validate(c: &mut Cpu) {
    adapt(c, e_bank_validate)
}

fn e_bank_validate(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(0);
    Ok(Out::word(bank_validate(c, id)))
}

fn a_bank_get_size(c: &mut Cpu) {
    adapt(c, e_bank_get_size)
}

fn e_bank_get_size(c: &mut Cpu, a: &Args) -> Done {
    let id = a.w(0);
    Ok(Out::word(bank_get_size(c, id)))
}

fn a_get_stream(c: &mut Cpu) {
    adapt(c, e_get_stream)
}

fn e_get_stream(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(0);
    Ok(Out::word(get_stream(c, id)))
}

fn a_queue(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (stream, hold, a2, a3) = (arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    if let Ok(v) = queue(c, stream, hold, a2, a3) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_midi_get_slot(c: &mut Cpu) {
    adapt(c, e_midi_get_slot)
}

fn e_midi_get_slot(c: &mut Cpu, a: &Args) -> Done {
    let handle = a.d(0);
    Ok(Out::word(midi_get_slot(c, handle)))
}

fn a_bank_get_patch(c: &mut Cpu) {
    let (bank, index) = (arg(c, 0), arg64(c, 1));
    let v = bank_get_patch(c, bank, index);
    set_ret(c, v);
    ret(c);
}

fn a_make_id(c: &mut Cpu) {
    adapt(c, e_make_id)
}

fn e_make_id(c: &mut Cpu, a: &Args) -> Done {
    let v = make_id(a.w(0), a.w(1), a.w(2));
    set_ret(c, v);
    Ok(Out::VOID)
}

/// Every replacement of this unit: (address, function, name).
/// SND_BankValidate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_validate(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b64d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_validate)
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
        let id = ssx3_ee_rt::cpu::sx(x0);
        let v = bank_validate(c, id);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDMIDI_GetSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_midi_get_slot(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8d98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_midi_get_slot)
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
        let handle = ssx3_ee_rt::cpu::sx(x0);
        let v = midi_get_slot(c, handle);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_BankGetPatch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_get_patch(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6540;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_get_patch)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let (bank, index) = (x0, ssx3_ee_rt::cpu::sx(x1));
        let v = bank_get_patch(c, bank, index);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_BankGetSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_get_size(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6528;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_get_size)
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
        let id = x0;
        let v = bank_get_size(c, id);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_GetStream called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_stream(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6a38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_stream)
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
        let id = ssx3_ee_rt::cpu::sx(x0);
        let v = get_stream(c, id);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SPCH_MakeId called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_make_id(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d8008;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_make_id)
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
        let v = make_id(x0, x1, x2);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_Queue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_queue(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b78d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_queue)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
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
        let (stream, hold, a2, a3) = (
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        if let Ok(v) = queue(c, stream, hold, a2, a3) {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_64d8, a_bank_validate, "SND_BankValidate"),
    (0x003b_6528, a_bank_get_size, "SND_BankGetSize"),
    (0x003b_6a38, a_get_stream, "SNDSTRM_GetStream"),
    (0x003b_78d8, a_queue, "SNDSTRM_Queue"),
    (0x003b_8d98, a_midi_get_slot, "SNDMIDI_GetSlot"),
    (0x003c_6540, a_bank_get_patch, "SND_BankGetPatch"),
    (0x003d_8008, a_make_id, "SPCH_MakeId"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill, fresh};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 400;

    /// This module's private fixture range (`DATA + 0x62_0000` .. `+ 0x62_8000`), its gate word
    /// and magic.
    const BASE: u32 = DATA + 0x62_0000;
    const SPAN: u32 = 0x8000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x5d10_0003;
    /// The fake's call counter, the call that unwinds, the results of the body under test, the
    /// fake's whole `v0` answer and its argument journal.
    const FAKE_N: u32 = BASE + 0x4;
    const UNWIND_AT: u32 = BASE + 0x8;
    const RESULT: u32 = BASE + 0x20;
    const ANSWER: u32 = BASE + 0x40;
    const JOURNAL: u32 = BASE + 0x100;

    /// A bank header with its patch offsets.
    const BANK: u32 = BASE + 0x5000;
    const STREAM: u32 = BASE + 0x6000;

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// `low` with a random upper word: zero, positive or with the sign bit.
    fn whole(r: &mut Rng, low: u32) -> u64 {
        let upper = match r.next_u32() % 3 {
            0 => 0,
            1 => r.next_u32() >> 1 | 1,
            _ => r.next_u32() | 0x8000_0000,
        };
        (upper as u64) << 32 | low as u64
    }

    /// `SNDSTRM_QueueRequest`, gated: journals the four arguments it is handed, the mode (`t0`,
    /// tested as a whole register) and the entry address, clobbers the caller-saved
    /// registers, answers the whole doubleword at `ANSWER`, and returns or unwinds. With the gate
    /// off it runs what the slot held.
    fn fake_queue_request(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(FAKE_N);
        c.bus.write32(FAKE_N, n + 1);
        for (i, reg) in [A0, A1, A2, A3, T0].into_iter().enumerate() {
            let v = c.g[reg][0];
            c.bus.write64(JOURNAL + 0x40 * n + 8 * i as u32, v);
        }
        c.bus.write32(JOURNAL + 0x40 * n + 0x30, c.pc);
        for (i, reg) in [AT, V1, A0, A1, A2, A3, T0, T1, T2, T3]
            .into_iter()
            .enumerate()
        {
            c.g[reg][0] = 0x1111_0000_0000_1000 + i as u64;
        }
        c.g[V0][0] = c.bus.read64(ANSWER);
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x003b_76e8, fake_queue_request);
        });
        c.bus.write32(GATE, MAGIC);
    }

    type Fix = dyn Fn(&mut Cpu, &mut Rng, u32);

    fn setup(c: &mut Cpu, seed: u32, entry: u32, fix: &Fix) {
        let mut r = fakes::machine(c, seed, 0x5d10_0000_0000 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        c.bus.write32(UNWIND_AT, u32::MAX);
        fix(c, &mut r, seed);
    }

    /// The whole `v0` and `pc` as the body leaves them (`sp` is not compared: the typed side
    /// keeps no frame).
    macro_rules! with_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
                c.bus.write32(RESULT + 8, c.pc);
            }
        };
    }

    with_v0!(new_get_stream, a_get_stream);
    with_v0!(new_queue, a_queue);
    with_v0!(new_midi_get_slot, a_midi_get_slot);
    with_v0!(new_bank_get_patch, a_bank_get_patch);
    with_v0!(new_make_id, a_make_id);

    /// The boundary run.
    fn check(entry: u32, typed: fn(&mut Cpu), fix: &Fix) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| setup(c, seed, entry, fix),
            fakes::kernel_map,
            &[],
        );
    }

    /// An index into a table of `count` entries, by `kind` (0 to 9): one below, at and one above
    /// the count, 0, a random one, whole negative ones, one in range on its low word alone (the
    /// upper word positive, then with the sign bit), and -1 without its sign extension. Where the
    /// table the fixtures lay out is shorter than `count`, the first three are random ones too.
    fn index(r: &mut Rng, kind: u32, count: u32) -> u64 {
        const LAID_OUT: u32 = 0x104;
        let any = (r.next_u32() % count.clamp(1, LAID_OUT)) as u64;
        match kind {
            0..=2 if count > LAID_OUT => any,
            0 => (count as u64).wrapping_sub(1),
            1 => count as u64,
            2 => count as u64 + 1,
            3 => 0,
            4 => any,
            5 => -1i64 as u64,
            6 => (-2 - (r.next_u32() % 3) as i64) as u64,
            7 => (1 + (r.next_u32() >> 2) as u64) << 32 | any,
            8 => ((r.next_u32() | 0x8000_0000) as u64) << 32 | any,
            _ => 0xffff_ffff,
        }
    }

    /// Paths: id at or past the count (7 cycles), negative id (9), in range (12). The counts tell
    /// an unsigned byte from a signed one, the bytes next to it and the words before the table
    /// are never zero.
    #[test]
    fn get_stream_boundary() {
        check(0x003b_6a38, new_get_stream, &|c, r, seed| {
            for i in 0..0x108 {
                c.bus.write32(STREAMS - 0x10 + 4 * i, r.next_u32() | 1);
            }
            let count = [0, 1, 8, 0x7f, 0x80, 0xff][(seed / 10 % 6) as usize];
            c.bus.write32(STATE + ST_STREAM_COUNT - 2, 0x5a5a_5a5a);
            c.bus.write8(STATE + ST_STREAM_COUNT, count as u8);
            c.g[A0][0] = index(r, seed % 10, count);
        });
    }

    /// One call, mode 0 whatever `t0` held, whole arguments and a whole answer.
    fn queue_fix(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        for reg in [A0, A1, A2, A3, T0] {
            let low = r.next_u32();
            c.g[reg][0] = whole(r, low);
        }
        let low = r.next_u32();
        let answer = whole(r, low);
        c.bus.write64(ANSWER, answer);
    }

    #[test]
    fn queue_boundary() {
        check(0x003b_78d8, new_queue, &queue_fix);
    }

    /// The one call unwinds: one call made, `pc` the unwind address, and the fixture range (the
    /// journal included) the recorded outcome. `sp` is not compared.
    #[test]
    fn queue_unwinds() {
        for seed in 0..SEEDS / 8 {
            let end = |f: fn(&mut Cpu)| {
                let mut c = fresh();
                setup(&mut c, seed, 0x003b_78d8, &queue_fix);
                c.bus.write32(UNWIND_AT, 0);
                f(&mut c);
                assert_eq!(c.bus.read32(FAKE_N), 1, "seed {seed}: calls");
                assert_eq!(c.pc, 0xdead_0000, "seed {seed}: pc");
                (0..SPAN / 4)
                    .map(|i| c.bus.read32(BASE + 4 * i))
                    .collect::<Vec<u32>>()
            };
            let typed = end(new_queue);
            {
                use crate::difftest::vectors::{Digest, check_outcome};
                let mut d = Digest::default();
                for &w in &typed {
                    d.u64(w.into());
                }
                check_outcome(seed, &d);
            }
        }
    }

    /// The real `SNDSTRM_QueueRequest` behind it, up to its first two refusals: -8 without a
    /// stream (which an id in range on its low word alone does not have either) and -13 for a
    /// stream without a free request.
    #[test]
    fn queue_reaches_the_real_callee() {
        check(0x003b_78d8, new_queue, &|c, r, seed| {
            queue_fix(c, r, seed);
            c.bus.write32(GATE, 0);
            c.bus.write8(STATE + ST_STREAM_COUNT, 2);
            c.bus.write32(STREAMS, STREAM);
            c.bus.write32(STREAMS + 4, STREAM);
            c.g[A0][0] = index(r, seed % 10, 2);
        });
    }

    /// Paths: negative handle (5 cycles), slot bits 16 to 31 (8), a slot compared (15) with and
    /// without a match; slots 0 and 15 both found. By seed: the owner's handle, one bit off it,
    /// the owner's with the sign bit (sign-extended, then not), the owner's under a nonzero upper
    /// word, and the bare slot number. The handle is also stored where slots 16 to 31 would be
    /// and in the slot 16 below, so only the slot test refuses those.
    #[test]
    fn midi_get_slot_boundary() {
        check(0x003b_8d98, new_midi_get_slot, &|c, r, seed| {
            fill(c, r, MIDI_SLOTS, 32 * MIDI_SLOT_SIZE / 4);
            let slot = seed / 6 % 32;
            let owner = r.next_u32() & 0x7fff_ffe0 | slot;
            let (stored, handle) = match seed % 6 {
                0 => (owner, owner as u64),
                1 => (owner ^ 1 << (r.next_u32() % 32), owner as u64),
                2 => (owner | 0x8000_0000, sx(owner | 0x8000_0000)),
                3 => (owner | 0x8000_0000, (owner | 0x8000_0000) as u64),
                4 => {
                    let upper = 1 + (r.next_u32() >> 2);
                    (owner, (upper as u64) << 32 | owner as u64)
                }
                _ => (slot, slot as u64),
            };
            for s in [slot, slot % 16] {
                let at = MIDI_SLOTS + s * MIDI_SLOT_SIZE + MIDI_SLOT_HANDLE;
                c.bus.write32(at, stored);
            }
            c.g[A0][0] = handle;
        });
    }

    /// Paths: index at or past the count (6 cycles), a zero offset (10), a patch (11). Negative
    /// whole indices pass the test and read from the low word, before the table or in it. The
    /// counts tell the unsigned halfword from a byte and from a signed one; offsets run both ways.
    #[test]
    fn bank_get_patch_boundary() {
        check(0x003c_6540, new_bank_get_patch, &|c, r, seed| {
            for i in 0..0x118 {
                let any = r.next_u32();
                let offset = pick(r, &[0, any, any & 0xffff, any | 0xffff_0000, 1]);
                c.bus.write32(BANK - 0x20 + 4 * i, offset);
            }
            let count = [0, 1, 9, 0x0103, 0x8001][(seed / 10 % 5) as usize];
            c.bus.write16(BANK + 4, r.next_u32() as u16);
            c.bus.write16(BANK + BANK_PATCH_COUNT, count as u16);
            c.g[A0][0] = whole(r, BANK);
            c.g[A1][0] = index(r, seed % 10, count);
        });
    }

    /// The one path (7 cycles): ids as the game makes them (1, 0, an event number), and whole
    /// random registers, whose bits above the two bytes and the halfword must not show.
    #[test]
    fn make_id_boundary() {
        check(0x003d_8008, new_make_id, &|c, r, seed| {
            let args = if seed % 4 == 0 {
                [1, 0, 0x209a + seed / 4]
            } else {
                [r.next_u32(), r.next_u32(), r.next_u32()]
            };
            for (reg, v) in [A0, A1, A2].into_iter().zip(args) {
                c.g[reg][0] = whole(r, v);
            }
        });
    }

    // --- Native tests of the bank table. -----------------------------------------------------

    /// A table of four banks: slot 0 free, 1 ready, 2 locked (both on one header whose size word
    /// is 0x12345678), and no slot 3.
    fn bank_machine() -> Box<Cpu> {
        const HEADER: u32 = 0x0010_0000;
        let mut c = Cpu::detached();
        crate::snd_state::with_settings(&mut c, |s| s.options.set.max_banks = 4);
        c.sw(HEADER + BANK_SIZE, 0x1234_5678);
        let ready = BankSlot {
            header: HEADER,
            ..BankSlot::default()
        };
        let locked = BankSlot { locked: 1, ..ready };
        snd(&mut c).banks = vec![BankSlot::default(), ready, locked];
        c
    }

    /// Free, ready and locked slots; ids out of range on the whole register (negative, at the
    /// count, in range on the low word only) and an id in range with no slot behind it.
    #[test]
    fn bank_validate_reads_the_table() {
        let mut c = bank_machine();
        assert_eq!(bank_validate(&mut c, 0), ERR_HANDLE);
        assert_eq!(bank_validate(&mut c, 1), 0);
        assert_eq!(bank_validate(&mut c, 2), ERR_LOCKED);
        assert_eq!(bank_validate(&mut c, 3), ERR_HANDLE);
        assert_eq!(bank_validate(&mut c, 4), ERR_HANDLE);
        assert_eq!(bank_validate(&mut c, -1i64 as u64), ERR_HANDLE);
        assert_eq!(bank_validate(&mut c, 1 << 32 | 1), ERR_HANDLE);
        assert_eq!(bank_validate(&mut c, 0xffff_ffff), ERR_HANDLE);
    }

    /// The size word of the slot's (guest) header.
    #[test]
    fn bank_get_size_reads_the_header() {
        let mut c = bank_machine();
        assert_eq!(bank_get_size(&mut c, 1), 0x1234_5678);
        assert_eq!(bank_get_size(&mut c, 2), 0x1234_5678);
    }
}
