//! `misc_5` (misc), native (cluster n32, list `list-n32-misc-misc-5`): the PATH music tick,
//! the pad DMA buffer getter and the EA timer 1 compare-interrupt handler.
//!
//! Guest state stays in RAM at its real layout through named offsets. Calls into code that is
//! still register-level stay `gcall`s by address, so the call logs match the old bodies'. Floats:
//! none. Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and event back-edge delivery timing (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due). Kernel
//! services: none.
//!
//! Held (not installed; Rule 4, legacy callee-written scratch read back):
//! - `tanf` (0x0040d588): `__ieee754_rem_pio2f` (0x0040e878) writes the two reduced floats
//!   `y[0]`, `y[1]` at `frame+0x00..frame+0x07`, read back into `f12`/`f13` for
//!   `__kernel_tanf` (0x0040f5a8). Frontier: `frame+0x00..frame+0x07`.
//! - `ComputerActorRider_CruiseChaseRider` (0x00100f88): `ComputerActorRider_GetSteerTarget`
//!   (0x00100610) writes the 16-byte steering target at `frame+0x00..frame+0x0f`, passed on to
//!   `ComputerActorRider_ComputeSteer` (0x00100348) as `a1`; `ComputerActorRider_SelectTargetRider`
//!   (0x0010bd10) writes the selector word at `frame+0x24..frame+0x27`, read back after the call.
//!   Frontier: `frame+0x00..frame+0x0f` and `frame+0x24..frame+0x27`. (The five
//!   `ComputerActorRider_FindJumpMarker` outputs at `frame+0x10..frame+0x23` are never read back
//!   or passed on.)
//! - `ComputerActorRider_FindBoardPressMarker` (0x0010bbf8): the course-query virtual slot
//!   (`vt+0x8`, called with `a1 = sp`) writes up to 12 0x10-byte marker records at
//!   `frame+0x00..frame+0xbf`, read back by the scan loop. Frontier: `frame+0x00..frame+0xbf`.
//! - `WScriptFn_GetObjectSlot32` (0x003019c8): `EA_MemCopy` (0x003e6574) writes the 12-byte
//!   default-argument buffer at `frame+0x10..frame+0x1b`, then the body writes argument slots into
//!   it and reads the object id (`frame+0x10`) and time (`frame+0x14`) back.
//!   Frontier: `frame+0x10..frame+0x1b`.
//! - `expf` (0x0040d758): the `struct exception` at `frame+0x00..frame+0x23` is passed to legacy
//!   `matherr` (0x0040f878), which may update `retval` (`frame+0x18..frame+0x1f`) and `err`
//!   (`frame+0x20..frame+0x23`), both read back after the call. Frontier: `frame+0x00..frame+0x23`.

use crate::abi::{arg, set_ret};
use crate::call::{gcall, Unwound};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- PATH_Update (0x003d5128). ----------------------------------------------------------------

/// PATH state bytes and words.
const PATH_STATE: u32 = 0x0044_f420;
const PATH_READY: u32 = 0x0044_f42c;
const PATH_LOCKED: u32 = 0x0044_f42d;
const PATH_CURRENT: u32 = 0x0044_f430;
const PATH_MODE: u32 = 0x0044_f434;
const PATH_TIME: u32 = 0x0044_f438;
/// The four PATH players, 0x928 bytes each; `+0x30` its handle, `+0x34` its active word.
const PATH_PLAYERS: u32 = 0x0051_7610;
const PATH_PLAYER_SIZE: u32 = 0x928;
const PATH_PLAYER_HANDLE: u32 = 0x30;
const PATH_PLAYER_ACTIVE: u32 = 0x34;
const PATH_PLAYER_COUNT: u32 = 4;
/// The loop back-edge head.
const PATH_PLAYER_LOOP_HEAD: u32 = 0x003d_51d8;

const PATH_PLAT_GET_TIME_MS: u32 = 0x002a_f370;
const PATH_PLAT_REFRESH_STATUS: u32 = 0x002a_efa8;
const PATH_SELECT_MASTER_TRACK: u32 = 0x003d_4b00;
const PATH_UPDATE_TRACKS: u32 = 0x003d_4f10;

