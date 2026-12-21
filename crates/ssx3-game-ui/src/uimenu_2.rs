//! `uimenu_2` (user interface), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uimenu-2`): the menu item selection/scroll/selectable-search bodies and the
//! pair input/load bodies of `src/ui/uimenu.cpp`.
//!
//! The UI objects stay in guest RAM at their real layouts, reached through the named offsets
//! below: the vtable pointer at `+0x8`, flags at `+0x14`, the screen at `+0x5c` (owner at
//! `+0xd0`), pair child B at `+0x7c`, the menu list at `+0x74`, the flags word at `+0x90`, the
//! current/count/visible/top bytes at `+0x95`/`+0x96`/`+0x97`/`+0x98`, the current item at
//! `+0xa0`, the pending index at `+0xa4`, and the input state data's sound listener at `+0x14`
//! (default listener `gp + 0x2968`). Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes, including the fifth argument
//! (`t0 = owner`) of the widget notify calls and the `a3 = owner` lane of the owner slot-0x98
//! calls. Virtual calls read the signed 16-bit delta and function pointer from the real tables
//! through `VSlot`.
//!
//! `UIMenu_FindLastSelectable` is dispatcher-shaped in the generated body: the typed loop keeps
//! the old resumable `0x50`-byte frame (`ra` at `+0`, `s3`/`s2`/`s1`/`s0` pairs) and accepts the
//! two event back-edge resume heads (`0x0039_b914` return and `0x0039_b8c8` scan).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers (apart from the resumable `FindLastSelectable` frame), stale argument registers for
//! callees that ignore them, event back-edge delivery timing (native code charges no cycles, so
//! the 60 Hz boundary fixtures never make an event due), and the `UIPair_Load` stale `t0`..`t3`
//! lanes (its callee `UIObject_Load` takes two arguments). Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, VSlot, JOB_RA};
use crate::events::back_edge_unwinds;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_LIST_GET_AT: u32 = 0x0039_7870;
const UI_MENU_SET_CURRENT_ITEM: u32 = 0x0039_ad38;
const UI_OBJECT_GET_STATE_DATA: u32 = 0x0039_ff50;
const UI_OBJECT_GET_EVENT_THREAD: u32 = 0x0039_ff78;
const UI_OBJECT_GET_USER_DATA: u32 = 0x003a_0318;
const UI_SCREEN_START_THREAD: u32 = 0x0039_c870;
const UI_SCREEN_REPLACE_THREAD: u32 = 0x0039_c820;
const UI_OBJECT_LOAD: u32 = 0x0039_fe00;

// --- Object layouts and field offsets. ---------------------------------------------------------

const VTABLE_PTR: u32 = 0x08;
const OBJECT_FLAGS: u32 = 0x14;
const OBJECT_SCREEN: u32 = 0x5c;
const SCREEN_OWNER: u32 = 0xd0;
const INPUT_VTABLE: u32 = 0x08;
const PAIR_CHILD_B: u32 = 0x7c;
const STATE_LISTENER: u32 = 0x14;
const GP_LISTENER: u32 = 0x2968;

/// Menu fields.
const MENU_LIST: u32 = 0x74;
const MENU_FLAGS_90: u32 = 0x90;
const MENU_CURRENT: u32 = 0x95;
const MENU_COUNT: u32 = 0x96;
const MENU_VISIBLE: u32 = 0x97;
const MENU_TOP: u32 = 0x98;
const MENU_CURRENT_ITEM: u32 = 0xa0;
const MENU_PENDING: u32 = 0xa4;

// Vtable slot byte offsets (`{ i16 delta; i16; u32 fn }`).
const SLOT_SET_FOCUS: u32 = 0x38;
const SLOT_INPUT_FOCUS: u32 = 0x20;
const SLOT_INPUT_PREV: u32 = 0x28;
const SLOT_INPUT_NEXT: u32 = 0x30;
const SLOT_LIST_INPUT: u32 = 0x78;
const SLOT_FOCUS_NOTIFY: u32 = 0x98;
const SLOT_NOTIFY: u32 = 0xa0;
const SLOT_FOCUS_MOVE: u32 = 0xa8;
const SLOT_LISTENER_NOTIFY: u32 = 0x10;

/// `UIMenu_FindLastSelectable` extent, resumable frame and event back-edge heads.
const FIND_LAST_ENTRY: u32 = 0x0039_b878;
const FIND_LAST_END: u32 = 0x0039_b95c;
const FIND_LAST_RETURN_HEAD: u32 = 0x0039_b914;
const FIND_LAST_LOOP_HEAD: u32 = 0x0039_b8c8;
const FIND_LAST_FRAME: u32 = 0x50;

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

/// Owner slot 0xa0 notify: `owner->vt[0xa0](owner + delta, menu, event, row, owner)`.
fn notify_owner(c: &mut Cpu, owner: u64, menu: u64, event: u64, row: u64) -> R<()> {
    let vt = c.lw((owner as u32).wrapping_add(VTABLE_PTR));
    let slot = VSlot::read(c, vt, SLOT_NOTIFY);
    call_full(
        c,
        slot.func as u32,
        [slot.this(owner), menu, event, row, owner, 0, 0, 0],
    )?;
    Ok(())
}

