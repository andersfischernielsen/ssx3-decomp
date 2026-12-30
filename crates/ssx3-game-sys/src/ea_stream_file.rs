//! The EA library's small file and stream helpers: finding an async file request by its handle,
//! asking whether it has finished and collecting what it read, checking a stream handle, the
//! stream ring's range test, the callback of an opened stream, telling archive headers apart, the
//! platform read and the tick counter.
//!
//! The async request pool, the stream blocks, the pending host read and the tick counter stay in
//! guest memory at their game addresses, because the rest of the file layer reads them there.
//! Every call to another game function goes by address. Handles and ring positions that the game
//! compares as whole 64-bit registers are `u64` here.
//!
//! Left out on purpose: cycle charges, the stack frames and their saved registers (no callee
//! reads the caller's frame) and the temporary registers the compiled leaves leave behind.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::Unwound;
use crate::guest_call::call_words;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

/// The replacements of this unit: (address, register adapter, name).
/// StreamFile_Validate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_validate(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dfbd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_validate)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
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
        let (handle, stream_out, channel_out) = (ssx3_ee_rt::cpu::sx(x0), x1, x2);
        let invalid = stream_file_validate(c, handle, stream_out, channel_out);
        set_ret(c, invalid);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamFile_RingInRange called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ring_in_range(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dfc08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ring_in_range)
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
        let inside = stream_file_ring_in_range(
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        set_ret(c, inside as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BigFile_GetType called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_type(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e2500;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_type)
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
        let header = x0;
        let kind = big_file_get_type(c, header);
        set_ret(c, kind as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EAFile_PlatformRead called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_platform_read_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e3350;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(platform_read_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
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
        let (file, buffer, offset, size) = (
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        finish(c, |c| ea_file_platform_read(c, file, buffer, offset, size));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EATimer_GetTicks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_ticks(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e4e98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_ticks)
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
        let ticks = ea_timer_get_ticks(c);
        set_ret(c, ticks);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AsyncFile_IsDone called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_done(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003df980;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_done)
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
        finish(c, |c| async_file_is_done(c, handle).map(|v| sx(v as u32)));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AsyncFile_GetResult called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_result(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003df9d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_result)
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
        let (handle, data, bytes) = (
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        finish(c, |c| {
            async_file_get_result(c, handle, data, bytes).map(|v| sx(v as u32))
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_ef70, a_from_handle, "AsyncFile_FromHandle"),
    (0x003d_f980, a_is_done, "AsyncFile_IsDone"),
    (0x003d_f9d8, a_get_result, "AsyncFile_GetResult"),
    (0x003d_fbd0, a_validate, "StreamFile_Validate"),
    (0x003d_fc08, a_ring_in_range, "StreamFile_RingInRange"),
    (0x003e_00d8, a_on_open, "StreamFile_OnOpen"),
    (0x003e_2500, a_get_type, "BigFile_GetType"),
    (0x003e_3350, platform_read_adapter, "EAFile_PlatformRead"),
    (0x003e_4e98, a_get_ticks, "EATimer_GetTicks"),
];

// --- Layout. -----------------------------------------------------------------------------------

/// The async file layer: its mutex, the number of request slots and the slot array.
const ASYNC_MUTEX: u32 = 0x0051_9c08;
const ASYNC_COUNT: u32 = 0x0051_9bf0;
const ASYNC_SLOTS: u32 = 0x0045_0c34;
/// A request slot: its handle comes first, then the bytes read so far, whether somebody waits for
/// the request, whether it was cancelled, the operation still running (0 when the request has
/// finished) and where the next read would go.
const ASYNC_SLOT_SIZE: u32 = 0x30;
const ASYNC_BYTES: u32 = 0x8;
const ASYNC_WAITED: u32 = 0xc;
const ASYNC_CANCELLED: u32 = 0x10;
const ASYNC_OP: u32 = 0x1c;
const ASYNC_CURSOR: u32 = 0x2c;
/// A handle is a serial number in the upper bits and the slot index in the low byte; the first
/// serial is `0x100`.
const ASYNC_FIRST_HANDLE: i64 = 0x100;
const ASYNC_INDEX_MASK: u64 = 0xff;

/// "MRTS": the first word of a stream block.
const STREAM_SIGNATURE: u32 = 0x4d52_5453;
/// The stream block's read priority, open file and pending file request.
const STREAM_PRIORITY: u32 = 0x40;
const STREAM_FILE: u32 = 0x16c;
const STREAM_REQUEST: u32 = 0x174;

/// The first two bytes of a compressed archive, and "BIGF" and "BIG" as big-endian words.
const COMPRESSED_MAGIC: u32 = 0xc0fb;
const BIGF_MAGIC: u32 = 0x4249_4746;
const BIG_PREFIX: u32 = 0x4249_4700;

/// The device in the top byte of a platform file handle, and the file number below it.
const DEVICE_SHIFT: u32 = 24;
const DEVICE_CD: i32 = 1;
const FILE_MASK: u32 = 0x00ff_ffff;

/// The host read waiting for `EAFile_HostReadService`: pending flag, file, buffer, offset, size.
const HOST_READ_PENDING: u32 = 0x0051_9c20;
const HOST_READ_FILE: u32 = HOST_READ_PENDING + 0x4;
const HOST_READ_BUFFER: u32 = HOST_READ_PENDING + 0x8;
const HOST_READ_OFFSET: u32 = HOST_READ_PENDING + 0xc;
const HOST_READ_SIZE: u32 = HOST_READ_PENDING + 0x10;

/// The EA timer's tick counter.
const TIMER_TICKS: u32 = 0x0045_0dcc;

// Callees.
const ASYNC_FILE_FROM_HANDLE: u32 = 0x003d_ef70;
const ASYNC_FILE_FREE: u32 = 0x003d_efc0;
const EA_FILE_RELEASE_REQUEST: u32 = 0x003d_d310;
const STREAM_FILE_ISSUE_READ: u32 = 0x003e_03d0;
const EA_FILE_CD_READ: u32 = 0x003e_4648;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Finish an adapter whose body makes calls: the whole `v0` and the return, or, after an unwind,
/// nothing.
fn finish(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> R<u64>) {
    let ra = c.g[RA][0];
    if let Ok(v0) = body(c) {
        c.g[V0][0] = v0;
        c.g[RA][0] = ra;
        ret(c);
    }
}

// --- Async files. ------------------------------------------------------------------------------

/// `AsyncFile* AsyncFile_FromHandle(int handle)` (0x3def70): the request slot a handle names, or 0
/// when the handle is below the first serial, its slot index is past the pool, or the slot has
/// been reused under another handle. All 64 bits of the handle are compared.
pub fn async_file_from_handle(c: &mut Cpu, handle: u64) -> u32 {
    if (handle as i64) < ASYNC_FIRST_HANDLE {
        return 0;
    }
    let index = (handle & ASYNC_INDEX_MASK) as u32;
    let count = rd32(c, ASYNC_COUNT) as i32;
    if index as i32 >= count {
        return 0;
    }
    let slot = rd32(c, ASYNC_SLOTS).wrapping_add(index * ASYNC_SLOT_SIZE);
    if c.lw(slot) == handle { slot } else { 0 }
}

fn a_from_handle(c: &mut Cpu) {
    adapt(c, e_from_handle)
}

fn e_from_handle(c: &mut Cpu, a: &Args) -> Done {
    let handle = a.d(0);
    Ok(Out::word(async_file_from_handle(c, handle)))
}

/// `int AsyncFile_IsDone(int handle)` (0x3df980): 1 when the request has finished, 0 while an
/// operation is still running, -1 when no request has this handle. Looks under the async file
/// mutex; the whole 64-bit handle goes to the lookup.
pub fn async_file_is_done(c: &mut Cpu, handle: u64) -> R<i32> {
    crate::ea_mutex::call_lock(c, ASYNC_MUTEX)?;
    let slot = call_words(c, ASYNC_FILE_FROM_HANDLE, &[handle])?;
    let done = if slot == 0 {
        -1
    } else {
        (rd32(c, (slot as u32).wrapping_add(ASYNC_OP)) == 0) as i32
    };
    crate::ea_mutex::call_unlock(c, ASYNC_MUTEX)?;
    Ok(done)
}

fn a_is_done(c: &mut Cpu) {
    let handle = arg64(c, 0);
    finish(c, |c| async_file_is_done(c, handle).map(|v| sx(v as u32)));
}

/// What a finished request read: the start of the data and its size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AsyncFileRead {
    pub data: u32,
    pub bytes: u32,
}

/// The answer of `AsyncFile_GetResult`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsyncFileResult {
    /// 1 for a finished request; -1 for a cancelled or an unknown one.
    pub code: i32,
    /// Both words 0 for a request cancelled during the wait. `None` when the handle was unknown or
    /// already cancelled: the game then leaves its caller's words alone.
    pub read: Option<AsyncFileRead>,
}

/// Where the two words of a result go.
enum ReadOutput<'a> {
    Owned(&'a mut Option<AsyncFileRead>),
    /// The caller's two pointers, each tested as a whole register; a null one is skipped.
    Guest {
        data: u64,
        bytes: u64,
    },
}

impl ReadOutput<'_> {
    /// Store both words. Each is worked out just before its own store, because a guest pointer can
    /// point into the request.
    fn write(
        &mut self,
        c: &mut Cpu,
        data: impl FnOnce(&mut Cpu) -> u32,
        bytes: impl FnOnce(&mut Cpu) -> u32,
    ) {
        match self {
            Self::Owned(read) => {
                **read = Some(AsyncFileRead {
                    data: data(c),
                    bytes: bytes(c),
                })
            }
            Self::Guest {
                data: data_out,
                bytes: bytes_out,
            } => {
                if *data_out != 0 {
                    let v = data(c);
                    wr32(c, *data_out as u32, v);
                }
                if *bytes_out != 0 {
                    let v = bytes(c);
                    wr32(c, *bytes_out as u32, v);
                }
            }
        }
    }
}

/// `int AsyncFile_GetResult(int handle, void **data, int *bytes)` (0x3df9d8): wait for a request
/// to finish, say where its data starts and how long it is, and give the request back to the
/// pool. 1 on success, -1 when the handle is unknown or the request was cancelled. A request that
/// was cancelled before the call is left to whoever cancelled it.
pub fn async_file_get_result(c: &mut Cpu, handle: u64, data: u64, bytes: u64) -> R<i32> {
    get_result(c, handle, &mut ReadOutput::Guest { data, bytes })
}

/// [`async_file_get_result`] for typed callers: the two words come back by value.
pub fn async_file_get_result_value(c: &mut Cpu, handle: u64) -> R<AsyncFileResult> {
    let mut read = None;
    let code = get_result(c, handle, &mut ReadOutput::Owned(&mut read))?;
    Ok(AsyncFileResult { code, read })
}

fn get_result(c: &mut Cpu, handle: u64, out: &mut ReadOutput<'_>) -> R<i32> {
    crate::ea_mutex::call_lock(c, ASYNC_MUTEX)?;
    // The whole answer is tested and handed on, as the game does.
    let found = call_words(c, ASYNC_FILE_FROM_HANDLE, &[handle])?;
    let request = found as u32;
    let mut cancelled = false;
    if found != 0 {
        cancelled = rd32(c, request.wrapping_add(ASYNC_CANCELLED)) != 0;
        if !cancelled {
            wr32(c, request.wrapping_add(ASYNC_WAITED), 1);
        }
    }
    crate::ea_mutex::call_unlock(c, ASYNC_MUTEX)?;
    if found == 0 || cancelled {
        return Ok(-1);
    }
    loop {
        let op = rd32(c, request.wrapping_add(ASYNC_OP));
        if op == 0 {
            break;
        }
        crate::eafile::call_adapt_wait_request(c, op)?;
    }
    let code = if rd32(c, request.wrapping_add(ASYNC_CANCELLED)) != 0 {
        out.write(c, |_| 0, |_| 0);
        -1
    } else {
        out.write(
            c,
            |c| {
                let end = rd32(c, request.wrapping_add(ASYNC_CURSOR));
                end.wrapping_sub(rd32(c, request.wrapping_add(ASYNC_BYTES)))
            },
            |c| rd32(c, request.wrapping_add(ASYNC_BYTES)),
        );
        1
    };
    call_words(c, ASYNC_FILE_FREE, &[found])?;
    Ok(code)
}

fn a_get_result(c: &mut Cpu) {
    let (handle, data, bytes) = (arg64(c, 0), arg64(c, 1), arg64(c, 2));
    finish(c, |c| {
        async_file_get_result(c, handle, data, bytes).map(|v| sx(v as u32))
    });
}

// --- Stream files. -----------------------------------------------------------------------------

/// `int StreamFile_Validate(StreamChannel* handle, StreamFile** stream, StreamChannel** channel)`
/// (0x3dfbd0): check a stream handle, which points at a channel entry whose first word is its
/// stream block. Returns 1 and stores nothing for a null handle or a block without the signature;
/// otherwise stores the channel, then the stream, and returns 0. The null test looks at all 64
/// bits of the handle.
pub fn stream_file_validate(c: &mut Cpu, handle: u64, stream_out: u32, channel_out: u32) -> u32 {
    match stream_file_validate_value(c, handle) {
        None => 1,
        Some(valid) => {
            wr32(c, channel_out, valid.channel);
            wr32(c, stream_out, valid.stream);
            0
        }
    }
}

/// What a valid stream handle answers: its stream block and its channel entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ValidStream {
    /// The stream block (`StreamFile*`, the first word of the channel entry).
    pub stream: u32,
    /// The channel entry the handle points at.
    pub channel: u32,
}

/// [`stream_file_validate`] for typed callers: the two pointers come back by value (`None` where
/// the handle is invalid), with no out-pointer scratch.
pub fn stream_file_validate_value(c: &mut Cpu, handle: u64) -> Option<ValidStream> {
    if handle == 0 {
        return None;
    }
    let channel = handle as u32;
    let stream = rd32(c, channel);
    if rd32(c, stream) != STREAM_SIGNATURE {
        return None;
    }
    Some(ValidStream { stream, channel })
}

fn a_validate(c: &mut Cpu) {
    let (handle, stream_out, channel_out) = (arg64(c, 0), arg(c, 1), arg(c, 2));
    let invalid = stream_file_validate(c, handle, stream_out, channel_out);
    set_ret(c, invalid);
    ret(c);
}

/// `bool StreamFile_RingInRange(void* start, void* end, void* pos)` (0x3dfc08): whether `pos` lies
/// in `[start, end)` of a stream's ring buffer, where a range with `end` below `start` wraps past
/// the top. The positions are compared as unsigned 64-bit values.
pub fn stream_file_ring_in_range(start: u64, end: u64, pos: u64) -> bool {
    if end < start {
        pos >= start || pos < end
    } else {
        pos >= start && pos < end
    }
}

fn a_ring_in_range(c: &mut Cpu) {
    adapt(c, e_ring_in_range)
}

fn e_ring_in_range(c: &mut Cpu, a: &Args) -> Done {
    let inside = stream_file_ring_in_range(a.d(0), a.d(1), a.d(2));
    set_ret(c, inside as u32);
    Ok(Out::VOID)
}

/// `void StreamFile_OnOpen(int, int, StreamFile* stream)` (0x3e00d8): the callback of a stream's
/// open request. Releases the request, keeps the file it opened and, when there is one, starts
/// the first read at the stream's priority. The first two arguments are not used. The stream goes
/// to the read as a whole register; the result is what the last call left in `v0`.
pub fn stream_file_on_open(c: &mut Cpu, stream: u64) -> R<u64> {
    let at = stream as u32;
    let request = c.lw(at.wrapping_add(STREAM_REQUEST));
    let file = call_words(c, EA_FILE_RELEASE_REQUEST, &[request])?;
    wr32(c, at.wrapping_add(STREAM_FILE), file as u32);
    if file == 0 {
        return Ok(file);
    }
    let priority = c.lw(at.wrapping_add(STREAM_PRIORITY));
    call_words(c, STREAM_FILE_ISSUE_READ, &[stream, priority])
}

fn a_on_open(c: &mut Cpu) {
    let stream = arg64(c, 2);
    finish(c, |c| stream_file_on_open(c, stream));
}

// --- Archive headers. --------------------------------------------------------------------------

/// What `BigFile_GetType` tells apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BigFileType {
    /// Not an archive.
    Unknown = 0,
    /// Starts with the bytes `c0 fb`.
    Compressed = 1,
    /// Starts with "BIGF".
    BigF = 2,
    /// Starts with "BIG" and another fourth byte.
    BigOther = 3,
}

/// `int BigFile_GetType(const u8* header)` (0x3e2500): the archive type the header's first bytes
/// give. The header needs no alignment.
pub fn big_file_get_type(c: &mut Cpu, header: u32) -> BigFileType {
    let mut byte = |i: u32| c.lbu(header.wrapping_add(i)) as u32;
    let first = byte(0) << 8 | byte(1);
    if first == COMPRESSED_MAGIC {
        return BigFileType::Compressed;
    }
    let magic = first << 16 | byte(2) << 8 | byte(3);
    if magic == BIGF_MAGIC {
        BigFileType::BigF
    } else if magic & 0xffff_ff00 == BIG_PREFIX {
        BigFileType::BigOther
    } else {
        BigFileType::Unknown
    }
}

fn a_get_type(c: &mut Cpu) {
    adapt(c, e_get_type)
}

fn e_get_type(c: &mut Cpu, a: &Args) -> Done {
    let header = a.w(0);
    Ok(Out::word(big_file_get_type(c, header) as u32))
}

// --- Platform read and time. -------------------------------------------------------------------

/// `int EAFile_PlatformRead(int file, void* buffer, int offset, int size)` (0x3e3350): start a read
/// on the device in the handle's top byte. A CD file goes to `EAFile_CdRead` at once, with the
/// other arguments passed on as whole registers and a fifth argument of 1, and its whole result is
/// returned. Any other file is left as the pending host read, and the result is 1.
pub fn ea_file_platform_read(
    c: &mut Cpu,
    file: u32,
    buffer: u64,
    offset: u64,
    size: u64,
) -> R<u64> {
    let number = file & FILE_MASK;
    if (file as i32) >> DEVICE_SHIFT == DEVICE_CD {
        return call_words(
            c,
            EA_FILE_CD_READ,
            &[number as u64, buffer, offset, size, 1],
        );
    }
    wr32(c, HOST_READ_PENDING, 1);
    wr32(c, HOST_READ_FILE, number);
    wr32(c, HOST_READ_BUFFER, buffer as u32);
    wr32(c, HOST_READ_OFFSET, offset as u32);
    wr32(c, HOST_READ_SIZE, size as u32);
    Ok(1)
}

/// The register adapter of [`ea_file_platform_read`]. Public because the native file reader calls
/// it for the files it does not own; it does not depend on `pc`.
pub fn platform_read_adapter(c: &mut Cpu) {
    let (file, buffer, offset, size) = (arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    finish(c, |c| ea_file_platform_read(c, file, buffer, offset, size));
}

/// `int EATimer_GetTicks(void)` (0x3e4e98): the EA timer's tick counter.
pub fn ea_timer_get_ticks(c: &mut Cpu) -> u32 {
    rd32(c, TIMER_TICKS)
}

fn a_get_ticks(c: &mut Cpu) {
    adapt(c, e_get_ticks)
}

fn e_get_ticks(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ea_timer_get_ticks(c)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fresh};

    /// This module's gate word and magic, and its private fixture range (`DATA + 0x62_8000` ..
    /// `+ 0x63_0000`).
    const BASE: u32 = DATA + 0x62_8000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x5d10_0004;
    /// The fakes' call counter, the call that unwinds, and the call that stores `MUT_VAL` at
    /// `MUT_ADDR` (a callee changing what the caller reads).
    const FAKE_N: u32 = BASE + 0x4;
    const UNWIND_AT: u32 = BASE + 0x8;
    const MUT_AT: u32 = BASE + 0xc;
    const MUT_ADDR: u32 = BASE + 0x10;
    const MUT_VAL: u32 = BASE + 0x14;
    /// What the function under test left: whole `v0`, `pc`, whole `sp`, whole `ra` (after a
    /// normal return).
    const RESULT: u32 = BASE + 0x20;
    /// The fakes' whole 64-bit answers and their journal, by call index.
    const ANSWERS: u32 = BASE + 0x80;
    const JOURNAL: u32 = BASE + 0x400;

    /// Fixture objects.
    const RECORD: u32 = BASE + 0x1000;
    const STREAM: u32 = BASE + 0x1400;
    const CHANNEL: u32 = BASE + 0x1800;
    const OUT_A: u32 = BASE + 0x1900;
    const OUT_B: u32 = BASE + 0x1910;
    const HEADER: u32 = BASE + 0x1a00;
    /// 256 request slots of 0x30 bytes.
    const SLOTS: u32 = BASE + 0x4000;

    type Fix = dyn Fn(&mut Cpu, &mut Rng, u32);
    type Probe = dyn Fn(&mut Cpu) -> Vec<Option<bool>>;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// The next digit of the seed in base `n`: independent choices from one number.
    fn digit(k: &mut u32, n: u32) -> usize {
        let d = *k % n;
        *k /= n;
        d as usize
    }

    /// A nonzero random word.
    fn nz(r: &mut Rng) -> u32 {
        r.next_u32() | 1 << (r.next_u32() % 32)
    }

    /// `v` under an upper word: its sign extension, a small positive one or one with the sign bit.
    fn wide(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 3 {
            0 => sx(v),
            1 => (r.next_u32() as u64 >> 1 | 1) << 32 | v as u64,
            _ => (r.next_u32() as u64 | 1 << 31) << 32 | v as u64,
        }
    }

    fn whole(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    // --- Fakes. --------------------------------------------------------------------------------

    /// A gated fake: counts its call; journals the argument registers its real callee reads
    /// (whole, or the low word where the callee only uses that) and the target (not `sp`: the old
    /// bodies called with their frames below it, the typed ones have none); adds
    /// `depth` to the mutex's depth word behind `a0`, as the real lock does; stores the fixture's
    /// change at the chosen call; clobbers the caller-saved registers; answers `ANSWERS[n]`; and
    /// returns, or unwinds at the chosen call. With the gate off it runs what the slot held.
    fn fake_common(c: &mut Cpu, lanes: &[(usize, bool)], depth: u32) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(FAKE_N);
        put32(c, FAKE_N, n + 1);
        assert!(n < 8, "more calls than any function here makes");
        let at = JOURNAL + 0x40 * n;
        for (i, &(r, all)) in lanes.iter().enumerate() {
            let v = c.g[r][0];
            let v = if all { v } else { v as u32 as u64 };
            c.bus.write64(at + 8 * i as u32, v);
        }
        c.bus.write32(at + 0x38, c.pc);
        if depth != 0 {
            let word = (c.g[A0][0] as u32).wrapping_add(8);
            let d = c.bus.read32(word);
            put32(c, word, d.wrapping_add(depth));
        }
        if n == c.bus.read32(MUT_AT) {
            let a = c.bus.read32(MUT_ADDR);
            let v = c.bus.read32(MUT_VAL);
            put32(c, a, v);
        }
        for (i, r) in [AT, V1, A0, A1, A2, A3, T0, T1, T2, T3]
            .into_iter()
            .enumerate()
        {
            c.g[r][0] = (0x1111 + i as u64) << 32 | (0x1000 + 0x10 * n as u64 + i as u64);
        }
        c.g[V0][0] = c.bus.read64(ANSWERS + 8 * n);
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $generated:ident, $slot:ident, $lanes:expr, $depth:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    fake_common(c, $lanes, $depth);
                }
            )*
            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::s14::$slot)), $fake);)*
                });
                put32(c, GATE, MAGIC);
            }
        };
    }

    // Every callee of the module with the registers it reads: the mutex pair uses the low word of
    // `a0`; the handle lookup compares all of it; the release keeps the low word (it spills it
    // with `sw`); the stream read hands both of its registers on whole; the CD read compares the
    // offset and the size as 64-bit values. `a1` and the constant fifth argument of the CD read
    // are journalled whole as well: both sides pass them.
    gated_fakes!(
        (
            fake_lock,
            f_003e5700__generated,
            OVERRIDE_003E5700,
            &[(A0, false)],
            1
        ),
        (
            fake_unlock,
            f_003e5760__generated,
            OVERRIDE_003E5760,
            &[(A0, false)],
            u32::MAX
        ),
        (
            fake_from_handle,
            f_003def70__generated,
            OVERRIDE_003DEF70,
            &[(A0, true)],
            0
        ),
        (
            fake_release_request,
            f_003dd310__generated,
            OVERRIDE_003DD310,
            &[(A0, false)],
            0
        ),
        (
            fake_issue_read,
            f_003e03d0__generated,
            OVERRIDE_003E03D0,
            &[(A0, true), (A1, true)],
            0
        ),
        (
            fake_cd_read,
            f_003e4648__generated,
            OVERRIDE_003E4648,
            &[(A0, true), (A1, true), (A2, true), (A3, true), (T0, true)],
            0
        ),
        (
            fake_wait_request,
            f_003dd1d8__generated,
            OVERRIDE_003DD1D8,
            &[(A0, true)],
            0
        ),
        (
            fake_async_free,
            f_003defc0__generated,
            OVERRIDE_003DEFC0,
            &[(A0, true)],
            0
        ),
    );

    // --- Harness. ------------------------------------------------------------------------------

    fn setup(c: &mut Cpu, seed: u32, entry: u32, fix: &Fix) {
        let mut r = fakes::machine(c, seed, 0x5d10_0000 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        put32(c, FAKE_N, 0);
        put32(c, UNWIND_AT, u32::MAX);
        put32(c, MUT_AT, u32::MAX);
        for n in 0..8 {
            let v = whole(&mut r);
            c.bus.write64(ANSWERS + 8 * n, v);
        }
        fix(c, &mut r, seed);
    }

    /// Run `f` and store what it left into `RESULT`, where the RAM comparison sees it.
    fn observed(c: &mut Cpu, f: fn(&mut Cpu)) {
        let ra = c.g[RA][0];
        f(c);
        // Not `sp`: the old bodies left their frames open on an unwind.
        let v0 = c.g[V0][0];
        c.bus.write64(RESULT, v0);
        c.bus.write32(RESULT + 8, c.pc);
        if c.pc == ra as u32 {
            let ra = c.g[RA][0];
            c.bus.write64(RESULT + 0x18, ra);
        }
    }

    /// The boundary comparison of a function that makes calls.
    fn calls(entry: u32, typed: fn(&mut Cpu), seeds: u32, fix: &Fix) {
        fakes::boundary(typed, seeds, &|c, seed| setup(c, seed, entry, fix));
    }

    /// The boundary comparison of a function that makes none.
    fn leaf(entry: u32, typed: fn(&mut Cpu), seeds: u32, fix: &Fix) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| setup(c, seed, entry, fix),
            fakes::kernel_map,
            &[],
        );
    }

    /// Branch coverage: every decision the probe reads off a fixture (`None`: not reached on that
    /// seed) goes both ways over the seeds.
    fn reaches(entry: u32, seeds: u32, fix: &Fix, probe: &Probe) {
        let mut seen: Vec<[u32; 2]> = Vec::new();
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed, entry, fix);
            for (i, d) in probe(&mut c).into_iter().enumerate() {
                if seen.len() <= i {
                    seen.push([0, 0]);
                }
                if let Some(taken) = d {
                    seen[i][taken as usize] += 1;
                }
            }
        }
        for (i, [no, yes]) in seen.iter().enumerate() {
            assert!(
                *no > 0 && *yes > 0,
                "decision {i}: not taken {no}, taken {yes}"
            );
        }
    }

    /// Forced unwinds: for every call index below `calls`, the fake at that index unwinds. Where
    /// a run reaches that call it stops there on both sides: no later call, `pc` the unwind
    /// address, and the same RAM outside the stack, which holds the journal, the stores made
    /// before the call and the final `v0`. Every index must be reached. In a replay the typed side
    /// runs alone, and its RAM outside the stack, its call count and `pc` are its recorded
    /// outcome.
    fn unwinds(entry: u32, typed: fn(&mut Cpu), seeds: u32, fix: &Fix, calls: u32) {
        let stack = crate::difftest::SP - 0x1000..crate::difftest::SP;
        for n in 0..calls {
            let mut reached = 0;
            for seed in 0..seeds {
                let run = |f: fn(&mut Cpu)| {
                    let mut c = fresh();
                    setup(&mut c, seed, entry, fix);
                    put32(&mut c, UNWIND_AT, n);
                    f(&mut c);
                    c
                };
                let at = format!("seed {seed} unwind at call {n}");
                use crate::difftest::vectors::{Digest, check_outcome};
                let mut b = run(typed);
                let made = b.bus.read32(FAKE_N);
                let mut d = Digest::default();
                d.ram(&b, std::slice::from_ref(&stack));
                d.u64(made as u64);
                d.u64(b.pc as u64);
                check_outcome(n * seeds + seed, &d);
                if made > n {
                    assert_eq!(made, n + 1, "{at}: typed calls after the unwind");
                    assert_eq!(b.pc, 0xdead_0000 | n << 4, "{at}: typed pc");
                    reached += 1;
                }
            }
            assert!(reached > 0, "call {n} never reached");
        }
    }

    /// One seed in six unwinds at one of the first `calls` calls.
    fn maybe_unwind(c: &mut Cpu, r: &mut Rng, calls: u32) {
        if r.next_u32() % 6 == 0 {
            let n = r.next_u32() % calls;
            put32(c, UNWIND_AT, n);
        }
    }

    /// The run gets past its first `n` calls.
    fn passes(c: &mut Cpu, n: u32) -> bool {
        c.bus.read32(UNWIND_AT) >= n
    }

    // --- Async files. --------------------------------------------------------------------------

    /// Digits: the handle (one below, at and above the first serial; a plain one; a low word with
    /// the sign bit under its sign extension, which the serial test rejects, and under a zero
    /// upper word, which only the whole compare rejects; plain and too-small low words under a
    /// positive upper word; a plain one under a negative upper word), the slot count (at the
    /// index, one above, one below, the full pool, negative, huge), the slot's handle (equal, low
    /// bit or sign bit different) and the pool's address (plain, or with the sign bit, so the
    /// result is sign-extended). Every other word of the pool holds the handle's low word, so a
    /// lookup in the wrong place finds a match.
    fn from_handle_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mut k = seed;
        let low = r.next_u32() & 0x7fff_ffff | 0x100;
        let up = (r.next_u32() as u64 >> 1 | 1) << 32;
        let handle = match digit(&mut k, 10) {
            0 => 0x100,
            1 => 0xff,
            2 => 0x101,
            3 | 4 => low as u64,
            5 => sx(low | 0x8000_0000),
            6 => (low | 0x8000_0000) as u64,
            7 => up | low as u64,
            8 => up | (low & 0xff) as u64,
            _ => (up | 1 << 63) | low as u64,
        };
        let index = handle as u32 & 0xff;
        let count = match digit(&mut k, 6) {
            0 => index,
            1 => index + 1,
            2 => index.wrapping_sub(1),
            3 => 0x100,
            4 => 0x8000_0000 | r.next_u32(),
            _ => 0x7fff_ffff,
        };
        let id = handle as u32 ^ [0, 1, 0x8000_0000][digit(&mut k, 3)];
        let slots = SLOTS | [0, 0x8000_0000][digit(&mut k, 2)];
        for i in 0..0x100 * 0x30 / 4 {
            put32(c, SLOTS + 4 * i, handle as u32);
        }
        put32(c, SLOTS + 0x30 * index, id);
        put32(c, 0x0051_9bf0, count);
        put32(c, 0x0045_0c34, slots);
        c.g[A0][0] = handle;
    }

    fn from_handle_decisions(c: &mut Cpu) -> Vec<Option<bool>> {
        let handle = c.g[A0][0];
        let small = (handle as i64) < 0x100;
        let index = handle as u32 & 0xff;
        let inside = (index as i32) < c.bus.read32(0x0051_9bf0) as i32;
        let id = c.bus.read32(SLOTS + 0x30 * index);
        let looked = !small && inside;
        vec![
            Some(small),
            (!small).then_some(inside),
            looked.then_some(sx(id) == handle),
            // The low words agree and only the upper ones differ.
            looked.then_some(id == handle as u32 && sx(id) != handle),
        ]
    }

    #[test]
    fn async_file_from_handle_boundary() {
        leaf(
            0x003d_ef70,
            |c| observed(c, a_from_handle),
            720,
            &from_handle_fix,
        );
        reaches(0x003d_ef70, 720, &from_handle_fix, &from_handle_decisions);
    }

    /// Calls: 0 lock, 1 lookup, 2 unlock. Digits: the lookup's answer (none, a record, a record
    /// under a stray upper word, an upper word alone, which counts as found, and a record address
    /// with the sign bit), the record's operation (0, 1, -1, the sign bit alone, a high bit
    /// alone) and which call, if any, flips the operation between zero and nonzero. Without a
    /// record, the word a dropped null test would read holds the operation too.
    fn is_done_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mut k = seed;
        for i in 0..0x30 / 4 {
            let v = nz(r);
            put32(c, RECORD + 4 * i, v);
        }
        let up = (nz(r) as u64) << 32;
        let answer = match digit(&mut k, 5) {
            0 => 0,
            1 => RECORD as u64,
            2 => up | RECORD as u64,
            3 => up,
            _ => sx(RECORD | 0x8000_0000),
        };
        c.bus.write64(ANSWERS + 8, answer);
        let op_at = answer as u32 + 0x1c;
        let op = [0, 1, u32::MAX, 0x8000_0000, 0x0001_0000][digit(&mut k, 5)];
        put32(c, op_at, op);
        let mutate = digit(&mut k, 4) as u32;
        if mutate < 3 {
            put32(c, MUT_AT, mutate);
            put32(c, MUT_ADDR, op_at);
            put32(c, MUT_VAL, if op == 0 { 5 } else { 0 });
        }
        maybe_unwind(c, r, 3);
        let handle = r.next_u32();
        c.g[A0][0] = wide(r, handle);
    }

    fn is_done_decisions(c: &mut Cpu) -> Vec<Option<bool>> {
        let answer = c.bus.read64(ANSWERS + 8);
        let changed = c.bus.read32(MUT_AT);
        let op = c.bus.read32((answer as u32).wrapping_add(0x1c));
        let op = if changed < 2 {
            c.bus.read32(MUT_VAL)
        } else {
            op
        };
        let looked = passes(c, 2);
        vec![
            looked.then_some(answer == 0),
            (looked && answer != 0).then_some(op == 0),
            (looked && answer != 0).then_some(changed == 2),
        ]
    }

    #[test]
    fn async_file_is_done_boundary() {
        let typed: fn(&mut Cpu) = |c| observed(c, a_is_done);
        calls(0x003d_f980, typed, 400, &is_done_fix);
        reaches(0x003d_f980, 400, &is_done_fix, &is_done_decisions);
        unwinds(0x003d_f980, typed, 50, &is_done_fix, 3);
    }

    /// Calls: 0 lock, 1 lookup, 2 unlock, then none to two waits, then the free. Digits: the
    /// waits (none, none with the request cancelled at the unlock, one, two; the last wait clears
    /// the operation), the lookup's answer (none, a record, one under a stray upper word, an
    /// upper word alone, one with the sign bit), whether the request was already cancelled, the
    /// data pointer (set, null, set under a stray upper word, on the record's own byte count) and
    /// the size pointer (set, null, an upper word alone, on the record's cursor).
    fn get_result_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mut k = seed;
        for i in 0..0x30 / 4 {
            let v = nz(r);
            put32(c, RECORD + 4 * i, v);
        }
        let waits = digit(&mut k, 4) as u32;
        let up = (nz(r) as u64) << 32;
        let answer = match digit(&mut k, 5) {
            0 => 0,
            1 => RECORD as u64,
            2 => up | RECORD as u64,
            3 => up,
            _ => sx(RECORD | 0x8000_0000),
        };
        c.bus.write64(ANSWERS + 8, answer);
        let request = answer as u32;
        let cancelled = digit(&mut k, 3) == 2;
        put32(c, request + 0x10, if cancelled { nz(r) } else { 0 });
        put32(c, request + 0x1c, if waits < 2 { 0 } else { nz(r) });
        let (at, field, v) = match waits {
            0 => (u32::MAX, 0, 0),
            1 => (2, 0x10, nz(r)),
            _ => (waits + 1, 0x1c, 0),
        };
        put32(c, MUT_AT, at);
        put32(c, MUT_ADDR, request + field);
        put32(c, MUT_VAL, v);
        for out in [OUT_A, OUT_B] {
            let v = nz(r);
            put32(c, out, v);
        }
        let handle = r.next_u32();
        c.g[A0][0] = wide(r, handle);
        c.g[A1][0] = [OUT_A as u64, 0, up | OUT_A as u64, request as u64 + 8][digit(&mut k, 4)];
        c.g[A2][0] = [OUT_B as u64, 0, up, request as u64 + 0x2c][digit(&mut k, 4)];
    }

    const GET_RESULT_SEEDS: u32 = 4 * 5 * 3 * 4 * 4;

    fn get_result_decisions(c: &mut Cpu) -> Vec<Option<bool>> {
        let answer = c.bus.read64(ANSWERS + 8);
        let request = answer as u32;
        let found = answer != 0;
        let live = found && c.bus.read32(request + 0x10) == 0;
        let waits = c.bus.read32(request + 0x1c) != 0;
        let cancelled = c.bus.read32(MUT_AT) == 2;
        vec![
            Some(found),
            found.then_some(live),
            live.then_some(waits),
            live.then_some(cancelled),
            live.then_some(c.g[A1][0] == 0),
            live.then_some(c.g[A2][0] == 0),
            (live && !cancelled).then_some(c.g[A1][0] as u32 == request + 8),
        ]
    }

    #[test]
    fn async_file_get_result_boundary() {
        let typed: fn(&mut Cpu) = |c| observed(c, a_get_result);
        calls(0x003d_f9d8, typed, GET_RESULT_SEEDS, &get_result_fix);
        reaches(
            0x003d_f9d8,
            GET_RESULT_SEEDS,
            &get_result_fix,
            &get_result_decisions,
        );
        unwinds(0x003d_f9d8, typed, 120, &get_result_fix, 6);
    }

    /// The value form against the pointer form, whose two words start out nonzero: the same
    /// calls, code and words, and `None` exactly where the pointer form leaves both alone.
    #[test]
    fn async_file_get_result_value_matches_pointer() {
        fn owned(c: &mut Cpu) {
            let handle = arg64(c, 0);
            let result = async_file_get_result_value(c, handle).unwrap();
            if let Some(read) = result.read {
                put32(c, OUT_A, read.data);
                put32(c, OUT_B, read.bytes);
            }
            put32(c, RESULT, result.code as u32);
        }
        calls(0x003d_f9d8, owned, 4 * 5 * 3, &|c, r, seed| {
            fakes::may_not_return();
            get_result_fix(c, r, seed)
        });
    }

    // --- Stream files. -------------------------------------------------------------------------

    /// Digits: the handle (null; a channel; a channel under a stray upper word; an upper word
    /// alone, which is not null and points at address 0), the block's first word (the signature,
    /// one above, one below, a bit of each half and the sign bit different), and both output
    /// pointers (two separate words, the channel entry itself, the stream block itself). The null
    /// handle's address holds a valid block, so a dropped null test shows.
    fn validate_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mut k = seed;
        let up = (nz(r) as u64) << 32;
        let handle = [0, CHANNEL as u64, up | CHANNEL as u64, up][digit(&mut k, 4)];
        let sign = 0x4d52_5453u32;
        let magic = [
            sign,
            sign + 1,
            sign - 1,
            sign ^ 0x0001_0000,
            sign ^ 0x0000_0100,
            sign ^ 0x8000_0000,
        ][digit(&mut k, 6)];
        for a in [OUT_A, OUT_B, CHANNEL, STREAM + 4] {
            let v = nz(r);
            put32(c, a, v);
        }
        let channel = handle as u32;
        put32(c, channel, STREAM);
        put32(c, STREAM, magic);
        let places = [OUT_A, OUT_B, channel, STREAM];
        let stream_out = places[digit(&mut k, 4)];
        let channel_out = places[digit(&mut k, 4)];
        c.g[A0][0] = handle;
        c.g[A1][0] = wide(r, stream_out);
        c.g[A2][0] = wide(r, channel_out);
    }

    fn validate_decisions(c: &mut Cpu) -> Vec<Option<bool>> {
        let (handle, a1, a2) = (c.g[A0][0], c.g[A1][0] as u32, c.g[A2][0] as u32);
        let valid = c.bus.read32(STREAM) == 0x4d52_5453;
        let stores = handle != 0 && valid;
        vec![
            Some(handle == 0),
            (handle != 0).then_some(valid),
            stores.then_some(a1 == a2),
            stores.then_some(a1 == handle as u32),
            stores.then_some(a2 == handle as u32),
            stores.then_some(a1 == STREAM),
            stores.then_some(a2 == STREAM),
        ]
    }

    #[test]
    fn stream_file_validate_boundary() {
        leaf(0x003d_fbd0, |c| observed(c, a_validate), 768, &validate_fix);
        reaches(0x003d_fbd0, 768, &validate_fix, &validate_decisions);
    }

    /// Every triple of six positions: a word, its neighbours, the word and its lower neighbour
    /// under an upper word of 1, and one under the sign bits. So each compare meets equal, one
    /// below and one above, pairs that only differ in the upper word, and a pair that a signed
    /// compare orders the other way.
    fn ring_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let x = (r.next_u32() & 0x00ff_fff0 | 0x10) as u64;
        let at = [
            x - 1,
            x,
            x + 1,
            1 << 32 | x,
            1 << 32 | (x - 1),
            0xffff_ffff_8000_0000 | x,
        ];
        let mut k = seed;
        for reg in [A0, A1, A2] {
            c.g[reg][0] = at[digit(&mut k, 6)];
        }
    }

    fn ring_decisions(c: &mut Cpu) -> Vec<Option<bool>> {
        let (start, end, pos) = (c.g[A0][0], c.g[A1][0], c.g[A2][0]);
        let wrapped = end < start;
        vec![
            Some(wrapped),
            wrapped.then_some(pos < start),
            (wrapped && pos < start).then_some(pos < end),
            (!wrapped).then_some(pos < start),
            (!wrapped && pos >= start).then_some(pos < end),
        ]
    }

    #[test]
    fn stream_file_ring_in_range_boundary() {
        leaf(
            0x003d_fc08,
            |c| observed(c, a_ring_in_range),
            216,
            &ring_fix,
        );
        reaches(0x003d_fc08, 216, &ring_fix, &ring_decisions);
    }

    /// Calls: 0 release, 1 read. Digits: the release's answer (0, a plain handle, one with the
    /// sign bit, an upper word alone, which counts as a file, one under a stray upper word) and
    /// the callee's change (the priority or the request during the release, the kept file during
    /// the read, none). The stream has a stray upper word two times in three; the first two
    /// arguments and `a3` hold random registers.
    fn on_open_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mut k = seed;
        for i in 0..0x180 / 4 {
            let v = nz(r);
            put32(c, STREAM + 4 * i, v);
        }
        let up = (nz(r) as u64) << 32;
        let low = r.next_u32() & 0x7fff_ffff | 1;
        let answer = match digit(&mut k, 5) {
            0 => 0,
            1 => low as u64,
            2 => sx(low | 0x8000_0000),
            3 => up,
            _ => up | low as u64,
        };
        c.bus.write64(ANSWERS, answer);
        let change = [None, Some((0, 0x40)), Some((0, 0x174)), Some((1, 0x16c))];
        if let Some((at, field)) = change[digit(&mut k, 4)] {
            put32(c, MUT_AT, at);
            put32(c, MUT_ADDR, STREAM + field);
            let v = nz(r);
            put32(c, MUT_VAL, v);
        }
        maybe_unwind(c, r, 2);
        c.g[A2][0] = wide(r, STREAM);
    }

    fn on_open_decisions(c: &mut Cpu) -> Vec<Option<bool>> {
        let released = passes(c, 1);
        let answer = c.bus.read64(ANSWERS);
        let changes = c.bus.read32(MUT_ADDR);
        vec![
            released.then_some(answer == 0),
            (released && answer != 0).then_some(answer as u32 == 0),
            (released && answer != 0).then_some(changes == STREAM + 0x40),
        ]
    }

    #[test]
    fn stream_file_on_open_boundary() {
        let typed: fn(&mut Cpu) = |c| observed(c, a_on_open);
        calls(0x003e_00d8, typed, 400, &on_open_fix);
        reaches(0x003e_00d8, 400, &on_open_fix, &on_open_decisions);
        unwinds(0x003e_00d8, typed, 50, &on_open_fix, 2);
    }

    // --- Archive headers. ----------------------------------------------------------------------

    /// Digits: the header (each magic, each of its bytes one off in both directions, the bytes
    /// swapped, one with the sign bit) and the pointer's low bits. The bytes around the header are
    /// random.
    fn get_type_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let (x, y) = (r.next_u32() as u8, r.next_u32() as u8);
        let headers = [
            [0xc0, 0xfb, x, y],
            [0xc0, 0xfa, x, y],
            [0xc0, 0xfc, x, y],
            [0xbf, 0xfb, x, y],
            [0xc1, 0xfb, x, y],
            [0xfb, 0xc0, x, y],
            *b"BIGF",
            *b"BIGE",
            *b"BIGG",
            *b"BIG\0",
            *b"BIG\xff",
            *b"BIFF",
            *b"BIHF",
            *b"BHGF",
            *b"BJGF",
            *b"AIGF",
            *b"CIGF",
            *b"FGIB",
            [0xc2, 0x49, 0x47, 0x46],
            [x, y, 0x47, 0x46],
        ];
        let mut k = seed;
        let header = headers[digit(&mut k, headers.len() as u32)];
        let at = HEADER + 4 + digit(&mut k, 4) as u32;
        for i in 0..4 {
            let v = r.next_u32();
            put32(c, HEADER + 4 * i, v);
        }
        for (i, b) in header.into_iter().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        c.g[A0][0] = wide(r, at);
    }

    fn get_type_decisions(c: &mut Cpu) -> Vec<Option<bool>> {
        let at = c.g[A0][0] as u32;
        let b: Vec<u8> = (0..4).map(|i| c.bus.read8(at + i)).collect();
        let packed = b[..2] == [0xc0, 0xfb];
        let bigf = b[..] == *b"BIGF";
        vec![
            Some(packed),
            (!packed).then_some(bigf),
            (!packed && !bigf).then_some(b[..3] == *b"BIG"),
            Some(at % 4 != 0),
        ]
    }

    #[test]
    fn big_file_get_type_boundary() {
        leaf(0x003e_2500, |c| observed(c, a_get_type), 240, &get_type_fix);
        reaches(0x003e_2500, 240, &get_type_fix, &get_type_decisions);
    }

    // --- Platform read and time. ---------------------------------------------------------------

    /// Call: 0 the CD read. Digits: the device byte (1, its neighbours, 1 with another bit set,
    /// the sign bit) and the file number (random, all ones, its top bit set, 0). Every argument
    /// has a sign-extended, a positive or a negative upper word. The pending host read and the
    /// words around it start random.
    fn platform_read_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let mut k = seed;
        let device = [1, 0, 1, 2, 0x81, 1, 0xff, 0x11][digit(&mut k, 8)];
        let any = r.next_u32() & 0x00ff_ffff;
        let number = [any, 0x00ff_ffff, any | 0x0080_0000, 0][digit(&mut k, 4)];
        for i in 0..7 {
            let v = nz(r) | 2;
            put32(c, 0x0051_9c1c + 4 * i, v);
        }
        c.g[A0][0] = wide(r, device << 24 | number);
        for reg in [A1, A2, A3] {
            let v = nz(r);
            c.g[reg][0] = wide(r, v);
        }
        maybe_unwind(c, r, 1);
    }

    fn platform_read_decisions(c: &mut Cpu) -> Vec<Option<bool>> {
        let file = c.g[A0][0] as u32;
        let cd = file >> 24 == 1;
        let returns = passes(c, 1);
        vec![Some(cd), cd.then_some(returns)]
    }

    #[test]
    fn ea_file_platform_read_boundary() {
        let typed: fn(&mut Cpu) = |c| observed(c, platform_read_adapter);
        calls(0x003e_3350, typed, 400, &platform_read_fix);
        reaches(
            0x003e_3350,
            400,
            &platform_read_fix,
            &platform_read_decisions,
        );
        unwinds(0x003e_3350, typed, 64, &platform_read_fix, 1);
    }

    /// The adapter as a plain function, the way another reader falls back to it: `pc` is somewhere
    /// else. Both paths return to `ra` with `sp` and `ra` as they were.
    #[test]
    fn platform_read_adapter_as_a_plain_function() {
        const ELSEWHERE: u32 = 0x0012_0000;
        for cd in [false, true] {
            let mut c = fresh();
            setup(&mut c, 3, ELSEWHERE, &|_, _, _| {});
            let (sp, ra) = (c.g[SP][0], c.g[RA][0]);
            let answer = 0x1234_5678_9abc_def0;
            c.bus.write64(ANSWERS, answer);
            for i in 0..5 {
                put32(&mut c, 0x0051_9c20 + 4 * i, 0x7777);
            }
            let args = [0x5_0000_0001, 0x8000_0006_0000_0002, 0x7_8000_0003];
            c.g[A0][0] = if cd { 0x0189_abcd } else { 0x0289_abcd };
            for (reg, v) in [A1, A2, A3].into_iter().zip(args) {
                c.g[reg][0] = v;
            }
            platform_read_adapter(&mut c);
            assert_eq!(c.pc, ra as u32, "cd {cd}: pc");
            assert_eq!(c.g[RA][0], ra, "cd {cd}: ra");
            assert_eq!(c.g[SP][0], sp, "cd {cd}: sp");
            let calls = c.bus.read32(FAKE_N);
            let record: Vec<u32> = (0..5).map(|i| c.bus.read32(0x0051_9c20 + 4 * i)).collect();
            if cd {
                assert_eq!(calls, 1);
                assert_eq!(c.g[V0][0], answer);
                assert_eq!(record, [0x7777; 5]);
                let passed: Vec<u64> = (0..5).map(|i| c.bus.read64(JOURNAL + 8 * i)).collect();
                assert_eq!(passed, [0x0089_abcd, args[0], args[1], args[2], 1]);
                assert_eq!(c.bus.read32(JOURNAL + 0x38), 0x003e_4648);
            } else {
                assert_eq!(calls, 0);
                assert_eq!(c.g[V0][0], 1);
                assert_eq!(record, [1, 0x0089_abcd, 1, 2, 0x8000_0003]);
            }
        }
    }

    /// Counter values with and without the sign bit, between two other random words.
    fn get_ticks_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        for a in [0x0045_0dc8, 0x0045_0dcc, 0x0045_0dd0] {
            let v = r.next_u32();
            put32(c, a, v & 0x7fff_ffff | (seed % 2) << 31);
        }
    }

    fn get_ticks_decisions(c: &mut Cpu) -> Vec<Option<bool>> {
        vec![Some((c.bus.read32(0x0045_0dcc) as i32) < 0)]
    }

    #[test]
    fn ea_timer_get_ticks_boundary() {
        leaf(
            0x003e_4e98,
            |c| observed(c, a_get_ticks),
            32,
            &get_ticks_fix,
        );
        reaches(0x003e_4e98, 32, &get_ticks_fix, &get_ticks_decisions);
    }
}
