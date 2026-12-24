//! `uimenu` (user interface), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uimenu-1`): the menu, pair and progress-object render/update/lifecycle bodies
//! of `src/ui/uimenu.cpp`.
//!
//! The UI objects stay in guest RAM at their real layouts, reached through the named offsets
//! below: the vtable pointer at `+0x8`, flags at `+0x14`, the optional screen at `+0x5c` (whose
//! owner is at `+0xd0`), child widgets at `+0x78`/`+0x7c` (or `+0x74`/`+0x78` on `cUIProgress`),
//! the screen offset floats at `+0x44`/`+0x48`, the menu selection/scroll bytes at
//! `+0x95`/`+0x96`/`+0x97`/`+0x98`, the pending selection at `+0xa4`, and the list node links,
//! vtable and flags at `+0x4`/`+0x8`/`+0x14`. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes, including the fifth argument
//! (`t0 = owner`) the original leaves in the widget notify calls and the `a3 = owner` lane of
//! the owner slot-0x98 calls. Virtual calls read the signed 16-bit delta and function pointer
//! from the real tables through `VSlot`.
//!
//! `UIMenu_FindFirstSelectable` is dispatcher-shaped in the generated body: the typed loop keeps
//! the two event back edges (`back_edge_unwinds` at `0x39b7e8` and `0x39b830`) and its adapter
//! hands non-entry resumes to the generated body with `jump_out`.
//!
//! Floats: the render translations use [`FpuF32`] addition in the old FPU operation order
//! (`x + self.x`, `y + self.y`).
//!
//! `cUIProgress_SetValue` (0x0039c428) keeps its 12-byte size vector in a lent `with_stack`
//! buffer: the background widget's virtual size getter (slot 0xa0) writes it, typed code scales
//! one axis and lends the same buffer to the knob's virtual size setter (slot 0xa8). That is a
//! real boundary (a virtual slot), so the buffer is an ABI view; the initial vector is the
//! static `D_004FF0D8`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, event back-edge timing (checks stay at the
//! old loop heads; native code charges no cycles), volatile FPU/V0 leftovers where the function
//! returns nothing. Kernel services: none (the callees are guest functions by address).

use crate::abi::{arg64, farg};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CUISCROLL_SET_RANGE: u32 = 0x0039_da20;
const UI_LIST_FIRST: u32 = 0x0039_7840;
const UI_LIST_NODE_IS_SENTINEL: u32 = 0x0039_7718;
const UI_LIST_GET_AT: u32 = 0x0039_7870;
const UI_OBJECT_GET_EVENT_THREAD: u32 = 0x0039_ff78;
const UI_SCREEN_START_THREAD: u32 = 0x0039_c870;
const UI_OBJECT_UPDATE_ANIM: u32 = 0x003a_0000;
const UI_OBJECT_DTOR: u32 = 0x0039_fc48;
const UI_OBJECT_LOAD: u32 = 0x0039_fe00;
const UI_ANIM_APPLY: u32 = 0x0039_75e0;
const UI_ANIM_ADVANCE: u32 = 0x0039_74b0;
const UI_MENU_SET_CURRENT_ITEM: u32 = 0x0039_ad38;

// --- Object layouts and field offsets. ---------------------------------------------------------

const VTABLE_PTR: u32 = 0x08;
const OBJECT_FLAGS: u32 = 0x14;
const OBJECT_SCREEN: u32 = 0x5c;
const SCREEN_OWNER: u32 = 0xd0;
const OWNER_STATE_FLAGS: u32 = 0x1c;

/// Screen-offset floats of a UI widget.
const UI_X: u32 = 0x44;
const UI_Y: u32 = 0x48;

/// Pair children.
const PAIR_CHILD_A: u32 = 0x78;
const PAIR_CHILD_B: u32 = 0x7c;

/// Menu fields.
const MENU_ATTR: u32 = 0x14;
const MENU_LIST: u32 = 0x74;
const MENU_FLAGS_90: u32 = 0x90;
const MENU_CURRENT: u32 = 0x95;
const MENU_COUNT: u32 = 0x96;
const MENU_VISIBLE: u32 = 0x97;
const MENU_TOP: u32 = 0x98;
const MENU_SCROLL: u32 = 0x9c;
const MENU_PENDING: u32 = 0xa4;

/// List node fields.
const LIST_NODE_NEXT: u32 = 0x04;
const LIST_NODE_VTABLE: u32 = 0x08;
const LIST_NODE_FLAGS: u32 = 0x14;

/// Progress-object fields.
const PROGRESS_ANIM: u32 = 0x0c;
const PROGRESS_ANIM_MODE: u32 = 0x10;
const PROGRESS_BACKGROUND: u32 = 0x74;
const PROGRESS_KNOB: u32 = 0x78;
const PROGRESS_VALUE: u32 = 0x7c;
const PROGRESS_NUM_VALUES: u32 = 0x80;
const PROGRESS_MAX: u32 = 0x84;

/// `cUIProgress` vtable installed by the destructor.
const C_UI_PROGRESS_VTABLE: u32 = 0x0049_4408;

// Vtable slot byte offsets (`{ i16 delta; i16; u32 fn }`).
const SLOT_DTOR: u32 = 0x08;
const SLOT_LIST_PRED: u32 = 0x10;
const SLOT_LIST_VISIT: u32 = 0x18;
const SLOT_SET_ACTIVE: u32 = 0x20;
const SLOT_SET_FOCUS: u32 = 0x38;
const SLOT_SET_VISIBLE: u32 = 0x48;
const SLOT_REFRESH_TEXT: u32 = 0x80;
const SLOT_RENDER: u32 = 0x88;
const SLOT_UPDATE: u32 = 0x98;
const SLOT_NOTIFY: u32 = 0xa0;
const SLOT_GET_SIZE: u32 = 0xa0;
const SLOT_SET_SIZE: u32 = 0xa8;

/// `D_004FF0D8`: the initial size vector (three floats) `cUIProgress_SetValue` starts from.
const PROGRESS_INITIAL_SIZE: u32 = 0x004f_f0d8;

/// Event back-edge heads.
const MENU_RENDER_LOOP_HEAD: u32 = 0x0039_b6f8;
const FIND_FIRST_ENTRY: u32 = 0x0039_b7b0;
const FIND_FIRST_END: u32 = 0x0039_b878;
const FIND_FIRST_LOOP_HEAD: u32 = 0x0039_b7e8;
const FIND_FIRST_RETURN_HEAD: u32 = 0x0039_b830;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.lwu(a) as u32)
}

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

/// Call the vtable slot at `slot_off` of object `obj` (vtable word at `obj + vt_off`), with
/// `args` in `a1..`.
fn vcall_args(c: &mut Cpu, obj: u64, vt_off: u32, slot_off: u32, args: &[u64]) -> R<u64> {
    let vt = c.lw((obj as u32).wrapping_add(vt_off));
    let slot = VSlot::read(c, vt, slot_off);
    assert!(args.len() <= 7);
    let mut regs = [0u64; 8];
    regs[0] = slot.this(obj);
    regs[1..1 + args.len()].copy_from_slice(args);
    call_full(c, slot.func as u32, regs)
}

/// `owner->vt[0xa0](owner + delta, menu, event, row, owner)`.
fn notify_menu(c: &mut Cpu, owner: u64, menu: u64, event: u64, row: u64) -> R<()> {
    vcall_args(
        c,
        owner,
        VTABLE_PTR,
        SLOT_NOTIFY,
        &[menu, event, row, owner],
    )?;
    Ok(())
}

// --- UIMenu_Render (0x0039b6a0). ---------------------------------------------------------------

