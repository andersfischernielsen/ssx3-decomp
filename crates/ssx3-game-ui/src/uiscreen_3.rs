//! `uiscreen_3` (ui), native list `list-n28-ui-uiscreen-3`.
//!
//! The slider destructor and input handler, and the two flagged-screen show/hide walks.
//! Guest objects stay in RAM at their real layouts, reached through the named offsets below.
//! Calls into code that is still register-level stay whole-register calls by address
//! (`call_full`), so the call logs match the generated twins' (same-unit calls included).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers a callee ignores, and event back-edge timing (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//!
//! Held (Rule 4, callee-written guest-stack scratch):
//! - `cuiscroll_set_range` (0x39da20): the legacy virtual size getters (slot +0xa0) write the
//!   track and thumb sV4 vectors at frame+0x20..frame+0x2f and frame+0x30..frame+0x3f; the body
//!   reads them back and passes frame+0x30 to the thumb setter (slot +0xa8).
//!   Frontier: frame+0x20..frame+0x3f.
//! - `cUISlider_Render` (0x39e130): the legacy virtual size getters (slot +0xa0) write s1/s2 at
//!   frame+0x10..frame+0x1b and frame+0x20..frame+0x2b; the body reads s1.x/s2.x to place the
//!   second end. Frontier: frame+0x10..frame+0x1b and frame+0x20..frame+0x2b.
//!
//! Kernel services: none.

use crate::abi::{arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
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

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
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
        });
        c.bus.write32(GATE, MAGIC);
    }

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
