//! `src/sound/asyncsys.cpp` and `src/bx/seg_1BA100.cpp`, native (`docs/plans/single-loop.md`,
//! cluster n20, list `list-n20-sound-asyncsys-2`): the load queue cancellation and push, the
//! bank load, the async buffer allocation, the bank manager's queue-head notification, the queue
//! flush and the two `SndLoadQueue_FinishCurrent` wrappers.
//!
//! The queue object (`cAsyncSys`), its four 16-byte ring queues, its six 64-byte name slots and
//! its async buffer fields stay in guest RAM at their layout, through the named offsets below.
//! The bank instance (`cBankInstance`) keeps its fields where the sound driver and the other
//! register-level callers read them.
//!
//! Calls into code that is still register-level (the sound driver's bank calls, the EA file
//! layer, the allocator, the vtable methods of the sound manager, `strcpy`, `EATimer_Delay`, the
//! sibling load-queue functions) are `gcall`s by address, so the call logs match the old bodies'.
//! The helper `call_words` is the same call protocol, but takes and returns whole 64-bit
//! registers where the old bodies compare or forward them (the async buffer size and flags, the
//! bank handle loaded from the file layer, the queue argument handed to the bank manager's
//! vtable method).
//!
//! Event delivery inside the cancellation and flush loops is not reproduced (native code charges
//! no cycles); the typed bodies start at their entry address only (the old resume entries belong
//! to unwinding register-level code). The stale argument registers the old bodies leave behind for
//! callees that do not read them, cycle charges, stack frames and saved registers are not
//! reproduced.

/// `SndLoadQueue_FinishCurrent(queue, flush)`.
#[cfg(test)]
const LOAD_QUEUE_FINISH_CURRENT: u32 = 0x0028_9df0;
/// `SndLoadQueue_StartNext(queue)`.
#[cfg(test)]
const LOAD_QUEUE_START_NEXT: u32 = 0x0028_a298;
use crate::asyncsys::{Ring, async_busy, peek_queue, ring_set_head, ring_set_tail, ring_state};
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    ASYNC_SYS, BANK_MANAGER, SOUND_SYS, SsxAudio, read_audio_base, with_audio_base,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::vbase::vbase;
use ssx3_game_sys::eafile::{LoadedFile, ea_file_load_file_get_size_value};

type R<T> = Result<T, Unwound>;

// --- Guest data. -------------------------------------------------------------------------------

/// The async load queue (`SndLoadQueue`): busy (`+0x4`), the next name slot (`+0x8`), six
/// 64-byte name slots at `+0xc`, then four 16-byte ring queues at `+0x18c` (bank ids), `+0x19c`
/// (slot numbers), `+0x1ac` (memory types) and `+0x1bc` (memory flags); a ring is `{ u32 size;
/// u32 data; u32 head; u32 tail; }`. The async buffer pointer/size are at `+0x1cc`/`+0x1d0`;
/// `+0x1d4` is the sound manager object whose vtable method is used by the queue.
#[cfg(test)]
const Q_BUSY: u32 = 0x4;
#[cfg(test)]
const Q_SLOT: u32 = 0x8;
const Q_NAMES: u32 = 0xc;
#[cfg(test)]
const Q_RING_BANK: u32 = 0x18c;
#[cfg(test)]
const Q_RING_SLOT: u32 = 0x19c;
#[cfg(test)]
const Q_RING_TYPE: u32 = 0x1ac;
#[cfg(test)]
const Q_RING_FLAGS: u32 = 0x1bc;
#[cfg(test)]
const Q_BUFFER: u32 = 0x1cc;
#[cfg(test)]
const Q_BUFFER_SIZE: u32 = 0x1d0;
const Q_MANAGER: u32 = 0x1d4;

/// A ring queue's fields relative to its base.
#[cfg(test)]
const RING_SIZE: u32 = 0x0;
#[cfg(test)]
const RING_DATA: u32 = 0x4;
#[cfg(test)]
const RING_HEAD: u32 = 0x8;
#[cfg(test)]
const RING_TAIL: u32 = 0xc;

/// The sound bank instance (`cBankInstance`): the loaded flag (`+0`), the sound-driver handle
/// (`+4`), the allocation location (`+8`: 0 heap, 1 preloaded buffer, 2 stream memory, other
/// none), a stream memory field (`+0xc`), the data pointer/size (`+0x10`/`+0x14`) and the file
/// name (`+0x20`, 0x20 bytes).
const BANK_LOADED: u32 = 0x0;
const BANK_HANDLE: u32 = 0x4;
const BANK_LOCATION: u32 = 0x8;
const BANK_STREAM_FIELD: u32 = 0xc;
const BANK_DATA: u32 = 0x10;
const BANK_SIZE: u32 = 0x14;
const BANK_NAME: u32 = 0x20;

/// `BANK_LOCATION`.
const LOCATION_HEAP: u32 = 0;
const LOCATION_BUFFER: u32 = 1;
const LOCATION_STREAM: u32 = 2;
const STREAM_BANK_ALIGN: u32 = 0x100;

/// What `SND_BankAdd` answers when only the header has to stay in memory, and when the whole file
/// has to.
const BANK_ADD_UPLOADED: u64 = 7;
const BANK_ADD_KEPT: u64 = 8;

/// `gp + 0x524`: the sound manager pointer (the bank manager, `cSSXAudio + 0x6c98`); `+0x1d8` is
/// `cSndPlayOpts::_vb$9cSoundSys` (`cSSXAudio + 0x6e70`, a virtual-base word): its `cSoundSys`,
/// whose first word is the object with the vtable used by `SndBank_Load`.
const GP_SOUND_MANAGER: u32 = 0x524;
const MANAGER_OBJECT: u32 = SsxAudio::OPTS_VBASE - BANK_MANAGER;
/// Vtable offsets of that object's methods: before a bank is added to stream memory, and after any
/// bank was.
const SLOT_BEFORE_STREAM_BANK: u32 = 0x30;
const SLOT_BANK_LOADED: u32 = 0x38;

/// The allocator name handed to `operator_new_named` (0x00482988, a string in `.rodata`).
const NEW_NAMED_NAME: u64 = 0x0048_2988;

// --- Guest functions still called by address. --------------------------------------------------

