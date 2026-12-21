//! `uiscreen_2` (ui), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uiscreen-2`): UI object-record construction, screen object creation, screen
//! value lookup, the sound base constructor, the state shutdown/post-input hooks, the UI thread
//! destroy/replace helpers and the scroll-object loader.
//!
//! The screen, object and thread structures stay in guest RAM at their original addresses and
//! layouts, reached through the named offsets below; the UI object-record jump table lives at
//! `0x0049_3f70` and the object vtables at their real addresses. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (`a0`..`a3`),
//! forwarding every live lane the old body leaves set (same-unit calls included), so the call
//! logs match the generated bodies' and live lanes survive into the next call.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale `t0`..`t3` lanes (none of these callees takes them), the incidental `v0`
//! values of void leaves, and event back-edge delivery timing (native code charges no cycles,
//! so the 60 Hz boundary fixtures never make an event due). `UIScreen_CreateObject` keeps the
//! old zero-extension/sign-extension of loaded fields and the exact store/read order around its
//! virtual `initFromRec` and deleting-destructor calls. Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const OPERATOR_NEW_OBJECT: u32 = 0x0031_7d70;
const OPERATOR_NEW_ARRAY: u32 = 0x0031_7e30;
const MEM_FILL: u32 = 0x003e_6448;
const ICON_HANDLE_CTOR: u32 = 0x0021_ccc8;
const UI_OBJECT_CTOR: u32 = 0x0039_fb30;
const UI_LIST_CTOR: u32 = 0x0039_77e8;
const UI_LIST_BOX_CTOR: u32 = 0x0039_9768;
const UI_LIST_PUSH_BACK: u32 = 0x0039_7910;
const UI_LIST_NODE_UNLINK: u32 = 0x0039_7740;
const UI_LIST_DELETE_ALL: u32 = 0x0039_7948;
const UI_SCREEN_FIND: u32 = 0x0039_d860;
const UI_SCREEN_CREATE_OBJECT: u32 = 0x0039_d078;
const UI_SCREEN_GET_PRIMARY_THREAD: u32 = 0x0039_c7c0;
const UI_SCREEN_START_THREAD: u32 = 0x0039_c870;
const UI_THREAD_DESTROY: u32 = 0x0039_c518;
const UI_MENU_FLAGS_CTOR: u32 = 0x003a_5338;
const UI_PAIR_FLAGS_CTOR: u32 = 0x003a_5508;
const UI_TEXT_CTOR: u32 = 0x003a_0348;
const UI_TEXT_SCROLL_CTOR: u32 = 0x003a_1148;
const UI_VECTOR_CTOR: u32 = 0x003a_3280;
const UI_OBJECT_LOAD: u32 = 0x0039_fe00;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Screen fields.
const SCREEN_VALUES: u32 = 0x34;
const SCREEN_DATA: u32 = 0x38;
const SCREEN_OBJECTS: u32 = 0x3c;
const SCREEN_MANAGER: u32 = 0xd0;
const SCREEN_ROOT_LIST: u32 = 0xb4;
const SCREEN_MANAGER_VTABLE: u32 = 0x08;
const MANAGER_OBJECT_CREATED_SLOT: u32 = 0x90;

/// UIThread field: the object pointer at `+8`.
const THREAD_OBJECT: u32 = 0x08;

/// UI state fields.
const STATE_LIST: u32 = 0x24;

/// UI object-record layout.
const REC_TYPE: u32 = 0x00;
const REC_SIZE: u32 = 0x02;
const REC_ID: u32 = 0x04;
const REC_COUNT: u32 = 0x20;
const REC_BYTE_COUNT: u32 = 0x22;
const REC_HASHES: u32 = 0x24;
const REC_HASHES_SCROLL: u32 = 0x2c;

/// UIObject fields.
const OBJ_VTABLE: u32 = 0x08;
const OBJ_FLAGS: u32 = 0x14;
const OBJ_PARENT: u32 = 0x40;

/// Virtual slots (`{ i16 delta; i16; u32 fn }`) of `initFromRec` and the deleting destructor.
const VT_INIT: u32 = 0x50;
const VT_DELETE: u32 = 0x08;

/// Object vtables stored by `UIScreen_CreateObject`.
const VT_ICON: u32 = 0x0049_4aa8;
const VT_GROUP: u32 = 0x0049_49e8;
const VT_MENU: u32 = 0x0049_4928;
const VT_PAIR: u32 = 0x0049_4868;
const VT_PROGRESS: u32 = 0x0049_4408;
const VT_21: u32 = 0x0049_44c8;
const VT_16: u32 = 0x0049_4348;

/// Allocation tags and the shared allocation flags.
const TAG_GROUP: u32 = 0x0049_3f00;
const TAG_LIST_BOX: u32 = 0x0049_3f10;
const TAG_MENU: u32 = 0x004a_4790;
const TAG_PAIR: u32 = 0x004a_4798;
const TAG_16: u32 = 0x0049_3f40;
const TAG_TEXT: u32 = 0x004a_47a0;
const TAG_VECTOR: u32 = 0x0049_3f60;
const TAG_PROGRESS: u32 = 0x0049_3f20;
const TAG_TEXT_SCROLL: u32 = 0x0049_3f50;
const TAG_21: u32 = 0x0049_3f30;
const TAG_ICON: u32 = 0x004a_4788;
const TAG_SCREEN_OBJECTS: u32 = 0x0049_3ef0;
const ARENA_OBJECT_FLAGS: u32 = 0x2000_0000;

/// Back-edge heads of the loops (`event` resumes at the loop head).
const GROUP_CHILD_LOOP_HEAD: u32 = 0x0039_d178;
const MENU_CHILD_LOOP_HEAD: u32 = 0x0039_d278;
const SCROLL_CHILD_LOOP_HEAD: u32 = 0x0039_d680;
const CREATE_OBJECTS_LOOP_HEAD: u32 = 0x0039_cf48;
const CREATE_OBJECTS_MANAGER_LOOP_HEAD: u32 = 0x0039_cfa8;
const LOOKUP_LOOP_HEAD: u32 = 0x0039_c790;
const CREATE_BY_ID_LOOP_HEAD: u32 = 0x0039_d030;

/// `UISound` base vtable (`0x0047_0000 - 0x22a0`).
const SOUND_BASE_VTABLE: u32 = 0x0046_dd60;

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

/// Call `target` setting the lanes given in `set`; a `None` lane forwards the live register the
/// previous call left there, as the old body leaves that argument register untouched.
fn call_lanes(c: &mut Cpu, target: u32, set: [Option<u64>; 4]) -> R<u64> {
    let mut regs = [0u64; 8];
    for (i, lane) in set.into_iter().enumerate() {
        regs[i] = match lane {
            Some(v) => v,
            None => c.g[A0 + i][0],
        };
    }
    call_full(c, target, regs)
}

/// `operator new(size, tag, 0x20000000, 0)` returning the whole allocated object pointer.
fn alloc_obj(c: &mut Cpu, size: u64, tag: u32) -> R<u64> {
    call_lanes(
        c,
        OPERATOR_NEW_OBJECT,
        [
            Some(size),
            Some(sx(tag)),
            Some(ARENA_OBJECT_FLAGS as u64),
            Some(0),
        ],
    )
}

/// `UIObject_ctor(obj, screen, 0)`; `a3` stays live from the allocation.
fn object_ctor(c: &mut Cpu, obj: u64, screen: u64) -> R<()> {
    call_lanes(c, UI_OBJECT_CTOR, [Some(obj), Some(screen), Some(0), None])?;
    Ok(())
}

/// Store `vt` at `obj + 8` and call `target(sx(obj + member))`; the other argument lanes stay
/// live from the previous call.
fn call_member_ctor(c: &mut Cpu, obj: u64, vt: u32, member: u32, target: u32) -> R<()> {
    let o = obj as u32;
    let a0 = sx(o.wrapping_add(member));
    c.sw(o.wrapping_add(OBJ_VTABLE), vt as u64);
    call_lanes(c, target, [Some(a0), None, None, None])?;
    Ok(())
}

