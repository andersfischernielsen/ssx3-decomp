//! n16 writer 2: the `cKeyboardPopup` class (the on-screen keyboard popup of the front end).
//!
//! The popup object keeps its address and layout (the register-level readers of the keyboard
//! still see the key tables, cursor and text); every temporary is a Rust local. Movement over
//! the key grid, the text editing and the scroll window are typed over that object. Calls into
//! code that is not typed here stay address bridges that prepare exactly the registers the old
//! body prepared (whole 64-bit values where the old body forwarded a register unchanged); the
//! private helper chain (`IsKeyEnabled`, the row movers, the column searches) is composed as
//! direct Rust calls, with the old out-parameter stack words replaced by Rust values.
//! Nothing here charges cycles, opens guest stack frames or services kernel objects.
//!
//! The measuring (`Font_MeasureText`), the copied prefix and the quick message are Rust values;
//! the old rectangles and string scratch are gone.

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::A0;
use ssx3_ee_rt::cpu::reg::{A2, GP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_render::text_draw::{measure_bytes_value, measure_text_value};
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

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

/// Call guest code at `target`: a0..a3 are set from `args` (unlisted ones zero), arguments five
/// to eight go to t0..t3. Whole 64-bit register values are passed on unchanged.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + 8`: the adjusted `this` and the target (`lh` first, then `lw`, as the old code).
fn vslot(c: &mut Cpu, object: u64, slot: u32) -> (u64, u32) {
    let table = rd(c, object, f::VTABLE) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Call the virtual method in slot `slot` of `object`'s table (`this = object + delta`); `args`
/// are the registers after `this`.
fn vcall(c: &mut Cpu, object: u64, slot: u32, args: &[u64]) -> Result<u64, Unwound> {
    let (receiver, target) = vslot(c, object, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// The popup object (`cKeyboardPopup`, derived from `UIState`): field offsets.

mod f {
    pub const VTABLE: u32 = 0x08;
    /// The UI engine (the owner the popup was created with).
    pub const ENGINE: u32 = 0x10;
    /// The parent state the popup reports its result to.
    pub const PARENT: u32 = 0x20;
    /// The popup's screen (`cUIScreen`), 0 until `Init` created it.
    pub const SCREEN: u32 = 0x40;
    /// Widgets found by `OnWidgetCreated`.
    pub const PANEL_48: u32 = 0x48;
    pub const PANEL_4C: u32 = 0x4c;
    pub const PANEL_50: u32 = 0x50;
    /// Non-zero while an accept is pending (the next key press accepts first).
    pub const PENDING: u32 = 0x54;
    /// Non-zero when the "delete" key follows the text length.
    pub const NEED_TEXT: u32 = 0x58;
    /// Set to 1 when the accept key was pressed.
    pub const ACCEPTED: u32 = 0x5c;
    pub const MAX_LENGTH: u32 = 0x60;
    pub const MIN_LENGTH: u32 = 0x64;
    /// The caps flag (a word) and the shift flag (a word).
    pub const CAPS: u32 = 0x68;
    pub const SHIFT: u32 = 0x6c;
    /// Non-zero: the entry text is masked (password entry).
    pub const MASKED: u32 = 0x70;
    /// The entry text (a NUL-terminated byte string, `MAX_LENGTH + 1` bytes at most).
    pub const TEXT: u32 = 0x74;
    /// The visible window of the text (a copy) and its masked version.
    pub const WINDOW: u32 = 0xb4;
    pub const MASKED_WINDOW: u32 = 0xf4;
    /// The cursor index into `TEXT`.
    pub const CURSOR: u32 = 0x134;
    /// The scroll window: first and one-past-last visible character.
    pub const START: u32 = 0x138;
    pub const END: u32 = 0x13c;
    /// The key under the cursor (an index into the 0x54-key tables).
    pub const KEY: u32 = 0x140;
    /// The key-state word (0 / 1 / 2) the movers keep for the key highlight.
    pub const KEY_MODE: u32 = 0x144;
    /// The per-key enabled words: lower-case table and upper-case table (0x54 words each).
    pub const LOWER: u32 = 0x148;
    pub const UPPER: u32 = 0x298;
    /// Geometry of the entry text widget and of the cursor widget (floats).
    pub const TEXT_POSITION: u32 = 0x3e8;
    pub const TEXT_SIZE: u32 = 0x3f4;
    pub const CURSOR_BASE: u32 = 0x400;
    pub const CURSOR_POSITION: u32 = 0x40c;
    pub const CURSOR_LIMIT: u32 = 0x410;
    pub const DIRTY: u32 = 0x418;
    pub const ENTRY_WIDGET: u32 = 0x41c;
    /// Non-zero: accepting closes the popups above.
    pub const CLOSE_ON_ACCEPT: u32 = 0x420;
    pub const STRING: u32 = 0x424;
    pub const BUFFER: u32 = 0x428;
    pub const TEXT_ID: u32 = 0x42c;
    /// The last mover that ran (0 up, 1 down, 2 left, 3 right).
    pub const MOVE_STATE: u32 = 0x430;
    pub const PREV_KEY: u32 = 0x434;
    pub const NOTIFY: u32 = 0x438;
    /// The key-layout mode (0, 1 or 2).
    pub const LAYOUT: u32 = 0x43c;
    pub const UPDATE_FLAG: u32 = 0x440;
}

/// Number of keys in the two key tables.
const KEY_COUNT: u32 = 0x54;
/// The ASCII glyph of each key (`D_00441390`), the shifted glyph (`D_004413E8`).
const GLYPHS: u32 = 0x0044_1390;
const GLYPHS_SHIFTED: u32 = 0x0044_13e8;
/// `*` in the glyph table: the key does not exist.
const NO_KEY: u64 = 0x2a;

/// `cKeyboardPopup` vtable (`D_0046BEC8`).
const KEYBOARD_VTABLE: u64 = 0x0046_bec8;

// Globals (gp-relative words).
const POPUP_OWNER_GP: i32 = -0x204;
const APP_GP: i32 = -0x848;
const ON_GP: i32 = -0x1680;

// Callees outside this unit.
const MEM_FREE: u32 = 0x0031_7e98;
const BX_STRING_DTOR: u32 = 0x0031_8260;
const UI_STATE_DTOR: u32 = 0x0039_e390;
const UI_STATE_UPDATE: u32 = 0x0039_e510;
const UI_STATE_ON_ACTIVATE: u32 = 0x0039_e4c0;
const UI_STATE_CTOR_2: u32 = 0x0039_e318;
const CLOSE_TOP_STATES: u32 = 0x0039_f190;
const PUSH_POPUP: u32 = 0x0039_f290;
const STR_HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_THREAD: u32 = 0x0039_c870;
const FIND_OBJECT: u32 = 0x0039_d860;
const LOOKUP_VALUE: u32 = 0x0039_c778;
const STRLEN: u32 = 0x0041_6810;
const STRCPY: u32 = 0x0041_66f4;
const STRCAT: u32 = 0x0041_62d0;
const STRNCPY: u32 = 0x0041_6ce0;
const MEMSET: u32 = 0x0041_6210;
#[cfg(test)]
const SPRINTF: u32 = 0x0041_7828;
#[cfg(test)]
const MEASURE_TEXT: u32 = 0x0039_1fb0;
const UI_TEXT_GET_FONT: u32 = 0x003a_04f0;
const UI_TEXT_SET_STRING: u32 = 0x003a_0c50;
const UI_TEXT_SET_WIDE_STRING: u32 = 0x003a_0e90;
const UI_TEXT_SET_TEXT_ID: u32 = 0x003a_1000;
const USTR_LEN: u32 = 0x003d_bca0;
const USTR_COPY: u32 = 0x003d_be20;
#[cfg(test)]
const USTR_TO_ASCII: u32 = 0x003d_cb20;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const BX_STRING_RELEASE: u32 = 0x0031_80b8;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GET_QUICK_MESSAGE_KEY: u32 = 0x0014_f678;
const GET_QUICK_MESSAGE: u32 = 0x0014_f6a8;
const SET_FUNCTION_KEYS_ENABLED: u32 = 0x001c_e468;
const SET_STATIC_TEXT: u32 = 0x001c_cf00;
const HELP_POPUP_CTOR: u32 = 0x001d_9d48;
const HELP_POPUP_SET_NUM_BUTTONS: u32 = 0x001d_a528;
const HELP_POPUP_SET_BUTTON_HELP: u32 = 0x001d_a510;
const HELP_POPUP_SET_BODY_TEXT: u32 = 0x001d_a530;

/// `a1 == -1` as the old code tests it: the whole register.
const MINUS_ONE: u64 = u64::MAX;

// ---------------------------------------------------------------------------------------------
// Construction, destruction, the state hooks.

/// `~cKeyboardPopup(this, flags)` (0x1cb138): restore the base vtable, drop the static buffer,
/// release the string, then run the base destructor with the deletion flags unchanged.
pub fn keyboard_popup_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, f::VTABLE, KEYBOARD_VTABLE);
    let buffer = rd(c, this, f::BUFFER);
    if buffer != 0 {
        call(c, MEM_FREE, &[buffer])?;
        wr(c, this, f::BUFFER, 0);
    }
    call(c, BX_STRING_DTOR, &[sx(at(this, f::STRING)), 2])?;
    call(c, UI_STATE_DTOR, &[this, flags])?;
    Ok(())
}

/// `cKeyboardPopup_Init(this)` (0x1cb1a0): create the popup's screen and start its first frame.
pub fn keyboard_popup_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, f::ENGINE);
    let name = call(c, STR_HASH, &[0x0046_6388])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, f::SCREEN, screen);
    if screen != 0 {
        call(c, START_THREAD, &[screen, 0, 0])?;
    }
    Ok(())
}

/// `cKeyboardPopup_Update(this)` (0x1cb208): run the base update, close the popups above on the
/// input condition, and notify the parent while the update flag is set.
pub fn keyboard_popup_update(c: &mut Cpu, this: u64) -> Flow {
    call(c, UI_STATE_UPDATE, &[this])?;
    let owner_slot = global(c, POPUP_OWNER_GP);
    let owner = c.lw(owner_slot);
    if owner != 0 && rd(c, owner, 0x64) == 0 {
        let app_slot = global(c, APP_GP);
        let app = c.lw(app_slot);
        if rd(c, app, 0x84) != 0 {
            let engine = rd(c, this, f::ENGINE);
            call(c, CLOSE_TOP_STATES, &[sx(at(engine, 0x18)), 1])?;
        }
    }
    if rd(c, this, f::UPDATE_FLAG) != 0 {
        let parent = rd(c, this, f::PARENT);
        if parent != 0 {
            // `a1` still holds the parent object here (the old code never reloaded it).
            vcall(c, parent, 0x60, &[parent])?;
        }
    }
    Ok(())
}

/// `cKeyboardPopup_OnWidgetAction(this, widget, action)` (0x1cb290): close the popups above on
/// the two "back" actions (5 and 6 of the whole register).
pub fn keyboard_popup_on_widget_action(c: &mut Cpu, this: u64, _widget: u64, action: u64) -> Flow {
    if (5..7).contains(&action) {
        let engine = rd(c, this, f::ENGINE);
        call(c, CLOSE_TOP_STATES, &[sx(at(engine, 0x18)), 1])?;
    }
    Ok(())
}

/// `cKeyboardPopup_OnWidgetCreated(this, widget)` (0x1cb2c8): hide the first widget while it is
/// not wanted and remember the three panel widgets by name.
pub fn keyboard_popup_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    const NAMES: [u64; 4] = [0x0046_6398, 0x0046_63a8, 0x0046_63b8, 0x0046_63c8];
    let mut name = rd(c, widget, 0x38);
    let mut hash = call(c, STR_HASH, &[NAMES[0]])?;
    if name == hash {
        vcall(c, widget, 0x48, &[0])?;
        let on = c.lw(global(c, ON_GP));
        if on ^ 1 == 0 {
            vcall(c, widget, 0x48, &[1])?;
        }
        let app = c.lw(global(c, APP_GP));
        if rd(c, app, 0x84) != 0 {
            vcall(c, widget, 0x48, &[0])?;
        }
        return Ok(());
    }
    for (name_index, field) in [(1, f::PANEL_48), (2, f::PANEL_50), (3, f::PANEL_4C)] {
        name = rd(c, widget, 0x38);
        hash = call(c, STR_HASH, &[NAMES[name_index]])?;
        if name == hash {
            wr(c, this, field, widget);
            return Ok(());
        }
    }
    Ok(())
}

