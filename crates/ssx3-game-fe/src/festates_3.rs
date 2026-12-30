//! n17 writer 3: the `EventSelect` family, the mountain-map template `cUITemplate_MAP` (EA's
//! source name; the embedded map of `cFEStateEventSelect` and `cOVState_TRANSPORT`): create and
//! destroy, the peak/goal/location panels, the map picture, the transport popup and the event
//! state.
//!
//! Persistent guest layouts (the template at `this`, the screen, the widgets, the gp-relative
//! map statics, the goal tables) keep their addresses and field offsets and are reached through
//! named offsets; every temporary is a Rust local. Calls into code that is not typed here stay
//! address bridges that prepare the registers the old body had live (a call's defined `a0..a3`,
//! then `t0..t3`); same-unit calls stay by address too, so the call logs match until the old
//! bodies are deleted. Scratch buffers handed to `sprintf` and friends live below `sp` for the
//! duration of one call (`lend`). Nothing here charges cycles, opens guest stack frames or services
//! kernel objects.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored adapters
//! are listed in the test-only `CANDIDATES`.

use crate::call::Unwound;
use crate::feasyncfile_3::fe_async_manager_texture_id;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::V0;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers.

/// `base + field` as a guest address.
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + imm`, sign-extended into a whole register (an interior pointer).
fn addi(base: u64, imm: i32) -> u64 {
    sx((base as u32).wrapping_add(imm as u32))
}

/// `addu`: the low words added, sign-extended.
fn add32(a: u64, b: u32) -> u64 {
    sx((a as u32).wrapping_add(b))
}

/// `lw base+field`, sign-extended.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// `lw gp+offset`, sign-extended: the value of a gp-relative global.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = (c.g[GP][0] as u32).wrapping_add(offset as u32);
    c.lw(address)
}

/// `sw gp+offset`: store into a gp-relative global.
fn gp_set(c: &mut Cpu, offset: i32, value: u64) {
    let address = (c.g[GP][0] as u32).wrapping_add(offset as u32);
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

/// A virtual call on a UI widget or a locale object (the vtable pointer sits at `+8`).
fn wcall(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    vcall(c, widget, VTABLE, slot, args)
}

/// Copy `bytes` guest bytes from `src` to `dst` (the by-value `tMapLocation` copies the old
/// bodies make with `lq`/`ldl`/`ld` pairs).
fn copy_bytes(c: &mut Cpu, dst: u32, src: u32, bytes: u32) {
    for i in 0..bytes {
        let byte = c.lbu(src.wrapping_add(i));
        c.sb(dst.wrapping_add(i), byte);
    }
}

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// Addresses and layouts shared by the whole unit.

/// Object layout shared by the UI states, screens, widgets and the locale object.
const VTABLE: u32 = 0x08;

/// The template (`cUITemplate_MAP`, size `0x2f4`) as `this`.
mod map {
    pub const SHOW_INFO: u32 = 0x000;
    pub const PEAK_UNLOCKED: u32 = 0x004; // int[3]
    pub const EVENT_UNLOCKED: u32 = 0x010; // int[4]
    pub const LOCATION_UNLOCKED: u32 = 0x020; // int[3][3][8]
    pub const LOCATION_COMPLETED: u32 = 0x140; // int[3][3][8]
    pub const SELECTED_LOCATION: u32 = 0x260; // tMapLocation (0x6c)
    pub const POPUP_ACTIVE: u32 = 0x2cc;
    pub const POPUP_TYPE: u32 = 0x2d0;
    pub const PIC_TYPE: u32 = 0x2d4;
    pub const ASYNC_FILE: u32 = 0x2d8;
    pub const TEXTURE_SET: u32 = 0x2dc;
    pub const PIC_ALPHA: u32 = 0x2e0; // float
    pub const MAP_ICON: u32 = 0x2e4;
    pub const SCREEN: u32 = 0x2e8;
    pub const UI_STATE: u32 = 0x2ec;
    pub const EXITING: u32 = 0x2f0;
}

/// `tMapLocation` (a goal table entry, `0x6c` bytes).
mod loc {
    pub const SIZE: u32 = 0x6c;
    pub const LOCATION: u32 = 0x00;
    pub const GAME_MODE: u32 = 0x04;
    pub const GAME_EVENT: u32 = 0x08;
    pub const DISABLE_IN_SINGLE: u32 = 0x0c;
    pub const USE_LOCATION_AS_LABEL: u32 = 0x10;
    pub const LABEL_NAME: u32 = 0x14;
    pub const EVENT_DESCRIPTION: u32 = 0x32;
    pub const PATH_NAME: u32 = 0x55;
}

/// gp-relative map statics (`cUITemplate_MAP::mMapStyle` ...) and the application object.
const GP_MAP_STYLE: i32 = -0xb5c; // D_004A2594
const GP_MAP_FE_START: i32 = -0xb58; // D_004A2598
const GP_MAP_STATE: i32 = -0xb54; // D_004A259C
const GP_SELECTED_EVENT: i32 = -0xb50; // D_004A25A0
const GP_PEAK: i32 = -0xb4c; // D_004A25A4
const GP_APP: i32 = -0x848; // D_004A28A8 (SSXApp)

/// The goal tables (`kPeakRaceLocations[3][4]`, `kPeakFreestyleLocations[3][5]`,
/// `kPeakFreerideLocations[3][8]`, each entry `0x6c` bytes).
const PEAK_RACE_LOCATIONS: u32 = 0x0047_81d0;

// Callees shared by several functions (the register-level code this unit still calls).
const STR_HASH: u32 = 0x0031_7670; // GetHashValue32(string)
const FIND_OBJECT: u32 = 0x0039_d860; // cUIScreen_getObjectByHashName(screen, hash)
const HIDE_OBJECT: u32 = 0x0039_e8b8; // cUIState_hideObjSafe(state, name)
const SHOW_OBJECT: u32 = 0x0039_e948; // cUIState_showObjSafe(state, name)
const SPRINTF: u32 = 0x0041_7828;
const STRCMP: u32 = 0x0041_65a8;
const SET_TEXT_ID: u32 = 0x003a_1000; // cUIText_setUnicodeStringByID(text, id)
const SET_ASCII: u32 = 0x003a_0c50; // cUIText_setAsciiString(text, string)
const SET_WIDE: u32 = 0x003a_0e90; // cUIText_setUnicodeString(text, wide)
const GET_LIBRARY: u32 = 0x0014_dc80; // cBE_getBE()
const GET_INTERFACE: u32 = 0x0014_dd58; // cBE_getInterface(be, kind)

/// `GetHashValue32(string)` then `cUIScreen_getObjectByHashName(this->mpScreen, hash)`: the
/// screen is read after the hash call, as the old bodies did.
fn find_named(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
    let hash = call(c, STR_HASH, &[name as u64])?;
    let screen = rd(c, this, map::SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

/// `cUIState_hideObjSafe(this->mpUIState, name)`: the state is read before each call.
fn hide(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
    let state = rd(c, this, map::UI_STATE);
    call(c, HIDE_OBJECT, &[state, name as u64])
}

/// `cUIState_showObjSafe(this->mpUIState, name)`: the state is read before each call.
fn show(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
    let state = rd(c, this, map::UI_STATE);
    call(c, SHOW_OBJECT, &[state, name as u64])
}

// ---------------------------------------------------------------------------------------------
// The small functions of the family: create/destroy, focus and transition hooks, the event
// predicates, the unlock flags, the per-frame update and input hooks, the map picture, the
// transport popup and the two colour setters.

pub mod small {
    use super::*;

    // Same-unit entries (called by address so the call logs match).
    const INIT_PEAK_LOCKS: u32 = 0x0020_1750;
    const RESET_FLAGS: u32 = 0x0020_1720;
    const UPDATE_MODE_PANELS: u32 = 0x0020_2ad8;
    const LOAD_MAP_IMAGE: u32 = 0x0020_3990;
    const UPDATE_CONFIRM_POPUP: u32 = 0x0020_3a58;
    const REFRESH_PEAK_LIST: u32 = 0x0020_3d40;
    const REFRESH_PEAK_GOALS: u32 = 0x0020_5098;
    const REFRESH_EVENT_LIST: u32 = 0x0020_7430;
    const SETUP_PEAK_TEXTS: u32 = 0x0020_0de8;
    const SET_MODE: u32 = 0x0020_30a0;
    const SET_MAP_TAB_MODE: u32 = 0x0020_3cb8;

    // Callees outside the unit.
    const PDA_OPEN: u32 = 0x0020_d110; // OVScreenPDATemplate_Open()
    const PDA_CLOSE: u32 = 0x0020_d190; // OVScreenPDATemplate_Close()
    const FIND_FREE_SLOT: u32 = 0x001a_3bf0; // FEAsyncManager_FindFreeSlot(mgr)
    const ASYNC_CANCEL: u32 = 0x001a_38c0; // FEAsyncManager_Cancel(mgr, file)
    const ASYNC_REQUEST_TEXTURE: u32 = 0x001a_36e8; // (mgr, file, 1)
    const ASYNC_REQUEST_PEAK: u32 = 0x001a_3768; // (mgr, peak, file, 1)
    const ASYNC_GET_STATE: u32 = 0x001a_39c0; // (mgr, file, 2)
    const AUDIO_INSTANCE: u32 = 0x0028_b180;
    const ENTER_MAP_SCREEN: u32 = 0x0028_f5b8;
    const LEAVE_MAP_SCREEN: u32 = 0x0028_f678;
    const SET_SELECTION: u32 = 0x0039_b960; // UIMenu_SetSelection(menu, index)
    const GET_TRACK_INFO: u32 = 0x0014_4bc0;
    const RIDER_CHARACTER: u32 = 0x0014_a080; // BE_GetRiderCharacter(0)
    const IS_RIVAL_EVENT_LOCKED: u32 = 0x0014_64d0;
    const IS_EVENT_LOCKED: u32 = 0x0014_6a70;
    const GET_TRACK_MEDAL: u32 = 0x0015_8910;
    const CHARACTER_BY_SLOT: u32 = 0x0014_7488;
    const PEAK_LOCKED_MP: u32 = 0x0014_5f90;
    const PEAK_LOCKED: u32 = 0x0014_6008;

    // Widget virtual slots (byte offsets into the table behind `+8`).
    const SET_STATIC: u32 = 0x40;
    const SET_VISIBLE: u32 = 0x48;
    const SET_COLOUR: u32 = 0x58;
    /// `cUIInput::isUp` / `isDown`.
    const INPUT_IS_UP: u32 = 0x88;
    const INPUT_IS_DOWN: u32 = 0x90;

    // Strings (the image's `.rodata`; the quoted text is what the bytes spell).
    const STR_MAP_PIC: u32 = 0x004a_25a8; // "MapPic"
    const STR_MAPTAB: u32 = 0x004a_25b0; // "maptab"
    const STR_PDAART: u32 = 0x004a_25b8; // "pdaart"
    const STR_FEART: u32 = 0x004a_25c0; // "feart"
    const STR_PDAXBB: u32 = 0x004a_25c8; // "pdaxbb"
    const STR_PDANGCB: u32 = 0x004a_25d0; // "pdangcb"
    const STR_PEAKNO: u32 = 0x004a_25d8; // "PEAKno"
    const STR_FEMAPTAB_BACK: u32 = 0x0047_04c8; // "femaptab back"
    const STR_PDATITLE: u32 = 0x0047_04d8; // "pdatitle"
    const STR_PDABUTTONS: u32 = 0x0047_04e8; // "pdabuttons"
    const STR_LOCKTAB1: u32 = 0x0047_04f8; // "locktab1"
    const STR_LOCKTAB2: u32 = 0x0047_0508; // "locktab2"
    const STR_TITLE_TITLE: u32 = 0x0047_0518; // "title_title"
    const STR_PDABTEXT2: u32 = 0x0047_0528; // "pdabtext2"
    const STR_PDAPS2TRI: u32 = 0x0047_0538; // "pdaps2tri"
    const STR_PDAPEAKNO_BACK: u32 = 0x0047_0548; // "pdaPEAKno back"
    const STR_FEPEAKNO_BACK: u32 = 0x0047_0558; // "fePEAKno back"
    const STR_SP_GAMEINFO: u32 = 0x0047_0568; // "SP_GameInfo"
    const STR_HELPTEXT: u32 = 0x0047_0578; // "HelpText"
    const STR_PEAK1OUTLINE: u32 = 0x0047_0588; // "peak1outline"
    const STR_PEAK2OUTLINE: u32 = 0x0047_0598; // "peak2outline"
    const STR_PEAK3OUTLINE: u32 = 0x0047_05a8; // "peak3outline   "
    const STR_P1_HERE: u32 = 0x0047_05b8; // "P1you are here"
    const STR_P2_HERE: u32 = 0x0047_05c8; // "P2you are here"
    const STR_P3_HERE: u32 = 0x0047_05d8; // "P3you are here"
    const STR_SP_INFODATATITLE: u32 = 0x0047_05e8; // "SP_InfoDataTitle"
    const STR_SP_PEAKLIST: u32 = 0x0047_0600; // "SP_PeakList"
    const STR_INDICATORS: u32 = 0x0047_07a0; // "Indicators"
    const STR_YOU_ARE_HERE_FMT: u32 = 0x0047_07b0; // "P%dyou are here"
    const STR_CONFIRM_MENU: u32 = 0x0047_0a20; // "ConfirmMenu"
    const STR_CONFIRM_POPUP: u32 = 0x0047_0a60; // "ConfirmPopup"
    const STR_P2_TRANSPORT_NOW: u32 = 0x0047_0a70; // "P2_TransportNow"
    const STR_KT_GO_PEAK_NOW: u32 = 0x0047_0a80; // "kT_OVRCMNGoPeakNow"
    const STR_KT_MAP_TRANS_AREA: u32 = 0x0047_0a98; // "kT_MAPTransArea"
    const STR_KT_CMN_YES: u32 = 0x0047_0aa8; // "kT_CMNYes"
    const STR_MAPTAB_TEXT: u32 = 0x0047_0ab8; // "maptab text"
    const STR_KT_SHOW_MAP: u32 = 0x0047_0ac8; // "kT_BTNShowMap"
    const STR_KT_SHOW_INFO: u32 = 0x0047_0ad8; // "kT_BTNShowInfo"
    const STR_CONFIRM_MENU_YES: u32 = 0x0047_06b8; // "ConfirmMenu_Yes"
    const STR_CONFIRM_MENU_NO: u32 = 0x0047_06c8; // "ConfirmMenu_No"
    const STR_CONFIRM_MENU_NO_X: u32 = 0x0047_0700; // "ConfirmMenu_No_x"
    const STR_KT_BTN_OK: u32 = 0x0046_faa0; // "kT_BTNOK"
    const STR_POPUP1: u32 = 0x004a_2638; // "Popup1"
    const STR_POPUP2: u32 = 0x004a_2640; // "Popup2"

    /// `widget->setVisible(flag)`: slot 0x48; the widget stays live in `a2`.
    fn set_visible(c: &mut Cpu, widget: u64, flag: u64) -> R<u64> {
        wcall(c, widget, SET_VISIBLE, &[flag, widget])
    }

    /// `(isUp)`-style style tests of the old body: `mMapStyle` is an unsigned compare of a
    /// sign-extended word.
    fn style_below_pause(style: u64) -> bool {
        style < 2
    }

    // -----------------------------------------------------------------------------------------
    // EventSelect_Init (cUITemplate_MAP::onCreateScreen(screen, owner))

    /// Stores the screen and owner, opens the PDA template for the select-peak-event-in-the-
    /// back-end and the transport styles, clears the map state unless this is the front-end start
    /// of style 0, resets the popup/picture fields, looks the `MapPic` widget up and hides it,
    /// runs the unlock/layout/picture/popup/peak-info setup and finally hides (or shows) the named
    /// widgets of the owner screen, which ones depending on the style.
    pub fn init(c: &mut Cpu, this: u64, screen: u64, owner: u64) -> R<u64> {
        let style = gpw(c, GP_MAP_STYLE);
        wr(c, this, map::UI_STATE, owner);
        wr(c, this, map::SCREEN, screen);
        if style == 1 || style == 3 || style == 4 {
            call(c, PDA_OPEN, &[])?;
        }
        let style = gpw(c, GP_MAP_STYLE);
        if style != 0 {
            gp_set(c, GP_MAP_STATE, 0);
        } else if gpw(c, GP_MAP_FE_START) == 0 {
            gp_set(c, GP_MAP_STATE, 0);
        }
        call(c, SET_MAP_TAB_MODE, &[this, 0])?;
        let app = gpw(c, GP_APP);
        wr(c, this, map::POPUP_ACTIVE, 0);
        wr(c, this, map::POPUP_TYPE, u64::MAX);
        let manager = rd(c, app, 0x11c);
        let file = call(c, FIND_FREE_SLOT, &[manager])?;
        wr(c, this, map::PIC_TYPE, 0);
        wr(c, this, map::ASYNC_FILE, file);
        let icon = find_named(c, this, STR_MAP_PIC)?;
        wr(c, this, map::MAP_ICON, icon);
        if icon != 0 {
            set_visible(c, icon, 0)?;
        }
        wr(c, this, map::EXITING, 0);
        call(c, INIT_PEAK_LOCKS, &[this])?;
        call(c, RESET_FLAGS, &[this])?;
        call(c, UPDATE_MODE_PANELS, &[this])?;
        call(c, LOAD_MAP_IMAGE, &[this])?;
        call(c, UPDATE_CONFIRM_POPUP, &[this])?;
        let mut style = gpw(c, GP_MAP_STYLE);
        if !style_below_pause(style) {
            call(c, REFRESH_PEAK_LIST, &[this])?;
            style = gpw(c, GP_MAP_STYLE);
        }
        if style_below_pause(style) {
            hide(c, this, STR_FEMAPTAB_BACK)?;
            hide(c, this, STR_MAPTAB)?;
            style = gpw(c, GP_MAP_STYLE);
            if style == 0 {
                hide(c, this, STR_PDAART)?;
            } else {
                hide(c, this, STR_PDATITLE)?;
                hide(c, this, STR_PDABUTTONS)?;
                hide(c, this, STR_LOCKTAB1)?;
                hide(c, this, STR_LOCKTAB2)?;
            }
            style = gpw(c, GP_MAP_STYLE);
        } else {
            hide(c, this, STR_FEART)?;
            show(c, this, STR_TITLE_TITLE)?;
            style = gpw(c, GP_MAP_STYLE);
        }
        if style == 4 {
            hide(c, this, STR_PDABTEXT2)?;
            hide(c, this, STR_PDAPS2TRI)?;
            hide(c, this, STR_PDAXBB)?;
            hide(c, this, STR_PDANGCB)?;
        }
        hide(c, this, STR_PEAKNO)?;
        hide(c, this, STR_PDAPEAKNO_BACK)?;
        hide(c, this, STR_FEPEAKNO_BACK)?;
        hide(c, this, STR_SP_GAMEINFO)?;
        hide(c, this, STR_HELPTEXT)?;
        hide(c, this, STR_PEAK1OUTLINE)?;
        hide(c, this, STR_PEAK2OUTLINE)?;
        hide(c, this, STR_PEAK3OUTLINE)?;
        hide(c, this, STR_P1_HERE)?;
        hide(c, this, STR_P2_HERE)?;
        hide(c, this, STR_P3_HERE)?;
        hide(c, this, STR_SP_INFODATATITLE)
    }

    // -----------------------------------------------------------------------------------------
    // EventSelect_OnWidgetCreated (onWidgetCreate(widget))

    /// Preselects the peak list: entry 2, or for styles from 2 up `2 - peak` of the current race
    /// location (the old body masks the result to a byte).
    pub fn on_widget_created(c: &mut Cpu, _this: u64, widget: u64) -> R<u64> {
        let library = call(c, GET_LIBRARY, &[])?;
        let race = call(c, GET_INTERFACE, &[library, 0])?;
        let name = rd(c, widget, 0x38);
        let hash = call(c, STR_HASH, &[STR_SP_PEAKLIST as u64])?;
        if name != hash {
            return Ok(hash);
        }
        let style = gpw(c, GP_MAP_STYLE);
        if style_below_pause(style) {
            return call(c, SET_SELECTION, &[widget, 2]);
        }
        let location = call(c, GET_TRACK_INFO, &[race])?;
        let peak = c.lbu(at(location, 0x54));
        let index = sx(2u32.wrapping_sub(peak as u32)) & 0xff;
        call(c, SET_SELECTION, &[widget, index])
    }

    // -----------------------------------------------------------------------------------------
    // EventSelect_TransitionIn (onGainTransition(on)), OnActivate (onGainFocus),
    // Shutdown (onDestroyScreen)

    /// With `on` set: focus mode for the current map state, the menu texts, the location panel and
    /// the info toggle; answers 0.
    pub fn transition_in(c: &mut Cpu, this: u64, on: u64) -> R<u64> {
        if on != 0 {
            let state = gpw(c, GP_MAP_STATE);
            call(c, SET_MODE, &[this, state])?;
            call(c, SETUP_PEAK_TEXTS, &[this])?;
            call(c, REFRESH_EVENT_LIST, &[this])?;
            let show_info = rd(c, this, map::SHOW_INFO);
            call(c, SET_MAP_TAB_MODE, &[this, show_info])?;
        }
        Ok(0)
    }

    /// Restores the menu focus for the map state and tells the audio system the map is up.
    pub fn on_activate(c: &mut Cpu, this: u64) -> R<u64> {
        let state = gpw(c, GP_MAP_STATE);
        call(c, SET_MODE, &[this, state])?;
        let audio = call(c, AUDIO_INSTANCE, &[])?;
        call(c, ENTER_MAP_SCREEN, &[audio])
    }

    /// Unloads the map picture, closes the PDA template for the styles that opened it and tells the
    /// audio system the map is gone.
    pub fn shutdown(c: &mut Cpu, this: u64) -> R<u64> {
        let app = gpw(c, GP_APP);
        let manager = rd(c, app, 0x11c);
        let file = rd(c, this, map::ASYNC_FILE);
        call(c, ASYNC_CANCEL, &[manager, file])?;
        let style = gpw(c, GP_MAP_STYLE);
        if style == 1 || style == 3 || style == 4 {
            call(c, PDA_CLOSE, &[])?;
        }
        let audio = call(c, AUDIO_INSTANCE, &[])?;
        call(c, LEAVE_MAP_SCREEN, &[audio, 0])
    }

    // -----------------------------------------------------------------------------------------
    // EventSelect_IsEventCompleted (isMapEventCompleted(location, peak)),
    // IsEventUnlocked (isMapEventLocked(kind, peak))

    /// Tells whether the goal's event has been completed by the current character. The location is
    /// taken by value on the PS2 (the caller passes a pointer, the callee copies the `0x6c`
    /// bytes); only the track and the event kind are used. Track `0x17` never completes; rival
    /// time (4) and rival points (5) ask `isEventLocked` for the peak's event (the time events
    /// 6..8 and points events 9..11 per peak 0..2) and answer its negation; every other kind is
    /// completed when `getTrackMedal` answers anything but the whole register `-1`.
    pub fn is_event_completed(c: &mut Cpu, _this: u64, ev: u64, peak: u64) -> R<u64> {
        // The by-value copy (made before the first call).
        let track = rd(c, ev, loc::LOCATION);
        let kind = rd(c, ev, loc::GAME_EVENT);
        let library = call(c, GET_LIBRARY, &[])?;
        let player = call(c, GET_INTERFACE, &[library, 1])?;
        let library = call(c, GET_LIBRARY, &[])?;
        let reward = call(c, GET_INTERFACE, &[library, 0xd])?;
        let character = call(c, RIDER_CHARACTER, &[0])?;
        if track == 0x17 {
            return Ok(0);
        }
        let event = if kind == 4 {
            // x = 6 + (peak == 1) .. 8 when peak == 2.
            let mut x = 6;
            if peak ^ 1 == 0 {
                x = 7;
            }
            if peak ^ 2 == 0 {
                x = 8;
            }
            x
        } else if kind == 5 {
            let mut x = 9;
            if peak ^ 1 == 0 {
                x = 10;
            }
            if peak ^ 2 == 0 {
                x = 11;
            }
            x
        } else {
            let medal = call(c, GET_TRACK_MEDAL, &[reward, 0, character, kind, track])?;
            return Ok((!medal != 0) as u64);
        };
        let character = call(c, RIDER_CHARACTER, &[0])?;
        let locked = call(c, IS_EVENT_LOCKED, &[player, 0, character, event])?;
        Ok(locked ^ 1)
    }

    /// Tells whether a map event is still locked for the current character: nothing is locked
    /// below the pause-map style; rival time (4) and points (5) ask `isRivalEventLocked` (with the
    /// time flag 1 / 0), the time and points peak events (6..11) ask `isEventLocked`, every other
    /// kind is unlocked.
    pub fn is_event_unlocked(c: &mut Cpu, _this: u64, kind: u64, peak: u64) -> R<u64> {
        let library = call(c, GET_LIBRARY, &[])?;
        let player = call(c, GET_INTERFACE, &[library, 1])?;
        let style = gpw(c, GP_MAP_STYLE);
        if style_below_pause(style) {
            return Ok(0);
        }
        if kind == 4 {
            let character = call(c, RIDER_CHARACTER, &[0])?;
            return call(c, IS_RIVAL_EVENT_LOCKED, &[player, 0, character, peak, 1]);
        }
        if kind == 5 {
            let character = call(c, RIDER_CHARACTER, &[0])?;
            return call(c, IS_RIVAL_EVENT_LOCKED, &[player, 0, character, peak, 0]);
        }
        if sx((kind as u32).wrapping_sub(6)) < 6 {
            let character = call(c, RIDER_CHARACTER, &[0])?;
            return call(c, IS_EVENT_LOCKED, &[player, 0, character, kind]);
        }
        Ok(0)
    }

    // -----------------------------------------------------------------------------------------
    // EventSelect_ResetFlags (setupEventUnlock), InitPeakLocks (setupPeakUnlock),
    // HideMapPic (setupScreenExit)

    /// Sets the event unlock flags: the first two events are unlocked, the fourth locked, the
    /// third unlocked from the pause-map style on. Leaves `style < 2` in `v0`.
    pub fn reset_flags(c: &mut Cpu, this: u64) -> u64 {
        let style = gpw(c, GP_MAP_STYLE);
        wr(c, this, map::EVENT_UNLOCKED + 0xc, 0);
        wr(c, this, map::EVENT_UNLOCKED, 1);
        wr(c, this, map::EVENT_UNLOCKED + 4, 1);
        let below = style_below_pause(style);
        wr(c, this, map::EVENT_UNLOCKED + 8, if below { 0 } else { 1 });
        below as u64
    }

    /// Unlocks the three peaks, then locks peaks 2 and 3 when the rider's character (either
    /// player's in a two-player game) has not unlocked them.
    pub fn init_peak_locks(c: &mut Cpu, this: u64) -> R<u64> {
        let library = call(c, GET_LIBRARY, &[])?;
        call(c, GET_INTERFACE, &[library, 0])?;
        let library = call(c, GET_LIBRARY, &[])?;
        let player = call(c, GET_INTERFACE, &[library, 1])?;
        wr(c, this, map::PEAK_UNLOCKED + 8, 1);
        wr(c, this, map::PEAK_UNLOCKED, 1);
        wr(c, this, map::PEAK_UNLOCKED + 4, 1);
        let mut slot = add32(this, map::PEAK_UNLOCKED + 4);
        let mut peak: u64 = 1;
        loop {
            let game_path = c.lb(0x0053_5bc8 + 0x49);
            let locked = if game_path == 2 {
                let character = call(c, CHARACTER_BY_SLOT, &[player, 0, peak])?;
                let first = call(c, PEAK_LOCKED_MP, &[player, 0, character, peak])?;
                if first == 0 {
                    None
                } else {
                    let character = call(c, CHARACTER_BY_SLOT, &[player, 1])?;
                    Some(call(c, PEAK_LOCKED_MP, &[player, 1, character, peak])?)
                }
            } else {
                Some(call(c, PEAK_LOCKED, &[player, 0, peak])?)
            };
            if let Some(locked) = locked
                && locked != 0
            {
                c.sw(slot as u32, 0);
            }
            peak = add32(peak, 1);
            slot = add32(slot, 4);
            if (peak as i64) >= 3 {
                return Ok(0);
            }
        }
    }

    /// Marks the template as leaving: exiting set, the map texture forgotten and the map picture
    /// hidden. Leaves `1` in `v0` when there is no picture, the setter's answer otherwise.
    pub fn hide_map_pic(c: &mut Cpu, this: u64) -> R<u64> {
        wr(c, this, map::EXITING, 1);
        let icon = rd(c, this, map::MAP_ICON);
        wr(c, this, map::TEXTURE_SET, 0);
        if icon == 0 {
            return Ok(1);
        }
        let (receiver, target) = vslot(c, icon, VTABLE, SET_VISIBLE);
        call(c, target, &[receiver, 0, icon])
    }

    // -----------------------------------------------------------------------------------------
    // EventSelect_OnWidgetNotify (onWidgetMenu), HandleInput (onInputBegin), PostInput
    // (onInputAlways)

    /// Menu-event filter: next (6), option (9) and misc (8) answer 0, every other event 0x101.
    pub fn on_widget_notify(_c: &mut Cpu, event: u64) -> u64 {
        if event == 6 || event == 9 || event == 8 {
            0
        } else {
            0x101
        }
    }

    /// The input hook lets the input through unhandled.
    pub fn handle_input(_c: &mut Cpu) -> u64 {
        0
    }

    /// On up/down input refreshes the panels of the current map state (peak list and layout, goals
    /// and layout, or the location list); without either answers the state it read.
    pub fn post_input(c: &mut Cpu, this: u64, input: u64) -> R<u64> {
        let up = vcall(c, input, VTABLE, INPUT_IS_UP, &[input])?;
        let mut state0 = gpw(c, GP_MAP_STATE);
        if up == 0 {
            let down = vcall(c, input, VTABLE, INPUT_IS_DOWN, &[])?;
            state0 = gpw(c, GP_MAP_STATE);
            if down == 0 {
                return Ok(state0);
            }
        }
        let mut state = gpw(c, GP_MAP_STATE);
        if state0 == 0 {
            call(c, REFRESH_PEAK_LIST, &[this])?;
            call(c, UPDATE_MODE_PANELS, &[this])?;
            state = gpw(c, GP_MAP_STATE);
        }
        let goals = state == 1;
        state = gpw(c, GP_MAP_STATE);
        if goals {
            call(c, REFRESH_PEAK_GOALS, &[this])?;
            call(c, UPDATE_MODE_PANELS, &[this])?;
            state = gpw(c, GP_MAP_STATE);
        }
        if state != 2 {
            return Ok(2);
        }
        call(c, REFRESH_EVENT_LIST, &[this])
    }

    // -----------------------------------------------------------------------------------------
    // EventSelect_Update (onUpdate)

    /// Fades the map picture in once its file has loaded (and shows the peak outlines or the
    /// indicators), shows the "you are here" marker of the current peak on the peak list, and
    /// binds the loaded texture to the picture. Leaves the last `v0` of the old body.
    pub fn update(c: &mut Cpu, this: u64) -> R<u64> {
        use crate::ps2f::FpuF32;
        let library = call(c, GET_LIBRARY, &[])?;
        let race = call(c, GET_INTERFACE, &[library, 0])?;
        let mut v0;
        if rd(c, this, map::TEXTURE_SET) == 0 {
            wr(c, this, map::PIC_ALPHA, 0);
            let icon = rd(c, this, map::MAP_ICON);
            let (receiver, target) = vslot(c, icon, VTABLE, SET_VISIBLE);
            call(c, target, &[receiver, 0, icon])?;
            if gpw(c, GP_MAP_STATE) != 0 {
                hide(c, this, STR_INDICATORS)?;
            } else {
                hide(c, this, STR_PEAK1OUTLINE)?;
                hide(c, this, STR_PEAK2OUTLINE)?;
                hide(c, this, STR_PEAK3OUTLINE)?;
            }
            v0 = rd(c, this, map::EXITING);
        } else {
            let alpha = FpuF32(c.lw(at(this, map::PIC_ALPHA)) as u32);
            if alpha.lt(FpuF32(0x3f80_0000)) {
                let step = FpuF32(gpw(c, -0x5530) as u32);
                let alpha = alpha + step;
                c.sw(at(this, map::PIC_ALPHA), alpha.0 as u64);
            }
            let icon = rd(c, this, map::MAP_ICON);
            let alpha_bits = c.lw(at(this, map::PIC_ALPHA));
            let table = rd(c, icon, VTABLE) as u32;
            let delta = c.lh(table.wrapping_add(SET_COLOUR));
            let target = c.lw(table.wrapping_add(SET_COLOUR + 4));
            lend(c, 0x10, |c, colour| -> R<_> {
                copy_bytes(c, colour, at(icon, 0x1c), 0x10);
                c.sw(colour, alpha_bits);
                call(
                    c,
                    target as u32,
                    &[
                        sx((icon as u32).wrapping_add(delta as u32)),
                        colour as u64,
                        target,
                    ],
                )?;
                Ok(())
            })?;
            let icon = rd(c, this, map::MAP_ICON);
            let (receiver, target) = vslot(c, icon, VTABLE, SET_VISIBLE);
            call(c, target, &[receiver, 1, 0, icon])?;
            if gpw(c, GP_MAP_STATE) != 0 {
                show(c, this, STR_INDICATORS)?;
            } else {
                show(c, this, STR_PEAK1OUTLINE)?;
                show(c, this, STR_PEAK2OUTLINE)?;
                show(c, this, STR_PEAK3OUTLINE)?;
            }
            v0 = rd(c, this, map::EXITING);
        }
        if v0 != 0 {
            return Ok(v0);
        }
        let mut peak: u64 = 0;
        loop {
            lend(c, 0x20, |c, name| -> R<_> {
                call(
                    c,
                    SPRINTF,
                    &[name as u64, STR_YOU_ARE_HERE_FMT as u64, add32(peak, 1)],
                )?;
                let mut visible = rd(c, this, map::TEXTURE_SET) != 0;
                if visible {
                    visible = gpw(c, GP_MAP_STATE) == 0;
                }
                if visible {
                    let location = call(c, GET_TRACK_INFO, &[race])?;
                    let segment = rd(c, location, 0x54);
                    visible = peak == segment;
                }
                if visible {
                    visible = rd(c, this, map::SHOW_INFO) == 0;
                }
                if visible {
                    visible = !style_below_pause(gpw(c, GP_MAP_STYLE));
                }
                if visible {
                    let state = rd(c, this, map::UI_STATE);
                    call(c, SHOW_OBJECT, &[state, name as u64])?;
                } else {
                    let state = rd(c, this, map::UI_STATE);
                    call(c, HIDE_OBJECT, &[state, name as u64])?;
                }
                Ok(())
            })?;
            peak = add32(peak, 1);
            if (peak as i64) >= 3 {
                break;
            }
        }
        let app = gpw(c, GP_APP);
        let manager = rd(c, app, 0x11c);
        let file = rd(c, this, map::ASYNC_FILE);
        // `a2` still holds the loop counter plus one (4 after the last round).
        v0 = call(c, ASYNC_GET_STATE, &[manager, file, add32(peak, 1)])?;
        if v0 != 3 {
            return Ok(v0);
        }
        v0 = rd(c, this, map::TEXTURE_SET);
        if v0 != 0 {
            return Ok(v0);
        }
        let icon = rd(c, this, map::MAP_ICON);
        if icon == 0 {
            return Ok(v0);
        }
        let file = rd(c, this, map::ASYNC_FILE);
        let offset = sx((file as u32 as i32).wrapping_mul(0x11c) as u32);
        let entry = add32(offset, manager as u32);
        let texture = fe_async_manager_texture_id(c, manager, file);
        wr(c, icon, 0x7c, 0);
        wr(c, icon, 0x78, texture);
        wr(c, this, map::TEXTURE_SET, 1);
        wr(c, this, map::PIC_ALPHA, 0);
        Ok(entry)
    }

    // -----------------------------------------------------------------------------------------
    // EventSelect_LoadMapImage (setupMapPic), SetMapTabMode (setShowInfo)

    /// Requests the map picture for the current state: the three-peak picture on the peak list,
    /// else the current peak's; nothing when that picture is already loaded.
    pub fn load_map_image(c: &mut Cpu, this: u64) -> R<u64> {
        let app = gpw(c, GP_APP);
        let state = gpw(c, GP_MAP_STATE);
        let manager = rd(c, app, 0x11c);
        if state == 0 {
            let picture = rd(c, this, map::PIC_TYPE);
            if picture == 1 {
                return Ok(picture);
            }
            let file = rd(c, this, map::ASYNC_FILE);
            call(c, ASYNC_CANCEL, &[manager, file])?;
            let file = rd(c, this, map::ASYNC_FILE);
            let requested = call(c, ASYNC_REQUEST_TEXTURE, &[manager, file, 1])?;
            wr(c, this, map::PIC_TYPE, 1);
            wr(c, this, map::TEXTURE_SET, 0);
            return Ok(requested);
        }
        if (state as i64) < 0 {
            return Ok(((state as i64) < 3) as u64);
        }
        let peak = gpw(c, GP_PEAK);
        if (state as i64) >= 3 {
            return Ok(peak);
        }
        let picture = rd(c, this, map::PIC_TYPE);
        let wanted = add32(peak, 2);
        if picture == wanted {
            return Ok(wanted);
        }
        let file = rd(c, this, map::ASYNC_FILE);
        call(c, ASYNC_CANCEL, &[manager, file])?;
        let peak = gpw(c, GP_PEAK);
        let file = rd(c, this, map::ASYNC_FILE);
        call(c, ASYNC_REQUEST_PEAK, &[manager, peak, file, 1])?;
        let peak = gpw(c, GP_PEAK);
        wr(c, this, map::TEXTURE_SET, 0);
        let wanted = add32(peak, 2);
        wr(c, this, map::PIC_TYPE, wanted);
        Ok(wanted)
    }

    /// Stores the info flag and labels the tab button the other way round ("show map" when info
    /// is up, "show info" otherwise).
    pub fn set_map_tab_mode(c: &mut Cpu, this: u64, show: u64) -> R<u64> {
        wr(c, this, map::SHOW_INFO, show);
        // The first hash call still has `a1 = show` (the entry word).
        let hash = call(c, STR_HASH, &[STR_MAPTAB_TEXT as u64, show])?;
        let screen = rd(c, this, map::SCREEN);
        let text = call(c, FIND_OBJECT, &[screen, hash])?;
        let label = if rd(c, this, map::SHOW_INFO) == 0 {
            STR_KT_SHOW_INFO
        } else {
            STR_KT_SHOW_MAP
        };
        let id = call(c, STR_HASH, &[label as u64])?;
        call(c, SET_TEXT_ID, &[text, id])
    }

    // -----------------------------------------------------------------------------------------
    // EventSelect_UpdateConfirmPopup (setupPopup)

    /// Shows or hides the transport confirm popup, sets its text and buttons: "go to peak now" on
    /// the peak list, "transport to area" otherwise; a one-button popup (type 1) shows OK and hides
    /// No, otherwise Yes and No.
    pub fn update_confirm_popup(c: &mut Cpu, this: u64) -> R<u64> {
        if rd(c, this, map::POPUP_ACTIVE) == 0 {
            hide(c, this, STR_CONFIRM_POPUP)?;
            return show(c, this, STR_MAPTAB);
        }
        show(c, this, STR_CONFIRM_POPUP)?;
        let menu = find_named(c, this, STR_CONFIRM_MENU)?;
        if menu != 0 {
            call(c, SET_SELECTION, &[menu, 0])?;
        }
        if rd(c, this, map::POPUP_ACTIVE) != 0 {
            hide(c, this, STR_POPUP1)?;
            show(c, this, STR_POPUP2)?;
            hide(c, this, STR_MAPTAB)?;
            let text = find_named(c, this, STR_P2_TRANSPORT_NOW)?;
            let label = if gpw(c, GP_MAP_STATE) == 0 {
                STR_KT_GO_PEAK_NOW
            } else {
                STR_KT_MAP_TRANS_AREA
            };
            if text != 0 {
                let id = call(c, STR_HASH, &[label as u64])?;
                call(c, SET_TEXT_ID, &[text, id])?;
            }
        }
        hide(c, this, STR_CONFIRM_MENU_NO_X)?;
        let yes = find_named(c, this, STR_CONFIRM_MENU_YES)?;
        let no = find_named(c, this, STR_CONFIRM_MENU_NO)?;
        if rd(c, this, map::POPUP_TYPE) == 1 {
            if yes != 0 {
                let id = call(c, STR_HASH, &[STR_KT_BTN_OK as u64])?;
                call(c, SET_TEXT_ID, &[yes, id])?;
            }
            if no != 0 {
                wcall(c, no, SET_VISIBLE, &[0])?;
                wcall(c, no, SET_STATIC, &[1])?;
            }
            hide(c, this, STR_CONFIRM_MENU_NO)
        } else {
            if yes != 0 {
                let id = call(c, STR_HASH, &[STR_KT_CMN_YES as u64])?;
                call(c, SET_TEXT_ID, &[yes, id])?;
            }
            if no != 0 {
                wcall(c, no, SET_VISIBLE, &[1])?;
                wcall(c, no, SET_STATIC, &[0])?;
            }
            show(c, this, STR_CONFIRM_MENU_NO)
        }
    }

    // -----------------------------------------------------------------------------------------
    // EventSelect_SetHighlightColor / SetUnlockedColor (setWidgetHiliteColor / UnHiliteColor)

    /// Colour a highlighted map entry: unlocked or locked highlight (`kMAPCOLOR_HIGHLIGHTED`
    /// `0x4c8b38`, `kMAPCOLOR_HIGHLIGHTED_LOCKED` `0x4c8b28`). Nothing (and `v0` untouched) for a
    /// null widget.
    pub fn set_highlight_color(c: &mut Cpu, _this: u64, widget: u64, on: u64) -> R<Option<u64>> {
        if widget == 0 {
            return Ok(None);
        }
        let colour: u64 = if on != 0 { 0x004c_8b38 } else { 0x004c_8b28 };
        Ok(Some(wcall(c, widget, SET_COLOUR, &[colour, on, widget])?))
    }

    /// Colour an unhighlighted map entry: `kMAPCOLOR_REGULAR` (`0x4c8b58`) or
    /// `kMAPCOLOR_REGULAR_LOCKED` (`0x4c8b48`). Nothing (and `v0` untouched) for a null widget.
    pub fn set_unlocked_color(c: &mut Cpu, _this: u64, widget: u64, on: u64) -> R<Option<u64>> {
        if widget == 0 {
            return Ok(None);
        }
        let colour: u64 = if on != 0 { 0x004c_8b58 } else { 0x004c_8b48 };
        Ok(Some(wcall(c, widget, SET_COLOUR, &[colour, on, widget])?))
    }

    // Adapters.
    pub fn init_a(c: &mut Cpu) {
        adapt(c, init_a_entry)
    }

    fn init_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        let screen = a.d(1);
        let owner = a.d(2);
        Ok(Out::raw(init(c, this, screen, owner)?))
    }

    pub fn on_widget_created_a(c: &mut Cpu) {
        adapt(c, on_widget_created_a_entry)
    }

    fn on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        let widget = a.d(1);
        Ok(Out::raw(on_widget_created(c, this, widget)?))
    }

    pub fn transition_in_a(c: &mut Cpu) {
        adapt(c, transition_in_a_entry)
    }

    fn transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        let on = a.d(1);
        Ok(Out::raw(transition_in(c, this, on)?))
    }

    pub fn on_activate_a(c: &mut Cpu) {
        adapt(c, on_activate_a_entry)
    }

    fn on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(on_activate(c, this)?))
    }

    pub fn shutdown_a(c: &mut Cpu) {
        adapt(c, shutdown_a_entry)
    }

    fn shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(shutdown(c, this)?))
    }

    pub fn is_event_completed_a(c: &mut Cpu) {
        adapt(c, is_event_completed_a_entry)
    }

    fn is_event_completed_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        let ev = a.d(1);
        let peak = a.d(2);
        Ok(Out::raw(is_event_completed(c, this, ev, peak)?))
    }

    pub fn is_event_unlocked_a(c: &mut Cpu) {
        adapt(c, is_event_unlocked_a_entry)
    }

    fn is_event_unlocked_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        let kind = a.d(1);
        let peak = a.d(2);
        Ok(Out::raw(is_event_unlocked(c, this, kind, peak)?))
    }

    pub fn reset_flags_a(c: &mut Cpu) {
        adapt(c, reset_flags_a_entry)
    }

    fn reset_flags_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(reset_flags(c, this)))
    }

    pub fn init_peak_locks_a(c: &mut Cpu) {
        adapt(c, init_peak_locks_a_entry)
    }

    fn init_peak_locks_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(init_peak_locks(c, this)?))
    }

    pub fn hide_map_pic_a(c: &mut Cpu) {
        adapt(c, hide_map_pic_a_entry)
    }

    fn hide_map_pic_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(hide_map_pic(c, this)?))
    }

    pub fn on_widget_notify_a(c: &mut Cpu) {
        adapt(c, on_widget_notify_a_entry)
    }

    fn on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let event = a.d(2);
        Ok(Out::raw(on_widget_notify(c, event)))
    }

    pub fn handle_input_a(c: &mut Cpu) {
        adapt(c, handle_input_a_entry)
    }

    fn handle_input_a_entry(c: &mut Cpu, _: &Args) -> Done {
        Ok(Out::raw(handle_input(c)))
    }

    pub fn post_input_a(c: &mut Cpu) {
        adapt(c, post_input_a_entry)
    }

    fn post_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        let input = a.d(1);
        Ok(Out::raw(post_input(c, this, input)?))
    }

    pub fn update_a(c: &mut Cpu) {
        adapt(c, update_a_entry)
    }

    fn update_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(update(c, this)?))
    }

    pub fn load_map_image_a(c: &mut Cpu) {
        adapt(c, load_map_image_a_entry)
    }

    fn load_map_image_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(load_map_image(c, this)?))
    }

    pub fn set_map_tab_mode_a(c: &mut Cpu) {
        adapt(c, set_map_tab_mode_a_entry)
    }

    fn set_map_tab_mode_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        let show = a.d(1);
        Ok(Out::raw(set_map_tab_mode(c, this, show)?))
    }

    pub fn update_confirm_popup_a(c: &mut Cpu) {
        adapt(c, update_confirm_popup_a_entry)
    }

    fn update_confirm_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(update_confirm_popup(c, this)?))
    }

    pub fn set_highlight_color_a(c: &mut Cpu) {
        adapt(c, set_highlight_color_a_entry)
    }

    fn set_highlight_color_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        let widget = a.d(1);
        let on = a.d(2);
        Ok(set_highlight_color(c, this, widget, on)?.map_or(Out::VOID, Out::raw))
    }

    pub fn set_unlocked_color_a(c: &mut Cpu) {
        adapt(c, set_unlocked_color_a_entry)
    }

    fn set_unlocked_color_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        let widget = a.d(1);
        let on = a.d(2);
        Ok(set_unlocked_color(c, this, widget, on)?.map_or(Out::VOID, Out::raw))
    }

    /// This part's entries (address, adapter, name).
    pub const ENTRIES: &[(u32, GuestFn, &str)] = &[
        (0x0020_0700, init_a, "EventSelect_Init"),
        (
            0x0020_09d0,
            on_widget_created_a,
            "EventSelect_OnWidgetCreated",
        ),
        (0x0020_0a70, transition_in_a, "EventSelect_TransitionIn"),
        (0x0020_0ac0, on_activate_a, "EventSelect_OnActivate"),
        (0x0020_0af0, shutdown_a, "EventSelect_Shutdown"),
        (
            0x0020_0b50,
            is_event_completed_a,
            "EventSelect_IsEventCompleted",
        ),
        (
            0x0020_0d00,
            is_event_unlocked_a,
            "EventSelect_IsEventUnlocked",
        ),
        (0x0020_1720, reset_flags_a, "EventSelect_ResetFlags"),
        (0x0020_1750, init_peak_locks_a, "EventSelect_InitPeakLocks"),
        (0x0020_1868, hide_map_pic_a, "EventSelect_HideMapPic"),
        (
            0x0020_2738,
            on_widget_notify_a,
            "EventSelect_OnWidgetNotify",
        ),
        (0x0020_2768, handle_input_a, "EventSelect_HandleInput"),
        (0x0020_2770, post_input_a, "EventSelect_PostInput"),
        (0x0020_2828, update_a, "EventSelect_Update"),
        (0x0020_3990, load_map_image_a, "EventSelect_LoadMapImage"),
        (
            0x0020_3a58,
            update_confirm_popup_a,
            "EventSelect_UpdateConfirmPopup",
        ),
        (0x0020_3cb8, set_map_tab_mode_a, "EventSelect_SetMapTabMode"),
        (
            0x0020_83d8,
            set_highlight_color_a,
            "EventSelect_SetHighlightColor",
        ),
        (
            0x0020_8438,
            set_unlocked_color_a,
            "EventSelect_SetUnlockedColor",
        ),
    ];
}

// ---------------------------------------------------------------------------------------------
// EventSelect_SetupPeakTexts (0x00200de8, `cUITemplate_MAP::setupMenus`).

pub mod peaktexts {
    use super::*;

    // Callees (register-level code or same-unit functions: always called by address).
    const IS_EVENT_COMPLETED: u32 = 0x0020_0b50; // EventSelect_IsEventCompleted(this, goal*, peak)
    const IS_EVENT_UNLOCKED: u32 = 0x0020_0d00; // EventSelect_IsEventUnlocked(this, gameEvent, peak)
    const SET_UNLOCKED_COLOR: u32 = 0x0020_8438; // EventSelect_SetUnlockedColor(this, widget, flag)
    const GET_TRACK_NAME: u32 = 0x0014_4c60; // BENewRaceInt_GetTrackNameByIndex(iface, location)
    const UI_FROM_ASCII: u32 = 0x002c_2540; // UStr_FromAscii_2(wide, ascii)
    const UI_SPRINTF: u32 = 0x002c_26d0; // UStr_Sprintf(wide, wide fmt, ...)
    const EVENT_NAME_TEXT: u32 = 0x001f_d190; // FE_GetEventNameText(gameEvent) -> wide string

    // Widget fields and virtual slots (byte offsets into the table behind `+8`).
    const MISC_DATA: u32 = 0x18; // cUIObject::miscData (setMiscData)
    const SLOT_SET_STATIC: u32 = 0x40; // { i16 delta; u32 fn at +4 }: setStatic(flag)
    const SLOT_SET_VISIBLE: u32 = 0x48; // setVisible(flag)
    const SLOT_SET_COLOUR: u32 = 0x58; // setColour(tARGB*)

    // Strings in the image (name hashes and sprintf formats).
    const STR_PEAK3: u32 = 0x004a_25e0; // "Peak3"
    const STR_PEAK2: u32 = 0x004a_25e8; // "Peak2"
    const STR_PEAK1: u32 = 0x004a_25f0; // "Peak1"
    const STR_MOUNTAIN: u32 = 0x0047_0610; // "Mountain"
    const FMT_RACE_GOAL: u32 = 0x0047_0620; // "Peak%dRaceGoal"
    const FMT_FREESTYLE_GOAL: u32 = 0x0047_0630; // "Peak%dFreestyleGoal"
    const FMT_FREERIDE_GOAL: u32 = 0x0047_0648; // "Peak%dFreerideGoal"
    const FMT_EARNINGS_GOAL: u32 = 0x0047_0660; // "Peak%dEarningsGoal"
    /// The location formats the old body copies into its frame with `ld`/`sd` pairs (the exact
    /// byte counts it copied: 16, 21 and 20).
    const FMT_RACE_LOC: u32 = 0x0047_0678; // "Peak%dRaceLoc%d"
    const FMT_RACE_LOC_BYTES: u32 = 16;
    const FMT_FREESTYLE_LOC: u32 = 0x0047_0688; // "Peak%dFreestyleLoc%d"
    const FMT_FREESTYLE_LOC_BYTES: u32 = 21;
    const FMT_FREERIDE_LOC: u32 = 0x0047_06a0; // "Peak%dFreerideLoc%d"
    const FMT_FREERIDE_LOC_BYTES: u32 = 20;
    const STR_CONFIRM_YES: u32 = 0x0047_06b8; // "ConfirmMenu_Yes"
    const STR_CONFIRM_NO: u32 = 0x0047_06c8; // "ConfirmMenu_No"
    const STR_EMPTY: u32 = 0x004a_2560; // str_empty_e ("")
    const STR_PCT_S: u32 = 0x004a_2590; // "%S"
    /// `kMAPCOLOR_REGULAR` (a `tARGB` passed by pointer to `setColour`).
    const MAP_COLOR_REGULAR: u32 = 0x004c_8b58;

    /// The read-only goal tables beyond the race one in the head: `kPeakFreestyleLocations[3][5]`
    /// and `kPeakFreerideLocations[3][8]` (entries `0x6c` bytes).
    const PEAK_FREESTYLE_LOCATIONS: u32 = 0x0047_86e0;
    const PEAK_FREERIDE_LOCATIONS: u32 = 0x0047_8d38;

    /// A goal with this track has no event (the C++ `hasEvent` is `track != 0x17`).
    const TRACK_NONE: u64 = 0x17;
    /// `kGAMEEVENT_RIVALTIME`.
    const GAMEEVENT_RIVALTIME: u64 = 4;

    /// The old frame's locals that callees see through pointers, at the old frame's offsets and
    /// sizes: the `sprintf` buffer (0x20), the format copy (0x20), the by-value `tMapLocation` copy
    /// (0x6c), the `unsigned short text[200]` (0x190) and the wide `%S` format (0x30).
    #[derive(Clone, Copy)]
    struct Scratch {
        buf: u32,
        fmt: u32,
        goal: u32,
        text: u32,
        wfmt: u32,
    }

    /// Bytes below `sp` the scratch needs (the old frame's `0x00 ..= 0x270`).
    const SCRATCH_BYTES: u32 = 0x280;

    impl Scratch {
        fn at(base: u32) -> Scratch {
            Scratch {
                buf: base,
                fmt: base + 0x20,
                goal: base + 0x40,
                text: base + 0xb0,
                wfmt: base + 0x240,
            }
        }
    }

    /// `cUITemplate_MAP::setupMenus` (0x200de8): the four peak entries (`Peak3`, `Peak2`, `Peak1`,
    /// `Mountain`), the goal rows of the three peaks, the race/freestyle/freeride location entries
    /// of every peak and the confirm menu's Yes and No. Returns the `v0` the old body leaves: 1
    /// when `ConfirmMenu_No` is missing, else the answer of its `setColour`.
    pub fn setup_peak_texts(c: &mut Cpu, this: u64) -> R<u64> {
        // a0 still holds `this` at the first call (the callee ignores it); a1..a3 and t0..t3 are
        // the entry registers.
        let library = call(c, GET_LIBRARY, &[this])?;
        let iface = call(c, GET_INTERFACE, &[library, 0])?;
        // The old body spills it with `sw` and reloads it with `lw`.
        let iface = sx(iface as u32);
        lend(c, SCRATCH_BYTES, |c, base| -> R<_> {
            let scratch = Scratch::at(base);
            peak_entries(c, this)?;
            goal_rows(c, this, &scratch)?;
            location_rows(c, this, iface, &scratch)?;
            confirm_menu(c, this)
        })
    }
    pub fn setup_peak_texts_a(c: &mut Cpu) {
        adapt(c, setup_peak_texts_a_entry)
    }

    fn setup_peak_texts_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(setup_peak_texts(c, this)?))
    }

    // -----------------------------------------------------------------------------------------
    // The four peak entries.

    /// One `getObjectByHashName(name)`; when found: `setMiscData(misc)` then
    /// `setWidgetUnHiliteColor(this, widget, flag)` (`flag` the word at `this + field`, or 0).
    fn peak_entry(c: &mut Cpu, this: u64, name: u32, misc: u64, unlocked: Option<u32>) -> R<()> {
        let widget = find_named(c, this, name)?;
        if widget != 0 {
            wr(c, widget, MISC_DATA, misc);
            let flag = match unlocked {
                Some(field) => rd(c, this, field),
                None => 0,
            };
            call(c, SET_UNLOCKED_COLOR, &[this, widget, flag])?;
        }
        Ok(())
    }

    fn peak_entries(c: &mut Cpu, this: u64) -> R<()> {
        peak_entry(c, this, STR_PEAK3, 2, Some(map::PEAK_UNLOCKED + 8))?;
        peak_entry(c, this, STR_PEAK2, 1, Some(map::PEAK_UNLOCKED + 4))?;
        peak_entry(c, this, STR_PEAK1, 0, Some(map::PEAK_UNLOCKED))?;
        peak_entry(c, this, STR_MOUNTAIN, 3, None)
    }

    // -----------------------------------------------------------------------------------------
    // The goal rows: "Peak%dRaceGoal", "Peak%dFreestyleGoal", "Peak%dFreerideGoal",
    // "Peak%dEarningsGoal" for peaks 1..=3. The widgets are NOT null-checked (the old body writes
    // and calls through them unguarded).

    /// `sprintf(buf, fmt, n)`, find the widget, `setMiscData(misc)`,
    /// `setWidgetUnHiliteColor(this, widget, this->mbEventUnlocked[..])`; for the freeride and
    /// earnings goals the select-peak-event styles (`mMapStyle < 2`) also `setStatic(1)` and
    /// `setVisible(0)`.
    #[allow(clippy::too_many_arguments)]
    fn goal_widget(
        c: &mut Cpu,
        this: u64,
        s: &Scratch,
        fmt: u32,
        n: u64,
        misc: u64,
        unlocked_field: u32,
        hide_in_pick_styles: bool,
    ) -> R<()> {
        call(c, SPRINTF, &[s.buf as u64, fmt as u64, n])?;
        let widget = find_named(c, this, s.buf)?;
        wr(c, widget, MISC_DATA, misc);
        let unlocked = rd(c, this, unlocked_field);
        call(c, SET_UNLOCKED_COLOR, &[this, widget, unlocked])?;
        if hide_in_pick_styles && gpw(c, GP_MAP_STYLE) < 2 {
            wcall(c, widget, SLOT_SET_STATIC, &[1])?;
            wcall(c, widget, SLOT_SET_VISIBLE, &[0])?;
        }
        Ok(())
    }

    fn goal_rows(c: &mut Cpu, this: u64, s: &Scratch) -> R<()> {
        for n in 1..=3u64 {
            goal_widget(c, this, s, FMT_RACE_GOAL, n, 0, map::EVENT_UNLOCKED, false)?;
            goal_widget(
                c,
                this,
                s,
                FMT_FREESTYLE_GOAL,
                n,
                1,
                map::EVENT_UNLOCKED + 4,
                false,
            )?;
            goal_widget(
                c,
                this,
                s,
                FMT_FREERIDE_GOAL,
                n,
                2,
                map::EVENT_UNLOCKED + 8,
                true,
            )?;
            goal_widget(
                c,
                this,
                s,
                FMT_EARNINGS_GOAL,
                n,
                3,
                map::EVENT_UNLOCKED + 12,
                true,
            )?;
        }
        Ok(())
    }

    // -----------------------------------------------------------------------------------------
    // The location entries: for every peak (0..3) and mode (race, freestyle, freeride) the
    // entries "Peak%dRaceLoc%d" (4), "Peak%dFreestyleLoc%d" (5), "Peak%dFreerideLoc%d" (8).

    /// Where the goal of `(peak, mode, j)` lives in the read-only tables. The old body always
    /// copied the race-table entry first and then overwrote the whole `0x6c` bytes for the
    /// freestyle and freeride modes; only the surviving copy is made here (the race-table read for
    /// the other modes had no effect: the table is read-only and the copy was overwritten).
    fn goal_address(peak: u32, mode: u32, j: u32) -> u32 {
        let table = match mode {
            0 => PEAK_RACE_LOCATIONS.wrapping_add(peak * 0x1b0),
            1 => PEAK_FREESTYLE_LOCATIONS.wrapping_add(peak * 0x21c),
            _ => PEAK_FREERIDE_LOCATIONS.wrapping_add(peak * 0x360),
        };
        table.wrapping_add(j * loc::SIZE)
    }

    fn location_rows(c: &mut Cpu, this: u64, iface: u64, s: &Scratch) -> R<()> {
        for peak in 0..3u32 {
            for mode in 0..3u32 {
                location_mode(c, this, iface, s, peak, mode)?;
            }
        }
        Ok(())
    }

    /// One `(peak, mode)` block: copy the format into the frame, then every entry of the mode.
    fn location_mode(
        c: &mut Cpu,
        this: u64,
        iface: u64,
        s: &Scratch,
        peak: u32,
        mode: u32,
    ) -> R<()> {
        let (count, fmt, fmt_bytes) = match mode {
            0 => (4u32, FMT_RACE_LOC, FMT_RACE_LOC_BYTES),
            1 => (5, FMT_FREESTYLE_LOC, FMT_FREESTYLE_LOC_BYTES),
            _ => (8, FMT_FREERIDE_LOC, FMT_FREERIDE_LOC_BYTES),
        };
        copy_bytes(c, s.fmt, fmt, fmt_bytes);
        for j in 0..count {
            location_entry(c, this, iface, s, peak, mode, j)?;
        }
        Ok(())
    }

    /// One location entry (`j` of `peak`'s `mode`).
    fn location_entry(
        c: &mut Cpu,
        this: u64,
        iface: u64,
        s: &Scratch,
        peak: u32,
        mode: u32,
        j: u32,
    ) -> R<()> {
        let goal = s.goal as u64;
        // `tMapLocation goal = kPeak*Locations[peak][j]` (a by-value copy in the frame).
        copy_bytes(c, s.goal, goal_address(peak, mode, j), loc::SIZE);
        // Byte offset into the `[3][3][8]` int tables.
        let index = peak * 0x60 + mode * 0x20 + j * 4;
        let unlocked_at = at(this, map::LOCATION_UNLOCKED + index);

        // Race and freestyle: mbLocationEventCompleted[peak][mode][j] = isMapEventCompleted(goal).
        if mode < 2 {
            let done = call(c, IS_EVENT_COMPLETED, &[this, goal, peak as u64])?;
            c.sw(at(this, map::LOCATION_COMPLETED + index), done);
        }

        call(
            c,
            SPRINTF,
            &[s.buf as u64, s.fmt as u64, (peak + 1) as u64, j as u64],
        )?;
        let widget = find_named(c, this, s.buf)?;

        if gpw(c, GP_MAP_STYLE) < 2 && rd(c, goal, loc::DISABLE_IN_SINGLE) != 0 {
            // Select-peak-event styles hide the entries the table flags.
            c.sw(unlocked_at, 0);
            if widget != 0 {
                wcall(c, widget, SLOT_SET_VISIBLE, &[0])?;
                wcall(c, widget, SLOT_SET_STATIC, &[1])?;
            }
        } else {
            let game_event = rd(c, goal, loc::GAME_EVENT);
            let locked = call(c, IS_EVENT_UNLOCKED, &[this, game_event, peak as u64])?;
            c.sw(unlocked_at, locked ^ 1);
        }

        // `hasEvent(goal.location)`: the colour (not null-checked), then the label.
        let location = rd(c, goal, loc::LOCATION);
        if location != TRACK_NONE {
            let unlocked = c.lw(unlocked_at);
            call(c, SET_UNLOCKED_COLOR, &[this, widget, unlocked])?;
        }
        let location = rd(c, goal, loc::LOCATION);
        if location != TRACK_NONE {
            location_label(c, iface, s, widget, location, j)?;
        } else if widget != 0 {
            wcall(c, widget, SLOT_SET_STATIC, &[1])?;
        }
        Ok(())
    }

    /// `widget->setAsciiString(text); widget->setMiscData(j)`: unguarded, like the old body.
    fn set_ascii_label(c: &mut Cpu, widget: u64, text: u64, j: u32) -> R<()> {
        call(c, SET_ASCII, &[widget, text])?;
        wr(c, widget, MISC_DATA, j as u64);
        Ok(())
    }

    /// The label of a location that has an event: the location name when the goal says so, else
    /// its label string, else (rival time) the formatted `"%S"` track name, else the challenge
    /// event's name; then `setMiscData(j)`.
    fn location_label(
        c: &mut Cpu,
        iface: u64,
        s: &Scratch,
        widget: u64,
        location: u64,
        j: u32,
    ) -> R<()> {
        let goal = s.goal as u64;
        let use_location_as_label = rd(c, goal, loc::USE_LOCATION_AS_LABEL);
        let label = addi(goal, loc::LABEL_NAME as i32);
        if use_location_as_label == 1 {
            let name = call(c, GET_TRACK_NAME, &[iface, location])?;
            return set_ascii_label(c, widget, name, j);
        }
        let differs = call(c, STRCMP, &[label, STR_EMPTY as u64])?;
        if differs != 0 {
            return set_ascii_label(c, widget, label, j);
        }
        let game_event = rd(c, goal, loc::GAME_EVENT);
        if game_event == GAMEEVENT_RIVALTIME {
            call(c, UI_FROM_ASCII, &[s.wfmt as u64, STR_PCT_S as u64])?;
            let track = rd(c, goal, loc::LOCATION);
            let name = call(c, GET_TRACK_NAME, &[iface, track])?;
            call(c, UI_SPRINTF, &[s.text as u64, s.wfmt as u64, name])?;
            call(c, SET_WIDE, &[widget, s.text as u64])?;
        } else {
            // a1 is `0x4a0000` (a half-built address) in the old body; the callee reads a0 only.
            let text = call(c, EVENT_NAME_TEXT, &[game_event])?;
            call(c, SET_WIDE, &[widget, text])?;
        }
        wr(c, widget, MISC_DATA, j as u64);
        Ok(())
    }

    // -----------------------------------------------------------------------------------------
    // The confirm menu.

    /// `ConfirmMenu_Yes` (`setMiscData(0)`, `setColour(kMAPCOLOR_REGULAR)`) and `ConfirmMenu_No`
    /// (`setMiscData(1)`, same colour). Returns the old `v0`.
    fn confirm_menu(c: &mut Cpu, this: u64) -> R<u64> {
        let yes = find_named(c, this, STR_CONFIRM_YES)?;
        if yes != 0 {
            wr(c, yes, MISC_DATA, 0);
            wcall(c, yes, SLOT_SET_COLOUR, &[MAP_COLOR_REGULAR as u64])?;
        }
        let no = find_named(c, this, STR_CONFIRM_NO)?;
        if no == 0 {
            // `li v0, 1` before the branch.
            return Ok(1);
        }
        // The old body reads the widget's table pointer before the miscData store.
        let table = rd(c, no, VTABLE) as u32;
        wr(c, no, MISC_DATA, 1);
        let delta = c.lh(table.wrapping_add(SLOT_SET_COLOUR));
        let target = c.lw(table.wrapping_add(SLOT_SET_COLOUR + 4)) as u32;
        call(
            c,
            target,
            &[
                sx((no as u32).wrapping_add(delta as u32)),
                MAP_COLOR_REGULAR as u64,
            ],
        )
    }

    pub const ENTRIES: &[(u32, GuestFn, &str)] = &[(
        0x0020_0de8,
        setup_peak_texts_a,
        "EventSelect_SetupPeakTexts",
    )];
}

/// `cUITemplate_MAP::onWidgetEvent` (`EventSelect_OnWidgetAction`, 0x2018a8): the mountain map's
/// widget event handler (the embedded template of `cFEStateEventSelect`, and the transport
/// overlay, which closes itself when this returns 1).
///
/// `action` selects the arm (the compiled jump table at 0x470780): 1 = a widget gained the
/// highlight, 2 = it lost it, 5 = accept, 6 = back, 7 = switch the map/info tab; 3, 4 and every
/// other value do nothing. `mMapState` (`gp-0xb54`) is the list the map shows: 0 = peaks,
/// 1 = events of the peak, 2 = locations of the event.
pub mod widgetaction {
    use super::*;
    use crate::ps2f::FpuF32;

    // -----------------------------------------------------------------------------------------
    // Layouts and addresses.

    /// The widget's own index (which peak / event / location / confirm button it is).
    const WIDGET_INDEX: u32 = 0x18;
    /// The widget's position vector `{ x, y, z }` floats.
    const WIDGET_POSITION: u32 = 0x44;
    /// A byte of the list widgets; `3` means the list cannot be switched.
    const WIDGET_KIND: u32 = 0x95;
    /// Widget virtual slot `setColour(this, const tARGB*)`: `{ i16 delta; i16; u32 fn }` at `+0x58`
    /// of the table at `widget + 8`.
    const WIDGET_SET_COLOUR: u32 = 0x58;
    /// `kMAPCOLOR_HIGHLIGHTED`.
    const COLOUR_HIGHLIGHTED: u64 = 0x004c_8b38;

    /// The menu sound object: its table pointer sits at `+0` (not `+8`); the play slot is
    /// `{ delta @ +0x10, fn @ +0x14 }`, called as `play(this + delta, id)`. It is the `ui state ->
    /// +0x10 -> +0x14` object when the state has one, else the static at `gp + 0x2968`.
    const SOUND_VTABLE: u32 = 0x00;
    const SOUND_PLAY: u32 = 0x10;
    const SOUND_ACCEPT: u64 = 6;
    const SOUND_REFUSE: u64 = 4;
    const STATE_SOUND_OWNER: u32 = 0x10;
    const OWNER_SOUND: u32 = 0x14;
    const GP_DEFAULT_SOUND: i32 = 0x2968;

    /// `SSXApp` (`gp - 0x848`) fields: the back-end library, the game module and the mode manager.
    const APP_LIBRARY: u32 = 0x78;
    const APP_MODULE: u32 = 0x84;
    const APP_MODE_MANAGER: u32 = 0xc0;
    /// The data record of the game module's state: `+8` flag, `+0x18` peak.
    const DATA_FLAG: u32 = 0x08;
    const DATA_PEAK: u32 = 0x18;
    const MODULE_STATE_EVENT_SELECT: u64 = 0xe;

    /// The race interface's start call: table pointer at `+0xc`, `{ delta @ +8, fn @ +0xc }`.
    const RACE_START_TABLE: u32 = 0x0c;
    const RACE_START_SLOT: u32 = 0x08;
    /// `cBENewRaceInterface_newRace` (0x535bc8): the track word at `+0x40`, a mode byte at `+0x48`.
    const NEW_RACE_TRACK: u32 = 0x0053_5c08;
    const NEW_RACE_MODE: u32 = 0x0053_5c10;
    /// `cBERules_mRules`, cleared (0x20 bytes) when the mode byte changed.
    const RULES: u32 = 0x0053_08b8;
    const RULES_BYTES: u64 = 0x20;

    /// More gp-relative statics: the peak the load screen starts (`uGpffffe0cc`), the queued flag
    /// (`uGpffffe0c8`), a state word set to 3, and the pause-state stack (depth, the entry, its
    /// flags).
    const GP_START_PEAK: i32 = -0x1f34;
    const GP_RACE_QUEUED: i32 = -0x1f38;
    const GP_STATE_9F4: i32 = -0x9f4;
    const GP_PAUSE_DEPTH: i32 = -0x69c;
    const GP_PAUSE_FLAGS: i32 = -0x6a0;
    /// `cPauseState_Stack` (int[]) and `cPauseState_FlagsTable` (int[]).
    const PAUSE_STACK: u32 = 0x0053_66e8;
    const PAUSE_FLAGS_TABLE: u32 = 0x0044_28f0;

    /// `kPeakFreerideLocations` (`[3][8]` entries of `loc::SIZE`: stride `0x360` per peak) and the
    /// entry the freestyle lock popup copies (`kPeakFreerideLocations[1][4]`, 0x478d38 + 0x510).
    const PEAK_FREERIDE_LOCATIONS: u32 = 0x0047_8d38;
    const FREERIDE_LOCKED_ENTRY: u32 = 0x0047_9248;
    const PEAK_STRIDE: u32 = 0x360;
    /// `BENewPlayerInt_IsCharProfileFlagClear(player, 0, flag)` flags of the two locked peaks.
    const FLAG_PEAK_1: u64 = 0x0f;
    const FLAG_PEAK_2: u64 = 0x10;

    // Names, strings and the callees (same-unit functions by address, as the call logs want).
    const STR_CONFIRM_YES_X: u32 = 0x0047_06e8; // "ConfirmMenu_Yes_x"
    const STR_CONFIRM_NO_X: u32 = 0x0047_0700; // "ConfirmMenu_No_x"
    const STR_CONFIRM_YES_A: u32 = 0x0047_0718; // "ConfirmMenu_Yes_a"
    const STR_CONFIRM_NO_A: u32 = 0x0047_0730; // "ConfirmMenu_No_a"
    const STR_CONFIRM_YES_NA: u32 = 0x0047_0748; // "ConfirmMenu_Yes_na"
    const STR_CONFIRM_NO_NA: u32 = 0x0047_0760; // "ConfirmMenu_No_na"
    const STR_PEAK_LIST: u32 = 0x0047_0600; // "SP_PeakList"
    const STR_PEAK_GOALS: u32 = 0x0047_06d8; // "SPG_Peak%dGoals"
    const STR_PGHL: u32 = 0x004a_25f8; // "pghl"
    const STR_EHL: u32 = 0x004a_2600; // "ehl"

    const SET_HIGHLIGHT_COLOR: u32 = 0x0020_83d8; // EventSelect_SetHighlightColor(this, widget, colour)
    const SET_UNLOCKED_COLOR: u32 = 0x0020_8438; // EventSelect_SetUnlockedColor(this, widget, colour)
    const SET_MODE: u32 = 0x0020_30a0; // EventSelect_SetMode(this, mode)
    const UPDATE_MODE_PANELS: u32 = 0x0020_2ad8; // EventSelect_UpdateModePanels(this)
    const UPDATE_CONFIRM_POPUP: u32 = 0x0020_3a58; // EventSelect_UpdateConfirmPopup(this)
    const LOAD_MAP_IMAGE: u32 = 0x0020_3990; // EventSelect_LoadMapImage(this)
    const SET_MAP_TAB_MODE: u32 = 0x0020_3cb8; // EventSelect_SetMapTabMode(this, info)
    const REFRESH_PEAK_LIST: u32 = 0x0020_3d40; // EventSelect_RefreshPeakList(this)
    const HIDE_MAP_PIC: u32 = 0x0020_1868; // EventSelect_HideMapPic(this)
    const GET_EVENT_RECORD: u32 = 0x0020_0388; // EventSelect_GetEventRecord(out, peak, index, event)

    const IS_CHAR_PROFILE_FLAG_CLEAR: u32 = 0x0014_5d38; // BENewPlayerInt_IsCharProfileFlagClear
    const SET_PHASE: u32 = 0x0014_de68; // BELibrary_SetPhase(phase)
    const SET_EVENT_TYPE: u32 = 0x0014_4df0; // BENewRaceInt_SetEventType(race, type)
    const SET_EVENT: u32 = 0x0014_51e8; // BENewRaceInt_SetEvent(race, event)
    const GET_TRACK_INFO: u32 = 0x0014_4bc0; // BENewRaceInt_GetTrackInfo(race)
    const START_MODE: u32 = 0x0023_8160; // GameModeMan_StartMode(manager, mode)
    const REQUEST_STATE: u32 = 0x0023_1250; // GameModule_RequestState(module, state, a, b)
    const QUIT_TO_LOAD_SCREEN: u32 = 0x0023_0488; // GameModule_QuitToLoadScreen(module, flag)
    const MEM_SET: u32 = 0x003e_6448; // EA_MemSet(dst, value, bytes)
    const AUDIO_INSTANCE: u32 = 0x0028_b180; // SSXAudioSystem_GetInstance()
    const AUDIO_STOP_FE_MUSIC: u32 = 0x0028_f520; // SSXAudioSystem_StopFEMusic(audio)
    const AUDIO_SET_SELECTED_PEAK: u32 = 0x0028_f558; // SSXAudioSystem_SetSelectedPeak(audio, peak)
    const AUDIO_ON_EVENT_SELECT_EXIT: u32 = 0x0028_f678; // SSXAudioSystem_OnEventSelectExit(audio, a)

    /// The old frame held a `tMapLocation` (`GetEventRecord`'s result, and the `sprintf` buffer)
    /// at `sp + 0`, saved registers from `sp + 0x70`: callees may write up to `0x70` bytes.
    const SCRATCH_BYTES: u32 = 0x70;

    // -----------------------------------------------------------------------------------------
    // The handler.

    /// `EventSelect_OnWidgetAction(this, widget, action)`: returns 1 when the screen is left (the
    /// transport overlay then closes), else 0.
    pub fn widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> R<u64> {
        // The two back-end interfaces are fetched on every call, before anything else.
        let library = call(c, GET_LIBRARY, &[])?;
        let race = call(c, GET_INTERFACE, &[library, 0])?;
        let library = call(c, GET_LIBRARY, &[])?;
        let player = call(c, GET_INTERFACE, &[library, 1])?;

        let default_sound = addi(c.g[GP][0], GP_DEFAULT_SOUND);
        let state = rd(c, this, map::UI_STATE);
        let owner = rd(c, state, STATE_SOUND_OWNER);
        let own_sound = rd(c, owner, OWNER_SOUND);
        let sound = if own_sound != 0 {
            own_sound
        } else {
            default_sound
        };

        if widget == 0 {
            return Ok(0);
        }
        match (action as u32).wrapping_sub(1) {
            0 => highlight(c, this, widget),
            1 => unhighlight(c, this, widget),
            4 => accept(c, this, widget, sound, player),
            5 => back(c, this, race),
            6 => switch_tab(c, this, sound),
            _ => Ok(0),
        }
    }
    pub fn widget_action_a(c: &mut Cpu) {
        adapt(c, widget_action_a_entry)
    }

    fn widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        let widget = a.d(1);
        let action = a.d(2);
        Ok(Out::raw(widget_action(c, this, widget, action)?))
    }

    // -----------------------------------------------------------------------------------------
    // Shared pieces.

    fn play_sound(c: &mut Cpu, sound: u64, id: u64) -> R<u64> {
        vcall(c, sound, SOUND_VTABLE, SOUND_PLAY, &[id])
    }

    /// The refusal beep; the arm returns 0.
    fn refuse(c: &mut Cpu, sound: u64) -> R<u64> {
        play_sound(c, sound, SOUND_REFUSE)?;
        Ok(0)
    }

    /// `this + index * 4`, the address the unlock tables are indexed from.
    fn indexed(this: u64, index: u64) -> u64 {
        add32(this, (index as u32) << 2)
    }

    /// `mLocationUnlocked[mPeak][mSelectedEvent][widget index]` (`int[3][3][8]` at `+0x20`): the word
    /// at `this + index * 4 + event * 0x20 + peak * 0x60 + 0x20`.
    fn location_unlocked(c: &mut Cpu, this: u64, widget: u64) -> u64 {
        let peak = gpw(c, GP_PEAK);
        let index = rd(c, widget, WIDGET_INDEX);
        let event = gpw(c, GP_SELECTED_EVENT);
        let offset = ((index as u32) << 2)
            .wrapping_add((event as u32) << 5)
            .wrapping_add((peak as u32).wrapping_mul(0x60));
        rd(c, add32(this, offset), map::LOCATION_UNLOCKED)
    }

    /// `SetMode(this, state)`, `UpdateModePanels`, `UpdateConfirmPopup` (0x2021ec); returns 0.
    fn finish_mode(c: &mut Cpu, this: u64, state: u64) -> R<u64> {
        call(c, SET_MODE, &[this, state])?;
        call(c, UPDATE_MODE_PANELS, &[this])?;
        call(c, UPDATE_CONFIRM_POPUP, &[this])?;
        Ok(0)
    }

    /// `UpdateModePanels`, `LoadMapImage` (0x2023bc); returns 0.
    fn finish_panels(c: &mut Cpu, this: u64) -> R<u64> {
        call(c, UPDATE_MODE_PANELS, &[this])?;
        call(c, LOAD_MAP_IMAGE, &[this])?;
        Ok(0)
    }

    /// `HideMapPic(this)` and the arm's answer 1 (the screen is left).
    fn hide_and_leave(c: &mut Cpu, this: u64) -> R<u64> {
        call(c, HIDE_MAP_PIC, &[this])?;
        Ok(1)
    }

    /// `StopFEMusic`, `SetSelectedPeak(selected location's peak)` (0x202060); returns 0.
    fn audio_select_peak(c: &mut Cpu, this: u64) -> R<u64> {
        let audio = call(c, AUDIO_INSTANCE, &[])?;
        call(c, AUDIO_STOP_FE_MUSIC, &[audio])?;
        let audio = call(c, AUDIO_INSTANCE, &[])?;
        let peak = rd(c, this, map::SELECTED_LOCATION);
        call(c, AUDIO_SET_SELECTED_PEAK, &[audio, peak])?;
        Ok(0)
    }

    /// Pops the pause-state stack into the pause flags word (the stores in the old order).
    fn pop_pause_stack(c: &mut Cpu) {
        let depth = (gpw(c, GP_PAUSE_DEPTH) as u32).wrapping_sub(1);
        gp_set(c, GP_PAUSE_DEPTH, sx(depth));
        let entry = c.lw(PAUSE_STACK.wrapping_add(depth << 2));
        let flags = c.lw(PAUSE_FLAGS_TABLE.wrapping_add((entry as u32) << 2));
        gp_set(c, GP_PAUSE_FLAGS, flags);
    }

    /// The widget's own `setColour(kMAPCOLOR_HIGHLIGHTED)` (the arms' fallback for an unknown list).
    fn default_colour(c: &mut Cpu, widget: u64) -> R<u64> {
        wcall(c, widget, WIDGET_SET_COLOUR, &[COLOUR_HIGHLIGHTED])?;
        Ok(0)
    }

    // -----------------------------------------------------------------------------------------
    // Action 1: a widget gained the highlight.

    fn highlight(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
        if rd(c, this, map::POPUP_ACTIVE) != 0 {
            call(c, SET_HIGHLIGHT_COLOR, &[this, widget, 1])?;
            if rd(c, widget, WIDGET_INDEX) == 0 {
                show(c, this, STR_CONFIRM_YES_X)?;
                hide(c, this, STR_CONFIRM_NO_X)?;
                show(c, this, STR_CONFIRM_YES_A)?;
                hide(c, this, STR_CONFIRM_NO_A)?;
                show(c, this, STR_CONFIRM_YES_NA)?;
                hide(c, this, STR_CONFIRM_NO_NA)?;
            } else {
                show(c, this, STR_CONFIRM_NO_X)?;
                hide(c, this, STR_CONFIRM_YES_X)?;
                show(c, this, STR_CONFIRM_NO_A)?;
                hide(c, this, STR_CONFIRM_YES_A)?;
                show(c, this, STR_CONFIRM_NO_NA)?;
                hide(c, this, STR_CONFIRM_YES_NA)?;
            }
            return Ok(0);
        }
        let state = gpw(c, GP_MAP_STATE);
        if state == 1 {
            let index = rd(c, widget, WIDGET_INDEX);
            let colour = rd(c, indexed(this, index), map::EVENT_UNLOCKED);
            call(c, SET_HIGHLIGHT_COLOR, &[this, widget, colour])?;
            return raise_object(c, this, widget, STR_PGHL);
        }
        if (state as i64) < 2 {
            if state == 0 {
                let index = rd(c, widget, WIDGET_INDEX);
                let colour = rd(c, indexed(this, index), map::PEAK_UNLOCKED);
                call(c, SET_HIGHLIGHT_COLOR, &[this, widget, colour])?;
                return Ok(0);
            }
            return default_colour(c, widget);
        }
        if state == 2 {
            let colour = location_unlocked(c, this, widget);
            call(c, SET_HIGHLIGHT_COLOR, &[this, widget, colour])?;
            return raise_object(c, this, widget, STR_EHL);
        }
        default_colour(c, widget)
    }

    /// Moves the named screen object to the highlighted widget's height plus 100: `object.y =
    /// widget.y + 100.0f` (x and z are read and written back unchanged). Returns 0 either way.
    fn raise_object(c: &mut Cpu, this: u64, widget: u64, name: u32) -> R<u64> {
        let object = find_named(c, this, name)?;
        if object == 0 {
            return Ok(0);
        }
        let widget_y = c.lw(at(widget, WIDGET_POSITION + 4));
        let x = c.lw(at(object, WIDGET_POSITION));
        let z = c.lw(at(object, WIDGET_POSITION + 8));
        let y = FpuF32(widget_y as u32) + FpuF32(0x42c8_0000);
        c.sw(at(object, WIDGET_POSITION), x);
        c.sw(at(object, WIDGET_POSITION + 4), y.0 as u64);
        c.sw(at(object, WIDGET_POSITION + 8), z);
        Ok(0)
    }

    // -----------------------------------------------------------------------------------------
    // Action 2: a widget lost the highlight.

    fn unhighlight(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
        if rd(c, this, map::POPUP_ACTIVE) != 0 {
            call(c, SET_UNLOCKED_COLOR, &[this, widget, 1])?;
            return Ok(0);
        }
        let state = gpw(c, GP_MAP_STATE);
        if state == 1 {
            let index = rd(c, widget, WIDGET_INDEX);
            let colour = rd(c, indexed(this, index), map::EVENT_UNLOCKED);
            call(c, SET_UNLOCKED_COLOR, &[this, widget, colour])?;
            return Ok(0);
        }
        if (state as i64) < 2 {
            if state == 0 {
                let index = rd(c, widget, WIDGET_INDEX);
                let colour = rd(c, indexed(this, index), map::PEAK_UNLOCKED);
                call(c, SET_UNLOCKED_COLOR, &[this, widget, colour])?;
                return Ok(0);
            }
            return default_colour(c, widget);
        }
        if state == 2 {
            let colour = location_unlocked(c, this, widget);
            call(c, SET_UNLOCKED_COLOR, &[this, widget, colour])?;
            return Ok(0);
        }
        default_colour(c, widget)
    }

    // -----------------------------------------------------------------------------------------
    // Action 5: accept.

    fn accept(c: &mut Cpu, this: u64, widget: u64, sound: u64, player: u64) -> R<u64> {
        let state = gpw(c, GP_MAP_STATE);
        if state == 1 {
            return accept_event(c, this, widget, sound);
        }
        if (state as i64) < 2 {
            if state == 0 {
                return accept_peak(c, this, widget, sound, player);
            }
            return Ok(0);
        }
        if state == 2 {
            return accept_location(c, this, widget, sound);
        }
        Ok(0)
    }

    /// State 0 (the peak list): open the peak, or ask about a locked one, or the popup's buttons.
    fn accept_peak(c: &mut Cpu, this: u64, widget: u64, sound: u64, player: u64) -> R<u64> {
        if rd(c, this, map::POPUP_ACTIVE) != 0 {
            return confirm_peak_popup(c, this, widget, sound);
        }
        let index = rd(c, widget, WIDGET_INDEX);
        if (index as i64) >= 3 {
            return refuse(c, sound);
        }
        let unlocked = rd(c, indexed(this, index), map::PEAK_UNLOCKED);
        if unlocked == 0 {
            return refuse(c, sound);
        }
        play_sound(c, sound, SOUND_ACCEPT)?;
        let index = rd(c, widget, WIDGET_INDEX);
        let flag = match index {
            1 => Some(FLAG_PEAK_1),
            2 => Some(FLAG_PEAK_2),
            _ => None,
        };
        if let Some(flag) = flag {
            let clear = call(c, IS_CHAR_PROFILE_FLAG_CLEAR, &[player, 0, flag])?;
            let style = gpw(c, GP_MAP_STYLE);
            if clear != 0 && style >= 2 {
                return lock_popup(c, this, widget);
            }
        }
        // Open the peak: remember it, show its events.
        let index = rd(c, widget, WIDGET_INDEX);
        gp_set(c, GP_PEAK, index);
        call(c, SET_MODE, &[this, 1])?;
        finish_panels(c, this)
    }

    /// A locked peak (`IsCharProfileFlagClear` answered nonzero, style >= 2): copy its goal entry
    /// into the selected location and show the confirm popup.
    fn lock_popup(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
        let index = rd(c, widget, WIDGET_INDEX);
        let source = if index == 1 {
            FREERIDE_LOCKED_ENTRY
        } else {
            PEAK_FREERIDE_LOCATIONS.wrapping_add((index as u32).wrapping_mul(PEAK_STRIDE))
        };
        copy_bytes(c, at(this, map::SELECTED_LOCATION), source, loc::SIZE);
        wr(c, this, map::POPUP_ACTIVE, 1);
        call(c, SET_MAP_TAB_MODE, &[this, 0])?;
        call(c, REFRESH_PEAK_LIST, &[this])?;
        let state = gpw(c, GP_MAP_STATE);
        finish_mode(c, this, state)
    }

    /// The game module's current state id.
    fn module_state(c: &mut Cpu, module: u64) -> u64 {
        sx(c.read_object::<GameModule, _>(module as u32, |g| g.current_state_id as u32))
    }

    /// The data record of the game module's current state.
    fn module_data(c: &mut Cpu, module: u64) -> u64 {
        sx(c.read_object::<GameModule, _>(module as u32, |g| g.current_state))
    }

    /// The peak list's confirm popup: button 0 starts the freeride event of the selected location,
    /// any other button closes the popup.
    fn confirm_peak_popup(c: &mut Cpu, this: u64, widget: u64, sound: u64) -> R<u64> {
        play_sound(c, sound, SOUND_ACCEPT)?;
        let index = rd(c, widget, WIDGET_INDEX);
        let state = gpw(c, GP_MAP_STATE);
        if index != 0 {
            wr(c, this, map::POPUP_ACTIVE, 0);
            return finish_mode(c, this, state);
        }
        let app = gpw(c, GP_APP);
        let library = rd(c, app, APP_LIBRARY);
        let race = call(c, GET_INTERFACE, &[library, 0])?;
        let app = gpw(c, GP_APP);
        let manager = rd(c, app, APP_MODE_MANAGER);
        call(c, SET_PHASE, &[0])?;
        let peak = rd(c, this, map::SELECTED_LOCATION);
        gp_set(c, GP_START_PEAK, peak);
        call(c, SET_EVENT_TYPE, &[race, 4])?;
        call(c, SET_EVENT, &[race, 0xc])?;
        vcall(c, race, RACE_START_TABLE, RACE_START_SLOT, &[])?;
        call(c, START_MODE, &[manager, 0xc])?;

        let app = gpw(c, GP_APP);
        let module = rd(c, app, APP_MODULE);
        if module_state(c, module) != MODULE_STATE_EVENT_SELECT {
            call(c, REQUEST_STATE, &[module, MODULE_STATE_EVENT_SELECT, 1, 0])?;
            let app = gpw(c, GP_APP);
            let module = rd(c, app, APP_MODULE);
            let data = module_data(c, module);
            wr(c, data, DATA_FLAG, 1);
        } else {
            let data = module_data(c, module);
            wr(c, data, DATA_FLAG, 1);
            let peak = rd(c, this, map::SELECTED_LOCATION);
            wr(c, data, DATA_PEAK, peak);
        }
        let style = gpw(c, GP_MAP_STYLE);
        gp_set(c, GP_STATE_9F4, 3);
        if style == 2 {
            pop_pause_stack(c);
        }
        audio_select_peak(c, this)
    }

    /// State 1 (the events of a peak): open the event's locations.
    fn accept_event(c: &mut Cpu, this: u64, widget: u64, sound: u64) -> R<u64> {
        let index = rd(c, widget, WIDGET_INDEX);
        let unlocked = rd(c, indexed(this, index), map::EVENT_UNLOCKED);
        if unlocked == 0 {
            return refuse(c, sound);
        }
        play_sound(c, sound, SOUND_ACCEPT)?;
        let index = rd(c, widget, WIDGET_INDEX);
        gp_set(c, GP_SELECTED_EVENT, index);
        call(c, SET_MODE, &[this, 2])?;
        finish_panels(c, this)
    }

    /// State 2 (the locations of an event): start the race (styles 0 and 1), or show/confirm the
    /// location popup.
    fn accept_location(c: &mut Cpu, this: u64, widget: u64, sound: u64) -> R<u64> {
        let style = gpw(c, GP_MAP_STYLE);
        if style < 2 && location_unlocked(c, this, widget) != 0 {
            return start_race(c, this, widget, sound);
        }
        if rd(c, this, map::POPUP_ACTIVE) == 0 {
            return location_popup(c, this, widget, sound);
        }
        confirm_location_popup(c, this, widget, sound)
    }

    /// An unlocked location with style 0/1: queue the event's record and leave for the race.
    fn start_race(c: &mut Cpu, this: u64, widget: u64, sound: u64) -> R<u64> {
        let app = gpw(c, GP_APP);
        let library = rd(c, app, APP_LIBRARY);
        let race = call(c, GET_INTERFACE, &[library, 0])?;
        play_sound(c, sound, SOUND_ACCEPT)?;
        if gpw(c, GP_MAP_STYLE) == 1 {
            call(c, SET_PHASE, &[0])?;
        }
        let index = rd(c, widget, WIDGET_INDEX);
        lend(c, SCRATCH_BYTES, |c, buffer| -> R<_> {
            let event = gpw(c, GP_SELECTED_EVENT);
            let peak = gpw(c, GP_PEAK);
            call(c, GET_EVENT_RECORD, &[sx(buffer), peak, index, event])?;
            let track = c.lw(buffer);
            let event_type = c.lw(buffer.wrapping_add(4));
            c.sw(NEW_RACE_TRACK, track);
            let old_mode = c.lb(NEW_RACE_MODE);
            gp_set(c, GP_RACE_QUEUED, 1);
            call(c, SET_EVENT_TYPE, &[race, event_type])?;
            let event_id = c.lw(buffer.wrapping_add(8));
            call(c, SET_EVENT, &[race, event_id])?;
            // The start call loads its own address into `a1` (the old body read the slot into a1).
            let (receiver, target) = vslot(c, race, RACE_START_TABLE, RACE_START_SLOT);
            call(c, target, &[receiver, sx(target)])?;
            if gpw(c, GP_MAP_STYLE) == 1 {
                let new_mode = c.lb(NEW_RACE_MODE);
                if old_mode != new_mode {
                    call(c, MEM_SET, &[RULES as u64, 0, RULES_BYTES])?;
                }
                let app = gpw(c, GP_APP);
                let module = rd(c, app, APP_MODULE);
                call(c, QUIT_TO_LOAD_SCREEN, &[module, 1])?;
            }
            hide_and_leave(c, this)
        })
    }

    /// Showing the location popup: copy the location's record into the selected location.
    fn location_popup(c: &mut Cpu, this: u64, widget: u64, sound: u64) -> R<u64> {
        if location_unlocked(c, this, widget) == 0 {
            return refuse(c, sound);
        }
        play_sound(c, sound, SOUND_ACCEPT)?;
        wr(c, this, map::POPUP_ACTIVE, 1);
        call(c, SET_MAP_TAB_MODE, &[this, 0])?;
        lend(c, SCRATCH_BYTES, |c, buffer| -> R<_> {
            let index = rd(c, widget, WIDGET_INDEX);
            let peak = gpw(c, GP_PEAK);
            let event = gpw(c, GP_SELECTED_EVENT);
            call(c, GET_EVENT_RECORD, &[sx(buffer), peak, index, event])?;
            copy_bytes(c, at(this, map::SELECTED_LOCATION), buffer, loc::SIZE);
            Ok(0u64)
        })?;
        let state = gpw(c, GP_MAP_STATE);
        finish_mode(c, this, state)
    }

    /// The location popup's buttons: button 0 queues the selected location's event and leaves for
    /// it; any other button closes the popup.
    fn confirm_location_popup(c: &mut Cpu, this: u64, widget: u64, sound: u64) -> R<u64> {
        play_sound(c, sound, SOUND_ACCEPT)?;
        let index = rd(c, widget, WIDGET_INDEX);
        let state = gpw(c, GP_MAP_STATE);
        if index != 0 {
            wr(c, this, map::POPUP_ACTIVE, 0);
            return finish_mode(c, this, state);
        }
        let mode = rd(c, this, map::SELECTED_LOCATION + loc::GAME_MODE);
        if (mode as u32).wrapping_sub(5) < 2 {
            queue_event(c, this, true)?;
        } else if (c.lb(NEW_RACE_MODE) ^ 4) != 0 {
            queue_event(c, this, false)?;
        }

        let style = gpw(c, GP_MAP_STYLE);
        let app = gpw(c, GP_APP);
        if (style as u32).wrapping_sub(3) < 2 {
            let module = rd(c, app, APP_MODULE);
            if module_state(c, module) == MODULE_STATE_EVENT_SELECT {
                let data = module_data(c, module);
                wr(c, data, DATA_FLAG, 1);
                let peak = rd(c, this, map::SELECTED_LOCATION);
                wr(c, data, DATA_PEAK, peak);
                let peak = rd(c, this, map::SELECTED_LOCATION);
                gp_set(c, GP_START_PEAK, peak);
            }
            gp_set(c, GP_STATE_9F4, 3);
        } else {
            let peak = rd(c, this, map::SELECTED_LOCATION);
            let module = rd(c, app, APP_MODULE);
            gp_set(c, GP_START_PEAK, peak);
            call(c, REQUEST_STATE, &[module, MODULE_STATE_EVENT_SELECT, 1, 0])?;
            let depth = (gpw(c, GP_PAUSE_DEPTH) as u32).wrapping_sub(1);
            let app = gpw(c, GP_APP);
            let module = rd(c, app, APP_MODULE);
            let entry = c.lw(PAUSE_STACK.wrapping_add(depth << 2));
            let data = module_data(c, module);
            gp_set(c, GP_STATE_9F4, 3);
            gp_set(c, GP_PAUSE_DEPTH, sx(depth));
            let flags = c.lw(PAUSE_FLAGS_TABLE.wrapping_add((entry as u32) << 2));
            gp_set(c, GP_PAUSE_FLAGS, flags);
            wr(c, data, DATA_FLAG, 1);
        }

        // Leave: start the mode of a mode-5/6 location, hide the picture, the audio.
        let mode = rd(c, this, map::SELECTED_LOCATION + loc::GAME_MODE);
        let app = gpw(c, GP_APP);
        if (mode as u32).wrapping_sub(5) < 2 {
            let event = rd(c, this, map::SELECTED_LOCATION + loc::GAME_EVENT);
            let manager = rd(c, app, APP_MODE_MANAGER);
            call(c, START_MODE, &[manager, event])?;
        }
        call(c, HIDE_MAP_PIC, &[this])?;
        audio_select_peak(c, this)
    }

    /// Hands the event to the race interface: `from_location` takes the type and the event from
    /// the selected location (modes 5 and 6), else the freeride defaults 4 and 0xc.
    fn queue_event(c: &mut Cpu, this: u64, from_location: bool) -> R<()> {
        let app = gpw(c, GP_APP);
        let library = rd(c, app, APP_LIBRARY);
        let race = call(c, GET_INTERFACE, &[library, 0])?;
        call(c, SET_PHASE, &[0])?;
        let event_type = if from_location {
            rd(c, this, map::SELECTED_LOCATION + loc::GAME_MODE)
        } else {
            4
        };
        call(c, SET_EVENT_TYPE, &[race, event_type])?;
        let event = if from_location {
            rd(c, this, map::SELECTED_LOCATION + loc::GAME_EVENT)
        } else {
            0xc
        };
        call(c, SET_EVENT, &[race, event])?;
        vcall(c, race, RACE_START_TABLE, RACE_START_SLOT, &[])?;
        Ok(())
    }

    // -----------------------------------------------------------------------------------------
    // Action 6: back.

    fn back(c: &mut Cpu, this: u64, race: u64) -> R<u64> {
        let popup = rd(c, this, map::POPUP_ACTIVE);
        let popup_state = gpw(c, GP_MAP_STATE);
        if popup != 0 {
            wr(c, this, map::POPUP_ACTIVE, 0);
            return finish_mode(c, this, popup_state);
        }
        let style = gpw(c, GP_MAP_STYLE);
        let state = gpw(c, GP_MAP_STATE);
        if style == 3 && state == 0 {
            // Leave the map for the previous screen with the track of the interface.
            let app = gpw(c, GP_APP);
            let module = rd(c, app, APP_MODULE);
            let data = module_data(c, module);
            wr(c, data, DATA_FLAG, 1);
            let info = call(c, GET_TRACK_INFO, &[race, 1])?;
            let track = rd(c, info, 0);
            wr(c, data, DATA_PEAK, track);
            let audio = call(c, AUDIO_INSTANCE, &[])?;
            call(c, AUDIO_ON_EVENT_SELECT_EXIT, &[audio, 1])?;
            return hide_and_leave(c, this);
        }
        if state == 1 {
            call(c, SET_MODE, &[this, 0])?;
            return finish_panels(c, this);
        }
        if state == 2 {
            call(c, SET_MODE, &[this, 1])?;
            call(c, UPDATE_MODE_PANELS, &[this])?;
            return Ok(0);
        }
        if style == 4 {
            return Ok(0);
        }
        hide_and_leave(c, this)
    }

    // -----------------------------------------------------------------------------------------
    // Action 7: switch between the map and the info tab.

    fn switch_tab(c: &mut Cpu, this: u64, sound: u64) -> R<u64> {
        let style = gpw(c, GP_MAP_STYLE);
        if style < 2 {
            return Ok(0);
        }
        if rd(c, this, map::POPUP_ACTIVE) != 0 {
            return Ok(0);
        }
        let state = gpw(c, GP_MAP_STATE);
        if state == 0 {
            let object = find_named(c, this, STR_PEAK_LIST)?;
            let kind = if object != 0 {
                c.lbu(at(object, WIDGET_KIND))
            } else {
                0
            };
            if kind == 3 {
                return finish_panels(c, this);
            }
            let info = rd(c, this, map::SHOW_INFO);
            call(c, SET_MAP_TAB_MODE, &[this, info ^ 1])?;
            play_sound(c, sound, SOUND_ACCEPT)?;
        } else if state == 1 {
            let kind = lend(c, SCRATCH_BYTES, |c, buffer| -> R<_> {
                let peak = gpw(c, GP_PEAK);
                call(
                    c,
                    SPRINTF,
                    &[sx(buffer), STR_PEAK_GOALS as u64, addi(peak, 1)],
                )?;
                let object = find_named(c, this, buffer)?;
                Ok(if object != 0 {
                    c.lbu(at(object, WIDGET_KIND))
                } else {
                    0
                })
            })?;
            if kind == 3 {
                return finish_panels(c, this);
            }
            let info = rd(c, this, map::SHOW_INFO);
            call(c, SET_MAP_TAB_MODE, &[this, info ^ 1])?;
            play_sound(c, sound, SOUND_ACCEPT)?;
        } else {
            let info = rd(c, this, map::SHOW_INFO);
            call(c, SET_MAP_TAB_MODE, &[this, info ^ 1])?;
            play_sound(c, sound, SOUND_ACCEPT)?;
        }
        finish_panels(c, this)
    }

    pub const ENTRIES: &[(u32, GuestFn, &str)] =
        &[(0x0020_18a8, widget_action_a, "EventSelect_OnWidgetAction")];
}

// ---------------------------------------------------------------------------------------------
// `EventSelect_RefreshPeakList` (0x00203d40, `cUITemplate_MAP::setupPeakInfo`): the peak list's
// info panel. Completed-peak checks, lock boxes and the help text of the highlighted peak; in the
// pause and transport styles the panel also lists the peak's race medals, freestyle results,
// missions, collectibles and earnings (peak 1..3), or the whole mountain's totals and the
// completion percentage (the mountain entry of the list).
//
// Split by the old body's blocks: the interface lookups and the character id, the transport
// popup shows, the three-peak check loop, the lock boxes, the help text and the selected peak,
// the per-peak panel (header, race medals, freestyle, missions/collectibles, earnings) and the
// mountain panel (gold, missions, collectibles, highlights, the float percentage).

pub mod peaklist {
    use super::*;
    use crate::ps2f::FpuF32;

    // -----------------------------------------------------------------------------------------
    // Register-level callees (addresses of the old body's `jal` targets).

    /// `BE_GetRiderCharacter(slot)` (`cBELibrary_getCharacterID`).
    const GET_RIDER_CHARACTER: u32 = 0x0014_a080;
    /// `BERewardInt_IsPeakGoalComplete(rew, 0, char, peak, tier)` (`cBERewardInterface_isTrophyOwned`).
    const IS_TROPHY_OWNED: u32 = 0x0015_7bf0;
    /// `BERewardInt_GetEventBestPlace(rew, 0, char, kind, track)` (`cBERewardInterface_getTrackMedal`);
    /// `-1` is "no medal".
    const GET_TRACK_MEDAL: u32 = 0x0015_8910;
    /// `BEMissionInt_CountCompletedOnPeak(mis, peak)`.
    const COUNT_COMPLETED_ON_PEAK: u32 = 0x0015_43e0;
    /// `BEMissionInt_CountMissionsOnPeak(mis, peak)`.
    const COUNT_MISSIONS_ON_PEAK: u32 = 0x0015_4368;
    /// `BEMissionInt_CountCollectedOnPeak(mis, rider, peak)`.
    const COUNT_COLLECTED_ON_PEAK: u32 = 0x0015_35c0;
    /// `BEMissionInt_GetPeakCollectibleTotal(mis, peak)`.
    const PEAK_COLLECTIBLE_TOTAL: u32 = 0x0015_3390;
    /// `BERewardInt_GetMissionThreshold(rew, peak, tier)` (`getChallengesMedalTarget`).
    const CHALLENGES_TARGET: u32 = 0x0015_8890;
    /// `BERewardInt_GetCollectibleThreshold(rew, peak, tier)` (`getCollectibleMedalTarget`).
    const COLLECTIBLES_TARGET: u32 = 0x0015_8870;
    /// `BERewardInt_GetPointsThreshold(rew, peak)` (`getEarningsTarget`).
    const EARNINGS_TARGET: u32 = 0x0015_88b0;
    /// `BEEconInt_GetRiderTotalEarned(econ, rider)` (`getTotalMoneyEarned1`).
    const TOTAL_EARNED: u32 = 0x0015_09f8;
    /// `BEScoreInt_GetRecordLevel(score, i)` (`getCurrentHighlightLevel`).
    const RECORD_LEVEL: u32 = 0x0015_52b0;
    /// `UStr_Sprintf(wide_dst, wide_fmt, ...)`.
    const UNICODE_SPRINTF: u32 = 0x002c_26d0;

    /// Interface kinds `cBE_getInterface(be, kind)` is asked for.
    const INTERFACE_REWARD: u64 = 13;
    const INTERFACE_MISSION: u64 = 10;
    const INTERFACE_ECON: u64 = 11;
    const INTERFACE_SCORE: u64 = 8;

    // -----------------------------------------------------------------------------------------
    // Layouts.

    /// `cUIText`/`cUIThing` virtual slots (byte offsets in the `{ i16 delta; i16; u32 fn }` table).
    const SLOT_SET_STATIC: u32 = 0x40;
    const SLOT_SET_VISIBLE: u32 = 0x48;
    /// The list widget's highlighted entry (`+0xa0`) and its `peak` field (`+0x18`).
    const LIST_SELECTION: u32 = 0xa0;
    const SELECTION_PEAK: u32 = 0x18;
    /// The text database at `SSXApp + 0x8c`: its table pointer sits at `+4` (not `+8`), the
    /// `getStringByHash` slot at byte offset `0x20` of the table.
    const APP_LOCALE: u32 = 0x8c;
    const LOCALE_TABLE: u32 = 0x04;
    const LOCALE_SLOT_GET_STRING: u32 = 0x20;

    /// `kPeakFreestyleLocations[3][5]` (`0x6c` bytes per entry); the race table is the head's
    /// `PEAK_RACE_LOCATIONS` (`[3][4]`).
    const PEAK_FREESTYLE_LOCATIONS: u32 = 0x0047_86e0;
    const RACE_ROW: u32 = 4 * loc::SIZE; // 0x1b0
    const FREESTYLE_ROW: u32 = 5 * loc::SIZE; // 0x21c

    /// The completion percentage's constants: `1/14`, `1/12`, `1/24` as the `.lit4` words the old
    /// body loads gp-relative (bit patterns `0x3d924925`, `0x3daaaaab`, `0x3d2aaaab`; read at call
    /// time, not copied), and the `lui`-built `20.0`, `100.0` and `99.0`.
    const GP_RECIP_14: i32 = -0x552c; // 0x0049dbc4
    const GP_RECIP_12: i32 = -0x5528; // 0x0049dbc8
    const GP_RECIP_24: i32 = -0x5524; // 0x0049dbcc
    const F_20: u32 = 0x41a0_0000;
    const F_100: u32 = 0x42c8_0000;
    const F_99: u32 = 0x42c6_0000;

    /// Scratch below `sp` (the old frame's name, wide-string and text buffers): two 32-byte name
    /// buffers, the 200-halfword wide buffer and the 32-byte text buffer of the per-peak panel.
    const NAME1: u32 = 0x000; // char[32]
    const NAME2: u32 = 0x020; // char[32]
    const WIDE: u32 = 0x040; // unsigned short[200] (0x190 bytes)
    const TEXT_PEAK: u32 = 0x1d0; // char[32] (per-peak panel)
    const TEXT_MOUNTAIN: u32 = 0x040; // char[32] (mountain panel)
    const SCRATCH: u32 = 0x240;

    // -----------------------------------------------------------------------------------------
    // Strings (symbol or text; addresses from the generated twin).

    const STR_PEAK_LIST_ART: u32 = 0x0047_0ae8; // "SP_PeakList Art"
    const STR_PHL: u32 = 0x004a_2648; // "phl"
    const STR_LOCKS: u32 = 0x004a_2610; // "Locks"
    const STR_PEAKLISTCHECK0: u32 = 0x0047_0af8; // "peaklistcheck0"
    const STR_PEAKLIST_EMPTYBOX0: u32 = 0x0047_0b08; // "peaklist emptybox0"
    const STR_LOCK0: u32 = 0x004a_2650; // "lock0"
    const STR_PEAKLIST_CHECK_FMT: u32 = 0x0047_0b20; // "peaklist check%d"
    const STR_MOUNTAIN: u32 = 0x0047_0610; // "Mountain"
    const STR_PEAKNO: u32 = 0x004a_25d8; // "PEAKno"
    const STR_PDA_PEAKNO_BACK: u32 = 0x0047_0548; // "pdaPEAKno back"
    const STR_FE_PEAKNO_BACK: u32 = 0x0047_0558; // "fePEAKno back"
    const STR_LOCK_FMT: u32 = 0x004a_2658; // "lock%d"
    const STR_EMPTYBOX_FMT: u32 = 0x0047_0b38; // "peaklist emptybox%d"
    const STR_HELP_TEXT: u32 = 0x0047_0578; // "HelpText"
    const STR_SP_PEAK_LIST: u32 = 0x0047_0600; // "SP_PeakList"
    const STR_SP_GAME_INFO: u32 = 0x0047_0568; // "SP_GameInfo"
    const STR_CHOOSE_SEL_MODE: u32 = 0x0047_0b50; // "kT_FEChoosePeakSelMode"
    const STR_HELP_ON_PEAK: u32 = 0x0047_0b68; // "kT_MAPHELPOnPeak"
    const STR_UNLOCK_PEAK2: u32 = 0x0047_0b80; // "kT_10HELPUnlockPeak2"
    const STR_LOCKED_PEAK2: u32 = 0x0047_0b98; // "kT_MAPHELPLockedPeak2"
    const STR_UNLOCK_PEAK3: u32 = 0x0047_0bb0; // "kT_10HELPUnlockPeak3"
    const STR_LOCKED_PEAK3: u32 = 0x0047_0bc8; // "kT_MAPHELPLockedPeak3"
    const STR_INFO_LABEL_TITLE: u32 = 0x0047_0be0; // "SP_InfoLabelTitle"
    const STR_NUM_GOALS: u32 = 0x0047_0bf8; // "kT_CMNPeakNumGoals"
    const STR_FMT_PAIR: u32 = 0x004a_2398; // "%d / %d"
    const STR_RACE_GOAL: u32 = 0x0047_0c10; // "SP_RaceGoal"
    const STR_RACE_CHECK: u32 = 0x0047_0c20; // "SP_Racecheck"
    const STR_FREESTYLE_GOAL: u32 = 0x0047_0c30; // "SP_FreestyleGoal"
    const STR_FMT_OF_5: u32 = 0x004a_2660; // "%d / 5"
    const STR_FREESTYLE_CHECK: u32 = 0x0047_0c48; // "SP_Freestylecheck"
    const STR_FREERIDE_GOAL: u32 = 0x0047_0c60; // "SP_FreerideGoal"
    const STR_FMT_OF_2: u32 = 0x004a_2668; // "%d / 2"
    const STR_FREERIDE_CHECK: u32 = 0x0047_0c70; // "SP_Freeridecheck"
    const STR_EARNINGS_GOAL: u32 = 0x0047_0c88; // "SP_EarningsGoal"
    const STR_FMT_OF_1: u32 = 0x004a_2670; // "%d / 1"
    const STR_EARNINGS_CHECK: u32 = 0x0047_0c98; // "SP_Earningscheck"
    const STR_SP_INFO: u32 = 0x004a_2608; // "SP_Info"
    const STR_STAT1_LABEL: u32 = 0x0047_0cb0; // "SP_GameStat1Label"
    const STR_GOLD_COLON: u32 = 0x0047_0cc8; // "kT_MAPGoldColon"
    const STR_STAT1: u32 = 0x0047_0cd8; // "SP_GameStat1"
    const STR_FMT_OF_14: u32 = 0x004a_2678; // "%d / 14"
    const STR_STAT1_CHECK: u32 = 0x0047_0ce8; // "SP_GameStat1check"
    const STR_STAT2: u32 = 0x0047_0d00; // "SP_GameStat2"
    const STR_FMT_OF_12: u32 = 0x004a_2680; // "%d / 12"
    const STR_STAT2_CHECK: u32 = 0x0047_0d10; // "SP_GameStat2check"
    const STR_STAT2_LABEL: u32 = 0x0047_0d28; // "SP_GameStat2Label"
    const STR_RIVAL_COLON: u32 = 0x0047_0d40; // "kT_MAPRivalChalColon"
    const STR_STAT3: u32 = 0x0047_0d58; // "SP_GameStat3"
    const STR_STAT3_CHECK: u32 = 0x0047_0d68; // "SP_GameStat3check"
    const STR_STAT4: u32 = 0x0047_0d80; // "SP_GameStat4"
    const STR_STAT4_CHECK: u32 = 0x0047_0d90; // "SP_GameStat4check"
    const STR_STAT5_LABEL: u32 = 0x0047_0da8; // "SP_GameStat5Label"
    const STR_CAREER_COLON: u32 = 0x0047_0dc0; // "kT_MAPCareerHighColon"
    const STR_STAT5: u32 = 0x0047_0dd8; // "SP_GameStat5"
    const STR_FMT_OF_24: u32 = 0x004a_2688; // "%d / 24"
    const STR_STAT5_CHECK: u32 = 0x0047_0de8; // "SP_GameStat5check"
    const STR_GAME_COMPLETE: u32 = 0x0047_0e00; // "SP_GameComplete"
    const STR_FMT_PERCENT: u32 = 0x004a_2690; // "%d%%"

    /// The twelve gold goals of the mountain panel: `(gameEvent, location)` in call order
    /// (`RIVALTIME, TIME_PEAK1, RIVALPOINTS, POINTS_PEAK1` at `ABC1 = 0xe`, the same four with
    /// `TIME_PEAK2/POINTS_PEAK2` at `DBC2 = 0xf`, `TIME_PEAK3/POINTS_PEAK3` at `EBC3 = 0x10`).
    const GOLD_GOALS: [(u64, u64); 12] = [
        (4, 0xe),
        (6, 0xe),
        (5, 0xe),
        (9, 0xe),
        (4, 0xf),
        (7, 0xf),
        (5, 0xf),
        (0xa, 0xf),
        (4, 0x10),
        (8, 0x10),
        (5, 0x10),
        (0xb, 0x10),
    ];
    /// Goal kinds the mountain panel does not count (`isKind` is a plain compare).
    const RACE_SKIPPED_KINDS: [u64; 4] = [4, 6, 7, 8];
    const FREESTYLE_SKIPPED_KINDS: [u64; 4] = [5, 9, 10, 11];

    // -----------------------------------------------------------------------------------------
    // The function.

    /// The backend interfaces and the rider's character id (`s5`, the frame words, `s7`).
    #[derive(Clone, Copy)]
    struct Interfaces {
        reward: u64,
        mission: u64,
        econ: u64,
        score: u64,
        character: u64,
    }

    /// `cBE_getInterface(cBE_getBE(), kind)`.
    fn get_interface(c: &mut Cpu, kind: u64) -> R<u64> {
        let library = call(c, GET_LIBRARY, &[])?;
        call(c, GET_INTERFACE, &[library, kind])
    }

    /// The four interfaces, then `cBELibrary_getCharacterID(0)`.
    fn lookup_interfaces(c: &mut Cpu) -> R<Interfaces> {
        let reward = get_interface(c, INTERFACE_REWARD)?;
        let mission = get_interface(c, INTERFACE_MISSION)?;
        let econ = get_interface(c, INTERFACE_ECON)?;
        let score = get_interface(c, INTERFACE_SCORE)?;
        let character = call(c, GET_RIDER_CHARACTER, &[0])?;
        Ok(Interfaces {
            reward,
            mission,
            econ,
            score,
            character,
        })
    }

    /// `show` or `hide` the named widget; returns the callee's `v0`.
    fn mark(c: &mut Cpu, this: u64, name: u32, on: bool) -> R<u64> {
        if on {
            show(c, this, name)
        } else {
            hide(c, this, name)
        }
    }

    /// `sprintf(text, format, args..)` then `cUIText_setAsciiString(widget, text)`; returns the
    /// latter's `v0`. At most two format arguments (`a2`, `a3`).
    fn put_text(c: &mut Cpu, widget: u64, format: u32, args: &[u64], text: u32) -> R<u64> {
        let mut words = [0u64; 4];
        words[0] = sx(text);
        words[1] = format as u64;
        words[2..2 + args.len()].copy_from_slice(args);
        call(c, SPRINTF, &words[..2 + args.len()])?;
        call(c, SET_ASCII, &[widget, sx(text)])
    }

    /// Look the widget up by name, then `put_text`.
    fn text_row(
        c: &mut Cpu,
        this: u64,
        widget_name: u32,
        format: u32,
        args: &[u64],
        text: u32,
    ) -> R<u64> {
        let widget = find_named(c, this, widget_name)?;
        put_text(c, widget, format, args, text)
    }

    /// A caption: look the text widget up, then `cUIText_setUnicodeStringByID(widget,
    /// GetHashValue32(id_name))`.
    fn caption(c: &mut Cpu, this: u64, widget_name: u32, id_name: u32) -> R<()> {
        let widget = find_named(c, this, widget_name)?;
        let hash = call(c, STR_HASH, &[id_name as u64])?;
        call(c, SET_TEXT_ID, &[widget, hash])?;
        Ok(())
    }

    /// Address of `table[peak][k]` (`row` bytes per peak, `loc::SIZE` per goal).
    fn goal_entry(table: u32, row: u32, peak: u64, k: u32) -> u32 {
        table
            .wrapping_add((peak as u32).wrapping_mul(row))
            .wrapping_add(k.wrapping_mul(loc::SIZE))
    }

    /// The `(location, gameEvent)` words of a goal entry (the old body copied the whole
    /// `tMapLocation` to its frame and read these two words back; the table is read-only).
    fn goal_words(c: &mut Cpu, entry: u32) -> (u64, u64) {
        let location = c.lw(entry.wrapping_add(loc::LOCATION));
        let event = c.lw(entry.wrapping_add(loc::GAME_EVENT));
        (location, event)
    }

    /// `getTrackMedal(rew, 0, char, event, location)`.
    fn track_medal(c: &mut Cpu, env: &Interfaces, event: u64, location: u64) -> R<u64> {
        call(
            c,
            GET_TRACK_MEDAL,
            &[env.reward, 0, env.character, event, location],
        )
    }

    /// `EventSelect_RefreshPeakList(this)`: `this` is the template. Returns what the old body
    /// leaves in `v0`: the last show/hide or text call of the path taken (`0` when the list widget
    /// is missing, the list widget when nothing is highlighted, `1` in the map styles below 2).
    pub fn refresh_peak_list(c: &mut Cpu, this: u64) -> R<u64> {
        let env = lookup_interfaces(c)?;
        transport_widgets(c, this)?;
        hide(c, this, STR_PEAKLISTCHECK0)?;
        hide(c, this, STR_PEAKLIST_EMPTYBOX0)?;
        hide(c, this, STR_LOCK0)?;
        lend(c, SCRATCH, |c, scratch| body(c, this, env, scratch))
    }

    /// The transport popup hides the peak list art, the highlight and the lock icons; otherwise
    /// they are shown.
    fn transport_widgets(c: &mut Cpu, this: u64) -> R<()> {
        let popup = rd(c, this, map::POPUP_ACTIVE);
        for &name in &[STR_PEAK_LIST_ART, STR_PHL, STR_LOCKS] {
            if popup == 0 {
                show(c, this, name)?;
            } else {
                hide(c, this, name)?;
            }
        }
        Ok(())
    }

    /// Everything that needs the name buffers: the checks, the mountain widget, the lock boxes,
    /// then the highlighted peak's info.
    fn body(c: &mut Cpu, this: u64, env: Interfaces, scratch: u32) -> R<u64> {
        let name1 = scratch.wrapping_add(NAME1);
        let name2 = scratch.wrapping_add(NAME2);
        peak_check_marks(c, this, &env, name1)?;
        if gpw(c, GP_MAP_STYLE) < 2 {
            hide_mountain_entry(c, this)?;
        }
        lock_boxes(c, this, name1, name2)?;
        selected_peak_info(c, this, &env, scratch)
    }

    /// `peaklist check1..3`: shown when the peak's four trophies are all owned.
    fn peak_check_marks(c: &mut Cpu, this: u64, env: &Interfaces, name: u32) -> R<()> {
        for peak in 0..3u64 {
            call(
                c,
                SPRINTF,
                &[sx(name), STR_PEAKLIST_CHECK_FMT as u64, peak + 1],
            )?;
            let mut all_owned = true;
            for tier in 0..4u64 {
                let owned = call(
                    c,
                    IS_TROPHY_OWNED,
                    &[env.reward, 0, env.character, peak, tier],
                )?;
                if owned == 0 {
                    all_owned = false;
                    break;
                }
            }
            mark(c, this, name, all_owned)?;
        }
        Ok(())
    }

    /// Map style below the pause style: the "Mountain" widget becomes static and invisible.
    fn hide_mountain_entry(c: &mut Cpu, this: u64) -> R<()> {
        let mountain = find_named(c, this, STR_MOUNTAIN)?;
        wcall(c, mountain, SLOT_SET_STATIC, &[1])?;
        wcall(c, mountain, SLOT_SET_VISIBLE, &[0])?;
        Ok(())
    }

    /// `PEAKno`, its two backs, then the lock and empty boxes of peaks 1..3.
    fn lock_boxes(c: &mut Cpu, this: u64, name1: u32, name2: u32) -> R<()> {
        hide(c, this, STR_PEAKNO)?;
        hide(c, this, STR_PDA_PEAKNO_BACK)?;
        hide(c, this, STR_FE_PEAKNO_BACK)?;
        for i in 0..3u32 {
            let number = (i + 1) as u64;
            call(c, SPRINTF, &[sx(name1), STR_LOCK_FMT as u64, number])?;
            call(c, SPRINTF, &[sx(name2), STR_EMPTYBOX_FMT as u64, number])?;
            let state = gpw(c, GP_MAP_STATE);
            if state == 0 && rd(c, this, map::PEAK_UNLOCKED + 4 * i) == 0 {
                hide(c, this, name2)?;
            } else {
                hide(c, this, name1)?;
                if gpw(c, GP_MAP_STYLE) < 2 {
                    hide(c, this, name2)?;
                }
            }
        }
        Ok(())
    }

    /// The help text, the list widget and the peak it highlights; then that peak's panel (a peak
    /// below 3) or the mountain panel.
    fn selected_peak_info(c: &mut Cpu, this: u64, env: &Interfaces, scratch: u32) -> R<u64> {
        let title = find_named(c, this, STR_HELP_TEXT)?;
        wcall(c, title, SLOT_SET_VISIBLE, &[0])?;
        let list = find_named(c, this, STR_SP_PEAK_LIST)?;
        if list == 0 {
            return Ok(list);
        }
        let selection = rd(c, list, LIST_SELECTION);
        if selection == 0 {
            return Ok(list);
        }
        let peak = rd(c, selection, SELECTION_PEAK);
        if (peak as i64) < 3 {
            peak_panel(c, this, env, title, selection, scratch)
        } else {
            mountain_panel(c, this, env, scratch)
        }
    }

    // -----------------------------------------------------------------------------------------
    // The per-peak panel.

    /// Peak 1..3: the help text for the peak's lock state and the map style; in the pause and
    /// transport styles also the goal rows.
    fn peak_panel(
        c: &mut Cpu,
        this: u64,
        env: &Interfaces,
        title: u64,
        selection: u64,
        scratch: u32,
    ) -> R<u64> {
        hide(c, this, STR_SP_GAME_INFO)?;
        let peak = rd(c, selection, SELECTION_PEAK);
        wcall(c, title, SLOT_SET_VISIBLE, &[1])?;
        let unlocked = c.lw((this as u32)
            .wrapping_add((peak as u32) << 2)
            .wrapping_add(map::PEAK_UNLOCKED));
        let compact = gpw(c, GP_MAP_STYLE) < 2;
        let help = if unlocked != 0 {
            if compact {
                STR_CHOOSE_SEL_MODE
            } else {
                STR_HELP_ON_PEAK
            }
        } else if peak == 1 {
            if compact {
                STR_UNLOCK_PEAK2
            } else {
                STR_LOCKED_PEAK2
            }
        } else if compact {
            STR_UNLOCK_PEAK3
        } else {
            STR_LOCKED_PEAK3
        };
        let hash = call(c, STR_HASH, &[help as u64])?;
        call(c, SET_TEXT_ID, &[title, hash])?;
        // The style is read again after the text call; below the pause style the old body returns
        // the compare result (1) in v0.
        if gpw(c, GP_MAP_STYLE) < 2 {
            return Ok(1);
        }
        goal_rows(c, this, env, peak, scratch)
    }

    /// The pause/transport rows of a peak: the goal count header, race medals, freestyle results,
    /// missions and collectibles, earnings. Returns the last show/hide call's `v0`.
    fn goal_rows(c: &mut Cpu, this: u64, env: &Interfaces, peak: u64, scratch: u32) -> R<u64> {
        let text = scratch.wrapping_add(TEXT_PEAK);
        peak_goals_header(c, this, peak, scratch)?;

        // Race goals: four events per peak, three on the last.
        let count: u64 = if peak == 2 { 3 } else { 4 };
        let race = count_medals(c, env, PEAK_RACE_LOCATIONS, RACE_ROW, peak, count as u32)?;
        text_row(c, this, STR_RACE_GOAL, STR_FMT_PAIR, &[race, count], text)?;
        mark(c, this, STR_RACE_CHECK, (race as i64) >= (count as i64))?;

        // Freestyle goals: five per peak.
        let freestyle = count_medals(c, env, PEAK_FREESTYLE_LOCATIONS, FREESTYLE_ROW, peak, 5)?;
        text_row(
            c,
            this,
            STR_FREESTYLE_GOAL,
            STR_FMT_OF_5,
            &[freestyle],
            text,
        )?;
        mark(c, this, STR_FREESTYLE_CHECK, (freestyle as i64) >= 5)?;

        // Missions and collectibles: one medal each when the peak's counts reach their targets.
        let completed = call(c, COUNT_COMPLETED_ON_PEAK, &[env.mission, peak])?;
        let mission_target = call(c, CHALLENGES_TARGET, &[env.reward, peak, 3])?;
        let mut medals = ((completed as i64) < (mission_target as i64)) as u64 ^ 1;
        let collected = call(c, COUNT_COLLECTED_ON_PEAK, &[env.mission, 0, peak])?;
        let collect_target = call(c, COLLECTIBLES_TARGET, &[env.reward, peak, 3])?;
        if !((collected as i64) < (collect_target as i64)) {
            medals = add32(medals, 1);
        }
        text_row(c, this, STR_FREERIDE_GOAL, STR_FMT_OF_2, &[medals], text)?;
        mark(c, this, STR_FREERIDE_CHECK, (medals as i64) >= 2)?;

        // Earnings: reached when the peak's target is below the total earned (unsigned compare).
        let earned = call(c, TOTAL_EARNED, &[env.econ, 0])?;
        let target = call(c, EARNINGS_TARGET, &[env.reward, peak])?;
        let reached = (target < earned) as u64;
        text_row(c, this, STR_EARNINGS_GOAL, STR_FMT_OF_1, &[reached], text)?;
        mark(c, this, STR_EARNINGS_CHECK, (reached as i64) > 0)
    }

    /// `SP_InfoLabelTitle` gets the localised "peak %d goals" format filled with `peak + 1`
    /// (wide string through the text database's `getStringByHash` slot).
    fn peak_goals_header(c: &mut Cpu, this: u64, peak: u64, scratch: u32) -> R<()> {
        let label = find_named(c, this, STR_INFO_LABEL_TITLE)?;
        let app = gpw(c, GP_APP);
        let locale = rd(c, app, APP_LOCALE);
        let table = rd(c, locale, LOCALE_TABLE) as u32;
        let delta = c.lh(table.wrapping_add(LOCALE_SLOT_GET_STRING));
        let receiver = add32(locale, delta as u32);
        let hash = call(c, STR_HASH, &[STR_NUM_GOALS as u64])?;
        let function = c.lw(table.wrapping_add(LOCALE_SLOT_GET_STRING + 4)) as u32;
        let format = call(c, function, &[receiver, hash])?;
        let wide = sx(scratch.wrapping_add(WIDE));
        call(c, UNICODE_SPRINTF, &[wide, format, add32(peak, 1)])?;
        call(c, SET_WIDE, &[label, wide])?;
        Ok(())
    }

    /// How many of the `count` goals of `table[peak]` have a medal (`getTrackMedal != -1`, a
    /// whole-register compare).
    fn count_medals(
        c: &mut Cpu,
        env: &Interfaces,
        table: u32,
        row: u32,
        peak: u64,
        count: u32,
    ) -> R<u64> {
        let mut found = 0u64;
        for k in 0..count {
            let (location, event) = goal_words(c, goal_entry(table, row, peak, k));
            let medal = track_medal(c, env, event, location)?;
            if medal != u64::MAX {
                found = add32(found, 1);
            }
        }
        Ok(found)
    }

    // -----------------------------------------------------------------------------------------
    // The mountain panel.

    /// How many goals of `table[peak]` outside `skipped` kinds have at most a bronze medal
    /// (`getTrackMedal <= 1` as an unsigned whole-register compare, `!(1 < medal)`).
    fn count_not_skipped(
        c: &mut Cpu,
        env: &Interfaces,
        table: u32,
        row: u32,
        peak: u64,
        count: u32,
        skipped: [u64; 4],
    ) -> R<u64> {
        let mut found = 0u64;
        for k in 0..count {
            let (location, event) = goal_words(c, goal_entry(table, row, peak, k));
            if skipped.contains(&event) {
                continue;
            }
            let medal = track_medal(c, env, event, location)?;
            if !(1 < medal) {
                found = add32(found, 1);
            }
        }
        Ok(found)
    }

    /// The entry for the whole mountain: the totals of the three peaks and the completion
    /// percentage. Returns the last text call's `v0`.
    fn mountain_panel(c: &mut Cpu, this: u64, env: &Interfaces, scratch: u32) -> R<u64> {
        let text = scratch.wrapping_add(TEXT_MOUNTAIN);
        show(c, this, STR_SP_GAME_INFO)?;
        hide(c, this, STR_SP_INFO)?;
        caption(c, this, STR_STAT1_LABEL, STR_GOLD_COLON)?;

        // Race and freestyle goals done: a medal result of 0 or 1 as an unsigned whole-register
        // compare (so the "no medal" -1 does not count); some goal kinds are not counted.
        let mut done = 0u64;
        for peak in 0..3u64 {
            let race_count = if peak == 2 { 3 } else { 4 };
            let n = count_not_skipped(
                c,
                env,
                PEAK_RACE_LOCATIONS,
                RACE_ROW,
                peak,
                race_count,
                RACE_SKIPPED_KINDS,
            )?;
            done = add32(done, n as u32);
            let n = count_not_skipped(
                c,
                env,
                PEAK_FREESTYLE_LOCATIONS,
                FREESTYLE_ROW,
                peak,
                5,
                FREESTYLE_SKIPPED_KINDS,
            )?;
            done = add32(done, n as u32);
        }
        text_row(c, this, STR_STAT1, STR_FMT_OF_14, &[done], text)?;
        mark(c, this, STR_STAT1_CHECK, (done as i64) >= 14)?;

        // Gold medals on the three mountain courses.
        let widget = find_named(c, this, STR_STAT2)?;
        let mut gold = 0u64;
        for &(event, location) in GOLD_GOALS.iter() {
            let medal = track_medal(c, env, event, location)?;
            if medal != u64::MAX {
                gold = add32(gold, 1);
            }
        }
        put_text(c, widget, STR_FMT_OF_12, &[gold], text)?;
        mark(c, this, STR_STAT2_CHECK, (gold as i64) >= 12)?;

        // Missions completed over all missions.
        caption(c, this, STR_STAT2_LABEL, STR_RIVAL_COLON)?;
        let mut completed = 0u64;
        let mut missions = 0u64;
        for peak in 0..3u64 {
            let n = call(c, COUNT_COMPLETED_ON_PEAK, &[env.mission, peak])?;
            completed = add32(completed, n as u32);
            let n = call(c, COUNT_MISSIONS_ON_PEAK, &[env.mission, peak])?;
            missions = add32(missions, n as u32);
        }
        text_row(
            c,
            this,
            STR_STAT3,
            STR_FMT_PAIR,
            &[completed, missions],
            text,
        )?;
        mark(
            c,
            this,
            STR_STAT3_CHECK,
            (completed as i64) >= (missions as i64),
        )?;

        // Collectibles collected over all collectibles.
        let mut collected = 0u64;
        let mut collectibles = 0u64;
        for peak in 0..3u64 {
            let n = call(c, COUNT_COLLECTED_ON_PEAK, &[env.mission, 0, peak])?;
            collected = add32(collected, n as u32);
            let n = call(c, PEAK_COLLECTIBLE_TOTAL, &[env.mission, peak])?;
            collectibles = add32(collectibles, n as u32);
        }
        text_row(
            c,
            this,
            STR_STAT4,
            STR_FMT_PAIR,
            &[collected, collectibles],
            text,
        )?;
        mark(
            c,
            this,
            STR_STAT4_CHECK,
            (collected as i64) >= (collectibles as i64),
        )?;

        // Highlight levels over the eight record slots (the text is formatted before the widget
        // lookup, as the old body did).
        caption(c, this, STR_STAT5_LABEL, STR_CAREER_COLON)?;
        let mut highlights = 0u64;
        for slot in 0..8u64 {
            let n = call(c, RECORD_LEVEL, &[env.score, slot])?;
            highlights = add32(highlights, n as u32);
        }
        call(c, SPRINTF, &[sx(text), STR_FMT_OF_24 as u64, highlights])?;
        let widget = find_named(c, this, STR_STAT5)?;
        call(c, SET_ASCII, &[widget, sx(text)])?;
        mark(c, this, STR_STAT5_CHECK, (highlights as i64) >= 24)?;

        let percent = completion_percent(
            c,
            [
                done,
                gold,
                completed,
                missions,
                collected,
                collectibles,
                highlights,
            ],
        );
        text_row(
            c,
            this,
            STR_GAME_COMPLETE,
            STR_FMT_PERCENT,
            &[percent],
            text,
        )
    }

    /// The overall completion percentage as the PS2 FPU computes it (single precision, each
    /// operation truncating and in the old order):
    /// `((done/14 + gold/12) + completed/missions + collected/collectibles + highlights/24) * 20`,
    /// where `/14`, `/12`, `/24` are multiplications by the loaded `.lit4` reciprocals and the
    /// two ratios are real `div.s` (a zero divisor saturates, it never traps). Exactly `100.0`
    /// is `100`; otherwise the truncated value, but `99` from `99.0` up (so a nearly complete
    /// game never shows 100). The result is the `s0` register: sign-extended into the format's
    /// argument.
    fn completion_percent(c: &mut Cpu, totals: [u64; 7]) -> u64 {
        let [
            done,
            gold,
            completed,
            missions,
            collected,
            collectibles,
            highlights,
        ] = totals;
        let float = |v: u64| FpuF32::from_i32(v as u32 as i32);
        let recip_14 = FpuF32(gpw(c, GP_RECIP_14) as u32);
        let recip_12 = FpuF32(gpw(c, GP_RECIP_12) as u32);
        let recip_24 = FpuF32(gpw(c, GP_RECIP_24) as u32);
        let mission_ratio = float(completed).div(float(missions));
        let collect_ratio = float(collected).div(float(collectibles));
        let sum = float(done) * recip_14;
        let gold_part = float(gold) * recip_12;
        let highlight_part = float(highlights) * recip_24;
        let sum = sum + gold_part;
        let sum = sum + mission_ratio;
        let sum = sum + collect_ratio;
        let sum = sum + highlight_part;
        let percent = sum * FpuF32(F_20);
        if percent.eq_s(FpuF32(F_100)) {
            return 100;
        }
        let truncated = sx(percent.to_i32() as u32);
        if FpuF32(F_99).le(percent) {
            return 99;
        }
        truncated
    }

    pub fn refresh_peak_list_a(c: &mut Cpu) {
        adapt(c, refresh_peak_list_a_entry)
    }

    fn refresh_peak_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(refresh_peak_list(c, this)?))
    }

    pub const ENTRIES: &[(u32, GuestFn, &str)] = &[(
        0x0020_3d40,
        refresh_peak_list_a,
        "EventSelect_RefreshPeakList",
    )];
}

// ---------------------------------------------------------------------------------------------
// `EventSelect_RefreshPeakGoals` (0x00205098, `cUITemplate_MAP::setupPeakGoals`): the goal panel
// of the current peak.

/// `EventSelect_RefreshPeakGoals`: the title, the peak name, the optional event path, the four
/// trophy checks, then one panel per goal group (race, freestyle, freeride, earnings).
pub mod peakgoals {
    use super::*;

    // -----------------------------------------------------------------------------------------
    // Callees (register-level code this function still calls, by address).

    const TRACK_NAME: u32 = 0x0014_4c60; // BENewRaceInt_GetTrackNameByIndex(race, location) -> ascii
    const GET_RIDER_CHARACTER: u32 = 0x0014_a080; // BE_GetRiderCharacter(slot)
    const PEAK_COLLECTIBLE_TOTAL: u32 = 0x0015_3390; // BEMissionInt_GetPeakCollectibleTotal(mis, peak)
    const COUNT_COLLECTED_ON_PEAK: u32 = 0x0015_35c0; // BEMissionInt_CountCollectedOnPeak(mis, rider, peak)
    const COUNT_MISSIONS_ON_PEAK: u32 = 0x0015_4368; // BEMissionInt_CountMissionsOnPeak(mis, peak)
    const COUNT_COMPLETED_ON_PEAK: u32 = 0x0015_43e0; // BEMissionInt_CountCompletedOnPeak(mis, peak)
    const RIDER_TOTAL_EARNED: u32 = 0x0015_09f8; // BEEconInt_GetRiderTotalEarned(econ, rider)
    const IS_PEAK_GOAL_COMPLETE: u32 = 0x0015_7bf0; // BERewardInt_IsPeakGoalComplete(rew, 0, ch, peak, trophy)
    const COLLECTIBLE_THRESHOLD: u32 = 0x0015_8870; // BERewardInt_GetCollectibleThreshold(rew, peak, tier)
    const MISSION_THRESHOLD: u32 = 0x0015_8890; // BERewardInt_GetMissionThreshold(rew, peak, tier)
    const POINTS_THRESHOLD: u32 = 0x0015_88b0; // BERewardInt_GetPointsThreshold(rew, peak)
    const EVENT_BEST_PLACE: u32 = 0x0015_8910; // BERewardInt_GetEventBestPlace(rew, 0, ch, event, location)
    const FORMAT_MONEY: u32 = 0x0019_8af0; // FE_FormatMoney(value) -> ascii
    const EVENT_NAME_TEXT: u32 = 0x001f_d190; // FE_GetEventNameText(kind) -> wide
    const GET_MEDAL_TEXT: u32 = 0x0020_4ff0; // EventSelect_GetMedalText(this, medal) -> wide
    const SHOW_EVENT_PATHS: u32 = 0x0020_6690; // EventSelect_ShowEventPaths(this, name)
    const USTR_COPY: u32 = 0x002c_2508; // UStr_Copy(dst, wide)
    const USTR_FROM_ASCII: u32 = 0x002c_2540; // UStr_FromAscii_2(dst, ascii)
    const USTR_SPRINTF: u32 = 0x002c_26d0; // UStr_Sprintf(dst, wide fmt, ...)
    const USTR_SPRINTF_ASCII_FMT: u32 = 0x002c_27c0; // UStr_SprintfAsciiFmt_2(dst, ascii fmt, ...)

    /// `kPeakFreestyleLocations[3][5]` (race: `PEAK_RACE_LOCATIONS`, from the shared head).
    const PEAK_FREESTYLE_LOCATIONS: u32 = 0x0047_86e0;

    /// Slot `0x48` of a UI widget's table: `setVisible(flag)`.
    const SET_VISIBLE: u32 = 0x48;

    // -----------------------------------------------------------------------------------------
    // Strings (`.rodata`; the text is in the comment).

    const S_HELP_TEXT: u32 = 0x0047_0578; // "HelpText"
    const S_EMPTYBOX3: u32 = 0x0047_0e50; // "peakgoal emptybox3"
    const S_EMPTYBOX2: u32 = 0x0047_0e68; // "peakgoal emptybox2"
    const S_EMPTYBOX1: u32 = 0x0047_0e80; // "peakgoal emptybox1"
    const S_EMPTYBOX0: u32 = 0x0047_0e98; // "peakgoal emptybox0"
    const S_PEAKNO: u32 = 0x004a_25d8; // "PEAKno"
    const S_PDA_PEAKNO_BACK: u32 = 0x0047_0548; // "pdaPEAKno back"
    const S_FE_PEAKNO_BACK: u32 = 0x0047_0558; // "fePEAKno back"
    const S_PEAK1_NAME: u32 = 0x0047_0eb0; // "kT_Peak1name"
    const S_PEAK2_NAME: u32 = 0x0047_0ec0; // "kT_Peak2name"
    const S_PEAK3_NAME: u32 = 0x0047_0ed0; // "kT_Peak3name"
    const S_PEAK_GOALS_FMT: u32 = 0x0047_06d8; // "SPG_Peak%dGoals"
    const S_RACE_GROUP_FMT: u32 = 0x0047_0ee0; // "peak%dracegroup"
    const S_FS_GROUP_FMT: u32 = 0x0047_0ef0; // "peak%dfsgroup"
    const S_FREERIDE_GROUP_FMT: u32 = 0x0047_0f00; // "peak%dfreeridegroup"
    const S_CHECK3: u32 = 0x0047_0f18; // "peakgoal check3"
    const S_CHECK2: u32 = 0x0047_0f28; // "peakgoal check2"
    const S_CHECK1: u32 = 0x0047_0f38; // "peakgoal check1"
    const S_CHECK0: u32 = 0x0047_0f48; // "peakgoal check0"
    const S_CHOOSE_MODE_SEL_EVENT: u32 = 0x0047_0f58; // "kT_FEChooseModeSelEvent"
    const S_RACE_TITLE: u32 = 0x0047_0f70; // "kT_CMNHELPGetMdlRaceRival"
    const S_EVENT_GOAL_TITLE: u32 = 0x0047_0f90; // "SPG_EventGoalTitle"
    const S_PEAK_NUM_RACE_GOAL: u32 = 0x0047_0fa8; // "kT_CMNPeakNumRaceGoal"
    const S_EVENT4_CHECK: u32 = 0x0047_0fc0; // "SPG_Event4check"
    const S_EVENT4_BOX: u32 = 0x0047_0fd0; // "SPG_Event4box"
    const S_EVENT4: u32 = 0x0047_0fe0; // "SPG_Event4"
    const S_EVENT4_BACK: u32 = 0x0047_0ff0; // "SPG_Event4back"
    const S_EVENT3_CHECK: u32 = 0x0047_1000; // "SPG_Event3check"
    const S_EVENT3_BOX: u32 = 0x0047_1010; // "SPG_Event3box"
    const S_EVENT3: u32 = 0x0047_1020; // "SPG_Event3"
    const S_EVENT3_BACK: u32 = 0x0047_1030; // "SPG_Event3back"
    const S_EVENT_CHECK_FMT: u32 = 0x0047_1040; // "SPG_Event%dcheck"
    const S_EVENT_BOX_FMT: u32 = 0x0047_1058; // "SPG_Event%dbox"
    const S_EVENT_BACK_FMT: u32 = 0x0047_1068; // "SPG_Event%dback"
    const S_EVENT_FMT: u32 = 0x0047_1078; // "SPG_Event%d"
    const S_EVENT_GOAL_COMP: u32 = 0x0047_1088; // "SPG_EventGoalComp"
    const S_NUM_COMPLETE: u32 = 0x0047_10a0; // "kT_CMNNumComplete"
    const S_FS_TITLE: u32 = 0x0047_10b8; // "kT_CMNHELPGetMdlFSRival"
    const S_PEAK_NUM_FS_GOAL: u32 = 0x0047_10d0; // "kT_CMNPeakNumFreestyleGoal"
    const S_EVENT_CHECKBOX_FMT: u32 = 0x0047_10f0; // "SPG_Event%dCheckbox"
    const S_CHALLENGE_COLLECT_TITLE: u32 = 0x0047_1108; // "kT_CMNHELPGetMdlChallColl"
    const S_FREERIDE_TITLE: u32 = 0x0047_1128; // "SPG_FreerideTitle"
    const S_PEAK_FR_GOALS: u32 = 0x0047_1140; // "kT_CMNPeakFRGoals"
    const S_CHALLENGE_COMP_NUM: u32 = 0x0047_1158; // "kT_CMNChalCompNum"
    const S_CHALLENGES_LABEL: u32 = 0x0047_1170; // "SPG_ChallengesLabel"
    const S_CHALLENGES_CURRENT: u32 = 0x0047_1188; // "SPG_ChallengesCurrent"
    const S_PLATINUM_AT: u32 = 0x0047_11a0; // "kT_CMNPlatinumAt"
    const S_GOLD_AT: u32 = 0x0047_11b8; // "kT_CMNGoldAt"
    const S_SILVER_AT: u32 = 0x0047_11c8; // "kT_CMNSilverAt"
    const S_BRONZE_AT: u32 = 0x0047_11d8; // "kT_CMNBronzeAt"
    const S_CHALLENGES_CHECK: u32 = 0x0047_11e8; // "SPG_Challengescheck"
    const S_COLLECT_NUM: u32 = 0x0047_1200; // "kT_CMNColllectNum"
    const S_COLLECTABLES_LABEL: u32 = 0x0047_1218; // "SPG_CollectablesLabel"
    const S_COLLECTABLES_CURRENT: u32 = 0x0047_1230; // "SPG_CollectablesCurrent"
    const S_COLLECTABLES_CHECK: u32 = 0x0047_1248; // "SPG_Collectablescheck"
    const S_FREERIDE_COMP: u32 = 0x0047_1260; // "SPG_FreerideComp"
    const S_EARN_TITLE: u32 = 0x0047_1278; // "kT_CMNHELPEarnCashEvChalColl"
    const S_EARNINGS_TITLE: u32 = 0x0047_1298; // "SPG_EarningsTitle"
    const S_PEAK_EARN_GOAL: u32 = 0x0047_12b0; // "kT_CMNPeakEarnGoal"
    const S_EARNINGS_GOAL: u32 = 0x0047_12c8; // "SPG_EarningsGoal"
    const S_EARN_NUM: u32 = 0x0047_12e0; // "kT_CMNEarnNum"
    const S_EARNINGS: u32 = 0x0047_12f0; // "SPG_Earnings"
    const S_YOU_EARNED_NUM: u32 = 0x0047_1300; // "kT_CMNYouEarnedNum"
    const S_EARNINGS_COMP: u32 = 0x0047_1318; // "SPG_EarningsComp"
    const S_EARNINGS_CHECK: u32 = 0x0047_1330; // "SPG_Earningscheck"
    const S_RACE_CAPS: u32 = 0x0046_e548; // "kT_cmnRaceCaps"
    const S_EMPTY: u32 = 0x004a_2560; // ""
    const S_PCT_BIG_S_PCT_S: u32 = 0x004a_2698; // "%S %s"
    const S_PCT_BIG_S_JAM: u32 = 0x004a_26a0; // "%S Jam"
    const S_BRACKET_S: u32 = 0x004a_23c0; // "[%s]"
    const S_PCT_S_PCT_S: u32 = 0x004a_2550; // "%s %s"

    // -----------------------------------------------------------------------------------------
    // The old frame (`addiu sp, sp, -0x4f0`). Every buffer a callee fills keeps the room the old
    // body gave it (the distance to the next buffer). Offsets are from the bottom of the scratch.

    const FRAME: u32 = 0x4f0;
    /// `u16[200]`: the wide text every group builds and hands to `UIText_SetWideString`.
    const WIDE_TEXT: u32 = 0x000;
    /// `char[32]`: `"SPG_Peak%dGoals"`.
    const GROUP_NAME: u32 = 0x190;
    /// `char[24]` (0x20 slot): the event path name.
    const PATH_NAME: u32 = 0x1b0;

    // Race group.
    const R_NAME1: u32 = 0x1b0; // check name (0x20)
    const R_EVENT: u32 = 0x1d0; // event label, wide (0x70)
    const R_MEDAL: u32 = 0x240; // medal text, wide (0x70)
    const R_GOAL: u32 = 0x2b0; // tMapLocation copy (0x70)
    const R_NAME2: u32 = 0x320; // box name; the wide "%S %s" format (0x30)
    const R_NAME3: u32 = 0x350; // back name (0x20)
    const R_FORMAT: u32 = 0x370; // wide "[%s]" / "%s %s" format (0x10)
    const R_NAME4: u32 = 0x380; // label widget name (0x20)

    // Freestyle group.
    const F_EVENT: u32 = 0x1b0; // event label, wide (0x70)
    const F_MEDAL: u32 = 0x220; // medal text, wide (0x70)
    const F_GOAL: u32 = 0x290; // tMapLocation copy (0x70)
    const F_NAME1: u32 = 0x300; // check name; the wide "%S Jam" format (0x20)
    const F_NAME2: u32 = 0x320; // box name (0x20)
    const F_NAME3: u32 = 0x340; // back name (0x20)
    const F_MEDAL_FORMAT: u32 = 0x3a0; // ascii "[%s]" (0x10)
    const F_NAME4: u32 = 0x3b0; // label widget name (0x20)
    const F_PAIR_FORMAT: u32 = 0x3d0; // ascii "%s %s" (0x10)
    const F_NAME5: u32 = 0x3e0; // checkbox name (0x20)

    // Earnings group.
    const E_NUMBER: u32 = 0x1b0; // wide dollar string

    // -----------------------------------------------------------------------------------------
    // Shared pieces.

    /// What the old body fetched once and kept in its frame (`sw`, reloaded with `lw`: the
    /// sign-extended low word) or in `s7` (whole register).
    struct Interfaces {
        race: u64,
        rewards: u64,
        missions: u64,
        economy: u64,
        character: u64,
    }

    /// `cBE_getInterface(cBE_getBE(), kind)`.
    fn interface(c: &mut Cpu, kind: u64) -> R<u64> {
        let library = call(c, GET_LIBRARY, &[])?;
        call(c, GET_INTERFACE, &[library, kind])
    }

    /// Race (0), rewards (13), missions (10), economy (11) and the rider's character.
    fn fetch_interfaces(c: &mut Cpu) -> R<Interfaces> {
        let race = interface(c, 0)?;
        let rewards = interface(c, 0xd)?;
        let missions = interface(c, 0xa)?;
        let economy = interface(c, 0xb)?;
        let character = call(c, GET_RIDER_CHARACTER, &[0])?;
        Ok(Interfaces {
            race: sx(race as u32),
            rewards: sx(rewards as u32),
            missions,
            economy: sx(economy as u32),
            character: sx(character as u32),
        })
    }

    /// `SSXApp->FELocale->getStringByHash(GetHashValue32(key))`: the app is `gp-0x848`, its locale
    /// object `+0x8c`, whose table is at `+4` (slot `0x20`: `{delta, function}`). The table and
    /// the delta are read before the hash call, the function after it (the old order).
    fn locale_text(c: &mut Cpu, key: u32) -> R<u64> {
        let app = gpw(c, GP_APP);
        let locale = rd(c, app, 0x8c);
        let table = rd(c, locale, 4) as u32;
        let delta = c.lh(table.wrapping_add(0x20));
        let receiver = add32(locale, delta as u32);
        let hash = call(c, STR_HASH, &[u64::from(key)])?;
        let target = c.lw(table.wrapping_add(0x24)) as u32;
        call(c, target, &[receiver, hash])
    }

    /// `GetHashValue32(key)` then `text->setUnicodeStringByID(hash)`.
    fn set_title(c: &mut Cpu, title: u64, key: u32) -> R<u64> {
        let hash = call(c, STR_HASH, &[u64::from(key)])?;
        call(c, SET_TEXT_ID, &[title, hash])
    }

    fn hide_all(c: &mut Cpu, this: u64, names: &[u32]) -> R<()> {
        for &name in names {
            hide(c, this, name)?;
        }
        Ok(())
    }

    /// The heading every group sets: the widget `widget_key`, its text `format_key` formatted
    /// with `peak + 1`.
    fn goal_heading(c: &mut Cpu, this: u64, base: u32, widget_key: u32, format_key: u32) -> R<()> {
        let widget = find_named(c, this, widget_key)?;
        let format = locale_text(c, format_key)?;
        let peak = gpw(c, GP_PEAK);
        call(
            c,
            USTR_SPRINTF,
            &[sx(base + WIDE_TEXT), format, addi(peak, 1)],
        )?;
        call(c, SET_WIDE, &[widget, sx(base + WIDE_TEXT)])?;
        Ok(())
    }

    /// The "N of M complete" line every group ends with: `kT_CMNNumComplete` formatted with the
    /// two counts into the widget `widget_key`. Returns what `UIText_SetWideString` answered.
    fn completion_text(
        c: &mut Cpu,
        this: u64,
        base: u32,
        widget_key: u32,
        done: u64,
        total: u64,
    ) -> R<u64> {
        let widget = find_named(c, this, widget_key)?;
        let format = locale_text(c, S_NUM_COMPLETE)?;
        call(
            c,
            USTR_SPRINTF,
            &[sx(base + WIDE_TEXT), format, done, total],
        )?;
        call(c, SET_WIDE, &[widget, sx(base + WIDE_TEXT)])
    }

    /// The address of `table[peak][k]` (`peak * peak_stride + k * 0x6c`, 32-bit wrapping like the
    /// two `mult`s).
    fn goal_source(table: u32, peak: u64, peak_stride: u32, k: i32) -> u32 {
        let per_peak = (peak as u32).wrapping_mul(peak_stride);
        let per_goal = (k as u32).wrapping_mul(loc::SIZE);
        table.wrapping_add(per_peak).wrapping_add(per_goal)
    }

    /// The first two ways a goal names itself, shared by the race and freestyle groups: the
    /// location's own name (`useLocationAsLabel`), else the entry's label text. Returns whether
    /// the label in `event` is done.
    fn location_label(c: &mut Cpu, ifs: &Interfaces, goal: u32, event: u32) -> R<bool> {
        let use_location = c.lw(goal + loc::USE_LOCATION_AS_LABEL);
        let location = c.lw(goal + loc::LOCATION);
        if use_location != 0 {
            let name = call(c, TRACK_NAME, &[ifs.race, location])?;
            call(c, USTR_SPRINTF_ASCII_FMT, &[sx(event), name])?;
            return Ok(true);
        }
        let label = sx(goal + loc::LABEL_NAME);
        let differs = call(c, STRCMP, &[label, u64::from(S_EMPTY)])?;
        if differs != 0 {
            call(c, USTR_FROM_ASCII, &[sx(event), label])?;
            return Ok(true);
        }
        Ok(false)
    }

    /// The compiler's inlined `strcpy(buf, "[%s]")`: `lw` of the first four bytes, `lbu` of the
    /// fifth.
    fn copy_bracket_format(c: &mut Cpu, dst: u32) {
        let word = c.lw(S_BRACKET_S);
        let last = c.lbu(S_BRACKET_S + 4);
        c.sw(dst, word);
        c.sb(dst + 4, last);
    }

    /// The inlined `strcpy(buf, "%s %s")`: `lw` of four bytes, `lhu` of the next two.
    fn copy_pair_format(c: &mut Cpu, dst: u32) {
        let word = c.lw(S_PCT_S_PCT_S);
        let half = c.lhu(S_PCT_S_PCT_S + 4);
        c.sw(dst, word);
        c.sh(dst + 4, half);
    }

    // -----------------------------------------------------------------------------------------
    // The function.

    /// `EventSelect_RefreshPeakGoals(this)` (0x00205098): fills the goal panel of the current
    /// peak. Returns what the last callee left in `v0`: the heading text call of the front-end
    /// style, `3` for a goal group above 3, the last text call of a group, or (earnings) the
    /// check's show/hide.
    pub fn refresh_peak_goals(c: &mut Cpu, this: u64) -> R<u64> {
        lend(c, FRAME, |c, base| refresh_in_frame(c, this, base))
    }

    fn refresh_in_frame(c: &mut Cpu, this: u64, base: u32) -> R<u64> {
        let title = header(c, this)?;
        let ifs = fetch_interfaces(c)?;
        let group = goal_group(c, this, base)?;
        show_selected_path(c, this, base, group)?;
        if let Some(result) = trophy_checks(c, this, &ifs, title)? {
            return Ok(result);
        }
        match group {
            0 => race_goals(c, this, base, &ifs, title),
            1 => freestyle_goals(c, this, base, &ifs, title),
            2 => freeride_goals(c, this, base, &ifs, title),
            3 => earnings_goals(c, this, base, &ifs, title),
            _ => Ok(3),
        }
    }

    /// The title widget, the empty boxes (pre-pause styles), the peak number and its back plate
    /// and the peak's name. Returns the title widget (`s2` of the old body).
    fn header(c: &mut Cpu, this: u64) -> R<u64> {
        let title = find_named(c, this, S_HELP_TEXT)?;
        if gpw(c, GP_MAP_STYLE) < 2 {
            hide_all(
                c,
                this,
                &[S_EMPTYBOX3, S_EMPTYBOX2, S_EMPTYBOX1, S_EMPTYBOX0],
            )?;
        }
        show(c, this, S_PEAKNO)?;
        if gpw(c, GP_MAP_STYLE) == 0 {
            show(c, this, S_FE_PEAKNO_BACK)?;
        } else {
            show(c, this, S_PDA_PEAKNO_BACK)?;
        }
        let name = find_named(c, this, S_PEAKNO)?;
        let peak = gpw(c, GP_PEAK);
        let key = if peak == 0 {
            S_PEAK1_NAME
        } else if peak == 1 {
            S_PEAK2_NAME
        } else {
            S_PEAK3_NAME
        };
        set_title(c, name, key)?;
        Ok(title)
    }

    /// `"SPG_Peak%dGoals"` for the peak, its menu, and that menu's current item (`+0x95`), the
    /// goal group (0 when the widget is missing).
    fn goal_group(c: &mut Cpu, this: u64, base: u32) -> R<u64> {
        let name = base + GROUP_NAME;
        let peak = gpw(c, GP_PEAK);
        call(
            c,
            SPRINTF,
            &[sx(name), u64::from(S_PEAK_GOALS_FMT), addi(peak, 1)],
        )?;
        let menu = find_named(c, this, name)?;
        if menu != 0 {
            Ok(c.lbu(at(menu, 0x95)))
        } else {
            Ok(0)
        }
    }

    /// While a goal is being selected (`mMapState == 1`), highlight the group's event path
    /// (`peak%dracegroup`, `peak%dfsgroup`, `peak%dfreeridegroup`).
    fn show_selected_path(c: &mut Cpu, this: u64, base: u32, group: u64) -> R<()> {
        if gpw(c, GP_MAP_STATE) != 1 {
            return Ok(());
        }
        let name = base + PATH_NAME;
        let format = if group == 0 {
            S_RACE_GROUP_FMT
        } else if group == 1 {
            S_FS_GROUP_FMT
        } else {
            S_FREERIDE_GROUP_FMT
        };
        let peak = gpw(c, GP_PEAK);
        call(c, SPRINTF, &[sx(name), u64::from(format), addi(peak, 1)])?;
        call(c, SHOW_EVENT_PATHS, &[this, sx(name)])?;
        Ok(())
    }

    /// Hide the four checks; in the front-end styles (`mMapStyle < 2`) set the "choose" title
    /// and stop (`Some(result)`); otherwise show the check of each trophy the rider owns.
    fn trophy_checks(c: &mut Cpu, this: u64, ifs: &Interfaces, title: u64) -> R<Option<u64>> {
        hide_all(c, this, &[S_CHECK3, S_CHECK2, S_CHECK1, S_CHECK0])?;
        if gpw(c, GP_MAP_STYLE) < 2 {
            let result = set_title(c, title, S_CHOOSE_MODE_SEL_EVENT)?;
            return Ok(Some(result));
        }
        let checks = [S_CHECK3, S_CHECK2, S_CHECK1, S_CHECK0];
        for (trophy, &check) in checks.iter().enumerate() {
            let peak = gpw(c, GP_PEAK);
            let owned = call(
                c,
                IS_PEAK_GOAL_COMPLETE,
                &[ifs.rewards, 0, ifs.character, peak, trophy as u64],
            )?;
            if owned != 0 {
                show(c, this, check)?;
            }
        }
        Ok(None)
    }

    // -----------------------------------------------------------------------------------------
    // Group 0: the race events (four per peak, three on the third peak).

    fn race_goals(c: &mut Cpu, this: u64, base: u32, ifs: &Interfaces, title: u64) -> R<u64> {
        set_title(c, title, S_RACE_TITLE)?;
        goal_heading(c, this, base, S_EVENT_GOAL_TITLE, S_PEAK_NUM_RACE_GOAL)?;
        hide_all(
            c,
            this,
            &[S_EVENT4_CHECK, S_EVENT4_BOX, S_EVENT4, S_EVENT4_BACK],
        )?;
        let mut count: i32 = 4;
        if gpw(c, GP_PEAK) == 2 {
            count = 3;
            hide_all(
                c,
                this,
                &[S_EVENT3_CHECK, S_EVENT3_BOX, S_EVENT3, S_EVENT3_BACK],
            )?;
        }
        // The old loop is a do-while behind a `count == 0` guard that can never hold.
        let mut done: u32 = 0;
        let mut k: i32 = 0;
        loop {
            race_event(c, this, base, ifs, k, &mut done)?;
            k += 1;
            if k >= count {
                break;
            }
        }
        completion_text(c, this, base, S_EVENT_GOAL_COMP, sx(done), sx(count as u32))
    }

    /// One race goal: its copy of the table entry, the event label, the box/back plates, the
    /// medal text with its check, and the label widget.
    fn race_event(
        c: &mut Cpu,
        this: u64,
        base: u32,
        ifs: &Interfaces,
        k: i32,
        done: &mut u32,
    ) -> R<()> {
        let goal = base + R_GOAL;
        let event = base + R_EVENT;
        let medal = base + R_MEDAL;
        let name1 = base + R_NAME1;
        let name2 = base + R_NAME2;
        let name3 = base + R_NAME3;
        let format = base + R_FORMAT;
        let name4 = base + R_NAME4;
        let kw = sx(k as u32);

        let peak = gpw(c, GP_PEAK);
        copy_bytes(
            c,
            goal,
            goal_source(PEAK_RACE_LOCATIONS, peak, 0x1b0, k),
            loc::SIZE,
        );

        // The label: the location's name, the entry's own text, "<location> <race caps>" for a
        // rival-time goal (game event 4), else the challenge's event name.
        if !location_label(c, ifs, goal, event)? {
            let kind = c.lw(goal + loc::GAME_EVENT);
            if kind == 4 {
                call(
                    c,
                    USTR_FROM_ASCII,
                    &[sx(name2), u64::from(S_PCT_BIG_S_PCT_S)],
                )?;
                let location = c.lw(goal + loc::LOCATION);
                let track = call(c, TRACK_NAME, &[ifs.race, location])?;
                let caps = locale_text(c, S_RACE_CAPS)?;
                call(c, USTR_SPRINTF, &[sx(event), sx(name2), track, caps])?;
            } else {
                let text = call(c, EVENT_NAME_TEXT, &[kind])?;
                call(c, USTR_COPY, &[sx(event), text])?;
            }
        }

        call(c, SPRINTF, &[sx(name1), u64::from(S_EVENT_CHECK_FMT), kw])?;
        call(c, SPRINTF, &[sx(name2), u64::from(S_EVENT_BOX_FMT), kw])?;
        show(c, this, name2)?;
        call(c, SPRINTF, &[sx(name3), u64::from(S_EVENT_BACK_FMT), kw])?;
        show(c, this, name3)?;

        call(c, USTR_FROM_ASCII, &[sx(medal), u64::from(S_EMPTY)])?;
        let kind = c.lw(goal + loc::GAME_EVENT);
        let location = c.lw(goal + loc::LOCATION);
        let place = call(
            c,
            EVENT_BEST_PLACE,
            &[ifs.rewards, 0, ifs.character, kind, location],
        )?;
        if place == u64::MAX {
            hide(c, this, name1)?;
        } else {
            *done = done.wrapping_add(1);
            call(c, USTR_FROM_ASCII, &[sx(format), u64::from(S_BRACKET_S)])?;
            let text = call(c, GET_MEDAL_TEXT, &[this, place])?;
            call(c, USTR_SPRINTF, &[sx(medal), sx(format), text])?;
            show(c, this, name1)?;
        }

        call(c, SPRINTF, &[sx(name4), u64::from(S_EVENT_FMT), kw])?;
        let label = find_named(c, this, name4)?;
        call(c, USTR_FROM_ASCII, &[sx(format), u64::from(S_PCT_S_PCT_S)])?;
        call(
            c,
            USTR_SPRINTF,
            &[sx(base + WIDE_TEXT), sx(format), sx(event), sx(medal)],
        )?;
        call(c, SET_WIDE, &[label, sx(base + WIDE_TEXT)])?;
        Ok(())
    }

    // -----------------------------------------------------------------------------------------
    // Group 1: the freestyle events (five per peak).

    fn freestyle_goals(c: &mut Cpu, this: u64, base: u32, ifs: &Interfaces, title: u64) -> R<u64> {
        set_title(c, title, S_FS_TITLE)?;
        goal_heading(c, this, base, S_EVENT_GOAL_TITLE, S_PEAK_NUM_FS_GOAL)?;
        let mut done: u32 = 0;
        for k in 0..5 {
            freestyle_event(c, this, base, ifs, k, &mut done)?;
        }
        completion_text(c, this, base, S_EVENT_GOAL_COMP, sx(done), 5)
    }

    /// One freestyle goal. The two formats the old body copied into its frame as ascii are
    /// copied into scratch the same way and handed on by address.
    fn freestyle_event(
        c: &mut Cpu,
        this: u64,
        base: u32,
        ifs: &Interfaces,
        k: i32,
        done: &mut u32,
    ) -> R<()> {
        let goal = base + F_GOAL;
        let event = base + F_EVENT;
        let medal = base + F_MEDAL;
        let name1 = base + F_NAME1;
        let name2 = base + F_NAME2;
        let name3 = base + F_NAME3;
        let medal_format = base + F_MEDAL_FORMAT;
        let name4 = base + F_NAME4;
        let pair_format = base + F_PAIR_FORMAT;
        let name5 = base + F_NAME5;
        let kw = sx(k as u32);

        let peak = gpw(c, GP_PEAK);
        copy_bytes(
            c,
            goal,
            goal_source(PEAK_FREESTYLE_LOCATIONS, peak, 0x21c, k),
            loc::SIZE,
        );

        // The label: the location's name, the entry's own text, "<location> Jam" for a
        // rival-points goal (game event 5), else the challenge's event name.
        if !location_label(c, ifs, goal, event)? {
            let kind = c.lw(goal + loc::GAME_EVENT);
            if kind == 5 {
                call(c, USTR_FROM_ASCII, &[sx(name1), u64::from(S_PCT_BIG_S_JAM)])?;
                let location = c.lw(goal + loc::LOCATION);
                let track = call(c, TRACK_NAME, &[ifs.race, location])?;
                call(c, USTR_SPRINTF, &[sx(event), sx(name1), track])?;
            } else {
                let text = call(c, EVENT_NAME_TEXT, &[kind])?;
                call(c, USTR_COPY, &[sx(event), text])?;
            }
        }

        call(c, SPRINTF, &[sx(name1), u64::from(S_EVENT_CHECK_FMT), kw])?;
        call(c, SPRINTF, &[sx(name2), u64::from(S_EVENT_BOX_FMT), kw])?;
        show(c, this, name2)?;
        call(c, SPRINTF, &[sx(name3), u64::from(S_EVENT_BACK_FMT), kw])?;
        show(c, this, name3)?;

        call(c, USTR_FROM_ASCII, &[sx(medal), u64::from(S_EMPTY)])?;
        let kind = c.lw(goal + loc::GAME_EVENT);
        let location = c.lw(goal + loc::LOCATION);
        let place = call(
            c,
            EVENT_BEST_PLACE,
            &[ifs.rewards, 0, ifs.character, kind, location],
        )?;
        if place == u64::MAX {
            hide(c, this, name1)?;
        } else {
            copy_bracket_format(c, medal_format);
            *done = done.wrapping_add(1);
            let text = call(c, GET_MEDAL_TEXT, &[this, place])?;
            call(
                c,
                USTR_SPRINTF_ASCII_FMT,
                &[sx(medal), sx(medal_format), text],
            )?;
            show(c, this, name1)?;
        }

        call(c, SPRINTF, &[sx(name4), u64::from(S_EVENT_FMT), kw])?;
        let label = find_named(c, this, name4)?;
        copy_pair_format(c, pair_format);
        call(
            c,
            USTR_SPRINTF_ASCII_FMT,
            &[sx(base + WIDE_TEXT), sx(pair_format), sx(event), sx(medal)],
        )?;
        call(c, SET_WIDE, &[label, sx(base + WIDE_TEXT)])?;
        wcall(c, label, SET_VISIBLE, &[1])?;
        call(
            c,
            SPRINTF,
            &[sx(name5), u64::from(S_EVENT_CHECKBOX_FMT), kw],
        )?;
        show(c, this, name5)?;
        Ok(())
    }

    // -----------------------------------------------------------------------------------------
    // Group 2: freeride (the mission count and the collectible count against their medal
    // targets).

    /// The "<target> at N" line of one freeride progress count (`current` is the count, the
    /// whole `v0` of its query, compared signed). The first target that `current` reaches picks
    /// the text: platinum reached hides the line (`setVisible(0)`); otherwise the line names the
    /// next tier up (`PlatinumAt` with target 0, `GoldAt` with target 1, `SilverAt` with target
    /// 2, `BronzeAt` with target 3 when no tier is reached). Returns whether any tier was
    /// reached.
    fn medal_targets(
        c: &mut Cpu,
        base: u32,
        rewards: u64,
        widget: u64,
        current: u64,
        threshold: u32,
    ) -> R<bool> {
        const NEXT_TIER_KEYS: [u32; 3] = [S_PLATINUM_AT, S_GOLD_AT, S_SILVER_AT];
        let peak = gpw(c, GP_PEAK);
        let platinum = call(c, threshold, &[rewards, peak, 0])?;
        if (current as i64) >= (platinum as i64) {
            wcall(c, widget, SET_VISIBLE, &[0])?;
            return Ok(true);
        }
        for tier in 1..=3u64 {
            let peak = gpw(c, GP_PEAK);
            let target = call(c, threshold, &[rewards, peak, tier])?;
            if (current as i64) >= (target as i64) {
                let format = locale_text(c, NEXT_TIER_KEYS[(tier - 1) as usize])?;
                let peak = gpw(c, GP_PEAK);
                let shown = call(c, threshold, &[rewards, peak, tier - 1])?;
                call(c, USTR_SPRINTF, &[sx(base + WIDE_TEXT), format, shown])?;
                call(c, SET_WIDE, &[widget, sx(base + WIDE_TEXT)])?;
                return Ok(true);
            }
        }
        let format = locale_text(c, S_BRONZE_AT)?;
        let peak = gpw(c, GP_PEAK);
        let shown = call(c, threshold, &[rewards, peak, 3])?;
        call(c, USTR_SPRINTF, &[sx(base + WIDE_TEXT), format, shown])?;
        call(c, SET_WIDE, &[widget, sx(base + WIDE_TEXT)])?;
        Ok(false)
    }

    fn freeride_goals(c: &mut Cpu, this: u64, base: u32, ifs: &Interfaces, title: u64) -> R<u64> {
        set_title(c, title, S_CHALLENGE_COLLECT_TITLE)?;
        goal_heading(c, this, base, S_FREERIDE_TITLE, S_PEAK_FR_GOALS)?;
        let mut count: u32 = 0;

        // Missions on the peak.
        let peak = gpw(c, GP_PEAK);
        let completed = call(c, COUNT_COMPLETED_ON_PEAK, &[ifs.missions, peak])?;
        let peak = gpw(c, GP_PEAK);
        let total = call(c, COUNT_MISSIONS_ON_PEAK, &[ifs.missions, peak])?;
        let format = locale_text(c, S_CHALLENGE_COMP_NUM)?;
        call(
            c,
            USTR_SPRINTF,
            &[sx(base + WIDE_TEXT), format, completed, total],
        )?;
        let label = find_named(c, this, S_CHALLENGES_LABEL)?;
        call(c, SET_WIDE, &[label, sx(base + WIDE_TEXT)])?;
        let current = find_named(c, this, S_CHALLENGES_CURRENT)?;
        let reached = medal_targets(c, base, ifs.rewards, current, completed, MISSION_THRESHOLD)?;
        if reached {
            show(c, this, S_CHALLENGES_CHECK)?;
            count += 1;
        } else {
            hide(c, this, S_CHALLENGES_CHECK)?;
        }

        // Collectibles on the peak.
        let peak = gpw(c, GP_PEAK);
        let collected = call(c, COUNT_COLLECTED_ON_PEAK, &[ifs.missions, 0, peak])?;
        let peak = gpw(c, GP_PEAK);
        let total = call(c, PEAK_COLLECTIBLE_TOTAL, &[ifs.missions, peak])?;
        let format = locale_text(c, S_COLLECT_NUM)?;
        call(
            c,
            USTR_SPRINTF,
            &[sx(base + WIDE_TEXT), format, collected, total],
        )?;
        let label = find_named(c, this, S_COLLECTABLES_LABEL)?;
        call(c, SET_WIDE, &[label, sx(base + WIDE_TEXT)])?;
        let current = find_named(c, this, S_COLLECTABLES_CURRENT)?;
        let reached = medal_targets(
            c,
            base,
            ifs.rewards,
            current,
            collected,
            COLLECTIBLE_THRESHOLD,
        )?;
        if reached {
            show(c, this, S_COLLECTABLES_CHECK)?;
            count += 1;
        } else {
            hide(c, this, S_COLLECTABLES_CHECK)?;
        }

        completion_text(c, this, base, S_FREERIDE_COMP, sx(count), 2)
    }

    // -----------------------------------------------------------------------------------------
    // Group 3: earnings (the dollar target and what the rider earned).

    fn earnings_goals(c: &mut Cpu, this: u64, base: u32, ifs: &Interfaces, title: u64) -> R<u64> {
        let number = base + E_NUMBER;
        set_title(c, title, S_EARN_TITLE)?;
        goal_heading(c, this, base, S_EARNINGS_TITLE, S_PEAK_EARN_GOAL)?;

        let goal_label = find_named(c, this, S_EARNINGS_GOAL)?;
        let peak = gpw(c, GP_PEAK);
        let cost = call(c, POINTS_THRESHOLD, &[ifs.rewards, peak])?;
        let format = locale_text(c, S_EARN_NUM)?;
        let dollars = call(c, FORMAT_MONEY, &[cost])?;
        call(c, USTR_FROM_ASCII, &[sx(number), dollars])?;
        call(c, USTR_SPRINTF, &[sx(base + WIDE_TEXT), format, sx(number)])?;
        call(c, SET_WIDE, &[goal_label, sx(base + WIDE_TEXT)])?;

        let earned_label = find_named(c, this, S_EARNINGS)?;
        let money = call(c, RIDER_TOTAL_EARNED, &[ifs.economy, 0])?;
        let format = locale_text(c, S_YOU_EARNED_NUM)?;
        let dollars = call(c, FORMAT_MONEY, &[money])?;
        call(c, USTR_FROM_ASCII, &[sx(number), dollars])?;
        call(c, USTR_SPRINTF, &[sx(base + WIDE_TEXT), format, sx(number)])?;
        call(c, SET_WIDE, &[earned_label, sx(base + WIDE_TEXT)])?;

        // Reached when the whole `v0` of the earnings query is not below the target (signed).
        let reached: u64 = if (money as i64) < (cost as i64) { 0 } else { 1 };
        completion_text(c, this, base, S_EARNINGS_COMP, reached, 1)?;
        if (reached as i64) <= 0 {
            hide(c, this, S_EARNINGS_CHECK)
        } else {
            show(c, this, S_EARNINGS_CHECK)
        }
    }

    // -----------------------------------------------------------------------------------------
    // Adapter and entry.

    pub fn refresh_peak_goals_a(c: &mut Cpu) {
        adapt(c, refresh_peak_goals_a_entry)
    }

    fn refresh_peak_goals_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(refresh_peak_goals(c, this)?))
    }

    pub const ENTRIES: &[(u32, GuestFn, &str)] = &[(
        0x0020_5098,
        refresh_peak_goals_a,
        "EventSelect_RefreshPeakGoals",
    )];
}

/// `cUITemplate_MAP::showEventPath` (0x206690) and `getMedalStr` (0x204ff0).
pub mod eventpaths {
    use super::*;

    // -----------------------------------------------------------------------------------------
    // Layouts and addresses.

    /// Widget virtual slot `setColour(this, const tARGB*)`: `{ i16 delta; i16; u32 fn }` at
    /// `+0x58` of the widget's table (the table pointer sits at `widget + 8`).
    const SET_COLOUR: u32 = 0x58;

    /// `tARGB` is `{ a, r, g, b }` floats; the alpha word of both colours is `1.0f`.
    const ONE: u64 = 0x3f80_0000;
    /// Scratch for the two colour vectors (`col0` at `+0`, `col1` at `+0x10`).
    const COLOURS_SIZE: u32 = 0x20;
    const COL1_OFFSET: u32 = 0x10;

    /// The `.lit4` words (gp-relative, read at call time as the old body's `lwc1` did): the
    /// red `r, g, b` of `col0` (0x3f63e3e5, 0x3e28a8a9, 0x3d109091) and the orange `r, g, b`
    /// of `col1` (0x3f5edee0, 0x3f048485, 0x3e088889).
    const GP_COL0_RGB: [i32; 3] = [-0x5520, -0x551c, -0x5518];
    const GP_COL1_RGB: [i32; 3] = [-0x5514, -0x5510, -0x550c];

    /// Read-only pointer tables the old body copies to its frame at entry: the object names of
    /// the three peaks (`D_004713A8[6]`, `D_00471420[6]`, `D_00471488[5]`) ...
    const PEAK_NAMES: [u32; 3] = [0x0047_13a8, 0x0047_1420, 0x0047_1488];
    const PEAK_NAME_COUNT: [usize; 3] = [6, 6, 5];
    /// ... and the object names on each event path (`D_004714A0[3]`, `D_004A26A8[2]`,
    /// `D_004A26B0[2]`, `D_004A26B8[2]`, `D_004A26C0[2]`, `D_004A26C8[2]`).
    const PATH_LISTS: [u32; 6] = [
        0x0047_14a0,
        0x004a_26a8,
        0x004a_26b0,
        0x004a_26b8,
        0x004a_26c0,
        0x004a_26c8,
    ];
    const PATH_COUNT: [usize; 6] = [3, 2, 2, 2, 2, 2];

    /// `str_empty_e`.
    const STR_EMPTY: u32 = 0x004a_2560;
    // The path and group names the argument is compared with, in the compiled order.
    const STR_PEAK1_RACE_PATH: u32 = 0x0047_14b0; // "peak1racepath"
    const STR_PEAK1_FS_PATH: u32 = 0x0047_14c0; // "peak1fspath"
    const STR_PEAK2_RACE_PATH: u32 = 0x0047_14d0; // "peak2racepath"
    const STR_PEAK2_FS_PATH: u32 = 0x0047_14e0; // "peak2fspath"
    const STR_PEAK3_RACE_PATH: u32 = 0x0047_14f0; // "peak3racepath"
    const STR_PEAK3_FS_PATH: u32 = 0x0047_1500; // "peak3fspath"
    const STR_PEAK1_RACE_GROUP: u32 = 0x0047_1510; // "peak1racegroup"
    const STR_PEAK1_FS_GROUP: u32 = 0x0047_1520; // "peak1fsgroup"
    const STR_PEAK1_FREERIDE_GROUP: u32 = 0x0047_1530; // "peak1freeridegroup"
    const STR_PEAK2_RACE_GROUP: u32 = 0x0047_1548; // "peak2racegroup"
    const STR_PEAK2_FS_GROUP: u32 = 0x0047_1558; // "peak2fsgroup"
    const STR_PEAK2_FREERIDE_GROUP: u32 = 0x0047_1568; // "peak2freeridegroup"
    const STR_PEAK3_RACE_GROUP: u32 = 0x0047_1580; // "peak3racegroup"
    const STR_PEAK3_FS_GROUP: u32 = 0x0047_1590; // "peak3fsgroup"
    const STR_PEAK3_FREERIDE_GROUP: u32 = 0x0047_15a0; // "peak3freeridegroup"

    /// The `pathName` of the first entry of the goal tables the group arms walk (stride
    /// `loc::SIZE`): `D_00478225` is `kPeakRaceLocations[0].pathName`.
    const GROUP_PEAK1_RACE: u32 = PEAK_RACE_LOCATIONS + loc::PATH_NAME; // 0x478225, 3 entries
    const GROUP_PEAK1_FS: u32 = 0x0047_8735; // D_00478735, 4 entries
    const GROUP_PEAK2_RACE: u32 = 0x0047_83d5; // D_004783D5, 3 entries
    const GROUP_PEAK2_FS: u32 = 0x0047_8951; // D_00478951, 4 entries
    const GROUP_PEAK3_RACE: u32 = 0x0047_8585; // D_00478585, 2 entries
    const GROUP_PEAK3_FS: u32 = 0x0047_8b6d; // D_00478B6D, 4 entries

    /// `SSXApp + 0x8c` is the front-end locale object; its second table pointer (at `+4`) has the
    /// string lookup at slot 4 (`{ delta @ +0x20, fn @ +0x24 }`).
    const APP_LOCALE: u32 = 0x8c;
    const LOCALE_VTABLE: u32 = 0x04;
    const LOCALE_GET_STRING_DELTA: u32 = 0x20;
    const LOCALE_GET_STRING_FN: u32 = 0x24;

    const STR_CMN_PLATINUM: u32 = 0x0047_0e10; // "kT_CMNPlatinum"
    const STR_CMN_GOLD: u32 = 0x0047_0e20; // "kT_CMNGold"
    const STR_CMN_SILVER: u32 = 0x0047_0e30; // "kT_CMNSilver"
    const STR_CMN_BRONZE: u32 = 0x0047_0e40; // "kT_CMNBronze"

    // -----------------------------------------------------------------------------------------
    // GetMedalText.

    /// `cUITemplate_MAP::getMedalStr(this, medal)` (0x204ff0): the localised name of a medal,
    /// looked up by the hash of `kT_CMNGold` (1), `kT_CMNSilver` (2), `kT_CMNBronze` (3) or
    /// `kT_CMNPlatinum` (anything else) through the locale object's slot 4. `this` is unused.
    ///
    /// The compare is on the whole `a1` register (`beq`/`slti` on 64 bits). The locale's table
    /// pointer and the slot's delta are read before the hash call, the slot's function after it
    /// (the old order). Returns what the slot answered.
    pub fn get_medal_text(c: &mut Cpu, medal: u64) -> R<u64> {
        let string = match medal as i64 {
            1 => STR_CMN_GOLD,
            2 => STR_CMN_SILVER,
            3 => STR_CMN_BRONZE,
            _ => STR_CMN_PLATINUM,
        };
        let app = gpw(c, GP_APP);
        let locale = rd(c, app, APP_LOCALE);
        let table = rd(c, locale, LOCALE_VTABLE);
        let delta = c.lh(at(table, LOCALE_GET_STRING_DELTA));
        let receiver = add32(locale, delta as u32);
        let hash = call(c, STR_HASH, &[string as u64])?;
        let target = rd(c, table, LOCALE_GET_STRING_FN) as u32;
        call(c, target, &[receiver, hash])
    }
    pub fn get_medal_text_a(c: &mut Cpu) {
        adapt(c, get_medal_text_a_entry)
    }

    fn get_medal_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let medal = a.d(1);
        Ok(Out::raw(get_medal_text(c, medal)?))
    }

    // -----------------------------------------------------------------------------------------
    // ShowEventPaths.

    /// The tables the old body copies to its frame before its first call: the names of the three
    /// peaks and the six path lists (words, sign-extended as `lw` gives them).
    struct Tables {
        names: [[u64; 6]; 3],
        paths: [[u64; 3]; 6],
    }

    impl Tables {
        fn read(c: &mut Cpu) -> Tables {
            let mut tables = Tables {
                names: [[0; 6]; 3],
                paths: [[0; 3]; 6],
            };
            for peak in 0..3 {
                for i in 0..PEAK_NAME_COUNT[peak] {
                    tables.names[peak][i] = c.lw(PEAK_NAMES[peak].wrapping_add(4 * i as u32));
                }
            }
            for list in 0..6 {
                for i in 0..PATH_COUNT[list] {
                    tables.paths[list][i] = c.lw(PATH_LISTS[list].wrapping_add(4 * i as u32));
                }
            }
            tables
        }

        /// The object names of one peak (0, 1, 2).
        fn names(&self, peak: usize) -> &[u64] {
            &self.names[peak][..PEAK_NAME_COUNT[peak]]
        }

        /// One path list (the objects on an event path).
        fn paths(&self, list: usize) -> &[u64] {
            &self.paths[list][..PATH_COUNT[list]]
        }
    }

    /// How the name argument is handled once it equals one of the compared strings.
    #[derive(Clone, Copy)]
    enum Arm {
        /// `peakNracepath` / `peakNfspath`: every object of the peak turns orange, then red for
        /// each entry of `paths(list)` it is named like (one `strcmp` per list entry).
        Path { peak: usize, list: usize },
        /// `peakNracegroup` / `peakNfsgroup`: every object of the peak turns orange, then the
        /// objects named by `count` goal-table path names from `first` (stride `loc::SIZE`)
        /// turn red.
        Group { peak: usize, first: u32, count: u32 },
        /// `peakNfreeridegroup`: every object of the peak turns red.
        All { peak: usize },
    }

    /// The `else if` chain, in the compiled order (the first `strcmp` hit decides).
    const CHAIN: [(u32, Arm); 15] = [
        (STR_PEAK1_RACE_PATH, Arm::Path { peak: 0, list: 0 }),
        (STR_PEAK1_FS_PATH, Arm::Path { peak: 0, list: 1 }),
        (STR_PEAK2_RACE_PATH, Arm::Path { peak: 1, list: 2 }),
        (STR_PEAK2_FS_PATH, Arm::Path { peak: 1, list: 3 }),
        (STR_PEAK3_RACE_PATH, Arm::Path { peak: 2, list: 4 }),
        (STR_PEAK3_FS_PATH, Arm::Path { peak: 2, list: 5 }),
        (
            STR_PEAK1_RACE_GROUP,
            Arm::Group {
                peak: 0,
                first: GROUP_PEAK1_RACE,
                count: 3,
            },
        ),
        (
            STR_PEAK1_FS_GROUP,
            Arm::Group {
                peak: 0,
                first: GROUP_PEAK1_FS,
                count: 4,
            },
        ),
        (STR_PEAK1_FREERIDE_GROUP, Arm::All { peak: 0 }),
        (
            STR_PEAK2_RACE_GROUP,
            Arm::Group {
                peak: 1,
                first: GROUP_PEAK2_RACE,
                count: 3,
            },
        ),
        (
            STR_PEAK2_FS_GROUP,
            Arm::Group {
                peak: 1,
                first: GROUP_PEAK2_FS,
                count: 4,
            },
        ),
        (STR_PEAK2_FREERIDE_GROUP, Arm::All { peak: 1 }),
        (
            STR_PEAK3_RACE_GROUP,
            Arm::Group {
                peak: 2,
                first: GROUP_PEAK3_RACE,
                count: 2,
            },
        ),
        (
            STR_PEAK3_FS_GROUP,
            Arm::Group {
                peak: 2,
                first: GROUP_PEAK3_FS,
                count: 4,
            },
        ),
        (STR_PEAK3_FREERIDE_GROUP, Arm::All { peak: 2 }),
    ];

    /// `StrHash(name)` then `UIScreen_FindObject(this->screen, hash)`: the screen is read after
    /// the hash call, as the old body did. Returns the widget (or 0).
    fn find_path_widget(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
        let hash = call(c, STR_HASH, &[name])?;
        let screen = rd(c, this, map::SCREEN);
        call(c, FIND_OBJECT, &[screen, hash])
    }

    /// `widget->setColour(colour)`: the table is read at the call (after the `strcmp` that
    /// precedes it), `this` adjusted by the slot's delta, the colour vector in `a1`.
    fn set_colour(c: &mut Cpu, widget: u64, colour: u64) -> R<u64> {
        wcall(c, widget, SET_COLOUR, &[colour])
    }

    /// The `name` is an object (or empty): each object of the peak is red when its name is
    /// `name`, orange otherwise. Returns what `v0` holds after the last object: 0 for a missing
    /// widget, otherwise what `setColour` answered.
    fn colour_by_name(
        c: &mut Cpu,
        this: u64,
        names: &[u64],
        name: u64,
        col0: u64,
        col1: u64,
    ) -> R<u64> {
        let mut result = 0;
        for &entry in names {
            let widget = find_path_widget(c, this, entry)?;
            result = widget;
            if widget != 0 {
                let same = call(c, STRCMP, &[entry, name])?;
                let colour = if same == 0 { col0 } else { col1 };
                result = set_colour(c, widget, colour)?;
            }
        }
        Ok(result)
    }

    /// Every object of the peak found on the screen gets `colour`. Returns the `v0` the last
    /// object left (0 for a missing widget, otherwise the `setColour` answer).
    fn colour_all(c: &mut Cpu, this: u64, names: &[u64], colour: u64) -> R<u64> {
        let mut result = 0;
        for &entry in names {
            let widget = find_path_widget(c, this, entry)?;
            result = widget;
            if widget != 0 {
                result = set_colour(c, widget, colour)?;
            }
        }
        Ok(result)
    }

    /// One `else if` arm of the chain. Returns the `v0` the old body leaves: `names.len() << 2`
    /// after the path arms (the loop counter's delay-slot shift), 0 after the group arms (the
    /// goal-table loop's `slt`), the last object's answer after the free-ride arms.
    fn run_arm(c: &mut Cpu, this: u64, arm: Arm, tables: &Tables, col0: u64, col1: u64) -> R<u64> {
        match arm {
            Arm::Path { peak, list } => {
                let names = tables.names(peak);
                let paths = tables.paths(list);
                for &entry in names {
                    let widget = find_path_widget(c, this, entry)?;
                    if widget != 0 {
                        set_colour(c, widget, col1)?;
                        for &path in paths {
                            let same = call(c, STRCMP, &[entry, path])?;
                            if same == 0 {
                                set_colour(c, widget, col0)?;
                            }
                        }
                    }
                }
                Ok(sx((names.len() as u32) << 2))
            }
            Arm::Group { peak, first, count } => {
                colour_all(c, this, tables.names(peak), col1)?;
                for i in 0..count {
                    let path_name = first.wrapping_add(loc::SIZE * i);
                    let widget = find_path_widget(c, this, path_name as u64)?;
                    if widget != 0 {
                        set_colour(c, widget, col0)?;
                    }
                }
                Ok(0)
            }
            Arm::All { peak } => colour_all(c, this, tables.names(peak), col0),
        }
    }

    /// `cUITemplate_MAP::showEventPath(this, name)` (0x206690): recolours the map's event-path
    /// objects of the current peak for the event path, goal group or object called `name` (a
    /// guest C string): the highlighted objects red, the others orange. Does nothing unless
    /// `name` is an object of the screen, the empty string or one of the fifteen path/group
    /// names.
    ///
    /// Order of calls (the old body's): `StrHash(name)`, `UIScreen_FindObject`, `strcmp(name,
    /// "")` when no object was found; for an object/empty name the peak switch (`mPeak` 0, 1, 2:
    /// per object `StrHash`, `FindObject`, `strcmp(object name, name)`, `setColour`), else the
    /// `strcmp(name, ...)` chain with its arm. The colour vectors are scratch below `sp`
    /// (`col0` at `+0`, `col1` at `+0x10`), written from the gp-relative constants first.
    /// Returns the old `v0`: the last object's answer, `names.len() << 2` / 0 after the path and
    /// group arms, 1 / 2 for an out-of-range peak below / above, the last `strcmp` answer when
    /// nothing matched.
    pub fn show_event_paths(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
        lend(c, COLOURS_SIZE, |c, buffer| -> R<_> {
            let col0_at = buffer;
            let col1_at = buffer.wrapping_add(COL1_OFFSET);
            c.sw(col0_at, ONE);
            c.sw(col1_at, ONE);
            for i in 0..3 {
                let red = gpw(c, GP_COL0_RGB[i]);
                c.sw(col0_at.wrapping_add(4 + 4 * i as u32), red);
                let orange = gpw(c, GP_COL1_RGB[i]);
                c.sw(col1_at.wrapping_add(4 + 4 * i as u32), orange);
            }
            let col0 = sx(col0_at);
            let col1 = sx(col1_at);
            let tables = Tables::read(c);

            let widget = find_path_widget(c, this, name)?;
            let matched = if widget != 0 {
                true
            } else {
                call(c, STRCMP, &[name, STR_EMPTY as u64])? == 0
            };
            if matched {
                let peak = gpw(c, GP_PEAK) as i64;
                return match peak {
                    0..=2 => {
                        let names = tables.names(peak as usize);
                        colour_by_name(c, this, names, name, col0, col1)
                    }
                    p if p < 2 => Ok(1),
                    _ => Ok(2),
                };
            }
            let mut result = 0;
            for &(string, arm) in CHAIN.iter() {
                result = call(c, STRCMP, &[name, string as u64])?;
                if result == 0 {
                    return run_arm(c, this, arm, &tables, col0, col1);
                }
            }
            Ok(result)
        })
    }
    pub fn show_event_paths_a(c: &mut Cpu) {
        adapt(c, show_event_paths_a_entry)
    }

    fn show_event_paths_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        let name = a.d(1);
        Ok(Out::raw(show_event_paths(c, this, name)?))
    }

    /// (address, adapter, our name) of the functions of this module.
    pub const ENTRIES: &[(u32, GuestFn, &str)] = &[
        (0x0020_4ff0, get_medal_text_a, "EventSelect_GetMedalText"),
        (
            0x0020_6690,
            show_event_paths_a,
            "EventSelect_ShowEventPaths",
        ),
    ];
}

// ---------------------------------------------------------------------------------------------
// `EventSelect_RefreshEventList` (0x00207430, `cUITemplate_MAP::setupLocationInfo`): the
// location panel of the map for the entry selected in the current event list.

pub mod eventlist {
    use super::*;

    // ---- map state, event kinds ----------------------------------------------------------

    /// `cUITemplate_MAP_mMapState == kMAPSTATE_SELECTLOCATION`.
    const MAPSTATE_SELECTLOCATION: u64 = 2;
    /// `cUITemplate_MAP_mSelectedEvent`: race, freestyle, freeride.
    const MAPEVENT_RACE: i64 = 0;
    const MAPEVENT_FREESTYLE: i64 = 1;
    const MAPEVENT_FREERIDE: i64 = 2;
    /// `kLOCATION_HUB_A .. kLOCATION_HUB_E`: the stations (`(unsigned)(location - HUB_A) < 5`).
    const LOCATION_HUB_A: u32 = 0x11;
    /// `kGAMEEVENT_FREERIDE` (the table index 12 of the event type switch).
    const GAMEEVENT_FREERIDE: u64 = 0xc;
    /// `kMEDAL_NONE`: the whole register of the medal lookup.
    const MEDAL_NONE: u64 = 0xffff_ffff_ffff_ffff;

    // ---- goal tables (read-only, `tMapLocation[peak][entry]`) ----------------------------

    /// `kPeakRaceLocations[3][4]`: peak stride `4 * 0x6c`.
    const RACE_PEAK_STRIDE: u32 = 4 * loc::SIZE;
    /// `kPeakFreestyleLocations[3][5]` (0x4786e0): peak stride `5 * 0x6c`.
    const FREESTYLE_LOCATIONS: u32 = 0x0047_86e0;
    const FREESTYLE_PEAK_STRIDE: u32 = 5 * loc::SIZE;
    /// `kPeakFreerideLocations[3][8]` (0x478d38): peak stride `8 * 0x6c`.
    const FREERIDE_LOCATIONS: u32 = 0x0047_8d38;
    const FREERIDE_PEAK_STRIDE: u32 = 8 * loc::SIZE;

    /// `mbLocationUnlocked` (`this + 0x20`) and `mbLocationEventCompleted` (`this + 0x140`) are
    /// `int[3][3][8]`: peak stride `0x60`, event stride `0x20`, entry stride 4.
    const PEAK_FLAG_STRIDE: u32 = 0x60;

    // ---- strings (symbol and text in the comment) ----------------------------------------

    const STR_HELP_TEXT: u32 = 0x0047_0578; // "HelpText"
    const STR_PEAK_LOCATIONS_ART: u32 = 0x0047_15b8; // "Peak Locations Art"
    const STR_EHL: u32 = 0x004a_2600; // "ehl"
    const STR_PEAKNO: u32 = 0x004a_25d8; // "PEAKno"
    const STR_PDA_PEAKNO_BACK: u32 = 0x0047_0548; // "pdaPEAKno back"
    const STR_FE_PEAKNO_BACK: u32 = 0x0047_0558; // "fePEAKno back"
    const STR_PEAK_RACE_LIST: u32 = 0x0047_15d0; // "Peak%dRaceLocations"
    const STR_SE_BOX: u32 = 0x0047_15e8; // "SE_box%d"
    const STR_SE_CHECK: u32 = 0x0047_15f8; // "SE_check%d"
    const STR_PEAK_FREESTYLE_LIST: u32 = 0x0047_1608; // "Peak%dFreestyleLocations"
    const STR_PEAK_FREERIDE_LIST: u32 = 0x0047_1628; // "Peak%dFreerideLocations"
    const STR_SE_RUN: u32 = 0x004a_26d0; // "SE_Run"
    const STR_SE_EVENT: u32 = 0x0047_1640; // "SE_Event"
    const STR_HELP_STATIONS: u32 = 0x0047_1650; // "kT_CMNHELPStations"
    const STR_EMPTY: u32 = 0x004a_2560; // ""
    const STR_HELP_CHAL_AVAIL: u32 = 0x0047_1668; // "kT_HELPChalAvail"
    const STR_HELP_LOCK_COMP_RACE: u32 = 0x0047_1680; // "kT_HELPLockCompRace"
    const STR_HELP_LOCK_COMP_FREE: u32 = 0x0047_1698; // "kT_HELPLockCompFree"
    const STR_WIDE_FMT_S: u32 = 0x004a_2590; // "%S"
    const STR_WIDE_FMT_S_JAM: u32 = 0x004a_26a0; // "%S Jam"
    const STR_HELP_LOCK_COMP_EVENT: u32 = 0x0047_16b0; // "kT_HELPLockCompEvent"
    const STR_CMN_RACE_CAPS: u32 = 0x0046_e548; // "kT_cmnRaceCaps"
    const STR_CMN_SLOPE_CAPS: u32 = 0x0046_e398; // "kT_cmnSlopeCaps"
    const STR_CMN_BIG_AIR_CAPS: u32 = 0x0046_e3a8; // "kT_cmnBigAirCaps"
    const STR_CMN_SUPERPIPE: u32 = 0x0047_16c8; // "kT_CMNSuperpipe"
    const STR_TITLE_RIVAL_CHALLENGE: u32 = 0x0046_e5f0; // "kT_TITLERivalChallenge"
    const STR_MAP_CHAL10: u32 = 0x0047_16d8; // "kT_MAPChal10"
    const STR_MAP_CHAL9: u32 = 0x0047_16e8; // "kT_MAPChal9"
    const STR_RIVAL: u32 = 0x004a_26d8; // "Rival"
    const STR_CMN_STATE_FREE_RIDE: u32 = 0x0047_16f8; // "kT_CMNStateFreeRide"
    const STR_SE_DATA1_LABEL: u32 = 0x0047_1710; // "SE_Data1Label"
    const STR_MAP_COLLECTIBLES: u32 = 0x0047_1720; // "kT_MAPCollectibles"
    const STR_SE_DATA1: u32 = 0x0047_1738; // "SE_Data1"
    const STR_FMT_PAIR: u32 = 0x004a_2398; // "%d / %d"
    const STR_SE_DATA2_LABEL: u32 = 0x0047_1748; // "SE_Data2Label"
    const STR_MAP_BIG_CHALLENGES: u32 = 0x0047_1758; // "kT_MAPBigChallenges"
    const STR_SE_DATA2: u32 = 0x0047_1770; // "SE_Data2"
    const STR_NA: u32 = 0x004a_26e0; // "N/A"
    const STR_MAP_MEDAL: u32 = 0x0047_1780; // "kT_MAPMedal"
    const STR_CMN_NO_MEDAL: u32 = 0x0047_1790; // "kT_CMNNoMedal"
    const STR_CMN_TOP_TIME: u32 = 0x0047_17a0; // "kT_CMNTopTime"
    const STR_CMN_TOP_SCORE: u32 = 0x0047_17b0; // "kT_CMNTopScore"
    const STR_DASH: u32 = 0x004a_2108; // "-"
    const STR_FMT_D: u32 = 0x004a_2138; // "%d"

    // ---- callees not typed in this unit ---------------------------------------------------

    const GET_RIDER_CHARACTER: u32 = 0x0014_a080; // BE_GetRiderCharacter(0)
    const GET_TRACK_NAME: u32 = 0x0014_4c60; // BENewRaceInt_GetTrackNameByIndex(race, location)
    const MAP_EVENT_TYPE: u32 = 0x0014_5870; // BENewRaceInt_MapEventType(race, location)
    const MISSION_TOTAL: u32 = 0x0015_3350; // BEMissionInt_GetTotalCollectibles(mission, location)
    const MISSION_COLLECTED: u32 = 0x0015_3520; // BEMissionInt_GetTrackCollectedCount(m, 0, location)
    const MISSION_COUNT: u32 = 0x0015_42a0; // BEMissionInt_CountMissionsOnTrack(mission, location)
    const MISSION_DONE: u32 = 0x0015_42e0; // BEMissionInt_CountCompletedOnTrack(mission, location)
    const HIGH_SCORE: u32 = 0x0015_50e8; // BEScoreInt_GetHighScoreFor(score, 0, location, type)
    const TRACK_MEDAL: u32 = 0x0015_8910; // BERewardInt_GetEventBestPlace(r, 0, char, type, loc)
    const USTR_COPY: u32 = 0x002c_2508; // UStr_Copy(dst, src) (strcpy1)
    const USTR_FROM_ASCII: u32 = 0x002c_2540; // UStr_FromAscii_2(dst, src) (strcpy3)
    const USTR_SPRINTF: u32 = 0x002c_26d0; // UStr_Sprintf(dst, fmt, ...) (sprintf1)
    const SET_WRAPPED: u32 = 0x003a_0d00; // UIText_SetWrappedWideString(text, wide)
    const SHOW_EVENT_PATHS: u32 = 0x0020_6690; // EventSelect_ShowEventPaths(this, path)
    const GET_MEDAL_TEXT: u32 = 0x0020_4ff0; // EventSelect_GetMedalText(this, medal)
    const FORMAT_MIN_SEC: u32 = 0x0020_a1a8; // FE_FormatMinSec(time)

    /// The locale object `SSXApp->mpFELocale` (`+0x8c`), its table pointer (`+4`) and the slot 4
    /// string lookup `{ delta @ +0x20, fn @ +0x24 }`.
    const APP_LOCALE: u32 = 0x8c;
    const LOCALE_VTABLE: u32 = 0x04;
    const LOCALE_GET_STRING: u32 = 0x20;

    /// The `HelpText` object's `setVisible(1)` slot (`{ delta @ +0x48, fn @ +0x4c }`).
    const WIDGET_SET_VISIBLE: u32 = 0x48;
    /// The selection byte of a UI list (the picked entry).
    const LIST_SELECTION: u32 = 0x95;

    // ---- scratch -------------------------------------------------------------------------

    /// The old frame's objects, at their old offsets: `char buf[200]`, the by-value
    /// `tMapLocation desc` (0x6c), `char name[32]` and `char buf2[32]` / `num[32]`.
    const SCRATCH_BUF: u32 = 0x000;
    const SCRATCH_DESC: u32 = 0x0d0;
    const SCRATCH_NAME: u32 = 0x140;
    const SCRATCH_BUF2: u32 = 0x160;
    const SCRATCH_BYTES: u32 = 0x180;

    /// The wide-string area of the two locked-help branches (`sp+0x160 .. sp+0xb00` of the old
    /// frame): 304-short `part`/`line`, the `pre` (0x4c0 bytes in the `%S Jam` branch), 16-short
    /// format.
    const WIDE_BYTES: u32 = 0x9a0;

    #[derive(Clone, Copy)]
    struct Env {
        buf: u32,
        desc: u32,
        name: u32,
        buf2: u32,
    }

    impl Env {
        fn new(base: u32) -> Env {
            Env {
                buf: base.wrapping_add(SCRATCH_BUF),
                desc: base.wrapping_add(SCRATCH_DESC),
                name: base.wrapping_add(SCRATCH_NAME),
                buf2: base.wrapping_add(SCRATCH_BUF2),
            }
        }
    }

    /// Wide-string buffers (offsets in the wide area).
    #[derive(Clone, Copy)]
    struct Wide {
        fmt: u32,
        part: u32,
        pre: u32,
        line: u32,
    }

    /// The `"%S"` branch: format, part, pre, line.
    fn wide_plain(base: u32) -> Wide {
        Wide {
            fmt: base,
            part: base.wrapping_add(0x020),
            pre: base.wrapping_add(0x280),
            line: base.wrapping_add(0x4e0),
        }
    }

    /// The `"%S Jam"` branch: part, format, pre, line.
    fn wide_jam(base: u32) -> Wide {
        Wide {
            part: base,
            fmt: base.wrapping_add(0x260),
            pre: base.wrapping_add(0x280),
            line: base.wrapping_add(0x740),
        }
    }

    /// The interfaces and the rider character the old body keeps in its frame: stored with `sw`
    /// and reloaded with `lw`, so the sign-extended low word.
    #[derive(Clone, Copy)]
    struct Bes {
        mission: u64,
        race: u64,
        reward: u64,
        score: u64,
        char_id: u64,
    }

    // ---- small helpers -------------------------------------------------------------------

    /// `lw desc+field`, sign-extended (`desc.w[..]`).
    fn desc_word(c: &mut Cpu, env: &Env, field: u32) -> u64 {
        c.lw(env.desc.wrapping_add(field))
    }

    /// `cBE_getInterface(cBE_getBE(), kind)` stored to and reloaded from the frame.
    fn interface(c: &mut Cpu, kind: u64) -> R<u64> {
        let library = call(c, GET_LIBRARY, &[])?;
        let iface = call(c, GET_INTERFACE, &[library, kind])?;
        Ok(sx(iface as u32))
    }

    /// `GetHashValue32(key)` then `cUIText_setUnicodeStringByID(text, hash)`.
    fn set_text_key(c: &mut Cpu, text: u64, key: u64) -> R<u64> {
        let hash = call(c, STR_HASH, &[key])?;
        call(c, SET_TEXT_ID, &[text, hash])
    }

    /// `mbLocationUnlocked` / `mbLocationEventCompleted` word `[peak][event][index]`:
    /// `this + base + index*4 + event*0x20 + peak*0x60` (32-bit wrapping), peak and event read
    /// here.
    fn flag_word(c: &mut Cpu, this: u64, base: u32, index: u32) -> u64 {
        let peak = gpw(c, GP_PEAK);
        let event = gpw(c, GP_SELECTED_EVENT);
        let offset = (index << 2)
            .wrapping_add((event as u32) << 5)
            .wrapping_add((peak as u32).wrapping_mul(PEAK_FLAG_STRIDE));
        c.lw(at(this, base).wrapping_add(offset))
    }

    // ---- header --------------------------------------------------------------------------

    /// The `HelpText` object, made visible in the select-location state.
    fn help_text_object(c: &mut Cpu, this: u64) -> R<u64> {
        let map_obj = find_named(c, this, STR_HELP_TEXT)?;
        if gpw(c, GP_MAP_STATE) == MAPSTATE_SELECTLOCATION {
            wcall(c, map_obj, WIDGET_SET_VISIBLE, &[1])?;
        }
        Ok(map_obj)
    }

    /// The mission, race, reward and score interfaces and the rider character.
    fn interfaces(c: &mut Cpu) -> R<Bes> {
        let mission = interface(c, 0xa)?;
        let race = interface(c, 0x0)?;
        let reward = interface(c, 0xd)?;
        let score = interface(c, 0x8)?;
        let char_id = call(c, GET_RIDER_CHARACTER, &[0])?;
        Ok(Bes {
            mission,
            race,
            reward,
            score,
            char_id: sx(char_id as u32),
        })
    }

    /// "Peak Locations Art" and "ehl" hidden while the transport popup is up, shown otherwise.
    fn popup_art(c: &mut Cpu, this: u64) -> R<()> {
        if rd(c, this, map::POPUP_ACTIVE) == 0 {
            show(c, this, STR_PEAK_LOCATIONS_ART)?;
            show(c, this, STR_EHL)?;
        } else {
            hide(c, this, STR_PEAK_LOCATIONS_ART)?;
            hide(c, this, STR_EHL)?;
        }
        Ok(())
    }

    /// In the select-location state: "PEAKno" and its front-end or PDA backdrop.
    fn peak_title_art(c: &mut Cpu, this: u64) -> R<()> {
        if gpw(c, GP_MAP_STATE) == MAPSTATE_SELECTLOCATION {
            show(c, this, STR_PEAKNO)?;
            if gpw(c, GP_MAP_STYLE) == 0 {
                show(c, this, STR_FE_PEAKNO_BACK)?;
            } else {
                show(c, this, STR_PDA_PEAKNO_BACK)?;
            }
        }
        Ok(())
    }

    // ---- the selected-event switch ---------------------------------------------------------

    /// `sprintf(name, list_fmt, peak + 1)`, the list widget's selection byte, and the by-value
    /// copy of the goal entry `table[peak][selection]` into `desc`. Returns the selection.
    fn pick_entry(
        c: &mut Cpu,
        this: u64,
        env: &Env,
        list_fmt: u32,
        table: u32,
        peak_stride: u32,
    ) -> R<u32> {
        let peak = gpw(c, GP_PEAK);
        call(c, SPRINTF, &[sx(env.name), list_fmt as u64, addi(peak, 1)])?;
        let list = find_named(c, this, env.name)?;
        let selection = c.lbu(at(list, LIST_SELECTION)) as u32;
        let peak = gpw(c, GP_PEAK);
        let source = table
            .wrapping_add((peak as u32).wrapping_mul(peak_stride))
            .wrapping_add(selection.wrapping_mul(loc::SIZE));
        copy_bytes(c, env.desc, source, loc::SIZE);
        Ok(selection)
    }

    /// The eight "SE_box%d" / "SE_check%d" pairs of a race or freestyle list: the first `count`
    /// boxes are shown (map style 2 and up) with the tick mirroring the completion flag, all
    /// others hidden.
    fn event_boxes(c: &mut Cpu, this: u64, env: &Env, count: i64) -> R<()> {
        for i in 0..8i64 {
            let style = gpw(c, GP_MAP_STYLE);
            if i < count && style >= 2 {
                call(c, SPRINTF, &[sx(env.buf), STR_SE_BOX as u64, i as u64])?;
                show(c, this, env.buf)?;
                call(c, SPRINTF, &[sx(env.buf), STR_SE_CHECK as u64, i as u64])?;
                let done = flag_word(c, this, map::LOCATION_COMPLETED, i as u32);
                if done == 0 {
                    hide(c, this, env.buf)?;
                } else {
                    show(c, this, env.buf)?;
                }
            } else {
                call(c, SPRINTF, &[sx(env.buf), STR_SE_BOX as u64, i as u64])?;
                hide(c, this, env.buf)?;
                call(c, SPRINTF, &[sx(env.buf), STR_SE_CHECK as u64, i as u64])?;
                hide(c, this, env.buf)?;
            }
        }
        Ok(())
    }

    /// Freeride: every tick and box hidden (tick first, in `buf2`).
    fn hide_all_boxes(c: &mut Cpu, this: u64, env: &Env) -> R<()> {
        for i in 0..8u64 {
            call(c, SPRINTF, &[sx(env.buf2), STR_SE_CHECK as u64, i])?;
            hide(c, this, env.buf2)?;
            call(c, SPRINTF, &[sx(env.buf2), STR_SE_BOX as u64, i])?;
            hide(c, this, env.buf2)?;
        }
        Ok(())
    }

    /// `desc = kPeakRaceLocations[0][0]`, then the entry of the selected list; returns the
    /// selection (0 when the selected event is none of the three).
    fn select_goal(c: &mut Cpu, this: u64, env: &Env) -> R<u32> {
        copy_bytes(c, env.desc, PEAK_RACE_LOCATIONS, loc::SIZE);
        match gpw(c, GP_SELECTED_EVENT) as i64 {
            MAPEVENT_RACE => {
                let selection = pick_entry(
                    c,
                    this,
                    env,
                    STR_PEAK_RACE_LIST,
                    PEAK_RACE_LOCATIONS,
                    RACE_PEAK_STRIDE,
                )?;
                let count = if gpw(c, GP_PEAK) == 2 { 3 } else { 4 };
                event_boxes(c, this, env, count)?;
                Ok(selection)
            }
            MAPEVENT_FREESTYLE => {
                let selection = pick_entry(
                    c,
                    this,
                    env,
                    STR_PEAK_FREESTYLE_LIST,
                    FREESTYLE_LOCATIONS,
                    FREESTYLE_PEAK_STRIDE,
                )?;
                event_boxes(c, this, env, 5)?;
                Ok(selection)
            }
            MAPEVENT_FREERIDE => {
                let selection = pick_entry(
                    c,
                    this,
                    env,
                    STR_PEAK_FREERIDE_LIST,
                    FREERIDE_LOCATIONS,
                    FREERIDE_PEAK_STRIDE,
                )?;
                hide_all_boxes(c, this, env)?;
                Ok(selection)
            }
            _ => Ok(0),
        }
    }

    // ---- location name, help text and event type -------------------------------------------

    /// "SE_Run" gets the location name.
    fn location_name(c: &mut Cpu, this: u64, env: &Env, bes: &Bes) -> R<()> {
        let run = find_named(c, this, STR_SE_RUN)?;
        let location = desc_word(c, env, loc::LOCATION);
        let name = call(c, GET_TRACK_NAME, &[bes.race, location])?;
        call(c, SET_ASCII, &[run, name])?;
        Ok(())
    }

    /// The help text set from a string key: hash, then `setUnicodeStringByID(HelpText, hash)`.
    fn set_help_key(c: &mut Cpu, map_obj: u64, key: u64) -> R<()> {
        set_text_key(c, map_obj, key)?;
        Ok(())
    }

    /// The locked help of the time (6..8, `"%S"`) and points (9..11, `"%S Jam"`) peak events: the
    /// location name formatted into the locale's `kT_HELPLockCompEvent` line, set wrapped.
    fn wide_help(
        c: &mut Cpu,
        env: &Env,
        bes: &Bes,
        map_obj: u64,
        format_text: u32,
        w: Wide,
    ) -> R<()> {
        call(c, USTR_FROM_ASCII, &[sx(w.fmt), format_text as u64])?;
        let location = desc_word(c, env, loc::LOCATION);
        let name = call(c, GET_TRACK_NAME, &[bes.race, location])?;
        call(c, USTR_SPRINTF, &[sx(w.part), sx(w.fmt), name])?;

        // locale->getStringByHash(hash): the table and delta are read before the hash call, the
        // function after it.
        let app = gpw(c, GP_APP);
        let locale = rd(c, app, APP_LOCALE);
        let table = rd(c, locale, LOCALE_VTABLE) as u32;
        let delta = c.lh(table.wrapping_add(LOCALE_GET_STRING));
        let receiver = add32(locale, delta as u32);
        let hash = call(c, STR_HASH, &[STR_HELP_LOCK_COMP_EVENT as u64])?;
        let target = c.lw(table.wrapping_add(LOCALE_GET_STRING + 4)) as u32;
        let text = call(c, target, &[receiver, hash])?;

        call(c, USTR_COPY, &[sx(w.pre), text])?;
        call(c, USTR_SPRINTF, &[sx(w.line), sx(w.pre), sx(w.part)])?;
        call(c, SET_WRAPPED, &[map_obj, sx(w.line)])?;
        Ok(())
    }

    /// The help-text ladder of an entry without its own key (types 4 and 5: rival challenge
    /// available / locked; 6..8 and 9..11: the peak time and points events).
    fn locked_help_ladder(
        c: &mut Cpu,
        this: u64,
        env: &Env,
        bes: &Bes,
        map_obj: u64,
        selection: u32,
    ) -> R<()> {
        let kind = desc_word(c, env, loc::GAME_EVENT) as u32;
        match kind {
            4 => {
                if flag_word(c, this, map::LOCATION_UNLOCKED, selection) != 0 {
                    set_help_key(c, map_obj, STR_HELP_CHAL_AVAIL as u64)
                } else {
                    set_help_key(c, map_obj, STR_HELP_LOCK_COMP_RACE as u64)
                }
            }
            5 => {
                if flag_word(c, this, map::LOCATION_UNLOCKED, selection) != 0 {
                    set_help_key(c, map_obj, STR_HELP_CHAL_AVAIL as u64)
                } else {
                    set_help_key(c, map_obj, STR_HELP_LOCK_COMP_FREE as u64)
                }
            }
            6..=8 => {
                if flag_word(c, this, map::LOCATION_UNLOCKED, selection) != 0 {
                    set_help_key(c, map_obj, STR_HELP_CHAL_AVAIL as u64)
                } else {
                    lend(c, WIDE_BYTES, |c, base| -> R<_> {
                        wide_help(c, env, bes, map_obj, STR_WIDE_FMT_S, wide_plain(base))
                    })
                }
            }
            9..=11 => {
                if flag_word(c, this, map::LOCATION_UNLOCKED, selection) != 0 {
                    set_help_key(c, map_obj, STR_HELP_CHAL_AVAIL as u64)
                } else {
                    lend(c, WIDE_BYTES, |c, base| -> R<_> {
                        wide_help(c, env, bes, map_obj, STR_WIDE_FMT_S_JAM, wide_jam(base))
                    })
                }
            }
            _ => Ok(()),
        }
    }

    /// The station test and the help text; returns the event type (the whole register) that
    /// selects the two texts: stations are freeride without a default-event lookup, other entries
    /// resolve a freeride type with `BENewRaceInt_MapEventType`.
    fn help_and_type(
        c: &mut Cpu,
        this: u64,
        env: &Env,
        bes: &Bes,
        map_obj: u64,
        selection: u32,
    ) -> R<u64> {
        let location = desc_word(c, env, loc::LOCATION);
        let mut kind = desc_word(c, env, loc::GAME_EVENT);
        if (location as u32).wrapping_sub(LOCATION_HUB_A) < 5 {
            if gpw(c, GP_MAP_STATE) == MAPSTATE_SELECTLOCATION {
                set_help_key(c, map_obj, STR_HELP_STATIONS as u64)?;
            }
            return Ok(GAMEEVENT_FREERIDE);
        }

        let key = sx(env.desc.wrapping_add(loc::EVENT_DESCRIPTION));
        let compare = call(c, STRCMP, &[key, STR_EMPTY as u64])?;
        if compare != 0 {
            // the entry names its own help text
            if gpw(c, GP_MAP_STATE) == MAPSTATE_SELECTLOCATION {
                set_help_key(c, map_obj, key)?;
            }
        } else {
            locked_help_ladder(c, this, env, bes, map_obj, selection)?;
        }
        if kind == GAMEEVENT_FREERIDE {
            let location = desc_word(c, env, loc::LOCATION);
            kind = call(c, MAP_EVENT_TYPE, &[bes.race, location])?;
        }
        Ok(kind)
    }

    /// The same string key names both texts (`text` = "SE_Event", `title` = "PEAKno").
    fn both_by_key(c: &mut Cpu, text: u64, title: u64, key: u32) -> R<()> {
        set_text_key(c, text, key as u64)?;
        set_text_key(c, title, key as u64)?;
        Ok(())
    }

    /// The event type switch (table at 0x4717c0, 13 entries): the type name in "SE_Event" and
    /// "PEAKno"; the rival, time and points challenges name the title "Rival".
    fn event_type_texts(c: &mut Cpu, kind: u64, text: u64, title: u64) -> R<()> {
        match kind {
            0 => both_by_key(c, text, title, STR_CMN_RACE_CAPS),
            1 => both_by_key(c, text, title, STR_CMN_SLOPE_CAPS),
            2 => both_by_key(c, text, title, STR_CMN_SUPERPIPE),
            3 => both_by_key(c, text, title, STR_CMN_BIG_AIR_CAPS),
            4 | 5 => rival_title(c, text, title, STR_TITLE_RIVAL_CHALLENGE),
            6..=8 => rival_title(c, text, title, STR_MAP_CHAL10),
            9..=11 => rival_title(c, text, title, STR_MAP_CHAL9),
            12 => both_by_key(c, text, title, STR_CMN_STATE_FREE_RIDE),
            _ => Ok(()),
        }
    }

    /// `text` by key, `title` the ASCII word "Rival".
    fn rival_title(c: &mut Cpu, text: u64, title: u64, key: u32) -> R<()> {
        set_text_key(c, text, key as u64)?;
        call(c, SET_ASCII, &[title, STR_RIVAL as u64])?;
        Ok(())
    }

    // ---- the two data rows -------------------------------------------------------------------

    /// Freeride: collectibles found / total and big challenges done / total ("N/A" without any).
    /// Returns what the last call left in `v0`.
    fn freeride_data_rows(c: &mut Cpu, this: u64, env: &Env, bes: &Bes) -> R<u64> {
        let location = desc_word(c, env, loc::LOCATION);

        let label = find_named(c, this, STR_SE_DATA1_LABEL)?;
        set_text_key(c, label, STR_MAP_COLLECTIBLES as u64)?;
        let value = find_named(c, this, STR_SE_DATA1)?;
        let found = call(c, MISSION_COLLECTED, &[bes.mission, 0, location])?;
        let total = call(c, MISSION_TOTAL, &[bes.mission, location])?;
        call(
            c,
            SPRINTF,
            &[sx(env.buf), STR_FMT_PAIR as u64, found, total],
        )?;
        call(c, SET_ASCII, &[value, sx(env.buf)])?;

        let label = find_named(c, this, STR_SE_DATA2_LABEL)?;
        set_text_key(c, label, STR_MAP_BIG_CHALLENGES as u64)?;
        let value = find_named(c, this, STR_SE_DATA2)?;
        let done = call(c, MISSION_DONE, &[bes.mission, location])?;
        let count = call(c, MISSION_COUNT, &[bes.mission, location])?;
        call(c, SPRINTF, &[sx(env.buf), STR_FMT_PAIR as u64, done, count])?;
        call(c, SET_ASCII, &[value, sx(env.buf)])?;
        let count = call(c, MISSION_COUNT, &[bes.mission, location])?;
        if count != 0 {
            return Ok(count);
        }
        call(c, SET_ASCII, &[value, STR_NA as u64])
    }

    /// Races and freestyle: the medal and the top time (races) or top score. Returns what the
    /// last call left in `v0`.
    fn medal_data_rows(c: &mut Cpu, this: u64, env: &Env, bes: &Bes) -> R<u64> {
        show(c, this, STR_SE_DATA1_LABEL)?;
        show(c, this, STR_SE_DATA1)?;
        let label = find_named(c, this, STR_SE_DATA1_LABEL)?;
        set_text_key(c, label, STR_MAP_MEDAL as u64)?;

        let location = desc_word(c, env, loc::LOCATION);
        let kind = desc_word(c, env, loc::GAME_EVENT);
        let medal = call(
            c,
            TRACK_MEDAL,
            &[bes.reward, 0, bes.char_id, kind, location],
        )?;
        let value = find_named(c, this, STR_SE_DATA1)?;
        if medal == MEDAL_NONE {
            set_text_key(c, value, STR_CMN_NO_MEDAL as u64)?;
        } else {
            let text = call(c, GET_MEDAL_TEXT, &[this, medal])?;
            call(c, SET_WIDE, &[value, text])?;
        }

        let label = find_named(c, this, STR_SE_DATA2_LABEL)?;
        let value = find_named(c, this, STR_SE_DATA2)?;
        if gpw(c, GP_SELECTED_EVENT) as i64 == MAPEVENT_RACE {
            set_text_key(c, label, STR_CMN_TOP_TIME as u64)?;
            let best = call(c, HIGH_SCORE, &[bes.score, 0, location, kind])?;
            let text = call(c, FORMAT_MIN_SEC, &[best])?;
            let last = call(c, SET_ASCII, &[value, text])?;
            if best != 0 {
                return Ok(last);
            }
            call(c, SET_ASCII, &[value, STR_DASH as u64])
        } else {
            set_text_key(c, label, STR_CMN_TOP_SCORE as u64)?;
            let best = call(c, HIGH_SCORE, &[bes.score, 0, location, kind])?;
            call(c, SPRINTF, &[sx(env.buf2), STR_FMT_D as u64, best])?;
            let last = call(c, SET_ASCII, &[value, sx(env.buf2)])?;
            if best != 0 {
                return Ok(last);
            }
            call(c, SET_ASCII, &[value, STR_DASH as u64])
        }
    }

    // ---- the function ---------------------------------------------------------------------

    fn refresh_event_list_body(c: &mut Cpu, this: u64, env: &Env) -> R<u64> {
        let map_obj = help_text_object(c, this)?;
        let bes = interfaces(c)?;
        popup_art(c, this)?;
        peak_title_art(c, this)?;
        let title = find_named(c, this, STR_PEAKNO)?;
        let selection = select_goal(c, this, env)?;

        location_name(c, this, env, &bes)?;
        let text = find_named(c, this, STR_SE_EVENT)?;
        let kind = help_and_type(c, this, env, &bes, map_obj, selection)?;
        event_type_texts(c, kind, text, title)?;

        if gpw(c, GP_MAP_STATE) == MAPSTATE_SELECTLOCATION {
            call(
                c,
                SHOW_EVENT_PATHS,
                &[this, sx(env.desc.wrapping_add(loc::PATH_NAME))],
            )?;
        }
        if gpw(c, GP_SELECTED_EVENT) as i64 == MAPEVENT_FREERIDE {
            freeride_data_rows(c, this, env, &bes)
        } else {
            medal_data_rows(c, this, env, &bes)
        }
    }

    /// `EventSelect_RefreshEventList` (0x207430, `cUITemplate_MAP::setupLocationInfo`): fills the
    /// location panel of the selected list entry: the location name, the event type and help
    /// text, the path overlay, and the two data rows (collectibles and challenges for freeride,
    /// otherwise the medal and the top time or score). Returns what the last call left in `v0`.
    pub fn refresh_event_list(c: &mut Cpu, this: u64) -> R<u64> {
        lend(c, SCRATCH_BYTES, |c, base| -> R<_> {
            refresh_event_list_body(c, this, &Env::new(base))
        })
    }
    pub fn refresh_event_list_a(c: &mut Cpu) {
        adapt(c, refresh_event_list_a_entry)
    }

    fn refresh_event_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(refresh_event_list(c, this)?))
    }

    pub const ENTRIES: &[(u32, GuestFn, &str)] = &[(
        0x0020_7430,
        refresh_event_list_a,
        "EventSelect_RefreshEventList",
    )];
}

/// The map's mode switch: `EventSelect_SetMode` (0x002030a0, `cUITemplate_MAP::setupMenuFocus`) and
/// the layout it feeds, `EventSelect_UpdateModePanels` (0x00202ad8, `setupLayout`).
///
/// Both read the three gp-relative map statics (`mMapState`, `mSelectedEvent`, `mPeak`,
/// `mMapStyle`) at the points the old bodies read them, find widgets by name and drive them
/// through their virtual slots (`+0x38` setFocus, `+0x40` setStatic, `+0x48` setVisible: the
/// slot's `i16` this-delta at the slot offset, the target at `+4`). The 32-byte `sprintf`
/// destinations of `UpdateModePanels` are scratch below `sp`.
pub mod mode {
    use super::*;

    // Same-unit callees: called by address so the call logs match the old bodies.
    const SET_MAP_TAB_MODE: u32 = 0x0020_3cb8; // EventSelect_SetMapTabMode(this, flag) = setShowInfo
    const REFRESH_PEAK_LIST: u32 = 0x0020_3d40; // EventSelect_RefreshPeakList(this)
    const REFRESH_PEAK_GOALS: u32 = 0x0020_5098; // EventSelect_RefreshPeakGoals(this)
    const REFRESH_EVENT_LIST: u32 = 0x0020_7430; // EventSelect_RefreshEventList(this)

    /// Widget virtual slots (byte offset of the `{ i16 delta; i16; u32 fn }` entry).
    const SLOT_SET_FOCUS: u32 = 0x38;
    const SLOT_SET_STATIC: u32 = 0x40;
    const SLOT_SET_VISIBLE: u32 = 0x48;
    /// `widget->mAttr` word; bit 0 is `mOrientation = kORIENTATION_VERTICAL`.
    const WIDGET_ATTR: u32 = 0x14;
    /// `cUIMenu::mScrollItemCurrent` (a byte).
    const MENU_SCROLL_ITEM: u32 = 0x95;
    /// Scratch of `UpdateModePanels`: `name[32]` at `+0x00`, `next[32]` at `+0x20`,
    /// `again[32]` at `+0x40` (the old frame's `sp+0x00/0x20/0x40`).
    const SCRATCH_BYTES: u32 = 0x60;
    const SCRATCH_NEXT: u32 = 0x20;
    const SCRATCH_AGAIN: u32 = 0x40;
    /// `eMapStyle` `kMAPSTYLE_PAUSE_MAP`: styles below it show the title text / skip the tabs.
    const STYLE_PAUSE_MAP: u64 = 2;

    // Strings (name addresses; text in the comment).
    const STR_SUBTITLE: u32 = 0x0046_f9e0; // "SubTitle"
    const STR_SP_PEAK_LIST: u32 = 0x0047_0600; // "SP_PeakList"
    const STR_SPG_PEAK1_GOALS: u32 = 0x0047_0918; // "SPG_Peak1Goals"
    const STR_SPG_PEAK2_GOALS: u32 = 0x0047_0928; // "SPG_Peak2Goals"
    const STR_SPG_PEAK3_GOALS: u32 = 0x0047_0938; // "SPG_Peak3Goals"
    const STR_PEAK1_RACE: u32 = 0x0047_0948; // "Peak1RaceLocations"
    const STR_PEAK1_FREESTYLE: u32 = 0x0047_0960; // "Peak1FreestyleLocations"
    const STR_PEAK1_FREERIDE: u32 = 0x0047_0978; // "Peak1FreerideLocations"
    const STR_PEAK2_RACE: u32 = 0x0047_0990; // "Peak2RaceLocations"
    const STR_PEAK2_FREESTYLE: u32 = 0x0047_09a8; // "Peak2FreestyleLocations"
    const STR_PEAK2_FREERIDE: u32 = 0x0047_09c0; // "Peak2FreerideLocations"
    const STR_PEAK3_RACE: u32 = 0x0047_09d8; // "Peak3RaceLocations"
    const STR_PEAK3_FREESTYLE: u32 = 0x0047_09f0; // "Peak3FreestyleLocations"
    const STR_PEAK3_FREERIDE: u32 = 0x0047_0a08; // "Peak3FreerideLocations"
    const STR_CONFIRM_MENU: u32 = 0x0047_0a20; // "ConfirmMenu"
    const STR_CONFIRM_MENU_NO: u32 = 0x0047_06c8; // "ConfirmMenu_No"
    const STR_TITLE_TITLE: u32 = 0x0047_0518; // "title_title"
    const STR_KT_240_SELECT_PEAK: u32 = 0x0047_07c0; // "kT_240SelectPeak"
    const STR_KT_FE_HELP_SELECT_MODE: u32 = 0x0047_0a30; // "kT_FEHelpSelectMode"
    const STR_KT_240_SELECT_EVENT: u32 = 0x0047_0a48; // "kT_240SelectEvent"
    const STR_KT_FE_SEL_PEAK_GOAL: u32 = 0x0047_0828; // "kT_FESelPeakGoal"
    const STR_KT_FE_SEL_RACE_EVENT: u32 = 0x0047_08e0; // "kT_FESelRaceEvent"
    const STR_KT_FE_SEL_FS_EVENT: u32 = 0x0047_08f8; // "kT_FESelFSEvent"
    const STR_KT_FE_SEL_FR_EVENT: u32 = 0x0047_0908; // "kT_FESelFREvent"
    const STR_SELECT_PEAK: u32 = 0x0047_07d8; // "SelectPeak"
    const STR_SELECT_PEAK_GOAL: u32 = 0x0047_07e8; // "SelectPeakGoal"
    const STR_SELECT_EVENT: u32 = 0x0047_07f8; // "SelectEvent"
    const STR_INDICATORS: u32 = 0x0047_07a0; // "Indicators"
    const STR_PEAK0_INDICATORS: u32 = 0x0047_0840; // "peak0indicators"
    const STR_PEAK1_INDICATORS: u32 = 0x0047_0850; // "peak1indicators"
    const STR_PEAK2_INDICATORS: u32 = 0x0047_0860; // "peak2indicators"
    const STR_PEAK_PCT_D_INDICATORS: u32 = 0x0047_0870; // "peak%dindicators"
    const STR_SPG_PEAK_PCT_D_GOALS: u32 = 0x0047_06d8; // "SPG_Peak%dGoals"
    const STR_SPG_RACE_FS_EVENTS: u32 = 0x0047_0888; // "SPG_RaceFSEvents"
    const STR_SPG_FREERIDE_GOALS: u32 = 0x0047_08a0; // "SPG_FreerideGoals"
    const STR_SPG_EARNINGS_GOALS: u32 = 0x0047_08b8; // "SPG_EarningsGoals"
    const STR_SPG_INFO_BACK: u32 = 0x0047_08d0; // "SPG_InfoBack"
    const STR_SP_INFO: u32 = 0x004a_2608; // "SP_Info"
    const STR_LOCKS: u32 = 0x004a_2610; // "Locks"
    const STR_SE_INFO: u32 = 0x004a_2630; // "SE_Info"
    /// The six map-tab widgets, in the order the old bodies hide/show them.
    const MAP_TABS: [u32; 6] = [
        0x004a_25b0, // "maptab"
        0x0047_0808, // "pdamaptab back"
        0x0047_0818, // "pdabtext1"
        0x004a_2618, // "pdaps2x"
        0x004a_2620, // "pdaxba"
        0x004a_2628, // "pdangca"
    ];
    /// The three per-peak indicator groups.
    const PEAK_INDICATORS: [u32; 3] = [
        STR_PEAK0_INDICATORS,
        STR_PEAK1_INDICATORS,
        STR_PEAK2_INDICATORS,
    ];

    // -----------------------------------------------------------------------------------------
    // Shared steps.

    /// `mAttr.mOrientation = kORIENTATION_VERTICAL`: `*(widget + 0x14) |= 1`.
    fn set_vertical(c: &mut Cpu, widget: u64) {
        let attr = rd(c, widget, WIDGET_ATTR) | 1;
        wr(c, widget, WIDGET_ATTR, attr);
    }

    /// `hideObj_2030A0`: find the widget by name; when it exists, `setFocus(0)` then
    /// `setVisible(0)` through its virtual slots (the table is read again for the second call).
    /// Returns the found widget (the whole `v0`, null included).
    fn find_and_hide(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
        let widget = find_named(c, this, name)?;
        if widget != 0 {
            wcall(c, widget, SLOT_SET_FOCUS, &[0])?;
            wcall(c, widget, SLOT_SET_VISIBLE, &[0])?;
        }
        Ok(widget)
    }

    /// `if (mMapStyle < kMAPSTYLE_PAUSE_MAP) setUnicodeStringByID(title_title, hash(text))`.
    /// Returns what `v0` holds at the end of the old tail: the text call's answer, or `0` (the
    /// failed `sltiu` of the style compare) when the style is not below `STYLE_PAUSE_MAP`
    /// (an unsigned 64-bit compare of the sign-extended word).
    fn set_title_text(c: &mut Cpu, this: u64, text: u32) -> R<u64> {
        let style = gpw(c, GP_MAP_STYLE);
        if style >= STYLE_PAUSE_MAP {
            return Ok(0);
        }
        let title = find_named(c, this, STR_TITLE_TITLE)?;
        let hash = call(c, STR_HASH, &[text as u64])?;
        call(c, SET_TEXT_ID, &[title, hash])
    }

    // -----------------------------------------------------------------------------------------
    // EventSelect_SetMode (0x002030a0) = cUITemplate_MAP::setupMenuFocus(focus).

    /// `setupMenuFocus` popup branch: hide `Locks`, show and focus the confirm menu and set the
    /// `ConfirmMenu_No` button visible/non-static (popup type 0) or hidden/static. The answer is
    /// the last (`setStatic`) call's.
    fn focus_confirm_popup(c: &mut Cpu, this: u64, popup: u64) -> R<u64> {
        hide(c, this, STR_LOCKS)?;
        wcall(c, popup, SLOT_SET_FOCUS, &[1])?;
        wcall(c, popup, SLOT_SET_VISIBLE, &[1])?;
        let popup_type = rd(c, this, map::POPUP_TYPE);
        let button = find_named(c, this, STR_CONFIRM_MENU_NO)?;
        if popup_type == 0 {
            wcall(c, button, SLOT_SET_VISIBLE, &[1])?;
            wcall(c, button, SLOT_SET_STATIC, &[0])
        } else {
            wcall(c, button, SLOT_SET_VISIBLE, &[0])?;
            wcall(c, button, SLOT_SET_STATIC, &[1])
        }
    }

    /// `kMAPSTATE_SELECTPEAK`: refresh the list, show and focus the peak list (vertical), set the
    /// title for the select-peak styles.
    fn focus_peak_list(c: &mut Cpu, this: u64, peak_list: u64) -> R<u64> {
        call(c, REFRESH_PEAK_LIST, &[this])?;
        if peak_list != 0 {
            set_vertical(c, peak_list);
            wcall(c, peak_list, SLOT_SET_FOCUS, &[1])?;
            wcall(c, peak_list, SLOT_SET_VISIBLE, &[1])?;
        }
        set_title_text(c, this, STR_KT_240_SELECT_PEAK)
    }

    /// `kMAPSTATE_SELECTGOAL`: refresh the goals, then show (vertical, setVisible then setFocus)
    /// the goal list of the peak: peak 0's when it exists, else peak 1's when `mPeak == 1` and it
    /// exists, else the third (also when the first or second is missing).
    fn focus_goal_list(c: &mut Cpu, this: u64, goals: [u64; 3]) -> R<u64> {
        call(c, REFRESH_PEAK_GOALS, &[this])?;
        let peak = gpw(c, GP_PEAK);
        let list = if peak == 0 && goals[0] != 0 {
            goals[0]
        } else if peak == 1 && goals[1] != 0 {
            goals[1]
        } else {
            goals[2]
        };
        if list != 0 {
            set_vertical(c, list);
            wcall(c, list, SLOT_SET_VISIBLE, &[1])?;
            wcall(c, list, SLOT_SET_FOCUS, &[1])?;
        }
        set_title_text(c, this, STR_KT_FE_HELP_SELECT_MODE)
    }

    /// `kMAPSTATE_SELECTLOCATION`: the location list of (`mPeak`, `mSelectedEvent`) (rows are the
    /// peaks, columns race/freestyle/freeride; anything else selects nothing), shown vertical
    /// (setVisible then setFocus).
    fn focus_location_list(c: &mut Cpu, this: u64, locations: [[u64; 3]; 3]) -> R<u64> {
        let peak = gpw(c, GP_PEAK) as i64;
        let event = gpw(c, GP_SELECTED_EVENT) as i64;
        let list = if (0..=2).contains(&peak) && (0..=2).contains(&event) {
            locations[peak as usize][event as usize]
        } else {
            0
        };
        if list != 0 {
            set_vertical(c, list);
            wcall(c, list, SLOT_SET_VISIBLE, &[1])?;
            wcall(c, list, SLOT_SET_FOCUS, &[1])?;
        }
        set_title_text(c, this, STR_KT_240_SELECT_EVENT)
    }

    /// `EventSelect_SetMode(this, focus)` (0x002030a0): the map's mode switch. Stores `focus` in
    /// `mMapState` after `setShowInfo(0)`, hides the fourteen menus (each found by name, in the
    /// old order), then focuses the confirm popup (while it is up) or the list of the state read
    /// back from `mMapState`. Returns `v0` as the old body left it: the last call's answer;
    /// `0` when the title was skipped; `2` for a state above 2, `1` for a negative one.
    pub fn set_mode(c: &mut Cpu, this: u64, focus: u64) -> R<u64> {
        // Entry `a2`, `a3`, `t0..t3` are not defined here (the callee's `setShowInfo(flag)`).
        call(c, SET_MAP_TAB_MODE, &[this, 0])?;
        gp_set(c, GP_MAP_STATE, focus);
        let peak_list = find_and_hide(c, this, STR_SP_PEAK_LIST)?;
        let goal0 = find_and_hide(c, this, STR_SPG_PEAK1_GOALS)?;
        let goal1 = find_and_hide(c, this, STR_SPG_PEAK2_GOALS)?;
        let goal2 = find_and_hide(c, this, STR_SPG_PEAK3_GOALS)?;
        let event00 = find_and_hide(c, this, STR_PEAK1_RACE)?;
        let event01 = find_and_hide(c, this, STR_PEAK1_FREESTYLE)?;
        let event02 = find_and_hide(c, this, STR_PEAK1_FREERIDE)?;
        let event10 = find_and_hide(c, this, STR_PEAK2_RACE)?;
        let event11 = find_and_hide(c, this, STR_PEAK2_FREESTYLE)?;
        let event12 = find_and_hide(c, this, STR_PEAK2_FREERIDE)?;
        let event20 = find_and_hide(c, this, STR_PEAK3_RACE)?;
        let event21 = find_and_hide(c, this, STR_PEAK3_FREESTYLE)?;
        let event22 = find_and_hide(c, this, STR_PEAK3_FREERIDE)?;
        let popup = find_and_hide(c, this, STR_CONFIRM_MENU)?;
        if rd(c, this, map::POPUP_ACTIVE) != 0 {
            return focus_confirm_popup(c, this, popup);
        }
        // The first six location widgets lived in the old frame (`sw`/`lw`: the sign-extended low
        // word); the last three and the goal lists stayed whole in saved registers.
        let spilled = |widget: u64| sx(widget as u32);
        let locations = [
            [spilled(event00), spilled(event01), spilled(event02)],
            [spilled(event10), spilled(event11), spilled(event12)],
            [event20, event21, event22],
        ];
        let state = gpw(c, GP_MAP_STATE) as i64;
        match state {
            0 => focus_peak_list(c, this, peak_list),
            1 => focus_goal_list(c, this, [goal0, goal1, goal2]),
            2 => focus_location_list(c, this, locations),
            state if state > 2 => Ok(2),
            _ => Ok(1),
        }
    }
    pub fn set_mode_a(c: &mut Cpu) {
        adapt(c, set_mode_a_entry)
    }

    fn set_mode_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        let focus = a.d(1);
        Ok(Out::raw(set_mode(c, this, focus)?))
    }

    // -----------------------------------------------------------------------------------------
    // EventSelect_UpdateModePanels (0x00202ad8) = cUITemplate_MAP::setupLayout().

    /// Hide the six map-tab widgets; the answer is the last call's.
    fn hide_map_tabs(c: &mut Cpu, this: u64) -> R<u64> {
        let mut last = 0;
        for name in MAP_TABS {
            last = hide(c, this, name)?;
        }
        Ok(last)
    }

    /// Show the six map-tab widgets; the answer is the last call's.
    fn show_map_tabs(c: &mut Cpu, this: u64) -> R<u64> {
        let mut last = 0;
        for name in MAP_TABS {
            last = show(c, this, name)?;
        }
        Ok(last)
    }

    /// The tail both peak and goal layouts share: the map tabs are hidden while the list's
    /// selected entry `item` is 3 (the mountain / the earnings goals), otherwise shown for the
    /// styles from `STYLE_PAUSE_MAP` on; below it the old `sltiu` leaves `1` in `v0`.
    fn finish_map_tabs(c: &mut Cpu, this: u64, item: u64) -> R<u64> {
        if item == 3 {
            return hide_map_tabs(c, this);
        }
        let style = gpw(c, GP_MAP_STYLE);
        if style < STYLE_PAUSE_MAP {
            return Ok(1);
        }
        show_map_tabs(c, this)
    }

    /// `kMAPSTATE_SELECTPEAK`.
    fn layout_peak(c: &mut Cpu, this: u64, title: u64) -> R<u64> {
        let hash = call(c, STR_HASH, &[STR_KT_240_SELECT_PEAK as u64])?;
        call(c, SET_TEXT_ID, &[title, hash])?;
        show(c, this, STR_SELECT_PEAK)?;
        hide(c, this, STR_SP_INFO)?;
        hide(c, this, STR_SELECT_PEAK_GOAL)?;
        hide(c, this, STR_SELECT_EVENT)?;
        if rd(c, this, map::POPUP_ACTIVE) == 0 {
            show(c, this, STR_LOCKS)?;
        }
        hide(c, this, STR_INDICATORS)?;
        hide(c, this, STR_SP_INFO)?;
        let list = find_named(c, this, STR_SP_PEAK_LIST)?;
        let item = if list != 0 {
            c.lbu(at(list, MENU_SCROLL_ITEM))
        } else {
            0
        };
        if rd(c, this, map::SHOW_INFO) != 0 && item != 3 {
            show(c, this, STR_SP_INFO)?;
        }
        finish_map_tabs(c, this, item)
    }

    /// `kMAPSTATE_SELECTGOAL`.
    fn layout_goal(c: &mut Cpu, this: u64, title: u64) -> R<u64> {
        lend(c, SCRATCH_BYTES, |c, buffer| -> R<_> {
            let name = buffer;
            let next = buffer.wrapping_add(SCRATCH_NEXT);
            let hash = call(c, STR_HASH, &[STR_KT_FE_SEL_PEAK_GOAL as u64])?;
            call(c, SET_TEXT_ID, &[title, hash])?;
            hide(c, this, STR_SELECT_PEAK)?;
            show(c, this, STR_SELECT_PEAK_GOAL)?;
            hide(c, this, STR_SELECT_EVENT)?;
            hide(c, this, STR_LOCKS)?;
            show(c, this, STR_INDICATORS)?;
            for indicators in PEAK_INDICATORS {
                hide(c, this, indicators)?;
            }
            let peak = gpw(c, GP_PEAK);
            call(
                c,
                SPRINTF,
                &[name as u64, STR_PEAK_PCT_D_INDICATORS as u64, peak],
            )?;
            show(c, this, name)?;
            hide(c, this, STR_SPG_RACE_FS_EVENTS)?;
            hide(c, this, STR_SPG_FREERIDE_GOALS)?;
            hide(c, this, STR_SPG_EARNINGS_GOALS)?;
            hide(c, this, STR_SPG_INFO_BACK)?;
            let peak = gpw(c, GP_PEAK);
            call(
                c,
                SPRINTF,
                &[next as u64, STR_SPG_PEAK_PCT_D_GOALS as u64, addi(peak, 1)],
            )?;
            let list = find_named(c, this, next)?;
            let item = if list != 0 {
                c.lbu(at(list, MENU_SCROLL_ITEM))
            } else {
                0
            };
            if rd(c, this, map::SHOW_INFO) != 0 || item == 3 {
                show(c, this, STR_SPG_INFO_BACK)?;
                match item {
                    0 | 1 => {
                        show(c, this, STR_SPG_RACE_FS_EVENTS)?;
                    }
                    2 => {
                        show(c, this, STR_SPG_FREERIDE_GOALS)?;
                    }
                    3 => {
                        show(c, this, STR_SPG_EARNINGS_GOALS)?;
                    }
                    _ => {}
                }
            }
            finish_map_tabs(c, this, item)
        })
    }

    /// `kMAPSTATE_SELECTLOCATION`.
    fn layout_location(c: &mut Cpu, this: u64, title: u64) -> R<u64> {
        lend(c, SCRATCH_BYTES, |c, buffer| -> R<_> {
            let name = buffer;
            let again = buffer.wrapping_add(SCRATCH_AGAIN);
            let event = gpw(c, GP_SELECTED_EVENT);
            hide(c, this, STR_LOCKS)?;
            let text = match event {
                0 => STR_KT_FE_SEL_RACE_EVENT,
                1 => STR_KT_FE_SEL_FS_EVENT,
                _ => STR_KT_FE_SEL_FR_EVENT,
            };
            let hash = call(c, STR_HASH, &[text as u64])?;
            call(c, SET_TEXT_ID, &[title, hash])?;
            hide(c, this, STR_SELECT_PEAK)?;
            hide(c, this, STR_SELECT_PEAK_GOAL)?;
            show(c, this, STR_SELECT_EVENT)?;
            show(c, this, STR_INDICATORS)?;
            for indicators in PEAK_INDICATORS {
                hide(c, this, indicators)?;
            }
            let peak = gpw(c, GP_PEAK);
            call(
                c,
                SPRINTF,
                &[name as u64, STR_PEAK_PCT_D_INDICATORS as u64, peak],
            )?;
            show(c, this, name)?;
            hide(c, this, STR_SE_INFO)?;
            if rd(c, this, map::SHOW_INFO) != 0 {
                show(c, this, STR_SE_INFO)?;
            }
            call(c, REFRESH_EVENT_LIST, &[this])?;
            for indicators in PEAK_INDICATORS {
                hide(c, this, indicators)?;
            }
            let peak = gpw(c, GP_PEAK);
            call(
                c,
                SPRINTF,
                &[again as u64, STR_PEAK_PCT_D_INDICATORS as u64, peak],
            )?;
            show(c, this, again)
        })
    }

    /// `EventSelect_UpdateModePanels(this)` (0x00202ad8): lays the map out for `mMapState`: the
    /// sub-title text, which groups are shown and the per-peak indicators. Returns `v0` as the
    /// old body left it: the last hide/show's answer; `1` when the tabs are skipped by style (or
    /// for a negative state); `mSelectedEvent` for a state above 2.
    pub fn update_mode_panels(c: &mut Cpu, this: u64) -> R<u64> {
        // Entry `a1..a3`, `t0..t3` ride along into the first `StrHash` in the old body (it reads
        // only `a0`).
        let title = find_named(c, this, STR_SUBTITLE)?;
        let state = gpw(c, GP_MAP_STATE) as i64;
        match state {
            0 => layout_peak(c, this, title),
            1 => layout_goal(c, this, title),
            2 => layout_location(c, this, title),
            state if state > 2 => Ok(gpw(c, GP_SELECTED_EVENT)),
            _ => Ok(1),
        }
    }
    pub fn update_mode_panels_a(c: &mut Cpu) {
        adapt(c, update_mode_panels_a_entry)
    }

    fn update_mode_panels_a_entry(c: &mut Cpu, a: &Args) -> Done {
        let this = a.d(0);
        Ok(Out::raw(update_mode_panels(c, this)?))
    }

    pub const ENTRIES: &[(u32, GuestFn, &str)] = &[
        (0x0020_30a0, set_mode_a, "EventSelect_SetMode"),
        (
            0x0020_2ad8,
            update_mode_panels_a,
            "EventSelect_UpdateModePanels",
        ),
    ];
}

// The adapters at the unit level (the registration tool names them unqualified).
pub use eventlist::refresh_event_list_a;
pub use eventpaths::{get_medal_text_a, show_event_paths_a};
pub use mode::{set_mode_a, update_mode_panels_a};
pub use peakgoals::refresh_peak_goals_a;
pub use peaklist::refresh_peak_list_a;
pub use peaktexts::setup_peak_texts_a;
pub use small::{
    handle_input_a, hide_map_pic_a, init_a, init_peak_locks_a, is_event_completed_a,
    is_event_unlocked_a, load_map_image_a, on_activate_a, on_widget_created_a, on_widget_notify_a,
    post_input_a, reset_flags_a, set_highlight_color_a, set_map_tab_mode_a, set_unlocked_color_a,
    shutdown_a, transition_in_a, update_a, update_confirm_popup_a,
};
pub use widgetaction::widget_action_a;

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0020_0700, init_a, "EventSelect_Init"),
    (
        0x0020_09d0,
        on_widget_created_a,
        "EventSelect_OnWidgetCreated",
    ),
    (0x0020_0a70, transition_in_a, "EventSelect_TransitionIn"),
    (0x0020_0ac0, on_activate_a, "EventSelect_OnActivate"),
    (0x0020_0af0, shutdown_a, "EventSelect_Shutdown"),
    (
        0x0020_0b50,
        is_event_completed_a,
        "EventSelect_IsEventCompleted",
    ),
    (
        0x0020_0d00,
        is_event_unlocked_a,
        "EventSelect_IsEventUnlocked",
    ),
    (
        0x0020_0de8,
        setup_peak_texts_a,
        "EventSelect_SetupPeakTexts",
    ),
    (0x0020_1720, reset_flags_a, "EventSelect_ResetFlags"),
    (0x0020_1750, init_peak_locks_a, "EventSelect_InitPeakLocks"),
    (0x0020_1868, hide_map_pic_a, "EventSelect_HideMapPic"),
    (0x0020_18a8, widget_action_a, "EventSelect_OnWidgetAction"),
    (
        0x0020_2738,
        on_widget_notify_a,
        "EventSelect_OnWidgetNotify",
    ),
    (0x0020_2768, handle_input_a, "EventSelect_HandleInput"),
    (0x0020_2770, post_input_a, "EventSelect_PostInput"),
    (0x0020_2828, update_a, "EventSelect_Update"),
    (
        0x0020_2ad8,
        update_mode_panels_a,
        "EventSelect_UpdateModePanels",
    ),
    (0x0020_30a0, set_mode_a, "EventSelect_SetMode"),
    (0x0020_3990, load_map_image_a, "EventSelect_LoadMapImage"),
    (
        0x0020_3a58,
        update_confirm_popup_a,
        "EventSelect_UpdateConfirmPopup",
    ),
    (0x0020_3cb8, set_map_tab_mode_a, "EventSelect_SetMapTabMode"),
    (
        0x0020_3d40,
        refresh_peak_list_a,
        "EventSelect_RefreshPeakList",
    ),
    (0x0020_4ff0, get_medal_text_a, "EventSelect_GetMedalText"),
    (
        0x0020_5098,
        refresh_peak_goals_a,
        "EventSelect_RefreshPeakGoals",
    ),
    (
        0x0020_6690,
        show_event_paths_a,
        "EventSelect_ShowEventPaths",
    ),
    (
        0x0020_7430,
        refresh_event_list_a,
        "EventSelect_RefreshEventList",
    ),
    (
        0x0020_83d8,
        set_highlight_color_a,
        "EventSelect_SetHighlightColor",
    ),
    (
        0x0020_8438,
        set_unlocked_color_a,
        "EventSelect_SetUnlockedColor",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x0020_0700, init_a, "EventSelect_Init"),
    (
        0x0020_09d0,
        on_widget_created_a,
        "EventSelect_OnWidgetCreated",
    ),
    (0x0020_0a70, transition_in_a, "EventSelect_TransitionIn"),
    (0x0020_0ac0, on_activate_a, "EventSelect_OnActivate"),
    (0x0020_0af0, shutdown_a, "EventSelect_Shutdown"),
    (
        0x0020_0b50,
        is_event_completed_a,
        "EventSelect_IsEventCompleted",
    ),
    (
        0x0020_0d00,
        is_event_unlocked_a,
        "EventSelect_IsEventUnlocked",
    ),
    (
        0x0020_0de8,
        setup_peak_texts_a,
        "EventSelect_SetupPeakTexts",
    ),
    (0x0020_1720, reset_flags_a, "EventSelect_ResetFlags"),
    (0x0020_1750, init_peak_locks_a, "EventSelect_InitPeakLocks"),
    (0x0020_1868, hide_map_pic_a, "EventSelect_HideMapPic"),
    (0x0020_18a8, widget_action_a, "EventSelect_OnWidgetAction"),
    (
        0x0020_2738,
        on_widget_notify_a,
        "EventSelect_OnWidgetNotify",
    ),
    (0x0020_2768, handle_input_a, "EventSelect_HandleInput"),
    (0x0020_2770, post_input_a, "EventSelect_PostInput"),
    (0x0020_2828, update_a, "EventSelect_Update"),
    (
        0x0020_2ad8,
        update_mode_panels_a,
        "EventSelect_UpdateModePanels",
    ),
    (0x0020_30a0, set_mode_a, "EventSelect_SetMode"),
    (0x0020_3990, load_map_image_a, "EventSelect_LoadMapImage"),
    (
        0x0020_3a58,
        update_confirm_popup_a,
        "EventSelect_UpdateConfirmPopup",
    ),
    (0x0020_3cb8, set_map_tab_mode_a, "EventSelect_SetMapTabMode"),
    (
        0x0020_3d40,
        refresh_peak_list_a,
        "EventSelect_RefreshPeakList",
    ),
    (0x0020_4ff0, get_medal_text_a, "EventSelect_GetMedalText"),
    (
        0x0020_5098,
        refresh_peak_goals_a,
        "EventSelect_RefreshPeakGoals",
    ),
    (
        0x0020_6690,
        show_event_paths_a,
        "EventSelect_ShowEventPaths",
    ),
    (
        0x0020_7430,
        refresh_event_list_a,
        "EventSelect_RefreshEventList",
    ),
    (
        0x0020_83d8,
        set_highlight_color_a,
        "EventSelect_SetHighlightColor",
    ),
    (
        0x0020_8438,
        set_unlocked_color_a,
        "EventSelect_SetUnlockedColor",
    ),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin (the old body), with the callees
// faked at their override slots (a gated fake per callee: it logs the call through
// `fakes::fake_call`, answers from the callee's class, zeroes the argument lanes a real callee
// would not leave defined, and may change the template's pointers and the map statics behind the
// caller's back, so a read hoisted over a call fails) and the widget virtual calls answered by one
// hooked target (`VIRT`). Fixture ranges: 0x01480000..0x0148f000 (control words, the template,
// the screen/state/app objects, the interfaces, the locale, the widgets, an async manager and a
// scratch area); gate word 0x0148f000, magic 0x4e313703.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, GAME_GP, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    const DATA: u32 = 0x0148_0000;
    const GATE: u32 = 0x0148_f000;
    const MAGIC: u32 = 0x4e31_3703;
    const COUNT: u32 = DATA + 0x10;
    const UNWIND_AT: u32 = DATA + 0x14;
    const SEED: u32 = DATA + 0x18;
    /// Widget lookups answer 0 when `(hash >> 5) & mask == 0` (mask 0: never).
    const NULL_MASK: u32 = DATA + 0x1c;
    const RESULT: u32 = DATA + 0x20;
    /// Canned answers by call index (a table of 64 doublewords).
    const ANSWERS: u32 = DATA + 0x100;
    const THIS: u32 = DATA + 0x1000; // the template (0x2f4 bytes, 0x400 reserved)
    const SCREEN: u32 = DATA + 0x1400;
    const SCREEN2: u32 = DATA + 0x1500;
    const UISTATE: u32 = DATA + 0x1600;
    const UISTATE2: u32 = DATA + 0x1700;
    const APP: u32 = DATA + 0x1800; // SSXApp (gp-0x848): +0x11c manager, +0x8c locale
    const LIBRARY: u32 = DATA + 0x1900; // what cBE_getBE answers
    const IFACES: u32 = DATA + 0x1a00; // sixteen interfaces of 0x40 bytes
    const LOCALE: u32 = DATA + 0x1e00; // +4 and +8: LOCALE_VT
    const LOCALE_VT: u32 = DATA + 0x2000; // 0x200 bytes: slots {delta, _, VIRT}
    const ICON: u32 = DATA + 0x2200; // the map picture (a widget; colour at +0x1c, texture at +0x78)
    const RECORD: u32 = DATA + 0x2300; // the race interface's track info (+0x54: segment)
    const AUDIO: u32 = DATA + 0x2400;
    const NULLS: u32 = DATA + 0x400; // lookup names that answer null: count, then hashes
    const NAMES: u32 = DATA + 0x2500; // eight ASCII strings of 0x20 bytes
    const WIDE_NAMES: u32 = DATA + 0x2700; // eight UTF-16 strings of 0x40 bytes
    const SEL: u32 = DATA + 0x2900; // four selection records of 0x40 bytes (+0x18: the peak)
    const MANAGER: u32 = DATA + 0x3000; // the async manager (0x11c-byte file entries)
    const WIDGETS: u32 = DATA + 0x4000; // sixteen widgets of 0x100 bytes (vtable at +8)
    const WIDGET_VT: u32 = DATA + 0x5000; // 0x200 bytes: slots {delta, _, VIRT}
    /// Free for the parts' own fixture data (0x2000 bytes).
    const EXTRA: u32 = DATA + 0x6000;
    /// Every virtual slot of the fixture's tables points at this hooked, otherwise unused target.
    const VIRT: u32 = 0x0020_a4e0;
    const MAX_CALLS: u32 = 1200;

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 16)
    }

    /// The address of the gp-relative word at `offset`.
    fn gp_word(offset: i32) -> u32 {
        GAME_GP.wrapping_add(offset as u32)
    }

    /// A pointer register: mostly canonical, sometimes with noncanonical upper words.
    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    /// An independent pseudo-random digit `< n` for choice `k` of fixture `seed`.
    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    fn pick(h: u64, pool: &[u64]) -> u64 {
        pool[(h >> 20) as usize % pool.len()]
    }

    fn fill_random(c: &mut Cpu, rng: &mut Rng, base: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            c.bus.write32(base + offset, rng.next_u32());
        }
    }

    /// Every slot of the table at `base` is `{delta, _, VIRT}`.
    fn fill_table(c: &mut Cpu, base: u32, seed: u32) {
        for slot in (0..0x200u32).step_by(8) {
            let delta = [0i16, 4, -4, 8][((seed + slot / 8) % 4) as usize];
            c.bus.write16(base + slot, delta as u16);
            c.bus.write32(base + slot + 4, VIRT);
        }
    }

    /// The NUL-terminated ASCII string at `address` (at most 255 bytes).
    fn read_cstr(c: &mut Cpu, address: u32) -> Vec<u8> {
        let mut text = Vec::new();
        for i in 0..255u32 {
            let byte = c.lbu(address.wrapping_add(i)) as u8;
            if byte == 0 {
                break;
            }
            text.push(byte);
        }
        text
    }

    /// `sprintf(out, fmt, args..)` as the C library does it for `%d %i %u %x %s %S %c %%` with
    /// optional zero flag and width; `%s` and `%S` read the guest string (a pointer into the stack
    /// compares by its text). Writes the text and the NUL, answers the length.
    fn format_c(c: &mut Cpu, out: u32, fmt: u32, args: &[u64]) -> usize {
        let mut text: Vec<u8> = Vec::new();
        let mut next = 0usize;
        let mut i = 0u32;
        loop {
            let ch = c.lbu(fmt.wrapping_add(i)) as u8;
            i += 1;
            if ch == 0 {
                break;
            }
            if ch != b'%' {
                text.push(ch);
                continue;
            }
            let mut zero = false;
            let mut width = 0usize;
            let mut spec = c.lbu(fmt.wrapping_add(i)) as u8;
            i += 1;
            if spec == b'0' {
                zero = true;
                spec = c.lbu(fmt.wrapping_add(i)) as u8;
                i += 1;
            }
            while spec.is_ascii_digit() {
                width = width * 10 + (spec - b'0') as usize;
                spec = c.lbu(fmt.wrapping_add(i)) as u8;
                i += 1;
            }
            let arg = args.get(next).copied().unwrap_or(0);
            let piece: Vec<u8> = match spec {
                b'%' => vec![b'%'],
                b'd' | b'i' => {
                    next += 1;
                    format!("{}", arg as u32 as i32).into_bytes()
                }
                b'u' => {
                    next += 1;
                    format!("{}", arg as u32).into_bytes()
                }
                b'x' => {
                    next += 1;
                    format!("{:x}", arg as u32).into_bytes()
                }
                b'c' => {
                    next += 1;
                    vec![arg as u8]
                }
                b's' => {
                    next += 1;
                    read_cstr(c, arg as u32)
                }
                b'S' => {
                    next += 1;
                    let mut wide = Vec::new();
                    for k in 0..127u32 {
                        let unit = c.lhu((arg as u32).wrapping_add(2 * k)) as u16;
                        if unit == 0 {
                            break;
                        }
                        wide.push(unit as u8);
                    }
                    wide
                }
                0 => break,
                other => vec![b'%', other],
            };
            let pad = width.saturating_sub(piece.len());
            text.extend(std::iter::repeat(if zero { b'0' } else { b' ' }).take(pad));
            text.extend(piece);
        }
        for (k, byte) in text.iter().enumerate() {
            c.bus.write8(out.wrapping_add(k as u32), *byte);
        }
        c.bus.write8(out.wrapping_add(text.len() as u32), 0);
        text.len()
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

    // Every guest callee of the old bodies of this unit (the direct targets of their calls).
    fake_slots!(
        (
            fake_00144bc0,
            s01,
            OVERRIDE_00144BC0,
            f_00144bc0__generated,
            0x0014_4bc0
        ),
        (
            fake_00144c60,
            s01,
            OVERRIDE_00144C60,
            f_00144c60__generated,
            0x0014_4c60
        ),
        (
            fake_00144df0,
            s01,
            OVERRIDE_00144DF0,
            f_00144df0__generated,
            0x0014_4df0
        ),
        (
            fake_001451e8,
            s01,
            OVERRIDE_001451E8,
            f_001451e8__generated,
            0x0014_51e8
        ),
        (
            fake_00145870,
            s01,
            OVERRIDE_00145870,
            f_00145870__generated,
            0x0014_5870
        ),
        (
            fake_00145d38,
            s01,
            OVERRIDE_00145D38,
            f_00145d38__generated,
            0x0014_5d38
        ),
        (
            fake_00145f90,
            s01,
            OVERRIDE_00145F90,
            f_00145f90__generated,
            0x0014_5f90
        ),
        (
            fake_00146008,
            s01,
            OVERRIDE_00146008,
            f_00146008__generated,
            0x0014_6008
        ),
        (
            fake_001464d0,
            s01,
            OVERRIDE_001464D0,
            f_001464d0__generated,
            0x0014_64d0
        ),
        (
            fake_00146a70,
            s01,
            OVERRIDE_00146A70,
            f_00146a70__generated,
            0x0014_6a70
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
            fake_0014de68,
            s01,
            OVERRIDE_0014DE68,
            f_0014de68__generated,
            0x0014_de68
        ),
        (
            fake_001509f8,
            s01,
            OVERRIDE_001509F8,
            f_001509f8__generated,
            0x0015_09f8
        ),
        (
            fake_00153350,
            s01,
            OVERRIDE_00153350,
            f_00153350__generated,
            0x0015_3350
        ),
        (
            fake_00153390,
            s01,
            OVERRIDE_00153390,
            f_00153390__generated,
            0x0015_3390
        ),
        (
            fake_00153520,
            s01,
            OVERRIDE_00153520,
            f_00153520__generated,
            0x0015_3520
        ),
        (
            fake_001535c0,
            s01,
            OVERRIDE_001535C0,
            f_001535c0__generated,
            0x0015_35c0
        ),
        (
            fake_001542a0,
            s01,
            OVERRIDE_001542A0,
            f_001542a0__generated,
            0x0015_42a0
        ),
        (
            fake_001542e0,
            s01,
            OVERRIDE_001542E0,
            f_001542e0__generated,
            0x0015_42e0
        ),
        (
            fake_00154368,
            s01,
            OVERRIDE_00154368,
            f_00154368__generated,
            0x0015_4368
        ),
        (
            fake_001543e0,
            s01,
            OVERRIDE_001543E0,
            f_001543e0__generated,
            0x0015_43e0
        ),
        (
            fake_001550e8,
            s01,
            OVERRIDE_001550E8,
            f_001550e8__generated,
            0x0015_50e8
        ),
        (
            fake_001552b0,
            s01,
            OVERRIDE_001552B0,
            f_001552b0__generated,
            0x0015_52b0
        ),
        (
            fake_00157bf0,
            s01,
            OVERRIDE_00157BF0,
            f_00157bf0__generated,
            0x0015_7bf0
        ),
        (
            fake_00158870,
            s01,
            OVERRIDE_00158870,
            f_00158870__generated,
            0x0015_8870
        ),
        (
            fake_00158890,
            s01,
            OVERRIDE_00158890,
            f_00158890__generated,
            0x0015_8890
        ),
        (
            fake_001588b0,
            s01,
            OVERRIDE_001588B0,
            f_001588b0__generated,
            0x0015_88b0
        ),
        (
            fake_00158910,
            s01,
            OVERRIDE_00158910,
            f_00158910__generated,
            0x0015_8910
        ),
        (
            fake_00198af0,
            s03,
            OVERRIDE_00198AF0,
            f_00198af0__generated,
            0x0019_8af0
        ),
        (
            fake_001a36e8,
            s03,
            OVERRIDE_001A36E8,
            f_001a36e8__generated,
            0x001a_36e8
        ),
        (
            fake_001a3768,
            s03,
            OVERRIDE_001A3768,
            f_001a3768__generated,
            0x001a_3768
        ),
        (
            fake_001a38c0,
            s03,
            OVERRIDE_001A38C0,
            f_001a38c0__generated,
            0x001a_38c0
        ),
        (
            fake_001a39c0,
            s03,
            OVERRIDE_001A39C0,
            f_001a39c0__generated,
            0x001a_39c0
        ),
        (
            fake_001a3bf0,
            s03,
            OVERRIDE_001A3BF0,
            f_001a3bf0__generated,
            0x001a_3bf0
        ),
        (
            fake_001fd190,
            s04,
            OVERRIDE_001FD190,
            f_001fd190__generated,
            0x001f_d190
        ),
        (
            fake_00200388,
            s05,
            OVERRIDE_00200388,
            f_00200388__generated,
            0x0020_0388
        ),
        (
            fake_00200b50,
            s05,
            OVERRIDE_00200B50,
            f_00200b50__generated,
            0x0020_0b50
        ),
        (
            fake_00200d00,
            s05,
            OVERRIDE_00200D00,
            f_00200d00__generated,
            0x0020_0d00
        ),
        (
            fake_00200de8,
            s05,
            OVERRIDE_00200DE8,
            f_00200de8__generated,
            0x0020_0de8
        ),
        (
            fake_00201720,
            s05,
            OVERRIDE_00201720,
            f_00201720__generated,
            0x0020_1720
        ),
        (
            fake_00201750,
            s05,
            OVERRIDE_00201750,
            f_00201750__generated,
            0x0020_1750
        ),
        (
            fake_00201868,
            s05,
            OVERRIDE_00201868,
            f_00201868__generated,
            0x0020_1868
        ),
        (
            fake_00202ad8,
            s05,
            OVERRIDE_00202AD8,
            f_00202ad8__generated,
            0x0020_2ad8
        ),
        (
            fake_002030a0,
            s05,
            OVERRIDE_002030A0,
            f_002030a0__generated,
            0x0020_30a0
        ),
        (
            fake_00203990,
            s05,
            OVERRIDE_00203990,
            f_00203990__generated,
            0x0020_3990
        ),
        (
            fake_00203a58,
            s05,
            OVERRIDE_00203A58,
            f_00203a58__generated,
            0x0020_3a58
        ),
        (
            fake_00203cb8,
            s05,
            OVERRIDE_00203CB8,
            f_00203cb8__generated,
            0x0020_3cb8
        ),
        (
            fake_00203d40,
            s05,
            OVERRIDE_00203D40,
            f_00203d40__generated,
            0x0020_3d40
        ),
        (
            fake_00204ff0,
            s05,
            OVERRIDE_00204FF0,
            f_00204ff0__generated,
            0x0020_4ff0
        ),
        (
            fake_00205098,
            s05,
            OVERRIDE_00205098,
            f_00205098__generated,
            0x0020_5098
        ),
        (
            fake_00206690,
            s05,
            OVERRIDE_00206690,
            f_00206690__generated,
            0x0020_6690
        ),
        (
            fake_00207430,
            s05,
            OVERRIDE_00207430,
            f_00207430__generated,
            0x0020_7430
        ),
        (
            fake_002083d8,
            s05,
            OVERRIDE_002083D8,
            f_002083d8__generated,
            0x0020_83d8
        ),
        (
            fake_00208438,
            s05,
            OVERRIDE_00208438,
            f_00208438__generated,
            0x0020_8438
        ),
        (
            fake_0020a1a8,
            s05,
            OVERRIDE_0020A1A8,
            f_0020a1a8__generated,
            0x0020_a1a8
        ),
        (
            fake_0020d110,
            s05,
            OVERRIDE_0020D110,
            f_0020d110__generated,
            0x0020_d110
        ),
        (
            fake_0020d190,
            s05,
            OVERRIDE_0020D190,
            f_0020d190__generated,
            0x0020_d190
        ),
        (
            fake_00230488,
            s06,
            OVERRIDE_00230488,
            f_00230488__generated,
            0x0023_0488
        ),
        (
            fake_00231250,
            s06,
            OVERRIDE_00231250,
            f_00231250__generated,
            0x0023_1250
        ),
        (
            fake_00238160,
            s06,
            OVERRIDE_00238160,
            f_00238160__generated,
            0x0023_8160
        ),
        (
            fake_0028b180,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            0x0028_b180
        ),
        (
            fake_0028f520,
            s07,
            OVERRIDE_0028F520,
            f_0028f520__generated,
            0x0028_f520
        ),
        (
            fake_0028f558,
            s07,
            OVERRIDE_0028F558,
            f_0028f558__generated,
            0x0028_f558
        ),
        (
            fake_0028f5b8,
            s07,
            OVERRIDE_0028F5B8,
            f_0028f5b8__generated,
            0x0028_f5b8
        ),
        (
            fake_0028f678,
            s07,
            OVERRIDE_0028F678,
            f_0028f678__generated,
            0x0028_f678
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
            fake_002c27c0,
            s08,
            OVERRIDE_002C27C0,
            f_002c27c0__generated,
            0x002c_27c0
        ),
        (
            fake_00317670,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_0039b960,
            s13,
            OVERRIDE_0039B960,
            f_0039b960__generated,
            0x0039_b960
        ),
        (
            fake_0039d860,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            0x0039_d860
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
            fake_003e6448,
            s14,
            OVERRIDE_003E6448,
            f_003e6448__generated,
            0x003e_6448
        ),
        (
            fake_004165a8,
            s15,
            OVERRIDE_004165A8,
            f_004165a8__generated,
            0x0041_65a8
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
        (
            fake_virtual,
            s05,
            OVERRIDE_0020A4E0,
            f_0020a4e0__generated,
            VIRT
        ),
    );

    /// What a callee may change behind the caller's back (reads hoisted over a call must see it):
    /// the template's state/screen pointers, the info flag, the texture flag and the map statics.
    /// Only from seed 32 on, so the early seeds keep the plain flow.
    fn mutate(c: &mut Cpu, h: u64, seed: u32) {
        if seed < 32 {
            return;
        }
        let on = h & 0x100 != 0;
        match (h >> 56) % 9 {
            0 => c
                .bus
                .write32(THIS + map::UI_STATE, if on { UISTATE2 } else { UISTATE }),
            1 => c
                .bus
                .write32(THIS + map::SCREEN, if on { SCREEN2 } else { SCREEN }),
            2 => c.bus.write32(THIS + map::SHOW_INFO, (h >> 12) as u32 & 1),
            3 => c
                .bus
                .write32(gp_word(GP_MAP_STATE), [0u32, 1, 2][(h >> 20) as usize % 3]),
            4 => c.bus.write32(THIS + map::TEXTURE_SET, (h >> 13) as u32 & 1),
            5 => c.bus.write32(
                gp_word(GP_MAP_STYLE),
                [0u32, 1, 2, 3, 4][(h >> 22) as usize % 5],
            ),
            6 => c
                .bus
                .write32(THIS + map::MAP_ICON, if on { ICON } else { 0 }),
            _ => {}
        }
    }

    /// The answer of the callee at `target` (a class per callee; a part may answer first through
    /// its own `answer` hook).
    fn answer(c: &mut Cpu, target: u32, h: u64, n: u32, seed: u32, regs: &[u64; 8]) -> u64 {
        if let Some(v) = small_t::answer(c, target, h, n, seed, regs) {
            return v;
        }
        if let Some(v) = peaktexts_t::answer(c, target, h, n, seed, regs) {
            return v;
        }
        if let Some(v) = widgetaction_t::answer(c, target, h, n, seed, regs) {
            return v;
        }
        if let Some(v) = peaklist_t::answer(c, target, h, n, seed, regs) {
            return v;
        }
        if let Some(v) = peakgoals_t::answer(c, target, h, n, seed, regs) {
            return v;
        }
        if let Some(v) = eventpaths_t::answer(c, target, h, n, seed, regs) {
            return v;
        }
        if let Some(v) = eventlist_t::answer(c, target, h, n, seed, regs) {
            return v;
        }
        if let Some(v) = mode_t::answer(c, target, h, n, seed, regs) {
            return v;
        }
        let [a0, a1, a2, a3, t0, t1, t2, t3] = *regs;
        let canned = c.bus.read64(ANSWERS + 8 * (n % 64));
        let counts: [u64; 10] = [0, 1, 2, 3, 4, 5, 8, 12, 0x1_0000_0003, u64::MAX];
        match target {
            STR_HASH => sx(crate::ui_boundaries::str_hash(c, a0 as u32)),
            FIND_OBJECT => {
                let mask = c.bus.read32(NULL_MASK);
                let hash = a1 as u32;
                let listed = c.bus.read32(NULLS);
                let in_list = (0..listed.min(16)).any(|k| c.bus.read32(NULLS + 4 + 4 * k) == hash);
                if in_list {
                    NULLS_MET.with_borrow_mut(|met| met.insert(hash));
                }
                if in_list || (mask != 0 && (hash >> 5) & mask == 0) {
                    0
                } else {
                    sx(widget((hash >> 3) ^ seed))
                }
            }
            SPRINTF => {
                let length = format_c(c, a0 as u32, a1 as u32, &[a2, a3, t0, t1, t2, t3]);
                length as u64
            }
            STRCMP => {
                let (x, y) = (read_cstr(c, a0 as u32), read_cstr(c, a1 as u32));
                let order = match x.cmp(&y) {
                    std::cmp::Ordering::Less => -1i32,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                };
                sx(order as u32)
            }
            GET_LIBRARY => sx(LIBRARY),
            GET_INTERFACE => sx(IFACES + 0x40 * (a1 as u32 & 0xf)),
            0x0014_4bc0 => sx(RECORD),
            0x0014_4c60 | 0x0019_8af0 | 0x0020_a1a8 => sx(NAMES + 0x20 * (h as u32 % 8)),
            0x001f_d190 => sx(WIDE_NAMES + 0x40 * (h as u32 % 8)),
            0x0028_b180 => sx(AUDIO),
            0x0014_a080 => pick(h, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, u64::MAX]),
            0x0015_8910 => pick(h, &[u64::MAX, 0, 1, 2, 3, 4, 1, u64::MAX, 0xffff_ffff, 5]),
            0x0014_5d38 | 0x0014_5f90 | 0x0014_6008 | 0x0014_64d0 | 0x0014_6a70 | 0x0014_7488 => {
                pick(h, &[0, 1, 2, 3, 0x1_0000_0000, u64::MAX, 1])
            }
            0x0015_09f8 => pick(
                h,
                &[
                    0,
                    100,
                    5000,
                    0x7fff_ffff,
                    0x8000_0000,
                    0xffff_ffff_ffff_fff0,
                ],
            ),
            0x0015_3350 | 0x0015_3390 | 0x0015_3520 | 0x0015_35c0 | 0x0015_42a0 | 0x0015_42e0
            | 0x0015_4368 | 0x0015_43e0 | 0x0015_50e8 | 0x0015_52b0 | 0x0015_7bf0 | 0x0015_8870
            | 0x0015_8890 | 0x0015_88b0 => pick(h, &counts),
            0x001a_39c0 => pick(h, &[0, 1, 2, 3, 3, 3, 4, u64::MAX]),
            0x001a_3bf0 => pick(h, &[0, 1, 2, 3]),
            0x002c_2508 | 0x002c_2540 | 0x002c_26d0 | 0x002c_27c0 | 0x003e_6448 => a0,
            VIRT => pick(
                h,
                &[
                    0,
                    1,
                    sx(WIDE_NAMES),
                    sx(WIDE_NAMES + 0x40),
                    2,
                    0,
                    0x1_0000_0000,
                    sx(NAMES),
                ],
            ),
            t if t >= 0x0020_0000 && t < 0x0020_a000 => {
                pick(h, &[0, 1, 0, 1, 2, 0x1_0000_0000, u64::MAX])
            }
            _ => canned,
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNT);
        assert!(n < MAX_CALLS, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        let regs = [A0, A1, A2, A3, T0, T1, T2, T3].map(|r| c.g[r][0]);
        let seed = c.bus.read32(SEED);
        fakes::fake_call(c, target);
        let h = fakes::mix((seed as u64) << 40 ^ (n as u64) << 20 ^ target as u64);
        let value = answer(c, target, h, n, seed, &regs);
        if n % 3 == 1 {
            mutate(c, h, seed);
        }
        // A real callee leaves no argument lane defined: zero them on both sides.
        for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
        c.g[V0][0] = value;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// The machine every fixture starts from: the template and the objects around it filled
    /// randomly, then given the structure the functions walk (pointers, vtables, the statics).
    fn world(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut rng = fakes::machine(c, seed, 0x4e31_3703_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        if matches!(entry, 0x0020_7430 | 0x0020_5098 | 0x0020_3d40) {
            for (at, text) in [
                (0x004a_2138, "%d"),
                (0x004a_2398, "%d/%d"),
                (0x004a_23c0, "[%s]"),
                (0x004a_2550, "%s %s"),
            ] {
                difftest::put_c_str(c, at, text);
            }
            for (i, at) in [
                0x0047_15d0,
                0x0047_15e8,
                0x0047_15f8,
                0x0047_1608,
                0x0047_1628,
                0x0047_06d8,
                0x0047_0ee0,
                0x0047_0ef0,
                0x0047_0f00,
                0x0047_1040,
                0x0047_1058,
                0x0047_1068,
                0x0047_1078,
                0x0047_10f0,
                0x0047_0b20,
                0x0047_0b38,
                0x004a_2658,
                0x004a_2660,
                0x004a_2668,
                0x004a_2670,
                0x004a_2678,
                0x004a_2680,
                0x004a_2688,
                0x004a_2690,
            ]
            .into_iter()
            .enumerate()
            {
                difftest::put_c_str(c, at, &format!("w{i}%d"));
            }
        }
        // The names `Update` and `UpdateModePanels` print into their 32-byte frame buffers (on
        // hash words the text runs past them, over the old frame's saved `ra`), and the list
        // name the null-name masks of `mode_t` look up.
        match entry {
            0x0020_2828 => difftest::put_c_str(c, 0x0047_07b0, "P%dyou are here"),
            0x0020_2ad8 => {
                for (at, text) in [
                    (0x0047_0870, "peak%dindicators"),
                    (0x0047_06d8, "SPG_Peak%dGoals"),
                    (0x0047_0600, "SP_PeakList"),
                ] {
                    difftest::put_c_str(c, at, text);
                }
            }
            _ => {}
        }
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(
            UNWIND_AT,
            match seed {
                0..16 => u32::MAX,
                16..240 => seed % 12,
                _ => fakes::late_stop(seed),
            },
        );
        c.bus
            .write32(NULL_MASK, [0u32, 0, 3, 0, 1, 0, 7, 0][seed as usize % 8]);
        // Stack words the old body reads but never writes differ between the two frames.
        for offset in (0..0x4000u32).step_by(4) {
            c.bus.write32(difftest::SP - 0x4000 + offset, 0);
        }
        for (base, bytes) in [
            (THIS, 0x400),
            (SCREEN, 0x100),
            (SCREEN2, 0x100),
            (UISTATE, 0x100),
            (UISTATE2, 0x100),
            (APP, 0x200),
            (LIBRARY, 0x100),
            (LOCALE, 0x100),
            (ICON, 0x100),
            (RECORD, 0x100),
            (AUDIO, 0x100),
            (MANAGER, 0x1000),
            (EXTRA, 0x2000),
        ] {
            fill_random(c, &mut rng, base, bytes);
        }
        for k in 0..16u32 {
            fill_random(c, &mut rng, widget(k), 0x100);
            c.bus.write32(widget(k) + 8, WIDGET_VT);
            c.bus.write8(
                widget(k) + 0x95,
                [0u8, 1, 2, 3, 4, 5, 6, 7][digit(seed, 100 + k, 8)],
            );
            c.bus.write32(widget(k) + 0xa0, SEL + 0x40 * (k % 4));
        }
        for k in 0..4u32 {
            c.bus.write32(
                SEL + 0x40 * k + 0x18,
                [0u32, 1, 2, 3, 4][digit(seed, 120 + k, 5)],
            );
        }
        c.bus.write32(ICON + 8, WIDGET_VT);
        fill_table(c, WIDGET_VT, seed);
        fill_table(c, LOCALE_VT, seed + 1);
        c.bus.write32(LOCALE + 4, LOCALE_VT);
        c.bus.write32(LOCALE + 8, LOCALE_VT);
        c.bus.write32(APP + 0x11c, MANAGER);
        c.bus.write32(APP + 0x8c, LOCALE);
        c.bus.write32(gp_word(GP_APP), APP);
        c.bus
            .write32(RECORD + 0x54, [0u32, 1, 2, 3][digit(seed, 130, 4)]);
        for k in 0..8u32 {
            let text = format!("Name{k}x");
            for (i, byte) in text.bytes().enumerate() {
                c.bus.write8(NAMES + 0x20 * k + i as u32, byte);
            }
            c.bus.write8(NAMES + 0x20 * k + text.len() as u32, 0);
            for (i, byte) in text.bytes().enumerate() {
                c.bus
                    .write16(WIDE_NAMES + 0x40 * k + 2 * i as u32, byte as u16);
            }
            c.bus
                .write16(WIDE_NAMES + 0x40 * k + 2 * text.len() as u32, 0);
        }
        for n in 0..64u32 {
            let value: u64 = match rng.next_u32() % 8 {
                0 | 1 => 0,
                2 => 1,
                3 => 2,
                4 => sx(widget(rng.next_u32())),
                5 => u64::MAX,
                6 => 0x1_0000_0000 | rng.next_u32() as u64,
                _ => rng.next_u32() as u64 % 5,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        // The map statics.
        for (offset, value) in [
            (
                GP_MAP_STYLE,
                [0u32, 1, 2, 3, 4, 2, 0, 1][digit(seed, 40, 8)],
            ),
            (GP_MAP_FE_START, [0u32, 1][digit(seed, 41, 2)]),
            (
                GP_MAP_STATE,
                [0u32, 1, 2, 0, 1, 2, 2, 0][digit(seed, 42, 8)],
            ),
            (GP_SELECTED_EVENT, [0u32, 1, 2][digit(seed, 43, 3)]),
            (GP_PEAK, [0u32, 1, 2][digit(seed, 44, 3)]),
        ] {
            c.bus.write32(gp_word(offset), value);
        }
        // The template.
        c.bus.write32(
            THIS + map::SHOW_INFO,
            [0u32, 1, 0, 1, 0x100][digit(seed, 1, 5)],
        );
        for k in 0..3u32 {
            c.bus.write32(
                THIS + map::PEAK_UNLOCKED + 4 * k,
                digit(seed, 2 + k, 2) as u32,
            );
        }
        for k in 0..4u32 {
            c.bus.write32(
                THIS + map::EVENT_UNLOCKED + 4 * k,
                digit(seed, 6 + k, 2) as u32,
            );
        }
        for k in 0..72u32 {
            c.bus.write32(
                THIS + map::LOCATION_UNLOCKED + 4 * k,
                digit(seed, 200 + k, 3) as u32,
            );
            c.bus.write32(
                THIS + map::LOCATION_COMPLETED + 4 * k,
                digit(seed, 300 + k, 3) as u32,
            );
        }
        c.bus.write32(
            THIS + map::POPUP_ACTIVE,
            [0u32, 1, 0, 1, 2][digit(seed, 10, 5)],
        );
        c.bus.write32(
            THIS + map::POPUP_TYPE,
            [0xffff_ffffu32, 0, 1, 2][digit(seed, 11, 4)],
        );
        c.bus.write32(
            THIS + map::PIC_TYPE,
            [0u32, 1, 2, 3, 4, 5][digit(seed, 12, 6)],
        );
        c.bus
            .write32(THIS + map::ASYNC_FILE, [0u32, 1, 2, 3][digit(seed, 13, 4)]);
        c.bus
            .write32(THIS + map::TEXTURE_SET, [0u32, 1, 1, 0][digit(seed, 14, 4)]);
        c.bus.write32(
            THIS + map::PIC_ALPHA,
            [
                0u32,
                0x3dcc_cccd,
                0x3f00_0000,
                0x3f66_6666,
                0x3f80_0000,
                0x3f86_6666,
                0xbf80_0000,
            ][digit(seed, 15, 7)],
        );
        c.bus.write32(
            THIS + map::MAP_ICON,
            [ICON, ICON, 0, ICON][digit(seed, 16, 4)],
        );
        c.bus.write32(THIS + map::SCREEN, SCREEN);
        c.bus.write32(THIS + map::UI_STATE, UISTATE);
        c.bus.write32(
            THIS + map::EXITING,
            [0u32, 0, 1, 0, 0, 2][digit(seed, 17, 6)],
        );
        rng
    }

    thread_local! {
        static NULLS_MET: std::cell::RefCell<std::collections::BTreeSet<u32>> =
            const { std::cell::RefCell::new(std::collections::BTreeSet::new()) };
    }

    /// Names whose lookup answers null (a list at `NULLS`: count, then hashes), so a null-checked
    /// widget is reached while the unchecked ones stay non-null (`NULL_MASK` 0). `mask` bit `i`
    /// selects `names[i]`.
    /// `NULLS_MET` keeps the hashes of those that were looked up.
    fn set_null_names(c: &mut Cpu, names: &[&str], mask: u32) {
        let mut count = 0;
        for (i, name) in names.iter().enumerate() {
            if mask >> i & 1 != 0 {
                let mut bytes = name.as_bytes().to_vec();
                bytes.push(0);
                let hash = crate::ui_boundaries::str_hash_bytes(&bytes);
                c.bus.write32(NULLS + 4 + 4 * count, hash);
                count += 1;
            }
        }
        c.bus.write32(NULLS, count);
    }

    /// The goal tables (race 12 entries, freestyle 15, freeride 24; `0x6c` bytes each): rewrite the
    /// words the functions branch on (track `0x17`, the single-event disable flag, the
    /// use-location-as-label flag, the event kind and an empty label) per seed, so every arm of
    /// the label/kind ladders is reached whatever the real table holds.
    fn perturb_tables(c: &mut Cpu, seed: u32) {
        for (base, count) in [
            (0x0047_81d0u32, 12u32),
            (0x0047_86e0, 15),
            (0x0047_8d38, 24),
        ] {
            for i in 0..count {
                let entry = base + 0x6c * i;
                let k = seed.wrapping_mul(64).wrapping_add(i);
                if digit(k, 1, 6) == 0 {
                    c.bus.write32(entry + loc::LOCATION, 0x17);
                }
                c.bus.write32(
                    entry + loc::DISABLE_IN_SINGLE,
                    [0u32, 1, 0, 0x100][digit(k, 2, 4)],
                );
                c.bus.write32(
                    entry + loc::USE_LOCATION_AS_LABEL,
                    [0u32, 0, 1, 1, 0x100][digit(k, 3, 5)],
                );
                if digit(k, 4, 3) == 0 {
                    c.bus.write32(
                        entry + loc::GAME_EVENT,
                        [4u32, 5, 6, 7, 8, 9, 10, 11, 0, 1, 2, 3][digit(k, 5, 12)],
                    );
                }
                let label = if digit(k, 6, 3) == 0 { "" } else { "Label" };
                difftest::put_c_str(c, entry + loc::LABEL_NAME, label);
            }
        }
    }

    /// The standard registers: `this` in a0 (sometimes with noncanonical upper words) and the
    /// other argument lanes random.
    fn args(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = random;
        c.g[A2][0] = random.rotate_left(17);
        c.g[A3][0] = random.rotate_left(33);
        c.g[T0][0] = random.rotate_left(5);
        c.g[T1][0] = random.rotate_left(9);
        c.g[T2][0] = random.rotate_left(21);
        c.g[T3][0] = random.rotate_left(29);
    }

    /// The map statics a fixture may override (`seed` picks).
    fn set_gp(c: &mut Cpu, offset: i32, value: u32) {
        c.bus.write32(gp_word(offset), value);
    }

    /// The test's `map`: every call is compared as it is.
    fn keep(_c: &mut Cpu, _call: &[u64; 7]) -> fakes::Map {
        fakes::Map::Keep
    }

    /// `v0` as the oracle journals it: a pointer into the stack window (a callee's answer that
    /// is a lent scratch buffer: the old frame and the typed scratch sit at different depths)
    /// is a marker, not the raw address.
    fn result_word(value: u64) -> u64 {
        let address = value as u32;
        if (difftest::SP - 0x4000..difftest::SP).contains(&address) {
            0x57ac_0000_0000_0000 | (value & 0xffff_ffff_0000_0000)
        } else {
            value
        }
    }

    /// `boundary_test!(name, entry, old, new, seeds, setup)`: `setup(c, seed, entry)` builds the
    /// fixture (call `world` and `args` first). `v0` is stored for the oracle (`RESULT`).
    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $setup:path $(, after $after:path)?) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, result_word(c.g[V0][0]));
                }
                fakes::boundary_mapped(
                    new,
                    $seeds,
                    &|c, seed| $setup(c, seed, $entry),
                    keep,
                    &[],
                );
                $($after();)?
            }
        };
    }

    /// A fixture with the plain `world` and the standard registers.
    fn plain(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = world(c, seed, entry);
        args(c, seed, &mut rng);
    }

    // -------------------------------------------------------------------------------------------
    // The small functions (`small::*`): the plain `world` fixture, with the arguments and the
    // few extra words each entry needs. Branches reached (the seed picks them through `digit`):
    //  * Init: styles 0..4 (PDA open for 1, 3 and 4; the style-0 front-end start with and without
    //    the map-state clear; style < 2 hides femaptab/maptab and pdaart or the four PDA names;
    //    style >= 2 the feart/title pair), a null and a non-null map icon, style 4's extra hides.
    //  * OnWidgetCreated: hash equal / different, style < 2 / >= 2, segment byte 0..3.
    //  * TransitionIn: `on` 0 / nonzero / noncanonical. OnActivate, Shutdown (style 1/3/4 or not).
    //  * IsEventCompleted: track 0x17 and others, kinds 4, 5 and 0..11 with peaks 0..2 and odd
    //    words, medals -1 / small / noncanonical, aligned and 4-aligned records.
    //  * IsEventUnlocked: style < 2, kinds 4, 5, 6..11 and outside, peaks.
    //  * ResetFlags, HideMapPic (icon null / not), OnWidgetNotify (6, 9, 8, others, a noncanonical
    //    word), HandleInput, PostInput (isUp / isDown / neither, states 0/1/2/other).
    //  * Update: texture flag 0/1, alpha below/at/above 1.0, state 0 / other, exiting 0 / nonzero,
    //    the three "you are here" markers (segment match, show-info, style), file state 3 and not,
    //    icon null and not.
    //  * LoadMapImage: states 0, 1, 2, 3, negative; picture type equal / different.
    //  * SetMapTabMode (show 0 / 1 / other), UpdateConfirmPopup (popup flag, state 0 / other,
    //    popup type 1 / other, null and non-null widgets), the two colour setters (null widget,
    //    `on` 0 / nonzero).
    mod small_t {
        use super::*;

        pub(super) fn answer(
            _c: &mut Cpu,
            _target: u32,
            _h: u64,
            _n: u32,
            _seed: u32,
            _regs: &[u64; 8],
        ) -> Option<u64> {
            None
        }

        /// A goal record at `EXTRA + 0x100 * k + align` (align 0 or 4): random words, then the
        /// track and the event kind.
        fn goal_record(
            c: &mut Cpu,
            rng: &mut Rng,
            k: u32,
            align: u32,
            track: u32,
            kind: u32,
        ) -> u32 {
            let record = EXTRA + 0x100 * (k % 8) + align;
            fill_random(c, rng, record, 0x6c);
            c.bus.write32(record + loc::LOCATION, track);
            c.bus.write32(record + loc::GAME_EVENT, kind);
            record
        }

        fn setup_init(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            c.g[A1][0] = wide(SCREEN, seed);
            c.g[A2][0] = wide(UISTATE, seed + 1);
        }

        fn setup_widget_created(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            let target = widget(digit(seed, 60, 16) as u32);
            let hash = if digit(seed, 61, 3) != 0 {
                crate::ui_boundaries::str_hash(c, 0x0047_0600)
            } else {
                rng.next_u32()
            };
            c.bus.write32(target + 0x38, hash);
            c.g[A1][0] = wide(target, seed);
        }

        fn setup_transition_in(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            c.g[A1][0] = [0u64, 1, 2, u64::MAX, 0x1_0000_0000, 1, 0][digit(seed, 62, 7)];
        }

        fn setup_completed(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            let track = [0x17u32, 0, 3, 7, 0x17, 12, 21, 5][digit(seed, 63, 8)];
            let kind = [4u32, 5, 0, 1, 2, 3, 6, 7, 8, 9, 10, 11, 4, 5][digit(seed, 64, 14)];
            let record = goal_record(c, &mut rng, seed, 4 * (seed % 2), track, kind);
            c.g[A1][0] = record as u64;
            c.g[A2][0] = [0u64, 1, 2, 0, 1, 2, 3, 0x1_0000_0001, u64::MAX][digit(seed, 65, 9)];
        }

        fn setup_unlocked(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            c.g[A1][0] = [
                4u64,
                5,
                6,
                7,
                8,
                9,
                10,
                11,
                0,
                1,
                12,
                0x1_0000_0004,
                u64::MAX,
                3,
            ][digit(seed, 66, 14)];
            c.g[A2][0] = [0u64, 1, 2, 0, 1, 2, 3, 0x1_0000_0002][digit(seed, 67, 8)];
        }

        fn setup_peak_locks(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            // cBENewRaceInterface_newRace.cGamePath (0x535bc8 + 0x49): 2 is multiplayer.
            c.bus
                .write8(0x0053_5bc8 + 0x49, [2u8, 0, 1, 2, 3, 2][digit(seed, 68, 6)]);
        }

        fn setup_notify(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            c.g[A2][0] = [6u64, 9, 8, 0, 1, 0x101, 0x1_0000_0006, 7, u64::MAX][digit(seed, 69, 9)];
        }

        fn setup_post_input(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            set_gp(
                c,
                GP_MAP_STATE,
                [0u32, 1, 2, 3, 0xffff_ffff, 0, 1, 2][digit(seed, 70, 8)],
            );
            c.g[A1][0] = wide(widget(digit(seed, 71, 16) as u32), seed);
        }

        fn setup_load_map_image(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            set_gp(
                c,
                GP_MAP_STATE,
                [0u32, 1, 2, 3, 0xffff_ffff, 0, 1, 2, 5][digit(seed, 72, 9)],
            );
            // The picture type: the one the state wants (1 for the peak list, peak + 2) or not.
            let wanted = if digit(seed, 73, 2) == 0 {
                1
            } else {
                2 + digit(seed, 44, 3) as u32
            };
            if digit(seed, 74, 2) == 0 {
                c.bus.write32(THIS + map::PIC_TYPE, wanted);
            }
        }

        fn setup_tab_mode(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            c.g[A1][0] = [0u64, 1, 2, u64::MAX, 0x1_0000_0000, 1][digit(seed, 75, 6)];
        }

        fn setup_color(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            let target = widget(digit(seed, 76, 16) as u32);
            c.g[A1][0] = [wide(target, seed), 0, wide(target, seed + 1), 0][digit(seed, 77, 4)];
            c.g[A2][0] = [0u64, 1, 2, 0x1_0000_0000, 1][digit(seed, 78, 5)];
        }

        boundary_test!(
            init_boundary,
            0x0020_0700,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::init_a,
            96,
            setup_init
        );
        boundary_test!(
            on_widget_created_boundary,
            0x0020_09d0,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::on_widget_created_a,
            64,
            setup_widget_created
        );
        boundary_test!(
            transition_in_boundary,
            0x0020_0a70,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::transition_in_a,
            64,
            setup_transition_in
        );
        boundary_test!(
            on_activate_boundary,
            0x0020_0ac0,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::on_activate_a,
            48,
            plain
        );
        boundary_test!(
            shutdown_boundary,
            0x0020_0af0,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::shutdown_a,
            64,
            plain
        );
        boundary_test!(
            is_event_completed_boundary,
            0x0020_0b50,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::is_event_completed_a,
            160,
            setup_completed
        );
        boundary_test!(
            is_event_unlocked_boundary,
            0x0020_0d00,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::is_event_unlocked_a,
            96,
            setup_unlocked
        );
        boundary_test!(
            reset_flags_boundary,
            0x0020_1720,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::reset_flags_a,
            32,
            plain
        );
        boundary_test!(
            init_peak_locks_boundary,
            0x0020_1750,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::init_peak_locks_a,
            96,
            setup_peak_locks
        );
        boundary_test!(
            hide_map_pic_boundary,
            0x0020_1868,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::hide_map_pic_a,
            48,
            plain
        );
        boundary_test!(
            on_widget_notify_boundary,
            0x0020_2738,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::on_widget_notify_a,
            32,
            setup_notify
        );
        boundary_test!(
            handle_input_boundary,
            0x0020_2768,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::handle_input_a,
            8,
            plain
        );
        boundary_test!(
            post_input_boundary,
            0x0020_2770,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::post_input_a,
            128,
            setup_post_input
        );
        boundary_test!(
            update_boundary,
            0x0020_2828,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::update_a,
            160,
            plain
        );
        boundary_test!(
            load_map_image_boundary,
            0x0020_3990,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::load_map_image_a,
            96,
            setup_load_map_image
        );
        boundary_test!(
            update_confirm_popup_boundary,
            0x0020_3a58,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::update_confirm_popup_a,
            96,
            plain
        );
        boundary_test!(
            set_map_tab_mode_boundary,
            0x0020_3cb8,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::set_map_tab_mode_a,
            48,
            setup_tab_mode
        );
        boundary_test!(
            set_highlight_color_boundary,
            0x0020_83d8,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::set_highlight_color_a,
            48,
            setup_color
        );
        boundary_test!(
            set_unlocked_color_boundary,
            0x0020_8438,
            ssx3_game_base::difftest::fakes::deleted_body,
            small::set_unlocked_color_a,
            48,
            setup_color
        );
    }

    // `EventSelect_SetupPeakTexts` (0x00200de8). The seed picks the style (0..4 from the
    // world), which of the six null-checked widgets (Peak3/2/1, Mountain, ConfirmMenu_Yes/No)
    // answer null, and the goal table words (`perturb_tables`: track 0x17, disable flag,
    // use-location-as-label, rival-time/-points and other event kinds, empty labels, in the race,
    // freestyle and freeride tables whose entries alternate 8- and 4-aligned). The goal-row and
    // location widgets are not null-checked by the old body: they never answer null.
    // Branches reached: each of the six checked widgets null and non-null; style < 2 and >= 2
    // (hide/static pair on the freeride and earnings rows, the single-event disable branch with
    // and without the widget); track 0x17 with a non-null widget; use-location label (== 1 and
    // other values); empty and non-empty label text; game event 4 (formatted name) and others
    // (event name text); the three modes (race/freestyle record completion, freeride none).
    mod peaktexts_t {
        use super::*;

        pub(super) fn answer(
            _c: &mut Cpu,
            _target: u32,
            _h: u64,
            _n: u32,
            _seed: u32,
            _regs: &[u64; 8],
        ) -> Option<u64> {
            None
        }

        fn setup(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            perturb_tables(c, seed);
            for (at, text) in [
                (0x0047_0610, "Mountain"),
                (0x0047_0678, "Peak%dRaceLoc%d"),
                (0x0047_0688, "Peak%dFreestyleLoc%d"),
                (0x0047_06a0, "Peak%dFreerideLoc%d"),
                (0x0047_06b8, "ConfirmMenu_Yes"),
                (0x0047_06c8, "ConfirmMenu_No"),
                (0x004a_2560, ""),
                (0x004a_25e0, "Peak3"),
                (0x004a_25e8, "Peak2"),
                (0x004a_25f0, "Peak1"),
            ] {
                difftest::put_c_str(c, at, text);
            }
            c.bus.write32(NULL_MASK, 0);
            let mask = if seed % 3 == 0 {
                0
            } else {
                (fakes::mix(seed as u64) >> 9) as u32 & 0x1ff
            };
            // And one location of each table (its label is not null-checked: the words go to 0).
            let j = seed / 3 % 4;
            let locations = [
                format!("Peak1RaceLoc{j}"),
                format!("Peak2FreestyleLoc{j}"),
                format!("Peak3FreerideLoc{j}"),
            ];
            set_null_names(
                c,
                &[
                    "Peak3",
                    "Peak2",
                    "Peak1",
                    "Mountain",
                    "ConfirmMenu_Yes",
                    "ConfirmMenu_No",
                    &locations[0],
                    &locations[1],
                    &locations[2],
                ],
                mask,
            );
        }

        const SEEDS: u32 = 1920;

        /// Six widgets and four locations of each table answered null.
        fn every_name_met() {
            if difftest::seed_count(SEEDS) == SEEDS {
                NULLS_MET.with_borrow(|met| assert_eq!(met.len(), 6 + 3 * 4));
            }
        }

        boundary_test!(
            setup_peak_texts_boundary,
            0x0020_0de8,
            ssx3_game_base::difftest::fakes::deleted_body,
            peaktexts::setup_peak_texts_a,
            SEEDS,
            setup,
            after every_name_met
        );
    }

    // `EventSelect_OnWidgetAction` (0x002018a8), a dispatcher-shaped twin: `world` sets
    // `c.pc = entry` and loads the image (the jump table at 0x470780, the goal tables). The seed
    // picks the action (1 highlight, 2 unhighlight, 5 accept, 6 back, 7 tab switch, 3 / 4 / 0 / 8
    // and a noncanonical 5 or 1 for the return-0 arms), the widget (null on some seeds; its
    // index word at +0x18: 0, 1, 2, 3, 5, -1), mMapState (0, 1, 2, 3, -1), the style (0..4), the
    // popup flag and type, mPeak / mSelectedEvent, the template's unlock words (world), the
    // multiplayer game path, the module state (+0x214 == 0xe or not), the pause depth, the
    // location record GetEventRecord writes (track, kind, event), the selected location's mode
    // (+0x264: 5, 6 and others) and which of "pghl" / "ehl" / "SP_PeakList" / "SPG_Peak%dGoals"
    // answer null.
    // Branches reached: every jump-table arm; popup active x idx 0 / other for actions 1, 5, 6;
    // states 0/1/2/other for actions 1, 2, 5, 6, 7; accept in state 0 with idx 0/1/2/>=3/negative
    // (refuse, profile-flag clear 0 / nonzero, style < 2 / >= 2 lock popup copy, open peak);
    // state 1 (locked refuse / open events); state 2 (start race with style 0 / 1 / other, the
    // popup arm, confirm location with the mode 5..6 queue or the default 4/0xc queue, the
    // module-state 0xe and RequestState paths, the pause-stack pop for style 2); back with
    // style 3/4/other and states 0/1/2; tab switch with the list kind 3 / other and the
    // lookup null.
    mod widgetaction_t {
        use super::*;

        const SOUND_VT: u32 = EXTRA + 0x100;
        const SOUND: u32 = EXTRA + 0x300;
        const OWNER: u32 = EXTRA + 0x340;
        const RACE_VT: u32 = EXTRA + 0x400;
        const MODULE: u32 = EXTRA + 0x800;
        const MODULE_DATA: u32 = EXTRA + 0x900;

        pub(super) fn answer(
            c: &mut Cpu,
            target: u32,
            h: u64,
            _n: u32,
            _seed: u32,
            regs: &[u64; 8],
        ) -> Option<u64> {
            // EventSelect_GetEventRecord(buffer, peak, index, event): fills a goal record.
            if target == 0x0020_0388 {
                let buffer = regs[0] as u32;
                let tracks = [0u32, 3, 7, 12, 0x17, 21, 5, 9];
                let kinds = [4u32, 5, 6, 7, 8, 9, 10, 11, 0, 1, 2, 3];
                c.bus.write32(buffer, tracks[(h >> 8) as usize % 8]);
                c.bus.write32(buffer + 4, 0);
                c.bus.write32(buffer + 8, kinds[(h >> 24) as usize % 12]);
                return Some(regs[0]);
            }
            None
        }

        fn setup(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            c.bus.write32(NULL_MASK, 0);
            let mask = if seed % 4 == 0 {
                0
            } else {
                (fakes::mix(seed as u64 ^ 0x99) >> 5) as u32 & 0x3f
            };
            set_null_names(
                c,
                &[
                    "pghl",
                    "ehl",
                    "SP_PeakList",
                    "SPG_Peak1Goals",
                    "SPG_Peak2Goals",
                    "SPG_Peak3Goals",
                ],
                mask,
            );
            // The menu sound object: the UI state's owner's sound, or the static one at gp+0x2968.
            fill_table(c, SOUND_VT, seed + 7);
            c.bus.write32(SOUND, SOUND_VT);
            c.bus.write32(gp_word(0x2968), SOUND_VT);
            c.bus.write32(UISTATE + 0x10, OWNER);
            c.bus.write32(UISTATE2 + 0x10, OWNER);
            c.bus.write32(
                OWNER + 0x14,
                if digit(seed, 96, 2) == 0 { SOUND } else { 0 },
            );
            // The application: race interface, manager, module with its state and data.
            fill_table(c, RACE_VT, seed + 9);
            for k in 0..16u32 {
                c.bus.write32(IFACES + 0x40 * k + 0xc, RACE_VT);
            }
            c.bus.write32(APP + 0x78, LIBRARY);
            c.bus.write32(APP + 0xc0, MANAGER);
            c.bus.write32(APP + 0x84, MODULE);
            c.bus
                .write32(MODULE + 0x214, [0xeu32, 0, 0xe, 5][digit(seed, 97, 4)]);
            c.bus.write32(MODULE + 0x200, MODULE_DATA);
            set_gp(c, -0x69c, [1u32, 2, 3][digit(seed, 98, 3)]);
            c.bus
                .write8(0x0053_5bc8 + 0x49, [2u8, 0, 1][digit(seed, 99, 3)]);
            c.bus.write8(0x0053_5c10, [0u8, 4, 3][digit(seed, 100, 3)]);
            // The selected location's mode and event words.
            c.bus.write32(
                THIS + map::SELECTED_LOCATION + 4,
                [5u32, 6, 4, 7, 0xc, 0][digit(seed, 101, 6)],
            );
            c.bus.write32(
                THIS + map::SELECTED_LOCATION + 8,
                [0u32, 4, 5, 6, 0xc][digit(seed, 102, 5)],
            );
            set_gp(
                c,
                GP_MAP_STATE,
                [0u32, 1, 2, 0, 1, 2, 0, 1, 2, 3, 0xffff_ffff][digit(seed, 103, 11)],
            );
            set_gp(
                c,
                GP_MAP_STYLE,
                [0u32, 1, 2, 3, 4, 2, 3, 0, 1][digit(seed, 104, 9)],
            );
            // The arguments: this, the widget (its index word at +0x18), the action.
            let target = widget(digit(seed, 105, 16) as u32);
            c.bus.write32(
                target + 0x18,
                [0u32, 1, 2, 0, 1, 2, 3, 5, 0xffff_ffff][digit(seed, 106, 9)],
            );
            c.g[A1][0] = if digit(seed, 107, 12) == 0 {
                0
            } else {
                wide(target, seed)
            };
            c.g[A2][0] = [
                1u64,
                2,
                5,
                5,
                5,
                5,
                6,
                6,
                7,
                3,
                4,
                0,
                8,
                0x1_0000_0005,
                0x1_0000_0001,
                5,
                6,
                7,
                1,
                2,
            ][digit(seed, 108, 20)];
        }

        boundary_test!(
            widget_action_boundary,
            0x0020_18a8,
            ssx3_game_base::difftest::fakes::deleted_body,
            widgetaction::widget_action_a,
            384,
            setup
        );
    }

    // `EventSelect_RefreshPeakList` (0x00203d40). The seed picks the style (0..4), the popup
    // flag, the peak-unlocked flags and state (world), the peak list's selected peak
    // (`SEL + 0x18` of each widget's selection: 0..4: peaks 0..2 and the mountain, with 3 and 4
    // for the mountain panel), a missing selection record (0) on some widgets, whether the list
    // lookup answers null, and the goal tables (`perturb_tables`: the kind sets 4,6,7,8 and
    // 5,9,10,11 that the mountain counts skip). The HelpText/Mountain/... widgets are not
    // null-checked by the old body and never answer null.
    // Branches reached: popup active and inactive; the three trophy-check shows/hides; style < 2
    // (mountain made static, early exit for the per-peak panel) and >= 2; list missing; selection
    // missing; peak 0, 1, 2 (unlocked and locked help texts, style < 2 / >= 2), the mountain
    // panel (peak >= 3); medals -1 / small / noncanonical, mission/collectible counts across the
    // ladders (the generic count pool, including 0), earnings above and below, highlight sums.
    mod peaklist_t {
        use super::*;

        pub(super) fn answer(
            _c: &mut Cpu,
            _target: u32,
            _h: u64,
            _n: u32,
            _seed: u32,
            _regs: &[u64; 8],
        ) -> Option<u64> {
            None
        }

        fn setup(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            perturb_tables(c, seed);
            c.bus.write32(NULL_MASK, 0);
            let mask = if seed % 5 == 0 { 1 } else { 0 };
            set_null_names(c, &["SP_PeakList"], mask);
            for k in 0..16u32 {
                if digit(seed, 500 + k, 7) == 0 {
                    c.bus.write32(widget(k) + 0xa0, 0);
                }
            }
        }

        boundary_test!(
            refresh_peak_list_boundary,
            0x0020_3d40,
            ssx3_game_base::difftest::fakes::deleted_body,
            peaklist::refresh_peak_list_a,
            256,
            setup
        );
    }

    mod peakgoals_t {
        use super::*;

        // `EventSelect_RefreshPeakGoals` (0x00205098) against its generated twin.
        //
        // What the seed picks (mixed radix: group arm x peak x style; 294 seeds = 49 x 6, every
        // pair of (group arm, peak) meets every one of the six styles):
        //   group arm (seed % 7): 0 race, 1 freestyle, 2 freeride, 3 earnings (the menu answers the
        //     group byte at +0x95, through a canonical or a junk-high pointer), 4 a group byte
        //     >= 4 (4, 5, 7, 0x80, 0xff: the old body does nothing after the trophies and
        //     leaves v0 = 3), 5 the menu lookup answers 0 (group 0), 6 a menu pointer whose low
        //     word is 0 but is not zero (whole-register `!= 0`; the byte is read at 0x95).
        //   peak (seed / 7 % 7): 0, 1, 2, 2, 1, 0 and -1 (`mPeak` = 0xffffffff: the Peak3 name,
        //     "SPG_Peak0Goals", count 4, tables read below the real ones).
        //   style (seed / 49 % 6): 2, 3, 4, 0, 1 and 0xffffffff (a negative lw: `< 2` false,
        //     `== 0` false). Styles 0 and 1 stop after the trophy hides (SetTextId result).
        //   mMapState: 0, 1 (ShowEventPaths with the race/fs/freeride format), 1, 2.
        // The 27 table entries (race 12 + freestyle 15 at 0x4781d0 / 0x4786e0) are rewritten per
        // seed: use-location-as-label 0 / 1 / 0x100 / 0x80000000, a label text or none, game event
        // 4 / 5 (rival time / rival points) and others, so every label arm is hit; the entries
        // alternate between 8- and 4-aligned sources (ld/sd versus ldl/ldr copies of the old body).
        //
        // Answers of my own (gated by `PG_FLAG`, so the other parts' tests are untouched): the
        // group menu lookup (null / junk-high / low word zero), interface pointers with junk upper
        // words (the old body keeps missions in s7 whole, the other three through `sw`/`lw`), the
        // character id with junk upper words, trophy-owned flags (0 / 1 / 2 / 0x100000000 / -1),
        // best places including -1, 0xffffffff and 0xffffffff00000000, the mission and collectible
        // counts across the thresholds of four ladders (12-8-5-3, all 3, a 64-bit threshold,
        // mixed with a negative one) with counts such as 0x100000003 and -1, and nine (cost, money)
        // pairs for the earnings group (equal, 32-bit sign flips, 64-bit sign flips).
        //
        // Harness knobs overridden in `setup` (documented in the notes): the unwind index (the
        // harness's seed % 12 would stop every seed >= 16 inside the header; here one seed in
        // five unwinds at a call index in 0..150, the rest never) and the mutation seed word
        // (odd seeds mutate behind the old body's back, even ones do not; `SEED` only feeds the
        // fakes). `NULL_MASK` is 0: the old body derefs the label/current widgets unchecked.
        //
        // Branches reached: header (style <2 hides the empty boxes; ==0 fe back plate, else pda;
        // peak 0 / 1 / other name); group lookup null / non-null / zero-low-word; state ==1 with
        // group 0 / 1 / >=2 and state !=1; trophy early return; the four trophy answers zero and
        // nonzero; race count 4 and 3 (peak 2), every label arm (use-location, label text, rival
        // time, event name), medal -1 and medal, 4 and 3 events, goal alignment both ways;
        // freestyle all five events, label arms with game event 5, medal -1 and medal; freeride
        // both ladders, all five outcomes each, checks shown and hidden, counts 0 / 1 / 2;
        // earnings money < cost, == cost, > cost, 32-bit sign flips; group >= 4. Unwind at call
        // indices 0..150 (all arms, some inside every helper).
        // Not reachable: the dead `count == 0` guard of the race loop and the old body's
        // `s1 < 2 && s1 != 0 && s1 != 1` exit.

        const PG_NAMES: u32 = EXTRA + 0x0800; // "SPG_Peak0Goals" .. "SPG_Peak3Goals" (0x20 each)
        const PG_GROUP: u32 = EXTRA + 0x1000; // the group menu widget (+0x95: group byte)
        const PG_HASHES: u32 = EXTRA + 0x1f00; // their four hashes
        const PG_LADDER: u32 = EXTRA + 0x1f20; // two ladders (missions, collectibles) x four u64
        const PG_EARN: u32 = EXTRA + 0x1f60; // cost, money (u64 each)
        const PG_MODE: u32 = EXTRA + 0x1ff0; // how the group lookup answers
        const PG_SEED: u32 = EXTRA + 0x1ff4; // the real seed (the harness SEED word is changed)
        const PG_FLAG: u32 = EXTRA + 0x1ff8; // PG_MAGIC in this part's machines only
        const PG_MAGIC: u32 = 0x5047_2005;

        const TABLES: u32 = 0x0047_81d0; // race 12 entries, then freestyle 15 entries
        const ENTRY_SIZE: u32 = 0x6c;

        const COUNTS: [u64; 16] = [
            0,
            1,
            2,
            3,
            4,
            5,
            7,
            8,
            9,
            11,
            12,
            13,
            0x1_0000_0003,
            0x1_0000_000d,
            u64::MAX,
            0xffff_ffff,
        ];
        const LADDERS: [[u64; 4]; 4] = [
            [12, 8, 5, 3],
            [3, 3, 3, 3],
            [0x1_0000_000c, 8, 5, 3],
            [20, 0xffff_ffff_ffff_fff0, 1, 0],
        ];
        const EARNINGS: [(u64, u64); 9] = [
            (100, 5000),
            (5000, 100),
            (5000, 5000),
            (0x7fff_ffff, 0x8000_0000),
            (0x8000_0000, 0x7fff_ffff),
            (0x1_0000_0064, 100),
            (100, 0x1_0000_0064),
            (0, u64::MAX),
            (u64::MAX, 0),
        ];

        /// The threshold of tier `tier` (the callee's `a2`) in ladder `kind`.
        fn ladder(c: &mut Cpu, kind: u32, tier: u64) -> u64 {
            c.bus.read64(PG_LADDER + 32 * kind + 8 * (tier as u32 & 3))
        }

        /// Answers specific to `RefreshPeakGoals` (else `None`: the harness answers).
        pub(super) fn answer(
            c: &mut Cpu,
            target: u32,
            h: u64,
            _n: u32,
            _seed: u32,
            regs: &[u64; 8],
        ) -> Option<u64> {
            if c.bus.read32(PG_FLAG) != PG_MAGIC {
                return None;
            }
            let own = c.bus.read32(PG_SEED) as u64;
            let hh = fakes::mix(own << 32 ^ h);
            let pick8 = (hh >> 8) as usize;
            match target {
                FIND_OBJECT => {
                    let hash = regs[1] as u32;
                    let mut known = false;
                    for i in 0..4u32 {
                        if c.bus.read32(PG_HASHES + 4 * i) == hash {
                            known = true;
                        }
                    }
                    if !known {
                        return None;
                    }
                    Some(match c.bus.read32(PG_MODE) {
                        0 => sx(PG_GROUP),
                        1 => 0x1234_5678_0000_0000 | PG_GROUP as u64,
                        2 => 0,
                        _ => 0x1_0000_0000,
                    })
                }
                GET_INTERFACE => {
                    let pointer = IFACES as u64 + 0x40 * (regs[1] & 0xf);
                    Some(match hh % 4 {
                        0 | 1 => pointer,
                        2 => 0x1234_5678_0000_0000 | pointer,
                        _ => 0xffff_ffff_0000_0000 | pointer,
                    })
                }
                0x0014_a080 => {
                    Some([0u64, 1, 2, 3, 7, 0x1_0000_0003, u64::MAX, 0x8000_0001][pick8 % 8])
                }
                0x0015_7bf0 => Some([0u64, 0, 1, 2, 0x1_0000_0000, u64::MAX][pick8 % 6]),
                0x0015_8910 => Some(
                    [
                        u64::MAX,
                        u64::MAX,
                        0,
                        1,
                        2,
                        3,
                        4,
                        0xffff_ffff,
                        5,
                        0xffff_ffff_0000_0000,
                    ][pick8 % 10],
                ),
                0x0015_43e0 | 0x0015_35c0 => Some(COUNTS[pick8 % COUNTS.len()]),
                0x0015_8890 => Some(ladder(c, 0, regs[2])),
                0x0015_8870 => Some(ladder(c, 1, regs[2])),
                0x0015_88b0 => Some(c.bus.read64(PG_EARN)),
                0x0015_09f8 => Some(c.bus.read64(PG_EARN + 8)),
                _ => None,
            }
        }

        fn put_cstr(c: &mut Cpu, address: u32, text: &str) {
            for (i, byte) in text.bytes().enumerate() {
                c.bus.write8(address + i as u32, byte);
            }
            c.bus.write8(address + text.len() as u32, 0);
        }

        /// The goal tables: 27 entries of `tMapLocation`, rewritten for the seed.
        fn fill_tables(c: &mut Cpu, rng: &mut Rng) {
            for entry in 0..27u32 {
                let at = TABLES + ENTRY_SIZE * entry;
                fill_random(c, rng, at, ENTRY_SIZE);
                let location =
                    [0u32, 1, 2, 3, 5, 8, 12, 0xffff_ffff][(rng.next_u32() % 8) as usize];
                let event =
                    [4u32, 5, 4, 5, 0, 1, 2, 3, 6, 7, 0xffff_ffff][(rng.next_u32() % 11) as usize];
                let use_label = [0u32, 0, 0, 1, 0x100, 0x8000_0000][(rng.next_u32() % 6) as usize];
                c.bus.write32(at + loc::LOCATION, location);
                c.bus.write32(at + loc::GAME_MODE, rng.next_u32() % 4);
                c.bus.write32(at + loc::GAME_EVENT, event);
                c.bus
                    .write32(at + loc::DISABLE_IN_SINGLE, rng.next_u32() % 2);
                c.bus.write32(at + loc::USE_LOCATION_AS_LABEL, use_label);
                if rng.next_u32() % 2 == 0 {
                    c.bus.write8(at + loc::LABEL_NAME, 0);
                } else {
                    put_cstr(
                        c,
                        at + loc::LABEL_NAME,
                        &format!("Lbl{entry}_{}", rng.next_u32() % 100),
                    );
                }
            }
        }

        fn setup(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            c.bus.write32(NULL_MASK, 0);

            // The map statics.
            let peak = [0u32, 1, 2, 2, 1, 0, 0xffff_ffff][((seed / 7) % 7) as usize];
            let style = [2u32, 3, 4, 0, 1, 0xffff_ffff][((seed / 49) % 6) as usize];
            let state = [1u32, 0, 1, 2][digit(seed, 7, 4)];
            set_gp(c, GP_PEAK, peak);
            set_gp(c, GP_MAP_STYLE, style);
            set_gp(c, GP_MAP_STATE, state);

            // The group the menu answers and how the lookup answers.
            let (mode, group): (u32, u8) = match seed % 7 {
                case @ 0..=3 => (digit(seed, 14, 2) as u32, case as u8),
                4 => (0, [4u8, 5, 7, 0x80, 0xff][digit(seed, 8, 5)]),
                5 => (2, 3),
                _ => (3, digit(seed, 9, 4) as u8),
            };
            c.bus.write8(PG_GROUP + 0x95, group);
            if mode == 3 {
                c.bus.write8(0x95, group);
            }
            c.bus.write32(PG_MODE, mode);
            for k in 0..4u32 {
                let name = PG_NAMES + 0x20 * k;
                put_cstr(c, name, &format!("SPG_Peak{k}Goals"));
                let hash = crate::ui_boundaries::str_hash(c, name);
                c.bus.write32(PG_HASHES + 4 * k, hash);
            }

            // The goal tables, the ladders and the earnings pair.
            fill_tables(c, &mut rng);
            for kind in 0..2u32 {
                let values = LADDERS[digit(seed, 10 + kind, 4)];
                for (tier, value) in values.iter().enumerate() {
                    c.bus
                        .write64(PG_LADDER + 32 * kind + 8 * tier as u32, *value);
                }
            }
            let (cost, money) = EARNINGS[digit(seed, 13, 9)];
            c.bus.write64(PG_EARN, cost);
            c.bus.write64(PG_EARN + 8, money);

            // This part's gate and the harness knobs: one seed in five unwinds at a call index
            // in 0..150, odd seeds mutate behind the old body's back (the harness SEED word).
            c.bus.write32(PG_SEED, seed);
            c.bus.write32(PG_FLAG, PG_MAGIC);
            let unwind = if seed % 5 == 4 {
                (seed * 7 + 3) % 150
            } else {
                u32::MAX
            };
            c.bus.write32(UNWIND_AT, unwind);
            c.bus.write32(
                SEED,
                if seed % 2 == 1 {
                    32 + seed % 32
                } else {
                    seed % 32
                },
            );
        }

        boundary_test!(
            refresh_peak_goals_boundary,
            0x0020_5098,
            ssx3_game_base::difftest::fakes::deleted_body,
            peakgoals::refresh_peak_goals_a,
            294,
            setup
        );
    }

    mod eventpaths_t {
        use super::*;

        // Boundary tests of `eventpaths` (GetMedalText 0x204ff0, ShowEventPaths 0x206690) against
        // their generated twins. The fixture's control words live at the start of `EXTRA`
        // (guarded by a magic word, so the other parts' tests never see this `answer`).
        //
        // GetMedalText (64 seeds): `a1` cycles through 14 medal values: 0, 1, 2, 3, 4, 5, -1,
        // i64::MIN, 0x1_0000_0001/2/3 and 0xffff_ffff (a low-word compare would call 0x1_0000_0001
        // gold), 0xffff_ffff_0000_0001; the seed picks gold, silver, bronze and the platinum
        // default (a1 < 2 other than 1, and the neither-2-nor-3 side). Every other 14 seeds the
        // StrHash fake rewrites the locale's table pointer (+4), the slot's delta (+0x20) and
        // function word (+0x24) behind the caller's back: the old body reads the table pointer and
        // delta before the hash call and the function after it, the typed body must do the same.
        // Seeds with seed % 5 == 4 unwind at the hash call or at the slot call.
        //
        // ShowEventPaths (176 seeds = 11 blocks of 16):
        //  * blocks 0..8 (the `strcmp` chain): the gate lookup of the name answers 0 and the name
        //    is the string of arm `seed % 16` (arms 0..14 in the compiled order: the six path arms,
        //    the three-way group arms and the three free-ride arms; slot 15 is a name that matches
        //    none of the 15, answering the last `strcmp` as +1 or -1 through six different names);
        //    the name is a copy in `EXTRA` or (every third seed) the image string itself; `a1` has
        //    noncanonical upper words on two of three seeds.
        //  * blocks 8..11 (the gate): even slots find the name's widget (non-null) and run the peak
        //    switch with `mPeak` = 0, 1, 2 (found names equal to one entry of the peak's table, to an
        //    entry of another peak's table, or unrelated), -1 (v0 = 1), 3, 0x8000_0000 (negative:
        //    v0 = 1) and 0x7fff_ffff (v0 = 2); odd slots have no widget for the name and take the
        //    empty name (a copy or the image's `str_empty_e`) through the `strcmp` gate, with the same
        //    peaks.
        //  * the lookups after the gate answer by ordinal from one of eight pattern families (all
        //    found, none found, alternating both ways, the last of six / of five missing, two random
        //    families), so a missing last widget (v0 = 0) and a found one (v0 = the setColour answer)
        //    both occur, and the path arms' last-iteration `names.len() << 2` and the group arms' 0
        //    are compared; the real strcmp makes the inner path-list compares equal where an entry is
        //    on the list (setColour red) and unequal elsewhere.
        //  * odd seeds toggle every widget's table pointer between two tables on each setColour call
        //    (the old body re-reads `lw 8(widget)` after each strcmp: a cached table shows).
        //  * every seed with seed % 4 == 3 unwinds at a call index below 60 (the harness's default
        //    unwinding is replaced: from seed 16 it would stop every run within the first twelve
        //    calls); the seeds from 32 on additionally let the harness mutate the template's screen
        //    and state words behind the body's back (the screen is read after every hash call).
        // Not reachable: none by construction; the mutate hook never changes `mPeak` (the old body
        // loads it once, so a hoist is not observable anyway).

        const EP_MAGIC: u32 = 0x4550_4154;
        const CTL_MAGIC: u32 = EXTRA;
        const CTL_MODE: u32 = EXTRA + 0x04;
        /// Non-zero: the gate lookup (the first FindObject call) finds a widget.
        const CTL_GATE: u32 = EXTRA + 0x08;
        /// Bit `ordinal % 32` set: the FindObject call with that ordinal (the gate has ordinal 0)
        /// answers 0.
        const CTL_PATTERN: u32 = EXTRA + 0x0c;
        const CTL_FINDS: u32 = EXTRA + 0x10;
        /// The name argument (a C string of at most 0x40 bytes).
        const NAME: u32 = EXTRA + 0x100;
        /// A second 0x200-byte table of `{delta, _, VIRT}` slots.
        const TABLE2: u32 = EXTRA + 0x800;
        /// The names the peak tables point at (17 of 0x20 bytes).
        const PEAK_TEXT: u32 = EXTRA + 0x1000;

        const MODE_PATHS: u32 = 1;
        const MODE_TOGGLE: u32 = 2;
        const MODE_MEDAL: u32 = 4;
        const MODE_REWRITE: u32 = 8;

        /// The strings the name is compared with, in the compiled order of the chain.
        const ARM_STRINGS: [u32; 15] = [
            0x0047_14b0,
            0x0047_14c0,
            0x0047_14d0,
            0x0047_14e0,
            0x0047_14f0,
            0x0047_1500,
            0x0047_1510,
            0x0047_1520,
            0x0047_1530,
            0x0047_1548,
            0x0047_1558,
            0x0047_1568,
            0x0047_1580,
            0x0047_1590,
            0x0047_15a0,
        ];
        /// The pointer tables of the three peaks' object names and their lengths.
        const PEAK_TABLES: [u32; 3] = [0x0047_13a8, 0x0047_1420, 0x0047_1488];
        const PEAK_LENGTHS: [u32; 3] = [6, 6, 5];
        /// The pointer tables of the six path lists: address, length, the peak whose objects they
        /// name.
        const PATH_TABLES: [(u32, u32, usize); 6] = [
            (0x0047_14a0, 3, 0),
            (0x004a_26a8, 2, 0),
            (0x004a_26b0, 2, 1),
            (0x004a_26b8, 2, 1),
            (0x004a_26c0, 2, 2),
            (0x004a_26c8, 2, 2),
        ];
        const EMPTY_STRING: u32 = 0x004a_2560;
        /// Names that match none of the fifteen strings: the last `strcmp` answers +1 or -1.
        const NO_MATCH: [&[u8]; 6] = [
            b"a",
            b"zzzz",
            b"peak1racepathx",
            b"peak3freeridegroup2",
            b"abc1path",
            b"Name1x",
        ];
        /// `mPeak` values of the gate fixtures.
        const PEAKS: [u32; 8] = [0, 1, 2, 0xffff_ffff, 3, 0x8000_0000, 0x7fff_ffff, 2];
        const MEDALS: [u64; 14] = [
            0,
            1,
            2,
            3,
            4,
            5,
            u64::MAX,
            0x8000_0000_0000_0000,
            0x1_0000_0001,
            0x1_0000_0002,
            0x1_0000_0003,
            0xffff_ffff,
            0xffff_ffff_0000_0001,
            2,
        ];

        pub(super) fn answer(
            c: &mut Cpu,
            target: u32,
            _h: u64,
            _n: u32,
            seed: u32,
            regs: &[u64; 8],
        ) -> Option<u64> {
            if c.bus.read32(CTL_MAGIC) != EP_MAGIC {
                return None;
            }
            let mode = c.bus.read32(CTL_MODE);
            match target {
                FIND_OBJECT if mode & MODE_PATHS != 0 => {
                    let ordinal = c.bus.read32(CTL_FINDS);
                    c.bus.write32(CTL_FINDS, ordinal + 1);
                    let found = if ordinal == 0 {
                        c.bus.read32(CTL_GATE) != 0
                    } else {
                        ((c.bus.read32(CTL_PATTERN) >> (ordinal % 32)) & 1) == 0
                    };
                    Some(if found {
                        sx(widget(((regs[1] as u32) >> 3) ^ seed))
                    } else {
                        0
                    })
                }
                VIRT if mode & MODE_TOGGLE != 0 => {
                    // The next setColour must read the widgets' table pointer again.
                    let now = c.bus.read32(widget(0) + 8);
                    let next = if now == WIDGET_VT { TABLE2 } else { WIDGET_VT };
                    for k in 0..16u32 {
                        c.bus.write32(widget(k) + 8, next);
                    }
                    None
                }
                STR_HASH if mode & MODE_REWRITE != 0 => {
                    // The table pointer and the delta were read before this call, the function
                    // word is read after it.
                    c.bus.write16(LOCALE_VT + 0x20, 12);
                    c.bus.write32(LOCALE_VT + 0x24, 0x0039_b960);
                    c.bus.write32(LOCALE + 4, TABLE2);
                    None
                }
                _ => None,
            }
        }

        /// Unwind from some seeds at a call index below `limit`, never otherwise.
        fn set_unwind(c: &mut Cpu, seed: u32, every: u32, limit: usize) {
            let at = if seed % every == every - 1 {
                digit(seed, 70, limit) as u32
            } else {
                u32::MAX
            };
            c.bus.write32(UNWIND_AT, at);
        }

        fn setup_medal(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            c.g[A1][0] = MEDALS[seed as usize % MEDALS.len()];
            c.bus.write32(CTL_MAGIC, EP_MAGIC);
            let rewrite = (seed as usize / MEDALS.len()) % 2 == 0;
            c.bus.write32(
                CTL_MODE,
                MODE_MEDAL | if rewrite { MODE_REWRITE } else { 0 },
            );
            fill_table(c, TABLE2, seed + 7);
            set_unwind(c, seed, 5, 2);
        }

        /// The eight pattern families of the lookups after the gate (see the comment above).
        fn pattern(family: u32, rng: &mut Rng) -> u32 {
            match family {
                0 => 0,
                1 => u32::MAX,
                2 => 0xaaaa_aaaa,
                3 => 0x5555_5555,
                4 => 1 << 6,
                5 => 1 << 5,
                6 => rng.next_u32(),
                _ => rng.next_u32() & rng.next_u32() & rng.next_u32(),
            }
        }

        fn put_name(c: &mut Cpu, text: &[u8]) {
            for (i, byte) in text.iter().enumerate() {
                c.bus.write8(NAME + i as u32, *byte);
            }
            c.bus.write8(NAME + text.len() as u32, 0);
        }

        /// The text of entry `index` of peak `peak`'s name table (an image string).
        fn peak_name(c: &mut Cpu, peak: usize, index: u32) -> Vec<u8> {
            let count = PEAK_LENGTHS[peak];
            let pointer = c.lw(PEAK_TABLES[peak] + 4 * (index % count)) as u32;
            read_cstr(c, pointer)
        }

        /// The peaks' object name tables point at the executable's strings, which the synthetic
        /// image does not hold: point them at names of the fixture's own. Of the two lists of a
        /// peak one names its even objects, the other its odd ones.
        fn peak_tables(c: &mut Cpu) {
            let mut text = PEAK_TEXT;
            for (peak, (&table, &count)) in PEAK_TABLES.iter().zip(&PEAK_LENGTHS).enumerate() {
                for i in 0..count {
                    for (at, byte) in (text..).zip(format!("peak{peak}obj{i}").bytes().chain([0])) {
                        c.bus.write8(at, byte);
                    }
                    c.bus.write32(table + 4 * i, text);
                    text += 0x20;
                }
            }
            for (index, (list, count, peak)) in (0..).zip(PATH_TABLES) {
                for i in 0..count {
                    let object = c.bus.read32(PEAK_TABLES[peak] + 8 * i + 4 * (index % 2));
                    c.bus.write32(list + 4 * i, object);
                }
            }
        }

        fn setup_paths(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            peak_tables(c);
            let block = seed / 16;
            let slot = (seed % 16) as usize;
            let mut pointer = NAME;
            let text: Vec<u8>;
            let gate: bool;
            if block < 8 {
                // The chain: the name has no widget; arm `slot` (15: no arm).
                gate = false;
                if slot < 15 {
                    text = read_cstr(c, ARM_STRINGS[slot]);
                    if digit(seed, 80, 3) == 0 {
                        pointer = ARM_STRINGS[slot];
                    }
                } else {
                    text = NO_MATCH[block as usize % NO_MATCH.len()].to_vec();
                }
            } else {
                let peak = PEAKS[(slot / 2) % 8];
                set_gp(c, GP_PEAK, peak);
                if slot % 2 == 0 {
                    // The name has a widget: the peak switch.
                    gate = true;
                    let own = if peak < 3 {
                        peak as usize
                    } else {
                        digit(seed, 83, 3)
                    };
                    let index = digit(seed, 84, 6) as u32;
                    text = match digit(seed, 85, 4) {
                        0 => b"Name1x".to_vec(),
                        1 => peak_name(c, (own + 1) % 3, index),
                        _ => peak_name(c, own, index),
                    };
                } else {
                    // The empty name goes through the `strcmp` gate.
                    gate = false;
                    text = Vec::new();
                    if digit(seed, 86, 2) == 0 {
                        pointer = EMPTY_STRING;
                    }
                }
            }
            put_name(c, &text);
            c.g[A1][0] = wide(pointer, seed);
            c.bus.write32(CTL_MAGIC, EP_MAGIC);
            c.bus.write32(
                CTL_MODE,
                MODE_PATHS | if seed % 2 == 1 { MODE_TOGGLE } else { 0 },
            );
            c.bus.write32(CTL_GATE, gate as u32);
            let family = block % 8;
            let bits = pattern(family, &mut rng);
            c.bus.write32(CTL_PATTERN, bits);
            c.bus.write32(CTL_FINDS, 0);
            fill_table(c, TABLE2, seed + 5);
            set_unwind(c, seed, 4, 60);
        }

        boundary_test!(
            get_medal_text_boundary,
            0x0020_4ff0,
            ssx3_game_base::difftest::fakes::deleted_body,
            eventpaths::get_medal_text_a,
            64,
            setup_medal
        );
        boundary_test!(
            show_event_paths_boundary,
            0x0020_6690,
            ssx3_game_base::difftest::fakes::deleted_body,
            eventpaths::show_event_paths_a,
            176,
            setup_paths
        );
    }

    // `EventSelect_RefreshEventList` (0x00207430). The seed picks mMapState (0..2), the selected
    // event (race/freestyle/freeride), the peak, the style, the popup flag and the selection byte
    // of the location lists (every widget's byte at +0x95 is 0..7), the location flags in the
    // template, the locale slots (the world's locale table is VIRT) and the goal tables
    // (`perturb_tables`: track 0x17, use-location-as-label, rival time/points, the time (6..8)
    // and points (9..11) peak events, other kinds, empty and non-empty description keys).
    // None of the widgets the old body looks up is null-checked: NULL_MASK is 0.
    // Branches reached: HelpText shown in state 2 only; popup shows/hides; state 2 with the
    // pause-style PEAKno plates; the three selected-event arms with the boxes/checks shown (style
    // >= 2, i < count) or hidden; freeride boxes hidden; station locations, the key text, rival
    // time/points ladders (unlocked and locked, both wrapped-text formats), other kinds; the
    // event-type switch arms; showEventPath in state 2; the freeride data rows (N/A when there
    // are no missions) and the medal/top-time/top-score rows (no medal, zero score).
    mod eventlist_t {
        use super::*;

        pub(super) fn answer(
            _c: &mut Cpu,
            _target: u32,
            _h: u64,
            _n: u32,
            _seed: u32,
            _regs: &[u64; 8],
        ) -> Option<u64> {
            None
        }

        fn setup(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            perturb_tables(c, seed);
            c.bus.write32(NULL_MASK, 0);
            c.bus.write32(NULLS, 0);
            set_gp(c, GP_MAP_STATE, [2u32, 0, 1, 2, 2, 2][digit(seed, 90, 6)]);
            if digit(seed, 91, 16) == 0 {
                // An event that is neither race, freestyle nor freeride: no arm.
                set_gp(c, GP_SELECTED_EVENT, 3);
            }
        }

        boundary_test!(
            refresh_event_list_boundary,
            0x0020_7430,
            ssx3_game_base::difftest::fakes::deleted_body,
            eventlist::refresh_event_list_a,
            2560,
            setup
        );
    }

    // `EventSelect_SetMode` (0x002030a0) and `EventSelect_UpdateModePanels` (0x00202ad8).
    // The seed picks the focus (and with it mMapState: 0, 1, 2, 3, 7, -1, with a noncanonical
    // register), the style (0..4 and a negative word), the popup flag and type (world), mPeak and
    // mSelectedEvent (0..2 and 3 / negative for the fallbacks), which of the thirteen null-checked
    // list widgets answer null (the popup widget and ConfirmMenu_No are dereferenced unchecked
    // and never answer null), and the list widgets' selection byte (+0x95: 0..7, so the
    // "mountain" entry 3 and the earnings group 3 are hit).
    // SetMode branches: hide phase with each widget null / not; popup active x popup type 0 /
    // other; states 0, 1, 2, > 2 and negative; peak list null / not; goal list 0 / 1 / fallback 2
    // with goal0/goal1 null / not and mPeak 0, 1, 2, other; location widget for the nine
    // (peak, event) pairs, a null one, event 3 and peak 3; style < 2 (title set) and >= 2.
    // UpdateModePanels branches: states 0, 1, 2, other, negative; the list selection 3 (tabs
    // hidden) and others, with the list null; show-info set / clear; transport popup active /
    // not; style < 2 / >= 2; selected event 0, 1, 2 (race / freestyle / freeride titles).
    mod mode_t {
        use super::*;

        pub(super) fn answer(
            _c: &mut Cpu,
            _target: u32,
            _h: u64,
            _n: u32,
            _seed: u32,
            _regs: &[u64; 8],
        ) -> Option<u64> {
            None
        }

        const LISTS: [&str; 13] = [
            "SP_PeakList",
            "SPG_Peak1Goals",
            "SPG_Peak2Goals",
            "SPG_Peak3Goals",
            "Peak1RaceLocations",
            "Peak1FreestyleLocations",
            "Peak1FreerideLocations",
            "Peak2RaceLocations",
            "Peak2FreestyleLocations",
            "Peak2FreerideLocations",
            "Peak3RaceLocations",
            "Peak3FreestyleLocations",
            "Peak3FreerideLocations",
        ];

        fn shape(c: &mut Cpu, seed: u32) {
            c.bus.write32(NULL_MASK, 0);
            let mask = if seed % 3 == 0 {
                0
            } else {
                (fakes::mix(seed as u64 ^ 0x77) >> 7) as u32 & 0x1fff
            };
            set_null_names(c, &LISTS, mask);
            set_gp(
                c,
                GP_MAP_STYLE,
                [0u32, 1, 2, 3, 4, 2, 0xffff_ffff, 1][digit(seed, 91, 8)],
            );
            set_gp(
                c,
                GP_PEAK,
                [0u32, 1, 2, 0, 1, 2, 3, 0xffff_ffff][digit(seed, 92, 8)],
            );
            set_gp(
                c,
                GP_SELECTED_EVENT,
                [0u32, 1, 2, 0, 1, 2, 3, 0xffff_ffff][digit(seed, 93, 8)],
            );
        }

        fn setup_set_mode(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            shape(c, seed);
            c.g[A1][0] = [
                0u64,
                1,
                2,
                0,
                1,
                2,
                3,
                7,
                0xffff_ffff,
                0x1_0000_0001,
                u64::MAX,
                2,
            ][digit(seed, 94, 12)];
        }

        fn setup_panels(c: &mut Cpu, seed: u32, entry: u32) {
            let mut rng = world(c, seed, entry);
            args(c, seed, &mut rng);
            shape(c, seed);
            set_gp(
                c,
                GP_MAP_STATE,
                [0u32, 1, 2, 0, 1, 2, 3, 0xffff_ffff, 9][digit(seed, 95, 9)],
            );
        }

        boundary_test!(
            set_mode_boundary,
            0x0020_30a0,
            ssx3_game_base::difftest::fakes::deleted_body,
            mode::set_mode_a,
            256,
            setup_set_mode
        );
        boundary_test!(
            update_mode_panels_boundary,
            0x0020_2ad8,
            ssx3_game_base::difftest::fakes::deleted_body,
            mode::update_mode_panels_a,
            192,
            setup_panels
        );
    }
}
