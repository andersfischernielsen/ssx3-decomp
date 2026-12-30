//! `lobbyutil_6` (dirtysock): the network timer/sleep/idle callbacks, the clock, the two lobby
//! allocators and the case-insensitive lobby string compare, native (cluster n21, list
//! `list-n21-dirtysock-lobbyutil-6`).
//!
//! Installed here (`TYPED`):
//! - `NetTick_Wrapper` (0x003f4198) and `NetTick_Wrapper2` (0x003f4330): forward to `NetTick`.
//! - `NetConnSleep` (0x003f41b8): busy-wait on the network clock, a plain loop with the deadline
//!   in Rust; a due event is delivered in place at the old loop head `0x003f41e0`.
//! - `NetConnIdle` (0x003f42a0): throttle on the network clock, process RPC replies and run the
//!   16-entry idle callback table at `0x0051f030`.
//! - `NetConn_ReturnTrue` (0x003f43d0): variadic leaf returning 1 (its argument spills were
//!   private frame writes and are not reproduced).
//! - `NetTick` (0x003f4de8): read the DirtyRpc count/epoch consistently and return the
//!   millisecond clock (`(epoch + (Count - count)) / 0x48000`, sign-extended low word). Native
//!   code charges no cycles; the old prologue/loop charged 15 cycles before its `mfc0 Count`, so
//!   the latched Count is `cycles + 15` (plus 11/15 per retry iteration, matching the old loop
//!   charges).
//! - `Lobby_MemAlloc` (0x002591e8) / `Lobby_MemFree` (0x00259210): the lobby heap wrappers.
//! - `Lobby_HashStrCmpNoCase` (0x003eeab8): case-insensitive compare through the fold table at
//!   `0x00496a58`.
//!
//! - `NetConnStartup` (0x003f3b18), `NetConnQuery` (0x003f3bc8), `NetConnConnect` (0x003f3c50),
//!   `NetConnStatus` (0x003f3cc0), `NetConnMAC` (0x003f3f78) and `NetConnDisconnect` (0x003f40b8):
//!   requests to the connection module on the I/O processor.
//! - `ds_timetosecs` (0x003eb090): the seconds of a date, by bisection.
//!
//! - `NetConnShutdown` (0x003f4118): `NetConnDisconnect` called by address, then the
//!   `netw.dest` request, then the open flag cleared.
//!
//! The requests lend their record and answer (`Request`); `NetConnMAC` lends the 16 bytes that
//! `NetConnStatus` fills (`scratch::lend`).
//!
//! Floats: none (the variadic leaf only spills and discards its FP argument registers). Not
//! reproduced on purpose: cycle charges, stack frames and register saves (`NetConnSleep`'s deadline
//! in `s0` included), stale argument
//! registers for callees that do not read them, and `NetConn_ReturnTrue`'s dead variadic spills.
//! Kernel services: none.

use crate::abi::{arg, arg64};
use crate::buddyapi_4::{Request, answer_at};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::tags::write_text;
use crate::tags_2::poll;
use crate::tags_4::seconds_to_calendar;
use crate::tagsunk_2::call_wide;
use crate::waits::advance_to_event;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DIRTY_RPC_PROCESS_REPLIES: u32 = 0x003f_4a78;
const NET_TICK: u32 = 0x003f_4de8;
const NET_CONN_STATUS: u32 = 0x003f_3cc0;
const NET_CONN_DISCONNECT: u32 = 0x003f_40b8;
const DIRTY_RPC_IS_STARTED: u32 = 0x003f_5470;
const DIRTY_RPC_STARTUP: u32 = 0x003f_5000;
const DIRTY_RPC_INIT_IOP: u32 = 0x003f_4d68;
const UDIVDI3: u32 = 0x0041_1538;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_FREE: u32 = 0x0031_7e98;

// --- Guest state and offsets. ------------------------------------------------------------------

/// The DirtyRpc state block (`0x0051f0c0`) and the network timer fields.
const DIRTY_RPC_STATE: u32 = 0x0051_f0c0;
const NET_TICK_COUNT: u32 = 0x4df8;
const NET_TICK_EPOCH: u32 = 0x4e00;
/// Cycles the old `NetTick` body charged before its `mfc0 Count` (4 prologue + 11 loop top).
const NET_TICK_COUNT_SKEW: u64 = 15;
/// The old loop's back-edge head (`NetTick` retries there) and the retry charge.
const NET_TICK_RETRY_HEAD: u32 = 0x003f_4df8;
const NET_TICK_COUNT_RETRY_SKEW: u64 = 11;
const NET_TICK_EPOCH_RETRY_SKEW: u64 = 15;
/// Milliseconds in one EE Count tick divider: `0x48000` cycles per millisecond.
const NET_TICK_MILLISECOND_CYCLES: u64 = 0x48000;

/// gp-relative connection state: open flag, connection handle, next idle deadline.
const NET_CONN_OPEN_GP: u32 = 0x1ab0;
const NET_CONN_HANDLE_GP: u32 = 0x1ab4;
const NET_CONN_NEXT_IDLE_GP: u32 = 0x1abc;

/// The connection module, and what its requests have in common: the flag for an answer in the
/// caller's memory and the length for a text.
const NET_CONN: &[u8; 4] = b"netw";
const ANSWERS_TO: u64 = 5;
const TEXT: u64 = u64::MAX;

/// The text of the adapter's address, empty until it is known.
const NET_CONN_MAC_TEXT: u32 = 0x0045_12e8;

const NET_CONN_STATUS_HEAD: u32 = 0x003f_3dc0;
const DS_TIMETOSECS_HEAD: u32 = 0x003e_b0c0;

/// The 16-entry idle callback table (`0x00520000 - 0xfd0`), 8 bytes per entry.
const NET_CONN_IDLE_CALLBACKS: u32 = 0x0051_f030;
const NET_CONN_IDLE_CALLBACK_COUNT: u32 = 16;
const NET_CONN_IDLE_HEAD: u32 = 0x003f_42f0;

/// `NetConnSleep`'s entry, old loop head (where a due event is delivered) and extent.
const NET_CONN_SLEEP_ENTRY: u32 = 0x003f_41b8;
const NET_CONN_SLEEP_HEAD: u32 = 0x003f_41e0;
const NET_CONN_SLEEP_END: u32 = 0x003f_420c;
const NET_CONN_DELAY_MS: u64 = 5;

/// The lobby heap allocator tag and flags passed to `operator new`.
const LOBBY_ALLOC_TAG: u32 = 0x004a_2f28;
const LOBBY_ALLOC_HEAP: u64 = 0x2000_0000;

