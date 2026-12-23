//! n19 writer 3: `OVScreenSaveRecords_Init`, `OVScreenMultiFreestylePre_TransitionIn`,
//! `OVScreenPauseFreeride_OnWidgetAction`, `OVScreenMultiFreestylePre_Init` and
//! `OVScreenRacePre_Init`, five of the overlay-screen functions the n17 and n18 writers left
//! legacy for budget. The three HUD draw functions and `OVScreenRewardList_GetEntryText` stay
//! legacy with their exact frontier (`target/gate/native/n19/festatesskip_3/report.txt`).
//!
//! Persistent guest layouts (the screen objects, the widgets, the global words) keep their
//! addresses and field offsets and are reached through named offsets; every temporary is a Rust
//! local. Calls into code that is not typed here stay address bridges that prepare the argument
//! lanes the old body had defined. The private `sprintf` + `StrHash` of a stack buffer is folded
//! into the native `str_hash_bytes`; `OVScreenRacePre_Init` also builds its title (owned UTF-16
//! formatter) and its `rider%d` / `"%s (%s)"` texts (owned `sprintf`) as Rust values and only lends
//! copies to the two register-level setters. Nothing here charges cycles, opens guest stack frames or
//! services kernel objects.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored
//! adapters are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use crate::ui_boundaries::str_hash_bytes;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, SP, T0, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_sys::printf::{sprintf_guest_format, Arg};
use ssx3_game_sys::wprintf::{ustr_sprintf_ascii_checked, WArg};

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers (this file only).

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

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table `table`: the adjusted
/// `this` and the target (delta, then target, as the compiled code reads them).
fn slot_of(c: &mut Cpu, table: u32, object: u64, slot: u32) -> (u64, u32) {
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Call the virtual method at byte offset `slot` of `object`'s table (the table pointer at
/// `object + vtable_field`, read now); `this = object + delta`, `args` follow in a1...
fn vcall(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32, args: &[u64]) -> R<u64> {
    let table = rd(c, object, vtable_field) as u32;
    vcall_in(c, table, object, slot, args)
}

/// [`vcall`] with the table pointer already read.
fn vcall_in(c: &mut Cpu, table: u32, object: u64, slot: u32, args: &[u64]) -> R<u64> {
    let (receiver, target) = slot_of(c, table, object, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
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

/// Runs `f` with `bytes` of scratch below the stack pointer (the text buffers a chain of legacy
/// string callees fill and read; the typed body itself never reads them) and restores the stack
/// pointer afterwards. The size is the old frame's: `sp` up to its lowest register save.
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

/// The localised string for the key `name` (`SSXApp->FELocale->getStringByHash(StrHash(name))`):
/// the object, its table and the slot's delta are read before the hash call, the slot's target
/// after it, as the compiled code does; the receiver is `locale + delta` and the hash the second
/// argument. Returns the callee's `v0`.
fn locale_text(c: &mut Cpu, name: u32) -> R<u64> {
    let app = gpw(c, GP_APP);
    let locale = rd(c, app, 0x8c);
    let table = rd(c, locale, 4);
    let delta = c.lh(at(table, 0x20));
    let receiver = add32(locale, delta as u32);
    let hash = call(c, STR_HASH, &[name as u64])?;
    let target = rd(c, table, 0x24) as u32;
    call(c, target, &[receiver, hash])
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

/// A typed body that calls guest code and either returns `v0` or leaves it as the caller had it
/// (`None`: no instruction of that path wrote `v0`).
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

// ---------------------------------------------------------------------------------------------
// Shared constants.

/// The UI object vtable pointer (`+8`), the state's engine (`+0x10`) and its screen (`+0x40`).
const VTABLE: u32 = 0x08;
const ENGINE: u32 = 0x10;
const SCREEN: u32 = 0x40;
/// `SSXApp` (`gp - 0x848`).
const GP_APP: i32 = -0x848;

const STR_HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const FIND_OBJECT: u32 = 0x0039_d860;
const SET_ASCII: u32 = 0x003a_0c50;
const SET_TEXT_ID: u32 = 0x003a_1000;
const OV_STATE_INIT: u32 = 0x0020_a380;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;

/// The widget virtual slots: `+0x40` (enable), `+0x48` (visible), `+0x58` (the state name).
const SLOT_ENABLE: u32 = 0x40;
const SLOT_VISIBLE: u32 = 0x48;
const SLOT_STATE: u32 = 0x58;
/// `UIObject +0x18`: the widget's index.
const WIDGET_INDEX: u32 = 0x18;

// ---------------------------------------------------------------------------------------------
// OVScreenSaveRecords_Init (0x1fe9a8; ovstatepause.cpp).

/// The save-records screen's names: its screen, the percentage text (emptied), the two titles,
/// the help text and the card info (emptied), the second screen.
const SR_SCREEN_NAME: u32 = la(0x0047_0000, 0xe0);
const SR_PERCENTAGE: u32 = la(0x0047_0000, 0xf0);
const SR_TITLE_REPLAY: u32 = la(0x0047_0000, 0x100);
const SR_TITLE_RECORDS: u32 = la(0x0047_0000, 0x118);
const SR_HELPTEXT: u32 = la(0x0047_0000, -0x1608);
const SR_CARD_INFO: u32 = la(0x0047_0000, 0x130);
const SR_DARK_SCREEN: u32 = la(0x0047_0000, -0x1c88);
/// The empty string both text widgets are set to.
const EMPTY_TEXT: u32 = la(0x004a_0000, 0x2560);
/// The widget `+0x18` the first memory-card slot gets cleared.
const SLOT_VALUE: u32 = 0x18;

/// `OVScreenSaveRecords_Init(this)`: creates the screen (kept at `+0x40`; started when it
/// exists) and, when it exists, empties the percentage text and the card info, hides the replay
/// title, shows the records title and the help text, and walks the four memory-card slots: the
/// slot widget (`"%dmemory card"`) of slot 1 gets its value word cleared, the others are enabled
/// and hidden; the number widget (`"%d"`) of slots 2 to 4 is hidden. Then the dark overlay
/// screen is created and started, and the overlay init answers. `sprintf` and the `StrHash` of
/// the private name buffer are folded into native code. Returns the overlay init's `v0`.
pub fn save_records_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[SR_SCREEN_NAME as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
        let widget = find_named(c, this, SR_PERCENTAGE)?;
        call(c, SET_ASCII, &[widget, EMPTY_TEXT as u64])?;
        let widget = find_named(c, this, SR_TITLE_REPLAY)?;
        wcall(c, widget, SLOT_VISIBLE, &[0])?;
        let widget = find_named(c, this, SR_TITLE_RECORDS)?;
        wcall(c, widget, SLOT_VISIBLE, &[1])?;
        let widget = find_named(c, this, SR_HELPTEXT)?;
        wcall(c, widget, SLOT_VISIBLE, &[1])?;
        let widget = find_named(c, this, SR_CARD_INFO)?;
        call(c, SET_ASCII, &[widget, EMPTY_TEXT as u64])?;
        for slot in 1..=4u32 {
            // `sprintf(name, "%dmemory card", slot)` and its `StrHash`, folded.
            let hash = sx(str_hash_bytes(format!("{slot}memory card").as_bytes()));
            let screen = rd(c, this, SCREEN);
            let widget = call(c, FIND_OBJECT, &[screen, hash])?;
            if slot == 1 {
                wr(c, widget, SLOT_VALUE, 0);
            } else {
                wcall(c, widget, SLOT_ENABLE, &[1])?;
                wcall(c, widget, SLOT_VISIBLE, &[0])?;
            }
            // `sprintf(name, "%d", slot)` and its `StrHash`, folded.
            let hash = sx(str_hash_bytes(format!("{slot}").as_bytes()));
            let screen = rd(c, this, SCREEN);
            let widget = call(c, FIND_OBJECT, &[screen, hash])?;
            if slot >= 2 {
                wcall(c, widget, SLOT_VISIBLE, &[0])?;
            }
        }
    }
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[SR_DARK_SCREEN as u64])?;
    let overlay = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    if overlay != 0 {
        call(c, START_SCREEN, &[overlay, 0, 0])?;
    }
    call(c, OV_STATE_INIT, &[this])
}
value_adapter!(save_records_init_a, save_records_init, this = 0);

// ---------------------------------------------------------------------------------------------
// OVScreenMultiFreestylePre_TransitionIn (0x1fcec0).

/// `0x535c10`: the pre-event state's mode byte.
const PRE_MODE: u32 = la(0x0053_0000, 0x5c10);

/// Moves the three-float position at `+0x44` of the screen widget named `name` along `axis`
/// (0: x, 1: y) by `delta` (the FPU add; a subtract passes the negated PS2 float).
fn nudge_widget(c: &mut Cpu, this: u64, name: u32, axis: u32, delta: FpuF32, sub: bool) -> R<()> {
    let widget = find_named(c, this, name)?;
    let base = at(widget, 0x44);
    let x = FpuF32(c.lw(base) as u32);
    let y = FpuF32(c.lw(base + 4) as u32);
    let z = c.lw(base + 8);
    let moved = |v: FpuF32| if sub { v - delta } else { v + delta };
    let (x, y) = if axis == 0 {
        (moved(x), y)
    } else {
        (x, moved(y))
    };
    c.sw(base, x.0 as u64);
    c.sw(base + 4, y.0 as u64);
    c.sw(base + 8, z);
    Ok(())
}

/// `OVScreenMultiFreestylePre_TransitionIn(this, active)`: with `active`, the back-end library's
/// interface 0 is fetched (the answer is not used), then by the pre-event mode byte: modes 2 and
/// 3 move the `screendata` widget's x by 130.0; modes 5 and 6 move three widgets' y (+40.0,
/// +67.0, -48.0). Returns 0.
pub fn mfpre_transition_in(c: &mut Cpu, this: u64, active: u64) -> R<u64> {
    if active == 0 {
        return Ok(0);
    }
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 0])?;
    let mode = c.lb(PRE_MODE) as u32;
    if mode.wrapping_sub(2) < 2 {
        nudge_widget(
            c,
            this,
            la(0x0047_0000, -0x1778),
            0,
            FpuF32(0x4302_0000),
            false,
        )?;
    } else if mode.wrapping_sub(5) < 2 {
        nudge_widget(
            c,
            this,
            la(0x004a_0000, 0x2548),
            1,
            FpuF32(0x4220_0000),
            false,
        )?;
        nudge_widget(
            c,
            this,
            la(0x0047_0000, -0x150),
            1,
            FpuF32(0x4286_0000),
            false,
        )?;
        nudge_widget(
            c,
            this,
            la(0x0047_0000, -0x140),
            1,
            FpuF32(0x4240_0000),
            true,
        )?;
    }
    Ok(0)
}
value_adapter!(
    mfpre_transition_in_a,
    mfpre_transition_in,
    this = 0,
    active = 1
);

// ---------------------------------------------------------------------------------------------
// OVScreenPauseFreeride_OnWidgetAction (0x1f8948; ovtemplatepausemenu.cpp).

