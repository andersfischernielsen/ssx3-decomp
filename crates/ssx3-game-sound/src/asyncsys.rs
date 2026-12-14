//! `asyncsys` (sound system, bank manager/monitor, audio and stream states).
//!
//! Native rewrites of the first sound-async block (cluster n20, list
//! `list-n20-sound-asyncsys-1`): the `SSXAudioSystem` accessors, `Audio_GetFrameRate`, the
//! sound-bank instance constructor/destructor/unload chain and `SndLoadQueue`'s asynchronous
//! load state machine (`Update`, `StartNext`).
//!
//! Guest state (`cAsyncSys`, the bank records, the four ring queues and the filename slots)
//! stays in guest RAM at its address and layout because other areas are still register-level;
//! fields are accessed through named offsets. The scratch words `AsyncFile_GetResult` writes
//! through live in a 0x60-byte scratch frame below `sp`, as large and at the offsets the old
//! body's frame gave them. Calls still go through `gcall`/`gvcall` by address so the call
//! sequence and arguments match the old bodies (calls to this file's own functions are by
//! address too).
//!
//! Not reproduced on purpose: cycle charges, event delivery in the unload/list loops, the
//! register saves and frames of the old bodies (except the scratch frame), the scratch
//! registers and `v0` leftovers of the void functions, and stale argument registers the
//! callees ignore (handled by the dropped-argument audit).

use crate::abi::{arg, ret, set_ret};
use crate::call::{gcall, gvcall, Unwound};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. -----------------------------------------------

/// `SSXAudioSystem` globals: audio instance (`gp + 0x410`), game/world pointer (`gp - 0x848`).
const AUDIO_INSTANCE_GP: i32 = 0x410;
const AUDIO_APP_GP: i32 = -0x848;

/// The audio app / view layout: world `+0x84` is the audio system, its `+0x84` the app, the
/// app's `+0x10` the listener/view count, the app's `+0x84` the player-camera array (padded by
/// one word, entries at `+4`).
const WORLD_AUDIO: u32 = 0x84;
const APP_WORLD: u32 = 0x84;
const APP_BE: u32 = 0x78;
const APP_VIEW_COUNT: u32 = 0x10;
const APP_VIEWS: u32 = 0x84;
const VIEW_PAD: u32 = 0x4;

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
const ASYNC_BUSY: u32 = 0x4;
const ASYNC_FILENAMES: u32 = 0xc;
const ASYNC_USER_HANDLE: u32 = 0x18c;
const ASYNC_FILENAME_INDEX: u32 = 0x19c;
const ASYNC_MEM_TYPE: u32 = 0x1ac;
const ASYNC_MAIN_MEM_FLAGS: u32 = 0x1bc;
const ASYNC_BUFFER: u32 = 0x1cc;
const ASYNC_BUFFER_SIZE: u32 = 0x1d0;
const ASYNC_VTABLE: u32 = 0x1d4;

/// `cCircBuffer` fields.
const QUEUE_SIZE: u32 = 0x0;
const QUEUE_ARRAY: u32 = 0x4;
const QUEUE_HEAD: u32 = 0x8;
const QUEUE_TAIL: u32 = 0xc;

/// `eSoundMemLocation`: Dynamic 0 and Sound 2 share the shared-buffer reload path; Main 1 asks
/// the owner for main memory instead.
const MEM_DYNAMIC: i32 = 0;
const MEM_MAIN: i32 = 1;
const MEM_SOUND: i32 = 2;

/// `eAsyncFileResult`: Invalid -1, Pending 0, Done 1.
const ASYNC_DONE: u32 = 1;
/// `eSndBankAddResult`: Uploaded 7 (only the header stays resident).
const SNDBANK_ADD_UPLOADED: u32 = 7;

/// The callees of the async sound system (all still register-level).
const ASYNC_FILE_IS_DONE: u32 = 0x003d_f980;
const ASYNC_FILE_GET_RESULT: u32 = 0x003d_f9d8;
const ASYNC_FILE_LOADAT: u32 = 0x003d_f748;
const ASYNC_FILE_LOAD: u32 = 0x003d_f690;
const SND_BANK_ADD: u32 = 0x003b_6098;
const SND_BANK_REMOVE: u32 = 0x003b_6300;
const SND_BANK_HEADER_SIZE: u32 = 0x003b_6528;
const SND_BANK_HEADER_COPY: u32 = 0x003b_6548;
const EA_MEM_COPY: u32 = 0x003e_6574;
const ASYNC_DO_CANCEL: u32 = 0x0028_9df0;
const SND_LOAD_QUEUE_START_NEXT: u32 = 0x0028_a298;

