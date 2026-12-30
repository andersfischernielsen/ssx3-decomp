//! n16 writer 3: the debug `LobbyMenu` (`cDebugLobbyScreen`) of `src/fe/debugfe.cpp`: its
//! constructor/destructor, event hook and state machine, the page hooks it hands to its sub
//! menus, the page initialisers/fillers/destroyers and the debug renderer.
//!
//! Persistent guest layouts (the `LobbyMenu` object with its menu stack at `+8`, the nine page
//! objects inside it, the net globals object, the font object) keep their addresses and field
//! offsets; every temporary is a Rust local. Calls into code that is not typed here stay address
//! bridges that prepare exactly the registers the old body prepared (whole 64-bit values where
//! the old body forwarded a register unchanged). Pointers to scratch words that a legacy callee
//! reads or writes (the owner words of the page constructors, the `sprintf` and out-parameter
//! buffers) are lent below the stack pointer (`scratch::lend`), never in a frame of this
//! unit. Nothing here charges cycles, opens guest stack frames or services kernel objects.
//!
//! The renderer's font arithmetic goes through the PS2 FPU helpers (`FpuF32`), which are the
//! ones `mul.s` uses; constants are the `.lit4` words of the original image.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored adapters
//! are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::with_font;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

// ---------------------------------------------------------------------------------------------
// Shared helpers.

fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// The register value of an address computed with `addiu`/`addu` (`sx(base + field)`).
fn ad(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

/// `lw`: the sign-extended word at `base + field`.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

fn gp_addr(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw` of the global at `gp + offset`.
fn gp_word(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_addr(c, offset);
    c.lw(address)
}

fn set_gp_word(c: &mut Cpu, offset: i32, value: u64) {
    let address = gp_addr(c, offset);
    c.sw(address, value);
}

/// Call guest code at `target`: a0..a3 are set from `args` (unlisted ones zero), arguments five
/// to eight go to t0..t3. Whole 64-bit register values are passed on unchanged.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// The `{ i16 delta; i16; u32 fn }` slot `slot` of the table at `object + vtable_field`:
/// the adjusted `this` and the target.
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

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// Layouts and legacy callees.

/// `LobbyMenu` (`cDebugLobbyScreen`) fields; the nine pages are objects inside it.
mod lm {
    pub const VTABLE: u32 = 0x00;
    pub const STATE: u32 = 0x04;
    /// The menu stack (`cMenuSys`): the entry count at `+8`, the entries from `+0xc`.
    pub const STACK: u32 = 0x08;
    pub const STACK_ENTRIES: u32 = 0x0c;
    pub const FONT: u32 = 0x60;
    pub const APP_B0: u32 = 0x64;
    pub const APP_80_20: u32 = 0x68;
    /// Login method page.
    pub const LOGIN_METHOD: u32 = 0x70;
    /// Message page (`InitMessagePage`).
    pub const MESSAGE: u32 = 0x604;
    pub const PERSONA: u32 = 0x74c;
    pub const PERSONA_ITEMS: u32 = 0x734;
    pub const ROOMS: u32 = 0xd2c;
    pub const OCCUPANTS: u32 = 0x1044;
    pub const CHAT: u32 = 0x1534;
    pub const CHALLENGE: u32 = 0x18c0;
    pub const ABORT: u32 = 0x1aac;
    pub const CHAT_TEXT: u32 = 0x1a44;
    pub const USER: u32 = 0x1c04;
    pub const PASS: u32 = 0x1c08;
    pub const CHALLENGER: u32 = 0x1c0c;
    pub const CHANNEL: u32 = 0x1c10;
    pub const ERROR: u32 = 0x1c14;
}

/// `cMenu` page fields shared by the page hooks and initialisers.
mod page {
    pub const VTABLE: u32 = 0x12c;
    pub const OWNER: u32 = 0x130;
    pub const OWNER2: u32 = 0x134;
}

/// Menu item array stride and the item vtable slot of the array destructor.
const ITEM_SIZE: u32 = 0x24;
const ITEM_VTABLE: u32 = 0x10;
const ITEM_DTOR_SLOT: u32 = 8;

/// gp-relative globals.
const GP_APP: i32 = -0x848; // D_004A28A8
const GP_NET: i32 = -0xc8; // D_004A3028 (the net globals object)
const GP_COMM: i32 = -0x238; // D_004A2EB8 (the comm system)
const GP_DEFAULT_STRING: i32 = 0xda0; // D_004A3E90
const GP_INSTANCE: i32 = 0x1da0; // cDebugLobbyScreen_instance
const GP_CONTROL: i32 = 0x304;
const GP_NET_FLAG: i32 = -0x1f38; // D_004A11B8

/// The net globals object (`D_004A3028`).
mod net {
    pub const LOGIN_USER: u32 = 0x48;
    pub const LOGIN_PASS: u32 = 0x4c;
    pub const GAME: u32 = 0x88;
    pub const SEED: u32 = 0x98;
    pub const HOST_IP: u32 = 0xa8;
    pub const MY_IP: u32 = 0xac;
    pub const SEED_VALUE: u32 = 0xb0;
    pub const HOST: u32 = 0xb4;
    pub const ACCOUNT_USER: u32 = 0x260;
    pub const ACCOUNT_PASS: u32 = 0x264;
    pub const ACCOUNT_PASS2: u32 = 0x268;
    pub const ACCOUNT_HOST: u32 = 0x26c;
    pub const F288: u32 = 0x288;
    pub const F28C: u32 = 0x28c;
    pub const PORT: u32 = 0x290;
    pub const F294: u32 = 0x294;
    pub const F298: u32 = 0x298;
    pub const F29C: u32 = 0x29c;
}

/// Absolute globals of `StartNetRace`.
const RACE_FLAG: u32 = 0x0053_5c08;
const NET_CONFIG: u32 = 0x0053_4b30;
const NET_CONFIG_ACTIVE: u32 = NET_CONFIG;
const NET_CONFIG_HOST: u32 = NET_CONFIG + 8;
const NET_CONFIG_PORT: u32 = NET_CONFIG + 0xc;

/// Vtables and string constants of the original image (all in `.rodata`).
const VTABLE_DEBUG_LOBBY: u64 = 0x0046_d350;
const VTABLE_DEBUG_SCREEN: u64 = 0x0046_d948;
const VTABLE_MESSAGE_PAGE: u64 = 0x0046_d740;
const VTABLE_CHALLENGE_PAGE: u64 = 0x0046_d3d0;
const VTABLE_ABORT_PAGE: u64 = 0x0046_d378;
const STR_MESSAGE_TITLE: u64 = 0x0045_d060;
const STR_CHALLENGED: u64 = 0x0046_7da8;
const STR_BY: u64 = 0x0046_7dc0;
const STR_EMPTY: u64 = 0x0046_7dc8;
const STR_ACCEPT: u64 = 0x0046_7dd0;
const STR_DECLINE: u64 = 0x0046_7dd8;
const STR_ABORT: u64 = 0x0046_7de0;
const STR_NO_ROOMS: u64 = 0x0046_7de8;
const STR_NO_OCCUPANTS: u64 = 0x0046_7e00;
const STR_ACCOUNT_HOST: u64 = 0x0045_d248;
const STR_DEDICATED: u64 = 0x004a_1320;
const STR_IP_FORMAT: u64 = 0x0045_cf98;
const STR_ALLOC_NAME: u64 = 0x0045_ce60;

/// Legacy callees (all called through the function table so the call logs match).
mod callee {
    pub const MENU_CTOR: u32 = 0x002c_aa58;
    pub const MENU_DTOR: u32 = 0x002c_aa80;
    pub const ITEM_DTOR: u32 = 0x002c_a280;
    pub const ITEM_SET_ENABLED: u32 = 0x002c_a388;
    pub const MENU_ADD_ITEM: u32 = 0x002c_bcc8;
    pub const MENU_SYS_CTOR: u32 = 0x002c_c018;
    pub const MENU_SYS_DTOR: u32 = 0x002c_c048;
    pub const MENU_SYS_BUSY: u32 = 0x002c_c098;
    pub const MENU_SYS_UPDATE: u32 = 0x002c_c0c0;
    pub const MENU_SYS_RENDER: u32 = 0x002c_c350;
    pub const MENU_SYS_PUSH: u32 = 0x002c_c3b8;
    pub const MENU_SYS_POP: u32 = 0x002c_c460;
    pub const TEXT_ITEM_INIT: u32 = 0x002c_cdf0;
    pub const COMMAND_ITEM_INIT: u32 = 0x002c_cf98;
    pub const NULL_ITEM_INIT: u32 = 0x002c_d2a0;
    pub const SPACE_ITEM_INIT: u32 = 0x002c_d350;
    pub const STRING_DTOR: u32 = 0x0031_8260;
    pub const STRING_ASSIGN: u32 = 0x0031_84e8;
    pub const STRING_ASSIGN_CHARS: u32 = 0x0031_8448;
    pub const OPERATOR_DELETE: u32 = 0x0031_7e50;
    pub const ALLOC_NAMED: u32 = 0x0031_7d70;
    pub const STRCMP: u32 = 0x0041_65a8;
    pub const PAGE_LOGIN_METHOD_CTOR: u32 = 0x001d_a988;
    pub const PAGE_PERSONA_CTOR: u32 = 0x001d_acb8;
    pub const PAGE_ROOMS_CTOR: u32 = 0x001d_ae20;
    pub const PAGE_OCCUPANTS_CTOR: u32 = 0x001d_af08;
    pub const PAGE_CHAT_CTOR: u32 = 0x001d_b028;
    pub const PAGE_CHALLENGE_INIT: u32 = 0x001d_b148;
    pub const PAGE_ABORT_INIT: u32 = 0x001d_b2b0;
    pub const PAGE_DELETE_PERSONA_FILL: u32 = 0x001d_b330;
    pub const PAGE_PERSONA_FILL: u32 = 0x001d_b418;
    pub const PAGE_ROOMS_FILL: u32 = 0x001d_b528;
    pub const PAGE_OCCUPANTS_FILL: u32 = 0x001d_b620;
    pub const PAGE_PERSONA_DESTROY: u32 = 0x001d_d0c8;
    pub const PAGE_LOGIN_METHOD_DESTROY: u32 = 0x001d_cea0;
    pub const MESSAGE_PAGE_INIT: u32 = 0x0017_d200;
    pub const LOBBY_ON_EVENT: u32 = 0x0017_d6f0;
    pub const LOBBY_SHOW_ERROR: u32 = 0x0017_da30;
    pub const LOBBY_UPDATE_STATE: u32 = 0x0017_db18;
    pub const LOBBY_START_NET_RACE: u32 = 0x0017_de70;
    pub const LOBBY_CREATE_ACCOUNT: u32 = 0x0017_e030;
    pub const LOBBY_LOGIN: u32 = 0x0017_e118;
    pub const LOBBY_CREATE_PERSONA: u32 = 0x0017_e1c0;
    pub const LOBBY_DELETE_PERSONA: u32 = 0x0017_e228;
    pub const LOBBY_SELECT_PERSONA: u32 = 0x0017_e290;
    pub const LOBBY_ENTER_ROOM: u32 = 0x0017_e2f8;
    pub const LOBBY_LEAVE_OCCUPANTS: u32 = 0x0017_e368;
    pub const LOBBY_SHOW_OCCUPANT_DETAIL: u32 = 0x0017_e3b8;
    pub const LOBBY_SEND_CHAT: u32 = 0x0017_e418;
    pub const LOBBY_ACCEPT_CHALLENGE: u32 = 0x0017_e490;
    pub const LOBBY_DECLINE_CHALLENGE: u32 = 0x0017_e4f0;
    pub const LOBBY_CANCEL_CHALLENGE: u32 = 0x0017_e558;
    pub const BE_GET_INSTANCE: u32 = 0x0014_dc80;
    pub const BE_GET_INTERFACE: u32 = 0x0014_dd58;
    pub const RACE_SET_EVENT: u32 = 0x0014_5108;
    pub const RACE_SET_EVENT_TYPE: u32 = 0x0014_4df0;
    pub const RACE_SET_NUM_AI: u32 = 0x0014_4d98;
    pub const PLAYER_SET_CTRL: u32 = 0x0014_7220;
    pub const PLAYER_SET_CHAR: u32 = 0x0014_7338;
    pub const PLAYER_SET_RIDER: u32 = 0x0014_72c8;
    pub const COMM_UPDATE: u32 = 0x0025_5a20;
    pub const COMM_RESET: u32 = 0x0025_5f50;
    pub const COMM_CHANNEL_READY: u32 = 0x0025_5d50;
    pub const COMM_OPEN_CHANNEL: u32 = 0x0025_5bf8;
    pub const COMM_SET_CHANNEL: u32 = 0x0025_6bf8;
    pub const LOBBY_POST_EVENT: u32 = 0x0025_9230;
    pub const NET_SEND_CHAT: u32 = 0x0025_aae0;
    pub const NET_UPDATE: u32 = 0x0025_ac50;
    pub const NET_LIST_ACCOUNTS: u32 = 0x0025_b6d8;
    pub const NET_CREATE_ACCOUNT: u32 = 0x0025_b9c8;
    pub const NET_LOGIN: u32 = 0x0025_c610;
    pub const NET_SELECT_PERSONA: u32 = 0x0025_cd28;
    pub const NET_CREATE_PERSONA: u32 = 0x0025_d1b8;
    pub const NET_DELETE_PERSONA: u32 = 0x0025_d428;
    pub const NET_ENTER_ROOM: u32 = 0x0025_d800;
    pub const NET_ROOM_COUNT: u32 = 0x0025_f120;
    pub const NET_ROOM_NAME: u32 = 0x0025_f150;
    pub const NET_OCCUPANT_COUNT: u32 = 0x0025_f1b0;
    pub const NET_OCCUPANT_NAME: u32 = 0x0025_f1e0;
    pub const NET_HAS_ROOM: u32 = 0x0025_f430;
    pub const NET_CANCEL_CHALLENGE: u32 = 0x0025_f628;
    pub const NET_ACCEPT_CHALLENGE: u32 = 0x0025_fb58;
    pub const NET_DECLINE_CHALLENGE: u32 = 0x0025_fc28;
    pub const CONTROL_SET_CHANNEL: u32 = 0x0026_6d58;
    pub const CONTROL_START: u32 = 0x0026_6e30;
    pub const MODULE_NEW: u32 = 0x0023_2720;
    pub const APP_SET_NEXT_MODULE: u32 = 0x0031_6ef8;
    pub const FONT_DRAW_TEXT: u32 = 0x0039_2908;
    pub const FONT_DRAW_LABEL: u32 = 0x0039_1cb0;
    pub const FONT_DRAW_POINTER: u32 = 0x0039_2a60;
    pub const FONT_DRAW_PRINTF: u32 = 0x001d_ca80;
    pub const FONT_DRAW_PRINTF_STATUS: u32 = 0x001d_ca40;
}

// ---------------------------------------------------------------------------------------------
// Menu stack helpers.

/// `while (*list != 0) MenuSys_Pop(list)` over the stack count at `this + 8`.
fn drain_stack(c: &mut Cpu, this: u64) -> Flow {
    let list = ad(this, lm::STACK);
    while rd(c, this, lm::STACK) != 0 {
        call(c, callee::MENU_SYS_POP, &[list])?;
    }
    Ok(())
}

/// `MenuSys_Push(&this->stack, page)`.
fn push_page(c: &mut Cpu, this: u64, page_field: u32) -> Flow {
    call(
        c,
        callee::MENU_SYS_PUSH,
        &[ad(this, lm::STACK), ad(this, page_field)],
    )?;
    Ok(())
}

/// The top menu of the stack (`0` when it is empty): the `lw (count - 1) * 4 + 0xc` of the
/// compiled `sMenuStack_top`.
fn stack_top(c: &mut Cpu, this: u64) -> u64 {
    let count = rd(c, this, lm::STACK);
    if (count as i64) <= 0 {
        return 0;
    }
    let index = (count as u32).wrapping_sub(1) << 2;
    c.lw(at(this, lm::STACK_ENTRIES).wrapping_add(index))
}

/// Copy the app's stored login (`app + 0xc4`, `app + 0xc8`) into the net globals and log in:
/// the shared arm of `ShowError` and `OnLobbyEvent` (event 0xc9). `app` and `net` are the
/// values the caller read before it tested the app's flag.
fn login_from_app(c: &mut Cpu, app: u64, net: u64) -> Flow {
    let user = rd(c, app, 0xc4);
    call(c, callee::STRING_ASSIGN, &[ad(net, net::LOGIN_USER), user])?;
    let app = gp_word(c, GP_APP);
    let net = gp_word(c, GP_NET);
    let pass = rd(c, app, 0xc8);
    call(c, callee::STRING_ASSIGN, &[ad(net, net::LOGIN_PASS), pass])?;
    let net = gp_word(c, GP_NET);
    call(c, callee::NET_LOGIN, &[net])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// LobbyMenu: constructor, destructor, update and event hooks.

/// `LobbyMenu_InitMessagePage(this)`: the message page's menu, its title item and the item added
/// to the menu. Returns `this`.
pub fn lobby_menu_init_message_page(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, callee::MENU_CTOR, &[this])?;
    let item = ad(this, 0x130);
    wr(c, this, page::VTABLE, VTABLE_MESSAGE_PAGE);
    call(c, callee::TEXT_ITEM_INIT, &[item, STR_MESSAGE_TITLE])?;
    call(c, callee::MENU_ADD_ITEM, &[this, item, u64::MAX])?;
    Ok(this)
}

/// `LobbyMenu_LobbyEventHook(_, event)`: hand the event to the live lobby screen, then post it to
/// the top screen. The first argument is not read.
pub fn lobby_menu_lobby_event_hook(c: &mut Cpu, event: u64) -> Flow {
    let instance = gp_word(c, GP_INSTANCE);
    if instance != 0 {
        call(c, callee::LOBBY_ON_EVENT, &[instance, event])?;
    }
    call(c, callee::LOBBY_POST_EVENT, &[event])?;
    Ok(())
}

/// `LobbyMenu_ctor(this)`: set up the menu stack and the nine pages (each constructor takes
/// pointers to words that hold `this`), the default strings and the font/app fields. Returns
/// `this`.
pub fn lobby_menu_ctor(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    wr(c, this, lm::STATE, 0);
    wr(c, this, lm::VTABLE, VTABLE_DEBUG_LOBBY);
    call(c, callee::MENU_SYS_CTOR, &[ad(this, lm::STACK)])?;
    // Twelve owner words (`sDbgOwner o0..o11`), each holding `this`.
    lend(c, 0x30, |c, owners| -> Flow {
        let word = |index: u32| owners.wrapping_add(4 * index);
        let ptr = |index: u32| sx(owners.wrapping_add(4 * index));
        for index in 0..2 {
            c.sw(word(index), this);
        }
        call(
            c,
            callee::PAGE_LOGIN_METHOD_CTOR,
            &[ad(this, lm::LOGIN_METHOD), ptr(0), ptr(1)],
        )?;
        call(c, callee::MESSAGE_PAGE_INIT, &[ad(this, lm::MESSAGE)])?;
        for index in 2..5 {
            c.sw(word(index), this);
        }
        call(
            c,
            callee::PAGE_PERSONA_CTOR,
            &[ad(this, lm::PERSONA), ptr(2), ptr(3), ptr(4)],
        )?;
        c.sw(word(5), this);
        call(c, callee::PAGE_ROOMS_CTOR, &[ad(this, lm::ROOMS), ptr(5)])?;
        for index in 6..8 {
            c.sw(word(index), this);
        }
        call(
            c,
            callee::PAGE_OCCUPANTS_CTOR,
            &[ad(this, lm::OCCUPANTS), ptr(6), ptr(7)],
        )?;
        c.sw(word(8), this);
        call(c, callee::PAGE_CHAT_CTOR, &[ad(this, lm::CHAT), ptr(8)])?;
        for index in 9..11 {
            c.sw(word(index), this);
        }
        call(
            c,
            callee::PAGE_CHALLENGE_INIT,
            &[ad(this, lm::CHALLENGE), ptr(9), ptr(10)],
        )?;
        c.sw(word(11), this);
        call(c, callee::PAGE_ABORT_INIT, &[ad(this, lm::ABORT), ptr(11)])?;
        Ok(())
    })?;
    let default = gp_word(c, GP_DEFAULT_STRING);
    let app = gp_word(c, GP_APP);
    wr(c, this, lm::CHALLENGER, default);
    wr(c, this, lm::USER, default);
    wr(c, this, lm::PASS, default);
    let screen = rd(c, app, 0x80);
    let font = rd(c, screen, 0x18);
    wr(c, this, lm::FONT, font);
    let value = rd(c, app, 0xb0);
    wr(c, this, lm::APP_B0, value);
    let screen = rd(c, app, 0x80);
    let value = rd(c, screen, 0x20);
    wr(c, this, lm::APP_80_20, value);
    set_gp_word(c, GP_INSTANCE, this);
    Ok(this)
}

/// An array of `cCommandMenuItem` destroyed back to front through the item's vtable
/// (`while (begin != elem) (--elem)->~cCommandMenuItem()`), skipped when the array's address is
/// null or the array is empty.
fn destroy_items(c: &mut Cpu, begin: u32, end: u32) -> Flow {
    if begin == 0 || begin == end {
        return Ok(());
    }
    let mut item = end.wrapping_sub(ITEM_SIZE);
    loop {
        vcall(c, sx(item), ITEM_VTABLE, ITEM_DTOR_SLOT, &[0])?;
        let more = begin != item;
        item = item.wrapping_sub(ITEM_SIZE);
        if !more {
            return Ok(());
        }
    }
}

/// `~cMenuItem(item, 2)` of the member at `base + field`.
fn item_dtor(c: &mut Cpu, base: u64, field: u32) -> Flow {
    call(c, callee::ITEM_DTOR, &[ad(base, field), 2])?;
    Ok(())
}

/// `~cMenu(menu, flags)` of the member at `base + field`.
fn menu_dtor(c: &mut Cpu, base: u64, field: u32, flags: u64) -> Flow {
    call(c, callee::MENU_DTOR, &[ad(base, field), flags])?;
    Ok(())
}

/// `~cMenu(page, flags)` of the page itself: the old bodies forward the whole `a0` register
/// (`this`) and the caller's flags register unchanged.
fn base_dtor(c: &mut Cpu, page: u64, flags: u64) -> Flow {
    call(c, callee::MENU_DTOR, &[page, flags])?;
    Ok(())
}

/// `LobbyMenu_dtor(this, flags)`: clear the instance, destroy the members back to front and
/// delete the object when bit 0 of `flags` is set.
pub fn lobby_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, lm::VTABLE, VTABLE_DEBUG_LOBBY);
    set_gp_word(c, GP_INSTANCE, 0);
    for field in [lm::CHALLENGER, lm::PASS, lm::USER] {
        call(c, callee::STRING_DTOR, &[ad(this, field), 2])?;
    }
    item_dtor(c, this, 0x1be0)?;
    menu_dtor(c, this, lm::ABORT, 2)?;
    for field in [0x1a88, 0x1a64, 0x1a4c, 0x1a30, 0x1a14, 0x19f8] {
        item_dtor(c, this, field)?;
    }
    menu_dtor(c, this, lm::CHALLENGE, 2)?;
    destroy_items(c, at(this, 0x16c8), at(this, lm::CHALLENGE))?;
    // The chat page (`this + 0x1534`).
    item_dtor(c, this, lm::CHAT + 0x168)?;
    let delete = flags & 1;
    item_dtor(c, this, lm::CHAT + 0x150)?;
    item_dtor(c, this, lm::CHAT + 0x134)?;
    menu_dtor(c, this, lm::CHAT, 2)?;
    item_dtor(c, this, 0x1510)?;
    destroy_items(c, at(this, 0x11b0), at(this, 0x1510))?;
    // The occupants page (`this + 0x1044`).
    item_dtor(c, this, lm::OCCUPANTS + 0x154)?;
    item_dtor(c, this, lm::OCCUPANTS + 0x138)?;
    menu_dtor(c, this, lm::OCCUPANTS, 2)?;
    destroy_items(c, at(this, 0xe94), at(this, lm::OCCUPANTS))?;
    // The rooms page (`this + 0xd2c`).
    item_dtor(c, this, lm::ROOMS + 0x150)?;
    item_dtor(c, this, lm::ROOMS + 0x134)?;
    menu_dtor(c, this, lm::ROOMS, 2)?;
    call(c, callee::PAGE_PERSONA_DESTROY, &[ad(this, lm::PERSONA), 2])?;
    item_dtor(c, this, lm::PERSONA_ITEMS)?;
    menu_dtor(c, this, lm::MESSAGE, 2)?;
    call(
        c,
        callee::PAGE_LOGIN_METHOD_DESTROY,
        &[ad(this, lm::LOGIN_METHOD), 2],
    )?;
    call(c, callee::MENU_SYS_DTOR, &[ad(this, lm::STACK), 2])?;
    wr(c, this, lm::VTABLE, VTABLE_DEBUG_SCREEN);
    if delete != 0 {
        call(c, callee::OPERATOR_DELETE, &[this])?;
    }
    Ok(())
}

/// `LobbyMenu_Update(this)`: tick the comm and net systems, update the top menu when there is
/// one, then run the state machine.
pub fn lobby_menu_update(c: &mut Cpu, this: u64) -> Flow {
    let comm = gp_word(c, GP_COMM);
    call(c, callee::COMM_UPDATE, &[comm])?;
    let net = gp_word(c, GP_NET);
    call(c, callee::NET_UPDATE, &[net])?;
    if stack_top(c, this) != 0 {
        call(c, callee::MENU_SYS_UPDATE, &[ad(this, lm::STACK)])?;
    }
    call(c, callee::LOBBY_UPDATE_STATE, &[this])?;
    Ok(())
}

/// `LobbyMenu_OnLobbyEvent(this, event)`: the event code (`event[0]`) picks the next state and
/// the menu page; codes outside 0xc9..=0x115 and the unlisted ones do nothing.
pub fn lobby_menu_on_lobby_event(c: &mut Cpu, this: u64, event: u64) -> Flow {
    let code = rd(c, event, 0) as u32;
    if code.wrapping_sub(0xc9) >= 0x4d {
        return Ok(());
    }
    match code {
        0x115 => {
            drain_stack(c, this)?;
            let app = gp_word(c, GP_APP);
            if rd(c, app, 0x74) == 0 {
                wr(c, this, lm::STATE, 0x13);
                push_page(c, this, lm::MESSAGE)?;
            } else {
                wr(c, this, lm::STATE, 0);
            }
        }
        0x102 => {
            let error = rd(c, event, 8);
            call(c, callee::LOBBY_SHOW_ERROR, &[this, error])?;
        }
        0xc9 => {
            let app = gp_word(c, GP_APP);
            let stored = rd(c, app, 0x74);
            let net = gp_word(c, GP_NET);
            if stored != 0 {
                login_from_app(c, app, net)?;
                wr(c, this, lm::STATE, 5);
            } else {
                wr(c, this, lm::STATE, 3);
                push_page(c, this, lm::LOGIN_METHOD)?;
            }
        }
        0xcb => {
            wr(c, this, lm::STATE, 5);
            let net = gp_word(c, GP_NET);
            let user = rd(c, this, lm::USER);
            call(c, callee::STRING_ASSIGN, &[ad(net, net::LOGIN_USER), user])?;
            let net = gp_word(c, GP_NET);
            let pass = rd(c, this, lm::PASS);
            call(c, callee::STRING_ASSIGN, &[ad(net, net::LOGIN_PASS), pass])?;
            let net = gp_word(c, GP_NET);
            call(c, callee::NET_LOGIN, &[net])?;
        }
        0xd4 => {
            let app = gp_word(c, GP_APP);
            if rd(c, app, 0x74) != 0 {
                let net = gp_word(c, GP_NET);
                wr(c, this, lm::STATE, 7);
                call(c, callee::NET_SELECT_PERSONA, &[net, 0])?;
            } else {
                show_personas(c, this)?;
            }
        }
        0xd6 | 0xd8 => show_personas(c, this)?,
        0xda => {
            let app = gp_word(c, GP_APP);
            if rd(c, app, 0x74) != 0 {
                let mut index = 0u64;
                loop {
                    let net = gp_word(c, GP_NET);
                    let count = call(c, callee::NET_ROOM_COUNT, &[net])?;
                    if !((index as i64) < (count as i64)) {
                        break;
                    }
                    let net = gp_word(c, GP_NET);
                    let name = call(c, callee::NET_ROOM_NAME, &[net, index])?;
                    let other = call(c, callee::STRCMP, &[name, STR_DEDICATED])?;
                    if other == 0 {
                        let net = gp_word(c, GP_NET);
                        call(c, callee::NET_ENTER_ROOM, &[net, index, 0])?;
                        wr(c, this, lm::STATE, 0xb);
                    }
                    index += 1;
                }
            } else {
                push_page(c, this, lm::ROOMS)?;
                wr(c, this, lm::STATE, 0xa);
            }
        }
        0xdc => {
            let net = gp_word(c, GP_NET);
            let joined = call(c, callee::NET_HAS_ROOM, &[net])?;
            if joined != 0 {
                push_page(c, this, lm::OCCUPANTS)?;
                wr(c, this, lm::STATE, 0xc);
            } else {
                push_page(c, this, lm::ROOMS)?;
                wr(c, this, lm::STATE, 0xa);
            }
        }
        0xec => {
            if rd(c, this, lm::STATE) == 0xc {
                drain_stack(c, this)?;
                wr(c, this, lm::STATE, 0xf);
                call(
                    c,
                    callee::STRING_ASSIGN_CHARS,
                    &[ad(this, lm::CHALLENGER), ad(event, 8)],
                )?;
                let challenger = rd(c, this, lm::CHALLENGER);
                wr(c, this, lm::CHAT_TEXT, challenger);
                push_page(c, this, lm::CHALLENGE)?;
            } else {
                let net = gp_word(c, GP_NET);
                let text = rd(c, event, 8);
                call(c, callee::NET_DECLINE_CHALLENGE, &[net, text])?;
            }
        }
        0xed | 0xf0 | 0xf1 => {
            wr(c, this, lm::STATE, 0x11);
            drain_stack(c, this)?;
            push_page(c, this, lm::MESSAGE)?;
        }
        0xef => {
            call(c, callee::LOBBY_START_NET_RACE, &[this])?;
            wr(c, this, lm::STATE, 0x10);
        }
        _ => {}
    }
    Ok(())
}

/// The persona page arm shared by events 0xd4 (no stored login), 0xd6 and 0xd8: fill the page
/// from the net globals, push it and enter state 6.
fn show_personas(c: &mut Cpu, this: u64) -> Flow {
    let net = gp_word(c, GP_NET);
    call(c, callee::PAGE_PERSONA_FILL, &[ad(this, lm::PERSONA), net])?;
    push_page(c, this, lm::PERSONA)?;
    wr(c, this, lm::STATE, 6);
    Ok(())
}

/// Push the message page and enter `state` (the arm every `ShowError` state shares).
fn show_error_mode(c: &mut Cpu, this: u64, state: u64) -> Flow {
    wr(c, this, lm::STATE, state);
    push_page(c, this, lm::MESSAGE)
}

/// `LobbyMenu_ShowError(this, error)`: remember the error and, by the current state, enter the
/// matching error mode (0x12..=0x18); other states leave the menu alone.
pub fn lobby_menu_show_error(c: &mut Cpu, this: u64, error: u64) -> Flow {
    wr(c, this, lm::ERROR, error);
    let state = rd(c, this, lm::STATE);
    match (state as u32).wrapping_sub(2) {
        0 => show_error_mode(c, this, 0x12),
        2 => show_error_mode(c, this, 0x14),
        3 => {
            let app = gp_word(c, GP_APP);
            let stored = rd(c, app, 0x74);
            let net = gp_word(c, GP_NET);
            if stored != 0 {
                login_from_app(c, app, net)
            } else {
                show_error_mode(c, this, 0x15)
            }
        }
        5..=7 => show_error_mode(c, this, 0x16),
        9 => show_error_mode(c, this, 0x17),
        11 => show_error_mode(c, this, 0x18),
        _ => Ok(()),
    }
}

/// `LobbyMenu_UpdateState(this)`: run the state machine until the state stops changing.
pub fn lobby_menu_update_state(c: &mut Cpu, this: u64) -> Flow {
    let mut state = rd(c, this, lm::STATE);
    loop {
        if state < 0x19 {
            update_state_step(c, this, state)?;
        }
        let now = rd(c, this, lm::STATE);
        if now == state {
            return Ok(());
        }
        state = rd(c, this, lm::STATE);
    }
}

/// One pass of the `UpdateState` switch for `state` (< 0x19).
fn update_state_step(c: &mut Cpu, this: u64, state: u64) -> Flow {
    let menu = ad(this, lm::STACK);
    match state {
        0 => {
            let comm = gp_word(c, GP_COMM);
            if rd(c, comm, 0x20) ^ 1 == 0 {
                call(c, callee::COMM_RESET, &[comm, 0])?;
            }
            wr(c, this, lm::STATE, 1);
        }
        1 => {
            let comm = gp_word(c, GP_COMM);
            let status = rd(c, comm, 0x20) as u32;
            if status.wrapping_sub(3) >= 2 {
                let net = gp_word(c, GP_NET);
                call(c, callee::NET_LIST_ACCOUNTS, &[net, 0])?;
                wr(c, this, lm::STATE, 2);
            }
        }
        3 => {
            if rd(c, this, lm::STACK) == 0 {
                push_page(c, this, lm::LOGIN_METHOD)?;
            }
        }
        6 => {
            if rd(c, this, lm::STACK) == 0 {
                push_page(c, this, lm::PERSONA)?;
            }
        }
        10 => {
            if rd(c, this, lm::STACK) == 0 {
                push_page(c, this, lm::ROOMS)?;
            }
            let net = gp_word(c, GP_NET);
            call(c, callee::PAGE_ROOMS_FILL, &[ad(this, lm::ROOMS), net])?;
        }
        12 => {
            if rd(c, this, lm::STACK) != 0 {
                let net = gp_word(c, GP_NET);
                call(
                    c,
                    callee::PAGE_OCCUPANTS_FILL,
                    &[ad(this, lm::OCCUPANTS), net],
                )?;
            } else {
                let net = gp_word(c, GP_NET);
                call(c, callee::NET_ENTER_ROOM, &[net, u64::MAX, 0])?;
                wr(c, this, lm::STATE, 0xb);
            }
        }
        13 => {
            if call(c, callee::MENU_SYS_BUSY, &[menu])? == 0 {
                push_page(c, this, lm::ABORT)?;
            }
        }
        14 => {
            if rd(c, this, lm::STACK) == 0 {
                wr(c, this, lm::STATE, 0xc);
                push_page(c, this, lm::OCCUPANTS)?;
            }
        }
        15 => {
            if rd(c, this, lm::STACK) == 0 {
                push_page(c, this, lm::CHALLENGE)?;
            }
        }
        16 => {
            let comm = gp_word(c, GP_COMM);
            let channel = rd(c, this, lm::CHANNEL);
            if call(c, callee::COMM_CHANNEL_READY, &[comm, channel])? != 0 {
                let net = gp_word(c, GP_NET);
                let channel = rd(c, this, lm::CHANNEL);
                let host = rd(c, net, net::HOST);
                call(c, callee::COMM_SET_CHANNEL, &[channel, host])?;
                let object = call(c, callee::ALLOC_NAMED, &[8, STR_ALLOC_NAME, 0x100, 0])?;
                let module = call(c, callee::MODULE_NEW, &[object])?;
                let app = gp_word(c, GP_APP);
                call(c, callee::APP_SET_NEXT_MODULE, &[app, module])?;
                // `int info[4]` of the old frame held `info[0]`, the word `GetLocalAddr` writes:
                // an owned value now (`NetConnStatus("addr")`, asked here).
                let info = crate::fepopups_8::local_address_value(c)?;
                let control = gp_word(c, GP_CONTROL);
                call(c, callee::CONTROL_SET_CHANNEL, &[control, info])?;
                let control = gp_word(c, GP_CONTROL);
                call(c, callee::CONTROL_START, &[control])?;
            }
        }
        17 => {
            if call(c, callee::MENU_SYS_BUSY, &[menu])? == 0 {
                wr(c, this, lm::STATE, 0xc);
                push_page(c, this, lm::OCCUPANTS)?;
            }
        }
        18 | 19 => {
            if call(c, callee::MENU_SYS_BUSY, &[menu])? == 0 {
                wr(c, this, lm::STATE, 0);
            }
        }
        20 | 21 => {
            if call(c, callee::MENU_SYS_BUSY, &[menu])? == 0 {
                wr(c, this, lm::STATE, 3);
                push_page(c, this, lm::LOGIN_METHOD)?;
            }
        }
        22 => {
            if call(c, callee::MENU_SYS_BUSY, &[menu])? == 0 {
                let net = gp_word(c, GP_NET);
                call(c, callee::PAGE_PERSONA_FILL, &[ad(this, lm::PERSONA), net])?;
                push_page(c, this, lm::PERSONA)?;
                wr(c, this, lm::STATE, 6);
            }
        }
        23 => {
            if call(c, callee::MENU_SYS_BUSY, &[menu])? == 0 {
                push_page(c, this, lm::ROOMS)?;
                wr(c, this, lm::STATE, 0xa);
            }
        }
        24 if call(c, callee::MENU_SYS_BUSY, &[menu])? == 0 => {
            push_page(c, this, lm::OCCUPANTS)?;
            wr(c, this, lm::STATE, 0xc);
        }
        _ => {}
    }
    Ok(())
}

/// `LobbyMenu_StartNetRace(this)`: configure the race and player interfaces and the net
/// interface, build the host address text and open the channel.
pub fn lobby_menu_start_net_race(c: &mut Cpu, this: u64) -> Flow {
    let library = call(c, callee::BE_GET_INSTANCE, &[])?;
    let race = call(c, callee::BE_GET_INTERFACE, &[library, 0])?;
    call(c, callee::RACE_SET_EVENT, &[race, 1])?;
    call(c, callee::RACE_SET_EVENT_TYPE, &[race, 4])?;
    call(c, callee::RACE_SET_NUM_AI, &[race, 0])?;
    c.sw(RACE_FLAG, 0);
    set_gp_word(c, GP_NET_FLAG, 1);
    vcall(c, race, 0xc, 8, &[])?;
    let library = call(c, callee::BE_GET_INSTANCE, &[])?;
    let player = call(c, callee::BE_GET_INTERFACE, &[library, 1])?;
    for rider in 2..6u64 {
        call(c, callee::PLAYER_SET_CTRL, &[player, rider, u64::MAX])?;
        call(c, callee::PLAYER_SET_CHAR, &[player, rider, 0])?;
    }
    call(c, callee::PLAYER_SET_RIDER, &[player, 0, 0])?;
    call(c, callee::PLAYER_SET_RIDER, &[player, 1, u64::MAX])?;
    vcall(c, player, 0xc, 8, &[])?;
    let app = gp_word(c, GP_APP);
    let backend = rd(c, app, 0x78);
    let interface = call(c, callee::BE_GET_INTERFACE, &[backend, 7])?;
    c.sw(NET_CONFIG_ACTIVE, 1);
    let net = gp_word(c, GP_NET);
    let host = rd(c, net, net::HOST);
    c.sw(NET_CONFIG_HOST, host);
    vcall(c, interface, 0xc, 8, &[])?;
    let host = c.lw(NET_CONFIG_HOST);
    let net = gp_word(c, GP_NET);
    let address = (if host == 0 {
        rd(c, net, net::HOST_IP)
    } else {
        rd(c, net, net::MY_IP)
    }) as u32;
    // The host address text is an owned value; it is lent, NUL-terminated, on the old frame's
    // 0x100 bytes of scratch to the one register-level callee that reads it.
    let mut text = sprintf_guest_format(
        c,
        STR_IP_FORMAT as u32,
        &[
            Arg::Int(u64::from(address >> 24)),
            Arg::Int(u64::from((address >> 16) & 0xff)),
            Arg::Int(u64::from((address >> 8) & 0xff)),
            Arg::Int(u64::from(address & 0xff)),
        ],
    );
    text.push(0);
    let size = (text.len() as u32).max(0x100);
    let channel = lend(c, size, |c, text_address| {
        for (i, byte) in text.iter().enumerate() {
            c.sb(text_address.wrapping_add(i as u32), u64::from(*byte));
        }
        let text = text_address;
        let comm = gp_word(c, GP_COMM);
        let host = c.lw(NET_CONFIG_HOST);
        let port = c.lhu(NET_CONFIG_PORT);
        call(c, callee::COMM_OPEN_CHANNEL, &[comm, sx(text), port, host])
    })?;
    wr(c, this, lm::CHANNEL, channel);
    wr(c, this, lm::STATE, 0x10);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// LobbyMenu: the page entry points (drain the menu stack, then enter a state).

/// `LobbyMenu_CreateAccount(this, user, pass)`.
pub fn lobby_menu_create_account(c: &mut Cpu, this: u64, user: u64, pass: u64) -> Flow {
    drain_stack(c, this)?;
    call(c, callee::STRING_ASSIGN, &[ad(this, lm::USER), user])?;
    call(c, callee::STRING_ASSIGN, &[ad(this, lm::PASS), pass])?;
    let net = gp_word(c, GP_NET);
    wr(c, this, lm::STATE, 4);
    call(
        c,
        callee::STRING_ASSIGN,
        &[ad(net, net::ACCOUNT_USER), user],
    )?;
    call(
        c,
        callee::STRING_ASSIGN,
        &[ad(net, net::ACCOUNT_PASS), pass],
    )?;
    call(
        c,
        callee::STRING_ASSIGN,
        &[ad(net, net::ACCOUNT_PASS2), pass],
    )?;
    call(
        c,
        callee::STRING_ASSIGN,
        &[ad(net, net::ACCOUNT_HOST), STR_ACCOUNT_HOST],
    )?;
    let current = gp_word(c, GP_NET);
    wr(c, net, net::F29C, 0);
    wr(c, net, net::F298, 0);
    wr(c, net, net::F28C, 1);
    wr(c, net, net::PORT, 0x79e);
    wr(c, net, net::F294, 1);
    wr(c, net, net::F288, 1);
    call(
        c,
        callee::NET_CREATE_ACCOUNT,
        &[current, ad(net, net::ACCOUNT_USER)],
    )?;
    Ok(())
}

/// `LobbyMenu_Login(this, user, pass)`.
pub fn lobby_menu_login(c: &mut Cpu, this: u64, user: u64, pass: u64) -> Flow {
    drain_stack(c, this)?;
    call(c, callee::STRING_ASSIGN, &[ad(this, lm::USER), user])?;
    call(c, callee::STRING_ASSIGN, &[ad(this, lm::PASS), pass])?;
    let net = gp_word(c, GP_NET);
    let stored = rd(c, this, lm::USER);
    wr(c, this, lm::STATE, 5);
    call(
        c,
        callee::STRING_ASSIGN,
        &[ad(net, net::LOGIN_USER), stored],
    )?;
    let net = gp_word(c, GP_NET);
    let stored = rd(c, this, lm::PASS);
    call(
        c,
        callee::STRING_ASSIGN,
        &[ad(net, net::LOGIN_PASS), stored],
    )?;
    let net = gp_word(c, GP_NET);
    call(c, callee::NET_LOGIN, &[net])?;
    Ok(())
}

/// `LobbyMenu_CreatePersona(this, name)`.
pub fn lobby_menu_create_persona(c: &mut Cpu, this: u64, name: u64) -> Flow {
    drain_stack(c, this)?;
    let net = gp_word(c, GP_NET);
    wr(c, this, lm::STATE, 8);
    call(c, callee::NET_CREATE_PERSONA, &[net, name])?;
    Ok(())
}

/// `LobbyMenu_DeletePersona(this, persona)`.
pub fn lobby_menu_delete_persona(c: &mut Cpu, this: u64, persona: u64) -> Flow {
    drain_stack(c, this)?;
    let net = gp_word(c, GP_NET);
    wr(c, this, lm::STATE, 9);
    call(c, callee::NET_DELETE_PERSONA, &[net, persona])?;
    Ok(())
}

/// `LobbyMenu_SelectPersona(this, persona)`.
pub fn lobby_menu_select_persona(c: &mut Cpu, this: u64, persona: u64) -> Flow {
    drain_stack(c, this)?;
    let net = gp_word(c, GP_NET);
    wr(c, this, lm::STATE, 7);
    call(c, callee::NET_SELECT_PERSONA, &[net, persona])?;
    Ok(())
}

/// `LobbyMenu_EnterRoom(this, room)`.
pub fn lobby_menu_enter_room(c: &mut Cpu, this: u64, room: u64) -> Flow {
    drain_stack(c, this)?;
    let net = gp_word(c, GP_NET);
    wr(c, this, lm::STATE, 0xb);
    call(c, callee::NET_ENTER_ROOM, &[net, room, 0])?;
    Ok(())
}

/// `LobbyMenu_LeaveOccupants(this)`.
pub fn lobby_menu_leave_occupants(c: &mut Cpu, this: u64) -> Flow {
    drain_stack(c, this)?;
    wr(c, this, lm::STATE, 0xd);
    Ok(())
}

/// `LobbyMenu_ShowOccupantDetail(this)`.
pub fn lobby_menu_show_occupant_detail(c: &mut Cpu, this: u64) -> Flow {
    drain_stack(c, this)?;
    wr(c, this, lm::STATE, 0xe);
    push_page(c, this, lm::CHAT)
}

/// `LobbyMenu_SendChat(this, text)`.
pub fn lobby_menu_send_chat(c: &mut Cpu, this: u64, text: u64) -> Flow {
    drain_stack(c, this)?;
    push_page(c, this, lm::OCCUPANTS)?;
    let net = gp_word(c, GP_NET);
    wr(c, this, lm::STATE, 0xc);
    call(c, callee::NET_SEND_CHAT, &[net, text])?;
    Ok(())
}

/// `LobbyMenu_AcceptChallenge(this)`.
pub fn lobby_menu_accept_challenge(c: &mut Cpu, this: u64) -> Flow {
    drain_stack(c, this)?;
    let challenger = rd(c, this, lm::CHALLENGER);
    let net = gp_word(c, GP_NET);
    wr(c, this, lm::STATE, 0xd);
    call(c, callee::NET_ACCEPT_CHALLENGE, &[net, challenger, 0])?;
    Ok(())
}

/// `LobbyMenu_DeclineChallenge(this)`.
pub fn lobby_menu_decline_challenge(c: &mut Cpu, this: u64) -> Flow {
    drain_stack(c, this)?;
    push_page(c, this, lm::OCCUPANTS)?;
    let challenger = rd(c, this, lm::CHALLENGER);
    let net = gp_word(c, GP_NET);
    wr(c, this, lm::STATE, 0xc);
    call(c, callee::NET_DECLINE_CHALLENGE, &[net, challenger])?;
    Ok(())
}

/// `LobbyMenu_CancelChallenge(this)`.
pub fn lobby_menu_cancel_challenge(c: &mut Cpu, this: u64) -> Flow {
    drain_stack(c, this)?;
    push_page(c, this, lm::OCCUPANTS)?;
    let net = gp_word(c, GP_NET);
    wr(c, this, lm::STATE, 0xc);
    call(c, callee::NET_CANCEL_CHALLENGE, &[net, 1, 0])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// LobbyMenu_Render: the debug text.

/// PS2 float words of the original `.lit4`/immediates the renderer uses.
mod fbits {
    pub const ONE: u32 = 0x3f80_0000;
    pub const SCALE_TITLE: u32 = 0x3fc0_0000; // 1.5
    pub const SCALE_DETAIL: u32 = 0x3f4c_cccd; // 0.8
    pub const SCALE_TABLE: u32 = 0x3f33_3333; // 0.7
    pub const SCALE_END: u32 = 0x3f66_6666; // 0.9
    pub const C09: u32 = 0x3f66_6666; // 0.9
    pub const C02: u32 = 0x3e4c_cccd; // 0.2
    pub const C06: u32 = 0x3f19_999a; // 0.6
    pub const X_CENTER: u32 = 0x43a0_0000; // 320.0
    pub const X_LABEL: u32 = 0x42dc_0000; // 110.0
    pub const X_VALUE: u32 = 0x4404_8000; // 530.0
    pub const Y_100: u32 = 0x42c8_0000;
    pub const Y_150: u32 = 0x4316_0000;
    pub const Y_200: u32 = 0x4348_0000;
    pub const Y_STATUS: u32 = 0x43d2_0000; // 420.0
    pub const ROW_STEP: u32 = 0x41a0_0000; // 20.0
}

/// `font.size = font.scale * factor` (`SetScale`): `mul.s` on the two scale words, the `+0x34`
/// product to `+0x3c` and the `+0x30` product to `+0x38`.
fn set_scale(c: &mut Cpu, font: u64, factor: u32) {
    let factor = FpuF32(factor);
    with_font(c, font as u32, |f| {
        let x = FpuF32::from_f32(f.base_scale[0]);
        let y = FpuF32::from_f32(f.base_scale[1]);
        f.scale = [(x * factor).to_f32(), (y * factor).to_f32()];
    });
}

/// `font.color = {r, g, b, a}` (`SetColor`): the four words at `+0x40`.
fn set_color(c: &mut Cpu, font: u64, color: [u32; 4]) {
    with_font(c, font as u32, |f| {
        color
            .iter()
            .zip(&mut f.color)
            .for_each(|(w, x)| *x = f32::from_bits(*w))
    });
}

/// A text call of the font object: `f12 = x`, `f13 = y`, `a0 = font` and the integer
/// arguments after it.
fn draw(c: &mut Cpu, target: u32, font: u64, x: u32, y: u32, args: &[u64]) -> Result<u64, Unwound> {
    c.f[12] = x;
    c.f[13] = y;
    let mut full = [0u64; 8];
    full[0] = font;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

/// What `Render` draws for a state.
enum Screen {
    /// One title line at (320, y).
    Title {
        text: u64,
        y: u32,
    },
    /// A title line at (320, 100) and the message text of the current error at (320, 150).
    Error {
        text: u64,
    },
    /// The game-setup table of state 16.
    Setup,
    Nothing,
}

fn render_screen(state: u64) -> Screen {
    let title = |text: u64, y: u32| Screen::Title { text, y };
    match state {
        0 | 1 => title(0x0045_d258, fbits::Y_200),
        2 => title(0x0045_d270, fbits::Y_200),
        4 => title(0x0045_d288, fbits::Y_200),
        5 => title(0x0045_d2a0, fbits::Y_200),
        7 => title(0x0045_d2e8, fbits::Y_200),
        8 => title(0x0045_d2b8, fbits::Y_200),
        9 => title(0x0045_d2d0, fbits::Y_200),
        11 => title(0x0045_d300, fbits::Y_200),
        13 => title(0x0045_d310, fbits::Y_100),
        17 => title(0x0045_d328, fbits::Y_100),
        18 => Screen::Error { text: 0x0045_d340 },
        19 => Screen::Error { text: 0x0045_d358 },
        20 => Screen::Error { text: 0x0045_d378 },
        21 => Screen::Error { text: 0x0045_d3a0 },
        22 => Screen::Error { text: 0x0045_d390 },
        23 => Screen::Error { text: 0x0045_d3c0 },
        24 => Screen::Error { text: 0x0045_d3d8 },
        16 => Screen::Setup,
        _ => Screen::Nothing,
    }
}

/// The title colour (1.0, 0.9, 0.2, 0.2) and the detail colours.
const COLOR_TITLE: [u32; 4] = [fbits::ONE, fbits::C09, fbits::C02, fbits::C02];
const COLOR_DETAIL: [u32; 4] = [fbits::ONE, fbits::C09, fbits::C09, fbits::C09];
const COLOR_TABLE: [u32; 4] = [fbits::ONE, fbits::C09, fbits::C09, fbits::C06];
const COLOR_STATUS: [u32; 4] = [fbits::ONE, fbits::C09, fbits::C09, fbits::C02];

/// The IP bytes the status lines print: `(ip >> 24, (ip >> 16) & 0xff, (ip >> 8) & 0xff,
/// ip & 0xff)` where the two middle ones are the byte loads of the old body.
fn ip_args(c: &mut Cpu, base: u32, ip: u64) -> [u64; 4] {
    let second = c.lbu(base.wrapping_add(2));
    let first = c.lbu(base.wrapping_add(1));
    [sx((ip as u32) >> 24), second, first, ip & 0xff]
}

/// [`ip_args`] for an address word held as a value (the bytes the old body re-read from the
/// stack word it had stored: `base + 2` and `base + 1`).
fn ip_args_value(ip: u64) -> [u64; 4] {
    let word = ip as u32;
    [
        sx(word >> 24),
        ((word >> 16) & 0xff) as u64,
        ((word >> 8) & 0xff) as u64,
        ip & 0xff,
    ]
}

/// `LobbyMenu_Render(this)`: the debug text of the current state, then the menu stack and the
/// comm status line.
pub fn lobby_menu_render(c: &mut Cpu, this: u64) -> Flow {
    let app = gp_word(c, GP_APP);
    let state = rd(c, this, lm::STATE);
    let screen = rd(c, app, 0x80);
    let font = rd(c, screen, 0x18);
    let page = if state < 0x19 {
        render_screen(state)
    } else {
        Screen::Nothing
    };
    match page {
        Screen::Title { text, y } => {
            set_scale(c, font, fbits::SCALE_TITLE);
            set_color(c, font, COLOR_TITLE);
            draw(c, callee::FONT_DRAW_TEXT, font, fbits::X_CENTER, y, &[text])?;
        }
        Screen::Error { text } => {
            set_scale(c, font, fbits::SCALE_TITLE);
            set_color(c, font, COLOR_TITLE);
            draw(
                c,
                callee::FONT_DRAW_TEXT,
                font,
                fbits::X_CENTER,
                fbits::Y_100,
                &[text],
            )?;
            set_scale(c, font, fbits::SCALE_DETAIL);
            set_color(c, font, COLOR_DETAIL);
            let net = gp_word(c, GP_NET);
            let tag = rd(c, this, lm::ERROR);
            // The message text is a `cBXString` the callee builds in the hidden result slot: a
            // cell lent to the typed `LobbyMan_GetErrorString`, then to the font call and
            // destroyed (the text itself is guest heap for the font's ABI).
            lend(c, 0x10, |c, slot| -> Flow {
                crate::feasyncfile_8::lobby_man_get_error_string(c, sx(slot), net, tag)?;
                let message = c.lw(slot);
                draw(
                    c,
                    callee::FONT_DRAW_TEXT,
                    font,
                    fbits::X_CENTER,
                    fbits::Y_150,
                    &[message],
                )?;
                call(c, callee::STRING_DTOR, &[sx(slot), 2])?;
                Ok(())
            })?;
        }
        Screen::Setup => render_setup(c, font)?,
        Screen::Nothing => {}
    }
    set_scale(c, font, fbits::SCALE_END);
    let top = stack_top(c, this);
    if top != 0 {
        call(c, callee::MENU_SYS_RENDER, &[ad(this, lm::STACK)])?;
    }
    let comm = gp_word(c, GP_COMM);
    if rd(c, comm, 0x20) ^ 5 == 0 {
        // The `ip` out-parameter of the old frame is an owned value (see `UpdateState`).
        let ip = crate::fepopups_8::local_address_value(c)?;
        set_scale(c, font, fbits::SCALE_DETAIL);
        set_color(c, font, COLOR_STATUS);
        let middle = ip_args_value(ip);
        draw(
            c,
            callee::FONT_DRAW_PRINTF_STATUS,
            font,
            fbits::X_CENTER,
            fbits::Y_STATUS,
            &[STR_IP_FORMAT, middle[0], middle[1], middle[2], middle[3]],
        )?;
    }
    Ok(())
}

/// The state-16 table: the title, then six label/value rows from y = 200 in steps of 20.
fn render_setup(c: &mut Cpu, font: u64) -> Flow {
    set_scale(c, font, fbits::SCALE_TITLE);
    set_color(c, font, COLOR_TITLE);
    draw(
        c,
        callee::FONT_DRAW_TEXT,
        font,
        fbits::X_CENTER,
        fbits::Y_100,
        &[0x0045_d3f8],
    )?;
    set_scale(c, font, fbits::SCALE_TABLE);
    set_color(c, font, COLOR_TABLE);
    let mut y = FpuF32(fbits::Y_200);
    let step = FpuF32(fbits::ROW_STEP);
    // Row 0: game id.
    draw(
        c,
        callee::FONT_DRAW_LABEL,
        font,
        fbits::X_LABEL,
        y.0,
        &[0x004a_1328],
    )?;
    let net = gp_word(c, GP_NET);
    let value = rd(c, net, net::GAME);
    draw(
        c,
        callee::FONT_DRAW_POINTER,
        font,
        fbits::X_VALUE,
        y.0,
        &[value],
    )?;
    // Row 1: seed.
    y = y + step;
    draw(
        c,
        callee::FONT_DRAW_LABEL,
        font,
        fbits::X_LABEL,
        y.0,
        &[0x0045_d408],
    )?;
    let net = gp_word(c, GP_NET);
    let value = rd(c, net, net::SEED);
    draw(
        c,
        callee::FONT_DRAW_POINTER,
        font,
        fbits::X_VALUE,
        y.0,
        &[value],
    )?;
    // Row 2: host or client.
    y = y + step;
    draw(
        c,
        callee::FONT_DRAW_LABEL,
        font,
        fbits::X_LABEL,
        y.0,
        &[0x0045_d418],
    )?;
    let net = gp_word(c, GP_NET);
    let host = rd(c, net, net::HOST);
    let text = if host == 0 { 0x004a_1330 } else { 0x004a_12f8 };
    draw(
        c,
        callee::FONT_DRAW_POINTER,
        font,
        fbits::X_VALUE,
        y.0,
        &[text],
    )?;
    // Row 3: host address.
    y = y + step;
    draw(
        c,
        callee::FONT_DRAW_LABEL,
        font,
        fbits::X_LABEL,
        y.0,
        &[0x0045_d428],
    )?;
    let net = gp_word(c, GP_NET);
    let ip = rd(c, net, net::HOST_IP);
    let bytes = ip_args(c, at(net, net::HOST_IP), ip);
    draw(
        c,
        callee::FONT_DRAW_PRINTF,
        font,
        fbits::X_VALUE,
        y.0,
        &[STR_IP_FORMAT, bytes[0], bytes[1], bytes[2], bytes[3]],
    )?;
    // Row 4: own address.
    y = y + step;
    draw(
        c,
        callee::FONT_DRAW_LABEL,
        font,
        fbits::X_LABEL,
        y.0,
        &[0x0045_d438],
    )?;
    let net = gp_word(c, GP_NET);
    let ip = rd(c, net, net::MY_IP);
    let bytes = ip_args(c, at(net, net::MY_IP), ip);
    draw(
        c,
        callee::FONT_DRAW_PRINTF,
        font,
        fbits::X_VALUE,
        y.0,
        &[STR_IP_FORMAT, bytes[0], bytes[1], bytes[2], bytes[3]],
    )?;
    // Row 5: seed value.
    y = y + step;
    draw(
        c,
        callee::FONT_DRAW_LABEL,
        font,
        fbits::X_LABEL,
        y.0,
        &[0x004a_1338],
    )?;
    let net = gp_word(c, GP_NET);
    let value = rd(c, net, net::SEED_VALUE);
    draw(
        c,
        callee::FONT_DRAW_PRINTF,
        font,
        fbits::X_VALUE,
        y.0,
        &[0x004a_12c0, value],
    )?;
    Ok(())
}

/// `LobbyMenu_DebugPrintfStub(a0, ...)`: a no-op debug printf that answers its first argument
/// (its register spills land in its own dead frame).
pub fn lobby_menu_debug_printf_stub(first: u64) -> u64 {
    first
}

pub fn lobby_menu_debug_printf_stub_a(c: &mut Cpu) {
    let first = abi::arg64(c, 0);
    c.g[V0][0] = lobby_menu_debug_printf_stub(first);
    abi::ret(c);
}

// ---------------------------------------------------------------------------------------------
// The page action hooks: each page object stores the owning `LobbyMenu` at `+0x130` (the
// challenge page also the decline owner at `+0x134`) and forwards its menu item's action to it.
// They answer 0.

/// `LobbyMenu_OnAbortPageAction(page, item)`: cancel the challenge.
pub fn lobby_menu_on_abort_page_action(c: &mut Cpu, page: u64) -> Result<u64, Unwound> {
    let owner = rd(c, page, page::OWNER);
    call(c, callee::LOBBY_CANCEL_CHALLENGE, &[owner])?;
    Ok(0)
}

/// `LobbyMenu_OnChallengePageAction(page, item)`: item 0 accepts, item 1 declines.
pub fn lobby_menu_on_challenge_page_action(
    c: &mut Cpu,
    page: u64,
    item: u64,
) -> Result<u64, Unwound> {
    let action = rd(c, item, 8);
    if action == 0 {
        let owner = rd(c, page, page::OWNER);
        call(c, callee::LOBBY_ACCEPT_CHALLENGE, &[owner])?;
    } else if action == 1 {
        let owner = rd(c, page, page::OWNER2);
        call(c, callee::LOBBY_DECLINE_CHALLENGE, &[owner])?;
    }
    Ok(0)
}

/// `LobbyMenu_OnChatPageAction(page, item)`: send the item's text.
pub fn lobby_menu_on_chat_page_action(c: &mut Cpu, page: u64, item: u64) -> Result<u64, Unwound> {
    let owner = rd(c, page, page::OWNER);
    let text = rd(c, item, 0x14);
    call(c, callee::LOBBY_SEND_CHAT, &[owner, text])?;
    Ok(0)
}

/// `LobbyMenu_OnOccupantsPageAction(page, item)`: item -2 shows the occupant detail, -1 does
/// nothing, anything else leaves the occupants page (the item word is passed on in `a1`).
pub fn lobby_menu_on_occupants_page_action(
    c: &mut Cpu,
    page: u64,
    item: u64,
) -> Result<u64, Unwound> {
    let action = rd(c, item, 8);
    if action == (-2i64) as u64 {
        let owner = rd(c, page, page::OWNER2);
        call(c, callee::LOBBY_SHOW_OCCUPANT_DETAIL, &[owner])?;
    } else if action != u64::MAX {
        let owner = rd(c, page, page::OWNER);
        call(c, callee::LOBBY_LEAVE_OCCUPANTS, &[owner, action])?;
    }
    Ok(0)
}

/// `LobbyMenu_OnSelectRoomPageAction(page, item)`: enter the room unless the item is negative.
pub fn lobby_menu_on_select_room_page_action(
    c: &mut Cpu,
    page: u64,
    item: u64,
) -> Result<u64, Unwound> {
    let room = rd(c, item, 8);
    if !((room as i64) < 0) {
        let owner = rd(c, page, page::OWNER);
        call(c, callee::LOBBY_ENTER_ROOM, &[owner, room])?;
    }
    Ok(0)
}

/// `LobbyMenu_OnSelectPersonaPageAction(page, item)`: the owner is at `+0x4e0` here.
pub fn lobby_menu_on_select_persona_page_action(
    c: &mut Cpu,
    page: u64,
    item: u64,
) -> Result<u64, Unwound> {
    let owner = rd(c, page, 0x4e0);
    let persona = rd(c, item, 8);
    call(c, callee::LOBBY_SELECT_PERSONA, &[owner, persona])?;
    Ok(0)
}

/// `LobbyMenu_OnCreatePersonaPageAction(page, item)`: create the persona named by the string
/// at `page + 0x180`.
pub fn lobby_menu_on_create_persona_page_action(c: &mut Cpu, page: u64) -> Result<u64, Unwound> {
    let owner = rd(c, page, page::OWNER);
    call(c, callee::LOBBY_CREATE_PERSONA, &[owner, ad(page, 0x180)])?;
    Ok(0)
}

/// `LobbyMenu_OnDeletePersonaPageAction(page, item)`.
pub fn lobby_menu_on_delete_persona_page_action(
    c: &mut Cpu,
    page: u64,
    item: u64,
) -> Result<u64, Unwound> {
    let owner = rd(c, page, page::OWNER);
    let persona = rd(c, item, 8);
    call(c, callee::LOBBY_DELETE_PERSONA, &[owner, persona])?;
    Ok(0)
}

/// `LobbyMenu_OnCreateAccountPageAction(page, item)`: the user and password strings are at
/// `page + 0x180` and `page + 0x1ac`.
pub fn lobby_menu_on_create_account_page_action(c: &mut Cpu, page: u64) -> Result<u64, Unwound> {
    let owner = rd(c, page, page::OWNER);
    call(
        c,
        callee::LOBBY_CREATE_ACCOUNT,
        &[owner, ad(page, 0x180), ad(page, 0x1ac)],
    )?;
    Ok(0)
}

/// `LobbyMenu_OnLoginPageAction(page, item)`: same strings as the create-account page.
pub fn lobby_menu_on_login_page_action(c: &mut Cpu, page: u64) -> Result<u64, Unwound> {
    let owner = rd(c, page, page::OWNER);
    call(
        c,
        callee::LOBBY_LOGIN,
        &[owner, ad(page, 0x180), ad(page, 0x1ac)],
    )?;
    Ok(0)
}

// ---------------------------------------------------------------------------------------------
// Page initialisers.

/// `LobbyMenu_InitChallengePage(page, accept_owner, decline_owner)`: the challenge menu with its
/// title, "by", challenger, space, accept and decline items. Returns `page`.
pub fn lobby_menu_init_challenge_page(
    c: &mut Cpu,
    page: u64,
    accept: u64,
    decline: u64,
) -> Result<u64, Unwound> {
    let title = ad(page, 0x138);
    let by = ad(page, 0x154);
    let challenger = ad(page, 0x170);
    let space = ad(page, 0x18c);
    let accept_item = ad(page, 0x1a4);
    let decline_item = ad(page, 0x1c8);
    call(c, callee::MENU_CTOR, &[page])?;
    wr(c, page, page::VTABLE, VTABLE_CHALLENGE_PAGE);
    let owner = rd(c, accept, 0);
    wr(c, page, page::OWNER, owner);
    let owner = rd(c, decline, 0);
    wr(c, page, page::OWNER2, owner);
    call(c, callee::NULL_ITEM_INIT, &[title, STR_CHALLENGED])?;
    call(c, callee::NULL_ITEM_INIT, &[by, STR_BY])?;
    call(c, callee::NULL_ITEM_INIT, &[challenger, STR_EMPTY])?;
    call(c, callee::SPACE_ITEM_INIT, &[space, 0xe])?;
    call(
        c,
        callee::COMMAND_ITEM_INIT,
        &[accept_item, 0, STR_ACCEPT, 0],
    )?;
    call(
        c,
        callee::COMMAND_ITEM_INIT,
        &[decline_item, 1, STR_DECLINE, 0],
    )?;
    for item in [title, by, challenger, space, accept_item, decline_item] {
        call(c, callee::MENU_ADD_ITEM, &[page, item, u64::MAX])?;
    }
    Ok(page)
}

/// `LobbyMenu_InitAbortPage(page, owner)`: the abort menu with its one command item. Returns
/// `page`.
pub fn lobby_menu_init_abort_page(c: &mut Cpu, page: u64, owner: u64) -> Result<u64, Unwound> {
    call(c, callee::MENU_CTOR, &[page])?;
    let item = ad(page, 0x134);
    wr(c, page, page::VTABLE, VTABLE_ABORT_PAGE);
    let owner = rd(c, owner, 0);
    wr(c, page, page::OWNER, owner);
    call(c, callee::COMMAND_ITEM_INIT, &[item, 0, STR_ABORT, 0])?;
    call(c, callee::MENU_ADD_ITEM, &[page, item, u64::MAX])?;
    Ok(page)
}

// ---------------------------------------------------------------------------------------------
// Page fillers: items of 0x24 bytes (`data` at `+0x14`, `index` at `+8`).

const ITEM_INDEX: u32 = 8;
const ITEM_DATA: u32 = 0x14;

/// `ItemSetEnabled(item, enabled)`.
fn item_enable(c: &mut Cpu, item: u32, enabled: u64) -> Flow {
    call(c, callee::ITEM_SET_ENABLED, &[sx(item), enabled])?;
    Ok(())
}

/// Disable the items `first..limit` of the array at `base` (the compiled `do ... while`, entered
/// only when `first < limit`).
fn disable_items(c: &mut Cpu, base: u32, first: u64, limit: i64) -> Flow {
    let mut index = first;
    if (index as i64) < limit {
        let mut item = base.wrapping_add((index as u32).wrapping_mul(ITEM_SIZE));
        loop {
            item_enable(c, item, 0)?;
            index += 1;
            let more = (index as i64) < limit;
            item = item.wrapping_add(ITEM_SIZE);
            if !more {
                break;
            }
        }
    }
    Ok(())
}

/// `LobbyMenu_FillDeletePersonaPage(page, source)`: items 0.. take the source's persona ids from
/// the second one on (`count - 1` items); the rest, up to four, are disabled.
pub fn lobby_menu_fill_delete_persona_page(c: &mut Cpu, page: u64, source: u64) -> Flow {
    let mut index = 0u64;
    let count = rd(c, source, 0x6c);
    let last = sx((count as u32).wrapping_sub(1));
    if (last as i64) > 0 {
        loop {
            let offset = (index as u32).wrapping_mul(ITEM_SIZE);
            let item = at(page, 0x168).wrapping_add(offset);
            let next = index + 1;
            let id = c.lw(at(source, 0x70).wrapping_add((next as u32) << 2));
            c.sw(item.wrapping_add(ITEM_DATA), id);
            item_enable(c, item, 1)?;
            c.sw(item.wrapping_add(ITEM_INDEX), next);
            index = next;
            let count = rd(c, source, 0x6c);
            let last = sx((count as u32).wrapping_sub(1));
            if !((index as i64) < (last as i64)) {
                break;
            }
        }
    }
    disable_items(c, at(page, 0x168), index, 4)
}

/// `LobbyMenu_FillPersonaPages(page, source)`: one item per persona id (`source + 0x70..`), the
/// rest up to four disabled, then the delete page, the delete button (at least two personas) and
/// the create button (fewer than four).
pub fn lobby_menu_fill_persona_pages(c: &mut Cpu, page: u64, source: u64) -> Flow {
    let mut index = 0u64;
    let count = rd(c, source, 0x6c);
    if !((count as i64) <= 0) {
        let mut item = at(page, 0x518);
        let mut ids = at(source, 0x70);
        loop {
            let id = c.lw(ids);
            ids = ids.wrapping_add(4);
            c.sw(item.wrapping_add(ITEM_DATA), id);
            item_enable(c, item, 1)?;
            c.sw(item.wrapping_add(ITEM_INDEX), index);
            index += 1;
            let count = rd(c, source, 0x6c);
            let more = (index as i64) < (count as i64);
            item = item.wrapping_add(ITEM_SIZE);
            if !more {
                break;
            }
        }
    }
    disable_items(c, at(page, 0x518), index, 4)?;
    call(
        c,
        callee::PAGE_DELETE_PERSONA_FILL,
        &[ad(page, 0x2e8), source],
    )?;
    let count = rd(c, source, 0x6c);
    item_enable(c, at(page, 0x5c4), ((count as i64) >= 2) as u64)?;
    let count = rd(c, source, 0x6c);
    item_enable(c, at(page, 0x5a8), ((count as i64) < 4) as u64)?;
    Ok(())
}

/// One list filler: the names come from `count`/`name` callees on the source; an empty list gets
/// a single placeholder item (index -1); the rest, up to `limit`, are disabled.
fn fill_named_list(
    c: &mut Cpu,
    page: u64,
    source: u64,
    first_item: u32,
    limit: i64,
    count_callee: u32,
    name_callee: u32,
    placeholder: u64,
    names_take_flag: bool,
) -> Flow {
    let count = call(c, count_callee, &[source])?;
    let mut index = 0u64;
    if (count as i64) > 0 {
        let mut item = at(page, first_item);
        loop {
            let name = if names_take_flag {
                call(c, name_callee, &[source, index, 0])?
            } else {
                call(c, name_callee, &[source, index])?
            };
            c.sw(item.wrapping_add(ITEM_DATA), name);
            item_enable(c, item, 1)?;
            c.sw(item.wrapping_add(ITEM_INDEX), index);
            index += 1;
            let more = (index as i64) < (count as i64);
            item = item.wrapping_add(ITEM_SIZE);
            if !more {
                break;
            }
        }
    }
    if index == 0 {
        c.sw(at(page, first_item + ITEM_DATA), placeholder);
        index = 1;
        item_enable(c, at(page, first_item), 1)?;
        c.sw(at(page, first_item + ITEM_INDEX), u64::MAX);
    }
    disable_items(c, at(page, first_item), index, limit)
}

/// `LobbyMenu_FillRoomList(page, source)`: up to twelve rooms.
pub fn lobby_menu_fill_room_list(c: &mut Cpu, page: u64, source: u64) -> Flow {
    fill_named_list(
        c,
        page,
        source,
        0x168,
        12,
        callee::NET_ROOM_COUNT,
        callee::NET_ROOM_NAME,
        STR_NO_ROOMS,
        false,
    )
}

/// `LobbyMenu_FillOccupantList(page, source)`: up to twenty-four occupants.
pub fn lobby_menu_fill_occupant_list(c: &mut Cpu, page: u64, source: u64) -> Flow {
    fill_named_list(
        c,
        page,
        source,
        0x16c,
        24,
        callee::NET_OCCUPANT_COUNT,
        callee::NET_OCCUPANT_NAME,
        STR_NO_OCCUPANTS,
        true,
    )
}

// ---------------------------------------------------------------------------------------------
// Page destroyers: members destroyed back to front, then the menu base with the caller's flags.

/// `LobbyMenu_DestroyLoginPage(page, flags)`.
pub fn lobby_menu_destroy_login_page(c: &mut Cpu, page: u64, flags: u64) -> Flow {
    for field in [0x1e4, 0x1c0, 0x194, 0x168, 0x150, 0x134] {
        item_dtor(c, page, field)?;
    }
    base_dtor(c, page, flags)
}

/// `LobbyMenu_DestroyCreateAccountPage(page, flags)`: the same members as the login page.
pub fn lobby_menu_destroy_create_account_page(c: &mut Cpu, page: u64, flags: u64) -> Flow {
    for field in [0x1e4, 0x1c0, 0x194, 0x168, 0x150, 0x134] {
        item_dtor(c, page, field)?;
    }
    base_dtor(c, page, flags)
}

/// `LobbyMenu_DestroyLoginMethodPage(page, flags)`: the two nested account menus and the page.
pub fn lobby_menu_destroy_login_method_page(c: &mut Cpu, page: u64, flags: u64) -> Flow {
    item_dtor(c, page, 0x578)?;
    item_dtor(c, page, 0x55c)?;
    for field in [0x544, 0x528, 0x510, 0x4ec, 0x4c0, 0x494, 0x47c, 0x460] {
        item_dtor(c, page, field)?;
    }
    menu_dtor(c, page, 0x32c, 2)?;
    for field in [0x314, 0x2f0, 0x2c4, 0x298, 0x280, 0x264] {
        item_dtor(c, page, field)?;
    }
    menu_dtor(c, page, 0x130, 2)?;
    base_dtor(c, page, flags)
}

/// `LobbyMenu_DestroyDeletePersonaPage(page, flags)`: four persona items.
pub fn lobby_menu_destroy_delete_persona_page(c: &mut Cpu, page: u64, flags: u64) -> Flow {
    destroy_items(c, at(page, 0x168), at(page, 0x1f8))?;
    item_dtor(c, page, 0x150)?;
    item_dtor(c, page, 0x134)?;
    base_dtor(c, page, flags)
}

/// `LobbyMenu_DestroyCreatePersonaPage(page, flags)`.
pub fn lobby_menu_destroy_create_persona_page(c: &mut Cpu, page: u64, flags: u64) -> Flow {
    for field in [0x194, 0x168, 0x150, 0x134] {
        item_dtor(c, page, field)?;
    }
    base_dtor(c, page, flags)
}

/// `LobbyMenu_DestroySelectPersonaPage(page, flags)`: two persona item arrays, the nested
/// delete-persona menu and the remaining items.
pub fn lobby_menu_destroy_select_persona_page(c: &mut Cpu, page: u64, flags: u64) -> Flow {
    item_dtor(c, page, 0x5c4)?;
    item_dtor(c, page, 0x5a8)?;
    destroy_items(c, at(page, 0x518), at(page, 0x5a8))?;
    item_dtor(c, page, 0x500)?;
    item_dtor(c, page, 0x4e4)?;
    destroy_items(c, at(page, 0x450), at(page, 0x4e0))?;
    item_dtor(c, page, 0x2e8 + 0x150)?;
    item_dtor(c, page, 0x2e8 + 0x134)?;
    menu_dtor(c, page, 0x2e8, 2)?;
    for field in [0x2c4, 0x298, 0x280, 0x264] {
        item_dtor(c, page, field)?;
    }
    menu_dtor(c, page, 0x130, 2)?;
    // The old body spills `flags` with `sw` and reloads it with `lw`: the low word, sign-extended.
    base_dtor(c, page, sx(flags as u32))
}

/// `LobbyMenu_DestroySelectRoomPage(page, flags)`: twelve room items.
pub fn lobby_menu_destroy_select_room_page(c: &mut Cpu, page: u64, flags: u64) -> Flow {
    destroy_items(c, at(page, 0x168), at(page, 0x318))?;
    item_dtor(c, page, 0x150)?;
    item_dtor(c, page, 0x134)?;
    base_dtor(c, page, flags)
}

/// `LobbyMenu_DestroyRoomOccupantsPage(page, flags)`: twenty-four occupant items.
pub fn lobby_menu_destroy_room_occupants_page(c: &mut Cpu, page: u64, flags: u64) -> Flow {
    item_dtor(c, page, 0x4cc)?;
    destroy_items(c, at(page, 0x16c), at(page, 0x4cc))?;
    item_dtor(c, page, 0x154)?;
    item_dtor(c, page, 0x138)?;
    base_dtor(c, page, flags)
}

/// `LobbyMenu_DestroyChatPage(page, flags)`: fourteen message items.
pub fn lobby_menu_destroy_chat_page(c: &mut Cpu, page: u64, flags: u64) -> Flow {
    destroy_items(c, at(page, 0x194), at(page, 0x38c))?;
    item_dtor(c, page, 0x168)?;
    item_dtor(c, page, 0x150)?;
    item_dtor(c, page, 0x134)?;
    base_dtor(c, page, flags)
}

/// `LobbyMenu_DestroyChallengePage(page, flags)`.
pub fn lobby_menu_destroy_challenge_page(c: &mut Cpu, page: u64, flags: u64) -> Flow {
    for field in [0x1c8, 0x1a4, 0x18c, 0x170, 0x154, 0x138] {
        item_dtor(c, page, field)?;
    }
    base_dtor(c, page, flags)
}

/// `LobbyMenu_DestroyAbortPage(page, flags)`.
pub fn lobby_menu_destroy_abort_page(c: &mut Cpu, page: u64, flags: u64) -> Flow {
    item_dtor(c, page, 0x134)?;
    base_dtor(c, page, flags)
}

// ---------------------------------------------------------------------------------------------
// Adapters.
pub fn lobby_menu_init_message_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_init_message_page_a_entry)
}

fn lobby_menu_init_message_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(lobby_menu_init_message_page(c, this)?))
}