/// `strcpy(dst, src)`.
const STRCPY: u32 = 0x0041_66f4;
/// `operator_new_named(size, name, flags, align)`.
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `SndBank_Unload(bank)` and `SndBank_UnloadLinked(bank)`.
const BANK_UNLOAD: u32 = 0x0028_b528;
const BANK_UNLOAD_LINKED: u32 = 0x0028_b2d0;
/// `EAFile_LoadFileInto(file, buffer, size)`.
const EA_FILE_LOAD_INTO: u32 = 0x003e_1bb8;
/// `SND_BankAdd(bankHandleSlot, handle)`, `SND_BankGetSize(bankIndex)`,
/// `SND_BankMove(dst, bankIndex)`.
const BANK_ADD: u32 = 0x003b_6098;
const BANK_GET_SIZE: u32 = 0x003b_6528;
const BANK_MOVE: u32 = 0x003b_6548;
/// `MEM_AllocNamed128(file, size, 0)` and `MEM_Free(ptr)`.
const MEM_ALLOC_NAMED128: u32 = 0x0025_2fa0;
const MEM_FREE: u32 = 0x0025_23a8;
/// `EATimer_Delay(ticks)` and `EA_MemFree(ptr)`.
#[cfg(test)]
const TIMER_DELAY: u32 = 0x003e_4fb0;
#[cfg(test)]
const EA_MEM_FREE: u32 = 0x0031_7e98;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The signed 32-bit `div` remainder as the EE leaves it (`HI` of `div rs, rt`); a zero divisor
/// leaves the dividend.
fn div_rem(n: i32, d: i32) -> i32 {
    if d == 0 {
        n
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        n % d
    }
}

/// `jal` to an address with whole 64-bit `a0`..`a3`; returns the whole `v0`.
fn call_words(c: &mut Cpu, target: u32, args: [u64; 4]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&args))?.v0)
}

/// Peek the tail entry of a ring queue (`0xffff_ffff` when the head equals the tail, the old
/// body's `-1`).
fn ring_peek(c: &mut Cpu, queue: u32, ring: Ring) -> u32 {
    peek_queue(c, queue, ring)
}

/// Move a ring's tail (or head) past one entry, wrapping at the size.
fn ring_next(index: i32, size: i32) -> i32 {
    let next = index.wrapping_add(1);
    if (next as i64) < (size as i64) {
        next
    } else {
        0
    }
}

/// Pop the tail entry of a ring queue, advancing the tail and wrapping at the size; `-1` (the
/// old body's `0xffff_ffff_ffff_ffff`) when the ring is empty. The empty sentinel is returned as
/// its low word; callers compare it sign-extended.
fn ring_pop(c: &mut Cpu, queue: u32, ring: Ring) -> u32 {
    let r = ring_state(c, queue, ring);
    if r.head == r.tail {
        return 0xffff_ffff;
    }
    let value = rd32(c, r.array.wrapping_add((r.tail as u32).wrapping_shl(2)));
    ring_set_tail(c, queue, ring, ring_next(r.tail, r.array_size));
    value
}

/// Advance the tail of a ring queue without reading its entry (the matching-bank case of
/// `SndLoadQueue_CancelBank`).
fn ring_pop_discard(c: &mut Cpu, queue: u32, ring: Ring) {
    let r = ring_state(c, queue, ring);
    if r.head == r.tail {
        return;
    }
    ring_set_tail(c, queue, ring, ring_next(r.tail, r.array_size));
}

