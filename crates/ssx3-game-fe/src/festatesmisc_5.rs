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
//! `festatecharselect.rs`), `cOVStateHUD1P_DrawProgressMeter` and `_DrawProgressMeterMP`
//! (sprintf text buffer handed to a draw call, large float geometry), `cGameLoadState_SetupMPWidget`
//! (200-byte stack string written by memset and `UStr_SprintfAsciiFmt_2`, read by
//! `UIText_SetWideString`), `_SetupQPWidget` and `_UpdatePlayerRanking` (locale formats with
//! varargs and no owned UTF-16 representation).
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored adapters
//! are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, SP, T0, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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
    assert!(args.len() <= 8);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    for (i, &value) in args.iter().enumerate().skip(4) {
        c.g[T0 + i - 4][0] = value;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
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

/// Runs `f` with `bytes` of scratch below the stack pointer (a callee's read-only buffer argument
/// needs guest memory; nothing of the state lives there) and restores the stack pointer.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

// Adapters: read the registers, run the typed function, write `v0` and return.

/// A typed body that calls guest code and returns `v0`.
macro_rules! value_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $arg = abi::arg64(c, $index);)*
            if let Ok(value) = $native(c $(, $arg)*) {
                c.g[V0][0] = value;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

/// As `value_adapter`, for a body that leaves `v0` alone on some path (`None`).
macro_rules! option_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $arg = abi::arg64(c, $index);)*
            if let Ok(value) = $native(c $(, $arg)*) {
                if let Some(value) = value {
                    c.g[V0][0] = value;
                }
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

/// A leaf (no calls) returning `v0`.
macro_rules! leaf_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            $(let $arg = abi::arg64(c, $index);)*
            let value = $native(c $(, $arg)*);
            c.g[V0][0] = value;
            abi::ret(c);
        }
    };
}

