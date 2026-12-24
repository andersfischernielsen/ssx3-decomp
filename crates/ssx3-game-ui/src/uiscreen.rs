//! `uiscreen` (user interface): screen lifetime, screen-script threads and their
//! keyframe commands, the scroll-bar helpers, and UI-object animation setters.
//!
//! Guest objects keep their real layout and addresses; fields are reached through
//! the named offsets below. Calls into code that is still register-level stay
//! whole-register calls by address, so the call logs match the generated bodies
//! (same-unit calls included). Floats in `cUIScroll_Render` use `FpuF32` addition
//! (the PS2 `add.s`). Not reproduced on purpose: cycle charges, guest stack frames
//! and callee-saved register spills, and argument-register leftovers where a callee
//! does not take them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const UI_LIST_DELETE_ALL: u32 = 0x0039_7948;
const UI_LIST_FIRST: u32 = 0x0039_7840;
const UI_LIST_NODE_IS_SENTINEL: u32 = 0x0039_7718;
const UI_LIST_NODE_UNLINK: u32 = 0x0039_7740;
const UI_LIST_PUSH_BACK: u32 = 0x0039_7910;
const UI_LIST_NODE_DTOR_BODY: u32 = 0x003a_4868;
const UI_OBJECT_DTOR: u32 = 0x0039_fc48;
const UI_OBJECT_LOAD: u32 = 0x0039_fe00;
const UI_OBJECT_SET_ANIM: u32 = 0x0039_fcc8;
const UI_OBJECT_CLEAR_ANIM: u32 = 0x0039_fd38;
const EAC_GET_UNPACKED_SIZE: u32 = 0x003b_4818;
const EAC_UNPACK: u32 = 0x003b_47f8;
const UI_SCREEN_START_THREAD: u32 = 0x0039_c870;
const UI_SCREEN_FIND_OBJECT: u32 = 0x0039_d860;
const UI_SCREEN_FIND_KEYFRAME: u32 = 0x0039_c728;
const UI_SCREEN_GET_PRIMARY_THREAD: u32 = 0x0039_c7c0;
const UI_SCREEN_RUN_THREAD_FRAME: u32 = 0x0039_c978;
const UI_ANIM_SET_CREATE_ANIM: u32 = 0x0039_7140;
const UI_ANIM_SET_PLAY_MODE: u32 = 0x0039_7468;
const C_UI_GROUP_SET_FOCUS: u32 = 0x0039_8638;
const C_UI_GROUP_UPDATE_ANIM: u32 = 0x0039_8910;

const CMD_STOP_THREAD: u32 = 0x0039_cbc8;
const CMD_GOTO_LABEL: u32 = 0x0039_cbe0;
const CMD_START_THREAD: u32 = 0x0039_cc38;
const CMD_PLAY_ANIM: u32 = 0x0039_cca8;
const CMD_SET_OBJECT_PARAM: u32 = 0x0039_cd30;
const CMD_THREAD_NOP_A: u32 = 0x0039_cd90;
const CMD_SEND_EVENT: u32 = 0x0039_cda0;
const CMD_THREAD_NOP_B: u32 = 0x0039_cd98;
const CMD_THREAD_NOP_C: u32 = 0x0039_ce90;
const CMD_END_TRANSITION_OUT: u32 = 0x0039_ce98;
const CMD_END_TRANSITION_IN: u32 = 0x0039_ce20;
const CMD_BEGIN_TRANSITION_OUT: u32 = 0x0039_ce48;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Constant vtables the destructor stores while tearing the screen down.
const UI_SCREEN_VTABLE: u32 = 0x0049_4670;
const UI_THREAD_LIST_END_VTABLE: u32 = 0x0049_4c98;
const UI_ROOT_OBJECT_VTABLE: u32 = 0x0049_49e8;
const UI_NODE_LIST_VTABLE: u32 = 0x0049_4cc0;
const UI_SCROLL_VTABLE: u32 = 0x0049_44c8;
const UI_SCREEN_OFF_VTABLE: u32 = 0x08;
const UI_SCREEN_OFF_CHILD_BLOCK: u32 = 0x0c;
const UI_SCREEN_OFF_DATA: u32 = 0x10;
const UI_SCREEN_OFF_ATTRIBUTES: u32 = 0x14;
const UI_SCREEN_OFF_THREADS: u32 = 0x18;
const UI_SCREEN_OFF_THREADS_START_VTABLE: u32 = 0x20;
const UI_SCREEN_OFF_THREADS_END_VTABLE: u32 = 0x2c;
const UI_SCREEN_OFF_THREADS_LIST_VTABLE: u32 = 0x30;
const UI_SCREEN_OFF_DATA_LIST_A: u32 = 0x34;
const UI_SCREEN_OFF_DATA_LIST_B: u32 = 0x38;
const UI_SCREEN_OFF_OBJECT_LIST: u32 = 0x3c;
const UI_SCREEN_OFF_ROOT_GROUP: u32 = 0x40;
const UI_SCREEN_OFF_ROOT_LIST_VTABLE: u32 = 0x48;
const UI_SCREEN_OFF_ROOT_LIST_START: u32 = 0xb4;
const UI_SCREEN_OFF_ROOT_LIST_END: u32 = 0xc0;
const UI_SCREEN_OFF_ROOT_LIST_START_VTABLE: u32 = 0xbc;
const UI_SCREEN_OFF_ROOT_LIST_END_VTABLE: u32 = 0xc8;
const UI_SCREEN_OFF_ROOT_LIST_END2_VTABLE: u32 = 0xcc;
const UI_SCREEN_OFF_CONTROLLER: u32 = 0xd0;
const UI_SCREEN_OFF_OBJECT_LIST_END: u32 = 0x24;

/// `cUIThread` / list-node fields.
const THREAD_OFF_CLEANUP: u32 = 0x08;
const THREAD_OFF_FRAME: u32 = 0x0c;
const THREAD_OFF_LAST_FRAME: u32 = 0x0e;
const THREAD_OFF_END_FRAME: u32 = 0x10;
const THREAD_OFF_SPEED: u32 = 0x12;
const THREAD_OFF_FLAGS: u32 = 0x13;
const NODE_OFF_NEXT: u32 = 0x04;
const NODE_OFF_FLAGS: u32 = 0x10;
const NODE_OFF_CLEANUP_VTABLE: u32 = 0x08;

/// Keyframe / frame-entry list fields.
const FRAME_LIST_COUNT: u32 = 0x0;
const FRAME_LIST_ENTRIES: u32 = 0x04;
const FRAME_ENTRY_STRIDE: u32 = 0x04;
const FRAME_ENTRY_FRAME: u32 = 0x08;
const FRAME_ENTRY_COUNT: u32 = 0x0a;
const FRAME_ENTRY_COMMANDS: u32 = 0x0c;
const COMMAND_STRIDE: u32 = 0x2;

/// Message / parameter fields.
const MSG_OFF_ANIM: u32 = 0x04;
const MSG_OFF_OBJECT: u32 = 0x08;
const MSG_OFF_MODE: u32 = 0x0c;
const MSG_OFF_PARAM: u32 = 0x08;
const MSG_OFF_VALUE: u32 = 0x0c;
const PARAM_OFF_FRAME: u32 = 0x08;

/// Vtable entry layout is `{ i16 delta; i16; u32 fn }` at a byte slot offset.
const VSLOT_FN_DELTA: u32 = 4;

/// `cUIScreen` keyframe loop back-edge head.
const KEYFRAME_LOOP_HEAD: u32 = 0x0039_c748;
const GOTO_LABEL_LOOP_HEAD: u32 = 0x0039_cbf8;
const START_THREAD_LOOP_HEAD: u32 = 0x0039_cc58;
const RUN_THREAD_FRAME_COMMAND_HEAD: u32 = 0x0039_ca18;
const PRIMARY_THREAD_WALK_HEAD: u32 = 0x0039_c7e8;
const UPDATE_ENTRY: u32 = 0x0039_d778;
const UPDATE_WALK_HEAD: u32 = 0x0039_d7b0;
const UPDATE_END: u32 = 0x0039_d85c;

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

/// A gcc 2.9x virtual call on the vtable pointer stored at `obj_full + vt_field`: call the
/// `{ i16 delta; i16; u32 fn }` entry at byte offset `slot` with `this = obj + delta` and the
/// given remaining argument lanes.
fn call_vslot(
    c: &mut Cpu,
    obj_full: u64,
    vt_field: u32,
    slot: u32,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let obj = obj_full as u32;
    let vt = c.lw(obj.wrapping_add(vt_field));
    let entry = (vt as u32).wrapping_add(slot);
    let delta = c.lh(entry) as u32;
    let target = c.lw(entry.wrapping_add(VSLOT_FN_DELTA)) as u32;
    let this = sx(obj.wrapping_add(delta));
    call_full(c, target, [this, a1, a2, a3, 0, 0, 0, 0])
}

// --- UIScreen_dtor (0x0039c558). ---------------------------------------------------------------

