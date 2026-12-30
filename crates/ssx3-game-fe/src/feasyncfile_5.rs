//! n15 writer 5: the online front-end states `cFEStateChallengeReceivedPopup`,
//! `cFEStateChatRoom`, `cFEStateOnlineMainMenu` and `cFEStateNetQuickPlayPopup`, the two
//! `UStr_SprintfAsciiFmt` wrappers and `PS2_SONY_CODEC_INTERNAL_InitFrame`.
//!
//! Persistent guest layouts (the state objects, the lobby/buddy managers behind `gp`, the UI
//! widgets) keep their addresses and field offsets and are reached through named offsets; every
//! temporary is a Rust local. Calls into code that is not typed here stay address bridges that
//! prepare exactly the registers the old body prepared (whole 64-bit values where the old body
//! forwarded a register unchanged). Nothing here charges cycles, opens guest stack frames or
//! services kernel objects.
//!
//! `TYPED` lists the installed adapters; the test-only `CANDIDATES` lists the authored adapters
//! the orchestrator has not installed yet.

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

// ---------------------------------------------------------------------------------------------
// Shared helpers.

fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `lw`: the sign-extended word at `base + field`.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// The address `gp + offset` (the game's global base is only read, never kept).
fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw` of the word at `gp + offset`.
fn gword(c: &mut Cpu, offset: i32) -> u64 {
    let address = global(c, offset);
    c.lw(address)
}

/// A pointer register as `addiu` leaves it: the sign-extended 32-bit sum.
fn offset_of(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

/// Call guest code at `target`: a0..a3 are set from `args` (unlisted ones zero), arguments five
/// to eight go to t0..t3. Whole 64-bit register values are passed on unchanged.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + vtable_field`: the adjusted `this` and the target.
fn vslot(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = rd(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Call the virtual method in slot `slot` of `object`'s table (`this = object + delta`).
fn vcall(
    c: &mut Cpu,
    object: u64,
    vtable_field: u32,
    slot: u32,
    args: &[u64],
) -> Result<u64, Unwound> {
    let (receiver, target) = vslot(c, object, vtable_field, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

/// Eight bytes at `address` as `ldl`/`ldr` (an unaligned doubleword) read them.
fn load64(c: &mut Cpu, address: u32) -> u64 {
    let mut value = 0u64;
    for i in 0..8 {
        value |= c.lbu(address.wrapping_add(i)) << (8 * i);
    }
    value
}

/// Eight bytes at `address` as `sdl`/`sdr` (an unaligned doubleword) write them.
fn store64(c: &mut Cpu, address: u32, value: u64) {
    for i in 0..8 {
        c.sb(address.wrapping_add(i), value >> (8 * i));
    }
}

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// Addresses and layouts shared by the four families.

/// `gp` offsets of the two managers every online state talks to.
const GP_BUDDY: i32 = 0x238;
const GP_LOBBY: i32 = -0xc8;
/// `gp` offset of the application object (`+0x78`: the BE library handle).
const GP_APP: i32 = -0x848;

/// The widget (`cUIObject`) layout.
mod widget {
    pub const VTABLE: u32 = 0x08;
    pub const FLAGS: u32 = 0x14;
    pub const ID: u32 = 0x18;
    pub const NAME_HASH: u32 = 0x38;
    pub const SET_FOCUS: u32 = 0x38;
    pub const SET_STATIC: u32 = 0x40;
    pub const SET_VISIBLE: u32 = 0x48;
}

/// The net front-end state base (`NetFEState`) and its UI-state ancestor.
mod state {
    pub const VTABLE: u32 = 0x08;
    pub const KIND: u32 = 0x0c;
    pub const ENGINE: u32 = 0x10;
    pub const SCREEN: u32 = 0x40;
    /// Virtual slots (byte offsets into the table).
    pub const ON_CHILD_EVENT: u32 = 0x88;
    pub const V32: u32 = 0x100;
    pub const V33: u32 = 0x108;
}

const STR_HASH: u32 = 0x0031_7670;
const FIND_OBJECT: u32 = 0x0039_d860;
const SET_TEXT_ID: u32 = 0x003a_1000;
const SET_STRING: u32 = 0x003a_0c50;
const SET_SELECTION: u32 = 0x0039_b960;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const CLOSE_ALL_POPUPS: u32 = 0x0039_f698;
const NETFE_CTOR: u32 = 0x001a_8500;
const NETFE_DTOR: u32 = 0x001a_85d0;
const NETFE_UPDATE: u32 = 0x001a_8770;
const NETFE_ON_WIDGET_ACTION: u32 = 0x001a_8918;
const NETFE_GOTO_NEXT_STATE: u32 = 0x001a_8a40;
const NETFE_HANDLE_NET_EVENT: u32 = 0x001a_8e40;
const NETFE_ON_CHILD_EVENT: u32 = 0x001a_97b8;
const BUDDY_CREATE: u32 = 0x0026_0f80;
const BUDDY_IS_CONNECTED: u32 = 0x0026_1460;
const BUDDY_RECONNECT: u32 = 0x0026_13c8;
const LOBBY_DISCONNECT: u32 = 0x0025_b800;
const BUDDY_SET_PRESENCE: u32 = 0x0026_2768;
const BUDDY_REMOVE_CHALLENGER: u32 = 0x0026_3018;
const BUDDY_GET_CHALLENGER: u32 = 0x0026_3270;
const BXSTRING_CTOR_CSTR: u32 = 0x0031_82d8;
const BXSTRING_ASSIGN: u32 = 0x0031_8448;
const BXSTRING_ASSIGN_CSTR: u32 = 0x0031_84e8;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const MEM_SET: u32 = 0x003e_6448;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const STRCPY: u32 = 0x0041_66f4;

/// The BuddyMan creation/reconnect preamble every challenge/chat state repeats: create the
/// buddy manager when `gp + 0x238` is empty, reconnect it when it is not connected, and drop
/// the lobby connection when there is still no buddy manager. Callers re-read `gp + 0x238`
/// themselves afterwards, as the old bodies did.
fn ensure_buddy(c: &mut Cpu) -> Flow {
    if gword(c, GP_BUDDY) == 0 {
        call(c, BUDDY_CREATE, &[])?;
    }
    let buddy = gword(c, GP_BUDDY);
    if call(c, BUDDY_IS_CONNECTED, &[buddy])? == 0 {
        let buddy = gword(c, GP_BUDDY);
        call(c, BUDDY_RECONNECT, &[buddy])?;
    }
    if gword(c, GP_BUDDY) == 0 {
        let lobby = gword(c, GP_LOBBY);
        call(c, LOBBY_DISCONNECT, &[lobby])?;
    }
    Ok(())
}

/// `widget->setVisible(1)` (or another flag slot of the widget's own table).
fn widget_flag(c: &mut Cpu, widget: u64, slot: u32, value: u64) -> Flow {
    vcall(c, widget, widget::VTABLE, slot, &[value])?;
    Ok(())
}

/// `StrHash(name)` compared whole against the hash stored in the widget (`+0x38`, read before
/// the call).
fn widget_is(c: &mut Cpu, widget: u64, name: u32) -> Result<bool, Unwound> {
    let current = rd(c, widget, widget::NAME_HASH);
    let hash = call(c, STR_HASH, &[name as u64])?;
    Ok(current == hash)
}

/// `UIScreen_FindObject(screen, StrHash(name))`; `screen` is read through `field` of `owner`
/// after the hash call, as the old bodies did.
fn find_in_state(c: &mut Cpu, owner: u64, name: u32) -> Result<u64, Unwound> {
    let hash = call(c, STR_HASH, &[name as u64])?;
    let screen = rd(c, owner, state::SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

// ---------------------------------------------------------------------------------------------
// cFEStateChallengeReceivedPopup.

/// Field offsets of the popup state.
mod challenge {
    pub const OWNER: u32 = 0x20;
    /// The challenger name (a `cBXString`).
    pub const NAME: u32 = 0x6d0;
    pub const WAITING: u32 = 0x6d4;
}

const CHALLENGE_VTABLE: u32 = 0x0046_8d20;
const CHALLENGE_SCREEN: u32 = 0x0046_35d8;
const STR_TEXT_TITLE: u32 = 0x0046_1520;
const STR_TEXT_ACCEPT: u32 = 0x0046_35f8;
const STR_BTN_ACCEPT: u32 = 0x0046_3608;
const STR_TEXT_DECLINE: u32 = 0x0046_3618;
const STR_MENU_CHALLENGE: u32 = 0x0046_30e0;
const STR_TEXT_PLAYER_NAME: u32 = 0x0046_3108;
const STR_TEXT_SELECT_PEAK: u32 = 0x0046_3118;
const STR_PEAK_LABEL: u32 = 0x0046_3140;
const STR_PEAK_COLON: u32 = 0x0046_3150;
const STR_COURSE_LABEL: u32 = 0x0046_3168;
const STR_COURSE_COLON: u32 = 0x0046_3178;
const STR_EVENT_LABEL: u32 = 0x0046_3190;
const STR_EVENT_COLON: u32 = 0x0046_31a0;
const STR_TEXT_RANKED_GAME: u32 = 0x0046_31b8;
const STR_RANKED_RESULT: u32 = 0x0046_3628;
const STR_CPU_RIDERS_RESULT: u32 = 0x0046_3640;
const STR_NONE: u32 = 0x0046_3228;
const STR_POWER_UPS_RESULT: u32 = 0x0046_3658;
const STR_MULTIPLIERS_RESULT: u32 = 0x0046_3670;
const STR_POINT_ICONS_RESULT: u32 = 0x0046_3688;
const STR_EVENT_RESULT: u32 = 0x0046_36a0;
const STR_COURSE_RESULT: u32 = 0x0046_36b0;
const STR_STATIC_SET_CHALLENGE: u32 = 0x0046_3468;
const STR_WAIT_PLAYER: u32 = 0x0046_2750;
const STR_BTN_DECLINE: u32 = 0x0046_37b0;
const STR_POWERUPS_RESULT_LOWER: u32 = 0x0046_3798;
const STR_NO: u32 = 0x0045_fcd8;
const STR_YES: u32 = 0x0045_dcc8;
/// `"True"` (the placeholder text the result labels show) and `" "` (blank).
const STR_TRUE: u32 = 0x004a_1a90;
const STR_BLANK: u32 = 0x004a_1390;
/// The result flags (bit 6 multipliers, bit 7 point icons, bit 8 power-ups) and the CPU rider
/// count of the pending challenge.
const CHALLENGE_FLAGS: u32 = 0x0053_08d0;
const CHALLENGE_STATS: u32 = 0x0053_08b8;
const CHALLENGE_CPU_RIDERS: u32 = 0x0053_5c04;
const CHALLENGE_EVENT_SLOT: u32 = 0x0053_5c08;
const CHALLENGE_RANKED: u32 = 0x0053_4b34;
const GP_CHALLENGE_PENDING: i32 = -0x1f38;
const GP_CHALLENGE_RESET: i32 = 0x1d98;
const FILL_CHALLENGE_TEXT: u32 = 0x001b_0850;
const SHOW_WAITING: u32 = 0x001b_0c08;
const ACCEPT_CHALLENGE: u32 = 0x001b_0e10;
const BE_SET_EVENT_TYPE: u32 = 0x0014_4df0;
const BE_SET_EVENT: u32 = 0x0014_51e8;
const BE_SET_NUM_AI: u32 = 0x0014_4d98;
const BE_GET_EVENT_NAME: u32 = 0x0014_5340;
const BE_GET_TRACK_NAME: u32 = 0x0014_4bf0;
const LOBBY_LOOKUP_USER: u32 = 0x0025_e6d0;
const LOBBY_ACCEPT_CHALLENGE: u32 = 0x0025_fb58;
const LOBBY_CLEAR_CHALLENGE_LOCK: u32 = 0x0025_f740;
const NETFE_CLEAR_PLAYER_STATS: u32 = 0x001a_f930;
const NETFE_SHOW_PLAYER_STATS: u32 = 0x001a_fa60;
const NETFE_SHOW_CONN_QUALITY: u32 = 0x001a_fd88;
const NETFE_SHOW_WAIT_PLAYER: u32 = 0x001a_b108;
const NETFE_SHOW_CHALLENGE_ERROR: u32 = 0x001a_b178;
const NET_GET_GAME_SETUP: u32 = 0x0025_91d0;
const NET_ABORT_GAME_SETUP: u32 = 0x0026_3ba8;
const ONLINE_CHAR_SELECT_CTOR: u32 = 0x001b_0f60;
const CHAR_SELECT_NAME: u32 = 0x0046_1c60;

pub fn challenge_popup_ctor(
    c: &mut Cpu,
    this: u64,
    ui: u64,
    owner: u64,
    name: u64,
) -> Result<u64, Unwound> {
    call(c, NETFE_CTOR, &[this, ui, owner])?;
    wr(c, this, state::VTABLE, CHALLENGE_VTABLE as u64);
    call(
        c,
        BXSTRING_CTOR_CSTR,
        &[offset_of(this, challenge::NAME), name],
    )?;
    wr(c, this, challenge::WAITING, 0);
    wr(c, this, state::KIND, 0x40);
    let reset = global(c, GP_CHALLENGE_RESET);
    c.sw(reset, 0);
    Ok(this)
}

pub fn challenge_popup_init(c: &mut Cpu, this: u64) -> Flow {
    vcall(c, this, state::VTABLE, state::V32, &[])?;
    let engine = rd(c, this, state::ENGINE);
    let name = call(c, STR_HASH, &[CHALLENGE_SCREEN as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, state::SCREEN, screen);
    if screen == 0 {
        return Ok(());
    }
    call(c, START_SCREEN, &[screen, 0, 0])?;
    ensure_buddy(c)?;
    let buddy = gword(c, GP_BUDDY);
    let challenger = rd(c, this, challenge::NAME);
    let user = call(c, BUDDY_GET_CHALLENGER, &[buddy, challenger])?;
    let lobby = gword(c, GP_LOBBY);
    call(
        c,
        BXSTRING_ASSIGN,
        &[offset_of(lobby, 0x98), offset_of(this, challenge::NAME)],
    )?;
    // The 20-byte record behind the user is copied into the lobby manager whether or not the
    // user exists (a missing user reads low memory, as the old body did).
    let lobby = gword(c, GP_LOBBY);
    let first = load64(c, at(user, 0x28));
    let second = load64(c, at(user, 0x30));
    let third = rd(c, user, 0x38);
    store64(c, at(lobby, 0xcc), first);
    store64(c, at(lobby, 0xd4), second);
    wr(c, lobby, 0xdc, third);
    if user == 0 {
        return Ok(());
    }
    let lobby = gword(c, GP_LOBBY);
    let text = rd(c, user, 4);
    call(c, BXSTRING_ASSIGN_CSTR, &[offset_of(lobby, 0x8c), text])?;
    call(c, MEM_SET, &[CHALLENGE_STATS as u64, 0, 0x20])?;
    let ranked = rd(c, user, 0x18) as u32;
    let mut flags = c.lw(CHALLENGE_FLAGS) as u32;
    flags = (flags & !0x40) | ((ranked & 1) << 6);
    c.sw(CHALLENGE_FLAGS, flags as u64);
    let icons = rd(c, user, 0x24) as u32;
    flags = (flags & !0x80) | ((icons & 1) << 7);
    c.sw(CHALLENGE_FLAGS, flags as u64);
    let powerups = rd(c, user, 0x1c) as u32;
    flags = (flags & !0x100) | ((powerups & 1) << 8);
    c.sw(CHALLENGE_FLAGS, flags as u64);
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let race = call(c, BE_GET_INTERFACE, &[library, 0])?;
    let slot = rd(c, user, 8);
    c.sw(CHALLENGE_EVENT_SLOT, slot);
    let pending = global(c, GP_CHALLENGE_PENDING);
    c.sw(pending, 1);
    let event_type = rd(c, user, 0xc);
    call(c, BE_SET_EVENT_TYPE, &[race, event_type])?;
    let event = rd(c, user, 0x10);
    call(c, BE_SET_EVENT, &[race, event])?;
    let riders = rd(c, user, 0x20);
    call(c, BE_SET_NUM_AI, &[race, riders])?;
    vcall(c, race, 0x0c, 8, &[])?;
    let app = gword(c, GP_APP);
    let handle = rd(c, app, 0x78);
    let stats = call(c, BE_GET_INTERFACE, &[handle, 7])?;
    let ranked = rd(c, user, 0x14);
    c.sw(CHALLENGE_RANKED, ranked);
    vcall(c, stats, 0x0c, 8, &[])?;
    let screen = rd(c, this, state::SCREEN);
    call(c, FILL_CHALLENGE_TEXT, &[this, race, screen])?;
    let lobby = gword(c, GP_LOBBY);
    let name = rd(c, lobby, 0x98);
    call(c, LOBBY_LOOKUP_USER, &[lobby, name])?;
    let screen = rd(c, this, state::SCREEN);
    call(c, NETFE_CLEAR_PLAYER_STATS, &[screen])?;
    Ok(())
}

pub fn challenge_popup_v32(c: &mut Cpu, this: u64) -> Flow {
    ensure_buddy(c)?;
    let name = rd(c, this, challenge::NAME);
    let buddy = gword(c, GP_BUDDY);
    call(c, BUDDY_SET_PRESENCE, &[buddy, 1, 8, name, 0, 0])?;
    Ok(())
}

pub fn challenge_popup_update(c: &mut Cpu, this: u64) -> Flow {
    call(c, NETFE_UPDATE, &[this])?;
    Ok(())
}

pub fn challenge_popup_on_widget_created(c: &mut Cpu, _this: u64, widget: u64) -> Flow {
    if widget_is(c, widget, STR_TEXT_TITLE)? {
        return widget_flag(c, widget, widget::SET_VISIBLE, 1);
    }
    if widget_is(c, widget, STR_TEXT_ACCEPT)? {
        let text = call(c, STR_HASH, &[STR_BTN_ACCEPT as u64])?;
        call(c, SET_TEXT_ID, &[widget, text])?;
        wr(c, widget, widget::ID, 0xb);
        return widget_flag(c, widget, widget::SET_VISIBLE, 1);
    }
    if widget_is(c, widget, STR_TEXT_DECLINE)? {
        wr(c, widget, widget::ID, 0xc);
        return widget_flag(c, widget, widget::SET_VISIBLE, 1);
    }
    if widget_is(c, widget, STR_TEXT_PLAYER_NAME)? {
        let lobby = gword(c, GP_LOBBY);
        let name = rd(c, lobby, 0x98);
        call(c, SET_STRING, &[widget, name])?;
        return widget_flag(c, widget, widget::SET_VISIBLE, 1);
    }
    if widget_is(c, widget, STR_TEXT_SELECT_PEAK)? {
        wr(c, widget, widget::ID, 7);
        return widget_flag(c, widget, widget::SET_VISIBLE, 1);
    }
    for (label, text) in [
        (STR_PEAK_LABEL, STR_PEAK_COLON),
        (STR_COURSE_LABEL, STR_COURSE_COLON),
        (STR_EVENT_LABEL, STR_EVENT_COLON),
    ] {
        if widget_is(c, widget, label)? {
            let text = call(c, STR_HASH, &[text as u64])?;
            call(c, SET_TEXT_ID, &[widget, text])?;
            return widget_flag(c, widget, widget::SET_VISIBLE, 1);
        }
    }
    if widget_is(c, widget, STR_TEXT_RANKED_GAME)? {
        return widget_flag(c, widget, widget::SET_VISIBLE, 1);
    }
    if widget_is(c, widget, STR_RANKED_RESULT)? {
        call(c, SET_STRING, &[widget, STR_TRUE as u64])?;
        return widget_flag(c, widget, widget::SET_VISIBLE, 1);
    }
    if widget_is(c, widget, STR_CPU_RIDERS_RESULT)? {
        let library = call(c, BE_GET_INSTANCE, &[])?;
        call(c, BE_GET_INTERFACE, &[library, 0])?;
        let riders = c.lw(CHALLENGE_CPU_RIDERS);
        if riders == 0 {
            let none = call(c, STR_HASH, &[STR_NONE as u64])?;
            call(c, SET_TEXT_ID, &[widget, none])?;
        } else {
            let text = (riders as u32 as i32).to_string();
            crate::text_support::set_string_bytes(c, widget, text.as_bytes())?;
        }
        return Ok(());
    }
    if widget_is(c, widget, STR_POWER_UPS_RESULT)? {
        let flags = c.lw(CHALLENGE_FLAGS) as u32;
        let answer = if (flags >> 8) & 1 != 0 {
            STR_NO
        } else {
            STR_YES
        };
        let text = call(c, STR_HASH, &[answer as u64])?;
        call(c, SET_TEXT_ID, &[widget, text])?;
        call(c, SET_STRING, &[widget, STR_TRUE as u64])?;
        return Ok(());
    }
    for (name, bit) in [(STR_MULTIPLIERS_RESULT, 6), (STR_POINT_ICONS_RESULT, 7)] {
        if widget_is(c, widget, name)? {
            let flags = c.lw(CHALLENGE_FLAGS) as u32;
            let answer = if (flags >> bit) & 1 != 0 {
                STR_NO
            } else {
                STR_YES
            };
            let text = call(c, STR_HASH, &[answer as u64])?;
            call(c, SET_TEXT_ID, &[widget, text])?;
            return Ok(());
        }
    }
    for name in [
        STR_EVENT_RESULT,
        STR_COURSE_RESULT,
        STR_RANKED_RESULT,
        STR_CPU_RIDERS_RESULT,
    ] {
        if widget_is(c, widget, name)? {
            return widget_flag(c, widget, widget::SET_VISIBLE, 1);
        }
    }
    if widget_is(c, widget, STR_MENU_CHALLENGE)? {
        let flags = rd(c, widget, widget::FLAGS) as u32;
        wr(c, widget, widget::FLAGS, (flags | 0x80) as u64);
    }
    Ok(())
}

pub fn challenge_popup_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    if action == 5 {
        let id = rd(c, widget, widget::ID);
        if id == 0xb {
            if rd(c, this, challenge::WAITING) != 0 {
                return Ok(());
            }
            call(c, SHOW_WAITING, &[this])?;
            let lobby = gword(c, GP_LOBBY);
            let name = rd(c, lobby, 0x98);
            let challenge = c.lb(at(this, 0x14));
            call(c, LOBBY_ACCEPT_CHALLENGE, &[lobby, name, challenge])?;
        } else if id == 0xc {
            call(c, ACCEPT_CHALLENGE, &[this])?;
        }
        return Ok(());
    }
    if action == 7 {
        return Ok(());
    }
    call(c, NETFE_ON_WIDGET_ACTION, &[this, widget, action])?;
    Ok(())
}

pub fn challenge_popup_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    if rd(c, child, widget::ID) == 0x835 {
        // The slot's own arguments: the child, the event and (delay-slot `a3 = a0`) `this`.
        vcall(c, this, state::VTABLE, state::V33, &[child, event, this])?;
    } else {
        call(c, NETFE_ON_CHILD_EVENT, &[this, child, event])?;
    }
    Ok(())
}

pub fn challenge_popup_v33(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    if event == 0xf || event == 0x14 {
        let engine = rd(c, this, state::ENGINE);
        call(c, CLOSE_ALL_POPUPS, &[offset_of(engine, 0x18)])?;
    } else {
        call(c, NETFE_ON_CHILD_EVENT, &[this, child, event])?;
    }
    Ok(())
}

pub fn challenge_popup_transition_in(c: &mut Cpu, this: u64, active: u64) -> Result<u64, Unwound> {
    vcall(c, this, state::VTABLE, state::V32, &[])?;
    if active != 0 {
        let library = call(c, BE_GET_INSTANCE, &[])?;
        let race = call(c, BE_GET_INTERFACE, &[library, 0])?;
        let screen = rd(c, this, state::SCREEN);
        call(c, FILL_CHALLENGE_TEXT, &[this, race, screen])?;
    }
    Ok(1)
}

pub fn challenge_popup_on_widget_notify(key: u64) -> u32 {
    if (8..10).contains(&key) { 0x100 } else { 0x101 }
}

pub fn challenge_popup_v31(c: &mut Cpu, this: u64, event: u64, param: u64) -> Result<u64, Unwound> {
    match event as u32 {
        0xe3 => {
            let screen = rd(c, this, state::SCREEN);
            call(c, NETFE_SHOW_PLAYER_STATS, &[screen, param])?;
        }
        0xe5 => {
            let screen = rd(c, this, state::SCREEN);
            call(c, NETFE_SHOW_CONN_QUALITY, &[screen, param])?;
        }
        0xef => {
            ensure_buddy(c)?;
            let name = rd(c, this, challenge::NAME);
            let buddy = gword(c, GP_BUDDY);
            call(c, BUDDY_REMOVE_CHALLENGER, &[buddy, name])?;
        }
        0x110 => {
            call(c, NETFE_SHOW_WAIT_PLAYER, &[this])?;
        }
        0xed | 0xee | 0xf0 | 0xf1 | 0x10c | 0x112 | 0x113 => {
            call(c, SHOW_WAITING, &[this])?;
            call(c, NETFE_SHOW_CHALLENGE_ERROR, &[this, event])?;
        }
        0xf3 => {
            let block = call(
                c,
                MEM_ALLOC_NAMED,
                &[0x6e4, CHAR_SELECT_NAME as u64, 0x100, 0],
            )?;
            let engine = rd(c, this, state::ENGINE);
            let next = call(c, ONLINE_CHAR_SELECT_CTOR, &[block, engine])?;
            call(c, NETFE_GOTO_NEXT_STATE, &[this, next])?;
        }
        _ => return call(c, NETFE_HANDLE_NET_EVENT, &[this, event, param]),
    }
    Ok(0)
}

/// The challenge text blocks of `FillChallengeText`: label, how the value is produced.
enum Fill {
    /// `GetEventName(iface)` / `GetTrackName(iface)`.
    Name(u32),
    /// Yes/No from the ranked flag the interface 7 query leaves behind.
    Ranked,
    /// Yes/No from bit `n` of the result flags.
    Flag(u32),
    /// The CPU rider count.
    Riders,
}

pub fn challenge_popup_fill_text(c: &mut Cpu, _this: u64, race: u64, screen: u64) -> Flow {
    if screen == 0 {
        return Ok(());
    }
    for (label, fill) in [
        (STR_EVENT_RESULT, Fill::Name(BE_GET_EVENT_NAME)),
        (STR_COURSE_RESULT, Fill::Name(BE_GET_TRACK_NAME)),
        (STR_RANKED_RESULT, Fill::Ranked),
        (STR_POWERUPS_RESULT_LOWER, Fill::Flag(8)),
        (STR_MULTIPLIERS_RESULT, Fill::Flag(6)),
        (STR_POINT_ICONS_RESULT, Fill::Flag(7)),
        (STR_CPU_RIDERS_RESULT, Fill::Riders),
    ] {
        let hash = call(c, STR_HASH, &[label as u64])?;
        let object = call(c, FIND_OBJECT, &[screen, hash])?;
        if object == 0 {
            continue;
        }
        if race == 0 {
            call(c, SET_STRING, &[object, STR_BLANK as u64])?;
            continue;
        }
        match fill {
            Fill::Name(getter) => {
                let name = call(c, getter, &[race])?;
                call(c, SET_STRING, &[object, name])?;
            }
            Fill::Ranked => {
                let app = gword(c, GP_APP);
                let handle = rd(c, app, 0x78);
                call(c, BE_GET_INTERFACE, &[handle, 7])?;
                let ranked = c.lw(CHALLENGE_RANKED);
                let answer = if ranked == 0 { STR_NO } else { STR_YES };
                let text = call(c, STR_HASH, &[answer as u64])?;
                call(c, SET_TEXT_ID, &[object, text])?;
            }
            Fill::Flag(bit) => {
                let flags = c.lw(CHALLENGE_FLAGS) as u32;
                let answer = if (flags >> bit) & 1 != 0 {
                    STR_NO
                } else {
                    STR_YES
                };
                let text = call(c, STR_HASH, &[answer as u64])?;
                call(c, SET_TEXT_ID, &[object, text])?;
            }
            Fill::Riders => {
                let library = call(c, BE_GET_INSTANCE, &[])?;
                call(c, BE_GET_INTERFACE, &[library, 0])?;
                let riders = c.lw(CHALLENGE_CPU_RIDERS);
                if (riders as i64) > 0 {
                    let text = (riders as u32 as i32).to_string();
                    crate::text_support::set_string_bytes(c, object, text.as_bytes())?;
                } else {
                    let none = call(c, STR_HASH, &[STR_NONE as u64])?;
                    call(c, SET_TEXT_ID, &[object, none])?;
                }
            }
        }
    }
    Ok(())
}

pub fn challenge_popup_show_waiting(c: &mut Cpu, this: u64) -> Flow {
    wr(c, this, challenge::WAITING, 1);
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    let decline = find_in_state(c, this, STR_TEXT_DECLINE)?;
    if decline != 0 {
        widget_flag(c, decline, widget::SET_FOCUS, 1)?;
    }
    let menu = find_in_state(c, this, STR_MENU_CHALLENGE)?;
    if menu != 0 {
        call(c, SET_SELECTION, &[menu, 1])?;
    }
    let notice = find_in_state(c, this, STR_STATIC_SET_CHALLENGE)?;
    if notice != 0 {
        widget_flag(c, notice, widget::SET_VISIBLE, 1)?;
        let text = call(c, STR_HASH, &[STR_WAIT_PLAYER as u64])?;
        call(c, SET_TEXT_ID, &[notice, text])?;
    }
    let accept = find_in_state(c, this, STR_TEXT_ACCEPT)?;
    if accept != 0 {
        widget_flag(c, accept, widget::SET_STATIC, 1)?;
    }
    Ok(())
}

pub fn challenge_popup_show_accept_decline(c: &mut Cpu, this: u64) -> Flow {
    wr(c, this, challenge::WAITING, 0);
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    let accept = find_in_state(c, this, STR_TEXT_ACCEPT)?;
    if accept != 0 {
        widget_flag(c, accept, widget::SET_STATIC, 0)?;
    }
    let notice = find_in_state(c, this, STR_STATIC_SET_CHALLENGE)?;
    if notice != 0 {
        widget_flag(c, notice, widget::SET_VISIBLE, 0)?;
    }
    let decline = find_in_state(c, this, STR_TEXT_DECLINE)?;
    if decline != 0 {
        let text = call(c, STR_HASH, &[STR_BTN_DECLINE as u64])?;
        call(c, SET_TEXT_ID, &[decline, text])?;
    }
    Ok(())
}

pub fn challenge_popup_accept(c: &mut Cpu, this: u64) -> Flow {
    call(c, SHOW_WAITING, &[this])?;
    let waiting = rd(c, this, challenge::WAITING);
    let lobby = gword(c, GP_LOBBY);
    if waiting != 0 {
        call(c, LOBBY_CLEAR_CHALLENGE_LOCK, &[lobby, 0])?;
        ensure_buddy(c)?;
        remove_challenger(c)?;
        let setup = call(c, NET_GET_GAME_SETUP, &[])?;
        call(c, NET_ABORT_GAME_SETUP, &[setup, 2])?;
    } else {
        ensure_buddy(c)?;
        remove_challenger(c)?;
    }
    let owner = rd(c, this, challenge::OWNER);
    vcall(
        c,
        owner,
        widget::VTABLE,
        state::ON_CHILD_EVENT,
        &[this, 0x14, owner],
    )?;
    Ok(())
}

/// `BuddyMan_RemoveChallenger(buddy, lobby->name)`, both read after the preamble.
fn remove_challenger(c: &mut Cpu) -> Flow {
    let buddy = gword(c, GP_BUDDY);
    let lobby = gword(c, GP_LOBBY);
    let name = rd(c, lobby, 0x98);
    call(c, BUDDY_REMOVE_CHALLENGER, &[buddy, name])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// cFEStateChatRoom.

/// Field offsets of the chat-room state.
mod chat {
    /// The keyboard popup (`+0x18` mode, `+0x74` text, `+0x438`/`+0x43c` flags).
    pub const KEYBOARD: u32 = 0x69c;
    /// The six connection-quality icons (`quality1`..`quality6`).
    pub const QUALITY: u32 = 0x6d0;
    pub const CHAT_WINDOW: u32 = 0x6e8;
    /// The scroll arrows / slider outlines of the player list and of the chat window.
    pub const LIST_ARROWS: u32 = 0x6ec;
    pub const SCROLL: u32 = 0x6f0;
    pub const SLIDER: u32 = 0x6f4;
    pub const FIELD_6F8: u32 = 0x6f8;
    /// `PlayerListMenu` and `MenuChat`.
    pub const PLAYER_MENU: u32 = 0x6fc;
    pub const CHAT_MENU: u32 = 0x700;
    pub const PLAYER_OFFSET: u32 = 0x704;
    pub const CHAT_OFFSET: u32 = 0x708;
    pub const NAME: u32 = 0x70c;
    pub const NAME_BYTES: u32 = 0x20;
    pub const COLOUR: u32 = 0x72c;
}

const CHAT_VTABLE: u32 = 0x0046_ae58;
const CHAT_SCREEN: u32 = 0x0046_3a08;
const STR_PLAYER_MENU: u32 = 0x0046_3a38;
const STR_CHAT_UP: u32 = 0x0046_19c8;
const STR_CHAT_DOWN: u32 = 0x0046_19d8;
const STR_SLIDER_OUTLINE_2: u32 = 0x0046_19e8;
const STR_DOWN_ARROW: u32 = 0x0046_3a18;
const STR_SLIDER_OUTLINE_1: u32 = 0x0046_3a28;
const STR_HLU2: u32 = 0x004a_1b48;
const STR_HLD2: u32 = 0x004a_1b50;
const STR_UP_ARROW: u32 = 0x004a_1b58;
const STR_SLIDER_1: u32 = 0x004a_1b68;
const STR_SLIDER_2: u32 = 0x004a_1b70;
const STR_ROOM_NAME: u32 = 0x0046_3c08;
const STR_CHAT_TITLE: u32 = 0x0046_3c18;
const STR_MESSAGE_HISTORY: u32 = 0x0046_3c30;
const STR_AVAILABLE_TITLE: u32 = 0x0046_3c48;
const STR_AVAILABLE_PLAYERS: u32 = 0x0046_3c68;
const STR_MENU_CHAT: u32 = 0x0046_3c80;
const STR_TXT_SELECT: u32 = 0x0046_3ad8;
const STR_BTN_SELECT: u32 = 0x0046_3c90;
const STR_TXT_OPTIONS: u32 = 0x0046_3ca0;
const STR_BTN_OPTIONS: u32 = 0x0046_3cb0;
const STR_TXT_PREVIOUS: u32 = 0x0046_3cc0;
const STR_BTN_PREVIOUS: u32 = 0x0046_3cd0;
const STR_TXT_BUDDIES: u32 = 0x0046_3ce0;
const STR_BTN_BUDDIES: u32 = 0x0046_3cf0;
const STR_SCROLL_CHAT: u32 = 0x0046_3d00;
const STR_EMPTY: u32 = 0x004a_1408;
const STR_HELP_TITLE: u32 = 0x0046_3b70;
const STR_HELP_BODY: u32 = 0x0046_3b88;
const STR_HELP_CHALLENGE: u32 = 0x0046_3ba8;
const STR_HELP_OPTIONS: u32 = 0x0046_3bc0;
const STR_HELP_TYPE: u32 = 0x0046_3bd8;
const STR_HELP_MESSENGER: u32 = 0x0046_1458;
const STR_HELP_PREVIOUS: u32 = 0x0046_14e8;
const STR_HELP_SCROLL: u32 = 0x0046_3bf0;
const STR_CHAT_POPUP: u32 = 0x0046_3db8;
const LOBBY_NAME: u32 = 0x0046_1b30;
const CHAT_REFRESH_PLAYER_LIST: u32 = 0x001b_2378;
const CHAT_SELECT_PLAYER_BY_NAME: u32 = 0x001b_3978;
const CHAT_UPDATE_PLAYER_QUALITY: u32 = 0x001b_3bf0;
const CHAT_ON_BUDDY_ACTION: u32 = 0x001b_35b0;
const CHAT_ON_GO_TO_CHAR_SELECT: u32 = 0x001b_3760;
const CHAT_ON_GO_TO_CHAR_SELECT_2: u32 = 0x001b_37d8;
const LOBBY_MENU_CTOR: u32 = 0x001b_cb58;
const SET_NAV_BUTTONS: u32 = 0x003a_1310;
const SET_PARTS_VISIBLE: u32 = 0x0039_de68;
const RESET_SCROLL: u32 = 0x0039_b760;
const STRLEN: u32 = 0x0041_6810;
const STRCMP: u32 = 0x0041_65a8;
const HELP_SET_NUM_BUTTONS: u32 = 0x001d_a528;
const HELP_SET_BODY_TEXT: u32 = 0x001d_a530;
const HELP_SET_BUTTON: u32 = 0x001d_a510;
const NETFE_ON_ACTIVATE: u32 = 0x001a_87d0;
const NETFE_GET_SELECTED_USER: u32 = 0x001a_98b0;
const NETFE_OPEN_KEYBOARD_TEXT_ID: u32 = 0x001a_9150;
const KEYBOARD_SET_FUNCTION_KEYS: u32 = 0x001c_e468;
const KEYBOARD_SET_KEY_ENABLED: u32 = 0x001c_e3c8;
const BUDDY_SEND_MESSAGE: u32 = 0x0026_2690;
const LOBBY_SEND_CHAT: u32 = 0x0025_aae0;
const LOBBY_GET_ROOM_USER_COUNT: u32 = 0x0025_f1b0;
const LOBBY_GET_ROOM_USER_NAME: u32 = 0x0025_f1e0;
const LOBBY_GET_KICK_REASON: u32 = 0x0025_da90;
const CLOSE_UNPINNED_POPUPS: u32 = 0x0039_f600;
const GP_TICK_COUNTER: i32 = 0x2a74;

/// Copies the C string at `name` into the chat room's name field, cut to it: the name can come
/// from the server, and the colour follows the field.
fn chat_room_set_name(c: &mut Cpu, this: u64, name: u64) {
    let field = at(this, chat::NAME);
    for i in 0..chat::NAME_BYTES - 1 {
        let byte = c.lbu(at(name, i));
        c.sb(field + i, byte);
        if byte == 0 {
            return;
        }
    }
    c.sb(field + chat::NAME_BYTES - 1, 0);
}

pub fn chat_room_ctor(c: &mut Cpu, this: u64, ui: u64) -> Result<u64, Unwound> {
    call(c, NETFE_CTOR, &[this, ui, 0])?;
    wr(c, this, state::KIND, 0x3d);
    wr(c, this, state::VTABLE, CHAT_VTABLE as u64);
    wr(c, this, chat::FIELD_6F8, 0);
    for slot in 0..2 {
        wr(c, this, chat::PLAYER_MENU + 4 * slot, 0);
        wr(c, this, chat::PLAYER_OFFSET + 4 * slot, 0);
    }
    wr(c, this, chat::LIST_ARROWS, 0);
    // The default colour (1, 1, 1, 1), written straight into the state.
    for channel in 0..4 {
        wr(c, this, chat::COLOUR + 4 * channel, 0x3f80_0000);
    }
    wr(c, this, chat::SCROLL, 0);
    wr(c, this, chat::SLIDER, 0);
    let lobby = gword(c, GP_LOBBY);
    let name = rd(c, lobby, 0x80);
    chat_room_set_name(c, this, name);
    Ok(this)
}

pub fn chat_room_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, state::VTABLE, CHAT_VTABLE as u64);
    call(c, NETFE_DTOR, &[this, flags])?;
    Ok(())
}

pub fn chat_room_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, state::ENGINE);
    let name = call(c, STR_HASH, &[CHAT_SCREEN as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, state::SCREEN, screen);
    if screen == 0 {
        return Ok(());
    }
    call(c, START_SCREEN, &[screen, 0, 0])?;
    call(c, CHAT_REFRESH_PLAYER_LIST, &[this, 1])?;
    let lobby = gword(c, GP_LOBBY);
    let name = rd(c, lobby, 0x80);
    call(c, CHAT_SELECT_PLAYER_BY_NAME, &[this, name])?;
    let scroll = rd(c, this, chat::SCROLL);
    let flags = rd(c, scroll, 0x74) as u32;
    wr(c, scroll, 0x74, (flags | 1) as u64);
    let scroll = rd(c, this, chat::SCROLL);
    call(c, SET_NAV_BUTTONS, &[scroll, 1])?;
    // The scroll widget's colour (`+0xa8`) is the state's, its slider the state's slider.
    let scroll = rd(c, this, chat::SCROLL);
    let first = load64(c, at(this, chat::COLOUR));
    let second = load64(c, at(this, chat::COLOUR + 8));
    store64(c, at(scroll, 0xa8), first);
    store64(c, at(scroll, 0xb0), second);
    let scroll = rd(c, this, chat::SCROLL);
    let slider = rd(c, this, chat::SLIDER);
    wr(c, scroll, 0xb8, slider);
    let up = find_in_state(c, this, STR_CHAT_UP)?;
    let down = find_in_state(c, this, STR_CHAT_DOWN)?;
    let outline = find_in_state(c, this, STR_SLIDER_OUTLINE_2)?;
    let list = rd(c, this, chat::SLIDER);
    wr(c, list, 0x7c, up);
    let list = rd(c, this, chat::SLIDER);
    wr(c, list, 0x80, down);
    let list = rd(c, this, chat::SLIDER);
    let length = call(c, STRLEN, &[STR_HLU2 as u64])?;
    if length < 0x19 {
        call(c, STRCPY, &[offset_of(list, 0x8c), STR_HLU2 as u64])?;
    } else {
        c.sb(at(list, 0x8c), 0);
    }
    let list = rd(c, this, chat::SLIDER);
    let length = call(c, STRLEN, &[STR_HLD2 as u64])?;
    if length < 0x19 {
        call(c, STRCPY, &[offset_of(list, 0xa5), STR_HLD2 as u64])?;
    } else {
        c.sb(at(list, 0xa5), 0);
    }
    let list = rd(c, this, chat::SLIDER);
    wr(c, list, 0x84, outline);
    let list = rd(c, this, chat::SLIDER);
    wr(c, list, 0x88, 2);
    let up = find_in_state(c, this, STR_UP_ARROW)?;
    let down = find_in_state(c, this, STR_DOWN_ARROW)?;
    let outline = find_in_state(c, this, STR_SLIDER_OUTLINE_1)?;
    let arrows = rd(c, this, chat::LIST_ARROWS);
    wr(c, arrows, 0x7c, up);
    let arrows = rd(c, this, chat::LIST_ARROWS);
    wr(c, arrows, 0x80, down);
    let arrows = rd(c, this, chat::LIST_ARROWS);
    wr(c, arrows, 0x84, outline);
    let arrows = rd(c, this, chat::LIST_ARROWS);
    wr(c, arrows, 0x88, 2);
    Ok(())
}

pub fn chat_room_v32(c: &mut Cpu, _this: u64) -> Flow {
    ensure_buddy(c)?;
    let buddy = gword(c, GP_BUDDY);
    let lobby = gword(c, GP_LOBBY);
    let kick = call(c, LOBBY_GET_KICK_REASON, &[lobby])?;
    call(c, BUDDY_SET_PRESENCE, &[buddy, 1, 3, kick, 0, 0])?;
    Ok(())
}

pub fn chat_room_update(c: &mut Cpu, this: u64) -> Flow {
    let counter = gword(c, GP_TICK_COUNTER);
    let ticks = rd(c, counter, 0x18) as i32;
    let period = ssx3_game_base::tick::ticks_from_frames60(c, 10000) as i32;
    if ticks.wrapping_rem(period) == 0 {
        call(c, CHAT_UPDATE_PLAYER_QUALITY, &[this])?;
    }
    call(c, NETFE_UPDATE, &[this])?;
    Ok(())
}

pub fn chat_room_v25(c: &mut Cpu, _this: u64, help: u64) -> Flow {
    configure_help(
        c,
        help,
        STR_HELP_TITLE,
        STR_HELP_BODY,
        &[
            (STR_HELP_CHALLENGE, 3),
            (STR_HELP_OPTIONS, 0),
            (STR_HELP_TYPE, 6),
            (STR_HELP_MESSENGER, 2),
            (STR_HELP_PREVIOUS, 1),
            (STR_HELP_SCROLL, 8),
        ],
    )
}

/// The help popup every net state fills in `v25`: the button count, the title hash stored at
/// `+0x54`, the body text and one `(text hash, kind)` per button.
fn configure_help(c: &mut Cpu, help: u64, title: u32, body: u32, buttons: &[(u32, u64)]) -> Flow {
    call(c, HELP_SET_NUM_BUTTONS, &[help, buttons.len() as u64])?;
    let hash = call(c, STR_HASH, &[title as u64])?;
    wr(c, help, 0x54, hash);
    let hash = call(c, STR_HASH, &[body as u64])?;
    call(c, HELP_SET_BODY_TEXT, &[help, 0, hash])?;
    for (index, &(name, kind)) in buttons.iter().enumerate() {
        let hash = call(c, STR_HASH, &[name as u64])?;
        call(c, HELP_SET_BUTTON, &[help, index as u64, hash, kind])?;
    }
    Ok(())
}

pub fn chat_room_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let id = rd(c, widget, widget::NAME_HASH);
    chat_room_bind_widget(c, this, widget, id)?;
    // Whatever matched, the six quality icons are looked up by their formatted names.
    for index in 0..6u32 {
        let name = format!("quality{}", index + 1);
        let hash = sx(crate::ui_boundaries::str_hash_bytes(name.as_bytes()));
        if id == hash {
            wr(c, this, chat::QUALITY + 4 * index, widget);
            break;
        }
    }
    Ok(())
}

/// The name chain of `OnWidgetCreated` before the icon loop.
fn chat_room_bind_widget(c: &mut Cpu, this: u64, widget: u64, id: u64) -> Flow {
    if name_is(c, id, STR_ROOM_NAME)? {
        wr(c, this, chat::CHAT_WINDOW, widget);
        return widget_flag(c, widget, widget::SET_VISIBLE, 1);
    }
    if name_is(c, id, STR_CHAT_TITLE)? {
        let text = call(c, STR_HASH, &[STR_MESSAGE_HISTORY as u64])?;
        call(c, SET_TEXT_ID, &[widget, text])?;
        return widget_flag(c, widget, widget::SET_VISIBLE, 1);
    }
    if name_is(c, id, STR_TEXT_PLAYER_NAME)? {
        widget_flag(c, widget, widget::SET_VISIBLE, 1)?;
        call(c, SET_STRING, &[widget, STR_EMPTY as u64])?;
        return Ok(());
    }
    if name_is(c, id, STR_AVAILABLE_TITLE)? {
        widget_flag(c, widget, widget::SET_VISIBLE, 1)?;
        let text = call(c, STR_HASH, &[STR_AVAILABLE_PLAYERS as u64])?;
        call(c, SET_TEXT_ID, &[widget, text])?;
        return Ok(());
    }
    if name_is(c, id, STR_PLAYER_MENU)? {
        let flags = rd(c, widget, widget::FLAGS) as u32;
        wr(c, widget, widget::FLAGS, (flags | 0x80) as u64);
        widget_flag(c, widget, widget::SET_FOCUS, 1)?;
        let lobby = gword(c, GP_LOBBY);
        let count = call(c, LOBBY_GET_ROOM_USER_COUNT, &[lobby])?;
        let visible = if (count as i64) > 0 { count & 0xff } else { 6 };
        call(c, RESET_SCROLL, &[widget, visible])?;
        wr(c, this, chat::PLAYER_MENU, widget);
        return Ok(());
    }
    if name_is(c, id, STR_MENU_CHAT)? {
        widget_flag(c, widget, widget::SET_FOCUS, 1)?;
        wr(c, this, chat::CHAT_MENU, widget);
        return Ok(());
    }
    for (label, text) in [
        (STR_TXT_SELECT, STR_BTN_SELECT),
        (STR_TXT_OPTIONS, STR_BTN_OPTIONS),
        (STR_TXT_PREVIOUS, STR_BTN_PREVIOUS),
        (STR_TXT_BUDDIES, STR_BTN_BUDDIES),
    ] {
        if name_is(c, id, label)? {
            let text = call(c, STR_HASH, &[text as u64])?;
            call(c, SET_TEXT_ID, &[widget, text])?;
            return Ok(());
        }
    }
    if name_is(c, id, STR_SLIDER_1)? {
        wr(c, this, chat::LIST_ARROWS, widget);
        let flags = rd(c, widget, widget::FLAGS) as u32;
        wr(c, widget, widget::FLAGS, (flags | 1) as u64);
        return Ok(());
    }
    if name_is(c, id, STR_SCROLL_CHAT)? {
        wr(c, this, chat::SCROLL, widget);
        return Ok(());
    }
    if name_is(c, id, STR_SLIDER_2)? {
        wr(c, this, chat::SLIDER, widget);
        let flags = rd(c, widget, widget::FLAGS) as u32;
        wr(c, widget, widget::FLAGS, (flags | 1) as u64);
    }
    Ok(())
}

/// `id == StrHash(name)` for a hash the caller already read (the whole registers compared).
fn name_is(c: &mut Cpu, id: u64, name: u32) -> Result<bool, Unwound> {
    let hash = call(c, STR_HASH, &[name as u64])?;
    Ok(id == hash)
}

const CHAT_HIGHLIGHT_PLAYER: u32 = 0x001b_3d20;
const CHAT_ON_KEYBOARD_DONE: u32 = 0x001b_33d8;
const NETFE_SET_SELECTED_USER: u32 = 0x001a_9890;
const NETFE_SHOW_BUDDY_ACTION_POPUP: u32 = 0x001a_b370;
const LOBBY_IS_USER_FLAGGED: u32 = 0x0025_f248;
const LOBBY_MOVE_TO_ROOM_INDEX: u32 = 0x0025_d800;
const STR_CHAT_OPTIONS_POPUP: u32 = 0x0046_3d20;

pub fn chat_room_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    match action as u32 {
        1 | 2 => {
            // The private `"PlayerListItem%02d"` name of each of the six rows is hashed natively.
            for index in 0..6u32 {
                let name = format!("PlayerListItem{:02}", index);
                let hash = sx(crate::ui_boundaries::str_hash_bytes(name.as_bytes()));
                if rd(c, widget, widget::NAME_HASH) == hash {
                    let highlight = (action as u32 == 1) as u64;
                    call(c, CHAT_HIGHLIGHT_PLAYER, &[this, index as u64, highlight])?;
                    return Ok(());
                }
            }
        }
        5 => {
            let user = rd(c, widget, widget::ID);
            let lobby = gword(c, GP_LOBBY);
            if call(c, LOBBY_IS_USER_FLAGGED, &[lobby, user])? != 0 {
                return Ok(());
            }
            let lobby = gword(c, GP_LOBBY);
            let name = call(c, LOBBY_GET_ROOM_USER_NAME, &[lobby, user, 0])?;
            call(c, NETFE_SET_SELECTED_USER, &[this, name])?;
            let selected = call(c, NETFE_GET_SELECTED_USER, &[this])?;
            call(c, NETFE_SHOW_BUDDY_ACTION_POPUP, &[this, selected, 1])?;
            return Ok(());
        }
        6 => {
            wr(c, this, chat::FIELD_6F8, 1);
            let popup = call(c, NETFE_GET_POPUP, &[this])?;
            wr(c, popup, 0xbc, 0);
            let hash = call(c, STR_HASH, &[STR_CHAT_OPTIONS_POPUP as u64])?;
            wr(c, popup, 0x164, 0);
            wr(c, popup, 0x150, 0x802);
            wr(c, popup, 0xc4, hash);
            wr(c, popup, 0xc0, 3);
            call(c, NETFE_SHOW_POPUP, &[this, popup])?;
            let lobby = gword(c, GP_LOBBY);
            call(c, LOBBY_MOVE_TO_ROOM_INDEX, &[lobby, u64::MAX, 0])?;
            return Ok(());
        }
        8 => {
            if rd(c, this, 0x1c) & 6 == 0 {
                call(c, NETFE_OPEN_MESSENGER, &[this])?;
            }
            return Ok(());
        }
        13 => {
            call(c, CHAT_ON_KEYBOARD_DONE, &[this])?;
            return Ok(());
        }
        _ => {}
    }
    call(c, NETFE_ON_WIDGET_ACTION, &[this, widget, action])?;
    Ok(())
}

pub fn chat_room_on_keyboard_done(c: &mut Cpu, this: u64) -> Flow {
    let keyboard = rd(c, this, chat::KEYBOARD);
    let mode = rd(c, keyboard, 0x18);
    if mode == 2 {
        ensure_buddy(c)?;
        let buddy = gword(c, GP_BUDDY);
        let user = call(c, NETFE_GET_SELECTED_USER, &[this])?;
        let keyboard = rd(c, this, chat::KEYBOARD);
        call(
            c,
            BUDDY_SEND_MESSAGE,
            &[buddy, user, offset_of(keyboard, 0x74)],
        )?;
    } else if mode == 4 {
        let lobby = gword(c, GP_LOBBY);
        call(c, LOBBY_SEND_CHAT, &[lobby, offset_of(keyboard, 0x74)])?;
    }
    Ok(())
}

pub fn chat_room_transition_in(c: &mut Cpu, this: u64, active: u64) -> Result<u64, Unwound> {
    if active != 0 {
        let arrows = rd(c, this, chat::LIST_ARROWS);
        call(c, SET_PARTS_VISIBLE, &[arrows, 0])?;
        let slider = rd(c, this, chat::SLIDER);
        call(c, SET_PARTS_VISIBLE, &[slider, 0])?;
        for slot in 0..2 {
            let menu = rd(c, this, chat::PLAYER_MENU + 4 * slot);
            if menu != 0 {
                // The old body keeps the object in a2 while a1 carries the flag.
                vcall(c, menu, widget::VTABLE, widget::SET_FOCUS, &[1, menu])?;
            }
        }
        let lobby = gword(c, GP_LOBBY);
        let name = rd(c, lobby, 0x80);
        call(c, CHAT_SELECT_PLAYER_BY_NAME, &[this, name])?;
    }
    Ok(0)
}

pub fn chat_room_on_activate(c: &mut Cpu, this: u64, active: u64) -> Flow {
    call(c, CHAT_UPDATE_PLAYER_QUALITY, &[this])?;
    call(c, NETFE_ON_ACTIVATE, &[this, active])?;
    Ok(())
}

pub fn chat_room_on_widget_notify(
    c: &mut Cpu,
    this: u64,
    sender: u64,
    event: u64,
    value: u64,
) -> Result<u64, Unwound> {
    if event == 4 {
        if sender == rd(c, this, chat::PLAYER_MENU) {
            wr(c, this, chat::PLAYER_OFFSET, value);
            call(c, CHAT_REFRESH_PLAYER_LIST, &[this, 0])?;
            return Ok(0x101);
        }
        if sender == rd(c, this, chat::CHAT_MENU) {
            wr(c, this, chat::CHAT_OFFSET, value);
        }
    }
    Ok(0x101)
}

pub fn chat_room_on_go_to_char_select(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    if event == 0xf {
        let engine = rd(c, this, state::ENGINE);
        call(c, CLOSE_UNPINNED_POPUPS, &[offset_of(engine, 0x18)])?;
        let block = call(
            c,
            MEM_ALLOC_NAMED,
            &[0x6e4, CHAR_SELECT_NAME as u64, 0x100, 0],
        )?;
        let engine = rd(c, this, state::ENGINE);
        let next = call(c, ONLINE_CHAR_SELECT_CTOR, &[block, engine])?;
        call(c, NETFE_GOTO_NEXT_STATE, &[this, next])?;
    } else {
        call(c, NETFE_ON_CHILD_EVENT, &[this, child, event])?;
    }
    Ok(())
}

/// The second copy of the same handler (`0x001b37d8`) the child-event switch also reaches.
pub fn chat_room_on_go_to_char_select_2(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    chat_room_on_go_to_char_select(c, this, child, event)
}

pub fn chat_room_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    let kind = rd(c, child, widget::ID);
    let target = match kind {
        0x80b => CHAT_ON_BUDDY_ACTION,
        0x800 => CHAT_ON_GO_TO_CHAR_SELECT,
        0x801 => CHAT_ON_GO_TO_CHAR_SELECT_2,
        _ => NETFE_ON_CHILD_EVENT,
    };
    call(c, target, &[this, child, event])?;
    Ok(())
}

