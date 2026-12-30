//! n18 writer 7: the `cFEStateMemCard`, `cFEStateBraggingRights`, `cKeyboardPopup`,
//! `cFEStatePeakRoom`, `cFEStateNetHelpPopup`, `OVScreenPDATemplate`, `GameStatePreRaceLoad`,
//! `FE_FormatMinSec` and `SSXAudioSystem_ResumeGameAudio` functions of the list.
//!
//! Persistent guest layouts (the state objects, the screens and widgets, the message tables) keep
//! their addresses and field offsets and are reached through named offsets; every temporary is a
//! Rust local. Calls into code that is not typed here stay address bridges that prepare the
//! argument lanes the old body had defined (a forwarded `a0`, the object a vtable call was made
//! on, a function pointer the compiler left in a lane); trailing lanes the old body only left
//! stale are not reproduced (the boundary oracle accepts that and the argument audit lists them).
//! A vector lent to one call lives below `sp` for that call only. Nothing here charges cycles,
//! opens guest stack frames or services kernel objects.
//!
//! Left legacy (reasons in `target/gate/native/n18/festatesmisc_7/report.txt`): the bragging-rights
//! `Init` and `v31` and `GameStatePreRaceLoad_Update` (not attempted: budget).
//! `OVScreenPDATemplate_Init` is typed on the owned UTF-16 formatter (n37).
//!
//! The memory-card message functions (`ShowNotFormattedMsg`, `ShowNotDetectedMsg`,
//! `ShowNoSpaceMsg`, `v26`, `StartProfileSearch`, n47) are typed on owned text cores: the slot
//! name (`MCManager_FormatSlotName`), the product code and save type tag
//! (`MCManager_GetProductCode`, `MCManager_GetSaveTypeTag`) and the status line
//! (`MCManager_GetStatusText`) are Rust values here, so no register-level callee writes a buffer
//! the typed code reads back. A text lent to a guest consumer (the popup's `getPopup` slot, the
//! text widget's `SetTextBuffer`) is a stack buffer for that one call.
//!
//! `TYPED` lists the installed adapters; the test-only `CANDIDATES` mirrors it for the boundary
//! tests.

use crate::abi;
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{read_audio, with_audio};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::wprintf::{WArg, ustr_sprintf_ascii_units, ustr_sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers.

/// `base + field` as a guest address.
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + imm`, sign-extended into a whole register.
fn addi(base: u64, imm: i32) -> u64 {
    sx((base as u32).wrapping_add(imm as u32))
}

/// `addu`: the low words added, sign-extended.
fn add32(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

/// `subu`: the low words subtracted, sign-extended.
fn sub32(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_sub(b as u32))
}

/// `lui hi; addiu lo`: the address a pair of instructions builds.
const fn la(hi: u32, lo: i32) -> u32 {
    hi.wrapping_add(lo as u32)
}

/// `lw base+field`, sign-extended.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// The address `gp + offset` (a word the game's global base addresses).
fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended.
fn gp_word(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_at(c, offset);
    c.lw(address)
}

/// `sw gp+offset` of the low word.
fn gp_set(c: &mut Cpu, offset: i32, value: u64) {
    let address = gp_at(c, offset);
    c.sw(address, value);
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + vtable_field`: the adjusted `this` and the target (table, delta, target read in the
/// order the compiled code reads them).
fn vslot(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = rd(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Call the virtual method at byte offset `slot` of `object`'s table (`this = object + delta`,
/// the table pointer at `object + vtable_field`); `args` follow `this` in a1...
fn vcall(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32, args: &[u64]) -> R<u64> {
    let (receiver, target) = vslot(c, object, vtable_field, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

/// As [`vcall`], and the function pointer the compiled code loaded into lane `lane` (1..=3,
/// above the supplied arguments) stays live there, sign-extended as `lw` left it.
fn vcall_t(
    c: &mut Cpu,
    object: u64,
    vtable_field: u32,
    slot: u32,
    args: &[u64],
    lane: usize,
) -> R<u64> {
    assert!((1..=3).contains(&lane) && lane > args.len());
    let (receiver, target) = vslot(c, object, vtable_field, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    full[lane] = sx(target);
    call(c, target, &full[..=lane])
}

/// A virtual call on a UI widget (the vtable pointer sits at `+8`).
fn wcall(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    vcall(c, widget, VTABLE, slot, args)
}

/// `StrHash(name)` then `UIScreen_FindObject(*(owner + SCREEN), hash)`: the screen is read after
/// the hash call, as the old bodies did.
fn find_named(c: &mut Cpu, owner: u64, name: u32) -> R<u64> {
    let hash = call(c, STR_HASH, &[name as u64])?;
    let screen = rd(c, owner, SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

/// A leaf that leaves `v0` alone (`jr ra; nop`).
macro_rules! nop_adapter {
    ($adapter:ident) => {
        pub fn $adapter(_c: &mut Cpu) {
            abi::ret(_c);
        }
    };
}

// ---------------------------------------------------------------------------------------------
// Addresses and layouts.

/// Object layout shared by the UI states, screens and widgets.
const VTABLE: u32 = 0x08;
/// The UI state's engine/factory (`+0x10`), screen (`+0x40`).
const ENGINE: u32 = 0x10;
const SCREEN: u32 = 0x40;
/// Widget virtual slots (byte offsets into the table behind `+8`).
const WIDGET_SET_VISIBLE: u32 = 0x48;

/// Global words (`gp + offset`).
const GP_APP: i32 = -0x848;
const GP_MC_STATE: i32 = -0x1c38;
const GP_MC_MODE: i32 = -0x1c34;
const GP_MC_FILE: i32 = -0x1c3c;

const STR_HASH: u32 = 0x0031_7670;
const FIND_OBJECT: u32 = 0x0039_d860;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const UISTATE_CTOR: u32 = 0x0039_e2a0;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;

// ---------------------------------------------------------------------------------------------
// cFEStateMemCard (fememcard.cpp).

/// `cFEStateMemCard` field offsets (the cFEMemCard base fields and the class's own words).
mod mc {
    /// `mPopupType`: which popup is open.
    pub const POPUP_TYPE: u32 = 0x19c;
    /// `mState` (6 = done) and the start-up stage words around it.
    pub const STATE: u32 = 0x1c0;
    pub const STAGE: u32 = 0x1bc;
    pub const FILE_WORD: u32 = 0x1c4;
    pub const STARTED: u32 = 0x1ac;
    pub const FLAG_1A8: u32 = 0x1a8;
    pub const RETRY: u32 = 0x1ec;
    /// The missing-file flags and the free-space bookkeeping words.
    pub const MISSING_FLAGS: u32 = 0x22c;
    pub const TOTAL_SPACE: u32 = 0x230;
    pub const FREESPACE_DONE: u32 = 0x234;
    pub const CARD1_MISSING_FLAGS: u32 = 0x238;
    /// The memory-card manager's fields the state reads.
    pub const MGR_CARD: u32 = 0x434;
    pub const MGR_SLOT: u32 = 0x428;
    pub const MGR_FLAG_43C: u32 = 0x43c;
    pub const MGR_FLAG_440: u32 = 0x440;
    pub const MGR_FILE: u32 = 0xf8;
    pub const MGR_OVERLAY: u32 = 0x748;
}

const MC_MANAGER_GET: u32 = 0x0022_7f80;
const MC_MANAGER_IS_DONE: u32 = 0x0023_c898;
const MC_MANAGER_IS_BUSY: u32 = 0x0023_c8d0;
const MC_MANAGER_BEGIN_LOAD: u32 = 0x0023_c8f0;
const MC_MANAGER_SET_FLAG: u32 = 0x0023_fb18;
const MC_MANAGER_REFRESH: u32 = 0x0023_fae0;
const MC_MANAGER_RESET: u32 = 0x0023_fb58;
const MC_MANAGER_RECHECK: u32 = 0x0023_d618;
const MC_MANAGER_FREE_SPACE: u32 = 0x0024_19d8;
const MC_MANAGER_SET_SIZE: u32 = 0x0023_caa0;
const MEM_CARD_UPDATE_BASE: u32 = 0x001d_8de0;
const MEM_CARD_CHILD_EVENT_BASE: u32 = 0x001d_8700;
const MEM_CARD_SET_BUTTONS: u32 = 0x001d_9308;
const MEM_CARD_CHECK_CARDS: u32 = 0x001d_83a8;
const UI_DELETE_ANIMATION: u32 = 0x0039_fd38;
const UI_PLAY_ANIMATION: u32 = 0x0039_fcc8;
const UI_LOOKUP_ANIMATION: u32 = 0x0039_7140;
const SSX_APP_START_FE_MODULE: u32 = 0x0022_8238;
const SAVE_PROFILE_SIZE: u32 = 0x0015_2ba8;
const SAVE_SETTINGS_SIZE: u32 = 0x0015_2948;
const UISTATE_CTOR_2: u32 = 0x0039_e318;
const MEM_CARD_STATE_BASE_CTOR: u32 = 0x001d_53b0;

const MC_SCAN_STEP: u32 = 0x0018_7a38;
const MC_ON_SCAN_DONE: u32 = 0x0018_7270;
const MC_FINISH: u32 = 0x0018_7318;
const MC_START_SYSTEM_LOAD: u32 = 0x0018_7920;
const MC_START_PROFILE_SEARCH: u32 = 0x0018_77b0;

/// `StrHash(name)` then `FindObject(screen, hash)` then the widget's visibility slot (`0x48`)
/// with `a1 = flag`; the function pointer the compiler loaded stays live in `a2`.
fn widget_set_visible(c: &mut Cpu, widget: u64, flag: u64) -> R<u64> {
    vcall_t(c, widget, VTABLE, WIDGET_SET_VISIBLE, &[flag], 2)
}

/// `cFEStateMemCard_Init(this)` (0x186b50): create the "06cAutoload" screen, start it, fetch the
/// memory-card manager (the result is dropped) and hide the screen's "mc messages" object.
pub fn mem_card_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x2390) as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let app = gp_word(c, GP_APP);
    call(c, MC_MANAGER_GET, &[app])?;
    let widget = find_named(c, this, la(0x0046_0000, -0x2380))?;
    widget_set_visible(c, widget, 0)
}
pub fn mem_card_init_a(c: &mut Cpu) {
    adapt(c, mem_card_init_a_entry)
}

fn mem_card_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_init(c, this)?))
}

/// `cFEStateMemCard_Update(this, ..)` (0x186bf0): run the base update (the four argument lanes
/// reach it untouched), then clear the busy markers when the manager is done or the state is 6.
pub fn mem_card_update(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, MEM_CARD_UPDATE_BASE, &[this, a1, a2, a3])?;
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let done = call(c, MC_MANAGER_IS_DONE, &[manager])?;
    if done == 0 {
        let state = rd(c, this, mc::STATE);
        if state != 6 {
            return Ok(6);
        }
    }
    let marker = find_named(c, this, la(0x004a_0000, 0x14c0))?;
    if marker != 0 {
        call(c, UI_DELETE_ANIMATION, &[marker])?;
    }
    let widget = find_named(c, this, la(0x0046_0000, -0x2380))?;
    widget_set_visible(c, widget, 0)
}
pub fn mem_card_update_a(c: &mut Cpu) {
    adapt(c, mem_card_update_a_entry)
}

fn mem_card_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(mem_card_update(c, this, a1, a2, a3)?))
}

/// `cFEStateMemCard_IsScanDoneWithCard()` (0x186f40): the manager has finished once the stage
/// reached 4 and its "busy" query answers nonzero (`0` or `1`).
pub fn mem_card_is_scan_done_with_card(c: &mut Cpu) -> R<u64> {
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let mode = gp_word(c, GP_MC_MODE);
    if (mode as i64) < 4 {
        return Ok(0);
    }
    let busy = call(c, MC_MANAGER_IS_BUSY, &[manager])?;
    Ok((busy != 0) as u64)
}
pub fn mem_card_is_scan_done_with_card_a(c: &mut Cpu) {
    adapt(c, mem_card_is_scan_done_with_card_a_entry)
}

fn mem_card_is_scan_done_with_card_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_is_scan_done_with_card(c)?))
}

/// `cFEStateMemCard_CheckFreeSpace()` (0x186f90): once the free-space check ran, hand the card
/// object the check callback; otherwise poll the manager, total the space the missing files need
/// and either finish the scan or open the "not enough space" popup.
pub fn mem_card_check_free_space(c: &mut Cpu) -> R<u64> {
    let state = gp_word(c, GP_MC_STATE);
    let checked = rd(c, state, mc::FREESPACE_DONE);
    let mode = gp_word(c, GP_MC_MODE);
    if checked != 0 {
        if (mode as i64) < 4 {
            return Ok(1);
        }
        let app = gp_word(c, GP_APP);
        let manager = call(c, MC_MANAGER_GET, &[app])?;
        let card = rd(c, manager, mc::MGR_CARD);
        let file = rd(c, manager, mc::MGR_FILE);
        let state = gp_word(c, GP_MC_STATE);
        return vcall(c, card, 0, 0x70, &[file, addi(state, 0x9c), card]);
    }
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let busy = call(c, MC_MANAGER_IS_BUSY, &[manager])?;
    if busy == 0 {
        let instance = call(c, BE_GET_INSTANCE, &[])?;
        call(c, BE_GET_INTERFACE, &[instance, 5])?;
        let slot = rd(c, manager, mc::MGR_SLOT);
        let needed = call(c, MC_MANAGER_FREE_SPACE, &[manager, slot])?;
        let mut missing = 0u64;
        let state = gp_word(c, GP_MC_STATE);
        let flags = rd(c, state, mc::MISSING_FLAGS) & 1;
        wr(c, state, mc::TOTAL_SPACE, 0);
        if flags != 0 {
            missing = 1;
            let card = rd(c, manager, mc::MGR_CARD);
            let size = card_size_call(c, card)?;
            let state = gp_word(c, GP_MC_STATE);
            let total = rd(c, state, mc::TOTAL_SPACE);
            wr(c, state, mc::TOTAL_SPACE, add32(total, size));
        }
        let state = gp_word(c, GP_MC_STATE);
        let total = rd(c, state, mc::TOTAL_SPACE);
        let mut short = false;
        if (needed as i64) < (total as i64) {
            short = true;
        } else {
            let card = rd(c, manager, mc::MGR_CARD);
            let free = vcall(c, card, 0, 0xc8, &[card])?;
            if free != u64::MAX {
                let card = rd(c, manager, mc::MGR_CARD);
                let free = vcall(c, card, 0, 0xc8, &[card])?;
                if (free as i64) < (missing as i64) {
                    short = true;
                }
            }
        }
        if short {
            let state = gp_word(c, GP_MC_STATE);
            wr(c, state, mc::FREESPACE_DONE, 1);
            return vcall(c, manager, mc::MGR_OVERLAY, 8, &[0x17]);
        }
    }
    let state = gp_word(c, GP_MC_STATE);
    call(c, MC_ON_SCAN_DONE, &[state])
}
pub fn mem_card_check_free_space_a(c: &mut Cpu) {
    adapt(c, mem_card_check_free_space_a_entry)
}

fn mem_card_check_free_space_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_check_free_space(c)?))
}

/// The card object's slot `0xb0` (table at `+0`) called with the profile size: the table and
/// the adjusted receiver are read before the size query, the function pointer after it.
fn card_size_call(c: &mut Cpu, card: u64) -> R<u64> {
    let table = rd(c, card, 0) as u32;
    let delta = c.lh(table.wrapping_add(0xb0));
    let receiver = sx((card as u32).wrapping_add(delta as u32));
    let size = call(c, SAVE_PROFILE_SIZE, &[])?;
    let target = c.lw(table.wrapping_add(0xb4)) as u32;
    call(c, target, &[receiver, size])
}

/// `cFEStateMemCard_CloseAndSetState6()` (0x187148): the state's slot `0x148` (hide the action
/// buttons) with the state itself in `a1`, then the state becomes 6.
pub fn mem_card_close_and_set_state6(c: &mut Cpu) -> R<u64> {
    let state = gp_word(c, GP_MC_STATE);
    vcall(c, state, VTABLE, 0x148, &[state])?;
    let state = gp_word(c, GP_MC_STATE);
    wr(c, state, mc::STATE, 6);
    Ok(6)
}
pub fn mem_card_close_and_set_state6_a(c: &mut Cpu) {
    adapt(c, mem_card_close_and_set_state6_a_entry)
}

fn mem_card_close_and_set_state6_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_close_and_set_state6(c)?))
}

/// `cFEStateMemCard_UpdateCardScan()` (0x187180): poll the cards (the callee ignores its
/// arguments), then advance the scan of the current state.
pub fn mem_card_update_card_scan(c: &mut Cpu) -> R<u64> {
    call(c, MEM_CARD_CHECK_CARDS, &[])?;
    let state = gp_word(c, GP_MC_STATE);
    call(c, MC_SCAN_STEP, &[state])
}
pub fn mem_card_update_card_scan_a(c: &mut Cpu) {
    adapt(c, mem_card_update_card_scan_a_entry)
}

fn mem_card_update_card_scan_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_update_card_scan(c)?))
}

/// `cFEStateMemCard_RestartScan()` (0x1871a8): restart the manager's scan (mode 2, no file) and
/// the state's stage.
pub fn mem_card_restart_scan(c: &mut Cpu) -> R<u64> {
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    call(c, MC_MANAGER_SET_FLAG, &[manager, 0])?;
    call(c, MC_MANAGER_REFRESH, &[manager])?;
    vcall(c, manager, mc::MGR_OVERLAY, 8, &[0x36])?;
    let state = gp_word(c, GP_MC_STATE);
    gp_set(c, GP_MC_MODE, 0);
    wr(c, state, mc::MISSING_FLAGS, u64::MAX);
    wr(c, state, mc::FREESPACE_DONE, 0);
    call(c, MC_MANAGER_BEGIN_LOAD, &[manager, 2, state])?;
    let state = gp_word(c, GP_MC_STATE);
    wr(c, state, mc::STAGE, 2);
    Ok(2)
}
pub fn mem_card_restart_scan_a(c: &mut Cpu) {
    adapt(c, mem_card_restart_scan_a_entry)
}

fn mem_card_restart_scan_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_restart_scan(c)?))
}

/// `cFEStateMemCard_ResetScan()` (0x187230): restart the manager's scan (mode 2) with no slot
/// selected.
pub fn mem_card_reset_scan(c: &mut Cpu) -> R<u64> {
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let state = gp_word(c, GP_MC_STATE);
    gp_set(c, GP_MC_MODE, 0);
    wr(c, state, mc::MISSING_FLAGS, u64::MAX);
    wr(c, state, mc::FREESPACE_DONE, 0);
    call(c, MC_MANAGER_BEGIN_LOAD, &[manager, 2, state])
}
pub fn mem_card_reset_scan_a(c: &mut Cpu) {
    adapt(c, mem_card_reset_scan_a_entry)
}

fn mem_card_reset_scan_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_reset_scan(c)?))
}

/// `cFEStateMemCard_OnScanDone(this)` (0x187270): start the system load, the profile search or
/// finish, according to the other card's missing-file flags.
pub fn mem_card_on_scan_done(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gp_word(c, GP_APP);
    wr(c, this, mc::FREESPACE_DONE, 1);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let flags = rd(c, this, mc::CARD1_MISSING_FLAGS);
    if flags & 2 != 0 {
        if (flags ^ 1) & 1 == 0 {
            return call(c, MC_FINISH, &[this]);
        }
        call(c, MC_MANAGER_SET_FLAG, &[manager, 0])?;
        call(c, MC_MANAGER_REFRESH, &[manager])?;
        call(c, MC_START_PROFILE_SEARCH, &[])
    } else {
        call(c, MC_MANAGER_SET_FLAG, &[manager, 0])?;
        call(c, MC_MANAGER_REFRESH, &[manager])?;
        call(c, MC_START_SYSTEM_LOAD, &[])
    }
}
pub fn mem_card_on_scan_done_a(c: &mut Cpu) {
    adapt(c, mem_card_on_scan_done_a_entry)
}

fn mem_card_on_scan_done_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_on_scan_done(c, this)?))
}

/// `cFEStateMemCard_Finish(this)` (0x187318): the state becomes 6; the first time, the front end
/// is asked to start its module. Returns 1.
pub fn mem_card_finish(c: &mut Cpu, this: u64) -> R<u64> {
    wr(c, this, mc::STATE, 6);
    let started = rd(c, this, mc::STARTED);
    if started == 0 {
        let app = gp_word(c, GP_APP);
        call(c, SSX_APP_START_FE_MODULE, &[app])?;
    }
    wr(c, this, mc::STARTED, 1);
    Ok(1)
}
pub fn mem_card_finish_a(c: &mut Cpu) {
    adapt(c, mem_card_finish_a_entry)
}

fn mem_card_finish_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_finish(c, this)?))
}

/// `cFEStateMemCard_v33(this)` (0x1874e8, `updateDone`): unless already started, finish when the
/// manager has nothing pending, else start the profile search or finish.
pub fn mem_card_update_done(c: &mut Cpu, this: u64) -> R<u64> {
    let started = rd(c, this, mc::STARTED);
    if started != 0 {
        return Ok(started);
    }
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let pending = rd(c, manager, mc::MGR_FLAG_440);
    // A nonzero `+0x440` word is not busy (the old body's delay slot clears the flag); only a
    // zero one looks at the `+0x43c` count.
    let (busy, word) = if pending != 0 {
        (false, pending)
    } else {
        let count = rd(c, manager, mc::MGR_FLAG_43C);
        (count != 0, count)
    };
    if busy {
        return Ok(word);
    }
    let mode = gp_word(c, GP_MC_MODE);
    if mode == 4 {
        let flags = rd(c, this, mc::CARD1_MISSING_FLAGS);
        if (flags ^ 1) & 1 != 0 {
            call(c, MC_MANAGER_RESET, &[manager])?;
            return call(c, MC_START_PROFILE_SEARCH, &[]);
        }
    }
    call(c, MC_FINISH, &[this])
}
pub fn mem_card_update_done_a(c: &mut Cpu) {
    adapt(c, mem_card_update_done_a_entry)
}

fn mem_card_update_done_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_update_done(c, this)?))
}

/// `cFEStateMemCard_OnChildEvent(this, child, event, ..)` (0x187580): the base handler first (the
/// four lanes reach it untouched); then the popup that was open decides: popup 21 restarts the
/// load by the flags, popups 4 and 10 (event 15) finish, popup 20 retries.
pub fn mem_card_on_child_event(c: &mut Cpu, this: u64, a1: u64, event: u64, a3: u64) -> R<u64> {
    call(c, MEM_CARD_CHILD_EVENT_BASE, &[this, a1, event, a3])?;
    let kind = rd(c, this, mc::POPUP_TYPE);
    if kind == 0x15 {
        let app = gp_word(c, GP_APP);
        let manager = call(c, MC_MANAGER_GET, &[app])?;
        call(c, MC_MANAGER_SET_FLAG, &[manager, 0])?;
        call(c, MC_MANAGER_REFRESH, &[manager])?;
        let flags = rd(c, this, mc::CARD1_MISSING_FLAGS);
        if flags & 2 == 0 {
            return call(c, MC_START_SYSTEM_LOAD, &[]);
        }
        if (flags ^ 1) & 1 == 0 {
            return call(c, MC_FINISH, &[this]);
        }
        return call(c, MC_START_PROFILE_SEARCH, &[]);
    }
    if kind == 0xa && event == 0xf {
        return call(c, MC_FINISH, &[this]);
    }
    let kind = rd(c, this, mc::POPUP_TYPE);
    if kind == 4 {
        return call(c, MC_FINISH, &[this]);
    }
    let offset = sub32(event, 0xf);
    if offset >= 2 || kind != 0x14 {
        return Ok(0x14);
    }
    if event ^ 0x10 == 0 {
        wr(c, this, mc::RETRY, 1);
        return Ok(0);
    }
    vcall(c, this, VTABLE, 0x148, &[])?;
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    call(c, MC_MANAGER_RECHECK, &[manager])?;
    call(c, MC_ON_SCAN_DONE, &[this])
}
pub fn mem_card_on_child_event_a(c: &mut Cpu) {
    adapt(c, mem_card_on_child_event_a_entry)
}

fn mem_card_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let event = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(mem_card_on_child_event(c, this, a1, event, a3)?))
}

/// `cFEStateMemCard_StartSystemLoad()` (0x187920): the stage becomes 4 (system file, mode 2),
/// the manager is told the settings size and starts the load, the "!" object of the screen
/// plays its animation and the buttons are set up. Returns 1.
pub fn mem_card_start_system_load(c: &mut Cpu) -> R<u64> {
    let state = gp_word(c, GP_MC_STATE);
    gp_set(c, GP_MC_MODE, 4);
    wr(c, state, mc::STATE, 5);
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[instance, 5])?;
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let state = gp_word(c, GP_MC_STATE);
    wr(c, state, mc::STAGE, 2);
    wr(c, state, mc::FILE_WORD, 0);
    let size = call(c, SAVE_SETTINGS_SIZE, &[])?;
    call(c, MC_MANAGER_SET_SIZE, &[manager, size])?;
    call(c, MC_MANAGER_BEGIN_LOAD, &[manager, 2])?;
    vcall(c, manager, mc::MGR_OVERLAY, 8, &[0x35])?;
    let state = gp_word(c, GP_MC_STATE);
    wr(c, state, mc::STAGE, 2);
    start_load_animation(c, state)?;
    Ok(1)
}
pub fn mem_card_start_system_load_a(c: &mut Cpu) {
    adapt(c, mem_card_start_system_load_a_entry)
}

