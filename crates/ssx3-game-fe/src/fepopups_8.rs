//! n16 writer 8: the `FEUIInput` pad wrappers, the debug-menu launch helpers, the small
//! `cFEState*` constructors/destructors and stubs, `UISoundBase`/`UICustomBase`, and the
//! `OVScreen*` standings/finish overlays of the front end.
//!
//! Persistent guest layouts (the state and overlay objects, the input object) keep their addresses
//! and field offsets and are read and written through named offsets; every temporary is a Rust
//! local. Calls into code that is not typed here stay address bridges that prepare the registers
//! the old body prepared (whole 64-bit values where the old body forwarded a register
//! unchanged). Nothing here charges cycles, opens guest stack frames, or services kernel objects.
//! The places that need guest memory for a legacy callee's pointer argument
//! (`DebugMenu_StartMultiplayer`'s peer address, `OVScreenFreestyleStandings_OnActivate`'s two
//! animation names, `OVScreenFinishOv2_Init`) lend an owned value as a short scratch below the
//! stack pointer for one call and restore the stack pointer.
//!
//! `TYPED` is the installed set; the test-only `CANDIDATES` lists every authored adapter that has
//! a boundary test. `DebugMenu_Render` (float code over `FpuF32`, owned text for the track and the
//! address) and `OVScreenFreestyleStandings_Init` (owned names and numbers, lent to the
//! register-level text and show/hide calls) are typed too.

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::festates_6::fs_rider_characters;
use crate::ps2f::FpuF32;
use crate::ui_boundaries::str_hash_bytes;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::input::read_input;
use ssx3_game_base::race::{GameModule, ai_table_word, read_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};
use ssx3_game_sys::wprintf::{WArg, ustr_sprintf_ascii_units, ustr_sprintf_guest_format};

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

/// `addiu`: the sign-extended 32-bit address `base + field` as a register lane.
fn ptr(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

/// The address `gp + offset` (the game's global base is only read, never kept).
fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// Call guest code at `target`: a0..a3 are set from `args` (unlisted ones zero), arguments five
/// to eight go to t0..t3. Whole 64-bit register values are passed on unchanged.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// Like [`call`], but only the listed registers are set: every other argument register keeps the
/// word it holds (the caller's incoming `a2`/`a3`, or what the previous callee left there). The
/// old bodies that use this never touch those lanes before the call, so the callee sees the same
/// whole 64-bit words as in the old body; the audit decisions of this unit name the callees whose
/// reading of such a lane could not be excluded (`audit-decisions.tsv`, entries marked FIXED).
fn call_keep(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole(args))?.v0)
}

/// Lends `units` (NUL-terminated) in scratch below the stack pointer to one register-level callee.
fn lend_wide<T>(
    c: &mut Cpu,
    units: &[u16],
    f: impl FnOnce(&mut Cpu, u32) -> Result<T, Unwound>,
) -> Result<T, Unwound> {
    lend(c, (units.len() as u32 + 1) * 2 + 16, |c, buffer| {
        for (i, unit) in units.iter().enumerate() {
            c.sh(buffer + 2 * i as u32, u64::from(*unit));
        }
        c.sh(buffer + 2 * units.len() as u32, 0);
        f(c, buffer)
    })
}

/// Lend `text` (plus its NUL) as a scratch buffer to one guest call: an owned formatted name
/// whose consumer is register-level code that wants a pointer.
fn lend_narrow<T>(
    c: &mut Cpu,
    text: &[u8],
    f: impl FnOnce(&mut Cpu, u32) -> Result<T, Unwound>,
) -> Result<T, Unwound> {
    lend(c, text.len() as u32 + 1 + 16, |c, buffer| {
        for (i, byte) in text.iter().enumerate() {
            c.sb(buffer + i as u32, u64::from(*byte));
        }
        c.sb(buffer + text.len() as u32, 0);
        f(c, buffer)
    })
}

// Adapters: read the registers, run the typed function, write `v0` (where the old body leaves
// one) and return through the incoming `ra`.

// A typed function that makes calls and leaves the last callee's `v0` as it is.

// A typed function that makes calls and answers a whole 64-bit value in `v0`.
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

// Like `value_adapter!`, for functions that may return without writing `v0` at all.

// A leaf that reads or writes guest memory only and answers a whole 64-bit value in `v0`.

// A leaf that touches no guest memory: a pure function of its argument registers.
macro_rules! pure_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            $(let $arg = abi::arg64(c, $index);)*
            c.g[V0][0] = $native($($arg),*);
            abi::ret(c);
        }
    };
}

// A leaf that does nothing at all (not even `v0`).
macro_rules! stub_adapter {
    ($adapter:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            abi::ret(c);
        }
    };
}

// ---------------------------------------------------------------------------------------------
// Guest addresses and layouts.

/// The application object (`D_004A28A8`), read through `gp`.
const APPLICATION_GP: i32 = -0x848;
/// `cCommSystem*` (the network channel owner).
const COMM_GP: i32 = -0x238;
/// `cUsbKeyboard*`.
const USB_KEYBOARD_GP: i32 = 0x300;
/// `cVoipMan*`.
const VOIP_GP: i32 = 0x304;
/// The pending-action words the overlay screens set when their button is pressed.
const PENDING_ACTION_GP: i32 = -0x9f4;
const PENDING_ARGUMENT_GP: i32 = -0x9f0;
/// The `.lit4` step added to an overlay's timer each update (seconds per tick).
const TIMER_STEP_GP: i32 = -0x5788;

/// Application fields.
mod app {
    /// The loading-module word (zero: nothing is loading).
    pub const LOADING_MODULE: u32 = 0x4;
    /// The `BELibrary` pointer.
    pub const BACKEND: u32 = 0x78;
    /// The debug front end (its `+0x18` is the font).
    pub const DEBUG_FRONT_END: u32 = 0x80;
    /// The game-module owner (the overlay state manager lives behind it).
    pub const MODULE: u32 = 0x84;
    /// The per-port `InputBinding*` table.
    pub const BINDINGS: u32 = 0xb0;
    /// The game-mode manager (`cGameModeMan`).
    pub const MODE_MAN: u32 = 0xc0;
}

/// `FEUIInput` fields.
mod input {
    pub const PORT: u32 = 0x04;
    pub const VTABLE: u32 = 0x08;
    pub const USB_PRESENT: u32 = 0x0c;
    pub const USB_KEY: u32 = 0x10;
    pub const USB_CHAR: u32 = 0x14;
    pub const BINDING: u32 = 0x18;
}

/// `cUIState`/`cOVState` fields shared by the `OVScreen*` classes (`fe/ovstate.h`), and the two
/// members of the finish/standings overlays that follow them.
mod overlay {
    pub const VTABLE: u32 = 0x08;
    pub const HASH_NAME: u32 = 0x0c;
    pub const ENGINE: u32 = 0x10;
    pub const SCREEN: u32 = 0x40;
    pub const DONE_TRANSITION: u32 = 0x48;
    pub const ALLOW_PAUSE_MENU: u32 = 0x4c;
    pub const REMOVE_PDA: u32 = 0x54;
    /// The chat buffer (`" "`, copied as a halfword).
    pub const CHAT_BUFFER: u32 = 0x58;
    pub const OV_ID: u32 = 0x98;
    pub const ELAPSED_TIME: u32 = 0x9c;
    pub const CAN_CONTINUE: u32 = 0xa0;
}

const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_HUMAN_RIDER: u32 = 0x0014_6e98;
const BE_SET_GAME_MODE: u32 = 0x0014_5108;
const BE_SET_EVENT_TYPE: u32 = 0x0014_4df0;
const EVAL_BOOL: u32 = 0x0032_0c48;
const USB_GET_KEY: u32 = 0x0026_6ba8;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const STR_HASH: u32 = 0x0031_7670;
const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const UI_STATE_DTOR: u32 = 0x0039_e390;
const UI_STATE_ON_ACTIVATE: u32 = 0x0039_e4c0;
const NET_STATE_CTOR: u32 = 0x001a_8500;
const NET_STATE_DTOR: u32 = 0x001a_85d0;
const LOGIN_STATE_CTOR: u32 = 0x001b_ee30;
const LOGIN_STATE_DTOR: u32 = 0x001b_ee78;
const BX_STRING_DTOR: u32 = 0x0031_8260;
const GALLERY_V29: u32 = 0x001d_fac8;
const GALLERY_RELEASE_TEXTURES: u32 = 0x001d_00c0;
const UI_CREATE_SCREEN: u32 = 0x0039_7cc0;
const UI_START_THREAD: u32 = 0x0039_c870;
const UI_FIND_OBJECT: u32 = 0x0039_d860;
const UI_CLOSE_ALL: u32 = 0x0039_f840;
const OVERLAY_UPDATE: u32 = 0x0020_e900;
const OVERLAY_PLAY_ANIM: u32 = 0x0020_a6f0;
const REPLAY_SET_CONTROLLER: u32 = 0x0026_f898;
const MODULE_ADVANCE_STATE: u32 = 0x0023_1320;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_PLAY_FE_SOUND: u32 = 0x0029_4f78;
/// `NetConnStatus` (0x3f3cc0): `cCommSystem_GetLocalAddr` (0x256038) is `NetConnStatus("addr")`
/// with the answer stored when any bit above its low byte is set.
const NET_CONN_STATUS: u32 = 0x003f_3cc0;
const NET_CONN_STATUS_ADDR: u64 = u32::from_be_bytes(*b"addr") as u64;
const NET_CONN_STATUS_MASK: u64 = 0xffff_ffff_ffff_ff00;
const COMM_CREATE_CHANNEL: u32 = 0x0025_5bf8;
const COMM_UPDATE: u32 = 0x0025_5a20;
const COMM_IS_CONNECTED: u32 = 0x0025_5d50;
const GAME_COMM_CREATE: u32 = 0x0025_6bf8;
const VOIP_START: u32 = 0x0026_6d58;
const VOIP_ACTIVATE: u32 = 0x0026_6e30;
const TIMER_SERVICE_CALLBACKS: u32 = 0x003e_5928;
const THREAD_YIELD_TICKS: u32 = 0x003e_52b0;

// ---------------------------------------------------------------------------------------------
// FEUIInput: pad queries.

/// Whether `button` is active on the binding at `*(this + 0x18)`: `InputBinding_EvalBool(binding,
/// button)`. The old wrappers leave the callee's whole answer in `v0`. (Their `a2`/`a3`/`t0`..
/// `t3` are the caller's, left untouched and not read by the evaluator's first instruction
/// sequence; the argument audit settles those lanes.)
fn feui_input_eval(c: &mut Cpu, this: u64, button: u64) -> Result<u64, Unwound> {
    let binding = rd(c, this, input::BINDING);
    call(c, EVAL_BOOL, &[binding, button])
}

// Each wrapper asks for one button code of the pad (`FEUIInput_Is*`).
macro_rules! button_wrappers {
    ($(($native:ident, $adapter:ident, $code:expr)),* $(,)?) => {
        $(
            pub fn $native(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
                feui_input_eval(c, this, $code)
            }
            value_adapter!($adapter, $native, this = 0);
        )*
    };
}

pub mod button {
    pub const START: u64 = 0x70;
    pub const SELECT: u64 = 0x71;
    pub const ANY_FIRST: u64 = 0x72;
    pub const NEXT: u64 = 0x7a;
    pub const PREVIOUS: u64 = 0x7b;
    pub const OPTION: u64 = 0x7c;
    pub const MISC: u64 = 0x7d;
    pub const R_SHIFT1: u64 = 0x7e;
    pub const L_SHIFT1: u64 = 0x80;
    pub const L_SHIFT2: u64 = 0x81;
    pub const R_SHIFT1_HELD: u64 = 0x82;
    pub const R_SHIFT2_HELD: u64 = 0x83;
    pub const L_SHIFT1_HELD: u64 = 0x84;
    pub const L_SHIFT2_HELD: u64 = 0x85;
    pub const UP_HELD: u64 = 0x93;
    pub const DOWN_HELD: u64 = 0x94;
    pub const LEFT_HELD: u64 = 0x95;
    pub const RIGHT_HELD: u64 = 0x96;
    pub const NEXT_HELD: u64 = 0x97;
    pub const PREVIOUS_HELD: u64 = 0x98;
    pub const OPTION_HELD: u64 = 0x99;
    pub const MISC_HELD: u64 = 0x9a;
    pub const NEXT_RELEASED: u64 = 0x9b;
    pub const PREVIOUS_RELEASED: u64 = 0x9c;
    pub const OPTION_RELEASED: u64 = 0x9d;
    pub const MISC_RELEASED: u64 = 0x9e;
}

button_wrappers!(
    (feui_input_is_start, feui_input_is_start_a, button::START),
    (feui_input_is_select, feui_input_is_select_a, button::SELECT),
    (feui_input_is_next, feui_input_is_next_a, button::NEXT),
    (
        feui_input_is_previous,
        feui_input_is_previous_a,
        button::PREVIOUS
    ),
    (feui_input_is_option, feui_input_is_option_a, button::OPTION),
    (feui_input_is_misc, feui_input_is_misc_a, button::MISC),
    (
        feui_input_is_next_held,
        feui_input_is_next_held_a,
        button::NEXT_HELD
    ),
    (
        feui_input_is_previous_held,
        feui_input_is_previous_held_a,
        button::PREVIOUS_HELD
    ),
    (
        feui_input_is_option_held,
        feui_input_is_option_held_a,
        button::OPTION_HELD
    ),
    (
        feui_input_is_misc_held,
        feui_input_is_misc_held_a,
        button::MISC_HELD
    ),
    (
        feui_input_is_next_released,
        feui_input_is_next_released_a,
        button::NEXT_RELEASED
    ),
    (
        feui_input_is_previous_released,
        feui_input_is_previous_released_a,
        button::PREVIOUS_RELEASED
    ),
    (
        feui_input_is_option_released,
        feui_input_is_option_released_a,
        button::OPTION_RELEASED
    ),
    (
        feui_input_is_misc_released,
        feui_input_is_misc_released_a,
        button::MISC_RELEASED
    ),
    (
        feui_input_is_up_held,
        feui_input_is_up_held_a,
        button::UP_HELD
    ),
    (
        feui_input_is_down_held,
        feui_input_is_down_held_a,
        button::DOWN_HELD
    ),
    (
        feui_input_is_left_held,
        feui_input_is_left_held_a,
        button::LEFT_HELD
    ),
    (
        feui_input_is_right_held,
        feui_input_is_right_held_a,
        button::RIGHT_HELD
    ),
    (
        feui_input_is_r_shift1,
        feui_input_is_r_shift1_a,
        button::R_SHIFT1
    ),
    (
        feui_input_is_l_shift1,
        feui_input_is_l_shift1_a,
        button::L_SHIFT1
    ),
    (
        feui_input_is_l_shift2,
        feui_input_is_l_shift2_a,
        button::L_SHIFT2
    ),
    (
        feui_input_is_r_shift1_held,
        feui_input_is_r_shift1_held_a,
        button::R_SHIFT1_HELD
    ),
    (
        feui_input_is_r_shift2_held,
        feui_input_is_r_shift2_held_a,
        button::R_SHIFT2_HELD
    ),
    (
        feui_input_is_l_shift1_held,
        feui_input_is_l_shift1_held_a,
        button::L_SHIFT1_HELD
    ),
    (
        feui_input_is_l_shift2_held,
        feui_input_is_l_shift2_held_a,
        button::L_SHIFT2_HELD
    ),
);

/// The buttons `FEUIInput_IsAnyButton` polls, in the order the old body asks: the first
/// non-zero answer stops the scan.
const ANY_BUTTON: [u64; 16] = [
    button::ANY_FIRST,
    0x73,
    0x74,
    0x75,
    0x76,
    0x77,
    0x78,
    0x79,
    button::NEXT,
    button::PREVIOUS,
    button::MISC,
    button::OPTION,
    0x90,
    0x92,
    0x91,
    button::SELECT,
];

/// `FEUIInput_IsAnyButton(this)` (0x180300): 1 when any of the sixteen pad queries answers
/// non-zero (the whole 64-bit answer), else 0.
pub fn feui_input_is_any_button(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    for code in ANY_BUTTON {
        if feui_input_eval(c, this, code)? != 0 {
            return Ok(1);
        }
    }
    Ok(0)
}
pub fn feui_input_is_any_button_a(c: &mut Cpu) {
    adapt(c, feui_input_is_any_button_a_entry)
}

fn feui_input_is_any_button_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(feui_input_is_any_button(c, this)?))
}

/// `FEUIInput_SetPort(this, port)` (0x180478): remember the port byte and bind the port's
/// input binding (`application->bindings[port]`). The old body leaves the slot address in `v0`.
pub fn feui_input_set_port(c: &mut Cpu, this: u64, port: u64) -> u64 {
    let application = c.lw(global(c, APPLICATION_GP));
    let port = port & 0xff;
    let slot = ptr(application, (port as u32) << 2);
    let binding = rd(c, slot, app::BINDINGS);
    c.sb(at(this, input::PORT), port);
    wr(c, this, input::BINDING, binding);
    slot
}
pub fn feui_input_set_port_a(c: &mut Cpu) {
    adapt(c, feui_input_set_port_a_entry)
}

fn feui_input_set_port_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let port = a.d(1);
    Ok(Out::raw(feui_input_set_port(c, this, port)))
}

/// `FEUIInput_HasBinding(this)` (0x180498): whether the binding's pad has buttons (a connected
/// controller). The old compare is `sltu zero, count`: any non-zero count, negative ones included.
pub fn feui_input_has_binding(c: &mut Cpu, this: u64) -> u64 {
    let binding = rd(c, this, input::BINDING);
    if binding == 0 {
        return 0;
    }
    // The binding's pad (`cInput::Pad`, `+0`) has buttons.
    let pad = read_input(c, binding as u32, |i| i.pad);
    ssx3_game_input::pad::read(c, pad, |p| p.count != 0) as u64
}
pub fn feui_input_has_binding_a(c: &mut Cpu) {
    adapt(c, feui_input_has_binding_a_entry)
}

fn feui_input_has_binding_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(feui_input_has_binding(c, this)))
}

/// `FEUIInput_PollUsbKeyboard(this)` (0x1804b8): clear the key state, then ask the USB keyboard
/// for a key. `None`: no keyboard, `v0` untouched; `Some(1)`: the old body's `li v0, 1`.
pub fn feui_input_poll_usb_keyboard(c: &mut Cpu, this: u64) -> Result<Option<u64>, Unwound> {
    let keyboard = c.lw(global(c, USB_KEYBOARD_GP));
    wr(c, this, input::USB_PRESENT, 0);
    if keyboard == 0 {
        return Ok(None);
    }
    wr(c, this, input::USB_CHAR, 0);
    wr(c, this, input::USB_KEY, 0);
    let got = call(
        c,
        USB_GET_KEY,
        &[
            keyboard,
            0,
            ptr(this, input::USB_KEY),
            ptr(this, input::USB_CHAR),
        ],
    )?;
    if got != 0 {
        wr(c, this, input::USB_PRESENT, 1);
    }
    Ok(Some(1))
}
pub fn feui_input_poll_usb_keyboard_a(c: &mut Cpu) {
    adapt(c, feui_input_poll_usb_keyboard_a_entry)
}

fn feui_input_poll_usb_keyboard_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(feui_input_poll_usb_keyboard(c, this)?.map_or(Out::VOID, Out::raw))
}

/// The vtable the destructor leaves in `FEUIInput` (`this + 8`).
const FEUI_INPUT_VTABLE: u32 = 0x0047_0000 - 0x2458;

/// A destructor that writes its class vtable into `vtable_field` and, when bit 0 of `flags` is
/// set, frees the object (`__builtin_delete(this, 1)`: the masked flag word is the second
/// argument). `Some(vtable)`: the old body leaves the vtable constant in `v0` when nothing is
/// freed; `None`: `v0` holds the callee's answer.
fn reset_and_delete(
    c: &mut Cpu,
    this: u64,
    flags: u64,
    vtable_field: u32,
    vtable: u32,
) -> Result<Option<u64>, Unwound> {
    wr(c, this, vtable_field, vtable as u64);
    let free = flags & 1;
    if free == 0 {
        return Ok(Some(vtable as u64));
    }
    call(c, BUILTIN_DELETE, &[this, free])?;
    Ok(None)
}

/// `FEUIInput_dtor(this, flags)` (0x1dd530).
pub fn feui_input_dtor(c: &mut Cpu, this: u64, flags: u64) -> Result<Option<u64>, Unwound> {
    reset_and_delete(c, this, flags, input::VTABLE, FEUI_INPUT_VTABLE)
}
pub fn feui_input_dtor_a(c: &mut Cpu) {
    adapt(c, feui_input_dtor_a_entry)
}

fn feui_input_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(feui_input_dtor(c, this, flags)?.map_or(Out::VOID, Out::raw))
}

/// `FEUIInput_v41(this)` (0x1dd560): the USB keyboard's key-present word.
pub fn feui_input_v41(c: &mut Cpu, this: u64) -> u64 {
    rd(c, this, input::USB_PRESENT)
}
pub fn feui_input_v41_a(c: &mut Cpu) {
    adapt(c, feui_input_v41_a_entry)
}

fn feui_input_v41_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(feui_input_v41(c, this)))
}

/// `FEUIInput_v42(this)` (0x1dd568): the USB keyboard's key word.
pub fn feui_input_v42(c: &mut Cpu, this: u64) -> u64 {
    rd(c, this, input::USB_KEY)
}
pub fn feui_input_v42_a(c: &mut Cpu) {
    adapt(c, feui_input_v42_a_entry)
}

fn feui_input_v42_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(feui_input_v42(c, this)))
}

/// `FEUIInput_v43(this)` (0x1dd570): the USB keyboard's character word.
pub fn feui_input_v43(c: &mut Cpu, this: u64) -> u64 {
    rd(c, this, input::USB_CHAR)
}
pub fn feui_input_v43_a(c: &mut Cpu) {
    adapt(c, feui_input_v43_a_entry)
}

fn feui_input_v43_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(feui_input_v43(c, this)))
}

// ---------------------------------------------------------------------------------------------
// Debug menu: game mode and multiplayer launch.

/// `D_00535BC8`: the game settings block (event type byte `+0x48`, game mode byte `+0x49`, event
/// class byte `+0x4a`).
const GAME_SETTINGS: u32 = 0x0053_5bc8;
mod settings {
    pub const EVENT_TYPE: u32 = 0x48;
    pub const GAME_MODE: u32 = 0x49;
    pub const EVENT_CLASS: u32 = 0x4a;
}
/// The debug menu's per-mode setting array (`this + 0x8c38`, one word per mode).
const DEBUG_MODES: u32 = 0x8c38;

/// `DebugMenu_SetGameMode(this, index)` (0x17d008): store the event type under the game mode, tell the new-race
/// interface the game mode and the event type for `index`, then run the interface's slot-1
/// hook. The answer is the hook's.
pub fn debug_menu_set_game_mode(c: &mut Cpu, this: u64, index: u64) -> Result<u64, Unwound> {
    let application = c.lw(global(c, APPLICATION_GP));
    let backend = rd(c, application, app::BACKEND);
    let race = call(c, BE_GET_INTERFACE, &[backend, 0])?;
    let slot = c.lb(GAME_SETTINGS + settings::GAME_MODE);
    let modes = ptr(this, DEBUG_MODES);
    let value = c.lb(GAME_SETTINGS + settings::EVENT_TYPE);
    let stored = ptr(modes, (slot as u32) << 2);
    // The store sits in the delay slot of the first call.
    c.sw(stored as u32, value);
    call(c, BE_SET_GAME_MODE, &[race, index])?;
    let mode = rd(c, ptr(modes, (index as u32) << 2), 0);
    call(c, BE_SET_EVENT_TYPE, &[race, mode])?;
    let table = rd(c, race, 0xc);
    let delta = c.lh(at(table, 8));
    let target = c.lw(at(table, 0xc)) as u32;
    call(c, target, &[ptr(race, delta as u32)])
}
pub fn debug_menu_set_game_mode_a(c: &mut Cpu) {
    adapt(c, debug_menu_set_game_mode_a_entry)
}

fn debug_menu_set_game_mode_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(debug_menu_set_game_mode(c, this, index)?))
}

/// `D_00534B30`: the multiplayer debug configuration (`+8` host flag, `+0xc` port).
const MULTIPLAYER_CONFIG: u32 = 0x0053_4b30;
const MULTIPLAYER_HOST: u32 = 8;
const MULTIPLAYER_PORT: u32 = 0xc;
/// The two debug peers' address strings (12 bytes each) and the local address that picks one.
const PEER_ADDRESS_A: u32 = 0x0046_0000 - 0x2fe8;
const PEER_ADDRESS_B: u32 = 0x0046_0000 - 0x2fd8;
const LOCAL_ADDRESS_A: u64 = 0x0a0a_3519;

/// The local address word `cCommSystem_GetLocalAddr` (0x256038, typed in `ssx3-game-misc`, which
/// this crate cannot call) leaves in its out word: the `NetConnStatus("addr")` answer's low word
/// when the answer has any bit above its low byte, else zero. An owned value; the callee's
/// out pointer is gone.
pub(crate) fn local_address_value(c: &mut Cpu) -> Result<u64, Unwound> {
    call(c, NET_CONN_STATUS, &[NET_CONN_STATUS_ADDR])?;
    let status = c.g[V0][0];
    Ok(if status & NET_CONN_STATUS_MASK != 0 {
        sx(status as u32)
    } else {
        0
    })
}

