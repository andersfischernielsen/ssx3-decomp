//! `uistatestack` (user interface), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uistatestack-1`): the UI state-stack popup helpers, the UI list first-node
//! wrapper and the UI object destructor/alignment/animation helpers from
//! `src/ui/uistatestack.cpp`.
//!
//! UI state nodes, list links, object vtables and animation records stay in guest RAM at their
//! original layouts, reached through named offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes, so the call
//! logs match the generated twins'. `UIObject_ApplyAlignment` runs its scalar `mul.s`/`sub.s`
//! through [`FpuF32`] in the old operation order (and keeps the size reads after the vertical
//! write for aliased `dst`/`size` pointers). `UIObject_SetAnimProgress` converts the frame count
//! and scales it with [`FpuF32`] (`cvt.s.w`, `mul.s`, `cvt.w.s`, `mfc1`).
//!
//! `UIStateMgr_DestroyAll` keeps the old resumable `0x40`-byte guest frame (`ra` at `+0`,
//! `s1` at `+0x20`, `s0` at `+0x30`, `s2` at `+0x10`) and the two event back-edge resume points
//! (`0x0039f8f8`, `0x0039f968`) because the generated dispatcher re-enters there after a VBlank
//! unwind; the loop state reaches those points in `s0`/`s2`/`v0` as the original did.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the resumable destroy frame), stale argument lanes for callees that ignore them, volatile
//! FPU leftovers, and event back-edge delivery timing in the structured popup loops (native code
//! charges no cycles, so the 60 Hz boundary fixtures never make an event due). Kernel services:
//! none. No function is held out of `TYPED`.

use crate::abi::{arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event, deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GET_ACTIVE_STATE: u32 = 0x0039_fa88;
const UI_LIST_FIRST: u32 = 0x0039_7840;
const UI_LIST_PUSH_FRONT: u32 = 0x0039_78f0;
const UI_LIST_NODE_IS_SENTINEL: u32 = 0x0039_7718;
const UI_LIST_NODE_DTOR_BODY: u32 = 0x003a_4868;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const UIANIM_GET_FRAME_COUNT: u32 = 0x0039_7458;
const UIANIM_IS_DONE: u32 = 0x0039_7440;

// --- Object / state-node field offsets. --------------------------------------------------------

/// A UI state/list node's next link, object vtable and state word.
const NODE_NEXT: u32 = 0x04;
const NODE_VTABLE: u32 = 0x08;
const NODE_FLAGS: u32 = 0x1c;

/// State-word bits: visible (bit 0), layer/mode bits (bits 1..2 and 8..13), popup (bit 5),
/// explicit (bit 6), b7 (bit 7), popup-cover bits (bits 8 and 9) and pending-delete (bit 14).
const NODE_VISIBLE: u32 = 0x01;
const NODE_LAYER_MASK: u32 = 0x06;
const NODE_B5: u32 = 0x20;
const NODE_B6: u32 = 0x40;
const NODE_B7: u32 = 0x80;
const NODE_B8: u32 = 0x100;
const NODE_B9: u32 = 0x200;
const NODE_B14: u32 = 0x4000;
const NODE_B15: u32 = 0x8000;
const NODE_ID_SHIFT: u32 = 8;
const NODE_ID_MASK: u32 = 0x3f00;
const NODE_ID_MAX: u32 = 6;

/// `cUIThing` fields: child object, object vtable word, id, animation pointer, animation frame.
const THING_VTABLE: u32 = 0x08;
const THING_CHILD: u32 = 0x0c;
const CHILD_VTABLE: u32 = 0x10;
const THING_ALIGN: u32 = 0x14;
const THING_ID: u32 = 0x38;
const THING_ANIM: u32 = 0x0c;
const THING_ENGINE: u32 = 0x5c;
const ANIM_FRAME: u32 = 0x0a;

/// `cUIStateStack` fields: popup/parent state at `+0x20`, state word at `+0x1c`.
const STACK_POPUP: u32 = 0x20;
const STACK_FLAGS: u32 = 0x1c;

/// The two vtable words installed by the destructor: `D_00494BD8`, `D_00494CC0`.
const UI_THING_VTABLE: u32 = 0x0049_4bd8;
const UI_LIST_NODE_VTABLE: u32 = 0x0049_4cc0;

/// A gcc 2.9x vtable slot has its signed `this` delta at `slot` and its function at `slot + 4`.
const DESTROY_CHILD_SLOT: u32 = 0x28;
const DESTROY_CHILD_FN: u32 = 0x2c;
const DESTROY_SELF_SLOT: u32 = 0x08;
const DESTROY_SELF_FN: u32 = 0x0c;
const DELETE_FLAGS: u64 = 3;

/// `gp`-relative engine/state-data chain for `UIObject_GetStateData`.
const ENGINE_STATE: u32 = 0xd0;
const STATE_DATA: u32 = 0x10;

/// The `0.5f` literal used by `UIObject_ApplyAlignment`.
const HALF_BITS: u32 = 0x3f00_0000;

/// Structured-loop event back-edge heads.
const SWITCH_CLOSE_LOOP_HEAD: u32 = 0x0039_f510;
const CLOSE_UNPINNED_LOOP_HEAD: u32 = 0x0039_f648;
const CLOSE_ALL_LOOP_HEAD: u32 = 0x0039_f6d0;
const CLOSE_TOP_LOOP_HEAD: u32 = 0x0039_f750;

/// `UIStateMgr_DestroyAll`: function extent and resumable frame / event heads.
const DESTROY_ENTRY: u32 = 0x0039_f8c8;
const DESTROY_END: u32 = 0x0039_f9d4;
const DESTROY_FIRST_HEAD: u32 = 0x0039_f8f8;
const DESTROY_SECOND_HEAD: u32 = 0x0039_f968;
const DESTROY_FRAME: u32 = 0x40;
const DESTROY_SAVED_S0: u32 = 0x30;
const DESTROY_SAVED_S1: u32 = 0x20;
const DESTROY_SAVED_S2: u32 = 0x10;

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
    FpuF32(c.lw(a) as u32)
}