pub fn chat_room_handle_input(c: &mut Cpu, this: u64, input: u64) -> Result<u64, Unwound> {
    if vcall(c, input, widget::VTABLE, 0xd8, &[])? == 0 {
        return Ok(0);
    }
    let title = call(c, STR_HASH, &[STR_CHAT_POPUP as u64])?;
    call(
        c,
        NETFE_OPEN_KEYBOARD_TEXT_ID,
        &[this, 0, title, STR_EMPTY as u64, 0, 4, 0x3f],
    )?;
    let keyboard = rd(c, this, chat::KEYBOARD);
    wr(c, keyboard, 0x43c, 0);
    let keyboard = rd(c, this, chat::KEYBOARD);
    call(c, KEYBOARD_SET_FUNCTION_KEYS, &[keyboard, 1])?;
    let keyboard = rd(c, this, chat::KEYBOARD);
    call(c, KEYBOARD_SET_KEY_ENABLED, &[keyboard, 0x4b, 1, 2])?;
    let keyboard = rd(c, this, chat::KEYBOARD);
    wr(c, keyboard, 0x438, 1);
    Ok(1)
}

pub fn chat_room_select_player_by_name(c: &mut Cpu, this: u64, name: u64) -> Flow {
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    let lobby = gword(c, GP_LOBBY);
    let count = call(c, LOBBY_GET_ROOM_USER_COUNT, &[lobby])? as i64;
    let mut selected: i64 = -1;
    let mut index: i64 = 0;
    while index < count {
        let lobby = gword(c, GP_LOBBY);
        let user = call(c, LOBBY_GET_ROOM_USER_NAME, &[lobby, index as u64, 0])?;
        if call(c, STRCMP, &[user, name])? == 0 {
            selected = index;
            break;
        }
        index = index.wrapping_add(1);
    }
    if selected >= 0 {
        let menu = find_in_state(c, this, STR_PLAYER_MENU)?;
        call(c, SET_SELECTION, &[menu, selected as u64 & 0xff])?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// cFEStateChatRoom: the player list, the player card, the chat window and the buddy events
// (n47). Every private temporary (the `cBXString`s, the flag and stats out-values, the colour and
// position vectors, the formatted names) is a Rust value; the colour vectors are lent to the
// virtual `setColour` (a real boundary: the slot reads them by pointer).

const GP_EMPTY_TEXT: i32 = 0xda0;
const CHAT_SHOW_PLAYER_INFO: u32 = 0x001b_27b0;
const CHAT_ADD_CHAT_LINE: u32 = 0x001b_2cd0;
const NETFE_OPEN_CHALLENGE_POPUP: u32 = 0x001a_bcd0;
const NETFE_READ_OR_SEND_MESSAGE: u32 = 0x001a_bb30;
const NETFE_SHOW_MAX_BUDDIES: u32 = 0x001a_bed8;
const NETFE_SELECTED_ACTION: u32 = 0x001a_b3d0;
const LOBBY_CLEAR_USER_ACTION: u32 = 0x0025_df00;
const CHAT_SET_QUALITY_ICONS: u32 = 0x001a_ad50;
const SCROLL_SET_RANGE: u32 = 0x0039_da20;
const TEXT_SCROLL_SET_STRING: u32 = 0x003a_19f8;
const SCROLL_TRIM_AND_SCROLL: u32 = 0x001a_83d8;
const STR_BLANK_NAME: u32 = 0x004a_1390;
const STR_HIGHLIGHT_BAR: u32 = 0x004a_17e0;
const STR_BUDDY_ACTION_POPUP: u32 = 0x0046_3d78;
const STR_FRIEND_POPUP: u32 = 0x0046_3dc8;
const STR_BUTTON_OK: u32 = 0x0046_1618;
const STR_LINE_SEPARATOR: u32 = 0x004a_1a50;
const STR_TEXT_PLAYER_NAME_ROW: u32 = 0x0046_3108;
const STR_TEXT_SELECT_ROW: u32 = 0x0046_3ad8;
const STR_PS2X_ROW: u32 = 0x004a_1b60;

/// `widget->setColour(&colour)` (slot 0x58 reads the vector by pointer).
fn set_colour(c: &mut Cpu, widget: u64, colour: [f32; 4]) -> Flow {
    lend(c, 0x10, |c, buffer| -> Flow {
        for (i, value) in colour.iter().enumerate() {
            c.sw(buffer + 4 * i as u32, u64::from(value.to_bits()));
        }
        vcall(c, widget, widget::VTABLE, 0x58, &[sx(buffer)])?;
        Ok(())
    })
}

/// `UIScreen_FindObject(screen, StrHash("PlayerListItem%02d", slot))`: the private name is
/// formatted and hashed natively; the screen is read from the state at the call.
fn find_player_row(c: &mut Cpu, this: u64, slot: i32) -> Result<u64, Unwound> {
    let name = format!("PlayerListItem{slot:02}");
    let hash = sx(crate::ui_boundaries::str_hash_bytes(name.as_bytes()));
    let screen = rd(c, this, state::SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

/// `goto lobby menu`: allocate and construct the lobby menu state and make it the next one.
fn goto_lobby_menu(c: &mut Cpu, this: u64) -> Flow {
    let memory = call(c, MEM_ALLOC_NAMED, &[0xb84, LOBBY_NAME as u64, 0, 0])?;
    let engine = rd(c, this, state::ENGINE);
    let menu = call(c, LOBBY_MENU_CTOR, &[memory, engine])?;
    call(c, NETFE_GOTO_NEXT_STATE, &[this, menu])?;
    Ok(())
}

/// `cBXString::AssignCStr(&s, str)` on an owned text: `AssignCopy(len, str)`, the length from
/// `strlen` (0 for a null `str`).
fn assign_cstr_value(c: &mut Cpu, text: u32, string: u64) -> Result<u32, Unwound> {
    ssx3_game_bx::bxstring::bx_string_assign_cstr_value(c, text, string)
}

/// `LobbyMan_GetRoomUserName(lobby, index, &flag)` with the flag kept in Rust: the name
/// pointer, and `flag` takes the entry's flag bit only when the callee stores one (it leaves a
/// caller's word alone when the lobby is down or the entry is missing).
fn room_user_name(c: &mut Cpu, index: u64, flag: &mut u32) -> Result<u64, Unwound> {
    let lobby = gword(c, GP_LOBBY);
    let found = ssx3_game_dirtysock::tagsunk_21::lobby_man_get_room_user_name_value(
        c,
        lobby as u32,
        index,
    )?;
    if let Some(stored) = found.flag {
        *flag = stored;
    }
    Ok(found.name)
}

fn c_bytes(c: &mut Cpu, at: u32) -> Vec<u8> {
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

fn wide_units(c: &mut Cpu, at: u32) -> Vec<u16> {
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

/// The localized string for the key literal `name` (the application's string table, slot 4 of
/// its vtable; the delta is read before the hash call and the function after it).
fn localized_text(c: &mut Cpu, name: u32) -> Result<u64, Unwound> {
    let app = gword(c, GP_APP);
    let strings = rd(c, app, 0x8c);
    let table = rd(c, strings, 4) as u32;
    let delta = c.lh(table.wrapping_add(0x20)) as u32;
    let key = call(c, STR_HASH, &[name as u64])?;
    let target = c.lw(table.wrapping_add(0x24)) as u32;
    call(c, target, &[sx((strings as u32).wrapping_add(delta)), key])
}

fn text_fault<T>(c: &mut Cpu, fault: ssx3_game_sys::wprintf::OwnedFault) -> Result<T, Unwound> {
    c.fatal(CHAT_SHOW_PLAYER_INFO, &format!("UStr_Sprintf: {fault:?}"));
    Err(Unwound)
}

/// `UpdatePlayerQuality(this)` (0x1b3bf0): the six quality icons follow the player list.
pub fn chat_room_update_player_quality(c: &mut Cpu, this: u64) -> Flow {
    let lobby = gword(c, GP_LOBBY);
    let count = call(c, LOBBY_GET_ROOM_USER_COUNT, &[lobby])? as i64;
    for i in 0..6u32 {
        // The old body also formatted `"PlayerListItem%02d"` into a private buffer nobody read.
        let first = rd(c, this, chat::PLAYER_OFFSET);
        let index = sx((first as u32).wrapping_add(i));
        let slot = chat::QUALITY + 4 * i;
        if (index as i64) < count {
            let lobby = gword(c, GP_LOBBY);
            let flagged = call(c, LOBBY_IS_USER_FLAGGED, &[lobby, index])?;
            let icon = rd(c, this, slot);
            vcall(c, icon, widget::VTABLE, widget::SET_VISIBLE, &[1, icon])?;
            if flagged != 0 {
                let icon = rd(c, this, slot);
                vcall(c, icon, widget::VTABLE, widget::SET_VISIBLE, &[0, icon])?;
            } else {
                let lobby = gword(c, GP_LOBBY);
                let stats = ssx3_game_dirtysock::tagsunk_21::lobby_man_get_room_user_stats_value(
                    c,
                    lobby as u32,
                    index,
                )?
                .unwrap_or_default();
                let screen = rd(c, this, state::SCREEN);
                call(
                    c,
                    CHAT_SET_QUALITY_ICONS,
                    &[screen, i as u64, sx(stats.rank)],
                )?;
            }
        } else {
            let icon = rd(c, this, slot);
            vcall(c, icon, widget::VTABLE, widget::SET_VISIBLE, &[0, icon])?;
        }
    }
    Ok(())
}

/// `HighlightPlayer(this, slot, on)` (0x1b3d20): move the highlight bar to row `slot`.
pub fn chat_room_highlight_player(c: &mut Cpu, this: u64, slot: u64, on: u64) -> Flow {
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    let selected = find_player_row(c, this, slot as i32)?;
    let lobby = gword(c, GP_LOBBY);
    let count = call(c, LOBBY_GET_ROOM_USER_COUNT, &[lobby])?;
    let arrows = rd(c, this, chat::LIST_ARROWS);
    let offset = rd(c, this, chat::PLAYER_OFFSET);
    call(c, SCROLL_SET_RANGE, &[arrows, offset, 6, count])?;
    if selected == 0 && (slot as i64) >= 0 && (slot as i64) < 6 {
        return Ok(());
    }
    for row in 0..6 {
        let object = find_player_row(c, this, row)?;
        set_colour(c, object, [1.0, 0.0, 0.0, 0.0])?;
    }
    let hash = call(c, STR_HASH, &[STR_HIGHLIGHT_BAR as u64])?;
    let screen = rd(c, this, state::SCREEN);
    let bar = call(c, FIND_OBJECT, &[screen, hash])?;
    if bar == 0 {
        return Ok(());
    }
    if on == 0 {
        vcall(c, bar, widget::VTABLE, widget::SET_VISIBLE, &[0])?;
        return Ok(());
    }
    let name = format!("whitebar{:02}", slot as i32);
    let hash = sx(crate::ui_boundaries::str_hash_bytes(name.as_bytes()));
    let screen = rd(c, this, state::SCREEN);
    let target = call(c, FIND_OBJECT, &[screen, hash])?;
    if target == 0 {
        return Ok(());
    }
    let [x, y, z] = ssx3_game_ui::uithing::ui_object_get_world_position_value(c, target as u32);
    let x = FpuF32(x) + FpuF32::from_f32(2.0);
    let y = FpuF32(y) + FpuF32::from_f32(3.0);
    wr(c, bar, 0x44, u64::from(x.0));
    wr(c, bar, 0x48, u64::from(y.0));
    wr(c, bar, 0x4c, u64::from(z));
    vcall(c, bar, widget::VTABLE, widget::SET_VISIBLE, &[1])?;
    let id = rd(c, selected, widget::ID);
    call(c, CHAT_SHOW_PLAYER_INFO, &[this, id])?;
    set_colour(c, selected, [1.0, 1.0, 1.0, 1.0])
}

/// `RefreshPlayerList(this, reselect)` (0x1b2378): rebuild the six visible player rows.
pub fn chat_room_refresh_player_list(c: &mut Cpu, this: u64, reselect: u64) -> Flow {
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    let lobby = gword(c, GP_LOBBY);
    let count = call(c, LOBBY_GET_ROOM_USER_COUNT, &[lobby])?;
    call(c, CHAT_HIGHLIGHT_PLAYER, &[this, u64::MAX, 0])?;
    let hash = call(c, STR_HASH, &[STR_PLAYER_MENU as u64])?;
    let screen = rd(c, this, state::SCREEN);
    let menu = call(c, FIND_OBJECT, &[screen, hash])?;
    if c.lbu(at(menu, 0x96)) != count {
        call(c, RESET_SCROLL, &[menu, count & 0xff])?;
    }
    if (count as i64) < 7 {
        wr(c, this, chat::PLAYER_OFFSET, 0);
    }
    let mut text = c.lw(global(c, GP_EMPTY_TEXT)) as u32;
    let mut flag = 0u32;
    for i in (0..=5i32).rev() {
        let first = rd(c, this, chat::PLAYER_OFFSET);
        let index = sx((first as u32).wrapping_add(i as u32));
        let row = find_player_row(c, this, i)?;
        set_colour(c, row, [1.0, 0.0, 0.0, 0.0])?;
        if (index as i64) < (count as i64) {
            // The flag word is one cell of the old frame kept across rows.
            let name = room_user_name(c, index, &mut flag)?;
            text = assign_cstr_value(c, text, name)?;
            if flag != 0 {
                let lobby = gword(c, GP_LOBBY);
                let source = call(c, LOBBY_GET_KICK_REASON, &[lobby])?;
                let units = crate::feasyncfile::net_fe_format_room_name_value(c, source)?;
                let lobby = gword(c, GP_LOBBY);
                if call(c, LOBBY_GET_KICK_REASON, &[lobby])? == 0 {
                    goto_lobby_menu(c, this)?;
                }
                let room = rd(c, this, chat::CHAT_WINDOW);
                crate::ui_runtime_support::ui_text_set_wide_string(c, room, &units)?;
            }
        } else {
            text = assign_cstr_value(c, text, STR_BLANK_NAME as u64)?;
        }
        crate::text_support::set_string(c, row, sx(text))?;
        wr(c, row, widget::ID, index);
    }
    // The old frame stored `reselect` as a word: only its low half counts.
    if reselect as u32 != 0 {
        call(
            c,
            CHAT_SELECT_PLAYER_BY_NAME,
            &[this, offset_of(this, chat::NAME)],
        )?;
    }
    call(c, CHAT_UPDATE_PLAYER_QUALITY, &[this])?;
    ssx3_game_bx::bxstring::bx_string_dtor_value(c, text)
}

/// The game's two ranking formats are `"%s %d%"`: a lone `%` before the terminator. The old
/// formatter takes the NUL as the conversion character and then reads whatever follows the
/// format in its stack buffer (zeros in practice: the text ends there); the native engine halts
/// on a format that ends inside a conversion, so the lone `%` is dropped.
fn drop_dangling_percent(format: &mut Vec<u8>) {
    let run = format
        .iter()
        .rev()
        .take_while(|&&byte| byte == b'%')
        .count();
    if run % 2 == 1 {
        format.pop();
    }
}

/// One plain stat row of the player card: the localized label and the number formatted into the
/// row's wide text, or the blank text when `idx` is no player.
fn player_info_row(
    c: &mut Cpu,
    this: u64,
    row_name: u32,
    valid: bool,
    label_key: u32,
    format_gp: i32,
    value: u32,
) -> Flow {
    let Some(row) = player_info_find(c, this, row_name)? else {
        return Ok(());
    };
    if !valid {
        return crate::text_support::set_string(c, row, STR_EMPTY as u64);
    }
    let label = localized_text(c, label_key)?;
    let format_ptr = gword(c, format_gp) as u32;
    let mut format = c_bytes(c, format_ptr);
    drop_dangling_percent(&mut format);
    let label_units = (label != 0).then(|| wide_units(c, label as u32));
    let text = ssx3_game_sys::wprintf::ustr_sprintf_ascii_checked(
        &format,
        &[
            ssx3_game_sys::wprintf::WArg::Wide(label_units.as_deref()),
            ssx3_game_sys::wprintf::WArg::Int(value),
        ],
    )
    .or_else(|fault| text_fault(c, fault))?;
    crate::ui_runtime_support::ui_text_set_wide_string(c, row, &text)
}

fn player_info_find(c: &mut Cpu, this: u64, name: u32) -> Result<Option<u64>, Unwound> {
    let hash = call(c, STR_HASH, &[name as u64])?;
    let screen = rd(c, this, state::SCREEN);
    let row = call(c, FIND_OBJECT, &[screen, hash])?;
    Ok((row != 0).then_some(row))
}

/// `ShowPlayerInfo(this, idx)` (0x1b27b0): the player card for lobby player `idx`.
pub fn chat_room_show_player_info(c: &mut Cpu, this: u64, index: u64) -> Flow {
    let mut flag = 0u32;
    let name = room_user_name(c, index, &mut flag)?;
    let text = ssx3_game_bx::bxstring::bx_string_ctor_cstr_value(c, name)?;
    chat_room_set_name(c, this, sx(text));
    if rd(c, this, state::SCREEN) == 0 {
        return ssx3_game_bx::bxstring::bx_string_dtor_value(c, text);
    }
    let lobby = gword(c, GP_LOBBY);
    let mut valid = false;
    if (call(c, LOBBY_GET_ROOM_USER_COUNT, &[lobby])? as i64) > 0 {
        let lobby = gword(c, GP_LOBBY);
        valid = (index as i64) < (call(c, LOBBY_GET_ROOM_USER_COUNT, &[lobby])? as i64);
    }
    if let Some(title) = player_info_find(c, this, STR_TEXT_PLAYER_NAME_ROW)? {
        let select = player_info_find(c, this, STR_TEXT_SELECT_ROW)?;
        let icon = player_info_find(c, this, STR_PS2X_ROW)?;
        if let (Some(select), Some(icon)) = (select, icon) {
            let shown = (flag == 0) as u64;
            vcall(c, icon, widget::VTABLE, widget::SET_VISIBLE, &[shown])?;
            vcall(c, select, widget::VTABLE, widget::SET_VISIBLE, &[shown])?;
        }
        let length = c.lw((text).wrapping_sub(8)) as i64;
        if valid && length > 0 {
            crate::text_support::set_string(c, title, sx(text))?;
        } else {
            crate::text_support::set_string(c, title, STR_BLANK_NAME as u64)?;
        }
    }
    let lobby = gword(c, GP_LOBBY);
    let stats = ssx3_game_dirtysock::tagsunk_21::lobby_man_get_room_user_stats_value(
        c,
        lobby as u32,
        index,
    )?
    .unwrap_or_default();
    let base = 0x0046_0000u32;
    player_info_row(
        c,
        this,
        base + 0x3ae8,
        valid,
        base + 0x3af8,
        -0x15c0,
        stats.word,
    )?;
    player_info_row(
        c,
        this,
        base + 0x3b10,
        valid,
        base + 0x3568,
        -0x15bc,
        stats.games,
    )?;
    // Win ratio: wins / games * 100 (100 when the wins reach the games), as a double.
    if let Some(row) = player_info_find(c, this, base + 0x3b20)? {
        if !valid {
            crate::text_support::set_string(c, row, STR_EMPTY as u64)?;
        } else {
            let (wins, games) = (stats.wins as i32, stats.games as i32);
            let percent = if wins < games {
                FpuF32::from_i32(wins).div(FpuF32::from_i32(games)) * FpuF32::from_f32(100.0)
            } else if wins != 0 {
                FpuF32::from_f32(100.0)
            } else {
                FpuF32(0)
            };
            let label = localized_text(c, base + 0x3580)?;
            let format_ptr = gword(c, -0x15b8) as u32;
            let format = c_bytes(c, format_ptr);
            let label_units = (label != 0).then(|| wide_units(c, label as u32));
            let text = ssx3_game_sys::wprintf::ustr_sprintf_ascii_checked(
                &format,
                &[
                    ssx3_game_sys::wprintf::WArg::Wide(label_units.as_deref()),
                    ssx3_game_sys::wprintf::WArg::Int(stats.wins),
                    ssx3_game_sys::wprintf::WArg::Int(stats.games),
                    ssx3_game_sys::wprintf::WArg::Double(f64::from(f32::from_bits(percent.0))),
                ],
            )
            .or_else(|fault| text_fault(c, fault))?;
            crate::ui_runtime_support::ui_text_set_wide_string(c, row, &text)?;
        }
    }
    player_info_row(
        c,
        this,
        base + 0x3b30,
        valid,
        base + 0x35a8,
        -0x15b4,
        stats.disconnects,
    )?;
    player_info_row(
        c,
        this,
        base + 0x3b40,
        valid,
        base + 0x3b58,
        -0x15b0,
        stats.word,
    )?;
    ssx3_game_bx::bxstring::bx_string_dtor_value(c, text)
}

/// `AddChatLine(this, info)` (0x1b2cd0): append `"<info.name><separator><info.text>"` to the
/// chat scroll and trim it.
pub fn chat_room_add_chat_line(c: &mut Cpu, this: u64, info: u64) -> Flow {
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    let list = rd(c, this, chat::SCROLL);
    if list == 0 {
        return Ok(());
    }
    let s0 = c.lhu(at(list, 0xc8));
    let s3 = c.lhu(at(list, 0xc6));
    let s1 = c.lhu(at(list, 0xc4));
    let first = (s0 < 1) as u64;
    let source = c.lw(at(info, 8)) as u32;
    let mut text = ssx3_game_bx::bxstring::bx_string_ctor_copy_value(c, source)?;
    text = ssx3_game_bx::bxstring::bx_string_append_cstr_value(c, text, STR_LINE_SEPARATOR as u64)?;
    let tail = c.lw(at(info, 0xc)) as u32;
    text = ssx3_game_bx::bxstring::bx_string_append_str_value(c, text, tail)?;
    let scroll = rd(c, this, chat::SCROLL);
    call(c, TEXT_SCROLL_SET_STRING, &[scroll, sx(text)])?;
    let scroll = rd(c, this, chat::SCROLL);
    call(
        c,
        SCROLL_TRIM_AND_SCROLL,
        &[scroll, 0x40, 6, s0, s1, s3, first, 1],
    )?;
    ssx3_game_bx::bxstring::bx_string_dtor_value(c, text)
}

/// `OnBuddyActionEvent(this, a1, kind)` (0x1b35b0): the buddy popup's choices (kinds 15..19).
pub fn chat_room_on_buddy_action_event(c: &mut Cpu, this: u64, a1: u64, kind: u64) -> Flow {
    let case = (kind as u32).wrapping_sub(0xf);
    match case {
        0 => {
            let user = call(c, NETFE_GET_SELECTED_USER, &[this])?;
            call(c, NETFE_OPEN_CHALLENGE_POPUP, &[this, user, a1, kind, 0])?;
        }
        1 => {
            call(c, NETFE_ON_CHILD_EVENT, &[this, a1, kind])?;
            let user = call(c, NETFE_GET_SELECTED_USER, &[this])?;
            call(c, NETFE_READ_OR_SEND_MESSAGE, &[this, user, a1, kind])?;
        }
        2 | 3 => {
            let user = call(c, NETFE_GET_SELECTED_USER, &[this])?;
            let (_, flag) = if case == 2 {
                crate::feasyncfile_2::toggle_messenger_buddy_value(c, this, user)?
            } else {
                crate::feasyncfile_2::toggle_block_user_value(c, this, user)?
            };
            if flag == 1 {
                call(c, NETFE_SHOW_MAX_BUDDIES, &[this])?;
            } else {
                call(c, NETFE_ON_CHILD_EVENT, &[this, a1, kind])?;
            }
        }
        4 => {
            wr(c, this, 0x6c4, 0);
            let lobby = gword(c, GP_LOBBY);
            let user = call(c, NETFE_GET_SELECTED_USER, &[this])?;
            call(c, LOBBY_CLEAR_USER_ACTION, &[lobby, user])?;
            let popup = call(c, NETFE_GET_POPUP, &[this])?;
            wr(c, popup, 0xbc, 0);
            let hash = call(c, STR_HASH, &[STR_BUDDY_ACTION_POPUP as u64])?;
            wr(c, popup, 0x164, 0);
            wr(c, popup, 0xc4, hash);
            wr(c, popup, 0xc0, 3);
            wr(c, popup, 0x150, 0x805);
            call(c, NETFE_SHOW_POPUP, &[this, popup])?;
            // Kind 19 has no `break` in the old body: it falls through to the default arm.
            call(c, NETFE_ON_CHILD_EVENT, &[this, a1, kind])?;
        }
        _ => {
            call(c, NETFE_ON_CHILD_EVENT, &[this, a1, kind])?;
        }
    }
    Ok(())
}

/// `cFEStateChatRoom_v31(this, event, param)` (0x1b3a30): the lobby events of the chat room.
pub fn chat_room_v31(c: &mut Cpu, this: u64, event: u64, param: u64) -> Result<u64, Unwound> {
    let code = event as u32;
    if code.wrapping_sub(0xdc) < 0x30 {
        match code {
            0xe0 => {
                let mut name = c_bytes(c, at(this, chat::NAME));
                name.truncate(0x1f);
                call(c, CHAT_REFRESH_PLAYER_LIST, &[this, 1])?;
                lend(c, 0x30, |c, buffer| -> Flow {
                    for (i, byte) in name.iter().enumerate() {
                        c.sb(buffer + i as u32, u64::from(*byte));
                    }
                    c.sb(buffer + name.len() as u32, 0);
                    call(c, CHAT_SELECT_PLAYER_BY_NAME, &[this, sx(buffer)])?;
                    Ok(())
                })?;
                return Ok(0);
            }
            0xdc => {
                let lobby = gword(c, GP_LOBBY);
                if call(c, LOBBY_GET_KICK_REASON, &[lobby])? == 0 {
                    goto_lobby_menu(c, this)?;
                } else {
                    call(c, CHAT_REFRESH_PLAYER_LIST, &[this, 1])?;
                }
                return Ok(0);
            }
            0xe8 => {
                let popup = call(c, NETFE_GET_POPUP, &[this])?;
                wr(c, popup, 0xbc, 1);
                let hash = call(c, STR_HASH, &[STR_FRIEND_POPUP as u64])?;
                wr(c, popup, 0xc0, 3);
                wr(c, popup, 0xc4, hash);
                let ok = call(c, STR_HASH, &[STR_BUTTON_OK as u64])?;
                call(
                    c,
                    POPUP_SET_OPTION_TEXT_ID,
                    &[offset_of(popup, 0xbc), 0, ok],
                )?;
                wr(c, popup, 0x150, 0x804);
                call(c, NETFE_SHOW_POPUP, &[this, popup])?;
                return Ok(0);
            }
            0xde => {
                if rd(c, this, chat::FIELD_6F8) == 0 {
                    call(c, CHAT_ADD_CHAT_LINE, &[this, param])?;
                }
                return Ok(0);
            }
            0xe1 => {
                call(c, CHAT_REFRESH_PLAYER_LIST, &[this, 1])?;
                return Ok(0);
            }
            0xea..=0xf0 | 0x106 | 0x10a | 0x10b => {
                let user = call(c, NETFE_GET_SELECTED_USER, &[this])?;
                call(c, NETFE_SELECTED_ACTION, &[this, user, 1])?;
                return Ok(0);
            }
            _ => {}
        }
    }
    let user = call(c, NETFE_GET_SELECTED_USER, &[this])?;
    call(c, NETFE_SELECTED_ACTION, &[this, user, 1])?;
    call(c, NETFE_HANDLE_NET_EVENT, &[this, event, param])
}

pub fn chat_room_update_player_quality_a(c: &mut Cpu) {
    adapt(c, chat_room_update_player_quality_a_entry)
}

fn chat_room_update_player_quality_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    chat_room_update_player_quality(c, this)?;
    Ok(Out::VOID)
}

pub fn chat_room_highlight_player_a(c: &mut Cpu) {
    adapt(c, chat_room_highlight_player_a_entry)
}

fn chat_room_highlight_player_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let slot = a.d(1);
    let on = a.d(2);
    chat_room_highlight_player(c, this, slot, on)?;
    Ok(Out::VOID)
}

pub fn chat_room_refresh_player_list_a(c: &mut Cpu) {
    adapt(c, chat_room_refresh_player_list_a_entry)
}

fn chat_room_refresh_player_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let reselect = a.d(1);
    chat_room_refresh_player_list(c, this, reselect)?;
    Ok(Out::VOID)
}

pub fn chat_room_show_player_info_a(c: &mut Cpu) {
    adapt(c, chat_room_show_player_info_a_entry)
}

fn chat_room_show_player_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    chat_room_show_player_info(c, this, index)?;
    Ok(Out::VOID)
}

pub fn chat_room_add_chat_line_a(c: &mut Cpu) {
    adapt(c, chat_room_add_chat_line_a_entry)
}

fn chat_room_add_chat_line_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let info = a.d(1);
    chat_room_add_chat_line(c, this, info)?;
    Ok(Out::VOID)
}

pub fn chat_room_on_buddy_action_event_a(c: &mut Cpu) {
    adapt(c, chat_room_on_buddy_action_event_a_entry)
}

fn chat_room_on_buddy_action_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let kind = a.d(2);
    chat_room_on_buddy_action_event(c, this, a1, kind)?;
    Ok(Out::VOID)
}