/// `DebugMenu_StartMultiplayer()` (0x17d0a8): connect the debug multiplayer channel when the
/// debug configuration is on. `Some(0)`: the configuration is off (`v0` is the loaded zero);
/// `None`: `v0` is the last callee's. The local address is an owned value; the peer address
/// (copied from one of two constant strings) is lent to the channel constructor only.
pub fn debug_menu_start_multiplayer(c: &mut Cpu) -> Result<Option<u64>, Unwound> {
    let application = c.lw(global(c, APPLICATION_GP));
    let backend = rd(c, application, app::BACKEND);
    call(c, BE_GET_INTERFACE, &[backend, 7])?;
    if c.lw(MULTIPLAYER_CONFIG) == 0 {
        return Ok(Some(0));
    }
    let local_address = local_address_value(c)?;
    let source = if local_address == LOCAL_ADDRESS_A {
        PEER_ADDRESS_A
    } else {
        PEER_ADDRESS_B
    };
    let head = c.ld(source);
    let tail = c.lw(source + 8);
    let host = c.lw(MULTIPLAYER_CONFIG + MULTIPLAYER_HOST);
    let port = c.lhu(MULTIPLAYER_CONFIG + MULTIPLAYER_PORT);
    let comm = c.lw(global(c, COMM_GP));
    // The 12-byte peer address is lent to the one channel-constructor call.
    let channel = lend(c, 0x30, |c, peer| {
        c.sd(peer, head);
        c.sw(peer + 8, tail);
        call(
            c,
            COMM_CREATE_CHANNEL,
            &[comm, sx(peer), port, (host != 0) as u64],
        )
    })?;
    loop {
        let comm = c.lw(global(c, COMM_GP));
        if call(c, COMM_IS_CONNECTED, &[comm, channel])? != 0 {
            break;
        }
        let comm = c.lw(global(c, COMM_GP));
        call(c, COMM_UPDATE, &[comm])?;
        call(c, TIMER_SERVICE_CALLBACKS, &[0])?;
        call(c, THREAD_YIELD_TICKS, &[1])?;
    }
    let host = c.lw(MULTIPLAYER_CONFIG + MULTIPLAYER_HOST);
    call(c, GAME_COMM_CREATE, &[channel, host])?;
    let voip = c.lw(global(c, VOIP_GP));
    call(c, VOIP_START, &[voip, local_address])?;
    let voip = c.lw(global(c, VOIP_GP));
    call(c, VOIP_ACTIVATE, &[voip])?;
    Ok(None)
}

/// `DebugMenu_StartMultiplayer` takes no argument: the adapter ignores the registers.
pub fn debug_menu_start_multiplayer_a(c: &mut Cpu) {
    adapt(c, debug_menu_start_multiplayer_a_entry)
}

fn debug_menu_start_multiplayer_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(debug_menu_start_multiplayer(c)?.map_or(Out::VOID, Out::raw))
}

/// `DebugMenu_DispatchItemAction(_, mode, index)` (0x17d1b8): the action code of menu item
/// `index`: items 0, 4, 5 and 6 answer 0, items 1 to 3 answer 1 (the old jump table at
/// 0x45d040); an out-of-range item answers 4 when `mode == 2`, else 5.
pub fn debug_menu_dispatch_item_action(mode: u64, index: u64) -> u64 {
    const BY_ITEM: [u64; 7] = [0, 1, 1, 1, 0, 0, 0];
    if index < 7 {
        BY_ITEM[index as usize]
    } else if mode ^ 2 == 0 {
        4
    } else {
        5
    }
}
pure_adapter!(
    debug_menu_dispatch_item_action_a,
    debug_menu_dispatch_item_action,
    mode = 1,
    index = 2
);

// `DebugMenu_Render` (0x17c5f8): the debug front end's race-setup screen.

/// `DebugMenu_DrawBackground` (`cBackgroundMan_renderImage`): draws the open popup image.
const DEBUG_DRAW_BACKGROUND: u32 = 0x0017_ae00;
/// The font calls: `(font, string, f12 = x, f13 = y)` for the plain ones, `(font, format, args..,
/// f12, f13)` for the formatted ones.
const FONT_TEXT: u32 = 0x0039_1cb0;
const FONT_RIGHT_TEXT: u32 = 0x0039_2a60;
const FONT_CENTER_TEXT: u32 = 0x0039_2908;
const FONT_TEXT_F: u32 = 0x001d_c990;
const FONT_TEXT_F1: u32 = 0x001d_c9d0;
const FONT_CENTER_TEXT_F: u32 = 0x001d_ca40;
const FONT_RIGHT_TEXT_F: u32 = 0x001d_ca80;
/// The new-race interface getters (names are `char*`; the location is a record the strings sit in).
const RACE_EVENT_NAME: u32 = 0x0014_5340;
const RACE_PATH_NAME: u32 = 0x0014_5378;
const RACE_MODE_NAME: u32 = 0x0014_5398;
const RACE_LOCATION: u32 = 0x0014_4bc0;
const PLAYER_FIRST_TIME: u32 = 0x0014_5c38;
const PLAYER_CONTROLLER_MAPPING: u32 = 0x0014_7618;
const CHARACTER_NAME: u32 = 0x0014_ee28;
/// `gp`-relative words: the `bIsBamLocation` flag, the board-name table, the graphics manager and
/// the three colour constants (`0.7843`, `0.3922`, `0.9`).
const BAM_LOCATION_GP: i32 = -0x1f38;
const BOARD_NAMES_GP: i32 = -0x1e10;
const GRAPHICS_MANAGER_GP: i32 = -0x854;
const DEBUG_NORMAL_GP: i32 = -0x5b1c;
const DEBUG_DISABLED_GP: i32 = -0x5b18;
const DEBUG_PROMPT_GP: i32 = -0x5b14;
/// `cBENewRaceInterface_newRace.iNumberAI`.
const NUMBER_OF_AI: u32 = 0x0053_5c04;
/// The network mode names (five `char*`), `D_0045CFB8`.
const NETWORK_MODE_NAMES: u32 = 0x0045_cfb8;
/// The graphics manager's table whose slot 9 (`+0x48`/`+0x4c`) is `GetDTV`.
const GRAPHICS_DTV_TABLE: u32 = 0x10d8;
/// The strings of the screen.
const DEBUG_FMT_INT: u32 = 0x004a_12c0;
const DEBUG_FMT_STRING: u32 = 0x004a_12f0;
const DEBUG_FMT_TRACK: u32 = 0x004a_12c8;
const DEBUG_FMT_TRACK_BAM: u32 = 0x0045_cf08;
const DEBUG_FMT_ADDRESS: u32 = 0x0045_cf98;
const DEBUG_LABEL_PATH: u32 = 0x0045_cec0;
const DEBUG_LABEL_MODE: u32 = 0x0045_ced0;
const DEBUG_LABEL_EVENT: u32 = 0x0045_cee0;
const DEBUG_LABEL_FIRST_TIME: u32 = 0x0045_cef0;
const DEBUG_LABEL_TRACK: u32 = 0x004a_12d0;
const DEBUG_LABEL_CHARACTER: u32 = 0x0045_cf18;
const DEBUG_LABEL_CONTROL_MAP: u32 = 0x0045_cf28;
const DEBUG_LABEL_BOARD: u32 = 0x004a_12d8;
const DEBUG_LABEL_AI: u32 = 0x0045_cf38;
const DEBUG_LABEL_CALIBRATION: u32 = 0x0045_cf50;
const DEBUG_LABEL_HDTV: u32 = 0x004a_12e8;
const DEBUG_TEXT_DTV_ON: u32 = 0x0045_cf68;
const DEBUG_TEXT_DTV_OFF: u32 = 0x0045_cf78;
const DEBUG_LABEL_PLAYLIST: u32 = 0x0045_cf88;
const DEBUG_LABEL_NETWORK: u32 = 0x0045_cfd0;
const DEBUG_LABEL_LOBBY: u32 = 0x004a_1318;
const DEBUG_LABEL_REAL_FRONT_END: u32 = 0x0045_cfe0;
const DEBUG_LABEL_PRESS_START: u32 = 0x0045_cff0;
const DEBUG_LABEL_ANIMS: u32 = 0x0045_d008;
/// `+0x5c`-word table the playlist name is read from: `bxAudio() + playlist * 20 + 0x60a4`.
const PLAYLIST_RECORD_BASE: u32 = 0x60a4;
const PLAYLIST_RECORD_SIZE: u32 = 20;

/// `cDebugMenuScreen` fields.
mod debug_screen {
    /// The `cBackgroundMan` popup; its `miActiveImage` word is at `+8` of it.
    pub const POPUP: u32 = 0x8c10;
    pub const POPUP_ACTIVE_IMAGE: u32 = 8;
    pub const CURSOR: u32 = 0x8c1c;
    pub const BOARD: u32 = 0x8c24;
    pub const CALIBRATION: u32 = 0x8c30;
    pub const PLAYLIST: u32 = 0x8c34;
    pub const NETWORK_MODE: u32 = 0x8c44;
}

const FLOAT_ONE_BITS: u32 = 0x3f80_0000;

/// `font->setColor(colour)`: the four words are copied into the font.
fn debug_set_colour(c: &mut Cpu, font: u64, colour: &[u32; 4]) {
    with_font(c, font as u32, |f| {
        for (slot, word) in f.color.iter_mut().zip(colour) {
            *slot = f32::from_bits(*word);
        }
    });
}

/// A font call with its position in `f12`/`f13`.
fn debug_font_call(
    c: &mut Cpu,
    target: u32,
    args: &[u64],
    x: FpuF32,
    y: FpuF32,
) -> Result<u64, Unwound> {
    c.f[12] = x.0;
    c.f[13] = y.0;
    call(c, target, args)
}

/// The row colour: `on` when the cursor is on `row`, else `off`.
fn debug_row_colour(c: &mut Cpu, this: u64, row: u64, on: [u32; 4], off: [u32; 4]) -> [u32; 4] {
    if rd(c, this, debug_screen::CURSOR) == row {
        on
    } else {
        off
    }
}

/// A row's colour and its label at the left margin.
fn debug_label(
    c: &mut Cpu,
    font: u64,
    colour: &[u32; 4],
    label: u32,
    y: FpuF32,
) -> Result<(), Unwound> {
    debug_set_colour(c, font, colour);
    debug_font_call(c, FONT_TEXT, &[font, sx(label)], FpuF32::from_f32(60.0), y)?;
    Ok(())
}

/// `DebugMenu_Render(this)` (0x17c5f8): draw the race-setup screen, or the open popup image
/// instead. The answer is what the old body leaves in `v0`: the last callee's (the background
/// call, or the final `textf1`).
///
/// Every number is a Rust value in the old operation order (`FpuF32`): the line height is
/// `(float)MaxCharHeight * BaseScaleY` and `y` advances by it after each row; the three colours
/// (selected, normal, disabled) are words copied into the font before each row; the two text
/// buffers (the track name, the address) are owned and lent to the one font call that prints
/// each. The local address is the owned `local_address_value`. The old body copied the network
/// mode names (`D_0045CFB8`) into its frame and indexed the copy: the table is read in place,
/// the same for the five modes (an out-of-range mode read stack garbage there and reads the next
/// words of the table here; the boundary fixture keeps the mode in range).
pub fn debug_menu_render(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let popup = ptr(this, debug_screen::POPUP);
    if (rd(c, popup, debug_screen::POPUP_ACTIVE_IMAGE) as i64) >= 0 {
        return call(c, DEBUG_DRAW_BACKGROUND, &[popup]);
    }
    let application = c.lw(global(c, APPLICATION_GP));
    let debug_front_end = rd(c, application, app::DEBUG_FRONT_END);
    let font = rd(c, debug_front_end, 0x18);
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let race = call(c, BE_GET_INTERFACE, &[instance, 0])?;
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let character = call(c, BE_GET_INTERFACE, &[instance, 2])?;
    let application = c.lw(global(c, APPLICATION_GP));
    let backend = rd(c, application, app::BACKEND);
    let player = call(c, BE_GET_INTERFACE, &[backend, 1])?;

    // The font metrics (read before any font call) and `setScale(1, 1)`: the scale is the base.
    let (scale_x, scale_y, max_height) = read_font(c, font as u32, |f| {
        (
            FpuF32::from_f32(f.base_scale[0]),
            FpuF32::from_f32(f.base_scale[1]),
            f.max_char_height,
        )
    });
    let normal_level = FpuF32(c.lw(global(c, DEBUG_NORMAL_GP)) as u32);
    let disabled_level = FpuF32(c.lw(global(c, DEBUG_DISABLED_GP)) as u32);
    with_font(c, font as u32, |f| {
        f.scale = [scale_x.to_f32(), scale_y.to_f32()]
    });
    let line_height = FpuF32::from_i32(max_height) * scale_y;
    let select = [FLOAT_ONE_BITS, normal_level.0, 0, 0];
    let normal = [
        FLOAT_ONE_BITS,
        normal_level.0,
        normal_level.0,
        normal_level.0,
    ];
    let disabled = [
        FLOAT_ONE_BITS,
        disabled_level.0,
        disabled_level.0,
        disabled_level.0,
    ];
    let value_x = FpuF32::from_f32(580.0);
    let center_x = FpuF32::from_f32(320.0);
    let left_x = FpuF32::from_f32(60.0);
    let mut y = FpuF32::from_f32(20.0);

    // Game path, mode and event: the name getters' strings, right aligned.
    for (row, label, getter) in [
        (0, DEBUG_LABEL_PATH, RACE_PATH_NAME),
        (1, DEBUG_LABEL_MODE, RACE_MODE_NAME),
        (2, DEBUG_LABEL_EVENT, RACE_EVENT_NAME),
    ] {
        let colour = debug_row_colour(c, this, row, select, normal);
        debug_label(c, font, &colour, label, y)?;
        let name = call(c, getter, &[race])?;
        debug_font_call(c, FONT_RIGHT_TEXT, &[font, name], value_x, y)?;
        y = y + line_height;
    }
    // The first-time flag.
    let colour = debug_row_colour(c, this, 3, select, normal);
    debug_label(c, font, &colour, DEBUG_LABEL_FIRST_TIME, y)?;
    let first_time = call(c, PLAYER_FIRST_TIME, &[player, 0])?;
    debug_font_call(
        c,
        FONT_RIGHT_TEXT_F,
        &[font, sx(DEBUG_FMT_INT), first_time],
        value_x,
        y,
    )?;
    y = y + line_height;

    // The track: `a (b-c)` for a "bam" location, `a (b)` otherwise; the text is owned.
    let track = if c.lw(global(c, BAM_LOCATION_GP)) != 0 {
        let first = ptr(call(c, RACE_LOCATION, &[race])?, 4);
        let second = ptr(call(c, RACE_LOCATION, &[race])?, 0x44);
        let third = ptr(call(c, RACE_LOCATION, &[race])?, 0x34);
        sprintf_guest_format(
            c,
            DEBUG_FMT_TRACK_BAM,
            &[
                Arg::GuestStr(first as u32),
                Arg::GuestStr(second as u32),
                Arg::GuestStr(third as u32),
            ],
        )
    } else {
        let first = ptr(call(c, RACE_LOCATION, &[race])?, 0x34);
        let second = ptr(call(c, RACE_LOCATION, &[race])?, 0x34);
        sprintf_guest_format(
            c,
            DEBUG_FMT_TRACK,
            &[Arg::GuestStr(first as u32), Arg::GuestStr(second as u32)],
        )
    };
    let colour = debug_row_colour(c, this, 4, select, normal);
    debug_label(c, font, &colour, DEBUG_LABEL_TRACK, y)?;
    lend_narrow(c, &track, |c, buffer| {
        debug_font_call(c, FONT_RIGHT_TEXT, &[font, sx(buffer)], value_x, y)
    })?;
    y = y + line_height;

    // The character.
    let colour = debug_row_colour(c, this, 5, select, normal);
    debug_label(c, font, &colour, DEBUG_LABEL_CHARACTER, y)?;
    let name = call(c, CHARACTER_NAME, &[character, 0])?;
    debug_font_call(c, FONT_RIGHT_TEXT, &[font, name], value_x, y)?;
    y = y + line_height;

    // The controller mapping.
    let colour = debug_row_colour(c, this, 6, select, normal);
    debug_label(c, font, &colour, DEBUG_LABEL_CONTROL_MAP, y)?;
    let mapping = call(c, PLAYER_CONTROLLER_MAPPING, &[player, 0])?;
    debug_font_call(
        c,
        FONT_RIGHT_TEXT_F,
        &[font, sx(DEBUG_FMT_INT), mapping],
        value_x,
        y,
    )?;
    y = y + line_height;

    // The board: its name from the table.
    let colour = debug_row_colour(c, this, 7, select, normal);
    debug_label(c, font, &colour, DEBUG_LABEL_BOARD, y)?;
    let board = rd(c, this, debug_screen::BOARD);
    let board_name = c.lw(global(c, BOARD_NAMES_GP).wrapping_add((board as u32) << 2));
    debug_font_call(c, FONT_RIGHT_TEXT, &[font, board_name], value_x, y)?;
    y = y + line_height;

    // The number of AI riders.
    let colour = debug_row_colour(c, this, 8, select, normal);
    debug_label(c, font, &colour, DEBUG_LABEL_AI, y)?;
    let riders = c.lw(NUMBER_OF_AI);
    debug_font_call(
        c,
        FONT_RIGHT_TEXT_F,
        &[font, sx(DEBUG_FMT_INT), riders],
        value_x,
        y,
    )?;
    y = y + line_height;

    // The screen calibration.
    let colour = debug_row_colour(c, this, 9, select, normal);
    debug_label(c, font, &colour, DEBUG_LABEL_CALIBRATION, y)?;
    let calibration = rd(c, this, debug_screen::CALIBRATION);
    debug_font_call(
        c,
        FONT_RIGHT_TEXT_F,
        &[font, sx(DEBUG_FMT_INT), calibration],
        value_x,
        y,
    )?;
    y = y + line_height;

    // HDTV: the graphics manager's `GetDTV()` (slot 9 of its table at `+0x10d8`).
    let colour = debug_row_colour(c, this, 10, select, normal);
    debug_label(c, font, &colour, DEBUG_LABEL_HDTV, y)?;
    let graphics = c.lw(global(c, GRAPHICS_MANAGER_GP));
    let table = rd(c, graphics, GRAPHICS_DTV_TABLE);
    let delta = c.lh(at(table, 0x48));
    let target = c.lw(at(table, 0x4c)) as u32;
    // `GetDTV(this)` reads only its receiver (the old body leaves the manager in `a1`).
    let dtv = call(c, target, &[ptr(graphics, delta as u32)])?;
    let dtv_text = if dtv != 0 {
        DEBUG_TEXT_DTV_ON
    } else {
        DEBUG_TEXT_DTV_OFF
    };
    debug_font_call(
        c,
        FONT_RIGHT_TEXT_F,
        &[font, sx(DEBUG_FMT_STRING), sx(dtv_text)],
        value_x,
        y,
    )?;
    y = y + line_height;

    // The playlist: a record of the audio interface, `bxAudio() + playlist * 20 + 0x60a4`.
    let colour = debug_row_colour(c, this, 11, select, normal);
    debug_label(c, font, &colour, DEBUG_LABEL_PLAYLIST, y)?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let playlist = rd(c, this, debug_screen::PLAYLIST) as u32;
    let record = sx((audio as u32).wrapping_add(
        playlist
            .wrapping_mul(PLAYLIST_RECORD_SIZE)
            .wrapping_add(PLAYLIST_RECORD_BASE),
    ));
    debug_font_call(
        c,
        FONT_RIGHT_TEXT_F,
        &[font, sx(DEBUG_FMT_STRING), record],
        value_x,
        y,
    )?;
    y = y + line_height;

    // The network row: the local address as dotted text (an owned value; zero without a comm
    // system), dimmed when there is no comm system.
    let comm = c.lw(global(c, COMM_GP));
    let address = if comm != 0 {
        local_address_value(c)? as u32
    } else {
        0
    };
    let dotted = sprintf_guest_format(
        c,
        DEBUG_FMT_ADDRESS,
        &[
            Arg::Int(u64::from(address >> 24)),
            Arg::Int(u64::from((address >> 16) & 0xff)),
            Arg::Int(u64::from((address >> 8) & 0xff)),
            Arg::Int(u64::from(address & 0xff)),
        ],
    );
    let comm = c.lw(global(c, COMM_GP));
    let colour = if rd(c, this, debug_screen::CURSOR) == 12 {
        select
    } else if comm != 0 {
        normal
    } else {
        disabled
    };
    debug_set_colour(c, font, &colour);
    lend_narrow(c, &dotted, |c, buffer| {
        debug_font_call(
            c,
            FONT_TEXT_F,
            &[font, sx(DEBUG_LABEL_NETWORK), sx(buffer)],
            left_x,
            y,
        )
    })?;
    let mode = rd(c, this, debug_screen::NETWORK_MODE);
    let mode_name = c.lw(NETWORK_MODE_NAMES.wrapping_add((mode as u32) << 2));
    debug_font_call(
        c,
        FONT_RIGHT_TEXT_F,
        &[font, sx(DEBUG_FMT_STRING), mode_name],
        value_x,
        y,
    )?;
    y = y + line_height;
    y = y + FpuF32::from_f32(5.0);

    // The two buttons, centred: "Lobby" is dimmed unless selected, the front end is not.
    let colour = debug_row_colour(c, this, 13, select, disabled);
    debug_set_colour(c, font, &colour);
    debug_font_call(
        c,
        FONT_CENTER_TEXT_F,
        &[font, sx(DEBUG_LABEL_LOBBY)],
        center_x,
        y,
    )?;
    let colour = debug_row_colour(c, this, 14, select, normal);
    debug_set_colour(c, font, &colour);
    debug_font_call(
        c,
        FONT_CENTER_TEXT_F,
        &[font, sx(DEBUG_LABEL_REAL_FRONT_END)],
        center_x,
        y + line_height,
    )?;

    // The start prompt (while no module is loading), then the animation count.
    let application = c.lw(global(c, APPLICATION_GP));
    if rd(c, application, app::LOADING_MODULE) == 0 {
        let level = FpuF32(c.lw(global(c, DEBUG_PROMPT_GP)) as u32);
        debug_set_colour(c, font, &[FLOAT_ONE_BITS, level.0, level.0, 0]);
        debug_font_call(
            c,
            FONT_CENTER_TEXT,
            &[font, sx(DEBUG_LABEL_PRESS_START)],
            center_x,
            FpuF32::from_f32(420.0),
        )?;
    }
    let half = FpuF32::from_f32(0.5);
    debug_set_colour(c, font, &[FLOAT_ONE_BITS, half.0, half.0, half.0]);
    c.f[14] = half.0;
    c.f[15] = half.0;
    debug_font_call(
        c,
        FONT_TEXT_F1,
        &[font, sx(DEBUG_LABEL_ANIMS), 7],
        left_x,
        FpuF32::from_f32(420.0),
    )
}
pub fn debug_menu_render_a(c: &mut Cpu) {
    adapt(c, debug_menu_render_a_entry)
}

fn debug_menu_render_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(debug_menu_render(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// UISoundBase / UICustomBase: destructors and empty virtual methods.

/// `UISoundBase` keeps its vtable in the first word.
const UI_SOUND_BASE_VTABLE: u32 = 0x0047_0000 - 0x22a0;
/// `UICustomBase` keeps its vtable in the second word.
const UI_CUSTOM_BASE_VTABLE: u32 = 0x0047_0000 - 0x22d8;

/// `UISoundBase_dtor(this, flags)` (0x1e1048).
pub fn ui_sound_base_dtor(c: &mut Cpu, this: u64, flags: u64) -> Result<Option<u64>, Unwound> {
    reset_and_delete(c, this, flags, 0, UI_SOUND_BASE_VTABLE)
}
pub fn ui_sound_base_dtor_a(c: &mut Cpu) {
    adapt(c, ui_sound_base_dtor_a_entry)
}

fn ui_sound_base_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(ui_sound_base_dtor(c, this, flags)?.map_or(Out::VOID, Out::raw))
}

/// `UICustomBase_dtor(this, flags)` (0x1e10b8).
pub fn ui_custom_base_dtor(c: &mut Cpu, this: u64, flags: u64) -> Result<Option<u64>, Unwound> {
    reset_and_delete(c, this, flags, 4, UI_CUSTOM_BASE_VTABLE)
}
pub fn ui_custom_base_dtor_a(c: &mut Cpu) {
    adapt(c, ui_custom_base_dtor_a_entry)
}

fn ui_custom_base_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(ui_custom_base_dtor(c, this, flags)?.map_or(Out::VOID, Out::raw))
}

// The empty virtual methods return at once and leave every register (`v0` too) alone.
stub_adapter!(ui_sound_base_play_sound_a);
stub_adapter!(ui_sound_base_v03_a);
stub_adapter!(ui_sound_base_v04_a);
stub_adapter!(ui_custom_base_v02_a);

/// The virtual methods that answer 0 (`li v0, 0`).
fn answer_zero() -> u64 {
    0
}
pure_adapter!(ui_custom_base_v03_a, answer_zero);
pure_adapter!(ui_custom_base_create_state_a, answer_zero);
pure_adapter!(ui_custom_base_v05_a, answer_zero);
pure_adapter!(net_config_v29_a, answer_zero);
pure_adapter!(auth_dnas_error_v29_a, answer_zero);

/// The `TransitionOut` methods that answer 1 (`li v0, 1`: done).
fn answer_done() -> u64 {
    1
}
pure_adapter!(online_agreement_transition_out_a, answer_done);
pure_adapter!(net_create_room_popup_transition_out_a, answer_done);
pure_adapter!(auth_dnas_error_transition_out_a, answer_done);
pure_adapter!(net_news_transition_out_a, answer_done);
pure_adapter!(relogin_transition_out_a, answer_done);

stub_adapter!(net_config_v32_a);
stub_adapter!(auth_dnas_error_v32_a);

// ---------------------------------------------------------------------------------------------
// cFEState*: constructors and destructors of the popup/online/gallery states.

/// `cFEState` fields.
mod state {
    pub const VTABLE: u32 = 0x08;
    /// The `cBXString` members of `cFEStateNetCreateRoomPopup`.
    pub const ROOM_NAME: u32 = 0x6dc;
    pub const CHANNEL_NAME: u32 = 0x6e0;
    pub const PASSWORD: u32 = 0x6e4;
}

