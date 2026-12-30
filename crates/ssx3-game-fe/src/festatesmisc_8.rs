//! n18 writer 8: the `cFEStateMountainRoom` lodge state (`ovstatelodge.cpp`), the `MemCardUI`
//! save/load helpers, the `OVScreenOverlayMenu`, `OVScreenYNDialogQuitGame` and
//! `OVScreenProfileSavePDA` overlay screens, `cFEOptionsCredits`, `cFELoadScreen` and
//! `cFEStateProgressiveVerifyPS2`.
//!
//! Persistent guest layouts (the states, screens, widgets and the gp-relative globals) keep their
//! addresses and field offsets and are reached through named offsets; every temporary (loop
//! counters, text buffers, the old frames' private words) is a Rust local. Calls into code that is
//! not typed here stay address bridges that prepare the argument lanes the old body had defined
//! (a forwarded `a0`, a loaded field, a `li`, the widget a vtable call was made on); trailing lanes
//! the old body only left stale are not reproduced (the boundary oracle accepts that and the
//! argument audit lists them). Same-unit calls stay by address too, so the call logs match until
//! the old bodies are deleted. Read-only scratch is lent below `sp` for the duration of one call.
//! Nothing here charges cycles, opens guest stack frames or services kernel objects.
//!
//! Left legacy (reasons in `target/gate/native/n18/festatesmisc_8/report.txt`).
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored adapters
//! are listed in the test-only `CANDIDATES`.
//!
//! n47: `cFEOptionsCredits_OnActivate`, `cFEOptionsCredits_Render`,
//! `OVScreenProfileSavePDA_RefreshCardInfo` and `OVScreenProfileSavePDA_OnWidgetAction` are typed
//! here (the credits' size boxes and the card device's text buffer are lent to virtual slots, real
//! boundaries; the card text, the default player name and the measured rectangles are Rust values).

use crate::call::Unwound;
use crate::ps2f::FpuF32;
use crate::text_layout;
use crate::ui_boundaries::str_hash_bytes;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::{Arg, sprintf_bytes, sprintf_guest_format};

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

/// A guest call that also hands the callee a float in `f12` (`mtc1 at, f12`).
fn call_f12(c: &mut Cpu, target: u32, args: &[u64], f12: u32) -> R<u64> {
    c.f[12] = f12;
    call(c, target, args)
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

// ---------------------------------------------------------------------------------------------
// Addresses and layouts.

/// Object layout shared by the UI states, screens and widgets.
const VTABLE: u32 = 0x08;

const STR_HASH: u32 = 0x0031_7670;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;

// ---------------------------------------------------------------------------------------------
// cFEStateMountainRoom (ovstatelodge.cpp).

/// The `cFEStateMountainRoom` vtable and the base `cUIState` vtable the destructor leaves behind.
const MOUNTAIN_ROOM_VTABLE: u32 = la(0x0047_0000, -0x67a8);
const UISTATE_VTABLE: u32 = la(0x0047_0000, -0x2f30);

const UISTATE_CTOR: u32 = 0x0039_e2a0;
const UISTATE_DTOR: u32 = 0x0039_e390;
const UISTATE_UPDATE: u32 = 0x0039_e510;
const CFESTATE_ON_ACTIVATE: u32 = 0x0018_6518;
const GET_PLAYER_PAD_MASK: u32 = 0x001a_1cd0;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_CHARACTER_BY_SLOT: u32 = 0x0014_7488;
const BE_GET_CHAR_STATE_FLAG: u32 = 0x0014_5f90;
const BE_FIND_RIDER_BY_PROFILE: u32 = 0x0014_a130;
const BE_GET_OVERALL_RATING: u32 = 0x0014_8950;
const BE_GET_SECTION2_ENTRY: u32 = 0x0015_6b28;
const UI_TEXTURE_SET_FIND: u32 = 0x0039_8380;
const UI_ENGINE_CREATE_SCREEN: u32 = 0x0039_7cc0;
const UI_SCREEN_START_THREAD: u32 = 0x0039_c870;
const UI_SCREEN_FIND_OBJECT: u32 = 0x0039_d860;
const UI_TEXT_SET_STRING: u32 = 0x003a_0c50;
const UI_TEXT_SET_TEXT_ID: u32 = 0x003a_1000;
const UI_STATE_MGR_SWITCH_STATE: u32 = 0x0039_f400;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_SET_FE_MUSIC_SCREEN: u32 = 0x0028_f140;
const BOLT_FILE_ACQUIRE: u32 = 0x0019_da10;
const BOLT_FILE_RELEASE: u32 = 0x0019_dc20;
const BOLT_FILE_IS_LOADED: u32 = 0x0019_e238;
const BOLT_FILE_GET_DATA: u32 = 0x0019_e2b0;
const QUERY_EVENT_REWARD: u32 = 0x001c_ed90;
const MOUNTAIN_ROOM_REQUEST_IMAGE: u32 = 0x001d_3160;
const MOUNTAIN_ROOM_POLL_IMAGE_LOAD: u32 = 0x001d_31c0;
const MOUNTAIN_ROOM_SHOW_IMAGE: u32 = 0x001d_32e0;
const MOUNTAIN_ROOM_UPDATE_EVENT_ICONS: u32 = 0x001d_3340;

/// `gp - 0x848`: the application object (its `+0x7c` is the front end, whose `+0x1a70` is the bolt
/// file cache); `gp - 0x854`: the graphics manager (vtable at `+0x10d8`).
const GP_APP: i32 = -0x848;
const GP_GFX: i32 = -0x854;
const APP_REAL_FE: u32 = 0x7c;
const FILE_CACHE: i32 = 0x1a70;
const GFX_VTABLE: u32 = 0x10d8;
/// The UI state's engine/factory (`+0x10`), its screen (`+0x40`) and widget fields.
const ENGINE: u32 = 0x10;
const SCREEN: u32 = 0x40;
const WIDGET_FLAGS: u32 = 0x14;
const WIDGET_NAME_HASH: u32 = 0x38;
/// Widget slot `SetVisible(widget, flag)` (`{ delta, fn }` at `+0x48`).
const WIDGET_SET_VISIBLE: u32 = 0x48;

/// The event icon table (`DAT_0045aad8`): `3 rows * 4 columns * 5` signed bytes of icon kinds.
const EVENT_ICON_TABLE: u32 = la(0x0046_0000, -0x5528);
/// The icon widget list of each kind (`+0x58`, `+0x6c`, `+0x90`, `+0x9c`, `+0x78`, `+0x84`).
const EVENT_ICON_LISTS: [u32; 6] = [0x58, 0x6c, 0x90, 0x9c, 0x78, 0x84];

/// `cFEStateMountainRoom` field offsets.
mod mr {
    pub const STATE_ID: u32 = 0x0c;
    pub const PAD_MASK: u32 = 0x15;
    pub const PLAYER: u32 = 0x44;
    pub const WIDGET_48: u32 = 0x48;
    pub const WIDGET_4C: u32 = 0x4c;
    pub const WIDGET_50: u32 = 0x50;
    pub const WIDGET_54: u32 = 0x54;
    pub const ICON_LOCKED: u32 = 0xa8;
    pub const ICON_DONE: u32 = 0xac;
    pub const CHARACTER: u32 = 0xb0;
    pub const SLOT: u32 = 0xb4;
    pub const RATING: u32 = 0xb8;
    pub const FILE_HANDLE: u32 = 0xbc;
    pub const SECTION: u32 = 0xc0;
    pub const TEXTURE: u32 = 0xc4;
}

/// `cFEStateMountainRoom_ctor` (0x1d2678): the `cUIState` constructor with the caller's lanes, the
/// state's constants, the pad mask, the player's character and slot, its rating and reward section
/// entry, the icon textures found by name, then the first image request. Returns `this`.
pub fn mountain_room_ctor(c: &mut Cpu, this: u64, owner: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, owner, a2, a3])?;
    // The player: the sign-extended low byte of the third argument.
    let player = (a2 as u8 as i8) as i64 as u64;
    wr(c, this, mr::STATE_ID, 0x2b);
    wr(c, this, VTABLE, MOUNTAIN_ROOM_VTABLE as u64);
    c.sb(at(this, mr::PLAYER), player);
    let engine = rd(c, this, ENGINE);
    let factory = rd(c, engine, 0);
    let mask = call(c, GET_PLAYER_PAD_MASK, &[factory, player])?;
    c.sb(at(this, mr::PAD_MASK), mask);
    wr(c, this, mr::WIDGET_48, 0);
    wr(c, this, mr::WIDGET_50, 0);
    wr(c, this, mr::WIDGET_54, 0);
    // The widget lists: 5 words at `+0x58`, then 3 at each of `+0x6c`, `+0x78`, `+0x84`, `+0x90`
    // and `+0x9c`.
    for index in (0..5).rev() {
        wr(c, this, 0x58 + 4 * index, 0);
    }
    for first in [0x6c, 0x78, 0x84, 0x90, 0x9c] {
        for index in (0..3).rev() {
            wr(c, this, first + 4 * index, 0);
        }
    }
    let widgets = addi(owner, 0x58);
    wr(c, this, mr::ICON_LOCKED, 0);
    wr(c, this, mr::ICON_DONE, 0);
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let players = call(c, BE_GET_INTERFACE, &[library, 1])?;
    let player_byte = c.lb(at(this, mr::PLAYER));
    let character = call(c, BE_GET_CHARACTER_BY_SLOT, &[players, player_byte])?;
    wr(c, this, mr::CHARACTER, character);
    let mut a1 = c.lb(at(this, mr::PLAYER));
    for slot in 0..3u64 {
        let character = rd(c, this, mr::CHARACTER);
        let flag = call(c, BE_GET_CHAR_STATE_FLAG, &[players, a1, character, slot])?;
        if flag == 0 {
            wr(c, this, mr::SLOT, slot);
        }
        a1 = c.lb(at(this, mr::PLAYER));
    }
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let profiles = call(c, BE_GET_INTERFACE, &[library, 3])?;
    let player_byte = c.lb(at(this, mr::PLAYER));
    let rider = call(c, BE_FIND_RIDER_BY_PROFILE, &[player_byte])?;
    let rating = call(c, BE_GET_OVERALL_RATING, &[profiles, rider])?;
    wr(c, this, mr::RATING, rating);
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let rewards = call(c, BE_GET_INTERFACE, &[library, 0xd])?;
    let character = rd(c, this, mr::CHARACTER);
    let slot = rd(c, this, mr::SLOT);
    let section = call(c, BE_GET_SECTION2_ENTRY, &[rewards, slot, character])?;
    wr(c, this, mr::TEXTURE, u64::MAX);
    wr(c, this, mr::FILE_HANDLE, u64::MAX);
    wr(c, this, mr::SECTION, section);
    let name = hash_of(c, STR_ICON_DONE)?;
    let icon = call(c, UI_TEXTURE_SET_FIND, &[widgets, name])?;
    wr(c, this, mr::ICON_DONE, icon);
    let name = hash_of(c, STR_ICON_LOCKED)?;
    let icon = call(c, UI_TEXTURE_SET_FIND, &[widgets, name])?;
    wr(c, this, mr::ICON_LOCKED, icon);
    call(c, MOUNTAIN_ROOM_REQUEST_IMAGE, &[this])?;
    Ok(this)
}
pub fn mountain_room_ctor_a(c: &mut Cpu) {
    adapt(c, mountain_room_ctor_a_entry)
}

fn mountain_room_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let owner = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(mountain_room_ctor(c, this, owner, a2, a3)?))
}

/// The two icon texture names the constructor looks up (`+0xac`, then `+0xa8`).
const STR_ICON_DONE: u32 = la(0x0046_0000, 0x7208);
const STR_ICON_LOCKED: u32 = la(0x0046_0000, 0x7218);

/// `cFEStateMountainRoom_dtor` (0x1d28f8): the state's own vtable first; releases the image's bolt
/// file and the loaded texture, then runs the `cUIState` destructor with the caller's flags and
/// the graphics manager in `a2`. Returns the destructor's `v0`.
pub fn mountain_room_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    wr(c, this, VTABLE, MOUNTAIN_ROOM_VTABLE as u64);
    let file = rd(c, this, mr::FILE_HANDLE);
    if (file as i64) >= 0 {
        let app = gpw(c, GP_APP);
        let character = rd(c, this, mr::CHARACTER);
        let real_fe = rd(c, app, APP_REAL_FE);
        call(
            c,
            BOLT_FILE_RELEASE,
            &[addi(real_fe, FILE_CACHE), character, file],
        )?;
        wr(c, this, mr::FILE_HANDLE, u64::MAX);
    }
    let texture = rd(c, this, mr::TEXTURE);
    let gfx = gpw(c, GP_GFX);
    if (texture as i64) >= 0 {
        vcall(c, gfx, GFX_VTABLE, 0x190, &[texture, gfx])?;
    }
    wr(c, this, VTABLE, UISTATE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, flags, gfx])
}
pub fn mountain_room_dtor_a(c: &mut Cpu) {
    adapt(c, mountain_room_dtor_a_entry)
}

fn mountain_room_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(mountain_room_dtor(c, this, flags)?))
}

/// `cFEStateMountainRoom_Init` (0x1d2990): creates and starts the room's screen on the state's
/// engine (the engine word is read before the hash call), sets the three button texts, and selects
/// the front-end music screen 7. Returns the audio call's `v0`.
pub fn mountain_room_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = hash_of(c, STR_MOUNTAIN_SCREEN)?;
    let screen = call(c, UI_ENGINE_CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, UI_SCREEN_START_THREAD, &[screen, 0, 0])?;
    }
    for (name, text) in [
        (STR_BUTTON_NAME_1, STR_BUTTON_TEXT_1),
        (STR_BUTTON_NAME_2, STR_BUTTON_TEXT_2),
        (STR_BUTTON_NAME_3, STR_BUTTON_TEXT_3),
    ] {
        let hash = hash_of(c, name)?;
        let screen = rd(c, this, SCREEN);
        let button = call(c, UI_SCREEN_FIND_OBJECT, &[screen, hash])?;
        if button != 0 {
            call(c, UI_TEXT_SET_STRING, &[button, text as u64])?;
        }
    }
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_SET_FE_MUSIC_SCREEN, &[audio, 7])
}
pub fn mountain_room_init_a(c: &mut Cpu) {
    adapt(c, mountain_room_init_a_entry)
}

fn mountain_room_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mountain_room_init(c, this)?))
}

const STR_MOUNTAIN_SCREEN: u32 = la(0x0046_0000, 0x7228);
const STR_BUTTON_NAME_1: u32 = la(0x004a_0000, 0x1f08);
const STR_BUTTON_NAME_2: u32 = la(0x004a_0000, 0x1f10);
const STR_BUTTON_NAME_3: u32 = la(0x004a_0000, 0x1f18);
const STR_BUTTON_TEXT_1: u32 = la(0x004a_0000, 0x14f8);
const STR_BUTTON_TEXT_2: u32 = la(0x004a_0000, 0x1500);
const STR_BUTTON_TEXT_3: u32 = la(0x004a_0000, 0x1508);

/// `cFEStateMountainRoom_OnActivate` (0x1d2a90): refreshes the event icons, then
/// `cFEState::OnActivate(this, a1)`. Returns its `v0`.
pub fn mountain_room_on_activate(c: &mut Cpu, this: u64, a1: u64) -> R<u64> {
    call(c, MOUNTAIN_ROOM_UPDATE_EVENT_ICONS, &[this])?;
    call(c, CFESTATE_ON_ACTIVATE, &[this, a1])
}
pub fn mountain_room_on_activate_a(c: &mut Cpu) {
    adapt(c, mountain_room_on_activate_a_entry)
}

fn mountain_room_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(mountain_room_on_activate(c, this, a1)?))
}

/// Bit 6 of the widget flags word (`+0x14`) of the widget at `widget`, 0 for no widget.
fn flag_bit6(c: &mut Cpu, widget: u64) -> u64 {
    if widget == 0 {
        0
    } else {
        (rd(c, widget, WIDGET_FLAGS) >> 6) & 1
    }
}

/// `cFEStateMountainRoom_HandleInput` (0x1d2ea0): with the state's widget `+0x48` flagged, asks
/// the input object (slot `0x30`); on a press plays the click sound (the engine's `+0x14`
/// object, else the global at `gp + 0x2968`, slot `0x10` with 3) and hides the widget. Returns 1
/// when the widget was flagged, else 0.
pub fn mountain_room_handle_input(c: &mut Cpu, this: u64, input: u64) -> R<u64> {
    let widget = rd(c, this, mr::WIDGET_48);
    if flag_bit6(c, widget) == 0 {
        return Ok(0);
    }
    let pressed = vcall(c, input, VTABLE, 0x30, &[])?;
    if pressed != 0 {
        let engine = rd(c, this, ENGINE);
        let mut sound = rd(c, engine, 0x14);
        if sound == 0 {
            sound = addi(c.g[GP][0], 0x2968);
        }
        vcall(c, sound, 0, 0x10, &[3])?;
        let widget = rd(c, this, mr::WIDGET_48);
        vcall(c, widget, VTABLE, WIDGET_SET_VISIBLE, &[0])?;
    }
    Ok(1)
}
pub fn mountain_room_handle_input_a(c: &mut Cpu) {
    adapt(c, mountain_room_handle_input_a_entry)
}

fn mountain_room_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(mountain_room_handle_input(c, this, input)?))
}

/// `cFEStateMountainRoom_OnWidgetNotify` (0x1d2f40): `0x100` for notifications 8 and 9, `0x101`
/// for everything else (whole-register unsigned compares).
pub fn mountain_room_on_widget_notify(_c: &mut Cpu, notification: u64) -> u64 {
    if (8..10).contains(&notification) {
        0x100
    } else {
        0x101
    }
}
pub fn mountain_room_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, mountain_room_on_widget_notify_a_entry)
}

fn mountain_room_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let notification = a.d(2);
    Ok(Out::raw(mountain_room_on_widget_notify(c, notification)))
}

/// How `cFEStateMountainRoom_OnWidgetCreated` treats a widget whose name matches.
enum Created {
    /// Keep the widget at the state's field, then hide it (`SetVisible(widget, 0)`).
    Hide(u32),
    /// Keep the widget at the state's field.
    Store(u32),
    /// An icon widget named `nm?w`: its texture is found by the player's rating.
    Texture,
    /// Store this value at the widget's own `+0x18`.
    Flag(u64),
}

/// The names `OnWidgetCreated` compares the widget's name hash with, in the order the old body
/// hashes them (after the first, `"RewardGalleryPosters"`).
const CREATED_CHAIN: [(u32, Created); 30] = [
    (la(0x0046_0000, 0x7250), Created::Hide(mr::WIDGET_48)),
    (la(0x004a_0000, 0x1f20), Created::Hide(mr::WIDGET_4C)),
    (la(0x0046_0000, 0x7260), Created::Store(mr::WIDGET_50)),
    (la(0x0046_0000, 0x7270), Created::Texture),
    (la(0x0046_0000, 0x7280), Created::Texture),
    (la(0x0046_0000, 0x72a0), Created::Hide(0x58)),
    (la(0x0046_0000, 0x72b0), Created::Hide(0x5c)),
    (la(0x0046_0000, 0x72c0), Created::Hide(0x60)),
    (la(0x0046_0000, 0x72d0), Created::Hide(0x64)),
    (la(0x0046_0000, 0x72e0), Created::Hide(0x68)),
    (la(0x0046_0000, 0x72f0), Created::Hide(0x6c)),
    (la(0x0046_0000, 0x7308), Created::Hide(0x70)),
    (la(0x0046_0000, 0x7320), Created::Hide(0x74)),
    (la(0x0046_0000, 0x7338), Created::Hide(0x90)),
    (la(0x0046_0000, 0x7348), Created::Hide(0x94)),
    (la(0x0046_0000, 0x7358), Created::Hide(0x98)),
    (la(0x0046_0000, 0x7368), Created::Hide(0x78)),
    (la(0x0046_0000, 0x7380), Created::Hide(0x7c)),
    (la(0x0046_0000, 0x7398), Created::Hide(0x80)),
    (la(0x0046_0000, 0x73b0), Created::Hide(0x84)),
    (la(0x0046_0000, 0x73d0), Created::Hide(0x88)),
    (la(0x0046_0000, 0x73f0), Created::Hide(0x8c)),
    (la(0x0046_0000, 0x7410), Created::Hide(0x9c)),
    (la(0x0046_0000, 0x7420), Created::Hide(0xa0)),
    (la(0x0046_0000, 0x7430), Created::Hide(0xa4)),
    (la(0x0046_0000, 0x7440), Created::Flag(0)),
    (la(0x004a_0000, 0x1f28), Created::Flag(1)),
    (la(0x004a_0000, 0x1f30), Created::Flag(2)),
    (la(0x004a_0000, 0x1f38), Created::Flag(3)),
    (la(0x0046_0000, 0x0488), Created::Hide(mr::WIDGET_54)),
];

const STR_REWARD_GALLERY_POSTERS: u32 = la(0x0046_0000, 0x6e60);
const STR_KT_TITLE_TROPHY_ROOM: u32 = la(0x0046_0000, 0x7238);
/// The rodata text `"nm1w"` + NUL the icon name is built from (its third character becomes the
/// player's rating digit).
const STR_ICON_NAME: u32 = la(0x0046_0000, 0x7298);

/// `cFEStateMountainRoom_OnWidgetCreated` (0x1d2ad0): by the widget's name hash, sets the title
/// text, keeps the widget at the state's field (hiding it for most), finds the rating icon's
/// texture, or stores its alignment flag. A name no entry matches leaves `v0` as the last hash.
pub fn mountain_room_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let name = rd(c, widget, WIDGET_NAME_HASH);
    let mut hash = hash_of(c, STR_REWARD_GALLERY_POSTERS)?;
    if name == hash {
        let text = hash_of(c, STR_KT_TITLE_TROPHY_ROOM)?;
        return call(c, UI_TEXT_SET_TEXT_ID, &[widget, text]);
    }
    for (string, action) in &CREATED_CHAIN {
        hash = hash_of(c, *string)?;
        if name != hash {
            continue;
        }
        return match *action {
            Created::Hide(field) => {
                wr(c, this, field, widget);
                vcall(c, widget, VTABLE, WIDGET_SET_VISIBLE, &[0])
            }
            Created::Store(field) => {
                wr(c, this, field, widget);
                Ok(hash)
            }
            Created::Texture => mountain_room_icon_texture(c, this, widget),
            Created::Flag(value) => {
                wr(c, widget, 0x18, value);
                Ok(if value == 0 { hash } else { value })
            }
        };
    }
    Ok(hash)
}
pub fn mountain_room_on_widget_created_a(c: &mut Cpu) {
    adapt(c, mountain_room_on_widget_created_a_entry)
}

fn mountain_room_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(mountain_room_on_widget_created(c, this, widget)?))
}

/// The rating icon of `OnWidgetCreated`: the texture named `nm<rating>w` of the engine's texture
/// set goes to the widget's `+0x7c` (and `-1` to `+0x78`). The private name buffer (a 20-byte
/// stack array filled from rodata, a `memset`, the rating digit) is a Rust array.
fn mountain_room_icon_texture(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let mut name = [0u8; 5];
    for (index, byte) in name.iter_mut().enumerate() {
        *byte = c.lbu(STR_ICON_NAME + index as u32) as u8;
    }
    let rating = c.lbu(at(this, mr::RATING)) as u8;
    name[2] = rating.wrapping_add(0x30);
    let engine = rd(c, this, ENGINE);
    let hash = sx(str_hash_bytes(&name));
    let texture = call(c, UI_TEXTURE_SET_FIND, &[addi(engine, 0x58), hash])?;
    wr(c, widget, 0x7c, texture);
    wr(c, widget, 0x78, u64::MAX);
    Ok(texture)
}