pub fn chat_room_v31_a(c: &mut Cpu) {
    adapt(c, chat_room_v31_a_entry)
}

fn chat_room_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let param = a.d(2);
    Ok(Out::raw(chat_room_v31(c, this, event, param)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateOnlineMainMenu.

const ONLINE_MENU_SCREEN: u32 = 0x0046_53f0;
const STR_QUICK_MATCHUP: u32 = 0x0046_5408;
const STR_LOBBY: u32 = 0x0046_5420;
const STR_STATS: u32 = 0x0046_5430;
const STR_SETUP_CHARACTER: u32 = 0x0046_5440;
const STR_ONLINE_AGREEMENT: u32 = 0x0046_5458;
const STR_LOGOFF: u32 = 0x0046_5470;
const STR_ONLINE_HELP: u32 = 0x0046_5480;
const STR_ONLINE_HELP_BODY: u32 = 0x0046_54a0;
const STR_HELP_CHANGE: u32 = 0x0045_fe60;
const STR_HELP_SELECT: u32 = 0x0046_2c50;
const STR_HELP_RETURN: u32 = 0x0046_54c0;
const STR_QUICK_PLAY_STATE: u32 = 0x0046_54e0;
const STR_STATS_STATE: u32 = 0x0046_5500;
const STR_WORLD_STATE: u32 = 0x0046_11a8;
const STR_WARNING_LEAVING: u32 = 0x0046_5510;
const STR_BTN_OK: u32 = 0x0046_1618;
const STR_BTN_CANCEL: u32 = 0x0046_2c88;
const STR_DISCONNECT_SERVER: u32 = 0x0046_5530;
const STR_MAIN_MENU_STATE: u32 = 0x0046_0ba8;
const STR_ACCOUNT_STATE: u32 = 0x0046_2d10;
const GP_GAME_COMM: i32 = -0x204;
const GP_NET_FLAG: i32 = 0x1d98;
const NETFE_SHOW_DISCONNECTED: u32 = 0x001a_9930;
const NETFE_GET_POPUP: u32 = 0x001a_9c50;
const NETFE_SHOW_POPUP: u32 = 0x001a_9bc0;
const NETFE_OPEN_MESSENGER: u32 = 0x001a_9b58;
const NETFE_FILL_ON_OFF_LIST: u32 = 0x001a_9ab8;
const POPUP_SET_OPTION_TEXT_ID: u32 = 0x001c_57c0;
const PUSH_POPUP: u32 = 0x0039_f290;
const GAME_COMM_DESTROY: u32 = 0x0025_6c50;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_SET_FE_MUSIC_SCREEN: u32 = 0x0028_f140;
const NET_GET_CONN_MANAGER: u32 = 0x0025_91b8;
const NET_DISCONNECT_ALL: u32 = 0x0026_36f0;
const BUDDY_DISCONNECT: u32 = 0x0026_1408;
const BUDDY_CLEAR_MESSAGES: u32 = 0x0026_1070;
const BUDDY_CLEAR_LOGIN: u32 = 0x0026_1058;
const MAIN_MENU_CTOR: u32 = 0x0019_4a60;
const LOBBY_MENU_CTOR_STATE: u32 = LOBBY_MENU_CTOR;
const STATS_CTOR: u32 = 0x001c_2d18;
const WORLD_CTOR: u32 = 0x001c_1c50;
const QUICK_PLAY_CTOR: u32 = 0x001c_0f40;
const ACCOUNT_MEM_CTOR: u32 = 0x001b_6ed0;
/// Online main menu fields.
const MENU_LEFT_POPUP_FLAG: u32 = 0x6b0;
/// The state engine's custom UI object and the popup stack behind it.
const SCREEN_CUSTOM: u32 = 0xd0;
const CUSTOM_STATES: u32 = 0x10;

pub fn online_main_menu_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, state::ENGINE);
    let name = call(c, STR_HASH, &[ONLINE_MENU_SCREEN as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, state::SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let lobby = gword(c, GP_LOBBY);
    if rd(c, lobby, 0) == 0 {
        call(c, NETFE_SHOW_DISCONNECTED, &[this])?;
    }
    if gword(c, GP_GAME_COMM) != 0 {
        call(c, GAME_COMM_DESTROY, &[])?;
    }
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_SET_FE_MUSIC_SCREEN, &[audio, 1])?;
    Ok(())
}

pub fn online_main_menu_update(c: &mut Cpu, this: u64) -> Flow {
    call(c, NETFE_UPDATE, &[this])?;
    Ok(())
}

pub fn online_main_menu_on_widget_created(c: &mut Cpu, _this: u64, widget: u64) -> Flow {
    for (name, id) in [
        (STR_QUICK_MATCHUP, 1),
        (STR_LOBBY, 2),
        (STR_STATS, 3),
        (STR_SETUP_CHARACTER, 0),
        (STR_ONLINE_AGREEMENT, 4),
        (STR_LOGOFF, 5),
    ] {
        if widget_is(c, widget, name)? {
            wr(c, widget, widget::ID, id);
            return Ok(());
        }
    }
    Ok(())
}

pub fn online_main_menu_v25(c: &mut Cpu, _this: u64, help: u64) -> Flow {
    configure_help(
        c,
        help,
        STR_ONLINE_HELP,
        STR_ONLINE_HELP_BODY,
        &[
            (STR_HELP_CHANGE, 3),
            (STR_HELP_SELECT, 0),
            (STR_HELP_MESSENGER, 2),
            (STR_HELP_RETURN, 1),
        ],
    )
}

/// Allocate a state object of `size` bytes named `label`, construct it with the engine, and
/// switch to it.
fn goto_new_state(
    c: &mut Cpu,
    this: u64,
    size: u64,
    label: u32,
    alignment: u64,
    ctor: u32,
) -> Flow {
    let block = call(c, MEM_ALLOC_NAMED, &[size, label as u64, alignment, 0])?;
    let engine = rd(c, this, state::ENGINE);
    let next = call(c, ctor, &[block, engine])?;
    call(c, NETFE_GOTO_NEXT_STATE, &[this, next])?;
    Ok(())
}

/// Push `popup` (id `id`) on the engine's popup stack, as the menu's popups are shown.
fn push_state_popup(c: &mut Cpu, this: u64, popup: u64, id: u64) -> Flow {
    wr(c, popup, widget::ID, id);
    let screen = rd(c, this, state::SCREEN);
    let custom = rd(c, screen, SCREEN_CUSTOM);
    let stack = rd(c, custom, CUSTOM_STATES);
    call(c, PUSH_POPUP, &[offset_of(stack, 0x18), popup])?;
    Ok(())
}

/// A two-option confirm popup (`p->+0xbc` kind 2).
fn confirm_popup(c: &mut Cpu, this: u64, title: u32, first: u32, second: u32, event: u64) -> Flow {
    let popup = call(c, NETFE_GET_POPUP, &[this])?;
    wr(c, popup, 0xbc, 2);
    let sub = offset_of(popup, 0xbc);
    let hash = call(c, STR_HASH, &[title as u64])?;
    wr(c, popup, 0xc0, 3);
    wr(c, popup, 0xc4, hash);
    let hash = call(c, STR_HASH, &[first as u64])?;
    call(c, POPUP_SET_OPTION_TEXT_ID, &[sub, 0, hash])?;
    let hash = call(c, STR_HASH, &[second as u64])?;
    call(c, POPUP_SET_OPTION_TEXT_ID, &[sub, 1, hash])?;
    wr(c, popup, 0x150, event);
    call(c, NETFE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

pub fn online_main_menu_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    if action == 5 {
        let id = rd(c, widget, widget::ID);
        match id {
            0 => {
                let engine = rd(c, this, state::ENGINE);
                let factory = rd(c, engine, 0);
                let next = vcall(c, factory, 4, 0x20, &[this, 0, factory])?;
                if next != 0 {
                    call(c, NETFE_GOTO_NEXT_STATE, &[this, next])?;
                }
            }
            1 => {
                let flag = global(c, GP_NET_FLAG);
                c.sw(flag, 1);
                let block = call(
                    c,
                    MEM_ALLOC_NAMED,
                    &[0x734, STR_QUICK_PLAY_STATE as u64, 0, 0],
                )?;
                let engine = rd(c, this, state::ENGINE);
                let popup = call(c, QUICK_PLAY_CTOR, &[block, engine, this])?;
                push_state_popup(c, this, popup, 0x82e)?;
            }
            2 => goto_new_state(c, this, 0xb84, LOBBY_NAME, 0, LOBBY_MENU_CTOR_STATE)?,
            3 => goto_new_state(c, this, 0x6f0, STR_STATS_STATE, 0, STATS_CTOR)?,
            4 => goto_new_state(c, this, 0x6d0, STR_WORLD_STATE, 0, WORLD_CTOR)?,
            5 => confirm_popup(
                c,
                this,
                STR_WARNING_LEAVING,
                STR_BTN_OK,
                STR_BTN_CANCEL,
                0x82d,
            )?,
            _ => {}
        }
        return Ok(());
    }
    if action == 6 {
        return confirm_popup(c, this, STR_DISCONNECT_SERVER, STR_YES, STR_NO, 0x846);
    }
    if action == 8 {
        if rd(c, this, 0x1c) & 6 == 0 {
            call(c, NETFE_OPEN_MESSENGER, &[this])?;
        }
        return Ok(());
    }
    call(c, NETFE_ON_WIDGET_ACTION, &[this, widget, action])?;
    Ok(())
}

pub fn online_main_menu_on_leave_popup_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    event: u64,
) -> Flow {
    if event != 0xf {
        call(c, NETFE_ON_CHILD_EVENT, &[this, child, event])?;
        return Ok(());
    }
    call(c, NETFE_ON_CHILD_EVENT, &[this, child, 0xf])?;
    wr(c, this, MENU_LEFT_POPUP_FLAG, 1);
    let block = call(
        c,
        MEM_ALLOC_NAMED,
        &[0x58, STR_MAIN_MENU_STATE as u64, 0, 0],
    )?;
    let engine = rd(c, this, state::ENGINE);
    let menu = call(c, MAIN_MENU_CTOR, &[block, engine])?;
    let switched = call(c, NETFE_GOTO_NEXT_STATE, &[this, menu])?;
    if switched != 0 {
        ensure_buddy(c)?;
        let buddy = gword(c, GP_BUDDY);
        call(c, BUDDY_DISCONNECT, &[buddy])?;
        let lobby = gword(c, GP_LOBBY);
        call(c, LOBBY_DISCONNECT, &[lobby])?;
        let connection = call(c, NET_GET_CONN_MANAGER, &[])?;
        call(c, NET_DISCONNECT_ALL, &[connection, 0])?;
    }
    Ok(())
}

pub fn online_main_menu_on_child_event_ignore_confirm(
    c: &mut Cpu,
    this: u64,
    child: u64,
    event: u64,
) -> Flow {
    if event != 0xf {
        call(c, NETFE_ON_CHILD_EVENT, &[this, child, event])?;
    }
    Ok(())
}

pub fn online_main_menu_on_disconnect_popup_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    event: u64,
) -> Flow {
    if event != 0xf {
        call(c, NETFE_ON_CHILD_EVENT, &[this, child, event])?;
        return Ok(());
    }
    call(c, NETFE_ON_CHILD_EVENT, &[this, child, 0xf])?;
    let buddy = gword(c, GP_BUDDY);
    call(c, BUDDY_DISCONNECT, &[buddy])?;
    let buddy = gword(c, GP_BUDDY);
    call(c, BUDDY_CLEAR_MESSAGES, &[buddy])?;
    let buddy = gword(c, GP_BUDDY);
    call(c, BUDDY_CLEAR_LOGIN, &[buddy])?;
    let lobby = gword(c, GP_LOBBY);
    call(c, LOBBY_DISCONNECT, &[lobby])?;
    let block = call(c, MEM_ALLOC_NAMED, &[0xb10, STR_ACCOUNT_STATE as u64, 0, 0])?;
    let engine = rd(c, this, state::ENGINE);
    let account = call(c, ACCOUNT_MEM_CTOR, &[block, engine, this, 0, 0, 0])?;
    push_state_popup(c, this, account, 0x832)?;
    Ok(())
}