/// Global read by `cFEStateNetCreateRoomPopup_ctor_2`: the empty-string constant (`gp + 0xda0`).
const EMPTY_STRING_GP: i32 = 0xda0;

const RIDER_BIO_VTABLE: u32 = 0x0047_0000 - 0x4ea0;
const NET_CREATE_ROOM_VTABLE: u32 = 0x0047_0000 - 0x5918;
const GALLERY_POSTERS_VTABLE: u32 = 0x0047_0000 - 0x5db8;
const GALLERY_CHEAT_CHARS_VTABLE: u32 = 0x0047_0000 - 0x6538;
/// The shared gallery base vtable the gallery destructors write first, then the `UIState` one.
const GALLERY_BASE_VTABLE: u32 = 0x0047_0000 - 0x5c38;
const UI_STATE_VTABLE: u32 = 0x0047_0000 - 0x2f30;
const NET_CONFIG_VTABLE: u32 = 0x0047_0000 - 0x7500;
const AUTH_DNAS_ERROR_VTABLE: u32 = 0x0047_0000 - 0x7720;
const NET_NEWS_VTABLE: u32 = 0x0047_0000 - 0x7e98;
const RELOGIN_VTABLE: u32 = 0x0047_0000 - 0x7fb0;

/// A `UIState`-derived constructor: the base constructor with `a1 = 0`, then the vtable. The
/// object pointer comes back whole in `v0`.
fn ui_state_derived_ctor(c: &mut Cpu, this: u64, vtable: u32) -> Result<u64, Unwound> {
    call(c, UI_STATE_CTOR, &[this, 0])?;
    wr(c, this, state::VTABLE, vtable as u64);
    Ok(this)
}

/// A destructor that writes `vtable`, then runs the base destructor `base` with the caller's
/// flags (`a1` is the incoming flag word, whole). The old bodies set only `a0`/`a1`: `a2`/`a3`
/// are handed on as they are (the base destructors delete list items through virtual
/// destructors whose class family cannot be bounded: audit decisions 0039e390/001a85d0/001bee78
/// `a3`, FIXED).
fn vtable_then_base_dtor(
    c: &mut Cpu,
    this: u64,
    flags: u64,
    vtable: u32,
    base: u32,
) -> Result<(), Unwound> {
    wr(c, this, state::VTABLE, vtable as u64);
    call_keep(c, base, &[this, flags])?;
    Ok(())
}

/// `cFEStateRiderBio_ctor_2(this)` (0x1df380).
pub fn rider_bio_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    ui_state_derived_ctor(c, this, RIDER_BIO_VTABLE)
}
pub fn rider_bio_ctor_2_a(c: &mut Cpu) {
    adapt(c, rider_bio_ctor_2_a_entry)
}

fn rider_bio_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_bio_ctor_2(c, this)?))
}

/// `cFEStateRiderBio_dtor(this, flags)` (0x1df3b8).
pub fn rider_bio_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    vtable_then_base_dtor(c, this, flags, UI_STATE_VTABLE, UI_STATE_DTOR)
}
pub fn rider_bio_dtor_a(c: &mut Cpu) {
    adapt(c, rider_bio_dtor_a_entry)
}

fn rider_bio_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    rider_bio_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

/// `cFEStateNetCreateRoomPopup_ctor_2(this)` (0x1df828): the net-state base constructor, then
/// the vtable and the three string members (password, room name, channel name, in the old store
/// order) start as the shared empty-string word.
pub fn net_create_room_popup_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, NET_STATE_CTOR, &[this, 0, 0])?;
    let empty = c.lw(global(c, EMPTY_STRING_GP));
    wr(c, this, state::VTABLE, NET_CREATE_ROOM_VTABLE as u64);
    wr(c, this, state::PASSWORD, empty);
    wr(c, this, state::ROOM_NAME, empty);
    wr(c, this, state::CHANNEL_NAME, empty);
    Ok(this)
}
pub fn net_create_room_popup_ctor_2_a(c: &mut Cpu) {
    adapt(c, net_create_room_popup_ctor_2_a_entry)
}

fn net_create_room_popup_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(net_create_room_popup_ctor_2(c, this)?))
}

/// `cFEStateNetCreateRoomPopup_dtor(this, flags)` (0x1df878): destroy the three string members
/// (`cBXString_dtor(member, 2)`: password, channel name, room name), then the net-state base.
/// `a2`/`a3` are never set by the old body: they flow through the three string destructors to the
/// base destructor (audit decision 001a85d0 `a3`, FIXED).
pub fn net_create_room_popup_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, state::VTABLE, NET_CREATE_ROOM_VTABLE as u64);
    for member in [state::PASSWORD, state::CHANNEL_NAME, state::ROOM_NAME] {
        call_keep(c, BX_STRING_DTOR, &[ptr(this, member), 2])?;
    }
    call_keep(c, NET_STATE_DTOR, &[this, flags])?;
    Ok(())
}
pub fn net_create_room_popup_dtor_a(c: &mut Cpu) {
    adapt(c, net_create_room_popup_dtor_a_entry)
}

fn net_create_room_popup_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    net_create_room_popup_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

/// `cFEStateRewardGallery*_dtor(this, flags)`: the gallery base vtable, the gallery's own
/// `v29` hook (with the caller's flag word still in `a1`) and texture release, then the
/// `UIState` vtable and base destructor.
fn gallery_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, state::VTABLE, GALLERY_BASE_VTABLE as u64);
    // The old body sets only `a0` (and `a1` for the hook); `a1..a3` stay whatever the previous
    // callee left, and reach the base destructor (audit decision 0039e390 `a3`, FIXED).
    call_keep(c, GALLERY_V29, &[this, flags])?;
    call_keep(c, GALLERY_RELEASE_TEXTURES, &[this])?;
    vtable_then_base_dtor(c, this, flags, UI_STATE_VTABLE, UI_STATE_DTOR)
}

/// `cFEStateRewardGalleryPosters_ctor_2(this)` (0x1dfaf0).
pub fn reward_gallery_posters_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    ui_state_derived_ctor(c, this, GALLERY_POSTERS_VTABLE)
}
pub fn reward_gallery_posters_ctor_2_a(c: &mut Cpu) {
    adapt(c, reward_gallery_posters_ctor_2_a_entry)
}

fn reward_gallery_posters_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(reward_gallery_posters_ctor_2(c, this)?))
}

/// `cFEStateRewardGalleryPosters_dtor(this, flags)` (0x1dfb28).
pub fn reward_gallery_posters_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    gallery_dtor(c, this, flags)
}
pub fn reward_gallery_posters_dtor_a(c: &mut Cpu) {
    adapt(c, reward_gallery_posters_dtor_a_entry)
}

fn reward_gallery_posters_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    reward_gallery_posters_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

/// `cFEStateRewardGalleryCheatChars_ctor_2(this)` (0x1dff00).
pub fn reward_gallery_cheat_chars_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    ui_state_derived_ctor(c, this, GALLERY_CHEAT_CHARS_VTABLE)
}
pub fn reward_gallery_cheat_chars_ctor_2_a(c: &mut Cpu) {
    adapt(c, reward_gallery_cheat_chars_ctor_2_a_entry)
}

fn reward_gallery_cheat_chars_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(reward_gallery_cheat_chars_ctor_2(c, this)?))
}

/// `cFEStateRewardGalleryCheatChars_dtor(this, flags)` (0x1dff38).
pub fn reward_gallery_cheat_chars_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    gallery_dtor(c, this, flags)
}
pub fn reward_gallery_cheat_chars_dtor_a(c: &mut Cpu) {
    adapt(c, reward_gallery_cheat_chars_dtor_a_entry)
}

fn reward_gallery_cheat_chars_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    reward_gallery_cheat_chars_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

/// The gallery item accessors: the item list lives at `this + 0xa28` (one word per item).
const GALLERY_ITEMS: u32 = 0xa28;
/// Gallery item fields: the display name word, the price units, the type byte.
const GALLERY_ITEM_NAME: u32 = 0;
const GALLERY_ITEM_UNITS: u32 = 0xc;
const GALLERY_ITEM_KIND: u32 = 0xe;
/// Price per unit.
const GALLERY_UNIT_PRICE: u32 = 10;

/// `GetItemRecord(this, index)`: the item record pointer `this->items[index]`.
fn gallery_item_record(c: &mut Cpu, this: u64, index: u64) -> u64 {
    let slot = ptr(this, (index as u32) << 2);
    rd(c, slot, GALLERY_ITEMS)
}

/// `GetItemPrice(this, item)`: `units * 10` for a positive unit count; otherwise the (sign-
/// extended) unit halfword itself (the old compare is `blez`, and `v0` takes the halfword).
fn gallery_item_price(c: &mut Cpu, item: u64) -> u64 {
    let units = c.lh(at(item, GALLERY_ITEM_UNITS)) as i64;
    if units <= 0 {
        units as u64
    } else {
        sx((units as u32).wrapping_mul(GALLERY_UNIT_PRICE))
    }
}

/// `GetItemField0E(this, item)`: the item's type byte (sign-extended).
fn gallery_item_kind(c: &mut Cpu, item: u64) -> u64 {
    c.lb(at(item, GALLERY_ITEM_KIND))
}

/// `GetItemName(this, item)`: the item's name word.
fn gallery_item_name(c: &mut Cpu, item: u64) -> u64 {
    rd(c, item, GALLERY_ITEM_NAME)
}

pub fn reward_gallery_posters_get_item_record_a(c: &mut Cpu) {
    adapt(c, reward_gallery_posters_get_item_record_a_entry)
}

fn reward_gallery_posters_get_item_record_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(gallery_item_record(c, this, index)))
}

pub fn reward_gallery_posters_get_item_price_a(c: &mut Cpu) {
    adapt(c, reward_gallery_posters_get_item_price_a_entry)
}

fn reward_gallery_posters_get_item_price_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let item = a.d(1);
    Ok(Out::raw(gallery_item_price(c, item)))
}

pub fn reward_gallery_posters_get_item_field0e_a(c: &mut Cpu) {
    adapt(c, reward_gallery_posters_get_item_field0e_a_entry)
}

fn reward_gallery_posters_get_item_field0e_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let item = a.d(1);
    Ok(Out::raw(gallery_item_kind(c, item)))
}

pub fn reward_gallery_posters_get_item_name_a(c: &mut Cpu) {
    adapt(c, reward_gallery_posters_get_item_name_a_entry)
}

fn reward_gallery_posters_get_item_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let item = a.d(1);
    Ok(Out::raw(gallery_item_name(c, item)))
}

pub fn reward_gallery_cheat_chars_get_item_record_a(c: &mut Cpu) {
    adapt(c, reward_gallery_cheat_chars_get_item_record_a_entry)
}

fn reward_gallery_cheat_chars_get_item_record_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(gallery_item_record(c, this, index)))
}

pub fn reward_gallery_cheat_chars_get_item_price_a(c: &mut Cpu) {
    adapt(c, reward_gallery_cheat_chars_get_item_price_a_entry)
}

fn reward_gallery_cheat_chars_get_item_price_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let item = a.d(1);
    Ok(Out::raw(gallery_item_price(c, item)))
}

pub fn reward_gallery_cheat_chars_get_item_field0e_a(c: &mut Cpu) {
    adapt(c, reward_gallery_cheat_chars_get_item_field0e_a_entry)
}

fn reward_gallery_cheat_chars_get_item_field0e_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let item = a.d(1);
    Ok(Out::raw(gallery_item_kind(c, item)))
}

pub fn reward_gallery_cheat_chars_get_item_name_a(c: &mut Cpu) {
    adapt(c, reward_gallery_cheat_chars_get_item_name_a_entry)
}

fn reward_gallery_cheat_chars_get_item_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let item = a.d(1);
    Ok(Out::raw(gallery_item_name(c, item)))
}

/// `cFEStateNetConfig_ctor_2(this)` (0x1e0b28): the net-state base constructor, the vtable and
/// every member word cleared (in the old order: `0x6d0` first, the vtable, then the rest).
pub fn net_config_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, NET_STATE_CTOR, &[this, 0, 0])?;
    wr(c, this, 0x6d0, 0);
    wr(c, this, state::VTABLE, NET_CONFIG_VTABLE as u64);
    for field in [
        0x6d4, 0x6d8, 0x6dc, 0x6e4, 0x6e8, 0x6f0, 0x6f4, 0x6f8, 0x6fc, 0x700, 0x704, 0x710, 0x714,
        0x718,
    ] {
        wr(c, this, field, 0);
    }
    Ok(this)
}
pub fn net_config_ctor_2_a(c: &mut Cpu) {
    adapt(c, net_config_ctor_2_a_entry)
}

fn net_config_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(net_config_ctor_2(c, this)?))
}

/// `cFEStateAuthDNASError_ctor_2(this)` (0x1e0c30).
pub fn auth_dnas_error_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, NET_STATE_CTOR, &[this, 0, 0])?;
    wr(c, this, 0x6d0, 0);
    wr(c, this, state::VTABLE, AUTH_DNAS_ERROR_VTABLE as u64);
    wr(c, this, 0x6d4, 0);
    wr(c, this, 0x6d8, 0);
    Ok(this)
}
pub fn auth_dnas_error_ctor_2_a(c: &mut Cpu) {
    adapt(c, auth_dnas_error_ctor_2_a_entry)
}

fn auth_dnas_error_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(auth_dnas_error_ctor_2(c, this)?))
}

/// `cFEStateNetNews_dtor(this, flags)` (0x1e0ec8).
pub fn net_news_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    vtable_then_base_dtor(c, this, flags, NET_NEWS_VTABLE, NET_STATE_DTOR)
}
pub fn net_news_dtor_a(c: &mut Cpu) {
    adapt(c, net_news_dtor_a_entry)
}

fn net_news_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    net_news_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

/// `cFEStateRelogin_ctor_2(this)` (0x1e0ef8): the login-state constructor with `a1 = 0`.
pub fn relogin_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, LOGIN_STATE_CTOR, &[this, 0])?;
    wr(c, this, state::VTABLE, RELOGIN_VTABLE as u64);
    Ok(this)
}
pub fn relogin_ctor_2_a(c: &mut Cpu) {
    adapt(c, relogin_ctor_2_a_entry)
}

fn relogin_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(relogin_ctor_2(c, this)?))
}

/// `cFEStateRelogin_dtor(this, flags)` (0x1e0f30).
pub fn relogin_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    vtable_then_base_dtor(c, this, flags, RELOGIN_VTABLE, LOGIN_STATE_DTOR)
}
pub fn relogin_dtor_a(c: &mut Cpu) {
    adapt(c, relogin_dtor_a_entry)
}

fn relogin_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    relogin_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// OVScreen*: the freestyle-standings, finish and multiplayer-standings overlays.

/// The shared `cOVState` vtable (the destructors reset to it, the constructors install it
/// before the class's own).
const OVERLAY_VTABLE: u32 = 0x0047_0000 + 0x4e08;
const FREESTYLE_STANDINGS_VTABLE: u32 = 0x0047_0000 + 0x4088;
const FINISH_OV2_VTABLE: u32 = 0x0047_0000 + 0x3d28;
const MULTIPLAYER_STANDINGS_VTABLE: u32 = 0x0047_0000 + 0x3c50;
/// The one-character `" "` string the overlay constructors copy into the chat buffer.
const OVERLAY_SPACE: u32 = 0x004a_0000 + 0x2088;
/// `"finishov"`, the finish overlay's screen name (hashed into `mHashName` by its constructor).
const FINISH_OV_NAME: u32 = 0x0047_0000 - 0x1cc0;
/// `"overlayMenu"`: the widget the freestyle standings look up for input.
const OVERLAY_MENU_NAME: u32 = 0x0047_0000 - 0x1af0;
/// The screens the multiplayer standings overlay adds (`"109MultiplayerStandings"`, `"OV_darkblue"`).
const MULTIPLAYER_STANDINGS_SCREEN: u32 = 0x0047_0000 - 0x1640;
const OV_DARKBLUE_SCREEN: u32 = 0x0047_0000 - 0x1c88;
/// `OVScreenMultiplayerStandings_EmptyHook` (an empty function the old body still calls).
const MULTIPLAYER_STANDINGS_EMPTY_HOOK: u32 = 0x001e_8fc0;
/// The rider table the freestyle overlay reads (`+ rider * 4`).
const RIDER_PROGRESS: u32 = 0x0053_0000 + 0x6730;
/// `"rider_%d"`, `"run_%d.%d"` and the animation name the freestyle overlay plays.
const RIDER_NAME_FORMAT: u32 = 0x0047_0000 - 0x1be8;
const RUN_NAME_FORMAT: u32 = 0x0047_0000 - 0x1b00;
const PULSE_ANIMATION: u32 = 0x0047_0000 - 0x1b18;
/// The menu sound the freestyle overlay plays on activation.
const MENU_SOUND: u64 = 0xe;
/// The widget byte the freestyle overlay checks (`== 2`: the controller-pick widget).
const WIDGET_KIND: u32 = 0x95;
const WIDGET_KIND_PICK: u64 = 2;
const WIDGET_ACTION_ID: u32 = 0x18;

/// The `cOVState` constructor body the three overlay constructors share: the `cUIState`
/// constructor (whose second argument is the incoming engine and whose third lane is the
/// overlay id the old body leaves in `a2`), the id, the done-transition flag, the base vtable and
/// the pause/PDA flags.
fn overlay_ctor_base(c: &mut Cpu, this: u64, engine: u64, overlay_id: u64) -> Result<(), Unwound> {
    call(c, UI_STATE_CTOR, &[this, engine, overlay_id])?;
    wr(c, this, overlay::OV_ID, overlay_id);
    wr(c, this, overlay::DONE_TRANSITION, 0);
    wr(c, this, overlay::VTABLE, OVERLAY_VTABLE as u64);
    wr(c, this, overlay::ALLOW_PAUSE_MENU, 0);
    wr(c, this, overlay::REMOVE_PDA, 0);
    Ok(())
}

/// `OVScreenFreestyleStandings_ctor(this, engine, overlay_id)` (0x21cd08).
pub fn freestyle_standings_ctor(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    overlay_id: u64,
) -> Result<u64, Unwound> {
    overlay_ctor_base(c, this, engine, overlay_id)?;
    let space = c.lhu(OVERLAY_SPACE);
    wr(c, this, overlay::VTABLE, FREESTYLE_STANDINGS_VTABLE as u64);
    c.sh(at(this, overlay::CHAT_BUFFER), space);
    Ok(this)
}
pub fn freestyle_standings_ctor_a(c: &mut Cpu) {
    adapt(c, freestyle_standings_ctor_a_entry)
}

fn freestyle_standings_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    let overlay_id = a.d(2);
    Ok(Out::raw(freestyle_standings_ctor(
        c, this, engine, overlay_id,
    )?))
}

/// `OVScreenFinishOv2_ctor(this, engine, overlay_id)` (0x21cf60): the finish overlay arms
/// `mCanContinue`, installs its vtable and hashes its screen name into `mHashName`. The hash call
/// keeps the `li a1, 1` and `lui a2, 0x4a` lanes the old body leaves live there.
pub fn finish_ov2_ctor(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    overlay_id: u64,
) -> Result<u64, Unwound> {
    overlay_ctor_base(c, this, engine, overlay_id)?;
    let space = c.lhu(OVERLAY_SPACE);
    wr(c, this, overlay::CAN_CONTINUE, 1);
    c.sh(at(this, overlay::CHAT_BUFFER), space);
    wr(c, this, overlay::VTABLE, FINISH_OV2_VTABLE as u64);
    let name_hash = call(c, STR_HASH, &[sx(FINISH_OV_NAME), 1, 0x004a_0000])?;
    wr(c, this, overlay::HASH_NAME, name_hash);
    Ok(this)
}
pub fn finish_ov2_ctor_a(c: &mut Cpu) {
    adapt(c, finish_ov2_ctor_a_entry)
}

fn finish_ov2_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    let overlay_id = a.d(2);
    Ok(Out::raw(finish_ov2_ctor(c, this, engine, overlay_id)?))
}

/// `OVScreenMultiplayerStandings_ctor(this, engine, overlay_id)` (0x21d008).
pub fn multiplayer_standings_ctor(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    overlay_id: u64,
) -> Result<u64, Unwound> {
    overlay_ctor_base(c, this, engine, overlay_id)?;
    let space = c.lhu(OVERLAY_SPACE);
    wr(
        c,
        this,
        overlay::VTABLE,
        MULTIPLAYER_STANDINGS_VTABLE as u64,
    );
    c.sh(at(this, overlay::CHAT_BUFFER), space);
    Ok(this)
}
pub fn multiplayer_standings_ctor_a(c: &mut Cpu) {
    adapt(c, multiplayer_standings_ctor_a_entry)
}

fn multiplayer_standings_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    let overlay_id = a.d(2);
    Ok(Out::raw(multiplayer_standings_ctor(
        c, this, engine, overlay_id,
    )?))
}

/// The three overlay destructors: reset to the base `cOVState` vtable, then `UIState_dtor`.
fn overlay_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    vtable_then_base_dtor(c, this, flags, OVERLAY_VTABLE, UI_STATE_DTOR)
}

/// `OVScreenFreestyleStandings_dtor(this, flags)` (0x21cce0).
pub fn freestyle_standings_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    overlay_dtor(c, this, flags)
}
pub fn freestyle_standings_dtor_a(c: &mut Cpu) {
    adapt(c, freestyle_standings_dtor_a_entry)
}

fn freestyle_standings_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    freestyle_standings_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

/// `OVScreenFinishOv2_dtor(this, flags)` (0x21cf38).
pub fn finish_ov2_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    overlay_dtor(c, this, flags)
}
pub fn finish_ov2_dtor_a(c: &mut Cpu) {
    adapt(c, finish_ov2_dtor_a_entry)
}

fn finish_ov2_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    finish_ov2_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

/// `OVScreenMultiplayerStandings_dtor(this, flags)` (0x21cfe0).
pub fn multiplayer_standings_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    overlay_dtor(c, this, flags)
}
pub fn multiplayer_standings_dtor_a(c: &mut Cpu) {
    adapt(c, multiplayer_standings_dtor_a_entry)
}

fn multiplayer_standings_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    multiplayer_standings_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

/// Add the overlay's screen (`mpScreen`) and play its first frame: `UIEngine_CreateScreen(
/// engine, this, hash(name), 0)`, stored at `this + 0x40`, then `UIScreen_StartThread(screen, 0,
/// 0)` when a screen came back. The engine word is read before the hash call, as the old body did.
fn add_overlay_screen(c: &mut Cpu, this: u64, name: u32) -> Result<(), Unwound> {
    let engine = rd(c, this, overlay::ENGINE);
    let hash = call(c, STR_HASH, &[sx(name)])?;
    let screen = call(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, overlay::SCREEN, screen);
    if screen != 0 {
        call(c, UI_START_THREAD, &[screen, 0, 0])?;
    }
    Ok(())
}

/// `OVScreenMultiplayerStandings_Init(this)` (0x1e8f00): add the `109MultiplayerStandings` screen
/// (kept at `+0x40`) and start it, add the `OV_darkblue` backdrop screen the same way (its result
/// is not kept), run the empty hook and the `cOVStateOverlay_Init` base, then play menu sound `0xe`.
pub fn multiplayer_standings_init(c: &mut Cpu, this: u64) -> Flow {
    add_overlay_screen(c, this, MULTIPLAYER_STANDINGS_SCREEN)?;
    let engine = rd(c, this, overlay::ENGINE);
    let hash = call(c, STR_HASH, &[sx(OV_DARKBLUE_SCREEN)])?;
    let backdrop = call(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    if backdrop != 0 {
        call(c, UI_START_THREAD, &[backdrop, 0, 0])?;
    }
    call(c, MULTIPLAYER_STANDINGS_EMPTY_HOOK, &[this])?;
    call(c, OVERLAY_INIT, &[this])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_PLAY_FE_SOUND, &[audio, MENU_SOUND])?;
    Ok(())
}
pub fn multiplayer_standings_init_a(c: &mut Cpu) {
    adapt(c, multiplayer_standings_init_a_entry)
}

fn multiplayer_standings_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    multiplayer_standings_init(c, this)?;
    Ok(Out::VOID)
}

// `OVScreenMultiplayerStandings_EmptyHook` (0x1e8fc0): returns at once, `v0` untouched.
stub_adapter!(multiplayer_standings_empty_hook_a);

/// The overlays' button handler: no widget answers 5; a widget event other than 5 answers 1; a
/// press (event 5) records the pending action (1) and the widget's id for the overlay manager,
/// and answers 1.
fn overlay_widget_action(c: &mut Cpu, widget: u64, action: u64) -> u64 {
    if widget == 0 {
        return 5;
    }
    if action != 5 {
        return 1;
    }
    let id = rd(c, widget, WIDGET_ACTION_ID);
    c.sw(global(c, PENDING_ACTION_GP), 1);
    c.sw(global(c, PENDING_ARGUMENT_GP), id);
    1
}

/// `OVScreenFreestyleStandings_OnWidgetAction(this, widget, action)` (0x1e6640).
pub fn freestyle_standings_on_widget_action(c: &mut Cpu, widget: u64, action: u64) -> u64 {
    overlay_widget_action(c, widget, action)
}
pub fn freestyle_standings_on_widget_action_a(c: &mut Cpu) {
    adapt(c, freestyle_standings_on_widget_action_a_entry)
}

fn freestyle_standings_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    let action = a.d(2);
    Ok(Out::raw(freestyle_standings_on_widget_action(
        c, widget, action,
    )))
}