/// Call the object's `initFromRec(rec)` slot on vtable `vt` (whole `vt`, `obj` and `rec`).
fn init_from_rec(c: &mut Cpu, obj: u64, rec: u64, vt: u64) -> R<()> {
    let base = vt as u32;
    let delta = c.lh(base.wrapping_add(VT_INIT));
    let target = c.lw(base.wrapping_add(VT_INIT + 4));
    let a0 = sx((obj as u32).wrapping_add(delta as u32));
    call_lanes(c, target as u32, [Some(a0), Some(rec), None, None])?;
    Ok(())
}

/// Call the deleting destructor slot of `part` with `a1 = 3`; `a3` stays live from the previous
/// call and `a2` keeps the whole part pointer.
fn delete_part(c: &mut Cpu, part: u64) -> R<()> {
    let vt = c.lw((part as u32).wrapping_add(OBJ_VTABLE));
    let base = vt as u32;
    let delta = c.lh(base.wrapping_add(VT_DELETE));
    let target = c.lw(base.wrapping_add(VT_DELETE + 4));
    let a0 = sx((part as u32).wrapping_add(delta as u32));
    call_lanes(c, target as u32, [Some(a0), Some(3), Some(part), None])?;
    Ok(())
}

/// Where a child loop reads its count from the record.
#[derive(Clone, Copy)]
enum ChildCount {
    Word(u32),
    Byte(u32),
}

fn child_count(c: &mut Cpu, rec: u32, count: ChildCount) -> u64 {
    match count {
        ChildCount::Word(off) => c.lw(rec.wrapping_add(off)),
        ChildCount::Byte(off) => c.lbu(rec.wrapping_add(off)),
    }
}

/// Find/unlink/push-back child loop used by group, menu and text-scroll construction.
fn adopt_children(
    c: &mut Cpu,
    screen: u64,
    rec: u32,
    count: ChildCount,
    list: u32,
    hash_off: u32,
    obj: u64,
    loop_head: u32,
) -> R<()> {
    let mut hashes = sx(rec.wrapping_add(hash_off));
    let mut index: u64 = 0;
    loop {
        let hash = c.lw(hashes as u32);
        let child = call_lanes(c, UI_SCREEN_FIND, [Some(screen), Some(hash), None, None])?;
        if child != 0 {
            call_lanes(c, UI_LIST_NODE_UNLINK, [Some(child), None, None, None])?;
            c.sw((child as u32).wrapping_add(OBJ_PARENT), obj);
            let a0 = sx((obj as u32).wrapping_add(list));
            call_lanes(c, UI_LIST_PUSH_BACK, [Some(a0), Some(child), None, None])?;
        }
        let total = child_count(c, rec, count);
        index = sx((index as u32).wrapping_add(1));
        let more = index < total;
        hashes = sx((hashes as u32).wrapping_add(4));
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, loop_head);
        }
    }
    Ok(())
}

/// Two named parts (types 0x16, 0x19, 0x21): find each hash, unlink it, parent it to `obj` and
/// store it in `obj + slot`.
fn attach_two(
    c: &mut Cpu,
    screen: u64,
    rec: u32,
    obj: u64,
    hash0_off: u32,
    hash1_off: u32,
    slot0: u32,
    slot1: u32,
) -> R<()> {
    let o = obj as u32;
    let hash0 = c.lw(rec.wrapping_add(hash0_off));
    let part = call_lanes(c, UI_SCREEN_FIND, [Some(screen), Some(hash0), None, None])?;
    if part != 0 {
        call_lanes(c, UI_LIST_NODE_UNLINK, [Some(part), None, None, None])?;
        c.sw((part as u32).wrapping_add(OBJ_PARENT), obj);
        c.sw(o.wrapping_add(slot0), part);
    }
    let hash1 = c.lw(rec.wrapping_add(hash1_off));
    let part = call_lanes(c, UI_SCREEN_FIND, [Some(screen), Some(hash1), None, None])?;
    if part != 0 {
        call_lanes(c, UI_LIST_NODE_UNLINK, [Some(part), None, None, None])?;
        c.sw((part as u32).wrapping_add(OBJ_PARENT), obj);
        c.sw(o.wrapping_add(slot1), part);
    }
    Ok(())
}

// --- UIListNode_dtorBody / flag constructors. ---------------------------------------------------

/// `void UIListNode_dtorBody(cListNode* node)` (0x003a4868): unlink the node, forwarding all
/// incoming argument lanes unchanged.
pub fn ui_list_node_dtor_body(c: &mut Cpu, this_full: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call_full(c, UI_LIST_NODE_UNLINK, [this_full, a1, a2, a3, 0, 0, 0, 0])?;
    Ok(())
}

/// `UIMenuFlags* UIMenuFlags_ctor(UIMenuFlags* f)` (0x003a5338): clear the low nibble of the
/// flag byte and return the whole incoming object pointer.
pub fn ui_menu_flags_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let p = this_full as u32;
    let byte = c.lbu(p);
    c.sb(p, byte & 0xf0);
    this_full
}

/// `UIPairFlags* UIPairFlags_ctor(UIPairFlags* f)` (0x003a5508): mask the two flag bytes at
/// `+0` and `+1` down to their top two bits and return the whole incoming object pointer.
pub fn ui_pair_flags_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let p = this_full as u32;
    let b1 = c.lbu(p.wrapping_add(1));
    let b0 = c.lbu(p);
    c.sb(p.wrapping_add(1), b1 & 0xc0);
    c.sb(p, b0 & 0xc0);
    this_full
}

// --- UIScreen_CreateObject. --------------------------------------------------------------------

fn build_group(c: &mut Cpu, screen: u64, rec_full: u64, rec: u32) -> R<u64> {
    let obj = alloc_obj(c, 0x90, TAG_GROUP)?;
    object_ctor(c, obj, screen)?;
    call_member_ctor(c, obj, VT_GROUP, 0x74, UI_LIST_CTOR)?;
    if c.lw(rec.wrapping_add(REC_COUNT)) != 0 {
        adopt_children(
            c,
            screen,
            rec,
            ChildCount::Word(REC_COUNT),
            0x74,
            REC_HASHES,
            obj,
            GROUP_CHILD_LOOP_HEAD,
        )?;
    }
    let vt = c.lw((obj as u32).wrapping_add(OBJ_VTABLE));
    init_from_rec(c, obj, rec_full, vt)?;
    Ok(obj)
}

fn build_icon(c: &mut Cpu, screen: u64, rec_full: u64, _rec: u32) -> R<u64> {
    let obj = alloc_obj(c, 0x88, TAG_ICON)?;
    object_ctor(c, obj, screen)?;
    call_member_ctor(c, obj, VT_ICON, 0x74, ICON_HANDLE_CTOR)?;
    let o = obj as u32;
    let vt = c.lw(o.wrapping_add(OBJ_VTABLE));
    c.sw(o.wrapping_add(0x7c), 0);
    c.sw(o.wrapping_add(0x78), u64::MAX);
    init_from_rec(c, obj, rec_full, vt)?;
    Ok(obj)
}

fn build_list_box(c: &mut Cpu, screen: u64, rec_full: u64, _rec: u32) -> R<u64> {
    let allocated = alloc_obj(c, 0x31c, TAG_LIST_BOX)?;
    let obj = call_lanes(
        c,
        UI_LIST_BOX_CTOR,
        [Some(allocated), Some(screen), Some(0), None],
    )?;
    let vt = c.lw((obj as u32).wrapping_add(OBJ_VTABLE));
    init_from_rec(c, obj, rec_full, vt)?;
    Ok(obj)
}

