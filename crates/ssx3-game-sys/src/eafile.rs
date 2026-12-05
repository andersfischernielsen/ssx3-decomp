//! The EA file layer's CD driver and the EA thread, mutex and timer services as typed Rust
//! (`target/gate/native/n1/list-n1-eafile.txt`), without a kernel thread, semaphore or alarm:
//!
//! - the CD state block (`0x519c40`, [`CD`]) keeps its address and layout; its semaphore and
//!   read-thread id words (`+0xc`, `+8`) are no longer written, the semaphore was only
//!   signalled (the read thread, `EAFile_CdReadThread` 0x3e3be0, is inert and not created);
//! - a delay is `EAFile_DelayTicks` (0x3e35b0, which advances the clock and delivers due events);
//!   the alarm services are gone;
//! - a mutex is its two counter words (`EAMutex_Lock/Unlock` are the owner/depth words of
//!   `game/lib/mutex.rs`), the main thread's id is 1;
//! - `EAThread_Create` starts a job (`Hooks::start_job`); destroying, waiting for or ending a
//!   guest thread halts: nothing in a normal run does it;
//! - `EATimer_Init` registers its interrupt through `Hooks::add_handler`/`irq_enable`.
//!
//! Callees that are still register-level are called by address (`gcall`), also those of this
//! unit, so the override table (and the tests' fakes) see every call.

use crate::abi::{arg, ret, set_ret};
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_4040, adapt_cd_init, "EAFile_CdInit"),
    (0x003e_3ad8, adapt_cd_signal, "EAFile_CdSignal"),
    (0x003e_4648, adapt_cd_read, "EAFile_CdRead"),
    (0x003e_3d78, adapt_cd_mount_disc, "EAFile_CdMountDisc"),
    (0x003e_44b0, adapt_cd_shutdown, "EAFile_CdShutdown"),
    (0x003e_3588, adapt_alarm_handler, "EAFile_AlarmHandler"),
    (0x003e_3b00, adapt_cd_issue_read, "EAFile_CdIssueRead"),
    (0x003e_5698, adapt_mutex_init, "EAMutex_Init"),
    (0x003e_56e0, adapt_mutex_destroy, "EAMutex_Destroy"),
    (0x003e_5018, adapt_thread_init_main, "EAThread_InitMain"),
    (0x003e_5068, adapt_thread_shutdown, "EAThread_Shutdown"),
    (0x003e_50c8, adapt_thread_create, "EAThread_Create"),
    (0x003e_51a0, adapt_thread_destroy, "EAThread_Destroy"),
    (0x003e_52b0, adapt_yieldticks, "THREAD_yieldticks"),
    (0x003e_5290, adapt_wakeup_alarm, "EAThread_WakeupAlarm"),
    (0x003e_5398, adapt_thread_yield, "EAThread_Yield"),
    (0x003e_55e0, adapt_wait_for_exit, "EAThread_WaitForExit"),
    (0x003e_5678, adapt_thread_exit, "EAThread_Exit"),
    (0x003e_4af0, adapt_timer_init, "EATimer_Init"),
    (0x003e_5440, adapt_thread_is_current, "EAThread_IsCurrent"),
    (
        0x003e_5498,
        adapt_thread_get_priority,
        "EAThread_GetPriority",
    ),
    (
        0x003e_5508,
        adapt_thread_set_priority,
        "EAThread_SetPriority",
    ),
    (0x003e_5580, adapt_thread_is_finished, "EAThread_IsFinished"),
    (0x003e_3be0, adapt_cd_read_thread, "EAFile_CdReadThread"),
];

// ---------------------------------------------------------------------------
// Layout.

/// The CD state block (`CDVD_state`, 0x40 bytes).
pub const CD: u32 = 0x0051_9c40;
/// Flags: bit 0 the step reads into the sector buffer, bit 1 reading, bit 2 failed.
const CD_FLAGS: u32 = CD;
/// Number of files in the table.
const CD_COUNT: u32 = CD + 4;
/// Thread id and semaphore id words: no longer written.
#[allow(dead_code)]
const CD_TID: u32 = CD + 8;
#[allow(dead_code)]
const CD_SEMA: u32 = CD + 0xc;
/// Read retries left.
const CD_RETRIES: u32 = CD + 0x10;
/// The sector in the sector buffer.
const CD_CACHED: u32 = CD + 0x14;
/// The hash table seed.
const CD_SORTED: u32 = CD + 0x18;
/// The read mode bytes handed to `sceCdRead`.
const CD_MODE: u32 = CD + 0x1c;
/// The read in progress: bytes of this step, bytes left, offset in the sector, sector, sectors of
/// this step, destination.
const CD_READ: u32 = CD + 0x20;
const R_STEP: u32 = CD_READ;
const R_REST: u32 = CD_READ + 4;
const R_PART: u32 = CD_READ + 8;
const R_LBA: u32 = CD_READ + 0xc;
const R_NSECT: u32 = CD_READ + 0x10;
const R_BUF: u32 = CD_READ + 0x14;
/// Sector of the next sector-buffer read (`CdReset` and the directory scan read it).
const CD_LBA: u32 = CD + 0x2c;
/// The file table.
const CD_FILES: u32 = CD + 0x38;
/// The sector buffer pointer.
const CD_SECTOR: u32 = CD + 0x3c;

/// The sector buffer (0x800 bytes) and the callback thread's stack word the library takes.
const SECTOR_BUFFER: u32 = 0x0051_9c80;
const CB_STACK: u32 = 0x0051_a480;
/// The directory path under construction.
const DIR_PATH: u32 = 0x0051_ec80;

/// The file system options (`gFileSysOpts`, 0x450c10): allocator, free, built-in file list.
const OPT_MALLOC: u32 = 0x0045_0c14;
const OPT_FREE: u32 = 0x0045_0c18;
const OPT_BUILTIN: u32 = 0x0045_0c30;
/// The CD settings: root directory name pointer, name length, drive mode.
const SET_ROOT: u32 = 0x0045_0c58;
const SET_NAMELEN: u32 = 0x0045_0c5c;
const SET_MMODE: u32 = 0x0045_0c60;
/// The directory entries under construction, their count and the hash seed option.
const DIR_ENTRIES: u32 = 0x0045_0c68;
const DIR_COUNT: u32 = 0x0045_0c6c;
const DIR_SEED: u32 = 0x0045_0c70;

/// The timer (`TIMER_*`): hblank rate, tick rate (ticks per interrupt), compare value,
/// interrupt count, handler id.
const TIMER_HBLANK_RATE: u32 = 0x0045_0da0;
const TIMER_TICK_RATE: u32 = 0x0045_0dc8;
const TIMER_IRQ_COUNT: u32 = 0x0045_0dcc;
const TIMER_COMPARE: u32 = 0x0045_0de0;
const TIMER_HANDLER_ID: u32 = 0x0045_0ddc;
/// The main thread record: signature word and thread id.
const MAIN_THREAD: u32 = 0x0045_0df8;
/// The id of the thread the library treats as the current one (`EAThread_GetPriority` etc. with
/// a null thread), and the flag that selected the interrupt-context kernel calls.
const CURRENT_THREAD_ID: u32 = 0x0045_0dfc;
/// The "thread id" a record holds for the calling thread (`-1`).
const THREAD_SELF: u32 = 0xffff_ffff;
/// The library mutex.
const LIBRARY_MUTEX: u32 = 0x0051_ed88;
/// `PS2T`: the thread record signature.
const THREAD_SIGNATURE: u32 = 0x5053_3254;
/// EE timer registers.
const T0_COUNT: u32 = 0x1000_0000;
const T0_MODE: u32 = 0x1000_0010;
const T1_COUNT: u32 = 0x1000_0800;
const T1_MODE: u32 = 0x1000_0810;
const T1_COMP: u32 = 0x1000_0820;

// Register-level callees.
const SCE_CD_INIT: u32 = 0x0040_1718;
const SCE_CD_MMODE: u32 = 0x0040_2450;
const SCE_CD_DISK_READY: u32 = 0x0040_1bf0;
const SCE_CD_GET_DISK_TYPE: u32 = 0x0040_2268;
const SCE_CD_GET_TOC: u32 = 0x0040_1fd8;
const SCE_CD_INIT_EE_CB: u32 = 0x0040_0a78;
const SCE_CD_CALLBACK: u32 = 0x0040_08a0;
const SCE_CD_READ: u32 = 0x0040_1df8;
const SCE_CD_SYNC: u32 = 0x0040_13e8;
const SCE_CD_GET_ERROR: u32 = 0x0040_2300;
const STRCPY: u32 = 0x0041_66f4;
const STRLEN: u32 = 0x0041_6810;
const STRCAT: u32 = 0x0041_62d0;
const STRNCMP: u32 = 0x0041_6b18;
const EA_MEM_SET: u32 = 0x003e_6448;
const EA_MEM_ZERO: u32 = 0x003e_6220;
const EA_MEM_COPY: u32 = 0x003e_6574;
const EA_FILE_CD_RESET: u32 = 0x003e_3618;
const EA_FILE_CD_SCAN_DIR: u32 = 0x003e_3758;
const EA_FILE_CD_BUILD_HASH_TABLE: u32 = 0x003e_39a8;
const EA_FILE_COMPLETE_REQUEST: u32 = 0x003d_e420;
const EA_FILE_DELAY_TICKS: u32 = 0x003e_35b0;
const EA_TIMER_ADD_CALLBACK: u32 = 0x003e_57f8;
const EA_TIMER_REMOVE_CALLBACK: u32 = 0x003e_58c8;
const EA_TIMER_GET_TICK_RATE: u32 = 0x003e_5008;
const EA_TIMER_SET_VIDEO_MODE: u32 = 0x003e_6690;
const EA_ADD_SHUTDOWN_HANDLER: u32 = 0x003e_4a30;
const EA_MUTEX_INIT: u32 = 0x003e_5698;
const EA_MUTEX_DESTROY: u32 = 0x003e_56e0;
const THREAD_YIELD_TICKS: u32 = 0x003e_52b0;
/// `EAFile_CdRemount` (0x3e4000): the sync task `CdInit` registers and `CdShutdown` removes.
const EA_FILE_CD_REMOUNT: u32 = 0x003e_4000;
/// `EAFile_CdSignal` (0x3e3ad8): the CD callback.
const EA_FILE_CD_SIGNAL: u32 = 0x003e_3ad8;
/// `EATimer_Rcnt1Handler` (0x3e4db8), `EATimer_Shutdown` (0x3e4d68).
const EA_TIMER_RCNT1_HANDLER: u32 = 0x003e_4db8;
const EA_TIMER_SHUTDOWN: u32 = 0x003e_4d68;
/// The string "Named_Dir" the directory table is allocated under.
const STR_NAMED_DIR: u32 = 0x0049_5de0;
/// The string "/".
const STR_SLASH: u32 = 0x0049_5df0;
/// The game's `gp` (thread parameter blocks name it).
const GAME_GP: u32 = 0x004a_30f0;

