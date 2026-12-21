//! `uistate` (user interface), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uistate-1`): the UI state stack destructor, the close-top-states list walk,
//! the state update loop and the empty 3D render hook from `src/ui/uistate.cpp`.
//!
//! The UI state stack (`cUIStateStack`) and its states stay in guest RAM at their real
//! layouts: the two `cList` members (main stack at `+0x00`, explicit stack at `+0x1c`; each
//! `cList` is `0x1c` bytes with `mStart` at `+0`, `mEnd` at `+0xc` and the list vtable at
//! `+0x18`, and a `cListNode` vtable at `+0x8`), the installed list/node vtables
//! (`D_00494C98`, `D_00494CC0`), and a state's links, vtable, attribute word (`+0x1c`) and
//! parent state (`+0x20`). Calls into code that is still register-level stay whole 64-bit
//! `call_args` calls by address (same-unit calls included), and virtual calls read the signed
//! 16-bit delta and target from the state's real table through `VSlot`.
//!
//! `UIStateMgr_ProcessStates` is dispatcher-shaped in the generated body: the typed loop keeps
//! the old resumable `0x90`-byte guest frame (`ra` at `+0`, `s7..s0` pairs at `+0x10..+0x80`),
//! its one event back-edge head (`0x0039_ed00`) and the loop state in the guest registers
//! (`s0` node, `v1` flags, `s2` manager, `s6` closed, `s7` opened), so both the adapter's head
//! arm and the generated dispatcher can resume a VBlank unwind. The old jump-table dispatch on
//! modes 2..7 becomes a plain match on the mode bits.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the resumable `ProcessStates` frame), stale argument registers for callees that ignore them,
//! volatile `v0` leftovers where the function returns nothing, and event back-edge delivery
//! timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an event
//! due). Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, VSlot, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_STATE_MGR_DESTROY_ALL: u32 = 0x0039_f8c8;
const UI_LIST_DELETE_ALL: u32 = 0x0039_7948;
const UI_LIST_NODE_DTOR_BODY: u32 = 0x003a_4868;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

const UI_LIST_FIRST: u32 = 0x0039_7840;
const UI_LIST_NODE_IS_SENTINEL: u32 = 0x0039_7718;
const UI_LIST_NODE_UNLINK: u32 = 0x0039_7740;
const UI_STATE_UPDATE_SCREENS: u32 = 0x0039_e868;
const UI_STATE_MGR_SET_PARENT_CHAIN_VISIBLE: u32 = 0x0039_f7b8;
const UI_STATE_MGR_HAS_STATE_IN_PHASE: u32 = 0x0039_eb60;
const UI_STATE_MGR_GET_ACTIVE_STATE: u32 = 0x0039_fa88;
const UI_STATE_MGR_RESTART_STATE_IN_PHASE: u32 = 0x0039_ea90;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `D_00494C98` (`cList_vtbl`) and `D_00494CC0` (`cListNode_vtbl`).
const C_LIST_VTABLE: u32 = 0x0049_4c98;
const C_LIST_NODE_VTABLE: u32 = 0x0049_4cc0;

/// `cUIStateStack` (`cList mStack` at `+0`, `cList mExplicitStack` at `+0x1c`).
const STACK_MAIN_START_NODE_VTABLE: u32 = 0x08;
const STACK_MAIN_END_NODE: u32 = 0x0c;
const STACK_MAIN_END_NODE_VTABLE: u32 = 0x14;
const STACK_MAIN_VTABLE: u32 = 0x18;
const STACK_EXPLICIT: u32 = 0x1c;
const STACK_EXPLICIT_START_NODE_VTABLE: u32 = 0x24;
const STACK_EXPLICIT_END_NODE: u32 = 0x28;
const STACK_EXPLICIT_END_NODE_VTABLE: u32 = 0x30;
const STACK_EXPLICIT_VTABLE: u32 = 0x34;

/// `cUIState` fields.
const UI_STATE_NEXT: u32 = 0x04;
const UI_STATE_VTABLE: u32 = 0x08;
const UI_STATE_FLAGS: u32 = 0x1c;
const UI_STATE_PARENT: u32 = 0x20;

/// `cUIState::mAttrState` bits (`tAttrStateWord`).
const STATE_POPUP: u32 = 0x01;
const STATE_HAS_POPUP_MASK: u32 = 0x06;
const STATE_VISIBLE: u32 = 0x08;
const STATE_FIRST_TIME: u32 = 0x10;
const STATE_ENABLED: u32 = 0x20;
const STATE_PENDING_DELETE: u32 = 0x80;
const STATE_PUSH_CHECK: u32 = 0x4000;
const STATE_MODE_SHIFT: u32 = 8;
const STATE_MODE_MASK: u32 = 0x3f00;

/// `cUIState::tUIStateMode` values.
const MODE_PENDING_CREATE: u32 = 2;
const MODE_GAIN_FOCUS: u32 = 3;
const MODE_GAIN_TRANSITION: u32 = 4;
const MODE_UPDATE: u32 = 5;
const MODE_LOSE_TRANSITION: u32 = 6;
const MODE_LOSE_FOCUS: u32 = 7;
const MODE_NO_FOCUS: u32 = 8;

/// Virtual slot byte offsets of `cUIState_vtbl`.
const SLOT_DTOR: u32 = 0x08;
const SLOT_ON_CREATE_SCREEN: u32 = 0x20;
const SLOT_ON_DESTROY_SCREEN: u32 = 0x28;
const SLOT_ON_GAIN_FOCUS: u32 = 0x30;
const SLOT_ON_GAIN_TRANSITION: u32 = 0x38;
const SLOT_ON_LOSE_TRANSITION: u32 = 0x50;
const SLOT_ON_LOSE_FOCUS: u32 = 0x58;
const SLOT_ON_UPDATE: u32 = 0x60;
const SLOT_ON_POPUP_EVENT: u32 = 0x88;