/// The bank instance callees (`cBankInstance_Unload`, `_UnshareBank`, `_DeallocMem` and
/// `operator delete`).
const SND_BANK_UNLOAD: u32 = 0x0028_b528;
const SND_BANK_UNLINK: u32 = 0x0028_b730;
const SND_BANK_FREE_MEMORY: u32 = 0x0028_b650;
const OPERATOR_DELETE: u32 = 0x0031_7e50;

/// The scratch frame the old bodies opened (the two pointer pairs `AsyncFile_GetResult` writes).
const SCRATCH_FRAME: u32 = 0x60;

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

/// Run `f` with a scratch frame of `size` bytes below `sp`; `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// A `cCircBuffer`'s oldest element (Peek), -1 (`u32::MAX`) when the head equals the tail.
fn peek_queue(c: &mut Cpu, q: u32) -> u32 {
    let head = rd32(c, q.wrapping_add(QUEUE_HEAD));
    let tail = rd32(c, q.wrapping_add(QUEUE_TAIL));
    if head != tail {
        let array = rd32(c, q.wrapping_add(QUEUE_ARRAY));
        let at = array.wrapping_add(tail.wrapping_shl(2));
        rd32(c, at)
    } else {
        u32::MAX
    }
}

/// Advance a non-empty queue's tail (wrapping to 0 at the array size); a no-op when head equals
/// tail. The comparison is the old body's signed 32-bit `<` (`sx` of both words).
fn pop_queue(c: &mut Cpu, q: u32) {
    let head = rd32(c, q.wrapping_add(QUEUE_HEAD));
    let tail = rd32(c, q.wrapping_add(QUEUE_TAIL));
    if head != tail {
        let next = tail.wrapping_add(1);
        let size = rd32(c, q.wrapping_add(QUEUE_SIZE));
        if (next as i32) < (size as i32) {
            wr32(c, q.wrapping_add(QUEUE_TAIL), next);
        } else {
            wr32(c, q.wrapping_add(QUEUE_TAIL), 0);
        }
    }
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

/// `int SSXAudioSystem_GetViewCount()` (0x0028b1f8): `world->audio->app->count`.
pub fn ssx_audio_system_get_view_count(c: &mut Cpu) -> u32 {
    let world = rd32(c, gp(c, AUDIO_APP_GP));
    let audio = rd32(c, world.wrapping_add(WORLD_AUDIO));
    let app = rd32(c, audio.wrapping_add(APP_WORLD));
    rd32(c, app.wrapping_add(APP_VIEW_COUNT))
}

/// `void *SSXAudioSystem_GetView(int i)` (0x0028b210): rider view `i` from the camera table
/// (`world -> +0x84 -> +0x84`, entries at `+4`; the index is shifted 32 bits).
pub fn ssx_audio_system_get_view(c: &mut Cpu, i: u32) -> u32 {
    let world = rd32(c, gp(c, AUDIO_APP_GP));
    let audio = rd32(c, world.wrapping_add(WORLD_AUDIO));
    let views = rd32(c, audio.wrapping_add(APP_VIEWS));
    let at = views.wrapping_add(i.wrapping_shl(2));
    rd32(c, at.wrapping_add(VIEW_PAD))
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
    gcall(c, SND_BANK_UNLOAD, [this])?;
    gcall(c, SND_BANK_UNLINK, [this])?;
    gcall(c, SND_BANK_FREE_MEMORY, [this])?;
    if flags & 1 != 0 {
        gcall(c, OPERATOR_DELETE, [this])?;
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
            gcall(c, SND_BANK_UNLOAD, [p])?;
            p = rd32(c, p.wrapping_add(BANK_NEXT));
            if p == this {
                break;
            }
        }
    }
    Ok(())
}

// --- Asynchronous sound load queue. ---------------------------------------------------------