/// `OVScreenMultiplayerStandings_OnWidgetAction(this, widget, action)` (0x1e8fc8).
pub fn multiplayer_standings_on_widget_action(c: &mut Cpu, widget: u64, action: u64) -> u64 {
    overlay_widget_action(c, widget, action)
}
pub fn multiplayer_standings_on_widget_action_a(c: &mut Cpu) {
    adapt(c, multiplayer_standings_on_widget_action_a_entry)
}

fn multiplayer_standings_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    let action = a.d(2);
    Ok(Out::raw(multiplayer_standings_on_widget_action(
        c, widget, action,
    )))
}

/// `OVScreenFreestyleStandings_OnWidgetNotify(this, widget, key)` (0x1e6630): 0x101 for key 6
/// (compared whole), else 0.
pub fn freestyle_standings_on_widget_notify(key: u64) -> u64 {
    if key == 6 { 0x101 } else { 0 }
}
pure_adapter!(
    freestyle_standings_on_widget_notify_a,
    freestyle_standings_on_widget_notify,
    key = 2
);

/// `OVScreenFreestyleStandings_Update(this)` (0x1e64a8): the overlay base update.
pub fn freestyle_standings_update(c: &mut Cpu, this: u64) -> Flow {
    // The old body is `jal 0x20e900` with nothing set: `a1..a3` are the caller's, whole (audit
    // decision 0020e900 `a3`, FIXED).
    call_keep(c, OVERLAY_UPDATE, &[this])?;
    Ok(())
}
pub fn freestyle_standings_update_a(c: &mut Cpu) {
    adapt(c, freestyle_standings_update_a_entry)
}

fn freestyle_standings_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    freestyle_standings_update(c, this)?;
    Ok(Out::VOID)
}

/// `OVScreenFreestyleStandings_HandleInput(this, event)` (0x1e65b8): when the `overlayMenu`
/// widget exists and is the controller-pick kind (byte `+0x95 == 2`), tell the replay which
/// controller (`event->port`, byte `+4`) pressed. The answer is always 0. The hash call keeps the
/// caller's `event` in `a1`, as the old body did.
pub fn freestyle_standings_handle_input(
    c: &mut Cpu,
    this: u64,
    event: u64,
) -> Result<u64, Unwound> {
    let name = call(c, STR_HASH, &[sx(OVERLAY_MENU_NAME), event])?;
    let screen = rd(c, this, overlay::SCREEN);
    let widget = call(c, UI_FIND_OBJECT, &[screen, name])?;
    if widget != 0 && c.lbu(at(widget, WIDGET_KIND)) == WIDGET_KIND_PICK {
        let application = c.lw(global(c, APPLICATION_GP));
        let controller = c.lbu(at(event, 4));
        let module = rd(c, application, app::MODULE);
        let target = sx(c.read_object::<GameModule, _>(module as u32, |g| g.replay));
        call(c, REPLAY_SET_CONTROLLER, &[target, controller])?;
    }
    Ok(0)
}
pub fn freestyle_standings_handle_input_a(c: &mut Cpu) {
    adapt(c, freestyle_standings_handle_input_a_entry)
}

fn freestyle_standings_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    Ok(Out::raw(freestyle_standings_handle_input(c, this, event)?))
}

/// `OVScreenFreestyleStandings_OnActivate(this)` (0x1e64c8): play the rider and run animations
/// of the current heat, then the menu sound. The two animation names (`rider_%d`, `run_%d.%d`)
/// are owned text, lent to the play calls.
pub fn freestyle_standings_on_activate(c: &mut Cpu, this: u64) -> Flow {
    call(c, UI_STATE_ON_ACTIVATE, &[this])?;
    let application = c.lw(global(c, APPLICATION_GP));
    let manager = rd(c, application, app::MODE_MAN) as u32;
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[instance, 1])?;
    let current = read_game_mode_man(c, manager, |m| sx(m.heat_num as u32));
    let rider = call(c, BE_GET_HUMAN_RIDER, &[interface, 0])?;
    let progress = c.lw(ptr(sx(RIDER_PROGRESS), (rider as u32) << 2) as u32);
    // `slt`: the next heat number, capped at 6.
    let next = sx((progress as u32).wrapping_add(1));
    let heat = if (next as i64) < 7 { next } else { 6 };
    // The animation names are owned formatted text, lent to each play call (the formatter is the
    // owned `sprintf`, not a guest call writing a private frame buffer).
    let rider_name = sprintf_guest_format(c, RIDER_NAME_FORMAT, &[Arg::Int(heat)]);
    lend_narrow(c, &rider_name, |c, buffer| {
        call(
            c,
            OVERLAY_PLAY_ANIM,
            &[this, sx(buffer), sx(PULSE_ANIMATION)],
        )
    })?;
    let run_name = sprintf_guest_format(c, RUN_NAME_FORMAT, &[Arg::Int(current), Arg::Int(heat)]);
    lend_narrow(c, &run_name, |c, buffer| {
        call(
            c,
            OVERLAY_PLAY_ANIM,
            &[this, sx(buffer), sx(PULSE_ANIMATION)],
        )
    })?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_PLAY_FE_SOUND, &[audio, MENU_SOUND])?;
    Ok(())
}
pub fn freestyle_standings_on_activate_a(c: &mut Cpu) {
    adapt(c, freestyle_standings_on_activate_a_entry)
}

fn freestyle_standings_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    freestyle_standings_on_activate(c, this)?;
    Ok(Out::VOID)
}

/// `OVScreenFinishOv2_Update(this)` (0x1e87b8): advance the shown time by one step; once the
/// overlay may continue (`mCanContinue`) and the time passed the limit (3 s, or 1 s for a rider
/// whose flag word at `+0x480` is set) close the overlay chain and advance the game module.
/// `v0` is what the old body leaves: the loaded zero (not armed), the application pointer (not
/// yet), or the last callee's answer.
pub fn finish_ov2_update(c: &mut Cpu, this: u64) -> Result<Option<u64>, Unwound> {
    // `a2`/`a3` are never set by the old body: the caller's words flow through every call below
    // (audit decision 0020e900 `a3`, FIXED; the lanes the last callee leaves are the old ones).
    let instance = call_keep(c, BE_GET_INSTANCE, &[this])?;
    let interface = call_keep(c, BE_GET_INTERFACE, &[instance, 1])?;
    let rider = call_keep(c, BE_GET_HUMAN_RIDER, &[interface, 0])?;
    let application = c.lw(global(c, APPLICATION_GP));
    let module = rd(c, application, app::MODULE);
    let ai = c.read_object::<GameModule, _>(module as u32, |g| g.ai);
    let object = sx(ai_table_word(c, ai, rider as u32));
    let limit = if read_rider(c, object as u32, |r| r.did_not_finish) == 0 {
        FpuF32::from_f32(3.0)
    } else {
        FpuF32::from_f32(1.0)
    };
    // `a1` is the application pointer the old body loaded for the module access above (0x1e87f0).
    call_keep(c, OVERLAY_UPDATE, &[this, application])?;
    let elapsed = FpuF32(rd(c, this, overlay::ELAPSED_TIME) as u32);
    let step = FpuF32(c.lw(global(c, TIMER_STEP_GP)) as u32);
    let can_continue = rd(c, this, overlay::CAN_CONTINUE);
    let elapsed = elapsed + step;
    wr(c, this, overlay::ELAPSED_TIME, elapsed.0 as u64);
    if can_continue == 0 {
        return Ok(Some(0));
    }
    let application = c.lw(global(c, APPLICATION_GP));
    if !limit.le(elapsed) {
        return Ok(Some(application));
    }
    let module = rd(c, application, app::MODULE);
    let overlays = sx(c.read_object::<GameModule, _>(module as u32, |g| g.ui_engine));
    call_keep(c, UI_CLOSE_ALL, &[ptr(overlays, 0x18)])?;
    let application = c.lw(global(c, APPLICATION_GP));
    let module = rd(c, application, app::MODULE);
    Ok(Some(call_keep(c, MODULE_ADVANCE_STATE, &[module])?))
}
pub fn finish_ov2_update_a(c: &mut Cpu) {
    adapt(c, finish_ov2_update_a_entry)
}

fn finish_ov2_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(finish_ov2_update(c, this)?.map_or(Out::VOID, Out::raw))
}

/// `OVScreenFinishOv2_OnWidgetAction(this, widget, action)` (0x1e8880): a press (action 5) on a
/// widget, once the overlay may continue, closes the overlay chain and advances the game module.
/// `v0` is what the old body leaves: untouched (no widget), 5 (other action), the application
/// pointer (not armed), or the last callee's answer. The close call keeps the incoming widget and
/// action in `a1`/`a2`.
pub fn finish_ov2_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> Result<Option<u64>, Unwound> {
    if widget == 0 {
        return Ok(None);
    }
    if action != 5 {
        return Ok(Some(5));
    }
    let can_continue = rd(c, this, overlay::CAN_CONTINUE);
    let application = c.lw(global(c, APPLICATION_GP));
    if can_continue == 0 {
        return Ok(Some(application));
    }
    let module = rd(c, application, app::MODULE);
    let overlays = sx(c.read_object::<GameModule, _>(module as u32, |g| g.ui_engine));
    // `a3` is never set by the old body: the incoming word reaches the close call, and the lanes
    // the close call leaves reach the advance call (which sets only `a0`).
    call_keep(c, UI_CLOSE_ALL, &[ptr(overlays, 0x18), widget, action])?;
    Ok(Some(call_keep(c, MODULE_ADVANCE_STATE, &[module])?))
}
pub fn finish_ov2_on_widget_action_a(c: &mut Cpu) {
    adapt(c, finish_ov2_on_widget_action_a_entry)
}

fn finish_ov2_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(finish_ov2_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

/// `OVScreenFinishOv2_OnEvent(this, event)` (0x1e88f0): event 0 clears `mCanContinue`, event 1
/// sets it (to the event value); anything else changes nothing. The answer is always 0.
pub fn finish_ov2_on_event(c: &mut Cpu, this: u64, event: u64) -> u64 {
    match event {
        0 => wr(c, this, overlay::CAN_CONTINUE, 0),
        1 => wr(c, this, overlay::CAN_CONTINUE, event),
        _ => {}
    }
    0
}
pub fn finish_ov2_on_event_a(c: &mut Cpu) {
    adapt(c, finish_ov2_on_event_a_entry)
}

fn finish_ov2_on_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    Ok(Out::raw(finish_ov2_on_event(c, this, event)))
}

/// The finish overlay's object and string constants (`fe/ovstateeventresults.h`).
const OVERLAY_INIT: u32 = 0x0020_a380;
const UI_HIDE_OBJECT: u32 = 0x0039_e8b8;
const UI_SHOW_OBJECT: u32 = 0x0039_e948;
const UI_TEXT_SET_WIDE: u32 = 0x003a_0e90;
/// `"Menu0000"`, the four run banners (`"firstrun"`, `"secondrun"`, `"thirdrun"`, `"finalrun"`),
/// the medals (`"platinum"`, `"gold"`, `"silver"`, `"bronze"`), `"place%d"`, `"place6"`, the
/// score text (`"pointstotal"`, its localisation key `"kT_OVRCMNPointstotal"`), `"new_record"`,
/// `"screendata"` and `"3D Ov"`.
const MENU_NAME: u32 = 0x0047_0000 - 0x17e8;
const RUN_FIRST: u32 = 0x0047_0000 - 0x17d8;
const RUN_SECOND: u32 = 0x0047_0000 - 0x17c8;
const RUN_THIRD: u32 = 0x0047_0000 - 0x17b8;
const RUN_FINAL: u32 = 0x0047_0000 - 0x17a8;
const MEDAL_PLATINUM: u32 = 0x0047_0000 - 0x1860;
const MEDAL_GOLD: u32 = 0x004a_0000 + 0x2180;
const MEDAL_SILVER: u32 = 0x004a_0000 + 0x2188;
const MEDAL_BRONZE: u32 = 0x004a_0000 + 0x2190;
const PLACE_FORMAT: u32 = 0x004a_0000 + 0x2198;
const PLACE_SIX: u32 = 0x004a_0000 + 0x21a8;
const POINTS_TOTAL: u32 = 0x0047_0000 - 0x1798;
const POINTS_KEY: u32 = 0x0047_0000 - 0x1768;
const NEW_RECORD: u32 = 0x0047_0000 - 0x1788;
const SCREEN_DATA: u32 = 0x0047_0000 - 0x1778;
const THREE_D_OVERLAY: u32 = 0x004a_0000 + 0x21a0;
/// The per-rider score table (`+ rider * 4`).
const RIDER_SCORE: u32 = 0x0053_0000 + 0x6640;
/// The word the platinum medal visibility is mirrored into (`gp - 0xfb4`).
const PLATINUM_SHOWN_GP: i32 = -0xfb4;
/// The `UIObject` flag word.
const WIDGET_FLAGS: u32 = 0x90;
const WIDGET_FLAG_BIT3: u64 = 8;
/// The back-end interface indices the finish overlay asks for.
const INTERFACE_RACE_RESULT: u64 = 1;
const INTERFACE_SCORES: u64 = 8;
const INTERFACE_MEDALS: u64 = 0xd;

/// `UIObject->setVisible(visible)`: the slot at `{delta @ table + 0x48, fn @ table + 0x4c}` of the
/// object's table at `+8` (`this = object + delta`).
fn set_visible(c: &mut Cpu, object: u64, visible: u64) -> Result<u64, Unwound> {
    let table = rd(c, object, 8);
    let delta = c.lh(at(table, 0x48));
    let target = c.lw(at(table, 0x4c)) as u32;
    call(c, target, &[ptr(object, delta as u32), visible])
}

/// `BELibrary_GetInterface(BELibrary_GetInstance(), index)`.
fn backend_interface(c: &mut Cpu, index: u64) -> Result<u64, Unwound> {
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[instance, index])
}

/// `UIState_ShowObject` / `UIState_HideObject(this, name)`.
fn show_or_hide(c: &mut Cpu, this: u64, show: bool, name: u32) -> Result<(), Unwound> {
    let target = if show { UI_SHOW_OBJECT } else { UI_HIDE_OBJECT };
    call(c, target, &[this, sx(name)])?;
    Ok(())
}

/// `OVScreenFinishOv2_Init(this)` (0x1e8200): add the finish screen, run the overlay base init,
/// clear the shown time, flag the menu object, then lay out the result screen: the run banner of
/// the current run (unless the event type is 6), the medals by the player's place, the six place
/// markers (visible only for the current one), the score text, the record marker and, for some
/// events, hide the data objects. Ends with menu sound `0xe`.
///
/// The place names (`sprintf`, `StrHash`) and the score text (`UStr_Copy`, `UStr_Sprintf`) are
/// owned Rust values; the score text is lent to the still register-level `UIText_SetWideString`.
pub fn finish_ov2_init(c: &mut Cpu, this: u64) -> Flow {
    add_overlay_screen(c, this, FINISH_OV_NAME)?;
    call(c, OVERLAY_INIT, &[this])?;
    wr(c, this, overlay::ELAPSED_TIME, 0);
    let name = call(c, STR_HASH, &[sx(MENU_NAME)])?;
    let screen = rd(c, this, overlay::SCREEN);
    let menu = call(c, UI_FIND_OBJECT, &[screen, name])?;
    if menu != 0 {
        let flags = rd(c, menu, WIDGET_FLAGS) | WIDGET_FLAG_BIT3;
        wr(c, menu, WIDGET_FLAGS, flags);
    }
    backend_interface(c, 0)?;
    let race_result = backend_interface(c, INTERFACE_RACE_RESULT)?;
    let scores = backend_interface(c, INTERFACE_SCORES)?;
    let medals = backend_interface(c, INTERFACE_MEDALS)?;
    let application = c.lw(global(c, APPLICATION_GP));
    let mode_man = rd(c, application, app::MODE_MAN) as u32;
    let event_type = c.lb(GAME_SETTINGS + settings::EVENT_TYPE);
    for banner in [RUN_FIRST, RUN_SECOND, RUN_THIRD, RUN_FINAL] {
        show_or_hide(c, this, false, banner)?;
    }
    let run = read_game_mode_man(c, mode_man, |m| sx(m.heat_num as u32));
    if event_type != 6 {
        // Run 2: second banner; below 3 (not negative): the first; run 3: the final one.
        let banner = if run == 2 {
            Some(RUN_SECOND)
        } else if (run as i64) < 3 {
            if (run as i64) < 0 {
                None
            } else {
                Some(RUN_FIRST)
            }
        } else if run == 3 {
            Some(RUN_FINAL)
        } else {
            None
        };
        if let Some(banner) = banner {
            show_or_hide(c, this, true, banner)?;
        }
    }
    let rider = call(c, BE_GET_HUMAN_RIDER, &[race_result, 0])?;
    let place = rd(c, medals, 0x14);
    let progress = c.lw(ptr(sx(RIDER_PROGRESS), (rider as u32) << 2) as u32);
    // Platinum: no place, and the last run or an event class 4/5.
    let platinum = place == 0
        && (run == 3 || {
            let class = c.lb(GAME_SETTINGS + settings::EVENT_CLASS);
            class == 4 || class == 5
        });
    c.sw(global(c, PLATINUM_SHOWN_GP), platinum as u64);
    show_or_hide(c, this, platinum, MEDAL_PLATINUM)?;
    // Gold, silver and bronze: the player's place (1, 2, 3, re-read after every call), and the
    // last run or event class 5.
    for (medal_place, medal) in [(1, MEDAL_GOLD), (2, MEDAL_SILVER), (3, MEDAL_BRONZE)] {
        let place = rd(c, medals, 0x14);
        let shown =
            place == medal_place && (run == 3 || c.lb(GAME_SETTINGS + settings::EVENT_CLASS) == 5);
        show_or_hide(c, this, shown, medal)?;
    }
    let rider4 = sx((rider as u32) << 2);
    let ranked = progress < 6;
    let current = sx((progress as u32).wrapping_add(1));
    for marker in 1..7u64 {
        let narrow = sprintf_guest_format(c, PLACE_FORMAT, &[Arg::Int(marker)]);
        let name = sx(str_hash_bytes(&narrow));
        let screen = rd(c, this, overlay::SCREEN);
        let object = call(c, UI_FIND_OBJECT, &[screen, name])?;
        set_visible(c, object, 0)?;
        if marker == current {
            set_visible(c, object, 1)?;
        }
    }
    if !ranked {
        show_or_hide(c, this, true, PLACE_SIX)?;
    }
    let name = call(c, STR_HASH, &[sx(POINTS_TOTAL)])?;
    let screen = rd(c, this, overlay::SCREEN);
    let points = call(c, UI_FIND_OBJECT, &[screen, name])?;
    let application = c.lw(global(c, APPLICATION_GP));
    let manager = rd(c, application, 0x8c);
    let table = rd(c, manager, 4);
    let delta = c.lh(at(table, 0x20));
    let receiver = ptr(manager, delta as u32);
    let key = call(c, STR_HASH, &[sx(POINTS_KEY)])?;
    let method = c.lw(at(table, 0x24)) as u32;
    let text = call(c, method, &[receiver, key])?;
    let score = rd(c, ptr(sx(RIDER_SCORE), rider4 as u32), 0);
    // The localised format is read where the method left it (the old `UStr_Copy` into a stack
    // buffer is an internal copy); the formatted text is an owned value, lent to the setter.
    let units = ustr_sprintf_guest_format(c, text as u32, &[WArg::Int(score as u32)]);
    lend_wide(c, &units, |c, buffer| {
        call(c, UI_TEXT_SET_WIDE, &[points, sx(buffer)])
    })?;
    let name = call(c, STR_HASH, &[sx(NEW_RECORD)])?;
    let screen = rd(c, this, overlay::SCREEN);
    let record = call(c, UI_FIND_OBJECT, &[screen, name])?;
    // Visible unless both score words are negative.
    let visible = if (rd(c, scores, 0x18) as i64) >= 0 || (rd(c, scores, 0x1c) as i64) >= 0 {
        1
    } else {
        0
    };
    set_visible(c, record, visible)?;
    let application = c.lw(global(c, APPLICATION_GP));
    let module = rd(c, application, app::MODULE);
    let game_mode = c.lb(GAME_SETTINGS + settings::GAME_MODE);
    let ai = c.read_object::<GameModule, _>(module as u32, |g| g.ai);
    let object = sx(ai_table_word(c, ai, rider as u32));
    let hide_data = if game_mode == 2 || read_rider(c, object as u32, |r| r.did_not_finish) != 0 {
        true
    } else {
        let class = c.lb(GAME_SETTINGS + settings::EVENT_CLASS);
        class == 9
            || class == 10
            || class == 11
            || (run == 1 && read_game_mode_man(c, mode_man, |m| m.next_heat) == 3)
    };
    if hide_data {
        show_or_hide(c, this, false, SCREEN_DATA)?;
        show_or_hide(c, this, false, THREE_D_OVERLAY)?;
    }
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_PLAY_FE_SOUND, &[audio, MENU_SOUND])?;
    Ok(())
}
pub fn finish_ov2_init_a(c: &mut Cpu) {
    adapt(c, finish_ov2_init_a_entry)
}

fn finish_ov2_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    finish_ov2_init(c, this)?;
    Ok(Out::VOID)
}

// `OVScreenFreestyleStandings_Init` (0x1e5b80): the heat standings table.

/// `"42freestyle_standings"` (the screen), `"track_event"` (the title), the three event captions
/// (`kT_cmnSlopeCaps`, `kT_cmnBigAirCaps`, `kT_cmnPipeCaps`) and the title format `"%s - %s"`.
const STANDINGS_SCREEN: u32 = 0x0046_e360;
const TRACK_EVENT_NAME: u32 = 0x0046_e388;
const CAPTION_SLOPE: u32 = 0x0046_e398;
const CAPTION_BIG_AIR: u32 = 0x0046_e3a8;
const CAPTION_PIPE: u32 = 0x0046_e3c0;
const TITLE_FORMAT: u32 = 0x004a_2140;
/// `"title"`, `"total"`, `"heat1"`; the heat captions (`kT_OVRCMNQFHeat1Stand`, `...Heat2Stand`)
/// and the score caption (`kT_OVRCMNScoreColon`).
const HEAT_TITLE_NAME: u32 = 0x004a_2148;
const TOTAL_NAME: u32 = 0x004a_2150;
const HEAT_ONE_NAME: u32 = 0x004a_2158;
const KEY_HEAT_ONE: u32 = 0x0046_e3d0;
const KEY_HEAT_TWO: u32 = 0x0046_e3e8;
const KEY_SCORE_COLON: u32 = 0x0046_e400;
/// The per-row object names: `"rider_%d"`, `"run_1.%d"`, `"run_2.%d"`, `"total_%d"`; the number
/// format `"%d"`, `"DNF"` and `"- - -"`.
const ROW_RIDER_FORMAT: u32 = 0x0046_e418;
const ROW_RUN_ONE_FORMAT: u32 = 0x0046_e428;
const ROW_RUN_TWO_FORMAT: u32 = 0x0046_e438;
const ROW_TOTAL_FORMAT: u32 = 0x0046_e448;
const NUMBER_FORMAT: u32 = 0x004a_2138;
const TEXT_DNF: u32 = 0x004a_2160;
const TEXT_DASHES: u32 = 0x004a_2168;
/// `"help_current0%d"`, its caption (`kT_CMNHELPEarnedEnoughPoints`), `"help_advance"`,
/// `"help_sorry"`, `"overlayOpt%d"` and `"kT_OVRCMNFinalRound"`.
const HELP_CURRENT_FORMAT: u32 = 0x0046_e458;
const KEY_EARNED_POINTS: u32 = 0x0046_e468;
const HELP_ADVANCE_NAME: u32 = 0x0046_e4a0;
const HELP_SORRY_NAME: u32 = 0x0046_e4b0;
const OPTION_FORMAT: u32 = 0x0046_e4c0;
const KEY_FINAL_ROUND: u32 = 0x0046_e4d0;
/// The five default option ids (`D_0046E488`) and the table of their caption keys
/// (`D_00441D10`, one `char*` per id).
const OPTION_IDS: u32 = 0x0046_e488;
const OPTION_KEYS: u32 = 0x0044_1d10;
/// The race tables: heat flags (`+ rider * 4`), the finishing order (`+ row * 4`) and the
/// back-end getters the table asks.
const HEAT_FLAGS: u32 = 0x0053_66d0;
const HEAT_ORDER: u32 = 0x0053_6708;
const LOCATION_NAME: u32 = 0x0014_4bf0;
const CHARACTER_OUTFIT_NAME: u32 = 0x0014_eec8;
const RIDER_SCORE_GETTER: u32 = 0x0023_8590;
const UI_SET_STRING: u32 = 0x003a_0c50;
const UI_SET_TEXT_ID: u32 = 0x003a_1000;

/// The bytes of the NUL-terminated guest string at `address`.
fn guest_bytes(c: &mut Cpu, mut address: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let byte = c.lbu(address) as u8;
        if byte == 0 {
            return bytes;
        }
        bytes.push(byte);
        address = address.wrapping_add(1);
    }
}

/// The UTF-16 units of the NUL-terminated guest string at `address`.
fn guest_units(c: &mut Cpu, mut address: u32) -> Vec<u16> {
    let mut units = Vec::new();
    loop {
        let unit = c.lhu(address) as u16;
        if unit == 0 {
            return units;
        }
        units.push(unit);
        address = address.wrapping_add(2);
    }
}

/// `UIScreen_FindObject(this.screen, StrHash(name))` for a private name (the hash is native).
fn find_named(c: &mut Cpu, this: u64, name: &[u8]) -> Result<u64, Unwound> {
    let hash = sx(str_hash_bytes(name));
    let screen = rd(c, this, overlay::SCREEN);
    call(c, UI_FIND_OBJECT, &[screen, hash])
}

/// `UIState_ShowObject` / `UIState_HideObject(this, name)` for a private name: the name is lent
/// to the one call.
fn show_or_hide_named(c: &mut Cpu, this: u64, show: bool, name: &[u8]) -> Result<(), Unwound> {
    let target = if show { UI_SHOW_OBJECT } else { UI_HIDE_OBJECT };
    lend_narrow(c, name, |c, buffer| call(c, target, &[this, sx(buffer)]))?;
    Ok(())
}