fn mem_card_start_system_load_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_start_system_load(c)?))
}

/// The tail both loads share: the screen's object "06cLoading"-style object plays the animation
/// found in the engine's table, then the buttons are set up and flag `0x1a8` is set.
fn start_load_animation(c: &mut Cpu, state: u64) -> R<()> {
    let object = find_named(c, state, la(0x004a_0000, 0x14c0))?;
    let state = gp_word(c, GP_MC_STATE);
    if object != 0 {
        let engine = rd(c, state, ENGINE);
        let table = addi(engine, 0x50);
        let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x2300) as u64])?;
        let animation = call(c, UI_LOOKUP_ANIMATION, &[table, hash])?;
        if animation != 0 {
            call(c, UI_PLAY_ANIMATION, &[object, animation, 9, 0, 0])?;
        }
    }
    let state = gp_word(c, GP_MC_STATE);
    call(c, MEM_CARD_SET_BUTTONS, &[state, 1])?;
    let state = gp_word(c, GP_MC_STATE);
    wr(c, state, mc::FLAG_1A8, 1);
    Ok(())
}

/// `cFEStateMemCard_ScanStep(this)` (0x187a38): one step of the scan state machine. The manager
/// asking for a restart (`IsBusy` nonzero) moves the mode to 3; mode 0 clears the profile bit
/// and starts the load of mode 1, mode 1 clears the settings bit, remembers the file and starts
/// mode 2, mode 2 clears the bit of the third file and falls into mode 3, which publishes the
/// missing-file flags and clears the free-space marker.
pub fn mem_card_scan_step(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let card = rd(c, manager, mc::MGR_CARD);
    let busy = call(c, MC_MANAGER_IS_BUSY, &[manager])?;
    if busy != 0 {
        gp_set(c, GP_MC_MODE, 3);
    }
    let mode = gp_word(c, GP_MC_MODE);
    if mode == 1 {
        return scan_mode1(c, this, manager, card);
    }
    if (mode as i64) < 2 {
        if mode == 0 {
            return scan_mode0(c, this, manager, card);
        }
        return Ok(1);
    }
    if mode == 2 {
        return scan_mode2(c, this, manager, card);
    }
    if mode == 3 {
        return scan_finish(c, this, manager);
    }
    Ok(3)
}
pub fn mem_card_scan_step_a(c: &mut Cpu) {
    adapt(c, mem_card_scan_step_a_entry)
}

fn mem_card_scan_step_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_scan_step(c, this)?))
}

/// Clear `mask` from the missing-file flags when the card's slot `0x68` query answers nonzero.
fn scan_clear_missing(c: &mut Cpu, this: u64, card: u64, mask: u64) -> R<()> {
    let answer = vcall(c, card, 0, 0x68, &[])?;
    if answer != 0 {
        let flags = rd(c, this, mc::MISSING_FLAGS);
        wr(c, this, mc::MISSING_FLAGS, flags & mask);
    }
    Ok(())
}

fn scan_mode0(c: &mut Cpu, this: u64, manager: u64, card: u64) -> R<u64> {
    scan_clear_missing(c, this, card, !2u64)?;
    call(c, MC_MANAGER_BEGIN_LOAD, &[manager, 1])?;
    vcall(c, manager, mc::MGR_OVERLAY, 8, &[0x33])?;
    let mode = gp_word(c, GP_MC_MODE);
    let next = add32(mode, 1);
    gp_set(c, GP_MC_MODE, next);
    wr(c, this, mc::STAGE, 0);
    Ok(next)
}

fn scan_mode1(c: &mut Cpu, this: u64, manager: u64, card: u64) -> R<u64> {
    scan_clear_missing(c, this, card, !1u64)?;
    let slot = rd(c, manager, mc::MGR_SLOT);
    if slot == 0 {
        let card = rd(c, manager, mc::MGR_CARD);
        let file = vcall(c, card, 0, 0x88, &[card])?;
        gp_set(c, GP_MC_FILE, file);
        if file == u64::MAX {
            gp_set(c, GP_MC_FILE, 0);
        }
    }
    call(c, MC_MANAGER_BEGIN_LOAD, &[manager, 0])?;
    vcall(c, manager, mc::MGR_OVERLAY, 8, &[0x33])?;
    let mode = gp_word(c, GP_MC_MODE);
    let next = add32(mode, 1);
    gp_set(c, GP_MC_MODE, next);
    wr(c, this, mc::STAGE, 1);
    Ok(next)
}

fn scan_mode2(c: &mut Cpu, this: u64, manager: u64, card: u64) -> R<u64> {
    scan_clear_missing(c, this, card, !4u64)?;
    let mode = gp_word(c, GP_MC_MODE);
    let next = add32(mode, 1);
    gp_set(c, GP_MC_MODE, next);
    scan_finish(c, this, manager)
}

fn scan_finish(c: &mut Cpu, this: u64, manager: u64) -> R<u64> {
    let slot = rd(c, manager, mc::MGR_SLOT);
    if slot != 0 {
        wr(c, this, mc::FREESPACE_DONE, 0);
        return Ok(slot);
    }
    let flags = rd(c, this, mc::MISSING_FLAGS);
    wr(c, this, mc::CARD1_MISSING_FLAGS, flags);
    wr(c, this, mc::FREESPACE_DONE, 0);
    Ok(flags)
}

/// `cFEStateMemCard_HandleInput` (0x187c10): nothing handled, answers 0.
pub fn mem_card_handle_input(_c: &mut Cpu) -> u64 {
    0
}
pub fn mem_card_handle_input_a(c: &mut Cpu) {
    adapt(c, mem_card_handle_input_a_entry)
}

fn mem_card_handle_input_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_handle_input(c)))
}

/// `FEScreenAutosavePopup_ctor(this, ..)` (0x187c18): the UI-state base constructor (the four
/// lanes reach it untouched), the slot at `+0x48` cleared and the popup's table installed.
/// Returns `this`.
pub fn autosave_popup_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR_2, &[this, a1, a2, a3])?;
    wr(c, this, 0x48, 0);
    wr(c, this, VTABLE, la(0x0047_0000, -0x4b60) as u64);
    Ok(this)
}
pub fn autosave_popup_ctor_a(c: &mut Cpu) {
    adapt(c, autosave_popup_ctor_a_entry)
}

fn autosave_popup_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(autosave_popup_ctor(c, this, a1, a2, a3)?))
}

// `cFEStateMemCard_OnWidgetAction` (0x1de940): an empty slot (`jr ra; nop`).
nop_adapter!(mem_card_on_widget_action_a);

// `cFEStateMemCard_v37` (0x1de948): an empty slot (`jr ra; nop`).
nop_adapter!(mem_card_v37_a);

/// `cFEStateMemCard_ctor_2(this, ..)` (0x1de950): the memory-card state base constructor with
/// `a1 = a2 = 0` (`a3` reaches it untouched), then the state's table. Returns `this`.
pub fn mem_card_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, MEM_CARD_STATE_BASE_CTOR, &[this, 0, 0, a3])?;
    wr(c, this, VTABLE, la(0x0047_0000, -0x4a90) as u64);
    Ok(this)
}
pub fn mem_card_ctor_2_a(c: &mut Cpu) {
    adapt(c, mem_card_ctor_2_a_entry)
}

fn mem_card_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(mem_card_ctor_2(c, this, a3)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateBraggingRights (festatebigradio.cpp).

/// `cFEStateBraggingRights` fields: two rows (`+0x6d0`, `+0x704`) of `0x34` bytes (the row widget
/// first, then eight cell widgets from `+8`), the per-mode row defaults table at `+0x738`.
mod br {
    pub const ROW0: u32 = 0x6d0;
    pub const ROW_STRIDE: u32 = 0x34;
    pub const ROW1: u32 = 0x704;
    pub const CELLS: u32 = 8;
    pub const FLAG_6F8: u32 = 0x6f8;
    pub const FLAG_72C: u32 = 0x72c;
}

/// `gp - 0x1680`: the online-session flag (`1` online).
const GP_ONLINE: i32 = -0x1680;
/// `gp + 0x2dc`: the audio object.
const GP_AUDIO: i32 = 0x2dc;

const BR_UPDATE_ROW_COLORS: u32 = 0x0019_27b0;
const BR_SET_ROWS_VISIBLE: u32 = 0x0019_2740;
const BR_HIDE_UNUSED_ROWS: u32 = 0x0019_2970;
const BR_IS_ROW_ENABLED: u32 = 0x0019_2948;
const BR_FIND_ROW_INDEX: u32 = 0x0019_2918;
const BR_START_WAIT_ANIM: u32 = 0x0019_4080;
const BR_DISPATCH_ROW_ACTION: u32 = 0x0019_3de0;
const BR_ON_CHILD_EVENT_QUIT: u32 = 0x0019_4440;
const NETFE_ON_ACTIVATE: u32 = 0x001a_87d0;
const NETFE_V24: u32 = 0x001a_8b88;
const NETFE_ON_CHILD_EVENT: u32 = 0x001a_97b8;
const NETFE_QUIT_HANDLER: u32 = 0x001a_94d8;
const NETFE_ON_WIDGET_ACTION: u32 = 0x001a_8918;
const NETFE_CREATE_POPUP: u32 = 0x001a_9c50;
const NETFE_PUSH_POPUP: u32 = 0x001a_9bc0;
const UISTATE_ON_ACTIVATE: u32 = 0x0039_e4c0;
const UI_LOOKUP_FRAME: u32 = 0x0039_c778;
const UI_SET_SELECTION: u32 = 0x0039_b960;
const UI_SWITCH_STATE: u32 = 0x0039_f400;
const UI_SET_STRING: u32 = 0x003a_0c50;
const UI_CELL_QUERY: u32 = 0x0039_a738;
const IFACE_ROW_KIND: u32 = 0x0014_7318;
const IFACE_TEXT_ID: u32 = 0x0014_6e98;
const IFACE_TEXT: u32 = 0x0014_ee58;
const AUDIO_ROW_SELECT: u32 = 0x0026_5688;
const AUDIO_ROW_PLAY: u32 = 0x0026_5568;
const AUDIO_CUE: u32 = 0x0026_5458;
const AUDIO_CUE_A: u32 = 0x0026_5700;
const AUDIO_CUE_B: u32 = 0x0026_5768;
const BR_POPUP_SET_BUTTON: u32 = 0x001c_57c0;
const MEM_SET: u32 = 0x003e_6448;

/// `StrHash` of a private two-character name the old body built on its stack, as the whole `v0`
/// (the hash, sign-extended).
fn hash_name(name: &[u8]) -> u64 {
    sx(crate::ui_boundaries::str_hash_bytes(name))
}

/// `cFEStateBraggingRights_UpdateRowColors(row)` (0x1927b0): colour the cells of one row. The
/// selected cell (the row widget's current index, a signed byte at `+0x95`) is white, the
/// others take the locked or unlocked colours; each colour is a vec4 lent below `sp` to the cell
/// widget's slot `0x58`. Returns 0.
pub fn bragging_rights_update_row_colors(c: &mut Cpu, row: u64) -> R<u64> {
    let widget = rd(c, row, 0);
    if widget == 0 {
        return Ok(0);
    }
    let selected = c.lb(at(widget, 0x95));
    let one = 0x3f80_0000u32;
    let colors = [
        gp_at(c, -0x59cc),
        gp_at(c, -0x59c8),
        gp_at(c, -0x59c4),
        gp_at(c, -0x59c0),
        gp_at(c, -0x59bc),
    ];
    let [locked_g, locked_b, free_g, free_b, free_a] = colors.map(|a| c.lw(a) as u32);
    let mut cell_slot = addi(row, br::CELLS as i32);
    let mut index = 0u64;
    loop {
        let cell = rd(c, cell_slot, 0);
        if cell != 0 {
            let enabled = call(c, BR_IS_ROW_ENABLED, &[row, index])?;
            if enabled != 0 {
                let color = if index == selected {
                    [one, one, one, one]
                } else {
                    let locked = call(c, UI_CELL_QUERY, &[cell])?;
                    if locked != 0 {
                        [one, locked_g, locked_b, 0]
                    } else {
                        [one, free_g, free_b, free_a]
                    }
                };
                let cell = rd(c, cell_slot, 0);
                lend(c, 0x10, |c, buffer| {
                    for (i, word) in color.iter().enumerate() {
                        c.sw(buffer + 4 * i as u32, *word as u64);
                    }
                    wcall(c, cell, 0x58, &[sx(buffer)])
                })?;
            }
        }
        index += 1;
        cell_slot = addi(cell_slot, 4);
        if (index as i64) >= 8 {
            return Ok(0);
        }
    }
}
pub fn bragging_rights_update_row_colors_a(c: &mut Cpu) {
    adapt(c, bragging_rights_update_row_colors_a_entry)
}

fn bragging_rights_update_row_colors_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let row = a.d(0);
    Ok(Out::raw(bragging_rights_update_row_colors(c, row)?))
}

/// `cFEStateBraggingRights_OnActivate(this, ..)` (0x193568): online, the net state's activation;
/// otherwise the UI-state activation (the four lanes reach both untouched), the "wait" frame of
/// the screen when exactly one of the two rows is in use, and both rows recoloured.
pub fn bragging_rights_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let online = gp_word(c, GP_ONLINE);
    if online ^ 1 == 0 {
        return call(c, NETFE_ON_ACTIVATE, &[this, a1, a2, a3]);
    }
    call(c, UISTATE_ON_ACTIVATE, &[this, a1, a2, a3])?;
    let row0_used = rd(c, this, br::FLAG_6F8);
    let row1_used = rd(c, this, br::FLAG_72C);
    if row0_used == 0 {
        if row1_used != 0 {
            play_frame(c, this, la(0x004a_0000, 0x1798))?;
        }
    } else if row1_used == 0 {
        play_frame(c, this, la(0x004a_0000, 0x1790))?;
    }
    call(c, BR_UPDATE_ROW_COLORS, &[addi(this, br::ROW0 as i32)])?;
    call(c, BR_UPDATE_ROW_COLORS, &[addi(this, br::ROW1 as i32)])
}
pub fn bragging_rights_on_activate_a(c: &mut Cpu) {
    adapt(c, bragging_rights_on_activate_a_entry)
}

fn bragging_rights_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(bragging_rights_on_activate(c, this, a1, a2, a3)?))
}

/// Start the screen frame the named animation points to (when the lookup finds one).
fn play_frame(c: &mut Cpu, this: u64, name: u32) -> R<()> {
    let hash = call(c, STR_HASH, &[name as u64])?;
    play_hash_frame(c, this, hash)
}

/// The lookup and start of [`play_frame`] for a hash already computed.
fn play_hash_frame(c: &mut Cpu, this: u64, hash: u64) -> R<()> {
    let screen = rd(c, this, SCREEN);
    let frame = call(c, UI_LOOKUP_FRAME, &[screen, hash])?;
    if frame != 0xffff {
        let screen = rd(c, this, SCREEN);
        call(c, START_SCREEN, &[screen, frame & 0xffff, 1])?;
    }
    Ok(())
}

/// `cFEStateBraggingRights_Update(this)` (0x193338): for each row in use (one online, two
/// offline) ask the interface for the row's kind, tell the menu object, and then either bind the
/// row widget or, for a locked row, hide its unused cells, select none and play the "11"/"21"
/// frame. Returns the online flag word.
pub fn bragging_rights_update(c: &mut Cpu, this: u64) -> R<u64> {
    let online = gp_word(c, GP_ONLINE);
    let rows: u64 = if online ^ 1 == 0 { 1 } else { 2 };
    let engine = rd(c, this, ENGINE);
    let menu = rd(c, engine, 0xc);
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let iface = call(c, BE_GET_INTERFACE, &[instance, 1])?;
    let mut done = 0u64;
    loop {
        let offline = gp_word(c, GP_ONLINE) ^ 1 != 0;
        let (argument, row) = if offline { (done, done) } else { (0, 0) };
        let kind = call(c, IFACE_ROW_KIND, &[iface, argument])?;
        vcall_t(c, menu, VTABLE, 0x160, &[kind & 0xff], 2)?;
        let answer = vcall(c, menu, VTABLE, 0x140, &[])?;
        let row_base = add32(mul34(row), this as u32 as u64);
        let mut bound = false;
        if answer != 0 {
            let flag = rd(c, row_base, br::FLAG_6F8);
            if flag == 0 {
                let widget = rd(c, row_base, br::ROW0);
                vcall(c, widget, VTABLE, 0x78, &[menu, widget])?;
                bound = true;
            }
        }
        if !bound {
            let locked = vcall(c, menu, VTABLE, 0x30, &[])?;
            if locked != 0 {
                let row_base = add32(mul34(row), this as u32 as u64);
                let flag = rd(c, row_base, br::FLAG_6F8);
                if flag != 0 {
                    lock_row(c, this, row)?;
                }
            }
        }
        done += 1;
        if (done as i64) >= rows as i64 {
            return Ok(gp_word(c, GP_ONLINE));
        }
    }
}
pub fn bragging_rights_update_a(c: &mut Cpu) {
    adapt(c, bragging_rights_update_a_entry)
}

fn bragging_rights_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(bragging_rights_update(c, this)?))
}

/// The row index times the row stride, as `mult` leaves it.
fn mul34(row: u64) -> u64 {
    sx((row as u32 as i32).wrapping_mul(br::ROW_STRIDE as i32) as u32)
}

/// The locked-row part of [`bragging_rights_update`]: the row's cells hidden, no selection, the
/// "11" (first row) or "21" frame played and, offline-less only, the cue sounded.
fn lock_row(c: &mut Cpu, this: u64, row: u64) -> R<()> {
    let name: &[u8] = if row == 0 { b"11" } else { b"21" };
    let offset = mul34(row);
    let row_ptr = add32(this, add32(offset, br::ROW0 as u64));
    call(c, BR_SET_ROWS_VISIBLE, &[row_ptr, 0])?;
    let screen = rd(c, this, SCREEN);
    call(c, BR_HIDE_UNUSED_ROWS, &[row_ptr, screen])?;
    let slot = add32(offset, this);
    let widget = rd(c, slot, br::ROW0);
    call(c, UI_SET_SELECTION, &[widget, 0])?;
    play_hash_frame(c, this, hash_name(name))?;
    let online = gp_word(c, GP_ONLINE);
    if online ^ 1 == 0 {
        let audio = gp_word(c, GP_AUDIO);
        call(c, AUDIO_CUE_A, &[audio])?;
    }
    Ok(())
}

/// `cFEStateBraggingRights_OnWidgetCreated(this, widget)` (0x193650): file a created widget
/// under the row table by its name hash: the two row headers, the four localised labels, the two
/// buttons and the sixteen cells; returns what the last matched step left in `v0`.
pub fn bragging_rights_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    for (name, field) in [
        (la(0x004a_0000, 0x17a0), br::ROW0),
        (la(0x004a_0000, 0x17a8), br::ROW1),
    ] {
        let hash = rd(c, widget, 0x38);
        let named = call(c, STR_HASH, &[name as u64])?;
        if hash == named {
            wr(c, this, field, 0);
            wcall(c, widget, 0x38, &[1])?;
            wr(c, this, field, widget);
            let flags = rd(c, widget, 0x14) | 1;
            let other = rd(c, widget, 0x90) | 1;
            wr(c, widget, 0x14, flags);
            wr(c, widget, 0x90, other);
            return Ok(flags);
        }
    }
    // The localised labels: the interface-1 text id looked up in interface 2.
    for (names, argument) in [
        ([la(0x0046_0000, -0x2c8), la(0x0046_0000, -0x2b8)], 0u64),
        ([la(0x0046_0000, -0x2a8), la(0x0046_0000, -0x298)], 1),
    ] {
        let mut matched = false;
        for name in names {
            let hash = rd(c, widget, 0x38);
            let named = call(c, STR_HASH, &[name as u64])?;
            if hash == named {
                matched = true;
                break;
            }
        }
        if matched {
            let instance = call(c, BE_GET_INSTANCE, &[])?;
            let first = call(c, BE_GET_INTERFACE, &[instance, 1])?;
            let instance = call(c, BE_GET_INSTANCE, &[])?;
            let second = call(c, BE_GET_INTERFACE, &[instance, 2])?;
            let id = call(c, IFACE_TEXT_ID, &[first, argument])?;
            let text = call(c, IFACE_TEXT, &[second, id])?;
            return call(c, UI_SET_STRING, &[widget, text]);
        }
    }
    for (name, field) in [
        (la(0x0046_0000, -0x288), 0x6d4u32),
        (la(0x0046_0000, -0x278), 0x708u32),
    ] {
        let hash = rd(c, widget, 0x38);
        let named = call(c, STR_HASH, &[name as u64])?;
        if hash == named {
            wr(c, this, field, widget);
            return Ok(named);
        }
    }
    // The cells: "<row><cell>" with row 1..2 and cell 1..8.
    for row in 0..2u64 {
        let mut slot = addi(this, (br::ROW0 + 8 + br::ROW_STRIDE * row as u32) as i32);
        for cell in 0..8u64 {
            let name = [(row + 0x31) as u8, (cell + 0x31) as u8];
            let named = hash_name(&name);
            let hash = rd(c, widget, 0x38);
            if hash == named {
                wr(c, slot, 0, widget);
                wr(c, widget, 0x18, row);
                let flags = rd(c, widget, 0x14);
                wr(c, widget, 0x14, flags & !1u64);
                wcall(c, widget, 0xc0, &[1])?;
            }
            slot = addi(slot, 4);
        }
    }
    Ok(0)
}
pub fn bragging_rights_on_widget_created_a(c: &mut Cpu) {
    adapt(c, bragging_rights_on_widget_created_a_entry)
}

fn bragging_rights_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(bragging_rights_on_widget_created(
        c, this, widget,
    )?))
}

/// `cFEStateBraggingRights_OnWidgetAction(this, widget, action)` (0x1938f8): actions 1 and 2
/// recolour the row, 5 selects the row of the widget, 6 opens the confirm popup (or asks the
/// engine's object), 7 and 9 hand the net state or the audio object the widget, the rest do
/// nothing. `v0` is what the last step left (0 for a plain miss, the table base for the empty
/// actions).
pub fn bragging_rights_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<u64> {
    let index = sub32(action, 1);
    if index >= 9 {
        return Ok(0);
    }
    const TABLE: u64 = 0x0045_fdc0;
    match index {
        0 | 1 => {
            let row = rd(c, widget, 0x18);
            let address = add32(this, add32(mul34(row), br::ROW0 as u64));
            call(c, BR_UPDATE_ROW_COLORS, &[address])
        }
        4 => action_select_row(c, this, widget),
        5 => action_confirm(c, this, widget),
        6 => {
            let online = gp_word(c, GP_ONLINE) ^ 1;
            if online != 0 {
                return Ok(online);
            }
            // The old body leaves its own incoming `a2` (the action word) live for the net state's
            // handler, which tests it against 7 (the whole register).
            call(c, NETFE_ON_WIDGET_ACTION, &[this, widget, action])
        }
        8 => action_row_cue(c, this, widget),
        _ => Ok(TABLE),
    }
}
pub fn bragging_rights_on_widget_action_a(c: &mut Cpu) {
    adapt(c, bragging_rights_on_widget_action_a_entry)
}

fn bragging_rights_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(Out::raw(bragging_rights_on_widget_action(
        c, this, widget, action,
    )?))
}

/// Action 5: the row that holds the widget is made visible and the wait animation starts; offline
/// with both rows in use, the engine's object picks the state to switch to.
fn action_select_row(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let mut row = addi(this, br::ROW0 as i32);
    let mut index = 0u64;
    loop {
        let found = call(c, BR_FIND_ROW_INDEX, &[row, widget])?;
        let online = gp_word(c, GP_ONLINE);
        if found != u64::MAX {
            if online ^ 1 == 0 && index == 0 {
                let audio = gp_word(c, GP_AUDIO);
                call(c, AUDIO_ROW_SELECT, &[audio])?;
            }
            call(c, BR_SET_ROWS_VISIBLE, &[row, 1])?;
            call(c, BR_START_WAIT_ANIM, &[this])?;
            break;
        }
        index += 1;
        row = addi(row, br::ROW_STRIDE as i32);
        if (index as i64) >= 2 {
            break;
        }
    }
    let online = gp_word(c, GP_ONLINE) ^ 1;
    if online == 0 {
        return Ok(0);
    }
    let first = rd(c, this, br::FLAG_6F8);
    if first == 0 {
        return Ok(0);
    }
    let second = rd(c, this, br::FLAG_72C);
    if second == 0 {
        return Ok(second);
    }
    let engine = rd(c, this, ENGINE);
    let action = rd(c, widget, 0x18);
    let object = rd(c, engine, 0);
    let target = vcall_object(c, object, 0x20, this, action)?;
    if target == 0 {
        return Ok(0);
    }
    let engine = rd(c, this, ENGINE);
    call(c, UI_SWITCH_STATE, &[addi(engine, 0x18), target])
}

