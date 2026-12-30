//! `src/movie/movieplayer.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-movie-movieplayer-1`): the memory-card manager (`MCManager`, the C++ name is
//! `cMCOverlayManager`): its global, the card object's forwarders, the per-state handlers that
//! wait for the movie player, and the per-frame update.
//!
//! The manager stays in guest RAM where the register-level code still reads it, through named
//! offsets (see [`mgr`]): the callbacks (`+0x6c`, `+0x84`, `+0x98`, `+0x9c`, plain C function
//! pointers without arguments), the card object (`+0x434`, a class with a gcc 2.9x vtable at
//! `+0`) and the state notifier (`+0x748`, a vtable-like table whose slot 1 requests a state and
//! slot 2 destroys). Virtual calls are `gvcall`s; the callbacks and the functions of this file or
//! of other units are `gcall`s by address (also the ones of this file that call each other, so the
//! call logs match the old bodies').
//!
//! Where the old body leaves an argument register set for a virtual call (the card object itself
//! in `a1`, the incoming `a1`..`a3` of `ReadSaveBySlot`, `EndOperation`'s `v` for
//! `EndProgress`), it is passed on. The callbacks take no arguments in the C++; the old bodies
//! left whatever the previous call left in `a0`, which is not reproduced.
//!
//! `MCManager_Update` keeps the tick-rate conversion of the old port (the states count 60 Hz
//! frames, `tick::frame60_due`) and the `SSX3_SHORT_MEMCARD_SCREENS` cap on the waits.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the scratch values
//! the old bodies left in registers (the delay-slot `a1` of `OnCardScanned`, the leftover
//! `a0` of the callbacks), the `f0`/`f1` leftovers of `CreateCard`.

/// `cPS2MemCard_Create()`: the new card object.
#[cfg(test)]
const PS2_MEMCARD_CREATE: u32 = 0x002c_22c8;
/// `cUStr_FromAscii(dst, ascii)` (wide string from an ASCII literal).
#[cfg(test)]
const USTR_FROM_ASCII: u32 = 0x002c_2540;
/// `MCManager_SetStateNoCard(self)`.
#[cfg(test)]
const SET_STATE_NO_CARD: u32 = 0x0023_eb50;
/// `MCManager_Reset(self)`.
#[cfg(test)]
const RESET: u32 = 0x0023_fb58;
/// `MCManager_FinishLoad(self)`.
#[cfg(test)]
const FINISH_LOAD: u32 = 0x0024_1240;
/// `MCManager_CardSetState1E(self)`.
#[cfg(test)]
const CARD_SET_STATE_1E: u32 = 0x0023_ca70;
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::guest_struct::GuestField;
use ssx3_game_base::race::{CurtainInView, OcclusionMan};
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `cPS2MemCard_Destroy(card)`.
#[cfg(test)]
const PS2_MEMCARD_DESTROY: u32 = 0x002c_2300;
/// `MCManager_UpdateStates(self)` (the state machine, update step 0).
#[cfg(test)]
const UPDATE_STATES: u32 = 0x0023_d7d8;
/// `MCManager_UpdateMode1(self)` (update step 1).
#[cfg(test)]
const UPDATE_MODE1: u32 = 0x0023_d660;
/// `MCManager_EndOperation(self, v)`.
#[cfg(test)]
const END_OPERATION: u32 = 0x0023_ea30;
/// `MCManager_EndProgress(self, v)`.
#[cfg(test)]
const END_PROGRESS: u32 = 0x0024_1180;
/// `MCManager_OnOperationDone(self)`.
#[cfg(test)]
const ON_OPERATION_DONE: u32 = 0x0023_ea90;
/// `MCManager_OnCardScanned(self)`.
#[cfg(test)]
const ON_CARD_SCANNED: u32 = 0x0024_1fd0;
/// `MCManager_ReturnToSlotState(self)`.
#[cfg(test)]
const RETURN_TO_SLOT_STATE: u32 = 0x0024_2050;
/// `MCManager_SetSlot(self, slot)`.
#[cfg(test)]
const SET_SLOT: u32 = 0x0023_fb18;
/// `MCManager_RefreshSlot(self)`.
#[cfg(test)]
const REFRESH_SLOT: u32 = 0x0023_fae0;

// --- Guest data. -------------------------------------------------------------------------------

/// Globals, as `gp` (`0x4a30f0`) plus the old bodies' offsets.
/// `MCManager *D_004A2C74` (`gp - 0x47c`): the global manager.
const MANAGER_PTR: u32 = 0x004a_2c74;
/// `D_004A2C78` (`gp - 0x478`): set while a save is in progress.
const SAVE_ACTIVE: u32 = 0x004a_2c78;
/// `gp - 0x5128`: the card download timer step (a float).
const TIMER_STEP: u32 = 0x0049_dfc8;
/// The bits of 1.0f.
const ONE: u32 = 0x3f80_0000;

/// `MCManager` fields.
mod mgr {
    /// Callback returning whether the operation finished (`int (*)()`).
    pub const CB_DONE: u32 = 0x6c;
    /// Callback returning whether a retry is wanted.
    pub const CB_RETRY: u32 = 0x84;
    /// Callback run when the card was scanned.
    pub const CB_SCANNED: u32 = 0x98;
    /// Callback run when the card check found nothing.
    pub const CB_NO_CARD: u32 = 0x9c;
    /// The operation (progress) flag.
    pub const OPERATION: u32 = 0xbc;
    pub const FLAG_C0: u32 = 0xc0;
    pub const FLAG_C4: u32 = 0xc4;
    pub const FLAG_C8: u32 = 0xc8;
    /// The save/load destination or name word.
    pub const DEST: u32 = 0xe8;
    /// The wait counter of the states, in updates.
    pub const WAIT: u32 = 0x108;
    /// The download timer (`+0x110` 1.0, `+0x114` the step) and the download state.
    pub const DOWNLOAD_STATE: u32 = 0x104;
    pub const DOWNLOAD_ONE: u32 = 0x110;
    pub const DOWNLOAD_STEP: u32 = 0x114;
    /// Whether the movie is playing.
    pub const PLAYING: u32 = 0x118;
    pub const FLAG_12C: u32 = 0x12c;
    /// The state of the state machine.
    pub const STATE: u32 = 0x130;
    /// Selects the update step: 0 the state machine, 1 mode 1, else nothing.
    pub const UPDATE_STEP: u32 = 0xb8;
    pub const SLOT: u32 = 0x428;
    /// The card object.
    pub const CARD: u32 = 0x434;
    /// The status word of the card scan.
    pub const STATUS: u32 = 0x43c;
    /// The slot-state dirty flag.
    pub const SLOT_DIRTY: u32 = 0x440;
    /// The state notifier.
    pub const NOTIFIER: u32 = 0x748;
}

/// Slots of the card object's vtable (`vt[k]`, 8 bytes each).
mod card_slot {
    /// `int busy()`: the card is busy with an operation.
    pub const BUSY: u32 = 0x58 / 8;
    /// `ReadSaveBySlot(slot, size, dest)`.
    pub const READ_SAVE: u32 = 0xe8 / 8;
    /// `SetState1E()`.
    pub const SET_STATE_1E: u32 = 0x100 / 8;
    /// `SetState18()`.
    pub const SET_STATE_18: u32 = 0x158 / 8;
    /// `StopPlayback()`.
    pub const STOP_PLAYBACK: u32 = 0x160 / 8;
    /// `int slotHasCard(slot)`.
    pub const SLOT_HAS_CARD: u32 = 0x1a0 / 8;
}

/// Slots of the notifier: 1 requests a state, 2 destroys the manager.
const NOTIFY_STATE: u32 = 1;
const NOTIFY_DESTROY: u32 = 2;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `manager->notifier->requestState(state)`.
fn request_state(c: &mut Cpu, this: u32, state: u32) -> R<()> {
    gvcall(c, this, mgr::NOTIFIER, NOTIFY_STATE, &[state])?;
    Ok(())
}

/// The card object's `busy()` (the old bodies pass the object itself on in `a1`): whether the
/// card is still busy.
fn card_busy(c: &mut Cpu, this: u32) -> R<bool> {
    let card = rd32(c, this + mgr::CARD);
    Ok(gvcall(c, card, 0, card_slot::BUSY, &[card])? != 0)
}

// --- The global and the card object. ----------------------------------------------------------

/// `bool MCManager_Exists(void)` (0x23c850): whether the global manager exists.
pub fn exists(c: &mut Cpu) -> bool {
    rd32(c, MANAGER_PTR) != 0
}

/// `void MCManager_Destroy(void)` (0x23c860): run the manager's destructor (notifier slot 2,
/// flag 3) and clear the global.
pub fn destroy(c: &mut Cpu) -> R<()> {
    let this = rd32(c, MANAGER_PTR);
    if this != 0 {
        gvcall(c, this, mgr::NOTIFIER, NOTIFY_DESTROY, &[3, this])?;
    }
    wr32(c, MANAGER_PTR, 0);
    Ok(())
}

/// `bool MCManager_IsIdle(this)` (0x23c898): whether the state is exactly 1.
pub fn is_idle(c: &mut Cpu, this: u32) -> bool {
    rd32(c, this + mgr::STATE) == 1
}

/// `bool MCManager_HasStatusError(this)` (0x23c8d0): whether the status word has a bit outside
/// `0x4 | 0x1e0`.
pub fn has_status_error(c: &mut Cpu, this: u32) -> bool {
    rd32(c, this + mgr::STATUS) & !(0x4 | 0x1e0) != 0
}

/// `void MCManager_ReadSaveBySlot(this, slot, size, dest)` (0x23ca28): have the card object read
/// the save of `slot` into `dest` (virtual call, the arguments passed on) and remember `dest`.
pub fn read_save_by_slot(c: &mut Cpu, this: u32, slot: u32, size: u32, dest: u32) -> R<()> {
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, card_slot::READ_SAVE, &[slot, size, dest])?;
    wr32(c, this + mgr::DEST, dest);
    Ok(())
}

/// `void MCManager_CardSetState1E(this)` (0x23ca70): the card object's slot `0x100`.
pub fn card_set_state_1e(c: &mut Cpu, this: u32) -> R<()> {
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, card_slot::SET_STATE_1E, &[card])?;
    Ok(())
}

/// `void MCManager_CardSetState18(this)` (0x23cc20): when the movie is playing, the card
/// object's slot `0x158`.
pub fn card_set_state18(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this + mgr::PLAYING) != 0 {
        let card = rd32(c, this + mgr::CARD);
        gvcall(c, card, 0, card_slot::SET_STATE_18, &[card])?;
    }
    Ok(())
}

/// `void MCManager_CreateCard(this)` (0x23d5a8): create the card object and reset the download
/// state (`+0x104` 0, `+0x110` 1.0, `+0x114` the timer step).
pub fn create_card(c: &mut Cpu, this: u32) -> R<()> {
    let card = ssx3_game_worldpainter::quadtree::call_c_ps2_mem_card_create(c)?;
    let step = rd32(c, TIMER_STEP);
    wr32(c, this + mgr::CARD, card);
    wr32(c, this + mgr::DOWNLOAD_STEP, step);
    wr32(c, this + mgr::DOWNLOAD_ONE, ONE);
    wr32(c, this + mgr::DOWNLOAD_STATE, 0);
    Ok(())
}

/// `void MCManager_DestroyCard(this)` (0x23d5e8): destroy the card object and forget it.
pub fn destroy_card(c: &mut Cpu, this: u32) -> R<()> {
    let card = rd32(c, this + mgr::CARD);
    ssx3_game_worldpainter::quadtree::call_c_ps2_mem_card_destroy(c, card)?;
    wr32(c, this + mgr::CARD, 0);
    Ok(())
}

// --- The per-frame update. --------------------------------------------------------------------

/// The states the `SSX3_SHORT_MEMCARD_SCREENS` option caps.
mod capped {
    /// Waits 90 updates, then enters state 3 (the real card check).
    pub const PRE_CHECK_WAIT: u32 = 0x02;
    /// Polls the card list that `SetState(6)` requested.
    pub const LIST_DIR: u32 = 0x06;
    /// Waits for the card and the rest of the 60-update hold of state 0x11.
    pub const SAVE_FINISH: u32 = 0x12;
    /// Waits for the card and the rest of the 60-update hold of state 0x20.
    pub const LOAD_FINISH: u32 = 0x21;
}

/// The longest these states wait with the option on: 0.25 s of updates.
const SHORT_CARD_WAIT_UPDATES: i32 = 15;

fn short_card_screens() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        ssx3_core::config::var("SSX3_SHORT_MEMCARD_SCREENS")
            .is_some_and(|v| !v.is_empty() && v != "0")
    })
}

/// The wait to use in `state`: capped in four of the states, unchanged elsewhere. Negative:
/// already expired, leave it.
fn short_card_wait(state: u32, count: i32) -> i32 {
    if matches!(
        state,
        capped::PRE_CHECK_WAIT | capped::LIST_DIR | capped::SAVE_FINISH | capped::LOAD_FINISH
    ) {
        count.min(SHORT_CARD_WAIT_UPDATES)
    } else {
        count
    }
}

/// Cap the manager's wait for the option, while the state machine is running.
fn shorten_card_wait(c: &mut Cpu, this: u32) {
    if rd32(c, this + mgr::UPDATE_STEP) != 0 {
        return;
    }
    let state = rd32(c, this + mgr::STATE);
    let wait = rd32(c, this + mgr::WAIT) as i32;
    let shortened = short_card_wait(state, wait);
    if shortened != wait {
        wr32(c, this + mgr::WAIT, shortened as u32);
    }
}

/// `void MCManager_Update(this)` (0x23d618): the manager's per-frame update; `+0xb8` selects the
/// step (0 the state machine, 1 mode 1, anything else nothing).
///
/// The states wait in 60 Hz frames (`+0x108`), so above 60 Hz the update runs once per
/// `rate / 60` ticks (`tick::frame60_due`, one clock per manager): the boot "Checking for memory
/// card" screen and the save and load messages stay up as long as at 60. Every call runs at 60.
/// With `SSX3_SHORT_MEMCARD_SCREENS=1`, states 2/6/0x12/0x21 wait at most 15 more updates.
pub fn update(c: &mut Cpu, this: u32) -> R<()> {
    if !tick::frame60_due(c, this, 0) {
        return Ok(());
    }
    if short_card_screens() {
        shorten_card_wait(c, this);
    }
    match rd32(c, this + mgr::UPDATE_STEP) {
        0 => {
            call_update_states(c, this)?;
        }
        1 => {
            call_update_mode1(c, this)?;
        }
        _ => {}
    }
    Ok(())
}

// --- The state handlers. ----------------------------------------------------------------------

/// `void MCManager_SetStateNoCard(this)` (0x23eb50): request state 4.
pub fn set_state_no_card(c: &mut Cpu, this: u32) -> R<()> {
    request_state(c, this, 4)
}

/// `void MCManager_State02(this)` (0x23e4f8): count the wait down; when it runs out, request
/// state 3 (the real card check).
pub fn state02(c: &mut Cpu, this: u32) -> R<()> {
    let wait = rd32(c, this + mgr::WAIT) as i32;
    wr32(c, this + mgr::WAIT, wait.wrapping_sub(1) as u32);
    if wait <= 0 {
        request_state(c, this, 3)?;
    }
    Ok(())
}

/// The shared body of `State35` and `State33`: when the card object is no longer busy, request
/// `state`.
fn request_when_idle(c: &mut Cpu, this: u32, state: u32) -> R<()> {
    if !card_busy(c, this)? {
        request_state(c, this, state)?;
    }
    Ok(())
}

/// `void MCManager_State35(this)` (0x23e2c8): when the card is idle, request state 0x33.
pub fn state35(c: &mut Cpu, this: u32) -> R<()> {
    request_when_idle(c, this, 0x33)
}

/// `void MCManager_State33(this)` (0x23e498): when the card is idle, request state 0x34.
pub fn state33(c: &mut Cpu, this: u32) -> R<()> {
    request_when_idle(c, this, 0x34)
}

/// `void MCManager_State36(this)` (0x23e320): when the card is idle, ask it whether the current
/// slot has a card: none: request state 2 and run the no-card callback; a card: scan it and run
/// the scanned callback.
pub fn state36(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    let card = rd32(c, this + mgr::CARD);
    let slot = rd32(c, this + mgr::SLOT);
    let has_card = gvcall(c, card, 0, card_slot::SLOT_HAS_CARD, &[slot, card])? != 0;
    if has_card {
        call_on_card_scanned(c, this)?;
        let cb = rd32(c, this + mgr::CB_SCANNED);
        gcall(c, cb, NO_ARGS)?;
    } else {
        request_state(c, this, 2)?;
        let cb = rd32(c, this + mgr::CB_NO_CARD);
        gcall(c, cb, NO_ARGS)?;
    }
    Ok(())
}

/// `void MCManager_State37(this)` (0x23e3c0): when the card is idle and the done callback says
/// so, request state 3.
pub fn state37(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    let cb = rd32(c, this + mgr::CB_DONE);
    if gcall(c, cb, NO_ARGS)? != 0 {
        request_state(c, this, 3)?;
    }
    Ok(())
}

/// `void MCManager_State38(this)` (0x23e428): when the card is idle and the done callback says
/// so, end the operation, clear `+0xc8` and return to the slot state.
pub fn state38(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    let cb = rd32(c, this + mgr::CB_DONE);
    if gcall(c, cb, NO_ARGS)? == 0 {
        return Ok(());
    }
    call_end_operation(c, this, 0)?;
    wr32(c, this + mgr::FLAG_C8, 0);
    call_return_to_slot_state(c, this)?;
    Ok(())
}

/// `void MCManager_State04_NoCard(this)` (0x23e820): when the card is idle: end the operation if
/// the done callback says so, else handle the operation as done if the retry callback says so.
pub fn state04_no_card(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    let done = rd32(c, this + mgr::CB_DONE);
    if gcall(c, done, NO_ARGS)? != 0 {
        call_end_operation(c, this, 0)?;
        return Ok(());
    }
    let retry = rd32(c, this + mgr::CB_RETRY);
    if gcall(c, retry, NO_ARGS)? != 0 {
        call_on_operation_done(c, this)?;
    }
    Ok(())
}

/// `void MCManager_EndOperation(this, v)` (0x23ea30): clear the save flag; if an operation is
/// running, clear it and end its progress (`v` passed on); then reset the flags, mark the slot
/// state dirty and request state 1.
pub fn end_operation(c: &mut Cpu, this: u32, v: u32) -> R<()> {
    let running = rd32(c, this + mgr::OPERATION);
    wr32(c, SAVE_ACTIVE, 0);
    if running != 0 {
        wr32(c, this + mgr::OPERATION, 0);
        call_end_progress(c, this, v)?;
    }
    wr32(c, this + mgr::FLAG_C0, 0);
    wr32(c, this + mgr::FLAG_C4, 0);
    wr32(c, this + mgr::SLOT_DIRTY, 1);
    request_state(c, this, 1)
}

/// `void MCManager_OnOperationDone(this)` (0x23ea90): an operation is running: clear the save
/// flag, stop the playback if the movie is playing, request state 2. Otherwise clear the dirty
/// flag and: with `+0x12c` set, reset and refresh the slot and request state 0x31; else scan the
/// card, or return to the slot state when the card status has an error.
pub fn on_operation_done(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this + mgr::OPERATION) != 0 {
        let playing = rd32(c, this + mgr::PLAYING);
        wr32(c, SAVE_ACTIVE, 0);
        if playing != 0 {
            let card = rd32(c, this + mgr::CARD);
            gvcall(c, card, 0, card_slot::STOP_PLAYBACK, &[card])?;
        }
        return request_state(c, this, 2);
    }
    let flag = rd32(c, this + mgr::FLAG_12C);
    wr32(c, this + mgr::SLOT_DIRTY, 0);
    if flag != 0 {
        call_set_slot(c, this, 0)?;
        call_refresh_slot(c, this)?;
        return request_state(c, this, 0x31);
    }
    if call_has_status_error(c, this)? == 0 {
        call_on_card_scanned(c, this)?;
    } else {
        call_return_to_slot_state(c, this)?;
    }
    Ok(())
}

use crate::ps2f::FpuF32;

// --- The state handlers, list 2. ---------------------------------------------------------------

/// `MCManager_SetMode(self, mode)`.
const SET_MODE: u32 = 0x0023_d570;
/// `MCManager_RequestCardInfo(self, slot)`.
#[cfg(test)]
const REQUEST_CARD_INFO: u32 = 0x0023_fb20;

/// More `MCManager` fields (the C++ names are not known: named by use).
mod mgr_more {
    /// Callback run when state 0x12 finishes.
    pub const CB_0C: u32 = 0x0c;
    /// Callbacks run by state 0x22 (`CB_28` after the request of state 0x23, `CB_2C` after 0x24).
    pub const CB_28: u32 = 0x28;
    pub const CB_2C: u32 = 0x2c;
    /// Callback run by state 0x26 after the operation ended.
    pub const CB_38: u32 = 0x38;
    /// Callback run by state 0x25 when nothing finished.
    pub const CB_68: u32 = 0x68;
    /// Callback of state 0xa: whether to flag the format as pending.
    pub const CB_88: u32 = 0x88;
    /// The save progress: words done and total (integers), and the fraction (a float).
    pub const PROGRESS_DONE: u32 = 0xe4;
    pub const PROGRESS_TOTAL: u32 = 0xf0;
    pub const PROGRESS_FRACTION: u32 = 0x10c;
    /// Set once state 0xc found the format finished.
    pub const FORMAT_PENDING: u32 = 0x338;
    /// The slot last asked about, and the pending request word (-1 when none).
    pub const REQUESTED_SLOT: u32 = 0x42c;
    pub const PENDING: u32 = 0x430;
    /// The slot whose card info `+0x43c`/`+0x440` describe.
    pub const SHOWN_SLOT: u32 = 0x444;
}

/// More slots of the card object's vtable.
mod card_more {
    /// `RequestInfo(slot)`.
    pub const REQUEST_INFO: u32 = 0x28 / 8;
    /// `int query48()`, `query248()`, `query250()`, `query1a8()`: card predicates.
    pub const QUERY_48: u32 = 0x48 / 8;
    pub const QUERY_248: u32 = 0x248 / 8;
    pub const QUERY_250: u32 = 0x250 / 8;
    pub const QUERY_1A8: u32 = 0x1a8 / 8;
}

/// A card predicate (virtual call, the card object itself in `a1`).
fn card_query(c: &mut Cpu, this: u32, slot: u32) -> R<bool> {
    let card = rd32(c, this + mgr::CARD);
    Ok(gvcall(c, card, 0, slot, &[card])? != 0)
}

/// A manager callback (a plain C function without arguments): its result.
fn callback(c: &mut Cpu, this: u32, off: u32) -> R<u32> {
    let f = rd32(c, this + off);
    gcall(c, f, NO_ARGS)
}

/// The shared body of `State05` (`v` 1) and `State15` (`v` 0): when the card is idle, end the
/// operation with `v` if the done callback says so, else handle the operation as done if the
/// retry callback says so.
fn end_or_done(c: &mut Cpu, this: u32, v: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        call_end_operation(c, this, v)?;
        return Ok(());
    }
    if callback(c, this, mgr::CB_RETRY)? != 0 {
        call_on_operation_done(c, this)?;
    }
    Ok(())
}

/// `void MCManager_State05(this)` (0x23eb80): as state 4, ending the operation with 1.
pub fn state05(c: &mut Cpu, this: u32) -> R<()> {
    end_or_done(c, this, 1)
}

/// `void MCManager_State15(this)` (0x23f1d8): as state 4, ending the operation with 0.
pub fn state15(c: &mut Cpu, this: u32) -> R<()> {
    end_or_done(c, this, 0)
}

/// `void MCManager_State0A_Format(this)` (0x23ef68): with no format pending, ask the card:
/// predicate `0x1a8` false requests state 4, predicate `0x48` true state 0xc, a pending
/// `+0xc4` (cleared here) state 0xb. Otherwise (and when none of those applied) end the
/// operation if the done callback says so, else let the `+0x88` callback set `+0xc4`.
pub fn state0a_format(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this + mgr_more::FORMAT_PENDING) == 0 {
        if !card_query(c, this, card_more::QUERY_1A8)? {
            return request_state(c, this, 4);
        }
        if card_query(c, this, card_more::QUERY_48)? {
            return request_state(c, this, 0xc);
        }
        if rd32(c, this + mgr::FLAG_C4) != 0 {
            wr32(c, this + mgr::FLAG_C4, 0);
            return request_state(c, this, 0xb);
        }
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        call_end_operation(c, this, 0)?;
        return Ok(());
    }
    if callback(c, this, mgr_more::CB_88)? != 0 {
        wr32(c, this + mgr::FLAG_C4, 1);
    }
    Ok(())
}

/// `void MCManager_State0B_Format(this)` (0x23f050): count the wait down; once it is not
/// positive and the card is idle, request state 0xc (predicate `0x48` true) or 0xd.
pub fn state0b_format(c: &mut Cpu, this: u32) -> R<()> {
    let wait = rd32(c, this + mgr::WAIT) as i32;
    wr32(c, this + mgr::WAIT, wait.wrapping_sub(1) as u32);
    if wait > 0 || card_busy(c, this)? {
        return Ok(());
    }
    let state = if card_query(c, this, card_more::QUERY_48)? {
        0xc
    } else {
        0xd
    };
    request_state(c, this, state)
}

/// `void MCManager_State0C(this)` (0x23f0f8): when the done callback says so, end the operation,
/// ask for the card info of the current slot and flag the format as pending.
pub fn state0c(c: &mut Cpu, this: u32) -> R<()> {
    if callback(c, this, mgr::CB_DONE)? != 0 {
        call_end_operation(c, this, 0)?;
        let slot = rd32(c, this + mgr::SLOT);
        call_request_card_info(c, this, slot)?;
        wr32(c, this + mgr_more::FORMAT_PENDING, 1);
    }
    Ok(())
}

/// `void MCManager_State14(this)` (0x23f150): when the card is idle, end the operation with 0
/// if the done callback says so; else if the retry callback says so, flag the operation, handle
/// it as done and clear the slot-state dirty flag.
pub fn state14(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        call_end_operation(c, this, 0)?;
        return Ok(());
    }
    if callback(c, this, mgr::CB_RETRY)? != 0 {
        wr32(c, this + mgr::OPERATION, 1);
        call_on_operation_done(c, this)?;
        wr32(c, this + mgr::SLOT_DIRTY, 0);
    }
    Ok(())
}

/// `void MCManager_State17(this)` (0x23f258): when the card is idle, handle the operation as
/// done if the retry callback says so, else end it with 0 if the done callback says so.
pub fn state17(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if callback(c, this, mgr::CB_RETRY)? != 0 {
        call_on_operation_done(c, this)?;
        return Ok(());
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        call_end_operation(c, this, 0)?;
    }
    Ok(())
}

/// `void MCManager_State13(this)` (0x23f2d8) and `State23` (0x23ffc0): request state 1.
pub fn state13(c: &mut Cpu, this: u32) -> R<()> {
    request_state(c, this, 1)
}

/// `void MCManager_State0E(this)` (0x23f3a0): when the card is idle, request state 0x14 if
/// predicate `0x248` is true, else 0xf.
pub fn state0e(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    let state = if card_query(c, this, card_more::QUERY_248)? {
        0x14
    } else {
        0xf
    };
    request_state(c, this, state)
}

/// `void MCManager_State0F_Save(this)` (0x23f438): when the card is idle: predicate `0x248`
/// false requests state 0x10; else predicate `0x250` true state 0x37, false state 0x14.
pub fn state0f_save(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    let state = if !card_query(c, this, card_more::QUERY_248)? {
        0x10
    } else if card_query(c, this, card_more::QUERY_250)? {
        0x37
    } else {
        0x14
    };
    request_state(c, this, state)
}

/// `void MCManager_State10_Save(this)` (0x23f4f8): the save progress fraction (done / total, as
/// PS2 floats, to `+0x10c`); then predicate `0x248` true ends the progress with 1, false
/// requests state 0x11.
pub fn state10_save(c: &mut Cpu, this: u32) -> R<()> {
    let done = FpuF32::from_i32(rd32(c, this + mgr_more::PROGRESS_DONE) as i32);
    let total = FpuF32::from_i32(rd32(c, this + mgr_more::PROGRESS_TOTAL) as i32);
    wr32(c, this + mgr_more::PROGRESS_FRACTION, done.div(total).0);
    if card_query(c, this, card_more::QUERY_248)? {
        call_end_progress(c, this, 1)?;
        Ok(())
    } else {
        request_state(c, this, 0x11)
    }
}

/// `void MCManager_RefreshSlot(this)` (0x23fae0): when the slot changed since the card info was
/// last asked for, remember it and clear the status and dirty words; ask for the card info.
pub fn refresh_slot(c: &mut Cpu, this: u32) -> R<()> {
    let slot = rd32(c, this + mgr::SLOT);
    if rd32(c, this + mgr_more::SHOWN_SLOT) != slot {
        wr32(c, this + mgr_more::SHOWN_SLOT, slot);
        wr32(c, this + mgr::STATUS, 0);
        wr32(c, this + mgr::SLOT_DIRTY, 0);
    }
    let slot = rd32(c, this + mgr::SLOT);
    call_request_card_info(c, this, slot)?;
    Ok(())
}

/// `void MCManager_RequestCardInfo(this, slot)` (0x23fb20): remember the slot and ask the card
/// object (virtual slot `0x28`, the slot and the card object passed on).
pub fn request_card_info(c: &mut Cpu, this: u32, slot: u32) -> R<()> {
    wr32(c, this + mgr_more::REQUESTED_SLOT, slot);
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, card_more::REQUEST_INFO, &[slot, card])?;
    Ok(())
}

/// `void MCManager_Reset(this)` (0x23fb58): clear the pending request words, request state 0 and
/// set mode 1.
pub fn reset(c: &mut Cpu, this: u32) -> R<()> {
    wr32(c, this + mgr_more::PENDING, u32::MAX);
    wr32(c, this + mgr_more::REQUESTED_SLOT, 0);
    wr32(c, this + mgr::OPERATION, 0);
    wr32(c, this + mgr::FLAG_C0, 0);
    wr32(c, this + mgr::FLAG_C4, 0);
    request_state(c, this, 0)?;
    gcall(c, SET_MODE, [this, 1])?;
    Ok(())
}

/// `void MCManager_State12_Save(this)` (0x23fbb8): count the wait down; when the card is idle:
/// predicate `0x248` true requests state 0x14; else once the wait is not positive, run the
/// `+0xc` callback and request state 0x13.
pub fn state12_save(c: &mut Cpu, this: u32) -> R<()> {
    let wait = rd32(c, this + mgr::WAIT);
    wr32(c, this + mgr::WAIT, wait.wrapping_sub(1));
    if card_busy(c, this)? {
        return Ok(());
    }
    if card_query(c, this, card_more::QUERY_248)? {
        return request_state(c, this, 0x14);
    }
    if rd32(c, this + mgr::WAIT) as i32 > 0 {
        return Ok(());
    }
    callback(c, this, mgr_more::CB_0C)?;
    request_state(c, this, 0x13)
}

/// `void MCManager_State24(this)` (0x23fc70): when the card is idle, request state 3 if the
/// done callback says so, else 6 if the retry callback says so.
pub fn state24(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        return request_state(c, this, 3);
    }
    if callback(c, this, mgr::CB_RETRY)? != 0 {
        return request_state(c, this, 6);
    }
    Ok(())
}

/// `void MCManager_State26(this)` (0x23fd08): end the operation with 1, then run the `+0x38`
/// callback.
pub fn state26(c: &mut Cpu, this: u32) -> R<()> {
    call_end_operation(c, this, 1)?;
    callback(c, this, mgr_more::CB_38)?;
    Ok(())
}

/// `void MCManager_State25(this)` (0x23fe70): when the card is idle: the done callback ends the
/// operation with 1; else the retry callback handles it as done; else the `+0x68` callback runs.
pub fn state25(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        call_end_operation(c, this, 1)?;
        return Ok(());
    }
    if callback(c, this, mgr::CB_RETRY)? != 0 {
        call_on_operation_done(c, this)?;
        return Ok(());
    }
    callback(c, this, mgr_more::CB_68)?;
    Ok(())
}

/// `void MCManager_State22_Load(this)` (0x23ff00): while the wait is positive count it down;
/// else when the card is idle: predicate `0x248` true requests state 0x24 and runs the `+0x2c`
/// callback, false state 0x23 and the `+0x28` callback.
pub fn state22_load(c: &mut Cpu, this: u32) -> R<()> {
    let wait = rd32(c, this + mgr::WAIT) as i32;
    if wait > 0 {
        wr32(c, this + mgr::WAIT, (wait - 1) as u32);
        return Ok(());
    }
    if card_busy(c, this)? {
        return Ok(());
    }
    if card_query(c, this, card_more::QUERY_248)? {
        request_state(c, this, 0x24)?;
        callback(c, this, mgr_more::CB_2C)?;
    } else {
        request_state(c, this, 0x23)?;
        callback(c, this, mgr_more::CB_28)?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_exists(c: &mut Cpu) {
    adapt(c, e_exists)
}

fn e_exists(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(exists(c) as u32))
}

fn a_destroy(c: &mut Cpu) {
    adapt(c, e_destroy)
}

fn e_destroy(c: &mut Cpu, _: &Args) -> Done {
    destroy(c)?;
    Ok(Out::VOID)
}

fn a_is_idle(c: &mut Cpu) {
    adapt(c, e_is_idle)
}

fn e_is_idle(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(is_idle(c, a.w(0)) as u32))
}

fn a_has_status_error(c: &mut Cpu) {
    adapt(c, e_has_status_error)
}

fn e_has_status_error(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(has_status_error(c, a.w(0)) as u32))
}

fn a_read_save_by_slot(c: &mut Cpu) {
    adapt(c, e_read_save_by_slot)
}