fn build_menu(c: &mut Cpu, screen: u64, rec_full: u64, rec: u32) -> R<u64> {
    let obj = alloc_obj(c, 0xa8, TAG_MENU)?;
    object_ctor(c, obj, screen)?;
    call_member_ctor(c, obj, VT_GROUP, 0x74, UI_LIST_CTOR)?;
    call_member_ctor(c, obj, VT_MENU, 0x90, UI_MENU_FLAGS_CTOR)?;
    let o = obj as u32;
    let count = c.lbu(rec.wrapping_add(REC_COUNT));
    c.sb(o.wrapping_add(0xa4), 0xff);
    for off in [0x95, 0x96, 0x97, 0x98] {
        c.sb(o.wrapping_add(off), 0);
    }
    c.sw(o.wrapping_add(0x9c), 0);
    c.sw(o.wrapping_add(0xa0), 0);
    if count != 0 {
        adopt_children(
            c,
            screen,
            rec,
            ChildCount::Byte(REC_COUNT),
            0x74,
            REC_HASHES,
            obj,
            MENU_CHILD_LOOP_HEAD,
        )?;
    }
    let vt = c.lw(o.wrapping_add(OBJ_VTABLE));
    init_from_rec(c, obj, rec_full, vt)?;
    Ok(obj)
}

fn build_pair(c: &mut Cpu, screen: u64, rec_full: u64, rec: u32) -> R<u64> {
    let names = sx(rec.wrapping_add(REC_COUNT));
    let obj = alloc_obj(c, 0x80, TAG_PAIR)?;
    object_ctor(c, obj, screen)?;
    call_member_ctor(c, obj, VT_PAIR, 0x74, UI_PAIR_FLAGS_CTOR)?;
    let o = obj as u32;
    let flags = c.lw(o.wrapping_add(OBJ_FLAGS));
    let vt = c.lw(o.wrapping_add(OBJ_VTABLE));
    c.sw(o.wrapping_add(0x78), 0);
    c.sw(o.wrapping_add(0x7c), 0);
    c.sw(o.wrapping_add(OBJ_FLAGS), flags | 2);
    let base = vt as u32;
    let delta = c.lh(base.wrapping_add(VT_INIT));
    let target = c.lw(base.wrapping_add(VT_INIT + 4));
    let a0 = sx(o.wrapping_add(delta as u32));
    call_lanes(c, target as u32, [Some(a0), Some(rec_full), None, None])?;
    let hash1 = c.lw(names as u32);
    let first = call_lanes(c, UI_SCREEN_FIND, [Some(screen), Some(hash1), None, None])?;
    let mut force_a2 = None;
    if first != 0 {
        call_lanes(c, UI_LIST_NODE_UNLINK, [Some(first), None, None, None])?;
        c.sw((first as u32).wrapping_add(OBJ_PARENT), obj);
        let old = c.lw(o.wrapping_add(0x78));
        if old != 0 {
            delete_part(c, old)?;
        } else {
            force_a2 = Some(0);
        }
        c.sw(o.wrapping_add(0x78), first);
    }
    let hash2 = c.lw((names as u32).wrapping_add(4));
    let second = call_lanes(
        c,
        UI_SCREEN_FIND,
        [Some(screen), Some(hash2), force_a2, None],
    )?;
    if second != 0 {
        let part_flags = c.lw((second as u32).wrapping_add(OBJ_FLAGS));
        c.sw((second as u32).wrapping_add(OBJ_FLAGS), part_flags & !1u64);
        call_lanes(c, UI_LIST_NODE_UNLINK, [Some(second), None, None, None])?;
        c.sw((second as u32).wrapping_add(OBJ_PARENT), obj);
        let old = c.lw(o.wrapping_add(0x7c));
        if old != 0 {
            delete_part(c, old)?;
        }
        c.sw(o.wrapping_add(0x7c), second);
    }
    Ok(obj)
}

fn build_type16(c: &mut Cpu, screen: u64, rec_full: u64, rec: u32) -> R<u64> {
    let obj = alloc_obj(c, 0x90, TAG_16)?;
    object_ctor(c, obj, screen)?;
    let o = obj as u32;
    c.sw(o.wrapping_add(0x74), 0);
    c.sw(o.wrapping_add(0x78), 0);
    let delta = c.lh(VT_16.wrapping_add(VT_INIT));
    let target = c.lw(VT_16.wrapping_add(VT_INIT + 4));
    c.sw(o.wrapping_add(0x7c), 0);
    let a0 = sx(o.wrapping_add(delta as u32));
    c.sw(o.wrapping_add(0x80), 0);
    c.sw(o.wrapping_add(0x88), 0);
    c.sw(o.wrapping_add(0x8c), 0);
    c.sw(o.wrapping_add(OBJ_VTABLE), VT_16 as u64);
    call_lanes(c, target as u32, [Some(a0), Some(rec_full), None, None])?;
    attach_two(c, screen, rec, obj, REC_HASHES, 0x28, 0x88, 0x8c)?;
    Ok(obj)
}

fn build_text(c: &mut Cpu, screen: u64, rec_full: u64, _rec: u32) -> R<u64> {
    let allocated = alloc_obj(c, 0xbc, TAG_TEXT)?;
    let obj = call_lanes(
        c,
        UI_TEXT_CTOR,
        [Some(allocated), Some(screen), Some(0), None],
    )?;
    let vt = c.lw((obj as u32).wrapping_add(OBJ_VTABLE));
    init_from_rec(c, obj, rec_full, vt)?;
    Ok(obj)
}

fn build_vector(c: &mut Cpu, screen: u64, rec_full: u64, _rec: u32) -> R<u64> {
    let allocated = alloc_obj(c, 0x90, TAG_VECTOR)?;
    let obj = call_lanes(
        c,
        UI_VECTOR_CTOR,
        [Some(allocated), Some(screen), Some(0), None],
    )?;
    let vt = c.lw((obj as u32).wrapping_add(OBJ_VTABLE));
    init_from_rec(c, obj, rec_full, vt)?;
    Ok(obj)
}

fn build_progress(c: &mut Cpu, screen: u64, rec_full: u64, rec: u32) -> R<u64> {
    let obj = alloc_obj(c, 0x88, TAG_PROGRESS)?;
    object_ctor(c, obj, screen)?;
    let o = obj as u32;
    c.sw(o.wrapping_add(0x74), 0);
    c.sw(o.wrapping_add(0x78), 0);
    let delta = c.lh(VT_PROGRESS.wrapping_add(VT_INIT));
    let target = c.lw(VT_PROGRESS.wrapping_add(VT_INIT + 4));
    c.sw(o.wrapping_add(0x7c), 0);
    let a0 = sx(o.wrapping_add(delta as u32));
    c.sw(o.wrapping_add(0x80), 0);
    c.sw(o.wrapping_add(0x84), 0);
    c.sw(o.wrapping_add(OBJ_VTABLE), VT_PROGRESS as u64);
    call_lanes(c, target as u32, [Some(a0), Some(rec_full), None, None])?;
    attach_two(c, screen, rec, obj, REC_COUNT, REC_HASHES, 0x74, 0x78)?;
    Ok(obj)
}

fn build_text_scroll(c: &mut Cpu, screen: u64, rec_full: u64, rec: u32) -> R<u64> {
    let allocated = alloc_obj(c, 0xd0, TAG_TEXT_SCROLL)?;
    let obj = call_lanes(
        c,
        UI_TEXT_SCROLL_CTOR,
        [Some(allocated), Some(screen), Some(0), None],
    )?;
    let count = c.lbu(rec.wrapping_add(REC_BYTE_COUNT));
    if count != 0 {
        adopt_children(
            c,
            screen,
            rec,
            ChildCount::Byte(REC_BYTE_COUNT),
            0x8c,
            REC_HASHES_SCROLL,
            obj,
            SCROLL_CHILD_LOOP_HEAD,
        )?;
    }
    let vt = c.lw((obj as u32).wrapping_add(OBJ_VTABLE));
    init_from_rec(c, obj, rec_full, vt)?;
    Ok(obj)
}