/// The pause menu's words: `gp - 0x204` the pending pause screen (`+0x64`/`+0x68` its timers),
/// `gp - 0x69c` the game-mode stack depth, `gp - 0x6a0` the current game mode, `gp - 0x9e8` a
/// flag set before opening screen 0x17, `gp - 0xb5c` a mode set before screen 0x21, `gp - 0xc88`
/// the byte the press stores.
const GP_PAUSE_SCREEN: i32 = -0x204;
const GP_MODE_DEPTH: i32 = -0x69c;
const GP_MODE: i32 = -0x6a0;
const GP_FLAG_9E8: i32 = -0x9e8;
const GP_MODE_B5C: i32 = -0xb5c;
const GP_BYTE_C88: i32 = -0xc88;
/// `gp + 0x2968`: the fallback object when the engine has no custom one at `+0x14`.
const GP_FALLBACK_OBJECT: i32 = 0x2968;
/// The game-mode stack (`0x5366e8`, one word per depth) and the mode table (`0x4428f0`).
const MODE_STACK: u32 = la(0x0053_0000, 0x66e8);
const MODE_TABLE: u32 = la(0x0044_0000, 0x28f0);
/// The help-text key pointers (`0x441bf8`, one word per widget index).
const HELP_KEYS: u32 = la(0x0044_0000, 0x1bf8);

const PDA_CLOSE: u32 = 0x0020_d190;
const POP_STATE: u32 = 0x0039_f190;
const PUSH_POPUP: u32 = 0x0039_f320;
const GAME_UI_OPEN: u32 = 0x0020_ab50;
const PAUSE_STOP: u32 = 0x0025_8790;
const CAMERA_MANAGER: u32 = 0x0028_b180;
const CAMERA_ACTION: u32 = 0x0028_9bb8;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const POPUP_CTOR: u32 = 0x0019_5ff0;
const GET_SCREEN_ID: u32 = 0x0039_c778;
const PLAY_ICON_ANIM: u32 = 0x001f_8df8;

/// The help-text widget's name (`0x4a2480`), the menu object's name (`0x4a2470`), the string the
/// press asks the screen for (`0x46f850`) and the popup's allocation name (`0x46f860`).
const STR_HELP_TEXT: u32 = la(0x004a_0000, 0x2480);
const STR_MENU: u32 = la(0x004a_0000, 0x2470);
const STR_PRESS: u32 = la(0x0047_0000, -0x7b0);
const STR_POPUP: u32 = la(0x0047_0000, -0x7a0);

/// Index of the screen's per-widget flag cell: `this + 4 * widget.index + 0xd8`.
fn flag_cell(this: u64, widget_index: u64) -> u32 {
    at(add32(this, (widget_index as u32) << 2), 0xd8)
}

/// The widget's state change (virtual slot `+0x58`) with the name `on` when the widget's flag
/// cell is set and `off` when it is clear, answered by `this + 0xd0` (read after the call).
fn set_state(c: &mut Cpu, this: u64, widget: u64, on: u32, off: u32) -> R<u64> {
    let index = rd(c, widget, WIDGET_INDEX);
    let flag = c.lw(flag_cell(this, index));
    let name = if flag == 0 { off } else { on };
    wcall(c, widget, SLOT_STATE, &[name as u64])?;
    Ok(rd(c, this, 0xd0))
}

/// The icon animation (`OVScreenPauseFreeride_PlayIconAnim(this, index, flag)`) of the widget's
/// index, when the screen's `+0xd0` word is clear.
fn play_anim(c: &mut Cpu, this: u64, widget: u64, flag: u64) -> R<u64> {
    let index = rd(c, widget, WIDGET_INDEX);
    call(c, PLAY_ICON_ANIM, &[this, index, flag])
}

/// The key of the help text for the pressed widget: the text widget is looked up by name on the
/// screen of `this + 0xc0` and set to the key `HELP_KEYS[widget.index]`. Returns the
/// `SetTextId`'s `v0`, or `0x440000` when the widget is missing.
fn help_text(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let hash = call(c, STR_HASH, &[STR_HELP_TEXT as u64])?;
    let screen = rd(c, this, 0xc0);
    let found = call(c, FIND_OBJECT, &[screen, hash])?;
    if found == 0 {
        return Ok(0x0044_0000);
    }
    let index = rd(c, widget, WIDGET_INDEX);
    let key = c.lw(at(add32(HELP_KEYS as u64, (index as u32) << 2), 0));
    let hash = call(c, STR_HASH, &[key])?;
    call(c, SET_TEXT_ID, &[found, hash])
}

/// Action 1 (focus gained): while the screen's `+0xd0` word is clear, the widget switches to
/// its state (its flag cell picks the name `0x4c8af8` or `0x4c8ae8`) and, when `+0xd0` is still
/// clear, plays its icon animation forward; then the help text is set.
fn action_focus(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    if rd(c, this, 0xd0) == 0 {
        let done = set_state(
            c,
            this,
            widget,
            la(0x004d_0000, -0x7508),
            la(0x004d_0000, -0x7518),
        )?;
        if done == 0 {
            play_anim(c, this, widget, 1)?;
        }
    }
    help_text(c, this, widget)
}

/// Action 2 (focus lost): when the screen's `+0xd0` word is clear, the widget switches to its
/// state (`0x4c8b18` / `0x4c8b08`) and, when `+0xd0` is still clear, plays its icon animation
/// backward. Returns the last call's `v0`, or `+0xd0` when it is set.
fn action_blur(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let done = rd(c, this, 0xd0);
    if done != 0 {
        return Ok(done);
    }
    let done = set_state(
        c,
        this,
        widget,
        la(0x004d_0000, -0x74e8),
        la(0x004d_0000, -0x74f8),
    )?;
    if done != 0 {
        return Ok(done);
    }
    play_anim(c, this, widget, 0)
}

/// Stops the pending pause screen (`0x258790(screen, 0)`) and sets its two timers to -1.
fn stop_pause_screen(c: &mut Cpu) -> R<()> {
    let pause = gpw(c, GP_PAUSE_SCREEN);
    if pause != 0 {
        call(c, PAUSE_STOP, &[pause, 0])?;
        let pause = gpw(c, GP_PAUSE_SCREEN);
        wr(c, pause, 0x64, u64::MAX);
        wr(c, pause, 0x68, u64::MAX);
    }
    Ok(())
}

/// The camera manager's action (`0x289bb8(0x28b180())`), the tail every close path ends with.
fn camera_tail(c: &mut Cpu) -> R<u64> {
    let manager = call(c, CAMERA_MANAGER, &[])?;
    call(c, CAMERA_ACTION, &[manager])
}

/// Pops the game-mode stack once: the depth word loses one and the mode becomes the table entry
/// of the stack's new top. Returns the depth read first (the caller pops before or after the
/// engine's state pop, as the compiled code does).
fn pop_mode_stack(c: &mut Cpu) -> u64 {
    let depth = gpw(c, GP_MODE_DEPTH);
    let depth = add32(depth, 0xffff_ffff);
    let address = gp_at(c, GP_MODE_DEPTH);
    c.sw(address, depth);
    let entry = c.lw(at(add32(MODE_STACK as u64, (depth as u32) << 2), 0));
    let mode = c.lw(at(add32(MODE_TABLE as u64, (entry as u32) << 2), 0));
    let address = gp_at(c, GP_MODE);
    c.sw(address, mode);
    mode
}

/// Press of the first button (the pause close of widget index 1): stop the pending pause screen,
/// close the PDA template, pop the engine's state, pop the mode stack, then the camera action.
fn close_pop_first(c: &mut Cpu, this: u64) -> R<u64> {
    stop_pause_screen(c)?;
    call(c, PDA_CLOSE, &[])?;
    let engine = rd(c, this, ENGINE);
    call(c, POP_STATE, &[addi(engine, 0x18), 1])?;
    pop_mode_stack(c);
    camera_tail(c)
}

/// Action 6 and press of widget index 13: as [`close_pop_first`] but the mode stack is popped
/// before the engine's state (the store of the new mode sits in the call's delay slot).
fn close_pop_last(c: &mut Cpu, this: u64) -> R<u64> {
    stop_pause_screen(c)?;
    call(c, PDA_CLOSE, &[])?;
    let depth = gpw(c, GP_MODE_DEPTH);
    let engine = rd(c, this, ENGINE);
    let depth = add32(depth, 0xffff_ffff);
    let entry = c.lw(at(add32(MODE_STACK as u64, (depth as u32) << 2), 0));
    let address = gp_at(c, GP_MODE_DEPTH);
    c.sw(address, depth);
    let mode = c.lw(at(add32(MODE_TABLE as u64, (entry as u32) << 2), 0));
    let address = gp_at(c, GP_MODE);
    c.sw(address, mode);
    call(c, POP_STATE, &[addi(engine, 0x18), 1])?;
    camera_tail(c)
}

/// Widget index 4: allocates the popup (`0x80` bytes named `0x46f860`), constructs it on the
/// application's manager object, sets the phase bits of its state word (`+0x1c`: bits 8 to 13
/// become `1`) and pushes it on the manager's popup list. Returns the push's `v0`.
fn open_popup(c: &mut Cpu) -> R<u64> {
    let app = gpw(c, GP_APP);
    let manager = rd(c, app, 0x84);
    let owner = sx(c.read_object::<GameModule, _>(manager as u32, |g| g.ui_engine));
    let memory = call(c, MEM_ALLOC_NAMED, &[0x80, STR_POPUP as u64, 0, 0])?;
    let popup = call(c, POPUP_CTOR, &[memory, owner, 0, 0])?;
    let state = rd(c, popup, 0x1c);
    wr(c, popup, 0x1c, (state & 0xffff_ffff_ffff_c0ff) | 0x100);
    call(c, PUSH_POPUP, &[addi(owner, 0x18), popup, 0, 0])
}