/// `void UIMenu_Render(UIMenu* menu, float x, float y)` (0x0039b6a0): refresh the scroll range
/// when the menu has a scroll object, then walk the item list and forward the translated
/// position to every item whose flag bit 6 is set.
pub fn ui_menu_render(c: &mut Cpu, this: u64, x: FpuF32, y: FpuF32) -> R<()> {
    let me = this as u32;
    let scroll = c.lw(me.wrapping_add(MENU_SCROLL));
    if scroll != 0 {
        let a1 = c.lbu(me.wrapping_add(MENU_TOP));
        let a2 = c.lbu(me.wrapping_add(MENU_VISIBLE));
        let a3 = c.lbu(me.wrapping_add(MENU_COUNT));
        call_args(c, CUISCROLL_SET_RANGE, &[scroll, a1, a2, a3])?;
    }
    let list = sx(me.wrapping_add(MENU_LIST));
    let mut node = call_args(c, UI_LIST_FIRST, &[list])?;
    if node == 0 {
        return Ok(());
    }
    let mut flags = rd32(c, (node as u32).wrapping_add(LIST_NODE_FLAGS));
    loop {
        if (flags >> 6) & 1 != 0 {
            let vt = c.lw((node as u32).wrapping_add(LIST_NODE_VTABLE));
            let slot = VSlot::read(c, vt, SLOT_RENDER);
            let px = rd_f32(c, me.wrapping_add(UI_X)) + x;
            let py = rd_f32(c, me.wrapping_add(UI_Y)) + y;
            c.f[12] = px.0;
            c.f[13] = py.0;
            call_args(c, slot.func as u32, &[slot.this(node)])?;
        }
        node = c.lw((node as u32).wrapping_add(LIST_NODE_NEXT));
        if call_args(c, UI_LIST_NODE_IS_SENTINEL, &[node])? != 0 {
            break;
        }
        flags = rd32(c, (node as u32).wrapping_add(LIST_NODE_FLAGS));
        if event_due(c) {
            deliver_event_here(c, MENU_RENDER_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- UIMenu_FindFirstSelectable (0x0039b7b0). --------------------------------------------------

/// `u8 UIMenu_FindFirstSelectable(UIMenu* menu, u8 start)` (0x0039b7b0): the first enabled list
/// entry from `start` (0xff starts at 0), or 0xff. Returns the byte in `v0`.
pub fn ui_menu_find_first_selectable(c: &mut Cpu, this: u64, start: u64) -> R<u64> {
    let me = this as u32;
    let start = start & 0xff;
    let mut i = if start == 0xff { 0 } else { start };
    if i >= c.lbu(me.wrapping_add(MENU_COUNT)) {
        return Ok(0xff);
    }
    loop {
        let list = sx(me.wrapping_add(MENU_LIST));
        let item = call_args(c, UI_LIST_GET_AT, &[list, i])?;
        let flags = rd32(c, me.wrapping_add(MENU_FLAGS_90));
        if flags & 4 == 0 {
            let item_flags = rd32(c, (item as u32).wrapping_add(LIST_NODE_FLAGS));
            if (item_flags >> 5) & 1 == 0 {
                if back_edge_unwinds(c, FIND_FIRST_RETURN_HEAD) {
                    return Err(Unwound);
                }
                return Ok(i);
            }
        } else {
            let screen = c.lw(me.wrapping_add(OBJECT_SCREEN));
            let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
            let vt = c.lw((owner as u32).wrapping_add(VTABLE_PTR));
            let slot = VSlot::read(c, vt, SLOT_NOTIFY);
            let mut regs = [0u64; 8];
            regs[0] = slot.this(owner);
            regs[1] = this;
            regs[2] = 1;
            regs[3] = i;
            regs[4] = owner;
            if call_full(c, slot.func as u32, regs)? != 0 {
                return Ok(i);
            }
        }
        let next = sx(i.wrapping_add(1) as u32);
        i = next & 0xff;
        if i < c.lbu(me.wrapping_add(MENU_COUNT)) {
            if back_edge_unwinds(c, FIND_FIRST_LOOP_HEAD) {
                return Err(Unwound);
            }
            continue;
        }
        return Ok(0xff);
    }
}

// --- UIPair_v04 (0x0039bad0). ------------------------------------------------------------------

/// `void UIPair_v04(UIPair* pair, int on)` (0x0039bad0): store the pair's `on` flag (bit 1 of
/// `+0x14`) and notify the first child (no null check) and, when present, the second child
/// through vtable slot 0x20.
pub fn uipair_v04(c: &mut Cpu, this: u64, on: u64) -> R<()> {
    let me = this as u32;
    let flags = rd32(c, me.wrapping_add(OBJECT_FLAGS));
    let bit = if on > 0 { 2 } else { 0 };
    let child_a = c.lw(me.wrapping_add(PAIR_CHILD_A));
    wr32(c, me.wrapping_add(OBJECT_FLAGS), (flags & !2) | bit);
    vcall_args(c, child_a, VTABLE_PTR, SLOT_SET_ACTIVE, &[on])?;
    let child_b = c.lw(me.wrapping_add(PAIR_CHILD_B));
    if child_b != 0 {
        vcall_args(c, child_b, VTABLE_PTR, SLOT_SET_ACTIVE, &[on])?;
    }
    Ok(())
}

// --- UIPair_SetVisible (0x0039bb50). -----------------------------------------------------------

/// `void UIPair_SetVisible(UIPair* pair, int visible)` (0x0039bb50): store the visibility bit
/// (bit 6 of `+0x14`) and forward it through slot 0x48 of both present children.
pub fn ui_pair_set_visible(c: &mut Cpu, this: u64, on: u64) -> R<()> {
    let me = this as u32;
    let flags = rd32(c, me.wrapping_add(OBJECT_FLAGS));
    let bit = if on > 0 { 0x40 } else { 0 };
    let child_a = c.lw(me.wrapping_add(PAIR_CHILD_A));
    wr32(c, me.wrapping_add(OBJECT_FLAGS), (flags & !0x40) | bit);
    if child_a != 0 {
        vcall_args(c, child_a, VTABLE_PTR, SLOT_SET_VISIBLE, &[on])?;
    }
    let child_b = c.lw(me.wrapping_add(PAIR_CHILD_B));
    if child_b != 0 {
        vcall_args(c, child_b, VTABLE_PTR, SLOT_SET_VISIBLE, &[on])?;
    }
    Ok(())
}

// --- UIPair_SetFocus (0x0039bbd8). -------------------------------------------------------------

/// `void UIPair_SetFocus(UIPair* pair, int on)` (0x0039bbd8): store the focus bit (bit 4 of
/// `+0x14`), forward it to child A through slot 0x38, and for child B query its keyframer event
/// (`UIObject_GetEventThread`), play that frame on its screen when present, set the child's
/// focus and notify the screen owner's slot 0x98 with event 1 (on) or 2 (off).
pub fn ui_pair_set_focus(c: &mut Cpu, this: u64, on: u64) -> R<()> {
    let me = this as u32;
    let flags = rd32(c, me.wrapping_add(OBJECT_FLAGS));
    let bit = if on > 0 { 0x10 } else { 0 };
    let child_a = c.lw(me.wrapping_add(PAIR_CHILD_A));
    wr32(c, me.wrapping_add(OBJECT_FLAGS), (flags & !0x10) | bit);
    if child_a != 0 {
        vcall_args(c, child_a, VTABLE_PTR, SLOT_SET_FOCUS, &[on])?;
    }
    let child_b = c.lw(me.wrapping_add(PAIR_CHILD_B));
    if child_b == 0 {
        return Ok(());
    }
    if on != 0 {
        let ev = call_args(c, UI_OBJECT_GET_EVENT_THREAD, &[child_b, 0])?;
        if ev != 0xffff {
            let b_now = c.lw(me.wrapping_add(PAIR_CHILD_B));
            let screen = c.lw((b_now as u32).wrapping_add(OBJECT_SCREEN));
            if screen != 0 {
                call_args(c, UI_SCREEN_START_THREAD, &[screen, ev, 1])?;
            }
        }
        let b_after = c.lw(me.wrapping_add(PAIR_CHILD_B));
        vcall_args(c, b_after, VTABLE_PTR, SLOT_SET_FOCUS, &[1])?;
        let screen = c.lw(me.wrapping_add(OBJECT_SCREEN));
        let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
        let b_final = c.lw(me.wrapping_add(PAIR_CHILD_B));
        vcall_args(c, owner, VTABLE_PTR, SLOT_UPDATE, &[b_final, 1, owner])?;
    } else {
        let ev = call_args(c, UI_OBJECT_GET_EVENT_THREAD, &[child_b, 1])?;
        if ev != 0xffff {
            let b_now = c.lw(me.wrapping_add(PAIR_CHILD_B));
            let screen = c.lw((b_now as u32).wrapping_add(OBJECT_SCREEN));
            if screen != 0 {
                call_args(c, UI_SCREEN_START_THREAD, &[screen, ev, 1])?;
            }
        }
        let b_after = c.lw(me.wrapping_add(PAIR_CHILD_B));
        vcall_args(c, b_after, VTABLE_PTR, SLOT_SET_FOCUS, &[0])?;
        let screen = c.lw(me.wrapping_add(OBJECT_SCREEN));
        let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
        let b_final = c.lw(me.wrapping_add(PAIR_CHILD_B));
        vcall_args(c, owner, VTABLE_PTR, SLOT_UPDATE, &[b_final, 2, owner])?;
    }
    Ok(())
}

// --- UIPair_v03 (0x0039bd68). ------------------------------------------------------------------

/// `void* UIPair_v03(UIPair* pair, cListOperator* pred)` (0x0039bd68): the predicate traversal.
/// Returns the whole 64-bit `v0`: `pair` itself, the reloaded child A pointer, the next child's
/// traversal answer, or null.
pub fn ui_pair_v03(c: &mut Cpu, this: u64, pred: u64) -> R<u64> {
    let me = this as u32;
    if vcall_args(c, pred, 0, SLOT_LIST_PRED, &[this])? != 0 {
        return Ok(this);
    }
    let child_a = c.lw(me.wrapping_add(PAIR_CHILD_A));
    if child_a != 0 {
        let vt = c.lw((child_a as u32).wrapping_add(VTABLE_PTR));
        let slot = VSlot::read(c, vt, SLOT_LIST_VISIT);
        if call_args(c, slot.func as u32, &[slot.this(child_a), pred])? != 0 {
            return Ok(c.lw(me.wrapping_add(PAIR_CHILD_A)));
        }
    }
    let next = c.lw(me.wrapping_add(PAIR_CHILD_B));
    if next != 0 {
        let vt = c.lw((next as u32).wrapping_add(VTABLE_PTR));
        let slot = VSlot::read(c, vt, SLOT_LIST_VISIT);
        return call_args(c, slot.func as u32, &[slot.this(next), pred]);
    }
    Ok(0)
}

// --- UIPair_RefreshText (0x0039be10). ----------------------------------------------------------

/// `void UIPair_RefreshText(UIPair* pair)` (0x0039be10): call slot 0x80 of both present
/// children (child B's pointer is reloaded after child A's call).
pub fn ui_pair_refresh_text(c: &mut Cpu, this: u64) -> R<()> {
    let me = this as u32;
    let child_a = c.lw(me.wrapping_add(PAIR_CHILD_A));
    if child_a != 0 {
        vcall_args(c, child_a, VTABLE_PTR, SLOT_REFRESH_TEXT, &[])?;
    }
    let child_b = c.lw(me.wrapping_add(PAIR_CHILD_B));
    if child_b != 0 {
        vcall_args(c, child_b, VTABLE_PTR, SLOT_REFRESH_TEXT, &[])?;
    }
    Ok(())
}

// --- UIPair_FreeChildren (0x0039be70). ---------------------------------------------------------

/// `void UIPair_FreeChildren(UIPair* pair)` (0x39be70): destroy both present children (vtable
/// slot 1, argument 3) and clear each pointer after its destructor returns.
pub fn ui_pair_free_children(c: &mut Cpu, this: u64) -> R<()> {
    let me = this as u32;
    let child_a = c.lw(me.wrapping_add(PAIR_CHILD_A));
    if child_a != 0 {
        vcall_args(c, child_a, VTABLE_PTR, SLOT_DTOR, &[3])?;
        wr32(c, me.wrapping_add(PAIR_CHILD_A), 0);
    }
    let child_b = c.lw(me.wrapping_add(PAIR_CHILD_B));
    if child_b != 0 {
        vcall_args(c, child_b, VTABLE_PTR, SLOT_DTOR, &[3])?;
        wr32(c, me.wrapping_add(PAIR_CHILD_B), 0);
    }
    Ok(())
}

// --- UIPair_Render (0x0039c130). ---------------------------------------------------------------

/// `void UIPair_Render(UIPair* pair, float x, float y)` (0x39c130): render both present
/// children at the pair's translated position; child B's pointer and both offsets are reloaded
/// after child A's call.
pub fn ui_pair_render(c: &mut Cpu, this: u64, x: FpuF32, y: FpuF32) -> R<()> {
    let me = this as u32;
    let child_a = c.lw(me.wrapping_add(PAIR_CHILD_A));
    if child_a != 0 {
        let px = x + rd_f32(c, me.wrapping_add(UI_X));
        let py = y + rd_f32(c, me.wrapping_add(UI_Y));
        c.f[12] = px.0;
        c.f[13] = py.0;
        vcall_args(c, child_a, VTABLE_PTR, SLOT_RENDER, &[])?;
    }
    let child_b = c.lw(me.wrapping_add(PAIR_CHILD_B));
    if child_b != 0 {
        let px = x + rd_f32(c, me.wrapping_add(UI_X));
        let py = y + rd_f32(c, me.wrapping_add(UI_Y));
        c.f[12] = px.0;
        c.f[13] = py.0;
        vcall_args(c, child_b, VTABLE_PTR, SLOT_RENDER, &[])?;
    }
    Ok(())
}

// --- UIPair_UpdateAnim (0x0039c1c8). -----------------------------------------------------------

/// `void UIPair_UpdateAnim(UIPair* pair, u16 ev)` (0x39c1c8): advance the pair itself
/// (`UIObject_UpdateAnim`) and both children through slot 0x98.
pub fn ui_pair_update_anim(c: &mut Cpu, this: u64, ev_arg: u64) -> R<()> {
    let me = this as u32;
    let ev = ev_arg & 0xffff;
    call_args(c, UI_OBJECT_UPDATE_ANIM, &[this, ev])?;
    let child_a = c.lw(me.wrapping_add(PAIR_CHILD_A));
    if child_a != 0 {
        vcall_args(c, child_a, VTABLE_PTR, SLOT_UPDATE, &[ev])?;
    }
    let child_b = c.lw(me.wrapping_add(PAIR_CHILD_B));
    if child_b != 0 {
        vcall_args(c, child_b, VTABLE_PTR, SLOT_UPDATE, &[ev])?;
    }
    Ok(())
}

// --- cUIProgress_dtor (0x0039c240). ------------------------------------------------------------

/// `void cUIProgress_dtor(cUIProgress* self, int flags)` (0x39c240): install the vtable,
/// destroy the background (`+0x74`) and knob (`+0x78`) children through slot 1 with argument
/// 3, then run `UIObject_dtor(self, flags)`.
pub fn c_ui_progress_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let me = this as u32;
    wr32(c, me.wrapping_add(VTABLE_PTR), C_UI_PROGRESS_VTABLE);
    let background = c.lw(me.wrapping_add(PROGRESS_BACKGROUND));
    if background != 0 {
        vcall_args(c, background, VTABLE_PTR, SLOT_DTOR, &[3])?;
    }
    let knob = c.lw(me.wrapping_add(PROGRESS_KNOB));
    if knob != 0 {
        vcall_args(c, knob, VTABLE_PTR, SLOT_DTOR, &[3])?;
    }
    call_args(c, UI_OBJECT_DTOR, &[this, flags])?;
    Ok(())
}

// --- cUIProgress_Load (0x0039c2c8). ------------------------------------------------------------

/// `void cUIProgress_Load(cUIProgress* self, void* data)` (0x39c2c8): forward both arguments
/// to `UIObject_Load`, then set the range words at `+0x80` (10) and `+0x84` (100).
pub fn cui_progress_load(c: &mut Cpu, this: u64, data: u64) -> R<()> {
    let me = this as u32;
    call_args(c, UI_OBJECT_LOAD, &[this, data])?;
    wr32(c, me.wrapping_add(PROGRESS_MAX), 0x64);
    wr32(c, me.wrapping_add(PROGRESS_NUM_VALUES), 0x0a);
    Ok(())
}

// --- cUIProgress_SetValue (0x0039c428). --------------------------------------------------------

/// Run `f` with `bytes` of scratch below the stack pointer, restoring `sp` on success.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// `void cUIProgress_SetValue(cUIProgress* self, int pos)` (0x39c428): store the value, start
/// from the static size vector, let the background (`+0x74`) overwrite it through slot 0xa0,
/// scale x (attribute bit 0 clear) or y (set) by `value / numValues` and hand the vector to the
/// knob (`+0x78`) through slot 0xa8. No knob or no `numValues`: nothing is handed over.
pub fn cui_progress_set_value(c: &mut Cpu, this: u64, value: u64) -> R<()> {
    let me = this as u32;
    wr32(c, me.wrapping_add(PROGRESS_VALUE), value as u32);
    let background = c.lw(me.wrapping_add(PROGRESS_BACKGROUND));
    let initial = [
        rd32(c, PROGRESS_INITIAL_SIZE),
        rd32(c, PROGRESS_INITIAL_SIZE.wrapping_add(4)),
        rd32(c, PROGRESS_INITIAL_SIZE.wrapping_add(8)),
    ];
    // Real boundary: `buf` is the 12-byte size vector lent to the background's virtual size
    // getter (it writes it), read back here and lent to the knob's virtual size setter.
    with_stack(c, 0x10, |c, buf| {
        for (i, word) in initial.into_iter().enumerate() {
            wr32(c, buf.wrapping_add(4 * i as u32), word);
        }
        if background != 0 {
            vcall_args(c, background, VTABLE_PTR, SLOT_GET_SIZE, &[sx(buf)])?;
        }
        let knob = c.lw(me.wrapping_add(PROGRESS_KNOB));
        if knob == 0 {
            return Ok(());
        }
        let count = rd32(c, me.wrapping_add(PROGRESS_NUM_VALUES));
        if count == 0 {
            return Ok(());
        }
        let fraction = FpuF32::from_i32(rd32(c, me.wrapping_add(PROGRESS_VALUE)) as i32)
            .div(FpuF32::from_i32(count as i32));
        let axis = if rd32(c, me.wrapping_add(OBJECT_FLAGS)) & 1 == 0 {
            0
        } else {
            4
        };
        let scaled = rd_f32(c, buf.wrapping_add(axis)) * fraction;
        wr32(c, buf.wrapping_add(axis), scaled.0);
        let knob = c.lw(me.wrapping_add(PROGRESS_KNOB));
        vcall_args(c, knob, VTABLE_PTR, SLOT_SET_SIZE, &[sx(buf)])?;
        Ok(())
    })
}

// --- cUIProgress_Render (0x0039c300). ----------------------------------------------------------

/// `void cUIProgress_Render(cUIProgress* self, float x, float y)` (0x39c300): when both the
/// background and knob exist, render both at `(x + self.x, y + self.y)` through slot 0x88.
pub fn cui_progress_render(c: &mut Cpu, this: u64, x: FpuF32, y: FpuF32) -> R<()> {
    let me = this as u32;
    let background = c.lw(me.wrapping_add(PROGRESS_BACKGROUND));
    if background == 0 {
        return Ok(());
    }
    if c.lw(me.wrapping_add(PROGRESS_KNOB)) == 0 {
        return Ok(());
    }
    let px = x + rd_f32(c, me.wrapping_add(UI_X));
    let py = y + rd_f32(c, me.wrapping_add(UI_Y));
    c.f[12] = px.0;
    c.f[13] = py.0;
    vcall_args(c, background, VTABLE_PTR, SLOT_RENDER, &[])?;
    let knob = c.lw(me.wrapping_add(PROGRESS_KNOB));
    c.f[12] = px.0;
    c.f[13] = py.0;
    vcall_args(c, knob, VTABLE_PTR, SLOT_RENDER, &[])?;
    Ok(())
}

// --- cUIProgress_UpdateAnim (0x0039c398). ------------------------------------------------------

/// `void cUIProgress_UpdateAnim(cUIProgress* self, u16 ev)` (0x39c398): advance the animation
/// object at `+0xc` (`UIAnim_Apply` then `UIAnim_Advance`, reloading it after Apply), then
/// update the knob (`+0x78`) and background (`+0x74`) through slot 0x98.
pub fn c_ui_progress_update_anim(c: &mut Cpu, this: u64, ev_arg: u64) -> R<()> {
    let me = this as u32;
    let ev = ev_arg & 0xffff;
    let anim = c.lw(me.wrapping_add(PROGRESS_ANIM));
    if anim != 0 {
        let mode = c.lbu(me.wrapping_add(PROGRESS_ANIM_MODE));
        call_args(c, UI_ANIM_APPLY, &[anim, this, mode, ev])?;
        let anim_after = c.lw(me.wrapping_add(PROGRESS_ANIM));
        let mode_after = c.lbu(me.wrapping_add(PROGRESS_ANIM_MODE));
        call_args(c, UI_ANIM_ADVANCE, &[anim_after, mode_after])?;
    }
    let knob = c.lw(me.wrapping_add(PROGRESS_KNOB));
    if knob != 0 {
        vcall_args(c, knob, VTABLE_PTR, SLOT_UPDATE, &[ev])?;
    }
    let background = c.lw(me.wrapping_add(PROGRESS_BACKGROUND));
    if background != 0 {
        vcall_args(c, background, VTABLE_PTR, SLOT_UPDATE, &[ev])?;
    }
    Ok(())
}

// --- UIMenu_SetSelection (0x0039b960). ---------------------------------------------------------

/// `void UIMenu_SetSelection(UIMenu* menu, u8 idx)` (0x39b960): select item `idx`. Menus whose
/// attribute bit 4 or screen-owner flag bit 5 is clear only store the pending index (`+0xa4`).
/// Otherwise the current index (`+0x95`) is set, the top (`+0x98`) is scrolled with owner
/// notifications (3/4 below, 2/4 above), and the visible list item becomes the current item.
pub fn ui_menu_set_selection(c: &mut Cpu, this: u64, idx_arg: u64) -> R<()> {
    let me = this as u32;
    let idx = idx_arg & 0xff;
    if (rd32(c, me.wrapping_add(MENU_ATTR)) >> 4) & 1 == 0 {
        c.sb(me.wrapping_add(MENU_PENDING), idx);
        return Ok(());
    }
    let screen = c.lw(me.wrapping_add(OBJECT_SCREEN));
    let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
    if (rd32(c, (owner as u32).wrapping_add(OWNER_STATE_FLAGS)) >> 5) & 1 == 0 {
        c.sb(me.wrapping_add(MENU_PENDING), idx);
        return Ok(());
    }
    let top = c.lbu(me.wrapping_add(MENU_TOP));
    let visible = c.lbu(me.wrapping_add(MENU_VISIBLE));
    let limit = sx((top as u32).wrapping_add(visible as u32));
    let inside_bottom = (idx as i64) < (limit as i64);
    c.sb(me.wrapping_add(MENU_CURRENT), idx);
    if !inside_bottom {
        let new_top = (idx as u32).wrapping_sub(visible as u32).wrapping_add(1);
        c.sb(me.wrapping_add(MENU_TOP), new_top as u64);
        let first_owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
        notify_menu(c, first_owner, this, 3, (new_top & 0xff) as u64)?;
        let screen_after = c.lw(me.wrapping_add(OBJECT_SCREEN));
        let owner_after = c.lw((screen_after as u32).wrapping_add(SCREEN_OWNER));
        let top_after = c.lbu(me.wrapping_add(MENU_TOP));
        notify_menu(c, owner_after, this, 4, top_after)?;
    } else if idx < top {
        c.sb(me.wrapping_add(MENU_TOP), idx);
        let first_owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
        notify_menu(c, first_owner, this, 2, idx & 0xff)?;
        let screen_after = c.lw(me.wrapping_add(OBJECT_SCREEN));
        let owner_after = c.lw((screen_after as u32).wrapping_add(SCREEN_OWNER));
        let top_after = c.lbu(me.wrapping_add(MENU_TOP));
        notify_menu(c, owner_after, this, 4, top_after)?;
    }
    let top_final = c.lbu(me.wrapping_add(MENU_TOP));
    let list = sx(me.wrapping_add(MENU_LIST));
    let index = sx((idx as u32).wrapping_sub(top_final as u32));
    let item = call_args(c, UI_LIST_GET_AT, &[list, index])?;
    call_args(c, UI_MENU_SET_CURRENT_ITEM, &[this, item, 1])?;
    Ok(())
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

fn a_ui_menu_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_menu_render(c, arg64(c, 0), farg(c, 0), farg(c, 1));
    done_void(c, ra, r);
}

fn a_ui_menu_find_first_selectable(c: &mut Cpu) {
    if c.pc != FIND_FIRST_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, FIND_FIRST_ENTRY, FIND_FIRST_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = ui_menu_find_first_selectable(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_uipair_v04(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uipair_v04(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_pair_set_visible(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_set_visible(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_pair_set_focus(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_set_focus(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_pair_v03(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_v03(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_pair_refresh_text(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_refresh_text(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ui_pair_free_children(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_free_children(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ui_pair_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_render(c, arg64(c, 0), farg(c, 0), farg(c, 1));
    done_void(c, ra, r);
}

fn a_ui_pair_update_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_update_anim(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_ui_progress_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_progress_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cui_progress_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cui_progress_load(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cui_progress_set_value(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cui_progress_set_value(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cui_progress_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cui_progress_render(c, arg64(c, 0), farg(c, 0), farg(c, 1));
    done_void(c, ra, r);
}

fn a_c_ui_progress_update_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_progress_update_anim(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_menu_set_selection(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_menu_set_selection(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0039_c428,
        a_cui_progress_set_value,
        "cUIProgress_SetValue",
    ),
    (0x0039_b6a0, a_ui_menu_render, "UIMenu_Render"),
    (
        0x0039_b7b0,
        a_ui_menu_find_first_selectable,
        "UIMenu_FindFirstSelectable",
    ),
    (0x0039_bad0, a_uipair_v04, "UIPair_v04"),
    (0x0039_bb50, a_ui_pair_set_visible, "UIPair_SetVisible"),
    (0x0039_bbd8, a_ui_pair_set_focus, "UIPair_SetFocus"),
    (0x0039_bd68, a_ui_pair_v03, "UIPair_v03"),
    (0x0039_be10, a_ui_pair_refresh_text, "UIPair_RefreshText"),
    (0x0039_be70, a_ui_pair_free_children, "UIPair_FreeChildren"),
    (0x0039_c130, a_ui_pair_render, "UIPair_Render"),
    (0x0039_c1c8, a_ui_pair_update_anim, "UIPair_UpdateAnim"),
    (0x0039_c240, a_c_ui_progress_dtor, "cUIProgress_dtor"),
    (0x0039_c2c8, a_cui_progress_load, "cUIProgress_Load"),
    (0x0039_c300, a_cui_progress_render, "cUIProgress_Render"),
    (
        0x0039_c398,
        a_c_ui_progress_update_anim,
        "cUIProgress_UpdateAnim",
    ),
    (0x0039_b960, a_ui_menu_set_selection, "UIMenu_SetSelection"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uimenu`).
    const GATE: u32 = DATA + 0x4050;
    const MAGIC: u32 = 0x5e28_0008;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;

    const CFG_GETAT_LEN: u32 = CFG;
    const CFG_SENTINEL: u32 = CFG + 4;
    const CFG_FIRST_RET: u32 = CFG + 0x08;
    const CFG_EVENT_OFF: u32 = CFG + 0x10;
    const CFG_EVENT_ON: u32 = CFG + 0x18;
    const CFG_GETAT_TABLE: u32 = CFG + 0x20;
    const CFG_FORCE: u32 = CFG + 0x100;
    const CFG_SEQ_LEN: u32 = CFG + 0x180;
    const CFG_SEQ_CTR: u32 = CFG + 0x1c0;
    const CFG_SEQ: u32 = CFG + 0x200;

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

    fn high64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, salt: u32) -> Rng {
        install_fakes();
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt as u64, 0);
        c.pc = entry;
        put32(c, GATE, MAGIC);
        r
    }

    fn zero_inputs(c: &mut Cpu) {
        for reg in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[reg][0] = 0;
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_scroll_set_range(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_scroll_set_range),
                ssx3_ee::s13::f_0039da20__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_list_first(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_list_first),
                ssx3_ee::s13::f_00397840__generated,
            );
        }
        let value = c.bus.read64(CFG_FIRST_RET);
        answer(c, value);
    }

    fn fake_list_sentinel(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_list_sentinel),
                ssx3_ee::s13::f_00397718__generated,
            );
        }
        let node = c.g[A0][0] as u32;
        let sentinel = c.bus.read32(CFG_SENTINEL);
        answer(c, (node == sentinel) as u64);
    }

    fn fake_list_get_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_list_get_at),
                ssx3_ee::s13::f_00397870__generated,
            );
        }
        let index = c.g[A1][0] as u32;
        let len = c.bus.read32(CFG_GETAT_LEN);
        let item = if index < len {
            c.lw(CFG_GETAT_TABLE + 4 * index)
        } else {
            0
        };
        answer(c, item);
    }

    fn fake_event_thread(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_event_thread),
                ssx3_ee::s13::f_0039ff78__generated,
            );
        }
        let flag = c.g[A1][0] & 1;
        let ev = if flag == 0 {
            c.bus.read64(CFG_EVENT_OFF)
        } else {
            c.bus.read64(CFG_EVENT_ON)
        };
        answer(c, ev);
    }

    fn fake_screen_start_thread(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_screen_start_thread),
                ssx3_ee::s13::f_0039c870__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_object_update_anim(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_object_update_anim),
                ssx3_ee::s13::f_003a0000__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_object_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_object_dtor),
                ssx3_ee::s13::f_0039fc48__generated,
            );
        }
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
        answer(c, 0);
    }

    fn fake_anim_apply(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_anim_apply),
                ssx3_ee::s13::f_003975e0__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_anim_advance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_anim_advance),
                ssx3_ee::s13::f_003974b0__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_set_current_item(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_current_item),
                ssx3_ee::s13::f_0039ad38__generated,
            );
        }
        answer(c, 0);
    }

    // The background's virtual size getter writes the fixture vector to `a1`; the knob's virtual
    // size setter copies the 12-byte vector it was lent to the fixture (and counts the call).
    const SV_GET: u32 = F + 0x28500;
    const SV_OUT: u32 = F + 0x28520;

    fn fake_get_size_vec(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_size_vec),
                ssx3_ee::s13::f_0039ff50__generated,
            );
        }
        let out = c.g[A1][0] as u32;
        for i in 0..3u32 {
            let w = c.bus.read32(SV_GET + 4 * i);
            c.bus.write32(out + 4 * i, w);
        }
        answer(c, 0);
    }

    fn fake_set_size_vec(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_size_vec),
                ssx3_ee::s13::f_0039c778__generated,
            );
        }
        let src = c.g[A1][0] as u32;
        for i in 0..3u32 {
            let w = c.bus.read32(src + 4 * i);
            c.bus.write32(SV_OUT + 4 * i, w);
        }
        let n = c.bus.read32(SV_OUT + 0xc);
        c.bus.write32(SV_OUT + 0xc, n + 1);
        answer(c, 0);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039DA20),
                fake_scroll_set_range,
                prev_cell(fake_scroll_set_range),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397840),
                fake_list_first,
                prev_cell(fake_list_first),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397718),
                fake_list_sentinel,
                prev_cell(fake_list_sentinel),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397870),
                fake_list_get_at,
                prev_cell(fake_list_get_at),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FF78),
                fake_event_thread,
                prev_cell(fake_event_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C870),
                fake_screen_start_thread,
                prev_cell(fake_screen_start_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A0000),
                fake_object_update_anim,
                prev_cell(fake_object_update_anim),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FC48),
                fake_object_dtor,
                prev_cell(fake_object_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FE00),
                fake_object_load,
                prev_cell(fake_object_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003975E0),
                fake_anim_apply,
                prev_cell(fake_anim_apply),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003974B0),
                fake_anim_advance,
                prev_cell(fake_anim_advance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039AD38),
                fake_set_current_item,
                prev_cell(fake_set_current_item),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FF50),
                fake_get_size_vec,
                prev_cell(fake_get_size_vec),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C778),
                fake_set_size_vec,
                prev_cell(fake_set_size_vec),
            );
        });
    }

    /// Controlled answers for synthetic vtable targets `FAKE + 0x10 * i`: a fixed 64-bit word at
    /// `CFG_FORCE + 8*i`, or, when `CFG_SEQ_LEN + 4*i` is nonzero, successive 64-bit words from
    /// `CFG_SEQ + (8*i + n)*8` (counted in `CFG_SEQ_CTR + 4*i`).
    fn forced_virtual(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let target = r[0] as u32;
        if !(FAKE..FAKE + 0x100).contains(&target) || (target - FAKE) % 0x10 != 0 {
            return Map::Keep;
        }
        let index = (target - FAKE) / 0x10;
        let len = c.bus.read32(CFG_SEQ_LEN + 4 * index);
        let answer = if len == 0 {
            c.bus.read64(CFG_FORCE + 8 * index)
        } else {
            let n = c.bus.read32(CFG_SEQ_CTR + 4 * index);
            c.bus.write32(CFG_SEQ_CTR + 4 * index, n.wrapping_add(1));
            if n < len {
                c.bus.read64(CFG_SEQ + (8 * index + n) * 8)
            } else {
                0
            }
        };
        Map::AsWith(*r, answer)
    }

    // --- UIMenu_Render. -----------------------------------------------------------------------
    // Branches reached: scroll object present/absent; empty list; one/two nodes; node flag bit 6
    // clear/set; sentinel end; signed vtable deltas; edge float additions in call arguments.
    // The event back edge is checked but not due in the 60 Hz boundary fixtures.

    const R_SELF: u32 = F + 0x1000;
    const R_NODE0: u32 = F + 0x1100;
    const R_NODE1: u32 = F + 0x1200;
    const R_SENT: u32 = F + 0x1300;
    const R_VT: u32 = F + 0x1400;
    const R_SCROLL: u32 = F + 0x1500;

    fn old_ui_menu_render(c: &mut Cpu) {
        ssx3_ee::s13::f_0039b6a0__generated(c);
    }

    fn new_ui_menu_render(c: &mut Cpu) {
        a_ui_menu_render(c);
    }

    #[test]
    fn ui_menu_render_boundary() {
        fakes::boundary(old_ui_menu_render, new_ui_menu_render, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0039_b6a0, 0x39_b6a0);
            fill(c, &mut r, R_SELF, 0x100 / 4);
            fill(c, &mut r, R_NODE0, 0x40 / 4);
            fill(c, &mut r, R_NODE1, 0x40 / 4);
            put32(c, R_SELF + UI_X, r.edge_f32());
            put32(c, R_SELF + UI_Y, r.edge_f32());
            put32(
                c,
                R_SELF + MENU_SCROLL,
                if seed % 3 == 0 { 0 } else { R_SCROLL },
            );
            put8(c, R_SELF + MENU_COUNT, r.next_u32() as u8);
            put8(c, R_SELF + MENU_VISIBLE, r.next_u32() as u8);
            put8(c, R_SELF + MENU_TOP, r.next_u32() as u8);
            put32(c, R_SELF + MENU_LIST, R_NODE0);
            let (first, enabled0, enabled1, two_nodes) = match seed % 6 {
                0 => (0u32, false, false, false),
                1 => (R_NODE0, true, false, false),
                2 => (R_NODE0, false, false, false),
                3 => (R_NODE0, true, false, true),
                4 => (R_NODE0, false, true, true),
                _ => (R_NODE0, true, false, false),
            };
            put64(c, CFG_FIRST_RET, first as u64);
            put32(c, CFG_SENTINEL, R_SENT);
            slot(
                c,
                R_VT,
                SLOT_RENDER,
                delta_for(seed, &mut r),
                fake_target(0),
            );
            if first != 0 {
                put32(
                    c,
                    R_NODE0 + LIST_NODE_NEXT,
                    if two_nodes { R_NODE1 } else { R_SENT },
                );
                put32(c, R_NODE0 + LIST_NODE_VTABLE, R_VT);
                let f0 = (r.next_u32() & !0x40) | (if enabled0 { 0x40 } else { 0 });
                put32(c, R_NODE0 + LIST_NODE_FLAGS, f0);
                if two_nodes {
                    put32(c, R_NODE1 + LIST_NODE_NEXT, R_SENT);
                    put32(c, R_NODE1 + LIST_NODE_VTABLE, R_VT);
                    let f1 = (r.next_u32() & !0x40) | (if enabled1 { 0x40 } else { 0 });
                    put32(c, R_NODE1 + LIST_NODE_FLAGS, f1);
                }
            }
            let high = if seed % 5 == 0 { high64(&mut r) } else { 0 };
            zero_inputs(c);
            c.g[A0][0] = high | R_SELF as u64;
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- UIMenu_FindFirstSelectable. ----------------------------------------------------------
    // Branches reached: start 0xff versus a start byte; start past the count (early 0xff); the
    // flag-4-clear item enabled/disabled paths (return current index, advance and end at 0xff);
    // the flag-4-set notify path (nonzero return, zero sequence then nonzero, zero to the end,
    // fixed nonzero); whole 64-bit self/predicate args; signed deltas. Event back edges are
    // checked but not due in the boundary fixtures; non-entry resumes are not exercised.

    const FF_SELF: u32 = F + 0x4000;
    const FF_SCREEN: u32 = F + 0x4100;
    const FF_OWNER: u32 = F + 0x4200;
    const FF_VT: u32 = F + 0x4300;
    const FF_ITEMS: u32 = F + 0x4400;
    const FF_LIST: u32 = F + 0x4f00;

    fn old_ui_menu_find_first_selectable(c: &mut Cpu) {
        ssx3_ee::s13::f_0039b7b0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ui_menu_find_first_selectable(c: &mut Cpu) {
        a_ui_menu_find_first_selectable(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn ui_menu_find_first_selectable_boundary() {
        fakes::boundary_mapped(
            old_ui_menu_find_first_selectable,
            new_ui_menu_find_first_selectable,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_b7b0, 0x39_b7b0);
                fill(c, &mut r, FF_SELF, 0x100 / 4);
                let scenario = seed % 8;
                let (start, count, flag4, selectable) = match scenario {
                    0 => (0xffu64, 4u8, false, [false, true, false, false]),
                    1 => (2, 4, false, [false, false, true, false]),
                    2 => (4, 3, false, [true, true, true, true]),
                    3 => (0, 4, false, [false, false, false, false]),
                    4 => (0, 4, true, [true, true, true, true]),
                    5 => (0, 4, true, [true, true, true, true]),
                    6 => (1, 4, true, [true, true, true, true]),
                    _ => (0, 4, true, [true, true, true, true]),
                };
                put8(c, FF_SELF + MENU_COUNT, count);
                let flags90 = (r.next_u32() & !4) | (if flag4 { 4 } else { 0 });
                put32(c, FF_SELF + MENU_FLAGS_90, flags90);
                put32(c, FF_SELF + OBJECT_SCREEN, FF_SCREEN);
                put32(c, FF_SELF + MENU_LIST, FF_LIST);
                put32(c, FF_SCREEN + SCREEN_OWNER, FF_OWNER);
                put32(c, FF_OWNER + VTABLE_PTR, FF_VT);
                slot(
                    c,
                    FF_VT,
                    SLOT_NOTIFY,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                put32(c, CFG_GETAT_LEN, 8);
                for i in 0..4u32 {
                    let item = FF_ITEMS + 0x20 * i;
                    let iflags =
                        (r.next_u32() & !0x20) | (if selectable[i as usize] { 0 } else { 0x20 });
                    put32(c, item + LIST_NODE_FLAGS, iflags);
                    put32(c, CFG_GETAT_TABLE + 4 * i, item);
                }
                match scenario {
                    4 => put64(c, CFG_FORCE, 7),
                    5 => {
                        put32(c, CFG_SEQ_LEN, 3);
                        put64(c, CFG_SEQ, 0);
                        put64(c, CFG_SEQ + 8, 0);
                        put64(c, CFG_SEQ + 16, 7);
                    }
                    6 => put64(c, CFG_FORCE, 0),
                    7 => put64(c, CFG_FORCE, 5),
                    _ => {}
                }
                let high = if seed % 3 == 0 { high64(&mut r) } else { 0 };
                zero_inputs(c);
                c.g[A0][0] = high | FF_SELF as u64;
                c.g[A1][0] = (r.next_u32() as u64 & !0xff) | start;
            },
            forced_virtual,
            &[],
        );
    }

    // --- UIPair_v04. --------------------------------------------------------------------------
    // Branches reached: on zero/one/other/high-bit-only/random whole 64-bit values (truthiness
    // and forwarded a1); flags word bit 1 set and clear while other bits survive; second child
    // present/absent; signed deltas.

    const V04_PAIR: u32 = F + 0x6000;
    const V04_A: u32 = F + 0x6100;
    const V04_B: u32 = F + 0x6200;
    const V04_VTA: u32 = F + 0x6300;
    const V04_VTB: u32 = F + 0x6400;

    fn old_uipair_v04(c: &mut Cpu) {
        ssx3_ee::s13::f_0039bad0__generated(c);
    }

    fn new_uipair_v04(c: &mut Cpu) {
        a_uipair_v04(c);
    }

    #[test]
    fn uipair_v04_boundary() {
        fakes::boundary(old_uipair_v04, new_uipair_v04, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0039_bad0, 0x39_bad0);
            fill(c, &mut r, V04_PAIR, 0x100 / 4);
            fill(c, &mut r, V04_A, 0x20 / 4);
            fill(c, &mut r, V04_B, 0x20 / 4);
            slot(
                c,
                V04_VTA,
                SLOT_SET_ACTIVE,
                delta_for(seed, &mut r),
                fake_target(0),
            );
            slot(
                c,
                V04_VTB,
                SLOT_SET_ACTIVE,
                delta_for(seed, &mut r),
                fake_target(1),
            );
            put32(c, V04_A + VTABLE_PTR, V04_VTA);
            put32(c, V04_B + VTABLE_PTR, V04_VTB);
            put32(c, V04_PAIR + PAIR_CHILD_A, V04_A);
            put32(
                c,
                V04_PAIR + PAIR_CHILD_B,
                if seed % 4 == 0 { 0 } else { V04_B },
            );
            let on = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0x0000_0001_0000_0000,
                4 => 0xffff_ffff_0000_0000,
                _ => full64(&mut r),
            };
            let high = if seed % 5 == 0 { high64(&mut r) } else { 0 };
            zero_inputs(c);
            c.g[A0][0] = high | V04_PAIR as u64;
            c.g[A1][0] = on;
        });
    }

    // --- UIPair_SetVisible. -------------------------------------------------------------------
    // Branches reached: visibility clear/set, flags word bit 6 while other bits survive; all four
    // child-present combinations; whole 64-bit on values; signed deltas.

    const VIS_PAIR: u32 = F + 0x8000;
    const VIS_A: u32 = F + 0x8100;
    const VIS_B: u32 = F + 0x8200;
    const VIS_VTA: u32 = F + 0x8300;
    const VIS_VTB: u32 = F + 0x8400;

    fn old_ui_pair_set_visible(c: &mut Cpu) {
        ssx3_ee::s13::f_0039bb50__generated(c);
    }

    fn new_ui_pair_set_visible(c: &mut Cpu) {
        a_ui_pair_set_visible(c);
    }

    #[test]
    fn ui_pair_set_visible_boundary() {
        fakes::boundary(
            old_ui_pair_set_visible,
            new_ui_pair_set_visible,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_bb50, 0x39_bb50);
                fill(c, &mut r, VIS_PAIR, 0x100 / 4);
                fill(c, &mut r, VIS_A, 0x20 / 4);
                fill(c, &mut r, VIS_B, 0x20 / 4);
                slot(
                    c,
                    VIS_VTA,
                    SLOT_SET_VISIBLE,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                slot(
                    c,
                    VIS_VTB,
                    SLOT_SET_VISIBLE,
                    delta_for(seed, &mut r),
                    fake_target(1),
                );
                put32(c, VIS_A + VTABLE_PTR, VIS_VTA);
                put32(c, VIS_B + VTABLE_PTR, VIS_VTB);
                let combo = seed % 4;
                put32(
                    c,
                    VIS_PAIR + PAIR_CHILD_A,
                    if combo == 1 || combo == 3 { 0 } else { VIS_A },
                );
                put32(
                    c,
                    VIS_PAIR + PAIR_CHILD_B,
                    if combo == 2 || combo == 3 { 0 } else { VIS_B },
                );
                let on = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0x0000_0001_0000_0000,
                    4 => 0xffff_ffff_0000_0000,
                    _ => full64(&mut r),
                };
                let high = if seed % 5 == 0 { high64(&mut r) } else { 0 };
                zero_inputs(c);
                c.g[A0][0] = high | VIS_PAIR as u64;
                c.g[A1][0] = on;
            },
        );
    }

    // --- UIPair_SetFocus. ---------------------------------------------------------------------
    // Branches reached: focus clear/set; child A/B null or present; on zero/one/high-bit-only/
    // random; for child B on and off paths, event thread returning 0xffff, a small id, a
    // high-word-nonzero id with low 0xffff, and zero; child screen null/nonzero; signed deltas.

    const FOC_PAIR: u32 = F + 0xa000;
    const FOC_A: u32 = F + 0xa100;
    const FOC_B: u32 = F + 0xa200;
    const FOC_SCREEN: u32 = F + 0xa300;
    const FOC_OWNER: u32 = F + 0xa400;
    const FOC_VTA: u32 = F + 0xa500;
    const FOC_VTB: u32 = F + 0xa600;
    const FOC_VTO: u32 = F + 0xa700;

    fn old_ui_pair_set_focus(c: &mut Cpu) {
        ssx3_ee::s13::f_0039bbd8__generated(c);
    }

    fn new_ui_pair_set_focus(c: &mut Cpu) {
        a_ui_pair_set_focus(c);
    }

    #[test]
    fn ui_pair_set_focus_boundary() {
        fakes::boundary(
            old_ui_pair_set_focus,
            new_ui_pair_set_focus,
            70,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_bbd8, 0x39_bbd8);
                fill(c, &mut r, FOC_PAIR, 0x100 / 4);
                fill(c, &mut r, FOC_A, 0x20 / 4);
                fill(c, &mut r, FOC_B, 0x20 / 4);
                fill(c, &mut r, FOC_SCREEN, 0x20 / 4);
                fill(c, &mut r, FOC_OWNER, 0x20 / 4);
                slot(
                    c,
                    FOC_VTA,
                    SLOT_SET_FOCUS,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                slot(
                    c,
                    FOC_VTB,
                    SLOT_SET_FOCUS,
                    delta_for(seed, &mut r),
                    fake_target(1),
                );
                slot(
                    c,
                    FOC_VTO,
                    SLOT_UPDATE,
                    delta_for(seed, &mut r),
                    fake_target(2),
                );
                put32(c, FOC_A + VTABLE_PTR, FOC_VTA);
                put32(c, FOC_B + VTABLE_PTR, FOC_VTB);
                put32(
                    c,
                    FOC_B + OBJECT_SCREEN,
                    if seed % 3 == 0 { 0 } else { FOC_SCREEN },
                );
                put32(c, FOC_SCREEN + SCREEN_OWNER, FOC_OWNER);
                put32(c, FOC_OWNER + VTABLE_PTR, FOC_VTO);
                put32(
                    c,
                    FOC_PAIR + PAIR_CHILD_A,
                    if seed % 5 == 0 { 0 } else { FOC_A },
                );
                put32(
                    c,
                    FOC_PAIR + PAIR_CHILD_B,
                    if seed % 6 == 0 { 0 } else { FOC_B },
                );
                put32(c, FOC_PAIR + OBJECT_SCREEN, FOC_SCREEN);
                let ev_vals = [
                    0xffffu64,
                    0x1234,
                    0x0000_0001_0000_ffff,
                    0,
                    0x8000_0000_0000_0001,
                ];
                put64(c, CFG_EVENT_OFF, ev_vals[(seed % 5) as usize]);
                put64(c, CFG_EVENT_ON, ev_vals[((seed / 5 + 1) % 5) as usize]);
                let on = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0x0000_0001_0000_0000,
                    4 => 0xffff_ffff_0000_0000,
                    5 => high64(&mut r),
                    _ => full64(&mut r),
                };
                let high = if seed % 4 == 0 { high64(&mut r) } else { 0 };
                zero_inputs(c);
                c.g[A0][0] = high | FOC_PAIR as u64;
                c.g[A1][0] = on;
            },
        );
    }

    // --- UIPair_v03. --------------------------------------------------------------------------
    // Branches reached: predicate nonzero (returns whole self); predicate zero with child A
    // null/present; child traversal nonzero (returns reloaded child pointer) and zero; next child
    // null/present; tail visit returning zero, a pointer, high-word-nonzero values; signed
    // deltas; the bogus vtable word at pred+8 is not selected.

    const V03_SELF: u32 = F + 0xe000;
    const V03_PRED: u32 = F + 0xe100;
    const V03_CHILD: u32 = F + 0xe200;
    const V03_NEXT: u32 = F + 0xe300;
    const V03_VTP: u32 = F + 0xe400;
    const V03_VTC: u32 = F + 0xe500;
    const V03_VTN: u32 = F + 0xe600;
    const V03_PREDVT2: u32 = F + 0xe700;

    fn old_ui_pair_v03(c: &mut Cpu) {
        ssx3_ee::s13::f_0039bd68__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ui_pair_v03(c: &mut Cpu) {
        a_ui_pair_v03(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn ui_pair_v03_boundary() {
        fakes::boundary_mapped(
            old_ui_pair_v03,
            new_ui_pair_v03,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_bd68, 0x39_bd68);
                fill(c, &mut r, V03_SELF, 0x40 / 4);
                fill(c, &mut r, V03_PRED, 0x20 / 4);
                fill(c, &mut r, V03_CHILD, 0x20 / 4);
                fill(c, &mut r, V03_NEXT, 0x20 / 4);
                slot(
                    c,
                    V03_VTP,
                    SLOT_LIST_PRED,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                slot(
                    c,
                    V03_PREDVT2,
                    SLOT_LIST_PRED,
                    delta_for(seed, &mut r),
                    fake_target(9),
                );
                slot(
                    c,
                    V03_VTC,
                    SLOT_LIST_VISIT,
                    delta_for(seed, &mut r),
                    fake_target(1),
                );
                slot(
                    c,
                    V03_VTN,
                    SLOT_LIST_VISIT,
                    delta_for(seed, &mut r),
                    fake_target(2),
                );
                put32(c, V03_PRED, V03_VTP);
                put32(c, V03_PRED + 8, V03_PREDVT2);
                put32(c, V03_CHILD + VTABLE_PTR, V03_VTC);
                put32(c, V03_NEXT + VTABLE_PTR, V03_VTN);
                let scenario = seed % 8;
                let (child, next, pred_ret, child_ret, next_ret) = match scenario {
                    0 => (0u32, 0u32, 1u64, 0u64, 0u64),
                    1 => (0, 0, 0, 0, 0),
                    2 => (V03_CHILD, 0, 0, 0x0000_0001_0000_0000, 0),
                    3 => (V03_CHILD, 0, 0, 0, 0),
                    4 => (V03_CHILD, V03_NEXT, 0, 0, full64(&mut r)),
                    5 => (0, V03_NEXT, 0, 0, 0x1234),
                    6 => (V03_CHILD, V03_NEXT, 0, 0xdead_beef_1234_5678, 0),
                    _ => (0, 0, 0x8000_0000_0000_0001, 0, 0),
                };
                put32(c, V03_SELF + PAIR_CHILD_A, child);
                put32(c, V03_SELF + PAIR_CHILD_B, next);
                put64(c, CFG_FORCE, pred_ret);
                put64(c, CFG_FORCE + 8, child_ret);
                put64(c, CFG_FORCE + 16, next_ret);
                let self_high = if seed % 3 == 0 { high64(&mut r) } else { 0 };
                let pred_high = if seed % 4 == 0 { high64(&mut r) } else { 0 };
                zero_inputs(c);
                c.g[A0][0] = self_high | V03_SELF as u64;
                c.g[A1][0] = pred_high | V03_PRED as u64;
            },
            forced_virtual,
            &[],
        );
    }

    // --- UIPair_RefreshText. ------------------------------------------------------------------
    // Branches reached: child A null/present; child B null/present; both slots through 0x80 with
    // signed deltas.

    const REF_SELF: u32 = F + 0x11000;
    const REF_A: u32 = F + 0x11100;
    const REF_B: u32 = F + 0x11200;
    const REF_VTA: u32 = F + 0x11300;
    const REF_VTB: u32 = F + 0x11400;

    fn old_ui_pair_refresh_text(c: &mut Cpu) {
        ssx3_ee::s13::f_0039be10__generated(c);
    }

    fn new_ui_pair_refresh_text(c: &mut Cpu) {
        a_ui_pair_refresh_text(c);
    }

    #[test]
    fn ui_pair_refresh_text_boundary() {
        fakes::boundary(
            old_ui_pair_refresh_text,
            new_ui_pair_refresh_text,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_be10, 0x39_be10);
                fill(c, &mut r, REF_SELF, 0x100 / 4);
                fill(c, &mut r, REF_A, 0x20 / 4);
                fill(c, &mut r, REF_B, 0x20 / 4);
                slot(
                    c,
                    REF_VTA,
                    SLOT_REFRESH_TEXT,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                slot(
                    c,
                    REF_VTB,
                    SLOT_REFRESH_TEXT,
                    delta_for(seed, &mut r),
                    fake_target(1),
                );
                put32(c, REF_A + VTABLE_PTR, REF_VTA);
                put32(c, REF_B + VTABLE_PTR, REF_VTB);
                let combo = seed % 4;
                put32(
                    c,
                    REF_SELF + PAIR_CHILD_A,
                    if combo == 1 || combo == 3 { 0 } else { REF_A },
                );
                put32(
                    c,
                    REF_SELF + PAIR_CHILD_B,
                    if combo == 2 || combo == 3 { 0 } else { REF_B },
                );
                let high = if seed % 5 == 0 { high64(&mut r) } else { 0 };
                zero_inputs(c);
                c.g[A0][0] = high | REF_SELF as u64;
            },
        );
    }

    // --- UIPair_FreeChildren. -----------------------------------------------------------------
    // Branches reached: child A null/present; child B null/present; clear stores after each
    // destructor call; signed deltas.

    const FREE_SELF: u32 = F + 0x13000;
    const FREE_A: u32 = F + 0x13100;
    const FREE_B: u32 = F + 0x13200;
    const FREE_VTA: u32 = F + 0x13300;
    const FREE_VTB: u32 = F + 0x13400;

    fn old_ui_pair_free_children(c: &mut Cpu) {
        ssx3_ee::s13::f_0039be70__generated(c);
    }

    fn new_ui_pair_free_children(c: &mut Cpu) {
        a_ui_pair_free_children(c);
    }

    #[test]
    fn ui_pair_free_children_boundary() {
        fakes::boundary(
            old_ui_pair_free_children,
            new_ui_pair_free_children,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_be70, 0x39_be70);
                fill(c, &mut r, FREE_SELF, 0x100 / 4);
                fill(c, &mut r, FREE_A, 0x20 / 4);
                fill(c, &mut r, FREE_B, 0x20 / 4);
                slot(
                    c,
                    FREE_VTA,
                    SLOT_DTOR,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                slot(
                    c,
                    FREE_VTB,
                    SLOT_DTOR,
                    delta_for(seed, &mut r),
                    fake_target(1),
                );
                put32(c, FREE_A + VTABLE_PTR, FREE_VTA);
                put32(c, FREE_B + VTABLE_PTR, FREE_VTB);
                let combo = seed % 4;
                put32(
                    c,
                    FREE_SELF + PAIR_CHILD_A,
                    if combo == 1 || combo == 3 { 0 } else { FREE_A },
                );
                put32(
                    c,
                    FREE_SELF + PAIR_CHILD_B,
                    if combo == 2 || combo == 3 { 0 } else { FREE_B },
                );
                let high = if seed % 5 == 0 { high64(&mut r) } else { 0 };
                zero_inputs(c);
                c.g[A0][0] = high | FREE_SELF as u64;
            },
        );
    }

    // --- UIPair_Render. -----------------------------------------------------------------------
    // Branches reached: child A/B null or present; edge float inputs and offsets for the PS2
    // FPU additions in f12/f13 call arguments; signed deltas; reload of child B and offsets.

    const PR_SELF: u32 = F + 0x15000;
    const PR_A: u32 = F + 0x15100;
    const PR_B: u32 = F + 0x15200;
    const PR_VTA: u32 = F + 0x15300;
    const PR_VTB: u32 = F + 0x15400;

    fn old_ui_pair_render(c: &mut Cpu) {
        ssx3_ee::s13::f_0039c130__generated(c);
    }

    fn new_ui_pair_render(c: &mut Cpu) {
        a_ui_pair_render(c);
    }

    #[test]
    fn ui_pair_render_boundary() {
        fakes::boundary(old_ui_pair_render, new_ui_pair_render, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0039_c130, 0x39_c130);
            fill(c, &mut r, PR_SELF, 0x100 / 4);
            fill(c, &mut r, PR_A, 0x20 / 4);
            fill(c, &mut r, PR_B, 0x20 / 4);
            put32(c, PR_SELF + UI_X, r.edge_f32());
            put32(c, PR_SELF + UI_Y, r.edge_f32());
            slot(
                c,
                PR_VTA,
                SLOT_RENDER,
                delta_for(seed, &mut r),
                fake_target(0),
            );
            slot(
                c,
                PR_VTB,
                SLOT_RENDER,
                delta_for(seed, &mut r),
                fake_target(1),
            );
            put32(c, PR_A + VTABLE_PTR, PR_VTA);
            put32(c, PR_B + VTABLE_PTR, PR_VTB);
            let combo = seed % 4;
            put32(
                c,
                PR_SELF + PAIR_CHILD_A,
                if combo == 1 || combo == 3 { 0 } else { PR_A },
            );
            put32(
                c,
                PR_SELF + PAIR_CHILD_B,
                if combo == 2 || combo == 3 { 0 } else { PR_B },
            );
            let high = if seed % 5 == 0 { high64(&mut r) } else { 0 };
            zero_inputs(c);
            c.g[A0][0] = high | PR_SELF as u64;
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- UIPair_UpdateAnim. -------------------------------------------------------------------
    // Branches reached: event index masking (high junk bits); child A/B null or present; update
    // call followed by both child slots; signed deltas.

    const UA_SELF: u32 = F + 0x18000;
    const UA_A: u32 = F + 0x18100;
    const UA_B: u32 = F + 0x18200;
    const UA_VTA: u32 = F + 0x18300;
    const UA_VTB: u32 = F + 0x18400;

    fn old_ui_pair_update_anim(c: &mut Cpu) {
        ssx3_ee::s13::f_0039c1c8__generated(c);
    }

    fn new_ui_pair_update_anim(c: &mut Cpu) {
        a_ui_pair_update_anim(c);
    }

    #[test]
    fn ui_pair_update_anim_boundary() {
        fakes::boundary(
            old_ui_pair_update_anim,
            new_ui_pair_update_anim,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_c1c8, 0x39_c1c8);
                fill(c, &mut r, UA_SELF, 0x100 / 4);
                fill(c, &mut r, UA_A, 0x20 / 4);
                fill(c, &mut r, UA_B, 0x20 / 4);
                slot(
                    c,
                    UA_VTA,
                    SLOT_UPDATE,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                slot(
                    c,
                    UA_VTB,
                    SLOT_UPDATE,
                    delta_for(seed, &mut r),
                    fake_target(1),
                );
                put32(c, UA_A + VTABLE_PTR, UA_VTA);
                put32(c, UA_B + VTABLE_PTR, UA_VTB);
                let combo = seed % 4;
                put32(
                    c,
                    UA_SELF + PAIR_CHILD_A,
                    if combo == 1 || combo == 3 { 0 } else { UA_A },
                );
                put32(
                    c,
                    UA_SELF + PAIR_CHILD_B,
                    if combo == 2 || combo == 3 { 0 } else { UA_B },
                );
                let high = if seed % 5 == 0 { high64(&mut r) } else { 0 };
                let ev = (r.next_u32() & 0xffff) as u64;
                zero_inputs(c);
                c.g[A0][0] = high | UA_SELF as u64;
                c.g[A1][0] = high64(&mut r) | ev;
            },
        );
    }

    // --- cUIProgress_dtor. --------------------------------------------------------------------
    // Branches reached: background/knob null or present; vtable install; whole 64-bit self and
    // flags forwarded to UIObject_dtor; signed deltas.

    const DT_SELF: u32 = F + 0x1a000;
    const DT_A: u32 = F + 0x1a100;
    const DT_B: u32 = F + 0x1a200;
    const DT_VTA: u32 = F + 0x1a300;
    const DT_VTB: u32 = F + 0x1a400;

    fn old_c_ui_progress_dtor(c: &mut Cpu) {
        ssx3_ee::s13::f_0039c240__generated(c);
    }

    fn new_c_ui_progress_dtor(c: &mut Cpu) {
        a_c_ui_progress_dtor(c);
    }

    #[test]
    fn c_ui_progress_dtor_boundary() {
        fakes::boundary(
            old_c_ui_progress_dtor,
            new_c_ui_progress_dtor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_c240, 0x39_c240);
                fill(c, &mut r, DT_SELF, 0x100 / 4);
                fill(c, &mut r, DT_A, 0x20 / 4);
                fill(c, &mut r, DT_B, 0x20 / 4);
                slot(
                    c,
                    DT_VTA,
                    SLOT_DTOR,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                slot(
                    c,
                    DT_VTB,
                    SLOT_DTOR,
                    delta_for(seed, &mut r),
                    fake_target(1),
                );
                put32(c, DT_A + VTABLE_PTR, DT_VTA);
                put32(c, DT_B + VTABLE_PTR, DT_VTB);
                put32(
                    c,
                    DT_SELF + PROGRESS_BACKGROUND,
                    if seed % 4 == 1 || seed % 4 == 3 {
                        0
                    } else {
                        DT_A
                    },
                );
                put32(
                    c,
                    DT_SELF + PROGRESS_KNOB,
                    if seed % 4 == 2 || seed % 4 == 3 {
                        0
                    } else {
                        DT_B
                    },
                );
                let high = if seed % 5 == 0 { high64(&mut r) } else { 0 };
                let flags = match seed % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                zero_inputs(c);
                c.g[A0][0] = high | DT_SELF as u64;
                c.g[A1][0] = flags;
            },
        );
    }

    // --- cUIProgress_Load. --------------------------------------------------------------------
    // Branches reached: both whole 64-bit arguments forwarded to UIObject_Load; range words
    // written over seeded data.

    const LO_SELF: u32 = F + 0x1c000;

    fn old_cui_progress_load(c: &mut Cpu) {
        ssx3_ee::s13::f_0039c2c8__generated(c);
    }

    fn new_cui_progress_load(c: &mut Cpu) {
        a_cui_progress_load(c);
    }

    #[test]
    fn cui_progress_load_boundary() {
        fakes::boundary(
            old_cui_progress_load,
            new_cui_progress_load,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_c2c8, 0x39_c2c8);
                fill(c, &mut r, LO_SELF, 0x100 / 4);
                let high = if seed % 3 == 0 { high64(&mut r) } else { 0 };
                let data = match seed % 4 {
                    0 => 0u64,
                    1 => 0x0000_0001_0000_0000,
                    2 => 0xdead_beef_1234_5678,
                    _ => full64(&mut r),
                };
                zero_inputs(c);
                c.g[A0][0] = high | LO_SELF as u64;
                c.g[A1][0] = data;
            },
        );
    }

    // --- cUIProgress_SetValue. ----------------------------------------------------------------
    // Branches reached: background null (the static vector `D_004FF0D8` stays) or present (its
    // size getter writes the vector); knob null; numValues zero; attribute bit 0 clear (x
    // scaled) and set (y scaled); negative and large values; whole 64-bit self and value; signed
    // deltas. The knob's size setter copies the vector it was lent into the fixture.

    const SV_SELF: u32 = F + 0x28000;
    const SV_BG: u32 = F + 0x28100;
    const SV_KNOB: u32 = F + 0x28200;
    const SV_VT_BG: u32 = F + 0x28300;
    const SV_VT_KNOB: u32 = F + 0x28400;

    fn old_cui_progress_set_value(c: &mut Cpu) {
        ssx3_ee::s13::f_0039c428__generated(c);
    }

    fn new_cui_progress_set_value(c: &mut Cpu) {
        a_cui_progress_set_value(c);
    }

    #[test]
    fn cui_progress_set_value_boundary() {
        fakes::boundary(
            old_cui_progress_set_value,
            new_cui_progress_set_value,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_c428, 0x39_c428);
                fill(c, &mut r, SV_SELF, 0x100 / 4);
                fill(c, &mut r, SV_BG, 0x20 / 4);
                fill(c, &mut r, SV_KNOB, 0x20 / 4);
                for i in 0..4u32 {
                    put32(c, SV_OUT + 4 * i, 0);
                }
                for i in 0..3u32 {
                    put32(c, PROGRESS_INITIAL_SIZE + 4 * i, r.f32(50.0));
                    put32(c, SV_GET + 4 * i, r.f32(50.0));
                }
                slot(
                    c,
                    SV_VT_BG,
                    SLOT_GET_SIZE,
                    delta_for(seed, &mut r),
                    0x0039_ff50,
                );
                slot(
                    c,
                    SV_VT_KNOB,
                    SLOT_SET_SIZE,
                    delta_for(seed + 1, &mut r),
                    0x0039_c778,
                );
                put32(c, SV_BG + VTABLE_PTR, SV_VT_BG);
                put32(c, SV_KNOB + VTABLE_PTR, SV_VT_KNOB);
                put32(
                    c,
                    SV_SELF + PROGRESS_BACKGROUND,
                    if seed % 5 == 0 { 0 } else { SV_BG },
                );
                put32(
                    c,
                    SV_SELF + PROGRESS_KNOB,
                    if seed % 7 == 1 { 0 } else { SV_KNOB },
                );
                put32(
                    c,
                    SV_SELF + PROGRESS_NUM_VALUES,
                    if seed % 6 == 2 {
                        0
                    } else {
                        1 + r.next_u32() % 20
                    },
                );
                let attr = (r.next_u32() & !1) | (seed / 2 % 2);
                put32(c, SV_SELF + OBJECT_FLAGS, attr);
                let value = match seed % 4 {
                    0 => (r.next_u32() % 200) as i32,
                    1 => -((r.next_u32() % 200) as i32),
                    2 => r.next_u32() as i32,
                    _ => 0,
                };
                let high = if seed % 3 == 0 { high64(&mut r) } else { 0 };
                zero_inputs(c);
                c.g[A0][0] = high | SV_SELF as u64;
                c.g[A1][0] = high64(&mut r) | value as u32 as u64;
            },
        );
    }

    // --- cUIProgress_Render. ------------------------------------------------------------------
    // Branches reached: background null, knob null, both present; edge float additions in
    // f12/f13 arguments; signed deltas; reload of the knob pointer after the background call.

    const CR_SELF: u32 = F + 0x1e000;
    const CR_A: u32 = F + 0x1e100;
    const CR_B: u32 = F + 0x1e200;
    const CR_VTA: u32 = F + 0x1e300;
    const CR_VTB: u32 = F + 0x1e400;

    fn old_cui_progress_render(c: &mut Cpu) {
        ssx3_ee::s13::f_0039c300__generated(c);
    }

    fn new_cui_progress_render(c: &mut Cpu) {
        a_cui_progress_render(c);
    }

    #[test]
    fn cui_progress_render_boundary() {
        fakes::boundary(
            old_cui_progress_render,
            new_cui_progress_render,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_c300, 0x39_c300);
                fill(c, &mut r, CR_SELF, 0x100 / 4);
                fill(c, &mut r, CR_A, 0x20 / 4);
                fill(c, &mut r, CR_B, 0x20 / 4);
                put32(c, CR_SELF + UI_X, r.edge_f32());
                put32(c, CR_SELF + UI_Y, r.edge_f32());
                slot(
                    c,
                    CR_VTA,
                    SLOT_RENDER,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                slot(
                    c,
                    CR_VTB,
                    SLOT_RENDER,
                    delta_for(seed, &mut r),
                    fake_target(1),
                );
                put32(c, CR_A + VTABLE_PTR, CR_VTA);
                put32(c, CR_B + VTABLE_PTR, CR_VTB);
                let combo = seed % 4;
                put32(
                    c,
                    CR_SELF + PROGRESS_BACKGROUND,
                    if combo == 0 || combo == 2 { 0 } else { CR_A },
                );
                put32(
                    c,
                    CR_SELF + PROGRESS_KNOB,
                    if combo == 1 || combo == 2 { 0 } else { CR_B },
                );
                let high = if seed % 5 == 0 { high64(&mut r) } else { 0 };
                zero_inputs(c);
                c.g[A0][0] = high | CR_SELF as u64;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    // --- cUIProgress_UpdateAnim. --------------------------------------------------------------
    // Branches reached: animation object null/present; event masking; scale byte; knob and
    // background null/present combinations; slot 0x98 calls in knob-then-background order;
    // signed deltas.

    const CU_SELF: u32 = F + 0x21000;
    const CU_ANIM: u32 = F + 0x21100;
    const CU_A: u32 = F + 0x21200;
    const CU_B: u32 = F + 0x21300;
    const CU_VTA: u32 = F + 0x21400;
    const CU_VTB: u32 = F + 0x21500;

    fn old_c_ui_progress_update_anim(c: &mut Cpu) {
        ssx3_ee::s13::f_0039c398__generated(c);
    }

    fn new_c_ui_progress_update_anim(c: &mut Cpu) {
        a_c_ui_progress_update_anim(c);
    }

    #[test]
    fn c_ui_progress_update_anim_boundary() {
        fakes::boundary(
            old_c_ui_progress_update_anim,
            new_c_ui_progress_update_anim,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_c398, 0x39_c398);
                fill(c, &mut r, CU_SELF, 0x100 / 4);
                fill(c, &mut r, CU_A, 0x20 / 4);
                fill(c, &mut r, CU_B, 0x20 / 4);
                slot(
                    c,
                    CU_VTA,
                    SLOT_UPDATE,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                slot(
                    c,
                    CU_VTB,
                    SLOT_UPDATE,
                    delta_for(seed, &mut r),
                    fake_target(1),
                );
                put32(c, CU_A + VTABLE_PTR, CU_VTA);
                put32(c, CU_B + VTABLE_PTR, CU_VTB);
                put32(
                    c,
                    CU_SELF + PROGRESS_ANIM,
                    if seed % 2 == 0 { 0 } else { CU_ANIM },
                );
                put8(c, CU_SELF + PROGRESS_ANIM_MODE, r.next_u32() as u8);
                put32(
                    c,
                    CU_SELF + PROGRESS_KNOB,
                    if seed % 3 == 0 { 0 } else { CU_A },
                );
                put32(
                    c,
                    CU_SELF + PROGRESS_BACKGROUND,
                    if seed % 5 == 0 { 0 } else { CU_B },
                );
                let high = if seed % 4 == 0 { high64(&mut r) } else { 0 };
                let ev = (r.next_u32() & 0xffff) as u64;
                zero_inputs(c);
                c.g[A0][0] = high | CU_SELF as u64;
                c.g[A1][0] = high64(&mut r) | ev;
            },
        );
    }

    // --- UIMenu_SetSelection. -----------------------------------------------------------------
    // Branches reached: attribute bit 4 clear; owner flag bit 5 clear; scrolling with selection
    // inside the window; below the window (notifications 3 and 4); above the window
    // (notifications 2 and 4); GetAt index after the top reload; SetCurrentItem; whole 64-bit
    // menu passed to the notifications; signed deltas.

    const SEL_MENU: u32 = F + 0x24000;
    const SEL_SCREEN: u32 = F + 0x24100;
    const SEL_OWNER: u32 = F + 0x24200;
    const SEL_VT: u32 = F + 0x24300;
    const SEL_ITEMS: u32 = F + 0x24500;
    const SEL_LIST: u32 = F + 0x24700;

    fn old_ui_menu_set_selection(c: &mut Cpu) {
        ssx3_ee::s13::f_0039b960__generated(c);
    }

    fn new_ui_menu_set_selection(c: &mut Cpu) {
        a_ui_menu_set_selection(c);
    }

    #[test]
    fn ui_menu_set_selection_boundary() {
        fakes::boundary(
            old_ui_menu_set_selection,
            new_ui_menu_set_selection,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_b960, 0x39_b960);
                fill(c, &mut r, SEL_MENU, 0x100 / 4);
                let (attr, mgr, top, visible, idx) = match seed % 8 {
                    0 => (0u32, 0x20u32, 2u32, 3u32, 1u32),
                    1 => (0x10, 0x00, 2, 3, 1),
                    2 => (0x10, 0x20, 1, 3, 2),
                    3 => (0x10, 0x20, 0, 2, 3),
                    4 => (0x10, 0x20, 2, 4, 1),
                    5 => (0x10, 0x20, 0, 5, 0),
                    6 => (0x10, 0x20, 1, 2, 3),
                    _ => (0x10, 0x20, 3, 3, 0),
                };
                put32(c, SEL_MENU + MENU_ATTR, (r.next_u32() & !0x10) | attr);
                put32(c, SEL_MENU + OBJECT_SCREEN, SEL_SCREEN);
                put32(c, SEL_MENU + MENU_LIST, SEL_LIST);
                put8(c, SEL_MENU + MENU_CURRENT, r.next_u32() as u8);
                put8(c, SEL_MENU + MENU_VISIBLE, visible as u8);
                put8(c, SEL_MENU + MENU_TOP, top as u8);
                put8(c, SEL_MENU + MENU_PENDING, r.next_u32() as u8);
                put32(c, SEL_SCREEN + SCREEN_OWNER, SEL_OWNER);
                put32(c, SEL_OWNER + VTABLE_PTR, SEL_VT);
                put32(
                    c,
                    SEL_OWNER + OWNER_STATE_FLAGS,
                    (r.next_u32() & !0x20) | mgr,
                );
                slot(
                    c,
                    SEL_VT,
                    SLOT_NOTIFY,
                    delta_for(seed, &mut r),
                    fake_target(0),
                );
                put32(c, CFG_GETAT_LEN, 16);
                for i in 0..16u32 {
                    put32(c, CFG_GETAT_TABLE + 4 * i, SEL_ITEMS + 0x20 * i);
                }
                let high = if seed % 3 == 0 { high64(&mut r) } else { 0 };
                zero_inputs(c);
                c.g[A0][0] = high | SEL_MENU as u64;
                c.g[A1][0] = (high64(&mut r) & !0xff) | idx as u64;
            },
        );
    }
}