/// The shared-buffer path (mem types Dynamic 0 and Sound 2) of `SndLoadQueue::Update` for a
/// completed read: register the bank, move or keep its header, notify the owner, then pop the
/// four queues and start the next load.
fn shared_load_done(c: &mut Cpu, this: u32, buf: u32, size: u32) -> R<()> {
    let add = gcall(c, SND_BANK_ADD, [this, buf])?;
    if add != SNDBANK_ADD_UPLOADED {
        let handle = rd32(c, this.wrapping_add(ASYNC_HANDLE));
        gcall(c, SND_BANK_REMOVE, [handle])?;
        // The owner's slot 3 (OnAsyncMainMemAlloc): the full size in new main memory.
        let user = peek_queue(c, this.wrapping_add(ASYNC_USER_HANDLE));
        let flags = peek_queue(c, this.wrapping_add(ASYNC_MAIN_MEM_FLAGS));
        let alloc = gvcall(c, this, ASYNC_VTABLE, 3, &[user, size, flags])?;
        gcall(c, EA_MEM_COPY, [alloc, buf, size])?;
        gcall(c, SND_BANK_ADD, [this, alloc])?;
        let user = peek_queue(c, this.wrapping_add(ASYNC_USER_HANDLE));
        let index = peek_queue(c, this.wrapping_add(ASYNC_FILENAME_INDEX));
        let filename = filename_ptr(this, index);
        let handle = rd32(c, this.wrapping_add(ASYNC_HANDLE));
        gvcall(
            c,
            this,
            ASYNC_VTABLE,
            5,
            &[user, handle, 0, filename, alloc, size],
        )?;
    } else {
        let handle = rd32(c, this.wrapping_add(ASYNC_HANDLE));
        let header_size = gcall(c, SND_BANK_HEADER_SIZE, [handle])?;
        // Only the header stays resident: the owner allocates that much and the header copies.
        let user = peek_queue(c, this.wrapping_add(ASYNC_USER_HANDLE));
        let flags = peek_queue(c, this.wrapping_add(ASYNC_MAIN_MEM_FLAGS));
        let alloc = gvcall(c, this, ASYNC_VTABLE, 3, &[user, header_size, flags])?;
        let handle = rd32(c, this.wrapping_add(ASYNC_HANDLE));
        gcall(c, SND_BANK_HEADER_COPY, [alloc, handle])?;
        let user = peek_queue(c, this.wrapping_add(ASYNC_USER_HANDLE));
        let index = peek_queue(c, this.wrapping_add(ASYNC_FILENAME_INDEX));
        let filename = filename_ptr(this, index);
        let handle = rd32(c, this.wrapping_add(ASYNC_HANDLE));
        gvcall(
            c,
            this,
            ASYNC_VTABLE,
            5,
            &[user, handle, 0, filename, alloc, header_size],
        )?;
    }
    finish_queue_update(c, this)
}

/// Clear `mBusy`, pop the tails of the four queues, and start the next load.
fn finish_queue_update(c: &mut Cpu, this: u32) -> R<()> {
    wr32(c, this.wrapping_add(ASYNC_BUSY), 0);
    pop_queue(c, this.wrapping_add(ASYNC_USER_HANDLE));
    pop_queue(c, this.wrapping_add(ASYNC_FILENAME_INDEX));
    pop_queue(c, this.wrapping_add(ASYNC_MEM_TYPE));
    pop_queue(c, this.wrapping_add(ASYNC_MAIN_MEM_FLAGS));
    gcall(c, SND_LOAD_QUEUE_START_NEXT, [this])?;
    Ok(())
}