/// `UIText_SetString(object, "<value>")` for a number printed with `"%d"` (owned text, lent).
fn set_number_text(c: &mut Cpu, object: u64, value: u64) -> Result<(), Unwound> {
    let text = sprintf_guest_format(c, NUMBER_FORMAT, &[Arg::Int(value)]);
    lend_narrow(c, &text, |c, buffer| {
        call(c, UI_SET_STRING, &[object, sx(buffer)])
    })?;
    Ok(())
}

/// The localised text of `key`: the locale object's slot 4 (`{delta @ table + 0x20, fn @ table +
/// 0x24}`) asked for the key's hash; the function word is read after the hash call.
fn locale_text(c: &mut Cpu, key: u32) -> Result<u64, Unwound> {
    let application = c.lw(global(c, APPLICATION_GP));
    let manager = rd(c, application, 0x8c);
    let table = rd(c, manager, 4);
    let delta = c.lh(at(table, 0x20));
    let receiver = ptr(manager, delta as u32);
    let hash = call(c, STR_HASH, &[sx(key)])?;
    let method = c.lw(at(table, 0x24)) as u32;
    call(c, method, &[receiver, hash])
}

/// `OVScreenFreestyleStandings_Init(this)` (0x1e5b80): add the standings screen and the
/// `OV_darkblue` backdrop, run the overlay base init, then fill the table from the race: the
/// title (`"<location> - <event caption>"`), the heat captions, and per rider row (rows
/// `1..numAI + 2`, ordered by `D_00536708`) the name, the first run, the second run and the total
/// (`DNF` for a rider who did not finish, `- - -` before the second run), the six place markers
/// (only the player's place is shown, in heat one and without a DNF), the help lines and the five
/// option captions. `v0` is zero (the old body ends on the failed `i < 5` test of its last loop).
///
/// Every formatted name (`rider_%d`, `run_1.%d`, `total_%d`, `help_current0%d`, `overlayOpt%d`)
/// and every number is owned text: names are hashed natively for the object lookup, and lent to
/// the register-level show/hide calls; the numbers and the title are lent to the text setters.
///
/// Not reproduced on purpose: the old option loop's `i >= 5` arm (hide + set static) is
/// unreachable (`i < 5` always); the title's `%s` for an event type outside 1..=3 reads the unit at
/// address 0 in the old body (an undefined stack/RAM read) and prints `(null)` here.
pub fn freestyle_standings_init(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    // The standings screen (kept at `+0x40`), then the backdrop screen (not kept).
    add_overlay_screen(c, this, STANDINGS_SCREEN)?;
    let engine = rd(c, this, overlay::ENGINE);
    let hash = call(c, STR_HASH, &[sx(OV_DARKBLUE_SCREEN)])?;
    let backdrop = call(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    if backdrop != 0 {
        call(c, UI_START_THREAD, &[backdrop, 0, 0])?;
    }
    call(c, OVERLAY_INIT, &[this])?;
    let location_interface = backend_interface(c, 0)?;
    let race_interface = backend_interface(c, 1)?;
    let character_interface = backend_interface(c, 2)?;
    let event_type = c.lb(GAME_SETTINGS + settings::EVENT_TYPE);
    let application = c.lw(global(c, APPLICATION_GP));
    let data = rd(c, application, app::MODE_MAN);
    let manager = data as u32;
    let state = read_game_mode_man(c, manager, |m| sx(m.heat_num as u32));

    // The title: `"<location> - <caption of the event type>"`.
    let hash = call(c, STR_HASH, &[sx(TRACK_EVENT_NAME)])?;
    let screen = rd(c, this, overlay::SCREEN);
    let title = call(c, UI_FIND_OBJECT, &[screen, hash])?;
    let location = call(c, LOCATION_NAME, &[location_interface])?;
    let location_bytes = guest_bytes(c, location as u32);
    let location_name = crate::ui_runtime_support::ui_ascii_to_wide_bytes(&location_bytes);
    let caption_key = match event_type {
        1 => Some(CAPTION_SLOPE),
        2 => Some(CAPTION_BIG_AIR),
        3 => Some(CAPTION_PIPE),
        _ => None,
    };
    let caption = match caption_key {
        Some(key) => {
            let pointer = locale_text(c, key)?;
            Some(guest_units(c, pointer as u32))
        }
        None => None,
    };
    let format = guest_bytes(c, TITLE_FORMAT);
    let title_text = ustr_sprintf_ascii_units(
        &format,
        &[
            WArg::Wide(Some(location_name.as_slice())),
            WArg::Wide(caption.as_deref()),
        ],
    );
    lend_wide(c, &title_text, |c, buffer| {
        call(c, UI_TEXT_SET_WIDE, &[title, sx(buffer)])
    })?;

    // The heat caption, and the "total" label hidden in heat one.
    let hash = call(c, STR_HASH, &[sx(HEAT_TITLE_NAME)])?;
    let screen = rd(c, this, overlay::SCREEN);
    let heat_title = call(c, UI_FIND_OBJECT, &[screen, hash])?;
    if state == 1 {
        let id = call(c, STR_HASH, &[sx(KEY_HEAT_ONE)])?;
        call(c, UI_SET_TEXT_ID, &[heat_title, id])?;
        show_or_hide(c, this, false, TOTAL_NAME)?;
    } else if state == 2 {
        let id = call(c, STR_HASH, &[sx(KEY_HEAT_TWO)])?;
        call(c, UI_SET_TEXT_ID, &[heat_title, id])?;
    }
    let hash = call(c, STR_HASH, &[sx(HEAT_ONE_NAME)])?;
    let screen = rd(c, this, overlay::SCREEN);
    let heat_one = call(c, UI_FIND_OBJECT, &[screen, hash])?;
    if c.lb(GAME_SETTINGS + settings::GAME_MODE) != 0 {
        let id = call(c, STR_HASH, &[sx(KEY_SCORE_COLON)])?;
        call(c, UI_SET_TEXT_ID, &[heat_one, id])?;
    }
    let is_win = state == 1 && read_game_mode_man(c, manager, |m| m.next_heat) == 3;

    // The rows.
    let human = call(c, BE_GET_HUMAN_RIDER, &[race_interface, 0])?;
    let second = call(c, BE_GET_HUMAN_RIDER, &[race_interface, 1])?;
    let place_of = |rider: u64| RIDER_PROGRESS.wrapping_add((rider as u32) << 2);
    let flag_of = |rider: u64| HEAT_FLAGS.wrapping_add((rider as u32) << 2);
    let mut any_dnf = false;
    let mut row: u64 = 1;
    while (row as i64) < (read_game_mode_man(c, manager, |m| m.number_ai.wrapping_add(2)) as i64) {
        let index = row - 1;
        let order = c.lw(HEAT_ORDER.wrapping_add((index as u32) << 2));
        let rider_object_name = sprintf_guest_format(c, ROW_RIDER_FORMAT, &[Arg::Int(row)]);
        let rider_object = find_named(c, this, &rider_object_name)?;
        // The row belongs to the player (or, in two-player mode, the second player) with a flag.
        let mut flagged = false;
        if index == c.lw(place_of(human)) {
            flagged = c.lw(flag_of(human)) != 0;
        } else if c.lb(GAME_SETTINGS + settings::GAME_MODE) == 2 && index == c.lw(place_of(second))
        {
            flagged = c.lw(flag_of(second)) != 0;
        }
        let (rider_id, outfit) = fs_rider_characters(c, manager, order as u32);
        let rider_text = call(
            c,
            CHARACTER_OUTFIT_NAME,
            &[character_interface, rider_id, outfit],
        )?;
        call(c, UI_SET_STRING, &[rider_object, rider_text])?;

        let first_run_name = sprintf_guest_format(c, ROW_RUN_ONE_FORMAT, &[Arg::Int(row)]);
        let first_run = find_named(c, this, &first_run_name)?;
        if flagged && state == 1 {
            call(c, UI_SET_STRING, &[first_run, sx(TEXT_DNF)])?;
            any_dnf = true;
        } else {
            let score = call(c, RIDER_SCORE_GETTER, &[data, order, 0])?;
            set_number_text(c, first_run, score)?;
        }

        let second_run_name = sprintf_guest_format(c, ROW_RUN_TWO_FORMAT, &[Arg::Int(row)]);
        let second_run = find_named(c, this, &second_run_name)?;
        let total_name = sprintf_guest_format(c, ROW_TOTAL_FORMAT, &[Arg::Int(row)]);
        let total = find_named(c, this, &total_name)?;
        if state == 2 || is_win {
            if flagged {
                call(c, UI_SET_STRING, &[second_run, sx(TEXT_DNF)])?;
                any_dnf = true;
                set_visible(c, total, 0)?;
            } else {
                let score = call(c, RIDER_SCORE_GETTER, &[data, order, 1])?;
                set_number_text(c, second_run, score)?;
                let first = call(c, RIDER_SCORE_GETTER, &[data, order, 0])?;
                let last = call(c, RIDER_SCORE_GETTER, &[data, order, 1])?;
                set_number_text(c, total, sx((first as u32).wrapping_add(last as u32)))?;
                if index == c.lw(place_of(human)) && is_win {
                    call(c, UI_SET_STRING, &[second_run, sx(TEXT_DASHES)])?;
                }
            }
        } else {
            call(c, UI_SET_STRING, &[second_run, sx(TEXT_DASHES)])?;
            set_visible(c, total, 0)?;
        }
        row += 1;
    }

    // The six place markers: only the player's place is shown (heat one, no DNF).
    let mut selected: u64 = u64::MAX;
    for marker in 1..7u64 {
        let marker_name = sprintf_guest_format(c, HELP_CURRENT_FORMAT, &[Arg::Int(marker)]);
        let rider = call(c, BE_GET_HUMAN_RIDER, &[race_interface, 0])?;
        let place = c.lw(place_of(rider));
        let shown_place = if (place as i64) < 6 { place } else { 5 };
        if state == 1 && sx((shown_place as u32).wrapping_add(1)) == marker && !any_dnf {
            selected = marker;
            show_or_hide_named(c, this, true, &marker_name)?;
        } else {
            show_or_hide_named(c, this, false, &marker_name)?;
        }
    }
    if is_win {
        let selected_name = sprintf_guest_format(c, HELP_CURRENT_FORMAT, &[Arg::Int(selected)]);
        let object = find_named(c, this, &selected_name)?;
        let id = call(c, STR_HASH, &[sx(KEY_EARNED_POINTS)])?;
        call(c, UI_SET_TEXT_ID, &[object, id])?;
    }

    // The help lines and the option ids (the first one depends on the standings).
    let mut ids = [0u64; 5];
    for (i, id) in ids.iter_mut().enumerate() {
        *id = c.lw(OPTION_IDS + 4 * i as u32);
    }
    show_or_hide(c, this, false, HELP_ADVANCE_NAME)?;
    show_or_hide(c, this, false, HELP_SORRY_NAME)?;
    if any_dnf {
        ids[0] = 2;
    } else if state == 2 {
        let rider = call(c, BE_GET_HUMAN_RIDER, &[race_interface, 0])?;
        if (c.lw(place_of(rider)) as i64) < 3 {
            show_or_hide(c, this, true, HELP_ADVANCE_NAME)?;
        } else {
            show_or_hide(c, this, true, HELP_SORRY_NAME)?;
            ids[0] = state;
        }
    }
    for (i, id) in ids.into_iter().enumerate() {
        let option_name = sprintf_guest_format(c, OPTION_FORMAT, &[Arg::Int(i as u64)]);
        let option = find_named(c, this, &option_name)?;
        if option == 0 {
            continue;
        }
        let key = c.lw(OPTION_KEYS.wrapping_add((id as u32) << 2));
        let hash = call(c, STR_HASH, &[key])?;
        call(c, UI_SET_TEXT_ID, &[option, hash])?;
        if i == 0 && id == 1 && read_game_mode_man(c, manager, |m| m.next_heat) == 3 {
            let hash = call(c, STR_HASH, &[sx(KEY_FINAL_ROUND)])?;
            call(c, UI_SET_TEXT_ID, &[option, hash])?;
        }
        wr(c, option, 0x18, id);
    }
    Ok(0)
}
pub fn freestyle_standings_init_a(c: &mut Cpu) {
    adapt(c, freestyle_standings_init_a_entry)
}

fn freestyle_standings_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(freestyle_standings_init(c, this)?))
}