/// `cFEStateMountainRoom_OnWidgetAction` (0x1d2f68): `None` leaves `v0` as the caller had it (no
/// widget). Action 5 shows the image (widget value 0) or switches to the state the engine's
/// factory builds (slot `0x20`, value - 1); action 6 asks the factory (slot `0x28`) and switches
/// when it answers; action 1 sets the title text from the widget's value and the slot; the other
/// actions return 1 (below 6) or 6.
pub fn mountain_room_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if action == 5 {
        let value = rd(c, widget, 0x18);
        if value == 0 {
            return Ok(Some(call(c, MOUNTAIN_ROOM_SHOW_IMAGE, &[this])?));
        }
        let engine = rd(c, this, ENGINE);
        let factory = rd(c, engine, 0);
        let state = vcall(c, factory, 0x04, 0x20, &[this, add32(value, 0xffff_ffff)])?;
        let engine = rd(c, this, ENGINE);
        return Ok(Some(call(
            c,
            UI_STATE_MGR_SWITCH_STATE,
            &[addi(engine, 0x18), state],
        )?));
    }
    if action >= 6 {
        if action != 6 {
            return Ok(Some(6));
        }
        let engine = rd(c, this, ENGINE);
        let value = rd(c, widget, 0x18);
        let factory = rd(c, engine, 0);
        let state = vcall(c, factory, 0x04, 0x28, &[this, value])?;
        if state == 0 {
            return Ok(Some(0));
        }
        let engine = rd(c, this, ENGINE);
        return Ok(Some(call(
            c,
            UI_STATE_MGR_SWITCH_STATE,
            &[addi(engine, 0x18), state],
        )?));
    }
    if action != 1 {
        return Ok(Some(1));
    }
    let label = rd(c, this, mr::WIDGET_54);
    if label == 0 {
        return Ok(Some(0));
    }
    let value = rd(c, widget, 0x18);
    let slot = |c: &mut Cpu| rd(c, this, mr::SLOT) as i64;
    let string = match value as i64 {
        1 => Some(STR_TITLE_1),
        0 => Some(STR_TITLE_0),
        i64::MIN..=-1 => None,
        2 => Some(if slot(c) <= 0 {
            STR_TITLE_LOCKED_2
        } else {
            STR_TITLE_1
        }),
        3 => Some(if slot(c) < 2 {
            STR_TITLE_LOCKED_3
        } else {
            STR_TITLE_1
        }),
        _ => None,
    };
    let text = match string {
        Some(string) => hash_of(c, string)?,
        None => 0,
    };
    let label = rd(c, this, mr::WIDGET_54);
    vcall(c, label, VTABLE, WIDGET_SET_VISIBLE, &[1])?;
    let label = rd(c, this, mr::WIDGET_54);
    Ok(Some(call(c, UI_TEXT_SET_TEXT_ID, &[label, text])?))
}
pub fn mountain_room_on_widget_action_a(c: &mut Cpu) {
    adapt(c, mountain_room_on_widget_action_a_entry)
}

fn mountain_room_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(mountain_room_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

const STR_TITLE_0: u32 = la(0x0046_0000, 0x7450);
const STR_TITLE_1: u32 = la(0x0046_0000, 0x7460);
const STR_TITLE_LOCKED_2: u32 = la(0x0046_0000, 0x7478);
const STR_TITLE_LOCKED_3: u32 = la(0x0046_0000, 0x7490);

/// `cFEStateMountainRoom_Update` (0x1d3120): polls the image load unless none is requested
/// (the bolt handle word is `-1`), then `cUIState::Update(this)`. Returns its `v0`.
pub fn mountain_room_update(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, mr::FILE_HANDLE) != u64::MAX {
        call(c, MOUNTAIN_ROOM_POLL_IMAGE_LOAD, &[this])?;
    }
    call(c, UISTATE_UPDATE, &[this])
}
pub fn mountain_room_update_a(c: &mut Cpu) {
    adapt(c, mountain_room_update_a_entry)
}

fn mountain_room_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mountain_room_update(c, this)?))
}

/// `cFEStateMountainRoom_RequestImage` (0x1d3160): with no image requested (handle word negative)
/// and a section entry, acquires the bolt file (`entry + 4`, flags `0xa`, priority 1, none).
/// Returns the handle word when one exists, the application when there is no section entry,
/// else the acquire's `v0`.
pub fn mountain_room_request_image(c: &mut Cpu, this: u64) -> R<u64> {
    let handle = rd(c, this, mr::FILE_HANDLE);
    if (handle as i64) >= 0 {
        return Ok(handle);
    }
    let section = rd(c, this, mr::SECTION);
    let app = gpw(c, GP_APP);
    if section == 0 {
        return Ok(app);
    }
    let name = rd(c, section, 4);
    let real_fe = rd(c, app, APP_REAL_FE);
    let character = rd(c, this, mr::CHARACTER);
    let handle = call(
        c,
        BOLT_FILE_ACQUIRE,
        &[addi(real_fe, FILE_CACHE), character, name, 0xa, 1, 0],
    )?;
    wr(c, this, mr::FILE_HANDLE, handle);
    Ok(handle)
}
pub fn mountain_room_request_image_a(c: &mut Cpu) {
    adapt(c, mountain_room_request_image_a_entry)
}

fn mountain_room_request_image_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mountain_room_request_image(c, this)?))
}

/// `cFEStateMountainRoom_ShowImage` (0x1d32e0): shows the state's widgets `+0x48` and, when a
/// texture is loaded (`+0xc4` not negative), `+0x4c`. Returns the texture word when it is negative
/// (the last loaded value), else the second widget's `v0`.
pub fn mountain_room_show_image(c: &mut Cpu, this: u64) -> R<u64> {
    let widget = rd(c, this, mr::WIDGET_48);
    vcall(c, widget, VTABLE, WIDGET_SET_VISIBLE, &[1])?;
    let texture = rd(c, this, mr::TEXTURE);
    if (texture as i64) < 0 {
        return Ok(texture);
    }
    let widget = rd(c, this, mr::WIDGET_4C);
    vcall(c, widget, VTABLE, WIDGET_SET_VISIBLE, &[1])
}
pub fn mountain_room_show_image_a(c: &mut Cpu) {
    adapt(c, mountain_room_show_image_a_entry)
}

fn mountain_room_show_image_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mountain_room_show_image(c, this)?))
}

/// `cFEStateMountainRoom_PollImageLoad` (0x1d31c0): once the bolt file is loaded, makes the
/// image's texture through the graphics manager (slot `0x170`: the file data's pixel pointer, the
/// name `"..."`, flags) into the picture widget `+0x50`, shows the image unless both widgets
/// are already flagged, and releases the file (handle word back to `-1`). Returns the application
/// without a picture widget, 0 while the file loads, else -1.
pub fn mountain_room_poll_image_load(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let real_fe = rd(c, app, APP_REAL_FE);
    let picture = rd(c, this, mr::WIDGET_50);
    let cache = addi(real_fe, FILE_CACHE);
    if picture == 0 {
        return Ok(app);
    }
    let character = rd(c, this, mr::CHARACTER);
    let file = rd(c, this, mr::FILE_HANDLE);
    let loaded = call(c, BOLT_FILE_IS_LOADED, &[cache, character, file])?;
    if loaded == 0 {
        return Ok(0);
    }
    let character = rd(c, this, mr::CHARACTER);
    let file = rd(c, this, mr::FILE_HANDLE);
    let data = call(c, BOLT_FILE_GET_DATA, &[cache, character, file])?;
    let gfx = gpw(c, GP_GFX);
    let pixels = add32(data, rd(c, data, 0x14) as u32);
    let texture = vcall(
        c,
        gfx,
        GFX_VTABLE,
        0x170,
        &[pixels, STR_PICTURE_NAME as u64, 0, 1, u64::MAX],
    )?;
    let picture = rd(c, this, mr::WIDGET_50);
    wr(c, this, mr::TEXTURE, texture);
    wr(c, picture, 0x78, texture);
    wr(c, picture, 0x7c, 0);
    let widget = rd(c, this, mr::WIDGET_48);
    let flagged = flag_bit6(c, widget) != 0;
    if flagged {
        let second = rd(c, this, mr::WIDGET_4C);
        let both = flag_bit6(c, widget) != 0 && second != 0 && flag_bit6(c, second) != 0;
        if !both {
            call(c, MOUNTAIN_ROOM_SHOW_IMAGE, &[this])?;
        }
    }
    let character = rd(c, this, mr::CHARACTER);
    let file = rd(c, this, mr::FILE_HANDLE);
    call(c, BOLT_FILE_RELEASE, &[cache, character, file])?;
    wr(c, this, mr::FILE_HANDLE, u64::MAX);
    Ok(u64::MAX)
}
pub fn mountain_room_poll_image_load_a(c: &mut Cpu) {
    adapt(c, mountain_room_poll_image_load_a_entry)
}

fn mountain_room_poll_image_load_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mountain_room_poll_image_load(c, this)?))
}

const STR_PICTURE_NAME: u32 = la(0x004a_0000, 0x1f40);

/// `cFEStateMountainRoom_UpdateEventIcons` (0x1d3340): walks the 3 x 2 event grid of
/// `DAT_0045aad8` (five signed icon-kind bytes per cell, a negative byte ends a cell); for every
/// listed reward asks `QueryEventReward(player, character, row, column, index)` and gives the
/// next icon widget of that kind (lists at `+0x58`, `+0x6c`, `+0x90`, `+0x9c`, `+0x78`, `+0x84`)
/// the locked (reward below 4) or done icon texture, then shows it. Returns 0.
pub fn mountain_room_update_event_icons(c: &mut Cpu, this: u64) -> R<u64> {
    let mut used = [0u32; 6];
    for row in 0..3u32 {
        for column in 0..4u32 {
            // Only the first two columns hold icons.
            if column >= 2 {
                continue;
            }
            let cell = EVENT_ICON_TABLE + row * 0x28 + column * 10;
            let mut index = 0u32;
            let mut kind = c.lb(cell) as i8;
            if kind < 0 {
                continue;
            }
            loop {
                let player = c.lb(at(this, mr::PLAYER));
                let character = rd(c, this, mr::CHARACTER);
                let reward = call(
                    c,
                    QUERY_EVENT_REWARD,
                    &[player, character, row as u64, column as u64, index as u64],
                )?;
                if (0..6).contains(&kind) {
                    let list = EVENT_ICON_LISTS[kind as usize];
                    let icon = if reward < 4 {
                        rd(c, this, mr::ICON_LOCKED)
                    } else {
                        rd(c, this, mr::ICON_DONE)
                    };
                    let slot = list + 4 * used[kind as usize];
                    let widget = rd(c, this, slot);
                    wr(c, widget, 0x7c, icon);
                    wr(c, widget, 0x78, u64::MAX);
                    let widget = rd(c, this, slot);
                    used[kind as usize] += 1;
                    vcall(c, widget, VTABLE, WIDGET_SET_VISIBLE, &[1])?;
                }
                index += 1;
                if index >= 5 {
                    break;
                }
                kind = c.lb(cell + index * 2) as i8;
                if kind < 0 {
                    break;
                }
            }
        }
    }
    Ok(0)
}
pub fn mountain_room_update_event_icons_a(c: &mut Cpu) {
    adapt(c, mountain_room_update_event_icons_a_entry)
}

fn mountain_room_update_event_icons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mountain_room_update_event_icons(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// MemCardUI (festatetrophyroom.cpp, `cFEMemCard`): the save/load helpers around the global
// memory-card UI object at `gp - 0x10c8`.

/// `gp - 0x10c8`: the memory-card UI object (`cFEMemCard::mInstance`).
const GP_MEM_CARD_UI: i32 = -0x10c8;
/// `gp - 0x1738`: the "save read" flag the chunk reader raises.
const GP_SAVE_READ_FLAG: i32 = -0x1738;

/// `cFEMemCard` field offsets.
mod mcu {
    /// The save type (0 profile, 1 replay, 2 game options).
    pub const MODE: u32 = 0x1bc;
    pub const SLOT: u32 = 0x1c4;
    pub const PLAYER: u32 = 0x1cc;
    /// The read buffer cursor and the start of the allocation.
    pub const READ_BUFFER: u32 = 0x1d0;
    pub const START_BUFFER: u32 = 0x1d4;
    pub const BEGIN_FLAG: u32 = 0x1b0;
    pub const BEGIN_WORD: u32 = 0x1b4;
    /// Set once the whole save is read, until its checksum is verified.
    pub const VERIFY_PENDING: u32 = 0x200;
    /// 1 when the buffer is valid, 2 when it is the save interface's own buffer.
    pub const BUFFER_STATE: u32 = 0x228;
}

const MC_MANAGER_GET: u32 = 0x0022_7f80;
const MC_READ_SAVE_BY_SLOT: u32 = 0x0023_ca28;
const MC_READ_SAVE_CHUNK: u32 = 0x0024_1200;
const BE_GET_SAVE_DATA_SIZE: u32 = 0x0014_e048;
const BE_READ_SAVE_DATA: u32 = 0x0014_e0c0;
const BE_SAVE_GET_SAVE_BUFFER: u32 = 0x0015_2688;
const BE_SAVE_RELEASE_SAVE_BUFFER: u32 = 0x0015_2728;
const BE_SAVE_GET_SYSTEM_SAVE_SIZE: u32 = 0x0015_2948;
const BE_SAVE_GET_PROFILE_SAVE_SIZE: u32 = 0x0015_2ba8;
const BE_SAVE_LOAD_SYSTEM_SAVE: u32 = 0x0015_2bb0;
const BE_SAVE_LOAD_PROFILE_SAVE: u32 = 0x0015_2de0;
const MEM_CARD_ALLOC_READ_BUFFER: u32 = 0x001d_9948;
const MEM_CARD_APPLY_SOUND_MODE: u32 = 0x001d_64c0;
const AUDIO_SET_MUSIC_VOLUME: u32 = 0x0028_7410;
const AUDIO_SET_SFX_VOLUME: u32 = 0x0028_7488;
const AUDIO_SET_SPEECH_VOLUME: u32 = 0x0028_7520;
const AUDIO_SET_MUSIC_CHANNEL_ENABLED: u32 = 0x0028_7558;
const AUDIO_SET_SFX_SUB_CHANNELS_ENABLED: u32 = 0x0028_75d0;
const EA_CRC16: u32 = 0x003e_62d0;
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// The options block (`Cfg_1D5F40()`): its first word holds the sound mode (bits 12-13), the
/// music volume (bits 0-3), the sfx volume (bits 8-11), the speech volume (bits 4-7 of the first
/// byte) and the channel switches (bit 17, bit 16).
const OPTIONS_BLOCK: u32 = la(0x0053_0000, 0x5610);

/// `MemCardUI_ReadSaveChunk` (0x1d5c28): in replay-read mode (the type word is 1) reads the next
/// `size` bytes (at most `0x4000`) of the save into the read buffer. When the whole save is read
/// and not yet verified, checks the Crc16 of the data against the word that ends it: on a match
/// loads the save into the library (and raises the flag at `gp - 0x1738`), on a mismatch releases
/// the buffer and returns 0. Other modes return 1 untouched.
pub fn mem_card_ui_read_save_chunk(c: &mut Cpu, size: u64) -> R<u64> {
    let ui = gpw(c, GP_MEM_CARD_UI);
    let mode = rd(c, ui, mcu::MODE);
    if mode != 1 {
        return Ok(1);
    }
    if rd(c, ui, mcu::VERIFY_PENDING) != 0 {
        wr(c, ui, mcu::VERIFY_PENDING, 0);
        let buffer = rd(c, ui, mcu::READ_BUFFER);
        let library = call(c, BE_GET_INSTANCE, &[])?;
        let total = call(c, BE_GET_SAVE_DATA_SIZE, &[library])?;
        let data = rd(c, ui, mcu::READ_BUFFER);
        let crc = call(c, EA_CRC16, &[data, add32(total, 0xffff_fffc), 0xfbea])?;
        let library = call(c, BE_GET_INSTANCE, &[])?;
        let total = call(c, BE_GET_SAVE_DATA_SIZE, &[library])?;
        let ui = gpw(c, GP_MEM_CARD_UI);
        let cursor = rd(c, ui, mcu::READ_BUFFER);
        let end = add32(cursor, (total as u32).wrapping_sub(4));
        wr(c, ui, mcu::READ_BUFFER, end);
        // The stored checksum: the unaligned word at the end of the data.
        let at_end = end as u32;
        let stored = sx(c.lbu(at_end) as u32
            | (c.lbu(at_end.wrapping_add(1)) as u32) << 8
            | (c.lbu(at_end.wrapping_add(2)) as u32) << 16
            | (c.lbu(at_end.wrapping_add(3)) as u32) << 24);
        let cursor = rd(c, ui, mcu::READ_BUFFER);
        wr(c, ui, mcu::READ_BUFFER, add32(cursor, 4));
        if crc != stored {
            let library = call(c, BE_GET_INSTANCE, &[])?;
            let save = call(c, BE_GET_INTERFACE, &[library, 5])?;
            call(c, BE_SAVE_RELEASE_SAVE_BUFFER, &[save])?;
            let ui = gpw(c, GP_MEM_CARD_UI);
            wr(c, ui, mcu::BUFFER_STATE, 0);
            wr(c, ui, mcu::START_BUFFER, 0);
            wr(c, ui, mcu::READ_BUFFER, 0);
            return Ok(0);
        }
        let address = gp_at(c, GP_SAVE_READ_FLAG);
        c.sw(address, mode);
        let library = call(c, BE_GET_INSTANCE, &[])?;
        call(c, BE_READ_SAVE_DATA, &[library, buffer])?;
    }
    if (size as i64) > 0 {
        let size = if (size as i64) < 0x4001 { size } else { 0x4000 };
        let app = gpw(c, GP_APP);
        let manager = call(c, MC_MANAGER_GET, &[app])?;
        let ui = gpw(c, GP_MEM_CARD_UI);
        let buffer = rd(c, ui, mcu::READ_BUFFER);
        call(c, MC_READ_SAVE_CHUNK, &[manager, buffer, size])?;
        let ui = gpw(c, GP_MEM_CARD_UI);
        let cursor = rd(c, ui, mcu::READ_BUFFER);
        wr(c, ui, mcu::READ_BUFFER, add32(cursor, size as u32));
    }
    Ok(1)
}
pub fn mem_card_ui_read_save_chunk_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_read_save_chunk_a_entry)
}

fn mem_card_ui_read_save_chunk_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let size = a.d(0);
    Ok(Out::raw(mem_card_ui_read_save_chunk(c, size)?))
}

/// `MemCardUI_BeginLoad` (0x1d5df0): starts reading the save the memory-card UI is set up for.
/// Resets the begin words and hands the slot to the card manager; by type: 1 (replay) uses the save
/// interface's own buffer and reads the whole data, 0 (profile) and 2 (game options) allocate a
/// read buffer of the profile / system save size. Returns the UI object for type 1, the read
/// call's answer for 0 and 2, else 1 (type below 1) or 2 (above 2).
pub fn mem_card_ui_begin_load(c: &mut Cpu) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let save = call(c, BE_GET_INTERFACE, &[library, 5])?;
    let app = gpw(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let ui = gpw(c, GP_MEM_CARD_UI);
    let slot = rd(c, ui, mcu::SLOT);
    wr(c, ui, mcu::BEGIN_FLAG, 1);
    wr(c, ui, mcu::BEGIN_WORD, 0);
    wr(c, manager, 0xf8, slot);
    let mode = rd(c, ui, mcu::MODE);
    match mode as i64 {
        1 => {
            wr(c, ui, mcu::BUFFER_STATE, 2);
            let buffer = call(c, BE_SAVE_GET_SAVE_BUFFER, &[save])?;
            let ui = gpw(c, GP_MEM_CARD_UI);
            wr(c, ui, mcu::START_BUFFER, buffer);
            wr(c, ui, mcu::READ_BUFFER, buffer);
            let library = call(c, BE_GET_INSTANCE, &[])?;
            let size = call(c, BE_GET_SAVE_DATA_SIZE, &[library])?;
            let buffer = rd(c, ui, mcu::READ_BUFFER);
            let slot = rd(c, ui, mcu::SLOT);
            call(c, MC_READ_SAVE_BY_SLOT, &[manager, slot, buffer, size])?;
            let ui = gpw(c, GP_MEM_CARD_UI);
            wr(c, ui, mcu::VERIFY_PENDING, mode);
            Ok(ui)
        }
        0 => begin_load_read(c, manager, BE_SAVE_GET_PROFILE_SAVE_SIZE),
        2 => begin_load_read(c, manager, BE_SAVE_GET_SYSTEM_SAVE_SIZE),
        i64::MIN..=-1 => Ok(1),
        _ => Ok(2),
    }
}
pub fn mem_card_ui_begin_load_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_begin_load_a_entry)
}

fn mem_card_ui_begin_load_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_begin_load(c)?))
}

/// The profile / game-options half of `BeginLoad`: allocates the read buffer of the size the save
/// interface reports and starts reading the slot into it.
fn begin_load_read(c: &mut Cpu, manager: u64, size_of: u32) -> R<u64> {
    let size = call(c, size_of, &[])?;
    let ui = gpw(c, GP_MEM_CARD_UI);
    call(c, MEM_CARD_ALLOC_READ_BUFFER, &[ui, size])?;
    let ui = gpw(c, GP_MEM_CARD_UI);
    let buffer = rd(c, ui, mcu::READ_BUFFER);
    let slot = rd(c, ui, mcu::SLOT);
    call(c, MC_READ_SAVE_BY_SLOT, &[manager, slot, buffer, size])
}

/// `MemCardUI_ApplyLoadedData` (0x1d5f40): hands the loaded buffer to the save interface (a
/// profile for type 0, the system save for type 2, which then applies the sound options of the
/// options block to the audio system: sound mode, music / sfx / speech volume, the two channel
/// switches) and, when the buffer is the valid one (state 1), frees it. Returns 0 when the
/// interface rejects the data, else 1.
pub fn mem_card_ui_apply_loaded_data(c: &mut Cpu) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let save = call(c, BE_GET_INTERFACE, &[library, 5])?;
    let ui = gpw(c, GP_MEM_CARD_UI);
    let mode = rd(c, ui, mcu::MODE);
    match mode as i64 {
        0 => {
            let player = rd(c, ui, mcu::PLAYER);
            let buffer = rd(c, ui, mcu::READ_BUFFER);
            if call(c, BE_SAVE_LOAD_PROFILE_SAVE, &[save, buffer, player])? == 0 {
                return Ok(0);
            }
        }
        2 => {
            let buffer = rd(c, ui, mcu::READ_BUFFER);
            if call(c, BE_SAVE_LOAD_SYSTEM_SAVE, &[save, buffer])? == 0 {
                return Ok(0);
            }
            let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
            if audio != 0 {
                apply_sound_options(c)?;
            }
        }
        _ => {}
    }
    let ui = gpw(c, GP_MEM_CARD_UI);
    if rd(c, ui, mcu::BUFFER_STATE) != 1 {
        return Ok(1);
    }
    let start = rd(c, ui, mcu::START_BUFFER);
    let mut ui = gpw(c, GP_MEM_CARD_UI);
    if start != 0 {
        call(c, EA_MEM_FREE, &[start])?;
        ui = gpw(c, GP_MEM_CARD_UI);
    }
    wr(c, ui, mcu::BUFFER_STATE, 0);
    wr(c, ui, mcu::READ_BUFFER, 0);
    wr(c, ui, mcu::START_BUFFER, 0);
    Ok(1)
}
pub fn mem_card_ui_apply_loaded_data_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_apply_loaded_data_a_entry)
}

fn mem_card_ui_apply_loaded_data_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_apply_loaded_data(c)?))
}

/// The sound half of `ApplyLoadedData`: the old body copies the whole options block to its frame
/// before every use; the fields are read from the block itself at the same points (after the
/// preceding call has returned).
fn apply_sound_options(c: &mut Cpu) -> R<()> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 4])?;
    let word = c.lw(OPTIONS_BLOCK);
    call(c, MEM_CARD_APPLY_SOUND_MODE, &[(word >> 12) & 3])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let word = c.lw(OPTIONS_BLOCK);
    call(c, AUDIO_SET_MUSIC_VOLUME, &[audio, word & 0xf])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let word = c.lw(OPTIONS_BLOCK);
    call(c, AUDIO_SET_SFX_VOLUME, &[audio, (word >> 8) & 0xf])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let byte = c.lbu(OPTIONS_BLOCK);
    call(c, AUDIO_SET_SPEECH_VOLUME, &[audio, byte >> 4])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let word = c.lw(OPTIONS_BLOCK);
    call(
        c,
        AUDIO_SET_MUSIC_CHANNEL_ENABLED,
        &[audio, (word >> 17) & 1],
    )?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let half = c.lh(OPTIONS_BLOCK + 2);
    call(c, AUDIO_SET_SFX_SUB_CHANNELS_ENABLED, &[audio, half & 1])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// OVScreenOverlayMenu and OVScreenYNDialogQuitGame (ovtemplatedialog.cpp).

const OV_STATE_OVERLAY_INIT: u32 = 0x0020_a380;
const OV_STATE_OVERLAY_UPDATE: u32 = 0x0020_e900;
const UI_SCREEN_LOOKUP_VALUE: u32 = 0x0039_c778;
const UI_STATE_MGR_CLOSE_TOP_STATES: u32 = 0x0039_f190;
/// The overlay base vtable the destructors leave and both constructors store first, then the
/// screen's own.
const OVERLAY_BASE_VTABLE: u32 = la(0x0047_0000, 0x4e08);
const OVERLAY_MENU_VTABLE: u32 = la(0x0047_0000, 0x4d30);
const YN_DIALOG_QUIT_GAME_VTABLE: u32 = la(0x0047_0000, 0x48f8);
/// The `"overlayMenu"` group, the format `"overlayOpt%d"` of its five buttons and the table of
/// their text names (`kT_CMNContinue`, ...).
const STR_OVERLAY_MENU: u32 = la(0x0047_0000, -0x1af0);
const OVERLAY_BUTTON_TEXTS: u32 = la(0x0044_0000, 0x1d10);
/// `gp - 0x890`: the first button's text index; `gp - 0x9f4`: the "action chosen" flag;
/// `gp - 0x204`: the dialog's choice object.
const GP_OVERLAY_TEXT_INDEX: i32 = -0x890;
const GP_OVERLAY_ACTION_FLAG: i32 = -0x9f4;
const GP_DIALOG_CHOICE: i32 = -0x204;
const WIDGET_SET_ENABLED: u32 = 0x40;
const GROUP_FLAGS: u32 = 0x90;
const STR_QUIT_DIALOG_SCRIPT: u32 = la(0x0047_0000, -0x1fb0);

