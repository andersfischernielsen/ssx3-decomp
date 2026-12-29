//! Menu asset boundaries over the live preview and graphics layouts.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::waits::{At, MAX_WAIT, pass_to_event};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Cpu, Time};
use ssx3_game_base::bolt_file::{
    BANKS, SLOTS, read_bolt_slot, read_bolt_totals, slot_addr, totals_addr, with_bolt_slot,
    with_bolt_totals,
};
use ssx3_game_base::scratch::lend;

/// The cache's words as the fixtures address them (`tBoltFile` and the totals).
#[cfg(test)]
mod bolt {
    pub const TABLE_COUNT: u32 = 10;
    pub const SLOTS_PER_TABLE: u32 = 256;
    pub const TABLE_BYTES: u32 = 0x12000;
    pub const SLOT_BYTES: u32 = 0x120;
    pub const STATE: u32 = 0;
    pub const HANDLE: u32 = 0x108;
    pub const PENDING: u32 = 0x10c;
    pub const TIMER: u32 = 0x114;
    pub const PENDING_COUNT: u32 = 0xb4004;
    pub const TOTALS: u32 = 0xb4000;
}

const ASYNC_IS_DONE: u32 = 0x003d_f980;
const ASYNC_GET_RESULT: u32 = 0x003d_f9d8;
const BOLT_UNPACK: u32 = 0x0019_d000;
const BOLT_START_NEXT: u32 = 0x0019_d140;
const BOLT_LOAD: u32 = 0x0019_d8b8;
const PREVIEW_BYTES: u32 = 0xce0;
const PREVIEWS_END: u32 = 2 * PREVIEW_BYTES;
const PREVIEW_UNLOAD: u32 = 0x0019_eba0;
const PREVIEW_UPDATE: u32 = 0x0019_f138;
const GRAPHICS_VTABLE: u32 = 0x10d8;
const GRAPHICS_IDLE_SLOT: u32 = 0x90;
const GRAPHICS_SNAPSHOT_SLOT: u32 = 0x3c8;
const APP_GLOBAL_GP: u32 = 0x2a74;
const APP_EXECUTION_MANAGER: u32 = 8;
const EXECUTION_VTABLE: u32 = 8;
const EXECUTION_RESTORE_SLOT: u32 = 0x58;
const EXECUTION_SAVE_SLOT: u32 = 0x60;
const TIMER_SERVICE: u32 = 0x003e_5928;
const THREAD_YIELD: u32 = 0x003e_5398;
const WAIT_IDLE: u32 = 0x0036_9c28;
const MAX_WAIT_POLLS: u32 = 1_000_000;

// Keep unspecified lanes untouched at the remaining legacy boundary. This is
// not a proof that a lane dropped by an upstream native caller was unused.
fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    let ra = c.g[RA][0];
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    c.g[RA][0] = ra;
    Ok(c.g[V0][0])
}

fn discard_async_result(c: &mut Cpu, handle: u64) -> Flow {
    // The remaining external ABI writes a four-word status output. Its contents
    // are never read here; only this call needs a bounded guest buffer.
    lend(c, 16, |c, status| {
        call(c, ASYNC_GET_RESULT, &[handle, 0, sx(status)]).map(|_| ())
    })
}

/// `BoltFile_CacheUpdate(cache)` (0x19d250): one pass over the cache's ten banks of 256 slots
/// (`ssx3_game_base::bolt_file`, one slot lookup per slot). A slot that is loading with its async
/// flag set is polled: when the load is done (exactly 1) its handle is released (read again after
/// the poll), the block unpacked into the cache, the slot made idle-loaded (`flags` 1 while it is
/// referenced, else 0) and synchronous, and the load thread count dropped; when no load thread is
/// left the next queued slot of the bank is started. Any other slot that is queued is loaded while
/// no load thread runs (the count read before the slot's state, as the old body did).
pub fn bolt_file_cache_update(c: &mut Cpu, cache: u64) -> Flow {
    let base = cache as u32;
    let totals = totals_addr(base);
    for bank in 0..BANKS {
        for index in 0..SLOTS {
            let slot = slot_addr(base, bank, index);
            let (is_async, flags, handle) =
                read_bolt_slot(c, slot, |s| (s.is_async, s.flags, s.async_handle));
            if is_async != 0 && flags == 2 {
                if call(c, ASYNC_IS_DONE, &[sx(handle as u32)])? != 1 {
                    continue;
                }
                let handle = read_bolt_slot(c, slot, |s| s.async_handle);
                discard_async_result(c, sx(handle as u32))?;
                call(c, BOLT_UNPACK, &[cache, bank as u64, sx(slot)])?;
                with_bolt_slot(c, slot, |s| {
                    s.flags = (s.ref_count != 0) as i32;
                    s.is_async = 0;
                });
                let threads = with_bolt_totals(c, totals, |t| {
                    t.num_load_threads = t.num_load_threads.wrapping_sub(1);
                    t.num_load_threads
                });
                if threads <= 0 {
                    call(c, BOLT_START_NEXT, &[cache, bank as u64])?;
                }
            } else if read_bolt_totals(c, totals, |t| t.num_load_threads) <= 0 && flags == 3 {
                call(c, BOLT_LOAD, &[cache, bank as u64, index as u64])?;
            }
        }
    }
    Ok(())
}

fn bolt_file_cache_update_a(c: &mut Cpu) {
    let cache = abi::arg64(c, 0);
    if bolt_file_cache_update(c, cache).is_ok() {
        abi::ret(c);
    }
}