pub fn lobby_menu_lobby_event_hook_a(c: &mut Cpu) {
    adapt(c, lobby_menu_lobby_event_hook_a_entry)
}

fn lobby_menu_lobby_event_hook_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let event = a.d(1);
    lobby_menu_lobby_event_hook(c, event)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_ctor_a(c: &mut Cpu) {
    adapt(c, lobby_menu_ctor_a_entry)
}

fn lobby_menu_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(lobby_menu_ctor(c, this)?))
}

pub fn lobby_menu_dtor_a(c: &mut Cpu) {
    adapt(c, lobby_menu_dtor_a_entry)
}

fn lobby_menu_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    lobby_menu_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_update_a(c: &mut Cpu) {
    adapt(c, lobby_menu_update_a_entry)
}

fn lobby_menu_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    lobby_menu_update(c, this)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_on_lobby_event_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_lobby_event_a_entry)
}

fn lobby_menu_on_lobby_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    lobby_menu_on_lobby_event(c, this, event)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_show_error_a(c: &mut Cpu) {
    adapt(c, lobby_menu_show_error_a_entry)
}

fn lobby_menu_show_error_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let error = a.d(1);
    lobby_menu_show_error(c, this, error)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_update_state_a(c: &mut Cpu) {
    adapt(c, lobby_menu_update_state_a_entry)
}