/// A leaf (no calls) that leaves `v0` alone.
macro_rules! void_leaf_adapter {
    ($adapter:ident, $native:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            $native(c);
            abi::ret(c);
        }
    };
}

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
    with_stack(c, 0x20, |c, buffer| {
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
value_adapter!(charselect_init_a, charselect_init, this = 0);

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
value_adapter!(charselect_shutdown_a, charselect_shutdown, this = 0);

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
value_adapter!(
    charselect_on_activate_a,
    charselect_on_activate,
    this = 0,
    activation = 1
);

/// `cFEStateCharSelect_Update(this)` (0x181420): the preview update, then the base update.
pub fn charselect_update(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UPDATE_PREVIEW, &[this])?;
    call(c, BASE_UPDATE, &[this])
}
value_adapter!(charselect_update_a, charselect_update, this = 0);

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
        let hash = with_stack(c, 0x10, |c, buffer| {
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
value_adapter!(
    charselect_on_widget_created_a,
    charselect_on_widget_created,
    this = 0,
    widget = 1
);

// ---------------------------------------------------------------------------------------------
// FEScreenSelectProfile and cFEStateLodgeRiderDetail.

/// A virtual `set colour` call (slot `0x58`) on `widget` with the colour `rgba` lent below `sp`;
/// `a2`/`a3` are the inherited lanes the compiled code leaves live.
fn set_color(c: &mut Cpu, widget: u64, rgba: [u32; 4], a2: u64, a3: u64) -> R<u64> {
    let (receiver, target, _) = vslot(c, widget, VTABLE, 0x58);
    with_stack(c, 0x10, |c, buffer| {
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
option_adapter!(
    select_profile_on_widget_action_a,
    select_profile_on_widget_action,
    this = 0,
    widget = 1,
    event = 2,
    a3 = 3
);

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
value_adapter!(
    lodge_rider_detail_on_widget_created_a,
    lodge_rider_detail_on_widget_created,
    widget = 1
);

// ---------------------------------------------------------------------------------------------
// cOVStateHUD1P and RaceProgress.

/// `cOVStateHUD1P_LoadMeterAssets(a0, a1, a2)` (0x20eb50): the first time, looks up the eleven
/// meter textures and the meter font in the front-end's UI resources, then `HUDMeter_SetRect`
/// with the incoming arguments.
pub fn hud1p_load_meter_assets(c: &mut Cpu, a0: u64, a1: u64, a2: u64) -> R<u64> {
    if gpw(c, METERS_LOADED) == 0 {
        let app = gpw(c, APP_GLOBAL);
        let manager = rd(c, app, 0x84);
        let resources = rd(c, manager, 0x48);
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
value_adapter!(
    hud1p_load_meter_assets_a,
    hud1p_load_meter_assets,
    a0 = 0,
    a1 = 1,
    a2 = 2
);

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
    let riders = rd(c, manager, 0xc);
    let mut result = rd(c, riders, 0x78);
    if (result as i64) > 0 {
        let mut index: u64 = 0;
        let mut record = RACE_RECORDS;
        loop {
            call(c, UPDATE_RIDER, &[index])?;
            index = addi(index, 1);
            c.sw(record, 0);
            let count = rd(c, riders, 0x78);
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
value_adapter!(hud1p_update_race_progress_a, hud1p_update_race_progress);

/// `RaceProgress_ResetRider(index)` (0x2105b0): marks the rider's record for a fresh start.
/// Leaves the table base in `v0`.
pub fn race_progress_reset_rider(c: &mut Cpu, index: u64) -> u64 {
    c.sw(record_address(index), 1);
    sx(RACE_RECORDS)
}
leaf_adapter!(
    race_progress_reset_rider_a,
    race_progress_reset_rider,
    index = 0
);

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
value_adapter!(
    race_progress_set_path_data_a,
    race_progress_set_path_data,
    path = 0
);

/// `RaceProgress_ClearPathData()` (0x210608): forgets the path words. Leaves `v0` alone.
pub fn race_progress_clear_path_data(c: &mut Cpu) {
    for offset in [PATH, PATH_SEGMENTS, PATH_END] {
        let address = gp_at(c, offset);
        c.sw(address, 0);
    }
}
void_leaf_adapter!(
    race_progress_clear_path_data_a,
    race_progress_clear_path_data
);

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
leaf_adapter!(race_progress_reset_all_a, race_progress_reset_all);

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
    let riders = rd(c, manager, 0xc);
    let count = rd(c, riders, 0x78);
    if !((index as i64) < (count as i64)) {
        return Ok(Some(sx((index as u32) << 2)));
    }
    let slot = add32(riders, (index as u32) << 2);
    let rider = rd(c, slot, 0x28);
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
option_adapter!(
    race_progress_update_rider_a,
    race_progress_update_rider,
    index = 0
);

/// `RaceProgress_ProjectRider(index, a2, a3)` (0x210820): asks the rider's sub-object (`+0x6c0`,
/// slot `0x28`; `a1` carries the slot's delta, `a2`/`a3` are the inherited lanes) for its
/// position, projects it on the segment the record names
/// (`(y - seg.c) * seg.4 + (x - seg.8) * seg.0` in `f0`) and clears the record's last word when
/// its flag is set. Returns the segment (flag clear) or the record (flag set) in `v0`.
pub fn race_progress_project_rider(c: &mut Cpu, index: u64, a2: u64, a3: u64) -> R<u64> {
    let segments = gpw(c, PATH_SEGMENTS);
    let app = gpw(c, APP_GLOBAL);
    let manager = rd(c, app, 0x84);
    let riders = rd(c, manager, 0xc);
    let slot = add32(riders, (index as u32) << 2);
    let rider = rd(c, slot, 0x28);
    let table = rd(c, rider, 0x6c0) as u32;
    let sub = addi(rider, 0x6c0);
    let delta = c.lh(table.wrapping_add(0x28));
    let target = c.lw(table.wrapping_add(0x2c)) as u32;
    let position = call(c, target, &[add32(sub, delta as u32), delta, a2, a3])?;
    // `lq`: the aligned quadword holds the position.
    let quad = (position as u32) & !0xf;
    let x = FpuF32(c.lwu(quad) as u32);
    let y = FpuF32(c.lwu(quad + 4) as u32);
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
value_adapter!(
    race_progress_project_rider_a,
    race_progress_project_rider,
    index = 0,
    a2 = 2,
    a3 = 3
);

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
value_adapter!(autosave_ctor_a, autosave_ctor, this = 0, a1 = 1, mode = 2);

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
value_adapter!(autosave_init_a, autosave_init, this = 0);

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
value_adapter!(autosave_update_a, autosave_update, this = 0);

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
value_adapter!(autosave_v26_a, autosave_v26, this = 0);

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
value_adapter!(autosave_update_icon_a, autosave_update_icon, this = 0);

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
value_adapter!(autosave_v33_a, autosave_v33, this = 0);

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
value_adapter!(
    autosave_shutdown_a,
    autosave_shutdown,
    this = 0,
    a1 = 1,
    a2 = 2,
    a3 = 3
);

/// `OVScreenAutosave_dtor(this, flags, a2, a3)` (0x222280): the vtable, then the `cFEState`
/// base destructor with the incoming lanes (the deletion flags in `a1`).
pub fn autosave_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, 0x8, la(0x0047_0000, 0x1f80) as u64);
    call(c, FE_STATE_DTOR, &[this, flags, a2, a3])
}
value_adapter!(
    autosave_dtor_a,
    autosave_dtor,
    this = 0,
    flags = 1,
    a2 = 2,
    a3 = 3
);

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
value_adapter!(autosave_ctor_2_a, autosave_ctor_2, this = 0);

/// Nothing is installed yet: the orchestrator registers the proven entries of `CANDIDATES` after
/// qualification.
pub const TYPED: &[(u32, GuestFn, &'static str)] = &[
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
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};
    use std::ptr::addr_of_mut;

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
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$module::$old);
                    }
                    fake(c, $target);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(
                    addr_of_mut!(ee::$module::$slot), $name, fakes::prev_cell($name),
                );)*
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
                    answer = wide(POSITIONS + 16 * (seed % 4), seed);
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
                a0 = [0u64, 1, 2, 3, 0xffff_ffff_ffff_ffff, 2, 1, 0x1_0000_0000][seed as usize % 8];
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
                fn old(c: &mut Cpu) {
                    $old(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary_mapped(
                    old,
                    new,
                    $seeds,
                    &|c, seed| setup(c, seed, $entry),
                    keep,
                    &[],
                );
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
        ee::s02::f_00181148__generated,
        charselect_init_a,
        48
    );
    boundary_test!(
        charselect_shutdown_boundary,
        0x0018_1238,
        ee::s02::f_00181238__generated,
        charselect_shutdown_a,
        64
    );
    boundary_test!(
        charselect_on_activate_boundary,
        0x0018_1308,
        ee::s02::f_00181308__generated,
        charselect_on_activate_a,
        84
    );
    boundary_test!(
        charselect_update_boundary,
        0x0018_1420,
        ee::s02::f_00181420__generated,
        charselect_update_a,
        24
    );
    boundary_test!(
        charselect_on_widget_created_boundary,
        0x0018_1620,
        ee::s02::f_00181620__generated,
        charselect_on_widget_created_a,
        90
    );
    boundary_test!(
        select_profile_on_widget_action_boundary,
        0x0018_eb40,
        ee::s02::f_0018eb40__generated,
        select_profile_on_widget_action_a,
        72
    );
    boundary_test!(
        lodge_rider_detail_on_widget_created_boundary,
        0x001f_4218,
        ee::s04::f_001f4218__generated,
        lodge_rider_detail_on_widget_created_a,
        60
    );
    boundary_test!(
        hud1p_load_meter_assets_boundary,
        0x0020_eb50,
        ee::s05::f_0020eb50__generated,
        hud1p_load_meter_assets_a,
        32
    );
    boundary_test!(
        hud1p_update_race_progress_boundary,
        0x0020_ed20,
        ee::s05::f_0020ed20__generated,
        hud1p_update_race_progress_a,
        80
    );
    boundary_test!(
        race_progress_reset_rider_boundary,
        0x0021_05b0,
        ee::s05::f_002105b0__generated,
        race_progress_reset_rider_a,
        36
    );
    boundary_test!(
        race_progress_set_path_data_boundary,
        0x0021_05d0,
        ee::s05::f_002105d0__generated,
        race_progress_set_path_data_a,
        32
    );
    boundary_test!(
        race_progress_clear_path_data_boundary,
        0x0021_0608,
        ee::s05::f_00210608__generated,
        race_progress_clear_path_data_a,
        8
    );
    boundary_test!(
        race_progress_update_rider_boundary,
        0x0021_0618,
        ee::s05::f_00210618__generated,
        race_progress_update_rider_a,
        180
    );
    #[test]
    fn race_progress_project_rider_boundary() {
        // The projection's `f0` result is compared too.
        fn old(c: &mut Cpu) {
            ee::s05::f_00210820__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
            c.bus.write32(RESULT + 8, c.f[0]);
        }
        fn new(c: &mut Cpu) {
            race_progress_project_rider_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
            c.bus.write32(RESULT + 8, c.f[0]);
        }
        fakes::boundary_mapped(
            old,
            new,
            64,
            &|c, seed| setup(c, seed, 0x0021_0820),
            keep,
            &[],
        );
    }
    boundary_test!(
        race_progress_reset_all_boundary,
        0x0021_08f8,
        ee::s05::f_002108f8__generated,
        race_progress_reset_all_a,
        8
    );
    boundary_test!(
        autosave_ctor_boundary,
        0x0021_2138,
        ee::s05::f_00212138__generated,
        autosave_ctor_a,
        24
    );
    boundary_test!(
        autosave_init_boundary,
        0x0021_2198,
        ee::s05::f_00212198__generated,
        autosave_init_a,
        32
    );
    boundary_test!(
        autosave_update_boundary,
        0x0021_2208,
        ee::s05::f_00212208__generated,
        autosave_update_a,
        100
    );
    boundary_test!(
        autosave_handle_input_boundary,
        0x0021_22e0,
        ee::s05::f_002122e0__generated,
        autosave_handle_input_a,
        8
    );
    boundary_test!(
        autosave_v26_boundary,
        0x0021_22e8,
        ee::s05::f_002122e8__generated,
        autosave_v26_a,
        36
    );
    boundary_test!(
        autosave_update_icon_boundary,
        0x0021_2360,
        ee::s05::f_00212360__generated,
        autosave_update_icon_a,
        96
    );
    boundary_test!(
        autosave_v33_boundary,
        0x0021_24c8,
        ee::s05::f_002124c8__generated,
        autosave_v33_a,
        24
    );
    boundary_test!(
        autosave_shutdown_boundary,
        0x0021_2508,
        ee::s05::f_00212508__generated,
        autosave_shutdown_a,
        84
    );
    boundary_test!(
        autosave_dtor_boundary,
        0x0022_2280,
        ee::s05::f_00222280__generated,
        autosave_dtor_a,
        24
    );
    boundary_test!(
        autosave_on_widget_action_boundary,
        0x0022_22a8,
        ee::s05::f_002222a8__generated,
        autosave_nop_a,
        8
    );
    boundary_test!(
        autosave_v37_boundary,
        0x0022_22b0,
        ee::s05::f_002222b0__generated,
        autosave_nop_a,
        8
    );
    boundary_test!(
        autosave_ctor_2_boundary,
        0x0022_22b8,
        ee::s05::f_002222b8__generated,
        autosave_ctor_2_a,
        24
    );
}