/// `void UIScreen_dtor(UIScreen* self, uint flags)` (0x39c558): free the screen's name/child
/// blocks, reset the embedded list vtables and destroy the root group, threads list and lists,
/// then delete the object when `flags & 1`.
pub fn ui_screen_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let this = self_full as u32;
    c.sw(
        this.wrapping_add(UI_SCREEN_OFF_VTABLE),
        UI_SCREEN_VTABLE as u64,
    );

    let child = c.lw(this.wrapping_add(UI_SCREEN_OFF_OBJECT_LIST));
    if child != 0 {
        call_full(c, EA_MEM_FREE, [child, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let block = c.lw(this.wrapping_add(UI_SCREEN_OFF_CHILD_BLOCK));
    if block != 0 && (c.lw(this.wrapping_add(UI_SCREEN_OFF_ATTRIBUTES)) & 2) != 0 {
        call_full(c, EA_MEM_FREE, [block, 0, 0, 0, 0, 0, 0, 0])?;
    }

    let threads_end = UI_THREAD_LIST_END_VTABLE as u64;
    let root_list = UI_ROOT_OBJECT_VTABLE as u64;
    let node_vt = UI_NODE_LIST_VTABLE as u64;
    let root_list_start = sx(this.wrapping_add(UI_SCREEN_OFF_ROOT_LIST_START));
    let root_group = sx(this.wrapping_add(UI_SCREEN_OFF_ROOT_GROUP));
    let threads = sx(this.wrapping_add(UI_SCREEN_OFF_THREADS));

    c.sw(
        this.wrapping_add(UI_SCREEN_OFF_ROOT_LIST_END2_VTABLE),
        threads_end,
    );
    c.sw(this.wrapping_add(UI_SCREEN_OFF_ROOT_LIST_VTABLE), root_list);
    call_full(
        c,
        UI_LIST_DELETE_ALL,
        [root_list_start, 0, 0, 0, 0, 0, 0, 0],
    )?;

    let root_end = sx(this.wrapping_add(UI_SCREEN_OFF_ROOT_LIST_END));
    c.sw(
        this.wrapping_add(UI_SCREEN_OFF_ROOT_LIST_END_VTABLE),
        node_vt,
    );
    call_full(c, UI_LIST_NODE_DTOR_BODY, [root_end, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(
        this.wrapping_add(UI_SCREEN_OFF_ROOT_LIST_START_VTABLE),
        node_vt,
    );
    call_full(
        c,
        UI_LIST_NODE_DTOR_BODY,
        [root_list_start, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(c, UI_OBJECT_DTOR, [root_group, 2, 0, 0, 0, 0, 0, 0])?;

    c.sw(
        this.wrapping_add(UI_SCREEN_OFF_THREADS_LIST_VTABLE),
        threads_end,
    );
    call_full(c, UI_LIST_DELETE_ALL, [threads, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(UI_SCREEN_OFF_THREADS_END_VTABLE), node_vt);
    call_full(
        c,
        UI_LIST_NODE_DTOR_BODY,
        [
            sx(this.wrapping_add(UI_SCREEN_OFF_OBJECT_LIST_END)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(
        this.wrapping_add(UI_SCREEN_OFF_THREADS_START_VTABLE),
        node_vt,
    );
    call_full(c, UI_LIST_NODE_DTOR_BODY, [threads, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(UI_SCREEN_OFF_VTABLE), node_vt);
    call_full(c, UI_LIST_NODE_DTOR_BODY, [self_full, 0, 0, 0, 0, 0, 0, 0])?;

    if (flags_full & 1) != 0 {
        call_full(c, BUILTIN_DELETE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- UIScreen_SetData (0x0039c688). ------------------------------------------------------------

/// `void UIScreen_SetData(UIScreen* self, void* data)` (0x39c688): unpack `data` into a new
/// buffer (or clear the unpacked flag when it has no unpacked size), store the data block and
/// derive the two list pointers from its `+4`/`+8` offsets.
pub fn ui_screen_set_data(c: &mut Cpu, self_full: u64, data_full: u64) -> R<()> {
    let this = self_full as u32;
    let size = call_full(c, EAC_GET_UNPACKED_SIZE, [data_full, 0, 0, 0, 0, 0, 0, 0])?;
    let block_full;
    if size != 0 {
        let new_block = call_full(
            c,
            OPERATOR_NEW_NAMED,
            [size, 0x0049_3e00, 0x100, 0, 0, 0, 0, 0],
        )?;
        c.sw(this.wrapping_add(UI_SCREEN_OFF_CHILD_BLOCK), new_block);
        block_full = new_block;
        call_full(c, EAC_UNPACK, [data_full, new_block, 0, 0, 0, 0, 0, 0])?;
        let flags = c.lw(this.wrapping_add(UI_SCREEN_OFF_ATTRIBUTES)) | 2;
        c.sw(this.wrapping_add(UI_SCREEN_OFF_ATTRIBUTES), flags);
    } else {
        block_full = data_full;
        let flags = c.lw(this.wrapping_add(UI_SCREEN_OFF_ATTRIBUTES)) & !2u64;
        c.sw(this.wrapping_add(UI_SCREEN_OFF_ATTRIBUTES), flags);
    }
    c.sw(this.wrapping_add(UI_SCREEN_OFF_DATA), block_full);
    let base = block_full as u32;
    let a = sx(base.wrapping_add(c.lw(base.wrapping_add(8)) as u32));
    c.sw(this.wrapping_add(UI_SCREEN_OFF_DATA_LIST_A), a);
    let b = sx(base.wrapping_add(c.lw(base.wrapping_add(4)) as u32));
    c.sw(this.wrapping_add(UI_SCREEN_OFF_DATA_LIST_B), b);
    Ok(())
}

// --- UIScreen_FindKeyframe (0x0039c728). -------------------------------------------------------

/// `UIKeyframe* UIScreen_FindKeyframe(UIScreen* s, unsigned short frame)` (0x39c728): walk the
/// variable-length keyframe list at `s + 0x34` until an entry's frame matches; null when the
/// list ends.
pub fn uiscreen_find_keyframe(c: &mut Cpu, screen_full: u64, frame_full: u64) -> R<u64> {
    let screen = screen_full as u32;
    let list_word = c.lw(screen.wrapping_add(UI_SCREEN_OFF_DATA_LIST_A));
    let list = list_word as u32;
    let want = frame_full & 0xffff;
    let count = c.lw(list.wrapping_add(FRAME_LIST_COUNT));
    let mut entry = sx(list.wrapping_add(FRAME_LIST_ENTRIES));
    if count != 0 {
        let mut index: u64 = 0;
        loop {
            let frame = c.lhu((entry as u32).wrapping_add(FRAME_ENTRY_FRAME));
            if frame == want {
                return Ok(entry);
            }
            let stride = c.lw((entry as u32).wrapping_add(FRAME_ENTRY_STRIDE));
            index = sx((index as u32).wrapping_add(1));
            let more = index < count;
            entry = sx((entry as u32).wrapping_add(stride as u32));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, KEYFRAME_LOOP_HEAD);
            }
        }
    }
    Ok(0)
}

// --- UIScreen_GetPrimaryThread (0x0039c7c0). ---------------------------------------------------

thread_local! {
    /// The original `s0` of an in-flight `UIScreen_GetPrimaryThread` (for resuming at the walk
    /// head after a loop-back event unwinds).
    static PRIMARY_SAVED_S0: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn primary_thread_walk(c: &mut Cpu, mut node: u64, mut check_sentinel: bool) -> R<u64> {
    loop {
        if check_sentinel {
            let sentinel = call_full(c, UI_LIST_NODE_IS_SENTINEL, [node, 0, 0, 0, 0, 0, 0, 0])?;
            if sentinel != 0 {
                return Ok(0);
            }
            if event_due(c) {
                c.g[S0][0] = node;
                if back_edge_unwinds(c, PRIMARY_THREAD_WALK_HEAD) {
                    return Err(Unwound);
                }
            }
        }
        check_sentinel = true;
        let word = c.lw((node as u32).wrapping_add(NODE_OFF_FLAGS));
        let hidden = (((word as u32) as i32 >> 25) & 1) != 0;
        if hidden {
            return Ok(node);
        }
        node = c.lw((node as u32).wrapping_add(NODE_OFF_NEXT));
    }
}

/// `UIThread* UIScreen_GetPrimaryThread(UIScreen* screen)` (0x39c7c0): walk the screen's thread
/// list and return the first non-sentinel node whose flags at `+0x10` have bit 25 set, else null.
pub fn ui_screen_get_primary_thread(c: &mut Cpu, screen_full: u64) -> R<u64> {
    let list = sx((screen_full as u32).wrapping_add(UI_SCREEN_OFF_THREADS));
    let first = call_full(c, UI_LIST_FIRST, [list, 0, 0, 0, 0, 0, 0, 0])?;
    if first == 0 {
        return Ok(0);
    }
    primary_thread_walk(c, first, true)
}

fn primary_thread_resume(c: &mut Cpu, node: u64) -> R<u64> {
    primary_thread_walk(c, node, false)
}

// --- UIScreen_RunThreadFrame (0x0039c978). -----------------------------------------------------

/// `void UIScreen_RunThreadFrame(UIScreen* s, UIThread* t)` (0x39c978): step the thread's frame
/// (`+0xc`) towards its end frame (`+0x10`) by its signed speed (`+0x12`), then run the commands
/// of the keyframe at the old frame. Screen scripts are authored at 60 fps: the rate gate runs
/// one frame per `rate / 60` ticks of the thread's own clock.
pub fn ui_screen_run_thread_frame(c: &mut Cpu, screen_full: u64, thread_full: u64) -> R<()> {
    let thread = thread_full as u32;
    let frame = c.bus.read16(thread.wrapping_add(THREAD_OFF_FRAME)) as u32;
    if !ssx3_game_base::tick::frame60_due(c, thread, frame) {
        return Ok(());
    }
    let r = run_thread_frame_body(c, screen_full, thread_full);
    let frame = c.bus.read16(thread.wrapping_add(THREAD_OFF_FRAME)) as u32;
    ssx3_game_base::tick::frame60_ran(c, thread, frame);
    r
}

fn run_thread_frame_body(c: &mut Cpu, screen_full: u64, thread_full: u64) -> R<()> {
    let thread = thread_full as u32;
    let old_frame = c.lhu(thread.wrapping_add(THREAD_OFF_FRAME));
    let end_frame = c.lhu(thread.wrapping_add(THREAD_OFF_END_FRAME));
    c.sh(thread.wrapping_add(THREAD_OFF_LAST_FRAME), old_frame);
    let speed = c.lb(thread.wrapping_add(THREAD_OFF_SPEED));
    if end_frame == 0xffff {
        let next = sx((old_frame as u32).wrapping_add(speed as u32));
        c.sh(thread.wrapping_add(THREAD_OFF_FRAME), next);
    } else if (speed as i64) <= 0 {
        if (speed as i64) < 0 && end_frame < old_frame {
            let next = sx((old_frame as u32).wrapping_add(speed as u32));
            c.sh(thread.wrapping_add(THREAD_OFF_FRAME), next);
        }
    } else if old_frame < end_frame {
        let next = sx((old_frame as u32).wrapping_add(speed as u32));
        c.sh(thread.wrapping_add(THREAD_OFF_FRAME), next);
    }

    let keyframe_full = call_full(
        c,
        UI_SCREEN_FIND_KEYFRAME,
        [screen_full, old_frame, end_frame, old_frame, 0, 0, 0, 0],
    )?;
    if keyframe_full == 0 {
        return Ok(());
    }
    let keyframe = keyframe_full as u32;
    let count = c.lhu(keyframe.wrapping_add(FRAME_ENTRY_COUNT));
    if count == 0 {
        return Ok(());
    }
    let mut command = sx(keyframe.wrapping_add(FRAME_ENTRY_COMMANDS));
    let mut index: u64 = 0;
    loop {
        let id = c.lbu(command as u32) as u32;
        let target = match id {
            0x10 => Some(CMD_STOP_THREAD),
            0x11 => Some(CMD_GOTO_LABEL),
            0x12 => Some(CMD_START_THREAD),
            0x20 => Some(CMD_PLAY_ANIM),
            0x21 => Some(CMD_SET_OBJECT_PARAM),
            0x22 => Some(CMD_THREAD_NOP_A),
            0x30 => Some(CMD_SEND_EVENT),
            0x31 => Some(CMD_THREAD_NOP_B),
            0x40 => Some(CMD_THREAD_NOP_C),
            0x41 => Some(CMD_END_TRANSITION_OUT),
            0x42 => Some(CMD_END_TRANSITION_IN),
            0x43 => Some(CMD_BEGIN_TRANSITION_OUT),
            _ => None,
        };
        if let Some(t) = target {
            call_full(
                c,
                t,
                [screen_full, keyframe_full, command, thread_full, 0, 0, 0, 0],
            )?;
        }
        let stride = c.lhu((command as u32).wrapping_add(COMMAND_STRIDE));
        index = sx((index as u32).wrapping_add(1));
        let more = index < count;
        command = sx((command as u32).wrapping_add(stride as u32));
        if !more {
            break;
        }
        if back_edge_unwinds(c, RUN_THREAD_FRAME_COMMAND_HEAD) {
            return Err(Unwound);
        }
    }
    Ok(())
}

// --- Screen commands. --------------------------------------------------------------------------

/// `void UIScreen_CmdStopThread(void* ctx)` (0x39cbc8): clear bit 24 of the thread flag word at
/// `a3 + 0x10`.
pub fn uiscreen_cmd_stop_thread(c: &mut Cpu, thread_full: u64) -> R<()> {
    let thread = thread_full as u32;
    let flags = c.lw(thread.wrapping_add(NODE_OFF_FLAGS));
    let cleared = flags & 0xffff_ffff_feff_ffffu64;
    c.sw(thread.wrapping_add(NODE_OFF_FLAGS), cleared);
    Ok(())
}

/// `void UIScreen_CmdGotoLabel(UIScreen* s, void* key, void* out)` (0x39cbe0): walk the screen's
/// label list at `s + 0x34` and store the matching entry's `u16` at `out + 0xc`.
pub fn ui_screen_cmd_goto_label(
    c: &mut Cpu,
    screen_full: u64,
    key_full: u64,
    out_full: u64,
) -> R<()> {
    let screen = screen_full as u32;
    let key = key_full as u32;
    let out = out_full as u32;
    let list_word = c.lw(screen.wrapping_add(UI_SCREEN_OFF_DATA_LIST_A));
    let list = list_word as u32;
    let count = c.lw(list.wrapping_add(FRAME_LIST_COUNT));
    let mut entry = sx(list.wrapping_add(FRAME_LIST_ENTRIES));
    if count != 0 {
        let mut index: u64 = 0;
        loop {
            let label = c.lw(entry as u32);
            let key_label = c.lw(key.wrapping_add(MSG_OFF_ANIM));
            if label == key_label {
                let value = c.lhu((entry as u32).wrapping_add(FRAME_ENTRY_FRAME));
                c.sh(out.wrapping_add(MSG_OFF_VALUE), value);
                return Ok(());
            }
            let list_reloaded = c.lw(screen.wrapping_add(UI_SCREEN_OFF_DATA_LIST_A)) as u32;
            index = sx((index as u32).wrapping_add(1));
            let stride = c.lw((entry as u32).wrapping_add(FRAME_ENTRY_STRIDE));
            let total = c.lw(list_reloaded.wrapping_add(FRAME_LIST_COUNT));
            let more = index < total;
            entry = sx((entry as u32).wrapping_add(stride as u32));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, GOTO_LABEL_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

/// `void UIScreen_CmdStartThread(UIScreen* screen, int a1, void* key)` (0x39cc38): walk the
/// screen's frame table at `screen + 0x34`; for an entry whose label matches `*(key + 4)`, start
/// that frame (`UIScreen_StartThread(screen, frame_index, 1)`) and return.
pub fn ui_screen_cmd_start_thread(c: &mut Cpu, screen_full: u64, key_full: u64) -> R<()> {
    let screen = screen_full as u32;
    let key = key_full as u32;
    let list_word = c.lw(screen.wrapping_add(UI_SCREEN_OFF_DATA_LIST_A));
    let list = list_word as u32;
    let count = c.lw(list.wrapping_add(FRAME_LIST_COUNT));
    let mut entry = sx(list.wrapping_add(FRAME_LIST_ENTRIES));
    let mut index: u64 = 0;
    if count != 0 {
        loop {
            let label = c.lw(entry as u32);
            let key_label = c.lw(key.wrapping_add(MSG_OFF_ANIM));
            if label == key_label {
                let frame = c.lhu((entry as u32).wrapping_add(FRAME_ENTRY_FRAME));
                call_full(
                    c,
                    UI_SCREEN_START_THREAD,
                    [screen_full, frame, 1, index, 0, 0, 0, 0],
                )?;
                return Ok(());
            }
            let list_reloaded = c.lw(screen.wrapping_add(UI_SCREEN_OFF_DATA_LIST_A)) as u32;
            index = sx((index as u32).wrapping_add(1));
            let stride = c.lw((entry as u32).wrapping_add(FRAME_ENTRY_STRIDE));
            let total = c.lw(list_reloaded.wrapping_add(FRAME_LIST_COUNT));
            let more = index < total;
            entry = sx((entry as u32).wrapping_add(stride as u32));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, START_THREAD_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

/// `void UIScreen_CmdPlayAnim(UIScreen* self, void* p1, void* msg)` (0x39cca8): find the object
/// named by `msg[+8]`, create the animation named by `msg[+4]` from the screen controller's
/// animation bank, and play it on the object with mode `msg[+0xc]` and frame `p1[+8]`.
pub fn ui_screen_cmd_play_anim(
    c: &mut Cpu,
    screen_full: u64,
    p1_full: u64,
    msg_full: u64,
) -> R<()> {
    let screen = screen_full as u32;
    let p1 = p1_full as u32;
    let msg = msg_full as u32;
    let object_hash = c.lw(msg.wrapping_add(MSG_OFF_OBJECT));
    let obj_full = call_full(
        c,
        UI_SCREEN_FIND_OBJECT,
        [screen_full, object_hash, msg_full, 0, 0, 0, 0, 0],
    )?;
    if obj_full == 0 {
        return Ok(());
    }
    let controller = c.lw(screen.wrapping_add(UI_SCREEN_OFF_CONTROLLER));
    let anim_hash = c.lw(msg.wrapping_add(MSG_OFF_ANIM));
    let bank = c.lw((controller as u32).wrapping_add(UI_SCREEN_OFF_DATA));
    let anim_set = sx((bank as u32).wrapping_add(0x50));
    let anim_full = call_full(
        c,
        UI_ANIM_SET_CREATE_ANIM,
        [anim_set, anim_hash, msg_full, 0, 0, 0, 0, 0],
    )?;
    if anim_full != 0 {
        let mode = c.lbu(msg.wrapping_add(MSG_OFF_MODE));
        let frame = c.lhu(p1.wrapping_add(PARAM_OFF_FRAME));
        call_full(
            c,
            UI_OBJECT_SET_ANIM,
            [obj_full, anim_full, mode, frame, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void UIScreen_CmdSetObjectParam(UIScreen* screen, int a1, void* cmd)` (0x39cd30): find the
/// object named by `cmd[+4]`, clear its current animation, then call its vtable slot at `+0x68`
/// with the parameters from `cmd + 8` / `cmd + 0xc`.
pub fn ui_screen_cmd_set_object_param(c: &mut Cpu, screen_full: u64, cmd_full: u64) -> R<()> {
    let cmd = cmd_full as u32;
    let hash = c.lw(cmd.wrapping_add(MSG_OFF_ANIM));
    let obj_full = call_full(
        c,
        UI_SCREEN_FIND_OBJECT,
        [screen_full, hash, cmd_full, 0, 0, 0, 0, 0],
    )?;
    if obj_full == 0 {
        return Ok(());
    }
    call_full(
        c,
        UI_OBJECT_CLEAR_ANIM,
        [obj_full, hash, cmd_full, 0, 0, 0, 0, 0],
    )?;
    let obj = obj_full as u32;
    let vt = c.lw(obj.wrapping_add(UI_SCREEN_OFF_VTABLE));
    let a2 = sx(cmd.wrapping_add(MSG_OFF_VALUE));
    let a1 = c.lw(cmd.wrapping_add(MSG_OFF_PARAM));
    let entry = (vt as u32).wrapping_add(0x68);
    let delta = c.lh(entry) as u32;
    let target = c.lw(entry.wrapping_add(VSLOT_FN_DELTA)) as u32;
    let this = sx(obj.wrapping_add(delta));
    call_full(c, target, [this, a1, a2, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void UIScreen_CmdSendEvent(UIScreen* self, int a1, void* msg)` (0x39cda0): dispatch a command
/// through the screen's controller (`self + 0xd0`) slot `+0x80`, falling back to the
/// controller's child (`*(ctrl + 0x10)/*`) slot `+0x18` when the first handler returns zero.
pub fn uiscreen_cmd_send_event(c: &mut Cpu, screen_full: u64, msg_full: u64) -> R<()> {
    let screen = screen_full as u32;
    let msg = msg_full as u32;
    let ctrl_full = c.lw(screen.wrapping_add(UI_SCREEN_OFF_CONTROLLER));
    let ctrl = ctrl_full as u32;
    let msg_param = c.lw(msg.wrapping_add(MSG_OFF_ANIM));
    let vt1 = c.lw(ctrl.wrapping_add(UI_SCREEN_OFF_VTABLE));
    let entry1 = (vt1 as u32).wrapping_add(0x80);
    let delta1 = c.lh(entry1) as u32;
    let target1 = c.lw(entry1.wrapping_add(VSLOT_FN_DELTA)) as u32;
    let this1 = sx(ctrl.wrapping_add(delta1));
    let handled = call_full(
        c,
        target1,
        [this1, screen_full, msg_param, ctrl_full, 0, 0, 0, 0],
    )?;
    if handled != 0 {
        return Ok(());
    }
    let controller = c.lw(screen.wrapping_add(UI_SCREEN_OFF_CONTROLLER));
    let holder = c.lw((controller as u32).wrapping_add(UI_SCREEN_OFF_DATA));
    let child_full = c.lw(holder as u32);
    if child_full == 0 {
        return Ok(());
    }
    let child = child_full as u32;
    let vt2 = c.lw(child.wrapping_add(MSG_OFF_ANIM));
    let msg_param2 = c.lw(msg.wrapping_add(MSG_OFF_ANIM));
    let entry2 = (vt2 as u32).wrapping_add(0x18);
    let delta2 = c.lh(entry2) as u32;
    let target2 = c.lw(entry2.wrapping_add(VSLOT_FN_DELTA)) as u32;
    let this2 = sx(child.wrapping_add(delta2));
    call_full(
        c,
        target2,
        [this2, screen_full, msg_param2, child_full, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void UIScreen_CmdEndTransitionIn(UIScreen* self)` (0x39ce20): set transition-in state bits
/// (`0x300`) in the controller's flag word at `+0x1c` when the screen has a controller.
pub fn uiscreen_cmd_end_transition_in(c: &mut Cpu, screen_full: u64) -> R<()> {
    let screen = screen_full as u32;
    let owner = c.lw(screen.wrapping_add(UI_SCREEN_OFF_CONTROLLER));
    if owner != 0 {
        let flags = c.lw((owner as u32).wrapping_add(0x1c)) & 0xffff_ffff_ffff_c0ffu64;
        c.sw((owner as u32).wrapping_add(0x1c), flags | 0x300);
    }
    Ok(())
}

/// `void UIScreen_CmdBeginTransitionOut(UIScreen* self)` (0x39ce48): clear the root group's focus
/// and set transition-out state bits (`0x600`) in the controller's flag word at `+0x1c`.
pub fn ui_screen_cmd_begin_transition_out(c: &mut Cpu, screen_full: u64) -> R<()> {
    let screen = screen_full as u32;
    let group = sx(screen.wrapping_add(UI_SCREEN_OFF_ROOT_GROUP));
    call_full(c, C_UI_GROUP_SET_FOCUS, [group, 0, 0, 0, 0, 0, 0, 0])?;
    let owner = c.lw(screen.wrapping_add(UI_SCREEN_OFF_CONTROLLER));
    if owner != 0 {
        let flags = c.lw((owner as u32).wrapping_add(0x1c)) & 0xffff_ffff_ffff_c0ffu64;
        c.sw((owner as u32).wrapping_add(0x1c), flags | 0x600);
    }
    Ok(())
}

/// `void UIScreen_CmdEndTransitionOut(UIScreen* self, ..., UIThread* thread)` (0x39ce98): clear
/// bit 24 of the thread flag word at `a3 + 0x10` and set transition-out state bits (`0x700`) in
/// the controller's flag word at `+0x1c`.
pub fn uiscreen_cmd_end_transition_out(c: &mut Cpu, screen_full: u64, thread_full: u64) -> R<()> {
    let screen = screen_full as u32;
    let thread = thread_full as u32;
    let thread_flags = c.lw(thread.wrapping_add(NODE_OFF_FLAGS));
    c.sw(
        thread.wrapping_add(NODE_OFF_FLAGS),
        thread_flags & 0xffff_ffff_feff_ffffu64,
    );
    let owner = c.lw(screen.wrapping_add(UI_SCREEN_OFF_CONTROLLER));
    if owner != 0 {
        let flags = c.lw((owner as u32).wrapping_add(0x1c)) & 0xffff_ffff_ffff_c0ffu64;
        c.sw((owner as u32).wrapping_add(0x1c), flags | 0x700);
    }
    Ok(())
}

// --- UIScreen_Update (0x0039d778). -------------------------------------------------------------

thread_local! {
    static UPDATING: std::cell::Cell<Option<(u32, u32)>> = const { std::cell::Cell::new(None) };
    static UPDATE_SAVED_S: std::cell::RefCell<std::collections::HashMap<u32, [u64; 3]>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Set (or clear) the screen whose `UIScreen_Update` is running.
fn set_updating(c: &mut Cpu, screen: Option<u32>) {
    let vsync = ssx3_game_base::tick::vsync_count(c);
    UPDATING.with(|u| u.set(screen.map(|s| (s, vsync))));
}

/// The screen whose `UIScreen_Update` is running.
pub fn updating_screen(c: &mut Cpu) -> Option<u32> {
    let vsync = ssx3_game_base::tick::vsync_count(c);
    slot_screen(UPDATING.with(|u| u.get()), false, vsync)
}

/// [`updating_screen`]'s rule for a slot, in the unwind form or with host threads.
fn slot_screen(slot: Option<(u32, u32)>, unwind_form: bool, vsync: u32) -> Option<u32> {
    let (screen, at) = slot?;
    (!unwind_form || at == vsync).then_some(screen)
}

/// Run `body` as if inside `UIScreen_Update(screen)`.
pub fn with_updating_screen(c: &mut Cpu, screen: u32, body: impl FnOnce(&mut Cpu)) {
    set_updating(c, Some(screen));
    body(c);
    set_updating(c, None);
}

/// The thread whose frame `UIScreen_Update` passes to the widgets' animations.
pub fn timeline_thread(c: &mut Cpu, screen: u32) -> u32 {
    let list = screen.wrapping_add(UI_SCREEN_OFF_THREADS);
    let first = c.bus.read32(list.wrapping_add(NODE_OFF_NEXT));
    if first == 0 || c.bus.read32(first.wrapping_add(NODE_OFF_NEXT)) == first {
        return 0;
    }
    let mut node = first;
    for _ in 0..256 {
        if node == 0
            || c.bus.read32(node.wrapping_add(NODE_OFF_NEXT)) == node
            || c.bus.read32(node) == node
        {
            break;
        }
        if (c.bus.read32(node.wrapping_add(NODE_OFF_FLAGS)) >> 25) & 1 != 0 {
            return node;
        }
        node = c.bus.read32(node.wrapping_add(NODE_OFF_NEXT));
    }
    first
}

fn update_finish(c: &mut Cpu, screen_full: u64) -> R<()> {
    let screen = screen_full as u32;
    let mut frame: u64 = 0xffff;
    let primary = call_full(
        c,
        UI_SCREEN_GET_PRIMARY_THREAD,
        [screen_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if primary != 0 {
        frame = c.lhu((primary as u32).wrapping_add(THREAD_OFF_FRAME));
    } else {
        let list = sx(screen.wrapping_add(UI_SCREEN_OFF_THREADS));
        let first = call_full(c, UI_LIST_FIRST, [list, 0, 0, 0, 0, 0, 0, 0])?;
        if first != 0 {
            frame = c.lhu((first as u32).wrapping_add(THREAD_OFF_FRAME));
        }
    }
    set_updating(c, Some(screen));
    let group = sx(screen.wrapping_add(UI_SCREEN_OFF_ROOT_GROUP));
    call_full(c, C_UI_GROUP_UPDATE_ANIM, [group, frame, 0, 0, 0, 0, 0, 0])?;
    set_updating(c, None);
    Ok(())
}

fn update_thread_loop(c: &mut Cpu, screen_full: u64, mut node: u64, mut at_walk: bool) -> R<()> {
    loop {
        if !at_walk {
            let sentinel = call_full(c, UI_LIST_NODE_IS_SENTINEL, [node, 0, 0, 0, 0, 0, 0, 0])?;
            if sentinel != 0 {
                break;
            }
            if event_due(c) {
                c.g[S0][0] = node;
                c.g[S2][0] = screen_full;
                if back_edge_unwinds(c, UPDATE_WALK_HEAD) {
                    return Err(Unwound);
                }
            }
        }
        at_walk = false;
        let last = c.lhu((node as u32).wrapping_add(THREAD_OFF_LAST_FRAME));
        let frame = c.lhu((node as u32).wrapping_add(THREAD_OFF_FRAME));
        let finished = last == frame;
        let next = c.lw((node as u32).wrapping_add(NODE_OFF_NEXT));
        c.g[S0][0] = node;
        c.g[S1][0] = next;
        c.g[S2][0] = screen_full;
        if !finished {
            call_full(
                c,
                UI_SCREEN_RUN_THREAD_FRAME,
                [screen_full, node, 0, 0, 0, 0, 0, 0],
            )?;
            let held = c.lb((node as u32).wrapping_add(THREAD_OFF_FLAGS)) & 1;
            if held == 0 {
                call_full(c, UI_LIST_NODE_UNLINK, [node, node, 0, 0, 0, 0, 0, 0])?;
                if node != 0 {
                    let cleanup = c.lw((node as u32).wrapping_add(THREAD_OFF_CLEANUP));
                    let entry = (cleanup as u32).wrapping_add(NODE_OFF_CLEANUP_VTABLE);
                    let delta = c.lh(entry) as u32;
                    let target = c.lw(entry.wrapping_add(VSLOT_FN_DELTA)) as u32;
                    let this = sx((node as u32).wrapping_add(delta));
                    call_full(c, target, [this, 3, 0, 0, 0, 0, 0, 0])?;
                }
            }
        }
        node = next;
    }
    update_finish(c, screen_full)
}

fn update_entry(c: &mut Cpu, screen_full: u64) -> R<()> {
    set_updating(c, Some(screen_full as u32));
    c.g[S2][0] = screen_full;
    let screen = screen_full as u32;
    let list = sx(screen.wrapping_add(UI_SCREEN_OFF_THREADS));
    let first = call_full(c, UI_LIST_FIRST, [list, 0, 0, 0, 0, 0, 0, 0])?;
    if first == 0 {
        update_finish(c, screen_full)
    } else {
        update_thread_loop(c, screen_full, first, false)
    }
}

fn restore_update_s(c: &mut Cpu, screen: u32) {
    let saved = UPDATE_SAVED_S.with(|m| m.borrow_mut().remove(&screen));
    if let Some([s0, s1, s2]) = saved {
        c.g[S0][0] = s0;
        c.g[S1][0] = s1;
        c.g[S2][0] = s2;
    }
}

/// `void UIScreen_Update(UIScreen* s)` (0x39d778): run each screen thread (`UIScreen_RunThreadFrame`),
/// unlinking finished/held threads as the walk goes, then update the root group's widget
/// animations (`cUIGroup_UpdateAnim`) at the frame of the timeline thread.
pub fn ui_screen_update(c: &mut Cpu, screen_full: u64) -> R<()> {
    let screen = screen_full as u32;
    let saved = [c.g[S0][0], c.g[S1][0], c.g[S2][0]];
    UPDATE_SAVED_S.with(|m| {
        m.borrow_mut().insert(screen, saved);
    });
    let r = update_entry(c, screen_full);
    if r.is_ok() {
        restore_update_s(c, screen);
    }
    r
}

fn update_resume(c: &mut Cpu) -> R<()> {
    let screen_full = c.g[S2][0];
    let node = c.g[S0][0];
    let screen = screen_full as u32;
    let r = update_thread_loop(c, screen_full, node, true);
    if r.is_ok() {
        restore_update_s(c, screen);
    }
    r
}

// --- cUIScroll_dtor (0x0039d8c0). --------------------------------------------------------------

/// `void cUIScroll_dtor(cUIScroll* self, int flags)` (0x39d8c0): install the scroll vtable,
/// release the two child objects through their vtable delete slots at `+8` with flag 3, then run
/// the base `UIObject_dtor(self, flags)`.
pub fn c_ui_scroll_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let this = self_full as u32;
    c.sw(
        this.wrapping_add(UI_SCREEN_OFF_VTABLE),
        UI_SCROLL_VTABLE as u64,
    );
    let first = c.lw(this.wrapping_add(0x74));
    if first != 0 {
        let child = first as u32;
        let vt = c.lw(child.wrapping_add(UI_SCREEN_OFF_VTABLE));
        let entry = (vt as u32).wrapping_add(8);
        let delta = c.lh(entry) as u32;
        let target = c.lw(entry.wrapping_add(VSLOT_FN_DELTA)) as u32;
        let this_child = sx(child.wrapping_add(delta));
        call_full(c, target, [this_child, 3, first, 0, 0, 0, 0, 0])?;
    }
    let second = c.lw(this.wrapping_add(0x78));
    if second != 0 {
        let child = second as u32;
        let vt = c.lw(child.wrapping_add(UI_SCREEN_OFF_VTABLE));
        let entry = (vt as u32).wrapping_add(8);
        let delta = c.lh(entry) as u32;
        let target = c.lw(entry.wrapping_add(VSLOT_FN_DELTA)) as u32;
        let this_child = sx(child.wrapping_add(delta));
        call_full(c, target, [this_child, 3, second, 0, 0, 0, 0, 0])?;
    }
    call_full(
        c,
        UI_OBJECT_DTOR,
        [self_full, flags_full, second, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cUIScroll_Render (0x0039d968). ------------------------------------------------------------

/// `void cUIScroll_Render(cUIScroll* self, float x, float y)` (0x39d968): render the scroll
/// thumb and track decorations, offset by the caller's `(f12, f13)` and the scroll's own
/// `(+0x44, +0x48)` floats, through the objects' virtual slots at `+0x88` when bit 6 of their
/// `+0x14` flag word is set.
pub fn cui_scroll_render(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let thumb = c.lw(this.wrapping_add(0x74));
    if thumb == 0 {
        return Ok(());
    }
    let track_check = c.lw(this.wrapping_add(0x78));
    if track_check == 0 {
        return Ok(());
    }
    let px = FpuF32(c.f[12]) + FpuF32(c.bus.read32(this.wrapping_add(0x44)));
    let py = FpuF32(c.f[13]) + FpuF32(c.bus.read32(this.wrapping_add(0x48)));
    let thumb_ptr = thumb as u32;
    let flags1 = c.lw(thumb_ptr.wrapping_add(0x14));
    if ((flags1 as u32 as i32 >> 6) & 1) != 0 {
        c.f[12] = px.0;
        c.f[13] = py.0;
        call_vslot(c, thumb, 0x08, 0x88, thumb, 0, 0)?;
    }
    let track = c.lw(this.wrapping_add(0x78));
    let track_ptr = track as u32;
    let flags2 = c.lw(track_ptr.wrapping_add(0x14));
    c.f[12] = px.0;
    if ((flags2 as u32 as i32 >> 6) & 1) != 0 {
        c.f[13] = py.0;
        call_vslot(c, track, 0x08, 0x88, track, 0, 0)?;
    }
    Ok(())
}

// --- cUIScroll_SetPartsVisible (0x0039de68). ---------------------------------------------------

/// `void cUIScroll_SetPartsVisible(cUIScroll* self, int visible)` (0x39de68): forward the
/// visibility flag to the scroll bar (`+0x7c`), up arrow (`+0x80`), down arrow (`+0x84`), track
/// (`+0x78`) and thumb (`+0x74`) objects' virtual slot at `+0x48`.
pub fn ui_scroll_set_parts_visible(c: &mut Cpu, self_full: u64, visible_full: u64) -> R<()> {
    let this = self_full as u32;
    for offset in [0x7c, 0x80, 0x84] {
        let obj_full = c.lw(this.wrapping_add(offset));
        if obj_full != 0 {
            call_vslot(c, obj_full, 0x08, 0x48, visible_full, obj_full, 0)?;
        }
    }
    for offset in [0x78, 0x74] {
        let obj_full = c.lw(this.wrapping_add(offset));
        call_vslot(c, obj_full, 0x08, 0x48, visible_full, obj_full, 0)?;
    }
    Ok(())
}

// --- cUISlider_Load (0x0039dfb0). --------------------------------------------------------------

/// `void cUISlider_Load(cUISlider* self, void* data)` (0x39dfb0): run `UIObject_Load(self, data)`
/// and then set the slider range fields (`+0x80 = 100`, `+0x78 = 10`).
pub fn cui_slider_load(c: &mut Cpu, self_full: u64, data_full: u64) -> R<()> {
    let this = self_full as u32;
    call_full(c, UI_OBJECT_LOAD, [self_full, data_full, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(0x80), 0x64);
    c.sw(this.wrapping_add(0x78), 0x0a);
    Ok(())
}

// --- UIState_v13 (0x0039e688). -----------------------------------------------------------------

/// `void UIState_v13(UIState* s, UIState* target)` (0x39e688): call `target`'s seventh virtual
/// method (slot offset `+0x38` of its vtable at `+8`) with argument 1.
pub fn ui_state_v13(c: &mut Cpu, target_full: u64) -> R<()> {
    let target = target_full as u32;
    let vt = c.lw(target.wrapping_add(UI_SCREEN_OFF_VTABLE));
    let entry = (vt as u32).wrapping_add(0x38);
    let delta = c.lh(entry) as u32;
    let target_word = c.lw(entry.wrapping_add(VSLOT_FN_DELTA));
    let target_fn = target_word as u32;
    let this = sx(target.wrapping_add(delta));
    call_full(c, target_fn, [this, 1, target_word, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- UIState_AddScreen (0x0039e758). -----------------------------------------------------------

/// `void UIState_AddScreen(UIState* self, cListNode* node)` (0x39e758): push `node` onto the
/// screen list at `self + 0x24`.
pub fn ui_state_add_screen(c: &mut Cpu, self_full: u64, node_full: u64) -> R<()> {
    let list = sx((self_full as u32).wrapping_add(UI_SCREEN_OFF_OBJECT_LIST_END));
    call_full(c, UI_LIST_PUSH_BACK, [list, node_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- UIObject_SetAnim (0x0039fcc8). ------------------------------------------------------------

/// `void UIObject_SetAnim(UIObject* self, UIAnim* anim, u8 mode, u16 flags)` (0x39fcc8): clear
/// the old animation when the object's `+0xc` animation differs from `anim`, then store the new
/// animation, its mode at `+0x10`, and set the animation's play mode.
pub fn ui_object_set_anim(
    c: &mut Cpu,
    self_full: u64,
    anim_full: u64,
    mode_full: u64,
    flags_full: u64,
) -> R<()> {
    let this = self_full as u32;
    let mode = mode_full & 0xff;
    let flags16 = flags_full & 0xffff;
    let old = c.lw(this.wrapping_add(UI_SCREEN_OFF_CHILD_BLOCK));
    if old != anim_full {
        call_full(
            c,
            UI_OBJECT_CLEAR_ANIM,
            [self_full, anim_full, mode_full, flags_full, 0, 0, 0, 0],
        )?;
    }
    c.sb(this.wrapping_add(UI_SCREEN_OFF_DATA), mode);
    c.sw(this.wrapping_add(UI_SCREEN_OFF_CHILD_BLOCK), anim_full);
    call_full(
        c,
        UI_ANIM_SET_PLAY_MODE,
        [anim_full, mode, flags16, flags_full, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- UIObject_ClearAnim (0x0039fd38). ----------------------------------------------------------

/// `void UIObject_ClearAnim(UIObject* self)` (0x39fd38): detach the animation object at `+0xc`
/// through its vtable slot at `+8` with flag 3, then clear the pointer.
pub fn ui_object_clear_anim(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let anim_full = c.lw(this.wrapping_add(UI_SCREEN_OFF_CHILD_BLOCK));
    if anim_full != 0 {
        let anim = anim_full as u32;
        let vt = c.lw(anim.wrapping_add(UI_SCREEN_OFF_DATA));
        let entry = (vt as u32).wrapping_add(8);
        let delta = c.lh(entry) as u32;
        let target = c.lw(entry.wrapping_add(VSLOT_FN_DELTA)) as u32;
        let this_anim = sx(anim.wrapping_add(delta));
        call_full(c, target, [this_anim, 3, anim_full, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(UI_SCREEN_OFF_CHILD_BLOCK), 0);
    }
    Ok(())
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

fn a_ui_screen_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_screen_set_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_set_data(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_uiscreen_find_keyframe(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uiscreen_find_keyframe(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_screen_get_primary_thread(c: &mut Cpu) {
    match c.pc {
        0x0039_c7c0 => {
            let ra = c.g[RA][0];
            let saved = c.g[S0][0];
            let r = ui_screen_get_primary_thread(c, arg64(c, 0));
            if r.is_ok() {
                c.g[S0][0] = saved;
                PRIMARY_SAVED_S0.with(|s| s.set(None));
                done_u64(c, ra, r);
            } else {
                PRIMARY_SAVED_S0.with(|s| s.set(Some(saved)));
            }
        }
        PRIMARY_THREAD_WALK_HEAD => {
            let ra = c.g[RA][0];
            let saved = PRIMARY_SAVED_S0.with(|s| s.get());
            let node = c.g[S0][0];
            let r = primary_thread_resume(c, node);
            if r.is_ok() {
                if let Some(v) = saved {
                    c.g[S0][0] = v;
                }
                PRIMARY_SAVED_S0.with(|s| s.set(None));
                done_u64(c, ra, r);
            } else if saved.is_some() {
                PRIMARY_SAVED_S0.with(|s| s.set(saved));
            }
        }
        pc => c.jump_out(pc, 0x0039_c7c0, 0x0039_c820),
    }
}

fn a_ui_screen_run_thread_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_run_thread_frame(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_uiscreen_cmd_stop_thread(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uiscreen_cmd_stop_thread(c, arg64(c, 3));
    done_void(c, ra, r);
}

fn a_ui_screen_cmd_goto_label(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_cmd_goto_label(c, arg64(c, 0), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_ui_screen_cmd_start_thread(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_cmd_start_thread(c, arg64(c, 0), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_ui_screen_cmd_play_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_cmd_play_anim(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_ui_screen_cmd_set_object_param(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_cmd_set_object_param(c, arg64(c, 0), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_uiscreen_cmd_send_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uiscreen_cmd_send_event(c, arg64(c, 0), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_uiscreen_cmd_end_transition_in(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uiscreen_cmd_end_transition_in(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ui_screen_cmd_begin_transition_out(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_cmd_begin_transition_out(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_uiscreen_cmd_end_transition_out(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uiscreen_cmd_end_transition_out(c, arg64(c, 0), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_ui_screen_update(c: &mut Cpu) {
    match c.pc {
        UPDATE_ENTRY => {
            let ra = c.g[RA][0];
            let r = ui_screen_update(c, arg64(c, 0));
            done_void(c, ra, r);
        }
        UPDATE_WALK_HEAD => {
            let ra = c.g[RA][0];
            let r = update_resume(c);
            done_void(c, ra, r);
        }
        pc => c.jump_out(pc, UPDATE_ENTRY, UPDATE_END),
    }
}

fn a_c_ui_scroll_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_scroll_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cui_scroll_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cui_scroll_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ui_scroll_set_parts_visible(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_scroll_set_parts_visible(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cui_slider_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cui_slider_load(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_state_v13(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_state_v13(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_state_add_screen(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_state_add_screen(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_object_set_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_object_set_anim(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_ui_object_clear_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_object_clear_anim(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_c558, a_ui_screen_dtor, "UIScreen_dtor"),
    (0x0039_c688, a_ui_screen_set_data, "UIScreen_SetData"),
    (
        0x0039_c728,
        a_uiscreen_find_keyframe,
        "UIScreen_FindKeyframe",
    ),
    (
        0x0039_c7c0,
        a_ui_screen_get_primary_thread,
        "UIScreen_GetPrimaryThread",
    ),
    (
        0x0039_c978,
        a_ui_screen_run_thread_frame,
        "UIScreen_RunThreadFrame",
    ),
    (
        0x0039_cbc8,
        a_uiscreen_cmd_stop_thread,
        "UIScreen_CmdStopThread",
    ),
    (
        0x0039_cbe0,
        a_ui_screen_cmd_goto_label,
        "UIScreen_CmdGotoLabel",
    ),
    (
        0x0039_cc38,
        a_ui_screen_cmd_start_thread,
        "UIScreen_CmdStartThread",
    ),
    (
        0x0039_cca8,
        a_ui_screen_cmd_play_anim,
        "UIScreen_CmdPlayAnim",
    ),
    (
        0x0039_cd30,
        a_ui_screen_cmd_set_object_param,
        "UIScreen_CmdSetObjectParam",
    ),
    (
        0x0039_cda0,
        a_uiscreen_cmd_send_event,
        "UIScreen_CmdSendEvent",
    ),
    (
        0x0039_ce20,
        a_uiscreen_cmd_end_transition_in,
        "UIScreen_CmdEndTransitionIn",
    ),
    (
        0x0039_ce48,
        a_ui_screen_cmd_begin_transition_out,
        "UIScreen_CmdBeginTransitionOut",
    ),
    (
        0x0039_ce98,
        a_uiscreen_cmd_end_transition_out,
        "UIScreen_CmdEndTransitionOut",
    ),
    (0x0039_d778, a_ui_screen_update, "UIScreen_Update"),
    (0x0039_d8c0, a_c_ui_scroll_dtor, "cUIScroll_dtor"),
    (0x0039_d968, a_cui_scroll_render, "cUIScroll_Render"),
    (
        0x0039_de68,
        a_ui_scroll_set_parts_visible,
        "cUIScroll_SetPartsVisible",
    ),
    (0x0039_dfb0, a_cui_slider_load, "cUISlider_Load"),
    (0x0039_e688, a_ui_state_v13, "UIState_v13"),
    (0x0039_e758, a_ui_state_add_screen, "UIState_AddScreen"),
    (0x0039_fcc8, a_ui_object_set_anim, "UIObject_SetAnim"),
    (0x0039_fd38, a_ui_object_clear_anim, "UIObject_ClearAnim"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uiscreen`).
    const GATE: u32 = DATA + 0x4070;
    const MAGIC: u32 = 0x5e28_000a;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE + 0x20;
    const RET_FIND_OBJECT: u32 = BASE + 0x40;
    const RET_FIND_KEYFRAME: u32 = BASE + 0x44;
    const RET_CREATE_ANIM: u32 = BASE + 0x48;
    const RET_GET_PRIMARY: u32 = BASE + 0x4c;
    const RET_NEWOBJ: u32 = BASE + 0x50;
    const RET_SIZE: u32 = BASE + 0x54;
    const FAKE_RET: u32 = BASE + 0x58;
    const DATA_A: u32 = BASE + 0x2000;
    /// The command jump table (read by the old generated body; written in the test fixture).
    const UI_COMMAND_TABLE: u32 = 0x0049_3e20;

    const KEYFRAME_TABLE: [u32; 0x34] = [
        0x0039ca44, 0x0039ca60, 0x0039ca7c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c,
        0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c,
        0x0039cb8c, 0x0039cb8c, 0x0039ca98, 0x0039cab4, 0x0039cad0, 0x0039cb8c, 0x0039cb8c,
        0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c,
        0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039caec, 0x0039cb08, 0x0039cb8c,
        0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c,
        0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb8c, 0x0039cb24,
        0x0039cb40, 0x0039cb5c, 0x0039cb78,
    ];

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..12u32 {
            c.bus.write32(BASE + 0x40 + 4 * i, 0);
        }
        arm(c);
        r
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

    fn put_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16) {
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, fakes::FAKE);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! fake_zero {
        ($name:ident, $gen:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                c.g[V0][0] = 0;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    macro_rules! fake_word {
        ($name:ident, $word:expr, $gen:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let v = c.bus.read32($word);
                c.g[V0][0] = sx(v);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_zero!(fake_ea_mem_free, ssx3_ee::s10::f_00317e98__generated);
    fake_zero!(fake_builtin_delete, ssx3_ee::s10::f_00317e50__generated);
    fake_word!(
        fake_operator_new_named,
        RET_NEWOBJ,
        ssx3_ee::s10::f_00317e30__generated
    );
    fake_zero!(fake_ui_list_delete_all, ssx3_ee::s13::f_00397948__generated);
    fake_zero!(
        fake_ui_list_node_dtor_body,
        ssx3_ee::s13::f_003a4868__generated
    );
    fake_zero!(fake_ui_list_push_back, ssx3_ee::s13::f_00397910__generated);
    fake_zero!(fake_ui_object_dtor, ssx3_ee::s13::f_0039fc48__generated);
    fake_word!(
        fake_eac_get_unpacked_size,
        RET_SIZE,
        ssx3_ee::s13::f_003b4818__generated
    );
    fake_zero!(fake_eac_unpack, ssx3_ee::s13::f_003b47f8__generated);
    fake_zero!(
        fake_ui_screen_start_thread,
        ssx3_ee::s13::f_0039c870__generated
    );
    fake_word!(
        fake_ui_screen_find_object,
        RET_FIND_OBJECT,
        ssx3_ee::s13::f_0039d860__generated
    );
    fake_word!(
        fake_ui_anim_set_create_anim,
        RET_CREATE_ANIM,
        ssx3_ee::s13::f_00397140__generated
    );
    fake_zero!(
        fake_ui_anim_set_play_mode,
        ssx3_ee::s13::f_00397468__generated
    );
    fake_zero!(fake_ui_object_set_anim, ssx3_ee::s13::f_0039fcc8__generated);
    fake_zero!(
        fake_ui_object_clear_anim,
        ssx3_ee::s13::f_0039fd38__generated
    );
    fake_zero!(
        fake_c_ui_group_set_focus,
        ssx3_ee::s13::f_00398638__generated
    );
    fake_zero!(
        fake_c_ui_group_update_anim,
        ssx3_ee::s13::f_00398910__generated
    );
    fake_zero!(fake_ui_object_load, ssx3_ee::s13::f_0039fe00__generated);
    fake_word!(
        fake_ui_screen_find_keyframe,
        RET_FIND_KEYFRAME,
        ssx3_ee::s13::f_0039c728__generated
    );
    fake_word!(
        fake_ui_screen_get_primary_thread,
        RET_GET_PRIMARY,
        ssx3_ee::s13::f_0039c7c0__generated
    );
    fake_zero!(
        fake_ui_screen_run_thread_frame,
        ssx3_ee::s13::f_0039c978__generated
    );
    fake_zero!(fake_cmd_stop_thread, ssx3_ee::s13::f_0039cbc8__generated);
    fake_zero!(fake_cmd_goto_label, ssx3_ee::s13::f_0039cbe0__generated);
    fake_zero!(fake_cmd_start_thread, ssx3_ee::s13::f_0039cc38__generated);
    fake_zero!(fake_cmd_play_anim, ssx3_ee::s13::f_0039cca8__generated);
    fake_zero!(
        fake_cmd_set_object_param,
        ssx3_ee::s13::f_0039cd30__generated
    );
    fake_zero!(fake_cmd_thread_nop_a, ssx3_ee::s13::f_0039cd90__generated);
    fake_zero!(fake_cmd_send_event, ssx3_ee::s13::f_0039cda0__generated);
    fake_zero!(fake_cmd_thread_nop_b, ssx3_ee::s13::f_0039cd98__generated);
    fake_zero!(fake_cmd_thread_nop_c, ssx3_ee::s13::f_0039ce90__generated);
    fake_zero!(
        fake_cmd_end_transition_out,
        ssx3_ee::s13::f_0039ce98__generated
    );
    fake_zero!(
        fake_cmd_end_transition_in,
        ssx3_ee::s13::f_0039ce20__generated
    );
    fake_zero!(
        fake_cmd_begin_transition_out,
        ssx3_ee::s13::f_0039ce48__generated
    );

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_ea_mem_free,
                prev_cell(fake_ea_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new_named,
                prev_cell(fake_operator_new_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397948),
                fake_ui_list_delete_all,
                prev_cell(fake_ui_list_delete_all),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A4868),
                fake_ui_list_node_dtor_body,
                prev_cell(fake_ui_list_node_dtor_body),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397910),
                fake_ui_list_push_back,
                prev_cell(fake_ui_list_push_back),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FC48),
                fake_ui_object_dtor,
                prev_cell(fake_ui_object_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4818),
                fake_eac_get_unpacked_size,
                prev_cell(fake_eac_get_unpacked_size),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B47F8),
                fake_eac_unpack,
                prev_cell(fake_eac_unpack),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C870),
                fake_ui_screen_start_thread,
                prev_cell(fake_ui_screen_start_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039D860),
                fake_ui_screen_find_object,
                prev_cell(fake_ui_screen_find_object),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397140),
                fake_ui_anim_set_create_anim,
                prev_cell(fake_ui_anim_set_create_anim),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397468),
                fake_ui_anim_set_play_mode,
                prev_cell(fake_ui_anim_set_play_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FCC8),
                fake_ui_object_set_anim,
                prev_cell(fake_ui_object_set_anim),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FD38),
                fake_ui_object_clear_anim,
                prev_cell(fake_ui_object_clear_anim),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00398638),
                fake_c_ui_group_set_focus,
                prev_cell(fake_c_ui_group_set_focus),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00398910),
                fake_c_ui_group_update_anim,
                prev_cell(fake_c_ui_group_update_anim),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FE00),
                fake_ui_object_load,
                prev_cell(fake_ui_object_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C728),
                fake_ui_screen_find_keyframe,
                prev_cell(fake_ui_screen_find_keyframe),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C7C0),
                fake_ui_screen_get_primary_thread,
                prev_cell(fake_ui_screen_get_primary_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C978),
                fake_ui_screen_run_thread_frame,
                prev_cell(fake_ui_screen_run_thread_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039CBC8),
                fake_cmd_stop_thread,
                prev_cell(fake_cmd_stop_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039CBE0),
                fake_cmd_goto_label,
                prev_cell(fake_cmd_goto_label),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039CC38),
                fake_cmd_start_thread,
                prev_cell(fake_cmd_start_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039CCA8),
                fake_cmd_play_anim,
                prev_cell(fake_cmd_play_anim),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039CD30),
                fake_cmd_set_object_param,
                prev_cell(fake_cmd_set_object_param),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039CD90),
                fake_cmd_thread_nop_a,
                prev_cell(fake_cmd_thread_nop_a),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039CDA0),
                fake_cmd_send_event,
                prev_cell(fake_cmd_send_event),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039CD98),
                fake_cmd_thread_nop_b,
                prev_cell(fake_cmd_thread_nop_b),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039CE90),
                fake_cmd_thread_nop_c,
                prev_cell(fake_cmd_thread_nop_c),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039CE98),
                fake_cmd_end_transition_out,
                prev_cell(fake_cmd_end_transition_out),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039CE20),
                fake_cmd_end_transition_in,
                prev_cell(fake_cmd_end_transition_in),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039CE48),
                fake_cmd_begin_transition_out,
                prev_cell(fake_cmd_begin_transition_out),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn script_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == fakes::FAKE {
            let v = c.bus.read32(FAKE_RET);
            fakes::Map::AsWith(*r, sx(v))
        } else {
            fakes::Map::Keep
        }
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

    // --- UIScreen_dtor. ------------------------------------------------------------------------
    // Branches: child block (+0x3c) null/non-null; buffer (+0xc) null, non-null with attribute
    // bit 1 clear and set; delete flag (bit 0 of whole incoming a1) clear and set.

    pair_void!(
        old_ui_screen_dtor,
        new_ui_screen_dtor,
        ssx3_ee::s13::f_0039c558__generated,
        a_ui_screen_dtor
    );

    #[test]
    fn ui_screen_dtor_boundary() {
        fakes::boundary(old_ui_screen_dtor, new_ui_screen_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0039_c558);
            let this = DATA_A;
            fill(c, &mut r, this, 0x100 / 4);
            let child = if seed & 1 != 0 { DATA_A + 0x400 } else { 0 };
            let block = if seed & 2 != 0 { DATA_A + 0x500 } else { 0 };
            let attr = if seed & 4 != 0 { 2 } else { 0 };
            c.bus.write32(this + 0x3c, child);
            c.bus.write32(this + 0xc, block);
            c.bus.write32(this + 0x14, (r.next_u32() & !2) | attr);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_fffe,
                _ => high_bits(&mut r, seed) | 1,
            };
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UIScreen_SetData. ---------------------------------------------------------------------
    // Branches: unpacked size zero (clear attribute bit 1) and non-zero (allocate, unpack, set
    // attribute bit 1); attribute bit initially clear/set; whole incoming data lane forwarded to
    // EAC_GetUnpackedSize/EAC_Unpack.

    pair_void!(
        old_ui_screen_set_data,
        new_ui_screen_set_data,
        ssx3_ee::s13::f_0039c688__generated,
        a_ui_screen_set_data
    );

    #[test]
    fn ui_screen_set_data_boundary() {
        fakes::boundary(
            old_ui_screen_set_data,
            new_ui_screen_set_data,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_c688);
                let this = DATA_A;
                let data = DATA_A + 0x400;
                let newobj = DATA_A + 0x800;
                fill(c, &mut r, this, 0x60 / 4);
                fill(c, &mut r, data, 0x40 / 4);
                fill(c, &mut r, newobj, 0x40 / 4);
                let size = if seed % 2 == 0 {
                    0
                } else {
                    (r.next_u32() & 0x7fff) | 1
                };
                c.bus.write32(RET_SIZE, size);
                c.bus.write32(RET_NEWOBJ, newobj);
                let flags = (r.next_u32() & !2) | if seed % 3 == 0 { 2 } else { 0 };
                c.bus.write32(this + 0x14, flags);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | data as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- UIScreen_FindKeyframe. ----------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with kernel_map). Branches: empty count; match first/middle/
    // last entry; no match; frame argument masked to 16 bits (high bits varied). Not reached:
    // loop-back event delivery (events off at 60 Hz).

    pair!(
        old_uiscreen_find_keyframe,
        new_uiscreen_find_keyframe,
        ssx3_ee::s13::f_0039c728__generated,
        a_uiscreen_find_keyframe
    );

    #[test]
    fn uiscreen_find_keyframe_boundary() {
        fakes::boundary_mapped(
            old_uiscreen_find_keyframe,
            new_uiscreen_find_keyframe,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_c728);
                let screen = DATA_A;
                let list = DATA_A + 0x400;
                let n = seed % 5;
                c.bus.write32(screen + 0x34, list);
                c.bus.write32(list, n);
                let mut at = list + 4;
                for i in 0..n {
                    c.bus.write32(at, r.next_u32());
                    c.bus.write32(at + 4, 0x10);
                    c.bus.write16(at + 8, ((i * 7) % 5) as u16);
                    c.bus.write32(at + 12, r.next_u32());
                    at += 0x10;
                }
                let frame = if n > 0 && seed % 2 == 0 {
                    (((n - 1) * 7) % 5) as u16
                } else {
                    5
                };
                c.g[A0][0] = high_bits(&mut r, seed) | screen as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | frame as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIScreen_GetPrimaryThread. ------------------------------------------------------------
    // Branches: empty list; first sentinel; first primary (bit 25 set); skip non-primary node to
    // second primary; non-primary chain ending at sentinel (returns null). Not reached: loop-back
    // event delivery (events off at 60 Hz).

    pair!(
        old_ui_screen_get_primary_thread,
        new_ui_screen_get_primary_thread,
        ssx3_ee::s13::f_0039c7c0__generated,
        a_ui_screen_get_primary_thread
    );

    #[test]
    fn ui_screen_get_primary_thread_boundary() {
        fakes::boundary(
            old_ui_screen_get_primary_thread,
            new_ui_screen_get_primary_thread,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_c7c0);
                let screen = DATA_A;
                let list = screen + 0x18;
                let n0 = DATA_A + 0x400;
                let n1 = DATA_A + 0x500;
                let sentinel = DATA_A + 0x600;
                c.bus.write32(sentinel, sentinel);
                c.bus.write32(sentinel + 4, sentinel);
                c.bus.write32(sentinel + 0x10, r.next_u32());
                for n in [n0, n1] {
                    c.bus.write32(n, 0);
                    c.bus.write32(n + 0x10, r.next_u32() & !(1 << 25));
                }
                match seed % 6 {
                    0 => {
                        // Sentinel first: UIList_First returns null.
                        c.bus.write32(list + 4, sentinel);
                    }
                    1 => {
                        // First node is the primary.
                        c.bus.write32(list + 4, n0);
                        c.bus.write32(n0 + 4, sentinel);
                        c.bus.write32(n0 + 0x10, 1 << 25);
                    }
                    2 => {
                        // Skip n0, return n1.
                        c.bus.write32(list + 4, n0);
                        c.bus.write32(n0 + 4, n1);
                        c.bus.write32(n1 + 4, sentinel);
                        c.bus.write32(n1 + 0x10, 1 << 25);
                    }
                    _ => {
                        // No primary before the sentinel.
                        c.bus.write32(list + 4, n0);
                        c.bus.write32(n0 + 4, n1);
                        c.bus.write32(n1 + 4, sentinel);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | screen as u64;
            },
        );
    }

    // --- UIScreen_RunThreadFrame. --------------------------------------------------------------
    // Branches: end frame 0xffff (always steps, including negative wrap); end != 0xffff with speed
    // positive (old < end / old >= end), zero, negative (end < old / end >= old); keyframe null,
    // count zero, every command id in the table (0x10..0x43 mapped and unmapped/out of range).
    // Not reached: loop-back event delivery (needs a due event; 60 Hz fixtures leave events off).

    pair_void!(
        old_ui_screen_run_thread_frame,
        new_ui_screen_run_thread_frame,
        ssx3_ee::s13::f_0039c978__generated,
        a_ui_screen_run_thread_frame
    );

    #[test]
    fn ui_screen_run_thread_frame_boundary() {
        fakes::boundary(
            old_ui_screen_run_thread_frame,
            new_ui_screen_run_thread_frame,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_c978);
                let screen = DATA_A;
                let thread = DATA_A + 0x800;
                let kf = DATA_A + 0x2000;
                for (i, w) in KEYFRAME_TABLE.iter().enumerate() {
                    c.bus.write32(UI_COMMAND_TABLE + 4 * i as u32, *w);
                }
                let step = seed % 12;
                let mode = (seed / 12) % 4;
                let (frame, speed, end): (u16, i8, u16) = match step {
                    0 => (0, 1, 0xffff),
                    1 => (0xffff, -1, 0xffff),
                    2 => (0, 1, 5),
                    3 => (5, 1, 5),
                    4 => (6, 1, 5),
                    5 => (5, -1, 0),
                    6 => (0, -1, 0),
                    7 => (0, -1, 3),
                    8 => (2, 0, 5),
                    9 => (2, 0, 0xffff),
                    10 => (0, 127, 3),
                    _ => (0, -128, 3),
                };
                fill(c, &mut r, thread, 0x40 / 4);
                c.bus.write16(thread + 0xc, frame);
                c.bus.write16(thread + 0xe, frame.wrapping_sub(1));
                c.bus.write16(thread + 0x10, end);
                c.bus.write8(thread + 0x12, speed as u8);
                fill(c, &mut r, kf, 0x40);
                let ret = match mode {
                    0 => 0,
                    1 => {
                        c.bus.write16(kf + 0xa, 0);
                        kf
                    }
                    2 => {
                        let ids = [0x10u8, 0x20, 0x30, 0x40, 0x43];
                        c.bus.write16(kf + 0xa, ids.len() as u16);
                        for (i, id) in ids.iter().enumerate() {
                            let at = kf + 0xc + 4 * i as u32;
                            c.bus.write8(at, *id);
                            c.bus.write16(at + 2, 4);
                        }
                        kf
                    }
                    _ => {
                        let ids = [
                            0x10u8, 0x11, 0x12, 0x20, 0x21, 0x22, 0x30, 0x31, 0x40, 0x41, 0x42,
                            0x43, 0x13, 0x05, 0x44,
                        ];
                        c.bus.write16(kf + 0xa, ids.len() as u16);
                        for (i, id) in ids.iter().enumerate() {
                            let at = kf + 0xc + 4 * i as u32;
                            c.bus.write8(at, *id);
                            c.bus.write16(at + 2, 4);
                        }
                        kf
                    }
                };
                c.bus.write32(RET_FIND_KEYFRAME, ret);
                c.g[A0][0] = high_bits(&mut r, seed) | screen as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | thread as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- UIScreen_CmdStopThread. ---------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map). Branches: none; bit 24 set and clear in the word.

    pair_void!(
        old_uiscreen_cmd_stop_thread,
        new_uiscreen_cmd_stop_thread,
        ssx3_ee::s13::f_0039cbc8__generated,
        a_uiscreen_cmd_stop_thread
    );

    #[test]
    fn uiscreen_cmd_stop_thread_boundary() {
        fakes::boundary_mapped(
            old_uiscreen_cmd_stop_thread,
            new_uiscreen_cmd_stop_thread,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_cbc8);
                let thread = DATA_A;
                fill(c, &mut r, thread, 0x40 / 4);
                let flags = (r.next_u32() & !(1 << 24)) | if seed % 2 == 0 { 1 << 24 } else { 0 };
                c.bus.write32(thread + 0x10, flags);
                c.g[A3][0] = high_bits(&mut r, seed) | thread as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIScreen_CmdGotoLabel. ----------------------------------------------------------------
    // Leaf. Branches: empty label list; match first entry; mismatch then match later; no match;
    // out pointer receives the matched entry's u16 at +0xc. Not reached: loop-back event
    // delivery (events off at 60 Hz).

    pair_void!(
        old_ui_screen_cmd_goto_label,
        new_ui_screen_cmd_goto_label,
        ssx3_ee::s13::f_0039cbe0__generated,
        a_ui_screen_cmd_goto_label
    );

    #[test]
    fn ui_screen_cmd_goto_label_boundary() {
        fakes::boundary_mapped(
            old_ui_screen_cmd_goto_label,
            new_ui_screen_cmd_goto_label,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_cbe0);
                let screen = DATA_A;
                let list = DATA_A + 0x400;
                let key = DATA_A + 0x800;
                let out = DATA_A + 0x900;
                fill(c, &mut r, out, 0x40 / 4);
                let n = seed % 4;
                c.bus.write32(screen + 0x34, list);
                c.bus.write32(list, n);
                let mut labels = [0u32; 4];
                for i in 0..n {
                    labels[i as usize] = 0x1000 + 0x11 * i;
                    let e = list + 4 + 0x20 * i;
                    c.bus.write32(e, labels[i as usize]);
                    c.bus.write32(e + 4, 0x20);
                    c.bus.write16(e + 8, 0x200 + 3 * i as u16);
                }
                let k = if n > 0 && seed % 2 == 0 {
                    labels[((seed / 2) % n) as usize]
                } else {
                    0xdead_0000
                };
                c.bus.write32(key + 4, k);
                c.g[A0][0] = high_bits(&mut r, seed) | screen as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | key as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 3) | out as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIScreen_CmdStartThread. --------------------------------------------------------------
    // Branches: empty frame table; first entry matches; mismatch then later entry matches (loop
    // counter advances); no match. Calls UIScreen_StartThread with (screen, frame, 1, count).
    // Not reached: loop-back event delivery (events off at 60 Hz).

    pair_void!(
        old_ui_screen_cmd_start_thread,
        new_ui_screen_cmd_start_thread,
        ssx3_ee::s13::f_0039cc38__generated,
        a_ui_screen_cmd_start_thread
    );

    #[test]
    fn ui_screen_cmd_start_thread_boundary() {
        fakes::boundary(
            old_ui_screen_cmd_start_thread,
            new_ui_screen_cmd_start_thread,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_cc38);
                let screen = DATA_A;
                let list = DATA_A + 0x400;
                let key = DATA_A + 0x800;
                let n = seed % 4;
                c.bus.write32(screen + 0x34, list);
                c.bus.write32(list, n);
                let mut labels = [0u32; 4];
                for i in 0..n {
                    labels[i as usize] = 1 + i * 2;
                    let e = list + 4 + 0x20 * i;
                    c.bus.write32(e, labels[i as usize]);
                    c.bus.write32(e + 4, 0x20);
                    c.bus.write16(e + 8, 1 + i as u16);
                }
                let k = if n > 0 && seed % 2 == 0 {
                    labels[((seed / 2) % n) as usize]
                } else {
                    0xdead
                };
                c.bus.write32(key + 4, k);
                c.g[A0][0] = high_bits(&mut r, seed) | screen as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | key as u64;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- UIScreen_CmdPlayAnim. -----------------------------------------------------------------
    // Branches: object not found; object found but animation missing; animation found (SetAnim
    // called with mode from msg+0xc and frame from p1+8); whole screen pointer forwarded.

    pair_void!(
        old_ui_screen_cmd_play_anim,
        new_ui_screen_cmd_play_anim,
        ssx3_ee::s13::f_0039cca8__generated,
        a_ui_screen_cmd_play_anim
    );

    #[test]
    fn ui_screen_cmd_play_anim_boundary() {
        fakes::boundary(
            old_ui_screen_cmd_play_anim,
            new_ui_screen_cmd_play_anim,
            36,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_cca8);
                let screen = DATA_A;
                let p1 = DATA_A + 0x400;
                let msg = DATA_A + 0x800;
                let obj = DATA_A + 0x1000;
                let anim_set = DATA_A + 0xc00;
                let bank = DATA_A + 0xd00;
                let anim = DATA_A + 0x1200;
                fill(c, &mut r, screen, 0x100 / 4);
                fill(c, &mut r, p1, 0x40 / 4);
                fill(c, &mut r, msg, 0x40 / 4);
                fill(c, &mut r, anim_set, 0x40 / 4);
                fill(c, &mut r, bank, 0x40 / 4);
                c.bus.write32(msg + 4, r.next_u32() | 0x8000_0000);
                c.bus.write32(msg + 8, r.next_u32() | 0x8000_0000);
                c.bus.write8(msg + 0xc, (r.next_u32() % 4) as u8);
                c.bus.write16(p1 + 8, (r.next_u32() & 0xffff) as u16);
                c.bus.write32(screen + 0xd0, anim_set);
                c.bus.write32(anim_set + 0x10, bank);
                c.bus
                    .write32(RET_FIND_OBJECT, if seed % 3 == 0 { 0 } else { obj });
                c.bus
                    .write32(RET_CREATE_ANIM, if seed % 4 == 0 { 0 } else { anim });
                c.g[A0][0] = high_bits(&mut r, seed) | screen as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | p1 as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | msg as u64;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- UIScreen_CmdSetObjectParam. -----------------------------------------------------------
    // Branches: object not found; object found (ClearAnim called, then vtable slot +0x68 with
    // signed deltas 0, +, -, 0x7ffc, -0x8000, random aligned).

    pair_void!(
        old_ui_screen_cmd_set_object_param,
        new_ui_screen_cmd_set_object_param,
        ssx3_ee::s13::f_0039cd30__generated,
        a_ui_screen_cmd_set_object_param
    );

    #[test]
    fn ui_screen_cmd_set_object_param_boundary() {
        fakes::boundary_mapped(
            old_ui_screen_cmd_set_object_param,
            new_ui_screen_cmd_set_object_param,
            36,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_cd30);
                let screen = DATA_A;
                let cmd = DATA_A + 0x400;
                let obj = DATA_A + 0x800;
                let vt = DATA_A + 0xc00;
                fill(c, &mut r, screen, 0x100 / 4);
                fill(c, &mut r, cmd, 0x40 / 4);
                fill(c, &mut r, obj, 0x40 / 4);
                fill(c, &mut r, vt, 0x80 / 4);
                c.bus.write32(obj + 8, vt);
                put_slot(c, vt, 0x68, delta_for(seed / 2, &mut r));
                c.bus.write32(cmd + 4, r.next_u32() | 0x8000_0000);
                c.bus.write32(cmd + 8, r.next_u32() | 0x8000_0000);
                c.bus.write32(cmd + 0xc, r.next_u32() | 0x8000_0000);
                c.bus
                    .write32(RET_FIND_OBJECT, if seed % 3 == 0 { 0 } else { obj });
                c.g[A0][0] = high_bits(&mut r, seed) | screen as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | cmd as u64;
                c.g[A3][0] = 0;
            },
            script_map,
            &[],
        );
    }

    // --- UIScreen_CmdSendEvent. ----------------------------------------------------------------
    // Branches: first handler non-zero (returns); first handler zero and child null; first handler
    // zero and child present (second slot +0x18 call); signed deltas on both slots.

    pair_void!(
        old_uiscreen_cmd_send_event,
        new_uiscreen_cmd_send_event,
        ssx3_ee::s13::f_0039cda0__generated,
        a_uiscreen_cmd_send_event
    );

    #[test]
    fn uiscreen_cmd_send_event_boundary() {
        fakes::boundary_mapped(
            old_uiscreen_cmd_send_event,
            new_uiscreen_cmd_send_event,
            36,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_cda0);
                let screen = DATA_A;
                let msg = DATA_A + 0x400;
                let ctrl = DATA_A + 0x800;
                let vt1 = DATA_A + 0xc00;
                let holder = DATA_A + 0xd00;
                let obj2 = DATA_A + 0xe00;
                let vt2 = DATA_A + 0x1000;
                fill(c, &mut r, screen, 0x100 / 4);
                fill(c, &mut r, msg, 0x40 / 4);
                fill(c, &mut r, ctrl, 0x40 / 4);
                fill(c, &mut r, vt1, 0x100 / 4);
                fill(c, &mut r, holder, 0x20 / 4);
                fill(c, &mut r, obj2, 0x40 / 4);
                fill(c, &mut r, vt2, 0x80 / 4);
                c.bus.write32(screen + 0xd0, ctrl);
                c.bus.write32(ctrl + 8, vt1);
                c.bus.write32(ctrl + 0x10, holder);
                c.bus.write32(msg + 4, r.next_u32() | 0x8000_0000);
                put_slot(c, vt1, 0x80, delta_for(seed, &mut r));
                c.bus.write32(holder, if seed % 4 == 0 { 0 } else { obj2 });
                c.bus.write32(obj2 + 4, vt2);
                put_slot(c, vt2, 0x18, delta_for(seed / 3, &mut r));
                c.bus
                    .write32(FAKE_RET, if seed % 3 == 0 { 0 } else { 0x1234 });
                c.g[A0][0] = high_bits(&mut r, seed) | screen as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | msg as u64;
                c.g[A3][0] = 0;
            },
            script_map,
            &[],
        );
    }

    // --- UIScreen_CmdEndTransitionIn. ----------------------------------------------------------
    // Leaf. Branches: controller null (no write); controller present (bits 0x300 set, old bits
    // cleared).

    pair_void!(
        old_uiscreen_cmd_end_transition_in,
        new_uiscreen_cmd_end_transition_in,
        ssx3_ee::s13::f_0039ce20__generated,
        a_uiscreen_cmd_end_transition_in
    );

    #[test]
    fn uiscreen_cmd_end_transition_in_boundary() {
        fakes::boundary_mapped(
            old_uiscreen_cmd_end_transition_in,
            new_uiscreen_cmd_end_transition_in,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_ce20);
                let screen = DATA_A;
                let owner = DATA_A + 0x400;
                fill(c, &mut r, screen, 0x100 / 4);
                fill(c, &mut r, owner, 0x40 / 4);
                c.bus
                    .write32(screen + 0xd0, if seed % 3 == 0 { 0 } else { owner });
                c.bus.write32(owner + 0x1c, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | screen as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIScreen_CmdBeginTransitionOut. -------------------------------------------------------
    // Branches: controller null/present; root group focus call gets (screen+0x40, 0).

    pair_void!(
        old_ui_screen_cmd_begin_transition_out,
        new_ui_screen_cmd_begin_transition_out,
        ssx3_ee::s13::f_0039ce48__generated,
        a_ui_screen_cmd_begin_transition_out
    );

    #[test]
    fn ui_screen_cmd_begin_transition_out_boundary() {
        fakes::boundary(
            old_ui_screen_cmd_begin_transition_out,
            new_ui_screen_cmd_begin_transition_out,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_ce48);
                let screen = DATA_A;
                let owner = DATA_A + 0x400;
                fill(c, &mut r, screen, 0x100 / 4);
                fill(c, &mut r, owner, 0x40 / 4);
                c.bus
                    .write32(screen + 0xd0, if seed % 3 == 0 { 0 } else { owner });
                c.bus.write32(owner + 0x1c, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | screen as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- UIScreen_CmdEndTransitionOut. ---------------------------------------------------------
    // Leaf. Branches: thread bit 24 set/clear; controller null/present (bits 0x700 set, old bits
    // cleared).

    pair_void!(
        old_uiscreen_cmd_end_transition_out,
        new_uiscreen_cmd_end_transition_out,
        ssx3_ee::s13::f_0039ce98__generated,
        a_uiscreen_cmd_end_transition_out
    );

    #[test]
    fn uiscreen_cmd_end_transition_out_boundary() {
        fakes::boundary_mapped(
            old_uiscreen_cmd_end_transition_out,
            new_uiscreen_cmd_end_transition_out,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_ce98);
                let screen = DATA_A;
                let thread = DATA_A + 0x400;
                let owner = DATA_A + 0x800;
                fill(c, &mut r, screen, 0x100 / 4);
                fill(c, &mut r, thread, 0x40 / 4);
                fill(c, &mut r, owner, 0x40 / 4);
                let tflags = (r.next_u32() & !(1 << 24)) | if seed % 2 == 0 { 1 << 24 } else { 0 };
                c.bus.write32(thread + 0x10, tflags);
                c.bus
                    .write32(screen + 0xd0, if seed % 3 == 0 { 0 } else { owner });
                c.bus.write32(owner + 0x1c, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | screen as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 2) | thread as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIScreen_Update. ----------------------------------------------------------------------
    // Branches: empty thread list; finished thread; unfinished thread held (bit 0 of +0x13);
    // unfinished thread removed with cleanup slot; special node 0 removed without cleanup; primary
    // thread present/absent; second UIList_First non-empty/empty; frame values 0xffff/moved.
    // Not reached: event back-edge unwind (needs a due event).

    pair_void!(
        old_ui_screen_update,
        new_ui_screen_update,
        ssx3_ee::s13::f_0039d778__generated,
        a_ui_screen_update
    );

    #[test]
    fn ui_screen_update_boundary() {
        fakes::boundary(
            old_ui_screen_update,
            new_ui_screen_update,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_d778);
                let screen = DATA_A;
                let list = screen + 0x18;
                let thread = DATA_A + 0x400;
                let sentinel = DATA_A + 0x700;
                let cleanup = DATA_A + 0x800;
                let primary = DATA_A + 0x900;
                fill(c, &mut r, screen, 0x100 / 4);
                fill(c, &mut r, thread, 0x40 / 4);
                fill(c, &mut r, sentinel, 0x20 / 4);
                fill(c, &mut r, cleanup, 0x20 / 4);
                fill(c, &mut r, primary, 0x20 / 4);
                c.bus.write32(sentinel, sentinel);
                c.bus.write32(sentinel + 4, sentinel);
                c.bus.write32(thread, 0);
                c.bus.write32(thread + 4, sentinel);
                c.bus.write32(thread + 8, cleanup);
                c.bus.write16(cleanup + 8, delta_for(seed, &mut r) as u16);
                c.bus.write32(cleanup + 0xc, fakes::FAKE);
                c.bus.write32(thread + 0xc, 0);
                c.bus
                    .write32(thread + 0x10, if seed % 3 == 0 { 1 << 25 } else { 0 });
                c.bus.write16(thread + 0xe, 1);
                c.bus.write8(thread + 0x12, 1);
                c.bus.write8(thread + 0x13, 0);
                c.bus.write32(primary + 0xc, 0x40 + (seed as u32 % 7));
                let variant = seed % 8;
                if variant == 0 {
                    c.bus.write32(list + 4, sentinel);
                } else {
                    c.bus.write32(list + 4, thread);
                }
                if variant == 1 {
                    c.bus.write16(thread + 0xe, 0);
                }
                if variant == 2 {
                    c.bus.write8(thread + 0x13, 1);
                }
                if variant == 7 {
                    c.bus.write32(thread + 4, 0);
                    c.bus.write32(0, thread);
                    c.bus.write32(4, sentinel);
                    c.bus.write16(0xc, 0);
                    c.bus.write16(0xe, 1);
                    c.bus.write16(0x10, 0xffff);
                    c.bus.write8(0x12, 1);
                    c.bus.write8(0x13, 0);
                }
                c.bus
                    .write32(RET_GET_PRIMARY, if seed % 3 == 0 { primary } else { 0 });
                c.bus.write32(RET_FIND_OBJECT, 0);
                c.g[A0][0] = high_bits(&mut r, seed) | screen as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cUIScroll_dtor. -----------------------------------------------------------------------
    // Branches: first child (+0x74) null/present; second child (+0x78) null/present; signed
    // vtable deltas; flags forwarded whole to UIObject_dtor.

    pair_void!(
        old_c_ui_scroll_dtor,
        new_c_ui_scroll_dtor,
        ssx3_ee::s13::f_0039d8c0__generated,
        a_c_ui_scroll_dtor
    );

    #[test]
    fn c_ui_scroll_dtor_boundary() {
        fakes::boundary_mapped(
            old_c_ui_scroll_dtor,
            new_c_ui_scroll_dtor,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_d8c0);
                let this = DATA_A;
                let child1 = DATA_A + 0x400;
                let child2 = DATA_A + 0x800;
                let vt1 = DATA_A + 0xc00;
                let vt2 = DATA_A + 0xd00;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, child1, 0x40 / 4);
                fill(c, &mut r, child2, 0x40 / 4);
                fill(c, &mut r, vt1, 0x40 / 4);
                fill(c, &mut r, vt2, 0x40 / 4);
                let p1 = if seed % 3 == 0 { 0 } else { child1 };
                let p2 = if seed % 4 == 0 { 0 } else { child2 };
                c.bus.write32(this + 0x74, p1);
                c.bus.write32(this + 0x78, p2);
                c.bus.write32(child1 + 8, vt1);
                c.bus.write32(child2 + 8, vt2);
                put_slot(c, vt1, 8, delta_for(seed / 2, &mut r));
                put_slot(c, vt2, 8, delta_for(seed / 2, &mut r));
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ((seed as u64) & 3);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            script_map,
            &[],
        );
    }

    // --- cUIScroll_Render. ---------------------------------------------------------------------
    // Branches: thumb null; thumb present/track null; both present with each flag bit 6 clear/set;
    // signed deltas; f12/f13 offset addition checked in the virtual calls' float arguments.

    pair_void!(
        old_cui_scroll_render,
        new_cui_scroll_render,
        ssx3_ee::s13::f_0039d968__generated,
        a_cui_scroll_render
    );

    #[test]
    fn cui_scroll_render_boundary() {
        fakes::boundary_mapped(
            old_cui_scroll_render,
            new_cui_scroll_render,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_d968);
                let this = DATA_A;
                let thumb = DATA_A + 0x400;
                let track = DATA_A + 0x800;
                let vt1 = DATA_A + 0xc00;
                let vt2 = DATA_A + 0xd00;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, thumb, 0x40 / 4);
                fill(c, &mut r, track, 0x40 / 4);
                fill(c, &mut r, vt1, 0x100 / 4);
                fill(c, &mut r, vt2, 0x100 / 4);
                c.bus
                    .write32(this + 0x74, if seed % 5 == 0 { 0 } else { thumb });
                c.bus
                    .write32(this + 0x78, if seed % 3 == 0 { 0 } else { track });
                let f1 = (r.next_u32() & !0x40) | if seed & 1 != 0 { 0x40 } else { 0 };
                let f2 = (r.next_u32() & !0x40) | if seed & 2 != 0 { 0x40 } else { 0 };
                c.bus.write32(thumb + 0x14, f1);
                c.bus.write32(track + 0x14, f2);
                c.bus.write32(thumb + 8, vt1);
                c.bus.write32(track + 8, vt2);
                put_slot(c, vt1, 0x88, delta_for(seed / 3, &mut r));
                put_slot(c, vt2, 0x88, delta_for(seed / 3, &mut r));
                c.bus.write32(this + 0x44, r.edge_f32());
                c.bus.write32(this + 0x48, r.edge_f32());
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            script_map,
            &[],
        );
    }

    // --- cUIScroll_SetPartsVisible. ------------------------------------------------------------
    // Branches: null/non-null combinations of the first three parts (+0x7c, +0x80, +0x84); the
    // track (+0x78) and thumb (+0x74) always called; signed deltas; visible flag forwarded whole.

    pair_void!(
        old_ui_scroll_set_parts_visible,
        new_ui_scroll_set_parts_visible,
        ssx3_ee::s13::f_0039de68__generated,
        a_ui_scroll_set_parts_visible
    );

    #[test]
    fn ui_scroll_set_parts_visible_boundary() {
        fakes::boundary_mapped(
            old_ui_scroll_set_parts_visible,
            new_ui_scroll_set_parts_visible,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_de68);
                let this = DATA_A;
                fill(c, &mut r, this, 0x100 / 4);
                let offsets = [0x7c, 0x80, 0x84, 0x78, 0x74];
                for (i, off) in offsets.iter().enumerate() {
                    let obj = DATA_A + 0x400 + 0x100 * i as u32;
                    let vt = DATA_A + 0x1000 + 0x100 * i as u32;
                    fill(c, &mut r, obj, 0x40 / 4);
                    fill(c, &mut r, vt, 0x80 / 4);
                    let present = if i < 3 { (seed >> i) & 1 != 0 } else { true };
                    c.bus.write32(this + *off, if present { obj } else { 0 });
                    c.bus.write32(obj + 8, vt);
                    put_slot(c, vt, 0x48, delta_for(seed + i as u32, &mut r));
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ((seed as u64) & 1);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            script_map,
            &[],
        );
    }

    // --- cUISlider_Load. -----------------------------------------------------------------------
    // No branches: UIObject_Load gets the whole incoming (self, data), then stores 100 at +0x80
    // and 10 at +0x78.

    pair_void!(
        old_cui_slider_load,
        new_cui_slider_load,
        ssx3_ee::s13::f_0039dfb0__generated,
        a_cui_slider_load
    );

    #[test]
    fn cui_slider_load_boundary() {
        fakes::boundary(old_cui_slider_load, new_cui_slider_load, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0039_dfb0);
            let this = DATA_A;
            let data = DATA_A + 0x400;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, data, 0x40 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | data as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UIState_v13. --------------------------------------------------------------------------
    // No branches besides signed vtable deltas (0, +, -, 0x7ffc, -0x8000, random aligned); slot
    // +0x38 called with this+delta and argument 1; target vtable at +8.

    pair_void!(
        old_ui_state_v13,
        new_ui_state_v13,
        ssx3_ee::s13::f_0039e688__generated,
        a_ui_state_v13
    );

    #[test]
    fn ui_state_v13_boundary() {
        fakes::boundary_mapped(
            old_ui_state_v13,
            new_ui_state_v13,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_e688);
                let target = DATA_A;
                let vt = DATA_A + 0x400;
                fill(c, &mut r, target, 0x40 / 4);
                fill(c, &mut r, vt, 0x80 / 4);
                c.bus.write32(target + 8, vt);
                put_slot(c, vt, 0x38, delta_for(seed, &mut r));
                c.g[A0][0] = 0;
                c.g[A1][0] = high_bits(&mut r, seed) | target as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            script_map,
            &[],
        );
    }

    // --- UIState_AddScreen. --------------------------------------------------------------------
    // No branches: list pointer (self+0x24) and whole node lane forwarded to UIList_PushBack.

    pair_void!(
        old_ui_state_add_screen,
        new_ui_state_add_screen,
        ssx3_ee::s13::f_0039e758__generated,
        a_ui_state_add_screen
    );

    #[test]
    fn ui_state_add_screen_boundary() {
        fakes::boundary(
            old_ui_state_add_screen,
            new_ui_state_add_screen,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_e758);
                let this = DATA_A;
                let node = DATA_A + 0x400;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, node, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | node as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- UIObject_SetAnim. ---------------------------------------------------------------------
    // Branches: existing animation (+0xc) equal to incoming anim (no ClearAnim; whole-64
    // compare with high bits) vs different (ClearAnim called); mode masked to low byte, flags
    // masked to low 16 bits for UIAnim_SetPlayMode.

    pair_void!(
        old_ui_object_set_anim,
        new_ui_object_set_anim,
        ssx3_ee::s13::f_0039fcc8__generated,
        a_ui_object_set_anim
    );

    #[test]
    fn ui_object_set_anim_boundary() {
        fakes::boundary(
            old_ui_object_set_anim,
            new_ui_object_set_anim,
            36,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_fcc8);
                let this = DATA_A;
                let anim = DATA_A + 0x400;
                let old = DATA_A + 0x800;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, anim, 0x40 / 4);
                fill(c, &mut r, old, 0x40 / 4);
                let stored = if seed % 3 == 0 { old } else { anim };
                c.bus.write32(this + 0xc, stored);
                let mode = ((r.next_u32() & 0xffff_ff00) | (seed as u32 % 4)) as u64;
                let flags = ((r.next_u32() as u64) << 16) | (0x1234u64 + (seed as u64 & 0xff));
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | anim as u64;
                c.g[A2][0] = mode;
                c.g[A3][0] = flags;
            },
        );
    }

    // --- UIObject_ClearAnim. -------------------------------------------------------------------
    // Branches: animation pointer (+0xc) null (no call); non-null (vtable at anim+0x10 slot +8
    // called with this+delta and flag 3, then pointer cleared).

    pair_void!(
        old_ui_object_clear_anim,
        new_ui_object_clear_anim,
        ssx3_ee::s13::f_0039fd38__generated,
        a_ui_object_clear_anim
    );

    #[test]
    fn ui_object_clear_anim_boundary() {
        fakes::boundary_mapped(
            old_ui_object_clear_anim,
            new_ui_object_clear_anim,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_fd38);
                let this = DATA_A;
                let anim = DATA_A + 0x400;
                let vt = DATA_A + 0x800;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, anim, 0x40 / 4);
                fill(c, &mut r, vt, 0x40 / 4);
                c.bus
                    .write32(this + 0xc, if seed % 2 == 0 { 0 } else { anim });
                c.bus.write32(anim + 0x10, vt);
                put_slot(c, vt, 8, delta_for(seed / 2, &mut r));
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            script_map,
            &[],
        );
    }
}