fn virtual_slot(c: &mut Cpu, object: u32, vptr: u32, slot: u32) -> (u64, u64) {
    let table = c.lw(object.wrapping_add(vptr)) as u32;
    let delta = c.lh(table.wrapping_add(slot)) as u32;
    let target = c.lw(table.wrapping_add(slot).wrapping_add(4));
    (sx(object.wrapping_add(delta)), target)
}

fn walk_previews(c: &mut Cpu, this: u64, target: u32) -> Flow {
    let end = sx((this as u32).wrapping_add(PREVIEWS_END)) as i64;
    let mut preview = this;
    loop {
        call(c, target, &[preview])?;
        preview = sx((preview as u32).wrapping_add(PREVIEW_BYTES));
        if preview as i64 >= end {
            return Ok(());
        }
    }
}

pub fn unload_rider_previews(c: &mut Cpu, this: u64) -> Flow {
    walk_previews(c, this, PREVIEW_UNLOAD)
}

pub fn update_rider_previews(c: &mut Cpu, this: u64) -> Flow {
    walk_previews(c, this, PREVIEW_UPDATE)
}

fn unload_rider_previews_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    if unload_rider_previews(c, this).is_ok() {
        abi::ret(c);
    }
}

fn update_rider_previews_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    if update_rider_previews(c, this).is_ok() {
        abi::ret(c);
    }
}

fn execution_context(c: &mut Cpu, app_global: u32, slot: u32) -> Flow {
    let app = c.lw(app_global) as u32;
    let execution = c.lw(app.wrapping_add(APP_EXECUTION_MANAGER));
    let (adjusted, target) = virtual_slot(c, execution as u32, EXECUTION_VTABLE, slot);
    call(c, target as u32, &[adjusted])?;
    Ok(())
}

fn advance_render_wait(c: &mut Cpu, started: Time, polls: u32) -> Flow {
    if polls >= MAX_WAIT_POLLS || c.now().saturating_sub(started) >= MAX_WAIT {
        (c.hooks.fatal)(
            c,
            WAIT_IDLE,
            "WaitForRenderIdle: the native render completion never arrived",
        );
        return Err(Unwound);
    }
    // EndFrame's native kick finishes both phases. Its remaining buffer release
    // is owned by VBlank -> gfxman::on_vblank_start -> Hooks::kick. Deliver the
    // next event rather than spinning on that live buffer state.
    pass_to_event(c, At::Here);
    Ok(())
}

pub fn wait_for_render_idle(c: &mut Cpu, this: u32, app_global: u32) -> Flow {
    let started = c.now();
    let mut polls = 0;
    loop {
        let (adjusted, target) = virtual_slot(c, this, GRAPHICS_VTABLE, GRAPHICS_IDLE_SLOT);
        if call(c, target as u32, &[adjusted])? != 0 {
            return Ok(());
        }
        polls += 1;
        advance_render_wait(c, started, polls)?;
        execution_context(c, app_global, EXECUTION_RESTORE_SLOT)?;
        call(c, TIMER_SERVICE, &[0])?;
        call(c, THREAD_YIELD, &[0])?;
        execution_context(c, app_global, EXECUTION_SAVE_SLOT)?;
    }
}

fn wait_for_render_idle_a(c: &mut Cpu) {
    let this = abi::arg(c, 0);
    let app_global = abi::r32(c, GP).wrapping_add(APP_GLOBAL_GP);
    if wait_for_render_idle(c, this, app_global).is_ok() {
        abi::ret(c);
    }
}

pub fn snapshot_texture_table(c: &mut Cpu, this: u32) -> Flow {
    let (adjusted, target) = virtual_slot(c, this, GRAPHICS_VTABLE, GRAPHICS_SNAPSHOT_SLOT);
    call(c, target as u32, &[adjusted])?;
    Ok(())
}

fn snapshot_texture_table_a(c: &mut Cpu) {
    let this = abi::arg(c, 0);
    if snapshot_texture_table(c, this).is_ok() {
        abi::ret(c);
    }
}