fn build_type21(c: &mut Cpu, screen: u64, rec_full: u64, rec: u32) -> R<u64> {
    let obj = alloc_obj(c, 0xcc, TAG_21)?;
    object_ctor(c, obj, screen)?;
    let o = obj as u32;
    c.sw(o.wrapping_add(0x74), 0);
    c.sw(o.wrapping_add(0x78), 0);
    let delta = c.lh(VT_21.wrapping_add(VT_INIT));
    let target = c.lw(VT_21.wrapping_add(VT_INIT + 4));
    c.sw(o.wrapping_add(0x7c), 0);
    let a0 = sx(o.wrapping_add(delta as u32));
    c.sw(o.wrapping_add(0x80), 0);
    c.sw(o.wrapping_add(0x84), 0);
    c.sw(o.wrapping_add(0x88), 0);
    c.sw(o.wrapping_add(0xc0), 0);
    c.sw(o.wrapping_add(0xc4), 0);
    c.sw(o.wrapping_add(0xc8), 0);
    c.sb(o.wrapping_add(0x8c), 0);
    c.sb(o.wrapping_add(0xa5), 0);
    c.sw(o.wrapping_add(OBJ_VTABLE), VT_21 as u64);
    call_lanes(c, target as u32, [Some(a0), Some(rec_full), None, None])?;
    attach_two(c, screen, rec, obj, REC_COUNT, REC_HASHES, 0x74, 0x78)?;
    Ok(obj)
}

/// `cUIThing* UIScreen_CreateObject(UIScreen* self, Rec* rec)` (0x0039d078): build the UI object
/// the record's halfword at `+0` describes (`0x10..=0x21`), initialise it from the record and
/// adopt the named child objects; returns 0 for the record types without an object.
pub fn ui_screen_create_object(c: &mut Cpu, screen_full: u64, rec_full: u64) -> R<u64> {
    let rec = rec_full as u32;
    let ty = c.lhu(rec.wrapping_add(REC_TYPE)) as u32;
    match ty {
        0x10 => build_group(c, screen_full, rec_full, rec),
        0x11 => build_icon(c, screen_full, rec_full, rec),
        0x12 => build_list_box(c, screen_full, rec_full, rec),
        0x13 => build_menu(c, screen_full, rec_full, rec),
        0x15 => build_pair(c, screen_full, rec_full, rec),
        0x16 => build_type16(c, screen_full, rec_full, rec),
        0x17 => build_text(c, screen_full, rec_full, rec),
        0x18 => build_vector(c, screen_full, rec_full, rec),
        0x19 => build_progress(c, screen_full, rec_full, rec),
        0x20 => build_text_scroll(c, screen_full, rec_full, rec),
        0x21 => build_type21(c, screen_full, rec_full, rec),
        _ => Ok(0),
    }
}

// --- UIScreen_CreateObjects. -------------------------------------------------------------------

/// `void UIScreen_CreateObjects(UIScreen* screen)` (0x0039ced0): allocate the object-pointer
/// array from the record block, build each record's object (storing its id at `obj+0x38` and
/// appending it to the root list), then notify the screen manager's slot 0x90 for every created
/// object.
pub fn ui_screen_create_objects(c: &mut Cpu, screen_full: u64) -> R<()> {
    let screen = screen_full as u32;
    let data = c.lw(screen.wrapping_add(SCREEN_DATA));
    let count = c.lw(data as u32);
    let mut record = sx((data as u32).wrapping_add(4));
    if count != 0 {
        let size = sx((count as u32) << 2);
        let array = call_lanes(
            c,
            OPERATOR_NEW_ARRAY,
            [
                Some(size),
                Some(sx(TAG_SCREEN_OBJECTS)),
                Some(ARENA_OBJECT_FLAGS as u64),
                Some(0),
            ],
        )?;
        let data2 = c.lw(screen.wrapping_add(SCREEN_DATA));
        c.sw(screen.wrapping_add(SCREEN_OBJECTS), array);
        let bytes = sx((c.lw(data2 as u32) as u32) << 2);
        call_lanes(c, MEM_FILL, [Some(array), Some(0), Some(bytes), None])?;
    }
    let data = c.lw(screen.wrapping_add(SCREEN_DATA));
    let count = c.lw(data as u32);
    if count != 0 {
        let mut index: u64 = 0;
        let mut array_ptr = c.lw(screen.wrapping_add(SCREEN_OBJECTS));
        loop {
            let obj = call_lanes(
                c,
                UI_SCREEN_CREATE_OBJECT,
                [Some(screen_full), Some(record), None, None],
            )?;
            if obj != 0 {
                c.sw(array_ptr as u32, obj);
                array_ptr = sx((array_ptr as u32).wrapping_add(4));
                let id = c.lw((record as u32).wrapping_add(REC_ID));
                let root = sx(screen.wrapping_add(SCREEN_ROOT_LIST));
                c.sw((obj as u32).wrapping_add(0x38), id);
                call_lanes(c, UI_LIST_PUSH_BACK, [Some(root), Some(obj), None, None])?;
            }
            let data_now = c.lw(screen.wrapping_add(SCREEN_DATA));
            let step = c.lhu((record as u32).wrapping_add(REC_SIZE));
            index = sx((index as u32).wrapping_add(1));
            let total = c.lw(data_now as u32);
            let more = index < total;
            record = sx((record as u32).wrapping_add(step as u32));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, CREATE_OBJECTS_LOOP_HEAD);
            }
        }
    }
    let data = c.lw(screen.wrapping_add(SCREEN_DATA));
    let count = c.lw(data as u32);
    if count != 0 {
        let mut index: u64 = 0;
        loop {
            let array = c.lw(screen.wrapping_add(SCREEN_OBJECTS));
            let entry = sx((sx((index as u32) << 2) as u32).wrapping_add(array as u32));
            let obj = c.lw(entry as u32);
            if obj != 0 {
                let manager = c.lw(screen.wrapping_add(SCREEN_MANAGER));
                let vt = c.lw((manager as u32).wrapping_add(SCREEN_MANAGER_VTABLE));
                let base = vt as u32;
                let delta = c.lh(base.wrapping_add(MANAGER_OBJECT_CREATED_SLOT));
                let target = c.lw(base.wrapping_add(MANAGER_OBJECT_CREATED_SLOT + 4));
                let a0 = sx((manager as u32).wrapping_add(delta as u32));
                call_lanes(c, target as u32, [Some(a0), Some(obj), Some(manager), None])?;
            }
            let data_now = c.lw(screen.wrapping_add(SCREEN_DATA));
            index = sx((index as u32).wrapping_add(1));
            let total = c.lw(data_now as u32);
            if !(index < total) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, CREATE_OBJECTS_MANAGER_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

// --- UIScreen_LookupValue. ---------------------------------------------------------------------

/// `u16 UIScreen_LookupValue(UIScreen* screen, u32 key)` (0x0039c778): walk the value table at
/// `screen + 0x34` (count then `{key, stride, value}` entries) and return the 16-bit value of
/// the first entry whose whole 64-bit key matches, or `0xffff`.
pub fn uiscreen_lookup_value(c: &mut Cpu, screen_full: u64, key_full: u64) -> u64 {
    let screen = screen_full as u32;
    let table = c.lw(screen.wrapping_add(SCREEN_VALUES));
    let mut entry = sx((table as u32).wrapping_add(4));
    let count = c.lw(table as u32);
    if count == 0 {
        return 0xffff;
    }
    let mut index: u64 = 0;
    loop {
        let key = c.lw(entry as u32);
        if key != key_full {
            let stride = c.lw((entry as u32).wrapping_add(4));
            index = sx((index as u32).wrapping_add(1));
            let more = index < count;
            entry = sx((entry as u32).wrapping_add(stride as u32));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, LOOKUP_LOOP_HEAD);
            }
        } else {
            return c.lhu((entry as u32).wrapping_add(8));
        }
    }
    0xffff
}

// --- UISound_BaseCtor / UIState hooks. ----------------------------------------------------------

/// `UISound* UISound_BaseCtor(UISound* this)` (0x0039e288): store the base vtable at `+0` and
/// return the whole incoming `this`.
pub fn ui_sound_base_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    c.sw(this_full as u32, SOUND_BASE_VTABLE as u64);
    this_full
}

/// `void UIState_Shutdown(cUIState* self)` (0x0039e4a0): delete all entries of the state's UI
/// list at `+0x24`, forwarding the remaining incoming lanes.
pub fn ui_state_shutdown(c: &mut Cpu, this_full: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    let list = sx((this_full as u32).wrapping_add(STATE_LIST));
    call_full(c, UI_LIST_DELETE_ALL, [list, a1, a2, a3, 0, 0, 0, 0])?;
    Ok(())
}