/// `cKeyboardPopup_v24(this, a1, a2)` (0x1cb3d0): forward to the parent's slot 24 while the
/// notify flag is set; 0 otherwise.
pub fn keyboard_popup_v24(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> Result<u64, Unwound> {
    if rd(c, this, f::NOTIFY) != 0 {
        let parent = rd(c, this, f::PARENT);
        if parent != 0 {
            // The old body loads the parent into `a3` (`lw a3,0x20(a0)`) and dispatches through it
            // (`addu a0,a3,a0`), so the callee also gets the whole parent word in `a3`.
            return vcall(c, parent, 0xc0, &[a1, a2, parent]);
        }
    }
    Ok(0)
}

// ---------------------------------------------------------------------------------------------
// The key grid: which keys exist and are enabled, and the cursor movers.

/// The "upper" selector the key tables use (`IsKeyEnabled` and every mover): the caps word and the
/// shift word combine to 0/1, except on keys 15..=26 (the digit row), where the selector is the
/// shift word xor 1 (not reduced to a boolean).
fn key_selector(c: &mut Cpu, this: u64, key: u32) -> u64 {
    let caps = rd(c, this, f::CAPS);
    let shift = rd(c, this, f::SHIFT);
    let mut selector = if shift == 0 {
        (caps != 0) as u64
    } else {
        (caps != 0) as u64 ^ 1
    };
    if key.wrapping_sub(0xf) < 0xc {
        selector = rd(c, this, f::SHIFT) ^ 1;
    }
    selector
}

/// `cKeyboardPopup_IsKeyEnabled(this, key, out)` (0x1ce560) as a Rust function: the returned
/// enabled word and, when `want_out`, the word the old code stored through `out`. The `out`
/// word is the entry of the other table: the movers' "second word" (`val`).
fn key_enabled(c: &mut Cpu, this: u64, key: u32, want_out: bool) -> (u64, u64) {
    let selector = key_selector(c, this, key);
    let offset = key << 2;
    let lower = at(this, offset.wrapping_add(f::LOWER));
    let upper = at(this, offset.wrapping_add(f::UPPER));
    if selector == 0 {
        let out = if want_out { c.lw(lower) } else { 0 };
        (c.lw(upper), out)
    } else {
        let out = if want_out { c.lw(upper) } else { 0 };
        (c.lw(lower), out)
    }
}

/// `cKeyboardPopup_IsKeyEnabled(this, key, out)` (0x1ce560): the enabled word of `key`; the
/// other table's word is stored through `out` when it is not null (before the answer is read:
/// `out` may alias the answer's table entry).
pub fn keyboard_popup_is_key_enabled(c: &mut Cpu, this: u64, key: u64, out: u64) -> u64 {
    let key = key as u32;
    let selector = key_selector(c, this, key);
    let offset = key << 2;
    let lower = at(this, offset.wrapping_add(f::LOWER));
    let upper = at(this, offset.wrapping_add(f::UPPER));
    let (stored, answered) = if selector == 0 {
        (lower, upper)
    } else {
        (upper, lower)
    };
    if out != 0 {
        let word = c.lw(stored);
        c.sw(out as u32, word);
    }
    c.lw(answered)
}

/// The glyph byte (sign-extended) of key `key` in the table at `table`.
fn glyph(c: &mut Cpu, table: u32, key: u32) -> u64 {
    c.lb(key.wrapping_add(table))
}

/// After the key index changed: skip the `*` keys by stepping with `step` (storing every step,
/// as the old code did).
fn skip_missing_keys(c: &mut Cpu, this: u64, mut key: u32, step: u32) -> u32 {
    while glyph(c, GLYPHS, key) == NO_KEY {
        key = key.wrapping_add(step);
        wr(c, this, f::KEY, key as u64);
    }
    key
}

/// The state the movers share: the stored "previous key" and the mover state, with the
/// bookkeeping the movers do first when called from the input handler (`step != 0`): remember
/// the current key as the previous one and the mover id. Returns the old state word.
struct Entry {
    key: u32,
    previous: u64,
    state: u64,
}

fn mover_entry(c: &mut Cpu, this: u64) -> Entry {
    let key = rd(c, this, f::KEY) as u32;
    let previous = rd(c, this, f::PREV_KEY);
    let state = rd(c, this, f::MOVE_STATE);
    Entry {
        key,
        previous,
        state,
    }
}

/// The "(v == 2) || (selector, v == 0)" test every mover makes before it jumps back to the key
/// it came from (the key-mode word is 0 or 2).
fn mode_allows_return(c: &mut Cpu, this: u64) -> bool {
    let mode = rd(c, this, f::KEY_MODE);
    mode == 2 || mode == 0
}

/// What a mover stores into the key-mode word when its target was disabled and the other table's
/// word `val` is set: whether the selector is 0.
fn disabled_mode(selector: u64) -> u64 {
    (selector == 0) as u64
}

/// `cKeyboardPopup_MoveLeft(this, step)` (0x1cb500): step the cursor key left, wrapping inside
/// its row and skipping the keys that do not exist; keeps stepping while the key is disabled.
/// The old body recurses with `step == 0`; the recursion is a loop here (the mode word ends up
/// with the first pending store from the outermost level, or 2 from the enabled key).
pub fn keyboard_move_left(c: &mut Cpu, this: u64, step: u64) {
    let entry = mover_entry(c, this);
    let mut selector = key_selector(c, this, entry.key);
    if step != 0 {
        wr(c, this, f::PREV_KEY, entry.key as u64);
        wr(c, this, f::MOVE_STATE, 2);
        if entry.state == 3 {
            wr(c, this, f::KEY, entry.previous);
            return;
        }
    }
    let mut pending: Option<u64> = None;
    loop {
        let key = rd(c, this, f::KEY) as u32;
        let next = if matches!(key, 0 | 0xe | 0x1c | 0x2a | 0x38 | 0x46) {
            rd(c, this, f::KEY).wrapping_add(0xd) as u32
        } else {
            key.wrapping_sub(1)
        };
        wr(c, this, f::KEY, next as u64);
        skip_missing_keys(c, this, next, 1u32.wrapping_neg());
        let key = rd(c, this, f::KEY) as u32;
        let (enabled, val) = key_enabled(c, this, key, true);
        if enabled != 0 {
            wr(c, this, f::KEY_MODE, pending.unwrap_or(2));
            return;
        }
        if pending.is_none() && val != 0 {
            pending = Some(disabled_mode(selector));
        }
        selector = key_selector(c, this, key);
    }
}

/// `cKeyboardPopup_MoveRight(this, step)` (0x1cb650).
pub fn keyboard_move_right(c: &mut Cpu, this: u64, step: u64) {
    let entry = mover_entry(c, this);
    let mut selector = key_selector(c, this, entry.key);
    if step != 0 {
        wr(c, this, f::PREV_KEY, entry.key as u64);
        wr(c, this, f::MOVE_STATE, 3);
        if entry.state == 2 && mode_allows_return(c, this) {
            let (enabled, _) = key_enabled(c, this, entry.previous as u32, false);
            if enabled != 0 {
                wr(c, this, f::KEY, entry.previous);
                return;
            }
        }
    }
    let mut pending: Option<u64> = None;
    loop {
        let key = rd(c, this, f::KEY) as u32;
        let next = if matches!(key, 0xd | 0x1b | 0x29 | 0x37 | 0x45 | 0x53) {
            rd(c, this, f::KEY).wrapping_sub(0xd) as u32
        } else {
            key.wrapping_add(1)
        };
        wr(c, this, f::KEY, next as u64);
        skip_missing_keys(c, this, next, 1);
        let key = rd(c, this, f::KEY) as u32;
        let (enabled, val) = key_enabled(c, this, key, true);
        if enabled != 0 {
            wr(c, this, f::KEY_MODE, pending.unwrap_or(2));
            return;
        }
        if pending.is_none() && val != 0 {
            pending = Some(disabled_mode(selector));
        }
        selector = key_selector(c, this, key);
    }
}

/// Apply the pending mode store of the outer recursion levels (the deepest level that returned
/// early stored nothing itself).
fn finish_pending(c: &mut Cpu, this: u64, pending: Option<u64>) {
    if let Some(mode) = pending {
        wr(c, this, f::KEY_MODE, mode);
    }
}

/// `cKeyboardPopup_MoveUp(this, step)` (0x1cb7f0): one row up; the three top rows are handled by
/// the row movers.
pub fn keyboard_popup_move_up(c: &mut Cpu, this: u64, step: u64) {
    let entry = mover_entry(c, this);
    let mut selector = key_selector(c, this, entry.key);
    if step != 0 {
        wr(c, this, f::PREV_KEY, entry.key as u64);
        wr(c, this, f::MOVE_STATE, 0);
        if entry.state == 1 && mode_allows_return(c, this) {
            let (enabled, _) = key_enabled(c, this, entry.previous as u32, false);
            if enabled != 0 {
                wr(c, this, f::KEY, entry.previous);
                return;
            }
        }
    }
    let mut pending: Option<u64> = None;
    loop {
        let key = rd(c, this, f::KEY) as u32;
        let handled = if key.wrapping_sub(0x46) < 0xe {
            keyboard_popup_move_up_from_bottom_row(c, this, selector)
        } else if key.wrapping_sub(0xe) < 0xe {
            keyboard_popup_move_up_from_digit_row(c, this, selector)
        } else if key < 0xe {
            keyboard_popup_move_up_from_top_row(c, this, selector)
        } else {
            false
        };
        if handled {
            finish_pending(c, this, pending);
            return;
        }
        let key = rd(c, this, f::KEY) as u32;
        let next = if key < 0xe {
            key.wrapping_add(0x46)
        } else {
            (rd(c, this, f::KEY) as u32).wrapping_sub(0xe)
        };
        wr(c, this, f::KEY, next as u64);
        skip_missing_keys(c, this, next, 1u32.wrapping_neg());
        let key = rd(c, this, f::KEY) as u32;
        let (enabled, val) = key_enabled(c, this, key, true);
        if enabled != 0 {
            wr(c, this, f::KEY_MODE, pending.unwrap_or(2));
            return;
        }
        if pending.is_none() && val != 0 {
            pending = Some(disabled_mode(selector));
        }
        selector = key_selector(c, this, key);
    }
}

/// `cKeyboardPopup_MoveDown(this, step)` (0x1cb9b0).
pub fn keyboard_popup_move_down(c: &mut Cpu, this: u64, step: u64) {
    let entry = mover_entry(c, this);
    let mut selector = key_selector(c, this, entry.key);
    if step != 0 {
        wr(c, this, f::PREV_KEY, entry.key as u64);
        wr(c, this, f::MOVE_STATE, 1);
        if entry.state == 0 && mode_allows_return(c, this) {
            let (enabled, _) = key_enabled(c, this, entry.previous as u32, false);
            if enabled != 0 {
                wr(c, this, f::KEY, entry.previous);
                return;
            }
        }
    }
    let mut pending: Option<u64> = None;
    loop {
        let key = rd(c, this, f::KEY) as u32;
        let handled = if key.wrapping_sub(0x38) < 0xe {
            keyboard_popup_move_down_from_row4(c, this, selector)
        } else if key.wrapping_sub(0x46) < 0xe {
            keyboard_popup_move_down_from_bottom_row(c, this, selector)
        } else if key < 0xe {
            keyboard_popup_move_down_from_top_row(c, this, selector)
        } else {
            false
        };
        if handled {
            finish_pending(c, this, pending);
            return;
        }
        let key = rd(c, this, f::KEY) as u32;
        let wrapped = key.wrapping_sub(0x46);
        let next = if wrapped < 0xe {
            wrapped
        } else {
            key.wrapping_add(0xe)
        };
        wr(c, this, f::KEY, next as u64);
        skip_missing_keys(c, this, next, 1);
        let key = rd(c, this, f::KEY) as u32;
        let (enabled, val) = key_enabled(c, this, key, true);
        if enabled != 0 {
            wr(c, this, f::KEY_MODE, pending.unwrap_or(2));
            return;
        }
        if pending.is_none() && val != 0 {
            pending = Some(disabled_mode(selector));
        }
        selector = key_selector(c, this, key);
    }
}

/// Jump to `target` when its key is enabled; otherwise store the mode word (when the other
/// table's word is set) and tell the caller to search for an enabled key.
fn jump_or_search(c: &mut Cpu, this: u64, target: u32, selector: u64) -> bool {
    let (enabled, val) = key_enabled(c, this, target, true);
    if enabled != 0 {
        wr(c, this, f::KEY, target as u64);
        true
    } else {
        if val != 0 {
            wr(c, this, f::KEY_MODE, disabled_mode(selector));
        }
        false
    }
}

/// `cKeyboardPopup_MoveUpFromTopRow(this, selector)` (0x1cbb70): up out of the top row onto the
/// function keys (0x4b, 0x4c or 0x4f); returns whether it handled the key.
pub fn keyboard_popup_move_up_from_top_row(c: &mut Cpu, this: u64, selector: u64) -> bool {
    let key = rd(c, this, f::KEY) as u32;
    let target = if key.wrapping_sub(5) < 4 {
        0x4b
    } else if key.wrapping_sub(9) < 2 {
        0x4c
    } else if key.wrapping_sub(0xb) < 2 {
        0x4f
    } else {
        return false;
    };
    if !jump_or_search(c, this, target, selector) {
        keyboard_popup_find_enabled_in_column_from_bottom(c, this, MINUS_ONE);
    }
    true
}

/// `cKeyboardPopup_MoveDownFromTopRow(this, selector)` (0x1cbc48).
pub fn keyboard_popup_move_down_from_top_row(c: &mut Cpu, this: u64, selector: u64) -> bool {
    let key = rd(c, this, f::KEY) as u32;
    let target = match key {
        4 => 0x10,
        5 => 0x12,
        _ => return false,
    };
    if !jump_or_search(c, this, target, selector) {
        keyboard_popup_step_down_to_enabled_key(c, this);
    }
    true
}

/// `cKeyboardPopup_MoveDownFromBottomRow(this, selector)` (0x1cbce8).
pub fn keyboard_popup_move_down_from_bottom_row(c: &mut Cpu, this: u64, selector: u64) -> bool {
    let key = rd(c, this, f::KEY) as u32;
    let val = if key == 0x4c {
        let (enabled, _) = key_enabled(c, this, 0, true);
        if enabled != 0 {
            wr(c, this, f::KEY, 9);
            return true;
        }
        let (enabled, val) = key_enabled(c, this, 0x17, true);
        if enabled != 0 {
            wr(c, this, f::KEY, 0x17);
            return true;
        }
        val
    } else if key == 0x4b {
        let (enabled, val) = key_enabled(c, this, 0x13, true);
        if enabled != 0 {
            wr(c, this, f::KEY, 0x13);
            return true;
        }
        val
    } else {
        return false;
    };
    if val != 0 {
        wr(c, this, f::KEY_MODE, disabled_mode(selector));
    }
    keyboard_popup_find_enabled_in_column_from_top(c, this);
    true
}

/// `cKeyboardPopup_MoveUpFromBottomRow(this, selector)` (0x1cbf20).
pub fn keyboard_popup_move_up_from_bottom_row(c: &mut Cpu, this: u64, selector: u64) -> bool {
    let key = rd(c, this, f::KEY) as u32;
    if key != 0x4c && key != 0x4f {
        return false;
    }
    if !jump_or_search(c, this, 0x42, selector) {
        keyboard_popup_step_up_to_enabled_key(c, this);
    }
    true
}

/// `cKeyboardPopup_MoveDownFromRow4(this, selector)` (0x1cbfc0).
pub fn keyboard_popup_move_down_from_row4(c: &mut Cpu, this: u64, selector: u64) -> bool {
    let key = rd(c, this, f::KEY) as u32;
    let target = if key == 0x39 || key.wrapping_sub(0x3a) < 8 {
        0x4b
    } else if key == 0x42 {
        0x4c
    } else {
        return false;
    };
    if !jump_or_search(c, this, target, selector) {
        keyboard_popup_find_enabled_in_column_from_top(c, this);
    }
    true
}

/// `cKeyboardPopup_MoveUpFromDigitRow(this, selector)` (0x1cbdb0).
pub fn keyboard_popup_move_up_from_digit_row(c: &mut Cpu, this: u64, selector: u64) -> bool {
    let (zero_enabled, _) = key_enabled(c, this, 0, false);
    let key = rd(c, this, f::KEY) as u32;
    if zero_enabled != 0 {
        let target = if key.wrapping_sub(0x10) < 2 {
            4
        } else if key == 0x12 {
            5
        } else {
            return false;
        };
        wr(c, this, f::KEY, target);
        return true;
    }
    let target = if key.wrapping_sub(0xf) < 8 {
        0x4b
    } else if key == 0x17 {
        0x4c
    } else if key == 0x1a {
        0x53
    } else if key.wrapping_sub(0x18) < 2 {
        0x4f
    } else {
        return false;
    };
    if !jump_or_search(c, this, target, selector) {
        // The key the digit row started on decides where the search begins (0x14: key 0x3e).
        if target == 0x4b && rd(c, this, f::KEY) as u32 == 0x14 {
            keyboard_popup_find_enabled_in_column_from_bottom(c, this, 0x3e);
        } else {
            keyboard_popup_find_enabled_in_column_from_bottom(c, this, MINUS_ONE);
        }
    }
    true
}

/// `cKeyboardPopup_FindEnabledInColumnFromTop(this)` (0x1cc090): from the key one column row
/// above the bottom (`key - 0x38`), step down by rows (0xe keys) to the first enabled key.
pub fn keyboard_popup_find_enabled_in_column_from_top(c: &mut Cpu, this: u64) {
    let mut key = (rd(c, this, f::KEY) as u32).wrapping_sub(0x38);
    while key_enabled(c, this, key, false).0 == 0 {
        key = key.wrapping_add(0xe);
    }
    wr(c, this, f::KEY, key as u64);
}

/// `cKeyboardPopup_FindEnabledInColumnFromBottom(this, start)` (0x1cc0e0): from `start` (or the
/// current key plus 0x38 when `start` is -1), step up by rows to the first enabled key.
pub fn keyboard_popup_find_enabled_in_column_from_bottom(c: &mut Cpu, this: u64, start: u64) {
    let mut key = if start == MINUS_ONE {
        (rd(c, this, f::KEY) as u32).wrapping_add(0x38)
    } else {
        start as u32
    };
    while key_enabled(c, this, key, false).0 == 0 {
        key = key.wrapping_sub(0xe);
    }
    wr(c, this, f::KEY, key as u64);
}

/// `cKeyboardPopup_StepUpToEnabledKey(this)` (0x1cc140).
pub fn keyboard_popup_step_up_to_enabled_key(c: &mut Cpu, this: u64) {
    let mut key = (rd(c, this, f::KEY) as u32).wrapping_sub(0xe);
    while key_enabled(c, this, key, false).0 == 0 {
        key = key.wrapping_sub(0xe);
    }
    wr(c, this, f::KEY, key as u64);
}

/// `cKeyboardPopup_StepDownToEnabledKey(this)` (0x1cc190).
pub fn keyboard_popup_step_down_to_enabled_key(c: &mut Cpu, this: u64) {
    let mut key = (rd(c, this, f::KEY) as u32).wrapping_add(0xe);
    while key_enabled(c, this, key, false).0 == 0 {
        key = key.wrapping_add(0xe);
    }
    wr(c, this, f::KEY, key as u64);
}

// ---------------------------------------------------------------------------------------------
// Text editing: insert, key lookup, the scroll window and the cursor widget.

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

/// `lwc1`: the float word at `address`.
fn float_at(c: &mut Cpu, address: u32) -> FpuF32 {
    FpuF32(c.lw(address) as u32)
}

/// `cKeyboardPopup_InsertChar(this, value)` (0x1cc620): put the (sign-extended) byte at the
/// cursor; at the end of the text also terminate it and extend the window, otherwise just step
/// the cursor while it stays below `MAX_LENGTH - 1`.
pub fn keyboard_popup_insert_char(c: &mut Cpu, this: u64, value: u64) -> Flow {
    let byte = value as u8;
    let text = sx(at(this, f::TEXT));
    let length = call(c, STRLEN, &[text])?;
    let cursor = rd(c, this, f::CURSOR);
    c.sb((text as u32).wrapping_add(cursor as u32), byte as u64);
    if cursor == length {
        let max = rd(c, this, f::MAX_LENGTH);
        let cursor = rd(c, this, f::CURSOR);
        let limit = sx((max as u32).wrapping_sub(1));
        if cursor == limit {
            c.sb((text as u32).wrapping_add(max as u32), 0);
            let cursor = rd(c, this, f::CURSOR);
            wr(c, this, f::END, sx((cursor as u32).wrapping_add(1)));
        } else {
            if (cursor as i64) < (limit as i64) {
                wr(c, this, f::CURSOR, sx((cursor as u32).wrapping_add(1)));
            }
            let cursor = rd(c, this, f::CURSOR);
            c.sb((text as u32).wrapping_add(cursor as u32), 0);
            let end = rd(c, this, f::END);
            wr(c, this, f::END, sx((end as u32).wrapping_add(1)));
        }
    } else {
        let max = rd(c, this, f::MAX_LENGTH);
        let cursor = rd(c, this, f::CURSOR);
        let limit = sx((max as u32).wrapping_sub(1));
        if (cursor as i64) < (limit as i64) {
            wr(c, this, f::CURSOR, sx((cursor as u32).wrapping_add(1)));
        }
    }
    Ok(())
}

/// `cKeyboardPopup_HandleKeyChar(this, ch)` (0x1cc6e8): select the key that types `ch`.
/// 0x60 selects key 0xe; otherwise the first existing key whose glyph (either case) is `ch` and
/// that is enabled. Answers 1 when the key moved, 0 otherwise.
pub fn keyboard_popup_handle_key_char(c: &mut Cpu, this: u64, ch: u64) -> u64 {
    let ch = ch as u8 as i8 as i64 as u64;
    if ch == 0x60 {
        wr(c, this, f::KEY, 0xe);
        return 1;
    }
    for key in 0..KEY_COUNT {
        let lower = glyph(c, GLYPHS, key);
        if lower != ch {
            let upper = glyph(c, GLYPHS_SHIFTED, key);
            if upper != ch {
                continue;
            }
        }
        if lower == NO_KEY {
            continue;
        }
        if lower == 0x40 {
            let upper = glyph(c, GLYPHS_SHIFTED, key);
            if upper == lower {
                continue;
            }
        }
        if key_enabled(c, this, key, false).0 != 0 {
            wr(c, this, f::KEY, key as u64);
            return 1;
        }
        return 0;
    }
    0
}

/// `cKeyboardPopup_TypeCurrentKey(this)` (0x1cc7c8): type the glyph of the key under the cursor
/// (the glyph table follows the caps/shift selector).
pub fn keyboard_popup_type_current_key(c: &mut Cpu, this: u64) -> Flow {
    let key = rd(c, this, f::KEY) as u32;
    let selector = key_selector(c, this, key);
    let table = if selector != 0 {
        GLYPHS
    } else {
        GLYPHS_SHIFTED
    };
    let character = glyph(c, table, key);
    keyboard_popup_insert_char(c, this, character)
}

/// `cKeyboardPopup_MaskText(this, text)` (0x1cce98): fill the masked window with `*` (one per
/// character of `text`) and terminate it.
pub fn keyboard_popup_mask_text(c: &mut Cpu, this: u64, text: u64) -> Flow {
    let length = call(c, STRLEN, &[text])?;
    if (length as i64) > 0 {
        let masked = at(this, f::MASKED_WINDOW);
        let mut index = 0u32;
        loop {
            c.sb(masked.wrapping_add(index), NO_KEY);
            index = index.wrapping_add(1);
            if !((sx(index) as i64) < (length as i64)) {
                break;
            }
        }
    }
    c.sb(at(this, f::MASKED_WINDOW).wrapping_add(length as u32), 0);
    Ok(())
}

/// `cKeyboardPopup_ApplyFontScale(this, text)` (0x1ce4c8): scale the font of the text object by
/// the object's own scale (`+0x50`, `+0x54`), storing the product in the font's `+0x38/+0x3c`.
pub fn keyboard_popup_apply_font_scale(c: &mut Cpu, object: u64) -> Flow {
    // The scale is copied before the font is looked up.
    let scale = load64(c, at(object, 0x50));
    let font = call(c, UI_TEXT_GET_FONT, &[object])?;
    let (sx_, sy_) = (FpuF32(scale as u32), FpuF32((scale >> 32) as u32));
    with_font(c, font as u32, |f| {
        f.scale = [
            (FpuF32::from_f32(f.base_scale[0]) * sx_).to_f32(),
            (FpuF32::from_f32(f.base_scale[1]) * sy_).to_f32(),
        ];
    });
    Ok(())
}

/// Name hashes of widgets the popup looks up.
const NAME_ENTRY_TEXT: u64 = 0x0046_6530;
const NAME_ARROW_LEFT: u64 = 0x0046_6540;
const NAME_ARROW_RIGHT: u64 = 0x0046_6558;
const NAME_CURSOR: u64 = 0x0046_6570;
const NAME_STATIC_TEXT: u64 = 0x0046_6580;
const STATIC_BUFFER_NAME: u64 = 0x0046_6590;

/// The widget `name` of the popup's screen (hash, then lookup in the current screen word).
fn find_widget(c: &mut Cpu, this: u64, name: u64) -> Result<u64, Unwound> {
    let hash = call(c, STR_HASH, &[name])?;
    let screen = rd(c, this, f::SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

/// Copy the visible part of the text (`START..END`) into the window buffer (object state), rescale
/// the font and measure the window with the widget's font; answers the measured width.
fn refresh_window(c: &mut Cpu, this: u64, object: u64, window: u64) -> Result<FpuF32, Unwound> {
    let end = rd(c, this, f::END);
    let start = rd(c, this, f::START);
    let length = sx((end as u32).wrapping_sub(start as u32));
    let source = sx(at(this, (start as u32).wrapping_add(f::TEXT)));
    call(c, STRNCPY, &[window, source, length])?;
    c.sb((window as u32).wrapping_add(length as u32), 0);
    keyboard_popup_apply_font_scale(c, object)?;
    measure_string(c, object, Text::Guest(window), false)
}

/// The string `measure_string` measures.
enum Text<'a> {
    /// A guest string (the window buffer of the popup object).
    Guest(u64),
    /// Text this code owns.
    Bytes(&'a [u8]),
}

/// `Font_MeasureText(font, string, &rect, flag)` with the font's scale in f12/f13, as the owned
/// core: the measured width (`x1`, the word the old rectangle held at `+8`). `flag` is the
/// fixed-advance switch.
fn measure_string(c: &mut Cpu, object: u64, text: Text, flag: bool) -> Result<FpuF32, Unwound> {
    let font = call(c, UI_TEXT_GET_FONT, &[object])?;
    let scale = read_font(c, font as u32, |f| {
        [FpuF32::from_f32(f.scale[0]), FpuF32::from_f32(f.scale[1])]
    });
    c.f[12] = scale[0].0;
    c.f[13] = scale[1].0;
    let font = font as u32;
    let (edges, _) = match text {
        Text::Guest(string) => measure_text_value(c, font, string as u32, flag, scale),
        Text::Bytes(bytes) => measure_bytes_value(c, font, bytes, flag, scale),
    };
    Ok(edges[2])
}

/// The scroll window fit: shrink the window from the far side while it is wider than the
/// widget (minus the cursor margin at the end of the text), then widen it while there is room.
fn fit_window(c: &mut Cpu, this: u64, direction: u64, text: u64, window: u64, object: u64) -> Flow {
    let mut measured = refresh_window(c, this, object, window)?;
    // f20 is loaded in the delay slot of the next call (before it runs).
    let mut width = float_at(c, at(this, f::TEXT_SIZE));
    let length = call(c, STRLEN, &[text])?;
    let cursor = rd(c, this, f::CURSOR);
    if cursor == length {
        let margin = float_at(c, at(this, f::CURSOR_BASE));
        width = width - margin;
        if width.lt(measured) && direction != 0 {
            width = width + margin;
        }
    }
    while width.lt(measured) {
        if direction == 0 {
            let start = rd(c, this, f::START);
            wr(c, this, f::START, sx((start as u32).wrapping_add(1)));
        } else {
            let end = rd(c, this, f::END);
            wr(c, this, f::END, sx((end as u32).wrapping_sub(1)));
        }
        measured = refresh_window(c, this, object, window)?;
    }
    let available = float_at(c, at(this, f::TEXT_SIZE)) - float_at(c, at(this, f::CURSOR_BASE));
    if measured.lt(available) {
        let end = rd(c, this, f::END);
        let max = rd(c, this, f::MAX_LENGTH);
        if (end as i64) < (max as i64) {
            loop {
                let end = rd(c, this, f::END);
                wr(c, this, f::END, sx((end as u32).wrapping_add(1)));
                measured = refresh_window(c, this, object, window)?;
                let available =
                    float_at(c, at(this, f::TEXT_SIZE)) - float_at(c, at(this, f::CURSOR_BASE));
                if !measured.lt(available) {
                    break;
                }
                let end = rd(c, this, f::END);
                let max = rd(c, this, f::MAX_LENGTH);
                if !((end as i64) < (max as i64)) {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// `cKeyboardPopup_UpdateScrollWindow(this, direction)` (0x1cc8d8): fit the visible window of the
/// entry text to the widget, then show the two scroll arrows (left while `START != 0`, right
/// while the window ends before the text does).
pub fn keyboard_popup_update_scroll_window(c: &mut Cpu, this: u64, direction: u64) -> Flow {
    let text = sx(at(this, f::TEXT));
    let window = sx(at(this, f::WINDOW));
    let length = call(c, STRLEN, &[text])?;
    if length == 0 {
        c.sb(at(this, f::WINDOW), 0);
    } else {
        let object = find_widget(c, this, NAME_ENTRY_TEXT)?;
        fit_window(c, this, direction, text, window, object)?;
    }
    let left = find_widget(c, this, NAME_ARROW_LEFT)?;
    let start = rd(c, this, f::START);
    vcall(c, left, 0x48, &[(start != 0) as u64])?;
    let right = find_widget(c, this, NAME_ARROW_RIGHT)?;
    let length = call(c, STRLEN, &[text])?;
    if length == 0 {
        vcall(c, right, 0x48, &[0])?;
    } else {
        // The slot is read around the second strlen as the old body did: the table and the
        // delta before it, the function and the window end after it.
        let table = rd(c, right, f::VTABLE) as u32;
        let delta = c.lh(table.wrapping_add(0x48));
        let receiver = sx((right as u32).wrapping_add(delta as u32));
        let length = call(c, STRLEN, &[text])?;
        let end = rd(c, this, f::END);
        let target = c.lw(table.wrapping_add(0x4c)) as u32;
        call(c, target, &[receiver, (end < length) as u64])?;
    }
    Ok(())
}

/// The first `length` bytes of the guest string at `source` (fewer at its NUL): what the old
/// body's private `strncpy` into a scratch buffer produced for the measuring that followed.
fn prefix_bytes(c: &mut Cpu, source: u32, length: u64) -> Vec<u8> {
    let count = if (length as i64) < 0 {
        0
    } else {
        length as u32
    };
    let mut bytes = Vec::new();
    for i in 0..count.min(0x400) {
        let byte = c.lbu(source.wrapping_add(i)) as u8;
        if byte == 0 {
            break;
        }
        bytes.push(byte);
    }
    bytes
}

/// `cKeyboardPopup_UpdateCursor(this)` (0x1ccc30): place the cursor widget behind the text up to
/// the cursor (measured with the widget's font, masked when the entry is a password). The
/// measured widths and the measured prefix are Rust values; only the cursor position record is
/// lent, to the widget's virtual slot `0xa8` (a real boundary).
pub fn keyboard_popup_update_cursor(c: &mut Cpu, this: u64) -> Flow {
    let text = find_widget(c, this, NAME_ENTRY_TEXT)?;
    let widget = find_widget(c, this, NAME_ENTRY_TEXT)?;
    if widget != 0 {
        vcall(c, widget, 0xa0, &[sx(at(this, f::TEXT_SIZE))])?;
        // The 12-byte position (an 8-byte and a 4-byte load) is read before it is stored.
        let low = load64(c, at(widget, 0x44));
        let high = c.lw(at(widget, 0x4c));
        store64(c, at(this, f::TEXT_POSITION), low);
        c.sw(at(this, f::TEXT_POSITION + 8), high);
    }
    let limit = ((float_at(c, at(this, 0x3f8)) + float_at(c, at(this, 0x3ec)))
        - float_at(c, at(this, 0x404)))
        - FpuF32(0x4000_0000);
    c.sw(at(this, f::CURSOR_LIMIT), limit.0 as u64);
    let cursor = rd(c, this, f::CURSOR);
    let character_address = (this as u32)
        .wrapping_add(cursor as u32)
        .wrapping_add(f::TEXT);
    let character = c.lbu(character_address);
    let signed = c.lb(character_address);
    // The cursor widget's position (a copy: the callees may change the object).
    let low = load64(c, at(this, f::CURSOR_BASE));
    let high = c.lw(at(this, f::CURSOR_BASE + 8)) as u32;
    let mut position = [low as u32, (low >> 32) as u32, high];
    if signed != 0 {
        let masked = rd(c, this, f::MASKED);
        let shown = (if masked == 0 { character } else { NO_KEY }) as u8;
        keyboard_popup_apply_font_scale(c, text)?;
        let width = measure_string(c, text, Text::Bytes(&[shown]), shown == 0x20)?;
        position[0] = width.0;
    }
    let cursor_widget = find_widget(c, this, NAME_CURSOR)?;
    // The position record is filled here and lent to the widget's setter, a virtual slot.
    lend(c, 0x10, |c, base| {
        for (i, word) in position.iter().enumerate() {
            c.sw(base.wrapping_add(4 * i as u32), *word as u64);
        }
        vcall(c, cursor_widget, 0xa8, &[sx(base)])
    })?;
    let masked = rd(c, this, f::MASKED);
    let source = if masked == 0 {
        f::WINDOW
    } else {
        keyboard_popup_mask_text(c, this, sx(at(this, f::WINDOW)))?;
        f::MASKED_WINDOW
    };
    let cursor = rd(c, this, f::CURSOR);
    let start = rd(c, this, f::START);
    let length = sx((cursor as u32).wrapping_sub(start as u32));
    // The text before the cursor (the old body copied it to scratch with `strncpy`).
    let prefix = prefix_bytes(c, at(this, source), length);
    keyboard_popup_apply_font_scale(c, text)?;
    let width = measure_string(c, text, Text::Bytes(&prefix), true)?;
    // The cursor widget's new position: the measured width after the text origin.
    let text_x = float_at(c, at(this, f::TEXT_POSITION));
    let moved_x = width + text_x;
    let tail = load64(c, at(this, f::CURSOR_POSITION));
    let z = c.lw(at(this, f::CURSOR_POSITION + 8));
    let vector = (tail & 0xffff_ffff_0000_0000) | moved_x.0 as u64;
    store64(c, at(cursor_widget, 0x44), vector);
    c.sw(at(cursor_widget, 0x4c), z);
    Ok(())
}

/// `cKeyboardPopup_RefreshEntryText(this, direction)` (0x1cc848): refit the window, set the
/// entry text widget (masked when the entry is a password) and move the cursor.
pub fn keyboard_popup_refresh_entry_text(c: &mut Cpu, this: u64, direction: u64) -> Flow {
    keyboard_popup_update_scroll_window(c, this, direction)?;
    let text = find_widget(c, this, NAME_ENTRY_TEXT)?;
    if text != 0 {
        if rd(c, this, f::MASKED) != 0 {
            keyboard_popup_mask_text(c, this, sx(at(this, f::WINDOW)))?;
            call(
                c,
                UI_TEXT_SET_STRING,
                &[text, sx(at(this, f::MASKED_WINDOW))],
            )?;
        } else {
            call(c, UI_TEXT_SET_STRING, &[text, sx(at(this, f::WINDOW))])?;
        }
    }
    keyboard_popup_update_cursor(c, this)
}

/// `cKeyboardPopup_SetStaticWideText(this, text)` (0x1ccf70): before the screen exists keep a
/// heap copy of the wide string (replacing the old one); afterwards set the static text widget.
pub fn keyboard_popup_set_static_wide_text(c: &mut Cpu, this: u64, text: u64) -> Flow {
    if rd(c, this, f::SCREEN) == 0 {
        let old = rd(c, this, f::BUFFER);
        if old != 0 {
            call(c, MEM_FREE, &[old])?;
            wr(c, this, f::BUFFER, 0);
        }
        let length = call(c, USTR_LEN, &[text])?;
        let size = sx(((length as u32).wrapping_add(1)) << 1);
        let copy = call(c, OPERATOR_NEW_NAMED, &[size, STATIC_BUFFER_NAME, 0x100, 0])?;
        wr(c, this, f::BUFFER, copy);
        call(c, USTR_COPY, &[copy, text])?;
    } else {
        let widget = find_widget(c, this, NAME_STATIC_TEXT)?;
        if widget != 0 {
            call(c, UI_TEXT_SET_WIDE_STRING, &[widget, text])?;
        }
    }
    Ok(())
}

/// `cKeyboardPopup_SetStaticTextId(this, id)` (0x1cd020).
pub fn keyboard_popup_set_static_text_id(c: &mut Cpu, this: u64, id: u64) -> Flow {
    if rd(c, this, f::SCREEN) == 0 {
        wr(c, this, f::TEXT_ID, id);
    } else {
        let widget = find_widget(c, this, NAME_STATIC_TEXT)?;
        if widget != 0 {
            call(c, UI_TEXT_SET_TEXT_ID, &[widget, id])?;
        }
    }
    Ok(())
}

/// `cKeyboardPopup_SetMinLength(this, minimum)` (0x1cd0b0): clamp the whole-register value to
/// 0..=63.
pub fn keyboard_popup_set_min_length(c: &mut Cpu, this: u64, minimum: u64) {
    let minimum = minimum as i64;
    let clamped = if minimum < 0 {
        0
    } else if minimum < 64 {
        minimum
    } else {
        0x3f
    };
    wr(c, this, f::MIN_LENGTH, clamped as u64);
}

/// `cKeyboardPopup_OnActivate(this, previous)` (0x1cd2f0): a cursor at the very end of a full
/// entry steps back, then the cursor is re-placed and the base state is activated.
pub fn keyboard_popup_on_activate(c: &mut Cpu, this: u64, previous: u64) -> Flow {
    let cursor = rd(c, this, f::CURSOR);
    let max = rd(c, this, f::MAX_LENGTH);
    if cursor == max {
        wr(c, this, f::CURSOR, sx((cursor as u32).wrapping_sub(1)));
    }
    keyboard_popup_update_cursor(c, this)?;
    call(c, UI_STATE_ON_ACTIVATE, &[this, previous])?;
    Ok(())
}

/// `cKeyboardPopup_EnsureCursorOnEnabledKey(this)` (0x1ce520): when the key under the cursor is
/// disabled, move down to the next enabled key.
pub fn keyboard_popup_ensure_cursor_on_enabled_key(c: &mut Cpu, this: u64) {
    let key = rd(c, this, f::KEY) as u32;
    if key_enabled(c, this, key, false).0 == 0 {
        keyboard_popup_move_down(c, this, 0);
    }
}

/// `cKeyboardPopup_ctor_2(this)` (0x1de288): base constructor with no engine and owner, then the
/// vtable, the default length limit and the default string. Answers `this`.
pub fn keyboard_popup_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, UI_STATE_CTOR_2, &[this, 0, 0])?;
    let string = c.lw(global(c, 0xda0));
    wr(c, this, f::VTABLE, KEYBOARD_VTABLE);
    wr(c, this, f::MAX_LENGTH, 0x3f);
    wr(c, this, f::STRING, string);
    Ok(this)
}

/// `cKeyboardPopup_TransitionOut()` (0x1de2d8): always 1.
pub fn keyboard_popup_transition_out() -> u64 {
    1
}

/// `cKeyboardPopup_GetTextLength(this)` (0x1de2e8): the length of the entry text.
pub fn keyboard_popup_get_text_length(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, STRLEN, &[sx(at(this, f::TEXT))])
}

/// The six "enable one key" wrappers (0x1de350..0x1de418): `SetKeyEnabled(this, key, flag, 2)`
/// through the native provider.
fn set_one_key_enabled(c: &mut Cpu, this: u64, key: u32, flag: u64) {
    crate::popup_support::keyboard_popup_set_key_enabled(c, this, key, flag, 2);
}

pub fn keyboard_popup_set_key_4b_enabled(c: &mut Cpu, this: u64, flag: u64) {
    set_one_key_enabled(c, this, 0x4b, flag);
}

pub fn keyboard_popup_set_key_1c_enabled(c: &mut Cpu, this: u64, flag: u64) {
    set_one_key_enabled(c, this, 0x1c, flag);
}

pub fn keyboard_popup_set_key_45_enabled(c: &mut Cpu, this: u64, flag: u64) {
    set_one_key_enabled(c, this, 0x45, flag);
}

pub fn keyboard_popup_set_key_4f_enabled(c: &mut Cpu, this: u64, flag: u64) {
    set_one_key_enabled(c, this, 0x4f, flag);
}

pub fn keyboard_popup_set_key_29_enabled(c: &mut Cpu, this: u64, flag: u64) {
    set_one_key_enabled(c, this, 0x29, flag);
}

pub fn keyboard_popup_set_key_42_enabled(c: &mut Cpu, this: u64, flag: u64) {
    set_one_key_enabled(c, this, 0x42, flag);
}

/// `cKeyboardPopup_BuildKeys(this)` (0x1ce2a8): enable every key that exists (`*` keys, key
/// 0x1c, 0x45, 0x4f and 0x29 are off; the delete key 0x4b follows the text and the "need text"
/// flag), then let the function keys decide for themselves.
pub fn keyboard_popup_build_keys(c: &mut Cpu, this: u64) -> Flow {
    for key in 0..KEY_COUNT {
        let enabled = if glyph(c, GLYPHS, key) == NO_KEY {
            0
        } else if matches!(key, 0x1c | 0x45 | 0x4f | 0x29) {
            0
        } else if key == 0x4b {
            let length = call(c, STRLEN, &[sx(at(this, f::TEXT))])?;
            if length != 0 && rd(c, this, f::NEED_TEXT) != 0 {
                1
            } else {
                0
            }
        } else {
            1
        };
        set_one_key_enabled(c, this, key, enabled);
    }
    call(c, SET_FUNCTION_KEYS_ENABLED, &[this, 0])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Key widgets: names, labels, the key refresh and the transition in.

/// Colour records (`D_004C67xx`) the key widgets are tinted with.
const COLOR_DISABLED: u64 = 0x004c_67b8;
const COLOR_ENABLED: u64 = 0x004c_67c8;
const COLOR_HIGHLIGHT: u64 = 0x004c_67e8;
const COLOR_ITEM: u64 = 0x004c_67f8;

/// The two widget-name prefixes (`cursor_` and `keyboard_`), the number format of the quick keys.
const NAME_PREFIX_SHIFTED: u32 = 0x004a_1368;
const NAME_PREFIX: u32 = 0x0045_d550;
const NUMBER_FORMAT: u64 = 0x004a_1cc8;

/// The suffix (a string address) of the widget name of the special keys.
fn key_suffix(key: u32) -> Option<u64> {
    Some(match key {
        27 => 0x004a_12a8,
        42 => 0x004a_1c80,
        56 => 0x004a_1c88,
        70 => 0x004a_1c90,
        76 => 0x004a_1350,
        83 => 0x0045_d560,
        28 => 0x004a_1c98,
        55 => 0x004a_1ca0,
        69 => 0x004a_1ca8,
        79 => 0x004a_1cb0,
        75 => 0x004a_1cb8,
        0 => 0x004a_1cc0,
        _ => return None,
    })
}

/// The bytes of a NUL-terminated guest string (rodata names and formats).
fn guest_string(c: &mut Cpu, address: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut at = address;
    loop {
        let byte = c.lbu(at) as u8;
        if byte == 0 {
            return bytes;
        }
        bytes.push(byte);
        at = at.wrapping_add(1);
    }
}

/// The widget name of a key as `GetKeyWidgetName` composes it: the prefix words it stores at the
/// start of the name buffer, and the part it appends behind the prefix string (`None` for a key
/// without a widget, which keeps only the prefix).
struct KeyName {
    stored: Vec<u8>,
    tail: Option<Vec<u8>>,
}

impl KeyName {
    fn prefix(&self) -> &[u8] {
        let end = self
            .stored
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(self.stored.len());
        &self.stored[..end]
    }

    /// The name string (prefix and tail), what the old body hashed out of its buffer.
    fn text(&self) -> Vec<u8> {
        let mut text = self.prefix().to_vec();
        if let Some(tail) = &self.tail {
            text.extend_from_slice(tail);
        }
        text
    }
}

fn key_name(c: &mut Cpu, key: u64, shifted: bool) -> KeyName {
    let (prefix, length) = if shifted {
        (NAME_PREFIX_SHIFTED, 8)
    } else {
        (NAME_PREFIX, 10)
    };
    let stored: Vec<u8> = (0..length)
        .map(|i| c.lbu(prefix.wrapping_add(i)) as u8)
        .collect();
    let mut name = KeyName { stored, tail: None };
    if key < KEY_COUNT as u64 {
        let key = key as u32;
        if let Some(suffix) = key_suffix(key) {
            name.tail = Some(guest_string(c, suffix as u32));
            return name;
        }
        if (4..=13).contains(&key) {
            let number = sprintf_guest_format(
                c,
                NUMBER_FORMAT as u32,
                &[Arg::Int(sx(key.wrapping_sub(3)))],
            );
            name.tail = Some(number);
            return name;
        }
    }
    // Any other key: its own glyph, unless the key does not exist.
    let glyph_value = c.lb((key as u32).wrapping_add(GLYPHS));
    if glyph_value == NO_KEY {
        return name;
    }
    let shown = c.lbu((key as u32).wrapping_add(GLYPHS)) as u8;
    name.tail = Some(if shown == 0 { Vec::new() } else { vec![shown] });
    name
}

/// `cKeyboardPopup_GetKeyWidgetName(this, key, out, shifted)` (0x1cd0d8): write the name of the
/// widget of `key` into the guest string `out` (the `keyboard_` / `cursor_` prefix and the key's
/// suffix, `Q<n>` for the quick keys, the glyph for the others). Answers 0 for a key that has no
/// widget (a `*` glyph; `out` keeps the prefix), 1 otherwise. The name is a Rust value; only the
/// guest output string is written, prefix first, then the tail and its NUL.
pub fn keyboard_popup_get_key_widget_name(
    c: &mut Cpu,
    _this: u64,
    key: u64,
    out: u64,
    shifted: u64,
) -> u64 {
    let name = key_name(c, key, shifted != 0);
    for (i, byte) in name.stored.iter().enumerate() {
        c.sb(at(out, i as u32), u64::from(*byte));
    }
    let Some(tail) = &name.tail else {
        return 0;
    };
    let base = name.prefix().len() as u32;
    for (i, byte) in tail.iter().enumerate() {
        c.sb(at(out, base + i as u32), u64::from(*byte));
    }
    c.sb(at(out, base + tail.len() as u32), 0);
    1
}

/// Lend `bytes` (and a NUL) to a register-level callee that only reads the string: the typed
/// code fills the scratch and it lives for that one call.
fn with_c_string<R>(
    c: &mut Cpu,
    bytes: &[u8],
    body: impl FnOnce(&mut Cpu, u32) -> Result<R, Unwound>,
) -> Result<R, Unwound> {
    let size = ((bytes.len() as u32 + 1) + 15) & !15;
    lend(c, size, |c, buffer| {
        for (i, byte) in bytes.iter().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), u64::from(*byte));
        }
        c.sb(buffer.wrapping_add(bytes.len() as u32), 0);
        body(c, buffer)
    })
}

/// Tint `widget` (`UIObject` slot 0x58: `SetColor(const float[4])`) with `{first, 0, 0, 0}`; the
/// colour record is a buffer the register-level callee reads.
fn tint_widget(c: &mut Cpu, widget: u64, first: u32) -> Flow {
    lend(c, 0x10, |c, record| -> Flow {
        c.sw(record, first as u64);
        c.sw(record.wrapping_add(4), 0);
        c.sw(record.wrapping_add(8), 0);
        c.sw(record.wrapping_add(12), 0);
        vcall(c, widget, 0x58, &[sx(record)])?;
        Ok(())
    })
}

/// The text label of a widget by hash: `hash = StrHash(name); UIText_SetTextId(text, hash)`
/// (`name` is a guest string).
fn set_label(c: &mut Cpu, text: u64, name: u32) -> Flow {
    let hash = sx(crate::ui_boundaries::str_hash_bytes(&guest_string(c, name)));
    call(c, UI_TEXT_SET_TEXT_ID, &[text, hash])?;
    Ok(())
}

/// `cKeyboardPopup_SetSpecialKeyLabel(this, text, key)` (0x1cd9a0): tint the key's text by its
/// enabled state, then give the special keys their label (and hide the numbered keys in layout 1).
pub fn keyboard_popup_set_special_key_label(c: &mut Cpu, this: u64, text: u64, key: u64) -> Flow {
    if text == 0 {
        return Ok(());
    }
    let (enabled, _) = key_enabled(c, this, key as u32, false);
    vcall(
        c,
        text,
        0x58,
        &[if enabled != 0 {
            COLOR_ENABLED
        } else {
            COLOR_DISABLED
        }],
    )?;
    if key >= KEY_COUNT as u64 {
        return Ok(());
    }
    let key = key as u32;
    match key {
        27 => set_label(c, text, 0x0046_6720)?,
        42 => {
            set_label(c, text, 0x0046_6740)?;
            vcall(c, text, 0x58, &[COLOR_ENABLED])?;
        }
        56 => {
            set_label(c, text, 0x0046_6760)?;
            vcall(c, text, 0x58, &[COLOR_ENABLED])?;
        }
        70 => set_label(c, text, 0x0046_6778)?,
        28 => set_label(c, text, 0x0046_6790)?,
        55 => set_label(c, text, 0x0046_67a8)?,
        75 => set_label(c, text, 0x0046_67c0)?,
        0 => {
            let layout = rd(c, this, f::LAYOUT);
            vcall(c, text, 0x48, &[if layout == 1 { 0 } else { 1 }])?;
            set_label(c, text, 0x0046_67d8)?;
        }
        4..=13 => {
            let layout = rd(c, this, f::LAYOUT);
            vcall(c, text, 0x48, &[if layout == 1 { 0 } else { 1 }])?;
            let number = sprintf_guest_format(
                c,
                NUMBER_FORMAT as u32,
                &[Arg::Int(sx(key.wrapping_sub(3)))],
            );
            with_c_string(c, &number, |c, buffer| {
                call(c, UI_TEXT_SET_STRING, &[text, sx(buffer)])?;
                Ok(())
            })?;
        }
        _ => {}
    }
    Ok(())
}

/// The widget behind the key `key`'s name (`shifted` selects the `cursor_` prefix); 0 when the
/// key has no widget. The name is a Rust value (a key without a widget hashes its prefix).
fn key_widget(c: &mut Cpu, this: u64, key: u64, shifted: bool) -> Result<u64, Unwound> {
    let name = key_name(c, key, shifted);
    let hash = sx(crate::ui_boundaries::str_hash_bytes(&name.text()));
    let screen = rd(c, this, f::SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

/// `cKeyboardPopup_RefreshKeys(this)` (0x1cd708): give every key widget its caption (the glyph for
/// the character keys, a label for the special ones), tint it by its enabled state, show or hide
/// the key frames by layout, and highlight the cursor key.
pub fn keyboard_popup_refresh_keys(c: &mut Cpu, this: u64) -> Flow {
    if rd(c, this, f::SCREEN) == 0 {
        return Ok(());
    }
    for key in 0..KEY_COUNT {
        let name = key_name(c, key as u64, false);
        if name.tail.is_none() {
            continue;
        }
        let hash = sx(crate::ui_boundaries::str_hash_bytes(&name.text()));
        let screen = rd(c, this, f::SCREEN);
        let text = call(c, FIND_OBJECT, &[screen, hash])?;
        let own = glyph(c, GLYPHS, key);
        if own == 0x40 || own == 0x20 {
            keyboard_popup_set_special_key_label(c, this, text, key as u64)?;
        } else {
            let selector = key_selector(c, this, key);
            keyboard_popup_ensure_cursor_on_enabled_key(c, this);
            let shown = if selector != 0 {
                c.lbu(GLYPHS.wrapping_add(key))
            } else {
                c.lbu(GLYPHS_SHIFTED.wrapping_add(key))
            };
            if text != 0 {
                with_c_string(c, &[shown as u8], |c, caption| {
                    call(c, UI_TEXT_SET_STRING, &[text, sx(caption)])?;
                    Ok(())
                })?;
                let (enabled, _) = key_enabled(c, this, key, false);
                let color = if enabled == 0 {
                    COLOR_DISABLED
                } else {
                    COLOR_ENABLED
                };
                vcall(c, text, 0x58, &[color])?;
            }
        }
        let frame = key_widget(c, this, key as u64, true)?;
        if frame != 0 {
            if rd(c, this, f::LAYOUT) == 1 {
                vcall(c, frame, 0x48, &[if key < 0xe { 0 } else { 1 }])?;
            } else {
                vcall(c, frame, 0x58, &[COLOR_ITEM])?;
                vcall(c, frame, 0x48, &[1])?;
            }
        }
    }
    let key = rd(c, this, f::KEY);
    let highlight = key_widget(c, this, key, true)?;
    if highlight != 0 {
        vcall(c, highlight, 0x58, &[COLOR_HIGHLIGHT])?;
    }
    Ok(())
}

/// `cKeyboardPopup_TransitionIn(this, first)` (0x1cd348): on the first transition reset the entry
/// state, pick the key layout panel, place the text and cursor widgets, hide the scroll arrows and
/// hand the pending static text (an id, a wide copy or the string) to the text widget. Always 1.
pub fn keyboard_popup_transition_in(c: &mut Cpu, this: u64, first: u64) -> Result<u64, Unwound> {
    if first != 0 {
        transition_first(c, this)?;
    }
    Ok(1)
}

fn transition_first(c: &mut Cpu, this: u64) -> Flow {
    wr(c, this, f::ENTRY_WIDGET, 1);
    wr(c, this, f::CAPS, 1);
    let app = c.lw(global(c, 0x300));
    if app != 0 {
        let flags = rd(c, app, 0x88) as u32;
        wr(c, this, f::CAPS, ((flags >> 1) & 1) as u64);
    }
    let dirty = rd(c, this, f::DIRTY);
    wr(c, this, f::SHIFT, 0);
    if dirty == 0 {
        c.sb(at(this, f::TEXT), 0);
    }
    wr(c, this, f::START, 0);
    wr(c, this, f::END, 0);
    wr(c, this, f::CURSOR, 0);
    keyboard_popup_refresh_keys(c, this)?;
    // The layout picks one of the three panels and the frame label.
    let layout = rd(c, this, f::LAYOUT);
    let (panel_a, panel_b, panel_c, format) = match layout {
        0 => (0, 0, 1, 0x004a_1cd0u64),
        2 => (0, 1, 0, 0x0046_6700u64),
        _ => (1, 0, 0, 0x004a_1cd8u64),
    };
    let label = sprintf_guest_format(c, format as u32, &[]);
    for (field, visible) in [
        (f::PANEL_48, panel_a),
        (f::PANEL_50, panel_b),
        (f::PANEL_4C, panel_c),
    ] {
        let panel = rd(c, this, field);
        if panel != 0 {
            vcall(c, panel, 0x48, &[visible])?;
        }
    }
    let hash = sx(crate::ui_boundaries::str_hash_bytes(&label));
    let screen = rd(c, this, f::SCREEN);
    let frame = call(c, LOOKUP_VALUE, &[screen, hash])?;
    if frame != 0xffff {
        let screen = rd(c, this, f::SCREEN);
        call(c, START_THREAD, &[screen, frame & 0xffff, 1])?;
    }
    let cursor_widget = find_widget(c, this, NAME_CURSOR)?;
    if cursor_widget != 0 {
        vcall(c, cursor_widget, 0xa0, &[sx(at(this, f::CURSOR_BASE))])?;
        let low = load64(c, at(cursor_widget, 0x44));
        let high = c.lw(at(cursor_widget, 0x4c));
        store64(c, at(this, f::CURSOR_POSITION), low);
        c.sw(at(this, f::CURSOR_POSITION + 8), high);
    }
    let text_widget = find_widget(c, this, NAME_ENTRY_TEXT)?;
    if text_widget != 0 {
        vcall(c, text_widget, 0xa0, &[sx(at(this, f::TEXT_SIZE))])?;
        let low = load64(c, at(text_widget, 0x44));
        let high = c.lw(at(text_widget, 0x4c));
        store64(c, at(this, f::TEXT_POSITION), low);
        c.sw(at(this, f::TEXT_POSITION + 8), high);
        let sum = float_at(c, at(this, 0x3f8)) + float_at(c, at(this, 0x3ec));
        c.sw(at(this, f::CURSOR_LIMIT), sum.0 as u64);
    }
    let origin = find_widget(c, this, NAME_ORIGIN)?;
    if origin != 0 {
        // The 12-byte offset is a local copy (an 8-byte and a 4-byte load).
        let low = load64(c, at(origin, 0x44));
        let high = c.lw(at(origin, 0x4c)) as u32;
        let offset = [low as u32, (low >> 32) as u32, high];
        for (i, delta) in offset.into_iter().enumerate() {
            let field = at(this, f::TEXT_POSITION + 4 * i as u32);
            let sum = float_at(c, field) + FpuF32(delta);
            c.sw(field, sum.0 as u64);
        }
    }
    let mut last_arrow = 0;
    for name in [NAME_ARROW_LEFT, NAME_ARROW_RIGHT] {
        let arrow = find_widget(c, this, name)?;
        last_arrow = arrow;
        if arrow != 0 {
            vcall(c, arrow, 0x48, &[0])?;
        }
    }
    if rd(c, this, f::DIRTY) != 0 {
        // `SetText` is called with the registers the old body had live: a2 still holds the last
        // `FindObject` answer (the right arrow widget, whole register). The native `SetText`
        // keeps a2/a3 live across its first calls (the real `strcpy` and `strlen` after it), so
        // the lane is part of the call journal.
        c.g[A2][0] = last_arrow;
        crate::popup_support::keyboard_popup_set_text(c, this, sx(at(this, f::TEXT)))?;
    }
    let id = rd(c, this, f::TEXT_ID);
    if id != 0 {
        keyboard_popup_set_static_text_id(c, this, id)?;
        wr(c, this, f::TEXT_ID, 0);
    } else {
        let buffer = rd(c, this, f::BUFFER);
        if buffer != 0 {
            keyboard_popup_set_static_wide_text(c, this, buffer)?;
            let buffer = rd(c, this, f::BUFFER);
            if buffer == 0 {
                wr(c, this, f::BUFFER, 0);
            } else {
                call(c, MEM_FREE, &[buffer])?;
                wr(c, this, f::BUFFER, 0);
            }
        } else {
            let string = rd(c, this, f::STRING);
            let header = c.lw((string as u32).wrapping_sub(8));
            if header == 0 {
                call(c, SET_STATIC_TEXT, &[this, 0x004a_1408])?;
            } else {
                call(c, SET_STATIC_TEXT, &[this, string])?;
                call(c, BX_STRING_RELEASE, &[sx(at(this, f::STRING))])?;
            }
        }
    }
    keyboard_popup_update_cursor(c, this)
}

/// The widget (`D_00466710`) whose position offsets the text and cursor widgets.
const NAME_ORIGIN: u64 = 0x0046_6710;

/// The guest C string at `address`, up to its NUL.
fn c_string(c: &mut Cpu, address: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut at = address as u32;
    loop {
        let byte = c.lbu(at) as u8;
        if byte == 0 || bytes.len() >= 0x400 {
            return bytes;
        }
        bytes.push(byte);
        at = at.wrapping_add(1);
    }
}

/// The format `UStr_ToEscapedAscii` gives units that do not fit a byte (`\x%04x`).
const ESCAPE_FORMAT: u32 = 0x0049_5d18;

/// `UStr_ToEscapedAscii` (0x3dcb20) as an owned value: the UTF-16 string at `source` as bytes;
/// units of `0x100` and above, and a backslash before an `x`, are written as an escape.
fn escaped_ascii(c: &mut Cpu, source: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut at = source as u32;
    loop {
        let unit = c.lhu(at);
        if unit == 0 || bytes.len() >= 0x400 {
            return bytes;
        }
        let next = c.lhu(at.wrapping_add(2));
        if unit >= 0x100 || (unit == 0x5c && next == 0x78) {
            bytes.extend(sprintf_guest_format(c, ESCAPE_FORMAT, &[Arg::Int(unit)]));
        } else {
            bytes.push(unit as u8);
        }
        at = at.wrapping_add(2);
    }
}

/// `cKeyboardPopup_AppendQuickMessage(this, key)` (0x1ce5e0): append the quick message `key`
/// (the option interface's message, else the localized default) to the text, cut to the room
/// left, and put the cursor behind it. The message is an owned byte string, lent (cut to the
/// room) to the one `strcat` that appends it.
pub fn keyboard_popup_append_quick_message(c: &mut Cpu, this: u64, key: u64) -> Flow {
    let text = sx(at(this, f::TEXT));
    let length = call(c, STRLEN, &[text])?;
    let max = rd(c, this, f::MAX_LENGTH);
    let room = sx((max as u32).wrapping_sub(length as u32));
    let engine = call(c, GET_BE, &[])?;
    let options = call(c, GET_INTERFACE, &[engine, 4])?;
    let message = call(c, GET_QUICK_MESSAGE, &[options, key])?;
    let mut bytes = if message != 0 {
        c_string(c, message)
    } else {
        let application = c.lw(global(c, APP_GP));
        let localizer = rd(c, application, 0x8c);
        let table = rd(c, localizer, 4) as u32;
        let delta = c.lh(table.wrapping_add(0x20));
        let receiver = sx((localizer as u32).wrapping_add(delta as u32));
        let hash = call(c, GET_QUICK_MESSAGE_KEY, &[options, key])?;
        let method = c.lw(table.wrapping_add(0x24)) as u32;
        let string = call(c, method, &[receiver, hash])?;
        if string == 0 {
            Vec::new()
        } else {
            escaped_ascii(c, string)
        }
    };
    // The old frame cut the buffer at `room` (the message is not longer than the room, or the
    // buffer overflowed: not reproduced).
    let room = if (room as i64) < 0 { 0 } else { room as usize };
    bytes.truncate(room);
    bytes.push(0);
    lend(c, (bytes.len() as u32).max(0x40), |c, base| {
        for (i, byte) in bytes.iter().enumerate() {
            c.sb(base.wrapping_add(i as u32), u64::from(*byte));
        }
        call(c, STRCAT, &[text, sx(base)])
    })?;
    let length = call(c, STRLEN, &[text])?;
    let cursor = sx((length as u32).wrapping_sub(1));
    wr(c, this, f::CURSOR, cursor);
    let limit = sx((rd(c, this, f::MAX_LENGTH) as u32).wrapping_sub(1));
    if (cursor as i64) < (limit as i64) {
        wr(c, this, f::CURSOR, length);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Key presses and the input handler.

/// Press the key under the cursor: `flag != 0` only refreshes (the old callers use it to redraw).
/// `cKeyboardPopup_PressKey(this, flag)` (0x1cc1e0).
pub fn keyboard_popup_press_key(c: &mut Cpu, this: u64, flag: u64) -> Flow {
    let mut redo = false;
    if rd(c, this, f::PENDING) != 0 {
        let key = rd(c, this, f::KEY);
        if key != 0x37 && key != 0x46 {
            // A pending accept: press the accept key first, then put the key back.
            wr(c, this, f::PENDING, 0);
            wr(c, this, f::KEY, 0x46);
            keyboard_popup_press_key(c, this, 0)?;
            redo = true;
            wr(c, this, f::KEY, key);
        }
    }
    let text = sx(at(this, f::TEXT));
    let mut moved = 0u64;
    if flag == 0 {
        let key = rd(c, this, f::KEY);
        if key_enabled(c, this, key as u32, false).0 != 0 {
            let key = rd(c, this, f::KEY);
            if key < KEY_COUNT as u64 {
                moved = press_special_key(c, this, key as u32, text)?;
            } else {
                keyboard_popup_type_current_key(c, this)?;
            }
        }
    }
    let key = rd(c, this, f::KEY);
    if key != 0x38 {
        let shift = rd(c, this, f::SHIFT);
        if shift != 0 {
            wr(c, this, f::SHIFT, shift ^ 1);
            keyboard_popup_refresh_keys(c, this)?;
        }
    }
    keyboard_popup_refresh_entry_text(c, this, moved)?;
    if rd(c, this, f::NEED_TEXT) != 0 {
        let length = call(c, STRLEN, &[text])?;
        set_one_key_enabled(c, this, 0x4b, (length != 0) as u64);
    }
    let length = call(c, STRLEN, &[text])?;
    let minimum = rd(c, this, f::MIN_LENGTH);
    let enabled = if (length as i64) < (minimum as i64) {
        0
    } else {
        1
    };
    set_one_key_enabled(c, this, 0x37, enabled);
    keyboard_popup_refresh_keys(c, this)?;
    if redo {
        let widget = key_widget(c, this, 0x46, true)?;
        if widget != 0 {
            let first = float_at(c, global(c, -0x58fc));
            tint_widget(c, widget, first.0)?;
        }
    }
    Ok(())
}

/// The action of one existing key. Answers 1 when the scroll window moved (`moved`).
fn press_special_key(c: &mut Cpu, this: u64, key: u32, text: u64) -> Result<u64, Unwound> {
    let mut moved = 0;
    match key {
        27 => {
            // Backspace / delete.
            let length = call(c, STRLEN, &[text])?;
            let cursor = rd(c, this, f::CURSOR);
            if cursor == length {
                let start = rd(c, this, f::START);
                if start != cursor {
                    if (cursor as i64) > 0 {
                        wr(c, this, f::CURSOR, sx((cursor as u32).wrapping_sub(1)));
                    }
                    let cursor = rd(c, this, f::CURSOR);
                    c.sb((text as u32).wrapping_add(cursor as u32), 0);
                    let cursor = rd(c, this, f::CURSOR);
                    wr(c, this, f::END, cursor);
                } else {
                    wr(c, this, f::START, 0);
                }
            } else if cursor != 0 {
                if (cursor as i64) > 0 {
                    wr(c, this, f::CURSOR, sx((cursor as u32).wrapping_sub(1)));
                }
                let cursor = rd(c, this, f::CURSOR);
                let destination = sx(at(this, (cursor as u32).wrapping_add(f::TEXT)));
                let source = sx(at(this, (cursor as u32).wrapping_add(f::TEXT + 1)));
                call(c, STRCPY, &[destination, source])?;
                let cursor = rd(c, this, f::CURSOR);
                let start = rd(c, this, f::START);
                if start == sx((cursor as u32).wrapping_add(1)) {
                    wr(c, this, f::START, cursor);
                    moved = 1;
                }
                let length = call(c, STRLEN, &[text])?;
                let end = rd(c, this, f::END);
                if length < end {
                    let length = call(c, STRLEN, &[text])?;
                    wr(c, this, f::END, length);
                }
            }
        }
        42 => {
            let caps = rd(c, this, f::CAPS);
            wr(c, this, f::CAPS, caps ^ 1);
            keyboard_popup_refresh_keys(c, this)?;
        }
        56 => {
            let shift = rd(c, this, f::SHIFT);
            wr(c, this, f::SHIFT, shift ^ 1);
            keyboard_popup_refresh_keys(c, this)?;
        }
        70 => {
            // Clear.
            call(c, MEMSET, &[text, 0, 0x40])?;
            c.sb(at(this, f::TEXT), 0);
            wr(c, this, f::CURSOR, 0);
            wr(c, this, f::END, 0);
            wr(c, this, f::START, 0);
        }
        76 => {
            // Cursor left.
            let start = rd(c, this, f::START);
            let cursor = rd(c, this, f::CURSOR);
            if cursor == start {
                if cursor != 0 {
                    wr(c, this, f::START, sx((cursor as u32).wrapping_sub(1)));
                }
                moved = 1;
            }
            let cursor = rd(c, this, f::CURSOR);
            if (cursor as i64) > 0 {
                wr(c, this, f::CURSOR, sx((cursor as u32).wrapping_sub(1)));
            }
        }
        83 => {
            // Cursor right.
            let length = call(c, STRLEN, &[text])?;
            let cursor = rd(c, this, f::CURSOR);
            if cursor != length {
                let max = rd(c, this, f::MAX_LENGTH);
                let limit = sx((max as u32).wrapping_sub(1));
                if (cursor as i64) < (limit as i64) {
                    wr(c, this, f::CURSOR, sx((cursor as u32).wrapping_add(1)));
                }
                let end = rd(c, this, f::END);
                let cursor = rd(c, this, f::CURSOR);
                if end == cursor {
                    wr(c, this, f::END, sx((end as u32).wrapping_add(1)));
                }
            }
        }
        55 => {
            // Accept.
            if rd(c, this, f::CLOSE_ON_ACCEPT) != 0 {
                let engine = rd(c, this, f::ENGINE);
                call(c, CLOSE_TOP_STATES, &[sx(at(engine, 0x18)), 1])?;
            }
            wr(c, this, f::ACCEPTED, 1);
            let parent = rd(c, this, f::PARENT);
            vcall(c, parent, 0x98, &[0, 0xd, parent])?;
        }
        75 => {
            if key_enabled(c, this, 0x4b, false).0 != 0 {
                keyboard_popup_type_current_key(c, this)?;
            }
        }
        0 => {
            // Cancel.
            let engine = rd(c, this, f::ENGINE);
            call(c, CLOSE_TOP_STATES, &[sx(at(engine, 0x18)), 1])?;
            let parent = rd(c, this, f::PARENT);
            vcall(c, parent, 0x98, &[0, 0xe, parent])?;
        }
        4..=13 => {
            let key = rd(c, this, f::KEY);
            keyboard_popup_append_quick_message(c, this, sx((key as u32).wrapping_sub(4)))?;
        }
        28 | 69 | 79 => {}
        _ => keyboard_popup_type_current_key(c, this)?,
    }
    Ok(moved)
}

/// Build and push the "keyboard help" popup (the `cFEStateNetHelpPopup` with six button hints).
fn open_help_popup(c: &mut Cpu, this: u64) -> Flow {
    let memory = call(c, EA_MEM_ALLOC_NAMED, &[0x140, 0x0046_1a70, 0x100, 0])?;
    let engine = rd(c, this, f::ENGINE);
    let popup = call(c, HELP_POPUP_CTOR, &[memory, engine, this])?;
    call(c, HELP_POPUP_SET_NUM_BUTTONS, &[popup, 6])?;
    let title = call(c, STR_HASH, &[0x0046_6940])?;
    c.sw(at(popup, 0x54), title);
    let body = call(c, STR_HASH, &[0x0046_6950])?;
    call(c, HELP_POPUP_SET_BODY_TEXT, &[popup, 0, body])?;
    for (index, name, value) in [
        (0u64, 0x0046_6968u64, 4u64),
        (1, 0x0046_6968, 3),
        (2, 0x0046_6988, 5),
        (3, 0x0046_69a0, 6),
        (4, 0x0046_69b8, 0),
        (5, 0x0046_69d8, 1),
    ] {
        let hash = call(c, STR_HASH, &[name])?;
        call(c, HELP_POPUP_SET_BUTTON_HELP, &[popup, index, hash, value])?;
    }
    let engine = rd(c, this, f::ENGINE);
    call(c, PUSH_POPUP, &[sx(at(engine, 0x18)), popup])?;
    Ok(())
}

/// Jump to `key` when it is enabled; `false` (the caller's `fail`) otherwise.
fn jump_to_key(c: &mut Cpu, this: u64, key: u32) -> bool {
    if key_enabled(c, this, key, false).0 == 0 {
        false
    } else {
        wr(c, this, f::KEY, key as u64);
        true
    }
}

/// `cKeyboardPopup_HandleInput(this, input)` (0x1cdb98): the pad/keyboard input of the popup.
/// Navigation and button events act on the key grid, typed keys press a key, and every handled
/// event plays a sound through the engine's sound object. Always answers 1.
pub fn keyboard_popup_handle_input(c: &mut Cpu, this: u64, input: u64) -> Result<u64, Unwound> {
    if vcall(c, input, 0x40, &[])? != 0 {
        return Ok(1);
    }
    handle_input_events(c, this, input)?;
    Ok(1)
}

fn handle_input_events(c: &mut Cpu, this: u64, input: u64) -> Flow {
    let key = rd(c, this, f::KEY);
    let mut changed = false;
    let mut sound = 1u64;
    let widget = key_widget(c, this, key, true)?;
    if widget != 0 {
        let first = float_at(c, global(c, -0x58f8));
        tint_widget(c, widget, first.0)?;
    }
    if vcall(c, input, 0x98, &[])? != 0 {
        changed = true;
        keyboard_move_left(c, this, 1);
    } else if vcall(c, input, 0xa0, &[])? != 0 {
        changed = true;
        keyboard_move_right(c, this, 1);
    } else if vcall(c, input, 0x88, &[])? != 0 {
        changed = true;
        keyboard_popup_move_up(c, this, 1);
    } else if vcall(c, input, 0x90, &[])? != 0 {
        changed = true;
        keyboard_popup_move_down(c, this, 1);
    } else if vcall(c, input, 0x28, &[])? != 0 {
        changed = true;
        keyboard_popup_press_key(c, this, 0)?;
    } else if vcall(c, input, 0x38, &[])? != 0 {
        let on = c.lw(global(c, ON_GP));
        if on ^ 1 == 0 {
            let application = c.lw(global(c, APP_GP));
            sound = 5;
            if rd(c, application, 0x84) == 0 {
                changed = true;
                open_help_popup(c, this)?;
            }
        }
    } else if vcall(c, input, 0x30, &[])? != 0 {
        changed = true;
        sound = 6;
        let engine = rd(c, this, f::ENGINE);
        call(c, CLOSE_TOP_STATES, &[sx(at(engine, 0x18)), 1])?;
        let parent = rd(c, this, f::PARENT);
        vcall(c, parent, 0x98, &[0, 0xe, parent])?;
    } else if vcall(c, input, 0xc8, &[])? != 0 {
        changed = true;
        let caps = rd(c, this, f::CAPS);
        wr(c, this, f::CAPS, caps ^ 1);
        keyboard_popup_refresh_keys(c, this)?;
    } else if vcall(c, input, 0xd8, &[])? != 0 {
        changed = true;
        let shift = rd(c, this, f::SHIFT);
        wr(c, this, f::SHIFT, shift ^ 1);
        keyboard_popup_refresh_keys(c, this)?;
    } else if vcall(c, input, 0x148, &[])? != 0 {
        // A typed key: a mapped control key, or a character.
        let mut fail = false;
        let mut typed = 0u64;
        let code = vcall(c, input, 0x150, &[])? as u32;
        if code.wrapping_sub(8) < 0x72 {
            match code {
                8 => fail = !jump_to_key(c, this, 0x1b),
                13 => wr(c, this, f::KEY, 0x37),
                16 => fail = !jump_to_key(c, this, 0x38),
                20 => fail = !jump_to_key(c, this, 0x2a),
                27 => fail = !jump_to_key(c, this, 0),
                37 => fail = !jump_to_key(c, this, 0x4c),
                39 => fail = !jump_to_key(c, this, 0x53),
                38 => fail = !jump_to_key(c, this, 0x45),
                40 => fail = !jump_to_key(c, this, 0x4f),
                9 => fail = !jump_to_key(c, this, 0x1c),
                112..=121 => {
                    let again = vcall(c, input, 0x150, &[])? as u32;
                    fail = !jump_to_key(c, this, again.wrapping_sub(0x6c));
                }
                _ => typed = type_character(c, this, input, &mut fail)?,
            }
        } else {
            typed = type_character(c, this, input, &mut fail)?;
        }
        if !fail {
            changed = true;
            keyboard_popup_press_key(c, this, typed)?;
        }
    }
    let key = rd(c, this, f::KEY);
    let widget = key_widget(c, this, key, true)?;
    if widget != 0 {
        tint_widget(c, widget, 0x3f80_0000)?;
    }
    let engine = rd(c, this, f::ENGINE);
    let mut sounds = rd(c, engine, 0x14);
    let fallback = sx(global(c, 0x2968));
    if sounds == 0 {
        sounds = fallback;
    }
    if changed && sounds != 0 {
        // The sound object's vtable pointer sits at +0 (not +8): `{delta, fn}` at +0x10.
        let table = rd(c, sounds, 0) as u32;
        let delta = c.lh(table.wrapping_add(0x10));
        let target = c.lw(table.wrapping_add(0x14)) as u32;
        call(
            c,
            target,
            &[sx((sounds as u32).wrapping_add(delta as u32)), sound],
        )?;
    }
    Ok(())
}

/// The default arm of the typed-key dispatch: a character of the input event. Control characters
/// press the current key; others must map onto an enabled key and are inserted (`` ` `` as `~`).
/// Returns the `typed` flag (always 1 here); `fail` is set when the character cannot be typed.
fn type_character(c: &mut Cpu, this: u64, input: u64, fail: &mut bool) -> Result<u64, Unwound> {
    let character = vcall(c, input, 0x158, &[])?;
    if (character as i64) < 32 {
        return Ok(1);
    }
    let again = vcall(c, input, 0x158, &[])?;
    let byte = sx((again as u32) << 24);
    let byte = sx((byte as i32 >> 24) as u32);
    let found = keyboard_popup_handle_key_char(c, this, byte);
    *fail = found ^ 1 != 0;
    if *fail {
        return Ok(1);
    }
    let key = rd(c, this, f::KEY);
    if key_enabled(c, this, key as u32, false).0 == 0 {
        *fail = true;
        return Ok(1);
    }
    if byte == 0x60 {
        keyboard_popup_insert_char(c, this, 0x7e)?;
    } else {
        keyboard_popup_insert_char(c, this, byte)?;
    }
    Ok(1)
}

// ---------------------------------------------------------------------------------------------
// Adapters (read the registers, run the typed function, write `v0` and return).

pub fn keyboard_popup_dtor_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_dtor_a_entry)
}

fn keyboard_popup_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    keyboard_popup_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_init_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_init_a_entry)
}

fn keyboard_popup_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    keyboard_popup_init(c, this)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_update_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_update_a_entry)
}

fn keyboard_popup_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    keyboard_popup_update(c, this)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_on_widget_action_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_on_widget_action_a_entry)
}