/// Owner slot 0x98 focus notify: `owner->vt[0x98](owner + delta, object, event, owner)`.
fn focus_notify(c: &mut Cpu, owner: u64, object: u64, event: u64) -> R<()> {
    let vt = c.lw((owner as u32).wrapping_add(VTABLE_PTR));
    let slot = VSlot::read(c, vt, SLOT_FOCUS_NOTIFY);
    call_full(
        c,
        slot.func as u32,
        [slot.this(owner), object, event, owner, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// Owner slot 0xa8 focus move: `owner->vt[0xa8](owner + delta, pair, direction, owner)`.
fn focus_move(c: &mut Cpu, owner: u64, object: u64, direction: u64) -> R<u64> {
    let vt = c.lw((owner as u32).wrapping_add(VTABLE_PTR));
    let slot = VSlot::read(c, vt, SLOT_FOCUS_MOVE);
    call_full(
        c,
        slot.func as u32,
        [slot.this(owner), object, direction, owner, 0, 0, 0, 0],
    )
}

/// Input virtual slot `off` with unary `(this = input + delta)`.
fn input_slot(c: &mut Cpu, input_full: u64, off: u32) -> R<u64> {
    let vt = c.lw((input_full as u32).wrapping_add(INPUT_VTABLE));
    let slot = VSlot::read(c, vt, off);
    call_full(
        c,
        slot.func as u32,
        [slot.this(input_full), 0, 0, 0, 0, 0, 0, 0],
    )
}

/// Sound listener slot at vtable `+0` slot 2 (`+0x10`), called with the sound/result word.
fn listener_notify(c: &mut Cpu, listener: u64, result: u64) -> R<()> {
    let vt = c.lw(listener as u32);
    let slot = VSlot::read(c, vt, SLOT_LISTENER_NOTIFY);
    call_full(
        c,
        slot.func as u32,
        [slot.this(listener), result, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// Child widget input slot 0x78, called with the input pointer.
fn child_input(c: &mut Cpu, child: u64, input_full: u64) -> R<u64> {
    let vt = c.lw((child as u32).wrapping_add(VTABLE_PTR));
    let slot = VSlot::read(c, vt, SLOT_LIST_INPUT);
    call_full(
        c,
        slot.func as u32,
        [slot.this(child), input_full, 0, 0, 0, 0, 0, 0],
    )
}

// --- UIMenu_SetCurrentItem (0x0039ad38). -------------------------------------------------------

/// `void UIMenu_SetCurrentItem(UIMenu* menu, UIObject* item, int replaceThread)` (0x39ad38):
/// store pending = 0xff; if the old current item exists and has flag bit 4 set, start its event
/// thread when present, clear its focus (slot 0x38 with 0) and notify the owner slot 0x98 with
/// `(current, 2, owner)`. Store `item` at `+0xa0` (low word), notify the owner slot 0x98 with
/// `(item, 1, owner)`, set focus on the reloaded current item (slot 0x38 with 1), and start or
/// replace the current item's event thread according to the whole 64-bit `replaceThread`.
pub fn ui_menu_set_current_item(
    c: &mut Cpu,
    this_full: u64,
    item_full: u64,
    replace_full: u64,
) -> R<()> {
    let menu = this_full as u32;
    c.sb(menu.wrapping_add(MENU_PENDING), 0xff);
    let old_current = c.lw(menu.wrapping_add(MENU_CURRENT_ITEM));
    if old_current != 0 && (c.lw((old_current as u32).wrapping_add(OBJECT_FLAGS)) & 0x10) != 0 {
        let ev = call_full(
            c,
            UI_OBJECT_GET_EVENT_THREAD,
            [old_current, 1, 0, 0, 0, 0, 0, 0],
        )?;
        if ev != 0xffff {
            let current = c.lw(menu.wrapping_add(MENU_CURRENT_ITEM));
            let screen = c.lw((current as u32).wrapping_add(OBJECT_SCREEN));
            if screen != 0 {
                call_full(c, UI_SCREEN_START_THREAD, [screen, ev, 1, 0, 0, 0, 0, 0])?;
            }
        }
        let current = c.lw(menu.wrapping_add(MENU_CURRENT_ITEM));
        let vt = c.lw((current as u32).wrapping_add(VTABLE_PTR));
        let slot = VSlot::read(c, vt, SLOT_SET_FOCUS);
        call_full(
            c,
            slot.func as u32,
            [slot.this(current), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let screen = c.lw(menu.wrapping_add(OBJECT_SCREEN));
        let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
        let current = c.lw(menu.wrapping_add(MENU_CURRENT_ITEM));
        focus_notify(c, owner, current, 2)?;
    }
    c.sw(menu.wrapping_add(MENU_CURRENT_ITEM), item_full);
    let screen = c.lw(menu.wrapping_add(OBJECT_SCREEN));
    let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
    focus_notify(c, owner, item_full, 1)?;
    let current = c.lw(menu.wrapping_add(MENU_CURRENT_ITEM));
    let vt = c.lw((current as u32).wrapping_add(VTABLE_PTR));
    let slot = VSlot::read(c, vt, SLOT_SET_FOCUS);
    call_full(
        c,
        slot.func as u32,
        [slot.this(current), 1, 0, 0, 0, 0, 0, 0],
    )?;
    let current = c.lw(menu.wrapping_add(MENU_CURRENT_ITEM));
    let ev = call_full(
        c,
        UI_OBJECT_GET_EVENT_THREAD,
        [current, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if ev != 0xffff {
        let current = c.lw(menu.wrapping_add(MENU_CURRENT_ITEM));
        let screen = c.lw((current as u32).wrapping_add(OBJECT_SCREEN));
        if screen != 0 {
            if replace_full != 0 {
                call_full(c, UI_SCREEN_START_THREAD, [screen, ev, 1, 0, 0, 0, 0, 0])?;
            } else {
                call_full(c, UI_SCREEN_REPLACE_THREAD, [screen, ev, 0, 0, 0, 0, 0, 0])?;
            }
        }
    }
    Ok(())
}

// --- UIPair_Load (0x0039bab0). -----------------------------------------------------------------

/// `void UIPair_Load(UIPair* self, void* data)` (0x39bab0): forward all four incoming argument
/// lanes to `UIObject_Load`.
pub fn ui_pair_load(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call_full(c, UI_OBJECT_LOAD, [a0, a1, a2, a3, 0, 0, 0, 0])?;
    Ok(())
}

// --- UIPair_HandleInput (0x0039bed8). ----------------------------------------------------------

/// Shared direction case (previous 5 / next 6): focus notify, focus move (direction `dir - 5`),
/// event thread frame when the move reports `0x100`, sound lookup (`GetUserData` 1 for bit 0,
/// else 0 for bit 0x10), and listener notification; returns 1.
fn pair_direction_case(c: &mut Cpu, this_full: u64, pair: u32, listener: u64, dir: u64) -> R<u64> {
    let screen = c.lw(pair.wrapping_add(OBJECT_SCREEN));
    let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
    focus_notify(c, owner, this_full, dir)?;
    let screen = c.lw(pair.wrapping_add(OBJECT_SCREEN));
    let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
    let move_flags = focus_move(c, owner, this_full, dir - 5)?;
    if (move_flags & 0x100) != 0 {
        let ev = call_full(
            c,
            UI_OBJECT_GET_EVENT_THREAD,
            [this_full, dir - 3, 0, 0, 0, 0, 0, 0],
        )?;
        if ev != 0xffff {
            let screen = c.lw(pair.wrapping_add(OBJECT_SCREEN));
            call_full(c, UI_SCREEN_START_THREAD, [screen, ev, 1, 0, 0, 0, 0, 0])?;
        }
    }
    let sound;
    if (move_flags & 1) != 0 {
        sound = call_full(c, UI_OBJECT_GET_USER_DATA, [this_full, 1, 0, 0, 0, 0, 0, 0])?;
    } else if (move_flags & 0x10) != 0 {
        sound = call_full(c, UI_OBJECT_GET_USER_DATA, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    } else {
        sound = 0;
    }
    if listener != 0 {
        listener_notify(c, listener, sound)?;
    }
    Ok(1)
}

/// `bool UIPair_HandleInput(UIPair* this, const UIInput* in)` (0x39bed8): read the state data
/// and its optional sound listener (else `gp + 0x2968`), test the input's virtual slots 5
/// (previous), 6 (next) and 4 (focus only), run the direction case (with `a1 = this` and the
/// listener), notify focus 4, or forward to child B's slot 0x78 when present; returns 1 for
/// handled input and the child's whole `v0` or 0 otherwise.
pub fn ui_pair_handle_input(c: &mut Cpu, this_full: u64, input_full: u64) -> R<u64> {
    let pair = this_full as u32;
    let default_listener = sx((c.g[GP][0] as u32).wrapping_add(GP_LISTENER));
    let state = call_full(
        c,
        UI_OBJECT_GET_STATE_DATA,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let override_listener = c.lw((state as u32).wrapping_add(STATE_LISTENER));
    let listener = if override_listener != 0 {
        override_listener
    } else {
        default_listener
    };
    if input_slot(c, input_full, SLOT_INPUT_PREV)? != 0 {
        return pair_direction_case(c, this_full, pair, listener, 5);
    }
    if input_slot(c, input_full, SLOT_INPUT_NEXT)? != 0 {
        return pair_direction_case(c, this_full, pair, listener, 6);
    }
    if input_slot(c, input_full, SLOT_INPUT_FOCUS)? != 0 {
        let screen = c.lw(pair.wrapping_add(OBJECT_SCREEN));
        let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
        focus_notify(c, owner, this_full, 4)?;
        return Ok(1);
    }
    let child = c.lw(pair.wrapping_add(PAIR_CHILD_B));
    if child != 0 {
        return child_input(c, child, input_full);
    }
    Ok(0)
}

// --- UIMenu_SelectIndex (0x0039ae98). ----------------------------------------------------------

/// `bool UIMenu_SelectIndex(UIMenu* this, u8 old)` (0x39ae98): when the current index (`+0x95`)
/// differs from `old` (low byte), adjust the visible window (`+0x97` visible rows, `+0x98` top):
/// scroll up to `current` with owner notifications 2 and 4, scroll down to
/// `current - visible + 1` with notifications 3 and 4, or keep the window; then look up the
/// visible row (`current - top`, or 0 / `visible - 1` when scrolled), call
/// `UIMenu_SetCurrentItem(menu, item, flags&1)`, notify the owner with event 5 and return 1; 0
/// when unchanged.
pub fn ui_menu_select_index(c: &mut Cpu, this_full: u64, old_arg: u64) -> R<u64> {
    let menu = this_full as u32;
    let old = old_arg & 0xff;
    let current = c.lbu(menu.wrapping_add(MENU_CURRENT));
    if old == current {
        return Ok(0);
    }
    let cur = c.lbu(menu.wrapping_add(MENU_CURRENT)) as u32;
    let top = c.lbu(menu.wrapping_add(MENU_TOP)) as u32;
    let diff = sx(cur.wrapping_sub(top));
    let index: u64;
    if (diff as i64) >= 0 {
        let visible = c.lbu(menu.wrapping_add(MENU_VISIBLE));
        if (diff as i64) < (visible as i64) {
            index = diff;
        } else {
            let v0 = sx(cur.wrapping_sub(visible as u32));
            let new_top = sx((v0 as u32).wrapping_add(1));
            c.sb(menu.wrapping_add(MENU_TOP), new_top);
            let screen = c.lw(menu.wrapping_add(OBJECT_SCREEN));
            let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
            let visible_now = c.lbu(menu.wrapping_add(MENU_VISIBLE));
            index = sx((visible_now as u32).wrapping_sub(1));
            notify_owner(c, owner, this_full, 3, new_top & 0xff)?;
            let screen = c.lw(menu.wrapping_add(OBJECT_SCREEN));
            let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
            let top_byte = c.lbu(menu.wrapping_add(MENU_TOP));
            notify_owner(c, owner, this_full, 4, top_byte)?;
        }
    } else {
        c.sb(menu.wrapping_add(MENU_TOP), cur as u64);
        let screen = c.lw(menu.wrapping_add(OBJECT_SCREEN));
        let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
        notify_owner(c, owner, this_full, 2, (cur & 0xff) as u64)?;
        let screen = c.lw(menu.wrapping_add(OBJECT_SCREEN));
        let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
        let top_byte = c.lbu(menu.wrapping_add(MENU_TOP));
        notify_owner(c, owner, this_full, 4, top_byte)?;
        index = 0;
    }
    let list = sx(menu.wrapping_add(MENU_LIST));
    let item = call_full(c, UI_LIST_GET_AT, [list, index, 0, 0, 0, 0, 0, 0])?;
    let flags = c.lw(menu.wrapping_add(MENU_FLAGS_90));
    let replace = flags & 1;
    call_full(
        c,
        UI_MENU_SET_CURRENT_ITEM,
        [this_full, item, replace, 0, 0, 0, 0, 0],
    )?;
    let screen = c.lw(menu.wrapping_add(OBJECT_SCREEN));
    let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
    let top_byte = c.lbu(menu.wrapping_add(MENU_TOP));
    notify_owner(c, owner, this_full, 5, top_byte)?;
    Ok(1)
}

// --- UIMenu_FindLastSelectable (0x0039b878). ---------------------------------------------------

fn find_last_epilogue(c: &mut Cpu, frame: u32) {
    c.lq(S0, frame.wrapping_add(0x40));
    c.lq(S1, frame.wrapping_add(0x30));
    c.lq(S2, frame.wrapping_add(0x20));
    c.lq(S3, frame.wrapping_add(0x10));
    let ra = c.ld(frame);
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(FIND_LAST_FRAME));
    c.pc = ra as u32;
}

fn find_last_loop(c: &mut Cpu, frame: u32, this_full: u64, mut idx: u32, mut s2: i32) -> R<()> {
    let this = this_full as u32;
    loop {
        c.g[S0][0] = idx as u64;
        c.g[S2][0] = sx(s2 as u32);
        let list = sx(this.wrapping_add(MENU_LIST));
        let item = call_full(c, UI_LIST_GET_AT, [list, idx as u64, 0, 0, 0, 0, 0, 0])?;
        c.g[V1][0] = item;
        let flags90 = c.lw(this.wrapping_add(MENU_FLAGS_90));
        if flags90 & 4 != 0 {
            let screen = c.lw(this.wrapping_add(OBJECT_SCREEN));
            let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
            let vt = c.lw((owner as u32).wrapping_add(VTABLE_PTR));
            let slot = VSlot::read(c, vt, SLOT_NOTIFY);
            let hit = call_full(
                c,
                slot.func as u32,
                [slot.this(owner), this_full, 1, idx as u64, owner, 0, 0, 0],
            )?;
            c.g[V0][0] = sx(s2 as u32);
            if hit != 0 {
                let result = (idx & 0xff) as u64;
                c.g[V0][0] = result;
                find_last_epilogue(c, frame);
                return Ok(());
            }
        } else {
            let item_low = item as u32;
            let item_flags = c.lw(item_low.wrapping_add(OBJECT_FLAGS));
            let selectable = ((item_flags as u32 >> 5) & 1) == 0;
            c.g[V0][0] = sx(s2 as u32);
            if selectable {
                if back_edge_unwinds(c, FIND_LAST_RETURN_HEAD) {
                    return Err(Unwound);
                }
                let result = (idx & 0xff) as u64;
                c.g[V0][0] = result;
                find_last_epilogue(c, frame);
                return Ok(());
            }
        }
        let next = s2 >> 16;
        c.g[V0][0] = sx(s2 as u32);
        c.g[S0][0] = sx(next as u32);
        let s2_new = s2.wrapping_sub(0x1_0000);
        c.g[S2][0] = sx(s2_new as u32);
        if next < 0 {
            c.g[V0][0] = 0xff;
            find_last_epilogue(c, frame);
            return Ok(());
        }
        idx = next as u32;
        s2 = s2_new;
        if back_edge_unwinds(c, FIND_LAST_LOOP_HEAD) {
            return Err(Unwound);
        }
    }
}

/// `u8 UIMenu_FindLastSelectable(UIMenu* this, u8 idx)` (0x39b878): clamp `idx` below the
/// count (`+0x96`), then scan indices downward; a selectable entry (when `+0x90` bit 2 is
/// clear: item flags bit 5 clear; otherwise the owner slot-0xa0 query with `(this, 1, i, owner)`
/// returning nonzero) returns its byte index, else 0xff. Keeps the old resumable frame and the
/// two event back-edge heads.
pub fn ui_menu_find_last_selectable(c: &mut Cpu, this_full: u64, idx_arg: u64) -> R<()> {
    let frame = (c.g[SP][0] as u32).wrapping_sub(FIND_LAST_FRAME);
    c.g[SP][0] = sx(frame);
    c.sq(S1, frame.wrapping_add(0x30));
    c.sq(S0, frame.wrapping_add(0x40));
    c.sq(S2, frame.wrapping_add(0x20));
    c.sq(S3, frame.wrapping_add(0x10));
    let ra = c.g[RA][0];
    c.sd(frame, ra);
    let this = this_full as u32;
    let start = idx_arg & 0xff;
    let count = c.lbu(this.wrapping_add(MENU_COUNT));
    let s0 = if start < count {
        start
    } else {
        count.wrapping_sub(1) & 0xff
    };
    if (s0 as i64) < 0 {
        c.g[V0][0] = 0xff;
        find_last_epilogue(c, frame);
        return Ok(());
    }
    let v1 = sx((s0 as u32).wrapping_shl(16));
    let s2 = ((v1 as u32).wrapping_add(0xffff_0000)) as i32;
    c.g[S1][0] = this_full;
    c.g[S0][0] = s0;
    c.g[S2][0] = sx(s2 as u32);
    c.g[S3][0] = sx(0xffff_0000);
    find_last_loop(c, frame, this_full, s0 as u32, s2)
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

fn a_ui_menu_set_current_item(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_menu_set_current_item(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_ui_pair_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_load(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_ui_pair_handle_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_handle_input(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_menu_select_index(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_menu_select_index(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_menu_find_last_selectable(c: &mut Cpu) {
    match c.pc {
        FIND_LAST_ENTRY => {
            let _ = ui_menu_find_last_selectable(c, arg64(c, 0), arg64(c, 1));
        }
        FIND_LAST_RETURN_HEAD => {
            let result = c.g[S0][0] & 0xff;
            let frame = c.g[SP][0] as u32;
            c.g[V0][0] = result;
            find_last_epilogue(c, frame);
        }
        FIND_LAST_LOOP_HEAD => {
            let frame = c.g[SP][0] as u32;
            let this_full = c.g[S1][0];
            let idx = c.g[S0][0] as u32;
            let s2 = c.g[S2][0] as u32 as i32;
            let _ = find_last_loop(c, frame, this_full, idx, s2);
        }
        pc => c.jump_out(pc, FIND_LAST_ENTRY, FIND_LAST_END),
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0039_ad38,
        a_ui_menu_set_current_item,
        "UIMenu_SetCurrentItem",
    ),
    (0x0039_bab0, a_ui_pair_load, "UIPair_Load"),
    (0x0039_bed8, a_ui_pair_handle_input, "UIPair_HandleInput"),
    (0x0039_ae98, a_ui_menu_select_index, "UIMenu_SelectIndex"),
    (
        0x0039_b878,
        a_ui_menu_find_last_selectable,
        "UIMenu_FindLastSelectable",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map, FAKE};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uimenu_2`).
    const GATE: u32 = DATA + 0x4060;
    const MAGIC: u32 = 0x5e28_0009;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_STATE: u32 = CFG + 0x000;
    const CFG_EVENTS: u32 = CFG + 0x010;
    const CFG_USER_DATA: u32 = CFG + 0x030;
    const CFG_ITEMS_LEN: u32 = CFG + 0x040;
    const CFG_FORCE: u32 = CFG + 0x080;
    const CFG_SEQ_LEN: u32 = CFG + 0x100;
    const CFG_SEQ_CTR: u32 = CFG + 0x140;
    const CFG_SEQ: u32 = CFG + 0x180;
    const CFG_ITEMS: u32 = CFG + 0x600;
    const JOURNAL: u32 = F + 0x1000;
    const JOURNAL_MAX: u32 = 0x3f0;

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

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            put32(c, at.wrapping_add(4 * i), 0);
        }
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

    fn fake_target(i: u32) -> u32 {
        FAKE + 0x10 * i
    }

    fn slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        put16(c, vt + off, delta as u16);
        put32(c, vt + off + 4, target);
    }

    fn journal(c: &mut Cpu, vals: &[u64]) {
        let n = c.bus.read32(JOURNAL);
        if n < JOURNAL_MAX {
            let at = JOURNAL + 0x10 + n * 0x40;
            for (i, v) in vals.iter().enumerate() {
                c.bus.write64(at + 8 * i as u32, *v);
            }
            c.bus.write32(JOURNAL, n + 1);
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_state_data(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_state_data),
                ssx3_ee::s13::f_0039ff50__generated,
            );
        }
        let value = c.bus.read64(CFG_STATE);
        answer(c, value);
    }

    fn fake_get_event_thread(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_event_thread),
                ssx3_ee::s13::f_0039ff78__generated,
            );
        }
        let slot = (c.g[A1][0] as u32) & 3;
        let value = c.bus.read64(CFG_EVENTS + 8 * slot);
        answer(c, value);
    }

    fn fake_start_thread(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_start_thread),
                ssx3_ee::s13::f_0039c870__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_replace_thread(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_replace_thread),
                ssx3_ee::s13::f_0039c820__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_get_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_at),
                ssx3_ee::s13::f_00397870__generated,
            );
        }
        let idx = c.g[A1][0] as u32;
        let len = c.bus.read32(CFG_ITEMS_LEN);
        let item = if idx < len {
            c.bus.read64(CFG_ITEMS + 8 * idx)
        } else {
            0
        };
        answer(c, item);
    }

    fn fake_set_current_item(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_current_item),
                ssx3_ee::s13::f_0039ad38__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        answer(c, 0);
    }

    fn fake_object_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_object_load),
                ssx3_ee::s13::f_0039fe00__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        answer(c, 0);
    }

    fn fake_get_user_data(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_user_data),
                ssx3_ee::s13::f_003a0318__generated,
            );
        }
        let flag = (c.g[A1][0] as u32) & 1;
        let value = c.bus.read64(CFG_USER_DATA + 8 * flag);
        answer(c, value);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FF50),
                fake_get_state_data,
                prev_cell(fake_get_state_data),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FF78),
                fake_get_event_thread,
                prev_cell(fake_get_event_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C870),
                fake_start_thread,
                prev_cell(fake_start_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C820),
                fake_replace_thread,
                prev_cell(fake_replace_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397870),
                fake_get_at,
                prev_cell(fake_get_at),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039AD38),
                fake_set_current_item,
                prev_cell(fake_set_current_item),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FE00),
                fake_object_load,
                prev_cell(fake_object_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A0318),
                fake_get_user_data,
                prev_cell(fake_get_user_data),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        install_fakes();
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        clear(c, CFG, 0x3c0);
        put32(c, JOURNAL, 0);
        put32(c, GATE, MAGIC);
        r
    }

    /// Controlled answers for synthetic vtable targets `FAKE + 0x10 * i`, with argument
    /// journaling by slot index: 0 (owner notify: a0..a3,t0), 1..3 (input slots: a0), 6..8
    /// (listener/child/item focus: a0,a1), others (owner focus pair: a0..a3).
    fn forced_virtual(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let target = r[0] as u32;
        if !(FAKE..FAKE + 0x100).contains(&target) || (target - FAKE) % 0x10 != 0 {
            return Map::Keep;
        }
        let idx = (target - FAKE) / 0x10;
        let t = target as u64;
        match idx {
            0 => journal(c, &[t, r[1], r[2], r[3], r[4], c.g[T0][0]]),
            1 | 2 | 3 => journal(c, &[t, r[1]]),
            6 | 7 | 8 => journal(c, &[t, r[1], r[2]]),
            _ => journal(c, &[t, r[1], r[2], r[3], r[4]]),
        }
        let len = c.bus.read32(CFG_SEQ_LEN + 4 * idx);
        let answer = if len == 0 {
            c.bus.read64(CFG_FORCE + 8 * idx)
        } else {
            let n = c.bus.read32(CFG_SEQ_CTR + 4 * idx);
            c.bus.write32(CFG_SEQ_CTR + 4 * idx, n.wrapping_add(1));
            if n < len {
                c.bus.read64(CFG_SEQ + (8 * idx + n) * 8)
            } else {
                0
            }
        };
        Map::AsWith(*r, answer)
    }

    // --- UIMenu_SetCurrentItem. ---------------------------------------------------------------
    // Branches reached: no old current; old current with flag bit 4 set/clear; leave event
    // thread 0xffff, real and noncanonical low-0xffff (whole compare), old-current screen
    // null/present; enter event thread 0xffff, real and noncanonical low-0xffff, item screen
    // null/present; replaceThread zero, one and high-word-only (whole compare); signed deltas;
    // whole item lane in the enter owner call vs sign-extended reload in the item slot calls.

    const SCM_MENU: u32 = F + 0x12000;
    const SCM_CUR: u32 = F + 0x12200;
    const SCM_ITEM: u32 = F + 0x12400;
    const SCM_SCREEN: u32 = F + 0x12600;
    const SCM_OWNER: u32 = F + 0x12800;
    const SCM_CUR_VT: u32 = F + 0x12a00;
    const SCM_ITEM_VT: u32 = F + 0x12b00;
    const SCM_OWNER_VT: u32 = F + 0x12c00;
    const SCM_CUR_SCREEN: u32 = F + 0x12d00;
    const SCM_ITEM_SCREEN: u32 = F + 0x12e00;

    fn old_ui_menu_set_current_item(c: &mut Cpu) {
        ssx3_ee::s13::f_0039ad38__generated(c);
    }

    fn new_ui_menu_set_current_item(c: &mut Cpu) {
        a_ui_menu_set_current_item(c);
    }

    #[test]
    fn ui_menu_set_current_item_boundary() {
        fakes::boundary_mapped(
            old_ui_menu_set_current_item,
            new_ui_menu_set_current_item,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_ad38);
                fill(c, &mut r, SCM_MENU, 0x120 / 4);
                fill(c, &mut r, SCM_CUR, 0x80 / 4);
                fill(c, &mut r, SCM_ITEM, 0x80 / 4);
                fill(c, &mut r, SCM_SCREEN, 0x20 / 4);
                fill(c, &mut r, SCM_OWNER, 0x20 / 4);
                fill(c, &mut r, SCM_CUR_VT, 0x100 / 4);
                fill(c, &mut r, SCM_ITEM_VT, 0x100 / 4);
                fill(c, &mut r, SCM_OWNER_VT, 0x100 / 4);
                slot(
                    c,
                    SCM_CUR_VT,
                    SLOT_SET_FOCUS,
                    delta_for(seed, &mut r),
                    fake_target(8),
                );
                slot(
                    c,
                    SCM_ITEM_VT,
                    SLOT_SET_FOCUS,
                    delta_for(seed + 1, &mut r),
                    fake_target(8),
                );
                slot(
                    c,
                    SCM_OWNER_VT,
                    SLOT_FOCUS_NOTIFY,
                    delta_for(seed + 2, &mut r),
                    fake_target(4),
                );
                put32(c, SCM_MENU + OBJECT_SCREEN, SCM_SCREEN);
                put32(c, SCM_SCREEN + SCREEN_OWNER, SCM_OWNER);
                put32(c, SCM_OWNER + VTABLE_PTR, SCM_OWNER_VT);
                put32(c, SCM_CUR + VTABLE_PTR, SCM_CUR_VT);
                put32(c, SCM_ITEM + VTABLE_PTR, SCM_ITEM_VT);
                let real = 0x0000_0001_0000_1234u64 ^ ((seed as u64) << 8);
                let low_ffff = 0x0000_0001_0000_ffffu64;
                let (cur_present, flag4, leave_ev, leave_screen, enter_ev, item_screen, replace) =
                    match seed % 12 {
                        0 => (false, false, 0xffff, false, 0xffff, false, 0),
                        1 => (false, false, 0xffff, false, real, false, 0),
                        2 => (false, false, 0xffff, false, real, true, 1),
                        3 => (false, false, 0xffff, false, real, true, 0),
                        4 => (
                            true,
                            false,
                            0xffff,
                            false,
                            real,
                            true,
                            0x0000_0001_0000_0000,
                        ),
                        5 => (true, true, 0xffff, false, 0xffff, false, 0),
                        6 => (true, true, real, false, 0xffff, false, 0),
                        7 => (true, true, real, true, 0xffff, false, 0),
                        8 => (true, true, low_ffff, true, 0xffff, false, 0),
                        9 => (true, true, real, true, real, true, 0),
                        10 => (true, true, real, true, low_ffff, true, 1),
                        _ => (true, false, 0xffff, false, 0xffff, false, 0),
                    };
                put32(
                    c,
                    SCM_MENU + MENU_CURRENT_ITEM,
                    if cur_present { SCM_CUR } else { 0 },
                );
                let flags = (r.next_u32() & !0x10) | if flag4 { 0x10 } else { 0 };
                put32(c, SCM_CUR + OBJECT_FLAGS, flags);
                put32(
                    c,
                    SCM_CUR + OBJECT_SCREEN,
                    if leave_screen { SCM_CUR_SCREEN } else { 0 },
                );
                put32(
                    c,
                    SCM_ITEM + OBJECT_SCREEN,
                    if item_screen { SCM_ITEM_SCREEN } else { 0 },
                );
                put64(c, CFG_EVENTS, enter_ev);
                put64(c, CFG_EVENTS + 8, leave_ev);
                let item_full = high_bits(&mut r, seed) | SCM_ITEM as u64;
                let menu_full = high_bits(&mut r, seed / 2) | SCM_MENU as u64;
                c.g[A0][0] = menu_full;
                c.g[A1][0] = item_full;
                c.g[A2][0] = replace;
                c.g[A3][0] = full64(&mut r);
            },
            forced_virtual,
            &[],
        );
    }

    // --- UIPair_Load. -------------------------------------------------------------------------
    // Branches: single forwarded call; none. Whole 64-bit a0..a3 lanes including high-only and
    // zero values are journaled by the callee.

    fn old_ui_pair_load(c: &mut Cpu) {
        ssx3_ee::s13::f_0039bab0__generated(c);
    }

    fn new_ui_pair_load(c: &mut Cpu) {
        a_ui_pair_load(c);
    }

    #[test]
    fn ui_pair_load_boundary() {
        fakes::boundary(old_ui_pair_load, new_ui_pair_load, 40, &|c, seed| {
            let mut r = prepare(c, seed, 0x0039_bab0);
            let vals = [
                0u64,
                0x0000_0001_0000_0000,
                full64(&mut r),
                0xdead_beef_0000_0000 | (r.next_u32() as u64),
            ];
            c.g[A0][0] = vals[(seed % 4) as usize] ^ (SCM_MENU as u64);
            c.g[A1][0] = vals[((seed + 1) % 4) as usize] ^ (SCM_ITEM as u64);
            c.g[A2][0] = vals[((seed + 2) % 4) as usize];
            c.g[A3][0] = vals[((seed + 3) % 4) as usize];
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        });
    }

    // --- UIPair_HandleInput. ------------------------------------------------------------------
    // Branches reached: slot 5 true (previous), slot 6 true (next), slot 4 true (focus only),
    // none (child absent, child present returning 0/1/high-word-only); move flags 0, 1, 0x10,
    // 0x100, 0x101, 0x110, 0x111 and high-word-only; event thread 0xffff, real and noncanonical
    // low-0xffff; default or state-data listener; listener null via a zero default address;
    // signed deltas; whole this/input lanes in the virtual and state calls.

    const HI_PAIR: u32 = F + 0x12000;
    const HI_SCREEN: u32 = F + 0x12200;
    const HI_FOCUS: u32 = F + 0x12400;
    const HI_FOCUS_VT: u32 = F + 0x12600;
    const HI_INPUT: u32 = F + 0x12800;
    const HI_INPUT_VT: u32 = F + 0x12a00;
    const HI_STATE: u32 = F + 0x12c00;
    const HI_LISTENER: u32 = F + 0x12e00;
    const HI_LISTENER_VT: u32 = F + 0x13000;
    const HI_CHILD: u32 = F + 0x13200;
    const HI_CHILD_VT: u32 = F + 0x13400;

    fn old_ui_pair_handle_input(c: &mut Cpu) {
        ssx3_ee::s13::f_0039bed8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ui_pair_handle_input(c: &mut Cpu) {
        a_ui_pair_handle_input(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn ui_pair_handle_input_boundary() {
        fakes::boundary_mapped(
            old_ui_pair_handle_input,
            new_ui_pair_handle_input,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_bed8);
                fill(c, &mut r, HI_PAIR, 0x120 / 4);
                fill(c, &mut r, HI_SCREEN, 0x100 / 4);
                fill(c, &mut r, HI_FOCUS, 0x40 / 4);
                fill(c, &mut r, HI_FOCUS_VT, 0x100 / 4);
                fill(c, &mut r, HI_INPUT, 0x40 / 4);
                fill(c, &mut r, HI_INPUT_VT, 0x100 / 4);
                fill(c, &mut r, HI_STATE, 0x40 / 4);
                fill(c, &mut r, HI_LISTENER, 0x40 / 4);
                fill(c, &mut r, HI_LISTENER_VT, 0x100 / 4);
                fill(c, &mut r, HI_CHILD, 0x40 / 4);
                fill(c, &mut r, HI_CHILD_VT, 0x100 / 4);
                slot(
                    c,
                    HI_FOCUS_VT,
                    SLOT_FOCUS_NOTIFY,
                    delta_for(seed, &mut r),
                    fake_target(4),
                );
                slot(
                    c,
                    HI_FOCUS_VT,
                    SLOT_FOCUS_MOVE,
                    delta_for(seed + 1, &mut r),
                    fake_target(5),
                );
                slot(
                    c,
                    HI_INPUT_VT,
                    SLOT_INPUT_PREV,
                    delta_for(seed + 2, &mut r),
                    fake_target(1),
                );
                slot(
                    c,
                    HI_INPUT_VT,
                    SLOT_INPUT_NEXT,
                    delta_for(seed + 3, &mut r),
                    fake_target(2),
                );
                slot(
                    c,
                    HI_INPUT_VT,
                    SLOT_INPUT_FOCUS,
                    delta_for(seed + 4, &mut r),
                    fake_target(3),
                );
                slot(
                    c,
                    HI_LISTENER_VT,
                    SLOT_LISTENER_NOTIFY,
                    delta_for(seed + 5, &mut r),
                    fake_target(6),
                );
                slot(
                    c,
                    HI_CHILD_VT,
                    SLOT_LIST_INPUT,
                    delta_for(seed + 6, &mut r),
                    fake_target(7),
                );
                put32(c, HI_PAIR + OBJECT_SCREEN, HI_SCREEN);
                put32(c, HI_SCREEN + SCREEN_OWNER, HI_FOCUS);
                put32(c, HI_FOCUS + VTABLE_PTR, HI_FOCUS_VT);
                put32(c, HI_INPUT + INPUT_VTABLE, HI_INPUT_VT);
                put32(c, HI_LISTENER, HI_LISTENER_VT);
                put32(c, HI_CHILD + VTABLE_PTR, HI_CHILD_VT);
                put32(c, GAME_GP + GP_LISTENER, HI_LISTENER_VT);
                let real = 0x0000_0001_0000_1234u64 ^ ((seed as u64) << 8);
                let low_ffff = 0x0000_0001_0000_ffffu64;
                let truthy = |r: &mut Rng| -> u64 {
                    if r.next_u32() % 4 == 0 {
                        0x0000_0001_0000_0000
                    } else {
                        0x0000_0000_0000_0001 | (r.next_u32() as u64 & 0xffff_fff0)
                    }
                };
                let case = seed % 16;
                let (
                    prev,
                    next,
                    focus,
                    move_flags,
                    event,
                    override_listener,
                    child,
                    child_ret,
                    gp_null,
                );
                match case {
                    0 => {
                        prev = true;
                        next = false;
                        focus = false;
                        move_flags = 0;
                        event = 0xffff;
                        override_listener = false;
                        child = false;
                        child_ret = 0;
                        gp_null = false;
                    }
                    1 => {
                        prev = true;
                        next = false;
                        focus = false;
                        move_flags = 1;
                        event = real;
                        override_listener = false;
                        child = false;
                        child_ret = 0;
                        gp_null = false;
                    }
                    2 => {
                        prev = true;
                        next = false;
                        focus = false;
                        move_flags = 0x10;
                        event = real;
                        override_listener = true;
                        child = false;
                        child_ret = 0;
                        gp_null = false;
                    }
                    3 => {
                        prev = true;
                        next = false;
                        focus = false;
                        move_flags = 0x100;
                        event = real;
                        override_listener = false;
                        child = false;
                        child_ret = 0;
                        gp_null = false;
                    }
                    4 => {
                        prev = true;
                        next = false;
                        focus = false;
                        move_flags = 0x101;
                        event = 0xffff;
                        override_listener = true;
                        child = false;
                        child_ret = 0;
                        gp_null = false;
                    }
                    5 => {
                        prev = true;
                        next = false;
                        focus = false;
                        move_flags = 0x110;
                        event = low_ffff;
                        override_listener = false;
                        child = false;
                        child_ret = 0;
                        gp_null = false;
                    }
                    6 => {
                        prev = true;
                        next = false;
                        focus = false;
                        move_flags = 0x111;
                        event = real;
                        override_listener = true;
                        child = false;
                        child_ret = 0;
                        gp_null = false;
                    }
                    7 => {
                        prev = false;
                        next = true;
                        focus = false;
                        move_flags = 0x111;
                        event = real;
                        override_listener = true;
                        child = false;
                        child_ret = 0;
                        gp_null = false;
                    }
                    8 => {
                        prev = false;
                        next = true;
                        focus = false;
                        move_flags = 0x100;
                        event = 0xffff;
                        override_listener = false;
                        child = false;
                        child_ret = 0;
                        gp_null = false;
                    }
                    9 => {
                        prev = false;
                        next = true;
                        focus = false;
                        move_flags = 0;
                        event = real;
                        override_listener = false;
                        child = false;
                        child_ret = 0;
                        gp_null = true;
                    }
                    10 => {
                        prev = false;
                        next = false;
                        focus = true;
                        move_flags = 0;
                        event = 0xffff;
                        override_listener = false;
                        child = true;
                        child_ret = 0;
                        gp_null = false;
                    }
                    11 => {
                        prev = false;
                        next = false;
                        focus = false;
                        move_flags = 0;
                        event = 0xffff;
                        override_listener = false;
                        child = false;
                        child_ret = 0;
                        gp_null = false;
                    }
                    12 => {
                        prev = false;
                        next = false;
                        focus = false;
                        move_flags = 0;
                        event = 0xffff;
                        override_listener = false;
                        child = true;
                        child_ret = 0;
                        gp_null = false;
                    }
                    13 => {
                        prev = false;
                        next = false;
                        focus = false;
                        move_flags = 0;
                        event = 0xffff;
                        override_listener = false;
                        child = true;
                        child_ret = 1;
                        gp_null = false;
                    }
                    14 => {
                        prev = false;
                        next = false;
                        focus = false;
                        move_flags = 0;
                        event = 0xffff;
                        override_listener = false;
                        child = true;
                        child_ret = 0x0000_0001_0000_0000;
                        gp_null = false;
                    }
                    _ => {
                        prev = true;
                        next = false;
                        focus = false;
                        move_flags = 0x0000_0001_0000_0000;
                        event = real;
                        override_listener = false;
                        child = false;
                        child_ret = 0;
                        gp_null = false;
                    }
                }
                put32(c, HI_PAIR + PAIR_CHILD_B, if child { HI_CHILD } else { 0 });
                if override_listener {
                    put32(c, HI_STATE + STATE_LISTENER, HI_LISTENER);
                } else {
                    put32(c, HI_STATE + STATE_LISTENER, 0);
                }
                if gp_null {
                    c.g[GP][0] = 0xffff_d698;
                }
                put64(c, CFG_STATE, HI_STATE as u64);
                put64(c, CFG_EVENTS + 16, event);
                put64(c, CFG_EVENTS + 24, event);
                put64(c, CFG_USER_DATA, 0x0000_0002_0000_0100 ^ (seed as u64));
                put64(c, CFG_USER_DATA + 8, 0x0000_0003_0000_0200 ^ (seed as u64));
                put64(c, CFG_FORCE + 8, if prev { truthy(&mut r) } else { 0 });
                put64(c, CFG_FORCE + 16, if next { truthy(&mut r) } else { 0 });
                put64(c, CFG_FORCE + 24, if focus { truthy(&mut r) } else { 0 });
                put64(c, CFG_FORCE + 32, 0);
                put64(c, CFG_FORCE + 40, move_flags);
                put64(c, CFG_FORCE + 48, 0);
                put64(c, CFG_FORCE + 56, child_ret);
                let this_full = high_bits(&mut r, seed) | HI_PAIR as u64;
                let input_full = high_bits(&mut r, seed / 2) | HI_INPUT as u64;
                c.g[A0][0] = this_full;
                c.g[A1][0] = input_full;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            forced_virtual,
            &[],
        );
    }

    // --- UIMenu_SelectIndex. ------------------------------------------------------------------
    // Branches reached: old == current (early 0); current below top (scroll up events 2 and 4);
    // no scroll (diff 0 and 0 < diff < visible); scroll down with diff == visible and diff >
    // visible (events 3 and 4); visible 0 (index -1 and top wrap to 0); flags bit 0 clear/set
    // passed to SetCurrentItem; whole menu/lane arguments; signed deltas.

    const SEL_MENU: u32 = F + 0x12000;
    const SEL_SCREEN: u32 = F + 0x12200;
    const SEL_OWNER: u32 = F + 0x12400;
    const SEL_OWNER_VT: u32 = F + 0x12600;
    const SEL_ITEM: u32 = F + 0x12800;

    fn old_ui_menu_select_index(c: &mut Cpu) {
        ssx3_ee::s13::f_0039ae98__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ui_menu_select_index(c: &mut Cpu) {
        a_ui_menu_select_index(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn ui_menu_select_index_boundary() {
        fakes::boundary_mapped(
            old_ui_menu_select_index,
            new_ui_menu_select_index,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_ae98);
                fill(c, &mut r, SEL_MENU, 0x120 / 4);
                fill(c, &mut r, SEL_SCREEN, 0x100 / 4);
                fill(c, &mut r, SEL_OWNER, 0x40 / 4);
                fill(c, &mut r, SEL_OWNER_VT, 0x100 / 4);
                fill(c, &mut r, SEL_ITEM, 0x20 / 4);
                slot(
                    c,
                    SEL_OWNER_VT,
                    SLOT_NOTIFY,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                put32(c, SEL_MENU + OBJECT_SCREEN, SEL_SCREEN);
                put32(c, SEL_SCREEN + SCREEN_OWNER, SEL_OWNER);
                put32(c, SEL_OWNER + VTABLE_PTR, SEL_OWNER_VT);
                let (current, top, visible, equal, flag0) = match seed % 8 {
                    0 => (3u8, 1u8, 4u8, true, 0u32),
                    1 => (1, 3, 2, false, 0),
                    2 => (3, 1, 4, false, 1),
                    3 => (5, 1, 4, false, 0),
                    4 => (7, 0, 3, false, 1),
                    5 => (255, 0, 0, false, 0),
                    6 => (2, 5, 3, false, 1),
                    _ => (4, 4, 1, false, 0),
                };
                put8(c, SEL_MENU + MENU_CURRENT, current);
                put8(c, SEL_MENU + MENU_VISIBLE, visible);
                put8(c, SEL_MENU + MENU_TOP, top);
                let flags90 = (r.next_u32() & !1) | flag0;
                put32(c, SEL_MENU + MENU_FLAGS_90, flags90);
                let item_full = high_bits(&mut r, seed) | SEL_ITEM as u64;
                put32(c, CFG_ITEMS_LEN, 8);
                for i in 0..8u32 {
                    put64(c, CFG_ITEMS + 8 * i, item_full);
                }
                let old_low = if equal {
                    current
                } else {
                    current.wrapping_add(1 + (seed as u8 % 5))
                };
                let menu_full = high_bits(&mut r, seed / 2) | SEL_MENU as u64;
                c.g[A0][0] = menu_full;
                c.g[A1][0] = (r.next_u32() as u64 & !0xff) | old_low as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            forced_virtual,
            &[],
        );
    }

    // --- UIMenu_FindLastSelectable. -----------------------------------------------------------
    // Branches reached: start below/at/above count and count zero (clamped low byte); flag bit
    // 2 clear with item flags bit 5 clear/selectable (immediate, after skipped entries) and set
    // to the end (0xff); flag bit 2 set with owner slot-0xa0 sequence returning 0 then nonzero,
    // all zero to the end, and high-word-only nonzero; whole menu/argument lanes; signed deltas.
    // Event back edges are checked but not due in the 60 Hz boundary fixtures; non-entry resumes
    // are not exercised (the resumable frame/state is maintained).

    const FL_MENU: u32 = F + 0x12000;
    const FL_SCREEN: u32 = F + 0x12400;
    const FL_OWNER: u32 = F + 0x12600;
    const FL_OWNER_VT: u32 = F + 0x12800;
    const FL_ITEMS: u32 = F + 0x13000;

    fn old_ui_menu_find_last_selectable(c: &mut Cpu) {
        ssx3_ee::s13::f_0039b878__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ui_menu_find_last_selectable(c: &mut Cpu) {
        a_ui_menu_find_last_selectable(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn ui_menu_find_last_selectable_boundary() {
        fakes::boundary_mapped(
            old_ui_menu_find_last_selectable,
            new_ui_menu_find_last_selectable,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_b878);
                fill(c, &mut r, FL_MENU, 0x120 / 4);
                fill(c, &mut r, FL_SCREEN, 0x100 / 4);
                fill(c, &mut r, FL_OWNER, 0x40 / 4);
                fill(c, &mut r, FL_OWNER_VT, 0x100 / 4);
                slot(
                    c,
                    FL_OWNER_VT,
                    SLOT_NOTIFY,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                put32(c, FL_MENU + OBJECT_SCREEN, FL_SCREEN);
                put32(c, FL_SCREEN + SCREEN_OWNER, FL_OWNER);
                put32(c, FL_OWNER + VTABLE_PTR, FL_OWNER_VT);
                let case = seed % 9;
                let (flag4, count, start, nonselectable, seq): (bool, u8, u8, [bool; 8], &[u64]) =
                    match case {
                        0 => (false, 5, 4, [false; 8], &[]),
                        1 => (
                            false,
                            5,
                            4,
                            [false, false, false, true, true, false, false, false],
                            &[],
                        ),
                        2 => (
                            false,
                            4,
                            10,
                            [true, true, true, true, false, false, false, false],
                            &[],
                        ),
                        3 => (false, 1, 0, [false; 8], &[]),
                        4 => (
                            false,
                            1,
                            0,
                            [true, false, false, false, false, false, false, false],
                            &[],
                        ),
                        5 => (true, 3, 2, [false; 8], &[0, 1]),
                        6 => (true, 3, 2, [false; 8], &[0, 0, 0]),
                        7 => (true, 2, 5, [false; 8], &[0x0000_0001_0000_0000, 0]),
                        _ => (true, 0, 0, [false; 8], &[0x0000_0001_0000_0000]),
                    };
                put8(c, FL_MENU + MENU_COUNT, count);
                let flags90 = (r.next_u32() & !4) | if flag4 { 4 } else { 0 };
                put32(c, FL_MENU + MENU_FLAGS_90, flags90);
                put32(c, FL_MENU + MENU_LIST, r.next_u32());
                if case == 8 {
                    put32(c, CFG_ITEMS_LEN, 0);
                } else {
                    put32(c, CFG_ITEMS_LEN, 8);
                }
                for i in 0..8u32 {
                    let item = FL_ITEMS + 0x40 * i;
                    fill(c, &mut r, item, 0x40 / 4);
                    let bits =
                        (r.next_u32() & !0x20) | if nonselectable[i as usize] { 0x20 } else { 0 };
                    put32(c, item + OBJECT_FLAGS, bits);
                    if case != 8 {
                        put64(c, CFG_ITEMS + 8 * i, item as u64);
                    }
                }
                if !seq.is_empty() {
                    put32(c, CFG_SEQ_LEN, seq.len() as u32);
                    for (n, v) in seq.iter().enumerate() {
                        put64(c, CFG_SEQ + 8 * n as u32, *v);
                    }
                }
                let menu_full = high_bits(&mut r, seed) | FL_MENU as u64;
                c.g[A0][0] = menu_full;
                c.g[A1][0] = (r.next_u32() as u64 & !0xff) | start as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            forced_virtual,
            &[],
        );
    }
}