/// `void PATH_Update(char mode)` (0x3d5128): the PATH music player's tick. When PATH is not
/// locked (`0x44f42d` == 0), initialised (`0x44f42c` != 0) and idle (`0x44f430` == 0), record
/// `mode`, mark the player busy, sample the time in ms, refresh the platform streams, then for
/// each of the four active players (`+0x34`) make it current (state at `0x44f420`, current = its
/// handle at `+0x30`) and with a nonzero handle select its master track and update its tracks.
/// Finally refresh the platform streams with reset (`a0 = 1`) and clear current and state. The
/// live `v0` value of the old body's early exits and of the final call is preserved.
pub fn path_update(c: &mut Cpu, mode: u8) -> R<u64> {
    let locked = c.lbu(PATH_LOCKED);
    if locked != 0 {
        return Ok(locked);
    }
    let ready = c.lbu(PATH_READY);
    if ready == 0 {
        return Ok(0x0045_0000);
    }
    let current = c.lw(PATH_CURRENT);
    if current != 0 {
        return Ok(current);
    }
    c.sb(PATH_MODE, mode as u64);
    c.sw(PATH_CURRENT, 0xffff_ffff);
    let _ = gcall(c, PATH_PLAT_GET_TIME_MS, [mode as u32])?;
    let time = c.g[V0][0] as u32;
    c.sw(PATH_TIME, time as u64);
    let _ = gcall(c, PATH_PLAT_REFRESH_STATUS, [0u32])?;
    let mut index = 0u32;
    loop {
        let offset = index.wrapping_mul(PATH_PLAYER_SIZE);
        let base = PATH_PLAYERS.wrapping_add(offset);
        let active = c.lw(base.wrapping_add(PATH_PLAYER_ACTIVE)) != 0;
        let current_now = c.lw(PATH_CURRENT);
        if active {
            if current_now == 0 {
                c.sw(PATH_CURRENT, 0xffff_ffff);
            }
            let handle = if index < PATH_PLAYER_COUNT {
                let handle = c.lw(base.wrapping_add(PATH_PLAYER_HANDLE)) as u32;
                c.sw(PATH_STATE, base as u64);
                c.sw(PATH_CURRENT, handle as u64);
                handle
            } else {
                if index != u32::MAX {
                    c.sw(PATH_CURRENT, 0);
                }
                c.lw(PATH_CURRENT) as u32
            };
            if handle != 0 {
                gcall(c, PATH_SELECT_MASTER_TRACK, [handle])?;
                gcall(c, PATH_UPDATE_TRACKS, [handle])?;
            }
        }
        index = index.wrapping_add(1) & 0xff;
        if index < PATH_PLAYER_COUNT {
            if event_due(c) {
                deliver_event_here(c, PATH_PLAYER_LOOP_HEAD);
            }
        } else {
            let _ = gcall(c, PATH_PLAT_REFRESH_STATUS, [1u32])?;
            c.sw(PATH_CURRENT, 0);
            c.sw(PATH_STATE, 0);
            return Ok(c.g[V0][0]);
        }
    }
}

fn a_path_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mode = arg(c, 0) as u8;
    if let Ok(v) = path_update(c, mode) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- libpad_GetDmaBuffer (0x003ff9a8). --------------------------------------------------------

/// The pad port table: `0x70` bytes per port, `0x1c` per slot, a pointer to the slot's buffer.
const PAD_PORTS: u32 = 0x0052_6250;
const PAD_PORT_SIZE: u32 = 0x70;
const PAD_SLOT_SIZE: u32 = 0x1c;
/// The two 0x80-byte halves' frame counters inside a 0x100-byte DMA buffer.
const PAD_FIRST_COUNTER: u32 = 0x58;
const PAD_SECOND_COUNTER: u32 = 0xd8;
const PAD_HALF_SIZE: u32 = 0x80;
const SYNC_DCACHE: u32 = 0x0042_4698;