/// Action 5 (press): the engine's custom object (`+0x14`, else the fallback at `gp + 0x2968`) is
/// notified through its virtual slot `+0x10` (the state 4 when the widget's flag cell is clear,
/// where it stops; else 6); the pressed screen id is stored to `gp - 0xc88`, the screen of
/// `str_press` is started, the screen's `+0xd0` word is set, and the widget's index chooses the
/// screen to open or the close path (indices 1 to 13).
fn action_press(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let custom = rd(c, engine, 0x14);
    let object = if custom != 0 {
        custom
    } else {
        sx(gp_at(c, GP_FALLBACK_OBJECT))
    };
    let hash = call(c, STR_HASH, &[STR_MENU as u64])?;
    let screen = rd(c, this, 0xc0);
    let found = call(c, FIND_OBJECT, &[screen, hash])?;
    let index = rd(c, widget, WIDGET_INDEX);
    let flag = c.lw(flag_cell(this, index));
    let table = rd(c, object, 0) as u32;
    if flag == 0 {
        return vcall_in(c, table, object, 0x10, &[4]);
    }
    vcall_in(c, table, object, 0x10, &[6])?;
    let byte = c.lbu(at(found, 0x95));
    let address = gp_at(c, GP_BYTE_C88);
    c.sb(address, byte);
    let hash = call(c, STR_HASH, &[STR_PRESS as u64])?;
    let screen = rd(c, this, 0xc0);
    let id = call(c, GET_SCREEN_ID, &[screen, hash])?;
    let screen = rd(c, this, 0xc0);
    call(c, START_SCREEN, &[screen, id & 0xffff, 1])?;
    wr(c, this, 0xd0, 1);
    let index = rd(c, widget, WIDGET_INDEX);
    let slot = add32(index, 0xffff_ffff);
    if slot >= 0xd {
        return Ok(0x0047_0000);
    }
    match slot {
        0 => close_pop_first(c, this),
        1 => {
            let address = gp_at(c, GP_FLAG_9E8);
            c.sw(address, 1);
            call(c, GAME_UI_OPEN, &[0x17])
        }
        2 => call(c, GAME_UI_OPEN, &[0x07]),
        3 => open_popup(c),
        4 => call(c, GAME_UI_OPEN, &[0x18]),
        5 => call(c, GAME_UI_OPEN, &[0x1c]),
        6 => call(c, GAME_UI_OPEN, &[0x19]),
        7 => call(c, GAME_UI_OPEN, &[0x1a]),
        8 => call(c, GAME_UI_OPEN, &[0x1b]),
        9 => call(c, GAME_UI_OPEN, &[0x20]),
        10 => {
            let address = gp_at(c, GP_MODE_B5C);
            c.sw(address, 2);
            call(c, GAME_UI_OPEN, &[0x21])
        }
        11 => call(c, GAME_UI_OPEN, &[0x22]),
        _ => close_pop_last(c, this),
    }
}

/// `OVScreenPauseFreeride_OnWidgetAction(this, widget, action)`: `None` (no widget) leaves `v0`
/// as the caller had it. Actions 1 to 8 (anything else answers `0x470000`): 1 focus gained,
/// 2 focus lost, 5 press, 6 close; 3, 4, 7 and 8 do nothing (they answer the jump table's
/// address `0x46f880`).
pub fn pause_freeride_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    let index = add32(action, 0xffff_ffff);
    if index >= 8 {
        return Ok(Some(0x0047_0000));
    }
    let answer = match index {
        0 => action_focus(c, this, widget)?,
        1 => action_blur(c, this, widget)?,
        4 => action_press(c, this, widget)?,
        5 => close_pop_last(c, this)?,
        _ => la(0x0047_0000, -0x780) as u64,
    };
    Ok(Some(answer))
}
option_adapter!(
    pause_freeride_on_widget_action_a,
    pause_freeride_on_widget_action,
    this = 0,
    widget = 1,
    action = 2
);

// ---------------------------------------------------------------------------------------------
// OVScreenRewardList_TransitionIn (0x1fff78; ovstatepause.cpp).

/// `0x535c12`: the pre-event state's event kind byte (the mode byte `0x535c10` is `PRE_MODE`).
const PRE_EVENT: u32 = la(0x0053_0000, 0x5c12);
/// The reward screen's "transition done" word.
const RL_DONE: u32 = 0x48;

const TRACK_NAME: u32 = 0x0014_4bf0;
const GET_HUMAN_RIDER: u32 = 0x0014_6e98;
const DISPLAY_NAME: u32 = 0x0014_ee58;
const EVENT_NAME_TEXT: u32 = 0x001f_d190;
const WIDE_COPY: u32 = 0x002c_2508;
const WIDE_FROM_ASCII: u32 = 0x002c_2540;
const WIDE_SPRINTF: u32 = 0x002c_26d0;
const WIDE_FORMAT: u32 = 0x002c_27c0;
const SET_WIDE: u32 = 0x003a_0e90;

/// The formats: `"%S - Jam"`, `"%S - %s"`, `"%S"`; the widgets `title_rewardlisting` and `1text`;
/// the key `kT_OVRCMNCongratUser`.
const STR_JAM_FORMAT: u32 = la(0x0047_0000, -0xae0);
const STR_NAME_FORMAT: u32 = la(0x004a_0000, 0x2400);
const STR_NAME_ONLY: u32 = la(0x004a_0000, 0x2590);
const STR_TITLE_WIDGET: u32 = la(0x0047_0000, 0x468);
const STR_TEXT_WIDGET: u32 = la(0x004a_0000, 0x2588);
const STR_CONGRATS: u32 = la(0x0047_0000, 0x480);
/// The locale keys of the mode byte's value 0..5 (`0x4704a0` jump table: 0 and 5 the same key,
/// 4 none).
const MODE_KEYS: [u32; 6] = [
    la(0x0047_0000, -0x1ab8),
    la(0x0047_0000, -0x1c68),
    la(0x0047_0000, -0x1c58),
    la(0x0047_0000, -0x1c40),
    0,
    la(0x0047_0000, -0x1ab8),
];
/// The scratch the old frame gave its four wide-text buffers (`sp`, `sp + 0xd0`, `sp + 0xf0`,
/// `sp + 0x1c0`): the frame's lowest register save is at `sp + 0x200`.
const RL_FRAME: u32 = 0x200;
const RL_BUF_TITLE: u32 = 0x000;
const RL_BUF_FORMAT: u32 = 0x0d0;
const RL_BUF_CONGRATS: u32 = 0x0f0;
const RL_BUF_NAME: u32 = 0x1c0;

/// `OVScreenRewardList_TransitionIn(this)`: once (the done word `+0x48` is set at the end): the
/// title text on `title_rewardlisting`, by the event kind byte (5: `"%S - Jam"` with the track
/// name; 6 to 11: the event-name text; else `"%S - %s"` with the track name and the mode's
/// locale text) and the congratulation text on `1text` (the human rider's name through `"%S"`,
/// into the locale's `kT_OVRCMNCongratUser` format). The wide text buffers are scratch the
/// legacy string callees fill and read in turn; this body never reads them. Returns 0.
pub fn reward_list_transition_in(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, RL_DONE) == 0 {
        let library = call(c, BE_GET_INSTANCE, &[])?;
        let names = call(c, BE_GET_INTERFACE, &[library, 2])?;
        let library = call(c, BE_GET_INSTANCE, &[])?;
        let players = call(c, BE_GET_INTERFACE, &[library, 1])?;
        let library = call(c, BE_GET_INSTANCE, &[])?;
        let track = call(c, BE_GET_INTERFACE, &[library, 0])?;
        let kind = c.lb(PRE_EVENT) as i64;
        let mode = c.lb(PRE_MODE);
        with_stack(c, RL_FRAME, |c, base| {
            let buffer = |offset: u32| sx(base.wrapping_add(offset));
            if kind == 5 {
                call(
                    c,
                    WIDE_FROM_ASCII,
                    &[buffer(RL_BUF_FORMAT), STR_JAM_FORMAT as u64],
                )?;
                let name = call(c, TRACK_NAME, &[track])?;
                call(
                    c,
                    WIDE_SPRINTF,
                    &[buffer(RL_BUF_TITLE), buffer(RL_BUF_FORMAT), name],
                )?;
            } else if kind >= 5 && kind < 12 {
                let text = call(c, EVENT_NAME_TEXT, &[kind as u64])?;
                call(c, WIDE_COPY, &[buffer(RL_BUF_TITLE), text])?;
            } else {
                let text = match MODE_KEYS.get(mode as usize) {
                    Some(&key) if key != 0 => locale_text(c, key)?,
                    _ => 0,
                };
                call(
                    c,
                    WIDE_FROM_ASCII,
                    &[buffer(RL_BUF_FORMAT), STR_NAME_FORMAT as u64],
                )?;
                let name = call(c, TRACK_NAME, &[track])?;
                call(
                    c,
                    WIDE_SPRINTF,
                    &[buffer(RL_BUF_TITLE), buffer(RL_BUF_FORMAT), name, text],
                )?;
            }
            let widget = find_named(c, this, STR_TITLE_WIDGET)?;
            call(c, SET_WIDE, &[widget, buffer(RL_BUF_TITLE)])?;
            let rider = call(c, GET_HUMAN_RIDER, &[players, 0])?;
            let text_widget = find_named(c, this, STR_TEXT_WIDGET)?;
            let rider_name = call(c, DISPLAY_NAME, &[names, rider])?;
            call(
                c,
                WIDE_FORMAT,
                &[buffer(RL_BUF_NAME), STR_NAME_ONLY as u64, rider_name],
            )?;
            let format = locale_text(c, STR_CONGRATS)?;
            call(
                c,
                WIDE_SPRINTF,
                &[buffer(RL_BUF_CONGRATS), format, buffer(RL_BUF_NAME)],
            )?;
            call(c, SET_WIDE, &[text_widget, buffer(RL_BUF_CONGRATS)])?;
            Ok(())
        })?;
    }
    wr(c, this, RL_DONE, 1);
    Ok(0)
}
value_adapter!(
    reward_list_transition_in_a,
    reward_list_transition_in,
    this = 0
);

// ---------------------------------------------------------------------------------------------
// OVScreenMultiFreestylePre_Init (0x1fc878; ovstatepause.cpp).

/// `0x535c11`: the multiplayer flag byte (between the mode and event kind bytes).
const PRE_MP: u32 = la(0x0053_0000, 0x5c11);

/// The pre-event screen's string keys and widget names.
const MF_SCREEN_NAME: u32 = la(0x0047_0000, -0x1f8);
const MF_DARK_SCREEN: u32 = la(0x0047_0000, -0x1c88);
const MF_WIDGET_A: u32 = la(0x004a_0000, 0x21b0);
const MF_TEXT_ID_A: u32 = la(0x0047_0000, -0x3f8);
const MF_WIDGET_B: u32 = la(0x004a_0000, 0x21b8);
const MF_LOCALE_MODE1: u32 = la(0x0047_0000, -0x1c68);
const MF_LOCALE_MODE2: u32 = la(0x0047_0000, -0x1c58);
const MF_LOCALE_MODE3: u32 = la(0x0047_0000, -0x1c40);
const MF_LOCALE_MODE5: u32 = la(0x0047_0000, -0x1ab8);
const MF_FORMAT_DEFAULT: u32 = la(0x004a_0000, 0x2140);
const MF_FORMAT_6: u32 = la(0x0047_0000, -0x1aa8);
const MF_WIDGET_C: u32 = la(0x004a_0000, 0x2520);
const MF_WIDGET_D: u32 = la(0x004a_0000, 0x2528);
const MF_SHOW_2530: u32 = la(0x004a_0000, 0x2530);
const MF_SHOW_2538: u32 = la(0x004a_0000, 0x2538);
const MF_KEY_MODE1: u32 = la(0x0047_0000, -0x2c8);
const MF_KEY_MODE23: u32 = la(0x0047_0000, -0x2a8);
const MF_LOCALE_PLAYER2: u32 = la(0x0047_0000, -0x1e8);
const MF_WIDGET_E: u32 = la(0x004a_0000, 0x2540);
const MF_SHOW_46E888: u32 = la(0x0047_0000, -0x1778);
const MF_SHOW_46FE28: u32 = la(0x0047_0000, -0x1d8);
const MF_KEY_CAPTION_4: u32 = la(0x0047_0000, -0x1c8);
const MF_KEY_CAPTION_OTHER: u32 = la(0x0047_0000, -0x1b0);
const MF_WIDGET_F: u32 = la(0x0047_0000, -0x190);
const MF_KEY_EVENT_0_4: u32 = la(0x0047_0000, -0x180);
const MF_KEY_EVENT_OTHER: u32 = la(0x0047_0000, -0x168);
const MF_KEY_RESULT_WIDGET: u32 = la(0x0047_0000, -0x218);
const MF_FORMAT_SPRINTF: u32 = la(0x004a_0000, 0x2138);