fn keyboard_popup_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    keyboard_popup_on_widget_action(c, this, widget, action)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_on_widget_created_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_on_widget_created_a_entry)
}

fn keyboard_popup_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    keyboard_popup_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_v24_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_v24_a_entry)
}

fn keyboard_popup_v24_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(keyboard_popup_v24(c, this, a1, a2)?))
}

pub fn keyboard_move_left_a(c: &mut Cpu) {
    adapt(c, keyboard_move_left_a_entry)
}

fn keyboard_move_left_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let step = a.d(1);
    keyboard_move_left(c, this, step);
    Ok(Out::VOID)
}

pub fn keyboard_move_right_a(c: &mut Cpu) {
    adapt(c, keyboard_move_right_a_entry)
}

fn keyboard_move_right_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let step = a.d(1);
    keyboard_move_right(c, this, step);
    Ok(Out::VOID)
}

pub fn keyboard_popup_move_up_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_move_up_a_entry)
}

fn keyboard_popup_move_up_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let step = a.d(1);
    keyboard_popup_move_up(c, this, step);
    Ok(Out::VOID)
}

pub fn keyboard_popup_move_down_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_move_down_a_entry)
}

fn keyboard_popup_move_down_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let step = a.d(1);
    keyboard_popup_move_down(c, this, step);
    Ok(Out::VOID)
}

