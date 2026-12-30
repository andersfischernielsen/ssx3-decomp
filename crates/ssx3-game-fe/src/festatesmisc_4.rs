//! n18 writer 4: the `cFEStateUberTrick`, `cFEStateProfileLoad`, `cFEStateOnlineMainMenu`,
//! `cFEStateRelogin`, `OVScreenEnterLodge`, `OVScreenSession`, `OVScreenReplayMenu`,
//! `OVScreenReadPrivateMessage` and `OVList` functions of the list.
//!
//! Persistent guest layouts (the state and screen objects, the widgets, the session indicator
//! arrays) keep their addresses and field offsets and are reached through named offsets; every
//! temporary is a Rust local. Calls into code that is not typed here stay address bridges that
//! prepare the argument lanes the old body had defined (a forwarded `a0`, the widget a vtable
//! call was made on, a hash loaded from a state field); trailing lanes the old body only left
//! stale are not reproduced (the boundary oracle accepts that and the argument audit lists them).
//! Private stack buffers that only held a name for one hash call, or a number formatted for one
//! text call, are folded into native Rust (`str_hash_bytes`, `format!`); a vector lent to one
//! widget call lives below `sp` for that call only. Nothing here charges cycles, opens guest
//! stack frames or services kernel objects.
//!
//! Left legacy (reason in `target/gate/native/n18/festatesmisc_4/report.txt`): see the report.
//! n47 types the five that were held on a callee's out-value (`SetButtonIcon`, `Session_Update`,
//! `_CreatePlayerIndicator`, `_CreateMapIndicators`, `SetMessageText`): see the section near
//! `TYPED`.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored adapters
//! are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::call::Unwound;
use crate::feasyncfile_3::fe_async_manager_texture_id;
use crate::ps2f::FpuF32;
use crate::ui_boundaries::str_hash_bytes;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::replay::read_replay;
use ssx3_game_base::scratch::lend;
use ssx3_game_base::ui::read_texture_element;
use ssx3_game_sys::wprintf::{WArg, ustr_sprintf_ascii_units};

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

/// `StrHash` of a private name the old body built on its stack, as a whole `v0` (the hash,
/// sign-extended).
fn hash_name(name: &str) -> u64 {
    sx(str_hash_bytes(name.as_bytes()))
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
/// The engine's state manager (`engine + 0x18`).
const ENGINE_STATE_MGR: u32 = 0x18;
/// Widget virtual slots (byte offsets into the table behind `+8`).
const WIDGET_SET_VISIBLE: u32 = 0x48;
const WIDGET_SET_FLAG: u32 = 0x38;
const WIDGET_SET_COLOR: u32 = 0x58;

const STR_HASH: u32 = 0x0031_7670;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const FIND_OBJECT: u32 = 0x0039_d860;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const UISTATE_CTOR: u32 = 0x0039_e2a0;
const UISTATE_DTOR: u32 = 0x0039_e390;
const UISTATE_ON_ACTIVATE: u32 = 0x0039_e4c0;
const UISTATE_SHUTDOWN: u32 = 0x0039_e4a0;
const UISTATE_HIDE_OBJECT: u32 = 0x0039_e8b8;
const UISTATE_SHOW_OBJECT: u32 = 0x0039_e948;
const CLOSE_TOP_STATES: u32 = 0x0039_f190;
const PUSH_POPUP: u32 = 0x0039_f290;
const CLOSE_ALL_POPUPS: u32 = 0x0039_f698;
const GET_ACTIVE_STATE: u32 = 0x0039_fa88;
const SET_SELECTION: u32 = 0x0039_b960;
const SET_STRING: u32 = 0x003a_0c50;
const SET_TEXT_ID: u32 = 0x003a_1000;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const OVERLAY_INIT: u32 = 0x0020_a380;
const OVERLAY_SHUTDOWN: u32 = 0x0020_a430;

// ---------------------------------------------------------------------------------------------
// cFEStateOnlineMainMenu, cFEStateRelogin (festatetrophyroom.cpp / festatebigradio.cpp).

const NET_FE_STATE_CTOR: u32 = 0x001a_8500;
const NET_GOTO_NEXT_STATE: u32 = 0x001a_8a40;
const NET_ON_DISCONNECTED_POPUP_EVENT: u32 = 0x001a_9668;
const NET_ON_CHILD_EVENT: u32 = 0x001a_97b8;
const NET_CONFIG_CTOR: u32 = 0x001b_3f78;
const LOGIN_CTOR: u32 = 0x001b_ee30;
const LOGIN_V31: u32 = 0x001b_f228;
const LOGIN_ON_CHILD_EVENT: u32 = 0x001b_f6c0;
const ONLINE_MAIN_MENU_CTOR: u32 = 0x001b_fbb8;
const LOBBY_LOGIN: u32 = 0x0025_c610;
const LOBBY_SELECT_PERSONA: u32 = 0x0025_cd50;
const LOBBY_SEND_RACE_REPORT: u32 = 0x0025_fd50;
const NET_GET_CONN_MANAGER: u32 = 0x0025_91b8;
const NET_DISCONNECT_ALL: u32 = 0x0026_36f0;

/// `cFEStateOnlineMainMenu` vtable and `cFEStateRelogin` vtable (the complete-object stores).
const ONLINE_MAIN_MENU_VTABLE: u32 = la(0x0047_0000, -0x52b8);
const RELOGIN_VTABLE: u32 = la(0x0047_0000, -0x7fb0);
/// The Relogin screen's name, its button's name and the text id looked up for it.
const STR_RELOGIN_SCREEN: u32 = la(0x0046_0000, 0x7778);
const STR_RELOGIN_BUTTON: u32 = la(0x0046_0000, 0x7790);
const STR_RELOGIN_TEXT: u32 = la(0x0046_0000, 0x1cc0);
/// The allocation names of the next state objects (`0x6d0` and `0x91c` bytes).
const STR_ONLINE_MAIN_MENU_ALLOC: u32 = la(0x0046_0000, -0xd8);
const STR_NET_CONFIG_ALLOC: u32 = la(0x0046_0000, 0xbf0);
/// The lobby manager word (`gp - 0xc8`) and the application object (`gp - 0x848`).
const GP_LOBBY_MAN: i32 = -0xc8;
const GP_APP: i32 = -0x848;
/// The persona index inside the lobby manager.
const LOBBY_PERSONA: u32 = 0x80;
/// The race report's globals: the words at `+4` and `+8` and the two buffers it hands over.
const RACE_REPORT: u32 = 0x0053_4b30;
const RACE_REPORT_BUFFER_A: u32 = RACE_REPORT + 0x330;
const RACE_REPORT_BUFFER_B: u32 = RACE_REPORT + 0x3dc;
/// Widget fields.
const WIDGET_NAME_HASH: u32 = 0x38;
const WIDGET_EVENT_ID: u32 = 0x18;
const STATE_FLAGS: u32 = 0x1c;

/// `cFEStateOnlineMainMenu_ctor` (0x1bfbb8): the `NetFEState` constructor with the caller's
/// first and fourth lanes and a zero third, then the state's constant word (`0x3b`) and its
/// vtable. Returns `this`.
pub fn online_main_menu_ctor(c: &mut Cpu, this: u64, a1: u64, a3: u64) -> R<u64> {
    call(c, NET_FE_STATE_CTOR, &[this, a1, 0, a3])?;
    wr(c, this, 0x0c, 0x3b);
    wr(c, this, VTABLE, ONLINE_MAIN_MENU_VTABLE as u64);
    Ok(this)
}
pub fn online_main_menu_ctor_a(c: &mut Cpu) {
    adapt(c, online_main_menu_ctor_a_entry)
}

fn online_main_menu_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a3 = a.d(3);
    Ok(Out::raw(online_main_menu_ctor(c, this, a1, a3)?))
}

/// `cFEStateRelogin_ctor` (0x1d5038): the `cFEStateLogin` constructor with the caller's lanes,
/// then the state's constant word (`0x34`) and its vtable. Returns `this`.
pub fn relogin_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, LOGIN_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, 0x0c, 0x34);
    wr(c, this, VTABLE, RELOGIN_VTABLE as u64);
    Ok(this)
}
pub fn relogin_ctor_a(c: &mut Cpu) {
    adapt(c, relogin_ctor_a_entry)
}

fn relogin_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(relogin_ctor(c, this, a1, a2, a3)?))
}

/// Creates the screen named by the hash of `name` on the state's engine (the engine word is read
/// before the hash call), keeps it at `this + field` and starts it when there is one. Returns the
/// start call's `v0`, or the (zero) screen.
fn create_and_start_screen(c: &mut Cpu, this: u64, name: u32, field: u32) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = hash_of(c, name)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, field, screen);
    if screen == 0 {
        return Ok(screen);
    }
    call(c, START_SCREEN, &[screen, 0, 0])
}

/// `cFEStateRelogin_Init` (0x1d5078): creates and starts the Relogin screen. Returns the start
/// call's `v0` (0 when the screen could not be created).
pub fn relogin_init(c: &mut Cpu, this: u64) -> R<u64> {
    create_and_start_screen(c, this, STR_RELOGIN_SCREEN, SCREEN)
}
pub fn relogin_init_a(c: &mut Cpu) {
    adapt(c, relogin_init_a_entry)
}

fn relogin_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(relogin_init(c, this)?))
}

/// `cFEStateRelogin_OnWidgetCreated` (0x1d50e0): the widget whose name hash (read before the
/// hash call) is the Relogin button's gets its text id set. Returns the hash when the name
/// differs, else the setter's `v0`.
pub fn relogin_on_widget_created(c: &mut Cpu, widget: u64) -> R<u64> {
    let name = rd(c, widget, WIDGET_NAME_HASH);
    let button = hash_of(c, STR_RELOGIN_BUTTON)?;
    if name != button {
        return Ok(button);
    }
    let text = hash_of(c, STR_RELOGIN_TEXT)?;
    call(c, SET_TEXT_ID, &[widget, text])
}
pub fn relogin_on_widget_created_a(c: &mut Cpu) {
    adapt(c, relogin_on_widget_created_a_entry)
}

fn relogin_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    Ok(Out::raw(relogin_on_widget_created(c, widget)?))
}

/// `cFEStateRelogin_v31` (0x1d5138): the network event handler. `0xd4` selects the lobby's
/// persona, `0xc9` logs in, `0x101` moves on to a new online main menu state, `0x111` sends the
/// race report; every other event goes to `cFEStateLogin_v31` with all incoming lanes. The
/// handled events answer `0`.
pub fn relogin_v31(
    c: &mut Cpu,
    this: u64,
    event: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
) -> R<u64> {
    if event == 0xd4 {
        let lobby = gpw(c, GP_LOBBY_MAN);
        let persona = rd(c, lobby, LOBBY_PERSONA);
        call(c, LOBBY_SELECT_PERSONA, &[lobby, persona, a2, a3])?;
        return Ok(0);
    }
    if (event as i64) < 213 {
        if event == 0xc9 {
            let lobby = gpw(c, GP_LOBBY_MAN);
            call(c, LOBBY_LOGIN, &[lobby, event, a2, a3])?;
            return Ok(0);
        }
        return call(c, LOGIN_V31, &[this, event, a2, a3, t0, t1]);
    }
    if event == 0x101 {
        let object = call(
            c,
            MEM_ALLOC_NAMED,
            &[0x6d0, STR_ONLINE_MAIN_MENU_ALLOC as u64, 0, 0],
        )?;
        let engine = rd(c, this, ENGINE);
        let state = call(c, ONLINE_MAIN_MENU_CTOR, &[object, engine, 0, 0])?;
        call(c, NET_GOTO_NEXT_STATE, &[this, state])?;
        return Ok(0);
    }
    if event == 0x111 {
        let app = gpw(c, GP_APP);
        let interface_owner = rd(c, app, 0x78);
        call(c, BE_GET_INTERFACE, &[interface_owner, 7, a2, a3])?;
        let lobby = gpw(c, GP_LOBBY_MAN);
        let second = rd(c, RACE_REPORT as u64, 8);
        let first = rd(c, RACE_REPORT as u64, 4);
        call(
            c,
            LOBBY_SEND_RACE_REPORT,
            &[
                lobby,
                first,
                (second == 0) as u64,
                (second != 0) as u64,
                RACE_REPORT_BUFFER_A as u64,
                RACE_REPORT_BUFFER_B as u64,
            ],
        )?;
        return Ok(0);
    }
    call(c, LOGIN_V31, &[this, event, a2, a3, t0, t1])
}
pub fn relogin_v31_a(c: &mut Cpu) {
    adapt(c, relogin_v31_a_entry)
}

fn relogin_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    let t0 = a.d(4);
    let t1 = a.d(5);
    Ok(Out::raw(relogin_v31(c, this, event, a2, a3, t0, t1)?))
}

/// `cFEStateRelogin_OnChildEvent` (0x1d5240): a child whose event id (`+0x18`) is `0x102` goes to
/// `NetFEState_OnDisconnectedPopupEvent`, every other one to `cFEStateLogin_OnChildEvent`; both
/// get the incoming lanes. Returns the callee's `v0`.
pub fn relogin_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64, a3: u64) -> R<u64> {
    let id = rd(c, child, WIDGET_EVENT_ID);
    if id == 0x102 {
        call(
            c,
            NET_ON_DISCONNECTED_POPUP_EVENT,
            &[this, child, event, a3],
        )
    } else {
        call(c, LOGIN_ON_CHILD_EVENT, &[this, child, event, a3])
    }
}
pub fn relogin_on_child_event_a(c: &mut Cpu) {
    adapt(c, relogin_on_child_event_a_entry)
}

fn relogin_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(relogin_on_child_event(c, this, child, event, a3)?))
}

/// `cFEStateRelogin_v33` (0x1d5280): the child-event handler. Every event goes to
/// `NetFEState_OnChildEvent` first; events `0xf` and `0x14` then close the popups, mark the
/// active state (flag `0x80`), drop the connections and switch to a new `cFEStateNetConfig`.
/// Returns the last callee's `v0`.
pub fn relogin_v33(c: &mut Cpu, this: u64, child: u64, event: u64, a3: u64) -> R<u64> {
    let result = call(c, NET_ON_CHILD_EVENT, &[this, child, event, a3])?;
    if event != 0xf && event != 0x14 {
        return Ok(result);
    }
    let engine = rd(c, this, ENGINE);
    call(
        c,
        CLOSE_ALL_POPUPS,
        &[addi(engine, ENGINE_STATE_MGR as i32)],
    )?;
    let engine = rd(c, this, ENGINE);
    let active = call(
        c,
        GET_ACTIVE_STATE,
        &[addi(engine, ENGINE_STATE_MGR as i32)],
    )?;
    let flags = rd(c, active, STATE_FLAGS) | 0x80;
    wr(c, active, STATE_FLAGS, flags);
    let connections = call(c, NET_GET_CONN_MANAGER, &[])?;
    call(c, NET_DISCONNECT_ALL, &[connections, 0])?;
    let object = call(
        c,
        MEM_ALLOC_NAMED,
        &[0x91c, STR_NET_CONFIG_ALLOC as u64, 0, 0],
    )?;
    let engine = rd(c, this, ENGINE);
    let state = call(c, NET_CONFIG_CTOR, &[object, engine, 0, 0])?;
    call(c, NET_GOTO_NEXT_STATE, &[this, state])
}
pub fn relogin_v33_a(c: &mut Cpu) {
    adapt(c, relogin_v33_a_entry)
}

fn relogin_v33_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(relogin_v33(c, this, child, event, a3)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateUberTrick (festatestore.cpp) and OVScreenEnterLodge (ovstatelodge.cpp).

const UBER_TRICK_SELECT_LEFT_PANEL: u32 = 0x0018_3b08;
const UBER_TRICK_SHOW_COST: u32 = 0x0018_4668;
const UBER_TRICK_SHOW_BUY_BUTTONS: u32 = 0x0018_4780;
const GET_CHARACTER_BY_SLOT: u32 = 0x0014_7488;
const SNAP_TO_DEFAULT_CHASE_VIEW: u32 = 0x0015_e050;
const REQUEST_PREVIEW_CHAR: u32 = 0x001a_0508;
const SET_PREVIEW_VISIBLE: u32 = 0x001a_0570;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_SET_FE_MUSIC_SCREEN: u32 = 0x0028_f140;
const UITEXTURE_SET_FIND: u32 = 0x0039_8380;

/// `cFEStateUberTrick` fields: the player slot byte, the two widget pointers the activation
/// shows and hides, and the three textures looked up by name.
const UT_PLAYER_SLOT: u32 = 0x44;
const UT_WIDGET_LEFT: u32 = 0x4c;
const UT_WIDGET_RIGHT: u32 = 0x50;
const UT_TEXTURE_A: u32 = 0x58;
const UT_TEXTURE_B: u32 = 0x54;
const UT_TEXTURE_C: u32 = 0x5c;
/// The engine's texture set (`engine + 0x58`).
const ENGINE_TEXTURES: u32 = 0x58;
/// The application's front-end module (`app + 0x7c`) and the preview module inside it.
const APP_FE_MODULE: u32 = 0x7c;
const FE_PREVIEW_MODULE: i32 = 0xb0;
/// The Uber Trick screen's name and the three texture names.
const STR_UBER_SCREEN: u32 = la(0x0046_0000, -0x25d8);
const STR_UBER_TEXTURE_A: u32 = la(0x0046_0000, -0x25c8);
const STR_UBER_TEXTURE_B: u32 = la(0x0046_0000, -0x25b8);
const STR_UBER_TEXTURE_C: u32 = la(0x0046_0000, -0x25a8);
/// The camera value `gp - 0x59f4` the preview camera gets back after the snap.
const GP_CAMERA_RESET: i32 = -0x59f4;
/// The interface's character-slot setter (table behind `+0xc`, slot `0x10`).
const INTERFACE_VTABLE: u32 = 0x0c;
const INTERFACE_SET_SLOT: u32 = 0x10;

/// A byte sign-extended into a whole register (`sll 24; sra 24`).
fn sext8(value: u64) -> u64 {
    value as u8 as i8 as i64 as u64
}

/// `cFEStateUberTrick_Init` (0x1849b0): creates and starts the screen, asks the interface for the
/// slot's character and the preview module to show it (hidden), snaps the preview camera to the
/// default chase view (two vectors lent below `sp` for that one call), looks up three
/// textures, selects the front-end music screen and shows the cost and buy buttons.
/// Returns the last call's `v0`.
pub fn uber_trick_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = hash_of(c, STR_UBER_SCREEN)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[instance, 1])?;
    let slot = c.lb(at(this, UT_PLAYER_SLOT));
    let character = call(c, GET_CHARACTER_BY_SLOT, &[interface, slot])?;
    let character = sext8(character);
    vcall(c, interface, INTERFACE_VTABLE, INTERFACE_SET_SLOT, &[slot])?;
    let app = gpw(c, GP_APP);
    let module = rd(c, app, APP_FE_MODULE);
    let slot = c.lb(at(this, UT_PLAYER_SLOT));
    call(
        c,
        REQUEST_PREVIEW_CHAR,
        &[addi(module, FE_PREVIEW_MODULE), slot, character, 0],
    )?;
    let app = gpw(c, GP_APP);
    let module = rd(c, app, APP_FE_MODULE);
    let slot = c.lb(at(this, UT_PLAYER_SLOT));
    call(
        c,
        SET_PREVIEW_VISIBLE,
        &[addi(module, FE_PREVIEW_MODULE), slot, 0],
    )?;
    let app = gpw(c, GP_APP);
    let camera_owner = rd(c, app, APP_FE_MODULE);
    lend(c, 0x20, |c, vectors| {
        // The look-at position (0, 660.0, 80.0, 1.0) and the target (0, 0, 80.0, 1.0).
        for (offset, word) in [
            (0x00, 0),
            (0x04, 0x4425_0000),
            (0x08, 0x42a0_0000),
            (0x0c, 0x3f80_0000),
            (0x10, 0),
            (0x14, 0),
            (0x18, 0x42a0_0000),
            (0x1c, 0x3f80_0000),
        ] {
            c.sw(vectors + offset, word);
        }
        call(
            c,
            SNAP_TO_DEFAULT_CHASE_VIEW,
            &[addi(camera_owner, 0x10), sx(vectors), sx(vectors + 0x10)],
        )
    })?;
    let reset = gpw(c, GP_CAMERA_RESET);
    wr(c, camera_owner, 0x10, reset);
    for (name, field) in [
        (STR_UBER_TEXTURE_A, UT_TEXTURE_A),
        (STR_UBER_TEXTURE_B, UT_TEXTURE_B),
        (STR_UBER_TEXTURE_C, UT_TEXTURE_C),
    ] {
        let engine = rd(c, this, ENGINE);
        let hash = hash_of(c, name)?;
        let texture = call(
            c,
            UITEXTURE_SET_FIND,
            &[addi(engine, ENGINE_TEXTURES as i32), hash],
        )?;
        wr(c, this, field, texture);
    }
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_SET_FE_MUSIC_SCREEN, &[audio, 5])?;
    call(c, UBER_TRICK_SHOW_COST, &[this, 0])?;
    call(c, UBER_TRICK_SHOW_BUY_BUTTONS, &[this, 0])
}
pub fn uber_trick_init_a(c: &mut Cpu) {
    adapt(c, uber_trick_init_a_entry)
}

fn uber_trick_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(uber_trick_init(c, this)?))
}

/// `cFEStateUberTrick_Shutdown` (0x184b70): hides the player's preview (when the front-end
/// module exists), then `UIState_Shutdown`. Returns the callee's `v0`. The base shutdown gets the
/// slot byte in `a1` after the preview call and the incoming lanes without it.
pub fn uber_trick_shutdown(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let module = rd(c, app, APP_FE_MODULE);
    if module == 0 {
        return call(c, UISTATE_SHUTDOWN, &[this, a1, a2, a3]);
    }
    let slot = c.lb(at(this, UT_PLAYER_SLOT));
    call(
        c,
        SET_PREVIEW_VISIBLE,
        &[addi(module, FE_PREVIEW_MODULE), slot, 0],
    )?;
    call(c, UISTATE_SHUTDOWN, &[this, slot, 0])
}
pub fn uber_trick_shutdown_a(c: &mut Cpu) {
    adapt(c, uber_trick_shutdown_a_entry)
}

fn uber_trick_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(uber_trick_shutdown(c, this, a1, a2, a3)?))
}

/// `cFEStateUberTrick_OnActivate` (0x184be0): selects the left panel, shows the first widget
/// (`+0x4c`) and hides the second (`+0x50`) when they exist, then `UIState_OnActivate`.
pub fn uber_trick_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UBER_TRICK_SELECT_LEFT_PANEL, &[this, a1, a2, a3])?;
    let left = rd(c, this, UT_WIDGET_LEFT);
    if left != 0 {
        wcall(c, left, WIDGET_SET_FLAG, &[1])?;
    }
    let right = rd(c, this, UT_WIDGET_RIGHT);
    if right != 0 {
        wcall(c, right, WIDGET_SET_FLAG, &[0])?;
    }
    call(c, UISTATE_ON_ACTIVATE, &[this, a1])
}
pub fn uber_trick_on_activate_a(c: &mut Cpu) {
    adapt(c, uber_trick_on_activate_a_entry)
}

fn uber_trick_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(uber_trick_on_activate(c, this, a1, a2, a3)?))
}

/// `OVScreenEnterLodge_OnActivate` (0x1f7210): the two named widgets of the screen get their
/// flag word (`+0x18`) set to 0 and 1, then `UIState_OnActivate`. Returns the callee's `v0`.
pub fn enter_lodge_on_activate(c: &mut Cpu, this: u64, a1: u64) -> R<u64> {
    for (name, value) in [(STR_LODGE_WIDGET_A, 0), (STR_LODGE_WIDGET_B, 1)] {
        let hash = hash_of(c, name)?;
        let screen = rd(c, this, SCREEN);
        let widget = call(c, FIND_OBJECT, &[screen, hash])?;
        if widget != 0 {
            wr(c, widget, 0x18, value);
        }
    }
    call(c, UISTATE_ON_ACTIVATE, &[this, a1])
}
pub fn enter_lodge_on_activate_a(c: &mut Cpu) {
    adapt(c, enter_lodge_on_activate_a_entry)
}

fn enter_lodge_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(enter_lodge_on_activate(c, this, a1)?))
}

/// The two widget names `OVScreenEnterLodge_OnActivate` looks up.
const STR_LODGE_WIDGET_A: u32 = la(0x004a_0000, 0x23e0);
const STR_LODGE_WIDGET_B: u32 = la(0x004a_0000, 0x23e8);

/// `OVScreenEnterLodge_Shutdown` (0x1f7298): clears the state's word at `+0x50`, then
/// `cOVStateOverlay_Shutdown`. Returns the callee's `v0`.
pub fn enter_lodge_shutdown(c: &mut Cpu, this: u64) -> R<u64> {
    wr(c, this, 0x50, 0);
    call(c, OVERLAY_SHUTDOWN, &[this])
}
pub fn enter_lodge_shutdown_a(c: &mut Cpu) {
    adapt(c, enter_lodge_shutdown_a_entry)
}