/// `u8* libpad_GetDmaBuffer(int port, int slot)` (0x3ff9a8): look up the slot's buffer pointer
/// at `PAD_PORTS + port*0x70 + slot*0x1c`, write it back from the data cache with `SyncDCache(buf,
/// buf+0xff)`, and answer the buffer or its second 0x80-byte half according to whether the first
/// half's frame counter (`+0x58`) is signed-less than the second half's (`+0xd8`).
pub fn libpad_get_dma_buffer(c: &mut Cpu, port: u32, slot: u32) -> R<u32> {
    let offset = port
        .wrapping_mul(PAD_PORT_SIZE)
        .wrapping_add(slot.wrapping_mul(PAD_SLOT_SIZE));
    let buf = c.lw(PAD_PORTS.wrapping_add(offset)) as u32;
    gcall(c, SYNC_DCACHE, [buf, buf.wrapping_add(0xff)])?;
    let first = c.lw(buf.wrapping_add(PAD_FIRST_COUNTER));
    let second = c.lw(buf.wrapping_add(PAD_SECOND_COUNTER));
    let shift = if (first as i64) < (second as i64) {
        PAD_HALF_SIZE
    } else {
        0
    };
    Ok(buf.wrapping_add(shift))
}

fn a_libpad_get_dma_buffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let port = arg(c, 0);
    let slot = arg(c, 1);
    if let Ok(v) = libpad_get_dma_buffer(c, port, slot) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- EATimer_Rcnt1Handler (0x003e4db8). -------------------------------------------------------

/// EE timer 1 registers.
const T1_COUNT: u32 = 0x1000_0800;
const T1_MODE: u32 = 0x1000_0810;
const T1_COMP: u32 = 0x1000_0820;
/// T1_MODE: clear the compare interrupt flag (write 1).
const T1_MODE_EQUF: u64 = 0x400;

/// EA timer state: the 8 tick callbacks, tick counters, period (halfword) and callback flag.
const EATIMER_CALLBACKS: u32 = 0x0045_0da8;
const EATIMER_TICKS: u32 = 0x0045_0dcc;
const EATIMER_TICKS2: u32 = 0x0045_0dd0;
const EATIMER_PERIOD: u32 = 0x0045_0de0;
const EATIMER_IN_CALLBACK: u32 = 0x0045_0de4;
const EATIMER_CALLBACK_COUNT: u32 = 8;
/// The callback loop back-edge head.
const EATIMER_LOOP_HEAD: u32 = 0x003e_4e48;

/// `int EATimer_Rcnt1Handler(void)` (0x3e4db8): the timer 1 compare interrupt. Advance the
/// compare value by the period relative to the current count, reset the count, acknowledge the
/// interrupt (`T1_MODE |= 0x400`), bump both tick counters, run each of the 8 registered
/// callbacks with the in-callback flag set, re-enable interrupts and return 0.
pub fn ea_timer_rcnt1_handler(c: &mut Cpu) -> R<()> {
    let period = c.lhu(EATIMER_PERIOD) as u32;
    let compare = c.lw(T1_COMP) as u32;
    let count = c.lw(T1_COUNT) as u32;
    let next = period.wrapping_add(compare).wrapping_sub(count);
    c.sw(T1_COMP, next as i32 as i64 as u64);
    c.sw(T1_COUNT, 0);
    let mode = c.lw(T1_MODE) | T1_MODE_EQUF;
    c.sw(T1_MODE, mode);
    for t in [EATIMER_TICKS, EATIMER_TICKS2] {
        let n = c.lw(t) as u32;
        c.sw(t, ssx3_ee_rt::cpu::sx(n.wrapping_add(1)));
    }
    let mut slot = EATIMER_CALLBACKS;
    for i in 0..EATIMER_CALLBACK_COUNT {
        let callback = c.lw(slot) as u32;
        if callback != 0 {
            c.sw(EATIMER_IN_CALLBACK, 1);
            gcall(c, callback, [T1_COUNT, T1_COMP, T1_MODE, count])?;
            c.sw(EATIMER_IN_CALLBACK, 0);
        }
        slot = slot.wrapping_add(4);
        if i + 1 < EATIMER_CALLBACK_COUNT && event_due(c) {
            deliver_event_here(c, EATIMER_LOOP_HEAD);
        }
    }
    c.ei();
    Ok(())
}