// ---------------------------------------------------------------------------
// Helpers.

/// Run `f` with the stack pointer lowered by `size` (the frame the compiled function had), and
/// give it the new `sp`: buffers handed to register-level callees live there.
fn framed<R>(
    c: &mut Cpu,
    size: u32,
    f: impl FnOnce(&mut Cpu, u32) -> Result<R, Unwound>,
) -> Result<R, Unwound> {
    let old = c.g[SP][0];
    let sp = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(sp);
    let r = f(c, sp);
    c.g[SP][0] = old;
    r
}

/// Run a typed body as the register-level function it replaces: `ra` survives the calls the body
/// makes, the result goes to `v0`, and the function returns. A body that was unwound (a callee
/// that did not come back) leaves the machine as it is.
fn guest_ret(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> Result<Option<u32>, Unwound>) {
    let ra = c.g[RA][0];
    if let Ok(v) = body(c) {
        if let Some(v) = v {
            set_ret(c, v);
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Stop the machine with a message.
fn halt(c: &mut Cpu, what: &str) {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
}

fn rw(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn ww(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// An unaligned little-endian word (`lwl` + `lwr`).
fn ulw(c: &mut Cpu, a: u32) -> u32 {
    let mut v = 0u32;
    for i in 0..4 {
        v |= (c.lbu(a.wrapping_add(i)) as u32) << (8 * i);
    }
    v
}

/// MIPS `div`'s quotient: a zero divisor gives -1 (1 for a negative dividend), no trap.
fn mips_div(n: i32, d: i32) -> i32 {
    if d == 0 {
        if n < 0 {
            1
        } else {
            -1
        }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    }
}

/// A delay of `ticks` hsyncs (`EAFile_DelayTicks`: advances the clock, delivers due events).
fn delay(c: &mut Cpu, ticks: u32) -> Result<u32, Unwound> {
    gcall(c, EA_FILE_DELAY_TICKS, [ticks & 0xffff])
}

/// Where a yield without a sleep lands: a place where due events are delivered (one job runs at
/// a time, so rotating the ready queue changes nothing else).
fn deliver_events(c: &mut Cpu) {
    if c.cycles >= c.next_event {
        let pc = c.pc;
        c.event();
        c.pc = pc;
    }
}

// ---------------------------------------------------------------------------
// EAFile_CdInit (0x3e4040).

/// `u32 EAFile_CdInit(u32 n, void *files)` (`CDVD_initFileSystem`): initialise the drive, read
/// the directory tree (or take the built-in list) into a temporary table of `n` entries, build
/// the sorted hash table of `files` from it and start the CD callback and the remount sync task.
/// Returns the number of files, or 0 when the drive or disc is wrong or there are more files
/// than `n`. The semaphore, the read thread and their id words are gone.
pub fn ea_file_cd_init(c: &mut Cpu, n: u32, files: u32) -> Result<u32, Unwound> {
    // The frame holds the TOC (0x50, 0x1000 bytes), a path (0x1050) and a file name (0x1150).
    framed(c, 0x1210, |c, sp| {
        let toc = sp + 0x50;
        let path = sp + 0x1050;
        let name = sp + 0x1150;
        gcall(c, EA_MEM_SET, [CD, 0, 0x40])?;
        let entry_size = rw(c, SET_NAMELEN).wrapping_add(0xc);
        gcall(c, EA_MEM_SET, [files, 0, entry_size.wrapping_mul(n)])?;
        if gcall(c, SCE_CD_INIT, [0])? == 0 {
            return Ok(0);
        }
        let mmode = rw(c, SET_MMODE);
        gcall(c, SCE_CD_MMODE, [mmode])?;
        gcall(c, SCE_CD_DISK_READY, [0])?;
        let mut data_disc = gcall(c, SCE_CD_GET_DISK_TYPE, [])? == 0x12;
        if !data_disc {
            data_disc = gcall(c, SCE_CD_GET_DISK_TYPE, [])? == 0x14;
        }
        if !data_disc {
            return Ok(0);
        }
        gcall(c, SCE_CD_DISK_READY, [0])?;
        gcall(c, SCE_CD_GET_TOC, [toc])?;
        // The read mode (0, 1, 0) and the first sector to read (the primary volume descriptor).
        ww(c, CD_LBA, 0x10);
        c.sb(CD_MODE + 1, 1);
        c.sb(CD_MODE, 0);
        c.sb(CD_MODE + 2, 0);
        let table_size = n.wrapping_mul(0x108);
        let malloc = rw(c, OPT_MALLOC);
        let entries = gcall(c, malloc, [STR_NAMED_DIR, table_size, 0])?;
        ww(c, DIR_ENTRIES, entries);
        gcall(c, EA_MEM_ZERO, [entries, table_size])?;
        let builtin = rw(c, OPT_BUILTIN);
        if builtin != 0 {
            read_builtin_files(c, builtin, path, name)?;
        } else {
            read_disc_files(c)?;
        }
        let count = rw(c, DIR_COUNT);
        if n < count {
            let free = rw(c, OPT_FREE);
            let entries = rw(c, DIR_ENTRIES);
            gcall(c, free, [entries])?;
            ww(c, DIR_ENTRIES, 0);
            ww(c, DIR_COUNT, 0);
            return Ok(0);
        }
        ww(c, CD_FILES, files);
        ww(c, CD_COUNT, count);
        let entries = rw(c, DIR_ENTRIES);
        let seed = rw(c, DIR_SEED);
        let sorted = gcall(
            c,
            EA_FILE_CD_BUILD_HASH_TABLE,
            [entries, files, count, seed],
        )?;
        ww(c, CD_SORTED, sorted);
        let free = rw(c, OPT_FREE);
        let entries = rw(c, DIR_ENTRIES);
        gcall(c, free, [entries])?;
        ww(c, DIR_COUNT, 0);
        ww(c, DIR_ENTRIES, 0);
        // (the semaphore, the read thread and their ids: gone)
        gcall(c, SCE_CD_INIT_EE_CB, [11, CB_STACK, 0x800])?;
        gcall(c, SCE_CD_CALLBACK, [EA_FILE_CD_SIGNAL])?;
        ww(c, CD_SECTOR, SECTOR_BUFFER);
        gcall(c, EA_TIMER_ADD_CALLBACK, [EA_FILE_CD_REMOUNT, 0, 0])?;
        Ok(rw(c, CD_COUNT))
    })
}

/// The built-in file list (`{name, lba, size, path}`, 0x10 bytes each, ended by an empty name)
/// copied into the directory table: `path` without its first seven characters, `\` as `/`, then
/// the name without its last two characters (the `;1` of an ISO name).
fn read_builtin_files(c: &mut Cpu, list: u32, path: u32, name: u32) -> Result<(), Unwound> {
    let mut file = list;
    let first_name = rw(c, file);
    if c.lb(first_name) == 0 {
        return Ok(());
    }
    let mut entry = rw(c, DIR_ENTRIES);
    loop {
        let src = rw(c, file + 0xc).wrapping_add(7);
        gcall(c, STRCPY, [path, src])?;
        if c.lb(path) != 0 {
            let mut p = path;
            loop {
                if c.lb(p) == 0x5c {
                    c.sb(p, 0x2f);
                }
                p = p.wrapping_add(1);
                if c.lb(p) == 0 {
                    break;
                }
            }
        }
        let file_name = rw(c, file);
        gcall(c, STRCPY, [name, file_name])?;
        let len = gcall(c, STRLEN, [file_name])?;
        c.sb(len.wrapping_add(name).wrapping_sub(2), 0);
        gcall(c, STRCAT, [path, name])?;
        gcall(c, STRCPY, [entry, path])?;
        let lba = rw(c, file + 4);
        let size = rw(c, file + 8);
        let count = rw(c, DIR_COUNT);
        ww(c, entry + 0x100, lba);
        ww(c, entry + 0x104, size);
        ww(c, DIR_COUNT, count.wrapping_add(1));
        file = file.wrapping_add(0x10);
        entry = entry.wrapping_add(0x108);
        let next = rw(c, file);
        if c.lb(next) == 0 {
            return Ok(());
        }
    }
}

/// Read the disc's directory tree: the primary volume descriptor's root record, or the record of
/// the configured root directory.
fn read_disc_files(c: &mut Cpu) -> Result<(), Unwound> {
    let pvd = gcall(c, EA_FILE_CD_RESET, [])?;
    c.sb(DIR_PATH + 1, 0);
    c.sb(DIR_PATH, 0x2f);
    let root = rw(c, SET_ROOT);
    if c.lb(root) == 0 {
        // The root record of the volume descriptor: sector at +0x9e, size at +0xa6.
        let lba = ulw(c, pvd.wrapping_add(0x9e));
        let size = ulw(c, pvd.wrapping_add(0xa6));
        gcall(
            c,
            EA_FILE_CD_SCAN_DIR,
            [lba, size.wrapping_add(0x7ff) >> 11],
        )?;
        return Ok(());
    }
    let lba = ulw(c, pvd.wrapping_add(0x9e));
    ww(c, CD_LBA, lba);
    let mut record = gcall(c, EA_FILE_CD_RESET, [])?;
    let end = SECTOR_BUFFER + 0x800;
    if end < record {
        return Ok(());
    }
    loop {
        // A directory record: length +0, sector +2, size +10, name length +0x20, name +0x21.
        let name_len = c.lb(record.wrapping_add(0x20)) as u32;
        let found = gcall(c, STRNCMP, [record.wrapping_add(0x21), root, name_len])? == 0;
        if found {
            gcall(c, STRCAT, [DIR_PATH, root])?;
            gcall(c, STRCAT, [DIR_PATH, STR_SLASH])?;
            let lba = ulw(c, record.wrapping_add(2));
            let size = ulw(c, record.wrapping_add(0xa));
            gcall(
                c,
                EA_FILE_CD_SCAN_DIR,
                [lba, size.wrapping_add(0x7ff) >> 11],
            )?;
            return Ok(());
        }
        let len = c.lb(record) as i8 as i32 as u32;
        record = record.wrapping_add(len);
        if end < record {
            return Ok(());
        }
    }
}

// ---------------------------------------------------------------------------
// EAFile_CdSignal (0x3e3ad8) and EAFile_AlarmHandler (0x3e3588).

/// `void EAFile_CdSignal(arg)`: the CD callback signalled the read thread's semaphore. Nothing
/// waits for it any more.
pub fn ea_file_cd_signal(_c: &mut Cpu) {}

/// `void EAFile_AlarmHandler(arg)`: acknowledged the delay alarm's semaphore and enabled
/// interrupts. The delays are native now; only the enable is left.
pub fn ea_file_alarm_handler(c: &mut Cpu) {
    c.ei();
}

// ---------------------------------------------------------------------------
// EAFile_CdRead (0x3e4648).

/// Plan the next step of a read of `bytes` bytes to `buf`, starting at a sector boundary: less
/// than a sector goes through the sector buffer, a 64-byte aligned destination reads whole
/// sectors straight in, else one sector through the buffer.
fn plan_step(c: &mut Cpu, buf: u32, bytes: i32) {
    let flags = rw(c, CD_FLAGS);
    if bytes < 2048 {
        ww(c, R_NSECT, 1);
        ww(c, CD_FLAGS, flags | 1);
        ww(c, R_STEP, bytes as u32);
    } else if buf & 0x3f == 0 {
        let step = bytes & !0x7ff;
        ww(c, CD_FLAGS, flags & !1);
        ww(c, R_NSECT, (step >> 11) as u32);
        ww(c, R_STEP, step as u32);
    } else {
        ww(c, R_NSECT, 1);
        ww(c, R_STEP, 0x800);
        ww(c, CD_FLAGS, flags | 1);
    }
}

/// `int EAFile_CdRead(int file, void *buf, int offset, int count)`: start reading `count` bytes
/// at `offset` of the disc file `file` (1-based) to `buf`; returns the bytes it will read
/// (clamped to the file's end). The first step is planned here; when its sector is the one in
/// the sector buffer the bytes are copied now and, with nothing left, the request completes.
pub fn ea_file_cd_read(
    c: &mut Cpu,
    file: u32,
    buf: u32,
    offset: i32,
    count: i32,
) -> Result<i32, Unwound> {
    let entry_size = rw(c, SET_NAMELEN).wrapping_add(0xc);
    let table = rw(c, CD_FILES);
    let entry = table.wrapping_add(file.wrapping_sub(1).wrapping_mul(entry_size));
    let rounded = if offset >= 0 {
        offset
    } else {
        offset.wrapping_add(0x7ff)
    };
    let part = offset.wrapping_sub((rounded >> 11) << 11);
    let file_lba = rw(c, entry + 4);
    let remaining = (rw(c, entry + 8) as i32).wrapping_sub(offset);
    let total = remaining.min(count);
    ww(c, R_PART, part as u32);
    ww(c, R_BUF, buf);
    if part == 0 {
        plan_step(c, buf, total);
    } else {
        // An unaligned start: one sector through the buffer, up to its end.
        let flags = rw(c, CD_FLAGS);
        ww(c, R_NSECT, 1);
        ww(c, CD_FLAGS, flags | 1);
        let step = if part.wrapping_add(total) < 2049 {
            total
        } else {
            0x800i32.wrapping_sub(part)
        };
        ww(c, R_STEP, step as u32);
    }
    let step = rw(c, R_STEP) as i32;
    ww(c, R_REST, total.wrapping_sub(step) as u32);
    let lba = file_lba.wrapping_add((rounded >> 11) as u32);
    ww(c, R_LBA, lba);
    if lba == rw(c, CD_CACHED) && step < 2049 {
        // The sector is in the buffer: copy this step now.
        let sector = rw(c, CD_SECTOR);
        let part = rw(c, R_PART);
        let dst = rw(c, R_BUF);
        gcall(
            c,
            EA_MEM_COPY,
            [dst, sector.wrapping_add(part), step as u32],
        )?;
        let rest = rw(c, R_REST) as i32;
        if rest <= 0 {
            let flags = rw(c, CD_FLAGS);
            ww(c, CD_FLAGS, flags & !2);
            gcall(c, EA_FILE_COMPLETE_REQUEST, [1])?;
            return Ok(total);
        }
        // More to read: the next sector, from its start.
        let next_buf = rw(c, R_BUF).wrapping_add(rw(c, R_STEP));
        let next_lba = rw(c, R_LBA).wrapping_add(1);
        ww(c, R_PART, 0);
        ww(c, R_LBA, next_lba);
        ww(c, R_BUF, next_buf);
        plan_step(c, next_buf, rest);
        let left = rw(c, R_REST).wrapping_sub(rw(c, R_STEP));
        ww(c, R_REST, left);
    }
    // The read is on its way (the reader signalled its semaphore here).
    let flags = rw(c, CD_FLAGS);
    ww(c, CD_RETRIES, 3);
    ww(c, CD_FLAGS, flags | 0xa);
    Ok(total)
}

// ---------------------------------------------------------------------------
// EAFile_CdMountDisc (0x3e3d78).

/// `int EAFile_CdMountDisc(void)` (`CDVD_recoverRead`): after a failed read, reopen the drive and
/// read the rest of the request again, sector by sector, with longer delays on every round
/// until a read gives no error; then restore the CD callback. Returns 0.
pub fn ea_file_cd_mount_disc(c: &mut Cpu) -> Result<u32, Unwound> {
    // The frame holds a copy of the read in progress.
    framed(c, 0xd0, |c, sp| {
        gcall(c, SCE_CD_CALLBACK, [0])?;
        gcall(c, EA_MEM_COPY, [sp, CD_READ, 0x18])?;
        let mut lba = rw(c, sp + 0xc);
        let mut nsect = rw(c, sp + 0x10) as i32;
        let mut buf = rw(c, sp + 0x14);
        // The wait grows by 480 hsyncs every round.
        let mut wait = 0u32;
        loop {
            wait = wait.wrapping_add(0x1e0);
            while gcall(c, SCE_CD_INIT, [0])? == 0 {
                loop {
                    delay(c, 0x1c20)?;
                    if gcall(c, SCE_CD_INIT, [5])? != 0 {
                        break;
                    }
                }
            }
            let mmode = rw(c, SET_MMODE);
            gcall(c, SCE_CD_MMODE, [mmode])?;
            delay(c, wait)?;
            loop {
                let sector = rw(c, CD_SECTOR);
                if gcall(c, SCE_CD_READ, [0x10, 1, sector, CD_MODE])? != 0 {
                    break;
                }
                delay(c, wait)?;
            }
            loop {
                let busy = gcall(c, SCE_CD_SYNC, [1])?;
                delay(c, wait)?;
                if busy == 0 {
                    break;
                }
            }
            if gcall(c, SCE_CD_GET_ERROR, [])? == 0 && nsect > 0 {
                loop {
                    gcall(c, SCE_CD_DISK_READY, [0])?;
                    loop {
                        let dst = if rw(c, CD_FLAGS) & 1 != 0 {
                            rw(c, CD_SECTOR)
                        } else {
                            buf
                        };
                        if gcall(c, SCE_CD_READ, [lba, 1, dst, CD_MODE])? != 0 {
                            break;
                        }
                        delay(c, wait)?;
                    }
                    loop {
                        let busy = gcall(c, SCE_CD_SYNC, [1])?;
                        delay(c, wait)?;
                        if busy == 0 {
                            break;
                        }
                    }
                    if gcall(c, SCE_CD_GET_ERROR, [])? != 0 {
                        delay(c, 0x1c20)?;
                        break;
                    }
                    lba = lba.wrapping_add(1);
                    nsect -= 1;
                    buf = buf.wrapping_add(0x800);
                    if nsect <= 0 {
                        break;
                    }
                }
            }
            if gcall(c, SCE_CD_GET_ERROR, [])? == 0 {
                break;
            }
        }
        gcall(c, SCE_CD_INIT_EE_CB, [11, CB_STACK, 0x800])?;
        gcall(c, SCE_CD_CALLBACK, [EA_FILE_CD_SIGNAL])?;
        // (the reader's semaphore was signalled here)
        Ok(0)
    })
}

// ---------------------------------------------------------------------------
// EAFile_CdShutdown (0x3e44b0).

/// `void EAFile_CdShutdown(void)`: remove the remount sync task and the CD callback, shut the CD
/// down. (The read thread and its semaphore are not there to delete.)
pub fn ea_file_cd_shutdown(c: &mut Cpu) -> Result<(), Unwound> {
    gcall(c, EA_TIMER_REMOVE_CALLBACK, [EA_FILE_CD_REMOUNT])?;
    gcall(c, SCE_CD_CALLBACK, [0])?;
    gcall(c, SCE_CD_INIT, [5])?;
    Ok(())
}

// ---------------------------------------------------------------------------
// EAFile_CdIssueRead (0x3e3b00).

/// `int EAFile_CdIssueRead(void)` (`CDVD_issueStepRead`): issue the read of the current step (into
/// the sector buffer when flag bit 0 is set, else straight to the destination): up to three
/// `sceCdRead` tries with a growing delay and a sync between them. A try that is accepted sets
/// flag bit 1 (reading); three refusals set bits 1 and 2 (failed, for the remount).
pub fn ea_file_cd_issue_read(c: &mut Cpu) -> Result<(), Unwound> {
    let dst = if rw(c, CD_FLAGS) & 1 != 0 {
        rw(c, CD_SECTOR)
    } else {
        rw(c, R_BUF)
    };
    let mut tries = 0u32;
    let mut issued = false;
    while tries < 3 {
        let lba = rw(c, R_LBA);
        let nsect = rw(c, R_NSECT);
        if gcall(c, SCE_CD_READ, [lba, nsect, dst, CD_MODE])? != 0 {
            let flags = rw(c, CD_FLAGS);
            ww(c, CD_FLAGS, flags | 2);
            issued = true;
            break;
        }
        tries += 1;
        delay(c, tries)?;
        gcall(c, SCE_CD_SYNC, [0])?;
    }
    if !issued {
        let flags = rw(c, CD_FLAGS);
        ww(c, CD_FLAGS, flags | 6);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// EAMutex_Init / EAMutex_Destroy (0x3e5698, 0x3e56e0).

/// `int EAMutex_Init(EAMutex *m)` (`MUTEX_create`): no owner, depth 0. The semaphore is gone (the
/// id word at `+0xc` is no longer written); a mutex is its owner and depth words.
pub fn ea_mutex_init(c: &mut Cpu, m: u32) -> u32 {
    ww(c, m + 8, 0);
    ww(c, m + 4, 0);
    0
}

/// `void EAMutex_Destroy(EAMutex *m)`: nothing to delete.
pub fn ea_mutex_destroy(_c: &mut Cpu, _m: u32) {}

// ---------------------------------------------------------------------------
// EAThread_* (0x3e5018 ..).

/// `void EAThread_InitMain()` (`THREAD_init`): record the main thread (signature, id 1: the main
/// job) and create the library mutex. The priority change is gone.
pub fn ea_thread_init_main(c: &mut Cpu) -> Result<(), Unwound> {
    ww(c, MAIN_THREAD, THREAD_SIGNATURE);
    ww(c, MAIN_THREAD + 4, 1);
    gcall(c, EA_MUTEX_INIT, [LIBRARY_MUTEX])?;
    Ok(())
}

/// `void EAThread_Shutdown()` (`THREAD_restore`): destroy the library mutex, clear the main
/// thread record.
pub fn ea_thread_shutdown(c: &mut Cpu) -> Result<(), Unwound> {
    gcall(c, EA_MUTEX_DESTROY, [LIBRARY_MUTEX])?;
    gcall(c, EA_MEM_ZERO, [MAIN_THREAD, 8])?;
    Ok(())
}

/// `u32 EAThread_Create(thread, entry, start, stack, size, priority)` (`THREAD_createparam`):
/// start `entry(start)` as a job on `stack` (the priority code, 0x61-0x67 or 100, no longer
/// matters); the record gets the job's id at `+4` and the signature at `+0`. Returns 1, or 0 when
/// the job could not be started.
pub fn ea_thread_create(
    c: &mut Cpu,
    thread: u32,
    entry: u32,
    start: u32,
    stack: u32,
    size: u32,
    _priority: u32,
) -> u32 {
    let sp = stack.wrapping_add(size).wrapping_sub(0x2a0);
    let id = (c.hooks.start_job)(c, entry, start, GAME_GP, sp);
    ww(c, thread + 4, id as u32);
    if id == 0 {
        return 0;
    }
    ww(c, thread, THREAD_SIGNATURE);
    1
}

/// `void EAThread_Destroy(thread)`: stopped and deleted a guest thread. The threads are jobs
/// now; nothing in a normal run ends one from outside.
pub fn ea_thread_destroy(c: &mut Cpu) {
    halt(
        c,
        "EAThread_Destroy: guest threads are jobs and end by returning",
    );
}

/// `u32 EAThread_WaitForExit(thread, timeout)`: polled a guest thread's status until it ended.
/// Nothing in a normal run waits for a thread to end.
pub fn ea_thread_wait_for_exit(c: &mut Cpu) {
    halt(c, "EAThread_WaitForExit: no guest threads to wait for");
}

/// `void EAThread_Exit()` (`THREAD_exit`): ended the calling thread. A job ends by returning.
pub fn ea_thread_exit(c: &mut Cpu) {
    halt(c, "EAThread_Exit: a job ends by returning");
}

/// `void EAThread_WakeupAlarm(arg)` (`THREAD_wakeOnAlarm`): the delay alarm's handler woke the
/// sleeping thread. The delays are native; nothing sleeps on an alarm.
pub fn ea_thread_wakeup_alarm(_c: &mut Cpu) {}

/// `void THREAD_yieldticks(int ticks)`: sleep `ticks` timer ticks: a delay of `ticks * hblank
/// rate / tick rate` hsyncs (16 bits), the way `EAFile_DelayTicks` waits. With `ticks <= 0` it
/// rotated the thread's ready queue: a place where due events are delivered.
pub fn thread_yieldticks(c: &mut Cpu, ticks: i32) -> Result<(), Unwound> {
    if ticks > 0 {
        let tick_rate = gcall(c, EA_TIMER_GET_TICK_RATE, [])? as i32;
        let hblank_rate = rw(c, TIMER_HBLANK_RATE) as i32;
        let hsyncs = (mips_div(ticks.wrapping_mul(hblank_rate), tick_rate) as u32) & 0xffff;
        delay(c, hsyncs)?;
    } else {
        deliver_events(c);
    }
    Ok(())
}

/// `void EAThread_Yield(int ms)`: sleep `ms` milliseconds (`ms * tick rate / 1000` ticks, at least
/// one) with `THREAD_yieldticks`; with `ms == 0` just a place where due events are delivered.
pub fn ea_thread_yield(c: &mut Cpu, ms: i32) -> Result<(), Unwound> {
    if ms != 0 {
        let rate = rw(c, TIMER_TICK_RATE) as i32;
        let ticks = mips_div(ms.wrapping_mul(rate), 1000);
        let ticks = if ticks > 0 { ticks } else { 1 };
        gcall(c, THREAD_YIELD_TICKS, [ticks as u32])?;
    } else {
        deliver_events(c);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// EATimer_Init (0x3e4af0).

/// Wait until the interrupt counter reaches `end`: advance the clock to the next event and
/// deliver it. With no event pending nothing could bump the counter: that halts.
fn wait_for_irq_count(c: &mut Cpu, end: i32) {
    while (rw(c, TIMER_IRQ_COUNT) as i32) < end {
        if c.next_event == u64::MAX {
            halt(
                c,
                "EATimer_Init: waiting for timer interrupts that nothing raises",
            );
            return;
        }
        c.cycles = (c.cycles + 1).max(c.next_event);
        c.event();
    }
}

/// `int EATimer_Init(int hz)` (`TIMER_init`): start EE timer 1 at `hz` (0 means 100) as the
/// timer interrupt: compare value, prescaler mode, `EATimer_Rcnt1Handler` on INTC 10. Unless the
/// video mode is known it then measures a frame with timer 0 over one `ticks per interrupt`
/// wait and picks the mode by the hblank count (`EATimer_SetVideoMode`). The shutdown handler is
/// registered last. Returns the ticks per interrupt. A second call returns it at once.
pub fn eatimer_init(c: &mut Cpu, hz: i32) -> Result<u32, Unwound> {
    if rw(c, TIMER_HANDLER_ID) != 0 {
        return Ok(rw(c, TIMER_TICK_RATE));
    }
    let hz = if hz == 0 { 100 } else { hz };
    // Prescaler and bus clock by rate: >= 3150 Hz /1, >= 196 Hz /16, below /256.
    let (base, mode): (i32, u32) = if hz >= 3150 {
        (0x08ca_0000, 0)
    } else if hz >= 196 {
        (0x008c_a000, 1)
    } else {
        (0x0008_ca00, 2)
    };
    let half = hz.wrapping_add(((hz as u32) >> 31) as i32) >> 1;
    let period = mips_div(half.wrapping_add(base), hz);
    c.sh(TIMER_COMPARE, period as u32 as u64);
    let ticks = mips_div(base, (period as u32 & 0xffff) as i32);
    ww(c, TIMER_TICK_RATE, ticks as u32);
    // Timer 1: count 0, the compare value, the mode with compare reset and interrupt.
    ww(c, T1_COUNT, 0);
    let compare = c.lhu(TIMER_COMPARE) as u32;
    ww(c, T1_COMP, compare);
    ww(c, T1_MODE, mode | 0x180);
    let id = (c.hooks.add_handler)(c, false, 10, EA_TIMER_RCNT1_HANDLER, 0);
    ww(c, TIMER_HANDLER_ID, id as u32);
    (c.hooks.irq_enable)(c, false, 10, true);
    if rw(c, TIMER_HBLANK_RATE) == 0 {
        // Measure a frame with timer 0 (bus clock / 256) over `ticks` timer interrupts.
        let count0 = rw(c, T0_COUNT);
        let mode0 = rw(c, T0_MODE);
        ww(c, T0_MODE, 0x83);
        let end = (rw(c, TIMER_IRQ_COUNT) as i32).wrapping_add(ticks);
        wait_for_irq_count(c, end);
        let count1 = rw(c, T0_COUNT);
        // (both saved values go back to the count register: the mode keeps 0x83)
        ww(c, T0_COUNT, count0);
        ww(c, T0_COUNT, mode0);
        let mut d = count1.wrapping_sub(count0) as i32;
        if d < 0 {
            d = d.wrapping_add(0x10000);
        }
        let d = d as u32;
        if d.wrapping_sub(15701) < 0x63 {
            gcall(c, EA_TIMER_SET_VIDEO_MODE, [1])?;
        } else if d.wrapping_sub(15576) < 0x63 {
            gcall(c, EA_TIMER_SET_VIDEO_MODE, [2])?;
        } else if d.wrapping_sub(28801) < 0xc7f {
            gcall(c, EA_TIMER_SET_VIDEO_MODE, [3])?;
        }
    }
    gcall(c, EA_ADD_SHUTDOWN_HANDLER, [EA_TIMER_SHUTDOWN])?;
    Ok(rw(c, TIMER_TICK_RATE))
}

// ---------------------------------------------------------------------------
// EAThread_IsCurrent / GetPriority / SetPriority / IsFinished, EAFile_CdReadThread (cluster n2).

/// The priorities `EAThread_SetPriority` was given, by job id: the kernel's priority is gone and
/// nothing schedules by it, so this is only what `EAThread_GetPriority` reports back.
#[derive(Default)]
pub struct ThreadPriorities {
    by_id: std::collections::HashMap<u32, u32>,
}

/// The id a thread argument stands for: null is the library's current id word, `-1` the calling
/// job, else the id in the record (`+4`).
fn thread_id_of(c: &mut Cpu, thread: u32) -> u32 {
    match thread {
        0 => rw(c, CURRENT_THREAD_ID),
        THREAD_SELF => (c.hooks.thread_id)(c),
        t => rw(c, t.wrapping_add(4)),
    }
}

/// `u32 EAThread_IsCurrent(thread)` (0x3e5440): nonzero when the caller runs on `thread` (null
/// means the library's current id, `-1` the caller itself).
pub fn ea_thread_is_current(c: &mut Cpu, thread: u32) -> u32 {
    let me = (c.hooks.thread_id)(c);
    (me == thread_id_of(c, thread)) as u32
}

/// `u32 EAThread_GetPriority(thread)` (0x3e5498): the priority last set for the thread (0 when
/// none was: the kernel's priority word is gone).
pub fn ea_thread_get_priority(c: &mut Cpu, thread: u32) -> u32 {
    let id = thread_id_of(c, thread);
    c.state::<ThreadPriorities>()
        .by_id
        .get(&id)
        .copied()
        .unwrap_or(0)
}

/// `u32 EAThread_SetPriority(thread, prio)` (0x3e5508): remember the priority (no scheduler to
/// tell); always 1.
pub fn ea_thread_set_priority(c: &mut Cpu, thread: u32, prio: u32) -> u32 {
    let id = thread_id_of(c, thread);
    c.state::<ThreadPriorities>().by_id.insert(id, prio);
    1
}

/// `u32 EAThread_IsFinished(thread)` (0x3e5580): the record's job id is 0 when the job never
/// started (finished); a job that exists runs or waits (not finished). A job that returned is
/// not noticed: nothing asks for it in a normal run.
pub fn ea_thread_is_finished(c: &mut Cpu, thread: u32) -> u32 {
    (rw(c, thread.wrapping_add(4)) == 0) as u32
}

/// `void EAFile_CdReadThread()`: the CD read thread's body. It is not started any more (the
/// semaphore it waited on is gone), so reaching it halts.
pub fn ea_file_cd_read_thread(c: &mut Cpu) {
    halt(
        c,
        "EAFile_CdReadThread: never started (the CD reads are native)",
    );
}

// ---------------------------------------------------------------------------
// Register adapters (what the override table installs).

fn adapt_cd_init(c: &mut Cpu) {
    let (n, files) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| ea_file_cd_init(c, n, files).map(Some));
}

fn adapt_cd_signal(c: &mut Cpu) {
    ea_file_cd_signal(c);
    ret(c);
}

fn adapt_cd_read(c: &mut Cpu) {
    let (file, buf, offset, count) = (arg(c, 0), arg(c, 1), arg(c, 2) as i32, arg(c, 3) as i32);
    guest_ret(c, |c| {
        ea_file_cd_read(c, file, buf, offset, count).map(|v| Some(v as u32))
    });
}

fn adapt_cd_mount_disc(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_cd_mount_disc(c).map(Some));
}

fn adapt_cd_shutdown(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_cd_shutdown(c).map(|_| None));
}

fn adapt_alarm_handler(c: &mut Cpu) {
    ea_file_alarm_handler(c);
    ret(c);
}

fn adapt_cd_issue_read(c: &mut Cpu) {
    guest_ret(c, |c| ea_file_cd_issue_read(c).map(|_| None));
}

fn adapt_mutex_init(c: &mut Cpu) {
    let m = arg(c, 0);
    let v = ea_mutex_init(c, m);
    set_ret(c, v);
    ret(c);
}

fn adapt_mutex_destroy(c: &mut Cpu) {
    let m = arg(c, 0);
    ea_mutex_destroy(c, m);
    ret(c);
}

fn adapt_thread_init_main(c: &mut Cpu) {
    guest_ret(c, |c| ea_thread_init_main(c).map(|_| None));
}

fn adapt_thread_shutdown(c: &mut Cpu) {
    guest_ret(c, |c| ea_thread_shutdown(c).map(|_| None));
}

fn adapt_thread_create(c: &mut Cpu) {
    let a: [u32; 6] = std::array::from_fn(|i| arg(c, i));
    let v = ea_thread_create(c, a[0], a[1], a[2], a[3], a[4], a[5]);
    set_ret(c, v);
    ret(c);
}

/// The halting services leave the machine as `fatal` left it.
fn adapt_thread_destroy(c: &mut Cpu) {
    ea_thread_destroy(c);
}

fn adapt_yieldticks(c: &mut Cpu) {
    let ticks = arg(c, 0) as i32;
    guest_ret(c, |c| thread_yieldticks(c, ticks).map(|_| None));
}

fn adapt_wakeup_alarm(c: &mut Cpu) {
    ea_thread_wakeup_alarm(c);
    ret(c);
}

fn adapt_thread_yield(c: &mut Cpu) {
    let ms = arg(c, 0) as i32;
    guest_ret(c, |c| ea_thread_yield(c, ms).map(|_| None));
}

fn adapt_wait_for_exit(c: &mut Cpu) {
    ea_thread_wait_for_exit(c);
}

fn adapt_thread_exit(c: &mut Cpu) {
    ea_thread_exit(c);
}

fn adapt_timer_init(c: &mut Cpu) {
    let hz = arg(c, 0) as i32;
    guest_ret(c, |c| eatimer_init(c, hz).map(Some));
}

fn adapt_thread_is_current(c: &mut Cpu) {
    let t = arg(c, 0);
    let v = ea_thread_is_current(c, t);
    set_ret(c, v);
    ret(c);
}

fn adapt_thread_get_priority(c: &mut Cpu) {
    let t = arg(c, 0);
    let v = ea_thread_get_priority(c, t);
    set_ret(c, v);
    ret(c);
}

fn adapt_thread_set_priority(c: &mut Cpu) {
    let (t, p) = (arg(c, 0), arg(c, 1));
    let v = ea_thread_set_priority(c, t, p);
    set_ret(c, v);
    ret(c);
}

fn adapt_thread_is_finished(c: &mut Cpu) {
    let t = arg(c, 0);
    let v = ea_thread_is_finished(c, t);
    set_ret(c, v);
    ret(c);
}

/// Halts, leaving the machine as `fatal` left it.
fn adapt_cd_read_thread(c: &mut Cpu) {
    ea_file_cd_read_thread(c);
}

// ---------------------------------------------------------------------------
// Tests: the boundary oracle against the generated bodies (`--features ee-reference`).

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{Rng, DATA, SP};
    use std::ptr::addr_of_mut;

    // -- gated fakes of the register-level callees -------------------------------------------
    //
    // Every callee of these functions is faked while the gate word holds the magic (the
    // function table and the override slots reach the fake from both the old and the typed
    // side); with the gate off the fakes run the body they replaced. A fake logs its call (the
    // boundary oracle compares it) and answers from a per-callee script (`[count, next,
    // values...]`, cycled) or, without one, the oracle's call-index hash.

    const GATE: u32 = DATA + 0xa_0000;
    const MAGIC: u32 = 0x6561_f11e;
    /// Nonzero: `StartThread` is dropped (the thread is inert and not started).
    const INERT: u32 = GATE + 4;
    const SCRIPTS: u32 = GATE + 0x100;

    fn script_slot(addr: u32) -> u32 {
        match addr {
            SCE_CD_INIT => 0,
            SCE_CD_GET_DISK_TYPE => 1,
            SCE_CD_READ => 2,
            SCE_CD_SYNC => 3,
            SCE_CD_GET_ERROR => 4,
            STRNCMP => 5,
            EA_FILE_CD_RESET => 6,
            STRLEN => 7,
            EA_TIMER_GET_TICK_RATE => 8,
            _ => 9,
        }
    }

    /// Give callee `addr` the results `vals` (cycled).
    fn script(c: &mut Cpu, addr: u32, vals: &[u32]) {
        let base = SCRIPTS + script_slot(addr) * 0x40;
        c.bus.write32(base, vals.len() as u32);
        c.bus.write32(base + 4, 0);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(base + 8 + 4 * i as u32, *v);
        }
    }

    fn fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        if addr == 0x0042_48e8 {
            // The guarded `EnableIntc`: the typed side calls the hook directly.
            let n = c.g[A0][0] as u32;
            (c.hooks.irq_enable)(c, false, n, true);
            c.pc = ra;
            return;
        }
        fakes::fake(c, addr, ra);
        let base = SCRIPTS + script_slot(addr) * 0x40;
        let n = c.bus.read32(base);
        if n != 0 {
            let i = c.bus.read32(base + 4);
            c.bus.write32(base + 4, i.wrapping_add(1));
            let v = c.bus.read32(base + 8 + 4 * (i % n));
            c.g[V0][0] = sx(v);
        }
    }

    fn nothing_behind(_: &mut Cpu) {
        panic!("a gated fake runs with nothing behind it");
    }

    fn gated<const A: u32>(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, fakes::prev_cell(gated::<A>), nothing_behind);
        }
        fake_call(c, A)
    }

    macro_rules! hook_all {
        ($(($addr:literal, $slot:path)),* $(,)?) => {
            fn hook_all() {
                $( fakes::hook(addr_of_mut!($slot), gated::<$addr>, fakes::prev_cell(gated::<$addr>)); )*
            }
        };
    }

    hook_all! {
        (0x0040_1718, ssx3_ee::s15::OVERRIDE_00401718),
        (0x0040_2450, ssx3_ee::s15::OVERRIDE_00402450),
        (0x0040_1bf0, ssx3_ee::s15::OVERRIDE_00401BF0),
        (0x0040_2268, ssx3_ee::s15::OVERRIDE_00402268),
        (0x0040_1fd8, ssx3_ee::s15::OVERRIDE_00401FD8),
        (0x0040_0a78, ssx3_ee::s15::OVERRIDE_00400A78),
        (0x0040_08a0, ssx3_ee::s15::OVERRIDE_004008A0),
        (0x0040_1df8, ssx3_ee::s15::OVERRIDE_00401DF8),
        (0x0040_13e8, ssx3_ee::s15::OVERRIDE_004013E8),
        (0x0040_2300, ssx3_ee::s15::OVERRIDE_00402300),
        (0x0041_66f4, ssx3_ee::s15::OVERRIDE_004166F4),
        (0x0041_6810, ssx3_ee::s15::OVERRIDE_00416810),
        (0x0041_62d0, ssx3_ee::s15::OVERRIDE_004162D0),
        (0x0041_6b18, ssx3_ee::s15::OVERRIDE_00416B18),
        (0x0042_48e8, ssx3_ee::s15::OVERRIDE_004248E8),
        (0x003e_3618, ssx3_ee::s14::OVERRIDE_003E3618),
        (0x003e_3758, ssx3_ee::s14::OVERRIDE_003E3758),
        (0x003e_39a8, ssx3_ee::s14::OVERRIDE_003E39A8),
        (0x003e_57f8, ssx3_ee::s14::OVERRIDE_003E57F8),
        (0x003e_58c8, ssx3_ee::s14::OVERRIDE_003E58C8),
        (0x003e_6448, ssx3_ee::s14::OVERRIDE_003E6448),
        (0x003e_6220, ssx3_ee::s14::OVERRIDE_003E6220),
        (0x003e_6574, ssx3_ee::s14::OVERRIDE_003E6574),
        (0x003d_e420, ssx3_ee::s14::OVERRIDE_003DE420),
        (0x003e_35b0, ssx3_ee::s14::OVERRIDE_003E35B0),
        (0x003e_5698, ssx3_ee::s14::OVERRIDE_003E5698),
        (0x003e_56e0, ssx3_ee::s14::OVERRIDE_003E56E0),
        (0x003e_5008, ssx3_ee::s14::OVERRIDE_003E5008),
        (0x003e_52b0, ssx3_ee::s14::OVERRIDE_003E52B0),
        (0x003e_6690, ssx3_ee::s14::OVERRIDE_003E6690),
        (0x003e_4a30, ssx3_ee::s14::OVERRIDE_003E4A30),
    }

    /// The old body's kernel calls as the typed side makes them: [`fakes::kernel_map`], with
    /// thread teardown and sleeps dropped, an alarm set as the delay that replaced it, the
    /// interrupt-context rotate dropped, and (with [`INERT`]) `StartThread` dropped.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        match fakes::stub_name(t) {
            Some("StartThread") if c.bus.read32(INERT) != 0 => return Map::Drop(0),
            Some(
                "DeleteThread" | "TerminateThread" | "SleepThread" | "WakeupThread"
                | "ExitDeleteThread",
            ) => return Map::Drop(0),
            _ => {}
        }
        if (0x0042_3b20..0x0042_3b40).contains(&t) {
            // SetAlarm(hsyncs, ...): the delay of `hsyncs`.
            return Map::As([EA_FILE_DELAY_TICKS as u64, r[1], 0, 0, 0, r[5], r[6]]);
        }
        if (0x0042_4ce8..0x0042_4cf8).contains(&t) {
            return Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    /// A test machine with the fakes hooked and open, no scripts, threads started.
    fn base(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        hook_all();
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(INERT, 0);
        for slot in 0..10 {
            c.bus.write32(SCRIPTS + slot * 0x40, 0);
        }
        c.pc = entry;
        r
    }

    fn put(c: &mut Cpu, a: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(a + i as u32, *b);
        }
    }

    // -- EAFile_CdSignal, EAFile_AlarmHandler ------------------------------------------------

    /// The semaphore signal is dropped (the old body's `iSignalSema` is not compared).
    #[test]
    fn cd_signal_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e3ad8__generated,
            adapt_cd_signal,
            16,
            &|c, seed| {
                base(c, seed, 0x3e3ad8, 0x003e_3ad8);
                c.bus.write32(CD + 0xc, seed + 1);
            },
            map,
            &[],
        );
    }

    /// The alarm handler: the semaphore signal is dropped, interrupts get enabled.
    #[test]
    fn alarm_handler_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e3588__generated,
            adapt_alarm_handler,
            16,
            &|c, seed| {
                base(c, seed, 0x3e3588, 0x003e_3588);
                c.g[A2][0] = (seed + 5) as u64;
            },
            map,
            &[],
        );
    }

    // -- EAFile_CdIssueRead -------------------------------------------------------------------

    /// Branches: flag bit 0 off/on (the destination or the sector buffer), a read accepted on
    /// the first, second or third try (delays and syncs between), three refusals (the failed
    /// flags). Flags with other bits set.
    #[test]
    fn cd_issue_read_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e3b00__generated,
            adapt_cd_issue_read,
            96,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e3b00, 0x003e_3b00);
                let flags = [0u32, 1, 2, 6, 3][(seed % 5) as usize];
                c.bus.write32(CD_FLAGS, flags);
                c.bus.write32(R_LBA, r.next_u32() % 0x1000);
                c.bus.write32(R_NSECT, 1 + r.next_u32() % 4);
                c.bus.write32(R_BUF, DATA + 0x4000);
                c.bus.write32(CD_SECTOR, DATA + 0x6000);
                let k = (seed / 5 % 4) as usize;
                let mut reads = vec![0; k.min(3)];
                if k < 3 {
                    reads.push(1);
                }
                script(c, SCE_CD_READ, &reads);
            },
            map,
            &[],
        );
    }

    // -- EAFile_CdShutdown --------------------------------------------------------------------

    /// The sync task and the callback removed, the thread and semaphore deletes dropped, the CD
    /// shut down.
    #[test]
    fn cd_shutdown_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e44b0__generated,
            adapt_cd_shutdown,
            16,
            &|c, seed| {
                base(c, seed, 0x3e44b0, 0x003e_44b0);
                c.bus.write32(CD_TID, 0x10 + seed);
                c.bus.write32(CD_SEMA, 0x20 + seed);
            },
            map,
            &[],
        );
    }

    // -- EAFile_CdRead ------------------------------------------------------------------------

    /// Branches: offset 0, a sector boundary, unaligned and negative; counts under a sector,
    /// a sector, many sectors and past the file's end; a 64-byte aligned destination or not;
    /// the first sector cached (the copy: nothing left and completion, more to read with each
    /// of the three plans) or not (the signal tail).
    #[test]
    fn cd_read_matches() {
        const OFFSETS: [i32; 6] = [0, 0x800, 0x1234, 0x7ff, -5, 0x3ff0];
        const COUNTS: [i32; 6] = [0x10, 0x7ff, 0x800, 0x2345, 0x9000, 0x1800];
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e4648__generated,
            adapt_cd_read,
            432,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e4648, 0x003e_4648);
                let offset = OFFSETS[(seed % 6) as usize];
                let count = COUNTS[(seed / 6 % 6) as usize];
                let aligned_buf = seed / 36 % 2 == 0;
                let cached = seed / 72 % 3 != 0;
                let file = 1 + seed / 216 % 2;
                let table = DATA + 0x2000;
                let stride = 0x10 + r.next_u32() % 0x10;
                c.bus.write32(SET_NAMELEN, stride - 0xc);
                c.bus.write32(CD_FILES, table);
                let lba = 100 + 50 * file;
                c.bus.write32(table + stride * (file - 1) + 4, lba);
                c.bus.write32(
                    table + stride * (file - 1) + 8,
                    0x4000 + r.next_u32() % 0x2000,
                );
                let first = (if offset >= 0 { offset } else { offset + 0x7ff }) >> 11;
                c.bus.write32(
                    CD_CACHED,
                    if cached {
                        lba + first as u32
                    } else {
                        r.next_u32()
                    },
                );
                c.bus.write32(CD_SECTOR, DATA + 0x6_0000);
                c.bus.write32(CD_FLAGS, [0, 1, 2, 7][(seed % 4) as usize]);
                for w in 0..8 {
                    c.bus.write32(CD_READ + 4 * w, 0x5a5a_0000 + w);
                }
                c.g[A0][0] = file as u64;
                c.g[A1][0] = (DATA + 0x4000 + if aligned_buf { 0 } else { 4 }) as u64;
                c.g[A2][0] = sx(offset as u32);
                c.g[A3][0] = sx(count as u32);
            },
            map,
            &[],
        );
    }

    // -- EAFile_CdMountDisc -------------------------------------------------------------------

    /// Branches: the drive opening at once or after refusals (both `sceCdInit` modes), reads
    /// refused and accepted, syncs busy and idle, the first read's error (retry with the
    /// longer delay), no sectors to re-read, sectors re-read through the sector buffer or to
    /// the destination (flag bit 0), a read error in the middle (the long delay).
    #[test]
    fn cd_mount_disc_matches() {
        const INITS: [&[u32]; 3] = [&[1], &[0, 0, 1, 1], &[0, 1, 1]];
        // Mostly zeros, so the outer retry (`GetError != 0`) ends within a few rounds whatever
        // the cycle's alignment with the calls of each round.
        const ERRORS: [&[u32]; 5] = [
            &[0],
            &[1, 0, 0, 0, 0, 0, 0, 0, 0],
            &[0, 1, 0, 0, 0, 0, 0, 0, 0],
            &[1, 1, 0, 0, 0, 0, 0, 0, 0],
            &[0, 0, 1, 0, 0, 0, 0, 0, 0],
        ];
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e3d78__generated,
            adapt_cd_mount_disc,
            180,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e3d78, 0x003e_3d78);
                script(c, SCE_CD_INIT, INITS[(seed % 3) as usize]);
                script(c, SCE_CD_GET_ERROR, ERRORS[(seed / 3 % 5) as usize]);
                script(
                    c,
                    SCE_CD_READ,
                    if seed / 15 % 2 == 0 {
                        &[1][..]
                    } else {
                        &[0, 1][..]
                    },
                );
                script(
                    c,
                    SCE_CD_SYNC,
                    if seed / 30 % 2 == 0 {
                        &[0][..]
                    } else {
                        &[1, 0][..]
                    },
                );
                c.bus.write32(CD_FLAGS, (seed / 60) % 2);
                c.bus.write32(CD_SECTOR, DATA + 0x6000);
                c.bus.write32(SET_MMODE, r.next_u32());
                // The copy of the read in progress (the copy callee is a fake: the frame holds
                // what the fixture put there).
                let req = SP - 0xd0;
                let nsect = [0u32, 1, 3][(seed / 60 % 3) as usize];
                put(c, req, &[0; 0x18]);
                c.bus.write32(req + 0xc, 0x1000 + r.next_u32() % 0x100);
                c.bus.write32(req + 0x10, nsect);
                c.bus.write32(req + 0x14, DATA + 0x4000);
                c.bus.write32(req, 0x1800);
            },
            map,
            &[],
        );
    }

    // -- EAFile_CdInit ------------------------------------------------------------------------

    /// Branches (by seed): the drive not initialising; a disc of another type, type 0x12, type
    /// 0x14 on the second ask; the built-in file list (backslashes in paths, an empty list, a
    /// list longer than the table) or the disc's own root directory (an empty root name, a
    /// named root found at its third record or not found before the sector's end). The thread,
    /// semaphore and their id words are not compared.
    #[test]
    fn cd_init_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e4040__generated,
            adapt_cd_init,
            288,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e4040, 0x003e_4040);
                c.bus.write32(INERT, 1);
                let kind = seed % 12;
                script(c, SCE_CD_INIT, if kind == 0 { &[0][..] } else { &[1][..] });
                script(
                    c,
                    SCE_CD_GET_DISK_TYPE,
                    match kind {
                        1 => &[1, 2],
                        3 => &[1, 0x14],
                        _ => &[0x12, 0],
                    },
                );
                script(c, STRLEN, &[3, 5, 4]);
                let builtin = kind % 2 == 0;
                let n = [0x20u32, 0x1, 0x3, 0x40][(seed / 12 % 4) as usize];
                c.bus.write32(SET_NAMELEN, 0x10 + seed / 3 % 0x10);
                c.bus.write32(OPT_MALLOC, fakes::FAKE);
                c.bus.write32(OPT_FREE, fakes::FAKE + 0x10);
                c.bus.write32(DIR_SEED, r.next_u32());
                c.bus.write32(DIR_ENTRIES, DATA + 0x3000);
                c.bus.write32(DIR_COUNT, 0);
                c.bus.write32(SET_MMODE, 2);
                // The built-in list: {name, lba, size, path} x3, ended by an empty name.
                let list = DATA + 0x5000;
                let names = DATA + 0x6000;
                put(c, names, b"ABC.DAT;1\0DEF.DAT;1\0GHI;1\0\0");
                let live = if seed / 48 % 4 == 3 { 0 } else { 3 };
                for i in 0..3u32 {
                    let e = list + 0x10 * i;
                    let at = if i < live {
                        names + 10 * i
                    } else {
                        names + 0x30
                    };
                    c.bus.write32(e, at);
                    c.bus.write32(e + 4, 100 + i);
                    c.bus.write32(e + 8, 0x1000 * (i + 1));
                    c.bus.write32(e + 0xc, DATA + 0x6200);
                }
                c.bus.write32(list + 0x30, names + 0x30);
                c.bus.write32(OPT_BUILTIN, if builtin { list } else { 0 });
                // The path buffer in the frame holds backslashes (the copy callee is a fake).
                let frame = SP - 0x1210;
                put(c, frame + 0x1050, b"a\\b\\c\0");
                // The disc: the root name and the records of the sector buffer (the third is
                // at the sector's end, the scan leaves it when a record length passes it).
                let root = DATA + 0x7000;
                put(c, root, b"ROOT\0");
                c.bus.write32(
                    SET_ROOT,
                    if seed / 24 % 2 == 0 {
                        root
                    } else {
                        DATA + 0x7100
                    },
                );
                let pvd = DATA + 0x8000;
                for w in 0..0x40 {
                    c.bus.write32(pvd + 4 * w, r.next_u32());
                }
                let record = SECTOR_BUFFER + 0x780;
                put(c, record, &[0x40]);
                put(c, record + 0x40, &[0x40]);
                put(c, SECTOR_BUFFER + 0x800, &[0x7f]);
                script(c, EA_FILE_CD_RESET, &[pvd, record]);
                script(
                    c,
                    STRNCMP,
                    if seed / 96 % 2 == 0 {
                        &[1, 1, 0][..]
                    } else {
                        &[1][..]
                    },
                );
                c.g[A0][0] = n as u64;
                c.g[A1][0] = (DATA + 0x2000) as u64;
            },
            map,
            &[CD_TID..CD_TID + 8, SP - 0x1210..SP - 0x11b0],
        );
    }

    // -- EAMutex_Init, EAMutex_Destroy --------------------------------------------------------

    fn mutex_skip() -> Vec<std::ops::Range<u32>> {
        (0..8)
            .map(|k| DATA + 0x10c + 0x10 * k..DATA + 0x110 + 0x10 * k)
            .collect()
    }

    fn mutex_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry as u64, entry);
        c.g[A0][0] = (DATA + 0x100 + 0x10 * (seed % 8)) as u64;
        for i in 0..4 {
            c.bus.write32(DATA + 0x100 + 4 * i, r.next_u32());
        }
    }

    /// The counters cleared; the semaphore creation and its id word are gone (the word is not
    /// compared).
    #[test]
    fn mutex_init_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e5698__generated,
            adapt_mutex_init,
            32,
            &|c, seed| mutex_setup(c, seed, 0x003e_5698),
            map,
            &mutex_skip(),
        );
    }

    /// The semaphore deletion is dropped.
    #[test]
    fn mutex_destroy_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e56e0__generated,
            adapt_mutex_destroy,
            32,
            &|c, seed| mutex_setup(c, seed, 0x003e_56e0),
            map,
            &mutex_skip(),
        );
    }

    // -- EAThread_InitMain, EAThread_Shutdown -------------------------------------------------

    /// The record words (id 1: `GetThreadId` answers 1 in the map), the library mutex created.
    #[test]
    fn thread_init_main_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e5018__generated,
            adapt_thread_init_main,
            16,
            &|c, seed| {
                base(c, seed, 0x3e5018, 0x003e_5018);
            },
            map,
            &[],
        );
    }

    /// The library mutex destroyed, the record cleared.
    #[test]
    fn thread_shutdown_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e5068__generated,
            adapt_thread_shutdown,
            16,
            &|c, seed| {
                base(c, seed, 0x3e5068, 0x003e_5068);
            },
            map,
            &[],
        );
    }

    // -- EAThread_Create ----------------------------------------------------------------------

    const PRIORITY_ARMS: [u32; 7] = [
        0x003e_5108,
        0x003e_5110,
        0x003e_5118,
        0x003e_5138,
        0x003e_5120,
        0x003e_5128,
        0x003e_5130,
    ];

    /// Every priority code (below 0x61, the table's seven arms, above 0x67): the job starts with
    /// the entry, the start parameter, the game's `gp` and the top of its stack; the record gets
    /// the signature (its id word is not compared: the job's id is another number than the
    /// kernel's). The creation failing is not reachable: the map answers a thread id.
    #[test]
    fn thread_create_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e50c8__generated,
            adapt_thread_create,
            80,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e50c8, 0x003e_50c8);
                for (i, w) in PRIORITY_ARMS.iter().enumerate() {
                    c.bus.write32(0x0049_5e00 + 4 * i as u32, *w);
                }
                c.bus.write32(DATA + 0x400, r.next_u32());
                c.bus.write32(DATA + 0x404, r.next_u32());
                c.g[A0][0] = (DATA + 0x400) as u64;
                c.g[A1][0] = (0x0010_0000 + 0x10 * (seed % 7)) as u64;
                c.g[A2][0] = (DATA + 0x500 + seed) as u64;
                c.g[A3][0] = (DATA + 0x10_0000) as u64;
                c.g[T0][0] = 0x4000;
                c.g[T1][0] = [0u64, 0x60, 0x61, 0x62, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68]
                    [r.next_u32() as usize % 10];
            },
            map,
            &[DATA + 0x404..DATA + 0x408],
        );
    }

    // -- THREAD_yieldticks, EAThread_Yield, EAThread_WakeupAlarm -------------------------------

    /// Positive ticks (the alarm and sleep become one delay of `ticks * hblank rate / tick
    /// rate` hsyncs, 16 bits, a zero tick rate included), zero and negative ticks (the
    /// status/rotate calls, in or out of an interrupt, become a place for events).
    #[test]
    fn yieldticks_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e52b0__generated,
            adapt_yieldticks,
            200,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e52b0, 0x003e_52b0);
                c.g[A0][0] = match seed % 4 {
                    0 => 0,
                    1 => sx(r.next_u32() % 100 + 1),
                    2 => sx(0u32.wrapping_sub(1 + r.next_u32() % 4)),
                    _ => sx(r.next_u32() % 100_000 + 1),
                };
                script(
                    c,
                    EA_TIMER_GET_TICK_RATE,
                    &[[60u32, 1000, 0, 7][(seed / 4 % 4) as usize]],
                );
                c.bus.write32(0x0045_0de4, (seed / 16) % 2);
                c.bus.write32(TIMER_HBLANK_RATE, r.next_u32() % 2000);
            },
            map,
            &[],
        );
    }

    /// Milliseconds zero (events), positive (ticks from the tick rate, at least one: a rate of
    /// zero or a tiny wait) and negative; the sleep itself is a fake `THREAD_yieldticks`.
    #[test]
    fn thread_yield_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e5398__generated,
            adapt_thread_yield,
            200,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e5398, 0x003e_5398);
                c.g[A0][0] = match seed % 4 {
                    0 => 0,
                    1 => (r.next_u32() % 100) as u64,
                    2 => sx(r.next_u32() % 4 + 0xffff_fffc),
                    _ => r.next_u32() as u64,
                };
                c.bus
                    .write32(TIMER_TICK_RATE, [60, 1000, 0, 7][(seed / 4 % 4) as usize]);
                c.bus.write32(0x0045_0de4, (seed / 16) % 2);
            },
            map,
            &[],
        );
    }

    /// The wake-up of the alarm's sleeper (`iWakeupThread` is dropped).
    #[test]
    fn wakeup_alarm_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e5290__generated,
            adapt_wakeup_alarm,
            16,
            &|c, seed| {
                base(c, seed, 0x3e5290, 0x003e_5290);
                c.g[A2][0] = (seed + 3) as u64;
            },
            map,
            &[],
        );
    }

    // -- EAThread_Destroy, EAThread_WaitForExit, EAThread_Exit: halt ---------------------------

    thread_local! {
        static HALTED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    }

    fn rec_fatal(_: &mut Cpu, _: u32, msg: &str) {
        HALTED.with(|h| *h.borrow_mut() = Some(msg.to_string()));
    }

    fn halts(adapter: GuestFn, entry: u32, what: &str) {
        let mut c = crate::difftest::fresh();
        c.hooks.fatal = rec_fatal;
        c.pc = entry;
        HALTED.with(|h| *h.borrow_mut() = None);
        adapter(&mut c);
        let msg = HALTED.with(|h| h.borrow_mut().take());
        assert!(msg.is_some_and(|m| m.contains(what)), "{what} did not halt");
    }

    /// These end or wait for a guest thread: halt with their message (the machine's `fatal`).
    #[test]
    fn guest_thread_services_halt() {
        halts(adapt_thread_destroy, 0x003e_51a0, "EAThread_Destroy");
        halts(adapt_wait_for_exit, 0x003e_55e0, "EAThread_WaitForExit");
        halts(adapt_thread_exit, 0x003e_5678, "EAThread_Exit");
        halts(adapt_cd_read_thread, 0x003e_3be0, "EAFile_CdReadThread");
    }

    // -- EAThread_IsCurrent, GetPriority, SetPriority, IsFinished (cluster n2) -------------------

    fn tid1(_: &mut Cpu) -> u32 {
        1
    }

    /// A thread argument: null, `-1` or a record at `DATA + 0x400` whose id word is the caller's
    /// (1, as the map answers `GetThreadId`) or another; the library's id word likewise.
    fn thread_arg(c: &mut Cpu, seed: u32, r: &mut Rng) {
        c.hooks.thread_id = tid1;
        c.bus.write32(
            DATA + 0x404,
            if seed / 3 % 2 == 0 { 1 } else { r.next_u32() },
        );
        c.bus.write32(
            CURRENT_THREAD_ID,
            if seed / 6 % 2 == 0 { 1 } else { r.next_u32() },
        );
        c.bus.write32(0x0045_0de4, seed / 12 % 2);
        c.g[A0][0] = match seed % 3 {
            0 => 0,
            1 => 0xffff_ffff,
            _ => (DATA + 0x400) as u64,
        };
    }

    /// Null (the library's id word), `-1` (answers 1) and a record; equal and unequal ids;
    /// both interrupt-flag values (the old body picked kernel calls by it, all dropped).
    #[test]
    fn thread_is_current_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e5440__generated,
            adapt_thread_is_current,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e5440, 0x003e_5440);
                thread_arg(c, seed, &mut r);
            },
            map,
            &[],
        );
    }

    /// The old body reads the status block of the dropped `ReferThreadStatus` (the stack word
    /// `sp - 0x28`): the fixture holds 0, the priority nothing set.
    #[test]
    fn thread_get_priority_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e5498__generated,
            adapt_thread_get_priority,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e5498, 0x003e_5498);
                thread_arg(c, seed, &mut r);
                // The machine's stack pointer is `SP`; the old frame is 0x40 bytes.
                c.bus.write32(SP - 0x40 + 0x18, 0);
            },
            map,
            &[],
        );
    }

    /// Null, `-1`, a record, both interrupt-flag values: the priority change is dropped, the
    /// answer is 1.
    #[test]
    fn thread_set_priority_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e5508__generated,
            adapt_thread_set_priority,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e5508, 0x003e_5508);
                thread_arg(c, seed, &mut r);
                c.g[A1][0] = r.next_u32() as u64;
            },
            map,
            &[],
        );
    }

    /// A job that never started (id 0: status 0, finished) and one that exists (the old body
    /// reads status 2, waiting: not finished); both interrupt-flag values. A dead status
    /// (bit 4) is not reached: no job reports it.
    #[test]
    fn thread_is_finished_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e5580__generated,
            adapt_thread_is_finished,
            32,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e5580, 0x003e_5580);
                let id = if seed % 2 == 0 { 0 } else { r.next_u32() | 1 };
                c.bus.write32(DATA + 0x404, id);
                c.bus.write32(0x0045_0de4, seed / 2 % 2);
                c.g[A0][0] = (DATA + 0x400) as u64;
                c.bus.write32(SP - 0x40, if id == 0 { 0 } else { 2 });
            },
            map,
            &[],
        );
    }

    /// Typed only: a priority comes back for the thread it was set on, per id.
    #[test]
    fn thread_priority_roundtrip() {
        let mut c = crate::difftest::fresh();
        c.hooks.thread_id = tid1;
        c.bus.write32(DATA + 0x404, 5);
        assert_eq!(ea_thread_get_priority(&mut c, DATA + 0x400), 0);
        assert_eq!(ea_thread_set_priority(&mut c, DATA + 0x400, 0x63), 1);
        assert_eq!(ea_thread_set_priority(&mut c, THREAD_SELF, 0x61), 1);
        assert_eq!(ea_thread_get_priority(&mut c, DATA + 0x400), 0x63);
        assert_eq!(ea_thread_get_priority(&mut c, THREAD_SELF), 0x61);
    }

    // -- EATimer_Init -------------------------------------------------------------------------

    /// The `hz` values of every prescaler and the divisions by zero (`i32::MIN`, `i32::MAX`
    /// give a zero compare value: the interrupt-count wait is skipped for them); the second call
    /// (the handler id set); the video mode known (no measurement) or not. The measurement waits
    /// for timer interrupts, which a test machine has none of: only the fixtures whose wait is
    /// empty reach it, and the mode picked by the hblank count (hblank ranges 15701, 15576,
    /// 28801) is not reached.
    #[test]
    fn timer_init_matches() {
        const HZS: [i32; 14] = [
            0,
            1,
            50,
            100,
            195,
            196,
            197,
            3000,
            3149,
            3150,
            5000,
            1_000_000,
            i32::MIN,
            0x7fff_ffff,
        ];
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e4af0__generated,
            adapt_timer_init,
            200,
            &|c, seed| {
                let mut r = base(c, seed, 0x3e4af0, 0x003e_4af0);
                let hz = HZS[(seed % 14) as usize];
                let zero_compare = hz == i32::MIN || hz == 0x7fff_ffff;
                c.bus
                    .write32(TIMER_HANDLER_ID, if seed % 5 == 0 { 0x1234 } else { 0 });
                c.bus.write32(TIMER_TICK_RATE, r.next_u32());
                c.bus.write32(
                    TIMER_HBLANK_RATE,
                    if zero_compare && seed % 2 == 0 {
                        0
                    } else {
                        0x3d09
                    },
                );
                c.bus.write32(TIMER_IRQ_COUNT, r.next_u32() >> 1);
                c.g[A0][0] = sx(hz as u32);
            },
            map,
            &[],
        );
    }
}
