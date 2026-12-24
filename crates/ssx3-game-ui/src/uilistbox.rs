//! `uilistbox` (user interface), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uilistbox-1`): the UI list-box clear/accessors/find/selection/item-text items
//! and the menu load, navigation-button and focus bodies of `src/ui/uilistbox.cpp`.
//!
//! The list box, its entries and the menu stay in guest RAM at their real layouts, reached
//! through the named offsets below: the flags/list header at `+0x74`, entries at `+0x9c` with
//! stride `0x14` (wide string `+0x9c`, text `+0xa0`, data `+0xa4`, capacity byte `+0xa8`), the
//! item count at `+0x318` and stored selection/pending index at `+0x319`/`+0xa4`, the vtable at
//! `+0x8`, flags at `+0x14`, screen at `+0x5c` (owner at screen`+0xd0`), current item at `+0xa0`,
//! menu count/visible bytes at `+0x96`/`+0x97` and navigation-button bytes at `+0x91..+0x94`.
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (`a0`..`a3`), forwarding every live lane the old body leaves set
//! (same-unit calls included: `UIMenu_SetNavButtons`, `UIMenu_SetSelection`,
//! `UIMenu_FindFirstSelectable`, `UIMenu_SetFocus`'s item and owner virtual slots), so the call
//! logs match the generated bodies'. The two loops keep their event back-edge checks
//! (`0x0039_a6c0`, `0x0039_a778`).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, event back-edge delivery
//! timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an event
//! due), and the incidental `v0` values of void leaves. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, VSlot, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const STRLEN: u32 = 0x0041_6810;
const OPERATOR_NEW_FUI: u32 = 0x0031_7e30;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const UI_ASCII_TO_WIDE: u32 = 0x0039_7ad8;
const USTR_LENGTH: u32 = 0x003d_bca0;
const USTR_COPY: u32 = 0x003d_be20;
const UI_OBJECT_LOAD: u32 = 0x0039_fe00;
const UI_LIST_COUNT: u32 = 0x0039_79c0;
const UI_MENU_SET_NAV_BUTTONS: u32 = 0x0039_ab00;
const UI_MENU_SET_SELECTION: u32 = 0x0039_b960;
const UI_MENU_FIND_FIRST_SELECTABLE: u32 = 0x0039_b7b0;
const UI_OBJECT_GET_EVENT_THREAD: u32 = 0x0039_ff78;
const UI_SCREEN_START_THREAD: u32 = 0x0039_c870;

// --- Object layouts and field offsets. ---------------------------------------------------------

const VTABLE_PTR: u32 = 0x08;
const OBJECT_FLAGS: u32 = 0x14;
const OBJECT_SCREEN: u32 = 0x5c;
const SCREEN_OWNER: u32 = 0xd0;

/// List-box flags word, also the UIList header embedded in a menu.
const LIST_FLAGS: u32 = 0x74;
const LIST_OWNED: u64 = 0x10;
const LIST_COUNT: u32 = 0x318;
const LIST_SELECTED: u32 = 0x319;

/// Entry stride and fields relative to the box base (entry index * 0x14 + field).
const ENTRY_STRIDE: u32 = 0x14;
const ENTRY_STR: u32 = 0x9c;
const ENTRY_TEXT: u32 = 0xa0;
const ENTRY_DATA: u32 = 0xa4;
const ENTRY_CAPACITY: u32 = 0xa8;
const LIST_ITEM_FLAGS: u32 = 0x14;

/// Menu fields.
const MENU_NAV_BUTTONS: u32 = 0x91;
const MENU_COUNT: u32 = 0x96;
const MENU_VISIBLE: u32 = 0x97;
const MENU_CURRENT_ITEM: u32 = 0xa0;
const MENU_PENDING: u32 = 0xa4;

/// Allocation tags and flags.
const TAG_LIST_ITEM_TEXT: u32 = 0x0049_3df0;
const TAG_LIST_ADD_ASCII: u32 = 0x0049_3dd0;
const TAG_LIST_ADD_WIDE: u32 = 0x0049_3dc0;
const ALLOC_FLAGS: u32 = 0x100;

/// Vtable slot byte offsets (`{ i16 delta; i16; u32 fn }`).
const SLOT_SET_FOCUS: u32 = 0x38;
const SLOT_UPDATE_NOTIFY: u32 = 0x98;

/// Event back-edge loop heads.
const CLEAR_LOOP_HEAD: u32 = 0x0039_a6c0;
const FIND_ITEM_LOOP_HEAD: u32 = 0x0039_a778;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call `target` with up to eight argument lanes (zero-filling the rest).
fn call_args(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    assert!(args.len() <= 8);
    let mut regs = [0u64; 8];
    regs[..args.len()].copy_from_slice(args);
    call_full(c, target, regs)
}

// --- UIListBox_Clear (0x0039a670). -------------------------------------------------------------

/// `void UIListBox_Clear(UIListBox* box)` (0x39a670): empty the list. If bit 0x10 of `+0x74` is
/// set the single owned block at `+0x9c` is freed when non-null; otherwise every non-null entry
/// data pointer (`+0x9c + 0x14*i`) is freed. Then the count (`+0x318`) and selection (`+0x319`)
/// are zeroed.
pub fn ui_list_box_clear(c: &mut Cpu, this: u64) -> R<()> {
    let me = this as u32;
    if c.lw(me.wrapping_add(LIST_FLAGS)) & LIST_OWNED != 0 {
        let block = c.lw(me.wrapping_add(ENTRY_STR));
        if block != 0 {
            call_args(c, EA_MEM_FREE, &[block])?;
        }
        c.sb(me.wrapping_add(LIST_COUNT), 0);
    } else {
        let count = c.lbu(me.wrapping_add(LIST_COUNT));
        if count != 0 {
            let mut i: u64 = 0;
            let mut slot = sx(me.wrapping_add(ENTRY_STR));
            loop {
                let data = c.lw(slot as u32);
                if data != 0 {
                    call_args(c, EA_MEM_FREE, &[data])?;
                }
                let count_now = c.lbu(me.wrapping_add(LIST_COUNT));
                i = sx((i as u32).wrapping_add(1));
                let more = (i as i64) < (count_now as i64);
                slot = sx((slot as u32).wrapping_add(ENTRY_STRIDE));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, CLEAR_LOOP_HEAD);
                }
            }
        }
        c.sb(me.wrapping_add(LIST_COUNT), 0);
    }
    c.sb(me.wrapping_add(LIST_SELECTED), 0);
    Ok(())
}

// --- UIListBox_GetSelectedData / GetSelectedValue (0x0039a708 / 0x0039a738). -------------------

fn selected_word(c: &mut Cpu, this: u64, field: u32) -> u64 {
    let me = this as u32;
    let selected = c.lbu(me.wrapping_add(LIST_SELECTED));
    let count = c.lbu(me.wrapping_add(LIST_COUNT));
    if selected < count {
        let entry = me.wrapping_add((selected as u32).wrapping_mul(ENTRY_STRIDE));
        c.lw(entry.wrapping_add(field))
    } else {
        0
    }
}