pub fn keyboard_popup_move_up_from_top_row_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_move_up_from_top_row_a_entry)
}

fn keyboard_popup_move_up_from_top_row_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selector = a.d(1);
    Ok(Out::raw(
        keyboard_popup_move_up_from_top_row(c, this, selector) as u64,
    ))
}

pub fn keyboard_popup_move_down_from_top_row_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_move_down_from_top_row_a_entry)
}

fn keyboard_popup_move_down_from_top_row_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selector = a.d(1);
    Ok(Out::raw(
        keyboard_popup_move_down_from_top_row(c, this, selector) as u64,
    ))
}

pub fn keyboard_popup_move_down_from_bottom_row_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_move_down_from_bottom_row_a_entry)
}

fn keyboard_popup_move_down_from_bottom_row_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selector = a.d(1);
    Ok(Out::raw(
        keyboard_popup_move_down_from_bottom_row(c, this, selector) as u64,
    ))
}

pub fn keyboard_popup_move_up_from_digit_row_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_move_up_from_digit_row_a_entry)
}

fn keyboard_popup_move_up_from_digit_row_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selector = a.d(1);
    Ok(Out::raw(
        keyboard_popup_move_up_from_digit_row(c, this, selector) as u64,
    ))
}

pub fn keyboard_popup_move_up_from_bottom_row_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_move_up_from_bottom_row_a_entry)
}