/// The lobby string fold table (byte -> folded byte; 1 means skip, 0 terminates).
const HASH_STR_FOLD_TABLE: u32 = 0x0049_6a58;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call a guest function with whole 64-bit register arguments `a0`..`a3`, `t0`..`t3` (unlisted
/// lanes zero), returning the whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// The connection module's handle.
fn handle(c: &mut Cpu) -> u64 {
    c.lw((c.g[GP][0] as u32).wrapping_add(NET_CONN_HANDLE_GP))
}

// --- NetTick wrappers. -------------------------------------------------------------------------

/// `void NetTick_Wrapper(void)` (0x3f4198): forward the timer callback to `NetTick` and return
/// its whole `v0`.
pub fn net_tick_wrapper(c: &mut Cpu) -> R<u64> {
    call_full(c, NET_TICK, [0; 8])
}

/// `void NetTick_Wrapper2(void)` (0x3f4330): the second timer callback, same forward.
pub fn net_tick_wrapper2(c: &mut Cpu) -> R<u64> {
    call_full(c, NET_TICK, [0; 8])
}

// --- NetConnSleep. -----------------------------------------------------------------------------

/// `void NetConnSleep(int ms)` (0x3f41b8): busy-wait until the network millisecond clock reaches
/// the deadline `NetTick() + ms` (`ms` 5 when zero; nothing when negative). Each later round
/// calls `NetTick` twice and compares the second (unsigned, whole 64 bits); `v0` is left as the
/// last comparison. A due event is delivered in place at the old loop head `0x3f41e0`.
pub fn net_conn_sleep(c: &mut Cpu, delay: u64) -> R<()> {
    let delay = if delay != 0 { delay } else { NET_CONN_DELAY_MS };
    if (delay as i64) <= 0 {
        return Ok(());
    }
    let tick = call_full(c, NET_TICK, [0; 8])?;
    let deadline = sx((tick as u32).wrapping_add(delay as u32));
    let mut first = true;
    loop {
        if !first {
            let _ = call_full(c, NET_TICK, [0; 8])?;
        }
        let tick = call_full(c, NET_TICK, [0; 8])?;
        let less = tick < deadline;
        c.g[V0][0] = less as u64;
        if !less {
            return Ok(());
        }
        if event_due(c) {
            deliver_event_here(c, NET_CONN_SLEEP_HEAD);
        }
        // The old loop's charges moved the clock it polls.
        advance_to_event(c);
        first = false;
    }
}

// --- NetConnIdle. ------------------------------------------------------------------------------

/// `void NetConnIdle(void)` (0x3f42a0): when open and the idle deadline has passed (unsigned
/// 64-bit `NetTick() < next_idle` check), update the deadline to `NetTick() + 5`; process the
/// RPC replies; then walk the 16 idle callbacks, calling each non-null entry with its argument
/// and the current `NetTick()` result.
pub fn net_conn_idle(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(NET_CONN_OPEN_GP)) != 0 {
        let tick = call_full(c, NET_TICK, [0; 8])?;
        let next = c.lw(gp.wrapping_add(NET_CONN_NEXT_IDLE_GP));
        let throttle = tick < next;
        c.g[V0][0] = throttle as u64;
        if throttle {
            return Ok(());
        }
        let tick2 = call_full(c, NET_TICK, [0; 8])?;
        let stored = sx((tick2 as u32).wrapping_add(5));
        c.g[V0][0] = stored;
        c.sw(gp.wrapping_add(NET_CONN_NEXT_IDLE_GP), stored);
    }
    let _ = call_full(c, DIRTY_RPC_PROCESS_REPLIES, [0; 8])?;
    let mut s0: u32 = NET_CONN_IDLE_CALLBACKS;
    let mut s1: u64 = (NET_CONN_IDLE_CALLBACK_COUNT - 1) as u64;
    loop {
        let ptr = c.lw(s0);
        c.g[V0][0] = ptr;
        let active = ptr != 0;
        s1 = sx((s1 as u32).wrapping_sub(1));
        if active {
            let tick = call_full(c, NET_TICK, [0; 8])?;
            let target = c.lw(s0) as u32;
            let argument = c.lw(s0.wrapping_add(4));
            let _ = call_full(c, target, [argument, tick, 0, 0, 0, 0, 0, 0])?;
        }
        let more = (s1 as i64) >= 0;
        s0 = sx(s0.wrapping_add(8)) as u32;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, NET_CONN_IDLE_HEAD);
        }
    }
    Ok(())
}

// --- NetConn_ReturnTrue. -----------------------------------------------------------------------

/// `int NetConn_ReturnTrue(...)` (0x3f43d0): always returns 1.
pub fn net_conn_return_true() -> u64 {
    1
}

// --- NetTick. ----------------------------------------------------------------------------------

/// `int NetTick(void)` (0x3f4de8): read the DirtyRpc count and 64-bit epoch consistently, then
/// return `(epoch + (Count - count)) / 0x48000` with the low word sign-extended. The Count is
/// read after the old body's 15-cycle prologue/loop charge (`cycles + 15`; retry rounds add the
/// old 11/15-cycle loop charges).
pub fn net_tick(c: &mut Cpu) -> R<u64> {
    let mut skew = NET_TICK_COUNT_SKEW;
    loop {
        let count_sample = c.lw(DIRTY_RPC_STATE.wrapping_add(NET_TICK_COUNT));
        let epoch_sample = c.ld(DIRTY_RPC_STATE.wrapping_add(NET_TICK_EPOCH));
        let sample = c.now().cycles().wrapping_add(skew) as u32;
        let reload_count = c.lw(DIRTY_RPC_STATE.wrapping_add(NET_TICK_COUNT));
        if count_sample != reload_count {
            if event_due(c) {
                deliver_event_here(c, NET_TICK_RETRY_HEAD);
            }
            skew = skew.wrapping_add(NET_TICK_COUNT_RETRY_SKEW);
            continue;
        }
        let reload_epoch = c.ld(DIRTY_RPC_STATE.wrapping_add(NET_TICK_EPOCH));
        if epoch_sample != reload_epoch {
            if event_due(c) {
                deliver_event_here(c, NET_TICK_RETRY_HEAD);
            }
            skew = skew.wrapping_add(NET_TICK_EPOCH_RETRY_SKEW);
            continue;
        }
        let diff = sample.wrapping_sub(count_sample as u32);
        let elapsed = epoch_sample.wrapping_add(u64::from(diff));
        let divided = call_full(
            c,
            UDIVDI3,
            [elapsed, NET_TICK_MILLISECOND_CYCLES, 0, 0, 0, 0, 0, 0],
        )?;
        return Ok(sx(divided as u32));
    }
}

// --- Lobby_MemAlloc / Lobby_MemFree. -----------------------------------------------------------

/// `void* Lobby_MemAlloc(unsigned int size)` (0x2591e8): allocate `size` bytes from the lobby
/// heap (`operator new` with tag `0x004a2f28`, heap `0x20000000`, flags 0); returns the callee's
/// whole `v0`.
pub fn lobby_mem_alloc(c: &mut Cpu, size: u64) -> R<u64> {
    call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            size,
            LOBBY_ALLOC_TAG as u64,
            LOBBY_ALLOC_HEAP,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

/// `void Lobby_MemFree(void* ptr)` (0x259210): release a lobby-heap block, ignoring null. Leaves
/// `v0` as the callee's whole answer for a non-null block and untouched for null.
pub fn lobby_mem_free(c: &mut Cpu, ptr: u64) -> R<()> {
    if ptr != 0 {
        let _ = call_full(c, EA_MEM_FREE, [ptr, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- Lobby_HashStrCmpNoCase. -------------------------------------------------------------------

/// `int Lobby_HashStrCmpNoCase(const char* a, const char* b)` (0x3eeab8): compare two lobby
/// strings through the fold table at `0x00496a58`, skipping bytes that fold to 1 and returning
/// the sign-extended difference of the first differing folded bytes (0 when both terminate
/// together).
pub fn lobby_hash_str_cmp_no_case(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let table = HASH_STR_FOLD_TABLE;
    let mut pa = a;
    let mut pb = b;
    'outer: loop {
        let mut va = c.lbu(pa) as u32;
        'fold_a: loop {
            let fa = c.lbu(table.wrapping_add(va)) as u32;
            pa = pa.wrapping_add(1);
            if fa == 1 {
                if event_due(c) {
                    deliver_event_here(c, 0x003e_eac8);
                }
                continue 'outer;
            }
            'fold_b: loop {
                let raw_b = c.lbu(pb) as u32;
                let fb = c.lbu(table.wrapping_add(raw_b)) as u32;
                pb = pb.wrapping_add(1);
                if fb == 1 {
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_eaf0);
                    }
                    continue 'fold_b;
                }
                let diff = (fa as i32).wrapping_sub(fb as i32) as u32;
                if diff != 0 {
                    return diff;
                }
                if fa != 0 {
                    va = c.lbu(pa) as u32;
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_eacc);
                    }
                    continue 'fold_a;
                }
                return 0;
            }
        }
    }
}