pub fn online_main_menu_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    let target = match rd(c, child, widget::ID) {
        0x82d => ONLINE_MENU_ON_LEAVE_POPUP,
        0x846 => ONLINE_MENU_ON_DISCONNECT_POPUP,
        _ => NETFE_ON_CHILD_EVENT,
    };
    call(c, target, &[this, child, event])?;
    Ok(())
}

pub fn online_main_menu_v31(
    c: &mut Cpu,
    this: u64,
    event: u64,
    param: u64,
) -> Result<u64, Unwound> {
    if event == 0xef {
        return Ok(0);
    }
    if event != 0xf3 {
        return call(c, NETFE_HANDLE_NET_EVENT, &[this, event, param]);
    }
    goto_new_state(
        c,
        this,
        0x6e4,
        CHAR_SELECT_NAME,
        0x100,
        ONLINE_CHAR_SELECT_CTOR,
    )?;
    Ok(0)
}

const ONLINE_MENU_ON_LEAVE_POPUP: u32 = 0x001c_0138;
const ONLINE_MENU_ON_DISCONNECT_POPUP: u32 = 0x001c_0240;

// ---------------------------------------------------------------------------------------------
// cFEStateNetQuickPlayPopup.

/// Fields of the quick-play popup state.
mod quick {
    /// The message widget shown while searching.
    pub const MESSAGE: u32 = 0x6e4;
    pub const COUNTDOWN: u32 = 0x6e8;
    pub const SEARCHING: u32 = 0x6ec;
    pub const CANCELLED: u32 = 0x6f0;
    /// The Start/Cancel button widget.
    pub const BUTTON: u32 = 0x6f4;
    /// The five option rows (`+0x6f8` .. `+0x708`), the five option values (`+0x70c` ..
    /// `+0x71c`) and the five labels (`+0x720` .. `+0x730`).
    pub const OPTION_ROWS: u32 = 0x6f8;
    pub const OPTION_LISTS: u32 = 0x70c;
    pub const LABELS: u32 = 0x720;
    /// The five selected option ids handed to the lobby manager (`+0x6d0` .. `+0x6e0`).
    pub const SELECTED: u32 = 0x6d0;
}

const QUICK_PLAY_VTABLE: u32 = 0x0046_ab28;
const QUICK_PLAY_SCREEN: u32 = 0x0046_57e0;
const STR_QUICK_START: u32 = 0x004a_1a80;
const STR_OPTION_ROW_NAMES: [u32; 5] = [
    0x0046_5838,
    0x0046_5848,
    0x0046_5858,
    0x0046_5868,
    0x0046_5878,
];
const STR_OPTION_LIST_NAMES: [u32; 5] = [
    0x0046_57f8,
    0x004a_1c00,
    0x0046_5808,
    0x0046_5818,
    0x0046_5828,
];
const STR_LABEL_NAMES: [u32; 5] = [
    0x0046_5890,
    0x0046_58a0,
    0x0046_58b0,
    0x0046_58c0,
    0x0046_58d0,
];
const STR_MESSAGE: u32 = 0x0046_58e0;
const STR_HINT_OPTIONS: u32 = 0x0046_58f0;
const STR_QUICK_HELP: u32 = 0x0046_5900;
const STR_QUICK_HELP_BODY: u32 = 0x0046_5918;
const STR_HELP_CANCEL: u32 = 0x0045_fe40;
const STR_SEARCHING: u32 = 0x0046_5938;
const STR_CONFIRM_LEAVE: u32 = 0x0046_5958;
const LOBBY_START_QUICK_PLAY: u32 = 0x0025_ee20;
const LOBBY_CANCEL_QUICK_PLAY: u32 = 0x0025_eed8;
const LIST_BOX_GET_SELECTED: u32 = 0x0039_a738;
const QUICK_SET_OPTIONS_HINT: u32 = 0x001c_13e0;
const QUICK_SET_OPTIONS_ENABLED: u32 = 0x001c_17f8;
const QUICK_ON_OPTIONS_POPUP: u32 = 0x001c_1b88;
/// Widget virtual slots used by the quick-play popup.
const SLOT_LIST_ON: u32 = 0xc0;
const SLOT_ROW_ON: u32 = 0xc8;

pub fn quick_play_popup_ctor(c: &mut Cpu, this: u64, ui: u64, owner: u64) -> Result<u64, Unwound> {
    call(c, NETFE_CTOR, &[this, ui, owner])?;
    wr(c, this, state::KIND, 0x48);
    wr(c, this, state::VTABLE, QUICK_PLAY_VTABLE as u64);
    wr(c, this, quick::SEARCHING, 0);
    for offset in [0x720, 0x724, 0x728, 0x72c, 0x730] {
        wr(c, this, offset, 0);
    }
    for offset in (0x6f8..=0x71c).step_by(4) {
        wr(c, this, offset, 0);
    }
    Ok(this)
}

pub fn quick_play_popup_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, state::ENGINE);
    let name = call(c, STR_HASH, &[QUICK_PLAY_SCREEN as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, state::SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
        call(c, MEM_SET, &[CHALLENGE_STATS as u64, 0, 0x20])?;
    }
    Ok(())
}

/// The period of the counter a search runs, in frames of 60 Hz.
const QUICK_PLAY_PERIOD: u32 = 31;

/// The value the counter starts a period with: the update that finds it at 0 starts the next one.
fn quick_play_countdown(c: &mut Cpu) -> u64 {
    u64::from(ssx3_game_base::tick::ticks_from_frames60(c, QUICK_PLAY_PERIOD) - 1)
}

/// While a search runs, count `COUNTDOWN` down and start it again. Nothing else reads it.
pub fn quick_play_popup_update(c: &mut Cpu, this: u64) -> Flow {
    if rd(c, this, quick::SEARCHING) != 0 {
        let counter = rd(c, this, quick::COUNTDOWN);
        wr(c, this, quick::COUNTDOWN, counter.wrapping_sub(1));
        if counter == 0 {
            let start = quick_play_countdown(c);
            wr(c, this, quick::COUNTDOWN, start);
        }
    }
    call(c, NETFE_UPDATE, &[this])?;
    Ok(())
}

pub fn quick_play_popup_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let id = rd(c, widget, widget::NAME_HASH);
    widget_flag(c, widget, widget::SET_VISIBLE, 1)?;
    if name_is(c, id, STR_QUICK_START)? {
        wr(c, this, quick::BUTTON, widget);
        vcall(c, widget, widget::VTABLE, SLOT_ROW_ON, &[1])?;
        return Ok(());
    }
    for (index, name) in STR_OPTION_LIST_NAMES.into_iter().enumerate() {
        if name_is(c, id, name)? {
            call(c, NETFE_FILL_ON_OFF_LIST, &[this, widget, 1])?;
            vcall(c, widget, widget::VTABLE, SLOT_LIST_ON, &[1])?;
            wr(c, this, quick::OPTION_LISTS + 4 * index as u32, widget);
            return Ok(());
        }
    }
    for (index, name) in STR_OPTION_ROW_NAMES.into_iter().enumerate() {
        if name_is(c, id, name)? {
            vcall(c, widget, widget::VTABLE, SLOT_ROW_ON, &[1])?;
            wr(c, this, quick::OPTION_ROWS + 4 * index as u32, widget);
            return Ok(());
        }
    }
    for (index, name) in STR_LABEL_NAMES.into_iter().enumerate() {
        if name_is(c, id, name)? {
            wr(c, this, quick::LABELS + 4 * index as u32, widget);
            return Ok(());
        }
    }
    if name_is(c, id, STR_MESSAGE)? {
        wr(c, this, quick::MESSAGE, widget);
        widget_flag(c, widget, widget::SET_VISIBLE, 0)?;
    }
    Ok(())
}

pub fn quick_play_popup_set_options_hint_visible(c: &mut Cpu, this: u64, show: u64) -> Flow {
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    for name in [STR_TXT_OPTIONS, STR_HINT_OPTIONS] {
        let object = find_in_state(c, this, name)?;
        if object != 0 {
            vcall(
                c,
                object,
                widget::VTABLE,
                widget::SET_VISIBLE,
                &[show, object],
            )?;
        }
    }
    Ok(())
}

pub fn quick_play_popup_v25(c: &mut Cpu, _this: u64, help: u64) -> Flow {
    configure_help(
        c,
        help,
        STR_QUICK_HELP,
        STR_QUICK_HELP_BODY,
        &[
            (STR_HELP_CHANGE, 3),
            (STR_HELP_CANCEL, 4),
            (STR_HELP_SELECT, 0),
            (STR_HELP_PREVIOUS, 1),
        ],
    )
}

pub fn quick_play_popup_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    match action {
        5 => {
            if rd(c, this, quick::BUTTON) != widget {
                return Ok(());
            }
            if rd(c, this, quick::SEARCHING) != 0 {
                quick_play_show_searching(c, this)?;
                let searching = rd(c, this, quick::SEARCHING);
                call(c, QUICK_SET_OPTIONS_HINT, &[this, searching ^ 1])?;
                let lobby = gword(c, GP_LOBBY);
                call(c, LOBBY_CANCEL_QUICK_PLAY, &[lobby])?;
            } else {
                quick_play_start_search(c, this)?;
            }
        }
        6 => {
            let searching = rd(c, this, quick::SEARCHING);
            call(c, QUICK_SET_OPTIONS_HINT, &[this, searching ^ 1])?;
            if rd(c, this, quick::SEARCHING) != 0 {
                quick_play_show_searching(c, this)?;
                let lobby = gword(c, GP_LOBBY);
                call(c, LOBBY_CANCEL_QUICK_PLAY, &[lobby])?;
            } else {
                let owner = rd(c, this, challenge::OWNER);
                vcall(
                    c,
                    owner,
                    widget::VTABLE,
                    state::ON_CHILD_EVENT,
                    &[this, 0x14, owner],
                )?;
            }
        }
        7 => {
            if rd(c, this, quick::SEARCHING) == 0 {
                call(c, NETFE_ON_WIDGET_ACTION, &[this, widget, 7])?;
            }
        }
        _ => {
            call(c, NETFE_ON_WIDGET_ACTION, &[this, widget, action])?;
        }
    }
    Ok(())
}

/// The "searching" text on the message widget and the locked start button.
fn quick_play_show_searching(c: &mut Cpu, this: u64) -> Flow {
    let hash = call(c, STR_HASH, &[STR_SEARCHING as u64])?;
    let message = rd(c, this, quick::MESSAGE);
    call(c, SET_TEXT_ID, &[message, hash])?;
    let button = rd(c, this, quick::BUTTON);
    vcall(c, button, widget::VTABLE, widget::SET_STATIC, &[1, button])?;
    Ok(())
}

fn quick_play_start_search(c: &mut Cpu, this: u64) -> Flow {
    wr(c, this, quick::CANCELLED, 0);
    wr(c, this, quick::SEARCHING, 1);
    call(c, QUICK_SET_OPTIONS_HINT, &[this, 0])?;
    let app = gword(c, GP_APP);
    let handle = rd(c, app, 0x78);
    let stats = call(c, BE_GET_INTERFACE, &[handle, 7])?;
    let list = rd(c, this, quick::OPTION_LISTS);
    let selected = call(c, LIST_BOX_GET_SELECTED, &[list])?;
    c.sw(CHALLENGE_RANKED, (0 < selected) as u64);
    vcall(c, stats, 0x0c, 8, &[])?;
    let app = gword(c, GP_APP);
    let handle = rd(c, app, 0x78);
    let race = call(c, BE_GET_INTERFACE, &[handle, 0])?;
    call(c, BE_SET_NUM_AI, &[race, 0])?;
    for index in 0..5 {
        let list = rd(c, this, quick::OPTION_LISTS + 4 * index);
        let value = call(c, LIST_BOX_GET_SELECTED, &[list])?;
        wr(c, this, quick::SELECTED + 4 * index, value);
    }
    let lobby = gword(c, GP_LOBBY);
    let players = c.lb(at(this, 0x14));
    call(
        c,
        LOBBY_START_QUICK_PLAY,
        &[lobby, offset_of(this, quick::SELECTED), players],
    )?;
    let message = rd(c, this, quick::MESSAGE);
    vcall(
        c,
        message,
        widget::VTABLE,
        widget::SET_VISIBLE,
        &[1, message],
    )?;
    let hash = call(c, STR_HASH, &[STR_BTN_CANCEL as u64])?;
    let button = rd(c, this, quick::BUTTON);
    call(c, SET_TEXT_ID, &[button, hash])?;
    let start = quick_play_countdown(c);
    wr(c, this, quick::COUNTDOWN, start);
    call(c, QUICK_SET_OPTIONS_ENABLED, &[this, 1])?;
    Ok(())
}

pub fn quick_play_popup_v21() -> u32 {
    0x101
}

pub fn quick_play_popup_on_widget_notify(key: u64) -> u32 {
    if key == 9 { 0x100 } else { 0x101 }
}

pub fn quick_play_popup_set_options_enabled(c: &mut Cpu, this: u64, on: u64) -> Flow {
    for index in 0..15u32 {
        let object = rd(c, this, quick::OPTION_ROWS + 4 * index);
        vcall(c, object, widget::VTABLE, widget::SET_STATIC, &[on, object])?;
    }
    Ok(())
}

pub fn quick_play_popup_v31(
    c: &mut Cpu,
    this: u64,
    event: u64,
    param: u64,
) -> Result<u64, Unwound> {
    match event as u32 {
        0xe6 => wr(c, this, quick::CANCELLED, 1),
        0x10c | 0x112 => {
            let engine = rd(c, this, state::ENGINE);
            call(c, CLOSE_ALL_POPUPS, &[offset_of(engine, 0x18)])?;
            call(c, NETFE_SHOW_CHALLENGE_ERROR, &[this, event])?;
        }
        0xe7 => {
            if rd(c, this, quick::CANCELLED) == 0 {
                wr(c, this, quick::SEARCHING, 0);
                let owner = rd(c, this, challenge::OWNER);
                vcall(
                    c,
                    owner,
                    widget::VTABLE,
                    state::ON_CHILD_EVENT,
                    &[this, 0x14, owner],
                )?;
            } else {
                let popup = call(c, NETFE_GET_POPUP, &[this])?;
                wr(c, popup, 0xbc, 1);
                let sub = offset_of(popup, 0xbc);
                let hash = call(c, STR_HASH, &[STR_BTN_OK as u64])?;
                call(c, POPUP_SET_OPTION_TEXT_ID, &[sub, 0, hash])?;
                let hash = call(c, STR_HASH, &[STR_CONFIRM_LEAVE as u64])?;
                wr(c, popup, 0x150, 0x82f);
                wr(c, popup, 0xc4, hash);
                wr(c, popup, 0xc0, 3);
                wr(c, popup, 0x14c, 6);
                call(c, NETFE_SHOW_POPUP, &[this, popup])?;
            }
        }
        0xf3 => goto_new_state(
            c,
            this,
            0x6e4,
            CHAR_SELECT_NAME,
            0x100,
            ONLINE_CHAR_SELECT_CTOR,
        )?,
        0xef => {}
        _ => return call(c, NETFE_HANDLE_NET_EVENT, &[this, event, param]),
    }
    Ok(0)
}

pub fn quick_play_popup_on_child_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    event: u64,
) -> Result<u64, Unwound> {
    if rd(c, child, widget::ID) == 0x82f {
        call(c, QUICK_ON_OPTIONS_POPUP, &[this, child, event])
    } else {
        call(c, NETFE_ON_CHILD_EVENT, &[this, child, event])
    }
}

pub fn quick_play_popup_on_options_popup_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    event: u64,
) -> Result<u64, Unwound> {
    if event == 0xf || event == 0x14 {
        wr(c, this, quick::SEARCHING, 0);
        let message = rd(c, this, quick::MESSAGE);
        vcall(
            c,
            message,
            widget::VTABLE,
            widget::SET_VISIBLE,
            &[0, message],
        )?;
        let searching = rd(c, this, quick::SEARCHING);
        call(c, QUICK_SET_OPTIONS_HINT, &[this, searching ^ 1])?;
        let hash = call(c, STR_HASH, &[STR_BTN_OK as u64])?;
        let button = rd(c, this, quick::BUTTON);
        call(c, SET_TEXT_ID, &[button, hash])?;
        call(c, QUICK_SET_OPTIONS_ENABLED, &[this, 0])?;
    }
    call(c, NETFE_ON_CHILD_EVENT, &[this, child, event])
}

// ---------------------------------------------------------------------------------------------
// PS2_SONY_CODEC_INTERNAL_InitFrame.

const SHP_CREATE: u32 = 0x003b_2a68;
const SHP_FIND_INFO_DATA: u32 = 0x003b_3d40;
/// `RCMP_rcmp_sys.m_DefaultMemDir`.
const DEFAULT_MEM_DIR: u32 = 0x0050_9438;

pub fn sony_codec_init_frame(
    c: &mut Cpu,
    this: u64,
    width: u64,
    height: u64,
) -> Result<u64, Unwound> {
    wr(c, this, 0xc, 3);
    wr(c, this, 0x8, 3);
    wr(c, this, 0x0, 2);
    wr(c, this, 0x10, 0);
    let mem_dir = c.lw(DEFAULT_MEM_DIR);
    let shape = call(
        c,
        SHP_CREATE,
        &[width, height, 0x20, 0, 0, mem_dir, 0, 0xf0],
    )?;
    wr(c, this, 0x4, shape);
    let info = call(c, SHP_FIND_INFO_DATA, &[shape])?;
    c.sb(at(info, 4), 0x32);
    c.sb(at(info, 6), 0x30);
    c.sb(at(info, 5), 0x34);
    let columns = (width as u32) >> 4;
    let cells = (columns as i32).wrapping_mul(height as u32 as i32) as u32;
    let size = (cells >> 4) << 10;
    let shape = rd(c, this, 0x4);
    let data = if rd(c, shape, 0xc) & 0x1000 == 0 {
        offset_of(shape, 0x10)
    } else {
        let offset = rd(c, shape, 0x10);
        sx(at(shape, 0).wrapping_add(offset as u32))
    };
    call(c, MEM_SET, &[data, 0, sx(size)])?;
    let shape = rd(c, this, 0x4);
    c.sb(at(shape, 0), 5);
    Ok(this)
}

// ---------------------------------------------------------------------------------------------
// Adapters.

pub fn challenge_popup_ctor_a(c: &mut Cpu) {
    adapt(c, challenge_popup_ctor_a_entry)
}

fn challenge_popup_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    let owner = a.d(2);
    let name = a.d(3);
    Ok(Out::raw(challenge_popup_ctor(c, this, ui, owner, name)?))
}

pub fn challenge_popup_init_a(c: &mut Cpu) {
    adapt(c, challenge_popup_init_a_entry)
}

fn challenge_popup_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    challenge_popup_init(c, this)?;
    Ok(Out::VOID)
}

pub fn challenge_popup_v32_a(c: &mut Cpu) {
    adapt(c, challenge_popup_v32_a_entry)
}

fn challenge_popup_v32_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    challenge_popup_v32(c, this)?;
    Ok(Out::VOID)
}

pub fn challenge_popup_update_a(c: &mut Cpu) {
    adapt(c, challenge_popup_update_a_entry)
}

fn challenge_popup_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    challenge_popup_update(c, this)?;
    Ok(Out::VOID)
}

pub fn challenge_popup_on_widget_created_a(c: &mut Cpu) {
    adapt(c, challenge_popup_on_widget_created_a_entry)
}

fn challenge_popup_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    challenge_popup_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn challenge_popup_on_widget_action_a(c: &mut Cpu) {
    adapt(c, challenge_popup_on_widget_action_a_entry)
}

fn challenge_popup_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    challenge_popup_on_widget_action(c, this, widget, action)?;
    Ok(Out::VOID)
}

pub fn challenge_popup_on_child_event_a(c: &mut Cpu) {
    adapt(c, challenge_popup_on_child_event_a_entry)
}

fn challenge_popup_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    challenge_popup_on_child_event(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn challenge_popup_v33_a(c: &mut Cpu) {
    adapt(c, challenge_popup_v33_a_entry)
}

fn challenge_popup_v33_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    challenge_popup_v33(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn challenge_popup_transition_in_a(c: &mut Cpu) {
    adapt(c, challenge_popup_transition_in_a_entry)
}

fn challenge_popup_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let active = a.d(1);
    Ok(Out::raw(challenge_popup_transition_in(c, this, active)?))
}

pub fn challenge_popup_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, challenge_popup_on_widget_notify_a_entry)
}

fn challenge_popup_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let key = a.d(2);
    let value = challenge_popup_on_widget_notify(key);
    abi::set_ret(c, value);
    Ok(Out::VOID)
}