fn keyboard_popup_move_up_from_bottom_row_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selector = a.d(1);
    Ok(Out::raw(
        keyboard_popup_move_up_from_bottom_row(c, this, selector) as u64,
    ))
}

pub fn keyboard_popup_move_down_from_row4_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_move_down_from_row4_a_entry)
}

fn keyboard_popup_move_down_from_row4_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selector = a.d(1);
    Ok(Out::raw(
        keyboard_popup_move_down_from_row4(c, this, selector) as u64,
    ))
}

pub fn keyboard_popup_find_enabled_in_column_from_top_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_find_enabled_in_column_from_top_a_entry)
}

fn keyboard_popup_find_enabled_in_column_from_top_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    keyboard_popup_find_enabled_in_column_from_top(c, this);
    Ok(Out::VOID)
}

pub fn keyboard_popup_find_enabled_in_column_from_bottom_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_find_enabled_in_column_from_bottom_a_entry)
}

fn keyboard_popup_find_enabled_in_column_from_bottom_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let start = a.d(1);
    keyboard_popup_find_enabled_in_column_from_bottom(c, this, start);
    Ok(Out::VOID)
}

pub fn keyboard_popup_step_up_to_enabled_key_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_step_up_to_enabled_key_a_entry)
}

fn keyboard_popup_step_up_to_enabled_key_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    keyboard_popup_step_up_to_enabled_key(c, this);
    Ok(Out::VOID)
}

pub fn keyboard_popup_step_down_to_enabled_key_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_step_down_to_enabled_key_a_entry)
}

fn keyboard_popup_step_down_to_enabled_key_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    keyboard_popup_step_down_to_enabled_key(c, this);
    Ok(Out::VOID)
}

pub fn keyboard_popup_press_key_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_press_key_a_entry)
}

fn keyboard_popup_press_key_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    keyboard_popup_press_key(c, this, flag)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_insert_char_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_insert_char_a_entry)
}

fn keyboard_popup_insert_char_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let value = a.d(1);
    keyboard_popup_insert_char(c, this, value)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_handle_key_char_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_handle_key_char_a_entry)
}

fn keyboard_popup_handle_key_char_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ch = a.d(1);
    Ok(Out::raw(keyboard_popup_handle_key_char(c, this, ch)))
}

pub fn keyboard_popup_type_current_key_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_type_current_key_a_entry)
}

fn keyboard_popup_type_current_key_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    keyboard_popup_type_current_key(c, this)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_refresh_entry_text_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_refresh_entry_text_a_entry)
}

fn keyboard_popup_refresh_entry_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let direction = a.d(1);
    keyboard_popup_refresh_entry_text(c, this, direction)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_update_scroll_window_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_update_scroll_window_a_entry)
}

fn keyboard_popup_update_scroll_window_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let direction = a.d(1);
    keyboard_popup_update_scroll_window(c, this, direction)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_update_cursor_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_update_cursor_a_entry)
}

fn keyboard_popup_update_cursor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    keyboard_popup_update_cursor(c, this)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_mask_text_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_mask_text_a_entry)
}

fn keyboard_popup_mask_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    keyboard_popup_mask_text(c, this, text)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_set_static_wide_text_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_set_static_wide_text_a_entry)
}

fn keyboard_popup_set_static_wide_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    keyboard_popup_set_static_wide_text(c, this, text)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_set_static_text_id_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_set_static_text_id_a_entry)
}

fn keyboard_popup_set_static_text_id_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    keyboard_popup_set_static_text_id(c, this, id)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_set_min_length_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_set_min_length_a_entry)
}

fn keyboard_popup_set_min_length_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let minimum = a.d(1);
    keyboard_popup_set_min_length(c, this, minimum);
    Ok(Out::VOID)
}

pub fn keyboard_popup_get_key_widget_name_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_get_key_widget_name_a_entry)
}

fn keyboard_popup_get_key_widget_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let key = a.d(1);
    let out = a.d(2);
    let shifted = a.d(3);
    Ok(Out::raw(keyboard_popup_get_key_widget_name(
        c, this, key, out, shifted,
    )))
}

pub fn keyboard_popup_on_activate_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_on_activate_a_entry)
}

fn keyboard_popup_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let previous = a.d(1);
    keyboard_popup_on_activate(c, this, previous)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_transition_in_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_transition_in_a_entry)
}

fn keyboard_popup_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let first = a.d(1);
    Ok(Out::raw(keyboard_popup_transition_in(c, this, first)?))
}

pub fn keyboard_popup_refresh_keys_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_refresh_keys_a_entry)
}

fn keyboard_popup_refresh_keys_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    keyboard_popup_refresh_keys(c, this)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_set_special_key_label_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_set_special_key_label_a_entry)
}

fn keyboard_popup_set_special_key_label_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    let key = a.d(2);
    keyboard_popup_set_special_key_label(c, this, text, key)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_handle_input_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_handle_input_a_entry)
}

fn keyboard_popup_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(keyboard_popup_handle_input(c, this, input)?))
}

pub fn keyboard_popup_build_keys_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_build_keys_a_entry)
}

fn keyboard_popup_build_keys_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    keyboard_popup_build_keys(c, this)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_apply_font_scale_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_apply_font_scale_a_entry)
}

fn keyboard_popup_apply_font_scale_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let object = a.d(1);
    keyboard_popup_apply_font_scale(c, object)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_ensure_cursor_on_enabled_key_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_ensure_cursor_on_enabled_key_a_entry)
}

fn keyboard_popup_ensure_cursor_on_enabled_key_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    keyboard_popup_ensure_cursor_on_enabled_key(c, this);
    Ok(Out::VOID)
}

pub fn keyboard_popup_is_key_enabled_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_is_key_enabled_a_entry)
}

fn keyboard_popup_is_key_enabled_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let key = a.d(1);
    let out = a.d(2);
    Ok(Out::raw(keyboard_popup_is_key_enabled(c, this, key, out)))
}

pub fn keyboard_popup_append_quick_message_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_append_quick_message_a_entry)
}

fn keyboard_popup_append_quick_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let key = a.d(1);
    keyboard_popup_append_quick_message(c, this, key)?;
    Ok(Out::VOID)
}

pub fn keyboard_popup_ctor_2_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_ctor_2_a_entry)
}

fn keyboard_popup_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(keyboard_popup_ctor_2(c, this)?))
}

pub fn keyboard_popup_transition_out_a(c: &mut Cpu) {
    c.g[V0][0] = keyboard_popup_transition_out();
    abi::ret(c);
}

pub fn keyboard_popup_get_text_length_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_get_text_length_a_entry)
}

fn keyboard_popup_get_text_length_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(keyboard_popup_get_text_length(c, this)?))
}

pub fn keyboard_popup_set_key_4b_enabled_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_set_key_4b_enabled_a_entry)
}

fn keyboard_popup_set_key_4b_enabled_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    keyboard_popup_set_key_4b_enabled(c, this, flag);
    Ok(Out::VOID)
}

pub fn keyboard_popup_set_key_1c_enabled_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_set_key_1c_enabled_a_entry)
}

fn keyboard_popup_set_key_1c_enabled_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    keyboard_popup_set_key_1c_enabled(c, this, flag);
    Ok(Out::VOID)
}

pub fn keyboard_popup_set_key_45_enabled_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_set_key_45_enabled_a_entry)
}

fn keyboard_popup_set_key_45_enabled_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    keyboard_popup_set_key_45_enabled(c, this, flag);
    Ok(Out::VOID)
}

pub fn keyboard_popup_set_key_4f_enabled_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_set_key_4f_enabled_a_entry)
}

fn keyboard_popup_set_key_4f_enabled_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    keyboard_popup_set_key_4f_enabled(c, this, flag);
    Ok(Out::VOID)
}

pub fn keyboard_popup_set_key_29_enabled_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_set_key_29_enabled_a_entry)
}

fn keyboard_popup_set_key_29_enabled_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    keyboard_popup_set_key_29_enabled(c, this, flag);
    Ok(Out::VOID)
}

pub fn keyboard_popup_set_key_42_enabled_a(c: &mut Cpu) {
    adapt(c, keyboard_popup_set_key_42_enabled_a_entry)
}

fn keyboard_popup_set_key_42_enabled_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    keyboard_popup_set_key_42_enabled(c, this, flag);
    Ok(Out::VOID)
}