/// Push `value` at the head of a ring queue when `(head + 1) % size != tail` (the ring's one
/// free slot), then advance the head and wrap at the size.
fn ring_push(c: &mut Cpu, queue: u32, ring: Ring, value: u32) {
    let r = ring_state(c, queue, ring);
    if div_rem(r.head.wrapping_add(1), r.array_size) == r.tail {
        return;
    }
    wr32(
        c,
        r.array.wrapping_add((r.head as u32).wrapping_shl(2)),
        value,
    );
    ring_set_head(c, queue, ring, ring_next(r.head, r.array_size));
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- SndLoadQueue_CancelBank. ------------------------------------------------------------------

/// `void SndLoadQueue_CancelBank(Queue* q, int bank)` (0x0028_a728, the C++
/// `cAsyncSys_ASYNCSYS_Cancel`): removes `bank` from the four parallel ring queues. When the
/// queue is busy and the current load is that bank, finishes it (`flush = 0`) and returns.
/// Otherwise inspects every entry of the bank ring (rotating the non-matching ones and their
/// slot/type/flags entries to the ring heads and dropping the matching ones); at the end starts
/// the next load when no load is in flight.
pub fn snd_load_queue_cancel_bank(c: &mut Cpu, this: u32, bank: u64) -> R<()> {
    if async_busy(c, this) != 0 {
        let current = ring_peek(c, this, Ring::UserHandle);
        if sx(current) == bank {
            crate::ssxaudio_7::call_snd_load_queue_finish_current(c, this, 0)?;
            return Ok(());
        }
    }
    let banks = ring_state(c, this, Ring::UserHandle);
    let count = div_rem(
        banks
            .head
            .wrapping_sub(banks.tail)
            .wrapping_add(banks.array_size),
        banks.array_size,
    );
    if count > 0 {
        let mut remaining = count;
        loop {
            let entry = ring_pop(c, this, Ring::UserHandle);
            if sx(entry) == bank {
                ring_pop_discard(c, this, Ring::FilenameIndex);
                ring_pop_discard(c, this, Ring::MemType);
                ring_pop_discard(c, this, Ring::MainMemFlags);
            } else {
                ring_push(c, this, Ring::UserHandle, entry);
                let v = ring_pop(c, this, Ring::FilenameIndex);
                ring_push(c, this, Ring::FilenameIndex, v);
                let v = ring_pop(c, this, Ring::MemType);
                ring_push(c, this, Ring::MemType, v);
                let v = ring_pop(c, this, Ring::MainMemFlags);
                ring_push(c, this, Ring::MainMemFlags, v);
            }
            remaining = remaining.wrapping_sub(1);
            if remaining == 0 {
                break;
            }
        }
    }
    if async_busy(c, this) == 0 {
        crate::asyncsys::call_snd_load_queue_start_next(c, this)?;
    }
    Ok(())
}

// --- SndBank_Load. -----------------------------------------------------------------------------

/// `void SndBank_Load(Bank* self, char* file, int align)` (0x0028_b320, the C++
/// `cBankInstance_Load`): replaces the bank's data with a sound bank file and hands it to the
/// sound driver. Where the file is loaded depends on the bank's location: a new heap block, the
/// buffer the bank already has, or a temporary block whose header moves to the bank's buffer. The
/// driver keeps the block, or copies the samples and leaves only the header to keep, or refuses
/// the bank. The sound manager hears before a stream-memory bank is added and after any bank.
///
/// `this`, `file` and `align` are whole registers because callees get them unchanged. Returns the
/// `v0` that `strcpy` leaves, or 0 when the file does not load.
pub fn snd_bank_load(c: &mut Cpu, this: u64, file: u64, align: u64) -> R<u64> {
    let bank = this as u32;
    call_words(c, BANK_UNLOAD, [this, 0, 0, 0])?;
    call_words(c, BANK_UNLOAD_LINKED, [this, 0, 0, 0])?;
    let loaded = match rd32(c, bank.wrapping_add(BANK_LOCATION)) {
        LOCATION_HEAP => load_into_new_block(c, file, align as u32)?,
        LOCATION_BUFFER => load_into_bank_buffer(c, bank, file)?,
        LOCATION_STREAM => load_into_new_block(c, file, STREAM_BANK_ALIGN)?,
        // Nothing is loaded, but the bank is still added.
        location => return add_bank(c, this, file, NOTHING_LOADED, location),
    };
    let Some(loaded) = loaded else {
        return Ok(0);
    };
    let location = rd32(c, bank.wrapping_add(BANK_LOCATION));
    add_bank(c, this, file, loaded, location)
}

const NOTHING_LOADED: LoadedFile = LoadedFile { buffer: 0, size: 0 };

/// `None` when the file does not load.
fn load_into_new_block(c: &mut Cpu, file: u64, align: u32) -> R<Option<LoadedFile>> {
    let loaded = ea_file_load_file_get_size_value(c, file as u32, align)?;
    Ok((loaded.buffer != 0).then_some(loaded))
}

/// Loads `file` to the buffer the bank has; `None` when that fails. The game goes by the answer of
/// the call alone: the bank's fields are read again afterwards and are not tested.
fn load_into_bank_buffer(c: &mut Cpu, bank: u32, file: u64) -> R<Option<LoadedFile>> {
    let buffer = c.lw(bank.wrapping_add(BANK_DATA));
    let size = c.lw(bank.wrapping_add(BANK_SIZE));
    if call_words(c, EA_FILE_LOAD_INTO, [file, buffer, size, 0])? == 0 {
        return Ok(None);
    }
    Ok(Some(LoadedFile {
        buffer: c.lw(bank.wrapping_add(BANK_DATA)),
        size: rd32(c, bank.wrapping_add(BANK_SIZE)),
    }))
}

/// The part of `SndBank_Load` after the file is in memory. The location is read again after each
/// call that may change it.
fn add_bank(c: &mut Cpu, this: u64, file: u64, loaded: LoadedFile, location: u32) -> R<u64> {
    let bank = this as u32;
    if location == LOCATION_STREAM {
        let stream_field = c.lw(bank.wrapping_add(BANK_STREAM_FIELD));
        // The object is in `a2` too, left from working out `this`.
        call_sound_manager(c, SLOT_BEFORE_STREAM_BANK, |object| {
            [stream_field, object, 0]
        })?;
    }
    let added = call_words(
        c,
        BANK_ADD,
        [sx(bank.wrapping_add(BANK_HANDLE)), loaded.buffer, 0, 0],
    )?;
    let location = rd32(c, bank.wrapping_add(BANK_LOCATION));
    let is_loaded = match added {
        BANK_ADD_UPLOADED => {
            keep_header(c, bank, file, loaded)?;
            true
        }
        BANK_ADD_KEPT => {
            if location == LOCATION_HEAP {
                wr32(c, bank.wrapping_add(BANK_DATA), loaded.buffer as u32);
                wr32(c, bank.wrapping_add(BANK_SIZE), loaded.size);
            }
            true
        }
        _ => {
            if location != LOCATION_BUFFER {
                call_words(c, MEM_FREE, [loaded.buffer, 0, 0, 0])?;
            }
            false
        }
    };
    wr32(c, bank.wrapping_add(BANK_LOADED), is_loaded.into());
    call_sound_manager(c, SLOT_BANK_LOADED, |object| [object, 0, 0])?;
    call_words(c, STRCPY, [sx(bank.wrapping_add(BANK_NAME)), file, 0, 0])
}

/// The driver has the samples: the header moves to the stream memory the bank has, or to a heap
/// block of its own size.
fn keep_header(c: &mut Cpu, bank: u32, file: u64, loaded: LoadedFile) -> R<()> {
    let handle = c.lw(bank.wrapping_add(BANK_HANDLE));
    let size = call_words(c, BANK_GET_SIZE, [handle, 0, 0, 0])?;
    if rd32(c, bank.wrapping_add(BANK_LOCATION)) == LOCATION_STREAM {
        let buffer = c.lw(bank.wrapping_add(BANK_DATA));
        let handle = c.lw(bank.wrapping_add(BANK_HANDLE));
        call_words(c, BANK_MOVE, [buffer, handle, 0, 0])?;
        return Ok(());
    }
    let buffer = call_words(c, MEM_ALLOC_NAMED128, [file, size, 0, 0])?;
    let handle = c.lw(bank.wrapping_add(BANK_HANDLE));
    wr32(c, bank.wrapping_add(BANK_DATA), buffer as u32);
    call_words(c, BANK_MOVE, [buffer, handle, 0, 0])?;
    call_words(c, MEM_FREE, [loaded.buffer, 0, 0, 0])?;
    wr32(c, bank.wrapping_add(BANK_SIZE), size as u32);
    Ok(())
}

/// A virtual call on the sound manager's object; `args` gets the object and gives `a1..a3`.
fn call_sound_manager(c: &mut Cpu, slot: u32, args: impl FnOnce(u64) -> [u64; 3]) -> R<u64> {
    let manager = rd32(c, (c.g[GP][0] as u32).wrapping_add(GP_SOUND_MANAGER));
    let holder = vbase(c, manager.wrapping_add(MANAGER_OBJECT));
    // `holder` is the `cSoundSys` base: its first word is `pManager`.
    let object = read_audio_base(c, holder, SOUND_SYS, |a| a.sound_sys_manager);
    let method = rd32(c, object).wrapping_add(slot);
    let this = object.wrapping_add(c.lh(method) as u32);
    let target = rd32(c, method.wrapping_add(4));
    let [a1, a2, a3] = args(sx(object));
    call_words(c, target, [sx(this), a1, a2, a3])
}

// --- SndLoadQueue_AllocAsyncBuffer. ------------------------------------------------------------

/// `void SndLoadQueue_AllocAsyncBuffer(this, size, flags)` (0x0028_a1e8, the C++
/// `cAsyncSys_ASYNCSYS_Init(uint size, ...)`): with a non-zero 64-bit `size`, allocates the
/// async load buffer with the named allocator (`operator_new_named(size, "...", flags, 0)`),
/// stores the size (low word) at `this + 0x1d0` and the buffer at `this + 0x1cc`. The flags and
/// size are forwarded whole; a zero size does nothing.
pub fn snd_load_queue_alloc_async_buffer(c: &mut Cpu, this: u32, size: u64, flags: u64) -> R<()> {
    if size != 0 {
        with_audio_base(c, this, ASYNC_SYS, |a| {
            a.async_buffer_size = size as u32 as i32
        });
        let buffer = call_words(c, OPERATOR_NEW_NAMED, [size, NEW_NAMED_NAME, flags, 0])?;
        with_audio_base(c, this, ASYNC_SYS, |a| a.async_buffer = buffer as u32);
    }
    Ok(())
}

// --- SndLoadQueue_Push. ------------------------------------------------------------------------

/// `void SndLoadQueue_Push(AsyncSys* self, int bankId, char* name, int memType, int memFlags)`
/// (0x0028_a558, the C++ `cAsyncSys::ASYNCSYS_QueueLoad`): pushes the bank id, memory type,
/// memory flags and the current name slot into the four parallel ring queues (dropping an entry
/// when its ring is full), copies the name into the current 64-byte name slot, advances the
/// name slot (wrapping at 6) and calls `SndLoadQueue_StartNext`.
pub fn snd_load_queue_push(
    c: &mut Cpu,
    this: u32,
    bank_id: u32,
    name: u32,
    mem_type: u32,
    mem_flags: u32,
) -> R<()> {
    ring_push(c, this, Ring::UserHandle, bank_id);
    ring_push(c, this, Ring::MemType, mem_type);
    ring_push(c, this, Ring::MainMemFlags, mem_flags);

    let slot = read_audio_base(c, this, ASYNC_SYS, |a| a.async_file_index as u32);
    let dst = this
        .wrapping_add(Q_NAMES)
        .wrapping_add(slot.wrapping_shl(6));
    ssx3_game_libc::mem::call_strcpy(c, dst, name)?;

    let old_slot = read_audio_base(c, this, ASYNC_SYS, |a| a.async_file_index as u32);
    with_audio_base(c, this, ASYNC_SYS, |a| {
        a.async_file_index = old_slot.wrapping_add(1) as i32;
    });
    ring_push(c, this, Ring::FilenameIndex, old_slot);
    with_audio_base(c, this, ASYNC_SYS, |a| {
        if !((a.async_file_index as i64) < 6) {
            a.async_file_index = 0;
        }
    });
    crate::asyncsys::call_snd_load_queue_start_next(c, this)?;
    Ok(())
}

// --- SndBankMan_NotifyQueueHeads. --------------------------------------------------------------

/// `void SndBankMan_NotifyQueueHeads(SndBankMan* self, int queue)` (0x0028_b0f0): picks the tail
/// entries of the bank queue (`+0x18c`) and the flag queue (`+0x1bc`) (or -1 when empty) and
/// calls vtable slot 3 of the manager object at `self + 0x1d4` with `(self + delta, first,
/// queue, second)`.
pub fn snd_bank_man_notify_queue_heads(c: &mut Cpu, this: u32, queue: u64) -> R<()> {
    let first = ring_peek(c, this, Ring::UserHandle);
    let second = ring_peek(c, this, Ring::MainMemFlags);
    let vt = rd32(c, this.wrapping_add(Q_MANAGER));
    let delta = c.lh(vt.wrapping_add(0x18)) as u32;
    let method = rd32(c, vt.wrapping_add(0x1c));
    call_words(
        c,
        method,
        [sx(this.wrapping_add(delta)), sx(first), queue, sx(second)],
    )?;
    Ok(())
}

// --- SndLoadQueue_Flush. -----------------------------------------------------------------------

/// `void SndLoadQueue_Flush(SndLoadQueue* self)` (0x0028_a230, the C++
/// `cAsyncSys_ASYNCSYS_DeInit`): calls `SndLoadQueue_FinishCurrent(self, 1)`, and while the busy
/// word remains set delays 2 ticks and calls it again; then frees the async buffer (`+0x1cc`)
/// with `EA_MemFree` and clears the buffer pointer and size.
pub fn snd_load_queue_flush(c: &mut Cpu, this: u32) -> R<()> {
    loop {
        crate::ssxaudio_7::call_snd_load_queue_finish_current(c, this, 1)?;
        if async_busy(c, this) == 0 {
            break;
        }
        ssx3_game_sys::ealib::call_adapt_timer_delay(c, 2)?;
    }
    let buffer = read_audio_base(c, this, ASYNC_SYS, |a| a.async_buffer);
    if buffer != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, buffer)?;
        with_audio_base(c, this, ASYNC_SYS, |a| {
            a.async_buffer_size = 0;
            a.async_buffer = 0;
        });
    }
    Ok(())
}