/// `void* UIListBox_GetSelectedData(UIListBox* box)` (0x39a708): the selected entry's text
/// pointer (`+0xa0`), or 0 when the stored selection is not below the count.
pub fn uilistbox_get_selected_data(c: &mut Cpu, this: u64) -> u64 {
    selected_word(c, this, ENTRY_TEXT)
}

/// `int UIListBox_GetSelectedValue(UIListBox* box)` (0x39a738): the selected entry's data word
/// (`+0xa4`), or 0 when the stored selection is not below the count.
pub fn uilistbox_get_selected_value(c: &mut Cpu, this: u64) -> u64 {
    selected_word(c, this, ENTRY_DATA)
}

// --- UIListBox_FindItemByValue (0x0039a768). ---------------------------------------------------

/// `bool UIListBox_FindItemByValue(UIListBox* self, int key, u8* out)` (0x39a768): index of the
/// first entry whose whole 64-bit sign-extended `+0xa4` word equals `key`; stores the index byte
/// at `out` and returns 1, else returns 0.
pub fn ui_list_box_find_item_by_value(c: &mut Cpu, this: u64, key: u64, out: u64) -> u64 {
    match ui_list_box_find_item_by_value_value(c, this, key) {
        Some(index) => {
            c.sb(out as u32, index);
            1
        }
        None => 0,
    }
}

/// The owned result of `UIListBox_FindItemByValue`: the index of the first entry whose `+0xa4`
/// word equals `key` (the value the old body stores at `out`), `None` when there is none (the old
/// body then leaves `out` untouched). Typed callers use this and keep the index in Rust.
pub fn ui_list_box_find_item_by_value_value(c: &mut Cpu, this: u64, key: u64) -> Option<u64> {
    let me = this as u32;
    let count = c.lbu(me.wrapping_add(LIST_COUNT));
    if count == 0 {
        return None;
    }
    let mut i: u64 = 0;
    let mut slot = sx(me.wrapping_add(ENTRY_DATA));
    loop {
        if c.lw(slot as u32) == key {
            return Some(i);
        }
        let count_now = c.lbu(me.wrapping_add(LIST_COUNT));
        i = sx((i as u32).wrapping_add(1));
        let more = (i as i64) < (count_now as i64);
        slot = sx((slot as u32).wrapping_add(ENTRY_STRIDE));
        if !more {
            return None;
        }
        if event_due(c) {
            deliver_event_here(c, FIND_ITEM_LOOP_HEAD);
        }
    }
}

// --- UIListBox_SetSelection (0x0039a7a8). ------------------------------------------------------

/// `void UIListBox_SetSelection(UIListBox* box, int index)` (0x39a7a8): store the low byte of
/// `index` at `+0x319` when it is below the count byte at `+0x318`.
pub fn uilistbox_set_selection(c: &mut Cpu, this: u64, index: u64) {
    let me = this as u32;
    let v = index & 0xff;
    let count = c.lbu(me.wrapping_add(LIST_COUNT));
    if v < count {
        c.sb(me.wrapping_add(LIST_SELECTED), v);
    }
}

// --- UIListBox_SetItemText (0x0039a7f0). -------------------------------------------------------

/// `void UIListBox_SetItemText(UIListBox* box, int index, const char* text, int data)`
/// (0x39a7f0): resize/reuse the entry's wide buffer using the signed `+0xa8` capacity byte
/// (`len + 1 < cap` frees the old buffer and allocates a new one; otherwise an existing buffer
/// is reused, and a null one is allocated), convert `text` into it with `UI_AsciiToWide`, then
/// store `{wide, text, data}` at `+0x9c`/`+0xa0`/`+0xa4`.
pub fn ui_list_box_set_item_text(
    c: &mut Cpu,
    this: u64,
    index: u64,
    text: u64,
    data: u64,
) -> R<()> {
    let me = this as u32;
    let idx = index & 0xff;
    let len = call_args(c, STRLEN, &[text])?;
    let len_plus_one = sx((len as u32).wrapping_add(1));
    let entry = me.wrapping_add((idx as u32).wrapping_mul(ENTRY_STRIDE));
    let existing = c.lw(entry.wrapping_add(ENTRY_STR));
    let wide = if existing != 0 {
        let cap = c.lb(entry.wrapping_add(ENTRY_CAPACITY));
        if (len_plus_one as i64) < (cap as i64) {
            call_args(c, EA_MEM_FREE, &[existing])?;
            let size = sx((len_plus_one as u32).wrapping_shl(1));
            call_args(
                c,
                OPERATOR_NEW_FUI,
                &[size, sx(TAG_LIST_ITEM_TEXT), ALLOC_FLAGS as u64, 0],
            )?
        } else {
            existing
        }
    } else {
        let size = sx((len_plus_one as u32).wrapping_shl(1));
        call_args(
            c,
            OPERATOR_NEW_FUI,
            &[size, sx(TAG_LIST_ITEM_TEXT), ALLOC_FLAGS as u64, 0],
        )?
    };
    call_args(c, UI_ASCII_TO_WIDE, &[wide, text])?;
    c.sw(entry.wrapping_add(ENTRY_STR), wide);
    c.sw(entry.wrapping_add(ENTRY_TEXT), text);
    c.sw(entry.wrapping_add(ENTRY_DATA), data);
    Ok(())
}

// --- UIListBox_SetMode (0x0039a8d8). -----------------------------------------------------------