/// The replacements of this unit (the measuring is the owned `Font_MeasureText` core; the only
/// buffers lent to a callee are typed-filled: the cursor position record behind the cursor
/// widget's virtual slot `0xa8`, and the message `AppendQuickMessage` hands to `strcat`).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001c_b138, keyboard_popup_dtor_a, "cKeyboardPopup_dtor"),
    (0x001c_b1a0, keyboard_popup_init_a, "cKeyboardPopup_Init"),
    (
        0x001c_b208,
        keyboard_popup_update_a,
        "cKeyboardPopup_Update",
    ),
    (
        0x001c_b290,
        keyboard_popup_on_widget_action_a,
        "cKeyboardPopup_OnWidgetAction",
    ),
    (
        0x001c_b2c8,
        keyboard_popup_on_widget_created_a,
        "cKeyboardPopup_OnWidgetCreated",
    ),
    (0x001c_b3d0, keyboard_popup_v24_a, "cKeyboardPopup_v24"),
    (0x001c_b500, keyboard_move_left_a, "cKeyboardPopup_MoveLeft"),
    (
        0x001c_b650,
        keyboard_move_right_a,
        "cKeyboardPopup_MoveRight",
    ),
    (
        0x001c_b7f0,
        keyboard_popup_move_up_a,
        "cKeyboardPopup_MoveUp",
    ),
    (
        0x001c_b9b0,
        keyboard_popup_move_down_a,
        "cKeyboardPopup_MoveDown",
    ),
    (
        0x001c_bb70,
        keyboard_popup_move_up_from_top_row_a,
        "cKeyboardPopup_MoveUpFromTopRow",
    ),
    (
        0x001c_bc48,
        keyboard_popup_move_down_from_top_row_a,
        "cKeyboardPopup_MoveDownFromTopRow",
    ),
    (
        0x001c_bce8,
        keyboard_popup_move_down_from_bottom_row_a,
        "cKeyboardPopup_MoveDownFromBottomRow",
    ),
    (
        0x001c_bdb0,
        keyboard_popup_move_up_from_digit_row_a,
        "cKeyboardPopup_MoveUpFromDigitRow",
    ),
    (
        0x001c_bf20,
        keyboard_popup_move_up_from_bottom_row_a,
        "cKeyboardPopup_MoveUpFromBottomRow",
    ),
    (
        0x001c_bfc0,
        keyboard_popup_move_down_from_row4_a,
        "cKeyboardPopup_MoveDownFromRow4",
    ),
    (
        0x001c_c090,
        keyboard_popup_find_enabled_in_column_from_top_a,
        "cKeyboardPopup_FindEnabledInColumnFromTop",
    ),
    (
        0x001c_c0e0,
        keyboard_popup_find_enabled_in_column_from_bottom_a,
        "cKeyboardPopup_FindEnabledInColumnFromBottom",
    ),
    (
        0x001c_c140,
        keyboard_popup_step_up_to_enabled_key_a,
        "cKeyboardPopup_StepUpToEnabledKey",
    ),
    (
        0x001c_c190,
        keyboard_popup_step_down_to_enabled_key_a,
        "cKeyboardPopup_StepDownToEnabledKey",
    ),
    (
        0x001c_c620,
        keyboard_popup_insert_char_a,
        "cKeyboardPopup_InsertChar",
    ),
    (
        0x001c_c6e8,
        keyboard_popup_handle_key_char_a,
        "cKeyboardPopup_HandleKeyChar",
    ),
    (
        0x001c_ce98,
        keyboard_popup_mask_text_a,
        "cKeyboardPopup_MaskText",
    ),
    (
        0x001c_cf70,
        keyboard_popup_set_static_wide_text_a,
        "cKeyboardPopup_SetStaticWideText",
    ),
    (
        0x001c_d020,
        keyboard_popup_set_static_text_id_a,
        "cKeyboardPopup_SetStaticTextId",
    ),
    (
        0x001c_d0b0,
        keyboard_popup_set_min_length_a,
        "cKeyboardPopup_SetMinLength",
    ),
    (
        0x001c_e2a8,
        keyboard_popup_build_keys_a,
        "cKeyboardPopup_BuildKeys",
    ),
    (
        0x001c_e4c8,
        keyboard_popup_apply_font_scale_a,
        "cKeyboardPopup_ApplyFontScale",
    ),
    (
        0x001c_e520,
        keyboard_popup_ensure_cursor_on_enabled_key_a,
        "cKeyboardPopup_EnsureCursorOnEnabledKey",
    ),
    (
        0x001c_e560,
        keyboard_popup_is_key_enabled_a,
        "cKeyboardPopup_IsKeyEnabled",
    ),
    (
        0x001d_e288,
        keyboard_popup_ctor_2_a,
        "cKeyboardPopup_ctor_2",
    ),
    (
        0x001d_e2d8,
        keyboard_popup_transition_out_a,
        "cKeyboardPopup_TransitionOut",
    ),
    (
        0x001d_e2e8,
        keyboard_popup_get_text_length_a,
        "cKeyboardPopup_GetTextLength",
    ),
    (
        0x001d_e350,
        keyboard_popup_set_key_4b_enabled_a,
        "cKeyboardPopup_SetKey4BEnabled",
    ),
    (
        0x001d_e378,
        keyboard_popup_set_key_1c_enabled_a,
        "cKeyboardPopup_SetKey1CEnabled",
    ),
    (
        0x001d_e3a0,
        keyboard_popup_set_key_45_enabled_a,
        "cKeyboardPopup_SetKey45Enabled",
    ),
    (
        0x001d_e3c8,
        keyboard_popup_set_key_4f_enabled_a,
        "cKeyboardPopup_SetKey4FEnabled",
    ),
    (
        0x001d_e3f0,
        keyboard_popup_set_key_29_enabled_a,
        "cKeyboardPopup_SetKey29Enabled",
    ),
    (
        0x001d_e418,
        keyboard_popup_set_key_42_enabled_a,
        "cKeyboardPopup_SetKey42Enabled",
    ),
    (
        0x001cc1e0,
        keyboard_popup_press_key_a,
        "cKeyboardPopup_PressKey",
    ),
    (
        0x001cd0d8,
        keyboard_popup_get_key_widget_name_a,
        "cKeyboardPopup_GetKeyWidgetName",
    ),
    (
        0x001cd348,
        keyboard_popup_transition_in_a,
        "cKeyboardPopup_TransitionIn",
    ),
    (
        0x001cd708,
        keyboard_popup_refresh_keys_a,
        "cKeyboardPopup_RefreshKeys",
    ),
    (
        0x001cd9a0,
        keyboard_popup_set_special_key_label_a,
        "cKeyboardPopup_SetSpecialKeyLabel",
    ),
    (
        0x001cdb98,
        keyboard_popup_handle_input_a,
        "cKeyboardPopup_HandleInput",
    ),
    (
        0x001c_c7c8,
        keyboard_popup_type_current_key_a,
        "cKeyboardPopup_TypeCurrentKey",
    ),
    (
        0x001c_c848,
        keyboard_popup_refresh_entry_text_a,
        "cKeyboardPopup_RefreshEntryText",
    ),
    (
        0x001c_c8d8,
        keyboard_popup_update_scroll_window_a,
        "cKeyboardPopup_UpdateScrollWindow",
    ),
    (
        0x001c_cc30,
        keyboard_popup_update_cursor_a,
        "cKeyboardPopup_UpdateCursor",
    ),
    (
        0x001c_d2f0,
        keyboard_popup_on_activate_a,
        "cKeyboardPopup_OnActivate",
    ),
    (
        0x001c_e5e0,
        keyboard_popup_append_quick_message_a,
        "cKeyboardPopup_AppendQuickMessage",
    ),
];
/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x001c_b138, keyboard_popup_dtor_a, "cKeyboardPopup_dtor"),
    (0x001c_b1a0, keyboard_popup_init_a, "cKeyboardPopup_Init"),
    (
        0x001c_b208,
        keyboard_popup_update_a,
        "cKeyboardPopup_Update",
    ),
    (
        0x001c_b290,
        keyboard_popup_on_widget_action_a,
        "cKeyboardPopup_OnWidgetAction",
    ),
    (
        0x001c_b2c8,
        keyboard_popup_on_widget_created_a,
        "cKeyboardPopup_OnWidgetCreated",
    ),
    (0x001c_b3d0, keyboard_popup_v24_a, "cKeyboardPopup_v24"),
    (0x001c_b500, keyboard_move_left_a, "cKeyboardPopup_MoveLeft"),
    (
        0x001c_b650,
        keyboard_move_right_a,
        "cKeyboardPopup_MoveRight",
    ),
    (
        0x001c_b7f0,
        keyboard_popup_move_up_a,
        "cKeyboardPopup_MoveUp",
    ),
    (
        0x001c_b9b0,
        keyboard_popup_move_down_a,
        "cKeyboardPopup_MoveDown",
    ),
    (
        0x001c_bb70,
        keyboard_popup_move_up_from_top_row_a,
        "cKeyboardPopup_MoveUpFromTopRow",
    ),
    (
        0x001c_bc48,
        keyboard_popup_move_down_from_top_row_a,
        "cKeyboardPopup_MoveDownFromTopRow",
    ),
    (
        0x001c_bce8,
        keyboard_popup_move_down_from_bottom_row_a,
        "cKeyboardPopup_MoveDownFromBottomRow",
    ),
    (
        0x001c_bdb0,
        keyboard_popup_move_up_from_digit_row_a,
        "cKeyboardPopup_MoveUpFromDigitRow",
    ),
    (
        0x001c_bf20,
        keyboard_popup_move_up_from_bottom_row_a,
        "cKeyboardPopup_MoveUpFromBottomRow",
    ),
    (
        0x001c_bfc0,
        keyboard_popup_move_down_from_row4_a,
        "cKeyboardPopup_MoveDownFromRow4",
    ),
    (
        0x001c_c090,
        keyboard_popup_find_enabled_in_column_from_top_a,
        "cKeyboardPopup_FindEnabledInColumnFromTop",
    ),
    (
        0x001c_c0e0,
        keyboard_popup_find_enabled_in_column_from_bottom_a,
        "cKeyboardPopup_FindEnabledInColumnFromBottom",
    ),
    (
        0x001c_c140,
        keyboard_popup_step_up_to_enabled_key_a,
        "cKeyboardPopup_StepUpToEnabledKey",
    ),
    (
        0x001c_c190,
        keyboard_popup_step_down_to_enabled_key_a,
        "cKeyboardPopup_StepDownToEnabledKey",
    ),
    (
        0x001c_c1e0,
        keyboard_popup_press_key_a,
        "cKeyboardPopup_PressKey",
    ),
    (
        0x001c_c620,
        keyboard_popup_insert_char_a,
        "cKeyboardPopup_InsertChar",
    ),
    (
        0x001c_c6e8,
        keyboard_popup_handle_key_char_a,
        "cKeyboardPopup_HandleKeyChar",
    ),
    (
        0x001c_c7c8,
        keyboard_popup_type_current_key_a,
        "cKeyboardPopup_TypeCurrentKey",
    ),
    (
        0x001c_c848,
        keyboard_popup_refresh_entry_text_a,
        "cKeyboardPopup_RefreshEntryText",
    ),
    (
        0x001c_c8d8,
        keyboard_popup_update_scroll_window_a,
        "cKeyboardPopup_UpdateScrollWindow",
    ),
    (
        0x001c_cc30,
        keyboard_popup_update_cursor_a,
        "cKeyboardPopup_UpdateCursor",
    ),
    (
        0x001c_ce98,
        keyboard_popup_mask_text_a,
        "cKeyboardPopup_MaskText",
    ),
    (
        0x001c_cf70,
        keyboard_popup_set_static_wide_text_a,
        "cKeyboardPopup_SetStaticWideText",
    ),
    (
        0x001c_d020,
        keyboard_popup_set_static_text_id_a,
        "cKeyboardPopup_SetStaticTextId",
    ),
    (
        0x001c_d0b0,
        keyboard_popup_set_min_length_a,
        "cKeyboardPopup_SetMinLength",
    ),
    (
        0x001c_d0d8,
        keyboard_popup_get_key_widget_name_a,
        "cKeyboardPopup_GetKeyWidgetName",
    ),
    (
        0x001c_d2f0,
        keyboard_popup_on_activate_a,
        "cKeyboardPopup_OnActivate",
    ),
    (
        0x001c_d348,
        keyboard_popup_transition_in_a,
        "cKeyboardPopup_TransitionIn",
    ),
    (
        0x001c_d708,
        keyboard_popup_refresh_keys_a,
        "cKeyboardPopup_RefreshKeys",
    ),
    (
        0x001c_d9a0,
        keyboard_popup_set_special_key_label_a,
        "cKeyboardPopup_SetSpecialKeyLabel",
    ),
    (
        0x001c_db98,
        keyboard_popup_handle_input_a,
        "cKeyboardPopup_HandleInput",
    ),
    (
        0x001c_e2a8,
        keyboard_popup_build_keys_a,
        "cKeyboardPopup_BuildKeys",
    ),
    (
        0x001c_e4c8,
        keyboard_popup_apply_font_scale_a,
        "cKeyboardPopup_ApplyFontScale",
    ),
    (
        0x001c_e520,
        keyboard_popup_ensure_cursor_on_enabled_key_a,
        "cKeyboardPopup_EnsureCursorOnEnabledKey",
    ),
    (
        0x001c_e560,
        keyboard_popup_is_key_enabled_a,
        "cKeyboardPopup_IsKeyEnabled",
    ),
    (
        0x001c_e5e0,
        keyboard_popup_append_quick_message_a,
        "cKeyboardPopup_AppendQuickMessage",
    ),
    (
        0x001d_e288,
        keyboard_popup_ctor_2_a,
        "cKeyboardPopup_ctor_2",
    ),
    (
        0x001d_e2d8,
        keyboard_popup_transition_out_a,
        "cKeyboardPopup_TransitionOut",
    ),
    (
        0x001d_e2e8,
        keyboard_popup_get_text_length_a,
        "cKeyboardPopup_GetTextLength",
    ),
    (
        0x001d_e350,
        keyboard_popup_set_key_4b_enabled_a,
        "cKeyboardPopup_SetKey4BEnabled",
    ),
    (
        0x001d_e378,
        keyboard_popup_set_key_1c_enabled_a,
        "cKeyboardPopup_SetKey1CEnabled",
    ),
    (
        0x001d_e3a0,
        keyboard_popup_set_key_45_enabled_a,
        "cKeyboardPopup_SetKey45Enabled",
    ),
    (
        0x001d_e3c8,
        keyboard_popup_set_key_4f_enabled_a,
        "cKeyboardPopup_SetKey4FEnabled",
    ),
    (
        0x001d_e3f0,
        keyboard_popup_set_key_29_enabled_a,
        "cKeyboardPopup_SetKey29Enabled",
    ),
    (
        0x001d_e418,
        keyboard_popup_set_key_42_enabled_a,
        "cKeyboardPopup_SetKey42Enabled",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};

    // This module's private data range, gate word and magic (assignments.json, writer 2).
    const DATA: u32 = 0x0124_0000;
    const GATE: u32 = 0x0124_f000;
    const MAGIC: u32 = 0x4e31_3602;

    const THIS: u32 = DATA;
    const ENGINE: u32 = DATA + 0x0800;
    const PARENT: u32 = DATA + 0x0900;
    const PARENT_VT: u32 = DATA + 0x0a00;
    const SCREEN: u32 = DATA + 0x0c00;
    const INPUT: u32 = DATA + 0x0d00;
    const INPUT_VT: u32 = DATA + 0x0e00;
    const SOUND: u32 = DATA + 0x1000;
    const SOUND_VT: u32 = DATA + 0x1100;
    const APP: u32 = DATA + 0x1200;
    const OWNER: u32 = DATA + 0x1300;
    const LOCALIZER: u32 = DATA + 0x1400;
    const LOCALIZER_VT: u32 = DATA + 0x1500;
    const FONT: u32 = DATA + 0x1600;
    const BE: u32 = DATA + 0x1700;
    const OPTIONS: u32 = DATA + 0x1800;
    const MESSAGE: u32 = DATA + 0x1900;
    const WIDE: u32 = DATA + 0x1a00;
    const STRING_OBJ: u32 = DATA + 0x1b10;
    const OUT: u32 = DATA + 0x1c00;
    const HELP_MEMORY: u32 = DATA + 0x3400;
    const NEW_MEMORY: u32 = DATA + 0x3600;
    const WIDGETS: u32 = DATA + 0x2000;
    const WIDGET_VT: u32 = DATA + 0x3000;
    const ANSWERS: u32 = DATA + 0x6000;
    const COUNT: u32 = DATA + 0x5000;
    const SEED: u32 = DATA + 0x5004;
    const UNWIND_AT: u32 = DATA + 0x5008;
    const INPUT_CASE: u32 = DATA + 0x500c;
    const RESULT: u32 = DATA + 0x5010;
    /// The entry the machine runs (the folding of private text work depends on it) and the
    /// journal of the strings lent to `UIText_SetString` (count, then a hash per call).
    const ENTRY_WORD: u32 = DATA + 0x5018;
    const JLOG_COUNT: u32 = DATA + 0x5020;
    const JLOG: u32 = DATA + 0x5100;

    // Virtual-slot targets: one unhooked fake address per class and slot (the `miss` hook).
    const CLASS_WIDGET: u32 = 0x6000;
    const CLASS_INPUT: u32 = 0x5000;
    const CLASS_PARENT: u32 = 0x7000;
    const CLASS_SOUND: u32 = 0x8000;
    const CLASS_LOCALIZER: u32 = 0x9000;

    /// The calls the typed side makes as direct Rust (the helper chain of this family and the
    /// native `SetKeyEnabled` / `SetText`): the old body's calls into them are composed (the real
    /// old callee runs) and left out of the compared call journal.
    const INTERNAL: &[u32] = &[
        0x001c_b418,
        0x001c_b500,
        0x001c_b650,
        0x001c_b7f0,
        0x001c_b9b0,
        0x001c_bb70,
        0x001c_bc48,
        0x001c_bce8,
        0x001c_bdb0,
        0x001c_bf20,
        0x001c_bfc0,
        0x001c_c090,
        0x001c_c0e0,
        0x001c_c140,
        0x001c_c190,
        0x001c_c1e0,
        0x001c_c620,
        0x001c_c6e8,
        0x001c_c7c8,
        0x001c_c848,
        0x001c_c8d8,
        0x001c_cc30,
        0x001c_ce98,
        0x001c_cf70,
        0x001c_d020,
        0x001c_d0d8,
        0x001c_d708,
        0x001c_d9a0,
        0x001c_e3c8,
        0x001c_e4c8,
        0x001c_e520,
        0x001c_e560,
        0x001c_e5e0,
    ];

    /// The entries whose private text work (`sprintf`, `strcat`, `StrHash` on scratch) the typed
    /// side does as Rust values: the old body's calls for it are folded away, the text they
    /// produce stays visible through the hashes and strings the typed side hands on.
    const FOLDED_ENTRIES: [u32; 6] = [
        0x001c_c1e0,
        0x001c_d0d8,
        0x001c_d348,
        0x001c_d708,
        0x001c_d9a0,
        0x001c_db98,
    ];
    /// `sprintf` and its inner chain (`vfprintf`, ...).
    const SPRINTF_CHAIN: [u32; 5] = [SPRINTF, 0x0041_b658, 0x0041_b728, 0x0041_ca70, 0x0041_8958];
    const STR_HASH_ELF: u32 = 0x0031_7618;
    /// The constant label names `SetSpecialKeyLabel` hashes.
    const LABELS: [u32; 8] = [
        0x0046_6720,
        0x0046_6740,
        0x0046_6760,
        0x0046_6778,
        0x0046_6790,
        0x0046_67a8,
        0x0046_67c0,
        0x0046_67d8,
    ];

    fn in_stack(address: u32) -> bool {
        (difftest::SP.wrapping_sub(0x4000)..difftest::SP).contains(&address)
    }

    /// A call of the old body that only fed private scratch: a `sprintf`, a `StrHash` of a stack
    /// name or a constant label, a `strcat` onto a stack name (or onto the output string of
    /// `GetKeyWidgetName`, which the typed adapter writes directly).
    fn folded(c: &mut Cpu, target: u32, a0: u32) -> bool {
        let entry = c.bus.read32(ENTRY_WORD);
        if !FOLDED_ENTRIES.contains(&entry) {
            return false;
        }
        if SPRINTF_CHAIN.contains(&target) {
            return true;
        }
        match target {
            STR_HASH | STR_HASH_ELF => in_stack(a0) || LABELS.contains(&a0),
            STRCAT => in_stack(a0) || entry == 0x001c_d0d8,
            _ => false,
        }
    }

    fn map(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let target = call[0] as u32;
        // A `strncpy`/`strcpy` into the old frame's scratch buffer only fed the measuring and
        // the `strcat` that the typed side does with owned bytes (the callee still runs).
        let private_copy = (target == STRNCPY || target == STRCPY) && in_stack(call[1] as u32);
        if private_copy || INTERNAL.contains(&target) {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    fn wide(pointer: u32, kind: u32) -> u64 {
        match kind % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 16)
    }

    fn put_f32(c: &mut Cpu, address: u32, value: f32) {
        c.bus.write32(address, value.to_bits());
    }

    fn rand_f32(rng: &mut difftest::Rng, low: f32, high: f32) -> f32 {
        low + (rng.next_u32() % 10_000) as f32 / 10_000.0 * (high - low)
    }

    fn put_bytes(c: &mut Cpu, address: u32, bytes: &[u8]) {
        for (i, byte) in bytes.iter().enumerate() {
            c.bus.write8(address + i as u32, *byte);
        }
    }

    fn hash_of(c: &mut Cpu, address: u32) -> u32 {
        crate::ui_boundaries::str_hash(c, address)
    }

    fn string_len(c: &mut Cpu, address: u32) -> u32 {
        let mut length = 0;
        while c.bus.read8(address + length) != 0 {
            length += 1;
            assert!(length < 0x200, "unterminated fixture string");
        }
        length
    }

    fn record_return(c: &mut Cpu) {
        if c.pc == difftest::RA {
            c.bus.write64(RESULT, c.g[V0][0]);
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

    // Every guest callee that is not composed or run for real: the UI engine, the text widgets,
    // the localization and option interfaces, the allocator and the help popup. The libc string
    // functions (`strlen`, `strcpy`, `strncpy`, `strcat`, `memset`) and the wide string helpers
    // run for real on both sides.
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
            fake_0039c778,
            s13,
            OVERRIDE_0039C778,
            f_0039c778__generated,
            0x0039_c778
        ),
        (
            fake_0039d860,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            0x0039_d860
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
            fake_003a04f0,
            s13,
            OVERRIDE_003A04F0,
            f_003a04f0__generated,
            0x003a_04f0
        ),
        (
            fake_003a0c50,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            0x003a_0c50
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
            fake_00391fb0,
            s12,
            OVERRIDE_00391FB0,
            f_00391fb0__generated,
            0x0039_1fb0
        ),
        (
            fake_00317e98,
            s10,
            OVERRIDE_00317E98,
            f_00317e98__generated,
            0x0031_7e98
        ),
        (
            fake_00318260,
            s10,
            OVERRIDE_00318260,
            f_00318260__generated,
            0x0031_8260
        ),
        (
            fake_003180b8,
            s10,
            OVERRIDE_003180B8,
            f_003180b8__generated,
            0x0031_80b8
        ),
        (
            fake_00317e30,
            s10,
            OVERRIDE_00317E30,
            f_00317e30__generated,
            0x0031_7e30
        ),
        (
            fake_00317d70,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            0x0031_7d70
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
            fake_0014f6a8,
            s01,
            OVERRIDE_0014F6A8,
            f_0014f6a8__generated,
            0x0014_f6a8
        ),
        (
            fake_0014f678,
            s01,
            OVERRIDE_0014F678,
            f_0014f678__generated,
            0x0014_f678
        ),
        (
            fake_003dcb20,
            s14,
            OVERRIDE_003DCB20,
            f_003dcb20__generated,
            0x003d_cb20
        ),
        (
            fake_004162d0,
            s15,
            OVERRIDE_004162D0,
            f_004162d0__generated,
            0x0041_62d0
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
        (
            fake_001ccf00,
            s04,
            OVERRIDE_001CCF00,
            f_001ccf00__generated,
            0x001c_cf00
        ),
        (
            fake_001ce468,
            s04,
            OVERRIDE_001CE468,
            f_001ce468__generated,
            0x001c_e468
        ),
        (
            fake_001d9d48,
            s04,
            OVERRIDE_001D9D48,
            f_001d9d48__generated,
            0x001d_9d48
        ),
        (
            fake_001da528,
            s04,
            OVERRIDE_001DA528,
            f_001da528__generated,
            0x001d_a528
        ),
        (
            fake_001da510,
            s04,
            OVERRIDE_001DA510,
            f_001da510__generated,
            0x001d_a510
        ),
        (
            fake_001da530,
            s04,
            OVERRIDE_001DA530,
            f_001da530__generated,
            0x001d_a530
        ),
    );

    /// A byte string of the glyphs the fixture draws text from.
    fn random_text(rng: &mut difftest::Rng, length: u32) -> Vec<u8> {
        (0..length)
            .map(|_| 0x21 + (rng.next_u32() % 0x5e) as u8)
            .collect()
    }

    /// `%d` of the third argument; the other formats are plain text.
    fn fake_format(c: &mut Cpu, a0: u64, a1: u64, a2: u64) {
        let mut format = Vec::new();
        let mut cursor = a1 as u32;
        while c.bus.read8(cursor) != 0 {
            format.push(c.bus.read8(cursor));
            cursor += 1;
            assert!(format.len() < 0x40, "unterminated format");
        }
        let mut text = Vec::new();
        let mut i = 0;
        while i < format.len() {
            if format[i] == b'%' && format.get(i + 1) == Some(&b'd') {
                text.extend((a2 as u32 as i32).to_string().bytes());
                i += 2;
            } else {
                text.push(format[i]);
                i += 1;
            }
        }
        text.push(0);
        put_bytes(c, a0 as u32, &text);
    }

    fn fake(c: &mut Cpu, target: u32) {
        let (a0, a1, a2) = (c.g[A0][0], c.g[A1][0], c.g[A2][0]);
        if target == MEASURE_TEXT {
            // The typed side measures with the owned `Font_MeasureText` core: the real leaf
            // runs here and is left out of the journal (the font is `font_fixture`).
            return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        }
        if target == USTR_TO_ASCII
            && in_stack(a0 as u32)
            && matches!(
                c.bus.read32(ENTRY_WORD),
                0x001c_e5e0 | 0x001c_c1e0 | 0x001c_db98
            )
        {
            // `AppendQuickMessage` (also under `PressKey` and `HandleInput`) converts the localized text as an owned value.
            return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        }
        if folded(c, target, a0 as u32) {
            // Private text work of the typed side's Rust values: the real producer runs and its
            // whole call subtree is left out of the journal; no call index, no unwind point.
            match target {
                STR_HASH => fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body),
                STRCAT => fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body),
                _ => fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body),
            }
            return;
        }
        if target == STRCAT {
            // Text work the typed side still does through the call: the real body (the slot's
            // port, so the typed side runs no generated code in replay), compared.
            fakes::fall_back_from(c, fake_004162d0);
            return;
        }
        if target == UI_TEXT_SET_STRING
            && FOLDED_ENTRIES.contains(&c.bus.read32(ENTRY_WORD))
            && in_stack(a1 as u32)
        {
            // The text the typed side lent to the setter must equal the old body's buffer.
            let hash = hash_of(c, a1 as u32);
            let count = c.bus.read32(JLOG_COUNT);
            if count < 64 {
                c.bus.write32(JLOG + 4 * count, hash);
            }
            c.bus.write32(JLOG_COUNT, count + 1);
        }
        let n = c.bus.read32(COUNT);
        assert!(n < 4096, "unbounded popup fixture");
        c.bus.write32(COUNT, n + 1);
        let seed = c.bus.read32(SEED);
        let hash = if target == STR_HASH {
            sx(hash_of(c, a0 as u32))
        } else {
            0
        };
        match target {
            SPRINTF => fake_format(c, a0, a1, a2),
            _ => {}
        }
        fakes::fake_call(c, target);
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        match target {
            STR_HASH => answer = hash,
            FIND_OBJECT => {
                answer = if (seed + n) % 5 == 4 {
                    0
                } else {
                    widget(seed + n) as u64
                }
            }
            LOOKUP_VALUE => {
                answer = [0xffff, 0x1_0000_ffff, 7, 0, 0xfffe][(seed + n) as usize % 5];
            }
            CREATE_SCREEN => {
                answer = if seed % 3 == 0 { 0 } else { SCREEN as u64 };
            }
            UI_TEXT_GET_FONT => answer = FONT as u64,
            GET_BE => answer = BE as u64,
            GET_INTERFACE => answer = OPTIONS as u64,
            GET_QUICK_MESSAGE => answer = if seed % 2 == 0 { MESSAGE as u64 } else { 0 },
            GET_QUICK_MESSAGE_KEY => answer = 0x1234_5678_9abc_def0,
            EA_MEM_ALLOC_NAMED => answer = HELP_MEMORY as u64,
            OPERATOR_NEW_NAMED => answer = NEW_MEMORY as u64,
            HELP_POPUP_CTOR => answer = a0,
            SPRINTF => answer = string_len(c, a0 as u32) as u64,
            _ => {}
        }
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// What the unhooked virtual targets answer: the input event's predicates follow the case the
    /// fixture picked, the localizer answers a string, everything else an arbitrary word.
    fn miss(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNT);
        assert!(n < 4096, "unbounded popup fixture");
        c.bus.write32(COUNT, n + 1);
        let seed = c.bus.read32(SEED);
        fakes::fake_call(c, target);
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        let slot = target & 0xfff;
        match target & 0xf000 {
            CLASS_INPUT => {
                const EVENTS: [u32; 11] = [
                    0x40, 0x98, 0xa0, 0x88, 0x90, 0x28, 0x38, 0x30, 0xc8, 0xd8, 0x148,
                ];
                const CODES: [u64; 16] = [
                    8,
                    13,
                    16,
                    20,
                    27,
                    37,
                    39,
                    38,
                    40,
                    9,
                    0x70,
                    0x79,
                    65,
                    200,
                    7,
                    0x1_0000_000d,
                ];
                const CHARACTERS: [u64; 12] = [
                    0x41,
                    0x7a,
                    0x20,
                    0x60,
                    0x1f,
                    0x40,
                    0x7e,
                    0xffff_ffff_ffff_ffe1,
                    0x1_0000_0041,
                    0x7f,
                    0x30,
                    0x21,
                ];
                let case = c.bus.read32(INPUT_CASE) as usize;
                answer = match slot {
                    0x150 => CODES[(seed as usize / 14 + n as usize) % 16],
                    0x158 => CHARACTERS[(seed as usize / 14 + n as usize) % 12],
                    // Case 13: no event at all.
                    _ => (case != 13 && EVENTS[case.min(10)] == slot) as u64,
                };
            }
            CLASS_LOCALIZER => {
                answer = if seed % 3 == 0 { 0 } else { WIDE as u64 };
            }
            _ => {}
        }
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// A vtable of `{ i16 delta; i16; u32 fn }` slots whose targets are one fake address per slot.
    fn fill_table(c: &mut Cpu, table: u32, class: u32, seed: u32, bytes: u32) {
        for slot in (0..bytes).step_by(8) {
            let delta = [0i16, 4, -4, 8][((seed + slot / 8) % 4) as usize];
            c.bus.write16(table + slot, delta as u16);
            c.bus.write32(table + slot + 4, class + slot);
        }
    }

    fn fill_words(c: &mut Cpu, rng: &mut difftest::Rng, base: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            c.bus.write32(base + offset, rng.next_u32());
        }
    }

    /// The popup object: random words, then the live structure the functions walk.
    fn fill_popup(c: &mut Cpu, rng: &mut difftest::Rng, seed: u32) {
        fill_words(c, rng, THIS, 0x480);
        c.bus.write32(THIS + f::VTABLE, 0x0046_bec8);
        c.bus.write32(THIS + f::ENGINE, ENGINE);
        c.bus
            .write32(THIS + f::PARENT, if seed % 11 == 5 { 0 } else { PARENT });
        c.bus
            .write32(THIS + f::SCREEN, if seed % 5 == 4 { 0 } else { SCREEN });
        for (i, field) in [f::PANEL_48, f::PANEL_4C, f::PANEL_50]
            .into_iter()
            .enumerate()
        {
            let word = if (seed + i as u32) % 4 == 3 {
                0
            } else {
                widget(seed + i as u32 + 1)
            };
            c.bus.write32(THIS + field, word);
        }
        c.bus
            .write32(THIS + f::PENDING, [0, 1, 5, 0][(seed / 3) as usize % 4]);
        c.bus.write32(THIS + f::NEED_TEXT, (seed >> 2) & 1);
        let max = [0x3f, 8, 0x10, 1, 5, 0x20][seed as usize % 6];
        c.bus.write32(THIS + f::MAX_LENGTH, max);
        c.bus.write32(
            THIS + f::MIN_LENGTH,
            [0, 1, 3, max, 0x3f, 0xffff_ffff][(seed / 7) as usize % 6],
        );
        c.bus.write32(
            THIS + f::CAPS,
            [0, 1, 2, 0xffff_ffff, 0, 1][(seed / 5) as usize % 6],
        );
        c.bus
            .write32(THIS + f::SHIFT, [0, 1, 2, 0, 1, 3][(seed / 4) as usize % 6]);
        c.bus.write32(THIS + f::MASKED, (seed >> 1) & 1);
        // The text, its window and the masked window (each NUL terminated inside its buffer).
        let length = [
            0,
            max,
            max / 2,
            rng.next_u32() % (max + 1),
            max.saturating_sub(1),
        ][(seed / 6) as usize % 5]
            .min(max);
        let text = random_text(rng, length);
        put_bytes(c, THIS + f::TEXT, &text);
        c.bus.write8(THIS + f::TEXT + length, 0);
        let window_length = rng_len(rng, 0x20);
        let window = random_text(rng, window_length);
        put_bytes(c, THIS + f::WINDOW, &window);
        c.bus.write8(THIS + f::WINDOW + window.len() as u32, 0);
        let masked_length = rng_len(rng, 0x20);
        let masked = random_text(rng, masked_length);
        put_bytes(c, THIS + f::MASKED_WINDOW, &masked);
        c.bus
            .write8(THIS + f::MASKED_WINDOW + masked.len() as u32, 0);
        // The scroll window and cursor stay inside the text.
        // Invariant of the game's scrolling: start <= end <= cursor-or-length, and the cursor is the
        // window end or the text end. A cursor left of the window end would let the shrink loop
        // (start + 1, direction 0) pass it and hand `strncpy` a negative count (a runaway on the
        // real strncpy); text and window buffers are NUL terminated inside their buffers.
        // The start also stays below the length limit: a start on the limit (text full, window
        // empty at its end) lets the quick-key append (no room, cursor = limit - 1) leave the
        // cursor left of the start, a negative `strncpy` count in `UpdateCursor` (a runaway of the
        // old body as well; found by enumerating every key kind of `PressKey` offline).
        let start = (rng.next_u32() % (length + 1)).min(max.saturating_sub(1));
        let end = if seed % 5 == 0 {
            start
        } else {
            start + rng.next_u32() % (length - start + 1)
        };
        let cursor = match (seed / 3) % 4 {
            0 | 3 => length,
            _ => end,
        };
        c.bus.write32(THIS + f::START, start);
        c.bus.write32(THIS + f::END, end);
        c.bus.write32(THIS + f::CURSOR, cursor);
        c.bus.write32(THIS + f::KEY, rng.next_u32() % KEY_COUNT);
        c.bus
            .write32(THIS + f::KEY_MODE, [0, 1, 2, 5][(seed / 2) as usize % 4]);
        // The key tables: the enabled words with a high seed-chosen density (the movers and the key
        // searches loop until they meet an enabled key); two existing keys per row stay enabled in
        // both tables.
        let density = [100, 90, 100, 85][(seed / 3) as usize % 4];
        for key in 0..KEY_COUNT {
            for base in [f::LOWER, f::UPPER] {
                let enabled = rng.next_u32() % 100 < density;
                let word = if enabled {
                    [1, 2, 0xffff_ffff, 0x8000_0000][(rng.next_u32() % 4) as usize]
                } else {
                    0
                };
                c.bus.write32(THIS + base + 4 * key, word);
            }
        }
        for row in 0..6u32 {
            let mut found = 0;
            for column in 0..14u32 {
                let key = row * 14 + column;
                if c.bus.read8(GLYPHS + key) != 0x2a as u8 && found < 2 {
                    c.bus.write32(THIS + f::LOWER + 4 * key, 1);
                    c.bus.write32(THIS + f::UPPER + 4 * key, 1);
                    found += 1;
                }
            }
        }
        // Widget geometry (finite floats; the widget is wide enough for an empty window).
        put_f32(c, THIS + 0x3e8, rand_f32(rng, 0.0, 50.0));
        put_f32(c, THIS + 0x3ec, rand_f32(rng, 0.0, 50.0));
        put_f32(c, THIS + 0x3f0, rand_f32(rng, 0.0, 50.0));
        put_f32(
            c,
            THIS + f::TEXT_SIZE,
            [30.0, 60.0, 120.0, 400.0][(seed / 2) as usize % 4],
        );
        put_f32(c, THIS + 0x3f8, rand_f32(rng, 5.0, 30.0));
        put_f32(c, THIS + 0x3fc, rand_f32(rng, 0.0, 5.0));
        put_f32(
            c,
            THIS + f::CURSOR_BASE,
            [0.0, 2.0, 8.0][(seed / 5) as usize % 3],
        );
        put_f32(c, THIS + 0x404, rand_f32(rng, 0.0, 10.0));
        put_f32(c, THIS + 0x408, rand_f32(rng, 0.0, 10.0));
        put_f32(c, THIS + 0x40c, rand_f32(rng, 0.0, 10.0));
        put_f32(c, THIS + 0x410, rand_f32(rng, 0.0, 10.0));
        put_f32(c, THIS + 0x414, rand_f32(rng, 0.0, 10.0));
        c.bus.write32(THIS + f::DIRTY, (seed >> 3) & 1);
        c.bus.write32(THIS + f::ENTRY_WIDGET, (seed >> 4) & 1);
        c.bus.write32(THIS + f::CLOSE_ON_ACCEPT, (seed >> 5) & 1);
        c.bus.write32(THIS + f::STRING, STRING_OBJ);
        c.bus.write32(
            THIS + f::BUFFER,
            if (seed >> 2) & 1 == 0 { 0 } else { WIDE },
        );
        c.bus.write32(
            THIS + f::TEXT_ID,
            if (seed >> 3) & 1 == 0 { 0 } else { 0x1234 },
        );
        c.bus.write32(THIS + f::MOVE_STATE, seed / 5 % 4);
        c.bus
            .write32(THIS + f::PREV_KEY, rng.next_u32() % KEY_COUNT);
        c.bus.write32(THIS + f::NOTIFY, (seed >> 1) & 1);
        c.bus.write32(
            THIS + f::LAYOUT,
            [0, 1, 2, 3, 0xffff_ffff][(seed / 3) as usize % 5],
        );
        c.bus.write32(THIS + f::UPDATE_FLAG, (seed >> 4) & 1);
    }

    fn rng_len(rng: &mut difftest::Rng, bound: u32) -> u32 {
        rng.next_u32() % bound
    }

    const GLYPH_TABLE: u32 = DATA + 0x8000;

    /// A valid font for the real `Font_MeasureText` the old bodies run: a direct glyph table for
    /// the characters `0x20..=0xff`, every glyph 6 wide and 12 high, so a text's width follows
    /// its length (scaled by the font's scale) as the old fixture's fake measure made it.
    fn font_fixture(c: &mut Cpu) {
        c.bus.write32(FONT, 0);
        c.bus.write32(FONT + 4, GLYPH_TABLE);
        c.bus.write32(FONT + 8, 0);
        c.bus.write32(FONT + 0xc, 0x20);
        c.bus.write32(FONT + 0x10, 0xff);
        c.bus.write32(FONT + 0x28, 0);
        c.bus.write32(FONT + 0x2c, 0);
        for g in 0..0xe0u32 {
            let glyph = GLYPH_TABLE + 12 * g;
            for offset in 0..12 {
                c.bus.write8(glyph + offset, 0);
            }
            c.bus.write16(glyph, (g + 0x20) as u16);
            c.bus.write8(glyph + 2, 6);
            c.bus.write8(glyph + 3, 12);
            c.bus.write8(glyph + 8, 6);
        }
    }

    /// The rodata strings the key names, labels and layout frames are made of. On hash words
    /// the old bodies' `sprintf` / `strcat` into their small stack buffers runs on until a NUL
    /// and overwrites the saved return address (the run then ends at an image word: "Q%d"
    /// spilled from 0x4a1cd8, the layout frame from 0x4a1cf0, a key suffix from 0x45d588).
    /// Each string fits the gap to the next one (the suffixes and formats are 8 apart).
    fn key_strings(c: &mut Cpu) {
        difftest::put_c_str(c, NAME_PREFIX, "keyboard_");
        difftest::put_c_str(c, NAME_PREFIX_SHIFTED, "cursor_");
        difftest::put_c_str(c, NUMBER_FORMAT as u32, "Q%d");
        for key in 0..KEY_COUNT {
            if let Some(suffix) = key_suffix(key) {
                difftest::put_c_str(c, suffix as u32, &format!("K{key}"));
            }
        }
        // The three layout frames `TransitionIn` formats (no conversions).
        difftest::put_c_str(c, 0x004a_1cd0, "lower");
        difftest::put_c_str(c, 0x0046_6700, "symbol");
        difftest::put_c_str(c, 0x004a_1cd8, "upper");
        for (i, label) in LABELS.into_iter().enumerate() {
            difftest::put_c_str(c, label, &format!("label{i}"));
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3602_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        if entry == 0x001c_d0d8 {
            difftest::put_c_str(c, 0x0045_d550, "keyboard_");
            c.bus.write8(GLYPHS + 1, NO_KEY as u8); // No widget, only the prefix.
            difftest::put_c_str(c, 0x004a_1cc8, "Q%d");
            difftest::put_c_str(c, NAME_PREFIX_SHIFTED, "cursor_");
            // A suffix branch, a numbered key, or a single glyph.
            for key in 0..KEY_COUNT {
                let target = match key {
                    27 => 0x001c_d15c,
                    42 => 0x001c_d174,
                    56 => 0x001c_d18c,
                    70 => 0x001c_d1a4,
                    76 => 0x001c_d1bc,
                    83 => 0x001c_d1d4,
                    28 => 0x001c_d1ec,
                    55 => 0x001c_d204,
                    69 => 0x001c_d21c,
                    79 => 0x001c_d234,
                    75 => 0x001c_d24c,
                    0 => 0x001c_d264,
                    4..=13 => 0x001c_d27c,
                    _ => 0x001c_d2a4,
                };
                c.bus.write32(0x0046_65b0 + 4 * key, target);
                if let Some(suffix) = key_suffix(key) {
                    difftest::put_c_str(c, suffix as u32, &format!("K{key}"));
                }
            }
        }
        if matches!(entry, 0x001c_d348 | 0x001c_d708 | 0x001c_d9a0 | 0x001c_db98) {
            key_strings(c);
        }
        install_fakes();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(ENTRY_WORD, entry);
        c.bus.write32(JLOG_COUNT, 0);
        for word in 0..64u32 {
            c.bus.write32(JLOG + 4 * word, 0);
        }
        c.bus.write32(SEED, seed);
        c.bus.write32(
            UNWIND_AT,
            match seed {
                0..24 => u32::MAX,
                24..240 => seed % 10,
                _ => fakes::late_stop(seed),
            },
        );
        c.bus.write32(INPUT_CASE, seed % 14);
        for n in 0..4096u32 {
            let value: u64 = match rng.next_u32() % 10 {
                0 | 1 => 0,
                2 => 1,
                3 => 2,
                4 | 5 => widget(rng.next_u32()) as u64,
                6 => wide(PARENT, rng.next_u32()),
                7 => 0x18,
                8 => u64::MAX,
                _ => 0x1_0000_0000 | rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        // The widgets (every widget answers the same virtual table) and the objects around.
        for k in 0..16 {
            fill_words(c, &mut rng, widget(k), 0x100);
            c.bus.write32(widget(k) + 8, WIDGET_VT);
            for offset in [0x44, 0x48, 0x4c] {
                put_f32(c, widget(k) + offset, rand_f32(&mut rng, -20.0, 20.0));
            }
            for offset in [0x50, 0x54, 0x58] {
                put_f32(c, widget(k) + offset, rand_f32(&mut rng, 0.5, 2.0));
            }
        }
        fill_table(c, WIDGET_VT, CLASS_WIDGET, seed, 0x100);
        fill_table(c, INPUT_VT, CLASS_INPUT, seed + 1, 0x170);
        fill_table(c, PARENT_VT, CLASS_PARENT, seed + 2, 0x100);
        fill_table(c, SOUND_VT, CLASS_SOUND, seed + 3, 0x100);
        fill_table(c, LOCALIZER_VT, CLASS_LOCALIZER, seed + 4, 0x100);
        for object in [
            ENGINE, PARENT, SCREEN, INPUT, APP, OWNER, LOCALIZER, BE, OPTIONS,
        ] {
            fill_words(c, &mut rng, object, 0x100);
        }
        c.bus.write32(PARENT + 8, PARENT_VT);
        c.bus.write32(INPUT + 8, INPUT_VT);
        c.bus.write32(SOUND, SOUND_VT);
        c.bus.write32(LOCALIZER + 4, LOCALIZER_VT);
        c.bus
            .write32(ENGINE + 0x14, if seed % 4 == 3 { 0 } else { SOUND });
        c.bus.write32(OWNER + 0x64, [0, 3][(seed / 2) as usize % 2]);
        c.bus.write32(APP + 0x84, [0, 5][(seed / 3) as usize % 2]);
        c.bus.write32(APP + 0x88, rng.next_u32());
        c.bus.write32(APP + 0x8c, LOCALIZER);
        for offset in [0x30, 0x34, 0x38, 0x3c] {
            put_f32(c, FONT + offset, rand_f32(&mut rng, 0.5, 2.0));
        }
        font_fixture(c);
        put_bytes(c, MESSAGE, b"Hello!\0");
        for i in 0..12u32 {
            c.bus.write16(WIDE + 2 * i, 0x41 + i as u16);
        }
        c.bus.write16(WIDE + 24, 0);
        c.bus.write32(STRING_OBJ - 8, [0, 7][seed as usize % 2]);
        put_bytes(c, OUT, &[b'x'; 0x40]);
        // The game's globals the popup reads.
        for (offset, value) in [
            (POPUP_OWNER_GP, if seed % 6 == 5 { 0 } else { OWNER }),
            (APP_GP, APP),
            (ON_GP, [0, 1, 2, 0xffff_ffff][(seed / 3) as usize % 4]),
            (0x300, if seed % 7 == 6 { 0 } else { APP }),
            (0xda0, 0x1234_5670),
            (0x2968, SOUND_VT),
        ] {
            let address = global(c, offset);
            c.bus.write32(address, value);
        }
        fill_popup(c, &mut rng, seed);
        c.g[A0][0] = wide(THIS, seed);
    }

    // ---------------------------------------------------------------------------------------
    // The boundary tests. Each runs the real generated body (`old`) and the authored adapter on
    // the same fixtures (see `fill_popup` / `setup`): the same guest calls with the same
    // arguments, the same RAM outside the stack window, the same result. The helper chain the
    // typed side calls as Rust (`INTERNAL`) is composed: the real old callee runs and its call is
    // left out of the journal. From seed 24 on a call unwinds at a seed-chosen index.

    /// From seed 240 on, every other time: a short text wholly inside a wide window and the cursor
    /// anywhere in it, as the player leaves it with the cursor keys.
    fn type_inside_text(c: &mut Cpu, seed: u32) {
        let bits = fakes::mix(u64::from(seed) ^ 0x1cc1e0);
        if seed < 240 || bits & 1 == 0 {
            return;
        }
        let max = get(c, f::MAX_LENGTH);
        let length = (bits >> 8) as u32 % (max.min(6) + 1);
        put_bytes(c, THIS + f::TEXT, &b"abcdef"[..length as usize]);
        c.bus.write8(THIS + f::TEXT + length, 0);
        let cursor = (bits >> 16) as u32 % (length + 1);
        set(c, f::CURSOR, cursor);
        // The window starts with the text or at the cursor, and may end before the text does.
        let start = [0, cursor][(bits >> 24) as usize % 2];
        let end = start.max(length.saturating_sub((bits >> 28) as u32 & 1));
        set(c, f::START, start);
        set(c, f::END, end);
        put_f32(c, THIS + f::TEXT_SIZE, 400.0);
        if (bits >> 32) & 3 == 0 {
            set(c, f::LOWER + 4 * 0x4b, 0);
            set(c, f::UPPER + 4 * 0x4b, 0);
        }
    }

    macro_rules! unit_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $tweak:expr) => {
            #[test]
            fn $name() {
                let tweak: fn(&mut Cpu, u32) = $tweak;
                fakes::boundary_mapped(
                    $new,
                    $seeds,
                    &|c, seed| {
                        setup(c, seed, $entry);
                        tweak(c, seed);
                    },
                    map,
                    &[],
                );
            }
        };
    }

    macro_rules! result_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $tweak:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    record_return(c);
                }
                let tweak: fn(&mut Cpu, u32) = $tweak;
                fakes::boundary_mapped(
                    new,
                    $seeds,
                    &|c, seed| {
                        setup(c, seed, $entry);
                        tweak(c, seed);
                    },
                    map,
                    &[],
                );
            }
        };
    }

    /// Set a field of the popup.
    fn set(c: &mut Cpu, field: u32, value: u32) {
        c.bus.write32(THIS + field, value);
    }

    fn get(c: &mut Cpu, field: u32) -> u32 {
        c.bus.read32(THIS + field)
    }

    /// Two whole-register words that differ only in their high half.
    const STEPS: [u64; 4] = [0, 1, 0x1_0000_0000, u64::MAX];

    // Construction, destruction, the state hooks. Branches: buffer set/clear, flags kept whole;
    // screen created/not; owner/app conditions of the update; the parent absent/present; every
    // action word; all four widget names; the layout of the "on" flag; unwinds at every call.
    unit_test!(
        keyboard_popup_dtor_boundary,
        0x001c_b138,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_dtor_a,
        40,
        |c, seed| {
            c.g[A1][0] = [0, 1, 3, 0x1_0000_0001, u64::MAX][seed as usize % 5];
        }
    );
    unit_test!(
        keyboard_popup_init_boundary,
        0x001c_b1a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_init_a,
        48,
        |_c, _seed| {}
    );
    unit_test!(
        keyboard_popup_update_boundary,
        0x001c_b208,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_update_a,
        96,
        |_c, _seed| {}
    );
    unit_test!(
        keyboard_popup_on_widget_action_boundary,
        0x001c_b290,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_on_widget_action_a,
        54,
        |c, seed| {
            c.g[A1][0] = wide(widget(seed), seed);
            c.g[A2][0] = [0, 1, 4, 5, 6, 7, 8, 0x1_0000_0005, u64::MAX][seed as usize % 9];
        }
    );
    unit_test!(
        keyboard_popup_on_widget_created_boundary,
        0x001c_b2c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_on_widget_created_a,
        120,
        |c, seed| {
            let names = [0x0046_6398, 0x0046_63a8, 0x0046_63b8, 0x0046_63c8];
            let hash = if seed % 5 < 4 {
                hash_of(c, names[seed as usize % 5])
            } else {
                0x1357_9bdf
            };
            c.bus.write32(widget(0) + 0x38, hash);
            c.g[A1][0] = wide(widget(0), seed);
        }
    );
    result_test!(
        keyboard_popup_v24_boundary,
        0x001c_b3d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_v24_a,
        48,
        |c, seed| {
            c.g[A1][0] = wide(PARENT, seed);
            c.g[A2][0] = STEPS[seed as usize % 4];
        }
    );

    // The movers. Branches: step 0 / nonzero (whole register), every previous mover state, the
    // mode-word tests, wrapping at the row ends, the `*` skip loops, enabled / disabled targets
    // (the recursion of the old body is a loop), and every row mover.
    unit_test!(
        keyboard_move_left_boundary,
        0x001c_b500,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_move_left_a,
        192,
        |c, seed| {
            c.g[A1][0] = STEPS[seed as usize % 4];
            set(c, f::MOVE_STATE, [3, 2, 0, 1][(seed / 4) as usize % 4]);
        }
    );
    unit_test!(
        keyboard_move_right_boundary,
        0x001c_b650,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_move_right_a,
        192,
        |c, seed| {
            c.g[A1][0] = STEPS[seed as usize % 4];
            set(c, f::MOVE_STATE, [2, 3, 0, 1][(seed / 4) as usize % 4]);
        }
    );
    unit_test!(
        keyboard_popup_move_up_boundary,
        0x001c_b7f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_move_up_a,
        192,
        |c, seed| {
            c.g[A1][0] = STEPS[seed as usize % 4];
            set(c, f::MOVE_STATE, [1, 0, 2, 3][(seed / 4) as usize % 4]);
        }
    );
    unit_test!(
        keyboard_popup_move_down_boundary,
        0x001c_b9b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_move_down_a,
        192,
        |c, seed| {
            c.g[A1][0] = STEPS[seed as usize % 4];
            set(c, f::MOVE_STATE, [0, 1, 2, 3][(seed / 4) as usize % 4]);
        }
    );
    result_test!(
        keyboard_popup_move_up_from_top_row_boundary,
        0x001c_bb70,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_move_up_from_top_row_a,
        140,
        |c, seed| {
            let keys = [4, 5, 6, 8, 9, 10, 11, 12, 13, 0, 1, 2, 3, 14];
            set(c, f::KEY, keys[seed as usize % 14]);
            c.g[A1][0] = STEPS[(seed / 14) as usize % 4];
        }
    );
    result_test!(
        keyboard_popup_move_down_from_top_row_boundary,
        0x001c_bc48,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_move_down_from_top_row_a,
        105,
        |c, seed| {
            let keys = [4, 5, 6, 0, 3, 13, 20];
            set(c, f::KEY, keys[seed as usize % 7]);
            c.g[A1][0] = STEPS[(seed / 7) as usize % 4];
        }
    );
    result_test!(
        keyboard_popup_move_down_from_bottom_row_boundary,
        0x001c_bce8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_move_down_from_bottom_row_a,
        120,
        |c, seed| {
            let keys = [0x4c, 0x4b, 0x4d, 0x46, 0x53, 0x4a];
            set(c, f::KEY, keys[seed as usize % 6]);
            c.g[A1][0] = STEPS[(seed / 6) as usize % 4];
            // Keys 0, 0x17 and 0x13 (the targets) are enabled or not per seed.
            for key in [0, 0x17, 0x13] {
                let word = (seed / 3 + key) & 1;
                set(c, f::LOWER + 4 * key, word);
                set(c, f::UPPER + 4 * key, word);
            }
        }
    );
    result_test!(
        keyboard_popup_move_up_from_digit_row_boundary,
        0x001c_bdb0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_move_up_from_digit_row_a,
        224,
        |c, seed| {
            let keys = [
                0x10, 0x11, 0x12, 0x13, 0xf, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x14, 0x1b, 0xe, 0x15,
            ];
            set(c, f::KEY, keys[seed as usize % 14]);
            c.g[A1][0] = STEPS[(seed / 14) as usize % 4];
            let word = (seed / 56) & 1;
            set(c, f::LOWER, word);
            set(c, f::UPPER, word);
        }
    );
    result_test!(
        keyboard_popup_move_up_from_bottom_row_boundary,
        0x001c_bf20,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_move_up_from_bottom_row_a,
        100,
        |c, seed| {
            let keys = [0x4c, 0x4f, 0x4d, 0x46, 0x50];
            set(c, f::KEY, keys[seed as usize % 5]);
            c.g[A1][0] = STEPS[(seed / 5) as usize % 4];
            let word = (seed / 20) & 1;
            set(c, f::LOWER + 4 * 0x42, word);
            set(c, f::UPPER + 4 * 0x42, word);
        }
    );
    result_test!(
        keyboard_popup_move_down_from_row4_boundary,
        0x001c_bfc0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_move_down_from_row4_a,
        140,
        |c, seed| {
            let keys = [0x39, 0x3a, 0x41, 0x42, 0x38, 0x43, 0x45];
            set(c, f::KEY, keys[seed as usize % 7]);
            c.g[A1][0] = STEPS[(seed / 7) as usize % 4];
        }
    );
    unit_test!(
        keyboard_popup_find_enabled_in_column_from_top_boundary,
        0x001c_c090,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_find_enabled_in_column_from_top_a,
        56,
        |c, seed| {
            set(c, f::KEY, 0x38 + seed % 14);
        }
    );
    unit_test!(
        keyboard_popup_find_enabled_in_column_from_bottom_boundary,
        0x001c_c0e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_find_enabled_in_column_from_bottom_a,
        112,
        |c, seed| {
            set(c, f::KEY, seed % 14);
            // -1 (whole register), or an explicit start (also with a noncanonical high half).
            c.g[A1][0] = match seed % 4 {
                0 | 1 => u64::MAX,
                2 => (0x38 + seed % 14) as u64,
                _ => 0x1_0000_0000 | (0x38 + seed % 14) as u64,
            };
        }
    );
    unit_test!(
        keyboard_popup_step_up_to_enabled_key_boundary,
        0x001c_c140,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_step_up_to_enabled_key_a,
        56,
        |c, seed| {
            set(c, f::KEY, 0x2a + seed % 0x2a);
        }
    );
    unit_test!(
        keyboard_popup_step_down_to_enabled_key_boundary,
        0x001c_c190,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_step_down_to_enabled_key_a,
        56,
        |c, seed| {
            set(c, f::KEY, seed % 0x46);
        }
    );

    // Key presses and text editing. Branches: every special key (backspace at the end / inside the
    // text / at the start, caps, shift, clear, cursor left / right at the window edge, accept with
    // and without close, space, cancel, the ten quick keys, the no-op keys, any other key), a
    // disabled key, the refresh flag, a pending accept (the recursion), the shift reset, the
    // delete / accept key states and the redo tint.
    unit_test!(
        keyboard_popup_press_key_boundary,
        0x001c_c1e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_press_key_a,
        2760,
        |c, seed| {
            type_inside_text(c, seed);
            let keys = [
                27, 42, 56, 70, 76, 83, 55, 75, 0, 4, 9, 13, 28, 69, 79, 5, 0x1d, 0x20, 0x37, 0x46,
                12, 0x2b, 0x38,
            ];
            let key = keys[seed as usize % 23];
            set(c, f::KEY, key);
            c.g[A1][0] = [0, 0, 0, 1][(seed / 23) as usize % 4];
            let word = if seed % 7 == 3 { 0 } else { 1 };
            set(c, f::LOWER + 4 * key, word);
            set(c, f::UPPER + 4 * key, word);
        }
    );
    unit_test!(
        keyboard_popup_insert_char_boundary,
        0x001c_c620,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_insert_char_a,
        96,
        |c, seed| {
            c.g[A1][0] = [
                0x41,
                0x7a,
                0x20,
                0x1f,
                0xffff_ffff_ffff_ffe1,
                0x1_0000_0041,
                0x1ff,
                0,
            ][seed as usize % 8];
            if seed % 4 == 1 {
                // The cursor on the last place before the limit, at the end of the text.
                let max = get(c, f::MAX_LENGTH);
                let cursor = max.saturating_sub(1);
                put_bytes(c, THIS + f::TEXT, &vec![b'a'; cursor as usize]);
                c.bus.write8(THIS + f::TEXT + cursor, 0);
                set(c, f::CURSOR, cursor);
            }
        }
    );
    result_test!(
        keyboard_popup_handle_key_char_boundary,
        0x001c_c6e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_handle_key_char_a,
        150,
        |c, seed| {
            c.g[A1][0] = [
                0x60,
                0x41,
                0x61,
                0x40,
                0x20,
                0x2a,
                0x7e,
                0x7f,
                0xffff_ffff_ffff_ffe1,
                0x1_0000_0041,
                0x30,
                0x2f,
                0x5c,
                0,
                0x7b,
            ][seed as usize % 15];
            let word = if seed % 5 == 2 { 0 } else { 1 };
            for key in 0..KEY_COUNT {
                if key % 3 == seed % 3 {
                    set(c, f::LOWER + 4 * key, word);
                    set(c, f::UPPER + 4 * key, word);
                }
            }
        }
    );
    unit_test!(
        keyboard_popup_type_current_key_boundary,
        0x001c_c7c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_type_current_key_a,
        120,
        |_c, _seed| {}
    );
    unit_test!(
        keyboard_popup_refresh_entry_text_boundary,
        0x001c_c848,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_refresh_entry_text_a,
        96,
        |c, seed| {
            c.g[A1][0] = STEPS[seed as usize % 4];
        }
    );
    unit_test!(
        keyboard_popup_update_scroll_window_boundary,
        0x001c_c8d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_update_scroll_window_a,
        192,
        |c, seed| {
            c.g[A1][0] = STEPS[seed as usize % 4];
        }
    );
    unit_test!(
        keyboard_popup_update_cursor_boundary,
        0x001c_cc30,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_update_cursor_a,
        192,
        |_c, _seed| {}
    );
    unit_test!(
        keyboard_popup_mask_text_boundary,
        0x001c_ce98,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_mask_text_a,
        96,
        |c, seed| {
            let text =
                [THIS + f::TEXT, THIS + f::WINDOW, THIS + f::MASKED_WINDOW][seed as usize % 3];
            c.g[A1][0] = wide(text, seed);
        }
    );
    unit_test!(
        keyboard_popup_set_static_wide_text_boundary,
        0x001c_cf70,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_set_static_wide_text_a,
        96,
        |c, seed| {
            c.g[A1][0] = wide(WIDE, seed);
        }
    );
    unit_test!(
        keyboard_popup_set_static_text_id_boundary,
        0x001c_d020,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_set_static_text_id_a,
        60,
        |c, seed| {
            c.g[A1][0] = [0, 1, 0x1234, 0x1_0000_0000, u64::MAX][seed as usize % 5];
        }
    );
    unit_test!(
        keyboard_popup_set_min_length_boundary,
        0x001c_d0b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_set_min_length_a,
        40,
        |c, seed| {
            c.g[A1][0] = [
                i64::MIN as u64,
                u64::MAX,
                0,
                1,
                63,
                64,
                0x1000_0000_0000_0000,
                0xffff_ffff_0000_003f,
                100,
                0x7fff_ffff,
            ][seed as usize % 10];
        }
    );
    result_test!(
        keyboard_popup_get_key_widget_name_boundary,
        0x001c_d0d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_get_key_widget_name_a,
        300,
        |c, seed| {
            // Every key, then four keys past the tables; unshifted, shifted and a shift word whose
            // low half is zero.
            c.g[A1][0] = (seed % 100) as u64;
            c.g[A2][0] = wide(OUT, seed);
            c.g[A3][0] = [0, 1, 0x1_0000_0000][(seed / 100) as usize % 3];
        }
    );
    unit_test!(
        keyboard_popup_on_activate_boundary,
        0x001c_d2f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_on_activate_a,
        96,
        |c, seed| {
            let max = get(c, f::MAX_LENGTH);
            if seed % 3 == 0 {
                set(c, f::CURSOR, max);
            }
            if get(c, f::CURSOR) == max {
                // The cursor on the limit steps back; the window start stays left of it (a start
                // right of the cursor would give the real `strncpy` a negative count).
                let start = get(c, f::START).min(max.saturating_sub(1));
                set(c, f::START, start);
            }
            c.g[A1][0] = STEPS[seed as usize % 4];
        }
    );
    result_test!(
        keyboard_popup_transition_in_boundary,
        0x001c_d348,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_transition_in_a,
        96,
        |c, seed| {
            c.g[A1][0] = STEPS[seed as usize % 4];
        }
    );
    unit_test!(
        keyboard_popup_refresh_keys_boundary,
        0x001c_d708,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_refresh_keys_a,
        72,
        |_c, _seed| {}
    );
    unit_test!(
        keyboard_popup_set_special_key_label_boundary,
        0x001c_d9a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_set_special_key_label_a,
        200,
        |c, seed| {
            c.g[A1][0] = if seed % 7 == 0 {
                0
            } else {
                wide(widget(seed), seed)
            };
            c.g[A2][0] =
                [(seed % 90) as u64, 0x1_0000_0000 | (seed % 90) as u64][(seed / 90) as usize % 2];
        }
    );
    result_test!(
        keyboard_popup_handle_input_boundary,
        0x001c_db98,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_handle_input_a,
        4480,
        |c, seed| {
            type_inside_text(c, seed);
            let bits = fakes::mix(u64::from(seed) ^ 0x1cdb98);
            if bits.is_multiple_of(3) {
                // The keys the typed control codes jump to, disabled.
                for key in [0, 0xe, 0x1c, 0x2a, 0x38] {
                    set(c, f::LOWER + 4 * key, 0);
                    set(c, f::UPPER + 4 * key, 0);
                }
            }
            c.bus.write32(APP + 0x84, [0, 5][(bits >> 8) as usize % 2]);
            c.g[A1][0] = wide(INPUT, seed);
        }
    );
    unit_test!(
        keyboard_popup_build_keys_boundary,
        0x001c_e2a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_build_keys_a,
        48,
        |_c, _seed| {}
    );
    unit_test!(
        keyboard_popup_apply_font_scale_boundary,
        0x001c_e4c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_apply_font_scale_a,
        48,
        |c, seed| {
            c.g[A1][0] = wide(widget(seed), seed);
        }
    );
    unit_test!(
        keyboard_popup_ensure_cursor_on_enabled_key_boundary,
        0x001c_e520,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_ensure_cursor_on_enabled_key_a,
        96,
        |c, seed| {
            // A disabled key under the cursor on most seeds, so the mover runs.
            let key = get(c, f::KEY);
            if seed % 4 != 0 {
                set(c, f::LOWER + 4 * key, 0);
                set(c, f::UPPER + 4 * key, 0);
            }
        }
    );
    result_test!(
        keyboard_popup_is_key_enabled_boundary,
        0x001c_e560,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_is_key_enabled_a,
        192,
        |c, seed| {
            let key = (seed / 6) % 84;
            c.g[A1][0] = match seed % 6 {
                0..=2 => key as u64,
                3 => 0xffff_fff0,
                4 => 0x1_0000_0000 | key as u64,
                _ => 0xf + (key % 12) as u64,
            };
            // No out pointer, a separate word, or a word of the key's own tables (the store
            // before the read decides the answer then).
            c.g[A2][0] = match (seed / 3) % 4 {
                0 => 0,
                1 => wide(OUT, seed),
                2 => wide(THIS + f::UPPER + 4 * (key & 0x7f), seed),
                _ => wide(THIS + f::LOWER + 4 * (key & 0x7f), seed),
            };
        }
    );
    unit_test!(
        keyboard_popup_append_quick_message_boundary,
        0x001c_e5e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_append_quick_message_a,
        96,
        |c, seed| {
            c.g[A1][0] =
                [(seed % 10) as u64, 0x1_0000_0000 | (seed % 10) as u64][(seed / 10) as usize % 2];
        }
    );
    result_test!(
        keyboard_popup_ctor_2_boundary,
        0x001d_e288,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_ctor_2_a,
        24,
        |_c, _seed| {}
    );
    result_test!(
        keyboard_popup_transition_out_boundary,
        0x001d_e2d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_transition_out_a,
        8,
        |_c, _seed| {}
    );
    result_test!(
        keyboard_popup_get_text_length_boundary,
        0x001d_e2e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_get_text_length_a,
        48,
        |_c, _seed| {}
    );
    unit_test!(
        keyboard_popup_set_key_4b_enabled_boundary,
        0x001d_e350,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_set_key_4b_enabled_a,
        40,
        |c, seed| {
            c.g[A1][0] = [0, 1, 2, 0x1_0000_0000, u64::MAX][seed as usize % 5];
        }
    );
    unit_test!(
        keyboard_popup_set_key_1c_enabled_boundary,
        0x001d_e378,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_set_key_1c_enabled_a,
        40,
        |c, seed| {
            c.g[A1][0] = [0, 1, 2, 0x1_0000_0000, u64::MAX][seed as usize % 5];
        }
    );
    unit_test!(
        keyboard_popup_set_key_45_enabled_boundary,
        0x001d_e3a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_set_key_45_enabled_a,
        40,
        |c, seed| {
            c.g[A1][0] = [0, 1, 2, 0x1_0000_0000, u64::MAX][seed as usize % 5];
        }
    );
    unit_test!(
        keyboard_popup_set_key_4f_enabled_boundary,
        0x001d_e3c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_set_key_4f_enabled_a,
        40,
        |c, seed| {
            c.g[A1][0] = [0, 1, 2, 0x1_0000_0000, u64::MAX][seed as usize % 5];
        }
    );
    unit_test!(
        keyboard_popup_set_key_29_enabled_boundary,
        0x001d_e3f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_set_key_29_enabled_a,
        40,
        |c, seed| {
            c.g[A1][0] = [0, 1, 2, 0x1_0000_0000, u64::MAX][seed as usize % 5];
        }
    );
    unit_test!(
        keyboard_popup_set_key_42_enabled_boundary,
        0x001d_e418,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_popup_set_key_42_enabled_a,
        40,
        |c, seed| {
            c.g[A1][0] = [0, 1, 2, 0x1_0000_0000, u64::MAX][seed as usize % 5];
        }
    );
}