#[inline]
fn wr_f32(c: &mut Cpu, a: u32, v: FpuF32) {
    c.sw(a, v.0 as u64);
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

// --- UIStateMgr_SwitchStateImmediate (0x0039f320). ---------------------------------------------

/// `void UIStateMgr_SwitchStateImmediate(mgr, st, a2, a3)` (0x39f320): if the current state is
/// a popup of id 5, promote it to id 7 with bit 7 from `a3`; with no current state mark `st`
/// with bit 9, then push `st` on the front of `mgr` and set `st`'s popup bit to `a2 & 1` (or
/// to 1 when no current state existed). Returns the final sign-extended state word.
pub fn ui_state_mgr_switch_state_immediate(
    c: &mut Cpu,
    mgr: u64,
    st: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let st_ptr = st as u32;
    let cur = call_full(c, GET_ACTIVE_STATE, [mgr, 0, 0, 0, 0, 0, 0, 0])?;

    let bit = if cur == 0 {
        let word = rd32(c, st_ptr.wrapping_add(NODE_FLAGS));
        wr32(
            c,
            st_ptr.wrapping_add(NODE_FLAGS),
            (word & !NODE_ID_MASK) | NODE_B9,
        );
        1u32
    } else {
        let cur_ptr = cur as u32;
        let word = rd32(c, cur_ptr.wrapping_add(NODE_FLAGS));
        if (word & NODE_B5) != 0 && ((word >> NODE_ID_SHIFT) & 0x3f) == 5 {
            let promoted = (word & !NODE_ID_MASK) | (7 << NODE_ID_SHIFT);
            let promoted = (promoted & !NODE_B7) | (((a3 as u32) & 1) << 7);
            wr32(c, cur_ptr.wrapping_add(NODE_FLAGS), promoted);
        }
        (a2 as u32) & 1
    };
    let _ = call_full(c, UI_LIST_PUSH_FRONT, [mgr, st, 0, 0, 0, 0, 0, 0])?;
    let word = rd32(c, st_ptr.wrapping_add(NODE_FLAGS));
    let final_word = (word & !NODE_B5) | ((bit & 1) << 5);
    wr32(c, st_ptr.wrapping_add(NODE_FLAGS), final_word);
    Ok(sx(final_word))
}

// --- UIStateMgr_SwitchStateClosePopups (0x0039f4c0). -------------------------------------------

/// `void UIStateMgr_SwitchStateClosePopups(this, st)` (0x39f4c0): walk the states from
/// `UIList_First(this)` while they are visible, promote id < 6 ones to id 7 with bit 7 set and
/// mark them pending-delete (bit 14). The first non-visible state stops the walk; if the walk
/// skipped anything, or it has bit 5 set, promote it to id 6 with bit 7 set when it is neither
/// explicit (bit 6) nor id >= 6. Update `st`'s flags (bit 8 with bit 5 clear when a state was
/// promoted, otherwise `0x220` with id bits cleared) and push `st` onto `this`. Returns
/// `UIList_PushFront`'s whole `v0`.
pub fn ui_state_mgr_switch_state_close_popups(c: &mut Cpu, this: u64, st: u64) -> R<u64> {
    let st_ptr = st as u32;
    let mut node = call_full(c, UI_LIST_FIRST, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let mut covered = false;
    if node != 0 {
        let first_word = rd32(c, (node as u32).wrapping_add(NODE_FLAGS));
        if (first_word & NODE_VISIBLE) != 0 {
            loop {
                let word = rd32(c, (node as u32).wrapping_add(NODE_FLAGS));
                if ((word >> NODE_ID_SHIFT) & 0x3f) < NODE_ID_MAX {
                    wr32(
                        c,
                        (node as u32).wrapping_add(NODE_FLAGS),
                        (word & !(NODE_ID_MASK | NODE_B7)) | (7 << NODE_ID_SHIFT) | NODE_B7,
                    );
                }
                let word = rd32(c, (node as u32).wrapping_add(NODE_FLAGS));
                wr32(c, (node as u32).wrapping_add(NODE_FLAGS), word | NODE_B14);
                node = c.lw((node as u32).wrapping_add(NODE_NEXT));
                let next_word = rd32(c, (node as u32).wrapping_add(NODE_FLAGS));
                if (next_word & NODE_VISIBLE) == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, SWITCH_CLOSE_LOOP_HEAD);
                }
            }
            let word = rd32(c, (node as u32).wrapping_add(NODE_FLAGS));
            if (word & NODE_B6) == 0 && ((word >> NODE_ID_SHIFT) & 0x3f) < NODE_ID_MAX {
                covered = true;
                wr32(
                    c,
                    (node as u32).wrapping_add(NODE_FLAGS),
                    (word & !NODE_ID_MASK) | (6 << NODE_ID_SHIFT) | NODE_B7,
                );
            }
        } else if (first_word & NODE_B5) != 0 {
            let word = rd32(c, (node as u32).wrapping_add(NODE_FLAGS));
            if (word & NODE_B6) == 0 && ((word >> NODE_ID_SHIFT) & 0x3f) < NODE_ID_MAX {
                covered = true;
                wr32(
                    c,
                    (node as u32).wrapping_add(NODE_FLAGS),
                    (word & !NODE_ID_MASK) | (6 << NODE_ID_SHIFT) | NODE_B7,
                );
            }
        }
    }
    let st_word = rd32(c, st_ptr.wrapping_add(NODE_FLAGS));
    let new_st = if covered {
        ((st_word & !NODE_ID_MASK) | NODE_B8) & !NODE_B5
    } else {
        (st_word & !NODE_ID_MASK) | NODE_B9 | NODE_B5
    };
    wr32(c, st_ptr.wrapping_add(NODE_FLAGS), new_st);
    call_full(c, UI_LIST_PUSH_FRONT, [this, st, 0, 0, 0, 0, 0, 0])
}

// --- UIStateMgr_CloseUnpinnedPopups (0x0039f600). ----------------------------------------------

/// `UIState* UIStateMgr_CloseUnpinnedPopups(list)` (0x39f600): return 0 when the list is
/// empty; otherwise walk popup states (bit 0) until a non-popup, a pinned one (bit 15) or the
/// next hidden state, promoting every unpinned popup with id < 6 to id 7 with bit 7 set.
/// Returns the stopping node (the whole value `UIList_First`/the next read produced).
pub fn ui_state_mgr_close_unpinned_popups(c: &mut Cpu, list: u64) -> R<u64> {
    let mut node = call_full(c, UI_LIST_FIRST, [list, 0, 0, 0, 0, 0, 0, 0])?;
    if node == 0 {
        return Ok(0);
    }
    let mut word = rd32(c, (node as u32).wrapping_add(NODE_FLAGS));
    loop {
        if (word & NODE_VISIBLE) == 0 || (word & NODE_B15) != 0 {
            return Ok(node);
        }
        if ((word >> NODE_ID_SHIFT) & 0x3f) < NODE_ID_MAX {
            wr32(
                c,
                (node as u32).wrapping_add(NODE_FLAGS),
                (word & !(NODE_ID_MASK | NODE_B7)) | (7 << NODE_ID_SHIFT) | NODE_B7,
            );
        }
        node = c.lw((node as u32).wrapping_add(NODE_NEXT));
        word = rd32(c, (node as u32).wrapping_add(NODE_FLAGS));
        if (word & NODE_VISIBLE) == 0 || (word & NODE_B15) != 0 {
            return Ok(node);
        }
        if event_due(c) {
            deliver_event_here(c, CLOSE_UNPINNED_LOOP_HEAD);
        }
    }
}

// --- UIStateMgr_CloseAllPopups (0x0039f698). ---------------------------------------------------

/// `UIState* UIStateMgr_CloseAllPopups(list)` (0x39f698): return 0 for an empty list; for a
/// non-popup first state return it unchanged; otherwise promote every leading popup state with
/// id < 6 to id 7 with bit 7 set and return the first non-popup node.
pub fn uistatemgr_close_all_popups(c: &mut Cpu, list: u64) -> R<u64> {
    let mut node = call_full(c, UI_LIST_FIRST, [list, 0, 0, 0, 0, 0, 0, 0])?;
    if node == 0 {
        return Ok(0);
    }
    let mut word = rd32(c, (node as u32).wrapping_add(NODE_FLAGS));
    if (word & NODE_VISIBLE) == 0 {
        return Ok(node);
    }
    loop {
        if ((word >> NODE_ID_SHIFT) & 0x3f) < NODE_ID_MAX {
            wr32(
                c,
                (node as u32).wrapping_add(NODE_FLAGS),
                (word & !(NODE_ID_MASK | NODE_B7)) | (7 << NODE_ID_SHIFT) | NODE_B7,
            );
        }
        node = c.lw((node as u32).wrapping_add(NODE_NEXT));
        word = rd32(c, (node as u32).wrapping_add(NODE_FLAGS));
        if (word & NODE_VISIBLE) == 0 {
            return Ok(node);
        }
        if event_due(c) {
            deliver_event_here(c, CLOSE_ALL_LOOP_HEAD);
        }
    }
}

// --- UIStateMgr_CloseTopStateAndPopups (0x0039f718). -------------------------------------------

/// `UIState* UIStateMgr_CloseTopStateAndPopups(list)` (0x39f718): return 0 for an empty list;
/// promote leading popup states (bit 0) with id < 6 to id 7 with bit 7 set, then
/// promote the stopping state (popup or not) the same way when its id < 6 and return its next
/// link.
pub fn ui_state_mgr_close_top_state_and_popups(c: &mut Cpu, list: u64) -> R<u64> {
    let mut node = call_full(c, UI_LIST_FIRST, [list, 0, 0, 0, 0, 0, 0, 0])?;
    if node == 0 {
        return Ok(0);
    }
    let mut word = rd32(c, (node as u32).wrapping_add(NODE_FLAGS));
    if (word & NODE_VISIBLE) != 0 {
        loop {
            if ((word >> NODE_ID_SHIFT) & 0x3f) < NODE_ID_MAX {
                wr32(
                    c,
                    (node as u32).wrapping_add(NODE_FLAGS),
                    (word & !(NODE_ID_MASK | NODE_B7)) | (7 << NODE_ID_SHIFT) | NODE_B7,
                );
            }
            node = c.lw((node as u32).wrapping_add(NODE_NEXT));
            word = rd32(c, (node as u32).wrapping_add(NODE_FLAGS));
            if (word & NODE_VISIBLE) == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, CLOSE_TOP_LOOP_HEAD);
            }
        }
    }
    if ((word >> NODE_ID_SHIFT) & 0x3f) < NODE_ID_MAX {
        wr32(
            c,
            (node as u32).wrapping_add(NODE_FLAGS),
            (word & !NODE_ID_MASK) | (7 << NODE_ID_SHIFT) | NODE_B7,
        );
    }
    Ok(c.lw((node as u32).wrapping_add(NODE_NEXT)))
}

// --- UIList_First_Wrapper (0x0039fae8). --------------------------------------------------------

/// `void* UIList_First_Wrapper(cList* list)` (0x39fae8): the list's first node (0 when empty),
/// returning `UIList_First`'s whole `v0`.
pub fn ui_list_first_wrapper(c: &mut Cpu, list: u64) -> R<u64> {
    call_full(c, UI_LIST_FIRST, [list, 0, 0, 0, 0, 0, 0, 0])
}

// --- UIObject_dtor (0x0039fc48). ---------------------------------------------------------------