/// Call slot `slot` of the table behind `object + 4` with `(this, action, object)`.
fn vcall_object(c: &mut Cpu, object: u64, slot: u32, this: u64, action: u64) -> R<u64> {
    vcall(c, object, 4, slot, &[this, action, object])
}

/// Action 6: online, a popup with the two buttons is built and pushed; offline, the engine's
/// object picks the state to switch to (when it answers one) and a sound table is cleared.
fn action_confirm(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let online = gp_word(c, GP_ONLINE) ^ 1;
    if online == 0 {
        let popup = call(c, NETFE_CREATE_POPUP, &[this])?;
        wr(c, popup, 0xbc, 2);
        let buttons = addi(popup, 0xbc);
        let title = call(c, STR_HASH, &[la(0x0046_0000, -0x268) as u64])?;
        wr(c, popup, 0xc0, 3);
        wr(c, popup, 0xc4, title);
        let first = call(c, STR_HASH, &[la(0x0046_0000, -0x2338) as u64])?;
        call(c, BR_POPUP_SET_BUTTON, &[buttons, 0, first])?;
        let second = call(c, STR_HASH, &[la(0x0046_0000, -0x328) as u64])?;
        call(c, BR_POPUP_SET_BUTTON, &[buttons, 1, second])?;
        wr(c, popup, 0x150, 0x838);
        wr(c, popup, 0x168, 1);
        return call(c, NETFE_PUSH_POPUP, &[this, popup]);
    }
    let engine = rd(c, this, ENGINE);
    let action = rd(c, widget, 0x18);
    let object = rd(c, engine, 0);
    let target = vcall(c, object, 4, 0x28, &[this, action, object])?;
    if target != 0 {
        let engine = rd(c, this, ENGINE);
        call(c, UI_SWITCH_STATE, &[addi(engine, 0x18), target])?;
    }
    call(c, MEM_SET, &[la(0x0053_0000, 0x8b8) as u64, 0, 0x20])
}

/// Action 9: online, the audio object is told the row and the widget's cell value; offline,
/// the row's default for the widget is dispatched as a row action.
fn action_row_cue(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let online = gp_word(c, GP_ONLINE) ^ 1;
    if online == 0 {
        let audio = gp_word(c, GP_AUDIO);
        let index = call(c, BR_FIND_ROW_INDEX, &[addi(this, br::ROW0 as i32), widget])?;
        let value = call(c, UI_CELL_QUERY, &[widget])?;
        return call(c, AUDIO_ROW_PLAY, &[audio, index, value]);
    }
    let row = rd(c, widget, 0x18);
    let address = add32(this, add32(mul34(row), br::ROW0 as u64));
    let index = call(c, BR_FIND_ROW_INDEX, &[address, widget])?;
    let table = rd(c, this, 0x738);
    let entry = c.lb(at(add32(table, index), 0));
    if entry == u64::MAX {
        return Ok(index);
    }
    let value = call(c, UI_CELL_QUERY, &[widget])?;
    call(c, BR_DISPATCH_ROW_ACTION, &[this, row, entry, value])
}

/// `cFEStateBraggingRights_OnWidgetNotify(this, widget, event)` (0x193cf8): the row of the
/// widget is found by its first word; events 5..9 answer `0x101`, `1`, `0`, `0x100`; event 5
/// (the cursor moved) plays the online row sound and recolours the row.
pub fn bragging_rights_on_widget_notify(c: &mut Cpu, this: u64, widget: u64, event: u64) -> R<u64> {
    let row0 = rd(c, this, br::ROW0);
    let (row, first) = if row0 == widget {
        (addi(this, br::ROW0 as i32), 1u64)
    } else {
        let row1 = rd(c, this, br::ROW1);
        let address = addi(this, br::ROW1 as i32);
        (if row1 ^ widget != 0 { 0 } else { address }, 0)
    };
    let index = sub32(event, 5);
    if index >= 5 {
        return Ok(0x101);
    }
    match index {
        0 => {
            let online = gp_word(c, GP_ONLINE) ^ 1;
            if online == 0 && first != 0 {
                let cue = c.lbu(at(widget, 0x95));
                let audio = gp_word(c, GP_AUDIO);
                call(c, AUDIO_CUE, &[audio, cue])?;
            }
            call(c, BR_UPDATE_ROW_COLORS, &[row])?;
            Ok(0x101)
        }
        1 => {
            let a = rd(c, this, br::FLAG_6F8);
            if a == 0 {
                return Ok(1);
            }
            let b = rd(c, this, br::FLAG_72C);
            Ok(if b != 0 { 0x101 } else { 1 })
        }
        2 => {
            let online = gp_word(c, GP_ONLINE) ^ 1;
            Ok(if online == 0 { 0 } else { 0x101 })
        }
        _ => Ok(0x100),
    }
}
pub fn bragging_rights_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, bragging_rights_on_widget_notify_a_entry)
}

fn bragging_rights_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(bragging_rights_on_widget_notify(
        c, this, widget, event,
    )?))
}

/// `cFEStateBraggingRights_v24(..)` (0x194138): online, the net state's slot; offline, 0.
pub fn bragging_rights_v24(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let online = gp_word(c, GP_ONLINE) ^ 1;
    if online == 0 {
        return call(c, NETFE_V24, &[a0, a1, a2, a3]);
    }
    Ok(0)
}
pub fn bragging_rights_v24_a(c: &mut Cpu) {
    adapt(c, bragging_rights_v24_a_entry)
}

fn bragging_rights_v24_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(bragging_rights_v24(c, a0, a1, a2, a3)?))
}

/// `cFEStateBraggingRights_OnChildEvent(this, child, ..)` (0x194168): offline the answer is the
/// flag xor one; online, the quit popup's id (`0x838`) goes to the quit handler, every other
/// child to the net state (the four lanes reach either untouched).
pub fn bragging_rights_on_child_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let online = gp_word(c, GP_ONLINE) ^ 1;
    if online != 0 {
        return Ok(online);
    }
    let id = rd(c, child, 0x18);
    if id == 0x838 {
        call(c, BR_ON_CHILD_EVENT_QUIT, &[this, child, a2, a3])
    } else {
        call(c, NETFE_ON_CHILD_EVENT, &[this, child, a2, a3])
    }
}
pub fn bragging_rights_on_child_event_a(c: &mut Cpu) {
    adapt(c, bragging_rights_on_child_event_a_entry)
}

fn bragging_rights_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(bragging_rights_on_child_event(
        c, this, child, a2, a3,
    )?))
}

/// `cFEStateBraggingRights_OnChildEventQuit(this, child, event, ..)` (0x194440): event 15 (the
/// quit confirmed) sounds the cue (when there is an audio object) and runs the quit handler;
/// every other event goes to the net state's handler.
pub fn bragging_rights_on_child_event_quit(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    event: u64,
    a3: u64,
) -> R<u64> {
    if event != 0xf {
        return call(c, NETFE_ON_CHILD_EVENT, &[this, a1, event, a3]);
    }
    let audio = gp_word(c, GP_AUDIO);
    if audio == 0 {
        return call(c, NETFE_QUIT_HANDLER, &[this, a1, event, a3]);
    }
    call(c, AUDIO_CUE_B, &[audio, 0xf9])?;
    call(c, NETFE_QUIT_HANDLER, &[this])
}
pub fn bragging_rights_on_child_event_quit_a(c: &mut Cpu) {
    adapt(c, bragging_rights_on_child_event_quit_a_entry)
}

fn bragging_rights_on_child_event_quit_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let event = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(bragging_rights_on_child_event_quit(
        c, this, a1, event, a3,
    )?))
}

// ---------------------------------------------------------------------------------------------
// cKeyboardPopup (ovstatetrophy.cpp).

const KB_SET_KEY_ENABLED: u32 = 0x001c_e3c8;
const BX_STRING_SET: u32 = 0x0031_84e8;
const UI_SET_STRING_ID: u32 = 0x003a_1000;

/// `cKeyboardPopup_SetStaticText(this, text, ..)` (0x1ccf00): without a screen the text goes to
/// the popup's own string at `+0x424` (the argument lanes reach the setter untouched); with one
/// it is set on the screen's static text object. Returns what the setter left in `v0`.
pub fn keyboard_popup_set_static_text(
    c: &mut Cpu,
    this: u64,
    text: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let screen = rd(c, this, SCREEN);
    if screen == 0 {
        return call(c, BX_STRING_SET, &[addi(this, 0x424), text, a2, a3]);
    }
    let widget = find_named(c, this, la(0x0046_0000, 0x6580))?;
    if widget == 0 {
        return Ok(0);
    }
    call(c, UI_SET_STRING, &[widget, text])
}
pub fn keyboard_popup_set_static_text_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_set_static_text_a_entry)
}

fn keyboard_popup_set_static_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(keyboard_popup_set_static_text(
        c, this, text, a2, a3,
    )?))
}

/// `cKeyboardPopup_SetFunctionKeysEnabled(this, enable)` (0x1ce468): the fourteen function keys
/// each get `SetKeyEnabled(this, key, enable, 2)`. Returns 0.
pub fn keyboard_popup_set_function_keys_enabled(c: &mut Cpu, this: u64, enable: u64) -> R<u64> {
    for key in 0..14u64 {
        call(c, KB_SET_KEY_ENABLED, &[this, key, enable, 2])?;
    }
    Ok(0)
}
pub fn keyboard_popup_set_function_keys_enabled_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_set_function_keys_enabled_a_entry)
}

fn keyboard_popup_set_function_keys_enabled_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let enable = a.d(1);
    Ok(Out::raw(keyboard_popup_set_function_keys_enabled(
        c, this, enable,
    )?))
}

// ---------------------------------------------------------------------------------------------
// cFEStatePeakRoom (ovstatelodge.cpp).

/// `StrHash(name)`, `CreateScreen(engine, this, hash, 0)` (the engine is read before the hash
/// call), the screen stored at `+0x40` and started when there is one: the `Init` of several
/// front-end states. Returns the last call's `v0`.
fn create_and_start_screen(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[name as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen == 0 {
        return Ok(screen);
    }
    call(c, START_SCREEN, &[screen, 0, 0])
}

const PEAK_INTERFACE_LEVEL: u32 = 0x0014_7488;
const PEAK_ENGINE_BYTE: u32 = 0x001a_1cd0;
const PEAK_QUERY: u32 = 0x0015_7bf0;
const PEAK_RECORD: u32 = 0x0015_6a90;
const PEAK_RECORD_ITEM: u32 = 0x0015_6ae0;
const UI_LOOKUP_ANIMATION_2: u32 = 0x0039_8380;
const UI_FIND_TEXT_ENTRY: u32 = 0x0039_7870;
const PEAK_UPDATE_HELP_TEXT: u32 = 0x001d_3ec8;
const PEAK_REFRESH_GOAL_LIST: u32 = 0x001d_3f80;
const TROPHY_COUNT_ENTRIES: u32 = 0x001c_e6f0;
const TROPHY_QUERY_REWARD: u32 = 0x001c_ed90;
const TROPHY_SET_EVENT_NAME: u32 = 0x001c_e758;

/// `cFEStatePeakRoom_ctor(this, a1, mode, a3)` (0x1d3780): the UI-state base constructor (the
/// four lanes reach it untouched), the state's table, the mode byte (`a2`, sign-extended from
/// 8 bits), the interface's level for that mode and the cleared widget tables. Returns `this`.
pub fn peak_room_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let mode = sx(a2 as u8 as i8 as i32 as u32);
    call(c, UISTATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, 0xc, 0x2c);
    wr(c, this, VTABLE, la(0x0047_0000, -0x6878) as u64);
    c.sb(at(this, 0x44), mode);
    let engine = rd(c, this, ENGINE);
    let first = rd(c, engine, 0);
    let value = call(c, PEAK_ENGINE_BYTE, &[first, mode])?;
    c.sb(at(this, 0x15), value);
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let iface = call(c, BE_GET_INTERFACE, &[instance, 1])?;
    let mode_byte = c.lb(at(this, 0x44));
    let level = call(c, PEAK_INTERFACE_LEVEL, &[iface, mode_byte])?;
    wr(c, this, 0xdc, level);
    wr(c, this, 0xe0, a3);
    for offset in [0x54u32, 0x50, 0x4c, 0x48] {
        wr(c, this, offset, 0);
    }
    for k in 0..5u32 {
        for base in [0x58u32, 0x6c, 0x80, 0x94, 0xa8, 0xbc] {
            wr(c, this, base + 4 * k, 0);
        }
    }
    wr(c, this, 0xd0, 0);
    Ok(this)
}
pub fn peak_room_ctor_a(c: &mut Cpu) {
    adapt(c, peak_room_ctor_a_entry)
}

fn peak_room_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(peak_room_ctor(c, this, a1, a2, a3)?))
}

/// `cFEStatePeakRoom_Init(this)` (0x1d3890): the screen of the state.
pub fn peak_room_init(c: &mut Cpu, this: u64) -> R<u64> {
    create_and_start_screen(c, this, la(0x0046_0000, 0x7648))
}
pub fn peak_room_init_a(c: &mut Cpu) {
    adapt(c, peak_room_init_a_entry)
}

fn peak_room_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(peak_room_init(c, this)?))
}

/// A widget whose name hash matches the string stored at `name_table + 4 * index` is filed
/// under `this + base + 4 * index`: the table walk of `OnWidgetCreated` (five rows of tables).
const PEAK_NAME_TABLES: [(u32, u32); 6] = [
    (0x0044_1588, 0x6c),
    (0x0044_1570, 0x58),
    (0x0044_1540, 0x80),
    (0x0044_1558, 0x94),
    (0x0044_15a0, 0xa8),
    (0x0044_15b8, 0xbc),
];

/// `cFEStatePeakRoom_OnWidgetCreated(this, widget)` (0x1d38f8): file a created widget by its
/// name hash: the title's text id by mode, the two item widgets, the table of button widgets
/// (each enabled by a query, else hidden), the goal rows (five rows of six widgets by name
/// tables, shown or hidden later) and the others. Returns what the last step left in `v0`.
pub fn peak_room_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let hash = rd(c, widget, 0x38);
    let named = call(c, STR_HASH, &[la(0x0046_0000, 0x6e60) as u64])?;
    if hash == named {
        let mode = rd(c, this, 0xe0);
        let name = if mode == 2 {
            la(0x0046_0000, 0x7658)
        } else if mode == 1 {
            la(0x0046_0000, 0x7668)
        } else {
            la(0x0046_0000, 0x7678)
        };
        let id = call(c, STR_HASH, &[name as u64])?;
        call(c, UI_SET_STRING_ID, &[widget, id])?;
    }
    for (name, field) in [
        (la(0x004a_0000, 0x1fa8), 0xd4u32),
        (la(0x004a_0000, 0x1fb0), 0xd8),
    ] {
        let named = call(c, STR_HASH, &[name as u64])?;
        if hash == named {
            let value = rd(c, widget, 0x7c);
            wr(c, this, field, value);
            return Ok(value);
        }
    }
    let named = call(c, STR_HASH, &[la(0x0046_0000, 0x488) as u64])?;
    if hash != named {
        return peak_room_file_widget(c, this, widget, hash);
    }
    wr(c, this, 0xd0, widget);
    wcall(c, widget, WIDGET_SET_VISIBLE, &[0])
}
pub fn peak_room_on_widget_created_a(c: &mut Cpu) {
    adapt(c, peak_room_on_widget_created_a_entry)
}

fn peak_room_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(peak_room_on_widget_created(c, this, widget)?))
}

/// The tail of `OnWidgetCreated` for a widget none of the singletons names: the four
/// button/text pairs (`S5` = button), then the goal rows.
fn peak_room_file_widget(c: &mut Cpu, this: u64, widget: u64, hash: u64) -> R<u64> {
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let iface = call(c, BE_GET_INTERFACE, &[instance, 0xd])?;
    for slot in 0..4u64 {
        let name = c.lw(la(0x0044_0000, 0x15f0) + 4 * slot as u32);
        let named = call(c, STR_HASH, &[name])?;
        if hash == named {
            let cell = addi(this, 0x48 + 4 * slot as i32);
            wr(c, cell, 0, widget);
            let a1 = c.lb(at(this, 0x44));
            let a2 = rd(c, this, 0xdc);
            let a3 = rd(c, this, 0xe0);
            let enabled = call(c, PEAK_QUERY, &[iface, a1, a2, a3, slot])?;
            if enabled == 0 {
                let w = rd(c, cell, 0);
                return show_widget(c, w, 0);
            }
            return peak_room_unlock(c, this, cell, iface, slot);
        }
        let name = c.lw(la(0x0044_0000, 0x15e0) + 4 * slot as u32);
        let named = call(c, STR_HASH, &[name])?;
        if hash == named {
            wr(c, widget, 0x18, slot);
            return Ok(named);
        }
    }
    for index in 0..5u32 {
        for (table, base) in PEAK_NAME_TABLES {
            let name = c.lw(table + 4 * index);
            let named = call(c, STR_HASH, &[name])?;
            if hash == named {
                let slot = addi(this, (base + 4 * index) as i32);
                wr(c, slot, 0, widget);
                wcall(c, widget, WIDGET_SET_VISIBLE, &[0])?;
                let result = c.g[V0][0];
                wr(c, widget, 0x18, index as u64);
                return Ok(result);
            }
        }
    }
    Ok(0)
}

/// An enabled button widget: its text comes from the interface's record for the current mode.
fn peak_room_unlock(c: &mut Cpu, this: u64, cell: u64, iface: u64, slot: u64) -> R<u64> {
    let mode = rd(c, this, 0xe0);
    let record = call(c, PEAK_RECORD, &[iface, mode, slot])?;
    let text = rd(c, record, 8);
    let engine = rd(c, this, ENGINE);
    let id = call(c, STR_HASH, &[text])?;
    let entry = call(c, UI_LOOKUP_ANIMATION_2, &[addi(engine, 0x58), id])?;
    let widget = rd(c, cell, 0);
    wr(c, widget, 0x7c, entry);
    wr(c, widget, 0x78, u64::MAX);
    Ok(entry)
}

/// A virtual call on a widget's slot `0x48` (show or hide) with the widget live in `a2`.
fn show_widget(c: &mut Cpu, widget: u64, flag: u64) -> R<u64> {
    wcall(c, widget, WIDGET_SET_VISIBLE, &[flag, widget])
}

/// `cFEStatePeakRoom_OnActivate(this, ..)` (0x1d3c60): the UI-state activation, the four lanes
/// untouched.
pub fn peak_room_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_ON_ACTIVATE, &[this, a1, a2, a3])
}
pub fn peak_room_on_activate_a(c: &mut Cpu) {
    adapt(c, peak_room_on_activate_a_entry)
}

fn peak_room_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(peak_room_on_activate(c, this, a1, a2, a3)?))
}

/// `cFEStatePeakRoom_OnWidgetAction(this, widget, action)` (0x1d3c80): without a widget `v0` is
/// left as the caller had it. Action 1 refreshes the help text and the goal list; 5 and 6 (the
/// per-widget and the all-widgets form) ask the engine's object for the next state and switch to
/// it; every other action answers 1 (below 6) or 6.
pub fn peak_room_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if action == 5 {
        let instance = call(c, BE_GET_INSTANCE, &[])?;
        let iface = call(c, BE_GET_INTERFACE, &[instance, 0xd])?;
        let a1 = c.lb(at(this, 0x44));
        let a2 = rd(c, this, 0xdc);
        let a3 = rd(c, this, 0xe0);
        let value = rd(c, widget, 0x18);
        let granted = call(c, PEAK_QUERY, &[iface, a1, a2, a3, value])?;
        if granted == 0 {
            return Ok(Some(0));
        }
        let engine = rd(c, this, ENGINE);
        let mode = rd(c, this, 0xe0);
        let value = rd(c, widget, 0x18);
        let object = rd(c, engine, 0);
        let packed = sx((mode as u32) << 16) | value;
        let target = vcall(c, object, 4, 0x20, &[this, packed, object])?;
        let engine = rd(c, this, ENGINE);
        return Ok(Some(call(
            c,
            UI_SWITCH_STATE,
            &[addi(engine, 0x18), target],
        )?));
    }
    if action == 6 {
        let mode = rd(c, this, 0xe0);
        let value = rd(c, widget, 0x18);
        let packed = sx((mode as u32) << 16) | value;
        for slot in 0..4u32 {
            let w = rd(c, this, 0x48 + 4 * slot);
            if w != 0 {
                show_widget(c, w, 0)?;
            }
        }
        let engine = rd(c, this, ENGINE);
        let object = rd(c, engine, 0);
        let target = vcall(c, object, 4, 0x28, &[this, packed, object])?;
        if target == 0 {
            return Ok(Some(0));
        }
        let engine = rd(c, this, ENGINE);
        return Ok(Some(call(
            c,
            UI_SWITCH_STATE,
            &[addi(engine, 0x18), target],
        )?));
    }
    if action == 1 {
        let value = rd(c, widget, 0x18);
        call(c, PEAK_UPDATE_HELP_TEXT, &[this, value])?;
        let value = rd(c, widget, 0x18);
        return Ok(Some(call(c, PEAK_REFRESH_GOAL_LIST, &[this, value])?));
    }
    Ok(Some(if action < 6 { 1 } else { 6 }))
}
pub fn peak_room_on_widget_action_a(c: &mut Cpu) {
    adapt(c, peak_room_on_widget_action_a_entry)
}

fn peak_room_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(peak_room_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

/// `cFEStatePeakRoom_OnWidgetNotify(this, widget, event, a3)` (0x1d3e08): events 6 asks the
/// interface whether the entry named by the widget is available (answering `0x10` for no,
/// `0x101` for yes); events 8 and 9 answer `0x100`, the rest `0x101`.
pub fn peak_room_on_widget_notify(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    event: u64,
    a3: u64,
) -> R<u64> {
    if event != 6 {
        if !(6..10).contains(&event) {
            return Ok(0x101);
        }
        return Ok(if event < 8 { 0x101 } else { 0x100 });
    }
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let iface = call(c, BE_GET_INTERFACE, &[instance, 0xd])?;
    let entry = call(c, UI_FIND_TEXT_ENTRY, &[addi(widget, 0x74), a3])?;
    let a3 = rd(c, this, 0xe0);
    let value = rd(c, entry, 0x18);
    let a1 = c.lb(at(this, 0x44));
    let a2 = rd(c, this, 0xdc);
    let granted = call(c, PEAK_QUERY, &[iface, a1, a2, a3, value])?;
    Ok(if granted == 0 { 0x10 } else { 0x101 })
}
pub fn peak_room_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, peak_room_on_widget_notify_a_entry)
}

fn peak_room_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let event = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(peak_room_on_widget_notify(
        c, this, widget, event, a3,
    )?))
}

/// `cFEStatePeakRoom_UpdateHelpText(this, value)` (0x1d3ec8): the help-text widget (`+0xd0`)
/// shows the text id for "available" or not, and is made visible.
pub fn peak_room_update_help_text(c: &mut Cpu, this: u64, value: u64) -> R<u64> {
    let widget = rd(c, this, 0xd0);
    if widget == 0 {
        return Ok(widget);
    }
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let iface = call(c, BE_GET_INTERFACE, &[instance, 0xd])?;
    let a1 = c.lb(at(this, 0x44));
    let a2 = rd(c, this, 0xdc);
    let a3 = rd(c, this, 0xe0);
    let available = call(c, PEAK_QUERY, &[iface, a1, a2, a3, value])?;
    let name = if available == 0 {
        la(0x0046_0000, 0x76a0)
    } else {
        la(0x0046_0000, 0x7688)
    };
    let id = call(c, STR_HASH, &[name as u64])?;
    let target = rd(c, this, 0xd0);
    call(c, UI_SET_STRING_ID, &[target, id])?;
    let target = rd(c, this, 0xd0);
    show_widget(c, target, 1)
}
pub fn peak_room_update_help_text_a(c: &mut Cpu) {
    adapt(c, peak_room_update_help_text_a_entry)
}

fn peak_room_update_help_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let value = a.d(1);
    Ok(Out::raw(peak_room_update_help_text(c, this, value)?))
}

/// The six widget groups of the goal list (five widgets each): the item, name, reward, price,
/// lock and button columns.
const PEAK_GROUPS: [u32; 6] = [0x58, 0x6c, 0x80, 0x94, 0xa8, 0xbc];