/// `void SndLoadQueue::Update()` (0x0028aaf8): poll the load in progress by its front memory
/// type and file status, handle completion or failure, pop the queues and start the next load.
pub fn snd_load_queue_update(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this.wrapping_add(ASYNC_BUSY)) == 0 {
        return Ok(());
    }
    let kind = peek_queue(c, this.wrapping_add(ASYNC_MEM_TYPE)) as i32;
    match kind {
        MEM_DYNAMIC | MEM_SOUND => {
            let handle = rd32(c, this.wrapping_add(ASYNC_HANDLE));
            let status = gcall(c, ASYNC_FILE_IS_DONE, [handle])?;
            if status == 0 {
                return Ok(());
            }
            if (status as i32) <= 0 || status != ASYNC_DONE {
                gcall(c, ASYNC_DO_CANCEL, [this, 0])?;
                return Ok(());
            }
            framed(c, SCRATCH_FRAME, |c, base| {
                c.sw(base, 0);
                c.sw(base.wrapping_add(4), 0);
                let handle = rd32(c, this.wrapping_add(ASYNC_HANDLE));
                gcall(
                    c,
                    ASYNC_FILE_GET_RESULT,
                    [handle, base, base.wrapping_add(4)],
                )?;
                let size = rd32(c, base.wrapping_add(4));
                let buf = rd32(c, base);
                if (size as i32) <= 0 {
                    let user = peek_queue(c, this.wrapping_add(ASYNC_USER_HANDLE));
                    let index = peek_queue(c, this.wrapping_add(ASYNC_FILENAME_INDEX));
                    let filename = filename_ptr(this, index);
                    gvcall(
                        c,
                        this,
                        ASYNC_VTABLE,
                        5,
                        &[user, u32::MAX, 2, filename, 0, 0],
                    )?;
                    finish_queue_update(c, this)
                } else {
                    shared_load_done(c, this, buf, size)
                }
            })
        },
        MEM_MAIN => {
            let handle = rd32(c, this.wrapping_add(ASYNC_HANDLE));
            let status = gcall(c, ASYNC_FILE_IS_DONE, [handle])?;
            if status == 0 {
                return Ok(());
            }
            if (status as i32) <= 0 || status != ASYNC_DONE {
                gcall(c, ASYNC_DO_CANCEL, [this, 0])?;
                return Ok(());
            }
            framed(c, SCRATCH_FRAME, |c, base| {
                c.sw(base.wrapping_add(8), 0);
                c.sw(base.wrapping_add(12), 0);
                let handle = rd32(c, this.wrapping_add(ASYNC_HANDLE));
                gcall(
                    c,
                    ASYNC_FILE_GET_RESULT,
                    [handle, base.wrapping_add(8), base.wrapping_add(12)],
                )?;
                let size = rd32(c, base.wrapping_add(12));
                let buf = rd32(c, base.wrapping_add(8));
                if (size as i32) <= 0 {
                    // An empty file reports handle -1 and end state 2 (error) with the buffer.
                    let user = peek_queue(c, this.wrapping_add(ASYNC_USER_HANDLE));
                    let index = peek_queue(c, this.wrapping_add(ASYNC_FILENAME_INDEX));
                    let filename = filename_ptr(this, index);
                    gvcall(
                        c,
                        this,
                        ASYNC_VTABLE,
                        5,
                        &[user, u32::MAX, 2, filename, buf, 0],
                    )?;
                } else {
                    gcall(c, SND_BANK_ADD, [this, buf])?;
                    let user = peek_queue(c, this.wrapping_add(ASYNC_USER_HANDLE));
                    let index = peek_queue(c, this.wrapping_add(ASYNC_FILENAME_INDEX));
                    let filename = filename_ptr(this, index);
                    let handle = rd32(c, this.wrapping_add(ASYNC_HANDLE));
                    gvcall(
                        c,
                        this,
                        ASYNC_VTABLE,
                        5,
                        &[user, handle, 0, filename, buf, size],
                    )?;
                }
                finish_queue_update(c, this)
            })
        },
        _ => Ok(()),
    }
}

/// `void SndLoadQueue::StartNext()` (0x0028a298, `cAsyncSys::ASYNCSYS_StartLoad`): when idle
/// and something is queued, mark busy, tell the owner through slot 2, and start the load by the
/// front memory type (0 and 2 load the named file into the shared buffer; 1 allocates main
/// memory through slots 3 and 4, then loads there or with `ASYNCFILE_load`).
pub fn snd_load_queue_start_next(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this.wrapping_add(ASYNC_BUSY)) != 0 {
        return Ok(());
    }
    if rd32(c, this.wrapping_add(ASYNC_USER_HANDLE + QUEUE_HEAD))
        == rd32(c, this.wrapping_add(ASYNC_USER_HANDLE + QUEUE_TAIL))
    {
        return Ok(());
    }
    wr32(c, this.wrapping_add(ASYNC_BUSY), 1);
    // The front user handle (known non-empty here).
    let user = peek_queue(c, this.wrapping_add(ASYNC_USER_HANDLE));
    gvcall(c, this, ASYNC_VTABLE, 2, &[user])?;
    let kind = peek_queue(c, this.wrapping_add(ASYNC_MEM_TYPE)) as i32;
    match kind {
        MEM_DYNAMIC | MEM_SOUND => {
            let index = peek_queue(c, this.wrapping_add(ASYNC_FILENAME_INDEX));
            let filename = filename_ptr(this, index);
            let buffer = rd32(c, this.wrapping_add(ASYNC_BUFFER));
            let buffer_size = rd32(c, this.wrapping_add(ASYNC_BUFFER_SIZE));
            let handle = gcall(c, ASYNC_FILE_LOADAT, [filename, buffer, buffer_size])?;
            wr32(c, this.wrapping_add(ASYNC_HANDLE), handle);
            Ok(())
        },
        MEM_MAIN => {
            let index = peek_queue(c, this.wrapping_add(ASYNC_FILENAME_INDEX));
            let filename = filename_ptr(this, index);
            let user = peek_queue(c, this.wrapping_add(ASYNC_USER_HANDLE));
            let flags = peek_queue(c, this.wrapping_add(ASYNC_MAIN_MEM_FLAGS));
            let alloc = gvcall(c, this, ASYNC_VTABLE, 3, &[user, u32::MAX, flags])?;
            let user = peek_queue(c, this.wrapping_add(ASYNC_USER_HANDLE));
            let size = gvcall(c, this, ASYNC_VTABLE, 4, &[user])?;
            let handle = if alloc != 0 {
                gcall(c, ASYNC_FILE_LOADAT, [filename, alloc, size])?
            } else {
                let flags = peek_queue(c, this.wrapping_add(ASYNC_MAIN_MEM_FLAGS));
                gcall(c, ASYNC_FILE_LOAD, [filename, flags])?
            };
            wr32(c, this.wrapping_add(ASYNC_HANDLE), handle);
            Ok(())
        },
        _ => Ok(()),
    }
}