/// `UIStateMgr_ProcessStates` dispatch shape.
const PROCESS_STATES_ENTRY: u32 = 0x0039_ecb0;
const PROCESS_STATES_END: u32 = 0x0039_f0fc;
const PROCESS_STATES_HEAD: u32 = 0x0039_ed00;
const PROCESS_STATES_FRAME: u32 = 0x90;
const PROCESS_STATES_SAVED_S7: u32 = 0x10;
const PROCESS_STATES_SAVED_S6: u32 = 0x20;
const PROCESS_STATES_SAVED_S5: u32 = 0x30;
const PROCESS_STATES_SAVED_S4: u32 = 0x40;
const PROCESS_STATES_SAVED_S3: u32 = 0x50;
const PROCESS_STATES_SAVED_S2: u32 = 0x60;
const PROCESS_STATES_SAVED_S1: u32 = 0x70;
const PROCESS_STATES_SAVED_S0: u32 = 0x80;

/// `UIStateMgr_CloseTopStates` loop back-edge head.
const CLOSE_TOP_LOOP_HEAD: u32 = 0x0039_f1b8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn with_mode(flags: u32, mode: u32) -> u32 {
    (flags & !STATE_MODE_MASK) | ((mode & 0x3f) << STATE_MODE_SHIFT)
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

/// Call a virtual slot of `obj` with a vtable already loaded (`vt`), `this = obj + delta` and
/// `args` in `a1..`.
fn vcall_vt(c: &mut Cpu, obj: u64, vt: u64, slot_off: u32, args: &[u64]) -> R<u64> {
    let slot = VSlot::read(c, vt, slot_off);
    assert!(args.len() <= 7);
    let mut regs = [0u64; 8];
    regs[0] = slot.this(obj);
    regs[1..1 + args.len()].copy_from_slice(args);
    call_full(c, slot.func as u32, regs)
}

/// Call a virtual slot of `obj` reading its vtable from `obj + 0x8`.
fn vcall_state(c: &mut Cpu, obj: u64, slot_off: u32, args: &[u64]) -> R<u64> {
    let vt = c.lw((obj as u32).wrapping_add(UI_STATE_VTABLE));
    vcall_vt(c, obj, vt, slot_off, args)
}

// --- UIStateMgr_dtor (0x0039e9d8). -------------------------------------------------------------

/// `void UIStateMgr_dtor(UIStateMgr* self, int flags)` (0x39e9d8): destroy every state of the
/// stack, then tear down the explicit stack and main stack lists and their start/end nodes
/// (installing `cList_vtbl`/`cListNode_vtbl` at each embedded vtable word and calling
/// `UIList_DeleteAll`/`UIListNode_dtorBody`), and delete `self` when `flags & 1`.
pub fn ui_state_mgr_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let base = this as u32;
    call_args(c, UI_STATE_MGR_DESTROY_ALL, &[this])?;

    wr32(c, base.wrapping_add(STACK_EXPLICIT_VTABLE), C_LIST_VTABLE);
    call_args(
        c,
        UI_LIST_DELETE_ALL,
        &[sx(base.wrapping_add(STACK_EXPLICIT))],
    )?;

    wr32(
        c,
        base.wrapping_add(STACK_EXPLICIT_END_NODE_VTABLE),
        C_LIST_NODE_VTABLE,
    );
    call_args(
        c,
        UI_LIST_NODE_DTOR_BODY,
        &[sx(base.wrapping_add(STACK_EXPLICIT_END_NODE))],
    )?;

    wr32(
        c,
        base.wrapping_add(STACK_EXPLICIT_START_NODE_VTABLE),
        C_LIST_NODE_VTABLE,
    );
    call_args(
        c,
        UI_LIST_NODE_DTOR_BODY,
        &[sx(base.wrapping_add(STACK_EXPLICIT))],
    )?;

    wr32(c, base.wrapping_add(STACK_MAIN_VTABLE), C_LIST_VTABLE);
    call_args(c, UI_LIST_DELETE_ALL, &[this])?;

    wr32(
        c,
        base.wrapping_add(STACK_MAIN_END_NODE_VTABLE),
        C_LIST_NODE_VTABLE,
    );
    call_args(
        c,
        UI_LIST_NODE_DTOR_BODY,
        &[sx(base.wrapping_add(STACK_MAIN_END_NODE))],
    )?;

    wr32(
        c,
        base.wrapping_add(STACK_MAIN_START_NODE_VTABLE),
        C_LIST_NODE_VTABLE,
    );
    call_args(c, UI_LIST_NODE_DTOR_BODY, &[this])?;

    if (flags & 1) != 0 {
        call_args(c, BUILTIN_DELETE, &[this])?;
    }
    Ok(())
}

// --- UIStateMgr_CloseTopStates (0x0039f190). ---------------------------------------------------

/// `void* UIStateMgr_CloseTopStates(UIList* list, int count)` (0x39f190): starting at the
/// list's first node, mark up to `count` states as mode 6 (`kLOSETRANSITION`) with the
/// pending-delete bit set, stopping early at a null node, and return the next node (or null).
/// Counts are compared as whole signed 64-bit words.
pub fn ui_state_mgr_close_top_states(c: &mut Cpu, list: u64, count: u64) -> R<u64> {
    let mut node = call_args(c, UI_LIST_FIRST, &[list])?;
    if (count as i64) <= 0 {
        return Ok(node);
    }
    let mut index: u64 = 0;
    loop {
        if node == 0 {
            return Ok(node);
        }
        let node_low = node as u32;
        let flags = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS));
        index = sx((index as u32).wrapping_add(1));
        let more = (index as i64) < (count as i64);
        wr32(
            c,
            node_low.wrapping_add(UI_STATE_FLAGS),
            (flags & !STATE_MODE_MASK)
                | ((MODE_LOSE_TRANSITION & 0x3f) << STATE_MODE_SHIFT)
                | STATE_PENDING_DELETE,
        );
        node = c.lw(node_low.wrapping_add(UI_STATE_NEXT));
        if !more {
            return Ok(node);
        }
        if event_due(c) {
            deliver_event_here(c, CLOSE_TOP_LOOP_HEAD);
        }
    }
}

// --- UIStateMgr_ProcessStates (0x0039ecb0). ----------------------------------------------------

struct ProcessState {
    mgr: u64,
    node: u64,
    next: u64,
    flags: u64,
    closed: u64,
    opened: u64,
}