const GET_RIDER_146F88: u32 = 0x0014_6f88;
const SHOW_WIDGET_39E948: u32 = 0x0039_e948;
const SHOW_WIDGET_39E8B8: u32 = 0x0039_e8b8;
const NAME_COPY_4166F4: u32 = 0x0041_66f4;
const VALUE_155130: u32 = 0x0015_5130;
const FORMAT_TEXT_20A1A8: u32 = 0x0020_a1a8;
const SPRINTF_FN: u32 = 0x0041_7828;

/// `OVScreenMultiFreestylePre_Init(this)`: creates and starts the pre-event screen and its dark
/// overlay, initialises the overlay, fetches the back-end interfaces (players, track, names,
/// interface 8), sets the two title/header widgets, builds the wide track title (by the mode byte
/// `0x535c10`: modes 1/2/3/5 a locale key, mode 6 its own format), sets the rider name (by the
/// multiplayer flag `0x535c11`: 2 uses the player name), shows/hides the mode widgets, builds the
/// second-player line, the caption and the result text (event kind `0x535c12`: 0/4 or the
/// `sprintf` path). The wide text buffers are scratch the legacy string callees fill and read in
/// turn; this body never reads them. Returns the last `SetString`'s `v0`.
pub fn mfpre_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[MF_SCREEN_NAME as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[MF_DARK_SCREEN as u64])?;
    let overlay = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    if overlay != 0 {
        call(c, START_SCREEN, &[overlay, 0, 0])?;
    }
    call(c, OV_STATE_INIT, &[this])?;
    let be = call(c, BE_GET_INSTANCE, &[])?;
    let players = call(c, BE_GET_INTERFACE, &[be, 1])?;
    let be = call(c, BE_GET_INSTANCE, &[])?;
    let track = call(c, BE_GET_INTERFACE, &[be, 0])?;
    let be = call(c, BE_GET_INSTANCE, &[])?;
    let names = call(c, BE_GET_INTERFACE, &[be, 2])?;
    let be = call(c, BE_GET_INSTANCE, &[])?;
    let misc = call(c, BE_GET_INTERFACE, &[be, 8])?;
    let event = c.lb(PRE_EVENT) as i64;
    let mode = c.lb(PRE_MODE) as i64;
    let hash = call(c, STR_HASH, &[MF_WIDGET_A as u64])?;
    let screen = rd(c, this, SCREEN);
    let widget_a = call(c, FIND_OBJECT, &[screen, hash])?;
    let hash = call(c, STR_HASH, &[MF_TEXT_ID_A as u64])?;
    call(c, SET_TEXT_ID, &[widget_a, hash])?;
    let hash = call(c, STR_HASH, &[MF_WIDGET_B as u64])?;
    let screen = rd(c, this, SCREEN);
    let widget_b = call(c, FIND_OBJECT, &[screen, hash])?;
    let track_name = call(c, TRACK_NAME, &[track])?;
    with_stack(c, 0x490, |c, base| {
        let buf0 = sx(base);
        call(c, WIDE_FROM_ASCII, &[buf0, track_name])?;
        let locale_key = match mode {
            1 => Some(MF_LOCALE_MODE1),
            2 => Some(MF_LOCALE_MODE2),
            3 => Some(MF_LOCALE_MODE3),
            5 => Some(MF_LOCALE_MODE5),
            _ => None,
        };
        let text = match locale_key {
            Some(key) => locale_text(c, key)?,
            None => 0,
        };
        let format = if mode == 6 {
            MF_FORMAT_6
        } else {
            MF_FORMAT_DEFAULT
        };
        let buf70 = sx(base + 0x70);
        call(c, WIDE_FORMAT, &[buf70, format as u64, buf0, text])?;
        call(c, SET_WIDE, &[widget_b, buf70])?;
        let hash = call(c, STR_HASH, &[MF_WIDGET_C as u64])?;
        let screen = rd(c, this, SCREEN);
        let widget_c = call(c, FIND_OBJECT, &[screen, hash])?;
        let mp = c.lb(PRE_MP) as i64;
        if mp == 2 {
            let v = call(c, GET_RIDER_146F88, &[players, 0])?;
            call(c, SET_ASCII, &[widget_c, v])?;
        } else {
            let rider = call(c, GET_HUMAN_RIDER, &[players, 0])?;
            let v = call(c, DISPLAY_NAME, &[names, rider])?;
            call(c, SET_ASCII, &[widget_c, v])?;
        }
        let hash = call(c, STR_HASH, &[MF_WIDGET_D as u64])?;
        let screen = rd(c, this, SCREEN);
        let widget_d = call(c, FIND_OBJECT, &[screen, hash])?;
        if mode == 1 || mode == 2 || mode == 3 {
            call(c, SHOW_WIDGET_39E948, &[this, MF_SHOW_2530 as u64])?;
            call(c, SHOW_WIDGET_39E948, &[this, MF_SHOW_2538 as u64])?;
            let hash = call(c, STR_HASH, &[MF_SHOW_2530 as u64])?;
            let screen = rd(c, this, SCREEN);
            let w = call(c, FIND_OBJECT, &[screen, hash])?;
            let key = if mode == 1 {
                MF_KEY_MODE1
            } else {
                MF_KEY_MODE23
            };
            let hash = call(c, STR_HASH, &[key as u64])?;
            call(c, SET_TEXT_ID, &[w, hash])?;
        } else {
            call(c, SHOW_WIDGET_39E8B8, &[this, MF_SHOW_2530 as u64])?;
            call(c, SHOW_WIDGET_39E8B8, &[this, MF_SHOW_2538 as u64])?;
        }
        let hash = call(c, STR_HASH, &[MF_WIDGET_A as u64])?;
        let screen = rd(c, this, SCREEN);
        let widget_e = call(c, FIND_OBJECT, &[screen, hash])?;
        let hash = call(c, STR_HASH, &[MF_TEXT_ID_A as u64])?;
        call(c, SET_TEXT_ID, &[widget_e, hash])?;
        let mp = c.lb(PRE_MP) as i64;
        let buf140 = sx(base + 0x140);
        if mp == 2 {
            let v = call(c, GET_RIDER_146F88, &[players, 1])?;
            call(c, NAME_COPY_4166F4, &[buf140, v])?;
        } else {
            let rider = call(c, GET_HUMAN_RIDER, &[players, 1])?;
            let v = call(c, DISPLAY_NAME, &[names, rider])?;
            call(c, NAME_COPY_4166F4, &[buf140, v])?;
        }
        let locale = locale_text(c, MF_LOCALE_PLAYER2)?;
        let buf160 = sx(base + 0x160);
        call(c, WIDE_SPRINTF, &[buf160, locale, buf140])?;
        let hash = call(c, STR_HASH, &[MF_WIDGET_E as u64])?;
        let screen = rd(c, this, SCREEN);
        let w = call(c, FIND_OBJECT, &[screen, hash])?;
        call(c, SET_WIDE, &[w, buf160])?;
        if mode == 2 || mode == 3 {
            call(c, SHOW_WIDGET_39E8B8, &[this, MF_SHOW_46FE28 as u64])?;
        } else if mode == 5 || mode == 6 {
            call(c, SHOW_WIDGET_39E8B8, &[this, MF_SHOW_46E888 as u64])?;
            call(c, SHOW_WIDGET_39E8B8, &[this, MF_SHOW_46FE28 as u64])?;
        }
        let key = if event == 4 {
            MF_KEY_CAPTION_4
        } else {
            MF_KEY_CAPTION_OTHER
        };
        let hash = call(c, STR_HASH, &[key as u64])?;
        call(c, SET_TEXT_ID, &[widget_d, hash])?;
        let hash = call(c, STR_HASH, &[MF_WIDGET_F as u64])?;
        let screen = rd(c, this, SCREEN);
        let w = call(c, FIND_OBJECT, &[screen, hash])?;
        if event == 0 || event == 4 {
            let hash = call(c, STR_HASH, &[MF_KEY_EVENT_0_4 as u64])?;
            call(c, SET_TEXT_ID, &[w, hash])?;
            let v = call(c, VALUE_155130, &[misc, 0])?;
            let hash = call(c, STR_HASH, &[MF_KEY_RESULT_WIDGET as u64])?;
            let screen = rd(c, this, SCREEN);
            let w2 = call(c, FIND_OBJECT, &[screen, hash])?;
            let text = call(c, FORMAT_TEXT_20A1A8, &[v])?;
            call(c, SET_ASCII, &[w2, text])
        } else {
            let hash = call(c, STR_HASH, &[MF_KEY_EVENT_OTHER as u64])?;
            call(c, SET_TEXT_ID, &[w, hash])?;
            let v = call(c, VALUE_155130, &[misc, 0])?;
            let hash = call(c, STR_HASH, &[MF_KEY_RESULT_WIDGET as u64])?;
            let screen = rd(c, this, SCREEN);
            let w2 = call(c, FIND_OBJECT, &[screen, hash])?;
            let buf3c0 = sx(base + 0x3c0);
            call(c, SPRINTF_FN, &[buf3c0, MF_FORMAT_SPRINTF as u64, v])?;
            call(c, SET_ASCII, &[w2, buf3c0])
        }
    })
}
value_adapter!(mfpre_init_a, mfpre_init, this = 0);

// ---------------------------------------------------------------------------------------------
// OVScreenRacePre_Init (0x1fb6b8; ovstatepause.cpp).

/// The race pre-event screen's string keys and widget names.
const RP_SCREEN_NAME: u32 = la(0x0047_0000, -0x438);
const RP_DARK_SCREEN: u32 = la(0x0047_0000, -0x1c88);
const RP_WIDGET: u32 = la(0x0047_0000, -0x1c78);
const RP_LOCALE_KEY: u32 = la(0x0047_0000, -0x1ab8);
const RP_FORMAT: u32 = la(0x004a_0000, 0x2140);
const RP_SHOW_428: u32 = la(0x0047_0000, -0x428);
const RP_SHOW_418: u32 = la(0x0047_0000, -0x418);
const RP_SHOW_408: u32 = la(0x0047_0000, -0x408);
const RP_WIDGET_MP: u32 = la(0x004a_0000, 0x2148);
const RP_KEY_MP2: u32 = la(0x0047_0000, -0x3f8);
const RP_KEY_MPOTHER: u32 = la(0x0047_0000, -0x3e0);
const RP_CAPTION_WIDGET: u32 = la(0x0047_0000, -0x3c8);
const RP_KEY_CAP1: u32 = la(0x0047_0000, -0x3b8);
const RP_KEY_CAP2: u32 = la(0x0047_0000, -0x3a0);
const RP_KEY_CAPOTHER: u32 = la(0x0047_0000, -0x388);
const RP_NAME_FMT: u32 = la(0x004a_0000, 0x2170);
const RP_PLAYER_FMT: u32 = la(0x004a_0000, 0x24f0);
const RP_HIGH_WIDGET: u32 = la(0x004a_0000, 0x24f8);

