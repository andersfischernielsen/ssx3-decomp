//! n18 writer 5: `cFEStateCharSelect` (Init, Shutdown, OnActivate, Update, OnWidgetCreated),
//! `FEScreenSelectProfile_OnWidgetAction`, `cFEStateLodgeRiderDetail_OnWidgetCreated`,
//! `cOVStateHUD1P` (LoadMeterAssets, UpdateRaceProgress), the `RaceProgress_*` helpers and the
//! `OVScreenAutosave` family.
//!
//! Persistent guest layouts (the state objects, widgets, the race-progress records and path words
//! at `gp - 0x9a0..-0x990`) keep their addresses and are reached through named offsets; every
//! temporary is a Rust local. Calls into code that is not typed here stay address bridges that
//! pass every lane the old body defined (explicit values, the inherited `a1`..`a3` of a first
//! call, a forwarded `a0`, the target address the compiled code leaves in `a2`). Read-only
//! scratch (a colour vec4, a two-byte key) lives below `sp` for the duration of one call. Floats
//! go through the PS2 float helpers (`FpuF32`). Nothing here charges cycles, opens guest frames
//! or services kernel objects.
//!
//! Left legacy (exact reasons in `target/gate/native/n18/festatesmisc_5/report.txt`):
//! `cFEStateCharSelect_UpdateAttributeBars` and `_UpdateRiderPreview` (callee-written scratch read
//! back: sprintf output, `Math_SinCos` out words; held typed prototypes exist in
//! `festatecharselect.rs`), `cGameLoadState_SetupMPWidget`
//! (200-byte stack string written by memset and `UStr_SprintfAsciiFmt_2`, read by
//! `UIText_SetWideString`), `_SetupQPWidget` and `_UpdatePlayerRanking` (locale formats with
//! varargs and no owned UTF-16 representation).
//!
//! `cOVStateHUD1P_DrawProgressMeter` (n43 writer F) is typed: the percentage text is formatted by
//! the owned `sprintf` and lent below `sp` to the one `Font_DrawTextCentered` call that reads it;
//! every strip's vertices are lent the same way to the one `DrawPrims` call; the vertex array, the
//! position vectors and the text buffer of the old frame are Rust values. Its authored adapter is
//! in `CANDIDATES` (boundary test `meter_tests`: the old body's real `sprintf` chain runs on the
//! old side and its call records are dropped). `_DrawProgressMeterMP` lives in `festatesskip_9.rs`.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored adapters
//! are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::A0;
use ssx3_ee_rt::cpu::reg::{GP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::with_font;
use ssx3_game_base::hud::{Hud1P, HudRadar, read_hud, with_hud};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::ui::read_texture_element;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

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

/// The address `gp + offset` (a word the game's global base addresses).
fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_at(c, offset);
    c.lw(address)
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + vtable_field`: the adjusted `this`, the target and the delta (table, delta, target
/// read in the order the compiled code reads them).
fn vslot(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32, u64) {
    let table = rd(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (
        sx((object as u32).wrapping_add(delta as u32)),
        target,
        delta,
    )
}

/// A virtual call on a UI widget (the vtable pointer sits at `+8`); `args` follow `this`.
fn wcall(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    let (receiver, target, _) = vslot(c, widget, VTABLE, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// Addresses and layouts.

/// Object layout shared by the UI states, screens and widgets.
const VTABLE: u32 = 0x08;
/// The UI state's engine (`+0x10`) and screen (`+0x40`).
const ENGINE: u32 = 0x10;
const SCREEN: u32 = 0x40;
/// `cFEStateCharSelect`: the player index (a signed byte).
const PLAYER: u32 = 0x44;
/// UI widget fields: flags, id, name hash.
const WIDGET_FLAGS: u32 = 0x14;
const WIDGET_ID: u32 = 0x18;
const WIDGET_HASH: u32 = 0x38;
/// Widget virtual slots (byte offsets into the table behind `+8`).
const SET_VISIBLE_SLOT: u32 = 0x48;
/// The front-end module at `app + 0x7c` and the rider preview list at `front + 0xb0`.
const APP_GLOBAL: i32 = -0x848;
const APP_FRONT_END: u32 = 0x7c;
const FRONT_END_RIDERS: u32 = 0xb0;
/// The game path byte (`0x535c11`).
const GAME_PATH: u32 = 0x0053_5c11;
/// The character display order table (ten signed bytes).
const CHARACTER_ORDER: u32 = la(0x0044_0000, 0xf68);

const STR_HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const SNAP_CAMERA: u32 = 0x0015_e050;
const GET_PREVIEW: u32 = 0x001a_0548;
const SET_PREVIEW_VISIBLE: u32 = 0x0019_e538;
const GET_LIBRARY: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const BASE_SHUTDOWN: u32 = 0x0039_e4a0;
const GET_CHARACTER: u32 = 0x0014_7488;
const FIND_OBJECT: u32 = 0x0039_d860;
const SET_SELECTION: u32 = 0x0039_b960;
const REQUEST_CHARACTER: u32 = 0x001a_0508;
const UPDATE_PREVIEW: u32 = 0x0018_1ef0;
const BASE_ACTIVATE: u32 = 0x0039_e4c0;
const BASE_UPDATE: u32 = 0x0039_e510;
const SET_TEXT_ID: u32 = 0x003a_1000;
const GET_CHAR_NAME: u32 = 0x0014_eec8;
const SET_STRING: u32 = 0x003a_0c50;
const SWITCH_STATE: u32 = 0x0039_f400;
const GET_HUMAN_RIDER: u32 = 0x0014_6e98;
const GET_PLAYER_CHARACTER: u32 = 0x0014_7398;
const TEXTURE_FIND: u32 = 0x0039_8380;
const FONT_FIND: u32 = 0x0039_83f0;
const HUD_SET_RECT: u32 = 0x0020_ec18;
const UPDATE_RIDER: u32 = 0x0021_0618;
const PROJECT_RIDER: u32 = 0x0021_0820;
const RESET_ALL: u32 = 0x0021_08f8;
const RIDER_PROGRESS: u32 = 0x0011_3128;
const FE_STATE_CTOR: u32 = 0x001d_53b0;
const FE_STATE_DTOR: u32 = 0x001d_5428;
const MEM_CARD_SHUTDOWN: u32 = 0x001d_58b8;
const MEM_CARD_GET: u32 = 0x0022_7f80;
const MEM_CARD_START: u32 = 0x0023_cae8;
const MEM_CARD_IDLE: u32 = 0x0023_c898;
const AUTOSAVE_FINISH: u32 = 0x001d_8de0;
const OVERLAY_INIT: u32 = 0x0020_a380;
const AUTOSAVE_UPDATE_ICON: u32 = 0x0021_2360;
const ANIM_CREATE: u32 = 0x0039_7140;
const OBJECT_SET_ANIM: u32 = 0x0039_fcc8;
const OBJECT_CLEAR_ANIM: u32 = 0x0039_fd38;
const POP_SCREEN: u32 = 0x0039_f718;
const QUIT_TO_LOAD: u32 = 0x0023_0488;
const ALLOC: u32 = 0x0031_7d70;
const TITLE_CTOR: u32 = 0x0019_4738;
const LODGE_CTOR: u32 = 0x001f_3700;
const SET_EVENT_TYPE: u32 = 0x0014_4df0;
const SET_EVENT: u32 = 0x0014_51e8;
const GET_FIELD_27C: u32 = 0x0014_6d98;
const PREGAME_CTOR: u32 = 0x0023_2720;
const SET_NEXT_STATE: u32 = 0x0031_6ef8;

/// The race-progress records (six of `0x18` bytes: flag, segment, previous progress, projected
/// progress, unused, flag).
const RACE_RECORDS: u32 = la(0x004d_0000, -0x7438);
const RECORD_SIZE: u32 = 0x18;
/// The path words (`gp - 0x9a0`: path, `-0x99c`: segments, `-0x998`: end) and the reset flag.
const PATH: i32 = -0x9a0;
const PATH_SEGMENTS: i32 = -0x99c;
const PATH_END: i32 = -0x998;
const PROGRESS_RESET: i32 = -0x990;
/// The meter assets: loaded flag, font, and the eleven `{name, _, _, texture}` slots.
const METERS_LOADED: i32 = -0x988;
const METER_FONT: i32 = -0x98c;
const METER_TABLE: u32 = la(0x004d_0000, -0x73a8);

// ---------------------------------------------------------------------------------------------
// cFEStateCharSelect.

/// `cFEStateCharSelect_Init(this)` (0x181148): creates and starts the screen, snaps the front-end
/// camera to its default chase view (a position `(0, 200, 0, 1)` and a look-at `(0, 0, 0, 1)`
/// lent below `sp` for the call), sets its field of view, hides the rider preview and resets the
/// preview rotation. Leaves `1` in `v0`.
pub fn charselect_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x2a00) as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let app = gpw(c, APP_GLOBAL);
    let front = rd(c, app, APP_FRONT_END);
    lend(c, 0x20, |c, buffer| {
        for (i, word) in [0u32, 0x4348_0000, 0, 0x3f80_0000, 0, 0, 0, 0x3f80_0000]
            .into_iter()
            .enumerate()
        {
            c.sw(buffer + 4 * i as u32, word as u64);
        }
        call(
            c,
            SNAP_CAMERA,
            &[addi(front, 0x10), sx(buffer), sx(buffer + 0x10)],
        )
    })?;
    let fov = c.lw(gp_at(c, -0x5a28));
    wr(c, front, 0x10, fov);
    let app = gpw(c, APP_GLOBAL);
    let front = rd(c, app, APP_FRONT_END);
    let player = c.lb(at(this, PLAYER));
    let preview = call(
        c,
        GET_PREVIEW,
        &[addi(front, FRONT_END_RIDERS as i32), player],
    )?;
    call(c, SET_PREVIEW_VISIBLE, &[preview, 0])?;
    wr(c, this, 0x80, 1);
    wr(c, this, 0x5c, 0xbf80_0000);
    wr(c, this, 0x60, 0);
    wr(c, this, 0x58, 0);
    Ok(1)
}
pub fn charselect_init_a(c: &mut Cpu) {
    adapt(c, charselect_init_a_entry)
}

fn charselect_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(charselect_init(c, this)?))
}

/// `cFEStateCharSelect_Shutdown(this)` (0x181238): hides the player's rider preview when a front
/// end exists and the game path byte is set, then the base state shutdown.
pub fn charselect_shutdown(c: &mut Cpu, this: u64) -> R<u64> {
    let library = call(c, GET_LIBRARY, &[])?;
    call(c, GET_INTERFACE, &[library, 0])?;
    let app = gpw(c, APP_GLOBAL);
    let front = rd(c, app, APP_FRONT_END);
    if front != 0 && c.lb(GAME_PATH) != 0 {
        let player = c.lb(at(this, PLAYER));
        let preview = call(
            c,
            GET_PREVIEW,
            &[addi(front, FRONT_END_RIDERS as i32), player],
        )?;
        call(c, SET_PREVIEW_VISIBLE, &[preview, 0])?;
    }
    call(c, BASE_SHUTDOWN, &[this])
}
pub fn charselect_shutdown_a(c: &mut Cpu) {
    adapt(c, charselect_shutdown_a_entry)
}

fn charselect_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(charselect_shutdown(c, this)?))
}

/// `cFEStateCharSelect_OnActivate(this, activation)` (0x181308): selects the menu entry of the
/// player's current character, requests the preview character, clears the preview's animation
/// flag, updates the preview and runs the base activation with the incoming `a1`.
pub fn charselect_on_activate(c: &mut Cpu, this: u64, activation: u64) -> R<u64> {
    let library = call(c, GET_LIBRARY, &[])?;
    let interface = call(c, GET_INTERFACE, &[library, 1])?;
    let player = c.lb(at(this, PLAYER));
    let character = call(c, GET_CHARACTER, &[interface, player])?;
    let mut index: u64 = 0;
    while (index as i64) < 10 {
        if c.lb(CHARACTER_ORDER.wrapping_add(index as u32)) == character {
            let hash = call(c, STR_HASH, &[la(0x004a_0000, 0x1398) as u64])?;
            let screen = rd(c, this, SCREEN);
            let menu = call(c, FIND_OBJECT, &[screen, hash])?;
            if menu != 0 {
                call(c, SET_SELECTION, &[menu, index & 0xff])?;
            }
            break;
        }
        index += 1;
    }
    let app = gpw(c, APP_GLOBAL);
    let first = c.lb(CHARACTER_ORDER);
    let front = rd(c, app, APP_FRONT_END);
    let player = c.lb(at(this, PLAYER));
    call(
        c,
        REQUEST_CHARACTER,
        &[addi(front, FRONT_END_RIDERS as i32), player, first, 0],
    )?;
    let app = gpw(c, APP_GLOBAL);
    let player = c.lb(at(this, PLAYER));
    let front = rd(c, app, APP_FRONT_END);
    let preview = call(
        c,
        GET_PREVIEW,
        &[addi(front, FRONT_END_RIDERS as i32), player],
    )?;
    wr(c, preview, 0xccc, 0);
    call(c, UPDATE_PREVIEW, &[this])?;
    call(c, BASE_ACTIVATE, &[this, activation])
}
pub fn charselect_on_activate_a(c: &mut Cpu) {
    adapt(c, charselect_on_activate_a_entry)
}

fn charselect_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let activation = a.d(1);
    Ok(Out::raw(charselect_on_activate(c, this, activation)?))
}

/// `cFEStateCharSelect_Update(this)` (0x181420): the preview update, then the base update.
pub fn charselect_update(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UPDATE_PREVIEW, &[this])?;
    call(c, BASE_UPDATE, &[this])
}
pub fn charselect_update_a(c: &mut Cpu) {
    adapt(c, charselect_update_a_entry)
}

fn charselect_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(charselect_update(c, this)?))
}

/// A virtual `set visible` call on `widget` with `flag` (slot `0x48`).
fn set_visible(c: &mut Cpu, widget: u64, flag: u64) -> R<u64> {
    wcall(c, widget, SET_VISIBLE_SLOT, &[flag])
}

/// `cFEStateCharSelect_OnWidgetCreated(this, widget)` (0x181620): by the widget's name hash,
/// clears bit 0 and sets bit 7 of its flags, hides the multiplayer-only widgets in a single-player
/// path, sets the player-title text, or (the ten `0`..`9` keys) names the character widget. The
/// two-byte key lives below `sp` for the hash call only.
pub fn charselect_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let name = rd(c, widget, WIDGET_HASH);
    let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x29f0) as u64])?;
    if name == hash {
        let flags = rd(c, widget, WIDGET_FLAGS);
        let value = (flags & !1u64) | 0x80;
        wr(c, widget, WIDGET_FLAGS, value);
        return Ok(value);
    }
    let library = call(c, GET_LIBRARY, &[])?;
    call(c, GET_INTERFACE, &[library, 0])?;
    let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x29e0) as u64])?;
    if name == hash && c.lb(GAME_PATH) == 2 {
        return set_visible(c, widget, 0);
    }
    let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x29c8) as u64])?;
    if name == hash {
        if c.lb(GAME_PATH) != 2 {
            return set_visible(c, widget, 0);
        }
        let title = match c.lb(at(this, PLAYER)) {
            0 => la(0x0046_0000, -0x29a8),
            1 => la(0x0046_0000, -0x2988),
            _ => return Ok(1),
        };
        let hash = call(c, STR_HASH, &[title as u64])?;
        return call(c, SET_TEXT_ID, &[widget, hash]);
    }
    let key = la(0x004a_0000, 0x13a0);
    let suffix = c.lb(key + 1);
    if suffix != 0 {
        // The old body hashed the byte after the suffix from its own frame: unbounded.
        c.fatal(0x0018_1620, "character key suffix is not NUL-terminated");
        return Err(Unwound);
    }
    for index in 0..10u32 {
        let hash = lend(c, 0x10, |c, buffer| {
            c.sb(buffer, 0x30 + index as u64);
            c.sb(buffer + 1, suffix);
            c.sb(buffer + 2, 0);
            call(c, STR_HASH, &[sx(buffer)])
        })?;
        if name == hash {
            let library = call(c, GET_LIBRARY, &[])?;
            let names = call(c, GET_INTERFACE, &[library, 2])?;
            let character = c.lb(CHARACTER_ORDER.wrapping_add(index));
            let text = call(c, GET_CHAR_NAME, &[names, character, 0])?;
            call(c, SET_STRING, &[widget, text])?;
            wr(c, widget, WIDGET_ID, index as u64);
            return set_visible(c, widget, 0);
        }
    }
    Ok(0x3a)
}
pub fn charselect_on_widget_created_a(c: &mut Cpu) {
    adapt(c, charselect_on_widget_created_a_entry)
}

fn charselect_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(charselect_on_widget_created(c, this, widget)?))
}

// ---------------------------------------------------------------------------------------------
// FEScreenSelectProfile and cFEStateLodgeRiderDetail.

/// A virtual `set colour` call (slot `0x58`) on `widget` with the colour `rgba` lent below `sp`;
/// `a2`/`a3` are the inherited lanes the compiled code leaves live.
fn set_color(c: &mut Cpu, widget: u64, rgba: [u32; 4], a2: u64, a3: u64) -> R<u64> {
    let (receiver, target, _) = vslot(c, widget, VTABLE, 0x58);
    lend(c, 0x10, |c, buffer| {
        for (i, word) in rgba.into_iter().enumerate() {
            c.sw(buffer + 4 * i as u32, word as u64);
        }
        call(c, target, &[receiver, sx(buffer), a2, a3])
    })
}

/// The factory call of events 5 and 6: `factory = *(this->engine)`, `slot` its table entry; the
/// answer, when nonzero, becomes the next state.
fn switch_from_factory(c: &mut Cpu, this: u64, widget: u64, slot: u32) -> R<u64> {
    let holder = rd(c, this, ENGINE);
    let id = rd(c, widget, WIDGET_ID);
    let factory = rd(c, holder, 0);
    let table = rd(c, factory, 4) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    let made = call(
        c,
        target,
        &[add32(factory, delta as u32), this, id, factory],
    )?;
    if made == 0 {
        return Ok(made);
    }
    let engine = rd(c, this, ENGINE);
    call(c, SWITCH_STATE, &[addi(engine, 0x18), made])
}

/// `FEScreenSelectProfile_OnWidgetAction(this, widget, event, a3)` (0x18eb40): highlight colours
/// for the events 1 (focus), 2 (unfocus) and 5 (accept); 5 and 6 (back) ask the engine's factory
/// for the next state. Leaves `v0` alone for a null widget.
pub fn select_profile_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    event: u64,
    a3: u64,
) -> R<Option<u64>> {
    const ONE: u32 = 0x3f80_0000;
    if widget == 0 {
        return Ok(None);
    }
    if event == 2 {
        return set_color(c, widget, [ONE; 4], event, a3).map(Some);
    }
    if event < 3 {
        if event != 1 {
            return Ok(Some(1));
        }
        return set_color(c, widget, [ONE, 0, ONE, 0], event, a3).map(Some);
    }
    match event {
        5 => {
            set_color(c, widget, [ONE, ONE, 0, 0], event, a3)?;
            switch_from_factory(c, this, widget, 0x20).map(Some)
        }
        6 => switch_from_factory(c, this, widget, 0x28).map(Some),
        _ => Ok(Some(6)),
    }
}
pub fn select_profile_on_widget_action_a(c: &mut Cpu) {
    adapt(c, select_profile_on_widget_action_a_entry)
}

fn select_profile_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let event = a.d(2);
    let a3 = a.d(3);
    Ok(select_profile_on_widget_action(c, this, widget, event, a3)?.map_or(Out::VOID, Out::raw))
}

/// `cFEStateLodgeRiderDetail_OnWidgetCreated(this, widget)` (0x1f4218): seven name hashes set the
/// widget id 9..15; the eighth names the human rider's character.
pub fn lodge_rider_detail_on_widget_created(c: &mut Cpu, widget: u64) -> R<u64> {
    const KEYS: [(i32, u64); 7] = [
        (-0x10b0, 9),
        (-0x10a0, 10),
        (-0x1090, 0xb),
        (-0x1080, 0xc),
        (-0x1070, 0xd),
        (-0x1060, 0xe),
        (-0x1050, 0xf),
    ];
    let name = rd(c, widget, WIDGET_HASH);
    for (offset, id) in KEYS {
        let hash = call(c, STR_HASH, &[la(0x0047_0000, offset) as u64])?;
        if name == hash {
            wr(c, widget, WIDGET_ID, id);
            return Ok(id);
        }
    }
    let hash = call(c, STR_HASH, &[la(0x0047_0000, -0x1040) as u64])?;
    if name != hash {
        return Ok(hash);
    }
    let library = call(c, GET_LIBRARY, &[])?;
    let players = call(c, GET_INTERFACE, &[library, 1])?;
    let rider = call(c, GET_HUMAN_RIDER, &[players, 0])?;
    let character = call(c, GET_PLAYER_CHARACTER, &[players, rider])?;
    let character = character as u8 as i8 as i64 as u64;
    let library = call(c, GET_LIBRARY, &[])?;
    let names = call(c, GET_INTERFACE, &[library, 2])?;
    let text = call(c, GET_CHAR_NAME, &[names, character, 0])?;
    call(c, SET_STRING, &[widget, text])
}
pub fn lodge_rider_detail_on_widget_created_a(c: &mut Cpu) {
    adapt(c, lodge_rider_detail_on_widget_created_a_entry)
}

fn lodge_rider_detail_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    Ok(Out::raw(lodge_rider_detail_on_widget_created(c, widget)?))
}

// ---------------------------------------------------------------------------------------------
// cOVStateHUD1P and RaceProgress.

/// `cOVStateHUD1P_LoadMeterAssets(a0, a1, a2)` (0x20eb50): the first time, looks up the eleven
/// meter textures and the meter font in the front-end's UI resources, then `HUDMeter_SetRect`
/// with the incoming arguments.
pub fn hud1p_load_meter_assets(c: &mut Cpu, a0: u64, a1: u64, a2: u64) -> R<u64> {
    if gpw(c, METERS_LOADED) == 0 {
        let app = gpw(c, APP_GLOBAL);
        let manager = rd(c, app, 0x84);
        let resources = sx(c.read_object::<GameModule, _>(manager as u32, |g| g.ui_engine));
        let mut slot = METER_TABLE;
        for _ in 0..11 {
            let name = c.lw(slot);
            let texture = call(c, TEXTURE_FIND, &[addi(resources, 0x58), name])?;
            c.sw(slot + 0xc, texture);
            slot = slot.wrapping_add(0x10);
        }
        let fonts = rd(c, resources, 8);
        let hash = call(c, STR_HASH, &[la(0x004a_0000, 0x21f0) as u64])?;
        let font = call(c, FONT_FIND, &[fonts, hash])?;
        let address = gp_at(c, METER_FONT);
        c.sw(address, font);
        let address = gp_at(c, METERS_LOADED);
        c.sw(address, 1);
    }
    call(c, HUD_SET_RECT, &[a0, a1, a2])
}
pub fn hud1p_load_meter_assets_a(c: &mut Cpu) {
    adapt(c, hud1p_load_meter_assets_a_entry)
}

fn hud1p_load_meter_assets_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(hud1p_load_meter_assets(c, a0, a1, a2)?))
}

/// The game module's AI word (typed `GameModule` read).
fn module_ai(c: &mut Cpu, module: u64) -> u64 {
    sx(c.read_object::<GameModule, _>(module as u32, |g| g.ai))
}

/// The AI's rider count (`riders_allocated`, typed read).
fn ai_rider_count(c: &mut Cpu, ai: u64) -> u64 {
    sx(c.read_object::<Ai, _>(ai as u32, |a| a.riders_allocated as u32))
}

/// The AI's rider pointer `index` (the old code read `ai + (index << 2) + 0x28` unbounded; an
/// index outside the six-entry table is a state the game never reaches: halt).
fn ai_rider(c: &mut Cpu, ai: u64, index: u64) -> u64 {
    let riders = c.read_object::<Ai, _>(ai as u32, |a| a.riders);
    match riders.get(index as u32 as usize) {
        Some(&rider) => sx(rider),
        _ => {
            c.fatal(0x0021_0618, "rider index past the AI rider table");
            0
        }
    }
}

/// The record address of rider `index`: `0x18` bytes each, the product a 32-bit `mult`.
fn record_address(index: u64) -> u32 {
    RACE_RECORDS.wrapping_add((index as i32).wrapping_mul(RECORD_SIZE as i32) as u32)
}

/// `cOVStateHUD1P_UpdateRaceProgress()` (0x20ed20): with a path loaded, updates every rider and
/// clears its record flag after the update, then clears the reset word. Returns `v0` as the old
/// loop leaves it (the loaded path word, the last loop test, or the non-positive rider count).
pub fn hud1p_update_race_progress(c: &mut Cpu) -> R<u64> {
    let path = gpw(c, PATH);
    if path == 0 {
        return Ok(path);
    }
    let app = gpw(c, APP_GLOBAL);
    let manager = rd(c, app, 0x84);
    let riders = module_ai(c, manager);
    let mut result = ai_rider_count(c, riders);
    if (result as i64) > 0 {
        let mut index: u64 = 0;
        let mut record = RACE_RECORDS;
        loop {
            call(c, UPDATE_RIDER, &[index])?;
            index = addi(index, 1);
            c.sw(record, 0);
            let count = ai_rider_count(c, riders);
            record = record.wrapping_add(RECORD_SIZE);
            if (index as i64) >= (count as i64) {
                break;
            }
        }
        result = 0;
    }
    let address = gp_at(c, PROGRESS_RESET);
    c.sw(address, 0);
    Ok(result)
}
pub fn hud1p_update_race_progress_a(c: &mut Cpu) {
    adapt(c, hud1p_update_race_progress_a_entry)
}

fn hud1p_update_race_progress_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(hud1p_update_race_progress(c)?))
}

/// `RaceProgress_ResetRider(index)` (0x2105b0): marks the rider's record for a fresh start.
/// Leaves the table base in `v0`.
pub fn race_progress_reset_rider(c: &mut Cpu, index: u64) -> u64 {
    c.sw(record_address(index), 1);
    sx(RACE_RECORDS)
}
pub fn race_progress_reset_rider_a(c: &mut Cpu) {
    adapt(c, race_progress_reset_rider_a_entry)
}

fn race_progress_reset_rider_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let index = a.d(0);
    Ok(Out::raw(race_progress_reset_rider(c, index)))
}

/// `RaceProgress_SetPathData(path)` (0x2105d0): remembers the path, its segment array
/// (`path + path[1]`) and its end (`path + path[3]`), then resets every record.
pub fn race_progress_set_path_data(c: &mut Cpu, path: u64) -> R<u64> {
    let segments_offset = rd(c, path, 4);
    let end_offset = rd(c, path, 0xc);
    let segments = add32(path, segments_offset as u32);
    let address = gp_at(c, PATH);
    c.sw(address, path);
    let end = add32(path, end_offset as u32);
    let address = gp_at(c, PATH_SEGMENTS);
    c.sw(address, segments);
    let address = gp_at(c, PATH_END);
    c.sw(address, end);
    call(c, RESET_ALL, &[end])
}
pub fn race_progress_set_path_data_a(c: &mut Cpu) {
    adapt(c, race_progress_set_path_data_a_entry)
}

fn race_progress_set_path_data_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let path = a.d(0);
    Ok(Out::raw(race_progress_set_path_data(c, path)?))
}

/// `RaceProgress_ClearPathData()` (0x210608): forgets the path words. Leaves `v0` alone.
pub fn race_progress_clear_path_data(c: &mut Cpu) {
    for offset in [PATH, PATH_SEGMENTS, PATH_END] {
        let address = gp_at(c, offset);
        c.sw(address, 0);
    }
}
pub fn race_progress_clear_path_data_a(c: &mut Cpu) {
    adapt(c, race_progress_clear_path_data_a_entry)
}

fn race_progress_clear_path_data_a_entry(c: &mut Cpu, _: &Args) -> Done {
    race_progress_clear_path_data(c);
    Ok(Out::VOID)
}

/// `RaceProgress_ResetAll()` (0x2108f8): every record `{1, 0, 0, 0, 0, 0}`, the reset word set.
/// Leaves `1` in `v0`.
pub fn race_progress_reset_all(c: &mut Cpu) -> u64 {
    for record in 0..6u32 {
        let base = RACE_RECORDS + record * RECORD_SIZE;
        c.sw(base, 1);
        for word in 1..6 {
            c.sw(base + 4 * word, 0);
        }
    }
    let address = gp_at(c, PROGRESS_RESET);
    c.sw(address, 1);
    1
}
pub fn race_progress_reset_all_a(c: &mut Cpu) {
    adapt(c, race_progress_reset_all_a_entry)
}

fn race_progress_reset_all_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(race_progress_reset_all(c)))
}

/// The progress-threshold word of segment `index` (`+0x10` of the `0x14`-byte segment).
fn segment_limit(c: &mut Cpu, segments: u64, index: u64) -> FpuF32 {
    let offset = (index as i32).wrapping_mul(0x14) as u32;
    FpuF32(c.lwu(at(segments, 0x10).wrapping_add(offset)) as u32)
}

/// `RaceProgress_UpdateRider(index)` (0x210618): reads the rider's progress (the float
/// `0x113128` returns in `f0`), subtracts it from the path limit, limits the change per update
/// unless the record is fresh, finds the segment the progress lies in (searching forward or back
/// from the stored one), stores segment and progress in the record and projects the rider.
/// Leaves `v0` alone without a path; `v0 = index << 2` for an index past the rider count.
pub fn race_progress_update_rider(c: &mut Cpu, index: u64) -> R<Option<u64>> {
    let path = gpw(c, PATH);
    let segments = gpw(c, PATH_SEGMENTS);
    if path == 0 {
        return Ok(None);
    }
    let app = gpw(c, APP_GLOBAL);
    let manager = rd(c, app, 0x84);
    let riders = module_ai(c, manager);
    let count = ai_rider_count(c, riders);
    if !((index as i64) < (count as i64)) {
        return Ok(Some(sx((index as u32) << 2)));
    }
    let rider = ai_rider(c, riders, index);
    call(c, RIDER_PROGRESS, &[rider])?;
    let progress = FpuF32(c.f[0]);
    let record = record_address(index);
    let mut value = FpuF32(c.lwu(at(path, 0x10)) as u32) - progress;
    if c.lw(record) == 0 {
        let threshold = FpuF32(c.lwu(gp_at(c, -0x54ac)) as u32);
        let previous = FpuF32(c.lwu(record + 8) as u32);
        let change = value - previous;
        if threshold.lt(change) {
            value = previous + threshold;
        } else if change.lt(-threshold) {
            value = previous - threshold;
        }
    }
    if value.le(FpuF32::ZERO) {
        c.sw(record + 4, 0);
        c.sw(record + 8, 0);
    } else {
        let last = addi(c.lw(at(path, 0)), -1);
        if segment_limit(c, segments, last).le(value) {
            c.sw(record + 4, last);
            let limit = c.lw(at(path, 0x10));
            c.sw(record + 8, limit);
        } else {
            let mut found = c.lw(record + 4);
            let mut steps = 0u32;
            if segment_limit(c, segments, found).le(value) {
                loop {
                    found = addi(found, 1);
                    steps += 1;
                    if !segment_limit(c, segments, found).le(value) {
                        break;
                    }
                    if steps > 0x10_0000 {
                        c.fatal(0x0021_0780, "race progress segment search does not end");
                        return Err(Unwound);
                    }
                }
            }
            if value.lt(segment_limit(c, segments, found)) {
                loop {
                    found = addi(found, -1);
                    steps += 1;
                    if !value.lt(segment_limit(c, segments, found)) {
                        break;
                    }
                    if steps > 0x10_0000 {
                        c.fatal(0x0021_07c0, "race progress segment search does not end");
                        return Err(Unwound);
                    }
                }
            }
            c.sw(record + 4, found);
            c.sw(record + 8, value.0 as u64);
        }
    }
    let projected = call(c, PROJECT_RIDER, &[index])?;
    let word = c.f[0] as u64;
    c.sw(record + 0xc, word);
    Ok(Some(projected))
}
pub fn race_progress_update_rider_a(c: &mut Cpu) {
    adapt(c, race_progress_update_rider_a_entry)
}

fn race_progress_update_rider_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let index = a.d(0);
    Ok(race_progress_update_rider(c, index)?.map_or(Out::VOID, Out::raw))
}

/// `cRider::mPosition`: where the position getter's answer points for a rider.
const RIDER_POSITION: u32 = 0x110;

/// `RaceProgress_ProjectRider(index, a2, a3)` (0x210820): asks the rider's sub-object (`+0x6c0`,
/// slot `0x28`; `a1` carries the slot's delta, `a2`/`a3` are the inherited lanes) for its
/// position, projects it on the segment the record names
/// (`(y - seg.c) * seg.4 + (x - seg.8) * seg.0` in `f0`) and clears the record's last word when
/// its flag is set. Returns the segment (flag clear) or the record (flag set) in `v0`.
pub fn race_progress_project_rider(c: &mut Cpu, index: u64, a2: u64, a3: u64) -> R<u64> {
    let segments = gpw(c, PATH_SEGMENTS);
    let app = gpw(c, APP_GLOBAL);
    let manager = rd(c, app, 0x84);
    let riders = module_ai(c, manager);
    let rider = ai_rider(c, riders, index);
    let table = rd(c, rider, 0x6c0) as u32;
    let sub = addi(rider, 0x6c0);
    let delta = c.lh(table.wrapping_add(0x28));
    let target = c.lw(table.wrapping_add(0x2c)) as u32;
    let position = call(c, target, &[add32(sub, delta as u32), delta, a2, a3])?;
    // `lq`: the aligned quadword holds the position. The getter answers the rider's own
    // `position` (read typed); any other pointer is read through a window.
    let quad = (position as u32) & !0xf;
    let (x, y) = if quad == (rider as u32).wrapping_add(RIDER_POSITION) {
        read_rider(c, rider as u32, |r| {
            (
                FpuF32(r.position[0].to_bits()),
                FpuF32(r.position[1].to_bits()),
            )
        })
    } else {
        c.peek_at(&[quad], |c| {
            (FpuF32(c.lwu(quad) as u32), FpuF32(c.lwu(quad + 4) as u32))
        })
    };
    let record = record_address(index);
    let segment = c.lw(record + 4);
    let entry = sx(at(segments, 0).wrapping_add((segment as i32).wrapping_mul(0x14) as u32));
    let flag = c.lw(record);
    let end_x = FpuF32(c.lwu(at(entry, 8)) as u32);
    let end_y = FpuF32(c.lwu(at(entry, 0xc)) as u32);
    let across_y = FpuF32(c.lwu(at(entry, 4)) as u32);
    let across_x = FpuF32(c.lwu(at(entry, 0)) as u32);
    let by_x = (x - end_x) * across_x;
    let by_y = (y - end_y) * across_y;
    c.f[0] = (by_y + by_x).0;
    if flag == 0 {
        return Ok(entry);
    }
    c.sw(record + 0x14, 0);
    Ok(sx(record))
}
pub fn race_progress_project_rider_a(c: &mut Cpu) {
    adapt(c, race_progress_project_rider_a_entry)
}

fn race_progress_project_rider_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let index = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(race_progress_project_rider(c, index, a2, a3)?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenAutosave.

/// `OVScreenAutosave_ctor(this, a1, mode)` (0x212138): the `cFEState` base constructor (the
/// incoming `a1` forwarded), the vtable, the screen id `0x25`, the mode word and the cleared
/// progress words. Returns `this`.
pub fn autosave_ctor(c: &mut Cpu, this: u64, a1: u64, mode: u64) -> R<u64> {
    call(c, FE_STATE_CTOR, &[this, a1, 0])?;
    wr(c, this, 0x22c, mode);
    wr(c, this, 0x8, la(0x0047_0000, 0x1f80) as u64);
    wr(c, this, 0xc, 0x25);
    wr(c, this, 0x208, 1);
    wr(c, this, 0x1c4, 0);
    wr(c, this, 0x230, 0);
    Ok(this)
}
pub fn autosave_ctor_a(c: &mut Cpu) {
    adapt(c, autosave_ctor_a_entry)
}

fn autosave_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let mode = a.d(2);
    Ok(Out::raw(autosave_ctor(c, this, a1, mode)?))
}

/// `OVScreenAutosave_Init(this)` (0x212198): creates and starts the screen, then the overlay
/// base initialisation.
pub fn autosave_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[la(0x0047_0000, 0x1e28) as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    call(c, OVERLAY_INIT, &[this])
}
pub fn autosave_init_a(c: &mut Cpu) {
    adapt(c, autosave_init_a_entry)
}

fn autosave_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(autosave_init(c, this)?))
}

/// `OVScreenAutosave_Update(this)` (0x212208): the save state machine (`+0x1c0`): state 1 with no
/// operation starts the card operation (state 3); in state 3 the card manager's current slot
/// decides when the operation is done (state 6); then the overlay's own update.
pub fn autosave_update(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gpw(c, APP_GLOBAL);
    let manager = call(c, MEM_CARD_GET, &[app])?;
    let state = rd(c, this, 0x1c0);
    if state == 1 && rd(c, this, 0x1a8) == 0 {
        call(c, MEM_CARD_START, &[manager, 1, 0])?;
        wr(c, this, 0x1f0, state);
        wr(c, this, 0x1c0, 3);
        wr(c, this, 0x1a8, state);
        wr(c, this, 0x1dc, state);
        return call(c, AUTOSAVE_FINISH, &[this]);
    }
    if rd(c, this, 0x1c0) == 3 {
        let index = rd(c, manager, 0x428);
        let slot = add32(manager, (index as i32).wrapping_mul(0xe0) as u32);
        let mut done = true;
        if rd(c, slot, 0x350) != 0 && rd(c, slot, 0x344) != 0 && rd(c, slot, 0x348) != 0 {
            done = false;
        }
        if done {
            wr(c, this, 0x1e4, 1);
            wr(c, this, 0x1c0, 6);
            wr(c, this, 0x1dc, 0);
            wr(c, this, 0x1a8, 0);
        }
    }
    call(c, AUTOSAVE_FINISH, &[this])
}
pub fn autosave_update_a(c: &mut Cpu) {
    adapt(c, autosave_update_a_entry)
}

fn autosave_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(autosave_update(c, this)?))
}

/// `OVScreenAutosave_HandleInput` (0x2122e0): not handled, `v0 = 0`.
pub fn autosave_handle_input() -> u64 {
    0
}
pub fn autosave_handle_input_a(c: &mut Cpu) {
    c.g[V0][0] = autosave_handle_input();
    abi::ret(c);
}

/// The icon widget's `visible` virtual call with a `0` flag; the compiled code leaves the
/// target address in `a2` (`flag` in `a1`).
fn hide_icon(c: &mut Cpu, this: u64) -> R<u64> {
    let hash = call(c, STR_HASH, &[la(0x0047_0000, 0x1e38) as u64])?;
    let screen = rd(c, this, SCREEN);
    let icon = call(c, FIND_OBJECT, &[screen, hash])?;
    let table = rd(c, icon, VTABLE);
    let delta = c.lh(at(table, SET_VISIBLE_SLOT));
    let target = c.lw(at(table, SET_VISIBLE_SLOT + 4));
    call(c, target as u32, &[add32(icon, delta as u32), 0, target])
}

/// `OVScreenAutosave_v26(this)` (0x2122e8): in state 0 or 6 hides the icon, otherwise updates it.
pub fn autosave_v26(c: &mut Cpu, this: u64) -> R<u64> {
    let state = rd(c, this, 0x1c0);
    if state != 0 && state != 6 {
        return call(c, AUTOSAVE_UPDATE_ICON, &[this]);
    }
    hide_icon(c, this)
}
pub fn autosave_v26_a(c: &mut Cpu) {
    adapt(c, autosave_v26_a_entry)
}

fn autosave_v26_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(autosave_v26(c, this)?))
}

/// `OVScreenAutosave_UpdateIcon(this)` (0x212360): when the operation word (`+0x1a8`) changed,
/// plays the icon's animation and text while saving, or clears it and hides the icon when idle,
/// done or not saving.
pub fn autosave_update_icon(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gpw(c, APP_GLOBAL);
    let manager = call(c, MEM_CARD_GET, &[app])?;
    let operation = rd(c, this, 0x1a8);
    let seen = rd(c, this, 0x230);
    if operation == seen {
        return Ok(seen);
    }
    wr(c, this, 0x230, operation);
    let hash = call(c, STR_HASH, &[la(0x004a_0000, 0x2770) as u64])?;
    let screen = rd(c, this, SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    if widget == 0 {
        return Ok(widget);
    }
    let mut clear = rd(c, this, 0x1a8) == 0;
    if !clear {
        clear = call(c, MEM_CARD_IDLE, &[manager])? != 0;
    }
    if !clear {
        clear = rd(c, this, 0x1c0) == 6;
    }
    if clear {
        call(c, OBJECT_CLEAR_ANIM, &[widget])?;
        return hide_icon(c, this);
    }
    let engine = rd(c, this, ENGINE);
    let animations = addi(engine, 0x50);
    let hash = call(c, STR_HASH, &[la(0x0047_0000, 0x1e48) as u64])?;
    let animation = call(c, ANIM_CREATE, &[animations, hash])?;
    if animation != 0 {
        call(c, OBJECT_SET_ANIM, &[widget, animation, 9, 0, 0])?;
    }
    let hash = call(c, STR_HASH, &[la(0x0047_0000, 0x1e38) as u64])?;
    let screen = rd(c, this, SCREEN);
    let icon = call(c, FIND_OBJECT, &[screen, hash])?;
    set_visible(c, icon, 1)?;
    let hash = call(c, STR_HASH, &[la(0x0047_0000, 0x1e58) as u64])?;
    call(c, SET_TEXT_ID, &[icon, hash])
}
pub fn autosave_update_icon_a(c: &mut Cpu) {
    adapt(c, autosave_update_icon_a_entry)
}

fn autosave_update_icon_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(autosave_update_icon(c, this)?))
}

/// `OVScreenAutosave_v33(this)` (0x2124c8): the first time, pops the screen (`engine + 0x18`);
/// sets the done flag (`+0x1ac`). Leaves `1` in `v0`.
pub fn autosave_v33(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, 0x1ac) == 0 {
        let engine = rd(c, this, ENGINE);
        call(c, POP_SCREEN, &[addi(engine, 0x18)])?;
    }
    wr(c, this, 0x1ac, 1);
    Ok(1)
}
pub fn autosave_v33_a(c: &mut Cpu) {
    adapt(c, autosave_v33_a_entry)
}

fn autosave_v33_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(autosave_v33(c, this)?))
}

/// `OVScreenAutosave_Shutdown(this, a1, a2, a3)` (0x212508): the memory-card state shutdown (the
/// incoming lanes forwarded), then by the end state (`+0x22c`): 1 quits to the load screen, 6
/// switches to the title state, 7 to the lodge state, 0 starts the career event through the
/// backend interfaces and the pre-game load screen; other states leave `7` in `v0`.
pub fn autosave_shutdown(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, MEM_CARD_SHUTDOWN, &[this, a1, a2, a3])?;
    let state = rd(c, this, 0x22c);
    if state == 1 {
        let app = gpw(c, APP_GLOBAL);
        let module = rd(c, app, 0x84);
        return call(c, QUIT_TO_LOAD, &[module, 0]);
    }
    if state == 6 || state == 7 {
        let (size, name, constructor) = if state == 6 {
            (0x4c, la(0x0047_0000, 0x1e70), TITLE_CTOR)
        } else {
            (0x58, la(0x0047_0000, 0x1e80), LODGE_CTOR)
        };
        let memory = call(c, ALLOC, &[size, name as u64, 0, 0])?;
        let engine = rd(c, this, ENGINE);
        let next = call(c, constructor, &[memory, engine])?;
        let engine = rd(c, this, ENGINE);
        return call(c, SWITCH_STATE, &[addi(engine, 0x18), next]);
    }
    if state != 0 {
        return Ok(7);
    }
    let library = call(c, GET_LIBRARY, &[])?;
    let race = call(c, GET_INTERFACE, &[library, 0])?;
    let library = call(c, GET_LIBRARY, &[])?;
    let players = call(c, GET_INTERFACE, &[library, 1])?;
    call(c, SET_EVENT_TYPE, &[race, 4])?;
    call(c, SET_EVENT, &[race, 0xc])?;
    let field = call(c, GET_FIELD_27C, &[players, 0])?;
    let address = gp_at(c, -0x1f38);
    c.sw(address, 1);
    c.sw(la(0x0053_0000, 0x5c08), field);
    let table = rd(c, race, 0xc) as u32;
    let delta = c.lh(table.wrapping_add(8));
    let target = c.lw(table.wrapping_add(0xc)) as u32;
    call(c, target, &[add32(race, delta as u32)])?;
    let memory = call(c, ALLOC, &[8, la(0x0047_0000, 0x1e90) as u64, 0x100, 0])?;
    let screen = call(c, PREGAME_CTOR, &[memory])?;
    let app = gpw(c, APP_GLOBAL);
    call(c, SET_NEXT_STATE, &[app, screen])
}
pub fn autosave_shutdown_a(c: &mut Cpu) {
    adapt(c, autosave_shutdown_a_entry)
}

fn autosave_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(autosave_shutdown(c, this, a1, a2, a3)?))
}

/// `OVScreenAutosave_dtor(this, flags, a2, a3)` (0x222280): the vtable, then the `cFEState`
/// base destructor with the incoming lanes (the deletion flags in `a1`).
pub fn autosave_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, 0x8, la(0x0047_0000, 0x1f80) as u64);
    call(c, FE_STATE_DTOR, &[this, flags, a2, a3])
}
pub fn autosave_dtor_a(c: &mut Cpu) {
    adapt(c, autosave_dtor_a_entry)
}

fn autosave_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(autosave_dtor(c, this, flags, a2, a3)?))
}

/// `OVScreenAutosave_OnWidgetAction` and `_v37` (0x2222a8, 0x2222b0): `jr ra`, `v0` untouched.
pub fn autosave_nop_a(c: &mut Cpu) {
    abi::ret(c);
}

/// `OVScreenAutosave_ctor_2(this)` (0x2222b8): the `cFEState` base constructor with `(0, 0)`, the
/// vtable. Returns `this`.
pub fn autosave_ctor_2(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, FE_STATE_CTOR, &[this, 0, 0])?;
    wr(c, this, 0x8, la(0x0047_0000, 0x1f80) as u64);
    Ok(this)
}
pub fn autosave_ctor_2_a(c: &mut Cpu) {
    adapt(c, autosave_ctor_2_a_entry)
}

fn autosave_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(autosave_ctor_2(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// cOVStateHUD1P_DrawProgressMeter (0x0020eda0).

/// `cOVStateHUD1P` fields the progress meters read. One player: where the percentage text goes,
/// the top and bottom `y` of the arrow rows, the track's centre `x`, its two ends and the `y` per
/// course unit. Split screen: the strip's rectangle and its `y` per course unit. Both: the rider
/// slot drawn last.
pub(crate) mod meter {
    pub const TEXT_X: u32 = 0x00;
    pub const TEXT_Y: u32 = 0x04;
    pub const TOP: u32 = 0x08;
    pub const BOTTOM: u32 = 0x0c;
    pub const CENTRE_X: u32 = 0x10;
    pub const BAR_BOTTOM: u32 = 0x14;
    pub const BAR_TOP: u32 = 0x18;
    pub const SCALE: u32 = 0x1c;
    pub const RECT_X: u32 = 0x20;
    pub const RECT_Y: u32 = 0x24;
    pub const RECT_WIDTH: u32 = 0x28;
    pub const RECT_HEIGHT: u32 = 0x2c;
    pub const SPLIT_SCALE: u32 = 0x30;
    pub const LAST_RIDER: u32 = 0x34;

    /// The meter in the first rider's panel of a `Hud1P`, and the next panel.
    pub const IN_PANEL: u32 = 0x50;
    pub const PANEL_STRIDE: u32 = 0x8c;
}

/// The typed HUD the meter lives in, with its rider slot: the meter is the `cHUDRadar` of
/// `Hud1P::rider_info[slot]` (`hud + 0x48 + 0x8c * slot + 8`). `None` for a meter anywhere else
/// (a fixture's meter): its words are guest bytes.
fn meter_home(c: &mut Cpu, this: u64) -> Option<(u32, usize)> {
    (0..2usize).find_map(|slot| {
        let hud = (this as u32).wrapping_sub(meter::IN_PANEL + meter::PANEL_STRIDE * slot as u32);
        c.live_object::<Hud1P>(hud).map(|_| (hud, slot))
    })
}

/// The float word of the radar at byte offset `field` (the `meter::` words).
fn radar_word(r: &HudRadar, field: u32) -> f32 {
    match field {
        meter::TEXT_X => r.text_pos[0],
        meter::TEXT_Y => r.text_pos[1],
        meter::TOP => r.strip_top,
        meter::BOTTOM => r.strip_bottom,
        meter::CENTRE_X => r.strip_center_x,
        meter::BAR_BOTTOM => r.bar_top,
        meter::BAR_TOP => r.bottom_arrow_row,
        meter::SCALE => r.pixels_per_unit,
        meter::RECT_X => r.rect[0],
        meter::RECT_Y => r.rect[1],
        meter::RECT_WIDTH => r.rect[2],
        meter::RECT_HEIGHT => r.rect[3],
        meter::SPLIT_SCALE => r.split_pixels_per_unit,
        _ => panic!("meter has no float word at {field:#x}"),
    }
}

/// `lwc1 this+field` of a meter word: from the typed HUD that holds the meter, else the bytes.
pub(crate) fn meter_f(c: &mut Cpu, this: u64, field: u32) -> FpuF32 {
    match meter_home(c, this) {
        Some((hud, slot)) => read_hud(c, hud, |h| {
            FpuF32(radar_word(&h.rider_info[slot].radar, field).to_bits())
        }),
        None => fl(c, at(this, field)),
    }
}

/// `lw this+0x34`: the rider slot the meter drew last, sign-extended.
pub(crate) fn meter_last_rider(c: &mut Cpu, this: u64) -> u64 {
    match meter_home(c, this) {
        Some((hud, slot)) => read_hud(c, hud, |h| {
            sx(h.rider_info[slot].radar.viewer_ai_index as u32)
        }),
        None => rd(c, this, meter::LAST_RIDER),
    }
}

/// `sw this+0x34`.
pub(crate) fn set_meter_last_rider(c: &mut Cpu, this: u64, value: u64) {
    match meter_home(c, this) {
        Some((hud, slot)) => with_hud(c, hud, |h| {
            h.rider_info[slot].radar.viewer_ai_index = value as u32 as i32;
        }),
        None => wr(c, this, meter::LAST_RIDER, value),
    }
}

/// A race-progress record (`RACE_RECORDS`): course distance and position, the displayed offset
/// and whether it is valid.
mod racer_row {
    pub const DIST: u32 = 0x08;
    pub const POS: u32 = 0x0c;
    pub const SHOWN: u32 = 0x10;
    pub const VALID: u32 = 0x14;
}

/// A meter icon entry (`METER_TABLE`, 0x10 bytes): width, height and the texture element.
mod icon {
    pub const WIDTH: u32 = 0x04;
    pub const HEIGHT: u32 = 0x08;
    pub const TEXTURE: u32 = 0x0c;
}

/// The fields of a meter icon's `cTextureElement` the quads use: the shape handle (a sign-extended
/// word) and the UV rectangle.
pub(crate) struct TexRect {
    pub handle: u64,
    pub u0: FpuF32,
    pub u1: FpuF32,
    pub v0: FpuF32,
    pub v1: FpuF32,
}

pub(crate) fn tex_rect(c: &mut Cpu, texture: u32) -> TexRect {
    read_texture_element(c, texture, |e| TexRect {
        handle: e.source_shape as i64 as u64,
        u0: FpuF32(e.left.to_bits()),
        u1: FpuF32(e.right.to_bits()),
        v0: FpuF32(e.top.to_bits()),
        v1: FpuF32(e.bottom.to_bits()),
    })
}

/// The meter-enabled flag (`gp - 0x994`); `PROGRESS_RESET` (`gp - 0x990`) hides the HUD.
const METER_ENABLED: i32 = -0x994;
const RENDERER_GLOBAL: i32 = -0x854;
/// The graphics manager's vtable pointer and its render-state stack pointer.
const RENDERER_VTABLE: u32 = 0x10d8;
const RENDERER_STATE: u32 = 0xe84;
/// The default render-state record (0x14 bytes) in the game image.
const DEFAULT_RENDER_STATE: u32 = 0x0050_1420;
const PERCENT_FORMAT: u32 = 0x004a_2690;
const METER_TEXTURE: u32 = 0x004f_f1a0;
const DRAW_TEXT_CENTERED: u32 = 0x0039_2908;
/// The percentage text's colour and shadow colour (four floats each), initialised on first use
/// behind the flags `gp + 0x1dc4` and `gp + 0x1dc8`; its scale (two floats at `gp + 0x1dd0`,
/// flag `gp + 0x1dd8`).
const TEXT_COLOUR: u32 = 0x004c_6868;
const TEXT_SHADOW_COLOUR: u32 = 0x004c_6878;
const TEXT_COLOUR_READY: i32 = 0x1dc4;
const TEXT_SHADOW_READY: i32 = 0x1dc8;
const TEXT_SCALE_READY: i32 = 0x1dd8;
const TEXT_SCALE: i32 = 0x1dd0;
/// The HUD flags word whose bit 9 can hide the type-1 course markers.
const SHOW_FLAGS: u32 = 0x0053_08d0;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const HUNDRED: FpuF32 = FpuF32(0x42c8_0000);
const TWENTY: FpuF32 = FpuF32(0x41a0_0000);
const TWO_THOUSAND: FpuF32 = FpuF32(0x44fa_0000);
const NEG_TWO_THOUSAND: FpuF32 = FpuF32(0xc4fa_0000);

/// `lwc1`.
fn fl(c: &mut Cpu, address: u32) -> FpuF32 {
    FpuF32(c.lw(address) as u32)
}

/// `swc1`.
fn fw(c: &mut Cpu, address: u32, value: FpuF32) {
    c.sw(address, value.0 as u64);
}

/// `lwc1 gp+offset` (a `.lit4` constant).
fn gpf(c: &mut Cpu, offset: i32) -> FpuF32 {
    let address = gp_at(c, offset);
    fl(c, address)
}

/// `x` slid with the race HUD's edge (`hud_slide_x`): the meter draws outside the HUD element
/// system, so `HUD_GetElemPos` never sees its `x`. The float is kept bit for bit when unmoved.
fn slid(c: &Cpu, x: FpuF32) -> FpuF32 {
    let before = x.to_f32();
    let after = crate::hud_elements::hud_slide_x(c, before);
    if after != before {
        FpuF32::from_f32(after)
    } else {
        x
    }
}

/// Copy `len` bytes (the old body's `ldl`/`ldr` + `sdl`/`sdr` pairs): all read before any write.
fn copy_bytes(c: &mut Cpu, source: u32, destination: u32, len: u32) {
    let bytes: Vec<u64> = (0..len).map(|i| c.lbu(source.wrapping_add(i))).collect();
    for (i, byte) in bytes.into_iter().enumerate() {
        c.sb(destination.wrapping_add(i as u32), byte);
    }
}

/// Calls virtual slot `slot` (a byte offset into the table at `renderer + 0x10d8`) with `args`
/// after the adjusted receiver.
fn renderer_call(c: &mut Cpu, renderer: u64, slot: u32, args: &[u64]) -> R<u64> {
    let (receiver, target, _) = vslot(c, renderer, RENDERER_VTABLE, slot);
    let mut full = [0u64; 4];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

/// Pushes the meter's render-state record: copy the current record 0x14 bytes up, move the stack
/// pointer there, copy the default template over it and apply the four bit-field edits.
fn push_meter_state(c: &mut Cpu) {
    let renderer = gpw(c, RENDERER_GLOBAL);
    let current = rd(c, renderer, RENDERER_STATE);
    let next = addi(current, 0x14);
    copy_bytes(c, current as u32, next as u32, 0x14);
    wr(c, renderer, RENDERER_STATE, next);
    let renderer = gpw(c, RENDERER_GLOBAL);
    let top = rd(c, renderer, RENDERER_STATE);
    copy_bytes(c, DEFAULT_RENDER_STATE, top as u32, 0x14);
    let renderer = gpw(c, RENDERER_GLOBAL);
    let edit = |c: &mut Cpu, keep: u32, set: u32| {
        let record = rd(c, renderer, RENDERER_STATE);
        let word = c.lw(at(record, 4)) as u32;
        c.sw(at(record, 4), ((word & keep) | set) as u64);
    };
    edit(c, 0xfe7f_ffff, 0x0100_0000);
    edit(c, 0xffcf_ffff, 0);
    edit(c, 0xfff0_0fff, 0x0001_4000);
    edit(c, 0xffff_ff83, 0x14);
}

/// One corner of a meter quad: texture coordinates and screen position.
#[derive(Clone, Copy)]
struct Corner {
    u: FpuF32,
    v: FpuF32,
    x: FpuF32,
    y: FpuF32,
}

/// The four corners of a strip: left-top, right-top, left-bottom, right-bottom (`ya`/`va` above
/// `yb`/`vb`).
fn corners(
    (u0, u1): (FpuF32, FpuF32),
    (va, vb): (FpuF32, FpuF32),
    (x0, x1): (FpuF32, FpuF32),
    (ya, yb): (FpuF32, FpuF32),
) -> [Corner; 4] {
    let corner = |u, v, x, y| Corner { u, v, x, y };
    [
        corner(u0, va, x0, ya),
        corner(u1, va, x1, ya),
        corner(u0, vb, x0, yb),
        corner(u1, vb, x1, yb),
    ]
}

/// A meter strip: the vertices (0x30 bytes each: u, v, 1.0, colour bytes `rgb` and alpha 0x80,
/// position, 0.0, 1.0) are lent below `sp` for the draw call; sets the state's primitive field
/// to `prim` and its texture handle to `handle`, then calls `PS2GraphicsMan::DrawPrims`
/// (vtable slot `0x238`) as `(4, vertices, 0)`.
fn draw_meter_quad(
    c: &mut Cpu,
    prim: u32,
    rgb: [u32; 3],
    handle: u64,
    quad: [Corner; 4],
) -> R<u64> {
    lend(c, 0xc0, |c, buffer| {
        for (k, corner) in quad.iter().enumerate() {
            let vertex = buffer.wrapping_add(0x30 * k as u32);
            c.sw(vertex, corner.u.0 as u64);
            c.sw(vertex.wrapping_add(4), corner.v.0 as u64);
            c.sw(vertex.wrapping_add(8), FpuF32::ONE.0 as u64);
            c.sw(vertex.wrapping_add(0x10), rgb[0] as u64);
            c.sw(vertex.wrapping_add(0x14), rgb[1] as u64);
            c.sw(vertex.wrapping_add(0x18), rgb[2] as u64);
            c.sw(vertex.wrapping_add(0x1c), 0x80);
            c.sw(vertex.wrapping_add(0x20), corner.x.0 as u64);
            c.sw(vertex.wrapping_add(0x24), corner.y.0 as u64);
            c.sw(vertex.wrapping_add(0x28), 0);
            c.sw(vertex.wrapping_add(0x2c), FpuF32::ONE.0 as u64);
        }
        let renderer = gpw(c, RENDERER_GLOBAL);
        let state = rd(c, renderer, RENDERER_STATE);
        let word = c.lw(at(state, 8)) as u32;
        c.sw(at(state, 8), ((word & 0xffff_fc1f) | (prim << 5)) as u64);
        let state = rd(c, renderer, RENDERER_STATE);
        c.sh(at(state, 0x10), handle);
        let renderer = gpw(c, RENDERER_GLOBAL);
        renderer_call(c, renderer, 0x238, &[4, sx(buffer), 0])
    })
}

/// The rider's racer slot: virtual `getAIIndex` (slot `0x38`/`0x3c`) of the being at `rider+0x6c0`.
fn meter_rider_slot(c: &mut Cpu, rider: u64) -> R<u64> {
    let being = addi(rider, 0x6c0);
    let (receiver, target, _) = vslot(c, being, 0, 0x38);
    call(c, target, &[receiver])
}

/// Whether the being of the rider pointer `rider` is human: virtual slot `0x40`/`0x44`.
fn meter_rider_is_human(c: &mut Cpu, rider: u64) -> R<u64> {
    let being = addi(rider, 0x6c0);
    let (receiver, target, _) = vslot(c, being, 0, 0x40);
    call(c, target, &[receiver])
}

/// Slews the six displayed offsets towards each racer's distance from the player's position
/// (clamped to +-2000, limited to the `.lit4` step per call). The offsets are invalid when the
/// player slot changed since the last draw; every racer below `count` ends valid.
fn meter_slew_rows(c: &mut Cpu, this: u64, me: u64, count: u64, my_pos: FpuF32) {
    let neg_step = gpf(c, -0x54ec);
    for i in 0..6u32 {
        let row = RACE_RECORDS.wrapping_add(RECORD_SIZE * i);
        if meter_last_rider(c, this) != me {
            c.sw(row.wrapping_add(racer_row::VALID), 0);
        }
        if (i as i64) < (count as i64) {
            let mut value = fl(c, row.wrapping_add(racer_row::POS)) - my_pos;
            if value.lt(NEG_TWO_THOUSAND) {
                value = NEG_TWO_THOUSAND;
            } else if TWO_THOUSAND.lt(value) {
                value = TWO_THOUSAND;
            }
            let shown = row.wrapping_add(racer_row::SHOWN);
            if c.lw(row.wrapping_add(racer_row::VALID)) != 0 {
                let before = fl(c, shown);
                let step = gpf(c, -0x54e8);
                let difference = value - before;
                if step.lt(difference) {
                    value = before + step;
                } else if difference.lt(neg_step) {
                    value = before - step;
                }
            }
            fw(c, shown, value);
            c.sw(row.wrapping_add(racer_row::VALID), 1);
        }
    }
}

/// First use of the percentage text's statics: white colour, red-with-zero-alpha shadow colour
/// and a 2.0 x 2.0 scale, each behind its own flag.
fn meter_init_text_statics(c: &mut Cpu) {
    let ready = gp_at(c, TEXT_COLOUR_READY);
    if c.lw(ready) == 0 {
        for word in 0..4 {
            fw(c, TEXT_COLOUR + 4 * word, FpuF32::ONE);
        }
        c.sw(ready, 1);
    }
    let ready = gp_at(c, TEXT_SHADOW_READY);
    if c.lw(ready) == 0 {
        fw(c, TEXT_SHADOW_COLOUR, FpuF32::ONE);
        c.sw(ready, 1);
        for word in 1..4 {
            c.sw(TEXT_SHADOW_COLOUR + 4 * word, 0);
        }
    }
    let ready = gp_at(c, TEXT_SCALE_READY);
    if c.lw(ready) == 0 {
        let two = FpuF32(0x4000_0000);
        c.sw(ready, 1);
        let scale = gp_at(c, TEXT_SCALE);
        fw(c, scale + 4, two);
        fw(c, scale, two);
    }
}

/// Draws "N%" (the rounded course fraction) centred at the HUD's text position with the HUD
/// font: colour, shadow colour and offset set, the font's scale at 0.6667 of its base and back to
/// 1.0 afterwards, primitive 10. The text is formatted by the owned `sprintf` and lent to the
/// draw call below `sp`.
fn meter_draw_percent(c: &mut Cpu, this: u64, fraction: FpuF32) -> R<()> {
    let percent = (fraction * HUNDRED + HALF).to_i32();
    let text = sprintf_guest_format(c, PERCENT_FORMAT, &[Arg::Int(sx(percent as u32))]);
    let font = gpw(c, METER_FONT);
    let font_addr = font as u32;
    let shrink = gpf(c, -0x54dc);
    let colour: [u32; 4] = std::array::from_fn(|i| c.lw(TEXT_COLOUR + 4 * i as u32) as u32);
    let shadow_colour: [u32; 4] =
        std::array::from_fn(|i| c.lw(TEXT_SHADOW_COLOUR + 4 * i as u32) as u32);
    let offset_address = gp_at(c, TEXT_SCALE);
    let offset: [u32; 2] = std::array::from_fn(|i| c.lw(offset_address + 4 * i as u32) as u32);
    with_font(c, font_addr, |f| {
        f.color = colour.map(f32::from_bits);
        let scale = [
            FpuF32(f.base_scale[0].to_bits()) * shrink,
            FpuF32(f.base_scale[1].to_bits()) * shrink,
        ];
        f.scale = [f32::from_bits(scale[0].0), f32::from_bits(scale[1].0)];
        f.shadow_color = shadow_colour.map(f32::from_bits);
        f.shadow_offset = offset.map(f32::from_bits);
    });
    let renderer = gpw(c, RENDERER_GLOBAL);
    let state = rd(c, renderer, RENDERER_STATE);
    let word = c.lw(at(state, 8)) as u32;
    c.sw(at(state, 8), ((word & 0xffff_fc1f) | 0x140) as u64);
    lend(c, 0x20, |c, buffer| {
        for (i, &byte) in text.iter().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), byte as u64);
        }
        c.sb(buffer.wrapping_add(text.len() as u32), 0);
        let x = meter_f(c, this, meter::TEXT_X);
        let x = slid(c, x);
        let y = meter_f(c, this, meter::TEXT_Y);
        c.f[12] = x.0;
        c.f[13] = y.0;
        call(c, DRAW_TEXT_CENTERED, &[font, sx(buffer)])
    })?;
    let font = gpw(c, METER_FONT);
    with_font(c, font as u32, |f| f.scale = f.base_scale);
    Ok(())
}

/// Arrows at the track's ends for every racer outside the shown window (`lo..=hi`): the arrow
/// icon (entry 4) at the racer's displayed offset, at the bottom row below the window and the top
/// row above it (flipped).
fn meter_draw_arrows(c: &mut Cpu, this: u64, count: u64, lo: FpuF32, hi: FpuF32) -> R<()> {
    let arrow = icon_entry(4);
    let texture = c.lw(arrow.wrapping_add(icon::TEXTURE)) as u32;
    if (count as i64) <= 0 {
        return Ok(());
    }
    for i in 0..count as i64 {
        let row = record_address(i as u64);
        let distance = fl(c, row.wrapping_add(racer_row::DIST));
        if lo.le(distance) && distance.le(hi) {
            continue;
        }
        let step = gpf(c, -0x54d8);
        let tex = tex_rect(c, texture);
        let mut va = tex.v1;
        let shown = fl(c, row.wrapping_add(racer_row::SHOWN));
        let centre = meter_f(c, this, meter::CENTRE_X);
        let centre = slid(c, centre);
        let width = fl(c, arrow.wrapping_add(icon::WIDTH));
        let mut vb = tex.v0;
        let mut y = meter_f(c, this, meter::BOTTOM);
        let half_width = width * HALF;
        let x = centre + (-shown) * step;
        if hi.lt(distance) {
            std::mem::swap(&mut va, &mut vb);
            y = meter_f(c, this, meter::TOP);
        }
        let (u0, u1) = (tex.u0, tex.u1);
        let height = fl(c, arrow.wrapping_add(icon::HEIGHT));
        let quad = corners(
            (u0, u1),
            (va, vb),
            (x - half_width, x + half_width),
            (y, y + height),
        );
        let handle = tex.handle;
        draw_meter_quad(c, 10, [0x80; 3], handle, quad)?;
    }
    Ok(())
}

/// The track: the textured bar (icon 0, primitive 9, +-5.5 wide) from the top of the course
/// (shifted down by `lo` when the window starts before 0) to its end (shifted by what the window
/// shows past the course end), and the red fill (primitive 10, no texture, +-2.75 wide, the
/// bar's texture coordinates) down to the player's fraction.
fn meter_draw_track(
    c: &mut Cpu,
    this: u64,
    course: u64,
    lo: FpuF32,
    hi: FpuF32,
    fraction: FpuF32,
) -> R<()> {
    let length = fl(c, at(course, 0x10));
    let texture = c.lw(METER_TABLE.wrapping_add(icon::TEXTURE)) as u32;
    let mut top = meter_f(c, this, meter::BAR_TOP);
    let mut bottom = meter_f(c, this, meter::BAR_BOTTOM);
    if length.lt(hi) {
        let scale = meter_f(c, this, meter::SCALE);
        bottom = bottom + (hi - length) * scale;
    }
    if lo.lt(FpuF32::ZERO) {
        let scale = meter_f(c, this, meter::SCALE);
        top = top + lo * scale;
    }
    let tex = tex_rect(c, texture);
    let (u0, u1, v0, v1, handle) = (tex.u0, tex.u1, tex.v0, tex.v1, tex.handle);
    let centre = meter_f(c, this, meter::CENTRE_X);
    let centre = slid(c, centre);
    let half = gpf(c, -0x54d4);
    draw_meter_quad(
        c,
        9,
        [0x80; 3],
        handle,
        corners(
            (u0, u1),
            (v0, v1),
            (centre - half, centre + half),
            (top, bottom),
        ),
    )?;
    let centre = meter_f(c, this, meter::CENTRE_X);
    let centre = slid(c, centre);
    let half = gpf(c, -0x54d0);
    let mark = top + (bottom - top) * fraction;
    // The fill reuses the bar's texture coordinates (the old body left them in its vertices).
    draw_meter_quad(
        c,
        10,
        [0x80, 0, 0],
        u64::MAX,
        corners(
            (u0, u1),
            (v0, v1),
            (centre - half, centre + half),
            (top, mark),
        ),
    )?;
    Ok(())
}

/// The icon entry `index` of the meter table.
fn icon_entry(index: u32) -> u32 {
    METER_TABLE.wrapping_add(index << 4)
}

/// An icon centred at `y` with `height`, clipped to the track between `bar_bottom` and `bar_top`
/// by cutting the texture coordinates in proportion (`divisor` is the height the old body
/// divides by). Returns `None` when it is outside the track: `(y0, y1, va, vb)` otherwise.
fn clip_icon(
    top_edge: FpuF32,
    bottom_edge: FpuF32,
    y: FpuF32,
    half_height: FpuF32,
    divisor: FpuF32,
    (va, vb): (FpuF32, FpuF32),
) -> Option<(FpuF32, FpuF32, FpuF32, FpuF32)> {
    // `top_edge` is the track's larger-y end (`BAR_TOP`), `bottom_edge` the smaller (`BAR_BOTTOM`).
    let y0 = y - half_height;
    if top_edge.le(y0) {
        return None;
    }
    let y1 = y + half_height;
    if y1.le(bottom_edge) {
        return None;
    }
    let (mut y0_out, mut y1_out, mut va_out, mut vb_out) = (y0, y1, va, vb);
    if y0.lt(bottom_edge) {
        y0_out = bottom_edge;
        va_out = vb + ((va - vb) * (y1 - bottom_edge)).div(divisor);
    } else if top_edge.lt(y1) {
        y1_out = top_edge;
        vb_out = va + ((vb - va) * (top_edge - y0)).div(divisor);
    }
    Some((y0_out, y1_out, va_out, vb_out))
}

/// One icon per racer inside the window widened by 20 screen units (`lo2..=hi2`): icon 1 for the
/// player (primitive 12), 3 for other humans (13), 2 for the rest (14), the others shifted
/// sideways by their displayed offset.
#[allow(clippy::too_many_arguments)]
fn meter_draw_racers(
    c: &mut Cpu,
    this: u64,
    me: u64,
    list: u64,
    count: u64,
    lo: FpuF32,
    lo2: FpuF32,
    hi2: FpuF32,
) -> R<()> {
    if (count as i64) <= 0 {
        return Ok(());
    }
    for i in 0..count as i64 {
        let row = record_address(i as u64);
        let distance = fl(c, row.wrapping_add(racer_row::DIST));
        if distance.lt(lo2) || hi2.lt(distance) {
            continue;
        }
        let offset = distance - lo;
        let scale = meter_f(c, this, meter::SCALE);
        let bar_top = meter_f(c, this, meter::BAR_TOP);
        let centre = meter_f(c, this, meter::CENTRE_X);
        let mut centre = slid(c, centre);
        let y = bar_top - offset * scale;
        let mut top_edge = bar_top;
        let (prim, entry) = if me == sx(i as u32) {
            (0x0c, 1)
        } else {
            let rider = ai_rider(c, list, i as u64);
            let shown = fl(c, row.wrapping_add(racer_row::SHOWN));
            let side = gpf(c, -0x54cc);
            centre = centre - shown * side;
            let human = meter_rider_is_human(c, rider)?;
            top_edge = meter_f(c, this, meter::BAR_TOP);
            if human == 0 { (0x0e, 2) } else { (0x0d, 3) }
        };
        let icon = icon_entry(entry);
        let height = fl(c, icon.wrapping_add(icon::HEIGHT));
        let texture = c.lw(icon.wrapping_add(icon::TEXTURE)) as u32;
        let half_height = height * HALF;
        let bar_bottom = meter_f(c, this, meter::BAR_BOTTOM);
        let tex = tex_rect(c, texture);
        let (v0, v1) = (tex.v0, tex.v1);
        let Some((y0, y1, va, vb)) = clip_icon(
            top_edge,
            bar_bottom,
            y,
            half_height,
            half_height + half_height,
            (v0, v1),
        ) else {
            continue;
        };
        let (u0, u1) = (tex.u0, tex.u1);
        let half_width = fl(c, icon.wrapping_add(icon::WIDTH)) * HALF;
        let handle = tex.handle;
        draw_meter_quad(
            c,
            prim,
            [0x80; 3],
            handle,
            corners(
                (u0, u1),
                (va, vb),
                (centre - half_width, centre + half_width),
                (y0, y1),
            ),
        )?;
    }
    Ok(())
}

/// One icon (entry `5 + type`, primitive 11) per course marker inside `lo2..=hi2`; type-1
/// markers are hidden when bit 9 of the HUD flags is set and the game holder has `+0x88` set.
fn meter_draw_markers(
    c: &mut Cpu,
    this: u64,
    course: u64,
    markers: u64,
    lo: FpuF32,
    lo2: FpuF32,
    hi2: FpuF32,
) -> R<()> {
    let count = rd(c, course, 8);
    if count == 0 {
        return Ok(());
    }
    let flags = c.lw(SHOW_FLAGS);
    let mut show = true;
    if ((flags as u32 as i32) >> 9) & 1 != 0 {
        let world = gpw(c, APP_GLOBAL);
        let holder = rd(c, world, 0xc0);
        if ssx3_game_base::gamemode::read_game_mode_man(c, holder as u32, |m| m.is_timed_event) != 0
        {
            show = false;
        }
    }
    if (count as i64) <= 0 {
        return Ok(());
    }
    let mut i = 0u32;
    loop {
        let marker = sx((markers as u32).wrapping_add(i << 3));
        let distance = fl(c, at(marker, 4));
        if !distance.lt(lo2) && !hi2.lt(distance) {
            let kind = rd(c, marker, 0) as u32;
            if (kind != 1 || show)
                && let Some((handle, quad)) = marker_quad(c, this, kind, distance, lo)?
            {
                draw_meter_quad(c, 0x0b, [0x80; 3], handle, quad)?;
            }
        }
        i = i.wrapping_add(1);
        let count = rd(c, course, 8);
        if !((sx(i) as i64) < (count as i64)) {
            break;
        }
    }
    Ok(())
}

/// The clipped quad and texture handle of the marker of type `kind` at `distance`, `None` when
/// it is off the track.
fn marker_quad(
    c: &mut Cpu,
    this: u64,
    kind: u32,
    distance: FpuF32,
    lo: FpuF32,
) -> R<Option<(u64, [Corner; 4])>> {
    let offset = distance - lo;
    let scale = meter_f(c, this, meter::SCALE);
    let top_edge = meter_f(c, this, meter::BAR_TOP);
    let icon = icon_entry(5).wrapping_add(kind << 4);
    let y = top_edge - offset * scale;
    let height = fl(c, icon.wrapping_add(icon::HEIGHT));
    let width = fl(c, icon.wrapping_add(icon::WIDTH));
    let half_height = height * HALF;
    let texture = c.lw(icon.wrapping_add(icon::TEXTURE)) as u32;
    let half_width = width * HALF;
    let bar_bottom = meter_f(c, this, meter::BAR_BOTTOM);
    let tex = tex_rect(c, texture);
    let (v0, v1) = (tex.v0, tex.v1);
    let Some((y0, y1, va, vb)) = clip_icon(top_edge, bar_bottom, y, half_height, height, (v0, v1))
    else {
        return Ok(None);
    };
    let (u0, u1) = (tex.u0, tex.u1);
    let centre = meter_f(c, this, meter::CENTRE_X);
    let centre = slid(c, centre);
    let handle = tex.handle;
    Ok(Some((
        handle,
        corners(
            (u0, u1),
            (va, vb),
            (centre - half_width, centre + half_width),
            (y0, y1),
        ),
    )))
}

/// `void cOVStateHUD1P::DrawProgressMeter(this, Rider* player)` (0x20eda0, `ovstatetrophy.cpp`,
/// assembly only in the reference): the race progress meter of the 1P HUD.
///
/// Skipped when the HUD is hidden (`gp-0x990`), the meter is off (`gp-0x994`), there is no
/// player or no meter definition (`gp-0x9a0`). Otherwise it asks the player for its racer slot,
/// slews each racer's displayed offset (table `RACE_RECORDS`), opens a 2D batch on the graphics
/// manager (`gp-0x854`) with a pushed render state, draws the percentage text, an arrow for
/// every racer outside the window (player distance -5000 .. +5000), the track, one icon per
/// racer and per course marker (`gp-0x998`) inside the window widened by 20 screen units, pops
/// the state and ends the batch, and remembers the player slot at `this+0x34`.
///
/// The temporaries of the old body (the vertex array, the position vectors, the text buffer)
/// are Rust values; each strip's vertices are lent below `sp` to the one draw call that reads
/// them and the percentage text, formatted by the owned `sprintf`, to the text draw. Every
/// `x` of the meter's layout is slid with the race HUD's edge (`hud_slide_x`) where the old body
/// did. Returns the `v0` the old body leaves: the early-out words or the final call's answer.
pub fn hud1p_draw_progress_meter(c: &mut Cpu, this: u64, rider: u64) -> R<u64> {
    let hidden = gpw(c, PROGRESS_RESET);
    if hidden != 0 {
        return Ok(hidden);
    }
    if gpw(c, METER_ENABLED) == 0 {
        return Ok(0);
    }
    let markers = gpw(c, PATH_END);
    if rider == 0 {
        return Ok(markers);
    }
    let course = gpw(c, PATH);
    if course == 0 {
        return Ok(markers);
    }
    let me = meter_rider_slot(c, rider)?;
    let world = gpw(c, APP_GLOBAL);
    let race = rd(c, world, 0x84);
    let list = module_ai(c, race);
    let mine = record_address(me);
    let my_dist = fl(c, mine.wrapping_add(racer_row::DIST));
    let my_pos = fl(c, mine.wrapping_add(racer_row::POS));
    let count = ai_rider_count(c, list);
    meter_slew_rows(c, this, me, count, my_pos);

    let renderer = gpw(c, RENDERER_GLOBAL);
    renderer_call(c, renderer, 0xf8, &[])?;
    push_meter_state(c);
    let renderer = gpw(c, RENDERER_GLOBAL);
    renderer_call(c, renderer, 0x110, &[METER_TEXTURE as u64])?;

    let lo = my_dist - gpf(c, -0x54e4);
    let span = gpf(c, -0x54e0);
    let length = fl(c, at(course, 0x10));
    let distance = fl(c, mine.wrapping_add(racer_row::DIST));
    let fraction = distance.div(length);
    let hi = lo + span;
    meter_init_text_statics(c);
    meter_draw_percent(c, this, fraction)?;
    meter_draw_arrows(c, this, count, lo, hi)?;
    meter_draw_track(c, this, course, lo, hi, fraction)?;
    let scale = meter_f(c, this, meter::SCALE);
    let margin = TWENTY.div(scale);
    let hi2 = hi + margin;
    let lo2 = lo - margin;
    meter_draw_racers(c, this, me, list, count, lo, lo2, hi2)?;
    meter_draw_markers(c, this, course, markers, lo, lo2, hi2)?;

    let renderer = gpw(c, RENDERER_GLOBAL);
    let state = rd(c, renderer, RENDERER_STATE);
    wr(c, renderer, RENDERER_STATE, addi(state, -0x14));
    let result = renderer_call(c, renderer, 0x100, &[])?;
    set_meter_last_rider(c, this, me);
    Ok(result)
}
pub fn hud1p_draw_progress_meter_a(c: &mut Cpu) {
    adapt(c, hud1p_draw_progress_meter_a_entry)
}

fn hud1p_draw_progress_meter_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let rider = a.d(1);
    Ok(Out::raw(hud1p_draw_progress_meter(c, this, rider)?))
}

/// Nothing is installed yet: the orchestrator registers the proven entries of `CANDIDATES` after
/// qualification.
/// RaceProgress_ResetRider called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_race_progress_reset_rider_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002105b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(race_progress_reset_rider_a)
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
        let index = ssx3_ee_rt::cpu::sx(x0);
        let value = race_progress_reset_rider(c, index);
        c.g[V0][0] = value;
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_1148, charselect_init_a, "cFEStateCharSelect_Init"),
    (
        0x0018_1238,
        charselect_shutdown_a,
        "cFEStateCharSelect_Shutdown",
    ),
    (
        0x0018_1308,
        charselect_on_activate_a,
        "cFEStateCharSelect_OnActivate",
    ),
    (
        0x0018_1420,
        charselect_update_a,
        "cFEStateCharSelect_Update",
    ),
    (
        0x0018_1620,
        charselect_on_widget_created_a,
        "cFEStateCharSelect_OnWidgetCreated",
    ),
    (
        0x0018_eb40,
        select_profile_on_widget_action_a,
        "FEScreenSelectProfile_OnWidgetAction",
    ),
    (
        0x001f_4218,
        lodge_rider_detail_on_widget_created_a,
        "cFEStateLodgeRiderDetail_OnWidgetCreated",
    ),
    (
        0x0020_eb50,
        hud1p_load_meter_assets_a,
        "cOVStateHUD1P_LoadMeterAssets",
    ),
    (
        0x0020_ed20,
        hud1p_update_race_progress_a,
        "cOVStateHUD1P_UpdateRaceProgress",
    ),
    (
        0x0021_05b0,
        race_progress_reset_rider_a,
        "RaceProgress_ResetRider",
    ),
    (
        0x0021_05d0,
        race_progress_set_path_data_a,
        "RaceProgress_SetPathData",
    ),
    (
        0x0021_0608,
        race_progress_clear_path_data_a,
        "RaceProgress_ClearPathData",
    ),
    (
        0x0021_0618,
        race_progress_update_rider_a,
        "RaceProgress_UpdateRider",
    ),
    (
        0x0021_0820,
        race_progress_project_rider_a,
        "RaceProgress_ProjectRider",
    ),
    (
        0x0021_08f8,
        race_progress_reset_all_a,
        "RaceProgress_ResetAll",
    ),
    (0x0021_2138, autosave_ctor_a, "OVScreenAutosave_ctor"),
    (0x0021_2198, autosave_init_a, "OVScreenAutosave_Init"),
    (0x0021_2208, autosave_update_a, "OVScreenAutosave_Update"),
    (
        0x0021_22e0,
        autosave_handle_input_a,
        "OVScreenAutosave_HandleInput",
    ),
    (0x0021_22e8, autosave_v26_a, "OVScreenAutosave_v26"),
    (
        0x0021_2360,
        autosave_update_icon_a,
        "OVScreenAutosave_UpdateIcon",
    ),
    (0x0021_24c8, autosave_v33_a, "OVScreenAutosave_v33"),
    (
        0x0021_2508,
        autosave_shutdown_a,
        "OVScreenAutosave_Shutdown",
    ),
    (0x0022_2280, autosave_dtor_a, "OVScreenAutosave_dtor"),
    (
        0x0022_22a8,
        autosave_nop_a,
        "OVScreenAutosave_OnWidgetAction",
    ),
    (0x0022_22b0, autosave_nop_a, "OVScreenAutosave_v37"),
    (0x0022_22b8, autosave_ctor_2_a, "OVScreenAutosave_ctor_2"),
    (
        0x0020_eda0,
        hud1p_draw_progress_meter_a,
        "cOVStateHUD1P_DrawProgressMeter",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x0018_1148, charselect_init_a, "cFEStateCharSelect_Init"),
    (
        0x0018_1238,
        charselect_shutdown_a,
        "cFEStateCharSelect_Shutdown",
    ),
    (
        0x0018_1308,
        charselect_on_activate_a,
        "cFEStateCharSelect_OnActivate",
    ),
    (
        0x0018_1420,
        charselect_update_a,
        "cFEStateCharSelect_Update",
    ),
    (
        0x0018_1620,
        charselect_on_widget_created_a,
        "cFEStateCharSelect_OnWidgetCreated",
    ),
    (
        0x0018_eb40,
        select_profile_on_widget_action_a,
        "FEScreenSelectProfile_OnWidgetAction",
    ),
    (
        0x001f_4218,
        lodge_rider_detail_on_widget_created_a,
        "cFEStateLodgeRiderDetail_OnWidgetCreated",
    ),
    (
        0x0020_eb50,
        hud1p_load_meter_assets_a,
        "cOVStateHUD1P_LoadMeterAssets",
    ),
    (
        0x0020_ed20,
        hud1p_update_race_progress_a,
        "cOVStateHUD1P_UpdateRaceProgress",
    ),
    (
        0x0021_05b0,
        race_progress_reset_rider_a,
        "RaceProgress_ResetRider",
    ),
    (
        0x0021_05d0,
        race_progress_set_path_data_a,
        "RaceProgress_SetPathData",
    ),
    (
        0x0021_0608,
        race_progress_clear_path_data_a,
        "RaceProgress_ClearPathData",
    ),
    (
        0x0021_0618,
        race_progress_update_rider_a,
        "RaceProgress_UpdateRider",
    ),
    (
        0x0021_0820,
        race_progress_project_rider_a,
        "RaceProgress_ProjectRider",
    ),
    (
        0x0021_08f8,
        race_progress_reset_all_a,
        "RaceProgress_ResetAll",
    ),
    (0x0021_2138, autosave_ctor_a, "OVScreenAutosave_ctor"),
    (0x0021_2198, autosave_init_a, "OVScreenAutosave_Init"),
    (0x0021_2208, autosave_update_a, "OVScreenAutosave_Update"),
    (
        0x0021_22e0,
        autosave_handle_input_a,
        "OVScreenAutosave_HandleInput",
    ),
    (0x0021_22e8, autosave_v26_a, "OVScreenAutosave_v26"),
    (
        0x0021_2360,
        autosave_update_icon_a,
        "OVScreenAutosave_UpdateIcon",
    ),
    (0x0021_24c8, autosave_v33_a, "OVScreenAutosave_v33"),
    (
        0x0021_2508,
        autosave_shutdown_a,
        "OVScreenAutosave_Shutdown",
    ),
    (0x0022_2280, autosave_dtor_a, "OVScreenAutosave_dtor"),
    (
        0x0022_22a8,
        autosave_nop_a,
        "OVScreenAutosave_OnWidgetAction",
    ),
    (0x0022_22b0, autosave_nop_a, "OVScreenAutosave_v37"),
    (0x0022_22b8, autosave_ctor_2_a, "OVScreenAutosave_ctor_2"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};

    // This module's private data range, gate word and magic (assignments.json, writer 5).
    const DATA: u32 = 0x0170_0000;
    const GATE: u32 = 0x0170_f000;
    const MAGIC: u32 = 0x4e31_3805;
    const THIS: u32 = DATA;
    const ENGINE_OBJ: u32 = DATA + 0x1000;
    const SCREEN_OBJ: u32 = DATA + 0x1100;
    const FRONT_OBJ: u32 = DATA + 0x1200;
    const LIB_OBJ: u32 = DATA + 0x1300;
    const IFACE_OBJ: u32 = DATA + 0x1400;
    const APP_OBJ: u32 = DATA + 0x1500;
    const MGR_OBJ: u32 = DATA + 0x1600;
    const RES_OBJ: u32 = DATA + 0x1700;
    const FONTS_OBJ: u32 = DATA + 0x1800;
    const LIST_OBJ: u32 = DATA + 0x1900;
    const HOLDER_OBJ: u32 = DATA + 0x1a00;
    const FACTORY_OBJ: u32 = DATA + 0x1b00;
    const PATH_OBJ: u32 = DATA + 0x1c00;
    const SEGMENTS: u32 = DATA + 0x1d00;
    const POSITIONS: u32 = DATA + 0x1e00;
    const KEYBUF: u32 = DATA + 0x1f00;
    const MC_OBJ: u32 = DATA + 0x2000;
    const WIDGETS: u32 = DATA + 0x3000;
    const RIDERS: u32 = DATA + 0x4000;
    const RIDER_OBJS: u32 = DATA + 0x6000;
    const WIDGET_VT: u32 = DATA + 0x9000;
    const IFACE_VT: u32 = DATA + 0x9200;
    const FACTORY_VT: u32 = DATA + 0x9400;
    const SUB_VT: u32 = DATA + 0x9600;
    const ANSWERS: u32 = DATA + 0xa000;
    const COUNT: u32 = DATA + 0xa400;
    const UNWIND_AT: u32 = DATA + 0xa404;
    const SEED: u32 = DATA + 0xa408;
    const ENTRY: u32 = DATA + 0xa40c;
    const FINDS: u32 = DATA + 0xa410;
    const RESULT: u32 = DATA + 0xa418;
    /// Every virtual slot of the fixture's tables points at this hooked, otherwise unused target.
    const VIRT: u32 = 0x0020_0ac0;
    const GAME_GP: u32 = crate::difftest::GAME_GP;

    fn gp_word(offset: i32) -> u32 {
        GAME_GP.wrapping_add(offset as u32)
    }

    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 8)
    }

    /// The test's `map`: every call is compared as it is.
    fn keep(_c: &mut Cpu, _call: &[u64; 7]) -> fakes::Map {
        fakes::Map::Keep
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
            fake_00317670,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_00397cc0,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            fake_0039c870,
            s13,
            OVERRIDE_0039C870,
            f_0039c870__generated,
            0x0039_c870
        ),
        (
            fake_0015e050,
            s01,
            OVERRIDE_0015E050,
            f_0015e050__generated,
            0x0015_e050
        ),
        (
            fake_001a0548,
            s03,
            OVERRIDE_001A0548,
            f_001a0548__generated,
            0x001a_0548
        ),
        (
            fake_0019e538,
            s03,
            OVERRIDE_0019E538,
            f_0019e538__generated,
            0x0019_e538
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
            fake_0039e4a0,
            s13,
            OVERRIDE_0039E4A0,
            f_0039e4a0__generated,
            0x0039_e4a0
        ),
        (
            fake_00147488,
            s01,
            OVERRIDE_00147488,
            f_00147488__generated,
            0x0014_7488
        ),
        (
            fake_0039d860,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            0x0039_d860
        ),
        (
            fake_0039b960,
            s13,
            OVERRIDE_0039B960,
            f_0039b960__generated,
            0x0039_b960
        ),
        (
            fake_001a0508,
            s03,
            OVERRIDE_001A0508,
            f_001a0508__generated,
            0x001a_0508
        ),
        (
            fake_00181ef0,
            s02,
            OVERRIDE_00181EF0,
            f_00181ef0__generated,
            0x0018_1ef0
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
            fake_003a1000,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            0x003a_1000
        ),
        (
            fake_0014eec8,
            s01,
            OVERRIDE_0014EEC8,
            f_0014eec8__generated,
            0x0014_eec8
        ),
        (
            fake_003a0c50,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            fake_0039f400,
            s13,
            OVERRIDE_0039F400,
            f_0039f400__generated,
            0x0039_f400
        ),
        (
            fake_00146e98,
            s01,
            OVERRIDE_00146E98,
            f_00146e98__generated,
            0x0014_6e98
        ),
        (
            fake_00147398,
            s01,
            OVERRIDE_00147398,
            f_00147398__generated,
            0x0014_7398
        ),
        (
            fake_00398380,
            s13,
            OVERRIDE_00398380,
            f_00398380__generated,
            0x0039_8380
        ),
        (
            fake_003983f0,
            s13,
            OVERRIDE_003983F0,
            f_003983f0__generated,
            0x0039_83f0
        ),
        (
            fake_0020ec18,
            s05,
            OVERRIDE_0020EC18,
            f_0020ec18__generated,
            0x0020_ec18
        ),
        (
            fake_00210618,
            s05,
            OVERRIDE_00210618,
            f_00210618__generated,
            0x0021_0618
        ),
        (
            fake_00113128,
            s00,
            OVERRIDE_00113128,
            f_00113128__generated,
            0x0011_3128
        ),
        (
            fake_00210820,
            s05,
            OVERRIDE_00210820,
            f_00210820__generated,
            0x0021_0820
        ),
        (
            fake_002108f8,
            s05,
            OVERRIDE_002108F8,
            f_002108f8__generated,
            0x0021_08f8
        ),
        (
            fake_001d53b0,
            s04,
            OVERRIDE_001D53B0,
            f_001d53b0__generated,
            0x001d_53b0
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
            fake_001d8de0,
            s04,
            OVERRIDE_001D8DE0,
            f_001d8de0__generated,
            0x001d_8de0
        ),
        (
            fake_0020a380,
            s05,
            OVERRIDE_0020A380,
            f_0020a380__generated,
            0x0020_a380
        ),
        (
            fake_0023c898,
            s06,
            OVERRIDE_0023C898,
            f_0023c898__generated,
            0x0023_c898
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
            fake_00397140,
            s13,
            OVERRIDE_00397140,
            f_00397140__generated,
            0x0039_7140
        ),
        (
            fake_0039f718,
            s13,
            OVERRIDE_0039F718,
            f_0039f718__generated,
            0x0039_f718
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
            fake_00230488,
            s06,
            OVERRIDE_00230488,
            f_00230488__generated,
            0x0023_0488
        ),
        (
            fake_00317d70,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            0x0031_7d70
        ),
        (
            fake_00194738,
            s02,
            OVERRIDE_00194738,
            f_00194738__generated,
            0x0019_4738
        ),
        (
            fake_001f3700,
            s04,
            OVERRIDE_001F3700,
            f_001f3700__generated,
            0x001f_3700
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
            fake_00146d98,
            s01,
            OVERRIDE_00146D98,
            f_00146d98__generated,
            0x0014_6d98
        ),
        (
            fake_00232720,
            s06,
            OVERRIDE_00232720,
            f_00232720__generated,
            0x0023_2720
        ),
        (
            fake_00316ef8,
            s10,
            OVERRIDE_00316EF8,
            f_00316ef8__generated,
            0x0031_6ef8
        ),
        (
            fake_virtual,
            s05,
            OVERRIDE_00200AC0,
            f_00200ac0__generated,
            VIRT
        ),
    );

    /// The progress floats the rider-progress callee answers in `f0`.
    const PROGRESS: [f32; 10] = [100.0, 80.0, 40.0, 95.0, 120.0, 55.0, 70.0, 10.0, 0.0, -5.0];

    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        let n = c.bus.read32(COUNT);
        assert!(n < 64, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        let seed = c.bus.read32(SEED);
        let entry = c.bus.read32(ENTRY);
        let hash = if target == STR_HASH {
            sx(crate::ui_boundaries::str_hash(c, a0 as u32))
        } else {
            0
        };
        fakes::fake_call(c, target);
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        match target {
            STR_HASH => answer = hash,
            CREATE_SCREEN => {
                answer = if seed % 3 == 0 {
                    0
                } else {
                    wide(SCREEN_OBJ, seed)
                }
            }
            GET_LIBRARY => answer = wide(LIB_OBJ, seed),
            GET_INTERFACE => answer = wide(IFACE_OBJ, seed),
            GET_PREVIEW => answer = wide(RIDERS, seed),
            MEM_CARD_GET => answer = wide(MC_OBJ, seed),
            FIND_OBJECT => {
                // The first lookup may fail; later ones are dereferenced and always find one.
                let finds = c.bus.read32(FINDS);
                c.bus.write32(FINDS, finds + 1);
                answer = if finds == 0 && answer & 3 == 0 {
                    0
                } else {
                    wide(widget(answer as u32), seed)
                };
            }
            GET_CHARACTER => {
                let order =
                    |c: &mut Cpu, k: u32| c.bus.read8(CHARACTER_ORDER + k) as i8 as i64 as u64;
                answer = match (seed / 3) % 14 {
                    k @ 0..=9 => order(c, k),
                    10 => u64::MAX,
                    11 => 1 << 32 | (order(c, 0) & 0xff),
                    12 => 0x7f,
                    _ => 0x55,
                };
            }
            GET_PLAYER_CHARACTER => {
                answer = [0x80u64, 0xff, 0x1_0000_0085, 0x7f, 0, 5][seed as usize % 6];
            }
            PROJECT_RIDER => c.f[0] = float(seed + (a0 as u32)),
            RIDER_PROGRESS => {
                let k = (seed / 4) as usize + (a0 as u32 >> 4) as usize;
                c.f[0] = PROGRESS[k % PROGRESS.len()].to_bits();
            }
            VIRT => {
                if entry == 0x0021_0820 {
                    answer = match projected_rider(seed) {
                        Some(rider) => wide(rider + 0x110, seed),
                        None => wide(POSITIONS + 16 * (seed % 4), seed),
                    };
                }
            }
            _ => {}
        }
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn fill_table(c: &mut Cpu, base: u32, seed: u32) {
        for slot in (0..0x200u32).step_by(8) {
            let delta = [0i16, 4, -4, 8][((seed + slot / 8) % 4) as usize];
            c.bus.write16(base + slot, delta as u16);
            c.bus.write32(base + slot + 4, VIRT);
        }
    }

    fn fill_random(c: &mut Cpu, rng: &mut difftest::Rng, base: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            c.bus.write32(base + offset, rng.next_u32());
        }
    }

    fn hash_of(c: &mut Cpu, string: u32) -> u64 {
        sx(crate::ui_boundaries::str_hash(c, string))
    }

    /// A float from a short list of finite values (the segment and progress fixtures).
    fn float(seed: u32) -> u32 {
        [0.0f32, 0.5, 1.0, -1.0, 2.5, 10.0, -7.5, 100.0, 33.25, 0.001][seed as usize % 10].to_bits()
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3805_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(FINDS, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(ENTRY, entry);
        c.bus
            .write32(UNWIND_AT, if seed < 16 { u32::MAX } else { seed % 10 });
        for offset in (0..0x400u32).step_by(4) {
            c.bus.write32(difftest::SP - 0x400 + offset, 0);
        }
        // Random contents, then the structure the candidates walk.
        fill_random(c, &mut rng, THIS, 0x1000);
        for object in [
            ENGINE_OBJ,
            SCREEN_OBJ,
            FRONT_OBJ,
            LIB_OBJ,
            IFACE_OBJ,
            APP_OBJ,
            MGR_OBJ,
            RES_OBJ,
            FONTS_OBJ,
            LIST_OBJ,
            HOLDER_OBJ,
            FACTORY_OBJ,
            PATH_OBJ,
        ] {
            fill_random(c, &mut rng, object, 0x100);
        }
        fill_random(c, &mut rng, MC_OBJ, 0x700);
        fill_random(c, &mut rng, WIDGETS, 0x800);
        fill_random(c, &mut rng, RIDERS, 0x1000);
        fill_random(c, &mut rng, RIDER_OBJS, 0x2000);
        fill_table(c, WIDGET_VT, seed);
        fill_table(c, IFACE_VT, seed + 1);
        fill_table(c, FACTORY_VT, seed + 2);
        fill_table(c, SUB_VT, seed + 3);
        for k in 0..8 {
            c.bus.write32(widget(k) + 8, WIDGET_VT);
        }
        for n in 0..64u32 {
            let value: u64 = match rng.next_u32() % 10 {
                0 | 1 => 0,
                2 => 1,
                3 => 2,
                4 | 5 => widget(rng.next_u32()) as u64,
                6 => wide(
                    [THIS, ENGINE_OBJ, FRONT_OBJ][(rng.next_u32() % 3) as usize],
                    rng.next_u32(),
                ),
                7 => 0x18,
                8 => u64::MAX,
                _ => 0x1_0000_0000 | rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        // The common structure: the state object, its engine and screen, the application, its
        // front end and module, the rider list.
        c.bus.write32(THIS + ENGINE, ENGINE_OBJ);
        c.bus.write32(THIS + SCREEN, SCREEN_OBJ);
        c.bus.write32(gp_word(APP_GLOBAL), APP_OBJ);
        c.bus.write32(APP_OBJ + APP_FRONT_END, FRONT_OBJ);
        c.bus.write32(APP_OBJ + 0x84, MGR_OBJ);
        c.bus.write32(MGR_OBJ + 0x48, RES_OBJ);
        c.bus.write32(MGR_OBJ + 0xc, LIST_OBJ);
        c.bus.write32(RES_OBJ + 8, FONTS_OBJ);
        c.bus.write32(IFACE_OBJ + 0xc, IFACE_VT);
        for i in 0..4u32 {
            c.bus
                .write32(LIST_OBJ + 0x28 + 4 * i, RIDER_OBJS + 0x800 * i);
            c.bus.write32(RIDER_OBJS + 0x800 * i + 0x6c0, SUB_VT);
        }
        c.bus.write32(HOLDER_OBJ, FACTORY_OBJ);
        c.bus.write32(FACTORY_OBJ + 4, FACTORY_VT);
        c.bus.write8(
            THIS + PLAYER,
            [0u8, 1, 0x80, 0xff, 5][(seed / 5 % 5) as usize],
        );
        c.bus
            .write8(GAME_PATH, [0u8, 1, 2, 0xff][(seed / 7 % 4) as usize]);
        prep(c, seed, entry, &mut rng);
        // `RaceProgress_ProjectRider`: on these seeds the getter answers the rider's own
        // position, the rider typed (its block made wrong), as in a race.
        if entry == 0x0021_0820
            && let Some(rider) = projected_rider(seed)
        {
            for w in 0..4u32 {
                c.bus.write32(rider + 0x110 + 4 * w, rng.next_u32());
            }
            difftest::adopt_stale::<ssx3_game_base::race::Rider>(c, rider);
        }
    }

    /// The rider whose own position `RaceProgress_ProjectRider`'s getter answers on `seed` (the
    /// fixture's `index` argument, `[0, 1, 2, 3, 5, 2, 1, 0][seed % 8]`), on every other group of
    /// eight seeds; none for index 5 (a word past the four laid-out riders).
    fn projected_rider(seed: u32) -> Option<u32> {
        let index = [0u32, 1, 2, 3, 5, 2, 1, 0][(seed % 8) as usize];
        ((seed / 8) % 2 == 1 && index < 4).then(|| RIDER_OBJS + 0x800 * index)
    }

    /// The per-entry fields and registers.
    fn prep(c: &mut Cpu, seed: u32, entry: u32, rng: &mut difftest::Rng) {
        let mut a0 = wide(THIS, seed);
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        let (mut a1, mut a2, a3) = (random, random.rotate_left(17), random.rotate_left(33));
        let flags = [0u64, 1, 2, 3, 0x1_0000_0001, u64::MAX][seed as usize % 6];
        match entry {
            // Init: a failing or succeeding screen creation (the fake), a random field of view.
            0x0018_1148 => {
                c.bus.write32(gp_word(-0x5a28), rng.next_u32());
            }
            // Shutdown: no front end, every game path byte, every player byte.
            0x0018_1238 => {
                c.bus.write32(
                    APP_OBJ + APP_FRONT_END,
                    if seed % 4 == 0 { 0 } else { FRONT_OBJ },
                );
            }
            // OnActivate: every character-table index, noncanonical and unmatched ids.
            0x0018_1308 => {
                a1 = wide(0x8754_3210, seed + 1);
            }
            0x0018_1420 => {}
            // OnWidgetCreated: the flag widget, both title paths, the multiplayer widget with
            // each player, the ten digit keys and an unknown name.
            0x0018_1620 => {
                // The digit key template (`"0"`, NUL-terminated): the old body copies its two
                // bytes and replaces the digit; a suffix of hash bytes halts the typed side.
                difftest::put_c_str(c, la(0x004a_0000, 0x13a0), "0");
                let kind = seed % 18;
                let hash = match kind {
                    0 => hash_of(c, la(0x0046_0000, -0x29f0)),
                    1 | 2 => hash_of(c, la(0x0046_0000, -0x29e0)),
                    3..=6 => hash_of(c, la(0x0046_0000, -0x29c8)),
                    7..=16 => {
                        c.bus.write8(KEYBUF, 0x30 + (kind - 7) as u8);
                        c.bus.write8(KEYBUF + 1, 0);
                        hash_of(c, KEYBUF)
                    }
                    _ => sx(rng.next_u32()),
                };
                c.bus.write32(widget(0) + WIDGET_HASH, hash as u32);
                c.bus.write8(
                    GAME_PATH,
                    match kind {
                        1 | 4 | 5 | 6 => 2,
                        2 => [0u8, 1, 3, 0xff][(seed / 18 % 4) as usize],
                        3 => 1,
                        _ => (seed / 18 % 3) as u8,
                    },
                );
                c.bus.write8(
                    THIS + PLAYER,
                    match kind {
                        4 => 0,
                        5 => 1,
                        6 => 0x80,
                        _ => rng.next_u32() as u8,
                    },
                );
                a1 = wide(widget(0), seed + 1);
            }
            // SelectProfile OnWidgetAction: every event, a null widget, wide events.
            0x0018_eb40 => {
                c.bus.write32(THIS + ENGINE, HOLDER_OBJ);
                a1 = if seed % 11 == 10 {
                    0
                } else {
                    wide(widget(seed), seed + 1)
                };
                a2 = [1u64, 2, 3, 4, 5, 6, 7, 0, 0x1_0000_0002, u64::MAX, 5, 6][seed as usize % 12];
            }
            // Lodge rider detail: each of the seven keys, the character key, unknown names.
            0x001f_4218 => {
                let kind = seed % 10;
                let hash = match kind {
                    0..=6 => hash_of(
                        c,
                        la(
                            0x0047_0000,
                            [
                                -0x10b0, -0x10a0, -0x1090, -0x1080, -0x1070, -0x1060, -0x1050,
                            ][kind as usize],
                        ),
                    ),
                    7 => hash_of(c, la(0x0047_0000, -0x1040)),
                    _ => sx(rng.next_u32()),
                };
                c.bus.write32(widget(0) + WIDGET_HASH, hash as u32);
                a1 = wide(widget(0), seed + 1);
            }
            // LoadMeterAssets: assets loaded or not.
            0x0020_eb50 => {
                c.bus.write32(gp_word(METERS_LOADED), (seed % 2) as u32);
                a0 = random;
            }
            // UpdateRaceProgress: no path, riders 0..4 (and a count changing under the loop).
            0x0020_ed20 => {
                let path = if seed % 5 == 0 { 0 } else { PATH_OBJ };
                c.bus.write32(gp_word(PATH), path);
                c.bus.write32(
                    LIST_OBJ + 0x78,
                    [0u32, 1, 2, 3, 4, 0xffff_ffff, 0x8000_0000, 2][(seed / 5 % 8) as usize],
                );
                a0 = random;
            }
            // ResetRider: record indices around the table, noncanonical upper halves.
            0x0021_05b0 => {
                a0 = (random & 0xffff_ffff_0000_0000)
                    | [0u64, 1, 2, 3, 4, 5, 0xffff_ffff, 7, 0xffff_fffe][seed as usize % 9];
            }
            // SetPathData: the path words, the reset callee.
            0x0021_05d0 => {
                c.bus.write32(PATH_OBJ + 4, 0x40 + 4 * (seed % 5));
                c.bus.write32(PATH_OBJ + 0xc, 0x80 + 8 * (seed % 7));
                a0 = wide(PATH_OBJ, seed);
            }
            0x0021_0608 | 0x0021_08f8 => {
                for r in 0..6u32 {
                    for w in 0..6u32 {
                        c.bus
                            .write32(RACE_RECORDS + 0x18 * r + 4 * w, rng.next_u32());
                    }
                }
            }
            // UpdateRider and ProjectRider: records, segments, path, rider list.
            0x0021_0618 | 0x0021_0820 => {
                let project = entry == 0x0021_0820;
                c.bus.write32(
                    gp_word(PATH),
                    if seed % 9 == 0 && !project {
                        0
                    } else {
                        PATH_OBJ
                    },
                );
                c.bus.write32(gp_word(PATH_SEGMENTS), SEGMENTS);
                c.bus.write32(PATH_OBJ, 5);
                c.bus.write32(PATH_OBJ + 0x10, 100.0f32.to_bits());
                c.bus.write32(
                    gp_word(-0x54ac),
                    [0.5f32, 3.0, 20.0][(seed % 3) as usize].to_bits(),
                );
                for k in 0..5u32 {
                    let entry_at = SEGMENTS + 0x14 * k;
                    for w in 0..4u32 {
                        let bits = if project {
                            rng.next_u32()
                        } else {
                            float(seed / 3 + k + w)
                        };
                        c.bus.write32(entry_at + 4 * w, bits);
                    }
                    c.bus.write32(entry_at + 0x10, (10.0 * k as f32).to_bits());
                }
                for r in 0..6u32 {
                    let record = RACE_RECORDS + 0x18 * r;
                    c.bus
                        .write32(record, [0u32, 1, 0, 0, 1][((seed / 2 + r) % 5) as usize]);
                    c.bus.write32(record + 4, (seed / 5 + r) % 5);
                    c.bus.write32(record + 8, float(seed + r * 3));
                    c.bus.write32(record + 0xc, rng.next_u32());
                    c.bus.write32(record + 0x14, rng.next_u32());
                }
                for p in 0..4u32 {
                    for w in 0..4u32 {
                        c.bus.write32(POSITIONS + 16 * p + 4 * w, rng.next_u32());
                    }
                }
                c.bus.write32(
                    LIST_OBJ + 0x78,
                    [0u32, 1, 2, 3, 4, 2, 3][(seed / 4 % 7) as usize],
                );
                a0 = [0u64, 1, 2, 3, 5, 2, 1, 0x1_0000_0000][seed as usize % 8];
            }
            // Autosave constructors and destructors: random incoming lanes.
            0x0021_2138 | 0x0021_2198 | 0x0022_2280 | 0x0022_22b8 => {
                a1 = flags;
            }
            // Autosave Update: states 0, 1, 3 (every slot flag), 6, others.
            0x0021_2208 => {
                let state = [1u32, 1, 3, 3, 3, 3, 0, 6, 0xffff_ffff, 4][(seed % 10) as usize];
                c.bus.write32(THIS + 0x1c0, state);
                c.bus
                    .write32(THIS + 0x1a8, if seed % 2 == 0 { 0 } else { 5 });
                let index = [0u32, 1, 2, 3, 0xffff_ffff][(seed / 10 % 5) as usize];
                c.bus.write32(MC_OBJ + 0x428, index);
                let slot = MC_OBJ.wrapping_add(index.wrapping_mul(0xe0));
                c.bus.write32(slot + 0x350, (seed >> 3) & 1);
                c.bus.write32(slot + 0x344, (seed >> 4) & 1);
                c.bus.write32(slot + 0x348, (seed >> 5) & 1);
            }
            0x0021_22e0 | 0x0022_22a8 | 0x0022_22b0 => {}
            // v26: states 0 and 6 hide the icon, others update it.
            0x0021_22e8 => {
                c.bus.write32(
                    THIS + 0x1c0,
                    [0u32, 6, 1, 2, 3, 0xffff_fff0][(seed % 6) as usize],
                );
            }
            // UpdateIcon: changed or unchanged operation, saving or idle, states.
            0x0021_2360 => {
                let operation = if seed % 3 == 0 { 0 } else { 7 };
                c.bus.write32(THIS + 0x1a8, operation);
                c.bus
                    .write32(THIS + 0x230, if seed % 4 == 1 { operation } else { 9 });
                c.bus
                    .write32(THIS + 0x1c0, [6u32, 1, 6, 2][(seed / 4 % 4) as usize]);
            }
            0x0021_24c8 => {
                c.bus
                    .write32(THIS + 0x1ac, [0u32, 1, 0xffff_ffff][(seed % 3) as usize]);
            }
            // Shutdown: every end state, wide incoming lanes forwarded to the card shutdown.
            0x0021_2508 => {
                c.bus.write32(
                    THIS + 0x22c,
                    [1u32, 6, 7, 0, 2, 0xffff_ffff, 3][(seed % 7) as usize],
                );
            }
            _ => {}
        }
        c.g[A0][0] = a0;
        c.g[A1][0] = a1;
        c.g[A2][0] = a2;
        c.g[A3][0] = a3;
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

    // Branch coverage per candidate: the fixture picks the widget names, states, flags, indices
    // and the callee answers (zero, one, pointers, wide and negative words) from the seed; calls
    // unwind at seed-chosen indices from seed 16 on. `f0` is compared only where the old body
    // leaves a result there (the rider projection); the other bodies leave it alone.
    boundary_test!(
        charselect_init_boundary,
        0x0018_1148,
        ssx3_game_base::difftest::fakes::deleted_body,
        charselect_init_a,
        48
    );
    boundary_test!(
        charselect_shutdown_boundary,
        0x0018_1238,
        ssx3_game_base::difftest::fakes::deleted_body,
        charselect_shutdown_a,
        64
    );
    boundary_test!(
        charselect_on_activate_boundary,
        0x0018_1308,
        ssx3_game_base::difftest::fakes::deleted_body,
        charselect_on_activate_a,
        84
    );
    boundary_test!(
        charselect_update_boundary,
        0x0018_1420,
        ssx3_game_base::difftest::fakes::deleted_body,
        charselect_update_a,
        24
    );
    boundary_test!(
        charselect_on_widget_created_boundary,
        0x0018_1620,
        ssx3_game_base::difftest::fakes::deleted_body,
        charselect_on_widget_created_a,
        90
    );
    boundary_test!(
        select_profile_on_widget_action_boundary,
        0x0018_eb40,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_profile_on_widget_action_a,
        72
    );
    boundary_test!(
        lodge_rider_detail_on_widget_created_boundary,
        0x001f_4218,
        ssx3_game_base::difftest::fakes::deleted_body,
        lodge_rider_detail_on_widget_created_a,
        60
    );
    boundary_test!(
        hud1p_load_meter_assets_boundary,
        0x0020_eb50,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud1p_load_meter_assets_a,
        32
    );
    boundary_test!(
        hud1p_update_race_progress_boundary,
        0x0020_ed20,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud1p_update_race_progress_a,
        80
    );
    boundary_test!(
        race_progress_reset_rider_boundary,
        0x0021_05b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        race_progress_reset_rider_a,
        36
    );
    boundary_test!(
        race_progress_set_path_data_boundary,
        0x0021_05d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        race_progress_set_path_data_a,
        32
    );
    boundary_test!(
        race_progress_clear_path_data_boundary,
        0x0021_0608,
        ssx3_game_base::difftest::fakes::deleted_body,
        race_progress_clear_path_data_a,
        8
    );
    boundary_test!(
        race_progress_update_rider_boundary,
        0x0021_0618,
        ssx3_game_base::difftest::fakes::deleted_body,
        race_progress_update_rider_a,
        180
    );
    #[test]
    fn race_progress_project_rider_boundary() {
        // The projection's `f0` result is compared too.
        fn new(c: &mut Cpu) {
            race_progress_project_rider_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
            c.bus.write32(RESULT + 8, c.f[0]);
        }
        fakes::boundary_mapped(new, 64, &|c, seed| setup(c, seed, 0x0021_0820), keep, &[]);
    }
    boundary_test!(
        race_progress_reset_all_boundary,
        0x0021_08f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        race_progress_reset_all_a,
        8
    );
    boundary_test!(
        autosave_ctor_boundary,
        0x0021_2138,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_ctor_a,
        24
    );
    boundary_test!(
        autosave_init_boundary,
        0x0021_2198,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_init_a,
        32
    );
    boundary_test!(
        autosave_update_boundary,
        0x0021_2208,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_update_a,
        100
    );
    boundary_test!(
        autosave_handle_input_boundary,
        0x0021_22e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_handle_input_a,
        8
    );
    boundary_test!(
        autosave_v26_boundary,
        0x0021_22e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_v26_a,
        36
    );
    boundary_test!(
        autosave_update_icon_boundary,
        0x0021_2360,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_update_icon_a,
        96
    );
    boundary_test!(
        autosave_v33_boundary,
        0x0021_24c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_v33_a,
        24
    );
    boundary_test!(
        autosave_shutdown_boundary,
        0x0021_2508,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_shutdown_a,
        84
    );
    boundary_test!(
        autosave_dtor_boundary,
        0x0022_2280,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_dtor_a,
        24
    );
    boundary_test!(
        autosave_on_widget_action_boundary,
        0x0022_22a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_nop_a,
        8
    );
    boundary_test!(
        autosave_v37_boundary,
        0x0022_22b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_nop_a,
        8
    );
    boundary_test!(
        autosave_ctor_2_boundary,
        0x0022_22b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        autosave_ctor_2_a,
        24
    );
}

/// Boundary test of `cOVStateHUD1P_DrawProgressMeter` (its own fixture range, gate word and magic).
#[cfg(test)]
mod meter_tests {
    use super::*;
    use crate::difftest::{self, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2};

    const DATA: u32 = 0x01b0_0000;
    const GATE: u32 = 0x01b0_f000;
    const MAGIC: u32 = 0x4e43_f008;
    const COUNT: u32 = DATA;
    const SEED: u32 = DATA + 4;
    const RESULT: u32 = DATA + 0x10;
    const STRIP_COUNT: u32 = DATA + 0x14;
    const TEXT_COUNT: u32 = DATA + 0x18;
    const ME_WORD: u32 = DATA + 0x20;
    const HUMAN_COUNT: u32 = DATA + 0x24;
    const JOURNAL: u32 = DATA + 0x100;
    const STRIP_RECORD: u32 = 0xc0;
    const MAX_STRIPS: u32 = 24;
    const TEXT_JOURNAL: u32 = DATA + 0x1400;
    const MAX_CALLS: u32 = 128;

    const HUD: u32 = DATA + 0x2000;
    const FONT: u32 = DATA + 0x2100;
    const RIDER_VT: u32 = DATA + 0x2800;
    const WORLD: u32 = DATA + 0x2900;
    const RACE: u32 = DATA + 0x2a00;
    const LIST: u32 = DATA + 0x2b00;
    const HOLDER: u32 = DATA + 0x2c00;
    const COURSE: u32 = DATA + 0x2d00;
    const MARKERS: u32 = DATA + 0x2e00;
    const RIDER: u32 = DATA + 0x3000;
    const RENDERER: u32 = DATA + 0x4000;
    const RVT: u32 = DATA + 0x5200;
    const STATE: u32 = DATA + 0x5600;
    const RIDERS: u32 = DATA + 0x6000;
    const RIDER_VTS: u32 = DATA + 0x9000;
    const TEX: u32 = DATA + 0xa000;
    const TEX_STRIDE: u32 = 0x40;
    const ICON_STRIDE: u32 = 0x10;

    const PUSH_MATRIX: u32 = 0x0039_56e8;
    const POP_MATRIX: u32 = 0x0039_5730;
    const LOAD_MATRIX: u32 = 0x0039_5c38;
    const DRAW_TRI_STRIP: u32 = 0x0037_9860;
    const GET_AI_INDEX: u32 = 0x0014_06c0;
    const IS_HUMAN: u32 = 0x0014_06c8;

    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    fn wide(address: u32, seed: u32, k: u32) -> u64 {
        match digit(seed, k, 4) {
            0 | 1 => sx(address),
            2 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn put_f(c: &mut Cpu, address: u32, value: f32) {
        c.bus.write32(address, value.to_bits());
    }

    fn fill_random(c: &mut Cpu, r: &mut Rng, address: u32, bytes: u32) {
        for k in (0..bytes).step_by(4) {
            c.bus.write32(address + k, r.next_u32());
        }
    }

    fn log_call(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNT);
        assert!(n < MAX_CALLS, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        fakes::fake_call(c, target);
    }

    thread_local! {
        static INSTALLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn install_fakes() {
        INSTALLED.with(|installed| {
            if installed.get() {
                return;
            }
            installed.set(true);
            fakes::hook(0x0014_06c0, fake_get_ai);
            fakes::hook(0x0014_06c8, fake_is_human);
            fakes::hook(0x0037_9860, fake_draw_tri_strip);
            fakes::hook(0x0039_2908, fake_draw_text);
            fakes::hook(0x0041_7828, fake_sprintf);
            fakes::hook(0x0039_56e8, fake_push_matrix);
            fakes::hook(0x0039_5730, fake_pop_matrix);
            fakes::hook(0x0039_5c38, fake_load_matrix);
        });
    }

    macro_rules! simple_fakes {
        ($(($name:ident, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    log_call(c, $address);
                }
            )*
        };
    }

    simple_fakes!(
        (
            fake_push_matrix,
            ssx3_game_base::difftest::fakes::deleted_body,
            PUSH_MATRIX
        ),
        (
            fake_pop_matrix,
            ssx3_game_base::difftest::fakes::deleted_body,
            POP_MATRIX
        ),
        (
            fake_load_matrix,
            ssx3_game_base::difftest::fakes::deleted_body,
            LOAD_MATRIX
        ),
    );

    fn fake_get_ai(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        log_call(c, GET_AI_INDEX);
        let me = c.bus.read32(ME_WORD);
        c.g[V0][0] = sx(me);
    }

    fn fake_is_human(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let n = c.bus.read32(HUMAN_COUNT);
        c.bus.write32(HUMAN_COUNT, n.wrapping_add(1));
        log_call(c, IS_HUMAN);
        let seed = c.bus.read32(SEED);
        c.g[V0][0] = fakes::mix((seed as u64) << 8 | n as u64) & 1;
    }

    /// Journals the 44 words of the four vertices of every strip (u, v, 1.0, colour, position).
    fn fake_draw_tri_strip(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let ptr = c.g[A2][0] as u32;
        log_call(c, DRAW_TRI_STRIP);
        let n = c.bus.read32(STRIP_COUNT);
        c.bus.write32(STRIP_COUNT, n.wrapping_add(1));
        assert!(n < MAX_STRIPS, "strip journal full");
        let record = JOURNAL + n * STRIP_RECORD;
        let fields = [0u32, 4, 8, 0x10, 0x14, 0x18, 0x1c, 0x20, 0x24, 0x28, 0x2c];
        for v in 0..4u32 {
            let base = ptr.wrapping_add(0x30 * v);
            for (k, off) in fields.iter().enumerate() {
                let word = c.bus.read32(base.wrapping_add(*off));
                c.bus.write32(record + 4 * (11 * v + k as u32), word);
            }
        }
    }

    /// The owned `sprintf` replaces the old side's real one: run it folded, so neither its entry
    /// nor its inner calls are recorded and its RAM effects stay in the diff.
    fn fake_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
    }

    /// Journals the text (up to 31 bytes) the draw reads at `a1`.
    fn fake_draw_text(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let text = c.g[A1][0] as u32;
        log_call(c, 0x0039_2908);
        let n = c.bus.read32(TEXT_COUNT);
        c.bus.write32(TEXT_COUNT, n.wrapping_add(1));
        assert!(n < 8, "text journal full");
        let record = TEXT_JOURNAL + 0x20 * n;
        for k in 0..31u32 {
            let byte = c.bus.read8(text.wrapping_add(k));
            c.bus.write8(record + k, byte);
            if byte == 0 {
                break;
            }
        }
    }

    /// The formatting chain of `sprintf` runs real code on the old side and has no counterpart
    /// on the typed side (owned `sprintf`): not compared.
    fn drop_sprintf(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x0041_7828 | 0x0041_b658 | 0x0041_b728 | 0x0041_ca70 | 0x0041_8958 => {
                fakes::Map::Drop(0)
            }
            _ => fakes::Map::Keep,
        }
    }

    fn machine(c: &mut Cpu, seed: u32) -> Rng {
        let rng = fakes::machine(c, seed, 0x4e43_f008_0000_0000 ^ 0x20eda0, 0);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        for k in (0..0x4000u32).step_by(4) {
            c.bus.write32(difftest::SP - 0x4000 + k, 0);
        }
        for word in [COUNT, SEED, STRIP_COUNT, TEXT_COUNT, ME_WORD, HUMAN_COUNT] {
            c.bus.write32(word, 0);
        }
        c.bus.write32(SEED, seed);
        rng
    }

    /// The fixture of `cOVStateHUD1P_DrawProgressMeter`: every early out (seeds divisible by 29,
    /// 23, 31 and 19), one to seven racers (so rows past the count stay untouched), racers
    /// inside and just outside the window (arrows at both ends, icons clipped at either end),
    /// the player's slot changing or not (the displayed offsets invalidated or slewed), windows
    /// that start before the course and end after it, markers of the three types with the
    /// type-1 hiding flag set and not, and each of the text statics initialised or not.
    fn setup_meter(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed);
        difftest::elf_image(c);
        // The percentage format and the C library state of the folded `sprintf` (on hash words
        // its text runs over the old frame's saved `ra`), and the `.lit4` floats (own values: the
        // slew steps, the window of +-5000 around the player the racer offsets are placed
        // around, the text shrink, the arrow step, the bar and fill half widths, the side shift).
        difftest::c_library(c);
        difftest::put_c_str(c, PERCENT_FORMAT, "%d%%");
        let lit4 = |offset: u32| difftest::GAME_GP.wrapping_sub(offset);
        difftest::put_floats(
            c,
            &[
                (lit4(0x54ec), -50.0),
                (lit4(0x54e8), 50.0),
                (lit4(0x54e4), 5000.0),
                (lit4(0x54e0), 10000.0),
                (lit4(0x54dc), 0.8),
                (lit4(0x54d8), 4.0),
                (lit4(0x54d4), 8.0),
                (lit4(0x54d0), 6.0),
                (lit4(0x54cc), 0.01),
            ],
        );
        let gp = c.g[GP][0] as u32;
        let at_gp = |offset: i32| gp.wrapping_add(offset as u32);
        c.bus.write32(at_gp(-0x990), (seed % 29 == 0) as u32);
        c.bus.write32(at_gp(-0x994), (seed % 23 != 0) as u32);
        c.bus.write32(at_gp(-0x998), MARKERS);
        c.bus
            .write32(at_gp(-0x9a0), if seed % 19 == 0 { 0 } else { COURSE });
        c.bus.write32(at_gp(-0x98c), FONT);
        c.bus.write32(at_gp(-0x848), WORLD);
        c.bus.write32(at_gp(-0x854), RENDERER);

        // The HUD: text position, arrow rows, centre, track ends and scale, last rider.
        let me = (seed / 2) % 6;
        let y14 = 100.0 + (seed % 5) as f32 * 10.0;
        let y18 = y14 + 250.0 + (seed % 3) as f32 * 20.0;
        put_f(c, HUD, 120.0 + (seed % 5) as f32 * 80.0);
        put_f(c, HUD + 4, 40.0);
        put_f(c, HUD + 8, 70.0);
        put_f(c, HUD + 0xc, 430.0);
        put_f(c, HUD + 0x10, 40.0 + (seed % 7) as f32 * 90.0);
        put_f(c, HUD + 0x14, y14);
        put_f(c, HUD + 0x18, y18);
        put_f(c, HUD + 0x1c, (y18 - y14) / 10000.0);
        c.bus
            .write32(HUD + 0x34, if seed % 3 == 0 { me } else { (me + 1) % 6 });

        // The font: base scale, random colours and offsets elsewhere.
        fill_random(c, &mut r, FONT, 0x80);
        put_f(c, FONT + 0x30, 1.0);
        put_f(c, FONT + 0x34, 1.25);
        let text_flags = [0x1dc4, 0x1dc8, 0x1dd8];
        for (k, offset) in text_flags.into_iter().enumerate() {
            c.bus
                .write32(at_gp(offset), ((seed >> k) & 1 ^ (k as u32 & 1)) as u32);
        }
        for k in 0..4u32 {
            put_f(c, 0x004c_6868 + 4 * k, 0.25 * (k + 1) as f32);
            put_f(c, 0x004c_6878 + 4 * k, 0.125 * (k + 2) as f32);
        }
        put_f(c, at_gp(0x1dd0), 3.0);
        put_f(c, at_gp(0x1dd4), 3.5);

        // The rider chain and the player's slot.
        c.bus.write32(RIDER + 0x6c0, RIDER_VT);
        c.bus.write16(RIDER_VT + 0x38, ((seed % 4) * 4) as u16);
        c.bus.write32(RIDER_VT + 0x3c, GET_AI_INDEX);
        c.bus.write32(ME_WORD, me);
        let racer_count = seed % 8;
        c.bus.write32(WORLD + 0x84, RACE);
        c.bus.write32(RACE + 0x0c, LIST);
        c.bus.write32(LIST + 0x78, racer_count);
        c.bus.write32(WORLD + 0xc0, HOLDER);
        c.bus.write32(HOLDER + 0x88, (seed % 3 == 0) as u32);
        c.bus
            .write32(SHOW_FLAGS, if seed % 2 == 0 { 1 << 9 } else { 0 });
        for i in 0..6u32 {
            let rider = RIDERS + 0x800 * i;
            let vt = RIDER_VTS + 0x80 * i;
            c.bus.write32(LIST + 0x28 + 4 * i, rider);
            c.bus.write32(rider + 0x6c0, vt);
            c.bus.write16(vt + 0x40, (((seed + i) % 4) * 4) as u16);
            c.bus.write32(vt + 0x44, IS_HUMAN);
        }

        // The racer table: distances around the player's (inside the window, just inside and
        // just outside either end, far outside), positions around the player's, displayed
        // offsets and validity.
        let my_dist =
            3000.0 + (seed % 40) as f32 * 100.0 + if seed % 3 == 0 { 6000.0 } else { 0.0 };
        let my_pos = 1000.0 + (seed % 30) as f32 * 100.0;
        let offsets = [5100.0, -5100.0, 4900.0, -4900.0, 6000.0, -6000.0, 1000.0];
        for i in 0..6u32 {
            let row = RACE_RECORDS + RECORD_SIZE * i;
            let (dist, pos) = if i == me {
                (my_dist, my_pos)
            } else {
                (
                    my_dist + offsets[((seed + i) % 7) as usize],
                    my_pos + (((seed * 7 + i) % 9) as f32 - 4.0) * 600.0,
                )
            };
            put_f(c, row + 8, dist);
            put_f(c, row + 0xc, pos);
            put_f(c, row + 0x10, (((seed + i) % 9) as f32 - 4.0) * 300.0);
            c.bus.write32(row + 0x14, (seed + i) % 2);
        }

        // The icon table (eleven entries) and their texture records.
        for k in 0..11u32 {
            let entry = METER_TABLE + ICON_STRIDE * k;
            let tex = TEX + TEX_STRIDE * k;
            put_f(c, entry + 4, 6.0 + ((seed + k) % 8) as f32 * 1.5);
            put_f(c, entry + 8, 8.0 + ((seed * 3 + k) % 9) as f32 * 1.5);
            c.bus.write32(entry + 0xc, tex);
            c.bus.write32(tex, (seed + k) % 64);
            put_f(c, tex + 4, 0.5);
            put_f(c, tex + 8, 0.75);
            put_f(c, tex + 0xc, 0.0625 * ((seed + k) % 3) as f32);
            put_f(c, tex + 0x10, 0.125 * (k % 4) as f32);
            put_f(c, tex + 0x14, 0.5 + 0.125 * (k % 4) as f32);
            put_f(c, tex + 0x18, 0.75 + 0.0625 * ((seed + k) % 4) as f32);
        }

        // The course: marker count, length, markers.
        c.bus.write32(COURSE + 8, seed % 7);
        put_f(c, COURSE + 0x10, 5000.0 + (seed % 25) as f32 * 1000.0);
        for i in 0..6u32 {
            c.bus.write32(MARKERS + 8 * i, (seed + i) % 3);
            put_f(
                c,
                MARKERS + 8 * i + 4,
                my_dist + offsets[((seed + 2 * i) % 7) as usize],
            );
        }

        // The graphics manager: the state stack, the vtable (Begin2D, SetTexture, DrawPrims,
        // End2D), the default state record.
        c.bus.write32(RENDERER + RENDERER_STATE, STATE + 4);
        fill_random(c, &mut r, STATE, 0x80);
        c.bus.write32(RENDERER + RENDERER_VTABLE, RVT);
        for (slot, target) in [
            (0xf8u32, PUSH_MATRIX),
            (0x110, LOAD_MATRIX),
            (0x238, DRAW_TRI_STRIP),
            (0x100, POP_MATRIX),
        ] {
            c.bus.write16(RVT + slot, ((seed % 4) * 4) as u16);
            c.bus.write32(RVT + slot + 4, target);
        }
        for k in 0..5u32 {
            c.bus.write32(DEFAULT_RENDER_STATE + 4 * k, r.next_u32());
        }

        c.g[A0][0] = wide(HUD, seed, 1);
        c.g[A1][0] = if seed % 31 == 0 {
            0
        } else {
            wide(RIDER, seed, 2)
        };
        c.pc = 0x0020_eda0;
    }

    /// Every early out, and the full meter (see [`setup_meter`]).
    #[test]
    fn hud1p_draw_progress_meter_boundary() {
        fn typed(c: &mut Cpu) {
            hud1p_draw_progress_meter_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            typed,
            192,
            &|c, seed| setup_meter(c, seed),
            drop_sprintf,
            &[],
        );
    }
}