fn a_ea_timer_rcnt1_handler(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if ea_timer_rcnt1_handler(c).is_ok() {
        set_ret(c, 0);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_5128, a_path_update, "PATH_Update"),
    (0x003f_f9a8, a_libpad_get_dma_buffer, "libpad_GetDmaBuffer"),
    (
        0x003e_4db8,
        a_ea_timer_rcnt1_handler,
        "EATimer_Rcnt1Handler",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_5`).
    const GATE: u32 = DATA + 0x4950;
    const MAGIC: u32 = 0x5e32_0026;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const RESULT_PC: u32 = FX + 8;
    const CFG_UNWIND: u32 = FX + 0x10;
    const BUF: u32 = FX + 0x1000;

    const ENTRY_PATH_UPDATE: u32 = 0x003d_5128;
    const ENTRY_LIBPAD_GET_DMA_BUFFER: u32 = 0x003f_f9a8;
    const ENTRY_EA_TIMER_RCNT1_HANDLER: u32 = 0x003e_4db8;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(CFG_UNWIND, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn unwind_if_armed(c: &mut Cpu, target: u32) {
        if c.bus.read32(CFG_UNWIND) == target {
            c.pc = 0xdead_0000;
        }
    }

    // --- PATH_Update gated fakes. ----------------------------------------------------------------

    fn fake_path_time(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_path_time),
                ssx3_ee::s08::f_002af370__generated,
            );
        }
        fakes::fake_call(c, PATH_PLAT_GET_TIME_MS);
        unwind_if_armed(c, PATH_PLAT_GET_TIME_MS);
    }

    fn fake_path_refresh(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_path_refresh),
                ssx3_ee::s08::f_002aefa8__generated,
            );
        }
        fakes::fake_call(c, PATH_PLAT_REFRESH_STATUS);
        unwind_if_armed(c, PATH_PLAT_REFRESH_STATUS);
    }

    fn fake_path_select(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_path_select),
                ssx3_ee::s14::f_003d4b00__generated,
            );
        }
        fakes::fake_call(c, PATH_SELECT_MASTER_TRACK);
        unwind_if_armed(c, PATH_SELECT_MASTER_TRACK);
    }

    fn fake_path_tracks(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_path_tracks),
                ssx3_ee::s14::f_003d4f10__generated,
            );
        }
        fakes::fake_call(c, PATH_UPDATE_TRACKS);
        unwind_if_armed(c, PATH_UPDATE_TRACKS);
    }

    fn arm_path(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF370),
            fake_path_time,
            fakes::prev_cell(fake_path_time),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AEFA8),
            fake_path_refresh,
            fakes::prev_cell(fake_path_refresh),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D4B00),
            fake_path_select,
            fakes::prev_cell(fake_path_select),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D4F10),
            fake_path_tracks,
            fakes::prev_cell(fake_path_tracks),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn old_path_update(c: &mut Cpu) {
        ssx3_ee::s14::f_003d5128__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    fn new_path_update(c: &mut Cpu) {
        a_path_update(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    // Branches reached: locked byte nonzero (skip), not ready (skip), current nonzero (skip),
    // and the full tick path with all players inactive, active players with zero and nonzero
    // handles, the in-loop current == 0 refill, both platform refreshes (a0 = 0 and a0 = 1), and
    // gated-callee unwinds (seed % 16 == 15). Unreachable: the `index < 4` false arm and the
    // index == -1 arm (index is always 0..3), and the loop back-edge event (60 Hz fixtures never
    // make an event due).
    #[test]
    fn path_update_boundary() {
        fakes::boundary(old_path_update, new_path_update, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_PATH_UPDATE);
            arm_path(c);
            fill(c, &mut r, 0x0044_f410, 0x10);
            fill(c, &mut r, PATH_PLAYERS, 0x928);
            let mode = match seed % 6 {
                0 => 0,
                1 => 0xff,
                2 => 0x42,
                _ => r.next_u32() as u8,
            };
            let category = seed % 10;
            let (locked, ready, current, actives): (u8, u8, u32, [(bool, u32); 4]) = match category
            {
                0 => (1, 1, 0, [(false, 0); 4]),
                1 => (0, 0, 0, [(false, 0); 4]),
                2 => (0, 1, r.next_u32() | 1, [(false, 0); 4]),
                3 => (0, 1, 0, [(false, 0); 4]),
                4 => (
                    0,
                    1,
                    0,
                    [(true, 0), (true, 0x1111_1111), (false, 0), (false, 0)],
                ),
                5 => (
                    0,
                    1,
                    0,
                    [
                        (false, 0),
                        (true, 0x2222_2222),
                        (true, 0),
                        (true, 0x8000_0000),
                    ],
                ),
                6 => (
                    0,
                    1,
                    0,
                    [
                        (true, 0xdead_beef),
                        (true, 0),
                        (true, 0x7fff_ffff),
                        (true, r.next_u32()),
                    ],
                ),
                7 => (
                    0,
                    1,
                    0,
                    [
                        (true, r.next_u32()),
                        (false, 0),
                        (true, r.next_u32()),
                        (true, 0),
                    ],
                ),
                8 => (
                    0,
                    1,
                    0,
                    [
                        (false, 0),
                        (true, r.next_u32()),
                        (false, 0),
                        (true, r.next_u32()),
                    ],
                ),
                _ => (
                    0,
                    1,
                    0,
                    [
                        (true, r.next_u32()),
                        (true, r.next_u32()),
                        (true, r.next_u32()),
                        (true, r.next_u32()),
                    ],
                ),
            };
            c.bus.write8(PATH_READY, ready);
            c.bus.write8(PATH_LOCKED, locked);
            c.bus.write32(PATH_CURRENT, current);
            for (i, (active, handle)) in actives.into_iter().enumerate() {
                let base = PATH_PLAYERS + i as u32 * PATH_PLAYER_SIZE;
                c.bus.write32(base + PATH_PLAYER_ACTIVE, active as u32);
                c.bus.write32(base + PATH_PLAYER_HANDLE, handle);
            }
            if seed % 16 == 15 {
                c.bus.write32(CFG_UNWIND, PATH_PLAT_GET_TIME_MS);
            }
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | mode as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- libpad_GetDmaBuffer gated fake. ---------------------------------------------------------

    fn fake_sync_dcache(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_sync_dcache),
                ssx3_ee::s15::f_00424698__generated,
            );
        }
        fakes::fake_call(c, SYNC_DCACHE);
        unwind_if_armed(c, SYNC_DCACHE);
    }

    fn arm_sync(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424698),
            fake_sync_dcache,
            fakes::prev_cell(fake_sync_dcache),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn old_libpad_get_dma_buffer(c: &mut Cpu) {
        ssx3_ee::s15::f_003ff9a8__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    fn new_libpad_get_dma_buffer(c: &mut Cpu) {
        a_libpad_get_dma_buffer(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    // Branches reached: all four port/slot index products; SyncDCache normal and unwind
    // (seed % 16 == 7); the counter comparison first < second (including negative < positive and
    // -1 < 0), equal, first > second, and positive > negative, giving both halves. Unreachable:
    // none.
    #[test]
    fn libpad_get_dma_buffer_boundary() {
        fakes::boundary(
            old_libpad_get_dma_buffer,
            new_libpad_get_dma_buffer,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_LIBPAD_GET_DMA_BUFFER);
                arm_sync(c);
                let port = seed % 2;
                let slot = (seed / 2) % 2;
                let buf = BUF + 0x10 * (r.next_u32() % 8);
                fill(c, &mut r, BUF, 0x100);
                fill(c, &mut r, PAD_PORTS, 0x100);
                c.bus
                    .write32(PAD_PORTS + port * PAD_PORT_SIZE + slot * PAD_SLOT_SIZE, buf);
                let (low, high) = match seed % 8 {
                    0 => (0u32, 0u32),
                    1 => (1, 2),
                    2 => (2, 1),
                    3 => (0xffff_ffff, 0),
                    4 => (0, 0xffff_ffff),
                    5 => (0x8000_0000, 0x7fff_ffff),
                    6 => (0x7fff_ffff, 0x8000_0000),
                    _ => (r.next_u32(), r.next_u32()),
                };
                c.bus.write32(buf + PAD_FIRST_COUNTER, low);
                c.bus.write32(buf + PAD_SECOND_COUNTER, high);
                if seed % 16 == 7 {
                    c.bus.write32(CFG_UNWIND, SYNC_DCACHE);
                }
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | port as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | slot as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- EATimer_Rcnt1Handler. ------------------------------------------------------------------

    fn old_ea_timer_rcnt1_handler(c: &mut Cpu) {
        ssx3_ee::s14::f_003e4db8__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    fn new_ea_timer_rcnt1_handler(c: &mut Cpu) {
        a_ea_timer_rcnt1_handler(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    // Branches reached: empty, alternating, single and full callback tables (the callback-nonzero
    // and callback-zero arms of all 8 iterations); period/compare/count wrap and zero; T1_MODE
    // with and without 0x400; tick counters at 0 and 0xffffffff. Unreachable: the callback unwind
    // (the fixture callbacks are fake and never unwind), and the loop back-edge event (60 Hz
    // fixtures never make an event due).
    #[test]
    fn ea_timer_rcnt1_handler_boundary() {
        fakes::boundary(
            old_ea_timer_rcnt1_handler,
            new_ea_timer_rcnt1_handler,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_EA_TIMER_RCNT1_HANDLER);
                fill(c, &mut r, 0x0045_0da0, 0x14);
                let period = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff,
                    3 => r.next_u32() as u16,
                    _ => seed as u16,
                };
                let compare = r.next_u32();
                let count = match seed % 4 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => r.next_u32() & 0xffff,
                    _ => r.next_u32(),
                };
                // Keep timer 1's count-enable bit (T1_MODE 0x80) clear: the generated
                // body charges 36 cycles before reading T1_COUNT and native code charges
                // none, so a running timer would make the count depend on old cycle
                // accounting. The handler's ack/preserve branches (0x400 and the other
                // low bits) stay exercised.
                let mode = match seed % 2 {
                    0 => r.next_u32() & !0x400,
                    _ => r.next_u32() | 0x400,
                } & !0x80;
                let ticks = match seed % 3 {
                    0 => 0xffff_ffff,
                    1 => 0,
                    _ => r.next_u32(),
                };
                let ticks2 = match seed % 3 {
                    0 => 0xffff_ffff,
                    1 => 0,
                    _ => r.next_u32(),
                };
                c.bus.write16(EATIMER_PERIOD, period);
                c.bus.write32(T1_COMP, compare);
                c.bus.write32(T1_COUNT, count);
                c.bus.write32(T1_MODE, mode);
                c.bus.write32(EATIMER_TICKS, ticks);
                c.bus.write32(EATIMER_TICKS2, ticks2);
                c.bus.write32(EATIMER_IN_CALLBACK, r.next_u32());
                for i in 0..8u32 {
                    let cb = match seed % 8 {
                        0 => 0,
                        1 => fakes::FAKE + 0x10 * i,
                        2 => {
                            if i % 2 == 0 {
                                fakes::FAKE + 0x10 * i
                            } else {
                                0
                            }
                        }
                        3 => {
                            if i == 0 {
                                fakes::FAKE + 0x10 * i
                            } else {
                                0
                            }
                        }
                        4 => {
                            if i == 7 {
                                fakes::FAKE + 0x10 * i
                            } else {
                                0
                            }
                        }
                        _ => {
                            if r.next_u32() % 3 == 0 {
                                0
                            } else {
                                fakes::FAKE + 0x10 * i
                            }
                        }
                    };
                    c.bus.write32(EATIMER_CALLBACKS + 4 * i, cb);
                }
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }
}