fn enter_lodge_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(enter_lodge_shutdown(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenSession (ovstatemap.cpp), the small members, and OVList_Clear.

const STR_SESSION_SCREEN: u32 = la(0x0047_0000, 0x17f8);
const SESSION_FIND_FREE_SLOT: u32 = 0x001a_3bf0;
const SESSION_CANCEL: u32 = 0x001a_38c0;
const SESSION_REQUEST_TEXTURE: u32 = 0x001a_37f8;
const GET_TRACK_INFO: u32 = 0x0014_4bc0;
const SESSION_LOAD_MAP_IMAGE: u32 = 0x0020_8f10;
const SESSION_UPDATE_CONFIRM_POPUP: u32 = 0x0020_8f88;
const SESSION_CREATE_PLAYER_INDICATOR: u32 = 0x0020_96a8;
const SESSION_CREATE_MAP_INDICATORS: u32 = 0x0020_9970;
const SESSION_UPDATE_INDICATORS: u32 = 0x0020_9e78;
const SESSION_DESTROY_INDICATORS: u32 = 0x0020_a088;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

/// `OVScreenSession` fields: the indicator count (`+0xc0`), the async slot (`+0xc4`) and its
/// request word (`+0xc8`), the map picture widget (`+0xd0`), the screen (`+0xd4`), the
/// picture-hidden flag (`+0xdc`), the player indicator (`+0xe0`) and the four 8-word arrays
/// (`+0xe4` map indicators, `+0x104` their labels, `+0x184` and `+0x1a4` their data).
const SS_CONFIRM_FLAG: u32 = 0xbc;
const SS_COUNT: u32 = 0xc0;
const SS_ASYNC_SLOT: u32 = 0xc4;
const SS_REQUEST: u32 = 0xc8;
const SS_PICTURE: u32 = 0xd0;
const SS_SCREEN: u32 = 0xd4;
const SS_PICTURE_HIDDEN: u32 = 0xdc;
const SS_PLAYER_INDICATOR: u32 = 0xe0;
const SS_INDICATORS: u32 = 0xe4;
const SS_LABELS: u32 = 0x104;
const SS_ARRAY_C: u32 = 0x184;
const SS_ARRAY_D: u32 = 0x1a4;
const SS_SCALE_X: u32 = 0x1cc;
const SS_SCALE_Y: u32 = 0x1d0;
/// The async-texture manager (`app + 0x11c`), the `gp` word the scale's y starts as, the picture
/// widget's name and the screen's name hash string.
const APP_ASYNC_MANAGER: u32 = 0x11c;
const GP_SESSION_SCALE_Y: i32 = -0x5508;
const STR_SESSION_PICTURE: u32 = la(0x004a_0000, 0x25a8);
const STR_SESSION_PICTURE_ACTIVATE: u32 = la(0x0047_0000, 0xa20);
/// The `UIState` vtable the destructors store and the `OVScreenSession` vtable the constructors
/// leave behind, the `OVScreenReadPrivateMessage` vtable and the half-word the constructors copy.
const UISTATE_BASE_VTABLE: u32 = la(0x0047_0000, 0x4e08);
const SESSION_VTABLE: u32 = la(0x0047_0000, 0x3320);
const READ_MESSAGE_VTABLE: u32 = la(0x0047_0000, 0x3248);
const OVERLAY_HALFWORD: u32 = la(0x004a_0000, 0x2088);
/// Widget slot of the destructor (flags in `a1`) and of the color setter.
const WIDGET_DESTRUCT: u32 = 0x08;
const WIDGET_IS_PRESSED: u32 = 0x88;
const WIDGET_IS_HELD: u32 = 0x90;

/// `OVScreenSession_Init` (0x2086a8): creates the session screen (kept at `+0xd4`) and starts it,
/// `cOVStateOverlay_Init`, takes a free async slot, resets the flags and the indicator scale
/// (`1.0` and a `gp` word), hides the map picture widget, zeroes the four indicator arrays, and
/// then loads the map image, updates the confirm popup and creates the player and map
/// indicators. Returns the last call's `v0`.
pub fn session_init(c: &mut Cpu, this: u64) -> R<u64> {
    create_and_start_screen(c, this, STR_SESSION_SCREEN, SS_SCREEN)?;
    call(c, OVERLAY_INIT, &[this])?;
    let app = gpw(c, GP_APP);
    let manager = rd(c, app, APP_ASYNC_MANAGER);
    let slot = call(c, SESSION_FIND_FREE_SLOT, &[manager])?;
    let scale_y = gpw(c, GP_SESSION_SCALE_Y);
    wr(c, this, SS_PICTURE_HIDDEN, 0);
    wr(c, this, SS_CONFIRM_FLAG, 0);
    wr(c, this, SS_SCALE_X, 0x3f80_0000);
    wr(c, this, SS_SCALE_Y, scale_y);
    wr(c, this, SS_ASYNC_SLOT, slot);
    let hash = hash_of(c, STR_SESSION_PICTURE)?;
    let screen = rd(c, this, SS_SCREEN);
    let picture = call(c, FIND_OBJECT, &[screen, hash])?;
    wr(c, this, SS_PICTURE, picture);
    if picture != 0 {
        wcall(c, picture, WIDGET_SET_VISIBLE, &[0])?;
    }
    wr(c, this, SS_COUNT, 0);
    wr(c, this, SS_PLAYER_INDICATOR, 0);
    for i in 0..8 {
        wr(c, this, SS_INDICATORS + 4 * i, 0);
        wr(c, this, SS_LABELS + 4 * i, 0);
        wr(c, this, SS_ARRAY_C + 4 * i, 0);
        wr(c, this, SS_ARRAY_D + 4 * i, 0);
    }
    call(c, SESSION_LOAD_MAP_IMAGE, &[this])?;
    call(c, SESSION_UPDATE_CONFIRM_POPUP, &[this])?;
    call(c, SESSION_CREATE_PLAYER_INDICATOR, &[this])?;
    call(c, SESSION_CREATE_MAP_INDICATORS, &[this])
}
pub fn session_init_a(c: &mut Cpu) {
    adapt(c, session_init_a_entry)
}

fn session_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(session_init(c, this)?))
}

nop_adapter!(session_on_widget_created_a);
nop_adapter!(session_v13_a);

/// `OVScreenSession_OnActivate` (0x208b00): `UIState_OnActivate`, then the activation widget
/// (named by `STR_SESSION_PICTURE_ACTIVATE`) on the screen is flagged and hidden. Returns the
/// last call's `v0` (0 when the widget is missing).
pub fn session_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_ON_ACTIVATE, &[this, a1, a2, a3])?;
    let hash = hash_of(c, STR_SESSION_PICTURE_ACTIVATE)?;
    let screen = rd(c, this, SS_SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    if widget == 0 {
        return Ok(widget);
    }
    wcall(c, widget, WIDGET_SET_FLAG, &[0])?;
    wcall(c, widget, WIDGET_SET_VISIBLE, &[0])
}
pub fn session_on_activate_a(c: &mut Cpu) {
    adapt(c, session_on_activate_a_entry)
}

fn session_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(session_on_activate(c, this, a1, a2, a3)?))
}

/// `OVScreenSession_Shutdown` (0x208b78): cancels the async request of the session's slot,
/// destroys the indicators and shuts the overlay down. Returns the last call's `v0`.
pub fn session_shutdown(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let slot = rd(c, this, SS_ASYNC_SLOT);
    let manager = rd(c, app, APP_ASYNC_MANAGER);
    call(c, SESSION_CANCEL, &[manager, slot, a2, a3])?;
    call(c, SESSION_DESTROY_INDICATORS, &[this])?;
    call(c, OVERLAY_SHUTDOWN, &[this])
}
pub fn session_shutdown_a(c: &mut Cpu) {
    adapt(c, session_shutdown_a_entry)
}

fn session_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(session_shutdown(c, this, a2, a3)?))
}

/// `OVScreenSession_HideMapPic` (0x208bb8): marks the picture hidden (`+0xdc = 1`), clears the
/// request word and hides the picture widget (`+0xd0`) and the player indicator (`+0xe0`) when
/// they exist. Returns `1` or the last hide call's `v0`.
pub fn session_hide_map_pic(c: &mut Cpu, this: u64) -> R<u64> {
    let mut result = 1;
    wr(c, this, SS_PICTURE_HIDDEN, 1);
    let picture = rd(c, this, SS_PICTURE);
    wr(c, this, SS_REQUEST, 0);
    if picture != 0 {
        result = wcall(c, picture, WIDGET_SET_VISIBLE, &[0])?;
    }
    let indicator = rd(c, this, SS_PLAYER_INDICATOR);
    if indicator != 0 {
        result = wcall(c, indicator, WIDGET_SET_VISIBLE, &[0])?;
    }
    Ok(result)
}
pub fn session_hide_map_pic_a(c: &mut Cpu) {
    adapt(c, session_hide_map_pic_a_entry)
}

fn session_hide_map_pic_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(session_hide_map_pic(c, this)?))
}

/// `OVScreenSession_OnWidgetNotify` (0x208ef8): answers `0` for the notifications 8 and 9 and
/// `0x101` for every other one (the `a2` lane, compared as the sign-extended low word).
pub fn session_on_widget_notify(_c: &mut Cpu, notification: u64) -> u64 {
    if sub32(notification, 8) < 2 { 0 } else { 0x101 }
}
pub fn session_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, session_on_widget_notify_a_entry)
}

fn session_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let notification = a.d(2);
    Ok(Out::raw(session_on_widget_notify(c, notification)))
}

/// `OVScreenSession_LoadMapImage` (0x208f10): cancels the slot's pending request, asks the race
/// interface for the track info and requests the session texture of its first word. Clears the
/// request word. Returns the request call's `v0`.
pub fn session_load_map_image(c: &mut Cpu, this: u64) -> R<u64> {
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[instance, 0])?;
    let app = gpw(c, GP_APP);
    let slot = rd(c, this, SS_ASYNC_SLOT);
    let manager = rd(c, app, APP_ASYNC_MANAGER);
    call(c, SESSION_CANCEL, &[manager, slot])?;
    let info = call(c, GET_TRACK_INFO, &[interface])?;
    let slot = rd(c, this, SS_ASYNC_SLOT);
    let track = c.lw(info as u32);
    let result = call(c, SESSION_REQUEST_TEXTURE, &[manager, track, slot, 1])?;
    wr(c, this, SS_REQUEST, 0);
    Ok(result)
}
pub fn session_load_map_image_a(c: &mut Cpu) {
    adapt(c, session_load_map_image_a_entry)
}

fn session_load_map_image_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(session_load_map_image(c, this)?))
}

/// `OVScreenSession_PostInput` (0x209300): when the input object (`a1`) answers its slot-`0x88`
/// or slot-`0x90` query with a nonzero value, the indicators are updated. Returns the
/// indicator update's `v0`, or the second query's zero.
pub fn session_post_input(c: &mut Cpu, this: u64, input: u64, a2: u64, a3: u64) -> R<u64> {
    let mut answer = wcall(c, input, WIDGET_IS_PRESSED, &[input, a2, a3])?;
    if answer == 0 {
        answer = wcall(c, input, WIDGET_IS_HELD, &[])?;
        if answer == 0 {
            return Ok(answer);
        }
    }
    call(c, SESSION_UPDATE_INDICATORS, &[this])
}
pub fn session_post_input_a(c: &mut Cpu) {
    adapt(c, session_post_input_a_entry)
}

fn session_post_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(session_post_input(c, this, input, a2, a3)?))
}

/// The color setter shared by `SetHighlightColor` and `SetUnlockedColor` (widget slot `0x58`):
/// the widget gets the address of one of two constant colors, the flag and itself in `a2`/`a3`.
fn set_color(c: &mut Cpu, widget: u64, flag: u64, on: u32, off: u32) -> R<u64> {
    let color = if flag != 0 { on } else { off };
    wcall(c, widget, WIDGET_SET_COLOR, &[color as u64, flag, widget])
}

/// `OVScreenSession_SetHighlightColor` (0x2095e8): the highlight color for `a2` nonzero / zero.
pub fn session_set_highlight_color(c: &mut Cpu, widget: u64, flag: u64) -> R<u64> {
    set_color(
        c,
        widget,
        flag,
        la(0x004d_0000, -0x74c8),
        la(0x004d_0000, -0x74d8),
    )
}
pub fn session_set_highlight_color_a(c: &mut Cpu) {
    adapt(c, session_set_highlight_color_a_entry)
}

fn session_set_highlight_color_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    let flag = a.d(2);
    Ok(Out::raw(session_set_highlight_color(c, widget, flag)?))
}

/// `OVScreenSession_SetUnlockedColor` (0x209648): the unlocked color for `a2` nonzero / zero.
pub fn session_set_unlocked_color(c: &mut Cpu, widget: u64, flag: u64) -> R<u64> {
    set_color(
        c,
        widget,
        flag,
        la(0x004d_0000, -0x74a8),
        la(0x004d_0000, -0x74b8),
    )
}
pub fn session_set_unlocked_color_a(c: &mut Cpu) {
    adapt(c, session_set_unlocked_color_a_entry)
}

fn session_set_unlocked_color_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    let flag = a.d(2);
    Ok(Out::raw(session_set_unlocked_color(c, widget, flag)?))
}

/// `OVScreenSession_HideIndicators` (0x209fd0): hides the player indicator and the first `count`
/// (`+0xc0`, re-read after every round) map indicators and their labels. Returns the count when
/// it is not positive, else `0`.
pub fn session_hide_indicators(c: &mut Cpu, this: u64) -> R<u64> {
    let indicator = rd(c, this, SS_PLAYER_INDICATOR);
    if indicator != 0 {
        wcall(c, indicator, WIDGET_SET_VISIBLE, &[0])?;
    }
    let count = rd(c, this, SS_COUNT);
    if (count as i64) <= 0 {
        return Ok(count);
    }
    let mut i = 0u32;
    loop {
        for field in [SS_INDICATORS, SS_LABELS] {
            let widget = rd(c, this, field + 4 * i);
            if widget != 0 {
                wcall(c, widget, WIDGET_SET_VISIBLE, &[0])?;
            }
        }
        let count = rd(c, this, SS_COUNT);
        i += 1;
        if !((i as i64) < (count as i64)) {
            return Ok(0);
        }
    }
}
pub fn session_hide_indicators_a(c: &mut Cpu) {
    adapt(c, session_hide_indicators_a_entry)
}

fn session_hide_indicators_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(session_hide_indicators(c, this)?))
}

/// Hides, deletes (destructor slot with flags `3`) and clears the widget pointer at `address`.
fn destroy_widget_slot(c: &mut Cpu, address: u32) -> R<()> {
    let widget = c.lw(address);
    if widget == 0 {
        return Ok(());
    }
    wcall(c, widget, WIDGET_SET_VISIBLE, &[0])?;
    let widget = c.lw(address);
    if widget != 0 {
        wcall(c, widget, WIDGET_DESTRUCT, &[3])?;
    }
    c.sw(address, 0);
    Ok(())
}

/// `OVScreenSession_DestroyIndicators` (0x20a088): destroys the player indicator and the eight
/// map indicators and labels. Returns `0` (the last loop compare).
pub fn session_destroy_indicators(c: &mut Cpu, this: u64) -> R<u64> {
    destroy_widget_slot(c, at(this, SS_PLAYER_INDICATOR))?;
    for i in 0..8 {
        destroy_widget_slot(c, at(this, SS_INDICATORS + 4 * i))?;
        destroy_widget_slot(c, at(this, SS_LABELS + 4 * i))?;
    }
    Ok(0)
}
pub fn session_destroy_indicators_a(c: &mut Cpu) {
    adapt(c, session_destroy_indicators_a_entry)
}

fn session_destroy_indicators_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(session_destroy_indicators(c, this)?))
}

/// The `cUIState` fields the three screens' constructors set: the first word is cleared, the
/// base vtable is stored and then the screen's own, the half-word at `+0x58` is copied from the
/// overlay's constant. `extra` is the word at `+0x98`.
fn overlay_state_fields(c: &mut Cpu, this: u64, extra: u64, vtable: u32) {
    wr(c, this, 0x98, extra);
    wr(c, this, 0x48, 0);
    wr(c, this, VTABLE, UISTATE_BASE_VTABLE as u64);
    wr(c, this, 0x4c, 0);
    wr(c, this, 0x54, 0);
    let half = c.lhu(OVERLAY_HALFWORD);
    wr(c, this, VTABLE, vtable as u64);
    c.sh(at(this, 0x58), half);
}

/// `OVScreenSession_ctor` (0x2212c8): `cUIState` constructor with `a1 = 0`, then the state
/// fields. Returns `this`.
pub fn session_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0])?;
    overlay_state_fields(c, this, 0, SESSION_VTABLE);
    Ok(this)
}
pub fn session_ctor_a(c: &mut Cpu) {
    adapt(c, session_ctor_a_entry)
}

fn session_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(session_ctor(c, this)?))
}

/// `OVScreenSession_ctor_2` (0x221350): like `ctor`, but `a1` goes on to the base constructor
/// and `a2` is kept at `+0x98`. Returns `this`.
pub fn session_ctor_2(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1, a2])?;
    overlay_state_fields(c, this, a2, SESSION_VTABLE);
    Ok(this)
}
pub fn session_ctor_2_a(c: &mut Cpu) {
    adapt(c, session_ctor_2_a_entry)
}

fn session_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(session_ctor_2(c, this, a1, a2)?))
}

/// `OVScreenReadPrivateMessage_ctor` (0x221408): as `OVScreenSession_ctor` with the message
/// screen's vtable. Returns `this`.
pub fn read_message_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0])?;
    overlay_state_fields(c, this, 0, READ_MESSAGE_VTABLE);
    Ok(this)
}
pub fn read_message_ctor_a(c: &mut Cpu) {
    adapt(c, read_message_ctor_a_entry)
}

fn read_message_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(read_message_ctor(c, this)?))
}

/// `OVScreenReadPrivateMessage_ctor_2` (0x221468): as `OVScreenSession_ctor_2` with the message
/// screen's vtable. Returns `this`.
pub fn read_message_ctor_2(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1, a2])?;
    overlay_state_fields(c, this, a2, READ_MESSAGE_VTABLE);
    Ok(this)
}
pub fn read_message_ctor_2_a(c: &mut Cpu) {
    adapt(c, read_message_ctor_2_a_entry)
}

fn read_message_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(read_message_ctor_2(c, this, a1, a2)?))
}

/// The destructors of both screens (0x2213d8, 0x2214d0): the base vtable is stored back and the
/// `cUIState` destructor runs with the incoming lanes. Returns its `v0`.
pub fn overlay_state_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, UISTATE_BASE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, a1, a2, a3])
}
pub fn session_dtor_a(c: &mut Cpu) {
    adapt(c, session_dtor_a_entry)
}

fn session_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(overlay_state_dtor(c, this, a1, a2, a3)?))
}

pub fn read_message_dtor_a(c: &mut Cpu) {
    adapt(c, read_message_dtor_a_entry)
}

fn read_message_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(overlay_state_dtor(c, this, a1, a2, a3)?))
}

/// `OVList_Clear` (0x212788): frees every node of the circular list whose head is the word at
/// `list + 4` (the next node is read before the free; the head is re-read after every free) and
/// then links the head to itself. Returns the head word.
pub fn ov_list_clear(c: &mut Cpu, list: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let mut head = rd(c, list, 4);
    let mut node = c.lw(head as u32);
    if node != head {
        loop {
            let next = c.lw(node as u32);
            call(c, BUILTIN_DELETE, &[node, a1, a2, a3])?;
            head = rd(c, list, 4);
            node = next;
            if node == head {
                break;
            }
        }
        head = rd(c, list, 4);
    }
    c.sw(head as u32, head);
    let tail = rd(c, list, 4);
    c.sw((tail as u32).wrapping_add(4), tail);
    Ok(head)
}
pub fn ov_list_clear_a(c: &mut Cpu) {
    adapt(c, ov_list_clear_a_entry)
}

fn ov_list_clear_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let list = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_list_clear(c, list, a1, a2, a3)?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenSession (ovstatemap.cpp): the indicator update and the widget action handler;
// OVScreenReplayMenu_Init (ovtemplatedialog.cpp).

const SESSION_HIDE_MAP_PIC: u32 = 0x0020_8bb8;
const SESSION_SET_HIGHLIGHT_COLOR: u32 = 0x0020_95e8;
const SESSION_SET_UNLOCKED_COLOR: u32 = 0x0020_9648;
const AUDIO_RESTART_RACE_MUSIC: u32 = 0x0028_fae0;
const GAME_MODULE_REQUEST_STATE: u32 = 0x0023_1250;
const REPLAY_UPDATE_CAMERA_TEXT: u32 = 0x0020_e6b0;

/// The widget that holds the current session's number (`"SessionViewPoints"`).
const STR_SESSION_VIEW_POINTS: u32 = la(0x0047_0000, 0x1850);
/// `"ConfirmMenu_No"`, whose vector the handler sets when a session is picked.
const STR_CONFIRM_NO: u32 = la(0x0047_0000, 0x6c8);
/// The six confirm buttons the highlight toggles (`Yes_x`, `No_x`, `Yes_a`, `No_a`, `Yes_na`,
/// `No_na`).
const STR_CONFIRM_BUTTONS: [u32; 6] = [
    la(0x0047_0000, 0x6e8),
    la(0x0047_0000, 0x700),
    la(0x0047_0000, 0x718),
    la(0x0047_0000, 0x730),
    la(0x0047_0000, 0x748),
    la(0x0047_0000, 0x760),
];
/// The handler's jump table (`event - 1` in `0..7`) and its words in the image: the base is what
/// the compiled code leaves in `v0` for the events that map to "nothing to do".
const SESSION_ACTION_TABLE: u32 = la(0x0047_0000, 0x1870);
/// The confirm flag's companion words: the picked session (`+0xd8`).
const SS_PICKED: u32 = 0xd8;
/// `gp` words of the race-music handoff: the session depth counter, the mode word and the word
/// that gets a table entry; the two tables it indexes.
const GP_SESSION_DEPTH: i32 = -0x69c;
const GP_MODE: i32 = -0x9f4;
const GP_SESSION_VALUE: i32 = -0x6a0;
const SESSION_DEPTH_TABLE: u32 = 0x0053_66e8;
const SESSION_VALUE_TABLE: u32 = 0x0044_28f0;
/// The interface (slot 10) word set to the picked session.
const INTERFACE_SESSION_WORD: u32 = 0x10;
const APP_GAME_MODULE_OWNER: u32 = 0x84;

/// `OVScreenSession_UpdateIndicators` (0x209e78): shows the player indicator; the current
/// session number comes from the `"SessionViewPoints"` widget's owner (`+0xa0`, then `+0x18`;
/// `1` without one); then every map indicator is shown and its label hidden, except for the
/// current one, whose indicator is hidden and label shown. The count (`+0xc0`) is re-read every
/// round. Returns the count when it is not positive, else `0`.
pub fn session_update_indicators(c: &mut Cpu, this: u64) -> R<u64> {
    let indicator = rd(c, this, SS_PLAYER_INDICATOR);
    if indicator != 0 {
        wcall(c, indicator, WIDGET_SET_VISIBLE, &[1])?;
    }
    let hash = hash_of(c, STR_SESSION_VIEW_POINTS)?;
    let screen = rd(c, this, SS_SCREEN);
    let found = call(c, FIND_OBJECT, &[screen, hash])?;
    let owner = rd(c, found, 0xa0);
    let current = if owner == 0 { 1 } else { rd(c, owner, 0x18) };
    let count = rd(c, this, SS_COUNT);
    if (count as i64) <= 0 {
        return Ok(count);
    }
    let selected = sub32(current, 1);
    let mut i = 0u32;
    loop {
        let (indicator_visible, label_visible) = if i as u64 == selected { (0, 1) } else { (1, 0) };
        let indicator = rd(c, this, SS_INDICATORS + 4 * i);
        if indicator != 0 {
            wcall(c, indicator, WIDGET_SET_VISIBLE, &[indicator_visible])?;
        }
        let label = rd(c, this, SS_LABELS + 4 * i);
        if label != 0 {
            wcall(c, label, WIDGET_SET_VISIBLE, &[label_visible])?;
        }
        let count = rd(c, this, SS_COUNT);
        i += 1;
        if !((i as i64) < (count as i64)) {
            return Ok(0);
        }
    }
}
pub fn session_update_indicators_a(c: &mut Cpu) {
    adapt(c, session_update_indicators_a_entry)
}

fn session_update_indicators_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(session_update_indicators(c, this)?))
}