const OVERLAY_MENU_INIT: u32 = 0x0020_d1d8;
const RIDER_NAME_14EEC8: u32 = 0x0014_eec8;
const SOUND_PLAY_294F78: u32 = 0x0029_4f78;
const CAMERA_TAIL_2A31C0: u32 = 0x002a_31c0;

/// A NUL-terminated guest byte string at `address`.
fn guest_cstr(c: &mut Cpu, address: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let byte = c.lbu(address.wrapping_add(bytes.len() as u32)) as u8;
        if byte == 0 {
            return bytes;
        }
        bytes.push(byte);
    }
}

/// A NUL-terminated guest UTF-16 string at `address`.
fn guest_wide(c: &mut Cpu, address: u32) -> Vec<u16> {
    let mut units = Vec::new();
    loop {
        let unit = c.lhu(address.wrapping_add(2 * units.len() as u32)) as u16;
        if unit == 0 {
            return units;
        }
        units.push(unit);
    }
}

/// Lends `units` (and their NUL) as a scratch buffer below the stack pointer to the one callee
/// `f` calls (the accepted Rule 4 bridge: a register-level setter reads the text through a
/// pointer); the buffer is not read back.
fn lend_wide<T>(c: &mut Cpu, units: &[u16], f: impl FnOnce(&mut Cpu, u64) -> R<T>) -> R<T> {
    with_stack(c, 2 * units.len() as u32 + 0x10, |c, buffer| {
        for (k, &unit) in units.iter().enumerate() {
            c.sh(buffer + 2 * k as u32, u64::from(unit));
        }
        c.sh(buffer + 2 * units.len() as u32, 0);
        f(c, sx(buffer))
    })
}

/// [`lend_wide`] for a byte string.
fn lend_bytes<T>(c: &mut Cpu, bytes: &[u8], f: impl FnOnce(&mut Cpu, u64) -> R<T>) -> R<T> {
    with_stack(c, bytes.len() as u32 + 0x10, |c, buffer| {
        for (k, &byte) in bytes.iter().enumerate() {
            c.sb(buffer + k as u32, u64::from(byte));
        }
        c.sb(buffer + bytes.len() as u32, 0);
        f(c, sx(buffer))
    })
}

/// The race pre-event screen's title: `UStr_FromAscii_2` of the track name (bytes widened with
/// sign extension, up to the NUL) and the localised string, joined by the ASCII format at
/// `RP_FORMAT` (`UStr_SprintfAsciiFmt_2`). Both private stack buffers of the old body are owned
/// values; the localised pointer is read after its getter has run.
fn race_pre_title(c: &mut Cpu, track_name: u64) -> R<Vec<u16>> {
    let track: Vec<u16> = guest_cstr(c, track_name as u32)
        .into_iter()
        .map(|b| b as i8 as i16 as u16)
        .collect();
    let locale = locale_text(c, RP_LOCALE_KEY)?;
    let locale = (locale as u32 != 0).then(|| guest_wide(c, locale as u32));
    let format = guest_cstr(c, RP_FORMAT);
    match ustr_sprintf_ascii_checked(
        &format,
        &[
            WArg::Wide(Some(track.as_slice())),
            WArg::Wide(locale.as_deref()),
        ],
    ) {
        Ok(units) => Ok(units),
        Err(fault) => {
            c.fatal(0x001f_b6b8, &format!("OVScreenRacePre_Init: {fault:?}"));
            Err(Unwound)
        }
    }
}

/// `OVScreenRacePre_Init(this)`: creates and starts the race pre-event screen and its dark
/// overlay, initialises the overlay menu, fetches the back-end interfaces (players, names, track,
/// interface 8), sets the track title, the objective-mode widgets and caption (by the multiplayer
/// flag `0x535c11` and the player-0 word at `world+0xc0`), the six rider rows (player name for the
/// human riders in two-player mode), the high-score text, the FE sound 0xe and the race-intro
/// announcer line. Every private text of the old frame is an owned value now: the title, the
/// `rider%d` widget names (hashed natively) and the two-player `"%s (%s)"` text; the only guest
/// buffers left are the copies lent to the two register-level setters. Returns the last camera
/// call's `v0`.
pub fn race_pre_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[RP_SCREEN_NAME as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[RP_DARK_SCREEN as u64])?;
    let overlay = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    if overlay != 0 {
        call(c, START_SCREEN, &[overlay, 0, 0])?;
    }
    call(c, OVERLAY_MENU_INIT, &[this])?;
    let be = call(c, BE_GET_INSTANCE, &[])?;
    let players = call(c, BE_GET_INTERFACE, &[be, 1])?;
    let be = call(c, BE_GET_INSTANCE, &[])?;
    let names = call(c, BE_GET_INTERFACE, &[be, 2])?;
    let be = call(c, BE_GET_INSTANCE, &[])?;
    let track = call(c, BE_GET_INTERFACE, &[be, 0])?;
    let be = call(c, BE_GET_INSTANCE, &[])?;
    let misc = call(c, BE_GET_INTERFACE, &[be, 8])?;
    let world = gpw(c, GP_APP);
    let rider_ptr = rd(c, world, 0xc0);
    let player0 = rd(c, rider_ptr, 0);
    let rider0 = sx(call(c, GET_HUMAN_RIDER, &[players, 0])? as u32);
    let rider1 = sx(call(c, GET_HUMAN_RIDER, &[players, 1])? as u32);
    let hash = call(c, STR_HASH, &[RP_WIDGET as u64])?;
    let screen = rd(c, this, SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    let track_name = call(c, TRACK_NAME, &[track])?;
    let title = race_pre_title(c, track_name)?;
    lend_wide(c, &title, |c, text| call(c, SET_WIDE, &[widget, text]))?;
    let s3 = RP_SHOW_428 as u64;
    let s2 = RP_SHOW_418 as u64;
    let s1 = RP_SHOW_408 as u64;
    call(c, SHOW_WIDGET_39E8B8, &[this, s3])?;
    call(c, SHOW_WIDGET_39E8B8, &[this, s2])?;
    call(c, SHOW_WIDGET_39E8B8, &[this, s1])?;
    let mp = c.lb(PRE_MP) as i64;
    if mp != 0 {
        let hash = call(c, STR_HASH, &[RP_WIDGET_MP as u64])?;
        let screen = rd(c, this, SCREEN);
        let w = call(c, FIND_OBJECT, &[screen, hash])?;
        let key = if c.lb(PRE_MP) as i64 == 2 {
            RP_KEY_MP2
        } else {
            RP_KEY_MPOTHER
        };
        let hash = call(c, STR_HASH, &[key as u64])?;
        call(c, SET_TEXT_ID, &[w, hash])?;
    } else {
        let p = player0 as i64;
        if p == 2 {
            call(c, SHOW_WIDGET_39E948, &[this, s2])?;
        } else if p == 0 || p == 1 {
            call(c, SHOW_WIDGET_39E948, &[this, s3])?;
        } else if p == 3 {
            call(c, SHOW_WIDGET_39E948, &[this, s1])?;
        }
        call(c, SHOW_WIDGET_39E8B8, &[this, RP_WIDGET_MP as u64])?;
    }
    let hash = call(c, STR_HASH, &[RP_CAPTION_WIDGET as u64])?;
    let screen = rd(c, this, SCREEN);
    let w = call(c, FIND_OBJECT, &[screen, hash])?;
    let key = if player0 == 1 {
        RP_KEY_CAP1
    } else if player0 == 2 {
        RP_KEY_CAP2
    } else {
        RP_KEY_CAPOTHER
    };
    let hash = call(c, STR_HASH, &[key as u64])?;
    call(c, SET_TEXT_ID, &[w, hash])?;
    let arr_a = sx((rider_ptr as u32).wrapping_add(0x40));
    let arr_b = sx((rider_ptr as u32).wrapping_add(0x18));
    let count = {
        let world = gpw(c, GP_APP);
        let v1 = rd(c, world, 0x84);
        let ai = c.read_object::<GameModule, _>(v1 as u32, |g| g.ai);
        sx(c.read_object::<Ai, _>(ai, |a| a.riders_allocated as u32))
    };
    let mut row: u64 = 0;
    loop {
        let idx = (row as u32) << 2;
        let next = sx((row as u32).wrapping_add(1));
        let name1 = c.lw(at(arr_a, idx));
        let s0val = c.lw(at(arr_b, idx));
        let widget_name = sprintf_guest_format(c, RP_NAME_FMT, &[Arg::Int(next)]);
        let hash = sx(str_hash_bytes(&widget_name));
        let screen = rd(c, this, SCREEN);
        let w = call(c, FIND_OBJECT, &[screen, hash])?;
        if (row as i64) < (count as i64) {
            let mp = c.lb(PRE_MP) as i64;
            let special = mp == 2 && (row == rider0 || row == rider1);
            let v = call(c, RIDER_NAME_14EEC8, &[names, s0val, name1])?;
            if special {
                let p = call(c, GET_RIDER_146F88, &[players, row])?;
                let text = sprintf_guest_format(
                    c,
                    RP_PLAYER_FMT,
                    &[Arg::GuestStr(v as u32), Arg::GuestStr(p as u32)],
                );
                lend_bytes(c, &text, |c, buf| call(c, SET_ASCII, &[w, buf]))?;
            } else {
                call(c, SET_ASCII, &[w, v])?;
            }
        } else {
            let table = rd(c, w, VTABLE) as u32;
            vcall_in(c, table, w, 0x48, &[0])?;
        }
        row = next;
        if (row as i64) >= 6 {
            break;
        }
    }
    let hash = call(c, STR_HASH, &[RP_HIGH_WIDGET as u64])?;
    let screen = rd(c, this, SCREEN);
    let w = call(c, FIND_OBJECT, &[screen, hash])?;
    let v = call(c, VALUE_155130, &[misc, 0])?;
    let text = call(c, FORMAT_TEXT_20A1A8, &[v])?;
    call(c, SET_ASCII, &[w, text])?;
    let cam = call(c, CAMERA_MANAGER, &[])?;
    call(c, SOUND_PLAY_294F78, &[cam, 0xe])?;
    let cam = call(c, CAMERA_MANAGER, &[])?;
    call(c, CAMERA_TAIL_2A31C0, &[cam])
}
value_adapter!(race_pre_init_a, race_pre_init, this = 0);

// ---------------------------------------------------------------------------------------------
// Candidates.