fn lobby_menu_update_state_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    lobby_menu_update_state(c, this)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_start_net_race_a(c: &mut Cpu) {
    adapt(c, lobby_menu_start_net_race_a_entry)
}

fn lobby_menu_start_net_race_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    lobby_menu_start_net_race(c, this)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_create_account_a(c: &mut Cpu) {
    adapt(c, lobby_menu_create_account_a_entry)
}

fn lobby_menu_create_account_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let user = a.d(1);
    let pass = a.d(2);
    lobby_menu_create_account(c, this, user, pass)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_login_a(c: &mut Cpu) {
    adapt(c, lobby_menu_login_a_entry)
}

fn lobby_menu_login_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let user = a.d(1);
    let pass = a.d(2);
    lobby_menu_login(c, this, user, pass)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_create_persona_a(c: &mut Cpu) {
    adapt(c, lobby_menu_create_persona_a_entry)
}

fn lobby_menu_create_persona_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    lobby_menu_create_persona(c, this, name)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_delete_persona_a(c: &mut Cpu) {
    adapt(c, lobby_menu_delete_persona_a_entry)
}

fn lobby_menu_delete_persona_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let persona = a.d(1);
    lobby_menu_delete_persona(c, this, persona)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_select_persona_a(c: &mut Cpu) {
    adapt(c, lobby_menu_select_persona_a_entry)
}

