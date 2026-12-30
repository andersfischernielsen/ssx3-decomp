//! `asyncsys` (sound system, bank manager/monitor, audio and stream states).
//!
//! Native rewrites of the first sound-async block (cluster n20, list
//! `list-n20-sound-asyncsys-1`): the `SSXAudioSystem` accessors, `Audio_GetFrameRate`, the
//! sound-bank instance constructor/destructor/unload chain and `SndLoadQueue`'s asynchronous
//! load state machine (`Update`, `StartNext`).
//!
//! Guest state (`cAsyncSys`, the bank records, the four ring queues and the filename slots)
//! stays in guest RAM at its address and layout because other areas are still register-level;
//! fields are accessed through named offsets. Calls still go by address so the call sequence and
//! arguments match the old bodies (calls to this file's own functions are by address too).
//!
//! Not reproduced on purpose: cycle charges, event delivery in the unload/list loops, the
//! register saves and frames of the old bodies, the scratch registers and `v0` leftovers of the
//! void functions other than `Update`, and stale argument registers the callees ignore (handled by
//! the dropped-argument audit).

use crate::abi::{arg64, ret, set_ret};
use crate::call::{Unwound, gvcall};
use crate::guest_call;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{ASYNC_SYS, CircBuffer, SsxAudio, read_audio_base, with_audio_base};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::view_man::{view_camera, view_count};
use ssx3_game_sys::ea_stream_file::async_file_get_result_value;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. -----------------------------------------------

/// `SSXAudioSystem` globals: audio instance (`gp + 0x410`), game/world pointer (`gp - 0x848`).
const AUDIO_INSTANCE_GP: i32 = 0x410;
const AUDIO_APP_GP: i32 = -0x848;

/// The app's `+0x84` is the game module, whose `+0x84` is the view manager (`cGameViewMan`:
/// `m_uiNumView` at `+0x10`, `PlayerCamera[i]` at `+4 + 4 * i`, read through the typed helpers).
const WORLD_AUDIO: u32 = 0x84;
#[cfg(test)]
const APP_WORLD: u32 = 0x84;
const APP_BE: u32 = 0x78;
#[cfg(test)]
const APP_VIEW_COUNT: u32 = 0x10;
#[cfg(test)]
const APP_VIEWS: u32 = 0x84;

/// `SndBank` (`cBankInstance`) fields: status, bank handle, allocation location, sound memory
/// handle, main-memory data and size, next/prev share links, filename bytes.
const BANK_STATUS: u32 = 0x0;
const BANK_HANDLE: u32 = 0x4;
const BANK_ALLOC_LOCATION: u32 = 0x8;
const BANK_SOUND_HANDLE: u32 = 0xc;
const BANK_MAIN_DATA: u32 = 0x10;
const BANK_MAIN_SIZE: u32 = 0x14;
const BANK_NEXT: u32 = 0x18;
const BANK_PREV: u32 = 0x1c;
const BANK_FILENAME: u32 = 0x20;

/// `cAsyncSys` fields.
const ASYNC_HANDLE: u32 = 0x0;
#[cfg(test)]
const ASYNC_BUSY: u32 = 0x4;
const ASYNC_FILENAMES: u32 = 0xc;
#[cfg(test)]
const ASYNC_USER_HANDLE: u32 = 0x18c;
#[cfg(test)]
const ASYNC_FILENAME_INDEX: u32 = 0x19c;
#[cfg(test)]
const ASYNC_MEM_TYPE: u32 = 0x1ac;
#[cfg(test)]
const ASYNC_MAIN_MEM_FLAGS: u32 = 0x1bc;
#[cfg(test)]
const ASYNC_BUFFER: u32 = 0x1cc;
#[cfg(test)]
const ASYNC_BUFFER_SIZE: u32 = 0x1d0;
const ASYNC_VTABLE: u32 = 0x1d4;

/// `cCircBuffer` fields.
#[cfg(test)]
const QUEUE_ARRAY: u32 = 0x4;
#[cfg(test)]
const QUEUE_HEAD: u32 = 0x8;
#[cfg(test)]
const QUEUE_TAIL: u32 = 0xc;

/// `eSoundMemLocation`: Dynamic 0 and Sound 2 share the shared-buffer reload path; Main 1 asks
/// the owner for main memory instead.
const MEM_DYNAMIC: i32 = 0;
const MEM_MAIN: i32 = 1;
const MEM_SOUND: i32 = 2;

/// `eAsyncFileResult`: Invalid -1, Pending 0, Done 1.
const ASYNC_DONE: u64 = 1;
/// `eSndBankAddResult`: Uploaded 7 (only the header stays resident).
const SNDBANK_ADD_UPLOADED: u64 = 7;

/// The owner's methods that `SndLoadQueue_Update` calls, by vtable slot.
const OWNER_ALLOCATE: u32 = 3;
const OWNER_LOAD_DONE: u32 = 5;
/// The bank and result the owner hears of; a failed load has no bank.
const NO_BANK: u64 = u64::MAX;
const LOAD_OK: u64 = 0;
const LOAD_FAILED: u64 = 2;

/// The callees of the async sound system (all still register-level).
const ASYNC_FILE_IS_DONE: u32 = 0x003d_f980;
const SND_BANK_ADD: u32 = 0x003b_6098;
const SND_BANK_REMOVE: u32 = 0x003b_6300;
const SND_BANK_HEADER_SIZE: u32 = 0x003b_6528;
const SND_BANK_HEADER_COPY: u32 = 0x003b_6548;
const EA_MEM_COPY: u32 = 0x003e_6574;
const LOAD_QUEUE_FINISH_CURRENT: u32 = 0x0028_9df0;
const SND_LOAD_QUEUE_START_NEXT: u32 = 0x0028_a298;

// --- Helpers. -------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn wr8(c: &mut Cpu, a: u32, v: u8) {
    c.sb(a, v as u64);
}

/// One of the load queue's four rings (`cAsyncSys`' `mUserHandle`, `mFilenameIndex`, `mMemType`,
/// `mMainMemFlags`): typed `cCircBuffer`s of the audio system, their arrays heap blocks.
#[derive(Clone, Copy)]
pub(crate) enum Ring {
    UserHandle,
    FilenameIndex,
    MemType,
    MainMemFlags,
}