fn process_states_finish(c: &mut Cpu, frame: u32, closed: u64, opened: u64) -> R<()> {
    c.g[V0][0] = if closed != 0 { opened ^ 1 } else { 0 };
    c.lq(S0, frame.wrapping_add(PROCESS_STATES_SAVED_S0));
    c.lq(S1, frame.wrapping_add(PROCESS_STATES_SAVED_S1));
    c.lq(S2, frame.wrapping_add(PROCESS_STATES_SAVED_S2));
    c.lq(S3, frame.wrapping_add(PROCESS_STATES_SAVED_S3));
    c.lq(S4, frame.wrapping_add(PROCESS_STATES_SAVED_S4));
    c.lq(S5, frame.wrapping_add(PROCESS_STATES_SAVED_S5));
    c.lq(S6, frame.wrapping_add(PROCESS_STATES_SAVED_S6));
    c.lq(S7, frame.wrapping_add(PROCESS_STATES_SAVED_S7));
    let ra = c.ld(frame);
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(PROCESS_STATES_FRAME));
    c.pc = ra as u32;
    Ok(())
}

fn update_screens(c: &mut Cpu, node: u64) -> R<()> {
    call_args(c, UI_STATE_UPDATE_SCREENS, &[node])?;
    Ok(())
}

/// Phase 4 (`kGAINTRANSITION`, 0x39edcc): ask the state to gain focus (passing the first-time
/// bit), promote to mode 3 when it reports done, clear first-time, update its screens and move
/// to the next node.
fn phase_open_wait(c: &mut Cpu, st: &mut ProcessState) -> R<()> {
    let node = st.node;
    let node_low = node as u32;
    let first_time = (rd32(c, node_low.wrapping_add(UI_STATE_FLAGS)) >> 4) & 1;
    let done = vcall_state(c, node, SLOT_ON_GAIN_TRANSITION, &[first_time as u64])?;
    if done != 0 {
        let flags = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS));
        wr32(
            c,
            node_low.wrapping_add(UI_STATE_FLAGS),
            with_mode(flags, MODE_GAIN_FOCUS),
        );
    }
    let flags = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS)) & !STATE_FIRST_TIME;
    wr32(c, node_low.wrapping_add(UI_STATE_FLAGS), flags);
    update_screens(c, node)?;
    st.node = st.next;
    Ok(())
}

/// Phase 7 (`kLOSEFOCUS`, 0x39eee4): lose focus/destroy the screen, mark mode 8 disabled,
/// unlink and delete a pending-delete state, step the parent popup count and notify the parent,
/// then restart a pending state when nothing is active any more.
fn phase_lose_focus(c: &mut Cpu, st: &mut ProcessState) -> R<()> {
    let node = st.node;
    let node_low = node as u32;
    let mut handled: u64 = 0;
    st.closed = 1;

    vcall_state(c, node, SLOT_ON_LOSE_FOCUS, &[0])?;
    vcall_state(c, node, SLOT_ON_DESTROY_SCREEN, &[])?;

    let flags = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS));
    let new_flags = with_mode(flags, MODE_NO_FOCUS) & !STATE_ENABLED;
    wr32(c, node_low.wrapping_add(UI_STATE_FLAGS), new_flags);
    if (new_flags & STATE_PENDING_DELETE) != 0 {
        call_args(c, UI_LIST_NODE_UNLINK, &[node])?;
    }

    let flags = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS));
    let pinned = (flags & STATE_POPUP) != 0;
    let push_check = (flags & STATE_PUSH_CHECK) != 0;
    if pinned {
        let parent = c.lw(node_low.wrapping_add(UI_STATE_PARENT));
        st.closed = 0;
        if !push_check {
            handled = call_args(c, UI_STATE_MGR_HAS_STATE_IN_PHASE, &[st.mgr, 1])?;
        }
        if handled == 0 {
            let f = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS)) | STATE_PENDING_DELETE;
            wr32(c, node_low.wrapping_add(UI_STATE_FLAGS), f);
            if parent != 0 {
                let parent_low = parent as u32;
                let pf = rd32(c, parent_low.wrapping_add(UI_STATE_FLAGS));
                if (pf & STATE_HAS_POPUP_MASK) != 0 {
                    let count = ((pf >> 1) & 3).wrapping_sub(1) & 3;
                    let nf = (pf & !STATE_HAS_POPUP_MASK) | (count << 1);
                    wr32(c, parent_low.wrapping_add(UI_STATE_FLAGS), nf);
                }
                let pf = rd32(c, parent_low.wrapping_add(UI_STATE_FLAGS));
                let parent_vt = c.lw(parent_low.wrapping_add(UI_STATE_VTABLE));
                let has = pf & STATE_HAS_POPUP_MASK;
                let enabled_bit = if has == 0 { STATE_ENABLED } else { 0 };
                let nf = (pf & !STATE_ENABLED) | enabled_bit;
                wr32(c, parent_low.wrapping_add(UI_STATE_FLAGS), nf);
                vcall_vt(c, parent, parent_vt, SLOT_ON_POPUP_EVENT, &[node, 0x16])?;
            }
        } else if parent != 0 {
            call_args(
                c,
                UI_STATE_MGR_SET_PARENT_CHAIN_VISIBLE,
                &[st.mgr, parent, 0, 1],
            )?;
        }
    }

    if node != 0 {
        let f = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS));
        if (f & STATE_PENDING_DELETE) != 0 {
            call_args(c, UI_LIST_NODE_UNLINK, &[node])?;
            vcall_state(c, node, SLOT_DTOR, &[3])?;
        } else {
            wr32(c, node_low.wrapping_add(UI_STATE_FLAGS), f & !STATE_VISIBLE);
        }
    }

    if pinned && handled == 0 {
        return Ok(());
    }
    let active = call_args(c, UI_STATE_MGR_GET_ACTIVE_STATE, &[st.mgr])?;
    if active == 0 {
        let restarted = call_args(c, UI_STATE_MGR_RESTART_STATE_IN_PHASE, &[st.mgr, 1])?;
        if restarted == 0 {
            call_args(c, UI_STATE_MGR_RESTART_STATE_IN_PHASE, &[st.mgr, 8])?;
        }
    }
    Ok(())
}