/// `OVScreenOverlayMenu_Init` (0x20d1d8): `cOVStateOverlay::Init(this, ...)` with the entry lanes,
/// the `"overlayMenu"` group flagged with bit 8 (no null check), then the five `"overlayOpt<n>"`
/// buttons: button 0 gets the text of the index at `gp - 0x890` (and keeps it at `+0x18`), the
/// others are hidden and disabled. The button names are formatted natively. Returns 0.
pub fn ov_screen_overlay_menu_init(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, OV_STATE_OVERLAY_INIT, &[this, a1, a2, a3])?;
    let name = hash_of(c, STR_OVERLAY_MENU)?;
    let screen = rd(c, this, SCREEN);
    let group = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    let flags = rd(c, group, GROUP_FLAGS) | 8;
    wr(c, group, GROUP_FLAGS, flags);
    for index in 0..5u32 {
        let name = sx(str_hash_bytes(format!("overlayOpt{index}").as_bytes()));
        let screen = rd(c, this, SCREEN);
        let button = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
        if button == 0 {
            continue;
        }
        if index == 0 {
            let address = gp_at(c, GP_OVERLAY_TEXT_INDEX);
            let text = c.lw(address);
            let entry = add32(sx((text as u32) << 2), OVERLAY_BUTTON_TEXTS);
            let string = c.lw(entry as u32);
            let id = call(c, STR_HASH, &[string])?;
            call(c, UI_TEXT_SET_TEXT_ID, &[button, id])?;
            wr(c, button, 0x18, text);
        } else {
            wcall(c, button, WIDGET_SET_VISIBLE, &[0])?;
            wcall(c, button, WIDGET_SET_ENABLED, &[1])?;
        }
    }
    Ok(0)
}
pub fn ov_screen_overlay_menu_init_a(c: &mut Cpu) {
    adapt(c, ov_screen_overlay_menu_init_a_entry)
}

fn ov_screen_overlay_menu_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_screen_overlay_menu_init(c, this, a1, a2, a3)?))
}

/// `OVScreenOverlayMenu_OnWidgetNotify` (0x20d308): `0x101` for notification 6, else 0.
pub fn ov_screen_overlay_menu_on_widget_notify(_c: &mut Cpu, notification: u64) -> u64 {
    if notification == 6 { 0x101 } else { 0 }
}
pub fn ov_screen_overlay_menu_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, ov_screen_overlay_menu_on_widget_notify_a_entry)
}

fn ov_screen_overlay_menu_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let notification = a.d(2);
    Ok(Out::raw(ov_screen_overlay_menu_on_widget_notify(
        c,
        notification,
    )))
}

/// `OVScreenOverlayMenu_OnWidgetAction` (0x20d318): 5 without a widget; action 5 raises the
/// "action chosen" flag at `gp - 0x9f4`; returns 1 for every action of a widget.
pub fn ov_screen_overlay_menu_on_widget_action(c: &mut Cpu, widget: u64, action: u64) -> u64 {
    if widget == 0 {
        return 5;
    }
    if action == 5 {
        let address = gp_at(c, GP_OVERLAY_ACTION_FLAG);
        c.sw(address, 1);
    }
    1
}
pub fn ov_screen_overlay_menu_on_widget_action_a(c: &mut Cpu) {
    adapt(c, ov_screen_overlay_menu_on_widget_action_a_entry)
}

fn ov_screen_overlay_menu_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    let action = a.d(2);
    Ok(Out::raw(ov_screen_overlay_menu_on_widget_action(
        c, widget, action,
    )))
}

/// `OVScreenYNDialogQuitGame_Update` (0x20dbd0): `cOVStateOverlay::Update(this)`; when the
/// dialog's choice object (`gp - 0x204`) is not both flagged at `+0x64` and `+0x68`, looks up the
/// quit script's value on the screen, starts it (unless the lookup says `0xffff`) and closes the
/// top state of the engine's state manager. Returns the last call's answer, or (both flags set)
/// the `+0x64` word.
pub fn ov_screen_yn_dialog_quit_game_update(c: &mut Cpu, this: u64) -> R<u64> {
    let updated = call(c, OV_STATE_OVERLAY_UPDATE, &[this])?;
    let choice = gpw(c, GP_DIALOG_CHOICE);
    if choice == 0 {
        return Ok(updated);
    }
    if rd(c, choice, 0x68) != 0 {
        let chosen = rd(c, choice, 0x64);
        if chosen != 0 {
            return Ok(chosen);
        }
    }
    let name = hash_of(c, STR_QUIT_DIALOG_SCRIPT)?;
    let screen = rd(c, this, SCREEN);
    let value = call(c, UI_SCREEN_LOOKUP_VALUE, &[screen, name])?;
    if value != 0xffff {
        let screen = rd(c, this, SCREEN);
        call(c, UI_SCREEN_START_THREAD, &[screen, value & 0xffff, 1])?;
    }
    let engine = rd(c, this, ENGINE);
    call(c, UI_STATE_MGR_CLOSE_TOP_STATES, &[addi(engine, 0x18), 1])
}
pub fn ov_screen_yn_dialog_quit_game_update_a(c: &mut Cpu) {
    adapt(c, ov_screen_yn_dialog_quit_game_update_a_entry)
}

fn ov_screen_yn_dialog_quit_game_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ov_screen_yn_dialog_quit_game_update(c, this)?))
}

/// `OVScreenOverlayMenu_dtor` / `OVScreenYNDialogQuitGame_dtor` (0x21c708, 0x21c928): the overlay
/// base vtable, then the `cUIState` destructor with the caller's lanes. Returns its `v0`.
fn overlay_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, OVERLAY_BASE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, a1, a2, a3])
}

pub fn ov_screen_overlay_menu_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    overlay_dtor(c, this, a1, a2, a3)
}
pub fn ov_screen_overlay_menu_dtor_a(c: &mut Cpu) {
    adapt(c, ov_screen_overlay_menu_dtor_a_entry)
}

fn ov_screen_overlay_menu_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_screen_overlay_menu_dtor(c, this, a1, a2, a3)?))
}

pub fn ov_screen_yn_dialog_quit_game_dtor(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    overlay_dtor(c, this, a1, a2, a3)
}
pub fn ov_screen_yn_dialog_quit_game_dtor_a(c: &mut Cpu) {
    adapt(c, ov_screen_yn_dialog_quit_game_dtor_a_entry)
}

fn ov_screen_yn_dialog_quit_game_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_screen_yn_dialog_quit_game_dtor(
        c, this, a1, a2, a3,
    )?))
}

/// The shared constructor body: the `cUIState` constructor with the caller's lanes, the dialog's
/// third argument at `+0x98`, three words cleared, the overlay base vtable then the screen's own,
/// and the default text id halfword (`0x4a2088`) at `+0x58`. Returns `this`.
fn overlay_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64, vtable: u32) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, 0x98, a2);
    wr(c, this, 0x48, 0);
    wr(c, this, VTABLE, OVERLAY_BASE_VTABLE as u64);
    wr(c, this, 0x4c, 0);
    wr(c, this, 0x54, 0);
    let text = c.lhu(OVERLAY_DEFAULT_TEXT);
    wr(c, this, VTABLE, vtable as u64);
    c.sh(at(this, 0x58), text);
    Ok(this)
}

/// The halfword the overlay constructors copy to `+0x58`.
const OVERLAY_DEFAULT_TEXT: u32 = la(0x004a_0000, 0x2088);

/// `OVScreenOverlayMenu_ctor` (0x21c730).
pub fn ov_screen_overlay_menu_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    overlay_ctor(c, this, a1, a2, a3, OVERLAY_MENU_VTABLE)
}
pub fn ov_screen_overlay_menu_ctor_a(c: &mut Cpu) {
    adapt(c, ov_screen_overlay_menu_ctor_a_entry)
}

fn ov_screen_overlay_menu_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_screen_overlay_menu_ctor(c, this, a1, a2, a3)?))
}

/// `OVScreenYNDialogQuitGame_ctor` (0x21c950): the shared body, its own vtable, and `+0x9c = 1`.
pub fn ov_screen_yn_dialog_quit_game_ctor(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    overlay_ctor(c, this, a1, a2, a3, YN_DIALOG_QUIT_GAME_VTABLE)?;
    wr(c, this, 0x9c, 1);
    Ok(this)
}
pub fn ov_screen_yn_dialog_quit_game_ctor_a(c: &mut Cpu) {
    adapt(c, ov_screen_yn_dialog_quit_game_ctor_a_entry)
}

fn ov_screen_yn_dialog_quit_game_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_screen_yn_dialog_quit_game_ctor(
        c, this, a1, a2, a3,
    )?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenProfileSavePDA (ovstateprofile.cpp): the profile-save PDA overlay over the memory-card
// state base.

/// The `OVScreenProfileSavePDA` vtable (the destructors leave it behind).
const PDA_VTABLE: u32 = la(0x0047_0000, 0x2928);
/// The screen's name (`"121Profilesave_pda"`) and the `"player%d"` slot object names.
const STR_PDA_SCREEN: u32 = la(0x0047_0000, 0x1d50);
/// The widgets the action-button helpers show and hide.
const STR_PDA_BUTTON_A: u32 = la(0x004a_0000, 0x2090);
const STR_PDA_BUTTON_B: u32 = la(0x004a_0000, 0x2568);
const STR_PDA_BUTTON_C: u32 = la(0x0047_0000, 0x1db0);
const STR_PDA_BUTTON_D: u32 = la(0x004a_0000, 0x20a0);
const MEM_CARD_STATE_BASE_CTOR: u32 = 0x001d_53b0;
const MEM_CARD_STATE_BASE_DTOR: u32 = 0x001d_5428;
const MEM_CARD_STATE_BASE_SHUTDOWN: u32 = 0x001d_58b8;
const PDA_TEMPLATE_OPEN: u32 = 0x0020_d110;
const PDA_RESET_SLOT_LIST: u32 = 0x0021_1270;
const PDA_REFRESH_CARD_INFO: u32 = 0x0021_1380;
const PDA_INIT_SLOT_LABELS: u32 = 0x0021_2080;
const BE_PLAYER_GET_PAD_INDEX_BY_SLOT: u32 = 0x0014_7318;
const UI_STATE_MGR_CLOSE_TOP_STATE_AND_POPUPS: u32 = 0x0039_f718;
const GAME_MODULE_QUIT_TO_LOAD_SCREEN: u32 = 0x0023_0488;
/// The system record whose byte `+0x49` says how many pads play (`2`: two).
const SYSTEM_RECORD: u32 = la(0x0053_0000, 0x5bc8);

/// `OVScreenProfileSavePDA` field offsets.
mod pda {
    pub const STATE_ID: u32 = 0x0c;
    pub const SAVE_PENDING: u32 = 0x1c0;
    pub const PAD_INDEX: u32 = 0x1cc;
    pub const CLOSE_DONE: u32 = 0x1ac;
    pub const SHUTDOWN_WORD: u32 = 0x1a4;
    pub const SCREEN_MODE: u32 = 0x214;
    pub const HIDE_C: u32 = 0x220;
    pub const HIDE_B: u32 = 0x224;
    pub const SHOW_FLAG: u32 = 0x22c;
    pub const SHOWN: u32 = 0x230;
    pub const OWNER_WORD: u32 = 0x278;
}

/// Lends `text` (NUL-terminated) as read-only scratch below `sp` to one call.
fn with_text<T>(c: &mut Cpu, text: &str, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    lend(c, 0x20, |c, buffer| {
        for (index, byte) in text.bytes().chain([0]).enumerate() {
            c.sb(buffer + index as u32, byte as u64);
        }
        f(c, buffer)
    })
}

/// `OVScreenProfileSavePDA_ctor` (0x211088): the memory-card state base constructor (`a2 = 0`,
/// the caller's other lanes), the state's constants, the owner word (`a3`) at `+0x278`, and the pad
/// slot whose pad index matches the caller's mask: `(a2 & 0xff) >> 1` is shifted by 2, 3, ...
/// until it reaches zero, which gives the index to look for among the one or two (system record
/// `+0x49 == 2`) pad slots. Returns `this`.
pub fn ov_screen_profile_save_pda_ctor(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    call(c, MEM_CARD_STATE_BASE_CTOR, &[this, a1, 0, a3])?;
    let mut mask = ((a2 & 0xff) >> 1) as i64;
    wr(c, this, pda::STATE_ID, 0x24);
    wr(c, this, VTABLE, PDA_VTABLE as u64);
    wr(c, this, pda::OWNER_WORD, a3);
    wr(c, this, pda::PAD_INDEX, 0);
    wr(c, this, pda::SHOW_FLAG, 0);
    wr(c, this, pda::SHOWN, 0);
    let mut pad = 0u64;
    if mask != 0 {
        let mut shift = 2i64;
        while shift < 9 {
            mask = ((mask as i32) >> (shift & 31)) as i64 & 0xff;
            if mask == 0 {
                pad = sx((shift - 1) as u32);
                break;
            }
            shift += 1;
        }
    }
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let players = call(c, BE_GET_INTERFACE, &[library, 1])?;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 0])?;
    let two_pads = c.lb(SYSTEM_RECORD + 0x49) == 2;
    let count = if two_pads { 2 } else { 1 };
    for slot in 0..count {
        let index = call(c, BE_PLAYER_GET_PAD_INDEX_BY_SLOT, &[players, slot])?;
        if index == pad {
            wr(c, this, pda::PAD_INDEX, slot);
            break;
        }
    }
    Ok(this)
}
pub fn ov_screen_profile_save_pda_ctor_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_ctor_a_entry)
}

fn ov_screen_profile_save_pda_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_screen_profile_save_pda_ctor(
        c, this, a1, a2, a3,
    )?))
}

/// `OVScreenProfileSavePDA_Init` (0x2111a0): creates and starts the `"121Profilesave_pda"` screen on
/// the state's engine (the engine word is read before the hash call), opens the PDA template, sets
/// the slot labels and runs `cOVStateOverlay::Init`. Returns its `v0`.
pub fn ov_screen_profile_save_pda_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = hash_of(c, STR_PDA_SCREEN)?;
    let screen = call(c, UI_ENGINE_CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, UI_SCREEN_START_THREAD, &[screen, 0, 0])?;
    }
    call(c, PDA_TEMPLATE_OPEN, &[])?;
    call(c, PDA_INIT_SLOT_LABELS, &[this])?;
    call(c, OV_STATE_OVERLAY_INIT, &[this])
}
pub fn ov_screen_profile_save_pda_init_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_init_a_entry)
}

fn ov_screen_profile_save_pda_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ov_screen_profile_save_pda_init(c, this)?))
}

/// `OVScreenProfileSavePDA_v26` (0x211220): flags the card info for display when a save is pending
/// (`+0x1c0`), then refreshes the card info (screen mode 3) or resets the slot list. Returns the
/// callee's `v0`.
pub fn ov_screen_profile_save_pda_v26(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, pda::SAVE_PENDING) != 0 {
        wr(c, this, pda::SHOW_FLAG, 1);
    }
    if rd(c, this, pda::SCREEN_MODE) == 3 {
        call(c, PDA_REFRESH_CARD_INFO, &[this])
    } else {
        call(c, PDA_RESET_SLOT_LIST, &[this])
    }
}
pub fn ov_screen_profile_save_pda_v26_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_v26_a_entry)
}

fn ov_screen_profile_save_pda_v26_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ov_screen_profile_save_pda_v26(c, this)?))
}

/// `OVScreenProfileSavePDA_ResetSlotList` (0x211270): when the state says (virtual slot `0x150`)
/// and the card manager's device answers (slot `0x1a8`), sets the state's mode 3 (slot `0x118`) and
/// refreshes the card info. Otherwise hides and disables the six `"player<n>"` slot objects (the
/// names are formatted natively; the objects are not null-checked). Returns 0 for the latter.
pub fn ov_screen_profile_save_pda_reset_slot_list(c: &mut Cpu, this: u64) -> R<u64> {
    if vcall(c, this, VTABLE, 0x150, &[])? != 0 {
        let app = gpw(c, GP_APP);
        let manager = call(c, MC_MANAGER_GET, &[app])?;
        let device = rd(c, manager, 0x434);
        if vcall(c, device, 0, 0x1a8, &[])? != 0 {
            vcall(c, this, VTABLE, 0x118, &[3])?;
            return call(c, PDA_REFRESH_CARD_INFO, &[this]);
        }
    }
    for index in 1..7u32 {
        let name = sx(str_hash_bytes(format!("player{index}").as_bytes()));
        let screen = rd(c, this, SCREEN);
        let slot = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
        wcall(c, slot, 0xc8, &[0])?;
        wcall(c, slot, WIDGET_SET_ENABLED, &[1])?;
    }
    Ok(0)
}
pub fn ov_screen_profile_save_pda_reset_slot_list_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_reset_slot_list_a_entry)
}

fn ov_screen_profile_save_pda_reset_slot_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ov_screen_profile_save_pda_reset_slot_list(
        c, this,
    )?))
}

/// `OVScreenProfileSavePDA_v37` (0x211850): `show` (1, or the caller's `a1` while the show flag
/// `+0x22c` is set) becomes the new shown state at `+0x230`; when it changed, the four buttons are
/// set to the opposite flag (the first and last are null-checked). Returns the last button call's
/// answer (0 for a missing last button), or the show flag word when nothing changed.
pub fn ov_state_profile_hide_action_buttons(c: &mut Cpu, this: u64, a1: u64) -> R<u64> {
    let mut show = 1u64;
    let flag = rd(c, this, pda::SHOW_FLAG);
    let shown = rd(c, this, pda::SHOWN);
    if flag != 0 {
        show = a1;
    }
    let hide = show ^ 1;
    if shown == show {
        return Ok(flag);
    }
    let name = hash_of(c, STR_PDA_BUTTON_A)?;
    let screen = rd(c, this, SCREEN);
    let button = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    if button != 0 {
        wcall(c, button, WIDGET_SET_VISIBLE, &[hide])?;
    }
    for string in [STR_PDA_BUTTON_B, STR_PDA_BUTTON_C] {
        let name = hash_of(c, string)?;
        let screen = rd(c, this, SCREEN);
        let button = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
        wcall(c, button, WIDGET_SET_VISIBLE, &[hide])?;
    }
    let name = hash_of(c, STR_PDA_BUTTON_D)?;
    let screen = rd(c, this, SCREEN);
    let mut result = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    if result != 0 {
        let button = result;
        result = wcall(c, button, WIDGET_SET_VISIBLE, &[hide])?;
    }
    wr(c, this, pda::SHOWN, show);
    Ok(result)
}
pub fn ov_state_profile_hide_action_buttons_a(c: &mut Cpu) {
    adapt(c, ov_state_profile_hide_action_buttons_a_entry)
}

fn ov_state_profile_hide_action_buttons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(ov_state_profile_hide_action_buttons(c, this, a1)?))
}

/// `OVScreenProfileSavePDA_v38` (0x211970): `hide = a1 ^ 1` goes to the third and fourth buttons
/// (no null checks) and to `+0x220`. Returns the last button call's answer.
pub fn ov_screen_profile_save_pda_v38(c: &mut Cpu, this: u64, a1: u64) -> R<u64> {
    let hide = a1 ^ 1;
    let name = hash_of(c, STR_PDA_BUTTON_C)?;
    let screen = rd(c, this, SCREEN);
    let button = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    wcall(c, button, WIDGET_SET_VISIBLE, &[hide])?;
    let name = hash_of(c, STR_PDA_BUTTON_D)?;
    let screen = rd(c, this, SCREEN);
    let button = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    let result = wcall(c, button, WIDGET_SET_VISIBLE, &[hide])?;
    wr(c, this, pda::HIDE_C, hide);
    Ok(result)
}
pub fn ov_screen_profile_save_pda_v38_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_v38_a_entry)
}

fn ov_screen_profile_save_pda_v38_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(ov_screen_profile_save_pda_v38(c, this, a1)?))
}

/// `OVScreenProfileSavePDA_v39` (0x211a08): `hide = a2 ^ 1` goes to the second button, `+0x224`,
/// and the first button (looked up first; no null checks). Returns the last call's answer.
pub fn ov_state_profile_hide_main_button(c: &mut Cpu, this: u64, a2: u64) -> R<u64> {
    let hide = a2 ^ 1;
    let name = hash_of(c, STR_PDA_BUTTON_A)?;
    let screen = rd(c, this, SCREEN);
    let first = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    let name = hash_of(c, STR_PDA_BUTTON_B)?;
    let screen = rd(c, this, SCREEN);
    let second = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    wcall(c, second, WIDGET_SET_VISIBLE, &[hide])?;
    wr(c, this, pda::HIDE_B, hide);
    wcall(c, first, WIDGET_SET_VISIBLE, &[hide])
}
pub fn ov_state_profile_hide_main_button_a(c: &mut Cpu) {
    adapt(c, ov_state_profile_hide_main_button_a_entry)
}

fn ov_state_profile_hide_main_button_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    Ok(Out::raw(ov_state_profile_hide_main_button(c, this, a2)?))
}

/// `OVScreenProfileSavePDA_v33` (0x211aa8): the close action, once: unless done (`+0x1ac`), quits
/// to the load screen when the owner word (`+0x278`) is `0x18`, else closes the engine's top
/// states and popups. Marks it done and returns 1.
pub fn ov_screen_profile_save_pda_v33(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, pda::CLOSE_DONE) == 0 {
        if rd(c, this, pda::OWNER_WORD) != 0x18 {
            let engine = rd(c, this, ENGINE);
            call(
                c,
                UI_STATE_MGR_CLOSE_TOP_STATE_AND_POPUPS,
                &[addi(engine, 0x18)],
            )?;
        } else {
            let app = gpw(c, GP_APP);
            let module = rd(c, app, 0x84);
            call(c, GAME_MODULE_QUIT_TO_LOAD_SCREEN, &[module, 0])?;
        }
    }
    wr(c, this, pda::CLOSE_DONE, 1);
    Ok(1)
}
pub fn ov_screen_profile_save_pda_v33_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_v33_a_entry)
}

fn ov_screen_profile_save_pda_v33_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ov_screen_profile_save_pda_v33(c, this)?))
}

/// `OVScreenProfileSavePDA_Shutdown` (0x211b10): the memory-card state base shutdown (the entry
/// lanes), then `+0x1a4` cleared. Returns the shutdown's `v0`.
pub fn ov_screen_profile_save_pda_shutdown(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let result = call(c, MEM_CARD_STATE_BASE_SHUTDOWN, &[this, a1, a2, a3])?;
    wr(c, this, pda::SHUTDOWN_WORD, 0);
    Ok(result)
}
pub fn ov_screen_profile_save_pda_shutdown_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_shutdown_a_entry)
}

fn ov_screen_profile_save_pda_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_screen_profile_save_pda_shutdown(
        c, this, a1, a2, a3,
    )?))
}

/// `OVScreenProfileSavePDA_OnWidgetNotify` (0x211b38): for notifications 6 and 8 asks the card
/// manager's device (`+0x434`, slot `0x1b0`, with the word at `+0x428`) and answers `0x101` when it
/// says yes, `0x100` otherwise; 9 answers `0x100`, everything else `0x101`.
pub fn ov_screen_profile_save_pda_on_widget_notify(c: &mut Cpu, notification: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    match notification {
        6 | 8 => {
            let device = rd(c, manager, 0x434);
            let argument = rd(c, manager, 0x428);
            let asked = vcall(c, device, 0, 0x1b0, &[argument])?;
            Ok(if asked != 0 { 0x101 } else { 0x100 })
        }
        9 => Ok(0x100),
        _ => Ok(0x101),
    }
}
pub fn ov_screen_profile_save_pda_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_on_widget_notify_a_entry)
}

fn ov_screen_profile_save_pda_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let notification = a.d(2);
    Ok(Out::raw(ov_screen_profile_save_pda_on_widget_notify(
        c,
        notification,
    )?))
}

/// `OVScreenProfileSavePDA_InitSlotLabels` (0x212080): for the six slots, sets the text of the
/// `"<n>"` object (the native text lent as scratch) and the index `n - 1` into the `"player<n>"`
/// object (no null checks). Returns 0.
pub fn ov_screen_profile_save_pda_init_slot_labels(c: &mut Cpu, this: u64) -> R<u64> {
    for number in 1..7u32 {
        let text = format!("{number}");
        let name = sx(str_hash_bytes(text.as_bytes()));
        let screen = rd(c, this, SCREEN);
        let label = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
        with_text(c, &text, |c, buffer| {
            call(c, UI_TEXT_SET_STRING, &[label, buffer as u64])
        })?;
        let name = sx(str_hash_bytes(format!("player{number}").as_bytes()));
        let screen = rd(c, this, SCREEN);
        let slot = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
        wr(c, slot, 0x18, (number - 1) as u64);
    }
    Ok(0)
}
pub fn ov_screen_profile_save_pda_init_slot_labels_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_init_slot_labels_a_entry)
}