/// `void UIState_PostInput(cUIState* self, cUIInput* input)` (0x0039e508): empty.
pub fn ui_state_post_input(_c: &mut Cpu) {}

/// `UIScreen_ThreadNopC` (0x0039ce90): empty thread command.
pub fn oc815_ui_screen_thread_nop_c(_c: &mut Cpu) {}

// --- UIThread_Destroy / UIScreen_ReplaceThread. -------------------------------------------------

/// `void UIThread_Destroy(UIThread* t)` (0x0039c518): unlink the thread (forwarding all incoming
/// lanes), then for a non-null whole `this` call the slot at `*(t+8)+0xc` with `this = t + delta`
/// (delta at `*(t+8)+8`) and `a1 = 3`.
pub fn ui_thread_destroy(c: &mut Cpu, this_full: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call_full(c, UI_LIST_NODE_UNLINK, [this_full, a1, a2, a3, 0, 0, 0, 0])?;
    if this_full != 0 {
        let slot = c.lw((this_full as u32).wrapping_add(THREAD_OBJECT));
        let base = slot as u32;
        let delta = c.lh(base.wrapping_add(VT_DELETE));
        let target = c.lw(base.wrapping_add(VT_DELETE + 4));
        let a0 = sx((this_full as u32).wrapping_add(delta as u32));
        call_lanes(c, target as u32, [Some(a0), Some(3), None, None])?;
    }
    Ok(())
}

/// `void UIScreen_ReplaceThread(UIScreen* s, u16 flags)` (0x0039c820): destroy the screen's
/// primary thread if any, then start a new thread with the masked flags and a zero argument.
pub fn ui_screen_replace_thread(
    c: &mut Cpu,
    screen_full: u64,
    flags_full: u64,
    a2: u64,
    a3: u64,
) -> R<()> {
    let masked = flags_full & 0xffff;
    let primary = call_lanes(
        c,
        UI_SCREEN_GET_PRIMARY_THREAD,
        [Some(screen_full), Some(flags_full), Some(a2), Some(a3)],
    )?;
    if primary != 0 {
        call_lanes(c, UI_THREAD_DESTROY, [Some(primary), None, None, None])?;
    }
    call_lanes(
        c,
        UI_SCREEN_START_THREAD,
        [Some(screen_full), Some(masked), Some(0), None],
    )?;
    Ok(())
}

/// `UIScreen_ThreadNopA` (0x0039cd90): empty thread command.
pub fn ui_screen_thread_nop_a(_c: &mut Cpu) {}

/// `UIScreen_ThreadNopB` (0x0039cd98): empty thread command.
pub fn ui_screen_thread_nop_b(_c: &mut Cpu) {}

// --- UIScreen_CreateObjectById / cUIScroll_Load. ------------------------------------------------

/// `void* UIScreen_CreateObjectById(UIScreen* s, u32 id)` (0x0039d008): walk the record block at
/// `s+0x38` by its halfword strides; on a whole 64-bit id match create the object, store the id
/// at `+0x38` and return the whole object pointer, else 0.
pub fn ui_screen_create_object_by_id(c: &mut Cpu, screen_full: u64, id_full: u64) -> R<u64> {
    let screen = screen_full as u32;
    let data = c.lw(screen.wrapping_add(SCREEN_DATA));
    let count = c.lw(data as u32);
    let mut entry = sx((data as u32).wrapping_add(4));
    if count != 0 {
        let mut index: u64 = 0;
        loop {
            let id = c.lw((entry as u32).wrapping_add(REC_ID));
            if id == id_full {
                let a2 = sx(index as u32);
                let obj = call_lanes(
                    c,
                    UI_SCREEN_CREATE_OBJECT,
                    [Some(screen_full), Some(entry), Some(a2), Some(screen_full)],
                )?;
                c.sw((obj as u32).wrapping_add(0x38), id_full);
                return Ok(obj);
            }
            let data_now = c.lw(screen.wrapping_add(SCREEN_DATA));
            index = sx((index as u32).wrapping_add(1));
            let size = c.lhu((entry as u32).wrapping_add(REC_SIZE));
            let total = c.lw(data_now as u32);
            let more = index < total;
            entry = sx((entry as u32).wrapping_add(size as u32));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, CREATE_BY_ID_LOOP_HEAD);
            }
        }
    }
    Ok(0)
}