pub fn challenge_popup_v31_a(c: &mut Cpu) {
    adapt(c, challenge_popup_v31_a_entry)
}

fn challenge_popup_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let param = a.d(2);
    Ok(Out::raw(challenge_popup_v31(c, this, event, param)?))
}

pub fn challenge_popup_fill_text_a(c: &mut Cpu) {
    adapt(c, challenge_popup_fill_text_a_entry)
}

fn challenge_popup_fill_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let race = a.d(1);
    let screen = a.d(2);
    challenge_popup_fill_text(c, this, race, screen)?;
    Ok(Out::VOID)
}

pub fn challenge_popup_show_waiting_a(c: &mut Cpu) {
    adapt(c, challenge_popup_show_waiting_a_entry)
}

fn challenge_popup_show_waiting_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    challenge_popup_show_waiting(c, this)?;
    Ok(Out::VOID)
}

pub fn challenge_popup_show_accept_decline_a(c: &mut Cpu) {
    adapt(c, challenge_popup_show_accept_decline_a_entry)
}

fn challenge_popup_show_accept_decline_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    challenge_popup_show_accept_decline(c, this)?;
    Ok(Out::VOID)
}

pub fn challenge_popup_accept_a(c: &mut Cpu) {
    adapt(c, challenge_popup_accept_a_entry)
}

fn challenge_popup_accept_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    challenge_popup_accept(c, this)?;
    Ok(Out::VOID)
}

pub fn chat_room_ctor_a(c: &mut Cpu) {
    adapt(c, chat_room_ctor_a_entry)
}

fn chat_room_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    Ok(Out::raw(chat_room_ctor(c, this, ui)?))
}

pub fn chat_room_dtor_a(c: &mut Cpu) {
    adapt(c, chat_room_dtor_a_entry)
}

fn chat_room_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    chat_room_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

pub fn chat_room_init_a(c: &mut Cpu) {
    adapt(c, chat_room_init_a_entry)
}

fn chat_room_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    chat_room_init(c, this)?;
    Ok(Out::VOID)
}

pub fn chat_room_v32_a(c: &mut Cpu) {
    adapt(c, chat_room_v32_a_entry)
}

fn chat_room_v32_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    chat_room_v32(c, this)?;
    Ok(Out::VOID)
}

pub fn chat_room_update_a(c: &mut Cpu) {
    adapt(c, chat_room_update_a_entry)
}

fn chat_room_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    chat_room_update(c, this)?;
    Ok(Out::VOID)
}

pub fn chat_room_v25_a(c: &mut Cpu) {
    adapt(c, chat_room_v25_a_entry)
}

fn chat_room_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let help = a.d(1);
    chat_room_v25(c, this, help)?;
    Ok(Out::VOID)
}

pub fn chat_room_on_widget_created_a(c: &mut Cpu) {
    adapt(c, chat_room_on_widget_created_a_entry)
}

fn chat_room_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    chat_room_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn chat_room_on_widget_action_a(c: &mut Cpu) {
    adapt(c, chat_room_on_widget_action_a_entry)
}

fn chat_room_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    chat_room_on_widget_action(c, this, widget, action)?;
    Ok(Out::VOID)
}

pub fn chat_room_on_keyboard_done_a(c: &mut Cpu) {
    adapt(c, chat_room_on_keyboard_done_a_entry)
}

fn chat_room_on_keyboard_done_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    chat_room_on_keyboard_done(c, this)?;
    Ok(Out::VOID)
}

pub fn chat_room_transition_in_a(c: &mut Cpu) {
    adapt(c, chat_room_transition_in_a_entry)
}

fn chat_room_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let active = a.d(1);
    Ok(Out::raw(chat_room_transition_in(c, this, active)?))
}

pub fn chat_room_on_activate_a(c: &mut Cpu) {
    adapt(c, chat_room_on_activate_a_entry)
}

fn chat_room_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let active = a.d(1);
    chat_room_on_activate(c, this, active)?;
    Ok(Out::VOID)
}

pub fn chat_room_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, chat_room_on_widget_notify_a_entry)
}

fn chat_room_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let sender = a.d(1);
    let event = a.d(2);
    let value = a.d(3);
    Ok(Out::raw(chat_room_on_widget_notify(
        c, this, sender, event, value,
    )?))
}

pub fn chat_room_on_go_to_char_select_a(c: &mut Cpu) {
    adapt(c, chat_room_on_go_to_char_select_a_entry)
}

fn chat_room_on_go_to_char_select_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    chat_room_on_go_to_char_select(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn chat_room_on_go_to_char_select_2_a(c: &mut Cpu) {
    adapt(c, chat_room_on_go_to_char_select_2_a_entry)
}

fn chat_room_on_go_to_char_select_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    chat_room_on_go_to_char_select_2(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn chat_room_on_child_event_a(c: &mut Cpu) {
    adapt(c, chat_room_on_child_event_a_entry)
}

fn chat_room_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    chat_room_on_child_event(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn chat_room_handle_input_a(c: &mut Cpu) {
    adapt(c, chat_room_handle_input_a_entry)
}

fn chat_room_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(chat_room_handle_input(c, this, input)?))
}

pub fn chat_room_select_player_by_name_a(c: &mut Cpu) {
    adapt(c, chat_room_select_player_by_name_a_entry)
}

fn chat_room_select_player_by_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    chat_room_select_player_by_name(c, this, name)?;
    Ok(Out::VOID)
}

pub fn online_main_menu_init_a(c: &mut Cpu) {
    adapt(c, online_main_menu_init_a_entry)
}

fn online_main_menu_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    online_main_menu_init(c, this)?;
    Ok(Out::VOID)
}

pub fn online_main_menu_update_a(c: &mut Cpu) {
    adapt(c, online_main_menu_update_a_entry)
}

fn online_main_menu_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    online_main_menu_update(c, this)?;
    Ok(Out::VOID)
}

pub fn online_main_menu_on_widget_created_a(c: &mut Cpu) {
    adapt(c, online_main_menu_on_widget_created_a_entry)
}

fn online_main_menu_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    online_main_menu_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn online_main_menu_v25_a(c: &mut Cpu) {
    adapt(c, online_main_menu_v25_a_entry)
}

fn online_main_menu_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let help = a.d(1);
    online_main_menu_v25(c, this, help)?;
    Ok(Out::VOID)
}

pub fn online_main_menu_on_widget_action_a(c: &mut Cpu) {
    adapt(c, online_main_menu_on_widget_action_a_entry)
}

fn online_main_menu_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    online_main_menu_on_widget_action(c, this, widget, action)?;
    Ok(Out::VOID)
}

pub fn online_main_menu_on_leave_popup_event_a(c: &mut Cpu) {
    adapt(c, online_main_menu_on_leave_popup_event_a_entry)
}

fn online_main_menu_on_leave_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    online_main_menu_on_leave_popup_event(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn online_main_menu_on_child_event_ignore_confirm_a(c: &mut Cpu) {
    adapt(c, online_main_menu_on_child_event_ignore_confirm_a_entry)
}

fn online_main_menu_on_child_event_ignore_confirm_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    online_main_menu_on_child_event_ignore_confirm(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn online_main_menu_on_disconnect_popup_event_a(c: &mut Cpu) {
    adapt(c, online_main_menu_on_disconnect_popup_event_a_entry)
}

fn online_main_menu_on_disconnect_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    online_main_menu_on_disconnect_popup_event(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn online_main_menu_on_child_event_a(c: &mut Cpu) {
    adapt(c, online_main_menu_on_child_event_a_entry)
}

fn online_main_menu_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    online_main_menu_on_child_event(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn online_main_menu_v31_a(c: &mut Cpu) {
    adapt(c, online_main_menu_v31_a_entry)
}

fn online_main_menu_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let param = a.d(2);
    Ok(Out::raw(online_main_menu_v31(c, this, event, param)?))
}

pub fn quick_play_popup_ctor_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_ctor_a_entry)
}

fn quick_play_popup_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    let owner = a.d(2);
    Ok(Out::raw(quick_play_popup_ctor(c, this, ui, owner)?))
}

pub fn quick_play_popup_init_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_init_a_entry)
}

fn quick_play_popup_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    quick_play_popup_init(c, this)?;
    Ok(Out::VOID)
}

pub fn quick_play_popup_update_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_update_a_entry)
}

fn quick_play_popup_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    quick_play_popup_update(c, this)?;
    Ok(Out::VOID)
}

pub fn quick_play_popup_on_widget_created_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_on_widget_created_a_entry)
}

fn quick_play_popup_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    quick_play_popup_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn quick_play_popup_set_options_hint_visible_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_set_options_hint_visible_a_entry)
}

fn quick_play_popup_set_options_hint_visible_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let show = a.d(1);
    quick_play_popup_set_options_hint_visible(c, this, show)?;
    Ok(Out::VOID)
}

pub fn quick_play_popup_v25_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_v25_a_entry)
}

fn quick_play_popup_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let help = a.d(1);
    quick_play_popup_v25(c, this, help)?;
    Ok(Out::VOID)
}

pub fn quick_play_popup_on_widget_action_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_on_widget_action_a_entry)
}

fn quick_play_popup_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    quick_play_popup_on_widget_action(c, this, widget, action)?;
    Ok(Out::VOID)
}

pub fn quick_play_popup_v21_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_v21_a_entry)
}

fn quick_play_popup_v21_a_entry(c: &mut Cpu, _: &Args) -> Done {
    let value = quick_play_popup_v21();
    abi::set_ret(c, value);
    Ok(Out::VOID)
}

pub fn quick_play_popup_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_on_widget_notify_a_entry)
}

fn quick_play_popup_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let key = a.d(2);
    let value = quick_play_popup_on_widget_notify(key);
    abi::set_ret(c, value);
    Ok(Out::VOID)
}

pub fn quick_play_popup_set_options_enabled_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_set_options_enabled_a_entry)
}

fn quick_play_popup_set_options_enabled_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let on = a.d(1);
    quick_play_popup_set_options_enabled(c, this, on)?;
    Ok(Out::VOID)
}

pub fn quick_play_popup_v31_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_v31_a_entry)
}

fn quick_play_popup_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let param = a.d(2);
    Ok(Out::raw(quick_play_popup_v31(c, this, event, param)?))
}

pub fn quick_play_popup_on_child_event_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_on_child_event_a_entry)
}

fn quick_play_popup_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(quick_play_popup_on_child_event(
        c, this, child, event,
    )?))
}

pub fn quick_play_popup_on_options_popup_event_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_on_options_popup_event_a_entry)
}

fn quick_play_popup_on_options_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(quick_play_popup_on_options_popup_event(
        c, this, child, event,
    )?))
}

pub fn sony_codec_init_frame_a(c: &mut Cpu) {
    adapt(c, sony_codec_init_frame_a_entry)
}

fn sony_codec_init_frame_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let width = a.d(1);
    let height = a.d(2);
    Ok(Out::raw(sony_codec_init_frame(c, this, width, height)?))
}