/// `cFEStatePeakRoom_RefreshGoalList(this, value)` (0x1d3f80): hide every goal widget, then for
/// each of the trophy room's entries for `value` fill and show its row: the event name, the
/// reward (or only the lock marker when there is none) and the item's animation.
pub fn peak_room_refresh_goal_list(c: &mut Cpu, this: u64, value: u64) -> R<u64> {
    let mode = rd(c, this, 0xe0);
    let count = sx(call(c, TROPHY_COUNT_ENTRIES, &[mode, value])? as u32);
    for k in 0..5u32 {
        for group in PEAK_GROUPS {
            let widget = rd(c, this, group + 4 * k);
            show_widget(c, widget, 0)?;
        }
    }
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let iface = call(c, BE_GET_INTERFACE, &[instance, 0xd])?;
    if (count as i64) <= 0 {
        return Ok(count);
    }
    // The old body spilled `value` to its frame and reloaded the word: the later calls get its
    // sign-extended low word.
    let value = sx(value as u32);
    let mut k = 0u32;
    while (k as i64) < count as i64 {
        let a0 = c.lb(at(this, 0x44));
        let a1 = rd(c, this, 0xdc);
        let a2 = rd(c, this, 0xe0);
        let reward = call(c, TROPHY_QUERY_REWARD, &[a0, a1, a2, value, k as u64])?;
        let name_widget = rd(c, this, 0x80 + 4 * k);
        let mode = rd(c, this, 0xe0);
        call(
            c,
            TROPHY_SET_EVENT_NAME,
            &[name_widget, mode, value, k as u64],
        )?;
        for group in [0x80u32, 0x94, 0x6c] {
            let widget = rd(c, this, group + 4 * k);
            show_widget(c, widget, 1)?;
        }
        if reward == u64::MAX {
            let widget = rd(c, this, 0xbc + 4 * k);
            show_widget(c, widget, 1)?;
        } else {
            let record = call(c, PEAK_RECORD_ITEM, &[iface, value, reward])?;
            let text = rd(c, record, 8);
            let engine = rd(c, this, ENGINE);
            let hash = call(c, STR_HASH, &[text])?;
            let entry = call(c, UI_LOOKUP_ANIMATION_2, &[addi(engine, 0x58), hash])?;
            let item = rd(c, this, 0x58 + 4 * k);
            wr(c, item, 0x7c, entry);
            wr(c, item, 0x78, u64::MAX);
            let item = rd(c, this, 0x58 + 4 * k);
            show_widget(c, item, 1)?;
            let widget = rd(c, this, 0xa8 + 4 * k);
            show_widget(c, widget, 1)?;
        }
        k += 1;
    }
    Ok(0)
}
pub fn peak_room_refresh_goal_list_a(c: &mut Cpu) {
    adapt(c, peak_room_refresh_goal_list_a_entry)
}

fn peak_room_refresh_goal_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let value = a.d(1);
    Ok(Out::raw(peak_room_refresh_goal_list(c, this, value)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateNetHelpPopup (festatenethelppopup.cpp).

const UI_ENGINE_SHOW: u32 = 0x0039_f190;
const NET_HELP_BUILD_BODY_TEXT: u32 = 0x001d_a110;
const FLOAT_QUERY: u32 = 0x0032_0bf0;
const WSTRLEN: u32 = 0x003d_bca0;
const WSTRCAT: u32 = 0x002c_2688;
const MEM_ALLOC_ALIGNED: u32 = 0x0031_7e30;
const MEM_FREE: u32 = 0x0031_7e98;
const UI_SET_TEXT_BUFFER_WIDGET: u32 = 0x003a_0d00;
/// The empty string widgets are cleared with.
const EMPTY_STRING: u32 = 0x004a_1408;

/// `cFEStateNetHelpPopup_Init(this)` (0x1d9db8): the popup's screen.
pub fn net_help_popup_init(c: &mut Cpu, this: u64) -> R<u64> {
    create_and_start_screen(c, this, la(0x0046_0000, 0x79a0))
}
pub fn net_help_popup_init_a(c: &mut Cpu) {
    adapt(c, net_help_popup_init_a_entry)
}

fn net_help_popup_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(net_help_popup_init(c, this)?))
}

/// `cFEStateNetHelpPopup_v24(this, a1, a2)` (0x1d9e20): with a title text (`+0x50`) and a
/// parent (`+0x20`) the parent's slot `0xc0` is called with the two lanes and the parent in
/// `a3`; otherwise 0.
pub fn net_help_popup_v24(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> R<u64> {
    let title = rd(c, this, 0x50);
    if title == 0 {
        return Ok(0);
    }
    let parent = rd(c, this, 0x20);
    if parent == 0 {
        return Ok(0);
    }
    vcall(c, parent, VTABLE, 0xc0, &[a1, a2, parent])
}
pub fn net_help_popup_v24_a(c: &mut Cpu) {
    adapt(c, net_help_popup_v24_a_entry)
}

fn net_help_popup_v24_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(net_help_popup_v24(c, this, a1, a2)?))
}

/// `cFEStateNetHelpPopup_Update(this)` (0x1d9e68): when either of the two players' controller
/// objects is attached to a pad and the float query on it is nonzero, nothing happens;
/// otherwise the popup closes (the engine's item `+0x18` gets 1). Returns the application's
/// word when a query was nonzero, else what the close left.
pub fn net_help_popup_update(c: &mut Cpu, this: u64) -> R<u64> {
    use crate::ps2f::FpuF32;
    let mut pressed = false;
    for index in 0..2u64 {
        let app = gp_word(c, GP_APP);
        let player = rd(c, add32(app, index << 2), 0xb0);
        // The player's pad (`cInput::Pad`) has buttons.
        let pad = rd(c, player, 0) as u32;
        let attached = pad != 0 && ssx3_game_input::pad::read(c, pad, |p| p.count != 0);
        if attached {
            call(c, FLOAT_QUERY, &[player, 0x99])?;
            if !FpuF32(c.f[0]).eq_s(FpuF32(0)) {
                pressed = true;
            }
        }
    }
    if pressed {
        return Ok(gp_word(c, GP_APP));
    }
    let engine = rd(c, this, ENGINE);
    call(c, UI_ENGINE_SHOW, &[addi(engine, 0x18), 1])
}
pub fn net_help_popup_update_a(c: &mut Cpu) {
    adapt(c, net_help_popup_update_a_entry)
}

fn net_help_popup_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(net_help_popup_update(c, this)?))
}

/// `cFEStateNetHelpPopup_HandleInput` (0x1d9f30): answers 1.
pub fn net_help_popup_handle_input(_c: &mut Cpu) -> u64 {
    1
}
pub fn net_help_popup_handle_input_a(c: &mut Cpu) {
    adapt(c, net_help_popup_handle_input_a_entry)
}

fn net_help_popup_handle_input_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(net_help_popup_handle_input(c)))
}

/// `cFEStateNetHelpPopup_OnWidgetCreated(this, widget)` (0x1d9f38): file the widget by its name
/// hash (the three text widgets also get the `0x80` flag; the others are single slots) or, for
/// "TextOption0".."TextOption6", in the button table at `+0xb4`.
pub fn net_help_popup_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let first = rd(c, widget, 0x38);
    for (name, field) in [
        (la(0x0046_0000, 0x79b0), 0xa8u32),
        (la(0x004a_0000, 0x2040), 0xac),
        (la(0x0046_0000, 0x79c0), 0xb0),
    ] {
        let named = call(c, STR_HASH, &[name as u64])?;
        if first == named {
            wr(c, this, field, widget);
            let flags = rd(c, widget, 0x14) | 0x80;
            wr(c, widget, 0x14, flags);
            return Ok(flags);
        }
    }
    for (name, field) in [
        (la(0x004a_0000, 0x2048), 0xd0u32),
        (la(0x0046_0000, 0x79d0), 0xd4),
        (la(0x0046_0000, 0x79e0), 0xd8),
        (la(0x0046_0000, 0x79f0), 0xdc),
        (la(0x0046_0000, 0x7a00), 0xe0),
        (la(0x004a_0000, 0x2050), 0xe8),
        (la(0x004a_0000, 0x2058), 0xe4),
        (la(0x004a_0000, 0x2060), 0xf0),
        (la(0x004a_0000, 0x2068), 0xec),
    ] {
        let hash = rd(c, widget, 0x38);
        let named = call(c, STR_HASH, &[name as u64])?;
        if hash == named {
            wr(c, this, field, widget);
            return Ok(named);
        }
    }
    for index in 0..7u32 {
        let name = format!("TextOption{index}");
        let named = hash_name(name.as_bytes());
        if first == named {
            wr(c, this, 0xb4 + 4 * index, widget);
            return Ok(named);
        }
    }
    Ok(0)
}
pub fn net_help_popup_on_widget_created_a(c: &mut Cpu) {
    adapt(c, net_help_popup_on_widget_created_a_entry)
}

fn net_help_popup_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(net_help_popup_on_widget_created(c, this, widget)?))
}

/// `cFEStateNetHelpPopup_BuildBodyText(this)` (0x1da110): the body widget's text is the
/// concatenation (as wide strings) of the localised strings for up to three text ids from
/// `+0x58` (stopping at the first empty one), in a buffer allocated for it and freed again.
pub fn net_help_popup_build_body_text(c: &mut Cpu, this: u64) -> R<u64> {
    let mut strings = [0u64; 3];
    let mut count = 0u64;
    let mut length = 0u64;
    let mut index = 0u32;
    loop {
        let id = rd(c, this, 0x58 + 4 * index);
        let app = gp_word(c, GP_APP);
        if id == 0 {
            break;
        }
        count += 1;
        index += 1;
        let locale = rd(c, app, 0x8c);
        let text = vcall(c, locale, 4, 0x20, &[id])?;
        strings[(count - 1) as usize] = sx(text as u32);
        let size = call(c, WSTRLEN, &[text])?;
        length = add32(add32(length, 1), size);
        if (count as i64) >= 3 {
            break;
        }
    }
    let mut buffer = 0u64;
    if (length as i64) > 0 {
        buffer = call(
            c,
            MEM_ALLOC_ALIGNED,
            &[
                sx((length as u32) << 1),
                la(0x0046_0000, 0x1a70) as u64,
                0x100,
                0,
            ],
        )?;
        c.sh(at(buffer, 0), 0);
        let mut at_string = 0usize;
        let mut remaining = count;
        if (count as i64) > 0 {
            while remaining != 0 {
                call(c, WSTRCAT, &[buffer, strings[at_string]])?;
                at_string += 1;
                remaining -= 1;
            }
        }
    }
    let widget = rd(c, this, 0xac);
    let result = call(c, UI_SET_TEXT_BUFFER_WIDGET, &[widget, buffer])?;
    if buffer == 0 {
        return Ok(result);
    }
    call(c, MEM_FREE, &[buffer])
}
pub fn net_help_popup_build_body_text_a(c: &mut Cpu) {
    adapt(c, net_help_popup_build_body_text_a_entry)
}

fn net_help_popup_build_body_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(net_help_popup_build_body_text(c, this)?))
}

/// `cFEStateNetHelpPopup_TransitionIn(this, show)` (0x1da238): when shown, the title, body and
/// footer texts are set (or cleared when their ids are 0), the nine widgets of the button group
/// hidden, then the buttons (`+0x48` of them) shown with their help text and shifted down by
/// 22 per row, the rest hidden. Returns 1.
pub fn net_help_popup_transition_in(c: &mut Cpu, this: u64, show: u64) -> R<u64> {
    use crate::ps2f::FpuF32;
    if show == 0 {
        return Ok(1);
    }
    let id = rd(c, this, 0x54);
    let title = rd(c, this, 0xa8);
    if id == 0 {
        call(c, UI_SET_STRING, &[title, EMPTY_STRING as u64])?;
    } else {
        call(c, UI_SET_STRING_ID, &[title, id])?;
    }
    let body = rd(c, this, 0x58);
    if body != 0 {
        call(c, NET_HELP_BUILD_BODY_TEXT, &[this])?;
    } else {
        let widget = rd(c, this, 0xac);
        call(c, UI_SET_STRING, &[widget, EMPTY_STRING as u64])?;
    }
    let footer = rd(c, this, 0x64);
    let widget = rd(c, this, 0xb0);
    if footer == 0 {
        call(c, UI_SET_STRING, &[widget, EMPTY_STRING as u64])?;
    } else {
        call(c, UI_SET_STRING_ID, &[widget, footer])?;
    }
    let group = addi(this, 0xd0);
    for k in 0..9u32 {
        let widget = rd(c, group, 4 * k);
        show_widget(c, widget, 0)?;
    }
    for k in 0..7u32 {
        let count = rd(c, this, 0x48);
        let button = rd(c, this, 0xb4 + 4 * k);
        if (k as i64) < count as i64 {
            show_widget(c, button, 1)?;
            let help = rd(c, this, 0x84 + 4 * k);
            let w = rd(c, add32(group, sx((help as u32) << 2)), 0);
            let (receiver, target) = vslot(c, w, VTABLE, WIDGET_SET_VISIBLE);
            call(c, target, &[receiver, 1, sx(target), w])?;
            let help = rd(c, this, 0x84 + 4 * k);
            let w = rd(c, add32(group, sx((help as u32) << 2)), 0);
            let shift = FpuF32::from_i32(k as i32) * FpuF32(0x41b0_0000);
            let y = c.lw(at(w, 0x48)) as u32;
            let moved = FpuF32(y) + shift;
            wr(c, w, 0x48, moved.0 as u64);
            let text = rd(c, this, 0x68 + 4 * k);
            let button = rd(c, this, 0xb4 + 4 * k);
            if text == 0 {
                call(c, UI_SET_STRING, &[button, EMPTY_STRING as u64])?;
            } else {
                call(c, UI_SET_STRING_ID, &[button, text])?;
            }
        } else {
            show_widget(c, button, 0)?;
        }
    }
    Ok(1)
}
pub fn net_help_popup_transition_in_a(c: &mut Cpu) {
    adapt(c, net_help_popup_transition_in_a_entry)
}

fn net_help_popup_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let show = a.d(1);
    Ok(Out::raw(net_help_popup_transition_in(c, this, show)?))
}

/// `cFEStateNetHelpPopup_OnWidgetAction(this, widget, action)` (0x1da478): action 6 closes the
/// popup (the engine's item `+0x18` gets 1); any other action leaves 6 in `v0`.
pub fn net_help_popup_on_widget_action(c: &mut Cpu, this: u64, action: u64) -> R<u64> {
    if action != 6 {
        return Ok(6);
    }
    let engine = rd(c, this, ENGINE);
    call(c, UI_ENGINE_SHOW, &[addi(engine, 0x18), 1])
}
pub fn net_help_popup_on_widget_action_a(c: &mut Cpu) {
    adapt(c, net_help_popup_on_widget_action_a_entry)
}

fn net_help_popup_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let action = a.d(2);
    Ok(Out::raw(net_help_popup_on_widget_action(c, this, action)?))
}

/// `cFEStateNetHelpPopup_ClearFields(this)` (0x1da4a8): the text and button tables cleared
/// (the help indices to -1). Leaves `this + 0x84` in `v0`.
pub fn net_help_popup_clear_fields(c: &mut Cpu, this: u64) -> u64 {
    wr(c, this, 0x48, 0);
    wr(c, this, 0x54, 0);
    for offset in [0x60u32, 0x5c, 0x58] {
        wr(c, this, offset, 0);
    }
    wr(c, this, 0x64, 0);
    for k in 0..7u32 {
        wr(c, this, 0x68 + 4 * k, 0);
        wr(c, this, 0x84 + 4 * k, u64::MAX);
    }
    addi(this, 0x84)
}
pub fn net_help_popup_clear_fields_a(c: &mut Cpu) {
    adapt(c, net_help_popup_clear_fields_a_entry)
}

fn net_help_popup_clear_fields_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(net_help_popup_clear_fields(c, this)))
}

/// `cFEStateNetHelpPopup_SetButtonHelp(this, index, text, help)` (0x1da510): the button's text id
/// at `+0x68` and help index at `+0x84`. Leaves the slot's base address in `v0`.
pub fn net_help_popup_set_button_help(
    c: &mut Cpu,
    this: u64,
    index: u64,
    text: u64,
    help: u64,
) -> u64 {
    let base = add32(this, sx((index as u32) << 2));
    wr(c, base, 0x68, text);
    wr(c, base, 0x84, help);
    base
}
pub fn net_help_popup_set_button_help_a(c: &mut Cpu) {
    adapt(c, net_help_popup_set_button_help_a_entry)
}

fn net_help_popup_set_button_help_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    let text = a.d(2);
    let help = a.d(3);
    Ok(Out::raw(net_help_popup_set_button_help(
        c, this, index, text, help,
    )))
}

/// `cFEStateNetHelpPopup_SetNumButtons(this, count)` (0x1da528): stores the count; `v0` untouched.
pub fn net_help_popup_set_num_buttons(c: &mut Cpu, this: u64, count: u64) {
    wr(c, this, 0x48, count);
}

/// `cFEStateNetHelpPopup_SetBodyText(this, index, text)` (0x1da530): body text id `index`;
/// `v0` untouched.
pub fn net_help_popup_set_body_text(c: &mut Cpu, this: u64, index: u64, text: u64) {
    let base = add32(this, sx((index as u32) << 2));
    wr(c, base, 0x58, text);
}

pub fn net_help_popup_set_num_buttons_a(c: &mut Cpu) {
    let (this, count) = (abi::arg64(c, 0), abi::arg64(c, 1));
    net_help_popup_set_num_buttons(c, this, count);
    abi::ret(c);
}

pub fn net_help_popup_set_body_text_a(c: &mut Cpu) {
    let (this, index, text) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    net_help_popup_set_body_text(c, this, index, text);
    abi::ret(c);
}

// ---------------------------------------------------------------------------------------------
// FE_FormatMinSec, SSXAudioSystem_ResumeGameAudio, OVScreenPDATemplate (ovtemplatedialog.cpp).

const SPRINTF: u32 = 0x0041_7828;
const FLOAT_TO_INT: u32 = 0x0041_3af8;
const FORMAT_BUFFER: u32 = 0x004c_6848;
const BE_INTERFACE_LOCALE: u64 = 4;

/// `FE_FormatMinSec(seconds)` (0x20a1a8): "m:ss" of a count of seconds into the shared buffer at
/// `0x4c6848`, in one of two formats picked by the clock-format field (bits 22..24) of the
/// locale table's first word; each number goes through the float-to-int helper. The old body
/// copied the locale table to its stack and read the word back from the copy. Returns the buffer.
pub fn fe_format_min_sec(c: &mut Cpu, seconds: u64) -> R<u64> {
    use crate::ps2f::FpuF32;
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[instance, BE_INTERFACE_LOCALE])?;
    let value = seconds as u32 as i32;
    let minutes = value / 60;
    let rest = value % 60;
    let word = c.lw(0x0053_5610) as u32;
    let mode = (word >> 22) & 7;
    let format = match mode {
        0 | 2 => Some(la(0x0047_0000, 0x19f0)),
        1 | 3 => Some(la(0x0047_0000, 0x1a00)),
        _ => None,
    };
    if let Some(format) = format {
        c.f[12] = FpuF32::from_i32(minutes).0;
        let first = call(c, FLOAT_TO_INT, &[])?;
        c.f[12] = FpuF32::from_i32(rest).0;
        let second = call(c, FLOAT_TO_INT, &[])?;
        call(
            c,
            SPRINTF,
            &[FORMAT_BUFFER as u64, format as u64, first, second],
        )?;
    }
    Ok(FORMAT_BUFFER as u64)
}
pub fn fe_format_min_sec_a(c: &mut Cpu) {
    adapt(c, fe_format_min_sec_a_entry)
}

fn fe_format_min_sec_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let seconds = a.d(0);
    Ok(Out::raw(fe_format_min_sec(c, seconds)?))
}

/// `SSXAudioSystem_ResumeGameAudio(this)` (0x289bb8): when the game audio is paused (`+0x5fb4`)
/// the music player resumes, the audio system resumes and the flag clears; a second pause flag
/// (`+0x5828`) also resumes the sound group and its manager. Returns what the last call left (or
/// the flag read).
pub fn audio_system_resume_game_audio(c: &mut Cpu, this: u64) -> R<u64> {
    let paused = read_audio(c, this as u32, |a| sx(a.audio_paused as u32));
    if paused == 0 {
        return Ok(paused);
    }
    call(c, 0x002b_3a98, &[addi(this, 0x118)])?;
    call(c, 0x0029_ce70, &[this])?;
    let second = read_audio(c, this as u32, |a| sx(a.stop_speech_on_resume as u32));
    with_audio(c, this as u32, |a| a.audio_paused = 0);
    if second == 0 {
        return Ok(second);
    }
    call(c, 0x002b_11b0, &[addi(this, 0x5560), 0])?;
    let result = call(c, 0x002a_4550, &[this])?;
    with_audio(c, this as u32, |a| a.stop_speech_on_resume = 0);
    Ok(result)
}
pub fn audio_system_resume_game_audio_a(c: &mut Cpu) {
    adapt(c, audio_system_resume_game_audio_a_entry)
}

fn audio_system_resume_game_audio_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(audio_system_resume_game_audio(c, this)?))
}

/// `gp - 0x9e4`: the pause-menu template screen singleton.
const GP_PDA_TEMPLATE: i32 = -0x9e4;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const UI_ENGINE_PUSH_POPUP: u32 = 0x0039_f238;
const UI_LIST_UNLINK: u32 = 0x0039_7740;
const UISTATE_DTOR: u32 = 0x0039_e390;

/// `OVScreenPDATemplate_Open()` (0x20d110): once, build the template screen (a `0x48` byte object
/// for the player's engine, its state table installed) and push it on the engine's popup list.
pub fn ov_pda_template_open(c: &mut Cpu) -> R<u64> {
    let existing = gp_word(c, GP_PDA_TEMPLATE);
    if existing != 0 {
        return Ok(existing);
    }
    let app = gp_word(c, GP_APP);
    let player = rd(c, app, 0x84);
    let engine = sx(c.read_object::<GameModule, _>(player as u32, |g| g.ui_engine));
    let object = call(
        c,
        MEM_ALLOC_NAMED,
        &[0x48, la(0x0047_0000, 0x1a10) as u64, 0x100, 0],
    )?;
    call(c, UISTATE_CTOR, &[object, engine])?;
    wr(c, object, VTABLE, la(0x0047_0000, 0x43f0) as u64);
    gp_set(c, GP_PDA_TEMPLATE, object);
    call(c, UI_ENGINE_PUSH_POPUP, &[addi(engine, 0x18), object])
}
pub fn ov_pda_template_open_a(c: &mut Cpu) {
    adapt(c, ov_pda_template_open_a_entry)
}

fn ov_pda_template_open_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(ov_pda_template_open(c)?))
}

/// `OVScreenPDATemplate_Close()` (0x20d190): unlink and destroy the template screen if it
/// exists (its destructor with flag 3) and clear the singleton. `v0` is left alone when there
/// was none.
pub fn ov_pda_template_close(c: &mut Cpu) -> R<Option<u64>> {
    let popup = gp_word(c, GP_PDA_TEMPLATE);
    let mut result = None;
    if popup != 0 {
        let unlinked = call(c, UI_LIST_UNLINK, &[popup])?;
        result = Some(unlinked);
        let again = gp_word(c, GP_PDA_TEMPLATE);
        if again != 0 {
            result = Some(vcall(c, again, VTABLE, 8, &[3, again])?);
        }
    }
    gp_set(c, GP_PDA_TEMPLATE, 0);
    Ok(result)
}
pub fn ov_pda_template_close_a(c: &mut Cpu) {
    adapt(c, ov_pda_template_close_a_entry)
}

fn ov_pda_template_close_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(ov_pda_template_close(c)?.map_or(Out::VOID, Out::raw))
}

/// `OVScreenPDATemplate_dtor(this, flags, ..)` (0x21ca88): the UI-state destructor, the four
/// lanes untouched.
pub fn ov_pda_template_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_DTOR, &[this, a1, a2, a3])
}
pub fn ov_pda_template_dtor_a(c: &mut Cpu) {
    adapt(c, ov_pda_template_dtor_a_entry)
}

fn ov_pda_template_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_pda_template_dtor(c, this, a1, a2, a3)?))
}

/// `OVScreenPDATemplate_ctor(this, ..)` (0x21caa8): the UI-state constructor (four lanes
/// untouched), the template's table. Returns `this`.
pub fn ov_pda_template_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, VTABLE, la(0x0047_0000, 0x43f0) as u64);
    Ok(this)
}
pub fn ov_pda_template_ctor_a(c: &mut Cpu) {
    adapt(c, ov_pda_template_ctor_a_entry)
}

fn ov_pda_template_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_pda_template_ctor(c, this, a1, a2, a3)?))
}

/// `OVScreenPDATemplate_Init(this)` (0x20a778): open the template's two pictures (the first is
/// kept at `+0x40` and shown at frame 0, the second shown at frame 1), then label the first
/// picture's text row: the localised format of the row's text id, filled with
/// `-10 - (counter / 3600) % 15` and `0x43`, set as the row's wide string.
///
/// The old body formatted into a 48-unit buffer on its own stack frame; the formatted text is a
/// Rust value here, handed to the owned `UIText_SetWideString`.
pub fn ov_screen_pda_template_init(c: &mut Cpu, this: u64) -> R<()> {
    wr(c, this, 0xc, 0x29);
    for (name, frame, keep) in [
        (la(0x0047_0000, 0x1a10), 0u64, true),
        (la(0x004a_0000, 0x2718), 1, false),
    ] {
        let engine = rd(c, this, ENGINE);
        let hash = call(c, STR_HASH, &[name as u64])?;
        let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
        if keep {
            wr(c, this, SCREEN, screen);
        }
        if screen != 0 {
            call(c, START_SCREEN, &[screen, 0, frame])?;
        }
    }
    let hash = call(c, STR_HASH, &[la(0x0047_0000, 0x1a20) as u64])?;
    let root = rd(c, this, SCREEN);
    let text = call(c, FIND_OBJECT, &[root, hash])?;
    if text == 0 {
        return Ok(());
    }
    let key = rd(c, text, 0xb0);
    let locale = {
        let app = gp_word(c, GP_APP);
        rd(c, app, 0x8c)
    };
    let format = vcall(c, locale, 4, 0x20, &[key])?;
    if format == 0 {
        return Ok(());
    }
    let app = gp_word(c, GP_APP);
    let counter = rd(c, app, 0x1c) as u32 as i32;
    let hours = counter.wrapping_div(0xe10);
    let a2 = (-10i32).wrapping_sub(hours.wrapping_rem(15)) as u32;
    let units = ustr_sprintf_guest_format(c, format as u32, &[WArg::Int(a2), WArg::Int(0x43)]);
    crate::ui_runtime_support::ui_text_set_wide_string(c, text, &units)
}