fn e_read_save_by_slot(c: &mut Cpu, a: &Args) -> Done {
    read_save_by_slot(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_card_set_state_1e(c: &mut Cpu) {
    adapt(c, e_card_set_state_1e)
}

fn e_card_set_state_1e(c: &mut Cpu, a: &Args) -> Done {
    card_set_state_1e(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_card_set_state18(c: &mut Cpu) {
    adapt(c, e_card_set_state18)
}

fn e_card_set_state18(c: &mut Cpu, a: &Args) -> Done {
    card_set_state18(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_create_card(c: &mut Cpu) {
    adapt(c, e_create_card)
}

fn e_create_card(c: &mut Cpu, a: &Args) -> Done {
    create_card(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_destroy_card(c: &mut Cpu) {
    adapt(c, e_destroy_card)
}

fn e_destroy_card(c: &mut Cpu, a: &Args) -> Done {
    destroy_card(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_update(c: &mut Cpu) {
    adapt(c, e_update)
}

fn e_update(c: &mut Cpu, a: &Args) -> Done {
    update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state35(c: &mut Cpu) {
    adapt(c, e_state35)
}

fn e_state35(c: &mut Cpu, a: &Args) -> Done {
    state35(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state36(c: &mut Cpu) {
    adapt(c, e_state36)
}

fn e_state36(c: &mut Cpu, a: &Args) -> Done {
    state36(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state37(c: &mut Cpu) {
    adapt(c, e_state37)
}

fn e_state37(c: &mut Cpu, a: &Args) -> Done {
    state37(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state38(c: &mut Cpu) {
    adapt(c, e_state38)
}

fn e_state38(c: &mut Cpu, a: &Args) -> Done {
    state38(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state33(c: &mut Cpu) {
    adapt(c, e_state33)
}

fn e_state33(c: &mut Cpu, a: &Args) -> Done {
    state33(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state02(c: &mut Cpu) {
    adapt(c, e_state02)
}

fn e_state02(c: &mut Cpu, a: &Args) -> Done {
    state02(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state04_no_card(c: &mut Cpu) {
    adapt(c, e_state04_no_card)
}

fn e_state04_no_card(c: &mut Cpu, a: &Args) -> Done {
    state04_no_card(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_on_operation_done(c: &mut Cpu) {
    adapt(c, e_on_operation_done)
}

fn e_on_operation_done(c: &mut Cpu, a: &Args) -> Done {
    on_operation_done(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_set_state_no_card(c: &mut Cpu) {
    adapt(c, e_set_state_no_card)
}

fn e_set_state_no_card(c: &mut Cpu, a: &Args) -> Done {
    set_state_no_card(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_end_operation(c: &mut Cpu) {
    adapt(c, e_end_operation)
}

fn e_end_operation(c: &mut Cpu, a: &Args) -> Done {
    end_operation(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_state05(c: &mut Cpu) {
    adapt(c, e_state05)
}

fn e_state05(c: &mut Cpu, a: &Args) -> Done {
    state05(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state0a_format(c: &mut Cpu) {
    adapt(c, e_state0a_format)
}

fn e_state0a_format(c: &mut Cpu, a: &Args) -> Done {
    state0a_format(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state0b_format(c: &mut Cpu) {
    adapt(c, e_state0b_format)
}

fn e_state0b_format(c: &mut Cpu, a: &Args) -> Done {
    state0b_format(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state0c(c: &mut Cpu) {
    adapt(c, e_state0c)
}

fn e_state0c(c: &mut Cpu, a: &Args) -> Done {
    state0c(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state14(c: &mut Cpu) {
    adapt(c, e_state14)
}

fn e_state14(c: &mut Cpu, a: &Args) -> Done {
    state14(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state15(c: &mut Cpu) {
    adapt(c, e_state15)
}

fn e_state15(c: &mut Cpu, a: &Args) -> Done {
    state15(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state17(c: &mut Cpu) {
    adapt(c, e_state17)
}

fn e_state17(c: &mut Cpu, a: &Args) -> Done {
    state17(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state13(c: &mut Cpu) {
    adapt(c, e_state13)
}

fn e_state13(c: &mut Cpu, a: &Args) -> Done {
    state13(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state0e(c: &mut Cpu) {
    adapt(c, e_state0e)
}

fn e_state0e(c: &mut Cpu, a: &Args) -> Done {
    state0e(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state0f_save(c: &mut Cpu) {
    adapt(c, e_state0f_save)
}

fn e_state0f_save(c: &mut Cpu, a: &Args) -> Done {
    state0f_save(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state10_save(c: &mut Cpu) {
    adapt(c, e_state10_save)
}

fn e_state10_save(c: &mut Cpu, a: &Args) -> Done {
    state10_save(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_refresh_slot(c: &mut Cpu) {
    adapt(c, e_refresh_slot)
}

fn e_refresh_slot(c: &mut Cpu, a: &Args) -> Done {
    refresh_slot(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_reset(c: &mut Cpu) {
    adapt(c, e_reset)
}

fn e_reset(c: &mut Cpu, a: &Args) -> Done {
    reset(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state12_save(c: &mut Cpu) {
    adapt(c, e_state12_save)
}

fn e_state12_save(c: &mut Cpu, a: &Args) -> Done {
    state12_save(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state24(c: &mut Cpu) {
    adapt(c, e_state24)
}

fn e_state24(c: &mut Cpu, a: &Args) -> Done {
    state24(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state26(c: &mut Cpu) {
    adapt(c, e_state26)
}

fn e_state26(c: &mut Cpu, a: &Args) -> Done {
    state26(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state25(c: &mut Cpu) {
    adapt(c, e_state25)
}

fn e_state25(c: &mut Cpu, a: &Args) -> Done {
    state25(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state22_load(c: &mut Cpu) {
    adapt(c, e_state22_load)
}

fn e_state22_load(c: &mut Cpu, a: &Args) -> Done {
    state22_load(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_request_card_info(c: &mut Cpu) {
    adapt(c, e_request_card_info)
}

fn e_request_card_info(c: &mut Cpu, a: &Args) -> Done {
    request_card_info(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- The state handlers and card forwarders, list 3. -------------------------------------------

/// More `MCManager` fields.
mod mgr_3 {
    /// Callback of state 0x1b: whether to request state 6.
    pub const CB_30: u32 = 0x30;
}

/// More slots of the card object's vtable.
mod card_3 {
    /// `CloseCard()`.
    pub const CLOSE: u32 = 0x60 / 8;
    /// `ReadData(a, n)`.
    pub const READ_CHUNK: u32 = 0xf0 / 8;
    /// `WriteFile(a, b, c)` (the wide-name variant).
    pub const WRITE_NAME_W: u32 = 0x128 / 8;
    /// `WriteData(a, b)`.
    pub const WRITE_CHUNK: u32 = 0x148 / 8;
    /// `FinishLoad()`.
    pub const FINISH: u32 = 0x108 / 8;
}

/// `void MCManager_State1F_Load(this)` (0x2400b0): when the card is finished, request state
/// 0x24 and run the `+0x2c` callback; else request state 0x20.
pub fn state1f_load(c: &mut Cpu, this: u32) -> R<()> {
    if card_query(c, this, card_more::QUERY_248)? {
        request_state(c, this, 0x24)?;
        callback(c, this, mgr_more::CB_2C)?;
    } else {
        request_state(c, this, 0x20)?;
    }
    Ok(())
}

/// `void MCManager_State21_Load(this)` (0x2405d0): count the wait down; when the card is idle:
/// finished requests state 0x24 and runs the `+0x2c` callback; else once the wait is not
/// positive, request state 0x22.
pub fn state21_load(c: &mut Cpu, this: u32) -> R<()> {
    let wait = rd32(c, this + mgr::WAIT);
    wr32(c, this + mgr::WAIT, wait.wrapping_sub(1));
    if card_busy(c, this)? {
        return Ok(());
    }
    if card_query(c, this, card_more::QUERY_248)? {
        request_state(c, this, 0x24)?;
        callback(c, this, mgr_more::CB_2C)?;
        return Ok(());
    }
    if (rd32(c, this + mgr::WAIT) as i32) <= 0 {
        request_state(c, this, 0x22)?;
    }
    Ok(())
}

/// `void MCManager_State18(this)` (0x240688): when the card is idle: not ready requests state 4,
/// finished 0x1c; the `+0x68` callback 0x19; else the done callback ends the operation with 1.
pub fn state18(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if !card_query(c, this, card_more::QUERY_1A8)? {
        return request_state(c, this, 4);
    }
    if card_query(c, this, card_more::QUERY_248)? {
        return request_state(c, this, 0x1c);
    }
    if callback(c, this, mgr_more::CB_68)? != 0 {
        return request_state(c, this, 0x19);
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        call_end_operation(c, this, 1)?;
    }
    Ok(())
}

/// `void MCManager_State19_Delete(this)` (0x240768): when the card is idle, request state 0x1c if
/// it is finished, else 0x1a.
pub fn state19_delete(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    let state = if card_query(c, this, card_more::QUERY_248)? {
        0x1c
    } else {
        0x1a
    };
    request_state(c, this, state)
}

/// `void MCManager_State1C(this)` (0x240800): when the card is idle and the done callback says
/// so, end the operation with 0.
pub fn state1c(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        call_end_operation(c, this, 0)?;
    }
    Ok(())
}

/// `void MCManager_State1A_Delete(this)` (0x240860): while the wait is positive: when the card is
/// idle, finished requests state 0x1c (the wait is kept), else pass the slot on to the card
/// (virtual slot `0x28`); then count the wait down. Otherwise, when the card is idle, request
/// state 0x1c if finished, else 0x1b.
pub fn state1a_delete(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this + mgr::WAIT) as i32 > 0 {
        if !card_busy(c, this)? {
            if card_query(c, this, card_more::QUERY_248)? {
                return request_state(c, this, 0x1c);
            }
            let card = rd32(c, this + mgr::CARD);
            let slot = rd32(c, this + mgr::SLOT);
            gvcall(c, card, 0, card_more::REQUEST_INFO, &[slot, card])?;
        }
        let wait = rd32(c, this + mgr::WAIT);
        wr32(c, this + mgr::WAIT, wait.wrapping_sub(1));
        return Ok(());
    }
    if card_busy(c, this)? {
        return Ok(());
    }
    let state = if card_query(c, this, card_more::QUERY_248)? {
        0x1c
    } else {
        0x1b
    };
    request_state(c, this, state)
}

/// `void MCManager_State1B(this)` (0x240960): when the card is idle and the `+0x30` callback says
/// so, request state 6.
pub fn state1b(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if callback(c, this, mgr_3::CB_30)? != 0 {
        request_state(c, this, 6)?;
    }
    Ok(())
}

/// `void MCManager_State27_Format(this)` (0x240ab0): when the card is idle: not ready requests
/// state 4; the `+0x88` callback 0x28; the done callback ends the operation with 1; the retry
/// callback handles the operation as done.
pub fn state27_format(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if !card_query(c, this, card_more::QUERY_1A8)? {
        return request_state(c, this, 4);
    }
    if callback(c, this, mgr_more::CB_88)? != 0 {
        return request_state(c, this, 0x28);
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        call_end_operation(c, this, 1)?;
        return Ok(());
    }
    if callback(c, this, mgr::CB_RETRY)? != 0 {
        call_on_operation_done(c, this)?;
    }
    Ok(())
}

/// `void MCManager_State28_Format(this)` (0x240b88): count the wait down; once it was not
/// positive and the card is idle, request state 0x29 (predicate `0x48` true) or 0x2a.
pub fn state28_format(c: &mut Cpu, this: u32) -> R<()> {
    let wait = rd32(c, this + mgr::WAIT) as i32;
    wr32(c, this + mgr::WAIT, wait.wrapping_sub(1) as u32);
    if wait > 0 || card_busy(c, this)? {
        return Ok(());
    }
    let state = if card_query(c, this, card_more::QUERY_48)? {
        0x29
    } else {
        0x2a
    };
    request_state(c, this, state)
}

/// `void MCManager_State29(this)` (0x240c30): when the done callback says so, request state 1,
/// ask for the card info of the current slot and flag the format as pending.
pub fn state29(c: &mut Cpu, this: u32) -> R<()> {
    if callback(c, this, mgr::CB_DONE)? != 0 {
        request_state(c, this, 1)?;
        let slot = rd32(c, this + mgr::SLOT);
        call_request_card_info(c, this, slot)?;
        wr32(c, this + mgr_more::FORMAT_PENDING, 1);
    }
    Ok(())
}

/// `void MCManager_State2A(this)` (0x240c90) and `State2E` (0x240ee0): request state 6.
pub fn state2a(c: &mut Cpu, this: u32) -> R<()> {
    request_state(c, this, 6)
}

/// `void MCManager_State30(this)` (0x240f30): when the card is idle: the retry callback handles
/// the operation as done; else the done callback ends it with 1.
pub fn state30(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if callback(c, this, mgr::CB_RETRY)? != 0 {
        call_on_operation_done(c, this)?;
        return Ok(());
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        call_end_operation(c, this, 1)?;
    }
    Ok(())
}

/// `void MCManager_WriteSaveByNameW(this, a, b, c)` (0x241000): flag the save, forward to the
/// card object (virtual slot `0x128`, `a`..`c` passed on) and remember `c`.
pub fn write_save_by_name_w(c: &mut Cpu, this: u32, a: u32, b: u32, d: u32) -> R<()> {
    let card = rd32(c, this + mgr::CARD);
    wr32(c, SAVE_ACTIVE, 1);
    gvcall(c, card, 0, card_3::WRITE_NAME_W, &[a, b, d])?;
    wr32(c, this + mgr_more::PROGRESS_DONE, d);
    Ok(())
}

/// `void MCManager_CloseCard(this)` (0x2410a0): the card object's slot `0x60`.
pub fn close_card(c: &mut Cpu, this: u32) -> R<()> {
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, card_3::CLOSE, &[card])?;
    Ok(())
}

/// `void MCManager_WriteSaveChunk(this, a, n)` (0x241138): count `n` words as done, flag the save
/// and forward to the card object (virtual slot `0x148`, `a`, `n` and 1).
pub fn write_save_chunk(c: &mut Cpu, this: u32, a: u32, n: u32) -> R<()> {
    let done = rd32(c, this + mgr_more::PROGRESS_DONE);
    let card = rd32(c, this + mgr::CARD);
    wr32(c, this + mgr_more::PROGRESS_DONE, done.wrapping_add(n));
    wr32(c, SAVE_ACTIVE, 1);
    gvcall(c, card, 0, card_3::WRITE_CHUNK, &[a, n, 1])?;
    Ok(())
}

/// `void MCManager_EndProgress(this, v)` (0x241180): clear the save flag; when the movie is
/// playing, stop the playback; with `v` set, set mode 0 and request state 0x14.
pub fn end_progress(c: &mut Cpu, this: u32, v: u32) -> R<()> {
    let playing = rd32(c, this + mgr::PLAYING);
    wr32(c, SAVE_ACTIVE, 0);
    if playing != 0 {
        let card = rd32(c, this + mgr::CARD);
        gvcall(c, card, 0, card_slot::STOP_PLAYBACK, &[card])?;
    }
    if v != 0 {
        gcall(c, SET_MODE, [this, 0])?;
        request_state(c, this, 0x14)?;
    }
    Ok(())
}

/// `void MCManager_ReadSaveChunk(this, a, n)` (0x241200): count `n` words as read and forward to
/// the card object (virtual slot `0xf0`, `a`, `n` and the card object).
pub fn read_save_chunk(c: &mut Cpu, this: u32, a: u32, n: u32) -> R<()> {
    let done = rd32(c, this + mgr::DEST);
    let card = rd32(c, this + mgr::CARD);
    wr32(c, this + mgr::DEST, done.wrapping_add(n));
    gvcall(c, card, 0, card_3::READ_CHUNK, &[a, n, card])?;
    Ok(())
}

/// `void MCManager_FinishLoad(this)` (0x241240): tell the card object the load finished (virtual
/// slot `0x108`), request state 0x24 and run the `+0x2c` callback.
pub fn finish_load(c: &mut Cpu, this: u32) -> R<()> {
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, card_3::FINISH, &[card])?;
    request_state(c, this, 0x24)?;
    callback(c, this, mgr_more::CB_2C)?;
    Ok(())
}

fn a_state1f_load(c: &mut Cpu) {
    adapt(c, e_state1f_load)
}

fn e_state1f_load(c: &mut Cpu, a: &Args) -> Done {
    state1f_load(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state21_load(c: &mut Cpu) {
    adapt(c, e_state21_load)
}

fn e_state21_load(c: &mut Cpu, a: &Args) -> Done {
    state21_load(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state18(c: &mut Cpu) {
    adapt(c, e_state18)
}

fn e_state18(c: &mut Cpu, a: &Args) -> Done {
    state18(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state19_delete(c: &mut Cpu) {
    adapt(c, e_state19_delete)
}

fn e_state19_delete(c: &mut Cpu, a: &Args) -> Done {
    state19_delete(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state1c(c: &mut Cpu) {
    adapt(c, e_state1c)
}

fn e_state1c(c: &mut Cpu, a: &Args) -> Done {
    state1c(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state1a_delete(c: &mut Cpu) {
    adapt(c, e_state1a_delete)
}

fn e_state1a_delete(c: &mut Cpu, a: &Args) -> Done {
    state1a_delete(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state1b(c: &mut Cpu) {
    adapt(c, e_state1b)
}

fn e_state1b(c: &mut Cpu, a: &Args) -> Done {
    state1b(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state27_format(c: &mut Cpu) {
    adapt(c, e_state27_format)
}

fn e_state27_format(c: &mut Cpu, a: &Args) -> Done {
    state27_format(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state28_format(c: &mut Cpu) {
    adapt(c, e_state28_format)
}

fn e_state28_format(c: &mut Cpu, a: &Args) -> Done {
    state28_format(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state29(c: &mut Cpu) {
    adapt(c, e_state29)
}

fn e_state29(c: &mut Cpu, a: &Args) -> Done {
    state29(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state2a(c: &mut Cpu) {
    adapt(c, e_state2a)
}

fn e_state2a(c: &mut Cpu, a: &Args) -> Done {
    state2a(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state30(c: &mut Cpu) {
    adapt(c, e_state30)
}

fn e_state30(c: &mut Cpu, a: &Args) -> Done {
    state30(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_close_card(c: &mut Cpu) {
    adapt(c, e_close_card)
}

fn e_close_card(c: &mut Cpu, a: &Args) -> Done {
    close_card(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_finish_load(c: &mut Cpu) {
    adapt(c, e_finish_load)
}

fn e_finish_load(c: &mut Cpu, a: &Args) -> Done {
    finish_load(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_write_save_by_name_w(c: &mut Cpu) {
    adapt(c, e_write_save_by_name_w)
}

fn e_write_save_by_name_w(c: &mut Cpu, a: &Args) -> Done {
    write_save_by_name_w(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_write_save_chunk(c: &mut Cpu) {
    adapt(c, e_write_save_chunk)
}

fn e_write_save_chunk(c: &mut Cpu, a: &Args) -> Done {
    write_save_chunk(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_end_progress(c: &mut Cpu) {
    adapt(c, e_end_progress)
}

fn e_end_progress(c: &mut Cpu, a: &Args) -> Done {
    end_progress(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_read_save_chunk(c: &mut Cpu) {
    adapt(c, e_read_save_chunk)
}

fn e_read_save_chunk(c: &mut Cpu, a: &Args) -> Done {
    read_save_chunk(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

// --- List 4: the card manager's text and slot helpers, the occlusion manager. ------------------
//
// Hand-written replacements typed from the generated twins (the C++ names are in the doc lines).
// Buffers a callee fills or reads (strings, the camera's matrices, the box handed to
// `ClipBoundBox`) are lent guest memory (`scratch::lend`); the occlusion math is
// VU0 macro code (`VuF32`, same operation order as the generated body) and FPU code (`FpuF32`).
// Not reproduced on purpose: cycle charges, stack frames, the VU0 registers and accumulator the
// bodies leave behind, the FPU registers (`f12`/`f13` included, which the old `BuildVisible`
// fills with matrix words) and the `v0` that void functions leave.

use crate::ps2f::VuF32;
use ssx3_ee_rt::cpu::sx;
#[cfg(test)]
use ssx3_game_base::abi::arg;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

/// `cUStr_Sprintf(dst, fmt, ...)`.
const USTR_SPRINTF: u32 = 0x002c_26d0;
/// `MCManager_WriteSaveByNameW(self, name, a, b)`.
#[cfg(test)]
const WRITE_SAVE_BY_NAME_W: u32 = 0x0024_1000;
/// `MCManager_GetSaveTypeTag(self, mode, buf, n)`.
#[cfg(test)]
const GET_SAVE_TYPE_TAG: u32 = 0x0024_1d40;
/// `MCManager_GetProductCode(buf, n)`.
#[cfg(test)]
const GET_PRODUCT_CODE: u32 = 0x0024_1aa0;
/// `BELibrary_GetInstance()`, `BELibrary_GetInterface(be, 5)`, `BESaveInt_BuildSystemSave(iface)`,
/// `BESaveInt_GetSystemSaveSize(iface, 5)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
#[cfg(test)]
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
#[cfg(test)]
const BE_BUILD_SYSTEM_SAVE: u32 = 0x0015_2758;
#[cfg(test)]
const BE_SYSTEM_SAVE_SIZE: u32 = 0x0015_2948;
/// `MCManager_ReadCardStatus(self)`: the status flags.
#[cfg(test)]
const READ_CARD_STATUS: u32 = 0x0024_1b20;
/// `operator delete(p)`, `EA_MemAllocNamed(size, name, 0, 0)`, `MCManager_ctor(p)`.
#[cfg(test)]
const OPERATOR_DELETE: u32 = 0x0031_7e50;
#[cfg(test)]
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
#[cfg(test)]
const MC_MANAGER_CTOR: u32 = 0x0024_2288;
/// `qsort(base, n, size, cmp)`, `OcclusionMan_CompareByDistance`, `OcclusionMan_BuildOccluderPlanes`
/// and `Vu0_UploadOccluder(index, plane, frustum)`.
const QSORT: u32 = 0x0041_8ef8;
/// `OcclusionMan_BuildVisible`, named when it stops the machine.
const BUILD_VISIBLE: u32 = 0x0024_25c0;
const COMPARE_BY_DISTANCE: u32 = 0x0024_2978;
#[cfg(test)]
const BUILD_OCCLUDER_PLANES: u32 = 0x0024_29b0;
const UPLOAD_OCCLUDER: u32 = 0x0022_9f88;

/// ASCII literals the texts are widened from.
const STR_REPLAY_FMT: u32 = 0x0047_c178;
const STR_PRODUCT_CODE: u32 = 0x0047_c3a8;
const STR_MANAGER_NAME: u32 = 0x0047_c128;
const STR_SLOT_NAME: u32 = 0x004a_2c28;
const STR_TOTAL_FMT: u32 = 0x004a_2c98;
const STR_TOTAL_UNIT: u32 = 0x004a_2ca0;
const STR_TAG_NEW: u32 = 0x004a_2ca8;
const STR_TAG_CURRENT: u32 = 0x004a_2cb0;
const STR_TAG_OTHER: u32 = 0x004a_2cb8;
/// The destructor's vtable of the manager's notifier (`D_0047CBD8`).
const NOTIFIER_DTOR_TABLE: u32 = 0x0047_cbd8;
/// Size of an `MCManager`.
const MANAGER_SIZE: u32 = 0x74c;
/// The graphics manager singleton pointer (`gp - 0x854`) and the vtable pointer inside it.
const CAMERA: u32 = 0x004a_289c;
const CAMERA_VT: u32 = 0x10d8;

/// More `MCManager` fields.
mod mgr_4 {
    /// Called when the card was scanned (`void (*)()`).
    pub const CB_SCANNED_2: u32 = 0xac;
    /// `callbackAcknowledgeCardStatusChange(status)`: whether the change is acknowledged.
    pub const CB_ACK: u32 = 0xb0;
    /// The save file cursor.
    pub const FILE_CURSOR: u32 = 0xf8;
    pub const FLAG_DC: u32 = 0xdc;
    pub const FILE_LAST: u32 = 0xfc;
    pub const FLAG_340: u32 = 0x340;
    /// The cached number of slots (-1: not asked yet).
    pub const NUM_SLOTS: u32 = 0x424;
}

/// A device record of the manager (`mDevices[]`, from `+0x344`).
mod dev_rec {
    pub const SIZE: u32 = 0xe0;
    pub const PRESENT_A: u32 = 0x344;
    pub const PRESENT_B: u32 = 0x348;
    pub const PRESENT_C: u32 = 0x34c;
    pub const PLUGGED_IN: u32 = 0x350;
    pub const FREE_SPACE: u32 = 0x354;
    pub const TOTAL_SPACE: u32 = 0x358;
}

/// More slots of the card object's vtable.
mod card_4 {
    /// The scan the slot-select screen starts.
    pub const START: u32 = 0x18 / 8;
    /// `int numSlots()`.
    pub const NUM_SLOTS: u32 = 0x228 / 8;
}

/// The offset and the entry size of [`OcclusionMan::in_view`], for `qsort`.
const IN_VIEW: u32 = 0x08;
const IN_VIEW_ENTRY: u32 = CurtainInView::SIZE as u32;

/// An occlusion curtain.
mod curtain {
    pub const POS: u32 = 0x00;
    pub const CORNERS: u32 = 0x10;
    pub const PLANE: u32 = 0x50;
    pub const FRUSTUM: u32 = 0x60;
    pub const MIN: u32 = 0xa0;
    pub const MAX: u32 = 0xac;
    pub const NEXT: u32 = 0xbc;
    pub const PREV: u32 = 0xc0;
}

/// Slots of the graphics manager's vtable.
mod cam_slot {
    /// `t4Matrix GetView()` returns a pointer to the view matrix.
    pub const GET_VIEW: u32 = 0x118 / 8;
    /// `t4Matrix GetNetMatrix()`: a struct result (buffer first, `this` second).
    pub const GET_NET_MATRIX: u32 = 0x158 / 8;
    /// `bool ClipBoundBox(min, max, matrix)`: whether the box is clipped.
    pub const CLIP_BOUND_BOX: u32 = 0x2e8 / 8;
}

/// `int MCManager_GetSlotFreeSpace(this, slot)` (0x2419d8): the free space of the slot's device
/// record.
pub fn get_slot_free_space(c: &mut Cpu, this: u32, slot: u32) -> u32 {
    let dev = this.wrapping_add(slot.wrapping_mul(dev_rec::SIZE));
    rd32(c, dev.wrapping_add(dev_rec::FREE_SPACE))
}

/// `void MCManager_FormatSlotTotalSpace(this, slot, dst)` (0x2419f0): format the slot's total
/// space into `dst`; nothing when the device is not plugged in or one of its three presence
/// words is zero.
pub fn format_slot_total_space(c: &mut Cpu, this: u32, slot: u32, dst: u32) -> R<()> {
    let dev = this.wrapping_add(slot.wrapping_mul(dev_rec::SIZE));
    for off in [
        dev_rec::PLUGGED_IN,
        dev_rec::PRESENT_A,
        dev_rec::PRESENT_B,
        dev_rec::PRESENT_C,
    ] {
        if rd32(c, dev.wrapping_add(off)) == 0 {
            return Ok(());
        }
    }
    lend(c, 0x400, |c, base| {
        let unit = base;
        let fmt = base + 0x200;
        ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, unit, STR_TOTAL_UNIT)?;
        ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, fmt, STR_TOTAL_FMT)?;
        let total = rd32(c, dev.wrapping_add(dev_rec::TOTAL_SPACE));
        gcall(c, USTR_SPRINTF, [dst, fmt, total, unit])?;
        Ok(())
    })
}

/// `void MCManager_GetProductCode(buf, n)` (0x241aa0): the product code, widened into `buf`
/// (the first argument is the buffer; the old body passes it straight on).
pub fn get_product_code(c: &mut Cpu, buf: u32) -> R<()> {
    ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, buf, STR_PRODUCT_CODE)?;
    Ok(())
}

/// `int MCManager_GetNumSlots(this)` (0x241ac0): the cached slot count; asked of the card object
/// (clamped to 1 when it reports 2 or more) while the cache is negative.
pub fn get_num_slots(c: &mut Cpu, this: u32) -> R<u32> {
    let cached = rd32(c, this + mgr_4::NUM_SLOTS);
    if (cached as i32) >= 0 {
        return Ok(cached);
    }
    let card = rd32(c, this + mgr::CARD);
    let n = gvcall(c, card, 0, card_4::NUM_SLOTS, &[card])?;
    wr32(c, this + mgr_4::NUM_SLOTS, n);
    // The old body compares the whole 64-bit `v0` (`slt`), not its low word.
    if (c.g[V0][0] as i64) >= 2 {
        wr32(c, this + mgr_4::NUM_SLOTS, 1);
    }
    Ok(rd32(c, this + mgr_4::NUM_SLOTS))
}

/// `int MCManager_PollCardStatus(this)` (0x241cd8): read the card status; when it changed (or the
/// last change was not acknowledged) remember it and, on a change, ask the acknowledge callback;
/// the result is 1 while the current state is not acknowledged.
pub fn poll_card_status(c: &mut Cpu, this: u32) -> R<u32> {
    let new = call_read_card_status(c, this)?;
    let acked = rd32(c, this + mgr::SLOT_DIRTY);
    let changed = rd32(c, this + mgr::STATUS) != new;
    if acked != 0 && !changed {
        return Ok(0);
    }
    wr32(c, this + mgr::STATUS, new);
    if changed {
        let cb = rd32(c, this + mgr_4::CB_ACK);
        let ack = gcall(c, cb, [new])?;
        wr32(c, this + mgr::SLOT_DIRTY, ack);
    }
    Ok(rd32(c, this + mgr::SLOT_DIRTY) ^ 1)
}

/// `void MCManager_GetSaveTypeTag(this, mode, buf, n)` (0x241d40): the tag of a save type
/// (0 "new", 1 "current", 2 "other"), widened into `buf`; other modes leave it alone.
pub fn get_save_type_tag(c: &mut Cpu, mode: u32, buf: u32) -> R<()> {
    let tag = match mode as i32 {
        0 => STR_TAG_NEW,
        1 => STR_TAG_CURRENT,
        2 => STR_TAG_OTHER,
        _ => return Ok(()),
    };
    ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, buf, tag)?;
    Ok(())
}

/// `void MCManager_FormatSlotName(this, dst, n)` (0x241dc8): the slot name's format text,
/// formatted with `n + 1` into `dst`.
pub fn format_slot_name(c: &mut Cpu, dst: u32, n: u32) -> R<()> {
    lend(c, 0x200, |c, buf| {
        ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, buf, STR_SLOT_NAME)?;
        gcall(c, USTR_SPRINTF, [dst, buf, n.wrapping_add(1)])?;
        Ok(())
    })
}

/// `void MCManager_OnCardScanned(this)` (0x241fd0): run the scanned callback, then request state
/// 0x35 when the card object is busy, else 0x33.
pub fn on_card_scanned(c: &mut Cpu, this: u32) -> R<()> {
    callback(c, this, mgr_4::CB_SCANNED_2)?;
    let state = if card_busy(c, this)? { 0x35 } else { 0x33 };
    request_state(c, this, state)
}

/// `void MCManager_ReturnToSlotState(this)` (0x242050): clear the format-pending flag, request
/// state 3 when the card object is busy, else 2.
pub fn return_to_slot_state(c: &mut Cpu, this: u32) -> R<()> {
    wr32(c, this + mgr_more::FORMAT_PENDING, 0);
    let state = if card_busy(c, this)? { 3 } else { 2 };
    request_state(c, this, state)
}

/// `void MCManager_dtor(this, flags)` (0x2424c8): the notifier's table, the save flag cleared and
/// (flag 1) the manager freed.
pub fn mc_manager_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + mgr::NOTIFIER, NOTIFIER_DTOR_TABLE);
    wr32(c, SAVE_ACTIVE, 0);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void MCManager_BeginSlotSelect(this)` (0x241380): reset the slot-selection words, select slot
/// 0, refresh it, set the format-pending flag and state 2, start the card object's scan.
pub fn begin_slot_select(c: &mut Cpu, this: u32) -> R<()> {
    wr32(c, this + mgr_4::FLAG_340, 1);
    wr32(c, this + mgr_4::FLAG_DC, 0);
    wr32(c, this + mgr_more::REQUESTED_SLOT, 0);
    wr32(c, this + mgr_4::FILE_CURSOR, 0);
    wr32(c, this + mgr_more::SHOWN_SLOT, u32::MAX);
    wr32(c, this + mgr_more::PENDING, u32::MAX);
    wr32(c, this + mgr_4::FILE_LAST, u32::MAX);
    call_set_slot(c, this, 0)?;
    call_refresh_slot(c, this)?;
    wr32(c, this + mgr_more::FORMAT_PENDING, 1);
    wr32(c, this + mgr::STATE, 2);
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, card_4::START, &[card])?;
    Ok(())
}

/// `void MCManager_BeginReplayWrite(this)` (0x2412a0): mark the save in progress, compose the
/// "write replay" text from the format, the save type tag, the product code and the file cursor
/// (+1) and start the write of the system save under that name.
pub fn begin_replay_write(c: &mut Cpu, this: u32) -> R<()> {
    wr32(c, SAVE_ACTIVE, 1);
    let _be = gcall(c, BE_GET_INSTANCE, [this])?;
    let iface = ssx3_game_be::library::call_be_library_get_interface(c, 5)?;
    let system_save = ssx3_game_be::beintsavefile::call_be_save_int_build_system_save(c, iface)?;
    let save_size = ssx3_game_be::beintsavefile::call_be_save_int_get_system_save_size(c)?;
    lend(c, 0x520, |c, base| {
        let (text, name, desc, fmt) = (base, base + 0x90, base + 0x120, base + 0x320);
        ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, fmt, STR_REPLAY_FMT)?;
        call_get_save_type_tag(c, 2, name)?;
        call_get_product_code(c, desc)?;
        let cursor = rd32(c, this + mgr_4::FILE_CURSOR);
        // The fifth argument of the variadic formatter.
        c.g[T0][0] = sx(cursor.wrapping_add(1));
        gcall(c, USTR_SPRINTF, [text, fmt, desc, name])?;
        call_write_save_by_name_w(c, this, text, system_save, save_size)?;
        Ok(())
    })
}

/// `MCManager* MCManager_GetInstance()` (0x23c808): the singleton, created (allocation and
/// constructor) on first use.
pub fn get_instance(c: &mut Cpu) -> R<u32> {
    if rd32(c, MANAGER_PTR) == 0 {
        let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            MANAGER_SIZE,
            STR_MANAGER_NAME,
            0,
            0,
        )?;
        let manager = call_mc_manager_ctor(c, mem)?;
        wr32(c, MANAGER_PTR, manager);
    }
    Ok(rd32(c, MANAGER_PTR))
}

// --- The occlusion manager. -----------------------------------------------------------------------

/// `OcclusionMan* OcclusionMan_ctor(this)` (0x242500): empty list and counters.
pub fn occlusion_man_ctor(c: &mut Cpu, this: u32) -> u32 {
    let man = c.object::<OcclusionMan>(this);
    man.curtains = 0;
    man.in_view_count = 0;
    man.active = 0;
    man.head = 0;
    this
}

/// `void OcclusionMan_dtor(this, flags)` (0x242518): free the object when flag 1 is set.
pub fn occlusion_man_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void OcclusionMan_AddOccluder(this, node)` (0x242540): push `node` on the doubly linked list.
pub fn occlusion_man_add_occluder(c: &mut Cpu, this: u32, node: u32) {
    let man = c.object::<OcclusionMan>(this);
    let head = std::mem::replace(&mut man.head, node);
    man.curtains = man.curtains.wrapping_add(1);
    wr32(c, node + curtain::PREV, 0);
    wr32(c, node + curtain::NEXT, head);
    if head != 0 {
        wr32(c, head + curtain::PREV, node);
    }
}

/// `void OcclusionMan_RemoveOccluder(this, node)` (0x242570): unlink `node` (neighbours, head,
/// count).
pub fn occlusion_man_remove_occluder(c: &mut Cpu, this: u32, node: u32) {
    let prev = rd32(c, node + curtain::PREV);
    let next = if prev == 0 {
        rd32(c, node + curtain::NEXT)
    } else {
        let next = rd32(c, node + curtain::NEXT);
        wr32(c, prev + curtain::NEXT, next);
        rd32(c, node + curtain::NEXT)
    };
    if next != 0 {
        let prev = rd32(c, node + curtain::PREV);
        wr32(c, next + curtain::PREV, prev);
    }
    let man = c.object::<OcclusionMan>(this);
    if node == man.head {
        man.head = next;
    }
    man.curtains = man.curtains.wrapping_sub(1);
}

/// `int OcclusionMan_CompareByDistance(a, b)` (0x242978): -1, 0, 1 by the float at `+4` of each
/// entry (the `qsort` comparator, nearest first).
pub fn occlusion_man_compare_by_distance(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let fa = FpuF32(rd32(c, a + 4));
    let fb = FpuF32(rd32(c, b + 4));
    if fa.lt(fb) {
        u32::MAX
    } else if fb.lt(fa) {
        1
    } else {
        0
    }
}

/// Four lanes of a vector in RAM (x, y, z, w).
type Lanes = [VuF32; 4];

fn rd_lanes(c: &mut Cpu, a: u32) -> Lanes {
    [
        VuF32(rd32(c, a)),
        VuF32(rd32(c, a + 4)),
        VuF32(rd32(c, a + 8)),
        VuF32(rd32(c, a + 12)),
    ]
}

/// The VU0 sum the occlusion code uses for dot products: `p.x + p.y`, then `* 1` madds of `p.z`
/// and `p.w`.
fn dot_lanes(p: Lanes) -> VuF32 {
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// One side plane of an occluder: through the eye and the corners `a` and `b`,
/// `n = normalize((a - eye) x (b - eye))` (VU0 outer product and `rsqrt`), stored with
/// `d = -(eye . n)` at `out`.
fn occluder_plane(c: &mut Cpu, eye: Lanes, corner_a: u32, corner_b: u32, out: u32) {
    let a = rd_lanes(c, corner_a);
    let b = rd_lanes(c, corner_b);
    let a = [a[0] - eye[0], a[1] - eye[1], a[2] - eye[2]];
    let b = [b[0] - eye[0], b[1] - eye[1], b[2] - eye[2]];
    // OPMULA / OPMSUB: a x b.
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    let cross = [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
    ];
    let zero = VuF32::ZERO;
    let sq = [
        cross[0] * cross[0],
        cross[1] * cross[1],
        cross[2] * cross[2],
        zero * zero,
    ];
    let q = VuF32::rsqrt(VuF32::ONE, dot_lanes(sq));
    let n = [cross[0] * q, cross[1] * q, cross[2] * q, zero * q];
    let dot = dot_lanes([eye[0] * n[0], eye[1] * n[1], eye[2] * n[2], eye[3] * n[3]]);
    wr32(c, out, n[0].0);
    wr32(c, out + 4, n[1].0);
    wr32(c, out + 8, n[2].0);
    wr32(c, out + 12, dot.0 ^ 0x8000_0000);
}

/// `void OcclusionMan_BuildOccluderPlanes(this, eye, occ)` (0x2429b0): the occluder's four side
/// planes from the eye through each pair of adjacent corners.
pub fn occlusion_man_build_occluder_planes(c: &mut Cpu, eye: u32, occ: u32) {
    let eye = rd_lanes(c, eye);
    for i in 0..4u32 {
        let corner_a = occ + curtain::CORNERS + 0x10 * ((i + 1) % 4);
        let corner_b = occ + curtain::CORNERS + 0x10 * i;
        occluder_plane(
            c,
            eye,
            corner_a,
            corner_b,
            occ + curtain::FRUSTUM + 0x10 * i,
        );
    }
}

/// The function and `this` of slot `slot` of the graphics manager `cam` (vtable pointer at
/// `+0x10d8`, entries `{ short delta; function }`).
fn camera_slot(c: &mut Cpu, cam: u32, slot: u32) -> (u32, u32) {
    let vt = rd32(c, cam.wrapping_add(CAMERA_VT));
    let at = vt.wrapping_add(slot * 8);
    let delta = c.lh(at) as u32;
    (rd32(c, at.wrapping_add(4)), cam.wrapping_add(delta))
}

/// `int OcclusionMan_BuildVisible(this, bb)` (0x2425c0): collect the curtains whose box overlaps
/// the camera box `bb`, that are not clipped and that face the eye, sort them by squared
/// distance (`qsort`) and build and upload the planes of the nearest two.
///
/// The eye is the view matrix's position row, negated (VU0) and carried through the matrix (FPU).
/// The net matrix (written by the graphics manager into the lent block), the box handed to
/// `ClipBoundBox` and the eye (read by `BuildOccluderPlanes`) are in one lent block. No callee
/// but the sort reads or writes the manager.
pub fn occlusion_man_build_visible(c: &mut Cpu, this: u32, bbox: u32) -> R<()> {
    let man = c.object::<OcclusionMan>(this);
    man.active = 0;
    man.mask = 0;
    if man.curtains == 0 {
        return Ok(());
    }
    let mut node = man.head;
    let mut in_view = man.in_view;
    let mut count = 0;
    lend(c, 0x70, |c, base| {
        let (matrix, eye_at, min_at, max_at) = (base, base + 0x40, base + 0x50, base + 0x60);
        // The net matrix: the result buffer comes first, then `this` and the camera.
        let cam = rd32(c, CAMERA);
        let (net, that) = camera_slot(c, cam, cam_slot::GET_NET_MATRIX);
        gcall(c, net, [matrix, that, cam])?;
        // The view matrix's position row times -1 (VU0), through the view matrix (FPU).
        let cam = rd32(c, CAMERA);
        let view = gvcall(c, cam, CAMERA_VT, cam_slot::GET_VIEW, &[cam])?;
        let minus_one = VuF32(0xbf80_0000);
        let mut p = [FpuF32::ZERO; 4];
        for (i, lane) in p.iter_mut().enumerate() {
            *lane = FpuF32((VuF32(rd32(c, view + 0x30 + 4 * i as u32)) * minus_one).0);
        }
        let cam = rd32(c, CAMERA);
        let m = gvcall(c, cam, CAMERA_VT, cam_slot::GET_VIEW, &[cam])?;
        let mut eye = [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE];
        for (row, lane) in eye.iter_mut().take(3).enumerate() {
            let k = |c: &mut Cpu, col: u32| FpuF32(rd32(c, m + 16 * row as u32 + 4 * col));
            let mut acc = p[0] * k(c, 0) + p[1] * k(c, 1);
            acc = acc + p[2] * k(c, 2);
            acc = acc + p[3] * k(c, 3);
            *lane = VuF32(acc.0);
        }
        for (i, lane) in eye.iter().enumerate() {
            wr32(c, eye_at + 4 * i as u32, lane.0);
        }
        while node != 0 {
            let cur = node;
            node = rd32(c, cur + curtain::NEXT);
            let lo = [0, 4, 8].map(|o| FpuF32(rd32(c, cur + curtain::MIN + o)));
            let hi = [0, 4, 8].map(|o| FpuF32(rd32(c, cur + curtain::MAX + o)));
            // The box against `bb` (min at +0, max at +0x10), axis by axis.
            let bb = |c: &mut Cpu, off: u32| FpuF32(rd32(c, bbox + off));
            let overlap = bb(c, 0).le(hi[0])
                && lo[0].le(bb(c, 0x10))
                && bb(c, 4).le(hi[1])
                && lo[1].le(bb(c, 0x14))
                && bb(c, 8).le(hi[2])
                && lo[2].le(bb(c, 0x18));
            if !overlap {
                continue;
            }
            for i in 0..3u32 {
                wr32(c, min_at + 4 * i, lo[i as usize].0);
                wr32(c, max_at + 4 * i, hi[i as usize].0);
            }
            wr32(c, min_at + 12, ONE);
            wr32(c, max_at + 12, ONE);
            let cam = rd32(c, CAMERA);
            let clipped = gvcall(
                c,
                cam,
                CAMERA_VT,
                cam_slot::CLIP_BOUND_BOX,
                &[min_at, max_at, matrix],
            )?;
            if clipped ^ 1 == 0 {
                continue;
            }
            // Facing the eye: the plane's dot product with the eye is not positive.
            let plane = rd_lanes(c, cur + curtain::PLANE);
            let dot = dot_lanes([
                eye[0] * plane[0],
                eye[1] * plane[1],
                eye[2] * plane[2],
                eye[3] * plane[3],
            ]);
            if FpuF32::ZERO.lt(FpuF32(dot.0)) {
                continue;
            }
            // Keep it with its squared distance (x, y, z only).
            let pos = rd_lanes(c, cur + curtain::POS);
            let d = [eye[0] - pos[0], eye[1] - pos[1], eye[2] - pos[2]];
            let sq = [d[0] * d[0], d[1] * d[1], d[2] * d[2]];
            let dist = VuF32::madd(sq[0] + sq[1], VuF32::ONE, sq[2]);
            let Some(entry) = in_view.get_mut(count) else {
                let msg = format!(
                    "OcclusionMan_BuildVisible: {} curtains in view, at most {}",
                    count + 1,
                    in_view.len()
                );
                (c.hooks.fatal)(c, BUILD_VISIBLE, &msg);
                return Err(Unwound);
            };
            entry.curtain = cur;
            entry.distance = f32::from_bits(dist.0);
            count += 1;
        }
        let man = c.object::<OcclusionMan>(this);
        let count = count as u32;
        man.in_view = in_view;
        man.in_view_count = count;
        if count == 0 {
            return Ok(());
        }
        // Sort by distance and build the planes of the nearest two.
        c.lend_object::<OcclusionMan, _>(this, |c| {
            let entries = this + IN_VIEW;
            gcall(
                c,
                QSORT,
                [entries, count, IN_VIEW_ENTRY, COMPARE_BY_DISTANCE],
            )
        })?;
        let man = c.object::<OcclusionMan>(this);
        let nearest = [man.in_view[0].curtain, man.in_view[1].curtain];
        let active = count.min(2);
        man.active = active as i32;
        man.mask = (1 << active) - 1;
        for (i, curtain_at) in (0..active).zip(nearest) {
            call_occlusion_man_build_occluder_planes(c, eye_at, curtain_at)?;
            gcall(
                c,
                UPLOAD_OCCLUDER,
                [
                    i,
                    curtain_at + curtain::PLANE,
                    curtain_at + curtain::FRUSTUM,
                ],
            )?;
        }
        Ok(())
    })
}

// --- Adapters, list 4. ---------------------------------------------------------------------------

/// Finish a function that made calls and returns a value.
fn done_v(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_get_slot_free_space(c: &mut Cpu) {
    adapt(c, e_get_slot_free_space)
}

fn e_get_slot_free_space(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_slot_free_space(c, a.w(0), a.w(1))))
}

fn a_format_slot_total_space(c: &mut Cpu) {
    adapt(c, e_format_slot_total_space)
}

fn e_format_slot_total_space(c: &mut Cpu, a: &Args) -> Done {
    format_slot_total_space(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_get_product_code(c: &mut Cpu) {
    adapt(c, e_get_product_code)
}

fn e_get_product_code(c: &mut Cpu, a: &Args) -> Done {
    get_product_code(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_get_num_slots(c: &mut Cpu) {
    adapt(c, e_get_num_slots)
}

fn e_get_num_slots(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_num_slots(c, a.w(0))?))
}

fn a_poll_card_status(c: &mut Cpu) {
    adapt(c, e_poll_card_status)
}

fn e_poll_card_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(poll_card_status(c, a.w(0))?))
}

fn a_get_save_type_tag(c: &mut Cpu) {
    adapt(c, e_get_save_type_tag)
}

fn e_get_save_type_tag(c: &mut Cpu, a: &Args) -> Done {
    get_save_type_tag(c, a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_format_slot_name(c: &mut Cpu) {
    adapt(c, e_format_slot_name)
}

fn e_format_slot_name(c: &mut Cpu, a: &Args) -> Done {
    format_slot_name(c, a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_mc_manager_dtor(c: &mut Cpu) {
    adapt(c, e_mc_manager_dtor)
}

fn e_mc_manager_dtor(c: &mut Cpu, a: &Args) -> Done {
    mc_manager_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_on_card_scanned(c: &mut Cpu) {
    adapt(c, e_on_card_scanned)
}

fn e_on_card_scanned(c: &mut Cpu, a: &Args) -> Done {
    on_card_scanned(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_return_to_slot_state(c: &mut Cpu) {
    adapt(c, e_return_to_slot_state)
}

fn e_return_to_slot_state(c: &mut Cpu, a: &Args) -> Done {
    return_to_slot_state(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_begin_slot_select(c: &mut Cpu) {
    adapt(c, e_begin_slot_select)
}

fn e_begin_slot_select(c: &mut Cpu, a: &Args) -> Done {
    begin_slot_select(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_begin_replay_write(c: &mut Cpu) {
    adapt(c, e_begin_replay_write)
}

fn e_begin_replay_write(c: &mut Cpu, a: &Args) -> Done {
    begin_replay_write(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_get_instance(c: &mut Cpu) {
    adapt(c, e_get_instance)
}

fn e_get_instance(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(get_instance(c)?))
}

fn a_occlusion_man_ctor(c: &mut Cpu) {
    adapt(c, e_occlusion_man_ctor)
}

fn e_occlusion_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(occlusion_man_ctor(c, a.w(0))))
}

fn a_occlusion_man_dtor(c: &mut Cpu) {
    adapt(c, e_occlusion_man_dtor)
}

fn e_occlusion_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    occlusion_man_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_occlusion_man_add_occluder(c: &mut Cpu) {
    adapt(c, e_occlusion_man_add_occluder)
}

fn e_occlusion_man_add_occluder(c: &mut Cpu, a: &Args) -> Done {
    occlusion_man_add_occluder(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_occlusion_man_remove_occluder(c: &mut Cpu) {
    adapt(c, e_occlusion_man_remove_occluder)
}

fn e_occlusion_man_remove_occluder(c: &mut Cpu, a: &Args) -> Done {
    occlusion_man_remove_occluder(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_occlusion_man_compare_by_distance(c: &mut Cpu) {
    adapt(c, e_occlusion_man_compare_by_distance)
}

fn e_occlusion_man_compare_by_distance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(occlusion_man_compare_by_distance(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_occlusion_man_build_occluder_planes(c: &mut Cpu) {
    adapt(c, e_occlusion_man_build_occluder_planes)
}

fn e_occlusion_man_build_occluder_planes(c: &mut Cpu, a: &Args) -> Done {
    occlusion_man_build_occluder_planes(c, a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_occlusion_man_build_visible(c: &mut Cpu) {
    adapt(c, e_occlusion_man_build_visible)
}

fn e_occlusion_man_build_visible(c: &mut Cpu, a: &Args) -> Done {
    occlusion_man_build_visible(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- List 5: the load and save setup, the per-frame state machine and more state handlers. ----

/// `MCManager_NextSlot(self)`, `MCManager_PrevSlot(self)`.
const NEXT_SLOT: u32 = 0x0024_1400;
const PREV_SLOT: u32 = 0x0024_1540;
/// `MCManager_ReadDirInfo(self, slot)`.
#[cfg(test)]
const READ_DIR_INFO: u32 = 0x0024_20c8;
/// `MCManager_FormatSaveDesc(self, n, dst)`.
#[cfg(test)]
const FORMAT_SAVE_DESC: u32 = 0x0023_cc78;
/// `BESaveInt_GetProfileSaveSize(iface)`.
#[cfg(test)]
const BE_PROFILE_SAVE_SIZE: u32 = 0x0015_2ba8;
/// `BENewPlayerInt_GetName(iface, id)`.
const BE_NEW_PLAYER_NAME: u32 = 0x0014_7170;
/// `UStr_Copy(dst, src)`.
#[cfg(test)]
const USTR_COPY: u32 = 0x002c_2508;
/// `GetHashValue32(str)`.
const GET_HASH_VALUE_32: u32 = 0x0031_7670;

/// The ASCII format of the save request (`"%s%s"`), of a file title (`"%s %d"`), of the save title
/// and the hashed names of the game options and of the replay file.
const STR_MATCH_FMT: u32 = 0x004a_2c80;
const STR_TITLE_FMT: u32 = 0x004a_2c88;
const STR_OV_GAME_OPTIONS: u32 = 0x0047_c138;
const STR_SSX3_FMT: u32 = 0x0047_c150;
const STR_MEM_FILE_NAME_REPLAY: u32 = 0x0047_c160;
/// `gp - 0x848`: the application object, whose `+0x8c` is the front end's locale.
const SSX_APP: u32 = 0x004a_28a8;
/// The locale object's table: slot 4 is `GetString(hash)`.
const LOCALE_VT: u32 = 4;
const LOCALE_GET_STRING: u32 = 0x20 / 8;
const APP_LOCALE: u32 = 0x8c;

/// More `MCManager` fields.
mod mgr_5 {
    /// What a save or load of the card is for (0 replay, 1 profile, else settings).
    pub const SAVE_MODE: u32 = 0xb4;
    /// How many files the card holds for it (4, 6 or 1) and the size of one.
    pub const MAX_FILES: u32 = 0xec;
    pub const SIZE: u32 = 0xf0;
    /// The request name (a wide string) and the title of the file.
    pub const REQUEST: u32 = 0x1b4;
    pub const TITLE: u32 = 0x234;
    /// What the screen offers.
    pub const SAVE_OK: u32 = 0xcc;
    pub const LOAD_OK: u32 = 0xd0;
    pub const DELETE_OK: u32 = 0xd4;
    pub const CANCEL_OK: u32 = 0xd8;
    /// The card changed since the screen looked.
    pub const CARD_CHANGED: u32 = 0xc8;
    /// A save, a delete is pending.
    pub const SAVE: u32 = 0xbc;
    pub const DELETE: u32 = 0xc0;
    /// The periodic card poll.
    pub const CHECK_CARD: u32 = 0x338;
    pub const CHECK_TICKS: u32 = 0x33c;
    /// The slot being checked, the last one checked.
    pub const CURR_CHECK: u32 = 0x42c;
    pub const LAST_CHECK: u32 = 0x430;
    /// The next file to delete.
    pub const DELETE_INDEX: u32 = 0x438;
    /// Callbacks (`int (*)()`): the screen's buttons.
    pub const CB_PROGRESS: u32 = 0x04;
    pub const CB_SAVE_DONE: u32 = 0x08;
    pub const CB_SAVE_PRESSED: u32 = 0x64;
    pub const CB_DELETE_PRESSED: u32 = 0x68;
    pub const CB_OVERWRITE: u32 = 0x70;
    pub const CB_DEVICE_SELECTED: u32 = 0x74;
    pub const CB_LOAD_PRESSED: u32 = 0x78;
    pub const CB_NEXT_DEVICE: u32 = 0x7c;
    pub const CB_PREV_DEVICE: u32 = 0x80;
    pub const CB_FORMAT_PRESSED: u32 = 0x88;
}

/// More slots of the card object's vtable.
mod card_5 {
    /// The per-frame update of the card object.
    pub const UPDATE: u32 = 0x18 / 8;
    /// `RequestInfo(slot)` (also: start the check of a device).
    pub const CHECK_DEVICE: u32 = 0x28 / 8;
    /// `DeleteFile(index)`.
    pub const DELETE_FILE: u32 = 0x50 / 8;
    /// The number of files.
    pub const FILE_COUNT: u32 = 0x68 / 8;
    /// `WriteFile(index, title)` of the corrupt-file screen.
    pub const SLOT_70: u32 = 0x70 / 8;
    /// `SetDataSize(size)`.
    pub const SET_DATA_SIZE: u32 = 0x98 / 8;
    /// `IsDeviceChanged(slot)`.
    pub const DEVICE_PRESENT: u32 = 0xd0 / 8;
    /// `ClearDeviceChanges(slot)`.
    pub const START_CHECK: u32 = 0xd8 / 8;
    /// `SetTitle(title)`.
    pub const SET_TITLE: u32 = 0x168 / 8;
    /// `ClearCardChanged()`.
    pub const CLEAR_CARD_CHANGED: u32 = 0x178 / 8;
    /// `IsInvalid()`, `IsDamaged()`, `IsAvailable()` (also: can save), `IsFormatted()`,
    /// `IsEncodingCorrect()`, `IsWrongDevice()`.
    pub const IS_INVALID: u32 = 0x188 / 8;
    pub const IS_DAMAGED: u32 = 0x198 / 8;
    pub const IS_FORMATTED: u32 = 0x1b8 / 8;
    pub const IS_ENCODING_CORRECT: u32 = 0x1d0 / 8;
    pub const IS_WRONG_DEVICE: u32 = 0x1d8 / 8;
    /// `CardChanged()`.
    pub const CARD_CHANGED: u32 = 0x1f8 / 8;
    /// Predicates of the highlighted file (`mFileCursor`).
    pub const FILE_STATUS_A: u32 = 0x208 / 8;
    pub const FILE_STATUS_B: u32 = 0x210 / 8;
    pub const HAS_FILE: u32 = 0x218 / 8;
    /// `int state()` of the save progress.
    pub const SAVE_STATE: u32 = 0x150 / 8;
}

/// The handler of each state 2..=0x38 (0: none): the compiled switch's jump table (`.rodata`
/// 0x47c280) resolved to the functions its case blocks call.
const STATE_HANDLERS: [u32; 0x37] = [
    0x0023_e4f8,
    0x0023_e540,
    0x0023_e820,
    0x0023_eb80,
    0x0023_ec00,
    0x0023_f698,
    0,
    0x0024_09c8,
    0x0023_ef68,
    0x0023_f050,
    0x0023_f0f8,
    0x0023_f308,
    0x0023_f3a0,
    0x0023_f438,
    0x0023_f4f8,
    0x0023_f578,
    0x0023_fbb8,
    0x0023_f2d8,
    0x0023_f150,
    0x0023_f1d8,
    0x0023_fd40,
    0x0023_f258,
    0x0024_0688,
    0x0024_0768,
    0x0024_0860,
    0x0024_0960,
    0x0024_0800,
    0x0024_02d0,
    0x0023_fff0,
    0x0024_00b0,
    0x0024_0130,
    0x0024_05d0,
    0x0023_ff00,
    0x0023_ffc0,
    0x0023_fc70,
    0x0023_fe70,
    0x0023_fd08,
    0x0024_0ab0,
    0x0024_0b88,
    0x0024_0c30,
    0x0024_0c90,
    0x0024_0cc0,
    0x0024_0d90,
    0x0024_0eb0,
    0x0024_0ee0,
    0x0024_0f10,
    0x0024_0f30,
    0x0023_e268,
    0x0023_e2c0,
    0x0023_e498,
    0x0023_e4f0,
    0x0023_e2c8,
    0x0023_e320,
    0x0023_e3c0,
    0x0023_e428,
];

/// `manager->notifier->requestState(state)`, keeping the notifier's answer.
fn request_state_v(c: &mut Cpu, this: u32, state: u32) -> R<u32> {
    gvcall(c, this, mgr::NOTIFIER, NOTIFY_STATE, &[state])
}

/// A card virtual call with one argument; the card object itself rides along (the register the
/// compiled caller loaded it into).
fn card_call_1(c: &mut Cpu, this: u32, slot: u32, a1: u32) -> R<u32> {
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, slot, &[a1, card])
}

/// A card predicate of the highlighted file: the cursor passed on.
fn file_call(c: &mut Cpu, this: u32, slot: u32) -> R<u32> {
    let cursor = rd32(c, this + mgr_4::FILE_CURSOR);
    card_call_1(c, this, slot, cursor)
}

/// The text `GetString(GetHashValue32(name))` of the front end's locale.
fn locale_string(c: &mut Cpu, name: u32) -> R<u32> {
    let app = rd32(c, SSX_APP);
    let locale = rd32(c, app + APP_LOCALE);
    let hash = gcall(c, GET_HASH_VALUE_32, [name])?;
    gvcall(c, locale, LOCALE_VT, LOCALE_GET_STRING, &[hash])
}

/// The shared body of `BeginLoad` and `BeginSave`: record the mode, set the card's mode, record
/// `last_file` and whether this is a save, size the card for the file type (replay: 4 files of
/// 0x80000 bytes, profile: 6, settings: 1) and build the request name from the product code and
/// the type's tag.
fn begin_card_op(c: &mut Cpu, this: u32, mode: u32, last_file: u32, save: bool) -> R<()> {
    wr32(c, this + mgr_5::SAVE_MODE, mode);
    gcall(c, SET_MODE, [this, 1])?;
    let mode = rd32(c, this + mgr_5::SAVE_MODE);
    wr32(c, this + mgr_4::FILE_LAST, last_file);
    wr32(c, this + mgr::OPERATION, save as u32);
    let size = match mode {
        0 => {
            wr32(c, this + mgr_5::MAX_FILES, 4);
            0x80000
        }
        1 => {
            wr32(c, this + mgr_5::MAX_FILES, 6);
            let _be = gcall(c, BE_GET_INSTANCE, [this])?;
            ssx3_game_be::library::call_be_library_get_interface(c, 5)?;
            ssx3_game_be::beintsavefile::call_be_save_int_get_profile_save_size(c)?
        }
        _ => {
            wr32(c, this + mgr_5::MAX_FILES, 1);
            let _be = gcall(c, BE_GET_INSTANCE, [this])?;
            ssx3_game_be::library::call_be_library_get_interface(c, 5)?;
            ssx3_game_be::beintsavefile::call_be_save_int_get_system_save_size(c)?
        }
    };
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, card_5::SET_DATA_SIZE, &[size, card])?;
    lend(c, 0x600, |c, base| {
        let (desc, tag, fmt) = (base, base + 0x200, base + 0x400);
        ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, fmt, STR_MATCH_FMT)?;
        call_get_product_code(c, desc)?;
        let mode = rd32(c, this + mgr_5::SAVE_MODE);
        call_get_save_type_tag(c, mode, tag)?;
        gcall(c, USTR_SPRINTF, [this + mgr_5::REQUEST, fmt, desc, tag])?;
        Ok(())
    })
}

/// `void MCManager_BeginLoad(this, mode)` (0x23c8f0): start a load of the file type `mode`.
pub fn begin_load(c: &mut Cpu, this: u32, mode: u32) -> R<()> {
    begin_card_op(c, this, mode, u32::MAX, false)
}

/// `void MCManager_BeginSave(this, mode, last_file)` (0x23cae8): start a save of the file type
/// `mode`.
pub fn begin_save(c: &mut Cpu, this: u32, mode: u32, last_file: u32) -> R<()> {
    begin_card_op(c, this, mode, last_file, true)
}

/// `void* MCManager_SetDataSize(this, size)` (0x23caa0): the card object's `SetDataSize` (the
/// card object itself passed on in `a2`), then remember `size`; the result is the card's.
pub fn set_data_size(c: &mut Cpu, this: u32, size: u32) -> R<u32> {
    let card = rd32(c, this + mgr::CARD);
    let r = gvcall(c, card, 0, card_5::SET_DATA_SIZE, &[size, card])?;
    wr32(c, this + mgr_5::SIZE, size);
    Ok(r)
}

/// `void* MCManager_SetDataSize_Wrapper(this, size)` (0x23cc58): `SetDataSize` and its result.
pub fn set_data_size_wrapper(c: &mut Cpu, this: u32, size: u32) -> R<u32> {
    call_set_data_size(c, this, size)
}

/// `void MCManager_FormatSaveDesc(this, n, dst)` (0x23cc78): the title of file `n` as a wide
/// string in `dst`: for the replay and profile types "<type tag> <n + 1>", for the settings
/// type the localised name of the game options, nothing for other values.
pub fn format_save_desc(c: &mut Cpu, this: u32, n: u32, dst: u32) -> R<()> {
    match rd32(c, this + mgr_5::SAVE_MODE) as i32 {
        0 | 1 => lend(c, 0x300, |c, base| {
            let (tag, fmt) = (base, base + 0x100);
            ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, fmt, STR_TITLE_FMT)?;
            let mode = rd32(c, this + mgr_5::SAVE_MODE);
            call_get_save_type_tag(c, mode, tag)?;
            gcall(c, USTR_SPRINTF, [dst, fmt, tag, n.wrapping_add(1)])?;
            Ok(())
        }),
        2 => {
            let text = locale_string(c, STR_OV_GAME_OPTIONS)?;
            ssx3_game_worldpainter::view_blend::call_ustr_copy(c, dst, text)?;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// `void MCManager_BuildSaveTitle(this, n)` (0x23cdb0): the title of file `n` (the description
/// above), formatted with the "SSX 3 %s" text and the name of the type (the replay's file name,
/// the profile's player name, the game options), handed to the card object and kept at `+0x234`.
pub fn build_save_title(c: &mut Cpu, this: u32, n: u32) -> R<()> {
    lend(c, 0x800, |c, base| {
        let (title, tmp, fmt, name) = (base, base + 0x200, base + 0x400, base + 0x600);
        call_format_save_desc(c, this, n, tmp)?;
        ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, fmt, STR_SSX3_FMT)?;
        match rd32(c, this + mgr_5::SAVE_MODE) {
            0 => {
                let text = locale_string(c, STR_MEM_FILE_NAME_REPLAY)?;
                gcall(c, USTR_SPRINTF, [tmp, fmt, text])?;
                gcall(c, USTR_SPRINTF, [title, tmp, n])?;
            }
            1 => {
                let _be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
                let iface = ssx3_game_be::library::call_be_library_get_interface(c, 1)?;
                let id = rd32(c, this + mgr_4::FILE_LAST);
                let player = gcall(c, BE_NEW_PLAYER_NAME, [iface, id])?;
                ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, name, player)?;
                gcall(c, USTR_SPRINTF, [title, fmt, name])?;
            }
            _ => {
                let text = locale_string(c, STR_OV_GAME_OPTIONS)?;
                ssx3_game_worldpainter::view_blend::call_ustr_copy(c, tmp, text)?;
                gcall(c, USTR_SPRINTF, [title, fmt, tmp])?;
            }
        }
        let card = rd32(c, this + mgr::CARD);
        gvcall(c, card, 0, card_5::SET_TITLE, &[title, card])?;
        ssx3_game_worldpainter::view_blend::call_ustr_copy(c, this + mgr_5::TITLE, title)?;
        Ok(())
    })
}

/// `void MCManager_UpdateMode1(this)` (0x23d660): update the card object; with the format
/// pending wait for the card to be idle; ask for the number of slots once; when the card is idle
/// set mode 0 and request state 3 (unless in one of the states 0x31..0x34, 0x36); then run the
/// handler of state 0x31, 0x33 or 0x36.
pub fn update_mode1(c: &mut Cpu, this: u32) -> R<()> {
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, card_5::UPDATE, &[card])?;
    if rd32(c, this + mgr_more::FORMAT_PENDING) != 0 {
        if card_busy(c, this)? {
            return Ok(());
        }
        wr32(c, this + mgr_more::FORMAT_PENDING, 0);
    }
    if rd32(c, this + mgr_4::NUM_SLOTS) as i32 == -1 {
        let n = call_get_num_slots(c, this)?;
        wr32(c, this + mgr_4::NUM_SLOTS, n);
    }
    if !card_busy(c, this)? {
        gcall(c, SET_MODE, [this, 0])?;
        let state = rd32(c, this + mgr::STATE);
        if !matches!(state, 0x31 | 0x32 | 0x33 | 0x34 | 0x36) {
            request_state(c, this, 3)?;
        }
    }
    match rd32(c, this + mgr::STATE) {
        0x31 => call_state31(c, this)?,
        0x33 => call_state33(c, this)?,
        0x36 => call_state36(c, this)?,
        _ => 0,
    };
    Ok(())
}

/// What the save and load screens (states 7 and 0x1d) offer: cancel always, save when the card
/// can save and the highlighted file is not taken, load when the card is formatted and sound and
/// the file is there, delete (not on the load screen) when the file exists.
fn offered_actions(c: &mut Cpu, this: u32) -> R<()> {
    let state = rd32(c, this + mgr::STATE);
    if state != 7 && state != 0x1d {
        return Ok(());
    }
    wr32(c, this + mgr_5::CANCEL_OK, 1);
    let save_ok = card_query(c, this, card_more::QUERY_1A8)?
        && file_call(c, this, card_5::FILE_STATUS_A)? == 0
        && file_call(c, this, card_5::FILE_STATUS_B)? == 0;
    wr32(c, this + mgr_5::SAVE_OK, save_ok as u32);
    let load_ok = card_query(c, this, card_5::IS_FORMATTED)?
        && card_query(c, this, card_5::IS_ENCODING_CORRECT)?
        && !card_query(c, this, card_5::IS_DAMAGED)?
        && !card_query(c, this, card_5::IS_WRONG_DEVICE)?
        && file_call(c, this, card_5::HAS_FILE)? != 0
        && file_call(c, this, card_5::FILE_STATUS_A)? == 0
        && file_call(c, this, card_5::FILE_STATUS_B)? == 0;
    wr32(c, this + mgr_5::LOAD_OK, load_ok as u32);
    if rd32(c, this + mgr::STATE) != 0x1d {
        let exists = file_call(c, this, card_5::HAS_FILE)?;
        wr32(c, this + mgr_5::DELETE_OK, exists);
    } else {
        wr32(c, this + mgr_5::DELETE_OK, 0);
    }
    Ok(())
}

/// Zero the device record of `slot`.
fn clear_device(c: &mut Cpu, this: u32, slot: u32) -> R<()> {
    let dev = this
        .wrapping_add(slot.wrapping_mul(dev_rec::SIZE))
        .wrapping_add(dev_rec::PRESENT_A);
    ssx3_game_libc::mem::call_ea_mem_set(c, dev, 0, dev_rec::SIZE)?;
    Ok(())
}

/// Refresh or clear the device record of the last checked slot, by whether the card is there; a
/// card that left the selected slot moves the selection on when nothing else is going on.
fn refresh_device(c: &mut Cpu, this: u32) -> R<()> {
    let last = rd32(c, this + mgr_5::LAST_CHECK);
    let dev = this.wrapping_add(last.wrapping_mul(dev_rec::SIZE));
    let plugged = rd32(c, dev.wrapping_add(dev_rec::PLUGGED_IN)) != 0;
    let there = card_call_1(c, this, card_slot::SLOT_HAS_CARD, last)? != 0;
    if plugged {
        if there {
            call_read_dir_info(c, this, last)?;
        } else {
            clear_device(c, this, last)?;
        }
        return Ok(());
    }
    if there {
        // A card arrived in the slot.
        let last = rd32(c, this + mgr_5::LAST_CHECK);
        if last == rd32(c, this + mgr::SLOT) {
            request_state(c, this, 0x31)?;
        } else {
            call_read_dir_info(c, this, last)?;
        }
        return Ok(());
    }
    // The card left the slot.
    let last = rd32(c, this + mgr_5::LAST_CHECK);
    clear_device(c, this, last)?;
    if rd32(c, this + mgr::SLOT) != rd32(c, this + mgr_5::LAST_CHECK) {
        return Ok(());
    }
    for cb in [
        mgr_5::CB_DEVICE_SELECTED,
        mgr_5::CB_SAVE_PRESSED,
        mgr_5::CB_LOAD_PRESSED,
        mgr_5::CB_DELETE_PRESSED,
        mgr_5::CB_FORMAT_PRESSED,
    ] {
        if callback(c, this, cb)? != 0 {
            return Ok(());
        }
    }
    for flag in [mgr_5::SAVE, mgr_5::DELETE] {
        if rd32(c, this + flag) != 0 {
            return Ok(());
        }
    }
    if callback(c, this, mgr_5::CB_LOAD_PRESSED)? != 0 {
        return Ok(());
    }
    call_next_slot(c, this)?;
    Ok(())
}

/// Move the selection with `step` (`NextSlot` or `PrevSlot`); when it changed, scan the card.
fn step_slot(c: &mut Cpu, this: u32, step: u32) -> R<()> {
    let old = rd32(c, this + mgr::SLOT);
    gcall(c, step, [this])?;
    if old != rd32(c, this + mgr::SLOT) {
        call_on_card_scanned(c, this)?;
    }
    Ok(())
}

/// Find the next device that changed and start its check; when it is not the selected one,
/// refresh the selected one's card info.
fn scan_devices(c: &mut Cpu, this: u32) -> R<()> {
    let mut slot = 0u32;
    loop {
        let n = call_get_num_slots(c, this)?;
        if (slot as i32) >= (n as i32) {
            return Ok(());
        }
        if card_call_1(c, this, card_5::DEVICE_PRESENT, slot)? == 0 {
            slot = slot.wrapping_add(1);
            continue;
        }
        let last = rd32(c, this + mgr_5::LAST_CHECK);
        if (last as i32) >= (slot as i32) {
            let n = call_get_num_slots(c, this)?;
            if rd32(c, this + mgr_5::LAST_CHECK) != n.wrapping_sub(1) {
                slot = slot.wrapping_add(1);
                continue;
            }
        }
        break;
    }
    wr32(c, this + mgr_5::CURR_CHECK, slot);
    wr32(c, this + mgr_5::LAST_CHECK, slot);
    let refresh = slot != rd32(c, this + mgr::SLOT);
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, card_5::CHECK_DEVICE, &[slot])?;
    wr32(c, this + mgr_5::CHECK_CARD, 1);
    let curr = rd32(c, this + mgr_5::CURR_CHECK);
    card_call_1(c, this, card_5::START_CHECK, curr)?;
    if refresh {
        let selected = rd32(c, this + mgr::SLOT);
        call_request_card_info(c, this, selected)?;
    }
    Ok(())
}

/// `void MCManager_UpdateStates(this)` (0x23d7d8): the state machine's step of the per-frame
/// update. Unless the manager is done (state 1): clear what the screen offers and update the card
/// object; while the card is busy or the state watches the card, work out what the screen offers
/// and latch a card change; with the card idle refresh the last checked device and handle the
/// device-select inputs; every few updates look for the next device that changed and check it;
/// then run the handler of the current state (the jump table of the compiled switch, resolved in
/// [`STATE_HANDLERS`]; `MCManager_UpdateStates` of the C++ is `ManagerLoadSaveUpdate`).
///
/// Not reproduced: the delivery of the interrupt events the old body polled inside the device
/// loop (native code charges no cycles).
pub fn update_states(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this + mgr::STATE) == 1 {
        return Ok(());
    }
    for off in [
        mgr_5::SAVE_OK,
        mgr_5::LOAD_OK,
        mgr_5::DELETE_OK,
        mgr_5::CANCEL_OK,
    ] {
        wr32(c, this + off, 0);
    }
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, card_5::UPDATE, &[card])?;
    let busy = card_busy(c, this)?;
    let state = rd32(c, this + mgr::STATE);
    if busy || !matches!(state, 0x14 | 0x24 | 0x25 | 0x1c | 0xc) {
        offered_actions(c, this)?;
        if card_query(c, this, card_5::CARD_CHANGED)? {
            wr32(c, this + mgr_5::CARD_CHANGED, 1);
            let card = rd32(c, this + mgr::CARD);
            gvcall(c, card, 0, card_5::CLEAR_CARD_CHANGED, &[card])?;
        }
    }
    if !card_busy(c, this)? {
        let state = rd32(c, this + mgr::STATE);
        let watching = !matches!(
            state,
            0x14 | 0x24 | 0x25 | 0x1c | 0xc | 0x31 | 0x32 | 0x33 | 0x34 | 0x35 | 0x36
        );
        if watching && (rd32(c, this + mgr_5::LAST_CHECK) as i32) >= 0 {
            refresh_device(c, this)?;
        }
    }
    if !card_busy(c, this)? {
        if rd32(c, this + mgr_5::CHECK_CARD) != 0 {
            wr32(c, this + mgr_5::CHECK_CARD, 0);
            wr32(c, this + mgr_5::CHECK_TICKS, 5);
        }
        let state = rd32(c, this + mgr::STATE);
        if state == 7 || state == 0x1d {
            if callback(c, this, mgr_5::CB_NEXT_DEVICE)? != 0 {
                step_slot(c, this, NEXT_SLOT)?;
            } else if callback(c, this, mgr_5::CB_PREV_DEVICE)? != 0 {
                step_slot(c, this, PREV_SLOT)?;
            }
        }
    }
    let state = rd32(c, this + mgr::STATE);
    let mut scan = false;
    if matches!(state, 7 | 0x16 | 0x14 | 0x1d | 4 | 0x17 | 0x18 | 9 | 0xa) {
        let ticks = rd32(c, this + mgr_5::CHECK_TICKS).wrapping_sub(1);
        let checking = rd32(c, this + mgr_5::CHECK_CARD) != 0;
        wr32(c, this + mgr_5::CHECK_TICKS, ticks);
        if !checking && (ticks as i32) <= 0 {
            scan = !card_busy(c, this)?;
        }
    }
    if scan {
        scan_devices(c, this)?;
    }
    let index = rd32(c, this + mgr::STATE).wrapping_sub(2);
    if index < STATE_HANDLERS.len() as u32 {
        let handler = STATE_HANDLERS[index as usize];
        if handler != 0 {
            gcall(c, handler, [this])?;
        }
    }
    Ok(())
}

/// `void MCManager_State31(this)` (0x23e268): when the card is idle, request state 0x32.
pub fn state31(c: &mut Cpu, this: u32) -> R<()> {
    request_when_idle(c, this, 0x32)
}

/// `void MCManager_State32(this)` (0x23e2c0) and `State34` (0x23e4f0): nothing.
pub fn state32(_c: &mut Cpu, _this: u32) {}

/// `int MCManager_ClassifyCardState(this, flag)` (0x23e8a0): look at the card and request the
/// matching state: with a card that is formatted, sound and in the right device: state 6 when
/// `flag` (nothing otherwise); with an available card that is not: state 7 (a save pending) or
/// 0x1d; with no card: 5 when it is invalid, damaged or in the wrong device, else 4 unless the
/// state already is 4. The result is the notifier's answer (0 when nothing was requested).
pub fn classify_card_state(c: &mut Cpu, this: u32, flag: u32) -> R<u32> {
    if card_query(c, this, card_more::QUERY_1A8)? {
        let good = card_query(c, this, card_5::IS_FORMATTED)?
            && card_query(c, this, card_5::IS_ENCODING_CORRECT)?
            && !card_query(c, this, card_5::IS_DAMAGED)?
            && !card_query(c, this, card_5::IS_WRONG_DEVICE)?;
        if good {
            return if flag == 0 {
                Ok(0)
            } else {
                request_state_v(c, this, 6)
            };
        }
        let state = if rd32(c, this + mgr::OPERATION) == 0 {
            0x1d
        } else {
            7
        };
        return request_state_v(c, this, state);
    }
    if card_query(c, this, card_5::IS_INVALID)?
        || card_query(c, this, card_5::IS_DAMAGED)?
        || card_query(c, this, card_5::IS_WRONG_DEVICE)?
    {
        return request_state_v(c, this, 5);
    }
    if rd32(c, this + mgr::STATE) == 4 {
        return Ok(0);
    }
    request_state_v(c, this, 4)
}

/// `void MCManager_State0D(this)` (0x23f308): request state 0xf when the highlighted file is not
/// there and the second predicate is clear, else 0xe.
pub fn state0d(c: &mut Cpu, this: u32) -> R<()> {
    let mut state = 0xe;
    if file_call(c, this, card_5::HAS_FILE)? == 0 && file_call(c, this, card_5::FILE_STATUS_A)? == 0
    {
        state = 0xf;
    }
    request_state(c, this, state)
}

/// `void MCManager_State11_Save(this)` (0x23f578): count the wait down and update the progress
/// fraction (done / total, PS2 floats); when the card is finished end the progress; else when the
/// card's save state is not 1 end it only if finished again; else with the save complete close
/// the card (state 0x12) or report the remaining words to the progress callback and end the
/// progress when it says so.
pub fn state11_save(c: &mut Cpu, this: u32) -> R<()> {
    let done = rd32(c, this + mgr_more::PROGRESS_DONE);
    let total = rd32(c, this + mgr_more::PROGRESS_TOTAL);
    let wait = rd32(c, this + mgr::WAIT);
    wr32(c, this + mgr::WAIT, wait.wrapping_sub(1));
    let fraction = FpuF32::from_i32(done as i32).div(FpuF32::from_i32(total as i32));
    wr32(c, this + mgr_more::PROGRESS_FRACTION, fraction.0);
    if card_query(c, this, card_more::QUERY_248)? {
        call_end_progress(c, this, 1)?;
        return Ok(());
    }
    let card = rd32(c, this + mgr::CARD);
    if gvcall(c, card, 0, card_5::SAVE_STATE, &[card])? != 1 {
        if card_query(c, this, card_more::QUERY_248)? {
            call_end_progress(c, this, 1)?;
        }
        return Ok(());
    }
    let done = rd32(c, this + mgr_more::PROGRESS_DONE) as i32;
    let total = rd32(c, this + mgr_more::PROGRESS_TOTAL) as i32;
    if done >= total {
        call_card_set_state18(c, this)?;
        callback(c, this, mgr_5::CB_SAVE_DONE)?;
        request_state(c, this, 0x12)
    } else {
        let f = rd32(c, this + mgr_5::CB_PROGRESS);
        if gcall(c, f, [total.wrapping_sub(done) as u32])? == 0 {
            call_end_progress(c, this, 1)?;
        }
        Ok(())
    }
}

/// `void MCManager_SetSlot(this, slot)` (0x23fb18): select the save slot.
pub fn set_slot(c: &mut Cpu, this: u32, slot: u32) {
    wr32(c, this + mgr::SLOT, slot);
}

/// `void MCManager_State16(this)` (0x23fd40): when the card is idle: with the format pending, or
/// the card available, run the done callback (end the operation), else the retry callback
/// (operation done), else the delete-pressed callback: pressed hands the file and title to the
/// card (slot `0x70`) and requests state 0x19, else the overwrite callback requests state 0xd.
/// With no card (and no format pending) request state 4.
pub fn state16(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if rd32(c, this + mgr_5::CHECK_CARD) == 0 && !card_query(c, this, card_more::QUERY_1A8)? {
        return request_state(c, this, 4);
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        call_end_operation(c, this, 0)?;
        return Ok(());
    }
    if callback(c, this, mgr::CB_RETRY)? != 0 {
        call_on_operation_done(c, this)?;
        return Ok(());
    }
    if callback(c, this, mgr_5::CB_DELETE_PRESSED)? == 0 {
        if callback(c, this, mgr_5::CB_OVERWRITE)? != 0 {
            request_state(c, this, 0xd)?;
        }
        return Ok(());
    }
    let card = rd32(c, this + mgr::CARD);
    let cursor = rd32(c, this + mgr_4::FILE_CURSOR);
    gvcall(c, card, 0, card_5::SLOT_70, &[cursor, this + mgr_5::TITLE])?;
    request_state(c, this, 0x19)
}

/// `void MCManager_State1E(this)` (0x23fff0): when the card is idle: no card requests state 4;
/// else the load-pressed callback requests state 0x1f, else the done callback state 0x1d.
pub fn state1e(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if !card_query(c, this, card_more::QUERY_1A8)? {
        return request_state(c, this, 4);
    }
    if callback(c, this, mgr_5::CB_LOAD_PRESSED)? != 0 {
        return request_state(c, this, 0x1f);
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        request_state(c, this, 0x1d)?;
    }
    Ok(())
}

/// `void MCManager_State09(this)` (0x2409c8): when the card is idle: no card requests state 4;
/// a finished card (predicate `0x248`) state 0x14; else the overwrite callback requests state
/// 0xd, and when it says no the done callback requests state 1.
pub fn state09(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if !card_query(c, this, card_more::QUERY_1A8)? {
        return request_state(c, this, 4);
    }
    if card_query(c, this, card_more::QUERY_248)? {
        return request_state(c, this, 0x14);
    }
    if callback(c, this, mgr_5::CB_OVERWRITE)? != 0 {
        return request_state(c, this, 0xd);
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        request_state(c, this, 1)?;
    }
    Ok(())
}

/// `void MCManager_State2B(this)` (0x240cc0): when the card is idle: no card requests state 4;
/// the delete-pressed callback state 0x2c; the done callback state 6; else ask the card for the
/// info of the selected slot.
pub fn state2b(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    if !card_query(c, this, card_more::QUERY_1A8)? {
        return request_state(c, this, 4);
    }
    if callback(c, this, mgr_5::CB_DELETE_PRESSED)? != 0 {
        return request_state(c, this, 0x2c);
    }
    if callback(c, this, mgr::CB_DONE)? != 0 {
        return request_state(c, this, 6);
    }
    let slot = rd32(c, this + mgr::SLOT);
    card_call_1(c, this, card_5::CHECK_DEVICE, slot)?;
    Ok(())
}

/// `void MCManager_State2C_Delete(this)` (0x240d90): count the wait down; when the card is idle
/// and the wait is up: a finished card requests state 0x2d; else, while files are left to delete
/// (`+0x438` below the card's count) delete the current one if the card says it is there and
/// step on, else request state 0x2e.
pub fn state2c_delete(c: &mut Cpu, this: u32) -> R<()> {
    let wait = rd32(c, this + mgr::WAIT).wrapping_sub(1);
    wr32(c, this + mgr::WAIT, wait);
    if card_busy(c, this)? {
        return Ok(());
    }
    if (rd32(c, this + mgr::WAIT) as i32) > 0 {
        return Ok(());
    }
    if card_query(c, this, card_more::QUERY_248)? {
        return request_state(c, this, 0x2d);
    }
    let card = rd32(c, this + mgr::CARD);
    let count = gvcall(c, card, 0, card_5::FILE_COUNT, &[card])?;
    let index = rd32(c, this + mgr_5::DELETE_INDEX);
    if (index as i32) >= (count as i32) {
        return request_state(c, this, 0x2e);
    }
    if card_call_1(c, this, card_5::FILE_STATUS_A, index)? != 0 {
        let index = rd32(c, this + mgr_5::DELETE_INDEX);
        card_call_1(c, this, card_5::DELETE_FILE, index)?;
    }
    let index = rd32(c, this + mgr_5::DELETE_INDEX);
    wr32(c, this + mgr_5::DELETE_INDEX, index.wrapping_add(1));
    Ok(())
}

// --- Adapters, list 5. -------------------------------------------------------------------------

fn a_begin_load(c: &mut Cpu) {
    adapt(c, e_begin_load)
}

fn e_begin_load(c: &mut Cpu, a: &Args) -> Done {
    begin_load(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_begin_save(c: &mut Cpu) {
    adapt(c, e_begin_save)
}

fn e_begin_save(c: &mut Cpu, a: &Args) -> Done {
    begin_save(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_set_data_size(c: &mut Cpu) {
    adapt(c, e_set_data_size)
}

fn e_set_data_size(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_data_size(c, a.w(0), a.w(1))?))
}

fn a_set_data_size_wrapper(c: &mut Cpu) {
    adapt(c, e_set_data_size_wrapper)
}

fn e_set_data_size_wrapper(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_data_size_wrapper(c, a.w(0), a.w(1))?))
}

fn a_format_save_desc(c: &mut Cpu) {
    adapt(c, e_format_save_desc)
}

fn e_format_save_desc(c: &mut Cpu, a: &Args) -> Done {
    format_save_desc(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_build_save_title(c: &mut Cpu) {
    adapt(c, e_build_save_title)
}

fn e_build_save_title(c: &mut Cpu, a: &Args) -> Done {
    build_save_title(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_update_mode1(c: &mut Cpu) {
    adapt(c, e_update_mode1)
}

fn e_update_mode1(c: &mut Cpu, a: &Args) -> Done {
    update_mode1(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_update_states(c: &mut Cpu) {
    adapt(c, e_update_states)
}

fn e_update_states(c: &mut Cpu, a: &Args) -> Done {
    update_states(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state31(c: &mut Cpu) {
    adapt(c, e_state31)
}

fn e_state31(c: &mut Cpu, a: &Args) -> Done {
    state31(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state0d(c: &mut Cpu) {
    adapt(c, e_state0d)
}

fn e_state0d(c: &mut Cpu, a: &Args) -> Done {
    state0d(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state11_save(c: &mut Cpu) {
    adapt(c, e_state11_save)
}

fn e_state11_save(c: &mut Cpu, a: &Args) -> Done {
    state11_save(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state16(c: &mut Cpu) {
    adapt(c, e_state16)
}

fn e_state16(c: &mut Cpu, a: &Args) -> Done {
    state16(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state1e(c: &mut Cpu) {
    adapt(c, e_state1e)
}

fn e_state1e(c: &mut Cpu, a: &Args) -> Done {
    state1e(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state09(c: &mut Cpu) {
    adapt(c, e_state09)
}

fn e_state09(c: &mut Cpu, a: &Args) -> Done {
    state09(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state2b(c: &mut Cpu) {
    adapt(c, e_state2b)
}

fn e_state2b(c: &mut Cpu, a: &Args) -> Done {
    state2b(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state2c_delete(c: &mut Cpu) {
    adapt(c, e_state2c_delete)
}

fn e_state2c_delete(c: &mut Cpu, a: &Args) -> Done {
    state2c_delete(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state32(c: &mut Cpu) {
    adapt(c, e_state32)
}

fn e_state32(c: &mut Cpu, a: &Args) -> Done {
    state32(c, a.w(0));
    Ok(Out::VOID)
}

fn a_classify_card_state(c: &mut Cpu) {
    adapt(c, e_classify_card_state)
}

fn e_classify_card_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(classify_card_state(c, a.w(0), a.w(1))?))
}

fn a_set_slot(c: &mut Cpu) {
    adapt(c, e_set_slot)
}

fn e_set_slot(c: &mut Cpu, a: &Args) -> Done {
    set_slot(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

// --- List 6: the file and slot navigation, the save writes. -------------------------------------

/// `MCManager_ClampFileIndex(self)`.
#[cfg(test)]
const CLAMP_FILE_INDEX: u32 = 0x0024_10d0;
/// The unit text of the free-space line (the total's is `STR_TOTAL_UNIT`).
const STR_FREE_UNIT: u32 = 0x004a_2c90;

/// More `MCManager` fields.
mod mgr_6 {
    /// Whether the file and slot lists wrap around.
    pub const WRAP: u32 = 0x100;
    /// Cleared by the slot steps.
    pub const CLEARED: u32 = 0xe0;
}

/// More slots of the card object's vtable.
mod card_6 {
    /// `WriteFile1(a, b, c)` and `WriteFile2(a, b, c)`.
    pub const WRITE_BY_NAME: u32 = 0x120 / 8;
    pub const WRITE_BY_SLOT: u32 = 0x130 / 8;
    /// `int maxFiles()`.
    pub const MAX_FILES: u32 = 0x220 / 8;
}

/// `void MCManager_State2F(this)` (0x240f10): reset the manager.
pub fn state2f(c: &mut Cpu, this: u32) -> R<()> {
    call_reset(c, this)?;
    Ok(())
}

/// The two save writes: flag the save as active, call the card object's slot with the three
/// arguments passed on, remember the third.
fn write_save(c: &mut Cpu, this: u32, slot: u32, a: u32, b: u32, d: u32) -> R<()> {
    let card = rd32(c, this + mgr::CARD);
    wr32(c, SAVE_ACTIVE, 1);
    gvcall(c, card, 0, slot, &[a, b, d])?;
    wr32(c, this + mgr_more::PROGRESS_DONE, d);
    Ok(())
}

/// `void MCManager_WriteSaveByName(this, a, b, c)` (0x240fb0).
pub fn write_save_by_name(c: &mut Cpu, this: u32, a: u32, b: u32, d: u32) -> R<()> {
    write_save(c, this, card_6::WRITE_BY_NAME, a, b, d)
}

/// `void MCManager_WriteSaveBySlot(this, a, b, c)` (0x241050).
pub fn write_save_by_slot(c: &mut Cpu, this: u32, a: u32, b: u32, d: u32) -> R<()> {
    write_save(c, this, card_6::WRITE_BY_SLOT, a, b, d)
}

/// The card object's `maxFiles()` (the card itself rides along in `a1`).
fn card_max_files(c: &mut Cpu, this: u32) -> R<()> {
    card_query_raw(c, this, card_6::MAX_FILES)
}

/// A card call whose answer stays in `v0` (the old bodies compare the whole register).
fn card_query_raw(c: &mut Cpu, this: u32, slot: u32) -> R<()> {
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, slot, &[card])?;
    Ok(())
}

/// `int MCManager_ClampFileIndex(this)` (0x2410d0): the smaller of the file count at `+0xec` and
/// the card's; the card is asked again for the result when its count is not larger.
pub fn clamp_file_index(c: &mut Cpu, this: u32) -> R<u32> {
    card_max_files(c, this)?;
    let own = rd32(c, this + mgr_5::MAX_FILES);
    if (own as i32 as i64) < c.g[V0][0] as i64 {
        return Ok(own);
    }
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, card_6::MAX_FILES, &[card])
}

/// `void MCManager_PrevFile(this)` (0x241678): the file cursor one down; from 0 to the last file
/// when the list wraps.
pub fn prev_file(c: &mut Cpu, this: u32) -> R<()> {
    let cursor = rd32(c, this + mgr_4::FILE_CURSOR) as i32;
    if cursor > 0 {
        wr32(c, this + mgr_4::FILE_CURSOR, cursor.wrapping_sub(1) as u32);
    } else if rd32(c, this + mgr_6::WRAP) != 0 {
        let n = call_clamp_file_index(c, this)?;
        wr32(c, this + mgr_4::FILE_CURSOR, n.wrapping_sub(1));
    }
    Ok(())
}

/// `void MCManager_NextFile(this)` (0x2416c0): the file cursor one up; past the last file to 0
/// when the list wraps.
pub fn next_file(c: &mut Cpu, this: u32) -> R<()> {
    let last = (call_clamp_file_index(c, this)? as i32).wrapping_sub(1);
    let cursor = rd32(c, this + mgr_4::FILE_CURSOR) as i32;
    if cursor < last {
        wr32(c, this + mgr_4::FILE_CURSOR, cursor.wrapping_add(1) as u32);
    } else if rd32(c, this + mgr_6::WRAP) != 0 {
        wr32(c, this + mgr_4::FILE_CURSOR, 0);
    }
    Ok(())
}

/// Whether the card has the file of slot `s` (the card object rides along in `a2`).
fn slot_has_file(c: &mut Cpu, this: u32, s: i32) -> R<bool> {
    Ok(card_call_1(c, this, card_slot::SLOT_HAS_CARD, s as u32)? != 0)
}

/// The end of the slot steps: when the slot changed, set it and refresh; then clear `+0xe0`.
fn finish_slot_step(c: &mut Cpu, this: u32, s: i32) -> R<()> {
    if rd32(c, this + mgr::SLOT) as i32 != s {
        call_set_slot(c, this, s as u32)?;
        call_refresh_slot(c, this)?;
    }
    wr32(c, this + mgr_6::CLEARED, 0);
    Ok(())
}

/// The last resort of a slot step on a list that does not wrap: the end the step ran into
/// (`probe`) without a file falls back to the current slot, and to 0 when that has none either.
fn settle_slot(c: &mut Cpu, this: u32, mut s: i32, probe: i32) -> R<i32> {
    if !slot_has_file(c, this, probe)? {
        s = rd32(c, this + mgr::SLOT) as i32;
        if !slot_has_file(c, this, s)? {
            s = 0;
        }
    }
    Ok(s)
}

/// `void MCManager_NextSlot(this)` (0x241400): step the slot to the next one with a file.
pub fn next_slot(c: &mut Cpu, this: u32) -> R<()> {
    let mut n = rd32(c, this + mgr_4::NUM_SLOTS) as i32;
    let mut s = rd32(c, this + mgr::SLOT) as i32;
    if n == -1 {
        return Ok(());
    }
    let mut first = true;
    loop {
        if !first {
            let at_end = s == n.wrapping_sub(1);
            if (at_end || rd32(c, this + mgr_6::WRAP) != 0)
                && (s == rd32(c, this + mgr::SLOT) as i32 || rd32(c, this + mgr_6::WRAP) != 1)
            {
                break;
            }
        }
        first = false;
        if s < n.wrapping_sub(1) {
            s = s.wrapping_add(1);
        } else if rd32(c, this + mgr_6::WRAP) != 0 {
            s = 0;
        }
        if slot_has_file(c, this, s)? {
            break;
        }
        n = rd32(c, this + mgr_4::NUM_SLOTS) as i32;
    }
    if rd32(c, this + mgr_6::WRAP) == 0 {
        let last = (rd32(c, this + mgr_4::NUM_SLOTS) as i32).wrapping_sub(1);
        if s == last {
            s = settle_slot(c, this, s, s)?;
        }
    }
    finish_slot_step(c, this, s)
}

/// `void MCManager_PrevSlot(this)` (0x241540): step the slot to the previous one with a file.
pub fn prev_slot(c: &mut Cpu, this: u32) -> R<()> {
    let n = rd32(c, this + mgr_4::NUM_SLOTS) as i32;
    let mut s = rd32(c, this + mgr::SLOT) as i32;
    if n == -1 {
        return Ok(());
    }
    let mut first = true;
    loop {
        if !first
            && (s == 0 || rd32(c, this + mgr_6::WRAP) != 0)
            && (s == rd32(c, this + mgr::SLOT) as i32 || rd32(c, this + mgr_6::WRAP) != 1)
        {
            break;
        }
        first = false;
        if s <= 0 {
            if rd32(c, this + mgr_6::WRAP) != 0 {
                s = (rd32(c, this + mgr_4::NUM_SLOTS) as i32).wrapping_sub(1);
            }
        } else {
            s -= 1;
        }
        if slot_has_file(c, this, s)? {
            break;
        }
    }
    if rd32(c, this + mgr_6::WRAP) == 0 && s == 0 {
        s = settle_slot(c, this, s, 0)?;
    }
    finish_slot_step(c, this, s)
}

/// `void MCManager_FormatSlotFreeSpace(this, slot, dst)` (0x241928): format the slot's free
/// space into `dst`; nothing when the device is not plugged in or one of its three presence
/// words is zero.
pub fn format_slot_free_space(c: &mut Cpu, this: u32, slot: u32, dst: u32) -> R<()> {
    let dev = this.wrapping_add(slot.wrapping_mul(dev_rec::SIZE));
    for off in [
        dev_rec::PLUGGED_IN,
        dev_rec::PRESENT_A,
        dev_rec::PRESENT_B,
        dev_rec::PRESENT_C,
    ] {
        if rd32(c, dev.wrapping_add(off)) == 0 {
            return Ok(());
        }
    }
    lend(c, 0x400, |c, base| {
        let unit = base;
        let fmt = base + 0x200;
        ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, unit, STR_FREE_UNIT)?;
        ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, fmt, STR_TOTAL_FMT)?;
        let free = rd32(c, dev.wrapping_add(dev_rec::FREE_SPACE));
        gcall(c, USTR_SPRINTF, [dst, fmt, free, unit])?;
        Ok(())
    })
}

/// `void MCManager_ReadCurrentDirInfo(this)` (0x241fb0): read the directory info of the current
/// slot.
pub fn read_current_dir_info(c: &mut Cpu, this: u32) -> R<()> {
    let slot = rd32(c, this + mgr_more::REQUESTED_SLOT);
    call_read_dir_info(c, this, slot)?;
    Ok(())
}

// --- Adapters, list 6. ---------------------------------------------------------------------------

fn a_state2f(c: &mut Cpu) {
    adapt(c, e_state2f)
}

fn e_state2f(c: &mut Cpu, a: &Args) -> Done {
    state2f(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_prev_file(c: &mut Cpu) {
    adapt(c, e_prev_file)
}

fn e_prev_file(c: &mut Cpu, a: &Args) -> Done {
    prev_file(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_next_file(c: &mut Cpu) {
    adapt(c, e_next_file)
}

fn e_next_file(c: &mut Cpu, a: &Args) -> Done {
    next_file(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_next_slot(c: &mut Cpu) {
    adapt(c, e_next_slot)
}

fn e_next_slot(c: &mut Cpu, a: &Args) -> Done {
    next_slot(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_prev_slot(c: &mut Cpu) {
    adapt(c, e_prev_slot)
}

fn e_prev_slot(c: &mut Cpu, a: &Args) -> Done {
    prev_slot(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_read_current_dir_info(c: &mut Cpu) {
    adapt(c, e_read_current_dir_info)
}

fn e_read_current_dir_info(c: &mut Cpu, a: &Args) -> Done {
    read_current_dir_info(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_write_save_by_name(c: &mut Cpu) {
    adapt(c, e_write_save_by_name)
}

fn e_write_save_by_name(c: &mut Cpu, a: &Args) -> Done {
    write_save_by_name(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_write_save_by_slot(c: &mut Cpu) {
    adapt(c, e_write_save_by_slot)
}

fn e_write_save_by_slot(c: &mut Cpu, a: &Args) -> Done {
    write_save_by_slot(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_clamp_file_index(c: &mut Cpu) {
    adapt(c, e_clamp_file_index)
}

fn e_clamp_file_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(clamp_file_index(c, a.w(0))?))
}

fn a_format_slot_free_space(c: &mut Cpu) {
    adapt(c, e_format_slot_free_space)
}

fn e_format_slot_free_space(c: &mut Cpu, a: &Args) -> Done {
    format_slot_free_space(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

// --- List 6: the checks of the idle states. -------------------------------------------------------

/// `MCManager_PollCardStatus(self)`.
#[cfg(test)]
const POLL_CARD_STATUS: u32 = 0x0024_1cd8;
/// `MCManager_ReadCurrentDirInfo(self)`.
#[cfg(test)]
const READ_CURRENT_DIR_INFO: u32 = 0x0024_1fb0;

/// More `MCManager` fields: what the screen offers, as flags.
mod mgr_7 {
    pub const FLAG_120: u32 = 0x120;
    pub const FLAG_124: u32 = 0x124;
    pub const FLAG_128: u32 = 0x128;
    /// Callback: whether the load button is pressed.
    pub const CB_LOAD_PRESSED: u32 = 0x78;
}

/// More slots of the card object's vtable (predicates of the idle checks).
mod card_7 {
    pub const IS_FORMATTED: u32 = 0x1b8 / 8;
    pub const IS_ENCODING_CORRECT: u32 = 0x1d0 / 8;
    pub const IS_DAMAGED: u32 = 0x198 / 8;
    pub const IS_WRONG_DEVICE: u32 = 0x1d8 / 8;
    pub const QUERY_68: u32 = 0x68 / 8;
    pub const QUERY_A0: u32 = 0xa0 / 8;
    pub const QUERY_B8: u32 = 0xb8 / 8;
    pub const QUERY_C8: u32 = 0xc8 / 8;
}

/// The card is formatted, encoded right, not damaged and on the right device.
fn card_ready(c: &mut Cpu, this: u32) -> R<bool> {
    Ok(card_query(c, this, card_7::IS_FORMATTED)?
        && card_query(c, this, card_7::IS_ENCODING_CORRECT)?
        && !card_query(c, this, card_7::IS_DAMAGED)?
        && !card_query(c, this, card_7::IS_WRONG_DEVICE)?)
}

/// `void MCManager_State03_Check(this)` (0x23e540): when the card is idle, decide from the status
/// word what the check found.
pub fn state03_check(c: &mut Cpu, this: u32) -> R<()> {
    if card_busy(c, this)? {
        return Ok(());
    }
    let quit = rd32(c, this + mgr::OPERATION) != 0
        || rd32(c, this + mgr::FLAG_C0) != 0
        || callback(c, this, mgr_7::CB_LOAD_PRESSED)? != 0;
    if rd32(c, this + mgr_7::FLAG_128) != 0 && rd32(c, this + mgr::FLAG_C8) != 0 && quit {
        return request_state(c, this, 0x38);
    }
    let held = rd32(c, this + mgr::STATUS);
    if call_poll_card_status(c, this)? != 0 {
        let status = rd32(c, this + mgr::STATUS);
        let mut skip_scan = false;
        if (rd32(c, this + mgr_7::FLAG_124) != 0 || quit) && status & 8 != 0 {
            call_set_state_no_card(c, this)?;
            return Ok(());
        }
        if status & 8 == 0 {
            if status & 1 != 0 {
                return request_state(c, this, 5);
            }
            if rd32(c, this + mgr_7::FLAG_120) != 0 && status & 0x10 != 0 {
                return request_state(c, this, 0x27);
            }
        } else {
            skip_scan = true;
        }
        if !skip_scan && held & 8 != 0 || status == 0 && held & !4 != 0 {
            call_on_card_scanned(c, this)?;
            return Ok(());
        }
    }
    if !quit {
        if rd32(c, this + mgr::FLAG_C8) != 0 {
            wr32(c, this + mgr::FLAG_C8, 0);
            call_return_to_slot_state(c, this)?;
            return Ok(());
        }
        if rd32(c, this + mgr::STATUS) & 8 != 0 {
            return request_state(c, this, 0x31);
        }
    }
    let operation = rd32(c, this + mgr::OPERATION) != 0;
    let ready = card_ready(c, this)?;
    if operation {
        request_state(c, this, if ready { 6 } else { 7 })
    } else {
        request_state(c, this, if ready { 6 } else { 0x1d })
    }
}

/// `void MCManager_State06_Check(this)` (0x23ec00): as state 3 while the card is read: counts the
/// wait down, then decides from the status word and the card's predicates.
pub fn state06_check(c: &mut Cpu, this: u32) -> R<()> {
    let polled = call_poll_card_status(c, this)? != 0;
    let wait = rd32(c, this + mgr::WAIT) as i32;
    wr32(c, this + mgr::WAIT, wait.wrapping_sub(1) as u32);
    if wait > 0 {
        return Ok(());
    }
    if card_busy(c, this)? {
        return Ok(());
    }
    if rd32(c, this + mgr::FLAG_C8) != 0 {
        let busy = rd32(c, this + mgr::OPERATION) != 0
            || rd32(c, this + mgr::FLAG_C0) != 0
            || callback(c, this, mgr_7::CB_LOAD_PRESSED)? != 0;
        if rd32(c, this + mgr_7::FLAG_128) != 0 && busy {
            return request_state(c, this, 0x38);
        }
        if card_ready(c, this)? {
            return request_state(c, this, 6);
        }
    }
    if rd32(c, this + mgr::OPERATION) != 0 {
        let status = rd32(c, this + mgr::STATUS);
        if status & 8 == 0 {
            if status & 1 != 0 {
                return request_state(c, this, 0x14);
            }
            if card_ready(c, this)? && !card_query(c, this, card_7::QUERY_68)? {
                let a = card_query_raw_v(c, this, card_7::QUERY_B8)? as i32;
                let b = card_query_raw_v(c, this, card_7::QUERY_A0)? as i32;
                if b < a || !card_query(c, this, card_7::QUERY_C8)? {
                    return request_state(c, this, 0x15);
                }
            }
        } else if polled {
            call_set_state_no_card(c, this)?;
            return Ok(());
        }
        call_read_current_dir_info(c, this)?;
        return request_state(c, this, 7);
    }
    let busy = rd32(c, this + mgr::FLAG_C0) != 0 || callback(c, this, mgr_7::CB_LOAD_PRESSED)? != 0;
    let status;
    if rd32(c, this + mgr_7::FLAG_124) != 0 || busy {
        status = rd32(c, this + mgr::STATUS);
        if status & 8 != 0 {
            call_set_state_no_card(c, this)?;
            return Ok(());
        }
    } else {
        status = rd32(c, this + mgr::STATUS);
        if status & 8 != 0 {
            call_read_current_dir_info(c, this)?;
            return request_state(c, this, 0x1d);
        }
    }
    if status & 1 != 0 {
        let pressed = callback(c, this, mgr_7::CB_LOAD_PRESSED)? != 0;
        return request_state(c, this, if pressed { 0x24 } else { 5 });
    }
    call_read_current_dir_info(c, this)?;
    request_state(c, this, 0x1d)
}

/// A card call whose answer is used as a number (the card itself in `a1`).
fn card_query_raw_v(c: &mut Cpu, this: u32, slot: u32) -> R<u32> {
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, slot, &[card])
}

/// More callbacks and card slots of the load states.
mod load_cb {
    /// Callback `int (*)(int remaining)`: the load wants more (nonzero: stay).
    pub const CB_MORE: u32 = 0x1c;
    /// Callback: whether the load is complete.
    pub const CB_COMPLETE: u32 = 0x20;
    /// Card slots: the bytes loaded so far, `v31` (1 while loading), `v40(cursor)`.
    pub const CARD_LOADED: u32 = 0x90 / 8;
    pub const CARD_V31: u32 = 0xf8 / 8;
    pub const CARD_V40: u32 = 0x140 / 8;
}

/// `void MCManager_State20_Load(this)` (0x240130): count the wait down, set the progress
/// fraction; finished requests state 0x24 and runs the `+0x2c` callback; while the card is
/// loading, feed it more or finish.
pub fn state20_load(c: &mut Cpu, this: u32) -> R<()> {
    let wait = rd32(c, this + mgr::WAIT);
    wr32(c, this + mgr::WAIT, wait.wrapping_sub(1));
    let loaded = card_query_raw_v(c, this, load_cb::CARD_LOADED)?;
    let total = rd32(c, this + mgr_more::PROGRESS_TOTAL);
    let fraction = FpuF32::from_i32(loaded as i32).div(FpuF32::from_i32(total as i32));
    wr32(c, this + mgr_more::PROGRESS_FRACTION, fraction.0);
    if card_query(c, this, card_more::QUERY_248)? {
        request_state(c, this, 0x24)?;
        callback(c, this, mgr_more::CB_2C)?;
        return Ok(());
    }
    if card_query_raw_v(c, this, load_cb::CARD_V31)? == 1 {
        let done = rd32(c, this + mgr::DEST);
        let size = rd32(c, this + mgr_more::PROGRESS_TOTAL);
        if (done as i32) < (size as i32) {
            let f = rd32(c, this + load_cb::CB_MORE);
            if gcall(c, f, [size.wrapping_sub(done)])? == 0 {
                call_finish_load(c, this)?;
            }
        } else if callback(c, this, load_cb::CB_COMPLETE)? == 0 {
            let cursor = rd32(c, this + mgr_4::FILE_CURSOR);
            card_call_1(c, this, load_cb::CARD_V40, cursor)?;
            call_finish_load(c, this)?;
        } else {
            call_card_set_state_1e(c, this)?;
            request_state(c, this, 0x21)?;
        }
        return Ok(());
    }
    if card_query(c, this, card_more::QUERY_248)? {
        callback(c, this, mgr_more::CB_2C)?;
        request_state(c, this, 0x24)?;
    }
    Ok(())
}

// --- Adapters, list 6 (checks). ------------------------------------------------------------------

fn a_state03_check(c: &mut Cpu) {
    adapt(c, e_state03_check)
}

fn e_state03_check(c: &mut Cpu, a: &Args) -> Done {
    state03_check(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state06_check(c: &mut Cpu) {
    adapt(c, e_state06_check)
}

fn e_state06_check(c: &mut Cpu, a: &Args) -> Done {
    state06_check(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_state20_load(c: &mut Cpu) {
    adapt(c, e_state20_load)
}

fn e_state20_load(c: &mut Cpu, a: &Args) -> Done {
    state20_load(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- List 6: the status and error texts, the card status word. -----------------------------------

/// `UStr_Length(str)` (the wide string's length).
#[cfg(test)]
const USTR_LENGTH: u32 = 0x002c_24d0;

/// The device record's name (a wide string of 100 characters).
const DEV_NAME: u32 = 0x35c;

/// The texts of the screens (ASCII, in `.rodata`; the locale maps their hash to the string).
mod text {
    /// The empty status line the text starts from.
    pub const STATUS_EMPTY: u32 = 0x004a_29e8;
    pub const NO_CARD: u32 = 0x0047_c360;
    pub const NOT_FORMATTED: u32 = 0x0047_c378;
    pub const NO_NAME: u32 = 0x0047_c390;
    pub const CHECKING: u32 = 0x0047_c3b8;
    pub const FORMATTING: u32 = 0x0047_c3d0;
    pub const SAVING: u32 = 0x0047_c3e8;
    pub const LOADING: u32 = 0x0047_c408;
    pub const DELETING: u32 = 0x0047_c420;
}

/// More slots of the card object's vtable (the per-slot predicates of the error text).
mod card_8 {
    pub const IS_INVALID: u32 = 0x188 / 8;
    pub const SLOT_V48: u32 = 0x180 / 8;
    pub const SLOT_V50: u32 = 0x190 / 8;
    pub const SLOT_V56: u32 = 0x1c0 / 8;
    pub const SLOT_V57: u32 = 0x1c8 / 8;
    pub const SLOT_V60: u32 = 0x1e0 / 8;
    /// `GetDeviceName(i, name, 100)`.
    pub const GET_DEVICE_NAME: u32 = 0x230 / 8;
}

/// `void MCManager_GetStatusText(this, out, n)` (0x241e18): the status line of the current
/// state: a locale text with the current slot's name, or a plain locale text, or nothing.
pub fn get_status_text(c: &mut Cpu, this: u32, out: u32, _n: u32) -> R<()> {
    ssx3_game_worldpainter::quadtree::call_ustr_from_ascii_2(c, out, text::STATUS_EMPTY)?;
    lend(c, 0x400, |c, base| {
        let (num, num2) = (base, base + 0x200);
        let slot = rd32(c, this + mgr::SLOT);
        call_format_slot_name(c, num, slot)?;
        let state = rd32(c, this + mgr::STATE);
        let (key, arg) = match state {
            0 | 2 | 3 | 6 | 7 | 0xd | 0x1d | 0x31..=0x36 => (text::CHECKING, num),
            4 => {
                let slot = rd32(c, this + mgr::SLOT);
                call_format_slot_name(c, num2, slot)?;
                (text::NO_CARD, num2)
            }
            0xa | 0xb | 0x27 | 0x28 => (text::FORMATTING, num),
            0xf..=0x12 => (text::SAVING, num),
            0x1f..=0x22 => (text::LOADING, num),
            0x19 | 0x1a | 0x2c => {
                let s = locale_string(c, text::DELETING)?;
                ssx3_game_worldpainter::view_blend::call_ustr_copy(c, out, s)?;
                return Ok(());
            }
            _ => return Ok(()),
        };
        let s = locale_string(c, key)?;
        gcall(c, USTR_SPRINTF, [out, s, arg])?;
        Ok(())
    })
}

/// `void MCManager_GetCardErrorText(this, slot, dst)` (0x241710): the text of a slot's state,
/// written to `dst`.
pub fn get_card_error_text(c: &mut Cpu, this: u32, idx: u32, dst: u32) -> R<()> {
    card_error_text(c, this, idx, Some(dst)).map(|_| ())
}

/// [`get_card_error_text`] as an owned result: the text of the slot's state (`None`: the card
/// answers nothing, `dst` would stay as it was). The card's predicates, the slot name and the
/// locale string are asked exactly as in the adapter's body; only the last step (the copy of the
/// device name or the `%s` substitution into `dst`) is done in Rust.
pub fn get_card_error_text_value(c: &mut Cpu, this: u32, idx: u32) -> R<Option<Vec<u16>>> {
    card_error_text(c, this, idx, None)
}

/// The wide string at `at` (up to its terminator, at most `0x400` units).
fn read_wide(c: &mut Cpu, at: u32) -> Vec<u16> {
    let mut units = Vec::new();
    while units.len() < 0x400 {
        let unit = c.lhu(at.wrapping_add(2 * units.len() as u32)) as u16;
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    units
}

/// `UStr_Sprintf(format, arg)` for a format with `%s` (the wide argument) and `%%` only, which
/// every error text of the card has; any other conversion halts the machine with a message.
fn format_wide_s(c: &mut Cpu, format: u32, arg: &[u16]) -> Vec<u16> {
    let format = read_wide(c, format);
    let mut out = Vec::new();
    let mut i = 0;
    while i < format.len() {
        let unit = format[i];
        i += 1;
        if unit != u16::from(b'%') {
            out.push(unit);
            continue;
        }
        match format.get(i).copied() {
            Some(u) if u == u16::from(b's') => out.extend_from_slice(arg),
            Some(u) if u == u16::from(b'%') => out.push(u),
            other => {
                let pc = c.pc;
                c.fatal(
                    pc,
                    &format!("MCManager_GetCardErrorText: format conversion {other:?}"),
                );
                return out;
            }
        }
        i += 1;
    }
    out
}

/// The shared body: with `dst` the old text routine (the copy or `UStr_Sprintf` into `dst`, the
/// calls the boundary test compares); without it the text as an owned value.
fn card_error_text(c: &mut Cpu, this: u32, idx: u32, dst: Option<u32>) -> R<Option<Vec<u16>>> {
    let card = rd32(c, this + mgr::CARD);
    // The first call leaves the incoming `dst` in `a2` and the card in `a3`.
    let has = gvcall(
        c,
        card,
        0,
        card_slot::SLOT_HAS_CARD,
        &[idx, dst.unwrap_or(0), card],
    )? != 0;
    lend(c, 0x200, |c, buf| {
        let (key, copy_name) = 'pick: {
            if !has {
                break 'pick (Some(text::NO_CARD), false);
            }
            if card_call_1(c, this, card_8::SLOT_V48, idx)? != 0
                || card_call_1(c, this, card_8::SLOT_V50, idx)? != 0
                || card_call_1(c, this, card_8::SLOT_V60, idx)? != 0
            {
                break 'pick (Some(text::NO_CARD), false);
            }
            if card_call_1(c, this, card_8::SLOT_V56, idx)? == 0 {
                break 'pick (Some(text::NOT_FORMATTED), false);
            }
            if card_call_1(c, this, card_8::SLOT_V57, idx)? == 0 {
                return Ok(None);
            }
            (None, true)
        };
        call_format_slot_name(c, buf, idx)?;
        if copy_name {
            let name = this
                .wrapping_add(idx.wrapping_mul(dev_rec::SIZE))
                .wrapping_add(DEV_NAME);
            let Some(dst) = dst else {
                let device_name = read_wide(c, name);
                if !device_name.is_empty() {
                    return Ok(Some(device_name));
                }
                let s = locale_string(c, text::NO_NAME)?;
                let slot_name = read_wide(c, buf);
                return Ok(Some(format_wide_s(c, s, &slot_name)));
            };
            if ssx3_game_worldpainter::quadtree::call_ustr_len_2(c, name)? != 0 {
                ssx3_game_worldpainter::view_blend::call_ustr_copy(c, dst, name)?;
                return Ok(None);
            }
            let s = locale_string(c, text::NO_NAME)?;
            gcall(c, USTR_SPRINTF, [dst, s, buf])?;
            return Ok(None);
        }
        let s = locale_string(c, key.unwrap_or(text::NO_CARD))?;
        let Some(dst) = dst else {
            let slot_name = read_wide(c, buf);
            return Ok(Some(format_wide_s(c, s, &slot_name)));
        };
        gcall(c, USTR_SPRINTF, [dst, s, buf])?;
        Ok(None)
    })
}

/// `int MCManager_ReadCardStatus(this)` (0x241b20): the status word of the current slot, from
/// the card's predicates (bit 0 invalid, 1 damaged or wrong device, 2 the file list changed,
/// 3 no card, 4 not formatted or wrongly encoded); the stored word when the slot being checked
/// is not the selected one.
pub fn read_card_status(c: &mut Cpu, this: u32) -> R<u32> {
    if rd32(c, this + mgr_more::REQUESTED_SLOT) != rd32(c, this + mgr::SLOT) {
        return Ok(rd32(c, this + mgr::STATUS));
    }
    let mut bits = card_query_raw_v(c, this, card_8::IS_INVALID)? & 1;
    let bad_device =
        card_query(c, this, card_5::IS_DAMAGED)? || card_query(c, this, card_7::IS_WRONG_DEVICE)?;
    bits |= (bad_device as u32) << 1;
    let mut changed = false;
    if !card_query(c, this, card_7::QUERY_68)? {
        let a = card_query_raw_v(c, this, card_7::QUERY_A0)? as i32;
        let b = card_query_raw_v(c, this, card_7::QUERY_B8)? as i32;
        changed = a < b;
    }
    bits = bits & !4 | (changed as u32) << 2;
    // This call leaves the vtable pointer in `a1` and the card in `a2`.
    let card = rd32(c, this + mgr::CARD);
    let vt = rd32(c, card);
    let present = gvcall(c, card, 0, card_more::QUERY_1A8, &[vt, card])?;
    bits = bits & !8 | ((present ^ 1) & 1) << 3;
    // The formatted call also leaves the vtable pointer in `a1` and the card in `a2`.
    let card = rd32(c, this + mgr::CARD);
    let vt = rd32(c, card);
    let formatted = gvcall(c, card, 0, card_7::IS_FORMATTED, &[vt, card])? != 0;
    let unformatted = !formatted || !card_query(c, this, card_7::IS_ENCODING_CORRECT)?;
    bits = bits & !0x10 | (unformatted as u32) << 4;
    Ok(bits & !0x1e0)
}

// --- Adapters, list 6 (texts). -------------------------------------------------------------------

fn a_get_status_text(c: &mut Cpu) {
    adapt(c, e_get_status_text)
}

fn e_get_status_text(c: &mut Cpu, a: &Args) -> Done {
    get_status_text(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_get_card_error_text(c: &mut Cpu) {
    adapt(c, e_get_card_error_text)
}

fn e_get_card_error_text(c: &mut Cpu, a: &Args) -> Done {
    get_card_error_text(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_read_card_status(c: &mut Cpu) {
    adapt(c, e_read_card_status)
}

fn e_read_card_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(read_card_status(c, a.w(0))?))
}

/// `void MCManager_ReadDirInfo(this, i)` (0x2420c8): refresh the record of device `i` from the
/// card: mark it present, formatted, rightly encoded and plugged in, clear the flag the card
/// contradicts and stop there; for a usable one read its free space (the slot being checked)
/// and its name.
pub fn read_dir_info(c: &mut Cpu, this: u32, i: u32) -> R<()> {
    let dev = this.wrapping_add(i.wrapping_mul(dev_rec::SIZE));
    for off in [
        dev_rec::PRESENT_A,
        dev_rec::PRESENT_B,
        dev_rec::PRESENT_C,
        dev_rec::PLUGGED_IN,
    ] {
        wr32(c, dev.wrapping_add(off), 1);
    }
    let name = dev.wrapping_add(DEV_NAME);
    // The fourth argument is the 1 the old body left in `a3`.
    ssx3_game_libc::mem::call_ea_mem_set(c, name, 0, 0xc8)?;
    if card_call_1(c, this, card_8::SLOT_V48, i)? != 0
        || card_call_1(c, this, card_8::SLOT_V50, i)? != 0
        || card_call_1(c, this, card_8::SLOT_V60, i)? != 0
    {
        wr32(c, dev.wrapping_add(dev_rec::PRESENT_A), 0);
        return Ok(());
    }
    if card_call_1(c, this, card_8::SLOT_V56, i)? == 0 {
        wr32(c, dev.wrapping_add(dev_rec::PRESENT_B), 0);
        return Ok(());
    }
    if card_call_1(c, this, card_8::SLOT_V57, i)? == 0 {
        wr32(c, dev.wrapping_add(dev_rec::PRESENT_C), 0);
        return Ok(());
    }
    if i == rd32(c, this + mgr_more::REQUESTED_SLOT) {
        let free = card_query_raw_v(c, this, card_7::QUERY_A0)?;
        let cur = rd32(c, this + mgr_more::REQUESTED_SLOT);
        let at = this.wrapping_add(cur.wrapping_mul(dev_rec::SIZE));
        wr32(c, at.wrapping_add(dev_rec::FREE_SPACE), free);
    }
    let card = rd32(c, this + mgr::CARD);
    gvcall(c, card, 0, card_8::GET_DEVICE_NAME, &[i, name, 0x64])?;
    Ok(())
}

fn a_read_dir_info(c: &mut Cpu) {
    adapt(c, e_read_dir_info)
}

fn e_read_dir_info(c: &mut Cpu, a: &Args) -> Done {
    read_dir_info(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- List 7: the constructor and the default hook stubs. --------------------------------------

/// The default hook stubs the constructor stores, and the manager's vtable.
mod ctor_stub {
    /// `MCManager_NullCallback`: no result.
    pub const NULL: u32 = 0x0024_4860;
    /// `MCManager_NullCallbackRet0`.
    pub const RET0: u32 = 0x0024_4868;
    /// `MCManager_NullCallbackRet1`.
    pub const RET1: u32 = 0x0024_4870;
    /// `MCManager_NullChunkCallback`.
    pub const CHUNK: u32 = 0x0024_4878;
    /// The manager's vtable (stored at `+0x748`).
    pub const VTABLE: u32 = 0x0047_cbd8;
}

/// `MCManager` fields the constructor sets (C++ names where the reference has them).
mod ctor_f {
    pub const SAVE: u32 = 0xbc;
    pub const DELETE: u32 = 0xc0;
    pub const SAVE_MODE: u32 = 0xb4;
    pub const STATE: u32 = 0x130;
    pub const FILE_CURSOR: u32 = 0xf8;
    pub const FLASH: u32 = 0x110;
    pub const FLASH_STEP: u32 = 0x114;
    pub const CHECK_CARD: u32 = 0x338;
    pub const CHECK_TICKS: u32 = 0x33c;
    pub const DEVICES: u32 = 0x344;
    pub const DEVICE_SIZE: u32 = 0xe0;
    pub const SELECTED: u32 = 0x428;
    pub const CURR_CHECK: u32 = 0x42c;
    pub const CARD: u32 = 0x434;
    pub const CARD_STATUS: u32 = 0x43c;
    pub const NOTIFIER: u32 = 0x748;
    /// The 0x42-byte buffer cleared with `EA_MemSet`.
    pub const MATCH: u32 = 0x234;
    pub const MATCH_SIZE: u32 = 0x42;
    /// Words cleared to 0, in the compiled order (before and after the flash words).
    pub const ZERO_A: [u32; 15] = [
        0x10c, 0x104, 0x108, 0xc8, 0xcc, 0xd0, 0xd4, 0xd8, 0xe0, 0xf0, 0xe8, 0xe4, 0xf4, 0xdc, 0xec,
    ];
    pub const ZERO_B: [u32; 6] = [0x100, 0x12c, 0x118, 0x11c, 0x120, 0x124];
    /// `gp - 0x5120`: the flash step; `gp - 0x478`: the save-in-progress word.
    pub const GP_FLASH_STEP: u32 = 0x5120;
    pub const GP_SAVE_ACTIVE: u32 = 0x478;
    pub const HOOK_CHUNK: u32 = 0x1c;
    pub const HOOK_RET1: u32 = 0x34;
}

/// The hook words `+0x00..+0xb0` and the stub each one gets, in the compiled order (`+0x1c` and
/// `+0x34` are stored separately).
const CTOR_HOOKS: [(u32, u32); 43] = [
    (0x00, ctor_stub::NULL),
    (0x04, ctor_stub::CHUNK),
    (0x08, ctor_stub::NULL),
    (0x0c, ctor_stub::NULL),
    (0x10, ctor_stub::NULL),
    (0x14, ctor_stub::NULL),
    (0x18, ctor_stub::NULL),
    (0x20, ctor_stub::RET0),
    (0x24, ctor_stub::NULL),
    (0x28, ctor_stub::NULL),
    (0x2c, ctor_stub::NULL),
    (0x30, ctor_stub::RET1),
    (0x38, ctor_stub::NULL),
    (0x3c, ctor_stub::NULL),
    (0x40, ctor_stub::NULL),
    (0x44, ctor_stub::NULL),
    (0x48, ctor_stub::NULL),
    (0x4c, ctor_stub::NULL),
    (0x50, ctor_stub::NULL),
    (0x54, ctor_stub::NULL),
    (0x58, ctor_stub::NULL),
    (0x5c, ctor_stub::NULL),
    (0x60, ctor_stub::NULL),
    (0x64, ctor_stub::RET0),
    (0x68, ctor_stub::RET0),
    (0x6c, ctor_stub::RET0),
    (0xac, ctor_stub::NULL),
    (0xb0, ctor_stub::RET0),
    (0x70, ctor_stub::RET0),
    (0x74, ctor_stub::RET0),
    (0x78, ctor_stub::RET0),
    (0x7c, ctor_stub::RET0),
    (0x80, ctor_stub::RET0),
    (0x84, ctor_stub::RET0),
    (0x88, ctor_stub::RET0),
    (0x8c, ctor_stub::NULL),
    (0x90, ctor_stub::NULL),
    (0x94, ctor_stub::NULL),
    (0x98, ctor_stub::NULL),
    (0x9c, ctor_stub::NULL),
    (0xa0, ctor_stub::NULL),
    (0xa4, ctor_stub::NULL),
    (0xa8, ctor_stub::NULL),
];

/// `MCManager *MCManager_ctor(MCManager *self)` (0x242288): mode 1 (`SetMode`), save mode 2, the
/// vtable word, the field defaults and the default hook stubs. The first device record is cleared
/// twice, as the compiled one-pass loop does; the flash step comes from `gp - 0x5120`.
pub fn mc_manager_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    use ctor_f as f;
    wr32(c, this + f::SAVE, 0);
    wr32(c, this + f::DELETE, 0);
    wr32(c, this + 0xc4, 0);
    wr32(c, this + f::SAVE_MODE, 2);
    wr32(c, this + f::NOTIFIER, ctor_stub::VTABLE);
    gcall(c, SET_MODE, [this, 1])?;

    let gp = c.g[GP][0] as u32;
    let step = rd32(c, gp.wrapping_sub(f::GP_FLASH_STEP));
    let devices = this.wrapping_add(f::DEVICES);
    wr32(c, this + f::STATE, 0);
    wr32(c, this + f::FILE_CURSOR, 0);
    wr32(c, this + 0xfc, u32::MAX);
    for off in f::ZERO_A {
        wr32(c, this + off, 0);
    }
    wr32(c, this + 0x424, u32::MAX);
    for off in f::ZERO_B {
        wr32(c, this + off, 0);
    }
    wr32(c, this + 0x128, 1);
    wr32(c, this + f::FLASH, 0x3f80_0000);
    wr32(c, this + f::FLASH_STEP, step);
    ssx3_game_libc::mem::call_ea_mem_set(c, devices, 0, f::DEVICE_SIZE)?;

    wr32(c, this + 0x444, u32::MAX);
    wr32(c, this + f::SELECTED, 0);
    wr32(c, this + f::CURR_CHECK, 0);
    wr32(c, this + f::CARD_STATUS, 0);
    wr32(c, this + 0x440, 0);
    ssx3_game_libc::mem::call_ea_mem_set(c, this.wrapping_add(f::MATCH), 0, f::MATCH_SIZE)?;

    wr32(c, this + f::CARD, 0);
    wr32(c, this + f::CHECK_TICKS, 5);
    wr32(c, this + 0x340, 0);
    wr32(c, this + f::CHECK_CARD, 0);
    wr32(c, gp.wrapping_sub(f::GP_SAVE_ACTIVE), 0);
    wr32(c, this + f::HOOK_CHUNK, ctor_stub::CHUNK);
    wr32(c, this + f::HOOK_RET1, ctor_stub::RET1);
    wr32(c, this + 0x438, 0);
    for (off, stub) in CTOR_HOOKS {
        wr32(c, this + off, stub);
    }
    // The compiled slot loop runs once: the first record is cleared again.
    ssx3_game_libc::mem::call_ea_mem_set(c, devices, 0, f::DEVICE_SIZE)?;
    Ok(this)
}

fn a_mc_manager_ctor(c: &mut Cpu) {
    adapt(c, e_mc_manager_ctor)
}

fn e_mc_manager_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mc_manager_ctor(c, a.w(0))?))
}

/// `void *MCManager_DebugPrintfStub(fmt, ...)` (0x242d50): returns its first argument (the old
/// body also spilled the argument registers into its own frame, not reproduced).
pub fn mc_manager_debug_printf_stub(fmt: u64) -> u64 {
    fmt
}

fn a_mc_manager_debug_printf_stub(c: &mut Cpu) {
    c.g[V0][0] = mc_manager_debug_printf_stub(c.g[A0][0]);
    ret(c);
}

/// `MCManager_NullCallback` does nothing (`v0` untouched); `NullChunkCallback` shares the
/// `Ret0` adapter (it returns 0); `Ret1` returns 1.
fn a_mc_manager_null_callback(c: &mut Cpu) {
    ret(c);
}

fn a_mc_manager_null_callback_ret0(c: &mut Cpu) {
    adapt(c, e_mc_manager_null_callback_ret0)
}

fn e_mc_manager_null_callback_ret0(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, 0);
    Ok(Out::VOID)
}

fn a_mc_manager_null_callback_ret1(c: &mut Cpu) {
    adapt(c, e_mc_manager_null_callback_ret1)
}

fn e_mc_manager_null_callback_ret1(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, 1);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// MCManager_HasStatusError called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_has_status_error(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023c8d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_has_status_error)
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
        let r = has_status_error(c, x0);
        set_ret(c, r as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_SetDataSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_data_size(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023caa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_data_size)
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
        let r = set_data_size(c, x0, x1);
        done_v(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_FormatSaveDesc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_format_save_desc(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023cc78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_format_save_desc)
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
        let ra = c.g[RA][0];
        let r = format_save_desc(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_EndOperation called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_end_operation(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023ea30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_end_operation)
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
        let r = end_operation(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_SetSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_slot(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023fb18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_slot)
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
        set_slot(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_RequestCardInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_request_card_info(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023fb20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_request_card_info)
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
        let r = request_card_info(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_ClampFileIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clamp_file_index(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002410d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clamp_file_index)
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
        let r = clamp_file_index(c, x0);
        done_v(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_EndProgress called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_end_progress(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00241180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_end_progress)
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
        let r = end_progress(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_GetNumSlots called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_num_slots(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00241ac0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_num_slots)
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
        let r = get_num_slots(c, x0);
        done_v(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_ReadCardStatus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_read_card_status(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00241b20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_read_card_status)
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
        let r = read_card_status(c, x0);
        done_v(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_PollCardStatus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_poll_card_status(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00241cd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_poll_card_status)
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
        let r = poll_card_status(c, x0);
        done_v(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_ReadDirInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_read_dir_info(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002420c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_read_dir_info)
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
        let r = read_dir_info(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mc_manager_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00242288;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mc_manager_ctor)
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
        let r = mc_manager_ctor(c, x0);
        done_v(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_CardSetState1E called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_card_set_state_1e(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023ca70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_card_set_state_1e)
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
        let r = card_set_state_1e(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_CardSetState18 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_card_set_state18(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023cc20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_card_set_state18)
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
        let r = card_set_state18(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_UpdateMode1 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_mode1(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023d660;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_mode1)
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
        let r = update_mode1(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_UpdateStates called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_states(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023d7d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_states)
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
        let r = update_states(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_State31 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_state31(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023e268;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_state31)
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
        let r = state31(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_State36 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_state36(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023e320;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_state36)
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
        let r = state36(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_State33 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_state33(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023e498;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_state33)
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
        let r = state33(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_OnOperationDone called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_operation_done(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023ea90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_operation_done)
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
        let r = on_operation_done(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_SetStateNoCard called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_state_no_card(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023eb50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_state_no_card)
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
        let r = set_state_no_card(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_RefreshSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_refresh_slot(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023fae0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_refresh_slot)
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
        let r = refresh_slot(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0023fb58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_reset)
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
        let r = reset(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_FinishLoad called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_finish_load(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00241240;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_finish_load)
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
        let r = finish_load(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_NextSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_next_slot(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00241400;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_next_slot)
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
        let r = next_slot(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_ReadCurrentDirInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_read_current_dir_info(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00241fb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_read_current_dir_info)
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
        let r = read_current_dir_info(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_OnCardScanned called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_card_scanned(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00241fd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_card_scanned)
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
        let r = on_card_scanned(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_ReturnToSlotState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_return_to_slot_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00242050;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_return_to_slot_state)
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
        let r = return_to_slot_state(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// OcclusionMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_occlusion_man_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00242500;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_occlusion_man_ctor)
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
        let r = occlusion_man_ctor(c, x0);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// OcclusionMan_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_occlusion_man_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00242518;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_occlusion_man_dtor)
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
        let r = occlusion_man_dtor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_WriteSaveByNameW called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_write_save_by_name_w(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00241000;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_write_save_by_name_w)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let r = write_save_by_name_w(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_GetProductCode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_product_code(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00241aa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_product_code)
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
        let r = get_product_code(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_GetSaveTypeTag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_save_type_tag(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00241d40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_save_type_tag)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = get_save_type_tag(c, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MCManager_FormatSlotName called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_format_slot_name(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00241dc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_format_slot_name)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = format_slot_name(c, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// OcclusionMan_BuildOccluderPlanes called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_occlusion_man_build_occluder_planes(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002429b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_occlusion_man_build_occluder_planes)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        occlusion_man_build_occluder_planes(c, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0023_c850, a_exists, "MCManager_Exists"),
    (0x0023_c8f0, a_begin_load, "MCManager_BeginLoad"),
    (0x0023_caa0, a_set_data_size, "MCManager_SetDataSize"),
    (0x0023_cae8, a_begin_save, "MCManager_BeginSave"),
    (
        0x0023_cc58,
        a_set_data_size_wrapper,
        "MCManager_SetDataSize_Wrapper",
    ),
    (0x0023_cc78, a_format_save_desc, "MCManager_FormatSaveDesc"),
    (0x0023_cdb0, a_build_save_title, "MCManager_BuildSaveTitle"),
    (0x0023_d660, a_update_mode1, "MCManager_UpdateMode1"),
    (0x0023_d7d8, a_update_states, "MCManager_UpdateStates"),
    (0x0023_e268, a_state31, "MCManager_State31"),
    (0x0023_e2c0, a_state32, "MCManager_State32"),
    (0x0023_e4f0, a_state32, "MCManager_State34"),
    (
        0x0023_e8a0,
        a_classify_card_state,
        "MCManager_ClassifyCardState",
    ),
    (0x0023_f308, a_state0d, "MCManager_State0D"),
    (0x0023_f578, a_state11_save, "MCManager_State11_Save"),
    (0x0023_fb18, a_set_slot, "MCManager_SetSlot"),
    (0x0023_fd40, a_state16, "MCManager_State16"),
    (0x0023_fff0, a_state1e, "MCManager_State1E"),
    (0x0024_09c8, a_state09, "MCManager_State09"),
    (0x0024_0cc0, a_state2b, "MCManager_State2B"),
    (0x0024_0d90, a_state2c_delete, "MCManager_State2C_Delete"),
    (0x0023_c860, a_destroy, "MCManager_Destroy"),
    (0x0023_c898, a_is_idle, "MCManager_IsIdle"),
    (0x0023_c8d0, a_has_status_error, "MCManager_HasStatusError"),
    (0x0023_ca28, a_read_save_by_slot, "MCManager_ReadSaveBySlot"),
    (0x0023_ca70, a_card_set_state_1e, "MCManager_CardSetState1E"),
    (0x0023_cc20, a_card_set_state18, "MCManager_CardSetState18"),
    (0x0023_d5a8, a_create_card, "MCManager_CreateCard"),
    (0x0023_d5e8, a_destroy_card, "MCManager_DestroyCard"),
    (0x0023_d618, a_update, "MCManager_Update"),
    (0x0023_e2c8, a_state35, "MCManager_State35"),
    (0x0023_e320, a_state36, "MCManager_State36"),
    (0x0023_e3c0, a_state37, "MCManager_State37"),
    (0x0023_e428, a_state38, "MCManager_State38"),
    (0x0023_e498, a_state33, "MCManager_State33"),
    (0x0023_e4f8, a_state02, "MCManager_State02"),
    (0x0023_e820, a_state04_no_card, "MCManager_State04_NoCard"),
    (0x0023_ea30, a_end_operation, "MCManager_EndOperation"),
    (
        0x0023_ea90,
        a_on_operation_done,
        "MCManager_OnOperationDone",
    ),
    (0x0023_eb50, a_set_state_no_card, "MCManager_SetStateNoCard"),
    (0x0023_eb80, a_state05, "MCManager_State05"),
    (0x0023_ef68, a_state0a_format, "MCManager_State0A_Format"),
    (0x0023_f050, a_state0b_format, "MCManager_State0B_Format"),
    (0x0023_f0f8, a_state0c, "MCManager_State0C"),
    (0x0023_f150, a_state14, "MCManager_State14"),
    (0x0023_f1d8, a_state15, "MCManager_State15"),
    (0x0023_f258, a_state17, "MCManager_State17"),
    (0x0023_f2d8, a_state13, "MCManager_State13"),
    (0x0023_f3a0, a_state0e, "MCManager_State0E"),
    (0x0023_f438, a_state0f_save, "MCManager_State0F_Save"),
    (0x0023_f4f8, a_state10_save, "MCManager_State10_Save"),
    (0x0023_fae0, a_refresh_slot, "MCManager_RefreshSlot"),
    (
        0x0023_fb20,
        a_request_card_info,
        "MCManager_RequestCardInfo",
    ),
    (0x0023_fb58, a_reset, "MCManager_Reset"),
    (0x0023_fbb8, a_state12_save, "MCManager_State12_Save"),
    (0x0023_fc70, a_state24, "MCManager_State24"),
    (0x0023_fd08, a_state26, "MCManager_State26"),
    (0x0023_fe70, a_state25, "MCManager_State25"),
    (0x0023_ff00, a_state22_load, "MCManager_State22_Load"),
    (0x0023_ffc0, a_state13, "MCManager_State23"),
    (0x0024_00b0, a_state1f_load, "MCManager_State1F_Load"),
    (0x0024_05d0, a_state21_load, "MCManager_State21_Load"),
    (0x0024_0688, a_state18, "MCManager_State18"),
    (0x0024_0768, a_state19_delete, "MCManager_State19_Delete"),
    (0x0024_0800, a_state1c, "MCManager_State1C"),
    (0x0024_0860, a_state1a_delete, "MCManager_State1A_Delete"),
    (0x0024_0960, a_state1b, "MCManager_State1B"),
    (0x0024_0ab0, a_state27_format, "MCManager_State27_Format"),
    (0x0024_0b88, a_state28_format, "MCManager_State28_Format"),
    (0x0024_0c30, a_state29, "MCManager_State29"),
    (0x0024_0c90, a_state2a, "MCManager_State2A"),
    (0x0024_0eb0, a_state13, "MCManager_State2D"),
    (0x0024_0ee0, a_state2a, "MCManager_State2E"),
    (0x0024_0f30, a_state30, "MCManager_State30"),
    (
        0x0024_1000,
        a_write_save_by_name_w,
        "MCManager_WriteSaveByNameW",
    ),
    (0x0024_10a0, a_close_card, "MCManager_CloseCard"),
    (0x0024_1138, a_write_save_chunk, "MCManager_WriteSaveChunk"),
    (0x0024_1180, a_end_progress, "MCManager_EndProgress"),
    (0x0024_1200, a_read_save_chunk, "MCManager_ReadSaveChunk"),
    (0x0024_1240, a_finish_load, "MCManager_FinishLoad"),
    (0x0023_c808, a_get_instance, "MCManager_GetInstance"),
    (
        0x0024_12a0,
        a_begin_replay_write,
        "MCManager_BeginReplayWrite",
    ),
    (
        0x0024_1380,
        a_begin_slot_select,
        "MCManager_BeginSlotSelect",
    ),
    (
        0x0024_19d8,
        a_get_slot_free_space,
        "MCManager_GetSlotFreeSpace",
    ),
    (
        0x0024_19f0,
        a_format_slot_total_space,
        "MCManager_FormatSlotTotalSpace",
    ),
    (0x0024_1aa0, a_get_product_code, "MCManager_GetProductCode"),
    (0x0024_1ac0, a_get_num_slots, "MCManager_GetNumSlots"),
    (0x0024_1cd8, a_poll_card_status, "MCManager_PollCardStatus"),
    (0x0024_1d40, a_get_save_type_tag, "MCManager_GetSaveTypeTag"),
    (0x0024_1dc8, a_format_slot_name, "MCManager_FormatSlotName"),
    (0x0024_1fd0, a_on_card_scanned, "MCManager_OnCardScanned"),
    (
        0x0024_2050,
        a_return_to_slot_state,
        "MCManager_ReturnToSlotState",
    ),
    (0x0024_24c8, a_mc_manager_dtor, "MCManager_dtor"),
    (0x0024_2500, a_occlusion_man_ctor, "OcclusionMan_ctor"),
    (0x0024_2518, a_occlusion_man_dtor, "OcclusionMan_dtor"),
    (
        0x0024_2540,
        a_occlusion_man_add_occluder,
        "OcclusionMan_AddOccluder",
    ),
    (
        0x0024_2570,
        a_occlusion_man_remove_occluder,
        "OcclusionMan_RemoveOccluder",
    ),
    (
        0x0024_25c0,
        a_occlusion_man_build_visible,
        "OcclusionMan_BuildVisible",
    ),
    (
        0x0024_2978,
        a_occlusion_man_compare_by_distance,
        "OcclusionMan_CompareByDistance",
    ),
    (
        0x0024_29b0,
        a_occlusion_man_build_occluder_planes,
        "OcclusionMan_BuildOccluderPlanes",
    ),
    (0x0024_0f10, a_state2f, "MCManager_State2F"),
    (
        0x0024_0fb0,
        a_write_save_by_name,
        "MCManager_WriteSaveByName",
    ),
    (
        0x0024_1050,
        a_write_save_by_slot,
        "MCManager_WriteSaveBySlot",
    ),
    (0x0024_10d0, a_clamp_file_index, "MCManager_ClampFileIndex"),
    (0x0024_1400, a_next_slot, "MCManager_NextSlot"),
    (0x0024_1540, a_prev_slot, "MCManager_PrevSlot"),
    (0x0024_1678, a_prev_file, "MCManager_PrevFile"),
    (0x0024_16c0, a_next_file, "MCManager_NextFile"),
    (
        0x0024_1928,
        a_format_slot_free_space,
        "MCManager_FormatSlotFreeSpace",
    ),
    (
        0x0024_1fb0,
        a_read_current_dir_info,
        "MCManager_ReadCurrentDirInfo",
    ),
    (0x0023_e540, a_state03_check, "MCManager_State03_Check"),
    (0x0023_ec00, a_state06_check, "MCManager_State06_Check"),
    (0x0024_0130, a_state20_load, "MCManager_State20_Load"),
    (
        0x0024_1710,
        a_get_card_error_text,
        "MCManager_GetCardErrorText",
    ),
    (0x0024_1b20, a_read_card_status, "MCManager_ReadCardStatus"),
    (0x0024_1e18, a_get_status_text, "MCManager_GetStatusText"),
    (0x0024_20c8, a_read_dir_info, "MCManager_ReadDirInfo"),
    (0x0024_2288, a_mc_manager_ctor, "MCManager_ctor"),
    (
        0x0024_2d50,
        a_mc_manager_debug_printf_stub,
        "MCManager_DebugPrintfStub",
    ),
    (
        0x0024_4860,
        a_mc_manager_null_callback,
        "MCManager_NullCallback",
    ),
    (
        0x0024_4868,
        a_mc_manager_null_callback_ret0,
        "MCManager_NullCallbackRet0",
    ),
    (
        0x0024_4870,
        a_mc_manager_null_callback_ret1,
        "MCManager_NullCallbackRet1",
    ),
    (
        0x0024_4878,
        a_mc_manager_null_callback_ret0,
        "MCManager_NullChunkCallback",
    ),
];

#[cfg(test)]
mod unit_tests {
    use super::*;
    use crate::difftest::DATA;

    const MESSAGE_STATES: [u32; 4] = [
        capped::PRE_CHECK_WAIT,
        capped::LIST_DIR,
        capped::SAVE_FINISH,
        capped::LOAD_FINISH,
    ];

    #[test]
    fn short_card_wait_caps_only_the_message_states() {
        // Negative: already expired, leave it.
        let pairs = [(90, 15), (16, 15), (15, 15), (14, 14), (0, 0), (-1, -1)];
        for state in MESSAGE_STATES {
            for (count, expected) in pairs {
                assert_eq!(
                    short_card_wait(state, count),
                    expected,
                    "{state:#x} {count}"
                );
            }
        }
        for state in [0, 1, 3, 5, 7, 0x11, 0x13, 0x20, 0x22] {
            for (count, _) in pairs {
                assert_eq!(short_card_wait(state, count), count, "{state:#x} {count}");
            }
        }
    }

    /// Runs `shorten_card_wait` on a manager and returns its wait afterwards.
    fn wait_after_shortening(state: u32, step: u32, wait: u32) -> u32 {
        let mut c = crate::difftest::fresh();
        let this = DATA + 0x100;
        c.bus.write32(this + mgr::STATE, state);
        c.bus.write32(this + mgr::UPDATE_STEP, step);
        c.bus.write32(this + mgr::WAIT, wait);
        shorten_card_wait(&mut c, this);
        c.bus.read32(this + mgr::WAIT)
    }

    #[test]
    fn shorten_card_wait_caps_running_message_states() {
        for state in MESSAGE_STATES {
            assert_eq!(wait_after_shortening(state, 0, 90), 15);
            assert_eq!(wait_after_shortening(state, 0, 14), 14);
            assert_eq!(wait_after_shortening(state, 0, u32::MAX), u32::MAX);
            assert_eq!(wait_after_shortening(state, 0, 0x7fff_ffff), 15);
            // Negative as a signed count: already expired.
            assert_eq!(wait_after_shortening(state, 0, 0x8000_0000), 0x8000_0000);
            // The state machine isn't running; leave RAM untouched.
            assert_eq!(wait_after_shortening(state, 1, 90), 90);
        }
        assert_eq!(wait_after_shortening(3, 0, 90), 90);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng, hold_live};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    /// The gate of the fakes of the direct callees, and the counter of `UpdateStates` calls.
    const GATE: u32 = DATA + 0x6010;
    const COUNT: u32 = DATA + 0x6014;
    const MAGIC: u32 = 0x4d43_0001;
    /// The answers of the faked virtual functions and callbacks, one word per target.
    const ANS: u32 = DATA + 0x6100;
    /// The manager, the card object, its vtable, the notifier's table.
    const THIS: u32 = DATA + 0x1000;
    const CARD: u32 = DATA + 0x3000;
    const CARD_VT: u32 = DATA + 0x3200;
    const NOTIFIER: u32 = DATA + 0x4000;

    /// The functions nobody implements: the targets of the vtable slots and callbacks. The
    /// answer of target `k` is the word `k` of `ANS`.
    const NOWHERE: u32 = 0x0068_0000;
    const fn target(k: u32) -> u32 {
        NOWHERE + 0x10 * k
    }
    const K_NOTIFY: u32 = 0;
    const K_DESTROY: u32 = 1;
    const K_BUSY: u32 = 2;
    const K_HAS_CARD: u32 = 3;
    const K_STOP: u32 = 4;
    const K_STATE18: u32 = 5;
    const K_STATE1E: u32 = 6;
    const K_READ: u32 = 7;
    const K_CB_DONE: u32 = 8;
    const K_CB_RETRY: u32 = 9;
    const K_CB_SCANNED: u32 = 10;
    const K_CB_NO_CARD: u32 = 11;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// The faked virtual functions and callbacks answer from `ANS`; the rest is as for the other
    /// units.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        if (NOWHERE..NOWHERE + 0x100).contains(&t) {
            let v = c.bus.read32(ANS + 4 * ((t - NOWHERE) / 0x10));
            Map::AsWith(*r, v as u64)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4d43_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                world(c, &mut r);
                fix(c, &mut r);
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    macro_rules! gated {
        ($name:ident, $addr:expr, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                fakes::fake_call(c, $addr);
            }
        };
    }

    gated!(
        fake_end_operation,
        END_OPERATION,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_end_progress,
        END_PROGRESS,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_on_done,
        ON_OPERATION_DONE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_scanned,
        ON_CARD_SCANNED,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_return_slot,
        RETURN_TO_SLOT_STATE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_set_slot,
        SET_SLOT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_refresh_slot,
        REFRESH_SLOT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_update_mode1,
        UPDATE_MODE1,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_card_create,
        PS2_MEMCARD_CREATE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_card_destroy,
        PS2_MEMCARD_DESTROY,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    /// `UpdateStates`, counting its calls.
    fn fake_update_states(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(COUNT);
        c.bus.write32(COUNT, n + 1);
        fakes::fake_call(c, UPDATE_STATES);
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        macro_rules! hooks {
            ($(($slot:path, $fake:ident)),* $(,)?) => {$(
                hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);
            )*};
        }
        hooks! {
            (ssx3_ee::s06::OVERRIDE_0023EA30, fake_end_operation),
            (ssx3_ee::s06::OVERRIDE_00241180, fake_end_progress),
            (ssx3_ee::s06::OVERRIDE_0023EA90, fake_on_done),
            (ssx3_ee::s06::OVERRIDE_00241FD0, fake_scanned),
            (ssx3_ee::s06::OVERRIDE_00242050, fake_return_slot),
            (ssx3_ee::s06::OVERRIDE_0023FB18, fake_set_slot),
            (ssx3_ee::s06::OVERRIDE_0023FAE0, fake_refresh_slot),
            (ssx3_ee::s06::OVERRIDE_0023D660, fake_update_mode1),
            (ssx3_ee::s06::OVERRIDE_0023D7D8, fake_update_states),
            (ssx3_ee::s08::OVERRIDE_002C22C8, fake_card_create),
            (ssx3_ee::s08::OVERRIDE_002C2300, fake_card_destroy),
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNT, 0);
    }

    // --- Fixtures. -----------------------------------------------------------------------------

    /// A vtable slot `{delta, function}` (the delta is a halfword, sometimes negative).
    fn slot(c: &mut Cpu, r: &mut Rng, table: u32, index: u32, k: u32) {
        let delta = pick(r, &[0, 8, 0x20, 0xfff8, 0xffe0]);
        c.bus.write16(table + 8 * index, delta as u16);
        put32(c, table + 8 * index + 4, target(k));
    }

    /// The manager at `THIS` with scrambled fields from small sets (so that every branch is
    /// reached), the card object and its vtable, the notifier's table, the callbacks, and the
    /// answers of the faked functions.
    fn world(c: &mut Cpu, r: &mut Rng) {
        for off in (0..0x780).step_by(4) {
            let v = r.next_u32();
            put32(c, THIS + off, v);
        }
        put32(c, THIS + mgr::CARD, CARD);
        put32(c, THIS + mgr::NOTIFIER, NOTIFIER);
        put32(c, CARD, CARD_VT);
        for (index, k) in [
            (card_slot::BUSY, K_BUSY),
            (card_slot::SLOT_HAS_CARD, K_HAS_CARD),
            (card_slot::STOP_PLAYBACK, K_STOP),
            (card_slot::SET_STATE_18, K_STATE18),
            (card_slot::SET_STATE_1E, K_STATE1E),
            (card_slot::READ_SAVE, K_READ),
        ] {
            slot(c, r, CARD_VT, index, k);
        }
        slot(c, r, NOTIFIER, NOTIFY_STATE, K_NOTIFY);
        slot(c, r, NOTIFIER, NOTIFY_DESTROY, K_DESTROY);
        for (off, k) in [
            (mgr::CB_DONE, K_CB_DONE),
            (mgr::CB_RETRY, K_CB_RETRY),
            (mgr::CB_SCANNED, K_CB_SCANNED),
            (mgr::CB_NO_CARD, K_CB_NO_CARD),
        ] {
            put32(c, THIS + off, target(k));
        }
        for off in [
            mgr::OPERATION,
            mgr::PLAYING,
            mgr::FLAG_12C,
            mgr::FLAG_C0,
            mgr::FLAG_C4,
            mgr::FLAG_C8,
            mgr::SLOT_DIRTY,
        ] {
            let v = pick(r, &[0, 1, 1, 0x100]);
            put32(c, THIS + off, v);
        }
        let wait = pick(r, &[0, 1, 2, 0xffff_ffff, 5, 0x7fff_ffff, 0x8000_0000, 90]);
        put32(c, THIS + mgr::WAIT, wait);
        let state = pick(r, &[0, 1, 2, 3, 6]);
        put32(c, THIS + mgr::STATE, state);
        let status = pick(r, &[0, 4, 0x1e0, 0x1e4, 1, 0x8000_0000, 0x8000_0004, 0x20]);
        put32(c, THIS + mgr::STATUS, status);
        let step = pick(r, &[0, 1, 2, 0xffff_ffff, 7]);
        put32(c, THIS + mgr::UPDATE_STEP, step);
        // The answers: nothing is busy most of the time, so that the handlers get further.
        for k in 0..0x10 {
            let v = pick(r, &[0, 1, 0x7000_0001]);
            put32(c, ANS + 4 * k, v);
        }
        let busy = pick(r, &[0, 0, 0, 1]);
        put32(c, ANS + 4 * K_BUSY, busy);
        put32(c, MANAGER_PTR, THIS);
        put32(c, SAVE_ACTIVE, 0x1234);
        let step = r.next_u32();
        put32(c, TIMER_STEP, step);
        args(c, &[THIS]);
    }

    // --- The tests. ----------------------------------------------------------------------------

    /// The global set and null.
    #[test]
    fn exists_boundary() {
        store_v0!(t, a_exists);
        run(t, 0x0023_c850, SEEDS, &|c, r| {
            let v = pick(r, &[0, THIS, 0x8000_0000, 1]);
            put32(c, MANAGER_PTR, v);
        });
    }

    /// The global null (no call, still cleared) and set (the destructor, flag 3 and the manager
    /// passed on).
    #[test]
    fn destroy_boundary() {
        run(a_destroy, 0x0023_c860, SEEDS, &|c, r| {
            let v = pick(r, &[0, THIS, THIS]);
            put32(c, MANAGER_PTR, v);
        });
    }

    /// State 1 and the others (also words with high bits).
    #[test]
    fn is_idle_boundary() {
        store_v0!(t, a_is_idle);
        run(t, 0x0023_c898, SEEDS, &|c, r| {
            let v = pick(r, &[0, 1, 2, 0x8000_0001, 0xffff_ffff, 1]);
            put32(c, THIS + mgr::STATE, v);
        });
    }

    /// No bits, only the allowed bits, and one bit outside (low, high, the sign bit).
    #[test]
    fn has_status_error_boundary() {
        store_v0!(t, a_has_status_error);
        run(t, 0x0023_c8d0, SEEDS, &|c, r| {
            let v = pick(
                r,
                &[
                    0,
                    4,
                    0x1e0,
                    0x1e4,
                    1,
                    2,
                    0x200,
                    0x8000_0000,
                    0x8000_0004,
                    0x1e4 | 0x10,
                ],
            );
            put32(c, THIS + mgr::STATUS, v);
        });
    }

    /// The read forwarded with `a1`..`a3` passed on, then `dest` remembered.
    #[test]
    fn read_save_by_slot_boundary() {
        run(a_read_save_by_slot, 0x0023_ca28, SEEDS, &|c, r| {
            let slot = r.next_u32() & 7;
            let size = r.next_u32() & 0xffff;
            let dest = DATA + 0x5000 + (r.next_u32() & 0xff0);
            args(c, &[THIS, slot, size, dest]);
        });
    }

    #[test]
    fn card_set_state_1e_boundary() {
        run(a_card_set_state_1e, 0x0023_ca70, SEEDS, &|_, _| {});
    }

    /// Playing (the call) and not.
    #[test]
    fn card_set_state18_boundary() {
        run(a_card_set_state18, 0x0023_cc20, SEEDS, &|_, _| {});
    }

    /// The card object, the download words (the timer step comes from the literal word).
    #[test]
    fn create_card_boundary() {
        run(a_create_card, 0x0023_d5a8, SEEDS, &|_, _| {});
    }

    #[test]
    fn destroy_card_boundary() {
        run(a_destroy_card, 0x0023_d5e8, SEEDS, &|_, _| {});
    }

    /// Step 0 (the state machine), 1, others; at 60 Hz every call runs.
    #[test]
    fn update_boundary() {
        run(a_update, 0x0023_d618, SEEDS, &|_, _| {});
    }

    /// The manager's update runs 60 times per second at 60, 120, 144 and 240 Hz (step 0, the
    /// state machine, counted through the fake).
    #[test]
    fn update_rate() {
        for hz in [60u32, 120, 144, 240] {
            let mut c = crate::difftest::fresh();
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            c.bus.write32(fakes::LOG_UNWIND_AT, u32::MAX);
            arm(&mut c);
            // One manager per rate: the clocks are kept per address.
            let this = THIS + 0x1000 + hz * 4;
            put32(&mut c, this + mgr::UPDATE_STEP, 0);
            let ra = c.g[RA][0];
            for _ in 0..hz {
                update(&mut c, this).unwrap();
                c.g[RA][0] = ra;
            }
            assert_eq!(c.bus.read32(COUNT), 60, "{hz} Hz");
        }
    }

    /// A card that is busy (nothing), then the request.
    #[test]
    fn state35_boundary() {
        run(a_state35, 0x0023_e2c8, SEEDS, &|_, _| {});
    }

    #[test]
    fn state33_boundary() {
        run(a_state33, 0x0023_e498, SEEDS, &|_, _| {});
    }

    /// Busy; a card in the slot (scan, scanned callback); no card (state 2, no-card callback).
    #[test]
    fn state36_boundary() {
        run(a_state36, 0x0023_e320, SEEDS, &|_, _| {});
    }

    /// Busy; the done callback answers 0 and non-zero (state 3).
    #[test]
    fn state37_boundary() {
        run(a_state37, 0x0023_e3c0, SEEDS, &|_, _| {});
    }

    /// Busy; not done; done (end the operation, clear `+0xc8`, return to the slot state).
    #[test]
    fn state38_boundary() {
        run(a_state38, 0x0023_e428, SEEDS, &|_, _| {});
    }

    /// The wait counter: positive (only counted down), zero, negative and the extremes (state 3).
    #[test]
    fn state02_boundary() {
        run(a_state02, 0x0023_e4f8, SEEDS, &|_, _| {});
    }

    /// Busy; done (end the operation); retry (operation done); neither.
    #[test]
    fn state04_no_card_boundary() {
        run(a_state04_no_card, 0x0023_e820, SEEDS, &|_, _| {});
    }

    /// With and without a running operation (the progress is ended with `v`).
    #[test]
    fn end_operation_boundary() {
        run(a_end_operation, 0x0023_ea30, SEEDS, &|c, r| {
            let v = r.next_u32();
            args(c, &[THIS, v]);
        });
    }

    /// Operation running (playing or not: the playback stops; state 2); not running with `+0x12c`
    /// set (slot reset and refresh, state 0x31) and clear (the status word with and without
    /// errors: scan or return to the slot state).
    #[test]
    fn on_operation_done_boundary() {
        run(a_on_operation_done, 0x0023_ea90, SEEDS, &|_, _| {});
    }

    #[test]
    fn set_state_no_card_boundary() {
        run(a_set_state_no_card, 0x0023_eb50, SEEDS, &|_, _| {});
    }

    // --- List 2. -------------------------------------------------------------------------------

    gated!(
        fake_set_mode,
        SET_MODE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_request_card_info,
        REQUEST_CARD_INFO,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    /// The fakes of the callees of this list (`SetMode`, `RequestCardInfo`), hooked once.
    fn arm_extra(c: &mut Cpu) {
        hook(0x0023_d570, fake_set_mode);
        hook(0x0023_fb20, fake_request_card_info);
        c.bus.write32(GATE, MAGIC);
    }

    /// More targets: the card predicates and callbacks of this list, after the first twelve.
    const K_Q48: u32 = 12;
    const K_Q248: u32 = 13;
    const K_Q250: u32 = 14;
    const K_Q1A8: u32 = 15;
    const K_REQUEST_INFO: u32 = 16;
    const K_CB_88: u32 = 17;
    const K_CB_68: u32 = 18;
    const K_CB_38: u32 = 19;
    const K_CB_0C: u32 = 20;
    const K_CB_2C: u32 = 21;
    const K_CB_28: u32 = 22;

    /// As `map`, with 32 targets.
    fn map_wide(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        if (NOWHERE..NOWHERE + 0x200).contains(&t) {
            let v = c.bus.read32(ANS + 4 * ((t - NOWHERE) / 0x10));
            Map::AsWith(*r, v as u64)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    /// The extra vtable slots, callbacks and words of the fixture of this list.
    fn world_more(c: &mut Cpu, r: &mut Rng) {
        for (index, k) in [
            (card_more::QUERY_48, K_Q48),
            (card_more::QUERY_248, K_Q248),
            (card_more::QUERY_250, K_Q250),
            (card_more::QUERY_1A8, K_Q1A8),
            (card_more::REQUEST_INFO, K_REQUEST_INFO),
        ] {
            slot(c, r, CARD_VT, index, k);
        }
        for (off, k) in [
            (mgr_more::CB_88, K_CB_88),
            (mgr_more::CB_68, K_CB_68),
            (mgr_more::CB_38, K_CB_38),
            (mgr_more::CB_0C, K_CB_0C),
            (mgr_more::CB_2C, K_CB_2C),
            (mgr_more::CB_28, K_CB_28),
        ] {
            put32(c, THIS + off, target(k));
        }
        for k in 12..0x20 {
            let v = pick(r, &[0, 1, 0x7000_0001]);
            put32(c, ANS + 4 * k, v);
        }
        let pending = pick(r, &[0, 0, 1, 0x100]);
        put32(c, THIS + mgr_more::FORMAT_PENDING, pending);
        for off in [mgr_more::PROGRESS_DONE, mgr_more::PROGRESS_TOTAL] {
            let v = pick(r, &[0, 1, 5, 100, 0xffff_fffd, 0x7fff_ffff, 0x8000_0000, 7]);
            put32(c, THIS + off, v);
        }
        let shown = if r.next_u32() & 1 == 0 {
            c.bus.read32(THIS + mgr::SLOT)
        } else {
            r.next_u32()
        };
        put32(c, THIS + mgr_more::SHOWN_SLOT, shown);
    }

    /// Boundary run of this list: `run` with the wide map and the extra fixture.
    fn run_x(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4d43_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                arm_extra(c);
                world(c, &mut r);
                world_more(c, &mut r);
                fix(c, &mut r);
            },
            map_wide,
            &[],
        );
    }

    macro_rules! list2_test {
        ($(#[$doc:meta])* $name:ident, $addr:literal, $gen:ident, $adapter:ident $(, $fix:expr)?) => {
            $(#[$doc])*
            #[test]
            fn $name() {
                run_x(
                    $adapter,
                    $addr,
                    &|_c, _r| {
                        $( ($fix)(_c, _r); )?
                    },
                );
            }
        };
    }

    list2_test!(
        /// Busy; the done callback (end with 1); the retry callback (operation done); neither.
        state05_boundary,
        0x0023_eb80,
        f_0023eb80__generated,
        a_state05
    );
    list2_test!(
        /// Format pending or not; predicates `0x1a8` (state 4), `0x48` (state 0xc), `+0xc4`
        /// (cleared, state 0xb); then the done callback (end) and the `+0x88` callback.
        state0a_format_boundary,
        0x0023_ef68,
        f_0023ef68__generated,
        a_state0a_format
    );
    list2_test!(
        /// The wait positive (counted down only), zero, negative; busy; predicate `0x48` both ways.
        state0b_format_boundary,
        0x0023_f050,
        f_0023f050__generated,
        a_state0b_format
    );
    list2_test!(
        /// The done callback answering 0 (nothing) and non-zero (end, card info, format pending).
        state0c_boundary,
        0x0023_f0f8,
        f_0023f0f8__generated,
        a_state0c
    );
    list2_test!(
        /// Busy; done (end with 0); retry (flag, operation done, dirty cleared); neither.
        state14_boundary,
        0x0023_f150,
        f_0023f150__generated,
        a_state14
    );
    list2_test!(
        /// Busy; done (end with 0); retry (operation done); neither.
        state15_boundary,
        0x0023_f1d8,
        f_0023f1d8__generated,
        a_state15
    );
    list2_test!(
        /// Busy; retry (operation done); done (end with 0); neither.
        state17_boundary,
        0x0023_f258,
        f_0023f258__generated,
        a_state17
    );
    list2_test!(
        /// The request of state 1.
        state13_boundary,
        0x0023_f2d8,
        f_0023f2d8__generated,
        a_state13
    );
    list2_test!(
        /// The request of state 1 (`State23`, the same body).
        state23_boundary,
        0x0023_ffc0,
        f_0023ffc0__generated,
        a_state13
    );
    list2_test!(
        /// Busy; predicate `0x248` true (state 0x14) and false (0xf).
        state0e_boundary,
        0x0023_f3a0,
        f_0023f3a0__generated,
        a_state0e
    );
    list2_test!(
        /// Busy; predicate `0x248` false (0x10); true with `0x250` true (0x37) and false (0x14).
        state0f_save_boundary,
        0x0023_f438,
        f_0023f438__generated,
        a_state0f_save
    );
    list2_test!(
        /// The progress fraction (integers incl. zero total, negative, sign bit); predicate
        /// `0x248` true (progress ended with 1) and false (state 0x11).
        state10_save_boundary,
        0x0023_f4f8,
        f_0023f4f8__generated,
        a_state10_save
    );
    list2_test!(
        /// The slot unchanged and changed (status and dirty cleared); card info asked for.
        refresh_slot_boundary,
        0x0023_fae0,
        f_0023fae0__generated,
        a_refresh_slot
    );
    list2_test!(
        /// The slot kept and the virtual request with the slot and the card passed on.
        request_card_info_boundary,
        0x0023_fb20,
        f_0023fb20__generated,
        a_request_card_info,
        |c: &mut Cpu, r: &mut Rng| {
            let slot = r.next_u32() & 7;
            args(c, &[THIS, slot]);
        }
    );
    list2_test!(
        /// The request words cleared, state 0 requested, mode 1.
        reset_boundary,
        0x0023_fb58,
        f_0023fb58__generated,
        a_reset
    );
    list2_test!(
        /// The wait counted down (positive, zero, negative, extremes); busy; predicate `0x248`
        /// true (0x14); wait still positive; the `+0xc` callback and state 0x13.
        state12_save_boundary,
        0x0023_fbb8,
        f_0023fbb8__generated,
        a_state12_save
    );
    list2_test!(
        /// Busy; done (state 3); retry (state 6); neither.
        state24_boundary,
        0x0023_fc70,
        f_0023fc70__generated,
        a_state24
    );
    list2_test!(
        /// End with 1, then the `+0x38` callback.
        state26_boundary,
        0x0023_fd08,
        f_0023fd08__generated,
        a_state26
    );
    list2_test!(
        /// Busy; done (end with 1); retry (operation done); neither (the `+0x68` callback).
        state25_boundary,
        0x0023_fe70,
        f_0023fe70__generated,
        a_state25
    );
    list2_test!(
        /// The wait positive (counted down only), zero, negative; busy; predicate `0x248` true
        /// (state 0x24, `+0x2c`) and false (state 0x23, `+0x28`).
        state22_load_boundary,
        0x0023_ff00,
        f_0023ff00__generated,
        a_state22_load
    );

    // --- List 3. -------------------------------------------------------------------------------

    /// More targets: the callback and card slots of this list.
    const K_CB_30: u32 = 23;
    const K_CLOSE: u32 = 24;
    const K_READ_CHUNK: u32 = 25;
    const K_WRITE_NAME_W: u32 = 26;
    const K_WRITE_CHUNK: u32 = 27;
    const K_FINISH: u32 = 28;

    /// The extra vtable slots and the `+0x30` callback of the fixture of this list (the answers
    /// of the targets are set by `world_more`).
    fn world_more3(c: &mut Cpu, r: &mut Rng) {
        for (index, k) in [
            (card_3::CLOSE, K_CLOSE),
            (card_3::READ_CHUNK, K_READ_CHUNK),
            (card_3::WRITE_NAME_W, K_WRITE_NAME_W),
            (card_3::WRITE_CHUNK, K_WRITE_CHUNK),
            (card_3::FINISH, K_FINISH),
        ] {
            slot(c, r, CARD_VT, index, k);
        }
        put32(c, THIS + mgr_3::CB_30, target(K_CB_30));
    }

    /// Boundary run of this list: `run_x` with the extra fixture of list 3.
    fn run_y(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4d43_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                arm_extra(c);
                world(c, &mut r);
                world_more(c, &mut r);
                world_more3(c, &mut r);
                fix(c, &mut r);
            },
            map_wide,
            &[],
        );
    }

    macro_rules! list3_test {
        ($(#[$doc:meta])* $name:ident, $addr:literal, $gen:ident, $adapter:ident $(, $fix:expr)?) => {
            $(#[$doc])*
            #[test]
            fn $name() {
                run_y(
                    $adapter,
                    $addr,
                    &|_c, _r| {
                        $( ($fix)(_c, _r); )?
                    },
                );
            }
        };
    }

    list3_test!(
        /// Finished (state 0x24, the `+0x2c` callback) and not (state 0x20).
        state1f_load_boundary,
        0x0024_00b0,
        f_002400b0__generated,
        a_state1f_load
    );
    list3_test!(
        /// The wait counted down (positive, zero, negative, extremes); busy; finished (0x24,
        /// callback); wait still positive; wait exhausted (0x22).
        state21_load_boundary,
        0x0024_05d0,
        f_002405d0__generated,
        a_state21_load
    );
    list3_test!(
        /// Busy; not ready (4); finished (0x1c); the `+0x68` callback (0x19); the done callback
        /// (end with 1); neither.
        state18_boundary,
        0x0024_0688,
        f_00240688__generated,
        a_state18
    );
    list3_test!(
        /// Busy; finished (0x1c) and not (0x1a).
        state19_delete_boundary,
        0x0024_0768,
        f_00240768__generated,
        a_state19_delete
    );
    list3_test!(
        /// Busy; the done callback answering 0 and non-zero (end with 0).
        state1c_boundary,
        0x0024_0800,
        f_00240800__generated,
        a_state1c
    );
    list3_test!(
        /// Wait positive: busy (counted down), finished (0x1c, wait kept), else the slot passed to
        /// the card and counted down; wait not positive: busy; finished (0x1c); else 0x1b.
        state1a_delete_boundary,
        0x0024_0860,
        f_00240860__generated,
        a_state1a_delete
    );
    list3_test!(
        /// Busy; the `+0x30` callback answering 0 and non-zero (state 6).
        state1b_boundary,
        0x0024_0960,
        f_00240960__generated,
        a_state1b
    );
    list3_test!(
        /// Busy; not ready (4); the `+0x88` callback (0x28); done (end with 1); retry (operation
        /// done); neither.
        state27_format_boundary,
        0x0024_0ab0,
        f_00240ab0__generated,
        a_state27_format
    );
    list3_test!(
        /// The wait counted down (positive: return before the busy check); busy; predicate `0x48`
        /// both ways (0x29, 0x2a).
        state28_format_boundary,
        0x0024_0b88,
        f_00240b88__generated,
        a_state28_format
    );
    list3_test!(
        /// The done callback answering 0 (nothing) and non-zero (state 1, card info, format
        /// pending).
        state29_boundary,
        0x0024_0c30,
        f_00240c30__generated,
        a_state29
    );
    list3_test!(
        /// The request of state 6.
        state2a_boundary,
        0x0024_0c90,
        f_00240c90__generated,
        a_state2a
    );
    list3_test!(
        /// The request of state 1 (`State2D`, the body of `State13`).
        state2d_boundary,
        0x0024_0eb0,
        f_00240eb0__generated,
        a_state13
    );
    list3_test!(
        /// The request of state 6 (`State2E`, the body of `State2A`).
        state2e_boundary,
        0x0024_0ee0,
        f_00240ee0__generated,
        a_state2a
    );
    list3_test!(
        /// Busy; retry (operation done); done (end with 1); neither.
        state30_boundary,
        0x0024_0f30,
        f_00240f30__generated,
        a_state30
    );
    list3_test!(
        /// The save flag set, the card's slot `0x128` with `a1`..`a3` passed on, `a3` remembered.
        write_save_by_name_w_boundary,
        0x0024_1000,
        f_00241000__generated,
        a_write_save_by_name_w,
        |c: &mut Cpu, r: &mut Rng| {
            let (a, b, d) = (r.next_u32(), r.next_u32() & 0xffff, r.next_u32() & 0xfff);
            args(c, &[THIS, a, b, d]);
        }
    );
    list3_test!(
        /// The card's slot `0x60` with the card object in `a1`.
        close_card_boundary,
        0x0024_10a0,
        f_002410a0__generated,
        a_close_card
    );
    list3_test!(
        /// The words counted (also across the sign), the save flag set, the card's slot `0x148`
        /// with `a1`, `a2` and 1.
        write_save_chunk_boundary,
        0x0024_1138,
        f_00241138__generated,
        a_write_save_chunk,
        |c: &mut Cpu, r: &mut Rng| {
            let a = r.next_u32();
            let n = pick(r, &[0, 1, 0x1000, 0xffff_ffff, 0x7fff_ffff]);
            args(c, &[THIS, a, n]);
        }
    );
    list3_test!(
        /// Playing or not (stop the playback); `v` zero (nothing more) and non-zero (mode 0,
        /// state 0x14).
        end_progress_boundary,
        0x0024_1180,
        f_00241180__generated,
        a_end_progress,
        |c: &mut Cpu, r: &mut Rng| {
            let v = pick(r, &[0, 1, 0x100, 0xffff_ffff]);
            args(c, &[THIS, v]);
        }
    );
    list3_test!(
        /// The words counted, the card's slot `0xf0` with `a1`, `a2` and the card object.
        read_save_chunk_boundary,
        0x0024_1200,
        f_00241200__generated,
        a_read_save_chunk,
        |c: &mut Cpu, r: &mut Rng| {
            let a = r.next_u32();
            let n = pick(r, &[0, 1, 0x1000, 0xffff_ffff, 0x7fff_ffff]);
            args(c, &[THIS, a, n]);
        }
    );
    list3_test!(
        /// The card's slot `0x108`, state 0x24 and the `+0x2c` callback.
        finish_load_boundary,
        0x0024_1240,
        f_00241240__generated,
        a_finish_load
    );

    // --- List 4. -------------------------------------------------------------------------------

    gated!(
        fake_be_instance,
        BE_GET_INSTANCE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_be_interface,
        BE_GET_INTERFACE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_build_system_save,
        BE_BUILD_SYSTEM_SAVE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_system_save_size,
        BE_SYSTEM_SAVE_SIZE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_ustr_from_ascii,
        USTR_FROM_ASCII,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_ustr_sprintf,
        USTR_SPRINTF,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_get_save_type_tag,
        GET_SAVE_TYPE_TAG,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_get_product_code,
        GET_PRODUCT_CODE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_write_save_by_name_w,
        WRITE_SAVE_BY_NAME_W,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_read_card_status,
        READ_CARD_STATUS,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_operator_delete,
        OPERATOR_DELETE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_mem_alloc_named,
        MEM_ALLOC_NAMED,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_mc_manager_ctor,
        MC_MANAGER_CTOR,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    /// Not zero: [`fake_qsort`] runs the game's own sort.
    const REAL_SORT: u32 = DATA + 0x5900;

    /// A sort that exchanges the first and the last entry: the nearest two are read after it.
    fn fake_qsort(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC || c.bus.read32(REAL_SORT) != 0 {
            return fall_back(c);
        }
        let first = arg(c, 0);
        let last = first + 8 * (arg(c, 1) - 1);
        for off in [0, 4] {
            let (a, b) = (rd32(c, first + off), rd32(c, last + off));
            put32(c, first + off, b);
            put32(c, last + off, a);
        }
        fakes::fake_call(c, QSORT);
    }
    gated!(
        fake_build_occluder_planes,
        BUILD_OCCLUDER_PLANES,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_upload_occluder,
        UPLOAD_OCCLUDER,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    /// The fakes of the callees of this list, hooked once.
    fn arm_z(c: &mut Cpu) {
        macro_rules! hooks {
            ($(($slot:path, $fake:ident)),* $(,)?) => {$(
                hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);
            )*};
        }
        hooks! {
            (ssx3_ee::s01::OVERRIDE_0014DC80, fake_be_instance),
            (ssx3_ee::s01::OVERRIDE_0014DD58, fake_be_interface),
            (ssx3_ee::s01::OVERRIDE_00152758, fake_build_system_save),
            (ssx3_ee::s01::OVERRIDE_00152948, fake_system_save_size),
            (ssx3_ee::s08::OVERRIDE_002C2540, fake_ustr_from_ascii),
            (ssx3_ee::s08::OVERRIDE_002C26D0, fake_ustr_sprintf),
            (ssx3_ee::s06::OVERRIDE_00241D40, fake_get_save_type_tag),
            (ssx3_ee::s06::OVERRIDE_00241AA0, fake_get_product_code),
            (ssx3_ee::s06::OVERRIDE_00241000, fake_write_save_by_name_w),
            (ssx3_ee::s06::OVERRIDE_00241B20, fake_read_card_status),
            (ssx3_ee::s10::OVERRIDE_00317E50, fake_operator_delete),
            (ssx3_ee::s10::OVERRIDE_00317D70, fake_mem_alloc_named),
            (ssx3_ee::s06::OVERRIDE_00242288, fake_mc_manager_ctor),
            (ssx3_ee::s15::OVERRIDE_00418EF8, fake_qsort),
            (ssx3_ee::s06::OVERRIDE_002429B0, fake_build_occluder_planes),
            (ssx3_ee::s05::OVERRIDE_00229F88, fake_upload_occluder),
        }
        c.bus.write32(GATE, MAGIC);
    }

    /// More targets: the card slots, callbacks and graphics manager slots of this list, and the
    /// answer word of `ReadCardStatus`.
    const K_NUM_SLOTS: u32 = 29;
    const K_CB_AC: u32 = 30;
    const K_CB_ACK: u32 = 31;
    const K_GET_NET: u32 = 32;
    const K_GET_VIEW: u32 = 33;
    const K_CLIP: u32 = 34;
    const K_CARD_START: u32 = 35;
    const K_STATUS: u32 = 36;
    /// The graphics manager, its vtable, the view matrix, the camera box, the curtains and the
    /// operands of the occlusion functions.
    const CAM: u32 = DATA + 0x10_0000;
    const CAM_VT: u32 = DATA + 0x10_2000;
    const MTX: u32 = DATA + 0x10_3000;
    const BBOX: u32 = DATA + 0x5300;
    const EYE: u32 = DATA + 0x5000;
    const OCC: u32 = DATA + 0x5100;
    const NODE: u32 = DATA + 0x5400;
    const NODE_B: u32 = DATA + 0x5500;
    const NODE_C: u32 = DATA + 0x5600;
    const DST: u32 = DATA + 0x5800;

    /// `OcclusionMan` fields.
    const HEAD: u32 = 0x00;
    const CURTAINS: u32 = 0x04;

    /// As `map_wide`, with 64 targets and the answer of `ReadCardStatus`; the float argument
    /// registers are not compared (the old `BuildVisible` leaves matrix words in `f12`/`f13`,
    /// which no callee reads).
    fn map_z(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let mut r = *r;
        r[5] = 0;
        r[6] = 0;
        let t = r[0] as u32;
        let forced = if t == READ_CARD_STATUS {
            Some(c.bus.read32(ANS + 4 * K_STATUS))
        } else if (NOWHERE..NOWHERE + 0x400).contains(&t) {
            Some(c.bus.read32(ANS + 4 * ((t - NOWHERE) / 0x10)))
        } else {
            None
        };
        match forced {
            Some(v) => Map::AsWith(r, v as u64),
            None => match fakes::kernel_map(c, &r) {
                Map::Keep => Map::As(r),
                m => m,
            },
        }
    }

    /// The card slots and callbacks of this list, the cached slot count, the camera with its
    /// vtable and the view matrix, and the answers of the new targets.
    fn world_z(c: &mut Cpu, r: &mut Rng) {
        slot(c, r, CARD_VT, card_4::NUM_SLOTS, K_NUM_SLOTS);
        slot(c, r, CARD_VT, card_4::START, K_CARD_START);
        put32(c, THIS + mgr_4::CB_SCANNED_2, target(K_CB_AC));
        put32(c, THIS + mgr_4::CB_ACK, target(K_CB_ACK));
        for k in 0x20..0x40 {
            let v = pick(r, &[0, 1, 0x7000_0001]);
            put32(c, ANS + 4 * k, v);
        }
        let n = pick(r, &[0, 1, 2, 5, 0xffff_ffff, 0x7fff_ffff]);
        put32(c, ANS + 4 * K_NUM_SLOTS, n);
        let ack = pick(r, &[0, 1, 0x100]);
        put32(c, ANS + 4 * K_CB_ACK, ack);
        let clip = pick(r, &[0, 1, 0, 2]);
        put32(c, ANS + 4 * K_CLIP, clip);
        put32(c, ANS + 4 * K_GET_VIEW, MTX);
        let cached = pick(r, &[0xffff_ffff, 0xffff_fffe, 0, 1, 3, 0x8000_0000]);
        put32(c, THIS + mgr_4::NUM_SLOTS, cached);
        put32(c, CAMERA, CAM);
        put32(c, CAM + CAMERA_VT, CAM_VT);
        slot(c, r, CAM_VT, cam_slot::GET_NET_MATRIX, K_GET_NET);
        slot(c, r, CAM_VT, cam_slot::GET_VIEW, K_GET_VIEW);
        slot(c, r, CAM_VT, cam_slot::CLIP_BOUND_BOX, K_CLIP);
        for i in 0..16 {
            let v = r.edge_f32();
            put32(c, MTX + 4 * i, v);
        }
    }

    /// Boundary run of this list: `run_y` with the extra fakes and fixture.
    fn run_z(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4d43_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                arm_extra(c);
                arm_z(c);
                world(c, &mut r);
                world_more(c, &mut r);
                world_more3(c, &mut r);
                world_z(c, &mut r);
                fix(c, &mut r);
            },
            map_z,
            &[],
        );
    }

    macro_rules! list4_test {
        ($(#[$doc:meta])* $name:ident, $addr:literal, $gen:ident, $adapter:ident $(, $fix:expr)?) => {
            $(#[$doc])*
            #[test]
            fn $name() {
                run_z(
                    $adapter,
                    $addr,
                    &|_c, _r| {
                        $( ($fix)(_c, _r); )?
                    },
                );
            }
        };
    }

    /// A small float (an integer) as bits.
    fn fl(v: i32) -> u32 {
        (v as f32).to_bits()
    }

    /// The device record of slot 0..3 and of a negative slot.
    #[test]
    fn get_slot_free_space_boundary() {
        store_v0!(t, a_get_slot_free_space);
        run_z(t, 0x0024_19d8, &|c, r| {
            let slot = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            args(c, &[THIS, slot]);
        });
    }

    list4_test!(
        /// Not plugged in, one of the three presence words zero (nothing), all set (both
        /// strings widened, then the formatted line).
        format_slot_total_space_boundary,
        0x0024_19f0,
        f_002419f0__generated,
        a_format_slot_total_space,
        |c: &mut Cpu, r: &mut Rng| {
            let slot = pick(r, &[0, 1, 2, 3]);
            let dev = THIS + slot * dev_rec::SIZE;
            for off in [
                dev_rec::PLUGGED_IN,
                dev_rec::PRESENT_A,
                dev_rec::PRESENT_B,
                dev_rec::PRESENT_C,
            ] {
                let v = pick(r, &[0, 1, 1, 1, 0x100]);
                put32(c, dev + off, v);
            }
            args(c, &[THIS, slot, DST]);
        }
    );

    list4_test!(
        /// The buffer passed to the widening call.
        get_product_code_boundary,
        0x0024_1aa0,
        f_00241aa0__generated,
        a_get_product_code,
        |c: &mut Cpu, r: &mut Rng| {
            let n = pick(r, &[0x200, 0x82]);
            args(c, &[DST, n]);
        }
    );

    /// Cached (non-negative) count returned; negative: asked of the card object, which answers
    /// 0, 1, 2, 5, -1 and 0x7fffffff (clamped to 1 from 2 up).
    #[test]
    fn get_num_slots_boundary() {
        store_v0!(t, a_get_num_slots);
        run_z(t, 0x0024_1ac0, &|_, _| {});
    }

    /// The status unchanged / changed, acknowledged or not (unchanged and acknowledged: 0; else
    /// stored and, on a change, the callback's answer kept), result `ack ^ 1`. (Statuses stay
    /// below bit 31: the faked `ReadCardStatus` answers zero-extended, the old body compares
    /// 64-bit registers.)
    #[test]
    fn poll_card_status_boundary() {
        store_v0!(t, a_poll_card_status);
        run_z(t, 0x0024_1cd8, &|c, r| {
            let st = pick(r, &[0, 1, 4, 0x1e0, 0x1e4, 0x20, 0x7fff_0001]);
            put32(c, THIS + mgr::STATUS, st);
            let new = pick(r, &[st, st, st ^ 4, 0x1e0]);
            put32(c, ANS + 4 * K_STATUS, new);
            let ack = pick(r, &[0, 1, 0x100]);
            put32(c, THIS + mgr::SLOT_DIRTY, ack);
        });
    }

    list4_test!(
        /// Modes 0, 1, 2 (their tag) and others (nothing), negative included.
        get_save_type_tag_boundary,
        0x0024_1d40,
        f_00241d40__generated,
        a_get_save_type_tag,
        |c: &mut Cpu, r: &mut Rng| {
            let mode = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 5]);
            args(c, &[THIS, mode, DST, 0x82]);
        }
    );

    list4_test!(
        /// The destination and `n + 1` (also wrapping to 0).
        format_slot_name_boundary,
        0x0024_1dc8,
        f_00241dc8__generated,
        a_format_slot_name,
        |c: &mut Cpu, r: &mut Rng| {
            let n = pick(r, &[0, 5, 0x7fff_ffff, 0xffff_ffff]);
            args(c, &[THIS, DST, n]);
        }
    );

    list4_test!(
        /// The scanned callback, then state 0x35 (card busy) or 0x33.
        on_card_scanned_boundary,
        0x0024_1fd0,
        f_00241fd0__generated,
        a_on_card_scanned
    );

    list4_test!(
        /// The format-pending flag cleared, then state 3 (card busy) or 2.
        return_to_slot_state_boundary,
        0x0024_2050,
        f_00242050__generated,
        a_return_to_slot_state
    );

    list4_test!(
        /// The notifier table and save flag; the manager freed for odd flags only.
        mc_manager_dtor_boundary,
        0x0024_24c8,
        f_002424c8__generated,
        a_mc_manager_dtor,
        |c: &mut Cpu, r: &mut Rng| {
            let flags = pick(r, &[0, 1, 2, 3]);
            args(c, &[THIS, flags]);
        }
    );

    list4_test!(
        /// The words reset, slot 0 selected and refreshed, state 2, the card object's scan.
        begin_slot_select_boundary,
        0x0024_1380,
        f_00241380__generated,
        a_begin_slot_select
    );

    list4_test!(
        /// The whole text composition and write (a2/a3 zeroed: the leftovers of the old body in
        /// those registers are the caller's and not reproduced).
        begin_replay_write_boundary,
        0x0024_12a0,
        f_002412a0__generated,
        a_begin_replay_write,
        |c: &mut Cpu, _r: &mut Rng| {
            args(c, &[THIS, 0, 0, 0]);
        }
    );

    /// The singleton existing, or created through the allocation and the constructor.
    #[test]
    fn get_instance_boundary() {
        store_v0!(t, a_get_instance);
        run_z(t, 0x0023_c808, &|c, r| {
            let p = pick(r, &[0, THIS, 0]);
            put32(c, MANAGER_PTR, p);
        });
    }

    /// The returned object and the zeroed words.
    #[test]
    fn occlusion_man_ctor_boundary() {
        store_v0!(t, a_occlusion_man_ctor);
        run_z(t, 0x0024_2500, &|c, _| {
            hold_live::<OcclusionMan>(c, THIS);
        });
    }

    list4_test!(
        /// Freed for odd flags only.
        occlusion_man_dtor_boundary,
        0x0024_2518,
        f_00242518__generated,
        a_occlusion_man_dtor,
        |c: &mut Cpu, r: &mut Rng| {
            let flags = pick(r, &[0, 1, 2, 3]);
            args(c, &[THIS, flags]);
        }
    );

    /// Random words in the three node records.
    fn nodes(c: &mut Cpu, r: &mut Rng) {
        for n in [NODE, NODE_B, NODE_C] {
            for off in (0..0x100).step_by(4) {
                let v = r.next_u32();
                put32(c, n + off, v);
            }
        }
    }

    list4_test!(
        /// An empty list and a list with a head (its `prev` set), the count incremented.
        occlusion_man_add_occluder_boundary,
        0x0024_2540,
        f_00242540__generated,
        a_occlusion_man_add_occluder,
        |c: &mut Cpu, r: &mut Rng| {
            nodes(c, r);
            let head = pick(r, &[0, NODE_B]);
            put32(c, THIS + HEAD, head);
            hold_live::<OcclusionMan>(c, THIS);
            args(c, &[THIS, NODE]);
        }
    );

    list4_test!(
        /// Node with and without a previous and a next, the head or not, the count decremented.
        occlusion_man_remove_occluder_boundary,
        0x0024_2570,
        f_00242570__generated,
        a_occlusion_man_remove_occluder,
        |c: &mut Cpu, r: &mut Rng| {
            nodes(c, r);
            let prev = pick(r, &[0, NODE_C]);
            let next = pick(r, &[0, NODE_B]);
            put32(c, NODE + curtain::PREV, prev);
            put32(c, NODE + curtain::NEXT, next);
            let head = pick(r, &[NODE, NODE, NODE_B, 0]);
            put32(c, THIS + HEAD, head);
            hold_live::<OcclusionMan>(c, THIS);
            args(c, &[THIS, NODE]);
        }
    );

    /// Less, greater, equal (also zeros of both signs and denormals).
    #[test]
    fn occlusion_man_compare_by_distance_boundary() {
        store_v0!(t, a_occlusion_man_compare_by_distance);
        run_z(t, 0x0024_2978, &|c, r| {
            let a = r.edge_f32();
            let b = pick(r, &[a, a, 0, 0x8000_0000, 1]);
            let b = if r.next_u32() % 3 == 0 {
                r.edge_f32()
            } else {
                b
            };
            put32(c, NODE + 4, a);
            put32(c, NODE_B + 4, b);
            args(c, &[NODE, NODE_B]);
        });
    }

    list4_test!(
        /// Eye and corners as small integers (regular planes) or edge-case floats (zero length,
        /// denormals, the largest exponent).
        occlusion_man_build_occluder_planes_boundary,
        0x0024_29b0,
        f_002429b0__generated,
        a_occlusion_man_build_occluder_planes,
        |c: &mut Cpu, r: &mut Rng| {
            let small = r.next_u32() % 2 == 0;
            for i in 0..4 {
                let v = if small {
                    fl((r.next_u32() % 9) as i32 - 4)
                } else {
                    r.edge_f32()
                };
                put32(c, EYE + 4 * i, v);
            }
            for i in 0..0x50 / 4 {
                let v = if small {
                    fl((r.next_u32() % 9) as i32 - 4)
                } else {
                    r.edge_f32()
                };
                put32(c, OCC + 4 * i, v);
            }
            args(c, &[THIS, EYE, OCC]);
        }
    );

    list4_test!(
        /// No curtains registered (nothing); curtains whose box misses or overlaps the camera
        /// box, clipped or not (`ClipBoundBox` answers 0, 1, 2), facing or not; none, one, two
        /// or three kept (sort, planes and upload of the nearest two).
        occlusion_man_build_visible_boundary,
        0x0024_25c0,
        f_002425c0__generated,
        a_occlusion_man_build_visible,
        |c: &mut Cpu, r: &mut Rng| {
            let n = r.next_u32() % 4;
            let count = pick(r, &[1, 1, 1, 0]);
            put32(c, THIS + CURTAINS, count);
            let nodes_at = [NODE, NODE_B, NODE_C];
            put32(c, THIS + HEAD, if n == 0 { 0 } else { NODE });
            let coord = |r: &mut Rng, lo: i32| {
                if r.next_u32() % 8 == 0 {
                    r.edge_f32()
                } else {
                    fl(lo + (r.next_u32() % 6) as i32)
                }
            };
            for i in 0..n as usize {
                let at = nodes_at[i];
                for off in (0..0x100).step_by(4) {
                    let v = r.next_u32();
                    put32(c, at + off, v);
                }
                for k in 0..4 {
                    let v = fl((r.next_u32() % 9) as i32 - 4);
                    put32(c, at + curtain::POS + 4 * k, v);
                    let v = fl((r.next_u32() % 5) as i32 - 2);
                    put32(c, at + curtain::PLANE + 4 * k, v);
                }
                for k in 0..3 {
                    let lo = coord(r, -4);
                    put32(c, at + curtain::MIN + 4 * k, lo);
                    let hi = coord(r, 0);
                    put32(c, at + curtain::MAX + 4 * k, hi);
                }
                let next = if i + 1 < n as usize {
                    nodes_at[i + 1]
                } else {
                    0
                };
                put32(c, at + curtain::NEXT, next);
            }
            for k in 0..3 {
                let lo = coord(r, -3);
                put32(c, BBOX + 4 * k, lo);
                let hi = coord(r, 1);
                put32(c, BBOX + 0x10 + 4 * k, hi);
            }
            hold_live::<OcclusionMan>(c, THIS);
            args(c, &[THIS, BBOX]);
        }
    );

    /// The registered curtains of [`build_visible_of`].
    fn node_of(i: u32) -> u32 {
        DATA + 0x8000 + 0x100 * i
    }

    /// `OcclusionMan_BuildVisible` with `n` curtains registered, all of them at the origin,
    /// overlapping the camera box and facing the eye, after `fix`.
    fn build_visible_of(n: u32, fix: impl FnOnce(&mut Cpu)) -> Box<Cpu> {
        let mut c = crate::difftest::fresh();
        let mut r = fakes::machine(&mut c, 0, 0, 0);
        arm(&mut c);
        arm_extra(&mut c);
        arm_z(&mut c);
        world_z(&mut c, &mut r);
        put32(&mut c, THIS + CURTAINS, n);
        put32(&mut c, THIS + HEAD, node_of(0));
        for i in 0..n {
            let next = if i + 1 < n { node_of(i + 1) } else { 0 };
            put32(&mut c, node_of(i) + curtain::NEXT, next);
        }
        args(&mut c, &[THIS, BBOX]);
        fix(&mut c);
        a_occlusion_man_build_visible(&mut c);
        c
    }

    fn halt_of(c: &mut Cpu) -> Option<String> {
        ssx3_ps2::mr!(c).kernel.halted.clone()
    }

    /// The curtains in view, by the number of their node.
    fn in_view_of(c: &mut Cpu) -> Vec<u32> {
        let man = c.object::<OcclusionMan>(THIS);
        man.in_view[..man.in_view_count as usize]
            .iter()
            .map(|entry| (entry.curtain - node_of(0)) / 0x100)
            .collect()
    }

    /// The calls before the curtains (the net matrix, the view twice); each curtain is one more.
    const CALLS_BEFORE: u32 = 3;

    #[test]
    fn build_visible_fills_the_table() {
        let mut c = build_visible_of(32, |_| {});
        assert_eq!(halt_of(&mut c), None);
        // As the fake sort leaves them: the first and the last exchanged.
        let mut expect: Vec<u32> = (0..32).collect();
        expect.swap(0, 31);
        assert_eq!(in_view_of(&mut c), expect);
    }

    /// The limit is on the curtains in view, not on the registered ones.
    #[test]
    fn build_visible_does_not_count_curtains_out_of_view() {
        let mut c = build_visible_of(33, |c| {
            put32(c, node_of(5) + curtain::MIN, ONE);
        });
        assert_eq!(halt_of(&mut c), None);
        let man = c.object::<OcclusionMan>(THIS);
        assert_eq!((man.curtains, man.in_view_count), (33, 32));
        assert!(!in_view_of(&mut c).contains(&5));
    }

    /// It stops at the 33rd curtain and does not look at the 34th.
    #[test]
    fn build_visible_stops_when_the_table_is_too_small() {
        let mut c = build_visible_of(34, |_| {});
        let message = halt_of(&mut c).expect("no halt");
        assert!(
            message.contains("33 curtains in view, at most 32"),
            "{message}"
        );
        assert_eq!(c.bus.read32(fakes::LOG_COUNT), CALLS_BEFORE + 33);
    }

    /// A sort that does not return: its table stays, and nothing is built from it.
    #[test]
    fn build_visible_stops_with_the_sort() {
        let sort = CALLS_BEFORE + 3;
        let mut c = build_visible_of(3, |c| c.bus.write32(fakes::LOG_UNWIND_AT, sort));
        assert_eq!(c.bus.read32(fakes::LOG_COUNT), sort + 1);
        assert_eq!(in_view_of(&mut c), [2, 1, 0]);
        let man = c.object::<OcclusionMan>(THIS);
        assert_eq!((man.active, man.mask), (0, 0));
    }

    /// The game's `qsort` does not keep the order of equal distances, and the first two of its
    /// order are the ones that hide things.
    #[test]
    fn build_visible_orders_equal_distances_as_the_game_does() {
        let mut c = build_visible_of(7, |c| put32(c, REAL_SORT, 1));
        assert_eq!(in_view_of(&mut c), [3, 1, 2, 0, 4, 5, 6]);
    }

    // --- List 5. -------------------------------------------------------------------------------

    /// More targets: the card slots and callbacks of this list, after the 37 of the others.
    const K_N_SET_DATA: u32 = 37;
    const K_N_FORMATTED: u32 = 38;
    const K_N_ENCODING: u32 = 39;
    const K_N_DAMAGED: u32 = 40;
    const K_N_WRONG: u32 = 41;
    const K_N_INVALID: u32 = 42;
    const K_N_HAS_FILE: u32 = 43;
    const K_N_FILE_A: u32 = 44;
    const K_N_FILE_B: u32 = 45;
    const K_N_CARD_CHANGED: u32 = 46;
    const K_N_CLEAR_CHANGED: u32 = 47;
    const K_N_PRESENT: u32 = 48;
    const K_N_START_CHECK: u32 = 49;
    const K_N_SET_TITLE: u32 = 50;
    const K_N_COUNT: u32 = 51;
    const K_N_DELETE_FILE: u32 = 52;
    const K_N_SAVE_STATE: u32 = 53;
    const K_N_SLOT70: u32 = 54;
    const K_N_CB_64: u32 = 55;
    const K_N_CB_70: u32 = 56;
    const K_N_CB_74: u32 = 57;
    const K_N_CB_78: u32 = 58;
    const K_N_CB_7C: u32 = 59;
    const K_N_CB_80: u32 = 60;
    const K_N_CB_04: u32 = 61;
    const K_N_CB_08: u32 = 62;
    const K_N_LOCALE: u32 = 63;
    /// The application object, the locale and its table.
    const APP: u32 = DATA + 0x6400;
    const LOC: u32 = DATA + 0x6500;
    const LOC_VT: u32 = DATA + 0x6600;
    /// The switch's jump table: the case blocks of states 2..=0x38 (`.rodata` of the image).
    const JUMP_TABLE: u32 = 0x0047_c280;
    const JUMP_BLOCKS: [u32; 0x37] = [
        0x0023df50, 0x0023df60, 0x0023df70, 0x0023df80, 0x0023df90, 0x0023e070, 0x0023e248,
        0x0023e180, 0x0023dfa0, 0x0023dfb0, 0x0023dfc0, 0x0023e020, 0x0023e030, 0x0023e040,
        0x0023e050, 0x0023e060, 0x0023e080, 0x0023dfe0, 0x0023dff0, 0x0023e000, 0x0023dfd0,
        0x0023e010, 0x0023e130, 0x0023e140, 0x0023e150, 0x0023e160, 0x0023e170, 0x0023e100,
        0x0023e0d0, 0x0023e0e0, 0x0023e0f0, 0x0023e110, 0x0023e090, 0x0023e0a0, 0x0023e0b0,
        0x0023e0c0, 0x0023e120, 0x0023e190, 0x0023e1a0, 0x0023e1b0, 0x0023e1c0, 0x0023e1d0,
        0x0023e1e0, 0x0023e1f0, 0x0023e200, 0x0023e210, 0x0023e220, 0x0023def0, 0x0023df00,
        0x0023df30, 0x0023df40, 0x0023df10, 0x0023df20, 0x0023e230, 0x0023e240,
    ];

    gated!(
        fake_be_profile_size,
        BE_PROFILE_SAVE_SIZE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_be_player_name,
        BE_NEW_PLAYER_NAME,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_ustr_copy,
        USTR_COPY,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_hash,
        GET_HASH_VALUE_32,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_next_slot,
        NEXT_SLOT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_prev_slot,
        PREV_SLOT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_read_dir_info,
        READ_DIR_INFO,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_format_save_desc,
        FORMAT_SAVE_DESC,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    /// The state handlers the switch calls, all faked (each answers from its call index).
    macro_rules! handler_fakes {
        ($(($addr:literal, $slot:ident, $gen:ident, $fake:ident)),* $(,)?) => {
            $( gated!($fake, $addr, ssx3_game_base::difftest::fakes::deleted_body); )*
            fn arm_handlers() {
                $( hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::s06::$slot)), $fake); )*
            }
        };
    }
    handler_fakes! {
        (0x0023_e268, OVERRIDE_0023E268, f_0023e268__generated, fake_h_0023e268),
        (0x0023_e2c0, OVERRIDE_0023E2C0, f_0023e2c0__generated, fake_h_0023e2c0),
        (0x0023_e2c8, OVERRIDE_0023E2C8, f_0023e2c8__generated, fake_h_0023e2c8),
        (0x0023_e320, OVERRIDE_0023E320, f_0023e320__generated, fake_h_0023e320),
        (0x0023_e3c0, OVERRIDE_0023E3C0, f_0023e3c0__generated, fake_h_0023e3c0),
        (0x0023_e428, OVERRIDE_0023E428, f_0023e428__generated, fake_h_0023e428),
        (0x0023_e498, OVERRIDE_0023E498, f_0023e498__generated, fake_h_0023e498),
        (0x0023_e4f0, OVERRIDE_0023E4F0, f_0023e4f0__generated, fake_h_0023e4f0),
        (0x0023_e4f8, OVERRIDE_0023E4F8, f_0023e4f8__generated, fake_h_0023e4f8),
        (0x0023_e540, OVERRIDE_0023E540, f_0023e540__generated, fake_h_0023e540),
        (0x0023_e820, OVERRIDE_0023E820, f_0023e820__generated, fake_h_0023e820),
        (0x0023_eb80, OVERRIDE_0023EB80, f_0023eb80__generated, fake_h_0023eb80),
        (0x0023_ec00, OVERRIDE_0023EC00, f_0023ec00__generated, fake_h_0023ec00),
        (0x0023_ef68, OVERRIDE_0023EF68, f_0023ef68__generated, fake_h_0023ef68),
        (0x0023_f050, OVERRIDE_0023F050, f_0023f050__generated, fake_h_0023f050),
        (0x0023_f0f8, OVERRIDE_0023F0F8, f_0023f0f8__generated, fake_h_0023f0f8),
        (0x0023_f150, OVERRIDE_0023F150, f_0023f150__generated, fake_h_0023f150),
        (0x0023_f1d8, OVERRIDE_0023F1D8, f_0023f1d8__generated, fake_h_0023f1d8),
        (0x0023_f258, OVERRIDE_0023F258, f_0023f258__generated, fake_h_0023f258),
        (0x0023_f2d8, OVERRIDE_0023F2D8, f_0023f2d8__generated, fake_h_0023f2d8),
        (0x0023_f308, OVERRIDE_0023F308, f_0023f308__generated, fake_h_0023f308),
        (0x0023_f3a0, OVERRIDE_0023F3A0, f_0023f3a0__generated, fake_h_0023f3a0),
        (0x0023_f438, OVERRIDE_0023F438, f_0023f438__generated, fake_h_0023f438),
        (0x0023_f4f8, OVERRIDE_0023F4F8, f_0023f4f8__generated, fake_h_0023f4f8),
        (0x0023_f578, OVERRIDE_0023F578, f_0023f578__generated, fake_h_0023f578),
        (0x0023_f698, OVERRIDE_0023F698, f_0023f698__generated, fake_h_0023f698),
        (0x0023_fbb8, OVERRIDE_0023FBB8, f_0023fbb8__generated, fake_h_0023fbb8),
        (0x0023_fc70, OVERRIDE_0023FC70, f_0023fc70__generated, fake_h_0023fc70),
        (0x0023_fd08, OVERRIDE_0023FD08, f_0023fd08__generated, fake_h_0023fd08),
        (0x0023_fd40, OVERRIDE_0023FD40, f_0023fd40__generated, fake_h_0023fd40),
        (0x0023_fe70, OVERRIDE_0023FE70, f_0023fe70__generated, fake_h_0023fe70),
        (0x0023_ff00, OVERRIDE_0023FF00, f_0023ff00__generated, fake_h_0023ff00),
        (0x0023_ffc0, OVERRIDE_0023FFC0, f_0023ffc0__generated, fake_h_0023ffc0),
        (0x0023_fff0, OVERRIDE_0023FFF0, f_0023fff0__generated, fake_h_0023fff0),
        (0x0024_00b0, OVERRIDE_002400B0, f_002400b0__generated, fake_h_002400b0),
        (0x0024_0130, OVERRIDE_00240130, f_00240130__generated, fake_h_00240130),
        (0x0024_02d0, OVERRIDE_002402D0, f_002402d0__generated, fake_h_002402d0),
        (0x0024_05d0, OVERRIDE_002405D0, f_002405d0__generated, fake_h_002405d0),
        (0x0024_0688, OVERRIDE_00240688, f_00240688__generated, fake_h_00240688),
        (0x0024_0768, OVERRIDE_00240768, f_00240768__generated, fake_h_00240768),
        (0x0024_0800, OVERRIDE_00240800, f_00240800__generated, fake_h_00240800),
        (0x0024_0860, OVERRIDE_00240860, f_00240860__generated, fake_h_00240860),
        (0x0024_0960, OVERRIDE_00240960, f_00240960__generated, fake_h_00240960),
        (0x0024_09c8, OVERRIDE_002409C8, f_002409c8__generated, fake_h_002409c8),
        (0x0024_0ab0, OVERRIDE_00240AB0, f_00240ab0__generated, fake_h_00240ab0),
        (0x0024_0b88, OVERRIDE_00240B88, f_00240b88__generated, fake_h_00240b88),
        (0x0024_0c30, OVERRIDE_00240C30, f_00240c30__generated, fake_h_00240c30),
        (0x0024_0c90, OVERRIDE_00240C90, f_00240c90__generated, fake_h_00240c90),
        (0x0024_0cc0, OVERRIDE_00240CC0, f_00240cc0__generated, fake_h_00240cc0),
        (0x0024_0d90, OVERRIDE_00240D90, f_00240d90__generated, fake_h_00240d90),
        (0x0024_0eb0, OVERRIDE_00240EB0, f_00240eb0__generated, fake_h_00240eb0),
        (0x0024_0ee0, OVERRIDE_00240EE0, f_00240ee0__generated, fake_h_00240ee0),
        (0x0024_0f10, OVERRIDE_00240F10, f_00240f10__generated, fake_h_00240f10),
        (0x0024_0f30, OVERRIDE_00240F30, f_00240f30__generated, fake_h_00240f30),
    }

    /// The fakes of the callees of this list, hooked once.
    fn arm_n(c: &mut Cpu) {
        macro_rules! hooks {
            ($(($slot:path, $fake:ident)),* $(,)?) => {$(
                hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);
            )*};
        }
        hooks! {
            (ssx3_ee::s01::OVERRIDE_00152BA8, fake_be_profile_size),
            (ssx3_ee::s01::OVERRIDE_00147170, fake_be_player_name),
            (ssx3_ee::s08::OVERRIDE_002C2508, fake_ustr_copy),
            (ssx3_ee::s10::OVERRIDE_00317670, fake_hash),
            (ssx3_ee::s06::OVERRIDE_00241400, fake_next_slot),
            (ssx3_ee::s06::OVERRIDE_00241540, fake_prev_slot),
            (ssx3_ee::s06::OVERRIDE_002420C8, fake_read_dir_info),
            (ssx3_ee::s06::OVERRIDE_0023CC78, fake_format_save_desc),
        }
        arm_handlers();
        c.bus.write32(GATE, MAGIC);
    }

    /// As `map_z`, with the faked answers sign-extended as a real `lw` leaves them (the old
    /// bodies compare whole registers).
    fn map_n(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let mut r = *r;
        r[5] = 0;
        r[6] = 0;
        let t = r[0] as u32;
        let wide = |v: u32| v as i32 as i64 as u64;
        let forced = if t == READ_CARD_STATUS {
            Some(wide(c.bus.read32(ANS + 4 * K_STATUS)))
        } else if (NOWHERE..NOWHERE + 0x400).contains(&t) {
            Some(wide(c.bus.read32(ANS + 4 * ((t - NOWHERE) / 0x10))))
        } else {
            None
        };
        match forced {
            Some(v) => Map::AsWith(r, v),
            None => match fakes::kernel_map(c, &r) {
                Map::Keep => Map::As(r),
                m => m,
            },
        }
    }

    /// The card slots and callbacks of this list, the locale chain, the jump table and the
    /// answers of the new targets.
    fn world_n(c: &mut Cpu, r: &mut Rng) {
        for (index, k) in [
            (card_5::SET_DATA_SIZE, K_N_SET_DATA),
            (card_5::IS_FORMATTED, K_N_FORMATTED),
            (card_5::IS_ENCODING_CORRECT, K_N_ENCODING),
            (card_5::IS_DAMAGED, K_N_DAMAGED),
            (card_5::IS_WRONG_DEVICE, K_N_WRONG),
            (card_5::IS_INVALID, K_N_INVALID),
            (card_5::HAS_FILE, K_N_HAS_FILE),
            (card_5::FILE_STATUS_A, K_N_FILE_A),
            (card_5::FILE_STATUS_B, K_N_FILE_B),
            (card_5::CARD_CHANGED, K_N_CARD_CHANGED),
            (card_5::CLEAR_CARD_CHANGED, K_N_CLEAR_CHANGED),
            (card_5::DEVICE_PRESENT, K_N_PRESENT),
            (card_5::START_CHECK, K_N_START_CHECK),
            (card_5::SET_TITLE, K_N_SET_TITLE),
            (card_5::FILE_COUNT, K_N_COUNT),
            (card_5::DELETE_FILE, K_N_DELETE_FILE),
            (card_5::SAVE_STATE, K_N_SAVE_STATE),
            (card_5::SLOT_70, K_N_SLOT70),
        ] {
            slot(c, r, CARD_VT, index, k);
        }
        for (off, k) in [
            (mgr_5::CB_PROGRESS, K_N_CB_04),
            (mgr_5::CB_SAVE_DONE, K_N_CB_08),
            (mgr_5::CB_SAVE_PRESSED, K_N_CB_64),
            (mgr_5::CB_OVERWRITE, K_N_CB_70),
            (mgr_5::CB_DEVICE_SELECTED, K_N_CB_74),
            (mgr_5::CB_LOAD_PRESSED, K_N_CB_78),
            (mgr_5::CB_NEXT_DEVICE, K_N_CB_7C),
            (mgr_5::CB_PREV_DEVICE, K_N_CB_80),
        ] {
            put32(c, THIS + off, target(k));
        }
        put32(c, SSX_APP, APP);
        put32(c, APP + APP_LOCALE, LOC);
        put32(c, LOC + LOCALE_VT, LOC_VT);
        slot(c, r, LOC_VT, LOCALE_GET_STRING, K_N_LOCALE);
        for k in K_N_SET_DATA..=K_N_LOCALE {
            let v = pick(r, &[0, 1, 0x7000_0001]);
            put32(c, ANS + 4 * k, v);
        }
        let count = pick(r, &[0, 1, 2, 3, 5, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff]);
        put32(c, ANS + 4 * K_N_COUNT, count);
        let state = pick(r, &[1, 1, 0, 2, 0x7000_0001]);
        put32(c, ANS + 4 * K_N_SAVE_STATE, state);
        let present = pick(r, &[0, 1, 1]);
        put32(c, ANS + 4 * K_N_PRESENT, present);
        for (i, b) in JUMP_BLOCKS.iter().enumerate() {
            put32(c, JUMP_TABLE + 4 * i as u32, *b);
        }
    }

    /// Boundary run of this list: `run_z` with the extra fakes and fixture.
    fn run_n(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4d43_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                arm_extra(c);
                arm_z(c);
                arm_n(c);
                world(c, &mut r);
                world_more(c, &mut r);
                world_more3(c, &mut r);
                world_z(c, &mut r);
                world_n(c, &mut r);
                fix(c, &mut r);
            },
            map_n,
            &[],
        );
    }

    macro_rules! list5_test {
        ($(#[$doc:meta])* $name:ident, $addr:literal, $gen:ident, $adapter:ident $(, $fix:expr)?) => {
            $(#[$doc])*
            #[test]
            fn $name() {
                run_n(
                    $adapter,
                    $addr,
                    SEEDS,
                    &|_c, _r| {
                        $( ($fix)(_c, _r); )?
                    },
                );
            }
        };
    }

    /// The file types 0, 1, others (replay, profile, settings sizes), also negative.
    fn begin_fix(c: &mut Cpu, r: &mut Rng) {
        let mode = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
        let last_file = r.next_u32();
        args(c, &[THIS, mode, last_file]);
    }

    list5_test!(
        /// The three file types: the request name, the card sized (0x80000, the profile size, the
        /// system size), the load flags (`+0xfc` -1, `+0xbc` 0).
        begin_load_boundary,
        0x0023_c8f0,
        f_0023c8f0__generated,
        a_begin_load,
        begin_fix
    );
    list5_test!(
        /// As the load, with the save flags (`+0xfc` the argument, `+0xbc` 1).
        begin_save_boundary,
        0x0023_cae8,
        f_0023cae8__generated,
        a_begin_save,
        begin_fix
    );

    /// The size passed to the card's slot `0x98` and remembered; the card's answer returned.
    #[test]
    fn set_data_size_boundary() {
        store_v0!(t, a_set_data_size);
        run_n(t, 0x0023_caa0, SEEDS, &|c, r| {
            let size = r.next_u32();
            args(c, &[THIS, size]);
        });
    }

    /// The same through the wrapper.
    #[test]
    fn set_data_size_wrapper_boundary() {
        store_v0!(t, a_set_data_size_wrapper);
        run_n(t, 0x0023_cc58, SEEDS, &|c, r| {
            let size = r.next_u32();
            args(c, &[THIS, size]);
        });
    }

    list5_test!(
        /// The modes 0 and 1 (type tag and formatted line), 2 (the localised game options), 3 and
        /// the negative ones (nothing).
        format_save_desc_boundary,
        0x0023_cc78,
        f_0023cc78__generated,
        a_format_save_desc,
        |c: &mut Cpu, r: &mut Rng| {
            let mode = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
            put32(c, THIS + mgr_5::SAVE_MODE, mode);
            let n = pick(r, &[0, 1, 7, 0xffff_ffff]);
            args(c, &[THIS, n, DST]);
        }
    );
    list5_test!(
        /// The replay (the locale's file name, two formats), the profile (the player's name) and
        /// the other types (the game options through `UStr_Copy`).
        build_save_title_boundary,
        0x0023_cdb0,
        f_0023cdb0__generated,
        a_build_save_title,
        |c: &mut Cpu, r: &mut Rng| {
            let mode = pick(r, &[0, 1, 2, 5, 0xffff_ffff]);
            put32(c, THIS + mgr_5::SAVE_MODE, mode);
            let n = pick(r, &[0, 1, 7]);
            args(c, &[THIS, n]);
        }
    );
    list5_test!(
        /// The format pending (idle: cleared and on; busy: out); the slot count asked once; the
        /// card busy or idle (mode 0 and state 3 unless in 0x31..0x34, 0x36); the handlers of
        /// states 0x31, 0x33, 0x36.
        update_mode1_boundary,
        0x0023_d660,
        f_0023d660__generated,
        a_update_mode1,
        |c: &mut Cpu, r: &mut Rng| {
            let pending = pick(r, &[0, 0, 1, 0x100]);
            put32(c, THIS + mgr_more::FORMAT_PENDING, pending);
            let slots = pick(r, &[0xffff_ffff, 0xffff_ffff, 0, 1, 3]);
            put32(c, THIS + mgr_4::NUM_SLOTS, slots);
            let state = pick(r, &[0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 2, 0, 0x37]);
            put32(c, THIS + mgr::STATE, state);
        }
    );

    /// A state for `update_states`: any of the states of the switch half the time, else one that
    /// the code before it tests.
    fn pick_state(r: &mut Rng) -> u32 {
        if r.next_u32() % 2 == 0 {
            2 + r.next_u32() % 0x37
        } else {
            pick(
                r,
                &[
                    1,
                    7,
                    7,
                    0x1d,
                    0x1d,
                    0x14,
                    0x24,
                    0x25,
                    0x1c,
                    0xc,
                    4,
                    0x16,
                    0x17,
                    0x18,
                    9,
                    0xa,
                    0x31,
                    0x36,
                    0,
                    0x39,
                    0xffff_ffff,
                ],
            )
        }
    }

    /// The fixture of `update_states`: the state, the devices, the check counters and the
    /// selection.
    fn states_fix(c: &mut Cpu, r: &mut Rng) {
        let state = pick_state(r);
        put32(c, THIS + mgr::STATE, state);
        let selected = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
        put32(c, THIS + mgr::SLOT, selected);
        let last = pick(r, &[0xffff_ffff, 0, 1, 2, 3, selected, selected]);
        put32(c, THIS + mgr_5::LAST_CHECK, last);
        for slot in 0..4 {
            let plugged = pick(r, &[0, 1, 1]);
            put32(
                c,
                THIS + slot * dev_rec::SIZE + dev_rec::PLUGGED_IN,
                plugged,
            );
        }
        let checking = pick(r, &[0, 0, 1]);
        put32(c, THIS + mgr_5::CHECK_CARD, checking);
        let ticks = pick(r, &[5, 1, 0, 2, 0xffff_fffd]);
        put32(c, THIS + mgr_5::CHECK_TICKS, ticks);
        let slots = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 3]);
        put32(c, THIS + mgr_4::NUM_SLOTS, slots);
        let cursor = r.next_u32();
        put32(c, THIS + mgr_4::FILE_CURSOR, cursor);
        let ops = pick(r, &[0, 1]);
        put32(c, THIS + mgr_5::SAVE, ops);
        let ops = pick(r, &[0, 1]);
        put32(c, THIS + mgr_5::DELETE, ops);
        args(c, &[THIS]);
    }

    /// The whole state machine step, the states of the switch and those before it.
    #[test]
    fn update_states_boundary() {
        run_n(a_update_states, 0x0023_d7d8, 600, &states_fix);
    }

    list5_test!(
        /// Busy (nothing); idle: state 0x32.
        state31_boundary,
        0x0023_e268,
        f_0023e268__generated,
        a_state31
    );
    list5_test!(
        /// Nothing.
        state32_boundary,
        0x0023_e2c0,
        f_0023e2c0__generated,
        a_state32
    );
    list5_test!(
        /// Nothing (`State34`, the body of `State32`).
        state34_boundary,
        0x0023_e4f0,
        f_0023e4f0__generated,
        a_state32
    );

    /// Available card: formatted, sound and right (state 6 with the flag, nothing without); one of
    /// them failing: state 0x1d or 7 by the save flag; no card: invalid, damaged, wrong device
    /// (5), already in state 4 (nothing), else 4.
    #[test]
    fn classify_card_state_boundary() {
        store_v0!(t, a_classify_card_state);
        run_n(t, 0x0023_e8a0, 400, &|c, r| {
            let flag = pick(r, &[0, 1, 5, 0xffff_ffff]);
            let state = pick(r, &[4, 4, 2, 0]);
            put32(c, THIS + mgr::STATE, state);
            args(c, &[THIS, flag]);
        });
    }

    list5_test!(
        /// The file there (state 0xe), not there and the second predicate clear (0xf) or set
        /// (0xe).
        state0d_boundary,
        0x0023_f308,
        f_0023f308__generated,
        a_state0d
    );
    list5_test!(
        /// The card finished (end the progress); the save state not 1 (end it if finished
        /// again); done below the total (the progress callback with the rest, then end on 0);
        /// done at the total (state 0x12 and the save-done callback).
        state11_save_boundary,
        0x0023_f578,
        f_0023f578__generated,
        a_state11_save,
        |c: &mut Cpu, r: &mut Rng| {
            let done = pick(r, &[0, 1, 5, 100, 0xffff_fffd, 7]);
            put32(c, THIS + mgr_more::PROGRESS_DONE, done);
            let total = pick(r, &[0, 1, 5, 100, 0xffff_fffd, 7, 0x7fff_ffff]);
            put32(c, THIS + mgr_more::PROGRESS_TOTAL, total);
        }
    );

    /// The slot stored.
    #[test]
    fn set_slot_boundary() {
        run_n(a_set_slot, 0x0023_fb18, SEEDS, &|c, r| {
            let slot = r.next_u32();
            args(c, &[THIS, slot]);
        });
    }

    list5_test!(
        /// Busy; no card (state 4, unless the check flag is set); done (end with 0); retry
        /// (operation done); delete pressed (the card's slot `0x70`, state 0x19) or not (the
        /// overwrite callback, state 0xd).
        state16_boundary,
        0x0023_fd40,
        f_0023fd40__generated,
        a_state16
    );
    list5_test!(
        /// Busy; no card (4); load pressed (0x1f); done (0x1d); neither.
        state1e_boundary,
        0x0023_fff0,
        f_0023fff0__generated,
        a_state1e
    );
    list5_test!(
        /// Busy; no card (4); finished (0x14); overwrite (0xd); done (1); none.
        state09_boundary,
        0x0024_09c8,
        f_002409c8__generated,
        a_state09
    );
    list5_test!(
        /// Busy; no card (4); delete pressed (0x2c); done (6); else the card's slot `0x28` with
        /// the selected slot.
        state2b_boundary,
        0x0024_0cc0,
        f_00240cc0__generated,
        a_state2b
    );
    list5_test!(
        /// Busy; the wait not up; finished (0x2d); no files left (0x2e); a file to delete (the
        /// card's slot `0x50`) or not; the index stepped on.
        state2c_delete_boundary,
        0x0024_0d90,
        f_00240d90__generated,
        a_state2c_delete,
        |c: &mut Cpu, r: &mut Rng| {
            let index = pick(r, &[0, 1, 2, 5, 0xffff_ffff, 0x7fff_ffff, 0x8000_0000]);
            put32(c, THIS + mgr_5::DELETE_INDEX, index);
            let wait = pick(r, &[1, 0, 0xffff_ffff, 2, 5, 0x8000_0000]);
            put32(c, THIS + mgr::WAIT, wait);
        }
    );

    // --- List 6. -------------------------------------------------------------------------------

    gated!(
        fake_reset,
        RESET,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_poll,
        POLL_CARD_STATUS,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_no_card,
        SET_STATE_NO_CARD,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_cur_dir,
        READ_CURRENT_DIR_INFO,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_finish_load,
        FINISH_LOAD,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_ustr_len,
        USTR_LENGTH,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_set_1e,
        CARD_SET_STATE_1E,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_clamp,
        CLAMP_FILE_INDEX,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    /// The fakes of the callees of this list, hooked once.
    fn arm_q(c: &mut Cpu) {
        hook(0x0023_fb58, fake_reset);
        hook(0x0024_10d0, fake_clamp);
        macro_rules! hooks {
            ($(($slot:path, $fake:ident)),* $(,)?) => {$(
                hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);
            )*};
        }
        hooks! {
            (ssx3_ee::s06::OVERRIDE_00241CD8, fake_poll),
            (ssx3_ee::s06::OVERRIDE_0023EB50, fake_no_card),
            (ssx3_ee::s06::OVERRIDE_00241FB0, fake_cur_dir),
            (ssx3_ee::s06::OVERRIDE_00241240, fake_finish_load),
            (ssx3_ee::s06::OVERRIDE_0023CA70, fake_set_1e),
            (ssx3_ee::s08::OVERRIDE_002C24D0, fake_ustr_len),
        }
        c.bus.write32(GATE, MAGIC);
    }

    /// More targets (the answers of 64 and up are in `ANS2`).
    const K_Q_WRITE_NAME: u32 = 64;
    const K_Q_WRITE_SLOT: u32 = 65;
    const K_Q_MAX_FILES: u32 = 66;
    const K_Q_A0: u32 = 67;
    const K_Q_B8: u32 = 68;
    const K_Q_C8: u32 = 69;
    const K_Q_LOADED: u32 = 70;
    const K_Q_V31: u32 = 71;
    const K_Q_V40: u32 = 72;
    const K_Q_CB1C: u32 = 73;
    const K_Q_CB20: u32 = 74;
    const K_Q_V48: u32 = 75;
    const K_Q_V50: u32 = 76;
    const K_Q_V60: u32 = 77;
    const K_Q_V56: u32 = 78;
    const K_Q_V57: u32 = 79;
    const K_Q_GETNAME: u32 = 80;
    /// The answer of `UStr_Length`.
    const LEN_ANS: u32 = DATA + 0x6ff8;
    /// The answer of `PollCardStatus`.
    const POLL_ANS: u32 = DATA + 0x6ff4;
    const ANS2: u32 = DATA + 0x6800;
    /// The answer of `ClampFileIndex`, the call counter and the answer mask of the has-file
    /// predicate (bit `call index % 32`).
    const CLAMP_ANS: u32 = DATA + 0x6ff0;
    const HAS_COUNT: u32 = DATA + 0x6030;
    const HAS_MASK: u32 = DATA + 0x6034;

    /// As `map_n`, with 128 targets, the answer of `ClampFileIndex`, and the has-file predicate
    /// answering from the mask by call index.
    fn map_q(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let mut r = *r;
        r[5] = 0;
        r[6] = 0;
        let t = r[0] as u32;
        let wide = |v: u32| v as i32 as i64 as u64;
        let forced = if t == READ_CARD_STATUS {
            Some(wide(c.bus.read32(ANS + 4 * K_STATUS)))
        } else if t == CLAMP_FILE_INDEX {
            Some(wide(c.bus.read32(CLAMP_ANS)))
        } else if t == POLL_CARD_STATUS {
            Some(wide(c.bus.read32(POLL_ANS)))
        } else if t == USTR_LENGTH {
            Some(wide(c.bus.read32(LEN_ANS)))
        } else if t == target(K_HAS_CARD) {
            let n = c.bus.read32(HAS_COUNT);
            c.bus.write32(HAS_COUNT, n + 1);
            Some(((c.bus.read32(HAS_MASK) >> (n % 32)) & 1) as u64)
        } else if (NOWHERE..NOWHERE + 0x800).contains(&t) {
            let k = (t - NOWHERE) / 0x10;
            let at = if k < 64 {
                ANS + 4 * k
            } else {
                ANS2 + 4 * (k - 64)
            };
            Some(wide(c.bus.read32(at)))
        } else {
            None
        };
        match forced {
            Some(v) => Map::AsWith(r, v),
            None => match fakes::kernel_map(c, &r) {
                Map::Keep => Map::As(r),
                m => m,
            },
        }
    }

    /// The card slots of this list and the answers of the new targets.
    fn world_q(c: &mut Cpu, r: &mut Rng) {
        for (index, k) in [
            (card_6::WRITE_BY_NAME, K_Q_WRITE_NAME),
            (card_6::WRITE_BY_SLOT, K_Q_WRITE_SLOT),
            (card_6::MAX_FILES, K_Q_MAX_FILES),
            (card_7::QUERY_A0, K_Q_A0),
            (card_7::QUERY_B8, K_Q_B8),
            (card_7::QUERY_C8, K_Q_C8),
            (load_cb::CARD_LOADED, K_Q_LOADED),
            (load_cb::CARD_V31, K_Q_V31),
            (load_cb::CARD_V40, K_Q_V40),
            (card_8::SLOT_V48, K_Q_V48),
            (card_8::SLOT_V50, K_Q_V50),
            (card_8::SLOT_V60, K_Q_V60),
            (card_8::SLOT_V56, K_Q_V56),
            (card_8::SLOT_V57, K_Q_V57),
            (card_8::GET_DEVICE_NAME, K_Q_GETNAME),
        ] {
            slot(c, r, CARD_VT, index, k);
        }
        put32(c, THIS + load_cb::CB_MORE, target(K_Q_CB1C));
        put32(c, THIS + load_cb::CB_COMPLETE, target(K_Q_CB20));
        let poll = pick(r, &[0, 1, 1]);
        put32(c, POLL_ANS, poll);
        let len = pick(r, &[0, 5]);
        put32(c, LEN_ANS, len);
        for k in 0..0x40 {
            let v = pick(r, &[0, 1, 0x7000_0001]);
            put32(c, ANS2 + 4 * k, v);
        }
        let counts = [0, 1, 3, 5, 0xffff_ffff, 0x7fff_ffff, 0x8000_0000, 2];
        let max = pick(r, &counts);
        put32(c, ANS2 + 4 * (K_Q_MAX_FILES - 64), max);
        let clamp = pick(r, &counts);
        put32(c, CLAMP_ANS, clamp);
        put32(c, HAS_COUNT, 0);
        let mask = r.next_u32() | 1 << (r.next_u32() % 32);
        put32(c, HAS_MASK, mask);
        put32(c, THIS + mgr_5::MAX_FILES, pick(r, &counts));
        put32(c, THIS + mgr_6::WRAP, pick(r, &[0, 1, 1, 2, 0x100]));
        args(c, &[THIS]);
    }

    /// Boundary run of this list: `run_n` with the extra fakes, map and fixture.
    fn run_q(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4d43_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                arm_extra(c);
                arm_z(c);
                arm_n(c);
                arm_q(c);
                world(c, &mut r);
                world_more(c, &mut r);
                world_more3(c, &mut r);
                world_z(c, &mut r);
                world_n(c, &mut r);
                world_q(c, &mut r);
                fix(c, &mut r);
            },
            map_q,
            &[],
        );
    }

    macro_rules! list6_test {
        ($(#[$doc:meta])* $name:ident, $addr:literal, $gen:ident, $adapter:ident $(, $fix:expr)?) => {
            $(#[$doc])*
            #[test]
            fn $name() {
                run_q(
                    $adapter,
                    $addr,
                    SEEDS,
                    &|_c, _r| {
                        $( ($fix)(_c, _r); )?
                    },
                );
            }
        };
    }

    list6_test!(
        /// The reset.
        state2f_boundary,
        0x0024_0f10,
        f_00240f10__generated,
        a_state2f
    );
    list6_test!(
        /// The card's slot `0x120` with the three arguments; the third kept.
        write_save_by_name_boundary,
        0x0024_0fb0,
        f_00240fb0__generated,
        a_write_save_by_name,
        |c: &mut Cpu, r: &mut Rng| {
            let (a, b, d) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[THIS, a, b, d]);
        }
    );
    list6_test!(
        /// The card's slot `0x130` with the three arguments; the third kept.
        write_save_by_slot_boundary,
        0x0024_1050,
        f_00241050__generated,
        a_write_save_by_slot,
        |c: &mut Cpu, r: &mut Rng| {
            let (a, b, d) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[THIS, a, b, d]);
        }
    );

    /// The own count smaller (returned) or not (the card asked again), also negative.
    #[test]
    fn clamp_file_index_boundary() {
        store_v0!(t, a_clamp_file_index);
        run_q(t, 0x0024_10d0, 400, &|_c, _r| {});
    }

    list6_test!(
        /// The cursor above 0 (stepped down); 0 or negative with the list wrapping (the clamped
        /// count minus one) or not (nothing).
        prev_file_boundary,
        0x0024_1678,
        f_00241678__generated,
        a_prev_file,
        |c: &mut Cpu, r: &mut Rng| {
            let cursor = pick(r, &[0, 1, 5, 0xffff_ffff, 0x8000_0000, 7, 0x7fff_ffff]);
            put32(c, THIS + mgr_4::FILE_CURSOR, cursor);
        }
    );
    list6_test!(
        /// The cursor below the last file (stepped up); at or past it with the list wrapping
        /// (0) or not (nothing).
        next_file_boundary,
        0x0024_16c0,
        f_002416c0__generated,
        a_next_file,
        |c: &mut Cpu, r: &mut Rng| {
            let cursor = pick(r, &[0, 1, 2, 4, 0xffff_ffff, 0x8000_0000, 7, 0x7fff_ffff]);
            put32(c, THIS + mgr_4::FILE_CURSOR, cursor);
        }
    );

    /// A slot step's state: the slot count (-1 returns at once), the slot in and a little
    /// around the range, the wrap flag and the answers of the has-file predicate.
    fn slot_step_fix(c: &mut Cpu, r: &mut Rng) {
        let n = pick(r, &[0xffff_ffff, 1, 2, 3, 5, 3, 2]);
        put32(c, THIS + mgr_4::NUM_SLOTS, n);
        let slot = pick(
            r,
            &[
                0,
                1,
                2,
                n.wrapping_sub(1),
                n,
                0xffff_ffff,
                4,
                n.wrapping_sub(2),
            ],
        );
        put32(c, THIS + mgr::SLOT, slot);
    }

    list6_test!(
        /// No slots (nothing); stepping up to a slot with a file, wrapping past the end, the
        /// walk ending on the current slot or at the end of a list that does not wrap (the
        /// fallbacks: the last slot's file, the current slot's file, slot 0); a changed slot is
        /// set and refreshed.
        next_slot_boundary,
        0x0024_1400,
        f_00241400__generated,
        a_next_slot,
        slot_step_fix
    );
    list6_test!(
        /// As `NextSlot`, stepping down (wrapping to the last slot).
        prev_slot_boundary,
        0x0024_1540,
        f_00241540__generated,
        a_prev_slot,
        slot_step_fix
    );

    list6_test!(
        /// The device record of slots 0..3: unplugged, a presence word missing (nothing); else
        /// the unit and format texts and the formatted free space.
        format_slot_free_space_boundary,
        0x0024_1928,
        f_00241928__generated,
        a_format_slot_free_space,
        |c: &mut Cpu, r: &mut Rng| {
            let slot = pick(r, &[0, 1, 2, 3]);
            let dev = THIS + slot * dev_rec::SIZE;
            for off in [
                dev_rec::PLUGGED_IN,
                dev_rec::PRESENT_A,
                dev_rec::PRESENT_B,
                dev_rec::PRESENT_C,
            ] {
                let v = pick(r, &[1, 1, 1, 0, 0x100]);
                put32(c, dev + off, v);
            }
            let free = r.next_u32();
            put32(c, dev + dev_rec::FREE_SPACE, free);
            args(c, &[THIS, slot, DST]);
        }
    );
    list6_test!(
        /// The directory info of the requested slot.
        read_current_dir_info_boundary,
        0x0024_1fb0,
        f_00241fb0__generated,
        a_read_current_dir_info
    );

    /// The idle checks' fixture: the flags, the status words (before and after the poll), the
    /// poll's answer and the card's predicates (mostly a formatted, right card).
    fn idle_fix(c: &mut Cpu, r: &mut Rng) {
        for off in [
            mgr::OPERATION,
            mgr::FLAG_C0,
            mgr::FLAG_C8,
            mgr_7::FLAG_120,
            mgr_7::FLAG_124,
            mgr_7::FLAG_128,
        ] {
            let v = pick(r, &[0, 1, 1, 0x100]);
            put32(c, THIS + off, v);
        }
        let status = pick(
            r,
            &[0, 1, 2, 4, 8, 9, 0x10, 0x11, 5, 0x18, 0x14, 0x8000_0000],
        );
        put32(c, THIS + mgr::STATUS, status);
        let wait = pick(r, &[0, 1, 2, 0xffff_ffff, 5, 0x8000_0000]);
        put32(c, THIS + mgr::WAIT, wait);
        for (k, set) in [
            (K_N_FORMATTED, &[1u32, 1, 1, 0][..]),
            (K_N_ENCODING, &[1, 1, 1, 0][..]),
            (K_N_DAMAGED, &[0, 0, 0, 1][..]),
            (K_N_WRONG, &[0, 0, 0, 1][..]),
            (K_N_COUNT, &[0, 0, 1, 2][..]),
            (K_Q248, &[0, 0, 1][..]),
            (K_BUSY, &[0, 0, 0, 1][..]),
        ] {
            let v = pick(r, set);
            put32(c, ANS + 4 * k, v);
        }
        for (k, set) in [
            (K_Q_A0, &[0u32, 1, 5, 0xffff_ffff][..]),
            (K_Q_B8, &[0, 1, 5, 0xffff_ffff][..]),
            (K_Q_C8, &[0, 1, 1][..]),
        ] {
            let v = pick(r, set);
            put32(c, ANS2 + 4 * (k - 64), v);
        }
        args(c, &[THIS]);
    }

    list6_test!(
        /// Busy; the quit flags (operation, `+0xc0`, the load-pressed callback); the card changed
        /// and quitting (state 0x38); the poll true with each status bit (no card, state 5, 0x27,
        /// the scan callback); not quitting: slot state, 0x31; the tail by operation and ready.
        state03_check_boundary,
        0x0023_e540,
        f_0023e540__generated,
        a_state03_check,
        idle_fix
    );
    list6_test!(
        /// The wait running; busy; the changed card (0x38, ready: 6); with an operation: status
        /// bits (0x14, ready and `0x68`, `0xa0` against `0xb8`, `0xc8`: 0x15; no card; 7); without:
        /// the flags, status 8 (no card, or 0x1d), 1 (0x24, 5), else 0x1d.
        state06_check_boundary,
        0x0023_ec00,
        f_0023ec00__generated,
        a_state06_check,
        |c: &mut Cpu, r: &mut Rng| {
            idle_fix(c, r);
            let wait = pick(r, &[0, 0, 1, 0xffff_ffff, 0x8000_0000]);
            put32(c, THIS + mgr::WAIT, wait);
        }
    );
    list6_test!(
        /// The wait counted down and the progress fraction (the card's loaded bytes over the
        /// size); finished (0x24 then the callback); loading: more wanted (nothing, or finish),
        /// the size reached and the complete callback (finish after the card's slot `0x140`, or
        /// state 0x21); not loading: finished late (callback, then 0x24).
        state20_load_boundary,
        0x0024_0130,
        f_00240130__generated,
        a_state20_load,
        |c: &mut Cpu, r: &mut Rng| {
            let total = pick(r, &[0, 1, 100, 0xffff_fff0, 0x7fff_ffff]);
            put32(c, THIS + mgr_more::PROGRESS_TOTAL, total);
            let done = pick(r, &[0, 5, 99, 100, 0xffff_ffff, 0x7fff_fff0]);
            put32(c, THIS + mgr::DEST, done);
            for (k, set) in [
                (K_Q_LOADED, &[0u32, 10, 100, 0x7fff_ffff, 0xffff_ffff][..]),
                (K_Q_V31, &[1, 1, 0, 2][..]),
                (K_Q_CB1C, &[0, 1][..]),
                (K_Q_CB20, &[0, 1][..]),
            ] {
                let v = pick(r, set);
                put32(c, ANS2 + 4 * (k - 64), v);
            }
            let finished = pick(r, &[0, 0, 1]);
            put32(c, ANS + 4 * K_Q248, finished);
        }
    );

    /// Answers of the card predicates of the slot-wise checks (from small sets).
    fn card_answers_fix(c: &mut Cpu, r: &mut Rng) {
        for k in [K_Q_V48, K_Q_V50, K_Q_V60, K_Q_V56, K_Q_V57] {
            let v = pick(r, &[0, 0, 1, 0x7000_0001]);
            put32(c, ANS2 + 4 * (k - 64), v);
        }
        for (k, set) in [
            (K_N_FORMATTED, &[1u32, 1, 1, 0][..]),
            (K_N_ENCODING, &[1, 1, 1, 0][..]),
            (K_N_DAMAGED, &[0, 0, 0, 1][..]),
            (K_N_WRONG, &[0, 0, 0, 1][..]),
            (K_N_INVALID, &[0, 1, 2, 3][..]),
            (K_N_COUNT, &[0, 0, 1, 2][..]),
            (K_Q1A8, &[0, 1, 2, 3][..]),
        ] {
            let v = pick(r, set);
            put32(c, ANS + 4 * k, v);
        }
        for k in [K_Q_A0, K_Q_B8] {
            let v = pick(r, &[0, 1, 5, 0xffff_ffff, 0x8000_0000]);
            put32(c, ANS2 + 4 * (k - 64), v);
        }
    }

    list6_test!(
        /// Every state of the jump table and beyond (the checking, no card, formatting, saving,
        /// loading and deleting texts, and the states with none); the locale text with the slot
        /// name.
        get_status_text_boundary,
        0x0024_1e18,
        f_00241e18__generated,
        a_get_status_text,
        |c: &mut Cpu, r: &mut Rng| {
            let state = if r.next_u32() % 3 == 0 {
                pick(r, &[0x37, 0x38, 0x39, 0xffff_ffff])
            } else {
                r.next_u32() % 0x37
            };
            put32(c, THIS + mgr::STATE, state);
            // The compiled switch's jump table (`.rodata` 0x47c440), zero in the test machine.
            const TABLE: [u32; 0x38] = [
                0x241e80, 0x241f90, 0x241e80, 0x241e80, 0x241e90, 0x241f90, 0x241e80, 0x241e80,
                0x241f90, 0x241f90, 0x241eec, 0x241eec, 0x241f90, 0x241e80, 0x241f90, 0x241efc,
                0x241efc, 0x241efc, 0x241efc, 0x241f90, 0x241f90, 0x241f90, 0x241f90, 0x241f90,
                0x241f90, 0x241f54, 0x241f54, 0x241f90, 0x241f90, 0x241e80, 0x241f90, 0x241f0c,
                0x241f0c, 0x241f0c, 0x241f0c, 0x241f90, 0x241f90, 0x241f90, 0x241f90, 0x241eec,
                0x241eec, 0x241f90, 0x241f90, 0x241f90, 0x241f54, 0x241f90, 0x241f90, 0x241f90,
                0x241f90, 0x241e80, 0x241e80, 0x241e80, 0x241e80, 0x241e80, 0x241e80, 0x241f90,
            ];
            for (i, w) in TABLE.iter().enumerate() {
                put32(c, 0x0047_c440 + 4 * i as u32, *w);
            }
            let n = r.next_u32();
            args(c, &[THIS, DST, n]);
        }
    );

    list6_test!(
        /// No card in the slot; the predicates `0x180`, `0x190`, `0x1e0` (the same text); not
        /// formatted; the name predicate `0x1c8` clear (nothing); the name empty (the no-name
        /// text) or not (copied).
        get_card_error_text_boundary,
        0x0024_1710,
        f_00241710__generated,
        a_get_card_error_text,
        |c: &mut Cpu, r: &mut Rng| {
            card_answers_fix(c, r);
            let idx = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            args(c, &[THIS, idx, DST]);
        }
    );

    /// The status word: the slot being checked is the selected one or not; the predicates.
    #[test]
    fn read_card_status_boundary() {
        store_v0!(t, a_read_card_status);
        run_q(t, 0x0024_1b20, 600, &|c, r| {
            card_answers_fix(c, r);
            let slot = pick(r, &[0, 1, 2]);
            put32(c, THIS + mgr::SLOT, slot);
            let cur = if r.next_u32() % 4 == 0 {
                r.next_u32()
            } else {
                slot
            };
            put32(c, THIS + mgr_more::REQUESTED_SLOT, cur);
        });
    }

    list6_test!(
        /// Each flag clearing the record (`+0x344`, `+0x348`, `+0x34c`); a usable one: the free
        /// space of the checked slot (when `i` is it), the name.
        read_dir_info_boundary,
        0x0024_20c8,
        f_002420c8__generated,
        a_read_dir_info,
        |c: &mut Cpu, r: &mut Rng| {
            card_answers_fix(c, r);
            // Mostly usable.
            let v = pick(r, &[1, 1, 1, 0]);
            put32(c, ANS2 + 4 * (K_Q_V56 - 64), v);
            let v = pick(r, &[1, 1, 1, 0]);
            put32(c, ANS2 + 4 * (K_Q_V57 - 64), v);
            let v = pick(r, &[0, 0, 0, 1]);
            put32(c, ANS2 + 4 * (K_Q_V48 - 64), v);
            put32(c, ANS2 + 4 * (K_Q_V50 - 64), 0);
            put32(c, ANS2 + 4 * (K_Q_V60 - 64), 0);
            let i = pick(r, &[0, 1, 2, 3]);
            let cur = if r.next_u32() % 3 == 0 {
                pick(r, &[0, 1, 2, 3])
            } else {
                i
            };
            put32(c, THIS + mgr_more::REQUESTED_SLOT, cur);
            args(c, &[THIS, i]);
        }
    );

    // --- List 7. ----------------------------------------------------------------------------

    /// The constructor: the world is junk over the whole object (and the card in `+0x434` as the
    /// real `SetMode` needs it); the flash step word and the save-in-progress word are junk too.
    /// One path (no branches); the three `EA_MemSet` calls and `SetMode` are compared by call log.
    #[test]
    fn mc_manager_ctor_boundary() {
        store_v0!(t, a_mc_manager_ctor);
        run_q(t, 0x0024_2288, SEEDS, &|c, r| {
            let gp = c.g[GP][0] as u32;
            let step = r.next_u32();
            put32(c, gp.wrapping_sub(0x5120), step);
            let flag = r.next_u32() | 1;
            put32(c, gp.wrapping_sub(0x478), flag);
            args(c, &[THIS]);
        });
    }

    /// The debug printf placeholder: returns its first argument, whatever else is in registers.
    #[test]
    fn mc_manager_debug_printf_stub_boundary() {
        store_v0!(t, a_mc_manager_debug_printf_stub);
        run_q(t, 0x0024_2d50, SEEDS, &|c, r| {
            let a: Vec<u32> = (0..8).map(|_| r.next_u32()).collect();
            args(c, &a);
        });
    }

    /// The four placeholders (nothing, 0, 1, 0 for the chunk callback): the result register.
    #[test]
    fn mc_manager_null_callbacks_boundary() {
        store_v0!(t0, a_mc_manager_null_callback);
        store_v0!(t1, a_mc_manager_null_callback_ret0);
        store_v0!(t2, a_mc_manager_null_callback_ret1);
        store_v0!(t3, a_mc_manager_null_callback_ret0);
        let fix = |c: &mut Cpu, r: &mut Rng| {
            let a = r.next_u32();
            args(c, &[a]);
        };
        run_q(t0, 0x0024_4860, SEEDS, &fix);
        run_q(t1, 0x0024_4868, SEEDS, &fix);
        run_q(t2, 0x0024_4870, SEEDS, &fix);
        run_q(t3, 0x0024_4878, SEEDS, &fix);
    }
}