// --- NetConnStartup, NetConnQuery, NetConnConnect. --------------------------------------------

/// `int NetConnStartup(const char* options)` (0x3f3b18): start the connection module and keep its
/// handle. Returns 0, or -1 if it is open already.
pub fn net_conn_startup(c: &mut Cpu, options: u64) -> R<u64> {
    /// The module checks it ("1731").
    const VERSION: u64 = 0x3137_3331;
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(NET_CONN_OPEN_GP)) != 0 {
        return Ok(u64::MAX);
    }
    if call_wide(c, DIRTY_RPC_IS_STARTED, [])? as i64 <= 0 {
        call_wide(c, DIRTY_RPC_STARTUP, [0])?;
        call_wide(c, DIRTY_RPC_INIT_IOP, [])?;
    }
    let args = [1, 0, VERSION, options, TEXT, 0, 0];
    let handle = gp.wrapping_add(NET_CONN_HANDLE_GP);
    Request::new(c, NET_CONN, b"crea").send(c, handle, args)?;
    c.sw(gp.wrapping_add(NET_CONN_OPEN_GP), 1);
    Ok(0)
}

/// `int NetConnQuery(const char* device, NetConfigRec* list, int count)` (0x3f3bc8): list the
/// stored network configurations; returns how many there are.
pub fn net_conn_query(c: &mut Cpu, device: u64, list: u64, count: u64) -> R<u64> {
    const RECORD_SHIFT: u32 = 8;
    let bytes = sx((count as u32) << RECORD_SHIFT);
    let args = [ANSWERS_TO, handle(c), 0, device, TEXT, list, bytes];
    Request::new(c, NET_CONN, b"list").ask(c, args)
}

/// `int NetConnConnect(const char* conn)` (0x3f3c50): connect with this configuration.
pub fn net_conn_connect(c: &mut Cpu, conn: u64) -> R<u64> {
    let args = [1, handle(c), 0, conn, TEXT, 0, 0];
    Request::new(c, NET_CONN, b"star").ask(c, args)
}

// --- NetConnStatus. ----------------------------------------------------------------------------

/// `int NetConnStatus(int kind, void* data, int size)` (0x3f3cc0): what the connection module
/// says about `kind`, or -1 for a kind it does not know:
/// - `open`: whether the module is started; asks nothing
/// - `host`, `addr`: these addresses; `onln`: whether there is a host address
/// - `conn`: the state of the connection, with text in `data`
/// - `macx`: 0; the adapter's address goes to `data`
/// - `type`: the bits of the interface type; `bbnd`: its broadband bit
pub fn net_conn_status(c: &mut Cpu, kind: u64, data: u64, size: u64) -> R<u64> {
    const BROADBAND: u64 = 1 << 2;
    let name = u32::try_from(kind).map_or([0; 4], u32::to_be_bytes);
    let handle = handle(c);
    let ask = |c: &mut Cpu, flags: u64, tag: &[u8; 4], [data, size]: [u64; 2]| {
        let tag = u32::from_be_bytes(*tag).into();
        let args = [flags, handle, tag, 0, 0, data, size];
        Request::new(c, NET_CONN, b"stat").ask(c, args)
    };
    Ok(match &name {
        b"open" => c.lw((c.g[GP][0] as u32).wrapping_add(NET_CONN_OPEN_GP)),
        b"onln" => (ask(c, 1, b"host", [0; 2])? != 0).into(),
        b"conn" => ask(c, ANSWERS_TO, b"conn", [data, size])?,
        b"host" | b"addr" => {
            let args = [1, handle, kind, 0, 0, 0, 0];
            Request::new(c, NET_CONN, b"stat").ask(c, args)?
        }
        b"macx" => {
            let args = [ANSWERS_TO, handle, kind, 0, 0, data, size];
            Request::new(c, NET_CONN, b"stat").send(c, 0, args)?;
            0
        }
        b"bbnd" => {
            let kind = ask(c, 1, b"type", [data, size])?;
            poll(c, NET_CONN_STATUS_HEAD);
            (kind & BROADBAND != 0).into()
        }
        b"type" => ask(c, 1, b"type", [data, size])?,
        _ => u64::MAX,
    })
}

// --- NetConnMAC. -------------------------------------------------------------------------------

/// `const char* NetConnMAC(void)` (0x3f3f78): the address of the network adapter as `$` and 12
/// hex digits. The first answer stays for the session, also the zeros of a request that could not
/// be sent, for which the original printed old stack bytes.
pub fn net_conn_mac(c: &mut Cpu) -> R<u64> {
    const SIZE: usize = 0x10;
    if c.lb(NET_CONN_MAC_TEXT) == 0 {
        // `NetConnStatus` fills the lent bytes.
        let answer: [u8; SIZE] = lend(c, SIZE as u32, |c, at| {
            answer_at(c, at, |c| {
                let kind = u32::from_be_bytes(*b"macx").into();
                call_wide(c, NET_CONN_STATUS, [kind, sx(at), SIZE as u64])
            })
        })?;
        let digits = answer[..6].iter().map(|byte| format!("{byte:02x}"));
        let text = format!("${}", digits.collect::<String>());
        write_text(c, NET_CONN_MAC_TEXT, text.as_bytes());
    }
    Ok(sx(NET_CONN_MAC_TEXT))
}

// --- NetConnDisconnect. ------------------------------------------------------------------------

/// `int NetConnDisconnect(void)` (0x3f40b8): close the connection; returns 0.
pub fn net_conn_disconnect(c: &mut Cpu) -> R<u64> {
    let args = [1, handle(c), 0, 0, 0, 0, 0];
    Request::new(c, NET_CONN, b"shut").send(c, 0, args)?;
    Ok(0)
}

// --- NetConnShutdown. --------------------------------------------------------------------------

/// `int NetConnShutdown(void)` (0x3f4118): -1 when the connection layer is not open; otherwise
/// disconnect (by address), send `netw.dest` and clear the open flag; returns 0.
pub fn net_conn_shutdown(c: &mut Cpu) -> R<u64> {
    let open = (c.g[GP][0] as u32).wrapping_add(NET_CONN_OPEN_GP);
    if c.lw(open) == 0 {
        return Ok(u64::MAX);
    }
    call_wide(c, NET_CONN_DISCONNECT, [0; 8])?;
    let args = [1, handle(c), 0, 0, 0, 0, 0];
    Request::new(c, NET_CONN, b"dest").send(c, 0, args)?;
    c.sw(open, 0);
    Ok(0)
}

// --- ds_timetosecs. ----------------------------------------------------------------------------

/// `time_t ds_timetosecs(struct tm* t)` (0x3eb090): the seconds since 1970 of a date and time, or
/// 0 for one that does not exist. For a date before 1970 or after 2038-01-19 03:14:07 the original
/// never ended.
pub fn ds_timetosecs(c: &mut Cpu, time: u32) -> u32 {
    let [mut low, mut high] = [0, u32::MAX];
    while low <= high {
        let middle = low + (high - low) / 2;
        let tm = seconds_to_calendar(c, middle);
        let fields = [
            (0x14, tm.year),
            (0x10, tm.mon),
            (0xc, tm.mday),
            (8, tm.hour),
            (4, tm.min),
            (0, tm.sec),
        ];
        let mut differences = fields.into_iter().map(|(offset, field)| {
            let wanted = c.lw(time.wrapping_add(offset)) as u32;
            field.wrapping_sub(wanted) as i32
        });
        let difference = differences.find(|&difference| difference != 0);
        // There is no time before the first second or after the last.
        let next = match difference {
            None => return middle,
            Some(..0) => middle.checked_add(1).map(|low| (low, high)),
            Some(_) => middle.checked_sub(1).map(|high| (low, high)),
        };
        let Some(bounds) = next else {
            return 0;
        };
        (low, high) = bounds;
        if low <= high {
            poll(c, DS_TIMETOSECS_HEAD);
        }
    }
    0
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

fn a_net_tick_wrapper(c: &mut Cpu) {
    adapt(c, e_net_tick_wrapper)
}

fn e_net_tick_wrapper(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(net_tick_wrapper(c)?))
}