/// `OVScreenSession_OnWidgetAction` (0x208c28): the widget action handler (`a1` the widget,
/// `a2` the event, 1..7 through the jump table). `None` when there is no widget (`v0` stays as
/// the caller had it).
///
/// Event 1 (highlight): with the confirm flag set, the highlight color and the show/hide of the
/// six confirm buttons in the order of the widget's value; event 2: the unlocked color; event 5
/// (accept): without the flag it is set, the picked value saved and the confirm popup and
/// `"ConfirmMenu_No"`'s vector updated; with the flag and the widget's value nonzero it is
/// cleared and the popup updated; with the flag and the value zero the race music restarts, the
/// session counter and tables are stepped, the game module is asked for state `0xf` and the
/// indicators and map picture are removed; event 6 (back): with the flag it is cleared and the
/// popup updated, else the indicators and picture go, the top states close and the state flags
/// are set to `(flags & !0x3f00) | 0x780`. Events 3, 4 and 7 do nothing.
pub fn session_on_widget_action(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    event: u64,
    a3: u64,
) -> R<Option<u64>> {
    if a1 == 0 {
        return Ok(None);
    }
    let index = (event as u32).wrapping_sub(1);
    if index >= 7 {
        return Ok(Some(0x0047_0000));
    }
    match index {
        0 => {
            let confirm = rd(c, this, SS_CONFIRM_FLAG);
            if confirm == 0 {
                return Ok(Some(confirm));
            }
            call(c, SESSION_SET_HIGHLIGHT_COLOR, &[this, a1, 1])?;
            let kind = rd(c, a1, 0x18);
            let [yes_x, no_x, yes_a, no_a, yes_na, no_na] = STR_CONFIRM_BUTTONS;
            let plan = if kind == 0 {
                [
                    (UISTATE_SHOW_OBJECT, yes_x),
                    (UISTATE_HIDE_OBJECT, no_x),
                    (UISTATE_SHOW_OBJECT, yes_a),
                    (UISTATE_HIDE_OBJECT, no_a),
                    (UISTATE_SHOW_OBJECT, yes_na),
                    (UISTATE_HIDE_OBJECT, no_na),
                ]
            } else {
                [
                    (UISTATE_SHOW_OBJECT, no_x),
                    (UISTATE_HIDE_OBJECT, yes_x),
                    (UISTATE_SHOW_OBJECT, no_a),
                    (UISTATE_HIDE_OBJECT, yes_a),
                    (UISTATE_SHOW_OBJECT, no_na),
                    (UISTATE_HIDE_OBJECT, yes_na),
                ]
            };
            let mut result = 0;
            for (target, name) in plan {
                result = call(c, target, &[this, name as u64])?;
            }
            Ok(Some(result))
        }
        1 => {
            let confirm = rd(c, this, SS_CONFIRM_FLAG);
            if confirm == 0 {
                return Ok(Some(confirm));
            }
            Ok(Some(call(c, SESSION_SET_UNLOCKED_COLOR, &[this, a1, 1])?))
        }
        2 | 3 | 6 => Ok(Some(sx(SESSION_ACTION_TABLE))),
        4 => {
            let confirm = rd(c, this, SS_CONFIRM_FLAG);
            if confirm == 0 {
                wr(c, this, SS_CONFIRM_FLAG, 1);
                let kind = rd(c, a1, 0x18);
                wr(c, this, SS_PICKED, kind);
                call(c, SESSION_UPDATE_CONFIRM_POPUP, &[this, a1, event, a3])?;
                let hash = hash_of(c, STR_CONFIRM_NO)?;
                let screen = rd(c, this, SS_SCREEN);
                let widget = call(c, FIND_OBJECT, &[screen, hash])?;
                let result = lend(c, 0x10, |c, vector| {
                    c.sw(vector, 0x3f80_0000);
                    c.sw(vector + 4, 0);
                    c.sw(vector + 8, 0);
                    c.sw(vector + 0xc, 0);
                    wcall(c, widget, WIDGET_SET_VECTOR, &[sx(vector)])
                })?;
                return Ok(Some(result));
            }
            let kind = rd(c, a1, 0x18);
            if kind != 0 {
                wr(c, this, SS_CONFIRM_FLAG, 0);
                return Ok(Some(call(
                    c,
                    SESSION_UPDATE_CONFIRM_POPUP,
                    &[this, a1, event, a3],
                )?));
            }
            let instance = call(c, BE_GET_INSTANCE, &[])?;
            let interface = call(c, BE_GET_INTERFACE, &[instance, 10])?;
            let picked = rd(c, this, SS_PICKED);
            wr(c, interface, INTERFACE_SESSION_WORD, picked);
            let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
            call(c, AUDIO_RESTART_RACE_MUSIC, &[audio])?;
            let depth = sub32(gpw(c, GP_SESSION_DEPTH), 1);
            let depth_entry = sx(((depth as u32) << 2).wrapping_add(SESSION_DEPTH_TABLE));
            let app = gpw(c, GP_APP);
            let index = c.lw(depth_entry as u32);
            let owner = rd(c, app, APP_GAME_MODULE_OWNER);
            let value_entry = sx(((index as u32) << 2).wrapping_add(SESSION_VALUE_TABLE));
            let mode_word = gp_at(c, GP_MODE);
            c.sw(mode_word, 3);
            let value = c.lw(value_entry as u32);
            let depth_word = gp_at(c, GP_SESSION_DEPTH);
            c.sw(depth_word, depth);
            let value_word = gp_at(c, GP_SESSION_VALUE);
            c.sw(value_word, value);
            call(c, GAME_MODULE_REQUEST_STATE, &[owner, 0xf, 0, 0, depth, 3])?;
            call(c, SESSION_DESTROY_INDICATORS, &[this])?;
            Ok(Some(call(c, SESSION_HIDE_MAP_PIC, &[this])?))
        }
        5 => {
            let confirm = rd(c, this, SS_CONFIRM_FLAG);
            if confirm != 0 {
                wr(c, this, SS_CONFIRM_FLAG, 0);
                return Ok(Some(call(
                    c,
                    SESSION_UPDATE_CONFIRM_POPUP,
                    &[this, a1, event, a3],
                )?));
            }
            call(c, SESSION_DESTROY_INDICATORS, &[this, a1, event, a3])?;
            call(c, SESSION_HIDE_MAP_PIC, &[this])?;
            let engine = rd(c, this, ENGINE);
            call(
                c,
                CLOSE_TOP_STATES,
                &[addi(engine, ENGINE_STATE_MGR as i32), 1],
            )?;
            let flags = rd(c, this, STATE_FLAGS);
            wr(
                c,
                this,
                STATE_FLAGS,
                (flags & STATE_FLAGS_CLEAR) | STATE_FLAGS_SET,
            );
            Ok(Some(STATE_FLAGS_CLEAR))
        }
        _ => unreachable!("index is below 7"),
    }
}
pub fn session_on_widget_action_a(c: &mut Cpu) {
    adapt(c, session_on_widget_action_a_entry)
}

fn session_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let event = a.d(2);
    let a3 = a.d(3);
    Ok(session_on_widget_action(c, this, a1, event, a3)?.map_or(Out::VOID, Out::raw))
}

// ---------------------------------------------------------------------------------------------
// OVScreenSession (ovstatemap.cpp): the map screen's transition-in and confirm popup. The wide
// text the old bodies formatted into private stack buffers (`UStr_SprintfAsciiFmt_2`) is an
// owned `Vec<u16>` handed straight to the text setter; the small ASCII buffers (`"SessionPoint%d"`,
// `"$%d"`) are Rust strings.

const SESSION_TYPE_COUNT: u32 = 0x0015_45f8;
const PATH_FIND_NEAREST_MARKER: u32 = 0x0026_b680;
const GET_CHARACTER_ID: u32 = 0x0014_a080;
const GET_MONEY: u32 = 0x0015_0928;
/// The path data the nearest marker is searched in.
const PATH_DATA: u64 = 0x004d_33a0;
/// The point flags the transition sets per map entry (`self + 0x9c`, eight words).
const SS_POINT_FLAGS: u32 = 0x9c;
/// The widget word the labels keep their entry number in.
const WIDGET_ENTRY: u32 = 0x18;
/// Widget slots: the vector setter used by the arrows (`vt[11]`), the enable/visible pair.
const WIDGET_SET_ARROW: u32 = 0x58;
/// `"kT_MAPSessionPt"`, `"kT_CMNTopOfRun"`, `"kT_CMNBottomOfRun"`, `"kT_CMNYes"` (text ids),
/// `"ConfirmMenu"`'s popup names and the confirm widgets.
const STR_MAP_SESSION_PT: u32 = la(0x0047_0000, 0x1818);
const STR_CMN_TOP_OF_RUN: u32 = la(0x0047_0000, 0x1828);
const STR_CMN_BOTTOM_OF_RUN: u32 = la(0x0047_0000, 0x1838);
const STR_CMN_YES: u32 = la(0x0047_0000, 0xaa8);
const STR_CONFIRM_YES: u32 = la(0x0047_0000, 0x6b8);
const STR_CONFIRM_POPUP: u32 = la(0x0047_0000, 0xa60);
const STR_POPUP1: u32 = la(0x004a_0000, 0x2638);
const STR_POPUP2: u32 = la(0x004a_0000, 0x2640);
const STR_POPUP_TITLE: u32 = la(0x0047_0000, 0x1890);
const STR_CASH_AVAILABLE: u32 = la(0x0047_0000, 0x18a0);
const STR_SESSION_COST: u32 = la(0x0047_0000, 0x18b8);
const STR_EXTRA_TEXT: u32 = la(0x0047_0000, 0x18c8);
const STR_SESS_AREA: u32 = la(0x0047_0000, 0x18d8);
/// The vector word the arrows' setter is given (`0x4c8b58`).
const ARROW_VECTOR: u64 = 0x004c_8b58;

/// The UTF-16 units of the guest string at `pointer`, up to its NUL (the old formatter's `%s`).
fn read_wide_units(c: &mut Cpu, pointer: u64) -> Vec<u16> {
    let mut units = Vec::new();
    let mut address = pointer as u32;
    loop {
        let unit = c.lhu(address) as u16;
        if unit == 0 || units.len() >= 0x4000 {
            return units;
        }
        units.push(unit);
        address = address.wrapping_add(2);
    }
}

/// The string manager's lookup (`app + 0x8c`, virtual slot `0x20`) of the text named at `name`:
/// the table and its delta are read before the hash call, the function after it. Returns the
/// text's pointer (0 when there is none).
fn session_text_lookup(c: &mut Cpu, app: u64, name: u32) -> R<u64> {
    let manager = rd(c, app, 0x8c);
    let table = rd(c, manager, 4);
    let delta = c.lh(at(table, 0x20));
    let receiver = sx(at(manager, delta as u32));
    let hash = hash_of(c, name)?;
    let target = rd(c, table, 0x24) as u32;
    call(c, target, &[receiver, hash])
}

/// `OVScreenSession_TransitionIn` (0x2087f0, `cOVState_MAP_onGainTransition`): with `on` set,
/// labels the eight map entries (entries below the session count get their flag `+0x9c + 4i`
/// set and a text: the first and the last (unless there are two) a text id, the others
/// `"<name> <number>"`; the rest get the flag cleared and the label hidden and disabled),
/// selects the current location of the rider's path in the menu, updates the indicators and
/// sets the two confirm widgets' entry words and arrows. Returns `0`.
///
/// Not reproduced on purpose: the old stack buffers (a longer text than the old `0x28` units
/// overflowed into the saved registers).
pub fn session_transition_in(c: &mut Cpu, this: u64, on: u64) -> R<u64> {
    if on == 0 {
        return Ok(0);
    }
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let game_interface = call(c, BE_GET_INTERFACE, &[instance, 0])?;
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let map_interface = call(c, BE_GET_INTERFACE, &[instance, 10])?;
    let track = call(c, GET_TRACK_INFO, &[game_interface])?;
    let track_word = rd(c, track, 0);
    let count = call(c, SESSION_TYPE_COUNT, &[map_interface, track_word])?;
    for i in 0..8u32 {
        let name = format!("SessionPoint{i}");
        let screen = rd(c, this, SS_SCREEN);
        let widget = call(c, FIND_OBJECT, &[screen, hash_name(&name)])?;
        if (i as i64) < (count as i64) {
            let app = gpw(c, GP_APP);
            wr(c, this, SS_POINT_FLAGS + 4 * i, 1);
            let string = session_text_lookup(c, app, STR_MAP_SESSION_PT)?;
            if string == 0 || widget == 0 {
                continue;
            }
            let last = i as u64 == sub32(count, 1) && count != 2;
            if i == 0 || last {
                let id = if i == 0 {
                    STR_CMN_TOP_OF_RUN
                } else {
                    STR_CMN_BOTTOM_OF_RUN
                };
                let hash = hash_of(c, id)?;
                call(c, SET_TEXT_ID, &[widget, hash])?;
            } else {
                let units = read_wide_units(c, string);
                let text = ustr_sprintf_ascii_units(
                    b"%s %d",
                    &[WArg::Wide(Some(&units)), WArg::Int(i + 1)],
                );
                crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text)?;
            }
            wr(c, widget, WIDGET_ENTRY, (i + 1) as u64);
        } else {
            wr(c, this, SS_POINT_FLAGS + 4 * i, 0);
            wcall(c, widget, WIDGET_SET_VISIBLE, &[0])?;
            wcall(c, widget, WIDGET_SET_SELECTABLE, &[1])?;
        }
    }
    let hash = hash_of(c, STR_SESSION_VIEW_POINTS)?;
    let screen = rd(c, this, SS_SCREEN);
    let menu = call(c, FIND_OBJECT, &[screen, hash])?;
    let app = gpw(c, GP_APP);
    let game = rd(c, app, APP_GAME_MODULE_OWNER);
    if game != 0 {
        let scene = sx(c.read_object::<GameModule, _>(game as u32, |g| g.ai));
        let rider = sx(c.read_object::<Ai, _>(scene as u32, |a| a.riders[0]));
        let position = vcall(c, addi(rider, 0x6c0), 0, 0x28, &[])?;
        // The position vector is copied word by word into a scratch the marker search reads
        // (x, y and z only): the one stack buffer that stays, lent to that one call.
        let position = position as u32;
        let quad = c.peek_at(&[position], |c| c.bus.read128(position));
        let components = [quad as u32, (quad >> 32) as u32, (quad >> 64) as u32];
        let found = lend(c, 0x10, |c, vector| {
            for (k, word) in components.iter().enumerate() {
                c.sw(vector + 4 * k as u32, *word as u64);
            }
            call(c, PATH_FIND_NEAREST_MARKER, &[PATH_DATA, sx(vector)])
        })?;
        let index = if found == 0 {
            0
        } else {
            sub32(found, 1) & 0xff
        };
        call(c, SET_SELECTION, &[menu, index])?;
    }
    call(c, SESSION_UPDATE_INDICATORS, &[this])?;
    let hash = hash_of(c, STR_CONFIRM_YES)?;
    let screen = rd(c, this, SS_SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    if widget != 0 {
        wr(c, widget, WIDGET_ENTRY, 0);
        wcall(c, widget, WIDGET_SET_ARROW, &[ARROW_VECTOR])?;
    }
    let hash = hash_of(c, STR_CONFIRM_NO)?;
    let screen = rd(c, this, SS_SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    if widget != 0 {
        wr(c, widget, WIDGET_ENTRY, 1);
        wcall(c, widget, WIDGET_SET_ARROW, &[ARROW_VECTOR])?;
    }
    Ok(0)
}
pub fn session_transition_in_a(c: &mut Cpu) {
    adapt(c, session_transition_in_a_entry)
}

fn session_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let on = a.d(1);
    Ok(Out::raw(session_transition_in(c, this, on)?))
}

/// `OVScreenSession_UpdateConfirmPopup` (0x208f88, `cOVState_MAP_setupPopup`): with the confirm
/// flag (`+0xbc`) set it shows the popup, selects the first menu entry, fills the title
/// (`"<name>: <list entry + 1>"`), the cash and cost fields (`"$<money>"`, `"$500"`) and the
/// confirm captions and shows the `"ConfirmMenu_No"` widget; otherwise it hides the popup and
/// toggles the list and menu widgets. Returns the last call's `v0`.
///
/// Not reproduced on purpose: the old stack buffers (the title over `0x28` units and the money
/// text over 16 bytes overflowed into the neighbouring buffer and the saved registers).
pub fn session_update_confirm_popup(c: &mut Cpu, this: u64) -> R<u64> {
    let hash = hash_of(c, STR_SESSION_PICTURE_ACTIVATE)?;
    let screen = rd(c, this, SS_SCREEN);
    let menu = call(c, FIND_OBJECT, &[screen, hash])?;
    let hash = hash_of(c, STR_SESSION_VIEW_POINTS)?;
    let screen = rd(c, this, SS_SCREEN);
    let list = call(c, FIND_OBJECT, &[screen, hash])?;
    let confirm = rd(c, this, SS_CONFIRM_FLAG);
    if confirm == 0 {
        let mut result = call(c, UISTATE_HIDE_OBJECT, &[this, STR_CONFIRM_POPUP as u64])?;
        if list != 0 {
            result = wcall(c, list, WIDGET_SET_FLAG, &[1])?;
        }
        if menu != 0 {
            result = wcall(c, menu, WIDGET_SET_FLAG, &[0])?;
        }
        return Ok(result);
    }
    call(c, UISTATE_SHOW_OBJECT, &[this, STR_CONFIRM_POPUP as u64])?;
    if menu != 0 {
        call(c, SET_SELECTION, &[menu, 0])?;
    }
    let mut entries = 0u64;
    call(c, UISTATE_SHOW_OBJECT, &[this, STR_POPUP1 as u64])?;
    call(c, UISTATE_HIDE_OBJECT, &[this, STR_POPUP2 as u64])?;
    if list != 0 {
        wcall(c, list, WIDGET_SET_FLAG, &[0])?;
        entries = c.lbu(at(list, 0x95));
    }
    if menu != 0 {
        wcall(c, menu, WIDGET_SET_FLAG, &[1])?;
        wcall(c, menu, WIDGET_SET_VISIBLE, &[1])?;
    }
    let app = gpw(c, GP_APP);
    let string = session_text_lookup(c, app, STR_MAP_SESSION_PT)?;
    if string != 0 {
        let units = read_wide_units(c, string);
        let text = ustr_sprintf_ascii_units(
            b"%s: %d",
            &[WArg::Wide(Some(&units)), WArg::Int(entries as u32 + 1)],
        );
        let hash = hash_of(c, STR_POPUP_TITLE)?;
        let screen = rd(c, this, SS_SCREEN);
        let title = call(c, FIND_OBJECT, &[screen, hash])?;
        if title != 0 {
            crate::ui_runtime_support::ui_text_set_wide_string(c, title, &text)?;
        }
    }
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[instance, 0xb])?;
    let character = call(c, GET_CHARACTER_ID, &[0])?;
    let money = call(c, GET_MONEY, &[interface, 0, character])?;
    let cash = format!("${}", money as u32 as i32);
    let hash = hash_of(c, STR_CASH_AVAILABLE)?;
    let screen = rd(c, this, SS_SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    if widget != 0 {
        crate::text_support::set_string_bytes(c, widget, cash.as_bytes())?;
    }
    let hash = hash_of(c, STR_SESSION_COST)?;
    let screen = rd(c, this, SS_SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    if widget != 0 {
        crate::text_support::set_string_bytes(c, widget, b"$500")?;
    }
    let hash = hash_of(c, STR_EXTRA_TEXT)?;
    let screen = rd(c, this, SS_SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    if widget != 0 {
        let id = hash_of(c, STR_SESS_AREA)?;
        call(c, SET_TEXT_ID, &[widget, id])?;
    }
    call(
        c,
        UISTATE_HIDE_OBJECT,
        &[this, STR_CONFIRM_BUTTONS[1] as u64],
    )?;
    let hash = hash_of(c, STR_CONFIRM_YES)?;
    let screen = rd(c, this, SS_SCREEN);
    let yes = call(c, FIND_OBJECT, &[screen, hash])?;
    let hash = hash_of(c, STR_CONFIRM_NO)?;
    let screen = rd(c, this, SS_SCREEN);
    let no = call(c, FIND_OBJECT, &[screen, hash])?;
    if yes != 0 {
        let id = hash_of(c, STR_CMN_YES)?;
        call(c, SET_TEXT_ID, &[yes, id])?;
    }
    if no != 0 {
        wcall(c, no, WIDGET_SET_VISIBLE, &[1])?;
        wcall(c, no, WIDGET_SET_SELECTABLE, &[0])?;
    }
    call(c, UISTATE_SHOW_OBJECT, &[this, STR_CONFIRM_NO as u64])
}
pub fn session_update_confirm_popup_a(c: &mut Cpu) {
    adapt(c, session_update_confirm_popup_a_entry)
}

fn session_update_confirm_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(session_update_confirm_popup(c, this)?))
}

/// The widget names `OVScreenReplayMenu_Init` hides and shows.
const STR_REPLAY_SCREEN: u32 = la(0x0047_0000, 0x1a40);
const STR_REPLAY_POPUP: u32 = la(0x0047_0000, 0x1ba0);
const STR_REPLAY_HELP: u32 = la(0x0047_0000, 0x1bb0);
const STR_REPLAY_HIDE_TIMELINE: u32 = la(0x0047_0000, 0x1bc0);
const STR_REPLAY_SHOW_TIMELINE: u32 = la(0x0047_0000, 0x1bd0);
const STR_REPLAY_MENU: u32 = la(0x0047_0000, 0x1be0);
const STR_REPLAY_SAVE_OPTION: u32 = la(0x0047_0000, 0x1bf0);

/// `OVScreenReplayMenu_Init` (0x20dc68): the state's name hash (`+0xc`) is the hash of the replay
/// screen's name; the screen is created (hash computed again) and started, the overlay is
/// initialized, the popup and help widgets hidden and the timeline widgets toggled by the word at
/// `+0xa0` (zeroed first); the camera fields are set (`+0xa4`/`+0xac` = `0xf5`, `+0xa8` = 0,
/// `+0xb0` = `0x1e0`), the camera text updated, the camera flag (`+0xb4`) taken from the
/// owner's `+0x608` word, the replay menu widget flagged (`+0x90 |= 8`) and, with the camera
/// flag, selected (item 2) and the save option hidden. Returns the flag word, or the last hide
/// call's `v0`, or `0` (no save option).
pub fn replay_menu_init(c: &mut Cpu, this: u64) -> R<u64> {
    let name = hash_of(c, STR_REPLAY_SCREEN)?;
    wr(c, this, 0x0c, name);
    let engine = rd(c, this, ENGINE);
    let hash = hash_of(c, STR_REPLAY_SCREEN)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    call(c, OVERLAY_INIT, &[this])?;
    wr(c, this, 0xa0, 0);
    wr(c, this, 0x9c, 0);
    call(c, UISTATE_HIDE_OBJECT, &[this, STR_REPLAY_POPUP as u64])?;
    call(c, UISTATE_HIDE_OBJECT, &[this, STR_REPLAY_HELP as u64])?;
    let timeline = rd(c, this, 0xa0);
    if timeline == 0 {
        call(
            c,
            UISTATE_SHOW_OBJECT,
            &[this, STR_REPLAY_HIDE_TIMELINE as u64],
        )?;
        call(
            c,
            UISTATE_HIDE_OBJECT,
            &[this, STR_REPLAY_SHOW_TIMELINE as u64],
        )?;
    } else {
        call(
            c,
            UISTATE_HIDE_OBJECT,
            &[this, STR_REPLAY_HIDE_TIMELINE as u64],
        )?;
        call(
            c,
            UISTATE_SHOW_OBJECT,
            &[this, STR_REPLAY_SHOW_TIMELINE as u64],
        )?;
    }
    wr(c, this, 0xa8, 0);
    wr(c, this, 0xac, 0xf5);
    wr(c, this, 0xb0, 0x1e0);
    wr(c, this, 0xa4, 0xf5);
    call(c, REPLAY_UPDATE_CAMERA_TEXT, &[this])?;
    let app = gpw(c, GP_APP);
    let owner = rd(c, app, APP_GAME_MODULE_OWNER);
    let replay = sx(c.read_object::<GameModule, _>(owner as u32, |g| g.replay));
    let camera = read_replay(c, replay as u32, |r| r.loaded);
    wr(c, this, 0xb4, (camera != 0) as u64);
    let hash = hash_of(c, STR_REPLAY_MENU)?;
    let screen = rd(c, this, SCREEN);
    let menu = call(c, FIND_OBJECT, &[screen, hash])?;
    let flags = rd(c, menu, 0x90) | 8;
    wr(c, menu, 0x90, flags);
    let camera_flag = rd(c, this, 0xb4);
    if camera_flag == 0 {
        return Ok(flags);
    }
    if menu != 0 {
        call(c, SET_SELECTION, &[menu, 2])?;
    }
    let hash = hash_of(c, STR_REPLAY_SAVE_OPTION)?;
    let screen = rd(c, this, SCREEN);
    let option = call(c, FIND_OBJECT, &[screen, hash])?;
    if option == 0 {
        return Ok(option);
    }
    wcall(c, option, WIDGET_SET_VISIBLE, &[0])?;
    wcall(c, option, WIDGET_SET_FLAG_40, &[0])
}
pub fn replay_menu_init_a(c: &mut Cpu) {
    adapt(c, replay_menu_init_a_entry)
}

fn replay_menu_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(replay_menu_init(c, this)?))
}

/// Widget slot `0x40` of the replay menu's save option (the one beside `SetVisible`).
const WIDGET_SET_FLAG_40: u32 = 0x40;

// ---------------------------------------------------------------------------------------------
// OVScreenReadPrivateMessage (ovstatetrophy.cpp). `SetMessageText` (0x210bd8) is typed below
// (n47): its `cBXString` cell is lent to the owned string cores.