fn process_states_run(
    c: &mut Cpu,
    frame: u32,
    mut st: ProcessState,
    mut skip_back_edge: bool,
) -> R<()> {
    loop {
        if !skip_back_edge {
            c.g[S0][0] = st.node;
            c.g[S2][0] = st.mgr;
            c.g[S6][0] = st.closed;
            c.g[S7][0] = st.opened;
            let sentinel = call_args(c, UI_LIST_NODE_IS_SENTINEL, &[st.node])?;
            if sentinel != 0 {
                return process_states_finish(c, frame, st.closed, st.opened);
            }
            let flags = c.lw((st.node as u32).wrapping_add(UI_STATE_FLAGS));
            st.flags = flags;
            c.g[V1][0] = flags;
            if event_due(c) {
                c.g[S0][0] = st.node;
                c.g[V1][0] = flags;
                c.g[S2][0] = st.mgr;
                c.g[S6][0] = st.closed;
                c.g[S7][0] = st.opened;
                if back_edge_unwinds(c, PROCESS_STATES_HEAD) {
                    return Err(Unwound);
                }
            }
        }
        skip_back_edge = false;

        let node = st.node;
        let node_low = node as u32;
        let next = c.lw(node_low.wrapping_add(UI_STATE_NEXT));
        st.next = next;
        c.g[S5][0] = next;

        let flags = st.flags as u32;
        if ((flags >> 5) & 1) != 0 {
            let mode = (flags >> STATE_MODE_SHIFT) & 0x3f;
            match mode {
                MODE_PENDING_CREATE => {
                    st.opened = 1;
                    vcall_state(c, node, SLOT_ON_CREATE_SCREEN, &[])?;
                    let f = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS));
                    wr32(
                        c,
                        node_low.wrapping_add(UI_STATE_FLAGS),
                        with_mode(f, MODE_GAIN_TRANSITION),
                    );
                    update_screens(c, node)?;
                    let popup = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS)) & STATE_POPUP;
                    if popup != 0 {
                        let parent = c.lw(node_low.wrapping_add(UI_STATE_PARENT));
                        if parent != 0 {
                            call_args(
                                c,
                                UI_STATE_MGR_SET_PARENT_CHAIN_VISIBLE,
                                &[st.mgr, parent, 1, 1],
                            )?;
                            let parent_vt = c.lw((parent as u32).wrapping_add(UI_STATE_VTABLE));
                            vcall_vt(c, parent, parent_vt, SLOT_ON_POPUP_EVENT, &[node, 0x15])?;
                        }
                    }
                    phase_open_wait(c, &mut st)?;
                    continue;
                }
                MODE_GAIN_FOCUS => {
                    if ((flags >> 4) & 1) != 0 {
                        vcall_state(c, node, SLOT_ON_GAIN_TRANSITION, &[1])?;
                        let f = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS)) & !STATE_FIRST_TIME;
                        wr32(c, node_low.wrapping_add(UI_STATE_FLAGS), f);
                    }
                    vcall_state(c, node, SLOT_ON_GAIN_FOCUS, &[0])?;
                    let f = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS));
                    wr32(
                        c,
                        node_low.wrapping_add(UI_STATE_FLAGS),
                        with_mode(f, MODE_UPDATE),
                    );
                    update_screens(c, node)?;
                    st.node = st.next;
                    continue;
                }
                MODE_GAIN_TRANSITION => {
                    phase_open_wait(c, &mut st)?;
                    continue;
                }
                MODE_UPDATE => {
                    vcall_state(c, node, SLOT_ON_UPDATE, &[])?;
                    update_screens(c, node)?;
                    st.node = st.next;
                    continue;
                }
                MODE_LOSE_TRANSITION => {
                    let done = vcall_state(c, node, SLOT_ON_LOSE_TRANSITION, &[])?;
                    if done != 0 {
                        let f = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS));
                        wr32(
                            c,
                            node_low.wrapping_add(UI_STATE_FLAGS),
                            with_mode(f, MODE_LOSE_FOCUS),
                        );
                    }
                    let f = rd32(c, node_low.wrapping_add(UI_STATE_FLAGS)) | STATE_FIRST_TIME;
                    wr32(c, node_low.wrapping_add(UI_STATE_FLAGS), f);
                    update_screens(c, node)?;
                    st.node = st.next;
                    continue;
                }
                MODE_LOSE_FOCUS => {
                    phase_lose_focus(c, &mut st)?;
                    st.node = st.next;
                    continue;
                }
                _ => {}
            }
        }
        st.node = st.next;
    }
}

/// `int UIStateMgr_ProcessStates(UIStateMgr* mgr)` (0x39ecb0): step each enabled state of the
/// manager's stack list through the open/close state machine (modes 2..7), updating screens and
/// showing/hiding/restarting parents, and return `!opened` when a state finished closing else 0.
pub fn ui_state_mgr_process_states(c: &mut Cpu, this: u64) -> R<()> {
    let frame = (c.g[SP][0] as u32).wrapping_sub(PROCESS_STATES_FRAME);
    c.g[SP][0] = sx(frame);
    c.sq(S2, frame.wrapping_add(PROCESS_STATES_SAVED_S2));
    c.g[S2][0] = this;
    c.sq(S0, frame.wrapping_add(PROCESS_STATES_SAVED_S0));
    c.sq(S6, frame.wrapping_add(PROCESS_STATES_SAVED_S6));
    c.g[S6][0] = 0;
    c.sq(S7, frame.wrapping_add(PROCESS_STATES_SAVED_S7));
    c.g[S7][0] = 0;
    c.sq(S1, frame.wrapping_add(PROCESS_STATES_SAVED_S1));
    c.sq(S3, frame.wrapping_add(PROCESS_STATES_SAVED_S3));
    c.sq(S4, frame.wrapping_add(PROCESS_STATES_SAVED_S4));
    c.sq(S5, frame.wrapping_add(PROCESS_STATES_SAVED_S5));
    let ra = c.g[RA][0];
    c.sd(frame, ra);

    let first = call_args(c, UI_LIST_FIRST, &[this])?;
    c.g[S0][0] = first;
    if first == 0 {
        return process_states_finish(c, frame, 0, 0);
    }
    let st = ProcessState {
        mgr: this,
        node: first,
        next: 0,
        flags: 0,
        closed: 0,
        opened: 0,
    };
    process_states_run(c, frame, st, false)
}