/// The thin adapter: `a0` is `this`, nothing is returned (`v0` stays whatever it was).
pub fn ov_screen_pda_template_init_a(c: &mut Cpu) {
    adapt(c, ov_screen_pda_template_init_a_entry)
}

fn ov_screen_pda_template_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    ov_screen_pda_template_init(c, this)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// The memory-card messages and the profile search (n47).

/// ASCII literals the owned texts are made of (`.rodata`).
const STR_SLOT_NAME: u32 = 0x004a_2c28;
const STR_PRODUCT_CODE: u32 = 0x0047_c3a8;
const STR_TAG_NEW: u32 = 0x004a_2ca8;
const STR_TAG_CURRENT: u32 = 0x004a_2cb0;
const STR_TAG_OTHER: u32 = 0x004a_2cb8;
const STR_SAVE_NAME_FORMAT: u32 = 0x004a_14c8;
const STR_STATUS_EMPTY: u32 = 0x004a_29e8;
/// The locale keys of the status line.
const KEY_NO_CARD: u32 = 0x0047_c360;
const KEY_CHECKING: u32 = 0x0047_c3b8;
const KEY_FORMATTING: u32 = 0x0047_c3d0;
const KEY_SAVING: u32 = 0x0047_c3e8;
const KEY_LOADING: u32 = 0x0047_c408;
const KEY_DELETING: u32 = 0x0047_c420;

/// The application's locale (`app + 0x8c`), its table (`+4`) and the string slot (`0x20`).
const APP_LOCALE: u32 = 0x8c;
const LOCALE_TABLE: u32 = 4;
const LOCALE_GET_STRING: u32 = 0x20;
/// `cMCOverlayManager::mState`: what the manager is doing (the status line follows it).
const MGR_STATE: u32 = 0x130;
/// The state's popup slots (table at `+8`): show a text (`0x120`), the status popup object
/// (`+0x218`) and its button text (`0xd0`) and default button (`0xc8`) slots.
const POPUP_SHOW_SLOT: u32 = 0x120;
const STATUS_POPUP: u32 = 0x218;
const POPUP_SET_BUTTON_TEXT: u32 = 0xd0;
const POPUP_SET_DEFAULT_BUTTON: u32 = 0xc8;
/// The memory-card state's save file name (`+0x11c`, a wide string).
const MC_FILE_NAME: u32 = 0x11c;
/// The size of the old text buffers (800 units).
const MESSAGE_BYTES: u32 = 0x640;

/// The ASCII string at `at`, up to its NUL.
fn ascii_at(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = c.lbu(at.wrapping_add(out.len() as u32)) as u8;
        if byte == 0 {
            return out;
        }
        out.push(byte);
        if out.len() >= 0x400 {
            let pc = c.pc;
            c.fatal(pc, "memory-card text: unterminated ASCII string");
            return out;
        }
    }
}

/// The wide string at `at`, up to its NUL.
fn units_at(c: &mut Cpu, at: u32) -> Vec<u16> {
    let mut out = Vec::new();
    loop {
        let unit = c.lhu(at.wrapping_add(2 * out.len() as u32)) as u16;
        if unit == 0 {
            return out;
        }
        out.push(unit);
        if out.len() >= 0x400 {
            let pc = c.pc;
            c.fatal(pc, "memory-card text: unterminated wide string");
            return out;
        }
    }
}

/// The ASCII literal at `at` widened (`cUStr_FromAscii`).
fn widened_at(c: &mut Cpu, at: u32) -> Vec<u16> {
    let bytes = ascii_at(c, at);
    crate::ui_runtime_support::ui_ascii_to_wide_bytes(&bytes)
}

/// Store `units` and a terminating NUL at `address`.
fn write_wide(c: &mut Cpu, address: u32, units: &[u16]) {
    for (i, &unit) in units.iter().enumerate() {
        c.sh(address.wrapping_add(2 * i as u32), u64::from(unit));
    }
    c.sh(address.wrapping_add(2 * units.len() as u32), 0);
}

/// Runs `f` with `units` (and a NUL) in a stack buffer of at least `bytes` bytes: a text lent to
/// one guest call that reads it (the old bodies formatted into a 0x640-byte frame buffer).
fn with_wide<T>(
    c: &mut Cpu,
    units: &[u16],
    bytes: u32,
    f: impl FnOnce(&mut Cpu, u32) -> R<T>,
) -> R<T> {
    let bytes = bytes.max(2 * (units.len() as u32 + 1));
    lend(c, bytes, |c, buffer| {
        write_wide(c, buffer, units);
        f(c, buffer)
    })
}

/// `MCManager_FormatSlotName(this, dst, n)` (0x241dc8) as an owned value: the slot's name, the
/// format literal filled with `n + 1`.
pub fn slot_name_value(c: &mut Cpu, n: u32) -> Vec<u16> {
    let format = ascii_at(c, STR_SLOT_NAME);
    ustr_sprintf_ascii_units(&format, &[WArg::Int(n.wrapping_add(1))])
}

/// `MCManager_GetProductCode(buf, n)` (0x241aa0) as an owned value: the widened product code.
pub fn product_code_value(c: &mut Cpu) -> Vec<u16> {
    widened_at(c, STR_PRODUCT_CODE)
}

/// `MCManager_GetSaveTypeTag(this, mode, buf, n)` (0x241d40) as an owned value: the tag of save
/// type 0 ("new"), 1 ("current") or 2 ("other"); any other mode leaves the old buffer alone
/// (`None`).
pub fn save_type_tag_value(c: &mut Cpu, mode: u32) -> Option<Vec<u16>> {
    let tag = match mode as i32 {
        0 => STR_TAG_NEW,
        1 => STR_TAG_CURRENT,
        2 => STR_TAG_OTHER,
        _ => return None,
    };
    Some(widened_at(c, tag))
}

/// The localised text `Loc(name)`: the locale and its table are read first, then `StrHash(name)`
/// and the locale's string slot with the hash.
fn locale_text(c: &mut Cpu, name: u32) -> R<u64> {
    let app = gp_word(c, GP_APP);
    let locale = rd(c, app, APP_LOCALE);
    let hash = call(c, STR_HASH, &[name as u64])?;
    vcall(c, locale, LOCALE_TABLE, LOCALE_GET_STRING, &[hash])
}

/// `MCManager_GetStatusText(this, out, n)` (0x241e18) as an owned value: the status line of the
/// manager's state, a locale text filled with the current slot's name (the plain "deleting"
/// text, or the empty line for the states without one).
pub fn status_text_value(c: &mut Cpu, manager: u64) -> R<Vec<u16>> {
    let slot = rd(c, manager, mc::MGR_SLOT) as u32;
    let name = slot_name_value(c, slot);
    let state = rd(c, manager, MGR_STATE) as u32;
    let (key, argument) = match state {
        0 | 2 | 3 | 6 | 7 | 0xd | 0x1d | 0x31..=0x36 => (KEY_CHECKING, name),
        4 => {
            let slot = rd(c, manager, mc::MGR_SLOT) as u32;
            (KEY_NO_CARD, slot_name_value(c, slot))
        }
        0xa | 0xb | 0x27 | 0x28 => (KEY_FORMATTING, name),
        0xf..=0x12 => (KEY_SAVING, name),
        0x1f..=0x22 => (KEY_LOADING, name),
        0x19 | 0x1a | 0x2c => {
            let text = locale_text(c, KEY_DELETING)?;
            return Ok(units_at(c, text as u32));
        }
        _ => return Ok(widened_at(c, STR_STATUS_EMPTY)),
    };
    let format = locale_text(c, key)?;
    Ok(ustr_sprintf_guest_format(
        c,
        format as u32,
        &[WArg::Wide(Some(argument.as_slice()))],
    ))
}

/// The state's popup slot `0x120` (table at `+8`) with `text` lent for the call, `a2`, `a3` and
/// three zero lanes: opens the dialog. The slot reads the text while it runs: a real boundary
/// (a virtual slot), so the text is an ABI view on the stack.
fn popup_show(c: &mut Cpu, state: u64, text: &[u16], a2: u64, a3: u64) -> R<u64> {
    with_wide(c, text, MESSAGE_BYTES, |c, buffer| {
        vcall(
            c,
            state,
            VTABLE,
            POPUP_SHOW_SLOT,
            &[buffer as u64, a2, a3, 0, 0, 0],
        )
    })
}

/// The status popup's button `index` gets the locale text `name` (its slot `0xd0`).
fn popup_button_text(c: &mut Cpu, name: u32, index: u64) -> R<u64> {
    let state = gp_word(c, GP_MC_STATE);
    let popup = rd(c, state, STATUS_POPUP);
    let text = locale_text(c, name)?;
    vcall(c, popup, VTABLE, POPUP_SET_BUTTON_TEXT, &[text, index])
}

/// The status popup's default button becomes button 1 (its slot `0xc8`; the popup itself stays
/// live in `a2`).
fn popup_default_button(c: &mut Cpu) -> R<u64> {
    let state = gp_word(c, GP_MC_STATE);
    let popup = rd(c, state, STATUS_POPUP);
    vcall(c, popup, VTABLE, POPUP_SET_DEFAULT_BUTTON, &[1, popup])
}

/// `cFEStateMemCard_ShowNotFormattedMsg()` (0x186c98): the "not formatted" text with the
/// current slot's name, shown with popup type 4 (two arguments 1, 1).
pub fn mem_card_show_not_formatted_msg(c: &mut Cpu) -> R<u64> {
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let slot = rd(c, manager, mc::MGR_SLOT) as u32;
    let name = slot_name_value(c, slot);
    let format = locale_text(c, la(0x0046_0000, -0x2370))?;
    let text = ustr_sprintf_guest_format(c, format as u32, &[WArg::Wide(Some(name.as_slice()))]);
    let state = gp_word(c, GP_MC_STATE);
    wr(c, state, mc::POPUP_TYPE, 4);
    popup_show(c, state, &text, 1, 1)
}
pub fn mem_card_show_not_formatted_msg_a(c: &mut Cpu) {
    adapt(c, mem_card_show_not_formatted_msg_a_entry)
}

fn mem_card_show_not_formatted_msg_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_show_not_formatted_msg(c)?))
}

/// `cFEStateMemCard_ShowNotDetectedMsg()` (0x186d60): the "card not detected" text with the
/// slot's name and the profile's size need (the card object's slot `0xb0` asked with the BE
/// profile size), popup type 9, a "yes" and a "retry" button, default button 1.
pub fn mem_card_show_not_detected_msg(c: &mut Cpu) -> R<u64> {
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let slot = rd(c, manager, mc::MGR_SLOT) as u32;
    let name = slot_name_value(c, slot);
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[instance, 5])?;
    let card = rd(c, manager, mc::MGR_CARD);
    let needed = card_size_call(c, card)?;
    let format = locale_text(c, la(0x0046_0000, -0x2358))?;
    let text = ustr_sprintf_guest_format(
        c,
        format as u32,
        &[WArg::Wide(Some(name.as_slice())), WArg::Int(needed as u32)],
    );
    let state = gp_word(c, GP_MC_STATE);
    wr(c, state, mc::POPUP_TYPE, 9);
    popup_show(c, state, &text, 0, 0)?;
    popup_button_text(c, la(0x0046_0000, -0x2338), 0)?;
    popup_button_text(c, la(0x0046_0000, -0x2328), 1)?;
    popup_default_button(c)
}
pub fn mem_card_show_not_detected_msg_a(c: &mut Cpu) {
    adapt(c, mem_card_show_not_detected_msg_a_entry)
}

fn mem_card_show_not_detected_msg_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_show_not_detected_msg(c)?))
}

/// `cFEStateMemCard_ShowNoSpaceMsg()` (0x187360): popup type 0x14, the "no space" text with the
/// slot's name and the size need, shown with a "retry" button (index 1) as the default.
pub fn mem_card_show_no_space_msg(c: &mut Cpu) -> R<u64> {
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[instance, 5])?;
    let state = gp_word(c, GP_MC_STATE);
    wr(c, state, mc::POPUP_TYPE, 0x14);
    let card = rd(c, manager, mc::MGR_CARD);
    let needed = card_size_call(c, card)?;
    let slot = rd(c, manager, mc::MGR_SLOT) as u32;
    let name = slot_name_value(c, slot);
    let format = locale_text(c, la(0x0046_0000, -0x2318))?;
    let text = ustr_sprintf_guest_format(
        c,
        format as u32,
        &[WArg::Wide(Some(name.as_slice())), WArg::Int(needed as u32)],
    );
    let state = gp_word(c, GP_MC_STATE);
    popup_show(c, state, &text, 0, 0)?;
    popup_button_text(c, la(0x0046_0000, -0x2328), 1)?;
    popup_default_button(c)
}
pub fn mem_card_show_no_space_msg_a(c: &mut Cpu) {
    adapt(c, mem_card_show_no_space_msg_a_entry)
}

fn mem_card_show_no_space_msg_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_show_no_space_msg(c)?))
}

/// The manager states whose status line the screen shows (`v26`), in the compiled compare order.
const MC_STATUS_KINDS: [u64; 13] = [
    0x1f, 0x21, 0x20, 0x22, 0x31, 0x32, 0x33, 0x35, 0x36, 0x34, 0x2, 0x3, 0x6,
];

/// `cFEStateMemCard_v26()` (0x1876a8): the screen's "mc messages" text object shows the
/// manager's status line (and is made visible) while the manager is in one of the working
/// states, otherwise it is hidden.
///
/// The status line is an owned value (`MCManager_GetStatusText` filled an 800-unit stack buffer
/// that `SetTextBuffer` read back); it is lent to `SetTextBuffer` for the one call.
pub fn mem_card_v26(c: &mut Cpu) -> R<u64> {
    let state = gp_word(c, GP_MC_STATE);
    let object = find_named(c, state, la(0x0046_0000, -0x2380))?;
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let kind = rd(c, manager, MGR_STATE);
    if MC_STATUS_KINDS.contains(&kind) {
        let text = status_text_value(c, manager)?;
        with_wide(c, &text, MESSAGE_BYTES, |c, buffer| {
            call(c, UI_SET_TEXT_BUFFER_WIDGET, &[object, buffer as u64])
        })?;
        vcall(c, object, VTABLE, WIDGET_SET_VISIBLE, &[1])
    } else {
        vcall(c, object, VTABLE, WIDGET_SET_VISIBLE, &[0])
    }
}
pub fn mem_card_v26_a(c: &mut Cpu) {
    adapt(c, mem_card_v26_a_entry)
}

fn mem_card_v26_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_v26(c)?))
}

/// `cFEStateMemCard_StartProfileSearch()` (0x1877b0): stage 5 for the state and the mode word,
/// the BE interface 5, the manager sized for the profile and told to load file type 1 from the
/// profile file (state 0x35), the save name `"<product code>-<tag>*"` written into the state's
/// `+0x11c`, the load marked pressed and processing, and the "!" object's `@loadanim` played
/// when both exist. Returns what the last instruction path left in `v0`.
///
/// The tag and product code are owned values (they filled two stack buffers that `UStr_Sprintf`
/// read back); the name is formatted in Rust and stored into the guest buffer other code reads.
pub fn mem_card_start_profile_search(c: &mut Cpu) -> R<u64> {
    let state = gp_word(c, GP_MC_STATE);
    gp_set(c, GP_MC_MODE, 5);
    wr(c, state, mc::STATE, 5);
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[instance, 5])?;
    let app = gp_word(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let state = gp_word(c, GP_MC_STATE);
    wr(c, state, mc::STAGE, 0);
    gp_set(c, GP_MC_MODE, 5);
    let size = call(c, SAVE_PROFILE_SIZE, &[])?;
    call(c, MC_MANAGER_SET_SIZE, &[manager, size])?;
    call(c, MC_MANAGER_BEGIN_LOAD, &[manager, 1])?;
    let file = gp_word(c, GP_MC_FILE);
    let state = gp_word(c, GP_MC_STATE);
    wr(c, manager, mc::MGR_FILE, file);
    wr(c, state, mc::FILE_WORD, file);
    wr(c, state, mc::STAGE, 0);
    vcall(c, manager, mc::MGR_OVERLAY, 8, &[0x35])?;
    let tag = save_type_tag_value(c, 1).unwrap_or_default();
    let product = product_code_value(c);
    let format = ascii_at(c, STR_SAVE_NAME_FORMAT);
    let name = ustr_sprintf_ascii_units(
        &format,
        &[
            WArg::Wide(Some(product.as_slice())),
            WArg::Wide(Some(tag.as_slice())),
        ],
    );
    let state = gp_word(c, GP_MC_STATE);
    write_wide(c, at(state, MC_FILE_NAME), &name);
    let state = gp_word(c, GP_MC_STATE);
    call(c, MEM_CARD_SET_BUTTONS, &[state, 1])?;
    let state = gp_word(c, GP_MC_STATE);
    wr(c, state, mc::FLAG_1A8, 1);
    let object = find_named(c, state, la(0x004a_0000, 0x14c0))?;
    let state = gp_word(c, GP_MC_STATE);
    if object == 0 {
        return Ok(state);
    }
    let engine = rd(c, state, ENGINE);
    let table = addi(engine, 0x50);
    let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x2300) as u64])?;
    let animation = call(c, UI_LOOKUP_ANIMATION, &[table, hash])?;
    if animation == 0 {
        return Ok(animation);
    }
    call(c, UI_PLAY_ANIMATION, &[object, animation, 9, 0, 0])
}
pub fn mem_card_start_profile_search_a(c: &mut Cpu) {
    adapt(c, mem_card_start_profile_search_a_entry)
}

fn mem_card_start_profile_search_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_start_profile_search(c)?))
}

// ---------------------------------------------------------------------------------------------
// Candidates.