fn ring_ref(a: &SsxAudio, ring: Ring) -> &CircBuffer {
    match ring {
        Ring::UserHandle => &a.async_user_handle,
        Ring::FilenameIndex => &a.async_filename_index,
        Ring::MemType => &a.async_mem_type,
        Ring::MainMemFlags => &a.async_main_mem_flags,
    }
}

fn ring_mut(a: &mut SsxAudio, ring: Ring) -> &mut CircBuffer {
    match ring {
        Ring::UserHandle => &mut a.async_user_handle,
        Ring::FilenameIndex => &mut a.async_filename_index,
        Ring::MemType => &mut a.async_mem_type,
        Ring::MainMemFlags => &mut a.async_main_mem_flags,
    }
}

/// A ring of the queue `queue` (the `cAsyncSys` base).
pub(crate) fn ring_state(c: &mut Cpu, queue: u32, ring: Ring) -> CircBuffer {
    read_audio_base(c, queue, ASYNC_SYS, |a| *ring_ref(a, ring))
}

/// Set a ring's tail.
pub(crate) fn ring_set_tail(c: &mut Cpu, queue: u32, ring: Ring, tail: i32) {
    with_audio_base(c, queue, ASYNC_SYS, |a| ring_mut(a, ring).tail = tail);
}

/// Set a ring's head.
pub(crate) fn ring_set_head(c: &mut Cpu, queue: u32, ring: Ring, head: i32) {
    with_audio_base(c, queue, ASYNC_SYS, |a| ring_mut(a, ring).head = head);
}

/// `mBusy`.
pub(crate) fn async_busy(c: &mut Cpu, queue: u32) -> u32 {
    read_audio_base(c, queue, ASYNC_SYS, |a| a.async_busy as u32)
}

/// Set `mBusy`.
pub(crate) fn set_async_busy(c: &mut Cpu, queue: u32, v: u32) {
    with_audio_base(c, queue, ASYNC_SYS, |a| a.async_busy = v as i32);
}

/// A `cCircBuffer`'s oldest element (Peek), -1 (`u32::MAX`) when the head equals the tail.
pub(crate) fn peek_queue(c: &mut Cpu, queue: u32, ring: Ring) -> u32 {
    let r = ring_state(c, queue, ring);
    if r.head != r.tail {
        rd32(c, r.array.wrapping_add((r.tail as u32).wrapping_shl(2)))
    } else {
        u32::MAX
    }
}

/// Advance a non-empty queue's tail, wrapping to 0 at the array size (a signed comparison).
/// Returns what the game's inlined copies leave in `v0`: the next index for an empty queue, else
/// whether it is below the size.
fn pop_queue(c: &mut Cpu, queue: u32, ring: Ring) -> u64 {
    let r = ring_state(c, queue, ring);
    let next = (r.tail as u32).wrapping_add(1);
    if r.head == r.tail {
        return sx(next);
    }
    let below = (next as i32) < r.array_size;
    ring_set_tail(c, queue, ring, if below { next as i32 } else { 0 });
    below.into()
}

/// The filename slot pointer `self->mFilename[index]` with the old body's 32-bit wrapping
/// (`index << 6`, `+ 0xc`, `self + offset`).
fn filename_ptr(this: u32, index: u32) -> u32 {
    this.wrapping_add(index.wrapping_shl(6).wrapping_add(ASYNC_FILENAMES))
}

fn gp(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

// --- SSXAudioSystem accessors and leaves. ---------------------------------------------------

/// `void* SSXAudioSystem_GetInstance()` (0x0028b180): the audio system object at `gp + 0x410`.
pub fn ssx_audio_system_get_instance(c: &mut Cpu) -> u32 {
    let at = gp(c, AUDIO_INSTANCE_GP);
    rd32(c, at)
}

/// `bool SSXAudioSystem_IsInGame()` (0x0028b1b0): whether `SSXApp->Game` (`world + 0x84`) is
/// non-zero.
pub fn ssx_audio_system_is_in_game(c: &mut Cpu) -> u32 {
    let world = rd32(c, gp(c, AUDIO_APP_GP));
    let game = rd32(c, world.wrapping_add(WORLD_AUDIO));
    (game != 0) as u32
}

/// `void* SSXAudioSystem_GetApp()` (0x0028b1c0): the application object (`gp - 0x848`).
pub fn ssx_audio_system_get_app(c: &mut Cpu) -> u32 {
    let at = gp(c, AUDIO_APP_GP);
    rd32(c, at)
}

/// `BELibrary* SSXAudioSystem_GetBELibrary()` (0x0028b1e8): the library at `world + 0x78`.
pub fn ssx_audio_system_get_be_library(c: &mut Cpu) -> u32 {
    let world = rd32(c, gp(c, AUDIO_APP_GP));
    rd32(c, world.wrapping_add(APP_BE))
}

/// `int SSXAudioSystem_GetViewCount()` (0x0028b1f8): the view manager's `m_uiNumView`
/// (`app->game->view_man`).
pub fn ssx_audio_system_get_view_count(c: &mut Cpu) -> u32 {
    let world = rd32(c, gp(c, AUDIO_APP_GP));
    let game = rd32(c, world.wrapping_add(WORLD_AUDIO));
    let view_man = c.read_object::<GameModule, _>(game, |g| g.view_man);
    view_count(c, view_man)
}

/// `void *SSXAudioSystem_GetView(int i)` (0x0028b210): the view manager's `PlayerCamera[i]`
/// (`app->game->view_man`; an index past the two cameras reads the word there, as the old raw
/// access did).
pub fn ssx_audio_system_get_view(c: &mut Cpu, i: u32) -> u32 {
    let world = rd32(c, gp(c, AUDIO_APP_GP));
    let game = rd32(c, world.wrapping_add(WORLD_AUDIO));
    let view_man = c.read_object::<GameModule, _>(game, |g| g.view_man);
    view_camera(c, view_man, i)
}

/// `int Audio_GetFrameRate(void)` (0x0028b240): the fixed 60 Hz rate.
pub fn audio_get_frame_rate() -> u32 {
    0x3c
}

// --- Sound bank instance. -------------------------------------------------------------------

/// `SndBank_ctor(SndBank *self)` (0x0028b248): empty instance (`-1` sentinels at `+0x4` and
/// `+0xc`, everything else zero, empty filename); returns `this`.
pub fn snd_bank_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this.wrapping_add(BANK_SOUND_HANDLE), u32::MAX);
    wr32(c, this.wrapping_add(BANK_STATUS), 0);
    wr32(c, this.wrapping_add(BANK_HANDLE), u32::MAX);
    wr32(c, this.wrapping_add(BANK_ALLOC_LOCATION), 0);
    wr32(c, this.wrapping_add(BANK_MAIN_DATA), 0);
    wr32(c, this.wrapping_add(BANK_MAIN_SIZE), 0);
    wr32(c, this.wrapping_add(BANK_NEXT), 0);
    wr32(c, this.wrapping_add(BANK_PREV), 0);
    wr8(c, this.wrapping_add(BANK_FILENAME), 0);
    this
}

