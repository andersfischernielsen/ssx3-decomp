//! `uivector` (user interface), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uivector-1`): the UI vector animation update, the visitor/list/widget
//! destructors, the UI flag setters, the focus visitor step, the group traverse, the animation
//! channel setter, `render2D` and the Vec3 setter.
//!
//! UI objects, lists, list nodes, vtable words, vtables and graphics state stay in guest RAM at
//! their real layouts, read and written through the named offsets below. Calls into code that is
//! still register-level stay `call_full` calls by address with whole 64-bit argument lanes (the
//! same-file callees included), so the call logs match the generated bodies'. The virtual calls
//! use the same `{ i16 delta; i16; u32 fn }` slot layout with the sign-extended delta added in
//! the low 32 bits.
//!
//! Floats: `UIVector_Render` performs its position scaling, position offsets, the indexed draw
//! origin (`mPosition + (x, y)`) and the colour halving on [`FpuF32`], preserving the old
//! add/mul operation order. `UIVector_SetAnimParam` and `UIObject_SetVec3At9c` store raw float
//! words without arithmetic.
//!
//! Rule 4 bridge: `UIVector_Render` fills the old `0xa0`-byte frame's `pos[3]` scratch at
//! `frame+0` and lends it to the single indexed draw virtual call (`t3`, 12-byte vector).
//!
//! The live `v0` is preserved where the old bodies leave one: the last guest call's whole `v0`
//! in the destructors/list helpers/`cUIGroup_v03`/`render2D`, the vtable constant on the
//! non-deleting destructor path, the new flag word (sign-extended) in the flag setters, the
//! computed address/9/0 on the `SetAnimParam` branches, and the loaded source word in
//! `UIObject_SetVec3At9c`. `UIVector_UpdateAnim` leaves `v0` untouched when there is no
//! animation. Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! event back-edge delivery timing (native code charges no cycles), and stale argument lanes
//! for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_ANIM_APPLY: u32 = 0x0039_75e0;
const UI_ANIM_ADVANCE: u32 = 0x0039_74b0;
const UI_LIST_DELETE_ALL: u32 = 0x0039_7948;
const UI_LIST_NODE_DTOR_BODY: u32 = 0x003a_4868;
const UI_LIST_V03: u32 = 0x0039_7a68;
const UI_OBJECT_DTOR: u32 = 0x0039_fc48;
const UI_PAIR_FREE_CHILDREN: u32 = 0x0039_be70;
const UI_LIST_BOX_CLEAR: u32 = 0x0039_a670;
const UI_TEXT_FREE_STRINGS: u32 = 0x003a_0b38;
const CUI_TEXT_SCROLL_CLEAR_LINES: u32 = 0x003a_18c0;
const UI_OBJECT_SET_ANIM_PARAM: u32 = 0x003a_0048;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const FIXUNSSFSI: u32 = 0x0041_39f8;

// --- UI layouts, vtables and field offsets. ----------------------------------------------------

/// The UI widget flag words: `UIObject` at `+0x14`, its subclasses at `+0x74`.
const UI_FLAGS_OBJECT: u32 = 0x14;
const UI_FLAGS_WIDGET: u32 = 0x74;
/// The vtable pointer most UI objects carry at `+8`.
const UI_VTABLE_WORD: u32 = 0x08;

const VISITOR_VTABLE: u32 = 0x0049_4ce8;
const LIST_NODE_VTABLE: u32 = 0x0049_4cc0;
const LIST_VTABLE: u32 = 0x0049_4c98;
const GROUP_MENU_VTABLE: u32 = 0x0049_49e8;
const TEXT_SCROLL_VTABLE: u32 = 0x0049_4278;
const PAIR_VTABLE: u32 = 0x0049_4868;
const LIST_BOX_VTABLE: u32 = 0x0049_4798;
const TEXT_VTABLE: u32 = 0x0049_4588;

// UIVector_UpdateAnim fields.
const UI_VECTOR_ANIM: u32 = 0x0c;
const UI_VECTOR_ANIM_FLAG: u32 = 0x10;

// cUIGroup / cUIMenu / list / scroll layouts.
const GROUP_LIST: u32 = 0x74;
const GROUP_NODE_INLINE: u32 = 0x80;
const GROUP_LIST_VTABLE: u32 = 0x8c;
const LIST_NODE_INLINE: u32 = 0x0c;
const LIST_VTABLE_OFF: u32 = 0x14;
const LIST_VTABLE_TWO: u32 = 0x18;
const GROUP_NODE_VTABLE: u32 = 0x88;
const GROUP_NODE_VTABLE_2: u32 = 0x7c;
const SCROLL_LIST: u32 = 0x8c;
const SCROLL_LIST_VTABLE: u32 = 0xa4;
const SCROLL_NODE_VTABLE: u32 = 0xa0;
const SCROLL_NODE_INLINE: u32 = 0x98;
const SCROLL_NODE_VTABLE_2: u32 = 0x94;

// cUIGroup_v03 functor vtable offset (`{delta at +0x10, fn at +0x14}`).
const FUNCTOR_SLOT: u32 = 0x10;
const FUNCTOR_FN: u32 = 0x14;
// UIFocusVisitor_Visit object vtable slot (`{delta at +0x38, fn at +0x3c}`).
const FOCUS_SLOT: u32 = 0x38;
const FOCUS_FN: u32 = 0x3c;

// cUIVector fields.
const UI_VECTOR_POSITION_X: u32 = 0x44;
const UI_VECTOR_SCALE_X: u32 = 0x50;
const UI_VECTOR_SCALE_Y: u32 = 0x54;
const UI_VECTOR_LAYER_BYTE: u32 = 0x15;
const UI_VECTOR_COUNTS: u32 = 0x74;
const UI_VECTOR_TRIANGLES: u32 = 0x78;
const UI_VECTOR_COLOURS: u32 = 0x7c;
const UI_VECTOR_POSITIONS: u32 = 0x80;
const UI_VECTOR_RENDER_POSITIONS: u32 = 0x84;
const UI_VECTOR_UVS: u32 = 0x88;
const UI_VECTOR_VERTICES: u32 = 0x8c;

// GrMan: `gp - 0x854`, draw state at `+0xe84`, vtable at `+0x10d8`; draw slots
// `+0x240`/`+0x244` (indexed) and `+0x248`/`+0x24c` (strip).
const GRMAN_GP: u32 = 0x854;
const GRMAN_DRAW_STATE: u32 = 0xe84;
const GRMAN_VTABLE: u32 = 0x10d8;
const DRAW_INDEXED_SLOT: u32 = 0x240;
const DRAW_INDEXED_FN: u32 = 0x244;
const DRAW_STRIP_SLOT: u32 = 0x248;
const DRAW_STRIP_FN: u32 = 0x24c;
/// Render element strides (positions 12 bytes, colours 16, vertices 0x30) and vertex fields.
const POSITION_STRIDE: u32 = 0x0c;
const COLOUR_STRIDE: u32 = 0x10;
const VERTEX_STRIDE: u32 = 0x30;
const VERTEX_OFFSET: u32 = 0x20;
const VERTEX_Q: u32 = 0x08;
const VERTEX_S: u32 = 0x00;
const VERTEX_T: u32 = 0x04;
const VERTEX_COL_A: u32 = 0x1c;
const VERTEX_COL_R: u32 = 0x10;
const VERTEX_COL_G: u32 = 0x14;
const VERTEX_COL_B: u32 = 0x18;
const ONE_F32: u32 = 0x3f80_0000;
const HALF_F32: u32 = 0x3f00_0000;

// UIObject_SetVec3At9c destination field.
const UI_VEC3_FIELD: u32 = 0x9c;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

// --- UIVector_UpdateAnim (0x3a3d28). -----------------------------------------------------------

