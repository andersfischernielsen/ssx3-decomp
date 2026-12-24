//! `uiscreen_3` (ui), native list `list-n28-ui-uiscreen-3`.
//!
//! The slider destructor and input handler, and the two flagged-screen show/hide walks.
//! Guest objects stay in RAM at their real layouts, reached through the named offsets below.
//! Calls into code that is still register-level stay whole-register calls by address
//! (`call_full`), so the call logs match the generated twins' (same-unit calls included).
//!
//! `cUIScroll_SetRange` and `cUISlider_Render` read size vectors that the legacy virtual size
//! getters (slot +0xa0) write. Those are real boundaries (a virtual slot): the vectors live in
//! a lent `with_stack` buffer (an ABI view) that the typed body fills through the slot, reads
//! back and passes on to the thumb setter (slot +0xa8). Everything else is a Rust value.
//!
//! Floats: `FpuF32` in the old FPU operation order (the PS2 `div.s`/`cvt.s.w`/compares).
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers a callee ignores, and event back-edge timing (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due).
//!
//! Kernel services: none.

use crate::abi::{arg64, farg, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_OBJECT_DTOR: u32 = 0x0039_fc48;
const UI_OBJECT_GET_STATE_DATA: u32 = 0x0039_ff50;
const UI_OBJECT_GET_EVENT_THREAD: u32 = 0x0039_ff78;
const UI_SCREEN_START_THREAD: u32 = 0x0039_c870;
const UI_LIST_FIRST: u32 = 0x0039_7840;
const UI_LIST_NODE_IS_SENTINEL: u32 = 0x0039_7718;

const STRLEN: u32 = 0x0041_6810;
const UI_HASH: u32 = 0x0031_7670;
const UI_SCREEN_GET_FRAME: u32 = 0x0039_c778;
const UI_SCROLL_SET_PARTS_VISIBLE: u32 = 0x0039_de68;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cUISlider` vtable stored at `+0x8` by the destructor (`D_00494348`).
const UI_SLIDER_VTABLE: u32 = 0x0049_4348;

/// `cUIObject` vtable pointer at `+0x8`.
const OBJ_VTABLE: u32 = 0x08;

/// `cUISlider` fields: the two end widgets, current value, maximum and owning screen.
const SLIDER_END_A: u32 = 0x88;
const SLIDER_END_B: u32 = 0x8c;
const SLIDER_VALUE: u32 = 0x74;
const SLIDER_MAX: u32 = 0x78;
const SLIDER_SCREEN: u32 = 0x5c;

/// State data sound object pointer (`state + 0x14`) and its default global (`gp + 0x2968`).
const STATE_SOUND: u32 = 0x14;
const DEFAULT_SOUND_GP: u32 = 0x2968;

/// Screen manager pointer (`screen + 0xd0`).
const SCREEN_MANAGER: u32 = 0xd0;

/// Virtual slots (byte offsets into `{ i16 delta; i16; u32 fn }`).
const VT_DELETE: u32 = 0x08;
const OBJ_FIRST_METHOD_SLOT: u32 = 0x98;
const OBJ_SECOND_METHOD_SLOT: u32 = 0xa0;
const MGR_METHOD_SLOT: u32 = 0x98;
const SOUND_SHOW_SLOT: u32 = 0x10;

/// Flagged-screen list node: next link, vtable, flags and embedded object offset.
const NODE_NEXT: u32 = 0x04;
const NODE_VTABLE: u32 = 0x48;
const NODE_FLAGS: u32 = 0x54;
const NODE_OBJECT: u32 = 0x40;
const STATE_SCREEN_LIST: u32 = 0x24;
const FLAGGED_SHOW_SLOT: u32 = 0x48;

/// `cUIScroll` fields: flags, owning screen, the track/thumb/up/down/extra widgets, the hide
/// mode, the inline up/down label strings and the position/total/visible counts.
const SCROLL_FLAGS: u32 = 0x14;
const SCROLL_SCREEN: u32 = 0x5c;
const SCROLL_TRACK: u32 = 0x74;
const SCROLL_THUMB: u32 = 0x78;
const SCROLL_UP: u32 = 0x7c;
const SCROLL_DOWN: u32 = 0x80;
const SCROLL_EXTRA: u32 = 0x84;
const SCROLL_MODE: u32 = 0x88;
const SCROLL_UP_LABEL: u32 = 0x8c;
const SCROLL_DOWN_LABEL: u32 = 0xa5;
const SCROLL_POS: u32 = 0xc0;
const SCROLL_TOTAL: u32 = 0xc4;
const SCROLL_VISIBLE: u32 = 0xc8;

/// Widget position (x, y, z floats) and the slot byte offsets used on widgets.
const WIDGET_POS: u32 = 0x44;
const SLOT_SHOW: u32 = 0x48;
const SLOT_RENDER: u32 = 0x88;
const SLOT_GET_SIZE: u32 = 0xa0;
const SLOT_SET_SIZE: u32 = 0xa8;

/// `cUISlider` (and every widget) screen offset floats.
const WIDGET_X: u32 = 0x44;
const WIDGET_Y: u32 = 0x48;

/// Event resume addresses at the backs of the hide/show walks.
const HIDE_LOOP_HEAD: u32 = 0x0039_e7a0;
const SHOW_LOOP_HEAD: u32 = 0x0039_e818;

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

/// Call the gcc 2.9x virtual method at byte slot `slot` of `obj + vtable_offset`.
fn call_vslot(c: &mut Cpu, obj: u64, slot: u32, a1: u64) -> R<u64> {
    let o = obj as u32;
    let vt = c.lw(o.wrapping_add(OBJ_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let func = c.lw(vt.wrapping_add(slot + 4)) as u32;
    let recv = sx(o.wrapping_add(delta));
    call_full(c, func, [recv, a1, 0, 0, 0, 0, 0, 0])
}

// --- cUISlider_dtor (0x0039df28). -------------------------------------------------------------

/// `void cUISlider_dtor(cUISlider* self, int flags)` (0x39df28): install the slider vtable,
/// call the deleting destructor slot of each present end widget at `+0x88`/`+0x8c`, then run
/// `UIObject_dtor(self, flags)`.
pub fn c_ui_slider_dtor_2(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let this = self_full as u32;
    c.sw(this.wrapping_add(OBJ_VTABLE), UI_SLIDER_VTABLE as u64);
    let first = c.lw(this.wrapping_add(SLIDER_END_A));
    if first != 0 {
        call_vslot(c, first, VT_DELETE, 3)?;
    }
    let second = c.lw(this.wrapping_add(SLIDER_END_B));
    if second != 0 {
        call_vslot(c, second, VT_DELETE, 3)?;
    }
    call_full(c, UI_OBJECT_DTOR, [self_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cUISlider_HandleInput (0x0039dfe8). ------------------------------------------------------

/// Commit a moved slider value: store it at `+0x74`, notify the screen manager through its
/// method slot with `(self, 9)`, then show the sound object through its slot with flag 1.
fn slider_commit(c: &mut Cpu, self_full: u64, screen: u64, sound: u64, value: u64) -> R<u32> {
    let this = self_full as u32;
    c.sw(this.wrapping_add(SLIDER_VALUE), value);
    let mgr = c.lw((screen as u32).wrapping_add(SCREEN_MANAGER));
    let mgr_vt = c.lw((mgr as u32).wrapping_add(OBJ_VTABLE)) as u32;
    let delta = c.lh(mgr_vt.wrapping_add(MGR_METHOD_SLOT)) as u32;
    let func = c.lw(mgr_vt.wrapping_add(MGR_METHOD_SLOT + 4)) as u32;
    let recv = sx((mgr as u32).wrapping_add(delta));
    call_full(c, func, [recv, self_full, 9, 0, 0, 0, 0, 0])?;
    let snd_vt = c.lw(sound as u32) as u32;
    let delta = c.lh(snd_vt.wrapping_add(SOUND_SHOW_SLOT)) as u32;
    let func = c.lw(snd_vt.wrapping_add(SOUND_SHOW_SLOT + 4)) as u32;
    let recv = sx((sound as u32).wrapping_add(delta));
    call_full(c, func, [recv, 1, 0, 0, 0, 0, 0, 0])?;
    Ok(1)
}

/// `int cUISlider_HandleInput(cUISlider* self, UIObject* obj)` (0x39dfe8): ask the input
/// object's first state method; when it answers non-zero step the slider down, otherwise ask
/// its second method and step up while the value stays below the maximum. Returns 0 only when
/// both methods answer zero.
pub fn c_ui_slider_handle_input(c: &mut Cpu, self_full: u64, obj_full: u64) -> R<u32> {
    let this = self_full as u32;
    let obj = obj_full as u32;
    let mut sound = sx((c.g[GP][0] as u32).wrapping_add(DEFAULT_SOUND_GP));
    let state = call_full(
        c,
        UI_OBJECT_GET_STATE_DATA,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let obj_vt = c.lw(obj.wrapping_add(OBJ_VTABLE)) as u32;
    let state_sound = c.lw((state as u32).wrapping_add(STATE_SOUND));
    let delta = c.lh(obj_vt.wrapping_add(OBJ_FIRST_METHOD_SLOT)) as u32;
    let func = c.lw(obj_vt.wrapping_add(OBJ_FIRST_METHOD_SLOT + 4)) as u32;
    if state_sound != 0 {
        sound = state_sound;
    }
    let recv = sx(obj.wrapping_add(delta));
    let first = call_full(c, func, [recv, state_sound, 0, 0, 0, 0, 0, 0])?;
    if first != 0 {
        let value = c.lw(this.wrapping_add(SLIDER_VALUE));
        if (value as i64) <= 0 {
            return Ok(1);
        }
        let event = call_full(
            c,
            UI_OBJECT_GET_EVENT_THREAD,
            [self_full, 8, 0, 0, 0, 0, 0, 0],
        )?;
        if event != 0xffff {
            let screen = c.lw(this.wrapping_add(SLIDER_SCREEN));
            call_full(c, UI_SCREEN_START_THREAD, [screen, event, 1, 0, 0, 0, 0, 0])?;
        }
        let value = c.lw(this.wrapping_add(SLIDER_VALUE));
        let screen = c.lw(this.wrapping_add(SLIDER_SCREEN));
        let new_value = sx((value as u32).wrapping_sub(1));
        slider_commit(c, self_full, screen, sound, new_value)
    } else {
        let obj_vt = c.lw(obj.wrapping_add(OBJ_VTABLE)) as u32;
        let delta = c.lh(obj_vt.wrapping_add(OBJ_SECOND_METHOD_SLOT)) as u32;
        let func = c.lw(obj_vt.wrapping_add(OBJ_SECOND_METHOD_SLOT + 4)) as u32;
        let recv = sx(obj.wrapping_add(delta));
        let second = call_full(c, func, [recv, 0, 0, 0, 0, 0, 0, 0])?;
        if second == 0 {
            return Ok(0);
        }
        let value = c.lw(this.wrapping_add(SLIDER_VALUE));
        let max = c.lw(this.wrapping_add(SLIDER_MAX));
        let next = sx((value as u32).wrapping_add(1));
        if !((next as i64) < (max as i64)) {
            return Ok(1);
        }
        let event = call_full(
            c,
            UI_OBJECT_GET_EVENT_THREAD,
            [self_full, 9, 0, 0, 0, 0, 0, 0],
        )?;
        if event != 0xffff {
            let screen = c.lw(this.wrapping_add(SLIDER_SCREEN));
            call_full(c, UI_SCREEN_START_THREAD, [screen, event, 1, 0, 0, 0, 0, 0])?;
        }
        let value = c.lw(this.wrapping_add(SLIDER_VALUE));
        let screen = c.lw(this.wrapping_add(SLIDER_SCREEN));
        let new_value = sx((value as u32).wrapping_add(1));
        slider_commit(c, self_full, screen, sound, new_value)
    }
}

// --- UIState_HideFlaggedScreens / UIState_ShowFlaggedScreens. ----------------------------------

/// Walk the state's screen list at `+0x24`; for every node whose flags at `+0x54` have bit 6
/// set, call the embedded object's vtable slot `+0x48` with `show`, delivering due events at
/// the walk's back edge.
fn flagged_screens(c: &mut Cpu, self_full: u64, show: u64, head: u32) -> R<()> {
    let list = sx((self_full as u32).wrapping_add(STATE_SCREEN_LIST));
    let mut node = call_full(c, UI_LIST_FIRST, [list, 0, 0, 0, 0, 0, 0, 0])?;
    if node == 0 {
        return Ok(());
    }
    loop {
        let flags = c.lw((node as u32).wrapping_add(NODE_FLAGS));
        if ((flags as u32 >> 6) & 1) != 0 {
            let vt = c.lw((node as u32).wrapping_add(NODE_VTABLE)) as u32;
            let delta = c.lh(vt.wrapping_add(FLAGGED_SHOW_SLOT)) as u32;
            let func = c.lw(vt.wrapping_add(FLAGGED_SHOW_SLOT + 4)) as u32;
            let obj = (node as u32).wrapping_add(NODE_OBJECT);
            let recv = sx(obj.wrapping_add(delta));
            call_full(c, func, [recv, show, 0, 0, 0, 0, 0, 0])?;
        }
        node = c.lw((node as u32).wrapping_add(NODE_NEXT));
        let sentinel = call_full(c, UI_LIST_NODE_IS_SENTINEL, [node, 0, 0, 0, 0, 0, 0, 0])?;
        if sentinel != 0 {
            return Ok(());
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// `void UIState_HideFlaggedScreens(cUIState* self)` (0x39e778): hide every flagged screen of
/// the state (its vtable slot 9 with show = 0).
pub fn ui_state_hide_flagged_screens(c: &mut Cpu, self_full: u64) -> R<()> {
    flagged_screens(c, self_full, 0, HIDE_LOOP_HEAD)
}

/// `void UIState_ShowFlaggedScreens(cUIState* self)` (0x39e7f0): show every flagged screen of
/// the state (its vtable slot 9 with show = 1).
pub fn ui_state_show_flagged_screens(c: &mut Cpu, self_full: u64) -> R<()> {
    flagged_screens(c, self_full, 1, SHOW_LOOP_HEAD)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.lwu(a) as u32)
}

fn wr_f32(c: &mut Cpu, a: u32, v: FpuF32) {
    c.sw(a, v.0 as u64);
}

/// Run `f` with `bytes` of scratch below the stack pointer, restoring `sp` on success. The
/// scratch is only ever lent to one virtual size getter/setter at a time (a real boundary).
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

/// `widget->vt[show](widget, flag)` (slot 0x48).
fn widget_show(c: &mut Cpu, widget: u64, flag: u64) -> R<()> {
    call_vslot(c, widget, SLOT_SHOW, flag)?;
    Ok(())
}

// --- cUIScroll_SetRange (0x0039da20). ----------------------------------------------------------

/// When the label string at `label_off` is not empty, the position moved in the label's
/// direction (`up`: below the stored position, else above it) and the scroll bar has a screen:
/// look the label's hash up in the screen's frames and play that frame.
fn scroll_play_label(c: &mut Cpu, me: u32, label_off: u32, up: bool, pos: i64) -> R<()> {
    let label = sx(me.wrapping_add(label_off));
    let len = call_full(c, STRLEN, [label, 0, 0, 0, 0, 0, 0, 0])?;
    if len == 0 {
        return Ok(());
    }
    let current = c.lw(me.wrapping_add(SCROLL_POS)) as i64;
    let moved = if up { pos < current } else { current < pos };
    if !moved {
        return Ok(());
    }
    let screen = c.lw(me.wrapping_add(SCROLL_SCREEN));
    if screen == 0 {
        return Ok(());
    }
    let hash = call_full(c, UI_HASH, [label, 0, 0, 0, 0, 0, 0, 0])?;
    let frame = call_full(c, UI_SCREEN_GET_FRAME, [screen, hash, 0, 0, 0, 0, 0, 0])?;
    if frame != 0xffff {
        call_full(
            c,
            UI_SCREEN_START_THREAD,
            [screen, frame & 0xffff, 1, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// Size and place the thumb on the track and show or hide the arrows and parts (the second
/// half of `cUIScroll_SetRange`, once the track and the thumb exist).
fn scroll_layout(c: &mut Cpu, this_full: u64, track: u64) -> R<()> {
    let me = this_full as u32;
    let track_pos = track as u32;
    let thumb_pos = (c.lw(me.wrapping_add(SCROLL_THUMB)) as u32).wrapping_add(WIDGET_POS);
    let track_x = rd_f32(c, track_pos.wrapping_add(WIDGET_POS));
    let track_y = rd_f32(c, track_pos.wrapping_add(WIDGET_POS + 4));
    let mut npos = [
        rd32(c, thumb_pos),
        rd32(c, thumb_pos.wrapping_add(4)),
        rd32(c, thumb_pos.wrapping_add(8)),
    ];
    // Real boundary: the legacy virtual size getters (slot +0xa0) write the track size at
    // `buf` and the thumb size at `buf + 0x10` (sV4: x, y, z, w); typed code reads them back
    // and lends the thumb size to the thumb setter (slot +0xa8).
    with_stack(c, 0x20, |c, buf| {
        let tsize = buf;
        let nsize = buf.wrapping_add(0x10);
        call_vslot(c, track, SLOT_GET_SIZE, sx(tsize))?;
        let thumb = c.lw(me.wrapping_add(SCROLL_THUMB));
        call_vslot(c, thumb, SLOT_GET_SIZE, sx(nsize))?;
        call_full(
            c,
            UI_SCROLL_SET_PARTS_VISIBLE,
            [this_full, 1, 0, 0, 0, 0, 0, 0],
        )?;
        let total = c.lw(me.wrapping_add(SCROLL_TOTAL));
        let tsize_x = rd_f32(c, tsize);
        let tsize_y = rd_f32(c, tsize.wrapping_add(4));
        if total == 0 {
            npos[0] = track_x.0;
            npos[1] = track_y.0;
            wr_f32(c, nsize, tsize_x);
            wr_f32(c, nsize.wrapping_add(4), tsize_y);
        } else {
            if rd32(c, me.wrapping_add(SCROLL_FLAGS)) & 1 != 0 {
                let total_f = FpuF32::from_i32(total as i32);
                let pos_f = FpuF32::from_i32(rd32(c, me.wrapping_add(SCROLL_POS)) as i32);
                let visible_f = FpuF32::from_i32(rd32(c, me.wrapping_add(SCROLL_VISIBLE)) as i32);
                let fraction_pos = pos_f.div(total_f);
                let fraction_visible = visible_f.div(total_f);
                npos[0] = track_x.0;
                wr_f32(c, nsize, tsize_x);
                npos[1] = (track_y + tsize_y * fraction_pos).0;
                let mut height = tsize_y * fraction_visible;
                if tsize_y.lt(height) {
                    height = tsize_y;
                }
                wr_f32(c, nsize.wrapping_add(4), height);
            }
            let up = c.lw(me.wrapping_add(SCROLL_UP));
            if up != 0 {
                let pos = c.lw(me.wrapping_add(SCROLL_POS));
                widget_show(c, up, (pos != 0) as u64)?;
            }
            let down = c.lw(me.wrapping_add(SCROLL_DOWN));
            if down != 0 {
                let pos = rd32(c, me.wrapping_add(SCROLL_POS));
                let visible = rd32(c, me.wrapping_add(SCROLL_VISIBLE));
                let total = c.lw(me.wrapping_add(SCROLL_TOTAL)) as i64;
                let more = (pos.wrapping_add(visible) as i32 as i64) < total;
                widget_show(c, down, more as u64)?;
            }
        }
        let nsize_y = rd_f32(c, nsize.wrapping_add(4));
        if nsize_y.eq_s(tsize_y) {
            // The thumb fills the track: hide by mode (0 all parts, 1 arrows and thumb, 2 thumb).
            let mode = c.lw(me.wrapping_add(SCROLL_MODE)) as i64;
            match mode {
                0 => {
                    call_full(
                        c,
                        UI_SCROLL_SET_PARTS_VISIBLE,
                        [this_full, 0, 0, 0, 0, 0, 0, 0],
                    )?;
                }
                1 | 2 => {
                    let flag = (mode == 2) as u64;
                    let up = c.lw(me.wrapping_add(SCROLL_UP));
                    if up != 0 {
                        widget_show(c, up, flag)?;
                    }
                    let down = c.lw(me.wrapping_add(SCROLL_DOWN));
                    if down != 0 {
                        widget_show(c, down, flag)?;
                    }
                    let thumb = c.lw(me.wrapping_add(SCROLL_THUMB));
                    widget_show(c, thumb, 0)?;
                }
                _ => {}
            }
        } else {
            let extra = c.lw(me.wrapping_add(SCROLL_EXTRA));
            if extra != 0 {
                widget_show(c, extra, 1)?;
            }
            let thumb = c.lw(me.wrapping_add(SCROLL_THUMB));
            widget_show(c, thumb, 1)?;
            let track = c.lw(me.wrapping_add(SCROLL_TRACK));
            widget_show(c, track, 1)?;
        }
        let thumb = c.lw(me.wrapping_add(SCROLL_THUMB));
        let at = (thumb as u32).wrapping_add(WIDGET_POS);
        for (i, word) in npos.into_iter().enumerate() {
            wr32(c, at.wrapping_add(4 * i as u32), word);
        }
        let thumb = c.lw(me.wrapping_add(SCROLL_THUMB));
        call_vslot(c, thumb, SLOT_SET_SIZE, sx(nsize))?;
        Ok(())
    })
}

/// `void cUIScroll_SetRange(cUIScroll* self, int pos, int visible, int total)` (0x39da20,
/// `cUIScrollBar_setValues`): play the up/down label frames of the owning screen when the
/// position moves, store the range, then (with a track and a thumb) size and place the thumb
/// on the track, show or hide the arrows and parts and hand the thumb its new size.
pub fn cuiscroll_set_range(
    c: &mut Cpu,
    this_full: u64,
    pos: u64,
    visible: u64,
    total: u64,
) -> R<()> {
    let me = this_full as u32;
    scroll_play_label(c, me, SCROLL_UP_LABEL, true, pos as i64)?;
    scroll_play_label(c, me, SCROLL_DOWN_LABEL, false, pos as i64)?;
    let track = c.lw(me.wrapping_add(SCROLL_TRACK));
    wr32(c, me.wrapping_add(SCROLL_TOTAL), total as u32);
    wr32(c, me.wrapping_add(SCROLL_POS), pos as u32);
    wr32(c, me.wrapping_add(SCROLL_VISIBLE), visible as u32);
    if track == 0 {
        return Ok(());
    }
    if c.lw(me.wrapping_add(SCROLL_THUMB)) == 0 {
        return Ok(());
    }
    scroll_layout(c, this_full, track)
}

// --- cUISlider_Render (0x0039e130). ------------------------------------------------------------

/// `void cUISlider_Render(cUISlider* self, float dx, float dy)` (0x39e130): with both end
/// widgets present, draw the first at `(dx + x, dy + y)`, move the second along the first's
/// track (`x = pos.x + (s1.x - s2.x) / (count - 1) * step`, `step` at `+0x74`, `count` at
/// `+0x78`, `s1`/`s2` the ends' sizes from slot +0xa0) and draw it.
pub fn c_ui_slider_render(c: &mut Cpu, this: u64, dx: FpuF32, dy: FpuF32) -> R<()> {
    let me = this as u32;
    let first = c.lw(me.wrapping_add(SLIDER_END_A));
    if first == 0 {
        return Ok(());
    }
    if c.lw(me.wrapping_add(SLIDER_END_B)) == 0 {
        return Ok(());
    }
    let x = dx + rd_f32(c, me.wrapping_add(WIDGET_X));
    let y = dy + rd_f32(c, me.wrapping_add(WIDGET_Y));
    c.f[12] = x.0;
    c.f[13] = y.0;
    call_vslot(c, first, SLOT_RENDER, 0)?;
    let first = c.lw(me.wrapping_add(SLIDER_END_A));
    let first_x = rd_f32(c, (first as u32).wrapping_add(WIDGET_POS));
    // Real boundary: the size getters (slot +0xa0) write s1 at `buf` and s2 at `buf + 0x10`.
    let (s1_x, s2_x) = with_stack(c, 0x20, |c, buf| {
        call_vslot(c, first, SLOT_GET_SIZE, sx(buf))?;
        let second = c.lw(me.wrapping_add(SLIDER_END_B));
        call_vslot(c, second, SLOT_GET_SIZE, sx(buf.wrapping_add(0x10)))?;
        Ok((rd_f32(c, buf), rd_f32(c, buf.wrapping_add(0x10))))
    })?;
    let count = FpuF32::from_i32(rd32(c, me.wrapping_add(SLIDER_MAX)) as i32);
    let step = FpuF32::from_i32(rd32(c, me.wrapping_add(SLIDER_VALUE)) as i32);
    let width = (s1_x - s2_x).div(count - FpuF32::ONE) * step;
    let second = c.lw(me.wrapping_add(SLIDER_END_B));
    // Only the x word of the second end's position changes (y and z are written back as read).
    wr_f32(c, (second as u32).wrapping_add(WIDGET_POS), first_x + width);
    let second = c.lw(me.wrapping_add(SLIDER_END_B));
    c.f[12] = x.0;
    c.f[13] = y.0;
    call_vslot(c, second, SLOT_RENDER, 0)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_ui_slider_dtor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_slider_dtor_2(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_ui_slider_handle_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_slider_handle_input(c, arg64(c, 0), arg64(c, 1));
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ui_state_hide_flagged_screens(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_state_hide_flagged_screens(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ui_state_show_flagged_screens(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_state_show_flagged_screens(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_cuiscroll_set_range(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cuiscroll_set_range(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_c_ui_slider_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ui_slider_render(c, arg64(c, 0), farg(c, 0), farg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_da20, a_cuiscroll_set_range, "cUIScroll_SetRange"),
    (0x0039_e130, a_c_ui_slider_render, "cUISlider_Render"),
    (0x0039_df28, a_c_ui_slider_dtor_2, "cUISlider_dtor"),
    (
        0x0039_dfe8,
        a_c_ui_slider_handle_input,
        "cUISlider_HandleInput",
    ),
    (
        0x0039_e778,
        a_ui_state_hide_flagged_screens,
        "UIState_HideFlaggedScreens",
    ),
    (
        0x0039_e7f0,
        a_ui_state_show_flagged_screens,
        "UIState_ShowFlaggedScreens",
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

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uiscreen_3`).
    const GATE: u32 = DATA + 0x4090;
    const MAGIC: u32 = 0x5e28_000c;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const CFG: u32 = BASE;
    const CFG_FIRST: u32 = CFG;
    const CFG_SECOND: u32 = CFG + 4;
    const CFG_EVENT: u32 = CFG + 8;
    const CFG_STATE: u32 = CFG + 0xc;
    const RESULT: u32 = BASE + 0x80;

    // Size getter/setter fixture words (zeroed by `prepare`): the getter counter, four 16-byte
    // size records (answered in call order), the setter's copy of the vector it was lent, and
    // the label-hash salt.
    const SIZE_CNT: u32 = BASE + 0x100;
    const SIZE_REC: u32 = BASE + 0x110;
    const SET_OUT: u32 = BASE + 0x180;
    const SALT: u32 = BASE + 0x1a0;

    // Slider destructor fixture.
    const THIS_D: u32 = BASE + 0x1000;
    const CHILD_A: u32 = BASE + 0x1100;
    const CHILD_B: u32 = BASE + 0x1200;
    const VT_A: u32 = BASE + 0x1300;
    const VT_B: u32 = BASE + 0x1400;

    // Slider handle-input fixture.
    const THIS_H: u32 = BASE + 0x2000;
    const OBJ_IN: u32 = BASE + 0x2400;
    const OBJ_VT: u32 = BASE + 0x2800;
    const STATE: u32 = BASE + 0x2c00;
    const SOUND_ALT: u32 = BASE + 0x3000;
    const SND_VT_ALT: u32 = BASE + 0x3400;
    const SND_VT_DEF: u32 = BASE + 0x3800;
    const SCREEN: u32 = BASE + 0x3c00;
    const MGR: u32 = BASE + 0x4000;
    const MGR_VT: u32 = BASE + 0x4400;

    // Flagged-screen fixture.
    const STATE_F: u32 = BASE + 0x6c00;
    const NODES_F: u32 = BASE + 0x6000;
    const VT_F: u32 = BASE + 0x6800;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x20u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..0x40u32 {
            c.bus.write32(SIZE_CNT + 4 * i, 0);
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

    fn put_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, func: u32) {
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, func);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_ui_object_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_dtor),
                ssx3_ee::s13::f_0039fc48__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_object_get_state_data(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_get_state_data),
                ssx3_ee::s13::f_0039ff50__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(CFG_STATE));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_object_get_event_thread(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_get_event_thread),
                ssx3_ee::s13::f_0039ff78__generated,
            );
        }
        c.g[V0][0] = c.bus.read32(CFG_EVENT) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_screen_start_thread(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_screen_start_thread),
                ssx3_ee::s13::f_0039c870__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FC48),
                fake_ui_object_dtor,
                prev_cell(fake_ui_object_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FF50),
                fake_ui_object_get_state_data,
                prev_cell(fake_ui_object_get_state_data),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FF78),
                fake_ui_object_get_event_thread,
                prev_cell(fake_ui_object_get_event_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C870),
                fake_ui_screen_start_thread,
                prev_cell(fake_ui_screen_start_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317670),
                fake_hash,
                prev_cell(fake_hash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C778),
                fake_get_frame,
                prev_cell(fake_get_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039DE68),
                fake_parts_visible,
                prev_cell(fake_parts_visible),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FE00),
                fake_get_size,
                prev_cell(fake_get_size),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A0000),
                fake_set_size,
                prev_cell(fake_set_size),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated {
        ($name:ident, $generated:path, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), $generated);
                }
                $body
            }
        };
    }

    // strlen: empty or not by the first byte.
    gated!(fake_strlen, ssx3_ee::s15::f_00416810__generated, |c| {
        let first = c.bus.read8(c.g[A0][0] as u32);
        answer(c, (first != 0) as u64);
    });

    // GetHashValue32: a salted mix of the string address.
    gated!(fake_hash, ssx3_ee::s10::f_00317670__generated, |c| {
        let salt = c.bus.read32(SALT) as u64;
        let h = fakes::mix(c.g[A0][0] ^ (salt << 32)) & 0xffff_ffff;
        answer(c, h);
    });

    // cUIScreen_GetFrameByLabel: "no frame" (0xffff) or a frame number from the hash.
    gated!(fake_get_frame, ssx3_ee::s13::f_0039c778__generated, |c| {
        let h = c.g[A1][0];
        answer(c, if h & 1 == 0 { 0xffff } else { h & 0x7fff });
    });

    gated!(
        fake_parts_visible,
        ssx3_ee::s13::f_0039de68__generated,
        |c| {
            answer(c, 0);
        }
    );

    // The legacy virtual size getter: writes the next fixture size record to `a1`.
    gated!(fake_get_size, ssx3_ee::s13::f_0039fe00__generated, |c| {
        let n = c.bus.read32(SIZE_CNT);
        c.bus.write32(SIZE_CNT, n + 1);
        let out = c.g[A1][0] as u32;
        for i in 0..4u32 {
            let w = c.bus.read32(SIZE_REC + 0x10 * (n % 4) + 4 * i);
            c.bus.write32(out + 4 * i, w);
        }
        answer(c, 0);
    });

    // The virtual size setter: copies the 16 bytes it was lent to the fixture.
    gated!(fake_set_size, ssx3_ee::s13::f_003a0000__generated, |c| {
        let src = c.g[A1][0] as u32;
        for i in 0..4u32 {
            let w = c.bus.read32(src + 4 * i);
            c.bus.write32(SET_OUT + 4 * i, w);
        }
        answer(c, 0);
    });

    /// The two state queries of the slider input object answer from the fixture words.
    fn handle_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            t if t == fakes::FAKE + 0x10 => fakes::Map::AsWith(*r, c.bus.read32(CFG_FIRST) as u64),
            t if t == fakes::FAKE + 0x20 => fakes::Map::AsWith(*r, c.bus.read32(CFG_SECOND) as u64),
            _ => fakes::Map::Keep,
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

    // --- cUISlider_dtor. -----------------------------------------------------------------------
    // Branches: first/second end widget null/present (all four combinations); signed vtable
    // deltas; flags and self forwarded whole (high bits included) to UIObject_dtor.

    pair_void!(
        old_c_ui_slider_dtor,
        new_c_ui_slider_dtor,
        ssx3_ee::s13::f_0039df28__generated,
        a_c_ui_slider_dtor_2
    );

    #[test]
    fn c_ui_slider_dtor_boundary() {
        fakes::boundary(
            old_c_ui_slider_dtor,
            new_c_ui_slider_dtor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_df28);
                fill(c, &mut r, THIS_D, 0x100 / 4);
                fill(c, &mut r, CHILD_A, 0x40 / 4);
                fill(c, &mut r, CHILD_B, 0x40 / 4);
                fill(c, &mut r, VT_A, 0x20 / 4);
                fill(c, &mut r, VT_B, 0x20 / 4);
                let first = if seed % 3 == 0 { 0 } else { CHILD_A };
                let second = if seed % 4 == 0 { 0 } else { CHILD_B };
                c.bus.write32(THIS_D + SLIDER_END_A, first);
                c.bus.write32(THIS_D + SLIDER_END_B, second);
                c.bus.write32(CHILD_A + OBJ_VTABLE, VT_A);
                c.bus.write32(CHILD_B + OBJ_VTABLE, VT_B);
                put_slot(c, VT_A, 8, delta_for(seed, &mut r), fakes::FAKE + 0x10);
                put_slot(c, VT_B, 8, delta_for(seed + 1, &mut r), fakes::FAKE + 0x20);
                c.g[A0][0] = high_bits(&mut r, seed) | THIS_D as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cUISlider_HandleInput. ----------------------------------------------------------------
    // Branches: first method non-zero with value <= 0 (early 1), value > 0 with event 0xffff
    // and with an event (StartThread), second method zero (0), second non-zero with value+1
    // not below the maximum (early 1), and below it with event 0xffff / an event; state sound
    // pointer present/zero (default gp+0x2968 sound); whole incoming self/obj high bits.

    pair!(
        old_c_ui_slider_handle_input,
        new_c_ui_slider_handle_input,
        ssx3_ee::s13::f_0039dfe8__generated,
        a_c_ui_slider_handle_input
    );

    #[test]
    fn c_ui_slider_handle_input_boundary() {
        fakes::boundary_mapped(
            old_c_ui_slider_handle_input,
            new_c_ui_slider_handle_input,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_dfe8);
                fill(c, &mut r, THIS_H, 0x100 / 4);
                fill(c, &mut r, OBJ_IN, 0x40 / 4);
                fill(c, &mut r, OBJ_VT, 0x100 / 4);
                fill(c, &mut r, STATE, 0x40 / 4);
                fill(c, &mut r, SOUND_ALT, 0x40 / 4);
                fill(c, &mut r, SND_VT_ALT, 0x40 / 4);
                fill(c, &mut r, SND_VT_DEF, 0x40 / 4);
                fill(c, &mut r, SCREEN, 0x40 / 4);
                fill(c, &mut r, MGR, 0x40 / 4);
                fill(c, &mut r, MGR_VT, 0x100 / 4);
                let scenario = seed % 8;
                let (first_zero, second_zero, value, max, event_ffff) = match scenario {
                    0 => (false, false, -1i32, 3, true),
                    1 => (false, false, 2, 5, true),
                    2 => (false, false, 2, 5, false),
                    3 => (true, true, 2, 5, false),
                    4 => (true, false, 5, 3, true),
                    5 => (true, false, 1, 3, true),
                    6 => (true, false, 1, 3, false),
                    _ => (false, false, 1, 3, false),
                };
                c.bus.write32(CFG_FIRST, if first_zero { 0 } else { 1 });
                c.bus.write32(CFG_SECOND, if second_zero { 0 } else { 1 });
                c.bus
                    .write32(CFG_EVENT, if event_ffff { 0xffff } else { 0x42 });
                c.bus.write32(CFG_STATE, STATE);
                c.bus.write32(OBJ_IN + OBJ_VTABLE, OBJ_VT);
                put_slot(c, OBJ_VT, 0x98, delta_for(seed, &mut r), fakes::FAKE + 0x10);
                put_slot(
                    c,
                    OBJ_VT,
                    0xa0,
                    delta_for(seed + 1, &mut r),
                    fakes::FAKE + 0x20,
                );
                c.bus.write32(THIS_H + SLIDER_VALUE, value as u32);
                c.bus.write32(THIS_H + SLIDER_MAX, max as u32);
                c.bus.write32(THIS_H + SLIDER_SCREEN, SCREEN);
                c.bus.write32(SCREEN + SCREEN_MANAGER, MGR);
                c.bus.write32(MGR + OBJ_VTABLE, MGR_VT);
                put_slot(
                    c,
                    MGR_VT,
                    0x98,
                    delta_for(seed + 2, &mut r),
                    fakes::FAKE + 0x30,
                );
                let state_sound = if seed % 5 == 0 { 0 } else { SOUND_ALT };
                c.bus.write32(STATE + STATE_SOUND, state_sound);
                c.bus.write32(SOUND_ALT, SND_VT_ALT);
                put_slot(
                    c,
                    SND_VT_ALT,
                    0x10,
                    delta_for(seed + 3, &mut r),
                    fakes::FAKE + 0x40,
                );
                c.bus
                    .write32(GAME_GP.wrapping_add(DEFAULT_SOUND_GP), SND_VT_DEF);
                put_slot(
                    c,
                    SND_VT_DEF,
                    0x10,
                    delta_for(seed + 4, &mut r),
                    fakes::FAKE + 0x50,
                );
                c.g[A0][0] = high_bits(&mut r, seed) | THIS_H as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | OBJ_IN as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            handle_map,
            &[],
        );
    }

    // --- UIState_HideFlaggedScreens. -----------------------------------------------------------
    // Branches: empty list (UIList_First returns null); 1..4 nodes with bit 6 of flags set and
    // clear across the chain (virtual show with 0); sentinel end. Not reached: loop-back event
    // delivery (events off at 60 Hz).

    pair_void!(
        old_ui_state_hide_flagged_screens,
        new_ui_state_hide_flagged_screens,
        ssx3_ee::s13::f_0039e778__generated,
        a_ui_state_hide_flagged_screens
    );

    #[test]
    fn ui_state_hide_flagged_screens_boundary() {
        fakes::boundary(
            old_ui_state_hide_flagged_screens,
            new_ui_state_hide_flagged_screens,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_e778);
                flagged_fixture(c, &mut r, seed);
            },
        );
    }

    // --- UIState_ShowFlaggedScreens. -----------------------------------------------------------
    // Branches: empty list; 1..4 nodes with bit 6 set and clear across the chain (virtual show
    // with 1); sentinel end. Not reached: loop-back event delivery (events off at 60 Hz).

    pair_void!(
        old_ui_state_show_flagged_screens,
        new_ui_state_show_flagged_screens,
        ssx3_ee::s13::f_0039e7f0__generated,
        a_ui_state_show_flagged_screens
    );

    #[test]
    fn ui_state_show_flagged_screens_boundary() {
        fakes::boundary(
            old_ui_state_show_flagged_screens,
            new_ui_state_show_flagged_screens,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_e7f0);
                flagged_fixture(c, &mut r, seed);
            },
        );
    }

    // --- cUIScroll_SetRange. -------------------------------------------------------------------
    // Branches: up/down label empty or not; position moving up/down/not at all; screen null or
    // present; frame found or 0xffff (hash salt); track or thumb null; total zero; flag bit 0
    // clear/set (thumb resize, full thumb by visible == total, clamp by visible > total, partial);
    // up arrow null/present with pos zero/non-zero; down arrow null/present with
    // pos+visible below/at/above total; nsize.y equal to tsize.y with hide mode 0/1/2/other
    // (-1, 3, random) and unequal (extra null/present); signed deltas; the size vectors come
    // from the getter fakes (owned buffer lent across the slots). Whole 64-bit self (high
    // bits), sign-extended position.
    const SR_SELF: u32 = BASE + 0x8000;
    const SR_TRACK: u32 = BASE + 0x8200;
    const SR_THUMB: u32 = BASE + 0x8300;
    const SR_UP: u32 = BASE + 0x8400;
    const SR_DOWN: u32 = BASE + 0x8500;
    const SR_EXTRA: u32 = BASE + 0x8600;
    const SR_VT: u32 = BASE + 0x8700;
    const SR_SCREEN: u32 = BASE + 0x8800;

    pair_void!(
        old_cuiscroll_set_range,
        new_cuiscroll_set_range,
        ssx3_ee::s13::f_0039da20__generated,
        a_cuiscroll_set_range
    );

    fn size_records(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let ty = r.f32(60.0);
        let ny = if seed % 2 == 0 { ty } else { r.f32(60.0) };
        let recs = [
            [r.f32(50.0), ty, r.next_u32(), r.next_u32()],
            [r.f32(50.0), ny, r.next_u32(), r.next_u32()],
        ];
        for (i, rec) in recs.iter().enumerate() {
            for (j, w) in rec.iter().enumerate() {
                c.bus.write32(SIZE_REC + 0x10 * i as u32 + 4 * j as u32, *w);
            }
        }
    }

    #[test]
    fn cuiscroll_set_range_boundary() {
        fakes::boundary(
            old_cuiscroll_set_range,
            new_cuiscroll_set_range,
            300,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_da20);
                fill(c, &mut r, SR_SELF, 0x100 / 4);
                c.bus.write32(SALT, r.next_u32());
                c.bus.write8(
                    SR_SELF + SCROLL_UP_LABEL,
                    if seed % 3 == 0 { 0 } else { b'u' },
                );
                c.bus.write8(
                    SR_SELF + SCROLL_DOWN_LABEL,
                    if seed % 5 < 2 { 0 } else { b'd' },
                );
                c.bus.write32(
                    SR_SELF + SCROLL_SCREEN,
                    if seed % 7 == 0 { 0 } else { SR_SCREEN },
                );
                let old_pos = (r.next_u32() % 20) as i32;
                c.bus.write32(SR_SELF + SCROLL_POS, old_pos as u32);
                let flags = if seed % 4 < 3 { 1 } else { 0 };
                c.bus
                    .write32(SR_SELF + SCROLL_FLAGS, flags | (r.next_u32() & !1));
                let mode = [0u32, 1, 2, 3, 0xffff_ffff, r.next_u32()][(seed / 3 % 6) as usize];
                c.bus.write32(SR_SELF + SCROLL_MODE, mode);
                put_slot(
                    c,
                    SR_VT,
                    SLOT_SHOW,
                    delta_for(seed, &mut r),
                    fakes::FAKE + 0x10,
                );
                put_slot(
                    c,
                    SR_VT,
                    SLOT_GET_SIZE,
                    delta_for(seed + 1, &mut r),
                    0x0039_fe00,
                );
                put_slot(
                    c,
                    SR_VT,
                    SLOT_SET_SIZE,
                    delta_for(seed + 2, &mut r),
                    0x003a_0000,
                );
                let widgets = [
                    (SCROLL_TRACK, SR_TRACK, seed % 13 == 1),
                    (SCROLL_THUMB, SR_THUMB, seed % 11 == 2),
                    (SCROLL_UP, SR_UP, seed % 5 == 3),
                    (SCROLL_DOWN, SR_DOWN, seed % 6 == 4),
                    (SCROLL_EXTRA, SR_EXTRA, seed % 3 == 1),
                ];
                for (off, at, none) in widgets {
                    c.bus.write32(SR_SELF + off, if none { 0 } else { at });
                    fill(c, &mut r, at, 0x80 / 4);
                    c.bus.write32(at + OBJ_VTABLE, SR_VT);
                    for k in [0x44u32, 0x48, 0x4c] {
                        c.bus.write32(at + k, r.f32(100.0));
                    }
                }
                size_records(c, &mut r, seed);
                let total = if seed % 9 == 5 {
                    0
                } else {
                    1 + r.next_u32() % 30
                };
                let visible = match seed % 5 {
                    0 => total,
                    1 => total + 1 + r.next_u32() % 5,
                    _ => r.next_u32() % 12,
                };
                let pos = match seed % 4 {
                    0 => old_pos + 1 + (r.next_u32() % 5) as i32,
                    1 => old_pos - 1 - (r.next_u32() % 5) as i32,
                    2 => old_pos,
                    _ => 0,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | SR_SELF as u64;
                c.g[A1][0] = sx(pos as u32);
                c.g[A2][0] = (r.next_u32() as u64) << 32 | visible as u64;
                c.g[A3][0] = (r.next_u32() as u64) << 32 | total as u64;
            },
        );
    }

    // --- cUISlider_Render. ---------------------------------------------------------------------
    // Branches: first end null, second end null, both present; edge float arguments and screen
    // offsets; count/step values (count 1 divides by zero); signed deltas; the size vectors come
    // from the getter fakes; whole 64-bit self.
    const SL_SELF: u32 = BASE + 0x9000;
    const SL_A: u32 = BASE + 0x9200;
    const SL_B: u32 = BASE + 0x9300;
    const SL_VT_A: u32 = BASE + 0x9400;
    const SL_VT_B: u32 = BASE + 0x9500;

    pair_void!(
        old_c_ui_slider_render,
        new_c_ui_slider_render,
        ssx3_ee::s13::f_0039e130__generated,
        a_c_ui_slider_render
    );

    #[test]
    fn c_ui_slider_render_boundary() {
        fakes::boundary(
            old_c_ui_slider_render,
            new_c_ui_slider_render,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_e130);
                fill(c, &mut r, SL_SELF, 0x100 / 4);
                c.bus
                    .write32(SL_SELF + SLIDER_END_A, if seed % 7 == 0 { 0 } else { SL_A });
                c.bus
                    .write32(SL_SELF + SLIDER_END_B, if seed % 7 == 1 { 0 } else { SL_B });
                c.bus.write32(SL_SELF + WIDGET_X, r.edge_f32());
                c.bus.write32(SL_SELF + WIDGET_Y, r.edge_f32());
                c.bus.write32(SL_SELF + SLIDER_VALUE, r.next_u32() % 9);
                c.bus.write32(SL_SELF + SLIDER_MAX, 1 + r.next_u32() % 6);
                for (obj, vt) in [(SL_A, SL_VT_A), (SL_B, SL_VT_B)] {
                    fill(c, &mut r, obj, 0x80 / 4);
                    c.bus.write32(obj + OBJ_VTABLE, vt);
                    for k in [0x44u32, 0x48, 0x4c] {
                        c.bus.write32(obj + k, r.edge_f32());
                    }
                }
                for (i, vt) in [SL_VT_A, SL_VT_B].into_iter().enumerate() {
                    put_slot(
                        c,
                        vt,
                        SLOT_RENDER,
                        delta_for(seed + i as u32, &mut r),
                        fakes::FAKE + 0x10 * i as u32,
                    );
                    put_slot(
                        c,
                        vt,
                        SLOT_GET_SIZE,
                        delta_for(seed + 2 + i as u32, &mut r),
                        0x0039_fe00,
                    );
                }
                for rec in 0..2u32 {
                    c.bus.write32(SIZE_REC + 0x10 * rec, r.f32(50.0));
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SL_SELF as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    fn flagged_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, STATE_F, 0x40 / 4);
        fill(c, r, VT_F, 0x80 / 4);
        let nodes = seed % 5;
        let node_at = |i: u32| NODES_F + 0x100 * i;
        c.bus.write32(STATE_F + STATE_SCREEN_LIST + 4, node_at(0));
        for i in 0..nodes {
            let n = node_at(i);
            fill(c, r, n, 0x80 / 4);
            c.bus.write32(n, 0);
            c.bus.write32(n + NODE_NEXT, node_at(i + 1));
            c.bus.write32(n + NODE_VTABLE, VT_F);
            let bit6 = if (seed + i) % 2 == 0 { 0x40 } else { 0 };
            c.bus.write32(n + NODE_FLAGS, (r.next_u32() & !0x40) | bit6);
        }
        let term = node_at(nodes);
        fill(c, r, term, 0x80 / 4);
        c.bus.write32(term, 0);
        c.bus.write32(term + NODE_NEXT, term);
        put_slot(
            c,
            VT_F,
            FLAGGED_SHOW_SLOT,
            delta_for(seed, r),
            fakes::FAKE + 0x60,
        );
        c.g[A0][0] = high_bits(r, seed) | STATE_F as u64;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }
}