fn ov_screen_profile_save_pda_init_slot_labels_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ov_screen_profile_save_pda_init_slot_labels(
        c, this,
    )?))
}

/// `OVScreen_DebugPrintfStub` (0x212680): a stub that only spills its registers into its own dead
/// frame; returns its first argument.
pub fn ov_screen_debug_printf_stub(_c: &mut Cpu, a0: u64) -> u64 {
    a0
}
pub fn ov_screen_debug_printf_stub_a(c: &mut Cpu) {
    adapt(c, ov_screen_debug_printf_stub_a_entry)
}

fn ov_screen_debug_printf_stub_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    Ok(Out::raw(ov_screen_debug_printf_stub(c, a0)))
}

/// `OVScreenProfileSavePDA_dtor` (0x221d88): the PDA vtable, then the memory-card state base
/// destructor with the caller's lanes. Returns its `v0`.
pub fn ov_screen_profile_save_pda_dtor(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    wr(c, this, VTABLE, PDA_VTABLE as u64);
    call(c, MEM_CARD_STATE_BASE_DTOR, &[this, a1, a2, a3])
}
pub fn ov_screen_profile_save_pda_dtor_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_dtor_a_entry)
}

fn ov_screen_profile_save_pda_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_screen_profile_save_pda_dtor(
        c, this, a1, a2, a3,
    )?))
}

/// `OVScreenProfileSavePDA_ctor_2` (0x221db0): the memory-card state base constructor (`a1 = a2 =
/// 0`, the entry `a3`), then the PDA vtable. Returns `this`.
pub fn ov_screen_profile_save_pda_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, MEM_CARD_STATE_BASE_CTOR, &[this, 0, 0, a3])?;
    wr(c, this, VTABLE, PDA_VTABLE as u64);
    Ok(this)
}
pub fn ov_screen_profile_save_pda_ctor_2_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_ctor_2_a_entry)
}

fn ov_screen_profile_save_pda_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(ov_screen_profile_save_pda_ctor_2(c, this, a3)?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenProfileSavePDA_RefreshCardInfo and _OnWidgetAction (ovstateprofile.cpp).

/// Runs `f` with `text` (UTF-16, NUL-terminated) lent as read-only scratch below `sp`.
fn with_wide<T>(c: &mut Cpu, text: &[u16], f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let bytes = (((text.len() as u32 + 1) * 2) + 15) & !15;
    lend(c, bytes, |c, buffer| {
        for (index, unit) in text.iter().chain([&0u16]).enumerate() {
            c.sh(buffer + 2 * index as u32, *unit as u64);
        }
        f(c, buffer)
    })
}

/// Runs `f` with `text` (bytes) and a NUL lent as read-only scratch below `sp`.
fn with_bytes<T>(c: &mut Cpu, text: &[u8], f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let bytes = ((text.len() as u32 + 1) + 15) & !15;
    lend(c, bytes, |c, buffer| {
        for (index, byte) in text.iter().chain([&0u8]).enumerate() {
            c.sb(buffer + index as u32, *byte as u64);
        }
        f(c, buffer)
    })
}

/// The card manager's fields: the device object (`+0x434`, its table at `+0`), the selected slot
/// (`+0x428`) and the word `OnWidgetAction` stores the chosen slot in (`+0xf8`).
const MC_DEVICE_FIELD: u32 = 0x434;
const MC_SELECTED_SLOT: u32 = 0x428;
const MC_CHOSEN_SLOT: u32 = 0xf8;
/// The manager's own table (`+0x748`), slot `8`.
const MC_STATE_TABLE: u32 = 0x748;
/// `cUIText` calls: `SetWrappedWideString(text, wide)`, `SetWideString(text, wide)`.
const UI_TEXT_SET_WRAPPED_WIDE: u32 = 0x003a_0d00;
const UI_TEXT_SET_WIDE: u32 = 0x003a_0e90;
const MC_OVERLAY_CLOSE: u32 = 0x001d_8240;
const PDA_DIR_INFO_INDEX: u32 = 0x001d_97e0;
const STR_CARD_DEVICE_TEXT: u32 = la(0x0047_0000, 0x1d78);
const STR_CARD_DEVICE_NAME: u32 = la(0x0047_0000, 0xf0);
const STR_CARD_SLOT_FORMAT: u32 = la(0x0047_0000, 0x1d68);
const STR_CARD_ARROW_A: u32 = la(0x0047_0000, 0x1d90);
const STR_CARD_ARROW_B: u32 = la(0x0047_0000, 0x1da0);
/// The colour (4 floats) the device name is drawn in.
const CARD_NAME_COLOUR: u32 = la(0x004c_0000, 0x66c8);
/// `cOVScreenProfileSavePDA` fields: the device's slot (`+0x21c`), the slot text (`+0x234`).
const PDA_DEVICE_SLOT: u32 = 0x21c;
const PDA_SLOT_TEXT: u32 = 0x234;
/// Widget slots: `SetStatic` (`+0x40`) and the second state flag (`+0xc8`).
const WIDGET_SET_STATIC: u32 = 0x40;
const WIDGET_SET_FLAG: u32 = 0xc8;

/// `OVScreenProfileSavePDA_RefreshCardInfo` (0x211380): refreshes the memory-card page. When the
/// screen is in the right state (virtual slot `0x150`): with no card the overlay is closed and the
/// slot list reset (end); otherwise the screen goes to mode 3 (slot `0x118`). Then the device's
/// text (`MCManager_GetCardErrorText` of the selected slot, an owned value: lent only to the
/// wrapped-text call), the selected slot into `+0x21c`, the device name object (its colour copied
/// from rodata, its text filled by the device's slot `0x200` into a lent buffer, a real boundary),
/// the six slot objects `player<n>` (the slot text the device writes at `+0x234`, then the object
/// enabled and flagged by the device's predicates) and the two directory arrows (visible when the
/// directory has an entry before/after). Nothing is returned.
///
/// Not reproduced: the stale `a1`..`a3` lanes of calls the old body left unset, and the card text
/// buffer when the card answers nothing (the old body then passed whatever the stack held; an
/// empty text is passed instead).
pub fn ov_screen_profile_save_pda_refresh_card_info(c: &mut Cpu, this: u64) -> R<()> {
    let app = gpw(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    if vcall(c, this, VTABLE, 0x150, &[])? != 0 {
        let device = rd(c, manager, MC_DEVICE_FIELD);
        if vcall(c, device, 0, 0x1a8, &[])? == 0 {
            call(c, MC_OVERLAY_CLOSE, &[])?;
            call(c, PDA_RESET_SLOT_LIST, &[this])?;
            return Ok(());
        }
        if rd(c, this, pda::SCREEN_MODE) != 3 {
            vcall(c, this, VTABLE, 0x118, &[3])?;
        }
    }
    if vcall(c, this, VTABLE, 0x150, &[])? == 0 {
        return Ok(());
    }
    let selected = rd(c, manager, MC_SELECTED_SLOT);
    let text = ssx3_game_movie::movieplayer::get_card_error_text_value(
        c,
        manager as u32,
        selected as u32,
    )?
    .unwrap_or_default();
    let name = hash_of(c, STR_CARD_DEVICE_TEXT)?;
    let screen = rd(c, this, SCREEN);
    let label = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    with_wide(c, &text, |c, buffer| {
        call(c, UI_TEXT_SET_WRAPPED_WIDE, &[label, buffer as u64])
    })?;
    let selected = rd(c, manager, MC_SELECTED_SLOT);
    wr(c, this, PDA_DEVICE_SLOT, selected);
    vcall(c, this, VTABLE, 0x158, &[])?;
    let name = hash_of(c, STR_CARD_DEVICE_NAME)?;
    let screen = rd(c, this, SCREEN);
    let device_label = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    for word in 0..4 {
        let value = c.lw(CARD_NAME_COLOUR + 4 * word);
        c.sw(at(device_label, 0x88 + 4 * word), value);
    }
    let device = rd(c, manager, MC_DEVICE_FIELD);
    // Real boundary: the device's virtual slot fills the lent buffer, the text call reads it.
    lend(c, 0x640, |c, buffer| {
        vcall(c, device, 0, 0x200, &[buffer as u64])?;
        call(c, UI_TEXT_SET_WIDE, &[device_label, buffer as u64])
    })?;
    wcall(c, device_label, WIDGET_SET_VISIBLE, &[0])?;
    let slot_text = addi(this, PDA_SLOT_TEXT as i32);
    let mut first = false;
    for number in 1..7u32 {
        let object_name = sprintf_guest_format(c, STR_CARD_SLOT_FORMAT, &[Arg::Int(number as u64)]);
        let name = sx(str_hash_bytes(&object_name));
        let screen = rd(c, this, SCREEN);
        let row = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
        let index = (number - 1) as u64;
        let device = rd(c, manager, MC_DEVICE_FIELD);
        vcall(c, device, 0, 0x70, &[index, slot_text])?;
        call(c, UI_TEXT_SET_WIDE, &[row, slot_text])?;
        let device = rd(c, manager, MC_DEVICE_FIELD);
        let mut plain = vcall(c, device, 0, 0x218, &[index])? == 0;
        if plain {
            let device = rd(c, manager, MC_DEVICE_FIELD);
            plain = vcall(c, device, 0, 0x210, &[index])? == 0;
        }
        if plain {
            let device = rd(c, manager, MC_DEVICE_FIELD);
            plain = vcall(c, device, 0, 0x1b8, &[])? != 0;
        }
        if plain {
            if !first {
                first = true;
                wcall(c, row, WIDGET_SET_STATIC, &[0])?;
            } else {
                wcall(c, row, WIDGET_SET_FLAG, &[1])?;
                wcall(c, row, WIDGET_SET_STATIC, &[1])?;
            }
            continue;
        }
        let selected = rd(c, manager, MC_SELECTED_SLOT);
        let device = rd(c, manager, MC_DEVICE_FIELD);
        if vcall(c, device, 0, 0x1b0, &[selected])? != 0 {
            let device = rd(c, manager, MC_DEVICE_FIELD);
            if vcall(c, device, 0, 0x210, &[index])? != 0 {
                wcall(c, row, WIDGET_SET_STATIC, &[1])?;
                wcall(c, row, WIDGET_SET_FLAG, &[1])?;
            } else {
                wcall(c, row, WIDGET_SET_STATIC, &[0])?;
                wcall(c, row, WIDGET_SET_FLAG, &[0])?;
            }
        } else {
            wcall(c, row, WIDGET_SET_FLAG, &[1])?;
            wcall(c, row, WIDGET_SET_STATIC, &[1])?;
        }
    }
    for (before, string) in [(1, STR_CARD_ARROW_A), (0, STR_CARD_ARROW_B)] {
        let selected = rd(c, manager, MC_SELECTED_SLOT);
        let entry = call(c, PDA_DIR_INFO_INDEX, &[this, manager, selected, before])?;
        let name = hash_of(c, string)?;
        let screen = rd(c, this, SCREEN);
        let arrow = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
        wcall(c, arrow, WIDGET_SET_VISIBLE, &[(entry != u64::MAX) as u64])?;
    }
    Ok(())
}
pub fn ov_screen_profile_save_pda_refresh_card_info_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_refresh_card_info_a_entry)
}

fn ov_screen_profile_save_pda_refresh_card_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    ov_screen_profile_save_pda_refresh_card_info(c, this)?;
    Ok(Out::VOID)
}

/// `OVScreenProfileSavePDA` fields `OnWidgetAction` uses.
mod pdaw {
    pub const KEYBOARD_ACTIVE: u32 = 0x19c;
    pub const KEYBOARD_SHOWN: u32 = 0x1a0;
    pub const KEYBOARD: u32 = 0x1a4;
    pub const BUSY: u32 = 0x1a8;
    pub const STATE: u32 = 0x1c0;
    pub const CHOSEN: u32 = 0x1c4;
    pub const SLOT: u32 = 0x1cc;
    pub const NAME_ENTERED: u32 = 0x1dc;
    pub const CLOSING: u32 = 0x1e4;
    pub const SCREEN_MODE: u32 = 0x214;
}
const BE_PLAYER_SET_NAME: u32 = 0x0014_7138;
const BE_PLAYER_GET_NAME: u32 = 0x0014_7170;
const USTR_FROM_ASCII: u32 = 0x002c_2540;
const STRLEN: u32 = 0x0041_6810;
const MC_SET_PLAYER: u32 = 0x0023_cae8;
const MC_START_ACTION: u32 = 0x0023_d570;
const KEYBOARD_CTOR: u32 = 0x001c_b030;
const KEYBOARD_SET_MODE: u32 = 0x001c_d088;
const KEYBOARD_SET_KEY: u32 = 0x001c_e3c8;
const KEYBOARD_SET_FLAGS: u32 = 0x001c_e408;
const KEYBOARD_FINISH: u32 = 0x001c_d0b0;
const KEYBOARD_SET_STATIC: u32 = 0x001c_cf70;
const KEYBOARD_SET_NAME: u32 = 0x001c_b418;
const UI_STATE_MGR_PUSH: u32 = 0x0039_f290;
const STR_DEFAULT_NAME: u32 = la(0x0047_0000, 0x1dc0);
const STR_KEYBOARD_ALLOC: u32 = la(0x0047_0000, 0x1dd8);
const STR_NAME_PROMPT: u32 = la(0x0047_0000, 0x1de8);
/// The application's text table (`app + 0x8c`): its table sits at `+4`, `GetText(hash)` at `0x20`.
const APP_TEXT_TABLE: u32 = 0x8c;
const TEXT_TABLE_VTABLE: u32 = 4;
const TEXT_TABLE_GET: u32 = 0x20;

/// `GetText(hash of the string at address)` of the application's text table.
fn pda_text(c: &mut Cpu, string: u32) -> R<u64> {
    let app = gpw(c, GP_APP);
    let table = rd(c, app, APP_TEXT_TABLE);
    let hash = hash_of(c, string)?;
    vcall(c, table, TEXT_TABLE_VTABLE, TEXT_TABLE_GET, &[hash])
}

/// `OVScreenProfileSavePDA_OnWidgetAction` (0x211bc8): `event` 5 (a slot was picked: with the
/// card screen in mode 3 and nothing busy, the slot goes to the state and the manager; a state-1
/// screen builds the name keyboard once, sets its prompt and name and pushes it), 6 (back: from a
/// state before 3 tells the manager, then state 6), 7 (a slot was chosen: with the device's
/// predicates satisfied, state 4 and the manager's action) and 13 (a name was entered: stores it,
/// or `"<default text> <slot + 1>"` when empty, as the player's name; state 3). Other events do
/// nothing. Nothing is returned.
///
/// The default name is built natively: `UStr_ToAscii` of the text is an owned value and the
/// sprintf result is lent to the name setter. Not reproduced: the stale `a1` of the player
/// object's virtual call in event 13.
pub fn ov_screen_profile_save_pda_on_widget_action(
    c: &mut Cpu,
    this: u64,
    item: u64,
    event: u64,
) -> R<()> {
    match (event as u32).wrapping_sub(5) {
        0 => pda_slot_picked(c, this, item),
        1 => pda_back(c, this),
        2 => pda_slot_chosen(c, this, item),
        8 => pda_name_entered(c, this),
        _ => Ok(()),
    }
}
pub fn ov_screen_profile_save_pda_on_widget_action_a(c: &mut Cpu) {
    adapt(c, ov_screen_profile_save_pda_on_widget_action_a_entry)
}

fn ov_screen_profile_save_pda_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    let event = a.d(2);
    ov_screen_profile_save_pda_on_widget_action(c, this, item, event)?;
    Ok(Out::VOID)
}

fn pda_slot_picked(c: &mut Cpu, this: u64, item: u64) -> R<()> {
    if item == 0 || rd(c, this, pdaw::BUSY) != 0 {
        return Ok(());
    }
    let app = gpw(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    if rd(c, this, pdaw::SCREEN_MODE) != 3 {
        return Ok(());
    }
    let chosen = rd(c, item, 0x18);
    wr(c, this, pdaw::CHOSEN, chosen);
    wr(c, manager, MC_CHOSEN_SLOT, chosen);
    if rd(c, this, pdaw::STATE) != 1 {
        return Ok(());
    }
    if rd(c, this, pdaw::KEYBOARD) == 0 {
        let memory = call(
            c,
            MEM_ALLOC_NAMED,
            &[0x444, STR_KEYBOARD_ALLOC as u64, 0x100, 0],
        )?;
        let engine = rd(c, this, ENGINE);
        let flag = c.lbu(at(this, 0x15));
        let keyboard = call(c, KEYBOARD_CTOR, &[memory, engine, this, 0, flag])?;
        wr(c, this, pdaw::KEYBOARD, keyboard);
        wr(c, keyboard, 0x140, 0x37);
        let keyboard = rd(c, this, pdaw::KEYBOARD);
        call(c, KEYBOARD_SET_MODE, &[keyboard, 8])?;
        let keyboard = rd(c, this, pdaw::KEYBOARD);
        call(c, KEYBOARD_SET_KEY, &[keyboard, 0x4b, 1, 2])?;
        let keyboard = rd(c, this, pdaw::KEYBOARD);
        wr(c, keyboard, 0x58, 1);
        let keyboard = rd(c, this, pdaw::KEYBOARD);
        call(c, KEYBOARD_SET_FLAGS, &[keyboard, 1])?;
        for key in [0xe, 0x27, 0x28, 0x34, 0x1a, 0x19, 0x35, 0x40, 0x41, 0x42] {
            let keyboard = rd(c, this, pdaw::KEYBOARD);
            call(c, KEYBOARD_SET_KEY, &[keyboard, key, 0, 2])?;
        }
        let keyboard = rd(c, this, pdaw::KEYBOARD);
        call(c, KEYBOARD_FINISH, &[keyboard, 1])?;
    }
    let prompt = pda_text(c, STR_NAME_PROMPT)?;
    let keyboard = rd(c, this, pdaw::KEYBOARD);
    call(c, KEYBOARD_SET_STATIC, &[keyboard, prompt])?;
    let keyboard = rd(c, this, pdaw::KEYBOARD);
    wr(c, keyboard, 0x54, 1);
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let players = call(c, BE_GET_INTERFACE, &[library, 1])?;
    let slot = rd(c, this, pdaw::SLOT);
    let name = call(c, BE_PLAYER_GET_NAME, &[players, slot])?;
    let keyboard = rd(c, this, pdaw::KEYBOARD);
    call(c, KEYBOARD_SET_NAME, &[keyboard, name])?;
    let screen = rd(c, this, SCREEN);
    let panel = rd(c, screen, 0xd0);
    let stack = rd(c, panel, 0x10);
    let keyboard = rd(c, this, pdaw::KEYBOARD);
    call(c, UI_STATE_MGR_PUSH, &[addi(stack, 0x18), keyboard])?;
    wr(c, this, pdaw::KEYBOARD_SHOWN, 1);
    wr(c, this, pdaw::KEYBOARD_ACTIVE, 0);
    Ok(())
}

fn pda_back(c: &mut Cpu, this: u64) -> R<()> {
    let app = gpw(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    if rd(c, this, pdaw::BUSY) == 1 {
        return Ok(());
    }
    let state = rd(c, this, pdaw::STATE);
    if state == 6 {
        return Ok(());
    }
    wr(c, this, pdaw::CLOSING, 1);
    if state <= 2 {
        vcall(c, manager, MC_STATE_TABLE, 8, &[0])?;
    }
    wr(c, this, pdaw::STATE, 6);
    Ok(())
}

fn pda_slot_chosen(c: &mut Cpu, this: u64, item: u64) -> R<()> {
    if rd(c, this, pdaw::BUSY) == 1 || rd(c, this, pdaw::STATE) == 6 {
        return Ok(());
    }
    let app = gpw(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let device = rd(c, manager, MC_DEVICE_FIELD);
    let selected = rd(c, manager, MC_SELECTED_SLOT);
    if vcall(c, device, 0, 0x1b0, &[selected])? == 0 {
        return Ok(());
    }
    let chosen = rd(c, item, 0x18);
    wr(c, this, pdaw::CHOSEN, chosen);
    wr(c, manager, MC_CHOSEN_SLOT, chosen);
    let state = rd(c, this, pdaw::STATE);
    if state != 1 {
        return Ok(());
    }
    let device = rd(c, manager, MC_DEVICE_FIELD);
    let chosen = rd(c, this, pdaw::CHOSEN);
    if vcall(c, device, 0, 0x218, &[chosen])? == 0 {
        return Ok(());
    }
    wr(c, this, pdaw::BUSY, state);
    wr(c, this, pdaw::STATE, 4);
    call(c, MC_START_ACTION, &[manager, 0])?;
    vcall(c, manager, MC_STATE_TABLE, 8, &[0x18])?;
    Ok(())
}

fn pda_name_entered(c: &mut Cpu, this: u64) -> R<()> {
    let keyboard = rd(c, this, pdaw::KEYBOARD);
    let name = addi(keyboard, 0x74);
    let app = gpw(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    call(c, USTR_FROM_ASCII, &[addi(manager, 0x276), name])?;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let player = call(c, BE_GET_INTERFACE, &[library, 1])?;
    if call(c, STRLEN, &[name])? != 0 {
        let slot = rd(c, this, pdaw::SLOT);
        call(c, BE_PLAYER_SET_NAME, &[player, slot, name])?;
    } else {
        let text = pda_text(c, STR_DEFAULT_NAME)?;
        let format = ssx3_game_worldpainter::quadtree_9::ustr_to_ascii_bytes(c, text);
        let slot = rd(c, this, pdaw::SLOT);
        let line = sprintf_bytes(c, &format, &[Arg::Int(add32(slot, 1))]);
        let slot = rd(c, this, pdaw::SLOT);
        with_bytes(c, &line, |c, buffer| {
            call(c, BE_PLAYER_SET_NAME, &[player, slot, buffer as u64])
        })?;
    }
    vcall(c, player, 0xc, 8, &[])?;
    let app = gpw(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let slot = rd(c, this, pdaw::SLOT);
    call(c, MC_SET_PLAYER, &[manager, 1, slot])?;
    wr(c, this, pdaw::STATE, 3);
    wr(c, this, pdaw::NAME_ENTERED, 1);
    wr(c, this, pdaw::BUSY, 1);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// cFELoadScreen (festateloadscreen.cpp) and cFEStateProgressiveVerifyPS2 (festateloadhint.cpp).

const LOAD_SCREEN_LOAD_PICTURES: u32 = 0x0023_3640;
const UI_ENGINE_CTOR: u32 = 0x0039_7b08;
const UI_ENGINE_DTOR: u32 = 0x0039_7b70;
const UI_ENGINE_LOAD_PACKAGE: u32 = 0x0039_7c40;
const GRAPHICS_MAN_FREE_ALL_TEXTURES: u32 = 0x0036_a020;
const AUDIO_STOP_LOADING_SCREEN_LOOP: u32 = 0x0028_fa98;
/// Graphics manager slots (`{ delta, fn }` pairs of the table at `+0x10d8`): the one the load
/// screen calls first (`0x160`, with `0x100`), the frame release (`0x98`) and the texture release
/// (`0x190`).
const GFX_SLOT_SET_LOAD_MODE: u32 = 0x160;
const GFX_SLOT_END_LOAD: u32 = 0x98;
const GFX_SLOT_RELEASE_TEXTURE: u32 = 0x190;
/// `gp - 0x172c`: the front end's current mode (`0x27`: the lodge).
const GP_FE_MODE: i32 = -0x172c;
/// `0x535c11`: the system record byte that picks the two-picture loading screen.
const TWO_PLAYER_BYTE: u32 = la(0x0053_0000, 0x5c11);
const STR_LOAD_ENGINE: u32 = la(0x0048_0000, -0x4968);
const STR_LOAD_PACKAGE: u32 = la(0x0048_0000, -0x4050);
const STR_LOAD_OBJECT: u32 = la(0x0048_0000, -0x4040);
const STR_LOAD_STATE_LODGE: u32 = la(0x0048_0000, -0x4030);
const STR_LOAD_STATE_ONE: u32 = la(0x0048_0000, -0x4018);
const STR_LOAD_STATE_TWO: u32 = la(0x0048_0000, -0x4000);
const LOAD_OBJECT_VTABLE: u32 = la(0x0047_0000, -0x2e30);
const LOAD_STATE_LODGE_VTABLE: u32 = la(0x0048_0000, -0x3ac8);
const LOAD_STATE_ONE_VTABLE: u32 = la(0x0048_0000, -0x3928);
const LOAD_STATE_TWO_VTABLE: u32 = la(0x0048_0000, -0x39f8);

/// `cFELoadScreen` field offsets.
mod ls {
    /// The UI engine the load screen builds.
    pub const ENGINE: u32 = 0x0c;
    /// The two picture textures (`+0x10`, `+0x14`) and the loading texture (`+0x18`).
    pub const PICTURES: u32 = 0x10;
    pub const TEXTURE: u32 = 0x18;
}

/// `cFELoadScreen_Load` (0x233438): sets the graphics manager's load mode, builds the load screen's
/// `UIEngine` (package, the application's two words at `+8` / `+0x10`, a 0x1c-byte state manager
/// block), then the screen's state: the lodge state (front end mode `0x27`), else the one-picture
/// state (pictures loaded by `LoadPictures(this, 1)`) or, when the game-mode
/// manager's `are_results_locked` and the system byte `0x535c11` are both set, the two-picture state
/// (`LoadPictures(this, 2)`). Switches to it and resets the texture word. Returns `-1`.
pub fn fe_load_screen_load(c: &mut Cpu, this: u64) -> R<u64> {
    let gfx = gpw(c, GP_GFX);
    vcall(c, gfx, GFX_VTABLE, GFX_SLOT_SET_LOAD_MODE, &[0x100])?;
    let memory = call(
        c,
        MEM_ALLOC_NAMED,
        &[0x70, STR_LOAD_ENGINE as u64, 0x100, 0],
    )?;
    let engine = call(c, UI_ENGINE_CTOR, &[memory])?;
    wr(c, this, ls::ENGINE, engine);
    call(
        c,
        UI_ENGINE_LOAD_PACKAGE,
        &[engine, STR_LOAD_PACKAGE as u64],
    )?;
    let app = gpw(c, GP_APP);
    let engine = rd(c, this, ls::ENGINE);
    let first = rd(c, app, 0x88);
    wr(c, engine, 0x08, first);
    let second = rd(c, app, 0x8c);
    let engine = rd(c, this, ls::ENGINE);
    wr(c, engine, 0x10, second);
    let object = call(
        c,
        MEM_ALLOC_NAMED,
        &[0x1c, STR_LOAD_OBJECT as u64, 0x100, 0],
    )?;
    let engine = rd(c, this, ls::ENGINE);
    c.sb(at(object, 0x04), 0);
    wr(c, object, 0x08, LOAD_OBJECT_VTABLE as u64);
    for field in [0x18, 0x0c, 0x10, 0x14] {
        wr(c, object, field, 0);
    }
    wr(c, engine, 0x0c, object);
    let app = gpw(c, GP_APP);
    let manager = rd(c, app, 0xc0) as u32;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 0])?;
    let mode = gpw(c, GP_FE_MODE);
    let state;
    if mode == 0x27 {
        state = call(
            c,
            MEM_ALLOC_NAMED,
            &[0x48, STR_LOAD_STATE_LODGE as u64, 0, 0],
        )?;
        let engine = rd(c, this, ls::ENGINE);
        call(c, UISTATE_CTOR, &[state, engine])?;
        wr(c, state, VTABLE, LOAD_STATE_LODGE_VTABLE as u64);
    } else {
        let two = read_game_mode_man(c, manager, |m| m.are_results_locked) != 0
            && c.lb(TWO_PLAYER_BYTE) != 0;
        let (name, vtable, pictures) = if two {
            (STR_LOAD_STATE_TWO, LOAD_STATE_TWO_VTABLE, 2)
        } else {
            (STR_LOAD_STATE_ONE, LOAD_STATE_ONE_VTABLE, 1)
        };
        state = call(c, MEM_ALLOC_NAMED, &[0x4c, name as u64, 0, 0])?;
        let engine = rd(c, this, ls::ENGINE);
        call(c, UISTATE_CTOR, &[state, engine])?;
        wr(c, state, 0x48, 0);
        wr(c, state, VTABLE, vtable as u64);
        wr(c, state, 0x48, this);
        call(c, LOAD_SCREEN_LOAD_PICTURES, &[this, pictures])?;
    }
    let engine = rd(c, this, ls::ENGINE);
    call(c, UI_STATE_MGR_SWITCH_STATE, &[addi(engine, 0x18), state])?;
    wr(c, this, ls::TEXTURE, u64::MAX);
    Ok(u64::MAX)
}
pub fn fe_load_screen_load_a(c: &mut Cpu) {
    adapt(c, fe_load_screen_load_a_entry)
}

fn fe_load_screen_load_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(fe_load_screen_load(c, this)?))
}

/// `cFELoadScreen_Unload` (0x233930): releases the load screen's graphics (the manager's `0x98`
/// slot, the loading texture when valid, the engine with flags 3, the two pictures), frees all
/// textures and stops the loading-screen audio loop (`f12 = 1.0`). Returns that call's `v0`.
pub fn fe_load_screen_unload(c: &mut Cpu, this: u64) -> R<u64> {
    let gfx = gpw(c, GP_GFX);
    vcall(c, gfx, GFX_VTABLE, GFX_SLOT_END_LOAD, &[gfx])?;
    let texture = rd(c, this, ls::TEXTURE);
    let gfx = gpw(c, GP_GFX);
    if (texture as i64) >= 0 {
        vcall(
            c,
            gfx,
            GFX_VTABLE,
            GFX_SLOT_RELEASE_TEXTURE,
            &[texture, gfx],
        )?;
    }
    let engine = rd(c, this, ls::ENGINE);
    if engine != 0 {
        call(c, UI_ENGINE_DTOR, &[engine, 3])?;
    }
    for index in 0..2 {
        let texture = rd(c, this, ls::PICTURES + 4 * index);
        let gfx = gpw(c, GP_GFX);
        if texture != 0 {
            vcall(
                c,
                gfx,
                GFX_VTABLE,
                GFX_SLOT_RELEASE_TEXTURE,
                &[texture, gfx],
            )?;
        }
    }
    let gfx = gpw(c, GP_GFX);
    call(c, GRAPHICS_MAN_FREE_ALL_TEXTURES, &[gfx])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call_f12(c, AUDIO_STOP_LOADING_SCREEN_LOOP, &[audio], 0x3f80_0000)
}
pub fn fe_load_screen_unload_a(c: &mut Cpu) {
    adapt(c, fe_load_screen_unload_a_entry)
}

fn fe_load_screen_unload_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(fe_load_screen_unload(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateProgressiveVerifyPS2.

const STR_VERIFY_SCREEN: u32 = la(0x004a_0000, 0x2ad8);
const STR_VERIFY_TEXT: u32 = la(0x004a_0000, 0x2ac0);
const STR_VERIFY_LABEL: u32 = la(0x004a_0000, 0x2ac8);
const STR_VERIFY_BAR: u32 = la(0x004a_0000, 0x2ad0);
const STR_VERIFY_MESSAGE_FIRST: u32 = la(0x0048_0000, -0x4708);
const STR_VERIFY_MESSAGE_DONE: u32 = la(0x0048_0000, -0x46d0);
const STR_VERIFY_LABEL_TEXT: u32 = la(0x0048_0000, -0x4698);
/// `gp + 0x2a90`: the manager whose slot `0x40` the finished verify screen calls (table at `+0x10d8`).
const GP_VERIFY_MANAGER: i32 = 0x2a90;
const VERIFY_MANAGER_SLOT: u32 = 0x40;

/// `cFEStateProgressiveVerifyPS2` field offsets.
mod pv {
    pub const SHOWN: u32 = 0x48;
    pub const COUNTDOWN: u32 = 0x4c;
}

/// The three widget updates `Init` and the first countdown expiry of `Update` share: the message
/// text (the "done" text once `+0x48` is set), the label's text id, and the bar hidden / enabled.
fn verify_screen_widgets(c: &mut Cpu, this: u64) -> R<()> {
    let name = hash_of(c, STR_VERIFY_TEXT)?;
    let screen = rd(c, this, SCREEN);
    let text = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    if text != 0 {
        let message = if c.lb(at(this, pv::SHOWN)) != 0 {
            STR_VERIFY_MESSAGE_DONE
        } else {
            STR_VERIFY_MESSAGE_FIRST
        };
        call(c, UI_TEXT_SET_STRING, &[text, message as u64])?;
    }
    let name = hash_of(c, STR_VERIFY_LABEL)?;
    let screen = rd(c, this, SCREEN);
    let label = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    if label != 0 {
        let id = hash_of(c, STR_VERIFY_LABEL_TEXT)?;
        call(c, UI_TEXT_SET_TEXT_ID, &[label, id])?;
    }
    let name = hash_of(c, STR_VERIFY_BAR)?;
    let screen = rd(c, this, SCREEN);
    let bar = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    if bar != 0 {
        wcall(c, bar, WIDGET_SET_VISIBLE, &[0])?;
        wcall(c, bar, WIDGET_SET_ENABLED, &[1])?;
    }
    Ok(())
}

/// `cFEStateProgressiveVerifyPS2_Init` (0x245f50): creates and starts the verify screen on the
/// state's engine (the engine word is read before the hash call), updates its widgets and starts
/// the countdown (`0x12c`). Returns `0x12c`.
pub fn progressive_verify_ps2_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = hash_of(c, STR_VERIFY_SCREEN)?;
    let screen = call(c, UI_ENGINE_CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, UI_SCREEN_START_THREAD, &[screen, 0, 0])?;
    }
    verify_screen_widgets(c, this)?;
    wr(c, this, pv::COUNTDOWN, 0x12c);
    Ok(0x12c)
}
pub fn progressive_verify_ps2_init_a(c: &mut Cpu) {
    adapt(c, progressive_verify_ps2_init_a_entry)
}

fn progressive_verify_ps2_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(progressive_verify_ps2_init(c, this)?))
}