const RECV_GAME_PACKET: u32 = 0x0025_8160;
const SEND_STRING: u32 = 0x0025_8c50;
const STRLEN: u32 = 0x0041_6810;
const READ_MESSAGE_SET_TEXT: u32 = 0x0021_0bd8;
const READ_MESSAGE_OPEN_KEYBOARD: u32 = 0x0021_0f40;
const READ_MESSAGE_CREATE_KEYBOARD: u32 = 0x0021_0fa0;
const KEYBOARD_POPUP_CTOR: u32 = 0x001c_b030;
const KEYBOARD_SET_TEXT: u32 = 0x001c_b418;
const KEYBOARD_SET_STATIC_TEXT: u32 = 0x001c_cf00;
const KEYBOARD_SET_MAX_LENGTH: u32 = 0x001c_d088;
const KEYBOARD_SET_KEY_ENABLED: u32 = 0x001c_e3c8;
const KEYBOARD_SET_FUNCTION_KEYS_ENABLED: u32 = 0x001c_e468;
const TEXT_SCROLL_SET_NAV_BUTTONS: u32 = 0x003a_1310;
const OVERLAY_ON_WIDGET_ACTION: u32 = 0x0020_a6a8;
const OVERLAY_UPDATE: u32 = 0x0020_e900;

/// The game-comm object word (`gp - 0x204`).
const GP_GAME_COMM: i32 = -0x204;
/// `OVScreenReadPrivateMessage` fields: the message buffer (`+0x9c`, `0x41` bytes), the mode word
/// the keyboard creation keeps (`+0xdc`) and the keyboard popup (`+0xe0`); and the state's flag
/// word (`+0x1c`).
const RM_BUFFER: u32 = 0x9c;
const RM_MODE: u32 = 0xdc;
const RM_KEYBOARD: u32 = 0xe0;
const RM_BUFFER_SIZE: u64 = 0x41;
/// The flag word the screens leave behind: bits 8..13 cleared, `0x780` set.
const STATE_FLAGS_CLEAR: u64 = 0xffff_ffff_ffff_c0ff;
const STATE_FLAGS_SET: u64 = 0x780;
/// The screen's names and constants.
const STR_RM_SCREEN: u32 = la(0x0047_0000, 0x1ce8);
const STR_RM_TITLE: u32 = la(0x0047_0000, 0x1d00);
const STR_RM_BOX: u32 = la(0x0047_0000, 0x1d10);
const STR_RM_LEFT: u32 = la(0x0047_0000, 0x1d20);
const STR_RM_RIGHT: u32 = la(0x0047_0000, 0x1d30);
const STR_RM_UP: u32 = la(0x0047_0000, 0x1d40);
const STR_RM_SCROLL: u32 = la(0x0047_0000, -0x17f8);
const STR_RM_KEYBOARD_ALLOC: u32 = la(0x0047_0000, -0x1030);
const STR_RM_TITLE_TEXT: u32 = la(0x0053_0000, 0x4fc8);
const STR_RM_KEYBOARD_TEXT: u32 = la(0x004a_0000, 0x2560);
/// The 16 bytes of constant color data (`0x4d8d08`) the scroll widget's color words are set to.
const RM_SCROLL_COLOR: u32 = la(0x004d_0000, -0x72f8);

/// The first-use `UIText` widget slots (`SetVisible` and the vector setter at `0x58`).
const WIDGET_SET_VECTOR: u32 = 0x58;

/// `OVScreenReadPrivateMessage_Init` (0x210940): creates and starts the screen (kept at `+0x40`)
/// and, when there is one, shows the title widget (with its text), flags the box, points the box's
/// navigation words at its three buttons, sets the scroll widget up (flags, navigation buttons,
/// visibility, a `(1, 0, 0, 0)` vector lent below `sp` for its slot-`0x58` setter, 16 bytes of
/// color data and the box pointer) and runs `cOVStateOverlay_Init`. Returns that call's `v0`, or
/// `0` when the screen could not be created.
pub fn read_message_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = hash_of(c, STR_RM_SCREEN)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen == 0 {
        return Ok(screen);
    }
    call(c, START_SCREEN, &[screen, 0, 0])?;
    let title = {
        let hash = hash_of(c, STR_RM_TITLE)?;
        let owner = rd(c, this, SCREEN);
        call(c, FIND_OBJECT, &[owner, hash])?
    };
    if title != 0 {
        wcall(c, title, WIDGET_SET_VISIBLE, &[1])?;
        let app = gpw(c, GP_APP);
        let owner = rd(c, app, 0x78);
        call(c, BE_GET_INTERFACE, &[owner, 7])?;
        call(c, SET_STRING, &[title, STR_RM_TITLE_TEXT as u64])?;
    }
    let mut named = [0u64; 4];
    for (slot, name) in [STR_RM_BOX, STR_RM_LEFT, STR_RM_RIGHT, STR_RM_UP]
        .into_iter()
        .enumerate()
    {
        let hash = hash_of(c, name)?;
        let owner = rd(c, this, SCREEN);
        named[slot] = call(c, FIND_OBJECT, &[owner, hash])?;
        if slot == 0 {
            // The box's flag word is read and written right after its lookup (the box may be
            // missing: the word at address 0x14 is then the one that is changed).
            let flags = rd(c, named[0], 0x14) | 1;
            wr(c, named[0], 0x14, flags);
        }
    }
    let [box_widget, left, right, up] = named;
    wr(c, box_widget, 0x80, right);
    wr(c, box_widget, 0x7c, left);
    wr(c, box_widget, 0x88, 2);
    wr(c, box_widget, 0x84, up);
    let hash = hash_of(c, STR_RM_SCROLL)?;
    let owner = rd(c, this, SCREEN);
    let scroll = call(c, FIND_OBJECT, &[owner, hash])?;
    if scroll != 0 {
        let flags = rd(c, scroll, 0x74) | 1;
        wr(c, scroll, 0x74, flags);
        call(c, TEXT_SCROLL_SET_NAV_BUTTONS, &[scroll, 1])?;
        wcall(c, scroll, WIDGET_SET_VISIBLE, &[1])?;
        let flags = rd(c, scroll, 0x14) | 0x80;
        wr(c, scroll, 0x14, flags);
        lend(c, 0x10, |c, vector| {
            c.sw(vector, 0x3f80_0000);
            c.sw(vector + 4, 0);
            c.sw(vector + 8, 0);
            c.sw(vector + 0xc, 0);
            wcall(c, scroll, WIDGET_SET_VECTOR, &[sx(vector)])
        })?;
        // 16 bytes of color data, copied byte by byte (the old code used unaligned doubleword
        // pairs).
        let mut color = [0u8; 16];
        for (i, byte) in color.iter_mut().enumerate() {
            *byte = c.lbu(RM_SCROLL_COLOR + i as u32) as u8;
        }
        for (i, byte) in color.iter().enumerate() {
            c.sb(at(scroll, 0xa8 + i as u32), *byte as u64);
        }
        wr(c, scroll, 0xb8, box_widget);
    }
    call(c, OVERLAY_INIT, &[this])
}
pub fn read_message_init_a(c: &mut Cpu) {
    adapt(c, read_message_init_a_entry)
}

fn read_message_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(read_message_init(c, this)?))
}

/// `OVScreenReadPrivateMessage_TransitionIn` (0x210b58): when entering, a pending game packet
/// goes to `SetMessageText`, else the keyboard is opened with the default texts. Always answers
/// `1`.
pub fn read_message_transition_in(c: &mut Cpu, this: u64, entering: u64) -> R<u64> {
    if entering == 0 {
        return Ok(1);
    }
    let buffer = addi(this, RM_BUFFER as i32);
    let comm = gpw(c, GP_GAME_COMM);
    let packet = call(c, RECV_GAME_PACKET, &[comm, buffer, RM_BUFFER_SIZE])?;
    if packet != 0 {
        call(c, READ_MESSAGE_SET_TEXT, &[this, buffer, 0])?;
    } else {
        let text = STR_RM_KEYBOARD_TEXT as u64;
        call(
            c,
            READ_MESSAGE_OPEN_KEYBOARD,
            &[this, 0, text, text, 0, 0, 0x3d],
        )?;
    }
    Ok(1)
}
pub fn read_message_transition_in_a(c: &mut Cpu) {
    adapt(c, read_message_transition_in_a_entry)
}

fn read_message_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let entering = a.d(1);
    Ok(Out::raw(read_message_transition_in(c, this, entering)?))
}

/// `OVScreenReadPrivateMessage_Update` (0x210d20): `cOVStateOverlay_Update`; when the game-comm
/// object has no word at `+0x68` or none at `+0x64` the popups are closed and the state flags are
/// set to `(flags & !0x3f00) | 0x780`; then, with a screen, a pending game packet goes to
/// `SetMessageText`. Returns that call's `v0`, or the zero the packet check or the screen word
/// answered.
pub fn read_message_update(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, OVERLAY_UPDATE, &[this])?;
    let comm = gpw(c, GP_GAME_COMM);
    let mut screen;
    if comm == 0 {
        screen = rd(c, this, SCREEN);
    } else {
        let first = rd(c, comm, 0x68);
        let close = if first == 0 {
            true
        } else {
            rd(c, comm, 0x64) == 0
        };
        if close {
            let engine = rd(c, this, ENGINE);
            call(
                c,
                CLOSE_ALL_POPUPS,
                &[addi(engine, ENGINE_STATE_MGR as i32)],
            )?;
            let flags = rd(c, this, STATE_FLAGS);
            wr(
                c,
                this,
                STATE_FLAGS,
                (flags & STATE_FLAGS_CLEAR) | STATE_FLAGS_SET,
            );
        }
        screen = rd(c, this, SCREEN);
    }
    if screen == 0 {
        return Ok(screen);
    }
    let buffer = addi(this, RM_BUFFER as i32);
    let comm = gpw(c, GP_GAME_COMM);
    screen = call(c, RECV_GAME_PACKET, &[comm, buffer, RM_BUFFER_SIZE])?;
    if screen == 0 {
        return Ok(screen);
    }
    call(c, READ_MESSAGE_SET_TEXT, &[this, buffer, 0])
}
pub fn read_message_update_a(c: &mut Cpu) {
    adapt(c, read_message_update_a_entry)
}

fn read_message_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(read_message_update(c, this)?))
}

/// `OVScreenReadPrivateMessage_OnChildEvent` (0x210dd0): the keyboard popup's closing event
/// (`0x16`) for the popup this screen holds clears the held pointer. Returns `0x16` for every
/// other event, else the held pointer as it was.
pub fn read_message_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> u64 {
    if event != 0x16 {
        return 0x16;
    }
    let keyboard = rd(c, this, RM_KEYBOARD);
    if child == keyboard {
        wr(c, this, RM_KEYBOARD, 0);
    }
    keyboard
}
pub fn read_message_on_child_event_a(c: &mut Cpu) {
    adapt(c, read_message_on_child_event_a_entry)
}

fn read_message_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(read_message_on_child_event(c, this, child, event)))
}

/// `OVScreenReadPrivateMessage_OnWidgetAction` (0x210df0): with a screen, event 6 closes the top
/// states and sets the state flags (when no keyboard is open), event 5 opens the keyboard (when
/// none is open) and enables its key `0x4b`, event `0xd` takes a pending packet and sends the
/// keyboard's text (when it is not empty); every other event goes to
/// `cOVStateOverlay_OnWidgetAction`. The answers: `6` when there is no screen (the delay slot
/// of the screen test), the open keyboard's pointer, the flag mask for event 6, or the last
/// callee's `v0`.
pub fn read_message_on_widget_action(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    event: u64,
    a3: u64,
) -> R<u64> {
    let screen = rd(c, this, SCREEN);
    if screen == 0 {
        // The old body loads `v0 = 6` in the delay slot of the screen test.
        return Ok(6);
    }
    match event {
        6 => {
            let keyboard = rd(c, this, RM_KEYBOARD);
            if keyboard != 0 {
                return Ok(keyboard);
            }
            let engine = rd(c, this, ENGINE);
            call(
                c,
                CLOSE_TOP_STATES,
                &[addi(engine, ENGINE_STATE_MGR as i32), 1],
            )?;
            let flags = rd(c, this, STATE_FLAGS);
            wr(
                c,
                this,
                STATE_FLAGS,
                (flags & STATE_FLAGS_CLEAR) | STATE_FLAGS_SET,
            );
            Ok(STATE_FLAGS_CLEAR)
        }
        5 => {
            let keyboard = rd(c, this, RM_KEYBOARD);
            if keyboard != 0 {
                return Ok(keyboard);
            }
            let text = STR_RM_KEYBOARD_TEXT as u64;
            call(
                c,
                READ_MESSAGE_OPEN_KEYBOARD,
                &[this, 0, text, text, 0, 0, 0x3d],
            )?;
            let keyboard = rd(c, this, RM_KEYBOARD);
            call(c, KEYBOARD_SET_KEY_ENABLED, &[keyboard, 0x4b, 1, 2])
        }
        0xd => {
            let buffer = addi(this, RM_BUFFER as i32);
            let comm = gpw(c, GP_GAME_COMM);
            let packet = call(c, RECV_GAME_PACKET, &[comm, buffer, RM_BUFFER_SIZE])?;
            if packet != 0 {
                call(c, READ_MESSAGE_SET_TEXT, &[this, buffer, 0])?;
            }
            let keyboard = rd(c, this, RM_KEYBOARD);
            let text = addi(keyboard, 0x74);
            let length = call(c, STRLEN, &[text])?;
            if length == 0 {
                return Ok(length);
            }
            let comm = gpw(c, GP_GAME_COMM);
            call(c, SEND_STRING, &[comm, text])?;
            call(c, READ_MESSAGE_SET_TEXT, &[this, text, 1])
        }
        _ => call(c, OVERLAY_ON_WIDGET_ACTION, &[this, a1, event, a3]),
    }
}
pub fn read_message_on_widget_action_a(c: &mut Cpu) {
    adapt(c, read_message_on_widget_action_a_entry)
}

fn read_message_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let event = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(read_message_on_widget_action(
        c, this, a1, event, a3,
    )?))
}

/// `OVScreenReadPrivateMessage_OpenKeyboard` (0x210f40): creates the keyboard popup (the caller's
/// lanes shifted: `a1`, then `t0`, `t1` and `t2` as `a2`, `a3`, `t0`), sets its static text from
/// `a2` and its text from `a3`. Returns the last setter's `v0`.
pub fn read_message_open_keyboard(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
) -> R<u64> {
    call(c, READ_MESSAGE_CREATE_KEYBOARD, &[this, a1, t0, t1, t2])?;
    let popup = rd(c, this, RM_KEYBOARD);
    // `a2` and `a3` still hold the `t0` and `t1` lanes the creation call was given.
    call(c, KEYBOARD_SET_STATIC_TEXT, &[popup, a2, t0, t1])?;
    let popup = rd(c, this, RM_KEYBOARD);
    call(c, KEYBOARD_SET_TEXT, &[popup, a3, t0, t1])
}
pub fn read_message_open_keyboard_a(c: &mut Cpu) {
    adapt(c, read_message_open_keyboard_a_entry)
}

fn read_message_open_keyboard_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    let t0 = a.d(4);
    let t1 = a.d(5);
    let t2 = a.d(6);
    Ok(Out::raw(read_message_open_keyboard(
        c, this, a1, a2, a3, t0, t1, t2,
    )?))
}

/// `OVScreenReadPrivateMessage_CreateKeyboardPopup` (0x210fa0): allocates and constructs a
/// `cKeyboardPopup` (the caller's `a2` as its fourth lane, `0xf` as `t0`), keeps it at `+0xe0`
/// and pushes it on the screen owner's engine, stores `a3` in the popup (`+0x18`), sets its
/// maximum length (`t0`), enables key `0x4b`, enables the function keys, sets the popup's mode
/// word (`+0x440`) to `1` and its `+0x43c` to `0`, and keeps `a1` at `+0xdc`. Returns `1`.
pub fn read_message_create_keyboard(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
) -> R<u64> {
    let object = call(
        c,
        MEM_ALLOC_NAMED,
        &[0x444, STR_RM_KEYBOARD_ALLOC as u64, 0x100, 0],
    )?;
    let engine = rd(c, this, ENGINE);
    let popup = call(c, KEYBOARD_POPUP_CTOR, &[object, engine, this, a2, 0xf])?;
    let screen = rd(c, this, SCREEN);
    wr(c, this, RM_KEYBOARD, popup);
    let owner = rd(c, screen, 0xd0);
    let owner_engine = rd(c, owner, ENGINE);
    call(
        c,
        PUSH_POPUP,
        &[addi(owner_engine, ENGINE_STATE_MGR as i32), popup],
    )?;
    let popup = rd(c, this, RM_KEYBOARD);
    wr(c, popup, 0x18, a3);
    let popup = rd(c, this, RM_KEYBOARD);
    call(c, KEYBOARD_SET_MAX_LENGTH, &[popup, t0])?;
    let popup = rd(c, this, RM_KEYBOARD);
    wr(c, popup, 0x43c, 0);
    let popup = rd(c, this, RM_KEYBOARD);
    call(c, KEYBOARD_SET_KEY_ENABLED, &[popup, 0x4b, 1, 2])?;
    let popup = rd(c, this, RM_KEYBOARD);
    call(c, KEYBOARD_SET_FUNCTION_KEYS_ENABLED, &[popup, 1])?;
    let popup = rd(c, this, RM_KEYBOARD);
    wr(c, popup, 0x440, 1);
    wr(c, this, RM_MODE, a1);
    Ok(1)
}
pub fn read_message_create_keyboard_a(c: &mut Cpu) {
    adapt(c, read_message_create_keyboard_a_entry)
}

fn read_message_create_keyboard_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    let t0 = a.d(4);
    Ok(Out::raw(read_message_create_keyboard(
        c, this, a1, a2, a3, t0,
    )?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateProfileLoad (festateprofile.cpp), the slot widgets and the titles.
// `RefreshProfileList` and `OnWidgetAction` stay register level (see the report).

const MCMANAGER_GET: u32 = 0x0022_7f80;
const PROFILE_REFRESH_LIST: u32 = 0x0018_f2b8;
/// The memory-card manager's slot-directory object (`+0x434`, its table at offset 0).
const MC_DIRECTORY: u32 = 0x434;
/// `cFEStateProfileLoad` slots: the "has card" query (`0x150`), the state setter (`0x118`) and
/// the directory object's "is empty" query (`0x1a8`).
const PROFILE_QUERY_CARD: u32 = 0x150;
const PROFILE_SET_MODE: u32 = 0x118;
const DIRECTORY_IS_EMPTY: u32 = 0x1a8;
/// The slot widgets' slots: the enable setter (`0xc8`) and the visible setter (`0x40`).
const WIDGET_SET_ENABLED: u32 = 0xc8;
const WIDGET_SET_SELECTABLE: u32 = 0x40;
/// The seven widget names `SetupTitles` hides.
const STR_PROFILE_HIDDEN: [u32; 7] = [
    la(0x0046_0000, -0x1ce8),
    la(0x0046_0000, -0x1cd0),
    la(0x0046_0000, -0x1cb8),
    la(0x0046_0000, -0x1ca8),
    la(0x004a_0000, 0x15d0),
    la(0x004a_0000, 0x15d8),
    la(0x004a_0000, 0x1458),
];
const STR_PROFILE_ON_MENU: u32 = la(0x004a_0000, 0x1600);
const STR_PROFILE_OFF_MENU: u32 = la(0x004a_0000, 0x1608);
/// The slot widget flag the number is kept in (`+0x18`).
const WIDGET_VALUE: u32 = 0x18;

/// `cFEStateProfileLoad_RefreshSlots` (0x18f9d8): with a card and a nonempty directory the
/// mode is set to 3 and the profile list refreshed (its `v0` is answered); otherwise the six
/// `"player<n>"` slot widgets (`n` = 1..6, the names formatted and hashed natively) are
/// disabled and made selectable (`0` answered).
pub fn profile_load_refresh_slots(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let manager = call(c, MCMANAGER_GET, &[app])?;
    let has_card = vcall(c, this, VTABLE, PROFILE_QUERY_CARD, &[])?;
    if has_card != 0 {
        let directory = rd(c, manager, MC_DIRECTORY);
        let populated = vcall(c, directory, 0, DIRECTORY_IS_EMPTY, &[directory])?;
        if populated != 0 {
            wcall(c, this, PROFILE_SET_MODE, &[3])?;
            // `a1` still holds the mode the setter was given.
            return call(c, PROFILE_REFRESH_LIST, &[this, 3]);
        }
    }
    for slot in 1..7u32 {
        let hash = hash_name(&format!("player{slot}"));
        let screen = rd(c, this, SCREEN);
        let widget = call(c, FIND_OBJECT, &[screen, hash])?;
        wcall(c, widget, WIDGET_SET_ENABLED, &[0])?;
        wcall(c, widget, WIDGET_SET_SELECTABLE, &[1])?;
    }
    Ok(0)
}
pub fn profile_load_refresh_slots_a(c: &mut Cpu) {
    adapt(c, profile_load_refresh_slots_a_entry)
}

fn profile_load_refresh_slots_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(profile_load_refresh_slots(c, this)?))
}

/// Lends `text` (NUL terminated) below `sp` for one `UIText_SetString` call on `widget`.
fn set_text(c: &mut Cpu, widget: u64, text: &str) -> R<u64> {
    lend(c, 0x20, |c, buffer| {
        for (i, byte) in text.bytes().enumerate() {
            c.sb(buffer + i as u32, byte as u64);
        }
        c.sb(buffer + text.len() as u32, 0);
        call(c, SET_STRING, &[widget, sx(buffer)])
    })
}

/// `cFEStateProfileLoad_SetupTitles` (0x1902c0): hides the seven title/help widgets, sets the
/// six slot widgets' text (`"1".."6"`) and their value word (`+0x18` = `n - 1`) by their
/// `"player<n>"` names, and clears and sets the flag of the `"onmenu"` and `"offmenu"`
/// widgets (slot `0x38`). Returns the last call's `v0`.
pub fn profile_load_setup_titles(c: &mut Cpu, this: u64) -> R<u64> {
    for name in STR_PROFILE_HIDDEN {
        let hash = hash_of(c, name)?;
        let screen = rd(c, this, SCREEN);
        let widget = call(c, FIND_OBJECT, &[screen, hash])?;
        wcall(c, widget, WIDGET_SET_VISIBLE, &[0])?;
    }
    for slot in 1..7u32 {
        let text = slot.to_string();
        let hash = hash_name(&text);
        let screen = rd(c, this, SCREEN);
        let widget = call(c, FIND_OBJECT, &[screen, hash])?;
        set_text(c, widget, &text)?;
        let hash = hash_name(&format!("player{slot}"));
        let screen = rd(c, this, SCREEN);
        let widget = call(c, FIND_OBJECT, &[screen, hash])?;
        wr(c, widget, WIDGET_VALUE, (slot - 1) as u64);
    }
    let mut result = 0;
    for (name, value) in [(STR_PROFILE_ON_MENU, 0), (STR_PROFILE_OFF_MENU, 1)] {
        let hash = hash_of(c, name)?;
        let screen = rd(c, this, SCREEN);
        let widget = call(c, FIND_OBJECT, &[screen, hash])?;
        result = wcall(c, widget, WIDGET_SET_FLAG, &[value])?;
    }
    Ok(result)
}
pub fn profile_load_setup_titles_a(c: &mut Cpu) {
    adapt(c, profile_load_setup_titles_a_entry)
}

