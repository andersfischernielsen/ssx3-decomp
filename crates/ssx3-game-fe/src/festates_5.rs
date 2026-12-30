//! n17 writer 5: the `cFEStateOptionsHUD`, `cFEStateCharEquip`, `cFEStateRewardGalleryTradingCards`,
//! `cFEStateVideoPlayer` and `cFEStateNetHelpPopup` families, and the `OVScreenMultiFreestylePre`,
//! `OVScreenSaveRecords` and `OVScreenRewardList` overlay screens.
//!
//! Persistent guest layouts (the state and screen objects, the widgets, the global option words)
//! keep their addresses and field offsets and are reached through named offsets; every
//! temporary is a Rust local. Calls into code that is not typed here stay address bridges that
//! prepare the argument lanes the old body had defined (a forwarded `a0`, the widget a vtable
//! call was made on, a hash loaded from a state field); trailing lanes the old body only left
//! stale are not reproduced (the boundary oracle accepts that and the argument audit lists them).
//! Private stack buffers that only held a name for one hash call are folded into the native
//! `str_hash_bytes`. Nothing here charges cycles, opens guest stack frames or services kernel
//! objects.
//!
//! Left legacy (reason in `target/gate/native/n17/festates_5/report.txt`): see the report.
//!
//! `TYPED` is the installed set; the test-only `CANDIDATES` lists the same adapters for the boundary
//! tests. n47 added the trading cards icon (`getIconID`), `OVScreenSaveRecords_v26` and the reward
//! list's `GetEntryText` / `ShowPage`: the texts the old bodies built in stack buffers are owned
//! values (`reward_list_entry_value`, the movie crate's card error text core).
//! n47 g2 added `OVScreenRewardList_TransitionIn` and `OVScreenMultiFreestylePre_Init`: their wide,
//! ASCII and `sprintf` text buffers are owned values, each lent to the one setter that reads it.

use crate::abi;
use crate::call::Unwound;
use crate::ui_boundaries::str_hash_bytes;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::profile_bolts::bolt_slot;
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::{Arg as PrintfArg, sprintf_guest_format};
use ssx3_game_sys::wprintf::{
    WArg, ustr_sprintf_ascii_checked, ustr_sprintf_checked, ustr_sprintf_guest_args,
};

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
fn add32(a: u64, b: u32) -> u64 {
    sx((a as u32).wrapping_add(b))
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

/// `lw gp+offset`, sign-extended.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_at(c, offset);
    c.lw(address)
}

/// The address `gp + offset` (a word the game's global base addresses).
fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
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

/// A virtual call on a UI widget (the vtable pointer sits at `+8`).
fn wcall(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    vcall(c, widget, VTABLE, slot, args)
}

/// `StrHash` of a constant string at `address`.
fn hash_of(c: &mut Cpu, address: u32) -> R<u64> {
    call(c, STR_HASH, &[address as u64])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

/// A leaf that leaves `v0` alone (`jr ra; nop`).
macro_rules! nop_adapter {
    ($adapter:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            abi::ret(c);
        }
    };
}

// ---------------------------------------------------------------------------------------------
// Addresses and layouts.

/// Object layout shared by the UI states, screens and widgets.
const VTABLE: u32 = 0x08;
/// The UI state's engine/factory (`+0x10`) and screen (`+0x40`).
const ENGINE: u32 = 0x10;
const SCREEN: u32 = 0x40;

const STR_HASH: u32 = 0x0031_7670;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const FIND_OBJECT: u32 = 0x0039_d860;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const UISTATE_CTOR: u32 = 0x0039_e2a0;
const UISTATE_CTOR_2: u32 = 0x0039_e318;
const UISTATE_DTOR: u32 = 0x0039_e390;
const UISTATE_ON_ACTIVATE: u32 = 0x0039_e4c0;
const PUSH_POPUP: u32 = 0x0039_f290;
const SWITCH_STATE: u32 = 0x0039_f400;
const SET_SELECTION: u32 = 0x0039_b960;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;

// ---------------------------------------------------------------------------------------------
// cFEStateOptionsHUD (festateoptions.cpp).

/// The `cFEStateOptionsHUD` vtable the complete-object constructors store, and the base
/// `cUIState` vtable the destructor leaves behind.
const OPTIONS_HUD_VTABLE: u32 = la(0x0047_0000, -0x3ab0);
const UISTATE_VTABLE: u32 = la(0x0047_0000, -0x2f30);
/// `cFEStateOptionsHUD_RefreshSelection(this)`, `BELibrary` interface helper (`0x14f600`).
const OPTIONS_HUD_REFRESH_SELECTION: u32 = 0x0018_c478;
const BE_INTERFACE_NOTIFY: u32 = 0x0014_f600;
/// The option word whose top two bits hold the selected HUD layout (`DAT_00535610`).
const OPTIONS_WORD: u32 = 0x0053_5610;
/// `gp - 0x1c18`: the options screen's "changed" word.
const GP_OPTIONS_CHANGED: i32 = -0x1c18;
/// The three layout buttons' names (`"1"`, `"2"`, `"3"`), the HUD group (`"Menu"`), the
/// `"21hud_opt"` screen, the reset button (`"111resetopts"`) and the reset popup's name.
const STR_BUTTON_1: u32 = la(0x004a_0000, 0x14f8);
const STR_BUTTON_2: u32 = la(0x004a_0000, 0x1500);
const STR_BUTTON_3: u32 = la(0x004a_0000, 0x1508);
const STR_MENU: u32 = la(0x004a_0000, 0x1398);
const STR_HUD_SCREEN: u32 = la(0x0046_0000, -0x1fc8);
const STR_RESET_BUTTON: u32 = la(0x0046_0000, -0x22e0);
const STR_RESET_POPUP: u32 = la(0x0046_0000, -0x2298);
const RESET_POPUP_VTABLE: u32 = la(0x0047_0000, -0x4c30);
/// Widget field offsets and slots used by the options screens.
const WIDGET_ID: u32 = 0x0c;
const WIDGET_INDEX: u32 = 0x18;
const WIDGET_NAME_HASH: u32 = 0x38;
/// Group slots: `FindChild(group, hash)` (delta at `+0x70`).
const GROUP_FIND_CHILD: u32 = 0x70;
const GROUP_FLAGS: u32 = 0x14;
/// Widget slots: `SetSelected(widget, flag)`, a query on the activated child (`+0xb8`).
const WIDGET_SET_SELECTED: u32 = 0x48;
const WIDGET_ACCEPTS: u32 = 0xb8;

/// `cFEStateOptionsHUD_ctor` (0x18c0e8): the `cUIState` constructor with the caller's lanes, then
/// the state's constant word at `+0xc` (30), its vtable, and the options screen's changed word
/// cleared. Returns `this`.
pub fn options_hud_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, 0x0c, 0x1e);
    wr(c, this, VTABLE, OPTIONS_HUD_VTABLE as u64);
    let address = gp_at(c, GP_OPTIONS_CHANGED);
    c.sw(address, 0);
    Ok(this)
}
pub fn options_hud_ctor_a(c: &mut Cpu) {
    adapt(c, options_hud_ctor_a_entry)
}

fn options_hud_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(options_hud_ctor(c, this, a1, a2, a3)?))
}

/// `cFEStateOptionsHUD_Init` (0x18c128): creates and starts the `"21hud_opt"` screen on the
/// state's engine (the engine word is read before the hash call), then refreshes the selection.
/// Returns the refresh's `v0`.
pub fn options_hud_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = hash_of(c, STR_HUD_SCREEN)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    call(c, OPTIONS_HUD_REFRESH_SELECTION, &[this])
}
pub fn options_hud_init_a(c: &mut Cpu) {
    adapt(c, options_hud_init_a_entry)
}

fn options_hud_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(options_hud_init(c, this)?))
}

/// `cFEStateOptionsHUD_OnActivate` (0x18c198): `cUIState::onActivate` with every lane as it came
/// in. Returns the callee's `v0`.
pub fn options_hud_on_activate(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_ON_ACTIVATE, &[a0, a1, a2, a3])
}
pub fn options_hud_on_activate_a(c: &mut Cpu) {
    adapt(c, options_hud_on_activate_a_entry)
}

fn options_hud_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(options_hud_on_activate(c, a0, a1, a2, a3)?))
}

/// `cFEStateOptionsHUD_OnChildEvent` (0x18c1b8): event 0x16 from the reset button (its id equals
/// the hash of `"111resetopts"`) whose accept query (slot `0xb8`, argument 2) answers nonzero:
/// notify the `BELibrary` interface 4, refresh the selection and mark the screen changed. Every
/// other event leaves `v0 = 0x16`; a different button leaves its hash, a refused query `0`.
pub fn options_hud_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 4])?;
    if event != 0x16 {
        return Ok(0x16);
    }
    let id = rd(c, child, WIDGET_ID);
    let hash = hash_of(c, STR_RESET_BUTTON)?;
    if id != hash {
        return Ok(hash);
    }
    let accepted = wcall(c, child, WIDGET_ACCEPTS, &[2])?;
    if accepted == 0 {
        return Ok(0);
    }
    call(c, BE_INTERFACE_NOTIFY, &[interface])?;
    call(c, OPTIONS_HUD_REFRESH_SELECTION, &[this])?;
    let address = gp_at(c, GP_OPTIONS_CHANGED);
    c.sw(address, 1);
    Ok(1)
}
pub fn options_hud_on_child_event_a(c: &mut Cpu) {
    adapt(c, options_hud_on_child_event_a_entry)
}

fn options_hud_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(options_hud_on_child_event(c, this, child, event)?))
}

/// `cFEStateOptionsHUD_OnWidgetNotify` (0x18c270): `0` for notification 6, `0x100` for 9, `0x101`
/// for everything else (whole-register compares).
pub fn options_hud_on_widget_notify(_c: &mut Cpu, notification: u64) -> u64 {
    match notification {
        6 => 0,
        9 => 0x100,
        _ => 0x101,
    }
}
pub fn options_hud_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, options_hud_on_widget_notify_a_entry)
}

fn options_hud_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let notification = a.d(2);
    Ok(Out::raw(options_hud_on_widget_notify(c, notification)))
}

/// `cFEStateOptionsHUD_OnWidgetAction` (0x18c2a0): the layout buttons and the footer actions.
/// `None` leaves `v0` as the caller had it (no widget). Action 1 selects a layout (writes the
/// button's index into the options word), 2 unselects the pressed layout button, 6 switches to the
/// state the engine's factory builds for the widget's id, 7 pushes the reset popup.
pub fn options_hud_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 4])?;
    if action == 2 {
        for (i, string) in [STR_BUTTON_1, STR_BUTTON_2, STR_BUTTON_3]
            .into_iter()
            .enumerate()
        {
            let name = rd(c, widget, WIDGET_NAME_HASH);
            let hash = hash_of(c, string)?;
            if name == hash {
                break;
            }
            if i == 2 {
                return Ok(Some(hash));
            }
        }
        return Ok(Some(wcall(c, widget, WIDGET_SET_SELECTED, &[0])?));
    }
    if action < 3 {
        if action != 1 {
            return Ok(Some(1));
        }
        wcall(c, widget, WIDGET_SET_SELECTED, &[1])?;
        let address = gp_at(c, GP_OPTIONS_CHANGED);
        c.sw(address, action);
        let word = c.lw(OPTIONS_WORD);
        let index = c.lbu(at(widget, WIDGET_INDEX));
        let word = (word & 0x3fff_ffff) | sx((index as u32) << 30);
        c.sw(OPTIONS_WORD, word);
        return Ok(Some(0x3fff_ffff));
    }
    match action {
        6 => {
            vcall(c, interface, 0x0c, 0x08, &[])?;
            let engine = rd(c, this, ENGINE);
            let id = rd(c, widget, WIDGET_INDEX);
            let factory = rd(c, engine, 0);
            // `a3` is the factory itself (`lw a3, 0(engine)` at 0x18c388).
            let state = vcall(c, factory, 0x04, 0x28, &[this, id, factory])?;
            if state == 0 {
                return Ok(Some(0));
            }
            let engine = rd(c, this, ENGINE);
            Ok(Some(call(c, SWITCH_STATE, &[addi(engine, 0x18), state])?))
        }
        7 => {
            let popup = call(
                c,
                MEM_ALLOC_NAMED,
                &[0x4c, STR_RESET_POPUP as u64, 0x100, 0],
            )?;
            let engine = rd(c, this, ENGINE);
            call(c, UISTATE_CTOR_2, &[popup, engine, this])?;
            let engine = rd(c, this, ENGINE);
            wr(c, popup, VTABLE, RESET_POPUP_VTABLE as u64);
            c.sb(at(popup, 0x48), 0);
            Ok(Some(call(c, PUSH_POPUP, &[addi(engine, 0x18), popup])?))
        }
        _ => Ok(Some(7)),
    }
}
pub fn options_hud_on_widget_action_a(c: &mut Cpu) {
    adapt(c, options_hud_on_widget_action_a_entry)
}

fn options_hud_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(options_hud_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

/// `cFEStateOptionsHUD_RefreshSelection` (0x18c478): selects the layout button of the options
/// word's top bits in the `"Menu"` group (the buttons are named `"1"`..`"3"`; their names are
/// hashed from private one-character buffers) and clears the group's low flag. Returns the
/// group's new flag word (`0` without a group).
pub fn options_hud_refresh_selection(c: &mut Cpu, this: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 4])?;
    let menu = hash_of(c, STR_MENU)?;
    let screen = rd(c, this, SCREEN);
    let group = call(c, FIND_OBJECT, &[screen, menu])?;
    if group == 0 {
        return Ok(0);
    }
    for index in 0..3u64 {
        let name = sx(str_hash_bytes(&[0x31 + index as u8]));
        let item = vcall(c, group, VTABLE, GROUP_FIND_CHILD, &[name])?;
        if item == 0 {
            continue;
        }
        wr(c, item, WIDGET_INDEX, index);
        let selected = (c.lw(OPTIONS_WORD) as u32 >> 30) as u64;
        if index != selected {
            wcall(c, item, WIDGET_SET_SELECTED, &[0])?;
        } else {
            wcall(c, item, WIDGET_SET_SELECTED, &[1])?;
            call(c, SET_SELECTION, &[group, index & 0xff])?;
        }
    }
    let flags = rd(c, group, GROUP_FLAGS) & !1;
    wr(c, group, GROUP_FLAGS, flags);
    Ok(flags)
}
pub fn options_hud_refresh_selection_a(c: &mut Cpu) {
    adapt(c, options_hud_refresh_selection_a_entry)
}

fn options_hud_refresh_selection_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(options_hud_refresh_selection(c, this)?))
}

/// `cFEStateOptionsHUD_ctor_2` (0x1de018): the `cUIState` constructor with a null engine (the
/// caller's `a2`/`a3` go through), then the vtable. Returns `this`.
pub fn options_hud_ctor_2(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0, a2, a3])?;
    wr(c, this, VTABLE, OPTIONS_HUD_VTABLE as u64);
    Ok(this)
}
pub fn options_hud_ctor_2_a(c: &mut Cpu) {
    adapt(c, options_hud_ctor_2_a_entry)
}

fn options_hud_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(options_hud_ctor_2(c, this, a2, a3)?))
}

/// `cFEStateOptionsHUD_dtor` (0x1de050): the base vtable, then the `cUIState` destructor with
/// the caller's own lanes (`a1` carries the delete flags). Returns the destructor's `v0`.
pub fn options_hud_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, UISTATE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, flags, a2, a3])
}
pub fn options_hud_dtor_a(c: &mut Cpu) {
    adapt(c, options_hud_dtor_a_entry)
}

fn options_hud_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(options_hud_dtor(c, this, flags, a2, a3)?))
}

// `cFEStateOptionsHUD_OnDeactivate` (0x1de078): `jr ra; nop`.
nop_adapter!(options_hud_on_deactivate_a);

// ---------------------------------------------------------------------------------------------
// cFEStateCharEquip (festatecharequipdetail.cpp).

use crate::ps2f::FpuF32;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

/// `cFEStateCharEquip` vtable (`D_0046A548`) and the base `cUIState` vtable the destructor ends
/// with.
const CHAR_EQUIP_VTABLE: u32 = la(0x0047_0000, -0x5ab8);

/// `cFEStateCharEquip` field offsets.
mod ce {
    pub const FLAGS: u32 = 0x1c;
    pub const USER_NUM: u32 = 0x44;
    pub const PAD_MASK: u32 = 0x15;
    pub const CHAR_ID: u32 = 0xbc;
    pub const MONEY: u32 = 0xc0;
    pub const POINTS: u32 = 0xc4;
    pub const EQUIP_MODE: u32 = 0xc8;
    pub const STORE_NUM: u32 = 0xcc;
    pub const CATEGORY_STACK: u32 = 0xd0;
    pub const BOLT_FILE: u32 = 0xa64;
    pub const BOLT_FILE_LOADED: u32 = 0xa60;
    pub const ICON_TEXTURE: u32 = 0xa68;
    pub const PREVIEW_TEXTURE_FILE: u32 = 0xa6c;
    pub const PREVIEW_TEXTURE: u32 = 0xa70;
    pub const OLD_PREVIEW_TEXTURE: u32 = 0xa74;
    pub const CHAR_POS: u32 = 0xac0;
    pub const BOARD_POS: u32 = 0xad0;
    pub const CAN_SWITCH_MODE: u32 = 0xae4;
    pub const CAMERA_STATE: u32 = 0xae0;
    pub const BOARD_ROTATION: u32 = 0xaa4;
    pub const CAMERA_PITCH: u32 = 0xaa8;
    pub const CAMERA_YAW: u32 = 0xaac;
    pub const ROW_POINTS: u32 = 0xa78;
    pub const BOLT_NAME_WIDGETS: u32 = 0x8c;
    pub const BOLT_CHECK_WIDGETS: u32 = 0xa4;
}

const FILE_CACHE_FROM_REAL_FE: u32 = 0x1a70;
const RIDER_MANAGER_FROM_REAL_FE: u32 = 0xb0;
const GP_APP: i32 = -0x848;
const APP_REAL_FE: u32 = 0x7c;
const GP_BOLT_NONE: i32 = -0x1f20;
const GP_RELEASE_OWNER: i32 = -0x854;
/// The two texture-release slots of the object behind `gp - 0x854` (the engine's texture
/// manager): the table pointer sits at `+0x10d8`, the slot's delta at `+0x190`.
const RELEASE_OWNER_TABLE: u32 = 0x10d8;
const RELEASE_SLOT: u32 = 0x190;

const FIND_ELEMENT: u32 = 0x0039_8380;
const GET_PLAYER_PAD_MASK: u32 = 0x001a_1cd0;
const REQUEST_PREVIEW_CHAR: u32 = 0x001a_0508;
const GET_RIDER_PREVIEW: u32 = 0x001a_0548;
const MEM_FILL: u32 = 0x003e_6448;
const GET_PLAYER_CHAR_ID: u32 = 0x0014_7488;
const GET_MONEY: u32 = 0x0015_0928;
const STORE_VISIBLE_FLAGS: u32 = 0x0014_aea8;
const GET_USED_EQUIP_POINTS: u32 = 0x0014_b478;
const GET_RIDER_INDEX: u32 = 0x0014_a130;
const GET_LAST_HUB: u32 = 0x0014_6d98;
const GET_BIG_ICON_FILE_NAME: u32 = 0x0014_b700;
const BOLT_FILE_ACQUIRE: u32 = 0x0019_da10;
const BOLT_FILE_RELEASE: u32 = 0x0019_dc20;
const BOLT_FILE_IS_LOADED: u32 = 0x0019_e238;
const RIDER_PREVIEW_SET_VISIBLE: u32 = 0x0019_e538;
const UISTATE_SHUTDOWN: u32 = 0x0039_e4a0;
const UISTATE_UPDATE: u32 = 0x0039_e510;
const LIST_FIRST: u32 = 0x0039_7840;
const RIDER_ANIM_STOP: u32 = 0x0031_1a50;
const RIDER_ANIM_PLAY: u32 = 0x0031_28e8;
const CAMERA_MANAGER: u32 = 0x0028_b180;
const CAMERA_SET_MODE: u32 = 0x0028_f140;
const UI_DISPATCH_EVENT: u32 = 0x0018_6518;

// Own methods the bodies call through the call table (they stay address bridges).
const CE_BUILD_ITEM_LIST: u32 = 0x0019_b180;
const CE_RELEASE_PREVIEW: u32 = 0x0019_a498;
const CE_SHOW_EQUIP_MODE: u32 = 0x0019_a238;
const CE_SHOW_BUY_MODE: u32 = 0x0019_a308;
const CE_UPDATE_STAT_BAR: u32 = 0x0019_bc90;
const CE_UPDATE_STAT_PREVIEW_BAR: u32 = 0x0019_bd48;
const CE_REFRESH_ITEM_LIST: u32 = 0x0019_b618;
const CE_BUY_SELECTED_ITEM: u32 = 0x0019_be80;
const CE_UPDATE_MONEY_TEXT: u32 = 0x0019_bba0;
const CE_REMOVE_LIST_ITEM: u32 = 0x0019_b458;
const CE_REFRESH_ITEM_INFO: u32 = 0x0019_a9b8;
const CE_UPDATE_PREVIEW: u32 = 0x0019_a638;
const CE_UPDATE_PREVIEW_CAMERA: u32 = 0x0019_bfe8;

/// A `cBE` interface: `BELibrary_GetInterface(BELibrary_GetInstance(), index)`.
fn be_interface(c: &mut Cpu, index: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, index])
}

/// The `cFERiderManager` of the real front end (`SSXApp->RealFE + 0xb0`), read from the globals.
fn rider_manager(c: &mut Cpu) -> u64 {
    let app = gpw(c, GP_APP);
    let real_fe = rd(c, app, APP_REAL_FE);
    addi(real_fe, RIDER_MANAGER_FROM_REAL_FE as i32)
}

/// The bolt file cache of the real front end (`SSXApp->RealFE + 0x1a70`).
fn file_cache(c: &mut Cpu) -> u64 {
    let app = gpw(c, GP_APP);
    let real_fe = rd(c, app, APP_REAL_FE);
    addi(real_fe, FILE_CACHE_FROM_REAL_FE as i32)
}

/// `FEModule_GetRiderPreview(riderManager, user)` for the state's user (a sign-extended byte).
fn rider_preview(c: &mut Cpu, this: u64) -> R<u64> {
    let manager = rider_manager(c);
    let user = c.lb(at(this, ce::USER_NUM));
    call(c, GET_RIDER_PREVIEW, &[manager, user])
}

/// The texture-release slot (`manager->vtable[0x190]`) of the object behind `gp - 0x854`, for a
/// texture id that is not negative (the object is read after the id).
fn release_texture(c: &mut Cpu, id: u64) -> R<()> {
    let owner = gpw(c, GP_RELEASE_OWNER);
    if (id as i64) >= 0 {
        vcall(c, owner, RELEASE_OWNER_TABLE, RELEASE_SLOT, &[id])?;
    }
    Ok(())
}

/// `cFEStateCharEquip_ctor` (0x198db8): `(this, engine, user, inStore, canSwitchMode)` with the
/// last in `t0`. The character and board positions, the cleared rows and lists, the four
/// cached UI elements, the preview request, the player's money and equip points, the store
/// number (by the player's last hub), the item list and the big icon file.
pub fn char_equip_ctor(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    user: u64,
    in_store: u64,
    can_switch: u64,
) -> R<u64> {
    let team = user as u8 as i8 as i64 as u64;
    call(c, UISTATE_CTOR, &[this, engine, user, in_store])?;
    let address = gp_at(c, -0x59b0);
    let board_x = c.lw(address);
    let address = gp_at(c, -0x59ac);
    let board_y = c.lw(address);
    wr(c, this, VTABLE, CHAR_EQUIP_VTABLE as u64);
    wr(c, this, ce::CHAR_POS, 0xc2d2_0000);
    wr(c, this, ce::CHAR_POS + 4, 0xc2c8_0000);
    wr(c, this, ce::CHAR_POS + 8, 0xc2a0_0000);
    wr(c, this, ce::BOARD_POS, board_x);
    wr(c, this, ce::BOARD_POS + 4, board_y);
    wr(c, this, ce::BOARD_POS + 8, 0xc368_0000);
    wr(c, this, ce::BOARD_POS + 12, 0x3f80_0000);
    wr(c, this, 0x0c, 0x0e);
    wr(c, this, ce::CHAR_POS + 12, 0x3f80_0000);
    c.sb(at(this, ce::USER_NUM), team);
    let custom = rd(c, this, ENGINE);
    let custom = c.lw(custom as u32);
    let pad_mask = call(c, GET_PLAYER_PAD_MASK, &[custom, team])?;
    c.sb(at(this, ce::PAD_MASK), pad_mask);
    let player = be_interface(c, 1)?;
    let user_num = c.lb(at(this, ce::USER_NUM));
    let char_id = call(c, GET_PLAYER_CHAR_ID, &[player, user_num])?;
    wr(c, this, ce::CHAR_ID, char_id);
    wr(c, this, ce::EQUIP_MODE, (in_store != 0) as u64);
    // The cleared state, the "unset" words and the category stack.
    let none = gpw(c, GP_BOLT_NONE);
    wr(c, this, 0x958, 0);
    c.sb(at(this, 0x960), 0);
    wr(c, this, ce::BOLT_FILE_LOADED, 0);
    for field in [
        0x48, 0x4c, 0x50, 0x54, 0x58, 0x5c, 0x60, 0x64, 0x68, 0x6c, 0x70, 0x78, 0x7c, 0xab0,
    ] {
        wr(c, this, field, 0);
    }
    wr(c, this, ce::OLD_PREVIEW_TEXTURE, u64::MAX);
    wr(c, this, ce::CAMERA_STATE, 1);
    wr(c, this, 0x95c, u64::MAX);
    wr(c, this, ce::BOLT_FILE, u64::MAX);
    wr(c, this, ce::ICON_TEXTURE, u64::MAX);
    wr(c, this, ce::PREVIEW_TEXTURE_FILE, u64::MAX);
    wr(c, this, ce::PREVIEW_TEXTURE, u64::MAX);
    call(
        c,
        MEM_FILL,
        &[addi(this, ce::CATEGORY_STACK as i32), none, 0x50],
    )?;
    wr(c, this, 0x120, 0);
    for row in 0..6u32 {
        wr(c, this, ce::BOLT_NAME_WIDGETS + 4 * row, 0);
        wr(c, this, ce::BOLT_CHECK_WIDGETS + 4 * row, 0);
        wr(c, this, ce::ROW_POINTS + 4 * row, 0xffff_ffff_fffe_7961);
    }
    wr(c, this, 0x80, 0);
    wr(c, this, 0x84, 0);
    wr(c, this, 0x88, 0);
    // The four cached elements of the engine's element manager.
    for (slot, string) in [
        (0xa90, la(0x0046_0000, 0x7a8)),
        (0xa94, la(0x0046_0000, 0x7b8)),
        (0xa98, la(0x0046_0000, -0x25b8)),
        (0xa9c, la(0x0046_0000, -0x25c8)),
    ] {
        let engine = rd(c, this, ENGINE);
        let hash = hash_of(c, string)?;
        let element = call(c, FIND_ELEMENT, &[addi(engine, 0x58), hash])?;
        wr(c, this, slot, element);
    }
    wr(c, this, 0xaa0, 0);
    let app = gpw(c, GP_APP);
    let real_fe = rd(c, app, APP_REAL_FE);
    let char_id = rd(c, this, ce::CHAR_ID);
    let user_num = c.lb(at(this, ce::USER_NUM));
    call(
        c,
        REQUEST_PREVIEW_CHAR,
        &[
            addi(real_fe, RIDER_MANAGER_FROM_REAL_FE as i32),
            user_num,
            char_id,
            1,
        ],
    )?;
    let economy = be_interface(c, 0xb)?;
    let char_id = rd(c, this, ce::CHAR_ID);
    let user_num = c.lb(at(this, ce::USER_NUM));
    let money = call(c, GET_MONEY, &[economy, user_num, char_id])?;
    wr(c, this, ce::MONEY, money);
    let shop = be_interface(c, 9)?;
    let user_num = c.lb(at(this, ce::USER_NUM));
    let char_id = rd(c, this, ce::CHAR_ID);
    call(c, STORE_VISIBLE_FLAGS, &[shop, user_num, char_id])?;
    let user_num = c.lb(at(this, ce::USER_NUM));
    let char_id = rd(c, this, ce::CHAR_ID);
    let points = call(c, GET_USED_EQUIP_POINTS, &[shop, user_num, char_id])?;
    wr(c, this, ce::POINTS, points);
    wr(c, this, ce::CAN_SWITCH_MODE, can_switch);
    let store_num = if in_store == 0 && can_switch == 0 {
        u64::MAX
    } else {
        let user_num = c.lb(at(this, ce::USER_NUM));
        let rider = call(c, GET_RIDER_INDEX, &[user_num])?;
        let hub = call(c, GET_LAST_HUB, &[player, rider])?;
        let index = sx((hub as u32).wrapping_sub(0x11));
        match index {
            0 | 1 => 1,
            2 | 3 => 2,
            4 => 3,
            _ => 1,
        }
    };
    wr(c, this, ce::STORE_NUM, store_num);
    let none = gpw(c, GP_BOLT_NONE);
    call(c, CE_BUILD_ITEM_LIST, &[this, none])?;
    let char_id = rd(c, this, ce::CHAR_ID);
    let name = call(c, GET_BIG_ICON_FILE_NAME, &[shop, char_id])?;
    let cache = file_cache(c);
    let char_id = rd(c, this, ce::CHAR_ID);
    let file = call(c, BOLT_FILE_ACQUIRE, &[cache, char_id, name, 9, 1, 0])?;
    wr(c, this, ce::BOLT_FILE, file);
    Ok(this)
}
pub fn char_equip_ctor_a(c: &mut Cpu) {
    adapt(c, char_equip_ctor_a_entry)
}

fn char_equip_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    let user = a.d(2);
    let in_store = a.d(3);
    let can_switch = a.d(4);
    Ok(Out::raw(char_equip_ctor(
        c, this, engine, user, in_store, can_switch,
    )?))
}

/// `cFEStateCharEquip_dtor` (0x199148): the state vtable, the bolt file released (when held), the
/// two preview texture slots and the old one released, the preview released, then the base vtable
/// and the `cUIState` destructor with the delete flags. Returns the destructor's `v0`.
pub fn char_equip_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    wr(c, this, VTABLE, CHAR_EQUIP_VTABLE as u64);
    let file = rd(c, this, ce::BOLT_FILE);
    if (file as i64) >= 0 {
        let cache = file_cache(c);
        let char_id = rd(c, this, ce::CHAR_ID);
        call(c, BOLT_FILE_RELEASE, &[cache, char_id, file])?;
        wr(c, this, ce::BOLT_FILE, u64::MAX);
    }
    let icon = rd(c, this, ce::ICON_TEXTURE);
    release_texture(c, icon)?;
    wr(c, this, ce::ICON_TEXTURE, u64::MAX);
    call(c, CE_RELEASE_PREVIEW, &[this])?;
    let preview = rd(c, this, ce::PREVIEW_TEXTURE);
    release_texture(c, preview)?;
    let old_preview = rd(c, this, ce::OLD_PREVIEW_TEXTURE);
    release_texture(c, old_preview)?;
    wr(c, this, ce::OLD_PREVIEW_TEXTURE, u64::MAX);
    wr(c, this, ce::PREVIEW_TEXTURE, u64::MAX);
    wr(c, this, VTABLE, UISTATE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, flags])
}
pub fn char_equip_dtor_a(c: &mut Cpu) {
    adapt(c, char_equip_dtor_a_entry)
}

fn char_equip_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(char_equip_dtor(c, this, flags)?))
}

/// `cFEStateCharEquip_Init` (0x199240): creates and starts the screen, resets the rider preview's
/// state (and, for a ready preview, restarts its animation with the `-1.0` blend in `f12`),
/// clears the camera and queues the camera manager's mode 2. Returns the last call's `v0`.
pub fn char_equip_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = hash_of(c, la(0x0046_0000, 0x7e8))?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let preview = rider_preview(c, this)?;
    let first = rd(c, preview, 0);
    wr(c, preview, 0xc2c, 0x11);
    wr(c, preview, 0xccc, 0);
    let ready = first < 10 && rd(c, preview, 0xcb8) != 0 && rd(c, preview, 0xcb4) != 0;
    if ready {
        let animation = rd(c, preview, 0x0c);
        if animation != 0 {
            call(c, RIDER_ANIM_STOP, &[animation])?;
            c.f[12] = 0xbf80_0000;
            call(c, RIDER_ANIM_PLAY, &[animation, 0x1b2, 0])?;
        }
    }
    wr(c, this, ce::BOARD_ROTATION, 0);
    wr(c, this, ce::CAMERA_YAW, 0);
    wr(c, this, ce::CAMERA_PITCH, 0xbf80_0000);
    call(c, CE_UPDATE_PREVIEW_CAMERA, &[this])?;
    let manager = call(c, CAMERA_MANAGER, &[])?;
    call(c, CAMERA_SET_MODE, &[manager, 2])
}
pub fn char_equip_init_a(c: &mut Cpu) {
    adapt(c, char_equip_init_a_entry)
}

fn char_equip_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_init(c, this)?))
}

/// `cFEStateCharEquip_Shutdown` (0x199350): marks the rider preview closed (`0xffffffff` at
/// `+0xc2c`) when the real front end exists, then `cUIState::shutdown(this)`. Returns its `v0`.
pub fn char_equip_shutdown(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let real_fe = rd(c, app, APP_REAL_FE);
    if real_fe != 0 {
        let user = c.lb(at(this, ce::USER_NUM));
        let preview = call(
            c,
            GET_RIDER_PREVIEW,
            &[addi(real_fe, RIDER_MANAGER_FROM_REAL_FE as i32), user],
        )?;
        wr(c, preview, 0xc2c, u64::MAX);
    }
    call(c, UISTATE_SHUTDOWN, &[this])
}
pub fn char_equip_shutdown_a(c: &mut Cpu) {
    adapt(c, char_equip_shutdown_a_entry)
}

fn char_equip_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_shutdown(c, this)?))
}

/// `cFEStateCharEquip_OnActivate` (0x1993a0): the buy or equip mode screen (equip mode 1 is the
/// buy screen), the stat bars, the full item list, then the UI event hook with the caller's `a1`.
/// Returns that call's `v0`.
pub fn char_equip_on_activate(c: &mut Cpu, this: u64, a1: u64) -> R<u64> {
    if rd(c, this, ce::EQUIP_MODE) ^ 1 != 0 {
        call(c, CE_SHOW_EQUIP_MODE, &[this])?;
    } else {
        call(c, CE_SHOW_BUY_MODE, &[this])?;
    }
    call(c, CE_UPDATE_STAT_BAR, &[this])?;
    call(c, CE_UPDATE_STAT_PREVIEW_BAR, &[this, 0])?;
    call(c, CE_REFRESH_ITEM_LIST, &[this, 1, 1])?;
    call(c, UI_DISPATCH_EVENT, &[this, a1])
}
pub fn char_equip_on_activate_a(c: &mut Cpu) {
    adapt(c, char_equip_on_activate_a_entry)
}

fn char_equip_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(char_equip_on_activate(c, this, a1)?))
}

/// `cFEStateCharEquip_OnDeactivate` (0x199420): hides the user's rider preview. Returns the
/// callee's `v0`.
pub fn char_equip_on_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    let preview = rider_preview(c, this)?;
    call(c, RIDER_PREVIEW_SET_VISIBLE, &[preview, 0])
}
pub fn char_equip_on_deactivate_a(c: &mut Cpu) {
    adapt(c, char_equip_on_deactivate_a_entry)
}

fn char_equip_on_deactivate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_on_deactivate(c, this)?))
}

/// `cFEStateCharEquip_OnChildEvent` (0x199870): event 0x15 clears the "pressed" flag (8) unless
/// the widget is kind 7; event 0x16 sets it, and a kind-7 widget with an item (`+0x6c`) buys
/// it, refreshes the money text and removes the list entry (refreshing the list when it was).
/// Other events leave `0x16`.
pub fn char_equip_on_child_event(c: &mut Cpu, this: u64, widget: u64, event: u64) -> R<u64> {
    match event {
        0x15 => {
            let kind = rd(c, widget, 0x0c);
            if kind == 7 {
                return Ok(7);
            }
            let flags = rd(c, this, ce::FLAGS) & !8;
            wr(c, this, ce::FLAGS, flags);
            Ok(flags)
        }
        0x16 => {
            let flags = rd(c, this, ce::FLAGS);
            if flags & 8 == 0 {
                wr(c, this, ce::FLAGS, flags | 8);
            }
            let kind = rd(c, widget, 0x0c);
            if kind != 7 {
                return Ok(7);
            }
            if rd(c, widget, 0x6c) == 0 {
                return Ok(0);
            }
            call(c, CE_BUY_SELECTED_ITEM, &[this])?;
            call(c, CE_UPDATE_MONEY_TEXT, &[this])?;
            let selection = rd(c, this, 0x5c);
            let slot = c.lbu(at(selection, 0x95));
            let removed = call(c, CE_REMOVE_LIST_ITEM, &[this, slot])?;
            if removed == 0 {
                return Ok(0);
            }
            call(c, CE_REFRESH_ITEM_LIST, &[this, 0, 1])
        }
        _ => Ok(0x16),
    }
}
pub fn char_equip_on_child_event_a(c: &mut Cpu) {
    adapt(c, char_equip_on_child_event_a_entry)
}

fn char_equip_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(char_equip_on_child_event(c, this, widget, event)?))
}

/// `cFEStateCharEquip_Update` (0x199938): `cUIState::update`, the bolt-file loaded check
/// (`+0xa60` once, refreshing the item info), the preview-mode button's enabled state, the
/// preview and its camera. Returns the camera update's `v0`.
pub fn char_equip_update(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UISTATE_UPDATE, &[this])?;
    let app = gpw(c, GP_APP);
    if rd(c, this, ce::BOLT_FILE_LOADED) == 0 {
        let real_fe = rd(c, app, APP_REAL_FE);
        let char_id = rd(c, this, ce::CHAR_ID);
        let file = rd(c, this, ce::BOLT_FILE);
        let loaded = call(
            c,
            BOLT_FILE_IS_LOADED,
            &[addi(real_fe, FILE_CACHE_FROM_REAL_FE as i32), char_id, file],
        )?;
        if loaded != 0 {
            wr(c, this, ce::BOLT_FILE_LOADED, 1);
            call(c, CE_REFRESH_ITEM_INFO, &[this])?;
        }
    }
    let list = call(c, LIST_FIRST, &[addi(this, 0x24)])?;
    let name = hash_of(c, la(0x0046_0000, 0x8a0))?;
    let button = call(c, FIND_OBJECT, &[list, name])?;
    if button != 0 {
        let preview = rider_preview(c, this)?;
        let on = if rd(c, this, ce::EQUIP_MODE) ^ 1 != 0 {
            rd(c, preview, 0xcc8) ^ 1
        } else if (rd(c, this, ce::PREVIEW_TEXTURE_FILE) as i64) >= 0 {
            1
        } else if (rd(c, this, 0x95c) as i64) <= 0 {
            0
        } else {
            1
        };
        wcall(c, button, 0x48, &[on])?;
    }
    call(c, CE_UPDATE_PREVIEW, &[this])?;
    call(c, CE_UPDATE_PREVIEW_CAMERA, &[this])
}
pub fn char_equip_update_a(c: &mut Cpu) {
    adapt(c, char_equip_update_a_entry)
}

fn char_equip_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_update(c, this)?))
}

/// `cFEStateCharEquip_HandleInput` (0x199a38): in the inventory/preview modes (camera state 1 or
/// 4) the input object's three axes steer the board: the yaw (`+0xaac`, wrapped into 0..360,
/// 3 per unit), the pitch (`+0xaa4`, clamped to 0..1) and the height (`+0xaa8`, -1..1), both
/// by -0.1 per unit, all per 60 Hz frame. Returns 1 when an axis moved the preview. All arithmetic
/// is the PS2 FPU's.
pub fn char_equip_handle_input(c: &mut Cpu, this: u64, input: u64) -> R<u64> {
    if rd(c, this, ce::EQUIP_MODE) ^ 1 == 0 {
        return Ok(0);
    }
    let state = rd(c, this, ce::CAMERA_STATE);
    if state != 1 && state != 4 {
        return Ok(0);
    }
    const FULL_TURN: FpuF32 = FpuF32(0x43b4_0000);
    const STEP: FpuF32 = FpuF32(0xbdcc_cccd);
    let step = ssx3_game_base::tick::step_from_frame60(c, STEP);
    let mut moved = 0u64;
    if vcall(c, input, VTABLE, 0x118, &[])? != 0 {
        vcall(c, input, VTABLE, 0x130, &[])?;
        let turn = ssx3_game_base::tick::step_from_frame60(c, FpuF32(0x4040_0000));
        let delta = FpuF32(c.f[0]) * turn;
        let mut yaw = FpuF32(c.lw(at(this, ce::CAMERA_YAW)) as u32) + delta;
        c.sw(at(this, ce::CAMERA_YAW), yaw.0 as u64);
        if FULL_TURN.le(yaw) {
            yaw = yaw - FULL_TURN;
            while FULL_TURN.le(yaw) {
                yaw = yaw - FULL_TURN;
            }
            c.sw(at(this, ce::CAMERA_YAW), yaw.0 as u64);
        }
        let mut yaw = FpuF32(c.lw(at(this, ce::CAMERA_YAW)) as u32);
        if yaw.lt(FpuF32::ZERO) {
            loop {
                yaw = yaw + FULL_TURN;
                if !yaw.lt(FpuF32::ZERO) {
                    c.sw(at(this, ce::CAMERA_YAW), yaw.0 as u64);
                    break;
                }
            }
        }
        moved = 1;
    }
    if vcall(c, input, VTABLE, 0x108, &[])? != 0 {
        vcall(c, input, VTABLE, 0x120, &[])?;
        let delta = FpuF32(c.f[0]) * step;
        let value = FpuF32(c.lw(at(this, ce::BOARD_ROTATION)) as u32) + delta;
        let value = if FpuF32::ZERO.le(value) {
            value.min(FpuF32::ONE)
        } else {
            FpuF32::ZERO
        };
        c.sw(at(this, ce::BOARD_ROTATION), value.0 as u64);
        moved = 1;
    }
    if vcall(c, input, VTABLE, 0x110, &[])? == 0 {
        return Ok(moved);
    }
    vcall(c, input, VTABLE, 0x128, &[])?;
    let delta = FpuF32(c.f[0]) * step;
    let value = FpuF32(c.lw(at(this, ce::CAMERA_PITCH)) as u32) + delta;
    let minus_one = FpuF32(0xbf80_0000);
    let value = if minus_one.le(value) {
        value.min(FpuF32::ONE)
    } else {
        minus_one
    };
    c.sw(at(this, ce::CAMERA_PITCH), value.0 as u64);
    Ok(1)
}
pub fn char_equip_handle_input_a(c: &mut Cpu) {
    adapt(c, char_equip_handle_input_a_entry)
}

fn char_equip_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(char_equip_handle_input(c, this, input)?))
}

// More `cFEStateCharEquip` fields: the item list.
mod ci {
    /// The selection widget (`+0x5c`): the highlighted row at `+0x95`, the scroll top at `+0x98`.
    pub const SELECTION: u32 = 0x5c;
    pub const SEL_ROW: u32 = 0x95;
    pub const SEL_TOP: u32 = 0x98;
    /// The item count, the category depth, the item pointers and the per-row costs.
    pub const COUNT: u32 = 0x958;
    pub const DEPTH: u32 = 0x120;
    pub const ITEMS: u32 = 0x124;
    /// `sEquipItem`: id (halfword), cost (halfword at `+0xe`), flags.
    pub const ITEM_ID: u32 = 0x04;
    pub const ITEM_COST: u32 = 0x0e;
    pub const ITEM_FLAGS: u32 = 0x34;
}
/// `gp - 0x1f10` (`D_004A11E0`, the category whose item list is the camera category) and
/// `gp - 0x1818` (the equip point budget).
const GP_CAMERA_CATEGORY: i32 = -0x1f10;
const GP_EQUIP_BUDGET: i32 = -0x1818;
const CE_TOGGLE_BUY_EQUIP: u32 = 0x0019_a3d0;
const CE_SET_CATEGORY_TITLE: u32 = 0x0019_bbe0;
const CE_EQUIP_SELECTED_ITEM: u32 = 0x0019_bee8;
const CE_REFRESH_RIDER_BOLTS: u32 = 0x0019_aca0;
const CE_OPEN_BUY_POPUP: u32 = 0x0019_c7e8;
const CE_REQUEST_PREVIEW: u32 = 0x0019_a4e8;

/// `sx(this + (index << 2))`: the address of word `index` of an array at `this`.
fn word_slot(this: u64, index: u64) -> u64 {
    add32(this, (index as u32) << 2)
}

/// `cFEStateCharEquip_OnWidgetAction` (0x199c28): `(this, widget, event)`, `None` leaving `v0`
/// alone (no widget). Event 5 (a row chosen): a category row pushes the category (title, item
/// list, refresh; the camera category switches the camera state to 3), a buyable row in the
/// buy screen opens the popup when affordable, an equippable row equips it and refreshes the
/// points, the lists and the stat bars. Event 6 (back): pops a category (state 4 when leaving the
/// camera category) or, at the top, switches to the engine's next state. Event 1: requests the
/// preview in the buy screen and refreshes the item info. Other events leave 6 (above 6) or 1.
pub fn char_equip_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    event: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if event == 5 {
        return Ok(Some(char_equip_row_chosen(c, this, widget)?));
    }
    if event >= 6 {
        if event != 6 {
            return Ok(Some(6));
        }
        return Ok(Some(char_equip_go_back(c, this)?));
    }
    if event != 1 {
        return Ok(Some(1));
    }
    if rd(c, this, ce::EQUIP_MODE) ^ 1 == 0 {
        call(c, CE_REQUEST_PREVIEW, &[this, 1])?;
    }
    Ok(Some(call(c, CE_REFRESH_ITEM_INFO, &[this])?))
}
pub fn char_equip_on_widget_action_a(c: &mut Cpu) {
    adapt(c, char_equip_on_widget_action_a_entry)
}

fn char_equip_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let event = a.d(2);
    Ok(char_equip_on_widget_action(c, this, widget, event)?.map_or(Out::VOID, Out::raw))
}

/// Event 5 of `OnWidgetAction`.
fn char_equip_row_chosen(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let selection = rd(c, this, ci::SELECTION);
    if selection == 0 {
        return Ok(0);
    }
    let top = c.lbu(at(selection, ci::SEL_TOP));
    let row = rd(c, widget, 0x18);
    let index = add32(top, row as u32);
    let count = rd(c, this, ci::COUNT);
    if (index as i64) >= (count as i64) {
        return Ok(sx((index as u32) << 2));
    }
    let item = rd(c, word_slot(this, index), ci::ITEMS);
    let flags = rd(c, item, ci::ITEM_FLAGS);
    let id = c.lh(at(item, ci::ITEM_ID));
    if flags & 0x20 != 0 {
        let depth = add32(rd(c, this, ci::DEPTH), 1);
        wr(c, this, ci::DEPTH, depth);
        call(c, CE_SET_CATEGORY_TITLE, &[this, id])?;
        let depth = rd(c, this, ci::DEPTH);
        wr(c, word_slot(this, depth), ce::CATEGORY_STACK, id);
        call(c, CE_BUILD_ITEM_LIST, &[this, id])?;
        call(c, CE_REFRESH_ITEM_LIST, &[this, 1, 1])?;
        let camera_category = gpw(c, GP_CAMERA_CATEGORY);
        if id != camera_category {
            return Ok(camera_category);
        }
        wr(c, this, ce::CAMERA_STATE, 3);
        return Ok(3);
    }
    if flags & 4 == 0 {
        return Ok(0);
    }
    if rd(c, this, ce::EQUIP_MODE) ^ 1 == 0 {
        // The buy screen: the popup opens when the money covers the cost (tenfold when positive).
        let cost = c.lh(at(item, ci::ITEM_COST));
        let cost = if (cost as i64) > 0 {
            sx((cost as u32 as i32).wrapping_mul(10) as u32)
        } else {
            cost
        };
        let money = rd(c, this, ce::MONEY);
        if (money as i64) < (cost as i64) {
            return Ok(1);
        }
        // The popup's `a1` is the chosen item (`lw a1, ITEMS(this + index * 4)` at 0x199cb0).
        return call(c, CE_OPEN_BUY_POPUP, &[this, item]);
    }
    let rows = add32(this, ce::ROW_POINTS);
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let shop = call(c, BE_GET_INTERFACE, &[library, 9])?;
    let row = rd(c, widget, 0x18);
    let points = rd(c, this, ce::POINTS);
    let budget = gpw(c, GP_EQUIP_BUDGET);
    let cost = add32(rd(c, word_slot(rows, row), 0), points as u32);
    if (budget as i64) < (cost as i64) {
        return Ok(cost);
    }
    if call(c, CE_EQUIP_SELECTED_ITEM, &[this])? == 0 {
        return Ok(0);
    }
    let user = c.lb(at(this, ce::USER_NUM));
    let char_id = rd(c, this, ce::CHAR_ID);
    let used = call(c, GET_USED_EQUIP_POINTS, &[shop, user, char_id])?;
    wr(c, this, ce::POINTS, used);
    call(c, CE_REFRESH_ITEM_LIST, &[this, 0, 1])?;
    call(c, CE_UPDATE_STAT_BAR, &[this])?;
    let row = rd(c, widget, 0x18);
    let preview_cost = rd(c, word_slot(rows, row), 0);
    call(c, CE_UPDATE_STAT_PREVIEW_BAR, &[this, preview_cost])?;
    call(c, CE_REFRESH_RIDER_BOLTS, &[this])
}

/// Event 6 of `OnWidgetAction`: leave the current category (to the previous one) or, at the top
/// level, tell the rider preview to leave and switch to the state the engine's factory builds.
fn char_equip_go_back(c: &mut Cpu, this: u64) -> R<u64> {
    let depth = rd(c, this, ci::DEPTH);
    if (depth as i64) <= 0 {
        let preview = rider_preview(c, this)?;
        wr(c, preview, 0xc20, 0);
        wr(c, preview, 0xc1c, 1);
        let engine = rd(c, this, ENGINE);
        let factory = rd(c, engine, 0);
        // `a3` is the factory itself (`lw a3, 0(engine)` at 0x199eb4).
        let state = vcall(c, factory, 0x04, 0x28, &[this, 0, factory])?;
        if state == 0 {
            return Ok(0);
        }
        let engine = rd(c, this, ENGINE);
        return call(c, SWITCH_STATE, &[addi(engine, 0x18), state]);
    }
    let stack = add32(this, ce::CATEGORY_STACK);
    let current = rd(c, word_slot(stack, depth), 0);
    let camera_category = gpw(c, GP_CAMERA_CATEGORY);
    if current == camera_category {
        wr(c, this, ce::CAMERA_STATE, 4);
    }
    let depth = rd(c, this, ci::DEPTH);
    let previous = rd(c, word_slot(stack, addi(depth, -1)), 0);
    call(c, CE_SET_CATEGORY_TITLE, &[this, previous])?;
    let depth = rd(c, this, ci::DEPTH);
    let previous = rd(c, word_slot(stack, addi(depth, -1)), 0);
    call(c, CE_BUILD_ITEM_LIST, &[this, previous])?;
    call(c, CE_REFRESH_ITEM_LIST, &[this, 1, 1])
}

/// `cFEStateCharEquip_OnWidgetNotify` (0x199f20): `(this, widget, kind, index)`, the answer to
/// the list's queries. 0: the row's item is equippable (flag 4); 1: the index is valid; 2 and 3:
/// refresh the item list and answer 1; 6: whether the highlighted row may be activated (0x110
/// not selectable, 0x101 refuse, 0x101/0x110 by the budget); 7: leave a category (1) or refuse
/// (0x101); 8: toggle buy/equip when allowed (0x101) else 0x100; 9: 0x100; others 0x101.
pub fn char_equip_on_widget_notify(c: &mut Cpu, this: u64, kind: u64, index: u64) -> R<u64> {
    if kind >= 10 {
        return Ok(0x101);
    }
    match kind {
        0 => {
            let count = rd(c, this, ci::COUNT);
            if (index as i64) < (count as i64) {
                let item = rd(c, word_slot(this, index), ci::ITEMS);
                let flags = rd(c, item, ci::ITEM_FLAGS);
                return Ok((flags & 4 != 0) as u64);
            }
            Ok(0)
        }
        1 => {
            if index == 0 {
                return Ok(1);
            }
            let count = rd(c, this, ci::COUNT);
            if count == 0 {
                return Ok(1);
            }
            Ok(((index as i64) < (count as i64)) as u64)
        }
        2 | 3 => {
            call(c, CE_REFRESH_ITEM_LIST, &[this, 0, 0])?;
            Ok(1)
        }
        4 | 5 => Ok(0x101),
        6 => {
            let selection = rd(c, this, ci::SELECTION);
            let row = c.lbu(at(selection, ci::SEL_ROW));
            let count = rd(c, this, ci::COUNT);
            if (row as i64) >= (count as i64) {
                return Ok(0x110);
            }
            let item = rd(c, word_slot(this, row), ci::ITEMS);
            let flags = rd(c, item, ci::ITEM_FLAGS);
            if flags & 0x20 != 0 {
                return Ok(0x101);
            }
            if rd(c, this, ce::EQUIP_MODE) ^ 1 == 0 {
                // The buy screen: the old body compared the cost with the money and discarded it.
                return Ok(0x101);
            }
            let top = c.lbu(at(selection, ci::SEL_TOP));
            let points = rd(c, this, ce::POINTS);
            let budget = gpw(c, GP_EQUIP_BUDGET);
            let rows = word_slot(this, addi(sx(row as u32), -(top as i32)));
            let cost = add32(rd(c, rows, ce::ROW_POINTS), points as u32);
            if (budget as i64) < (cost as i64) {
                return Ok(0x110);
            }
            Ok(0x101)
        }
        7 => {
            let depth = rd(c, this, ci::DEPTH);
            if (depth as i64) <= 0 {
                return Ok(0x101);
            }
            wr(c, this, ci::DEPTH, addi(depth, -1));
            Ok(1)
        }
        8 => {
            if rd(c, this, ce::CAN_SWITCH_MODE) == 0 {
                return Ok(0x100);
            }
            call(c, CE_TOGGLE_BUY_EQUIP, &[this])?;
            Ok(0x101)
        }
        _ => Ok(0x100),
    }
}
pub fn char_equip_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, char_equip_on_widget_notify_a_entry)
}

fn char_equip_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let kind = a.d(2);
    let index = a.d(3);
    Ok(Out::raw(char_equip_on_widget_notify(c, this, kind, index)?))
}

/// `cUIText::setStringById(text, hash)`: the state's text widget `field` set to the string named
/// by the constant at `string` (the widget word is read again after the hash).
fn set_text_by_name(c: &mut Cpu, this: u64, field: u32, string: u32) -> R<()> {
    if rd(c, this, field) != 0 {
        let hash = hash_of(c, string)?;
        let text = rd(c, this, field);
        call(c, SET_STRING_ID, &[text, hash])?;
    }
    Ok(())
}

/// `widget->vtable[0x48](widget, flag)` for the widget word `field` of the state, when it is set.
/// Returns the call's `v0` (`None` without a widget).
fn set_widget_visible(c: &mut Cpu, this: u64, field: u32, flag: u64) -> R<Option<u64>> {
    let widget = rd(c, this, field);
    if widget == 0 {
        return Ok(None);
    }
    Ok(Some(wcall(c, widget, 0x48, &[flag])?))
}

const SET_STRING_ID: u32 = 0x003a_1000;
const STR_EQUIP_TITLE: u32 = la(0x0046_0000, 0x820);
const STR_BUY_TITLE: u32 = la(0x0046_0000, 0x810);

/// `cFEStateCharEquip_PollPreviewLoaded` (0x19a1e0): once the bolt file is loaded (and the flag
/// `+0xa60` still clear) sets the flag and refreshes the item info. Returns the flag word when
/// set, 1 when the file is not loaded yet, else the refresh's `v0`.
pub fn char_equip_poll_preview_loaded(c: &mut Cpu, this: u64) -> R<u64> {
    let loaded_flag = rd(c, this, ce::BOLT_FILE_LOADED);
    if loaded_flag != 0 {
        return Ok(loaded_flag);
    }
    let app = gpw(c, GP_APP);
    let char_id = rd(c, this, ce::CHAR_ID);
    let real_fe = rd(c, app, APP_REAL_FE);
    let file = rd(c, this, ce::BOLT_FILE);
    let loaded = call(
        c,
        BOLT_FILE_IS_LOADED,
        &[addi(real_fe, FILE_CACHE_FROM_REAL_FE as i32), char_id, file],
    )?;
    if loaded == 0 {
        return Ok(1);
    }
    wr(c, this, ce::BOLT_FILE_LOADED, 1);
    call(c, CE_REFRESH_ITEM_INFO, &[this])
}
pub fn char_equip_poll_preview_loaded_a(c: &mut Cpu) {
    adapt(c, char_equip_poll_preview_loaded_a_entry)
}

fn char_equip_poll_preview_loaded_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_poll_preview_loaded(c, this)?))
}

/// `cFEStateCharEquip_ShowEquipMode` (0x19a238): the title text, the buy-only widgets hidden
/// (`+0x60`, `+0x88`), the equip widget (`+0x80`) shown, the rider preview shown and the camera
/// state set to 1. Returns 1.
pub fn char_equip_show_equip_mode(c: &mut Cpu, this: u64) -> R<u64> {
    set_text_by_name(c, this, 0x48, STR_EQUIP_TITLE)?;
    set_widget_visible(c, this, 0x60, 0)?;
    set_widget_visible(c, this, 0x88, 0)?;
    set_widget_visible(c, this, 0x80, 1)?;
    let preview = rider_preview(c, this)?;
    call(c, RIDER_PREVIEW_SET_VISIBLE, &[preview, 1])?;
    wr(c, this, ce::CAMERA_STATE, 1);
    Ok(1)
}
pub fn char_equip_show_equip_mode_a(c: &mut Cpu) {
    adapt(c, char_equip_show_equip_mode_a_entry)
}

fn char_equip_show_equip_mode_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_show_equip_mode(c, this)?))
}

/// `cFEStateCharEquip_ShowBuyMode` (0x19a308): the buy title text, the equip widgets hidden
/// (`+0x80`, `+0x6c`), the rider preview hidden and the buy widget (`+0x60`) shown. Returns
/// the last call's `v0`.
pub fn char_equip_show_buy_mode(c: &mut Cpu, this: u64) -> R<u64> {
    set_text_by_name(c, this, 0x48, STR_BUY_TITLE)?;
    set_widget_visible(c, this, 0x80, 0)?;
    set_widget_visible(c, this, 0x6c, 0)?;
    let preview = rider_preview(c, this)?;
    let mut result = call(c, RIDER_PREVIEW_SET_VISIBLE, &[preview, 0])?;
    if let Some(shown) = set_widget_visible(c, this, 0x60, 1)? {
        result = shown;
    }
    Ok(result)
}
pub fn char_equip_show_buy_mode_a(c: &mut Cpu) {
    adapt(c, char_equip_show_buy_mode_a_entry)
}

fn char_equip_show_buy_mode_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_show_buy_mode(c, this)?))
}

/// `cFEStateCharEquip_ToggleBuyEquip` (0x19a3d0): flips between the equip (0) and buy (1) screens
/// (mode word, screen, the category text at `+0x50`), clears the category depth and the
/// stack, and rebuilds the top category's title, list and rows. Returns the last call's `v0`.
pub fn char_equip_toggle_buy_equip(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, ce::EQUIP_MODE) ^ 1 != 0 {
        wr(c, this, ce::EQUIP_MODE, 1);
        call(c, CE_SHOW_BUY_MODE, &[this])?;
        set_text_by_name(c, this, 0x50, STR_EQUIP_TITLE)?;
    } else {
        wr(c, this, ce::EQUIP_MODE, 0);
        call(c, CE_SHOW_EQUIP_MODE, &[this])?;
        set_text_by_name(c, this, 0x50, STR_BUY_TITLE)?;
    }
    let none = gpw(c, GP_BOLT_NONE);
    wr(c, this, ci::DEPTH, 0);
    call(
        c,
        MEM_FILL,
        &[addi(this, ce::CATEGORY_STACK as i32), none, 0x50],
    )?;
    let none = gpw(c, GP_BOLT_NONE);
    call(c, CE_SET_CATEGORY_TITLE, &[this, none])?;
    let none = gpw(c, GP_BOLT_NONE);
    call(c, CE_BUILD_ITEM_LIST, &[this, none])?;
    call(c, CE_REFRESH_ITEM_LIST, &[this, 1, 1])
}
pub fn char_equip_toggle_buy_equip_a(c: &mut Cpu) {
    adapt(c, char_equip_toggle_buy_equip_a_entry)
}

fn char_equip_toggle_buy_equip_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_toggle_buy_equip(c, this)?))
}

const STRCHR: u32 = 0x0041_acc0;
const STRNCPY: u32 = 0x0041_6ce0;
const SPRINTF: u32 = 0x0041_7828;
const BOLT_FILE_GET_DATA: u32 = 0x0019_e2b0;
const RIDER_PREVIEW_RELEASE_BOLT_TEXTURES: u32 = 0x0019_fa78;
const RIDER_PREVIEW_REQUEST_BOLT_TEXTURES: u32 = 0x0019_fbe0;
const GET_BOLT_TEXTURES: u32 = 0x0014_ad28;
const CE_REFRESH_BUY_INFO: u32 = 0x0019_ab78;
const CE_REFRESH_EQUIP_INFO: u32 = 0x0019_aa08;
const CE_UPDATE_HELP_TEXT: u32 = 0x0019_a798;
/// The preview file name format (`D_004A1958`) and the preview texture package's entry name.
const STR_PREVIEW_NAME_FORMAT: u32 = la(0x004a_0000, 0x1958);
const STR_PREVIEW_TEXTURE_NAME: u32 = la(0x004a_0000, 0x1960);
/// The texture manager's create slot (`+0x170`).
const TEXTURE_CREATE_SLOT: u32 = 0x170;

/// `cFEStateCharEquip_ReleasePreview` (0x19a498): releases the preview bolt file (when held) and
/// clears the name, the countdown and the file id. Returns `-1`.
pub fn char_equip_release_preview(c: &mut Cpu, this: u64) -> R<u64> {
    let file = rd(c, this, ce::PREVIEW_TEXTURE_FILE);
    if (file as i64) >= 0 {
        let app = gpw(c, GP_APP);
        let char_id = rd(c, this, ce::CHAR_ID);
        let real_fe = rd(c, app, APP_REAL_FE);
        call(
            c,
            BOLT_FILE_RELEASE,
            &[addi(real_fe, FILE_CACHE_FROM_REAL_FE as i32), char_id, file],
        )?;
    }
    c.sb(at(this, 0x960), 0);
    wr(c, this, 0x95c, u64::MAX);
    wr(c, this, ce::PREVIEW_TEXTURE_FILE, u64::MAX);
    Ok(u64::MAX)
}
pub fn char_equip_release_preview_a(c: &mut Cpu) {
    adapt(c, char_equip_release_preview_a_entry)
}

fn char_equip_release_preview_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_release_preview(c, this)?))
}

/// `cFEStateCharEquip_RequestPreview` (0x19a4e8): `(this, flag)`. Releases the old preview, moves
/// the current preview texture to the old slot, and for the highlighted row with a file name
/// starts the countdown (`+0x95c`: 1 for `flag == 0`, else 20 frames of 60 Hz) and builds the
/// preview file name (`format(name, digits, extension)`) in the state's name buffer from the big icon file name.
/// Returns the old body's `v0`.
pub fn char_equip_request_preview(c: &mut Cpu, this: u64, flag: u64) -> R<u64> {
    let selection = rd(c, this, ci::SELECTION);
    if selection == 0 {
        return Ok(0);
    }
    call(c, CE_RELEASE_PREVIEW, &[this])?;
    let old = rd(c, this, ce::OLD_PREVIEW_TEXTURE);
    release_texture(c, old)?;
    let current = rd(c, this, ce::PREVIEW_TEXTURE);
    wr(c, this, ce::PREVIEW_TEXTURE, u64::MAX);
    wr(c, this, ce::OLD_PREVIEW_TEXTURE, current);
    let selection = rd(c, this, ci::SELECTION);
    let row = c.lbu(at(selection, ci::SEL_ROW));
    let count = rd(c, this, ci::COUNT);
    if !((row as i64) < (count as i64)) {
        return Ok(sx((row as u32) << 2));
    }
    let slot = word_slot(this, row);
    let item = rd(c, slot, ci::ITEMS);
    let mut digits = rd(c, item, 0x30);
    if digits == 0 {
        return Ok(slot);
    }
    let delay = if flag == 0 {
        1
    } else {
        ssx3_game_base::tick::ticks_from_frames60(c, 20)
    };
    wr(c, this, 0x95c, u64::from(delay));
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let buffer = add32(this, 0x960);
    let shop = call(c, BE_GET_INTERFACE, &[library, 9])?;
    let char_id = rd(c, this, ce::CHAR_ID);
    let name = call(c, GET_BIG_ICON_FILE_NAME, &[shop, char_id])?;
    let dot = call(c, STRCHR, &[name, 0x2e])?;
    let length = addi(sx((dot as u32).wrapping_sub(name as u32)), -1);
    call(c, STRNCPY, &[buffer, name, length])?;
    let end = add32(buffer, length as u32);
    c.sb(end as u32, 0);
    // Skip to the first digit of the item's file name.
    while c.lb(digits as u32) != 0 {
        let character = c.lbu(digits as u32);
        if sx((character as u32).wrapping_sub(0x30)) < 10 {
            break;
        }
        digits = add32(digits, 1);
    }
    call(
        c,
        SPRINTF,
        &[buffer, STR_PREVIEW_NAME_FORMAT as u64, buffer, digits, dot],
    )
}
pub fn char_equip_request_preview_a(c: &mut Cpu) {
    adapt(c, char_equip_request_preview_a_entry)
}

fn char_equip_request_preview_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    Ok(Out::raw(char_equip_request_preview(c, this, flag)?))
}

/// `cFEStateCharEquip_UpdatePreview` (0x19a638): in the buy screen counts the preview delay down
/// (`+0x95c`) and, at zero, requests the preview bolt file; once the file is loaded creates the
/// preview texture from its first entry and releases the file. Returns the old body's `v0`.
pub fn char_equip_update_preview(c: &mut Cpu, this: u64) -> R<u64> {
    let mode = rd(c, this, ce::EQUIP_MODE) ^ 1;
    if mode != 0 {
        return Ok(mode);
    }
    let delay = rd(c, this, 0x95c);
    let next = addi(delay, -1);
    if (delay as i64) > 0 {
        wr(c, this, 0x95c, next);
        if next != 0 {
            return Ok(next);
        }
        let app = gpw(c, GP_APP);
        let name = add32(this, 0x960);
        let char_id = rd(c, this, ce::CHAR_ID);
        let real_fe = rd(c, app, APP_REAL_FE);
        let file = call(
            c,
            BOLT_FILE_ACQUIRE,
            &[
                addi(real_fe, FILE_CACHE_FROM_REAL_FE as i32),
                char_id,
                name,
                9,
                1,
                0,
            ],
        )?;
        wr(c, this, ce::PREVIEW_TEXTURE_FILE, file);
        wr(c, this, 0x95c, u64::MAX);
        return Ok(file);
    }
    let file = rd(c, this, ce::PREVIEW_TEXTURE_FILE);
    let app = gpw(c, GP_APP);
    if (file as i64) < 0 {
        return Ok(next);
    }
    let char_id = rd(c, this, ce::CHAR_ID);
    let real_fe = rd(c, app, APP_REAL_FE);
    let cache = addi(real_fe, FILE_CACHE_FROM_REAL_FE as i32);
    if call(c, BOLT_FILE_IS_LOADED, &[cache, char_id, file])? == 0 {
        return Ok(0);
    }
    let char_id = rd(c, this, ce::CHAR_ID);
    let file = rd(c, this, ce::PREVIEW_TEXTURE_FILE);
    let package = call(c, BOLT_FILE_GET_DATA, &[cache, char_id, file])?;
    let owner = gpw(c, GP_RELEASE_OWNER);
    if package != 0 {
        let offset = rd(c, package, 0x14);
        let data = add32(package, offset as u32);
        let texture = vcall(
            c,
            owner,
            RELEASE_OWNER_TABLE,
            TEXTURE_CREATE_SLOT,
            &[data, STR_PREVIEW_TEXTURE_NAME as u64, 0, 1, u64::MAX],
        )?;
        wr(c, this, ce::PREVIEW_TEXTURE, texture);
    } else {
        wr(c, this, ce::PREVIEW_TEXTURE, u64::MAX);
    }
    let char_id = rd(c, this, ce::CHAR_ID);
    let file = rd(c, this, ce::PREVIEW_TEXTURE_FILE);
    call(c, BOLT_FILE_RELEASE, &[cache, char_id, file])?;
    wr(c, this, ce::PREVIEW_TEXTURE_FILE, u64::MAX);
    call(c, CE_REFRESH_ITEM_INFO, &[this])
}
pub fn char_equip_update_preview_a(c: &mut Cpu) {
    adapt(c, char_equip_update_preview_a_entry)
}

fn char_equip_update_preview_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_update_preview(c, this)?))
}

/// `cFEStateCharEquip_ReleasePreviewBoltTextures` (0x19a758): tells the user's rider preview to
/// release its bolt textures when the real front end exists. Returns the callee's `v0`, or the
/// application word without a real front end.
pub fn char_equip_release_preview_bolt_textures(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let real_fe = rd(c, app, APP_REAL_FE);
    if real_fe == 0 {
        return Ok(app);
    }
    let user = c.lb(at(this, ce::USER_NUM));
    let preview = call(
        c,
        GET_RIDER_PREVIEW,
        &[addi(real_fe, RIDER_MANAGER_FROM_REAL_FE as i32), user],
    )?;
    call(c, RIDER_PREVIEW_RELEASE_BOLT_TEXTURES, &[preview, 0])
}
pub fn char_equip_release_preview_bolt_textures_a(c: &mut Cpu) {
    adapt(c, char_equip_release_preview_bolt_textures_a_entry)
}

fn char_equip_release_preview_bolt_textures_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_release_preview_bolt_textures(c, this)?))
}

/// `cFEStateCharEquip_RefreshItemInfo` (0x19a9b8): the buy or equip info (equip mode 1 is buy), then
/// the help text. Returns the help text's `v0`.
pub fn char_equip_refresh_item_info(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, ce::EQUIP_MODE) ^ 1 != 0 {
        call(c, CE_REFRESH_EQUIP_INFO, &[this])?;
    } else {
        call(c, CE_REFRESH_BUY_INFO, &[this])?;
    }
    call(c, CE_UPDATE_HELP_TEXT, &[this])
}
pub fn char_equip_refresh_item_info_a(c: &mut Cpu) {
    adapt(c, char_equip_refresh_item_info_a_entry)
}

fn char_equip_refresh_item_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_refresh_item_info(c, this)?))
}

/// `cFEStateCharEquip_RefreshRiderBolts` (0x19aca0): asks the rider preview to load the bolt
/// textures of the shop's equipped bolts for the user and character. Returns the callee's `v0`.
pub fn char_equip_refresh_rider_bolts(c: &mut Cpu, this: u64) -> R<u64> {
    let manager = rider_manager(c);
    let user = c.lb(at(this, ce::USER_NUM));
    let preview = call(c, GET_RIDER_PREVIEW, &[manager, user])?;
    let shop = be_interface(c, 9)?;
    let char_id = rd(c, this, ce::CHAR_ID);
    let user = c.lb(at(this, ce::USER_NUM));
    let bolts = call(c, GET_BOLT_TEXTURES, &[shop, user, char_id])?;
    call(
        c,
        RIDER_PREVIEW_REQUEST_BOLT_TEXTURES,
        &[preview, bolts, 0, 1],
    )
}
pub fn char_equip_refresh_rider_bolts_a(c: &mut Cpu) {
    adapt(c, char_equip_refresh_rider_bolts_a_entry)
}

fn char_equip_refresh_rider_bolts_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_refresh_rider_bolts(c, this)?))
}

const FORMAT_MONEY: u32 = 0x0019_8af0;
const SET_ASCII_STRING: u32 = 0x003a_0c50;
const GET_ITEM_TABLE: u32 = 0x0014_bdb8;
const FIND_ITEM_ENTRY: u32 = 0x0014_d448;
const BUY_ITEM: u32 = 0x0014_b560;
const BUY_POPUP_CTOR: u32 = 0x001c_aba8;
const BUY_POPUP_INIT_BUY_BOLT: u32 = 0x001c_ab10;
const CE_FILL_EQUIP_ROWS: u32 = 0x0019_b518;
const CE_FILL_BUY_ROWS: u32 = 0x0019_b598;
const CE_SET_EQUIP_ROW: u32 = 0x0019_b7e0;
const CE_SET_BUY_ROW: u32 = 0x0019_ba60;
/// `D_004609B0`, the "all" category title, and the buy popup's allocation name.
const STR_ALL_TITLE: u32 = la(0x0046_0000, 0x9b0);
const STR_BUY_POPUP: u32 = la(0x0046_0000, 0x790);

/// `cFEStateCharEquip_UpdateMoneyText` (0x19bba0): the money text (`+0x64`) set to the formatted
/// money. Returns the callee's `v0` (0 without the widget).
pub fn char_equip_update_money_text(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, 0x64) == 0 {
        return Ok(0);
    }
    let money = rd(c, this, ce::MONEY);
    let text = call(c, FORMAT_MONEY, &[money])?;
    let widget = rd(c, this, 0x64);
    call(c, SET_ASCII_STRING, &[widget, text])
}
pub fn char_equip_update_money_text_a(c: &mut Cpu) {
    adapt(c, char_equip_update_money_text_a_entry)
}

fn char_equip_update_money_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_update_money_text(c, this)?))
}

/// `cFEStateCharEquip_SetCategoryTitle` (0x19bbe0): `(this, category)`. The title text (`+0x58`) is
/// the fixed "all" string for the none category, else the name of the category's table entry
/// (`table[index * 0x38 + 0x14]`, entry 0 for a negative index). Returns the callee's `v0`
/// (0 without the widget).
pub fn char_equip_set_category_title(c: &mut Cpu, this: u64, category: u64) -> R<u64> {
    if rd(c, this, 0x58) == 0 {
        return Ok(0);
    }
    let none = gpw(c, GP_BOLT_NONE);
    let name = if category == none {
        hash_of(c, STR_ALL_TITLE)?
    } else {
        let table = call(c, GET_ITEM_TABLE, &[])?;
        let char_id = rd(c, this, ce::CHAR_ID);
        let index = call(c, FIND_ITEM_ENTRY, &[table, char_id, category])?;
        let entry = if (index as i64) < 0 {
            0
        } else {
            let first = rd(c, table, 4);
            add32(first, (index as i32).wrapping_mul(0x38) as u32)
        };
        let string = rd(c, entry, 0x14);
        call(c, STR_HASH, &[string])?
    };
    let widget = rd(c, this, 0x58);
    call(c, SET_STRING_ID, &[widget, name])
}
pub fn char_equip_set_category_title_a(c: &mut Cpu) {
    adapt(c, char_equip_set_category_title_a_entry)
}

fn char_equip_set_category_title_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let category = a.d(1);
    Ok(Out::raw(char_equip_set_category_title(c, this, category)?))
}

/// `cFEStateCharEquip_UpdateStatBar` (0x19bc90): the points bar (`+0x70`) shown with its scale
/// `(points - 1500) / (budget - 1500)` (PS2 FPU division, at least 0) written as the vector
/// `(1, -scale, 1)` at `+0x50`. `None` without the bar (`v0` untouched); else the bar word.
pub fn char_equip_update_stat_bar(c: &mut Cpu, this: u64) -> R<Option<u64>> {
    let bar = rd(c, this, 0x70);
    if bar == 0 {
        return Ok(None);
    }
    let budget = gpw(c, GP_EQUIP_BUDGET);
    let points = rd(c, this, ce::POINTS);
    let used = FpuF32::from_i32((points as u32).wrapping_sub(0x5dc) as i32);
    let total = FpuF32::from_i32((budget as u32).wrapping_sub(0x5dc) as i32);
    let mut scale = used.div(total);
    if scale.lt(FpuF32::ZERO) {
        scale = FpuF32::ZERO;
    }
    wcall(c, bar, 0x48, &[1])?;
    let bar = rd(c, this, 0x70);
    wr(c, bar, 0x50, 0x3f80_0000);
    wr(c, bar, 0x54, (-scale).0 as u64);
    wr(c, bar, 0x58, 0x3f80_0000);
    Ok(Some(bar))
}
pub fn char_equip_update_stat_bar_a(c: &mut Cpu) {
    adapt(c, char_equip_update_stat_bar_a_entry)
}

fn char_equip_update_stat_bar_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(char_equip_update_stat_bar(c, this)?.map_or(Out::VOID, Out::raw))
}

/// `cFEStateCharEquip_BuySelectedItem` (0x19be80): buys the highlighted row's item (`+0xc0` =
/// the money left). Returns the callee's `v0`.
pub fn char_equip_buy_selected_item(c: &mut Cpu, this: u64) -> R<u64> {
    let selection = rd(c, this, ci::SELECTION);
    let row = c.lbu(at(selection, ci::SEL_ROW));
    let item = rd(c, word_slot(this, row), ci::ITEMS);
    let shop = be_interface(c, 9)?;
    let id = c.lh(at(item, ci::ITEM_ID));
    let user = c.lb(at(this, ce::USER_NUM));
    let char_id = rd(c, this, ce::CHAR_ID);
    let money = call(c, BUY_ITEM, &[shop, user, char_id, id, 1])?;
    wr(c, this, ce::MONEY, money);
    Ok(money)
}
pub fn char_equip_buy_selected_item_a(c: &mut Cpu) {
    adapt(c, char_equip_buy_selected_item_a_entry)
}

fn char_equip_buy_selected_item_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_buy_selected_item(c, this)?))
}

/// `cFEStateCharEquip_OpenBuyPopup` (0x19c7e8): `(this, item)`. Allocates and builds the buy
/// popup, initialises its buy record with the item's id, its price (tenfold when positive) and
/// the money, and pushes it on the engine's popup stack. Returns the push's `v0`.
pub fn char_equip_open_buy_popup(c: &mut Cpu, this: u64, item: u64) -> R<u64> {
    let popup = call(c, MEM_ALLOC_NAMED, &[0x70, STR_BUY_POPUP as u64, 0, 0])?;
    let engine = rd(c, this, ENGINE);
    let user = c.lb(at(this, ce::USER_NUM));
    let popup = call(c, BUY_POPUP_CTOR, &[popup, engine, this, user])?;
    let price = c.lh(at(item, ci::ITEM_COST));
    let id = rd(c, item, 0x14);
    let price = if (price as i64) > 0 {
        sx((price as u32 as i32).wrapping_mul(10) as u32)
    } else {
        price
    };
    let money = rd(c, this, ce::MONEY);
    call(
        c,
        BUY_POPUP_INIT_BUY_BOLT,
        &[addi(popup, 0x48), id, price, money],
    )?;
    let engine = rd(c, this, ENGINE);
    call(c, PUSH_POPUP, &[addi(engine, 0x18), popup])
}
pub fn char_equip_open_buy_popup_a(c: &mut Cpu) {
    adapt(c, char_equip_open_buy_popup_a_entry)
}

fn char_equip_open_buy_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(char_equip_open_buy_popup(c, this, item)?))
}

/// The six visible rows of the item list, from the scroll top: `row(this, i)` for each row
/// that has an item. Returns the number of rows filled.
fn fill_rows(c: &mut Cpu, this: u64, row_method: u32) -> R<u64> {
    let selection = rd(c, this, ci::SELECTION);
    let count = rd(c, this, ci::COUNT);
    let mut item = c.lbu(at(selection, ci::SEL_TOP));
    let mut filled = 0u64;
    if !((item as i64) < (count as i64)) {
        return Ok(0);
    }
    loop {
        call(c, row_method, &[this, filled])?;
        filled += 1;
        item += 1;
        if filled >= 6 {
            break;
        }
        let count = rd(c, this, ci::COUNT);
        if !((item as i64) < (count as i64)) {
            break;
        }
    }
    Ok(filled)
}

/// `cFEStateCharEquip_FillEquipRows` (0x19b518): fills the visible rows with `SetEquipRow`.
pub fn char_equip_fill_equip_rows(c: &mut Cpu, this: u64) -> R<u64> {
    fill_rows(c, this, CE_SET_EQUIP_ROW)
}
pub fn char_equip_fill_equip_rows_a(c: &mut Cpu) {
    adapt(c, char_equip_fill_equip_rows_a_entry)
}

fn char_equip_fill_equip_rows_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_fill_equip_rows(c, this)?))
}

/// `cFEStateCharEquip_FillBuyRows` (0x19b598): fills the visible rows with `SetBuyRow`.
pub fn char_equip_fill_buy_rows(c: &mut Cpu, this: u64) -> R<u64> {
    fill_rows(c, this, CE_SET_BUY_ROW)
}
pub fn char_equip_fill_buy_rows_a(c: &mut Cpu) {
    adapt(c, char_equip_fill_buy_rows_a_entry)
}

fn char_equip_fill_buy_rows_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_fill_buy_rows(c, this)?))
}

/// `cFEStateCharEquip_RemoveListItem` (0x19b458): `(this, index)`. Removes item `index`
/// (shifting the later ones down, clearing the last), then clamps the list widget's scroll top
/// (`+0x98`) and selection (`+0x95`) to the new count. Returns 1 when removed, 0 when
/// `index >= count`.
pub fn char_equip_remove_list_item(c: &mut Cpu, this: u64, index: u64) -> u64 {
    let count = rd(c, this, ci::COUNT);
    if !((index as i64) < (count as i64)) {
        return 0;
    }
    let items = addi(this, ci::ITEMS as i32);
    let mut index = index;
    if (index as i64) < (addi(count, -1) as i64) {
        let mut slot = add32(sx((index as u32) << 2), items as u32);
        loop {
            let next = c.lw(at(slot, 4));
            index = addi(index, 1);
            c.sw(at(slot, 0), next);
            let last = addi(rd(c, this, ci::COUNT), -1);
            slot = addi(slot, 4);
            if !((index as i64) < (last as i64)) {
                break;
            }
        }
    }
    let count = addi(rd(c, this, ci::COUNT), -1);
    wr(c, this, ci::COUNT, count);
    let last = add32(items, (count as u32) << 2);
    c.sw(last as u32, 0);
    let list = rd(c, this, ci::SELECTION);
    let n = rd(c, this, ci::COUNT);
    let mut top = c.lbu(at(list, ci::SEL_TOP));
    let mut selected = c.lbu(at(list, ci::SEL_ROW));
    let below_top = addi(n, -6);
    let last_row = addi(n, -1);
    if (n as i64) < (add32(top, 6) as i64) {
        top = below_top;
    }
    let selected_in_range = (selected as i64) < (n as i64);
    let top_not_negative = (-1i64) < (top as i64);
    if !selected_in_range {
        selected = last_row;
    }
    if !top_not_negative {
        top = 0;
    }
    let selected_not_negative = (-1i64) < (selected as i64);
    c.sb(at(list, ci::SEL_TOP), top);
    if !selected_not_negative {
        selected = 0;
    }
    let list = rd(c, this, ci::SELECTION);
    c.sb(at(list, ci::SEL_ROW), selected);
    1
}
pub fn char_equip_remove_list_item_a(c: &mut Cpu) {
    adapt(c, char_equip_remove_list_item_a_entry)
}

fn char_equip_remove_list_item_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(char_equip_remove_list_item(c, this, index)))
}

/// The colours the stat preview bar takes: over the budget and within it (`D_004C66E8`,
/// `D_004C66F8`).
const COLOR_OVER_BUDGET: u32 = 0x004c_66e8;
const COLOR_WITHIN_BUDGET: u32 = 0x004c_66f8;

/// `cFEStateCharEquip_UpdateStatPreviewBar` (0x19bd48): `(this, delta)`. The preview bar
/// (`+0x74`) gets the colour for `points + delta` over or within the budget, is shown, and its
/// scale vector `(1, -t, 1)` (t the PS2 FPU ratio `(points + delta - 1500) / (budget - 1500)`
/// clamped to 0..1) is written at `+0x50`. Returns the bar word (`v0` is the first load of
/// `+0x74`, so a missing bar answers 0).
pub fn char_equip_update_stat_preview_bar(c: &mut Cpu, this: u64, delta: u64) -> R<u64> {
    let bar = rd(c, this, 0x74);
    if bar == 0 {
        return Ok(0);
    }
    let budget = gpw(c, GP_EQUIP_BUDGET);
    let points = rd(c, this, ce::POINTS);
    let total_points = add32(points, delta as u32);
    let used = FpuF32::from_i32((total_points as u32).wrapping_sub(0x5dc) as i32);
    let total = FpuF32::from_i32((budget as u32).wrapping_sub(0x5dc) as i32);
    let mut scale = used.div(total);
    if FpuF32::ONE.lt(scale) {
        scale = FpuF32::ONE;
    } else if scale.lt(FpuF32::ZERO) {
        scale = FpuF32::ZERO;
    }
    let over = (budget as i64) < (total_points as i64);
    let bar = rd(c, this, 0x74);
    let color = if over {
        COLOR_OVER_BUDGET
    } else {
        COLOR_WITHIN_BUDGET
    };
    wcall(c, bar, 0x58, &[color as u64])?;
    let bar = rd(c, this, 0x74);
    wcall(c, bar, 0x48, &[1])?;
    let bar = rd(c, this, 0x74);
    wr(c, bar, 0x50, 0x3f80_0000);
    wr(c, bar, 0x54, (-scale).0 as u64);
    wr(c, bar, 0x58, 0x3f80_0000);
    Ok(bar)
}
pub fn char_equip_update_stat_preview_bar_a(c: &mut Cpu) {
    adapt(c, char_equip_update_stat_preview_bar_a_entry)
}

fn char_equip_update_stat_preview_bar_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let delta = a.d(1);
    Ok(Out::raw(char_equip_update_stat_preview_bar(
        c, this, delta,
    )?))
}

/// `cFEStateCharEquip_SetBuyRow` (0x19ba60): `(this, row)`. Fills visible row `row` of the buy
/// list: the item is `items[top + row]`; the icon texture is the category icon (`+0xaa0`) for a
/// category, else the affordable (`+0xa90`) or too-expensive (`+0xa94`) icon by the price
/// (tenfold when positive) against the money; the name widget (`+0x8c`) shows the item's name
/// (by string id for a category) and the icon widget (`+0xa4`) the texture or is hidden.
/// Returns the old body's `v0` (the last call's, `-1` after the icon store).
pub fn char_equip_set_buy_row(c: &mut Cpu, this: u64, row: u64) -> R<u64> {
    let menu = rd(c, this, ci::SELECTION);
    let top = if menu == 0 {
        0
    } else {
        c.lbu(at(menu, ci::SEL_TOP))
    };
    let slot = add32(this, (row as u32) << 2);
    let item_slot = word_slot(this, add32(top, row as u32));
    let check = rd(c, slot, ce::BOLT_CHECK_WIDGETS);
    let item = rd(c, item_slot, ci::ITEMS);
    let name = rd(c, slot, ce::BOLT_NAME_WIDGETS);
    let category = rd(c, item, ci::ITEM_FLAGS) & 0x20;
    let mut last;
    let texture;
    if category != 0 {
        texture = rd(c, this, 0xaa0);
        last = category;
    } else {
        let price = c.lh(at(item, ci::ITEM_COST));
        let price = if (price as i64) > 0 {
            sx((price as u32 as i32).wrapping_mul(10) as u32)
        } else {
            price
        };
        let money = rd(c, this, ce::MONEY);
        let too_expensive = (money as i64) < (price as i64);
        last = too_expensive as u64;
        texture = rd(c, this, if too_expensive { 0xa94 } else { 0xa90 });
    }
    if name != 0 {
        if category != 0 {
            let string = rd(c, item, 0x14);
            let hash = call(c, STR_HASH, &[string])?;
            call(c, SET_STRING_ID, &[name, hash])?;
        } else {
            let string = rd(c, item, 0x14);
            call(c, SET_ASCII_STRING, &[name, string])?;
        }
        last = wcall(c, name, 0x48, &[1])?;
    }
    if check != 0 {
        if texture != 0 {
            wcall(c, check, 0x48, &[1])?;
            wr(c, check, 0x7c, texture);
            wr(c, check, 0x78, u64::MAX);
            last = u64::MAX;
        } else {
            last = wcall(c, check, 0x48, &[0])?;
        }
    }
    Ok(last)
}
pub fn char_equip_set_buy_row_a(c: &mut Cpu) {
    adapt(c, char_equip_set_buy_row_a_entry)
}

fn char_equip_set_buy_row_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let row = a.d(1);
    Ok(Out::raw(char_equip_set_buy_row(c, this, row)?))
}

// ---------------------------------------------------------------------------------------------
// The bolt database walks of `cFEStateCharEquip` (n47): the item pointers `Bolts_CollectByGroup`
// (0x14d7e8) wrote into a stack array are an owned `Vec`, the package entry names of
// `SHPS_GetEntryName` (0x3b3d00) are read with `shps_entry_name_word`, and the profile save area
// of `SetEquipRow` is a Rust copy lent to the one call that reads it back.

const CE_CATEGORY_HAS_FLAGGED_ITEM: u32 = 0x0019_afd0;
const CE_CATEGORY_ALL_FLAGGED: u32 = 0x0019_b098;
const BOLT_DB_RESTORE: u32 = 0x0014_acb0;
const QSORT: u32 = 0x0041_8ef8;
/// The item order's compare callback (a guest function the sort calls).
const CE_COMPARE_ITEMS: u32 = 0x0019_8da0;
const STRING_PREVIEW_ICON_NAME: u32 = la(0x004a_0000, 0x1950);
/// The texture manager's create-from-data slot and its update slot (`gp - 0x854` object).
const TEXTURE_FROM_DATA_SLOT: u32 = 0x170;
const TEXTURE_UPDATE_SLOT: u32 = 0x180;

/// The bolt database layout `Bolts_CollectByGroup` walks: the entries pointer (`+4`), per group
/// the entry count (`+0x2c`) and first index (`+0xa4`) at `4 * group`, and the `0x38`-byte
/// entries (category halfword `+8`, id and child `+4`, flags `+0x34`).
mod bolt_db {
    pub const ENTRIES: u32 = 0x04;
    pub const GROUP_COUNT: u32 = 0x2c;
    pub const GROUP_FIRST: u32 = 0xa4;
    pub const STRIDE: u32 = 0x38;
    pub const CATEGORY: u32 = 0x08;
    pub const CHILD: u32 = 0x04;
    pub const FLAGS: u32 = 0x34;
}

/// `Bolts_CollectByGroup(db, group, key, out, depth, all)` (0x14d7e8) as an owned result: appends
/// to `out` the address of every entry of the group whose category equals the whole 64-bit
/// `key`; when the whole 64-bit `depth` is nonzero and the entry is not `0x20`-flagged (or `all`
/// is nonzero) the entry's child id is collected the same way with `depth - 1` right after it.
pub(crate) fn bolts_collect_items(
    c: &mut Cpu,
    db: u64,
    group: u64,
    key: u64,
    depth: u64,
    all: u64,
    out: &mut Vec<u32>,
) {
    let db_low = db as u32;
    let table = db_low.wrapping_add((group as u32).wrapping_shl(2));
    let first = c.lw(table.wrapping_add(bolt_db::GROUP_FIRST)) as i32;
    let count = c.lw(table.wrapping_add(bolt_db::GROUP_COUNT)) as i32;
    let end = first.wrapping_add(count);
    let entries = c.lw(db_low.wrapping_add(bolt_db::ENTRIES)) as u32;
    if !((first as i64) < (end as i64)) {
        return;
    }
    let mut remaining = end.wrapping_sub(first);
    let mut entry = entries.wrapping_add((first as u32).wrapping_mul(bolt_db::STRIDE));
    while remaining != 0 {
        let category = c.lh(entry.wrapping_add(bolt_db::CATEGORY));
        if category == key {
            out.push(entry);
            if depth != 0 {
                let flags = c.lw(entry.wrapping_add(bolt_db::FLAGS)) as u32;
                if flags & 0x20 == 0 || all != 0 {
                    let child = c.lh(entry.wrapping_add(bolt_db::CHILD));
                    let next = sx((depth as u32).wrapping_sub(1));
                    bolts_collect_items(c, db, group, child, next, all, out);
                }
            }
        }
        remaining = remaining.wrapping_sub(1);
        entry = entry.wrapping_add(bolt_db::STRIDE);
    }
}

/// The profile entry of bolt `id` (a sign-extended halfword): `profile + 0x290 + 4 * index`, the
/// index being slot `id` of the profile's "Profile Bolts Map" (`lw(profile + 0x288)`, read
/// through `ssx3_game_base::profile_bolts`). A negative index gives 0, through which the old
/// bodies went on to read the flags halfword at address 2.
fn profile_entry(c: &mut Cpu, profile: u64, id: u64) -> u32 {
    let table = c.lw(at(profile, 0x288)) as u32;
    let index = bolt_slot(c, table, id as u32);
    if index < 0 {
        0
    } else {
        (profile as u32)
            .wrapping_add(0x290)
            .wrapping_add((index as u32).wrapping_shl(2))
    }
}

/// The flags halfword of a profile entry (bit 1: owned and free, bit 2: equipped).
fn profile_entry_flags(c: &mut Cpu, entry: u32) -> u64 {
    c.lhu(entry.wrapping_add(2))
}

/// `cFEStateCharEquip_CategoryHasFlaggedItem(this, library, profile, key)` (0x19afd0): whether the
/// category (`key`) of the character's group holds an equippable item whose profile entry is
/// owned and which is not itself a category.
pub fn char_equip_category_has_flagged_item(
    c: &mut Cpu,
    this: u64,
    library: u64,
    profile: u64,
    key: u64,
) -> u64 {
    let group = rd(c, this, ce::CHAR_ID);
    let mut items = Vec::new();
    bolts_collect_items(c, library, group, key, u64::MAX, 1, &mut items);
    for item in items {
        if c.lw(item.wrapping_add(ci::ITEM_FLAGS)) & 4 == 0 {
            continue;
        }
        let id = c.lh(item.wrapping_add(ci::ITEM_ID));
        let entry = profile_entry(c, profile, id);
        if profile_entry_flags(c, entry) & 2 == 0 {
            continue;
        }
        if c.lw(item.wrapping_add(ci::ITEM_FLAGS)) & 0x20 != 0 {
            continue;
        }
        return 1;
    }
    0
}
pub fn char_equip_category_has_flagged_item_a(c: &mut Cpu) {
    adapt(c, char_equip_category_has_flagged_item_a_entry)
}

fn char_equip_category_has_flagged_item_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let library = a.d(1);
    let profile = a.d(2);
    let key = a.d(3);
    Ok(Out::raw(char_equip_category_has_flagged_item(
        c, this, library, profile, key,
    )))
}

/// `cFEStateCharEquip_CategoryAllFlagged(this, library, profile, key)` (0x19b098): 0 when the
/// category holds an equippable, not yet owned item of the current store category
/// (`this + 0xcc`) that is not itself a category, else 1.
pub fn char_equip_category_all_flagged(
    c: &mut Cpu,
    this: u64,
    library: u64,
    profile: u64,
    key: u64,
) -> u64 {
    let group = rd(c, this, ce::CHAR_ID);
    let mut items = Vec::new();
    bolts_collect_items(c, library, group, key, u64::MAX, 1, &mut items);
    for item in items {
        if c.lw(item.wrapping_add(ci::ITEM_FLAGS)) & 4 == 0 {
            continue;
        }
        let id = c.lh(item.wrapping_add(ci::ITEM_ID));
        let entry = profile_entry(c, profile, id);
        if profile_entry_flags(c, entry) & 2 != 0 {
            continue;
        }
        let slot = c.lb(item.wrapping_add(2));
        if slot != rd(c, this, ce::STORE_NUM) {
            continue;
        }
        if c.lw(item.wrapping_add(ci::ITEM_FLAGS)) & 0x20 != 0 {
            continue;
        }
        return 0;
    }
    1
}
pub fn char_equip_category_all_flagged_a(c: &mut Cpu) {
    adapt(c, char_equip_category_all_flagged_a_entry)
}

fn char_equip_category_all_flagged_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let library = a.d(1);
    let profile = a.d(2);
    let key = a.d(3);
    Ok(Out::raw(char_equip_category_all_flagged(
        c, this, library, profile, key,
    )))
}

/// Whether the four name bytes `word` (read as a C string with a terminator after byte 4) equal
/// the C string at `name`.
fn short_name_equals(c: &mut Cpu, word: u32, name: u64) -> bool {
    for (offset, byte) in word.to_le_bytes().into_iter().chain([0]).enumerate() {
        let other = c.lbu(at(name, offset as u32)) as u8;
        if byte != other {
            return false;
        }
        if byte == 0 {
            return true;
        }
    }
    unreachable!()
}

/// `cFEStateCharEquip_GetPreviewTexture(this, name)` (0x19a098): the texture package of the loaded
/// bolt file is searched for the entry named `name` (four characters); a hit creates the
/// preview texture from the entry's data (first time: the create slot `0x170` with the preview
/// name; later: the update slot `0x180` with the stored id) and answers the stored id (`+0xa68`).
/// -1 without a loaded file, a package or a hit.
pub fn char_equip_get_preview_texture(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    if rd(c, this, ce::BOLT_FILE_LOADED) == 0 {
        return Ok(u64::MAX);
    }
    let cache = file_cache(c);
    let char_id = rd(c, this, ce::CHAR_ID);
    let file = rd(c, this, ce::BOLT_FILE);
    let package = call(c, BOLT_FILE_GET_DATA, &[cache, char_id, file])?;
    if package == 0 {
        return Ok(u64::MAX);
    }
    let count = rd(c, package, 8);
    let mut index: i32 = 0;
    while (sx(index as u32) as i64) < (count as i64) {
        let word = crate::module_boundaries::shps_entry_name_word(c, package as u32, index as u64);
        if short_name_equals(c, word, name) {
            let offset = rd(
                c,
                package,
                0x14u32.wrapping_add(8u32.wrapping_mul(index as u32)),
            );
            let data = add32(package, offset as u32);
            let id = rd(c, this, ce::ICON_TEXTURE);
            let owner = gpw(c, GP_RELEASE_OWNER);
            if id == u64::MAX {
                let created = vcall(
                    c,
                    owner,
                    RELEASE_OWNER_TABLE,
                    TEXTURE_FROM_DATA_SLOT,
                    &[data, STRING_PREVIEW_ICON_NAME as u64, 0, 1, u64::MAX],
                )?;
                wr(c, this, ce::ICON_TEXTURE, created);
            } else {
                vcall(
                    c,
                    owner,
                    RELEASE_OWNER_TABLE,
                    TEXTURE_UPDATE_SLOT,
                    &[id, data, 1],
                )?;
            }
            return Ok(rd(c, this, ce::ICON_TEXTURE));
        }
        index = index.wrapping_add(1);
    }
    Ok(u64::MAX)
}
pub fn char_equip_get_preview_texture_a(c: &mut Cpu) {
    adapt(c, char_equip_get_preview_texture_a_entry)
}

fn char_equip_get_preview_texture_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    Ok(Out::raw(char_equip_get_preview_texture(c, this, name)?))
}

/// `cFEStateCharEquip_BuildItemList(this, category)` (0x19b180): collects the items of the
/// category for the character (depth unlimited, categories not descended into), keeps the ones
/// the screen mode shows and sorts them with the compare callback. In the store mode (1) a
/// category stays when it still holds something to buy, an item when it is equippable, not
/// owned and of the store category (`+0xcc`, -1: all); in the other modes a category stays when
/// it holds an owned item, an item when it is owned. The kept pointers are the state's item
/// array (`+0x124`, a guest array its renderers read), the count `+0x958`. Answers the count.
pub fn char_equip_build_item_list(c: &mut Cpu, this: u64, category: u64) -> R<u64> {
    let shop = be_interface(c, 9)?;
    let library = call(c, GET_ITEM_TABLE, &[])?;
    let user = c.lb(at(this, ce::USER_NUM));
    let char_id = rd(c, this, ce::CHAR_ID);
    let profile = call(c, GET_BOLT_TEXTURES, &[shop, user, char_id])?;
    let group = rd(c, this, ce::CHAR_ID);
    let mut found = Vec::new();
    bolts_collect_items(c, library, group, category, u64::MAX, 0, &mut found);
    wr(c, this, ci::COUNT, 0);
    let list = addi(this, ci::ITEMS as i32);
    call(c, MEM_FILL, &[list, 0, 0x834])?;
    let store_mode = rd(c, this, ce::EQUIP_MODE) == 1;
    for item in found {
        if c.lw(item.wrapping_add(0x14)) == 0 {
            continue;
        }
        let flags = c.lw(item.wrapping_add(ci::ITEM_FLAGS));
        if flags & 4 == 0 && flags & 0x20 == 0 {
            continue;
        }
        let id = c.lh(item.wrapping_add(ci::ITEM_ID));
        let entry = profile_entry(c, profile, id);
        let keep = if store_mode {
            if flags & 0x20 != 0 {
                // A category is listed when something in it is still to buy (the old body read
                // the flags again after the call: they cannot have changed).
                call(c, CE_CATEGORY_ALL_FLAGGED, &[this, library, profile, id])? == 0
            } else {
                let store = rd(c, this, ce::STORE_NUM);
                profile_entry_flags(c, entry) & 2 == 0
                    && (store == u64::MAX || store == c.lb(item.wrapping_add(2)))
            }
        } else if flags & 0x20 != 0 {
            call(
                c,
                CE_CATEGORY_HAS_FLAGGED_ITEM,
                &[this, library, profile, id],
            )? != 0
        } else {
            profile_entry_flags(c, entry) & 2 != 0
        };
        if keep {
            let count = rd(c, this, ci::COUNT);
            c.sw(word_slot(list, count) as u32, item as u64);
            wr(c, this, ci::COUNT, add32(count, 1));
        }
    }
    let count = rd(c, this, ci::COUNT);
    call(c, QSORT, &[list, count, 4, CE_COMPARE_ITEMS as u64])?;
    Ok(rd(c, this, ci::COUNT))
}
pub fn char_equip_build_item_list_a(c: &mut Cpu) {
    adapt(c, char_equip_build_item_list_a_entry)
}

fn char_equip_build_item_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let category = a.d(1);
    Ok(Out::raw(char_equip_build_item_list(c, this, category)?))
}

/// `cFEStateCharEquip_SetEquipRow(this, row)` (0x19b7e0): fills visible row `row` of the equip
/// list: the item is `items[top + row]`, the row's value cell (`+0xa78`) is first marked unknown
/// (`0xfffe7961`). A category row gets the category icon (`+0xaa0`); for an item the equip
/// toggle is tried on the profile (the cost in points difference becomes the row's value, the
/// icon says whether it would free (`+0xa9c`) or lock (`+0xa98`) the item) and the profile is
/// restored from a copy taken beforehand. The name widget (`+0x8c`) shows the item's name (by
/// string id for a category), the icon widget (`+0xa4`) the icon or is hidden.
pub fn char_equip_set_equip_row(c: &mut Cpu, this: u64, row: u64) -> R<()> {
    let menu = rd(c, this, ci::SELECTION);
    let top = if menu == 0 {
        0
    } else {
        c.lbu(at(menu, ci::SEL_TOP))
    };
    let slot = add32(this, (row as u32) << 2);
    let item = rd(c, word_slot(this, add32(top, row as u32)), ci::ITEMS);
    let text = rd(c, slot, ce::BOLT_NAME_WIDGETS);
    let icon = rd(c, slot, ce::BOLT_CHECK_WIDGETS);
    let value_cell = add32(this, ce::ROW_POINTS.wrapping_add((row as u32) << 2));
    c.sw(value_cell as u32, 0xfffe_7961);
    let flags = rd(c, item, ci::ITEM_FLAGS);
    let mut texture = 0;
    if flags & 0x20 != 0 {
        texture = rd(c, this, 0xaa0);
    } else {
        let shop = be_interface(c, 9)?;
        let user = c.lb(at(this, ce::USER_NUM));
        let char_id = rd(c, this, ce::CHAR_ID);
        let profile = call(c, GET_BOLT_TEXTURES, &[shop, user, char_id])?;
        let id = c.lh(at(item, ci::ITEM_ID));
        let entry = profile_entry(c, profile, id);
        // The profile's bolt table, copied before the trial and put back after it.
        let table = add32(profile, 0x290);
        let saved: Vec<u32> = (0..0x20d)
            .map(|k| c.lw((table as u32).wrapping_add(4 * k)) as u32)
            .collect();
        let before = call(c, GET_USED_EQUIP_POINTS, &[shop, user, char_id])?;
        let user = c.lb(at(this, ce::USER_NUM));
        let char_id = rd(c, this, ce::CHAR_ID);
        let id = c.lh(at(item, ci::ITEM_ID));
        let clear = (profile_entry_flags(c, entry) & 4 == 0) as u64;
        let done = call(c, SET_ITEM_FLAG, &[shop, user, char_id, id, clear])?;
        if done != 0 {
            let user = c.lb(at(this, ce::USER_NUM));
            let char_id = rd(c, this, ce::CHAR_ID);
            let after = call(c, GET_USED_EQUIP_POINTS, &[shop, user, char_id])?;
            c.sw(
                value_cell as u32,
                sx((after as u32).wrapping_sub(before as u32)),
            );
            texture = if profile_entry_flags(c, entry) & 4 == 0 {
                rd(c, this, 0xa9c)
            } else {
                rd(c, this, 0xa98)
            };
        }
        let char_id = rd(c, this, ce::CHAR_ID);
        let user = c.lb(at(this, ce::USER_NUM));
        // The saved table is lent to the one call that reads it back.
        lend(c, 0x840, |c, buffer| -> R<_> {
            for (k, word) in saved.iter().enumerate() {
                c.sw(buffer + 4 * k as u32, *word as u64);
            }
            call(c, BOLT_DB_RESTORE, &[shop, user, char_id, buffer as u64])
        })?;
    }
    if text != 0 {
        let string = rd(c, item, 0x14);
        if rd(c, item, ci::ITEM_FLAGS) & 0x20 != 0 {
            let hash = call(c, STR_HASH, &[string])?;
            call(c, SET_STRING_ID, &[text, hash])?;
        } else {
            call(c, SET_ASCII_STRING, &[text, string])?;
        }
        wcall(c, text, 0x48, &[1])?;
    }
    if icon != 0 {
        if texture != 0 {
            wcall(c, icon, 0x48, &[1])?;
            wr(c, icon, 0x7c, texture);
            wr(c, icon, 0x78, u64::MAX);
        } else {
            wcall(c, icon, 0x48, &[0])?;
        }
    }
    Ok(())
}
pub fn char_equip_set_equip_row_a(c: &mut Cpu) {
    adapt(c, char_equip_set_equip_row_a_entry)
}

fn char_equip_set_equip_row_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let row = a.d(1);
    char_equip_set_equip_row(c, this, row)?;
    Ok(Out::VOID)
}

const CE_GET_PREVIEW_TEXTURE: u32 = 0x0019_a098;
const SET_ITEM_FLAG: u32 = 0x0014_afb0;
const MENU_SET_COUNT: u32 = 0x0039_b760;
const COLOR_NO_ROWS: u32 = 0x004c_6708;
const STR_NO_ITEMS: u32 = la(0x0046_0000, 0x9a0);

/// `cFEStateCharEquip_EquipSelectedItem` (0x19bee8): equips the highlighted row's item (when it
/// is equippable, flag 4): the shop's flag-set call takes the item id and whether the item's
/// entry lacks flag 4 (the entry index is the item's slot in the "Profile Bolts Map" of the
/// profile `BE_GetCharProfileData` returns), and on success the visible flags are stored.
/// Returns 1 when equipped, else 0.
pub fn char_equip_equip_selected_item(c: &mut Cpu, this: u64) -> R<u64> {
    let count = rd(c, this, ci::COUNT);
    if (count as i64) <= 0 {
        return Ok(0);
    }
    let selection = rd(c, this, ci::SELECTION);
    let row = c.lbu(at(selection, ci::SEL_ROW));
    let item = rd(c, word_slot(this, row), ci::ITEMS);
    if rd(c, item, ci::ITEM_FLAGS) & 4 == 0 {
        return Ok(0);
    }
    let shop = be_interface(c, 9)?;
    let user = c.lb(at(this, ce::USER_NUM));
    let char_id = rd(c, this, ce::CHAR_ID);
    let list = call(c, GET_BOLT_TEXTURES, &[shop, user, char_id])?;
    let id = c.lh(at(item, ci::ITEM_ID));
    let table = rd(c, list, 0x288) as u32;
    let index = bolt_slot(c, table, id as u32);
    let entry = if index < 0 {
        0
    } else {
        let offset = sx(((index as u32) << 2).wrapping_add(0x290));
        add32(list, offset as u32)
    };
    let entry_flags = c.lhu(at(entry, 2));
    let id = c.lh(at(item, ci::ITEM_ID));
    let user = c.lb(at(this, ce::USER_NUM));
    let char_id = rd(c, this, ce::CHAR_ID);
    let clear = ((entry_flags & 4) < 1) as u64;
    if call(c, SET_ITEM_FLAG, &[shop, user, char_id, id, clear])? == 0 {
        return Ok(0);
    }
    let char_id = rd(c, this, ce::CHAR_ID);
    let user = c.lb(at(this, ce::USER_NUM));
    call(c, STORE_VISIBLE_FLAGS, &[shop, user, char_id])?;
    Ok(1)
}
pub fn char_equip_equip_selected_item_a(c: &mut Cpu) {
    adapt(c, char_equip_equip_selected_item_a_entry)
}

fn char_equip_equip_selected_item_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_equip_selected_item(c, this)?))
}

/// `cFEStateCharEquip_RefreshItemList` (0x19b618): `(this, reset, select)`. Hides the six rows'
/// widgets, optionally resets the list menu's count (`0x39b760`), refills the rows for the
/// screen, shows the "no items" text when there are none, clamps the selected row and, when
/// `select`, selects it. Returns the old body's `v0`.
pub fn char_equip_refresh_item_list(c: &mut Cpu, this: u64, reset: u64, select: u64) -> R<u64> {
    if rd(c, this, ci::SELECTION) == 0 {
        return Ok(0);
    }
    for row in 0..6u32 {
        let name = rd(c, this, ce::BOLT_NAME_WIDGETS + 4 * row);
        wcall(c, name, 0x48, &[0])?;
        let check = rd(c, this, ce::BOLT_CHECK_WIDGETS + 4 * row);
        wcall(c, check, 0x48, &[0])?;
    }
    if reset != 0 {
        let count = rd(c, this, ci::COUNT);
        let menu = rd(c, this, ci::SELECTION);
        let rows = if count == 0 {
            1
        } else {
            c.lbu(at(this, ci::COUNT))
        };
        call(c, MENU_SET_COUNT, &[menu, rows])?;
    }
    let filled = if rd(c, this, ce::EQUIP_MODE) ^ 1 != 0 {
        call(c, CE_FILL_EQUIP_ROWS, &[this])?
    } else {
        call(c, CE_FILL_BUY_ROWS, &[this])?
    };
    let (mut visible, shown) = if filled == 0 {
        let first = rd(c, this, 0x8c);
        wcall(c, first, 0x48, &[1])?;
        let first = rd(c, this, 0x8c);
        wcall(c, first, 0x58, &[COLOR_NO_ROWS as u64])?;
        let text = hash_of(c, STR_NO_ITEMS)?;
        let first = rd(c, this, 0x8c);
        call(c, SET_STRING_ID, &[first, text])?;
        let menu = rd(c, this, ci::SELECTION);
        c.sb(at(menu, 0x96), 1);
        let menu = rd(c, this, ci::SELECTION);
        c.sb(at(menu, ci::SEL_TOP), 0);
        (0u64, 1u64)
    } else {
        let menu = rd(c, this, ci::SELECTION);
        let top = c.lbu(at(menu, ci::SEL_TOP));
        let selected = c.lbu(at(menu, ci::SEL_ROW));
        (sx((selected as u32).wrapping_sub(top as u32)), filled)
    };
    let last = addi(shown, -1);
    if !((visible as i64) < (shown as i64)) {
        visible = last;
    }
    let not_negative = (-1i64) < (visible as i64);
    let result = not_negative as u64;
    if !not_negative {
        visible = 0;
    }
    if reset != 0 {
        visible = 0;
    }
    if select == 0 {
        return Ok(result);
    }
    let menu = rd(c, this, ci::SELECTION);
    let top = c.lbu(at(menu, ci::SEL_TOP));
    let row = add32(top, visible as u32) & 0xff;
    call(c, SET_SELECTION, &[menu, row])
}
pub fn char_equip_refresh_item_list_a(c: &mut Cpu) {
    adapt(c, char_equip_refresh_item_list_a_entry)
}

fn char_equip_refresh_item_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let reset = a.d(1);
    let select = a.d(2);
    Ok(Out::raw(char_equip_refresh_item_list(
        c, this, reset, select,
    )?))
}

/// `cFEStateCharEquip_RefreshEquipInfo` (0x19aa08): the equip screen's info: three widgets hidden
/// (`+0x6c`, `+0x84`, `+0x7c`); an equippable, non-category highlighted row shows the info
/// widget, the row's point cost (`+0xa78`) and, with a loaded bolt file, the preview picture
/// (`GetPreviewTexture`); then the stat preview bar for the cost. Returns that call's `v0`.
pub fn char_equip_refresh_equip_info(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, ci::SELECTION) == 0 {
        return Ok(0);
    }
    for field in [0x6c, 0x84, 0x7c] {
        let widget = rd(c, this, field);
        if widget != 0 {
            wcall(c, widget, 0x48, &[0])?;
        }
    }
    let selection = rd(c, this, ci::SELECTION);
    let count = rd(c, this, ci::COUNT);
    let index = c.lbu(at(selection, ci::SEL_ROW));
    let mut cost = 0u64;
    if (index as i64) < (count as i64) {
        let item = rd(c, word_slot(this, index), ci::ITEMS);
        let flags = rd(c, item, ci::ITEM_FLAGS);
        if flags & 4 != 0 && flags & 0x20 == 0 {
            let info = rd(c, this, 0x6c);
            wcall(c, info, 0x48, &[1])?;
            let selection = rd(c, this, ci::SELECTION);
            let preview = rd(c, this, 0x84);
            let top = c.lbu(at(selection, ci::SEL_TOP));
            let relative = sx((index as u32).wrapping_sub(top as u32));
            cost = rd(c, word_slot(this, relative), ce::ROW_POINTS);
            if preview != 0 {
                let name = rd(c, item, 0x30);
                if name != 0 && rd(c, this, ce::BOLT_FILE_LOADED) != 0 {
                    wcall(c, preview, 0x48, &[1])?;
                    let name = rd(c, item, 0x30);
                    let texture = call(c, CE_GET_PREVIEW_TEXTURE, &[this, name])?;
                    let preview = rd(c, this, 0x84);
                    wr(c, preview, 0x78, texture);
                    wr(c, preview, 0x7c, 0);
                }
            }
        }
    }
    call(c, CE_UPDATE_STAT_PREVIEW_BAR, &[this, cost])
}
pub fn char_equip_refresh_equip_info_a(c: &mut Cpu) {
    adapt(c, char_equip_refresh_equip_info_a_entry)
}

fn char_equip_refresh_equip_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_refresh_equip_info(c, this)?))
}

/// `cFEStateCharEquip_RefreshBuyInfo` (0x19ab78): the buy screen's info: the preview picture
/// widget (`+0x88`) hidden, then shown with the preview texture (`+0xa70`) when the row has an
/// item and the texture is ready; the price widget (`+0x68`) hidden and, for a non-category
/// item, shown with the formatted price (tenfold when positive). The old body leaves a
/// path-dependent `v0` that its only caller (`RefreshItemInfo`) overwrites with the next call;
/// this returns the last call's `v0`.
pub fn char_equip_refresh_buy_info(c: &mut Cpu, this: u64) -> R<u64> {
    let selection = rd(c, this, ci::SELECTION);
    if selection == 0 {
        return Ok(0);
    }
    let row = c.lbu(at(selection, ci::SEL_ROW));
    let count = rd(c, this, ci::COUNT);
    let mut item = 0u64;
    if (row as i64) < (count as i64) {
        item = rd(c, word_slot(this, row), ci::ITEMS);
    }
    let mut result = 0u64;
    let preview = rd(c, this, 0x88);
    if preview != 0 {
        result = wcall(c, preview, 0x48, &[0])?;
        if item != 0 {
            let texture = rd(c, this, ce::PREVIEW_TEXTURE);
            if (texture as i64) >= 0 {
                let preview = rd(c, this, 0x88);
                wr(c, preview, 0x78, texture);
                wr(c, preview, 0x7c, 0);
                let preview = rd(c, this, 0x88);
                result = wcall(c, preview, 0x48, &[1])?;
            }
        }
    }
    let price = rd(c, this, 0x68);
    if price == 0 {
        return Ok(result);
    }
    result = wcall(c, price, 0x48, &[0])?;
    if item == 0 || rd(c, item, ci::ITEM_FLAGS) & 0x20 != 0 {
        return Ok(result);
    }
    let cost = c.lh(at(item, ci::ITEM_COST));
    let cost = if (cost as i64) > 0 {
        sx((cost as u32 as i32).wrapping_mul(10) as u32)
    } else {
        cost
    };
    let text = call(c, FORMAT_MONEY, &[cost])?;
    let price = rd(c, this, 0x68);
    call(c, SET_ASCII_STRING, &[price, text])?;
    let price = rd(c, this, 0x68);
    wcall(c, price, 0x48, &[1])
}
pub fn char_equip_refresh_buy_info_a(c: &mut Cpu) {
    adapt(c, char_equip_refresh_buy_info_a_entry)
}

fn char_equip_refresh_buy_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(char_equip_refresh_buy_info(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateRewardGalleryTradingCards (festaterewards.cpp).

/// The trading cards state vtable and the item table layout: the card count (`+0x68`), the
/// first card record (`+0xa24`) and the 116 card slots from `+0xa28`.
const TRADING_CARDS_VTABLE: u32 = la(0x0047_0000, -0x5f38);
const REWARD_GALLERY_CTOR: u32 = 0x001c_eea0;
const COUNT_CARDS: u32 = 0x0015_72d0;
const CARD_TABLE: u32 = 0x0015_a478;
mod tc {
    pub const COUNT: u32 = 0x68;
    pub const FIRST: u32 = 0xa24;
    pub const SLOTS: u32 = 0xa28;
    pub const SLOT_WORDS: u32 = 0x74;
}

/// `cFEStateRewardGalleryTradingCards_ctor` (0x1d12c8): `(this, engine, user, a3)`: the base
/// gallery constructor with the user as a sign-extended byte and `t0 = 4`, the vtable, the first
/// card cleared and the 116 card slots cleared. Returns `this`.
pub fn trading_cards_ctor(c: &mut Cpu, this: u64, engine: u64, user: u64, a3: u64) -> R<u64> {
    let user = user as u8 as i8 as i64 as u64;
    call(c, REWARD_GALLERY_CTOR, &[this, engine, user, a3, 4])?;
    wr(c, this, tc::FIRST, 0);
    wr(c, this, VTABLE, TRADING_CARDS_VTABLE as u64);
    for slot in (0..tc::SLOT_WORDS).rev() {
        wr(c, this, tc::SLOTS + 4 * slot, 0);
    }
    Ok(this)
}
pub fn trading_cards_ctor_a(c: &mut Cpu) {
    adapt(c, trading_cards_ctor_a_entry)
}

fn trading_cards_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    let user = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(trading_cards_ctor(c, this, engine, user, a3)?))
}

/// `cFEStateRewardGalleryTradingCards_GetIconPath` (0x1d1330): the constant icon path string.
pub fn trading_cards_get_icon_path(_c: &mut Cpu) -> u64 {
    la(0x0046_0000, 0x7098) as u64
}
pub fn trading_cards_get_icon_path_a(c: &mut Cpu) {
    adapt(c, trading_cards_get_icon_path_a_entry)
}

fn trading_cards_get_icon_path_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(trading_cards_get_icon_path(c)))
}

/// `cFEStateRewardGalleryTradingCards_InitButtons` (0x1d1390): the card list from the `BELibrary`
/// interface 13: the count, the first record, and a slot per card (`first + 16 * i`). Returns
/// the old body's `v0` (the last slot written, or the table without cards).
pub fn trading_cards_init_buttons(c: &mut Cpu, this: u64) -> R<u64> {
    let interface = be_interface(c, 0x0d)?;
    let cards = call(c, COUNT_CARDS, &[interface])?;
    wr(c, this, tc::COUNT, 0);
    let table = call(c, CARD_TABLE, &[])?;
    let first = rd(c, table, 0x18);
    wr(c, this, tc::FIRST, first);
    let mut result = table;
    if (cards as i64) > 0 {
        let slots = addi(this, tc::SLOTS as i32);
        let mut index = 0u64;
        loop {
            let count = rd(c, this, tc::COUNT);
            let first = rd(c, this, tc::FIRST);
            index = addi(index, 1);
            let record = add32(first, ((index - 1) as u32) << 4);
            let slot = add32(slots, (count as u32) << 2);
            c.sw(slot as u32, record);
            wr(c, this, tc::COUNT, addi(count, 1));
            result = slot;
            if !((index as i64) < (cards as i64)) {
                break;
            }
        }
    }
    Ok(result)
}
pub fn trading_cards_init_buttons_a(c: &mut Cpu) {
    adapt(c, trading_cards_init_buttons_a_entry)
}

fn trading_cards_init_buttons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(trading_cards_init_buttons(c, this)?))
}

/// `cFEStateRewardGalleryTradingCards_ClearItemFlags` (0x1d1428): clears the count, the first
/// record and the 116 card slots. Returns `this + 0xa24` (the old body's last pointer).
pub fn trading_cards_clear_item_flags(c: &mut Cpu, this: u64) -> u64 {
    wr(c, this, tc::COUNT, 0);
    wr(c, this, tc::FIRST, 0);
    for slot in (0..tc::SLOT_WORDS).rev() {
        wr(c, this, tc::SLOTS + 4 * slot, 0);
    }
    addi(this, tc::FIRST as i32)
}
pub fn trading_cards_clear_item_flags_a(c: &mut Cpu) {
    adapt(c, trading_cards_clear_item_flags_a_entry)
}

fn trading_cards_clear_item_flags_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(trading_cards_clear_item_flags(c, this)))
}

// ---------------------------------------------------------------------------------------------
// cFEStateVideoPlayer.

const VIDEO_PLAYER_VTABLE: u32 = la(0x0047_0000, -0x66d8);
const VIDEO_STREAM_RELEASE: u32 = 0x0025_3418;
const VIDEO_STREAM_CTOR: u32 = 0x0025_33c8;
const VIDEO_STREAM_DRAW: u32 = 0x0025_3890;
const VIDEO_STREAM_UPDATE: u32 = 0x0025_3938;
const VIDEO_STREAM_SET_SURFACE: u32 = 0x0025_34a8;
const VIDEO_STREAM_START: u32 = 0x0025_3860;
const UISTATE_RENDER: u32 = 0x0039_e6b8;
const SOUND_MUTE: u32 = 0x002b_3a70;
const SOUND_UNMUTE: u32 = 0x002b_3a98;
const POP_STATE: u32 = 0x0039_f190;
const VP_START_PLAYBACK: u32 = 0x001d_25e8;
const VP_FINISH: u32 = 0x001d_2638;
const STR_VIDEO_STREAM: u32 = la(0x0046_0000, 0x1320);
mod vp {
    pub const STREAM: u32 = 0x248;
    pub const SURFACE: u32 = 0x24c;
    pub const ACTIVE: u32 = 0x254;
    pub const INPUT_ENABLED: u32 = 0x270;
    pub const UPDATING: u32 = 0x274;
    pub const DRAWN: u32 = 0x278;
    pub const SKIP: u32 = 0x27c;
}

/// `cFEStateVideoPlayer_dtor` (0x1d2380): the player vtable, the stream released (mode 3) when
/// present, the base vtable and the `cUIState` destructor with the delete flags. Returns the
/// destructor's `v0`.
pub fn video_player_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    wr(c, this, VTABLE, VIDEO_PLAYER_VTABLE as u64);
    let stream = rd(c, this, vp::STREAM);
    if stream != 0 {
        call(c, VIDEO_STREAM_RELEASE, &[stream, 3])?;
    }
    wr(c, this, VTABLE, UISTATE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, flags])
}
pub fn video_player_dtor_a(c: &mut Cpu) {
    adapt(c, video_player_dtor_a_entry)
}

fn video_player_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(video_player_dtor(c, this, flags)?))
}

/// `cFEStateVideoPlayer_Init` (0x1d23e0): allocates and builds the 0x44-byte video stream into
/// `+0x248` and starts playback. Returns the start's `v0`.
pub fn video_player_init(c: &mut Cpu, this: u64) -> R<u64> {
    let memory = call(c, MEM_ALLOC_NAMED, &[0x44, STR_VIDEO_STREAM as u64, 0, 0])?;
    let stream = call(c, VIDEO_STREAM_CTOR, &[memory])?;
    wr(c, this, vp::STREAM, stream);
    call(c, VP_START_PLAYBACK, &[this])
}
pub fn video_player_init_a(c: &mut Cpu) {
    adapt(c, video_player_init_a_entry)
}

fn video_player_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(video_player_init(c, this)?))
}

/// `cFEStateVideoPlayer_Shutdown` (0x1d2430): releases the stream (mode 3) when present and
/// clears the word. `None` without a stream (`v0` untouched), else the release's `v0`.
pub fn video_player_shutdown(c: &mut Cpu, this: u64) -> R<Option<u64>> {
    let stream = rd(c, this, vp::STREAM);
    let mut result = None;
    if stream != 0 {
        result = Some(call(c, VIDEO_STREAM_RELEASE, &[stream, 3])?);
    }
    wr(c, this, vp::STREAM, 0);
    Ok(result)
}
pub fn video_player_shutdown_a(c: &mut Cpu) {
    adapt(c, video_player_shutdown_a_entry)
}

fn video_player_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(video_player_shutdown(c, this)?.map_or(Out::VOID, Out::raw))
}

/// `cFEStateVideoPlayer_Render` (0x1d2468): draws the stream (marking it drawn) when present,
/// then `cUIState::render`. Returns that call's `v0`.
pub fn video_player_render(c: &mut Cpu, this: u64) -> R<u64> {
    let stream = rd(c, this, vp::STREAM);
    if stream != 0 {
        wr(c, this, vp::DRAWN, 1);
        call(c, VIDEO_STREAM_DRAW, &[stream, 0])?;
    }
    call(c, UISTATE_RENDER, &[this])
}
pub fn video_player_render_a(c: &mut Cpu) {
    adapt(c, video_player_render_a_entry)
}

fn video_player_render_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(video_player_render(c, this)?))
}

/// `cFEStateVideoPlayer_Update` (0x1d24a8): updates the stream; once it has been drawn and the
/// skip flag is set, or the stream reports it is done (its first word), finishes playback;
/// then `cUIState::update`. Returns that call's `v0`.
pub fn video_player_update(c: &mut Cpu, this: u64) -> R<u64> {
    let stream = rd(c, this, vp::STREAM);
    if stream != 0 {
        wr(c, this, vp::UPDATING, 1);
        call(c, VIDEO_STREAM_UPDATE, &[stream])?;
        let finish = if rd(c, this, vp::SKIP) != 0 && rd(c, this, vp::DRAWN) != 0 {
            true
        } else {
            let stream = rd(c, this, vp::STREAM);
            rd(c, stream, 0) != 0
        };
        if finish {
            call(c, VP_FINISH, &[this])?;
        }
    }
    call(c, UISTATE_UPDATE, &[this])
}
pub fn video_player_update_a(c: &mut Cpu) {
    adapt(c, video_player_update_a_entry)
}

fn video_player_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(video_player_update(c, this)?))
}

/// `cFEStateVideoPlayer_HandleInput` (0x1d2518): `(this, input)`. With input enabled, either of the
/// input object's two slots (`+0x28`, `+0x30`) answering true sets the skip flag. Returns 1/0.
pub fn video_player_handle_input(c: &mut Cpu, this: u64, input: u64) -> R<u64> {
    if rd(c, this, vp::INPUT_ENABLED) == 0 {
        return Ok(0);
    }
    if wcall(c, input, 0x28, &[])? == 0 && wcall(c, input, 0x30, &[])? == 0 {
        return Ok(0);
    }
    wr(c, this, vp::SKIP, 1);
    Ok(1)
}
pub fn video_player_handle_input_a(c: &mut Cpu) {
    adapt(c, video_player_handle_input_a_entry)
}

fn video_player_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(video_player_handle_input(c, this, input)?))
}

/// `cFEStateVideoPlayer_StartPlayback` (0x1d25e8): mutes the sound effects, marks the player
/// active, hands the stream its surface and starts it; clears the update and drawn flags.
/// Returns the start's `v0`.
pub fn video_player_start_playback(c: &mut Cpu, this: u64) -> R<u64> {
    let camera = call(c, CAMERA_MANAGER, &[])?;
    call(c, SOUND_MUTE, &[addi(camera, 0x118)])?;
    let stream = rd(c, this, vp::STREAM);
    wr(c, this, vp::ACTIVE, 1);
    call(
        c,
        VIDEO_STREAM_SET_SURFACE,
        &[stream, addi(this, vp::SURFACE as i32)],
    )?;
    let stream = rd(c, this, vp::STREAM);
    let result = call(c, VIDEO_STREAM_START, &[stream])?;
    wr(c, this, vp::UPDATING, 0);
    wr(c, this, vp::DRAWN, 0);
    Ok(result)
}
pub fn video_player_start_playback_a(c: &mut Cpu) {
    adapt(c, video_player_start_playback_a_entry)
}

fn video_player_start_playback_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(video_player_start_playback(c, this)?))
}

/// `cFEStateVideoPlayer_Finish` (0x1d2638): unmutes, clears the skip flag and pops the state
/// (`0x39f190(engine + 0x18, 1)`). Returns the pop's `v0`.
pub fn video_player_finish(c: &mut Cpu, this: u64) -> R<u64> {
    let camera = call(c, CAMERA_MANAGER, &[])?;
    call(c, SOUND_UNMUTE, &[addi(camera, 0x118)])?;
    let engine = rd(c, this, ENGINE);
    wr(c, this, vp::SKIP, 0);
    call(c, POP_STATE, &[addi(engine, 0x18), 1])
}
pub fn video_player_finish_a(c: &mut Cpu) {
    adapt(c, video_player_finish_a_entry)
}

fn video_player_finish_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(video_player_finish(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateNetHelpPopup.

const NET_HELP_POPUP_VTABLE: u32 = la(0x0047_0000, -0x59e8);
const NET_HELP_POPUP_CLEAR_FIELDS: u32 = 0x001d_a4a8;

/// `cFEStateNetHelpPopup_ctor` (0x1d9d48): the `cUIState` constructor with the caller's lanes, the
/// vtable, the (empty) construction of the seven slot records, the two cleared words, the
/// constant word at `+0xc` (0x4c) and `ClearFields`. Returns `this`.
pub fn net_help_popup_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR_2, &[this, a1, a2, a3])?;
    wr(c, this, VTABLE, NET_HELP_POPUP_VTABLE as u64);
    wr(c, this, 0x4c, 0);
    wr(c, this, 0x50, 0);
    wr(c, this, 0x0c, 0x4c);
    call(c, NET_HELP_POPUP_CLEAR_FIELDS, &[this])?;
    Ok(this)
}
pub fn net_help_popup_ctor_a(c: &mut Cpu) {
    adapt(c, net_help_popup_ctor_a_entry)
}

fn net_help_popup_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(net_help_popup_ctor(c, this, a1, a2, a3)?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenMultiFreestylePre, OVScreenSaveRecords and OVScreenRewardList (ovstatepause.cpp): the
// small methods.

/// The overlay vtables: `cOVState` (`0x474e08`) and the three screens' own.
const OV_STATE_VTABLE: u32 = la(0x0047_0000, 0x4e08);
const MULTI_FREESTYLE_PRE_VTABLE: u32 = la(0x0047_0000, 0x26a0);
const SAVE_RECORDS_VTABLE: u32 = la(0x0047_0000, 0x22b8);
const REWARD_LIST_VTABLE: u32 = la(0x0047_0000, 0x2108);
/// `str_sp_b`: the one-character string the chat buffer starts with (a halfword).
const STR_SP_B: u32 = 0x004a_2088;
/// `gp - 0x204`: the pause menu's pending screen; `gp - 0x9f4` the "reward list opened" word.
const GP_PAUSE_SCREEN: i32 = -0x204;
const GP_REWARDS_SEEN: i32 = -0x9f4;
const OV_UPDATE: u32 = 0x0020_e900;
const SOUND_PLAY_SET: u32 = 0x0029_4f78;
const SOUND_STOP: u32 = 0x0028_72a8;
const OVS_BASE_CTOR: u32 = 0x001d_5330;
const OVS_BASE_CTOR_2: u32 = 0x001d_53b0;
const OVS_BASE_SHUTDOWN: u32 = 0x001d_58b8;
const OVS_BASE_DTOR: u32 = 0x001d_5428;
const SAVE_RECORDS_V33_CALL: u32 = 0x0039_f718;
const REWARD_LIST_SHOW_PAGE: u32 = 0x001f_fd08;
const BE_LIBRARY_NOTIFY: u32 = 0x0015_8e30;
mod ovs {
    pub const ID: u32 = 0x98;
    pub const DONE_TRANSITION: u32 = 0x48;
    pub const ALLOW_PAUSE: u32 = 0x4c;
    pub const REMOVE_PDA: u32 = 0x54;
    pub const CHAT_BUFFER: u32 = 0x58;
    pub const PAUSE_TIMER: u32 = 0x64;
    /// The save-records screen's words.
    pub const RECORDS_PAGE: u32 = 0x22c;
    pub const RECORDS_OPENED: u32 = 0x1ac;
    pub const RECORDS_FLAG_220: u32 = 0x220;
    pub const RECORDS_FLAG_224: u32 = 0x224;
}

/// `OVScreenMultiFreestylePre_OnActivate` (0x1fd0d8): `cUIState::onActivate` with the caller's
/// lanes; the pending pause screen's timer (`+0x64`) set to 0x4b0; the sound set 14 played.
/// Returns the last call's `v0`.
pub fn mf_pre_on_activate(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_ON_ACTIVATE, &[a0, a1, a2, a3])?;
    let pending = gpw(c, GP_PAUSE_SCREEN);
    if pending != 0 {
        wr(c, pending, ovs::PAUSE_TIMER, 0x4b0);
    }
    let manager = call(c, CAMERA_MANAGER, &[])?;
    call(c, SOUND_PLAY_SET, &[manager, 0x0e])
}
pub fn mf_pre_on_activate_a(c: &mut Cpu) {
    adapt(c, mf_pre_on_activate_a_entry)
}

fn mf_pre_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(mf_pre_on_activate(c, a0, a1, a2, a3)?))
}

/// `OVScreenMultiFreestylePre_OnDeactivate` (0x1fd118): clears the pending pause screen's timer
/// (`-1`) and stops the sound with the caller's `a1`..`a3` (the getter 0x28b180 is a leaf that
/// only loads `v0`, so the old body handed them to 0x2872a8 as they came in). Returns the stop's
/// `v0`.
pub fn mf_pre_on_deactivate(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let pending = gpw(c, GP_PAUSE_SCREEN);
    if pending != 0 {
        wr(c, pending, ovs::PAUSE_TIMER, u64::MAX);
    }
    let manager = call(c, CAMERA_MANAGER, &[])?;
    call(c, SOUND_STOP, &[manager, a1, a2, a3])
}
pub fn mf_pre_on_deactivate_a(c: &mut Cpu) {
    adapt(c, mf_pre_on_deactivate_a_entry)
}

fn mf_pre_on_deactivate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(mf_pre_on_deactivate(c, a1, a2, a3)?))
}

/// `OVScreenMultiFreestylePre_Update` (0x1fd150): the overlay update with the caller's lanes, then
/// with a pending pause screen whose timer is clear: timer `-1` and the rewards-seen word set.
/// Returns the update's `v0`, or `-1` with a pending screen.
pub fn mf_pre_update(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let result = call(c, OV_UPDATE, &[a0, a1, a2, a3])?;
    let pending = gpw(c, GP_PAUSE_SCREEN);
    if pending == 0 {
        return Ok(result);
    }
    if rd(c, pending, ovs::PAUSE_TIMER) == 0 {
        wr(c, pending, ovs::PAUSE_TIMER, u64::MAX);
        let address = gp_at(c, GP_REWARDS_SEEN);
        c.sw(address, 1);
    }
    Ok(u64::MAX)
}
pub fn mf_pre_update_a(c: &mut Cpu) {
    adapt(c, mf_pre_update_a_entry)
}

fn mf_pre_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(mf_pre_update(c, a0, a1, a2, a3)?))
}

/// `OVScreenSaveRecords_ctor` (0x1fe968): the screen base constructor with `a2 = 2` and the
/// caller's `a2` moved to `a3`, the page word cleared, the vtable. Returns `this`.
pub fn save_records_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> R<u64> {
    call(c, OVS_BASE_CTOR, &[this, a1, 2, a2])?;
    wr(c, this, ovs::RECORDS_PAGE, 0);
    wr(c, this, VTABLE, SAVE_RECORDS_VTABLE as u64);
    Ok(this)
}
pub fn save_records_ctor_a(c: &mut Cpu) {
    adapt(c, save_records_ctor_a_entry)
}

fn save_records_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(save_records_ctor(c, this, a1, a2)?))
}

/// `OVScreenSaveRecords_Shutdown` (0x1fec40): the screen base shutdown with every lane as it came
/// in. Returns its `v0`.
pub fn save_records_shutdown(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, OVS_BASE_SHUTDOWN, &[a0, a1, a2, a3])
}
pub fn save_records_shutdown_a(c: &mut Cpu) {
    adapt(c, save_records_shutdown_a_entry)
}

fn save_records_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(save_records_shutdown(c, a0, a1, a2, a3)?))
}

/// `OVScreenSaveRecords_v33` (0x1fec60): the first call pops the engine's screen stack
/// (`0x39f718(engine + 0x18)`), once; the opened word is set. Returns 1.
pub fn save_records_v33(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, ovs::RECORDS_OPENED) == 0 {
        let engine = rd(c, this, ENGINE);
        call(c, SAVE_RECORDS_V33_CALL, &[addi(engine, 0x18)])?;
    }
    wr(c, this, ovs::RECORDS_OPENED, 1);
    Ok(1)
}
pub fn save_records_v33_a(c: &mut Cpu) {
    adapt(c, save_records_v33_a_entry)
}

fn save_records_v33_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(save_records_v33(c, this)?))
}

/// Sets the visibility of the screen's widget named by the constant at `string`:
/// `FindObject(screen, StrHash(string))->vtable[0x48](flag)`. Returns the call's `v0`.
fn set_named_visible(c: &mut Cpu, this: u64, string: u32, flag: u64) -> R<u64> {
    let hash = hash_of(c, string)?;
    let screen = rd(c, this, SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    wcall(c, widget, 0x48, &[flag])
}

/// `OVScreenSaveRecords_v38` (0x1ff278): `(this, flag)`: the two record widgets
/// (`0x470188`, `0x4a20a0`) get visibility `flag ^ 1`; the flag word `+0x220` is stored last.
/// Returns the last call's `v0`.
pub fn save_records_v38(c: &mut Cpu, this: u64, flag: u64) -> R<u64> {
    let visible = flag ^ 1;
    set_named_visible(c, this, la(0x0047_0000, 0x188), visible)?;
    let result = set_named_visible(c, this, la(0x004a_0000, 0x20a0), visible)?;
    wr(c, this, ovs::RECORDS_FLAG_220, visible);
    Ok(result)
}
pub fn save_records_v38_a(c: &mut Cpu) {
    adapt(c, save_records_v38_a_entry)
}

fn save_records_v38_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    Ok(Out::raw(save_records_v38(c, this, flag)?))
}

/// `OVScreenSaveRecords_v39` (0x1ff310): `(this, a1, flag)` with the flag in `a2`: the widgets
/// `0x4a2090` and `0x4a2568` get visibility `flag ^ 1` (the first found widget is set after the
/// word `+0x224` is stored). Returns the last call's `v0`.
pub fn save_records_v39(c: &mut Cpu, this: u64, flag: u64) -> R<u64> {
    let visible = flag ^ 1;
    let hash = hash_of(c, la(0x004a_0000, 0x2090))?;
    let screen = rd(c, this, SCREEN);
    let first = call(c, FIND_OBJECT, &[screen, hash])?;
    set_named_visible(c, this, la(0x004a_0000, 0x2568), visible)?;
    wr(c, this, ovs::RECORDS_FLAG_224, visible);
    wcall(c, first, 0x48, &[visible])
}
pub fn save_records_v39_a(c: &mut Cpu) {
    adapt(c, save_records_v39_a_entry)
}

fn save_records_v39_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(2);
    Ok(Out::raw(save_records_v39(c, this, flag)?))
}

/// `OVScreenSaveRecords_v37` (0x1ff170): `(this, page)`: when the page changed, the four page
/// widgets (`0x4a2090`, `0x4a2568`, `0x470188`, `0x4a20a0`) get visibility `page ^ 1` and the page
/// word `+0x22c` is stored. Returns the last call's `v0` (the old page word when unchanged).
pub fn save_records_v37(c: &mut Cpu, this: u64, page: u64) -> R<u64> {
    let old = rd(c, this, ovs::RECORDS_PAGE);
    if old == page {
        return Ok(old);
    }
    let visible = page ^ 1;
    let mut result = 0;
    for string in [
        la(0x004a_0000, 0x2090),
        la(0x004a_0000, 0x2568),
        la(0x0047_0000, 0x188),
        la(0x004a_0000, 0x20a0),
    ] {
        result = set_named_visible(c, this, string, visible)?;
    }
    wr(c, this, ovs::RECORDS_PAGE, page);
    Ok(result)
}
pub fn save_records_v37_a(c: &mut Cpu) {
    adapt(c, save_records_v37_a_entry)
}

fn save_records_v37_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let page = a.d(1);
    Ok(Out::raw(save_records_v37(c, this, page)?))
}

/// `OVScreenRewardList_OnActivate` (0x1ff6d0): `cUIState::onActivate` with the caller's lanes, then
/// `ShowPage(this, 0)`. Returns its `v0`.
pub fn reward_list_on_activate(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_ON_ACTIVATE, &[a0, a1, a2, a3])?;
    call(c, REWARD_LIST_SHOW_PAGE, &[a0, 0])
}
pub fn reward_list_on_activate_a(c: &mut Cpu) {
    adapt(c, reward_list_on_activate_a_entry)
}

fn reward_list_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(reward_list_on_activate(c, a0, a1, a2, a3)?))
}

/// `OVScreenRewardList_OnWidgetAction` (0x1ff700): `(this, widget, action)`. `None` leaves `v0`
/// without a widget; any action but 5 leaves 5; action 5 marks the rewards seen and notifies
/// the `BELibrary` interface 13. Returns that call's `v0`.
pub fn reward_list_on_widget_action(c: &mut Cpu, widget: u64, action: u64) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if action != 5 {
        return Ok(Some(5));
    }
    let address = gp_at(c, GP_REWARDS_SEEN);
    c.sw(address, 1);
    let interface = be_interface(c, 0x0d)?;
    Ok(Some(call(c, BE_LIBRARY_NOTIFY, &[interface])?))
}
pub fn reward_list_on_widget_action_a(c: &mut Cpu) {
    adapt(c, reward_list_on_widget_action_a_entry)
}

fn reward_list_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    let action = a.d(2);
    Ok(reward_list_on_widget_action(c, widget, action)?.map_or(Out::VOID, Out::raw))
}

/// A `cUIState`-derived destructor: the state's own vtable, then `target` with every lane as it
/// came in (`a1` carries the delete flags).
fn overlay_dtor(c: &mut Cpu, vtable: u32, target: u32, args: [u64; 4]) -> R<u64> {
    wr(c, args[0], VTABLE, vtable as u64);
    call(c, target, &args)
}

/// `OVScreenMultiFreestylePre_dtor` (0x221f10), `OVScreenRewardList_dtor` (0x2221f0): the `cOVState`
/// vtable, then the `cUIState` destructor. `OVScreenSaveRecords_dtor` (0x222098): its own vtable,
/// then the screen base destructor. Returns the callee's `v0`.
pub fn mf_pre_dtor(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    overlay_dtor(c, OV_STATE_VTABLE, UISTATE_DTOR, [a0, a1, a2, a3])
}
pub fn mf_pre_dtor_a(c: &mut Cpu) {
    adapt(c, mf_pre_dtor_a_entry)
}

fn mf_pre_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(mf_pre_dtor(c, a0, a1, a2, a3)?))
}

pub fn reward_list_dtor(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    overlay_dtor(c, OV_STATE_VTABLE, UISTATE_DTOR, [a0, a1, a2, a3])
}
pub fn reward_list_dtor_a(c: &mut Cpu) {
    adapt(c, reward_list_dtor_a_entry)
}

fn reward_list_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(reward_list_dtor(c, a0, a1, a2, a3)?))
}

pub fn save_records_dtor(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    overlay_dtor(c, SAVE_RECORDS_VTABLE, OVS_BASE_DTOR, [a0, a1, a2, a3])
}
pub fn save_records_dtor_a(c: &mut Cpu) {
    adapt(c, save_records_dtor_a_entry)
}

fn save_records_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(save_records_dtor(c, a0, a1, a2, a3)?))
}

/// `OVScreenSaveRecords_ctor_2` (0x2220c0): the screen base constructor with `a1 = a2 = 0` and the
/// caller's `a3`, then the vtable. Returns `this`.
pub fn save_records_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, OVS_BASE_CTOR_2, &[this, 0, 0, a3])?;
    wr(c, this, VTABLE, SAVE_RECORDS_VTABLE as u64);
    Ok(this)
}
pub fn save_records_ctor_2_a(c: &mut Cpu) {
    adapt(c, save_records_ctor_2_a_entry)
}

fn save_records_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(save_records_ctor_2(c, this, a3)?))
}

/// The `cOVState`-derived constructors (`OVScreenMultiFreestylePre_ctor` 0x221f38,
/// `OVScreenRewardList_ctor` 0x222218): the `cUIState` constructor with the caller's lanes, the
/// overlay id (`a2`), the cleared words, the `cOVState` vtable and then the screen's own, and the
/// chat buffer's first halfword (read from `str_sp_b` after the stores). Returns `this`.
fn overlay_ctor(c: &mut Cpu, vtable: u32, args: [u64; 4]) -> R<u64> {
    let this = args[0];
    call(c, UISTATE_CTOR, &args)?;
    wr(c, this, ovs::ID, args[2]);
    wr(c, this, ovs::DONE_TRANSITION, 0);
    wr(c, this, VTABLE, OV_STATE_VTABLE as u64);
    wr(c, this, ovs::ALLOW_PAUSE, 0);
    wr(c, this, ovs::REMOVE_PDA, 0);
    let chat = c.lhu(STR_SP_B);
    wr(c, this, VTABLE, vtable as u64);
    c.sh(at(this, ovs::CHAT_BUFFER), chat);
    Ok(this)
}

pub fn mf_pre_ctor(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    overlay_ctor(c, MULTI_FREESTYLE_PRE_VTABLE, [a0, a1, a2, a3])
}
pub fn mf_pre_ctor_a(c: &mut Cpu) {
    adapt(c, mf_pre_ctor_a_entry)
}

fn mf_pre_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(mf_pre_ctor(c, a0, a1, a2, a3)?))
}

pub fn reward_list_ctor(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    overlay_ctor(c, REWARD_LIST_VTABLE, [a0, a1, a2, a3])
}
pub fn reward_list_ctor_a(c: &mut Cpu) {
    adapt(c, reward_list_ctor_a_entry)
}

fn reward_list_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(reward_list_ctor(c, a0, a1, a2, a3)?))
}

const OV_STATE_INIT: u32 = 0x0020_a380;
const REWARD_LIST_GET_ENTRY_TEXT: u32 = 0x001f_f7b8;
const OV_SET_SCREEN_TEXT: u32 = 0x0039_e8b8;

/// `OVScreenRewardList_Init` (0x1ff590): creates and starts two screens (`0x4703c8`, kept in
/// `+0x40`, and `0x46e378`, started only), the overlay init, the page row count cleared and the
/// entry text built for nothing selected; the list widget (`0x46e818`) loses flag 0x80 in its
/// flags (`+0x14`), takes the row count when its own count (`+0x96`) is smaller, else gains
/// bit 8 in `+0x90`; then two texts (`0x4a2570`, `0x4a2578`) are set on the state. Returns the
/// last call's `v0`.
pub fn reward_list_init(c: &mut Cpu, this: u64) -> R<u64> {
    for (n, string) in [la(0x0047_0000, 0x3c8), la(0x0047_0000, -0x1c88)]
        .into_iter()
        .enumerate()
    {
        let engine = rd(c, this, ENGINE);
        let name = hash_of(c, string)?;
        let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
        if n == 0 {
            wr(c, this, SCREEN, screen);
        }
        if screen != 0 {
            call(c, START_SCREEN, &[screen, 0, 0])?;
        }
    }
    call(c, OV_STATE_INIT, &[this])?;
    wr(c, this, 0x9c, 0);
    call(c, REWARD_LIST_GET_ENTRY_TEXT, &[this, 0, u64::MAX])?;
    let name = hash_of(c, la(0x0047_0000, -0x17e8))?;
    let screen = rd(c, this, SCREEN);
    let list = call(c, FIND_OBJECT, &[screen, name])?;
    if list != 0 {
        let flags = rd(c, list, 0x14) & 0xffff_ffff_ffff_ff7f;
        wr(c, list, 0x14, flags);
        let rows = rd(c, this, 0x9c);
        let have = c.lbu(at(list, 0x96));
        if (have as i64) < (rows as i64) {
            let count = c.lbu(at(this, 0x9c));
            call(c, MENU_SET_COUNT, &[list, count])?;
        } else {
            let flags = rd(c, list, 0x90) | 8;
            wr(c, list, 0x90, flags);
        }
    }
    call(
        c,
        OV_SET_SCREEN_TEXT,
        &[this, la(0x004a_0000, 0x2570) as u64],
    )?;
    call(
        c,
        OV_SET_SCREEN_TEXT,
        &[this, la(0x004a_0000, 0x2578) as u64],
    )
}
pub fn reward_list_init_a(c: &mut Cpu) {
    adapt(c, reward_list_init_a_entry)
}

fn reward_list_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(reward_list_init(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// n47: the trading cards icon, OVScreenRewardList_GetEntryText / _ShowPage and
// OVScreenSaveRecords_v26. The texts the old bodies built in stack buffers (`strncpy`,
// `UStr_Sprintf`, `UStr_Copy`, `MCManager_GetCardErrorText`) are Rust values: the entry text of
// the reward list is one owned core, the card error text comes from the movie crate's owned core,
// and a stack buffer is only lent (filled by this code) to the one call that reads it.

/// The UTF-16 units of the guest string at `at`, up to its NUL (at most 0x400 units).
fn units_at(c: &mut Cpu, at: u64) -> Vec<u16> {
    let at = at as u32;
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

/// The bytes of the guest C string at `at`, up to its NUL (at most 0x400 bytes).
fn ascii_at(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    while bytes.len() < 0x400 {
        let byte = c.lbu(at.wrapping_add(bytes.len() as u32)) as u8;
        if byte == 0 {
            break;
        }
        bytes.push(byte);
    }
    bytes
}

/// A guest `%s` argument: the units at `pointer` (a null pointer stays null).
fn wide_arg(c: &mut Cpu, pointer: u64) -> Option<Vec<u16>> {
    if pointer as u32 == 0 {
        None
    } else {
        Some(units_at(c, pointer))
    }
}

/// `UStr_Sprintf` into an owned text (a fault in the format halts the machine).
fn fmt_wide(c: &mut Cpu, format: &[u16], args: &[WArg]) -> Vec<u16> {
    match ustr_sprintf_checked(format, args) {
        Ok(units) => units,
        Err(_) => {
            let pc = c.pc;
            c.fatal(
                pc,
                "reward list: a text format the owned formatter cannot take",
            );
            Vec::new()
        }
    }
}

/// `UStr_SprintfAsciiFmt(_2)` into an owned text (a fault in the format halts the machine).
fn fmt_ascii(c: &mut Cpu, format: &[u8], args: &[WArg]) -> Vec<u16> {
    match ustr_sprintf_ascii_checked(format, args) {
        Ok(units) => units,
        Err(_) => {
            let pc = c.pc;
            c.fatal(
                pc,
                "reward list: a text format the owned formatter cannot take",
            );
            Vec::new()
        }
    }
}

/// Stores `units` and the terminating NUL at the guest address `at`.
fn write_units(c: &mut Cpu, at: u32, units: &[u16]) {
    for (i, &unit) in units.iter().enumerate() {
        c.sh(at.wrapping_add(2 * i as u32), u64::from(unit));
    }
    c.sh(at.wrapping_add(2 * units.len() as u32), 0);
}

/// Runs `f` with `text` (and its NUL, cut to fit) in a stack buffer of `bytes` bytes: the buffer
/// is filled here and lent to the callee that reads it.
fn with_wide<T>(
    c: &mut Cpu,
    text: &[u16],
    bytes: u32,
    f: impl FnOnce(&mut Cpu, u32) -> R<T>,
) -> R<T> {
    lend(c, bytes, |c, buffer| -> R<_> {
        let room = (bytes / 2 - 1) as usize;
        write_units(c, buffer, &text[..text.len().min(room)]);
        f(c, buffer)
    })
}

/// `wcall` on a widget the lookup may not have found (the old bodies dereferenced it blindly:
/// undefined; nothing is called here).
fn wcall_if(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    if widget == 0 {
        return Ok(0);
    }
    wcall(c, widget, slot, args)
}

const GALLERY_FIND_TEXTURE_BY_NAME: u32 = 0x001c_fdd0;

/// `cFEStateRewardGalleryTradingCards_v26(this, slot)` (0x1d1340, `getIconID`): the texture named
/// by the first four characters of the item's icon name (the record at `this + 0xa28 + 4 * slot`,
/// its name pointer at `+8`): `strncpy` into a five-byte text, terminated. The text is built here
/// and lent to the one `FindTextureByName` call. Returns that call's result.
pub fn trading_cards_get_icon_id(c: &mut Cpu, this: u64, slot: u64) -> R<u64> {
    let entry = add32(this, (slot as u32) << 2);
    let record = rd(c, entry, tc::SLOTS);
    let name = rd(c, record, 8);
    let mut text = [0u8; 5];
    for (i, character) in text.iter_mut().take(4).enumerate() {
        let byte = c.lbu(at(name, i as u32)) as u8;
        if byte == 0 {
            break;
        }
        *character = byte;
    }
    lend(c, 0x10, |c, buffer| -> R<_> {
        for (i, &byte) in text.iter().enumerate() {
            c.sb(buffer + i as u32, u64::from(byte));
        }
        call(c, GALLERY_FIND_TEXTURE_BY_NAME, &[this, sx(buffer)])
    })
}
pub fn trading_cards_get_icon_id_a(c: &mut Cpu) {
    adapt(c, trading_cards_get_icon_id_a_entry)
}

fn trading_cards_get_icon_id_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let slot = a.d(1);
    Ok(Out::raw(trading_cards_get_icon_id(c, this, slot)?))
}

/// What one run of `OVScreenRewardList_GetEntryText` leaves: the line count (asked with index
/// -1: it goes into the screen's `+0x9c` word) or the text of the entry.
#[derive(Debug, PartialEq, Eq)]
pub enum RewardEntry {
    Lines(u32),
    Text(Vec<u16>),
}

const REWARD_GET_NEW_REWARDS: u32 = 0x0015_8f20;
const REWARD_GET_FILE: u32 = 0x0015_a478;
const REWARD_COUNT_NEW: u32 = 0x0015_a6f0;
const REWARD_NEW_COUNT: u32 = 0x0015_a750;
const REWARD_NEW_BITS: u32 = 0x0015_a768;
const REWARD_TEST_BIT: u32 = 0x0015_a5f0;
const REWARD_TYPE_TEXT: u32 = 0x0015_af40;
const REWARD_FIND_RIDER: u32 = 0x0014_a130;
const REWARD_RIDER_CHARACTER: u32 = 0x0014_a080;
const REWARD_BOLTS_DB: u32 = 0x0014_bdb8;
const REWARD_FIND_BOLT: u32 = 0x0014_d448;
/// Keys and formats in `.rodata`: the money line, the indented `"      %s"`, the two bolt kinds,
/// the platinum header, the per-type key table (`+4 * type`), the per-category header key table
/// and the `"%s"` / empty formats.
const REWARD_MONEY_KEY: u32 = 0x0047_0400;
const REWARD_PAD_FORMAT: u32 = 0x0047_0418;
const REWARD_KEY_BOARD_GRAPHIC: u32 = 0x0047_0428;
const REWARD_KEY_ACCESSORY: u32 = 0x0047_0440;
const REWARD_KEY_PLATINUM: u32 = 0x0047_0450;
const REWARD_TYPE_KEYS: u32 = 0x0044_1ce8;
const REWARD_HEADER_KEYS: u32 = 0x0044_1c68;
const REWARD_HEADER_FORMAT: u32 = 0x004a_22a0;
const REWARD_EMPTY_FORMAT: u32 = 0x004a_2560;
/// The reward categories, the reward types per category and the bolt record size.
const REWARD_CATEGORIES: i32 = 32;
const REWARD_TYPES: i32 = 10;
const REWARD_BOLT_SIZE: u32 = 0x38;
/// The screen's line count word.
const REWARD_LINE_COUNT: u32 = 0x9c;

/// The localised string for the key at `key`: `StrHash(key)`, then the string table's lookup
/// (`world + 0x8c`, its table at `+4`, the `{delta, fn}` slot at `0x20`). The text pointer.
fn reward_locale_text(c: &mut Cpu, key: u32) -> R<u64> {
    let world = gpw(c, GP_APP);
    let locale = rd(c, world, 0x8c);
    let hash = hash_of(c, key)?;
    vcall(c, locale, 4, 0x20, &[hash])
}

/// The wide text `"      " + <localised key text>`, `UStr_SprintfAsciiFmt(.., "      %s", ..)`.
fn reward_padded(c: &mut Cpu, text: &[u16]) -> Vec<u16> {
    let pad = ascii_at(c, REWARD_PAD_FORMAT);
    fmt_ascii(c, &pad, &[WArg::Wide(Some(text))])
}

/// `OVScreenRewardList_GetEntryText(this, out, index)` (0x1ff7b8, `checkRewardList`) as an owned
/// result: walks the 32 reward categories of the new rewards and numbers the lines (the money
/// line first when there is any, then per category a header line and one line per new reward
/// of the types 0..9) and returns the text of line `index`, or with index -1 the number of
/// lines. An index past the last line gives the empty "no entry" text. Every callee is asked in
/// the old body's order; the per-type seen counters (the old body's zeroed stack words) are a
/// Rust array and the text scratch buffers (`UStr_Copy`, `UStr_Sprintf` into the stack) are
/// values.
pub fn reward_list_entry_value(c: &mut Cpu, index: u64) -> R<RewardEntry> {
    let index = index as u32;
    // The line the caller wants, counted from 1 like the running line number.
    let target = index.wrapping_add(1) as i32;
    let interface = be_interface(c, 0xd)?;
    let new = call(c, REWARD_GET_NEW_REWARDS, &[interface])?;
    let file = sx(call(c, REWARD_GET_FILE, &[])? as u32);
    let any_new = call(c, REWARD_COUNT_NEW, &[new])? != 0;
    let money = rd(c, interface, 0x10);
    let mut lines: i32 = 0;
    if !any_new && money == 0 {
        return Ok(reward_entry_end(c, index, lines));
    }
    // The line number counted so far (the old body's `s0`).
    let mut line: i32 = 0;
    if money != 0 {
        lines = 1;
        line = 1;
        if target == 1 {
            let text = reward_locale_text(c, REWARD_MONEY_KEY)?;
            let format = units_at(c, text);
            let cash = call(c, FORMAT_MONEY, &[money])?;
            return Ok(RewardEntry::Text(ustr_sprintf_guest_args(
                c,
                &format,
                &[cash],
            )));
        }
    }
    // How many rewards of each type were seen so far (all categories).
    let mut seen = [0u32; REWARD_TYPES as usize];
    for category in 0..REWARD_CATEGORIES {
        let header = lines.wrapping_add(1);
        line = line.wrapping_add(1);
        let mut kind: i32 = 0;
        while kind < REWARD_TYPES {
            let count = call(
                c,
                REWARD_NEW_COUNT,
                &[new, sx(category as u32), kind as u64],
            )?;
            match kind {
                8 => {
                    // The cheat characters: a line for ten or more.
                    kind += 1;
                    if (count as i64) >= 10 {
                        line = line.wrapping_add(1);
                        if target == line {
                            return reward_cheat_line(c, file, count);
                        }
                    }
                }
                9 => {
                    // Accessories and board graphics: the first of them takes the line.
                    if (count as i64) <= 0 {
                        kind += 1;
                    } else {
                        line = line.wrapping_add(1);
                        if target != line {
                            kind += 1;
                        } else {
                            return reward_accessory_line(c, new);
                        }
                    }
                }
                _ => {
                    // Bit-tested rewards: one line per set bit not seen yet.
                    let mut remaining = count;
                    if (remaining as i64) > 0 {
                        let bits = call(c, REWARD_NEW_BITS, &[new, kind as u64])?;
                        let slot = kind as usize;
                        loop {
                            let bit = sx(seen[slot]);
                            let set = call(c, REWARD_TEST_BIT, &[new, bit, bits])? != 0;
                            if set {
                                line = line.wrapping_add(1);
                                remaining = addi(remaining, -1);
                                if target == line {
                                    return if kind != 2 {
                                        reward_trophy_line(c, file, kind, bit)
                                    } else {
                                        reward_type2_line(c, file, bit)
                                    };
                                }
                            }
                            seen[slot] = seen[slot].wrapping_add(1);
                            if (remaining as i64) <= 0 {
                                break;
                            }
                        }
                    }
                    kind += 1;
                }
            }
        }
        // The end of the category: no reward line drops the header again.
        if header == line {
            lines = header.wrapping_sub(1);
            line = lines;
        } else if header == target {
            return reward_header_line(c, category);
        } else {
            lines = line;
        }
    }
    Ok(reward_entry_end(c, index, lines))
}

/// The end of `GetEntryText`: with index -1 the line count, else the empty "no entry" text.
fn reward_entry_end(c: &mut Cpu, index: u32, lines: i32) -> RewardEntry {
    if index as i32 == -1 {
        RewardEntry::Lines(lines as u32)
    } else {
        let format = ascii_at(c, REWARD_EMPTY_FORMAT);
        RewardEntry::Text(fmt_ascii(c, &format, &[]))
    }
}

/// The cheat character line: the localised "cheat character" text with the type text of
/// `count - 10`, indented.
fn reward_cheat_line(c: &mut Cpu, file: u64, count: u64) -> R<RewardEntry> {
    let key = c.lw(REWARD_TYPE_KEYS + 0x20) as u32;
    let text = reward_locale_text(c, key)?;
    let format = units_at(c, text);
    let name = call(c, REWARD_TYPE_TEXT, &[file, 8, addi(count, -10)])?;
    let inner = ustr_sprintf_guest_args(c, &format, &[name]);
    Ok(RewardEntry::Text(reward_padded(c, &inner)))
}

/// The line of a bit-tested reward type other than 2: the type's localised text (indented) as
/// the format of the reward's own type text.
fn reward_trophy_line(c: &mut Cpu, file: u64, kind: i32, bit: u64) -> R<RewardEntry> {
    let key = c.lw(REWARD_TYPE_KEYS + 4 * kind as u32) as u32;
    let text = reward_locale_text(c, key)?;
    let text = units_at(c, text);
    let format = reward_padded(c, &text);
    let name = call(c, REWARD_TYPE_TEXT, &[file, kind as u64, bit])?;
    Ok(RewardEntry::Text(ustr_sprintf_guest_args(
        c,
        &format,
        &[name],
    )))
}

/// The line of reward type 2: the localised text of the key `GetRewardTypeText` answers, indented.
fn reward_type2_line(c: &mut Cpu, file: u64, bit: u64) -> R<RewardEntry> {
    let world = gpw(c, GP_APP);
    let locale = rd(c, world, 0x8c);
    let key = call(c, REWARD_TYPE_TEXT, &[file, 2, bit])?;
    let hash = call(c, STR_HASH, &[key])?;
    let text = vcall(c, locale, 4, 0x20, &[hash])?;
    let text = wide_arg(c, text);
    let pad = ascii_at(c, REWARD_PAD_FORMAT);
    Ok(RewardEntry::Text(fmt_ascii(
        c,
        &pad,
        &[WArg::Wide(text.as_deref())],
    )))
}

/// The line of an accessory or board graphic reward: the kind's localised text (indented) as the
/// format of the bolt record's name (`+0x14`). The bolt is the one the rider's character and the
/// new rewards' bolt id name; with none found the record is address 0 (the old body read there).
fn reward_accessory_line(c: &mut Cpu, new: u64) -> R<RewardEntry> {
    let rider = call(c, REWARD_FIND_RIDER, &[0])?;
    let character = call(c, REWARD_RIDER_CHARACTER, &[rider])?;
    let bolt_id = c.lh(at(new, 4));
    let database = call(c, REWARD_BOLTS_DB, &[])?;
    let found = call(c, REWARD_FIND_BOLT, &[database, character, bolt_id])?;
    let record = if (found as i64) >= 0 {
        let table = rd(c, database, 4);
        add32(table, (found as u32).wrapping_mul(REWARD_BOLT_SIZE))
    } else {
        0
    };
    let flags = rd(c, record, 0x34);
    let key = if flags & 0x800 == 0 {
        REWARD_KEY_ACCESSORY
    } else {
        REWARD_KEY_BOARD_GRAPHIC
    };
    let text = reward_locale_text(c, key)?;
    let text = units_at(c, text);
    let format = reward_padded(c, &text);
    let name = rd(c, record, 0x14);
    Ok(RewardEntry::Text(ustr_sprintf_guest_args(
        c,
        &format,
        &[name],
    )))
}

/// The header line of category `category`: its localised title, or "platinum earned" for the
/// last three categories while the interface's platinum word (`+0x14`) is clear.
fn reward_header_line(c: &mut Cpu, category: i32) -> R<RewardEntry> {
    let interface = be_interface(c, 0xd)?;
    let platinum = if interface != 0 {
        rd(c, interface, 0x14)
    } else {
        u64::MAX
    };
    let last_three = add32(sx(category as u32), 0xffff_ffef) < 3;
    let key = if last_three && platinum == 0 {
        REWARD_KEY_PLATINUM
    } else {
        c.lw(REWARD_HEADER_KEYS.wrapping_add((category as u32) << 2)) as u32
    };
    let text = reward_locale_text(c, key)?;
    let text = wide_arg(c, text);
    let format = ascii_at(c, REWARD_HEADER_FORMAT);
    Ok(RewardEntry::Text(fmt_ascii(
        c,
        &format,
        &[WArg::Wide(text.as_deref())],
    )))
}

/// `OVScreenRewardList_GetEntryText(this, out, index)` (0x1ff7b8, `checkRewardList`): the text of
/// line `index` into the wide buffer `out`, or with index -1 the line count into `this + 0x9c`.
pub fn reward_list_get_entry_text(c: &mut Cpu, this: u64, out: u64, index: u64) -> R<()> {
    match reward_list_entry_value(c, index)? {
        RewardEntry::Lines(lines) => wr(c, this, REWARD_LINE_COUNT, u64::from(lines)),
        RewardEntry::Text(units) => write_units(c, out as u32, &units),
    }
    Ok(())
}
pub fn reward_list_get_entry_text_a(c: &mut Cpu) {
    adapt(c, reward_list_get_entry_text_a_entry)
}

fn reward_list_get_entry_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let out = a.d(1);
    let index = a.d(2);
    reward_list_get_entry_text(c, this, out, index)?;
    Ok(Out::VOID)
}

/// The text of line `index` for a caller that shows it at once; the line count of index -1 goes
/// into `this + 0x9c`, and the text stays empty (the old buffer was left unwritten).
fn reward_list_text(c: &mut Cpu, this: u64, index: u64) -> R<Vec<u16>> {
    Ok(match reward_list_entry_value(c, index)? {
        RewardEntry::Lines(lines) => {
            wr(c, this, REWARD_LINE_COUNT, u64::from(lines));
            Vec::new()
        }
        RewardEntry::Text(units) => units,
    })
}

const UI_TEXT_SET_WIDE: u32 = 0x003a_0e90;
const UI_TEXT_SET_WRAPPED: u32 = 0x003a_0d00;
/// The row names `"0"`..`"8"` (the template's second character is the NUL), the up and down arrow
/// objects.
const REWARD_ROW_NAME: u32 = 0x004a_2580;
const REWARD_ARROW_UP: u32 = 0x004a_2570;
const REWARD_ARROW_DOWN: u32 = 0x004a_2578;
const REWARD_ROWS: u32 = 9;
/// The row text colour words (`gp - 0x553c`, `-0x5538`, `-0x5534`; the first component is 1.0),
/// the colour block in the text object (`+0x88`), and the widget slots.
const REWARD_TINT: [i32; 3] = [-0x553c, -0x5538, -0x5534];
const TEXT_TINT: u32 = 0x88;
const WIDGET_SET_ENABLED: u32 = 0xc8;
const WIDGET_SET_STATIC: u32 = 0x40;
const WIDGET_SET_VISIBLE: u32 = 0x48;

/// `OVScreenRewardList_ShowPage(this, which)` (0x1ffd08, `updateMenu`): the nine text rows of the
/// reward list show the entries `which..which + 8`; with fewer than ten lines the rows are tinted
/// and made static (enabled and static flags set); the up arrow is shown unless `which` is 0 and
/// the down arrow unless the page reaches the last line.
pub fn reward_list_show_page(c: &mut Cpu, this: u64, which: u64) -> R<()> {
    let template = [
        c.lbu(REWARD_ROW_NAME) as u8,
        c.lbu(REWARD_ROW_NAME + 1) as u8,
    ];
    let mut tint = [0x3f80_0000u32; 4];
    for (word, offset) in tint[1..].iter_mut().zip(REWARD_TINT) {
        let address = gp_at(c, offset);
        *word = c.lw(address) as u32;
    }
    for row in 0..REWARD_ROWS {
        let name = [0x30 + row as u8, template[1]];
        let index = sx(row.wrapping_add(which as u32));
        let units = reward_list_text(c, this, index)?;
        let hash = sx(str_hash_bytes(&name));
        let screen = rd(c, this, SCREEN);
        let object = call(c, FIND_OBJECT, &[screen, hash])?;
        if object != 0 {
            // The text is lent to the one setter call that reads it.
            with_wide(c, &units, 0x190, |c, text| {
                call(c, UI_TEXT_SET_WIDE, &[object, sx(text)]).map(|_| ())
            })?;
        }
        if (rd(c, this, REWARD_LINE_COUNT) as i64) < 10 && object != 0 {
            for (i, &word) in tint.iter().enumerate() {
                c.sw(at(object, TEXT_TINT + 4 * i as u32), u64::from(word));
            }
            wcall(c, object, WIDGET_SET_ENABLED, &[1])?;
            wcall(c, object, WIDGET_SET_STATIC, &[1])?;
        }
    }
    let hash = hash_of(c, REWARD_ARROW_UP)?;
    let screen = rd(c, this, SCREEN);
    let arrow = call(c, FIND_OBJECT, &[screen, hash])?;
    wcall_if(c, arrow, WIDGET_SET_VISIBLE, &[u64::from(which != 0)])?;
    let count = rd(c, this, REWARD_LINE_COUNT);
    let hash = hash_of(c, REWARD_ARROW_DOWN)?;
    let screen = rd(c, this, SCREEN);
    let arrow = call(c, FIND_OBJECT, &[screen, hash])?;
    let more = (add32(which, 9) as i64) < (count as i64);
    wcall_if(c, arrow, WIDGET_SET_VISIBLE, &[u64::from(more)])?;
    Ok(())
}
pub fn reward_list_show_page_a(c: &mut Cpu) {
    adapt(c, reward_list_show_page_a_entry)
}

fn reward_list_show_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let which = a.d(1);
    reward_list_show_page(c, this, which)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// n47 (g2): OVScreenRewardList_TransitionIn and OVScreenMultiFreestylePre_Init. The wide and ASCII
// text buffers the old bodies filled through `UStr_Copy`, `UStr_FromAscii_2`, `UStr_Sprintf`,
// `UStr_SprintfAsciiFmt_2`, `strcpy` and `sprintf` are Rust values (the owned formatters); a
// finished text is lent in a stack buffer to the one setter call that reads it.

/// The pre-event state's mode byte, multiplayer flag byte and event kind byte
/// (`0x535c10..0x535c12`).
const PRE_MODE: u32 = la(0x0053_0000, 0x5c10);
const PRE_MP: u32 = la(0x0053_0000, 0x5c11);
const PRE_EVENT: u32 = la(0x0053_0000, 0x5c12);

const BE_TRACK_NAME: u32 = 0x0014_4bf0;
const BE_HUMAN_RIDER: u32 = 0x0014_6e98;
const BE_RIDER_NAME: u32 = 0x0014_6f88;
const BE_DISPLAY_NAME: u32 = 0x0014_ee58;
const EVENT_NAME_TEXT: u32 = 0x001f_d190;

/// `UStr_FromAscii_2`: each (signed) byte of a `char*` text becomes one unit.
fn widen_bytes(bytes: &[u8]) -> Vec<u16> {
    bytes.iter().map(|&b| b as i8 as i16 as u16).collect()
}

/// A guest `%S` argument: the bytes at `pointer` (a null pointer stays null).
fn ascii_arg(c: &mut Cpu, pointer: u64) -> Option<Vec<u8>> {
    if pointer as u32 == 0 {
        None
    } else {
        Some(ascii_at(c, pointer as u32))
    }
}

/// `StrHash(name)` then `UIScreen_FindObject(*(owner + SCREEN), hash)`: the screen is read after
/// the hash call.
fn find_named(c: &mut Cpu, owner: u64, name: u32) -> R<u64> {
    let hash = hash_of(c, name)?;
    let screen = rd(c, owner, SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

/// The reward screen's "transition done" word, and its strings: the formats `"%S - Jam"`,
/// `"%S - %s"` and `"%S"`, the widgets `title_rewardlisting` and `1text`, the key
/// `kT_OVRCMNCongratUser`.
const RL_DONE: u32 = 0x48;
const RLT_JAM_FORMAT: u32 = la(0x0047_0000, -0xae0);
const RLT_NAME_FORMAT: u32 = la(0x004a_0000, 0x2400);
const RLT_NAME_ONLY: u32 = la(0x004a_0000, 0x2590);
const RLT_TITLE_WIDGET: u32 = la(0x0047_0000, 0x468);
const RLT_TEXT_WIDGET: u32 = la(0x004a_0000, 0x2588);
const RLT_CONGRATS: u32 = la(0x0047_0000, 0x480);
/// The locale keys of the mode byte's value 0..5 (0 and 5 the same key, 4 none).
const RLT_MODE_KEYS: [u32; 6] = [
    la(0x0047_0000, -0x1ab8),
    la(0x0047_0000, -0x1c68),
    la(0x0047_0000, -0x1c58),
    la(0x0047_0000, -0x1c40),
    0,
    la(0x0047_0000, -0x1ab8),
];
/// The old frame's wide text buffers were 0xd0 bytes (`title[0x68]`) and 0x40 (`num[0x20]`).
const WIDE_TITLE_BYTES: u32 = 0xd0;

/// `OVScreenRewardList_TransitionIn(this)` (0x1fff78, `onGainTransition`): once (the done word
/// `+0x48` is set at the end): the title text on `title_rewardlisting`, by the event kind byte
/// (5: `"%S - Jam"` with the track name; 6 to 11: the event-name text; else `"%S - %s"` with the
/// track name and the mode's locale text) and the congratulation text on `1text` (the human
/// rider's name through `"%S"`, into the locale's `kT_OVRCMNCongratUser` format). Every text is
/// an owned value, lent to the one `UIText_SetWideString` that reads it. A text longer than the
/// old stack buffer (an overflow there) is cut to fit the lent one. Returns 0.
pub fn reward_list_transition_in(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, RL_DONE) == 0 {
        let names = be_interface(c, 2)?;
        let players = be_interface(c, 1)?;
        let track = be_interface(c, 0)?;
        let kind = c.lb(PRE_EVENT) as u8 as i8 as i64;
        let mode = c.lb(PRE_MODE) as u8 as i8 as i64;
        let title: Vec<u16> = if kind == 5 {
            let name = call(c, BE_TRACK_NAME, &[track])?;
            let name = ascii_arg(c, name);
            let format = ascii_at(c, RLT_JAM_FORMAT);
            fmt_ascii(c, &format, &[WArg::Ascii(name.as_deref())])
        } else if (5..12).contains(&kind) {
            let text = call(c, EVENT_NAME_TEXT, &[kind as u64])?;
            units_at(c, text)
        } else {
            let key = usize::try_from(mode)
                .ok()
                .and_then(|m| RLT_MODE_KEYS.get(m).copied())
                .filter(|&key| key != 0);
            let sub = match key {
                Some(key) => reward_locale_text(c, key)?,
                None => 0,
            };
            let name = call(c, BE_TRACK_NAME, &[track])?;
            let name = ascii_arg(c, name);
            let sub = wide_arg(c, sub);
            let format = ascii_at(c, RLT_NAME_FORMAT);
            fmt_ascii(
                c,
                &format,
                &[WArg::Ascii(name.as_deref()), WArg::Wide(sub.as_deref())],
            )
        };
        let widget = find_named(c, this, RLT_TITLE_WIDGET)?;
        with_wide(c, &title, WIDE_TITLE_BYTES, |c, text| {
            call(c, UI_TEXT_SET_WIDE, &[widget, sx(text)]).map(|_| ())
        })?;
        let rider = call(c, BE_HUMAN_RIDER, &[players, 0])?;
        let text_widget = find_named(c, this, RLT_TEXT_WIDGET)?;
        let rider_name = call(c, BE_DISPLAY_NAME, &[names, rider])?;
        let rider_name = ascii_arg(c, rider_name);
        let format = ascii_at(c, RLT_NAME_ONLY);
        let number = fmt_ascii(c, &format, &[WArg::Ascii(rider_name.as_deref())]);
        let congrats = reward_locale_text(c, RLT_CONGRATS)?;
        let format = units_at(c, congrats);
        let line = fmt_wide(c, &format, &[WArg::Wide(Some(number.as_slice()))]);
        with_wide(c, &line, WIDE_TITLE_BYTES, |c, text| {
            call(c, UI_TEXT_SET_WIDE, &[text_widget, sx(text)]).map(|_| ())
        })?;
    }
    wr(c, this, RL_DONE, 1);
    Ok(0)
}
pub fn reward_list_transition_in_a(c: &mut Cpu) {
    adapt(c, reward_list_transition_in_a_entry)
}

fn reward_list_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(reward_list_transition_in(c, this)?))
}

/// The pre-event screen's string keys and widget names (`MFI_*`).
const MFI_SCREEN_NAME: u32 = la(0x0047_0000, -0x1f8);
const MFI_DARK_SCREEN: u32 = la(0x0047_0000, -0x1c88);
const MFI_WIDGET_A: u32 = la(0x004a_0000, 0x21b0);
const MFI_TEXT_ID_A: u32 = la(0x0047_0000, -0x3f8);
const MFI_WIDGET_B: u32 = la(0x004a_0000, 0x21b8);
const MFI_LOCALE_MODE1: u32 = la(0x0047_0000, -0x1c68);
const MFI_LOCALE_MODE2: u32 = la(0x0047_0000, -0x1c58);
const MFI_LOCALE_MODE3: u32 = la(0x0047_0000, -0x1c40);
const MFI_LOCALE_MODE5: u32 = la(0x0047_0000, -0x1ab8);
/// The title formats `"%s - %s"` and (mode 6) `"%s - Jam"`.
const MFI_FORMAT_DEFAULT: u32 = la(0x004a_0000, 0x2140);
const MFI_FORMAT_6: u32 = la(0x0047_0000, -0x1aa8);
const MFI_WIDGET_C: u32 = la(0x004a_0000, 0x2520);
const MFI_WIDGET_D: u32 = la(0x004a_0000, 0x2528);
const MFI_SHOW_2530: u32 = la(0x004a_0000, 0x2530);
const MFI_SHOW_2538: u32 = la(0x004a_0000, 0x2538);
const MFI_KEY_MODE1: u32 = la(0x0047_0000, -0x2c8);
const MFI_KEY_MODE23: u32 = la(0x0047_0000, -0x2a8);
const MFI_LOCALE_PLAYER2: u32 = la(0x0047_0000, -0x1e8);
const MFI_WIDGET_E: u32 = la(0x004a_0000, 0x2540);
const MFI_HIDE_46E888: u32 = la(0x0047_0000, -0x1778);
const MFI_HIDE_46FE28: u32 = la(0x0047_0000, -0x1d8);
const MFI_KEY_CAPTION_4: u32 = la(0x0047_0000, -0x1c8);
const MFI_KEY_CAPTION_OTHER: u32 = la(0x0047_0000, -0x1b0);
const MFI_WIDGET_F: u32 = la(0x0047_0000, -0x190);
const MFI_KEY_EVENT_0_4: u32 = la(0x0047_0000, -0x180);
const MFI_KEY_EVENT_OTHER: u32 = la(0x0047_0000, -0x168);
const MFI_RESULT_WIDGET: u32 = la(0x0047_0000, -0x218);
/// The result text's `"%d"` format.
const MFI_FORMAT_NUMBER: u32 = la(0x004a_0000, 0x2138);
const MFI_VALUE: u32 = 0x0015_5130;
const MFI_FORMAT_TEXT: u32 = 0x0020_a1a8;
const OV_SHOW_OBJECT: u32 = 0x0039_e948;
const OV_HIDE_OBJECT: u32 = 0x0039_e8b8;
/// The old frame's `line[0x68]` (0xd0 bytes), `label[0x130]` (0x260 bytes) and `num[0x20]`
/// (0x20 bytes) text buffers.
const MFI_LINE_BYTES: u32 = 0xd0;
const MFI_LABEL_BYTES: u32 = 0x260;
const MFI_NUMBER_BYTES: u32 = 0x20;

/// `OVScreenMultiFreestylePre_Init(this)` (0x1fc878, `onCreateScreen`): creates and starts the
/// pre-event screen and its dark overlay, initialises the overlay, fetches the back-end
/// interfaces (players, track, names, interface 8), sets the two title/header widgets, builds
/// the track title (by the mode byte `0x535c10`: modes 1/2/3/5 a locale key, mode 6 its own
/// format), sets the rider name (by the multiplayer flag `0x535c11`: 2 uses the player name),
/// shows/hides the mode widgets, builds the second player's line, the caption and the result
/// text (event kind `0x535c12`: 0/4 or the `"%d"` path). The title, the second player's line and
/// the number are owned values lent to the one setter that reads each. Returns the last
/// setter's `v0`.
pub fn mf_pre_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = hash_of(c, MFI_SCREEN_NAME)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let engine = rd(c, this, ENGINE);
    let hash = hash_of(c, MFI_DARK_SCREEN)?;
    let overlay = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    if overlay != 0 {
        call(c, START_SCREEN, &[overlay, 0, 0])?;
    }
    call(c, OV_STATE_INIT, &[this])?;
    let players = be_interface(c, 1)?;
    let track = be_interface(c, 0)?;
    let names = be_interface(c, 2)?;
    let misc = be_interface(c, 8)?;
    let event = c.lb(PRE_EVENT) as u8 as i8 as i64;
    let mode = c.lb(PRE_MODE) as u8 as i8 as i64;
    let widget_a = find_named(c, this, MFI_WIDGET_A)?;
    let hash = hash_of(c, MFI_TEXT_ID_A)?;
    call(c, SET_STRING_ID, &[widget_a, hash])?;
    let widget_b = find_named(c, this, MFI_WIDGET_B)?;
    // The track title: the track name widened (`UStr_FromAscii_2`) and the mode's locale text
    // through `"%s - %s"` (`"%s - Jam"` for mode 6: the second argument is not read).
    let track_name = call(c, BE_TRACK_NAME, &[track])?;
    let track_text = widen_bytes(&ascii_at(c, track_name as u32));
    let key = match mode {
        1 => Some(MFI_LOCALE_MODE1),
        2 => Some(MFI_LOCALE_MODE2),
        3 => Some(MFI_LOCALE_MODE3),
        5 => Some(MFI_LOCALE_MODE5),
        _ => None,
    };
    let sub = match key {
        Some(key) => reward_locale_text(c, key)?,
        None => 0,
    };
    let sub = wide_arg(c, sub);
    let format = ascii_at(
        c,
        if mode == 6 {
            MFI_FORMAT_6
        } else {
            MFI_FORMAT_DEFAULT
        },
    );
    let args = [
        WArg::Wide(Some(track_text.as_slice())),
        WArg::Wide(sub.as_deref()),
    ];
    let title = fmt_ascii(c, &format, if mode == 6 { &args[..1] } else { &args[..] });
    with_wide(c, &title, MFI_LINE_BYTES, |c, text| {
        call(c, UI_TEXT_SET_WIDE, &[widget_b, sx(text)]).map(|_| ())
    })?;
    let widget_c = find_named(c, this, MFI_WIDGET_C)?;
    let mp = c.lb(PRE_MP) as u8 as i8 as i64;
    let name = if mp == 2 {
        call(c, BE_RIDER_NAME, &[players, 0])?
    } else {
        let rider = call(c, BE_HUMAN_RIDER, &[players, 0])?;
        call(c, BE_DISPLAY_NAME, &[names, rider])?
    };
    call(c, SET_ASCII_STRING, &[widget_c, name])?;
    let widget_d = find_named(c, this, MFI_WIDGET_D)?;
    if (1..=3).contains(&mode) {
        call(c, OV_SHOW_OBJECT, &[this, MFI_SHOW_2530 as u64])?;
        call(c, OV_SHOW_OBJECT, &[this, MFI_SHOW_2538 as u64])?;
        let widget = find_named(c, this, MFI_SHOW_2530)?;
        let key = if mode == 1 {
            MFI_KEY_MODE1
        } else {
            MFI_KEY_MODE23
        };
        let hash = hash_of(c, key)?;
        call(c, SET_STRING_ID, &[widget, hash])?;
    } else {
        call(c, OV_HIDE_OBJECT, &[this, MFI_SHOW_2530 as u64])?;
        call(c, OV_HIDE_OBJECT, &[this, MFI_SHOW_2538 as u64])?;
    }
    let widget_e = find_named(c, this, MFI_WIDGET_A)?;
    let hash = hash_of(c, MFI_TEXT_ID_A)?;
    call(c, SET_STRING_ID, &[widget_e, hash])?;
    // The second player's line: the player's name (the `strcpy` into the old `rider[0x20]`) as
    // the `%S` argument of the locale's "vs" format.
    let mp = c.lb(PRE_MP) as u8 as i8 as i64;
    let name = if mp == 2 {
        call(c, BE_RIDER_NAME, &[players, 1])?
    } else {
        let rider = call(c, BE_HUMAN_RIDER, &[players, 1])?;
        call(c, BE_DISPLAY_NAME, &[names, rider])?
    };
    let name = ascii_at(c, name as u32);
    let locale = reward_locale_text(c, MFI_LOCALE_PLAYER2)?;
    let format = units_at(c, locale);
    let label = fmt_wide(c, &format, &[WArg::Ascii(Some(name.as_slice()))]);
    let widget = find_named(c, this, MFI_WIDGET_E)?;
    with_wide(c, &label, MFI_LABEL_BYTES, |c, text| {
        call(c, UI_TEXT_SET_WIDE, &[widget, sx(text)]).map(|_| ())
    })?;
    if mode == 2 || mode == 3 {
        call(c, OV_HIDE_OBJECT, &[this, MFI_HIDE_46FE28 as u64])?;
    } else if mode == 5 || mode == 6 {
        call(c, OV_HIDE_OBJECT, &[this, MFI_HIDE_46E888 as u64])?;
        call(c, OV_HIDE_OBJECT, &[this, MFI_HIDE_46FE28 as u64])?;
    }
    let key = if event == 4 {
        MFI_KEY_CAPTION_4
    } else {
        MFI_KEY_CAPTION_OTHER
    };
    let hash = hash_of(c, key)?;
    call(c, SET_STRING_ID, &[widget_d, hash])?;
    let widget = find_named(c, this, MFI_WIDGET_F)?;
    if event == 0 || event == 4 {
        let hash = hash_of(c, MFI_KEY_EVENT_0_4)?;
        call(c, SET_STRING_ID, &[widget, hash])?;
        let value = call(c, MFI_VALUE, &[misc, 0])?;
        let result = find_named(c, this, MFI_RESULT_WIDGET)?;
        let text = call(c, MFI_FORMAT_TEXT, &[value])?;
        call(c, SET_ASCII_STRING, &[result, text])
    } else {
        let hash = hash_of(c, MFI_KEY_EVENT_OTHER)?;
        call(c, SET_STRING_ID, &[widget, hash])?;
        let value = call(c, MFI_VALUE, &[misc, 0])?;
        let result = find_named(c, this, MFI_RESULT_WIDGET)?;
        // `sprintf(num, "%d", value)`: an owned text, lent to the one setter.
        let number = sprintf_guest_format(c, MFI_FORMAT_NUMBER, &[PrintfArg::Int(value)]);
        lend(c, MFI_NUMBER_BYTES, |c, buffer| -> R<_> {
            let room = (MFI_NUMBER_BYTES - 1) as usize;
            let number = &number[..number.len().min(room)];
            for (i, &byte) in number.iter().enumerate() {
                c.sb(buffer + i as u32, u64::from(byte));
            }
            c.sb(buffer + number.len() as u32, 0);
            call(c, SET_ASCII_STRING, &[result, sx(buffer)])
        })
    }
}
pub fn mf_pre_init_a(c: &mut Cpu) {
    adapt(c, mf_pre_init_a_entry)
}

fn mf_pre_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mf_pre_init(c, this)?))
}

const MC_MANAGER_GET: u32 = 0x0022_7f80;
const MC_ON_NO_CARDS: u32 = 0x001d_8240;
const MC_STEP_SLOT_DIR: u32 = 0x001d_97e0;
/// `OVScreenSaveRecords_v26` layout: the memory card manager's card (`+0x434`) and selected
/// device (`+0x428`), the screen's state word (`+0x214`) and the slot name text (`+0x230`).
mod sr {
    pub const CARD: u32 = 0x434;
    pub const DEVICE: u32 = 0x428;
    pub const STATE: u32 = 0x214;
    pub const SLOT_NAME: u32 = 0x230;
    pub const STATE_READY: u64 = 3;
    /// The screen's slots: `v42` (is the card screen active), `v43` (refresh) and `v35(state)`.
    pub const SCREEN_ACTIVE: u32 = 0x150;
    pub const SCREEN_REFRESH: u32 = 0x158;
    pub const SCREEN_SET_STATE: u32 = 0x118;
    /// The card's slots.
    pub const CARD_PRESENT: u32 = 0x1a8;
    pub const CARD_STATUS_TEXT: u32 = 0x200;
    pub const CARD_SLOT_NAME: u32 = 0x70;
    pub const CARD_V67: u32 = 0x218;
    pub const CARD_V66: u32 = 0x210;
    pub const CARD_V55: u32 = 0x1b8;
    pub const CARD_V54: u32 = 0x1b0;
    /// The text buffers: the device line is 0x320 units.
    pub const TEXT_BYTES: u32 = 0x640;
    /// Keys, the slot name format and the arrows in `.rodata`.
    pub const KEY_INFO_TITLE: u32 = 0x0047_0130;
    pub const KEY_DEVICE: u32 = 0x0047_00f0;
    pub const KEY_EMPTY: u32 = 0x0047_0158;
    pub const SLOT_FORMAT: u32 = 0x0047_0148;
    pub const ARROW_LEFT: u32 = 0x0047_0168;
    pub const ARROW_RIGHT: u32 = 0x0047_0178;
}

/// A call of a memory card slot (the card is read from the manager each time).
fn sr_card_call(c: &mut Cpu, manager: u64, slot: u32, args: &[u64]) -> R<u64> {
    let card = rd(c, manager, sr::CARD);
    vcall(c, card, 0, slot, args)
}

/// The card error text (`MCManager_GetCardErrorText`) of the selected device as an owned text:
/// the movie crate's core. A card that answers nothing left the old buffer as it was (undefined);
/// the text is empty then.
fn sr_card_error_text(c: &mut Cpu, manager: u64, device: u64) -> R<Vec<u16>> {
    let text =
        ssx3_game_movie::movieplayer::get_card_error_text_value(c, manager as u32, device as u32)?;
    Ok(text.unwrap_or_default())
}

/// The refresh of the active card screen: the device text on both text objects, the slot name,
/// the slot widget's enabled and static flags and the two arrows.
fn save_records_refresh(c: &mut Cpu, this: u64, manager: u64) -> R<()> {
    wcall(c, this, sr::SCREEN_REFRESH, &[])?;
    let device = rd(c, manager, sr::DEVICE);
    let text = sr_card_error_text(c, manager, device)?;
    // The device text is lent: to the wrapped-text setter, to the card's own text slot (a virtual
    // slot: a real boundary that may rewrite the buffer) and to the plain setter after it.
    with_wide(c, &text, sr::TEXT_BYTES, |c, buffer| {
        let hash = hash_of(c, sr::KEY_INFO_TITLE)?;
        let screen = rd(c, this, SCREEN);
        let title = call(c, FIND_OBJECT, &[screen, hash])?;
        call(c, UI_TEXT_SET_WRAPPED, &[title, sx(buffer)])?;
        let hash = hash_of(c, sr::KEY_DEVICE)?;
        let screen = rd(c, this, SCREEN);
        let info = call(c, FIND_OBJECT, &[screen, hash])?;
        sr_card_call(c, manager, sr::CARD_STATUS_TEXT, &[sx(buffer)])?;
        call(c, UI_TEXT_SET_WIDE, &[info, sx(buffer)])?;
        wcall_if(c, info, WIDGET_SET_VISIBLE, &[0])?;
        Ok(())
    })?;
    // The "empty" string's lookup (its answer is not used).
    reward_locale_text(c, sr::KEY_EMPTY)?;
    let slot_name = ascii_name_hash(c)?;
    let screen = rd(c, this, SCREEN);
    let slot = call(c, FIND_OBJECT, &[screen, slot_name])?;
    let name_text = addi(this, sr::SLOT_NAME as i32);
    sr_card_call(c, manager, sr::CARD_SLOT_NAME, &[0, name_text])?;
    call(c, UI_TEXT_SET_WIDE, &[slot, name_text])?;
    if sr_card_call(c, manager, sr::CARD_V67, &[0])? == 0
        && sr_card_call(c, manager, sr::CARD_V66, &[0])? == 0
        && sr_card_call(c, manager, sr::CARD_V55, &[])? != 0
    {
        wcall_if(c, slot, WIDGET_SET_ENABLED, &[0])?;
        wcall_if(c, slot, WIDGET_SET_STATIC, &[0])?;
    } else {
        let device = rd(c, manager, sr::DEVICE);
        if sr_card_call(c, manager, sr::CARD_V54, &[device])? == 0 {
            wcall_if(c, slot, WIDGET_SET_ENABLED, &[1])?;
            wcall_if(c, slot, WIDGET_SET_STATIC, &[1])?;
        } else if sr_card_call(c, manager, sr::CARD_V66, &[0])? != 0 {
            wcall_if(c, slot, WIDGET_SET_STATIC, &[1])?;
            wcall_if(c, slot, WIDGET_SET_ENABLED, &[1])?;
        } else {
            wcall_if(c, slot, WIDGET_SET_STATIC, &[0])?;
            wcall_if(c, slot, WIDGET_SET_ENABLED, &[0])?;
        }
    }
    for (key, back) in [(sr::ARROW_LEFT, 1u64), (sr::ARROW_RIGHT, 0)] {
        let device = rd(c, manager, sr::DEVICE);
        let step = call(c, MC_STEP_SLOT_DIR, &[this, manager, device, back])?;
        let hash = hash_of(c, key)?;
        let screen = rd(c, this, SCREEN);
        let arrow = call(c, FIND_OBJECT, &[screen, hash])?;
        wcall_if(c, arrow, WIDGET_SET_VISIBLE, &[u64::from(step != u64::MAX)])?;
    }
    Ok(())
}

/// `StrHash(sprintf("%dmemory card", 1))`: the slot widget's name, formatted and hashed in Rust
/// (the old body built it in a private stack buffer).
fn ascii_name_hash(c: &mut Cpu) -> R<u64> {
    let name = sprintf_guest_format(c, sr::SLOT_FORMAT, &[PrintfArg::Int(1)]);
    Ok(sx(str_hash_bytes(&name)))
}

/// `OVScreenSaveRecords_v26(this)` (0x1feca0, `displayStatus`): refreshes the memory card status
/// of the Save Records screen. While the card screen is active (slot `v42`): no card in the slot
/// shows the "no cards" state, a card puts the screen in state 3. Then, while it is active: the
/// device text on the two text objects, the slot name, the slot widget's flags and the arrows
/// (see [`save_records_refresh`]). A screen not in state 3 finally disables its first slot
/// widget (`"1memory card"`).
pub fn save_records_v26(c: &mut Cpu, this: u64) -> R<()> {
    let app = gpw(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    if wcall(c, this, sr::SCREEN_ACTIVE, &[])? != 0 {
        let card = rd(c, manager, sr::CARD);
        if vcall(c, card, 0, sr::CARD_PRESENT, &[])? == 0 {
            call(c, MC_ON_NO_CARDS, &[])?;
        } else if rd(c, this, sr::STATE) != sr::STATE_READY {
            wcall(c, this, sr::SCREEN_SET_STATE, &[sr::STATE_READY])?;
        }
    }
    if wcall(c, this, sr::SCREEN_ACTIVE, &[])? != 0 {
        save_records_refresh(c, this, manager)?;
    }
    if rd(c, this, sr::STATE) != sr::STATE_READY {
        let hash = ascii_name_hash(c)?;
        let screen = rd(c, this, SCREEN);
        let slot = call(c, FIND_OBJECT, &[screen, hash])?;
        wcall_if(c, slot, WIDGET_SET_ENABLED, &[0])?;
        wcall_if(c, slot, WIDGET_SET_STATIC, &[1])?;
    }
    Ok(())
}
pub fn save_records_v26_a(c: &mut Cpu) {
    adapt(c, save_records_v26_a_entry)
}

fn save_records_v26_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    save_records_v26(c, this)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// Candidates.

/// The typed entries (the orchestrator registers them in the override table).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_c0e8, options_hud_ctor_a, "cFEStateOptionsHUD_ctor"),
    (0x0018_c128, options_hud_init_a, "cFEStateOptionsHUD_Init"),
    (
        0x0018_c198,
        options_hud_on_activate_a,
        "cFEStateOptionsHUD_OnActivate",
    ),
    (
        0x0018_c1b8,
        options_hud_on_child_event_a,
        "cFEStateOptionsHUD_OnChildEvent",
    ),
    (
        0x0018_c270,
        options_hud_on_widget_notify_a,
        "cFEStateOptionsHUD_OnWidgetNotify",
    ),
    (
        0x0018_c2a0,
        options_hud_on_widget_action_a,
        "cFEStateOptionsHUD_OnWidgetAction",
    ),
    (
        0x0018_c478,
        options_hud_refresh_selection_a,
        "cFEStateOptionsHUD_RefreshSelection",
    ),
    (0x0019_8db8, char_equip_ctor_a, "cFEStateCharEquip_ctor"),
    (0x0019_9148, char_equip_dtor_a, "cFEStateCharEquip_dtor"),
    (0x0019_9240, char_equip_init_a, "cFEStateCharEquip_Init"),
    (
        0x0019_9350,
        char_equip_shutdown_a,
        "cFEStateCharEquip_Shutdown",
    ),
    (
        0x0019_93a0,
        char_equip_on_activate_a,
        "cFEStateCharEquip_OnActivate",
    ),
    (
        0x0019_9420,
        char_equip_on_deactivate_a,
        "cFEStateCharEquip_OnDeactivate",
    ),
    (
        0x0019_9870,
        char_equip_on_child_event_a,
        "cFEStateCharEquip_OnChildEvent",
    ),
    (0x0019_9938, char_equip_update_a, "cFEStateCharEquip_Update"),
    (
        0x0019_9a38,
        char_equip_handle_input_a,
        "cFEStateCharEquip_HandleInput",
    ),
    (
        0x0019_9c28,
        char_equip_on_widget_action_a,
        "cFEStateCharEquip_OnWidgetAction",
    ),
    (
        0x0019_9f20,
        char_equip_on_widget_notify_a,
        "cFEStateCharEquip_OnWidgetNotify",
    ),
    (
        0x0019_a1e0,
        char_equip_poll_preview_loaded_a,
        "cFEStateCharEquip_PollPreviewLoaded",
    ),
    (
        0x0019_a238,
        char_equip_show_equip_mode_a,
        "cFEStateCharEquip_ShowEquipMode",
    ),
    (
        0x0019_a308,
        char_equip_show_buy_mode_a,
        "cFEStateCharEquip_ShowBuyMode",
    ),
    (
        0x0019_a3d0,
        char_equip_toggle_buy_equip_a,
        "cFEStateCharEquip_ToggleBuyEquip",
    ),
    (
        0x0019_a498,
        char_equip_release_preview_a,
        "cFEStateCharEquip_ReleasePreview",
    ),
    (
        0x0019_a4e8,
        char_equip_request_preview_a,
        "cFEStateCharEquip_RequestPreview",
    ),
    (
        0x0019_a638,
        char_equip_update_preview_a,
        "cFEStateCharEquip_UpdatePreview",
    ),
    (
        0x0019_a758,
        char_equip_release_preview_bolt_textures_a,
        "cFEStateCharEquip_ReleasePreviewBoltTextures",
    ),
    (
        0x0019_a9b8,
        char_equip_refresh_item_info_a,
        "cFEStateCharEquip_RefreshItemInfo",
    ),
    (
        0x0019_aa08,
        char_equip_refresh_equip_info_a,
        "cFEStateCharEquip_RefreshEquipInfo",
    ),
    (
        0x0019_ab78,
        char_equip_refresh_buy_info_a,
        "cFEStateCharEquip_RefreshBuyInfo",
    ),
    (
        0x0019_aca0,
        char_equip_refresh_rider_bolts_a,
        "cFEStateCharEquip_RefreshRiderBolts",
    ),
    (
        0x0019_b458,
        char_equip_remove_list_item_a,
        "cFEStateCharEquip_RemoveListItem",
    ),
    (
        0x0019_b518,
        char_equip_fill_equip_rows_a,
        "cFEStateCharEquip_FillEquipRows",
    ),
    (
        0x0019_b598,
        char_equip_fill_buy_rows_a,
        "cFEStateCharEquip_FillBuyRows",
    ),
    (
        0x0019_b618,
        char_equip_refresh_item_list_a,
        "cFEStateCharEquip_RefreshItemList",
    ),
    (
        0x0019_ba60,
        char_equip_set_buy_row_a,
        "cFEStateCharEquip_SetBuyRow",
    ),
    (
        0x0019_bba0,
        char_equip_update_money_text_a,
        "cFEStateCharEquip_UpdateMoneyText",
    ),
    (
        0x0019_bbe0,
        char_equip_set_category_title_a,
        "cFEStateCharEquip_SetCategoryTitle",
    ),
    (
        0x0019_bc90,
        char_equip_update_stat_bar_a,
        "cFEStateCharEquip_UpdateStatBar",
    ),
    (
        0x0019_bd48,
        char_equip_update_stat_preview_bar_a,
        "cFEStateCharEquip_UpdateStatPreviewBar",
    ),
    (
        0x0019_be80,
        char_equip_buy_selected_item_a,
        "cFEStateCharEquip_BuySelectedItem",
    ),
    (
        0x0019_bee8,
        char_equip_equip_selected_item_a,
        "cFEStateCharEquip_EquipSelectedItem",
    ),
    (
        0x0019_c7e8,
        char_equip_open_buy_popup_a,
        "cFEStateCharEquip_OpenBuyPopup",
    ),
    (
        0x001d_12c8,
        trading_cards_ctor_a,
        "cFEStateRewardGalleryTradingCards_ctor",
    ),
    (
        0x001d_1330,
        trading_cards_get_icon_path_a,
        "cFEStateRewardGalleryTradingCards_GetIconPath",
    ),
    (
        0x001d_1390,
        trading_cards_init_buttons_a,
        "cFEStateRewardGalleryTradingCards_InitButtons",
    ),
    (
        0x001d_1428,
        trading_cards_clear_item_flags_a,
        "cFEStateRewardGalleryTradingCards_ClearItemFlags",
    ),
    (0x001d_2380, video_player_dtor_a, "cFEStateVideoPlayer_dtor"),
    (0x001d_23e0, video_player_init_a, "cFEStateVideoPlayer_Init"),
    (
        0x001d_2430,
        video_player_shutdown_a,
        "cFEStateVideoPlayer_Shutdown",
    ),
    (
        0x001d_2468,
        video_player_render_a,
        "cFEStateVideoPlayer_Render",
    ),
    (
        0x001d_24a8,
        video_player_update_a,
        "cFEStateVideoPlayer_Update",
    ),
    (
        0x001d_2518,
        video_player_handle_input_a,
        "cFEStateVideoPlayer_HandleInput",
    ),
    (
        0x001d_25e8,
        video_player_start_playback_a,
        "cFEStateVideoPlayer_StartPlayback",
    ),
    (
        0x001d_2638,
        video_player_finish_a,
        "cFEStateVideoPlayer_Finish",
    ),
    (
        0x001d_9d48,
        net_help_popup_ctor_a,
        "cFEStateNetHelpPopup_ctor",
    ),
    (
        0x001d_e018,
        options_hud_ctor_2_a,
        "cFEStateOptionsHUD_ctor_2",
    ),
    (0x001d_e050, options_hud_dtor_a, "cFEStateOptionsHUD_dtor"),
    (
        0x001d_e078,
        options_hud_on_deactivate_a,
        "cFEStateOptionsHUD_OnDeactivate",
    ),
    (
        0x001f_d0d8,
        mf_pre_on_activate_a,
        "OVScreenMultiFreestylePre_OnActivate",
    ),
    (
        0x001f_d118,
        mf_pre_on_deactivate_a,
        "OVScreenMultiFreestylePre_OnDeactivate",
    ),
    (
        0x001f_d150,
        mf_pre_update_a,
        "OVScreenMultiFreestylePre_Update",
    ),
    (0x001f_e968, save_records_ctor_a, "OVScreenSaveRecords_ctor"),
    (
        0x001f_ec40,
        save_records_shutdown_a,
        "OVScreenSaveRecords_Shutdown",
    ),
    (0x001f_ec60, save_records_v33_a, "OVScreenSaveRecords_v33"),
    (0x001f_f170, save_records_v37_a, "OVScreenSaveRecords_v37"),
    (0x001f_f278, save_records_v38_a, "OVScreenSaveRecords_v38"),
    (0x001f_f310, save_records_v39_a, "OVScreenSaveRecords_v39"),
    (0x001f_f590, reward_list_init_a, "OVScreenRewardList_Init"),
    (
        0x001d_1340,
        trading_cards_get_icon_id_a,
        "cFEStateRewardGalleryTradingCards_v26",
    ),
    (0x001f_eca0, save_records_v26_a, "OVScreenSaveRecords_v26"),
    (
        0x001f_f7b8,
        reward_list_get_entry_text_a,
        "OVScreenRewardList_GetEntryText",
    ),
    (
        0x001f_fd08,
        reward_list_show_page_a,
        "OVScreenRewardList_ShowPage",
    ),
    (
        0x001f_ff78,
        reward_list_transition_in_a,
        "OVScreenRewardList_TransitionIn",
    ),
    (0x001f_c878, mf_pre_init_a, "OVScreenMultiFreestylePre_Init"),
    (
        0x001f_f6d0,
        reward_list_on_activate_a,
        "OVScreenRewardList_OnActivate",
    ),
    (
        0x001f_f700,
        reward_list_on_widget_action_a,
        "OVScreenRewardList_OnWidgetAction",
    ),
    (0x0022_1f10, mf_pre_dtor_a, "OVScreenMultiFreestylePre_dtor"),
    (0x0022_1f38, mf_pre_ctor_a, "OVScreenMultiFreestylePre_ctor"),
    (0x0022_2098, save_records_dtor_a, "OVScreenSaveRecords_dtor"),
    (
        0x0022_20c0,
        save_records_ctor_2_a,
        "OVScreenSaveRecords_ctor_2",
    ),
    (0x0022_21f0, reward_list_dtor_a, "OVScreenRewardList_dtor"),
    (0x0022_2218, reward_list_ctor_a, "OVScreenRewardList_ctor"),
    (
        0x0019_a098,
        char_equip_get_preview_texture_a,
        "cFEStateCharEquip_GetPreviewTexture",
    ),
    (
        0x0019_afd0,
        char_equip_category_has_flagged_item_a,
        "cFEStateCharEquip_CategoryHasFlaggedItem",
    ),
    (
        0x0019_b098,
        char_equip_category_all_flagged_a,
        "cFEStateCharEquip_CategoryAllFlagged",
    ),
    (
        0x0019_b180,
        char_equip_build_item_list_a,
        "cFEStateCharEquip_BuildItemList",
    ),
    (
        0x0019_b7e0,
        char_equip_set_equip_row_a,
        "cFEStateCharEquip_SetEquipRow",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x0018_c0e8, options_hud_ctor_a, "cFEStateOptionsHUD_ctor"),
    (0x0018_c128, options_hud_init_a, "cFEStateOptionsHUD_Init"),
    (
        0x0018_c198,
        options_hud_on_activate_a,
        "cFEStateOptionsHUD_OnActivate",
    ),
    (
        0x0018_c1b8,
        options_hud_on_child_event_a,
        "cFEStateOptionsHUD_OnChildEvent",
    ),
    (
        0x0018_c270,
        options_hud_on_widget_notify_a,
        "cFEStateOptionsHUD_OnWidgetNotify",
    ),
    (
        0x0018_c2a0,
        options_hud_on_widget_action_a,
        "cFEStateOptionsHUD_OnWidgetAction",
    ),
    (
        0x0018_c478,
        options_hud_refresh_selection_a,
        "cFEStateOptionsHUD_RefreshSelection",
    ),
    (
        0x001d_e018,
        options_hud_ctor_2_a,
        "cFEStateOptionsHUD_ctor_2",
    ),
    (0x001d_e050, options_hud_dtor_a, "cFEStateOptionsHUD_dtor"),
    (
        0x001d_e078,
        options_hud_on_deactivate_a,
        "cFEStateOptionsHUD_OnDeactivate",
    ),
    (0x0019_8db8, char_equip_ctor_a, "cFEStateCharEquip_ctor"),
    (0x0019_9148, char_equip_dtor_a, "cFEStateCharEquip_dtor"),
    (0x0019_9240, char_equip_init_a, "cFEStateCharEquip_Init"),
    (
        0x0019_9350,
        char_equip_shutdown_a,
        "cFEStateCharEquip_Shutdown",
    ),
    (
        0x0019_93a0,
        char_equip_on_activate_a,
        "cFEStateCharEquip_OnActivate",
    ),
    (
        0x0019_9420,
        char_equip_on_deactivate_a,
        "cFEStateCharEquip_OnDeactivate",
    ),
    (
        0x0019_9870,
        char_equip_on_child_event_a,
        "cFEStateCharEquip_OnChildEvent",
    ),
    (0x0019_9938, char_equip_update_a, "cFEStateCharEquip_Update"),
    (
        0x0019_9a38,
        char_equip_handle_input_a,
        "cFEStateCharEquip_HandleInput",
    ),
    (
        0x0019_9c28,
        char_equip_on_widget_action_a,
        "cFEStateCharEquip_OnWidgetAction",
    ),
    (
        0x0019_9f20,
        char_equip_on_widget_notify_a,
        "cFEStateCharEquip_OnWidgetNotify",
    ),
    (
        0x0019_a1e0,
        char_equip_poll_preview_loaded_a,
        "cFEStateCharEquip_PollPreviewLoaded",
    ),
    (
        0x0019_a238,
        char_equip_show_equip_mode_a,
        "cFEStateCharEquip_ShowEquipMode",
    ),
    (
        0x0019_a308,
        char_equip_show_buy_mode_a,
        "cFEStateCharEquip_ShowBuyMode",
    ),
    (
        0x0019_a3d0,
        char_equip_toggle_buy_equip_a,
        "cFEStateCharEquip_ToggleBuyEquip",
    ),
    (
        0x0019_a498,
        char_equip_release_preview_a,
        "cFEStateCharEquip_ReleasePreview",
    ),
    (
        0x0019_a4e8,
        char_equip_request_preview_a,
        "cFEStateCharEquip_RequestPreview",
    ),
    (
        0x0019_a638,
        char_equip_update_preview_a,
        "cFEStateCharEquip_UpdatePreview",
    ),
    (
        0x0019_a758,
        char_equip_release_preview_bolt_textures_a,
        "cFEStateCharEquip_ReleasePreviewBoltTextures",
    ),
    (
        0x0019_a9b8,
        char_equip_refresh_item_info_a,
        "cFEStateCharEquip_RefreshItemInfo",
    ),
    (
        0x0019_aca0,
        char_equip_refresh_rider_bolts_a,
        "cFEStateCharEquip_RefreshRiderBolts",
    ),
    (
        0x0019_bba0,
        char_equip_update_money_text_a,
        "cFEStateCharEquip_UpdateMoneyText",
    ),
    (
        0x0019_bbe0,
        char_equip_set_category_title_a,
        "cFEStateCharEquip_SetCategoryTitle",
    ),
    (
        0x0019_bc90,
        char_equip_update_stat_bar_a,
        "cFEStateCharEquip_UpdateStatBar",
    ),
    (
        0x0019_be80,
        char_equip_buy_selected_item_a,
        "cFEStateCharEquip_BuySelectedItem",
    ),
    (
        0x0019_c7e8,
        char_equip_open_buy_popup_a,
        "cFEStateCharEquip_OpenBuyPopup",
    ),
    (
        0x0019_b518,
        char_equip_fill_equip_rows_a,
        "cFEStateCharEquip_FillEquipRows",
    ),
    (
        0x0019_b598,
        char_equip_fill_buy_rows_a,
        "cFEStateCharEquip_FillBuyRows",
    ),
    (
        0x0019_b458,
        char_equip_remove_list_item_a,
        "cFEStateCharEquip_RemoveListItem",
    ),
    (
        0x0019_bd48,
        char_equip_update_stat_preview_bar_a,
        "cFEStateCharEquip_UpdateStatPreviewBar",
    ),
    (
        0x001d_12c8,
        trading_cards_ctor_a,
        "cFEStateRewardGalleryTradingCards_ctor",
    ),
    (
        0x001d_1330,
        trading_cards_get_icon_path_a,
        "cFEStateRewardGalleryTradingCards_GetIconPath",
    ),
    (
        0x001d_1390,
        trading_cards_init_buttons_a,
        "cFEStateRewardGalleryTradingCards_InitButtons",
    ),
    (
        0x001d_1428,
        trading_cards_clear_item_flags_a,
        "cFEStateRewardGalleryTradingCards_ClearItemFlags",
    ),
    (0x001d_2380, video_player_dtor_a, "cFEStateVideoPlayer_dtor"),
    (0x001d_23e0, video_player_init_a, "cFEStateVideoPlayer_Init"),
    (
        0x001d_2430,
        video_player_shutdown_a,
        "cFEStateVideoPlayer_Shutdown",
    ),
    (
        0x001d_2468,
        video_player_render_a,
        "cFEStateVideoPlayer_Render",
    ),
    (
        0x001d_24a8,
        video_player_update_a,
        "cFEStateVideoPlayer_Update",
    ),
    (
        0x001d_2518,
        video_player_handle_input_a,
        "cFEStateVideoPlayer_HandleInput",
    ),
    (
        0x001d_25e8,
        video_player_start_playback_a,
        "cFEStateVideoPlayer_StartPlayback",
    ),
    (
        0x001d_2638,
        video_player_finish_a,
        "cFEStateVideoPlayer_Finish",
    ),
    (
        0x001d_9d48,
        net_help_popup_ctor_a,
        "cFEStateNetHelpPopup_ctor",
    ),
    (
        0x001f_d0d8,
        mf_pre_on_activate_a,
        "OVScreenMultiFreestylePre_OnActivate",
    ),
    (
        0x001f_d118,
        mf_pre_on_deactivate_a,
        "OVScreenMultiFreestylePre_OnDeactivate",
    ),
    (
        0x001f_d150,
        mf_pre_update_a,
        "OVScreenMultiFreestylePre_Update",
    ),
    (0x001f_e968, save_records_ctor_a, "OVScreenSaveRecords_ctor"),
    (
        0x001f_ec40,
        save_records_shutdown_a,
        "OVScreenSaveRecords_Shutdown",
    ),
    (0x001f_ec60, save_records_v33_a, "OVScreenSaveRecords_v33"),
    (0x001f_f278, save_records_v38_a, "OVScreenSaveRecords_v38"),
    (0x001f_f310, save_records_v39_a, "OVScreenSaveRecords_v39"),
    (0x001f_f170, save_records_v37_a, "OVScreenSaveRecords_v37"),
    (
        0x001f_f6d0,
        reward_list_on_activate_a,
        "OVScreenRewardList_OnActivate",
    ),
    (
        0x001f_f700,
        reward_list_on_widget_action_a,
        "OVScreenRewardList_OnWidgetAction",
    ),
    (0x0022_1f10, mf_pre_dtor_a, "OVScreenMultiFreestylePre_dtor"),
    (0x0022_1f38, mf_pre_ctor_a, "OVScreenMultiFreestylePre_ctor"),
    (0x0022_2098, save_records_dtor_a, "OVScreenSaveRecords_dtor"),
    (
        0x0022_20c0,
        save_records_ctor_2_a,
        "OVScreenSaveRecords_ctor_2",
    ),
    (0x0022_21f0, reward_list_dtor_a, "OVScreenRewardList_dtor"),
    (0x0022_2218, reward_list_ctor_a, "OVScreenRewardList_ctor"),
    (
        0x0019_bee8,
        char_equip_equip_selected_item_a,
        "cFEStateCharEquip_EquipSelectedItem",
    ),
    (
        0x0019_b618,
        char_equip_refresh_item_list_a,
        "cFEStateCharEquip_RefreshItemList",
    ),
    (
        0x0019_aa08,
        char_equip_refresh_equip_info_a,
        "cFEStateCharEquip_RefreshEquipInfo",
    ),
    (
        0x0019_ab78,
        char_equip_refresh_buy_info_a,
        "cFEStateCharEquip_RefreshBuyInfo",
    ),
    (0x001f_f590, reward_list_init_a, "OVScreenRewardList_Init"),
    (
        0x001d_1340,
        trading_cards_get_icon_id_a,
        "cFEStateRewardGalleryTradingCards_v26",
    ),
    (0x001f_eca0, save_records_v26_a, "OVScreenSaveRecords_v26"),
    (
        0x001f_f7b8,
        reward_list_get_entry_text_a,
        "OVScreenRewardList_GetEntryText",
    ),
    (
        0x001f_fd08,
        reward_list_show_page_a,
        "OVScreenRewardList_ShowPage",
    ),
    (
        0x001f_ff78,
        reward_list_transition_in_a,
        "OVScreenRewardList_TransitionIn",
    ),
    (0x001f_c878, mf_pre_init_a, "OVScreenMultiFreestylePre_Init"),
    (
        0x0019_ba60,
        char_equip_set_buy_row_a,
        "cFEStateCharEquip_SetBuyRow",
    ),
    (
        0x0019_a098,
        char_equip_get_preview_texture_a,
        "cFEStateCharEquip_GetPreviewTexture",
    ),
    (
        0x0019_afd0,
        char_equip_category_has_flagged_item_a,
        "cFEStateCharEquip_CategoryHasFlaggedItem",
    ),
    (
        0x0019_b098,
        char_equip_category_all_flagged_a,
        "cFEStateCharEquip_CategoryAllFlagged",
    ),
    (
        0x0019_b180,
        char_equip_build_item_list_a,
        "cFEStateCharEquip_BuildItemList",
    ),
    (
        0x0019_b7e0,
        char_equip_set_equip_row_a,
        "cFEStateCharEquip_SetEquipRow",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1};
    use ssx3_game_base::profile_bolts::adopt_profile_bolts_map;

    // This module's private data range, gate word and magic (assignments.json, writer 5).
    const DATA: u32 = 0x0150_0000;
    const GATE: u32 = 0x0150_f000;
    const MAGIC: u32 = 0x4e31_3705;
    /// The state object (biased random contents) and the objects its fields point to.
    const THIS: u32 = DATA;
    const APP_OBJ: u32 = DATA + 0x1000;
    const REAL_FE: u32 = DATA + 0x1100;
    const ENGINE_OBJ: u32 = DATA + 0x1200;
    const CUSTOM_OBJ: u32 = DATA + 0x1300;
    const SCREEN_OBJ: u32 = DATA + 0x1400;
    const IFACE_OBJ: u32 = DATA + 0x1500;
    const INPUT_OBJ: u32 = DATA + 0x1600;
    const ANSWERS: u32 = DATA + 0x1800;
    const COUNT: u32 = DATA + 0x1f00;
    const UNWIND_AT: u32 = DATA + 0x1f04;
    const SEED: u32 = DATA + 0x1f08;
    const RESULT: u32 = DATA + 0x1f10;
    /// The bolt tests' flag (the old side folds the walk, the package names and the profile copy)
    /// and the walk's nesting guard.
    const FOLD: u32 = DATA + 0x1f14;
    const FOLD_IN: u32 = DATA + 0x1f18;
    /// The n47 text tests' gate word, the hash of the text `FindTextureByName` was asked for and
    /// the rolling digest of the texts handed to the two text setters.
    const FIX: u32 = DATA + 0x1f1c;
    const SEEN: u32 = DATA + 0x1f20;
    const SEEN_TEXT: u32 = DATA + 0x1f24;
    /// The n47 g2 text tests' extra gate word (the name, event-name and number answers, the digest
    /// of the ASCII texts handed to `SetString`), the ASCII names the track/rider getters answer
    /// with and the wide event-name texts.
    const TEXT2: u32 = DATA + 0x1f28;
    const NAMES: u32 = DATA + 0xc000;
    const EVENT_TEXTS: u32 = DATA + 0xc400;
    /// The reward list output buffer, the memory card manager, its card (and the card's vtable,
    /// which reaches slot 0x21c), the string table and the fixture texts.
    const OUT: u32 = DATA + 0xa000;
    const MP_OBJ: u32 = DATA + 0xa800;
    const CARD_OBJ: u32 = DATA + 0xad00;
    const CARD_VT: u32 = DATA + 0xae00;
    const LOCALE_OBJ: u32 = DATA + 0xb100;
    const LOCALE_VT: u32 = DATA + 0xb140;
    const NEW_OBJ: u32 = DATA + 0xb180;
    const TEXTS: u32 = DATA + 0xb200;
    const MONEY_TEXT: u32 = DATA + 0xb600;
    const TYPE_TEXT: u32 = DATA + 0xb680;
    const ICON_RECORDS: u32 = DATA + 0xb800;
    const ICON_NAMES: u32 = DATA + 0xb900;
    /// The string table's lookup slot target (a fake address no `GVT` entry uses).
    const LOOKUP: u32 = fakes::FAKE + 0x2000;
    const BOLT_DB: u32 = DATA + 0x6000;
    const BOLT_ENTRIES: u32 = DATA + 0x6400;
    const BOLT_PROFILE: u32 = DATA + 0x7000;
    const BOLT_TABLE: u32 = DATA + 0x7800;
    const BOLT_PACKAGE: u32 = DATA + 0x7c00;
    const BOLT_NAME: u32 = DATA + 0x7e00;
    const PREVIEW_OBJ: u32 = DATA + 0x2000;
    const WIDGETS: u32 = DATA + 0x3000;
    /// The generic vtable: every 8-byte entry is `{ i16 delta; i16; u32 fake target }`.
    const GVT: u32 = DATA + 0x4000;
    const GVT_BYTES: u32 = 0x200;
    const OWNER_OBJ: u32 = DATA + 0x8000;
    const ARENA: u32 = DATA + 0x10000;
    const GAME_GP: u32 = crate::difftest::GAME_GP;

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
        match rng.next_u32() % 12 {
            0 => THIS,
            1 => APP_OBJ,
            2 => REAL_FE,
            3 => ENGINE_OBJ,
            4 => SCREEN_OBJ,
            5 => IFACE_OBJ,
            6 => INPUT_OBJ,
            7 => PREVIEW_OBJ,
            8 => OWNER_OBJ,
            9 => ARENA + 0x100 * (rng.next_u32() % 16),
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

    /// A private stack buffer the typed side folds into native Rust: the old body's `StrHash` of it
    /// is internal, so the fake neither counts nor logs it and the map drops the entry the
    /// generated function's own profiling hook recorded.
    fn on_stack(address: u32) -> bool {
        address >= difftest::SP - 0x4000 && address < difftest::SP
    }

    /// The test's `map`: every call is compared as it is, except the `StrHash` calls on the old
    /// body's private stack buffers (the typed side hashes those natively).
    fn keep(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == STR_HASH && on_stack(call[1] as u32) {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    /// Runs `body` for real and unrecorded (the typed side does this work in Rust): the gate
    /// steps every fake aside while it runs, so every callee inside is real code.
    fn fold_real(c: &mut Cpu, body: fn(&mut Cpu)) {
        c.bus.write32(GATE, 0);
        fakes::fold(c, body);
        c.bus.write32(GATE, MAGIC);
    }

    /// The ports the fakes chained onto (what [`fakes::hook`] found in each slot): the real
    /// producers the fakes run, on the old side as on the typed one (a replay has no generated
    /// code). They run with the gate as it is: under [`fold_real`] every callee is a port too.
    macro_rules! ports {
        ($(($port:ident, $fake:ident)),* $(,)?) => {
            $(
                fn $port(c: &mut Cpu) {
                    fakes::fall_back_from(c, $fake);
                }
            )*
        };
    }

    ports!(
        (port_00416ce0, fake_00416ce0),
        (port_00417828, fake_00417828),
        (port_002c2540, fake_002c2540),
        (port_004166f4, fake_004166f4),
        (port_002c2508, fake_002c2508),
        (port_002c26d0, fake_002c26d0),
        (port_002c2718, fake_002c2718),
        (port_002c27c0, fake_002c27c0),
        (port_001ff7b8, fake_001ff7b8),
        (port_0014d7e8, fake_0014d7e8),
        (port_003b3d00, fake_003b3d00),
        (port_004165a8, fake_004165a8),
        (port_003e6574, fake_003e6574),
    );

    /// The map of the n47 text tests: as [`keep`], and the entries of the old body's real
    /// producers that run with their callees' calls recorded (`GetEntryText`,
    /// `GetCardErrorText`) and the zeroing of its private counters are not compared (the typed
    /// side asks the same callees itself).
    fn keep_text(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x0041_6210 if on_stack(call[1] as u32) => fakes::Map::Drop(0),
            0x001f_f7b8 | 0x0024_1710 => fakes::Map::Drop(0),
            _ => keep(c, call),
        }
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
    fake_slots!(
        (
            fake_00144bf0,
            s01,
            OVERRIDE_00144BF0,
            f_00144bf0__generated,
            0x0014_4bf0
        ),
        (
            fake_00146d98,
            s01,
            OVERRIDE_00146D98,
            f_00146d98__generated,
            0x0014_6d98
        ),
        (
            fake_00146e98,
            s01,
            OVERRIDE_00146E98,
            f_00146e98__generated,
            0x0014_6e98
        ),
        (
            fake_00146f88,
            s01,
            OVERRIDE_00146F88,
            f_00146f88__generated,
            0x0014_6f88
        ),
        (
            fake_00147488,
            s01,
            OVERRIDE_00147488,
            f_00147488__generated,
            0x0014_7488
        ),
        (
            fake_0014a080,
            s01,
            OVERRIDE_0014A080,
            f_0014a080__generated,
            0x0014_a080
        ),
        (
            fake_0014a130,
            s01,
            OVERRIDE_0014A130,
            f_0014a130__generated,
            0x0014_a130
        ),
        (
            fake_0014acb0,
            s01,
            OVERRIDE_0014ACB0,
            f_0014acb0__generated,
            0x0014_acb0
        ),
        (
            fake_0014ad28,
            s01,
            OVERRIDE_0014AD28,
            f_0014ad28__generated,
            0x0014_ad28
        ),
        (
            fake_0014aea8,
            s01,
            OVERRIDE_0014AEA8,
            f_0014aea8__generated,
            0x0014_aea8
        ),
        (
            fake_0014afb0,
            s01,
            OVERRIDE_0014AFB0,
            f_0014afb0__generated,
            0x0014_afb0
        ),
        (
            fake_0014b478,
            s01,
            OVERRIDE_0014B478,
            f_0014b478__generated,
            0x0014_b478
        ),
        (
            fake_0014b560,
            s01,
            OVERRIDE_0014B560,
            f_0014b560__generated,
            0x0014_b560
        ),
        (
            fake_0014b700,
            s01,
            OVERRIDE_0014B700,
            f_0014b700__generated,
            0x0014_b700
        ),
        (
            fake_0014bdb8,
            s01,
            OVERRIDE_0014BDB8,
            f_0014bdb8__generated,
            0x0014_bdb8
        ),
        (
            fake_0014d448,
            s01,
            OVERRIDE_0014D448,
            f_0014d448__generated,
            0x0014_d448
        ),
        (
            fake_0014d7e8,
            s01,
            OVERRIDE_0014D7E8,
            f_0014d7e8__generated,
            0x0014_d7e8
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
            fake_0014f600,
            s01,
            OVERRIDE_0014F600,
            f_0014f600__generated,
            0x0014_f600
        ),
        (
            fake_00150928,
            s01,
            OVERRIDE_00150928,
            f_00150928__generated,
            0x0015_0928
        ),
        (
            fake_00155130,
            s01,
            OVERRIDE_00155130,
            f_00155130__generated,
            0x0015_5130
        ),
        (
            fake_001572d0,
            s01,
            OVERRIDE_001572D0,
            f_001572d0__generated,
            0x0015_72d0
        ),
        (
            fake_00158e30,
            s01,
            OVERRIDE_00158E30,
            f_00158e30__generated,
            0x0015_8e30
        ),
        (
            fake_00158f20,
            s01,
            OVERRIDE_00158F20,
            f_00158f20__generated,
            0x0015_8f20
        ),
        (
            fake_0015a478,
            s01,
            OVERRIDE_0015A478,
            f_0015a478__generated,
            0x0015_a478
        ),
        (
            fake_0015a5f0,
            s01,
            OVERRIDE_0015A5F0,
            f_0015a5f0__generated,
            0x0015_a5f0
        ),
        (
            fake_0015a6f0,
            s01,
            OVERRIDE_0015A6F0,
            f_0015a6f0__generated,
            0x0015_a6f0
        ),
        (
            fake_0015a750,
            s01,
            OVERRIDE_0015A750,
            f_0015a750__generated,
            0x0015_a750
        ),
        (
            fake_0015a768,
            s01,
            OVERRIDE_0015A768,
            f_0015a768__generated,
            0x0015_a768
        ),
        (
            fake_0015af40,
            s01,
            OVERRIDE_0015AF40,
            f_0015af40__generated,
            0x0015_af40
        ),
        (
            fake_0015e050,
            s01,
            OVERRIDE_0015E050,
            f_0015e050__generated,
            0x0015_e050
        ),
        (
            fake_00186518,
            s02,
            OVERRIDE_00186518,
            f_00186518__generated,
            0x0018_6518
        ),
        (
            fake_0018c478,
            s02,
            OVERRIDE_0018C478,
            f_0018c478__generated,
            0x0018_c478
        ),
        (
            fake_00198af0,
            s03,
            OVERRIDE_00198AF0,
            f_00198af0__generated,
            0x0019_8af0
        ),
        (
            fake_0019a098,
            s03,
            OVERRIDE_0019A098,
            f_0019a098__generated,
            0x0019_a098
        ),
        (
            fake_0019a238,
            s03,
            OVERRIDE_0019A238,
            f_0019a238__generated,
            0x0019_a238
        ),
        (
            fake_0019a308,
            s03,
            OVERRIDE_0019A308,
            f_0019a308__generated,
            0x0019_a308
        ),
        (
            fake_0019a3d0,
            s03,
            OVERRIDE_0019A3D0,
            f_0019a3d0__generated,
            0x0019_a3d0
        ),
        (
            fake_0019a498,
            s03,
            OVERRIDE_0019A498,
            f_0019a498__generated,
            0x0019_a498
        ),
        (
            fake_0019a4e8,
            s03,
            OVERRIDE_0019A4E8,
            f_0019a4e8__generated,
            0x0019_a4e8
        ),
        (
            fake_0019a638,
            s03,
            OVERRIDE_0019A638,
            f_0019a638__generated,
            0x0019_a638
        ),
        (
            fake_0019a798,
            s03,
            OVERRIDE_0019A798,
            f_0019a798__generated,
            0x0019_a798
        ),
        (
            fake_0019a9b8,
            s03,
            OVERRIDE_0019A9B8,
            f_0019a9b8__generated,
            0x0019_a9b8
        ),
        (
            fake_0019aa08,
            s03,
            OVERRIDE_0019AA08,
            f_0019aa08__generated,
            0x0019_aa08
        ),
        (
            fake_0019ab78,
            s03,
            OVERRIDE_0019AB78,
            f_0019ab78__generated,
            0x0019_ab78
        ),
        (
            fake_0019aca0,
            s03,
            OVERRIDE_0019ACA0,
            f_0019aca0__generated,
            0x0019_aca0
        ),
        (
            fake_0019afd0,
            s03,
            OVERRIDE_0019AFD0,
            f_0019afd0__generated,
            0x0019_afd0
        ),
        (
            fake_0019b098,
            s03,
            OVERRIDE_0019B098,
            f_0019b098__generated,
            0x0019_b098
        ),
        (
            fake_0019b180,
            s03,
            OVERRIDE_0019B180,
            f_0019b180__generated,
            0x0019_b180
        ),
        (
            fake_0019b458,
            s03,
            OVERRIDE_0019B458,
            f_0019b458__generated,
            0x0019_b458
        ),
        (
            fake_0019b518,
            s03,
            OVERRIDE_0019B518,
            f_0019b518__generated,
            0x0019_b518
        ),
        (
            fake_0019b598,
            s03,
            OVERRIDE_0019B598,
            f_0019b598__generated,
            0x0019_b598
        ),
        (
            fake_0019b618,
            s03,
            OVERRIDE_0019B618,
            f_0019b618__generated,
            0x0019_b618
        ),
        (
            fake_0019b7e0,
            s03,
            OVERRIDE_0019B7E0,
            f_0019b7e0__generated,
            0x0019_b7e0
        ),
        (
            fake_0019ba60,
            s03,
            OVERRIDE_0019BA60,
            f_0019ba60__generated,
            0x0019_ba60
        ),
        (
            fake_0019bba0,
            s03,
            OVERRIDE_0019BBA0,
            f_0019bba0__generated,
            0x0019_bba0
        ),
        (
            fake_0019bbe0,
            s03,
            OVERRIDE_0019BBE0,
            f_0019bbe0__generated,
            0x0019_bbe0
        ),
        (
            fake_0019bc90,
            s03,
            OVERRIDE_0019BC90,
            f_0019bc90__generated,
            0x0019_bc90
        ),
        (
            fake_0019bd48,
            s03,
            OVERRIDE_0019BD48,
            f_0019bd48__generated,
            0x0019_bd48
        ),
        (
            fake_0019be80,
            s03,
            OVERRIDE_0019BE80,
            f_0019be80__generated,
            0x0019_be80
        ),
        (
            fake_0019bee8,
            s03,
            OVERRIDE_0019BEE8,
            f_0019bee8__generated,
            0x0019_bee8
        ),
        (
            fake_0019bfe8,
            s03,
            OVERRIDE_0019BFE8,
            f_0019bfe8__generated,
            0x0019_bfe8
        ),
        (
            fake_0019c7e8,
            s03,
            OVERRIDE_0019C7E8,
            f_0019c7e8__generated,
            0x0019_c7e8
        ),
        (
            fake_0019da10,
            s03,
            OVERRIDE_0019DA10,
            f_0019da10__generated,
            0x0019_da10
        ),
        (
            fake_0019dc20,
            s03,
            OVERRIDE_0019DC20,
            f_0019dc20__generated,
            0x0019_dc20
        ),
        (
            fake_0019e238,
            s03,
            OVERRIDE_0019E238,
            f_0019e238__generated,
            0x0019_e238
        ),
        (
            fake_0019e2b0,
            s03,
            OVERRIDE_0019E2B0,
            f_0019e2b0__generated,
            0x0019_e2b0
        ),
        (
            fake_0019e538,
            s03,
            OVERRIDE_0019E538,
            f_0019e538__generated,
            0x0019_e538
        ),
        (
            fake_0019f3e8,
            s03,
            OVERRIDE_0019F3E8,
            f_0019f3e8__generated,
            0x0019_f3e8
        ),
        (
            fake_0019f548,
            s03,
            OVERRIDE_0019F548,
            f_0019f548__generated,
            0x0019_f548
        ),
        (
            fake_0019fa78,
            s03,
            OVERRIDE_0019FA78,
            f_0019fa78__generated,
            0x0019_fa78
        ),
        (
            fake_0019fbe0,
            s03,
            OVERRIDE_0019FBE0,
            f_0019fbe0__generated,
            0x0019_fbe0
        ),
        (
            fake_001a0508,
            s03,
            OVERRIDE_001A0508,
            f_001a0508__generated,
            0x001a_0508
        ),
        (
            fake_001a0548,
            s03,
            OVERRIDE_001A0548,
            f_001a0548__generated,
            0x001a_0548
        ),
        (
            fake_001a1cd0,
            s03,
            OVERRIDE_001A1CD0,
            f_001a1cd0__generated,
            0x001a_1cd0
        ),
        (
            fake_001cab10,
            s04,
            OVERRIDE_001CAB10,
            f_001cab10__generated,
            0x001c_ab10
        ),
        (
            fake_001caba8,
            s04,
            OVERRIDE_001CABA8,
            f_001caba8__generated,
            0x001c_aba8
        ),
        (
            fake_001ceea0,
            s04,
            OVERRIDE_001CEEA0,
            f_001ceea0__generated,
            0x001c_eea0
        ),
        (
            fake_001cfdd0,
            s04,
            OVERRIDE_001CFDD0,
            f_001cfdd0__generated,
            0x001c_fdd0
        ),
        (
            fake_001d25e8,
            s04,
            OVERRIDE_001D25E8,
            f_001d25e8__generated,
            0x001d_25e8
        ),
        (
            fake_001d2638,
            s04,
            OVERRIDE_001D2638,
            f_001d2638__generated,
            0x001d_2638
        ),
        (
            fake_001d5330,
            s04,
            OVERRIDE_001D5330,
            f_001d5330__generated,
            0x001d_5330
        ),
        (
            fake_001d53b0,
            s04,
            OVERRIDE_001D53B0,
            f_001d53b0__generated,
            0x001d_53b0
        ),
        (
            fake_001d5428,
            s04,
            OVERRIDE_001D5428,
            f_001d5428__generated,
            0x001d_5428
        ),
        (
            fake_001d58b8,
            s04,
            OVERRIDE_001D58B8,
            f_001d58b8__generated,
            0x001d_58b8
        ),
        (
            fake_001d8240,
            s04,
            OVERRIDE_001D8240,
            f_001d8240__generated,
            0x001d_8240
        ),
        (
            fake_001d97e0,
            s04,
            OVERRIDE_001D97E0,
            f_001d97e0__generated,
            0x001d_97e0
        ),
        (
            fake_001da4a8,
            s04,
            OVERRIDE_001DA4A8,
            f_001da4a8__generated,
            0x001d_a4a8
        ),
        (
            fake_001fd190,
            s04,
            OVERRIDE_001FD190,
            f_001fd190__generated,
            0x001f_d190
        ),
        (
            fake_001ff7b8,
            s05,
            OVERRIDE_001FF7B8,
            f_001ff7b8__generated,
            0x001f_f7b8
        ),
        (
            fake_001ffd08,
            s05,
            OVERRIDE_001FFD08,
            f_001ffd08__generated,
            0x001f_fd08
        ),
        (
            fake_0020a1a8,
            s05,
            OVERRIDE_0020A1A8,
            f_0020a1a8__generated,
            0x0020_a1a8
        ),
        (
            fake_0020a380,
            s05,
            OVERRIDE_0020A380,
            f_0020a380__generated,
            0x0020_a380
        ),
        (
            fake_0020e900,
            s05,
            OVERRIDE_0020E900,
            f_0020e900__generated,
            0x0020_e900
        ),
        (
            fake_00227f80,
            s05,
            OVERRIDE_00227F80,
            f_00227f80__generated,
            0x0022_7f80
        ),
        (
            fake_0023cae8,
            s06,
            OVERRIDE_0023CAE8,
            f_0023cae8__generated,
            0x0023_cae8
        ),
        (
            fake_0023d570,
            s06,
            OVERRIDE_0023D570,
            f_0023d570__generated,
            0x0023_d570
        ),
        (
            fake_00241710,
            s06,
            OVERRIDE_00241710,
            f_00241710__generated,
            0x0024_1710
        ),
        (
            fake_002533c8,
            s06,
            OVERRIDE_002533C8,
            f_002533c8__generated,
            0x0025_33c8
        ),
        (
            fake_00253418,
            s06,
            OVERRIDE_00253418,
            f_00253418__generated,
            0x0025_3418
        ),
        (
            fake_002534a8,
            s06,
            OVERRIDE_002534A8,
            f_002534a8__generated,
            0x0025_34a8
        ),
        (
            fake_00253860,
            s06,
            OVERRIDE_00253860,
            f_00253860__generated,
            0x0025_3860
        ),
        (
            fake_00253890,
            s06,
            OVERRIDE_00253890,
            f_00253890__generated,
            0x0025_3890
        ),
        (
            fake_00253938,
            s06,
            OVERRIDE_00253938,
            f_00253938__generated,
            0x0025_3938
        ),
        (
            fake_002872a8,
            s07,
            OVERRIDE_002872A8,
            f_002872a8__generated,
            0x0028_72a8
        ),
        (
            fake_0028b180,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            0x0028_b180
        ),
        (
            fake_0028f140,
            s07,
            OVERRIDE_0028F140,
            f_0028f140__generated,
            0x0028_f140
        ),
        (
            fake_00294f78,
            s08,
            OVERRIDE_00294F78,
            f_00294f78__generated,
            0x0029_4f78
        ),
        (
            fake_002b3a70,
            s08,
            OVERRIDE_002B3A70,
            f_002b3a70__generated,
            0x002b_3a70
        ),
        (
            fake_002b3a98,
            s08,
            OVERRIDE_002B3A98,
            f_002b3a98__generated,
            0x002b_3a98
        ),
        (
            fake_002c2508,
            s08,
            OVERRIDE_002C2508,
            f_002c2508__generated,
            0x002c_2508
        ),
        (
            fake_002c2540,
            s08,
            OVERRIDE_002C2540,
            f_002c2540__generated,
            0x002c_2540
        ),
        (
            fake_002c26d0,
            s08,
            OVERRIDE_002C26D0,
            f_002c26d0__generated,
            0x002c_26d0
        ),
        (
            fake_002c2718,
            s08,
            OVERRIDE_002C2718,
            f_002c2718__generated,
            0x002c_2718
        ),
        (
            fake_002c27c0,
            s08,
            OVERRIDE_002C27C0,
            f_002c27c0__generated,
            0x002c_27c0
        ),
        (
            fake_00311a50,
            s10,
            OVERRIDE_00311A50,
            f_00311a50__generated,
            0x0031_1a50
        ),
        (
            fake_003128e8,
            s10,
            OVERRIDE_003128E8,
            f_003128e8__generated,
            0x0031_28e8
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
            fake_0031be50,
            s10,
            OVERRIDE_0031BE50,
            f_0031be50__generated,
            0x0031_be50
        ),
        (
            fake_00397840,
            s13,
            OVERRIDE_00397840,
            f_00397840__generated,
            0x0039_7840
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
            fake_0039b760,
            s13,
            OVERRIDE_0039B760,
            f_0039b760__generated,
            0x0039_b760
        ),
        (
            fake_0039b960,
            s13,
            OVERRIDE_0039B960,
            f_0039b960__generated,
            0x0039_b960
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
            fake_0039e4a0,
            s13,
            OVERRIDE_0039E4A0,
            f_0039e4a0__generated,
            0x0039_e4a0
        ),
        (
            fake_0039e4c0,
            s13,
            OVERRIDE_0039E4C0,
            f_0039e4c0__generated,
            0x0039_e4c0
        ),
        (
            fake_0039e510,
            s13,
            OVERRIDE_0039E510,
            f_0039e510__generated,
            0x0039_e510
        ),
        (
            fake_0039e6b8,
            s13,
            OVERRIDE_0039E6B8,
            f_0039e6b8__generated,
            0x0039_e6b8
        ),
        (
            fake_0039e8b8,
            s13,
            OVERRIDE_0039E8B8,
            f_0039e8b8__generated,
            0x0039_e8b8
        ),
        (
            fake_0039e948,
            s13,
            OVERRIDE_0039E948,
            f_0039e948__generated,
            0x0039_e948
        ),
        (
            fake_0039f190,
            s13,
            OVERRIDE_0039F190,
            f_0039f190__generated,
            0x0039_f190
        ),
        (
            fake_0039f290,
            s13,
            OVERRIDE_0039F290,
            f_0039f290__generated,
            0x0039_f290
        ),
        (
            fake_0039f400,
            s13,
            OVERRIDE_0039F400,
            f_0039f400__generated,
            0x0039_f400
        ),
        (
            fake_0039f718,
            s13,
            OVERRIDE_0039F718,
            f_0039f718__generated,
            0x0039_f718
        ),
        (
            fake_003a0c28,
            s13,
            OVERRIDE_003A0C28,
            f_003a0c28__generated,
            0x003a_0c28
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
            fake_003a0e90,
            s13,
            OVERRIDE_003A0E90,
            f_003a0e90__generated,
            0x003a_0e90
        ),
        (
            fake_003a1000,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            0x003a_1000
        ),
        (
            fake_003b3d00,
            s13,
            OVERRIDE_003B3D00,
            f_003b3d00__generated,
            0x003b_3d00
        ),
        (
            fake_003e6448,
            s14,
            OVERRIDE_003E6448,
            f_003e6448__generated,
            0x003e_6448
        ),
        (
            fake_003e6574,
            s14,
            OVERRIDE_003E6574,
            f_003e6574__generated,
            0x003e_6574
        ),
        (
            fake_00416210,
            s15,
            OVERRIDE_00416210,
            f_00416210__generated,
            0x0041_6210
        ),
        (
            fake_004165a8,
            s15,
            OVERRIDE_004165A8,
            f_004165a8__generated,
            0x0041_65a8
        ),
        (
            fake_004166f4,
            s15,
            OVERRIDE_004166F4,
            f_004166f4__generated,
            0x0041_66f4
        ),
        (
            fake_00416ce0,
            s15,
            OVERRIDE_00416CE0,
            f_00416ce0__generated,
            0x0041_6ce0
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
        (
            fake_00418ef8,
            s15,
            OVERRIDE_00418EF8,
            f_00418ef8__generated,
            0x0041_8ef8
        ),
        (
            fake_0041acc0,
            s15,
            OVERRIDE_0041ACC0,
            f_0041acc0__generated,
            0x0041_acc0
        ),
    );

    /// The floats the fake float getters answer with (PS2-valid: no NaN or infinity).
    const FLOATS: [u32; 8] = [
        0x0000_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x42c8_0000,
        0x3f00_0000,
        0xc2c8_0000,
        0x43b4_0000,
        0x4120_0000,
    ];

    /// The hash of the locale key `kT_OVRCMNVs` (the second player's line).
    fn vs_key_hash() -> u32 {
        crate::ui_boundaries::str_hash_bytes(b"kT_OVRCMNVs")
    }

    fn fake_miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        if target == STR_HASH && on_stack(a0 as u32) {
            let hash = crate::ui_boundaries::str_hash(c, a0 as u32);
            c.g[V0][0] = sx(hash);
            c.pc = c.g[RA][0] as u32;
            return;
        }
        // The n47 text tests: the old bodies' private text work runs real code, folded (the typed
        // side does it in Rust); the texts handed to the setters and to `FindTextureByName` are
        // digested into RAM so the two sides' texts are compared; the old `GetEntryText` and
        // `GetCardErrorText` run real code with their callees' calls recorded.
        if c.bus.read32(FIX) != 0 {
            let private = on_stack(a0 as u32);
            let a1 = c.g[A1][0] as u32;
            match target {
                0x0041_6ce0 if private => return fold_real(c, port_00416ce0),
                0x0041_7828 if private => return fold_real(c, port_00417828),
                0x0041_6210 if private => {
                    // A real `memset` of the private buffer (the old body's zeroed counters):
                    // later calls must not see the stale words of an earlier call's frame.
                    let fill = c.g[A1][0] as u8;
                    for i in 0..c.g[A2][0] as u32 {
                        c.bus.write8((a0 as u32).wrapping_add(i), fill);
                    }
                    c.g[V0][0] = a0;
                    c.pc = c.g[RA][0] as u32;
                    return;
                }
                // The g2 text tests: the private `UStr_FromAscii_2` and `strcpy` buffers, and the
                // digest of the ASCII text handed to `SetString`.
                0x002c_2540 if private && c.bus.read32(TEXT2) != 0 => {
                    return fold_real(c, port_002c2540);
                }
                0x0041_66f4 if private && c.bus.read32(TEXT2) != 0 => {
                    return fold_real(c, port_004166f4);
                }
                0x003a_0c50 if c.bus.read32(TEXT2) != 0 => {
                    let mut digest = 0u32;
                    for i in 0..0x400u32 {
                        let byte = c.lbu(a1.wrapping_add(i)) as u32;
                        if byte == 0 {
                            break;
                        }
                        digest = digest.rotate_left(7) ^ byte;
                    }
                    let seen = c.bus.read32(SEEN_TEXT);
                    c.bus
                        .write32(SEEN_TEXT, seen.rotate_left(5) ^ digest ^ target ^ 0x5a5a);
                }
                0x002c_2508 => return fold_real(c, port_002c2508),
                0x002c_26d0 => return fold_real(c, port_002c26d0),
                0x002c_2718 => return fold_real(c, port_002c2718),
                0x002c_27c0 => return fold_real(c, port_002c27c0),
                0x001f_f7b8 => return port_001ff7b8(c),
                // `GetCardErrorText` asks the owned core the typed side asks (the same card
                // calls, the first one with `a2 = 0`), and writes the text where the old body
                // gave its buffer; the generated entry the trace recorded is dropped by the map.
                0x0024_1710 => {
                    let ra = c.g[RA][0] as u32;
                    let destination = c.g[A2][0] as u32;
                    let text =
                        ssx3_game_movie::movieplayer::get_card_error_text_value(c, a0 as u32, a1);
                    match text {
                        Ok(Some(units)) => {
                            for (index, unit) in units.iter().chain([&0u16]).enumerate() {
                                c.sh(destination.wrapping_add(2 * index as u32), *unit as u64);
                            }
                        }
                        Ok(None) => {}
                        // An unwound callee: `pc` is already the unwinding address.
                        Err(_) => return,
                    }
                    c.pc = ra;
                    return;
                }
                0x001c_fdd0 => {
                    let hash = crate::ui_boundaries::str_hash(c, a1);
                    c.bus.write32(SEEN, hash);
                }
                0x003a_0e90 | 0x003a_0d00 => {
                    let mut digest = 0u32;
                    for i in 0..0x400u32 {
                        let unit = c.lhu(a1.wrapping_add(2 * i)) as u32;
                        if unit == 0 {
                            break;
                        }
                        digest = digest.rotate_left(7) ^ unit;
                    }
                    let seen = c.bus.read32(SEEN_TEXT);
                    c.bus
                        .write32(SEEN_TEXT, seen.rotate_left(5) ^ digest ^ target);
                }
                _ => {}
            }
        }
        // The bolt tests own the database walk, the package names and the profile copy: the old
        // side runs the real producers unrecorded (the walk's recursion runs real code too).
        if c.bus.read32(FOLD) != 0 {
            match target {
                0x0014_d7e8 => {
                    if c.bus.read32(FOLD_IN) != 0 {
                        return port_0014d7e8(c);
                    }
                    c.bus.write32(FOLD_IN, 1);
                    fakes::fold(c, port_0014d7e8);
                    c.bus.write32(FOLD_IN, 0);
                    return;
                }
                0x003b_3d00 => return fakes::fold(c, port_003b3d00),
                // The name compare on `GetEntryName`'s private stack buffer: the typed side
                // compares natively, so the real `strcmp` runs uncounted and unrecorded.
                0x0041_65a8 if on_stack(a0 as u32) || on_stack(c.g[A1][0] as u32) => {
                    return fakes::fold(c, port_004165a8);
                }
                0x003e_6574 => return fakes::fold(c, port_003e6574),
                _ => {}
            }
        }
        let arg1 = c.g[A1][0];
        let n = c.bus.read32(COUNT);
        let fix = c.bus.read32(FIX) != 0;
        assert!(n < if fix { 20_000 } else { 128 }, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        let seed = c.bus.read32(SEED);
        let hash = if target == STR_HASH {
            sx(crate::ui_boundaries::str_hash(c, a0 as u32))
        } else {
            0
        };
        fakes::fake_call(c, target);
        let mut answer = if n < 128 {
            c.bus.read64(ANSWERS + 8 * n)
        } else {
            fakes::mix(n as u64)
        };
        match target {
            STR_HASH => answer = hash,
            // The n47 text tests: small deterministic answers (the walks end), the fixture
            // objects and texts.
            0x0014_bdb8 if fix => answer = BOLT_DB as u64,
            0x0014_d448 if fix => answer = (((seed + n) % 5) as i64 - 1) as u64,
            0x0015_8f20 if fix => answer = NEW_OBJ as u64,
            0x0015_a6f0 if fix => answer = ((seed + n) % 3) as u64,
            0x0015_a750 if fix => answer = [0, 0, 1, 2, 3, 0, 11][((seed + n) % 7) as usize],
            0x0015_a5f0 if fix => answer = ((seed + n) % 3 != 0) as u64,
            0x0015_af40 if fix => answer = TYPE_TEXT as u64,
            FORMAT_MONEY if fix => answer = MONEY_TEXT as u64,
            0x0022_7f80 if fix => answer = MP_OBJ as u64,
            // The g2 text tests: the "vs" key answers its `%S` format, the name getters ASCII names,
            // the event-name getter a wide text, the number getter small and large values.
            LOOKUP if fix && c.bus.read32(TEXT2) != 0 && arg1 as u32 == vs_key_hash() => {
                answer = (TEXTS + 0x300) as u64
            }
            0x0014_4bf0 | 0x0014_ee58 | 0x0014_6f88 | 0x0020_a1a8
                if fix && c.bus.read32(TEXT2) != 0 =>
            {
                answer = (NAMES + 0x40 * ((seed + n) % 4)) as u64
            }
            0x001f_d190 if fix && c.bus.read32(TEXT2) != 0 => {
                answer = (EVENT_TEXTS + 0x80 * ((seed + n) % 3)) as u64
            }
            0x0015_5130 if fix && c.bus.read32(TEXT2) != 0 => {
                answer = [0, 5, 1234, u64::MAX, 0x1_0000_0007, 99_999][((seed + n) % 6) as usize]
            }
            LOOKUP if fix => answer = (TEXTS + 0x100 * ((seed + n) % 3)) as u64,
            BE_GET_INSTANCE => answer = APP_OBJ as u64,
            BE_GET_INTERFACE => answer = IFACE_OBJ as u64,
            FIND_OBJECT | 0x0039_8380 => {
                answer = if answer & 3 == 0 && !fix {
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
            0x0014_bdb8 if c.bus.read32(FOLD) != 0 => answer = BOLT_DB as u64,
            0x0014_ad28 if c.bus.read32(FOLD) != 0 => answer = BOLT_PROFILE as u64,
            0x0019_e2b0 if c.bus.read32(FOLD) != 0 => {
                answer = if answer & 3 == 0 {
                    0
                } else {
                    BOLT_PACKAGE as u64
                }
            }
            0x001a_0548 => answer = PREVIEW_OBJ as u64,
            0x0039_7840 => answer = SCREEN_OBJ as u64,
            // The card count bounds the InitButtons loop: negative, zero and small counts.
            COUNT_CARDS => answer = [u64::MAX, 0, 1, 3, 20, 7][((seed + n) % 6) as usize],
            GET_LAST_HUB => answer = 0x10 + ((seed + n) % 8) as u64,
            _ => {}
        }
        c.g[V0][0] = answer;
        c.f[0] = FLOATS[(difftest::fakes::mix((n as u64) << 8 ^ target as u64) % 8) as usize];
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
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

    /// The machine every test starts from: the objects the bodies reach, biased random contents,
    /// the generic vtable behind every object that has one, the callee answers and the argument
    /// lanes (the first a wide state pointer).
    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> difftest::Rng {
        let mut rng = fakes::machine(c, seed, 0x4e31_3705_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        if entry == 0x001f_c878 {
            // The fake selects its "vs %S" answer by hashing this key.
            for (at, text) in [
                (MFI_LOCALE_PLAYER2, "kT_OVRCMNVs"),
                (MFI_FORMAT_DEFAULT, "%s - %s"),
                (MFI_FORMAT_6, "%s - Run"),
                (MFI_FORMAT_NUMBER, "%d"),
            ] {
                difftest::put_c_str(c, at, text);
            }
        }
        if entry == 0x0018_c478 {
            difftest::put_c_str(c, 0x004a_1398, "Menu");
            difftest::put_c_str(c, 0x004a_14f8, "1");
        }
        if entry == 0x0019_9a38 {
            difftest::put_words(c, 0x0049_d748, &[(-0.1f32).to_bits(); 2]);
        }
        install_fakes();
        c.hooks.miss = fake_miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus
            .write32(UNWIND_AT, if seed < 12 { u32::MAX } else { seed % 6 });
        for (base, bytes) in [
            (THIS, 0x1000),
            (APP_OBJ, 0x100),
            (REAL_FE, 0x100),
            (ENGINE_OBJ, 0x100),
            (CUSTOM_OBJ, 0x100),
            (SCREEN_OBJ, 0x100),
            (IFACE_OBJ, 0x100),
            (INPUT_OBJ, 0x100),
            (PREVIEW_OBJ, 0x1000),
            (WIDGETS, 0x1000),
            (OWNER_OBJ, 0x1200),
            (ARENA, 0x1000),
        ] {
            fill_words(c, &mut rng, base, bytes);
        }
        fill_vtable(c, &mut rng, GVT);
        // The object graph.
        c.bus.write32(GAME_GP.wrapping_sub(0x848), APP_OBJ);
        c.bus.write32(GAME_GP.wrapping_sub(0x854), OWNER_OBJ);
        c.bus.write32(OWNER_OBJ + 0x10d8, GVT);
        c.bus.write32(
            APP_OBJ + 0x7c,
            [REAL_FE, REAL_FE, 0, REAL_FE][seed as usize % 4],
        );
        c.bus.write32(ENGINE_OBJ, CUSTOM_OBJ);
        c.bus.write32(CUSTOM_OBJ + 4, GVT);
        c.bus.write32(THIS + VTABLE, GVT);
        c.bus.write32(THIS + ENGINE, ENGINE_OBJ);
        c.bus.write32(THIS + SCREEN, SCREEN_OBJ);
        c.bus.write32(IFACE_OBJ + 0x0c, GVT);
        c.bus.write32(IFACE_OBJ + VTABLE, GVT);
        c.bus.write32(INPUT_OBJ + VTABLE, GVT);
        for k in 0..16 {
            c.bus.write32(widget(k) + VTABLE, GVT);
        }
        // The callee answers: zero, one, pointers, wide and negative words.
        for n in 0..128u32 {
            let value: u64 = match rng.next_u32() % 9 {
                0 | 1 => 0,
                2 => 1,
                3 | 4 => wide(widget(rng.next_u32()), rng.next_u32()),
                5 => u64::MAX,
                6 => 0x1_0000_0000 | rng.next_u32() as u64,
                7 => (rng.next_u32() % 16) as u64,
                _ => rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        // Argument lanes: whole registers, the first a (wide) state pointer.
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(widget(rng.next_u32()), rng.next_u32());
        c.g[A2][0] = random.rotate_left(17);
        c.g[A3][0] = random.rotate_left(33);
        c.g[T0][0] = random.rotate_left(5);
        c.g[T1][0] = random.rotate_left(9);
        c.f[12] = rng.next_u32();
        c.f[13] = rng.next_u32();
        rng
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr) => {
            boundary_test!($name, $entry, $old, $new, $seeds, |_c, _seed, _rng| {});
        };
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $tweak:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                let tweak: fn(&mut Cpu, u32, &mut difftest::Rng) = $tweak;
                fakes::boundary_mapped(
                    new,
                    $seeds,
                    &|c, seed| {
                        let mut rng = setup(c, seed, $entry);
                        tweak(c, seed, &mut rng);
                    },
                    keep,
                    &[],
                );
            }
        };
    }

    // -----------------------------------------------------------------------------------------
    // cFEStateOptionsHUD. Branch coverage: the wrappers have no branches (argument lanes, the
    // callee answers and, from seed 12 on, an unwound first..sixth call vary); the widget
    // handlers draw the event/action from the lists below, the reset button's id from its real
    // hash or a random word, the widget's name from the hashes of "1", "2", "3" or a random
    // word, the options word's layout bits from every value, a missing widget/group/item, and
    // callee answers that are zero or not.

    const ACTIONS: [u64; 12] = [
        0,
        1,
        2,
        2,
        2,
        3,
        6,
        7,
        8,
        0x1_0000_0002,
        0xffff_ffff_ffff_fffe,
        6,
    ];

    boundary_test!(
        options_hud_ctor_boundary,
        0x0018_c0e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_hud_ctor_a,
        24
    );
    boundary_test!(
        options_hud_init_boundary,
        0x0018_c128,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_hud_init_a,
        64
    );
    boundary_test!(
        options_hud_on_activate_boundary,
        0x0018_c198,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_hud_on_activate_a,
        24
    );
    boundary_test!(
        options_hud_on_child_event_boundary,
        0x0018_c1b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_hud_on_child_event_a,
        120,
        |c, seed, rng| {
            difftest::put_c_str(c, STR_RESET_BUTTON, "111resetopts");
            c.g[A2][0] =
                [0x15, 0x16, 0x16, 0x16, 0x17, 0, 0x1_0000_0016, u64::MAX][seed as usize % 8];
            let child = widget(seed / 3);
            c.g[A1][0] = wide(child, seed);
            let id = if seed % 3 != 0 {
                str_hash_bytes(b"111resetopts")
            } else {
                rng.next_u32()
            };
            c.bus.write32(child + WIDGET_ID, id);
        }
    );
    boundary_test!(
        options_hud_on_widget_notify_boundary,
        0x0018_c270,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_hud_on_widget_notify_a,
        24,
        |c, seed, _rng| {
            c.g[A2][0] =
                [6, 9, 7, 0x1_0000_0006, 0x1_0000_0009, 0x100, u64::MAX, 0][seed as usize % 8];
        }
    );
    boundary_test!(
        options_hud_on_widget_action_boundary,
        0x0018_c2a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_hud_on_widget_action_a,
        160,
        |c, seed, rng| {
            difftest::put_c_str(c, STR_BUTTON_1, "1");
            difftest::put_c_str(c, STR_BUTTON_2, "2");
            difftest::put_c_str(c, STR_BUTTON_3, "3");
            c.g[A2][0] = ACTIONS[seed as usize % 12];
            let button = widget(seed / 5);
            c.g[A1][0] = if seed % 7 == 0 { 0 } else { wide(button, seed) };
            let name = match seed % 5 {
                0 => str_hash_bytes(b"1"),
                1 => str_hash_bytes(b"2"),
                2 => str_hash_bytes(b"3"),
                _ => rng.next_u32(),
            };
            c.bus.write32(button + WIDGET_NAME_HASH, name);
            c.bus.write32(OPTIONS_WORD, rng.next_u32());
        }
    );
    boundary_test!(
        options_hud_refresh_selection_boundary,
        0x0018_c478,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_hud_refresh_selection_a,
        160,
        |c, seed, rng| {
            c.bus.write32(
                OPTIONS_WORD,
                (seed % 4) << 30 | rng.next_u32() & 0x3fff_ffff,
            );
        }
    );
    boundary_test!(
        options_hud_ctor_2_boundary,
        0x001d_e018,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_hud_ctor_2_a,
        24
    );
    boundary_test!(
        options_hud_dtor_boundary,
        0x001d_e050,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_hud_dtor_a,
        24
    );
    boundary_test!(
        options_hud_on_deactivate_boundary,
        0x001d_e078,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_hud_on_deactivate_a,
        8
    );

    // -----------------------------------------------------------------------------------------
    // cFEStateCharEquip, part one. Branch coverage: user bytes (also with a nonzero upper
    // half), both store flags and the switch flag (t0), every last hub (0x10..0x17), the
    // preview/file words negative and not, the rider preview ready and not ready, the equip
    // mode 0/1/2, the camera state 0/1/2/4, the three input axes pressed or not with float
    // answers that wrap and clamp, and unwinds at every call from seed 12.

    /// `[-1, 0, 5, pointer]` by seed.
    fn signed_pick(seed: u32) -> u32 {
        [u32::MAX, 0, 5, widget(seed)][(seed as usize) % 4]
    }

    boundary_test!(
        char_equip_ctor_boundary,
        0x0019_8db8,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_ctor_a,
        200,
        |c, seed, rng| {
            c.g[A2][0] = [0, 1, 0x7f, 0x80, 0xff, 0x1_0000_0002, 3, 0xffff_ff01][seed as usize % 8];
            c.g[A3][0] = [0, 1, 0, 5, 0x1_0000_0000, u64::MAX, 0, 1][(seed / 3) as usize % 8];
            c.g[T0][0] = [0, 0, 1, 0x1_0000_0000, 7, 0, 1, u64::MAX][(seed / 5) as usize % 8];
            c.bus.write32(GAME_GP.wrapping_sub(0x1f20), rng.next_u32());
        }
    );
    boundary_test!(
        char_equip_dtor_boundary,
        0x0019_9148,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_dtor_a,
        160,
        |c, seed, _rng| {
            for (n, field) in [
                ce::BOLT_FILE,
                ce::ICON_TEXTURE,
                ce::PREVIEW_TEXTURE,
                ce::OLD_PREVIEW_TEXTURE,
            ]
            .into_iter()
            .enumerate()
            {
                c.bus
                    .write32(THIS + field, signed_pick(seed / (1 + n as u32) + n as u32));
            }
        }
    );
    boundary_test!(
        char_equip_init_boundary,
        0x0019_9240,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_init_a,
        200,
        |c, seed, rng| {
            c.bus
                .write32(PREVIEW_OBJ, [0, 5, 9, 10, u32::MAX, 3][seed as usize % 6]);
            c.bus
                .write32(PREVIEW_OBJ + 0xcb8, [1, 1, 0, 9][(seed / 6) as usize % 4]);
            c.bus
                .write32(PREVIEW_OBJ + 0xcb4, [1, 0, 3, 1][(seed / 24) as usize % 4]);
            c.bus.write32(
                PREVIEW_OBJ + 0x0c,
                [widget(seed), 0][(seed / 7) as usize % 2],
            );
            c.bus.write32(THIS + ce::USER_NUM, rng.next_u32());
        }
    );
    boundary_test!(
        char_equip_shutdown_boundary,
        0x0019_9350,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_shutdown_a,
        48
    );
    boundary_test!(
        char_equip_on_activate_boundary,
        0x0019_93a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_on_activate_a,
        64,
        |c, seed, _rng| {
            c.bus.write32(
                THIS + ce::EQUIP_MODE,
                [0, 1, 2, u32::MAX][seed as usize % 4],
            );
        }
    );
    boundary_test!(
        char_equip_on_deactivate_boundary,
        0x0019_9420,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_on_deactivate_a,
        48
    );
    boundary_test!(
        char_equip_on_child_event_boundary,
        0x0019_9870,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_on_child_event_a,
        240,
        |c, seed, rng| {
            c.g[A2][0] = [0x15, 0x16, 0x16, 0x16, 0x17, 0x1_0000_0015, 0, 0x16][seed as usize % 8];
            let child = widget(seed / 3);
            c.g[A1][0] = wide(child, seed);
            c.bus
                .write32(child + 0x0c, [7, 7, 7, 2, 0][(seed / 8) as usize % 5]);
            c.bus
                .write32(child + 0x6c, [0, 1, 0x1234][(seed / 40) as usize % 3]);
            c.bus.write32(THIS + ce::FLAGS, rng.next_u32());
            c.bus.write32(THIS + 0x5c, widget(seed / 11));
        }
    );
    boundary_test!(
        char_equip_update_boundary,
        0x0019_9938,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_update_a,
        240,
        |c, seed, _rng| {
            c.bus
                .write32(THIS + ce::BOLT_FILE_LOADED, [0, 0, 1][seed as usize % 3]);
            c.bus
                .write32(THIS + ce::EQUIP_MODE, [1, 0, 2][(seed / 3) as usize % 3]);
            c.bus.write32(
                THIS + ce::PREVIEW_TEXTURE_FILE,
                [u32::MAX, 0, 5][(seed / 9) as usize % 3],
            );
            c.bus
                .write32(THIS + 0x95c, [u32::MAX, 0, 3][(seed / 27) as usize % 3]);
            c.bus
                .write32(PREVIEW_OBJ + 0xcc8, [0, 1, 6][(seed / 81) as usize % 3]);
        }
    );
    boundary_test!(
        char_equip_handle_input_boundary,
        0x0019_9a38,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_handle_input_a,
        320,
        |c, seed, _rng| {
            c.g[A1][0] = wide(INPUT_OBJ, seed);
            c.bus
                .write32(THIS + ce::EQUIP_MODE, [0, 2, 0, 3][seed as usize % 4]);
            c.bus.write32(
                THIS + ce::CAMERA_STATE,
                [1, 4, 1, 2, 0, 4][(seed / 4) as usize % 6],
            );
            let floats = [
                0x43b3_0000u32,
                0xc2c8_0000,
                0x3f00_0000,
                0x0000_0000,
                0x43b4_0000,
                0x3f80_0000,
                0xbf80_0000,
                0x4120_0000,
            ];
            c.bus
                .write32(THIS + ce::CAMERA_YAW, floats[(seed / 24) as usize % 8]);
            c.bus
                .write32(THIS + ce::BOARD_ROTATION, floats[(seed / 3) as usize % 8]);
            c.bus
                .write32(THIS + ce::CAMERA_PITCH, floats[(seed / 5) as usize % 8]);
        }
    );

    /// Typed only: a held stick turns and tilts the board as far in the same time at any rate.
    #[test]
    fn char_equip_handle_input_follows_the_rate() {
        const FIELDS: [(u32, f32); 3] = [
            (ce::CAMERA_YAW, 180.0),
            (ce::BOARD_ROTATION, 0.5),
            (ce::CAMERA_PITCH, 0.0),
        ];
        const STICK: f32 = 2.0;
        let moved = |hz: u32| {
            let mut c = difftest::fresh();
            setup(&mut c, 0, 0x0019_9a38);
            // Every axis is held, at `STICK`.
            c.hooks.miss = |c, _| {
                (c.g[V0][0], c.f[0]) = (1, STICK.to_bits());
                c.pc = c.g[RA][0] as u32;
            };
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            c.bus.write32(THIS + ce::EQUIP_MODE, 0);
            c.bus.write32(THIS + ce::CAMERA_STATE, 1);
            for (field, value) in FIELDS {
                c.bus.write32(THIS + field, value.to_bits());
            }
            char_equip_handle_input(&mut c, THIS as u64, INPUT_OBJ as u64).unwrap();
            FIELDS.map(|(field, value)| f32::from_bits(c.bus.read32(THIS + field)) - value)
        };
        let at_60 = moved(60);
        for (i, delta) in [6.0, -0.2, -0.2].into_iter().enumerate() {
            assert!((at_60[i] - delta).abs() < 1e-4, "{i}: {}", at_60[i]);
            for hz in [120u32, 240] {
                let whole = moved(hz)[i] * hz as f32 / 60.0;
                assert!((whole - delta).abs() < 1e-4, "{i} at {hz} Hz: {whole}");
            }
        }
    }

    // cFEStateCharEquip, part two. Event/kind lists reach every arm of both dispatchers
    // (including values >= 10 and wide words); the item count, the depth, the selection row
    // and top, the item flags (0x20, 4, none), the costs and the budget are drawn from small
    // ranges so each comparison goes both ways.
    fn list_fixture(c: &mut Cpu, seed: u32, rng: &mut difftest::Rng) {
        c.bus.write32(
            THIS + ci::SELECTION,
            [widget(seed), widget(seed / 3), 0, widget(seed)][seed as usize % 4],
        );
        let selection = c.bus.read32(THIS + ci::SELECTION);
        c.bus.write8(
            selection + ci::SEL_ROW,
            [0u8, 1, 2, 5, 200, 0xff][(seed / 4) as usize % 6],
        );
        c.bus.write32(
            selection + ci::SEL_TOP,
            [0, 1, 0, 2][(seed / 5) as usize % 4],
        );
        c.bus.write32(
            THIS + ci::COUNT,
            [0, 1, 3, 6, 0x10, 0xff][(seed / 7) as usize % 6],
        );
        c.bus.write32(
            THIS + ci::DEPTH,
            [0, 1, 2, u32::MAX, 3][(seed / 11) as usize % 5],
        );
        c.bus
            .write32(THIS + ce::EQUIP_MODE, [1, 0, 2][(seed / 13) as usize % 3]);
        c.bus.write32(
            THIS + ce::MONEY,
            [0, 5, 100, 100000, u32::MAX][(seed / 17) as usize % 5],
        );
        c.bus.write32(
            THIS + ce::POINTS,
            [0, 1, 50, 3000][(seed / 19) as usize % 4],
        );
        c.bus
            .write32(THIS + ce::CAN_SWITCH_MODE, [0, 1][(seed / 23) as usize % 2]);
        for slot in 0..8u32 {
            let item = widget(slot + seed / 29);
            c.bus.write32(THIS + ci::ITEMS + 4 * slot, item);
            c.bus.write32(
                item + ci::ITEM_FLAGS,
                [0x20, 4, 0, 0x24, 5][((seed + slot) as usize) % 5],
            );
            c.bus.write16(
                item + ci::ITEM_ID,
                [3, 0x11, 0xffff, 0][((seed + slot) / 5) as usize % 4],
            );
            c.bus.write16(
                item + ci::ITEM_COST,
                [0, 1, 7, 0xffff, 5000][((seed + slot) / 3) as usize % 5],
            );
            c.bus.write32(
                THIS + ce::ROW_POINTS + 4 * slot,
                [0, 10, 3000, u32::MAX][((seed + slot) / 2) as usize % 4],
            );
            c.bus.write32(
                THIS + ce::CATEGORY_STACK + 4 * slot,
                [3, 4, 0x11, 0][((seed + slot) / 7) as usize % 4],
            );
        }
        c.bus.write32(
            GAME_GP.wrapping_sub(0x1f10),
            [3, 4, 0x11][(seed / 31) as usize % 3],
        );
        c.bus.write32(
            GAME_GP.wrapping_sub(0x1818),
            [0x100, 0xd40, 4000][(seed / 37) as usize % 3],
        );
        let _ = rng;
    }

    boundary_test!(
        char_equip_on_widget_action_boundary,
        0x0019_9c28,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_on_widget_action_a,
        480,
        |c, seed, rng| {
            c.g[A2][0] = [
                5,
                5,
                5,
                5,
                6,
                6,
                1,
                1,
                0,
                2,
                7,
                0x1_0000_0005,
                0x1_0000_0006,
            ][seed as usize % 13];
            c.g[A1][0] = if seed % 17 == 0 {
                0
            } else {
                wide(widget(seed / 2), seed)
            };
            let target = c.g[A1][0] as u32;
            c.bus
                .write32(target + 0x18, [0, 1, 2, 5, 0xff][(seed / 3) as usize % 5]);
            list_fixture(c, seed, rng);
        }
    );
    boundary_test!(
        char_equip_on_widget_notify_boundary,
        0x0019_9f20,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_on_widget_notify_a,
        480,
        |c, seed, rng| {
            c.g[A2][0] = [
                0,
                1,
                2,
                3,
                4,
                5,
                6,
                6,
                6,
                7,
                8,
                9,
                10,
                0x1_0000_0001,
                u64::MAX,
            ][seed as usize % 15];
            c.g[A3][0] = [0, 1, 2, 5, 0x1_0000_0000, u64::MAX, 7, 0x10, 0xffff_ffff]
                [(seed / 15) as usize % 9];
            list_fixture(c, seed, rng);
        }
    );

    // cFEStateCharEquip, part three: the screens. The widget words (0x48, 0x50, 0x60, 0x6c,
    // 0x80, 0x88) are set or null by seed, the equip mode takes 0/1/2, the load flag and the
    // answers decide the poll paths.
    fn widgets_fixture(c: &mut Cpu, seed: u32) {
        for (n, field) in [0x48u32, 0x50, 0x60, 0x6c, 0x80, 0x88]
            .into_iter()
            .enumerate()
        {
            let value = if (seed >> n) % 4 == 0 {
                0
            } else {
                widget(seed + n as u32)
            };
            c.bus.write32(THIS + field, value);
        }
        c.bus
            .write32(THIS + ce::EQUIP_MODE, [1, 0, 2][(seed / 3) as usize % 3]);
        c.bus.write32(
            THIS + ce::BOLT_FILE_LOADED,
            [0, 0, 1][(seed / 5) as usize % 3],
        );
    }

    boundary_test!(
        char_equip_poll_preview_loaded_boundary,
        0x0019_a1e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_poll_preview_loaded_a,
        96,
        |c, seed, _rng| widgets_fixture(c, seed)
    );
    boundary_test!(
        char_equip_show_equip_mode_boundary,
        0x0019_a238,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_show_equip_mode_a,
        128,
        |c, seed, _rng| widgets_fixture(c, seed)
    );
    boundary_test!(
        char_equip_show_buy_mode_boundary,
        0x0019_a308,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_show_buy_mode_a,
        128,
        |c, seed, _rng| widgets_fixture(c, seed)
    );
    boundary_test!(
        char_equip_toggle_buy_equip_boundary,
        0x0019_a3d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_toggle_buy_equip_a,
        128,
        |c, seed, _rng| widgets_fixture(c, seed)
    );

    // cFEStateCharEquip, part four: the preview. Branch coverage: the preview file/countdown
    // words negative, zero and positive (the countdown at 0, 1 and 2), the selection and rows,
    // items with and without a file name (a digit string, a digitless string, empty), the equip
    // mode 0/1/2 and a real-FE word of zero or not; the strchr/strncpy/sprintf callees answer
    // from the table.
    fn preview_fixture(c: &mut Cpu, seed: u32, rng: &mut difftest::Rng) {
        list_fixture(c, seed, rng);
        c.bus.write32(
            THIS + ce::PREVIEW_TEXTURE_FILE,
            [u32::MAX, 0, 7, 0][seed as usize % 4],
        );
        c.bus.write32(
            THIS + 0x95c,
            [u32::MAX, 0, 1, 2, 5][(seed / 4) as usize % 5],
        );
        c.bus
            .write32(THIS + ce::BOLT_FILE_LOADED, [0, 1][(seed / 3) as usize % 2]);
        c.bus.write32(
            THIS + ce::PREVIEW_TEXTURE,
            [u32::MAX, 3, 0][(seed / 7) as usize % 3],
        );
        c.bus.write32(
            THIS + ce::OLD_PREVIEW_TEXTURE,
            [u32::MAX, 4][(seed / 9) as usize % 2],
        );
        let names: [&[u8]; 4] = [b"abc12.x\0", b"nodigits\0", b"\0", b"7\0"];
        for slot in 0..8u32 {
            let item = widget(slot + seed / 29);
            let name = ARENA + 0x800 + 0x10 * ((seed + slot) % 4);
            for (i, byte) in names[((seed + slot) % 4) as usize].iter().enumerate() {
                c.bus.write8(name + i as u32, *byte);
            }
            c.bus.write32(
                item + 0x30,
                [name, 0, name, name][((seed + slot) / 4) as usize % 4],
            );
        }
        let package = widget(seed / 5);
        c.bus.write32(package + 0x14, 0x20);
    }

    boundary_test!(
        char_equip_release_preview_boundary,
        0x0019_a498,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_release_preview_a,
        96,
        |c, seed, rng| preview_fixture(c, seed, rng)
    );
    /// Typed only: the preview waits 20 frames of 60 Hz at any rate, or one tick without the flag.
    #[test]
    fn char_equip_request_preview_follows_the_rate() {
        let delay = |hz: u32, seed: u32, flag: u64| {
            let mut c = difftest::fresh();
            let mut rng = setup(&mut c, seed, 0x0019_a4e8);
            preview_fixture(&mut c, seed, &mut rng);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            c.bus.write32(THIS + 0x95c, 0x7777);
            c.bus.write32(UNWIND_AT, u32::MAX);
            char_equip_request_preview(&mut c, THIS as u64, flag).unwrap();
            c.flush_objects();
            c.bus.read32(THIS + 0x95c)
        };
        let mut seen = 0;
        for seed in 0..64 {
            if delay(60, seed, 1) == 0x7777 {
                continue;
            }
            seen += 1;
            for hz in [60, 120, 240] {
                assert_eq!(delay(hz, seed, 1), 20 * hz / 60, "{hz} Hz");
                assert_eq!(delay(hz, seed, 0), 1, "{hz} Hz");
            }
        }
        assert!(seen > 0);
    }

    boundary_test!(
        char_equip_request_preview_boundary,
        0x0019_a4e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_request_preview_a,
        480,
        |c, seed, rng| {
            preview_fixture(c, seed, rng);
            c.g[A1][0] = [0, 1, 5, 0x1_0000_0000, u64::MAX][seed as usize % 5];
        }
    );
    boundary_test!(
        char_equip_update_preview_boundary,
        0x0019_a638,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_update_preview_a,
        480,
        |c, seed, rng| preview_fixture(c, seed, rng)
    );
    boundary_test!(
        char_equip_release_preview_bolt_textures_boundary,
        0x0019_a758,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_release_preview_bolt_textures_a,
        48
    );
    boundary_test!(
        char_equip_refresh_item_info_boundary,
        0x0019_a9b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_refresh_item_info_a,
        64,
        |c, seed, _rng| {
            c.bus
                .write32(THIS + ce::EQUIP_MODE, [1, 0, 2][seed as usize % 3]);
        }
    );
    boundary_test!(
        char_equip_refresh_rider_bolts_boundary,
        0x0019_aca0,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_refresh_rider_bolts_a,
        48
    );

    // cFEStateCharEquip, part five: rows, bars and the money. Float answers come from the fake
    // table and the points/budget words are drawn from values that put the ratios below 0, in
    // 0..1 and above 1; widgets are present or null by seed.
    fn bars_fixture(c: &mut Cpu, seed: u32, rng: &mut difftest::Rng) {
        list_fixture(c, seed, rng);
        for (n, field) in [0x58u32, 0x64, 0x70, 0x74].into_iter().enumerate() {
            let value = if (seed >> n) % 5 == 0 {
                0
            } else {
                widget(seed + n as u32)
            };
            c.bus.write32(THIS + field, value);
        }
        c.bus.write32(
            THIS + ce::POINTS,
            [0x5dc, 0, 0x800, 0xd40, 0x2000, u32::MAX][(seed / 3) as usize % 6],
        );
        c.bus.write32(
            GAME_GP.wrapping_sub(0x1818),
            [0xd40, 0x5dc, 0x600, 0, u32::MAX][(seed / 5) as usize % 5],
        );
    }

    boundary_test!(
        char_equip_update_money_text_boundary,
        0x0019_bba0,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_update_money_text_a,
        64,
        |c, seed, rng| bars_fixture(c, seed, rng)
    );
    boundary_test!(
        char_equip_set_category_title_boundary,
        0x0019_bbe0,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_set_category_title_a,
        160,
        |c, seed, rng| {
            bars_fixture(c, seed, rng);
            let none = u32::MAX;
            c.bus
                .write32(GAME_GP.wrapping_add_signed(GP_BOLT_NONE), none);
            c.g[A1][0] = [none as u64, 3, 0x1_0000_0000 | none as u64, u64::MAX][seed as usize % 4];
            c.bus.write32(ARENA, 0x1234);
        }
    );
    boundary_test!(
        char_equip_update_stat_bar_boundary,
        0x0019_bc90,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_update_stat_bar_a,
        240,
        |c, seed, rng| bars_fixture(c, seed, rng)
    );
    boundary_test!(
        char_equip_buy_selected_item_boundary,
        0x0019_be80,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_buy_selected_item_a,
        64,
        |c, seed, rng| list_fixture(c, seed, rng)
    );
    boundary_test!(
        char_equip_open_buy_popup_boundary,
        0x0019_c7e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_open_buy_popup_a,
        96,
        |c, seed, rng| {
            list_fixture(c, seed, rng);
            c.g[A1][0] = wide(widget(seed), seed);
        }
    );
    boundary_test!(
        char_equip_fill_equip_rows_boundary,
        0x0019_b518,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_fill_equip_rows_a,
        128,
        |c, seed, rng| list_fixture(c, seed, rng)
    );
    boundary_test!(
        char_equip_fill_buy_rows_boundary,
        0x0019_b598,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_fill_buy_rows_a,
        128,
        |c, seed, rng| list_fixture(c, seed, rng)
    );
    boundary_test!(
        char_equip_remove_list_item_boundary,
        0x0019_b458,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_remove_list_item_a,
        240,
        |c, seed, rng| {
            list_fixture(c, seed, rng);
            c.g[A1][0] = [0, 1, 2, 5, 0x10, 0x1_0000_0001, u64::MAX, 3][seed as usize % 8];
        }
    );
    boundary_test!(
        char_equip_update_stat_preview_bar_boundary,
        0x0019_bd48,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_update_stat_preview_bar_a,
        240,
        |c, seed, rng| {
            bars_fixture(c, seed, rng);
            c.g[A1][0] = [0, 100, 0xd40, u64::MAX, 0x1_0000_0050, 5000][seed as usize % 6];
        }
    );

    // cFEStateCharEquip, part six: the item list refresh and the info panes. Branch coverage:
    // rows filled or none (the fill callees answer 0, small counts, pointers), reset and select
    // in every combination, selection rows around the count, items equippable/category/plain,
    // widgets present or null, preview texture negative and not, profile list with negative and
    // valid entry indexes.
    boundary_test!(
        char_equip_equip_selected_item_boundary,
        0x0019_bee8,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_equip_selected_item_a,
        240,
        |c, seed, rng| {
            list_fixture(c, seed, rng);
            c.bus
                .write32(THIS + ci::COUNT, [0, 3, 6, u32::MAX][seed as usize % 4]);
            // The profile list the shop returns is a fake answer: a word pointer into the arena
            // with an index table of halfwords.
            c.bus.write32(ARENA + 0x288, ARENA + 0x400);
            for i in 0..16u32 {
                c.bus.write16(
                    ARENA + 0x400 + 2 * i,
                    [0xffffu16, 0, 3, 1][(seed + i) as usize % 4],
                );
            }
            // Half of the seeds answer `BE_GetCharProfileData` with the bolt fixture's profile
            // (`FOLD`: no callee of this body is folded), its map indices negative and valid and
            // its entry flags with and without bit 4; half of those read the map typed.
            if (seed / 3) % 2 == 1 {
                c.bus.write32(FOLD, 1);
                c.bus.write32(BOLT_PROFILE + 0x288, BOLT_TABLE);
                for id in 0..32u32 {
                    c.bus.write16(
                        BOLT_TABLE + 2 * id,
                        [0xffffu16, 0, 3, 1][(seed + id) as usize % 4],
                    );
                }
                for index in 0..4u32 {
                    c.bus.write16(
                        BOLT_PROFILE + 0x290 + 4 * index + 2,
                        [0u16, 4, 6, 2][(seed / 2 + index) as usize % 4],
                    );
                }
                if (seed / 6) % 2 == 1 {
                    c.note_block(BOLT_TABLE, 0x40);
                    adopt_profile_bolts_map(c, BOLT_TABLE);
                }
            }
        }
    );
    boundary_test!(
        char_equip_refresh_item_list_boundary,
        0x0019_b618,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_refresh_item_list_a,
        480,
        |c, seed, rng| {
            list_fixture(c, seed, rng);
            c.g[A1][0] = [0, 1, 0x1_0000_0000, 5, 0][seed as usize % 5];
            c.g[A2][0] = [0, 1, 1, 0x1_0000_0000][(seed / 5) as usize % 4];
            for field in [
                0x8cu32, 0xa4, 0xa8, 0xac, 0x90, 0x94, 0x98, 0xb0, 0xb4, 0x9c, 0xa0, 0xb8,
            ] {
                c.bus.write32(THIS + field, widget(seed + field));
            }
        }
    );
    boundary_test!(
        char_equip_refresh_equip_info_boundary,
        0x0019_aa08,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_refresh_equip_info_a,
        480,
        |c, seed, rng| {
            list_fixture(c, seed, rng);
            for (n, field) in [0x6cu32, 0x84, 0x7c].into_iter().enumerate() {
                let value = if (seed >> n) % 4 == 0 {
                    0
                } else {
                    widget(seed + 3 * n as u32)
                };
                c.bus.write32(THIS + field, value);
            }
            c.bus
                .write32(THIS + ce::BOLT_FILE_LOADED, [0, 1][(seed / 3) as usize % 2]);
            for slot in 0..8u32 {
                let item = widget(slot + seed / 29);
                c.bus.write32(
                    item + 0x30,
                    [ARENA + 0x800, 0][((seed + slot) / 2) as usize % 2],
                );
            }
        }
    );

    /// A test that does not compare `v0` (the old body leaves a path-dependent, dead value).
    // -----------------------------------------------------------------------------------------
    // The bolt database walks. Branch coverage: groups 0..3 of 2 or 3 entries with categories
    // 0..3 (the key matches or not, a wide key never does), ids above their category (the
    // recursion ends), flags 0/4/0x20/0x24/5 (equippable, category, plain), a profile table with
    // negative and valid indices (the entry-0 read at address 2), profile flags 0/2/4/6, store
    // numbers -1/slot/other, mode 1 and the others, names present and absent.

    fn bolt_fixture(c: &mut Cpu, seed: u32) {
        c.bus.write32(FOLD, 1);
        c.bus.write32(FOLD_IN, 0);
        c.bus.write32(THIS + ce::CHAR_ID, seed % 4);
        c.bus.write32(
            THIS + ce::STORE_NUM,
            [u32::MAX, 0, 1, 2][(seed / 4) as usize % 4],
        );
        c.bus
            .write32(THIS + ce::EQUIP_MODE, [1, 0, 2][(seed / 3) as usize % 3]);
        c.bus.write32(BOLT_DB + bolt_db::ENTRIES, BOLT_ENTRIES);
        for group in 0..4u32 {
            let count = if group == 3 {
                2
            } else {
                2 + (seed + group) % 2
            };
            c.bus
                .write32(BOLT_DB + bolt_db::GROUP_FIRST + 4 * group, 2 * group);
            c.bus
                .write32(BOLT_DB + bolt_db::GROUP_COUNT + 4 * group, count);
        }
        for k in 0..10u32 {
            let entry = BOLT_ENTRIES + bolt_db::STRIDE * k;
            let category = (seed / 2 + k * 3 + k / 2) % 4;
            c.bus.write16(entry + bolt_db::CATEGORY, category as u16);
            c.bus.write16(
                entry + bolt_db::CHILD,
                (category + 1 + (seed + k) % 2) as u16,
            );
            c.bus
                .write8(entry + 2, [0u8, 1, 2, 0xff][((seed + k) / 3) as usize % 4]);
            c.bus.write32(
                entry + 0x14,
                [0, 0x4a0000, 0x4a0010, 0x4a0020][((seed + k) / 7) as usize % 4],
            );
            c.bus.write32(
                entry + bolt_db::FLAGS,
                [0x20, 4, 0, 0x24, 5, 0x24][((seed + 2 * k) / 5) as usize % 6],
            );
        }
        c.bus.write32(BOLT_PROFILE + 0x288, BOLT_TABLE);
        for id in 0..8u32 {
            c.bus.write16(
                BOLT_TABLE + 2 * id,
                [0xffffu16, 0, 1, 2, 3][((seed + id) / 2) as usize % 5],
            );
        }
        for index in 0..4u32 {
            c.bus.write16(
                BOLT_PROFILE + 0x290 + 4 * index + 2,
                [0u16, 2, 4, 6][((seed + index) / 3) as usize % 4],
            );
        }
        // Half of the seeds read the profile's map from a live typed "Profile Bolts Map" (32
        // slots), adopted after its last raw write; id -1 reads below it, raw. (SetEquipRow's
        // copy of the profile's 0x834-byte entry table reaches into BOLT_TABLE, a fixture
        // overlap the game never has: nothing writes the map there, so the block stays as the
        // typed map holds it.)
        if (seed / 7) % 2 == 1 {
            c.note_block(BOLT_TABLE, 0x40);
            adopt_profile_bolts_map(c, BOLT_TABLE);
        }
        c.g[A1][0] = BOLT_DB as u64;
        c.g[A2][0] = BOLT_PROFILE as u64;
        c.g[A3][0] = [0u64, 1, 2, 3, 0x1_0000_0001][(seed / 5) as usize % 5];
    }

    boundary_test!(
        char_equip_category_has_flagged_item_boundary,
        0x0019_afd0,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_category_has_flagged_item_a,
        240,
        |c, seed, _rng| bolt_fixture(c, seed)
    );
    boundary_test!(
        char_equip_category_all_flagged_boundary,
        0x0019_b098,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_category_all_flagged_a,
        240,
        |c, seed, _rng| bolt_fixture(c, seed)
    );
    boundary_test!(
        char_equip_build_item_list_boundary,
        0x0019_b180,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_build_item_list_a,
        240,
        |c, seed, _rng| {
            bolt_fixture(c, seed);
            c.g[A1][0] = [0u64, 1, 2, 3][(seed / 5) as usize % 4];
        }
    );

    macro_rules! boundary_test_no_value {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $tweak:expr) => {
            #[test]
            fn $name() {
                let tweak: fn(&mut Cpu, u32, &mut difftest::Rng) = $tweak;
                fakes::boundary_mapped(
                    $new,
                    $seeds,
                    &|c, seed| {
                        let mut rng = setup(c, seed, $entry);
                        tweak(c, seed, &mut rng);
                    },
                    keep,
                    &[],
                );
            }
        };
    }

    fn bolt_preview_fixture(c: &mut Cpu, seed: u32) {
        c.bus.write32(FOLD, 1);
        c.bus.write32(FOLD_IN, 0);
        c.bus
            .write32(THIS + ce::BOLT_FILE_LOADED, [1, 1, 0][seed as usize % 3]);
        c.bus.write32(
            THIS + ce::ICON_TEXTURE,
            [u32::MAX, 5, 0][(seed / 3) as usize % 3],
        );
        c.bus
            .write32(BOLT_PACKAGE + 8, [0, 1, 2, 3][(seed / 9) as usize % 4]);
        for index in 0..3u32 {
            let base = BOLT_PACKAGE + 0x10 + 8 * index;
            let name: &[u8; 4] =
                [b"abcd", b"abc\0", b"wxyz", b"abcd"][((seed / 4 + index) % 4) as usize];
            for (k, byte) in name.iter().enumerate() {
                c.bus.write8(base + k as u32, *byte);
            }
            c.bus.write32(base + 4, 0x40 * index);
        }
        for (k, byte) in [b'a', b'b', b'c', if seed % 2 == 0 { b'd' } else { b'e' }, 0]
            .iter()
            .enumerate()
        {
            c.bus.write8(BOLT_NAME + k as u32, *byte);
        }
        c.g[A1][0] = BOLT_NAME as u64;
    }
    /// The old body compares the entry name with the real `strcmp` (0x4165a8) on the
    /// `SHPS_GetEntryName` stack buffer; the typed side compares the name word natively, so the
    /// map drops those entries (the compared result still decides the texture calls).
    fn keep_preview(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == 0x0041_65a8 && (on_stack(call[1] as u32) || on_stack(call[2] as u32)) {
            fakes::Map::Drop(0)
        } else {
            keep(c, call)
        }
    }
    #[test]
    fn char_equip_get_preview_texture_boundary() {
        fn new(c: &mut Cpu) {
            char_equip_get_preview_texture_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            new,
            96,
            &|c, seed| {
                setup(c, seed, 0x0019_a098);
                bolt_preview_fixture(c, seed);
            },
            keep_preview,
            &[],
        );
    }

    boundary_test_no_value!(
        char_equip_set_equip_row_boundary,
        0x0019_b7e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_set_equip_row_a,
        240,
        |c, seed, rng| {
            list_fixture(c, seed, rng);
            bolt_fixture(c, seed);
            c.g[A1][0] = [0u64, 1, 2, 5, 0x1_0000_0003][seed as usize % 5];
            c.bus.write32(
                THIS + ci::SELECTION,
                [widget(seed), 0, widget(seed + 1)][(seed / 5) as usize % 3],
            );
            for row in 0..6u32 {
                for base in [ce::BOLT_NAME_WIDGETS, ce::BOLT_CHECK_WIDGETS] {
                    let value = if (seed >> row) % 4 == 0 {
                        0
                    } else {
                        widget(seed + row + base)
                    };
                    c.bus.write32(THIS + base + 4 * row, value);
                }
            }
            for field in [0xa98u32, 0xa9c, 0xaa0] {
                c.bus.write32(
                    THIS + field,
                    [0, 5, u32::MAX][((seed + field) / 3) as usize % 3],
                );
            }
        }
    );

    boundary_test_no_value!(
        char_equip_refresh_buy_info_boundary,
        0x0019_ab78,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_refresh_buy_info_a,
        480,
        |c, seed, rng| {
            list_fixture(c, seed, rng);
            for (n, field) in [0x88u32, 0x68].into_iter().enumerate() {
                let value = if (seed >> n) % 4 == 0 {
                    0
                } else {
                    widget(seed + 3 * n as u32)
                };
                c.bus.write32(THIS + field, value);
            }
            c.bus.write32(
                THIS + ce::PREVIEW_TEXTURE,
                [u32::MAX, 0, 9, 0x1000][(seed / 3) as usize % 4],
            );
            c.bus
                .write32(THIS + ci::COUNT, [0, 3, 6, 9][(seed / 4) as usize % 4]);
        }
    );
    boundary_test!(
        char_equip_set_buy_row_boundary,
        0x0019_ba60,
        ssx3_game_base::difftest::fakes::deleted_body,
        char_equip_set_buy_row_a,
        480,
        |c, seed, rng| {
            list_fixture(c, seed, rng);
            c.g[A1][0] = [0, 1, 2, 5, 0x1_0000_0003][seed as usize % 5];
            c.bus.write32(
                THIS + ci::SELECTION,
                [widget(seed), 0, widget(seed + 1)][(seed / 5) as usize % 3],
            );
            for row in 0..6u32 {
                for (n, base) in [ce::BOLT_NAME_WIDGETS, ce::BOLT_CHECK_WIDGETS]
                    .into_iter()
                    .enumerate()
                {
                    let value = if (seed >> (n as u32 + row)) % 4 == 0 {
                        0
                    } else {
                        widget(seed + row + 5 * n as u32)
                    };
                    c.bus.write32(THIS + base + 4 * row, value);
                }
            }
            for field in [0xa90u32, 0xa94, 0xaa0] {
                c.bus.write32(
                    THIS + field,
                    [0, 5, u32::MAX][((seed + field) / 3) as usize % 3],
                );
            }
        }
    );

    // cFEStateRewardGalleryTradingCards, cFEStateVideoPlayer and cFEStateNetHelpPopup.
    // Branch coverage: the stream word set or null, the flags 0x270/0x274/0x278/0x27c in every
    // combination, the stream's first word zero and not, the card count from the fake answers
    // (negative, zero, small), the input slots answering zero or not, and unwinds at every call
    // from seed 12.
    fn video_fixture(c: &mut Cpu, seed: u32) {
        c.bus.write32(
            THIS + vp::STREAM,
            [widget(seed), 0, widget(seed + 1)][seed as usize % 3],
        );
        c.bus
            .write32(THIS + vp::INPUT_ENABLED, [1, 0, 7][(seed / 3) as usize % 3]);
        c.bus
            .write32(THIS + vp::DRAWN, [0, 1][(seed / 9) as usize % 2]);
        c.bus
            .write32(THIS + vp::SKIP, [0, 1, 0][(seed / 18) as usize % 3]);
        c.bus.write32(widget(seed), [0, 5][(seed / 5) as usize % 2]);
        c.bus
            .write32(widget(seed + 1), [3, 0][(seed / 7) as usize % 2]);
    }

    boundary_test!(
        trading_cards_ctor_boundary,
        0x001d_12c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        trading_cards_ctor_a,
        48,
        |c, seed, _rng| {
            c.g[A2][0] = [0, 1, 0x80, 0xff, 0x1_0000_0003][seed as usize % 5];
        }
    );
    boundary_test!(
        trading_cards_get_icon_path_boundary,
        0x001d_1330,
        ssx3_game_base::difftest::fakes::deleted_body,
        trading_cards_get_icon_path_a,
        8
    );
    boundary_test!(
        trading_cards_init_buttons_boundary,
        0x001d_1390,
        ssx3_game_base::difftest::fakes::deleted_body,
        trading_cards_init_buttons_a,
        96,
        |c, seed, _rng| {
            c.bus
                .write32(THIS + tc::COUNT, [0, 3, 200][seed as usize % 3]);
        }
    );
    boundary_test!(
        trading_cards_clear_item_flags_boundary,
        0x001d_1428,
        ssx3_game_base::difftest::fakes::deleted_body,
        trading_cards_clear_item_flags_a,
        16
    );
    boundary_test!(
        video_player_dtor_boundary,
        0x001d_2380,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_player_dtor_a,
        64,
        |c, seed, _rng| video_fixture(c, seed)
    );
    boundary_test!(
        video_player_init_boundary,
        0x001d_23e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_player_init_a,
        48
    );
    boundary_test!(
        video_player_shutdown_boundary,
        0x001d_2430,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_player_shutdown_a,
        48,
        |c, seed, _rng| video_fixture(c, seed)
    );
    boundary_test!(
        video_player_render_boundary,
        0x001d_2468,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_player_render_a,
        48,
        |c, seed, _rng| video_fixture(c, seed)
    );
    boundary_test!(
        video_player_update_boundary,
        0x001d_24a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_player_update_a,
        160,
        |c, seed, _rng| video_fixture(c, seed)
    );
    boundary_test!(
        video_player_handle_input_boundary,
        0x001d_2518,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_player_handle_input_a,
        96,
        |c, seed, _rng| {
            video_fixture(c, seed);
            c.g[A1][0] = wide(INPUT_OBJ, seed);
        }
    );
    boundary_test!(
        video_player_start_playback_boundary,
        0x001d_25e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_player_start_playback_a,
        48,
        |c, seed, _rng| video_fixture(c, seed)
    );
    boundary_test!(
        video_player_finish_boundary,
        0x001d_2638,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_player_finish_a,
        48
    );
    boundary_test!(
        net_help_popup_ctor_boundary,
        0x001d_9d48,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_ctor_a,
        32
    );

    // OVScreen* small methods. Branch coverage: the pending pause screen (gp - 0x204) null and
    // set with its timer 0, nonzero and -1, the page word equal to and different from the
    // argument, the opened flag clear and set, widgets found (a widget pointer) or not found
    // (a null result: both sides read the same low-RAM word), actions 5 and others, flags 0/1/wide.
    fn pause_fixture(c: &mut Cpu, seed: u32) {
        let pending = [widget(seed), 0, widget(seed + 1)][seed as usize % 3];
        c.bus.write32(GAME_GP.wrapping_sub(0x204), pending);
        c.bus.write32(
            pending + ovs::PAUSE_TIMER,
            [0, 5, u32::MAX][(seed / 3) as usize % 3],
        );
        c.bus
            .write32(THIS + ovs::RECORDS_OPENED, [0, 1][(seed / 9) as usize % 2]);
        c.bus
            .write32(THIS + ovs::RECORDS_PAGE, [0, 1, 2][(seed / 5) as usize % 3]);
        c.bus
            .write32(THIS + SCREEN, [SCREEN_OBJ, 0][(seed / 11) as usize % 2]);
    }

    boundary_test!(
        mf_pre_on_activate_boundary,
        0x001f_d0d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mf_pre_on_activate_a,
        48,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        mf_pre_on_deactivate_boundary,
        0x001f_d118,
        ssx3_game_base::difftest::fakes::deleted_body,
        mf_pre_on_deactivate_a,
        48,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        mf_pre_update_boundary,
        0x001f_d150,
        ssx3_game_base::difftest::fakes::deleted_body,
        mf_pre_update_a,
        96,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        save_records_ctor_boundary,
        0x001f_e968,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_records_ctor_a,
        32,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        save_records_shutdown_boundary,
        0x001f_ec40,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_records_shutdown_a,
        24,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        save_records_v33_boundary,
        0x001f_ec60,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_records_v33_a,
        48,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        save_records_v38_boundary,
        0x001f_f278,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_records_v38_a,
        96,
        |c, seed, _rng| {
            pause_fixture(c, seed);
            c.g[A1][0] = [0, 1, 2, 0x1_0000_0001, u64::MAX][seed as usize % 5];
        }
    );
    boundary_test!(
        save_records_v39_boundary,
        0x001f_f310,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_records_v39_a,
        96,
        |c, seed, _rng| {
            pause_fixture(c, seed);
            c.g[A2][0] = [0, 1, 2, 0x1_0000_0001, u64::MAX][seed as usize % 5];
        }
    );
    boundary_test!(
        save_records_v37_boundary,
        0x001f_f170,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_records_v37_a,
        160,
        |c, seed, _rng| {
            pause_fixture(c, seed);
            c.g[A1][0] = [0, 1, 2, 3, 0x1_0000_0001, u64::MAX][seed as usize % 6];
        }
    );
    boundary_test!(
        reward_list_on_activate_boundary,
        0x001f_f6d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_list_on_activate_a,
        48,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        reward_list_on_widget_action_boundary,
        0x001f_f700,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_list_on_widget_action_a,
        64,
        |c, seed, _rng| {
            pause_fixture(c, seed);
            c.g[A1][0] = [wide(widget(seed), seed), 0][(seed / 4) as usize % 2];
            c.g[A2][0] = [5, 5, 4, 0, 0x1_0000_0005, u64::MAX][seed as usize % 6];
        }
    );
    boundary_test!(
        mf_pre_dtor_boundary,
        0x0022_1f10,
        ssx3_game_base::difftest::fakes::deleted_body,
        mf_pre_dtor_a,
        24,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        mf_pre_ctor_boundary,
        0x0022_1f38,
        ssx3_game_base::difftest::fakes::deleted_body,
        mf_pre_ctor_a,
        48,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        save_records_dtor_boundary,
        0x0022_2098,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_records_dtor_a,
        24,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        save_records_ctor_2_boundary,
        0x0022_20c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_records_ctor_2_a,
        32,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        reward_list_dtor_boundary,
        0x0022_21f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_list_dtor_a,
        24,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        reward_list_ctor_boundary,
        0x0022_2218,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_list_ctor_a,
        48,
        |c, seed, _rng| {
            pause_fixture(c, seed);
        }
    );
    boundary_test!(
        reward_list_init_boundary,
        0x001f_f590,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_list_init_a,
        200,
        |c, seed, _rng| {
            pause_fixture(c, seed);
            c.bus
                .write32(THIS + 0x9c, [0, 3, u32::MAX][(seed / 3) as usize % 3]);
            // The list widget the fake FindObject returns is a fixture widget: its row byte
            // and flags come from the biased contents.
        }
    );

    // -----------------------------------------------------------------------------------------
    // n47: the trading cards icon, the reward list's entry text and page, and OVScreenSaveRecords_v26.
    // The old bodies run real code where the typed side works in Rust (see `fake`): the private
    // `strncpy` / `sprintf` / `UStr_*` calls are folded, the old `GetEntryText` and
    // `GetCardErrorText` run for real with their callees' calls recorded (and are asked the same
    // callees by the typed core), and the texts handed to the setters and to `FindTextureByName`
    // are digested into RAM (`SEEN`, `SEEN_TEXT`), so the texts are compared too.

    fn write_wide(c: &mut Cpu, at: u32, text: &str) {
        for (i, unit) in text.encode_utf16().chain(std::iter::once(0)).enumerate() {
            c.bus.write16(at + 2 * i as u32, unit);
        }
    }

    /// The machine of the n47 text tests: the gate word, no unwinds, the stack window zeroed (the
    /// old bodies read counters and scratch they never wrote), the string table behind the
    /// application's `+0x8c`, the new rewards, the interface's money and platinum words, the bolt
    /// records, the memory card manager and its card with a vtable that reaches slot 0x21c.
    fn text_fixture(c: &mut Cpu, seed: u32) {
        c.bus.write32(FIX, 1);
        c.bus.write32(UNWIND_AT, u32::MAX);
        for address in (difftest::SP - 0x1000..difftest::SP).step_by(4) {
            c.bus.write32(address, 0);
        }
        for (k, text) in ["%s", "[%s]", "x%sy"].into_iter().enumerate() {
            write_wide(c, TEXTS + 0x100 * k as u32, text);
        }
        write_wide(c, MONEY_TEXT, "$12,345");
        // "Ab": the type text is also hashed as a key (type 2) and printed as a wide string.
        c.bus.write16(TYPE_TEXT, 0x6241);
        c.bus.write16(TYPE_TEXT + 2, 0);
        c.bus.write32(APP_OBJ + 0x8c, LOCALE_OBJ);
        c.bus.write32(LOCALE_OBJ + 4, LOCALE_VT);
        c.bus
            .write16(LOCALE_VT + 0x20, [0u16, 8, 4][seed as usize % 3]);
        c.bus.write32(LOCALE_VT + 0x24, LOOKUP);
        c.bus
            .write16(NEW_OBJ + 4, [1u16, 7, 0xfff0, 3][(seed / 2) as usize % 4]);
        c.bus.write32(
            IFACE_OBJ + 0x10,
            [0, 0x1234, 1, 0, 0x8000_0000][(seed / 3) as usize % 5],
        );
        c.bus
            .write32(IFACE_OBJ + 0x14, [0, 1][(seed / 9) as usize % 2]);
        c.bus.write32(BOLT_DB + 4, BOLT_ENTRIES);
        for k in 0..5u32 {
            let record = BOLT_ENTRIES + 0x38 * k;
            c.bus.write32(record + 0x14, TYPE_TEXT);
            c.bus.write32(record + 0x34, [0, 0x800][k as usize % 2]);
        }
        c.bus.write32(MP_OBJ + 0x434, CARD_OBJ);
        c.bus.write32(MP_OBJ + 0x428, seed % 4);
        c.bus.write32(CARD_OBJ, CARD_VT);
        for entry in 0..0x46u32 {
            c.bus
                .write16(CARD_VT + 8 * entry, ((entry + seed) % 5 * 4) as u16);
            c.bus.write16(CARD_VT + 8 * entry + 2, 0);
            c.bus.write32(
                CARD_VT + 8 * entry + 4,
                fakes::FAKE + 0x10 * (entry % 0x100),
            );
        }
    }

    macro_rules! text_boundary_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $tweak:expr) => {
            #[test]
            fn $name() {
                let tweak: fn(&mut Cpu, u32, &mut difftest::Rng) = $tweak;
                fakes::boundary_mapped(
                    $new,
                    $seeds,
                    &|c, seed| {
                        let mut rng = setup(c, seed, $entry);
                        text_fixture(c, seed);
                        tweak(c, seed, &mut rng);
                    },
                    keep_text,
                    &[],
                );
            }
        };
    }

    // The icon records (names of 0, 1, 2, 4 and 6 characters: the copy stops at the NUL, at four
    // characters and at the end of the name), the slot from a word with high bits; the text
    // `FindTextureByName` is asked for is digested into `SEEN`, its answer is the result.
    #[test]
    fn trading_cards_get_icon_id_boundary() {
        fn new(c: &mut Cpu) {
            trading_cards_get_icon_id_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            new,
            48,
            &|c, seed| {
                setup(c, seed, 0x001d_1340);
                text_fixture(c, seed);
                for (k, name) in ["", "A", "AB", "ABCD", "ABCDEF"].into_iter().enumerate() {
                    let k = k as u32;
                    for (i, byte) in name.bytes().enumerate() {
                        c.bus.write8(ICON_NAMES + 0x20 * k + i as u32, byte);
                    }
                    c.bus
                        .write32(ICON_RECORDS + 0x10 * k + 8, ICON_NAMES + 0x20 * k);
                }
                for slot in 0..8u32 {
                    c.bus.write32(
                        THIS + tc::SLOTS + 4 * slot,
                        ICON_RECORDS + 0x10 * (slot % 5),
                    );
                }
                c.g[A1][0] = [0, 1, 2, 3, 4, 5, 0x1_0000_0002][seed as usize % 7];
            },
            keep_text,
            &[],
        );
    }

    /// The reward list's texts: a string table with both kinds of string argument, `%S` (bytes, as
    /// in the game's own reward lines) and `%s` (UTF-16 units), the cash as bytes (with a NUL unit
    /// behind them, for `%s`), and the list's `.rodata` formats.
    fn reward_formats(c: &mut Cpu) {
        for (k, text) in ["a%S", "[%s]", "x%Sy"].into_iter().enumerate() {
            write_wide(c, TEXTS + 0x100 * k as u32, text);
        }
        for (at, text) in [
            (MONEY_TEXT, "$12,345\0\0"),
            (REWARD_PAD_FORMAT, "      %s"),
            (REWARD_HEADER_FORMAT, "%s"),
            (REWARD_EMPTY_FORMAT, ""),
        ] {
            for (i, byte) in text.bytes().chain([0]).enumerate() {
                c.bus.write8(at + i as u32, byte);
            }
        }
    }

    // `GetEntryText`: the index walks -1 (the line count, also with high bits), the first lines
    // (the money line when the interface has cash, then headers and the bit-tested rewards, type 2
    // among them), and indices past the last line (the empty text). A few seeds ask for the line
    // of a cheat character (a count of 11), an accessory, a board graphic and a missing bolt. The
    // interface's platinum word and the category decide the platinum header. Not reached: a null
    // string table lookup.
    text_boundary_test!(
        reward_list_get_entry_text_boundary,
        0x001f_f7b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_list_get_entry_text_a,
        240,
        |c, seed, _rng| {
            reward_formats(c);
            c.g[A1][0] = OUT as u64;
            let walked = [
                u64::MAX,
                0,
                1,
                2,
                3,
                4,
                6,
                9,
                14,
                0x1_ffff_ffff,
                25,
                40,
                0x1_0000_0003,
                120,
            ][seed as usize % 14];
            // The lines the walk misses: the seeds whose fake counts put one at this index.
            c.g[A2][0] = match seed {
                7 | 19 | 28 => 19,                         // a cheat character
                10 | 31 => 16,                             // a cheat character
                12 | 45 => 18,                             // an accessory
                4 | 5 => [20, 19][seed as usize - 4],      // a board graphic
                6 | 27 => [21, 40][(seed == 27) as usize], // no bolt found
                _ => walked,
            };
            c.bus
                .write32(THIS + 0x9c, [0, 3, 7][(seed / 14) as usize % 3]);
        }
    );

    // `ShowPage`: `which` 0 and not 0 (the up arrow), counts below and above ten (the tint and
    // the static flags), page ends on both sides of the count (the down arrow). The old body runs
    // the real `GetEntryText` (its calls recorded, asked again by the typed core) and the nine
    // texts handed to the setter are digested. Not reached: a negative `which`, and a missing
    // row or arrow widget (the old body dereferenced it).
    text_boundary_test!(
        reward_list_show_page_boundary,
        0x001f_fd08,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_list_show_page_a,
        120,
        |c, seed, _rng| {
            reward_formats(c);
            c.g[A1][0] = [0, 1, 3, 20, 0x1_0000_0001, 2][seed as usize % 6];
            c.bus
                .write32(THIS + 0x9c, [0, 5, 9, 10, 15, 30][(seed / 6) as usize % 6]);
        }
    );

    // `SaveRecords_v26`: the card screen active or not (twice), a card present or not, the state
    // word 3 and not, and every card query answer (all four slot predicates, the slot widget's
    // four flag outcomes), the arrows both ways. The old body runs the real
    // `MCManager_GetCardErrorText` (its calls recorded, asked again by the typed core). Not
    // reached: a card that answers nothing (the old buffer was left unwritten), a missing widget.
    text_boundary_test!(
        save_records_v26_boundary,
        0x001f_eca0,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_records_v26_a,
        200,
        |c, seed, _rng| {
            c.bus
                .write32(THIS + sr::STATE, [0, 3, 5, 3][(seed / 2) as usize % 4]);
        }
    );

    // n47 g2: `TransitionIn` and `MultiFreestylePre_Init`. The old bodies' private text work
    // (`UStr_Copy`, `UStr_FromAscii_2`, `UStr_Sprintf`, `UStr_SprintfAsciiFmt_2`, `strcpy`,
    // `sprintf`) runs real code, folded; the wide texts handed to `UIText_SetWideString` and the
    // ASCII texts handed to `UIText_SetString` are digested into RAM (`SEEN_TEXT`), so the texts
    // are compared too.

    /// The fixture of the g2 tests: the n47 text machine plus four ASCII names (one with a high
    /// byte, which the widening sign-extends, and one empty), three wide event-name texts, the
    /// "vs %S" format behind the `kT_OVRCMNVs` key, and the pre-event bytes.
    fn names_fixture(c: &mut Cpu, seed: u32, mode: u8, mp: u8, event: u8) {
        text_fixture(c, seed);
        c.bus.write32(TEXT2, 1);
        let names: [&[u8]; 4] = [b"Alpha", b"Mt Tabletop", b"Big\xe9 Air", b""];
        for (k, name) in names.into_iter().enumerate() {
            for (i, &byte) in name.iter().chain(&[0u8]).enumerate() {
                c.bus.write8(NAMES + 0x40 * k as u32 + i as u32, byte);
            }
        }
        for (k, text) in ["Big Air Jam", "Slopestyle Finals", "X"]
            .into_iter()
            .enumerate()
        {
            write_wide(c, EVENT_TEXTS + 0x80 * k as u32, text);
        }
        write_wide(c, TEXTS + 0x300, "vs %S");
        c.bus.write8(PRE_MODE, mode);
        c.bus.write8(PRE_MP, mp);
        c.bus.write8(PRE_EVENT, event);
        if seed >= 160 {
            c.bus.write32(UNWIND_AT, seed % 9);
        }
    }

    // `TransitionIn`: the done word set (only the word stored) or clear; the event kind byte 5
    // (the Jam format), 6..11 (the event-name text), 0..4, 12, 13, -1 and 0x80 (the generic
    // format); the mode byte 0..5 (the keyed locale texts, 4 with none), 6, 7, -1 and 0x80
    // (none); the names include an empty one and one with a high byte; unwinds at calls 0..8.
    #[test]
    fn reward_list_transition_in_boundary() {
        fn new(c: &mut Cpu) {
            reward_list_transition_in_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        const EVENTS: [u8; 16] = [5, 6, 7, 8, 9, 10, 11, 0, 1, 2, 3, 4, 12, 13, 0xff, 0x80];
        const MODES: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 0xff, 0x80, 0, 3];
        fakes::boundary_mapped(
            new,
            240,
            &|c, seed| {
                setup(c, seed, 0x001f_ff78);
                difftest::put_c_str(c, RLT_JAM_FORMAT, "%S - Run");
                difftest::put_c_str(c, RLT_NAME_FORMAT, "%S - %s");
                difftest::put_c_str(c, RLT_NAME_ONLY, "%S");
                names_fixture(
                    c,
                    seed,
                    MODES[(seed / 16) as usize % 12],
                    0,
                    EVENTS[seed as usize % 16],
                );
                c.bus
                    .write32(THIS + RL_DONE, [0, 0, 0, 1, 7][(seed / 5) as usize % 5]);
            },
            keep_text,
            &[],
        );
    }

    // `MultiFreestylePre_Init`: the two screens created or null; the mode byte 0..7, -1 and 0x80
    // (modes 1/2/3/5 locale keys, mode 6 its own format, the rest none); the multiplayer flag
    // 0, 2, 1, 3 and -1 (player name vs display name); the event kind 0, 4 and other (the two
    // caption keys, the result text through the number getter or the `"%d"` text of large,
    // negative and zero values); unwinds at calls 0..8.
    #[test]
    fn mf_pre_init_boundary() {
        fn new(c: &mut Cpu) {
            mf_pre_init_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        const MODES: [u8; 10] = [0, 1, 2, 3, 4, 5, 6, 7, 0xff, 0x80];
        const MPS: [u8; 6] = [0, 2, 2, 1, 3, 0xff];
        const EVENTS: [u8; 7] = [0, 4, 4, 1, 2, 5, 0xff];
        fakes::boundary_mapped(
            new,
            420,
            &|c, seed| {
                setup(c, seed, 0x001f_c878);
                names_fixture(
                    c,
                    seed,
                    MODES[seed as usize % 10],
                    MPS[(seed / 10) as usize % 6],
                    EVENTS[(seed / 60) as usize % 7],
                );
            },
            keep_text,
            &[],
        );
    }
}