/// `void UIObject_dtor(UIThing* self, int flags)` (0x39fc48): install the base vtable, destroy
/// the child object through vtable slot 1 (`a1 = 3`) when present, install the list-node
/// vtable, run `UIListNode_dtorBody`, and free the object when `flags & 1`. Returns the delete
/// call's whole `v0` when freeing, otherwise 0.
pub fn uiobject_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    let this_ptr = this as u32;
    wr32(c, this_ptr.wrapping_add(THING_VTABLE), UI_THING_VTABLE);
    let child = c.lw(this_ptr.wrapping_add(THING_CHILD));
    if child != 0 {
        let child_ptr = child as u32;
        let vt = c.lw(child_ptr.wrapping_add(CHILD_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(DESTROY_SELF_SLOT)) as u32;
        let target = c.lw(vt.wrapping_add(DESTROY_SELF_FN)) as u32;
        let receiver = sx(child_ptr.wrapping_add(delta));
        call_full(c, target, [receiver, DELETE_FLAGS, 0, 0, 0, 0, 0, 0])?;
    }
    wr32(c, this_ptr.wrapping_add(THING_VTABLE), UI_LIST_NODE_VTABLE);
    call_full(c, UI_LIST_NODE_DTOR_BODY, [this, 0, 0, 0, 0, 0, 0, 0])?;
    if (flags & 1) != 0 {
        call_full(c, BUILTIN_DELETE, [this, 0, 0, 0, 0, 0, 0, 0])
    } else {
        Ok(0)
    }
}

// --- UIObject_ApplyAlignment (0x0039feb8). -----------------------------------------------------

/// `void UIObject_ApplyAlignment(obj, dst, size)` (0x39feb8): apply align bits 0..5 of
/// `obj+0x14 >> 13` to `dst` against `size`. Bit 0 skips vertical adjustment, bit 2 subtracts
/// the full height (otherwise half), bit 3 skips horizontal adjustment and bit 5 subtracts the
/// full width (otherwise half). Returns the old final `v0` (`align & 0x20`).
pub fn uiobject_apply_alignment(c: &mut Cpu, obj: u64, dst: u64, size: u64) -> u64 {
    let obj_ptr = obj as u32;
    let dst_ptr = dst as u32;
    let size_ptr = size as u32;
    let word = rd32(c, obj_ptr.wrapping_add(THING_ALIGN));
    let align = (word >> 13) & 0x3f;
    if (align & 1) == 0 {
        let dst_y = dst_ptr.wrapping_add(4);
        let size_y = size_ptr.wrapping_add(4);
        if (align & 4) == 0 {
            let sy = rd_f32(c, size_y);
            let product = sy * FpuF32(HALF_BITS);
            let dy = rd_f32(c, dst_y);
            wr_f32(c, dst_y, dy - product);
        } else {
            let sy = rd_f32(c, size_y);
            let dy = rd_f32(c, dst_y);
            wr_f32(c, dst_y, dy - sy);
        }
    }
    if (align & 8) == 0 {
        if (align & 0x20) == 0 {
            let sx_ = rd_f32(c, size_ptr);
            let product = sx_ * FpuF32(HALF_BITS);
            let dx = rd_f32(c, dst_ptr);
            wr_f32(c, dst_ptr, dx - product);
        } else {
            let sx_ = rd_f32(c, size_ptr);
            let dx = rd_f32(c, dst_ptr);
            wr_f32(c, dst_ptr, dx - sx_);
        }
    }
    (align & 0x20) as u64
}

/// The arithmetic of `UIObject_ApplyAlignment` as an owned value: the aligned `(x, y)` of `pos`
/// against `size` for the alignment word `word` (the object's `+0x14`, bits 13..18 of it). Same
/// operations as [`uiobject_apply_alignment`]; typed callers that own both vectors use this
/// instead of lending guest scratch to the register-level body.
pub fn uiobject_apply_alignment_value(
    word: u32,
    pos: (FpuF32, FpuF32),
    size: (FpuF32, FpuF32),
) -> (FpuF32, FpuF32) {
    let align = (word >> 13) & 0x3f;
    let (mut x, mut y) = pos;
    if (align & 1) == 0 {
        y = if (align & 4) == 0 {
            y - size.1 * FpuF32(HALF_BITS)
        } else {
            y - size.1
        };
    }
    if (align & 8) == 0 {
        x = if (align & 0x20) == 0 {
            x - size.0 * FpuF32(HALF_BITS)
        } else {
            x - size.0
        };
    }
    (x, y)
}

// --- UIObject_FindById (0x0039ff60). -----------------------------------------------------------

/// `UIObject* UIObject_FindById(UIObject* obj, u64 id)` (0x39ff60): `obj` when the sign-extended
/// id word at `+0x38` equals the whole 64-bit `id`, otherwise 0.
pub fn uiobject_find_by_id(c: &mut Cpu, this: u64, id: u64) -> u64 {
    let word = c.lw((this as u32).wrapping_add(THING_ID));
    if (word ^ id) == 0 { this } else { 0 }
}

// --- UIObject_GetStateData (0x0039ff50). -------------------------------------------------------

/// `void* UIObject_GetStateData(UIObject* obj)` (0x39ff50): the state word at
/// `*(*(obj + 0x5c) + 0xd0) + 0x10`.
pub fn ui_object_get_state_data(c: &mut Cpu, this: u64) -> u64 {
    let engine = c.lw((this as u32).wrapping_add(THING_ENGINE));
    let state = c.lw((engine as u32).wrapping_add(ENGINE_STATE));
    c.lw((state as u32).wrapping_add(STATE_DATA))
}

// --- UIStateMgr_DestroyAll (0x0039f8c8). -------------------------------------------------------

fn destroy_epilogue(c: &mut Cpu, frame: u32) {
    c.lq(S0, frame.wrapping_add(DESTROY_SAVED_S0));
    c.lq(S1, frame.wrapping_add(DESTROY_SAVED_S1));
    c.lq(S2, frame.wrapping_add(DESTROY_SAVED_S2));
    let ra = c.ld(frame);
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(DESTROY_FRAME));
    c.pc = ra as u32;
}