// --- Adapters. ------------------------------------------------------------------------------

fn a_ssx_audio_system_get_instance(c: &mut Cpu) {
    let v = ssx_audio_system_get_instance(c);
    set_ret(c, v);
    ret(c);
}

fn a_ssx_audio_system_is_in_game(c: &mut Cpu) {
    let v = ssx_audio_system_is_in_game(c);
    set_ret(c, v);
    ret(c);
}

fn a_ssx_audio_system_get_app(c: &mut Cpu) {
    let v = ssx_audio_system_get_app(c);
    set_ret(c, v);
    ret(c);
}

fn a_ssx_audio_system_get_be_library(c: &mut Cpu) {
    let v = ssx_audio_system_get_be_library(c);
    set_ret(c, v);
    ret(c);
}

fn a_ssx_audio_system_get_view_count(c: &mut Cpu) {
    let v = ssx_audio_system_get_view_count(c);
    set_ret(c, v);
    ret(c);
}

fn a_ssx_audio_system_get_view(c: &mut Cpu) {
    let v = ssx_audio_system_get_view(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_audio_get_frame_rate(c: &mut Cpu) {
    let v = audio_get_frame_rate();
    set_ret(c, v);
    ret(c);
}

fn a_snd_bank_ctor(c: &mut Cpu) {
    let v = snd_bank_ctor(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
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
    let ra = c.g[RA][0];
    let r = snd_bank_dtor(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_snd_bank_unload_linked(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_bank_unload_linked(c, arg(c, 0));
    done(c, ra, r);
}

fn a_snd_load_queue_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_load_queue_update(c, arg(c, 0));
    done(c, ra, r);
}

fn a_snd_load_queue_start_next(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_load_queue_start_next(c, arg(c, 0));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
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
    (0x0028_aaf8, a_snd_load_queue_update, "SndLoadQueue_Update"),
    (
        0x0028_a298,
        a_snd_load_queue_start_next,
        "SndLoadQueue_StartNext",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};

    /// The gate word of this unit's fakes and its magic.
    const GATE: u32 = DATA + 0x2100;
    const MAGIC: u32 = 0x5e20_0001;
    /// Where the wrappers store `v0` for the oracle, and the fixture config words.
    const RESULT: u32 = DATA + 0x10f00;
    const CFG: u32 = DATA + 0x11000;
    const CFG_SELF: u32 = CFG;
    const CFG_IS_DONE: u32 = CFG + 0x4;
    const CFG_SIZE: u32 = CFG + 0x8;
    const CFG_BUF: u32 = CFG + 0xc;
    const CFG_ADD_RESULT: u32 = CFG + 0x10;
    const CFG_HSIZE: u32 = CFG + 0x14;
    const CFG_ALLOC: u32 = CFG + 0x18;
    const CFG_LOADAT_HANDLE: u32 = CFG + 0x1c;
    const CFG_LOAD_HANDLE: u32 = CFG + 0x20;
    const CFG_HANDLE_BASE: u32 = CFG + 0x24;
    const CFG_EMPTY_HANDLE: u32 = CFG + 0x28;
    const CFG_EMPTY_FLAGS: u32 = CFG + 0x2c;
    const ADD_COUNTER: u32 = CFG + 0x30;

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
    const CALL_SEEDS: u32 = 600;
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
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm($c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                $c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_is_done s14 OVERRIDE_003DF980 f_003df980__generated |c| {
            let v = c.bus.read32(CFG_IS_DONE);
            answer(c, v)
        };
        fake_get_result s14 OVERRIDE_003DF9D8 f_003df9d8__generated |c| {
            let a1 = c.g[A1][0] as u32;
            let a2 = c.g[A2][0] as u32;
            let buf = c.bus.read32(CFG_BUF);
            let size = c.bus.read32(CFG_SIZE);
            c.sw(a1, buf as u64);
            c.sw(a2, size as u64);
            answer(c, 0)
        };
        fake_bank_add s13 OVERRIDE_003B6098 f_003b6098__generated |c| {
            let a0 = c.g[A0][0] as u32;
            let n = c.bus.read32(ADD_COUNTER);
            c.bus.write32(ADD_COUNTER, n.wrapping_add(1));
            let base = c.bus.read32(CFG_HANDLE_BASE);
            c.sw(a0, base.wrapping_add(n) as u64);
            let r = c.bus.read32(CFG_ADD_RESULT);
            answer(c, r)
        };
        fake_bank_remove s13 OVERRIDE_003B6300 f_003b6300__generated |c| { answer(c, 0) };
        fake_bank_header_size s13 OVERRIDE_003B6528 f_003b6528__generated |c| {
            let v = c.bus.read32(CFG_HSIZE);
            answer(c, v)
        };
        fake_bank_header_copy s13 OVERRIDE_003B6548 f_003b6548__generated |c| { answer(c, 0) };
        fake_mem_copy s14 OVERRIDE_003E6574 f_003e6574__generated |c| { answer(c, 0) };
        fake_do_cancel s07 OVERRIDE_00289DF0 f_00289df0__generated |c| { answer(c, 0) };
        fake_start_next s07 OVERRIDE_0028A298 f_0028a298__generated |c| { answer(c, 0) };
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
        fake_end_load s07 OVERRIDE_0028BF38 f_0028bf38__generated |c| { answer(c, 0) };
        fake_load_at s14 OVERRIDE_003DF748 f_003df748__generated |c| {
            let v = c.bus.read32(CFG_LOADAT_HANDLE);
            answer(c, v)
        };
        fake_load s14 OVERRIDE_003DF690 f_003df690__generated |c| {
            let v = c.bus.read32(CFG_LOAD_HANDLE);
            answer(c, v)
        };
        fake_bank_unload s07 OVERRIDE_0028B528 f_0028b528__generated |c| { answer(c, 0) };
        fake_bank_unlink s07 OVERRIDE_0028B730 f_0028b730__generated |c| { answer(c, 0) };
        fake_bank_free s07 OVERRIDE_0028B650 f_0028b650__generated |c| { answer(c, 0) };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| { answer(c, 0) };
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

    wrapped!(
        old_get_instance,
        ssx3_ee::s07::f_0028b180__generated
    );
    wrapped!(typed_get_instance, a_ssx_audio_system_get_instance);
    wrapped!(
        old_is_in_game,
        ssx3_ee::s07::f_0028b1b0__generated
    );
    wrapped!(typed_is_in_game, a_ssx_audio_system_is_in_game);
    wrapped!(old_get_app, ssx3_ee::s07::f_0028b1c0__generated);
    wrapped!(typed_get_app, a_ssx_audio_system_get_app);
    wrapped!(
        old_get_be_library,
        ssx3_ee::s07::f_0028b1e8__generated
    );
    wrapped!(typed_get_be_library, a_ssx_audio_system_get_be_library);
    wrapped!(
        old_get_view_count,
        ssx3_ee::s07::f_0028b1f8__generated
    );
    wrapped!(typed_get_view_count, a_ssx_audio_system_get_view_count);
    wrapped!(old_get_view, ssx3_ee::s07::f_0028b210__generated);
    wrapped!(typed_get_view, a_ssx_audio_system_get_view);
    wrapped!(old_get_frame_rate, ssx3_ee::s07::f_0028b240__generated);
    wrapped!(typed_get_frame_rate, a_audio_get_frame_rate);
    wrapped!(old_bank_ctor, ssx3_ee::s07::f_0028b248__generated);
    wrapped!(typed_bank_ctor, a_snd_bank_ctor);

    /// Boundary run for leaves with no calls (the fake-call minimum does not apply).
    fn run_leaf(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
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
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
        );
    }

    // --- Leaf tests. --------------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_get_instance_boundary() {
        run_leaf(old_get_instance, typed_get_instance, &|c, r, seed| {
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
        run_leaf(old_is_in_game, typed_is_in_game, &|c, r, seed| {
            let world = match seed % 5 {
                0 => 0,
                1 => DATA + 0x20000,
                _ => DATA + 0x20000 + (r.next_u32() & 0xf0),
            };
            c.bus
                .write32(GAME_GP.wrapping_sub(0x848), world);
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
        run_leaf(old_get_app, typed_get_app, &|c, r, seed| {
            let v = match seed % 4 {
                0 => 0,
                1 => DATA + 0x20000,
                _ => r.next_u32(),
            };
            c.bus
                .write32(GAME_GP.wrapping_sub(0x848), v);
        });
    }

    #[test]
    fn ssx_audio_system_get_be_library_boundary() {
        run_leaf(old_get_be_library, typed_get_be_library, &|c, r, seed| {
            let world = match seed % 4 {
                0 => 0,
                1 => DATA + 0x21000,
                _ => DATA + 0x21000 + (r.next_u32() & 0x70),
            };
            c.bus
                .write32(GAME_GP.wrapping_sub(0x848), world);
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
        run_leaf(old_get_view_count, typed_get_view_count, &|c, r, seed| {
            let world = DATA + 0x21000;
            let audio = DATA + 0x22000;
            let app = DATA + 0x23000;
            c.bus
                .write32(GAME_GP.wrapping_sub(0x848), world);
            c.bus.write32(world.wrapping_add(WORLD_AUDIO), audio);
            c.bus.write32(audio.wrapping_add(APP_WORLD), app);
            let v = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(app.wrapping_add(APP_VIEW_COUNT), v);
        });
    }

    #[test]
    fn ssx_audio_system_get_view_boundary() {
        run_leaf(old_get_view, typed_get_view, &|c, r, seed| {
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
        });
    }

    #[test]
    fn audio_get_frame_rate_boundary() {
        run_leaf(
            old_get_frame_rate,
            typed_get_frame_rate,
            &|_: &mut Cpu, _: &mut Rng, _: u32| {},
        );
    }

    #[test]
    fn snd_bank_ctor_boundary() {
        run_leaf(old_bank_ctor, typed_bank_ctor, &|c, r, _| {
            let this = DATA + 0x20000 + 4 * (r.next_u32() & 0x3f);
            fill(c, r, this, 0x10);
            c.g[A0][0] = sx(this);
        });
    }

    #[test]
    fn snd_bank_dtor_boundary() {
        run_calls(
            ssx3_ee::s07::f_0028b278__generated,
            a_snd_bank_dtor,
            0x0028_b278,
            LEAF_SEEDS,
            &|c, r, seed| {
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
            },
        );
    }

    #[test]
    fn snd_bank_unload_linked_boundary() {
        run_calls(
            ssx3_ee::s07::f_0028b2d0__generated,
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

    fn random_queue(c: &mut Cpu, r: &mut Rng, q: u32, arr: u32) {
        let size = pick(r, &[4, 6, 6, 1, 0, 0xffff_ffff]);
        let v1 = r.next_u32() & 7;
        let v2 = r.next_u32() & 7;
        let v3 = r.next_u32() & 0xf;
        let tail = pick(
            r,
            &[
                0,
                size.wrapping_sub(1),
                0xffff_ffff,
                v1 | 0x4000_0000,
                v2,
                v3,
            ],
        );
        let empty = r.next_u32() % 3 == 0;
        if empty {
            set_queue(c, q, arr, size, tail, tail);
        } else {
            let step = 1 + r.next_u32() % 5;
            set_queue(c, q, arr, size, tail.wrapping_add(step), tail);
        }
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

    fn update_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, SELF, 0x1d8 / 4);
        fill_arrays(c, r);
        set_vtable(c, r);
        let busy = if seed % 23 == 0 {
            0
        } else {
            pick(r, &[1, 1, 2, 0xffff_ffff])
        };
        c.bus.write32(SELF + ASYNC_BUSY, busy);
        c.bus.write32(SELF + ASYNC_HANDLE, r.next_u32());
        let buf_ptr = BUF.wrapping_add(r.next_u32() & 0xff);
        c.bus.write32(SELF + ASYNC_BUFFER, buf_ptr);
        c.bus.write32(SELF + ASYNC_BUFFER_SIZE, r.next_u32());
        let ksel = seed % 8;
        let (empty, kind) = match ksel {
            0 => (true, 0),
            1 => (false, 0),
            2 => (false, 1),
            3 => (false, 2),
            4 => (false, 3),
            5 => (false, 0xffff_ffff),
            6 => (false, 0),
            _ => (false, 2),
        };
        kind_queue(c, r, empty, kind);
        random_queue(c, r, SELF.wrapping_add(ASYNC_USER_HANDLE), ARR_USER);
        random_queue(c, r, SELF.wrapping_add(ASYNC_FILENAME_INDEX), ARR_FNAME);
        random_queue(c, r, SELF.wrapping_add(ASYNC_MAIN_MEM_FLAGS), ARR_FLAGS);
        let status = [0u32, 1, 1, 2, 0xffff_ffff][((seed / 8) % 5) as usize];
        let size = [0x40u32, 0, 0x100, 0xffff_ffff, 0x8000_0000][((seed / 40) % 5) as usize];
        let add = [7u32, 8, 0][((seed / 200) % 3) as usize];
        c.bus.write32(CFG_SELF, SELF);
        c.bus.write32(CFG_IS_DONE, status);
        c.bus.write32(CFG_SIZE, size);
        let buf = match r.next_u32() % 5 {
            0 => 0,
            1 => BUF.wrapping_add(r.next_u32() & 0xff),
            2 => 0xffff_ffff,
            3 => r.next_u32(),
            _ => BUF,
        };
        c.bus.write32(CFG_BUF, buf);
        c.bus.write32(CFG_ADD_RESULT, add);
        let extra = r.next_u32();
        let hsize = pick(r, &[0, 0x20, 0x100, 0xffff_ffff, extra]);
        c.bus.write32(CFG_HSIZE, hsize);
        let extra = r.next_u32() & 0xff;
        let alloc = pick(r, &[0, ALLOC.wrapping_add(extra), 0xdead_beef]);
        c.bus.write32(CFG_ALLOC, alloc);
        c.bus.write32(CFG_LOADAT_HANDLE, r.next_u32());
        c.bus.write32(CFG_LOAD_HANDLE, r.next_u32());
        let base = 0x2000u32.wrapping_add(r.next_u32() & 0xfff);
        c.bus.write32(CFG_HANDLE_BASE, base);
        c.bus.write32(CFG_EMPTY_HANDLE, 0);
        c.bus.write32(CFG_EMPTY_FLAGS, 0);
        c.bus.write32(ADD_COUNTER, 0);
        c.g[A0][0] = sx(SELF);
    }

    fn start_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, SELF, 0x1d8 / 4);
        fill_arrays(c, r);
        set_vtable(c, r);
        let busy = if seed % 19 == 0 {
            0
        } else {
            pick(r, &[1, 1, 2, 0xffff_ffff])
        };
        c.bus.write32(SELF + ASYNC_BUSY, busy);
        c.bus.write32(SELF + ASYNC_HANDLE, r.next_u32());
        let buf_ptr = BUF.wrapping_add(r.next_u32() & 0xff);
        c.bus.write32(SELF + ASYNC_BUFFER, buf_ptr);
        c.bus.write32(SELF + ASYNC_BUFFER_SIZE, r.next_u32());
        // The user-handle queue: empty for some seeds, otherwise non-empty.
        if seed % 7 == 0 {
            let t = r.next_u32() % 6;
            set_queue(
                c,
                SELF.wrapping_add(ASYNC_USER_HANDLE),
                ARR_USER,
                6,
                t,
                t,
            );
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
        let ksel = seed % 7;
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
        c.bus.write32(CFG_IS_DONE, 0);
        c.bus.write32(CFG_BUF, 0);
        c.bus.write32(CFG_ADD_RESULT, 0);
        c.bus.write32(CFG_HSIZE, 0);
        c.bus.write32(CFG_HANDLE_BASE, 0);
        c.bus.write32(ADD_COUNTER, 0);
        c.g[A0][0] = sx(SELF);
    }

    /// `SndLoadQueue_Update`: busy/idle; kinds Dynamic (0), Main (1), Sound (2), other and empty;
    /// file status Pending (0), Done (1), Invalid/other; completed reads with size <= 0 and
    /// positive; `SNDbankadd` 7 (header only) or not 7 (reallocate, copy, add again); every
    /// queue empty, non-empty and wrapping its tail; `DoCancel` on invalid status; the owner's
    /// virtual slots called at their real implementations (faked) with adjusted `this`.
    #[test]
    fn snd_load_queue_update_boundary() {
        run_calls(
            ssx3_ee::s07::f_0028aaf8__generated,
            a_snd_load_queue_update,
            0x0028_aaf8,
            CALL_SEEDS,
            &|c, r, seed| {
                update_fixture(c, r, seed);
            },
        );
    }

    /// `SndLoadQueue_StartNext`: busy and empty queue returns; notify slot 2; kinds Dynamic (0),
    /// Main (1), Sound (2), other and empty; filename index empty or present (including wrapped
    /// tail addresses); flags queue empty/present and emptied by slot 4; user-handle queue
    /// emptied by slot 2 (so the alloc and size slots see -1); main-memory allocation returning
    /// null (`ASYNCFILE_load`) or a pointer (`ASYNCFILE_loadat`); the slot deltas adjusted.
    #[test]
    fn snd_load_queue_start_next_boundary() {
        run_calls(
            ssx3_ee::s07::f_0028a298__generated,
            a_snd_load_queue_start_next,
            0x0028_a298,
            START_SEEDS,
            &|c, r, seed| {
                start_fixture(c, r, seed);
            },
        );
    }
}