fn process_states_resume(c: &mut Cpu) -> R<()> {
    let frame = c.g[SP][0] as u32;
    let st = ProcessState {
        mgr: c.g[S2][0],
        node: c.g[S0][0],
        next: 0,
        flags: c.g[V1][0],
        closed: c.g[S6][0],
        opened: c.g[S7][0],
    };
    process_states_run(c, frame, st, true)
}

// --- UIStateMgr_RenderStub (0x0039eca8). -------------------------------------------------------

/// `void UIStateMgr_RenderStub(void)` (0x39eca8): an empty render hook that only returns to
/// `ra`.
pub fn uistatemgr_render_stub(c: &mut Cpu) {
    crate::abi::ret(c);
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ui_state_mgr_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_state_mgr_dtor(c, arg64(c, 0), arg64(c, 1));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ui_state_mgr_close_top_states(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_state_mgr_close_top_states(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_state_mgr_process_states(c: &mut Cpu) {
    match c.pc {
        PROCESS_STATES_ENTRY => {
            let _ = ui_state_mgr_process_states(c, arg64(c, 0));
        }
        PROCESS_STATES_HEAD => {
            let _ = process_states_resume(c);
        }
        pc => c.jump_out(pc, PROCESS_STATES_ENTRY, PROCESS_STATES_END),
    }
}

fn a_uistatemgr_render_stub(c: &mut Cpu) {
    uistatemgr_render_stub(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_e9d8, a_ui_state_mgr_dtor, "UIStateMgr_dtor"),
    (
        0x0039_f190,
        a_ui_state_mgr_close_top_states,
        "UIStateMgr_CloseTopStates",
    ),
    (
        0x0039_ecb0,
        a_ui_state_mgr_process_states,
        "UIStateMgr_ProcessStates",
    ),
    (
        0x0039_eca8,
        a_uistatemgr_render_stub,
        "UIStateMgr_RenderStub",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map, FAKE};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uistate`).
    const GATE: u32 = DATA + 0x40a0;
    const MAGIC: u32 = 0x5e28_000d;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const BASE: u32 = DATA + 0x174_0000;
    const LIST_NODE_NEXT: u32 = 0x04;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;
    const CFG_FIRST: u32 = CFG;
    const CFG_SENTINEL: u32 = CFG + 0x08;
    const CFG_HAS_STATE: u32 = CFG + 0x10;
    const CFG_ACTIVE: u32 = CFG + 0x18;
    const CFG_RESTART1: u32 = CFG + 0x20;
    const CFG_RESTART8: u32 = CFG + 0x28;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, salt: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt as u64, 0);
        c.pc = entry;
        r
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! pair_res {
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

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_destroy_all(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_destroy_all),
                ssx3_ee::s13::f_0039f8c8__generated,
            );
        }
        answer(c, 0x1111_0000_0000_39f8);
    }

    fn fake_list_delete_all(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_list_delete_all),
                ssx3_ee::s13::f_00397948__generated,
            );
        }
        answer(c, 0x2222_0000_0000_7948);
    }

    fn fake_list_node_dtor_body(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_list_node_dtor_body),
                ssx3_ee::s13::f_003a4868__generated,
            );
        }
        answer(c, 0x3333_0000_0000_4868);
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_builtin_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        answer(c, 0x4444_0000_0000_7e50);
    }

    fn fake_list_first(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_list_first),
                ssx3_ee::s13::f_00397840__generated,
            );
        }
        let value = c.bus.read64(CFG_FIRST);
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

    fn fake_list_unlink(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_list_unlink),
                ssx3_ee::s13::f_00397740__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_update_screens(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_screens),
                ssx3_ee::s13::f_0039e868__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_set_parent_chain(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_parent_chain),
                ssx3_ee::s13::f_0039f7b8__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_has_state_in_phase(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_has_state_in_phase),
                ssx3_ee::s13::f_0039eb60__generated,
            );
        }
        let value = c.bus.read64(CFG_HAS_STATE);
        answer(c, value);
    }

    fn fake_get_active_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_active_state),
                ssx3_ee::s13::f_0039fa88__generated,
            );
        }
        let value = c.bus.read64(CFG_ACTIVE);
        answer(c, value);
    }

    fn fake_restart_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_restart_state),
                ssx3_ee::s13::f_0039ea90__generated,
            );
        }
        let phase = c.g[A1][0] as u32;
        let v = if phase == 1 {
            c.bus.read64(CFG_RESTART1)
        } else {
            c.bus.read64(CFG_RESTART8)
        };
        answer(c, v);
    }

    fn install_dtor_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039F8C8),
                fake_destroy_all,
                prev_cell(fake_destroy_all),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397948),
                fake_list_delete_all,
                prev_cell(fake_list_delete_all),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A4868),
                fake_list_node_dtor_body,
                prev_cell(fake_list_node_dtor_body),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
        });
    }

    fn install_process_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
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
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397740),
                fake_list_unlink,
                prev_cell(fake_list_unlink),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039E868),
                fake_update_screens,
                prev_cell(fake_update_screens),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039F7B8),
                fake_set_parent_chain,
                prev_cell(fake_set_parent_chain),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039EB60),
                fake_has_state_in_phase,
                prev_cell(fake_has_state_in_phase),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FA88),
                fake_get_active_state,
                prev_cell(fake_get_active_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039EA90),
                fake_restart_state,
                prev_cell(fake_restart_state),
            );
        });
    }

    /// Controlled answers for the synthetic vtable targets `FAKE + 0x10 * i`: the 64-bit word
    /// at `CFG + 0x40 + 8 * i`.
    fn forced_virtual(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let target = r[0] as u32;
        if !(FAKE..FAKE + 0x100).contains(&target) || (target - FAKE) % 0x10 != 0 {
            return fakes::kernel_map(c, r);
        }
        let index = (target - FAKE) / 0x10;
        let ans = c.bus.read64(CFG + 0x40 + 8 * index);
        Map::AsWith(*r, ans)
    }

    // --- UIStateMgr_dtor. ---------------------------------------------------------------------
    // Branches reached: flags bit 0 clear (no delete) and set (builtin delete); every vtable
    // install (explicit/main list, end and start node words) before its destructor call; whole
    // incoming `this` forwarded to DestroyAll, main DeleteAll, main dtorBody and delete while
    // the list/node addresses are sign-extended low+offset; high garbage in flags ignored.

    pair_res!(
        old_dtor,
        new_dtor,
        ssx3_ee::s13::f_0039e9d8__generated,
        a_ui_state_mgr_dtor
    );

    #[test]
    fn ui_state_mgr_dtor_boundary() {
        fakes::boundary(old_dtor, new_dtor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0039_e9d8, 0x39e9d8);
            put32(c, GATE, MAGIC);
            let this = BASE + 0x1000;
            fill(c, &mut r, this, 0x40 / 4);
            let hi = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => 0x8000_0000_0000_0000u64,
            };
            let low = ((r.next_u32() as u64) & !1) | (seed as u64 & 1);
            let flags = ((r.next_u32() as u64) << 32) | low;
            c.g[A0][0] = hi | this as u64;
            c.g[A1][0] = flags;
            install_dtor_fakes();
        });
    }

    // --- UIStateMgr_CloseTopStates. -----------------------------------------------------------
    // Branches reached: count <= 0/negative high word (skip loop, return first node); empty list
    // (first sentinel self-linked returns 0); null node inside the loop; node chains of 1..4
    // where the count stops before, at and past the last node; mask rewrite on flags with high
    // bits and varied mode bits; event head checked (not due at 60 Hz); high incoming pointer
    // bits forwarded whole to UIList_First.

    pair_res!(
        old_close_top,
        new_close_top,
        ssx3_ee::s13::f_0039f190__generated,
        a_ui_state_mgr_close_top_states
    );

    #[test]
    fn ui_state_mgr_close_top_states_boundary() {
        fakes::boundary(old_close_top, new_close_top, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0039_f190, 0x39f190);
            let list = BASE + 0x1000;
            let n0 = BASE + 0x1400;
            let n1 = BASE + 0x1440;
            let n2 = BASE + 0x1480;
            let n3 = BASE + 0x14c0;
            let sentinel = BASE + 0x1500;
            fill(c, &mut r, list, 0x10 / 4);
            for &n in &[n0, n1, n2, n3, sentinel] {
                fill(c, &mut r, n, 0x40 / 4);
            }
            let link = |c: &mut Cpu, nodes: &[u32], end: u32| {
                for (i, &n) in nodes.iter().enumerate() {
                    let next = if i + 1 < nodes.len() {
                        nodes[i + 1]
                    } else {
                        end
                    };
                    put32(c, n + LIST_NODE_NEXT, next);
                }
            };
            let count: u64 = match seed % 8 {
                0 => {
                    put32(c, list + LIST_NODE_NEXT, sentinel);
                    put32(c, sentinel + LIST_NODE_NEXT, sentinel);
                    1 + ((seed / 8) % 3) as u64
                }
                1 => {
                    put32(c, list + LIST_NODE_NEXT, sentinel);
                    put32(c, sentinel + LIST_NODE_NEXT, sentinel);
                    0
                }
                2 => {
                    link(c, &[n0, n1, n2, n3], 0);
                    put32(c, list + LIST_NODE_NEXT, n0);
                    if (seed / 8) % 2 == 0 {
                        0
                    } else {
                        0xffff_ffff_8000_0000
                    }
                }
                3 => {
                    link(c, &[n0, n1, n2, n3], 0);
                    put32(c, list + LIST_NODE_NEXT, n0);
                    1 + ((seed / 8) % 3) as u64
                }
                4 => {
                    link(c, &[n0, n1, n2, n3], 0);
                    put32(c, list + LIST_NODE_NEXT, n0);
                    4 + ((seed / 8) % 2) as u64
                }
                5 => {
                    link(c, &[n0], 0);
                    put32(c, list + LIST_NODE_NEXT, n0);
                    1
                }
                6 => {
                    link(c, &[n0], 0);
                    put32(c, list + LIST_NODE_NEXT, n0);
                    if (seed / 8) % 2 == 0 {
                        0x0000_0001_0000_0002
                    } else {
                        0x0000_0000_8000_0000
                    }
                }
                _ => {
                    link(c, &[n0, n1], 0);
                    put32(c, list + LIST_NODE_NEXT, n0);
                    0x0000_0001_0000_0002
                }
            };
            for (i, &n) in [n0, n1, n2, n3].iter().enumerate() {
                let f = match (seed + i as u32) % 6 {
                    0 => 0xffff_ffff,
                    1 => 0x0000_3f00,
                    2 => 0x0000_0080,
                    3 => 0x1234_5678,
                    _ => r.next_u32(),
                };
                put32(c, n + UI_STATE_FLAGS, f);
            }
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else if seed % 5 == 0 {
                0xffff_ffff_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | list as u64;
            c.g[A1][0] = count;
        });
    }

    // --- UIStateMgr_ProcessStates. ------------------------------------------------------------
    // Branches reached: empty list; sentinel-only list; disabled state (bit 5 clear); modes
    // 0/1/8 (no dispatch); mode 2 with the popup bit clear/set, parent null/present, parent
    // notification and fall-through into mode 4; on-gain-transition zero and whole-high-word
    // nonzero; mode 3 first-time clear/set; mode 4 direct zero/nonzero; mode 5 update; mode 6
    // lose-transition zero/high-word nonzero; mode 7 lose-focus/destroy-screen, pending-delete
    // initial set and set by the pinned path, unlink/dtor, parent popup count 0 and 2/4, parent
    // notification, handled via push-check bit and via HasStateInPhase zero/high-word nonzero,
    // parent chain visible hide/show, whole-high-word GetActiveState/RestartStateInPhase answers,
    // restart phase 1 and 8, pinned path skipping active checks, and result values 0/1 for opened
    // and closed combinations. Not reached at 60 Hz: the event back-edge unwind and non-entry
    // resume at 0x0039_ed00.

    pair_res!(
        old_process_states,
        new_process_states,
        ssx3_ee::s13::f_0039ecb0__generated,
        a_ui_state_mgr_process_states
    );

    const NODE0: u32 = BASE + 0x1000;
    const NODE1: u32 = BASE + 0x1040;
    const SENTINEL: u32 = BASE + 0x1400;
    const PARENT: u32 = BASE + 0x1800;
    const NODE_VT: u32 = BASE + 0x2000;
    const PARENT_VT: u32 = BASE + 0x2400;

    fn slot_target(off: u32) -> u32 {
        match off {
            SLOT_ON_CREATE_SCREEN => FAKE,
            SLOT_ON_GAIN_TRANSITION => FAKE + 0x10,
            SLOT_ON_GAIN_FOCUS => FAKE + 0x20,
            SLOT_ON_UPDATE => FAKE + 0x30,
            SLOT_ON_LOSE_TRANSITION => FAKE + 0x40,
            SLOT_ON_LOSE_FOCUS => FAKE + 0x50,
            SLOT_ON_DESTROY_SCREEN => FAKE + 0x60,
            SLOT_DTOR => FAKE + 0x70,
            _ => FAKE + 0x80,
        }
    }

    fn arm_vtable(c: &mut Cpu, vt: u32, seed: u32, salt: u32) {
        let offsets = [
            SLOT_DTOR,
            SLOT_ON_CREATE_SCREEN,
            SLOT_ON_DESTROY_SCREEN,
            SLOT_ON_GAIN_FOCUS,
            SLOT_ON_GAIN_TRANSITION,
            SLOT_ON_LOSE_TRANSITION,
            SLOT_ON_LOSE_FOCUS,
            SLOT_ON_UPDATE,
            SLOT_ON_POPUP_EVENT,
        ];
        for (i, off) in offsets.into_iter().enumerate() {
            let delta: i16 = match (seed as usize + salt as usize + i) % 5 {
                0 => 0,
                1 => 4,
                2 => -4,
                3 => 16,
                _ => -16,
            };
            put16(c, vt + off, delta as u16);
            put32(c, vt + off + 4, slot_target(off));
        }
    }

    fn state_flags(
        r: &mut Rng,
        mode: u32,
        enabled: bool,
        popup: bool,
        first: bool,
        pending: bool,
        push_check: bool,
    ) -> u32 {
        let mut w = r.next_u32();
        w &= !(STATE_MODE_MASK
            | STATE_POPUP
            | STATE_FIRST_TIME
            | STATE_PENDING_DELETE
            | STATE_PUSH_CHECK
            | STATE_ENABLED);
        w |= (mode & 0x3f) << STATE_MODE_SHIFT;
        if enabled {
            w |= STATE_ENABLED;
        }
        if popup {
            w |= STATE_POPUP;
        }
        if first {
            w |= STATE_FIRST_TIME;
        }
        if pending {
            w |= STATE_PENDING_DELETE;
        }
        if push_check {
            w |= STATE_PUSH_CHECK;
        }
        w
    }

    fn set_node(c: &mut Cpu, at: u32, next: u32, flags: u32, parent: u32, vt: u32) {
        put32(c, at + UI_STATE_NEXT, next);
        put32(c, at + UI_STATE_VTABLE, vt);
        put32(c, at + UI_STATE_FLAGS, flags);
        put32(c, at + UI_STATE_PARENT, parent);
    }

    fn parent_flags(r: &mut Rng, has_popup: u32) -> u32 {
        let w = r.next_u32();
        (w & !STATE_HAS_POPUP_MASK) | ((has_popup & 3) << 1)
    }

    fn force_slot(c: &mut Cpu, slot_index: u32, v: u64) {
        put64(c, CFG + 0x40 + 8 * slot_index, v);
    }

    #[test]
    fn ui_state_mgr_process_states_boundary() {
        fakes::boundary_mapped(
            old_process_states,
            new_process_states,
            56,
            &|c, seed| {
                let mut r = prepare(c, seed, PROCESS_STATES_ENTRY, 0x39ecb0);
                put32(c, GATE, MAGIC);
                install_process_fakes();
                crate::difftest::put_words(
                    c,
                    0x0049_3fc0,
                    &[
                        0x0039_ed4c,
                        0x0039_ee14,
                        0x0039_edc8,
                        0x0039_ee78,
                        0x0039_ee9c,
                        0x0039_eee4,
                    ],
                );
                for i in 0..(0x100u32 / 4) {
                    put32(c, CFG + 4 * i, 0);
                }
                fill(c, &mut r, NODE0, 0x0c0 / 4);
                fill(c, &mut r, SENTINEL, 0x10 / 4);
                fill(c, &mut r, PARENT, 0x40 / 4);
                fill(c, &mut r, NODE_VT, 0x100 / 4);
                fill(c, &mut r, PARENT_VT, 0x100 / 4);
                arm_vtable(c, NODE_VT, seed, 0);
                arm_vtable(c, PARENT_VT, seed, 7);
                put32(c, CFG_SENTINEL, SENTINEL);
                put32(c, PARENT + UI_STATE_VTABLE, PARENT_VT);

                let hi_first = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64
                } else if seed % 7 == 0 {
                    0xffff_ffff_0000_0000u64
                } else {
                    0
                };
                let case = seed % 28;
                let second = ((seed / 28) % 2) == 1;
                match case {
                    0 => {}
                    1 => put64(c, CFG_FIRST, hi_first | SENTINEL as u64),
                    2 => {
                        let f = state_flags(&mut r, MODE_UPDATE, false, false, false, false, false);
                        set_node(c, NODE0, SENTINEL, f, 0, NODE_VT);
                        put64(c, CFG_FIRST, hi_first | NODE0 as u64);
                    }
                    3 | 4 | 5 => {
                        let mode = match case {
                            3 => 0,
                            4 => 1,
                            _ => 8,
                        };
                        let f = state_flags(&mut r, mode, true, false, false, false, false);
                        set_node(c, NODE0, SENTINEL, f, 0, NODE_VT);
                        put64(c, CFG_FIRST, hi_first | NODE0 as u64);
                    }
                    6 | 7 => {
                        let f = state_flags(
                            &mut r,
                            MODE_PENDING_CREATE,
                            true,
                            false,
                            second,
                            false,
                            false,
                        );
                        set_node(c, NODE0, SENTINEL, f, 0, NODE_VT);
                        put64(c, CFG_FIRST, hi_first | NODE0 as u64);
                        if case == 7 {
                            force_slot(c, 1, 0x0000_0001_0000_0000);
                        }
                    }
                    8 | 9 => {
                        let f = state_flags(
                            &mut r,
                            MODE_PENDING_CREATE,
                            true,
                            true,
                            second,
                            false,
                            false,
                        );
                        let parent = if case == 9 { PARENT } else { 0 };
                        if case == 9 {
                            put32(
                                c,
                                PARENT + UI_STATE_FLAGS,
                                parent_flags(&mut r, if second { 2 } else { 0 }),
                            );
                        }
                        set_node(c, NODE0, SENTINEL, f, parent, NODE_VT);
                        put64(c, CFG_FIRST, hi_first | NODE0 as u64);
                    }
                    10 | 11 => {
                        let f = state_flags(
                            &mut r,
                            MODE_GAIN_FOCUS,
                            true,
                            false,
                            case == 11,
                            false,
                            false,
                        );
                        set_node(c, NODE0, SENTINEL, f, 0, NODE_VT);
                        put64(c, CFG_FIRST, hi_first | NODE0 as u64);
                        if case == 11 {
                            force_slot(c, 1, 0xffff_ffff_ffff_ffff);
                        }
                    }
                    12 | 13 => {
                        let f = state_flags(
                            &mut r,
                            MODE_GAIN_TRANSITION,
                            true,
                            false,
                            second,
                            false,
                            false,
                        );
                        set_node(c, NODE0, SENTINEL, f, 0, NODE_VT);
                        put64(c, CFG_FIRST, hi_first | NODE0 as u64);
                        if case == 13 {
                            force_slot(c, 1, 0x0000_0002_0000_0000);
                        }
                    }
                    14 => {
                        let f = state_flags(&mut r, MODE_UPDATE, true, false, false, false, false);
                        set_node(c, NODE0, SENTINEL, f, 0, NODE_VT);
                        put64(c, CFG_FIRST, hi_first | NODE0 as u64);
                    }
                    15 | 16 => {
                        let f = state_flags(
                            &mut r,
                            MODE_LOSE_TRANSITION,
                            true,
                            false,
                            second,
                            false,
                            false,
                        );
                        set_node(c, NODE0, SENTINEL, f, 0, NODE_VT);
                        put64(c, CFG_FIRST, hi_first | NODE0 as u64);
                        if case == 16 {
                            force_slot(c, 4, 0x0000_0001_0000_0000);
                        }
                    }
                    17..=20 => {
                        let pending = case == 20;
                        let f = state_flags(
                            &mut r,
                            MODE_LOSE_FOCUS,
                            true,
                            false,
                            second,
                            pending,
                            false,
                        );
                        set_node(c, NODE0, SENTINEL, f, PARENT, NODE_VT);
                        put64(c, CFG_FIRST, hi_first | NODE0 as u64);
                        match case {
                            17 => put64(c, CFG_ACTIVE, 0x1234_5678),
                            18 => {
                                put64(c, CFG_RESTART1, 0x0000_0001_0000_0000);
                            }
                            19 => {
                                put64(c, CFG_RESTART8, 0x55);
                            }
                            _ => {}
                        }
                    }
                    21..=25 => {
                        let (popup, push_check, parent, has_state, active, restart1, parent_popup) =
                            match case {
                                21 => (true, true, 0, 0xdead, 0xdead, 0, 0),
                                22 => (true, false, PARENT, 0, 0, 0, 0),
                                23 => (true, false, PARENT, 0, 0, 0, if second { 4 } else { 2 }),
                                24 => (true, false, PARENT, 0x0000_0001_0000_0000, 0, 1, 0),
                                _ => (true, false, 0, 1, 0x0000_0001_0000_0000, 0, 0),
                            };
                        let f = state_flags(
                            &mut r,
                            MODE_LOSE_FOCUS,
                            true,
                            popup,
                            second,
                            false,
                            push_check,
                        );
                        set_node(c, NODE0, SENTINEL, f, parent, NODE_VT);
                        put64(c, CFG_FIRST, hi_first | NODE0 as u64);
                        put64(c, CFG_HAS_STATE, has_state);
                        put64(c, CFG_ACTIVE, active);
                        put64(c, CFG_RESTART1, restart1);
                        if parent != 0 {
                            put32(
                                c,
                                PARENT + UI_STATE_FLAGS,
                                parent_flags(&mut r, parent_popup),
                            );
                        }
                    }
                    _ => {
                        let f0 = if case == 26 {
                            state_flags(
                                &mut r,
                                MODE_PENDING_CREATE,
                                true,
                                false,
                                second,
                                false,
                                false,
                            )
                        } else {
                            state_flags(&mut r, MODE_UPDATE, true, false, false, false, false)
                        };
                        let f1 =
                            state_flags(&mut r, MODE_LOSE_FOCUS, true, false, second, false, false);
                        set_node(c, NODE0, NODE1, f0, 0, NODE_VT);
                        set_node(c, NODE1, SENTINEL, f1, PARENT, NODE_VT);
                        put32(c, PARENT + UI_STATE_FLAGS, parent_flags(&mut r, 0));
                        put64(c, CFG_FIRST, hi_first | NODE0 as u64);
                        put64(c, CFG_ACTIVE, 0x1234_5678);
                    }
                }

                let hi_mgr = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi_mgr | (BASE + 0x3000) as u64;
            },
            forced_virtual,
            &[],
        );
    }

    // --- UIStateMgr_RenderStub. ---------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with kernel_map). No branches; high bits in `ra` are
    // truncated to pc as the generated body does.

    pair_res!(
        old_render_stub,
        new_render_stub,
        ssx3_ee::s13::f_0039eca8__generated,
        a_uistatemgr_render_stub
    );

    #[test]
    fn uistatemgr_render_stub_boundary() {
        fakes::boundary_mapped(
            old_render_stub,
            new_render_stub,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_eca8, 0x39eca8);
                let hi = (r.next_u32() as u64) << 32;
                c.g[RA][0] = hi | (0x0040_0000u32.wrapping_add(8 * seed)) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