/// `void UIListBox_SetMode(UIListBox* box, int count)` (0x39a8d8): store the count byte, clear
/// the stored selection, set bit 0x10 of the flags word, and call the screen owner's vtable
/// slot 0x98 with `(box, 9)`.
pub fn uilistbox_set_mode(c: &mut Cpu, this: u64, count: u64) -> R<()> {
    let me = this as u32;
    c.sb(me.wrapping_add(LIST_COUNT), count);
    let flags = c.lw(me.wrapping_add(LIST_FLAGS));
    c.sb(me.wrapping_add(LIST_SELECTED), 0);
    c.sw(me.wrapping_add(LIST_FLAGS), flags | 0x10);
    let screen = c.lw(me.wrapping_add(OBJECT_SCREEN));
    let obj = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
    let vt = c.lw((obj as u32).wrapping_add(VTABLE_PTR));
    let slot = VSlot::read(c, vt, SLOT_UPDATE_NOTIFY);
    call_full(
        c,
        slot.func as u32,
        [slot.this(obj), this, 9, obj, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- UIMenu_Load (0x0039aac0). -----------------------------------------------------------------

/// `void UIMenu_Load(UIMenu* self, void* resource)` (0x39aac0): load the object, count the
/// entries of the embedded list at `+0x74`, store the count byte at both `+0x96` and `+0x97`,
/// then set the default (disabled) navigation buttons.
pub fn uimenu_load(c: &mut Cpu, this: u64, resource: u64) -> R<()> {
    let me = this as u32;
    call_args(c, UI_OBJECT_LOAD, &[this, resource])?;
    let count = call_args(c, UI_LIST_COUNT, &[sx(me.wrapping_add(LIST_FLAGS))])?;
    c.sb(me.wrapping_add(MENU_COUNT), count);
    c.sb(me.wrapping_add(MENU_VISIBLE), count);
    call_args(c, UI_MENU_SET_NAV_BUTTONS, &[this, 0])?;
    Ok(())
}

// --- UIMenu_SetNavButtons (0x0039ab00). --------------------------------------------------------

/// `void UIMenu_SetNavButtons(UIMenu* menu, int enabled)` (0x39ab00): store the four navigation
/// button indices at `+0x91..+0x94` (4..7 when the low byte of `enabled` is nonzero, else 0..3).
pub fn uimenu_set_nav_buttons(c: &mut Cpu, this: u64, enabled: u64) {
    let me = this as u32;
    let on = sx((enabled as u32).wrapping_shl(24)) != 0;
    let base = if on { 4u64 } else { 0u64 };
    c.sb(me.wrapping_add(MENU_NAV_BUTTONS), base);
    c.sb(me.wrapping_add(MENU_NAV_BUTTONS + 1), base + 1);
    c.sb(me.wrapping_add(MENU_NAV_BUTTONS + 2), base + 2);
    c.sb(me.wrapping_add(MENU_NAV_BUTTONS + 3), base + 3);
}

// --- UIMenu_SetFocus (0x0039a928). -------------------------------------------------------------

fn focus_selected(c: &mut Cpu, me: u32, selected: u64, on: bool) -> R<()> {
    let event_arg = if on { 0u64 } else { 1u64 };
    let ev = call_args(c, UI_OBJECT_GET_EVENT_THREAD, &[selected, event_arg])?;
    if ev != 0xffff {
        let sel = c.lw(me.wrapping_add(MENU_CURRENT_ITEM));
        let screen = c.lw((sel as u32).wrapping_add(OBJECT_SCREEN));
        if screen != 0 {
            call_args(c, UI_SCREEN_START_THREAD, &[screen, ev, 1])?;
        }
    }
    let sel = c.lw(me.wrapping_add(MENU_CURRENT_ITEM));
    let vt = c.lw((sel as u32).wrapping_add(VTABLE_PTR));
    let slot = VSlot::read(c, vt, SLOT_SET_FOCUS);
    let focus = if on { 1u64 } else { 0u64 };
    call_full(
        c,
        slot.func as u32,
        [slot.this(sel), focus, sel, 0, 0, 0, 0, 0],
    )?;
    let screen = c.lw(me.wrapping_add(OBJECT_SCREEN));
    let sel_after = c.lw(me.wrapping_add(MENU_CURRENT_ITEM));
    let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
    let vt = c.lw((owner as u32).wrapping_add(VTABLE_PTR));
    let slot = VSlot::read(c, vt, SLOT_UPDATE_NOTIFY);
    let phase = if on { 1u64 } else { 2u64 };
    call_full(
        c,
        slot.func as u32,
        [slot.this(owner), sel_after, phase, owner, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void UIMenu_SetFocus(UIMenu* self, bool on)` (0x39a928): update bit 4 of `+0x14`; when
/// focused, select the stored pending index if valid, else find the first selectable item and
/// select it, else focus the current item (skipping the item that already has flag bit 4) by
/// playing its keyframer event/screen and calling the item's slot 0x38 and the menu screen
/// owner's slot 0x98. When unfocused, do the event/screen and both slot calls with the
/// unfocused flags (0 and phase 2) when a current item exists.
pub fn ui_menu_set_focus(c: &mut Cpu, this: u64, on_arg: u64) -> R<()> {
    let me = this as u32;
    let on = on_arg != 0;
    let flags = c.lw(me.wrapping_add(OBJECT_FLAGS));
    let updated = (flags & !0x10) | (if on { 0x10 } else { 0 });
    c.sw(me.wrapping_add(OBJECT_FLAGS), updated);
    if on {
        let stored = c.lbu(me.wrapping_add(MENU_PENDING));
        if stored != 0xff {
            call_args(c, UI_MENU_SET_SELECTION, &[this, stored])?;
            return Ok(());
        }
        let cur = c.lw(me.wrapping_add(MENU_CURRENT_ITEM));
        if cur == 0 {
            let idx = call_args(c, UI_MENU_FIND_FIRST_SELECTABLE, &[this, 0])?;
            let sel = if (idx ^ 0xff) != 0 { idx } else { 0 };
            call_args(c, UI_MENU_SET_SELECTION, &[this, sel])?;
            return Ok(());
        }
        let item_flags = c.lw((cur as u32).wrapping_add(LIST_ITEM_FLAGS));
        let has_bit = (((item_flags as u32) as i32 >> 4) & 1) != 0;
        if !has_bit {
            focus_selected(c, me, cur, true)?;
        }
    } else {
        let cur = c.lw(me.wrapping_add(MENU_CURRENT_ITEM));
        if cur != 0 {
            focus_selected(c, me, cur, false)?;
        }
    }
    Ok(())
}

// --- UIListBox_AddItemAscii (0x0039a3f8). ------------------------------------------------------

/// `u8 UIListBox_AddItemAscii(UIListBox* list, const char* text, int data)` (0x39a3f8):
/// allocate `(strlen(text) + 1) * 2` bytes with tag `0x493dd0`, convert `text` into it with
/// `UI_AsciiToWide`, append `{wide, text, data}` at `+0x9c + 0x14*count`, bump the count byte and
/// return the old count.
pub fn ui_list_box_add_item_ascii(c: &mut Cpu, this: u64, text: u64, data: u64) -> R<u64> {
    let me = this as u32;
    let len = call_args(c, STRLEN, &[text])?;
    let len_plus_one = sx((len as u32).wrapping_add(1));
    let size = sx((len_plus_one as u32).wrapping_shl(1));
    let wide = call_args(
        c,
        OPERATOR_NEW_FUI,
        &[size, sx(TAG_LIST_ADD_ASCII), ALLOC_FLAGS as u64, 0],
    )?;
    call_args(c, UI_ASCII_TO_WIDE, &[wide, text])?;
    let count = c.lbu(me.wrapping_add(LIST_COUNT));
    let entry = me.wrapping_add((count as u32).wrapping_mul(ENTRY_STRIDE));
    c.sw(entry.wrapping_add(ENTRY_TEXT), text);
    let count = c.lbu(me.wrapping_add(LIST_COUNT));
    let entry = me.wrapping_add((count as u32).wrapping_mul(ENTRY_STRIDE));
    c.sw(entry.wrapping_add(ENTRY_STR), wide);
    let count = c.lbu(me.wrapping_add(LIST_COUNT));
    let entry = me.wrapping_add((count as u32).wrapping_mul(ENTRY_STRIDE));
    c.sw(entry.wrapping_add(ENTRY_DATA), data);
    let old_count = c.lbu(me.wrapping_add(LIST_COUNT));
    c.sb(me.wrapping_add(LIST_COUNT), sx(old_count as u32 + 1));
    Ok(old_count & 0xff)
}

// --- UIListBox_AddItemWide (0x0039a4b0). -------------------------------------------------------

/// `u8 UIListBox_AddItemWide(UIListBox* list, const u16* str, int data)` (0x39a4b0): allocate
/// `(USTR_length(str) + 1) * 2` bytes with tag `0x493dc0`, copy the wide string with
/// `USTR_copy`, append `{wide, 0, data}` at `+0x9c + 0x14*count`, bump the count byte and return
/// the old count.
pub fn ui_list_box_add_item_wide(c: &mut Cpu, this: u64, text: u64, data: u64) -> R<u64> {
    let me = this as u32;
    let len = call_args(c, USTR_LENGTH, &[text])?;
    let len_plus_one = sx((len as u32).wrapping_add(1));
    let size = sx((len_plus_one as u32).wrapping_shl(1));
    let wide = call_args(
        c,
        OPERATOR_NEW_FUI,
        &[size, sx(TAG_LIST_ADD_WIDE), ALLOC_FLAGS as u64, 0],
    )?;
    call_args(c, USTR_COPY, &[wide, text])?;
    let count = c.lbu(me.wrapping_add(LIST_COUNT));
    let entry = me.wrapping_add((count as u32).wrapping_mul(ENTRY_STRIDE));
    c.sw(entry.wrapping_add(ENTRY_TEXT), 0);
    let count = c.lbu(me.wrapping_add(LIST_COUNT));
    let entry = me.wrapping_add((count as u32).wrapping_mul(ENTRY_STRIDE));
    c.sw(entry.wrapping_add(ENTRY_STR), wide);
    let count = c.lbu(me.wrapping_add(LIST_COUNT));
    let entry = me.wrapping_add((count as u32).wrapping_mul(ENTRY_STRIDE));
    c.sw(entry.wrapping_add(ENTRY_DATA), data);
    let old_count = c.lbu(me.wrapping_add(LIST_COUNT));
    c.sb(me.wrapping_add(LIST_COUNT), sx(old_count as u32 + 1));
    Ok(old_count & 0xff)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ui_list_box_clear(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_box_clear(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_uilistbox_get_selected_data(c: &mut Cpu) {
    let v = uilistbox_get_selected_data(c, arg64(c, 0));
    c.g[V0][0] = v;
    let ra = c.g[RA][0];
    c.pc = ra as u32;
}

fn a_uilistbox_get_selected_value(c: &mut Cpu) {
    let v = uilistbox_get_selected_value(c, arg64(c, 0));
    c.g[V0][0] = v;
    let ra = c.g[RA][0];
    c.pc = ra as u32;
}

fn a_ui_list_box_find_item_by_value(c: &mut Cpu) {
    let v = ui_list_box_find_item_by_value(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    c.g[V0][0] = v;
    let ra = c.g[RA][0];
    c.pc = ra as u32;
}

fn a_uilistbox_set_selection(c: &mut Cpu) {
    uilistbox_set_selection(c, arg64(c, 0), arg64(c, 1));
    let ra = c.g[RA][0];
    c.pc = ra as u32;
}

fn a_ui_list_box_set_item_text(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_box_set_item_text(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_uilistbox_set_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uilistbox_set_mode(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_uimenu_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uimenu_load(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_uimenu_set_nav_buttons(c: &mut Cpu) {
    uimenu_set_nav_buttons(c, arg64(c, 0), arg64(c, 1));
    let ra = c.g[RA][0];
    c.pc = ra as u32;
}

fn a_ui_menu_set_focus(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_menu_set_focus(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_list_box_add_item_ascii(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_box_add_item_ascii(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_ui_list_box_add_item_wide(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_box_add_item_wide(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_a670, a_ui_list_box_clear, "UIListBox_Clear"),
    (
        0x0039_a708,
        a_uilistbox_get_selected_data,
        "UIListBox_GetSelectedData",
    ),
    (
        0x0039_a738,
        a_uilistbox_get_selected_value,
        "UIListBox_GetSelectedValue",
    ),
    (
        0x0039_a768,
        a_ui_list_box_find_item_by_value,
        "UIListBox_FindItemByValue",
    ),
    (
        0x0039_a7a8,
        a_uilistbox_set_selection,
        "UIListBox_SetSelection",
    ),
    (
        0x0039_a7f0,
        a_ui_list_box_set_item_text,
        "UIListBox_SetItemText",
    ),
    (0x0039_a8d8, a_uilistbox_set_mode, "UIListBox_SetMode"),
    (0x0039_aac0, a_uimenu_load, "UIMenu_Load"),
    (
        0x0039_ab00,
        a_uimenu_set_nav_buttons,
        "UIMenu_SetNavButtons",
    ),
    (0x0039_a928, a_ui_menu_set_focus, "UIMenu_SetFocus"),
    (
        0x0039_a3f8,
        a_ui_list_box_add_item_ascii,
        "UIListBox_AddItemAscii",
    ),
    (
        0x0039_a4b0,
        a_ui_list_box_add_item_wide,
        "UIListBox_AddItemWide",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uilistbox`).
    const GATE: u32 = DATA + 0x4040;
    const MAGIC: u32 = 0x5e28_0007;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_LEN: u32 = CFG;
    const CFG_COUNT: u32 = CFG + 0x10;
    const CFG_WIDE: u32 = CFG + 0x20;
    const CFG_FIND: u32 = CFG + 0x30;
    const CFG_EVENT: u32 = CFG + 0x40;
    const CFG_CTR: u32 = CFG + 0x50;
    const CFG_UNWIND: u32 = CFG + 0x54;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        let base = match seed % 5 {
            0 => 0i16,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            _ => i16::MIN,
        };
        if seed % 7 == 6 {
            (r.next_u32() as i16) & !3
        } else {
            base
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn maybe_unwind(c: &mut Cpu) -> Option<u32> {
        let n = c.bus.read32(CFG_CTR);
        c.bus.write32(CFG_CTR, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND) {
            c.g[V0][0] = 0xdead_beef_0000_0000 | n as u64;
            Some(n)
        } else {
            None
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = 0;
        };
        fake_strlen s15 OVERRIDE_00416810 f_00416810__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = c.bus.read64(CFG_LEN);
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = c.bus.read64(CFG_WIDE);
        };
        fake_ascii_to_wide s13 OVERRIDE_00397AD8 f_00397ad8__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = 0;
        };
        fake_ustr_length s14 OVERRIDE_003DBCA0 f_003dbca0__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = c.bus.read64(CFG_LEN);
        };
        fake_ustr_copy s14 OVERRIDE_003DBE20 f_003dbe20__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = 0;
        };
        fake_object_load s13 OVERRIDE_0039FE00 f_0039fe00__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = 0;
        };
        fake_list_count s13 OVERRIDE_003979C0 f_003979c0__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = c.bus.read64(CFG_COUNT);
        };
        fake_set_nav_buttons s13 OVERRIDE_0039AB00 f_0039ab00__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = 0;
        };
        fake_set_selection s13 OVERRIDE_0039B960 f_0039b960__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = 0;
        };
        fake_find_first s13 OVERRIDE_0039B7B0 f_0039b7b0__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = c.bus.read64(CFG_FIND);
        };
        fake_event_thread s13 OVERRIDE_0039FF78 f_0039ff78__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = c.bus.read64(CFG_EVENT);
        };
        fake_start_thread s13 OVERRIDE_0039C870 f_0039c870__generated |c| {
            if let Some(n) = maybe_unwind(c) {
                c.pc = 0xdead_0000 | (n << 4);
                return;
            }
            c.g[V0][0] = 0;
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..0x100u32 {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG_CTR, 0);
        put32(c, CFG_UNWIND, u32::MAX);
        put64(c, RESULT, 0);
        arm(c);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- UIListBox_Clear. ---------------------------------------------------------------------
    // Branches: owned block null/non-null/reported negative pointer; unowned count 0, loop with
    // null and non-null entries, count reloaded after each free, noncanonical pointer argument;
    // unwind at the 1st/2nd/3rd free call. Event back edge checked but not due at 60 Hz.

    fn setup_clear(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0039_a670);
        let list = F + 0x1000;
        fill(c, &mut r, list, 0x400 / 4);
        let scenario = seed % 8;
        let round = seed / 8;
        if matches!(round, 1 | 3 | 5) {
            put32(c, CFG_UNWIND, ((round - 1) / 2) as u32);
        }
        let flags = match scenario {
            0 | 1 => r.next_u32() | 0x10,
            _ => r.next_u32() & !0x10,
        };
        put32(c, list + LIST_FLAGS, flags);
        put8(c, list + LIST_SELECTED, r.next_u32() as u8);
        match scenario {
            0 => {
                put32(c, list + ENTRY_STR, 0);
                put8(c, list + LIST_COUNT, 0x7b);
            }
            1 => {
                put32(c, list + ENTRY_STR, F + 0x30000);
                put8(c, list + LIST_COUNT, 0x42);
            }
            2 => put8(c, list + LIST_COUNT, 0),
            3 => {
                put8(c, list + LIST_COUNT, 3);
                for i in 0..3u32 {
                    put32(c, list + ENTRY_STR + ENTRY_STRIDE * i, 0);
                }
            }
            4 => {
                put8(c, list + LIST_COUNT, 3);
                put32(c, list + ENTRY_STR, 0);
                put32(c, list + ENTRY_STR + ENTRY_STRIDE, F + 0x30100);
                put32(c, list + ENTRY_STR + 2 * ENTRY_STRIDE, 0);
            }
            5 => {
                put8(c, list + LIST_COUNT, 4);
                put32(c, list + ENTRY_STR, F + 0x30200);
                put32(c, list + ENTRY_STR + ENTRY_STRIDE, F + 0x30210);
                put32(c, list + ENTRY_STR + 2 * ENTRY_STRIDE, 0);
                put32(c, list + ENTRY_STR + 3 * ENTRY_STRIDE, F + 0x30220);
            }
            6 => {
                put8(c, list + LIST_COUNT, 1);
                put32(c, list + ENTRY_STR, 0x8000_1000);
            }
            _ => {
                put8(c, list + LIST_COUNT, 6);
                for i in 0..6u32 {
                    put32(c, list + ENTRY_STR + ENTRY_STRIDE * i, 0);
                }
            }
        }
        c.g[A0][0] = high_bits(&mut r, seed) | list as u64;
    }

    pair_void!(
        old_ui_list_box_clear,
        new_ui_list_box_clear,
        ssx3_ee::s13::f_0039a670__generated,
        a_ui_list_box_clear
    );

    #[test]
    fn ui_list_box_clear_boundary() {
        fakes::boundary(
            old_ui_list_box_clear,
            new_ui_list_box_clear,
            64,
            &|c, seed| {
                setup_clear(c, seed);
            },
        );
    }

    // --- UIListBox_GetSelectedData / GetSelectedValue. ----------------------------------------
    // Leaf: count 0, selected below/equal/above count, unsigned byte edges (255 vs 254/255),
    // sign-extended 32-bit return words, noncanonical self pointer.

    fn setup_selected(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let list = F + 0x1000;
        fill(c, &mut r, list, 0x1500 / 4);
        let (count, selected) = match seed % 10 {
            0 => (0u8, 5u8),
            1 => (8, 0),
            2 => (8, 7),
            3 => (8, 8),
            4 => (1, 0xff),
            5 => (255, 254),
            6 => (255, 255),
            7 => (2, 1),
            8 => (0xff, 0xfe),
            _ => (7, 3),
        };
        put8(c, list + LIST_COUNT, count);
        put8(c, list + LIST_SELECTED, selected);
        if seed % 10 == 1 {
            put32(c, list + ENTRY_TEXT, 0x8000_0001);
            put32(c, list + ENTRY_DATA, 0x8000_0002);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | list as u64;
        c.g[A1][0] = full64(&mut r);
    }

    pair!(
        old_uilistbox_get_selected_data,
        new_uilistbox_get_selected_data,
        ssx3_ee::s13::f_0039a708__generated,
        a_uilistbox_get_selected_data
    );

    #[test]
    fn uilistbox_get_selected_data_boundary() {
        fakes::boundary_mapped(
            old_uilistbox_get_selected_data,
            new_uilistbox_get_selected_data,
            48,
            &|c, seed| {
                setup_selected(c, seed, 0x0039_a708);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_uilistbox_get_selected_value,
        new_uilistbox_get_selected_value,
        ssx3_ee::s13::f_0039a738__generated,
        a_uilistbox_get_selected_value
    );

    #[test]
    fn uilistbox_get_selected_value_boundary() {
        fakes::boundary_mapped(
            old_uilistbox_get_selected_value,
            new_uilistbox_get_selected_value,
            48,
            &|c, seed| {
                setup_selected(c, seed, 0x0039_a738);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIListBox_FindItemByValue. -----------------------------------------------------------
    // Leaf: empty list; match at first/middle/last entry and at index 254 of 255; miss; whole
    // 64-bit key comparison (noncanonical high bits mismatch, sign-extended negative match,
    // positive key vs negative entry mismatch); out pointer with high bits.

    fn setup_find(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0039_a768);
        let list = F + 0x1000;
        let out = F + 0x3000;
        fill(c, &mut r, list, 0x1500 / 4);
        fill(c, &mut r, out, 0x20 / 4);
        let scenario = seed % 10;
        let (count, key) = match scenario {
            0 => (0u8, 0x1000u64),
            1 => (1, 0x1000),
            2 => (4, 0x1002),
            3 => (4, 0x1003),
            4 => (4, 0x9999),
            5 => (255, 0x1000 + 254),
            6 => (5, 0x0000_0001_0000_1000),
            7 => {
                put32(c, list + ENTRY_DATA + ENTRY_STRIDE, 0x8000_0001);
                (5, 0xffff_ffff_8000_0001)
            }
            8 => {
                put32(c, list + ENTRY_DATA + 2 * ENTRY_STRIDE, 0x8000_0001);
                (5, 0x0000_0000_8000_0001)
            }
            _ => (3, 0x1001),
        };
        put8(c, list + LIST_COUNT, count);
        let entries: u32 = if scenario == 5 { 255 } else { 5 };
        for i in 0..entries {
            put32(c, list + ENTRY_DATA + ENTRY_STRIDE * i as u32, 0x1000 + i);
        }
        if scenario == 7 {
            put32(c, list + ENTRY_DATA + ENTRY_STRIDE, 0x8000_0001);
        }
        if scenario == 8 {
            put32(c, list + ENTRY_DATA + 2 * ENTRY_STRIDE, 0x8000_0001);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | list as u64;
        c.g[A1][0] = key;
        c.g[A2][0] = if scenario == 9 {
            0x0000_0002_0000_0000u64 | out as u64
        } else {
            high_bits(&mut r, seed / 2) | out as u64
        };
    }

    pair!(
        old_ui_list_box_find_item_by_value,
        new_ui_list_box_find_item_by_value,
        ssx3_ee::s13::f_0039a768__generated,
        a_ui_list_box_find_item_by_value
    );

    #[test]
    fn ui_list_box_find_item_by_value_boundary() {
        fakes::boundary_mapped(
            old_ui_list_box_find_item_by_value,
            new_ui_list_box_find_item_by_value,
            48,
            &|c, seed| {
                setup_find(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIListBox_SetSelection. --------------------------------------------------------------
    // Leaf: index below/equal/above count; low-byte mask wrapping with high bits (0x100 -> 0,
    // 0xffffff07 -> 7); count 0/1/5/8/255; noncanonical self pointer.

    fn setup_set_selection(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0039_a7a8);
        let list = F + 0x1000;
        fill(c, &mut r, list, 0x340 / 4);
        let (count, index) = match seed % 12 {
            0 => (0u8, 0u64),
            1 => (1, 0),
            2 => (5, 4),
            3 => (5, 5),
            4 => (5, 6),
            5 => (255, 254),
            6 => (255, 255),
            7 => (255, 256),
            8 => (5, 0x0000_0000_0000_0007 | 0x1234_5600_0000_0000),
            9 => (10, 0xffff_ffff_ffff_ff07),
            10 => (1, 0x100),
            _ => (8, high_bits(&mut r, seed / 2) | 3),
        };
        put8(c, list + LIST_COUNT, count);
        c.g[A0][0] = high_bits(&mut r, seed) | list as u64;
        c.g[A1][0] = index;
    }

    pair_void!(
        old_uilistbox_set_selection,
        new_uilistbox_set_selection,
        ssx3_ee::s13::f_0039a7a8__generated,
        a_uilistbox_set_selection
    );

    #[test]
    fn uilistbox_set_selection_boundary() {
        fakes::boundary_mapped(
            old_uilistbox_set_selection,
            new_uilistbox_set_selection,
            48,
            &|c, seed| {
                setup_set_selection(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIListBox_SetItemText. ---------------------------------------------------------------
    // Branches: existing buffer null -> allocate; existing non-null with signed cap and signed
    // len+1 comparisons (true free+allocate, equal false reuse, negative cap reuse, negative
    // len+1 < positive/negative cap), index byte masking and entry 255, whole high bits in
    // text/wide pointers, len low-word truncation, sign-extended existing pointer, unwind at
    // each of strlen/free/operator_new/UI_AsciiToWide.

    fn setup_set_item_text(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0039_a7f0);
        let list = F + 0x4000;
        let text = F + 0x8000;
        let ptr = F + 0x26000;
        fill(c, &mut r, list, 0x2200 / 4);
        fill(c, &mut r, text, 0x100 / 4);
        let scenario = seed % 16;
        let round = seed / 16;
        if round > 0 {
            put32(c, CFG_UNWIND, round - 1);
        }
        let idx: u8 = match scenario {
            0 | 4 | 8 | 12 => 0,
            1 | 5 | 9 | 13 => 1,
            2 | 6 | 10 | 14 => 2,
            3 | 11 | 15 => 3,
            _ => 255,
        };
        let (existing, cap, len): (u32, u8, u64) = match scenario {
            0 => (0, 0, 3),
            1 => (ptr, 5, 2),
            2 => (ptr, 3, 2),
            3 => (ptr, 0x80, 2),
            4 => (ptr, 5, 0x7fff_ffff),
            5 => (ptr, 0xfe, 0xffff_fffe),
            6 => (ptr, 0xff, 0xffff_fffe),
            7 => (0, 0, 0xdead_beef_0000_0003),
            8 => (ptr, 0, 0xffff_fffe),
            9 => (0x8000_1000, 5, 1),
            10 => (0, 0, 0xffff_ffff),
            11 => (ptr, 10, 0x7fff_fffe),
            12 => (0, 0, 0x8000_0000),
            13 => (ptr, 1, 0xffff_ffff),
            14 => (0, 0, 0),
            _ => (ptr, 0x80, 0x8000_0000),
        };
        let entry = list.wrapping_add((idx as u32).wrapping_mul(ENTRY_STRIDE));
        put32(c, entry.wrapping_add(ENTRY_STR), existing);
        put8(c, entry.wrapping_add(ENTRY_CAPACITY), cap);
        put64(c, CFG_LEN, len);
        let wide = if seed % 2 == 0 {
            (F + 0x28000) as u64
        } else {
            0x0000_0007_f123_4560u64
        };
        put64(c, CFG_WIDE, wide);
        c.g[A0][0] = high_bits(&mut r, seed) | list as u64;
        c.g[A1][0] = if scenario == 7 {
            0x1234_5678_9abc_deffu64
        } else {
            high_bits(&mut r, seed / 2) | idx as u64
        };
        c.g[A2][0] = high_bits(&mut r, seed / 3) | text as u64;
        c.g[A3][0] = full64(&mut r);
    }

    pair_void!(
        old_ui_list_box_set_item_text,
        new_ui_list_box_set_item_text,
        ssx3_ee::s13::f_0039a7f0__generated,
        a_ui_list_box_set_item_text
    );

    #[test]
    fn ui_list_box_set_item_text_boundary() {
        fakes::boundary(
            old_ui_list_box_set_item_text,
            new_ui_list_box_set_item_text,
            80,
            &|c, seed| {
                setup_set_item_text(c, seed);
            },
        );
    }

    // --- UIListBox_SetMode. -------------------------------------------------------------------
    // Branches: flags word bit 4 already set/clear with other bits kept; count byte from arg low
    // byte with high bits ignored; stored selection cleared; signed vtable delta; whole self and
    // owner lanes in the slot-0x98 call.

    fn setup_set_mode(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0039_a8d8);
        let list = F + 0x1000;
        let owner = F + 0x1100;
        let obj = F + 0x1200;
        let vt = F + 0x1300;
        fill(c, &mut r, list, 0x340 / 4);
        fill(c, &mut r, owner, 0x40 / 4);
        fill(c, &mut r, obj, 0x40 / 4);
        fill(c, &mut r, vt, 0x100 / 4);
        let flags = (r.next_u32() & !0x10) | (if seed % 2 == 0 { 0x10 } else { 0 });
        put32(c, list + LIST_FLAGS, flags);
        put8(c, list + LIST_SELECTED, 0xff);
        put32(c, list + OBJECT_SCREEN, owner);
        put32(c, owner + SCREEN_OWNER, obj);
        put32(c, obj + VTABLE_PTR, vt);
        put16(c, vt + SLOT_UPDATE_NOTIFY, delta_for(seed, &mut r) as u16);
        put32(c, vt + SLOT_UPDATE_NOTIFY + 4, FAKE + 0x10 * (seed % 4));
        c.g[A0][0] = high_bits(&mut r, seed) | list as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | (seed % 7) as u64;
    }

    pair_void!(
        old_uilistbox_set_mode,
        new_uilistbox_set_mode,
        ssx3_ee::s13::f_0039a8d8__generated,
        a_uilistbox_set_mode
    );

    #[test]
    fn uilistbox_set_mode_boundary() {
        fakes::boundary(
            old_uilistbox_set_mode,
            new_uilistbox_set_mode,
            64,
            &|c, seed| {
                setup_set_mode(c, seed);
            },
        );
    }

    // --- UIMenu_Load. -------------------------------------------------------------------------
    // Branches: count result low byte stored at +0x96/+0x97 (0/1/0x80/0xff and high bits);
    // resource forwarded whole (including noncanonical and zero); self high bits passed to the
    // load and navbar calls, sign-extended list pointer to UIList_Count; unwind at each of the
    // three calls.

    fn setup_load(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0039_aac0);
        let me = F + 0x1000;
        let res = F + 0x2000;
        fill(c, &mut r, me, 0x400 / 4);
        fill(c, &mut r, res, 0x100 / 4);
        let scenario = seed % 8;
        let round = seed / 8;
        let unwind = match round {
            1 => 0,
            2 => 1,
            3 => 2,
            _ => u32::MAX,
        };
        put32(c, CFG_UNWIND, unwind);
        let count = match scenario {
            0 => 0u64,
            1 => 0x1234_5678_0000_00ff,
            2 => 0xffff_ffff_ffff_ff00,
            3 => full64(&mut r),
            4 => 0xdead_beef_0000_0005,
            5 => 0x80,
            6 => 0xffff_ffff_ffff_ffff,
            _ => 0x0000_0001_0000_0001,
        };
        put64(c, CFG_COUNT, count);
        let resource = if scenario == 3 {
            0
        } else {
            high_bits(&mut r, seed / 2) | res as u64
        };
        c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
        c.g[A1][0] = resource;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    pair_void!(
        old_uimenu_load,
        new_uimenu_load,
        ssx3_ee::s13::f_0039aac0__generated,
        a_uimenu_load
    );

    #[test]
    fn uimenu_load_boundary() {
        fakes::boundary(old_uimenu_load, new_uimenu_load, 48, &|c, seed| {
            setup_load(c, seed);
        });
    }

    // --- UIMenu_SetNavButtons. ----------------------------------------------------------------
    // Leaf: low byte zero/nonzero with high bits (0x100 -> disabled, 0xffffff00 -> disabled,
    // high-bit-only -> enabled), values 0x01/0x80/0xff; surrounding bytes preserved.

    fn setup_nav_buttons(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0039_ab00);
        let me = F + 0x1000;
        fill(c, &mut r, me, 0x100 / 4);
        let enabled = match seed % 8 {
            0 => 0u64,
            1 => 1,
            2 => 0x80,
            3 => 0xff,
            4 => 0x100,
            5 => 0xdead_beef_0000_0001,
            6 => 0xffff_ffff_ffff_ff00,
            _ => full64(&mut r),
        };
        c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
        c.g[A1][0] = enabled;
    }

    pair_void!(
        old_uimenu_set_nav_buttons,
        new_uimenu_set_nav_buttons,
        ssx3_ee::s13::f_0039ab00__generated,
        a_uimenu_set_nav_buttons
    );

    #[test]
    fn uimenu_set_nav_buttons_boundary() {
        fakes::boundary_mapped(
            old_uimenu_set_nav_buttons,
            new_uimenu_set_nav_buttons,
            48,
            &|c, seed| {
                setup_nav_buttons(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIMenu_SetFocus. ---------------------------------------------------------------------
    // Branches: on false with no current item; off with event 0xffff/real and item screen
    // null/present; on with stored index valid 3/0xfe; stored 0xff with current item flag bit 4
    // set/clear, events 0xffff/real, screen null/present; stored 0xff without current item and
    // FindFirst returning 5/0xff/high-bits-with-low-0xff; whole 64-bit on flags (1, high-only,
    // -1) and whole event compare (low 16 bits 0xffff but high bits set); signed deltas; unwind
    // at the first/second hooked call.

    fn setup_set_focus(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0039_a928);
        let me = F + 0x1000;
        let screen = F + 0x1200;
        let sel_a = F + 0x1400;
        let sel_b = F + 0x1600;
        let sel_screen = F + 0x1800;
        let owner = F + 0x1a00;
        let item_vt = F + 0x1c00;
        let owner_vt = F + 0x1e00;
        fill(c, &mut r, me, 0x200 / 4);
        fill(c, &mut r, screen, 0x100 / 4);
        fill(c, &mut r, sel_a, 0x80 / 4);
        fill(c, &mut r, sel_b, 0x80 / 4);
        fill(c, &mut r, sel_screen, 0x40 / 4);
        fill(c, &mut r, owner, 0x40 / 4);
        fill(c, &mut r, item_vt, 0x80 / 4);
        fill(c, &mut r, owner_vt, 0x100 / 4);
        let scenario = seed % 16;
        let round = seed / 16;
        let unwind = match round {
            1 | 4 => 0,
            2 | 5 => 1,
            _ => u32::MAX,
        };
        put32(c, CFG_UNWIND, unwind);
        put16(c, item_vt + SLOT_SET_FOCUS, delta_for(seed, &mut r) as u16);
        put32(c, item_vt + SLOT_SET_FOCUS + 4, FAKE + 0x10 * (seed % 4));
        put16(
            c,
            owner_vt + SLOT_UPDATE_NOTIFY,
            delta_for(seed + 2, &mut r) as u16,
        );
        put32(
            c,
            owner_vt + SLOT_UPDATE_NOTIFY + 4,
            FAKE + 0x10 * (4 + seed % 4),
        );
        put32(c, me + OBJECT_FLAGS, r.next_u32());
        put32(c, me + OBJECT_SCREEN, screen);
        put32(c, screen + SCREEN_OWNER, owner);
        put32(c, owner + VTABLE_PTR, owner_vt);
        put32(c, sel_a + VTABLE_PTR, item_vt);
        put32(c, sel_b + VTABLE_PTR, item_vt);
        let mut on_arg = 0u64;
        let mut stored = 0xffu8;
        let mut cur = 0u32;
        let mut item_bit4 = false;
        let mut sel_screen_ptr = 0u32;
        let mut event = 0xffffu64;
        let mut find = 0u64;
        match scenario {
            0 => {}
            1 => cur = sel_a,
            2 => {
                cur = sel_a;
                event = 0x1234;
            }
            3 => {
                cur = sel_a;
                event = 0x1234;
                sel_screen_ptr = sel_screen;
            }
            4 => {
                on_arg = 1;
                stored = 3;
            }
            5 => {
                on_arg = 1;
                cur = sel_a;
                item_bit4 = true;
            }
            6 => {
                on_arg = 1;
                cur = sel_a;
            }
            7 => {
                on_arg = 1;
                cur = sel_b;
                event = 0xabcd;
            }
            8 => {
                on_arg = 1;
                cur = sel_b;
                event = 0x1111;
                sel_screen_ptr = sel_screen;
            }
            9 => {
                on_arg = 1;
                find = 5;
            }
            10 => {
                on_arg = 1;
                find = 0xff;
            }
            11 => {
                on_arg = 1;
                stored = 0xfe;
            }
            12 => {
                on_arg = 0x0000_0001_0000_0000;
                cur = sel_a;
            }
            13 => {
                on_arg = 1;
                find = 0x1234_5600_0000_00ff;
            }
            14 => {
                on_arg = 0xffff_ffff_ffff_ffff;
                find = 0x0000_0000_0000_ffff;
            }
            _ => {
                cur = sel_a;
                event = 0xffff_ffff_0000_ffff;
                sel_screen_ptr = sel_screen;
            }
        }
        put8(c, me + MENU_PENDING, stored);
        put32(c, me + MENU_CURRENT_ITEM, cur);
        put32(
            c,
            sel_a + LIST_ITEM_FLAGS,
            (r.next_u32() & !0x10) | (if item_bit4 { 0x10 } else { 0 }),
        );
        put32(c, sel_b + LIST_ITEM_FLAGS, r.next_u32() & !0x10);
        put32(c, sel_a + OBJECT_SCREEN, sel_screen_ptr);
        put32(c, sel_b + OBJECT_SCREEN, sel_screen_ptr);
        put64(c, CFG_EVENT, event);
        put64(c, CFG_FIND, find);
        c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
        c.g[A1][0] = on_arg;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    pair_void!(
        old_ui_menu_set_focus,
        new_ui_menu_set_focus,
        ssx3_ee::s13::f_0039a928__generated,
        a_ui_menu_set_focus
    );

    #[test]
    fn ui_menu_set_focus_boundary() {
        fakes::boundary(
            old_ui_menu_set_focus,
            new_ui_menu_set_focus,
            96,
            &|c, seed| {
                setup_set_focus(c, seed);
            },
        );
    }

    // --- UIListBox_AddItemAscii / AddItemWide. ------------------------------------------------
    // Branches: count 0/1/2/5/31/254/255 (255 wraps the count byte to 0 and returns 255);
    // length low-word truncation and shift overflow (0, 1, 0x7fffffff, 0x80000000, 0xffffffff,
    // high bits); noncanonical text/wide/data pointers; unwind at each of the three calls.

    fn setup_add_item(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let list = F + 0x1000;
        let text = F + 0x5000;
        fill(c, &mut r, list, 0x2200 / 4);
        fill(c, &mut r, text, 0x100 / 4);
        let scenario = seed % 8;
        let round = seed / 8;
        let unwind = match round {
            2 => 0,
            3 => 1,
            4 => 2,
            _ => u32::MAX,
        };
        put32(c, CFG_UNWIND, unwind);
        let (count, len, wide) = match scenario {
            0 => (0u8, 0u64, (F + 0x30000) as u64),
            1 => (1, 3, (F + 0x30000) as u64),
            2 => (254, 2, 0x0000_0002_f000_1000u64),
            3 => (255, 0xdead_beef_0000_0003, 0x0000_0002_f000_1000u64),
            4 => (31, 1, (F + 0x30000) as u64),
            5 => (0, 0x7fff_ffff, (F + 0x30000) as u64),
            6 => (5, 0xffff_ffff, (F + 0x30000) as u64),
            _ => (2, 0x8000_0000, 0x0000_0003_e000_0000u64),
        };
        put8(c, list + LIST_COUNT, count);
        put64(c, CFG_LEN, len);
        put64(c, CFG_WIDE, wide);
        c.g[A0][0] = high_bits(&mut r, seed) | list as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | text as u64;
        c.g[A2][0] = if scenario % 2 == 0 {
            full64(&mut r)
        } else {
            high_bits(&mut r, seed / 3) | 0x1122_3344
        };
        c.g[A3][0] = full64(&mut r);
    }

    pair!(
        old_ui_list_box_add_item_ascii,
        new_ui_list_box_add_item_ascii,
        ssx3_ee::s13::f_0039a3f8__generated,
        a_ui_list_box_add_item_ascii
    );

    #[test]
    fn ui_list_box_add_item_ascii_boundary() {
        fakes::boundary(
            old_ui_list_box_add_item_ascii,
            new_ui_list_box_add_item_ascii,
            64,
            &|c, seed| {
                setup_add_item(c, seed, 0x0039_a3f8);
            },
        );
    }

    pair!(
        old_ui_list_box_add_item_wide,
        new_ui_list_box_add_item_wide,
        ssx3_ee::s13::f_0039a4b0__generated,
        a_ui_list_box_add_item_wide
    );

    #[test]
    fn ui_list_box_add_item_wide_boundary() {
        fakes::boundary(
            old_ui_list_box_add_item_wide,
            new_ui_list_box_add_item_wide,
            64,
            &|c, seed| {
                setup_add_item(c, seed, 0x0039_a4b0);
            },
        );
    }
}