/// `void UIVector_UpdateAnim(UIVector* this, ushort event)` (0x003a3d28): when `this+0xc` points
/// at an animation, feed it `(this, flag byte this+0x10, event)` and then advance it with the
/// re-read animation pointer and flag byte.
pub fn ui_vector_update_anim(c: &mut Cpu, this_full: u64, event: u32) -> R<()> {
    let this = this_full as u32;
    let anim = c.lw(this.wrapping_add(UI_VECTOR_ANIM));
    if anim == 0 {
        return Ok(());
    }
    let event16 = (event & 0xffff) as u64;
    let flag = c.lbu(this.wrapping_add(UI_VECTOR_ANIM_FLAG));
    call_full(
        c,
        UI_ANIM_APPLY,
        [anim, this_full, flag, event16, 0, 0, 0, 0],
    )?;
    let flag2 = c.lbu(this.wrapping_add(UI_VECTOR_ANIM_FLAG));
    let anim2 = c.lw(this.wrapping_add(UI_VECTOR_ANIM));
    call_full(
        c,
        UI_ANIM_ADVANCE,
        [anim2, flag2, flag, event16, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Visitor / list-node destructors. ----------------------------------------------------------

/// `*(self + 0) = vtable; if (flags & 1) operator delete(self)`. Returns the old live `v0`: the
/// vtable constant on the keep path, the delete callee's whole `v0` on the deleting path.
fn reset_vtable_and_delete(c: &mut Cpu, this: u64, flags: u64, vtable: u32) -> R<u64> {
    let tail = flags & 1;
    c.sw(this as u32, vtable as u64);
    if tail != 0 {
        return call_full(c, BUILTIN_DELETE, [this, tail, 0, 0, 0, 0, 0, 0]);
    }
    Ok(vtable as u64)
}

/// `void UIVisitor_dtor(UIVisitor* self, int flags)` (0x003a47a8): install `D_00494CE8` and
/// delete when `flags & 1`.
pub fn ui_visitor_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    reset_vtable_and_delete(c, this, flags, VISITOR_VTABLE)
}

/// `void UIInputVisitor_dtor(UIInputVisitor* self, int flags)` (0x003a4cd0): install
/// `D_00494CE8` and delete when `flags & 1`.
pub fn ui_input_visitor_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    reset_vtable_and_delete(c, this, flags, VISITOR_VTABLE)
}

/// `void UIFocusVisitor_dtor(UIFocusVisitor* self, int flags)` (0x003a4d40): install
/// `D_00494CE8` and delete when `flags & 1`.
pub fn ui_focus_visitor_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    reset_vtable_and_delete(c, this, flags, VISITOR_VTABLE)
}

/// `void UIListNode_dtor(UIListNode* self, int flags)` (0x003a47f8) / `UIThread_dtor`
/// (0x003a5b48): install `D_00494CC0` at `+8`, run the node unlink body, then delete when
/// `flags & 1`.
fn list_node_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    c.sw(
        (this as u32).wrapping_add(UI_VTABLE_WORD),
        LIST_NODE_VTABLE as u64,
    );
    let v = call_full(c, UI_LIST_NODE_DTOR_BODY, [this, flags, 0, 0, 0, 0, 0, 0])?;
    if flags & 1 != 0 {
        return call_full(c, BUILTIN_DELETE, [this, flags, 0, 0, 0, 0, 0, 0]);
    }
    Ok(v)
}

pub fn ui_list_node_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    list_node_dtor(c, this, flags)
}

pub fn ui_thread_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    list_node_dtor(c, this, flags)
}

// --- UIList / cUIGroup / cUIMenu / cUITextScroll destructors. -----------------------------------