fn profile_load_setup_titles_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(profile_load_setup_titles(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// n47: the five entries held on a register-level callee's out-value: `cFEStateUberTrick_
// SetButtonIcon`, `OVScreenSession_Update`, `_CreatePlayerIndicator`, `_CreateMapIndicators` and
// `OVScreenReadPrivateMessage_SetMessageText`.
//
// * The widget size vectors (`getSize`/`setSize`/`setScale`/`setColor` are virtual slots) are
//   lent below `sp` and read back: an ABI view at a real boundary.
// * The session record the indicators read (`BEMissionInt_GetSessionInfo`'s 0x2c-byte copy) is
//   read in place by `session_bounds_value`; the old body's out-block is not reproduced.
// * The text of the private-message line is a `cBXString` cell lent to the owned `ssx3_game_bx`
//   cores (`bx_string_ctor_cstr`, `bx_string_append_cstr`, `bx_string_dtor`), which make the
//   same allocation, copy and free calls the register-level callees made.
// * The stack words the old `Update` reads as the labels' z (`sp + 8`) are only written on the
//   path that sets the picture's colour; on the other path they were stale frame memory. The
//   native code keeps a z local that is zero there.

/// `PS2` `float` constants of the functions (`0x43800000` is 256.0 and so on).
const F_256: FpuF32 = FpuF32(0x4380_0000);
const F_356: FpuF32 = FpuF32(0x43b2_0000);
const F_266: FpuF32 = FpuF32(0x4385_0000);
const F_5: FpuF32 = FpuF32(0x40a0_0000);
const F_18: FpuF32 = FpuF32(0x4190_0000);
const F_17_BITS: u32 = 0x4188_0000;
const F_18_BITS: u32 = 0x4190_0000;
const F_HALF: FpuF32 = FpuF32(0x3f00_0000);
const F_21_5: FpuF32 = FpuF32(0x41ac_0000);

/// Widget slots: `getSize` (`+0xa0`) and `setSize`/`setScale` (`+0xa8`).
const WIDGET_GET_SIZE: u32 = 0xa0;
const WIDGET_SET_SIZE: u32 = 0xa8;
/// Widget fields: the position vector (`+0x44`), the flag word (`+0x14`), the icon's flag
/// struct (`+0x74`), its words at `+0x78`/`+0x7c`.
const WIDGET_POSITION: u32 = 0x44;
const WIDGET_FLAGS: u32 = 0x14;

/// `OVScreenSession` fields of the update: the fade (`+0xcc`), the label positions (`+0x124`).
const SS_FADE: u32 = 0xcc;
const SS_ICON_POS: u32 = 0x124;
/// The pulse (`+0x1cc` value, `+0x1d0` velocity) is what `SS_SCALE_X`/`SS_SCALE_Y` name.
const SS_BOB: u32 = SS_SCALE_X;
const SS_BOB_VELOCITY: u32 = SS_SCALE_Y;
/// `gp` words: the fade step (`0.1`), the pulse's fall (`-0.16`) and rise (`0.16`) velocities.
const GP_FADE_STEP: i32 = -0x5504;
const GP_BOB_FALL: i32 = -0x5500;
const GP_BOB_RISE: i32 = -0x54fc;
/// The async file manager's status call and its entries (`0x11c` bytes, the data word at `+0x110`).
const ASYNC_FILE_STATUS: u32 = 0x001a_39c0;
/// The picture widget: the colour words it is copied from (`+0x1c`..); every widget's image
/// words (`+0x78`, `+0x7c`).
const PICTURE_COLOUR: u32 = 0x1c;
const WIDGET_IMAGE: u32 = 0x78;

/// The indicator builders' callees.
const WIDGET_BASE_CTOR: u32 = 0x0039_fb30;
const ICON_FLAGS_CTOR: u32 = 0x0021_ccc8;
const SET_TEXTURE: u32 = 0x0039_9730;
const LIST_APPEND: u32 = 0x0039_7910;
const TRACK_MARKER_COUNT: u32 = 0x0015_45f8;
const PATH_HAS_MARKER: u32 = 0x0026_b598;
const PATH_FIND_MARKER: u32 = 0x0026_b5e0;
/// The icon widget class's vtable (`0x494aa8`), its size, the allocation arena word and the
/// screen's object list (`screen + 0xb4`).
const ICON_VTABLE: u32 = la(0x0049_0000, 0x4aa8);
const ICON_SIZE: u64 = 0x88;
const ICON_ARENA: u64 = 0x2000_0000;
const SCREEN_LIST: i32 = 0xb4;
/// The track's path data (`0x4d33a0`) and the allocation and texture names of the icons.
const TRACK_PATH: u64 = la(0x004d_0000, 0x33a0) as u64;
const STR_PLAYER_ALLOC: u32 = la(0x0047_0000, 0x18f0);
const STR_PLAYER_TEXTURE: u32 = la(0x0047_0000, 0x1908);
const STR_MARKER_A_ALLOC: u32 = la(0x0047_0000, 0x1918);
const STR_MARKER_A_TEXTURE: u32 = la(0x0047_0000, 0x1930);
const STR_MARKER_B_ALLOC: u32 = la(0x0047_0000, 0x1940);
const STR_MARKER_B_TEXTURE: u32 = la(0x0047_0000, 0x1958);
/// `BEMissionInt_GetSessionInfo`'s data: 22 records of `0x2c` bytes at `0x440770` (the id word
/// first, the map bounds minX, minY, maxX, maxY at `+0x1c`).
const SESSION_TABLE: u32 = 0x0044_0770;
const SESSION_STRIDE: u32 = 0x2c;
const SESSION_COUNT: u32 = 22;
const SESSION_BOUNDS: [u32; 4] = [0x1c, 0x20, 0x24, 0x28];
/// The player indicator's source: the rider's position vector is behind `rider + 0x6c0`,
/// virtual slot `0x28`.
const RIDER_POSITION_OBJECT: i32 = 0x6c0;
const RIDER_POSITION_SLOT: u32 = 0x28;
/// The private-message line: the app's interface table (`+0x78`), the scroll text setter and
/// text-scroll layout, the two prefixes (`0x534fb8` with the flag, `STR_RM_TITLE_TEXT` without)
/// and the separator.
const APP_INTERFACES: u32 = 0x78;
const SCROLL_SET_STRING: u32 = 0x003a_19f8;
const TEXT_SCROLL_LAYOUT: u32 = 0x001a_83d8;
const STR_PM_PREFIX_FLAG: u32 = la(0x0053_0000, 0x4fb8);
const STR_PM_SEPARATOR: u32 = la(0x004a_0000, 0x2710);

/// The float word at `base + field`.
fn float_at(c: &mut Cpu, base: u64, field: u32) -> FpuF32 {
    FpuF32(c.lw(at(base, field)) as u32)
}

/// Store a float word.
fn put_float(c: &mut Cpu, address: u32, value: FpuF32) {
    c.sw(address, value.0 as u64);
}

/// `cFEStateUberTrick_SetButtonIcon` (0x183d08): without a texture element the icon widget is
/// hidden; with one its size becomes the element's UV width and height times `scale * 256` (the
/// widget's current size vector, lent below `sp`, keeps its z word) and the widget is shown. The size
/// vector is lent to the virtual `getSize` and `setSize` slots: an ABI view at a real boundary.
/// Returns the last call's `v0`.
pub fn uber_trick_set_button_icon(c: &mut Cpu, this: u64, element: u64, scale: FpuF32) -> R<u64> {
    if element == 0 {
        return wcall(c, this, WIDGET_SET_VISIBLE, &[0]);
    }
    lend(c, 0x10, |c, size| {
        wcall(c, this, WIDGET_GET_SIZE, &[sx(size)])?;
        let [top, left, right, bottom] = read_texture_element(c, element as u32, |e| {
            [e.top, e.left, e.right, e.bottom].map(FpuF32::from_f32)
        });
        let factor = scale * F_256;
        let height = (bottom - top) * factor;
        let width = (right - left) * factor;
        put_float(c, size + 4, height);
        put_float(c, size, width);
        wcall(c, this, WIDGET_SET_SIZE, &[sx(size)])?;
        wcall(c, this, WIDGET_SET_VISIBLE, &[1])
    })
}

/// The adapter: `a0` the widget, `a1` the texture element, `f12` the scale.
pub fn uber_trick_set_button_icon_a(c: &mut Cpu) {
    adapt(c, uber_trick_set_button_icon_a_entry)
}

fn uber_trick_set_button_icon_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let element = a.d(1);
    let scale = a.f(0);
    Ok(Out::raw(uber_trick_set_button_icon(
        c, this, element, scale,
    )?))
}

/// `(float)(unsigned int)v` as the PS2 code makes it: values with the top bit set are halved
/// (keeping the low bit), converted and doubled.
fn unsigned_to_float(v: u32) -> FpuF32 {
    if (v as i32) >= 0 {
        FpuF32::from_i32(v as i32)
    } else {
        let half = FpuF32::from_i32(((v >> 1) | (v & 1)) as i32);
        half + half
    }
}

/// The picture pixel (x or y) `bias` added, as a float with the icon's half size taken off.
fn pixel_float(pixel: i32, bias: u32) -> FpuF32 {
    unsigned_to_float((pixel as u32).wrapping_add(bias)) - F_5
}

/// Owned core of `BEMissionInt_GetSessionInfo`'s lookup, read in place: the bounds (minX, minY,
/// maxX, maxY) of the session record whose id word is `id` (the first record when none is).
fn session_bounds_value(c: &mut Cpu, id: u64) -> [FpuF32; 4] {
    let mut record = SESSION_TABLE;
    for k in 0..SESSION_COUNT {
        let candidate = SESSION_TABLE.wrapping_add(k * SESSION_STRIDE);
        if c.lw(candidate) == id {
            record = candidate;
            break;
        }
    }
    SESSION_BOUNDS.map(|offset| FpuF32(c.lw(record.wrapping_add(offset)) as u32))
}

/// The picture pixels a world position (x, y) lands on: `|(p - min) / (max - min)|` of each axis
/// times the picture size (356 by 266), truncated.
fn map_pixels(x: FpuF32, y: FpuF32, bounds: [FpuF32; 4]) -> (i32, i32) {
    let [min_x, min_y, max_x, max_y] = bounds;
    let axis = |p: FpuF32, min: FpuF32, max: FpuF32, size: FpuF32| {
        let ratio = (p - min).div(max - min);
        let ratio = if ratio.lt(FpuF32::ZERO) {
            -ratio
        } else {
            ratio
        };
        (ratio * size).to_i32()
    };
    (axis(x, min_x, max_x, F_356), axis(y, min_y, max_y, F_266))
}

/// Allocates one indicator icon (`0x88` bytes), constructs it on the session's screen with the
/// icon vtable and flag struct, and stores it in the word at `slot`.
fn new_icon(c: &mut Cpu, this: u64, name: u32, slot: u32) -> R<()> {
    let object = call(c, MEM_ALLOC_NAMED, &[ICON_SIZE, name as u64, ICON_ARENA, 0])?;
    let screen = rd(c, this, SS_SCREEN);
    call(c, WIDGET_BASE_CTOR, &[object, screen, 0])?;
    wr(c, object, VTABLE, ICON_VTABLE as u64);
    call(c, ICON_FLAGS_CTOR, &[addi(object, 0x74)])?;
    wr(c, object, WIDGET_IMAGE, u64::MAX);
    c.sw(slot, object);
    wr(c, object, WIDGET_IMAGE + 4, 0);
    Ok(())
}

/// Moves the icon held at `slot` to (x, y, z).
fn set_icon_position(c: &mut Cpu, slot: u32, x: FpuF32, y: FpuF32, z: u32) {
    let object = c.lw(slot);
    put_float(c, at(object, WIDGET_POSITION), x);
    put_float(c, at(object, WIDGET_POSITION + 4), y);
    c.sw(at(object, WIDGET_POSITION + 8), z as u64);
}

/// Scales the icon held at `slot` (`size` a float word, both axes), gives it its texture, hides
/// it, sets its layer bits (`kind`) and appends it to the screen's object list. The scale
/// vector is lent to the virtual slot. Returns the append's `v0`.
fn finish_icon(c: &mut Cpu, this: u64, slot: u32, size: u32, texture: u32, kind: u32) -> R<u64> {
    let object = c.lw(slot);
    lend(c, 0x10, |c, scale| {
        c.sw(scale, size as u64);
        c.sw(scale + 4, size as u64);
        c.sw(scale + 8, 0);
        c.sw(scale + 12, 0);
        wcall(c, object, WIDGET_SET_SIZE, &[sx(scale)])
    })?;
    let hash = hash_of(c, texture)?;
    let object = c.lw(slot);
    call(c, SET_TEXTURE, &[object, hash])?;
    let object = c.lw(slot);
    wcall(c, object, WIDGET_SET_VISIBLE, &[0])?;
    let object = c.lw(slot);
    let flags = c.lw(at(object, WIDGET_FLAGS)) as u32;
    c.sw(
        at(object, WIDGET_FLAGS),
        ((flags & 0xffff_e0ff) | kind) as u64,
    );
    let screen = rd(c, this, SS_SCREEN);
    let object = c.lw(slot);
    call(c, LIST_APPEND, &[addi(screen, SCREEN_LIST), object])
}

/// `OVScreenSession_Update` (0x209370): `cOVStateOverlay_Update`; while the picture is not
/// hidden: with a request the picture fades in (`+0.1` per tick up to 1, its colour vector is
/// the picture's own words with the fade as the first) and is shown, without one the fade is
/// cleared and the picture hidden; once the async file is ready (status 3) and nothing was
/// requested, the loaded data word goes to the picture and the request is raised; then the
/// pulse (`+0x1cc` stepped by `+0x1d0`, which flips at 21.5 and 18) scales the eight labels
/// (`+0x104`) and moves them off their positions (`+0x124`) by half the pulse's excess over 18.
/// Returns the last call's or loaded word's `v0` (the picture-hidden word on the early exit).
pub fn session_update(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, OVERLAY_UPDATE, &[this])?;
    let hidden = rd(c, this, SS_PICTURE_HIDDEN);
    if hidden != 0 {
        return Ok(hidden);
    }
    // The labels' z word: the picture colour's third word when the request path ran (the old
    // body's `sp + 8`), else the stale stack word, which is zero here.
    let mut label_z = 0u32;
    if rd(c, this, SS_REQUEST) == 0 {
        wr(c, this, SS_FADE, 0);
        let picture = rd(c, this, SS_PICTURE);
        wcall(c, picture, WIDGET_SET_VISIBLE, &[0])?;
    } else {
        let mut fade = float_at(c, this, SS_FADE);
        if fade.lt(FpuF32::ONE) {
            let step = FpuF32(gpw(c, GP_FADE_STEP) as u32);
            let rate = ssx3_game_base::tick::rate(c);
            // One authored 60 Hz frame's worth of alpha: scaled so the fade still takes ten
            // frames of wall time at other rates.
            let step = if rate == 60 {
                step
            } else {
                step * FpuF32::from_f32(60.0f32 / rate as f32)
            };
            fade = fade + step;
            put_float(c, at(this, SS_FADE), fade);
        }
        let picture = rd(c, this, SS_PICTURE);
        // The colour vector lent to the virtual `setColor` slot (an ABI view at a real
        // boundary): the fade, then the picture's words at `+0x20`, `+0x24`, `+0x28`.
        label_z = lend(c, 0x10, |c, colour| -> R<u32> {
            for k in 1..4u32 {
                let word = c.lw(at(picture, PICTURE_COLOUR + 4 * k));
                c.sw(colour + 4 * k, word);
            }
            c.sw(colour, fade.0 as u64);
            wcall(c, picture, WIDGET_SET_COLOR, &[sx(colour)])?;
            Ok(c.lw(colour + 8) as u32)
        })?;
        let picture = rd(c, this, SS_PICTURE);
        wcall(c, picture, WIDGET_SET_VISIBLE, &[1])?;
    }
    let app = gpw(c, GP_APP);
    let slot = rd(c, this, SS_ASYNC_SLOT);
    let manager = rd(c, app, APP_ASYNC_MANAGER);
    let status = call(c, ASYNC_FILE_STATUS, &[manager, slot])?;
    if status == 3 && rd(c, this, SS_REQUEST) == 0 {
        let picture = rd(c, this, SS_PICTURE);
        if picture != 0 {
            let slot = rd(c, this, SS_ASYNC_SLOT);
            let data = fe_async_manager_texture_id(c, manager, slot);
            wr(c, picture, WIDGET_IMAGE + 4, 0);
            wr(c, picture, WIDGET_IMAGE, data);
            wr(c, this, SS_REQUEST, 1);
            wr(c, this, SS_FADE, 0);
        }
    }
    // The pulse flips at its ends.
    let velocity = float_at(c, this, SS_BOB_VELOCITY);
    let bob = float_at(c, this, SS_BOB);
    if FpuF32::ZERO.lt(velocity) {
        if F_21_5.lt(bob) {
            let fall = gpw(c, GP_BOB_FALL);
            wr(c, this, SS_BOB_VELOCITY, fall);
        }
    } else if bob.lt(F_18) {
        let rise = gpw(c, GP_BOB_RISE);
        wr(c, this, SS_BOB_VELOCITY, rise);
    }
    let bob = float_at(c, this, SS_BOB);
    let velocity = float_at(c, this, SS_BOB_VELOCITY);
    put_float(c, at(this, SS_BOB), bob + velocity);
    let mut result = 0;
    for i in 0..8u32 {
        let slot = at(this, SS_LABELS).wrapping_add(4 * i);
        let icon = c.lw(slot);
        result = icon;
        if icon == 0 {
            continue;
        }
        let bob = float_at(c, this, SS_BOB);
        let position = at(this, SS_ICON_POS).wrapping_add(12 * i);
        let x = FpuF32(c.lw(position) as u32);
        let y = FpuF32(c.lw(position + 4) as u32);
        let offset = (bob - F_18) * F_HALF;
        put_float(c, at(icon, WIDGET_POSITION), x - offset);
        put_float(c, at(icon, WIDGET_POSITION + 4), y - offset);
        c.sw(at(icon, WIDGET_POSITION + 8), label_z as u64);
        let icon = c.lw(slot);
        let bob = float_at(c, this, SS_BOB);
        result = lend(c, 0x10, |c, scale| {
            c.sw(scale, bob.0 as u64);
            c.sw(scale + 4, bob.0 as u64);
            c.sw(scale + 8, 0);
            c.sw(scale + 12, 0);
            wcall(c, icon, WIDGET_SET_SIZE, &[sx(scale)])
        })?;
    }
    Ok(result)
}
pub fn session_update_a(c: &mut Cpu) {
    adapt(c, session_update_a_entry)
}

fn session_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(session_update(c, this)?))
}

/// The two interface objects the indicator builders look up: the map interface (`10`) and the
/// game interface (`0`).
fn indicator_interfaces(c: &mut Cpu) -> R<(u64, u64)> {
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let map = call(c, BE_GET_INTERFACE, &[instance, 10])?;
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let game = call(c, BE_GET_INTERFACE, &[instance, 0])?;
    Ok((map, game))
}

/// `OVScreenSession_CreatePlayerIndicator` (0x2096a8): the rider's position (the position
/// object behind the rider, virtual slot `0x28`) is mapped onto the picture by the session's
/// bounds; the icon is built there (17 by 17, hidden, layer bits `0xd00`), kept at `+0xe0` and
/// appended to the screen's list. Returns the append's `v0`.
pub fn session_create_player_indicator(c: &mut Cpu, this: u64) -> R<u64> {
    let (_map, game) = indicator_interfaces(c)?;
    let picture = rd(c, this, SS_PICTURE);
    let app = gpw(c, GP_APP);
    let z = c.lw(at(picture, WIDGET_POSITION + 8)) as u32;
    let owner = rd(c, app, APP_GAME_MODULE_OWNER);
    // The game module and the AI are typed state: their blocks can be stale.
    let scene = sx(c.read_object::<GameModule, _>(owner as u32, |g| g.ai));
    let rider = sx(c.read_object::<Ai, _>(scene as u32, |a| a.riders[0]));
    let position = vcall(
        c,
        addi(rider, RIDER_POSITION_OBJECT),
        0,
        RIDER_POSITION_SLOT,
        &[],
    )?;
    // It lies in the rider.
    let (x, y) = c.peek_at(&[position as u32], |c| {
        (float_at(c, position, 0), float_at(c, position, 4))
    });
    let track = call(c, GET_TRACK_INFO, &[game])?;
    let id = rd(c, track, 0);
    let (pixel_x, pixel_y) = map_pixels(x, y, session_bounds_value(c, id));
    let slot = at(this, SS_PLAYER_INDICATOR);
    new_icon(c, this, STR_PLAYER_ALLOC, slot)?;
    set_icon_position(
        c,
        slot,
        pixel_float(pixel_x, 0xfc),
        pixel_float(pixel_y, 0x61),
        z,
    );
    finish_icon(c, this, slot, F_17_BITS, STR_PLAYER_TEXTURE, 0xd00)
}
pub fn session_create_player_indicator_a(c: &mut Cpu) {
    adapt(c, session_create_player_indicator_a_entry)
}

fn session_create_player_indicator_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(session_create_player_indicator(c, this)?))
}

/// `OVScreenSession_CreateMapIndicators` (0x209970): counts the track's path markers
/// (`+0xc0`), and for each marker the path data has builds two icons at the marker's
/// position mapped onto the picture (18 by 18, hidden): the marker (layer bits `0xb00`, in
/// `+0xe4`) and its label (`0xc00`, in `+0x104`, whose position is also kept at `+0x124`).
/// Returns `0` after the loop, the count when there is none.
pub fn session_create_map_indicators(c: &mut Cpu, this: u64) -> R<u64> {
    let (map, game) = indicator_interfaces(c)?;
    // The interfaces were kept in stack words: whole registers become sign-extended words.
    let map = sx(map as u32);
    let game = sx(game as u32);
    let track = call(c, GET_TRACK_INFO, &[game])?;
    let id = rd(c, track, 0);
    let count = call(c, TRACK_MARKER_COUNT, &[map, id])?;
    wr(c, this, SS_COUNT, count);
    let picture = rd(c, this, SS_PICTURE);
    let z = c.lw(at(picture, WIDGET_POSITION + 8)) as u32;
    if (count as i64) <= 0 {
        return Ok(count);
    }
    let mut index = 0u32;
    loop {
        let number = sx(index.wrapping_add(1));
        let has = call(c, PATH_HAS_MARKER, &[TRACK_PATH, 2, number])?;
        if has != 0 {
            let marker = call(c, PATH_FIND_MARKER, &[TRACK_PATH, 2, number])?;
            let x = float_at(c, marker, 8);
            let y = float_at(c, marker, 0x0c);
            let track = call(c, GET_TRACK_INFO, &[game])?;
            let id = rd(c, track, 0);
            let (pixel_x, pixel_y) = map_pixels(x, y, session_bounds_value(c, id));
            let (icon_x, icon_y) = (pixel_float(pixel_x, 0xfc), pixel_float(pixel_y, 0x61));
            let marker_slot = at(this, SS_INDICATORS).wrapping_add(index << 2);
            new_icon(c, this, STR_MARKER_A_ALLOC, marker_slot)?;
            set_icon_position(c, marker_slot, icon_x, icon_y, z);
            finish_icon(c, this, marker_slot, F_18_BITS, STR_MARKER_A_TEXTURE, 0xb00)?;
            let label_slot = at(this, SS_LABELS).wrapping_add(index << 2);
            new_icon(c, this, STR_MARKER_B_ALLOC, label_slot)?;
            let kept = at(this, SS_ICON_POS).wrapping_add(index.wrapping_mul(12));
            put_float(c, kept, icon_x);
            put_float(c, kept + 4, icon_y);
            c.sw(kept + 8, z as u64);
            let (kept_x, kept_y) = (FpuF32(c.lw(kept) as u32), FpuF32(c.lw(kept + 4) as u32));
            let kept_z = c.lw(kept + 8) as u32;
            set_icon_position(c, label_slot, kept_x, kept_y, kept_z);
            finish_icon(c, this, label_slot, F_18_BITS, STR_MARKER_B_TEXTURE, 0xc00)?;
        }
        index = index.wrapping_add(1);
        let count = rd(c, this, SS_COUNT);
        if (sx(index) as i64) >= (count as i64) {
            return Ok(0);
        }
    }
}
pub fn session_create_map_indicators_a(c: &mut Cpu) {
    adapt(c, session_create_map_indicators_a_entry)
}

fn session_create_map_indicators_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(session_create_map_indicators(c, this)?))
}

/// `OVScreenReadPrivateMessage_SetMessageText` (0x210bd8): finds the scroll widget by name on the
/// screen; without it returns the app word. Otherwise (after the app's interface 7 lookup, whose
/// result is not used) the line `prefix + separator + name` (the long prefix with `flag`, the
/// short one without) is built in a `cBXString` cell lent to the owned string cores, handed to
/// the scroll's text setter and released; the widget's layout is then redone from its three
/// halfword fields (`+0xc8`, `+0xc4`, `+0xc6`). Returns the layout call's `v0`.
pub fn read_message_set_text(c: &mut Cpu, this: u64, name: u64, flag: u64) -> R<u64> {
    let hash = hash_of(c, STR_RM_SCROLL)?;
    let screen = rd(c, this, SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    let app = gpw(c, GP_APP);
    if widget == 0 {
        return Ok(app);
    }
    let area = c.lhu(at(widget, 0xc8));
    let column = c.lhu(at(widget, 0xc4));
    let row = c.lhu(at(widget, 0xc6));
    let interfaces = rd(c, app, APP_INTERFACES);
    call(c, BE_GET_INTERFACE, &[interfaces, 7])?;
    let prefix = if flag == 0 {
        STR_RM_TITLE_TEXT
    } else {
        STR_PM_PREFIX_FLAG
    };
    lend(c, 0x10, |c, cell| {
        let cell = sx(cell);
        ssx3_game_bx::bxstring::bx_string_ctor_cstr(c, cell, prefix as u64)?;
        ssx3_game_bx::bxstring::bx_string_append_cstr(c, cell, STR_PM_SEPARATOR as u64)?;
        ssx3_game_bx::bxstring::bx_string_append_cstr(c, cell, name)?;
        let text = rd(c, cell, 0);
        call(c, SCROLL_SET_STRING, &[widget, text])?;
        ssx3_game_bx::bxstring::bx_string_dtor(c, cell, 2)
    })?;
    call(
        c,
        TEXT_SCROLL_LAYOUT,
        &[widget, 0x1e, 8, area, column, row, 0, 1],
    )
}
pub fn read_message_set_text_a(c: &mut Cpu) {
    adapt(c, read_message_set_text_a_entry)
}

fn read_message_set_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    let flag = a.d(2);
    Ok(Out::raw(read_message_set_text(c, this, name, flag)?))
}