fn a_net_tick_wrapper2(c: &mut Cpu) {
    adapt(c, e_net_tick_wrapper2)
}

fn e_net_tick_wrapper2(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(net_tick_wrapper2(c)?))
}

fn a_net_conn_sleep(c: &mut Cpu) {
    match c.pc {
        NET_CONN_SLEEP_ENTRY => {
            let ra = c.g[RA][0];
            let r = net_conn_sleep(c, arg64(c, 0));
            done_void(c, ra, r);
        }
        pc => c.jump_out(pc, NET_CONN_SLEEP_ENTRY, NET_CONN_SLEEP_END),
    }
}

fn a_net_conn_idle(c: &mut Cpu) {
    adapt(c, e_net_conn_idle)
}

fn e_net_conn_idle(c: &mut Cpu, _: &Args) -> Done {
    net_conn_idle(c)?;
    Ok(Out::VOID)
}

fn a_net_conn_return_true(c: &mut Cpu) {
    let ra = c.g[RA][0];
    c.g[V0][0] = net_conn_return_true();
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_net_tick(c: &mut Cpu) {
    adapt(c, e_net_tick)
}

fn e_net_tick(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(net_tick(c)?))
}

fn a_lobby_mem_alloc(c: &mut Cpu) {
    adapt(c, e_lobby_mem_alloc)
}

fn e_lobby_mem_alloc(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_mem_alloc(c, a.d(0))?))
}

fn a_lobby_mem_free(c: &mut Cpu) {
    adapt(c, e_lobby_mem_free)
}

fn e_lobby_mem_free(c: &mut Cpu, a: &Args) -> Done {
    lobby_mem_free(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_lobby_hash_str_cmp_no_case(c: &mut Cpu) {
    adapt(c, e_lobby_hash_str_cmp_no_case)
}

fn e_lobby_hash_str_cmp_no_case(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lobby_hash_str_cmp_no_case(c, a.w(0), a.w(1))))
}

fn a_net_conn_startup(c: &mut Cpu) {
    adapt(c, e_net_conn_startup)
}

fn e_net_conn_startup(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_conn_startup(c, a.d(0))?))
}

fn a_net_conn_query(c: &mut Cpu) {
    adapt(c, e_net_conn_query)
}

fn e_net_conn_query(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_conn_query(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_net_conn_connect(c: &mut Cpu) {
    adapt(c, e_net_conn_connect)
}

fn e_net_conn_connect(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_conn_connect(c, a.d(0))?))
}

fn a_net_conn_status(c: &mut Cpu) {
    adapt(c, e_net_conn_status)
}

fn e_net_conn_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_conn_status(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_net_conn_mac(c: &mut Cpu) {
    adapt(c, e_net_conn_mac)
}

fn e_net_conn_mac(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(net_conn_mac(c)?))
}

fn a_net_conn_disconnect(c: &mut Cpu) {
    adapt(c, e_net_conn_disconnect)
}

fn e_net_conn_disconnect(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(net_conn_disconnect(c)?))
}

fn a_net_conn_shutdown(c: &mut Cpu) {
    adapt(c, e_net_conn_shutdown)
}

fn e_net_conn_shutdown(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(net_conn_shutdown(c)?))
}