/// `void UIList_dtor(UIList* self, int flags)` (0x003a4888): install the list vtable at `+0x18`,
/// delete the entries, unlink the two embedded list nodes (`+0xc` and `+0`) with vtable words at
/// `+0x14`/`+8`, then delete when `flags & 1`.
pub fn ui_list_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    let lo = this as u32;
    c.sw(lo.wrapping_add(LIST_VTABLE_TWO), LIST_VTABLE as u64);
    call_full(c, UI_LIST_DELETE_ALL, [this, flags, 0, 0, 0, 0, 0, 0])?;
    c.sw(lo.wrapping_add(LIST_VTABLE_OFF), LIST_NODE_VTABLE as u64);
    let inline_node = sx(lo.wrapping_add(LIST_NODE_INLINE));
    call_full(
        c,
        UI_LIST_NODE_DTOR_BODY,
        [inline_node, flags, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(lo.wrapping_add(UI_VTABLE_WORD), LIST_NODE_VTABLE as u64);
    let v = call_full(c, UI_LIST_NODE_DTOR_BODY, [this, flags, 0, 0, 0, 0, 0, 0])?;
    if flags & 1 != 0 {
        return call_full(c, BUILTIN_DELETE, [this, flags, 0, 0, 0, 0, 0, 0]);
    }
    Ok(v)
}

/// `void cUIGroup_dtor(self, flags)` (0x003a5068) and `UIMenu_dtor(self, flags)` (0x003a52a0):
/// install the group/menu vtable at `+8` and the list vtable at `+0x8c`, delete the child list at
/// `+0x74`, unlink the nodes at `+0x80`/`+0x74` (vtable words at `+0x88`/`+0x7c`), then run
/// `UIObject_dtor(self, flags)`.
fn group_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    let lo = this as u32;
    let list_this = sx(lo.wrapping_add(GROUP_LIST));
    c.sw(lo.wrapping_add(UI_VTABLE_WORD), GROUP_MENU_VTABLE as u64);
    c.sw(lo.wrapping_add(GROUP_LIST_VTABLE), LIST_VTABLE as u64);
    call_full(c, UI_LIST_DELETE_ALL, [list_this, flags, 0, 0, 0, 0, 0, 0])?;
    c.sw(lo.wrapping_add(GROUP_NODE_VTABLE), LIST_NODE_VTABLE as u64);
    call_full(
        c,
        UI_LIST_NODE_DTOR_BODY,
        [
            sx(lo.wrapping_add(GROUP_NODE_INLINE)),
            flags,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(
        lo.wrapping_add(GROUP_NODE_VTABLE_2),
        LIST_NODE_VTABLE as u64,
    );
    call_full(
        c,
        UI_LIST_NODE_DTOR_BODY,
        [list_this, flags, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(c, UI_OBJECT_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])
}

pub fn c_ui_group_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    group_menu_dtor(c, this, flags)
}

pub fn ui_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    group_menu_dtor(c, this, flags)
}

/// `void cUITextScroll_dtor(self, flags)` (0x003a62a0): install the text-scroll vtable at `+8`,
/// clear the scroll lines, delete the line list at `+0x8c` with list vtable at `+0xa4`, unlink
/// the two nodes at `+0x98`/`+0x8c` (vtable words at `+0xa0`/`+0x94`), then `UIObject_dtor`.
pub fn c_ui_text_scroll_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    let lo = this as u32;
    let list_this = sx(lo.wrapping_add(SCROLL_LIST));
    c.sw(lo.wrapping_add(UI_VTABLE_WORD), TEXT_SCROLL_VTABLE as u64);
    call_full(
        c,
        CUI_TEXT_SCROLL_CLEAR_LINES,
        [this, flags, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(lo.wrapping_add(SCROLL_LIST_VTABLE), LIST_VTABLE as u64);
    call_full(c, UI_LIST_DELETE_ALL, [list_this, flags, 0, 0, 0, 0, 0, 0])?;
    c.sw(lo.wrapping_add(SCROLL_NODE_VTABLE), LIST_NODE_VTABLE as u64);
    call_full(
        c,
        UI_LIST_NODE_DTOR_BODY,
        [
            sx(lo.wrapping_add(SCROLL_NODE_INLINE)),
            flags,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(
        lo.wrapping_add(SCROLL_NODE_VTABLE_2),
        LIST_NODE_VTABLE as u64,
    );
    call_full(
        c,
        UI_LIST_NODE_DTOR_BODY,
        [list_this, flags, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(c, UI_OBJECT_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])
}

/// The shared derived-widget destructor: install `vtable` at `+8`, run the class teardown, then
/// `UIObject_dtor(this, flags)`.
fn derived_dtor(c: &mut Cpu, this: u64, flags: u64, vtable: u32, clear: u32) -> R<u64> {
    c.sw((this as u32).wrapping_add(UI_VTABLE_WORD), vtable as u64);
    call_full(c, clear, [this, flags, 0, 0, 0, 0, 0, 0])?;
    call_full(c, UI_OBJECT_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])
}

/// `void UIPair_dtor(UIPair* self, int flags)` (0x003a54b8).
pub fn ui_pair_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    derived_dtor(c, this, flags, PAIR_VTABLE, UI_PAIR_FREE_CHILDREN)
}

/// `void UIListBox_dtor(UIListBox* self, int flags)` (0x003a5658).
pub fn ui_list_box_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    derived_dtor(c, this, flags, LIST_BOX_VTABLE, UI_LIST_BOX_CLEAR)
}

/// `void UIText_dtor(UIText* self, int flags)` (0x003a5da8).
pub fn ui_text_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    derived_dtor(c, this, flags, TEXT_VTABLE, UI_TEXT_FREE_STRINGS)
}

// --- cUIGroup_v03 (0x3a51d0). ------------------------------------------------------------------

/// `void* cUIGroup_v03(cUIGroup* this, void* fn)` (0x003a51d0): call the functor's virtual slot
/// 2 (`vt+0x10/+0x14`) with `(this, group)`; when it returns zero, offer the group's list at
/// `this+0x74` to the functor through `UIList_v03`. Returns the whole `group` when claimed, or
/// the fallback callee's whole `v0`.
pub fn ui_group_v03(c: &mut Cpu, this_full: u64, functor_full: u64) -> R<u64> {
    let functor = functor_full as u32;
    let vt = c.lw(functor) as u32;
    let delta = c.lh(vt.wrapping_add(FUNCTOR_SLOT)) as i32;
    let target = c.lw(vt.wrapping_add(FUNCTOR_FN)) as u32;
    let receiver = sx(functor.wrapping_add(delta as u32));
    let v = call_full(c, target, [receiver, this_full, 0, 0, 0, 0, 0, 0])?;
    if v != 0 {
        return Ok(this_full);
    }
    let list_this = sx((this_full as u32).wrapping_add(GROUP_LIST));
    call_full(c, UI_LIST_V03, [list_this, functor_full, 0, 0, 0, 0, 0, 0])
}

// --- UIFocusVisitor_Visit (0x3a4d70). ----------------------------------------------------------

/// `int UIFocusVisitor_Visit(UIList* list, UIObject* obj)` (0x003a4d70): call the object's
/// virtual slot at `obj->vt(+8) + 0x38/+0x3c` with `(obj + delta, list+4 word, obj)` and return
/// zero.
pub fn ui_focus_visitor_visit(c: &mut Cpu, list_full: u64, obj_full: u64) -> R<u64> {
    let list = list_full as u32;
    let obj = obj_full as u32;
    let vt = c.lw(obj.wrapping_add(UI_VTABLE_WORD)) as u32;
    let state = c.lw(list.wrapping_add(0x4));
    let delta = c.lh(vt.wrapping_add(FOCUS_SLOT)) as i32;
    let target = c.lw(vt.wrapping_add(FOCUS_FN)) as u32;
    let receiver = sx(obj.wrapping_add(delta as u32));
    call_full(c, target, [receiver, state, obj_full, 0, 0, 0, 0, 0])?;
    Ok(0)
}

// --- UI flag setters. --------------------------------------------------------------------------

/// A `bitN: 1` setter: read the word at `this+off`, clear bit `bit`, set it from `enable`, store
/// it and return the new word.
fn set_ui_flag(c: &mut Cpu, this: u32, off: u32, bit: u32, enable: bool) -> u32 {
    let word = c.lw(this.wrapping_add(off)) as u32;
    let mask = !(1u32 << bit);
    let v = (word & mask) | ((enable as u32) << bit);
    c.sw(this.wrapping_add(off), v as u64);
    v
}

/// `UIObject_v04` (0x003a49e8): `bit1 = enable` of the flag word at `+0x14`.
pub fn ui_object_v04(c: &mut Cpu, this: u32, enable: bool) -> u32 {
    set_ui_flag(c, this, UI_FLAGS_OBJECT, 1, enable)
}

/// `UIObject_v05` (0x003a4a08): `bit2 = enable`.
pub fn ui_object_v05(c: &mut Cpu, this: u32, enable: bool) -> u32 {
    set_ui_flag(c, this, UI_FLAGS_OBJECT, 2, enable)
}

/// `UIObject_SetFocus` (0x003a4a48): `bit4 = enable` (the focused state).
pub fn ui_object_set_focus(c: &mut Cpu, this: u32, enable: bool) -> u32 {
    set_ui_flag(c, this, UI_FLAGS_OBJECT, 4, enable)
}

/// `UIListBox_v24` (0x003a5708): `bit5 = enable` of the widget flag word at `+0x74`.
pub fn ui_list_box_v24(c: &mut Cpu, this: u32, enable: bool) -> u32 {
    set_ui_flag(c, this, UI_FLAGS_WIDGET, 5, enable)
}

/// `UIText_v23` (0x003a5e68): `bit2 = enable` of the widget flag word.
pub fn ui_text_v23(c: &mut Cpu, this: u32, enable: bool) -> u32 {
    set_ui_flag(c, this, UI_FLAGS_WIDGET, 2, enable)
}

/// `UIText_v24` (0x003a5e88): `bit3 = enable`.
pub fn ui_text_v24(c: &mut Cpu, this: u32, enable: bool) -> u32 {
    set_ui_flag(c, this, UI_FLAGS_WIDGET, 3, enable)
}

/// `UIText_v25` (0x003a5ea8): `bit4 = enable`.
pub fn ui_text_v25(c: &mut Cpu, this: u32, enable: bool) -> u32 {
    set_ui_flag(c, this, UI_FLAGS_WIDGET, 4, enable)
}

/// `UIText_v26` (0x003a5ec8): `bit5 = enable`.
pub fn ui_text_v26(c: &mut Cpu, this: u32, enable: bool) -> u32 {
    set_ui_flag(c, this, UI_FLAGS_WIDGET, 5, enable)
}

/// `UIText_v27` (0x003a5ee8): `bit6 = enable`.
pub fn ui_text_v27(c: &mut Cpu, this: u32, enable: bool) -> u32 {
    set_ui_flag(c, this, UI_FLAGS_WIDGET, 6, enable)
}

/// `cUITextScroll_v23` (0x003a6378): `bit3 = enable`.
pub fn c_ui_text_scroll_v23(c: &mut Cpu, this: u32, enable: bool) -> u32 {
    set_ui_flag(c, this, UI_FLAGS_WIDGET, 3, enable)
}

/// `cUITextScroll_v24` (0x003a6398): `bit4 = enable`.
pub fn c_ui_text_scroll_v24(c: &mut Cpu, this: u32, enable: bool) -> u32 {
    set_ui_flag(c, this, UI_FLAGS_WIDGET, 4, enable)
}

// --- UIVector_SetAnimParam (0x3a36d0). ---------------------------------------------------------

/// `void cUIVector::setChannelData(this, u16 channel, float v)` (0x003a36d0): channels below
/// 0x15 go to `UIObject_SetAnimParam(this, channel)`; higher channels address vertex
/// `(channel-0x15)/9`, field `(channel-0x15)%9` (positions xyz, uv, colour rgba) of the vertex
/// arrays, writing the float only when `positions != 0` and the index is below the count.
pub fn ui_vector_set_anim_param(c: &mut Cpu, this_full: u64, channel: u32) -> R<u64> {
    let this = this_full as u32;
    let verts = c.lw(this.wrapping_add(UI_VECTOR_POSITIONS));
    if verts == 0 {
        return Ok(0);
    }
    let key = channel & 0xffff;
    if key < 0x15 {
        return call_full(
            c,
            UI_OBJECT_SET_ANIM_PARAM,
            [this_full, key as u64, this_full, 0, 0, 0, 0, 0],
        );
    }
    let ch = (key - 0x15) & 0xffff;
    let idx = (ch / 9) & 0xffff;
    let sub = (ch % 9) & 0xffff;
    let counts = c.lw(this.wrapping_add(UI_VECTOR_COUNTS));
    let count = sx((counts as u32) >> 17);
    if (idx as u64) >= count {
        return Ok(9);
    }
    if sub >= 9 {
        return Ok(0x0049_0000);
    }
    // (base field offset, element shift or None for the 12-byte position stride, field offset)
    let (field, shift, elem_off) = match sub {
        0 => (UI_VECTOR_POSITIONS, None, 0x00u32),
        1 => (UI_VECTOR_POSITIONS, None, 0x04),
        2 => (UI_VECTOR_POSITIONS, None, 0x08),
        3 => (UI_VECTOR_UVS, Some(3), 0x00),
        4 => (UI_VECTOR_UVS, Some(3), 0x04),
        5 => (UI_VECTOR_COLOURS, Some(4), 0x00),
        6 => (UI_VECTOR_COLOURS, Some(4), 0x04),
        7 => (UI_VECTOR_COLOURS, Some(4), 0x08),
        _ => (UI_VECTOR_COLOURS, Some(4), 0x0c),
    };
    let base = c.lw(this.wrapping_add(field)) as u32;
    let delta = match shift {
        None => idx.wrapping_mul(POSITION_STRIDE),
        Some(sh) => idx.wrapping_shl(sh),
    };
    let at = base.wrapping_add(delta);
    Addr(at.wrapping_add(elem_off)).write_u32(c, c.f[12]);
    Ok(sx(at))
}

// --- UIVector_Render (0x3a39f8). ---------------------------------------------------------------

/// `void cUIVector::render2D(cUIVector* this, float x, float y)` (0x003a39f8): copy the vertex
/// positions into the render array scaled by `this+0x50/+0x54`, set the GrMan draw layer and
/// state word, then draw indexed triangles through `vt+0x240/+0x244` when bit 0 of the count word
/// is set, otherwise build the strip vertices (render positions offset by `mPosition + (x,y)`,
/// colour channels halved) and draw them through `vt+0x248/+0x24c`.
pub fn ui_vector_render(c: &mut Cpu, this_full: u64, x: FpuF32, y: FpuF32) -> R<u64> {
    with_frame(c, 0xa0, |c, base| {
        let this = this_full as u32;
        let positions = c.lw(this.wrapping_add(UI_VECTOR_POSITIONS));
        if positions == 0 {
            return Ok(0);
        }
        let counts0 = c.lw(this.wrapping_add(UI_VECTOR_COUNTS));
        let n0 = sx((counts0 as u32) >> 17);
        if n0 != 0 {
            let mut i: u64 = 0;
            let mut offset: u32 = 0;
            loop {
                let dst_base = c.lw(this.wrapping_add(UI_VECTOR_RENDER_POSITIONS)) as u32;
                i = sx((i as u32).wrapping_add(1));
                let src_base = c.lw(this.wrapping_add(UI_VECTOR_POSITIONS)) as u32;
                let dst = dst_base.wrapping_add(offset);
                let src = src_base.wrapping_add(offset);
                let xy = Addr(src).read_u64_unaligned(c);
                let z = c.lw(src.wrapping_add(8));
                Addr(dst).write_u64_unaligned(c, xy);
                c.sw(dst.wrapping_add(8), z);
                // Scale the copied x by this+0x50.
                let rp = c.lw(this.wrapping_add(UI_VECTOR_RENDER_POSITIONS)) as u32;
                let scale_x = FpuF32(c.bus.read32(this.wrapping_add(UI_VECTOR_SCALE_X)));
                let dx = rp.wrapping_add(offset);
                let cur_x = FpuF32(c.bus.read32(dx));
                let new_x = cur_x * scale_x;
                c.bus.write32(dx, new_x.0);
                // Scale the copied y by this+0x54.
                let rp2 = c.lw(this.wrapping_add(UI_VECTOR_RENDER_POSITIONS)) as u32;
                let scale_y = FpuF32(c.bus.read32(this.wrapping_add(UI_VECTOR_SCALE_Y)));
                let dy = rp2.wrapping_add(offset);
                let cur_y = FpuF32(c.bus.read32(dy.wrapping_add(4)));
                let new_y = cur_y * scale_y;
                c.bus.write32(dy.wrapping_add(4), new_y.0);
                let counts = c.lw(this.wrapping_add(UI_VECTOR_COUNTS));
                let n = sx((counts as u32) >> 17);
                let more = i < n;
                offset = offset.wrapping_add(POSITION_STRIDE);
                if !more {
                    break;
                }
            }
        }

        // Draw state: layer bits 5..9, word +0x10 = -1.
        let gp = c.g[GP][0] as u32;
        let grman = c.lw(gp.wrapping_sub(GRMAN_GP)) as u32;
        let layer = c.lbu(this.wrapping_add(UI_VECTOR_LAYER_BYTE)) & 0x1f;
        let ds = c.lw(grman.wrapping_add(GRMAN_DRAW_STATE)) as u32;
        let word = c.lw(ds.wrapping_add(8)) as u32;
        let bits = ((layer as u32).wrapping_add(9) << 5) & 0x3e0;
        let w = (word & !0x3e0) | bits;
        c.sw(ds.wrapping_add(8), w as u64);
        let ds2 = c.lw(grman.wrapping_add(GRMAN_DRAW_STATE)) as u32;
        c.sh(ds2.wrapping_add(0x10), u64::MAX);

        let counts = c.lw(this.wrapping_add(UI_VECTOR_COUNTS)) as u32;
        let count = sx((counts as u32) >> 17);
        if counts & 1 != 0 {
            // Indexed triangles.
            let posx = FpuF32(c.bus.read32(this.wrapping_add(UI_VECTOR_POSITION_X)));
            let posy = FpuF32(c.bus.read32(this.wrapping_add(UI_VECTOR_POSITION_X + 4)));
            let mode = ((counts as u32) >> 2) & 0x7fff;
            c.bus.write32(base.wrapping_add(8), 0);
            let px = posx + x;
            let py = posy + y;
            let t4 = c.lw(gp.wrapping_sub(GRMAN_GP)) as u32;
            let colours = c.lw(this.wrapping_add(UI_VECTOR_COLOURS));
            let count_arg = sx((counts as u32) >> 17);
            c.bus.write32(base, px.0);
            c.bus.write32(base.wrapping_add(4), py.0);
            let vt = c.lw(t4.wrapping_add(GRMAN_VTABLE)) as u32;
            let triangles = c.lw(this.wrapping_add(UI_VECTOR_TRIANGLES));
            let delta = c.lh(vt.wrapping_add(DRAW_INDEXED_SLOT)) as i32;
            let render_positions = c.lw(this.wrapping_add(UI_VECTOR_RENDER_POSITIONS));
            let func = c.lw(vt.wrapping_add(DRAW_INDEXED_FN)) as u32;
            let receiver = sx(t4.wrapping_add(delta as u32));
            return call_full(
                c,
                func,
                [
                    receiver,
                    mode as u64,
                    count_arg,
                    triangles,
                    render_positions,
                    0,
                    colours,
                    sx(base),
                ],
            );
        }

        let verts = c.lw(this.wrapping_add(UI_VECTOR_VERTICES));
        if verts == 0 {
            return Ok(count);
        }
        if count != 0 {
            let half = FpuF32(HALF_F32);
            let one = ONE_F32;
            let mut i: u32 = 0;
            loop {
                let cur = i;
                let render_base = c.lw(this.wrapping_add(UI_VECTOR_RENDER_POSITIONS)) as u32;
                let vert_base = c.lw(this.wrapping_add(UI_VECTOR_VERTICES)) as u32;
                i = i.wrapping_add(1);
                let src = render_base.wrapping_add(cur.wrapping_mul(POSITION_STRIDE));
                let vtx = vert_base.wrapping_add(cur.wrapping_mul(VERTEX_STRIDE));
                let px = c.bus.read32(src);
                let py = c.bus.read32(src.wrapping_add(4));
                let pz = c.bus.read32(src.wrapping_add(8));
                let quad = (px as u128)
                    | ((py as u128) << 32)
                    | ((pz as u128) << 64)
                    | ((one as u128) << 96);
                c.bus.write128(vtx.wrapping_add(VERTEX_OFFSET), quad);

                // Offset x, then y (the old order: (mPosition + offset) added to the vertex).
                let vertices = c.lw(this.wrapping_add(UI_VECTOR_VERTICES)) as u32;
                let base_x = FpuF32(c.bus.read32(this.wrapping_add(UI_VECTOR_POSITION_X)));
                let ax = vertices
                    .wrapping_add(cur.wrapping_mul(VERTEX_STRIDE))
                    .wrapping_add(VERTEX_OFFSET);
                let off_x = base_x + x;
                let cur_x = FpuF32(c.bus.read32(ax));
                let sum_x = cur_x + off_x;
                c.bus.write32(ax, sum_x.0);

                let vertices2 = c.lw(this.wrapping_add(UI_VECTOR_VERTICES)) as u32;
                let base_y = FpuF32(c.bus.read32(this.wrapping_add(UI_VECTOR_POSITION_X + 4)));
                let ay = vertices2
                    .wrapping_add(cur.wrapping_mul(VERTEX_STRIDE))
                    .wrapping_add(VERTEX_OFFSET)
                    .wrapping_add(4);
                let off_y = base_y + y;
                let cur_y = FpuF32(c.bus.read32(ay));
                let sum_y = cur_y + off_y;
                c.bus.write32(ay, sum_y.0);

                let vertices3 = c.lw(this.wrapping_add(UI_VECTOR_VERTICES)) as u32;
                let vq = vertices3.wrapping_add(cur.wrapping_mul(VERTEX_STRIDE));
                c.bus.write32(vq.wrapping_add(VERTEX_Q), one);
                let vertices4 = c.lw(this.wrapping_add(UI_VECTOR_VERTICES)) as u32;
                let vs = vertices4.wrapping_add(cur.wrapping_mul(VERTEX_STRIDE));
                c.sw(vs.wrapping_add(VERTEX_S), 0);
                let vertices5 = c.lw(this.wrapping_add(UI_VECTOR_VERTICES)) as u32;
                let vt0 = vertices5.wrapping_add(cur.wrapping_mul(VERTEX_STRIDE));
                c.sw(vt0.wrapping_add(VERTEX_T), 0);

                // Colour channels in the old order: A, R, G, B.
                for (ch_off, dst_off) in [
                    (0x00u32, VERTEX_COL_A),
                    (0x04, VERTEX_COL_R),
                    (0x08, VERTEX_COL_G),
                    (0x0c, VERTEX_COL_B),
                ] {
                    let colours_ptr = c.lw(this.wrapping_add(UI_VECTOR_COLOURS)) as u32;
                    let vertices6 = c.lw(this.wrapping_add(UI_VECTOR_VERTICES)) as u32;
                    let col = colours_ptr
                        .wrapping_add(cur.wrapping_mul(COLOUR_STRIDE))
                        .wrapping_add(ch_off);
                    let channel = c.bus.read32(col);
                    let scaled = FpuF32(channel) * half;
                    c.f[12] = scaled.0;
                    let vtx_dst = vertices6
                        .wrapping_add(cur.wrapping_mul(VERTEX_STRIDE))
                        .wrapping_add(dst_off);
                    let v = call_full(c, FIXUNSSFSI, [0; 8])?;
                    c.sw(vtx_dst, v);
                }

                let counts = c.lw(this.wrapping_add(UI_VECTOR_COUNTS));
                let n = sx((counts as u32) >> 17);
                let more = (i as u64) < n;
                if !more {
                    break;
                }
            }
        }

        // Strip draw.
        let t0 = c.lw(gp.wrapping_sub(GRMAN_GP));
        let counts = c.lw(this.wrapping_add(UI_VECTOR_COUNTS));
        let vt = c.lw((t0 as u32).wrapping_add(GRMAN_VTABLE)) as u32;
        let vertices = c.lw(this.wrapping_add(UI_VECTOR_VERTICES));
        let a1 = sx((counts as u32) >> 17);
        let delta = c.lh(vt.wrapping_add(DRAW_STRIP_SLOT)) as i32;
        let func = c.lw(vt.wrapping_add(DRAW_STRIP_FN)) as u32;
        let receiver = sx((t0 as u32).wrapping_add(delta as u32));
        call_full(c, func, [receiver, a1, vertices, 0, 0, 0, 0, 0])
    })
}

// --- UIObject_SetVec3At9c (0x1dd950). -----------------------------------------------------------

/// `void UIObject_SetVec3At9c(UIObject* self, const Vec3* v)` (0x001dd950): copy the 12-byte
/// vector at `v` to `self+0x9c` (unaligned doubleword plus one word), reading all source bytes
/// before the destination stores. Leaves the loaded source doubleword in `v0`.
pub fn ui_object_set_vec3_at_9c(c: &mut Cpu, dst: u32, src: u32) -> u64 {
    let lo = Addr(src).read_u64_unaligned(c);
    let hi = c.lw(src.wrapping_add(8));
    let out = dst.wrapping_add(UI_VEC3_FIELD);
    Addr(out).write_u64_unaligned(c, lo);
    c.sw(out.wrapping_add(8), hi);
    lo
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ui_vector_update_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_vector_update_anim(c, arg64(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_ui_visitor_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_visitor_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_list_node_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_node_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_list_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

macro_rules! flag_adapter {
    ($adapter:ident, $core:ident) => {
        fn $adapter(c: &mut Cpu) {
            let v = $core(c, arg(c, 0), arg64(c, 1) != 0);
            set_ret(c, v);
            ret(c);
        }
    };
}

flag_adapter!(a_ui_object_v04, ui_object_v04);
flag_adapter!(a_ui_object_v05, ui_object_v05);
flag_adapter!(a_ui_object_set_focus, ui_object_set_focus);
flag_adapter!(a_ui_list_box_v24, ui_list_box_v24);
flag_adapter!(a_ui_text_v23, ui_text_v23);
flag_adapter!(a_ui_text_v24, ui_text_v24);
flag_adapter!(a_ui_text_v25, ui_text_v25);
flag_adapter!(a_ui_text_v26, ui_text_v26);
flag_adapter!(a_ui_text_v27, ui_text_v27);
flag_adapter!(a_c_ui_text_scroll_v23, c_ui_text_scroll_v23);
flag_adapter!(a_c_ui_text_scroll_v24, c_ui_text_scroll_v24);

fn a_ui_input_visitor_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_input_visitor_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_focus_visitor_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_focus_visitor_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_focus_visitor_visit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_focus_visitor_visit(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_ui_group_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_group_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_group_v03(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_group_v03(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_menu_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_menu_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_pair_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_list_box_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_box_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_thread_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_thread_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_text_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_text_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_ui_text_scroll_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_text_scroll_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_vector_set_anim_param(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_vector_set_anim_param(c, arg64(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_vector_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_vector_render(c, arg64(c, 0), FpuF32(c.f[12]), FpuF32(c.f[13]));
    done_u64(c, ra, r);
}

fn a_ui_object_set_vec3_at_9c(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_object_set_vec3_at_9c(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, Ok(v));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_3d28, a_ui_vector_update_anim, "UIVector_UpdateAnim"),
    (0x003a_47a8, a_ui_visitor_dtor, "UIVisitor_dtor"),
    (0x003a_47f8, a_ui_list_node_dtor, "UIListNode_dtor"),
    (0x003a_4888, a_ui_list_dtor, "UIList_dtor"),
    (0x003a_49e8, a_ui_object_v04, "UIObject_v04"),
    (0x003a_4a08, a_ui_object_v05, "UIObject_v05"),
    (0x003a_4a48, a_ui_object_set_focus, "UIObject_SetFocus"),
    (0x003a_4cd0, a_ui_input_visitor_dtor, "UIInputVisitor_dtor"),
    (0x003a_4d40, a_ui_focus_visitor_dtor, "UIFocusVisitor_dtor"),
    (
        0x003a_4d70,
        a_ui_focus_visitor_visit,
        "UIFocusVisitor_Visit",
    ),
    (0x003a_5068, a_c_ui_group_dtor, "cUIGroup_dtor"),
    (0x003a_51d0, a_ui_group_v03, "cUIGroup_v03"),
    (0x003a_52a0, a_ui_menu_dtor, "UIMenu_dtor"),
    (0x003a_54b8, a_ui_pair_dtor, "UIPair_dtor"),
    (0x003a_5658, a_ui_list_box_dtor, "UIListBox_dtor"),
    (0x003a_5708, a_ui_list_box_v24, "UIListBox_v24"),
    (0x003a_5b48, a_ui_thread_dtor, "UIThread_dtor"),
    (0x003a_5da8, a_ui_text_dtor, "UIText_dtor"),
    (0x003a_5e68, a_ui_text_v23, "UIText_v23"),
    (0x003a_5e88, a_ui_text_v24, "UIText_v24"),
    (0x003a_5ea8, a_ui_text_v25, "UIText_v25"),
    (0x003a_5ec8, a_ui_text_v26, "UIText_v26"),
    (0x003a_5ee8, a_ui_text_v27, "UIText_v27"),
    (0x003a_62a0, a_c_ui_text_scroll_dtor, "cUITextScroll_dtor"),
    (0x003a_6378, a_c_ui_text_scroll_v23, "cUITextScroll_v23"),
    (0x003a_6398, a_c_ui_text_scroll_v24, "cUITextScroll_v24"),
    (
        0x003a_36d0,
        a_ui_vector_set_anim_param,
        "UIVector_SetAnimParam",
    ),
    (0x003a_39f8, a_ui_vector_render, "UIVector_Render"),
    (
        0x001d_d950,
        a_ui_object_set_vec3_at_9c,
        "UIObject_SetVec3At9c",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uivector`).
    const GATE: u32 = DATA + 0x4120;
    const MAGIC: u32 = 0x5e28_0015;

    // Fixture range: DATA + 0x1740000 .. +0x1780000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F + 0x40;
    const CFG: u32 = F + 0x100;
    const CFG_CALLS: u32 = CFG;
    const CFG_FIRST: u32 = CFG + 0x08;
    const CFG_SECOND: u32 = CFG + 0x10;
    const OBJ: u32 = F + 0x1000;
    const AUX: u32 = F + 0x2000;
    const VTS: u32 = F + 0x8000;
    const GRMAN: u32 = F + 0x10000;
    const ARRAYS: u32 = F + 0x12000;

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
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    macro_rules! value_fake {
        ($name:ident, $module:ident, $generated:ident, $value:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$module::$generated);
                }
                c.g[V0][0] = $value;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    value_fake!(
        fake_ui_anim_apply,
        s13,
        f_003975e0__generated,
        0x1010_0001u64
    );
    value_fake!(
        fake_ui_anim_advance,
        s13,
        f_003974b0__generated,
        0x2020_0002u64
    );
    value_fake!(fake_delete, s10, f_00317e50__generated, 0x3030_0003u64);
    value_fake!(
        fake_list_node_dtor_body,
        s13,
        f_003a4868__generated,
        0x4040_0004u64
    );
    value_fake!(
        fake_list_delete_all,
        s13,
        f_00397948__generated,
        0x5050_0005u64
    );
    value_fake!(
        fake_ui_object_dtor,
        s13,
        f_0039fc48__generated,
        0x6060_0006u64
    );
    value_fake!(
        fake_ui_pair_free_children,
        s13,
        f_0039be70__generated,
        0x7070_0007u64
    );
    value_fake!(
        fake_ui_list_box_clear,
        s13,
        f_0039a670__generated,
        0x8080_0008u64
    );
    value_fake!(
        fake_ui_text_free_strings,
        s13,
        f_003a0b38__generated,
        0x9090_0009u64
    );
    value_fake!(
        fake_cui_text_scroll_clear_lines,
        s13,
        f_003a18c0__generated,
        0xa0a0_000au64
    );
    fn fake_ui_object_set_anim_param(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_set_anim_param),
                ssx3_ee::s13::f_003a0048__generated,
            );
        }
        let key = c.g[A1][0] & 0xffff;
        let data = c.f[12] as u64;
        c.g[V0][0] = 0xabcd_0000_0000u64 ^ key ^ (data << 8);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_list_v03(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_list_v03),
                ssx3_ee::s13::f_00397a68__generated,
            );
        }
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        let v = if n == 0 {
            c.bus.read64(CFG_FIRST)
        } else {
            c.bus.read64(CFG_SECOND)
        };
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_fixunssfsi(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_fixunssfsi),
                ssx3_ee::s15::f_004139f8__generated,
            );
        }
        let fp = f32::from_bits(c.f[12]);
        let v: u32 = if !(fp > 0.0) {
            0
        } else if fp >= 4_294_967_296.0 {
            u32::MAX
        } else {
            fp as u32
        };
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003975E0),
                fake_ui_anim_apply,
                prev_cell(fake_ui_anim_apply),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003974B0),
                fake_ui_anim_advance,
                prev_cell(fake_ui_anim_advance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A4868),
                fake_list_node_dtor_body,
                prev_cell(fake_list_node_dtor_body),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397948),
                fake_list_delete_all,
                prev_cell(fake_list_delete_all),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FC48),
                fake_ui_object_dtor,
                prev_cell(fake_ui_object_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039BE70),
                fake_ui_pair_free_children,
                prev_cell(fake_ui_pair_free_children),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039A670),
                fake_ui_list_box_clear,
                prev_cell(fake_ui_list_box_clear),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A0B38),
                fake_ui_text_free_strings,
                prev_cell(fake_ui_text_free_strings),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A18C0),
                fake_cui_text_scroll_clear_lines,
                prev_cell(fake_cui_text_scroll_clear_lines),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A0048),
                fake_ui_object_set_anim_param,
                prev_cell(fake_ui_object_set_anim_param),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397A68),
                fake_ui_list_v03,
                prev_cell(fake_ui_list_v03),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004139F8),
                fake_fixunssfsi,
                prev_cell(fake_fixunssfsi),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        arm(c);
        r
    }

    macro_rules! pair_u64 {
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

    // --- UIVector_UpdateAnim. -----------------------------------------------------------------
    // Branches: anim pointer null vs present; flag byte read before and re-read after apply;
    // event low 16 bits zero/nonzero with high bits; whole animation/this lanes. Calls both
    // UIAnim_Apply and UIAnim_Advance.

    pair_u64!(
        old_update_anim,
        new_update_anim,
        ssx3_ee::s13::f_003a3d28__generated,
        a_ui_vector_update_anim
    );

    #[test]
    fn ui_vector_update_anim_boundary() {
        fakes::boundary(old_update_anim, new_update_anim, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_3d28);
            let this = OBJ + 0x80;
            fill(c, &mut r, this, 0x40 / 4);
            let anim = if seed % 5 == 0 {
                0
            } else {
                AUX + 0x100 + 0x20 * (seed % 3)
            };
            put32(c, this + UI_VECTOR_ANIM, anim);
            put8(c, this + UI_VECTOR_ANIM_FLAG, (r.next_u32() & 0xff) as u8);
            let event = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0xffff,
                _ => full64(&mut r) as u32,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = (full64(&mut r) & !0xffff) | event as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- Visitor destructors. -----------------------------------------------------------------
    // Branches: flags bit 0 clear (v0 = vtable constant 0x00494CE8) vs set (delete call with
    // a1 = flags & 1, v0 = delete's v0); vtable stored at +0; high bits in this/flags.

    fn reset_dtor_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let this = OBJ + 0x100;
        fill(c, &mut r, this, 0x40 / 4);
        let flags = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 0xffff_ffff_0000_0000,
            5 => 0xffff_ffff_0000_0001,
            6 => 0x8000_0000,
            _ => full64(&mut r),
        };
        c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        c.g[A1][0] = flags;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
    }

    pair_u64!(
        old_visitor_dtor,
        new_visitor_dtor,
        ssx3_ee::s13::f_003a47a8__generated,
        a_ui_visitor_dtor
    );

    #[test]
    fn ui_visitor_dtor_boundary() {
        fakes::boundary(old_visitor_dtor, new_visitor_dtor, 48, &|c, seed| {
            reset_dtor_setup(c, seed, 0x003a_47a8);
        });
    }

    pair_u64!(
        old_input_visitor_dtor,
        new_input_visitor_dtor,
        ssx3_ee::s13::f_003a4cd0__generated,
        a_ui_input_visitor_dtor
    );

    #[test]
    fn ui_input_visitor_dtor_boundary() {
        fakes::boundary(
            old_input_visitor_dtor,
            new_input_visitor_dtor,
            48,
            &|c, seed| {
                reset_dtor_setup(c, seed, 0x003a_4cd0);
            },
        );
    }

    pair_u64!(
        old_focus_visitor_dtor,
        new_focus_visitor_dtor,
        ssx3_ee::s13::f_003a4d40__generated,
        a_ui_focus_visitor_dtor
    );

    #[test]
    fn ui_focus_visitor_dtor_boundary() {
        fakes::boundary(
            old_focus_visitor_dtor,
            new_focus_visitor_dtor,
            48,
            &|c, seed| {
                reset_dtor_setup(c, seed, 0x003a_4d40);
            },
        );
    }

    // --- UIListNode_dtor / UIThread_dtor. -----------------------------------------------------
    // Branches: node unlink body call (a0 = whole this, a1 = flags); flags bit 0 clear (no
    // delete, v0 = unlink body) vs set (delete with whole this/flags, v0 = delete); vtable at +8.

    fn list_node_dtor_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let this = OBJ + 0x200;
        fill(c, &mut r, this, 0x60 / 4);
        let flags = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 0xffff_ffff_0000_0000,
            5 => 0xffff_ffff_0000_0001,
            6 => 0x8000_0000,
            _ => full64(&mut r),
        };
        c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        c.g[A1][0] = flags;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
    }

    pair_u64!(
        old_list_node_dtor,
        new_list_node_dtor,
        ssx3_ee::s13::f_003a47f8__generated,
        a_ui_list_node_dtor
    );

    #[test]
    fn ui_list_node_dtor_boundary() {
        fakes::boundary(old_list_node_dtor, new_list_node_dtor, 48, &|c, seed| {
            list_node_dtor_setup(c, seed, 0x003a_47f8);
        });
    }

    pair_u64!(
        old_thread_dtor,
        new_thread_dtor,
        ssx3_ee::s13::f_003a5b48__generated,
        a_ui_thread_dtor
    );

    #[test]
    fn ui_thread_dtor_boundary() {
        fakes::boundary(old_thread_dtor, new_thread_dtor, 48, &|c, seed| {
            list_node_dtor_setup(c, seed, 0x003a_5b48);
        });
    }

    // --- UIList_dtor. -------------------------------------------------------------------------
    // Branches: DeleteAll, two node unlink bodies (inline node at this+0xc, node at this),
    // delete for odd flags; vtable words at +0x18, +0x14, +8 in order; whole this/flags lanes.

    pair_u64!(
        old_list_dtor,
        new_list_dtor,
        ssx3_ee::s13::f_003a4888__generated,
        a_ui_list_dtor
    );

    #[test]
    fn ui_list_dtor_boundary() {
        fakes::boundary(old_list_dtor, new_list_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_4888);
            let this = OBJ + 0x200;
            fill(c, &mut r, this, 0x80 / 4);
            let flags = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_ffff_0000_0000,
                5 => 0xffff_ffff_0000_0001,
                6 => 0x8000_0000,
                _ => full64(&mut r),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- cUIGroup_dtor / UIMenu_dtor / cUITextScroll_dtor / derived destructors. --------------

    fn group_dtor_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let this = OBJ + 0x200;
        fill(c, &mut r, this, 0x100 / 4);
        let flags = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 0xffff_ffff_0000_0000,
            5 => 0xffff_ffff_0000_0001,
            6 => 0x8000_0000,
            _ => full64(&mut r),
        };
        c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        c.g[A1][0] = flags;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
    }

    pair_u64!(
        old_group_dtor,
        new_group_dtor,
        ssx3_ee::s13::f_003a5068__generated,
        a_c_ui_group_dtor
    );

    #[test]
    fn c_ui_group_dtor_boundary() {
        fakes::boundary(old_group_dtor, new_group_dtor, 48, &|c, seed| {
            group_dtor_setup(c, seed, 0x003a_5068);
        });
    }

    pair_u64!(
        old_menu_dtor,
        new_menu_dtor,
        ssx3_ee::s13::f_003a52a0__generated,
        a_ui_menu_dtor
    );

    #[test]
    fn ui_menu_dtor_boundary() {
        fakes::boundary(old_menu_dtor, new_menu_dtor, 48, &|c, seed| {
            group_dtor_setup(c, seed, 0x003a_52a0);
        });
    }

    pair_u64!(
        old_scroll_dtor,
        new_scroll_dtor,
        ssx3_ee::s13::f_003a62a0__generated,
        a_c_ui_text_scroll_dtor
    );

    #[test]
    fn c_ui_text_scroll_dtor_boundary() {
        fakes::boundary(old_scroll_dtor, new_scroll_dtor, 48, &|c, seed| {
            group_dtor_setup(c, seed, 0x003a_62a0);
        });
    }

    macro_rules! derived_dtor_test {
        ($old:ident, $new:ident, $oldf:expr, $newf:ident, $test:ident, $entry:expr) => {
            pair_u64!($old, $new, $oldf, $newf);

            #[test]
            fn $test() {
                fakes::boundary($old, $new, 40, &|c, seed| {
                    group_dtor_setup(c, seed, $entry);
                });
            }
        };
    }

    derived_dtor_test!(
        old_pair_dtor,
        new_pair_dtor,
        ssx3_ee::s13::f_003a54b8__generated,
        a_ui_pair_dtor,
        ui_pair_dtor_boundary,
        0x003a_54b8
    );
    derived_dtor_test!(
        old_list_box_dtor,
        new_list_box_dtor,
        ssx3_ee::s13::f_003a5658__generated,
        a_ui_list_box_dtor,
        ui_list_box_dtor_boundary,
        0x003a_5658
    );
    derived_dtor_test!(
        old_text_dtor,
        new_text_dtor,
        ssx3_ee::s13::f_003a5da8__generated,
        a_ui_text_dtor,
        ui_text_dtor_boundary,
        0x003a_5da8
    );

    // --- Flag setters. ------------------------------------------------------------------------
    // Branches: every seed sets the target bit from enable == 0 vs nonzero (low word, high
    // word only, all ones), with zero, all-ones, sign-bit and random starting words; whole v0
    // (sign-extended new word) compared through RESULT.

    fn flag_setup(c: &mut Cpu, seed: u32, entry: u32, off: u32) {
        let mut r = prepare(c, seed, entry);
        let this = OBJ + 0x100;
        fill(c, &mut r, this, 0x100 / 4);
        let word = match seed % 8 {
            0 => 0,
            1 => u32::MAX,
            2 => 0x8000_0000,
            3 => 0x7fff_ffff,
            4 => 1,
            5 => 0xffff_fffe,
            6 => r.next_u32(),
            _ => r.next_u32() | 0x8000_0000,
        };
        put32(c, this.wrapping_add(off), word);
        let enable = match (seed / 8) % 7 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 0x8000_0000,
            4 => 0xffff_ffff_ffff_ffff,
            5 => 0x0000_0001_0000_0000,
            _ => full64(&mut r),
        };
        c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        c.g[A1][0] = enable;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    macro_rules! flag_test {
        ($old:ident, $new:ident, $oldf:expr, $newf:ident, $test:ident, $entry:expr, $off:expr) => {
            pair_u64!($old, $new, $oldf, $newf);

            #[test]
            fn $test() {
                fakes::boundary_mapped(
                    $old,
                    $new,
                    64,
                    &|c, seed| flag_setup(c, seed, $entry, $off),
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    flag_test!(
        old_object_v04,
        new_object_v04,
        ssx3_ee::s13::f_003a49e8__generated,
        a_ui_object_v04,
        ui_object_v04_boundary,
        0x003a_49e8,
        UI_FLAGS_OBJECT
    );
    flag_test!(
        old_object_v05,
        new_object_v05,
        ssx3_ee::s13::f_003a4a08__generated,
        a_ui_object_v05,
        ui_object_v05_boundary,
        0x003a_4a08,
        UI_FLAGS_OBJECT
    );
    flag_test!(
        old_object_set_focus,
        new_object_set_focus,
        ssx3_ee::s13::f_003a4a48__generated,
        a_ui_object_set_focus,
        ui_object_set_focus_boundary,
        0x003a_4a48,
        UI_FLAGS_OBJECT
    );
    flag_test!(
        old_list_box_v24,
        new_list_box_v24,
        ssx3_ee::s13::f_003a5708__generated,
        a_ui_list_box_v24,
        ui_list_box_v24_boundary,
        0x003a_5708,
        UI_FLAGS_WIDGET
    );
    flag_test!(
        old_text_v23,
        new_text_v23,
        ssx3_ee::s13::f_003a5e68__generated,
        a_ui_text_v23,
        ui_text_v23_boundary,
        0x003a_5e68,
        UI_FLAGS_WIDGET
    );
    flag_test!(
        old_text_v24,
        new_text_v24,
        ssx3_ee::s13::f_003a5e88__generated,
        a_ui_text_v24,
        ui_text_v24_boundary,
        0x003a_5e88,
        UI_FLAGS_WIDGET
    );
    flag_test!(
        old_text_v25,
        new_text_v25,
        ssx3_ee::s13::f_003a5ea8__generated,
        a_ui_text_v25,
        ui_text_v25_boundary,
        0x003a_5ea8,
        UI_FLAGS_WIDGET
    );
    flag_test!(
        old_text_v26,
        new_text_v26,
        ssx3_ee::s13::f_003a5ec8__generated,
        a_ui_text_v26,
        ui_text_v26_boundary,
        0x003a_5ec8,
        UI_FLAGS_WIDGET
    );
    flag_test!(
        old_text_v27,
        new_text_v27,
        ssx3_ee::s13::f_003a5ee8__generated,
        a_ui_text_v27,
        ui_text_v27_boundary,
        0x003a_5ee8,
        UI_FLAGS_WIDGET
    );
    flag_test!(
        old_scroll_v23,
        new_scroll_v23,
        ssx3_ee::s13::f_003a6378__generated,
        a_c_ui_text_scroll_v23,
        c_ui_text_scroll_v23_boundary,
        0x003a_6378,
        UI_FLAGS_WIDGET
    );
    flag_test!(
        old_scroll_v24,
        new_scroll_v24,
        ssx3_ee::s13::f_003a6398__generated,
        a_c_ui_text_scroll_v24,
        c_ui_text_scroll_v24_boundary,
        0x003a_6398,
        UI_FLAGS_WIDGET
    );

    // --- UIFocusVisitor_Visit. ----------------------------------------------------------------
    // Branches: vtable pointer at obj+8, signed deltas (0, +4, -4, extreme), state word at
    // list+4 (sign-extended), target FAKE/FAKE+0x10; returns 0. Whole obj lane forwarded as a2.

    pair_u64!(
        old_focus_visit,
        new_focus_visit,
        ssx3_ee::s13::f_003a4d70__generated,
        a_ui_focus_visitor_visit
    );

    #[test]
    fn ui_focus_visitor_visit_boundary() {
        fakes::boundary(old_focus_visit, new_focus_visit, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_4d70);
            let list = OBJ + 0x100;
            let obj = OBJ + 0x200;
            let vt = VTS + 0x100;
            fill(c, &mut r, list, 0x40 / 4);
            fill(c, &mut r, obj, 0x40 / 4);
            fill(c, &mut r, vt, 0x60 / 4);
            let state = match seed % 4 {
                0 => 0,
                1 => r.next_u32(),
                2 => 0x8000_0000,
                _ => u32::MAX,
            };
            put32(c, list + 4, state);
            put32(c, obj + UI_VTABLE_WORD, vt);
            put16(c, vt + FOCUS_SLOT, delta_for(seed, &mut r) as u16);
            put32(
                c,
                vt + FOCUS_FN,
                if seed % 2 == 0 {
                    fakes::FAKE
                } else {
                    fakes::FAKE + 0x10
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | list as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- cUIGroup_v03. ------------------------------------------------------------------------
    // Branches: virtual functor slot 2 returns zero (falls back to UIList_v03 with a0 =
    // this+0x74, a1 = functor, live v0 = fallback result) vs nonzero (returns whole this);
    // answers include high-word-only nonzero; signed functor deltas; UIList_v03 fake keyed by
    // call index in fixture memory.

    pair_u64!(
        old_group_v03,
        new_group_v03,
        ssx3_ee::s13::f_003a51d0__generated,
        a_ui_group_v03
    );

    #[test]
    fn c_ui_group_v03_boundary() {
        fakes::boundary(old_group_v03, new_group_v03, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_51d0);
            let this = OBJ + 0x100;
            let functor = OBJ + 0x200;
            let vt = VTS + 0x100;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, functor, 0x40 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            put32(c, functor, vt);
            put16(c, vt + FUNCTOR_SLOT, delta_for(seed, &mut r) as u16);
            put32(c, vt + FUNCTOR_FN, UI_LIST_V03);
            put32(c, CFG_CALLS, 0);
            let claimed = seed % 3 != 0;
            let first: u64 = if claimed {
                match seed % 4 {
                    0 => 1,
                    1 => 0x0000_0001_0000_0000,
                    2 => 0xffff_ffff_ffff_ffff,
                    _ => full64(&mut r) | 1,
                }
            } else {
                0
            };
            let second: u64 = match seed % 5 {
                0 => 0x1234_5678_9abc_def0,
                1 => 0x0000_0002_0000_0000,
                2 => 0,
                3 => 0xffff_ffff_ffff_ffff,
                _ => full64(&mut r),
            };
            put64(c, CFG_FIRST, first);
            put64(c, CFG_SECOND, second);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 1) | functor as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- UIVector_SetAnimParam. ---------------------------------------------------------------
    // Branches: positions null (return 0); channel < 0x15 calls UIObject_SetAnimParam with
    // (whole this, masked key, whole this); channel >= 0x15 with index >= count (v0 = 9) and
    // index < count for all nine fields (xyz, uv u/v, colour A/R/G/B: store float and live v0
    // = sign-extended element base address); high bits in channel masked.

    const ANIM_TABLE: [u32; 9] = [
        0x003a_3758,
        0x003a_3768,
        0x003a_3778,
        0x003a_3788,
        0x003a_3794,
        0x003a_37a0,
        0x003a_37b4,
        0x003a_37c8,
        0x003a_37dc,
    ];

    pair_u64!(
        old_set_anim_param,
        new_set_anim_param,
        ssx3_ee::s13::f_003a36d0__generated,
        a_ui_vector_set_anim_param
    );

    #[test]
    fn ui_vector_set_anim_param_boundary() {
        fakes::boundary(old_set_anim_param, new_set_anim_param, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_36d0);
            for (i, word) in ANIM_TABLE.iter().enumerate() {
                put32(c, 0x0049_4110 + 4 * i as u32, *word);
            }
            let this = OBJ + 0x100;
            let positions = ARRAYS + 0x000;
            let uvs = ARRAYS + 0x400;
            let colours = ARRAYS + 0x800;
            fill(c, &mut r, this, 0xa0 / 4);
            fill(c, &mut r, positions, 0x40 / 4);
            fill(c, &mut r, uvs, 0x40 / 4);
            fill(c, &mut r, colours, 0x60 / 4);
            let count: u32 = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => 3,
            };
            let counts_word = (count << 17) | (((seed >> 2) & 0x3) << 2);
            put32(c, this + UI_VECTOR_COUNTS, counts_word);
            put32(
                c,
                this + UI_VECTOR_POSITIONS,
                if seed % 11 == 0 { 0 } else { positions },
            );
            put32(c, this + UI_VECTOR_UVS, uvs);
            put32(c, this + UI_VECTOR_COLOURS, colours);
            let key: u32 = match seed % 8 {
                0 => 0,
                1 => 0x14,
                2 => 0x07,
                3 => 0x15 + ((seed / 32) % 4) * 9 + ((seed / 4) % 9),
                4 => 0x15 + ((seed / 16) % 4) * 9 + ((seed / 4) % 9),
                5 => 0x15 + 9 * (4 + ((seed / 32) % 4)) + ((seed / 4) % 9),
                6 => 0x15 + ((seed / 4) % 9),
                _ => {
                    if (seed / 8) % 3 == 0 {
                        0xffff
                    } else {
                        r.next_u32() & 0xffff
                    }
                }
            };
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = (full64(&mut r) & !0xffff) | key as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- UIVector_Render. ---------------------------------------------------------------------
    // Branches: positions null (v0 = 0); count 0 vs 1..3 scaling loop; count bit 0 indexed draw
    // (mode/count/triangles/positions/colours/stack pos pointer, v0 = draw v0); strip with
    // vertices null (v0 = count); strip count 0 (f12 stays incoming) vs 1..3 (vertex build,
    // position adds, q/s/t, four colour conversions through fixed 0x4139f8, f12 = alpha/2; strip
    // draw with f12 last colour, f13 incoming y); signed slot deltas; layer/state words.

    pair_u64!(
        old_render,
        new_render,
        ssx3_ee::s13::f_003a39f8__generated,
        a_ui_vector_render
    );

    #[test]
    fn ui_vector_render_boundary() {
        fakes::boundary(old_render, new_render, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_39f8);
            let this = OBJ + 0x100;
            let positions = ARRAYS;
            let render_pos = ARRAYS + 0x400;
            let colours = ARRAYS + 0x800;
            let vertices = ARRAYS + 0xc00;
            let grman = GRMAN;
            let ds = GRMAN + 0x400;
            let vt = VTS + 0x200;
            fill(c, &mut r, this, 0xb0 / 4);
            fill(c, &mut r, positions, 0x40 / 4);
            fill(c, &mut r, render_pos, 0x40 / 4);
            fill(c, &mut r, colours, 0x60 / 4);
            fill(c, &mut r, vertices, 0x120 / 4);
            fill(c, &mut r, grman, 0x40 / 4);
            fill(c, &mut r, ds, 0x20 / 4);
            fill(c, &mut r, vt, 0x280 / 4);
            put32(c, this + 0x44, r.edge_f32());
            put32(c, this + 0x48, r.edge_f32());
            put32(c, this + 0x50, r.edge_f32());
            put32(c, this + 0x54, r.edge_f32());
            for i in 0..16u32 {
                put32(c, positions + 4 * i, r.edge_f32());
                put32(c, render_pos + 4 * i, r.next_u32());
                put32(c, colours + 4 * i, r.edge_f32());
            }
            put32(c, this + 0x14, r.next_u32());
            put8(c, this + UI_VECTOR_LAYER_BYTE, (seed & 0xff) as u8);
            put32(
                c,
                this + UI_VECTOR_POSITIONS,
                if seed % 9 == 0 { 0 } else { positions },
            );
            put32(c, this + UI_VECTOR_RENDER_POSITIONS, render_pos);
            put32(c, this + UI_VECTOR_COLOURS, colours);
            put32(
                c,
                this + UI_VECTOR_VERTICES,
                if (seed / 2) % 7 == 0 { 0 } else { vertices },
            );
            let count: u32 = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => 3,
            };
            let indexed: u32 = if seed % 3 == 0 { 1 } else { 0 };
            let mode = r.next_u32() & 0x7fff;
            put32(
                c,
                this + UI_VECTOR_COUNTS,
                (count << 17) | ((mode & 0x7fff) << 2) | indexed,
            );
            put32(c, this + UI_VECTOR_TRIANGLES, r.next_u32());
            put32(c, GAME_GP.wrapping_sub(GRMAN_GP), grman);
            put32(c, grman + GRMAN_DRAW_STATE, ds);
            put32(c, grman + GRMAN_VTABLE, vt);
            put16(c, vt + DRAW_INDEXED_SLOT, delta_for(seed, &mut r) as u16);
            put32(
                c,
                vt + DRAW_INDEXED_FN,
                if seed % 5 == 0 {
                    fakes::FAKE
                } else {
                    fakes::FAKE + 0x10
                },
            );
            put16(c, vt + DRAW_STRIP_SLOT, delta_for(seed / 2, &mut r) as u16);
            put32(
                c,
                vt + DRAW_STRIP_FN,
                if seed % 5 == 1 {
                    fakes::FAKE + 0x20
                } else {
                    fakes::FAKE + 0x10
                },
            );
            put32(
                c,
                ds + 8,
                if seed % 4 == 0 {
                    0x8000_0000
                } else {
                    r.next_u32()
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- UIObject_SetVec3At9c. ----------------------------------------------------------------
    // Branches: 4-byte aligned source/destination low-bit 0/4 layouts, high bits in both
    // pointers, overlaps (source equals/nears destination); reads all 12 source bytes before
    // the unaligned doubleword + word store; v0 = loaded source doubleword.

    pair_u64!(
        old_set_vec3,
        new_set_vec3,
        ssx3_ee::s04::f_001dd950__generated,
        a_ui_object_set_vec3_at_9c
    );

    #[test]
    fn ui_object_set_vec3_at_9c_boundary() {
        fakes::boundary_mapped(
            old_set_vec3,
            new_set_vec3,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x001d_d950);
                let base = ARRAYS;
                fill(c, &mut r, base, 0x200 / 4);
                let dst = base + 0x20 + 4 * ((seed % 5) as u32);
                let src = if seed % 7 == 0 {
                    dst + UI_VEC3_FIELD
                } else if seed % 7 == 1 {
                    dst + UI_VEC3_FIELD + 4
                } else {
                    base + 0x100 + 4 * (((seed / 7) % 11) as u32)
                };
                c.g[A0][0] = high_bits(&mut r, seed) | dst as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | src as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