// ---------------------------------------------------------------------------------------------
// Candidates.

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
/// cFEStateUberTrick_SetButtonIcon called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_uber_trick_set_button_icon_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00183d08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(uber_trick_set_button_icon_a)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let element = ssx3_ee_rt::cpu::sx(x1);
        let scale = ssx3_game_base::ps2f::FpuF32(f0);
        if let Ok(value) = uber_trick_set_button_icon(c, this, element, scale) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_49b0, uber_trick_init_a, "cFEStateUberTrick_Init"),
    (
        0x0018_4b70,
        uber_trick_shutdown_a,
        "cFEStateUberTrick_Shutdown",
    ),
    (
        0x0018_4be0,
        uber_trick_on_activate_a,
        "cFEStateUberTrick_OnActivate",
    ),
    (
        0x0018_f9d8,
        profile_load_refresh_slots_a,
        "cFEStateProfileLoad_RefreshSlots",
    ),
    (
        0x0019_02c0,
        profile_load_setup_titles_a,
        "cFEStateProfileLoad_SetupTitles",
    ),
    (
        0x001b_fbb8,
        online_main_menu_ctor_a,
        "cFEStateOnlineMainMenu_ctor",
    ),
    (0x001d_5038, relogin_ctor_a, "cFEStateRelogin_ctor"),
    (0x001d_5078, relogin_init_a, "cFEStateRelogin_Init"),
    (
        0x001d_50e0,
        relogin_on_widget_created_a,
        "cFEStateRelogin_OnWidgetCreated",
    ),
    (0x001d_5138, relogin_v31_a, "cFEStateRelogin_v31"),
    (
        0x001d_5240,
        relogin_on_child_event_a,
        "cFEStateRelogin_OnChildEvent",
    ),
    (0x001d_5280, relogin_v33_a, "cFEStateRelogin_v33"),
    (
        0x001f_7210,
        enter_lodge_on_activate_a,
        "OVScreenEnterLodge_OnActivate",
    ),
    (
        0x001f_7298,
        enter_lodge_shutdown_a,
        "OVScreenEnterLodge_Shutdown",
    ),
    (0x0020_86a8, session_init_a, "OVScreenSession_Init"),
    (
        0x0020_87e8,
        session_on_widget_created_a,
        "OVScreenSession_OnWidgetCreated",
    ),
    (
        0x0020_8b00,
        session_on_activate_a,
        "OVScreenSession_OnActivate",
    ),
    (0x0020_8b78, session_shutdown_a, "OVScreenSession_Shutdown"),
    (
        0x0020_8bb8,
        session_hide_map_pic_a,
        "OVScreenSession_HideMapPic",
    ),
    (
        0x0020_8c28,
        session_on_widget_action_a,
        "OVScreenSession_OnWidgetAction",
    ),
    (
        0x0020_8ef8,
        session_on_widget_notify_a,
        "OVScreenSession_OnWidgetNotify",
    ),
    (
        0x0020_8f10,
        session_load_map_image_a,
        "OVScreenSession_LoadMapImage",
    ),
    (
        0x0020_9300,
        session_post_input_a,
        "OVScreenSession_PostInput",
    ),
    (
        0x0020_95e8,
        session_set_highlight_color_a,
        "OVScreenSession_SetHighlightColor",
    ),
    (
        0x0020_9648,
        session_set_unlocked_color_a,
        "OVScreenSession_SetUnlockedColor",
    ),
    (
        0x0020_9e78,
        session_update_indicators_a,
        "OVScreenSession_UpdateIndicators",
    ),
    (
        0x0020_9fd0,
        session_hide_indicators_a,
        "OVScreenSession_HideIndicators",
    ),
    (
        0x0020_a088,
        session_destroy_indicators_a,
        "OVScreenSession_DestroyIndicators",
    ),
    (0x0020_dc68, replay_menu_init_a, "OVScreenReplayMenu_Init"),
    (
        0x0021_0940,
        read_message_init_a,
        "OVScreenReadPrivateMessage_Init",
    ),
    (
        0x0021_0b58,
        read_message_transition_in_a,
        "OVScreenReadPrivateMessage_TransitionIn",
    ),
    (
        0x0021_0d20,
        read_message_update_a,
        "OVScreenReadPrivateMessage_Update",
    ),
    (
        0x0021_0dd0,
        read_message_on_child_event_a,
        "OVScreenReadPrivateMessage_OnChildEvent",
    ),
    (
        0x0021_0df0,
        read_message_on_widget_action_a,
        "OVScreenReadPrivateMessage_OnWidgetAction",
    ),
    (
        0x0021_0f40,
        read_message_open_keyboard_a,
        "OVScreenReadPrivateMessage_OpenKeyboard",
    ),
    (
        0x0021_0fa0,
        read_message_create_keyboard_a,
        "OVScreenReadPrivateMessage_CreateKeyboardPopup",
    ),
    (0x0021_2788, ov_list_clear_a, "OVList_Clear"),
    (0x0022_12c8, session_ctor_a, "OVScreenSession_ctor"),
    (0x0022_1350, session_ctor_2_a, "OVScreenSession_ctor_2"),
    (0x0022_13d8, session_dtor_a, "OVScreenSession_dtor"),
    (0x0022_1400, session_v13_a, "OVScreenSession_v13"),
    (
        0x0022_1408,
        read_message_ctor_a,
        "OVScreenReadPrivateMessage_ctor",
    ),
    (
        0x0022_1468,
        read_message_ctor_2_a,
        "OVScreenReadPrivateMessage_ctor_2",
    ),
    (
        0x0022_14d0,
        read_message_dtor_a,
        "OVScreenReadPrivateMessage_dtor",
    ),
    (
        0x0020_87f0,
        session_transition_in_a,
        "OVScreenSession_TransitionIn",
    ),
    (
        0x0020_8f88,
        session_update_confirm_popup_a,
        "OVScreenSession_UpdateConfirmPopup",
    ),
    (
        0x0018_3d08,
        uber_trick_set_button_icon_a,
        "cFEStateUberTrick_SetButtonIcon",
    ),
    (0x0020_9370, session_update_a, "OVScreenSession_Update"),
    (
        0x0020_96a8,
        session_create_player_indicator_a,
        "OVScreenSession_CreatePlayerIndicator",
    ),
    (
        0x0020_9970,
        session_create_map_indicators_a,
        "OVScreenSession_CreateMapIndicators",
    ),
    (
        0x0021_0bd8,
        read_message_set_text_a,
        "OVScreenReadPrivateMessage_SetMessageText",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x0018_49b0, uber_trick_init_a, "cFEStateUberTrick_Init"),
    (
        0x0018_4b70,
        uber_trick_shutdown_a,
        "cFEStateUberTrick_Shutdown",
    ),
    (
        0x0018_4be0,
        uber_trick_on_activate_a,
        "cFEStateUberTrick_OnActivate",
    ),
    (
        0x001b_fbb8,
        online_main_menu_ctor_a,
        "cFEStateOnlineMainMenu_ctor",
    ),
    (0x001d_5038, relogin_ctor_a, "cFEStateRelogin_ctor"),
    (0x001d_5078, relogin_init_a, "cFEStateRelogin_Init"),
    (
        0x001d_50e0,
        relogin_on_widget_created_a,
        "cFEStateRelogin_OnWidgetCreated",
    ),
    (0x001d_5138, relogin_v31_a, "cFEStateRelogin_v31"),
    (
        0x001d_5240,
        relogin_on_child_event_a,
        "cFEStateRelogin_OnChildEvent",
    ),
    (0x001d_5280, relogin_v33_a, "cFEStateRelogin_v33"),
    (
        0x001f_7210,
        enter_lodge_on_activate_a,
        "OVScreenEnterLodge_OnActivate",
    ),
    (
        0x001f_7298,
        enter_lodge_shutdown_a,
        "OVScreenEnterLodge_Shutdown",
    ),
    (0x0020_86a8, session_init_a, "OVScreenSession_Init"),
    (
        0x0020_87e8,
        session_on_widget_created_a,
        "OVScreenSession_OnWidgetCreated",
    ),
    (
        0x0020_8b00,
        session_on_activate_a,
        "OVScreenSession_OnActivate",
    ),
    (0x0020_8b78, session_shutdown_a, "OVScreenSession_Shutdown"),
    (
        0x0020_8bb8,
        session_hide_map_pic_a,
        "OVScreenSession_HideMapPic",
    ),
    (
        0x0020_8ef8,
        session_on_widget_notify_a,
        "OVScreenSession_OnWidgetNotify",
    ),
    (
        0x0020_8f10,
        session_load_map_image_a,
        "OVScreenSession_LoadMapImage",
    ),
    (
        0x0020_9300,
        session_post_input_a,
        "OVScreenSession_PostInput",
    ),
    (
        0x0020_95e8,
        session_set_highlight_color_a,
        "OVScreenSession_SetHighlightColor",
    ),
    (
        0x0020_9648,
        session_set_unlocked_color_a,
        "OVScreenSession_SetUnlockedColor",
    ),
    (
        0x0020_9fd0,
        session_hide_indicators_a,
        "OVScreenSession_HideIndicators",
    ),
    (
        0x0020_a088,
        session_destroy_indicators_a,
        "OVScreenSession_DestroyIndicators",
    ),
    (0x0021_2788, ov_list_clear_a, "OVList_Clear"),
    (0x0022_12c8, session_ctor_a, "OVScreenSession_ctor"),
    (0x0022_1350, session_ctor_2_a, "OVScreenSession_ctor_2"),
    (0x0022_13d8, session_dtor_a, "OVScreenSession_dtor"),
    (0x0022_1400, session_v13_a, "OVScreenSession_v13"),
    (
        0x0022_1408,
        read_message_ctor_a,
        "OVScreenReadPrivateMessage_ctor",
    ),
    (
        0x0022_1468,
        read_message_ctor_2_a,
        "OVScreenReadPrivateMessage_ctor_2",
    ),
    (
        0x0022_14d0,
        read_message_dtor_a,
        "OVScreenReadPrivateMessage_dtor",
    ),
    (
        0x0021_0940,
        read_message_init_a,
        "OVScreenReadPrivateMessage_Init",
    ),
    (
        0x0021_0b58,
        read_message_transition_in_a,
        "OVScreenReadPrivateMessage_TransitionIn",
    ),
    (
        0x0021_0d20,
        read_message_update_a,
        "OVScreenReadPrivateMessage_Update",
    ),
    (
        0x0021_0dd0,
        read_message_on_child_event_a,
        "OVScreenReadPrivateMessage_OnChildEvent",
    ),
    (
        0x0021_0df0,
        read_message_on_widget_action_a,
        "OVScreenReadPrivateMessage_OnWidgetAction",
    ),
    (
        0x0021_0f40,
        read_message_open_keyboard_a,
        "OVScreenReadPrivateMessage_OpenKeyboard",
    ),
    (
        0x0021_0fa0,
        read_message_create_keyboard_a,
        "OVScreenReadPrivateMessage_CreateKeyboardPopup",
    ),
    (
        0x0020_9e78,
        session_update_indicators_a,
        "OVScreenSession_UpdateIndicators",
    ),
    (
        0x0020_8c28,
        session_on_widget_action_a,
        "OVScreenSession_OnWidgetAction",
    ),
    (0x0020_dc68, replay_menu_init_a, "OVScreenReplayMenu_Init"),
    (
        0x0018_f9d8,
        profile_load_refresh_slots_a,
        "cFEStateProfileLoad_RefreshSlots",
    ),
    (
        0x0019_02c0,
        profile_load_setup_titles_a,
        "cFEStateProfileLoad_SetupTitles",
    ),
    (
        0x0018_3d08,
        uber_trick_set_button_icon_a,
        "cFEStateUberTrick_SetButtonIcon",
    ),
    (0x0020_9370, session_update_a, "OVScreenSession_Update"),
    (
        0x0020_96a8,
        session_create_player_indicator_a,
        "OVScreenSession_CreatePlayerIndicator",
    ),
    (
        0x0020_9970,
        session_create_map_indicators_a,
        "OVScreenSession_CreateMapIndicators",
    ),
    (
        0x0021_0bd8,
        read_message_set_text_a,
        "OVScreenReadPrivateMessage_SetMessageText",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, LiveQuads, fakes, hold_live};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1};
    use ssx3_game_base::replay::adopt_replay;
    use ssx3_game_base::ui::TextureElement;

    // This module's private data range, gate word and magic (assignments.json, writer 4).
    const DATA: u32 = 0x016c_0000;
    const GATE: u32 = 0x016c_f000;
    const MAGIC: u32 = 0x4e31_3804;
    const GAME_GP: u32 = crate::difftest::GAME_GP;
    /// The state object (biased random contents) and the objects its fields point to.
    const THIS: u32 = DATA;
    const ENGINE_OBJ: u32 = DATA + 0x1000;
    const SCREEN_OBJ: u32 = DATA + 0x1100;
    const APP_OBJ: u32 = DATA + 0x1200;
    const MODULE_OBJ: u32 = DATA + 0x1300;
    const IFACE_OBJ: u32 = DATA + 0x1400;
    const INPUT_OBJ: u32 = DATA + 0x1500;
    const LOBBY_OBJ: u32 = DATA + 0x1600;
    const ASYNC_OBJ: u32 = DATA + 0x1700;
    const ACTIVE_OBJ: u32 = DATA + 0x1800;
    const TRACK_OBJ: u32 = DATA + 0x1900;
    const OWNER_OBJ: u32 = DATA + 0x1a00;
    const COMM_OBJ: u32 = DATA + 0x1b00;
    const NEW_OBJ_A: u32 = DATA + 0x2000;
    const NEW_OBJ_B: u32 = DATA + 0x2400;
    const ANSWERS: u32 = DATA + 0x3000;
    const COUNT: u32 = DATA + 0x3f00;
    const UNWIND_AT: u32 = DATA + 0x3f04;
    const SEED: u32 = DATA + 0x3f08;
    const RESULT: u32 = DATA + 0x3f10;
    /// Words the fakes copy out of memory their callee reads (vectors lent on the stack).
    const JOURNAL: u32 = DATA + 0x3e00;
    const WIDGETS: u32 = DATA + 0x4000;
    /// The generic vtable: every 8-byte entry is `{ i16 delta; i16; u32 fake target }`.
    const GVT: u32 = DATA + 0x5000;
    const GVT_BYTES: u32 = 0x400;
    /// A circular list (head and nodes) for `OVList_Clear`.
    const POPUP_OBJ: u32 = DATA + 0x7000;
    const REPLAY_OBJ: u32 = DATA + 0x7800;
    const MGR_OBJ: u32 = DATA + 0x8000;
    const DIR_OBJ: u32 = DATA + 0x8600;
    /// Words the fakes copy out of memory their callee reads (the text a call is handed).
    const TEXT_JOURNAL: u32 = DATA + 0x2800;
    /// Nonzero: `FindObject` always finds a widget (callers that do not check for a miss).
    const ALWAYS: u32 = DATA + 0x3f20;
    const LIST_OBJ: u32 = DATA + 0x6000;
    const LIST_NODES: u32 = DATA + 0x6100;
    const SPRINTF: u32 = 0x0041_7828;
    /// The n37 fixtures (`session_transition_in`, `session_update_confirm_popup`): nonzero runs
    /// the old body's wide formatter and text setter as real code (the typed side owns them) and
    /// makes the string manager, the position getter and the text allocator answer usable
    /// values.
    const N37: u32 = DATA + 0x3f30;
    const WIDE_A: u32 = DATA + 0x8e00;
    const WIDE_B: u32 = DATA + 0x8e80;
    const VEC_OBJ: u32 = DATA + 0x8f00;
    const RIDER_OBJ: u32 = DATA + 0x9000;
    const SCENE_OBJ: u32 = DATA + 0x9800;
    const TEXT_ARENA: u32 = DATA + 0xa000;
    /// The n47 fixtures (`uber_trick_set_button_icon`, `session_update`, the two indicator
    /// builders, `read_message_set_text`): nonzero runs the string wrappers and the session
    /// lookup of the old body as real code (the typed side owns them as cores or folds them) and
    /// journals the vectors lent to widget slots.
    const N47: u32 = DATA + 0x3f40;
    /// Words the fakes copy out of the vectors lent to `setSize`/`setScale`/`setColor` (16 bytes
    /// per call index).
    const JOURNAL_VEC: u32 = DATA + 0x3400;
    /// An ASCII name for the private-message line.
    const NAME_TEXT: u32 = DATA + 0x8e00;
    const BX_CTOR_CSTR: u32 = 0x0031_82d8;
    const BX_APPEND_CSTR: u32 = 0x0031_8910;
    const BX_DTOR: u32 = 0x0031_8260;
    const SESSION_INFO: u32 = 0x0015_4678;
    const EA_MEM_FREE: u32 = 0x0031_7e98;
    /// The generic vtable targets of the widget slots `getSize` (`0xa0`), `setSize`/`setScale`
    /// (`0xa8`) and `setColor` (`0x58`).
    const GET_SIZE_TARGET: u32 = fakes::FAKE + 0x10 * 20;
    const SET_SIZE_TARGET: u32 = fakes::FAKE + 0x10 * 21;
    const SET_COLOR_TARGET: u32 = fakes::FAKE + 0x10 * 11;
    const FORMAT_ASCII_2: u32 = 0x002c_27c0;
    const FROM_ASCII_2: u32 = 0x002c_2540;
    const TO_ASCII_2: u32 = 0x002c_2580;
    const SET_WIDE: u32 = 0x003a_0e90;
    const ASCII_LENGTH: u32 = 0x0041_6810;
    const COUNT_LINES: u32 = 0x003a_0b90;
    const TEXT_ALLOCATE: u32 = 0x0031_7e30;
    /// The generic vtable targets the fixture's string manager lookup (slot `0x20`) and position
    /// getter (slot `0x28`) land on.
    const STRING_LOOKUP: u32 = fakes::FAKE + 0x10 * 4;
    const POSITION_GETTER: u32 = fakes::FAKE + 0x10 * 5;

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
            1 => ENGINE_OBJ,
            2 => SCREEN_OBJ,
            3 => APP_OBJ,
            4 => MODULE_OBJ,
            5 => IFACE_OBJ,
            6 => INPUT_OBJ,
            7 => ASYNC_OBJ,
            8 => NEW_OBJ_A,
            9 => NEW_OBJ_B,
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

    /// A private stack buffer the typed side folds into native Rust: the old body's `sprintf` and
    /// `StrHash` of it are internal, so the fake neither counts nor logs them and the map drops
    /// the entry the generated function's own profiling hook recorded.
    fn on_stack(address: u32) -> bool {
        address >= difftest::SP - 0x4000 && address < difftest::SP
    }

    /// The test's `map`: every call is compared as it is, except the `sprintf` and `StrHash`
    /// calls on the old body's private stack buffers (the typed side formats and hashes those
    /// natively).
    fn keep(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if (call[0] as u32 == STR_HASH || call[0] as u32 == SPRINTF) && on_stack(call[1] as u32) {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    /// `sprintf(buffer, format, a2)` for the formats of this module (`%d` only), as the C library
    /// formats them; returns the length.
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
    fake_slots!(
        (
            fake_00144bc0,
            s01,
            OVERRIDE_00144BC0,
            f_00144bc0__generated,
            0x0014_4bc0
        ),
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
            fake_00150928,
            s01,
            OVERRIDE_00150928,
            f_00150928__generated,
            0x0015_0928
        ),
        (
            fake_001545f8,
            s01,
            OVERRIDE_001545F8,
            f_001545f8__generated,
            0x0015_45f8
        ),
        (
            fake_00154678,
            s01,
            OVERRIDE_00154678,
            f_00154678__generated,
            0x0015_4678
        ),
        (
            fake_0015e050,
            s01,
            OVERRIDE_0015E050,
            f_0015e050__generated,
            0x0015_e050
        ),
        (
            fake_00183b08,
            s02,
            OVERRIDE_00183B08,
            f_00183b08__generated,
            0x0018_3b08
        ),
        (
            fake_00184668,
            s02,
            OVERRIDE_00184668,
            f_00184668__generated,
            0x0018_4668
        ),
        (
            fake_00184780,
            s02,
            OVERRIDE_00184780,
            f_00184780__generated,
            0x0018_4780
        ),
        (
            fake_0018f2b8,
            s02,
            OVERRIDE_0018F2B8,
            f_0018f2b8__generated,
            0x0018_f2b8
        ),
        (
            fake_0018f9d8,
            s02,
            OVERRIDE_0018F9D8,
            f_0018f9d8__generated,
            0x0018_f9d8
        ),
        (
            fake_0018fc98,
            s02,
            OVERRIDE_0018FC98,
            f_0018fc98__generated,
            0x0018_fc98
        ),
        (
            fake_0019f3e8,
            s03,
            OVERRIDE_0019F3E8,
            f_0019f3e8__generated,
            0x0019_f3e8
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
            fake_001a0570,
            s03,
            OVERRIDE_001A0570,
            f_001a0570__generated,
            0x001a_0570
        ),
        (
            fake_001a37f8,
            s03,
            OVERRIDE_001A37F8,
            f_001a37f8__generated,
            0x001a_37f8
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
            fake_001a83d8,
            s03,
            OVERRIDE_001A83D8,
            f_001a83d8__generated,
            0x001a_83d8
        ),
        (
            fake_001a8500,
            s03,
            OVERRIDE_001A8500,
            f_001a8500__generated,
            0x001a_8500
        ),
        (
            fake_001a8a40,
            s03,
            OVERRIDE_001A8A40,
            f_001a8a40__generated,
            0x001a_8a40
        ),
        (
            fake_001a9668,
            s03,
            OVERRIDE_001A9668,
            f_001a9668__generated,
            0x001a_9668
        ),
        (
            fake_001a97b8,
            s03,
            OVERRIDE_001A97B8,
            f_001a97b8__generated,
            0x001a_97b8
        ),
        (
            fake_001b3f78,
            s03,
            OVERRIDE_001B3F78,
            f_001b3f78__generated,
            0x001b_3f78
        ),
        (
            fake_001bee30,
            s03,
            OVERRIDE_001BEE30,
            f_001bee30__generated,
            0x001b_ee30
        ),
        (
            fake_001bf228,
            s03,
            OVERRIDE_001BF228,
            f_001bf228__generated,
            0x001b_f228
        ),
        (
            fake_001bf6c0,
            s03,
            OVERRIDE_001BF6C0,
            f_001bf6c0__generated,
            0x001b_f6c0
        ),
        (
            fake_001bfbb8,
            s03,
            OVERRIDE_001BFBB8,
            f_001bfbb8__generated,
            0x001b_fbb8
        ),
        (
            fake_001cb030,
            s04,
            OVERRIDE_001CB030,
            f_001cb030__generated,
            0x001c_b030
        ),
        (
            fake_001cb418,
            s04,
            OVERRIDE_001CB418,
            f_001cb418__generated,
            0x001c_b418
        ),
        (
            fake_001ccf00,
            s04,
            OVERRIDE_001CCF00,
            f_001ccf00__generated,
            0x001c_cf00
        ),
        (
            fake_001ccf70,
            s04,
            OVERRIDE_001CCF70,
            f_001ccf70__generated,
            0x001c_cf70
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
            fake_001ce468,
            s04,
            OVERRIDE_001CE468,
            f_001ce468__generated,
            0x001c_e468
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
            fake_00208bb8,
            s05,
            OVERRIDE_00208BB8,
            f_00208bb8__generated,
            0x0020_8bb8
        ),
        (
            fake_00208f10,
            s05,
            OVERRIDE_00208F10,
            f_00208f10__generated,
            0x0020_8f10
        ),
        (
            fake_00208f88,
            s05,
            OVERRIDE_00208F88,
            f_00208f88__generated,
            0x0020_8f88
        ),
        (
            fake_002095e8,
            s05,
            OVERRIDE_002095E8,
            f_002095e8__generated,
            0x0020_95e8
        ),
        (
            fake_00209648,
            s05,
            OVERRIDE_00209648,
            f_00209648__generated,
            0x0020_9648
        ),
        (
            fake_002096a8,
            s05,
            OVERRIDE_002096A8,
            f_002096a8__generated,
            0x0020_96a8
        ),
        (
            fake_00209970,
            s05,
            OVERRIDE_00209970,
            f_00209970__generated,
            0x0020_9970
        ),
        (
            fake_00209e78,
            s05,
            OVERRIDE_00209E78,
            f_00209e78__generated,
            0x0020_9e78
        ),
        (
            fake_0020a088,
            s05,
            OVERRIDE_0020A088,
            f_0020a088__generated,
            0x0020_a088
        ),
        (
            fake_0020a380,
            s05,
            OVERRIDE_0020A380,
            f_0020a380__generated,
            0x0020_a380
        ),
        (
            fake_0020a430,
            s05,
            OVERRIDE_0020A430,
            f_0020a430__generated,
            0x0020_a430
        ),
        (
            fake_0020a6a8,
            s05,
            OVERRIDE_0020A6A8,
            f_0020a6a8__generated,
            0x0020_a6a8
        ),
        (
            fake_0020e6b0,
            s05,
            OVERRIDE_0020E6B0,
            f_0020e6b0__generated,
            0x0020_e6b0
        ),
        (
            fake_0020e900,
            s05,
            OVERRIDE_0020E900,
            f_0020e900__generated,
            0x0020_e900
        ),
        (
            fake_00210bd8,
            s05,
            OVERRIDE_00210BD8,
            f_00210bd8__generated,
            0x0021_0bd8
        ),
        (
            fake_00210f40,
            s05,
            OVERRIDE_00210F40,
            f_00210f40__generated,
            0x0021_0f40
        ),
        (
            fake_00210fa0,
            s05,
            OVERRIDE_00210FA0,
            f_00210fa0__generated,
            0x0021_0fa0
        ),
        (
            fake_0021ccc8,
            s05,
            OVERRIDE_0021CCC8,
            f_0021ccc8__generated,
            0x0021_ccc8
        ),
        (
            fake_00227f80,
            s05,
            OVERRIDE_00227F80,
            f_00227f80__generated,
            0x0022_7f80
        ),
        (
            fake_00231250,
            s06,
            OVERRIDE_00231250,
            f_00231250__generated,
            0x0023_1250
        ),
        (
            fake_0023c8f0,
            s06,
            OVERRIDE_0023C8F0,
            f_0023c8f0__generated,
            0x0023_c8f0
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
            fake_00258160,
            s06,
            OVERRIDE_00258160,
            f_00258160__generated,
            0x0025_8160
        ),
        (
            fake_00258c50,
            s06,
            OVERRIDE_00258C50,
            f_00258c50__generated,
            0x0025_8c50
        ),
        (
            fake_002591b8,
            s06,
            OVERRIDE_002591B8,
            f_002591b8__generated,
            0x0025_91b8
        ),
        (
            fake_0025c610,
            s06,
            OVERRIDE_0025C610,
            f_0025c610__generated,
            0x0025_c610
        ),
        (
            fake_0025cd50,
            s06,
            OVERRIDE_0025CD50,
            f_0025cd50__generated,
            0x0025_cd50
        ),
        (
            fake_0025fd50,
            s06,
            OVERRIDE_0025FD50,
            f_0025fd50__generated,
            0x0025_fd50
        ),
        (
            fake_002636f0,
            s07,
            OVERRIDE_002636F0,
            f_002636f0__generated,
            0x0026_36f0
        ),
        (
            fake_0026b598,
            s07,
            OVERRIDE_0026B598,
            f_0026b598__generated,
            0x0026_b598
        ),
        (
            fake_0026b5e0,
            s07,
            OVERRIDE_0026B5E0,
            f_0026b5e0__generated,
            0x0026_b5e0
        ),
        (
            fake_0026b680,
            s07,
            OVERRIDE_0026B680,
            f_0026b680__generated,
            0x0026_b680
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
            fake_0028fae0,
            s07,
            OVERRIDE_0028FAE0,
            f_0028fae0__generated,
            0x0028_fae0
        ),
        (
            fake_002c2540,
            s08,
            OVERRIDE_002C2540,
            f_002c2540__generated,
            0x002c_2540
        ),
        (
            fake_002c2580,
            s08,
            OVERRIDE_002C2580,
            f_002c2580__generated,
            0x002c_2580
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
            fake_00317e50,
            s10,
            OVERRIDE_00317E50,
            f_00317e50__generated,
            0x0031_7e50
        ),
        (
            fake_00318260,
            s10,
            OVERRIDE_00318260,
            f_00318260__generated,
            0x0031_8260
        ),
        (
            fake_003182d8,
            s10,
            OVERRIDE_003182D8,
            f_003182d8__generated,
            0x0031_82d8
        ),
        (
            fake_00318910,
            s10,
            OVERRIDE_00318910,
            f_00318910__generated,
            0x0031_8910
        ),
        (
            fake_0031be50,
            s10,
            OVERRIDE_0031BE50,
            f_0031be50__generated,
            0x0031_be50
        ),
        (
            fake_00397910,
            s13,
            OVERRIDE_00397910,
            f_00397910__generated,
            0x0039_7910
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
            fake_00399730,
            s13,
            OVERRIDE_00399730,
            f_00399730__generated,
            0x0039_9730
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
            fake_0039f698,
            s13,
            OVERRIDE_0039F698,
            f_0039f698__generated,
            0x0039_f698
        ),
        (
            fake_0039fa88,
            s13,
            OVERRIDE_0039FA88,
            f_0039fa88__generated,
            0x0039_fa88
        ),
        (
            fake_0039fb30,
            s13,
            OVERRIDE_0039FB30,
            f_0039fb30__generated,
            0x0039_fb30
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
            fake_003a1310,
            s13,
            OVERRIDE_003A1310,
            f_003a1310__generated,
            0x003a_1310
        ),
        (
            fake_003a19f8,
            s13,
            OVERRIDE_003A19F8,
            f_003a19f8__generated,
            0x003a_19f8
        ),
        (
            fake_00416810,
            s15,
            OVERRIDE_00416810,
            f_00416810__generated,
            0x0041_6810
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
        (
            fake_003a0b38,
            s13,
            OVERRIDE_003A0B38,
            f_003a0b38__generated,
            0x003a_0b38
        ),
        (
            fake_003a0b90,
            s13,
            OVERRIDE_003A0B90,
            f_003a0b90__generated,
            0x003a_0b90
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

    fn fake_miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        // The heap free runs as real code everywhere but in the n47 fixtures (which answer it
        // as a counted fake: the arena blocks the fake allocator hands out are not a heap).
        // "Real code" is the callee's port (the slot's body before the hook), on both sides: a
        // generated body is not there in replay.
        use crate::difftest::fakes::fall_back_from;
        if c.bus.read32(N47) != 0 {
            match target {
                BX_CTOR_CSTR => {
                    return fall_back_from(c, fake_003182d8);
                }
                BX_APPEND_CSTR => {
                    return fall_back_from(c, fake_00318910);
                }
                BX_DTOR => {
                    return fall_back_from(c, fake_00318260);
                }
                SESSION_INFO => {
                    return fall_back_from(c, fake_00154678);
                }
                _ => {}
            }
        } else if target == EA_MEM_FREE {
            return fall_back_from(c, fake_00317e98);
        }
        if c.bus.read32(N37) != 0 {
            match target {
                FORMAT_ASCII_2 => {
                    return fall_back_from(c, fake_002c27c0);
                }
                FROM_ASCII_2 => {
                    return fall_back_from(c, fake_002c2540);
                }
                TO_ASCII_2 => {
                    return fall_back_from(c, fake_002c2580);
                }
                SET_WIDE => {
                    return fall_back_from(c, fake_003a0e90);
                }
                SET_STRING => {
                    return fall_back_from(c, fake_003a0c50);
                }
                ASCII_LENGTH => {
                    return fall_back_from(c, fake_00416810);
                }
                _ => {}
            }
        }
        // Private stack buffers the typed side folds away: the old body's sprintf and hash of
        // them are answered here, uncounted.
        if on_stack(a0 as u32) && target == SPRINTF {
            let args = [c.g[A2][0], c.g[A3][0]];
            let format = c.g[A1][0] as u32;
            c.g[V0][0] = format_c(c, a0 as u32, format, args);
            c.pc = c.g[RA][0] as u32;
            return;
        }
        if on_stack(a0 as u32) && target == STR_HASH {
            let hash = crate::ui_boundaries::str_hash(c, a0 as u32);
            c.g[V0][0] = sx(hash);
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
        // The camera snap reads two vectors the caller lends on its stack: journal them.
        if target == SNAP_TO_DEFAULT_CHASE_VIEW {
            for (k, base) in [c.g[A1][0] as u32, c.g[A2][0] as u32]
                .into_iter()
                .enumerate()
            {
                for i in 0..4u32 {
                    let word = c.bus.read32(base.wrapping_add(4 * i));
                    c.bus.write32(JOURNAL + 0x10 * k as u32 + 4 * i, word);
                }
            }
        }
        // The marker search reads the position the caller lends on its stack: journal it.
        if target == PATH_FIND_NEAREST_MARKER {
            for i in 0..3u32 {
                let word = c.bus.read32((a1 as u32).wrapping_add(4 * i));
                c.bus.write32(JOURNAL + 4 * i, word);
            }
        }
        // A text setter reads the string it is handed: journal the string it reads (up to its
        // NUL, at most 15 bytes; the bytes of the buffer behind the NUL are not read by it).
        if target == SET_STRING || target == SCROLL_SET_STRING {
            let text = c.g[A1][0] as u32;
            let mut ended = false;
            for i in 0..16u32 {
                let byte = if ended {
                    0
                } else {
                    c.bus.read8(text.wrapping_add(i))
                };
                ended |= byte == 0;
                c.bus.write8(TEXT_JOURNAL + 0x10 * n + i, byte);
            }
        }
        // The vectors the n47 bodies lend to widget slots: journal the words the slot reads (the
        // fourth word of a size or scale vector is not defined by either side).
        if c.bus.read32(N47) != 0 && (target == SET_SIZE_TARGET || target == SET_COLOR_TARGET) {
            let words = if target == SET_COLOR_TARGET { 4 } else { 3 };
            for i in 0..words {
                let word = c.bus.read32((a1 as u32).wrapping_add(4 * i));
                c.bus.write32(JOURNAL_VEC + 0x10 * n + 4 * i, word);
            }
        }
        // A hide call that changes the state's word at +0xa0 (the replay menu reads it back).
        if target == UISTATE_HIDE_OBJECT && seed % 3 == 1 {
            c.bus.write32((a0 as u32).wrapping_add(0xa0), 1);
        }
        fakes::fake_call(c, target);
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        match target {
            STR_HASH => answer = hash,
            BE_GET_INSTANCE => answer = APP_OBJ as u64,
            BE_GET_INTERFACE => answer = IFACE_OBJ as u64,
            FIND_OBJECT => {
                answer = if answer & 3 == 0 && c.bus.read32(ALWAYS) == 0 {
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
            MEM_ALLOC_NAMED => {
                answer = (if answer & 1 == 0 {
                    NEW_OBJ_A
                } else {
                    NEW_OBJ_B
                }) as u64
            }
            GET_ACTIVE_STATE => answer = ACTIVE_OBJ as u64,
            GET_TRACK_INFO => answer = TRACK_OBJ as u64,
            STRING_LOOKUP if c.bus.read32(N37) != 0 => {
                answer = match (seed + n) % 4 {
                    0 => 0,
                    1 | 3 => WIDE_A as u64,
                    _ => WIDE_B as u64,
                }
            }
            POSITION_GETTER if c.bus.read32(N37) != 0 => answer = VEC_OBJ as u64,
            TEXT_ALLOCATE if c.bus.read32(N37) != 0 => {
                answer = (TEXT_ARENA + 0x400 * (n % 4)) as u64
            }
            COUNT_LINES if c.bus.read32(N37) != 0 => answer = 1,
            KEYBOARD_POPUP_CTOR => answer = POPUP_OBJ as u64,
            MCMANAGER_GET => answer = MGR_OBJ as u64,
            _ => {}
        }
        // `getSize` writes the widget's size vector into the buffer it is handed.
        if c.bus.read32(N47) != 0 && target == GET_SIZE_TARGET {
            for i in 0..4u32 {
                let word = FLOATS[((seed + n + i) % 8) as usize];
                c.bus.write32((a1 as u32).wrapping_add(4 * i), word);
            }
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
        let mut rng = fakes::machine(c, seed, 0x4e31_3804_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = fake_miss;
        c.bus.write32(GATE, MAGIC);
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
        for (base, bytes) in [
            (THIS, 0x1000),
            (ENGINE_OBJ, 0x100),
            (SCREEN_OBJ, 0x100),
            (APP_OBJ, 0x200),
            (MODULE_OBJ, 0x100),
            (IFACE_OBJ, 0x100),
            (INPUT_OBJ, 0x100),
            (LOBBY_OBJ, 0x100),
            (ASYNC_OBJ, 0x100),
            (ACTIVE_OBJ, 0x100),
            (TRACK_OBJ, 0x100),
            (OWNER_OBJ, 0x100),
            (COMM_OBJ, 0x100),
            (POPUP_OBJ, 0x500),
            (REPLAY_OBJ, 0x700),
            (MGR_OBJ, 0x500),
            (DIR_OBJ, 0x100),
            (NEW_OBJ_A, 0x400),
            (NEW_OBJ_B, 0x400),
            (WIDGETS, 0x1000),
        ] {
            fill_words(c, &mut rng, base, bytes);
        }
        fill_vtable(c, &mut rng, GVT);
        // The object graph.
        c.bus.write32(GAME_GP.wrapping_sub(0x848), APP_OBJ);
        c.bus.write32(GAME_GP.wrapping_sub(0xc8), LOBBY_OBJ);
        c.bus.write32(GAME_GP.wrapping_sub(0x204), COMM_OBJ);
        c.bus.write32(SCREEN_OBJ + 0xd0, OWNER_OBJ);
        c.bus.write32(OWNER_OBJ + ENGINE, ENGINE_OBJ);
        c.bus.write32(APP_OBJ + 0x7c, MODULE_OBJ);
        c.bus.write32(APP_OBJ + 0x78, IFACE_OBJ);
        c.bus.write32(APP_OBJ + 0x84, OWNER_OBJ);
        c.bus.write32(APP_OBJ + 0x8c, OWNER_OBJ);
        c.bus.write32(APP_OBJ + 0x11c, ASYNC_OBJ);
        c.bus.write32(THIS + VTABLE, GVT);
        c.bus.write32(THIS + ENGINE, ENGINE_OBJ);
        c.bus.write32(THIS + SCREEN, SCREEN_OBJ);
        c.bus.write32(THIS + SS_SCREEN, SCREEN_OBJ);
        c.bus.write32(IFACE_OBJ + 0x0c, GVT);
        c.bus.write32(IFACE_OBJ + VTABLE, GVT);
        c.bus.write32(INPUT_OBJ + VTABLE, GVT);
        c.bus.write32(OWNER_OBJ + 0x04, GVT);
        c.bus.write32(OWNER_OBJ + VTABLE, GVT);
        c.bus.write32(SCREEN_OBJ + VTABLE, GVT);
        c.bus.write32(NEW_OBJ_A + VTABLE, GVT);
        c.bus.write32(POPUP_OBJ + VTABLE, GVT);
        c.bus.write32(MGR_OBJ + MC_DIRECTORY, DIR_OBJ);
        c.bus.write32(DIR_OBJ, GVT);
        c.bus.write32(OWNER_OBJ + 0x28, REPLAY_OBJ);
        c.bus.write32(ALWAYS, 0);
        c.bus.write32(NEW_OBJ_B + VTABLE, GVT);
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

    /// Sets the callee answer of call `n` (the fakes answer from this table by call index).
    fn answer_at(c: &mut Cpu, n: u32, value: u64) {
        c.bus.write64(ANSWERS + 8 * n, value);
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

    /// Writes `value` into the word at `base + field`.
    fn put(c: &mut Cpu, base: u32, field: u32, value: u32) {
        c.bus.write32(base + field, value);
    }

    /// The hash the game's `StrHash` makes of the constant string at `address`.
    fn hash_at(c: &mut Cpu, address: u32) -> u32 {
        crate::ui_boundaries::str_hash(c, address)
    }

    /// `widget(k)` or `0`, by a seed-driven choice (some seeds leave the pointer empty).
    fn widget_or_zero(seed: u32, k: u32) -> u32 {
        if seed % 4 == 0 { 0 } else { widget(k) }
    }

    // -----------------------------------------------------------------------------------------
    // Constructors, destructors and wrappers. Branch coverage: no branches (the argument lanes,
    // whole registers with stale upper halves, the callee answers and, from seed 12 on, an
    // unwound first..sixth call vary).

    boundary_test!(
        online_main_menu_ctor_boundary,
        0x001b_fbb8,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_ctor_a,
        24
    );
    boundary_test!(
        relogin_ctor_boundary,
        0x001d_5038,
        ssx3_game_base::difftest::fakes::deleted_body,
        relogin_ctor_a,
        24
    );
    boundary_test!(
        session_ctor_boundary,
        0x0022_12c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_ctor_a,
        24
    );
    boundary_test!(
        session_ctor_2_boundary,
        0x0022_1350,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_ctor_2_a,
        24
    );
    boundary_test!(
        session_dtor_boundary,
        0x0022_13d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_dtor_a,
        24
    );
    boundary_test!(
        session_v13_boundary,
        0x0022_1400,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_v13_a,
        8
    );
    boundary_test!(
        read_message_ctor_boundary,
        0x0022_1408,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_ctor_a,
        24
    );
    boundary_test!(
        read_message_ctor_2_boundary,
        0x0022_1468,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_ctor_2_a,
        24
    );
    boundary_test!(
        read_message_dtor_boundary,
        0x0022_14d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_dtor_a,
        24
    );
    boundary_test!(
        session_on_widget_created_boundary,
        0x0020_87e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_on_widget_created_a,
        8
    );

    // -----------------------------------------------------------------------------------------
    // cFEStateRelogin. Branch coverage: the screen creation fails (seed + call index multiple of
    // 5) and succeeds; the button name equals the button hash and not; the network event takes
    // every arm (0xd4, 0xc9, 0x101, 0x111, a value below 213 and one above, the wide and the
    // negative words) with the race report's second word zero and not; the child event id is
    // 0x102 and not; the child events 0xf and 0x14 (and wide or other words) with the active
    // state's flag word.

    boundary_test!(
        relogin_init_boundary,
        0x001d_5078,
        ssx3_game_base::difftest::fakes::deleted_body,
        relogin_init_a,
        64
    );
    boundary_test!(
        relogin_on_widget_created_boundary,
        0x001d_50e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        relogin_on_widget_created_a,
        48,
        |c, seed, rng| {
            let w = widget(seed / 2);
            c.g[A1][0] = wide(w, seed);
            let name = if seed % 2 == 0 {
                hash_at(c, STR_RELOGIN_BUTTON)
            } else {
                rng.next_u32()
            };
            put(c, w, WIDGET_NAME_HASH, name);
        }
    );
    boundary_test!(
        relogin_v31_boundary,
        0x001d_5138,
        ssx3_game_base::difftest::fakes::deleted_body,
        relogin_v31_a,
        200,
        |c, seed, _rng| {
            const EVENTS: [u64; 12] = [
                0xd4,
                0xc9,
                0x101,
                0x111,
                0x50,
                0x200,
                0x1_0000_00d4,
                0xffff_ffff_ffff_ffff,
                0x1_0000_0101,
                0xd5,
                0x1_0000_0111,
                0,
            ];
            c.g[A1][0] = EVENTS[seed as usize % 12];
            c.bus.write32(
                RACE_REPORT + 8,
                [0, 1, 5, u32::MAX][(seed / 12) as usize % 4],
            );
        }
    );
    boundary_test!(
        relogin_on_child_event_boundary,
        0x001d_5240,
        ssx3_game_base::difftest::fakes::deleted_body,
        relogin_on_child_event_a,
        64,
        |c, seed, _rng| {
            let child = widget(seed / 3);
            c.g[A1][0] = wide(child, seed);
            put(
                c,
                child,
                WIDGET_EVENT_ID,
                [0x102, 5, 0x102, 0x101, 0x103][seed as usize % 5],
            );
        }
    );
    boundary_test!(
        relogin_v33_boundary,
        0x001d_5280,
        ssx3_game_base::difftest::fakes::deleted_body,
        relogin_v33_a,
        160,
        |c, seed, _rng| {
            c.g[A2][0] = [0xf, 0x14, 0x1_0000_000f, 0, 5, u64::MAX, 0x14, 0xf][seed as usize % 8];
        }
    );

    // -----------------------------------------------------------------------------------------
    // cFEStateUberTrick and OVScreenEnterLodge. Branch coverage: screen creation fails/succeeds,
    // negative and positive slot bytes (the sign extension of the character), the front-end
    // module present and missing (shutdown), the two widgets present and missing (activate),
    // the looked-up widgets present and missing (lodge).

    boundary_test!(
        uber_trick_init_boundary,
        0x0018_49b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        uber_trick_init_a,
        96,
        |c, seed, _rng| {
            put(
                c,
                THIS,
                UT_PLAYER_SLOT,
                [0x7f, 0x80, 0xff, 0x01, 0, 0x1234_5681][seed as usize % 6],
            );
        }
    );
    boundary_test!(
        uber_trick_shutdown_boundary,
        0x0018_4b70,
        ssx3_game_base::difftest::fakes::deleted_body,
        uber_trick_shutdown_a,
        48,
        |c, seed, _rng| {
            put(
                c,
                APP_OBJ,
                APP_FE_MODULE,
                if seed % 3 == 0 { 0 } else { MODULE_OBJ },
            );
        }
    );
    boundary_test!(
        uber_trick_on_activate_boundary,
        0x0018_4be0,
        ssx3_game_base::difftest::fakes::deleted_body,
        uber_trick_on_activate_a,
        64,
        |c, seed, _rng| {
            put(c, THIS, UT_WIDGET_LEFT, widget_or_zero(seed, seed / 4));
            put(c, THIS, UT_WIDGET_RIGHT, widget_or_zero(seed / 2, seed / 3));
        }
    );
    boundary_test!(
        enter_lodge_on_activate_boundary,
        0x001f_7210,
        ssx3_game_base::difftest::fakes::deleted_body,
        enter_lodge_on_activate_a,
        64
    );
    boundary_test!(
        enter_lodge_shutdown_boundary,
        0x001f_7298,
        ssx3_game_base::difftest::fakes::deleted_body,
        enter_lodge_shutdown_a,
        24
    );

    // -----------------------------------------------------------------------------------------
    // OVScreenSession, the small members. Branch coverage: screen creation and widget lookups
    // fail/succeed; the picture and indicator widgets present and missing; both input queries
    // zero and nonzero; the flag of the color setters zero, nonzero, with the upper half set;
    // the notification in {8, 9} and outside it (also with upper halves); the indicator count
    // zero, negative, one and eight with every array slot filled and empty.

    boundary_test!(
        session_init_boundary,
        0x0020_86a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_init_a,
        96
    );
    boundary_test!(
        session_on_activate_boundary,
        0x0020_8b00,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_on_activate_a,
        64
    );
    boundary_test!(
        session_shutdown_boundary,
        0x0020_8b78,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_shutdown_a,
        48
    );
    boundary_test!(
        session_hide_map_pic_boundary,
        0x0020_8bb8,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_hide_map_pic_a,
        64,
        |c, seed, _rng| {
            put(c, THIS, SS_PICTURE, widget_or_zero(seed, seed / 5));
            put(
                c,
                THIS,
                SS_PLAYER_INDICATOR,
                widget_or_zero(seed / 2, seed / 3),
            );
        }
    );
    boundary_test!(
        session_on_widget_notify_boundary,
        0x0020_8ef8,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_on_widget_notify_a,
        48,
        |c, seed, _rng| {
            c.g[A2][0] = [
                8,
                9,
                7,
                10,
                0x1_0000_0008,
                0xffff_ffff_0000_0009,
                0,
                u64::MAX,
                0xffff_ffff_ffff_fff8,
                0x8000_0008,
            ][seed as usize % 10];
        }
    );
    boundary_test!(
        session_load_map_image_boundary,
        0x0020_8f10,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_load_map_image_a,
        48
    );
    boundary_test!(
        session_post_input_boundary,
        0x0020_9300,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_post_input_a,
        64,
        |c, seed, _rng| {
            c.g[A1][0] = wide(INPUT_OBJ, seed);
            // The first query is call 0, the second call 1: zero and nonzero in every pairing.
            answer_at(c, 0, [0, 1, 0, 0x1_0000_0000][seed as usize % 4]);
            answer_at(c, 1, [0, 0, 5, 0x1_0000_0000][(seed / 4) as usize % 4]);
        }
    );
    boundary_test!(
        session_set_highlight_color_boundary,
        0x0020_95e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_set_highlight_color_a,
        48,
        |c, seed, _rng| {
            c.g[A1][0] = wide(widget(seed), seed);
            c.g[A2][0] = [0, 1, 5, 0x1_0000_0000, u64::MAX, 0, 2, 0x8000_0000][seed as usize % 8];
        }
    );
    boundary_test!(
        session_set_unlocked_color_boundary,
        0x0020_9648,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_set_unlocked_color_a,
        48,
        |c, seed, _rng| {
            c.g[A1][0] = wide(widget(seed), seed);
            c.g[A2][0] = [0, 1, 5, 0x1_0000_0000, u64::MAX, 0, 2, 0x8000_0000][seed as usize % 8];
        }
    );

    /// The indicator count and arrays of the session object: the count, the player indicator and
    /// every map indicator / label slot filled or empty by seed.
    fn indicators(c: &mut Cpu, seed: u32) {
        put(
            c,
            THIS,
            SS_COUNT,
            [0, 1, 3, 8, u32::MAX, 5, 2, 0x8000_0000][seed as usize % 8],
        );
        put(c, THIS, SS_PLAYER_INDICATOR, widget_or_zero(seed / 3, 15));
        for i in 0..8 {
            put(
                c,
                THIS,
                SS_INDICATORS + 4 * i,
                widget_or_zero(seed / 2 + i, seed + i),
            );
            put(
                c,
                THIS,
                SS_LABELS + 4 * i,
                widget_or_zero(seed + i / 2, seed / 7 + i),
            );
        }
    }

    boundary_test!(
        session_hide_indicators_boundary,
        0x0020_9fd0,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_hide_indicators_a,
        160,
        |c, seed, _rng| indicators(c, seed)
    );
    boundary_test!(
        session_destroy_indicators_boundary,
        0x0020_a088,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_destroy_indicators_a,
        160,
        |c, seed, _rng| indicators(c, seed)
    );

    // -----------------------------------------------------------------------------------------
    // OVList_Clear. Branch coverage: the circular list has 0..4 nodes (empty, one, several).
    boundary_test!(
        ov_list_clear_boundary,
        0x0021_2788,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_list_clear_a,
        40,
        |c, seed, _rng| {
            let nodes = seed % 5;
            let node = |k: u32| LIST_NODES + 0x10 * k;
            c.bus.write32(LIST_OBJ + 4, node(0));
            for k in 0..nodes {
                c.bus.write32(node(k), node(k + 1));
            }
            c.bus.write32(node(nodes), node(0));
            c.bus.write32(node(0) + 4, 0x1234);
            c.g[A0][0] = wide(LIST_OBJ, seed);
        }
    );

    // -----------------------------------------------------------------------------------------
    // OVScreenReadPrivateMessage. Branch coverage: screen creation fails/succeeds and every
    // widget lookup (title, box, three buttons, scroll) finds or misses (per call, by the
    // callee answers over many seeds); transition-in with `entering` zero, nonzero and wide and
    // the packet pending or not; update with the game-comm object missing, with `+0x68` zero,
    // with `+0x68` set and `+0x64` zero or set, with and without a screen, packet pending or not;
    // the child event 0x16 with a matching and a different child; the widget action events 6, 5,
    // 0xd, other and wide ones with and without a screen and with and without an open keyboard,
    // the text empty and not; the keyboard helpers with random lanes.

    boundary_test!(
        read_message_init_boundary,
        0x0021_0940,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_init_a,
        240
    );
    boundary_test!(
        read_message_transition_in_boundary,
        0x0021_0b58,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_transition_in_a,
        64,
        |c, seed, _rng| {
            c.g[A1][0] = [0, 1, 0x1_0000_0000, 5, 0, u64::MAX][seed as usize % 6];
            answer_at(c, 0, [0, 1, 0x1_0000_0000, 0][(seed / 6) as usize % 4]);
        }
    );
    boundary_test!(
        read_message_update_boundary,
        0x0021_0d20,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_update_a,
        240,
        |c, seed, _rng| {
            if seed % 5 == 0 {
                c.bus.write32(GAME_GP.wrapping_sub(0x204), 0);
            }
            put(c, COMM_OBJ, 0x68, [0, 1, 0, 7][(seed / 5) as usize % 4]);
            put(c, COMM_OBJ, 0x64, [0, 0, 1, 9][(seed / 20) as usize % 4]);
            put(
                c,
                THIS,
                SCREEN,
                if (seed / 3) % 4 == 0 { 0 } else { SCREEN_OBJ },
            );
            put(
                c,
                THIS,
                STATE_FLAGS,
                [0, u32::MAX, 0x3f00, 0x1234_5678][(seed / 7) as usize % 4],
            );
        }
    );
    boundary_test!(
        read_message_on_child_event_boundary,
        0x0021_0dd0,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_on_child_event_a,
        64,
        |c, seed, _rng| {
            c.g[A2][0] = [0x16, 0x16, 0x15, 0x1_0000_0016, 0, 0x16, u64::MAX][seed as usize % 7];
            let keyboard = widget(seed / 7);
            put(
                c,
                THIS,
                RM_KEYBOARD,
                if seed % 11 == 0 { 0 } else { keyboard },
            );
            c.g[A1][0] = if (seed / 3) % 3 == 0 {
                keyboard as u64
            } else {
                wide(widget(seed / 5 + 1), seed)
            };
        }
    );
    boundary_test!(
        read_message_on_widget_action_boundary,
        0x0021_0df0,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_on_widget_action_a,
        320,
        |c, seed, _rng| {
            c.g[A2][0] =
                [6, 5, 0xd, 0, 7, 0x1_0000_0006, 0xe, 4, u64::MAX, 0xd, 6, 5][seed as usize % 12];
            put(
                c,
                THIS,
                SCREEN,
                if (seed / 12) % 5 == 0 { 0 } else { SCREEN_OBJ },
            );
            put(
                c,
                THIS,
                RM_KEYBOARD,
                if (seed / 3) % 2 == 0 { 0 } else { POPUP_OBJ },
            );
            put(
                c,
                THIS,
                STATE_FLAGS,
                [0, u32::MAX, 0x3f00, 0x1234_5678][(seed / 7) as usize % 4],
            );
        }
    );
    boundary_test!(
        read_message_open_keyboard_boundary,
        0x0021_0f40,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_open_keyboard_a,
        48
    );
    boundary_test!(
        read_message_create_keyboard_boundary,
        0x0021_0fa0,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_create_keyboard_a,
        48
    );

    // -----------------------------------------------------------------------------------------
    // OVScreenSession: UpdateIndicators and OnWidgetAction; OVScreenReplayMenu_Init;
    // cFEStateProfileLoad: RefreshSlots and SetupTitles.
    //
    // Branch coverage. UpdateIndicators: the player indicator present and missing, the
    // "SessionViewPoints" owner chain missing (`+0xa0` zero) and present with every current
    // value 0..9 (including past the count), the count zero, negative and up to eight, each
    // slot filled and empty. OnWidgetAction: no widget; the events 1..7, 0, 8 and wide or
    // negative words; the confirm flag zero, one and other; the widget's value zero and nonzero;
    // the depth counter 1..4 and the tables' entries. ReplayMenu_Init: screen creation fails and
    // succeeds, the `+0xa0` word changed by a callee (seeds with `seed % 3 == 1`) or left zero,
    // the camera word zero and nonzero, the menu and the save option found and missing.
    // RefreshSlots: card query and directory query zero and nonzero in every pairing (by the
    // callee answers over many seeds). SetupTitles: no branches (the widgets always found).

    /// Gives every fixture widget the owner chain `UpdateIndicators` follows: `+0xa0` points to the
    /// next widget (or is empty by seed), whose `+0x18` is the current session number.
    fn session_numbers(c: &mut Cpu, seed: u32) {
        for k in 0..16u32 {
            let owner = if (seed + k) % 4 == 0 {
                0
            } else {
                widget(k + 1)
            };
            put(c, widget(k), 0xa0, owner);
            put(c, widget(k), 0x18, (seed + k) % 10);
        }
    }

    // -----------------------------------------------------------------------------------------
    // n37: `OVScreenSession_TransitionIn` and `_UpdateConfirmPopup`. The old bodies run the real
    // wide formatter (`UStr_SprintfAsciiFmt_2`) and the real `UIText_SetWideString` chain; the
    // typed side formats and sets the text natively, so the records of that chain (and the
    // setter's) are dropped and its outer callbacks (dirty/style, free, allocate, count lines)
    // are compared. The private `"SessionPoint%d"`/`"$%d"` buffers are answered as in the other
    // fixtures of this module.

    /// The records of the formatter and setter chain the typed side does in Rust.
    fn n37_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            FORMAT_ASCII_2 | FROM_ASCII_2 | TO_ASCII_2 | SET_WIDE | SET_STRING | 0x003a_0c70
            | 0x0039_7ad8 | 0x003a_0eb0 | ASCII_LENGTH | 0x003d_c450 | 0x003d_c148
            | 0x003d_c038 | 0x003d_bfd8 | 0x003d_be90 | 0x003d_bca0 | 0x003d_be20 | 0x003d_be40
            | 0x0041_2500 | 0x0041_2550 | 0x0041_2608 | 0x0041_26a0 | 0x0041_1b08 | 0x0041_1c38
            | 0x0041_23e8 | 0x0041_6210 => fakes::Map::Drop(0),
            _ => keep(c, record),
        }
    }

    /// The fixture of the two session functions: the real text chain, usable string manager,
    /// position and allocator answers, the rider chain behind the game module, the
    /// session count (call 5 of the transition) and the confirm flag by seed.
    fn n37_fixture(c: &mut Cpu, seed: u32) {
        c.bus.write32(N37, 1);
        // The formats the old bodies hand `sprintf` and the real wide formatter (the typed side
        // formats natively): on hash words the text runs over the stack buffers and the saved
        // registers, or `sprintf` meets a conversion it does not know.
        for (at, format) in [
            (0x0047_1808, "SessionPoint%d"),
            (0x004a_2558, "%s %d"),
            (0x004a_26f0, "%s: %d"),
            (0x004a_26f8, "$%d"),
        ] {
            difftest::put_c_str(c, at, format);
        }
        for (base, text) in [(WIDE_A, "Run"), (WIDE_B, "Peak 12 Session")] {
            let mut address = base;
            for unit in text.encode_utf16() {
                c.bus.write16(address, unit);
                address += 2;
            }
            c.bus.write16(address, 0);
        }
        put(c, OWNER_OBJ, 0x0c, SCENE_OBJ);
        put(c, SCENE_OBJ, 0x28, RIDER_OBJ);
        put(c, RIDER_OBJ, 0x6c0, GVT);
        for k in 0..4u32 {
            put(c, VEC_OBJ, 4 * k, FLOATS[((seed + k) % 8) as usize]);
        }
        if seed % 5 == 0 {
            // No game module: the location selection is skipped.
            put(c, APP_OBJ, 0x84, 0);
        }
        c.bus.write32(ALWAYS, (seed % 3 != 0) as u32);
        put(c, THIS, SS_CONFIRM_FLAG, (seed / 2) % 2);
        let counts: [u64; 12] = [0, 1, 2, 3, 4, 8, 9, u64::MAX, 0x1_0000_0003, 5, 2, 7];
        answer_at(c, 5, counts[(seed as usize / 3) % 12]);
    }

    macro_rules! n37_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $tweak:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                let tweak: fn(&mut Cpu, u32) = $tweak;
                fakes::boundary_mapped(
                    new,
                    $seeds,
                    &|c, seed| {
                        setup(c, seed, $entry);
                        n37_fixture(c, seed);
                        tweak(c, seed);
                    },
                    n37_map,
                    &[],
                );
            }
        };
    }

    // Branch coverage: `on` zero and set (a whole register with a stale upper half); the session
    // count 0, 1, 2, 3, 4, 8, 9, negative one and a wide 3 (entries below and at the count,
    // the first entry, the last of more than two and the last of two); the label missing and
    // found; the text lookup answering null and a string; the game module absent and present
    // (the position getter, the marker search answering 0, 1, negative one, wide and pointer
    // words); the confirm widgets missing and found; unwinds from call 0 up.
    n37_test!(
        session_transition_in_boundary,
        0x0020_87f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_transition_in_a,
        480,
        |c, seed| {
            c.g[A1][0] = [1, 0, 7, 0x1_0000_0001, 1, 1, 0x8000_0000_0000_0000][seed as usize % 7];
            hold_live::<LiveQuads>(c, VEC_OBJ);
        }
    );

    // Branch coverage: the confirm flag clear (the popup hidden, the list and menu missing and
    // found) and set (the menu, list, string lookup null and found, title widget missing and
    // found, the cash, cost, extra text, yes and no widgets missing and found, the money words
    // of every size); unwinds from call 0 up.
    n37_test!(
        session_update_confirm_popup_boundary,
        0x0020_8f88,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_update_confirm_popup_a,
        480,
        |_c, _seed| {}
    );

    boundary_test!(
        session_update_indicators_boundary,
        0x0020_9e78,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_update_indicators_a,
        200,
        |c, seed, _rng| {
            indicators(c, seed);
            session_numbers(c, seed);
        }
    );
    boundary_test!(
        session_on_widget_action_boundary,
        0x0020_8c28,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_on_widget_action_a,
        480,
        |c, seed, _rng| {
            // The old body is a dispatcher: enter it at its first address.
            c.pc = 0x0020_8c28;
            c.g[A2][0] = [
                1,
                2,
                3,
                4,
                5,
                5,
                5,
                6,
                6,
                7,
                0,
                8,
                0x1_0000_0005,
                0xffff_ffff_0000_0006,
                u64::MAX,
                5,
                6,
                1,
                2,
            ][seed as usize % 19];
            let button = widget(seed / 19);
            c.g[A1][0] = if seed % 11 == 0 {
                0
            } else {
                wide(button, seed)
            };
            put(c, button, WIDGET_VALUE, [0, 1, 5][(seed / 57) as usize % 3]);
            put(
                c,
                THIS,
                SS_CONFIRM_FLAG,
                [0, 1, 7][(seed / 171) as usize % 3],
            );
            put(
                c,
                THIS,
                STATE_FLAGS,
                [0, u32::MAX, 0x3f00, 0x1234_5678][(seed / 5) as usize % 4],
            );
            // The race-music handoff's counters and tables: small, in-range entries.
            c.bus.write32(
                GAME_GP.wrapping_sub(0x69c),
                [1, 2, 3, 4, 1, u32::MAX][(seed / 7) as usize % 6],
            );
            for k in 0..8u32 {
                c.bus
                    .write32(SESSION_DEPTH_TABLE - 8 + 4 * k, (k + seed) % 4);
            }
            for k in 0..4u32 {
                c.bus
                    .write32(SESSION_VALUE_TABLE + 4 * k, 0x100 + k * 7 + seed);
            }
        }
    );
    boundary_test!(
        replay_menu_init_boundary,
        0x0020_dc68,
        ssx3_game_base::difftest::fakes::deleted_body,
        replay_menu_init_a,
        160,
        |c, seed, _rng| {
            put(c, REPLAY_OBJ, 0x608, [0, 1, 5][seed as usize % 3]);
            put(
                c,
                REPLAY_OBJ,
                0x90,
                [0, 8, u32::MAX][(seed / 3) as usize % 3],
            );
            // Half of the seeds hold the replay as a live typed object (its `Loaded` is read).
            if seed % 2 == 0 {
                adopt_replay(c, REPLAY_OBJ);
            }
        }
    );
    boundary_test!(
        profile_load_refresh_slots_boundary,
        0x0018_f9d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        profile_load_refresh_slots_a,
        160,
        |c, _seed, _rng| {
            c.bus.write32(ALWAYS, 1);
            // The slot name format the old body hands `sprintf` (the typed side formats it).
            difftest::put_c_str(c, 0x0045_e260, "player%d");
        }
    );
    boundary_test!(
        profile_load_setup_titles_boundary,
        0x0019_02c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        profile_load_setup_titles_a,
        24,
        |c, _seed, _rng| {
            c.bus.write32(ALWAYS, 1);
            // The slot text and name formats the old body hands `sprintf` (the typed side
            // formats them).
            difftest::put_c_str(c, 0x004a_12c0, "%d");
            difftest::put_c_str(c, 0x0045_e260, "player%d");
        }
    );

    // -----------------------------------------------------------------------------------------
    // n47: `uber_trick_set_button_icon`, `session_update`, `session_create_player_indicator`,
    // `session_create_map_indicators` and `read_message_set_text`. The old bodies' out-values
    // (the widget size vector, the session record, the `cBXString` cell) are real memory the
    // fakes fill or the real callee writes; the typed side reads them from its lent buffers or
    // in place. The records of the producers the typed side owns are dropped: the session
    // lookup (read in place) and the three string wrappers (the owned cores make the same inner
    // calls, which both sides record).

    fn n47_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            BX_CTOR_CSTR | BX_APPEND_CSTR | BX_DTOR | SESSION_INFO => fakes::Map::Drop(0),
            _ => keep(c, record),
        }
    }

    /// The common n47 fixture: the real string chain (usable strlen, allocator and answers), the
    /// icon class's vtable replaced by fakes, the rider's position getter, the 60 Hz rate and an
    /// ASCII name.
    fn n47_fixture(c: &mut Cpu, seed: u32, rng: &mut difftest::Rng) {
        c.bus.write32(N37, 1);
        c.bus.write32(N47, 1);
        c.bus.write32(ssx3_game_base::tick::APPMAN_PTR, 0);
        fill_vtable(c, rng, ICON_VTABLE);
        put(c, OWNER_OBJ, 0x0c, SCENE_OBJ);
        put(c, SCENE_OBJ, 0x28, RIDER_OBJ);
        put(c, RIDER_OBJ, 0x6c0, GVT);
        for k in 0..4u32 {
            put(c, VEC_OBJ, 4 * k, FLOATS[((seed + k) % 8) as usize]);
        }
        for (k, byte) in b"Bob\0".iter().enumerate() {
            c.bus.write8(NAME_TEXT + k as u32, *byte);
        }
        put(c, THIS, SS_PICTURE, widget(seed));
        c.bus.write32(ALWAYS, (seed % 5 != 0) as u32);
    }

    macro_rules! n47_test {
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
                        n47_fixture(c, seed, &mut rng);
                        tweak(c, seed, &mut rng);
                    },
                    n47_map,
                    &[],
                );
            }
        };
    }

    /// A session id the lookup finds (a record of the table), or one it does not.
    fn n47_track_id(c: &mut Cpu, seed: u32) {
        let id = c
            .bus
            .read32(SESSION_TABLE + SESSION_STRIDE * (seed % SESSION_COUNT));
        put(
            c,
            TRACK_OBJ,
            0,
            if seed % 4 == 0 { 0x7777_7777 } else { id },
        );
    }

    // Branch coverage: no element (the icon hidden) and an element (the size read back from the
    // lent vector, its z word kept, the scale 1, 0.5 and the other float words), its pointer with
    // a stale upper half; unwinds from call 0 up.
    fn button_icon_element(c: &mut Cpu, seed: u32) {
        let element = widget(seed / 4 + 3);
        c.g[A1][0] = match seed % 4 {
            0 => 0,
            1 => wide(element, seed),
            _ => element as u64,
        };
        for k in 0..4u32 {
            put(
                c,
                element,
                0x0c + 4 * k,
                FLOATS[((seed + 3 * k) % 8) as usize],
            );
        }
        c.f[12] = FLOATS[(seed / 4 % 8) as usize];
    }

    n47_test!(
        uber_trick_set_button_icon_boundary,
        0x0018_3d08,
        ssx3_game_base::difftest::fakes::deleted_body,
        uber_trick_set_button_icon_a,
        160,
        |c, seed, _rng| button_icon_element(c, seed)
    );

    // The same with a typed element, as `UIEngine_LoadTextures` makes them: its guest bytes are
    // wrong.
    n47_test!(
        uber_trick_set_button_icon_typed_element,
        0x0018_3d08,
        ssx3_game_base::difftest::fakes::deleted_body,
        uber_trick_set_button_icon_a,
        160,
        |c, seed, _rng| {
            button_icon_element(c, seed);
            difftest::adopt_stale::<TextureElement>(c, widget(seed / 4 + 3));
        }
    );

    // Branch coverage: the picture hidden (early exit with the word); no request (fade cleared,
    // picture hidden) and a request (fade 0, 0.1, 0.9, 1 and 2: stepped or not; the colour vector
    // lent to `setColor`; shown); the async status 3, other and wide 3 with and without a
    // request, the picture missing/found; the pulse's four cases (rising above and below 21.5,
    // falling above and below 18) and zero velocity; the eight labels missing and found; unwinds
    // from call 0 up. The old body reads the labels' z from a stale stack word when there is no
    // request: zeroed here (the typed side's value there).
    n47_test!(
        session_update_boundary,
        0x0020_9370,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_update_a,
        360,
        |c, seed, _rng| {
            let request = [0, 1, 1, 7][(seed % 4) as usize];
            put(c, THIS, SS_REQUEST, request);
            put(
                c,
                THIS,
                SS_PICTURE_HIDDEN,
                if seed % 11 == 0 {
                    [1, 5, u32::MAX][(seed / 11) as usize % 3]
                } else {
                    0
                },
            );
            put(
                c,
                THIS,
                SS_FADE,
                [0, 0x3dcc_cccd, 0x3f66_6666, 0x3f80_0000, 0x4000_0000][(seed / 4) as usize % 5],
            );
            put(
                c,
                THIS,
                SS_BOB,
                [
                    0x4190_0000,
                    0x41ac_0000,
                    0x41b0_0000,
                    0x4188_0000,
                    0x41a0_0000,
                    0x4170_0000,
                ][(seed / 3) as usize % 6],
            );
            put(
                c,
                THIS,
                SS_BOB_VELOCITY,
                [0, 0x3e23_d70a, 0xbe23_d70a, 0x3e23_d70a, 0x8000_0000][(seed / 7) as usize % 5],
            );
            for k in 0..8u32 {
                let icon = if (seed + k) % 3 == 0 {
                    0
                } else {
                    widget(seed / 3 + k)
                };
                put(c, THIS, SS_LABELS + 4 * k, icon);
            }
            for k in 0..24u32 {
                put(
                    c,
                    THIS,
                    SS_ICON_POS + 4 * k,
                    FLOATS[((seed + k) % 8) as usize],
                );
            }
            c.bus.write32(GAME_GP.wrapping_sub(0x5504), 0x3dcc_cccd);
            c.bus.write32(GAME_GP.wrapping_sub(0x5500), 0xbe23_d70a);
            c.bus.write32(GAME_GP.wrapping_sub(0x54fc), 0x3e23_d70a);
            // The async status call: after the overlay update and the picture's calls (one
            // without a request, two with one).
            let status_call = if request == 0 { 2 } else { 3 };
            let statuses: [u64; 6] = [3, 3, 0, 1, 0x1_0000_0003, 3];
            answer_at(c, status_call, statuses[(seed / 5) as usize % 6]);
            c.bus.write32(difftest::SP - 0x78, 0);
        }
    );

    // Branch coverage: the track id found (every record) and not found; the position getter's
    // float words (zero, one, negative, large: negative ratios and the unsigned conversion of
    // the pixel sums); unwinds from call 0 up.
    n47_test!(
        session_create_player_indicator_boundary,
        0x0020_96a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_create_player_indicator_a,
        240,
        |c, seed, _rng| {
            n47_track_id(c, seed);
            hold_live::<LiveQuads>(c, VEC_OBJ);
        }
    );

    // The rider comes from the live game module and AI, not from their stale blocks: the calls
    // match a run whose blocks are right.
    #[test]
    fn session_create_player_indicator_reads_live_race_objects() {
        let run = |stale: bool, live: bool| {
            let mut c = difftest::fresh();
            let mut rng = setup(&mut c, 1, 0x0020_96a8);
            n47_fixture(&mut c, 1, &mut rng);
            n47_track_id(&mut c, 1);
            if stale {
                // The blocks lead to an AI with no rider; the live objects lead to the rider.
                put(&mut c, OWNER_OBJ, 0x0c, OWNER_OBJ + 0x80);
                put(&mut c, SCENE_OBJ, 0x28, 0);
                if live {
                    c.object::<GameModule>(OWNER_OBJ).ai = SCENE_OBJ;
                    c.object::<Ai>(SCENE_OBJ).riders[0] = RIDER_OBJ;
                }
            }
            session_create_player_indicator_a(&mut c);
            let n = c.bus.read32(fakes::LOG_COUNT);
            (0..n)
                .map(|i| {
                    let at = fakes::LOG_START + 0x220 * i;
                    (c.bus.read32(at), c.bus.read64(at + 0x10 + 16 * 4) as u32)
                })
                .collect::<Vec<_>>()
        };
        let truth = run(false, false);
        assert!(!truth.is_empty());
        // Stale blocks and nothing live (what the unfixed port saw): another receiver.
        assert_ne!(run(true, false), truth);
        assert_eq!(run(true, true), truth);
    }

    // Branch coverage: the marker count 0, 1, 2, 3, 5, negative one, a wide 2 and a wide
    // negative (early exits and loops of one to five markers); the first marker present or
    // absent (the later ones by the callee answers); the track id found and not found; unwinds
    // from call 0 up.
    n47_test!(
        session_create_map_indicators_boundary,
        0x0020_9970,
        ssx3_game_base::difftest::fakes::deleted_body,
        session_create_map_indicators_a,
        320,
        |c, seed, _rng| {
            n47_track_id(c, seed);
            let counts: [u64; 8] = [
                0,
                1,
                2,
                3,
                5,
                u64::MAX,
                0x1_0000_0002,
                0xffff_ffff_0000_0003,
            ];
            answer_at(c, 5, counts[(seed / 3) as usize % 8]);
            answer_at(c, 6, if seed % 3 == 0 { 0 } else { 1 });
            answer_at(c, 7, (VEC_OBJ - 8) as u64);
        }
    );

    // Branch coverage: the scroll widget missing and found; the flag 0, 1, 5 and a wide word
    // with only an upper half (the long prefix with any nonzero 64-bit flag); unwinds from call
    // 0 up (inside the string cores too).
    n47_test!(
        read_message_set_text_boundary,
        0x0021_0bd8,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_set_text_a,
        240,
        |c, seed, _rng| {
            c.g[A1][0] = NAME_TEXT as u64;
            c.g[A2][0] = [0, 1, 5, 0x1_0000_0000][(seed % 4) as usize];
        }
    );
}