/// The replacements of this unit are not installed yet: the orchestrator installs after the
/// combined qualification (`CANDIDATES`).
/// DebugMenu_SetGameMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_debug_menu_set_game_mode_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0017d008;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(debug_menu_set_game_mode_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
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
    );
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let index = ssx3_ee_rt::cpu::sx(x1);
        if let Ok(value) = debug_menu_set_game_mode(c, this, index) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DebugMenu_StartMultiplayer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_debug_menu_start_multiplayer_a(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0017d0a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(debug_menu_start_multiplayer_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        if let Ok(value) = debug_menu_start_multiplayer(c) {
            if let Some(value) = value {
                c.g[V0][0] = value;
            }
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DebugMenu_DispatchItemAction called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_debug_menu_dispatch_item_action_a(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0017d1b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(debug_menu_dispatch_item_action_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let mode = ssx3_ee_rt::cpu::sx(x1);
        let index = ssx3_ee_rt::cpu::sx(x2);
        c.g[V0][0] = debug_menu_dispatch_item_action(mode, index);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_d008,
        debug_menu_set_game_mode_a,
        "DebugMenu_SetGameMode",
    ),
    (
        0x0017_d0a8,
        debug_menu_start_multiplayer_a,
        "DebugMenu_StartMultiplayer",
    ),
    (
        0x001e_64c8,
        freestyle_standings_on_activate_a,
        "OVScreenFreestyleStandings_OnActivate",
    ),
    (
        0x0017_d1b8,
        debug_menu_dispatch_item_action_a,
        "DebugMenu_DispatchItemAction",
    ),
    (0x0017_fe80, feui_input_is_start_a, "FEUIInput_IsStart"),
    (0x0017_fea0, feui_input_is_select_a, "FEUIInput_IsSelect"),
    (0x0017_fec0, feui_input_is_next_a, "FEUIInput_IsNext"),
    (
        0x0017_fee0,
        feui_input_is_previous_a,
        "FEUIInput_IsPrevious",
    ),
    (0x0017_ff00, feui_input_is_option_a, "FEUIInput_IsOption"),
    (0x0017_ff20, feui_input_is_misc_a, "FEUIInput_IsMisc"),
    (
        0x0017_ff40,
        feui_input_is_next_held_a,
        "FEUIInput_IsNextHeld",
    ),
    (
        0x0017_ff60,
        feui_input_is_previous_held_a,
        "FEUIInput_IsPreviousHeld",
    ),
    (
        0x0017_ff80,
        feui_input_is_option_held_a,
        "FEUIInput_IsOptionHeld",
    ),
    (
        0x0017_ffa0,
        feui_input_is_misc_held_a,
        "FEUIInput_IsMiscHeld",
    ),
    (
        0x0017_ffc0,
        feui_input_is_next_released_a,
        "FEUIInput_IsNextReleased",
    ),
    (
        0x0017_ffe0,
        feui_input_is_previous_released_a,
        "FEUIInput_IsPreviousReleased",
    ),
    (
        0x0018_0000,
        feui_input_is_option_released_a,
        "FEUIInput_IsOptionReleased",
    ),
    (
        0x0018_0020,
        feui_input_is_misc_released_a,
        "FEUIInput_IsMiscReleased",
    ),
    (0x0018_00c0, feui_input_is_up_held_a, "FEUIInput_IsUpHeld"),
    (
        0x0018_00e0,
        feui_input_is_down_held_a,
        "FEUIInput_IsDownHeld",
    ),
    (
        0x0018_0100,
        feui_input_is_left_held_a,
        "FEUIInput_IsLeftHeld",
    ),
    (
        0x0018_0120,
        feui_input_is_right_held_a,
        "FEUIInput_IsRightHeld",
    ),
    (0x0018_0140, feui_input_is_r_shift1_a, "FEUIInput_IsRShift1"),
    (0x0018_0180, feui_input_is_l_shift1_a, "FEUIInput_IsLShift1"),
    (0x0018_01a0, feui_input_is_l_shift2_a, "FEUIInput_IsLShift2"),
    (
        0x0018_01c0,
        feui_input_is_r_shift1_held_a,
        "FEUIInput_IsRShift1Held",
    ),
    (
        0x0018_01e0,
        feui_input_is_r_shift2_held_a,
        "FEUIInput_IsRShift2Held",
    ),
    (
        0x0018_0200,
        feui_input_is_l_shift1_held_a,
        "FEUIInput_IsLShift1Held",
    ),
    (
        0x0018_0220,
        feui_input_is_l_shift2_held_a,
        "FEUIInput_IsLShift2Held",
    ),
    (
        0x0018_0300,
        feui_input_is_any_button_a,
        "FEUIInput_IsAnyButton",
    ),
    (0x0018_0478, feui_input_set_port_a, "FEUIInput_SetPort"),
    (
        0x0018_0498,
        feui_input_has_binding_a,
        "FEUIInput_HasBinding",
    ),
    (
        0x0018_04b8,
        feui_input_poll_usb_keyboard_a,
        "FEUIInput_PollUsbKeyboard",
    ),
    (0x001d_d530, feui_input_dtor_a, "FEUIInput_dtor"),
    (0x001d_d560, feui_input_v41_a, "FEUIInput_v41"),
    (0x001d_d568, feui_input_v42_a, "FEUIInput_v42"),
    (0x001d_d570, feui_input_v43_a, "FEUIInput_v43"),
    (0x001d_f380, rider_bio_ctor_2_a, "cFEStateRiderBio_ctor_2"),
    (0x001d_f3b8, rider_bio_dtor_a, "cFEStateRiderBio_dtor"),
    (
        0x001d_f630,
        online_agreement_transition_out_a,
        "cFEStateOnlineAgreement_TransitionOut",
    ),
    (
        0x001d_f828,
        net_create_room_popup_ctor_2_a,
        "cFEStateNetCreateRoomPopup_ctor_2",
    ),
    (
        0x001d_f878,
        net_create_room_popup_dtor_a,
        "cFEStateNetCreateRoomPopup_dtor",
    ),
    (
        0x001d_f8e0,
        net_create_room_popup_transition_out_a,
        "cFEStateNetCreateRoomPopup_TransitionOut",
    ),
    (
        0x001d_faf0,
        reward_gallery_posters_ctor_2_a,
        "cFEStateRewardGalleryPosters_ctor_2",
    ),
    (
        0x001d_fb28,
        reward_gallery_posters_dtor_a,
        "cFEStateRewardGalleryPosters_dtor",
    ),
    (
        0x001d_fb88,
        reward_gallery_posters_get_item_record_a,
        "cFEStateRewardGalleryPosters_GetItemRecord",
    ),
    (
        0x001d_fb98,
        reward_gallery_posters_get_item_price_a,
        "cFEStateRewardGalleryPosters_GetItemPrice",
    ),
    (
        0x001d_fbb0,
        reward_gallery_posters_get_item_field0e_a,
        "cFEStateRewardGalleryPosters_GetItemField0E",
    ),
    (
        0x001d_fbb8,
        reward_gallery_posters_get_item_name_a,
        "cFEStateRewardGalleryPosters_GetItemName",
    ),
    (
        0x001d_ff00,
        reward_gallery_cheat_chars_ctor_2_a,
        "cFEStateRewardGalleryCheatChars_ctor_2",
    ),
    (
        0x001d_ff38,
        reward_gallery_cheat_chars_dtor_a,
        "cFEStateRewardGalleryCheatChars_dtor",
    ),
    (
        0x001d_ff98,
        reward_gallery_cheat_chars_get_item_record_a,
        "cFEStateRewardGalleryCheatChars_GetItemRecord",
    ),
    (
        0x001d_ffa8,
        reward_gallery_cheat_chars_get_item_price_a,
        "cFEStateRewardGalleryCheatChars_GetItemPrice",
    ),
    (
        0x001d_ffc0,
        reward_gallery_cheat_chars_get_item_field0e_a,
        "cFEStateRewardGalleryCheatChars_GetItemField0E",
    ),
    (
        0x001d_ffc8,
        reward_gallery_cheat_chars_get_item_name_a,
        "cFEStateRewardGalleryCheatChars_GetItemName",
    ),
    (0x001e_0b28, net_config_ctor_2_a, "cFEStateNetConfig_ctor_2"),
    (0x001e_0ba0, net_config_v32_a, "cFEStateNetConfig_v32"),
    (0x001e_0ba8, net_config_v29_a, "cFEStateNetConfig_v29"),
    (
        0x001e_0c30,
        auth_dnas_error_ctor_2_a,
        "cFEStateAuthDNASError_ctor_2",
    ),
    (
        0x001e_0c78,
        auth_dnas_error_transition_out_a,
        "cFEStateAuthDNASError_TransitionOut",
    ),
    (
        0x001e_0c80,
        auth_dnas_error_v32_a,
        "cFEStateAuthDNASError_v32",
    ),
    (
        0x001e_0c88,
        auth_dnas_error_v29_a,
        "cFEStateAuthDNASError_v29",
    ),
    (0x001e_0ec8, net_news_dtor_a, "cFEStateNetNews_dtor"),
    (
        0x001e_0ef0,
        net_news_transition_out_a,
        "cFEStateNetNews_TransitionOut",
    ),
    (0x001e_0ef8, relogin_ctor_2_a, "cFEStateRelogin_ctor_2"),
    (0x001e_0f30, relogin_dtor_a, "cFEStateRelogin_dtor"),
    (
        0x001e_0f58,
        relogin_transition_out_a,
        "cFEStateRelogin_TransitionOut",
    ),
    (0x001e_1048, ui_sound_base_dtor_a, "UISoundBase_dtor"),
    (
        0x001e_1078,
        ui_sound_base_play_sound_a,
        "UISoundBase_PlaySound",
    ),
    (0x001e_1080, ui_sound_base_v03_a, "UISoundBase_v03"),
    (0x001e_1088, ui_sound_base_v04_a, "UISoundBase_v04"),
    (0x001e_10b8, ui_custom_base_dtor_a, "UICustomBase_dtor"),
    (0x001e_10e8, ui_custom_base_v02_a, "UICustomBase_v02"),
    (0x001e_10f0, ui_custom_base_v03_a, "UICustomBase_v03"),
    (
        0x001e_10f8,
        ui_custom_base_create_state_a,
        "UICustomBase_CreateState",
    ),
    (0x001e_1100, ui_custom_base_v05_a, "UICustomBase_v05"),
    (
        0x001e_64a8,
        freestyle_standings_update_a,
        "OVScreenFreestyleStandings_Update",
    ),
    (
        0x001e_65b8,
        freestyle_standings_handle_input_a,
        "OVScreenFreestyleStandings_HandleInput",
    ),
    (
        0x001e_6630,
        freestyle_standings_on_widget_notify_a,
        "OVScreenFreestyleStandings_OnWidgetNotify",
    ),
    (
        0x001e_6640,
        freestyle_standings_on_widget_action_a,
        "OVScreenFreestyleStandings_OnWidgetAction",
    ),
    (0x001e_87b8, finish_ov2_update_a, "OVScreenFinishOv2_Update"),
    (
        0x001e_8880,
        finish_ov2_on_widget_action_a,
        "OVScreenFinishOv2_OnWidgetAction",
    ),
    (
        0x001e_88f0,
        finish_ov2_on_event_a,
        "OVScreenFinishOv2_OnEvent",
    ),
    (
        0x001e_8f00,
        multiplayer_standings_init_a,
        "OVScreenMultiplayerStandings_Init",
    ),
    (
        0x001e_8fc0,
        multiplayer_standings_empty_hook_a,
        "OVScreenMultiplayerStandings_EmptyHook",
    ),
    (
        0x001e_8fc8,
        multiplayer_standings_on_widget_action_a,
        "OVScreenMultiplayerStandings_OnWidgetAction",
    ),
    (
        0x0021_cce0,
        freestyle_standings_dtor_a,
        "OVScreenFreestyleStandings_dtor",
    ),
    (
        0x0021_cd08,
        freestyle_standings_ctor_a,
        "OVScreenFreestyleStandings_ctor",
    ),
    (0x0021_cf38, finish_ov2_dtor_a, "OVScreenFinishOv2_dtor"),
    (0x0021_cf60, finish_ov2_ctor_a, "OVScreenFinishOv2_ctor"),
    (
        0x0021_cfe0,
        multiplayer_standings_dtor_a,
        "OVScreenMultiplayerStandings_dtor",
    ),
    (
        0x0021_d008,
        multiplayer_standings_ctor_a,
        "OVScreenMultiplayerStandings_ctor",
    ),
    (0x001e_8200, finish_ov2_init_a, "OVScreenFinishOv2_Init"),
    (
        0x001e_5b80,
        freestyle_standings_init_a,
        "OVScreenFreestyleStandings_Init",
    ),
    (0x0017_c5f8, debug_menu_render_a, "DebugMenu_Render"),
];

#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_d008,
        debug_menu_set_game_mode_a,
        "DebugMenu_SetGameMode",
    ),
    (
        0x0017_d0a8,
        debug_menu_start_multiplayer_a,
        "DebugMenu_StartMultiplayer",
    ),
    (
        0x0017_d1b8,
        debug_menu_dispatch_item_action_a,
        "DebugMenu_DispatchItemAction",
    ),
    (0x0017_fe80, feui_input_is_start_a, "FEUIInput_IsStart"),
    (0x0017_fea0, feui_input_is_select_a, "FEUIInput_IsSelect"),
    (0x0017_fec0, feui_input_is_next_a, "FEUIInput_IsNext"),
    (
        0x0017_fee0,
        feui_input_is_previous_a,
        "FEUIInput_IsPrevious",
    ),
    (0x0017_ff00, feui_input_is_option_a, "FEUIInput_IsOption"),
    (0x0017_ff20, feui_input_is_misc_a, "FEUIInput_IsMisc"),
    (
        0x0017_ff40,
        feui_input_is_next_held_a,
        "FEUIInput_IsNextHeld",
    ),
    (
        0x0017_ff60,
        feui_input_is_previous_held_a,
        "FEUIInput_IsPreviousHeld",
    ),
    (
        0x0017_ff80,
        feui_input_is_option_held_a,
        "FEUIInput_IsOptionHeld",
    ),
    (
        0x0017_ffa0,
        feui_input_is_misc_held_a,
        "FEUIInput_IsMiscHeld",
    ),
    (
        0x0017_ffc0,
        feui_input_is_next_released_a,
        "FEUIInput_IsNextReleased",
    ),
    (
        0x0017_ffe0,
        feui_input_is_previous_released_a,
        "FEUIInput_IsPreviousReleased",
    ),
    (
        0x0018_0000,
        feui_input_is_option_released_a,
        "FEUIInput_IsOptionReleased",
    ),
    (
        0x0018_0020,
        feui_input_is_misc_released_a,
        "FEUIInput_IsMiscReleased",
    ),
    (0x0018_00c0, feui_input_is_up_held_a, "FEUIInput_IsUpHeld"),
    (
        0x0018_00e0,
        feui_input_is_down_held_a,
        "FEUIInput_IsDownHeld",
    ),
    (
        0x0018_0100,
        feui_input_is_left_held_a,
        "FEUIInput_IsLeftHeld",
    ),
    (
        0x0018_0120,
        feui_input_is_right_held_a,
        "FEUIInput_IsRightHeld",
    ),
    (0x0018_0140, feui_input_is_r_shift1_a, "FEUIInput_IsRShift1"),
    (0x0018_0180, feui_input_is_l_shift1_a, "FEUIInput_IsLShift1"),
    (0x0018_01a0, feui_input_is_l_shift2_a, "FEUIInput_IsLShift2"),
    (
        0x0018_01c0,
        feui_input_is_r_shift1_held_a,
        "FEUIInput_IsRShift1Held",
    ),
    (
        0x0018_01e0,
        feui_input_is_r_shift2_held_a,
        "FEUIInput_IsRShift2Held",
    ),
    (
        0x0018_0200,
        feui_input_is_l_shift1_held_a,
        "FEUIInput_IsLShift1Held",
    ),
    (
        0x0018_0220,
        feui_input_is_l_shift2_held_a,
        "FEUIInput_IsLShift2Held",
    ),
    (
        0x0018_0300,
        feui_input_is_any_button_a,
        "FEUIInput_IsAnyButton",
    ),
    (0x0018_0478, feui_input_set_port_a, "FEUIInput_SetPort"),
    (
        0x0018_0498,
        feui_input_has_binding_a,
        "FEUIInput_HasBinding",
    ),
    (
        0x0018_04b8,
        feui_input_poll_usb_keyboard_a,
        "FEUIInput_PollUsbKeyboard",
    ),
    (0x001d_d530, feui_input_dtor_a, "FEUIInput_dtor"),
    (0x001d_d560, feui_input_v41_a, "FEUIInput_v41"),
    (0x001d_d568, feui_input_v42_a, "FEUIInput_v42"),
    (0x001d_d570, feui_input_v43_a, "FEUIInput_v43"),
    (0x001d_f380, rider_bio_ctor_2_a, "cFEStateRiderBio_ctor_2"),
    (0x001d_f3b8, rider_bio_dtor_a, "cFEStateRiderBio_dtor"),
    (
        0x001d_f630,
        online_agreement_transition_out_a,
        "cFEStateOnlineAgreement_TransitionOut",
    ),
    (
        0x001d_f828,
        net_create_room_popup_ctor_2_a,
        "cFEStateNetCreateRoomPopup_ctor_2",
    ),
    (
        0x001d_f878,
        net_create_room_popup_dtor_a,
        "cFEStateNetCreateRoomPopup_dtor",
    ),
    (
        0x001d_f8e0,
        net_create_room_popup_transition_out_a,
        "cFEStateNetCreateRoomPopup_TransitionOut",
    ),
    (
        0x001d_faf0,
        reward_gallery_posters_ctor_2_a,
        "cFEStateRewardGalleryPosters_ctor_2",
    ),
    (
        0x001d_fb28,
        reward_gallery_posters_dtor_a,
        "cFEStateRewardGalleryPosters_dtor",
    ),
    (
        0x001d_fb88,
        reward_gallery_posters_get_item_record_a,
        "cFEStateRewardGalleryPosters_GetItemRecord",
    ),
    (
        0x001d_fb98,
        reward_gallery_posters_get_item_price_a,
        "cFEStateRewardGalleryPosters_GetItemPrice",
    ),
    (
        0x001d_fbb0,
        reward_gallery_posters_get_item_field0e_a,
        "cFEStateRewardGalleryPosters_GetItemField0E",
    ),
    (
        0x001d_fbb8,
        reward_gallery_posters_get_item_name_a,
        "cFEStateRewardGalleryPosters_GetItemName",
    ),
    (
        0x001d_ff00,
        reward_gallery_cheat_chars_ctor_2_a,
        "cFEStateRewardGalleryCheatChars_ctor_2",
    ),
    (
        0x001d_ff38,
        reward_gallery_cheat_chars_dtor_a,
        "cFEStateRewardGalleryCheatChars_dtor",
    ),
    (
        0x001d_ff98,
        reward_gallery_cheat_chars_get_item_record_a,
        "cFEStateRewardGalleryCheatChars_GetItemRecord",
    ),
    (
        0x001d_ffa8,
        reward_gallery_cheat_chars_get_item_price_a,
        "cFEStateRewardGalleryCheatChars_GetItemPrice",
    ),
    (
        0x001d_ffc0,
        reward_gallery_cheat_chars_get_item_field0e_a,
        "cFEStateRewardGalleryCheatChars_GetItemField0E",
    ),
    (
        0x001d_ffc8,
        reward_gallery_cheat_chars_get_item_name_a,
        "cFEStateRewardGalleryCheatChars_GetItemName",
    ),
    (0x001e_0b28, net_config_ctor_2_a, "cFEStateNetConfig_ctor_2"),
    (0x001e_0ba0, net_config_v32_a, "cFEStateNetConfig_v32"),
    (0x001e_0ba8, net_config_v29_a, "cFEStateNetConfig_v29"),
    (
        0x001e_0c30,
        auth_dnas_error_ctor_2_a,
        "cFEStateAuthDNASError_ctor_2",
    ),
    (
        0x001e_0c78,
        auth_dnas_error_transition_out_a,
        "cFEStateAuthDNASError_TransitionOut",
    ),
    (
        0x001e_0c80,
        auth_dnas_error_v32_a,
        "cFEStateAuthDNASError_v32",
    ),
    (
        0x001e_0c88,
        auth_dnas_error_v29_a,
        "cFEStateAuthDNASError_v29",
    ),
    (0x001e_0ec8, net_news_dtor_a, "cFEStateNetNews_dtor"),
    (
        0x001e_0ef0,
        net_news_transition_out_a,
        "cFEStateNetNews_TransitionOut",
    ),
    (0x001e_0ef8, relogin_ctor_2_a, "cFEStateRelogin_ctor_2"),
    (0x001e_0f30, relogin_dtor_a, "cFEStateRelogin_dtor"),
    (
        0x001e_0f58,
        relogin_transition_out_a,
        "cFEStateRelogin_TransitionOut",
    ),
    (0x001e_1048, ui_sound_base_dtor_a, "UISoundBase_dtor"),
    (
        0x001e_1078,
        ui_sound_base_play_sound_a,
        "UISoundBase_PlaySound",
    ),
    (0x001e_1080, ui_sound_base_v03_a, "UISoundBase_v03"),
    (0x001e_1088, ui_sound_base_v04_a, "UISoundBase_v04"),
    (0x001e_10b8, ui_custom_base_dtor_a, "UICustomBase_dtor"),
    (0x001e_10e8, ui_custom_base_v02_a, "UICustomBase_v02"),
    (0x001e_10f0, ui_custom_base_v03_a, "UICustomBase_v03"),
    (
        0x001e_10f8,
        ui_custom_base_create_state_a,
        "UICustomBase_CreateState",
    ),
    (0x001e_1100, ui_custom_base_v05_a, "UICustomBase_v05"),
    (
        0x001e_64a8,
        freestyle_standings_update_a,
        "OVScreenFreestyleStandings_Update",
    ),
    (
        0x001e_64c8,
        freestyle_standings_on_activate_a,
        "OVScreenFreestyleStandings_OnActivate",
    ),
    (
        0x001e_65b8,
        freestyle_standings_handle_input_a,
        "OVScreenFreestyleStandings_HandleInput",
    ),
    (
        0x001e_6630,
        freestyle_standings_on_widget_notify_a,
        "OVScreenFreestyleStandings_OnWidgetNotify",
    ),
    (
        0x001e_6640,
        freestyle_standings_on_widget_action_a,
        "OVScreenFreestyleStandings_OnWidgetAction",
    ),
    (0x001e_87b8, finish_ov2_update_a, "OVScreenFinishOv2_Update"),
    (
        0x001e_8880,
        finish_ov2_on_widget_action_a,
        "OVScreenFinishOv2_OnWidgetAction",
    ),
    (
        0x001e_88f0,
        finish_ov2_on_event_a,
        "OVScreenFinishOv2_OnEvent",
    ),
    (
        0x001e_8f00,
        multiplayer_standings_init_a,
        "OVScreenMultiplayerStandings_Init",
    ),
    (
        0x001e_8fc0,
        multiplayer_standings_empty_hook_a,
        "OVScreenMultiplayerStandings_EmptyHook",
    ),
    (
        0x001e_8fc8,
        multiplayer_standings_on_widget_action_a,
        "OVScreenMultiplayerStandings_OnWidgetAction",
    ),
    (
        0x0021_cce0,
        freestyle_standings_dtor_a,
        "OVScreenFreestyleStandings_dtor",
    ),
    (
        0x0021_cd08,
        freestyle_standings_ctor_a,
        "OVScreenFreestyleStandings_ctor",
    ),
    (0x0021_cf38, finish_ov2_dtor_a, "OVScreenFinishOv2_dtor"),
    (0x0021_cf60, finish_ov2_ctor_a, "OVScreenFinishOv2_ctor"),
    (
        0x0021_cfe0,
        multiplayer_standings_dtor_a,
        "OVScreenMultiplayerStandings_dtor",
    ),
    (
        0x0021_d008,
        multiplayer_standings_ctor_a,
        "OVScreenMultiplayerStandings_ctor",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::hold_live;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};
    use ssx3_game_base::race::Rider;

    // Fixture map (this unit's assigned range 0x013c_0000..0x0140_0000, gate 0x013c_f000).
    const BASE: u32 = 0x013c_0000;
    const GATE: u32 = 0x013c_f000;
    const MAGIC: u32 = 0x4e31_3608;
    // Private controls: call count, entry, unwind index, the oracle's result word, the scripted
    // answers of the per-target fakes, and the per-call answer table.
    const CTRL: u32 = BASE + 0x1_0000;
    const CALL_COUNT: u32 = CTRL;
    const ENTRY_WORD: u32 = CTRL + 4;
    const UNWIND_AT: u32 = CTRL + 8;
    const RESULT: u32 = CTRL + 0x10;
    const ROUNDS: u32 = CTRL + 0x20;
    const CONNECT_CALLS: u32 = CTRL + 0x24;
    const CONNECT_ANSWER: u32 = CTRL + 0x28;
    const RIDER_ANSWER: u32 = CTRL + 0x30;
    const FIND_ANSWER: u32 = CTRL + 0x38;
    const SCREEN_ANSWER: u32 = CTRL + 0x40;
    const RIDER_ANSWER_SECOND: u32 = CTRL + 0x50;
    /// The name hash the screen does not know (0: it knows every name).
    const MISSING_NAME: u32 = CTRL + 0x58;
    const LOCAL_ADDRESS_WORD: u32 = CTRL + 0x48;
    const VTABLE_SWAP: u32 = CTRL + 0x4c;
    const ANSWERS: u32 = CTRL + 0x100;
    // `FinishOv2_Init`: the format text the localisation getter answers, and the journal of the
    // texts handed to the setter (one word per call index).
    const JOURNAL: u32 = CTRL + 0x1000;
    const FORMAT_TEXT: u32 = BASE + 0x1_a000;
    /// The calls with random answers; a body that makes more (`FreestyleStandings_Init` with
    /// four rows makes about 230) gets the fixed pattern of `LATE_ANSWERS` for the rest.
    const SEEDED_CALLS: u32 = 224;
    const MAX_CALLS: u32 = 480;
    const LATE_ANSWERS: [u64; 5] = [1, 0, 0x14, 2, 5];
    // Guest objects the functions read.
    const APP: u32 = BASE + 0x1_2000;
    const BACKEND: u32 = BASE + 0x1_3000;
    const MODULE: u32 = BASE + 0x1_4000;
    const RIDERS: u32 = BASE + 0x1_4400;
    const RIDER_OBJECTS: u32 = BASE + 0x4_0000;
    const OVERLAYS: u32 = BASE + 0x1_7000;
    const STATS: u32 = BASE + 0x1_7400;
    const COMM: u32 = BASE + 0x1_7800;
    const VOIP: u32 = BASE + 0x1_7900;
    const KEYBOARD: u32 = BASE + 0x1_7a00;
    const ENGINE: u32 = BASE + 0x1_7b00;
    const IFACE: u32 = BASE + 0x1_8000;
    const VTABLE_A: u32 = BASE + 0x1_8100;
    const VTABLE_B: u32 = BASE + 0x1_8200;
    const IFACE8: u32 = BASE + 0x1_8300;
    const IFACE13: u32 = BASE + 0x1_8400;
    const VTABLE_W: u32 = BASE + 0x1_8500;
    const LOCALE: u32 = BASE + 0x1_8600;
    const LTABLE: u32 = BASE + 0x1_8700;
    const SCRATCH: u32 = BASE + 0x1_9000;
    const WIDGET: u32 = BASE + 0x1_e000;
    const SCREEN: u32 = BASE + 0x1_e400;
    const EVENT: u32 = BASE + 0x1_e800;
    const BINDING: u32 = BASE + 0x1_ec00;
    const MAP: u32 = BASE + 0x1_ee00;
    // `Init` and `Render`: the location name (ASCII) and record, the debug front end with its
    // font, the graphics manager and its `GetDTV` table.
    const NAME_TEXT: u32 = BASE + 0x1_f000;
    const LOCATION_RECORD: u32 = BASE + 0x1_f200;
    const FONT: u32 = BASE + 0x1_f400;
    const DEBUG_FRONT_END_OBJECT: u32 = BASE + 0x1_f600;
    const GRAPHICS: u32 = BASE + 0x3_8000;
    const GRAPHICS_TABLE: u32 = BASE + 0x3_a000;
    const THIS: u32 = BASE + 0x2_0000;
    const ITEM: u32 = BASE + 0x3_0000;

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
            fake_00320c48,
            ssx3_ee::s10::OVERRIDE_00320C48,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0032_0c48
        ),
        (
            fake_00317e50,
            ssx3_ee::s10::OVERRIDE_00317E50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e50
        ),
        (
            fake_0039e390,
            ssx3_ee::s13::OVERRIDE_0039E390,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e390
        ),
        (
            fake_001a85d0,
            ssx3_ee::s03::OVERRIDE_001A85D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_85d0
        ),
        (
            fake_00318260,
            ssx3_ee::s10::OVERRIDE_00318260,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8260
        ),
        (
            fake_001bee78,
            ssx3_ee::s03::OVERRIDE_001BEE78,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_ee78
        ),
        (
            fake_001dfac8,
            ssx3_ee::s04::OVERRIDE_001DFAC8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_fac8
        ),
        (
            fake_001d00c0,
            ssx3_ee::s04::OVERRIDE_001D00C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_00c0
        ),
        (
            fake_0039e2a0,
            ssx3_ee::s13::OVERRIDE_0039E2A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e2a0
        ),
        (
            fake_001a8500,
            ssx3_ee::s03::OVERRIDE_001A8500,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8500
        ),
        (
            fake_001bee30,
            ssx3_ee::s03::OVERRIDE_001BEE30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_ee30
        ),
        (
            fake_00317670,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7670
        ),
        (
            fake_00266ba8,
            ssx3_ee::s07::OVERRIDE_00266BA8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_6ba8
        ),
        (
            fake_0014dd58,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dd58
        ),
        (
            fake_00145108,
            ssx3_ee::s01::OVERRIDE_00145108,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_5108
        ),
        (
            fake_00144df0,
            ssx3_ee::s01::OVERRIDE_00144DF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4df0
        ),
        (
            fake_00256038,
            ssx3_ee::s06::OVERRIDE_00256038,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_6038
        ),
        (
            fake_00255bf8,
            ssx3_ee::s06::OVERRIDE_00255BF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_5bf8
        ),
        (
            fake_00255a20,
            ssx3_ee::s06::OVERRIDE_00255A20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_5a20
        ),
        (
            fake_003e5928,
            ssx3_ee::s14::OVERRIDE_003E5928,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_5928
        ),
        (
            fake_003e52b0,
            ssx3_ee::s14::OVERRIDE_003E52B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_52b0
        ),
        (
            fake_003f3cc0,
            ssx3_ee::s14::OVERRIDE_003F3CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003f_3cc0
        ),
        (
            fake_00255d50,
            ssx3_ee::s06::OVERRIDE_00255D50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_5d50
        ),
        (
            fake_00256bf8,
            ssx3_ee::s06::OVERRIDE_00256BF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_6bf8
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
            fake_0020e900,
            ssx3_ee::s05::OVERRIDE_0020E900,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_e900
        ),
        (
            fake_0039e4c0,
            ssx3_ee::s13::OVERRIDE_0039E4C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e4c0
        ),
        (
            fake_0014dc80,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dc80
        ),
        (
            fake_00146e98,
            ssx3_ee::s01::OVERRIDE_00146E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_6e98
        ),
        (
            fake_00417828,
            ssx3_ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_7828
        ),
        (
            fake_0020a6f0,
            ssx3_ee::s05::OVERRIDE_0020A6F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_a6f0
        ),
        (
            fake_0028b180,
            ssx3_ee::s07::OVERRIDE_0028B180,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_b180
        ),
        (
            fake_00294f78,
            ssx3_ee::s08::OVERRIDE_00294F78,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0029_4f78
        ),
        (
            fake_0039d860,
            ssx3_ee::s13::OVERRIDE_0039D860,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_d860
        ),
        (
            fake_0026f898,
            ssx3_ee::s07::OVERRIDE_0026F898,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_f898
        ),
        (
            fake_0039f840,
            ssx3_ee::s13::OVERRIDE_0039F840,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f840
        ),
        (
            fake_00231320,
            ssx3_ee::s06::OVERRIDE_00231320,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_1320
        ),
        (
            fake_00397cc0,
            ssx3_ee::s13::OVERRIDE_00397CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7cc0
        ),
        (
            fake_0039c870,
            ssx3_ee::s13::OVERRIDE_0039C870,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_c870
        ),
        (
            fake_0020a380,
            ssx3_ee::s05::OVERRIDE_0020A380,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_a380
        ),
        (
            fake_0039e8b8,
            ssx3_ee::s13::OVERRIDE_0039E8B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e8b8
        ),
        (
            fake_0039e948,
            ssx3_ee::s13::OVERRIDE_0039E948,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e948
        ),
        (
            fake_002c2508,
            ssx3_ee::s08::OVERRIDE_002C2508,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_2508
        ),
        (
            fake_002c26d0,
            ssx3_ee::s08::OVERRIDE_002C26D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_26d0
        ),
        (
            fake_003a0e90,
            ssx3_ee::s13::OVERRIDE_003A0E90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0e90
        ),
        (
            fake_00144bf0,
            ssx3_ee::s01::OVERRIDE_00144BF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4bf0
        ),
        (
            fake_0014eec8,
            ssx3_ee::s01::OVERRIDE_0014EEC8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_eec8
        ),
        (
            fake_00238590,
            ssx3_ee::s06::OVERRIDE_00238590,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_8590
        ),
        (
            fake_003a0c50,
            ssx3_ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c50
        ),
        (
            fake_003a1000,
            ssx3_ee::s13::OVERRIDE_003A1000,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_1000
        ),
        (
            fake_002c2540,
            ssx3_ee::s08::OVERRIDE_002C2540,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_2540
        ),
        (
            fake_002c27c0,
            ssx3_ee::s08::OVERRIDE_002C27C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_27c0
        ),
        (
            fake_00144bc0,
            ssx3_ee::s01::OVERRIDE_00144BC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4bc0
        ),
        (
            fake_00145378,
            ssx3_ee::s01::OVERRIDE_00145378,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_5378
        ),
        (
            fake_00145398,
            ssx3_ee::s01::OVERRIDE_00145398,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_5398
        ),
        (
            fake_00145340,
            ssx3_ee::s01::OVERRIDE_00145340,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_5340
        ),
        (
            fake_00145c38,
            ssx3_ee::s01::OVERRIDE_00145C38,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_5c38
        ),
        (
            fake_00147618,
            ssx3_ee::s01::OVERRIDE_00147618,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7618
        ),
        (
            fake_0014ee28,
            ssx3_ee::s01::OVERRIDE_0014EE28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_ee28
        ),
        (
            fake_00391cb0,
            ssx3_ee::s12::OVERRIDE_00391CB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_1cb0
        ),
        (
            fake_00392a60,
            ssx3_ee::s13::OVERRIDE_00392A60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_2a60
        ),
        (
            fake_001dca80,
            ssx3_ee::s04::OVERRIDE_001DCA80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_ca80
        ),
        (
            fake_001dc990,
            ssx3_ee::s04::OVERRIDE_001DC990,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_c990
        ),
        (
            fake_001dca40,
            ssx3_ee::s04::OVERRIDE_001DCA40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_ca40
        ),
        (
            fake_00392908,
            ssx3_ee::s12::OVERRIDE_00392908,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_2908
        ),
        (
            fake_001dc9d0,
            ssx3_ee::s04::OVERRIDE_001DC9D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_c9d0
        ),
        (
            fake_0017ae00,
            ssx3_ee::s02::OVERRIDE_0017AE00,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_ae00
        ),
    );

    fn wide(address: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => address as u64,
            1 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn word(r: &mut difftest::Rng) -> u32 {
        match r.next_u32() % 8 {
            0 | 1 => 0,
            2 => 1,
            3 => 2,
            4 => 3,
            5 | 6 => SCRATCH + (r.next_u32() & 0x3ff0),
            _ => r.next_u32() & 0xff,
        }
    }

    /// A pointer into the stack window (a buffer one of the two sides built or lent).
    fn on_stack_word(pointer: u64) -> bool {
        let pointer = pointer as u32;
        pointer >= difftest::SP - 0x4000 && pointer < difftest::SP
    }

    /// The content of the NUL-terminated text at `address` (at most 0x100 bytes), as one word.
    fn text_hash(c: &mut Cpu, address: u32) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for i in 0..0x100u32 {
            let byte = c.bus.read8(address.wrapping_add(i));
            if byte == 0 {
                break;
            }
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x1_0000_01b3);
        }
        hash
    }

    fn hash_of(name: u32) -> u64 {
        sx((fakes::mix(name as u64 ^ 0x5a5a) as u32 & 0x7fff_ffff) | 1)
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    fn miss_jump(c: &mut Cpu, pc: u32, _start: u32, _end: u32) {
        fake(c, pc);
    }

    // A callee: record it (the caller's argument registers, through the oracle's call log), answer
    // from the scripted table (or what the callee really does to the caller's memory), clobber the
    // caller-saved registers, and optionally unwind.
    fn fake(c: &mut Cpu, target: u32) {
        // `StartMultiplayer` owns the local address as a value (it asks `NetConnStatus`
        // itself): the old side runs the real `GetLocalAddr`, whose own entry the map drops and
        // whose `NetConnStatus` call is journalled on both sides.
        if target == 0x0025_6038 && matches!(c.bus.read32(ENTRY_WORD), 0x0017_d0a8 | 0x0017_c5f8) {
            return ssx3_game_base::difftest::fakes::deleted_body(c);
        }
        // `FinishOv2_Init`: the typed side owns the place-name and score-text producers, so the
        // old side runs the real ones unrecorded (`sprintf`, `StrHash` on the stack name,
        // `UStr_Copy`, `UStr_Sprintf`); their RAM effects stay in the diff.
        // `OnActivate` formats its two animation names natively: the old side runs the real
        // `sprintf` unrecorded.
        if c.bus.read32(ENTRY_WORD) == 0x001e_64c8 && target == 0x0041_7828 {
            return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        }
        // `Init` and `Render` own their formatted names, numbers and texts: the old side runs the
        // real `sprintf`, `StrHash` on a stack name, the ASCII widening and the wide formatter
        // unrecorded.
        if matches!(c.bus.read32(ENTRY_WORD), 0x001e_5b80 | 0x0017_c5f8) {
            let a0 = c.g[A0][0] as u32;
            let on_stack = a0 >= difftest::SP - 0x4000 && a0 < difftest::SP;
            match target {
                0x0041_7828 => {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                0x002c_2540 => {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                0x002c_27c0 => {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                0x0031_7670 if on_stack => {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                _ => {}
            }
        }
        if c.bus.read32(ENTRY_WORD) == 0x001e_8200 {
            let a0 = c.g[A0][0] as u32;
            let on_stack = a0 >= difftest::SP - 0x4000 && a0 < difftest::SP;
            match target {
                0x0041_7828 => {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                0x002c_2508 => {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                0x002c_26d0 => {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                0x0031_7670 if on_stack => {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                _ => {}
            }
        }
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        fakes::fake_call(c, target);
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        match target {
            0x0031_7670 => {
                // A name built in a stack buffer (the two sides lay the stack out differently)
                // hashes by call index; a constant string by its address.
                let on_stack = (a0 as u32) >= difftest::SP - 0x4000 && (a0 as u32) < difftest::SP;
                answer = hash_of(if on_stack { 0x5ac4_0000 + n } else { a0 as u32 });
            }
            0x0014_dd58 => {
                answer = match a1 as u32 {
                    8 => IFACE8,
                    0xd => IFACE13,
                    _ => IFACE,
                } as u64
            }
            // `Init` asks for the second player's rider with `a1 = 1`: a separate answer.
            0x0014_6e98 if c.bus.read32(ENTRY_WORD) == 0x001e_5b80 && a1 == 1 => {
                answer = c.bus.read64(RIDER_ANSWER_SECOND)
            }
            0x0014_6e98 => answer = c.bus.read64(RIDER_ANSWER),
            // `Init`: the location name; `Render`: the location record.
            0x0014_4bf0 => answer = NAME_TEXT as u64,
            0x0014_4bc0 => answer = LOCATION_RECORD as u64,
            // Texts built in stack buffers (the two sides lay the stack out differently) are
            // journaled by content: the object text setter, the show/hide calls of `Init`, and
            // the right-aligned and formatted font texts of `Render`.
            0x003a_0c50 | 0x0039_e8b8 | 0x0039_e948
                if c.bus.read32(ENTRY_WORD) == 0x001e_5b80 && on_stack_word(a1) =>
            {
                let h = text_hash(c, a1 as u32);
                c.bus.write64(JOURNAL + 8 * n, h);
            }
            0x0039_2a60 if c.bus.read32(ENTRY_WORD) == 0x0017_c5f8 && on_stack_word(a1) => {
                let h = text_hash(c, a1 as u32);
                c.bus.write64(JOURNAL + 8 * n, h);
            }
            0x001d_c990 if c.bus.read32(ENTRY_WORD) == 0x0017_c5f8 => {
                let a2 = c.g[A2][0];
                if on_stack_word(a2) {
                    let h = text_hash(c, a2 as u32);
                    c.bus.write64(JOURNAL + 8 * n, h);
                }
            }
            // `OnActivate`: the two animation names.
            OVERLAY_PLAY_ANIM if c.bus.read32(ENTRY_WORD) == 0x001e_64c8 => {
                let h = text_hash(c, a1 as u32);
                c.bus.write64(JOURNAL + 8 * n, h);
            }
            // `FinishOv2_Init`: the localisation getter answers the format text; the text
            // setter's argument is journalled by content (the buffer is stack scratch).
            t if t == fakes::FAKE + 0x130
                && matches!(c.bus.read32(ENTRY_WORD), 0x001e_8200 | 0x001e_5b80) =>
            {
                answer = FORMAT_TEXT as u64;
            }
            0x003a_0e90 if matches!(c.bus.read32(ENTRY_WORD), 0x001e_8200 | 0x001e_5b80) => {
                let mut hash = 0u64;
                for i in 0..0x200u32 {
                    let unit = c.bus.read16(a1 as u32 + 2 * i);
                    if unit == 0 {
                        break;
                    }
                    hash = hash.wrapping_mul(0x1_0000_01b3) ^ unit as u64 ^ (i as u64) << 40;
                }
                c.bus.write64(JOURNAL + 8 * n, hash);
            }
            0x0039_d860 => {
                let missing = c.bus.read32(MISSING_NAME);
                if missing == 0 || a1 as u32 != missing {
                    answer = c.bus.read64(FIND_ANSWER);
                } else {
                    answer = 0;
                }
            }
            0x0039_7cc0 => answer = c.bus.read64(SCREEN_ANSWER),
            // The status answer `GetLocalAddr` turns into the local address word.
            0x003f_3cc0 => answer = c.bus.read32(LOCAL_ADDRESS_WORD) as u64,
            0x0025_5d50 => {
                // Connected after `ROUNDS` polls.
                let polls = c.bus.read32(CONNECT_CALLS);
                c.bus.write32(CONNECT_CALLS, polls + 1);
                answer = if polls >= c.bus.read32(ROUNDS) {
                    c.bus.read64(CONNECT_ANSWER)
                } else {
                    0
                };
            }
            0x0014_5108 => {
                // The mode setter rewrites the table word the old body reads right after it.
                let at = THIS.wrapping_add(0x8c38).wrapping_add((a1 as u32) << 2);
                c.bus.write32(at, fakes::mix(a1 ^ 0x77) as u32);
            }
            0x0014_4df0 => {
                // The event setter swaps the interface's vtable pointer (read after this call).
                if c.bus.read32(VTABLE_SWAP) != 0 {
                    c.bus.write32(IFACE + 0xc, VTABLE_B);
                }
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

    // The shared guest objects: the application, the back end, the game module with its rider
    // table, the overlay manager, the settings, the network channel owner and the voice manager.
    fn common(c: &mut Cpu, r: &mut difftest::Rng, seed: u32) {
        let gp = c.g[GP][0] as u32;
        c.bus.write32(gp.wrapping_sub(0x848), APP);
        c.bus.write32(APP + 0x78, BACKEND);
        c.bus.write32(APP + 0x84, MODULE);
        c.bus.write32(APP + 0xc0, STATS);
        c.bus.write32(STATS, word(r));
        for port in 0..0x100u32 {
            c.bus.write32(APP + 0xb0 + 4 * port, word(r));
        }
        c.bus.write32(MODULE + 0xc, RIDERS);
        c.bus.write32(MODULE + 0x28, word(r));
        c.bus.write32(MODULE + 0x48, OVERLAYS);
        for rider in 0..4u32 {
            let object = RIDER_OBJECTS + 0xc00 * rider;
            // The rider object pointers sit at `riders + 0x28 + 4 * rider`.
            c.bus.write32(RIDERS + 0x28 + 4 * rider, object);
            c.bus
                .write32(object + 0x480, if (seed >> rider) & 1 != 0 { 1 } else { 0 });
            hold_live::<Rider>(c, object);
            c.bus.write32(0x0053_6730 + 4 * rider, (seed + rider) % 9);
        }
        c.bus.write32(gp.wrapping_sub(0x238), COMM);
        c.bus.write32(
            gp.wrapping_add(0x300),
            if seed % 4 == 3 { 0 } else { KEYBOARD },
        );
        c.bus.write32(gp.wrapping_add(0x304), VOIP);
        c.bus.write32(gp.wrapping_add(0xda0), word(r));
        let steps = [
            0x3c88_8889u32,
            0x3f00_0000,
            0x3f80_0000,
            0x4020_0000,
            0x0000_0001,
            0xbf80_0000,
            0x7f7f_ffff,
        ];
        c.bus.write32(
            gp.wrapping_sub(0x5788),
            steps[(seed as usize / 2) % steps.len()],
        );
        c.bus.write32(gp.wrapping_sub(0x9f4), word(r));
        c.bus.write32(gp.wrapping_sub(0x9f0), word(r));
        // The ELF's `" "` string (a halfword) the overlay constructors copy.
        c.bus.write32(0x004a_2088, 0x0000_0020 | (seed & 0xff) << 8);
        c.bus.write32(IFACE + 0xc, VTABLE_A);
        for vtable in [VTABLE_A, VTABLE_B] {
            c.bus
                .write16(vtable + 8, (((r.next_u32() % 5) as i16 - 2) * 4) as u16);
            c.bus.write32(
                vtable + 0xc,
                fakes::FAKE + 0x100 + if vtable == VTABLE_A { 0 } else { 0x10 },
            );
        }
        c.bus.write32(VTABLE_SWAP, (seed / 3) % 2);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x4e31_3608_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        for (format, text) in [
            (DEBUG_FMT_INT, "%d"),
            (DEBUG_FMT_STRING, "%s"),
            (DEBUG_FMT_TRACK, "%s (%s)"),
            (DEBUG_FMT_TRACK_BAM, "%s (%s-%s)"),
            (DEBUG_FMT_ADDRESS, "%d.%d.%d.%d"),
        ] {
            difftest::put_c_str(c, format, text);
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
        c.bus.write32(
            UNWIND_AT,
            if seed >= 240 {
                fakes::late_stop(seed)
            } else if seed % 5 == 4 {
                (seed / 5) % if entry == 0x001e_8200 { 60 } else { 6 }
            } else {
                u32::MAX
            },
        );
        for (base, size) in [
            (THIS, 0xa000u32),
            (ITEM, 0x1000),
            (WIDGET, 0x400),
            (SCREEN, 0x400),
            (EVENT, 0x100),
            (BINDING, 0x100),
            (MAP, 0x100),
            (SCRATCH, 0x4000),
        ] {
            for offset in (0..size).step_by(4) {
                c.bus.write32(base + offset, word(&mut r));
            }
        }
        common(c, &mut r, seed);
        let exact = sequence(entry, seed);
        for n in 0..SEEDED_CALLS {
            let answer = if let Some(&answer) = exact.get(n as usize) {
                answer
            } else {
                let generic = [
                    0u64,
                    1,
                    2,
                    3,
                    u64::MAX,
                    0x14,
                    SCRATCH as u64 + 0x40,
                    0x1_0000_0001,
                    0x100,
                    5,
                ];
                generic[(r.next_u32() as usize) % generic.len()]
            };
            c.bus.write64(ANSWERS + 8 * n, answer);
        }
        for n in SEEDED_CALLS..MAX_CALLS {
            c.bus.write64(
                ANSWERS + 8 * n,
                LATE_ANSWERS[n as usize % LATE_ANSWERS.len()],
            );
        }
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(ITEM, seed + 1);
        c.g[A2][0] = wide(WIDGET, seed + 2);
        c.g[A3][0] = r.next_u32() as u64;
        fixture(c, seed, entry);
    }

    // The exact answer of each call, in call order (entries whose control flow depends on it).
    fn sequence(entry: u32, seed: u32) -> Vec<u64> {
        let wide_nonzero = [1u64, 0x1_0000_0000, u64::MAX, 0xffff_ffff_0000_0000, 5];
        match entry {
            // A button query answers 0 or a non-zero word (also non-zero in the upper half only).
            0x0017_fe80..=0x0018_0220 => [if seed % 3 == 0 {
                0
            } else {
                wide_nonzero[seed as usize % 5]
            }]
            .to_vec(),
            // `IsAnyButton`: sixteen queries; the first non-zero one (if any) stops the scan.
            0x0018_0300 => {
                let hit = seed as usize % 18;
                (0..16usize)
                    .map(|i| {
                        if i == hit {
                            wide_nonzero[seed as usize % 5]
                        } else {
                            0
                        }
                    })
                    .collect()
            }
            // The keyboard poll: no key (0) or a key (non-zero, also in the upper half only).
            0x0018_04b8 => [if seed % 2 == 0 {
                0
            } else {
                wide_nonzero[seed as usize % 5]
            }]
            .to_vec(),
            _ => Vec::new(),
        }
    }

    // Per-entry fixture: the registers the function takes and the memory it reads.
    fn fixture(c: &mut Cpu, seed: u32, entry: u32) {
        match entry {
            // `HasBinding`: no binding, a map with a zero / small / negative / huge count.
            0x0018_0498 => {
                let binding = if seed % 5 == 0 { 0 } else { BINDING };
                c.bus.write32(THIS + 0x18, binding);
                c.bus.write32(BINDING, MAP);
                let counts = [0u32, 1, 0xffff_ffff, 0x8000_0000, 7, 0x7fff_ffff];
                c.bus.write32(MAP, counts[seed as usize % counts.len()]);
                if binding != 0 && seed % 2 == 1 {
                    // A live typed input holds the pad; the guest words are stale.
                    c.object::<ssx3_game_base::input::Input>(BINDING);
                    c.bus.write32(BINDING, 0x1357_9bdf);
                    c.bus.write32(BINDING + 4, 0x2468_ace0);
                }
            }
            // `SetPort`: ports with high bits (the byte mask), the array of bindings.
            0x0018_0478 => {
                let ports = [
                    0u64,
                    1,
                    3,
                    0x1ff,
                    0x1_0000_0002,
                    0xffff_ffff_ffff_ff80,
                    0x80,
                    0xff,
                ];
                c.g[A1][0] = ports[seed as usize % ports.len()];
            }
            // The key-state words the USB getters read (also negative values).
            0x001d_d560 | 0x001d_d568 | 0x001d_d570 => {}
            // The poll: both with and without a keyboard (seed % 4 == 3 clears the global).
            0x0018_04b8 => {}
            // The destructors: flag words with and without bit 0, with high bits.
            0x001d_d530 | 0x001e_1048 | 0x001e_10b8 | 0x001e_0ec8 | 0x001e_0f30 | 0x001d_f3b8
            | 0x001d_f878 | 0x001d_fb28 | 0x001d_ff38 | 0x0021_cce0 | 0x0021_cf38 | 0x0021_cfe0 => {
                let flags = [
                    0u64,
                    1,
                    2,
                    3,
                    0x1_0000_0001,
                    0xffff_ffff_ffff_fffe,
                    0xffff_ffff_ffff_ffff,
                    0x8000_0000,
                ];
                c.g[A1][0] = flags[seed as usize % flags.len()];
            }
            // The overlay constructors take the engine and the overlay id whole.
            0x0021_cd08 | 0x0021_cf60 | 0x0021_d008 => {
                c.g[A1][0] = wide(ENGINE, seed);
                c.g[A2][0] = wide(7 + seed, seed + 1);
            }
            // `SetGameMode`: the setting bytes (a negative slot and value), a signed index.
            0x0017_d008 => {
                let slots = [0u8, 1, 2, 3, 0xff, 0x80];
                c.bus
                    .write8(0x0053_5bc8 + 0x49, slots[seed as usize % slots.len()]);
                c.bus.write8(0x0053_5bc8 + 0x48, (seed * 37) as u8);
                let indices = [
                    0u64,
                    1,
                    2,
                    3,
                    0x1_0000_0002,
                    0xffff_ffff_ffff_fffe,
                    0xffff_ffff_0000_0001,
                ];
                c.g[A1][0] = indices[seed as usize % indices.len()];
                c.bus.write32(IFACE + 0xc, VTABLE_A);
            }
            // `StartMultiplayer`: the configuration word (off for some seeds), the host flag,
            // the port halfword with garbage above it, the local address the callee writes, the
            // number of polls before the channel is connected.
            0x0017_d0a8 => {
                c.bus
                    .write32(0x0053_4b30, if seed % 7 == 0 { 0 } else { seed % 3 });
                c.bus
                    .write32(0x0053_4b30 + 8, [0u32, 1, 2, 0x100][seed as usize % 4]);
                c.bus.write32(0x0053_4b30 + 0xc, 0xffff_8765 ^ (seed << 4));
                let locals = [0x0a0a_3519u32, 0x0a0a_3523, 0, 0x8000_0000];
                c.bus.write32(
                    LOCAL_ADDRESS_WORD,
                    locals[(seed as usize / 2) % locals.len()],
                );
                c.bus.write32(ROUNDS, seed % 4);
                let answers = [1u64, 0x1_0000_0000, u64::MAX, 7];
                c.bus
                    .write64(CONNECT_ANSWER, answers[seed as usize % answers.len()]);
            }
            // `DispatchItemAction`: the mode and the item, both whole registers.
            0x0017_d1b8 => {
                let modes = [0u64, 1, 2, 3, 0x1_0000_0002, 0xffff_ffff_ffff_fffe, 6];
                let items = [
                    0u64,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    0x1_0000_0000,
                    0xffff_ffff,
                    u64::MAX,
                ];
                c.g[A1][0] = modes[seed as usize % modes.len()];
                c.g[A2][0] = items[(seed as usize / 2) % items.len()];
            }
            // The gallery accessors: an index, an item with a signed unit halfword and kind byte.
            0x001d_fb88 | 0x001d_ff98 => {
                let indices = [0u64, 1, 5, 0x1_0000_0003, 0xffff_ffff_ffff_ffff, 0x10];
                c.g[A1][0] = indices[seed as usize % indices.len()];
            }
            0x001d_fb98 | 0x001d_ffa8 | 0x001d_fbb0 | 0x001d_ffc0 | 0x001d_fbb8 | 0x001d_ffc8 => {
                c.g[A1][0] = ITEM as u64;
                let units = [0u16, 1, 5, 0x7fff, 0x8000, 0xffff, 3, 0xfff0];
                let kinds = [0u8, 0x7f, 0x80, 0xff, 1];
                c.bus
                    .write16(ITEM + 0xc, units[seed as usize % units.len()]);
                c.bus.write8(ITEM + 0xe, kinds[seed as usize % kinds.len()]);
            }
            // The overlay widget handlers: no widget, other events, the press.
            0x001e_6630 => {
                let keys = [6u64, 0, 5, 0x1_0000_0006, 7, 0xffff_ffff_ffff_fffa];
                c.g[A2][0] = keys[seed as usize % keys.len()];
            }
            0x001e_6640 | 0x001e_8fc8 | 0x001e_8880 => {
                c.g[A1][0] = if seed % 5 == 0 { 0 } else { WIDGET as u64 };
                let actions = [5u64, 5, 4, 0x1_0000_0005, 0, 6];
                c.g[A2][0] = actions[seed as usize % actions.len()];
                c.bus.write32(THIS + 0xa0, (seed / 5 + seed / 7) % 3);
            }
            0x001e_88f0 => {
                let events = [0u64, 1, 2, 0x1_0000_0001, 0x1_0000_0000, u64::MAX, 5];
                c.g[A1][0] = events[seed as usize % events.len()];
            }
            // `FinishOv2_Update`: the rider answer (also with garbage above the index), the
            // elapsed time, the armed word.
            0x001e_87b8 => {
                let riders = [0u64, 1, 2, 3, 0x1_0000_0002, 0x7fff_ffff_0000_0003];
                c.bus
                    .write64(RIDER_ANSWER, riders[seed as usize % riders.len()]);
                let times = [
                    0u32,
                    0x4040_0000,
                    0x403f_ffff,
                    0x3f80_0000,
                    0x3f7f_ffff,
                    0x4000_0000,
                    0xc040_0000,
                    0x0000_0001,
                ];
                c.bus
                    .write32(THIS + 0x9c, times[(seed as usize / 2) % times.len()]);
                c.bus.write32(THIS + 0xa0, (seed / 3) % 3);
            }
            // `FreestyleStandings_HandleInput`: the widget (or none) and its kind byte.
            0x001e_65b8 => {
                c.bus
                    .write64(FIND_ANSWER, if seed % 4 == 0 { 0 } else { WIDGET as u64 });
                c.bus.write8(
                    WIDGET + 0x95,
                    if seed % 3 == 0 { 2 } else { (seed % 5) as u8 },
                );
                c.g[A1][0] = EVENT as u64;
                c.bus.write8(EVENT + 4, (seed * 9) as u8);
            }
            // `FreestyleStandings_OnActivate`: the rider answer and the table words.
            0x001e_64c8 => {
                // The two animation-name formats (rodata; on hash bytes the old `sprintf`
                // overruns its stack buffer).
                difftest::put_c_str(c, RIDER_NAME_FORMAT, "rider_%d");
                difftest::put_c_str(c, RUN_NAME_FORMAT, "run_%d.%d");
                let riders = [0u64, 1, 2, 3, 0x1_0000_0002];
                c.bus
                    .write64(RIDER_ANSWER, riders[seed as usize % riders.len()]);
            }
            // `Init`: a screen answer or none.
            0x001e_8f00 => {
                c.bus
                    .write64(SCREEN_ANSWER, if seed % 3 == 0 { 0 } else { SCREEN as u64 });
                c.bus.write32(THIS + 0x10, ENGINE);
            }
            // `FreestyleStandings_Init`: the screens (or none), the event caption (1..3), the
            // game mode byte (0, 1, 2), the state word (heat 1, heat 2, other), the AI count
            // (0..2), the final-round word, the order/flag/progress tables, the two riders, the
            // location name, the locale object and the object every lookup answers.
            // In six of the seeds that come back the screen has no first option: the init goes on
            // with the second.
            // Not reached: an event type outside 1..=3 (the old title read address 0 for its
            // second `%s`), and a missing row object (`FIND_ANSWER == 0`: the old row code would
            // call through a null widget).
            0x001e_5b80 => {
                let h = fakes::mix(seed as u64 ^ 0x1e5b_8000);
                c.bus
                    .write64(SCREEN_ANSWER, if h % 3 == 0 { 0 } else { SCREEN as u64 });
                c.bus.write32(THIS + 0x10, ENGINE);
                // `common` fills `APP + 0xb0..` with random words, which overwrites the stats
                // pointer at `APP + 0xc0`: restore it, or the row count `stats[0x10]` is a
                // random word and both bodies walk a huge number of rows.
                c.bus.write32(APP + 0xc0, STATS);
                c.bus.write64(FIND_ANSWER, WIDGET as u64);
                // The rodata both bodies read: the title, row, number, marker and option formats
                // (the names the typed side documents), the five default option ids and their
                // caption keys (own ids; each key a string address the fake hash takes as is).
                // On hash words the ids index the key table outside RAM.
                // `_impure_ptr`, `MB_CUR_MAX` and the C locale the formatters read (the
                // fixture's own `OPTION_FORMAT` name below formats too): on hash words the
                // reent pointer is outside RAM.
                difftest::c_library(c);
                for (format, text) in [
                    (TITLE_FORMAT, "%s - %s"),
                    (ROW_RIDER_FORMAT, "rider_%d"),
                    (ROW_RUN_ONE_FORMAT, "run_1.%d"),
                    (ROW_RUN_TWO_FORMAT, "run_2.%d"),
                    (ROW_TOTAL_FORMAT, "total_%d"),
                    (NUMBER_FORMAT, "%d"),
                    (HELP_CURRENT_FORMAT, "help_current0%d"),
                    (OPTION_FORMAT, "overlayOpt%d"),
                ] {
                    difftest::put_c_str(c, format, text);
                }
                for (i, id) in [1u32, 3, 4, 5, 6].into_iter().enumerate() {
                    c.bus.write32(OPTION_IDS + 4 * i as u32, id);
                }
                let keys = [
                    KEY_HEAT_ONE,
                    KEY_HEAT_TWO,
                    KEY_SCORE_COLON,
                    KEY_EARNED_POINTS,
                    KEY_FINAL_ROUND,
                    CAPTION_SLOPE,
                    CAPTION_BIG_AIR,
                ];
                for (id, key) in keys.into_iter().enumerate() {
                    c.bus.write32(OPTION_KEYS + 4 * id as u32, key);
                }
                if seed < 240 && seed % 40 == 0 {
                    let name = sprintf_guest_format(c, OPTION_FORMAT, &[Arg::Int(0)]);
                    c.bus.write32(MISSING_NAME, str_hash_bytes(&name) as u32);
                }
                c.bus.write32(WIDGET + 8, VTABLE_W);
                c.bus
                    .write16(VTABLE_W + 0x48, ((((h >> 40) % 5) as i16 - 2) * 4) as u16);
                c.bus.write32(VTABLE_W + 0x4c, fakes::FAKE + 0x120);
                c.bus.write64(RIDER_ANSWER, (h >> 4) % 4);
                c.bus.write64(RIDER_ANSWER_SECOND, (h >> 8) % 4);
                c.bus
                    .write8(0x0053_5bc8 + 0x48, [1u8, 2, 3][(h >> 12) as usize % 3]);
                c.bus
                    .write8(0x0053_5bc8 + 0x49, [0u8, 1, 2][(h >> 14) as usize % 3]);
                let states = [1u32, 2, 1, 2, 0, 3];
                c.bus
                    .write32(STATS, states[(h >> 16) as usize % states.len()]);
                c.bus.write32(STATS + 0x10, ((h >> 20) % 3) as u32);
                c.bus
                    .write32(STATS + 0x70, if (h >> 24) & 1 != 0 { 3 } else { 2 });
                for k in 0..10u32 {
                    c.bus
                        .write32(STATS + 0x18 + 4 * k, ((h >> (26 + k)) & 7) as u32);
                    c.bus.write32(STATS + 0x40 + 4 * k, 3 * k + 1);
                }
                for row in 0..4u32 {
                    c.bus
                        .write32(0x0053_6708 + 4 * row, ((h >> (30 + 2 * row)) % 4) as u32);
                }
                for rider in 0..4u32 {
                    c.bus
                        .write32(0x0053_66d0 + 4 * rider, ((h >> (40 + rider)) & 1) as u32);
                    c.bus.write32(
                        0x0053_6730 + 4 * rider,
                        ((h >> (44 + 2 * rider)) % 4) as u32,
                    );
                }
                // The location name: signed bytes are widened with their sign.
                let names: [&[u8]; 4] = [b"Whistler\0", b"Alta\0", b"Caf\xe9 \x80x\0", b"\0"];
                for (i, byte) in names[(h >> 52) as usize % names.len()].iter().enumerate() {
                    c.bus.write8(NAME_TEXT + i as u32, *byte);
                }
                c.bus.write32(APP + 0x8c, LOCALE);
                c.bus.write32(LOCALE + 4, LTABLE);
                c.bus
                    .write16(LTABLE + 0x20, ((((h >> 56) % 5) as i16 - 2) * 4) as u16);
                c.bus.write32(LTABLE + 0x24, fakes::FAKE + 0x130);
                let captions: [&[u16]; 3] = [
                    &[0x53, 0x6c, 0x6f, 0x70, 0x65],
                    &[0x42, 0x69, 0x67, 0x20, 0x41, 0x69, 0x72, 0x3042],
                    &[0],
                ];
                let caption = captions[(h >> 58) as usize % captions.len()];
                for (i, unit) in caption.iter().chain(&[0u16]).enumerate() {
                    c.bus.write16(FORMAT_TEXT + 2 * i as u32, *unit);
                }
            }
            // `DebugMenu_Render`: the popup image (open for one seed in six), the cursor row, the
            // board / calibration / playlist / network mode words, the loading flag, the font
            // metrics (also a zero and a negative height), the bam-location flag, the graphics
            // manager and its `GetDTV` slot, the comm system (missing for one seed in four), the
            // local address, the location record and the AI count.
            0x0017_c5f8 => {
                let h = fakes::mix(seed as u64 ^ 0x17c5_f800);
                let image = if seed % 6 == 5 {
                    (h >> 8) as u32 & 0x7fff_ffff
                } else {
                    0xffff_ffff - ((h >> 8) as u32 & 3)
                };
                c.bus.write32(THIS + 0x8c18, image);
                c.bus.write32(THIS + 0x8c1c, seed % 16);
                c.bus.write32(THIS + 0x8c24, ((h >> 16) % 4) as u32);
                c.bus.write32(THIS + 0x8c30, (h >> 18) as u32);
                c.bus.write32(THIS + 0x8c34, ((h >> 20) % 5) as u32);
                c.bus.write32(THIS + 0x8c44, ((h >> 24) % 5) as u32);
                c.bus.write32(APP + 4, ((h >> 28) & 1) as u32);
                c.bus.write32(APP + 0x80, DEBUG_FRONT_END_OBJECT);
                c.bus.write32(DEBUG_FRONT_END_OBJECT + 0x18, FONT);
                let heights = [12u32, 16, 0, 0xffff_fff0, 7];
                c.bus
                    .write32(FONT + 0x14, heights[(h >> 30) as usize % heights.len()]);
                let scales = [0x3f80_0000u32, 0x3f00_0000, 0x4000_0000, 0x3f99_999a, 0];
                c.bus
                    .write32(FONT + 0x30, scales[(h >> 33) as usize % scales.len()]);
                c.bus
                    .write32(FONT + 0x34, scales[(h >> 36) as usize % scales.len()]);
                let gp = c.g[GP][0] as u32;
                c.bus
                    .write32(gp.wrapping_sub(0x1f38), ((h >> 39) & 1) as u32);
                c.bus.write32(gp.wrapping_sub(0x854), GRAPHICS);
                c.bus.write32(GRAPHICS + 0x10d8, GRAPHICS_TABLE);
                c.bus.write16(
                    GRAPHICS_TABLE + 0x48,
                    ((((h >> 40) % 5) as i16 - 2) * 4) as u16,
                );
                c.bus.write32(GRAPHICS_TABLE + 0x4c, fakes::FAKE + 0x140);
                c.bus.write32(
                    gp.wrapping_sub(0x238),
                    if (h >> 44) & 3 == 0 { 0 } else { COMM },
                );
                let locals = [0x0a0a_3519u32, 0xc0a8_0101, 0, 0xff01_0203, 0x8000_0000];
                c.bus.write32(
                    LOCAL_ADDRESS_WORD,
                    locals[(h >> 46) as usize % locals.len()],
                );
                for (offset, text) in [
                    (4u32, &b"Alps\0"[..]),
                    (0x34, &b"Run One\0"[..]),
                    (0x44, &b"Pipe\0"[..]),
                ] {
                    for (i, byte) in text.iter().enumerate() {
                        c.bus.write8(LOCATION_RECORD + offset + i as u32, *byte);
                    }
                }
                let riders = [0u32, 1, 3, 0xffff_ffff, 0x8000_0000];
                c.bus
                    .write32(0x0053_5c04, riders[(h >> 50) as usize % riders.len()]);
            }
            // `FinishOv2_Init`: every branch of the result layout (screen or none, rider answer,
            // run, place, settings bytes, scores, localisation table), drawn from one hash.
            0x001e_8200 => {
                let h = fakes::mix(seed as u64 ^ 0x1e82_0000);
                difftest::put_c_str(c, PLACE_FORMAT, "slot_%d");
                c.bus
                    .write64(SCREEN_ANSWER, if h % 5 == 0 { 0 } else { SCREEN as u64 });
                c.bus.write32(THIS + 0x10, ENGINE);
                c.bus.write64(
                    FIND_ANSWER,
                    if (h >> 50) % 4 == 0 { 0 } else { WIDGET as u64 },
                );
                c.bus.write32(WIDGET + 8, VTABLE_W);
                c.bus
                    .write16(VTABLE_W + 0x48, ((((h >> 40) % 5) as i16 - 2) * 4) as u16);
                c.bus.write32(VTABLE_W + 0x4c, fakes::FAKE + 0x120);
                c.bus.write32(WIDGET + 0x90, (h >> 44) as u32 & 0xff);
                let riders = [0u64, 1, 2, 3, 0x1_0000_0002];
                c.bus
                    .write64(RIDER_ANSWER, riders[(h >> 4) as usize % riders.len()]);
                let runs = [0xffff_ffffu32, 0, 1, 2, 3, 4, 7];
                c.bus.write32(STATS, runs[(h >> 12) as usize % runs.len()]);
                c.bus
                    .write32(STATS + 0x70, if (h >> 16) & 1 != 0 { 3 } else { 2 });
                let events = [6u8, 0, 1, 6, 2];
                c.bus.write8(
                    0x0053_5bc8 + 0x48,
                    events[(h >> 20) as usize % events.len()],
                );
                let modes = [2u8, 0, 1, 3];
                c.bus
                    .write8(0x0053_5bc8 + 0x49, modes[(h >> 24) as usize % modes.len()]);
                let classes = [4u8, 5, 9, 10, 11, 0, 1];
                c.bus.write8(
                    0x0053_5bc8 + 0x4a,
                    classes[(h >> 28) as usize % classes.len()],
                );
                let places = [0u32, 1, 2, 3, 0, 4];
                c.bus
                    .write32(IFACE13 + 0x14, places[(h >> 32) as usize % places.len()]);
                let scores = [0u32, 0xffff_ffff, 5, 0x8000_0000];
                c.bus
                    .write32(IFACE8 + 0x18, scores[(h >> 48) as usize % scores.len()]);
                c.bus
                    .write32(IFACE8 + 0x1c, scores[(h >> 52) as usize % scores.len()]);
                c.bus.write32(APP + 0x8c, LOCALE);
                c.bus.write32(LOCALE + 4, LTABLE);
                c.bus
                    .write16(LTABLE + 0x20, ((((h >> 56) % 5) as i16 - 2) * 4) as u16);
                c.bus.write32(LTABLE + 0x24, fakes::FAKE + 0x130);
                // The score text format (every conversion the localisation uses and a few it
                // could), and the per-rider scores it prints (also negative).
                let formats: [&[u16]; 8] = [
                    &[0x25, 0x64],
                    &[0x25, 0x75, 0x20, 0x70, 0x74, 0x73],
                    &[0x53, 0x63, 0x6f, 0x72, 0x65, 0x3a, 0x20, 0x25, 0x35, 0x64],
                    &[0x25, 0x30, 0x38, 0x58, 0x20, 0x3042],
                    &[0x25, 0x2d, 0x36, 0x64, 0x7c],
                    &[0x31, 0x30, 0x30, 0x25, 0x25],
                    &[0x70, 0x6c, 0x61, 0x69, 0x6e],
                    &[0x25, 0x78, 0x20, 0x25, 0x25, 0x20, 0xe9],
                ];
                let format = formats[(h >> 8) as usize % formats.len()];
                for (i, unit) in format.iter().chain(&[0u16]).enumerate() {
                    c.bus.write16(FORMAT_TEXT + 2 * i as u32, *unit);
                }
                let values = [0u32, 1, 12345, 0xffff_ffff, 0x8000_0000, 99_999_999];
                for rider in 0..4u32 {
                    c.bus.write32(
                        0x0053_6640 + 4 * rider,
                        values[(h >> (36 + rider)) as usize % values.len()],
                    );
                }
            }
            _ => {}
        }
        // The manager is held typed, as in the game: a raw read of its words goes wrong.
        if matches!(entry, 0x001e_64c8 | 0x001e_5b80 | 0x001e_8200) {
            c.bus.write32(APP + app::MODE_MAN, STATS);
            crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, STATS);
        }
    }

    /// `StartMultiplayer`'s old `GetLocalAddr` call (real body, see `fake`) has no typed
    /// counterpart: its journal entry is dropped, its `NetConnStatus` call stays.
    fn local_addr_map(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == 0x0025_6038 {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    fn boundary(new: GuestFn, entry: u32, seeds: u32) {
        fakes::boundary_mapped(
            new,
            seeds,
            &|c, seed| setup(c, seed, entry),
            local_addr_map,
            &[],
        );
    }

    fn boundary_leaf(new: GuestFn, entry: u32, seeds: u32) {
        fakes::boundary_mapped(
            new,
            seeds,
            &|c, seed| setup(c, seed, entry),
            fakes::kernel_map,
            &[],
        );
    }

    // One test: the old generated body and the typed adapter, each followed by a store of `v0`
    // (the oracle compares RAM, so the result is compared too).
    macro_rules! boundary_test {
        ($test:ident, $generated:path, $adapter:ident, $entry:expr, $seeds:expr, $runner:ident) => {
            #[test]
            fn $test() {
                fn new(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                $runner(new, $entry, $seeds);
            }
        };
    }

    boundary_test!(
        t_0017d008_debugmenusetgamemode,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_set_game_mode_a,
        0x0017_d008,
        48,
        boundary
    );

    boundary_test!(
        t_0017d0a8_debugmenustartmultiplayer,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_start_multiplayer_a,
        0x0017_d0a8,
        64,
        boundary
    );

    boundary_test!(
        t_0017d1b8_debugmenudispatchitemaction,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_dispatch_item_action_a,
        0x0017_d1b8,
        48,
        boundary_leaf
    );

    boundary_test!(
        t_0017fe80_feuiinputisstart,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_start_a,
        0x0017_fe80,
        8,
        boundary
    );

    boundary_test!(
        t_0017fea0_feuiinputisselect,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_select_a,
        0x0017_fea0,
        8,
        boundary
    );

    boundary_test!(
        t_0017fec0_feuiinputisnext,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_next_a,
        0x0017_fec0,
        8,
        boundary
    );

    boundary_test!(
        t_0017fee0_feuiinputisprevious,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_previous_a,
        0x0017_fee0,
        8,
        boundary
    );

    boundary_test!(
        t_0017ff00_feuiinputisoption,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_option_a,
        0x0017_ff00,
        8,
        boundary
    );

    boundary_test!(
        t_0017ff20_feuiinputismisc,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_misc_a,
        0x0017_ff20,
        8,
        boundary
    );

    boundary_test!(
        t_0017ff40_feuiinputisnextheld,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_next_held_a,
        0x0017_ff40,
        8,
        boundary
    );

    boundary_test!(
        t_0017ff60_feuiinputispreviousheld,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_previous_held_a,
        0x0017_ff60,
        8,
        boundary
    );

    boundary_test!(
        t_0017ff80_feuiinputisoptionheld,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_option_held_a,
        0x0017_ff80,
        8,
        boundary
    );

    boundary_test!(
        t_0017ffa0_feuiinputismischeld,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_misc_held_a,
        0x0017_ffa0,
        8,
        boundary
    );

    boundary_test!(
        t_0017ffc0_feuiinputisnextreleased,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_next_released_a,
        0x0017_ffc0,
        8,
        boundary
    );

    boundary_test!(
        t_0017ffe0_feuiinputispreviousreleased,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_previous_released_a,
        0x0017_ffe0,
        8,
        boundary
    );

    boundary_test!(
        t_00180000_feuiinputisoptionreleased,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_option_released_a,
        0x0018_0000,
        8,
        boundary
    );

    boundary_test!(
        t_00180020_feuiinputismiscreleased,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_misc_released_a,
        0x0018_0020,
        8,
        boundary
    );

    boundary_test!(
        t_001800c0_feuiinputisupheld,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_up_held_a,
        0x0018_00c0,
        8,
        boundary
    );

    boundary_test!(
        t_001800e0_feuiinputisdownheld,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_down_held_a,
        0x0018_00e0,
        8,
        boundary
    );

    boundary_test!(
        t_00180100_feuiinputisleftheld,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_left_held_a,
        0x0018_0100,
        8,
        boundary
    );

    boundary_test!(
        t_00180120_feuiinputisrightheld,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_right_held_a,
        0x0018_0120,
        8,
        boundary
    );

    boundary_test!(
        t_00180140_feuiinputisrshift1,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_r_shift1_a,
        0x0018_0140,
        8,
        boundary
    );

    boundary_test!(
        t_00180180_feuiinputislshift1,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_l_shift1_a,
        0x0018_0180,
        8,
        boundary
    );

    boundary_test!(
        t_001801a0_feuiinputislshift2,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_l_shift2_a,
        0x0018_01a0,
        8,
        boundary
    );

    boundary_test!(
        t_001801c0_feuiinputisrshift1held,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_r_shift1_held_a,
        0x0018_01c0,
        8,
        boundary
    );

    boundary_test!(
        t_001801e0_feuiinputisrshift2held,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_r_shift2_held_a,
        0x0018_01e0,
        8,
        boundary
    );

    boundary_test!(
        t_00180200_feuiinputislshift1held,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_l_shift1_held_a,
        0x0018_0200,
        8,
        boundary
    );

    boundary_test!(
        t_00180220_feuiinputislshift2held,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_l_shift2_held_a,
        0x0018_0220,
        8,
        boundary
    );

    boundary_test!(
        t_00180300_feuiinputisanybutton,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_is_any_button_a,
        0x0018_0300,
        54,
        boundary
    );

    boundary_test!(
        t_00180478_feuiinputsetport,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_set_port_a,
        0x0018_0478,
        32,
        boundary_leaf
    );

    boundary_test!(
        t_00180498_feuiinputhasbinding,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_has_binding_a,
        0x0018_0498,
        32,
        boundary_leaf
    );

    boundary_test!(
        t_001804b8_feuiinputpollusbkeyboard,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_poll_usb_keyboard_a,
        0x0018_04b8,
        32,
        boundary
    );

    boundary_test!(
        t_001dd530_feuiinputdtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_dtor_a,
        0x001d_d530,
        32,
        boundary
    );

    boundary_test!(
        t_001dd560_feuiinputv41,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_v41_a,
        0x001d_d560,
        8,
        boundary_leaf
    );

    boundary_test!(
        t_001dd568_feuiinputv42,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_v42_a,
        0x001d_d568,
        8,
        boundary_leaf
    );

    boundary_test!(
        t_001dd570_feuiinputv43,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_input_v43_a,
        0x001d_d570,
        8,
        boundary_leaf
    );

    boundary_test!(
        t_001df380_cfestateriderbioctor2,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_bio_ctor_2_a,
        0x001d_f380,
        16,
        boundary
    );

    boundary_test!(
        t_001df3b8_cfestateriderbiodtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_bio_dtor_a,
        0x001d_f3b8,
        16,
        boundary
    );

    boundary_test!(
        t_001df630_cfestateonlineagreementtransitionout,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_agreement_transition_out_a,
        0x001d_f630,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001df828_cfestatenetcreateroompopupctor2,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_create_room_popup_ctor_2_a,
        0x001d_f828,
        16,
        boundary
    );

    boundary_test!(
        t_001df878_cfestatenetcreateroompopupdtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_create_room_popup_dtor_a,
        0x001d_f878,
        16,
        boundary
    );

    boundary_test!(
        t_001df8e0_cfestatenetcreateroompopuptransitionout,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_create_room_popup_transition_out_a,
        0x001d_f8e0,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001dfaf0_cfestaterewardgallerypostersctor2,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_posters_ctor_2_a,
        0x001d_faf0,
        16,
        boundary
    );

    boundary_test!(
        t_001dfb28_cfestaterewardgallerypostersdtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_posters_dtor_a,
        0x001d_fb28,
        16,
        boundary
    );

    boundary_test!(
        t_001dfb88_cfestaterewardgallerypostersgetitemrecord,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_posters_get_item_record_a,
        0x001d_fb88,
        16,
        boundary_leaf
    );

    boundary_test!(
        t_001dfb98_cfestaterewardgallerypostersgetitemprice,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_posters_get_item_price_a,
        0x001d_fb98,
        32,
        boundary_leaf
    );

    boundary_test!(
        t_001dfbb0_cfestaterewardgallerypostersgetitemfield0e,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_posters_get_item_field0e_a,
        0x001d_fbb0,
        16,
        boundary_leaf
    );

    boundary_test!(
        t_001dfbb8_cfestaterewardgallerypostersgetitemname,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_posters_get_item_name_a,
        0x001d_fbb8,
        8,
        boundary_leaf
    );

    boundary_test!(
        t_001dff00_cfestaterewardgallerycheatcharsctor2,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_cheat_chars_ctor_2_a,
        0x001d_ff00,
        16,
        boundary
    );

    boundary_test!(
        t_001dff38_cfestaterewardgallerycheatcharsdtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_cheat_chars_dtor_a,
        0x001d_ff38,
        16,
        boundary
    );

    boundary_test!(
        t_001dff98_cfestaterewardgallerycheatcharsgetitemrecord,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_cheat_chars_get_item_record_a,
        0x001d_ff98,
        16,
        boundary_leaf
    );

    boundary_test!(
        t_001dffa8_cfestaterewardgallerycheatcharsgetitemprice,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_cheat_chars_get_item_price_a,
        0x001d_ffa8,
        32,
        boundary_leaf
    );

    boundary_test!(
        t_001dffc0_cfestaterewardgallerycheatcharsgetitemfield0e,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_cheat_chars_get_item_field0e_a,
        0x001d_ffc0,
        16,
        boundary_leaf
    );

    boundary_test!(
        t_001dffc8_cfestaterewardgallerycheatcharsgetitemname,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_cheat_chars_get_item_name_a,
        0x001d_ffc8,
        8,
        boundary_leaf
    );

    boundary_test!(
        t_001e0b28_cfestatenetconfigctor2,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_ctor_2_a,
        0x001e_0b28,
        16,
        boundary
    );

    boundary_test!(
        t_001e0ba0_cfestatenetconfigv32,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_v32_a,
        0x001e_0ba0,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e0ba8_cfestatenetconfigv29,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_v29_a,
        0x001e_0ba8,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e0c30_cfestateauthdnaserrorctor2,
        ssx3_game_base::difftest::fakes::deleted_body,
        auth_dnas_error_ctor_2_a,
        0x001e_0c30,
        16,
        boundary
    );

    boundary_test!(
        t_001e0c78_cfestateauthdnaserrortransitionout,
        ssx3_game_base::difftest::fakes::deleted_body,
        auth_dnas_error_transition_out_a,
        0x001e_0c78,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e0c80_cfestateauthdnaserrorv32,
        ssx3_game_base::difftest::fakes::deleted_body,
        auth_dnas_error_v32_a,
        0x001e_0c80,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e0c88_cfestateauthdnaserrorv29,
        ssx3_game_base::difftest::fakes::deleted_body,
        auth_dnas_error_v29_a,
        0x001e_0c88,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e0ec8_cfestatenetnewsdtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_news_dtor_a,
        0x001e_0ec8,
        16,
        boundary
    );

    boundary_test!(
        t_001e0ef0_cfestatenetnewstransitionout,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_news_transition_out_a,
        0x001e_0ef0,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e0ef8_cfestatereloginctor2,
        ssx3_game_base::difftest::fakes::deleted_body,
        relogin_ctor_2_a,
        0x001e_0ef8,
        16,
        boundary
    );

    boundary_test!(
        t_001e0f30_cfestaterelogindtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        relogin_dtor_a,
        0x001e_0f30,
        16,
        boundary
    );

    boundary_test!(
        t_001e0f58_cfestaterelogintransitionout,
        ssx3_game_base::difftest::fakes::deleted_body,
        relogin_transition_out_a,
        0x001e_0f58,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e1048_uisoundbasedtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_sound_base_dtor_a,
        0x001e_1048,
        32,
        boundary
    );

    boundary_test!(
        t_001e1078_uisoundbaseplaysound,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_sound_base_play_sound_a,
        0x001e_1078,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e1080_uisoundbasev03,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_sound_base_v03_a,
        0x001e_1080,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e1088_uisoundbasev04,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_sound_base_v04_a,
        0x001e_1088,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e10b8_uicustombasedtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_custom_base_dtor_a,
        0x001e_10b8,
        32,
        boundary
    );

    boundary_test!(
        t_001e10e8_uicustombasev02,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_custom_base_v02_a,
        0x001e_10e8,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e10f0_uicustombasev03,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_custom_base_v03_a,
        0x001e_10f0,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e10f8_uicustombasecreatestate,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_custom_base_create_state_a,
        0x001e_10f8,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e1100_uicustombasev05,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_custom_base_v05_a,
        0x001e_1100,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e5b80_ovscreenfreestylestandingsinit,
        ssx3_game_base::difftest::fakes::deleted_body,
        freestyle_standings_init_a,
        0x001e_5b80,
        960,
        boundary
    );

    boundary_test!(
        t_0017c5f8_debugmenurender,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_render_a,
        0x0017_c5f8,
        96,
        boundary
    );

    boundary_test!(
        t_001e8200_ovscreenfinishov2init,
        ssx3_game_base::difftest::fakes::deleted_body,
        finish_ov2_init_a,
        0x001e_8200,
        2900,
        boundary
    );

    boundary_test!(
        t_001e64a8_ovscreenfreestylestandingsupdate,
        ssx3_game_base::difftest::fakes::deleted_body,
        freestyle_standings_update_a,
        0x001e_64a8,
        16,
        boundary
    );

    boundary_test!(
        t_001e64c8_ovscreenfreestylestandingsonactivate,
        ssx3_game_base::difftest::fakes::deleted_body,
        freestyle_standings_on_activate_a,
        0x001e_64c8,
        32,
        boundary
    );

    boundary_test!(
        t_001e65b8_ovscreenfreestylestandingshandleinput,
        ssx3_game_base::difftest::fakes::deleted_body,
        freestyle_standings_handle_input_a,
        0x001e_65b8,
        48,
        boundary
    );

    boundary_test!(
        t_001e6630_ovscreenfreestylestandingsonwidgetnotify,
        ssx3_game_base::difftest::fakes::deleted_body,
        freestyle_standings_on_widget_notify_a,
        0x001e_6630,
        16,
        boundary_leaf
    );

    boundary_test!(
        t_001e6640_ovscreenfreestylestandingsonwidgetaction,
        ssx3_game_base::difftest::fakes::deleted_body,
        freestyle_standings_on_widget_action_a,
        0x001e_6640,
        32,
        boundary_leaf
    );

    boundary_test!(
        t_001e87b8_ovscreenfinishov2update,
        ssx3_game_base::difftest::fakes::deleted_body,
        finish_ov2_update_a,
        0x001e_87b8,
        96,
        boundary
    );

    boundary_test!(
        t_001e8880_ovscreenfinishov2onwidgetaction,
        ssx3_game_base::difftest::fakes::deleted_body,
        finish_ov2_on_widget_action_a,
        0x001e_8880,
        96,
        boundary
    );

    boundary_test!(
        t_001e88f0_ovscreenfinishov2onevent,
        ssx3_game_base::difftest::fakes::deleted_body,
        finish_ov2_on_event_a,
        0x001e_88f0,
        16,
        boundary_leaf
    );

    boundary_test!(
        t_001e8f00_ovscreenmultiplayerstandingsinit,
        ssx3_game_base::difftest::fakes::deleted_body,
        multiplayer_standings_init_a,
        0x001e_8f00,
        24,
        boundary
    );

    boundary_test!(
        t_001e8fc0_ovscreenmultiplayerstandingsemptyhook,
        ssx3_game_base::difftest::fakes::deleted_body,
        multiplayer_standings_empty_hook_a,
        0x001e_8fc0,
        4,
        boundary_leaf
    );

    boundary_test!(
        t_001e8fc8_ovscreenmultiplayerstandingsonwidgetaction,
        ssx3_game_base::difftest::fakes::deleted_body,
        multiplayer_standings_on_widget_action_a,
        0x001e_8fc8,
        32,
        boundary_leaf
    );

    boundary_test!(
        t_0021cce0_ovscreenfreestylestandingsdtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        freestyle_standings_dtor_a,
        0x0021_cce0,
        16,
        boundary
    );

    boundary_test!(
        t_0021cd08_ovscreenfreestylestandingsctor,
        ssx3_game_base::difftest::fakes::deleted_body,
        freestyle_standings_ctor_a,
        0x0021_cd08,
        16,
        boundary
    );

    boundary_test!(
        t_0021cf38_ovscreenfinishov2dtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        finish_ov2_dtor_a,
        0x0021_cf38,
        16,
        boundary
    );

    boundary_test!(
        t_0021cf60_ovscreenfinishov2ctor,
        ssx3_game_base::difftest::fakes::deleted_body,
        finish_ov2_ctor_a,
        0x0021_cf60,
        16,
        boundary
    );

    boundary_test!(
        t_0021cfe0_ovscreenmultiplayerstandingsdtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        multiplayer_standings_dtor_a,
        0x0021_cfe0,
        16,
        boundary
    );

    boundary_test!(
        t_0021d008_ovscreenmultiplayerstandingsctor,
        ssx3_game_base::difftest::fakes::deleted_body,
        multiplayer_standings_ctor_a,
        0x0021_d008,
        16,
        boundary
    );

    fakes::child_callees! { no_callees: }

    /// With the delete flag and without; `operator delete` unwinds.
    #[test]
    fn feui_input_dtor_unwinds() {
        fakes::in_child(module_path!(), "feui_input_dtor_unwinds", || {
            fakes::boundary_unwinding(feui_input_dtor_a, 100, &|c, seed| {
                c.pc = 0x001d_d530;
                let mut r = fakes::machine(c, seed, 0x1d_d530, 1);
                no_callees();
                c.g[A0][0] = (difftest::DATA + 0x4_0100) as u64;
                c.g[A1][0] = (r.next_u32() & !1 | (seed & 1)) as u64;
            });
        });
    }
}