fn lobby_menu_select_persona_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let persona = a.d(1);
    lobby_menu_select_persona(c, this, persona)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_enter_room_a(c: &mut Cpu) {
    adapt(c, lobby_menu_enter_room_a_entry)
}

fn lobby_menu_enter_room_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let room = a.d(1);
    lobby_menu_enter_room(c, this, room)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_leave_occupants_a(c: &mut Cpu) {
    adapt(c, lobby_menu_leave_occupants_a_entry)
}

fn lobby_menu_leave_occupants_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    lobby_menu_leave_occupants(c, this)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_show_occupant_detail_a(c: &mut Cpu) {
    adapt(c, lobby_menu_show_occupant_detail_a_entry)
}

fn lobby_menu_show_occupant_detail_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    lobby_menu_show_occupant_detail(c, this)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_send_chat_a(c: &mut Cpu) {
    adapt(c, lobby_menu_send_chat_a_entry)
}

fn lobby_menu_send_chat_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    lobby_menu_send_chat(c, this, text)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_accept_challenge_a(c: &mut Cpu) {
    adapt(c, lobby_menu_accept_challenge_a_entry)
}

fn lobby_menu_accept_challenge_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    lobby_menu_accept_challenge(c, this)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_decline_challenge_a(c: &mut Cpu) {
    adapt(c, lobby_menu_decline_challenge_a_entry)
}

fn lobby_menu_decline_challenge_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    lobby_menu_decline_challenge(c, this)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_cancel_challenge_a(c: &mut Cpu) {
    adapt(c, lobby_menu_cancel_challenge_a_entry)
}

fn lobby_menu_cancel_challenge_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    lobby_menu_cancel_challenge(c, this)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_render_a(c: &mut Cpu) {
    adapt(c, lobby_menu_render_a_entry)
}

fn lobby_menu_render_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    lobby_menu_render(c, this)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_init_challenge_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_init_challenge_page_a_entry)
}

fn lobby_menu_init_challenge_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let accept = a.d(1);
    let decline = a.d(2);
    Ok(Out::raw(lobby_menu_init_challenge_page(
        c, page, accept, decline,
    )?))
}

pub fn lobby_menu_init_abort_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_init_abort_page_a_entry)
}

fn lobby_menu_init_abort_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let owner = a.d(1);
    Ok(Out::raw(lobby_menu_init_abort_page(c, page, owner)?))
}

pub fn lobby_menu_fill_delete_persona_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_fill_delete_persona_page_a_entry)
}

fn lobby_menu_fill_delete_persona_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let source = a.d(1);
    lobby_menu_fill_delete_persona_page(c, page, source)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_fill_persona_pages_a(c: &mut Cpu) {
    adapt(c, lobby_menu_fill_persona_pages_a_entry)
}

fn lobby_menu_fill_persona_pages_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let source = a.d(1);
    lobby_menu_fill_persona_pages(c, page, source)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_fill_room_list_a(c: &mut Cpu) {
    adapt(c, lobby_menu_fill_room_list_a_entry)
}

fn lobby_menu_fill_room_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let source = a.d(1);
    lobby_menu_fill_room_list(c, page, source)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_fill_occupant_list_a(c: &mut Cpu) {
    adapt(c, lobby_menu_fill_occupant_list_a_entry)
}

fn lobby_menu_fill_occupant_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let source = a.d(1);
    lobby_menu_fill_occupant_list(c, page, source)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_on_abort_page_action_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_abort_page_action_a_entry)
}

fn lobby_menu_on_abort_page_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    Ok(Out::raw(lobby_menu_on_abort_page_action(c, page)?))
}

pub fn lobby_menu_on_challenge_page_action_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_challenge_page_action_a_entry)
}

fn lobby_menu_on_challenge_page_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(lobby_menu_on_challenge_page_action(
        c, page, item,
    )?))
}

pub fn lobby_menu_on_chat_page_action_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_chat_page_action_a_entry)
}

fn lobby_menu_on_chat_page_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(lobby_menu_on_chat_page_action(c, page, item)?))
}

pub fn lobby_menu_on_occupants_page_action_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_occupants_page_action_a_entry)
}

fn lobby_menu_on_occupants_page_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(lobby_menu_on_occupants_page_action(
        c, page, item,
    )?))
}

pub fn lobby_menu_on_select_room_page_action_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_select_room_page_action_a_entry)
}

fn lobby_menu_on_select_room_page_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(lobby_menu_on_select_room_page_action(
        c, page, item,
    )?))
}

pub fn lobby_menu_on_select_persona_page_action_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_select_persona_page_action_a_entry)
}

fn lobby_menu_on_select_persona_page_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(lobby_menu_on_select_persona_page_action(
        c, page, item,
    )?))
}

pub fn lobby_menu_on_create_persona_page_action_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_create_persona_page_action_a_entry)
}

fn lobby_menu_on_create_persona_page_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    Ok(Out::raw(lobby_menu_on_create_persona_page_action(c, page)?))
}

pub fn lobby_menu_on_delete_persona_page_action_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_delete_persona_page_action_a_entry)
}

fn lobby_menu_on_delete_persona_page_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(lobby_menu_on_delete_persona_page_action(
        c, page, item,
    )?))
}

pub fn lobby_menu_on_create_account_page_action_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_create_account_page_action_a_entry)
}

fn lobby_menu_on_create_account_page_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    Ok(Out::raw(lobby_menu_on_create_account_page_action(c, page)?))
}

pub fn lobby_menu_on_login_page_action_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_login_page_action_a_entry)
}

fn lobby_menu_on_login_page_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    Ok(Out::raw(lobby_menu_on_login_page_action(c, page)?))
}

pub fn lobby_menu_destroy_login_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_destroy_login_page_a_entry)
}

fn lobby_menu_destroy_login_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let flags = a.d(1);
    lobby_menu_destroy_login_page(c, page, flags)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_destroy_create_account_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_destroy_create_account_page_a_entry)
}

fn lobby_menu_destroy_create_account_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let flags = a.d(1);
    lobby_menu_destroy_create_account_page(c, page, flags)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_destroy_login_method_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_destroy_login_method_page_a_entry)
}

fn lobby_menu_destroy_login_method_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let flags = a.d(1);
    lobby_menu_destroy_login_method_page(c, page, flags)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_destroy_delete_persona_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_destroy_delete_persona_page_a_entry)
}

fn lobby_menu_destroy_delete_persona_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let flags = a.d(1);
    lobby_menu_destroy_delete_persona_page(c, page, flags)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_destroy_create_persona_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_destroy_create_persona_page_a_entry)
}

fn lobby_menu_destroy_create_persona_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let flags = a.d(1);
    lobby_menu_destroy_create_persona_page(c, page, flags)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_destroy_select_persona_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_destroy_select_persona_page_a_entry)
}

fn lobby_menu_destroy_select_persona_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let flags = a.d(1);
    lobby_menu_destroy_select_persona_page(c, page, flags)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_destroy_select_room_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_destroy_select_room_page_a_entry)
}

fn lobby_menu_destroy_select_room_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let flags = a.d(1);
    lobby_menu_destroy_select_room_page(c, page, flags)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_destroy_room_occupants_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_destroy_room_occupants_page_a_entry)
}

fn lobby_menu_destroy_room_occupants_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let flags = a.d(1);
    lobby_menu_destroy_room_occupants_page(c, page, flags)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_destroy_chat_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_destroy_chat_page_a_entry)
}

fn lobby_menu_destroy_chat_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let flags = a.d(1);
    lobby_menu_destroy_chat_page(c, page, flags)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_destroy_challenge_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_destroy_challenge_page_a_entry)
}

fn lobby_menu_destroy_challenge_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let flags = a.d(1);
    lobby_menu_destroy_challenge_page(c, page, flags)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_destroy_abort_page_a(c: &mut Cpu) {
    adapt(c, lobby_menu_destroy_abort_page_a_entry)
}

fn lobby_menu_destroy_abort_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let page = a.d(0);
    let flags = a.d(1);
    lobby_menu_destroy_abort_page(c, page, flags)?;
    Ok(Out::VOID)
}