/// `void cUIScroll_Load(void* s)` (0x0039d948): forward to `UIObject_Load`, preserving all four
/// incoming argument lanes.
pub fn c_ui_scroll_load(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call_full(c, UI_OBJECT_LOAD, [a0, a1, a2, a3, 0, 0, 0, 0])?;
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

fn a_ui_list_node_dtor_body(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_node_dtor_body(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_ui_menu_flags_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_menu_flags_ctor(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_ui_pair_flags_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_pair_flags_ctor(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_ui_screen_create_object(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_create_object(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ui_screen_create_objects(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_create_objects(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_uiscreen_lookup_value(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = uiscreen_lookup_value(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, Ok(v));
}

fn a_ui_sound_base_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_sound_base_ctor(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_ui_state_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_state_shutdown(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_ui_state_post_input(c: &mut Cpu) {
    ui_state_post_input(c);
    ret(c);
}

fn a_oc815_ui_screen_thread_nop_c(c: &mut Cpu) {
    oc815_ui_screen_thread_nop_c(c);
    ret(c);
}

fn a_ui_thread_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_thread_destroy(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_ui_screen_replace_thread(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_replace_thread(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_ui_screen_thread_nop_a(c: &mut Cpu) {
    ui_screen_thread_nop_a(c);
    ret(c);
}

fn a_ui_screen_thread_nop_b(c: &mut Cpu) {
    ui_screen_thread_nop_b(c);
    ret(c);
}

fn a_ui_screen_create_object_by_id(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_create_object_by_id(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_ui_scroll_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_scroll_load(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_4868, a_ui_list_node_dtor_body, "UIListNode_dtorBody"),
    (0x003a_5338, a_ui_menu_flags_ctor, "UIMenuFlags_ctor"),
    (0x003a_5508, a_ui_pair_flags_ctor, "UIPairFlags_ctor"),
    (
        0x0039_d078,
        a_ui_screen_create_object,
        "UIScreen_CreateObject",
    ),
    (
        0x0039_ced0,
        a_ui_screen_create_objects,
        "UIScreen_CreateObjects",
    ),
    (0x0039_c778, a_uiscreen_lookup_value, "UIScreen_LookupValue"),
    (0x0039_e288, a_ui_sound_base_ctor, "UISound_BaseCtor"),
    (0x0039_e4a0, a_ui_state_shutdown, "UIState_Shutdown"),
    (0x0039_e508, a_ui_state_post_input, "UIState_PostInput"),
    (
        0x0039_ce90,
        a_oc815_ui_screen_thread_nop_c,
        "UIScreen_ThreadNopC",
    ),
    (0x0039_c518, a_ui_thread_destroy, "UIThread_Destroy"),
    (
        0x0039_c820,
        a_ui_screen_replace_thread,
        "UIScreen_ReplaceThread",
    ),
    (0x0039_cd90, a_ui_screen_thread_nop_a, "UIScreen_ThreadNopA"),
    (0x0039_cd98, a_ui_screen_thread_nop_b, "UIScreen_ThreadNopB"),
    (
        0x0039_d008,
        a_ui_screen_create_object_by_id,
        "UIScreen_CreateObjectById",
    ),
    (0x0039_d948, a_c_ui_scroll_load, "cUIScroll_Load"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uiscreen_2`).
    const GATE: u32 = DATA + 0x4080;
    const MAGIC: u32 = 0x5e28_000b;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX + 0x3f000;

    const CFG: u32 = FIX;
    const FIND_IDX: u32 = CFG;
    const FIND_RESULTS: u32 = CFG + 0x10;
    const CREATE_IDX: u32 = CFG + 0x40;
    const CREATE_RESULTS: u32 = CFG + 0x50;
    const PRIMARY_RESULT: u32 = CFG + 0xa0;

    const SCREEN: u32 = FIX + 0x1000;
    const REC: u32 = FIX + 0x2000;
    const TABLE: u32 = FIX + 0x3000;
    const DATA_BLOCK: u32 = FIX + 0x4000;
    const CHILDREN: u32 = FIX + 0x8000;
    const OBJ: u32 = FIX + 0x10000;
    const OLD_PART0: u32 = FIX + 0x10400;
    const OLD_PART1: u32 = FIX + 0x10500;
    const FAKE_VT: u32 = FIX + 0x11000;
    const ARRAY: u32 = FIX + 0x12000;
    const MANAGER: u32 = FIX + 0x14000;
    const MANAGER_VT: u32 = FIX + 0x15000;
    const OBJ_POOL: u32 = FIX + 0x16000;

    const UCS_TABLE: u32 = 0x0049_3f70;
    const UCS_JUMP: [u32; 18] = [
        0x0039_d124,
        0x0039_d0cc,
        0x0039_d1c4,
        0x0039_d1f4,
        0x0039_d730,
        0x0039_d2c4,
        0x0039_d554,
        0x0039_d60c,
        0x0039_d6e4,
        0x0039_d3d4,
        0x0039_d730,
        0x0039_d730,
        0x0039_d730,
        0x0039_d730,
        0x0039_d730,
        0x0039_d730,
        0x0039_d63c,
        0x0039_d488,
    ];

    const PAIR_INIT_TARGET: u32 = fakes::FAKE + 0x100 + 0x20 * 3;
    const FAKE_OBJ_INIT_TARGET: u32 = fakes::FAKE + 0x180;
    const FAKE_OBJ_DELETE_TARGET: u32 = fakes::FAKE + 0x190;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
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

    // --- Gated fake callees. -------------------------------------------------------------------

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
        fake_alloc_object s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            c.g[V0][0] = OBJ as u64;
        };
        fake_alloc_array s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            c.g[V0][0] = ARRAY as u64;
        };
        fake_mem_fill s14 OVERRIDE_003E6448 f_003e6448__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_icon_handle_ctor s05 OVERRIDE_0021CCC8 f_0021ccc8__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_object_ctor s13 OVERRIDE_0039FB30 f_0039fb30__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_list_ctor s13 OVERRIDE_003977E8 f_003977e8__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_find s13 OVERRIDE_0039D860 f_0039d860__generated |c| {
            let idx = c.bus.read32(FIND_IDX);
            let found = c.bus.read32(FIND_RESULTS + 4 * (idx & 7));
            c.bus.write32(FIND_IDX, idx.wrapping_add(1));
            c.g[V0][0] = sx(found);
        };
        fake_unlink s13 OVERRIDE_00397740 f_00397740__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_push_back s13 OVERRIDE_00397910 f_00397910__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_list_box_ctor s13 OVERRIDE_00399768 f_00399768__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_menu_flags_ctor s13 OVERRIDE_003A5338 f_003a5338__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_pair_flags_ctor s13 OVERRIDE_003A5508 f_003a5508__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_text_ctor s13 OVERRIDE_003A0348 f_003a0348__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_text_scroll_ctor s13 OVERRIDE_003A1148 f_003a1148__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_vector_ctor s13 OVERRIDE_003A3280 f_003a3280__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_delete_all s13 OVERRIDE_00397948 f_00397948__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_primary_thread s13 OVERRIDE_0039C7C0 f_0039c7c0__generated |c| {
            let v = c.bus.read32(PRIMARY_RESULT);
            c.g[V0][0] = sx(v);
        };
        fake_start_thread s13 OVERRIDE_0039C870 f_0039c870__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_thread_destroy s13 OVERRIDE_0039C518 f_0039c518__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_create_object s13 OVERRIDE_0039D078 f_0039d078__generated |c| {
            let idx = c.bus.read32(CREATE_IDX);
            let found = c.bus.read32(CREATE_RESULTS + 4 * (idx & 15));
            c.bus.write32(CREATE_IDX, idx.wrapping_add(1));
            c.g[V0][0] = sx(found);
        };
        fake_object_load s13 OVERRIDE_0039FE00 f_0039fe00__generated |c| {
            c.g[V0][0] = 0;
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..0x40u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        c.bus.write64(RESULT, 0);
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

    // --- UIListNode_dtorBody. -----------------------------------------------------------------
    // Straight line: one Unlink call forwarding all four incoming lanes whole.

    pair_void!(
        old_ui_list_node_dtor_body,
        new_ui_list_node_dtor_body,
        ssx3_ee::s13::f_003a4868__generated,
        a_ui_list_node_dtor_body
    );

    #[test]
    fn ui_list_node_dtor_body_boundary() {
        const ENTRY: u32 = 0x003a_4868;
        fakes::boundary(
            old_ui_list_node_dtor_body,
            new_ui_list_node_dtor_body,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let node = FIX + 0x5000;
                fill(c, &mut r, node, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | node as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- UIMenuFlags_ctor / UIPairFlags_ctor. -------------------------------------------------
    // Leaf masks: low nibble cleared / top two bits of both flag bytes kept; whole pointer
    // returned with high bits.

    pair!(
        old_ui_menu_flags_ctor,
        new_ui_menu_flags_ctor,
        ssx3_ee::s13::f_003a5338__generated,
        a_ui_menu_flags_ctor
    );

    #[test]
    fn ui_menu_flags_ctor_boundary() {
        const ENTRY: u32 = 0x003a_5338;
        fakes::boundary_mapped(
            old_ui_menu_flags_ctor,
            new_ui_menu_flags_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let obj = FIX + 0x5000;
                fill(c, &mut r, obj, 0x10 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ui_pair_flags_ctor,
        new_ui_pair_flags_ctor,
        ssx3_ee::s13::f_003a5508__generated,
        a_ui_pair_flags_ctor
    );

    #[test]
    fn ui_pair_flags_ctor_boundary() {
        const ENTRY: u32 = 0x003a_5508;
        fakes::boundary_mapped(
            old_ui_pair_flags_ctor,
            new_ui_pair_flags_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let obj = FIX + 0x5000;
                fill(c, &mut r, obj, 0x10 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIScreen_CreateObject. ---------------------------------------------------------------
    // Branches: all 18 jump-table entries (0x10..=0x21: group/icon/list box/menu/no-object/
    // pair/type16/text/vector/progress/no-objects/text-scroll/type21), types outside the table
    // (0x22, 0x03, 0xfff0, 0x0100 ...); child counts 0 and 1..3 with hit/miss mixes (all miss,
    // all hit, alternating); pair old-part deleting-destructor slot both zero and non-zero; signed
    // vtable deltas; whole high bits in screen/record and live lanes forwarded.

    const PAIR_OLD_PARTS: u32 = CFG + 0x80;

    fn pair_init_miss(c: &mut Cpu, pc: u32) {
        fakes::fake_call(c, pc);
        if pc == PAIR_INIT_TARGET && c.bus.read32(PAIR_OLD_PARTS) != 0 {
            c.bus.write32(OBJ.wrapping_add(0x78), OLD_PART0);
            c.bus.write32(OBJ.wrapping_add(0x7c), OLD_PART1);
        }
    }

    fn setup_create_object(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = prepare(c, seed, 0x0039_d078);
        c.hooks.miss = pair_init_miss;

        for (i, &entry) in UCS_JUMP.iter().enumerate() {
            put32(c, UCS_TABLE + 4 * i as u32, entry);
        }
        let vtables = [
            (VT_ICON, 0),
            (VT_GROUP, 1),
            (VT_MENU, 2),
            (VT_PAIR, 3),
            (VT_PROGRESS, 4),
            (VT_21, 5),
            (VT_16, 6),
        ];
        for (vt, i) in vtables {
            let delta = match (seed as usize + i) % 6 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                4 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            } as u16;
            put16(c, vt + VT_INIT, delta);
            put32(c, vt + VT_INIT + 4, fakes::FAKE + 0x100 + 0x20 * i as u32);
            put16(c, vt + VT_DELETE, delta);
            put32(c, vt + VT_DELETE + 4, fakes::FAKE + 0x200 + 0x20 * i as u32);
        }
        put16(c, FAKE_VT + VT_INIT, 0);
        put32(c, FAKE_VT + VT_INIT + 4, FAKE_OBJ_INIT_TARGET);
        put16(c, FAKE_VT + VT_DELETE, 4);
        put32(c, FAKE_VT + VT_DELETE + 4, FAKE_OBJ_DELETE_TARGET);

        fill(c, &mut r, SCREEN, 0x200 / 4);
        fill(c, &mut r, REC, 0x100 / 4);
        fill(c, &mut r, OBJ, 0x200 / 4);
        put32(c, OBJ + OBJ_VTABLE, FAKE_VT);
        fill(c, &mut r, OLD_PART0, 0x40 / 4);
        fill(c, &mut r, OLD_PART1, 0x40 / 4);
        put32(c, OLD_PART0 + OBJ_VTABLE, FAKE_VT);
        put32(c, OLD_PART1 + OBJ_VTABLE, FAKE_VT);
        for i in 0..8u32 {
            let child = CHILDREN + 0x80 * i;
            fill(c, &mut r, child, 0x60 / 4);
        }

        let index = seed % 24;
        let ty: u16 = match index {
            0..=17 => (0x10 + index) as u16,
            18 => 0x22,
            19 => 0x14,
            20 => 0x03,
            21 => 0xfff0,
            22 => 0x0100,
            _ => 0x0000,
        };
        let k = seed / 24;
        let count = (k % 4) as u32;
        let mode = (k / 4) % 4;
        put16(c, REC, ty);
        put32(c, REC + REC_COUNT, count);
        put8(c, REC + REC_BYTE_COUNT, count as u8);
        put32(c, REC + REC_HASHES, r.next_u32());
        put32(c, REC + 0x28, r.next_u32());
        put32(c, REC + REC_HASHES_SCROLL, r.next_u32());
        put32(c, REC + 0x30, r.next_u32());
        put32(c, PAIR_OLD_PARTS, count % 2);

        for i in 0..8u32 {
            let idx = i;
            let found = match mode {
                0 => 0,
                1 => CHILDREN + 0x80 * (idx % 8),
                2 => {
                    if idx % 2 == 0 {
                        CHILDREN + 0x80 * (idx % 8)
                    } else {
                        0
                    }
                }
                _ => {
                    if idx % 2 == 1 {
                        CHILDREN + 0x80 * (idx % 8)
                    } else {
                        0
                    }
                }
            };
            put32(c, FIND_RESULTS + 4 * i, found);
        }
        put32(c, FIND_IDX, 0);

        c.g[A0][0] = high_bits(&mut r, seed) | SCREEN as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | REC as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        r
    }

    pair!(
        old_ui_screen_create_object,
        new_ui_screen_create_object,
        ssx3_ee::s13::f_0039d078__generated,
        a_ui_screen_create_object
    );

    #[test]
    fn ui_screen_create_object_boundary() {
        fakes::boundary(
            old_ui_screen_create_object,
            new_ui_screen_create_object,
            384,
            &|c, seed| {
                let _ = setup_create_object(c, seed);
            },
        );
    }

    // --- UIScreen_CreateObjects. --------------------------------------------------------------
    // Branches: record count 0 (no allocation, no loops), 1..4 with record stride 0x10/0x18;
    // CreateObject success/null mixes (allocation array entries and root-list push), second pass
    // entries null vs manager virtual slot 0x90; whole screen pointer forwarded.

    fn setup_create_objects(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = prepare(c, seed, 0x0039_ced0);
        fill(c, &mut r, SCREEN, 0x200 / 4);
        fill(c, &mut r, DATA_BLOCK, 0x1000 / 4);
        for i in 0..0x400u32 {
            put32(c, ARRAY + 4 * i, 0);
        }
        for k in 0..4u32 {
            let obj = OBJ_POOL + 0x100 * k;
            fill(c, &mut r, obj, 0x40 / 4);
        }
        put32(c, SCREEN + SCREEN_DATA, DATA_BLOCK);
        let n = seed % 5;
        let rec_size: u32 = if seed % 2 == 0 { 0x10 } else { 0x18 };
        put32(c, DATA_BLOCK, n);
        for i in 0..n {
            let rec = DATA_BLOCK + 4 + rec_size * i;
            put16(c, rec + 2, rec_size as u16);
            put32(c, rec + REC_ID, r.next_u32());
        }
        for i in 0..16u32 {
            let obj = if r.next_u32() % 4 == 0 {
                0
            } else {
                OBJ_POOL + 0x100 * (i % 4)
            };
            put32(c, CREATE_RESULTS + 4 * i, obj);
        }
        put32(c, CREATE_IDX, 0);
        let manager = MANAGER;
        put32(c, SCREEN + SCREEN_MANAGER, manager);
        put32(c, manager + SCREEN_MANAGER_VTABLE, MANAGER_VT);
        for i in 0..2u32 {
            let delta = ((seed + i) % 5 * 4) as u16;
            put16(c, MANAGER_VT + MANAGER_OBJECT_CREATED_SLOT, delta);
            put32(
                c,
                MANAGER_VT + MANAGER_OBJECT_CREATED_SLOT + 4,
                fakes::FAKE + 0x300 + 0x10 * i,
            );
        }
        c.g[A0][0] = high_bits(&mut r, seed) | SCREEN as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        r
    }

    pair_void!(
        old_ui_screen_create_objects,
        new_ui_screen_create_objects,
        ssx3_ee::s13::f_0039ced0__generated,
        a_ui_screen_create_objects
    );

    #[test]
    fn ui_screen_create_objects_boundary() {
        fakes::boundary(
            old_ui_screen_create_objects,
            new_ui_screen_create_objects,
            120,
            &|c, seed| {
                let _ = setup_create_objects(c, seed);
            },
        );
    }

    // --- UIScreen_LookupValue. -----------------------------------------------------------------
    // Leaf: empty table (returns 0xffff), key found at each entry (strides 0xc..0x18), full-scan
    // miss, negative key sign-extended match and high-bit mismatch (whole 64-bit compare).

    pair!(
        old_uiscreen_lookup_value,
        new_uiscreen_lookup_value,
        ssx3_ee::s13::f_0039c778__generated,
        a_uiscreen_lookup_value
    );

    #[test]
    fn uiscreen_lookup_value_boundary() {
        const ENTRY: u32 = 0x0039_c778;
        fakes::boundary_mapped(
            old_uiscreen_lookup_value,
            new_uiscreen_lookup_value,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SCREEN, 0x80 / 4);
                fill(c, &mut r, TABLE, 0x400 / 4);
                put32(c, SCREEN + SCREEN_VALUES, TABLE);
                let count = seed % 6;
                put32(c, TABLE, count);
                let mut keys = [0u32; 5];
                let mut p = TABLE + 4;
                for i in 0..count {
                    let stride = 0xc + 4 * (r.next_u32() % 4);
                    let key = if i == 1 && seed % 2 == 0 {
                        0x8000_0001
                    } else {
                        0x100 + i
                    };
                    keys[i as usize] = key;
                    put32(c, p, key);
                    put32(c, p + 4, stride);
                    put32(c, p + 8, r.next_u32());
                    p += stride;
                }
                let idx = if count > 0 {
                    ((seed / 6) % count) as usize
                } else {
                    0
                };
                let wanted = match (seed / 6) % 4 {
                    0 => 0x100 + count as u64,
                    1 => sx(keys[idx]),
                    2 => 0x1_0000_0000u64 | keys[idx] as u64,
                    _ => sx(0x200 + (seed % 3)),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | SCREEN as u64;
                c.g[A1][0] = wanted;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UISound_BaseCtor / no-op hooks. ------------------------------------------------------

    pair!(
        old_ui_sound_base_ctor,
        new_ui_sound_base_ctor,
        ssx3_ee::s13::f_0039e288__generated,
        a_ui_sound_base_ctor
    );

    #[test]
    fn ui_sound_base_ctor_boundary() {
        const ENTRY: u32 = 0x0039_e288;
        fakes::boundary_mapped(
            old_ui_sound_base_ctor,
            new_ui_sound_base_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let obj = FIX + 0x5000;
                fill(c, &mut r, obj, 0x10 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_void!(
        old_ui_state_shutdown,
        new_ui_state_shutdown,
        ssx3_ee::s13::f_0039e4a0__generated,
        a_ui_state_shutdown
    );

    #[test]
    fn ui_state_shutdown_boundary() {
        const ENTRY: u32 = 0x0039_e4a0;
        fakes::boundary(
            old_ui_state_shutdown,
            new_ui_state_shutdown,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.g[A0][0] = high_bits(&mut r, seed) | (FIX + 0x5000) as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    macro_rules! leaf_void {
        ($test:ident, $old:ident, $new:ident, $oldf:expr, $adm:ident, $entry:literal) => {
            pair_void!($old, $new, $oldf, $adm);
            #[test]
            fn $test() {
                fakes::boundary_mapped(
                    $old,
                    $new,
                    16,
                    &|c, seed| {
                        let _ = prepare(c, seed, $entry);
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    leaf_void!(
        ui_state_post_input_boundary,
        old_ui_state_post_input,
        new_ui_state_post_input,
        ssx3_ee::s13::f_0039e508__generated,
        a_ui_state_post_input,
        0x0039_e508
    );

    leaf_void!(
        oc815_ui_screen_thread_nop_c_boundary,
        old_oc815_ui_screen_thread_nop_c,
        new_oc815_ui_screen_thread_nop_c,
        ssx3_ee::s13::f_0039ce90__generated,
        a_oc815_ui_screen_thread_nop_c,
        0x0039_ce90
    );

    leaf_void!(
        ui_screen_thread_nop_a_boundary,
        old_ui_screen_thread_nop_a,
        new_ui_screen_thread_nop_a,
        ssx3_ee::s13::f_0039cd90__generated,
        a_ui_screen_thread_nop_a,
        0x0039_cd90
    );

    leaf_void!(
        ui_screen_thread_nop_b_boundary,
        old_ui_screen_thread_nop_b,
        new_ui_screen_thread_nop_b,
        ssx3_ee::s13::f_0039cd98__generated,
        a_ui_screen_thread_nop_b,
        0x0039_cd98
    );

    // --- UIThread_Destroy. --------------------------------------------------------------------
    // Branches: null vs non-null whole thread pointer, signed vtable delta, all four incoming
    // lanes forwarded to Unlink and the live lanes (a1 = 3, a2/a3 from Unlink) to the destructor.

    pair_void!(
        old_ui_thread_destroy,
        new_ui_thread_destroy,
        ssx3_ee::s13::f_0039c518__generated,
        a_ui_thread_destroy
    );

    #[test]
    fn ui_thread_destroy_boundary() {
        const ENTRY: u32 = 0x0039_c518;
        fakes::boundary(
            old_ui_thread_destroy,
            new_ui_thread_destroy,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let node = FIX + 0x5000;
                let obj = FIX + 0x5100;
                fill(c, &mut r, node, 0x40 / 4);
                fill(c, &mut r, obj, 0x40 / 4);
                put32(c, node + THREAD_OBJECT, obj);
                let delta = match seed % 6 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    4 => i16::MIN,
                    _ => (r.next_u32() as i16) & !3,
                };
                put16(c, obj + VT_DELETE, delta as u16);
                put32(
                    c,
                    obj + VT_DELETE + 4,
                    fakes::FAKE + 0x100 + 0x10 * (seed % 4),
                );
                c.g[A0][0] = if seed % 5 == 0 {
                    0
                } else {
                    high_bits(&mut r, seed) | node as u64
                };
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- UIScreen_ReplaceThread. --------------------------------------------------------------
    // Branches: no primary thread vs primary present (destroy call), flags masked to 16 bits,
    // sign-extended primary result, whole screen/flags forwarded and live a3 to StartThread.

    pair_void!(
        old_ui_screen_replace_thread,
        new_ui_screen_replace_thread,
        ssx3_ee::s13::f_0039c820__generated,
        a_ui_screen_replace_thread
    );

    #[test]
    fn ui_screen_replace_thread_boundary() {
        const ENTRY: u32 = 0x0039_c820;
        fakes::boundary(
            old_ui_screen_replace_thread,
            new_ui_screen_replace_thread,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let primary = match seed % 4 {
                    0 => 0u32,
                    1 => FIX + 0x5100,
                    2 => 0x8000_5000,
                    _ => r.next_u32(),
                };
                put32(c, PRIMARY_RESULT, primary);
                c.g[A0][0] = high_bits(&mut r, seed) | (FIX + 0x5000) as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- UIScreen_CreateObjectById. -----------------------------------------------------------
    // Branches: count 0 (immediate miss), match at first/middle/last record, full-scan miss,
    // high-bit id mismatch, sign-extended negative id match, record strides 0x10/0x18, null and
    // non-null created object (id store at +0x38), whole screen/id lanes.

    pair!(
        old_ui_screen_create_object_by_id,
        new_ui_screen_create_object_by_id,
        ssx3_ee::s13::f_0039d008__generated,
        a_ui_screen_create_object_by_id
    );

    #[test]
    fn ui_screen_create_object_by_id_boundary() {
        const ENTRY: u32 = 0x0039_d008;
        fakes::boundary(
            old_ui_screen_create_object_by_id,
            new_ui_screen_create_object_by_id,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SCREEN, 0x80 / 4);
                fill(c, &mut r, DATA_BLOCK, 0x200 / 4);
                for k in 0..4u32 {
                    let obj = OBJ_POOL + 0x100 * k;
                    fill(c, &mut r, obj, 0x40 / 4);
                }
                put32(c, SCREEN + SCREEN_DATA, DATA_BLOCK);
                let count = seed % 5;
                let rec_size: u32 = if seed % 2 == 0 { 0x10 } else { 0x18 };
                put32(c, DATA_BLOCK, count);
                let mut ids = [0u32; 4];
                for i in 0..count {
                    let rec = DATA_BLOCK + 4 + rec_size * i;
                    let id = if i == 0 && seed % 7 == 0 {
                        0x8000_0001
                    } else {
                        0x100 + i
                    };
                    ids[i as usize] = id;
                    put16(c, rec + 2, rec_size as u16);
                    put32(c, rec + REC_ID, id);
                }
                let idx = if count > 0 {
                    ((seed / 5) % count) as usize
                } else {
                    0
                };
                let wanted = match (seed / 5) % 5 {
                    0 => sx(ids[idx]) as u64,
                    1 => sx(ids[idx].wrapping_add(1)) as u64,
                    2 => 0xdead_beef_0000_0000u64 | ids[idx] as u64,
                    3 => {
                        if seed % 2 == 0 {
                            sx(ids[idx]) as u64
                        } else {
                            sx(0x200 + (seed % 3)) as u64
                        }
                    }
                    _ => {
                        if seed % 7 == 0 {
                            sx(0x8000_0001u32)
                        } else {
                            sx(ids[idx]) as u64
                        }
                    }
                };
                let result = if seed % 6 == 0 {
                    0
                } else {
                    OBJ_POOL + 0x100 * (seed % 4)
                };
                put32(c, CREATE_RESULTS, result);
                put32(c, CREATE_IDX, 0);
                c.g[A0][0] = high_bits(&mut r, seed) | SCREEN as u64;
                c.g[A1][0] = wanted;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- cUIScroll_Load. ----------------------------------------------------------------------
    // Straight line: UIObject_Load with all four incoming argument lanes forwarded whole.

    pair_void!(
        old_c_ui_scroll_load,
        new_c_ui_scroll_load,
        ssx3_ee::s13::f_0039d948__generated,
        a_c_ui_scroll_load
    );

    #[test]
    fn c_ui_scroll_load_boundary() {
        const ENTRY: u32 = 0x0039_d948;
        fakes::boundary(
            old_c_ui_scroll_load,
            new_c_ui_scroll_load,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