/// `cFEStateProgressiveVerifyPS2_Update` (0x246098): counts the countdown down; when it reaches
/// zero (and nothing was shown yet) marks the screen shown, updates the widgets and hides the
/// manager's overlay (slot `0x40`, argument 0). Then `cUIState::Update(this)`; returns its `v0`.
pub fn progressive_verify_ps2_update(c: &mut Cpu, this: u64) -> R<u64> {
    let countdown = rd(c, this, pv::COUNTDOWN);
    if countdown != 0 {
        let left = add32(countdown, 0xffff_ffff);
        wr(c, this, pv::COUNTDOWN, left);
        if left == 0 && c.lb(at(this, pv::SHOWN)) == 0 {
            c.sb(at(this, pv::SHOWN), 1);
            verify_screen_widgets(c, this)?;
            let manager = gpw(c, GP_VERIFY_MANAGER);
            vcall(c, manager, GFX_VTABLE, VERIFY_MANAGER_SLOT, &[0])?;
        }
    }
    call(c, UISTATE_UPDATE, &[this])
}
pub fn progressive_verify_ps2_update_a(c: &mut Cpu) {
    adapt(c, progressive_verify_ps2_update_a_entry)
}

fn progressive_verify_ps2_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(progressive_verify_ps2_update(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// cFEOptionsCredits (festatecredits.cpp).

/// `cFEOptionsCredits` field: the text-scroll widget found in `OnActivate`.
const CREDITS_SCROLL: u32 = 0x5c;
/// `UIWidget` slots (`{ delta, fn }` at these byte offsets of the widget's table).
const WIDGET_GET_SIZE: u32 = 0xa0;
const WIDGET_SET_SIZE: u32 = 0xa8;
const WIDGET_SET_ACTIVE: u32 = 0x48;
/// `cUIText::SetTextId(widget, hash)`.
const UI_TEXT_SET_TEXT_ID_HASH: u32 = 0x003a_1f18;
/// The scroll widget's name and the `"kT_CREDITS%03d"` format.
const CREDITS_SCROLL_NAME: u32 = 0x0045_dbc0;
const CREDITS_FORMAT: u32 = 0x0045_dbd0;
/// The literal text ids (`kT_CREDITS006a` ...), set between the numbered runs.
const CREDITS_006A: u32 = 0x0045_dbe0;
const CREDITS_006B: u32 = 0x0045_dbf0;
const CREDITS_074A: u32 = 0x0045_dc00;
const CREDITS_087: u32 = 0x0045_dc10;
const CREDITS_088: u32 = 0x0045_dc20;
const CREDITS_147: u32 = 0x0045_dc30;
const CREDITS_148: u32 = 0x0045_dc40;
/// The scroll area's width (600.0f): the first float of the widget's size vector.
const CREDITS_SCROLL_WIDTH: u64 = 0x4416_0000;

/// `SetTextId(scroll, hash)` on the scroll widget the state holds now (`+0x5c`, read each time).
fn credits_set_text_id(c: &mut Cpu, this: u64, hash: u64) -> R<u64> {
    let scroll = rd(c, this, CREDITS_SCROLL);
    call(c, UI_TEXT_SET_TEXT_ID_HASH, &[scroll, hash])
}

/// `SetTextId(scroll, StrHash(<literal at address>))`.
fn credits_set_literal(c: &mut Cpu, this: u64, address: u32) -> R<()> {
    let hash = hash_of(c, address)?;
    credits_set_text_id(c, this, hash)?;
    Ok(())
}

/// `SetTextId(scroll, StrHash(sprintf("kT_CREDITS%03d", id)))` for each id: the text and its hash
/// are private Rust values (the old body formatted them in a stack buffer).
fn credits_set_ids(c: &mut Cpu, this: u64, ids: impl IntoIterator<Item = u32>) -> R<()> {
    for id in ids {
        let text = sprintf_guest_format(c, CREDITS_FORMAT, &[Arg::Int(id as u64)]);
        let hash = sx(str_hash_bytes(&text));
        credits_set_text_id(c, this, hash)?;
    }
    Ok(())
}

/// `cFEOptionsCredits_OnActivate` (0x185ba0): finds the `TextScroll` widget (stored at `+0x5c`);
/// when there is one, sets its size (the size it reports with its width replaced by 600.0; the
/// 16-byte vector is lent to the two virtual calls, a real boundary), activates it and sets the
/// text id of every credit line (`kT_CREDITS%03d` for ids 0-6, 7-46, 49-74, 75-80, 90-145,
/// 150-153 and 154-167, with the literal ids between the runs). Then `cFEState_OnActivate(this,
/// a1)`; returns its `v0`.
pub fn credits_on_activate(c: &mut Cpu, this: u64, a1: u64) -> R<u64> {
    let screen = rd(c, this, SCREEN);
    let name = hash_of(c, CREDITS_SCROLL_NAME)?;
    let scroll = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    wr(c, this, CREDITS_SCROLL, scroll);
    if scroll != 0 {
        // Real boundary: the vector is filled by the widget's virtual `GetSize` and read by its
        // virtual `SetSize`.
        lend(c, 0x10, |c, size| {
            wcall(c, scroll, WIDGET_GET_SIZE, &[size as u64])?;
            c.sw(size, CREDITS_SCROLL_WIDTH);
            let widget = rd(c, this, CREDITS_SCROLL);
            wcall(c, widget, WIDGET_SET_SIZE, &[size as u64])
        })?;
        let widget = rd(c, this, CREDITS_SCROLL);
        wcall(c, widget, WIDGET_SET_ACTIVE, &[0])?;
        credits_set_ids(c, this, 0..7)?;
        credits_set_literal(c, this, CREDITS_006A)?;
        credits_set_literal(c, this, CREDITS_006B)?;
        credits_set_ids(c, this, 7..47)?;
        credits_set_ids(c, this, 49..75)?;
        credits_set_literal(c, this, CREDITS_074A)?;
        credits_set_ids(c, this, 75..81)?;
        credits_set_literal(c, this, CREDITS_087)?;
        credits_set_literal(c, this, CREDITS_088)?;
        credits_set_ids(c, this, 90..146)?;
        credits_set_literal(c, this, CREDITS_147)?;
        credits_set_literal(c, this, CREDITS_148)?;
        credits_set_ids(c, this, 150..154)?;
        credits_set_ids(c, this, 154..168)?;
    }
    call(c, CFESTATE_ON_ACTIVATE, &[this, a1])
}
pub fn credits_on_activate_a(c: &mut Cpu) {
    adapt(c, credits_on_activate_a_entry)
}

fn credits_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(credits_on_activate(c, this, a1)?))
}

// ---------------------------------------------------------------------------------------------
// cFEOptionsCredits_Render (festatecredits.cpp).

/// `cFEOptionsCredits` fields: the marker widget (`'~'` lines) and the scroll position and speed.
const CREDITS_MARKER: u32 = 0x58;
const CREDITS_POSITION: u32 = 0x60;
const CREDITS_SPEED: u32 = 0x64;
/// `TextScroll_GetFont(widget)`, `TextScroll_GetLine(widget, index)`, `Font_DrawTextW` and the
/// `cUIState` render the credits end with.
const CREDITS_GET_FONT: u32 = 0x003a_12d0;
const CREDITS_GET_LINE: u32 = 0x003a_2068;
const CREDITS_DRAW_TEXT: u32 = 0x0039_1e30;
const CREDITS_STATE_RENDER: u32 = 0x0039_e6b8;
/// The graphics manager's render state (`+0xe84`) and the word at its `+8` whose bits 5..9 are the
/// render mode.
const GFX_RENDER_STATE: u32 = 0xe84;
const RENDER_MODE_WORD: u32 = 0x8;
/// `gp - 0x59ec`: the amount (0.1) the shadow-less lines shrink by.
const GP_CREDITS_SHRINK: i32 = -0x59ec;

/// The PS2 `div`: `(lo, hi)` with its divide-by-zero and `i32::MIN / -1` answers.
fn div_pair(n: i32, d: i32) -> (i32, i32) {
    if d == 0 {
        (if n < 0 { 1 } else { -1 }, n)
    } else if n == i32::MIN && d == -1 {
        (i32::MIN, 0)
    } else {
        (n / d, n % d)
    }
}

fn rd_float(c: &mut Cpu, address: u32) -> FpuF32 {
    FpuF32(c.lw(address) as u32)
}

fn wr_float(c: &mut Cpu, address: u32, value: FpuF32) {
    c.sw(address, value.0 as u64);
}

fn rd_floats<const N: usize>(c: &mut Cpu, address: u32) -> [FpuF32; N] {
    let mut out = [FpuF32::ZERO; N];
    for (i, value) in out.iter_mut().enumerate() {
        *value = rd_float(c, address.wrapping_add(4 * i as u32));
    }
    out
}

fn wr_floats(c: &mut Cpu, address: u32, values: &[FpuF32]) {
    for (i, value) in values.iter().enumerate() {
        wr_float(c, address.wrapping_add(4 * i as u32), *value);
    }
}

/// `cFEOptionsCredits_Render` (0x185f40): with a scroll widget (`+0x5c`) and a font, lays out the
/// visible credit lines (rows of the font's line height, the scroll position's remainder as the
/// first row's offset): `'~'` lines move the marker widget (`+0x58`) to the middle of the screen
/// and show it, `'^'` lines draw in white, the others in the widget's colour at 0.1 less scale;
/// then hides the marker when no `'~'` line was seen and wraps the scroll position into the text
/// height. Ends with the `cUIState` render; returns its `v0`. The float work is done in the old
/// order with the PS2 FPU helpers; the widget's position and size vectors, the box and the colours
/// are Rust values. The two size boxes are lent to the widgets' virtual `GetSize` (a real
/// boundary).
pub fn credits_render(c: &mut Cpu, this: u64) -> R<u64> {
    let widget = rd(c, this, CREDITS_SCROLL);
    if widget != 0 {
        credits_draw(c, this, widget)?;
    }
    call(c, CREDITS_STATE_RENDER, &[this])
}

fn credits_draw(c: &mut Cpu, this: u64, widget: u64) -> R<()> {
    let position = rd_floats::<3>(c, at(widget, 0x44));
    let size = rd_floats::<3>(c, at(widget, 0x50));
    let box_height = lend(c, 0x10, |c, buffer| -> R<_> {
        wcall(c, widget, WIDGET_GET_SIZE, &[buffer as u64])?;
        Ok(rd_float(c, buffer + 4))
    })?;
    let scroll_widget = rd(c, this, CREDITS_SCROLL);
    let font = call(c, CREDITS_GET_FONT, &[scroll_widget])?;
    if font == 0 {
        return Ok(());
    }
    let (max_height, base_y) = read_font(c, font as u32, |f| {
        (f.max_char_height, FpuF32(f.base_scale[1].to_bits()))
    });
    let line_height = FpuF32::from_i32(max_height) * base_y;
    let widget = rd(c, this, CREDITS_SCROLL);
    let white = [FpuF32::ONE; 4];
    let colour = rd_floats::<4>(c, at(widget, 0x1c));
    let height = size[1] * line_height;
    // The render mode (bits 5..9 of the render state's word) becomes 21.
    let gfx = gpw(c, GP_GFX);
    let state = rd(c, gfx, GFX_RENDER_STATE);
    let mode = rd(c, state, RENDER_MODE_WORD);
    let rows = ((height.to_i32().wrapping_add(3)) as i8) as i32;
    wr(
        c,
        state,
        RENDER_MODE_WORD,
        (mode & 0xffff_ffff_ffff_fc1f) | 0x2a0,
    );
    let rows_float = FpuF32::from_i32(rows);
    let scroll = rd(c, this, CREDITS_POSITION) as i32;
    let (first, remainder) = div_pair(scroll, rows);
    let count = (box_height.div(rows_float).to_i32() as i8) as i32;
    let remainder = if remainder < 0 {
        div_pair(scroll.wrapping_neg(), rows).1
    } else {
        remainder
    };
    let mut marker_seen = false;
    if count > 0 {
        let half = FpuF32::from_f32(0.5);
        let screen_width = FpuF32::from_f32(640.0);
        let shrink_at = gp_at(c, GP_CREDITS_SHRINK);
        let shrink = rd_float(c, shrink_at);
        let mut y = position[1];
        let mut index = 0i32;
        loop {
            let scroll_widget = rd(c, this, CREDITS_SCROLL);
            let line = call(
                c,
                CREDITS_GET_LINE,
                &[scroll_widget, sx((index as u32).wrapping_add(first as u32))],
            )?;
            if line != 0 {
                let offset = FpuF32::from_i32(remainder);
                let mut text = line;
                while c.lhu(at(text, 0)) == 0x20 {
                    text = addi(text, 2);
                }
                let scrolled = rd(c, this, CREDITS_POSITION) as i64;
                let mut at_line = [position[0], y, position[2]];
                at_line[1] = if scrolled <= 0 {
                    y + offset
                } else {
                    y - offset
                };
                let first_char = c.lhu(at(text, 0));
                let marker = rd(c, this, CREDITS_MARKER);
                if first_char == 0x7e && marker != 0 {
                    marker_seen = true;
                    let width = lend(c, 0x10, |c, buffer| -> R<_> {
                        wcall(c, marker, WIDGET_GET_SIZE, &[buffer as u64])?;
                        Ok(rd_float(c, buffer))
                    })?;
                    at_line[0] = (screen_width - width) * half;
                    let marker = rd(c, this, CREDITS_MARKER);
                    wr_floats(c, at(marker, 0x44), &at_line);
                    let marker = rd(c, this, CREDITS_MARKER);
                    wcall(c, marker, WIDGET_SET_ACTIVE, &[1])?;
                } else {
                    let mut scale = [size[0], size[1]];
                    if first_char == 0x5e {
                        with_font(c, font as u32, |f| {
                            f.color = white.map(|v| f32::from_bits(v.0))
                        });
                        text = addi(text, 2);
                    } else {
                        with_font(c, font as u32, |f| {
                            f.color = colour.map(|v| f32::from_bits(v.0))
                        });
                        scale = [scale[0] - shrink, scale[1] - shrink];
                    }
                    let measured = text_layout::font_measure_text_w(
                        c,
                        font as u32,
                        text as u32,
                        false,
                        scale[0],
                        scale[1],
                    );
                    at_line[0] = (screen_width - measured.x1) * half;
                    with_font(c, font as u32, |f| {
                        let wide = FpuF32(f.base_scale[0].to_bits()) * scale[0];
                        f.scale[0] = f32::from_bits(wide.0);
                        let tall = FpuF32(f.base_scale[1].to_bits()) * scale[1];
                        f.scale[1] = f32::from_bits(tall.0);
                    });
                    c.f[12] = at_line[0].0;
                    c.f[13] = at_line[1].0;
                    call(c, CREDITS_DRAW_TEXT, &[font, text])?;
                    // The font's scale pair goes back to its base scale.
                    with_font(c, font as u32, |f| f.scale = f.base_scale);
                }
            }
            y = y + rows_float;
            index += 1;
            if index >= count {
                break;
            }
        }
    }
    if !marker_seen {
        let marker = rd(c, this, CREDITS_MARKER);
        if marker != 0 {
            wcall(c, marker, WIDGET_SET_ACTIVE, &[0])?;
        }
    }
    // Wrap the scroll position into the text height.
    let total = count.wrapping_mul(rows);
    let widget = rd(c, this, CREDITS_SCROLL);
    let scroll = rd(c, this, CREDITS_POSITION) as i32;
    let limit = (c.lhu(at(widget, 0xc8)) as i32)
        .wrapping_mul(rows)
        .wrapping_add(total);
    if scroll < total.wrapping_neg() && (rd(c, this, CREDITS_SPEED) as i32) < 0 {
        wr(c, this, CREDITS_POSITION, limit as u32 as u64);
    }
    let scroll = rd(c, this, CREDITS_POSITION) as i32;
    if limit < scroll && (rd(c, this, CREDITS_SPEED) as i32) > 0 {
        wr(
            c,
            this,
            CREDITS_POSITION,
            total.wrapping_neg() as u32 as u64,
        );
    }
    Ok(())
}
pub fn credits_render_a(c: &mut Cpu) {
    adapt(c, credits_render_a_entry)
}