/// The replacements of this unit are not installed yet: the orchestrator installs after the
/// combined qualification (`CANDIDATES`).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_d200,
        lobby_menu_init_message_page_a,
        "LobbyMenu_InitMessagePage",
    ),
    (
        0x0017_d260,
        lobby_menu_lobby_event_hook_a,
        "LobbyMenu_LobbyEventHook",
    ),
    (0x0017_d298, lobby_menu_ctor_a, "LobbyMenu_ctor"),
    (0x0017_d3b0, lobby_menu_dtor_a, "LobbyMenu_dtor"),
    (0x0017_d688, lobby_menu_update_a, "LobbyMenu_Update"),
    (
        0x0017_d6f0,
        lobby_menu_on_lobby_event_a,
        "LobbyMenu_OnLobbyEvent",
    ),
    (0x0017_da30, lobby_menu_show_error_a, "LobbyMenu_ShowError"),
    (
        0x0017_e030,
        lobby_menu_create_account_a,
        "LobbyMenu_CreateAccount",
    ),
    (0x0017_e118, lobby_menu_login_a, "LobbyMenu_Login"),
    (
        0x0017_e1c0,
        lobby_menu_create_persona_a,
        "LobbyMenu_CreatePersona",
    ),
    (
        0x0017_e228,
        lobby_menu_delete_persona_a,
        "LobbyMenu_DeletePersona",
    ),
    (
        0x0017_e290,
        lobby_menu_select_persona_a,
        "LobbyMenu_SelectPersona",
    ),
    (0x0017_e2f8, lobby_menu_enter_room_a, "LobbyMenu_EnterRoom"),
    (
        0x0017_e368,
        lobby_menu_leave_occupants_a,
        "LobbyMenu_LeaveOccupants",
    ),
    (
        0x0017_e3b8,
        lobby_menu_show_occupant_detail_a,
        "LobbyMenu_ShowOccupantDetail",
    ),
    (0x0017_e418, lobby_menu_send_chat_a, "LobbyMenu_SendChat"),
    (
        0x0017_e490,
        lobby_menu_accept_challenge_a,
        "LobbyMenu_AcceptChallenge",
    ),
    (
        0x0017_e4f0,
        lobby_menu_decline_challenge_a,
        "LobbyMenu_DeclineChallenge",
    ),
    (
        0x0017_e558,
        lobby_menu_cancel_challenge_a,
        "LobbyMenu_CancelChallenge",
    ),
    (
        0x001d_a540,
        lobby_menu_debug_printf_stub_a,
        "LobbyMenu_DebugPrintfStub",
    ),
    (
        0x001d_b148,
        lobby_menu_init_challenge_page_a,
        "LobbyMenu_InitChallengePage",
    ),
    (
        0x001d_b2b0,
        lobby_menu_init_abort_page_a,
        "LobbyMenu_InitAbortPage",
    ),
    (
        0x001d_b330,
        lobby_menu_fill_delete_persona_page_a,
        "LobbyMenu_FillDeletePersonaPage",
    ),
    (
        0x001d_b418,
        lobby_menu_fill_persona_pages_a,
        "LobbyMenu_FillPersonaPages",
    ),
    (
        0x001d_b528,
        lobby_menu_fill_room_list_a,
        "LobbyMenu_FillRoomList",
    ),
    (
        0x001d_b620,
        lobby_menu_fill_occupant_list_a,
        "LobbyMenu_FillOccupantList",
    ),
    (
        0x001d_bab8,
        lobby_menu_on_abort_page_action_a,
        "LobbyMenu_OnAbortPageAction",
    ),
    (
        0x001d_bad8,
        lobby_menu_on_challenge_page_action_a,
        "LobbyMenu_OnChallengePageAction",
    ),
    (
        0x001d_bb20,
        lobby_menu_on_chat_page_action_a,
        "LobbyMenu_OnChatPageAction",
    ),
    (
        0x001d_bb48,
        lobby_menu_on_occupants_page_action_a,
        "LobbyMenu_OnOccupantsPageAction",
    ),
    (
        0x001d_bb90,
        lobby_menu_on_select_room_page_action_a,
        "LobbyMenu_OnSelectRoomPageAction",
    ),
    (
        0x001d_bbc0,
        lobby_menu_on_select_persona_page_action_a,
        "LobbyMenu_OnSelectPersonaPageAction",
    ),
    (
        0x001d_bbe8,
        lobby_menu_on_create_persona_page_action_a,
        "LobbyMenu_OnCreatePersonaPageAction",
    ),
    (
        0x001d_bc10,
        lobby_menu_on_delete_persona_page_action_a,
        "LobbyMenu_OnDeletePersonaPageAction",
    ),
    (
        0x001d_bc38,
        lobby_menu_on_create_account_page_action_a,
        "LobbyMenu_OnCreateAccountPageAction",
    ),
    (
        0x001d_bc68,
        lobby_menu_on_login_page_action_a,
        "LobbyMenu_OnLoginPageAction",
    ),
    (
        0x001d_cda0,
        lobby_menu_destroy_login_page_a,
        "LobbyMenu_DestroyLoginPage",
    ),
    (
        0x001d_ce20,
        lobby_menu_destroy_create_account_page_a,
        "LobbyMenu_DestroyCreateAccountPage",
    ),
    (
        0x001d_cea0,
        lobby_menu_destroy_login_method_page_a,
        "LobbyMenu_DestroyLoginMethodPage",
    ),
    (
        0x001d_cfc8,
        lobby_menu_destroy_delete_persona_page_a,
        "LobbyMenu_DestroyDeletePersonaPage",
    ),
    (
        0x001d_d060,
        lobby_menu_destroy_create_persona_page_a,
        "LobbyMenu_DestroyCreatePersonaPage",
    ),
    (
        0x001d_d0c8,
        lobby_menu_destroy_select_persona_page_a,
        "LobbyMenu_DestroySelectPersonaPage",
    ),
    (
        0x001d_d258,
        lobby_menu_destroy_select_room_page_a,
        "LobbyMenu_DestroySelectRoomPage",
    ),
    (
        0x001d_d2f0,
        lobby_menu_destroy_room_occupants_page_a,
        "LobbyMenu_DestroyRoomOccupantsPage",
    ),
    (
        0x001d_d398,
        lobby_menu_destroy_chat_page_a,
        "LobbyMenu_DestroyChatPage",
    ),
    (
        0x001d_d440,
        lobby_menu_destroy_challenge_page_a,
        "LobbyMenu_DestroyChallengePage",
    ),
    (
        0x001d_d4c0,
        lobby_menu_destroy_abort_page_a,
        "LobbyMenu_DestroyAbortPage",
    ),
    (
        0x0017de70,
        lobby_menu_start_net_race_a,
        "LobbyMenu_StartNetRace",
    ),
    (
        0x0017_db18,
        lobby_menu_update_state_a,
        "LobbyMenu_UpdateState",
    ),
    (0x0017_e5c8, lobby_menu_render_a, "LobbyMenu_Render"),
];