/// Authored adapters, installed by tests only (address, adapter, name).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x001f_ff78,
        reward_list_transition_in_a,
        "OVScreenRewardList_TransitionIn",
    ),
    (
        0x001f_8948,
        pause_freeride_on_widget_action_a,
        "OVScreenPauseFreeride_OnWidgetAction",
    ),
    (
        0x001f_cec0,
        mfpre_transition_in_a,
        "OVScreenMultiFreestylePre_TransitionIn",
    ),
    (0x001f_e9a8, save_records_init_a, "OVScreenSaveRecords_Init"),
    (0x001f_c878, mfpre_init_a, "OVScreenMultiFreestylePre_Init"),
];

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
pub const TYPED: &[(u32, GuestFn, &'static str)] = &[
    (
        0x001f_cec0,
        mfpre_transition_in_a,
        "OVScreenMultiFreestylePre_TransitionIn",
    ),
    (
        0x001f_8948,
        pause_freeride_on_widget_action_a,
        "OVScreenPauseFreeride_OnWidgetAction",
    ),
    (0x001f_e9a8, save_records_init_a, "OVScreenSaveRecords_Init"),
    (0x001f_b6b8, race_pre_init_a, "OVScreenRacePre_Init"),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin (the old body), with the callees
// faked at their override slots (a gated fake per callee) and vtable targets answered by the
// `miss` hook. Fixture range: 0x01880000..0x0188f000 (control words, a state object, eight
// objects with eight vtables); gate word 0x0188f000, magic 0x4e313903. Every word of a fixture
// object is a small integer, a pointer to another fixture object or zero (never a wild pointer),
// so a field chain the old body follows stays inside RAM; the fields a function really depends
// on are placed by its own setup.
#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, Rng, GAME_GP};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = 0x0188_f000;
    const MAGIC: u32 = 0x4e31_3903;
    const AREA: u32 = 0x0188_0000;
    const SEED: u32 = AREA + 0x10;
    const CALL_COUNT: u32 = AREA + 0x14;
    const UNWIND_AT: u32 = AREA + 0x18;
    const RESULT: u32 = AREA + 0x20;
    /// A word the fakes read to answer: bit 0 lets `FindObject` answer null.
    const KNOB: u32 = AREA + 0x40;
    /// Nonzero: the old body's private text producers (`sprintf`, the wide `FromAscii` and
    /// `SprintfAsciiFmt` on stack buffers) run for real, folded, because the typed side makes
    /// them owned values.
    const FOLD_TEXT: u32 = AREA + 0x44;
    const THIS: u32 = AREA + 0x1000; // a state object (0x1000 bytes)
    const OBJECTS: u32 = AREA + 0x2000; // eight objects of 0x400 bytes
    const VTABLES: u32 = AREA + 0x4000; // eight vtables of 0x300 bytes
    const MAX_CALLS: u32 = 128;
    const FAKE_BASE: u32 = fakes::FAKE;
    const SPRINTF: u32 = 0x0041_7828;
    /// The wide strings (0x40 bytes each) and ASCII strings (0x20 bytes each) the text getters
    /// answer with, and the journal of the wide texts the setters were handed (0x80 bytes per
    /// call).
    const WIDE_STRINGS: u32 = AREA + 0x6000;
    const ASCII_STRINGS: u32 = AREA + 0x6200;
    const JOURNAL: u32 = AREA + 0xa000;

    /// An independent pseudo-random digit `< n` for choice `k` of fixture `seed`.
    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    fn sel<T: Copy>(seed: u32, k: u32, list: &[T]) -> T {
        list[digit(seed, k, list.len())]
    }

    fn pick(h: u64, pool: &[u64]) -> u64 {
        pool[(h >> 20) as usize % pool.len()]
    }

    /// A pointer register: mostly canonical, sometimes with noncanonical upper words.
    fn wide(address: u32, seed: u32, k: u32) -> u64 {
        match digit(seed, k, 4) {
            0 | 1 => sx(address),
            2 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn obj(k: u32) -> u32 {
        OBJECTS + 0x400 * (k % 8)
    }

    fn vtable(k: u32) -> u32 {
        VTABLES + 0x300 * (k % 8)
    }

    /// The fake string hash (of the address of a constant string).
    fn hash_of(address: u32) -> u64 {
        sx((fakes::mix(address as u64 ^ 0x5bd1_e995) as u32) | 0x100)
    }

    fn set_arg(c: &mut Cpu, index: usize, value: u64) {
        c.g[[A0, A1, A2, A3, T0, T1, T2, T3][index]][0] = value;
    }

    /// A fixture word that is safe to follow: zero, a small integer (either sign), or a pointer
    /// to a fixture object.
    fn word(r: &mut Rng) -> u32 {
        match r.next_u32() % 8 {
            0 | 1 => 0,
            2 => r.next_u32() % 300,
            3 => (r.next_u32() % 9).wrapping_sub(4),
            4 | 5 | 6 => obj(r.next_u32()) + 4 * (r.next_u32() % 4),
            _ => 1 + r.next_u32() % 2,
        }
    }

    fn fill_words(c: &mut Cpu, r: &mut Rng, address: u32, bytes: u32) {
        for off in (0..bytes).step_by(4) {
            let value = word(r);
            c.bus.write32(address + off, value);
        }
    }

    /// Eight objects (a pointer to an object at `+0`, vtable pointers at `+4` and `+8`, safe
    /// words elsewhere) and eight vtables whose every slot is `{ delta, 0, fake target }`.
    fn objects(c: &mut Cpu, r: &mut Rng) {
        for k in 0..8 {
            fill_words(c, r, obj(k), 0x400);
            let first = obj(r.next_u32());
            c.bus.write32(obj(k), first);
            c.bus.write32(obj(k) + 4, vtable(r.next_u32()));
            c.bus.write32(obj(k) + 8, vtable(k));
            for slot in (0..0x300).step_by(8) {
                let delta = [0u16, 0, 4, 8, 0xfffc, 0xfff8, 0x10][(r.next_u32() % 7) as usize];
                c.bus.write16(vtable(k) + slot, delta);
                c.bus.write16(vtable(k) + slot + 2, 0);
                c.bus
                    .write32(vtable(k) + slot + 4, FAKE_BASE + 0x10 * (slot / 8));
            }
        }
    }

    /// What a callee may change behind the caller's back (live reloads must see it).
    fn mutate(c: &mut Cpu, h: u64) {
        match (h >> 56) % 6 {
            0 => c
                .bus
                .write32(THIS + 4 * ((h >> 8) as u32 % 0x400), word_of(h)),
            1 => c.bus.write32(
                obj((h >> 12) as u32) + 0x20 + 4 * ((h >> 20) as u32 % 0xf0),
                word_of(h),
            ),
            _ => {}
        }
    }

    fn word_of(h: u64) -> u32 {
        match (h >> 40) % 5 {
            0 => 0,
            1 => 1,
            2 => (h >> 44) as u32 % 300,
            _ => obj((h >> 44) as u32),
        }
    }

    fn in_stack(pointer: u64) -> bool {
        (difftest::SP - 0x4000..difftest::SP).contains(&(pointer as u32))
    }

    /// Runs a producer's generated body for real with the gated fakes off (every callee inside
    /// is real code) and out of the boundary trace; the body returns to the caller itself.
    fn fold_real(c: &mut Cpu, body: fn(&mut Cpu)) -> bool {
        c.bus.write32(GATE, 0);
        fakes::fold(c, body);
        c.bus.write32(GATE, MAGIC);
        true
    }

    /// Calls the typed side folds away (`sprintf` into a stack buffer and the `StrHash` of that
    /// buffer): the fake performs them without counting or logging them, so both sides see the
    /// same call sequence and the same hash of the real text.
    fn folded(c: &mut Cpu, target: u32) -> bool {
        let a0 = c.g[A0][0];
        if !in_stack(a0) {
            return false;
        }
        let fold_text = c.bus.read32(FOLD_TEXT) != 0;
        match target {
            STR_HASH => {
                let hash = crate::ui_boundaries::str_hash(c, a0 as u32);
                c.g[V0][0] = sx(hash);
            }
            SPRINTF if fold_text => return fold_real(c, ssx3_ee::s15::f_00417828__generated),
            WIDE_FROM_ASCII if fold_text => {
                return fold_real(c, ssx3_ee::s08::f_002c2540__generated)
            }
            WIDE_FORMAT if fold_text => return fold_real(c, ssx3_ee::s08::f_002c27c0__generated),
            SPRINTF => {
                // The only formats of these bodies: `"%dmemory card"` and `"%d"`.
                let format = c.g[A1][0] as u32;
                let text = if c.bus.read8(format.wrapping_add(2)) == b'm' {
                    format!("{}memory card", c.g[A2][0] as u32 as i32)
                } else {
                    format!("{}", c.g[A2][0] as u32 as i32)
                };
                for (i, byte) in text.bytes().enumerate() {
                    c.bus.write8(a0 as u32 + i as u32, byte);
                }
                c.bus.write8(a0 as u32 + text.len() as u32, 0);
                c.g[V0][0] = text.len() as u64;
            }
            _ => return false,
        }
        c.pc = c.g[RA][0] as u32;
        true
    }

    /// What a fake answers in `v0` (a whole register).
    fn answer(c: &mut Cpu, target: u32, h: u64) -> u64 {
        let a0 = c.g[A0][0];
        let knob = c.bus.read32(KNOB);
        match target {
            STR_HASH => hash_of(a0 as u32),
            CREATE_SCREEN => pick(h, &[0, sx(obj(1)), sx(obj(2)), sx(obj(3))]),
            FIND_OBJECT => {
                if knob & 1 != 0 && (h >> 30) % 6 == 0 {
                    0
                } else {
                    sx(obj((h >> 40) as u32))
                }
            }
            GET_SCREEN_ID => pick(
                h,
                &[0, 1, 0x1234, 0x1_0003, 0xffff_ffff_ffff_ffff, 0xffff_0000],
            ),
            // The ASCII names (the track, a rider) and the wide texts (the event name, the locale's
            // strings: slot 4 of the locale vtable).
            TRACK_NAME | DISPLAY_NAME => sx(ASCII_STRINGS + 0x20 * ((h >> 40) as u32 % 4)),
            EVENT_NAME_TEXT => sx(WIDE_STRINGS + 0x40 * ((h >> 40) as u32 % 4)),
            GET_HUMAN_RIDER => pick(h, &[0, 1, 2, 5, u64::MAX]),
            t if t == FAKE_BASE + 0x40 => sx(WIDE_STRINGS + 0x40 * ((h >> 40) as u32 % 4)),
            // Virtual targets (the vtables point every slot at a fake address).
            t if (FAKE_BASE..FAKE_BASE + 0x1000).contains(&t) => {
                pick(h, &[0, 1, 1, 5, sx(obj((h >> 44) as u32)), 0x1_0000_0001])
            }
            _ => sx(obj((h >> 40) as u32)),
        }
    }

    /// What a fake records of the call (what the oracle log does not carry): the wide text a
    /// setter was handed (its characters up to the terminator, 0x3c at most), so the two sides'
    /// text content is compared through RAM although the buffers sit at different addresses.
    fn observe(c: &mut Cpu, target: u32, n: u32) {
        if target == SET_ASCII && in_stack(c.g[A0 + 1][0]) {
            // An ASCII text lent through the stack (the two-player rider name).
            let text = c.g[A0 + 1][0] as u32;
            let journal = JOURNAL + 0x80 * n;
            for i in 0..0x3c {
                let byte = c.bus.read8(text.wrapping_add(i));
                c.bus.write8(journal + i, byte);
                if byte == 0 {
                    break;
                }
            }
        }
        if target != SET_WIDE {
            return;
        }
        let text = c.g[A0 + 1][0] as u32;
        let journal = JOURNAL + 0x80 * n;
        let mut i = 0;
        while i < 0x3c {
            let unit = c.bus.read16(text.wrapping_add(2 * i));
            c.bus.write16(journal + 2 * i, unit);
            if unit == 0 {
                break;
            }
            i += 1;
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        if folded(c, target) {
            return;
        }
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        fakes::fake_call(c, target);
        observe(c, target, n);
        let seed = c.bus.read32(SEED) as u64;
        let h = fakes::mix(seed << 40 ^ (n as u64) << 20 ^ target as u64);
        let value = answer(c, target, h);
        if n % 3 == 1 {
            mutate(c, h);
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        c.g[V0][0] = value;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $old);
                    }
                    fake(c, $address);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));)*
            }
        };
    }

    // Every guest callee of the three candidates (the hooks are shared by the whole process;
    // the gate word makes them fall back to the real body for every other test).
    gated_fakes!(
        (
            fake_0014dc80,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            fake_00144bf0,
            ssx3_ee::s01::OVERRIDE_00144BF0,
            ssx3_ee::s01::f_00144bf0__generated,
            0x0014_4bf0
        ),
        (
            fake_00146e98,
            ssx3_ee::s01::OVERRIDE_00146E98,
            ssx3_ee::s01::f_00146e98__generated,
            0x0014_6e98
        ),
        (
            fake_0014ee58,
            ssx3_ee::s01::OVERRIDE_0014EE58,
            ssx3_ee::s01::f_0014ee58__generated,
            0x0014_ee58
        ),
        (
            fake_001fd190,
            ssx3_ee::s04::OVERRIDE_001FD190,
            ssx3_ee::s04::f_001fd190__generated,
            0x001f_d190
        ),
        (
            fake_003a0e90,
            ssx3_ee::s13::OVERRIDE_003A0E90,
            ssx3_ee::s13::f_003a0e90__generated,
            0x003a_0e90
        ),
        (
            fake_00195ff0,
            ssx3_ee::s02::OVERRIDE_00195FF0,
            ssx3_ee::s02::f_00195ff0__generated,
            0x0019_5ff0
        ),
        (
            fake_001f8df8,
            ssx3_ee::s04::OVERRIDE_001F8DF8,
            ssx3_ee::s04::f_001f8df8__generated,
            0x001f_8df8
        ),
        (
            fake_0020a380,
            ssx3_ee::s05::OVERRIDE_0020A380,
            ssx3_ee::s05::f_0020a380__generated,
            0x0020_a380
        ),
        (
            fake_0020ab50,
            ssx3_ee::s05::OVERRIDE_0020AB50,
            ssx3_ee::s05::f_0020ab50__generated,
            0x0020_ab50
        ),
        (
            fake_0020d190,
            ssx3_ee::s05::OVERRIDE_0020D190,
            ssx3_ee::s05::f_0020d190__generated,
            0x0020_d190
        ),
        (
            fake_00258790,
            ssx3_ee::s06::OVERRIDE_00258790,
            ssx3_ee::s06::f_00258790__generated,
            0x0025_8790
        ),
        (
            fake_00289bb8,
            ssx3_ee::s07::OVERRIDE_00289BB8,
            ssx3_ee::s07::f_00289bb8__generated,
            0x0028_9bb8
        ),
        (
            fake_0028b180,
            ssx3_ee::s07::OVERRIDE_0028B180,
            ssx3_ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            fake_00317670,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_00317d70,
            ssx3_ee::s10::OVERRIDE_00317D70,
            ssx3_ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            fake_00397cc0,
            ssx3_ee::s13::OVERRIDE_00397CC0,
            ssx3_ee::s13::f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            fake_0039c778,
            ssx3_ee::s13::OVERRIDE_0039C778,
            ssx3_ee::s13::f_0039c778__generated,
            0x0039_c778
        ),
        (
            fake_0039c870,
            ssx3_ee::s13::OVERRIDE_0039C870,
            ssx3_ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            fake_0039d860,
            ssx3_ee::s13::OVERRIDE_0039D860,
            ssx3_ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            fake_0039f190,
            ssx3_ee::s13::OVERRIDE_0039F190,
            ssx3_ee::s13::f_0039f190__generated,
            0x0039_f190
        ),
        (
            fake_0039f320,
            ssx3_ee::s13::OVERRIDE_0039F320,
            ssx3_ee::s13::f_0039f320__generated,
            0x0039_f320
        ),
        (
            fake_003a0c50,
            ssx3_ee::s13::OVERRIDE_003A0C50,
            ssx3_ee::s13::f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            fake_003a1000,
            ssx3_ee::s13::OVERRIDE_003A1000,
            ssx3_ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
        (
            fake_00417828,
            ssx3_ee::s15::OVERRIDE_00417828,
            ssx3_ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            fake_00146f88,
            ssx3_ee::s01::OVERRIDE_00146F88,
            ssx3_ee::s01::f_00146f88__generated,
            0x0014_6f88
        ),
        (
            fake_0014eec8,
            ssx3_ee::s01::OVERRIDE_0014EEC8,
            ssx3_ee::s01::f_0014eec8__generated,
            0x0014_eec8
        ),
        (
            fake_00155130,
            ssx3_ee::s01::OVERRIDE_00155130,
            ssx3_ee::s01::f_00155130__generated,
            0x0015_5130
        ),
        (
            fake_0020a1a8,
            ssx3_ee::s05::OVERRIDE_0020A1A8,
            ssx3_ee::s05::f_0020a1a8__generated,
            0x0020_a1a8
        ),
        (
            fake_0020d1d8,
            ssx3_ee::s05::OVERRIDE_0020D1D8,
            ssx3_ee::s05::f_0020d1d8__generated,
            0x0020_d1d8
        ),
        (
            fake_00294f78,
            ssx3_ee::s08::OVERRIDE_00294F78,
            ssx3_ee::s08::f_00294f78__generated,
            0x0029_4f78
        ),
        (
            fake_002a31c0,
            ssx3_ee::s08::OVERRIDE_002A31C0,
            ssx3_ee::s08::f_002a31c0__generated,
            0x002a_31c0
        ),
        (
            fake_002c2540,
            ssx3_ee::s08::OVERRIDE_002C2540,
            ssx3_ee::s08::f_002c2540__generated,
            0x002c_2540
        ),
        (
            fake_002c26d0,
            ssx3_ee::s08::OVERRIDE_002C26D0,
            ssx3_ee::s08::f_002c26d0__generated,
            0x002c_26d0
        ),
        (
            fake_002c27c0,
            ssx3_ee::s08::OVERRIDE_002C27C0,
            ssx3_ee::s08::f_002c27c0__generated,
            0x002c_27c0
        ),
        (
            fake_0039e8b8,
            ssx3_ee::s13::OVERRIDE_0039E8B8,
            ssx3_ee::s13::f_0039e8b8__generated,
            0x0039_e8b8
        ),
        (
            fake_0039e948,
            ssx3_ee::s13::OVERRIDE_0039E948,
            ssx3_ee::s13::f_0039e948__generated,
            0x0039_e948
        ),
        (
            fake_004166f4,
            ssx3_ee::s15::OVERRIDE_004166F4,
            ssx3_ee::s15::f_004166f4__generated,
            0x0041_66f4
        ),
    );

    fn put(c: &mut Cpu, address: u32, value: u32) {
        c.bus.write32(address, value);
    }

    fn set_gp(c: &mut Cpu, offset: i32, value: u32) {
        c.bus.write32((GAME_GP as i32 + offset) as u32, value);
    }

    /// The machine every fixture starts from: scrambled registers, the game image (jump tables,
    /// strings), the fakes armed, a zeroed stack window, a state object and eight objects.
    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x4e31_3903_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(SEED, seed ^ entry);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(KNOB, 0);
        c.bus.write32(FOLD_TEXT, 0);
        c.bus.write32(
            UNWIND_AT,
            if seed % 4 != 3 {
                u32::MAX
            } else {
                (seed / 4) % 12
            },
        );
        // Words the old body reads from its own frame but never writes: both sides read zero.
        for off in (0..0x4000).step_by(4) {
            c.bus.write32(difftest::SP - 0x4000 + off, 0);
        }
        fill_words(c, &mut r, THIS, 0x1000);
        objects(c, &mut r);
        // The state object: its engine and an unrelated screen word.
        put(c, THIS + ENGINE, obj(2));
        put(c, THIS + SCREEN, obj(1));
        set_arg(c, 0, wide(THIS, seed, 1));
        r
    }

    /// The boundary run: the folded `sprintf` and the `StrHash` of its stack buffer leave the
    /// old body's call log; the real traced entries of those two are dropped the same way.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let target = r[0] as u32;
        if target == SPRINTF || (target == STR_HASH && in_stack(r[1])) {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    type Setup = fn(&mut Cpu, u32, u32);

    fn run(entry: u32, old: GuestFn, typed: GuestFn, seeds: u32, setup: Setup) {
        let skip = [difftest::SP - 0x4000..difftest::SP - 0x1000];
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| setup(c, seed, entry),
            map,
            &skip,
        );
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr, $setup:path) => {
            #[test]
            fn $name() {
                fn old(c: &mut Cpu) {
                    $old(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                run($entry, old, typed, $seeds, $setup);
            }
        };
    }

    // ----- OVScreenSaveRecords_Init ------------------------------------------------------------

    /// Branches: the first screen created or null (answers 0 or an object by call index, so
    /// both the widget walk and its skip are reached); the second screen created or null; the
    /// four memory-card slots (slot 1 clears the value word, slots 2 to 4 enable and hide;
    /// the number widgets of slots 2 to 4 are hidden); unwinds at calls 0..11 (seed % 4 == 3);
    /// the engine/screen words mutated behind the body's back by every third callee.
    fn save_records_setup(c: &mut Cpu, seed: u32, entry: u32) {
        base(c, seed, entry);
    }

    boundary_test!(
        save_records_init_boundary,
        0x001f_e9a8,
        ssx3_ee::s05::f_001fe9a8__generated,
        save_records_init_a,
        160,
        save_records_setup
    );

    // ----- OVScreenMultiFreestylePre_TransitionIn ----------------------------------------------

    /// The floats the widget vectors hold (PS2-valid: no NaN or infinity): zero, one, negative,
    /// large, a denormal, the largest finite value and negative zero.
    const FLOATS: [u32; 10] = [
        0x0000_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x42c8_0000,
        0x0000_0001,
        0x7f7f_ffff,
        0x8000_0000,
        0xc220_0000,
        0x4302_0000,
        0xc302_0000,
    ];

    /// Branches: `active` zero (nothing happens), nonzero (also with noncanonical upper halves);
    /// the mode byte `0x535c10` 0, 1 (neither), 2 and 3 (x moves), 4 (neither), 5 and 6 (three y
    /// moves), 7, -1 and 0x80 (neither); every widget vector word a float of the list above.
    fn mfpre_setup(c: &mut Cpu, seed: u32, entry: u32) {
        base(c, seed, entry);
        c.bus.write8(
            PRE_MODE,
            sel(seed, 3, &[0u8, 1, 2, 3, 4, 5, 6, 7, 0xff, 0x80, 2, 5]),
        );
        for k in 0..8 {
            for i in 0..3 {
                put(c, obj(k) + 0x44 + 4 * i, sel(seed, 40 + 3 * k + i, &FLOATS));
            }
        }
        c.bus.write32(KNOB, 0);
        let active = sel(
            seed,
            4,
            &[
                0u64,
                1,
                1,
                0x1_0000_0000,
                0xffff_ffff_0000_0001,
                u64::MAX,
                7,
            ],
        );
        set_arg(c, 1, active);
    }

    boundary_test!(
        mfpre_transition_in_boundary,
        0x001f_cec0,
        ssx3_ee::s04::f_001fcec0__generated,
        mfpre_transition_in_a,
        240,
        mfpre_setup
    );

    // ----- OVScreenPauseFreeride_OnWidgetAction ------------------------------------------------

    /// Branches: no widget (`v0` untouched); the action 0 and 9 and a negative one (outside 1..8,
    /// `0x470000`), 3, 4, 7, 8 (the table's address), 1 (the focus: `+0xd0` set or clear, the
    /// flag cell of the widget's index set or clear, `+0xd0` set by the state call, the help
    /// widget missing or found), 2 (the blur), 5 (the press: the custom object or the fallback,
    /// the flag cell clear or set, every widget index 0..14 and -1: the thirteen screens, the
    /// popup and both close paths), 6 (the close); the pending pause screen present or absent;
    /// unwinds at calls 0..11.
    fn pause_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry);
        c.bus.write32(KNOB, 1);
        // The screen's own words: the flag word, the screen of the pause menu, the cell flags.
        put(c, THIS + 0xd0, sel(seed, 5, &[0, 0, 1, 5]));
        put(c, THIS + 0xc0, obj(3));
        for index in 0..16 {
            put(
                c,
                THIS + 0xd8 + 4 * index,
                sel(seed, 50 + index, &[0, 1, 0, 3]),
            );
        }
        // The widget: its index chooses the press, the focus text and the state cell.
        let widget = obj(seed / 3);
        put(
            c,
            widget + WIDGET_INDEX,
            sel(
                seed,
                6,
                &[
                    0u32,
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
                    5,
                    4,
                    1,
                    13,
                ],
            ),
        );
        put(c, widget + 0x95, r.next_u32());
        set_arg(
            c,
            1,
            if seed % 11 == 0 {
                0
            } else {
                wide(widget, seed, 2)
            },
        );
        set_arg(
            c,
            2,
            sel(
                seed,
                7,
                &[
                    1u64,
                    2,
                    5,
                    5,
                    5,
                    5,
                    6,
                    6,
                    3,
                    4,
                    7,
                    8,
                    0,
                    9,
                    0x1_0000_0005,
                    u64::MAX,
                    0xffff_ffff_0000_0001,
                ],
            ),
        );
        // The engine's custom object (a vtable at `+0`) or none (the fallback at `gp + 0x2968`).
        put(c, obj(2) + 0x14, if seed % 3 == 0 { 0 } else { obj(5) });
        put(c, obj(5), vtable(4));
        put(c, GAME_GP + GP_FALLBACK_OBJECT as u32, vtable(6));
        // The application, its manager and the popup owner.
        set_gp(c, GP_APP, obj(0));
        put(c, obj(0) + 0x84, obj(1));
        put(c, obj(1) + 0x48, obj(4));
        // The pause screen, the mode stack and its depth.
        set_gp(c, GP_PAUSE_SCREEN, if seed % 5 == 0 { 0 } else { obj(6) });
        set_gp(c, GP_MODE_DEPTH, sel(seed, 8, &[1, 2, 3, 4, 0, 5]));
        for entry in 0..6 {
            put(c, MODE_STACK + 4 * entry, r.next_u32() % 6);
        }
        set_gp(c, GP_MODE, r.next_u32());
        set_gp(c, GP_FLAG_9E8, r.next_u32());
        set_gp(c, GP_MODE_B5C, r.next_u32());
    }

    boundary_test!(
        pause_freeride_on_widget_action_boundary,
        0x001f_8948,
        ssx3_ee::s04::f_001f8948__generated,
        pause_freeride_on_widget_action_a,
        480,
        pause_setup
    );

    // ----- OVScreenRewardList_TransitionIn -----------------------------------------------------

    /// The string fixtures: four wide texts (a format with one `%s` conversion among them) and
    /// four ASCII names, NUL-terminated.
    fn strings(c: &mut Cpu) {
        let wide: [&str; 4] = ["Hello %s!", "A B C", "Well done %s ok", "X"];
        let ascii: [&str; 4] = ["Alpha", "Mt Tabletop", "Z", "Big Air Jam 7"];
        for (i, text) in wide.iter().enumerate() {
            let base = WIDE_STRINGS + 0x40 * i as u32;
            for (k, unit) in text.encode_utf16().chain([0]).enumerate() {
                c.bus.write16(base + 2 * k as u32, unit);
            }
        }
        for (i, text) in ascii.iter().enumerate() {
            let base = ASCII_STRINGS + 0x20 * i as u32;
            for (k, byte) in text.bytes().chain([0]).enumerate() {
                c.bus.write8(base + k as u32, byte);
            }
        }
    }

    /// Branches: the done word `+0x48` set (only the word stored) or clear; the event kind byte
    /// `0x535c12` 5 (the Jam format), 6..11 (the event-name text), 0..4, 12, 13, -1 and 0x80 (the
    /// generic format); the mode byte `0x535c10` 0..5 (the keyed locale texts, 4 and 5 included,
    /// 4 with none), 6, 7, -1 and 0x80 (none); the human rider, the names and the locale from the
    /// fixtures; unwinds at calls 0..11. The wide text each setter is handed is journalled.
    fn rl_setup(c: &mut Cpu, seed: u32, entry: u32) {
        base(c, seed, entry);
        strings(c);
        put(c, THIS + RL_DONE, sel(seed, 9, &[0, 0, 0, 1, 7]));
        c.bus.write8(
            PRE_EVENT,
            sel(
                seed,
                10,
                &[
                    5u8, 6, 7, 8, 9, 10, 11, 0, 1, 2, 3, 4, 12, 13, 0xff, 0x80, 5, 5,
                ],
            ),
        );
        c.bus.write8(
            PRE_MODE,
            sel(seed, 11, &[0u8, 1, 2, 3, 4, 5, 6, 7, 0xff, 0x80, 0, 3]),
        );
        // The application and its locale object (a vtable at `+4`, slot 4 answers a wide text).
        set_gp(c, GP_APP, obj(0));
        put(c, obj(0) + 0x8c, obj(7));
        put(c, obj(7) + 4, vtable(5));
        put(c, THIS + SCREEN, obj(1));
    }

    boundary_test!(
        reward_list_transition_in_boundary,
        0x001f_ff78,
        ssx3_ee::s05::f_001fff78__generated,
        reward_list_transition_in_a,
        360,
        rl_setup
    );

    // ----- OVScreenMultiFreestylePre_Init ------------------------------------------------------

    /// Branches: the two screens created or null; the mode byte `0x535c10` 0..7, -1 and 0x80
    /// (modes 1/2/3/5 locale keys, mode 6 its own format, the rest none); the multiplayer flag
    /// `0x535c11` 0, 2, 1, 3 and 0xff (player name vs display name); the event kind `0x535c12`
    /// 0, 4 and other (the two caption keys and the result text with or without `sprintf`); the
    /// widget finder answers; unwinds at calls 0..11.
    fn mfpre_init_setup(c: &mut Cpu, seed: u32, entry: u32) {
        base(c, seed, entry);
        c.bus.write8(
            PRE_MODE,
            sel(
                seed,
                3,
                &[0u8, 1, 2, 3, 4, 5, 6, 7, 0xff, 0x80, 1, 2, 3, 5, 6],
            ),
        );
        c.bus
            .write8(PRE_MP, sel(seed, 4, &[0u8, 2, 2, 1, 3, 0xff, 0, 2]));
        c.bus
            .write8(PRE_EVENT, sel(seed, 5, &[0u8, 4, 4, 1, 2, 5, 0xff, 0, 4]));
        set_gp(c, GP_APP, obj(0));
        put(c, obj(0) + 0x8c, obj(7));
        put(c, obj(7) + 4, vtable(5));
        put(c, THIS + SCREEN, obj(1));
    }

    boundary_test!(
        mfpre_init_boundary,
        0x001f_c878,
        ssx3_ee::s04::f_001fc878__generated,
        mfpre_init_a,
        480,
        mfpre_init_setup
    );

    // ----- OVScreenRacePre_Init ----------------------------------------------------------------

    /// Branches: the two screens created or null; the multiplayer flag `0x535c11` 0, 1, 2, 3 and
    /// 0xff (the objective-mode caption widget vs the player-0 switch: negative, 0/1, 2, 3 and
    /// 4+; the caption keys for player-0 1, 2 and other); the six rider rows below and above the
    /// count (`0`, 1, 2, 4, 6, 10, -1), the plain name, the two-player `sprintf` name (flag 2 and
    /// the row matching one of the two human riders) and the hidden-widget virtual call; the
    /// event kind `0x535c12` 0, 4 and other; unwinds at calls 0..11.
    fn race_pre_init_setup(c: &mut Cpu, seed: u32, entry: u32) {
        base(c, seed, entry);
        c.bus.write32(FOLD_TEXT, 1);
        strings(c);
        // A track name with a high byte (the widening sign-extends it) and a long locale text.
        for (k, byte) in b"Big\xe9 Air\0".iter().enumerate() {
            c.bus.write8(ASCII_STRINGS + 0x20 * 3 + k as u32, *byte);
        }
        c.bus
            .write8(PRE_MP, sel(seed, 3, &[0u8, 0, 0, 2, 1, 3, 0xff, 2]));
        set_gp(c, GP_APP, obj(0));
        put(c, obj(0) + 0x8c, obj(7));
        put(c, obj(7) + 4, vtable(5));
        put(c, obj(0) + 0xc0, obj(5));
        put(
            c,
            obj(5),
            sel(seed, 4, &[2u32, 0, 1, 3, 4, 0xffff_ffff, 0x80, 2, 1]),
        );
        put(c, obj(0) + 0x84, obj(1));
        put(c, obj(1) + 0xc, obj(2));
        put(
            c,
            obj(2) + 0x78,
            sel(seed, 5, &[0u32, 2, 6, 10, 0xffff_ffff, 4, 1, 6]),
        );
        put(c, THIS + SCREEN, obj(1));
    }

    boundary_test!(
        race_pre_init_boundary,
        0x001f_b6b8,
        ssx3_ee::s04::f_001fb6b8__generated,
        race_pre_init_a,
        480,
        race_pre_init_setup
    );
}