/// The virtual teardown of one non-explicit state node: slot 5 (`onDestroyScreen`, no
/// arguments) and then slot 1 (deleting destructor, `a1 = 3` when the node is non-null). Each
/// slot reads the vtable and its delta/target freshly, as the old body does.
fn destroy_visit(c: &mut Cpu, node: u64) -> R<()> {
    let node_ptr = node as u32;
    let vt = c.lw(node_ptr.wrapping_add(NODE_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(DESTROY_CHILD_SLOT)) as u32;
    let target = c.lw(vt.wrapping_add(DESTROY_CHILD_FN)) as u32;
    let receiver = sx(node_ptr.wrapping_add(delta));
    call_full(c, target, [receiver, 0, 0, 0, 0, 0, 0, 0])?;
    if node != 0 {
        let vt = c.lw(node_ptr.wrapping_add(NODE_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(DESTROY_SELF_SLOT)) as u32;
        let target = c.lw(vt.wrapping_add(DESTROY_SELF_FN)) as u32;
        let receiver = sx(node_ptr.wrapping_add(delta));
        call_full(c, target, [receiver, DELETE_FLAGS, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

fn destroy_second_loop(c: &mut Cpu, frame: u32, mut node: u64) -> R<u64> {
    loop {
        let sentinel = call_full(c, UI_LIST_NODE_IS_SENTINEL, [node, 0, 0, 0, 0, 0, 0, 0])?;
        if sentinel != 0 {
            destroy_epilogue(c, frame);
            return Ok(sentinel);
        }
        let word = c.lw((node as u32).wrapping_add(NODE_FLAGS));
        if event_due(c) {
            c.g[S0][0] = node;
            c.g[V0][0] = word;
            if deliver_event(c, DESTROY_SECOND_HEAD) {
                return Err(Unwound);
            }
        }
        let explicit = (word as u32 & NODE_B6) != 0;
        let next = c.lw((node as u32).wrapping_add(NODE_NEXT));
        if !explicit {
            destroy_visit(c, node)?;
        }
        node = next;
        c.g[S0][0] = node;
    }
}

fn destroy_second_phase(c: &mut Cpu, frame: u32, this: u64) -> R<u64> {
    let list_ptr = sx((this as u32).wrapping_add(0x1c));
    let first = call_full(c, UI_LIST_FIRST, [list_ptr, 0, 0, 0, 0, 0, 0, 0])?;
    if first == 0 {
        destroy_epilogue(c, frame);
        return Ok(0);
    }
    destroy_second_loop(c, frame, first)
}

fn destroy_first_loop(c: &mut Cpu, frame: u32, this: u64, mut node: u64) -> R<u64> {
    loop {
        let sentinel = call_full(c, UI_LIST_NODE_IS_SENTINEL, [node, 0, 0, 0, 0, 0, 0, 0])?;
        if sentinel != 0 {
            return destroy_second_phase(c, frame, this);
        }
        let word = c.lw((node as u32).wrapping_add(NODE_FLAGS));
        if event_due(c) {
            c.g[S0][0] = node;
            c.g[S2][0] = this;
            c.g[V0][0] = word;
            if deliver_event(c, DESTROY_FIRST_HEAD) {
                return Err(Unwound);
            }
        }
        let explicit = (word as u32 & NODE_B6) != 0;
        let next = c.lw((node as u32).wrapping_add(NODE_NEXT));
        if !explicit {
            destroy_visit(c, node)?;
        }
        node = next;
        c.g[S0][0] = node;
    }
}

fn destroy_resume_first(c: &mut Cpu) -> R<u64> {
    let frame = c.g[SP][0] as u32;
    let this = c.g[S2][0];
    let node = c.g[S0][0];
    let word = c.g[V0][0];
    let explicit = (word as u32 & NODE_B6) != 0;
    let next = c.lw((node as u32).wrapping_add(NODE_NEXT));
    if !explicit {
        destroy_visit(c, node)?;
    }
    destroy_first_loop(c, frame, this, next)
}

fn destroy_resume_second(c: &mut Cpu) -> R<u64> {
    let frame = c.g[SP][0] as u32;
    let node = c.g[S0][0];
    let word = c.g[V0][0];
    let explicit = (word as u32 & NODE_B6) != 0;
    let next = c.lw((node as u32).wrapping_add(NODE_NEXT));
    if !explicit {
        destroy_visit(c, node)?;
    }
    destroy_second_loop(c, frame, next)
}

/// `void UIStateMgr_DestroyAll(self)` (0x39f8c8): walk the main state list and the explicit-state
/// list at `self + 0x1c`; for every non-sentinel node whose explicit bit (bit 6) is clear, call
/// vtable slot 5 then slot 1 with `a1 = 3`, advancing through the next link saved before the
/// calls. Leaves the last `UIListNode_IsSentinel` answer in `v0` (0 when the second list is
/// empty). Keeps the old resumable frame and the two event back-edge heads.
pub fn ui_state_mgr_destroy_all(c: &mut Cpu, this: u64) -> R<u64> {
    let frame = (c.g[SP][0] as u32).wrapping_sub(DESTROY_FRAME);
    c.g[SP][0] = sx(frame);
    c.sq(S2, frame.wrapping_add(DESTROY_SAVED_S2));
    c.sq(S0, frame.wrapping_add(DESTROY_SAVED_S0));
    c.sq(S1, frame.wrapping_add(DESTROY_SAVED_S1));
    let ra = c.g[RA][0];
    c.sd(frame, ra);
    c.g[S2][0] = this;
    let first = call_full(c, UI_LIST_FIRST, [this, 0, 0, 0, 0, 0, 0, 0])?;
    if first == 0 {
        return destroy_second_phase(c, frame, this);
    }
    destroy_first_loop(c, frame, this, first)
}

// --- UIObject_SetAnimProgress (0x0039fd80). ----------------------------------------------------

/// `void UIObject_SetAnimProgress(UIObject* self, float f)` (0x39fd80): when `self+0xc` holds an
/// animation, read its frame count through `UIAnim_GetFrameCount`, convert it with PS2
/// `cvt.s.w`, multiply by `f` with `mul.s`, truncate with `cvt.w.s` and store the low half as
/// the animation frame at `*(self+0xc)+0xa` (re-reading the animation after the call). Returns
/// `Some(sign-extended mfc1 value)` when the animation exists and `None` when it does not (the
/// old body leaves `v0` untouched then).
pub fn ui_object_set_anim_progress(c: &mut Cpu, this: u64, f: FpuF32) -> R<Option<u64>> {
    let this_ptr = this as u32;
    let anim = c.lw(this_ptr.wrapping_add(THING_ANIM));
    if anim == 0 {
        return Ok(None);
    }
    let count = call_full(c, UIANIM_GET_FRAME_COUNT, [anim, 0, 0, 0, 0, 0, 0, 0])?;
    let count_f = FpuF32::from_i32(count as u32 as i32);
    let anim_after = c.lw(this_ptr.wrapping_add(THING_ANIM));
    let scaled = count_f * f;
    let value = scaled.to_i32() as u32;
    c.sh((anim_after as u32).wrapping_add(ANIM_FRAME), value as u64);
    Ok(Some(sx(value)))
}

// --- UIObject_IsAnimDone (0x0039fdd8). ---------------------------------------------------------

/// `int UIObject_IsAnimDone(UIObject* self)` (0x39fdd8): 0 without an animation, otherwise
/// `UIAnim_IsDone(self+0xc)`'s whole `v0`.
pub fn ui_object_is_anim_done(c: &mut Cpu, this: u64) -> R<u64> {
    let anim = c.lw((this as u32).wrapping_add(THING_ANIM));
    if anim == 0 {
        return Ok(0);
    }
    call_full(c, UIANIM_IS_DONE, [anim, 0, 0, 0, 0, 0, 0, 0])
}

// --- UIStateMgr_PushPopup (0x0039f290). --------------------------------------------------------

/// `void UIStateMgr_PushPopup(list, state)` (0x39f290): take the popup from `state+0x20`, or
/// when empty from `UIList_First(list)`. When a popup exists, clear its bit 5 and advance its
/// 2-bit layer (bits 1..2) modulo 4; then OR `state+0x1c` with `0x21` and push `state` onto
/// `list`. Returns `UIList_PushFront`'s whole `v0`.
pub fn ui_state_mgr_push_popup(c: &mut Cpu, list: u64, state: u64) -> R<u64> {
    let state_ptr = state as u32;
    let mut popup = c.lw(state_ptr.wrapping_add(STACK_POPUP));
    if popup == 0 {
        popup = call_full(c, UI_LIST_FIRST, [list, 0, 0, 0, 0, 0, 0, 0])?;
    }

    let state_word = if popup == 0 {
        rd32(c, state_ptr.wrapping_add(STACK_FLAGS))
    } else {
        let popup_ptr = popup as u32;
        let word = rd32(c, popup_ptr.wrapping_add(STACK_FLAGS));
        let layer = (word >> 1) & 3;
        let new_popup = (word & !(NODE_B5 | NODE_LAYER_MASK)) | (((layer + 1) & 3) << 1);
        wr32(c, popup_ptr.wrapping_add(STACK_FLAGS), new_popup);
        rd32(c, state_ptr.wrapping_add(STACK_FLAGS))
    };
    wr32(
        c,
        state_ptr.wrapping_add(STACK_FLAGS),
        state_word | NODE_B5 | 1,
    );
    call_full(c, UI_LIST_PUSH_FRONT, [list, state, 0, 0, 0, 0, 0, 0])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ui_state_mgr_switch_state_immediate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mgr = arg64(c, 0);
    let st = arg64(c, 1);
    let a2 = arg64(c, 2);
    let a3 = arg64(c, 3);
    let r = ui_state_mgr_switch_state_immediate(c, mgr, st, a2, a3);
    done_u64(c, ra, r);
}

fn a_ui_state_mgr_switch_state_close_popups(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_state_mgr_switch_state_close_popups(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_state_mgr_close_unpinned_popups(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_state_mgr_close_unpinned_popups(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_uistatemgr_close_all_popups(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uistatemgr_close_all_popups(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_state_mgr_close_top_state_and_popups(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_state_mgr_close_top_state_and_popups(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_list_first_wrapper(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_first_wrapper(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_uiobject_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uiobject_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_uiobject_apply_alignment(c: &mut Cpu) {
    let v = uiobject_apply_alignment(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    c.g[V0][0] = v;
    crate::abi::ret(c);
}

fn a_uiobject_find_by_id(c: &mut Cpu) {
    let v = uiobject_find_by_id(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    crate::abi::ret(c);
}

fn a_ui_object_get_state_data(c: &mut Cpu) {
    let v = ui_object_get_state_data(c, arg64(c, 0));
    c.g[V0][0] = v;
    crate::abi::ret(c);
}

fn a_ui_state_mgr_destroy_all(c: &mut Cpu) {
    match c.pc {
        DESTROY_ENTRY => {
            let this = arg64(c, 0);
            if let Ok(v) = ui_state_mgr_destroy_all(c, this) {
                c.g[V0][0] = v;
            }
        }
        DESTROY_FIRST_HEAD => {
            if let Ok(v) = destroy_resume_first(c) {
                c.g[V0][0] = v;
            }
        }
        DESTROY_SECOND_HEAD => {
            if let Ok(v) = destroy_resume_second(c) {
                c.g[V0][0] = v;
            }
        }
        pc => c.jump_out(pc, DESTROY_ENTRY, DESTROY_END),
    }
}

fn a_ui_object_set_anim_progress(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let f = farg(c, 0);
    match ui_object_set_anim_progress(c, this, f) {
        Ok(Some(v)) => {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
        Ok(None) => {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
        Err(_) => {}
    }
}

fn a_ui_object_is_anim_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_object_is_anim_done(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_state_mgr_push_popup(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_state_mgr_push_popup(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0039_f320,
        a_ui_state_mgr_switch_state_immediate,
        "UIStateMgr_SwitchStateImmediate",
    ),
    (
        0x0039_f4c0,
        a_ui_state_mgr_switch_state_close_popups,
        "UIStateMgr_SwitchStateClosePopups",
    ),
    (
        0x0039_f600,
        a_ui_state_mgr_close_unpinned_popups,
        "UIStateMgr_CloseUnpinnedPopups",
    ),
    (
        0x0039_f698,
        a_uistatemgr_close_all_popups,
        "UIStateMgr_CloseAllPopups",
    ),
    (
        0x0039_f718,
        a_ui_state_mgr_close_top_state_and_popups,
        "UIStateMgr_CloseTopStateAndPopups",
    ),
    (0x0039_fae8, a_ui_list_first_wrapper, "UIList_First_Wrapper"),
    (0x0039_fc48, a_uiobject_dtor, "UIObject_dtor"),
    (
        0x0039_feb8,
        a_uiobject_apply_alignment,
        "UIObject_ApplyAlignment",
    ),
    (0x0039_ff60, a_uiobject_find_by_id, "UIObject_FindById"),
    (
        0x0039_ff50,
        a_ui_object_get_state_data,
        "UIObject_GetStateData",
    ),
    (
        0x0039_f8c8,
        a_ui_state_mgr_destroy_all,
        "UIStateMgr_DestroyAll",
    ),
    (
        0x0039_fd80,
        a_ui_object_set_anim_progress,
        "UIObject_SetAnimProgress",
    ),
    (0x0039_fdd8, a_ui_object_is_anim_done, "UIObject_IsAnimDone"),
    (
        0x0039_f290,
        a_ui_state_mgr_push_popup,
        "UIStateMgr_PushPopup",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, AT, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;
    use std::sync::atomic::AtomicUsize;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uistatestack`).
    const GATE: u32 = DATA + 0x40b0;
    const MAGIC: u32 = 0x5e28_000e;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE + 0x40;
    const CFG: u32 = BASE;
    const CFG_RET: u32 = CFG;
    const CFG_MUT_ADDR: u32 = CFG + 8;
    const CFG_MUT_VAL: u32 = CFG + 0xc;
    const STACK_TOP: u32 = crate::difftest::SP;

    fn w32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn w16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn w64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn setup_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt, 0);
        for a in (STACK_TOP - 0x400..STACK_TOP).step_by(4) {
            c.bus.write32(a, 0);
        }
        r
    }

    fn fake_common(c: &mut Cpu, fallback: fn(&mut Cpu), prev: &'static AtomicUsize) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev, fallback);
        }
        let addr = c.bus.read32(CFG_MUT_ADDR);
        if addr != 0 {
            let val = c.bus.read32(CFG_MUT_VAL);
            c.bus.write32(addr, val);
        }
        let ans = c.bus.read64(CFG_RET);
        for (i, r) in [AT, A0, A1, A2, A3, T0, T1, T2, T3, V1]
            .into_iter()
            .enumerate()
        {
            c.g[r][0] =
                0x0000_1111_0000_0000u64.wrapping_add((i as u64) << 32) | (0x1000 + i as u64);
        }
        c.f[0] = 0x3f80_0001;
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_active_state(c: &mut Cpu) {
        fake_common(
            c,
            ssx3_ee::s13::f_0039fa88__generated,
            prev_cell(fake_get_active_state),
        );
    }

    fn fake_list_node_dtor_body(c: &mut Cpu) {
        fake_common(
            c,
            ssx3_ee::s13::f_003a4868__generated,
            prev_cell(fake_list_node_dtor_body),
        );
    }

    fn fake_uiobject_dtor(c: &mut Cpu) {
        fake_common(
            c,
            ssx3_ee::s13::f_0039fc48__generated,
            prev_cell(fake_uiobject_dtor),
        );
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        fake_common(
            c,
            ssx3_ee::s10::f_00317e50__generated,
            prev_cell(fake_builtin_delete),
        );
    }

    fn fake_ui_anim_frame_count(c: &mut Cpu) {
        fake_common(
            c,
            ssx3_ee::s13::f_00397458__generated,
            prev_cell(fake_ui_anim_frame_count),
        );
    }

    fn fake_ui_anim_is_done(c: &mut Cpu) {
        fake_common(
            c,
            ssx3_ee::s13::f_00397440__generated,
            prev_cell(fake_ui_anim_is_done),
        );
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FA88),
                fake_get_active_state,
                prev_cell(fake_get_active_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A4868),
                fake_list_node_dtor_body,
                prev_cell(fake_list_node_dtor_body),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FC48),
                fake_uiobject_dtor,
                prev_cell(fake_uiobject_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397458),
                fake_ui_anim_frame_count,
                prev_cell(fake_ui_anim_frame_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397440),
                fake_ui_anim_is_done,
                prev_cell(fake_ui_anim_is_done),
            );
        });
        c.bus.write32(GATE, MAGIC);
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

    fn state_flags(r: &mut Rng, visible: bool, id: u32, extra: u32) -> u32 {
        let w = r.next_u32();
        (w & !0x0000_bf61) | visible as u32 | ((id & 0x3f) << 8) | extra
    }

    fn chain(c: &mut Cpu, list: u32, nodes: &[u32], sentinel: u32, prev: u32) {
        let first = if nodes.is_empty() { sentinel } else { nodes[0] };
        w32(c, list + 4, first);
        for (i, &n) in nodes.iter().enumerate() {
            w32(c, n, prev);
            let next = if i + 1 < nodes.len() {
                nodes[i + 1]
            } else {
                sentinel
            };
            w32(c, n + 4, next);
        }
        w32(c, sentinel, sentinel);
        w32(c, sentinel + 4, sentinel);
        w32(c, sentinel + 0x1c, 0);
    }

    // --- UIStateMgr_SwitchStateImmediate. ------------------------------------------------------
    // Branches: no current state (sets st bit 9, bit = 1); nonzero current state with popup
    // bit 5 clear; popup with id != 5; popup with id 5 and a3 bit 0 clear/set; a2 bit 0
    // clear/set; whole-64-bit cur==0 check with nonzero high word and low 0; high garbage in
    // mgr/st/a2/a3 lanes forwarded to the callees.

    pair!(
        old_switch_immediate,
        new_switch_immediate,
        ssx3_ee::s13::f_0039f320__generated,
        a_ui_state_mgr_switch_state_immediate
    );

    #[test]
    fn ui_state_mgr_switch_state_immediate_boundary() {
        fakes::boundary(
            old_switch_immediate,
            new_switch_immediate,
            20,
            &|c, seed| {
                c.pc = 0x0039_f320;
                let mut r = setup_machine(c, seed, 0x39f320);
                let mgr = BASE + 0x1000;
                let st = BASE + 0x1200;
                let cur = BASE + 0x1400;
                let old_head = BASE + 0x1300;
                w32(c, mgr + 4, old_head);
                w32(c, old_head, BASE + 0x1380);
                w32(c, st + 0x1c, r.next_u32());
                let mode = seed % 5;
                let cur_word = match mode {
                    2 => r.next_u32() & !0x20,
                    3 => (r.next_u32() & !0x3f00) | (3 << 8) | 0x20,
                    4 => (r.next_u32() & !0x3f00) | (5 << 8) | 0x20,
                    _ => r.next_u32(),
                };
                if mode >= 2 {
                    w32(c, cur + 0x1c, cur_word);
                }
                let ret_cur: u64 = match mode {
                    0 => 0,
                    1 => 0x0000_0001_0000_0000,
                    _ => cur as u64,
                };
                w64(c, CFG_RET, ret_cur);
                let hi_mgr = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let hi_st = if seed % 5 == 0 {
                    0x8000_0002_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi_mgr | mgr as u64;
                c.g[A1][0] = hi_st | st as u64;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | seed as u64;
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | (seed >> 1) as u64;
                arm(c);
            },
        );
    }

    // --- UIStateMgr_SwitchStateClosePopups. ----------------------------------------------------
    // Branches: UIList_First returns 0; first node hidden with bit5 clear, bit5 set/bit6 set,
    // bit5 set/bit6 clear/id >= 6, bit5 set/bit6 clear/id < 6 (mark promoted); visible walk over
    // one or two nodes (id < 6 written and id >= 6 skipped, bit 14 set) stopping at a hidden
    // node whose id < 6 or >= 6 / bit6 clear or set; covered and uncovered st flag updates.

    // The final UIList_PushFront returns void. Its caller observes the list and flags.
    #[test]
    fn ui_state_mgr_switch_state_close_popups_boundary() {
        fakes::boundary(
            ssx3_ee::s13::f_0039f4c0__generated,
            a_ui_state_mgr_switch_state_close_popups,
            24,
            &|c, seed| {
                c.pc = 0x0039_f4c0;
                let mut r = setup_machine(c, seed, 0x39f4c0);
                let this = BASE + 0x1000;
                let st = BASE + 0x1200;
                let n0 = BASE + 0x1400;
                let n1 = BASE + 0x1440;
                let n2 = BASE + 0x1480;
                let sentinel = BASE + 0x1500;
                let case = seed % 12;
                w32(c, st + 0x1c, r.next_u32());
                match case {
                    0 => chain(c, this, &[], sentinel, this),
                    1 => {
                        chain(c, this, &[n0], sentinel, this);
                        w32(c, n0 + 0x1c, state_flags(&mut r, false, 2, 0));
                    }
                    2 => {
                        chain(c, this, &[n0], sentinel, this);
                        w32(
                            c,
                            n0 + 0x1c,
                            state_flags(&mut r, false, 2, NODE_B5 | NODE_B6),
                        );
                    }
                    3 => {
                        chain(c, this, &[n0], sentinel, this);
                        w32(c, n0 + 0x1c, state_flags(&mut r, false, 7, NODE_B5));
                    }
                    4 => {
                        chain(c, this, &[n0], sentinel, this);
                        w32(c, n0 + 0x1c, state_flags(&mut r, false, 2, NODE_B5));
                    }
                    5 => {
                        chain(c, this, &[n0, n1], sentinel, this);
                        w32(c, n0 + 0x1c, state_flags(&mut r, true, 2, 0));
                        w32(c, n1 + 0x1c, state_flags(&mut r, false, 1, 0));
                    }
                    6 => {
                        chain(c, this, &[n0, n1], sentinel, this);
                        w32(c, n0 + 0x1c, state_flags(&mut r, true, 7, 0));
                        w32(c, n1 + 0x1c, state_flags(&mut r, false, 2, NODE_B6));
                    }
                    7 => {
                        chain(c, this, &[n0, n1, n2], sentinel, this);
                        w32(c, n0 + 0x1c, state_flags(&mut r, true, 0, 0));
                        w32(c, n1 + 0x1c, state_flags(&mut r, true, 6, 0));
                        w32(c, n2 + 0x1c, state_flags(&mut r, false, 7, 0));
                    }
                    8 => {
                        chain(c, this, &[n0, n1], sentinel, this);
                        w32(c, n0 + 0x1c, state_flags(&mut r, true, 5, 0));
                        w32(c, n1 + 0x1c, state_flags(&mut r, false, 0, NODE_B5));
                    }
                    9 => {
                        chain(c, this, &[n0, n1], sentinel, this);
                        w32(c, n0 + 0x1c, state_flags(&mut r, true, 3, 0));
                        w32(c, n1 + 0x1c, state_flags(&mut r, false, 7, NODE_B6));
                    }
                    10 => {
                        chain(c, this, &[n0], sentinel, this);
                        w32(c, n0 + 0x1c, state_flags(&mut r, false, 6, NODE_B5));
                    }
                    _ => {
                        chain(c, this, &[n0, n1], sentinel, this);
                        w32(c, n0 + 0x1c, state_flags(&mut r, true, 1, 0));
                        w32(c, n1 + 0x1c, state_flags(&mut r, false, 6, 0));
                    }
                }
                let hi_a = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let hi_b = if seed % 4 == 0 {
                    0x0000_0001_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi_a | this as u64;
                c.g[A1][0] = hi_b | st as u64;
            },
        );
    }

    // --- UIStateMgr_CloseUnpinnedPopups. -------------------------------------------------------
    // Branches: empty list; first hidden; first pinned (bit 15); unpinned popup with id >= 6
    // or < 6; chains of unpinned popups ending at hidden, pinned, or a non-popup; return values
    // from UIList_First and from the next-link read.

    pair!(
        old_close_unpinned,
        new_close_unpinned,
        ssx3_ee::s13::f_0039f600__generated,
        a_ui_state_mgr_close_unpinned_popups
    );

    #[test]
    fn ui_state_mgr_close_unpinned_popups_boundary() {
        fakes::boundary(old_close_unpinned, new_close_unpinned, 20, &|c, seed| {
            c.pc = 0x0039_f600;
            let mut r = setup_machine(c, seed, 0x39f600);
            let list = BASE + 0x1000;
            let n0 = BASE + 0x1400;
            let n1 = BASE + 0x1440;
            let n2 = BASE + 0x1480;
            let sentinel = BASE + 0x1500;
            let case = seed % 10;
            match case {
                0 => chain(c, list, &[], sentinel, list),
                1 => {
                    chain(c, list, &[n0], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, false, 2, 0));
                }
                2 => {
                    chain(c, list, &[n0], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, true, 2, NODE_B15));
                }
                3 => {
                    chain(c, list, &[n0, n1], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, true, 7, 0));
                    w32(c, n1 + 0x1c, state_flags(&mut r, false, 1, 0));
                }
                4 => {
                    chain(c, list, &[n0, n1], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, true, 2, 0));
                    w32(c, n1 + 0x1c, state_flags(&mut r, false, 1, 0));
                }
                5 => {
                    chain(c, list, &[n0, n1], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, true, 0, 0));
                    w32(c, n1 + 0x1c, state_flags(&mut r, true, 1, NODE_B15));
                }
                6 => {
                    chain(c, list, &[n0, n1, n2], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, true, 3, 0));
                    w32(c, n1 + 0x1c, state_flags(&mut r, true, 5, 0));
                    w32(c, n2 + 0x1c, state_flags(&mut r, false, 2, 0));
                }
                7 => {
                    chain(c, list, &[n0, n1, n2], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, true, 6, 0));
                    w32(c, n1 + 0x1c, state_flags(&mut r, true, 1, 0));
                    w32(c, n2 + 0x1c, state_flags(&mut r, true, 2, NODE_B15));
                }
                8 => {
                    chain(c, list, &[n0, n1], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, true, 7, 0));
                    w32(c, n1 + 0x1c, state_flags(&mut r, true, 0, 0));
                }
                _ => {
                    chain(c, list, &[n0, n1, n2], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, true, 2, 0));
                    w32(c, n1 + 0x1c, state_flags(&mut r, false, 1, 0));
                    w32(c, n2 + 0x1c, state_flags(&mut r, true, 3, 0));
                }
            }
            let hi = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | list as u64;
        });
    }

    // --- UIStateMgr_CloseAllPopups. ------------------------------------------------------------
    // Branches: empty list; first non-popup returned unchanged; popup with id < 6 or >= 6;
    // one and two popup chains ending at a non-popup node.

    pair!(
        old_close_all_popups,
        new_close_all_popups,
        ssx3_ee::s13::f_0039f698__generated,
        a_uistatemgr_close_all_popups
    );

    #[test]
    fn uistatemgr_close_all_popups_boundary() {
        fakes::boundary(
            old_close_all_popups,
            new_close_all_popups,
            16,
            &|c, seed| {
                c.pc = 0x0039_f698;
                let mut r = setup_machine(c, seed, 0x39f698);
                let list = BASE + 0x1000;
                let n0 = BASE + 0x1400;
                let n1 = BASE + 0x1440;
                let n2 = BASE + 0x1480;
                let sentinel = BASE + 0x1500;
                match seed % 8 {
                    0 => chain(c, list, &[], sentinel, list),
                    1 => {
                        chain(c, list, &[n0], sentinel, list);
                        w32(c, n0 + 0x1c, state_flags(&mut r, false, 2, 0));
                    }
                    2 => {
                        chain(c, list, &[n0, n1], sentinel, list);
                        w32(c, n0 + 0x1c, state_flags(&mut r, true, 2, 0));
                        w32(c, n1 + 0x1c, state_flags(&mut r, false, 1, 0));
                    }
                    3 => {
                        chain(c, list, &[n0, n1], sentinel, list);
                        w32(c, n0 + 0x1c, state_flags(&mut r, true, 7, 0));
                        w32(c, n1 + 0x1c, state_flags(&mut r, false, 1, 0));
                    }
                    4 => {
                        chain(c, list, &[n0, n1, n2], sentinel, list);
                        w32(c, n0 + 0x1c, state_flags(&mut r, true, 1, 0));
                        w32(c, n1 + 0x1c, state_flags(&mut r, true, 6, 0));
                        w32(c, n2 + 0x1c, state_flags(&mut r, false, 2, 0));
                    }
                    5 => {
                        chain(c, list, &[n0, n1, n2], sentinel, list);
                        w32(c, n0 + 0x1c, state_flags(&mut r, true, 6, 0));
                        w32(c, n1 + 0x1c, state_flags(&mut r, true, 5, 0));
                        w32(c, n2 + 0x1c, state_flags(&mut r, false, 7, 0));
                    }
                    6 => {
                        chain(c, list, &[n0, n1], sentinel, list);
                        w32(c, n0 + 0x1c, state_flags(&mut r, true, 2, 0));
                        w32(c, n1 + 0x1c, state_flags(&mut r, false, 6, 0));
                    }
                    _ => {
                        chain(c, list, &[n0], sentinel, list);
                        w32(c, n0 + 0x1c, state_flags(&mut r, true, 7, 0));
                        w32(c, sentinel + 0x1c, state_flags(&mut r, false, 0, 0));
                    }
                }
                let hi = if seed % 4 == 0 {
                    0x8000_0001_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | list as u64;
            },
        );
    }

    // --- UIStateMgr_CloseTopStateAndPopups. ----------------------------------------------------
    // Branches: empty list; clean first node id < 6 and id >= 6 (final promotion); popup chain
    // with id < 6 / >= 6; final stopping node id < 6 / >= 6; return link zero and non-zero.

    pair!(
        old_close_top,
        new_close_top,
        ssx3_ee::s13::f_0039f718__generated,
        a_ui_state_mgr_close_top_state_and_popups
    );

    #[test]
    fn ui_state_mgr_close_top_state_and_popups_boundary() {
        fakes::boundary(old_close_top, new_close_top, 16, &|c, seed| {
            c.pc = 0x0039_f718;
            let mut r = setup_machine(c, seed, 0x39f718);
            let list = BASE + 0x1000;
            let n0 = BASE + 0x1400;
            let n1 = BASE + 0x1440;
            let n2 = BASE + 0x1480;
            let sentinel = BASE + 0x1500;
            match seed % 8 {
                0 => chain(c, list, &[], sentinel, list),
                1 => {
                    chain(c, list, &[n0], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, false, 2, 0));
                }
                2 => {
                    chain(c, list, &[n0, n1], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, false, 2, 0));
                    w32(c, n1 + 0x1c, state_flags(&mut r, false, 7, 0));
                }
                3 => {
                    chain(c, list, &[n0, n1], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, true, 2, 0));
                    w32(c, n1 + 0x1c, state_flags(&mut r, false, 1, 0));
                }
                4 => {
                    chain(c, list, &[n0, n1], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, true, 7, 0));
                    w32(c, n1 + 0x1c, state_flags(&mut r, false, 7, 0));
                }
                5 => {
                    chain(c, list, &[n0, n1, n2], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, true, 0, 0));
                    w32(c, n1 + 0x1c, state_flags(&mut r, true, 7, 0));
                    w32(c, n2 + 0x1c, state_flags(&mut r, false, 2, 0));
                }
                6 => {
                    chain(c, list, &[n0], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, false, 2, 0));
                    w32(c, n0 + 4, 0);
                }
                _ => {
                    chain(c, list, &[n0, n1], sentinel, list);
                    w32(c, n0 + 0x1c, state_flags(&mut r, true, 2, 0));
                    w32(c, n1 + 0x1c, state_flags(&mut r, false, 2, 0));
                    w32(c, n1 + 4, 0);
                }
            }
            let hi = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | list as u64;
        });
    }

    // --- UIList_First_Wrapper. -----------------------------------------------------------------
    // Branches: empty list (sentinel self-loop -> 0); non-empty list returning its first node;
    // first node with self next link -> 0; high garbage in the forwarded list lane.

    pair!(
        old_list_first_wrapper,
        new_list_first_wrapper,
        ssx3_ee::s13::f_0039fae8__generated,
        a_ui_list_first_wrapper
    );

    #[test]
    fn ui_list_first_wrapper_boundary() {
        fakes::boundary(
            old_list_first_wrapper,
            new_list_first_wrapper,
            12,
            &|c, seed| {
                c.pc = 0x0039_fae8;
                let _ = setup_machine(c, seed, 0x39fae8);
                let list = BASE + 0x1000;
                let node = BASE + 0x1400;
                let sentinel = BASE + 0x1500;
                match seed % 3 {
                    0 => {
                        w32(c, list + 4, sentinel);
                        w32(c, sentinel + 4, sentinel);
                    }
                    1 => {
                        w32(c, list + 4, node);
                        w32(c, node + 4, sentinel);
                    }
                    _ => {
                        w32(c, list + 4, node);
                        w32(c, node + 4, node);
                    }
                }
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | list as u64;
            },
        );
    }

    // --- UIObject_dtor. ------------------------------------------------------------------------
    // Branches: child pointer null and present with positive/negative slot deltas; flags bit 0
    // clear and set; high garbage in this/flags lanes; whole-64-bit delete result.

    pair!(
        old_uiobject_dtor,
        new_uiobject_dtor,
        ssx3_ee::s13::f_0039fc48__generated,
        a_uiobject_dtor
    );

    #[test]
    fn uiobject_dtor_boundary() {
        fakes::boundary(old_uiobject_dtor, new_uiobject_dtor, 16, &|c, seed| {
            c.pc = 0x0039_fc48;
            let mut r = setup_machine(c, seed, 0x39fc48);
            let this = BASE + 0x1000;
            let child = BASE + 0x1400;
            let vt = BASE + 0x1600;
            w32(c, this + 8, r.next_u32());
            let has_child = seed % 3 != 0;
            w32(c, this + 0xc, if has_child { child } else { 0 });
            let delta: i16 = match seed % 4 {
                0 => 0,
                1 => 4,
                2 => -4,
                _ => -16,
            };
            w16(c, vt + 8, delta as u16);
            w32(c, vt + 0xc, 0x003a4868);
            w32(c, child + 0x10, vt);
            let flags = ((seed / 3) as u64 & 1) | ((r.next_u32() as u64) << 33);
            w64(
                c,
                CFG_RET,
                (0x0bad_f00d_0000_0040u64.wrapping_add(seed as u64)) << 16,
            );
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | this as u64;
            c.g[A1][0] = flags;
            arm(c);
        });
    }

    // --- UIObject_ApplyAlignment. --------------------------------------------------------------
    // Leaf. All 64 combinations of align bits 0..5; edge floats; aliased dst/size where the
    // horizontal size read happens after the vertical store.

    pair!(
        old_apply_alignment,
        new_apply_alignment,
        ssx3_ee::s13::f_0039feb8__generated,
        a_uiobject_apply_alignment
    );

    #[test]
    fn uiobject_apply_alignment_boundary() {
        fakes::boundary_mapped(
            old_apply_alignment,
            new_apply_alignment,
            64,
            &|c, seed| {
                c.pc = 0x0039_feb8;
                let mut r = setup_machine(c, seed, 0x39feb8);
                let obj = BASE + 0x1000;
                let dst = BASE + 0x1100;
                let size = BASE + 0x1200;
                let align = seed % 64;
                let word = (align << 13) | (r.next_u32() & !(0x3f << 13));
                w32(c, obj + 0x14, word);
                w32(c, dst, r.edge_f32());
                w32(c, dst + 4, r.edge_f32());
                let alias = seed % 5 == 0;
                let size_ptr = if alias {
                    w32(c, dst + 8, r.edge_f32());
                    dst + 4
                } else {
                    w32(c, size, r.edge_f32());
                    w32(c, size + 4, r.edge_f32());
                    size
                };
                c.g[A0][0] = obj as u64;
                c.g[A1][0] = dst as u64;
                c.g[A2][0] = size_ptr as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIObject_FindById. --------------------------------------------------------------------
    // Leaf. Branches: sign-extended id equal (returns whole this), high word differing, low
    // word differing, id sign bit cases; high garbage in this returned whole.

    pair!(
        old_find_by_id,
        new_find_by_id,
        ssx3_ee::s13::f_0039ff60__generated,
        a_uiobject_find_by_id
    );

    #[test]
    fn uiobject_find_by_id_boundary() {
        fakes::boundary_mapped(
            old_find_by_id,
            new_find_by_id,
            16,
            &|c, seed| {
                c.pc = 0x0039_ff60;
                let mut r = setup_machine(c, seed, 0x39ff60);
                let this = BASE + 0x1000;
                let mut word = r.next_u32();
                if seed % 3 == 0 {
                    word |= 0x8000_0000;
                } else {
                    word &= 0x7fff_ffff;
                }
                w32(c, this + 0x38, word);
                let id_arg = match seed % 5 {
                    0 => sx(word),
                    1 => word as u64,
                    2 => sx(word) ^ (1u64 << 32),
                    3 => sx(word ^ 1),
                    _ => ((r.next_u32() as u64) << 32) | (word ^ 0x10) as u64,
                };
                let hi = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | this as u64;
                c.g[A1][0] = id_arg;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIObject_GetStateData. ----------------------------------------------------------------
    // Leaf. The three pointer dereferences; random state words including sign-bit values.

    pair!(
        old_get_state_data,
        new_get_state_data,
        ssx3_ee::s13::f_0039ff50__generated,
        a_ui_object_get_state_data
    );

    #[test]
    fn ui_object_get_state_data_boundary() {
        fakes::boundary_mapped(
            old_get_state_data,
            new_get_state_data,
            16,
            &|c, seed| {
                c.pc = 0x0039_ff50;
                let mut r = setup_machine(c, seed, 0x39ff50);
                let obj = BASE + 0x1000;
                let state = BASE + 0x1100;
                let data = BASE + 0x1200;
                w32(c, obj + 0x5c, state);
                w32(c, state + 0xd0, data);
                w32(c, data + 0x10, r.next_u32());
                let hi = if seed % 4 == 0 {
                    0x8000_0001_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | obj as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIStateMgr_DestroyAll. ----------------------------------------------------------------
    // Branches: first list empty and non-empty; second list empty and non-empty; nodes with the
    // explicit bit set (skipped) and clear (virtual slot 5 + slot 1); both node orders; positive
    // and negative vtable deltas; high garbage in the incoming list lane. Event heads are
    // converted with the resumable frame but not reached at 60 Hz (no cycles charged natively).

    pair!(
        old_destroy_all,
        new_destroy_all,
        ssx3_ee::s13::f_0039f8c8__generated,
        a_ui_state_mgr_destroy_all
    );

    #[test]
    fn ui_state_mgr_destroy_all_boundary() {
        fakes::boundary(old_destroy_all, new_destroy_all, 27, &|c, seed| {
            let mut r = setup_machine(c, seed, 0x39f8c8);
            c.pc = DESTROY_ENTRY;
            let this = BASE + 0x1000;
            let m0 = BASE + 0x1400;
            let m1 = BASE + 0x1440;
            let s0 = BASE + 0x1800;
            let s1 = BASE + 0x1840;
            let sentinel_main = BASE + 0x1a00;
            let sentinel_second = BASE + 0x1a40;
            let vt = BASE + 0x2000;
            let d5: i16 = match seed % 4 {
                0 => 0,
                1 => 16,
                2 => -8,
                _ => -32,
            };
            let d1: i16 = match (seed / 2) % 3 {
                0 => 0,
                1 => 4,
                _ => -4,
            };
            w16(c, vt + 0x28, d5 as u16);
            w32(c, vt + 0x2c, 0x003a4868);
            w16(c, vt + 8, d1 as u16);
            w32(c, vt + 0xc, 0x0039fc48);
            let main_len = (seed % 3) as usize;
            let second_len = ((seed / 3) % 3) as usize;
            let main_buf = [m0, m1];
            let second_buf = [s0, s1];
            let main_nodes = &main_buf[..main_len];
            let second_nodes = &second_buf[..second_len];
            chain(c, this, main_nodes, sentinel_main, this);
            chain(c, this + 0x1c, second_nodes, sentinel_second, this);
            for &n in main_nodes.iter().chain(second_nodes.iter()) {
                let explicit = (seed as u32).wrapping_add(n >> 6) & 1 == 0;
                w32(c, n + NODE_VTABLE, vt);
                w32(
                    c,
                    n + 0x1c,
                    state_flags(
                        &mut r,
                        true,
                        (n >> 6) & 0x3f,
                        if explicit { NODE_B6 } else { 0 },
                    ),
                );
            }
            w64(
                c,
                CFG_RET,
                0x0bad_f00d_0000_0001u64.wrapping_add(seed as u64),
            );
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | this as u64;
            arm(c);
        });
    }

    // --- UIObject_SetAnimProgress. -------------------------------------------------------------
    // Branches: null animation (v0 untouched); non-null animation with the frame count scaled
    // and truncated, the animation pointer reloaded after the call (mutated by the fake), high
    // bits of the callee's return word ignored, edge floats and signed frame counts.

    pair!(
        old_set_anim_progress,
        new_set_anim_progress,
        ssx3_ee::s13::f_0039fd80__generated,
        a_ui_object_set_anim_progress
    );

    #[test]
    fn ui_object_set_anim_progress_boundary() {
        fakes::boundary(
            old_set_anim_progress,
            new_set_anim_progress,
            24,
            &|c, seed| {
                c.pc = 0x0039_fd80;
                let mut r = setup_machine(c, seed, 0x39fd80);
                let this = BASE + 0x1000;
                let anim = BASE + 0x1100;
                let anim2 = BASE + 0x1200;
                if seed % 4 == 0 {
                    w32(c, this + 0xc, 0);
                } else {
                    w32(c, this + 0xc, anim);
                    w16(c, anim + 0xa, r.next_u32() as u16);
                    w16(c, anim2 + 0xa, r.next_u32() as u16);
                    let frames: u32 = match seed % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_fffb,
                        3 => 0x0000_7fff,
                        _ => 0xffff_8000,
                    };
                    let ret = ((r.next_u32() as u64) << 32) | frames as u64;
                    w64(c, CFG_RET, ret);
                    if seed % 3 != 0 {
                        w32(c, CFG_MUT_ADDR, this + 0xc);
                        w32(c, CFG_MUT_VAL, anim2);
                    }
                }
                c.f[12] = r.edge_f32();
                let hi = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | this as u64;
                arm(c);
            },
        );
    }

    // --- UIObject_IsAnimDone. ------------------------------------------------------------------
    // Branches: null animation (returns 0, no call); non-null animation forwarding whole v0
    // from the callee, including nonzero high words.

    pair!(
        old_is_anim_done,
        new_is_anim_done,
        ssx3_ee::s13::f_0039fdd8__generated,
        a_ui_object_is_anim_done
    );

    #[test]
    fn ui_object_is_anim_done_boundary() {
        fakes::boundary(old_is_anim_done, new_is_anim_done, 15, &|c, seed| {
            c.pc = 0x0039_fdd8;
            let mut r = setup_machine(c, seed, 0x39fdd8);
            let this = BASE + 0x1000;
            let anim = BASE + 0x1100;
            if seed % 3 == 0 {
                w32(c, this + 0xc, 0);
            } else {
                w32(c, this + 0xc, anim);
            }
            let ret = ((r.next_u32() as u64) << 32) | (r.next_u32() as u64 | 1);
            w64(c, CFG_RET, ret);
            let hi = if seed % 4 == 0 {
                0x8000_0001_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | this as u64;
            arm(c);
        });
    }

    // --- UIStateMgr_PushPopup. -----------------------------------------------------------------
    // Branches: popup slot empty with UIList_First returning 0 (state word ORed with 0x21, no
    // popup write) and returning a node (popup layer rewrite); popup slot already set (no
    // UIList_First call); popup layer 0..3 wrapping; popup bit 5 clear/set; popup aliasing the
    // state; high garbage forwarded in list/state lanes.

    // The final UIList_PushFront returns void. Its caller observes the list and flags.
    #[test]
    fn ui_state_mgr_push_popup_boundary() {
        fakes::boundary(
            ssx3_ee::s13::f_0039f290__generated,
            a_ui_state_mgr_push_popup,
            32,
            &|c, seed| {
                c.pc = 0x0039_f290;
                let mut r = setup_machine(c, seed, 0x39f290);
                let list = BASE + 0x1000;
                let state = BASE + 0x1200;
                let popup = BASE + 0x1400;
                let sentinel = BASE + 0x1500;
                let bits = (seed / 4) % 4;
                let popup_word = (r.next_u32() & !(NODE_B5 | NODE_LAYER_MASK))
                    | (bits << 1)
                    | (if seed % 2 == 0 { NODE_B5 } else { 0 });
                w32(
                    c,
                    state + 0x1c,
                    if seed % 4 == 3 {
                        popup_word
                    } else {
                        r.next_u32()
                    },
                );
                w32(c, popup + 0x1c, popup_word);
                match seed % 4 {
                    0 => {
                        w32(c, state + 0x20, 0);
                        chain(c, list, &[], sentinel, list);
                    }
                    1 => {
                        w32(c, state + 0x20, 0);
                        chain(c, list, &[popup], sentinel, list);
                    }
                    2 => {
                        w32(c, state + 0x20, popup);
                        chain(c, list, &[popup], sentinel, list);
                    }
                    _ => {
                        w32(c, state + 0x20, state);
                        chain(c, list, &[popup], sentinel, list);
                    }
                }
                let hi_a = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let hi_b = if seed % 3 == 0 {
                    0x0000_0001_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi_a | list as u64;
                c.g[A1][0] = hi_b | state as u64;
            },
        );
    }
}
