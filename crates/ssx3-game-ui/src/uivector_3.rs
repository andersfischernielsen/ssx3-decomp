//! `uivector_3` (ui), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uivector-3`): the UI object/group/menu/pair/list-box/screen/text/scroll/
//! progress/slider/text-scroll/vector constructors, the list forwarders, the flag attribute
//! constructors, the global ctor/dtor trampolines and the small type/leaf methods of
//! `src/ui/uivector.cpp`.
//!
//! Guest objects stay in RAM at their real layout and are reached through the named offsets
//! below. Calls into code that is still register-level (the base `UIObject_ctor`, `UIList_ctor`,
//! the list methods, the attribute constructors, `UIEngine_StaticInitDestroy`, the screen flag
//! constructor, `strlen`/`strcpy` and the virtual slot-3 call of `UIPair_SetFirst/SetSecond`)
//! stay calls by address with whole 64-bit argument lanes; `gcall`-style call-table calls match
//! the call logs. Calls that pass the caller's `a1`/`a2` flags on (`cUIGroup_ctor`, `UIMenu_ctor`,
//! `UIPair_ctor`, `cUIScroll_ctor`, `cUIProgress_ctor`, `cUISlider_ctor`) forward the whole lanes;
//! the constructors that zero them (`*_ctor_2`, screen/text/text-scroll/vector) do so.
//!
//! `cUIGroup_SetOffset` stores the two raw float arguments as one little-endian 8-byte value at
//! `self+0x80`; the byte stores preserve the old unaligned `sdl`/`sdr` pair for any alignment.
//! `cUIScroll_SetUp/DownThreadName` compare the whole 64-bit `strlen` result with `25` unsigned
//! and copy only when below it. Floats elsewhere are only copied as raw bits (no FPU arithmetic);
//! `UIVector_SetAnimParams` converts shorts and scales through `FpuF32`.
//!
//! `UIVector_SetAnimParams` (0x003a_3808) is the whole `cUIVector::setChannelDataKCP` loop: the
//! jump tables `0x0049_4140`/`0x0049_4170` and the case fragments `0x3a3898..0x3a39dc` (the
//! `lbl_003A38xx`/`39xx` rows of `fe-held.tsv`) are folded into plain Rust and are unreachable
//! afterwards (only this function jumps through those tables).
//!
//! `UIObject_AnimLoopTail` (0x003a_0274) is not written: it is the loop footer of
//! `UIObject_SetAnimParams` (0x003a_0158), which is installed typed (`uithing::TYPED`, the loop
//! over the pairs is native). Its only jumpers are the `lbl_003A019C..0270` case fragments of that
//! function's jump table `0x0049_4030`, read only by the old 0x3a0158 body; nothing else
//! references 0x3a0274/0x3a0168.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), incidental `v0` leftovers on void paths and stale incoming argument lanes
//! for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_OBJECT_CTOR: u32 = 0x0039_fb30;
const UI_LIST_CTOR: u32 = 0x0039_77e8;
const UI_LIST_FIRST: u32 = 0x0039_7840;
const UI_LIST_LAST: u32 = 0x0039_7858;
const UI_LIST_GET_AT: u32 = 0x0039_7870;
const UI_LIST_PUSH_FRONT: u32 = 0x0039_78f0;
const UI_LIST_PUSH_BACK: u32 = 0x0039_7910;
const UI_MENU_FLAGS_CTOR: u32 = 0x003a_5338;
const UI_PAIR_FLAGS_CTOR: u32 = 0x003a_5508;
const UI_LIST_BOX_FLAGS_CTOR: u32 = 0x003a_65a0;
const UI_LIST_BOX_SCROLL_CTOR: u32 = 0x003a_65b8;
const UI_STATE_FLAGS_CTOR: u32 = 0x003a_65d8;
const UI_TEXT_FLAGS_CTOR: u32 = 0x003a_65e8;
const UI_TEXT_SCROLL_FLAGS_CTOR: u32 = 0x003a_6600;
const UI_VECTOR_FLAGS_CTOR: u32 = 0x003a_6618;
const UI_ENGINE_STATIC_INIT_DESTROY: u32 = 0x003a_3f48;
const UI_SCREEN_FLAGS_CTOR: u32 = 0x001d_d580;
const STRLEN: u32 = 0x0041_6810;
const STRCPY: u32 = 0x0041_66f4;

// --- Guest layouts and constants. --------------------------------------------------------------

const OBJ_VTABLE: u32 = 0x08;

const GROUP_OFFSET: u32 = 0x80;
const GROUP_CHILDREN: u32 = 0x74;

const MENU_CHILD_LIST: u32 = 0x74;
const MENU_FLAGS: u32 = 0x90;
const MENU_BYTE_95: u32 = 0x95;
const MENU_BYTE_96: u32 = 0x96;
const MENU_BYTE_97: u32 = 0x97;
const MENU_BYTE_98: u32 = 0x98;
const MENU_WORD_9C: u32 = 0x9c;
const MENU_WORD_A0: u32 = 0xa0;
const MENU_BYTE_A4: u32 = 0xa4;

const PAIR_FIRST: u32 = 0x78;
const PAIR_SECOND: u32 = 0x7c;
const PAIR_FLAGS_ATTR: u32 = 0x74;
const PAIR_FLAGS_WORD: u32 = 0x14;
const PAIR_FLAG_ACTIVE: u32 = 0x2;
const PAIR_WIDGET_VTABLE: u32 = 0x08;
const WIDGET_DELETE_SLOT: u32 = 0x08;
const WIDGET_DELETE_FN: u32 = 0x0c;
const WIDGET_DELETE_FLAG: u64 = 3;

const LIST_BOX_FLAGS: u32 = 0x74;
const LIST_BOX_ENTRIES: u32 = 0x98;
const LIST_BOX_ENTRY_STRIDE: u32 = 0x14;
const LIST_BOX_ENTRY_COUNT: u32 = 32;
const LIST_BOX_LOOP_HEAD: u32 = 0x003a_5620;

const STATE_NEXT: u32 = 0x00;
const STATE_PREV: u32 = 0x04;
const STATE_FLAGS: u32 = 0x1c;
const STATE_CHILDREN: u32 = 0x24;

const SCREEN_FIELD_0C: u32 = 0x0c;
const SCREEN_FIELD_10: u32 = 0x10;
const SCREEN_FLAGS: u32 = 0x14;
const SCREEN_CHILD_LIST: u32 = 0x18;
const SCREEN_FIELD_34: u32 = 0x34;
const SCREEN_FIELD_38: u32 = 0x38;
const SCREEN_FIELD_3C: u32 = 0x3c;
const SCREEN_ROOT: u32 = 0x40;
const SCREEN_LIST_VTABLE: u32 = 0x48;
const SCREEN_ROOT_LIST: u32 = 0xb4;
const SCREEN_STATE: u32 = 0xd0;

const TEXT_FLAGS: u32 = 0x74;

const SCROLL_FIELD_74: u32 = 0x74;
const SCROLL_FIELD_78: u32 = 0x78;
const SCROLL_FIELD_7C: u32 = 0x7c;
const SCROLL_FIELD_80: u32 = 0x80;
const SCROLL_FIELD_84: u32 = 0x84;
const SCROLL_FIELD_88: u32 = 0x88;
const SCROLL_UP_NAME: u32 = 0x8c;
const SCROLL_DOWN_NAME: u32 = 0xa5;
const SCROLL_FIELD_C0: u32 = 0xc0;
const SCROLL_FIELD_C4: u32 = 0xc4;
const SCROLL_FIELD_C8: u32 = 0xc8;

const PROGRESS_FIELD_74: u32 = 0x74;
const PROGRESS_FIELD_78: u32 = 0x78;
const PROGRESS_FIELD_7C: u32 = 0x7c;
const PROGRESS_FIELD_80: u32 = 0x80;
const PROGRESS_FIELD_84: u32 = 0x84;

const SLIDER_FIELD_74: u32 = 0x74;
const SLIDER_FIELD_78: u32 = 0x78;
const SLIDER_FIELD_7C: u32 = 0x7c;
const SLIDER_FIELD_80: u32 = 0x80;
const SLIDER_FIELD_88: u32 = 0x88;
const SLIDER_FIELD_8C: u32 = 0x8c;

const TEXT_SCROLL_FLAGS: u32 = 0x74;
const TEXT_SCROLL_LIST: u32 = 0x8c;

const VECTOR_FLAGS: u32 = 0x74;
const LIST_BOX_V23_FLAGS: u32 = 0x74;
const LIST_BOX_V23_ACTIVE: u32 = 0x04;

// Vtables stored at +8 (or +0x48 for the screen's child list).
const VT_LIST_LINK: u32 = 0x0049_49e8;
const VT_MENU: u32 = 0x0049_4928;
const VT_PAIR: u32 = 0x0049_4868;
const VT_LIST_BOX: u32 = 0x0049_4798;
const VT_STATE: u32 = 0x0049_46c8;
const VT_SCREEN: u32 = 0x0049_4670;
const VT_TEXT: u32 = 0x0049_4588;
const VT_SCROLL: u32 = 0x0049_44c8;
const VT_PROGRESS: u32 = 0x0049_4408;
const VT_SLIDER: u32 = 0x0049_4348;
const VT_TEXT_SCROLL: u32 = 0x0049_4278;
const VT_VECTOR: u32 = 0x0049_41b8;

// Attribute flags.
const TEXT_FLAGS_SET: u32 = 0x4;
const TEXT_FLAGS_KEEP: u32 = 0x87;
const TEXT_SCROLL_FLAGS_KEEP: u32 = 0xc6;
const VECTOR_FLAGS_LIMIT: u32 = 0x1_ffff;
const VECTOR_FLAGS_KEEP: u32 = 0x1_fffc;
const STATE_FLAGS_INIT: u64 = 0x218;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

// --- cUIGroup_SetOffset (0x003a4fb8). ----------------------------------------------------------

/// `void cUIGroup_SetOffset(cUIGroup* self, float x, float y)` (0x3a4fb8): store the raw bits of
/// `x` at `self+0x80` and `y` at `self+0x84` as one little-endian 64-bit value (the old
/// `sdl`/`sdr` pair, preserving unaligned targets).
pub fn c_ui_group_set_offset(c: &mut Cpu, this_full: u64, x: FpuF32, y: FpuF32) {
    let bits = (x.0 as u64) | ((y.0 as u64) << 32);
    let at = (this_full as u32).wrapping_add(GROUP_OFFSET);
    for i in 0..8u32 {
        c.bus.write8(at.wrapping_add(i), (bits >> (8 * i)) as u8);
    }
}

// --- cUIGroup_ctor_2 (0x003a4fe0). -------------------------------------------------------------