// --- SndLoadQueue_FinishCurrentOk / Fail. -------------------------------------------------------

/// `void SndLoadQueue_FinishCurrentOk(SndLoadQueue* a)` (0x002b_9e70): finishes the current
/// load without flushing (`flush = 0`).
pub fn snd_load_queue_finish_current_ok(c: &mut Cpu, this: u32) -> R<()> {
    crate::ssxaudio_7::call_snd_load_queue_finish_current(c, this, 0)?;
    Ok(())
}

/// `void SndLoadQueue_FinishCurrentFail(SndLoadQueue* a)` (0x002b_9e90): finishes the current
/// load with the queue flushed (`flush = 1`).
pub fn snd_load_queue_finish_current_fail(c: &mut Cpu, this: u32) -> R<()> {
    crate::ssxaudio_7::call_snd_load_queue_finish_current(c, this, 1)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Register adapters (the override table).

fn a_snd_load_queue_cancel_bank(c: &mut Cpu) {
    adapt(c, e_snd_load_queue_cancel_bank)
}

fn e_snd_load_queue_cancel_bank(c: &mut Cpu, a: &Args) -> Done {
    snd_load_queue_cancel_bank(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_snd_bank_load(c: &mut Cpu) {
    adapt(c, e_snd_bank_load)
}

fn e_snd_bank_load(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(snd_bank_load(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_snd_load_queue_alloc_async_buffer(c: &mut Cpu) {
    adapt(c, e_snd_load_queue_alloc_async_buffer)
}

fn e_snd_load_queue_alloc_async_buffer(c: &mut Cpu, a: &Args) -> Done {
    snd_load_queue_alloc_async_buffer(c, a.w(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_snd_load_queue_push(c: &mut Cpu) {
    adapt(c, e_snd_load_queue_push)
}

fn e_snd_load_queue_push(c: &mut Cpu, a: &Args) -> Done {
    snd_load_queue_push(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(Out::VOID)
}

fn a_snd_bank_man_notify_queue_heads(c: &mut Cpu) {
    adapt(c, e_snd_bank_man_notify_queue_heads)
}

fn e_snd_bank_man_notify_queue_heads(c: &mut Cpu, a: &Args) -> Done {
    snd_bank_man_notify_queue_heads(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_snd_load_queue_flush(c: &mut Cpu) {
    adapt(c, e_snd_load_queue_flush)
}

fn e_snd_load_queue_flush(c: &mut Cpu, a: &Args) -> Done {
    snd_load_queue_flush(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_snd_load_queue_finish_current_ok(c: &mut Cpu) {
    adapt(c, e_snd_load_queue_finish_current_ok)
}

fn e_snd_load_queue_finish_current_ok(c: &mut Cpu, a: &Args) -> Done {
    snd_load_queue_finish_current_ok(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_snd_load_queue_finish_current_fail(c: &mut Cpu) {
    adapt(c, e_snd_load_queue_finish_current_fail)
}

fn e_snd_load_queue_finish_current_fail(c: &mut Cpu, a: &Args) -> Done {
    snd_load_queue_finish_current_fail(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// SndLoadQueue_Flush called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_load_queue_flush(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028a230;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_load_queue_flush)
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
        let r = snd_load_queue_flush(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndLoadQueue_Push called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_load_queue_push(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028a558;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_load_queue_push)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = snd_load_queue_push(c, x0, x1, x2, x3, x4);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndLoadQueue_CancelBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_load_queue_cancel_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028a728;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_load_queue_cancel_bank)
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
        let ra = c.g[RA][0];
        let r = snd_load_queue_cancel_bank(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_Load called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_load(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b320;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_load)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = snd_bank_load(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        if let Ok(v) = r {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_a728,
        a_snd_load_queue_cancel_bank,
        "SndLoadQueue_CancelBank",
    ),
    (
        0x0028_a1e8,
        a_snd_load_queue_alloc_async_buffer,
        "SndLoadQueue_AllocAsyncBuffer",
    ),
    (0x0028_a558, a_snd_load_queue_push, "SndLoadQueue_Push"),
    (
        0x0028_b0f0,
        a_snd_bank_man_notify_queue_heads,
        "SndBankMan_NotifyQueueHeads",
    ),
    (0x0028_a230, a_snd_load_queue_flush, "SndLoadQueue_Flush"),
    (
        0x002b_9e70,
        a_snd_load_queue_finish_current_ok,
        "SndLoadQueue_FinishCurrentOk",
    ),
    (
        0x002b_9e90,
        a_snd_load_queue_finish_current_fail,
        "SndLoadQueue_FinishCurrentFail",
    ),
    (0x0028_b320, a_snd_bank_load, "SndBank_Load"),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin, with the external callees
// faked through their override slots and the miss hook.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::driver_fakes::{self, OBJECT, OTHER, Row, Script, VIRTUAL_A, VIRTUAL_B};

    /// The gate word of this module's fakes (the old bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x2110;
    const MAGIC: u64 = 0x5e20_0002;

    /// Fixture region (inside DATA + 0x10000..0x40000): config words, the object structs, the
    /// ring data arrays, the vtables / manager chain, the strings and extra words.
    const CFG: u32 = DATA + 0x10000;
    const CFG_FINISH_DECREMENT: u32 = CFG + 0x10;
    const OBJ: u32 = DATA + 0x11000;
    const ARR: u32 = DATA + 0x12000;
    const VTABLE: u32 = DATA + 0x14000;
    const STR: u32 = DATA + 0x15000;

    // --- Gated callee fakes. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $shard:ident :: $slot:ident / $gen:ident, $addr:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC as u32 {
                    return fall_back(c);
                }
                fakes::fake_call(c, $addr);
            }
        };
    }

    gated_fake!(
        fake_start_next,
        s07::OVERRIDE_0028A298 / f_0028a298__generated,
        LOAD_QUEUE_START_NEXT
    );
    gated_fake!(
        fake_strcpy,
        s15::OVERRIDE_004166F4 / f_004166f4__generated,
        STRCPY
    );
    gated_fake!(
        fake_new_named,
        s10::OVERRIDE_00317E30 / f_00317e30__generated,
        OPERATOR_NEW_NAMED
    );
    gated_fake!(
        fake_timer_delay,
        s14::OVERRIDE_003E4FB0 / f_003e4fb0__generated,
        TIMER_DELAY
    );
    gated_fake!(
        fake_ea_mem_free,
        s10::OVERRIDE_00317E98 / f_00317e98__generated,
        EA_MEM_FREE
    );

    /// `SndLoadQueue_FinishCurrent` logs the call; in the flush test it also drains the busy
    /// word (the old loop would otherwise spin on a fake that never clears it).
    fn fake_finish_current(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC as u32 {
            return fall_back(c);
        }
        if c.bus.read32(CFG_FINISH_DECREMENT) != 0 {
            let this = c.g[A0][0] as u32;
            let busy = c.bus.read32(this.wrapping_add(Q_BUSY));
            if busy != 0 {
                c.bus.write32(this.wrapping_add(Q_BUSY), busy - 1);
            }
        }
        fakes::fake_call(c, LOAD_QUEUE_FINISH_CURRENT);
    }

    fn install() {
        macro_rules! hook_fake {
            ($slot:path, $fake:ident) => {
                hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);
            };
        }
        hook_fake!(ee::s07::OVERRIDE_00289DF0, fake_finish_current);
        hook_fake!(ee::s07::OVERRIDE_0028A298, fake_start_next);
        hook_fake!(ee::s15::OVERRIDE_004166F4, fake_strcpy);
        hook_fake!(ee::s10::OVERRIDE_00317E30, fake_new_named);
        hook_fake!(ee::s14::OVERRIDE_003E4FB0, fake_timer_delay);
        hook_fake!(ee::s10::OVERRIDE_00317E98, fake_ea_mem_free);
    }

    fn arm(c: &mut Cpu) {
        c.bus.write32(GATE, MAGIC as u32);
    }

    // --- SndLoadQueue_CancelBank. --------------------------------------------------------------

    const RINGS: [u32; 4] = [Q_RING_BANK, Q_RING_SLOT, Q_RING_TYPE, Q_RING_FLAGS];

    /// Coherent rings of size 2-6 with 0..size-1 entries; busy 0/1; the current bank matching
    /// for the finish path on some seeds; matching entries absent, one (at a random place) or
    /// all; a few incoherent empty auxiliary rings; canonical and non-canonical bank arguments.
    /// The events inside the loop are not reached (no cycles are charged).
    fn cancel_setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ 0x0a72, 0);
        arm(c);
        let mut r = Rng(MAGIC ^ 0x28a728 ^ ((seed as u64) << 32));
        fill(c, &mut r, OBJ, 0x1e0 / 4);
        fill(c, &mut r, ARR, 0x100);
        let this = OBJ;
        let empty = seed % 7 == 0;
        let sizes: [u32; 4] = [
            2 + r.next_u32() % 5,
            2 + r.next_u32() % 5,
            2 + r.next_u32() % 5,
            2 + r.next_u32() % 5,
        ];
        let tails: [u32; 4] = [
            r.next_u32() % sizes[0],
            r.next_u32() % sizes[1],
            r.next_u32() % sizes[2],
            r.next_u32() % sizes[3],
        ];
        let min_size = *sizes.iter().min().unwrap();
        let count = if empty {
            0
        } else {
            1 + r.next_u32() % (min_size - 1)
        };
        let bank = 1 + (seed % 3) as u32;
        let mut busy = if seed % 2 == 0 { 1 } else { 0 };
        let finish_case = busy == 1 && count > 0 && seed % 4 == 0;
        if !finish_case && busy == 1 && count > 0 && seed % 12 == 10 {
            busy = 0;
        }
        let match_mode = (seed / 4) % 3;
        // The bank entries in queue order (0 is the tail).
        let mut values: Vec<u32> = (0..count).map(|_| bank + 1 + r.next_u32() % 5).collect();
        if finish_case {
            values[0] = bank;
        } else if !empty {
            if match_mode == 1 {
                let pos = (r.next_u32() % count) as usize;
                values[pos] = bank;
            } else if match_mode == 2 {
                for v in values.iter_mut() {
                    *v = bank;
                }
            }
        }
        let incoherent_slot = !empty && seed % 13 == 0;
        let incoherent_type = !empty && seed % 17 == 0;
        for k in 0..4usize {
            let size = sizes[k];
            let tail = tails[k];
            let base = this.wrapping_add(RINGS[k]);
            let data = ARR + 0x40 * k as u32;
            let mut head = (tail + count) % size;
            if (k == 1 && incoherent_slot) || (k == 2 && incoherent_type) {
                head = tail;
            }
            c.bus.write32(base + RING_SIZE, size);
            c.bus.write32(base + RING_DATA, data);
            c.bus.write32(base + RING_HEAD, head);
            c.bus.write32(base + RING_TAIL, tail);
        }
        for i in 0..count {
            let v = values[i as usize];
            let idx = (tails[0] + i) % sizes[0];
            c.bus.write32(ARR + 4 * idx, v);
            for k in 1..4usize {
                let idx = (tails[k] + i) % sizes[k];
                let val = r.next_u32();
                c.bus.write32(ARR + 0x40 * k as u32 + 4 * idx, val);
            }
        }
        c.bus.write32(this + Q_BUSY, busy);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = if seed % 23 == 0 {
            (1u64 << 32) | bank as u64
        } else {
            sx(bank)
        };
        c.pc = 0x0028_a728;
    }

    /// `SndLoadQueue_CancelBank`: the finish path, the empty queue, busy and idle tails, matching
    /// entries (single, all, none) and rotation of the parallel slot/type/flags rings, including
    /// a non-canonical bank argument and incoherent auxiliary rings. Not reached: event delivery
    /// inside the loop (native code charges no cycles) and an unwinding callee.
    #[test]
    fn snd_load_queue_cancel_bank_boundary() {
        install();
        fakes::boundary_mapped(
            a_snd_load_queue_cancel_bank,
            300,
            &cancel_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // --- SndBank_Load. -------------------------------------------------------------------------

    /// Every location with each answer of the driver, files that do not load, whole registers from
    /// the loader and the allocator, and one seed in two a call that changes a word of the bank.
    fn bank_load_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        const BANK_WORDS: [u32; 5] = [
            BANK_LOCATION,
            BANK_HANDLE,
            BANK_STREAM_FIELD,
            BANK_DATA,
            BANK_SIZE,
        ];
        fill(c, r, OBJECT, 0x40);
        fill(c, r, OTHER, 0x40);
        let location = [0, 1, 2, 3, u32::MAX][seed as usize % 5];
        c.bus.write32(OBJECT + BANK_LOCATION, location);
        let loads = seed / 5 % 6 != 0;
        let buffer = if loads {
            driver_fakes::rand64(r) | 1
        } else {
            0
        };
        driver_fakes::loaded_file(s, buffer, r.next_u32());
        s.answers(EA_FILE_LOAD_INTO, &[buffer]);
        let random = driver_fakes::rand64(r);
        let added = [7, 8, 1, 7 | 1 << 32, 8 | 1 << 32, 7, 8, random][(seed / 30 % 8) as usize];
        s.answers(BANK_ADD, &[added]);
        s.answers(BANK_GET_SIZE, &[driver_fakes::rand64(r)]);

        let (manager, holder, object, vtable) =
            (OTHER, OTHER + 0x200, OTHER + 0x240, OTHER + 0x280);
        c.bus.write32(GAME_GP + GP_SOUND_MANAGER, manager);
        c.bus.write32(manager + MANAGER_OBJECT, holder);
        c.bus.write32(holder, object);
        c.bus.write32(object, vtable);
        driver_fakes::method(c, r, vtable + SLOT_BEFORE_STREAM_BANK, VIRTUAL_A);
        driver_fakes::method(c, r, vtable + SLOT_BANK_LOADED, VIRTUAL_B);
        s.virtual_lanes(VIRTUAL_A, 3);
        s.virtual_lanes(VIRTUAL_B, 2);

        if r.next_u32() % 2 == 0 {
            let word = driver_fakes::pick(r, &BANK_WORDS);
            let value = if word == BANK_LOCATION {
                r.next_u32() % 4
            } else {
                r.next_u32()
            };
            s.store_at(r.next_u32() % 8, OBJECT + word, value);
        }
        c.g[A0][0] = driver_fakes::pointer(r, OBJECT);
        c.g[A1][0] = driver_fakes::rand64(r);
        c.g[A2][0] = driver_fakes::rand64(r);
        // About half of the seeds: the sound system's `_vb$` word is a live typed word with wrong
        // bytes behind it (no call stores to it).
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, BANK_LOAD_VBASE);
        }
    }

    /// The virtual-base word of the fixture's sound manager.
    const BANK_LOAD_VBASE: u32 = OTHER + MANAGER_OBJECT;

    #[test]
    fn snd_bank_load_boundary() {
        const LOAD: u32 = driver_fakes::CALL_WITH_PRIORITY;
        driver_fakes::check(Row {
            entry: 0x0028_b320,
            table: TYPED,
            seeds: 960,
            unwind_seeds: 240,
            fixture: bank_load_fixture,
            exits: &[
                // The file does not load.
                (&[BANK_UNLOAD, BANK_UNLOAD_LINKED, LOAD], Some(0)),
                (
                    &[BANK_UNLOAD, BANK_UNLOAD_LINKED, EA_FILE_LOAD_INTO],
                    Some(0),
                ),
                // The driver keeps the block.
                (
                    &[
                        BANK_UNLOAD,
                        BANK_UNLOAD_LINKED,
                        LOAD,
                        BANK_ADD,
                        VIRTUAL_B,
                        STRCPY,
                    ],
                    None,
                ),
                // The header moves to a new block, and to stream memory.
                (
                    &[
                        BANK_UNLOAD,
                        BANK_UNLOAD_LINKED,
                        LOAD,
                        BANK_ADD,
                        BANK_GET_SIZE,
                        MEM_ALLOC_NAMED128,
                        BANK_MOVE,
                        MEM_FREE,
                        VIRTUAL_B,
                        STRCPY,
                    ],
                    None,
                ),
                (
                    &[
                        BANK_UNLOAD,
                        BANK_UNLOAD_LINKED,
                        LOAD,
                        VIRTUAL_A,
                        BANK_ADD,
                        BANK_GET_SIZE,
                        BANK_MOVE,
                        VIRTUAL_B,
                        STRCPY,
                    ],
                    None,
                ),
                // The driver refuses the bank in the bank's own buffer, and nothing at all.
                (
                    &[
                        BANK_UNLOAD,
                        BANK_UNLOAD_LINKED,
                        EA_FILE_LOAD_INTO,
                        BANK_ADD,
                        VIRTUAL_B,
                        STRCPY,
                    ],
                    None,
                ),
                (
                    &[
                        BANK_UNLOAD,
                        BANK_UNLOAD_LINKED,
                        BANK_ADD,
                        MEM_FREE,
                        VIRTUAL_B,
                        STRCPY,
                    ],
                    None,
                ),
            ],
            kept: &[],
            watch: &[],
        });
    }

    /// A bank with its own buffer, which is 0 all along, is set to 0 by the load, or which the driver
    /// turns into a heap block.
    fn own_buffer_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        // The seeds of `bank_load_fixture` whose bank has a buffer, all with files that load.
        let nth = seed / 5 * 6 + seed % 5 + 1;
        bank_load_fixture(c, r, s, nth * 5 + 1);
        match seed % 3 {
            0 => {
                c.bus.write32(OBJECT + BANK_DATA, 0);
                s.store_at(0, OBJECT + BANK_HANDLE, r.next_u32());
            }
            1 => s.store_at(2, OBJECT + BANK_DATA, 0),
            _ => s.store_at(3, OBJECT + BANK_LOCATION, LOCATION_HEAP),
        }
    }

    /// The load has succeeded whatever the buffer is, so the bank is added.
    #[test]
    fn snd_bank_load_own_buffer() {
        driver_fakes::check(Row {
            entry: 0x0028_b320,
            table: TYPED,
            seeds: 240,
            unwind_seeds: 80,
            fixture: own_buffer_fixture,
            exits: &[
                // The driver keeps the block or refuses the bank, and the header moves.
                (
                    &[
                        BANK_UNLOAD,
                        BANK_UNLOAD_LINKED,
                        EA_FILE_LOAD_INTO,
                        BANK_ADD,
                        VIRTUAL_B,
                        STRCPY,
                    ],
                    None,
                ),
                (
                    &[
                        BANK_UNLOAD,
                        BANK_UNLOAD_LINKED,
                        EA_FILE_LOAD_INTO,
                        BANK_ADD,
                        BANK_GET_SIZE,
                        MEM_ALLOC_NAMED128,
                        BANK_MOVE,
                        MEM_FREE,
                        VIRTUAL_B,
                        STRCPY,
                    ],
                    None,
                ),
            ],
            kept: &[],
            watch: &[],
        });
    }

    // --- SndLoadQueue_AllocAsyncBuffer. --------------------------------------------------------

    /// Zero and non-zero 64-bit sizes and arbitrary full 64-bit flags: the zero path skips the
    /// allocator, the other forwards whole size and flags and stores the low words.
    fn alloc_setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ 0x0a1e, 0);
        arm(c);
        let mut r = Rng(MAGIC ^ 0x28a1e8 ^ ((seed as u64) << 32));
        fill(c, &mut r, OBJ, 0x1e0 / 4);
        let this = OBJ;
        let size: u64 = match seed % 4 {
            0 => 0,
            1 => (r.next_u32() & 0xffff0 | 0x10) as u64,
            2 => ((r.next_u32() as u64) << 32) | (r.next_u32() & 0xffff0 | 0x10) as u64,
            _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
        };
        let size = if seed % 4 == 3 && size == 0 { 1 } else { size };
        let flags = if seed % 5 == 0 {
            0
        } else {
            ((r.next_u32() as u64) << 32) | r.next_u32() as u64
        };
        c.g[A0][0] = sx(this);
        c.g[A1][0] = size;
        c.g[A2][0] = flags;
        c.g[A3][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        c.pc = 0x0028_a1e8;
    }

    /// `SndLoadQueue_AllocAsyncBuffer`: the zero-size path and non-zero sizes with whole 64-bit
    /// size and flags (including non-canonical high halves). Not reached: unwinding callees.
    #[test]
    fn snd_load_queue_alloc_async_buffer_boundary() {
        install();
        fakes::boundary_mapped(
            a_snd_load_queue_alloc_async_buffer,
            120,
            &alloc_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // --- SndLoadQueue_Push. --------------------------------------------------------------------

    /// Four rings of sizes 1-5 with independent heads/tails (each full and with room across the
    /// seeds), name slots 0-7 (wrapping at 6), arbitrary ids/types/flags and the faked `strcpy`
    /// and `StartNext`.
    fn push_setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ 0x0a55, 0);
        arm(c);
        let mut r = Rng(MAGIC ^ 0x28a558 ^ ((seed as u64) << 32));
        fill(c, &mut r, OBJ, 0x1e0 / 4);
        fill(c, &mut r, ARR, 0x100);
        let this = OBJ;
        let rings = [Q_RING_BANK, Q_RING_SLOT, Q_RING_TYPE, Q_RING_FLAGS];
        for (k, base_off) in rings.into_iter().enumerate() {
            let size = 1 + r.next_u32() % 5;
            let head = r.next_u32() % size;
            let rem = (head + 1) % size;
            let full = ((seed >> k) & 1) == 1;
            let mut tail = r.next_u32() % size;
            if full {
                tail = rem;
            } else if tail == rem {
                tail = (rem + 1) % size;
                if tail == rem {
                    tail = 0;
                }
            }
            let data = ARR + 0x40 * k as u32;
            let base = this + base_off;
            c.bus.write32(base + RING_SIZE, size);
            c.bus.write32(base + RING_DATA, data);
            c.bus.write32(base + RING_HEAD, head);
            c.bus.write32(base + RING_TAIL, tail);
        }
        c.bus.write32(this + Q_SLOT, r.next_u32() % 8);
        let name = STR + 4 * (r.next_u32() % 0x40);
        let bank = r.next_u32();
        let mem_type = r.next_u32();
        let mem_flags = r.next_u32();
        c.g[A0][0] = sx(this);
        c.g[A1][0] = bank as u64;
        c.g[A2][0] = sx(name);
        c.g[A3][0] = mem_type as u64;
        c.g[T0][0] = mem_flags as u64;
        c.pc = 0x0028_a558;
    }

    /// `SndLoadQueue_Push`: each ring full or with room, head wrap at the size, the name-slot
    /// copy destination for slots 0-7 (wrap at 6), and the final `StartNext`. Not reached:
    /// events or unwinding callees (the fakes always return).
    #[test]
    fn snd_load_queue_push_boundary() {
        install();
        fakes::boundary_mapped(
            a_snd_load_queue_push,
            240,
            &push_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // --- SndBankMan_NotifyQueueHeads. ----------------------------------------------------------

    /// Both queues empty/non-empty in all four combinations, random deltas (positive and
    /// negative), the virtual slot target and canonical and non-canonical queue arguments.
    fn notify_setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ 0x0b0f, 0);
        arm(c);
        let mut r = Rng(MAGIC ^ 0x28b0f0 ^ ((seed as u64) << 32));
        fill(c, &mut r, OBJ, 0x1e0 / 4);
        fill(c, &mut r, ARR, 0x40);
        let this = OBJ;
        let vt = VTABLE;
        let (nonempty0, nonempty1) = (seed & 1 != 0, seed & 2 != 0);
        for (k, base_off, nonempty) in [
            (0u32, Q_RING_BANK, nonempty0),
            (1u32, Q_RING_FLAGS, nonempty1),
        ] {
            let size = 2 + r.next_u32() % 4;
            let head = r.next_u32() % size;
            let tail = if nonempty {
                let mut t = r.next_u32() % size;
                if t == head {
                    t = (head + 1) % size;
                }
                t
            } else {
                head
            };
            let data = ARR + 0x40 * k;
            let base = this + base_off;
            c.bus.write32(base + RING_SIZE, size);
            c.bus.write32(base + RING_DATA, data);
            c.bus.write32(base + RING_HEAD, head);
            c.bus.write32(base + RING_TAIL, tail);
            let val = if r.next_u32() % 5 == 0 {
                0xffff_ffff
            } else {
                1 + r.next_u32() % 10
            };
            c.bus
                .write32(data + 4 * (r.next_u32() % size), r.next_u32());
            c.bus.write32(data + 4 * tail, val);
        }
        c.bus.write32(this + Q_MANAGER, vt);
        let delta = (r.next_u32() as i16) as u16;
        c.bus.write16(vt + 0x18, delta);
        c.bus.write32(vt + 0x1c, fakes::FAKE);
        let queue = if seed % 4 == 0 {
            ((r.next_u32() as u64) << 32) | r.next_u32() as u64
        } else {
            sx(r.next_u32() % 16)
        };
        c.g[A0][0] = sx(this);
        c.g[A1][0] = queue;
        c.pc = 0x0028_b0f0;
    }

    /// `SndBankMan_NotifyQueueHeads`: both queues empty/non-empty, the signed vtable delta, the
    /// head entries (including -1 values and the empty sentinel) and the queue argument passed
    /// whole in `a2`. Not reached: unwinding virtual callees (the miss fake always returns).
    #[test]
    fn snd_bank_man_notify_queue_heads_boundary() {
        install();
        fakes::boundary_mapped(
            a_snd_bank_man_notify_queue_heads,
            120,
            &notify_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // --- SndLoadQueue_Flush. -------------------------------------------------------------------

    /// Busy counts 0-3 (the fake `FinishCurrent` drains one per call), with and without the
    /// async buffer; the delay rounds and the free.
    fn flush_setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ 0x0a23, 0);
        arm(c);
        let mut r = Rng(MAGIC ^ 0x28a230 ^ ((seed as u64) << 32));
        fill(c, &mut r, OBJ, 0x1e0 / 4);
        let this = OBJ;
        c.bus.write32(CFG_FINISH_DECREMENT, 1);
        c.bus.write32(this + Q_BUSY, seed % 4);
        let buffer = if (seed / 4) % 2 == 0 { 0 } else { ARR };
        c.bus.write32(this + Q_BUFFER, buffer);
        c.bus.write32(this + Q_BUFFER_SIZE, r.next_u32() | 1);
        c.g[A0][0] = sx(this);
        c.pc = 0x0028_a230;
    }

    /// `SndLoadQueue_Flush`: 0-3 busy rounds (each calls `FinishCurrent`, then `EATimer_Delay(2)`
    /// between rounds) and with/without the buffer to free. Not reached: unwinding callees and
    /// the resume entries (the typed body starts at the entry only).
    #[test]
    fn snd_load_queue_flush_boundary() {
        install();
        fakes::boundary_mapped(
            a_snd_load_queue_flush,
            64,
            &flush_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // --- SndLoadQueue_FinishCurrentOk / Fail. --------------------------------------------------

    fn finish_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ entry as u64, 0);
        arm(c);
        c.bus.write32(CFG_FINISH_DECREMENT, 0);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = (seed as u64).wrapping_mul(0x101);
        c.pc = entry;
    }

    /// `SndLoadQueue_FinishCurrentOk`: the one call with `flush = 0` (the incoming `a1` is
    /// overwritten). Not reached: unwinding `FinishCurrent`.
    #[test]
    fn snd_load_queue_finish_current_ok_boundary() {
        install();
        fakes::boundary_mapped(
            a_snd_load_queue_finish_current_ok,
            24,
            &|c, seed| finish_setup(c, seed, 0x002b_9e70),
            fakes::kernel_map,
            &[],
        );
    }

    /// `SndLoadQueue_FinishCurrentFail`: the one call with `flush = 1`. Not reached: unwinding
    /// `FinishCurrent`.
    #[test]
    fn snd_load_queue_finish_current_fail_boundary() {
        install();
        fakes::boundary_mapped(
            a_snd_load_queue_finish_current_fail,
            24,
            &|c, seed| finish_setup(c, seed, 0x002b_9e90),
            fakes::kernel_map,
            &[],
        );
    }
}