/// GraphicsMan_SnapshotTextureTable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snapshot_texture_table_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00369ff8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(snapshot_texture_table_a)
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
        let this = x0;
        if snapshot_texture_table(c, this).is_ok() {
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_d250,
        bolt_file_cache_update_a,
        "BoltFile_CacheUpdate",
    ),
    (
        0x001a_04c8,
        unload_rider_previews_a,
        "FEModule_UnloadRiderPreviews",
    ),
    (
        0x001a_0608,
        update_rider_previews_a,
        "FEModule_UpdateRiderPreviews",
    ),
    (
        WAIT_IDLE,
        wait_for_render_idle_a,
        "PS2GraphicsMan_WaitForRenderIdle",
    ),
    (
        0x0036_9ff8,
        snapshot_texture_table_a,
        "GraphicsMan_SnapshotTextureTable",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes, fill};
    use fakes::{fall_back, hook, prev_cell};
    use ssx3_game_base::bolt_file::{BoltSlot, BoltTotals};

    const GATE: u32 = DATA + 0x3f1b0;
    const MAGIC: u32 = 0x6e13_000c;
    const BASE: u32 = DATA + 0x360000;
    const COUNT: u32 = BASE;
    const UNWIND: u32 = BASE + 4;
    const OUTCOME: u32 = BASE + 8;
    const SEED: u32 = BASE + 0x0c;
    const QUERIES: u32 = BASE + 0x10;
    const BUSY_QUERIES: u32 = BASE + 0x14;
    const EVENT_COUNT: u32 = BASE + 0x18;
    const STUCK: u32 = BASE + 0x1c;
    const FATAL_COUNT: u32 = BASE + 0x20;
    const HARDWARE_IDLE: u32 = BASE + 0x24;
    const CACHE_VARIANT: u32 = BASE + 0x40;
    const CACHE_CURRENT_SLOT: u32 = BASE + 0x44;
    const CACHE_FIRST_ANSWER: u32 = BASE + 0x48;
    const CACHE_UNWIND_TARGET: u32 = BASE + 0x50;
    const CACHE_THIS: u32 = BASE + 0x58;
    const JOURNAL: u32 = BASE + 0x100;
    const OBJECT: u32 = BASE + 0x2000;
    const TABLE: u32 = BASE + 0xa000;
    const OTHER_TABLE: u32 = BASE + 0xb000;
    const APP: u32 = BASE + 0xc000;
    const OTHER_APP: u32 = BASE + 0xc100;
    const EXECUTION: u32 = BASE + 0xc200;
    const OTHER_EXECUTION: u32 = BASE + 0xc300;
    const EXECUTION_TABLE: u32 = BASE + 0xc400;
    const OTHER_EXECUTION_TABLE: u32 = BASE + 0xc500;
    const IDLE: u32 = 0x0039_5f80;
    const SNAPSHOT: u32 = 0x0037_c808;
    const RESTORE: u32 = 0x0031_a9d8;
    const SAVE: u32 = 0x0031_aa18;
    const GRAPHICS_REAL_TABLE: u32 = 0x0049_3260;
    const EXECUTION_REAL_TABLE: u32 = 0x0048_db68;
    const PREVIEW_POSITION: u32 = 0xc30;
    const SWAP_STATE: u32 = 0x5a8c;
    const BUFFER_STATES: u32 = 0x5a90;
    const WAIT_COUNT: u32 = 0x5ab8;
    const VBLANK_COUNTER: u32 = 0x5abc;
    const CACHE_OWNER: u32 = DATA + 0x401000;
    const CACHE_BYTES: u32 = bolt::PENDING_COUNT + 4;
    const CACHE_HANDLE_KEY: u32 = 0x8000_004d;
    const CACHE_RELEASED_HANDLE_BIT: u32 = 0x1000_0000;

    fn wide(word: u32, seed: u32) -> u64 {
        let high = [0, 1, 0x8000_0000, u32::MAX][seed as usize % 4];
        (high as u64) << 32 | word as u64
    }

    fn record(c: &mut Cpu, target: u32) -> u32 {
        let n = c.bus.read32(COUNT);
        assert!(n < 32, "unbounded menu asset fixture");
        c.bus.write32(COUNT, n + 1);
        let at = JOURNAL + n * 0x100;
        c.bus.write32(at, target);
        let arguments = match target {
            ASYNC_GET_RESULT | BOLT_UNPACK | BOLT_LOAD => 3,
            BOLT_START_NEXT => 2,
            _ => 1,
        };
        for index in 0..arguments {
            let value = c.g[A0 + index][0];
            let value = if target == ASYNC_GET_RESULT && index == 2 {
                assert_eq!(value, c.g[SP][0]);
                let status = value as u32;
                assert_eq!(status & 15, 0);
                assert!((difftest::SP - 0x4000..=difftest::SP - 16).contains(&status));
                // Like boundary's call log, compare a real ABI output pointer
                // independently of the two callers' different stack layouts.
                0x5354_4154_5553
            } else {
                value
            };
            c.bus.write64(at + 8 + index as u32 * 8, value);
        }
        at
    }

    fn call_contract(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        let ignored: &[usize] = match record[0] as u32 {
            ASYNC_IS_DONE | IDLE | RESTORE | SAVE | TIMER_SERVICE | THREAD_YIELD => &[1, 2, 3],
            ASYNC_GET_RESULT | BOLT_UNPACK => &[3],
            BOLT_START_NEXT => &[2, 3],
            SNAPSHOT => &[1, 2],
            PREVIEW_UNLOAD | PREVIEW_UPDATE => &[1],
            _ => &[],
        };
        let mut mapped = *record;
        // Only conservative no-read results or existing native unary contracts
        // may remove observations. Unknown preview/snapshot/load lanes remain.
        for &argument in ignored {
            mapped[argument + 1] = 0;
        }
        fakes::Map::As(mapped)
    }

    fn finish(c: &mut Cpu, target: u32, answer: u64) {
        let n = c.bus.read32(COUNT) - 1;
        fakes::fake_call(c, target);
        c.g[V0][0] = answer;
        // Exercise both preserved incoming lanes and full-width callback
        // replacements, rather than assuming that a unary call clears extras.
        if c.bus.read32(SEED) & 1 != 0 {
            for index in 0..8 {
                c.g[A0 + index][0] =
                    0xa55a_0000_0000_0000 | (n as u64) << 32 | target as u64 | index as u64;
            }
        }
        if n == c.bus.read32(UNWIND) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn cache_slot(table: u32, index: u32) -> u32 {
        CACHE_OWNER + table * bolt::TABLE_BYTES + index * bolt::SLOT_BYTES
    }

    /// A cache word as the guest sees it (through a live slot or the totals when adopted).
    fn peek32(c: &mut Cpu, at: u32) -> u32 {
        c.peek_span(at, 4, |c| c.bus.read32(at))
    }

    fn load_fixture_slot(c: &mut Cpu, slot: u32) {
        difftest::store32(c, slot + bolt::STATE, 2);
        difftest::store32(c, slot + bolt::HANDLE, slot ^ CACHE_HANDLE_KEY);
        difftest::store32(c, slot + bolt::PENDING, 0x8000_0000);
        difftest::store32(c, slot + bolt::TIMER, 0x7654_3210);
    }

    fn record_cache_slot(c: &mut Cpu, at: u32, slot: u32) {
        for (index, offset) in [bolt::STATE, bolt::HANDLE, bolt::PENDING, bolt::TIMER]
            .into_iter()
            .enumerate()
        {
            let value = peek32(c, slot + offset);
            c.bus.write32(at + 0x60 + index as u32 * 4, value);
        }
        let count = peek32(c, CACHE_OWNER + bolt::PENDING_COUNT);
        c.bus.write32(at + 0x70, count);
        c.bus.write32(at + 0x74, slot);
    }

    fn fake_cache(c: &mut Cpu, target: u32) {
        let at = record(c, target);
        let variant = c.bus.read32(CACHE_VARIANT);
        let pending_count = CACHE_OWNER + bolt::PENDING_COUNT;
        let answer = match target {
            ASYNC_IS_DONE => {
                let handle = c.g[A0][0];
                assert_eq!(handle, sx(handle as u32));
                let slot = handle as u32 ^ CACHE_HANDLE_KEY;
                assert!(
                    (CACHE_OWNER..CACHE_OWNER + bolt::TABLE_COUNT * bolt::TABLE_BYTES)
                        .contains(&slot)
                );
                assert_eq!((slot - CACHE_OWNER) % bolt::SLOT_BYTES, 0);
                c.bus.write32(CACHE_CURRENT_SLOT, slot);
                record_cache_slot(c, at, slot);
                let answer = if slot == cache_slot(0, 0) {
                    c.bus.read64(CACHE_FIRST_ANSWER)
                } else if slot == cache_slot(1, 0) {
                    (variant & 1) as u64
                } else if slot == cache_slot(9, 255) && variant & 1 != 0 {
                    0x0000_0001_0000_0001
                } else {
                    1
                };
                // The handle must be reloaded after this callback. A result
                // other than exactly 1 must skip the slot even if it is now
                // queued and the outstanding count is nonpositive.
                difftest::store32(
                    c,
                    slot + bolt::HANDLE,
                    handle as u32 ^ CACHE_RELEASED_HANDLE_BIT,
                );
                difftest::store32(c, slot + bolt::STATE, if answer == 1 { 4 } else { 3 });
                difftest::store32(c, slot + bolt::TIMER, 0x1122_3344);
                if slot == cache_slot(0, 0) {
                    difftest::store32(
                        c,
                        pending_count,
                        [0, 1, u32::MAX, 0x8000_0000][variant as usize % 4],
                    );
                }
                answer
            }
            ASYNC_GET_RESULT => {
                let slot = c.bus.read32(CACHE_CURRENT_SLOT);
                let handle = sx(peek32(c, slot + bolt::HANDLE));
                assert_eq!(c.g[A0][0], handle);
                assert_eq!(c.g[A1][0], 0);
                record_cache_slot(c, at, slot);
                let status = c.g[A2][0] as u32;
                for index in 0..4 {
                    let value = 0x8013_0000 ^ slot ^ variant ^ index;
                    c.bus.write32(status + index * 4, value);
                    c.bus.write32(at + 0x80 + index * 4, value);
                }
                difftest::store32(c, slot + bolt::TIMER, 0);
                difftest::store32(c, pending_count, 0x1234_5678 ^ variant);
                0xabcd_0000_8765_4321
            }
            BOLT_UNPACK => {
                let slot = c.bus.read32(CACHE_CURRENT_SLOT);
                assert_eq!(c.g[A0][0], c.bus.read64(CACHE_THIS));
                assert_eq!(
                    c.g[A1][0],
                    ((slot - CACHE_OWNER) / bolt::TABLE_BYTES) as u64
                );
                assert_eq!(c.g[A2][0], sx(slot));
                record_cache_slot(c, at, slot);
                let linear_index = (slot - CACHE_OWNER) / bolt::SLOT_BYTES;
                let timer = [0, 0x8000_0000, 7, u32::MAX][(linear_index + variant) as usize % 4];
                difftest::store32(c, slot + bolt::TIMER, timer);
                difftest::store32(c, slot + bolt::STATE, 0x7123_4567);
                difftest::store32(c, slot + bolt::PENDING, 0xffff_ffff);
                difftest::store32(
                    c,
                    pending_count,
                    [1, 2, 0, u32::MAX, 0x8000_0000, 0x8000_0001, 0x7fff_ffff, 3]
                        [variant as usize % 8],
                );
                0xbcde_0000_9876_5432
            }
            BOLT_START_NEXT => {
                let slot = c.bus.read32(CACHE_CURRENT_SLOT);
                assert_eq!(c.g[A0][0], c.bus.read64(CACHE_THIS));
                assert_eq!(
                    c.g[A1][0],
                    ((slot - CACHE_OWNER) / bolt::TABLE_BYTES) as u64
                );
                record_cache_slot(c, at, slot);
                assert_eq!(peek32(c, slot + bolt::PENDING), 0);
                let keep = peek32(c, slot + bolt::TIMER) != 0;
                assert_eq!(peek32(c, slot + bolt::STATE), u32::from(keep));
                assert!(peek32(c, pending_count) as i32 <= 0);
                difftest::store32(
                    c,
                    pending_count,
                    [0, 1, 0x8000_0000, 2][variant as usize % 4],
                );
                difftest::store32(c, cache_slot(4, 0) + bolt::STATE, 3);
                difftest::store32(c, cache_slot(4, 0) + bolt::PENDING, 0);
                0xcdef_0000_a987_6543
            }
            BOLT_LOAD => {
                assert_eq!(c.g[A0][0], c.bus.read64(CACHE_THIS));
                let table = c.g[A1][0];
                let index = c.g[A2][0];
                assert!(table < bolt::TABLE_COUNT as u64);
                assert!(index < bolt::SLOTS_PER_TABLE as u64);
                let slot = cache_slot(table as u32, index as u32);
                record_cache_slot(c, at, slot);
                assert_eq!(peek32(c, slot + bolt::STATE), 3);
                let count = peek32(c, pending_count);
                assert!(count as i32 <= 0);
                load_fixture_slot(c, slot);
                difftest::store32(c, pending_count, count.wrapping_add(1));
                if slot == cache_slot(0, 1) {
                    load_fixture_slot(c, cache_slot(0, 2));
                } else if slot == cache_slot(4, 0) {
                    difftest::store32(c, cache_slot(9, 254) + bolt::STATE, 3);
                }
                0xdef0_0000_ba98_7654
            }
            _ => unreachable!(),
        };
        finish(c, target, answer);
        if target == c.bus.read32(CACHE_UNWIND_TARGET) {
            let n = c.bus.read32(COUNT) - 1;
            c.pc = 0xdead_8000 | n << 4;
        }
    }

    fn fake_body(c: &mut Cpu, target: u32) {
        if matches!(
            target,
            ASYNC_IS_DONE | ASYNC_GET_RESULT | BOLT_UNPACK | BOLT_START_NEXT | BOLT_LOAD
        ) {
            fake_cache(c, target);
            return;
        }
        let at = record(c, target);
        let seed = c.bus.read32(SEED);
        let answer = match target {
            PREVIEW_UNLOAD | PREVIEW_UPDATE => {
                let preview = c.g[A0][0] as u32;
                if (OBJECT..OBJECT + PREVIEWS_END).contains(&preview) {
                    let old = c.bus.read32(preview + PREVIEW_POSITION);
                    c.bus.write32(at + 0x60, old);
                    c.bus.write32(preview + PREVIEW_POSITION, target ^ seed);
                    if preview == OBJECT {
                        c.bus.write32(
                            OBJECT + PREVIEW_BYTES + PREVIEW_POSITION,
                            seed ^ 0x1234_5678,
                        );
                    }
                }
                0xfeed_abcd_8765_4321
            }
            IDLE => {
                let n = c.bus.read32(QUERIES);
                c.bus.write32(QUERIES, n + 1);
                if c.bus.read32(HARDWARE_IDLE) != 0 {
                    let state = c.bus.read32(OBJECT + SWAP_STATE);
                    if state == 0 { 1 << 40 } else { 0 }
                } else if c.bus.read32(STUCK) != 0 {
                    0
                } else if n < c.bus.read32(BUSY_QUERIES) {
                    0
                } else {
                    [1, 1 << 40, u64::MAX][seed as usize % 3]
                }
            }
            RESTORE => {
                // Subsequent context calls must reload the application and
                // execution-manager pointer, not keep this adjusted pointer.
                c.bus.write32(difftest::GAME_GP + APP_GLOBAL_GP, OTHER_APP);
                c.bus
                    .write32(OTHER_APP + APP_EXECUTION_MANAGER, OTHER_EXECUTION);
                c.bus.write32(OBJECT + GRAPHICS_VTABLE, OTHER_TABLE);
                0xaaaa_0000_0000_0000
            }
            TIMER_SERVICE => {
                let state = c.bus.read32(OTHER_EXECUTION + 0x10);
                c.bus.write32(OTHER_EXECUTION + 0x10, state.wrapping_add(1));
                0xbbbb_0000_0000_0000
            }
            THREAD_YIELD => {
                if c.bus.read32(STUCK) != 0 {
                    c.cycles = c.cycles.saturating_add(MAX_WAIT.cycles());
                }
                c.bus
                    .write32(OTHER_EXECUTION + EXECUTION_VTABLE, OTHER_EXECUTION_TABLE);
                0xcccc_0000_0000_0000
            }
            SAVE => {
                let state = c.bus.read32(OTHER_EXECUTION + 0x10);
                c.bus.write32(at + 0x60, state);
                0xdddd_0000_0000_0000
            }
            SNAPSHOT => {
                let source = OBJECT + 0x18f8;
                let destination = OBJECT + 0x3838;
                for index in 0..16 {
                    let value = c.bus.read32(source + index * 4);
                    c.bus.write32(at + 0x60 + index * 4, value);
                    c.bus.write32(destination + index * 4, value);
                }
                0xffff_eeee_1234_5678
            }
            _ => unreachable!(),
        };
        finish(c, target, answer);
    }

    macro_rules! fake {
        ($name:ident, $shard:ident, $slot:ident, $old:ident, $target:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                fake_body(c, $target);
            }
        };
    }

    fake!(
        cache_is_done,
        s14,
        OVERRIDE_003DF980,
        f_003df980__generated,
        ASYNC_IS_DONE
    );
    fake!(
        cache_get_result,
        s14,
        OVERRIDE_003DF9D8,
        f_003df9d8__generated,
        ASYNC_GET_RESULT
    );
    fake!(
        cache_unpack,
        s03,
        OVERRIDE_0019D000,
        f_0019d000__generated,
        BOLT_UNPACK
    );
    fake!(
        cache_start_next,
        s03,
        OVERRIDE_0019D140,
        f_0019d140__generated,
        BOLT_START_NEXT
    );
    fake!(
        cache_load,
        s03,
        OVERRIDE_0019D8B8,
        f_0019d8b8__generated,
        BOLT_LOAD
    );
    fake!(
        unload,
        s03,
        OVERRIDE_0019EBA0,
        f_0019eba0__generated,
        PREVIEW_UNLOAD
    );
    fake!(
        update,
        s03,
        OVERRIDE_0019F138,
        f_0019f138__generated,
        PREVIEW_UPDATE
    );
    fake!(idle, s13, OVERRIDE_00395F80, f_00395f80__generated, IDLE);
    fake!(
        restore,
        s10,
        OVERRIDE_0031A9D8,
        f_0031a9d8__generated,
        RESTORE
    );
    fake!(save, s10, OVERRIDE_0031AA18, f_0031aa18__generated, SAVE);
    fake!(
        timer,
        s14,
        OVERRIDE_003E5928,
        f_003e5928__generated,
        TIMER_SERVICE
    );
    fake!(
        yield_thread,
        s14,
        OVERRIDE_003E5398,
        f_003e5398__generated,
        THREAD_YIELD
    );
    fake!(
        snapshot,
        s12,
        OVERRIDE_0037C808,
        f_0037c808__generated,
        SNAPSHOT
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x6e13_000c_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        fill(c, &mut r, BASE, 0xd000 / 4);
        macro_rules! install {
            ($name:ident, $shard:ident, $slot:ident) => {
                hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    $name,
                    prev_cell($name),
                );
            };
        }
        install!(unload, s03, OVERRIDE_0019EBA0);
        install!(update, s03, OVERRIDE_0019F138);
        install!(idle, s13, OVERRIDE_00395F80);
        install!(restore, s10, OVERRIDE_0031A9D8);
        install!(save, s10, OVERRIDE_0031AA18);
        install!(timer, s14, OVERRIDE_003E5928);
        install!(yield_thread, s14, OVERRIDE_003E5398);
        install!(snapshot, s12, OVERRIDE_0037C808);
        c.bus.write32(GATE, MAGIC);
        for word in [
            COUNT,
            QUERIES,
            BUSY_QUERIES,
            EVENT_COUNT,
            STUCK,
            FATAL_COUNT,
            HARDWARE_IDLE,
        ] {
            c.bus.write32(word, 0);
        }
        c.bus.write32(SEED, seed);
        c.bus.write32(UNWIND, u32::MAX);
        c.g[A0][0] = wide(OBJECT, seed);
        c.pc = entry;
    }

    fn capture(c: &mut Cpu, body: GuestFn) {
        body(c);
        assert!(
            c.bus.read32(COUNT) > 0,
            "menu asset boundary reached no fake"
        );
        c.bus.write32(OUTCOME, c.pc);
    }

    fn cache_fixture(c: &mut Cpu, seed: u32) {
        let mut r = difftest::Rng(0x6e13_000c_19d2_5000 ^ seed as u64);
        difftest::scramble(c, &mut r);
        fill(c, &mut r, BASE, 0x2100 / 4);
        fill(c, &mut r, CACHE_OWNER - 16, (CACHE_BYTES + 32) / 4);
        for table in 0..bolt::TABLE_COUNT {
            for index in 0..bolt::SLOTS_PER_TABLE {
                let slot = cache_slot(table, index);
                c.bus.write32(slot + bolt::STATE, 0);
                c.bus.write32(slot + bolt::PENDING, 0);
            }
        }
        let variant = seed % 8;
        for (table, index) in [(0, 0), (0, 255), (1, 0), (9, 255)] {
            load_fixture_slot(c, cache_slot(table, index));
        }
        if variant & 1 != 0 {
            load_fixture_slot(c, cache_slot(0, 2));
        }
        c.bus.write32(cache_slot(0, 1) + bolt::STATE, 3);
        if variant & 1 == 0 {
            c.bus.write32(cache_slot(4, 0) + bolt::STATE, 3);
        }
        c.bus.write32(cache_slot(4, 0) + bolt::PENDING, 7);
        c.bus.write32(cache_slot(9, 254) + bolt::STATE, 3);
        c.bus.write32(
            CACHE_OWNER + bolt::PENDING_COUNT,
            [0, 1, 2, 3, u32::MAX, 0x8000_0000, 0x7fff_ffff, 0x8000_0001][variant as usize],
        );
        // Half of the seeds run with the cache adopted (`BoltFile_CacheInit` adopts it in the
        // game; the guest words inverted so a raw read shows); the fakes go through `peek32` and
        // `difftest::store32`.
        if fakes::mix(0x19d2_5000_0000_0000 ^ seed as u64) & 1 == 0 {
            for table in 0..bolt::TABLE_COUNT {
                for index in 0..bolt::SLOTS_PER_TABLE {
                    difftest::adopt_stale::<BoltSlot>(c, cache_slot(table, index));
                }
            }
            difftest::adopt_stale::<BoltTotals>(c, CACHE_OWNER + bolt::TOTALS);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNT, 0);
        c.bus.write32(UNWIND, u32::MAX);
        c.bus.write32(SEED, (seed << 1) | (seed / 48 % 2));
        c.bus.write32(CACHE_VARIANT, variant);
        c.bus.write32(CACHE_CURRENT_SLOT, 0);
        c.bus.write64(
            CACHE_FIRST_ANSWER,
            [1, 0, 0x0000_0001_0000_0001, 2, u64::MAX, 1 << 40, 1, 1][variant as usize],
        );
        c.bus.write32(
            CACHE_UNWIND_TARGET,
            [
                0,
                ASYNC_IS_DONE,
                ASYNC_GET_RESULT,
                BOLT_UNPACK,
                BOLT_START_NEXT,
                BOLT_LOAD,
            ][(seed / 8 % 6) as usize],
        );
        let cache = wide(CACHE_OWNER, seed);
        c.bus.write64(CACHE_THIS, cache);
        c.g[A0][0] = cache;
        c.pc = 0x0019_d250;
        macro_rules! install {
            ($name:ident, $shard:ident, $slot:ident) => {
                hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    $name,
                    prev_cell($name),
                );
            };
        }
        install!(cache_is_done, s14, OVERRIDE_003DF980);
        install!(cache_get_result, s14, OVERRIDE_003DF9D8);
        install!(cache_unpack, s03, OVERRIDE_0019D000);
        install!(cache_start_next, s03, OVERRIDE_0019D140);
        install!(cache_load, s03, OVERRIDE_0019D8B8);
    }

    fn new_cache_update(c: &mut Cpu) {
        capture(c, bolt_file_cache_update_a);
    }

    // Empty/loading/queued slots, no-pending and wrong-state paths, all ten
    // banks and both slot-255 boundaries, exactly-one versus wide non-one
    // completion, zero/nonzero keep timers, signed/wrapping outstanding counts,
    // callback-mutated handles/timers/counts/future slots, and each callee's
    // unwind. Every variant runs with preserved and clobbered argument lanes.
    #[test]
    fn bolt_file_cache_update_boundary() {
        fakes::boundary_mapped(new_cache_update, 96, &cache_fixture, call_contract, &[]);
    }

    fn new_unload(c: &mut Cpu) {
        capture(c, unload_rider_previews_a);
    }

    fn new_update(c: &mut Cpu) {
        capture(c, update_rider_previews_a);
    }

    fn preview_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        let address = [
            OBJECT,
            0x7fff_e800,
            0x7fff_fff0,
            0xffff_f000,
            0x8000_0000,
            0,
        ][seed as usize / 4 % 6];
        c.g[A0][0] = wide(address, seed);
        c.bus.write32(
            UNWIND,
            match seed % 4 {
                0 | 1 => u32::MAX,
                2 => 0,
                _ => 1,
            },
        );
    }

    // Both previews, first/second-call unwind, live field mutation, full-width
    // incoming/forwarded lanes, signed endpoint wrap and one-iteration exits.
    #[test]
    fn unload_rider_previews_boundary() {
        fakes::boundary_mapped(
            new_unload,
            48,
            &|c, seed| preview_fixture(c, seed, 0x001a_04c8),
            call_contract,
            &[],
        );
    }

    #[test]
    fn update_rider_previews_boundary() {
        fakes::boundary_mapped(
            new_update,
            48,
            &|c, seed| preview_fixture(c, seed, 0x001a_0608),
            call_contract,
            &[],
        );
    }

    fn slot(c: &mut Cpu, table: u32, offset: u32, target: u32, delta: i16) {
        c.bus.write16(table + offset, delta as u16);
        c.bus.write32(table + offset + 4, target);
    }

    fn graphics_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        // The real vtables' slots (the targets the fixture's tables use), written here: the
        // synthetic image has hash words there.
        for (at, target) in [
            (GRAPHICS_REAL_TABLE + GRAPHICS_IDLE_SLOT, IDLE),
            (GRAPHICS_REAL_TABLE + GRAPHICS_SNAPSHOT_SLOT, SNAPSHOT),
            (EXECUTION_REAL_TABLE + EXECUTION_RESTORE_SLOT, RESTORE),
            (EXECUTION_REAL_TABLE + EXECUTION_SAVE_SLOT, SAVE),
        ] {
            c.bus.write32(at + 4, target);
        }
        let delta = if seed % 2 == 0 { -32 } else { 32 };
        c.bus.write32(OBJECT + GRAPHICS_VTABLE, TABLE);
        slot(c, TABLE, GRAPHICS_IDLE_SLOT, IDLE, delta);
        slot(c, TABLE, GRAPHICS_SNAPSHOT_SLOT, SNAPSHOT, -delta);
        slot(c, OTHER_TABLE, GRAPHICS_IDLE_SLOT, IDLE, -delta);
        slot(c, OTHER_TABLE, GRAPHICS_SNAPSHOT_SLOT, SNAPSHOT, delta);
        c.bus.write32(difftest::GAME_GP + APP_GLOBAL_GP, APP);
        c.bus.write32(APP + APP_EXECUTION_MANAGER, EXECUTION);
        c.bus.write32(OTHER_APP + APP_EXECUTION_MANAGER, EXECUTION);
        c.bus.write32(EXECUTION + EXECUTION_VTABLE, EXECUTION_TABLE);
        c.bus
            .write32(OTHER_EXECUTION + EXECUTION_VTABLE, EXECUTION_TABLE);
        slot(c, EXECUTION_TABLE, EXECUTION_RESTORE_SLOT, RESTORE, delta);
        slot(c, EXECUTION_TABLE, EXECUTION_SAVE_SLOT, SAVE, -delta);
        slot(
            c,
            OTHER_EXECUTION_TABLE,
            EXECUTION_RESTORE_SLOT,
            RESTORE,
            -delta,
        );
        slot(c, OTHER_EXECUTION_TABLE, EXECUTION_SAVE_SLOT, SAVE, delta);
    }

    fn new_wait(c: &mut Cpu) {
        capture(c, wait_for_render_idle_a);
    }

    fn complete_kick(c: &mut Cpu, interrupt: bool) {
        assert!(interrupt);
        assert_eq!(c.bus.read32(OBJECT + SWAP_STATE), 5);
        c.bus.write32(OBJECT + BUFFER_STATES, 0);
        c.bus.write32(OBJECT + SWAP_STATE, 0);
    }

    fn render_event(c: &mut Cpu) -> bool {
        let n = c.bus.read32(EVENT_COUNT) + 1;
        c.bus.write32(EVENT_COUNT, n);
        ssx3_game_sys::gfxman::on_vblank_start(c, OBJECT);
        c.next_event = c.cycles + crate::waits::testing::LINE;
        false
    }

    fn wait_fatal(c: &mut Cpu, pc: u32, what: &str) {
        assert_eq!(pc, WAIT_IDLE);
        assert!(what.contains("completion never arrived"));
        let count = c.bus.read32(FATAL_COUNT);
        c.bus.write32(FATAL_COUNT, count + 1);
    }

    // Immediate/one-round/two-round completion (including high-only true),
    // both this deltas, live vtable/app/execution replacement, all call-site
    // unwinds, real native VBlank owner completion, and bounded stuck wait.
    #[test]
    fn wait_for_render_idle_boundary() {
        fakes::boundary_mapped(
            new_wait,
            48,
            &|c, seed| {
                graphics_fixture(c, seed, WAIT_IDLE);
                c.bus.write32(BUSY_QUERIES, seed / 12 % 3);
                c.bus
                    .write32(UNWIND, if seed % 12 == 11 { u32::MAX } else { seed % 12 });
            },
            call_contract,
            &[],
        );

        let mut c = difftest::fresh();
        graphics_fixture(&mut c, 0, WAIT_IDLE);
        c.bus.write32(HARDWARE_IDLE, 1);
        c.bus.write32(OBJECT + SWAP_STATE, 4);
        c.bus.write32(OBJECT + WAIT_COUNT, 2);
        c.bus.write32(OBJECT + VBLANK_COUNTER, 0);
        c.hooks.kick = complete_kick;
        c.hooks.event = render_event;
        c.next_event = c.cycles + 7;
        let app_global = difftest::GAME_GP + APP_GLOBAL_GP;
        assert!(wait_for_render_idle(&mut c, OBJECT, app_global).is_ok());
        assert_eq!(c.bus.read32(EVENT_COUNT), 2);
        assert_eq!(c.bus.read32(QUERIES), 3);
        assert_eq!(c.bus.read32(OBJECT + BUFFER_STATES), 0);

        graphics_fixture(&mut c, 0, WAIT_IDLE);
        c.bus.write32(STUCK, 1);
        c.hooks.fatal = wait_fatal;
        c.next_event = u64::MAX;
        assert!(wait_for_render_idle(&mut c, OBJECT, app_global).is_err());
        assert_eq!(c.bus.read32(FATAL_COUNT), 1);
    }

    fn new_snapshot(c: &mut Cpu) {
        capture(c, snapshot_texture_table_a);
    }

    // Actual snapshot-slot implementation, both delta signs, nonzero high
    // argument lanes, copied live texture words, and unwind after mutation.
    #[test]
    fn snapshot_texture_table_boundary() {
        fakes::boundary_mapped(
            new_snapshot,
            32,
            &|c, seed| {
                graphics_fixture(c, seed, 0x0036_9ff8);
                c.bus
                    .write32(UNWIND, if seed / 2 % 2 == 0 { u32::MAX } else { 0 });
            },
            call_contract,
            &[],
        );
    }

    /// To the event or a scanline a poll, `pc` put back after an event, the halt after sixty
    /// frames.
    #[test]
    fn advance_render_wait_stops_at_each_event() {
        use crate::waits::testing::{LINE, NEVER, watch};
        let poll = |c: &mut Cpu, most: u32| {
            let started = c.now();
            (1..=most)
                .take_while(|&n| advance_render_wait(c, started, n).is_ok())
                .count()
        };
        let mut c = difftest::fresh();
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            40_000,
            |_, _| {},
            |c| {
                assert_eq!(poll(c, 6), 6);
            },
        );
        assert_eq!(w.events, [(40_000, 0x1234), (80_000, 0x1234)]);
        assert_eq!((w.halts.len(), w.end.1), (0, 0x1234));
        let w = watch(
            &mut c,
            NEVER,
            |_, _| {},
            |c| {
                assert_eq!(poll(c, u32::MAX), 263 * 60);
            },
        );
        assert_eq!(w.halts.len(), 1);
        assert_eq!((w.halts[0].0, w.halts[0].1), (263 * 60 * LINE, WAIT_IDLE));
        // An event always due: the count of polls is the bound.
        let w = watch(
            &mut c,
            0,
            |_, _| {},
            |c| {
                assert_eq!(poll(c, u32::MAX), 999_999);
            },
        );
        assert_eq!((w.events.len(), w.halts.len()), (999_999, 1));
        assert_eq!((w.halts[0].0, w.halts[0].1), (999_999, WAIT_IDLE));
    }
}