/// `void SndBank_dtor(self, flags)` (0x0028b278): unload, unlink and free the bank's memory,
/// then `operator delete(this)` when bit 0 of `flags` is set.
pub fn snd_bank_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    ssx3_game_fe::menu_audio_lifetime_support::call_unload_bank_adapter(c, this)?;
    crate::bankmanager::call_snd_bank_unlink(c, this)?;
    crate::bankmanager::call_snd_bank_free_memory(c, this)?;
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void SndBank_UnloadLinked(SndBank* self)` (0x0028b2d0): walk the share ring through
/// `+0x18` (sentinel `self`) and unload every node; nothing when the link is null or already
/// the sentinel.
pub fn snd_bank_unload_linked(c: &mut Cpu, this: u32) -> R<()> {
    let mut p = rd32(c, this.wrapping_add(BANK_NEXT));
    if p != 0 && p != this {
        loop {
            ssx3_game_fe::menu_audio_lifetime_support::call_unload_bank_adapter(c, p)?;
            p = rd32(c, p.wrapping_add(BANK_NEXT));
            if p == this {
                break;
            }
        }
    }
    Ok(())
}

// --- Asynchronous sound load queue. ---------------------------------------------------------

/// The oldest entry of one of the queue's four rings as a whole register.
fn front(c: &mut Cpu, queue: u32, ring: Ring) -> u64 {
    sx(peek_queue(c, queue, ring))
}

/// The owner's method `slot` with the front load's user handle, then `args`.
fn call_owner(c: &mut Cpu, queue: u32, slot: u32, args: &[u64]) -> R<u64> {
    let method = rd32(c, queue.wrapping_add(ASYNC_VTABLE)).wrapping_add(slot * 8);
    let this = queue.wrapping_add(c.lh(method) as u32);
    let target = rd32(c, method.wrapping_add(4));
    let mut words = vec![sx(this), front(c, queue, Ring::UserHandle)];
    words.extend_from_slice(args);
    guest_call::call_words(c, target, &words)
}

/// `void SndLoadQueue::Update()` (0x0028aaf8): once the front load's file is read, hand the bank
/// to the sound driver, tell the owner, and start the next load. A file that failed goes to
/// `SndLoadQueue_FinishCurrent`. `this` is a whole register because callees get it unchanged.
/// Returns the `v0` that the game leaves.
pub fn snd_load_queue_update(c: &mut Cpu, this: u64) -> R<u64> {
    let queue = this as u32;
    if async_busy(c, queue) == 0 {
        return Ok(0);
    }
    let in_shared_buffer = match peek_queue(c, queue, Ring::MemType) as i32 {
        MEM_DYNAMIC | MEM_SOUND => true,
        MEM_MAIN => false,
        kind => return Ok(if kind < MEM_SOUND { 1 } else { 2 }),
    };
    let request = c.lw(queue.wrapping_add(ASYNC_HANDLE));
    let status = guest_call::call_words(c, ASYNC_FILE_IS_DONE, &[request])?;
    if status == 0 {
        return Ok(0);
    }
    if status != ASYNC_DONE {
        // What the game has in `v0` when `SndLoadQueue_FinishCurrent` leaves it alone.
        c.g[V0][0] = if in_shared_buffer { 1 } else { status };
        return guest_call::call_words(c, LOAD_QUEUE_FINISH_CURRENT, &[this, 0]);
    }
    finish_read(c, this, in_shared_buffer)?;
    set_async_busy(c, queue, 0);
    pop_queue(c, queue, Ring::UserHandle);
    pop_queue(c, queue, Ring::FilenameIndex);
    pop_queue(c, queue, Ring::MemType);
    c.g[V0][0] = pop_queue(c, queue, Ring::MainMemFlags);
    guest_call::call_words(c, SND_LOAD_QUEUE_START_NEXT, &[this])
}

/// The front load's file is read: add its bank to the sound driver and tell the owner how the load
/// ended and where the bank's memory is.
fn finish_read(c: &mut Cpu, this: u64, in_shared_buffer: bool) -> R<()> {
    let queue = this as u32;
    let request = c.lw(queue.wrapping_add(ASYNC_HANDLE));
    // The game's two words start out 0, and stay so for a request the file layer does not know.
    let (data, bytes) = async_file_get_result_value(c, request)?
        .read
        .map_or((0, 0), |read| (sx(read.data), sx(read.bytes)));
    let (bank, result, data, bytes) = if bytes as i64 <= 0 {
        let data = if in_shared_buffer { 0 } else { data };
        (NO_BANK, LOAD_FAILED, data, 0)
    } else {
        let (data, bytes) = if in_shared_buffer {
            move_to_main_memory(c, this, data, bytes)?
        } else {
            guest_call::call_words(c, SND_BANK_ADD, &[this, data])?;
            (data, bytes)
        };
        let bank = c.lw(queue.wrapping_add(ASYNC_HANDLE));
        (bank, LOAD_OK, data, bytes)
    };
    let index = peek_queue(c, queue, Ring::FilenameIndex);
    let filename = sx(filename_ptr(queue, index));
    call_owner(
        c,
        queue,
        OWNER_LOAD_DONE,
        &[bank, result, filename, data, bytes],
    )?;
    Ok(())
}

/// Adds the bank in the shared buffer to the sound driver and moves what has to stay in memory to
/// a block from the owner: the header, or the whole file, which is then added again from there.
/// Returns the block and its size.
fn move_to_main_memory(c: &mut Cpu, this: u64, data: u64, bytes: u64) -> R<(u64, u64)> {
    let queue = this as u32;
    let added = guest_call::call_words(c, SND_BANK_ADD, &[this, data])?;
    let bank = c.lw(queue.wrapping_add(ASYNC_HANDLE));
    if added == SNDBANK_ADD_UPLOADED {
        let bytes = guest_call::call_words(c, SND_BANK_HEADER_SIZE, &[bank])?;
        let block = allocate_main_memory(c, queue, bytes)?;
        let bank = c.lw(queue.wrapping_add(ASYNC_HANDLE));
        guest_call::call_words(c, SND_BANK_HEADER_COPY, &[block, bank])?;
        return Ok((block, bytes));
    }
    guest_call::call_words(c, SND_BANK_REMOVE, &[bank])?;
    let block = allocate_main_memory(c, queue, bytes)?;
    guest_call::call_words(c, EA_MEM_COPY, &[block, data, bytes])?;
    guest_call::call_words(c, SND_BANK_ADD, &[this, block])?;
    Ok((block, bytes))
}

fn allocate_main_memory(c: &mut Cpu, queue: u32, bytes: u64) -> R<u64> {
    let flags = front(c, queue, Ring::MainMemFlags);
    call_owner(c, queue, OWNER_ALLOCATE, &[bytes, flags])
}

/// `void SndLoadQueue::StartNext()` (0x0028a298, `cAsyncSys::ASYNCSYS_StartLoad`): when idle
/// and something is queued, mark busy, tell the owner through slot 2, and start the load by the
/// front memory type (0 and 2 load the named file into the shared buffer; 1 allocates main
/// memory through slots 3 and 4, then loads there or with `ASYNCFILE_load`).
pub fn snd_load_queue_start_next(c: &mut Cpu, this: u32) -> R<()> {
    if async_busy(c, this) != 0 {
        return Ok(());
    }
    let users = ring_state(c, this, Ring::UserHandle);
    if users.head == users.tail {
        return Ok(());
    }
    set_async_busy(c, this, 1);
    // The front user handle (known non-empty here).
    let user = peek_queue(c, this, Ring::UserHandle);
    gvcall(c, this, ASYNC_VTABLE, 2, &[user])?;
    let kind = peek_queue(c, this, Ring::MemType) as i32;
    match kind {
        MEM_DYNAMIC | MEM_SOUND => {
            let index = peek_queue(c, this, Ring::FilenameIndex);
            let filename = filename_ptr(this, index);
            let (buffer, buffer_size) = read_audio_base(c, this, ASYNC_SYS, |a| {
                (a.async_buffer, a.async_buffer_size as u32)
            });
            let handle = ssx3_game_fe::feasyncfile_3::call_async_file_load_into_a(
                c,
                filename,
                buffer,
                buffer_size,
            )?;
            wr32(c, this.wrapping_add(ASYNC_HANDLE), handle);
            Ok(())
        }
        MEM_MAIN => {
            let index = peek_queue(c, this, Ring::FilenameIndex);
            let filename = filename_ptr(this, index);
            let user = peek_queue(c, this, Ring::UserHandle);
            let flags = peek_queue(c, this, Ring::MainMemFlags);
            let alloc = gvcall(c, this, ASYNC_VTABLE, 3, &[user, u32::MAX, flags])?;
            let user = peek_queue(c, this, Ring::UserHandle);
            let size = gvcall(c, this, ASYNC_VTABLE, 4, &[user])?;
            let handle = if alloc != 0 {
                ssx3_game_fe::feasyncfile_3::call_async_file_load_into_a(c, filename, alloc, size)?
            } else {
                let flags = peek_queue(c, this, Ring::MainMemFlags);
                ssx3_game_fe::feasyncfile_3::call_async_file_load_a(c, filename, flags)?
            };
            wr32(c, this.wrapping_add(ASYNC_HANDLE), handle);
            Ok(())
        }
        _ => Ok(()),
    }
}

// --- Adapters. ------------------------------------------------------------------------------

fn a_ssx_audio_system_get_instance(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_instance)
}

fn e_ssx_audio_system_get_instance(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_get_instance(c)))
}

fn a_ssx_audio_system_is_in_game(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_in_game)
}

fn e_ssx_audio_system_is_in_game(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_in_game(c)))
}

fn a_ssx_audio_system_get_app(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_app)
}

fn e_ssx_audio_system_get_app(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_get_app(c)))
}

fn a_ssx_audio_system_get_be_library(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_be_library)
}

fn e_ssx_audio_system_get_be_library(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_get_be_library(c)))
}

fn a_ssx_audio_system_get_view_count(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_view_count)
}

fn e_ssx_audio_system_get_view_count(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_get_view_count(c)))
}

fn a_ssx_audio_system_get_view(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_view)
}

fn e_ssx_audio_system_get_view(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_get_view(c, a.w(0))))
}

fn a_audio_get_frame_rate(c: &mut Cpu) {
    adapt(c, e_audio_get_frame_rate)
}

fn e_audio_get_frame_rate(c: &mut Cpu, _: &Args) -> Done {
    let v = audio_get_frame_rate();
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_snd_bank_ctor(c: &mut Cpu) {
    adapt(c, e_snd_bank_ctor)
}

fn e_snd_bank_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(snd_bank_ctor(c, a.w(0))))
}

/// Finish a void function that made calls: restore the caller's return address and return when
/// the body completed; on an unwind leave `pc` where the callee left it.
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_snd_bank_dtor(c: &mut Cpu) {
    adapt(c, e_snd_bank_dtor)
}

fn e_snd_bank_dtor(c: &mut Cpu, a: &Args) -> Done {
    snd_bank_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_snd_bank_unload_linked(c: &mut Cpu) {
    adapt(c, e_snd_bank_unload_linked)
}

fn e_snd_bank_unload_linked(c: &mut Cpu, a: &Args) -> Done {
    snd_bank_unload_linked(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_snd_load_queue_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_load_queue_update(c, arg64(c, 0));
    let r = r.map(|v| c.g[V0][0] = v);
    done(c, ra, r);
}

fn a_snd_load_queue_start_next(c: &mut Cpu) {
    adapt(c, e_snd_load_queue_start_next)
}

fn e_snd_load_queue_start_next(c: &mut Cpu, a: &Args) -> Done {
    snd_load_queue_start_next(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_GetBELibrary called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_be_library(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b1e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_be_library)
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
        let v = ssx_audio_system_get_be_library(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b278;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_dtor)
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
        let r = snd_bank_dtor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_UnloadLinked called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_unload_linked(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b2d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_unload_linked)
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
        let r = snd_bank_unload_linked(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndLoadQueue_StartNext called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_load_queue_start_next(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028a298;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_load_queue_start_next)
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
        let r = snd_load_queue_start_next(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_instance(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_instance)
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
        let v = ssx_audio_system_get_instance(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsInGame called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_in_game(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b1b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_in_game)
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
        let v = ssx_audio_system_is_in_game(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Audio_GetFrameRate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_get_frame_rate(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b240;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_audio_get_frame_rate)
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
        let v = audio_get_frame_rate();
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b248;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_ctor)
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
        let v = snd_bank_ctor(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetApp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_app(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b1c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_app)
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
        let v = ssx_audio_system_get_app(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetViewCount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_view_count(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b1f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_view_count)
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
        let v = ssx_audio_system_get_view_count(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_b180,
        a_ssx_audio_system_get_instance,
        "SSXAudioSystem_GetInstance",
    ),
    (
        0x0028_b1b0,
        a_ssx_audio_system_is_in_game,
        "SSXAudioSystem_IsInGame",
    ),
    (
        0x0028_b1c0,
        a_ssx_audio_system_get_app,
        "SSXAudioSystem_GetApp",
    ),
    (
        0x0028_b1e8,
        a_ssx_audio_system_get_be_library,
        "SSXAudioSystem_GetBELibrary",
    ),
    (
        0x0028_b1f8,
        a_ssx_audio_system_get_view_count,
        "SSXAudioSystem_GetViewCount",
    ),
    (
        0x0028_b210,
        a_ssx_audio_system_get_view,
        "SSXAudioSystem_GetView",
    ),
    (0x0028_b240, a_audio_get_frame_rate, "Audio_GetFrameRate"),
    (0x0028_b248, a_snd_bank_ctor, "SndBank_ctor"),
    (0x0028_b278, a_snd_bank_dtor, "SndBank_dtor"),
    (
        0x0028_b2d0,
        a_snd_bank_unload_linked,
        "SndBank_UnloadLinked",
    ),
    (
        0x0028_a298,
        a_snd_load_queue_start_next,
        "SndLoadQueue_StartNext",
    ),
    (0x0028_aaf8, a_snd_load_queue_update, "SndLoadQueue_Update"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::driver_fakes::{self, OBJECT, OTHER, Row, Script, VIRTUAL_A, VIRTUAL_B};

    /// The gate word of this unit's fakes and its magic.
    const GATE: u32 = DATA + 0x2100;
    const MAGIC: u32 = 0x5e20_0001;
    /// Where the wrappers store `v0` for the oracle, and the fixture config words.
    const RESULT: u32 = DATA + 0x10f00;
    const CFG: u32 = DATA + 0x11000;
    const CFG_SELF: u32 = CFG;
    const CFG_SIZE: u32 = CFG + 0x8;
    const CFG_ALLOC: u32 = CFG + 0x18;
    const CFG_LOADAT_HANDLE: u32 = CFG + 0x1c;
    const CFG_LOAD_HANDLE: u32 = CFG + 0x20;
    const CFG_EMPTY_HANDLE: u32 = CFG + 0x28;
    const CFG_EMPTY_FLAGS: u32 = CFG + 0x2c;

    /// The fixture blocks (inside DATA + 0x10000 .. 0x40000).
    const SELF: u32 = DATA + 0x20000;
    const ARR_USER: u32 = DATA + 0x22000;
    const ARR_FNAME: u32 = DATA + 0x22100;
    const ARR_KIND: u32 = DATA + 0x22200;
    const ARR_FLAGS: u32 = DATA + 0x22300;
    const VT: u32 = DATA + 0x23000;
    const BUF: u32 = DATA + 0x24000;
    const ALLOC: u32 = DATA + 0x25000;

    const LEAF_SEEDS: u32 = 40;
    const START_SEEDS: u32 = 400;

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = (r.next_u32() as usize) % of.len();
        of[i]
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees (the real bodies run when the gate is off). ----------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_bank_remove s13 OVERRIDE_003B6300 f_003b6300__generated |c| answer(c, 0);
        fake_begin_load s07 OVERRIDE_0028BEB8 f_0028beb8__generated |c| {
            let this = c.bus.read32(CFG_SELF);
            if c.bus.read32(CFG_EMPTY_HANDLE) != 0 {
                let tail = c.bus.read32(this.wrapping_add(ASYNC_USER_HANDLE + QUEUE_TAIL));
                c.bus.write32(this.wrapping_add(ASYNC_USER_HANDLE + QUEUE_HEAD), tail);
            }
            answer(c, 0)
        };
        fake_alloc s07 OVERRIDE_0028BEE0 f_0028bee0__generated |c| {
            let v = c.bus.read32(CFG_ALLOC);
            answer(c, v)
        };
        fake_size s07 OVERRIDE_0028BF10 f_0028bf10__generated |c| {
            let this = c.bus.read32(CFG_SELF);
            if c.bus.read32(CFG_EMPTY_FLAGS) != 0 {
                let tail = c.bus.read32(this.wrapping_add(ASYNC_MAIN_MEM_FLAGS + QUEUE_TAIL));
                c.bus.write32(this.wrapping_add(ASYNC_MAIN_MEM_FLAGS + QUEUE_HEAD), tail);
            }
            let v = c.bus.read32(CFG_SIZE);
            answer(c, v)
        };
        fake_end_load s07 OVERRIDE_0028BF38 f_0028bf38__generated |c| answer(c, 0);
        fake_load_at s14 OVERRIDE_003DF748 f_003df748__generated |c| {
            let v = c.bus.read32(CFG_LOADAT_HANDLE);
            answer(c, v)
        };
        fake_load s14 OVERRIDE_003DF690 f_003df690__generated |c| {
            let v = c.bus.read32(CFG_LOAD_HANDLE);
            answer(c, v)
        };
        fake_bank_unload s07 OVERRIDE_0028B528 f_0028b528__generated |c| answer(c, 0);
        fake_bank_unlink s07 OVERRIDE_0028B730 f_0028b730__generated |c| answer(c, 0);
        fake_bank_free s07 OVERRIDE_0028B650 f_0028b650__generated |c| answer(c, 0);
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
    }

    // --- Wrappers. ----------------------------------------------------------------------------

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    wrapped!(typed_get_instance, a_ssx_audio_system_get_instance);
    wrapped!(typed_is_in_game, a_ssx_audio_system_is_in_game);
    wrapped!(typed_get_app, a_ssx_audio_system_get_app);
    wrapped!(typed_get_be_library, a_ssx_audio_system_get_be_library);
    wrapped!(typed_get_view_count, a_ssx_audio_system_get_view_count);
    wrapped!(typed_get_view, a_ssx_audio_system_get_view);
    wrapped!(typed_get_frame_rate, a_audio_get_frame_rate);
    wrapped!(typed_bank_ctor, a_snd_bank_ctor);

    /// Boundary run for leaves with no calls (the fake-call minimum does not apply).
    fn run_leaf(typed: fn(&mut Cpu), fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            LEAF_SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Boundary run with the gated callees armed: a scrambled machine at `entry`, the fakes
    /// hooked, then `fix`.
    fn run_calls(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            c.bus.write64(RESULT, 0);
            fix(c, &mut r, seed);
        });
    }

    // --- Leaf tests. --------------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_get_instance_boundary() {
        run_leaf(typed_get_instance, &|c, r, seed| {
            c.pc = 0x0028_b180;
            let v = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(GAME_GP + AUDIO_INSTANCE_GP as u32, v);
        });
    }

    #[test]
    fn ssx_audio_system_is_in_game_boundary() {
        run_leaf(typed_is_in_game, &|c, r, seed| {
            c.pc = 0x0028_b1b0;
            let world = match seed % 5 {
                0 => 0,
                1 => DATA + 0x20000,
                _ => DATA + 0x20000 + (r.next_u32() & 0xf0),
            };
            c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
            let v = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                3 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            c.bus.write32(world.wrapping_add(WORLD_AUDIO), v);
        });
    }

    #[test]
    fn ssx_audio_system_get_app_boundary() {
        run_leaf(typed_get_app, &|c, r, seed| {
            c.pc = 0x0028_b1c0;
            let v = match seed % 4 {
                0 => 0,
                1 => DATA + 0x20000,
                _ => r.next_u32(),
            };
            c.bus.write32(GAME_GP.wrapping_sub(0x848), v);
        });
    }

    #[test]
    fn ssx_audio_system_get_be_library_boundary() {
        run_leaf(typed_get_be_library, &|c, r, seed| {
            c.pc = 0x0028_b1e8;
            let world = match seed % 4 {
                0 => 0,
                1 => DATA + 0x21000,
                _ => DATA + 0x21000 + (r.next_u32() & 0x70),
            };
            c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
            let v = match seed % 5 {
                0 => 0,
                1 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(world.wrapping_add(APP_BE), v);
        });
    }

    #[test]
    fn ssx_audio_system_get_view_count_boundary() {
        run_leaf(typed_get_view_count, &|c, r, seed| {
            c.pc = 0x0028_b1f8;
            let world = DATA + 0x21000;
            let audio = DATA + 0x22000;
            let app = DATA + 0x23000;
            c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
            c.bus.write32(world.wrapping_add(WORLD_AUDIO), audio);
            c.bus.write32(audio.wrapping_add(APP_WORLD), app);
            let v = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(app.wrapping_add(APP_VIEW_COUNT), v);
            // Half the seeds: the view manager is typed (its block stale).
            if (seed / 5) % 2 == 1 {
                crate::difftest::hold_live::<ssx3_game_base::view_man::GameViewMan>(c, app);
            }
        });
    }

    #[test]
    fn ssx_audio_system_get_view_boundary() {
        run_leaf(typed_get_view, &|c, r, seed| {
            c.pc = 0x0028_b210;
            let world = DATA + 0x21000;
            let audio = DATA + 0x22000;
            let views = DATA + 0x24000;
            c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
            c.bus.write32(world.wrapping_add(WORLD_AUDIO), audio);
            c.bus.write32(audio.wrapping_add(APP_VIEWS), views);
            fill(c, r, views.wrapping_sub(0x40), 0x30);
            let i = [0u32, 1, 3, 7, 0x4000_0003, 0x8000_0001, 0xffff_ffff][(seed % 7) as usize];
            let a0 = match seed % 4 {
                0 => sx(i),
                1 => i as u64,
                _ => ((r.next_u32() as u64) << 32) | i as u64,
            };
            c.g[A0][0] = a0;
            // Half the seeds: the view manager is typed (its block stale).
            if (seed / 7) % 2 == 1 {
                crate::difftest::hold_live::<ssx3_game_base::view_man::GameViewMan>(c, views);
            }
        });
    }

    #[test]
    fn audio_get_frame_rate_boundary() {
        run_leaf(typed_get_frame_rate, &|c: &mut Cpu, _: &mut Rng, _: u32| {
            c.pc = 0x0028_b240
        });
    }

    #[test]
    fn snd_bank_ctor_boundary() {
        run_leaf(typed_bank_ctor, &|c, r, _| {
            c.pc = 0x0028_b248;
            let this = DATA + 0x20000 + 4 * (r.next_u32() & 0x3f);
            fill(c, r, this, 0x10);
            c.g[A0][0] = sx(this);
        });
    }

    #[test]
    fn snd_bank_dtor_boundary() {
        run_calls(a_snd_bank_dtor, 0x0028_b278, LEAF_SEEDS, &|c, r, seed| {
            let this = DATA + 0x20000 + 0x40 * (seed % 8) as u32;
            fill(c, r, this, 0x40 / 4);
            c.g[A0][0] = sx(this);
            let flags = match seed % 7 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_ffff,
                5 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.g[A1][0] = sx(flags);
        });
    }

    #[test]
    fn snd_bank_unload_linked_boundary() {
        run_calls(
            a_snd_bank_unload_linked,
            0x0028_b2d0,
            LEAF_SEEDS + 30,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                fill(c, r, this, 0x40 / 4);
                let next = match seed % 7 {
                    0 => 0,
                    1 => this,
                    _ => {
                        let nodes = 1 + (seed % 5) as u32;
                        let mut link = this;
                        for i in (0..nodes).rev() {
                            let node = DATA + 0x21000 + 0x40 * i;
                            fill(c, r, node, 0x40 / 4);
                            c.bus.write32(node.wrapping_add(BANK_NEXT), link);
                            link = node;
                        }
                        link
                    }
                };
                c.bus.write32(this.wrapping_add(BANK_NEXT), next);
                c.g[A0][0] = sx(this);
            },
        );
    }

    // --- SndLoadQueue fixtures. ---------------------------------------------------------------

    fn fill_arrays(c: &mut Cpu, r: &mut Rng) {
        for arr in [ARR_USER, ARR_FNAME, ARR_KIND, ARR_FLAGS] {
            fill(c, r, arr.wrapping_sub(0x10), 0x18);
        }
    }

    fn set_queue(c: &mut Cpu, q: u32, arr: u32, size: u32, head: u32, tail: u32) {
        c.bus.write32(q, size);
        c.bus.write32(q.wrapping_add(QUEUE_ARRAY), arr);
        c.bus.write32(q.wrapping_add(QUEUE_HEAD), head);
        c.bus.write32(q.wrapping_add(QUEUE_TAIL), tail);
    }

    fn kind_queue(c: &mut Cpu, r: &mut Rng, empty: bool, kind: u32) {
        let size = 6u32;
        let tail = r.next_u32() % 4;
        let head = if empty { tail } else { (tail + 1) % size };
        set_queue(
            c,
            SELF.wrapping_add(ASYNC_MEM_TYPE),
            ARR_KIND,
            size,
            head,
            tail,
        );
        if !empty {
            let at = ARR_KIND.wrapping_add(tail.wrapping_shl(2));
            c.bus.write32(at, kind);
        }
    }

    fn set_vtable(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(SELF.wrapping_add(ASYNC_VTABLE), VT);
        let deltas = [0u16, 4, 0xfffc, 0xffc0, 0x40, 8];
        for (slot, func) in [
            (2u32, 0x0028_beb8u32),
            (3, 0x0028_bee0),
            (4, 0x0028_bf10),
            (5, 0x0028_bf38),
        ] {
            let off = slot * 8;
            let delta = deltas[(r.next_u32() as usize) % deltas.len()];
            c.bus.write16(VT + off, delta);
            c.bus.write32(VT + off + 4, func);
        }
    }

    fn start_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, SELF, 0x1d8 / 4);
        fill_arrays(c, r);
        set_vtable(c, r);
        // StartNext only calls out when idle, so make busy the rare case; the
        // earlier inversion left only 18 seeds making calls (42 in total,
        // below boundary's seeds / 4 minimum).
        let busy = if seed % 19 == 0 {
            pick(r, &[1, 1, 2, 0xffff_ffff])
        } else {
            0
        };
        c.bus.write32(SELF + ASYNC_BUSY, busy);
        c.bus.write32(SELF + ASYNC_HANDLE, r.next_u32());
        let buf_ptr = BUF.wrapping_add(r.next_u32() & 0xff);
        c.bus.write32(SELF + ASYNC_BUFFER, buf_ptr);
        c.bus.write32(SELF + ASYNC_BUFFER_SIZE, r.next_u32());
        // The user-handle queue: empty for some seeds, otherwise non-empty.
        if seed % 7 == 0 {
            let t = r.next_u32() % 6;
            set_queue(c, SELF.wrapping_add(ASYNC_USER_HANDLE), ARR_USER, 6, t, t);
        } else {
            let sz = pick(r, &[4, 6]);
            let tail = r.next_u32() % sz;
            let head = (tail + 1) % sz;
            set_queue(
                c,
                SELF.wrapping_add(ASYNC_USER_HANDLE),
                ARR_USER,
                sz,
                head,
                tail,
            );
        }
        // Decoupled from the user-queue emptiness (seed % 7) so an empty kind
        // queue is reached after slot 2, not only on the early user-empty return.
        let ksel = (seed / 7) % 7;
        let (kind_empty, kind) = match ksel {
            0 => (true, 0),
            1 => (false, 0),
            2 => (false, 1),
            3 => (false, 2),
            4 => (false, 3),
            5 => (false, 0xffff_ffff),
            _ => (false, 1),
        };
        kind_queue(c, r, kind_empty, kind);
        // The filename-index queue.
        let fempty = seed % 5 == 0;
        let tail = if seed % 3 == 0 {
            (r.next_u32() & 7) | 0x4000_0000
        } else {
            r.next_u32() & 7
        };
        if fempty {
            set_queue(
                c,
                SELF.wrapping_add(ASYNC_FILENAME_INDEX),
                ARR_FNAME,
                6,
                tail,
                tail,
            );
        } else {
            let head = tail.wrapping_add(1 + r.next_u32() % 3);
            set_queue(
                c,
                SELF.wrapping_add(ASYNC_FILENAME_INDEX),
                ARR_FNAME,
                6,
                head,
                tail,
            );
        }
        // The main-memory-flags queue: initially empty or not; slot 4 may empty it after slot 3.
        let flags_empty = seed & 1 != 0;
        let ftail = if seed % 3 == 1 {
            (r.next_u32() & 7) | 0x8000_0000
        } else {
            r.next_u32() & 7
        };
        if flags_empty {
            set_queue(
                c,
                SELF.wrapping_add(ASYNC_MAIN_MEM_FLAGS),
                ARR_FLAGS,
                6,
                ftail,
                ftail,
            );
        } else {
            let fhead = ftail.wrapping_add(1 + r.next_u32() % 3);
            set_queue(
                c,
                SELF.wrapping_add(ASYNC_MAIN_MEM_FLAGS),
                ARR_FLAGS,
                6,
                fhead,
                ftail,
            );
        }
        c.bus.write32(CFG_SELF, SELF);
        c.bus.write32(CFG_EMPTY_HANDLE, (seed >> 2) & 1);
        c.bus.write32(CFG_EMPTY_FLAGS, (seed >> 1) & 1);
        let alloc = if (seed >> 3) & 1 != 0 {
            0
        } else {
            let off = r.next_u32() & 0xff;
            ALLOC.wrapping_add(off)
        };
        c.bus.write32(CFG_ALLOC, alloc);
        let extra = r.next_u32();
        let size = pick(r, &[0, 1, 0x40, 0x100, 0xffff_ffff, extra]);
        c.bus.write32(CFG_SIZE, size);
        c.bus.write32(CFG_LOADAT_HANDLE, r.next_u32());
        c.bus.write32(CFG_LOAD_HANDLE, r.next_u32());
        c.g[A0][0] = sx(SELF);
    }

    /// Every kind of load, file status, answer about the read and answer of the driver, and one
    /// seed in two a call that changes the file or bank handle or a ring's tail. The four rings are
    /// empty, wrap, or have a size of 0 or -1.
    fn update_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        const RINGS: [u32; 4] = [
            ASYNC_USER_HANDLE,
            ASYNC_FILENAME_INDEX,
            ASYNC_MEM_TYPE,
            ASYNC_MAIN_MEM_FLAGS,
        ];
        const ENTRIES: u32 = 8;
        fill(c, r, OBJECT, 0x1d8 / 4);
        fill(c, r, OTHER, 4 * ENTRIES);
        let kind = [0, 2, 1, 1, 0, 2, 3, u32::MAX, 0x8000_0000][seed as usize % 9];
        for (n, ring) in (0..).zip(RINGS) {
            let entries = OTHER + n * 4 * ENTRIES;
            let size = driver_fakes::pick(r, &[ENTRIES, 4, 1, 0, u32::MAX]);
            let tail = r.next_u32() % (ENTRIES - 1);
            let empty = ring != ASYNC_MEM_TYPE && r.next_u32() % 4 == 0;
            let head = if empty { tail } else { tail + 1 };
            set_queue(c, OBJECT + ring, entries, size, head, tail);
            if ring == ASYNC_MEM_TYPE {
                c.bus.write32(entries + 4 * tail, kind);
            }
        }
        let busy = if seed % 23 == 22 {
            0
        } else {
            1 + r.next_u32() % 2
        };
        c.bus.write32(OBJECT + ASYNC_BUSY, busy);

        let vtable = OTHER + 0x400;
        c.bus.write32(OBJECT + ASYNC_VTABLE, vtable);
        driver_fakes::method(c, r, vtable + 8 * OWNER_ALLOCATE, VIRTUAL_A);
        driver_fakes::method(c, r, vtable + 8 * OWNER_LOAD_DONE, VIRTUAL_B);
        s.virtual_lanes(VIRTUAL_A, 4);
        s.virtual_lanes(VIRTUAL_B, 7);

        let shape = seed / 9 % 12;
        let status = [0, u64::MAX, 2, 1 | 1 << 32, 1, 1, 1, 1, 1, 1, 1, 1][shape as usize];
        s.answers(ASYNC_FILE_IS_DONE, &[status]);
        let random = r.next_u32() >> 1;
        let bytes = [
            0,
            u32::MAX,
            0x8000_0000,
            1,
            0x7fff_ffff,
            random,
            random,
            random,
        ];
        let bytes = driver_fakes::pick(r, &bytes);
        driver_fakes::async_read(c, r, s, r_shape(shape), bytes);
        let added = [7, 8, 7 | 1 << 32, 7][(seed / 108 % 4) as usize];
        s.answers(SND_BANK_ADD, &[added]);
        s.answers(SND_BANK_HEADER_SIZE, &[driver_fakes::rand64(r)]);
        // `SND_BankAdd` stores the bank's handle over the file request's.
        let bank = r.next_u32();
        s.effect(SND_BANK_ADD, move |c, time| {
            let at = c.g[A0][0] as u32;
            c.bus.write32(at, bank.wrapping_add(time));
        });
        if r.next_u32() % 2 == 0 {
            let ring = driver_fakes::pick(r, &RINGS);
            let word = driver_fakes::pick(r, &[ASYNC_HANDLE, ring + QUEUE_TAIL]);
            s.store_at(r.next_u32() % 10, OBJECT + word, r.next_u32() % ENTRIES);
        }
        c.g[A0][0] = driver_fakes::pointer(r, OBJECT);
    }

    /// Most of the reads succeed.
    fn r_shape(shape: u32) -> u32 {
        shape.saturating_sub(8)
    }

    #[test]
    fn snd_load_queue_update_boundary() {
        const READ: &[u32] = &[ASYNC_FILE_IS_DONE, VIRTUAL_B, SND_LOAD_QUEUE_START_NEXT];
        driver_fakes::check(Row {
            entry: 0x0028_aaf8,
            table: TYPED,
            seeds: 1300,
            unwind_seeds: 216,
            fixture: update_fixture,
            exits: &[
                (&[], Some(0)),
                (&[], Some(1)),
                (&[], Some(2)),
                (&[ASYNC_FILE_IS_DONE], Some(0)),
                (&[ASYNC_FILE_IS_DONE, LOAD_QUEUE_FINISH_CURRENT], None),
                // Nothing was read.
                (READ, None),
                // To the bank's own memory; from the shared buffer, the header and all of it.
                (
                    &[
                        ASYNC_FILE_IS_DONE,
                        SND_BANK_ADD,
                        VIRTUAL_B,
                        SND_LOAD_QUEUE_START_NEXT,
                    ],
                    None,
                ),
                (
                    &[
                        ASYNC_FILE_IS_DONE,
                        SND_BANK_ADD,
                        SND_BANK_HEADER_SIZE,
                        VIRTUAL_A,
                        SND_BANK_HEADER_COPY,
                        VIRTUAL_B,
                        SND_LOAD_QUEUE_START_NEXT,
                    ],
                    None,
                ),
                (
                    &[
                        ASYNC_FILE_IS_DONE,
                        SND_BANK_ADD,
                        SND_BANK_REMOVE,
                        VIRTUAL_A,
                        EA_MEM_COPY,
                        SND_BANK_ADD,
                        VIRTUAL_B,
                        SND_LOAD_QUEUE_START_NEXT,
                    ],
                    None,
                ),
            ],
            kept: &[],
            watch: &[],
        });
    }

    /// `SndLoadQueue_StartNext`: busy and empty queue returns; notify slot 2; kinds Dynamic (0),
    /// Main (1), Sound (2), other and empty; filename index empty or present (including wrapped
    /// tail addresses); flags queue empty/present and emptied by slot 4; user-handle queue
    /// emptied by slot 2 (so the alloc and size slots see -1); main-memory allocation returning
    /// null (`ASYNCFILE_load`) or a pointer (`ASYNCFILE_loadat`); the slot deltas adjusted.
    #[test]
    fn snd_load_queue_start_next_boundary() {
        run_calls(
            a_snd_load_queue_start_next,
            0x0028_a298,
            START_SEEDS,
            &|c, r, seed| {
                start_fixture(c, r, seed);
            },
        );
    }
}