/// The installed adapters (address, adapter, name).
/// SSXAudioSystem_ResumeGameAudio called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_system_resume_game_audio_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00289bb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(audio_system_resume_game_audio_a)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        if let Ok(value) = audio_system_resume_game_audio(c, this) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_6b50, mem_card_init_a, "cFEStateMemCard_Init"),
    (
        0x0018_6c98,
        mem_card_show_not_formatted_msg_a,
        "cFEStateMemCard_ShowNotFormattedMsg",
    ),
    (
        0x0018_6d60,
        mem_card_show_not_detected_msg_a,
        "cFEStateMemCard_ShowNotDetectedMsg",
    ),
    (
        0x0018_7360,
        mem_card_show_no_space_msg_a,
        "cFEStateMemCard_ShowNoSpaceMsg",
    ),
    (0x0018_76a8, mem_card_v26_a, "cFEStateMemCard_v26"),
    (
        0x0018_77b0,
        mem_card_start_profile_search_a,
        "cFEStateMemCard_StartProfileSearch",
    ),
    (0x0018_6bf0, mem_card_update_a, "cFEStateMemCard_Update"),
    (
        0x0018_6f40,
        mem_card_is_scan_done_with_card_a,
        "cFEStateMemCard_IsScanDoneWithCard",
    ),
    (
        0x0018_6f90,
        mem_card_check_free_space_a,
        "cFEStateMemCard_CheckFreeSpace",
    ),
    (
        0x0018_7148,
        mem_card_close_and_set_state6_a,
        "cFEStateMemCard_CloseAndSetState6",
    ),
    (
        0x0018_7180,
        mem_card_update_card_scan_a,
        "cFEStateMemCard_UpdateCardScan",
    ),
    (
        0x0018_71a8,
        mem_card_restart_scan_a,
        "cFEStateMemCard_RestartScan",
    ),
    (
        0x0018_7230,
        mem_card_reset_scan_a,
        "cFEStateMemCard_ResetScan",
    ),
    (
        0x0018_7270,
        mem_card_on_scan_done_a,
        "cFEStateMemCard_OnScanDone",
    ),
    (0x0018_7318, mem_card_finish_a, "cFEStateMemCard_Finish"),
    (0x0018_74e8, mem_card_update_done_a, "cFEStateMemCard_v33"),
    (
        0x0018_7580,
        mem_card_on_child_event_a,
        "cFEStateMemCard_OnChildEvent",
    ),
    (
        0x0018_7920,
        mem_card_start_system_load_a,
        "cFEStateMemCard_StartSystemLoad",
    ),
    (
        0x0018_7a38,
        mem_card_scan_step_a,
        "cFEStateMemCard_ScanStep",
    ),
    (
        0x0018_7c10,
        mem_card_handle_input_a,
        "cFEStateMemCard_HandleInput",
    ),
    (
        0x0018_7c18,
        autosave_popup_ctor_a,
        "FEScreenAutosavePopup_ctor",
    ),
    (
        0x0019_27b0,
        bragging_rights_update_row_colors_a,
        "cFEStateBraggingRights_UpdateRowColors",
    ),
    (
        0x0019_3338,
        bragging_rights_update_a,
        "cFEStateBraggingRights_Update",
    ),
    (
        0x0019_3568,
        bragging_rights_on_activate_a,
        "cFEStateBraggingRights_OnActivate",
    ),
    (
        0x0019_3650,
        bragging_rights_on_widget_created_a,
        "cFEStateBraggingRights_OnWidgetCreated",
    ),
    (
        0x0019_38f8,
        bragging_rights_on_widget_action_a,
        "cFEStateBraggingRights_OnWidgetAction",
    ),
    (
        0x0019_3cf8,
        bragging_rights_on_widget_notify_a,
        "cFEStateBraggingRights_OnWidgetNotify",
    ),
    (
        0x0019_4138,
        bragging_rights_v24_a,
        "cFEStateBraggingRights_v24",
    ),
    (
        0x0019_4168,
        bragging_rights_on_child_event_a,
        "cFEStateBraggingRights_OnChildEvent",
    ),
    (
        0x0019_4440,
        bragging_rights_on_child_event_quit_a,
        "cFEStateBraggingRights_OnChildEventQuit",
    ),
    (
        0x001c_cf00,
        keyboard_popup_set_static_text_a,
        "cKeyboardPopup_SetStaticText",
    ),
    (
        0x001c_e468,
        keyboard_popup_set_function_keys_enabled_a,
        "cKeyboardPopup_SetFunctionKeysEnabled",
    ),
    (0x001d_3780, peak_room_ctor_a, "cFEStatePeakRoom_ctor"),
    (0x001d_3890, peak_room_init_a, "cFEStatePeakRoom_Init"),
    (
        0x001d_38f8,
        peak_room_on_widget_created_a,
        "cFEStatePeakRoom_OnWidgetCreated",
    ),
    (
        0x001d_3c60,
        peak_room_on_activate_a,
        "cFEStatePeakRoom_OnActivate",
    ),
    (
        0x001d_3c80,
        peak_room_on_widget_action_a,
        "cFEStatePeakRoom_OnWidgetAction",
    ),
    (
        0x001d_3e08,
        peak_room_on_widget_notify_a,
        "cFEStatePeakRoom_OnWidgetNotify",
    ),
    (
        0x001d_3ec8,
        peak_room_update_help_text_a,
        "cFEStatePeakRoom_UpdateHelpText",
    ),
    (
        0x001d_3f80,
        peak_room_refresh_goal_list_a,
        "cFEStatePeakRoom_RefreshGoalList",
    ),
    (
        0x001d_9db8,
        net_help_popup_init_a,
        "cFEStateNetHelpPopup_Init",
    ),
    (
        0x001d_9e20,
        net_help_popup_v24_a,
        "cFEStateNetHelpPopup_v24",
    ),
    (
        0x001d_9e68,
        net_help_popup_update_a,
        "cFEStateNetHelpPopup_Update",
    ),
    (
        0x001d_9f30,
        net_help_popup_handle_input_a,
        "cFEStateNetHelpPopup_HandleInput",
    ),
    (
        0x001d_9f38,
        net_help_popup_on_widget_created_a,
        "cFEStateNetHelpPopup_OnWidgetCreated",
    ),
    (
        0x001d_a110,
        net_help_popup_build_body_text_a,
        "cFEStateNetHelpPopup_BuildBodyText",
    ),
    (
        0x001d_a238,
        net_help_popup_transition_in_a,
        "cFEStateNetHelpPopup_TransitionIn",
    ),
    (
        0x001d_a478,
        net_help_popup_on_widget_action_a,
        "cFEStateNetHelpPopup_OnWidgetAction",
    ),
    (
        0x001d_a4a8,
        net_help_popup_clear_fields_a,
        "cFEStateNetHelpPopup_ClearFields",
    ),
    (
        0x001d_a510,
        net_help_popup_set_button_help_a,
        "cFEStateNetHelpPopup_SetButtonHelp",
    ),
    (
        0x001d_a528,
        net_help_popup_set_num_buttons_a,
        "cFEStateNetHelpPopup_SetNumButtons",
    ),
    (
        0x001d_a530,
        net_help_popup_set_body_text_a,
        "cFEStateNetHelpPopup_SetBodyText",
    ),
    (
        0x001d_e940,
        mem_card_on_widget_action_a,
        "cFEStateMemCard_OnWidgetAction",
    ),
    (0x001d_e948, mem_card_v37_a, "cFEStateMemCard_v37"),
    (0x001d_e950, mem_card_ctor_2_a, "cFEStateMemCard_ctor_2"),
    (0x0020_a1a8, fe_format_min_sec_a, "FE_FormatMinSec"),
    (
        0x0020_d110,
        ov_pda_template_open_a,
        "OVScreenPDATemplate_Open",
    ),
    (
        0x0020_d190,
        ov_pda_template_close_a,
        "OVScreenPDATemplate_Close",
    ),
    (
        0x0021_ca88,
        ov_pda_template_dtor_a,
        "OVScreenPDATemplate_dtor",
    ),
    (
        0x0021_caa8,
        ov_pda_template_ctor_a,
        "OVScreenPDATemplate_ctor",
    ),
    (
        0x0028_9bb8,
        audio_system_resume_game_audio_a,
        "SSXAudioSystem_ResumeGameAudio",
    ),
    (
        0x0020_a778,
        ov_screen_pda_template_init_a,
        "OVScreenPDATemplate_Init",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x0018_6b50, mem_card_init_a, "cFEStateMemCard_Init"),
    (
        0x0018_6c98,
        mem_card_show_not_formatted_msg_a,
        "cFEStateMemCard_ShowNotFormattedMsg",
    ),
    (
        0x0018_6d60,
        mem_card_show_not_detected_msg_a,
        "cFEStateMemCard_ShowNotDetectedMsg",
    ),
    (
        0x0018_7360,
        mem_card_show_no_space_msg_a,
        "cFEStateMemCard_ShowNoSpaceMsg",
    ),
    (0x0018_76a8, mem_card_v26_a, "cFEStateMemCard_v26"),
    (
        0x0018_77b0,
        mem_card_start_profile_search_a,
        "cFEStateMemCard_StartProfileSearch",
    ),
    (0x0018_6bf0, mem_card_update_a, "cFEStateMemCard_Update"),
    (
        0x0018_6f40,
        mem_card_is_scan_done_with_card_a,
        "cFEStateMemCard_IsScanDoneWithCard",
    ),
    (
        0x0018_6f90,
        mem_card_check_free_space_a,
        "cFEStateMemCard_CheckFreeSpace",
    ),
    (
        0x0018_7148,
        mem_card_close_and_set_state6_a,
        "cFEStateMemCard_CloseAndSetState6",
    ),
    (
        0x0018_7180,
        mem_card_update_card_scan_a,
        "cFEStateMemCard_UpdateCardScan",
    ),
    (
        0x0018_71a8,
        mem_card_restart_scan_a,
        "cFEStateMemCard_RestartScan",
    ),
    (
        0x0018_7230,
        mem_card_reset_scan_a,
        "cFEStateMemCard_ResetScan",
    ),
    (
        0x0018_7270,
        mem_card_on_scan_done_a,
        "cFEStateMemCard_OnScanDone",
    ),
    (0x0018_7318, mem_card_finish_a, "cFEStateMemCard_Finish"),
    (0x0018_74e8, mem_card_update_done_a, "cFEStateMemCard_v33"),
    (
        0x0018_7580,
        mem_card_on_child_event_a,
        "cFEStateMemCard_OnChildEvent",
    ),
    (
        0x0018_7920,
        mem_card_start_system_load_a,
        "cFEStateMemCard_StartSystemLoad",
    ),
    (
        0x0018_7a38,
        mem_card_scan_step_a,
        "cFEStateMemCard_ScanStep",
    ),
    (
        0x0018_7c10,
        mem_card_handle_input_a,
        "cFEStateMemCard_HandleInput",
    ),
    (
        0x0018_7c18,
        autosave_popup_ctor_a,
        "FEScreenAutosavePopup_ctor",
    ),
    (
        0x001d_e940,
        mem_card_on_widget_action_a,
        "cFEStateMemCard_OnWidgetAction",
    ),
    (0x001d_e948, mem_card_v37_a, "cFEStateMemCard_v37"),
    (0x001d_e950, mem_card_ctor_2_a, "cFEStateMemCard_ctor_2"),
    (
        0x0019_27b0,
        bragging_rights_update_row_colors_a,
        "cFEStateBraggingRights_UpdateRowColors",
    ),
    (
        0x0019_3338,
        bragging_rights_update_a,
        "cFEStateBraggingRights_Update",
    ),
    (
        0x0019_3568,
        bragging_rights_on_activate_a,
        "cFEStateBraggingRights_OnActivate",
    ),
    (
        0x0019_3650,
        bragging_rights_on_widget_created_a,
        "cFEStateBraggingRights_OnWidgetCreated",
    ),
    (
        0x0019_38f8,
        bragging_rights_on_widget_action_a,
        "cFEStateBraggingRights_OnWidgetAction",
    ),
    (
        0x0019_3cf8,
        bragging_rights_on_widget_notify_a,
        "cFEStateBraggingRights_OnWidgetNotify",
    ),
    (
        0x0019_4138,
        bragging_rights_v24_a,
        "cFEStateBraggingRights_v24",
    ),
    (
        0x0019_4168,
        bragging_rights_on_child_event_a,
        "cFEStateBraggingRights_OnChildEvent",
    ),
    (
        0x0019_4440,
        bragging_rights_on_child_event_quit_a,
        "cFEStateBraggingRights_OnChildEventQuit",
    ),
    (
        0x001c_cf00,
        keyboard_popup_set_static_text_a,
        "cKeyboardPopup_SetStaticText",
    ),
    (
        0x001c_e468,
        keyboard_popup_set_function_keys_enabled_a,
        "cKeyboardPopup_SetFunctionKeysEnabled",
    ),
    (0x001d_3780, peak_room_ctor_a, "cFEStatePeakRoom_ctor"),
    (0x001d_3890, peak_room_init_a, "cFEStatePeakRoom_Init"),
    (
        0x001d_38f8,
        peak_room_on_widget_created_a,
        "cFEStatePeakRoom_OnWidgetCreated",
    ),
    (
        0x001d_3c60,
        peak_room_on_activate_a,
        "cFEStatePeakRoom_OnActivate",
    ),
    (
        0x001d_3c80,
        peak_room_on_widget_action_a,
        "cFEStatePeakRoom_OnWidgetAction",
    ),
    (
        0x001d_3e08,
        peak_room_on_widget_notify_a,
        "cFEStatePeakRoom_OnWidgetNotify",
    ),
    (
        0x001d_3ec8,
        peak_room_update_help_text_a,
        "cFEStatePeakRoom_UpdateHelpText",
    ),
    (
        0x001d_3f80,
        peak_room_refresh_goal_list_a,
        "cFEStatePeakRoom_RefreshGoalList",
    ),
    (
        0x001d_9db8,
        net_help_popup_init_a,
        "cFEStateNetHelpPopup_Init",
    ),
    (
        0x001d_9e20,
        net_help_popup_v24_a,
        "cFEStateNetHelpPopup_v24",
    ),
    (
        0x001d_9e68,
        net_help_popup_update_a,
        "cFEStateNetHelpPopup_Update",
    ),
    (
        0x001d_9f30,
        net_help_popup_handle_input_a,
        "cFEStateNetHelpPopup_HandleInput",
    ),
    (
        0x001d_9f38,
        net_help_popup_on_widget_created_a,
        "cFEStateNetHelpPopup_OnWidgetCreated",
    ),
    (
        0x001d_a110,
        net_help_popup_build_body_text_a,
        "cFEStateNetHelpPopup_BuildBodyText",
    ),
    (
        0x001d_a238,
        net_help_popup_transition_in_a,
        "cFEStateNetHelpPopup_TransitionIn",
    ),
    (
        0x001d_a478,
        net_help_popup_on_widget_action_a,
        "cFEStateNetHelpPopup_OnWidgetAction",
    ),
    (
        0x001d_a4a8,
        net_help_popup_clear_fields_a,
        "cFEStateNetHelpPopup_ClearFields",
    ),
    (
        0x001d_a510,
        net_help_popup_set_button_help_a,
        "cFEStateNetHelpPopup_SetButtonHelp",
    ),
    (
        0x001d_a528,
        net_help_popup_set_num_buttons_a,
        "cFEStateNetHelpPopup_SetNumButtons",
    ),
    (
        0x001d_a530,
        net_help_popup_set_body_text_a,
        "cFEStateNetHelpPopup_SetBodyText",
    ),
    (0x0020_a1a8, fe_format_min_sec_a, "FE_FormatMinSec"),
    (
        0x0020_d110,
        ov_pda_template_open_a,
        "OVScreenPDATemplate_Open",
    ),
    (
        0x0020_d190,
        ov_pda_template_close_a,
        "OVScreenPDATemplate_Close",
    ),
    (
        0x0021_ca88,
        ov_pda_template_dtor_a,
        "OVScreenPDATemplate_dtor",
    ),
    (
        0x0021_caa8,
        ov_pda_template_ctor_a,
        "OVScreenPDATemplate_ctor",
    ),
    (
        0x0028_9bb8,
        audio_system_resume_game_audio_a,
        "SSXAudioSystem_ResumeGameAudio",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};

    // This module's private data range, gate word and magic (assignments.json, writer 7).
    const DATA: u32 = 0x0178_0000;
    const GATE: u32 = 0x0178_f000;
    const MAGIC: u32 = 0x4e31_3807;
    const GAME_GP: u32 = crate::difftest::GAME_GP;

    /// The state object (biased random contents) and the objects its fields point to.
    const THIS: u32 = DATA;
    const ENGINE_OBJ: u32 = DATA + 0x1000;
    const SCREEN_OBJ: u32 = DATA + 0x1100;
    const MGR_OBJ: u32 = DATA + 0x1200;
    const CARD_OBJ: u32 = DATA + 0x1a00;
    const APP_OBJ: u32 = DATA + 0x1b00;
    const IFACE_OBJ: u32 = DATA + 0x1c00;
    const AUDIO_OBJ: u32 = DATA + 0x1d00;
    const MENU_OBJ: u32 = DATA + 0x1e00;
    const LOCALE_OBJ: u32 = DATA + 0x1f00;
    const ENGINE_ITEM: u32 = DATA + 0x2000;
    const POPUP_OBJ: u32 = DATA + 0x2100;
    const RECORD_OBJ: u32 = DATA + 0x2300;
    const PLAYER0: u32 = DATA + 0x2400;
    const PLAYER1: u32 = DATA + 0x2500;
    const FIRST_OBJ: u32 = DATA + 0x2600;
    const ENTRY_OBJ: u32 = DATA + 0x2700;
    const HOLDER_OBJ: u32 = DATA + 0x2800;
    const INSTANCE_OBJ: u32 = DATA + 0x2900;
    const WIDGETS: u32 = DATA + 0x3000;
    const STR_AREA: u32 = DATA + 0x4000;
    /// The names the event name tables point at.
    const EVENT_NAME_TEXT: u32 = DATA + 0xc000;
    const DEFAULTS: u32 = DATA + 0x4800;
    const ANSWERS: u32 = DATA + 0x5000;
    const COUNT: u32 = DATA + 0x5400;
    const UNWIND_AT: u32 = DATA + 0x5404;
    const SEED: u32 = DATA + 0x5408;
    const RESULT: u32 = DATA + 0x5410;
    const NULL_OK: u32 = DATA + 0x5414;
    /// Nonzero in the `OVScreenPDATemplate_Init` fixture: the string callees run on real text.
    const PDA_REAL: u32 = DATA + 0x5418;
    /// The localised format the fixture's locale call answers (a whole register).
    const PDA_FORMAT_WORD: u32 = DATA + 0x5420;
    /// Nonzero in the memory-card message fixtures: the texts handed to the popup slot and to
    /// `SetTextBuffer` are journaled word for word (the text, up to its NUL, by call index).
    const TEXT_JOURNAL: u32 = DATA + 0x541c;
    /// Five wide format strings, `0x100` bytes apart.
    const PDA_FORMATS: u32 = DATA + 0x1_0000;
    /// Sixteen `0x100`-byte text allocations the allocator fake hands out.
    const PDA_ALLOC: u32 = DATA + 0x1_1000;
    /// The locale object's virtual call at table offset `0x20` (the generic table's entry 4).
    const LOCALE_GET_TARGET: u32 = fakes::FAKE + 0x10 * 4;
    const JOURNAL: u32 = DATA + 0x6000;
    const SCRATCH: u32 = DATA + 0x8800;
    /// The generic vtable: every 8-byte entry is `{ i16 delta; i16; u32 fake target }`.
    const GVT: u32 = DATA + 0x8c00;
    const GVT_BYTES: u32 = 0x400;
    /// The audio system object (its fields reach `+0x5fb4`).
    const AUDIO_SYS: u32 = DATA + 0x9000;
    /// The generic vtable's stand-in target of a widget's colour slot (`0x58`).
    const COLOR_TARGET: u32 = fakes::FAKE + 0x10 * (0x58 / 8);
    const PRIVATE_MEMSET: u32 = 0x0041_6210;
    /// The generic vtable's stand-in target of the state's popup slot `0x120`.
    const POPUP_SHOW_TARGET: u32 = fakes::FAKE + 0x10 * (0x120 / 8);

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 16)
    }

    /// A pointer with its upper half as compiled 64-bit code could leave it.
    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    /// The pointers a random word may be: every object of the fixture.
    fn pointer(rng: &mut difftest::Rng) -> u32 {
        match rng.next_u32() % 10 {
            0 => THIS,
            1 => ENGINE_OBJ,
            2 => SCREEN_OBJ,
            3 => MGR_OBJ,
            4 => CARD_OBJ,
            5 => APP_OBJ,
            6 => IFACE_OBJ,
            7 => POPUP_OBJ,
            _ => widget(rng.next_u32()),
        }
    }

    /// A word biased to the values the bodies compare with: zero, one, small counts, negative
    /// one, pointers into the fixture and, now and then, a larger offset.
    fn word(rng: &mut difftest::Rng) -> u32 {
        let r = rng.next_u32();
        match r % 20 {
            0..=4 => 0,
            5..=6 => 1,
            7..=10 => (r >> 8) % 16,
            11 => u32::MAX,
            12..=15 => pointer(rng),
            16 => 0x20 | (r >> 8) % 64,
            17 => (r >> 8) % 0x100 * 4,
            18 => 0x4000 + (r >> 8) % 0x1000,
            _ => (r >> 8) % 6,
        }
    }

    fn pick<T: Copy>(rng: &mut difftest::Rng, list: &[T]) -> T {
        list[rng.next_u32() as usize % list.len()]
    }

    /// A private stack buffer the typed side folds into native Rust: the old body's `sprintf`,
    /// `memset` and `StrHash` of it are internal, so the fake neither counts nor logs them and
    /// the map drops the entry the generated function's own profiling hook recorded.
    fn on_stack(address: u32) -> bool {
        address >= difftest::SP - 0x4000 && address < difftest::SP
    }

    /// The test's `map`: every call is compared as it is, except the `sprintf`, `memset` and
    /// `StrHash` calls on the old body's private stack buffers.
    fn keep(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let target = call[0] as u32;
        if (target == STR_HASH || target == SPRINTF || target == PRIVATE_MEMSET)
            && on_stack(call[1] as u32)
        {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    /// `sprintf(buffer, format, a2, a3)` for the formats of this module (`%d` only), as the C
    /// library formats them; returns the length.
    fn format_c(c: &mut Cpu, buffer: u32, format: u32, args: [u64; 2]) -> u64 {
        let mut out = Vec::new();
        let mut next = 0;
        let mut at = format;
        loop {
            let byte = c.lbu(at) as u8;
            at = at.wrapping_add(1);
            match byte {
                0 => break,
                b'%' => {
                    assert_eq!(c.lbu(at) as u8, b'd', "unsupported format");
                    at = at.wrapping_add(1);
                    out.extend((args[next] as u32 as i32).to_string().bytes());
                    next += 1;
                }
                _ => out.push(byte),
            }
        }
        for (i, byte) in out.iter().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), *byte as u64);
        }
        c.sb(buffer.wrapping_add(out.len() as u32), 0);
        out.len() as u64
    }

    macro_rules! fake_slots {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $target);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ee::$module::$slot)), $name);)*
            }
        };
    }

    // Every guest callee of the candidates: the callees answer from a per-seed table.

    /// The floats the fake float getters answer with (PS2-valid: no NaN or infinity), zero in
    /// both signs and the smallest denormal among them.
    const FLOATS: [u32; 16] = [
        0x0000_0000,
        0x3f80_0000,
        0x8000_0000,
        0x42c8_0000,
        0x3f00_0000,
        0x0000_0001,
        0x43b4_0000,
        0x4120_0000,
        0x3e80_0000,
        0x4049_0fdb,
        0x4420_0000,
        0xbf00_0000,
        0x42f0_0000,
        0x41a0_0000,
        0x3dcc_cccd,
        0x4000_0000,
    ];
    fake_slots!(
        (
            fake_00146e98,
            s01,
            OVERRIDE_00146E98,
            f_00146e98__generated,
            0x0014_6e98
        ),
        (
            fake_00147318,
            s01,
            OVERRIDE_00147318,
            f_00147318__generated,
            0x0014_7318
        ),
        (
            fake_00147488,
            s01,
            OVERRIDE_00147488,
            f_00147488__generated,
            0x0014_7488
        ),
        (
            fake_0014dc80,
            s01,
            OVERRIDE_0014DC80,
            f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            s01,
            OVERRIDE_0014DD58,
            f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            fake_0014ee58,
            s01,
            OVERRIDE_0014EE58,
            f_0014ee58__generated,
            0x0014_ee58
        ),
        (
            fake_00152948,
            s01,
            OVERRIDE_00152948,
            f_00152948__generated,
            0x0015_2948
        ),
        (
            fake_00152ba8,
            s01,
            OVERRIDE_00152BA8,
            f_00152ba8__generated,
            0x0015_2ba8
        ),
        (
            fake_00156a90,
            s01,
            OVERRIDE_00156A90,
            f_00156a90__generated,
            0x0015_6a90
        ),
        (
            fake_00156ae0,
            s01,
            OVERRIDE_00156AE0,
            f_00156ae0__generated,
            0x0015_6ae0
        ),
        (
            fake_00157bf0,
            s01,
            OVERRIDE_00157BF0,
            f_00157bf0__generated,
            0x0015_7bf0
        ),
        (
            fake_00187270,
            s02,
            OVERRIDE_00187270,
            f_00187270__generated,
            0x0018_7270
        ),
        (
            fake_00187318,
            s02,
            OVERRIDE_00187318,
            f_00187318__generated,
            0x0018_7318
        ),
        (
            fake_001877b0,
            s02,
            OVERRIDE_001877B0,
            f_001877b0__generated,
            0x0018_77b0
        ),
        (
            fake_00187920,
            s02,
            OVERRIDE_00187920,
            f_00187920__generated,
            0x0018_7920
        ),
        (
            fake_00187a38,
            s02,
            OVERRIDE_00187A38,
            f_00187a38__generated,
            0x0018_7a38
        ),
        (
            fake_00192740,
            s02,
            OVERRIDE_00192740,
            f_00192740__generated,
            0x0019_2740
        ),
        (
            fake_001927b0,
            s02,
            OVERRIDE_001927B0,
            f_001927b0__generated,
            0x0019_27b0
        ),
        (
            fake_00192918,
            s02,
            OVERRIDE_00192918,
            f_00192918__generated,
            0x0019_2918
        ),
        (
            fake_00192948,
            s02,
            OVERRIDE_00192948,
            f_00192948__generated,
            0x0019_2948
        ),
        (
            fake_00192970,
            s02,
            OVERRIDE_00192970,
            f_00192970__generated,
            0x0019_2970
        ),
        (
            fake_00193de0,
            s02,
            OVERRIDE_00193DE0,
            f_00193de0__generated,
            0x0019_3de0
        ),
        (
            fake_00194080,
            s02,
            OVERRIDE_00194080,
            f_00194080__generated,
            0x0019_4080
        ),
        (
            fake_00194440,
            s02,
            OVERRIDE_00194440,
            f_00194440__generated,
            0x0019_4440
        ),
        (
            fake_001a1cd0,
            s03,
            OVERRIDE_001A1CD0,
            f_001a1cd0__generated,
            0x001a_1cd0
        ),
        (
            fake_001a87d0,
            s03,
            OVERRIDE_001A87D0,
            f_001a87d0__generated,
            0x001a_87d0
        ),
        (
            fake_001a8918,
            s03,
            OVERRIDE_001A8918,
            f_001a8918__generated,
            0x001a_8918
        ),
        (
            fake_001a8b88,
            s03,
            OVERRIDE_001A8B88,
            f_001a8b88__generated,
            0x001a_8b88
        ),
        (
            fake_001a94d8,
            s03,
            OVERRIDE_001A94D8,
            f_001a94d8__generated,
            0x001a_94d8
        ),
        (
            fake_001a97b8,
            s03,
            OVERRIDE_001A97B8,
            f_001a97b8__generated,
            0x001a_97b8
        ),
        (
            fake_001a9bc0,
            s03,
            OVERRIDE_001A9BC0,
            f_001a9bc0__generated,
            0x001a_9bc0
        ),
        (
            fake_001a9c50,
            s03,
            OVERRIDE_001A9C50,
            f_001a9c50__generated,
            0x001a_9c50
        ),
        (
            fake_001c57c0,
            s03,
            OVERRIDE_001C57C0,
            f_001c57c0__generated,
            0x001c_57c0
        ),
        (
            fake_001ce3c8,
            s04,
            OVERRIDE_001CE3C8,
            f_001ce3c8__generated,
            0x001c_e3c8
        ),
        (
            fake_001ce6f0,
            s04,
            OVERRIDE_001CE6F0,
            f_001ce6f0__generated,
            0x001c_e6f0
        ),
        (
            fake_001ce758,
            s04,
            OVERRIDE_001CE758,
            f_001ce758__generated,
            0x001c_e758
        ),
        (
            fake_001ced90,
            s04,
            OVERRIDE_001CED90,
            f_001ced90__generated,
            0x001c_ed90
        ),
        (
            fake_001d3ec8,
            s04,
            OVERRIDE_001D3EC8,
            f_001d3ec8__generated,
            0x001d_3ec8
        ),
        (
            fake_001d3f80,
            s04,
            OVERRIDE_001D3F80,
            f_001d3f80__generated,
            0x001d_3f80
        ),
        (
            fake_001d53b0,
            s04,
            OVERRIDE_001D53B0,
            f_001d53b0__generated,
            0x001d_53b0
        ),
        (
            fake_001d83a8,
            s04,
            OVERRIDE_001D83A8,
            f_001d83a8__generated,
            0x001d_83a8
        ),
        (
            fake_001d8700,
            s04,
            OVERRIDE_001D8700,
            f_001d8700__generated,
            0x001d_8700
        ),
        (
            fake_001d8de0,
            s04,
            OVERRIDE_001D8DE0,
            f_001d8de0__generated,
            0x001d_8de0
        ),
        (
            fake_001d9308,
            s04,
            OVERRIDE_001D9308,
            f_001d9308__generated,
            0x001d_9308
        ),
        (
            fake_001da110,
            s04,
            OVERRIDE_001DA110,
            f_001da110__generated,
            0x001d_a110
        ),
        (
            fake_00227f80,
            s05,
            OVERRIDE_00227F80,
            f_00227f80__generated,
            0x0022_7f80
        ),
        (
            fake_00228238,
            s05,
            OVERRIDE_00228238,
            f_00228238__generated,
            0x0022_8238
        ),
        (
            fake_0023c898,
            s06,
            OVERRIDE_0023C898,
            f_0023c898__generated,
            0x0023_c898
        ),
        (
            fake_0023c8d0,
            s06,
            OVERRIDE_0023C8D0,
            f_0023c8d0__generated,
            0x0023_c8d0
        ),
        (
            fake_0023c8f0,
            s06,
            OVERRIDE_0023C8F0,
            f_0023c8f0__generated,
            0x0023_c8f0
        ),
        (
            fake_0023caa0,
            s06,
            OVERRIDE_0023CAA0,
            f_0023caa0__generated,
            0x0023_caa0
        ),
        (
            fake_0023d618,
            s06,
            OVERRIDE_0023D618,
            f_0023d618__generated,
            0x0023_d618
        ),
        (
            fake_0023fae0,
            s06,
            OVERRIDE_0023FAE0,
            f_0023fae0__generated,
            0x0023_fae0
        ),
        (
            fake_0023fb18,
            s06,
            OVERRIDE_0023FB18,
            f_0023fb18__generated,
            0x0023_fb18
        ),
        (
            fake_0023fb58,
            s06,
            OVERRIDE_0023FB58,
            f_0023fb58__generated,
            0x0023_fb58
        ),
        (
            fake_002419d8,
            s06,
            OVERRIDE_002419D8,
            f_002419d8__generated,
            0x0024_19d8
        ),
        (
            fake_00265458,
            s07,
            OVERRIDE_00265458,
            f_00265458__generated,
            0x0026_5458
        ),
        (
            fake_00265568,
            s07,
            OVERRIDE_00265568,
            f_00265568__generated,
            0x0026_5568
        ),
        (
            fake_00265688,
            s07,
            OVERRIDE_00265688,
            f_00265688__generated,
            0x0026_5688
        ),
        (
            fake_00265700,
            s07,
            OVERRIDE_00265700,
            f_00265700__generated,
            0x0026_5700
        ),
        (
            fake_00265768,
            s07,
            OVERRIDE_00265768,
            f_00265768__generated,
            0x0026_5768
        ),
        (
            fake_0029ce70,
            s08,
            OVERRIDE_0029CE70,
            f_0029ce70__generated,
            0x0029_ce70
        ),
        (
            fake_002a4550,
            s08,
            OVERRIDE_002A4550,
            f_002a4550__generated,
            0x002a_4550
        ),
        (
            fake_002b11b0,
            s08,
            OVERRIDE_002B11B0,
            f_002b11b0__generated,
            0x002b_11b0
        ),
        (
            fake_002b3a98,
            s08,
            OVERRIDE_002B3A98,
            f_002b3a98__generated,
            0x002b_3a98
        ),
        (
            fake_002c2688,
            s08,
            OVERRIDE_002C2688,
            f_002c2688__generated,
            0x002c_2688
        ),
        (
            fake_00317670,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_00317d70,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            0x0031_7d70
        ),
        (
            fake_00317e30,
            s10,
            OVERRIDE_00317E30,
            f_00317e30__generated,
            0x0031_7e30
        ),
        (
            fake_00317e98,
            s10,
            OVERRIDE_00317E98,
            f_00317e98__generated,
            0x0031_7e98
        ),
        (
            fake_003184e8,
            s10,
            OVERRIDE_003184E8,
            f_003184e8__generated,
            0x0031_84e8
        ),
        (
            fake_00320bf0,
            s10,
            OVERRIDE_00320BF0,
            f_00320bf0__generated,
            0x0032_0bf0
        ),
        (
            fake_00397140,
            s13,
            OVERRIDE_00397140,
            f_00397140__generated,
            0x0039_7140
        ),
        (
            fake_00397740,
            s13,
            OVERRIDE_00397740,
            f_00397740__generated,
            0x0039_7740
        ),
        (
            fake_00397870,
            s13,
            OVERRIDE_00397870,
            f_00397870__generated,
            0x0039_7870
        ),
        (
            fake_00397cc0,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            fake_00398380,
            s13,
            OVERRIDE_00398380,
            f_00398380__generated,
            0x0039_8380
        ),
        (
            fake_0039a738,
            s13,
            OVERRIDE_0039A738,
            f_0039a738__generated,
            0x0039_a738
        ),
        (
            fake_0039b960,
            s13,
            OVERRIDE_0039B960,
            f_0039b960__generated,
            0x0039_b960
        ),
        (
            fake_0039c778,
            s13,
            OVERRIDE_0039C778,
            f_0039c778__generated,
            0x0039_c778
        ),
        (
            fake_0039c870,
            s13,
            OVERRIDE_0039C870,
            f_0039c870__generated,
            0x0039_c870
        ),
        (
            fake_0039d860,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            0x0039_d860
        ),
        (
            fake_0039e2a0,
            s13,
            OVERRIDE_0039E2A0,
            f_0039e2a0__generated,
            0x0039_e2a0
        ),
        (
            fake_0039e318,
            s13,
            OVERRIDE_0039E318,
            f_0039e318__generated,
            0x0039_e318
        ),
        (
            fake_0039e390,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            0x0039_e390
        ),
        (
            fake_0039e4c0,
            s13,
            OVERRIDE_0039E4C0,
            f_0039e4c0__generated,
            0x0039_e4c0
        ),
        (
            fake_0039f190,
            s13,
            OVERRIDE_0039F190,
            f_0039f190__generated,
            0x0039_f190
        ),
        (
            fake_0039f238,
            s13,
            OVERRIDE_0039F238,
            f_0039f238__generated,
            0x0039_f238
        ),
        (
            fake_0039f400,
            s13,
            OVERRIDE_0039F400,
            f_0039f400__generated,
            0x0039_f400
        ),
        (
            fake_0039fcc8,
            s13,
            OVERRIDE_0039FCC8,
            f_0039fcc8__generated,
            0x0039_fcc8
        ),
        (
            fake_0039fd38,
            s13,
            OVERRIDE_0039FD38,
            f_0039fd38__generated,
            0x0039_fd38
        ),
        (
            fake_003a0c50,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            fake_003a0d00,
            s13,
            OVERRIDE_003A0D00,
            f_003a0d00__generated,
            0x003a_0d00
        ),
        (
            fake_003a1000,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            0x003a_1000
        ),
        (
            fake_003dbca0,
            s14,
            OVERRIDE_003DBCA0,
            f_003dbca0__generated,
            0x003d_bca0
        ),
        (
            fake_003e6448,
            s14,
            OVERRIDE_003E6448,
            f_003e6448__generated,
            0x003e_6448
        ),
        (
            fake_00413af8,
            s15,
            OVERRIDE_00413AF8,
            f_00413af8__generated,
            0x0041_3af8
        ),
        (
            fake_00416210,
            s15,
            OVERRIDE_00416210,
            f_00416210__generated,
            0x0041_6210
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
    );

    fn fake_miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        // Private stack buffers the typed side folds away: the old body's sprintf, memset and
        // hash of them are answered here, uncounted.
        if on_stack(a0 as u32) {
            if target == SPRINTF {
                let args = [c.g[A2][0], c.g[A3][0]];
                let format = c.g[A1][0] as u32;
                c.g[V0][0] = format_c(c, a0 as u32, format, args);
                c.pc = c.g[RA][0] as u32;
                return;
            }
            if target == STR_HASH {
                let hash = crate::ui_boundaries::str_hash(c, a0 as u32);
                c.g[V0][0] = sx(hash);
                c.pc = c.g[RA][0] as u32;
                return;
            }
            if target == PRIVATE_MEMSET {
                c.g[V0][0] = a0;
                c.pc = c.g[RA][0] as u32;
                return;
            }
        }
        // The wide-string length of the real text the typed side measures in Rust.
        if target == WSTRLEN && c.bus.read32(PDA_REAL) != 0 {
            let text = a0 as u32;
            let mut length = 0u32;
            while c.lhu(text.wrapping_add(2 * length)) != 0 {
                length += 1;
            }
            c.g[V0][0] = length as u64;
            c.pc = c.g[RA][0] as u32;
            return;
        }
        let n = c.bus.read32(COUNT);
        assert!(n < 128, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        let seed = c.bus.read32(SEED);
        let hash = if target == STR_HASH {
            sx(crate::ui_boundaries::str_hash(c, a0 as u32))
        } else {
            0
        };
        fakes::fake_call(c, target);
        journal_call(c, n, target);
        let null_ok = c.bus.read32(NULL_OK) != 0;
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        match target {
            STR_HASH => answer = hash,
            MC_MANAGER_GET => answer = MGR_OBJ as u64,
            BE_GET_INSTANCE => answer = INSTANCE_OBJ as u64,
            BE_GET_INTERFACE => answer = IFACE_OBJ as u64,
            FIND_OBJECT => {
                answer = if null_ok && answer & 3 == 0 {
                    0
                } else {
                    widget(answer as u32) as u64
                }
            }
            CREATE_SCREEN => {
                answer = if (seed + n) % 5 == 0 {
                    0
                } else {
                    SCREEN_OBJ as u64
                }
            }
            UI_LOOKUP_FRAME => {
                answer = [0xffff, 3, 0, 0x1_0000_ffff, 9, 0xffff][answer as usize % 6]
            }
            UI_FIND_TEXT_ENTRY => answer = ENTRY_OBJ as u64,
            PEAK_RECORD | PEAK_RECORD_ITEM => answer = RECORD_OBJ as u64,
            NETFE_CREATE_POPUP | MEM_ALLOC_NAMED => answer = POPUP_OBJ as u64,
            MEM_ALLOC_ALIGNED if c.bus.read32(PDA_REAL) != 0 => {
                answer = (PDA_ALLOC + 0x100 * (n % 16)) as u64
            }
            LOCALE_GET_TARGET if c.bus.read32(PDA_REAL) != 0 => {
                answer = c.bus.read64(PDA_FORMAT_WORD)
            }
            MEM_ALLOC_ALIGNED => answer = SCRATCH as u64,
            WSTRLEN => answer = [0, 1, 2, 5, u64::MAX - 7, 3][answer as usize % 6],
            TROPHY_COUNT_ENTRIES => {
                answer = [0, 1, 3, 5, u64::MAX, 0x1_0000_0002, 4][answer as usize % 7]
            }
            TROPHY_QUERY_REWARD => answer = [u64::MAX, 0, 2, 7, u64::MAX, 1][answer as usize % 6],
            PEAK_QUERY => answer &= 1,
            BR_FIND_ROW_INDEX => answer = [u64::MAX, 0, 1, 2, 5, u64::MAX][answer as usize % 6],
            _ => {}
        }
        c.g[V0][0] = answer;
        c.f[0] = FLOATS[(difftest::fakes::mix((n as u64) << 8 ^ target as u64) % 16) as usize];
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// Records the lent buffer a call consumes (the stack addresses differ between the two
    /// sides, the words in them must not): the colour vector of the widget colour slot, by call
    /// index.
    fn journal_call(c: &mut Cpu, n: u32, target: u32) {
        if c.bus.read32(TEXT_JOURNAL) != 0
            && (target == POPUP_SHOW_TARGET || target == UI_SET_TEXT_BUFFER_WIDGET)
        {
            // The wide text lent in `a1` (the stack addresses differ between the two sides, the
            // text must not): up to its NUL, 31 units at most.
            let a1 = c.g[A1][0] as u32;
            let entry = JOURNAL + 0x40 * n;
            let mut ended = false;
            for i in 0..31u32 {
                let unit = if ended {
                    0
                } else {
                    c.bus.read16(a1.wrapping_add(2 * i))
                };
                ended |= unit == 0;
                c.bus.write16(entry + 2 * i, unit);
            }
            c.bus.write16(entry + 62, 0);
        }
        if target == COLOR_TARGET {
            let a1 = c.g[A1][0] as u32;
            let entry = JOURNAL + 0x40 * n;
            for i in 0..4u32 {
                let value = c.bus.read32(a1.wrapping_add(4 * i));
                c.bus.write32(entry + 4 * i, value);
            }
        }
    }

    fn fill_words(c: &mut Cpu, rng: &mut difftest::Rng, base: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            let value = word(rng);
            c.bus.write32(base + offset, value);
        }
    }

    /// The generic vtable: `{ delta, 0, FAKE + 0x10 * entry }` for every 8-byte entry.
    fn fill_vtable(c: &mut Cpu, rng: &mut difftest::Rng, base: u32) {
        for entry in 0..GVT_BYTES / 8 {
            let delta = (rng.next_u32() % 9) * 4;
            c.bus.write16(base + 8 * entry, delta as u16);
            c.bus.write16(base + 8 * entry + 2, 0);
            c.bus
                .write32(base + 8 * entry + 4, fakes::FAKE + 0x10 * (entry % 0x100));
        }
    }

    fn gp_addr(offset: i32) -> u32 {
        GAME_GP.wrapping_add(offset as u32)
    }

    fn hash_at(c: &mut Cpu, string: u32) -> u32 {
        crate::ui_boundaries::str_hash(c, string)
    }

    /// The hash of `name` written as a C string into the string area.
    fn hash_of_bytes(c: &mut Cpu, name: &[u8]) -> u32 {
        for (i, byte) in name.iter().enumerate() {
            c.bus.write8(STR_AREA + 0x100 + i as u32, *byte);
        }
        c.bus.write8(STR_AREA + 0x100 + name.len() as u32, 0);
        hash_at(c, STR_AREA + 0x100)
    }

    /// The machine every test starts from: the objects the bodies reach, biased random contents,
    /// the generic vtable behind every object that has one, the callee answers and the global
    /// words; the entry's family then fixes the fields it branches on.
    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3807_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        if entry == 0x0019_3338 {
            difftest::put_c_str(c, 0x004a_1788, "11");
        }
        // The option names the old `OnWidgetCreated` prints (the typed side formats them
        // natively): the fixture's `sprintf` reads the format.
        if entry == 0x001d_9f38 {
            difftest::put_c_str(c, la(0x0046_0000, 0x7a10), "TextOption%d");
        }
        install_fakes();
        fakes::hook(0x002c_26d0, fake_002c26d0);
        c.hooks.miss = fake_miss;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(PDA_REAL, 0);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(
            UNWIND_AT,
            if seed < 12 {
                u32::MAX
            } else {
                (seed - 12) % 40
            },
        );
        c.bus.write32(NULL_OK, 0);
        for offset in (0..0x800u32).step_by(4) {
            c.bus.write32(difftest::SP - 0x800 + offset, 0);
        }
        for (base, bytes) in [
            (THIS, 0x1000),
            (ENGINE_OBJ, 0x100),
            (SCREEN_OBJ, 0x100),
            (MGR_OBJ, 0x800),
            (CARD_OBJ, 0x100),
            (APP_OBJ, 0x100),
            (IFACE_OBJ, 0x100),
            (AUDIO_OBJ, 0x100),
            (MENU_OBJ, 0x100),
            (LOCALE_OBJ, 0x100),
            (ENGINE_ITEM, 0x100),
            (POPUP_OBJ, 0x200),
            (RECORD_OBJ, 0x100),
            (PLAYER0, 0x100),
            (PLAYER1, 0x100),
            (FIRST_OBJ, 0x100),
            (ENTRY_OBJ, 0x100),
            (HOLDER_OBJ, 0x100),
            (WIDGETS, 0x1000),
        ] {
            fill_words(c, &mut rng, base, bytes);
        }
        fill_vtable(c, &mut rng, GVT);
        for n in 0..128u32 {
            let value: u64 = match rng.next_u32() % 10 {
                0 | 1 => 0,
                2 => 1,
                3 => 2,
                4 | 5 => widget(rng.next_u32()) as u64,
                6 => wide(pointer(&mut rng), rng.next_u32()),
                7 => 0x18,
                8 => u64::MAX,
                _ => 0x1_0000_0000 | rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        // The object graph every family shares.
        c.bus.write32(THIS + VTABLE, GVT);
        c.bus.write32(THIS + ENGINE, ENGINE_OBJ);
        c.bus.write32(THIS + SCREEN, SCREEN_OBJ);
        c.bus.write32(ENGINE_OBJ, ENGINE_ITEM);
        c.bus.write32(ENGINE_ITEM + 4, GVT);
        c.bus.write32(ENGINE_OBJ + 0xc, MENU_OBJ);
        c.bus.write32(MENU_OBJ + VTABLE, GVT);
        c.bus.write32(CARD_OBJ, GVT);
        c.bus.write32(MGR_OBJ + 0x434, CARD_OBJ);
        c.bus.write32(MGR_OBJ + 0x748, GVT);
        c.bus.write32(APP_OBJ + 0x84, HOLDER_OBJ);
        c.bus.write32(HOLDER_OBJ + 0x48, ENGINE_OBJ);
        c.bus.write32(APP_OBJ + 0x8c, LOCALE_OBJ);
        c.bus.write32(LOCALE_OBJ + 4, GVT);
        c.bus.write32(APP_OBJ + 0xb0, PLAYER0);
        c.bus.write32(APP_OBJ + 0xb4, PLAYER1);
        c.bus.write32(POPUP_OBJ + VTABLE, GVT);
        c.bus.write32(RECORD_OBJ + 8, STR_AREA);
        for (i, byte) in b"Peak\0".iter().enumerate() {
            c.bus.write8(STR_AREA + i as u32, *byte);
        }
        for k in 0..16 {
            c.bus.write32(widget(k) + VTABLE, GVT);
        }
        for offset in [0x44u32, 0x48, 0x4c] {
            for k in 0..16 {
                let float = FLOATS[(rng.next_u32() % 16) as usize];
                c.bus.write32(widget(k) + offset, float);
            }
        }
        let online = pick(&mut rng, &[0u32, 1, 1, 0, 2]);
        let audio = pick(&mut rng, &[0u32, AUDIO_OBJ, AUDIO_OBJ]);
        for (offset, value) in [
            (-0x848, APP_OBJ),
            (-0x1c38, THIS),
            (-0x1680, online),
            (0x2dc, audio),
            (-0x9e4, pick(&mut rng, &[0u32, POPUP_OBJ, widget(1)])),
        ] {
            c.bus.write32(gp_addr(offset), value);
        }
        let float_words: [i32; 5] = [-0x59cc, -0x59c8, -0x59c4, -0x59c0, -0x59bc];
        for offset in float_words {
            let float = FLOATS[(rng.next_u32() % 16) as usize];
            c.bus.write32(gp_addr(offset), float);
        }
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        let mut regs = [
            wide(THIS, seed),
            random,
            random.rotate_left(17),
            random.rotate_left(33),
            random.rotate_left(5),
        ];
        match entry {
            0x0018_6b50..=0x0018_7c18 | 0x001d_e940..=0x001d_e950 => {
                setup_memcard(c, &mut rng, seed, entry, &mut regs)
            }
            0x0019_27b0..=0x0019_4440 => setup_bragging(c, &mut rng, seed, entry, &mut regs),
            0x001c_cf00 | 0x001c_e468 => {
                c.bus.write32(
                    THIS + SCREEN,
                    pick(&mut rng, &[0u32, SCREEN_OBJ, SCREEN_OBJ]),
                );
                c.bus.write32(NULL_OK, 1);
                regs[1] = wide(STR_AREA, seed);
            }
            0x001d_3780..=0x001d_3f80 => setup_peak(c, &mut rng, seed, entry, &mut regs),
            0x001d_9db8..=0x001d_a530 => setup_nethelp(c, &mut rng, seed, entry, &mut regs),
            0x0020_a1a8 => {
                let mode = rng.next_u32() % 8;
                let noise = rng.next_u32() & 0x003f_ffff;
                c.bus.write32(0x0053_5610, mode << 22 | noise);
                regs[0] = pick(
                    &mut rng,
                    &[
                        0u64,
                        59,
                        60,
                        3599,
                        3600,
                        u64::MAX,
                        0x7fff_ffff,
                        0x8000_0000,
                        125,
                        0x1_0000_0005,
                    ],
                );
            }
            0x0020_d110 | 0x0020_d190 => {
                let slot = pick(&mut rng, &[0u32, POPUP_OBJ, POPUP_OBJ]);
                c.bus.write32(gp_addr(-0x9e4), slot);
                c.bus.write32(NULL_OK, 1);
            }
            0x0020_a778 => setup_pda_init(c, &mut rng, seed),
            0x0021_ca88 | 0x0021_caa8 => {}
            0x0028_9bb8 => {
                regs[0] = wide(AUDIO_SYS, seed);
                c.bus
                    .write32(AUDIO_SYS + 0x5fb4, pick(&mut rng, &[0u32, 1, 1, 7]));
                c.bus
                    .write32(AUDIO_SYS + 0x5828, pick(&mut rng, &[0u32, 1, 3]));
            }
            _ => {}
        }
        c.g[A0][0] = regs[0];
        c.g[A1][0] = regs[1];
        c.g[A2][0] = regs[2];
        c.g[A3][0] = regs[3];
        c.g[T0][0] = regs[4];
    }

    /// The memory-card state: the singleton word, the stage, the manager's fields and the flags
    /// the scan functions branch on.
    fn setup_memcard(
        c: &mut Cpu,
        rng: &mut difftest::Rng,
        seed: u32,
        entry: u32,
        regs: &mut [u64; 5],
    ) {
        c.bus.write32(
            THIS + 0x19c,
            pick(rng, &[0x15u32, 0xa, 4, 0x14, 0, 7, 0x15, 0x14]),
        );
        c.bus.write32(THIS + 0x1ac, pick(rng, &[0u32, 0, 1]));
        c.bus.write32(THIS + 0x1c0, pick(rng, &[6u32, 3, 6, 0]));
        c.bus
            .write32(THIS + 0x22c, pick(rng, &[0u32, 1, 2, 3, 7, u32::MAX]));
        c.bus.write32(THIS + 0x230, pick(rng, &[0u32, 5, 0x100]));
        c.bus.write32(THIS + 0x234, pick(rng, &[0u32, 1]));
        c.bus
            .write32(THIS + 0x238, pick(rng, &[0u32, 1, 2, 3, 6, u32::MAX]));
        c.bus.write32(
            gp_addr(-0x1c34),
            pick(rng, &[0u32, 1, 2, 3, 4, 5, u32::MAX, 4, 0x1_0000]),
        );
        c.bus.write32(gp_addr(-0x1c3c), rng.next_u32());
        c.bus.write32(MGR_OBJ + 0x428, pick(rng, &[0u32, 5]));
        c.bus.write32(MGR_OBJ + 0x43c, pick(rng, &[0u32, 1, 3]));
        c.bus.write32(MGR_OBJ + 0x440, pick(rng, &[0u32, 0, 2]));
        c.bus.write32(MGR_OBJ + 0xf8, rng.next_u32());
        // The widget lookups of `Update` may find nothing (its marker is checked).
        if entry == 0x0018_6bf0 {
            c.bus.write32(NULL_OK, 1);
        }
        if entry == 0x0018_7580 {
            regs[2] = pick(
                rng,
                &[0xfu64, 0x10, 0xf, 0x10, 5, 0x1_0000_000f, 0x1_0000_0010, 0],
            );
        }
        if matches!(
            entry,
            0x0018_6c98 | 0x0018_6d60 | 0x0018_7360 | 0x0018_76a8 | 0x0018_77b0
        ) {
            setup_mc_message(c, rng, seed, entry);
        }
        let _ = seed;
    }

    /// The memory-card messages: the old body's text callees run real code (the slot name, the
    /// product code, the tag, the status line, the formatter), so the locale answers one of a few
    /// real wide formats (with the arguments the entry formats) and the texts that reach the
    /// popup slot or `SetTextBuffer` are journaled. The state's popup object is the fixture's
    /// popup, the manager's slot number walks the `n + 1` edges, and the manager's state word
    /// (read by `v26`) hits the compare chain's values, the neighbours and the status line's other
    /// arms.
    fn setup_mc_message(c: &mut Cpu, rng: &mut difftest::Rng, seed: u32, entry: u32) {
        c.bus.write32(PDA_REAL, 1);
        c.bus.write32(TEXT_JOURNAL, 1);
        difftest::put_c_str(c, STR_SLOT_NAME, "%d");
        let formats: &[&str] = match entry {
            // One wide argument (the slot name).
            0x0018_6c98 | 0x0018_76a8 => &["%s", "[%s]", "Memory card %s", "none", ">%s<"],
            // The slot name and a number.
            _ => &["%s %d", "%s: %d blocks", "no args", "%s", "%s%d"],
        };
        for (k, text) in formats.iter().enumerate() {
            let base = PDA_FORMATS + 0x100 * k as u32;
            for (i, unit) in text.encode_utf16().chain(std::iter::once(0)).enumerate() {
                c.bus.write16(base + 2 * i as u32, unit);
            }
        }
        let format = PDA_FORMATS + 0x100 * ((seed / 3) % formats.len() as u32);
        c.bus.write64(PDA_FORMAT_WORD, format as u64);
        c.bus.write32(THIS + 0x218, POPUP_OBJ);
        c.bus.write32(
            MGR_OBJ + 0x428,
            pick(
                rng,
                &[0u32, 1, 5, 8, 9, 98, 99, 0x7fff_ffff, u32::MAX, 0xffff_fffe],
            ),
        );
        let kinds = [
            0x1fu32,
            0x21,
            0x20,
            0x22,
            0x31,
            0x32,
            0x33,
            0x35,
            0x36,
            0x34,
            2,
            3,
            6,
            0,
            1,
            4,
            5,
            0x30,
            0x37,
            0x1e,
            0x23,
            7,
            0xd,
            u32::MAX,
        ];
        c.bus
            .write32(MGR_OBJ + 0x130, kinds[(seed as usize / 2) % kinds.len()]);
        if entry == 0x0018_77b0 {
            // The save name's format, widened by real code into a 32-byte frame buffer (on hash
            // words it runs over the old frame's saved `ra`), and the product code and tags it is
            // filled with (own values).
            for (at, text) in [
                (STR_SAVE_NAME_FORMAT, "%s-%s*"),
                (STR_PRODUCT_CODE, "PRODUCT0001"),
                (STR_TAG_NEW, "NEW"),
                (STR_TAG_CURRENT, "CUR"),
                (STR_TAG_OTHER, "OTH"),
            ] {
                difftest::put_c_str(c, at, text);
            }
            c.bus.write32(NULL_OK, (seed % 3 == 0) as u32);
        } else {
            c.bus.write32(NULL_OK, 0);
        }
    }

    /// The map of the memory-card message tests: the owned text cores replace the old callees
    /// that wrote the private stack buffers (slot name, product code, tag, status line, the
    /// ASCII widening); their calls are not compared, everything else is.
    fn mc_keep(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let stack = |lane: usize| on_stack(call[lane] as u32);
        match call[0] as u32 {
            0x0024_1dc8 | 0x0024_1e18 if stack(2) => fakes::Map::Drop(0),
            0x0024_1d40 if stack(3) => fakes::Map::Drop(0),
            0x0024_1aa0 | 0x002c_2540 | 0x002c_2508 if stack(1) => fakes::Map::Drop(0),
            _ => keep(c, call),
        }
    }

    /// The bragging-rights state: the two rows with their cells, the flags and the defaults
    /// table, and the widget names the creation and action entries look at.
    fn setup_bragging(
        c: &mut Cpu,
        rng: &mut difftest::Rng,
        seed: u32,
        entry: u32,
        regs: &mut [u64; 5],
    ) {
        c.bus.write32(NULL_OK, 1);
        let row0 = pick(rng, &[widget(0), widget(0), 0]);
        c.bus.write32(THIS + 0x6d0, row0);
        c.bus.write32(THIS + 0x704, widget(1));
        for k in 0..8u32 {
            let a = pick(rng, &[widget(2 + k), widget(2 + k), 0]);
            let b = pick(rng, &[widget(2 + k), widget(2 + k), 0]);
            c.bus.write32(THIS + 0x6d8 + 4 * k, a);
            c.bus.write32(THIS + 0x70c + 4 * k, b);
        }
        c.bus.write32(THIS + 0x6f8, pick(rng, &[0u32, 1, 0x10]));
        c.bus.write32(THIS + 0x72c, pick(rng, &[0u32, 1, 0x10]));
        c.bus.write32(THIS + 0x738, DEFAULTS);
        for k in 0..0x80u32 {
            let byte = pick(rng, &[0xffu8, 0, 1, 5, 7, 0x20, 0xff]);
            c.bus.write8(DEFAULTS + k, byte);
        }
        for k in 0..16 {
            let w = widget(k);
            c.bus.write8(w + 0x95, pick(rng, &[0u8, 1, 2, 7, 8, 0xff]));
            c.bus
                .write32(w + 0x18, pick(rng, &[0u32, 1, 0x838, 0x838, 5]));
        }
        match entry {
            0x0019_27b0 => {
                regs[0] = addi(THIS as u64, pick(rng, &[0x6d0i32, 0x704]));
            }
            0x0019_3650 => {
                let names = [
                    la(0x004a_0000, 0x17a0),
                    la(0x004a_0000, 0x17a8),
                    la(0x0046_0000, -0x2c8),
                    la(0x0046_0000, -0x2b8),
                    la(0x0046_0000, -0x2a8),
                    la(0x0046_0000, -0x298),
                    la(0x0046_0000, -0x288),
                    la(0x0046_0000, -0x278),
                ];
                let choice = rng.next_u32() as usize % (names.len() + 18);
                let hash = if choice < names.len() {
                    hash_at(c, names[choice])
                } else if choice < names.len() + 16 {
                    let k = (choice - names.len()) as u8;
                    hash_of_bytes(c, &[b'1' + k / 8, b'1' + k % 8])
                } else {
                    rng.next_u32()
                };
                c.bus.write32(widget(0) + 0x38, hash);
                regs[1] = wide(widget(0), seed);
            }
            0x0019_38f8 => {
                let action = pick(
                    rng,
                    &[1u64, 2, 3, 4, 5, 6, 7, 8, 9, 0, 10, 0x1_0000_0005, u64::MAX],
                );
                regs[1] = wide(widget(pick(rng, &[0u32, 1, 2, 3])), seed);
                regs[2] = action;
            }
            0x0019_3cf8 => {
                let target = pick(rng, &[widget(0), widget(1), widget(0), widget(5)]);
                regs[1] = if rng.next_u32() % 5 == 0 {
                    wide(target, 1)
                } else {
                    target as u64
                };
                regs[2] = pick(rng, &[5u64, 6, 7, 8, 9, 4, 10, 0x1_0000_0005, 0]);
            }
            0x0019_4168 => {
                regs[1] = wide(widget(pick(rng, &[0u32, 1, 2])), seed);
            }
            0x0019_4440 => {
                regs[2] = pick(rng, &[0xfu64, 0xf, 3, 0x1_0000_000f, 0]);
            }
            _ => {}
        }
    }

    /// The peak room state: the mode words, the widget tables and the name hash of the widget
    /// a creation entry files.
    fn setup_peak(
        c: &mut Cpu,
        rng: &mut difftest::Rng,
        seed: u32,
        entry: u32,
        regs: &mut [u64; 5],
    ) {
        c.bus.write32(NULL_OK, 1);
        c.bus
            .write32(THIS + 0x44, pick(rng, &[0u32, 1, 0xff, 0x80, 0x102]));
        c.bus.write32(THIS + 0xdc, rng.next_u32() % 5);
        c.bus.write32(THIS + 0xe0, pick(rng, &[0u32, 1, 2, 3]));
        c.bus
            .write32(THIS + 0xd0, pick(rng, &[0u32, widget(3), widget(4)]));
        for offset in (0x48u32..0xd0).step_by(4) {
            c.bus.write32(THIS + offset, widget(2 + offset / 4));
        }
        for offset in [0x48u32, 0x4c, 0x50, 0x54] {
            c.bus
                .write32(THIS + offset, pick(rng, &[0u32, widget(2 + offset / 4)]));
        }
        match entry {
            0x001d_38f8 => {
                crate::event_names::fill(c, EVENT_NAME_TEXT);
                let mut names = vec![
                    la(0x0046_0000, 0x6e60),
                    la(0x004a_0000, 0x1fa8),
                    la(0x004a_0000, 0x1fb0),
                    la(0x0046_0000, 0x488),
                ];
                for table in [0x0044_15f0u32, 0x0044_15e0] {
                    for i in 0..4 {
                        names.push(c.lw(table + 4 * i) as u32);
                    }
                }
                for table in [
                    0x0044_1588u32,
                    0x0044_1570,
                    0x0044_1540,
                    0x0044_1558,
                    0x0044_15a0,
                    0x0044_15b8,
                ] {
                    for i in 0..5 {
                        names.push(c.lw(table + 4 * i) as u32);
                    }
                }
                let choice = rng.next_u32() as usize % (names.len() + 3);
                let hash = if choice < names.len() {
                    hash_at(c, names[choice])
                } else {
                    rng.next_u32()
                };
                c.bus.write32(widget(0) + 0x38, hash);
                regs[1] = wide(widget(0), seed);
            }
            0x001d_3c80 => {
                regs[1] = pick(rng, &[wide(widget(0), seed), 0, wide(widget(1), seed)]);
                regs[2] = pick(rng, &[1u64, 5, 6, 7, 0, 3, 0x1_0000_0005, 6, 5]);
                c.bus
                    .write32(widget(0) + 0x18, pick(rng, &[0u32, 1, 2, 3, 4]));
                c.bus
                    .write32(widget(1) + 0x18, pick(rng, &[0u32, 1, 2, 3, 4]));
            }
            0x001d_3e08 => {
                regs[1] = wide(widget(0), seed);
                regs[2] = pick(rng, &[6u64, 5, 7, 8, 9, 10, 0x1_0000_0006, 0, 6]);
            }
            0x001d_3ec8 | 0x001d_3f80 => {
                regs[1] = pick(rng, &[0u64, 1, 2, 4, 0x1_0000_0001]);
            }
            _ => {}
        }
    }

    /// The net help popup: the texts, the button table, the widget slots and the name hash of
    /// the widget a creation entry files.
    fn setup_nethelp(
        c: &mut Cpu,
        rng: &mut difftest::Rng,
        seed: u32,
        entry: u32,
        regs: &mut [u64; 5],
    ) {
        c.bus.write32(NULL_OK, 1);
        c.bus
            .write32(THIS + 0x20, pick(rng, &[0u32, widget(6), widget(7)]));
        c.bus.write32(THIS + 0x50, pick(rng, &[0u32, 1, 1]));
        c.bus
            .write32(THIS + 0x48, pick(rng, &[0u32, 3, 7, 9, u32::MAX, 5, 1]));
        for offset in [0x54u32, 0x58, 0x5c, 0x60, 0x64] {
            c.bus
                .write32(THIS + offset, pick(rng, &[0u32, 0x1234, 7, 0]));
        }
        for k in 0..7u32 {
            c.bus
                .write32(THIS + 0x68 + 4 * k, pick(rng, &[0u32, 0x55, 9]));
            c.bus
                .write32(THIS + 0x84 + 4 * k, pick(rng, &[0u32, 1, 4, 8, 3]));
            c.bus.write32(THIS + 0xb4 + 4 * k, widget(2 + k));
        }
        for offset in [0xa8u32, 0xac, 0xb0] {
            c.bus.write32(THIS + offset, widget(offset / 4));
        }
        for k in 0..9u32 {
            c.bus.write32(THIS + 0xd0 + 4 * k, widget(9 + k));
        }
        c.bus
            .write32(PLAYER0, pick(rng, &[0u32, FIRST_OBJ, FIRST_OBJ]));
        c.bus
            .write32(PLAYER1, pick(rng, &[0u32, FIRST_OBJ, FIRST_OBJ]));
        c.bus.write32(FIRST_OBJ, pick(rng, &[0u32, 1, 7]));
        match entry {
            0x001d_9f38 => {
                let names = [
                    la(0x0046_0000, 0x79b0),
                    la(0x004a_0000, 0x2040),
                    la(0x0046_0000, 0x79c0),
                    la(0x004a_0000, 0x2048),
                    la(0x0046_0000, 0x79d0),
                    la(0x0046_0000, 0x79e0),
                    la(0x0046_0000, 0x79f0),
                    la(0x0046_0000, 0x7a00),
                    la(0x004a_0000, 0x2050),
                    la(0x004a_0000, 0x2058),
                    la(0x004a_0000, 0x2060),
                    la(0x004a_0000, 0x2068),
                ];
                let choice = rng.next_u32() as usize % (names.len() + 9);
                let hash = if choice < names.len() {
                    hash_at(c, names[choice])
                } else if choice < names.len() + 7 {
                    let text = format!("TextOption{}", choice - names.len());
                    hash_of_bytes(c, text.as_bytes())
                } else {
                    rng.next_u32()
                };
                c.bus.write32(widget(0) + 0x38, hash);
                regs[1] = wide(widget(0), seed);
            }
            0x001d_a238 => {
                regs[1] = pick(rng, &[0u64, 1, 0x1_0000_0000, 5]);
            }
            0x001d_a478 => {
                regs[2] = pick(rng, &[6u64, 5, 0x1_0000_0006, 0, 6]);
            }
            0x001d_a510 => {
                regs[1] = pick(rng, &[0u64, 1, 6, 0x1_0000_0003, 0xffff_fffe]);
            }
            0x001d_a528 | 0x001d_a530 => {
                regs[1] = pick(rng, &[0u64, 1, 3, 0x1_0000_0002]);
            }
            _ => {}
        }
    }

    /// `UStr_Sprintf` (0x2c26d0) on the old side: the real generated formatter, folded (its
    /// whole call subtree is internal to the typed side's owned formatter). The gated fakes step
    /// aside while it runs, so every callee inside is real code.
    fn fake_002c26d0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        c.bus.write32(GATE, 0);
        fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        c.bus.write32(GATE, MAGIC);
    }

    /// `OVScreenPDATemplate_Init`: the pictures and text row the body reaches, the locale's
    /// format (none, one of five, wide-register garbage above a valid pointer, a nonzero
    /// register whose low word is zero), the world counter around the `/ 3600 % 15` edges, and
    /// text widgets with empty text storage (the setter's callees run on real text).
    fn setup_pda_init(c: &mut Cpu, rng: &mut difftest::Rng, seed: u32) {
        c.bus.write32(PDA_REAL, 1);
        c.bus.write32(NULL_OK, seed % 2);
        let formats = ["%d/%d", "%d", "plain", "%4d|%-4d|", "%u:%x"];
        for (k, text) in formats.iter().enumerate() {
            let base = PDA_FORMATS + 0x100 * k as u32;
            for (i, unit) in text.encode_utf16().chain(std::iter::once(0)).enumerate() {
                c.bus.write16(base + 2 * i as u32, unit);
            }
        }
        let format = match seed % 8 {
            0 => 0,
            k @ 1..=5 => (PDA_FORMATS + 0x100 * (k - 1)) as u64,
            6 => wide(PDA_FORMATS, seed / 8),
            _ => 0x1_0000_0000,
        };
        c.bus.write64(PDA_FORMAT_WORD, format);
        let counter = match (seed / 8) % 12 {
            0 => 0,
            1 => 3599,
            2 => 3600,
            3 => 3600 * 14,
            4 => 3600 * 15,
            5 => 3600 * 16 + 7,
            6 => u32::MAX,
            7 => 0x8000_0000,
            8 => 0x7fff_ffff,
            9 => (-3600i32 * 14) as u32,
            _ => rng.next_u32(),
        };
        c.bus.write32(APP_OBJ + 0x1c, counter);
        for k in 0..16 {
            let text = widget(k);
            for field in [0xa8u32, 0xac, 0xb4, 0xb8] {
                c.bus.write32(text + field, 0);
            }
        }
    }

    /// The map of the `OVScreenPDATemplate_Init` test: the owned setter does its length, copy
    /// and internal entry in Rust.
    fn pda_keep(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x003a_0e90 | 0x003a_0eb0 | WSTRLEN | 0x003d_be20 | 0x003d_be40 | 0x002c_26d0 => {
                fakes::Map::Drop(0)
            }
            _ => keep(c, call),
        }
    }

    // The text row is missing or found, the format absent or one of five, the counter walks the
    // quotient/remainder edges (negative and wrapping included), a screen creation fails on some
    // seeds, calls unwind from seed 12 on; the old formatter runs for real and its text and the
    // setter's allocations are compared byte for byte in RAM.
    #[test]
    fn ov_screen_pda_template_init_boundary() {
        fakes::boundary_mapped(
            ov_screen_pda_template_init_a,
            128,
            &|c, seed| setup(c, seed, 0x0020_a778),
            pda_keep,
            &[],
        );
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary_mapped(new, $seeds, &|c, seed| setup(c, seed, $entry), keep, &[]);
            }
        };
    }

    macro_rules! boundary_test_mc {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary_mapped(
                    new,
                    $seeds,
                    &|c, seed| setup(c, seed, $entry),
                    mc_keep,
                    // The old status producers run for real below the fixture's frame window:
                    // their deeper callee frames (the formatter's locals) are scratch the typed
                    // side's owned values never lay out.
                    &[difftest::SP - 0x2000..difftest::SP - 0x1000],
                );
            }
        };
    }

    // The memory-card messages and the profile search (n47). The old bodies run for real up to
    // the fakes: the slot name, the product code, the tag and the status line are produced by
    // the generated callees (their calls are dropped by `mc_keep`, the typed side makes them in
    // Rust) and the formatter is folded, so the texts handed to the popup slot and to
    // `SetTextBuffer` are compared word for word through the journal. Seeds walk the locale
    // formats, the slot numbers (`n + 1` wrapping), the state word and, from seed 12 on, an
    // unwinding call. Branches: ShowNotFormatted/NotDetected/NoSpace are straight-line (every
    // format, both argument kinds); v26 takes the compare chain's 13 values (the status line's
    // "checking" and "loading" arms) and its else branch; StartProfileSearch finds the "!"
    // object or not and the animation or not (the null and zero answers of the fakes).
    // Not reached by a fixture: the status line's arms for states outside `v26`'s compare chain
    // (no-card, formatting, saving, deleting, empty) and an unterminated text; the arms are the
    // typed `MCManager_GetStatusText` of the movie crate transcribed.
    boundary_test_mc!(
        mem_card_show_not_formatted_msg_boundary,
        0x0018_6c98,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_show_not_formatted_msg_a,
        64
    );
    boundary_test_mc!(
        mem_card_show_not_detected_msg_boundary,
        0x0018_6d60,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_show_not_detected_msg_a,
        96
    );
    boundary_test_mc!(
        mem_card_show_no_space_msg_boundary,
        0x0018_7360,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_show_no_space_msg_a,
        96
    );
    boundary_test_mc!(
        mem_card_v26_boundary,
        0x0018_76a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_v26_a,
        96
    );
    boundary_test_mc!(
        mem_card_start_profile_search_boundary,
        0x0018_77b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_start_profile_search_a,
        96
    );

    // Branch coverage per candidate: the fixture picks the widget names, flags, modes, events
    // and the callee answers (zero, one, pointers, wide and negative words) from the seed; calls
    // unwind at seed-chosen indices from seed 12 on.
    boundary_test!(
        mem_card_init_boundary,
        0x0018_6b50,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_init_a,
        48
    );
    boundary_test!(
        mem_card_update_boundary,
        0x0018_6bf0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_update_a,
        64
    );
    boundary_test!(
        mem_card_is_scan_done_with_card_boundary,
        0x0018_6f40,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_is_scan_done_with_card_a,
        32
    );
    boundary_test!(
        mem_card_check_free_space_boundary,
        0x0018_6f90,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_check_free_space_a,
        128
    );
    boundary_test!(
        mem_card_close_and_set_state6_boundary,
        0x0018_7148,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_close_and_set_state6_a,
        32
    );
    boundary_test!(
        mem_card_update_card_scan_boundary,
        0x0018_7180,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_update_card_scan_a,
        32
    );
    boundary_test!(
        mem_card_restart_scan_boundary,
        0x0018_71a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_restart_scan_a,
        32
    );
    boundary_test!(
        mem_card_reset_scan_boundary,
        0x0018_7230,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_reset_scan_a,
        32
    );
    boundary_test!(
        mem_card_on_scan_done_boundary,
        0x0018_7270,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_on_scan_done_a,
        64
    );
    boundary_test!(
        mem_card_finish_boundary,
        0x0018_7318,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_finish_a,
        32
    );
    boundary_test!(
        mem_card_update_done_boundary,
        0x0018_74e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_update_done_a,
        96
    );
    boundary_test!(
        mem_card_on_child_event_boundary,
        0x0018_7580,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_on_child_event_a,
        128
    );
    boundary_test!(
        mem_card_start_system_load_boundary,
        0x0018_7920,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_start_system_load_a,
        64
    );
    boundary_test!(
        mem_card_scan_step_boundary,
        0x0018_7a38,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_scan_step_a,
        128
    );
    boundary_test!(
        mem_card_handle_input_boundary,
        0x0018_7c10,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_handle_input_a,
        16
    );
    boundary_test!(
        autosave_popup_ctor_boundary,
        0x0018_7c18,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_popup_ctor_a,
        32
    );
    boundary_test!(
        mem_card_on_widget_action_boundary,
        0x001d_e940,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_on_widget_action_a,
        16
    );
    boundary_test!(
        mem_card_v37_boundary,
        0x001d_e948,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_v37_a,
        16
    );
    boundary_test!(
        mem_card_ctor_2_boundary,
        0x001d_e950,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ctor_2_a,
        32
    );
    boundary_test!(
        bragging_rights_update_row_colors_boundary,
        0x0019_27b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        bragging_rights_update_row_colors_a,
        128
    );
    boundary_test!(
        bragging_rights_update_boundary,
        0x0019_3338,
        ssx3_game_base::difftest::fakes::deleted_body,
        bragging_rights_update_a,
        128
    );
    boundary_test!(
        bragging_rights_on_activate_boundary,
        0x0019_3568,
        ssx3_game_base::difftest::fakes::deleted_body,
        bragging_rights_on_activate_a,
        96
    );
    boundary_test!(
        bragging_rights_on_widget_created_boundary,
        0x0019_3650,
        ssx3_game_base::difftest::fakes::deleted_body,
        bragging_rights_on_widget_created_a,
        128
    );
    boundary_test!(
        bragging_rights_on_widget_action_boundary,
        0x0019_38f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        bragging_rights_on_widget_action_a,
        128
    );
    boundary_test!(
        bragging_rights_on_widget_notify_boundary,
        0x0019_3cf8,
        ssx3_game_base::difftest::fakes::deleted_body,
        bragging_rights_on_widget_notify_a,
        96
    );
    boundary_test!(
        bragging_rights_v24_boundary,
        0x0019_4138,
        ssx3_game_base::difftest::fakes::deleted_body,
        bragging_rights_v24_a,
        32
    );
    boundary_test!(
        bragging_rights_on_child_event_boundary,
        0x0019_4168,
        ssx3_game_base::difftest::fakes::deleted_body,
        bragging_rights_on_child_event_a,
        48
    );
    boundary_test!(
        bragging_rights_on_child_event_quit_boundary,
        0x0019_4440,
        ssx3_game_base::difftest::fakes::deleted_body,
        bragging_rights_on_child_event_quit_a,
        48
    );
    boundary_test!(
        keyboard_popup_set_static_text_boundary,
        0x001c_cf00,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_set_static_text_a,
        48
    );
    boundary_test!(
        keyboard_popup_set_function_keys_enabled_boundary,
        0x001c_e468,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_set_function_keys_enabled_a,
        16
    );
    boundary_test!(
        peak_room_ctor_boundary,
        0x001d_3780,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_room_ctor_a,
        48
    );
    boundary_test!(
        peak_room_init_boundary,
        0x001d_3890,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_room_init_a,
        32
    );
    boundary_test!(
        peak_room_on_widget_created_boundary,
        0x001d_38f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_room_on_widget_created_a,
        160
    );
    boundary_test!(
        peak_room_on_activate_boundary,
        0x001d_3c60,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_room_on_activate_a,
        16
    );
    boundary_test!(
        peak_room_on_widget_action_boundary,
        0x001d_3c80,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_room_on_widget_action_a,
        128
    );
    boundary_test!(
        peak_room_on_widget_notify_boundary,
        0x001d_3e08,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_room_on_widget_notify_a,
        64
    );
    boundary_test!(
        peak_room_update_help_text_boundary,
        0x001d_3ec8,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_room_update_help_text_a,
        48
    );
    boundary_test!(
        peak_room_refresh_goal_list_boundary,
        0x001d_3f80,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_room_refresh_goal_list_a,
        96
    );
    boundary_test!(
        net_help_popup_init_boundary,
        0x001d_9db8,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_init_a,
        32
    );
    boundary_test!(
        net_help_popup_v24_boundary,
        0x001d_9e20,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_v24_a,
        32
    );
    boundary_test!(
        net_help_popup_update_boundary,
        0x001d_9e68,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_update_a,
        96
    );
    /// One of the two typed pads has buttons, while the blocks say it is the other one: only
    /// that player's key is asked for, and the popup stays open.
    #[test]
    fn net_help_popup_asks_the_typed_pads() {
        const PLAYERS: [u32; 2] = [PLAYER0, PLAYER1];
        const PADS: [u32; 2] = [WIDGETS, WIDGETS + 0x400];
        for connected in 0..2 {
            let mut c = difftest::fresh();
            setup(&mut c, 0, 0x001d_9e68);
            for i in 0..2 {
                let (block, typed) = if i == connected { (0, 24) } else { (24, 0) };
                c.bus.write32(PLAYERS[i], PADS[i]);
                c.bus.write32(PADS[i], block);
                ssx3_game_input::pad::pad(&mut c, PADS[i]).count = typed;
            }
            net_help_popup_update_a(&mut c);
            assert_eq!(fakes::logged_targets(&mut c), [FLOAT_QUERY]);
            let player = c.bus.read32(fakes::LOG_START + 0x10 + 16 * A0 as u32);
            assert_eq!(player, PLAYERS[connected]);
        }
    }

    boundary_test!(
        net_help_popup_handle_input_boundary,
        0x001d_9f30,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_handle_input_a,
        16
    );
    boundary_test!(
        net_help_popup_on_widget_created_boundary,
        0x001d_9f38,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_on_widget_created_a,
        160
    );
    boundary_test!(
        net_help_popup_build_body_text_boundary,
        0x001d_a110,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_build_body_text_a,
        96
    );
    boundary_test!(
        net_help_popup_transition_in_boundary,
        0x001d_a238,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_transition_in_a,
        96
    );
    boundary_test!(
        net_help_popup_on_widget_action_boundary,
        0x001d_a478,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_on_widget_action_a,
        32
    );
    boundary_test!(
        net_help_popup_clear_fields_boundary,
        0x001d_a4a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_clear_fields_a,
        16
    );
    boundary_test!(
        net_help_popup_set_button_help_boundary,
        0x001d_a510,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_set_button_help_a,
        32
    );
    boundary_test!(
        net_help_popup_set_num_buttons_boundary,
        0x001d_a528,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_set_num_buttons_a,
        16
    );
    boundary_test!(
        net_help_popup_set_body_text_boundary,
        0x001d_a530,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_set_body_text_a,
        16
    );
    boundary_test!(
        fe_format_min_sec_boundary,
        0x0020_a1a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_format_min_sec_a,
        64
    );
    boundary_test!(
        ov_pda_template_open_boundary,
        0x0020_d110,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_pda_template_open_a,
        32
    );
    boundary_test!(
        ov_pda_template_close_boundary,
        0x0020_d190,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_pda_template_close_a,
        48
    );
    boundary_test!(
        ov_pda_template_dtor_boundary,
        0x0021_ca88,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_pda_template_dtor_a,
        16
    );
    boundary_test!(
        ov_pda_template_ctor_boundary,
        0x0021_caa8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_pda_template_ctor_a,
        16
    );
    boundary_test!(
        audio_system_resume_game_audio_boundary,
        0x0028_9bb8,
        ssx3_game_base::difftest::fakes::deleted_body,
        audio_system_resume_game_audio_a,
        32
    );
}