/// `cUIGroup* cUIGroup_ctor_2(cUIGroup* self)` (0x3a4fe0): `UIObject_ctor(self, 0, 0)`, the group
/// vtable at `+8`, `UIList_ctor(self+0x74)`, returns the whole incoming `self`.
pub fn c_ui_group_ctor_2(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, UI_OBJECT_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_LIST_LINK);
    call_full(
        c,
        UI_LIST_CTOR,
        [sx(this.wrapping_add(GROUP_CHILDREN)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- cUIGroup_ctor (0x003a5028). ---------------------------------------------------------------

/// `cUIGroup* cUIGroup_ctor(cUIGroup* self, a1, a2)` (0x3a5028): as `cUIGroup_ctor_2`, forwarding
/// the caller's whole `a1`/`a2` flags to `UIObject_ctor`.
pub fn c_ui_group_ctor(c: &mut Cpu, this_full: u64, a1_full: u64, a2_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(
        c,
        UI_OBJECT_CTOR,
        [this_full, a1_full, a2_full, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_LIST_LINK);
    call_full(
        c,
        UI_LIST_CTOR,
        [sx(this.wrapping_add(GROUP_CHILDREN)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- cUIGroup_FirstChild (0x003a5100). ---------------------------------------------------------

/// `UIObject* cUIGroup_FirstChild(cUIGroup* self)` (0x3a5100): `UIList_First(&self->children)`.
pub fn c_ui_group_first_child(c: &mut Cpu, this_full: u64) -> R<u64> {
    call_full(
        c,
        UI_LIST_FIRST,
        [
            sx((this_full as u32).wrapping_add(GROUP_CHILDREN)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

// --- cUIGroup_LastChild (0x003a5120). ----------------------------------------------------------

/// `UIObject* cUIGroup_LastChild(cUIGroup* self)` (0x3a5120): `UIList_Last(&self->children)`.
pub fn c_ui_group_last_child(c: &mut Cpu, this_full: u64) -> R<u64> {
    call_full(
        c,
        UI_LIST_LAST,
        [
            sx((this_full as u32).wrapping_add(GROUP_CHILDREN)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

// --- cUIGroup_GetChildAt (0x003a5140). ---------------------------------------------------------

/// `UIObject* cUIGroup_GetChildAt(cUIGroup* self, int index)` (0x3a5140):
/// `UIList_GetAt(&self->children, index)`.
pub fn ui_group_get_child_at(c: &mut Cpu, this_full: u64, index_full: u64) -> R<u64> {
    call_full(
        c,
        UI_LIST_GET_AT,
        [
            sx((this_full as u32).wrapping_add(GROUP_CHILDREN)),
            index_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

// --- cUIGroup_PushFrontChild (0x003a5160). -----------------------------------------------------

/// `void cUIGroup_PushFrontChild(cUIGroup* self, UIObject* item)` (0x3a5160):
/// `UIList_PushFront(&self->children, item)`.
pub fn ui_group_push_front_child(c: &mut Cpu, this_full: u64, item_full: u64) -> R<u64> {
    call_full(
        c,
        UI_LIST_PUSH_FRONT,
        [
            sx((this_full as u32).wrapping_add(GROUP_CHILDREN)),
            item_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

// --- cUIGroup_PushBackChild (0x003a5180). ------------------------------------------------------

/// `void cUIGroup_PushBackChild(cUIGroup* self, UIObject* item)` (0x3a5180):
/// `UIList_PushBack(&self->children, item)`.
pub fn ui_group_push_back_child(c: &mut Cpu, this_full: u64, item_full: u64) -> R<u64> {
    call_full(
        c,
        UI_LIST_PUSH_BACK,
        [
            sx((this_full as u32).wrapping_add(GROUP_CHILDREN)),
            item_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

// --- UIMenu_ctor (0x003a5230). -----------------------------------------------------------------

/// `UIMenu* UIMenu_ctor(UIMenu* self, a1, a2)` (0x3a5230): `UIObject_ctor(self, a1, a2)`, group
/// child list at `+0x74`, menu vtable at `+8`, `UIMenuFlags_ctor(self+0x90)`, then the menu's own
/// tail fields (`+0xa4 = 0xff`, `+0x95..+0x98 = 0`, `+0x9c = +0xa0 = 0`), returning `self`.
pub fn ui_menu_ctor(c: &mut Cpu, this_full: u64, a1_full: u64, a2_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(
        c,
        UI_OBJECT_CTOR,
        [this_full, a1_full, a2_full, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_LIST_LINK);
    call_full(
        c,
        UI_LIST_CTOR,
        [sx(this.wrapping_add(MENU_CHILD_LIST)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_MENU);
    call_full(
        c,
        UI_MENU_FLAGS_CTOR,
        [sx(this.wrapping_add(MENU_FLAGS)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    c.sb(this.wrapping_add(MENU_BYTE_A4), 0xff);
    c.sb(this.wrapping_add(MENU_BYTE_95), 0);
    c.sb(this.wrapping_add(MENU_BYTE_96), 0);
    c.sb(this.wrapping_add(MENU_BYTE_97), 0);
    c.sb(this.wrapping_add(MENU_BYTE_98), 0);
    wr32(c, this.wrapping_add(MENU_WORD_9C), 0);
    wr32(c, this.wrapping_add(MENU_WORD_A0), 0);
    Ok(this_full)
}

// --- UIPair_ctor_2 (0x003a5420). ---------------------------------------------------------------

/// `UIPair* UIPair_ctor_2(UIPair* self)` (0x3a5420): `UIObject_ctor(self, 0, 0)`, pair vtable at
/// `+8`, `UIPairFlags_ctor(self+0x74)`, returning `self`.
pub fn ui_pair_ctor_2(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, UI_OBJECT_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_PAIR);
    call_full(
        c,
        UI_PAIR_FLAGS_CTOR,
        [sx(this.wrapping_add(PAIR_FLAGS_ATTR)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- UIPair_ctor (0x003a5468). -----------------------------------------------------------------

/// `UIPair* UIPair_ctor(UIPair* self, a1, a2)` (0x3a5468): as `UIPair_ctor_2` forwarding the
/// whole `a1`/`a2` flags to `UIObject_ctor`, then clearing the first/second widget slots and
/// setting bit 1 in the flags word at `+0x14`.
pub fn ui_pair_ctor(c: &mut Cpu, this_full: u64, a1_full: u64, a2_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(
        c,
        UI_OBJECT_CTOR,
        [this_full, a1_full, a2_full, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_PAIR);
    call_full(
        c,
        UI_PAIR_FLAGS_CTOR,
        [sx(this.wrapping_add(PAIR_FLAGS_ATTR)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let flags = rd32(c, this.wrapping_add(PAIR_FLAGS_WORD));
    wr32(c, this.wrapping_add(PAIR_FIRST), 0);
    wr32(c, this.wrapping_add(PAIR_SECOND), 0);
    wr32(
        c,
        this.wrapping_add(PAIR_FLAGS_WORD),
        flags | PAIR_FLAG_ACTIVE,
    );
    Ok(this_full)
}

// --- UIPair_SetFirst / UIPair_SetSecond (0x003a5530, 0x003a5588). ------------------------------

/// Shared body of `UIPair_SetFirst` (`field` 0x78) and `UIPair_SetSecond` (`field` 0x7c): when
/// the old widget is present, call its vtable slot 3 with `(old + delta, 3)`; then store the new
/// widget in the slot.
fn ui_pair_set_entry(c: &mut Cpu, this_full: u64, value_full: u64, field: u32) -> R<()> {
    let this = this_full as u32;
    let old = rd32(c, this.wrapping_add(field));
    if old != 0 {
        let vt = rd32(c, old.wrapping_add(PAIR_WIDGET_VTABLE));
        let delta = c.lh(vt.wrapping_add(WIDGET_DELETE_SLOT)) as u32;
        let target = rd32(c, vt.wrapping_add(WIDGET_DELETE_FN));
        call_full(
            c,
            target,
            [
                sx(old.wrapping_add(delta)),
                WIDGET_DELETE_FLAG,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    }
    c.sw(this.wrapping_add(field), value_full);
    Ok(())
}

/// `void UIPair_SetFirst(UIPair* self, UIObject* widget)` (0x3a5530).
pub fn ui_pair_set_first(c: &mut Cpu, this_full: u64, value_full: u64) -> R<()> {
    ui_pair_set_entry(c, this_full, value_full, PAIR_FIRST)
}

/// `void UIPair_SetSecond(UIPair* self, UIObject* widget)` (0x3a5588).
pub fn ui_pair_set_second(c: &mut Cpu, this_full: u64, value_full: u64) -> R<()> {
    ui_pair_set_entry(c, this_full, value_full, PAIR_SECOND)
}

// --- UIListBox_ctor_2 (0x003a55d8). ------------------------------------------------------------

/// `UIListBox* UIListBox_ctor_2(UIListBox* self)` (0x3a55d8): `UIObject_ctor(self, 0, 0)`,
/// list-box vtable at `+8`, `UIListBoxFlags_ctor(self+0x74)`, then `UIListBoxScroll_ctor` on the
/// 32 scroll records of 0x14 bytes starting at `+0x98`, with an event check at the loop back edge.
pub fn ui_list_box_ctor_2(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, UI_OBJECT_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_LIST_BOX);
    call_full(
        c,
        UI_LIST_BOX_FLAGS_CTOR,
        [sx(this.wrapping_add(LIST_BOX_FLAGS)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let base = this.wrapping_add(LIST_BOX_ENTRIES);
    for i in 0..LIST_BOX_ENTRY_COUNT {
        let entry = sx(base.wrapping_add(LIST_BOX_ENTRY_STRIDE.wrapping_mul(i)));
        call_full(c, UI_LIST_BOX_SCROLL_CTOR, [entry, 0, 0, 0, 0, 0, 0, 0])?;
        if i + 1 < LIST_BOX_ENTRY_COUNT && event_due(c) {
            deliver_event_here(c, LIST_BOX_LOOP_HEAD);
        }
    }
    Ok(this_full)
}

// --- UIState_ctor_3 (0x003a57b8). --------------------------------------------------------------

/// `UIState* UIState_ctor_3(UIState* self)` (0x3a57b8): self-linked list links at `+0`/`+4`,
/// state vtable at `+8`, `UIStateFlags_ctor(self+0x1c)`, `UIList_ctor(self+0x24)`, returns `self`.
pub fn ui_state_ctor_3(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(STATE_PREV), this_full);
    c.sw(this.wrapping_add(STATE_NEXT), this_full);
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_STATE);
    call_full(
        c,
        UI_STATE_FLAGS_CTOR,
        [sx(this.wrapping_add(STATE_FLAGS)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        UI_LIST_CTOR,
        [sx(this.wrapping_add(STATE_CHILDREN)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- UIScreen_ctor (0x003a5b98). ---------------------------------------------------------------

/// `UIScreen* UIScreen_ctor(UIScreen* self)` (0x3a5b98): self-linked links, screen vtable at
/// `+8`, `UIScreenFlags_ctor(self+0x14)` through the table, child list at `+0x18`, root object
/// `UIObject_ctor(self+0x40, 0, 0)`, the root-child list vtable at `+0x48` and its list at
/// `+0xb4`; returns `self`.
pub fn ui_screen_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(STATE_PREV), this_full);
    c.sw(this.wrapping_add(STATE_NEXT), this_full);
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_SCREEN);
    call_full(
        c,
        UI_SCREEN_FLAGS_CTOR,
        [sx(this.wrapping_add(SCREEN_FLAGS)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        UI_LIST_CTOR,
        [
            sx(this.wrapping_add(SCREEN_CHILD_LIST)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        UI_OBJECT_CTOR,
        [sx(this.wrapping_add(SCREEN_ROOT)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(SCREEN_LIST_VTABLE), VT_LIST_LINK);
    call_full(
        c,
        UI_LIST_CTOR,
        [sx(this.wrapping_add(SCREEN_ROOT_LIST)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- UIScreen_ctor_2 (0x003a5c08). -------------------------------------------------------------

/// `UIScreen* UIScreen_ctor_2(UIScreen* self, UIState* state)` (0x3a5c08): as `UIScreen_ctor`
/// plus zeroed fields `+0xc`, `+0x10`, `+0x34`, `+0x38`, `+0x3c` and the state stored at `+0xd0`.
pub fn ui_screen_ctor_2(c: &mut Cpu, this_full: u64, state_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(STATE_PREV), this_full);
    c.sw(this.wrapping_add(STATE_NEXT), this_full);
    wr32(c, this.wrapping_add(SCREEN_FIELD_0C), 0);
    wr32(c, this.wrapping_add(SCREEN_FIELD_10), 0);
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_SCREEN);
    call_full(
        c,
        UI_SCREEN_FLAGS_CTOR,
        [sx(this.wrapping_add(SCREEN_FLAGS)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        UI_LIST_CTOR,
        [
            sx(this.wrapping_add(SCREEN_CHILD_LIST)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    wr32(c, this.wrapping_add(SCREEN_FIELD_34), 0);
    wr32(c, this.wrapping_add(SCREEN_FIELD_38), 0);
    wr32(c, this.wrapping_add(SCREEN_FIELD_3C), 0);
    call_full(
        c,
        UI_OBJECT_CTOR,
        [sx(this.wrapping_add(SCREEN_ROOT)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(SCREEN_LIST_VTABLE), VT_LIST_LINK);
    call_full(
        c,
        UI_LIST_CTOR,
        [sx(this.wrapping_add(SCREEN_ROOT_LIST)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(SCREEN_STATE), state_full);
    Ok(this_full)
}

// --- UIScreen_AddRootChild (0x003a5cf0). -------------------------------------------------------

/// `void UIScreen_AddRootChild(UIScreen* self, UIObject* obj)` (0x3a5cf0):
/// `UIList_PushBack(&self->rootChildren, obj)`.
pub fn ui_screen_add_root_child(c: &mut Cpu, this_full: u64, item_full: u64) -> R<u64> {
    call_full(
        c,
        UI_LIST_PUSH_BACK,
        [
            sx((this_full as u32).wrapping_add(SCREEN_ROOT_LIST)),
            item_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

// --- UIText_ctor_2 (0x003a5d60). ---------------------------------------------------------------

/// `UIText* UIText_ctor_2(UIText* self)` (0x3a5d60): `UIObject_ctor(self, 0, 0)`, text vtable
/// at `+8`, `UITextFlags_ctor(self+0x74)`, returns `self`.
pub fn ui_text_ctor_2(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, UI_OBJECT_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_TEXT);
    call_full(
        c,
        UI_TEXT_FLAGS_CTOR,
        [sx(this.wrapping_add(TEXT_FLAGS)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- cUIScroll_ctor_2 (0x003a5f60). ------------------------------------------------------------

/// `cUIScroll* cUIScroll_ctor_2(cUIScroll* self)` (0x3a5f60): `UIObject_ctor(self, 0, 0)`, the
/// scroll vtable at `+8`, returns `self`.
pub fn cui_scroll_ctor_2(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, UI_OBJECT_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_SCROLL);
    Ok(this_full)
}

// --- cUIScroll_ctor (0x003a5fa0). --------------------------------------------------------------

/// `cUIScroll* cUIScroll_ctor(cUIScroll* self, a1, a2)` (0x3a5fa0): `UIObject_ctor(self, a1, a2)`
/// with the caller's whole lanes forwarded, scroll vtable at `+8`, and the knob/arrow/value/page
/// words and name bytes cleared.
pub fn cui_scroll_ctor(c: &mut Cpu, this_full: u64, a1_full: u64, a2_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(
        c,
        UI_OBJECT_CTOR,
        [this_full, a1_full, a2_full, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(SCROLL_FIELD_74), 0);
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_SCROLL);
    for off in [
        SCROLL_FIELD_78,
        SCROLL_FIELD_7C,
        SCROLL_FIELD_80,
        SCROLL_FIELD_84,
        SCROLL_FIELD_88,
        SCROLL_FIELD_C0,
        SCROLL_FIELD_C4,
        SCROLL_FIELD_C8,
    ] {
        wr32(c, this.wrapping_add(off), 0);
    }
    c.sb(this.wrapping_add(SCROLL_UP_NAME), 0);
    c.sb(this.wrapping_add(SCROLL_DOWN_NAME), 0);
    Ok(this_full)
}

// --- cUIScroll_SetUp/DownThreadName (0x003a6038, 0x003a6088). ----------------------------------

fn set_scroll_thread_name(c: &mut Cpu, this_full: u64, name_full: u64, name_off: u32) -> R<()> {
    let len = call_full(c, STRLEN, [name_full, 0, 0, 0, 0, 0, 0, 0])?;
    let field = (this_full as u32).wrapping_add(name_off);
    if len < 0x19 {
        call_full(c, STRCPY, [sx(field), name_full, 0, 0, 0, 0, 0, 0])?;
    } else {
        c.sb(field, 0);
    }
    Ok(())
}

/// `void cUIScroll_SetUpThreadName(cUIScroll* self, const char* name)` (0x3a6038).
pub fn ui_scroll_set_up_thread_name(c: &mut Cpu, this_full: u64, name_full: u64) -> R<()> {
    set_scroll_thread_name(c, this_full, name_full, SCROLL_UP_NAME)
}

/// `void cUIScroll_SetDownThreadName(cUIScroll* self, const char* name)` (0x3a6088).
pub fn ui_scroll_set_down_thread_name(c: &mut Cpu, this_full: u64, name_full: u64) -> R<()> {
    set_scroll_thread_name(c, this_full, name_full, SCROLL_DOWN_NAME)
}

// --- cUIProgress_ctor_2 / cUIProgress_ctor (0x003a60e0, 0x003a6120). ---------------------------

/// `cUIProgress* cUIProgress_ctor_2(cUIProgress* self)` (0x3a60e0): `UIObject_ctor(self, 0, 0)`,
/// progress vtable at `+8`, returns `self`.
pub fn ui_progress_ctor_2(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, UI_OBJECT_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_PROGRESS);
    Ok(this_full)
}

/// `cUIProgress* cUIProgress_ctor(cUIProgress* self, a1, a2)` (0x3a6120): as
/// `cUIProgress_ctor_2` forwarding the whole `a1`/`a2` lanes, and clearing `+0x74..+0x84`.
pub fn ui_progress_ctor(c: &mut Cpu, this_full: u64, a1_full: u64, a2_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(
        c,
        UI_OBJECT_CTOR,
        [this_full, a1_full, a2_full, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(PROGRESS_FIELD_74), 0);
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_PROGRESS);
    for off in [
        PROGRESS_FIELD_78,
        PROGRESS_FIELD_7C,
        PROGRESS_FIELD_80,
        PROGRESS_FIELD_84,
    ] {
        wr32(c, this.wrapping_add(off), 0);
    }
    Ok(this_full)
}

// --- cUISlider_ctor_2 / cUISlider_ctor (0x003a6190, 0x003a61d0). -------------------------------

/// `cUISlider* cUISlider_ctor_2(cUISlider* self)` (0x3a6190): `UIObject_ctor(self, 0, 0)`,
/// slider vtable at `+8`, returns `self`.
pub fn ui_slider_ctor_2(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, UI_OBJECT_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_SLIDER);
    Ok(this_full)
}

/// `cUISlider* cUISlider_ctor(cUISlider* self, a1, a2)` (0x3a61d0): as `cUISlider_ctor_2`
/// forwarding the whole `a1`/`a2` lanes, and clearing `+0x74`, `+0x78`, `+0x7c`, `+0x80`,
/// `+0x88`, `+0x8c`.
pub fn ui_slider_ctor(c: &mut Cpu, this_full: u64, a1_full: u64, a2_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(
        c,
        UI_OBJECT_CTOR,
        [this_full, a1_full, a2_full, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(SLIDER_FIELD_74), 0);
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_SLIDER);
    for off in [
        SLIDER_FIELD_78,
        SLIDER_FIELD_7C,
        SLIDER_FIELD_80,
        SLIDER_FIELD_88,
        SLIDER_FIELD_8C,
    ] {
        wr32(c, this.wrapping_add(off), 0);
    }
    Ok(this_full)
}

// --- cUITextScroll_ctor_2 (0x003a6250). --------------------------------------------------------

/// `cUITextScroll* cUITextScroll_ctor_2(cUITextScroll* self)` (0x3a6250): `UIObject_ctor(self,
/// 0, 0)`, text-scroll vtable at `+8`, `cUITextScrollFlags_ctor(self+0x74)`,
/// `UIList_ctor(self+0x8c)`, returns `self`.
pub fn ui_text_scroll_ctor_2(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, UI_OBJECT_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_TEXT_SCROLL);
    call_full(
        c,
        UI_TEXT_SCROLL_FLAGS_CTOR,
        [
            sx(this.wrapping_add(TEXT_SCROLL_FLAGS)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        UI_LIST_CTOR,
        [sx(this.wrapping_add(TEXT_SCROLL_LIST)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- cUITextScroll_ListFirst/Last/GetAt/PushFront/PushBack (0x003a63e0..0x003a6460). ----------

/// `void* cUITextScroll_ListFirst(cUITextScroll* self)` (0x3a63e0): `UIList_First(&list)`.
pub fn ui_text_scroll_list_first(c: &mut Cpu, this_full: u64) -> R<u64> {
    call_full(
        c,
        UI_LIST_FIRST,
        [
            sx((this_full as u32).wrapping_add(TEXT_SCROLL_LIST)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

/// `void* cUITextScroll_ListLast(cUITextScroll* self)` (0x3a6400): `UIList_Last(&list)`.
pub fn cui_text_scroll_list_last(c: &mut Cpu, this_full: u64) -> R<u64> {
    call_full(
        c,
        UI_LIST_LAST,
        [
            sx((this_full as u32).wrapping_add(TEXT_SCROLL_LIST)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

/// `void* cUITextScroll_ListGetAt(cUITextScroll* self, int index)` (0x3a6420):
/// `UIList_GetAt(&list, index)`.
pub fn cui_text_scroll_list_get_at(c: &mut Cpu, this_full: u64, index_full: u64) -> R<u64> {
    call_full(
        c,
        UI_LIST_GET_AT,
        [
            sx((this_full as u32).wrapping_add(TEXT_SCROLL_LIST)),
            index_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

/// `void cUITextScroll_ListPushFront(cUITextScroll* self, void* node)` (0x3a6440):
/// `UIList_PushFront(&list, node)`.
pub fn cui_text_scroll_list_push_front(c: &mut Cpu, this_full: u64, node_full: u64) -> R<u64> {
    call_full(
        c,
        UI_LIST_PUSH_FRONT,
        [
            sx((this_full as u32).wrapping_add(TEXT_SCROLL_LIST)),
            node_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

/// `void cUITextScroll_ListPushBack(cUITextScroll* self, void* node)` (0x3a6460):
/// `UIList_PushBack(&list, node)`.
pub fn cui_text_scroll_list_push_back(c: &mut Cpu, this_full: u64, node_full: u64) -> R<u64> {
    call_full(
        c,
        UI_LIST_PUSH_BACK,
        [
            sx((this_full as u32).wrapping_add(TEXT_SCROLL_LIST)),
            node_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

// --- UIVector_ctor_2 (0x003a64f8). -------------------------------------------------------------

/// `UIVector* UIVector_ctor_2(UIVector* self)` (0x3a64f8): `UIObject_ctor(self, 0, 0)`, vector
/// vtable at `+8`, `UIVectorFlags_ctor(self+0x74)`, returns `self`.
pub fn ui_vector_ctor_2(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, UI_OBJECT_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(OBJ_VTABLE), VT_VECTOR);
    call_full(
        c,
        UI_VECTOR_FLAGS_CTOR,
        [sx(this.wrapping_add(VECTOR_FLAGS)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- Attribute constructors. -------------------------------------------------------------------

/// `void UIObjectFlags_ctor(UIObject* o)` (0x3a6548): bits 0, 1, 3, 6, 13 and 16 set; bits 2,
/// 4, 5, 7, 8..12 and 14, 15, 17, 18 cleared; the rest kept. Returns the whole incoming object.
pub fn ui_object_flags_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let mut flags = rd32(c, this) | 0x1;
    flags &= !0x80;
    flags &= !0x1f00;
    flags &= !0x20;
    flags &= !0x10;
    flags &= !0x04;
    flags |= 0x4a;
    flags &= 0xfff8_1fff;
    flags |= 0x12000;
    wr32(c, this, flags);
    this_full
}

/// `void UIListBoxFlags_ctor(UIListBox* o)` (0x3a65a0): byte at `+0` becomes
/// `(byte | 4) & 0xc4`; returns the whole incoming object.
pub fn ui_list_box_flags_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let flags = (((c.lbu(this) as u32) | 0x4) & 0xc4) as u8;
    c.sb(this, flags as u64);
    this_full
}

/// `void UIListBoxScroll_ctor(UIListBoxScroll* entry)` (0x3a65b8): zeroes `+0`, `+4`, `+8`,
/// `+0xc` and the byte at `+0x10`; returns the whole incoming entry.
pub fn ui_list_box_scroll_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    wr32(c, this, 0);
    wr32(c, this.wrapping_add(0x4), 0);
    wr32(c, this.wrapping_add(0x8), 0);
    wr32(c, this.wrapping_add(0xc), 0);
    c.sb(this.wrapping_add(0x10), 0);
    this_full
}

/// `void UIStateFlags_ctor(UIStateFlags* attr)` (0x3a65d8): stores halfword `0x218` at `+0`;
/// returns the whole incoming pointer.
pub fn ui_state_flags_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    c.sh(this_full as u32, STATE_FLAGS_INIT);
    this_full
}

/// `void UITextFlags_ctor(UITextFlags* attr)` (0x3a65e8): byte at `+0` becomes
/// `(byte | 4) & 0x87`; returns the whole incoming pointer.
pub fn ui_text_flags_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let flags = (((c.lbu(this) as u32) | TEXT_FLAGS_SET) & TEXT_FLAGS_KEEP) as u8;
    c.sb(this, flags as u64);
    this_full
}

/// `void cUITextScrollFlags_ctor(UITextScrollFlags* attr)` (0x3a6600): byte at `+0` becomes
/// `byte & 0xc6`; returns the whole incoming pointer.
pub fn c_ui_text_scroll_flags_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let flags = ((c.lbu(this) as u32) & TEXT_SCROLL_FLAGS_KEEP) as u8;
    c.sb(this, flags as u64);
    this_full
}

/// `void UIVectorFlags_ctor(UIVectorFlags* attr)` (0x3a6618): word at `+0` keeps only bits
/// 2..16 (`word & 0x1fffc`); returns the whole incoming pointer.
pub fn ui_vector_flags_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let word = rd32(c, this);
    let kept = word & VECTOR_FLAGS_KEEP & VECTOR_FLAGS_LIMIT;
    wr32(c, this, kept);
    this_full
}

/// `void UIEngine_GlobalCtors()` (0x3a6648): `UIEngine_StaticInitDestroy(1, 0xffff)`.
pub fn ui_engine_global_ctors(c: &mut Cpu) -> R<()> {
    call_full(
        c,
        UI_ENGINE_STATIC_INIT_DESTROY,
        [1, 0xffff, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void UIEngine_GlobalDtors()` (0x3a6668): `UIEngine_StaticInitDestroy(0, 0xffff)`.
pub fn ui_engine_global_dtors(c: &mut Cpu) -> R<()> {
    call_full(
        c,
        UI_ENGINE_STATIC_INIT_DESTROY,
        [0, 0xffff, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Leaf methods (0x003a4bd8 .. 0x003a6540). --------------------------------------------------

/// `int UIObject_HandleInput()` (0x3a4bd8): always 0.
pub fn ui_object_handle_input_003a4bd8() -> u64 {
    0
}

/// `void UIObject_RefreshText()` (0x3a4be0): empty leaf.
pub fn ui_object_refresh_text_003a4be0() {}

/// `void UIObject_Render()` (0x3a4be8): empty leaf.
pub fn ui_object_render_003a4be8() {}

/// `void UIObject_v18()` (0x3a4bf0): empty leaf.
pub fn ui_object_v18_003a4bf0() {}

/// `int UIIcon_GetType()` (0x3a4ea8): type `0x11`.
pub fn ui_icon_get_type_003a4ea8() -> u64 {
    0x11
}

/// `int cUIGroup_GetType()` (0x3a50f8): type `0x10`.
pub fn c_ui_group_get_type_003a50f8() -> u64 {
    0x10
}

/// `int UIMenu_GetType()` (0x3a5330): type `0x13`.
pub fn ui_menu_get_type_003a5330() -> u64 {
    0x13
}

/// `int UIPair_GetType()` (0x3a5500): type `0x15`.
pub fn ui_pair_get_type_003a5500() -> u64 {
    0x15
}

/// `int UIListBox_GetType()` (0x3a56a0): type `0x12`.
pub fn ui_list_box_get_type_003a56a0() -> u64 {
    0x12
}

/// `void UIListBox_v23(UIListBox* self, int enable)` (0x3a56d8): set bit 2 of the word at
/// `+0x74` from the whole unsigned 64-bit `enable`, return the stored word sign-extended.
pub fn ui_list_box_v23_003a56d8(c: &mut Cpu, this_full: u64, enable_full: u64) -> u64 {
    let this = this_full as u32;
    let word = rd32(c, this.wrapping_add(LIST_BOX_V23_FLAGS));
    let bit = if enable_full != 0 {
        LIST_BOX_V23_ACTIVE
    } else {
        0
    };
    let updated = (word & !LIST_BOX_V23_ACTIVE) | bit;
    wr32(c, this.wrapping_add(LIST_BOX_V23_FLAGS), updated);
    sx(updated)
}

/// `void UIState_Init()` (0x3a5aa8): empty leaf.
pub fn ui_state_init_003a5aa8() {}

/// `int UIState_TransitionIn()` (0x3a5ab0): always 0.
pub fn ui_state_transition_in_003a5ab0() -> u64 {
    0
}

/// `int UIState_HandleInput()` (0x3a5ab8): always 0.
pub fn ui_state_handle_input_003a5ab8() -> u64 {
    0
}

/// `int UIState_TransitionOut()` (0x3a5ac0): always 0.
pub fn ui_state_transition_out_003a5ac0() -> u64 {
    0
}

/// `void UIState_OnDeactivate()` (0x3a5ac8): empty leaf.
pub fn ui_state_on_deactivate_003a5ac8() {}

/// `void UIState_OnRender()` (0x3a5ad0): empty leaf.
pub fn ui_state_on_render_003a5ad0() {}

/// `int UIState_OnAnimEvent()` (0x3a5ad8): always 0.
pub fn ui_state_on_anim_event_003a5ad8() -> u64 {
    0
}

/// `void UIState_OnChildEvent()` (0x3a5b08): empty leaf.
pub fn ui_state_on_child_event_003a5b08() {}

/// `void UIState_OnWidgetCreated()` (0x3a5b10): empty leaf.
pub fn ui_state_on_widget_created_003a5b10() {}

/// `void UIState_OnWidgetAction()` (0x3a5b18): empty leaf.
pub fn ui_state_on_widget_action_003a5b18() {}

/// `int UIState_OnWidgetNotify()` (0x3a5b20): `0x101`.
pub fn ui_state_on_widget_notify_003a5b20() -> u64 {
    0x101
}

/// `int UIState_v21()` (0x3a5b28): `0x101`.
pub fn ui_state_v21_003a5b28() -> u64 {
    0x101
}

/// `int UIState_v22()` (0x3a5b30): `0x101`.
pub fn ui_state_v22_003a5b30() -> u64 {
    0x101
}

/// `int UIState_v23()` (0x3a5b38): always 0.
pub fn ui_state_v23_003a5b38() -> u64 {
    0
}

/// `int UIText_GetType()` (0x3a5df0): type `0x17`.
pub fn ui_text_get_type_003a5df0() -> u64 {
    0x17
}

/// `int cUIScroll_GetType()` (0x3a6000): type `0x21`.
pub fn c_ui_scroll_get_type_003a6000() -> u64 {
    0x21
}

/// `int cUIProgress_GetType()` (0x3a6168): type `0x19`.
pub fn c_ui_progress_get_type_003a6168() -> u64 {
    0x19
}

/// `int cUISlider_GetType()` (0x3a6220): type `0x16`.
pub fn c_ui_slider_get_type_003a6220() -> u64 {
    0x16
}

/// `int cUITextScroll_GetType()` (0x3a6330): type `0x20`.
pub fn c_ui_text_scroll_get_type_003a6330() -> u64 {
    0x20
}

/// `int UIVector_GetType()` (0x3a6540): type `0x18`.
pub fn ui_vector_get_type_003a6540() -> u64 {
    0x18
}

// --- UIVector_SetAnimParams (0x003a3808). ------------------------------------------------------

const VEC_VERTS: u32 = 0x80;
const VEC_COLS: u32 = 0x7c;
const VEC_COUNT_BITS: u32 = 0x74;
const VEC_FLAGS14: u32 = 0x14;

/// Scalar channels of `cUIVector::setChannelDataKCP` for keys `0..=16` (table `0x0049_4170`):
/// `(this offset, gp literal slot or 0)`; `None` keys do nothing, key 12 is the frame field.
fn vector_scalar_channel(key: u32) -> Option<(u32, u32)> {
    Some(match key {
        0 => (0x44, 0),
        1 => (0x48, 0),
        6 => (0x60, 0),
        7 => (0x64, 0),
        9 => (0x50, 0x24f0),
        10 => (0x54, 0x24ec),
        13 => (0x1c, 0x24e8),
        14 => (0x20, 0x24e4),
        15 => (0x24, 0x24e0),
        16 => (0x28, 0x24dc),
        _ => return None,
    })
}

/// `void cUIVector::setChannelDataKCP(cUIVector* this, u32 count, short* pairs)` (0x3a3808):
/// apply `count` (key, value) 16-bit pairs. Keys `0..=16` set scalar fields (some scaled by a
/// `gp` literal; key 12 packs six bits into the flags word at `+0x14`); keys from 21 up address
/// per-vertex data: `(key - 21) / 9` is the vertex index (16 bits, bounded by `this+0x74 >> 17`)
/// and the remainder picks a position component (`0..=2`, 12-byte stride at `*(this+0x80)`) or a
/// colour component (`5..=8`, 16-byte stride at `*(this+0x7c)`). Keys 17..=20 and negative keys
/// are skipped; nothing happens when `*(this+0x80)` is null. The jump-table entry dispatch of the
/// old body (tables `0x0049_4140`/`0x0049_4170`, fragments `0x3a3898..0x3a39dc`) is folded in.
pub fn ui_vector_set_anim_params(c: &mut Cpu, this: u32, count_full: u64, pairs: u32) {
    if c.lw(this.wrapping_add(VEC_VERTS)) == 0 || count_full == 0 {
        return;
    }
    let mut ptr = pairs;
    let mut counter: u64 = 0;
    loop {
        let value = FpuF32::from_i32(c.lh(ptr.wrapping_add(2)) as i32);
        let key = c.lh(ptr);
        if (key as i64) < 21 {
            if key < 0x11 {
                vector_scalar_set(c, this, key as u32, value);
            }
        } else {
            let k = (key as u32).wrapping_sub(0x15) as i32;
            let (quot, rem) = (k / 9, (k % 9) as u32);
            let idx = (quot as u32) & 0xffff;
            let limit = (c.lw(this.wrapping_add(VEC_COUNT_BITS)) as u32) >> 17;
            if idx < limit {
                let at = match rem {
                    0..=2 => Some(
                        (c.lw(this.wrapping_add(VEC_VERTS)) as u32)
                            .wrapping_add(idx * 12)
                            .wrapping_add(4 * rem),
                    ),
                    5..=8 => Some(
                        (c.lw(this.wrapping_add(VEC_COLS)) as u32)
                            .wrapping_add(idx << 4)
                            .wrapping_add(4 * (rem - 5)),
                    ),
                    _ => None,
                };
                if let Some(at) = at {
                    c.sw(at, value.0 as u64);
                }
            }
        }
        counter = sx((counter as u32).wrapping_add(1));
        let more = counter < count_full;
        ptr = ptr.wrapping_add(4);
        if !more {
            break;
        }
    }
}

fn vector_scalar_set(c: &mut Cpu, this: u32, key: u32, value: FpuF32) {
    if key == 12 {
        let bits = ((value.to_i32() as u32) & 0x3f) << 13;
        let flags = rd32(c, this.wrapping_add(VEC_FLAGS14));
        wr32(
            c,
            this.wrapping_add(VEC_FLAGS14),
            (flags & 0xfff8_1fff) | bits,
        );
    } else if let Some((off, lit)) = vector_scalar_channel(key) {
        let stored = if lit == 0 {
            value
        } else {
            let gp = c.g[GP][0] as u32;
            value * FpuF32(c.bus.read32(gp.wrapping_sub(lit)))
        };
        c.sw(this.wrapping_add(off), stored.0 as u64);
    }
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

fn a_ui_vector_set_anim_params(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_vector_set_anim_params(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    done_void(c, ra, Ok(()));
}

fn a_c_ui_group_set_offset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    c_ui_group_set_offset(c, arg64(c, 0), farg(c, 0), farg(c, 1));
    done_void(c, ra, Ok(()));
}

fn a_c_ui_group_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_group_ctor_2(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ui_group_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_group_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_c_ui_group_first_child(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_group_first_child(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ui_group_last_child(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_group_last_child(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_group_get_child_at(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_group_get_child_at(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_group_push_front_child(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_group_push_front_child(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_group_push_back_child(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_group_push_back_child(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_menu_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_menu_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_ui_pair_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_ctor_2(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_pair_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_ui_pair_set_first(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_set_first(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_pair_set_second(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_pair_set_second(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_list_box_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_box_ctor_2(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_state_ctor_3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_state_ctor_3(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_screen_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_screen_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_screen_add_root_child(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_add_root_child(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_text_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_text_ctor_2(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_cui_scroll_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cui_scroll_ctor_2(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_cui_scroll_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cui_scroll_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_ui_scroll_set_up_thread_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_scroll_set_up_thread_name(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_scroll_set_down_thread_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_scroll_set_down_thread_name(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_progress_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_progress_ctor_2(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_progress_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_progress_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_ui_slider_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_slider_ctor_2(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_slider_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_slider_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_ui_text_scroll_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_text_scroll_ctor_2(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_text_scroll_list_first(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_text_scroll_list_first(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_cui_text_scroll_list_last(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cui_text_scroll_list_last(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_cui_text_scroll_list_get_at(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cui_text_scroll_list_get_at(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_cui_text_scroll_list_push_front(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cui_text_scroll_list_push_front(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_cui_text_scroll_list_push_back(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cui_text_scroll_list_push_back(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_vector_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_vector_ctor_2(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_object_flags_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_object_flags_ctor(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_ui_list_box_flags_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_list_box_flags_ctor(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_ui_list_box_scroll_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_list_box_scroll_ctor(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_ui_state_flags_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_state_flags_ctor(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_ui_text_flags_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_text_flags_ctor(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_c_ui_text_scroll_flags_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_ui_text_scroll_flags_ctor(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_ui_vector_flags_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_vector_flags_ctor(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_ui_engine_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_engine_global_ctors(c);
    done_void(c, ra, r);
}

fn a_ui_engine_global_dtors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_engine_global_dtors(c);
    done_void(c, ra, r);
}

fn a_ui_object_handle_input_003a4bd8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_object_handle_input_003a4bd8();
    done_u64(c, ra, Ok(v));
}

fn a_ui_object_refresh_text_003a4be0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_object_refresh_text_003a4be0();
    done_void(c, ra, Ok(()));
}

fn a_ui_object_render_003a4be8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_object_render_003a4be8();
    done_void(c, ra, Ok(()));
}

fn a_ui_object_v18_003a4bf0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_object_v18_003a4bf0();
    done_void(c, ra, Ok(()));
}

fn a_ui_icon_get_type_003a4ea8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_icon_get_type_003a4ea8();
    done_u64(c, ra, Ok(v));
}

fn a_c_ui_group_get_type_003a50f8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_ui_group_get_type_003a50f8();
    done_u64(c, ra, Ok(v));
}

fn a_ui_menu_get_type_003a5330(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_menu_get_type_003a5330();
    done_u64(c, ra, Ok(v));
}

fn a_ui_pair_get_type_003a5500(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_pair_get_type_003a5500();
    done_u64(c, ra, Ok(v));
}

fn a_ui_list_box_get_type_003a56a0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_list_box_get_type_003a56a0();
    done_u64(c, ra, Ok(v));
}

fn a_ui_list_box_v23_003a56d8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_list_box_v23_003a56d8(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, Ok(v));
}

fn a_ui_state_init_003a5aa8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_state_init_003a5aa8();
    done_void(c, ra, Ok(()));
}

fn a_ui_state_transition_in_003a5ab0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_state_transition_in_003a5ab0();
    done_u64(c, ra, Ok(v));
}

fn a_ui_state_handle_input_003a5ab8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_state_handle_input_003a5ab8();
    done_u64(c, ra, Ok(v));
}

fn a_ui_state_transition_out_003a5ac0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_state_transition_out_003a5ac0();
    done_u64(c, ra, Ok(v));
}

fn a_ui_state_on_deactivate_003a5ac8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_state_on_deactivate_003a5ac8();
    done_void(c, ra, Ok(()));
}

fn a_ui_state_on_render_003a5ad0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_state_on_render_003a5ad0();
    done_void(c, ra, Ok(()));
}

fn a_ui_state_on_anim_event_003a5ad8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_state_on_anim_event_003a5ad8();
    done_u64(c, ra, Ok(v));
}

fn a_ui_state_on_child_event_003a5b08(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_state_on_child_event_003a5b08();
    done_void(c, ra, Ok(()));
}

fn a_ui_state_on_widget_created_003a5b10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_state_on_widget_created_003a5b10();
    done_void(c, ra, Ok(()));
}

fn a_ui_state_on_widget_action_003a5b18(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_state_on_widget_action_003a5b18();
    done_void(c, ra, Ok(()));
}

fn a_ui_state_on_widget_notify_003a5b20(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_state_on_widget_notify_003a5b20();
    done_u64(c, ra, Ok(v));
}

fn a_ui_state_v21_003a5b28(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_state_v21_003a5b28();
    done_u64(c, ra, Ok(v));
}

fn a_ui_state_v22_003a5b30(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_state_v22_003a5b30();
    done_u64(c, ra, Ok(v));
}

fn a_ui_state_v23_003a5b38(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_state_v23_003a5b38();
    done_u64(c, ra, Ok(v));
}

fn a_ui_text_get_type_003a5df0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_text_get_type_003a5df0();
    done_u64(c, ra, Ok(v));
}

fn a_c_ui_scroll_get_type_003a6000(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_ui_scroll_get_type_003a6000();
    done_u64(c, ra, Ok(v));
}

fn a_c_ui_progress_get_type_003a6168(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_ui_progress_get_type_003a6168();
    done_u64(c, ra, Ok(v));
}

fn a_c_ui_slider_get_type_003a6220(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_ui_slider_get_type_003a6220();
    done_u64(c, ra, Ok(v));
}

fn a_c_ui_text_scroll_get_type_003a6330(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_ui_text_scroll_get_type_003a6330();
    done_u64(c, ra, Ok(v));
}

fn a_ui_vector_get_type_003a6540(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_vector_get_type_003a6540();
    done_u64(c, ra, Ok(v));
}

/// The replacements of this unit: (address, adapter, name). `UIObject_AnimLoopTail`
/// (0x003a_0274) is unreachable and not written (see the module docs).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_3808,
        a_ui_vector_set_anim_params,
        "UIVector_SetAnimParams",
    ),
    (0x003a_4fb8, a_c_ui_group_set_offset, "cUIGroup_SetOffset"),
    (0x003a_4fe0, a_c_ui_group_ctor_2, "cUIGroup_ctor_2"),
    (0x003a_5028, a_c_ui_group_ctor, "cUIGroup_ctor"),
    (0x003a_5100, a_c_ui_group_first_child, "cUIGroup_FirstChild"),
    (0x003a_5120, a_c_ui_group_last_child, "cUIGroup_LastChild"),
    (0x003a_5140, a_ui_group_get_child_at, "cUIGroup_GetChildAt"),
    (
        0x003a_5160,
        a_ui_group_push_front_child,
        "cUIGroup_PushFrontChild",
    ),
    (
        0x003a_5180,
        a_ui_group_push_back_child,
        "cUIGroup_PushBackChild",
    ),
    (0x003a_5230, a_ui_menu_ctor, "UIMenu_ctor"),
    (0x003a_5420, a_ui_pair_ctor_2, "UIPair_ctor_2"),
    (0x003a_5468, a_ui_pair_ctor, "UIPair_ctor"),
    (0x003a_5530, a_ui_pair_set_first, "UIPair_SetFirst"),
    (0x003a_5588, a_ui_pair_set_second, "UIPair_SetSecond"),
    (0x003a_55d8, a_ui_list_box_ctor_2, "UIListBox_ctor_2"),
    (0x003a_57b8, a_ui_state_ctor_3, "UIState_ctor_3"),
    (0x003a_5b98, a_ui_screen_ctor, "UIScreen_ctor"),
    (0x003a_5c08, a_ui_screen_ctor_2, "UIScreen_ctor_2"),
    (
        0x003a_5cf0,
        a_ui_screen_add_root_child,
        "UIScreen_AddRootChild",
    ),
    (0x003a_5d60, a_ui_text_ctor_2, "UIText_ctor_2"),
    (0x003a_5f60, a_cui_scroll_ctor_2, "cUIScroll_ctor_2"),
    (0x003a_5fa0, a_cui_scroll_ctor, "cUIScroll_ctor"),
    (
        0x003a_6038,
        a_ui_scroll_set_up_thread_name,
        "cUIScroll_SetUpThreadName",
    ),
    (
        0x003a_6088,
        a_ui_scroll_set_down_thread_name,
        "cUIScroll_SetDownThreadName",
    ),
    (0x003a_60e0, a_ui_progress_ctor_2, "cUIProgress_ctor_2"),
    (0x003a_6120, a_ui_progress_ctor, "cUIProgress_ctor"),
    (0x003a_6190, a_ui_slider_ctor_2, "cUISlider_ctor_2"),
    (0x003a_61d0, a_ui_slider_ctor, "cUISlider_ctor"),
    (0x003a_6250, a_ui_text_scroll_ctor_2, "cUITextScroll_ctor_2"),
    (
        0x003a_63e0,
        a_ui_text_scroll_list_first,
        "cUITextScroll_ListFirst",
    ),
    (
        0x003a_6400,
        a_cui_text_scroll_list_last,
        "cUITextScroll_ListLast",
    ),
    (
        0x003a_6420,
        a_cui_text_scroll_list_get_at,
        "cUITextScroll_ListGetAt",
    ),
    (
        0x003a_6440,
        a_cui_text_scroll_list_push_front,
        "cUITextScroll_ListPushFront",
    ),
    (
        0x003a_6460,
        a_cui_text_scroll_list_push_back,
        "cUITextScroll_ListPushBack",
    ),
    (0x003a_64f8, a_ui_vector_ctor_2, "UIVector_ctor_2"),
    (0x003a_6548, a_ui_object_flags_ctor, "UIObjectFlags_ctor"),
    (0x003a_65a0, a_ui_list_box_flags_ctor, "UIListBoxFlags_ctor"),
    (
        0x003a_65b8,
        a_ui_list_box_scroll_ctor,
        "UIListBoxScroll_ctor",
    ),
    (0x003a_65d8, a_ui_state_flags_ctor, "UIStateFlags_ctor"),
    (0x003a_65e8, a_ui_text_flags_ctor, "UITextFlags_ctor"),
    (
        0x003a_6600,
        a_c_ui_text_scroll_flags_ctor,
        "cUITextScrollFlags_ctor",
    ),
    (0x003a_6618, a_ui_vector_flags_ctor, "UIVectorFlags_ctor"),
    (
        0x003a_6648,
        a_ui_engine_global_ctors,
        "UIEngine_GlobalCtors",
    ),
    (
        0x003a_6668,
        a_ui_engine_global_dtors,
        "UIEngine_GlobalDtors",
    ),
    (
        0x003a_4bd8,
        a_ui_object_handle_input_003a4bd8,
        "UIObject_HandleInput",
    ),
    (
        0x003a_4be0,
        a_ui_object_refresh_text_003a4be0,
        "UIObject_RefreshText",
    ),
    (0x003a_4be8, a_ui_object_render_003a4be8, "UIObject_Render"),
    (0x003a_4bf0, a_ui_object_v18_003a4bf0, "UIObject_v18"),
    (0x003a_4ea8, a_ui_icon_get_type_003a4ea8, "UIIcon_GetType"),
    (
        0x003a_50f8,
        a_c_ui_group_get_type_003a50f8,
        "cUIGroup_GetType",
    ),
    (0x003a_5330, a_ui_menu_get_type_003a5330, "UIMenu_GetType"),
    (0x003a_5500, a_ui_pair_get_type_003a5500, "UIPair_GetType"),
    (
        0x003a_56a0,
        a_ui_list_box_get_type_003a56a0,
        "UIListBox_GetType",
    ),
    (0x003a_56d8, a_ui_list_box_v23_003a56d8, "UIListBox_v23"),
    (0x003a_5aa8, a_ui_state_init_003a5aa8, "UIState_Init"),
    (
        0x003a_5ab0,
        a_ui_state_transition_in_003a5ab0,
        "UIState_TransitionIn",
    ),
    (
        0x003a_5ab8,
        a_ui_state_handle_input_003a5ab8,
        "UIState_HandleInput",
    ),
    (
        0x003a_5ac0,
        a_ui_state_transition_out_003a5ac0,
        "UIState_TransitionOut",
    ),
    (
        0x003a_5ac8,
        a_ui_state_on_deactivate_003a5ac8,
        "UIState_OnDeactivate",
    ),
    (
        0x003a_5ad0,
        a_ui_state_on_render_003a5ad0,
        "UIState_OnRender",
    ),
    (
        0x003a_5ad8,
        a_ui_state_on_anim_event_003a5ad8,
        "UIState_OnAnimEvent",
    ),
    (
        0x003a_5b08,
        a_ui_state_on_child_event_003a5b08,
        "UIState_OnChildEvent",
    ),
    (
        0x003a_5b10,
        a_ui_state_on_widget_created_003a5b10,
        "UIState_OnWidgetCreated",
    ),
    (
        0x003a_5b18,
        a_ui_state_on_widget_action_003a5b18,
        "UIState_OnWidgetAction",
    ),
    (
        0x003a_5b20,
        a_ui_state_on_widget_notify_003a5b20,
        "UIState_OnWidgetNotify",
    ),
    (0x003a_5b28, a_ui_state_v21_003a5b28, "UIState_v21"),
    (0x003a_5b30, a_ui_state_v22_003a5b30, "UIState_v22"),
    (0x003a_5b38, a_ui_state_v23_003a5b38, "UIState_v23"),
    (0x003a_5df0, a_ui_text_get_type_003a5df0, "UIText_GetType"),
    (
        0x003a_6000,
        a_c_ui_scroll_get_type_003a6000,
        "cUIScroll_GetType",
    ),
    (
        0x003a_6168,
        a_c_ui_progress_get_type_003a6168,
        "cUIProgress_GetType",
    ),
    (
        0x003a_6220,
        a_c_ui_slider_get_type_003a6220,
        "cUISlider_GetType",
    ),
    (
        0x003a_6330,
        a_c_ui_text_scroll_get_type_003a6330,
        "cUITextScroll_GetType",
    ),
    (
        0x003a_6540,
        a_ui_vector_get_type_003a6540,
        "UIVector_GetType",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uivector_3`).
    const GATE: u32 = DATA + 0x4140;
    const MAGIC: u32 = 0x5e28_0017;

    // This module's fixture range: DATA + 0x1740000 .. DATA + 0x1780000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX + 0x000;
    const CFG: u32 = FIX + 0x100;
    const CFG_STRLEN: u32 = CFG + 0x00;
    const OBJ: u32 = FIX + 0x1000;
    const OLDW: u32 = FIX + 0x1800;
    const VT: u32 = FIX + 0x1a00;
    const NAME: u32 = FIX + 0x1c00;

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

    /// A whole 64-bit forwarded lane: zero, noncanonical high bits, sign-extended-looking, random.
    fn lane(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_1234_5678,
            2 => 0xffff_ffff_0000_0001,
            _ => full64(r),
        }
    }

    fn mix2(a: u64, b: u64) -> u64 {
        fakes::mix(a ^ b.rotate_left(17) ^ 0x5e28_0017_9e37_79b9)
    }

    fn mix3(a: u64, b: u64, d: u64) -> u64 {
        fakes::mix(a ^ b.rotate_left(17) ^ d.rotate_left(41) ^ 0x5e28_0017_1234_5678)
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put64(c, RESULT + 8, 0);
        put64(c, CFG_STRLEN, 0);
        arm(c);
        r
    }

    fn ctor_prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, OBJ, 0x100);
        c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let v: u64 = $body;
                    $c.g[V0][0] = v;
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        }
    }

    gated_fakes! {
        fake_object_ctor s13 OVERRIDE_0039FB30 f_0039fb30__generated |c| {
            let a0 = c.g[A0][0];
            let v = mix3(a0, c.g[A1][0], c.g[A2][0]);
            c.bus.write32((a0 as u32).wrapping_add(0x14), v as u32);
            v
        };
        fake_list_ctor s13 OVERRIDE_003977E8 f_003977e8__generated |c| {
            let a0 = c.g[A0][0];
            let v = mix2(a0, 0x11);
            c.bus.write32(a0 as u32, v as u32);
            v
        };
        fake_list_first s13 OVERRIDE_00397840 f_00397840__generated |c| {
            mix2(c.g[A0][0], 0x21)
        };
        fake_list_last s13 OVERRIDE_00397858 f_00397858__generated |c| {
            mix2(c.g[A0][0], 0x22)
        };
        fake_list_get_at s13 OVERRIDE_00397870 f_00397870__generated |c| {
            mix3(c.g[A0][0], c.g[A1][0], 0x23)
        };
        fake_list_push_front s13 OVERRIDE_003978F0 f_003978f0__generated |c| {
            mix3(c.g[A0][0], c.g[A1][0], 0x24)
        };
        fake_list_push_back s13 OVERRIDE_00397910 f_00397910__generated |c| {
            mix3(c.g[A0][0], c.g[A1][0], 0x25)
        };
        fake_menu_flags s13 OVERRIDE_003A5338 f_003a5338__generated |c| {
            let a0 = c.g[A0][0];
            let v = mix2(a0, 0x26);
            c.bus.write8(a0 as u32, v as u8);
            v
        };
        fake_pair_flags s13 OVERRIDE_003A5508 f_003a5508__generated |c| {
            let a0 = c.g[A0][0];
            let v = mix2(a0, 0x27);
            c.bus.write8(a0 as u32, v as u8);
            v
        };
        fake_listbox_flags s13 OVERRIDE_003A65A0 f_003a65a0__generated |c| {
            let a0 = c.g[A0][0];
            let v = mix2(a0, 0x28);
            c.bus.write8(a0 as u32, v as u8);
            v
        };
        fake_listbox_scroll s13 OVERRIDE_003A65B8 f_003a65b8__generated |c| {
            let a0 = c.g[A0][0];
            let v = mix2(a0, 0x29);
            c.bus.write32(a0 as u32, v as u32);
            c.bus.write32((a0 as u32).wrapping_add(4), (v >> 32) as u32);
            v
        };
        fake_state_flags s13 OVERRIDE_003A65D8 f_003a65d8__generated |c| {
            let a0 = c.g[A0][0];
            let v = mix2(a0, 0x2a);
            c.bus.write16(a0 as u32, v as u16);
            v
        };
        fake_text_flags s13 OVERRIDE_003A65E8 f_003a65e8__generated |c| {
            let a0 = c.g[A0][0];
            let v = mix2(a0, 0x2b);
            c.bus.write8(a0 as u32, v as u8);
            v
        };
        fake_text_scroll_flags s13 OVERRIDE_003A6600 f_003a6600__generated |c| {
            let a0 = c.g[A0][0];
            let v = mix2(a0, 0x2c);
            c.bus.write8(a0 as u32, v as u8);
            v
        };
        fake_vector_flags s13 OVERRIDE_003A6618 f_003a6618__generated |c| {
            let a0 = c.g[A0][0];
            let v = mix2(a0, 0x2d);
            c.bus.write32(a0 as u32, v as u32);
            v
        };
        fake_engine_init s13 OVERRIDE_003A3F48 f_003a3f48__generated |c| {
            mix3(c.g[A0][0], c.g[A1][0], 0x2e)
        };
        fake_screen_flags s04 OVERRIDE_001DD580 f_001dd580__generated |c| {
            let a0 = c.g[A0][0];
            let v = mix2(a0, 0x2f);
            c.bus.write16(a0 as u32, v as u16);
            v
        };
        fake_strlen s15 OVERRIDE_00416810 f_00416810__generated |c| {
            c.bus.read64(CFG_STRLEN)
        };
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let mut i = 0u32;
            while i < 40 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 { break; }
                i += 1;
            }
            mix3(c.g[A0][0], c.g[A1][0], 0x30)
        };
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT + 8, c.pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT + 8, c.pc as u64);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.pc as u64);
            }
        };
    }

    fn leaf_u64(c: &mut Cpu, seed: u32, entry: u32) {
        let _ = prepare(c, seed, entry);
    }

    // --- UIVector_SetAnimParams (0x003a3808). --------------------------------------------------
    // Branches: null vertex pointer; count 0; keys 0..=16 (the scalar fields, the scaled ones and
    // the frame bits), 17..=20 and negative keys (skipped), vertex keys 21.. with every remainder
    // 0..8 (position 0..=2, colour 5..=8, nothing for 3/4) and the index below and at/above the
    // limit from `this+0x74 >> 17`; the jump-table fragments of the old body are folded in and
    // their call entries dropped by the map.
    pair_void!(
        old_ui_vector_set_anim_params,
        new_ui_vector_set_anim_params,
        old_ui_vector_set_anim_params_body,
        a_ui_vector_set_anim_params
    );

    /// The jump-table fragments the old body runs (`docs/porting/fragments.tsv`: the case labels
    /// 0x3a3898..0x3a39dc and the loop tail 0x3a39e0). The game's slot table points them at the
    /// halting `fragment_unreachable`; the old run gets their generated bodies back.
    const VEC_FRAGMENTS: [u32; 19] = [
        0x003a_3898,
        0x003a_38a8,
        0x003a_38b8,
        0x003a_38c8,
        0x003a_38dc,
        0x003a_38f0,
        0x003a_3904,
        0x003a_3938,
        0x003a_3940,
        0x003a_3948,
        0x003a_3958,
        0x003a_3968,
        0x003a_3994,
        0x003a_39a4,
        0x003a_39b4,
        0x003a_39c4,
        0x003a_39d4,
        0x003a_39dc,
        0x003a_39e0,
    ];

    /// Runs `old` with the generated bodies in the slots of `fragments`, and puts the slots back.
    fn with_generated_fragments(c: &mut Cpu, fragments: &[u32], old: fn(&mut Cpu)) {
        let saved: Vec<(u32, fn(&mut Cpu))> = fragments
            .iter()
            .map(|&at| (at, ssx3_game_base::ports::get(at).expect("fragment slot")))
            .collect();
        for &at in fragments {
            let body = ssx3_ee::generated_body(at).expect("fragment body");
            assert!(ssx3_game_base::ports::set(at, body));
        }
        old(c);
        for (at, f) in saved {
            assert!(ssx3_game_base::ports::set(at, f));
        }
    }

    fn old_ui_vector_set_anim_params_body(c: &mut Cpu) {
        with_generated_fragments(c, &VEC_FRAGMENTS, ssx3_ee::s13::f_003a3808__generated);
    }

    const VEC_OBJ: u32 = FIX + 0x2000;
    const VEC_VERTS_AT: u32 = FIX + 0x2400;
    const VEC_COLS_AT: u32 = FIX + 0x2800;
    const VEC_PAIRS: u32 = FIX + 0x2c00;
    const VEC_TABLE_A: [u32; 9] = [
        0x003a_3898,
        0x003a_38a8,
        0x003a_38b8,
        0x003a_39e0,
        0x003a_39e0,
        0x003a_38c8,
        0x003a_38dc,
        0x003a_38f0,
        0x003a_3904,
    ];
    const VEC_TABLE_B: [u32; 17] = [
        0x003a_3938,
        0x003a_3940,
        0x003a_39e0,
        0x003a_39e0,
        0x003a_39e0,
        0x003a_39e0,
        0x003a_39d4,
        0x003a_39dc,
        0x003a_39e0,
        0x003a_3948,
        0x003a_3958,
        0x003a_39e0,
        0x003a_3968,
        0x003a_3994,
        0x003a_39a4,
        0x003a_39b4,
        0x003a_39c4,
    ];

    fn vector_params_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let target = r[0] as u32;
        if (0x003a_3808..0x003a_39f8).contains(&target) {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    #[test]
    fn ui_vector_set_anim_params_boundary() {
        const ENTRY: u32 = 0x003a_3808;
        let keys: [u16; 62] = [
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 0x8000,
            0xffff, 0x1234, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38,
            39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 60, 61, 62, 63, 75, 0x7fff, 0x4000,
        ];
        fakes::boundary_mapped(
            old_ui_vector_set_anim_params,
            new_ui_vector_set_anim_params,
            384,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.hooks.jump_out = ssx3_ps2::machine::jump_out;
                for (i, entry) in VEC_TABLE_A.iter().enumerate() {
                    put32(c, 0x0049_4140 + 4 * i as u32, *entry);
                }
                for (i, entry) in VEC_TABLE_B.iter().enumerate() {
                    put32(c, 0x0049_4170 + 4 * i as u32, *entry);
                }
                for lit in [0x24f0u32, 0x24ec, 0x24e8, 0x24e4, 0x24e0, 0x24dc] {
                    let v = r.edge_f32();
                    c.bus.write32(GAME_GP.wrapping_sub(lit), v);
                }
                fill(c, &mut r, VEC_OBJ, 0x100 / 4);
                fill(c, &mut r, VEC_VERTS_AT, 0x400 / 4);
                fill(c, &mut r, VEC_COLS_AT, 0x400 / 4);
                let verts = if seed % 11 == 0 { 0 } else { VEC_VERTS_AT };
                put32(c, VEC_OBJ + 0x80, verts);
                put32(c, VEC_OBJ + 0x7c, VEC_COLS_AT);
                let limit = [0u32, 3, 6][(seed / 3 % 3) as usize];
                put32(c, VEC_OBJ + 0x74, (limit << 17) | (r.next_u32() & 0x1_ffff));
                let count = if seed % 7 == 0 {
                    0u32
                } else {
                    1 + (seed / 7) % 4
                };
                for i in 0..4u32 {
                    let key = keys[((seed as usize) * 5 + i as usize * 13) % keys.len()];
                    let val = (r.next_u32() & 0xffff) as u16;
                    c.bus.write16(VEC_PAIRS + 4 * i, key);
                    c.bus.write16(VEC_PAIRS + 4 * i + 2, val);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | VEC_OBJ as u64;
                c.g[A1][0] = count as u64;
                c.g[A2][0] = high_bits(&mut r, seed + 1) | VEC_PAIRS as u64;
            },
            vector_params_map,
            &[],
        );
    }

    // --- cUIGroup_SetOffset (0x003a4fb8). ------------------------------------------------------
    // Branches: straight-line leaf; aligned and unaligned object pointers; edge float bits.
    pair_void!(
        old_c_ui_group_set_offset,
        new_c_ui_group_set_offset,
        ssx3_ee::s13::f_003a4fb8__generated,
        a_c_ui_group_set_offset
    );

    #[test]
    fn c_ui_group_set_offset_boundary() {
        fakes::boundary_mapped(
            old_c_ui_group_set_offset,
            new_c_ui_group_set_offset,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_4fb8);
                let obj = OBJ + (seed % 8);
                fill(c, &mut r, OBJ, 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cUIGroup_ctor_2 (0x003a4fe0). ---------------------------------------------------------
    // Branches: straight-line; calls UIObject_ctor(this,0,0) then UIList_ctor(this+0x74).
    pair_u64!(
        old_c_ui_group_ctor_2,
        new_c_ui_group_ctor_2,
        ssx3_ee::s13::f_003a4fe0__generated,
        a_c_ui_group_ctor_2
    );

    #[test]
    fn c_ui_group_ctor_2_boundary() {
        fakes::boundary(
            old_c_ui_group_ctor_2,
            new_c_ui_group_ctor_2,
            32,
            &|c, seed| {
                let _r = ctor_prepare(c, seed, 0x003a_4fe0);
            },
        );
    }

    // --- cUIGroup_ctor (0x003a5028). -----------------------------------------------------------
    // Branches: straight-line; whole a1/a2 forwarded to UIObject_ctor; vtable then UIList_ctor.
    pair_u64!(
        old_c_ui_group_ctor,
        new_c_ui_group_ctor,
        ssx3_ee::s13::f_003a5028__generated,
        a_c_ui_group_ctor
    );

    #[test]
    fn c_ui_group_ctor_boundary() {
        fakes::boundary(old_c_ui_group_ctor, new_c_ui_group_ctor, 32, &|c, seed| {
            let mut r = ctor_prepare(c, seed, 0x003a_5028);
            c.g[A1][0] = lane(&mut r, seed);
            c.g[A2][0] = lane(&mut r, seed + 1);
        });
    }

    // --- cUIGroup_FirstChild (0x003a5100). -----------------------------------------------------
    // Branches: straight-line; forwards self+0x74 and returns the list result whole.
    pair_u64!(
        old_c_ui_group_first_child,
        new_c_ui_group_first_child,
        ssx3_ee::s13::f_003a5100__generated,
        a_c_ui_group_first_child
    );

    #[test]
    fn c_ui_group_first_child_boundary() {
        fakes::boundary(
            old_c_ui_group_first_child,
            new_c_ui_group_first_child,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_5100);
                fill(c, &mut r, OBJ, 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
        );
    }

    // --- cUIGroup_LastChild (0x003a5120). ------------------------------------------------------
    // Branches: straight-line; forwards self+0x74 and returns the list result whole.
    pair_u64!(
        old_c_ui_group_last_child,
        new_c_ui_group_last_child,
        ssx3_ee::s13::f_003a5120__generated,
        a_c_ui_group_last_child
    );

    #[test]
    fn c_ui_group_last_child_boundary() {
        fakes::boundary(
            old_c_ui_group_last_child,
            new_c_ui_group_last_child,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_5120);
                fill(c, &mut r, OBJ, 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
        );
    }

    // --- cUIGroup_GetChildAt (0x003a5140). -----------------------------------------------------
    // Branches: straight-line; forwards self+0x74 and whole a1 index.
    pair_u64!(
        old_ui_group_get_child_at,
        new_ui_group_get_child_at,
        ssx3_ee::s13::f_003a5140__generated,
        a_ui_group_get_child_at
    );

    #[test]
    fn ui_group_get_child_at_boundary() {
        fakes::boundary(
            old_ui_group_get_child_at,
            new_ui_group_get_child_at,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_5140);
                fill(c, &mut r, OBJ, 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = lane(&mut r, seed);
            },
        );
    }

    // --- cUIGroup_PushFrontChild (0x003a5160). -------------------------------------------------
    // Branches: straight-line; forwards self+0x74 and whole a1 item.
    pair_u64!(
        old_ui_group_push_front_child,
        new_ui_group_push_front_child,
        ssx3_ee::s13::f_003a5160__generated,
        a_ui_group_push_front_child
    );

    #[test]
    fn ui_group_push_front_child_boundary() {
        fakes::boundary(
            old_ui_group_push_front_child,
            new_ui_group_push_front_child,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_5160);
                fill(c, &mut r, OBJ, 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = lane(&mut r, seed);
            },
        );
    }

    // --- cUIGroup_PushBackChild (0x003a5180). --------------------------------------------------
    // Branches: straight-line; forwards self+0x74 and whole a1 item.
    pair_u64!(
        old_ui_group_push_back_child,
        new_ui_group_push_back_child,
        ssx3_ee::s13::f_003a5180__generated,
        a_ui_group_push_back_child
    );

    #[test]
    fn ui_group_push_back_child_boundary() {
        fakes::boundary(
            old_ui_group_push_back_child,
            new_ui_group_push_back_child,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_5180);
                fill(c, &mut r, OBJ, 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = lane(&mut r, seed);
            },
        );
    }

    // --- UIMenu_ctor (0x003a5230). -------------------------------------------------------------
    // Branches: straight-line; a1/a2 forwarded to UIObject_ctor; list, flags ctor, tail stores.
    pair_u64!(
        old_ui_menu_ctor,
        new_ui_menu_ctor,
        ssx3_ee::s13::f_003a5230__generated,
        a_ui_menu_ctor
    );

    #[test]
    fn ui_menu_ctor_boundary() {
        fakes::boundary(old_ui_menu_ctor, new_ui_menu_ctor, 32, &|c, seed| {
            let mut r = ctor_prepare(c, seed, 0x003a_5230);
            c.g[A1][0] = lane(&mut r, seed);
            c.g[A2][0] = lane(&mut r, seed + 1);
        });
    }

    // --- UIPair_ctor_2 (0x003a5420). -----------------------------------------------------------
    // Branches: straight-line; UIObject_ctor(this,0,0), vtable, UIPairFlags_ctor(this+0x74).
    pair_u64!(
        old_ui_pair_ctor_2,
        new_ui_pair_ctor_2,
        ssx3_ee::s13::f_003a5420__generated,
        a_ui_pair_ctor_2
    );

    #[test]
    fn ui_pair_ctor_2_boundary() {
        fakes::boundary(old_ui_pair_ctor_2, new_ui_pair_ctor_2, 32, &|c, seed| {
            let _r = ctor_prepare(c, seed, 0x003a_5420);
        });
    }

    // --- UIPair_ctor (0x003a5468). -------------------------------------------------------------
    // Branches: straight-line; whole a1/a2 forwarded; flags word +0x14 read after the flags ctor,
    // bit 1 set, widget slots +0x78/+0x7c cleared.
    pair_u64!(
        old_ui_pair_ctor,
        new_ui_pair_ctor,
        ssx3_ee::s13::f_003a5468__generated,
        a_ui_pair_ctor
    );

    #[test]
    fn ui_pair_ctor_boundary() {
        fakes::boundary(old_ui_pair_ctor, new_ui_pair_ctor, 32, &|c, seed| {
            let mut r = ctor_prepare(c, seed, 0x003a_5468);
            c.g[A1][0] = lane(&mut r, seed);
            c.g[A2][0] = lane(&mut r, seed + 1);
        });
    }

    // --- UIPair_SetFirst / SetSecond (0x003a5530, 0x003a5588). ---------------------------------
    // Branches: old widget null (no call) vs present (slot 3 call with signed delta and flag 3),
    // two synthetic virtual targets, store of low word; old and new return to caller.
    fn pair_set_fixture(c: &mut Cpu, seed: u32, entry: u32, field: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, OBJ, 0x60);
        fill(c, &mut r, OLDW, 0x20);
        fill(c, &mut r, VT, 0x20);
        if seed % 2 == 0 {
            put32(c, OBJ.wrapping_add(field), 0);
        } else {
            put32(c, OBJ.wrapping_add(field), OLDW);
            put32(c, OLDW.wrapping_add(8), VT);
            let delta = match seed % 6 {
                0 => 0u16,
                1 => 4u16,
                2 => (-4i16) as u16,
                3 => 0x7ffcu16,
                4 => 0x8000u16,
                _ => (r.next_u32() as u16) & !3,
            };
            put16(c, VT.wrapping_add(8), delta);
            put32(
                c,
                VT.wrapping_add(0xc),
                if seed % 3 == 0 { FAKE } else { FAKE + 0x10 },
            );
        }
        c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
        c.g[A1][0] = full64(&mut r);
    }

    pair_void!(
        old_ui_pair_set_first,
        new_ui_pair_set_first,
        ssx3_ee::s13::f_003a5530__generated,
        a_ui_pair_set_first
    );

    #[test]
    fn ui_pair_set_first_boundary() {
        fakes::boundary(
            old_ui_pair_set_first,
            new_ui_pair_set_first,
            32,
            &|c, seed| {
                pair_set_fixture(c, seed, 0x003a_5530, PAIR_FIRST);
            },
        );
    }

    pair_void!(
        old_ui_pair_set_second,
        new_ui_pair_set_second,
        ssx3_ee::s13::f_003a5588__generated,
        a_ui_pair_set_second
    );

    #[test]
    fn ui_pair_set_second_boundary() {
        fakes::boundary(
            old_ui_pair_set_second,
            new_ui_pair_set_second,
            32,
            &|c, seed| {
                pair_set_fixture(c, seed, 0x003a_5588, PAIR_SECOND);
            },
        );
    }

    // --- UIListBox_ctor_2 (0x003a55d8). --------------------------------------------------------
    // Branches: straight-line plus the fixed 32-iteration scroll-record loop (event back edge
    // never due at 60 Hz with no cycle charge); returns the whole object.
    pair_u64!(
        old_ui_list_box_ctor_2,
        new_ui_list_box_ctor_2,
        ssx3_ee::s13::f_003a55d8__generated,
        a_ui_list_box_ctor_2
    );

    #[test]
    fn ui_list_box_ctor_2_boundary() {
        fakes::boundary(
            old_ui_list_box_ctor_2,
            new_ui_list_box_ctor_2,
            32,
            &|c, seed| {
                let _r = ctor_prepare(c, seed, 0x003a_55d8);
            },
        );
    }

    // --- UIState_ctor_3 (0x003a57b8). ----------------------------------------------------------
    // Branches: straight-line; self links, vtable, flags ctor at +0x1c, list at +0x24.
    pair_u64!(
        old_ui_state_ctor_3,
        new_ui_state_ctor_3,
        ssx3_ee::s13::f_003a57b8__generated,
        a_ui_state_ctor_3
    );

    #[test]
    fn ui_state_ctor_3_boundary() {
        fakes::boundary(old_ui_state_ctor_3, new_ui_state_ctor_3, 32, &|c, seed| {
            let _r = ctor_prepare(c, seed, 0x003a_57b8);
        });
    }

    // --- UIScreen_ctor (0x003a5b98). -----------------------------------------------------------
    // Branches: straight-line; screen flags through the table, two lists, root object, +0x48
    // list vtable, returns whole self.
    pair_u64!(
        old_ui_screen_ctor,
        new_ui_screen_ctor,
        ssx3_ee::s13::f_003a5b98__generated,
        a_ui_screen_ctor
    );

    #[test]
    fn ui_screen_ctor_boundary() {
        fakes::boundary(old_ui_screen_ctor, new_ui_screen_ctor, 32, &|c, seed| {
            let _r = ctor_prepare(c, seed, 0x003a_5b98);
        });
    }

    // --- UIScreen_ctor_2 (0x003a5c08). ---------------------------------------------------------
    // Branches: straight-line; state saved at +0xd0, zero fields +0xc/+0x10/+0x34/+0x38/+0x3c.
    pair_u64!(
        old_ui_screen_ctor_2,
        new_ui_screen_ctor_2,
        ssx3_ee::s13::f_003a5c08__generated,
        a_ui_screen_ctor_2
    );

    #[test]
    fn ui_screen_ctor_2_boundary() {
        fakes::boundary(
            old_ui_screen_ctor_2,
            new_ui_screen_ctor_2,
            32,
            &|c, seed| {
                let mut r = ctor_prepare(c, seed, 0x003a_5c08);
                c.g[A1][0] = lane(&mut r, seed);
            },
        );
    }

    // --- UIScreen_AddRootChild (0x003a5cf0). ---------------------------------------------------
    // Branches: straight-line; forwards self+0xb4 and whole a1 obj, returns list result.
    pair_u64!(
        old_ui_screen_add_root_child,
        new_ui_screen_add_root_child,
        ssx3_ee::s13::f_003a5cf0__generated,
        a_ui_screen_add_root_child
    );

    #[test]
    fn ui_screen_add_root_child_boundary() {
        fakes::boundary(
            old_ui_screen_add_root_child,
            new_ui_screen_add_root_child,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_5cf0);
                fill(c, &mut r, OBJ, 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = lane(&mut r, seed);
            },
        );
    }

    // --- UIText_ctor_2 (0x003a5d60). -----------------------------------------------------------
    // Branches: straight-line; UIObject_ctor(this,0,0), vtable, UITextFlags_ctor(this+0x74).
    pair_u64!(
        old_ui_text_ctor_2,
        new_ui_text_ctor_2,
        ssx3_ee::s13::f_003a5d60__generated,
        a_ui_text_ctor_2
    );

    #[test]
    fn ui_text_ctor_2_boundary() {
        fakes::boundary(old_ui_text_ctor_2, new_ui_text_ctor_2, 32, &|c, seed| {
            let _r = ctor_prepare(c, seed, 0x003a_5d60);
        });
    }

    // --- cUIScroll_ctor_2 (0x003a5f60). --------------------------------------------------------
    // Branches: straight-line; UIObject_ctor(this,0,0), vtable at +8.
    pair_u64!(
        old_cui_scroll_ctor_2,
        new_cui_scroll_ctor_2,
        ssx3_ee::s13::f_003a5f60__generated,
        a_cui_scroll_ctor_2
    );

    #[test]
    fn cui_scroll_ctor_2_boundary() {
        fakes::boundary(
            old_cui_scroll_ctor_2,
            new_cui_scroll_ctor_2,
            32,
            &|c, seed| {
                let _r = ctor_prepare(c, seed, 0x003a_5f60);
            },
        );
    }

    // --- cUIScroll_ctor (0x003a5fa0). ----------------------------------------------------------
    // Branches: straight-line; whole a1/a2 forwarded to UIObject_ctor; cleared field words/bytes.
    pair_u64!(
        old_cui_scroll_ctor,
        new_cui_scroll_ctor,
        ssx3_ee::s13::f_003a5fa0__generated,
        a_cui_scroll_ctor
    );

    #[test]
    fn cui_scroll_ctor_boundary() {
        fakes::boundary(old_cui_scroll_ctor, new_cui_scroll_ctor, 32, &|c, seed| {
            let mut r = ctor_prepare(c, seed, 0x003a_5fa0);
            c.g[A1][0] = lane(&mut r, seed);
            c.g[A2][0] = lane(&mut r, seed + 1);
        });
    }

    // --- cUIScroll_SetUp/DownThreadName (0x003a6038, 0x003a6088). -----------------------------
    // Branches: whole 64-bit strlen result < 25 (strcpy copy) vs >= 25 with a low word below 25
    // and high bits set (first byte cleared), for both field offsets.
    fn scroll_name_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, OBJ, 0x60);
        for i in 0..24u32 {
            c.bus
                .write8(NAME.wrapping_add(i), b'a' + ((seed + i) % 26) as u8);
        }
        c.bus.write8(NAME.wrapping_add(24), 0);
        let low = (seed % 25) as u64;
        let len = if seed % 2 == 0 {
            low
        } else {
            0x0000_0001_0000_0000u64 | low
        };
        put64(c, CFG_STRLEN, len);
        c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
        c.g[A1][0] = high_bits(&mut r, seed + 1) | NAME as u64;
    }

    pair_void!(
        old_ui_scroll_set_up_thread_name,
        new_ui_scroll_set_up_thread_name,
        ssx3_ee::s13::f_003a6038__generated,
        a_ui_scroll_set_up_thread_name
    );

    #[test]
    fn ui_scroll_set_up_thread_name_boundary() {
        fakes::boundary(
            old_ui_scroll_set_up_thread_name,
            new_ui_scroll_set_up_thread_name,
            32,
            &|c, seed| {
                scroll_name_fixture(c, seed, 0x003a_6038);
            },
        );
    }

    pair_void!(
        old_ui_scroll_set_down_thread_name,
        new_ui_scroll_set_down_thread_name,
        ssx3_ee::s13::f_003a6088__generated,
        a_ui_scroll_set_down_thread_name
    );

    #[test]
    fn ui_scroll_set_down_thread_name_boundary() {
        fakes::boundary(
            old_ui_scroll_set_down_thread_name,
            new_ui_scroll_set_down_thread_name,
            32,
            &|c, seed| {
                scroll_name_fixture(c, seed, 0x003a_6088);
            },
        );
    }

    // --- cUIProgress_ctor_2 / cUIProgress_ctor (0x003a60e0, 0x003a6120). -----------------------
    // Branches: straight-line; ctor_2 zero flags, ctor forwards whole a1/a2 and clears fields.
    pair_u64!(
        old_ui_progress_ctor_2,
        new_ui_progress_ctor_2,
        ssx3_ee::s13::f_003a60e0__generated,
        a_ui_progress_ctor_2
    );

    #[test]
    fn ui_progress_ctor_2_boundary() {
        fakes::boundary(
            old_ui_progress_ctor_2,
            new_ui_progress_ctor_2,
            32,
            &|c, seed| {
                let _r = ctor_prepare(c, seed, 0x003a_60e0);
            },
        );
    }

    pair_u64!(
        old_ui_progress_ctor,
        new_ui_progress_ctor,
        ssx3_ee::s13::f_003a6120__generated,
        a_ui_progress_ctor
    );

    #[test]
    fn ui_progress_ctor_boundary() {
        fakes::boundary(
            old_ui_progress_ctor,
            new_ui_progress_ctor,
            32,
            &|c, seed| {
                let mut r = ctor_prepare(c, seed, 0x003a_6120);
                c.g[A1][0] = lane(&mut r, seed);
                c.g[A2][0] = lane(&mut r, seed + 1);
            },
        );
    }

    // --- cUISlider_ctor_2 / cUISlider_ctor (0x003a6190, 0x003a61d0). ---------------------------
    // Branches: straight-line; ctor_2 zero flags, ctor forwards whole a1/a2 and clears fields.
    pair_u64!(
        old_ui_slider_ctor_2,
        new_ui_slider_ctor_2,
        ssx3_ee::s13::f_003a6190__generated,
        a_ui_slider_ctor_2
    );

    #[test]
    fn ui_slider_ctor_2_boundary() {
        fakes::boundary(
            old_ui_slider_ctor_2,
            new_ui_slider_ctor_2,
            32,
            &|c, seed| {
                let _r = ctor_prepare(c, seed, 0x003a_6190);
            },
        );
    }

    pair_u64!(
        old_ui_slider_ctor,
        new_ui_slider_ctor,
        ssx3_ee::s13::f_003a61d0__generated,
        a_ui_slider_ctor
    );

    #[test]
    fn ui_slider_ctor_boundary() {
        fakes::boundary(old_ui_slider_ctor, new_ui_slider_ctor, 32, &|c, seed| {
            let mut r = ctor_prepare(c, seed, 0x003a_61d0);
            c.g[A1][0] = lane(&mut r, seed);
            c.g[A2][0] = lane(&mut r, seed + 1);
        });
    }

    // --- cUITextScroll_ctor_2 (0x003a6250). ----------------------------------------------------
    // Branches: straight-line; vtable, flags ctor at +0x74, list ctor at +0x8c.
    pair_u64!(
        old_ui_text_scroll_ctor_2,
        new_ui_text_scroll_ctor_2,
        ssx3_ee::s13::f_003a6250__generated,
        a_ui_text_scroll_ctor_2
    );

    #[test]
    fn ui_text_scroll_ctor_2_boundary() {
        fakes::boundary(
            old_ui_text_scroll_ctor_2,
            new_ui_text_scroll_ctor_2,
            32,
            &|c, seed| {
                let _r = ctor_prepare(c, seed, 0x003a_6250);
            },
        );
    }

    // --- cUITextScroll_ListFirst/Last/GetAt/PushFront/PushBack (0x003a63e0..0x003a6460). ------
    // Branches: straight-line forwarders of self+0x8c (and whole a1 where present).
    pair_u64!(
        old_ui_text_scroll_list_first,
        new_ui_text_scroll_list_first,
        ssx3_ee::s13::f_003a63e0__generated,
        a_ui_text_scroll_list_first
    );

    #[test]
    fn ui_text_scroll_list_first_boundary() {
        fakes::boundary(
            old_ui_text_scroll_list_first,
            new_ui_text_scroll_list_first,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_63e0);
                fill(c, &mut r, OBJ, 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
        );
    }

    pair_u64!(
        old_cui_text_scroll_list_last,
        new_cui_text_scroll_list_last,
        ssx3_ee::s13::f_003a6400__generated,
        a_cui_text_scroll_list_last
    );

    #[test]
    fn cui_text_scroll_list_last_boundary() {
        fakes::boundary(
            old_cui_text_scroll_list_last,
            new_cui_text_scroll_list_last,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_6400);
                fill(c, &mut r, OBJ, 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
        );
    }

    pair_u64!(
        old_cui_text_scroll_list_get_at,
        new_cui_text_scroll_list_get_at,
        ssx3_ee::s13::f_003a6420__generated,
        a_cui_text_scroll_list_get_at
    );

    #[test]
    fn cui_text_scroll_list_get_at_boundary() {
        fakes::boundary(
            old_cui_text_scroll_list_get_at,
            new_cui_text_scroll_list_get_at,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_6420);
                fill(c, &mut r, OBJ, 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = lane(&mut r, seed);
            },
        );
    }

    pair_u64!(
        old_cui_text_scroll_list_push_front,
        new_cui_text_scroll_list_push_front,
        ssx3_ee::s13::f_003a6440__generated,
        a_cui_text_scroll_list_push_front
    );

    #[test]
    fn cui_text_scroll_list_push_front_boundary() {
        fakes::boundary(
            old_cui_text_scroll_list_push_front,
            new_cui_text_scroll_list_push_front,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_6440);
                fill(c, &mut r, OBJ, 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = lane(&mut r, seed);
            },
        );
    }

    pair_u64!(
        old_cui_text_scroll_list_push_back,
        new_cui_text_scroll_list_push_back,
        ssx3_ee::s13::f_003a6460__generated,
        a_cui_text_scroll_list_push_back
    );

    #[test]
    fn cui_text_scroll_list_push_back_boundary() {
        fakes::boundary(
            old_cui_text_scroll_list_push_back,
            new_cui_text_scroll_list_push_back,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_6460);
                fill(c, &mut r, OBJ, 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = lane(&mut r, seed);
            },
        );
    }

    // --- UIVector_ctor_2 (0x003a64f8). ---------------------------------------------------------
    // Branches: straight-line; vtable, UIVectorFlags_ctor(this+0x74).
    pair_u64!(
        old_ui_vector_ctor_2,
        new_ui_vector_ctor_2,
        ssx3_ee::s13::f_003a64f8__generated,
        a_ui_vector_ctor_2
    );

    #[test]
    fn ui_vector_ctor_2_boundary() {
        fakes::boundary(
            old_ui_vector_ctor_2,
            new_ui_vector_ctor_2,
            32,
            &|c, seed| {
                let _r = ctor_prepare(c, seed, 0x003a_64f8);
            },
        );
    }

    // --- Leaf attribute/type methods. ----------------------------------------------------------

    fn byte_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, OBJ, 0x20);
        let b = match seed % 6 {
            0 => 0,
            1 => 0xff,
            2 => 0x80,
            3 => 0x7f,
            _ => r.next_u32() as u8,
        };
        c.bus.write8(OBJ, b);
        c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
        r
    }

    fn word_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, OBJ, 0x20);
        let w = match seed % 6 {
            0 => 0,
            1 => 0xffff_ffff,
            2 => 0x8000_0000,
            3 => 0x0001_ffff,
            4 => 0x7fff_fffe,
            _ => r.next_u32(),
        };
        c.bus.write32(OBJ, w);
        c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
        r
    }

    // UIObjectFlags_ctor (0x003a6548): straight-line leaf; all bit-clear/set paths.
    pair_u64!(
        old_ui_object_flags_ctor,
        new_ui_object_flags_ctor,
        ssx3_ee::s13::f_003a6548__generated,
        a_ui_object_flags_ctor
    );

    #[test]
    fn ui_object_flags_ctor_boundary() {
        fakes::boundary_mapped(
            old_ui_object_flags_ctor,
            new_ui_object_flags_ctor,
            24,
            &|c, seed| {
                let _r = word_fixture(c, seed, 0x003a_6548);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // UIListBoxFlags_ctor (0x003a65a0): straight-line leaf; byte mask/or paths.
    pair_u64!(
        old_ui_list_box_flags_ctor,
        new_ui_list_box_flags_ctor,
        ssx3_ee::s13::f_003a65a0__generated,
        a_ui_list_box_flags_ctor
    );

    #[test]
    fn ui_list_box_flags_ctor_boundary() {
        fakes::boundary_mapped(
            old_ui_list_box_flags_ctor,
            new_ui_list_box_flags_ctor,
            24,
            &|c, seed| {
                let _r = byte_fixture(c, seed, 0x003a_65a0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // UIListBoxScroll_ctor (0x003a65b8): straight-line leaf; zeroes five fields.
    pair_u64!(
        old_ui_list_box_scroll_ctor,
        new_ui_list_box_scroll_ctor,
        ssx3_ee::s13::f_003a65b8__generated,
        a_ui_list_box_scroll_ctor
    );

    #[test]
    fn ui_list_box_scroll_ctor_boundary() {
        fakes::boundary_mapped(
            old_ui_list_box_scroll_ctor,
            new_ui_list_box_scroll_ctor,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_65b8);
                fill(c, &mut r, OBJ, 0x20);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // UIStateFlags_ctor (0x003a65d8): straight-line leaf; writes halfword 0x218.
    pair_u64!(
        old_ui_state_flags_ctor,
        new_ui_state_flags_ctor,
        ssx3_ee::s13::f_003a65d8__generated,
        a_ui_state_flags_ctor
    );

    #[test]
    fn ui_state_flags_ctor_boundary() {
        fakes::boundary_mapped(
            old_ui_state_flags_ctor,
            new_ui_state_flags_ctor,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_65d8);
                fill(c, &mut r, OBJ, 0x20);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // UITextFlags_ctor (0x003a65e8): straight-line leaf; byte mask/or paths.
    pair_u64!(
        old_ui_text_flags_ctor,
        new_ui_text_flags_ctor,
        ssx3_ee::s13::f_003a65e8__generated,
        a_ui_text_flags_ctor
    );

    #[test]
    fn ui_text_flags_ctor_boundary() {
        fakes::boundary_mapped(
            old_ui_text_flags_ctor,
            new_ui_text_flags_ctor,
            24,
            &|c, seed| {
                let _r = byte_fixture(c, seed, 0x003a_65e8);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // cUITextScrollFlags_ctor (0x003a6600): straight-line leaf; byte mask paths.
    pair_u64!(
        old_c_ui_text_scroll_flags_ctor,
        new_c_ui_text_scroll_flags_ctor,
        ssx3_ee::s13::f_003a6600__generated,
        a_c_ui_text_scroll_flags_ctor
    );

    #[test]
    fn c_ui_text_scroll_flags_ctor_boundary() {
        fakes::boundary_mapped(
            old_c_ui_text_scroll_flags_ctor,
            new_c_ui_text_scroll_flags_ctor,
            24,
            &|c, seed| {
                let _r = byte_fixture(c, seed, 0x003a_6600);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // UIVectorFlags_ctor (0x003a6618): straight-line leaf; word mask to bits 2..16.
    pair_u64!(
        old_ui_vector_flags_ctor,
        new_ui_vector_flags_ctor,
        ssx3_ee::s13::f_003a6618__generated,
        a_ui_vector_flags_ctor
    );

    #[test]
    fn ui_vector_flags_ctor_boundary() {
        fakes::boundary_mapped(
            old_ui_vector_flags_ctor,
            new_ui_vector_flags_ctor,
            24,
            &|c, seed| {
                let _r = word_fixture(c, seed, 0x003a_6618);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // UIEngine_GlobalCtors / GlobalDtors (0x003a6648, 0x003a6668): straight-line one call each.
    pair_void!(
        old_ui_engine_global_ctors,
        new_ui_engine_global_ctors,
        ssx3_ee::s13::f_003a6648__generated,
        a_ui_engine_global_ctors
    );

    #[test]
    fn ui_engine_global_ctors_boundary() {
        fakes::boundary(
            old_ui_engine_global_ctors,
            new_ui_engine_global_ctors,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_6648);
                c.g[A2][0] = lane(&mut r, seed);
                c.g[A3][0] = lane(&mut r, seed + 1);
            },
        );
    }

    pair_void!(
        old_ui_engine_global_dtors,
        new_ui_engine_global_dtors,
        ssx3_ee::s13::f_003a6668__generated,
        a_ui_engine_global_dtors
    );

    #[test]
    fn ui_engine_global_dtors_boundary() {
        fakes::boundary(
            old_ui_engine_global_dtors,
            new_ui_engine_global_dtors,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_6668);
                c.g[A2][0] = lane(&mut r, seed);
                c.g[A3][0] = lane(&mut r, seed + 1);
            },
        );
    }

    // Leaf type/state methods (0x003a4bd8 .. 0x003a6540): straight-line leaves. Every void leaf
    // returns to the caller; value leaves write their constant/sign-extended result and return.
    macro_rules! leaf_case {
        ($test:ident, $old:ident, $new:ident, $oldf:expr, $adm:ident, $entry:expr, $pair:ident) => {
            $pair!($old, $new, $oldf, $adm);
            #[test]
            fn $test() {
                const ENTRY: u32 = $entry;
                fakes::boundary_mapped(
                    $old,
                    $new,
                    24,
                    &|c, seed| leaf_u64(c, seed, ENTRY),
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    leaf_case!(
        ui_object_handle_input_003a4bd8_boundary,
        old_ui_object_handle_input_003a4bd8,
        new_ui_object_handle_input_003a4bd8,
        ssx3_ee::s13::f_003a4bd8__generated,
        a_ui_object_handle_input_003a4bd8,
        0x003a_4bd8,
        pair_u64
    );
    leaf_case!(
        ui_object_refresh_text_003a4be0_boundary,
        old_ui_object_refresh_text_003a4be0,
        new_ui_object_refresh_text_003a4be0,
        ssx3_ee::s13::f_003a4be0__generated,
        a_ui_object_refresh_text_003a4be0,
        0x003a_4be0,
        pair_void
    );
    leaf_case!(
        ui_object_render_003a4be8_boundary,
        old_ui_object_render_003a4be8,
        new_ui_object_render_003a4be8,
        ssx3_ee::s13::f_003a4be8__generated,
        a_ui_object_render_003a4be8,
        0x003a_4be8,
        pair_void
    );
    leaf_case!(
        ui_object_v18_003a4bf0_boundary,
        old_ui_object_v18_003a4bf0,
        new_ui_object_v18_003a4bf0,
        ssx3_ee::s13::f_003a4bf0__generated,
        a_ui_object_v18_003a4bf0,
        0x003a_4bf0,
        pair_void
    );
    leaf_case!(
        ui_icon_get_type_003a4ea8_boundary,
        old_ui_icon_get_type_003a4ea8,
        new_ui_icon_get_type_003a4ea8,
        ssx3_ee::s13::f_003a4ea8__generated,
        a_ui_icon_get_type_003a4ea8,
        0x003a_4ea8,
        pair_u64
    );
    leaf_case!(
        c_ui_group_get_type_003a50f8_boundary,
        old_c_ui_group_get_type_003a50f8,
        new_c_ui_group_get_type_003a50f8,
        ssx3_ee::s13::f_003a50f8__generated,
        a_c_ui_group_get_type_003a50f8,
        0x003a_50f8,
        pair_u64
    );
    leaf_case!(
        ui_menu_get_type_003a5330_boundary,
        old_ui_menu_get_type_003a5330,
        new_ui_menu_get_type_003a5330,
        ssx3_ee::s13::f_003a5330__generated,
        a_ui_menu_get_type_003a5330,
        0x003a_5330,
        pair_u64
    );
    leaf_case!(
        ui_pair_get_type_003a5500_boundary,
        old_ui_pair_get_type_003a5500,
        new_ui_pair_get_type_003a5500,
        ssx3_ee::s13::f_003a5500__generated,
        a_ui_pair_get_type_003a5500,
        0x003a_5500,
        pair_u64
    );
    leaf_case!(
        ui_list_box_get_type_003a56a0_boundary,
        old_ui_list_box_get_type_003a56a0,
        new_ui_list_box_get_type_003a56a0,
        ssx3_ee::s13::f_003a56a0__generated,
        a_ui_list_box_get_type_003a56a0,
        0x003a_56a0,
        pair_u64
    );

    // UIListBox_v23 (0x003a56d8): whole 64-bit enable zero/nonzero and bit 2 set/clear; returns
    // the sign-extended stored word.
    pair_u64!(
        old_ui_list_box_v23_003a56d8,
        new_ui_list_box_v23_003a56d8,
        ssx3_ee::s13::f_003a56d8__generated,
        a_ui_list_box_v23_003a56d8
    );

    #[test]
    fn ui_list_box_v23_003a56d8_boundary() {
        fakes::boundary_mapped(
            old_ui_list_box_v23_003a56d8,
            new_ui_list_box_v23_003a56d8,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_56d8);
                fill(c, &mut r, OBJ, 0x20);
                let w = match seed % 6 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    3 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, OBJ.wrapping_add(LIST_BOX_V23_FLAGS), w);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = match seed % 3 {
                    0 => 0,
                    1 => 0x1_0000_0000,
                    _ => full64(&mut r) | 1,
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    leaf_case!(
        ui_state_init_003a5aa8_boundary,
        old_ui_state_init_003a5aa8,
        new_ui_state_init_003a5aa8,
        ssx3_ee::s13::f_003a5aa8__generated,
        a_ui_state_init_003a5aa8,
        0x003a_5aa8,
        pair_void
    );
    leaf_case!(
        ui_state_transition_in_003a5ab0_boundary,
        old_ui_state_transition_in_003a5ab0,
        new_ui_state_transition_in_003a5ab0,
        ssx3_ee::s13::f_003a5ab0__generated,
        a_ui_state_transition_in_003a5ab0,
        0x003a_5ab0,
        pair_u64
    );
    leaf_case!(
        ui_state_handle_input_003a5ab8_boundary,
        old_ui_state_handle_input_003a5ab8,
        new_ui_state_handle_input_003a5ab8,
        ssx3_ee::s13::f_003a5ab8__generated,
        a_ui_state_handle_input_003a5ab8,
        0x003a_5ab8,
        pair_u64
    );
    leaf_case!(
        ui_state_transition_out_003a5ac0_boundary,
        old_ui_state_transition_out_003a5ac0,
        new_ui_state_transition_out_003a5ac0,
        ssx3_ee::s13::f_003a5ac0__generated,
        a_ui_state_transition_out_003a5ac0,
        0x003a_5ac0,
        pair_u64
    );
    leaf_case!(
        ui_state_on_deactivate_003a5ac8_boundary,
        old_ui_state_on_deactivate_003a5ac8,
        new_ui_state_on_deactivate_003a5ac8,
        ssx3_ee::s13::f_003a5ac8__generated,
        a_ui_state_on_deactivate_003a5ac8,
        0x003a_5ac8,
        pair_void
    );
    leaf_case!(
        ui_state_on_render_003a5ad0_boundary,
        old_ui_state_on_render_003a5ad0,
        new_ui_state_on_render_003a5ad0,
        ssx3_ee::s13::f_003a5ad0__generated,
        a_ui_state_on_render_003a5ad0,
        0x003a_5ad0,
        pair_void
    );
    leaf_case!(
        ui_state_on_anim_event_003a5ad8_boundary,
        old_ui_state_on_anim_event_003a5ad8,
        new_ui_state_on_anim_event_003a5ad8,
        ssx3_ee::s13::f_003a5ad8__generated,
        a_ui_state_on_anim_event_003a5ad8,
        0x003a_5ad8,
        pair_u64
    );
    leaf_case!(
        ui_state_on_child_event_003a5b08_boundary,
        old_ui_state_on_child_event_003a5b08,
        new_ui_state_on_child_event_003a5b08,
        ssx3_ee::s13::f_003a5b08__generated,
        a_ui_state_on_child_event_003a5b08,
        0x003a_5b08,
        pair_void
    );
    leaf_case!(
        ui_state_on_widget_created_003a5b10_boundary,
        old_ui_state_on_widget_created_003a5b10,
        new_ui_state_on_widget_created_003a5b10,
        ssx3_ee::s13::f_003a5b10__generated,
        a_ui_state_on_widget_created_003a5b10,
        0x003a_5b10,
        pair_void
    );
    leaf_case!(
        ui_state_on_widget_action_003a5b18_boundary,
        old_ui_state_on_widget_action_003a5b18,
        new_ui_state_on_widget_action_003a5b18,
        ssx3_ee::s13::f_003a5b18__generated,
        a_ui_state_on_widget_action_003a5b18,
        0x003a_5b18,
        pair_void
    );
    leaf_case!(
        ui_state_on_widget_notify_003a5b20_boundary,
        old_ui_state_on_widget_notify_003a5b20,
        new_ui_state_on_widget_notify_003a5b20,
        ssx3_ee::s13::f_003a5b20__generated,
        a_ui_state_on_widget_notify_003a5b20,
        0x003a_5b20,
        pair_u64
    );
    leaf_case!(
        ui_state_v21_003a5b28_boundary,
        old_ui_state_v21_003a5b28,
        new_ui_state_v21_003a5b28,
        ssx3_ee::s13::f_003a5b28__generated,
        a_ui_state_v21_003a5b28,
        0x003a_5b28,
        pair_u64
    );
    leaf_case!(
        ui_state_v22_003a5b30_boundary,
        old_ui_state_v22_003a5b30,
        new_ui_state_v22_003a5b30,
        ssx3_ee::s13::f_003a5b30__generated,
        a_ui_state_v22_003a5b30,
        0x003a_5b30,
        pair_u64
    );
    leaf_case!(
        ui_state_v23_003a5b38_boundary,
        old_ui_state_v23_003a5b38,
        new_ui_state_v23_003a5b38,
        ssx3_ee::s13::f_003a5b38__generated,
        a_ui_state_v23_003a5b38,
        0x003a_5b38,
        pair_u64
    );
    leaf_case!(
        ui_text_get_type_003a5df0_boundary,
        old_ui_text_get_type_003a5df0,
        new_ui_text_get_type_003a5df0,
        ssx3_ee::s13::f_003a5df0__generated,
        a_ui_text_get_type_003a5df0,
        0x003a_5df0,
        pair_u64
    );
    leaf_case!(
        c_ui_scroll_get_type_003a6000_boundary,
        old_c_ui_scroll_get_type_003a6000,
        new_c_ui_scroll_get_type_003a6000,
        ssx3_ee::s13::f_003a6000__generated,
        a_c_ui_scroll_get_type_003a6000,
        0x003a_6000,
        pair_u64
    );
    leaf_case!(
        c_ui_progress_get_type_003a6168_boundary,
        old_c_ui_progress_get_type_003a6168,
        new_c_ui_progress_get_type_003a6168,
        ssx3_ee::s13::f_003a6168__generated,
        a_c_ui_progress_get_type_003a6168,
        0x003a_6168,
        pair_u64
    );
    leaf_case!(
        c_ui_slider_get_type_003a6220_boundary,
        old_c_ui_slider_get_type_003a6220,
        new_c_ui_slider_get_type_003a6220,
        ssx3_ee::s13::f_003a6220__generated,
        a_c_ui_slider_get_type_003a6220,
        0x003a_6220,
        pair_u64
    );
    leaf_case!(
        c_ui_text_scroll_get_type_003a6330_boundary,
        old_c_ui_text_scroll_get_type_003a6330,
        new_c_ui_text_scroll_get_type_003a6330,
        ssx3_ee::s13::f_003a6330__generated,
        a_c_ui_text_scroll_get_type_003a6330,
        0x003a_6330,
        pair_u64
    );
    leaf_case!(
        ui_vector_get_type_003a6540_boundary,
        old_ui_vector_get_type_003a6540,
        new_ui_vector_get_type_003a6540,
        ssx3_ee::s13::f_003a6540__generated,
        a_ui_vector_get_type_003a6540,
        0x003a_6540,
        pair_u64
    );
}