/// The adapters with a passing boundary test; the orchestrator registers further entries of
/// `CANDIDATES` after qualification.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_fe08,
        challenge_popup_ctor_a,
        "cFEStateChallengeReceivedPopup_ctor",
    ),
    (
        0x001a_fe68,
        challenge_popup_init_a,
        "cFEStateChallengeReceivedPopup_Init",
    ),
    (
        0x001b_00b8,
        challenge_popup_v32_a,
        "cFEStateChallengeReceivedPopup_v32",
    ),
    (
        0x001b_0130,
        challenge_popup_update_a,
        "cFEStateChallengeReceivedPopup_Update",
    ),
    (
        0x001b_0538,
        challenge_popup_on_widget_action_a,
        "cFEStateChallengeReceivedPopup_OnWidgetAction",
    ),
    (
        0x001b_05e0,
        challenge_popup_on_child_event_a,
        "cFEStateChallengeReceivedPopup_OnChildEvent",
    ),
    (
        0x001b_0628,
        challenge_popup_v33_a,
        "cFEStateChallengeReceivedPopup_v33",
    ),
    (
        0x001b_0670,
        challenge_popup_transition_in_a,
        "cFEStateChallengeReceivedPopup_TransitionIn",
    ),
    (
        0x001b_06e0,
        challenge_popup_on_widget_notify_a,
        "cFEStateChallengeReceivedPopup_OnWidgetNotify",
    ),
    (
        0x001b_0708,
        challenge_popup_v31_a,
        "cFEStateChallengeReceivedPopup_v31",
    ),
    (
        0x001b_0c08,
        challenge_popup_show_waiting_a,
        "cFEStateChallengeReceivedPopup_ShowWaiting",
    ),
    (
        0x001b_0d30,
        challenge_popup_show_accept_decline_a,
        "cFEStateChallengeReceivedPopup_ShowAcceptDecline",
    ),
    (
        0x001b_0e10,
        challenge_popup_accept_a,
        "cFEStateChallengeReceivedPopup_Accept",
    ),
    (0x001b_1f88, chat_room_ctor_a, "cFEStateChatRoom_ctor"),
    (0x001b_2048, chat_room_dtor_a, "cFEStateChatRoom_dtor"),
    (0x001b_2070, chat_room_init_a, "cFEStateChatRoom_Init"),
    (0x001b_22a0, chat_room_v32_a, "cFEStateChatRoom_v32"),
    (0x001b_2320, chat_room_update_a, "cFEStateChatRoom_Update"),
    (0x001b_2da0, chat_room_v25_a, "cFEStateChatRoom_v25"),
    (
        0x001b_2378,
        chat_room_refresh_player_list_a,
        "cFEStateChatRoom_RefreshPlayerList",
    ),
    (
        0x001b_27b0,
        chat_room_show_player_info_a,
        "cFEStateChatRoom_ShowPlayerInfo",
    ),
    (
        0x001b_2cd0,
        chat_room_add_chat_line_a,
        "cFEStateChatRoom_AddChatLine",
    ),
    (
        0x001b_35b0,
        chat_room_on_buddy_action_event_a,
        "cFEStateChatRoom_OnBuddyActionEvent",
    ),
    (0x001b_3a30, chat_room_v31_a, "cFEStateChatRoom_v31"),
    (
        0x001b_3bf0,
        chat_room_update_player_quality_a,
        "cFEStateChatRoom_UpdatePlayerQuality",
    ),
    (
        0x001b_3d20,
        chat_room_highlight_player_a,
        "cFEStateChatRoom_HighlightPlayer",
    ),
    (
        0x001b_2eb8,
        chat_room_on_widget_created_a,
        "cFEStateChatRoom_OnWidgetCreated",
    ),
    (
        0x001b_31a0,
        chat_room_on_widget_action_a,
        "cFEStateChatRoom_OnWidgetAction",
    ),
    (
        0x001b_33d8,
        chat_room_on_keyboard_done_a,
        "cFEStateChatRoom_OnKeyboardDone",
    ),
    (
        0x001b_3490,
        chat_room_transition_in_a,
        "cFEStateChatRoom_TransitionIn",
    ),
    (
        0x001b_3528,
        chat_room_on_activate_a,
        "cFEStateChatRoom_OnActivate",
    ),
    (
        0x001b_3568,
        chat_room_on_widget_notify_a,
        "cFEStateChatRoom_OnWidgetNotify",
    ),
    (
        0x001b_3760,
        chat_room_on_go_to_char_select_a,
        "cFEStateChatRoom_OnGoToCharSelectEvent",
    ),
    (
        0x001b_37d8,
        chat_room_on_go_to_char_select_2_a,
        "cFEStateChatRoom_OnGoToCharSelectEvent_2",
    ),
    (
        0x001b_3850,
        chat_room_on_child_event_a,
        "cFEStateChatRoom_OnChildEvent",
    ),
    (
        0x001b_38d0,
        chat_room_handle_input_a,
        "cFEStateChatRoom_HandleInput",
    ),
    (
        0x001b_3978,
        chat_room_select_player_by_name_a,
        "cFEStateChatRoom_SelectPlayerByName",
    ),
    (
        0x001b_fbf8,
        online_main_menu_init_a,
        "cFEStateOnlineMainMenu_Init",
    ),
    (
        0x001b_fca0,
        online_main_menu_update_a,
        "cFEStateOnlineMainMenu_Update",
    ),
    (
        0x001b_fcc0,
        online_main_menu_on_widget_created_a,
        "cFEStateOnlineMainMenu_OnWidgetCreated",
    ),
    (
        0x001b_fd98,
        online_main_menu_v25_a,
        "cFEStateOnlineMainMenu_v25",
    ),
    (
        0x001b_fe70,
        online_main_menu_on_widget_action_a,
        "cFEStateOnlineMainMenu_OnWidgetAction",
    ),
    (
        0x001c_0138,
        online_main_menu_on_leave_popup_event_a,
        "cFEStateOnlineMainMenu_OnLeavePopupEvent",
    ),
    (
        0x001c_0218,
        online_main_menu_on_child_event_ignore_confirm_a,
        "cFEStateOnlineMainMenu_OnChildEventIgnoreConfirm",
    ),
    (
        0x001c_0240,
        online_main_menu_on_disconnect_popup_event_a,
        "cFEStateOnlineMainMenu_OnDisconnectPopupEvent",
    ),
    (
        0x001c_02f8,
        online_main_menu_on_child_event_a,
        "cFEStateOnlineMainMenu_OnChildEvent",
    ),
    (
        0x001c_0358,
        online_main_menu_v31_a,
        "cFEStateOnlineMainMenu_v31",
    ),
    (
        0x001c_0f40,
        quick_play_popup_ctor_a,
        "cFEStateNetQuickPlayPopup_ctor",
    ),
    (
        0x001c_0fc0,
        quick_play_popup_init_a,
        "cFEStateNetQuickPlayPopup_Init",
    ),
    (
        0x001c_1038,
        quick_play_popup_update_a,
        "cFEStateNetQuickPlayPopup_Update",
    ),
    (
        0x001c_1080,
        quick_play_popup_on_widget_created_a,
        "cFEStateNetQuickPlayPopup_OnWidgetCreated",
    ),
    (
        0x001c_13e0,
        quick_play_popup_set_options_hint_visible_a,
        "cFEStateNetQuickPlayPopup_SetOptionsHintVisible",
    ),
    (
        0x001c_1488,
        quick_play_popup_v25_a,
        "cFEStateNetQuickPlayPopup_v25",
    ),
    (
        0x001c_1560,
        quick_play_popup_on_widget_action_a,
        "cFEStateNetQuickPlayPopup_OnWidgetAction",
    ),
    (
        0x001c_17d8,
        quick_play_popup_v21_a,
        "cFEStateNetQuickPlayPopup_v21",
    ),
    (
        0x001c_17e0,
        quick_play_popup_on_widget_notify_a,
        "cFEStateNetQuickPlayPopup_OnWidgetNotify",
    ),
    (
        0x001c_17f8,
        quick_play_popup_set_options_enabled_a,
        "cFEStateNetQuickPlayPopup_SetOptionsEnabled",
    ),
    (
        0x001c_19c8,
        quick_play_popup_v31_a,
        "cFEStateNetQuickPlayPopup_v31",
    ),
    (
        0x001c_1b48,
        quick_play_popup_on_child_event_a,
        "cFEStateNetQuickPlayPopup_OnChildEvent",
    ),
    (
        0x001c_1b88,
        quick_play_popup_on_options_popup_event_a,
        "cFEStateNetQuickPlayPopup_OnOptionsPopupEvent",
    ),
    (
        0x003b_07f8,
        sony_codec_init_frame_a,
        "PS2_SONY_CODEC_INTERNAL_InitFrame",
    ),
    (
        0x001b0150,
        challenge_popup_on_widget_created_a,
        "cFEStateChallengeReceivedPopup_OnWidgetCreated",
    ),
    (
        0x001b0850,
        challenge_popup_fill_text_a,
        "cFEStateChallengeReceivedPopup_FillChallengeText",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
/// `challenge_popup_on_widget_created_a` and `challenge_popup_fill_text_a` run their sprintf +
/// `UIText_SetString` arm against the real producers (the boundary tests compose the real
/// `sprintf` and SetString chain on the old side).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (
        0x001a_fe08,
        challenge_popup_ctor_a,
        "cFEStateChallengeReceivedPopup_ctor",
    ),
    (
        0x001a_fe68,
        challenge_popup_init_a,
        "cFEStateChallengeReceivedPopup_Init",
    ),
    (
        0x001b_00b8,
        challenge_popup_v32_a,
        "cFEStateChallengeReceivedPopup_v32",
    ),
    (
        0x001b_0130,
        challenge_popup_update_a,
        "cFEStateChallengeReceivedPopup_Update",
    ),
    (
        0x001b_0150,
        challenge_popup_on_widget_created_a,
        "cFEStateChallengeReceivedPopup_OnWidgetCreated",
    ),
    (
        0x001b_0850,
        challenge_popup_fill_text_a,
        "cFEStateChallengeReceivedPopup_FillChallengeText",
    ),
    (
        0x001b_0538,
        challenge_popup_on_widget_action_a,
        "cFEStateChallengeReceivedPopup_OnWidgetAction",
    ),
    (
        0x001b_05e0,
        challenge_popup_on_child_event_a,
        "cFEStateChallengeReceivedPopup_OnChildEvent",
    ),
    (
        0x001b_0628,
        challenge_popup_v33_a,
        "cFEStateChallengeReceivedPopup_v33",
    ),
    (
        0x001b_0670,
        challenge_popup_transition_in_a,
        "cFEStateChallengeReceivedPopup_TransitionIn",
    ),
    (
        0x001b_06e0,
        challenge_popup_on_widget_notify_a,
        "cFEStateChallengeReceivedPopup_OnWidgetNotify",
    ),
    (
        0x001b_0708,
        challenge_popup_v31_a,
        "cFEStateChallengeReceivedPopup_v31",
    ),
    (
        0x001b_0c08,
        challenge_popup_show_waiting_a,
        "cFEStateChallengeReceivedPopup_ShowWaiting",
    ),
    (
        0x001b_0d30,
        challenge_popup_show_accept_decline_a,
        "cFEStateChallengeReceivedPopup_ShowAcceptDecline",
    ),
    (
        0x001b_0e10,
        challenge_popup_accept_a,
        "cFEStateChallengeReceivedPopup_Accept",
    ),
    (0x001b_1f88, chat_room_ctor_a, "cFEStateChatRoom_ctor"),
    (0x001b_2048, chat_room_dtor_a, "cFEStateChatRoom_dtor"),
    (0x001b_2070, chat_room_init_a, "cFEStateChatRoom_Init"),
    (0x001b_22a0, chat_room_v32_a, "cFEStateChatRoom_v32"),
    (0x001b_2320, chat_room_update_a, "cFEStateChatRoom_Update"),
    (0x001b_2da0, chat_room_v25_a, "cFEStateChatRoom_v25"),
    (
        0x001b_2eb8,
        chat_room_on_widget_created_a,
        "cFEStateChatRoom_OnWidgetCreated",
    ),
    (
        0x001b_31a0,
        chat_room_on_widget_action_a,
        "cFEStateChatRoom_OnWidgetAction",
    ),
    (
        0x001b_33d8,
        chat_room_on_keyboard_done_a,
        "cFEStateChatRoom_OnKeyboardDone",
    ),
    (
        0x001b_3490,
        chat_room_transition_in_a,
        "cFEStateChatRoom_TransitionIn",
    ),
    (
        0x001b_3528,
        chat_room_on_activate_a,
        "cFEStateChatRoom_OnActivate",
    ),
    (
        0x001b_3568,
        chat_room_on_widget_notify_a,
        "cFEStateChatRoom_OnWidgetNotify",
    ),
    (
        0x001b_3760,
        chat_room_on_go_to_char_select_a,
        "cFEStateChatRoom_OnGoToCharSelectEvent",
    ),
    (
        0x001b_37d8,
        chat_room_on_go_to_char_select_2_a,
        "cFEStateChatRoom_OnGoToCharSelectEvent_2",
    ),
    (
        0x001b_3850,
        chat_room_on_child_event_a,
        "cFEStateChatRoom_OnChildEvent",
    ),
    (
        0x001b_38d0,
        chat_room_handle_input_a,
        "cFEStateChatRoom_HandleInput",
    ),
    (
        0x001b_3978,
        chat_room_select_player_by_name_a,
        "cFEStateChatRoom_SelectPlayerByName",
    ),
    (
        0x001b_fbf8,
        online_main_menu_init_a,
        "cFEStateOnlineMainMenu_Init",
    ),
    (
        0x001b_fca0,
        online_main_menu_update_a,
        "cFEStateOnlineMainMenu_Update",
    ),
    (
        0x001b_fcc0,
        online_main_menu_on_widget_created_a,
        "cFEStateOnlineMainMenu_OnWidgetCreated",
    ),
    (
        0x001b_fd98,
        online_main_menu_v25_a,
        "cFEStateOnlineMainMenu_v25",
    ),
    (
        0x001b_fe70,
        online_main_menu_on_widget_action_a,
        "cFEStateOnlineMainMenu_OnWidgetAction",
    ),
    (
        0x001c_0138,
        online_main_menu_on_leave_popup_event_a,
        "cFEStateOnlineMainMenu_OnLeavePopupEvent",
    ),
    (
        0x001c_0218,
        online_main_menu_on_child_event_ignore_confirm_a,
        "cFEStateOnlineMainMenu_OnChildEventIgnoreConfirm",
    ),
    (
        0x001c_0240,
        online_main_menu_on_disconnect_popup_event_a,
        "cFEStateOnlineMainMenu_OnDisconnectPopupEvent",
    ),
    (
        0x001c_02f8,
        online_main_menu_on_child_event_a,
        "cFEStateOnlineMainMenu_OnChildEvent",
    ),
    (
        0x001c_0358,
        online_main_menu_v31_a,
        "cFEStateOnlineMainMenu_v31",
    ),
    (
        0x001c_0f40,
        quick_play_popup_ctor_a,
        "cFEStateNetQuickPlayPopup_ctor",
    ),
    (
        0x001c_0fc0,
        quick_play_popup_init_a,
        "cFEStateNetQuickPlayPopup_Init",
    ),
    (
        0x001c_1038,
        quick_play_popup_update_a,
        "cFEStateNetQuickPlayPopup_Update",
    ),
    (
        0x001c_1080,
        quick_play_popup_on_widget_created_a,
        "cFEStateNetQuickPlayPopup_OnWidgetCreated",
    ),
    (
        0x001c_13e0,
        quick_play_popup_set_options_hint_visible_a,
        "cFEStateNetQuickPlayPopup_SetOptionsHintVisible",
    ),
    (
        0x001c_1488,
        quick_play_popup_v25_a,
        "cFEStateNetQuickPlayPopup_v25",
    ),
    (
        0x001c_1560,
        quick_play_popup_on_widget_action_a,
        "cFEStateNetQuickPlayPopup_OnWidgetAction",
    ),
    (
        0x001c_17d8,
        quick_play_popup_v21_a,
        "cFEStateNetQuickPlayPopup_v21",
    ),
    (
        0x001c_17e0,
        quick_play_popup_on_widget_notify_a,
        "cFEStateNetQuickPlayPopup_OnWidgetNotify",
    ),
    (
        0x001c_17f8,
        quick_play_popup_set_options_enabled_a,
        "cFEStateNetQuickPlayPopup_SetOptionsEnabled",
    ),
    (
        0x001c_19c8,
        quick_play_popup_v31_a,
        "cFEStateNetQuickPlayPopup_v31",
    ),
    (
        0x001c_1b48,
        quick_play_popup_on_child_event_a,
        "cFEStateNetQuickPlayPopup_OnChildEvent",
    ),
    (
        0x001c_1b88,
        quick_play_popup_on_options_popup_event_a,
        "cFEStateNetQuickPlayPopup_OnOptionsPopupEvent",
    ),
    (
        0x003b_07f8,
        sony_codec_init_frame_a,
        "PS2_SONY_CODEC_INTERNAL_InitFrame",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    // This module's private data range, gate word and magic (assignments.json, writer 5).
    const DATA: u32 = 0x0110_0000;
    const GATE: u32 = 0x0110_f000;
    const MAGIC: u32 = 0x4e31_3505;
    const THIS: u32 = DATA;
    const ENGINE: u32 = DATA + 0x0800;
    const FACTORY: u32 = DATA + 0x0900;
    const FACTORY_VT: u32 = DATA + 0x0a00;
    const SCREEN: u32 = DATA + 0x0b00;
    const CUSTOM: u32 = DATA + 0x0c00;
    const STACK: u32 = DATA + 0x0d00;
    const LOBBY: u32 = DATA + 0x0e00;
    const NAME_A: u32 = DATA + 0x1000;
    const NAME_B: u32 = DATA + 0x1040;
    const BUDDY: u32 = DATA + 0x1100;
    const APP: u32 = DATA + 0x1200;
    const HANDLE: u32 = DATA + 0x1300;
    const TICK: u32 = DATA + 0x1400;
    const USER: u32 = DATA + 0x1500;
    const OWNER: u32 = DATA + 0x1600;
    const OWNER_VT: u32 = DATA + 0x1700;
    const POPUP: u32 = DATA + 0x1900;
    const HELP: u32 = DATA + 0x1b00;
    const WIDGETS: u32 = DATA + 0x2000;
    const WIDGET_VT: u32 = DATA + 0x3000;
    const STATE_VT: u32 = DATA + 0x3200;
    const IFACE: u32 = DATA + 0x3400;
    const IFACE_VT: u32 = DATA + 0x3500;
    const INPUT: u32 = DATA + 0x3700;
    const KEYBOARD: u32 = DATA + 0x3800;
    const ANSWERS: u32 = DATA + 0x4000;
    const JOURNAL: u32 = DATA + 0x4400;
    const COUNT: u32 = DATA + 0x5404;
    const UNWIND_AT: u32 = DATA + 0x5408;
    const SEED: u32 = DATA + 0x540c;
    const RESULT: u32 = DATA + 0x5410;
    /// Every virtual slot of the fixture's tables points at this hooked, otherwise unused target.
    const VIRT: u32 = 0x0020_0ac0;
    const SPRINTF: u32 = 0x0041_7828;
    /// Non-zero: the old body's private `sprintf` + `UIText_SetString` run for real (the text
    /// producers composed on the old side) and the heap calls answer from `TEXT_BUF`.
    const REAL_TEXT: u32 = DATA + 0x5414;
    /// Non-zero while the real `sprintf` runs: the libc helpers it calls are real too.
    const IN_LIBC: u32 = DATA + 0x5418;
    const TEXT_BUF: u32 = DATA + 0x6000;
    const ALLOCATE_TEXT: u32 = 0x0031_7e30;
    const FREE_TEXT_OBJECT: u32 = 0x003a_0b38;
    const COUNT_TEXT_LINES: u32 = 0x003a_0b90;

    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 16)
    }

    fn private_stack(pointer: u64) -> bool {
        (difftest::SP - 0x1000..difftest::SP).contains(&(pointer as u32))
    }

    /// The private `sprintf` + `StrHash` of the old body disappear (the typed side hashes the
    /// formatted name natively); everything else is compared.
    fn map(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let target = call[0] as u32;
        if target == SPRINTF || (target == STR_HASH && private_stack(call[1])) {
            return fakes::Map::Drop(0);
        }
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
            fake_00144d98,
            s01,
            OVERRIDE_00144D98,
            f_00144d98__generated,
            0x0014_4d98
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
            fake_00194a60,
            s02,
            OVERRIDE_00194A60,
            f_00194a60__generated,
            0x0019_4a60
        ),
        (
            fake_001a8500,
            s03,
            OVERRIDE_001A8500,
            f_001a8500__generated,
            0x001a_8500
        ),
        (
            fake_001a85d0,
            s03,
            OVERRIDE_001A85D0,
            f_001a85d0__generated,
            0x001a_85d0
        ),
        (
            fake_001a8770,
            s03,
            OVERRIDE_001A8770,
            f_001a8770__generated,
            0x001a_8770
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
            fake_001a8a40,
            s03,
            OVERRIDE_001A8A40,
            f_001a8a40__generated,
            0x001a_8a40
        ),
        (
            fake_001a8e40,
            s03,
            OVERRIDE_001A8E40,
            f_001a8e40__generated,
            0x001a_8e40
        ),
        (
            fake_001a9150,
            s03,
            OVERRIDE_001A9150,
            f_001a9150__generated,
            0x001a_9150
        ),
        (
            fake_001a97b8,
            s03,
            OVERRIDE_001A97B8,
            f_001a97b8__generated,
            0x001a_97b8
        ),
        (
            fake_001a9890,
            s03,
            OVERRIDE_001A9890,
            f_001a9890__generated,
            0x001a_9890
        ),
        (
            fake_001a98b0,
            s03,
            OVERRIDE_001A98B0,
            f_001a98b0__generated,
            0x001a_98b0
        ),
        (
            fake_001a9930,
            s03,
            OVERRIDE_001A9930,
            f_001a9930__generated,
            0x001a_9930
        ),
        (
            fake_001a9ab8,
            s03,
            OVERRIDE_001A9AB8,
            f_001a9ab8__generated,
            0x001a_9ab8
        ),
        (
            fake_001a9b58,
            s03,
            OVERRIDE_001A9B58,
            f_001a9b58__generated,
            0x001a_9b58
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
            fake_001ab108,
            s03,
            OVERRIDE_001AB108,
            f_001ab108__generated,
            0x001a_b108
        ),
        (
            fake_001ab178,
            s03,
            OVERRIDE_001AB178,
            f_001ab178__generated,
            0x001a_b178
        ),
        (
            fake_001ab370,
            s03,
            OVERRIDE_001AB370,
            f_001ab370__generated,
            0x001a_b370
        ),
        (
            fake_001af930,
            s03,
            OVERRIDE_001AF930,
            f_001af930__generated,
            0x001a_f930
        ),
        (
            fake_001afa60,
            s03,
            OVERRIDE_001AFA60,
            f_001afa60__generated,
            0x001a_fa60
        ),
        (
            fake_001afd88,
            s03,
            OVERRIDE_001AFD88,
            f_001afd88__generated,
            0x001a_fd88
        ),
        (
            fake_001b0850,
            s03,
            OVERRIDE_001B0850,
            f_001b0850__generated,
            0x001b_0850
        ),
        (
            fake_001b0c08,
            s03,
            OVERRIDE_001B0C08,
            f_001b0c08__generated,
            0x001b_0c08
        ),
        (
            fake_001b0e10,
            s03,
            OVERRIDE_001B0E10,
            f_001b0e10__generated,
            0x001b_0e10
        ),
        (
            fake_001b0f60,
            s03,
            OVERRIDE_001B0F60,
            f_001b0f60__generated,
            0x001b_0f60
        ),
        (
            fake_001b2378,
            s03,
            OVERRIDE_001B2378,
            f_001b2378__generated,
            0x001b_2378
        ),
        (
            fake_001b33d8,
            s03,
            OVERRIDE_001B33D8,
            f_001b33d8__generated,
            0x001b_33d8
        ),
        (
            fake_001b35b0,
            s03,
            OVERRIDE_001B35B0,
            f_001b35b0__generated,
            0x001b_35b0
        ),
        (
            fake_001b3760,
            s03,
            OVERRIDE_001B3760,
            f_001b3760__generated,
            0x001b_3760
        ),
        (
            fake_001b37d8,
            s03,
            OVERRIDE_001B37D8,
            f_001b37d8__generated,
            0x001b_37d8
        ),
        (
            fake_001b3978,
            s03,
            OVERRIDE_001B3978,
            f_001b3978__generated,
            0x001b_3978
        ),
        (
            fake_001b3bf0,
            s03,
            OVERRIDE_001B3BF0,
            f_001b3bf0__generated,
            0x001b_3bf0
        ),
        (
            fake_001b3d20,
            s03,
            OVERRIDE_001B3D20,
            f_001b3d20__generated,
            0x001b_3d20
        ),
        (
            fake_001b6ed0,
            s03,
            OVERRIDE_001B6ED0,
            f_001b6ed0__generated,
            0x001b_6ed0
        ),
        (
            fake_001bcb58,
            s03,
            OVERRIDE_001BCB58,
            f_001bcb58__generated,
            0x001b_cb58
        ),
        (
            fake_001c0138,
            s03,
            OVERRIDE_001C0138,
            f_001c0138__generated,
            0x001c_0138
        ),
        (
            fake_001c0240,
            s03,
            OVERRIDE_001C0240,
            f_001c0240__generated,
            0x001c_0240
        ),
        (
            fake_001c0f40,
            s03,
            OVERRIDE_001C0F40,
            f_001c0f40__generated,
            0x001c_0f40
        ),
        (
            fake_001c13e0,
            s03,
            OVERRIDE_001C13E0,
            f_001c13e0__generated,
            0x001c_13e0
        ),
        (
            fake_001c17f8,
            s03,
            OVERRIDE_001C17F8,
            f_001c17f8__generated,
            0x001c_17f8
        ),
        (
            fake_001c1b88,
            s03,
            OVERRIDE_001C1B88,
            f_001c1b88__generated,
            0x001c_1b88
        ),
        (
            fake_001c1c50,
            s03,
            OVERRIDE_001C1C50,
            f_001c1c50__generated,
            0x001c_1c50
        ),
        (
            fake_001c2d18,
            s03,
            OVERRIDE_001C2D18,
            f_001c2d18__generated,
            0x001c_2d18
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
            fake_001ce468,
            s04,
            OVERRIDE_001CE468,
            f_001ce468__generated,
            0x001c_e468
        ),
        (
            fake_001da510,
            s04,
            OVERRIDE_001DA510,
            f_001da510__generated,
            0x001d_a510
        ),
        (
            fake_001da528,
            s04,
            OVERRIDE_001DA528,
            f_001da528__generated,
            0x001d_a528
        ),
        (
            fake_001da530,
            s04,
            OVERRIDE_001DA530,
            f_001da530__generated,
            0x001d_a530
        ),
        (
            fake_00256c50,
            s06,
            OVERRIDE_00256C50,
            f_00256c50__generated,
            0x0025_6c50
        ),
        (
            fake_002591b8,
            s06,
            OVERRIDE_002591B8,
            f_002591b8__generated,
            0x0025_91b8
        ),
        (
            fake_002591d0,
            s06,
            OVERRIDE_002591D0,
            f_002591d0__generated,
            0x0025_91d0
        ),
        (
            fake_0025aae0,
            s06,
            OVERRIDE_0025AAE0,
            f_0025aae0__generated,
            0x0025_aae0
        ),
        (
            fake_0025b800,
            s06,
            OVERRIDE_0025B800,
            f_0025b800__generated,
            0x0025_b800
        ),
        (
            fake_0025d800,
            s06,
            OVERRIDE_0025D800,
            f_0025d800__generated,
            0x0025_d800
        ),
        (
            fake_0025da90,
            s06,
            OVERRIDE_0025DA90,
            f_0025da90__generated,
            0x0025_da90
        ),
        (
            fake_0025e6d0,
            s06,
            OVERRIDE_0025E6D0,
            f_0025e6d0__generated,
            0x0025_e6d0
        ),
        (
            fake_0025ee20,
            s06,
            OVERRIDE_0025EE20,
            f_0025ee20__generated,
            0x0025_ee20
        ),
        (
            fake_0025eed8,
            s06,
            OVERRIDE_0025EED8,
            f_0025eed8__generated,
            0x0025_eed8
        ),
        (
            fake_0025f1b0,
            s06,
            OVERRIDE_0025F1B0,
            f_0025f1b0__generated,
            0x0025_f1b0
        ),
        (
            fake_0025f1e0,
            s06,
            OVERRIDE_0025F1E0,
            f_0025f1e0__generated,
            0x0025_f1e0
        ),
        (
            fake_0025f248,
            s06,
            OVERRIDE_0025F248,
            f_0025f248__generated,
            0x0025_f248
        ),
        (
            fake_0025f740,
            s06,
            OVERRIDE_0025F740,
            f_0025f740__generated,
            0x0025_f740
        ),
        (
            fake_0025fb58,
            s06,
            OVERRIDE_0025FB58,
            f_0025fb58__generated,
            0x0025_fb58
        ),
        (
            fake_00260f80,
            s06,
            OVERRIDE_00260F80,
            f_00260f80__generated,
            0x0026_0f80
        ),
        (
            fake_00261058,
            s06,
            OVERRIDE_00261058,
            f_00261058__generated,
            0x0026_1058
        ),
        (
            fake_00261070,
            s06,
            OVERRIDE_00261070,
            f_00261070__generated,
            0x0026_1070
        ),
        (
            fake_002613c8,
            s06,
            OVERRIDE_002613C8,
            f_002613c8__generated,
            0x0026_13c8
        ),
        (
            fake_00261408,
            s06,
            OVERRIDE_00261408,
            f_00261408__generated,
            0x0026_1408
        ),
        (
            fake_00261460,
            s06,
            OVERRIDE_00261460,
            f_00261460__generated,
            0x0026_1460
        ),
        (
            fake_00262690,
            s07,
            OVERRIDE_00262690,
            f_00262690__generated,
            0x0026_2690
        ),
        (
            fake_00262768,
            s07,
            OVERRIDE_00262768,
            f_00262768__generated,
            0x0026_2768
        ),
        (
            fake_00263018,
            s07,
            OVERRIDE_00263018,
            f_00263018__generated,
            0x0026_3018
        ),
        (
            fake_00263270,
            s07,
            OVERRIDE_00263270,
            f_00263270__generated,
            0x0026_3270
        ),
        (
            fake_002636f0,
            s07,
            OVERRIDE_002636F0,
            f_002636f0__generated,
            0x0026_36f0
        ),
        (
            fake_00263ba8,
            s07,
            OVERRIDE_00263BA8,
            f_00263ba8__generated,
            0x0026_3ba8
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
            fake_003182d8,
            s10,
            OVERRIDE_003182D8,
            f_003182d8__generated,
            0x0031_82d8
        ),
        (
            fake_00318448,
            s10,
            OVERRIDE_00318448,
            f_00318448__generated,
            0x0031_8448
        ),
        (
            fake_003184e8,
            s10,
            OVERRIDE_003184E8,
            f_003184e8__generated,
            0x0031_84e8
        ),
        (
            fake_00397cc0,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            fake_0039a738,
            s13,
            OVERRIDE_0039A738,
            f_0039a738__generated,
            0x0039_a738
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
            fake_0039de68,
            s13,
            OVERRIDE_0039DE68,
            f_0039de68__generated,
            0x0039_de68
        ),
        (
            fake_0039f290,
            s13,
            OVERRIDE_0039F290,
            f_0039f290__generated,
            0x0039_f290
        ),
        (
            fake_0039f600,
            s13,
            OVERRIDE_0039F600,
            f_0039f600__generated,
            0x0039_f600
        ),
        (
            fake_0039f698,
            s13,
            OVERRIDE_0039F698,
            f_0039f698__generated,
            0x0039_f698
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
            fake_003a1310,
            s13,
            OVERRIDE_003A1310,
            f_003a1310__generated,
            0x003a_1310
        ),
        (
            fake_003b2a68,
            s13,
            OVERRIDE_003B2A68,
            f_003b2a68__generated,
            0x003b_2a68
        ),
        (
            fake_003b3d40,
            s13,
            OVERRIDE_003B3D40,
            f_003b3d40__generated,
            0x003b_3d40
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
            fake_004166f4,
            s15,
            OVERRIDE_004166F4,
            f_004166f4__generated,
            0x0041_66f4
        ),
        (
            fake_00416810,
            s15,
            OVERRIDE_00416810,
            f_00416810__generated,
            0x0041_6810
        ),
        (
            fake_00317e30,
            s10,
            OVERRIDE_00317E30,
            f_00317e30__generated,
            ALLOCATE_TEXT
        ),
        (
            fake_003a0b38,
            s13,
            OVERRIDE_003A0B38,
            f_003a0b38__generated,
            FREE_TEXT_OBJECT
        ),
        (
            fake_003a0b90,
            s13,
            OVERRIDE_003A0B90,
            f_003a0b90__generated,
            COUNT_TEXT_LINES
        ),
        (
            fake_virtual,
            s05,
            OVERRIDE_00200AC0,
            f_00200ac0__generated,
            VIRT
        ),
        (
            fake_sprintf,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            SPRINTF
        ),
    );

    /// Registers beyond a3 that the callee really reads (recorded in the journal).
    fn journalled(target: u32) -> usize {
        match target {
            BUDDY_SET_PRESENCE | ACCOUNT_MEM_CTOR => 2,
            NETFE_OPEN_KEYBOARD_TEXT_ID => 3,
            SHP_CREATE => 4,
            _ => 0,
        }
    }

    /// `map` for the real-text tests: also drops the records of the old `UIText_SetString`
    /// chain that `text_support::set_string_bytes` does in Rust (the heap and virtual calls
    /// stay compared).
    fn text_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            SET_STRING | 0x003a_0c70 | 0x0039_7ad8 | 0x003a_0eb0 | 0x003d_bca0 | 0x003d_be20
            | 0x003d_be40 | STRLEN => fakes::Map::Drop(0),
            _ => map(c, call),
        }
    }

    /// The old copy of the lobby's name into the state, which the typed side does natively.
    fn fold_name_copy(c: &mut Cpu) {
        fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
    }

    fn real_sprintf(c: &mut Cpu) {
        c.bus.write32(IN_LIBC, 1);
        fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        c.bus.write32(IN_LIBC, 0);
    }

    /// The real body behind a hooked address, when the call is not one the fixture answers:
    /// the text heap calls outside the real-text tests, and (in the real-text tests) the old
    /// body's private `sprintf`, `UIText_SetString` and the libc helpers `sprintf` calls on its
    /// stack buffer.
    fn real_twin(c: &mut Cpu, target: u32, a0: u64, a1: u64) -> Option<fn(&mut Cpu)> {
        let real = c.bus.read32(REAL_TEXT) != 0;
        let libc = c.bus.read32(IN_LIBC) != 0;
        match target {
            ALLOCATE_TEXT if !real => Some(ssx3_game_base::difftest::fakes::deleted_body),
            FREE_TEXT_OBJECT if !real => Some(ssx3_game_base::difftest::fakes::deleted_body),
            COUNT_TEXT_LINES if !real => Some(ssx3_game_base::difftest::fakes::deleted_body),
            SPRINTF if real => Some(real_sprintf),
            SET_STRING if real && private_stack(a1) => {
                Some(ssx3_game_base::difftest::fakes::deleted_body)
            }
            0x0041_65a8 if real && (libc || private_stack(a0)) => {
                Some(ssx3_game_base::difftest::fakes::deleted_body)
            }
            STRCPY if a0 as u32 == THIS + chat::NAME => Some(fold_name_copy),
            STRCPY if real && (libc || private_stack(a0)) => {
                Some(ssx3_game_base::difftest::fakes::deleted_body)
            }
            STRLEN if real && (libc || private_stack(a0)) => {
                Some(ssx3_game_base::difftest::fakes::deleted_body)
            }
            _ => None,
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let (a0, a1, a2) = (c.g[A0][0], c.g[A1][0], c.g[A2][0]);
        if let Some(twin) = real_twin(c, target, a0, a1) {
            return twin(c);
        }
        // The old body's private sprintf/StrHash pair (the typed side hashes natively) takes no
        // call index, answer-table slot or unwind point, so both sides see the same indices.
        let internal = target == SPRINTF || (target == STR_HASH && private_stack(a0));
        let n = c.bus.read32(COUNT);
        if !internal {
            assert!(n < 64, "unbounded fixture");
            c.bus.write32(COUNT, n + 1);
        }
        let seed = c.bus.read32(SEED);
        let count = journalled(target);
        if count != 0 {
            let record = JOURNAL + n * 0x40;
            c.bus.write32(record, target);
            for (i, register) in [T0, T1, T2, T3].into_iter().take(count).enumerate() {
                c.bus.write64(record + 8 + 8 * i as u32, c.g[register][0]);
            }
        }
        let hash = if target == STR_HASH {
            sx(crate::ui_boundaries::str_hash(c, a0 as u32))
        } else {
            0
        };
        let mut formatted = 0;
        if target == SPRINTF {
            let mut format = Vec::new();
            let mut cursor = a1 as u32;
            while c.bus.read8(cursor) != 0 {
                format.push(c.bus.read8(cursor));
                cursor += 1;
            }
            let number = a2 as u32 as i32;
            let text = if format == b"quality%d" {
                format!("quality{number}")
            } else if format == b"PlayerListItem%02d" {
                format!("PlayerListItem{number:02}")
            } else {
                panic!("unexpected format {format:?}")
            };
            for (i, byte) in text.bytes().enumerate() {
                c.bus.write8(a0 as u32 + i as u32, byte);
            }
            c.bus.write8(a0 as u32 + text.len() as u32, 0);
            formatted = text.len() as u64;
        }
        fakes::fake_call(c, target);
        if internal {
            c.g[V0][0] = if target == STR_HASH { hash } else { formatted };
            return;
        }
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        match target {
            STR_HASH => answer = hash,
            SPRINTF => answer = formatted,
            LOBBY_GET_ROOM_USER_COUNT => answer = (seed % 9) as u64,
            LOBBY_GET_ROOM_USER_NAME => {
                answer = (if seed % 2 == 0 { NAME_A } else { NAME_B }) as u64
            }
            ALLOCATE_TEXT => answer = (TEXT_BUF + 0x100 * (n % 16)) as u64,
            COUNT_TEXT_LINES => answer = [1, 2, 0][seed as usize % 3],
            FREE_TEXT_OBJECT => {}
            BE_GET_INTERFACE => answer = IFACE as u64,
            BE_GET_INSTANCE => answer = APP as u64,
            NETFE_GET_POPUP => answer = POPUP as u64,
            CREATE_SCREEN => answer = if seed % 5 == 0 { 0 } else { SCREEN as u64 },
            FIND_OBJECT => {
                answer = if answer & 3 == 0 {
                    0
                } else {
                    widget(answer as u32) as u64
                }
            }
            STRLEN => answer = [4, 0x18, 0x19, 0x30][seed as usize % 4],
            BUDDY_CREATE => {
                let creates = if seed < 240 {
                    seed & 2 == 0
                } else {
                    fakes::mix(u64::from(seed) ^ 0x26_0f80) & 1 == 0
                };
                if creates {
                    let buddy = global(c, GP_BUDDY);
                    c.bus.write32(buddy, BUDDY);
                }
            }
            BUDDY_GET_CHALLENGER => answer = if answer & 1 == 0 { USER as u64 } else { 0 },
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

    fn put_string(c: &mut Cpu, address: u32, text: &str) {
        for (i, byte) in text.bytes().enumerate() {
            c.bus.write8(address + i as u32, byte);
        }
        c.bus.write8(address + text.len() as u32, 0);
    }

    fn hash_of(c: &mut Cpu, string: u32) -> u64 {
        sx(crate::ui_boundaries::str_hash(c, string))
    }

    /// The string addresses an entry compares the widget's name hash against.
    fn names(entry: u32) -> Vec<u32> {
        match entry {
            0x001b_0150 => vec![
                STR_TEXT_TITLE,
                STR_TEXT_ACCEPT,
                STR_TEXT_DECLINE,
                STR_TEXT_PLAYER_NAME,
                STR_TEXT_SELECT_PEAK,
                STR_PEAK_LABEL,
                STR_COURSE_LABEL,
                STR_EVENT_LABEL,
                STR_TEXT_RANKED_GAME,
                STR_RANKED_RESULT,
                STR_CPU_RIDERS_RESULT,
                STR_POWER_UPS_RESULT,
                STR_MULTIPLIERS_RESULT,
                STR_POINT_ICONS_RESULT,
                STR_EVENT_RESULT,
                STR_COURSE_RESULT,
                STR_MENU_CHALLENGE,
            ],
            0x001b_2eb8 => vec![
                STR_ROOM_NAME,
                STR_CHAT_TITLE,
                STR_TEXT_PLAYER_NAME,
                STR_AVAILABLE_TITLE,
                STR_PLAYER_MENU,
                STR_MENU_CHAT,
                STR_TXT_SELECT,
                STR_TXT_OPTIONS,
                STR_TXT_PREVIOUS,
                STR_TXT_BUDDIES,
                STR_SLIDER_1,
                STR_SCROLL_CHAT,
                STR_SLIDER_2,
            ],
            0x001b_fcc0 => vec![
                STR_QUICK_MATCHUP,
                STR_LOBBY,
                STR_STATS,
                STR_SETUP_CHARACTER,
                STR_ONLINE_AGREEMENT,
                STR_LOGOFF,
            ],
            0x001c_1080 => {
                let mut all = vec![STR_QUICK_START, STR_MESSAGE];
                all.extend(STR_OPTION_LIST_NAMES);
                all.extend(STR_OPTION_ROW_NAMES);
                all.extend(STR_LABEL_NAMES);
                all
            }
            _ => Vec::new(),
        }
    }

    fn event_values(entry: u32) -> &'static [u64] {
        match entry {
            0x001b_0538 => &[0, 5, 6, 7, 5, 0x1_0000_0005, 8, 5],
            0x001b_0628 | 0x001b_3760 | 0x001b_37d8 | 0x001b_05e0 => {
                &[0xf, 0x14, 0, 0x1_0000_000f, 0x10]
            }
            0x001b_31a0 => &[1, 2, 5, 6, 8, 13, 3, 0, 0x1_0000_0001, 14, 5, 1],
            0x001b_fe70 | 0x001c_1560 => &[5, 6, 7, 8, 0x1_0000_0005, 0, 5, 5],
            0x001c_0138 | 0x001c_0218 | 0x001c_0240 | 0x001c_1b88 => {
                &[0xf, 0x14, 0x1_0000_000f, 0, 0x10, 0xf]
            }
            0x001b_3568 => &[4, 3, 0x1_0000_0004, 4],
            0x001b_0708 => &[
                0xe3,
                0xe5,
                0xed,
                0xee,
                0xef,
                0xf0,
                0xf1,
                0xf3,
                0x10c,
                0x110,
                0x112,
                0x113,
                0xe4,
                0x100,
                0x1_0000_00ef,
                0x8000_0000,
                0xe2,
                0x1_0000_00e3,
                0,
            ],
            0x001c_0358 => &[0xef, 0xf3, 0xee, 0x1_0000_00ef, 0x1_0000_00f3],
            0x001c_19c8 => &[
                0xe6,
                0xe7,
                0xe8,
                0xef,
                0xf3,
                0x10c,
                0x112,
                0xdd,
                0x1_0000_00e6,
                0xe7,
                0xe7,
            ],
            0x001b_06e0 | 0x001c_17e0 => &[0, 7, 8, 9, 10, 11, 0x1_0000_0009, u64::MAX, 9, 8],
            _ => &[0, 1, 2, 0x1_0000_0001, 5],
        }
    }

    fn child_ids(entry: u32) -> &'static [u64] {
        match entry {
            0x001b_05e0 => &[0x835, 0x836, 0x835, 0x80b],
            0x001b_3850 => &[0x80b, 0x800, 0x801, 0x802, 0x7ff, 0x8000_0801],
            0x001c_02f8 => &[0x82d, 0x846, 0x1],
            0x001c_1b48 => &[0x82f, 0x830, 0x82f],
            0x001b_0538 => &[0xb, 0xc, 0xd, 0xb],
            0x001b_fe70 => &[0, 1, 2, 3, 4, 5, 6, 0x1_0000_0001],
            _ => &[0x835, 0x82d, 0xb],
        }
    }

    /// The formats of the chat room's widget names (`"PlayerListItem%02d"`, `"quality%d"`,
    /// `"whitebar%02d"`) at the addresses the old bodies load.
    fn chat_formats(c: &mut Cpu) {
        difftest::put_c_str(c, 0x0046_3a60, "PlayerListItem%02d");
        difftest::put_c_str(c, 0x0046_3d10, "quality%d");
        difftest::put_c_str(c, 0x0046_3ea0, "whitebar%02d");
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3505_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(REAL_TEXT, 0);
        c.bus.write32(IN_LIBC, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(
            UNWIND_AT,
            match seed {
                0..16 => u32::MAX,
                16..240 => seed % 12,
                _ => fakes::late_stop(seed),
            },
        );
        // The chat room's private widget names: the old bodies `sprintf` them from these image
        // formats (the fake formats only these), the typed side formats them natively.
        if matches!(entry, 0x001b_2eb8 | 0x001b_31a0) {
            chat_formats(c);
        }
        // Random contents, then the structure the candidates walk.
        fill_random(c, &mut rng, THIS, 0x800);
        for k in 0..16 {
            fill_random(c, &mut rng, widget(k), 0x100);
            c.bus.write32(widget(k) + 8, WIDGET_VT);
        }
        for object in [
            ENGINE, FACTORY, SCREEN, CUSTOM, STACK, BUDDY, APP, HANDLE, TICK, USER, OWNER, POPUP,
            HELP, IFACE, INPUT,
        ] {
            fill_random(c, &mut rng, object, 0x100);
        }
        fill_random(c, &mut rng, LOBBY, 0x200);
        fill_random(c, &mut rng, KEYBOARD, 0x480);
        fill_table(c, WIDGET_VT, seed);
        fill_table(c, STATE_VT, seed + 1);
        fill_table(c, OWNER_VT, seed + 2);
        fill_table(c, FACTORY_VT, seed + 3);
        fill_table(c, IFACE_VT, seed + 4);
        for n in 0..64u32 {
            let value: u64 = match rng.next_u32() % 10 {
                0 | 1 => 0,
                2 => 1,
                3 => 2,
                4 | 5 => widget(rng.next_u32()) as u64,
                6 => {
                    let pointer = [USER, POPUP, THIS, IFACE][(rng.next_u32() % 4) as usize];
                    wide(pointer, rng.next_u32())
                }
                7 => 0x18,
                8 => u64::MAX,
                _ => 0x1_0000_0000 | rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        put_string(c, NAME_A, "Player1");
        put_string(c, NAME_B, "OtherName");
        // The state object.
        c.bus.write32(THIS + 0x08, STATE_VT);
        c.bus.write32(THIS + 0x10, ENGINE);
        c.bus.write32(THIS + 0x14, rng.next_u32());
        c.bus
            .write32(THIS + 0x1c, [0, 2, 4, 6, 1][seed as usize % 5]);
        c.bus.write32(THIS + 0x20, OWNER);
        c.bus.write32(
            THIS + 0x40,
            if rng.next_u32() % 8 == 0 { 0 } else { SCREEN },
        );
        c.bus.write32(THIS + 0x69c, KEYBOARD);
        c.bus.write32(THIS + 0x6d0, NAME_A);
        c.bus.write32(THIS + 0x6d4, [0, 1, 0x20][seed as usize % 3]);
        for offset in (0x6e0..0x740u32).step_by(4) {
            let word = if rng.next_u32() % 6 == 0 {
                0
            } else {
                widget(rng.next_u32())
            };
            c.bus.write32(THIS + offset, word);
        }
        c.bus
            .write32(THIS + 0x6e8, [0, 1, 5, 0x1e][seed as usize % 4]);
        c.bus.write32(
            THIS + 0x6ec,
            if entry >= 0x001c_0f40 && entry < 0x001c_2000 {
                [0, 1][(seed / 2) as usize % 2]
            } else {
                widget(seed)
            },
        );
        c.bus.write32(
            THIS + 0x6f0,
            if entry >= 0x001c_0f40 {
                [0, 1][(seed / 3) as usize % 2]
            } else {
                widget(seed + 1)
            },
        );
        c.bus.write32(THIS + 0x6f8, [0, 1][(seed / 5) as usize % 2]);
        c.bus
            .write32(KEYBOARD + 0x18, [2, 4, 3, 0][seed as usize % 4]);
        c.bus.write32(KEYBOARD + 0x438, rng.next_u32());
        c.bus.write32(KEYBOARD + 0x43c, rng.next_u32());
        c.bus.write32(ENGINE, FACTORY);
        c.bus.write32(FACTORY + 4, FACTORY_VT);
        c.bus.write32(SCREEN + 0xd0, CUSTOM);
        c.bus.write32(CUSTOM + 0x10, STACK);
        c.bus.write32(OWNER + 8, OWNER_VT);
        c.bus.write32(IFACE + 0xc, IFACE_VT);
        c.bus.write32(INPUT + 8, WIDGET_VT);
        c.bus.write32(LOBBY, [0, 1, 0x1234][seed as usize % 3]);
        c.bus.write32(LOBBY + 0x80, NAME_A);
        c.bus.write32(LOBBY + 0x98, NAME_B);
        c.bus.write32(APP + 0x78, HANDLE);
        c.bus.write32(
            TICK + 0x18,
            [0, 10000, 20000, 123, 0x7fff_ffff, 0x8000_0000][seed as usize % 6],
        );
        for (offset, value) in [
            (
                GP_BUDDY,
                if seed % 5 == 0 || seed >= 240 && fakes::mix(u64::from(seed)).is_multiple_of(3) {
                    0
                } else {
                    BUDDY
                },
            ),
            (GP_LOBBY, LOBBY),
            (GP_APP, APP),
            (GP_GAME_COMM, [0, 1][seed as usize % 2]),
            (GP_TICK_COUNTER, TICK),
        ] {
            let address = global(c, offset);
            c.bus.write32(address, value);
        }
        c.bus.write32(CHALLENGE_FLAGS, rng.next_u32());
        c.bus.write32(
            CHALLENGE_CPU_RIDERS,
            [0, 1, 5, 0xffff_ffff][seed as usize % 4],
        );
        c.bus.write32(CHALLENGE_RANKED, [0, 1][seed as usize % 2]);
        c.bus.write32(DEFAULT_MEM_DIR, rng.next_u32());
        // The widget the entry's first argument names: its hash, id and flags.
        let candidates = names(entry);
        let target = widget(0);
        let mut hash = rng.next_u32() as u64;
        if !candidates.is_empty() {
            let k = seed as usize % (candidates.len() + 2);
            if k < candidates.len() {
                hash = hash_of(c, candidates[k]);
            } else if entry == 0x001b_2eb8 && k == candidates.len() {
                hash = sx(crate::ui_boundaries::str_hash_bytes(
                    format!("quality{}", seed % 6 + 1).as_bytes(),
                ));
            }
        }
        if entry == 0x001b_31a0 {
            hash = sx(crate::ui_boundaries::str_hash_bytes(
                format!("PlayerListItem{:02}", seed % 6).as_bytes(),
            ));
            if seed % 4 == 3 {
                hash ^= 1;
            }
        }
        c.bus.write32(target + 0x38, hash as u32);
        let ids = child_ids(entry);
        c.bus
            .write32(target + 0x18, ids[seed as usize % ids.len()] as u32);
        let events = event_values(entry);
        let event = events[(seed / 2) as usize % events.len()];
        let this = wide(THIS, seed);
        let a1 = match entry {
            0x001b_3568 => {
                // Sender: the player menu, the chat menu or another widget.
                let menu = c.bus.read32(THIS + 0x6fc);
                let chat = c.bus.read32(THIS + 0x700);
                wide([menu, chat, widget(9)][seed as usize % 3], seed)
            }
            0x001c_1560 => {
                if seed % 3 == 0 {
                    c.bus.write32(THIS + 0x6f4, target);
                    target as u64
                } else {
                    wide(target, seed + 1)
                }
            }
            0x001b_fe70 | 0x001b_31a0 | 0x001b_0538 if seed % 7 == 6 => 0,
            0x001b_38d0 => INPUT as u64,
            0x001b_2da0 | 0x001b_fd98 | 0x001c_1488 => HELP as u64,
            _ => wide(target, seed + 1),
        };
        let (b1, b2, b3) = match entry {
            0x001b_0708 | 0x001c_0358 | 0x001c_19c8 => {
                (event, wide(USER, seed), wide(USER, seed + 1))
            }
            0x001b_3568 => (a1, event, wide(THIS, seed + 2)),
            0x001b_3490 | 0x001b_0670 | 0x001b_3528 => {
                ([0, 1, 0x1_0000_0000, u64::MAX][seed as usize % 4], event, 0)
            }
            0x001b_1f88 | 0x001a_fe08 | 0x001c_0f40 => (
                wide(ENGINE, seed),
                wide(OWNER, seed + 1),
                wide(NAME_B, seed + 2),
            ),
            0x001b_2048 => ([0, 1, 2, u64::MAX][seed as usize % 4], 0, 0),
            0x001b_3978 => (wide(NAME_A, seed), 0, 0),
            0x001b_38d0 => (a1, 0, 0),
            0x001c_13e0 | 0x001c_17f8 => ([0, 1, 0x1_0000_0001, u64::MAX][seed as usize % 4], 0, 0),
            0x003b_07f8 => (
                [0x100, 0x13, 0x1_0000_0100][seed as usize % 3],
                [0x40, 0x7, 0x1_0000_0000][(seed / 3) as usize % 3],
                0,
            ),
            _ => (a1, event, wide(USER, seed + 2)),
        };
        c.g[A0][0] = this;
        c.g[A1][0] = b1;
        c.g[A2][0] = b2;
        c.g[A3][0] = b3;
        let _ = (A1, A2, A3, T1, T2, T3);
    }

    /// `setup` with the real text producers on the old side, the CPU rider count varied and (for
    /// `FillChallengeText`) the race and screen arguments chosen from the seed.
    fn setup_real_text(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        // The real newlib `sprintf` of the CPU rider count: its `"%d"` (the typed side formats
        // natively) and the C library state its format parser and locale lookups read.
        difftest::c_library(c);
        difftest::put_c_str(c, 0x004a_12c0, "%d");
        c.bus.write32(REAL_TEXT, 1);
        c.bus.write32(
            CHALLENGE_CPU_RIDERS,
            [0, 1, 5, 0xffff_ffff, 12345, 0x8000_0000, 0x7fff_ffff, 100][(seed / 3) as usize % 8],
        );
        if entry == 0x001b_0850 {
            c.g[A1][0] = if seed % 5 == 0 { 0 } else { wide(USER, seed) };
            c.g[A2][0] = if seed % 11 == 0 {
                0
            } else {
                wide(SCREEN, seed + 1)
            };
        }
    }

    /// Branches: every arm of `OnWidgetCreated` by the widget-name hash (title, accept, decline,
    /// player name, peak, the three labels, ranked game/result, the CPU rider count with count 0
    /// ("None" text id) and non-zero (the `%d` sprintf, the real `UIText_SetString` chain and
    /// 0/1/2 lines from the heap fakes), power-ups, multipliers, point icons, event, course,
    /// challenge menu, and no match); the Unwound path from seed 16 on. Not reached: counts over
    /// 800 characters (a `%d` never formats that long).
    #[test]
    fn challenge_popup_on_widget_created_boundary() {
        fakes::boundary_mapped(
            challenge_popup_on_widget_created_a,
            228,
            &|c, seed| setup_real_text(c, seed, 0x001b_0150),
            text_map,
            &[],
        );
    }

    /// Branches: screen 0; every label found/not found (answer table); race 0 (blank text) and
    /// non-zero; event/course getters; ranked yes/no; the three flag bits; CPU riders `<= 0`
    /// (None text id) and `> 0` (the real sprintf + SetString chain).
    #[test]
    fn challenge_popup_fill_text_boundary() {
        fakes::boundary_mapped(
            challenge_popup_fill_text_a,
            192,
            &|c, seed| setup_real_text(c, seed, 0x001b_0850),
            text_map,
            &[],
        );
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr) => {
            #[test]
            fn $name() {
                fakes::boundary($new, $seeds, &|c, seed| setup(c, seed, $entry));
            }
        };
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, result) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary(new, $seeds, &|c, seed| setup(c, seed, $entry));
            }
        };
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, mapped) => {
            #[test]
            fn $name() {
                fakes::boundary_mapped($new, $seeds, &|c, seed| setup(c, seed, $entry), map, &[]);
            }
        };
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, pure) => {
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
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    // Branch coverage per candidate: the fixture picks the widget name, the events and the callee
    // answers (zero, one, pointers, wide and negative words) from the seed; every table above
    // is walked by some seed. Calls unwind at seed-chosen indices from seed 16 on.
    boundary_test!(
        challenge_popup_ctor_boundary,
        0x001a_fe08,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_ctor_a,
        48,
        result
    );
    boundary_test!(
        challenge_popup_init_boundary,
        0x001a_fe68,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_init_a,
        2900
    );
    boundary_test!(
        challenge_popup_v32_boundary,
        0x001b_00b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_v32_a,
        48
    );
    boundary_test!(
        challenge_popup_update_boundary,
        0x001b_0130,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_update_a,
        48
    );
    boundary_test!(
        challenge_popup_on_widget_action_boundary,
        0x001b_0538,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_on_widget_action_a,
        96
    );
    boundary_test!(
        challenge_popup_on_child_event_boundary,
        0x001b_05e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_on_child_event_a,
        48
    );
    boundary_test!(
        challenge_popup_v33_boundary,
        0x001b_0628,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_v33_a,
        48
    );
    boundary_test!(
        challenge_popup_transition_in_boundary,
        0x001b_0670,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_transition_in_a,
        48,
        result
    );
    boundary_test!(
        challenge_popup_on_widget_notify_boundary,
        0x001b_06e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_on_widget_notify_a,
        48,
        pure
    );
    boundary_test!(
        challenge_popup_v31_boundary,
        0x001b_0708,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_v31_a,
        3900,
        result
    );
    boundary_test!(
        challenge_popup_show_waiting_boundary,
        0x001b_0c08,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_show_waiting_a,
        48
    );
    boundary_test!(
        challenge_popup_show_accept_decline_boundary,
        0x001b_0d30,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_show_accept_decline_a,
        48
    );
    boundary_test!(
        challenge_popup_accept_boundary,
        0x001b_0e10,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_accept_a,
        48
    );
    boundary_test!(
        chat_room_ctor_boundary,
        0x001b_1f88,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_ctor_a,
        48,
        result
    );
    /// A lobby name longer than the field is cut to it: the colour behind it stays.
    #[test]
    fn a_long_lobby_name_stays_in_its_field() {
        let mut c = difftest::fresh();
        setup(&mut c, 0, 0x001b_1f88);
        put_string(&mut c, NAME_A, &"a".repeat(40));
        chat_room_ctor_a(&mut c);
        let name = THIS + chat::NAME;
        assert_eq!([c.bus.read8(name + 30), c.bus.read8(name + 31)], [b'a', 0]);
        assert_eq!(c.bus.read32(THIS + chat::COLOUR), 0x3f80_0000);
    }

    boundary_test!(
        chat_room_dtor_boundary,
        0x001b_2048,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_dtor_a,
        48
    );
    boundary_test!(
        chat_room_init_boundary,
        0x001b_2070,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_init_a,
        96
    );
    boundary_test!(
        chat_room_v32_boundary,
        0x001b_22a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_v32_a,
        48
    );
    #[test]
    fn chat_room_update_boundary() {
        fakes::boundary(chat_room_update_a, 48, &|c, seed| {
            setup(c, seed, 0x001b_2320);
            // The original counts ticks, so the two sides agree at 60.
            c.bus.write32(TICK + ssx3_game_base::tick::APPMAN_RATE, 60);
        });
    }
    boundary_test!(
        chat_room_v25_boundary,
        0x001b_2da0,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_v25_a,
        48
    );
    boundary_test!(
        chat_room_on_widget_created_boundary,
        0x001b_2eb8,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_on_widget_created_a,
        96,
        mapped
    );
    boundary_test!(
        chat_room_on_widget_action_boundary,
        0x001b_31a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_on_widget_action_a,
        3900,
        mapped
    );
    boundary_test!(
        chat_room_on_keyboard_done_boundary,
        0x001b_33d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_on_keyboard_done_a,
        48
    );
    boundary_test!(
        chat_room_transition_in_boundary,
        0x001b_3490,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_transition_in_a,
        48,
        result
    );
    boundary_test!(
        chat_room_on_activate_boundary,
        0x001b_3528,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_on_activate_a,
        48
    );
    boundary_test!(
        chat_room_on_widget_notify_boundary,
        0x001b_3568,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_on_widget_notify_a,
        48,
        result
    );
    boundary_test!(
        chat_room_on_go_to_char_select_boundary,
        0x001b_3760,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_on_go_to_char_select_a,
        48
    );
    boundary_test!(
        chat_room_on_go_to_char_select_2_boundary,
        0x001b_37d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_on_go_to_char_select_2_a,
        48
    );
    boundary_test!(
        chat_room_on_child_event_boundary,
        0x001b_3850,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_on_child_event_a,
        48
    );
    boundary_test!(
        chat_room_handle_input_boundary,
        0x001b_38d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_handle_input_a,
        48,
        result
    );
    boundary_test!(
        chat_room_select_player_by_name_boundary,
        0x001b_3978,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_select_player_by_name_a,
        48
    );
    boundary_test!(
        online_main_menu_init_boundary,
        0x001b_fbf8,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_init_a,
        48
    );
    boundary_test!(
        online_main_menu_update_boundary,
        0x001b_fca0,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_update_a,
        48
    );
    boundary_test!(
        online_main_menu_on_widget_created_boundary,
        0x001b_fcc0,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_on_widget_created_a,
        48
    );
    boundary_test!(
        online_main_menu_v25_boundary,
        0x001b_fd98,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_v25_a,
        48
    );
    boundary_test!(
        online_main_menu_on_widget_action_boundary,
        0x001b_fe70,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_on_widget_action_a,
        96
    );
    boundary_test!(
        online_main_menu_on_leave_popup_event_boundary,
        0x001c_0138,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_on_leave_popup_event_a,
        48
    );
    boundary_test!(
        online_main_menu_on_child_event_ignore_confirm_boundary,
        0x001c_0218,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_on_child_event_ignore_confirm_a,
        48
    );
    boundary_test!(
        online_main_menu_on_disconnect_popup_event_boundary,
        0x001c_0240,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_on_disconnect_popup_event_a,
        48
    );
    boundary_test!(
        online_main_menu_on_child_event_boundary,
        0x001c_02f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_on_child_event_a,
        48
    );
    boundary_test!(
        online_main_menu_v31_boundary,
        0x001c_0358,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_v31_a,
        96,
        result
    );
    boundary_test!(
        quick_play_popup_ctor_boundary,
        0x001c_0f40,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_ctor_a,
        48,
        result
    );
    boundary_test!(
        quick_play_popup_init_boundary,
        0x001c_0fc0,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_init_a,
        48
    );
    /// Typed only: from the start of a search, the counter starts again every 31 frames of 60 Hz.
    #[test]
    fn quick_play_popup_counter_follows_the_rate() {
        for (hz, period) in [(60u32, 31), (120, 62), (240, 124)] {
            let mut c = difftest::fresh();
            setup(&mut c, 0, 0x001c_1560);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            quick_play_start_search(&mut c, THIS as u64).unwrap();
            let mut starts = Vec::new();
            for update in 1..=2 * period {
                // The fixture holds the calls of one update.
                c.bus.write32(COUNT, 0);
                c.bus.write32(fakes::LOG_COUNT, 0);
                let before = c.bus.read32(THIS + quick::COUNTDOWN);
                quick_play_popup_update(&mut c, THIS as u64).unwrap();
                if c.bus.read32(THIS + quick::COUNTDOWN) > before {
                    starts.push(update);
                }
            }
            assert_eq!(starts, [period, 2 * period], "{hz} Hz");
        }
    }

    #[test]
    fn quick_play_popup_update_boundary() {
        fakes::boundary(quick_play_popup_update_a, 48, &|c, seed| {
            setup(c, seed, 0x001c_1038);
            // Every count with and without a search. The original counts ticks, so the two
            // sides agree at 60.
            c.bus.write32(THIS + quick::SEARCHING, seed / 4 % 2);
            c.bus.write32(TICK + ssx3_game_base::tick::APPMAN_RATE, 60);
        });
    }
    boundary_test!(
        quick_play_popup_on_widget_created_boundary,
        0x001c_1080,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_on_widget_created_a,
        96
    );
    boundary_test!(
        quick_play_popup_set_options_hint_visible_boundary,
        0x001c_13e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_set_options_hint_visible_a,
        48
    );
    boundary_test!(
        quick_play_popup_v25_boundary,
        0x001c_1488,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_v25_a,
        48
    );
    #[test]
    fn quick_play_popup_on_widget_action_boundary() {
        fakes::boundary(quick_play_popup_on_widget_action_a, 96, &|c, seed| {
            setup(c, seed, 0x001c_1560);
            // The original starts the counter in ticks, so the two sides agree at 60.
            c.bus.write32(TICK + ssx3_game_base::tick::APPMAN_RATE, 60);
        });
    }
    boundary_test!(
        quick_play_popup_v21_boundary,
        0x001c_17d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_v21_a,
        48,
        pure
    );
    boundary_test!(
        quick_play_popup_on_widget_notify_boundary,
        0x001c_17e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_on_widget_notify_a,
        48,
        pure
    );
    boundary_test!(
        quick_play_popup_set_options_enabled_boundary,
        0x001c_17f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_set_options_enabled_a,
        48
    );
    boundary_test!(
        quick_play_popup_v31_boundary,
        0x001c_19c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_v31_a,
        96,
        result
    );
    boundary_test!(
        quick_play_popup_on_child_event_boundary,
        0x001c_1b48,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_on_child_event_a,
        48,
        result
    );
    boundary_test!(
        quick_play_popup_on_options_popup_event_boundary,
        0x001c_1b88,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_on_options_popup_event_a,
        48,
        result
    );
    boundary_test!(
        sony_codec_init_frame_boundary,
        0x003b_07f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        sony_codec_init_frame_a,
        48,
        result
    );
}