fn a_ds_timetosecs(c: &mut Cpu) {
    let seconds = ds_timetosecs(c, arg(c, 0));
    c.g[V0][0] = seconds.into();
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
/// Lobby_MemAlloc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_mem_alloc(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002591e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_mem_alloc)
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
        let ra = c.g[RA][0];
        let r = lobby_mem_alloc(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Lobby_MemFree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_mem_free(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00259210;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_mem_free)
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
        let ra = c.g[RA][0];
        let r = lobby_mem_free(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// NetConnMAC called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_net_conn_mac(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f3f78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_net_conn_mac)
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
        let r = net_conn_mac(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// NetConnQuery called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_net_conn_query(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f3bc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_net_conn_query)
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
        let r = net_conn_query(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// NetConnStatus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_net_conn_status(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f3cc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_net_conn_status)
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
        let r = net_conn_status(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// NetConnIdle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_net_conn_idle(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f42a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_net_conn_idle)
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
        let r = net_conn_idle(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// NetConnDisconnect called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_net_conn_disconnect(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f40b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_net_conn_disconnect)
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
        let r = net_conn_disconnect(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_b090, a_ds_timetosecs, "ds_timetosecs"),
    (0x003f_3b18, a_net_conn_startup, "NetConnStartup"),
    (0x003f_3bc8, a_net_conn_query, "NetConnQuery"),
    (0x003f_3c50, a_net_conn_connect, "NetConnConnect"),
    (0x003f_3cc0, a_net_conn_status, "NetConnStatus"),
    (0x003f_3f78, a_net_conn_mac, "NetConnMAC"),
    (0x003f_40b8, a_net_conn_disconnect, "NetConnDisconnect"),
    (0x003f_4118, a_net_conn_shutdown, "NetConnShutdown"),
    (0x003f_4198, a_net_tick_wrapper, "NetTick_Wrapper"),
    (0x003f_41b8, a_net_conn_sleep, "NetConnSleep"),
    (0x003f_42a0, a_net_conn_idle, "NetConnIdle"),
    (0x003f_4330, a_net_tick_wrapper2, "NetTick_Wrapper2"),
    (0x003f_43d0, a_net_conn_return_true, "NetConn_ReturnTrue"),
    (0x003f_4de8, a_net_tick, "NetTick"),
    (0x0025_91e8, a_lobby_mem_alloc, "Lobby_MemAlloc"),
    (0x0025_9210, a_lobby_mem_free, "Lobby_MemFree"),
    (
        0x003e_eab8,
        a_lobby_hash_str_cmp_no_case,
        "Lobby_HashStrCmpNoCase",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `lobbyutil_6`).
    const GATE: u32 = DATA + 0x2870;
    const MAGIC: u32 = 0x5e21_0018;

    // Private fixture words: DATA + 0x10000 .. 0x40000.
    const CFG: u32 = DATA + 0x10000;
    const SCRIPT: u32 = DATA + 0x11000;
    const JOURNAL: u32 = DATA + 0x12000;
    const RESULT: u32 = DATA + 0x12100;
    const STR_A: u32 = DATA + 0x13000;
    const STR_B: u32 = DATA + 0x13100;
    const CALLBACK_TARGET: u32 = DATA + 0x35000;

    const CFG_TICK_CNT: u32 = CFG + 0x00;
    const CFG_TICK_COUNT: u32 = CFG + 0x04;
    const CFG_REPLY: u32 = CFG + 0x08;
    const CFG_RET64: u32 = CFG + 0x10;
    const CFG_ALLOC64: u32 = CFG + 0x18;

    // Real game state seeded by the fixtures.
    const DIRTY_RPC_COUNT: u32 = DIRTY_RPC_STATE + NET_TICK_COUNT;
    const DIRTY_RPC_EPOCH: u32 = DIRTY_RPC_STATE + NET_TICK_EPOCH;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write64(at, v);
    }

    fn r64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn script_tick(c: &mut Cpu, vals: &[u64]) {
        put32(c, CFG_TICK_CNT, 0);
        put32(c, CFG_TICK_COUNT, vals.len() as u32);
        for (i, v) in vals.iter().enumerate() {
            put64(c, SCRIPT + 8 * i as u32, *v);
        }
    }

    fn write_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
    }

    fn write_string(c: &mut Cpu, at: u32, bytes: &[u8]) {
        c.bus.write8(at, 0);
        write_bytes(c, at, bytes);
        c.bus.write8(at.wrapping_add(bytes.len() as u32), 0);
    }

    fn write_fold_table(c: &mut Cpu) {
        for i in 0..256u32 {
            let fold: u8 = if i == 0 {
                0
            } else if (0x21..=0x7e).contains(&i) {
                if (b'A' as u32..=b'Z' as u32).contains(&i) {
                    (i + 32) as u8
                } else {
                    i as u8
                }
            } else {
                1
            };
            c.bus.write8(HASH_STR_FOLD_TABLE.wrapping_add(i), fold);
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                $body
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(fake_init_request, s14, f_003f4c98__generated, |c| {
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_dirty_rpc_call, s14, f_003f4c68__generated, |c| {
        let sp = c.g[SP][0] as u32;
        let stack0 = c.lw(sp);
        let stack8 = c.lw(sp.wrapping_add(8));
        for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].iter().enumerate() {
            c.bus.write64(JOURNAL + 8 * i as u32, c.g[*r][0]);
        }
        c.bus.write64(JOURNAL + 0x40, stack0);
        c.bus.write64(JOURNAL + 0x48, stack8);
        if stack0 == 1 && (stack8 as u32) != 0 {
            let reply = c.bus.read32(CFG_REPLY);
            let ptr = stack8 as u32;
            c.sw(ptr, reply as u64);
        }
        c.g[V0][0] = c.bus.read64(CFG_RET64);
    });

    gated_fake!(fake_process_replies, s14, f_003f4a78__generated, |c| {
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_net_tick, s14, f_003f4de8__generated, |c| {
        let count = c.bus.read32(CFG_TICK_COUNT);
        let index = c.bus.read32(CFG_TICK_CNT);
        c.bus.write32(CFG_TICK_CNT, index.wrapping_add(1));
        let value = if count == 0 {
            0
        } else {
            let at = if index < count { index } else { count - 1 };
            c.bus.read64(SCRIPT + 8 * at)
        };
        c.g[V0][0] = value;
    });

    gated_fake!(fake_net_conn_disconnect, s14, f_003f40b8__generated, |c| {
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_operator_new, s10, f_00317e30__generated, |c| {
        for (i, r) in [A0, A1, A2, A3].iter().enumerate() {
            c.bus.write64(JOURNAL + 8 * i as u32, c.g[*r][0]);
        }
        c.g[V0][0] = c.bus.read64(CFG_ALLOC64);
    });

    gated_fake!(fake_ea_mem_free, s10, f_00317e98__generated, |c| {
        c.bus.write64(JOURNAL + 0x40, c.g[A0][0]);
        c.g[V0][0] = c.bus.read64(CFG_RET64);
    });

    gated_fake!(fake_udivdi3, s15, f_00411538__generated, |c| {
        c.bus.write64(JOURNAL + 0x80, c.g[A0][0]);
        c.bus.write64(JOURNAL + 0x88, c.g[A1][0]);
        c.g[V0][0] = c.bus.read64(CFG_RET64);
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_one {
                ($module:ident, $addr:ident, $fake:ident) => {
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$module::$addr)),
                        $fake,
                    );
                };
            }
            hook_one!(s14, OVERRIDE_003F4C98, fake_init_request);
            hook_one!(s14, OVERRIDE_003F4C68, fake_dirty_rpc_call);
            hook_one!(s14, OVERRIDE_003F4A78, fake_process_replies);
            hook_one!(s14, OVERRIDE_003F4DE8, fake_net_tick);
            hook_one!(s14, OVERRIDE_003F40B8, fake_net_conn_disconnect);
            hook_one!(s10, OVERRIDE_00317E30, fake_operator_new);
            hook_one!(s10, OVERRIDE_00317E98, fake_ea_mem_free);
            hook_one!(s15, OVERRIDE_00411538, fake_udivdi3);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            put64(c, RESULT, 0);
            for i in 0..0x40u32 {
                put64(c, JOURNAL + 8 * i, 0);
            }
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                put64(c, RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! v0_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- NetTick_Wrapper. ----------------------------------------------------------------------
    // One call, forwarding to NetTick; the scripted whole 64-bit answer is returned unchanged.

    v0_pair!(new_net_tick_wrapper, a_net_tick_wrapper);

    #[test]
    fn net_tick_wrapper_boundary() {
        run(new_net_tick_wrapper, 0x003f_4198, 16, &|c, r, seed| {
            let v = match seed % 4 {
                0 => 0u64,
                1 => 0x0000_0000_ffff_ffff,
                2 => 0x1234_5678_9abc_def0,
                _ => r64(r),
            };
            script_tick(c, &[v]);
        });
    }

    // --- NetTick_Wrapper2. ---------------------------------------------------------------------

    v0_pair!(new_net_tick_wrapper2, a_net_tick_wrapper2);

    #[test]
    fn net_tick_wrapper2_boundary() {
        run(new_net_tick_wrapper2, 0x003f_4330, 16, &|c, r, seed| {
            let v = match seed % 4 {
                0 => 0u64,
                1 => 0xffff_ffff_ffff_ffff,
                2 => 0x0000_0003_0000_0010,
                _ => r64(r),
            };
            script_tick(c, &[v]);
        });
    }

    // --- NetConnSleep. -------------------------------------------------------------------------
    // Branches: delay <= 0 (including high-word-negative full 64-bit values; no calls, v0 left
    // as the incoming register), delay 0 defaulting to 5, positive delays with the deadline
    // updated by the first NetTick and low-32 wrapping into s0, the wait loop's `tick < deadline`
    // true then false (repeated NetTick pairs), negative tick values comparing unsigned, and
    // values whose whole 64-bit lane is beyond 32 bits.

    v0_pair!(new_net_conn_sleep, a_net_conn_sleep);

    #[test]
    fn net_conn_sleep_boundary() {
        run(new_net_conn_sleep, 0x003f_41b8, 48, &|c, r, seed| {
            c.g[V0][0] = 0x1111_2222_3333_4444;
            match seed % 8 {
                0 => {
                    let delay = match (seed / 8) % 4 {
                        0 => 0xffff_ffff_ffff_ffffu64,
                        1 => 0x8000_0000_0000_0005,
                        2 => 0xffff_ffff_8000_0001,
                        _ => r64(r) | (1u64 << 63),
                    };
                    c.g[A0][0] = delay;
                    script_tick(c, &[0, 0]);
                }
                1 => {
                    c.g[A0][0] = 0; // default 5
                    script_tick(c, &[0, 1, 2, 3, 4, 5]);
                }
                2 => {
                    c.g[A0][0] = sx(3);
                    script_tick(c, &[0, 1, 1, 4]);
                }
                3 => {
                    c.g[A0][0] = sx(2);
                    script_tick(c, &[0, 5]);
                }
                4 => {
                    c.g[A0][0] = sx(4);
                    script_tick(c, &[0xffff_ffff, 0, 3]);
                }
                5 => {
                    c.g[A0][0] = (1u64 << 32) | 2;
                    script_tick(c, &[0, 1, 3]);
                }
                6 => {
                    c.g[A0][0] = sx(8);
                    script_tick(c, &[0, sx(0xffff_fff0)]);
                }
                _ => {
                    c.g[A0][0] = sx(8);
                    script_tick(c, &[0, sx(3), sx(9)]);
                }
            }
        });
    }

    /// The clock `NetTick` reads moves only when the sleep lets it: a scanline each round.
    #[test]
    fn net_conn_sleep_lets_time_pass() {
        let mut c = crate::difftest::fresh();
        fakes::machine(&mut c, 0, MAGIC as u64, 0);
        arm(&mut c);
        c.start_clock();
        c.next_event = u64::MAX;
        // The deadline is 5; the first of each later pair of answers is dropped.
        script_tick(&mut c, &[0, 1, 9, 4, 9, 5]);
        let start = c.now();
        assert!(net_conn_sleep(&mut c, 5).is_ok());
        assert_eq!(c.now() - start, crate::waits::SCANLINE * 2);
    }

    // --- NetConnIdle. --------------------------------------------------------------------------
    // Branches: open flag 0 and nonzero; throttled (NetTick < next_idle, including a negative
    // next_idle and high-bit ticks) early return; not throttled second NetTick updating the
    // deadline (low-32 wrap to sx); ProcessReplies call; the 16-entry callback table with empty,
    // partial and full patterns, callback argument sign-extension and whole tick in a1, and the
    // loop back-edge event check (not due in the 60 Hz fixtures).

    v0_pair!(new_net_conn_idle, a_net_conn_idle);

    #[test]
    fn net_conn_idle_boundary() {
        run(new_net_conn_idle, 0x003f_42a0, 64, &|c, r, seed| {
            let gp = GAME_GP;
            let case = seed % 8;
            let open = match case {
                0 => 0u32,
                1 => 1,
                2 => 0xffff_ffff,
                _ => r.next_u32() | 1,
            };
            put32(c, gp + NET_CONN_OPEN_GP, open);
            let next_idle = match seed / 8 % 4 {
                0 => 0u32,
                1 => 0x100,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            put32(c, gp + NET_CONN_NEXT_IDLE_GP, next_idle);
            if open != 0 {
                let first = match seed / 32 % 3 {
                    0 => 0x0000_0001_0000_0005u64,
                    1 => sx(0x0000_0120),
                    _ => sx(0xffff_fff0) as u64,
                };
                let second = match seed / 3 % 3 {
                    0 => sx(0x0000_0300),
                    1 => sx(0xffff_fffe) as u64,
                    _ => 0x0000_0009_0000_0002u64,
                };
                script_tick(c, &[first, second]);
            } else {
                script_tick(c, &[0]);
            }
            // Callback table at 0x51f030: 16 entries of 8 bytes.
            for i in 0..16u32 {
                put32(c, NET_CONN_IDLE_CALLBACKS + 8 * i, 0);
                put32(c, NET_CONN_IDLE_CALLBACKS + 8 * i + 4, 0);
            }
            let pattern = match seed % 6 {
                0 => 0u32,
                1 => 0xffff,
                2 => 0x5555,
                3 => 0x8000,
                4 => 0x0001,
                _ => r.next_u32() as u32 & 0xffff,
            };
            for i in 0..16u32 {
                if (pattern >> i) & 1 != 0 {
                    put32(c, NET_CONN_IDLE_CALLBACKS + 8 * i, CALLBACK_TARGET);
                    let arg = match i % 3 {
                        0 => 0,
                        1 => 0xffff_ffff,
                        _ => r.next_u32(),
                    };
                    put32(c, NET_CONN_IDLE_CALLBACKS + 8 * i + 4, arg);
                }
            }
        });
    }

    // --- NetConn_ReturnTrue. -------------------------------------------------------------------
    // Leaf: no calls; always returns 1 regardless of the variadic argument registers/FP spills.

    v0_pair!(new_net_conn_return_true, a_net_conn_return_true);

    #[test]
    fn net_conn_return_true_boundary() {
        run_leaf(new_net_conn_return_true, 0x003f_43d0, 12, &|c, r, seed| {
            c.f[12] = r.next_u32();
            c.f[14] = r.next_u32();
            c.f[16] = r.next_u32();
            c.f[18] = r.next_u32();
            let _ = seed;
        });
    }

    // --- NetTick. ------------------------------------------------------------------------------
    // Branches: count/epoch consistent first read, low-32 Count subtraction wrapping and
    // zero-extension into the 64-bit elapsed sum, 64-bit epoch wrap, UDIVDI3's whole elapsed a0
    // and 0x48000 a1, and sign-extension of the low 32 bits of the whole v0 answer. The retry
    // branches (count or epoch changed between reads, event back edge) need an interrupt-driven
    // state change and are not reachable in the 60 Hz boundary fixture.

    v0_pair!(new_net_tick, a_net_tick);

    #[test]
    fn net_tick_boundary() {
        run(new_net_tick, 0x003f_4de8, 64, &|c, r, seed| {
            let cycles = match seed % 8 {
                0 => 0u64,
                1 => 0xffff_fff8,
                2 => 0x1_0000_0010,
                3 => 0x0000_0001_ffff_ffff,
                4 => r64(r),
                5 => 0x0000_0000_0000_1000,
                6 => 0xffff_ffff_ffff_fff0,
                _ => r.next_u32() as u64,
            };
            c.cycles = cycles;
            let count = match seed % 5 {
                0 => 0u32,
                1 => 0x14,
                2 => 0x8000_0000,
                3 => seed,
                _ => r.next_u32(),
            };
            put32(c, DIRTY_RPC_COUNT, count);
            let epoch = match seed % 4 {
                0 => 0u64,
                1 => 0xffff_ffff_ffff_fff0,
                2 => r64(r),
                _ => 0x1234_5678_9abc_def0u64,
            };
            put64(c, DIRTY_RPC_EPOCH, epoch);
            let ret = match seed % 6 {
                0 => 0u64,
                1 => 0x0000_0000_0000_2a,
                2 => 0xffff_ffff_ffff_ffff,
                3 => 0x1234_5678_9abc_def0,
                4 => 0x0000_0001_0000_0003,
                _ => r64(r),
            };
            put64(c, CFG_RET64, ret);
        });
    }

    // --- Lobby_MemAlloc. -----------------------------------------------------------------------
    // One call to operator new with the whole 64-bit size in a0, tag 0x4a2f28, heap 0x20000000 and
    // flags 0; returns the callee's whole v0.

    v0_pair!(new_lobby_mem_alloc, a_lobby_mem_alloc);

    #[test]
    fn lobby_mem_alloc_boundary() {
        run(new_lobby_mem_alloc, 0x0025_91e8, 24, &|c, r, seed| {
            let size = match seed % 6 {
                0 => 0u64,
                1 => 1,
                2 => 7,
                3 => 0xffff_ffff_ffff_ffff,
                4 => (0x0000_0003u64 << 32) | 0x10,
                _ => r64(r),
            };
            let ret = match seed % 4 {
                0 => 0u64,
                1 => 0x0000_0007_0080_1234u64,
                2 => 0xffff_ffff_8000_0000,
                _ => r64(r),
            };
            put64(c, CFG_ALLOC64, ret);
            c.g[A0][0] = size;
        });
    }

    // --- Lobby_MemFree. ------------------------------------------------------------------------
    // Branches: null pointer (whole 64-bit compare; no call, incoming v0 kept) and non-null
    // (including high-word-only lanes), calling EA_MEM_FREE with the whole pointer and leaving
    // its whole v0.

    v0_pair!(new_lobby_mem_free, a_lobby_mem_free);

    #[test]
    fn lobby_mem_free_boundary() {
        run(new_lobby_mem_free, 0x0025_9210, 32, &|c, r, seed| {
            let ptr = match seed % 8 {
                0 => 0u64,
                1 => sx(DATA + 0x6000),
                2 => 0xffff_ffff_ffff_ffff,
                3 => 0x0000_0001_0000_0000,
                4 => 0x0000_0000_0000_0000,
                5 => 0x0000_0005_0080_0040,
                _ => r64(r) | 1,
            };
            c.g[A0][0] = ptr;
            c.g[V0][0] = 0x1111_2222_3333_4444;
            put64(
                c,
                CFG_RET64,
                match seed % 3 {
                    0 => 0u64,
                    1 => 0x0000_00ab_cdef_0123u64,
                    _ => r64(r),
                },
            );
        });
    }

    // --- Lobby_HashStrCmpNoCase. ---------------------------------------------------------------
    // Leaf: writes the fold table at 0x496a58 and compares string pairs covering equal/case
    // folding, ordering both ways, NUL on one side, empty strings, skippable control/space/DEL/
    // high bytes on either side, and long case-differing strings. The event-due branches are not
    // reached by the 60 Hz boundary fixtures.

    v0_pair!(new_lobby_hash_str_cmp_no_case, a_lobby_hash_str_cmp_no_case);

    #[test]
    fn lobby_hash_str_cmp_no_case_boundary() {
        run_leaf(
            new_lobby_hash_str_cmp_no_case,
            0x003e_eab8,
            96,
            &|c, r, seed| {
                let _ = r;
                write_fold_table(c);
                c.bus.write8(STR_A, 0);
                c.bus.write8(STR_B, 0);
                match seed % 16 {
                    0 => {
                        write_string(c, STR_A, b"abc");
                        write_string(c, STR_B, b"ABC");
                    }
                    1 => {
                        write_string(c, STR_A, b"abc");
                        write_string(c, STR_B, b"abd");
                    }
                    2 => {
                        write_string(c, STR_A, b"abd");
                        write_string(c, STR_B, b"abc");
                    }
                    3 => {
                        write_string(c, STR_A, b"ab");
                        write_string(c, STR_B, b"abc");
                    }
                    4 => {
                        write_string(c, STR_A, &[b'a', 0x01, b'b', 0x7f, 0]);
                        write_string(c, STR_B, &[b'A', 0x02, 0x80, b'B', 0]);
                    }
                    5 => {
                        write_string(c, STR_A, b"");
                        write_string(c, STR_B, b"");
                    }
                    6 => {
                        write_string(c, STR_A, b"");
                        write_string(c, STR_B, b"A");
                    }
                    7 => {
                        write_string(c, STR_A, b"A");
                        write_string(c, STR_B, b"");
                    }
                    8 => {
                        write_string(c, STR_A, b"   ");
                        write_string(c, STR_B, b"");
                    }
                    9 => {
                        write_string(c, STR_A, b"x");
                        write_string(c, STR_B, b"   ");
                    }
                    10 => {
                        write_string(c, STR_A, b"Z");
                        write_string(c, STR_B, b"a");
                    }
                    11 => {
                        write_string(c, STR_A, &[0x80, b'q', 0]);
                        write_string(c, STR_B, &[b'Q', 0]);
                    }
                    12 => {
                        write_string(c, STR_A, b"Quick Match 12");
                        write_string(c, STR_B, b"quick match 13");
                    }
                    13 => {
                        write_string(c, STR_A, b"abcd");
                        write_string(c, STR_B, b"ABC");
                    }
                    14 => {
                        write_string(c, STR_A, b" - ");
                        write_string(c, STR_B, b"");
                    }
                    _ => {
                        write_string(c, STR_A, &[b'a', 0x1f, b'-', b'z', 0x80, 0]);
                        write_string(c, STR_B, &[b'A', 0x20, b'-', b'Z', 0x7f, 0]);
                    }
                }
                c.g[A0][0] = sx(STR_A);
                c.g[A1][0] = sx(STR_B);
            },
        );
    }
}

#[cfg(test)]
mod request_tests {
    use super::*;
    use crate::difftest::{self, GAME_GP, Rng};
    use crate::net_fakes::*;

    const WORDS: [u32; 6] = [0, 1, 0x0123_4567, 0x7fff_ffff, 0x8000_0000, u32::MAX];
    const OPEN: u32 = GAME_GP + NET_CONN_OPEN_GP;
    const HANDLE: u32 = GAME_GP + NET_CONN_HANDLE_GP;

    fn conn(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        match seed % 8 {
            // An answer that never comes: the original finds what the stack held.
            7 => clear_stack(c),
            6 => {
                no_clients(c);
                answers(s, 0x55);
            }
            n => answers(s, WORDS[n as usize]),
        }
        c.bus.write32(HANDLE, r.next_u32());
        let options = text(
            c,
            0,
            [&b"eth0"[..], b"", b"-pcmcia=1 \"x\""][(seed % 3) as usize],
        );
        let words = [pointer(r, options), rand64(r), rand64(r), rand64(r)];
        args(c, &words);
    }

    // --- Startup. ---

    fn startup(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        conn(c, r, s, seed);
        let open = [0, 0, 1, 0, 0x8000_0000, 0, 0][(seed % 7) as usize];
        c.bus.write32(OPEN, open);
        let started = [0, 1, u64::MAX, 0x8000_0000, 0xffff_ffff_0000_0000];
        s.always(IS_STARTED, started[(seed % 5) as usize]);
    }

    #[test]
    fn net_conn_startup_boundary() {
        check(row(
            TYPED,
            (0x003f_3b18, ssx3_game_base::difftest::fakes::deleted_body),
            70,
            startup,
            &[
                (&[], Some(u64::MAX)),
                (&[IS_STARTED, SEND], Some(0)),
                (&[IS_STARTED, STARTUP, INIT_IOP, SEND], Some(0)),
            ],
        ));
    }

    // --- Query, Connect, Disconnect. ---

    #[test]
    fn net_conn_query_boundary() {
        fn query(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            conn(c, r, s, seed);
            c.g[A1][0] = pointer(r, OBJECT + 0x3000);
            let count = [8, 0, 1, 0x1_0000_0002][(seed / 3 % 4) as usize];
            c.g[A2][0] = count;
        }
        let old = (
            0x003f_3bc8,
            ssx3_game_base::difftest::fakes::deleted_body as GuestFn,
        );
        check(row(TYPED, old, 48, query, &[(&[SEND], Some(0))]));
    }

    #[test]
    fn net_conn_connect_boundary() {
        let old = (
            0x003f_3c50,
            ssx3_game_base::difftest::fakes::deleted_body as GuestFn,
        );
        check(row(TYPED, old, 24, conn, &[(&[SEND], Some(0))]));
    }

    #[test]
    fn net_conn_disconnect_boundary() {
        let old = (
            0x003f_40b8,
            ssx3_game_base::difftest::fakes::deleted_body as GuestFn,
        );
        check(row(TYPED, old, 16, conn, &[(&[SEND], Some(0))]));
    }

    /// Closed (no calls, whole -1) and open (disconnect, then `netw.dest`; the flag cleared).
    fn shutdown(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        conn(c, r, s, seed);
        let open = [0, 1, r.next_u32() | 1][(seed % 3) as usize];
        c.bus.write32(OPEN, open);
    }

    #[test]
    fn net_conn_shutdown_boundary() {
        let old = (
            0x003f_4118,
            ssx3_game_base::difftest::fakes::deleted_body as GuestFn,
        );
        let exits: Exits = &[(&[], Some(u64::MAX)), (&[SEND, SEND], Some(0))];
        check(row(TYPED, old, 40, shutdown, exits));
    }

    // --- Status. ---

    const KINDS: [&[u8; 4]; 12] = [
        b"open",
        b"onln",
        b"conn",
        b"host",
        b"addr",
        b"macx",
        b"type",
        b"bbnd",
        b"opeo",
        b"\0\0\0\0",
        b"hosu",
        b"zzzz",
    ];

    /// Every kind with every answer: `KINDS` in the low digit.
    fn status(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let kinds = KINDS.len() as u32;
        let turn = seed / kinds;
        conn(c, r, s, turn);
        if turn % 8 < 6 {
            answers(
                s,
                [0, 4, 3, 0xc0a8_0107, 0xffff_fffb, u32::MAX][(turn % 8) as usize],
            );
        }
        c.bus.write32(OPEN, WORDS[(turn % 6) as usize]);
        let kind = u32::from_be_bytes(*KINDS[(seed % kinds) as usize]);
        // A kind is a whole register.
        let kind = u64::from(kind) | u64::from(turn == 8) << 32;
        let data = OBJECT + 0x3000;
        let size = pick(r, &[0, 0x10, 0x40]);
        args(c, &[kind, pointer(r, data), size, rand64(r)]);
    }

    const STATUS_ROW: Row = Row {
        entry: STATUS,
        table: TYPED,
        seeds: 9 * KINDS.len() as u32,
        fixture: status,
        exits: &[
            (&[], Some(1)),
            (&[], Some(u64::MAX)),
            (&[SEND], Some(0)),
            (&[SEND], Some(1)),
            (&[SEND], Some(4)),
        ],
    };

    #[test]
    fn net_conn_status_boundary() {
        check(STATUS_ROW);
    }

    /// An answer that never comes is 0, whatever the stack held.
    #[test]
    fn lost_answers_are_zero() {
        fn lost(c: &mut Cpu, r: &mut Rng, s: &mut Script, kind: u32) {
            status(c, r, s, 7 * KINDS.len() as u32 + kind);
            dirty_stack(c);
        }
        for kind in 1..=7 {
            let row = Row {
                fixture: lost,
                ..STATUS_ROW
            };
            let (outcome, _) = alone(row, kind);
            assert_eq!((outcome.calls.len(), outcome.v0), (1, 0), "kind {kind}");
        }
        for old in [
            (
                0x003f_3bc8,
                ssx3_game_base::difftest::fakes::deleted_body as GuestFn,
            ),
            (0x003f_3c50, ssx3_game_base::difftest::fakes::deleted_body),
        ] {
            let (outcome, _) = alone(row(TYPED, old, 1, lost, &[]), 1);
            assert_eq!((outcome.calls.len(), outcome.v0), (1, 0), "{:#x}", old.0);
        }
    }

    // --- MAC. ---

    fn mac(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        crate::difftest::put_c_str(c, 0x0049_7028, "0123456789abcdef");
        let known: &[u8] = if seed % 4 == 3 { b"$0123456789ab" } else { b"" };
        put_text(c, NET_CONN_MAC_TEXT, known);
        let bytes = [r.next_u32() | 0x8f00_0000, r.next_u32() & 0xffff_0fff];
        s.effect(STATUS, move |c, _| {
            let at = c.g[A1][0] as u32;
            (0..2).for_each(|i| c.bus.write32(at + 4 * i, bytes[i as usize]));
        });
        args(c, &[rand64(r), rand64(r)]);
    }

    const MAC: Row = Row {
        entry: 0x003f_3f78,
        table: TYPED,
        seeds: 16,
        fixture: mac,
        exits: &[
            (&[], Some(NET_CONN_MAC_TEXT as u64)),
            (&[STATUS], Some(NET_CONN_MAC_TEXT as u64)),
        ],
    };

    #[test]
    fn net_conn_mac_boundary() {
        check(MAC);
    }

    /// Without an answer the address is zeros, and stays that.
    #[test]
    fn net_conn_mac_without_an_answer() {
        fn lost(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            mac(c, r, s, 0);
            s.effect(STATUS, |_, _| {});
            dirty_stack(c);
        }
        let (_, mut c) = alone(
            Row {
                fixture: lost,
                ..MAC
            },
            0,
        );
        let text: Vec<u8> = (0..14)
            .map(|i| c.bus.read8(NET_CONN_MAC_TEXT + i))
            .collect();
        assert_eq!(text, b"$000000000000\0");
    }

    // --- ds_timetosecs. ---

    const DAY: u32 = 86400;

    /// The date of some seconds, or one that does not exist: a word of it is changed. For later
    /// dates the original's search does not end.
    fn date(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        let seconds = [
            0,
            59,
            3_600,
            DAY,
            30 * DAY,
            365 * DAY + 1,
            366 * DAY - 1,
            1_078_012_800,
            0x7fff_ffff,
            r.next_u32() >> 1,
        ][(seed % 10) as usize];
        // The record comes from the calendar port (`ds_secstotime`, 0x3eaeb8; its own boundary
        // test holds it to the original), so the fixture runs without the generated code.
        args(c, &[OBJECT.into(), seconds.into()]);
        let next_event = std::mem::replace(&mut c.next_event, u64::MAX);
        crate::tags_4::ds_secstotime(c, OBJECT, seconds);
        (c.pc, c.next_event) = (0x003e_b090, next_event);
        // The seconds, minutes and hours, the day and the month, past their ends.
        let changes = [
            (0, 60),
            (4, 60),
            (8, 24),
            (0xc, 32),
            (0x10, 12),
            (0, 0x1_0000),
        ];
        if let Some(turn) = (seed / 10).checked_sub(2) {
            let (at, value) = changes[(turn % 6) as usize];
            if seconds < 0x7000_0000 {
                c.bus.write32(OBJECT + at, value);
            }
        }
        args(c, &[pointer(r, OBJECT)]);
    }

    #[test]
    fn ds_timetosecs_boundary() {
        check(row(
            TYPED,
            (0x003e_b090, ssx3_game_base::difftest::fakes::deleted_body),
            80,
            date,
            &[(&[], Some(0)), (&[], Some(59)), (&[], Some(0x7fff_ffff))],
        ));
    }

    // Every year that a reply may name, with the first and the last second of each month, both
    // sides of the end of a signed count, and dates that do not exist.
    #[test]
    fn ds_timetosecs_ends_for_late_dates() {
        let find = TYPED.iter().find(|row| row.0 == 0x003e_b090).unwrap().1;
        let mut c = difftest::fresh();
        difftest::elf_image(&mut c);
        // The month lengths `seconds_to_calendar` walks (0x4969e0): the row of a 366-day year
        // first, the row of a 365-day year at +0x30 (it indexes by the year length's low bit).
        const MONTH_DAYS: u32 = 0x0049_69e0;
        let common: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        let mut leap = common;
        leap[1] = 29;
        difftest::put_words(&mut c, MONTH_DAYS, &leap);
        difftest::put_words(&mut c, MONTH_DAYS + 0x30, &common);
        c.g[GP][0] = GAME_GP.into();
        c.next_event = u64::MAX;
        let mut search = |time: [u32; 6]| {
            for (i, word) in time.into_iter().enumerate() {
                c.bus.write32(OBJECT + 4 * i as u32, word);
            }
            c.g[A0][0] = OBJECT.into();
            c.g[RA][0] = 0x0040_0000;
            c.pc = 0x003e_b090;
            find(&mut c);
            assert_eq!(c.pc, 0x0040_0000);
            c.g[V0][0]
        };
        let mut start = 0u32;
        for year in 1970..2100 {
            let leap = year % 4 == 0;
            for (month, days) in [
                31,
                28 + u32::from(leap),
                31,
                30,
                31,
                30,
                31,
                31,
                30,
                31,
                30,
                31,
            ]
            .into_iter()
            .enumerate()
            {
                let [month, year] = [month as u32, year - 1900];
                let end = start + days * DAY - 1;
                assert_eq!(search([0, 0, 0, 1, month, year]), start.into());
                assert_eq!(search([59, 59, 23, days, month, year]), end.into());
                assert_eq!(search([61, 0, 0, 1, month, year]), 0);
                if days < 31 {
                    assert_eq!(search([0, 0, 0, 31, month, year]), 0);
                }
                start = end + 1;
            }
        }
        assert_eq!(search([7, 14, 3, 19, 0, 138]), 0x7fff_ffff);
        assert_eq!(search([8, 14, 3, 19, 0, 138]), 0x8000_0000);
        // The last second there is, and times before the first and after the last.
        assert_eq!(search([15, 28, 6, 7, 1, 206]), 0xffff_ffff);
        assert_eq!(search([16, 28, 6, 7, 1, 206]), 0);
        assert_eq!(search([0, 0, 0, 1, 0, 207]), 0);
        assert_eq!(search([59, 59, 23, 31, 11, 69]), 0);
        assert_eq!(search([0, 0, 0, 1, 0, 69]), 0);
    }
}