#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_d200,
        lobby_menu_init_message_page_a,
        "LobbyMenu_InitMessagePage",
    ),
    (
        0x0017_d260,
        lobby_menu_lobby_event_hook_a,
        "LobbyMenu_LobbyEventHook",
    ),
    (0x0017_d298, lobby_menu_ctor_a, "LobbyMenu_ctor"),
    (0x0017_d3b0, lobby_menu_dtor_a, "LobbyMenu_dtor"),
    (0x0017_d688, lobby_menu_update_a, "LobbyMenu_Update"),
    (
        0x0017_d6f0,
        lobby_menu_on_lobby_event_a,
        "LobbyMenu_OnLobbyEvent",
    ),
    (0x0017_da30, lobby_menu_show_error_a, "LobbyMenu_ShowError"),
    (
        0x0017_db18,
        lobby_menu_update_state_a,
        "LobbyMenu_UpdateState",
    ),
    (
        0x0017_de70,
        lobby_menu_start_net_race_a,
        "LobbyMenu_StartNetRace",
    ),
    (
        0x0017_e030,
        lobby_menu_create_account_a,
        "LobbyMenu_CreateAccount",
    ),
    (0x0017_e118, lobby_menu_login_a, "LobbyMenu_Login"),
    (
        0x0017_e1c0,
        lobby_menu_create_persona_a,
        "LobbyMenu_CreatePersona",
    ),
    (
        0x0017_e228,
        lobby_menu_delete_persona_a,
        "LobbyMenu_DeletePersona",
    ),
    (
        0x0017_e290,
        lobby_menu_select_persona_a,
        "LobbyMenu_SelectPersona",
    ),
    (0x0017_e2f8, lobby_menu_enter_room_a, "LobbyMenu_EnterRoom"),
    (
        0x0017_e368,
        lobby_menu_leave_occupants_a,
        "LobbyMenu_LeaveOccupants",
    ),
    (
        0x0017_e3b8,
        lobby_menu_show_occupant_detail_a,
        "LobbyMenu_ShowOccupantDetail",
    ),
    (0x0017_e418, lobby_menu_send_chat_a, "LobbyMenu_SendChat"),
    (
        0x0017_e490,
        lobby_menu_accept_challenge_a,
        "LobbyMenu_AcceptChallenge",
    ),
    (
        0x0017_e4f0,
        lobby_menu_decline_challenge_a,
        "LobbyMenu_DeclineChallenge",
    ),
    (
        0x0017_e558,
        lobby_menu_cancel_challenge_a,
        "LobbyMenu_CancelChallenge",
    ),
    (0x0017_e5c8, lobby_menu_render_a, "LobbyMenu_Render"),
    (
        0x001d_a540,
        lobby_menu_debug_printf_stub_a,
        "LobbyMenu_DebugPrintfStub",
    ),
    (
        0x001d_b148,
        lobby_menu_init_challenge_page_a,
        "LobbyMenu_InitChallengePage",
    ),
    (
        0x001d_b2b0,
        lobby_menu_init_abort_page_a,
        "LobbyMenu_InitAbortPage",
    ),
    (
        0x001d_b330,
        lobby_menu_fill_delete_persona_page_a,
        "LobbyMenu_FillDeletePersonaPage",
    ),
    (
        0x001d_b418,
        lobby_menu_fill_persona_pages_a,
        "LobbyMenu_FillPersonaPages",
    ),
    (
        0x001d_b528,
        lobby_menu_fill_room_list_a,
        "LobbyMenu_FillRoomList",
    ),
    (
        0x001d_b620,
        lobby_menu_fill_occupant_list_a,
        "LobbyMenu_FillOccupantList",
    ),
    (
        0x001d_bab8,
        lobby_menu_on_abort_page_action_a,
        "LobbyMenu_OnAbortPageAction",
    ),
    (
        0x001d_bad8,
        lobby_menu_on_challenge_page_action_a,
        "LobbyMenu_OnChallengePageAction",
    ),
    (
        0x001d_bb20,
        lobby_menu_on_chat_page_action_a,
        "LobbyMenu_OnChatPageAction",
    ),
    (
        0x001d_bb48,
        lobby_menu_on_occupants_page_action_a,
        "LobbyMenu_OnOccupantsPageAction",
    ),
    (
        0x001d_bb90,
        lobby_menu_on_select_room_page_action_a,
        "LobbyMenu_OnSelectRoomPageAction",
    ),
    (
        0x001d_bbc0,
        lobby_menu_on_select_persona_page_action_a,
        "LobbyMenu_OnSelectPersonaPageAction",
    ),
    (
        0x001d_bbe8,
        lobby_menu_on_create_persona_page_action_a,
        "LobbyMenu_OnCreatePersonaPageAction",
    ),
    (
        0x001d_bc10,
        lobby_menu_on_delete_persona_page_action_a,
        "LobbyMenu_OnDeletePersonaPageAction",
    ),
    (
        0x001d_bc38,
        lobby_menu_on_create_account_page_action_a,
        "LobbyMenu_OnCreateAccountPageAction",
    ),
    (
        0x001d_bc68,
        lobby_menu_on_login_page_action_a,
        "LobbyMenu_OnLoginPageAction",
    ),
    (
        0x001d_cda0,
        lobby_menu_destroy_login_page_a,
        "LobbyMenu_DestroyLoginPage",
    ),
    (
        0x001d_ce20,
        lobby_menu_destroy_create_account_page_a,
        "LobbyMenu_DestroyCreateAccountPage",
    ),
    (
        0x001d_cea0,
        lobby_menu_destroy_login_method_page_a,
        "LobbyMenu_DestroyLoginMethodPage",
    ),
    (
        0x001d_cfc8,
        lobby_menu_destroy_delete_persona_page_a,
        "LobbyMenu_DestroyDeletePersonaPage",
    ),
    (
        0x001d_d060,
        lobby_menu_destroy_create_persona_page_a,
        "LobbyMenu_DestroyCreatePersonaPage",
    ),
    (
        0x001d_d0c8,
        lobby_menu_destroy_select_persona_page_a,
        "LobbyMenu_DestroySelectPersonaPage",
    ),
    (
        0x001d_d258,
        lobby_menu_destroy_select_room_page_a,
        "LobbyMenu_DestroySelectRoomPage",
    ),
    (
        0x001d_d2f0,
        lobby_menu_destroy_room_occupants_page_a,
        "LobbyMenu_DestroyRoomOccupantsPage",
    ),
    (
        0x001d_d398,
        lobby_menu_destroy_chat_page_a,
        "LobbyMenu_DestroyChatPage",
    ),
    (
        0x001d_d440,
        lobby_menu_destroy_challenge_page_a,
        "LobbyMenu_DestroyChallengePage",
    ),
    (
        0x001d_d4c0,
        lobby_menu_destroy_abort_page_a,
        "LobbyMenu_DestroyAbortPage",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    // Fixture map (this unit's assigned range 0x0128_0000..0x012c_0000, gate 0x0128_f000).
    const BASE: u32 = 0x0128_0000;
    const GATE: u32 = 0x0128_f000;
    const MAGIC: u32 = 0x4e31_3603;
    const CTRL: u32 = BASE + 0x1_0000;
    const CALL_COUNT: u32 = CTRL;
    const ENTRY_WORD: u32 = CTRL + 4;
    const UNWIND_AT: u32 = CTRL + 8;
    const SEED_WORD: u32 = CTRL + 0xc;
    /// Set while the real `sprintf` runs for `StartNetRace`'s old body.
    const INSIDE_SPRINTF: u32 = CTRL + 0x14;
    const RESULT: u32 = CTRL + 0x10;
    const JOURNAL: u32 = CTRL + 0x1000;
    const MAX_CALLS: u32 = 160;
    /// The `LobbyMenu` object.
    const THIS: u32 = BASE + 0x2_0000;
    /// A page object.
    const PAGE: u32 = BASE + 0x2_4000;
    /// The event / menu item.
    const ITEM: u32 = BASE + 0x2_6000;
    /// The persona/room source.
    const SRC: u32 = BASE + 0x2_7000;
    const APP: u32 = BASE + 0x2_8000;
    const SCREEN: u32 = BASE + 0x2_8800;
    const FONT: u32 = BASE + 0x2_8c00;
    const NET: u32 = BASE + 0x2_9000;
    const COMM: u32 = BASE + 0x2_9800;
    const CONTROL: u32 = BASE + 0x2_9a00;
    const BACKEND: u32 = BASE + 0x2_9c00;
    /// Item destructor vtable (slot at +8) and the object vtable of the BE interfaces (+0xc).
    const VT: u32 = BASE + 0x2_a000;
    const VT2: u32 = BASE + 0x2_a100;
    /// Three BE interface objects (race, player, net) 0x100 apart, vtable pointer at +0xc.
    const OBJECTS: u32 = BASE + 0x2_b000;
    /// Owner words of the page initialisers.
    const OWNERS: u32 = BASE + 0x2_c000;
    const SCRATCH: u32 = BASE + 0x3_0000;

    const FLAGS: [u64; 6] = [0, 1, 2, 3, 0xffff_ffff_0000_0001, 0x1_0000_0000];
    const ARGS64: [u64; 6] = [0, 1, 7, u64::MAX, 0x1_0000_0005, 0xffff_ffff_0000_0042];
    const EVENTS: [u32; 18] = [
        0x115,
        0x102,
        0xc9,
        0xcb,
        0xd4,
        0xd6,
        0xd8,
        0xda,
        0xdc,
        0xec,
        0xed,
        0xf0,
        0xf1,
        0xef,
        0xca,
        0xc8,
        0x116,
        0x8000_00c9,
    ];
    /// States 0..=0x1a (0x19 and 0x1a are outside the tables) and a negative one.
    const STATES: [u32; 28] = [
        0,
        1,
        2,
        3,
        4,
        5,
        6,
        7,
        8,
        9,
        10,
        11,
        12,
        13,
        14,
        15,
        16,
        17,
        18,
        19,
        20,
        21,
        22,
        23,
        24,
        25,
        26,
        0xffff_ffff,
    ];
    const SHOW_STATES: [u32; 17] = [
        0,
        1,
        2,
        3,
        4,
        5,
        6,
        7,
        8,
        9,
        10,
        11,
        12,
        13,
        14,
        0xffff_ffff,
        0x8000_0002,
    ];

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $address);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);)*
            }
        };
    }

    gated_fakes!(
        (
            fake_00144d98,
            ssx3_ee::s01::OVERRIDE_00144D98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4d98
        ),
        (
            fake_00144df0,
            ssx3_ee::s01::OVERRIDE_00144DF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4df0
        ),
        (
            fake_00145108,
            ssx3_ee::s01::OVERRIDE_00145108,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_5108
        ),
        (
            fake_00147220,
            ssx3_ee::s01::OVERRIDE_00147220,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7220
        ),
        (
            fake_001472c8,
            ssx3_ee::s01::OVERRIDE_001472C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_72c8
        ),
        (
            fake_00147338,
            ssx3_ee::s01::OVERRIDE_00147338,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7338
        ),
        (
            fake_0014dc80,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dd58
        ),
        (
            fake_0017d200,
            ssx3_ee::s02::OVERRIDE_0017D200,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_d200
        ),
        (
            fake_0017d6f0,
            ssx3_ee::s02::OVERRIDE_0017D6F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_d6f0
        ),
        (
            fake_0017da30,
            ssx3_ee::s02::OVERRIDE_0017DA30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_da30
        ),
        (
            fake_0017db18,
            ssx3_ee::s02::OVERRIDE_0017DB18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_db18
        ),
        (
            fake_0017de70,
            ssx3_ee::s02::OVERRIDE_0017DE70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_de70
        ),
        (
            fake_0017e030,
            ssx3_ee::s02::OVERRIDE_0017E030,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_e030
        ),
        (
            fake_0017e118,
            ssx3_ee::s02::OVERRIDE_0017E118,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_e118
        ),
        (
            fake_0017e1c0,
            ssx3_ee::s02::OVERRIDE_0017E1C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_e1c0
        ),
        (
            fake_0017e228,
            ssx3_ee::s02::OVERRIDE_0017E228,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_e228
        ),
        (
            fake_0017e290,
            ssx3_ee::s02::OVERRIDE_0017E290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_e290
        ),
        (
            fake_0017e2f8,
            ssx3_ee::s02::OVERRIDE_0017E2F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_e2f8
        ),
        (
            fake_0017e368,
            ssx3_ee::s02::OVERRIDE_0017E368,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_e368
        ),
        (
            fake_0017e3b8,
            ssx3_ee::s02::OVERRIDE_0017E3B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_e3b8
        ),
        (
            fake_0017e418,
            ssx3_ee::s02::OVERRIDE_0017E418,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_e418
        ),
        (
            fake_0017e490,
            ssx3_ee::s02::OVERRIDE_0017E490,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_e490
        ),
        (
            fake_0017e4f0,
            ssx3_ee::s02::OVERRIDE_0017E4F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_e4f0
        ),
        (
            fake_0017e558,
            ssx3_ee::s02::OVERRIDE_0017E558,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_e558
        ),
        (
            fake_001da988,
            ssx3_ee::s04::OVERRIDE_001DA988,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a988
        ),
        (
            fake_001dacb8,
            ssx3_ee::s04::OVERRIDE_001DACB8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_acb8
        ),
        (
            fake_001dae20,
            ssx3_ee::s04::OVERRIDE_001DAE20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_ae20
        ),
        (
            fake_001daf08,
            ssx3_ee::s04::OVERRIDE_001DAF08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_af08
        ),
        (
            fake_001db028,
            ssx3_ee::s04::OVERRIDE_001DB028,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_b028
        ),
        (
            fake_001db148,
            ssx3_ee::s04::OVERRIDE_001DB148,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_b148
        ),
        (
            fake_001db2b0,
            ssx3_ee::s04::OVERRIDE_001DB2B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_b2b0
        ),
        (
            fake_001db330,
            ssx3_ee::s04::OVERRIDE_001DB330,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_b330
        ),
        (
            fake_001db418,
            ssx3_ee::s04::OVERRIDE_001DB418,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_b418
        ),
        (
            fake_001db528,
            ssx3_ee::s04::OVERRIDE_001DB528,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_b528
        ),
        (
            fake_001db620,
            ssx3_ee::s04::OVERRIDE_001DB620,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_b620
        ),
        (
            fake_001dca40,
            ssx3_ee::s04::OVERRIDE_001DCA40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_ca40
        ),
        (
            fake_001dca80,
            ssx3_ee::s04::OVERRIDE_001DCA80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_ca80
        ),
        (
            fake_001dcea0,
            ssx3_ee::s04::OVERRIDE_001DCEA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_cea0
        ),
        (
            fake_001dd0c8,
            ssx3_ee::s04::OVERRIDE_001DD0C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_d0c8
        ),
        (
            fake_00232720,
            ssx3_ee::s06::OVERRIDE_00232720,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_2720
        ),
        (
            fake_00255a20,
            ssx3_ee::s06::OVERRIDE_00255A20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_5a20
        ),
        (
            fake_00255bf8,
            ssx3_ee::s06::OVERRIDE_00255BF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_5bf8
        ),
        (
            fake_00255d50,
            ssx3_ee::s06::OVERRIDE_00255D50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_5d50
        ),
        (
            fake_00255f50,
            ssx3_ee::s06::OVERRIDE_00255F50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_5f50
        ),
        (
            fake_00256038,
            ssx3_ee::s06::OVERRIDE_00256038,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_6038
        ),
        (
            fake_00256bf8,
            ssx3_ee::s06::OVERRIDE_00256BF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_6bf8
        ),
        (
            fake_00259230,
            ssx3_ee::s06::OVERRIDE_00259230,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_9230
        ),
        (
            fake_0025aae0,
            ssx3_ee::s06::OVERRIDE_0025AAE0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_aae0
        ),
        (
            fake_0025ac50,
            ssx3_ee::s06::OVERRIDE_0025AC50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_ac50
        ),
        (
            fake_0025b6d8,
            ssx3_ee::s06::OVERRIDE_0025B6D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_b6d8
        ),
        (
            fake_0025b9c8,
            ssx3_ee::s06::OVERRIDE_0025B9C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_b9c8
        ),
        (
            fake_0025c610,
            ssx3_ee::s06::OVERRIDE_0025C610,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_c610
        ),
        (
            fake_0025cd28,
            ssx3_ee::s06::OVERRIDE_0025CD28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_cd28
        ),
        (
            fake_0025d1b8,
            ssx3_ee::s06::OVERRIDE_0025D1B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_d1b8
        ),
        (
            fake_0025d428,
            ssx3_ee::s06::OVERRIDE_0025D428,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_d428
        ),
        (
            fake_0025d800,
            ssx3_ee::s06::OVERRIDE_0025D800,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_d800
        ),
        (
            fake_0025f120,
            ssx3_ee::s06::OVERRIDE_0025F120,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_f120
        ),
        (
            fake_0025f150,
            ssx3_ee::s06::OVERRIDE_0025F150,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_f150
        ),
        (
            fake_0025f1b0,
            ssx3_ee::s06::OVERRIDE_0025F1B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_f1b0
        ),
        (
            fake_0025f1e0,
            ssx3_ee::s06::OVERRIDE_0025F1E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_f1e0
        ),
        (
            fake_0025f430,
            ssx3_ee::s06::OVERRIDE_0025F430,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_f430
        ),
        (
            fake_0025f628,
            ssx3_ee::s06::OVERRIDE_0025F628,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_f628
        ),
        (
            fake_0025fb58,
            ssx3_ee::s06::OVERRIDE_0025FB58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_fb58
        ),
        (
            fake_0025fc28,
            ssx3_ee::s06::OVERRIDE_0025FC28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_fc28
        ),
        (
            fake_00260e50,
            ssx3_ee::s06::OVERRIDE_00260E50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_0e50
        ),
        (
            fake_00266d58,
            ssx3_ee::s07::OVERRIDE_00266D58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_6d58
        ),
        (
            fake_00266e30,
            ssx3_ee::s07::OVERRIDE_00266E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_6e30
        ),
        (
            fake_002ca280,
            ssx3_ee::s09::OVERRIDE_002CA280,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_a280
        ),
        (
            fake_002ca388,
            ssx3_ee::s09::OVERRIDE_002CA388,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_a388
        ),
        (
            fake_002caa58,
            ssx3_ee::s09::OVERRIDE_002CAA58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_aa58
        ),
        (
            fake_002caa80,
            ssx3_ee::s09::OVERRIDE_002CAA80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_aa80
        ),
        (
            fake_002cbcc8,
            ssx3_ee::s09::OVERRIDE_002CBCC8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_bcc8
        ),
        (
            fake_002cc018,
            ssx3_ee::s09::OVERRIDE_002CC018,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_c018
        ),
        (
            fake_002cc048,
            ssx3_ee::s09::OVERRIDE_002CC048,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_c048
        ),
        (
            fake_002cc098,
            ssx3_ee::s09::OVERRIDE_002CC098,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_c098
        ),
        (
            fake_002cc0c0,
            ssx3_ee::s09::OVERRIDE_002CC0C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_c0c0
        ),
        (
            fake_002cc350,
            ssx3_ee::s09::OVERRIDE_002CC350,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_c350
        ),
        (
            fake_002cc3b8,
            ssx3_ee::s09::OVERRIDE_002CC3B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_c3b8
        ),
        (
            fake_002cc460,
            ssx3_ee::s09::OVERRIDE_002CC460,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_c460
        ),
        (
            fake_002ccdf0,
            ssx3_ee::s09::OVERRIDE_002CCDF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_cdf0
        ),
        (
            fake_002ccf98,
            ssx3_ee::s09::OVERRIDE_002CCF98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_cf98
        ),
        (
            fake_002cd2a0,
            ssx3_ee::s09::OVERRIDE_002CD2A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_d2a0
        ),
        (
            fake_002cd350,
            ssx3_ee::s09::OVERRIDE_002CD350,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_d350
        ),
        (
            fake_00316ef8,
            ssx3_ee::s10::OVERRIDE_00316EF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_6ef8
        ),
        (
            fake_00317d70,
            ssx3_ee::s10::OVERRIDE_00317D70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7d70
        ),
        (
            fake_00317e50,
            ssx3_ee::s10::OVERRIDE_00317E50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e50
        ),
        (
            fake_00317fe8,
            ssx3_ee::s10::OVERRIDE_00317FE8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7fe8
        ),
        (
            fake_003182d8,
            ssx3_ee::s10::OVERRIDE_003182D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_82d8
        ),
        (
            fake_003194a8,
            ssx3_ee::s10::OVERRIDE_003194A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_94a8
        ),
        (
            fake_003f3cc0,
            ssx3_ee::s14::OVERRIDE_003F3CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003f_3cc0
        ),
        (
            fake_00318260,
            ssx3_ee::s10::OVERRIDE_00318260,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8260
        ),
        (
            fake_00318448,
            ssx3_ee::s10::OVERRIDE_00318448,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8448
        ),
        (
            fake_003184e8,
            ssx3_ee::s10::OVERRIDE_003184E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_84e8
        ),
        (
            fake_00391cb0,
            ssx3_ee::s12::OVERRIDE_00391CB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_1cb0
        ),
        (
            fake_00392908,
            ssx3_ee::s12::OVERRIDE_00392908,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_2908
        ),
        (
            fake_00392a60,
            ssx3_ee::s13::OVERRIDE_00392A60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_2a60
        ),
        (
            fake_004165a8,
            ssx3_ee::s15::OVERRIDE_004165A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_65a8
        ),
        (
            fake_00417828,
            ssx3_ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_7828
        ),
    );

    fn word(r: &mut Rng) -> u32 {
        match r.next_u32() % 8 {
            0 | 1 => 0,
            2 => 1,
            3 => 2,
            4 => 3,
            5 | 6 => SCRATCH + (r.next_u32() & 0x3ff0),
            _ => r.next_u32() & 0xff,
        }
    }

    /// A register value whose low word is `address` and whose upper half is zero, garbage or
    /// the sign extension.
    fn wide(address: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => address as u64,
            1 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    fn miss_jump(c: &mut Cpu, pc: u32, _start: u32, _end: u32) {
        fake(c, pc);
    }

    /// What a callee answers in `v0`: from the entry, the target and the call index alone.
    fn answer(c: &mut Cpu, entry: u32, target: u32, n: u32) -> u64 {
        let seed = c.bus.read32(SEED_WORD) as u64;
        let h = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ seed ^ 0x5eed);
        let pick = |list: &[u64]| list[(h >> 16) as usize % list.len()];
        let generic = [
            0,
            1,
            2,
            3,
            u64::MAX,
            0x1_0000_0000,
            SCRATCH as u64,
            SCRATCH as u64 + 0x40,
        ];
        match target {
            // The room / occupant counts drive loops: keep them small.
            0x0025_f120 | 0x0025_f1b0 => match entry {
                0x001d_b528 => pick(&[0, 1, 2, 3, 12, 13, u64::MAX]),
                0x001d_b620 => pick(&[0, 1, 2, 3, 24, 25, u64::MAX]),
                _ => pick(&[0, 1, 2, 3, u64::MAX]),
            },
            // BE interfaces: objects with a vtable at +0xc.
            0x0014_dd58 => OBJECTS as u64 + 0x100 * (n % 3) as u64,
            // Flags tested as whole registers.
            0x002c_c098 | 0x0025_5d50 | 0x0025_f430 | 0x0041_65a8 => {
                pick(&[0, 1, 0x1_0000_0000, u64::MAX, 5])
            }
            _ => pick(&generic),
        }
    }

    // A callee: record it (the whole supplied ABI values, plus the extended arguments of the
    // `sprintf` family), answer from the call index, apply the few effects the real callee has
    // on guest memory, clobber the caller-saved registers, and optionally unwind.
    fn fake(c: &mut Cpu, target: u32) {
        // `StartNetRace` formats the host address text privately: the old body's `sprintf` runs
        // as the real generated body (and its `strcmp` inside it too). Neither takes a call
        // index, answer or unwind point (the typed side formats natively, and its text is
        // compared where it is read, at `OpenChannel`).
        if c.bus.read32(ENTRY_WORD) == 0x0017_de70 {
            if target == 0x0041_7828 {
                c.bus.write32(INSIDE_SPRINTF, 1);
                fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                c.bus.write32(INSIDE_SPRINTF, 0);
                return;
            }
            if target == 0x0041_65a8 && c.bus.read32(INSIDE_SPRINTF) != 0 {
                return ssx3_game_base::difftest::fakes::deleted_body(c);
            }
        }
        // `UpdateState` and `Render` own the local address and (for `Render`) the error text
        // as values: the old side runs the real producers unrecorded (their entries are mapped
        // away, their `NetConnStatus` / string calls stay journalled on both sides).
        let current = c.bus.read32(ENTRY_WORD);
        if matches!(current, 0x0017_db18 | 0x0017_e5c8) && target == 0x0025_6038 {
            return ssx3_game_base::difftest::fakes::deleted_body(c);
        }
        if current == 0x0017_e5c8 && target == 0x0026_0e50 {
            return ssx3_game_base::difftest::fakes::deleted_body(c);
        }
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let entry = c.bus.read32(ENTRY_WORD);
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let record = JOURNAL + n * 0x20;
        c.bus.write32(record, target);
        let t_count = match target {
            0x0041_7828 | 0x001d_ca80 | 0x001d_ca40 => 2,
            _ => 0,
        };
        for (i, reg) in [T0, T1].into_iter().take(t_count).enumerate() {
            c.bus.write64(record + 8 + 8 * i as u32, c.g[reg][0]);
        }
        // `OpenChannel` reads the host address text: journal its bytes (a stack buffer's
        // address is not comparable, its text is).
        if target == 0x0025_5bf8 && entry == 0x0017_de70 {
            let mut text = Vec::new();
            while text.len() < 0x100 {
                let byte = c.bus.read8(a1 + text.len() as u32);
                if byte == 0 {
                    break;
                }
                text.push(byte);
            }
            let digest = text.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
                (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
            });
            c.bus.write64(record + 8, digest);
            c.bus.write64(record + 16, text.len() as u64);
        }
        fakes::fake_call(c, target);
        let answer = answer(c, entry, target, n);
        match target {
            // `MenuSys_Pop`: one entry less.
            0x002c_c460 => {
                let count = c.bus.read32(a0);
                if count != 0 {
                    c.bus.write32(a0, count - 1);
                }
            }
            // `Render`'s message text: the string constructors the real text producer calls
            // build the `cBXString` in the result slot.
            0x0031_82d8 | 0x0031_7fe8 if entry == 0x0017_e5c8 => {
                c.bus.write32(a0, fakes::mix(n as u64 ^ 0x7777) as u32)
            }
            _ => {}
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// Menu items of 0x24 bytes at `begin`: each gets the item vtable at `+0x10`.
    fn items(c: &mut Cpu, begin: u32, count: u32) {
        for k in 0..count {
            c.bus.write32(begin + 0x24 * k + 0x10, VT);
        }
    }

    /// The shared guest objects: app, font, net globals, comm, the interface objects and the two
    /// vtables (slot `{delta, fn}` at +8 / +0xc).
    fn common(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let gp = c.g[GP][0] as u32;
        c.bus.write32(gp - 0x848, APP);
        c.bus.write32(APP + 0x74, (seed / 3) % 2);
        c.bus.write32(APP + 0x78, BACKEND);
        c.bus.write32(APP + 0x80, SCREEN);
        c.bus.write32(SCREEN + 0x18, FONT);
        c.bus.write32(gp - 0xc8, NET);
        c.bus.write32(gp - 0x238, COMM);
        c.bus.write32(
            COMM + 0x20,
            [0, 1, 2, 3, 4, 5, 6, 5][(seed / 5 % 8) as usize],
        );
        c.bus.write32(gp + 0x304, CONTROL);
        c.bus
            .write32(gp + 0x1da0, if seed % 3 == 0 { 0 } else { THIS });
        c.bus.write32(gp + 0xda0, word(r));
        c.bus.write32(THIS + 8, (seed / 2) % 4);
        c.bus
            .write32(NET + 0xb4, [0, 1, 7, 0x100][(seed / 7 % 4) as usize]);
        c.bus.write32(FONT + 0x30, r.edge_f32());
        c.bus.write32(FONT + 0x34, r.edge_f32());
        for k in 0..3 {
            c.bus.write32(OBJECTS + 0x100 * k + 0xc, VT2);
        }
        let delta = [0i16, 4, -4, 8][(seed % 4) as usize] as u16;
        for table in [VT, VT2] {
            c.bus.write16(table + 8, delta);
            c.bus.write32(table + 0xc, fakes::FAKE + 0x10);
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x4e31_3603_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        if entry == 0x0017_e5c8 {
            // Dispatch by page as in render_screen. Set the title and detail scales.
            for state in 0..25 {
                let pc = match state {
                    0 | 1 => 0x0017_e628,
                    2 => 0x0017_e688,
                    4 => 0x0017_e6e8,
                    5 => 0x0017_e748,
                    7 => 0x0017_e868,
                    8 => 0x0017_e7a8,
                    9 => 0x0017_e808,
                    11 => 0x0017_e8c8,
                    13 => 0x0017_e928,
                    17 => 0x0017_e93c,
                    18 => 0x0017_e9c8,
                    19 => 0x0017_eaa0,
                    20 => 0x0017_eb78,
                    21 => 0x0017_ec64,
                    22 => 0x0017_eb8c,
                    23 => 0x0017_ed3c,
                    24 => 0x0017_ee14,
                    16 => 0x0017_ef20,
                    _ => 0x0017_f1a8,
                };
                c.bus.write32(0x0045_d450 + 4 * state, pc);
            }
            let mut at = 0x0049_d5e0;
            for value in [0.2f32, 0.9]
                .into_iter()
                .cycle()
                .take(18)
                .chain([0.2, 0.9, 0.8].into_iter().cycle().take(20))
                .chain([0.7, 0.6, 530., 530., 530., 0.9, 0.8, 0.9, 0.2])
            {
                c.bus.write32(at, value.to_bits());
                at += 4;
            }
        }
        install_fakes();
        c.hooks.miss = miss;
        c.hooks.jump_out = miss_jump;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        for offset in (0..0x100).step_by(4) {
            c.bus.write32(CTRL + offset, 0);
        }
        c.bus.write32(ENTRY_WORD, entry);
        c.bus.write32(SEED_WORD, seed);
        c.bus.write32(
            UNWIND_AT,
            if seed % 5 == 4 {
                (seed / 5) % 6
            } else {
                u32::MAX
            },
        );
        for (base, size) in [
            (THIS, 0x2000u32),
            (PAGE, 0x1000),
            (ITEM, 0x400),
            (SRC, 0x400),
            (APP, 0x400),
            (SCREEN, 0x100),
            (FONT, 0x100),
            (NET, 0x400),
            (COMM, 0x100),
            (CONTROL, 0x100),
            (OWNERS, 0x100),
        ] {
            for offset in (0..size).step_by(4) {
                c.bus.write32(base + offset, word(&mut r));
            }
        }
        common(c, &mut r, seed);
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(ITEM, seed + 1);
        c.g[A2][0] = wide(SCRATCH + 0x40, seed + 2);
        c.g[A3][0] = r.next_u32() as u64;
        fixture(c, &mut r, seed, entry);
    }

    /// An array-destroying page: the page (or, for `null`, an address that makes the first
    /// array's base null), flags, and the arrays' element vtables.
    fn destroy_fixture(c: &mut Cpu, seed: u32, arrays: &[(u32, u32)], null_at: Option<u32>) {
        let null = null_at.is_some() && seed % 5 == 3;
        c.g[A0][0] = match null_at {
            Some(offset) if null => wide(0u32.wrapping_sub(offset), seed),
            _ => wide(PAGE, seed),
        };
        c.g[A1][0] = FLAGS[seed as usize % FLAGS.len()];
        if !null {
            for &(begin, count) in arrays {
                items(c, PAGE + begin, count);
            }
        }
    }

    // Branches the fixtures reach (the strict list is in each test's comment below).
    fn fixture(c: &mut Cpu, r: &mut Rng, seed: u32, entry: u32) {
        let gp = c.g[GP][0] as u32;
        let s = seed as usize;
        match entry {
            // Hook: instance zero / set.
            0x0017_d260 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.bus
                    .write32(gp + 0x1da0, if seed % 2 == 0 { 0 } else { THIS });
            }
            // Destructor: flags with bit 0 set / clear (with garbage above), the three arrays.
            0x0017_d3b0 => {
                c.g[A1][0] = FLAGS[s % FLAGS.len()];
                items(c, THIS + 0x16c8, 14);
                items(c, THIS + 0x11b0, 24);
                items(c, THIS + 0xe94, 12);
            }
            // Update: empty / non-empty / negative / wrapping stack count, top zero / nonzero.
            0x0017_d688 => {
                c.bus
                    .write32(THIS + 8, [0, 1, 2, 3, 0xffff_ffff, 0x7fff_ffff][s % 6]);
                for k in 0..3u32 {
                    c.bus.write32(
                        THIS + 0xc + 4 * k,
                        [0, SCRATCH, 1][(s / 6 + k as usize) % 3],
                    );
                }
            }
            // Event dispatcher: every code, state 0xc / other, stored login flag, 0..3 pops.
            0x0017_d6f0 => {
                c.bus.write32(ITEM, EVENTS[s % EVENTS.len()]);
                c.bus
                    .write32(THIS + 4, if (s / 18) % 2 == 0 { 0xc } else { 7 });
                c.bus.write32(APP + 0x74, (seed / 36) % 2);
                c.bus.write32(THIS + 8, [0, 1, 2, 3][(s / 5) % 4]);
            }
            // ShowError: every state of the switch, stored login flag zero / set.
            0x0017_da30 => {
                c.bus.write32(THIS + 4, SHOW_STATES[s % SHOW_STATES.len()]);
                c.bus.write32(APP + 0x74, (seed / 17) % 2);
                c.g[A1][0] = r.next_u32() as u64 | ((seed as u64 % 2) << 32);
            }
            // UpdateState: every state, stack count 0 / 1 / 2, comm status 0..5.
            0x0017_db18 => {
                c.bus.write32(THIS + 4, STATES[s % STATES.len()]);
                c.bus.write32(THIS + 8, [0, 1, 2][(s / 28) % 3]);
                c.bus.write32(COMM + 0x20, [0, 1, 2, 3, 4, 5][(s / 3) % 6]);
                c.bus.write32(THIS + 0x1c10, r.next_u32());
            }
            // StartNetRace: host flag zero / nonzero, random addresses and port.
            0x0017_de70 => {
                difftest::put_c_str(c, STR_IP_FORMAT as u32, "%d.%d.%d.%d");
                c.bus.write32(NET + 0xb4, [0, 1, 5, 0x100][(s / 2) % 4]);
                c.bus.write32(NET + 0xa8, r.next_u32());
                c.bus.write32(NET + 0xac, r.next_u32());
                c.bus.write16(NET_CONFIG_PORT, r.next_u32() as u16);
            }
            // Page entry points: 0..3 pops and 64-bit arguments.
            0x0017_e030 | 0x0017_e118 | 0x0017_e1c0 | 0x0017_e228 | 0x0017_e290 | 0x0017_e2f8
            | 0x0017_e368 | 0x0017_e3b8 | 0x0017_e418 | 0x0017_e490 | 0x0017_e4f0 | 0x0017_e558 => {
                c.bus.write32(THIS + 8, [0, 1, 2, 3][s % 4]);
                c.g[A1][0] = ARGS64[s % ARGS64.len()];
                c.g[A2][0] = ARGS64[(s / 2 + 1) % ARGS64.len()];
            }
            // Render: every state, stack count 0 / 1 / 2 / negative, comm status 5 or not.
            0x0017_e5c8 => {
                c.bus.write32(THIS + 4, STATES[s % STATES.len()]);
                c.bus
                    .write32(THIS + 8, [0, 1, 2, 0xffff_ffff][(s / 28) % 4]);
                c.bus.write32(COMM + 0x20, [5, 5, 0, 1, 5, 7][(s / 3) % 6]);
                // The error tag: the two named tags. An unknown tag's text is an owned value in
                // the typed `GetErrorString` (its allocations and string calls net out, not
                // call for call, and the text lives at a different heap address); that path is
                // compared by `lobby_man_get_error_string_boundary` on a real string world.
                c.bus
                    .write32(THIS + 0x1c14, [0x6475_706c, 0x7469_6d65][(s / 2) % 2]);
                c.bus.write32(NET + 0xb4, [0, 1][(s / 5) % 2]);
            }
            // Page initialisers: owner words.
            0x001d_b148 => {
                c.g[A0][0] = wide(PAGE, seed);
                c.g[A1][0] = wide(OWNERS, seed + 1);
                c.g[A2][0] = wide(OWNERS + 0x10, seed + 2);
            }
            0x001d_b2b0 => {
                c.g[A0][0] = wide(PAGE, seed);
                c.g[A1][0] = wide(OWNERS, seed + 1);
            }
            // Fillers: persona counts 0..6 and negative.
            0x001d_b330 | 0x001d_b418 => {
                c.g[A0][0] = wide(PAGE, seed);
                c.g[A1][0] = wide(SRC, seed + 1);
                c.bus
                    .write32(SRC + 0x6c, [0, 1, 2, 3, 4, 5, 6, 0xffff_fffe][s % 8]);
            }
            0x001d_b528 | 0x001d_b620 => {
                c.g[A0][0] = wide(PAGE, seed);
                c.g[A1][0] = wide(SRC, seed + 1);
            }
            // Page actions: item words that pick each arm.
            0x001d_bab8 | 0x001d_bb20 | 0x001d_bbc0 | 0x001d_bbe8 | 0x001d_bc10 | 0x001d_bc38
            | 0x001d_bc68 => {
                c.g[A0][0] = wide(PAGE, seed);
                c.g[A1][0] = wide(ITEM, seed + 1);
            }
            0x001d_bad8 => {
                c.g[A0][0] = wide(PAGE, seed);
                c.g[A1][0] = wide(ITEM, seed + 1);
                c.bus.write32(ITEM + 8, [0, 1, 2, 0xffff_ffff, 5][s % 5]);
            }
            0x001d_bb48 => {
                c.g[A0][0] = wide(PAGE, seed);
                c.g[A1][0] = wide(ITEM, seed + 1);
                c.bus.write32(
                    ITEM + 8,
                    [0xffff_fffe, 0xffff_ffff, 0, 7, 0x8000_0000][s % 5],
                );
            }
            0x001d_bb90 => {
                c.g[A0][0] = wide(PAGE, seed);
                c.g[A1][0] = wide(ITEM, seed + 1);
                c.bus.write32(
                    ITEM + 8,
                    [0xffff_ffff, 0, 3, 0x7fff_ffff, 0x8000_0000][s % 5],
                );
            }
            // Destroyers without arrays.
            0x001d_cda0 | 0x001d_ce20 | 0x001d_cea0 | 0x001d_d060 | 0x001d_d440 | 0x001d_d4c0 => {
                destroy_fixture(c, seed, &[], None);
            }
            0x001d_cfc8 => destroy_fixture(c, seed, &[(0x168, 4)], Some(0x168)),
            0x001d_d0c8 => destroy_fixture(c, seed, &[(0x518, 4), (0x450, 4)], None),
            0x001d_d258 => destroy_fixture(c, seed, &[(0x168, 12)], Some(0x168)),
            0x001d_d2f0 => destroy_fixture(c, seed, &[(0x16c, 24)], Some(0x16c)),
            0x001d_d398 => destroy_fixture(c, seed, &[(0x194, 14)], Some(0x194)),
            _ => {}
        }
    }

    fn boundary(new: GuestFn, entry: u32, seeds: u32) {
        fakes::boundary(new, seeds, &|c, seed| setup(c, seed, entry));
    }

    /// The old `GetLocalAddr` / `GetErrorString` calls ran as real bodies (see `fake`): their
    /// entries have no typed counterpart, the calls inside them stay.
    fn owned_value_map(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if matches!(call[0] as u32, 0x0025_6038 | 0x0026_0e50) {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    fn boundary_owned(new: GuestFn, entry: u32, seeds: u32) {
        fakes::boundary_mapped(
            new,
            seeds,
            &|c, seed| setup(c, seed, entry),
            owned_value_map,
            &[],
        );
    }

    macro_rules! return_pair {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    return_pair!(new_0017d200, lobby_menu_init_message_page_a);
    return_pair!(new_0017d298, lobby_menu_ctor_a);
    return_pair!(new_001db148, lobby_menu_init_challenge_page_a);
    return_pair!(new_001db2b0, lobby_menu_init_abort_page_a);
    return_pair!(new_001dbab8, lobby_menu_on_abort_page_action_a);
    return_pair!(new_001dbad8, lobby_menu_on_challenge_page_action_a);
    return_pair!(new_001dbb20, lobby_menu_on_chat_page_action_a);
    return_pair!(new_001dbb48, lobby_menu_on_occupants_page_action_a);
    return_pair!(new_001dbb90, lobby_menu_on_select_room_page_action_a);
    return_pair!(new_001dbbc0, lobby_menu_on_select_persona_page_action_a);
    return_pair!(new_001dbbe8, lobby_menu_on_create_persona_page_action_a);
    return_pair!(new_001dbc10, lobby_menu_on_delete_persona_page_action_a);
    return_pair!(new_001dbc38, lobby_menu_on_create_account_page_action_a);
    return_pair!(new_001dbc68, lobby_menu_on_login_page_action_a);

    return_pair!(new_001da540, lobby_menu_debug_printf_stub_a);

    // `LobbyMenu_DebugPrintfStub`: a leaf with no calls; its spills land in its own dead frame
    // (inside the excluded stack window).
    #[test]
    fn t_001da540_lobbymenudebugprintfstub() {
        fakes::boundary_mapped(
            new_001da540,
            24,
            &|c, seed| setup(c, seed, 0x001d_a540),
            fakes::kernel_map,
            &[],
        );
        assert_eq!(
            lobby_menu_debug_printf_stub(0xffff_ffff_8000_0001),
            0xffff_ffff_8000_0001
        );
    }

    #[test]
    fn t_0017d200_lobbymenuinitmessagepage() {
        boundary(new_0017d200, 0x0017_d200, 24);
    }

    #[test]
    fn t_0017d260_lobbymenulobbyeventhook() {
        boundary(lobby_menu_lobby_event_hook_a, 0x0017_d260, 24);
    }

    #[test]
    fn t_0017d298_lobbymenuctor() {
        boundary(new_0017d298, 0x0017_d298, 24);
    }

    #[test]
    fn t_0017d3b0_lobbymenudtor() {
        boundary(lobby_menu_dtor_a, 0x0017_d3b0, 30);
    }

    #[test]
    fn t_0017d688_lobbymenuupdate() {
        boundary(lobby_menu_update_a, 0x0017_d688, 24);
    }

    #[test]
    fn t_0017d6f0_lobbymenuonlobbyevent() {
        boundary(lobby_menu_on_lobby_event_a, 0x0017_d6f0, 96);
    }

    #[test]
    fn t_0017da30_lobbymenushowerror() {
        boundary(lobby_menu_show_error_a, 0x0017_da30, 32);
    }

    #[test]
    fn t_0017db18_lobbymenuupdatestate() {
        boundary_owned(lobby_menu_update_state_a, 0x0017_db18, 84);
    }

    #[test]
    fn t_0017de70_lobbymenustartnetrace() {
        boundary(lobby_menu_start_net_race_a, 0x0017_de70, 30);
    }

    #[test]
    fn t_0017e030_lobbymenucreateaccount() {
        boundary(lobby_menu_create_account_a, 0x0017_e030, 24);
    }

    #[test]
    fn t_0017e118_lobbymenulogin() {
        boundary(lobby_menu_login_a, 0x0017_e118, 24);
    }

    #[test]
    fn t_0017e1c0_lobbymenucreatepersona() {
        boundary(lobby_menu_create_persona_a, 0x0017_e1c0, 24);
    }

    #[test]
    fn t_0017e228_lobbymenudeletepersona() {
        boundary(lobby_menu_delete_persona_a, 0x0017_e228, 24);
    }

    #[test]
    fn t_0017e290_lobbymenuselectpersona() {
        boundary(lobby_menu_select_persona_a, 0x0017_e290, 24);
    }

    #[test]
    fn t_0017e2f8_lobbymenuenterroom() {
        boundary(lobby_menu_enter_room_a, 0x0017_e2f8, 24);
    }

    #[test]
    fn t_0017e368_lobbymenuleaveoccupants() {
        boundary(lobby_menu_leave_occupants_a, 0x0017_e368, 24);
    }

    #[test]
    fn t_0017e3b8_lobbymenushowoccupantdetail() {
        boundary(lobby_menu_show_occupant_detail_a, 0x0017_e3b8, 24);
    }

    #[test]
    fn t_0017e418_lobbymenusendchat() {
        boundary(lobby_menu_send_chat_a, 0x0017_e418, 24);
    }

    #[test]
    fn t_0017e490_lobbymenuacceptchallenge() {
        boundary(lobby_menu_accept_challenge_a, 0x0017_e490, 24);
    }

    #[test]
    fn t_0017e4f0_lobbymenudeclinechallenge() {
        boundary(lobby_menu_decline_challenge_a, 0x0017_e4f0, 24);
    }

    #[test]
    fn t_0017e558_lobbymenucancelchallenge() {
        boundary(lobby_menu_cancel_challenge_a, 0x0017_e558, 24);
    }

    #[test]
    fn t_0017e5c8_lobbymenurender() {
        boundary_owned(lobby_menu_render_a, 0x0017_e5c8, 84);
    }

    #[test]
    fn t_001db148_lobbymenuinitchallengepage() {
        boundary(new_001db148, 0x001d_b148, 24);
    }

    #[test]
    fn t_001db2b0_lobbymenuinitabortpage() {
        boundary(new_001db2b0, 0x001d_b2b0, 24);
    }

    #[test]
    fn t_001db330_lobbymenufilldeletepersonapage() {
        boundary(lobby_menu_fill_delete_persona_page_a, 0x001d_b330, 24);
    }

    #[test]
    fn t_001db418_lobbymenufillpersonapages() {
        boundary(lobby_menu_fill_persona_pages_a, 0x001d_b418, 24);
    }

    #[test]
    fn t_001db528_lobbymenufillroomlist() {
        boundary(lobby_menu_fill_room_list_a, 0x001d_b528, 28);
    }

    #[test]
    fn t_001db620_lobbymenufilloccupantlist() {
        boundary(lobby_menu_fill_occupant_list_a, 0x001d_b620, 28);
    }

    #[test]
    fn t_001dbab8_lobbymenuonabortpageaction() {
        boundary(new_001dbab8, 0x001d_bab8, 24);
    }

    #[test]
    fn t_001dbad8_lobbymenuonchallengepageaction() {
        boundary(new_001dbad8, 0x001d_bad8, 24);
    }

    #[test]
    fn t_001dbb20_lobbymenuonchatpageaction() {
        boundary(new_001dbb20, 0x001d_bb20, 24);
    }

    #[test]
    fn t_001dbb48_lobbymenuonoccupantspageaction() {
        boundary(new_001dbb48, 0x001d_bb48, 24);
    }

    #[test]
    fn t_001dbb90_lobbymenuonselectroompageaction() {
        boundary(new_001dbb90, 0x001d_bb90, 24);
    }

    #[test]
    fn t_001dbbc0_lobbymenuonselectpersonapageaction() {
        boundary(new_001dbbc0, 0x001d_bbc0, 24);
    }

    #[test]
    fn t_001dbbe8_lobbymenuoncreatepersonapageaction() {
        boundary(new_001dbbe8, 0x001d_bbe8, 24);
    }

    #[test]
    fn t_001dbc10_lobbymenuondeletepersonapageaction() {
        boundary(new_001dbc10, 0x001d_bc10, 24);
    }

    #[test]
    fn t_001dbc38_lobbymenuoncreateaccountpageaction() {
        boundary(new_001dbc38, 0x001d_bc38, 24);
    }

    #[test]
    fn t_001dbc68_lobbymenuonloginpageaction() {
        boundary(new_001dbc68, 0x001d_bc68, 24);
    }

    #[test]
    fn t_001dcda0_lobbymenudestroyloginpage() {
        boundary(lobby_menu_destroy_login_page_a, 0x001d_cda0, 24);
    }

    #[test]
    fn t_001dce20_lobbymenudestroycreateaccountpage() {
        boundary(lobby_menu_destroy_create_account_page_a, 0x001d_ce20, 24);
    }

    #[test]
    fn t_001dcea0_lobbymenudestroyloginmethodpage() {
        boundary(lobby_menu_destroy_login_method_page_a, 0x001d_cea0, 24);
    }

    #[test]
    fn t_001dcfc8_lobbymenudestroydeletepersonapage() {
        boundary(lobby_menu_destroy_delete_persona_page_a, 0x001d_cfc8, 24);
    }

    #[test]
    fn t_001dd060_lobbymenudestroycreatepersonapage() {
        boundary(lobby_menu_destroy_create_persona_page_a, 0x001d_d060, 24);
    }

    #[test]
    fn t_001dd0c8_lobbymenudestroyselectpersonapage() {
        boundary(lobby_menu_destroy_select_persona_page_a, 0x001d_d0c8, 24);
    }

    #[test]
    fn t_001dd258_lobbymenudestroyselectroompage() {
        boundary(lobby_menu_destroy_select_room_page_a, 0x001d_d258, 24);
    }

    #[test]
    fn t_001dd2f0_lobbymenudestroyroomoccupantspage() {
        boundary(lobby_menu_destroy_room_occupants_page_a, 0x001d_d2f0, 24);
    }

    #[test]
    fn t_001dd398_lobbymenudestroychatpage() {
        boundary(lobby_menu_destroy_chat_page_a, 0x001d_d398, 24);
    }

    #[test]
    fn t_001dd440_lobbymenudestroychallengepage() {
        boundary(lobby_menu_destroy_challenge_page_a, 0x001d_d440, 24);
    }

    #[test]
    fn t_001dd4c0_lobbymenudestroyabortpage() {
        boundary(lobby_menu_destroy_abort_page_a, 0x001d_d4c0, 24);
    }
}