/// The seven `cFEStateChatRoom` functions of n47 (`RefreshPlayerList`, `ShowPlayerInfo`,
/// `AddChatLine`, `OnBuddyActionEvent`, `v31`, `UpdatePlayerQuality`, `HighlightPlayer`) against
/// their generated bodies.
///
/// The fixture (range `0x011d0000..0x011e0000`) is a chat room whose widgets are zeroed text
/// objects with a vtable of fake slots, a lobby manager with a real `LobbyList` of eight users
/// (so the real `GetRoomUserName`/`GetRoomUserStats` bodies of the old side and the owned cores
/// of the typed side read the same RAM), the application's locale table and a buddy manager.
/// `UIScreen_FindObject` answers from a name-hash table (rows `PlayerListItem00..05`, the
/// player menu, the highlight bar, `whitebar00..05` and the card rows, some of them absent by
/// seed); the other callees answer from a per-seed table by call index. Real: `strlen`,
/// `memcpy`, `strcpy`, `atoi`, the text chain, `GetAt`, the old `cBXString` bodies, the old
/// `GetRoomUserName`/`GetRoomUserStats`/`NetFE_FormatRoomName`/`ToggleBlockUser`/
/// `ToggleMessengerBuddy`/`ChangeRosterEntry` bodies (their entries are dropped: the typed side
/// calls the owned cores). Folded (the typed side computes them natively): `vsprintf` (0x2c27c0),
/// the float to double helper (0x413af8), `UIObject_GetWorldPosition` and the tag decoder
/// (0x3ed678). Dropped: the old private `sprintf`/`StrHash` pairs on the old frame, the
/// `cBXString` internals, the text chain's private helpers, `strlen` and `strcmp`.
///
/// Not reproduced: reads of undefined stack. The old `ShowPlayerInfo`/`UpdatePlayerQuality` read
/// their private stats record even when the lobby is down (the typed side reads zeros), so those
/// two keep the lobby up; `v31` case `0xe0` copies the name into a 32-byte buffer (a name of 32
/// characters or more overflows the old frame), so the name there stays short; the old
/// `OnBuddyActionEvent` flag is only read on paths where the roster callees stored it.
#[cfg(test)]
mod chat_tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};

    const BASE: u32 = 0x011d_0000;
    const GATE: u32 = BASE + 0xf000;
    const MAGIC: u32 = 0x4e47_0001;
    const BUMP: u32 = GATE + 4;
    const COUNT: u32 = GATE + 8;
    const SEED: u32 = GATE + 0xc;
    const UNWIND_AT: u32 = GATE + 0x10;
    const RESULT: u32 = GATE + 0x18;

    const THIS: u32 = BASE;
    const SCREEN: u32 = BASE + 0x0800;
    const WVT: u32 = BASE + 0x0900;
    const LOBBY: u32 = BASE + 0x0a00;
    const LIST: u32 = BASE + 0x0b00;
    const ARRAY: u32 = BASE + 0x0b80;
    const NODES: u32 = BASE + 0x0c00;
    const APP: u32 = BASE + 0x0c80;
    const STRINGS: u32 = BASE + 0x0d80;
    const TABLE: u32 = BASE + 0x0da0;
    const BUDDY: u32 = BASE + 0x0e00;
    const POPUP: u32 = BASE + 0x0f00;
    const INFO: u32 = BASE + 0x1100;
    const USERS: u32 = BASE + 0x1200;
    const ROSTER: u32 = BASE + 0x1a00;
    const SRCS: u32 = BASE + 0x1b00;
    const STRS: u32 = BASE + 0x1d00;
    const LABELS: u32 = BASE + 0x1f00;
    const WIDGETS: u32 = BASE + 0x2100;
    const WIDGET_COUNT: u32 = 32;
    const HASHTAB: u32 = BASE + 0x4100;
    const ANSWERS: u32 = BASE + 0x4400;
    const SEEN_NAME: u32 = BASE + 0x4a00;
    const COLOURS: u32 = BASE + 0x4b00;
    /// The room names the small-data words point at.
    const ROOM_NAMES: u32 = BASE + 0x5800;
    const HEAP: u32 = BASE + 0x6000;
    const SPRINTF: u32 = 0x0041_7828;
    const BUDDY_API_FIND: u32 = 0x003f_14d8;
    const BUDDY_API_DEL: u32 = 0x003f_11f8;
    const BUDDY_ADD_ROSTER_ENTRY: u32 = 0x0026_20d8;
    const BUDDY_HAS_CHALLENGER: u32 = 0x0026_3128;
    /// The application locale's lookup method: answers a wide label.
    const LOCALE_FN: u32 = fakes::FAKE + 0x900;
    /// The widgets: the six rows, the player menu, the highlight bar, the six white bars, the
    /// card rows, the quality icons, the chat window, the list arrows and the chat scroll.
    const W_MENU: u32 = 6;
    const W_BAR: u32 = 7;
    const W_WHITE: u32 = 8;
    const W_CARD: u32 = 14;
    const W_ICON: u32 = 22;
    const W_WINDOW: u32 = 28;
    const W_ARROWS: u32 = 29;
    const W_SCROLL: u32 = 30;

    const COUNTS: [u64; 10] = [0, 1, 3, 6, 7, 8, 9, u64::MAX, 0x1_0000_0004, 2];
    const STATS: [&str; 8] = [
        "0,0,5,3,1,0,2",
        "0,0,0,0,0,0,0",
        "",
        "0,0,9,0,0,0,0",
        "0,0,3,5,2,0,1",
        "0,0,ffffffff,1,0,0,4",
        "0,0,a,0,0,0,0",
        "0,0,0,7,0,0,0",
    ];
    const SRC_NAMES: [&str; 4] = ["tour.abc", "free.x", "race.hello", "chat."];

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % WIDGET_COUNT)
    }

    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    fn private_stack(pointer: u64) -> bool {
        (difftest::SP - 0x1000..difftest::SP).contains(&(pointer as u32))
    }

    fn put(c: &mut Cpu, address: u32, value: u32) {
        c.bus.write32(address, value);
    }

    fn put_ascii(c: &mut Cpu, at: u32, text: &str) {
        for (i, byte) in text.bytes().chain([0]).enumerate() {
            c.bus.write8(at + i as u32, byte);
        }
    }

    fn put_wide(c: &mut Cpu, at: u32, text: &str) {
        for (i, unit) in text.encode_utf16().chain([0]).enumerate() {
            c.bus.write16(at + 2 * i as u32, unit);
        }
    }

    fn c_string(c: &mut Cpu, at: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        while bytes.len() < 0x80 && c.bus.read8(at + bytes.len() as u32) != 0 {
            bytes.push(c.bus.read8(at + bytes.len() as u32));
        }
        bytes
    }

    fn hash_of(c: &mut Cpu, string: u32) -> u32 {
        crate::ui_boundaries::str_hash(c, string)
    }

    /// The old body's private `sprintf`/`StrHash`/`strcpy`/`strcmp`, the replaced twins, the
    /// `cBXString` internals and the text chain are not compared (see the module comment).
    fn map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let target = call[0] as u32;
        match target {
            SPRINTF | STRLEN | STRCMP => fakes::Map::Drop(0),
            // The text flag setters (widget vtable slots 0x28 and 0xc0, only the text chain calls
            // them here): two-argument virtuals, so the old chain's leftovers in a2/a3/f12 are
            // not part of the call.
            0x0000_4028 | 0x0000_40c0 => fakes::Map::As([call[0], call[1], call[2], 0, 0, 0, 0]),
            // The wide-string helpers inside the old `NetFE_FormatRoomName` (the typed side
            // converts the known room names natively).
            0x002c_2540 | 0x002c_2688 | 0x002c_2508 => fakes::Map::Drop(0),
            STR_HASH | STRCPY if private_stack(call[1]) => fakes::Map::Drop(0),
            STRCPY if call[1] as u32 == THIS + chat::NAME => fakes::Map::Drop(0),
            0x0031_7fe8..=0x0031_90ff => fakes::Map::Drop(0),
            0x0025_f1e0 | 0x0025_f288 | 0x001a_be58 | 0x001a_bc50 | 0x0026_1ef8 | 0x001b_25e0 => {
                fakes::Map::Drop(0)
            }
            SET_STRING | 0x003a_0c70 | 0x0039_7ad8 | 0x003a_0e90 | 0x003a_0eb0 | 0x003d_bca0
            | 0x003d_be20 | 0x003d_be40 => fakes::Map::Drop(0),
            // Every kept callee of the chat-room bodies is integer-only: their float lanes are
            // whatever the old body's formatter or the last fake left.
            _ => match fakes::kernel_map(c, call) {
                fakes::Map::Keep => {
                    fakes::Map::As([call[0], call[1], call[2], call[3], call[4], 0, 0])
                }
                other => other,
            },
        }
    }

    macro_rules! chat_slots {
        ($(($name:ident, $m:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $target);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!(ee::$m::$slot)), $name);)*
            }
        };
    }

    macro_rules! chat_folds {
        ($(($name:ident, $m:ident, $slot:ident, $old:ident)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
            )*

            fn install_folds() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!(ee::$m::$slot)), $name);)*
            }
        };
    }

    chat_slots!(
        (
            fake_25f1b0,
            s06,
            OVERRIDE_0025F1B0,
            f_0025f1b0__generated,
            LOBBY_GET_ROOM_USER_COUNT
        ),
        (
            fake_25f248,
            s06,
            OVERRIDE_0025F248,
            f_0025f248__generated,
            LOBBY_IS_USER_FLAGGED
        ),
        (
            fake_25da90,
            s06,
            OVERRIDE_0025DA90,
            f_0025da90__generated,
            LOBBY_GET_KICK_REASON
        ),
        (
            fake_25df00,
            s06,
            OVERRIDE_0025DF00,
            f_0025df00__generated,
            LOBBY_CLEAR_USER_ACTION
        ),
        (
            fake_260f80,
            s06,
            OVERRIDE_00260F80,
            f_00260f80__generated,
            BUDDY_CREATE
        ),
        (
            fake_2613c8,
            s06,
            OVERRIDE_002613C8,
            f_002613c8__generated,
            BUDDY_RECONNECT
        ),
        (
            fake_261460,
            s06,
            OVERRIDE_00261460,
            f_00261460__generated,
            BUDDY_IS_CONNECTED
        ),
        (
            fake_25b800,
            s06,
            OVERRIDE_0025B800,
            f_0025b800__generated,
            LOBBY_DISCONNECT
        ),
        (
            fake_2620d8,
            s07,
            OVERRIDE_002620D8,
            f_002620d8__generated,
            BUDDY_ADD_ROSTER_ENTRY
        ),
        (
            fake_263128,
            s07,
            OVERRIDE_00263128,
            f_00263128__generated,
            BUDDY_HAS_CHALLENGER
        ),
        (
            fake_263018,
            s07,
            OVERRIDE_00263018,
            f_00263018__generated,
            BUDDY_REMOVE_CHALLENGER
        ),
        (
            fake_39b760,
            s13,
            OVERRIDE_0039B760,
            f_0039b760__generated,
            RESET_SCROLL
        ),
        (
            fake_39da20,
            s13,
            OVERRIDE_0039DA20,
            f_0039da20__generated,
            SCROLL_SET_RANGE
        ),
        (
            fake_3a19f8,
            s13,
            OVERRIDE_003A19F8,
            f_003a19f8__generated,
            TEXT_SCROLL_SET_STRING
        ),
        (
            fake_39d860,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            FIND_OBJECT
        ),
        (
            fake_1a83d8,
            s03,
            OVERRIDE_001A83D8,
            f_001a83d8__generated,
            SCROLL_TRIM_AND_SCROLL
        ),
        (
            fake_1aad50,
            s03,
            OVERRIDE_001AAD50,
            f_001aad50__generated,
            CHAT_SET_QUALITY_ICONS
        ),
        (
            fake_1ab3d0,
            s03,
            OVERRIDE_001AB3D0,
            f_001ab3d0__generated,
            NETFE_SELECTED_ACTION
        ),
        (
            fake_1abcd0,
            s03,
            OVERRIDE_001ABCD0,
            f_001abcd0__generated,
            NETFE_OPEN_CHALLENGE_POPUP
        ),
        (
            fake_1abb30,
            s03,
            OVERRIDE_001ABB30,
            f_001abb30__generated,
            NETFE_READ_OR_SEND_MESSAGE
        ),
        (
            fake_1abed8,
            s03,
            OVERRIDE_001ABED8,
            f_001abed8__generated,
            NETFE_SHOW_MAX_BUDDIES
        ),
        (
            fake_1a98b0,
            s03,
            OVERRIDE_001A98B0,
            f_001a98b0__generated,
            NETFE_GET_SELECTED_USER
        ),
        (
            fake_1a97b8,
            s03,
            OVERRIDE_001A97B8,
            f_001a97b8__generated,
            NETFE_ON_CHILD_EVENT
        ),
        (
            fake_1a9c50,
            s03,
            OVERRIDE_001A9C50,
            f_001a9c50__generated,
            NETFE_GET_POPUP
        ),
        (
            fake_1a9bc0,
            s03,
            OVERRIDE_001A9BC0,
            f_001a9bc0__generated,
            NETFE_SHOW_POPUP
        ),
        (
            fake_1c57c0,
            s03,
            OVERRIDE_001C57C0,
            f_001c57c0__generated,
            POPUP_SET_OPTION_TEXT_ID
        ),
        (
            fake_1a8e40,
            s03,
            OVERRIDE_001A8E40,
            f_001a8e40__generated,
            NETFE_HANDLE_NET_EVENT
        ),
        (
            fake_1a8a40,
            s03,
            OVERRIDE_001A8A40,
            f_001a8a40__generated,
            NETFE_GOTO_NEXT_STATE
        ),
        (
            fake_1bcb58,
            s03,
            OVERRIDE_001BCB58,
            f_001bcb58__generated,
            LOBBY_MENU_CTOR
        ),
        (
            fake_1b2378,
            s03,
            OVERRIDE_001B2378,
            f_001b2378__generated,
            CHAT_REFRESH_PLAYER_LIST
        ),
        (
            fake_1b3978,
            s03,
            OVERRIDE_001B3978,
            f_001b3978__generated,
            CHAT_SELECT_PLAYER_BY_NAME
        ),
        (
            fake_1b3bf0,
            s03,
            OVERRIDE_001B3BF0,
            f_001b3bf0__generated,
            CHAT_UPDATE_PLAYER_QUALITY
        ),
        (
            fake_1b27b0,
            s03,
            OVERRIDE_001B27B0,
            f_001b27b0__generated,
            CHAT_SHOW_PLAYER_INFO
        ),
        (
            fake_1b3d20,
            s03,
            OVERRIDE_001B3D20,
            f_001b3d20__generated,
            CHAT_HIGHLIGHT_PLAYER
        ),
        (
            fake_1b2cd0,
            s03,
            OVERRIDE_001B2CD0,
            f_001b2cd0__generated,
            CHAT_ADD_CHAT_LINE
        ),
        (
            fake_317d70,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            MEM_ALLOC_NAMED
        ),
        (
            fake_317670,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            STR_HASH
        ),
        (
            fake_3f14d8,
            s14,
            OVERRIDE_003F14D8,
            f_003f14d8__generated,
            BUDDY_API_FIND
        ),
        (
            fake_3f11f8,
            s14,
            OVERRIDE_003F11F8,
            f_003f11f8__generated,
            BUDDY_API_DEL
        ),
        (
            fake_417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            SPRINTF
        ),
    );

    chat_folds!(
        (fold_2c27c0, s08, OVERRIDE_002C27C0, f_002c27c0__generated),
        (fold_413af8, s15, OVERRIDE_00413AF8, f_00413af8__generated),
        (fold_3a0290, s13, OVERRIDE_003A0290, f_003a0290__generated),
        (fold_3ed678, s14, OVERRIDE_003ED678, f_003ed678__generated),
    );

    /// The heap both sides advance alike: a bump allocator (`operator new` named) and a free
    /// that does nothing.
    fn hook_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let size = c.g[A0][0] as u32;
        assert!(size < 0x1000, "allocation of {size:#x}");
        let at = c.bus.read32(BUMP);
        c.bus.write32(BUMP, at + ((size + 0xf) & !0xf));
        c.g[V0][0] = at as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn hook_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn install() {
        install_fakes();
        install_folds();
        fakes::hook(0x0031_7e30, hook_new);
        fakes::hook(0x0031_7e98, hook_free);
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    /// `EndOfHeap` as a firmware call (the typed stub's): the same fixed heap end.
    fn end_of_heap_firmware(c: &mut Cpu, call: ssx3_ee_rt::Firmware) -> Option<i64> {
        match call {
            ssx3_ee_rt::Firmware::EndOfHeap => Some(0x01e0_0000),
            _ => fakes::record_firmware(c, call),
        }
    }

    /// The thread and semaphore stubs the real formatter reaches inside the folds (its reentrancy
    /// lock) answer without a fake: a single thread, semaphores that never block.
    fn syscall(c: &mut Cpu, at: u32) {
        // newlib `sbrk` (the real formatter's float path mallocs) asks for the heap end; the
        // stub (0x423d80, syscall 0x3e) is not in the shared stub table, so match its address.
        if at == 0x0042_3d84 {
            c.g[V0][0] = 0x01e0_0000;
            return;
        }
        match fakes::stub_name(at) {
            Some("GetThreadId") => c.g[V0][0] = 1,
            Some("CreateSema") => c.g[V0][0] = 0x40,
            Some("DeleteSema" | "SignalSema" | "iSignalSema" | "WaitSema" | "PollSema") => {
                c.g[V0][0] = c.g[A0][0] as u32 as u64
            }
            _ => fakes::fake_syscall(c, at),
        }
    }

    /// The widget `hash` names (0 when the screen has none): the fixture's table.
    fn lookup(c: &mut Cpu, hash: u32) -> u64 {
        for i in 0..48 {
            let entry = HASHTAB + 8 * i;
            if c.bus.read32(entry + 4) != 0 && c.bus.read32(entry) == hash {
                return c.bus.read32(entry + 4) as u64;
            }
        }
        0
    }

    /// Log the call and answer: names from the hash table, the room count from the seed, the
    /// kick source and the other callees from the answer table by call index. The old frame's
    /// private `sprintf` and `StrHash` (on its stack buffer) take no call index and answer for
    /// real, so both sides see the same indices.
    fn fake(c: &mut Cpu, target: u32) {
        let (a0, a1, a3) = (c.g[A0][0], c.g[A1][0], c.g[A3][0]);
        let internal = target == SPRINTF || (target == STR_HASH && private_stack(a0));
        let n = c.bus.read32(COUNT);
        if !internal {
            assert!(n < 160, "unbounded fixture");
            c.bus.write32(COUNT, n + 1);
        }
        let seed = c.bus.read32(SEED);
        let hash = if target == STR_HASH {
            sx(hash_of(c, a0 as u32))
        } else {
            0
        };
        let mut formatted = 0;
        if target == SPRINTF {
            let format = c_string(c, a1 as u32);
            let number = c.g[A2][0] as u32 as i32;
            let text = if format == b"PlayerListItem%02d" {
                format!("PlayerListItem{number:02}")
            } else if format == b"whitebar%02d" {
                format!("whitebar{number:02}")
            } else {
                panic!("unexpected format {format:?}")
            };
            put_ascii(c, a0 as u32, &text);
            formatted = text.len() as u64;
        }
        // What the callees receive through pointers is part of the comparison: the name the
        // chat room selects and the colours its virtual `setColour` is lent.
        if target == CHAT_SELECT_PLAYER_BY_NAME && private_stack(a1) {
            let name = c_string(c, a1 as u32);
            for (i, byte) in name.iter().chain(&[0]).enumerate() {
                c.bus.write8(SEEN_NAME + i as u32, *byte);
            }
        }
        if target == fakes::FAKE + 0x58 && private_stack(a1) {
            for i in 0..4 {
                let value = c.bus.read32(a1 as u32 + 4 * i);
                put(c, COLOURS + 0x10 * n + 4 * i, value);
            }
        }
        let answer = c.bus.read64(ANSWERS + 8 * n);
        if target == BUDDY_ADD_ROSTER_ENTRY && private_stack(a3) {
            c.bus.write32(a3 as u32, answer as u32 & 3);
        }
        fakes::fake_call(c, target);
        if internal {
            c.g[V0][0] = if target == STR_HASH { hash } else { formatted };
            return;
        }
        let answer = match target {
            STR_HASH => hash,
            FIND_OBJECT => lookup(c, a1 as u32),
            LOBBY_GET_ROOM_USER_COUNT => COUNTS[seed as usize % COUNTS.len()],
            // Null for a quarter of the seeds, always: the old body formats into a stack buffer
            // that keeps its last text when the source is null (an undefined read for a null
            // source after a non-null one).
            LOBBY_GET_KICK_REASON => {
                if seed % 4 == 0 {
                    0
                } else {
                    (SRCS + 0x40 * ((answer >> 1) as u32 % 8)) as u64
                }
            }
            LOCALE_FN => (LABELS + 0x40 * (n % 6)) as u64,
            NETFE_GET_POPUP => POPUP as u64,
            BUDDY_API_FIND => {
                if answer & 1 == 0 {
                    0
                } else {
                    ROSTER as u64
                }
            }
            BUDDY_CREATE => {
                if seed & 2 == 0 {
                    let buddy = global(c, GP_BUDDY);
                    put(c, buddy, BUDDY);
                }
                answer
            }
            _ => answer,
        };
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn name_for(k: u32) -> String {
        match k % 8 {
            0 => "Player1".to_string(),
            1 => "OtherName".to_string(),
            2 => "x".to_string(),
            3 => String::new(),
            4 => "a".repeat(31),
            5 => "b".repeat(32),
            6 => "c".repeat(40),
            _ => "Pl.yer".to_string(),
        }
    }

    /// The common fixture; `entry` only picks the arguments.
    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ entry as u64, 0);
        c.hooks.miss = miss;
        c.hooks.syscall = syscall;
        c.hooks.firmware = end_of_heap_firmware;
        difftest::elf_image(c);
        install();
        // The private row and bar names: the old bodies `sprintf` them from these image formats
        // (the fake formats only these), the typed side formats them natively.
        if matches!(entry, 0x001b_2378 | 0x001b_3bf0 | 0x001b_3d20) {
            difftest::put_c_str(c, 0x0046_3a60, "PlayerListItem%02d");
            difftest::put_c_str(c, 0x0046_3ea0, "whitebar%02d");
        }
        if entry == 0x001b_3bf0 {
            // The rider stats' binary-tag template (`LobbyMan_GetRoomUserStats`: sixteen words).
            difftest::put_c_str(c, 0x004a_2f30, "l*");
        }
        put(c, GATE, MAGIC);
        put(c, BUMP, HEAP);
        put(c, COUNT, 0);
        put(c, SEED, seed);
        put(c, UNWIND_AT, if seed < 24 { u32::MAX } else { seed % 14 });
        c.pc = entry;
        let gp = difftest::GAME_GP;
        let count = COUNTS[seed as usize % COUNTS.len()];
        // The widgets: text objects with the fake vtable, ids, positions and parents.
        for slot in (0..0x130).step_by(8) {
            let delta = ((slot / 8) % 5) as i16 * 4 - 8;
            c.bus.write16(WVT + slot, delta as u16);
            put(c, WVT + slot + 4, fakes::FAKE + slot);
        }
        for k in 0..WIDGET_COUNT {
            let w = widget(k);
            put(c, w + 8, WVT);
            put(c, w + 0x18, rng.next_u32() % 16);
            let parent = if k >= 4 && rng.next_u32() % 3 == 0 {
                widget(rng.next_u32() % 4)
            } else {
                0
            };
            put(c, w + 0x40, parent);
            for field in [0x44, 0x48, 0x4c] {
                let value = rng.f32(50.0);
                put(c, w + field, value);
            }
            c.bus.write8(w + 0x96, (rng.next_u32() % 10) as u8);
        }
        if seed % 3 == 0 {
            c.bus.write8(widget(W_MENU) + 0x96, count as u8);
        }
        for offset in [0xc4, 0xc6, 0xc8] {
            let value = [0, 1, 5, 0x40][rng.next_u32() as usize % 4];
            c.bus.write16(widget(W_SCROLL) + offset, value);
        }
        // The name table of `UIScreen_FindObject`: the rows, the menu, the bars, the card rows.
        let mut names: Vec<(u32, u32)> = Vec::new();
        for i in 0..6u32 {
            let hash =
                crate::ui_boundaries::str_hash_bytes(format!("PlayerListItem{i:02}").as_bytes());
            names.push((hash, widget(i)));
            if (seed + i) % 7 != 3 {
                let hash =
                    crate::ui_boundaries::str_hash_bytes(format!("whitebar{i:02}").as_bytes());
                names.push((hash, widget(W_WHITE + i)));
            }
        }
        let base = 0x0046_0000u32;
        let mut singles = vec![
            (STR_PLAYER_MENU, widget(W_MENU), true),
            (STR_HIGHLIGHT_BAR, widget(W_BAR), seed % 5 != 2),
            (STR_TEXT_PLAYER_NAME_ROW, widget(W_CARD), seed % 9 != 4),
            (STR_TEXT_SELECT_ROW, widget(W_CARD + 1), seed % 6 != 1),
            (STR_PS2X_ROW, widget(W_CARD + 2), seed % 7 != 2),
        ];
        for (k, offset) in [0x3ae8u32, 0x3b10, 0x3b20, 0x3b30, 0x3b40]
            .into_iter()
            .enumerate()
        {
            singles.push((
                base + offset,
                widget(W_CARD + 3 + k as u32),
                (seed + k as u32) % 8 != 5,
            ));
        }
        for (string, found, present) in singles {
            if present {
                let hash = hash_of(c, string);
                names.push((hash, found));
            }
        }
        assert!(names.len() <= 48);
        for (i, (hash, found)) in names.into_iter().enumerate() {
            put(c, HASHTAB + 8 * i as u32, hash);
            put(c, HASHTAB + 8 * i as u32 + 4, found);
        }
        // The answer table.
        for n in 0..160u32 {
            let value: u64 = match rng.next_u32() % 10 {
                0 | 1 => 0,
                2 => 1,
                3 => 2,
                4 | 5 => widget(rng.next_u32()) as u64,
                6 => wide(
                    [BUDDY, POPUP, THIS, ROSTER][(rng.next_u32() % 4) as usize],
                    rng.next_u32(),
                ),
                7 => 0x18,
                8 => u64::MAX,
                _ => 0x1_0000_0000 | rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        // The state object.
        put(c, THIS + 0x08, WVT);
        put(c, THIS + 0x10, rng.next_u32());
        put(
            c,
            THIS + 0x40,
            if rng.next_u32() % 8 == 0 { 0 } else { SCREEN },
        );
        put(c, THIS + 0x6c4, rng.next_u32());
        for i in 0..6 {
            put(c, THIS + chat::QUALITY + 4 * i, widget(W_ICON + i));
        }
        put(c, THIS + chat::CHAT_WINDOW, widget(W_WINDOW));
        put(c, THIS + chat::LIST_ARROWS, widget(W_ARROWS));
        put(
            c,
            THIS + chat::SCROLL,
            if seed % 11 == 4 { 0 } else { widget(W_SCROLL) },
        );
        put(c, THIS + chat::FIELD_6F8, (seed / 3) % 2);
        let offsets = [0u32, 1, 2, 5, 7, 0xffff_ffff, 0x7fff_ffff, 8];
        put(
            c,
            THIS + chat::PLAYER_OFFSET,
            offsets[(seed / 2) as usize % 8],
        );
        put_ascii(
            c,
            THIS + chat::NAME,
            &name_for(seed / 5).chars().take(31).collect::<String>(),
        );
        // The lobby manager: down for some seeds (the entries that read its stats keep it up).
        let stats_entry = matches!(entry, 0x001b_27b0 | 0x001b_3bf0);
        if entry == 0x001b_27b0 {
            // Complete conversions for the installed wide formatter.
            for (i, fmt) in ["%s %d", "%s %d", "%s %d/%d %.1f%%", "%s %d", "%s %d"]
                .into_iter()
                .enumerate()
            {
                let address = BASE + 0x5000 + i as u32 * 0x40;
                put_ascii(c, address, fmt);
                put(c, gp - 0x15c0 + i as u32 * 4, address);
            }
            put_ascii(c, 0x004a_2f30, "l*");
            put_ascii(c, STR_EMPTY, "");
            put_ascii(c, STR_BLANK_NAME, " ");
            put(c, gp + 0xda0, 0x0048_dcd4);
        }
        let up = stats_entry || seed % 9 != 0;
        put(c, LOBBY, if up { 1 + seed % 3 } else { 0 });
        put(c, LOBBY + 0x60, LIST);
        put(c, LIST + 0x18, 8);
        put(c, LIST + 0x40, ARRAY);
        for i in 0..8u32 {
            let user = USERS + 0x100 * i;
            put(c, ARRAY + 4 * i, NODES + 8 * i);
            put(c, NODES + 8 * i, user);
            let flags = (rng.next_u32() & !(1 << 21)) | (((seed + i) / 2 & 1) << 21);
            put(c, user + 4, flags);
            let mut name = name_for(seed + i);
            if entry == 0x001b_27b0 {
                // The old body copies a longer name past the state's field.
                name.truncate(31);
            }
            put_ascii(c, user + 8, &name);
            put_ascii(
                c,
                user + 0x28,
                ["3", "12", "0", "-1", "7"][(seed + i) as usize % 5],
            );
            put(c, user + 0x34, rng.next_u32());
            put_ascii(c, user + 0x38, STATS[(seed + i) as usize % 8]);
        }
        // The application's locale table: delta and lookup method, the labels it answers.
        put(c, gp.wrapping_sub(0xc8), LOBBY);
        put(c, gp.wrapping_sub(0x848), APP);
        put(c, APP + 0x8c, STRINGS);
        put(c, STRINGS + 4, TABLE);
        c.bus.write16(TABLE + 0x20, [0u16, 4, 8][seed as usize % 3]);
        put(c, TABLE + 0x24, LOCALE_FN);
        for (k, label) in ["Rank", "Wins", "", "AB", "Games", "x"]
            .into_iter()
            .enumerate()
        {
            put_wide(c, LABELS + 0x40 * k as u32, label);
        }
        put(c, gp.wrapping_add(0xda0), 0x0048_dcd4);
        put(c, 0x0048_dcd4 - 0xc, 0xffff_ffff);
        put(c, 0x0048_dcd4 - 8, 0);
        put(c, 0x0048_dcd4 - 4, 0);
        c.bus.write8(0x0048_dcd4, 0);
        put(
            c,
            gp.wrapping_add(0x238),
            if seed % 5 == 0 { 0 } else { BUDDY },
        );
        put(c, ROSTER + 0x14, rng.next_u32());
        for i in 0..0x20u32 {
            let value = rng.next_u32();
            put(c, BUDDY + 4 * i, value);
        }
        // The four known room names, read through small-data words that point at the
        // executable's strings: the fixture writes its own.
        for k in 0..4u32 {
            let name = ROOM_NAMES + 0x10 * k;
            put_ascii(c, name, &format!("room{k}"));
            put(c, gp.wrapping_sub(0x1690 - 4 * k), name);
        }
        // The kick sources: the four known room names with an extension, others, and the empty
        // name.
        for (k, ext) in SRC_NAMES.into_iter().enumerate() {
            let table =
                c.lw(gp.wrapping_add([-0x1690i32, -0x168c, -0x1688, -0x1684][k] as u32)) as u32;
            let mut text = c_string(c, table);
            text.extend(ext.bytes().skip_while(|&b| b != b'.'));
            let text = String::from_utf8(text).unwrap();
            put_ascii(c, SRCS + 0x40 * k as u32, &text);
        }
        for (k, text) in ["nodot", "other.zzz", ".lead", ""].into_iter().enumerate() {
            put_ascii(c, SRCS + 0x40 * (k as u32 + 4), text);
        }
        // `cBXString` texts for `AddChatLine`: shared (count 1 or 2) and static (negative).
        for k in 0..8u32 {
            let base = STRS + 0x40 * k;
            let text = [
                "Anna",
                "hello world",
                "",
                "x",
                "Bo",
                "a longer chat line",
                "z",
                "yy",
            ][k as usize];
            let count = [0xffff_ffffu32, 1, 2, 0xffff_ffff][k as usize % 4];
            put(c, base, count);
            put(c, base + 4, text.len() as u32);
            put(c, base + 8, text.len() as u32 + 1);
            put_ascii(c, base + 0xc, text);
        }
        put(c, INFO + 8, STRS + 0x40 * (seed % 8) + 0xc);
        put(c, INFO + 0xc, STRS + 0x40 * ((seed / 8 + 3) % 8) + 0xc);
        // The arguments.
        let this = wide(THIS, seed);
        let (a1, a2) = match entry {
            0x001b_2378 => ([0, 1, 0x1_0000_0000, 5, u64::MAX][seed as usize % 5], 0),
            0x001b_27b0 => (
                [0, 1, 2, 3, 5, 7, 8, u64::MAX, 0x1_0000_0002, 0x7fff_ffff][seed as usize % 10],
                0,
            ),
            0x001b_2cd0 => (wide(INFO, seed + 1), 0),
            0x001b_35b0 => (
                wide(widget(seed), seed),
                [0xf, 0x10, 0x11, 0x12, 0x13, 0x14, 0, 0x1_0000_000f, 0x11]
                    [(seed / 2) as usize % 9],
            ),
            0x001b_3a30 => (
                [
                    0xe0,
                    0xdc,
                    0xe8,
                    0xde,
                    0xe1,
                    0xea,
                    0xf0,
                    0x106,
                    0x10a,
                    0x10b,
                    0xdd,
                    0xdb,
                    0x10c,
                    0x1_0000_00e0,
                    0xf1,
                    0xe9,
                ][seed as usize % 16],
                wide(INFO, seed),
            ),
            0x001b_3d20 => (
                [0, 3, 5, 6, 7, u64::MAX, 0x1_0000_0002, 2][seed as usize % 8],
                [1, 0, 2, 0x1_0000_0000][(seed / 8) as usize % 4],
            ),
            _ => (0, 0),
        };
        c.g[A0][0] = this;
        c.g[A1][0] = a1;
        c.g[A2][0] = a2;
    }

    macro_rules! chat_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $doc:literal) => {
            #[doc = $doc]
            #[test]
            fn $name() {
                fakes::boundary_mapped($new, $seeds, &|c, seed| setup(c, seed, $entry), map, &SKIP);
            }
        };
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $doc:literal, result) => {
            #[doc = $doc]
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary_mapped(new, $seeds, &|c, seed| setup(c, seed, $entry), map, &SKIP);
            }
        };
    }

    /// The real formatter's static buffers and newlib's state (the old side runs them).
    ///
    /// The old side's real float formatting also mallocs (newlib `_dtoa` `Balloc` -> `sbrk`):
    /// `sbrk`'s break word (`0x45516c`, initially `0x53f115`) and the first bytes of the newlib
    /// heap it hands out from there, the malloc state (`__malloc_av_` bins at `0x455100..`, the
    /// break word at `0x45516c`) and the real formatter's callee frames below the stack window.
    const SKIP: [std::ops::Range<u32>; 4] = [
        0x0052_adf0..0x0052_afa0,
        0x0045_4000..0x0045_5200,
        0x0053_f100..0x0053_f900,
        (crate::difftest::SP - 0x4000)..(crate::difftest::SP - 0x1000),
    ];

    chat_test!(
        chat_room_refresh_player_list_boundary,
        0x001b_2378,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_refresh_player_list_a,
        160,
        "Branches: screen 0; room counts 0, 1, 3, 6..9, -1 and a wide count (the menu's count byte equal or not); the player offset (reset for fewer than 7 users); rows below and above the count (the blank name); users with the flag bit set (the kick source: none, known room names, other names, no dot; the lobby menu when the kick reason is gone) and clear; short, 31, 32 and 40 character names; `reselect` zero (also in its low half only) and not; the lobby down; unwinds from seed 24."
    );
    chat_test!(
        chat_room_show_player_info_boundary,
        0x001b_27b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_show_player_info_a,
        160,
        "Branches: screen 0; index in and out of the room and negative; the card rows absent (title, select, icon, each stat row); the flag bit (the icon and select shown or hidden); `valid` false (blank rows) and true; names of length 0 (blank title) up to 31; stat records with wins below, at and above the games (the percentage 0, a ratio and 100), zero games and a huge count; labels from the locale (empty and non-empty); unwinds from seed 24."
    );
    #[test]
    fn ranking_formats_drop_only_an_unpaired_percent() {
        for (input, expected) in [
            ("%s %d%", "%s %d"),
            ("%d%%", "%d%%"),
            ("%d%%%", "%d%%"),
            ("%d", "%d"),
        ] {
            let mut format = input.as_bytes().to_vec();
            drop_dangling_percent(&mut format);
            assert_eq!(format, expected.as_bytes());
        }
    }

    /// Typed only: the players' connections are asked for every 10000 frames of 60 Hz at any rate.
    #[test]
    fn chat_room_poll_follows_the_rate() {
        let calls = |hz: u32, clock: u32| {
            let mut c = difftest::fresh();
            setup(&mut c, 0, 0x001b_2320);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            // The clock is the app manager's, next to its rate.
            let app = c.bus.read32(global(&c, GP_TICK_COUNTER));
            c.bus.write32(app + 0x18, clock);
            chat_room_update(&mut c, THIS as u64).unwrap();
            c.bus.read32(COUNT)
        };
        for hz in [60u32, 120, 240] {
            let period = 10000 * hz / 60;
            assert_eq!(calls(hz, period), calls(hz, period - 1) + 1, "{hz} Hz");
            // The original's period in ticks is too early above 60 Hz.
            let early = calls(hz, 10000) - calls(hz, 1);
            assert_eq!(early, u32::from(hz == 60), "{hz} Hz");
        }
    }

    /// A player name longer than the field is cut to it: the colour behind it stays.
    #[test]
    fn a_long_player_name_stays_in_its_field() {
        let mut c = difftest::fresh();
        setup(&mut c, 0, 0x001b_27b0);
        put_ascii(&mut c, USERS + 8, &"a".repeat(40));
        c.g[A1][0] = 0;
        let colour = c.bus.read32(THIS + chat::COLOUR);
        chat_room_show_player_info_a(&mut c);
        let name = THIS + chat::NAME;
        assert_eq!([c.bus.read8(name + 30), c.bus.read8(name + 31)], [b'a', 0]);
        assert_eq!(c.bus.read32(THIS + chat::COLOUR), colour);
    }

    chat_test!(
        chat_room_add_chat_line_boundary,
        0x001b_2cd0,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_add_chat_line_a,
        64,
        "Branches: screen 0; no chat scroll (seed 4 of 11); the three list halfwords (the first-line flag when the line count is 0); texts shared (count 1, 2) and static (negative count, copied) for the name and the line; empty texts; unwinds from seed 24."
    );
    chat_test!(
        chat_room_on_buddy_action_event_boundary,
        0x001b_35b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_on_buddy_action_event_a,
        96,
        "Branches: kinds 15 (challenge), 16 (message), 17 and 18 (buddy and block toggles: the roster entry found and not, every flag word, the status word 0..3: one shows the full-list popup, the rest forward the event), 19 (clear the action, the abuse popup), 0x14, 0 and a wide kind 0x1_0000_000f (the default); the buddy manager absent (created) and present; unwinds from seed 24."
    );
    chat_test!(
        chat_room_v31_boundary,
        0x001b_3a30,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_v31_a,
        160,
        "Branches: every case (0xe0 select the stored name after a refresh, 0xdc kick reason gone or not, 0xe8 the friend popup, 0xde chat line with the 6f8 flag clear and set, 0xe1, the action events 0xea..0xf0 and 0x106/0x10a/0x10b), the events in the table's range that fall to the default, the events out of range and a wide event whose low half is 0xe0; stored names empty, short and 31 characters (names of 32 or more overflow the old 32-byte buffer: not reachable here); unwinds from seed 24.",
        result
    );
    chat_test!(
        chat_room_update_player_quality_boundary,
        0x001b_3bf0,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_update_player_quality_a,
        96,
        "Branches: the six icons below the count (flagged hides, unflagged shows the rank icon from the user's stats) and above it (hidden), the player offset from 0 to 8, negative and huge, the room counts of the table; unwinds from seed 24."
    );
    chat_test!(
        chat_room_highlight_player_boundary,
        0x001b_3d20,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_highlight_player_a,
        160,
        "Branches: screen 0; slots 0..5 (row present), 6, 7, -1 and a wide 2 (row absent: return only for slots 0..5 with the row missing); the highlight bar absent, hidden (`on` zero) and shown at the white bar's world position (parents added) with the white bar absent; the card refreshed for the row's id and the row coloured; unwinds from seed 24."
    );
}