fn credits_render_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(credits_render(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// Candidates.

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0018_5ba0,
        credits_on_activate_a,
        "cFEOptionsCredits_OnActivate",
    ),
    (0x0018_5f40, credits_render_a, "cFEOptionsCredits_Render"),
    (
        0x001d_2678,
        mountain_room_ctor_a,
        "cFEStateMountainRoom_ctor",
    ),
    (
        0x001d_28f8,
        mountain_room_dtor_a,
        "cFEStateMountainRoom_dtor",
    ),
    (
        0x001d_2990,
        mountain_room_init_a,
        "cFEStateMountainRoom_Init",
    ),
    (
        0x001d_2a90,
        mountain_room_on_activate_a,
        "cFEStateMountainRoom_OnActivate",
    ),
    (
        0x001d_2ad0,
        mountain_room_on_widget_created_a,
        "cFEStateMountainRoom_OnWidgetCreated",
    ),
    (
        0x001d_2ea0,
        mountain_room_handle_input_a,
        "cFEStateMountainRoom_HandleInput",
    ),
    (
        0x001d_2f40,
        mountain_room_on_widget_notify_a,
        "cFEStateMountainRoom_OnWidgetNotify",
    ),
    (
        0x001d_2f68,
        mountain_room_on_widget_action_a,
        "cFEStateMountainRoom_OnWidgetAction",
    ),
    (
        0x001d_3120,
        mountain_room_update_a,
        "cFEStateMountainRoom_Update",
    ),
    (
        0x001d_3160,
        mountain_room_request_image_a,
        "cFEStateMountainRoom_RequestImage",
    ),
    (
        0x001d_31c0,
        mountain_room_poll_image_load_a,
        "cFEStateMountainRoom_PollImageLoad",
    ),
    (
        0x001d_32e0,
        mountain_room_show_image_a,
        "cFEStateMountainRoom_ShowImage",
    ),
    (
        0x001d_3340,
        mountain_room_update_event_icons_a,
        "cFEStateMountainRoom_UpdateEventIcons",
    ),
    (
        0x001d_5c28,
        mem_card_ui_read_save_chunk_a,
        "MemCardUI_ReadSaveChunk",
    ),
    (0x001d_5df0, mem_card_ui_begin_load_a, "MemCardUI_BeginLoad"),
    (
        0x001d_5f40,
        mem_card_ui_apply_loaded_data_a,
        "MemCardUI_ApplyLoadedData",
    ),
    (
        0x0020_d1d8,
        ov_screen_overlay_menu_init_a,
        "OVScreenOverlayMenu_Init",
    ),
    (
        0x0020_d308,
        ov_screen_overlay_menu_on_widget_notify_a,
        "OVScreenOverlayMenu_OnWidgetNotify",
    ),
    (
        0x0020_d318,
        ov_screen_overlay_menu_on_widget_action_a,
        "OVScreenOverlayMenu_OnWidgetAction",
    ),
    (
        0x0020_dbd0,
        ov_screen_yn_dialog_quit_game_update_a,
        "OVScreenYNDialogQuitGame_Update",
    ),
    (
        0x0021_1088,
        ov_screen_profile_save_pda_ctor_a,
        "OVScreenProfileSavePDA_ctor",
    ),
    (
        0x0021_11a0,
        ov_screen_profile_save_pda_init_a,
        "OVScreenProfileSavePDA_Init",
    ),
    (
        0x0021_1220,
        ov_screen_profile_save_pda_v26_a,
        "OVScreenProfileSavePDA_v26",
    ),
    (
        0x0021_1270,
        ov_screen_profile_save_pda_reset_slot_list_a,
        "OVScreenProfileSavePDA_ResetSlotList",
    ),
    (
        0x0021_1380,
        ov_screen_profile_save_pda_refresh_card_info_a,
        "OVScreenProfileSavePDA_RefreshCardInfo",
    ),
    (
        0x0021_1bc8,
        ov_screen_profile_save_pda_on_widget_action_a,
        "OVScreenProfileSavePDA_OnWidgetAction",
    ),
    (
        0x0021_1850,
        ov_state_profile_hide_action_buttons_a,
        "OVScreenProfileSavePDA_v37",
    ),
    (
        0x0021_1970,
        ov_screen_profile_save_pda_v38_a,
        "OVScreenProfileSavePDA_v38",
    ),
    (
        0x0021_1a08,
        ov_state_profile_hide_main_button_a,
        "OVScreenProfileSavePDA_v39",
    ),
    (
        0x0021_1aa8,
        ov_screen_profile_save_pda_v33_a,
        "OVScreenProfileSavePDA_v33",
    ),
    (
        0x0021_1b10,
        ov_screen_profile_save_pda_shutdown_a,
        "OVScreenProfileSavePDA_Shutdown",
    ),
    (
        0x0021_1b38,
        ov_screen_profile_save_pda_on_widget_notify_a,
        "OVScreenProfileSavePDA_OnWidgetNotify",
    ),
    (
        0x0021_2080,
        ov_screen_profile_save_pda_init_slot_labels_a,
        "OVScreenProfileSavePDA_InitSlotLabels",
    ),
    (
        0x0021_2680,
        ov_screen_debug_printf_stub_a,
        "OVScreen_DebugPrintfStub",
    ),
    (
        0x0021_c708,
        ov_screen_overlay_menu_dtor_a,
        "OVScreenOverlayMenu_dtor",
    ),
    (
        0x0021_c730,
        ov_screen_overlay_menu_ctor_a,
        "OVScreenOverlayMenu_ctor",
    ),
    (
        0x0021_c928,
        ov_screen_yn_dialog_quit_game_dtor_a,
        "OVScreenYNDialogQuitGame_dtor",
    ),
    (
        0x0021_c950,
        ov_screen_yn_dialog_quit_game_ctor_a,
        "OVScreenYNDialogQuitGame_ctor",
    ),
    (
        0x0022_1d88,
        ov_screen_profile_save_pda_dtor_a,
        "OVScreenProfileSavePDA_dtor",
    ),
    (
        0x0022_1db0,
        ov_screen_profile_save_pda_ctor_2_a,
        "OVScreenProfileSavePDA_ctor_2",
    ),
    (0x0023_3438, fe_load_screen_load_a, "cFELoadScreen_Load"),
    (0x0023_3930, fe_load_screen_unload_a, "cFELoadScreen_Unload"),
    (
        0x0024_5f50,
        progressive_verify_ps2_init_a,
        "cFEStateProgressiveVerifyPS2_Init",
    ),
    (
        0x0024_6098,
        progressive_verify_ps2_update_a,
        "cFEStateProgressiveVerifyPS2_Update",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (
        0x0018_5ba0,
        credits_on_activate_a,
        "cFEOptionsCredits_OnActivate",
    ),
    (0x0018_5f40, credits_render_a, "cFEOptionsCredits_Render"),
    (
        0x001d_2678,
        mountain_room_ctor_a,
        "cFEStateMountainRoom_ctor",
    ),
    (
        0x001d_28f8,
        mountain_room_dtor_a,
        "cFEStateMountainRoom_dtor",
    ),
    (
        0x001d_2990,
        mountain_room_init_a,
        "cFEStateMountainRoom_Init",
    ),
    (
        0x001d_2a90,
        mountain_room_on_activate_a,
        "cFEStateMountainRoom_OnActivate",
    ),
    (
        0x001d_2ad0,
        mountain_room_on_widget_created_a,
        "cFEStateMountainRoom_OnWidgetCreated",
    ),
    (
        0x001d_2ea0,
        mountain_room_handle_input_a,
        "cFEStateMountainRoom_HandleInput",
    ),
    (
        0x001d_2f40,
        mountain_room_on_widget_notify_a,
        "cFEStateMountainRoom_OnWidgetNotify",
    ),
    (
        0x001d_2f68,
        mountain_room_on_widget_action_a,
        "cFEStateMountainRoom_OnWidgetAction",
    ),
    (
        0x001d_3120,
        mountain_room_update_a,
        "cFEStateMountainRoom_Update",
    ),
    (
        0x001d_3160,
        mountain_room_request_image_a,
        "cFEStateMountainRoom_RequestImage",
    ),
    (
        0x001d_31c0,
        mountain_room_poll_image_load_a,
        "cFEStateMountainRoom_PollImageLoad",
    ),
    (
        0x001d_32e0,
        mountain_room_show_image_a,
        "cFEStateMountainRoom_ShowImage",
    ),
    (
        0x001d_3340,
        mountain_room_update_event_icons_a,
        "cFEStateMountainRoom_UpdateEventIcons",
    ),
    (
        0x001d_5c28,
        mem_card_ui_read_save_chunk_a,
        "MemCardUI_ReadSaveChunk",
    ),
    (0x001d_5df0, mem_card_ui_begin_load_a, "MemCardUI_BeginLoad"),
    (
        0x001d_5f40,
        mem_card_ui_apply_loaded_data_a,
        "MemCardUI_ApplyLoadedData",
    ),
    (
        0x0020_d1d8,
        ov_screen_overlay_menu_init_a,
        "OVScreenOverlayMenu_Init",
    ),
    (
        0x0020_d308,
        ov_screen_overlay_menu_on_widget_notify_a,
        "OVScreenOverlayMenu_OnWidgetNotify",
    ),
    (
        0x0020_d318,
        ov_screen_overlay_menu_on_widget_action_a,
        "OVScreenOverlayMenu_OnWidgetAction",
    ),
    (
        0x0020_dbd0,
        ov_screen_yn_dialog_quit_game_update_a,
        "OVScreenYNDialogQuitGame_Update",
    ),
    (
        0x0021_1088,
        ov_screen_profile_save_pda_ctor_a,
        "OVScreenProfileSavePDA_ctor",
    ),
    (
        0x0021_11a0,
        ov_screen_profile_save_pda_init_a,
        "OVScreenProfileSavePDA_Init",
    ),
    (
        0x0021_1220,
        ov_screen_profile_save_pda_v26_a,
        "OVScreenProfileSavePDA_v26",
    ),
    (
        0x0021_1270,
        ov_screen_profile_save_pda_reset_slot_list_a,
        "OVScreenProfileSavePDA_ResetSlotList",
    ),
    (
        0x0021_1380,
        ov_screen_profile_save_pda_refresh_card_info_a,
        "OVScreenProfileSavePDA_RefreshCardInfo",
    ),
    (
        0x0021_1bc8,
        ov_screen_profile_save_pda_on_widget_action_a,
        "OVScreenProfileSavePDA_OnWidgetAction",
    ),
    (
        0x0021_1850,
        ov_state_profile_hide_action_buttons_a,
        "OVScreenProfileSavePDA_v37",
    ),
    (
        0x0021_1970,
        ov_screen_profile_save_pda_v38_a,
        "OVScreenProfileSavePDA_v38",
    ),
    (
        0x0021_1a08,
        ov_state_profile_hide_main_button_a,
        "OVScreenProfileSavePDA_v39",
    ),
    (
        0x0021_1aa8,
        ov_screen_profile_save_pda_v33_a,
        "OVScreenProfileSavePDA_v33",
    ),
    (
        0x0021_1b10,
        ov_screen_profile_save_pda_shutdown_a,
        "OVScreenProfileSavePDA_Shutdown",
    ),
    (
        0x0021_1b38,
        ov_screen_profile_save_pda_on_widget_notify_a,
        "OVScreenProfileSavePDA_OnWidgetNotify",
    ),
    (
        0x0021_2080,
        ov_screen_profile_save_pda_init_slot_labels_a,
        "OVScreenProfileSavePDA_InitSlotLabels",
    ),
    (
        0x0021_2680,
        ov_screen_debug_printf_stub_a,
        "OVScreen_DebugPrintfStub",
    ),
    (
        0x0021_c708,
        ov_screen_overlay_menu_dtor_a,
        "OVScreenOverlayMenu_dtor",
    ),
    (
        0x0021_c730,
        ov_screen_overlay_menu_ctor_a,
        "OVScreenOverlayMenu_ctor",
    ),
    (
        0x0021_c928,
        ov_screen_yn_dialog_quit_game_dtor_a,
        "OVScreenYNDialogQuitGame_dtor",
    ),
    (
        0x0021_c950,
        ov_screen_yn_dialog_quit_game_ctor_a,
        "OVScreenYNDialogQuitGame_ctor",
    ),
    (
        0x0022_1d88,
        ov_screen_profile_save_pda_dtor_a,
        "OVScreenProfileSavePDA_dtor",
    ),
    (
        0x0022_1db0,
        ov_screen_profile_save_pda_ctor_2_a,
        "OVScreenProfileSavePDA_ctor_2",
    ),
    (0x0023_3438, fe_load_screen_load_a, "cFELoadScreen_Load"),
    (0x0023_3930, fe_load_screen_unload_a, "cFELoadScreen_Unload"),
    (
        0x0024_5f50,
        progressive_verify_ps2_init_a,
        "cFEStateProgressiveVerifyPS2_Init",
    ),
    (
        0x0024_6098,
        progressive_verify_ps2_update_a,
        "cFEStateProgressiveVerifyPS2_Update",
    ),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin (the old body), with the callees
// faked at their override slots (a gated fake per callee) and the virtual methods answered by the
// `miss` hook (the generic vtable). Fixture range 0x017c0000..0x017cf000, gate word 0x017cf000,
// magic 0x4e313808 (n18 writer 8). The private stack text the typed side folds into native Rust
// (`sprintf`, `StrHash`, `memset` of a stack buffer) is answered by the fakes without counting,
// logging or unwinding, and the test's `map` drops the old body's traced calls on it. The text
// lent to `UIText_SetString` as scratch is journaled at call time (the pointer itself differs
// between the old frame and the lent scratch and counts as equal).
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    const DATA: u32 = 0x017c_0000;
    const GATE: u32 = 0x017c_f000;
    const MAGIC: u32 = 0x4e31_3808;
    const GAME_GP: u32 = crate::difftest::GAME_GP;

    const COUNT: u32 = DATA;
    const UNWIND_AT: u32 = DATA + 4;
    const SEED: u32 = DATA + 8;
    const RESULT: u32 = DATA + 0x10;
    const ANSWERS: u32 = DATA + 0x100;
    /// The object under test (states, screens, load screens: 0x2000 bytes).
    const THIS: u32 = DATA + 0x1000;
    const APP_OBJ: u32 = DATA + 0x3000;
    const REAL_FE: u32 = DATA + 0x3200;
    const GFX_OBJ: u32 = DATA + 0x3400;
    const IFACE_OBJ: u32 = DATA + 0x4500;
    /// The card manager (its `+0x434` is the device, `+0x428` the slot word).
    const MC_OBJ: u32 = DATA + 0x4600;
    const DEVICE_OBJ: u32 = DATA + 0x4e00;
    /// The memory-card UI object (`gp - 0x10c8`).
    const UI_OBJ: u32 = DATA + 0x4f00;
    const SCREEN_OBJ: u32 = DATA + 0x5200;
    const ENGINE_OBJ: u32 = DATA + 0x5300;
    const FACTORY_OBJ: u32 = DATA + 0x5400;
    const SOUND_OBJ: u32 = DATA + 0x5500;
    const INPUT_OBJ: u32 = DATA + 0x5600;
    const OWNER_OBJ: u32 = DATA + 0x5700;
    /// The application's section object (`app + 0xc0`) and the dialog choice object (`gp - 0x204`).
    const SECTION_OBJ: u32 = DATA + 0x5800;
    const CHOICE_OBJ: u32 = DATA + 0x5900;
    /// The save buffer and the objects the callees hand out.
    const BUFFER: u32 = DATA + 0x5a00;
    const WIDGETS: u32 = DATA + 0x6000;
    const POOL: u32 = DATA + 0x7000;
    const GVT: u32 = DATA + 0xa000;
    const GVT_BYTES: u32 = 0x400;
    const JOURNAL: u32 = DATA + 0xa400;
    /// The credits' text ids make about 180 calls; the journal records wrap after 100.
    const MAX_CALLS: u32 = 250;

    /// Fixtures of the credits and the PDA candidates (above the journal, below the gate word).
    const CREDITS_TEXT: u32 = DATA + 0xe000;
    const CREDITS_GLYPHS: u32 = DATA + 0xe400;
    const CREDITS_FONT: u32 = DATA + 0xea00;
    const RENDER_STATE: u32 = DATA + 0xeb00;
    const CARD_TEXT_A: u32 = DATA + 0xec00;
    const CARD_TEXT_B: u32 = DATA + 0xec40;
    const KEYBOARD_OBJ: u32 = DATA + 0xed00;
    /// Gate words: the wide text the text table answers (0: the generic answer), the credits'
    /// `GetSize` writing its box, the screen lookup never answering null.
    const PDA_TEXT_PTR: u32 = DATA + 0xf010;
    const BOX_MODE: u32 = DATA + 0xf014;
    const FIND_MODE: u32 = DATA + 0xf018;
    /// The generic vtable's entries `0xa0 / 8` (`GetSize`) and `0x20 / 8` (the text table's
    /// `GetText`).
    const GET_SIZE_SLOT: u32 = fakes::FAKE + 0x10 * 20;
    const GET_TEXT_SLOT: u32 = fakes::FAKE + 0x10 * 4;
    const USTR_TO_ASCII: u32 = 0x002c_2580;
    const SSX_APP_WORD: u32 = 0x004a_28a8;

    const SPRINTF: u32 = 0x0041_7828;
    const MEMSET: u32 = 0x0041_6210;
    const MC_DEVICE: u32 = 0x434;

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 16)
    }

    fn pool(k: u32) -> u32 {
        POOL + 0x400 * (k % 12)
    }

    /// A pointer with its upper half as compiled 64-bit code could leave it.
    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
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
            12..=14 => pool(r >> 8),
            15 => widget(r >> 8),
            16 => 0x20 | (r >> 8) % 64,
            17 => (r >> 8) % 0x100 * 4,
            18 => 0x4000 + (r >> 8) % 0x1000,
            _ => (r >> 8) % 6,
        }
    }

    /// The pick `h` makes from `values`.
    fn pick<T: Copy>(h: u64, values: &[T]) -> T {
        values[(h % values.len() as u64) as usize]
    }

    /// An independent pseudo-random digit `< n` for choice `k` of fixture `seed`.
    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    /// A private stack buffer the typed side folds into native Rust or lends: the old body's
    /// `StrHash`, `sprintf` and `memset` on it are internal.
    fn on_stack(address: u32) -> bool {
        address >= difftest::SP - 0x4000 && address < difftest::SP
    }

    /// The calls on a private stack buffer the typed side does without.
    fn private(target: u32, a0: u32) -> bool {
        matches!(target, STR_HASH | SPRINTF | MEMSET | USTR_TO_ASCII) && on_stack(a0)
    }

    /// The test's `map`: every call is compared as it is, except those on private stack buffers.
    fn keep(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if private(call[0] as u32, call[1] as u32) {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    macro_rules! fake_slots {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:expr $(,)?)),* $(,)?) => {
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
            fake_00145f90,
            s01,
            OVERRIDE_00145F90,
            f_00145f90__generated,
            0x0014_5f90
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
            fake_00148950,
            s01,
            OVERRIDE_00148950,
            f_00148950__generated,
            0x0014_8950
        ),
        (
            fake_0014a130,
            s01,
            OVERRIDE_0014A130,
            f_0014a130__generated,
            0x0014_a130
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
            fake_0014e048,
            s01,
            OVERRIDE_0014E048,
            f_0014e048__generated,
            0x0014_e048
        ),
        (
            fake_0014e0c0,
            s01,
            OVERRIDE_0014E0C0,
            f_0014e0c0__generated,
            0x0014_e0c0
        ),
        (
            fake_00152688,
            s01,
            OVERRIDE_00152688,
            f_00152688__generated,
            0x0015_2688
        ),
        (
            fake_00152728,
            s01,
            OVERRIDE_00152728,
            f_00152728__generated,
            0x0015_2728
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
            fake_00152bb0,
            s01,
            OVERRIDE_00152BB0,
            f_00152bb0__generated,
            0x0015_2bb0
        ),
        (
            fake_00152de0,
            s01,
            OVERRIDE_00152DE0,
            f_00152de0__generated,
            0x0015_2de0
        ),
        (
            fake_00156b28,
            s01,
            OVERRIDE_00156B28,
            f_00156b28__generated,
            0x0015_6b28
        ),
        (
            fake_00186518,
            s02,
            OVERRIDE_00186518,
            f_00186518__generated,
            0x0018_6518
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
            fake_001a1cd0,
            s03,
            OVERRIDE_001A1CD0,
            f_001a1cd0__generated,
            0x001a_1cd0
        ),
        (
            fake_001ced90,
            s04,
            OVERRIDE_001CED90,
            f_001ced90__generated,
            0x001c_ed90
        ),
        (
            fake_001d3160,
            s04,
            OVERRIDE_001D3160,
            f_001d3160__generated,
            0x001d_3160
        ),
        (
            fake_001d31c0,
            s04,
            OVERRIDE_001D31C0,
            f_001d31c0__generated,
            0x001d_31c0
        ),
        (
            fake_001d32e0,
            s04,
            OVERRIDE_001D32E0,
            f_001d32e0__generated,
            0x001d_32e0
        ),
        (
            fake_001d3340,
            s04,
            OVERRIDE_001D3340,
            f_001d3340__generated,
            0x001d_3340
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
            fake_001d64c0,
            s04,
            OVERRIDE_001D64C0,
            f_001d64c0__generated,
            0x001d_64c0
        ),
        (
            fake_001d9948,
            s04,
            OVERRIDE_001D9948,
            f_001d9948__generated,
            0x001d_9948
        ),
        (
            fake_0020a380,
            s05,
            OVERRIDE_0020A380,
            f_0020a380__generated,
            0x0020_a380
        ),
        (
            fake_0020d110,
            s05,
            OVERRIDE_0020D110,
            f_0020d110__generated,
            0x0020_d110
        ),
        (
            fake_0020e900,
            s05,
            OVERRIDE_0020E900,
            f_0020e900__generated,
            0x0020_e900
        ),
        (
            fake_00211270,
            s05,
            OVERRIDE_00211270,
            f_00211270__generated,
            0x0021_1270
        ),
        (
            fake_00211380,
            s05,
            OVERRIDE_00211380,
            f_00211380__generated,
            0x0021_1380
        ),
        (
            fake_00212080,
            s05,
            OVERRIDE_00212080,
            f_00212080__generated,
            0x0021_2080
        ),
        (
            fake_00227f80,
            s05,
            OVERRIDE_00227F80,
            f_00227f80__generated,
            0x0022_7f80
        ),
        (
            fake_00230488,
            s06,
            OVERRIDE_00230488,
            f_00230488__generated,
            0x0023_0488
        ),
        (
            fake_00233640,
            s06,
            OVERRIDE_00233640,
            f_00233640__generated,
            0x0023_3640
        ),
        (
            fake_0023ca28,
            s06,
            OVERRIDE_0023CA28,
            f_0023ca28__generated,
            0x0023_ca28
        ),
        (
            fake_00241200,
            s06,
            OVERRIDE_00241200,
            f_00241200__generated,
            0x0024_1200
        ),
        (
            fake_00287410,
            s07,
            OVERRIDE_00287410,
            f_00287410__generated,
            0x0028_7410
        ),
        (
            fake_00287488,
            s07,
            OVERRIDE_00287488,
            f_00287488__generated,
            0x0028_7488
        ),
        (
            fake_00287520,
            s07,
            OVERRIDE_00287520,
            f_00287520__generated,
            0x0028_7520
        ),
        (
            fake_00287558,
            s07,
            OVERRIDE_00287558,
            f_00287558__generated,
            0x0028_7558
        ),
        (
            fake_002875d0,
            s07,
            OVERRIDE_002875D0,
            f_002875d0__generated,
            0x0028_75d0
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
            fake_0028fa98,
            s07,
            OVERRIDE_0028FA98,
            f_0028fa98__generated,
            0x0028_fa98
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
            fake_00317e98,
            s10,
            OVERRIDE_00317E98,
            f_00317e98__generated,
            0x0031_7e98
        ),
        (
            fake_0036a020,
            s12,
            OVERRIDE_0036A020,
            f_0036a020__generated,
            0x0036_a020
        ),
        (
            fake_00397b08,
            s13,
            OVERRIDE_00397B08,
            f_00397b08__generated,
            0x0039_7b08
        ),
        (
            fake_00397b70,
            s13,
            OVERRIDE_00397B70,
            f_00397b70__generated,
            0x0039_7b70
        ),
        (
            fake_00397c40,
            s13,
            OVERRIDE_00397C40,
            f_00397c40__generated,
            0x0039_7c40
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
            fake_0039e390,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            0x0039_e390
        ),
        (
            fake_0039e510,
            s13,
            OVERRIDE_0039E510,
            f_0039e510__generated,
            0x0039_e510
        ),
        (
            fake_0039f190,
            s13,
            OVERRIDE_0039F190,
            f_0039f190__generated,
            0x0039_f190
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
            fake_003a0c50,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            fake_003a1000,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            0x003a_1000
        ),
        (
            fake_003a1f18,
            s13,
            OVERRIDE_003A1F18,
            f_003a1f18__generated,
            0x003a_1f18
        ),
        (
            fake_003e62d0,
            s14,
            OVERRIDE_003E62D0,
            f_003e62d0__generated,
            0x003e_62d0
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

    /// The callees of the credits' and the profile PDA's candidates (a second table: the macro
    /// above defines its own installer).
    macro_rules! extra_slots {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:expr $(,)?)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $target);
                }
            )*

            fn install_extra_fakes() {
                $(fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ee::$module::$slot)), $name);)*
            }
        };
    }

    extra_slots!(
        (
            fake_00147138,
            s01,
            OVERRIDE_00147138,
            f_00147138__generated,
            0x0014_7138
        ),
        (
            fake_00147170,
            s01,
            OVERRIDE_00147170,
            f_00147170__generated,
            0x0014_7170
        ),
        (
            fake_001cb030,
            s04,
            OVERRIDE_001CB030,
            f_001cb030__generated,
            0x001c_b030
        ),
        (
            fake_001ccf70,
            s04,
            OVERRIDE_001CCF70,
            f_001ccf70__generated,
            0x001c_cf70
        ),
        (
            fake_001cb418,
            s04,
            OVERRIDE_001CB418,
            f_001cb418__generated,
            0x001c_b418
        ),
        (
            fake_001cd088,
            s04,
            OVERRIDE_001CD088,
            f_001cd088__generated,
            0x001c_d088
        ),
        (
            fake_001cd0b0,
            s04,
            OVERRIDE_001CD0B0,
            f_001cd0b0__generated,
            0x001c_d0b0
        ),
        (
            fake_001ce3c8,
            s04,
            OVERRIDE_001CE3C8,
            f_001ce3c8__generated,
            0x001c_e3c8
        ),
        (
            fake_001ce408,
            s04,
            OVERRIDE_001CE408,
            f_001ce408__generated,
            0x001c_e408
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
            fake_00241dc8,
            s06,
            OVERRIDE_00241DC8,
            f_00241dc8__generated,
            0x0024_1dc8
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
            fake_002c24d0,
            s08,
            OVERRIDE_002C24D0,
            f_002c24d0__generated,
            0x002c_24d0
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
            fake_002c2580,
            s08,
            OVERRIDE_002C2580,
            f_002c2580__generated,
            0x002c_2580
        ),
        (
            fake_0039f290,
            s13,
            OVERRIDE_0039F290,
            f_0039f290__generated,
            0x0039_f290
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
            fake_003a12d0,
            s13,
            OVERRIDE_003A12D0,
            f_003a12d0__generated,
            0x003a_12d0
        ),
        (
            fake_003a2068,
            s13,
            OVERRIDE_003A2068,
            f_003a2068__generated,
            0x003a_2068
        ),
        (
            fake_0039e6b8,
            s13,
            OVERRIDE_0039E6B8,
            f_0039e6b8__generated,
            0x0039_e6b8
        ),
        (
            fake_00391e30,
            s12,
            OVERRIDE_00391E30,
            f_00391e30__generated,
            0x0039_1e30
        ),
        (
            fake_00416810,
            s15,
            OVERRIDE_00416810,
            f_00416810__generated,
            0x0041_6810
        ),
    );

    /// `Font_MeasureTextW`: the typed credits measure in Rust, so the old side runs the real
    /// measure here, left out of the comparison (its registers afterwards are the ones the
    /// typed calls leave: zero).
    fn fake_003921f0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    /// `MCManager_GetCardErrorText`: the typed refresh asks `get_card_error_text_value` (the same
    /// card calls), so the old side asks the same here, writes the text where the old body gave
    /// its buffer, and leaves its own entry out of the comparison.
    fn fake_00241710(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        if let Some(entry) = ssx3_ee_rt::prof::trace::pop_last() {
            assert!(
                entry.ra == ra,
                "the last recorded call is not GetCardErrorText"
            );
        }
        let (manager, slot, destination) =
            (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        let text = ssx3_game_movie::movieplayer::get_card_error_text_value(c, manager, slot);
        match text {
            Ok(Some(units)) => {
                for (index, unit) in units.iter().chain([&0u16]).enumerate() {
                    c.sh(destination + 2 * index as u32, *unit as u64);
                }
            }
            Ok(None) => {}
            // An unwound callee: `pc` is already the unwinding address.
            Err(_) => return,
        }
        c.pc = ra;
    }

    fn install_hand_fakes() {
        fakes::hook(0x0039_21f0, fake_003921f0);
        fakes::hook(0x0024_1710, fake_00241710);
    }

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

    fn fake_miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    /// The text a `sprintf`-family format produces for one integer argument (`%d`).
    fn format_guest(c: &mut Cpu, format: u32, arg: u64) -> String {
        let mut text = String::new();
        let mut at = format;
        loop {
            let byte = c.lbu(at) as u8;
            at += 1;
            match byte {
                0 => break,
                b'%' => {
                    let mut spec = c.lbu(at) as u8;
                    at += 1;
                    // An optional `0` flag and width (`%03d`).
                    let zero = spec == b'0';
                    if zero {
                        spec = c.lbu(at) as u8;
                        at += 1;
                    }
                    let mut width = 0usize;
                    while spec.is_ascii_digit() {
                        width = width * 10 + (spec - b'0') as usize;
                        spec = c.lbu(at) as u8;
                        at += 1;
                    }
                    match spec {
                        b'd' if zero => {
                            text.push_str(&format!("{:0width$}", arg as u32 as i32, width = width))
                        }
                        b'd' => {
                            text.push_str(&format!("{:width$}", arg as u32 as i32, width = width))
                        }
                        b'%' => text.push('%'),
                        _ => panic!("fixture format {format:#x} has an unhandled conversion"),
                    }
                }
                other => text.push(other as char),
            }
        }
        text
    }

    /// What the fake sees at pointer `a1` when the text consumer is called: the record of call `n`.
    fn journal(c: &mut Cpu, n: u32, target: u32) {
        let a1 = if target == BE_PLAYER_SET_NAME {
            c.g[A2][0] as u32
        } else {
            c.g[A1][0] as u32
        };
        let record = JOURNAL + 0x80 * (n % 100);
        c.bus.write32(record, target);
        if (target != UI_TEXT_SET_STRING && target != BE_PLAYER_SET_NAME) || !on_stack(a1) {
            return;
        }
        let mut done = false;
        for i in 0..0x40 {
            let byte = if done { 0 } else { c.lbu(a1 + i) as u8 };
            if byte == 0 {
                done = true;
            }
            c.bus.write8(record + 4 + i, byte);
        }
    }

    /// The answer a callee gives, by target: the fixture's objects for the lookups, bounded small
    /// values for the slots and counts, otherwise (`None`) the per-seed table.
    fn special(
        c: &mut Cpu,
        (a0, a1): (u64, u64),
        target: u32,
        n: u32,
        h: u64,
        seed: u32,
    ) -> Option<u64> {
        Some(match target {
            BE_GET_INSTANCE => APP_OBJ as u64,
            BE_GET_INTERFACE => IFACE_OBJ as u64,
            MC_MANAGER_GET => MC_OBJ as u64,
            UI_SCREEN_FIND_OBJECT => {
                if h & 3 == 0 && c.bus.read32(FIND_MODE) != MAGIC {
                    0
                } else {
                    widget((h >> 8) as u32) as u64
                }
            }
            UI_ENGINE_CREATE_SCREEN => {
                if h % 5 == 0 {
                    0
                } else {
                    SCREEN_OBJ as u64
                }
            }
            MEM_ALLOC_NAMED => pool(n + 1) as u64,
            UI_ENGINE_CTOR => a0,
            UI_SCREEN_LOOKUP_VALUE => pick(h, &[0xffff, 0, 5, 0x1_0000_0003, 0xffff_ffff, 0x12345]),
            BE_GET_CHAR_STATE_FLAG => pick(h, &[0, 1, 0, 5, 0x1_0000_0000]),
            BE_GET_SECTION2_ENTRY => pick(h, &[0, pool(3) as u64, pool(5) as u64]),
            BE_PLAYER_GET_PAD_INDEX_BY_SLOT => pick(h, &[0, 1, 2, 3, 4, 8, u64::MAX]),
            QUERY_EVENT_REWARD => pick(h, &[0, 1, 3, 4, 5, 7, u64::MAX, 0x1_0000_0002]),
            BOLT_FILE_IS_LOADED => pick(h, &[0, 1, 1, 1, 0x1_0000_0000]),
            BOLT_FILE_GET_DATA => pick(h, &[pool(3) as u64, pool(5) as u64, pool(7) as u64]),
            BE_GET_SAVE_DATA_SIZE => 0x20,
            BE_SAVE_GET_PROFILE_SAVE_SIZE | BE_SAVE_GET_SYSTEM_SAVE_SIZE => {
                pick(h, &[0, 0x40, 0x200, 0x1_0000_0100])
            }
            BE_SAVE_GET_SAVE_BUFFER => BUFFER as u64,
            EA_CRC16 => {
                // Half of the seeds answer the very word the buffer ends with.
                let end = (a0 as u32).wrapping_add(a1 as u32);
                let stored = (c.lbu(end) as u32)
                    | (c.lbu(end + 1) as u32) << 8
                    | (c.lbu(end + 2) as u32) << 16
                    | (c.lbu(end + 3) as u32) << 24;
                if (seed + n) % 3 == 0 {
                    sx(stored ^ 1)
                } else {
                    sx(stored)
                }
            }
            AUDIO_GET_INSTANCE => pick(h, &[0, 0x1234, 0x1234, 0x1234]),
            CREDITS_GET_FONT => {
                if seed % 13 == 0 {
                    0
                } else {
                    CREDITS_FONT as u64
                }
            }
            CREDITS_GET_LINE => {
                if h % 6 == 0 {
                    0
                } else {
                    (CREDITS_TEXT + 0x40 * ((h >> 8) % 8) as u32) as u64
                }
            }
            KEYBOARD_CTOR => KEYBOARD_OBJ as u64,
            GET_TEXT_SLOT if c.bus.read32(PDA_TEXT_PTR) != 0 => c.bus.read32(PDA_TEXT_PTR) as u64,
            _ => return None,
        })
    }

    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        let a1_word = c.g[A1][0];
        if private(target, a0 as u32) {
            // The private stack text: produced (or hashed) here so the consumers read the same.
            let a1 = c.g[A1][0] as u32;
            match target {
                STR_HASH => {
                    let hash = crate::ui_boundaries::str_hash(c, a0 as u32);
                    c.g[V0][0] = sx(hash);
                }
                SPRINTF => {
                    let arg = c.g[A2][0];
                    let text = format_guest(c, a1, arg);
                    for (i, byte) in text.bytes().enumerate() {
                        c.sb(a0 as u32 + i as u32, byte as u64);
                    }
                    c.sb(a0 as u32 + text.len() as u32, 0);
                    c.g[V0][0] = text.len() as u64;
                }
                USTR_TO_ASCII => {
                    let text =
                        ssx3_game_worldpainter::quadtree_9::ustr_to_ascii_bytes(c, a1 as u64);
                    for (i, byte) in text.iter().enumerate() {
                        c.sb(a0 as u32 + i as u32, *byte as u64);
                    }
                    c.sb(a0 as u32 + text.len() as u32, 0);
                    c.g[V0][0] = a0;
                }
                _ => {}
            }
            c.pc = c.g[RA][0] as u32;
            return;
        }
        let n = c.bus.read32(COUNT);
        assert!(n < MAX_CALLS, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        let seed = c.bus.read32(SEED);
        let h = fakes::mix((n as u64) << 32 ^ seed as u64 ^ target as u64);
        if target == GET_SIZE_SLOT && c.bus.read32(BOX_MODE) == MAGIC {
            // The credits' `GetSize`: the box (width, height, ...) it fills for the caller.
            let heights = [
                0x40c0_0000u32,
                0x4140_0000,
                0x41f0_0000,
                0xc0a0_0000,
                0,
                0x4220_0000,
            ];
            let a1 = a1_word as u32;
            c.bus
                .write32(a1, CREDIT_FLOATS[(h >> 4) as usize % CREDIT_FLOATS.len()]);
            c.bus
                .write32(a1 + 4, heights[(h >> 12) as usize % heights.len()]);
            c.bus.write32(
                a1 + 8,
                CREDIT_FLOATS[(h >> 20) as usize % CREDIT_FLOATS.len()],
            );
            c.bus.write32(a1 + 12, 0x3f80_0000);
        }
        journal(c, n, target);
        let hash = if target == STR_HASH {
            sx(crate::ui_boundaries::str_hash(c, a0 as u32))
        } else {
            0
        };
        fakes::fake_call(c, target);
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        if target == STR_HASH {
            answer = hash;
        }
        if let Some(special) = special(c, (a0, a1_word), target, n, h, seed) {
            answer = special;
        }
        c.g[V0][0] = answer;
        c.f[0] = FLOATS[(fakes::mix((n as u64) << 8 ^ target as u64) % 8) as usize];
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

    fn put(c: &mut Cpu, base: u32, field: u32, value: u32) {
        c.bus.write32(base + field, value);
    }

    fn gp_word(c: &mut Cpu, offset: i32, value: u32) {
        c.bus.write32(GAME_GP.wrapping_add(offset as u32), value);
    }

    /// The machine every test starts from: the objects the bodies reach, biased random contents,
    /// the generic vtable behind every object that has one, the callee answers, the gp globals and
    /// the argument lanes (the first a wide object pointer). The stack window is zero.
    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> difftest::Rng {
        let mut rng = fakes::machine(c, seed, 0x4e31_3808_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        install_extra_fakes();
        install_hand_fakes();
        c.hooks.miss = fake_miss;
        c.bus.write32(GATE, MAGIC);
        for gate in [PDA_TEXT_PTR, BOX_MODE, FIND_MODE] {
            c.bus.write32(gate, 0);
        }
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(
            UNWIND_AT,
            match seed {
                0..12 => u32::MAX,
                12..240 => seed % 7,
                _ => fakes::late_stop(seed),
            },
        );
        for offset in (0..0x1000u32).step_by(4) {
            c.bus.write32(difftest::SP - 0x1000 + offset, 0);
        }
        for (base, bytes) in [
            (THIS, 0x2000),
            (APP_OBJ, 0x200),
            (REAL_FE, 0x200),
            (GFX_OBJ, 0x1100),
            (IFACE_OBJ, 0x100),
            (MC_OBJ, 0x800),
            (DEVICE_OBJ, 0x100),
            (UI_OBJ, 0x300),
            (SCREEN_OBJ, 0x100),
            (ENGINE_OBJ, 0x100),
            (FACTORY_OBJ, 0x100),
            (SOUND_OBJ, 0x100),
            (INPUT_OBJ, 0x100),
            (OWNER_OBJ, 0x100),
            (SECTION_OBJ, 0x100),
            (CHOICE_OBJ, 0x100),
            (BUFFER, 0x400),
            (WIDGETS, 0x1000),
            (POOL, 0x3000),
        ] {
            fill_words(c, &mut rng, base, bytes);
        }
        fill_vtable(c, &mut rng, GVT);
        // The object graph.
        gp_word(c, -0x848, APP_OBJ);
        gp_word(c, -0x854, GFX_OBJ);
        gp_word(c, -0x10c8, UI_OBJ);
        gp_word(
            c,
            -0x204,
            [0, CHOICE_OBJ, CHOICE_OBJ, CHOICE_OBJ][seed as usize % 4],
        );
        gp_word(c, 0x2a90, GFX_OBJ);
        put(c, APP_OBJ, 0x7c, REAL_FE);
        put(c, APP_OBJ, 0x84, pool(seed + 2));
        put(c, APP_OBJ, 0x88, pool(seed + 3));
        put(c, APP_OBJ, 0x8c, pool(seed + 4));
        put(c, APP_OBJ, 0xc0, SECTION_OBJ);
        put(c, GFX_OBJ, 0x10d8, GVT);
        put(c, MC_OBJ, MC_DEVICE, DEVICE_OBJ);
        put(c, DEVICE_OBJ, 0, GVT);
        put(c, ENGINE_OBJ, 0, FACTORY_OBJ);
        put(c, FACTORY_OBJ, 4, GVT);
        put(c, SOUND_OBJ, 0, GVT);
        put(c, INPUT_OBJ, VTABLE, GVT);
        put(c, IFACE_OBJ, VTABLE, GVT);
        put(c, THIS, VTABLE, GVT);
        put(c, THIS, ENGINE, ENGINE_OBJ);
        put(c, THIS, SCREEN, SCREEN_OBJ);
        for k in 0..16 {
            put(c, widget(k), VTABLE, GVT);
        }
        for index in 0..12u32 {
            for field in [0x00, 0x04, 0x08] {
                put(c, pool(index), field, GVT);
            }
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
        // Argument lanes: whole registers, the first a (wide) object pointer.
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(widget(rng.next_u32()), rng.next_u32());
        c.g[A2][0] = random.rotate_left(17);
        c.g[A3][0] = random.rotate_left(33);
        c.g[T0][0] = random.rotate_left(5);
        c.g[T1][0] = random.rotate_left(9);
        c.g[T2][0] = random.rotate_left(21);
        c.g[T3][0] = random.rotate_left(27);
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

    /// A leaf (no guest calls): `kernel_map` keeps the fake-call count requirement off.
    macro_rules! leaf_test {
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
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    // -----------------------------------------------------------------------------------------
    // cFEStateMountainRoom. `mountain` draws the fields the bodies branch on: the widget fields
    // (each null now and then where the body null-checks), the character, slot and rating, the
    // bolt file handle (`-1` or a handle), the section entry, the texture handle, the player byte
    // and the widgets' flag and value words.

    /// A quarter of the seeds keep their unwinding call; the others run every call (the long
    /// name chains and loops need them).
    fn no_unwind(c: &mut Cpu, seed: u32) {
        if seed % 4 != 0 {
            c.bus.write32(UNWIND_AT, u32::MAX);
        }
    }

    fn mountain(c: &mut Cpu, seed: u32) {
        no_unwind(c, seed);
        for field in (0x48..=0xa4u32).step_by(4) {
            put(c, THIS, field, widget(field / 4 + seed));
        }
        put(
            c,
            THIS,
            0x48,
            [widget(1), widget(2), 0, widget(3)][digit(seed, 1, 4)],
        );
        put(c, THIS, 0x4c, [widget(4), 0, widget(5)][digit(seed, 2, 3)]);
        put(c, THIS, 0x50, [widget(6), widget(7), 0][digit(seed, 3, 3)]);
        put(c, THIS, 0x54, [widget(8), 0, widget(9)][digit(seed, 4, 3)]);
        put(c, THIS, 0xa8, widget(10));
        put(c, THIS, 0xac, widget(11));
        put(c, THIS, 0xb0, [0, 3, 0x12, u32::MAX][digit(seed, 5, 4)]);
        put(c, THIS, 0xb4, [u32::MAX, 0, 1, 2, 3, 4][digit(seed, 6, 6)]);
        c.bus
            .write8(THIS + 0xb8, [0, 1, 5, 9, 0xff][digit(seed, 7, 5)]);
        put(
            c,
            THIS,
            0xbc,
            [u32::MAX, u32::MAX, 0, 5, 0x7fff_ffff][digit(seed, 8, 5)],
        );
        put(c, THIS, 0xc0, [0, pool(3), pool(4)][digit(seed, 9, 3)]);
        put(c, THIS, 0xc4, [u32::MAX, 0, 9][digit(seed, 10, 3)]);
        c.bus
            .write8(THIS + 0x44, [0, 1, 2, 0xff, 0x80][digit(seed, 11, 5)]);
        for k in 0..16u32 {
            let flags = [0, 0x40, 0x40, 0x7f, 0xffff_ffc0][digit(seed, 100 + k, 5)];
            put(c, widget(k), 0x14, flags);
            put(
                c,
                widget(k),
                0x18,
                [0, 1, 2, 3, 4, u32::MAX][digit(seed, 120 + k, 6)],
            );
        }
        put(
            c,
            ENGINE_OBJ,
            0x14,
            [SOUND_OBJ, 0, SOUND_OBJ][digit(seed, 12, 3)],
        );
        c.bus.write32(GAME_GP + 0x2968, GVT);
    }

    boundary_test!(
        mountain_room_ctor_boundary,
        0x001d_2678,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_ctor_a,
        60,
        |c, seed, _rng| {
            mountain(c, seed);
            c.g[A2][0] =
                [0u64, 1, 2, 0x1_0000_0001, 0xff, 0x80, u64::MAX, 0x7f][digit(seed, 13, 8)];
        }
    );
    boundary_test!(
        mountain_room_dtor_boundary,
        0x001d_28f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_dtor_a,
        60,
        |c, seed, _rng| mountain(c, seed)
    );
    boundary_test!(
        mountain_room_init_boundary,
        0x001d_2990,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_init_a,
        60,
        |c, seed, _rng| mountain(c, seed)
    );
    boundary_test!(
        mountain_room_on_activate_boundary,
        0x001d_2a90,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_on_activate_a,
        24,
        |c, seed, _rng| mountain(c, seed)
    );

    /// The widget a name-hash test gives `OnWidgetCreated`: the hash of one of the names the
    /// body compares with (index 0 is `"RewardGalleryPosters"`), or a random word (past the list).
    fn created_name(c: &mut Cpu, index: usize) -> u32 {
        let mut names = vec![STR_REWARD_GALLERY_POSTERS];
        names.extend(CREATED_CHAIN.iter().map(|(string, _)| *string));
        match names.get(index) {
            Some(&string) => crate::ui_boundaries::str_hash(c, string),
            None => 0x1234_5678,
        }
    }

    boundary_test!(
        mountain_room_on_widget_created_boundary,
        0x001d_2ad0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_on_widget_created_a,
        200,
        |c, seed, _rng| {
            mountain(c, seed);
            // Every name (and none) is drawn by several seeds, with no unwinding.
            c.bus
                .write32(UNWIND_AT, if seed % 5 == 0 { seed % 7 } else { u32::MAX });
            let target = widget(seed / 3 + 1);
            let name = created_name(c, seed as usize % 33);
            put(c, target, 0x38, name);
            c.g[A1][0] = wide(target, seed);
        }
    );
    boundary_test!(
        mountain_room_handle_input_boundary,
        0x001d_2ea0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_handle_input_a,
        80,
        |c, seed, _rng| {
            mountain(c, seed);
            c.g[A1][0] = wide(INPUT_OBJ, seed);
        }
    );
    leaf_test!(
        mountain_room_on_widget_notify_boundary,
        0x001d_2f40,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_on_widget_notify_a,
        24,
        |c, seed, _rng| {
            c.g[A2][0] = [
                0u64,
                1,
                5,
                7,
                8,
                9,
                10,
                11,
                u64::MAX,
                0x1_0000_0008,
                0x1_0000_0000,
                9,
            ][seed as usize % 12];
        }
    );
    boundary_test!(
        mountain_room_on_widget_action_boundary,
        0x001d_2f68,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_on_widget_action_a,
        200,
        |c, seed, _rng| {
            mountain(c, seed);
            c.g[A1][0] = if digit(seed, 14, 8) == 0 {
                0
            } else {
                wide(widget(seed), seed)
            };
            c.g[A2][0] = [
                0u64,
                1,
                1,
                1,
                2,
                5,
                5,
                5,
                6,
                6,
                7,
                8,
                u64::MAX,
                0x1_0000_0005,
                3,
            ][digit(seed, 15, 15)];
        }
    );
    boundary_test!(
        mountain_room_update_boundary,
        0x001d_3120,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_update_a,
        40,
        |c, seed, _rng| mountain(c, seed)
    );
    boundary_test!(
        mountain_room_request_image_boundary,
        0x001d_3160,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_request_image_a,
        60,
        |c, seed, _rng| mountain(c, seed)
    );
    boundary_test!(
        mountain_room_poll_image_load_boundary,
        0x001d_31c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_poll_image_load_a,
        160,
        |c, seed, _rng| {
            mountain(c, seed);
            put(c, THIS, 0xbc, [0, 5, 0x40, 0x7fff_ffff][digit(seed, 16, 4)]);
        }
    );
    boundary_test!(
        mountain_room_show_image_boundary,
        0x001d_32e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_show_image_a,
        24,
        |c, seed, _rng| mountain(c, seed)
    );
    boundary_test!(
        mountain_room_update_event_icons_boundary,
        0x001d_3340,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_update_event_icons_a,
        40,
        |c, seed, _rng| {
            mountain(c, seed);
            // Icon kinds (two bytes each, a negative one ends the cell): every kind, one past the
            // last, a full, a short and an empty cell.
            const KINDS: [[&[i8]; 2]; 3] = [
                [&[1, 0, -1], &[0, 2, 3, 4, 5]],
                [&[-1], &[5, 6, 0, 1, -1]],
                [&[4, 5, 4, -1], &[2, 3, 1, 0, 7]],
            ];
            for (row, cells) in KINDS.iter().enumerate() {
                for (column, kinds) in cells.iter().enumerate() {
                    for (index, &kind) in kinds.iter().enumerate() {
                        let at = row * 0x28 + column * 10 + index * 2;
                        c.bus.write8(EVENT_ICON_TABLE + at as u32, kind as u8);
                    }
                }
            }
            // Every icon list holds widgets (a list can never run past its words).
            for field in (0x48..=0xacu32).step_by(4) {
                put(c, THIS, field, widget(field / 4 + seed));
            }
            // The reward answers come in runs, with no unwinding.
            c.bus
                .write32(UNWIND_AT, if seed % 6 == 0 { seed % 7 } else { u32::MAX });
        }
    );

    // -----------------------------------------------------------------------------------------
    // MemCardUI. `memcard` draws the UI object's words: the save type (every value, negative and
    // past the end), the slot and player, the read buffer cursor (unaligned too), the start
    // buffer, the verify-pending flag and the buffer state; the options block word the audio
    // settings are read from is random. Every callee answer comes from the per-seed table
    // (the checksum answers match the stored word for two thirds of the calls).

    fn memcard(c: &mut Cpu, seed: u32, rng: &mut difftest::Rng) {
        no_unwind(c, seed);
        put(
            c,
            UI_OBJ,
            mcu::MODE,
            [1, 1, 0, 2, 3, u32::MAX, 1, 2][digit(seed, 1, 8)],
        );
        put(c, UI_OBJ, mcu::SLOT, [0, 1, 7][digit(seed, 2, 3)]);
        put(c, UI_OBJ, mcu::PLAYER, [0, 1, 2][digit(seed, 3, 3)]);
        put(
            c,
            UI_OBJ,
            mcu::READ_BUFFER,
            BUFFER + [0, 0, 1, 2, 3][digit(seed, 4, 5)],
        );
        put(
            c,
            UI_OBJ,
            mcu::START_BUFFER,
            [0, pool(2), BUFFER][digit(seed, 5, 3)],
        );
        put(
            c,
            UI_OBJ,
            mcu::VERIFY_PENDING,
            [0, 1, 1, 5][digit(seed, 6, 4)],
        );
        put(
            c,
            UI_OBJ,
            mcu::BUFFER_STATE,
            [0, 1, 1, 2, 5][digit(seed, 7, 5)],
        );
        c.bus.write32(OPTIONS_BLOCK, rng.next_u32());
    }

    boundary_test!(
        mem_card_ui_read_save_chunk_boundary,
        0x001d_5c28,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_read_save_chunk_a,
        160,
        |c, seed, rng| {
            memcard(c, seed, rng);
            c.g[A0][0] = [
                0u64,
                u64::MAX,
                1,
                0x40,
                0x4000,
                0x4001,
                0x1_0000_0010,
                5,
                0x3fff,
                0xffff_ffff_8000_0000,
                0x1000,
            ][digit(seed, 8, 11)];
        }
    );
    boundary_test!(
        mem_card_ui_begin_load_boundary,
        0x001d_5df0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_begin_load_a,
        80,
        |c, seed, rng| memcard(c, seed, rng)
    );
    boundary_test!(
        mem_card_ui_apply_loaded_data_boundary,
        0x001d_5f40,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_apply_loaded_data_a,
        120,
        |c, seed, rng| memcard(c, seed, rng)
    );

    // -----------------------------------------------------------------------------------------
    // OVScreenOverlayMenu and OVScreenYNDialogQuitGame.

    fn overlay(c: &mut Cpu, seed: u32) {
        no_unwind(c, seed);
        gp_word(c, -0x890, [0, 1, 2, 3, 0, 1][digit(seed, 1, 6)]);
        put(c, CHOICE_OBJ, 0x64, [0, 1][digit(seed, 2, 2)]);
        put(c, CHOICE_OBJ, 0x68, [0, 1, 1][digit(seed, 3, 3)]);
    }

    /// Our own texts of the first overlay button (the table the text index selects).
    const OVERLAY_TEXTS: u32 = DATA + 0xf200;

    /// The overlay menu's image data: the `"overlayOpt%d"` button-name format the old body
    /// formats into its stack frame (on hash bytes the text overran the frame and its saved
    /// `ra`), and the first button's text table, four pointers to our own texts.
    fn overlay_strings(c: &mut Cpu) {
        difftest::put_c_str(c, la(0x0047_0000, -0x1b40), "overlayOpt%d");
        for index in 0..4u32 {
            let text = OVERLAY_TEXTS + 0x20 * index;
            difftest::put_c_str(c, text, &format!("overlayText{index}"));
            c.bus.write32(OVERLAY_BUTTON_TEXTS + 4 * index, text);
        }
    }

    boundary_test!(
        overlay_menu_init_boundary,
        0x0020_d1d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_overlay_menu_init_a,
        60,
        |c, seed, _rng| {
            overlay(c, seed);
            overlay_strings(c);
        }
    );
    leaf_test!(
        overlay_menu_on_widget_notify_boundary,
        0x0020_d308,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_overlay_menu_on_widget_notify_a,
        24,
        |c, seed, _rng| {
            c.g[A2][0] = [0u64, 5, 6, 7, 6, 0x1_0000_0006, u64::MAX, 0x6][seed as usize % 8];
        }
    );
    leaf_test!(
        overlay_menu_on_widget_action_boundary,
        0x0020_d318,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_overlay_menu_on_widget_action_a,
        40,
        |c, seed, _rng| {
            c.g[A1][0] = [0u64, 0, 1, u64::MAX, 0x1_0000_0000, 0x4000][seed as usize % 6];
            c.g[A2][0] = [0u64, 5, 5, 1, u64::MAX, 0x1_0000_0005, 6][digit(seed, 4, 7)];
        }
    );
    boundary_test!(
        yn_dialog_quit_game_update_boundary,
        0x0020_dbd0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_yn_dialog_quit_game_update_a,
        80,
        |c, seed, _rng| overlay(c, seed)
    );
    boundary_test!(
        overlay_menu_dtor_boundary,
        0x0021_c708,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_overlay_menu_dtor_a,
        24,
        |c, seed, _rng| overlay(c, seed)
    );
    boundary_test!(
        overlay_menu_ctor_boundary,
        0x0021_c730,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_overlay_menu_ctor_a,
        24,
        |c, seed, _rng| overlay(c, seed)
    );
    boundary_test!(
        yn_dialog_quit_game_dtor_boundary,
        0x0021_c928,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_yn_dialog_quit_game_dtor_a,
        24,
        |c, seed, _rng| overlay(c, seed)
    );
    boundary_test!(
        yn_dialog_quit_game_ctor_boundary,
        0x0021_c950,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_yn_dialog_quit_game_ctor_a,
        24,
        |c, seed, _rng| overlay(c, seed)
    );

    // -----------------------------------------------------------------------------------------
    // OVScreenProfileSavePDA. `pda` draws the state's words: the pending flag, the screen mode, the
    // show flag and shown word, the close flag, the owner word; the card manager's slot word and
    // device come from the shared graph; the system record byte (one or two pads) is drawn.

    fn pda(c: &mut Cpu, seed: u32) {
        no_unwind(c, seed);
        put(c, THIS, 0x1c0, [0, 1, 6][digit(seed, 1, 3)]);
        put(c, THIS, 0x214, [3, 0, 3, 5][digit(seed, 2, 4)]);
        put(c, THIS, 0x22c, [0, 1, 1][digit(seed, 3, 3)]);
        put(c, THIS, 0x230, [0, 1, 5, 1][digit(seed, 4, 4)]);
        put(c, THIS, 0x1ac, [0, 1, 0][digit(seed, 5, 3)]);
        put(c, THIS, 0x278, [0x18, 0, 0x18, 3][digit(seed, 6, 4)]);
        c.bus
            .write8(SYSTEM_RECORD + 0x49, [0, 1, 2, 2][digit(seed, 7, 4)]);
    }

    /// The slot-name formats the PDA's old bodies format into their stack frames: `"player%d"`
    /// (`STR_CARD_SLOT_FORMAT`) and the label's `"%d"`. On hash bytes the text overran the frame
    /// and its saved `ra`.
    fn pda_formats(c: &mut Cpu) {
        difftest::put_c_str(c, STR_CARD_SLOT_FORMAT, "player%d");
        difftest::put_c_str(c, la(0x004a_0000, 0x2138), "%d");
    }

    boundary_test!(
        pda_ctor_boundary,
        0x0021_1088,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_ctor_a,
        120,
        |c, seed, _rng| {
            pda(c, seed);
            c.g[A2][0] = [
                0u64,
                1,
                2,
                3,
                0x10,
                0x80,
                0xff,
                0x1_0000_0102,
                0x7e,
                4,
                0x40,
                0x180,
            ][digit(seed, 8, 12)];
        }
    );
    boundary_test!(
        pda_init_boundary,
        0x0021_11a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_init_a,
        60,
        |c, seed, _rng| pda(c, seed)
    );
    boundary_test!(
        pda_v26_boundary,
        0x0021_1220,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_v26_a,
        60,
        |c, seed, _rng| pda(c, seed)
    );
    boundary_test!(
        pda_reset_slot_list_boundary,
        0x0021_1270,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_reset_slot_list_a,
        100,
        |c, seed, _rng| {
            pda(c, seed);
            pda_formats(c);
        }
    );
    boundary_test!(
        pda_v37_boundary,
        0x0021_1850,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_state_profile_hide_action_buttons_a,
        100,
        |c, seed, _rng| {
            pda(c, seed);
            c.g[A1][0] = [0u64, 1, 5, u64::MAX, 0x1_0000_0001, 1, 0][digit(seed, 9, 7)];
        }
    );
    boundary_test!(
        pda_v38_boundary,
        0x0021_1970,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_v38_a,
        40,
        |c, seed, _rng| {
            pda(c, seed);
            c.g[A1][0] = [0u64, 1, 5, u64::MAX, 0x1_0000_0001][digit(seed, 9, 5)];
        }
    );
    boundary_test!(
        pda_v39_boundary,
        0x0021_1a08,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_state_profile_hide_main_button_a,
        40,
        |c, seed, _rng| {
            pda(c, seed);
            c.g[A2][0] = [0u64, 1, 5, u64::MAX, 0x1_0000_0001][digit(seed, 9, 5)];
        }
    );
    boundary_test!(
        pda_v33_boundary,
        0x0021_1aa8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_v33_a,
        60,
        |c, seed, _rng| pda(c, seed)
    );
    boundary_test!(
        pda_shutdown_boundary,
        0x0021_1b10,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_shutdown_a,
        24,
        |c, seed, _rng| pda(c, seed)
    );
    boundary_test!(
        pda_on_widget_notify_boundary,
        0x0021_1b38,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_on_widget_notify_a,
        80,
        |c, seed, _rng| {
            pda(c, seed);
            c.g[A2][0] =
                [6u64, 8, 9, 7, 0, 5, 10, u64::MAX, 0x1_0000_0008, 8, 6, 9][digit(seed, 9, 12)];
        }
    );
    boundary_test!(
        pda_init_slot_labels_boundary,
        0x0021_2080,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_init_slot_labels_a,
        40,
        |c, seed, _rng| {
            pda(c, seed);
            pda_formats(c);
        }
    );
    leaf_test!(
        debug_printf_stub_boundary,
        0x0021_2680,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_debug_printf_stub_a,
        24,
        |c, seed, _rng| {
            c.g[A0][0] = wide(widget(seed), seed);
        }
    );
    boundary_test!(
        pda_dtor_boundary,
        0x0022_1d88,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_dtor_a,
        24,
        |c, seed, _rng| pda(c, seed)
    );
    boundary_test!(
        pda_ctor_2_boundary,
        0x0022_1db0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_ctor_2_a,
        24,
        |c, seed, _rng| pda(c, seed)
    );

    // -----------------------------------------------------------------------------------------
    // cFEOptionsCredits.

    /// The state with its screen; the scroll widget is found (or not) by the fake lookup. The
    /// text lent to `SetTextId` is a hash of private text, answered by the folded fakes.
    fn credits(c: &mut Cpu, seed: u32) {
        no_unwind(c, seed);
        // The numbered text-id format the old body formats into its stack frame (on hash bytes
        // the text overran the frame and its saved `ra`).
        difftest::put_c_str(c, CREDITS_FORMAT, "kT_CREDITS%03d");
        put(c, THIS, 0x5c, [0, pool(1), pool(2)][digit(seed, 1, 3)]);
        // Some seeds unwind deep into the text-id runs.
        if seed % 4 != 0 && seed % 3 == 0 {
            c.bus
                .write32(UNWIND_AT, [3, 40, 120, 160][digit(seed, 2, 4)] as u32);
        }
    }

    // Branches: no scroll widget (lookup answers 0: only `cFEState_OnActivate` runs after the
    // store), a scroll widget (size get/set, activate, the 7 literal and 7 numbered runs of text
    // ids), unwinds at every call; the size vector is lent scratch (its address counts as equal).
    boundary_test!(
        credits_on_activate_boundary,
        0x0018_5ba0,
        ssx3_game_base::difftest::fakes::deleted_body,
        credits_on_activate_a,
        100,
        |c, seed, _rng| credits(c, seed)
    );

    // -----------------------------------------------------------------------------------------
    // cFELoadScreen and cFEStateProgressiveVerifyPS2.

    fn load_screen(c: &mut Cpu, seed: u32) {
        no_unwind(c, seed);
        put(c, SECTION_OBJ, 0x9c, [0, 1, 1, 7][digit(seed, 1, 4)]);
        crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, SECTION_OBJ);
        gp_word(c, -0x172c, [0x27, 0x27, 0, 5, 0x34][digit(seed, 2, 5)]);
        c.bus
            .write8(TWO_PLAYER_BYTE, [0, 1, 2][digit(seed, 3, 3)] as u8);
        put(c, THIS, 0x18, [u32::MAX, 0, 5][digit(seed, 4, 3)]);
        put(c, THIS, 0x0c, [0, pool(1), pool(2)][digit(seed, 5, 3)]);
        put(c, THIS, 0x10, [0, 3, 9][digit(seed, 6, 3)]);
        put(c, THIS, 0x14, [0, 4, 0][digit(seed, 7, 3)]);
    }

    boundary_test!(
        load_screen_load_boundary,
        0x0023_3438,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_load_screen_load_a,
        80,
        |c, seed, _rng| load_screen(c, seed)
    );
    boundary_test!(
        load_screen_unload_boundary,
        0x0023_3930,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_load_screen_unload_a,
        80,
        |c, seed, _rng| load_screen(c, seed)
    );

    fn verify(c: &mut Cpu, seed: u32) {
        no_unwind(c, seed);
        c.bus
            .write8(THIS + 0x48, [0, 0, 1][digit(seed, 1, 3)] as u8);
        put(
            c,
            THIS,
            0x4c,
            [0, 1, 1, 2, 0x12c, u32::MAX][digit(seed, 2, 6)],
        );
    }

    boundary_test!(
        progressive_verify_init_boundary,
        0x0024_5f50,
        ssx3_game_base::difftest::fakes::deleted_body,
        progressive_verify_ps2_init_a,
        60,
        |c, seed, _rng| verify(c, seed)
    );
    boundary_test!(
        progressive_verify_update_boundary,
        0x0024_6098,
        ssx3_game_base::difftest::fakes::deleted_body,
        progressive_verify_ps2_update_a,
        100,
        |c, seed, _rng| verify(c, seed)
    );
    // -----------------------------------------------------------------------------------------
    // cFEOptionsCredits_Render.

    /// PS2-valid floats for the widget's position, size and colour words.
    const CREDIT_FLOATS: [u32; 6] = [
        0x3f80_0000,
        0x4000_0000,
        0x3f00_0000,
        0x4140_0000,
        0xc040_0000,
        0,
    ];

    /// The font object: glyphs `0x20..=0x7e` in order (small deterministic metrics), the line
    /// count word, the base scale pair and the colour block.
    fn credits_font(c: &mut Cpu, seed: u32, rng: &mut difftest::Rng) {
        for k in 0..95u32 {
            let glyph = CREDITS_GLYPHS + 12 * k;
            let h = fakes::mix((seed as u64) << 16 | k as u64);
            c.bus.write16(glyph, 0x20 + k as u16);
            c.bus.write8(glyph + 2, 3 + (h & 7) as u8);
            c.bus.write8(glyph + 3, 4 + (h >> 4 & 7) as u8);
            c.bus.write8(glyph + 8, 4 + (h >> 8 & 7) as u8);
            c.bus.write8(glyph + 9, (h >> 12 & 3) as u8);
            c.bus
                .write8(glyph + 10, ((h >> 16 & 3) as u8).wrapping_sub(1));
        }
        for field in (0..0x80u32).step_by(4) {
            put(
                c,
                CREDITS_FONT,
                field,
                CREDIT_FLOATS[rng.next_u32() as usize % CREDIT_FLOATS.len()],
            );
        }
        put(c, CREDITS_FONT, 0, 95);
        put(c, CREDITS_FONT, 4, CREDITS_GLYPHS);
        put(c, CREDITS_FONT, 8, CREDITS_GLYPHS + 12);
        put(c, CREDITS_FONT, 0xc, 0x20);
        put(c, CREDITS_FONT, 0x10, 0x7e);
        put(c, CREDITS_FONT, 0x14, 1 + seed % 4);
        put(
            c,
            CREDITS_FONT,
            0x28,
            [0, 0xbf00_0000, 0x3f00_0000][digit(seed, 3, 3)],
        );
        put(
            c,
            CREDITS_FONT,
            0x2c,
            [0, 0xbf00_0000, 0x3f00_0000][digit(seed, 4, 3)],
        );
        put(
            c,
            CREDITS_FONT,
            0x34,
            [0x3f80_0000, 0x4000_0000][digit(seed, 5, 2)],
        );
    }

    /// The state with its scroll widget (null now and then), marker widget (null now and then),
    /// scroll position and speed, the widget's rectangles and colour, the font (null for some
    /// seeds through the `GetFont` answer), the render state word and eight lines of text.
    fn credits_render_fixture(c: &mut Cpu, seed: u32, rng: &mut difftest::Rng) {
        no_unwind(c, seed);
        c.bus.write32(BOX_MODE, MAGIC);
        let (scroll, marker) = (widget(1), widget(2));
        put(c, THIS, 0x5c, if seed % 11 == 0 { 0 } else { scroll });
        put(c, THIS, 0x58, if seed % 3 == 0 { 0 } else { marker });
        put(c, THIS, 0x60, (rng.next_u32() % 200).wrapping_sub(100));
        put(c, THIS, 0x64, [0xffff_fffd, 0, 5][digit(seed, 2, 3)]);
        for field in [0x1c, 0x20, 0x24, 0x28, 0x44, 0x48, 0x4c, 0x50, 0x54, 0x58] {
            put(
                c,
                scroll,
                field,
                CREDIT_FLOATS[rng.next_u32() as usize % CREDIT_FLOATS.len()],
            );
        }
        put(
            c,
            scroll,
            0x54,
            [0x3f80_0000, 0x4000_0000, 0x3f00_0000][digit(seed, 6, 3)],
        );
        c.bus.write16(scroll + 0xc8, (rng.next_u32() % 50) as u16);
        credits_font(c, seed, rng);
        put(c, GFX_OBJ, 0xe84, RENDER_STATE);
        put(c, RENDER_STATE, 8, rng.next_u32());
        gp_word(c, -0x59ec, 0x3dcc_cccd);
        const CHARS: [u16; 6] = [0x20, 0x41, 0x42, 0x7e, 0x5e, 0x20];
        for line in 0..8u32 {
            for i in 0..6u32 {
                let unit = CHARS[(rng.next_u32() % 6) as usize];
                c.bus.write16(CREDITS_TEXT + 0x40 * line + 2 * i, unit);
            }
            c.bus.write16(CREDITS_TEXT + 0x40 * line + 12, 0);
        }
    }

    // Branches: no scroll widget (only the `cUIState` render), no font, 1..7 lines of the rows
    // the box allows (blank lines, `~` with and without the marker widget, `^` white lines,
    // plain lines, null lines), the marker hidden when no `~` was drawn, the scroll position
    // wrapping both ways (speed -3 / 5), a zero or negative box (no lines), unwinds at every call.
    // The box lent to `GetSize` is an ABI view (its address counts as equal).
    boundary_test!(
        credits_render_boundary,
        0x0018_5f40,
        ssx3_game_base::difftest::fakes::deleted_body,
        credits_render_a,
        160,
        |c, seed, rng| credits_render_fixture(c, seed, rng)
    );

    // -----------------------------------------------------------------------------------------
    // OVScreenProfileSavePDA_RefreshCardInfo and _OnWidgetAction (void: only the RAM and the
    // calls are compared, not `v0`).

    macro_rules! void_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $tweak:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, 0);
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

    /// The wide text `text` at `address`.
    fn put_wide(c: &mut Cpu, address: u32, text: &str) {
        for (i, unit) in text.encode_utf16().chain([0]).enumerate() {
            c.bus.write16(address + 2 * i as u32, unit);
        }
    }

    /// The objects the PDA bodies reach: the card manager's selected slot (small) and its tables,
    /// the player interface's table, the screen's panel chain, the keyboard, the locale object
    /// behind the application word, the wide texts, and a lookup that never answers null.
    fn pda_objects(c: &mut Cpu, seed: u32, text: u32) {
        c.bus.write32(FIND_MODE, MAGIC);
        c.bus.write32(PDA_TEXT_PTR, text);
        c.bus.write32(SSX_APP_WORD, APP_OBJ);
        put(c, MC_OBJ, 0x428, [0, 1, 2][digit(seed, 20, 3)]);
        put(c, MC_OBJ, 0x748, GVT);
        put(c, IFACE_OBJ, 0xc, GVT);
        put(c, SCREEN_OBJ, 0xd0, pool(1));
        put(c, pool(1), 0x10, pool(2));
        put_wide(c, CARD_TEXT_A, "No card");
        put_wide(c, CARD_TEXT_B, "Rider %d");
    }

    fn pda_refresh(c: &mut Cpu, seed: u32) {
        pda(c, seed);
        pda_formats(c);
        pda_objects(c, seed, CARD_TEXT_A);
        put(c, THIS, 0x214, [3, 0, 3, 5][digit(seed, 21, 4)]);
    }

    // Branches: no card (the overlay closes and the list resets), the screen mode switch (mode 3
    // or not), the card text, the device name object, the six slot objects in every predicate
    // combination (first plain slot static, later plain slots flagged, disabled / flagged by the
    // selected slot, the card's slot predicate), the two arrows (visible or not), unwinds at
    // every call. The card text is composed on the old side (`GetCardErrorText` runs
    // `get_card_error_text_value`); the device's text buffer is an ABI view.
    void_test!(
        pda_refresh_card_info_boundary,
        0x0021_1380,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_refresh_card_info_a,
        200,
        |c, seed, _rng| pda_refresh(c, seed)
    );

    fn pda_action(c: &mut Cpu, seed: u32) {
        pda(c, seed);
        pda_objects(c, seed, CARD_TEXT_B);
        put(
            c,
            THIS,
            0x1a4,
            [0, KEYBOARD_OBJ, KEYBOARD_OBJ][digit(seed, 22, 3)],
        );
        put(c, THIS, 0x1a8, [0, 0, 1][digit(seed, 23, 3)]);
        put(c, THIS, 0x1c0, [0, 1, 1, 2, 3, 6][digit(seed, 24, 6)]);
        put(c, THIS, 0x1cc, [0, 1, 3][digit(seed, 25, 3)]);
        put(c, THIS, 0x214, [3, 3, 0][digit(seed, 26, 3)]);
        c.bus.write8(THIS + 0x15, [0, 1][digit(seed, 27, 2)]);
        put(c, widget(7), 0x18, [0, 2, 5][digit(seed, 28, 3)]);
        // The event: every case of the table, the unhandled ones and one outside it.
        c.g[A1][0] = [0, widget(7) as u64, widget(7) as u64][digit(seed, 29, 3)];
        c.g[A2][0] = [5u64, 5, 6, 7, 7, 8, 12, 13, 13, 14, 15, 4][digit(seed, 30, 12)];
        if seed >= 4800 {
            c.bus.write32(UNWIND_AT, seed % 12);
        }
    }

    // Branches: events 5 (no item, busy, wrong mode, the keyboard built once or present,
    // the prompt and name, the push), 6 (busy, closing, states 0..2 tell the manager, others
    // do not), 7 (busy or closing, the device predicates, state 1, the second predicate, the
    // manager action), 13 (a typed name, an empty one with the default text built natively),
    // the unhandled events and one outside the table; unwinds at every call. The default name
    // text is composed from `UStr_ToAscii` on the old side (the dropped private call).
    void_test!(
        pda_on_widget_action_boundary,
        0x0021_1bc8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_profile_save_pda_on_widget_action_a,
        7200,
        |c, seed, _rng| pda_action(c, seed)
    );
}
