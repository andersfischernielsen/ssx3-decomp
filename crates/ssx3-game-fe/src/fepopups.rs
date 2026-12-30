//! n16 writer 1: the `cFEPopupConfirm` family (`fepopup.cpp`): construction and destruction,
//! screen hooks, widget lookup, layout, text measuring and wrapping, option handling.
//!
//! The popup object (`cScreenPopup`, `0x350` bytes) keeps its address and layout while the
//! register-level front end still reads it: every field is read and written through the named
//! offsets of `mod pf`. Everything else is Rust: loop counters, widget tables, float
//! temporaries (PS2 floats through `FpuF32`), the vectors and colours handed to a legacy callee
//! (a few words of scratch below `sp` for the duration of one call, as `feasyncfile_4` does).
//! Legacy callees stay address bridges that prepare exactly the registers the old body
//! prepared; `v0` is forwarded where the old body returned a callee's answer unchanged.
//!
//! No cycle charges, no `Frame::open`, no kernel objects. The sizes, measured rectangles and
//! wrap widths the layout functions pass between each other are owned Rust values (the
//! `widget_size_value`, `measure_desc_value`, `measure_line_value`, `*_wrap_width_value`
//! cores and `accumulate_size_value`); their adapters store the same words for the register-level
//! callers. Buffers lent to a callee are filled by this code (a vec3 or colour, a size record
//! behind a widget's virtual slot `0xa0`) and read back only across that virtual boundary.

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{A1, A2, A3, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::tick;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers.

/// `base + field` as a guest address.
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + field` sign-extended into a whole register (an interior pointer).
fn sub(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

/// `lw base+field`, sign-extended.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// `lwc1 base+field`: the raw bits of a PS2 float.
fn rdf(c: &mut Cpu, base: u64, field: u32) -> FpuF32 {
    FpuF32(c.lwu(at(base, field)) as u32)
}

/// `swc1 base+field`.
fn wrf(c: &mut Cpu, base: u64, field: u32, value: FpuF32) {
    c.sw(at(base, field), u64::from(value.0));
}

/// The float at `gp + offset` (a `.lit4`/`.sdata` constant the old body loaded by `lwc1`).
fn gpf(c: &mut Cpu, offset: i32) -> FpuF32 {
    let address = (c.g[GP][0] as u32).wrapping_add(offset as u32);
    FpuF32(c.lwu(address) as u32)
}

/// `lw gp+offset`, sign-extended.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = (c.g[GP][0] as u32).wrapping_add(offset as u32);
    c.lw(address)
}

/// `cvt.s.w` of the low word of `value`.
fn int_to_float(value: u64) -> FpuF32 {
    FpuF32::from_i32(value as u32 as i32)
}

/// Copy `count` words (a 12- or 16-byte block the old body moved with `ldl/ldr` pairs and `lw`).
fn copy_words(c: &mut Cpu, source: u32, destination: u32, count: u32) {
    for i in 0..count {
        let word = c.lwu(source.wrapping_add(4 * i));
        c.sw(destination.wrapping_add(4 * i), word);
    }
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + vtable_field`: the adjusted `this` and the target.
fn vslot(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = rd(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Call the virtual method at byte offset `slot` of `object`'s table (`this = object + delta`,
/// the table pointer at `object + vtable_field`); `args` follow `this` in a1...
fn vcall(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32, args: &[u64]) -> R<u64> {
    let (receiver, target) = vslot(c, object, vtable_field, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

/// A virtual call on a UI widget (the vtable pointer sits at `+8`).
fn wcall(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    vcall(c, widget, pf::VTABLE, slot, args)
}

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// Layouts.

/// The popup object (`cScreenPopup`, derived from the UI state object) and the widgets it
/// holds. Offsets are the old body's; the names follow the C++ where it has them.
mod pf {
    pub const VTABLE: u32 = 0x08;
    pub const ENGINE: u32 = 0x10;
    pub const SCREEN: u32 = 0x40;
    /// `0x48`..`0x8c`: the widgets `FindWidgets` looks up on the screen (see `WIDGETS`).
    pub const TITLE_BACK: u32 = 0x48;
    pub const TITLE_BACK2: u32 = 0x4c;
    pub const BODY_BACK: u32 = 0x50;
    pub const BODY_BACK2: u32 = 0x54;
    pub const FRAME_LEFT: u32 = 0x58;
    pub const FRAME_RIGHT: u32 = 0x5c;
    pub const FRAME_TOP: u32 = 0x60;
    pub const BACKGROUND: u32 = 0x68;
    pub const OPTION_BOX: u32 = 0x6c;
    pub const TEXT_70: u32 = 0x70;
    pub const TEXT_74: u32 = 0x74;
    pub const TEXT_78: u32 = 0x78;
    pub const TEXT_7C: u32 = 0x7c;
    pub const TEXT_80: u32 = 0x80;
    pub const TEXT_88: u32 = 0x88;
    /// Five option widgets (`0x90 + 4 * i`).
    pub const OPTIONS: u32 = 0x90;
    pub const OPTION_COUNT: u32 = 5;
    /// The transition-in step counter, its limit and the per-step scale increments.
    pub const STEP: u32 = 0xa4;
    pub const STEP_LIMIT: u32 = 0xa8;
    pub const STEP_X: u32 = 0xac;
    pub const STEP_Y: u32 = 0xb0;
    /// The embedded configuration block (`cFEPopupConfirm_Cfg*`).
    pub const CONFIG: u32 = 0xbc;
    /// The background scale (`vec3`, one float per axis).
    pub const SCALE: u32 = 0x278;
    pub const STRING_2B0: u32 = 0x2b0;
    pub const STRING_2B4: u32 = 0x2b4;
    pub const SELECTION_FLAG: u32 = 0x2a8;
    pub const SCREEN_READY: u32 = 0x2b8;
    pub const FIRST_DONE: u32 = 0x2bc;
    pub const SELECTED: u32 = 0x2c4;
    pub const SELECTED_ENABLED: u32 = 0x30c;
    pub const BACKGROUND_FLAG_310: u32 = 0x310;
    pub const BACKGROUND_KIND: u32 = 0x31c;
}

const POPUP_VTABLE: u32 = 0x0046_cbd8;
const DEFAULT_STRING_GP: i32 = 0x0da0;
const UI_STATE_CTOR: u32 = 0x0039_e318;
const UI_STATE_DTOR: u32 = 0x0039_e390;
const UI_STATE_DESTROY_SCREEN: u32 = 0x0039_e4a0;
const CFG_CTOR: u32 = 0x001c_55f8;
const CFG_DTOR: u32 = 0x001c_5750;
const BX_STRING_DTOR: u32 = 0x0031_8260;
const MEMSET: u32 = 0x0041_6210;
const STR_HASH: u32 = 0x0031_7670;
const UI_ADD_SCREEN: u32 = 0x0039_7cc0;
const UI_PLAY_FRAME: u32 = 0x0039_c870;
const UI_FRAME_BY_LABEL: u32 = 0x0039_c778;
const UI_OBJECT_BY_HASH: u32 = 0x0039_d860;
const SELECT_OPTION: u32 = 0x001c_75c8;
const SET_FADE: u32 = 0x001c_5f20;
const APPLY_CONFIG: u32 = 0x001c_6b08;
const APPLY_BACKGROUND_SCALE: u32 = 0x001c_7738;
const QUAD_6788: u32 = 0x004c_6788;
const QUAD_6798: u32 = 0x004c_6798;

// ---------------------------------------------------------------------------------------------
// Construction, destruction and the screen hooks.

/// `cFEPopupConfirm_BaseCtor(this, a1, a2, a3)` (0x1c58e8): runs the UI-state constructor with
/// the caller's arguments, the configuration constructor on `this + 0xbc`, clears the pointers
/// and flags, memsets the five confirmation elements at `this + 0x2d0` and sets the defaults.
/// Returns `this`.
pub fn popup_confirm_base_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, pf::VTABLE, sx(POPUP_VTABLE));
    call(c, CFG_CTOR, &[sub(this, pf::CONFIG)])?;
    let default_name = gpw(c, DEFAULT_STRING_GP);
    wr(c, this, 0x2c4, u64::MAX);
    wr(c, this, pf::STRING_2B4, default_name);
    wr(c, this, pf::STRING_2B0, default_name);
    for field in [
        pf::SELECTION_FLAG,
        pf::SCREEN_READY,
        pf::FIRST_DONE,
        pf::SELECTED_ENABLED,
        0x2c0,
        0x314,
    ] {
        wr(c, this, field, 0);
    }
    for i in 0..5u32 {
        call(c, MEMSET, &[sub(this, 0x2d0 + 12 * i), 0, 12])?;
    }
    wr(c, this, 0x48, 0);
    wr(c, this, 0x310, 1);
    wr(c, this, 0x4c, 0);
    for field in [
        0x6c, 0x70, 0x74, 0x78, 0x7c, 0x80, 0x88, 0x84, 0x8c, 0x64, 0x50, 0x54, 0x58, 0x5c, 0x60,
        0x68,
    ] {
        wr(c, this, field, 0);
    }
    for i in (0..5u32).rev() {
        wr(c, this, pf::OPTIONS + 4 * i, 0);
    }
    wr(c, this, pf::BACKGROUND_KIND, 0);
    let one = FpuF32::ONE;
    for axis in 0..3u32 {
        wrf(c, this, pf::SCALE + 4 * axis, one);
    }
    wr(c, this, 0x2c8, 0);
    wr(c, this, 0x2cc, 0);
    copy_words(c, QUAD_6788, at(this, 0x32c), 4);
    copy_words(c, QUAD_6798, at(this, 0x33c), 4);
    wr(c, this, 0x328, 0x3f);
    Ok(this)
}
pub fn popup_confirm_base_ctor_a(c: &mut Cpu) {
    adapt(c, popup_confirm_base_ctor_a_entry)
}

fn popup_confirm_base_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(popup_confirm_base_ctor(c, this, a1, a2, a3)?))
}

/// `cFEPopupConfirm_BaseDtor(this, flags)` (0x1c5a90): restore the vtable, destroy the two
/// name strings and the configuration, then the UI-state destructor (whose answer is returned).
///
/// The old body never touches `a2`/`a3`: the incoming lanes reach the first callee and every
/// later callee sees whatever the previous one left. The UI-state destructor deletes its list
/// nodes through virtual slots the argument audit cannot bound (`UIList_DeleteAll` 0x397948), so
/// both lanes are carried whole from call to call instead of being dropped (the oracle compares
/// every lane below the last one the typed call passes, so `a2` travels with `a3`).
pub fn popup_confirm_base_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, pf::VTABLE, sx(POPUP_VTABLE));
    call(c, BX_STRING_DTOR, &[sub(this, pf::STRING_2B4), 2, a2, a3])?;
    let (a2, a3) = (c.g[A2][0], c.g[A3][0]);
    call(c, BX_STRING_DTOR, &[sub(this, pf::STRING_2B0), 2, a2, a3])?;
    let (a2, a3) = (c.g[A2][0], c.g[A3][0]);
    call(c, CFG_DTOR, &[sub(this, pf::CONFIG), 2, a2, a3])?;
    let (a2, a3) = (c.g[A2][0], c.g[A3][0]);
    call(c, UI_STATE_DTOR, &[this, flags, a2, a3])
}
pub fn popup_confirm_base_dtor_a(c: &mut Cpu) {
    adapt(c, popup_confirm_base_dtor_a_entry)
}

fn popup_confirm_base_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(popup_confirm_base_dtor(c, this, flags, a2, a3)?))
}

const NAME_SCREEN: u32 = 0x004a_1c40;
const NAME_FRAME_LABEL: u32 = 0x004a_1c48;

/// `cFEPopupConfirm_v04(this)` (0x1c5af8, `onCreateScreen`): add the popup screen to the engine
/// and start its first frame.
pub fn popup_confirm_v04(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, pf::ENGINE);
    let hash = call(c, STR_HASH, &[sx(NAME_SCREEN)])?;
    let screen = call(c, UI_ADD_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, pf::SCREEN, screen);
    if screen != 0 {
        wr(c, this, pf::SCREEN_READY, 1);
        call(c, UI_PLAY_FRAME, &[screen, 0, 0])?;
    }
    Ok(())
}
pub fn popup_confirm_v04_a(c: &mut Cpu) {
    adapt(c, popup_confirm_v04_a_entry)
}

fn popup_confirm_v04_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    popup_confirm_v04(c, this)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_v05(this, a1, a2, a3)` (0x1c5b68, `onDestroyScreen`): clear the ready flag
/// and forward the caller's arguments to the base class; its answer is returned.
pub fn popup_confirm_v05(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, pf::SCREEN_READY, 0);
    call(c, UI_STATE_DESTROY_SCREEN, &[this, a1, a2, a3])
}
pub fn popup_confirm_v05_a(c: &mut Cpu) {
    adapt(c, popup_confirm_v05_a_entry)
}

fn popup_confirm_v05_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(popup_confirm_v05(c, this, a1, a2, a3)?))
}

const SLOT_SET_STATIC: u32 = 0x40;
const SLOT_SET_VISIBLE: u32 = 0x48;
const SLOT_ENABLE: u32 = 0x38;
const SLOT_FOCUS: u32 = 0xa0;

/// `cFEPopupConfirm_v06(this)` (0x1c5b88, `onGainFocus`): with an option box, show it fully,
/// select the current option and tell the owner.
pub fn popup_confirm_v06(c: &mut Cpu, this: u64) -> Flow {
    if rd(c, this, pf::OPTION_BOX) == 0 {
        return Ok(());
    }
    // `f12 = 1.0` is the fade argument (`SetFade(this, t)`).
    set_fade_call(c, this, FpuF32::ONE)?;
    let widget = rd(c, this, pf::OPTION_BOX);
    wcall(c, widget, SLOT_SET_STATIC, &[0, widget])?;
    let selected = rd(c, this, pf::SELECTED);
    let enabled = rd(c, this, pf::SELECTED_ENABLED);
    let widget = rd(c, this, pf::OPTION_BOX);
    call(c, SELECT_OPTION, &[this, widget, selected, enabled])?;
    let widget = rd(c, this, pf::OPTION_BOX);
    wcall(c, widget, SLOT_ENABLE, &[1, widget])?;
    let widget = rd(c, this, pf::OPTION_BOX);
    vcall(c, this, pf::VTABLE, SLOT_FOCUS, &[widget, 5, 0])?;
    Ok(())
}
pub fn popup_confirm_v06_a(c: &mut Cpu) {
    adapt(c, popup_confirm_v06_a_entry)
}

fn popup_confirm_v06_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    popup_confirm_v06(c, this)?;
    Ok(Out::VOID)
}

/// `SetFade(this, t)` through the address (the `f12` argument is the fade amount).
fn set_fade_call(c: &mut Cpu, this: u64, fade: FpuF32) -> R<u64> {
    c.f[12] = fade.0;
    call(c, SET_FADE, &[this])
}

/// `cFEPopupConfirm_v07(this, first)` (0x1c5c30, the transition-in step): on the first step
/// set up the configuration, the background scale and the step table; every step moves the
/// background scale towards its target. Returns 0 while more steps follow, 1 when done.
///
/// Tick rate: the grow-in is a 60 Hz timeline: the step goes up once per 60 Hz frame of the
/// popup (`tick::frame60_due`); exact at 60.
pub fn popup_confirm_transition_in(c: &mut Cpu, this: u64, first: u64) -> R<u64> {
    if first != 0 {
        let start = gpf(c, -0x5908);
        wr(c, this, pf::FIRST_DONE, 1);
        call(c, APPLY_CONFIG, &[this, sub(this, pf::CONFIG)])?;
        lend(c, 0x10, |c, vec| {
            c.sw(vec, u64::from(start.0));
            c.sw(vec + 4, u64::from(start.0));
            c.sw(vec + 8, u64::from(FpuF32::ONE.0));
            call(c, APPLY_BACKGROUND_SCALE, &[this, sx(vec)])
        })?;
        if rd(c, this, pf::BACKGROUND_KIND) == 1 {
            set_fade_call(c, this, FpuF32::ZERO)?;
        }
        let hash = call(c, STR_HASH, &[sx(NAME_FRAME_LABEL)])?;
        let screen = rd(c, this, pf::SCREEN);
        let frame = call(c, UI_FRAME_BY_LABEL, &[screen, hash])?;
        wr(
            c,
            this,
            pf::STEP_LIMIT,
            if frame == 0xffff { 0x19 } else { frame },
        );
        let mut limit = rd(c, this, pf::STEP_LIMIT);
        if limit == 1 {
            wr(c, this, pf::STEP_LIMIT, 2);
            limit = rd(c, this, pf::STEP_LIMIT);
        }
        let end = gpf(c, -0x5904);
        let scale_x = rdf(c, this, pf::SCALE);
        let scale_y = rdf(c, this, pf::SCALE + 4);
        let steps = int_to_float((limit as u32).wrapping_sub(1) as u64);
        wr(c, this, pf::STEP, 1);
        wrf(c, this, pf::STEP_X, (scale_x - end).div(steps));
        wrf(c, this, pf::STEP_Y, (scale_y - end).div(steps));
    }
    if rd(c, this, pf::BACKGROUND_KIND) == 1 {
        let step = int_to_float(rd(c, this, pf::STEP));
        let step_y = rdf(c, this, pf::STEP_Y);
        let step_x = rdf(c, this, pf::STEP_X);
        let base = gpf(c, -0x5900);
        let x = step * step_x + base;
        let y = step * step_y + base;
        // The vec3 lent to the one callee (an accepted bridge). The old frame leaves its z as a
        // stale stack word (`sColour` has no third component set in the C++); the native code
        // gives the unit scale, which the first step's vector also carries.
        lend(c, 0x10, |c, vec| {
            c.sw(vec, u64::from(x.0));
            c.sw(vec + 4, u64::from(y.0));
            c.sw(vec + 8, u64::from(FpuF32::ONE.0));
            call(c, APPLY_BACKGROUND_SCALE, &[this, sx(vec)])
        })?;
        let step = rd(c, this, pf::STEP);
        let limit = rd(c, this, pf::STEP_LIMIT);
        if (step as i64) < (limit as i64) {
            // The next step once per 60 Hz frame of this popup.
            let key = at(this, pf::STEP);
            if tick::frame60_due(c, key, step as u32) {
                let next = (step as u32).wrapping_add(1);
                wr(c, this, pf::STEP, sx(next));
                tick::frame60_ran(c, key, next);
            }
            return Ok(0);
        }
    } else {
        lend(c, 0x10, |c, vec| {
            copy_words(c, at(this, pf::SCALE), vec, 3);
            call(c, APPLY_BACKGROUND_SCALE, &[this, sx(vec)])
        })?;
    }
    Ok(1)
}
pub fn popup_confirm_transition_in_a(c: &mut Cpu) {
    adapt(c, popup_confirm_transition_in_a_entry)
}

fn popup_confirm_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let first = a.d(1);
    Ok(Out::raw(popup_confirm_transition_in(c, this, first)?))
}

/// `cFEPopupConfirm_TransitionOut(this)` (0x1c5dd0, `onLoseTransition`): always done.
pub fn popup_confirm_transition_out() -> u64 {
    1
}
pub fn popup_confirm_transition_out_a(c: &mut Cpu) {
    let value = popup_confirm_transition_out();
    c.g[V0][0] = value;
    abi::ret(c);
}

/// `cFEPopupConfirm_SetContentVisible(this, visible)` (0x1c5e58): pass the flag to the slot-9
/// method of the five text widgets that exist.
pub fn popup_confirm_set_content_visible(c: &mut Cpu, this: u64, visible: u64) -> Flow {
    for field in [
        pf::TEXT_70,
        pf::TEXT_74,
        pf::TEXT_78,
        pf::TEXT_7C,
        pf::TEXT_88,
    ] {
        let widget = rd(c, this, field);
        if widget != 0 {
            wcall(c, widget, SLOT_SET_VISIBLE, &[visible, widget])?;
        }
    }
    Ok(())
}
pub fn popup_confirm_set_content_visible_a(c: &mut Cpu) {
    adapt(c, popup_confirm_set_content_visible_a_entry)
}

fn popup_confirm_set_content_visible_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let visible = a.d(1);
    popup_confirm_set_content_visible(c, this, visible)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// Fade, widget lookup and background style.

const SLOT_SET_COLOUR: u32 = 0x58;
const SLOT_GET_RECT: u32 = 0xa0;
const NAME_FADE_A: u32 = 0x004a_1c50;
const NAME_FADE_B: u32 = 0x004a_1c58;
const NAME_FADE_C: u32 = 0x004a_15e0;

/// One widget's colour with its first word replaced by the fade: `widget + 0x1c` (four words)
/// copied to scratch, passed to the widget's colour slot (the widget stays in `a2`).
fn set_widget_fade(c: &mut Cpu, widget: u64, fade: FpuF32) -> Flow {
    lend(c, 0x10, |c, colour| {
        copy_words(c, at(widget, 0x1c), colour, 4);
        c.sw(colour, u64::from(fade.0));
        wcall(c, widget, SLOT_SET_COLOUR, &[sx(colour), widget])
    })?;
    Ok(())
}

/// `cFEPopupConfirm_SetFade(this, t)` (0x1c5f20): fade the five text widgets, the three named
/// screen objects and the five option widgets to `t`.
pub fn popup_confirm_set_fade(c: &mut Cpu, this: u64, fade: FpuF32) -> Flow {
    for field in [
        pf::TEXT_70,
        pf::TEXT_74,
        pf::TEXT_78,
        pf::TEXT_7C,
        pf::TEXT_88,
    ] {
        let widget = rd(c, this, field);
        if widget != 0 {
            set_widget_fade(c, widget, fade)?;
        }
    }
    for name in [NAME_FADE_A, NAME_FADE_B, NAME_FADE_C] {
        let widget = find_by_name(c, this, name)?;
        if widget != 0 {
            set_widget_fade(c, widget, fade)?;
        }
    }
    for i in 0..pf::OPTION_COUNT {
        let widget = rd(c, this, pf::OPTIONS + 4 * i);
        if widget != 0 {
            set_widget_fade(c, widget, fade)?;
        }
    }
    Ok(())
}
pub fn popup_confirm_set_fade_a(c: &mut Cpu) {
    adapt(c, popup_confirm_set_fade_a_entry)
}

fn popup_confirm_set_fade_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let fade = a.f(0);
    popup_confirm_set_fade(c, this, fade)?;
    Ok(Out::VOID)
}

/// `GetHashValue32(name)` then `cUIScreen_getObjectByHashName(screen, hash)`: the screen object
/// named by the string at `name`, or 0 (the screen is read after the hash call).
fn find_by_name(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
    let hash = call(c, STR_HASH, &[sx(name)])?;
    let screen = rd(c, this, pf::SCREEN);
    call(c, UI_OBJECT_BY_HASH, &[screen, hash])
}

/// One `FindWidgets` lookup: the screen object's name, where its position (three words from
/// `object + 0x44`) and rectangle go, and which popup field keeps the object.
struct Lookup {
    name: u32,
    position: Option<u32>,
    rect: Option<u32>,
    field: u32,
}

const fn lookup(name: u32, position: Option<u32>, rect: Option<u32>, field: u32) -> Lookup {
    Lookup {
        name,
        position,
        rect,
        field,
    }
}

const LOOKUPS: [Lookup; 18] = [
    lookup(0x004a_1c60, Some(0x188), Some(0x1f4), 0x48),
    lookup(0x004a_1c68, Some(0x194), None, 0x4c),
    lookup(0x0046_5fa8, None, None, 0x64),
    lookup(0x0046_5fb8, Some(0x230), None, 0x54),
    lookup(0x0046_5fc8, Some(0x224), None, 0x50),
    lookup(0x0046_5fd8, Some(0x248), None, 0x5c),
    lookup(0x0046_5fe8, Some(0x23c), Some(0x218), 0x58),
    lookup(0x004a_1c70, Some(0x254), None, 0x60),
    lookup(0x0046_5ff8, None, None, 0x68),
    lookup(0x0045_db90, Some(0x1a0), None, 0x6c),
    lookup(0x004a_1c78, Some(0x1ac), None, 0x70),
    lookup(0x0046_6008, Some(0x1c4), None, 0x74),
    lookup(0x0046_6018, Some(0x1b8), None, 0x7c),
    lookup(0x0046_6028, Some(0x1d0), None, 0x78),
    lookup(0x0046_6038, Some(0x1dc), None, 0x80),
    lookup(0x0046_6048, Some(0x1e8), None, 0x88),
    lookup(0x0046_6058, None, None, 0x84),
    lookup(0x0046_6070, Some(0x200), Some(0x20c), 0x8c),
];

/// `cFEPopupConfirm_FindWidgets(this)` (0x1c6230): look the popup's widgets up on its screen by
/// name, keeping each found object, its position and (for three of them) its rectangle; then
/// the five `Option%d` widgets.
pub fn popup_confirm_find_widgets(c: &mut Cpu, this: u64) -> Flow {
    for entry in &LOOKUPS {
        let object = find_by_name(c, this, entry.name)?;
        if object == 0 {
            continue;
        }
        if let Some(position) = entry.position {
            copy_words(c, at(object, 0x44), at(this, position), 3);
        }
        if let Some(rect) = entry.rect {
            wcall(c, object, SLOT_GET_RECT, &[sub(this, rect)])?;
        }
        wr(c, this, entry.field, object);
    }
    for i in 0..pf::OPTION_COUNT {
        // The old body formatted `Option%d` with `sprintf` into a stack buffer and hashed it.
        let hash = sx(crate::ui_boundaries::str_hash_bytes(
            format!("Option{i}").as_bytes(),
        ));
        let screen = rd(c, this, pf::SCREEN);
        let object = call(c, UI_OBJECT_BY_HASH, &[screen, hash])?;
        if object != 0 {
            wr(c, this, pf::OPTIONS + 4 * i, object);
        }
    }
    Ok(())
}
pub fn popup_confirm_find_widgets_a(c: &mut Cpu) {
    adapt(c, popup_confirm_find_widgets_a_entry)
}

fn popup_confirm_find_widgets_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    popup_confirm_find_widgets(c, this)?;
    Ok(Out::VOID)
}

const SHOW_WIDGET: u32 = 0x001c_a4c0;
const HIDE_WIDGET: u32 = 0x001c_a488;
const COLOUR_6788: u32 = 0x004c_6788;
const COLOUR_6798: u32 = 0x004c_6798;
const COLOUR_67A8: u32 = 0x004c_67a8;

#[derive(Clone, Copy)]
enum Visibility {
    Show,
    Hide,
}

/// `ShowWidget`/`HideWidget(this, widget)` on the popup field `field`.
fn set_shown(c: &mut Cpu, this: u64, field: u32, how: Visibility) -> Flow {
    let widget = rd(c, this, field);
    let target = match how {
        Visibility::Show => SHOW_WIDGET,
        Visibility::Hide => HIDE_WIDGET,
    };
    call(c, target, &[this, widget])?;
    Ok(())
}

const STYLE_ONLINE: [(u32, Visibility); 9] = [
    (0x64, Visibility::Show),
    (0x48, Visibility::Show),
    (0x4c, Visibility::Show),
    (0x50, Visibility::Hide),
    (0x54, Visibility::Hide),
    (0x58, Visibility::Hide),
    (0x5c, Visibility::Hide),
    (0x60, Visibility::Hide),
    (0x68, Visibility::Hide),
];
const STYLE_BLUE: [(u32, Visibility); 9] = [
    (0x64, Visibility::Show),
    (0x50, Visibility::Show),
    (0x54, Visibility::Show),
    (0x58, Visibility::Show),
    (0x5c, Visibility::Show),
    (0x60, Visibility::Show),
    (0x48, Visibility::Hide),
    (0x4c, Visibility::Hide),
    (0x68, Visibility::Hide),
];
const STYLE_BLACK: [(u32, Visibility); 9] = [
    (0x48, Visibility::Hide),
    (0x4c, Visibility::Hide),
    (0x50, Visibility::Hide),
    (0x54, Visibility::Hide),
    (0x58, Visibility::Hide),
    (0x5c, Visibility::Hide),
    (0x60, Visibility::Hide),
    (0x64, Visibility::Hide),
    (0x68, Visibility::Show),
];

/// `cFEPopupConfirm_ApplyBackgroundStyle(this)` (0x1c66e8): per background kind (0 online,
/// 1 blue, 2 black) show and hide the background widgets, colour the four text widgets and set
/// the two colour quads at `this + 0x32c`.
pub fn popup_confirm_apply_background_style(c: &mut Cpu, this: u64) -> Flow {
    let kind = rd(c, this, pf::BACKGROUND_KIND);
    let (visibility, text_colour, quads): (&[(u32, Visibility)], u32, [u32; 2]) = match kind {
        0 => (&STYLE_ONLINE[..], COLOUR_6798, [COLOUR_6788, COLOUR_6798]),
        1 => (&STYLE_BLUE[..], COLOUR_6798, [COLOUR_6788, COLOUR_6798]),
        2 => (&STYLE_BLACK[..], COLOUR_6788, [COLOUR_67A8, COLOUR_6788]),
        _ => return Ok(()),
    };
    for &(field, how) in visibility {
        set_shown(c, this, field, how)?;
    }
    for field in [pf::TEXT_74, pf::TEXT_78, pf::TEXT_7C, pf::TEXT_80] {
        let widget = rd(c, this, field);
        if widget != 0 {
            wcall(c, widget, SLOT_SET_COLOUR, &[sx(text_colour), widget])?;
        }
    }
    copy_words(c, quads[0], at(this, 0x32c), 4);
    copy_words(c, quads[1], at(this, 0x33c), 4);
    Ok(())
}
pub fn popup_confirm_apply_background_style_a(c: &mut Cpu) {
    adapt(c, popup_confirm_apply_background_style_a_entry)
}

fn popup_confirm_apply_background_style_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    popup_confirm_apply_background_style(c, this)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// Applying a configuration.

const LAYOUT_TITLE: u32 = 0x001c_8678;
const LAYOUT_BODY_TEXT: u32 = 0x001c_7258;
const LAYOUT_OPTIONS: u32 = 0x001c_7388;
const LAYOUT_MENU: u32 = 0x001c_8758;
const POSITION_BUTTONS: u32 = 0x001c_88c8;
const LAYOUT_POST_TEXT: u32 = 0x001c_7040;
const ADJUST_DRAW_LAYER: u32 = 0x001c_9cd0;
const APPLY_BACKGROUND_STYLE: u32 = 0x001c_66e8;
const LAYOUT_FRAME: u32 = 0x001c_7c20;
const LAYOUT_TEXT_ENTRY_BOX: u32 = 0x001c_7eb0;
const CHECK_AND_FIX_TEXT_ENTRY: u32 = 0x001c_a6a0;
const FIND_WIDGETS: u32 = 0x001c_6230;
const CFG_GET_OPTION_CONFIRM: u32 = 0x001c_58d0;

/// The configuration block at `this + 0xbc` (`cFEPopupConfirm_Cfg*`).
mod cb {
    pub const TEXT_ENTRY: u32 = 0x00;
    pub const FLAG_90: u32 = 0x90;
    pub const FLAG_94: u32 = 0x94;
    pub const FLAG_98: u32 = 0x98;
    pub const VEC_9C: u32 = 0x9c;
    pub const FLAG_A8: u32 = 0xa8;
    pub const SELECTED: u32 = 0xac;
    pub const WIDTH: u32 = 0xb0;
    pub const FLAG_B8: u32 = 0xb8;
    pub const FLAG_BC: u32 = 0xbc;
    pub const BACKGROUND_KIND: u32 = 0xc0;
    pub const FLAG_C4: u32 = 0xc4;
}

/// `cFEPopupConfirm_ApplyConfig(this, cfg)` (0x1c6b08): find the widgets, copy the
/// configuration into the popup, size the popup and lay every part out.
pub fn popup_confirm_apply_config(c: &mut Cpu, this: u64, config: u64) -> Flow {
    call(c, FIND_WIDGETS, &[this])?;
    let value = rd(c, config, cb::FLAG_94);
    wr(c, this, 0x18, value);
    let value = rd(c, config, cb::FLAG_98);
    wr(c, this, 0x2c0, value);
    let value = rd(c, config, cb::FLAG_A8);
    wr(c, this, pf::BACKGROUND_FLAG_310, value);
    let value = rd(c, config, cb::TEXT_ENTRY);
    wr(c, this, pf::SELECTED_ENABLED, value);
    let value = rd(c, config, cb::FLAG_B8);
    wr(c, this, 0x2c8, value);
    let flag = rd(c, config, cb::FLAG_BC);
    wr(c, this, 0x2cc, flag);
    let width = rdf(c, config, cb::WIDTH);
    wrf(c, this, 0x318, width);
    // The popup's size vector (`this + 0x260`): the configured width, else a default.
    let size = if !width.eq_s(FpuF32::ZERO) {
        width
    } else if flag != 0 {
        FpuF32(0x4396_0000)
    } else {
        FpuF32(0x43ec_0000)
    };
    wrf(c, this, 0x260, size);
    wrf(c, this, 0x264, FpuF32::ZERO);
    wrf(c, this, 0x268, FpuF32::ZERO);
    for i in 0..5u32 {
        let option = call(c, CFG_GET_OPTION_CONFIRM, &[config, u64::from(i)])?;
        copy_words(c, at(option, 0), at(this, 0x2d0 + 12 * i), 3);
    }
    copy_words(c, at(config, cb::VEC_9C), at(this, 0x26c), 3);
    call(c, LAYOUT_TITLE, &[this, config])?;
    call(c, LAYOUT_BODY_TEXT, &[this, config])?;
    call(c, LAYOUT_OPTIONS, &[this, config])?;
    call(c, LAYOUT_MENU, &[this])?;
    call(c, POSITION_BUTTONS, &[this])?;
    call(c, LAYOUT_POST_TEXT, &[this, config])?;
    let layer = rd(c, config, cb::FLAG_90);
    wr(c, this, 0x314, layer);
    if layer != 0 {
        call(c, ADJUST_DRAW_LAYER, &[this, layer])?;
    }
    let kind = rd(c, config, cb::BACKGROUND_KIND);
    wr(c, this, pf::BACKGROUND_KIND, kind);
    call(c, APPLY_BACKGROUND_STYLE, &[this, kind])?;
    let selected = rd(c, config, cb::SELECTED);
    wr(c, this, pf::SELECTED, selected);
    let value = rd(c, config, cb::FLAG_C4);
    wr(c, this, 0x328, value);
    call(c, LAYOUT_FRAME, &[this])?;
    if rd(c, config, cb::TEXT_ENTRY) == u64::MAX {
        call(c, LAYOUT_TEXT_ENTRY_BOX, &[this])?;
        let widget = rd(c, this, 0x80);
        let string = rd(c, this, pf::STRING_2B0);
        call(c, CHECK_AND_FIX_TEXT_ENTRY, &[this, widget, string])?;
    }
    Ok(())
}
pub fn popup_confirm_apply_config_a(c: &mut Cpu) {
    adapt(c, popup_confirm_apply_config_a_entry)
}

fn popup_confirm_apply_config_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let config = a.d(1);
    popup_confirm_apply_config(c, this, config)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// Text layout.

const SET_WRAPPED_TEXT: u32 = 0x001c_97e0;
const SET_WIDGET_ALIGN: u32 = 0x001c_8930;
#[cfg(test)]
const GET_DESC_LINE_WRAP_SIZE: u32 = 0x001c_93b0;
const RESIZE_TEXT_WIDGETS: u32 = 0x001c_70f0;
const SET_OPTION_INDEX: u32 = 0x0039_b960;
const VEC_4FF0D8: u32 = 0x004f_f0d8;
const SLOT_GET_SIZE: u32 = 0xa0;
const SLOT_SET_SIZE: u32 = 0xa8;
const TEN: FpuF32 = FpuF32(0x4120_0000);

/// Move `widget` to the popup's text origin (`this + 0x1b8`, three floats) pushed down by the
/// height the popup has used so far (`this + 0x264`): `widget + 0x44 = origin + (0, used, 0)`.
fn place_below_used(c: &mut Cpu, this: u64, widget: u64) {
    let x = c.lwu(at(this, 0x1b8));
    let y = rdf(c, this, 0x1bc);
    let z = c.lwu(at(this, 0x1c0));
    let used = rdf(c, this, 0x264);
    c.sw(at(widget, 0x44), x);
    wrf(c, widget, 0x48, y + used);
    c.sw(at(widget, 0x4c), z);
}

/// `cFEPopupConfirm_LayoutPostText(this, cfg)` (0x1c7040): the text widget at `0x78` goes below
/// the body text and gets the post text (`cfg + 0x4c`) wrapped into it.
pub fn popup_confirm_layout_post_text(c: &mut Cpu, this: u64, config: u64) -> Flow {
    let widget = rd(c, this, pf::TEXT_78);
    if widget == 0 {
        return Ok(());
    }
    if rd(c, config, 0x4c) == 0 {
        return Ok(());
    }
    place_below_used(c, this, widget);
    c.f[12] = TEN.0;
    call(
        c,
        SET_WRAPPED_TEXT,
        &[this, sub(config, 0x4c), sub(this, 0x260), 0],
    )?;
    if rd(c, this, 0x2cc) != 0 {
        c.f[12] = FpuF32::ZERO.0;
        let widget = rd(c, this, pf::TEXT_78);
        call(c, SET_WIDGET_ALIGN, &[this, widget, 0x11])?;
    }
    Ok(())
}
pub fn popup_confirm_layout_post_text_a(c: &mut Cpu) {
    adapt(c, popup_confirm_layout_post_text_a_entry)
}

fn popup_confirm_layout_post_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let config = a.d(1);
    popup_confirm_layout_post_text(c, this, config)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_ResizeTextWidgets(this, size)` (0x1c70f0): hand the size `size` (two
/// floats, zero meaning "keep") to the three text widgets (`0x74`, `0x78`, `0x7c`): the first
/// and last take `size` as it is, the middle one its own size with the nonzero parts replaced.
pub fn popup_confirm_resize_text_widgets(c: &mut Cpu, this: u64, size: u64) -> Flow {
    for (field, forward) in [
        (pf::TEXT_74, true),
        (pf::TEXT_78, false),
        (pf::TEXT_7C, true),
    ] {
        let widget = rd(c, this, field);
        if widget == 0 {
            continue;
        }
        lend(c, 0x10, |c, current| -> R<u64> {
            let current = sx(current);
            wcall(c, widget, SLOT_GET_SIZE, &[current])?;
            for axis in [0, 4] {
                let wanted = rdf(c, size, axis);
                if !wanted.eq_s(FpuF32::ZERO) {
                    wrf(c, current, axis, wanted);
                }
            }
            let widget = rd(c, this, field);
            wcall(
                c,
                widget,
                SLOT_SET_SIZE,
                &[if forward { size } else { current }],
            )
        })?;
    }
    Ok(())
}
pub fn popup_confirm_resize_text_widgets_a(c: &mut Cpu) {
    adapt(c, popup_confirm_resize_text_widgets_a_entry)
}

fn popup_confirm_resize_text_widgets_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let size = a.d(1);
    popup_confirm_resize_text_widgets(c, this, size)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_LayoutBodyText(this, cfg)` (0x1c7258): place and wrap the body text
/// (`cfg + 4`) into the widget at `0x74`; with the "wide" flag first widen the text widgets to
/// the measured line size. Always copies the popup size (`0x260`) to `0x284`.
pub fn popup_confirm_layout_body_text(c: &mut Cpu, this: u64, config: u64) -> Flow {
    let widget = rd(c, this, pf::TEXT_74);
    if widget != 0 {
        place_below_used(c, this, widget);
        let desc = sub(config, 4);
        if rd(c, this, 0x2cc) != 0 {
            // The size record starts as the constant vector; the wrapped width (an owned
            // result) replaces its first float.
            let mut line = [
                c.lwu(VEC_4FF0D8) as u32,
                c.lwu(VEC_4FF0D8 + 4) as u32,
                c.lwu(VEC_4FF0D8 + 8) as u32,
            ];
            if let Some(width) = desc_line_wrap_width_value(c, this, desc)? {
                line[0] = width.0;
            }
            let measured = FpuF32(line[0]);
            let current = rdf(c, this, 0x260);
            if current.lt(measured) {
                // The record is filled by this code and lent to the one callee (a bridge).
                lend(c, 0x10, |c, buffer| {
                    for (i, word) in line.iter().enumerate() {
                        c.sw(buffer + 4 * i as u32, u64::from(*word));
                    }
                    call(c, RESIZE_TEXT_WIDGETS, &[this, sx(buffer)])
                })?;
            }
        }
        c.f[12] = TEN.0;
        call(c, SET_WRAPPED_TEXT, &[this, desc, sub(this, 0x260), 1])?;
        if rd(c, this, 0x2cc) != 0 {
            let widget = rd(c, this, pf::TEXT_74);
            c.f[12] = FpuF32::ZERO.0;
            call(c, SET_WIDGET_ALIGN, &[this, widget, 0x11])?;
        }
    }
    copy_words(c, at(this, 0x260), at(this, 0x284), 3);
    Ok(())
}
pub fn popup_confirm_layout_body_text_a(c: &mut Cpu) {
    adapt(c, popup_confirm_layout_body_text_a_entry)
}

fn popup_confirm_layout_body_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let config = a.d(1);
    popup_confirm_layout_body_text(c, this, config)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_SelectOption(this, menu, index, max)` (0x1c75c8): select `index + 1` in the
/// menu, clamped to `1..=max` (`max == -1` means exactly the first entry, `0..=1`). Returns the
/// menu call's answer.
pub fn popup_confirm_select_option(c: &mut Cpu, menu: u64, index: u64, max: u64) -> R<u64> {
    let mut selected = sx((index as u32).wrapping_add(1));
    let (low, max) = if max == u64::MAX { (0, 1) } else { (1, max) };
    if (selected as i64) < (low as i64) {
        selected = low;
    } else if (max as i64) < (selected as i64) {
        selected = max;
    }
    // `a2` still holds the incoming index, `a3` the (possibly replaced) maximum.
    call(c, SET_OPTION_INDEX, &[menu, selected & 0xff, index, max])
}
pub fn popup_confirm_select_option_a(c: &mut Cpu) {
    adapt(c, popup_confirm_select_option_a_entry)
}

fn popup_confirm_select_option_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let menu = a.d(1);
    let index = a.d(2);
    let max = a.d(3);
    Ok(Out::raw(popup_confirm_select_option(c, menu, index, max)?))
}

// ---------------------------------------------------------------------------------------------
// Option layout.

const LAYOUT_TEXT_ENTRY: u32 = 0x001c_6d30;
const CFG_GET_OPTION: u32 = 0x001c_5800;
const SET_TEXT_FROM_DESC: u32 = 0x001c_8050;
#[cfg(test)]
const GET_WIDGET_SIZE: u32 = 0x001c_8628;
#[cfg(test)]
const MEASURE_DESC: u32 = 0x001c_8320;
#[cfg(test)]
const ACCUMULATE_SIZE: u32 = 0x001c_9b68;

/// `cFEPopupConfirm_LayoutOptions(this, info)` (0x1c7388): lay out the option widgets for the
/// configuration's `info[0]` options: the box flag, the text entry, then hide the unused
/// widgets (`info[0]..5`) and size and show the used ones.
pub fn popup_confirm_layout_options(c: &mut Cpu, this: u64, info: u64) -> Flow {
    let count = rd(c, info, 0);
    let box_ = rd(c, this, pf::OPTION_BOX);
    let flags = rd(c, box_, 0x90) as u32;
    let flags = if count == 0 || count == 1 {
        flags | 8
    } else {
        flags & !8
    };
    wr(c, box_, 0x90, u64::from(flags));
    wr(c, this, 0x290, 0);
    wr(c, this, 0x29c, 0);
    let entry = call(c, LAYOUT_TEXT_ENTRY, &[this, info])?;
    let widget = rd(c, this, pf::TEXT_70);
    let visible = u64::from(rd(c, info, 0) != 0);
    wcall(c, widget, SLOT_SET_VISIBLE, &[visible, widget])?;
    // Hide the options past the configured count (a signed walk from `info[0]` to 4).
    let mut index = rd(c, info, 0);
    if (index as i64) < 5 {
        let mut slot = at(this, pf::OPTIONS).wrapping_add((index as u32) << 2);
        loop {
            let widget = c.lw(slot);
            if widget != 0 {
                wcall(c, widget, SLOT_SET_STATIC, &[1, widget])?;
                let widget = c.lw(slot);
                wcall(c, widget, SLOT_SET_VISIBLE, &[0, widget])?;
            }
            index = sx((index as u32).wrapping_add(1));
            slot = slot.wrapping_add(4);
            if (index as i64) >= 5 {
                break;
            }
        }
    }
    // Size and show the used options.
    if (rd(c, info, 0) as i64) > 0 {
        let mut option = 0u64;
        loop {
            let widget = rd(c, this, pf::OPTIONS + 4 * option as u32);
            if widget != 0 {
                let description = call(c, CFG_GET_OPTION, &[info, option])?;
                call(c, SET_TEXT_FROM_DESC, &[this, widget, description])?;
                let (width, height) = widget_size_value(c, widget)?;
                let (measured, _) = measure_desc_value(c, widget, description)?.size();
                let widest = rdf(c, this, 0x29c);
                if widest.lt(measured) {
                    wrf(c, this, 0x29c, measured);
                }
                accumulate_size_value(c, sub(this, 0x260), width, height);
                wcall(c, widget, SLOT_SET_STATIC, &[0])?;
                wcall(c, widget, SLOT_SET_VISIBLE, &[1])?;
            }
            option += 1;
            if (option as i64) >= (rd(c, info, 0) as i64) {
                break;
            }
        }
    }
    let used = rdf(c, this, 0x264);
    wrf(c, this, 0x264, used + TEN);
    if entry != 0 {
        wr(c, info, 0, u64::MAX);
    }
    Ok(())
}
pub fn popup_confirm_layout_options_a(c: &mut Cpu) {
    adapt(c, popup_confirm_layout_options_a_entry)
}

fn popup_confirm_layout_options_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let info = a.d(1);
    popup_confirm_layout_options(c, this, info)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// Background scale and position.

const EXTEND_FLOAT: u32 = 0x0041_3af8;
const DOUBLE_MUL: u32 = 0x0041_1fd8;
const DOUBLE_TO_FLOAT: u32 = 0x0041_27a8;
const DOUBLE_1_05: u32 = 0x0046_6090;

/// `cFEPopupConfirm_ApplyBackgroundScale(this, scale)` (0x1c7738): copy the three-float `scale`
/// into the background widgets of the current kind (`widget + 0x50`), skipping missing ones.
pub fn popup_confirm_apply_background_scale(c: &mut Cpu, this: u64, scale: u64) {
    let kind = rd(c, this, pf::BACKGROUND_KIND);
    let words = [
        c.lwu(at(scale, 0)),
        c.lwu(at(scale, 4)),
        c.lwu(at(scale, 8)),
    ];
    let fields: &[u32] = match kind {
        0 => &[pf::TITLE_BACK, pf::TITLE_BACK2],
        1 => &[
            pf::FRAME_LEFT,
            pf::FRAME_RIGHT,
            pf::BODY_BACK,
            pf::BODY_BACK2,
            pf::FRAME_TOP,
        ],
        2 => &[pf::BACKGROUND],
        _ => return,
    };
    for &field in fields {
        let widget = rd(c, this, field);
        if widget != 0 {
            for (i, &word) in words.iter().enumerate() {
                c.sw(at(widget, 0x50 + 4 * i as u32), word);
            }
        }
    }
}
pub fn popup_confirm_apply_background_scale_a(c: &mut Cpu) {
    adapt(c, popup_confirm_apply_background_scale_a_entry)
}

fn popup_confirm_apply_background_scale_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let scale = a.d(1);
    popup_confirm_apply_background_scale(c, this, scale);
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_ComputeBackgroundScale(this, pos)` (0x1c7620): the background scale
/// (`this + 0x278`) from the position `pos`, per kind: kind 0 divides by the title size, kind 1
/// (the soft-float helpers: extend, times 1.05, truncate) by the frame size, kind 2 is 1.
pub fn popup_confirm_compute_background_scale(c: &mut Cpu, this: u64, pos: u64) -> Flow {
    let kind = rd(c, this, pf::BACKGROUND_KIND);
    let x = rdf(c, pos, 0);
    let y = rdf(c, pos, 4);
    match kind {
        0 => {
            let divisor_x = rdf(c, this, 0x1f4);
            let divisor_y = rdf(c, this, 0x1f8);
            wrf(c, this, pf::SCALE, (x + FpuF32(0x4170_0000)).div(divisor_x));
            wrf(c, this, pf::SCALE + 4, (y + TEN).div(divisor_y));
        }
        1 => {
            let width = rdf(c, this, 0x218);
            c.f[12] = (x + FpuF32(0x41a0_0000)).div(width).0;
            let extended = call(c, EXTEND_FLOAT, &[])?;
            let factor = c.ld(DOUBLE_1_05);
            let product = call(c, DOUBLE_MUL, &[extended, factor])?;
            call(c, DOUBLE_TO_FLOAT, &[product])?;
            let scale_x = FpuF32(c.f[0]);
            let height = rdf(c, this, 0x21c);
            wrf(c, this, pf::SCALE, scale_x);
            wrf(
                c,
                this,
                pf::SCALE + 4,
                (y + FpuF32(0x4170_0000)).div(height),
            );
        }
        2 => {
            wrf(c, this, pf::SCALE + 4, FpuF32::ONE);
            wrf(c, this, pf::SCALE, FpuF32::ONE);
        }
        _ => {}
    }
    Ok(())
}
pub fn popup_confirm_compute_background_scale_a(c: &mut Cpu) {
    adapt(c, popup_confirm_compute_background_scale_a_entry)
}

fn popup_confirm_compute_background_scale_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let pos = a.d(1);
    popup_confirm_compute_background_scale(c, this, pos)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_GetCenteredX(this)` (0x1c7be0): the x that centres the popup on the 640-wide
/// screen (0 in the wide layout).
pub fn popup_confirm_get_centered_x(c: &mut Cpu, this: u64) -> FpuF32 {
    if rd(c, this, 0x2cc) != 0 {
        return FpuF32::ZERO;
    }
    let width = rdf(c, this, 0x260);
    let origin = rdf(c, this, 0x1b8);
    (FpuF32(0x4420_0000) - width) * FpuF32(0x3f00_0000) - origin
}
pub fn popup_confirm_get_centered_x_a(c: &mut Cpu) {
    adapt(c, popup_confirm_get_centered_x_a_entry)
}

fn popup_confirm_get_centered_x_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::fpu(popup_confirm_get_centered_x(c, this)))
}

const DOUBLE_ADD: u32 = 0x0041_1f70;
/// `7.5` as a double (the old body built it with `li 0x803c; dsll 47`).
const DOUBLE_7_5: u64 = 0x803c << 47;

/// Move the widget kept at `this + field` to the stored position `this + source` shifted
/// right by `a`, with its y replaced by `y` (the widget pointer is read when it is needed).
fn move_widget(c: &mut Cpu, this: u64, field: u32, source: u32, a: FpuF32, y: FpuF32) {
    let widget = rd(c, this, field);
    let x = rdf(c, this, source);
    let z = c.lwu(at(this, source + 8));
    wrf(c, widget, 0x44, x + a);
    wrf(c, widget, 0x48, y);
    c.sw(at(widget, 0x4c), z);
}

/// `cFEPopupConfirm_PositionBackground(this, pos, a, b)` (0x1c78c0): place the background
/// widgets of the current kind. `a` shifts them right; the y of the first widget comes from
/// `this + 0x1bc`, `b` and half of `pos.y` (kind 1 rounds it through the soft-float helpers).
pub fn popup_confirm_position_background(
    c: &mut Cpu,
    this: u64,
    pos: u64,
    a: FpuF32,
    b: FpuF32,
) -> Flow {
    let kind = rd(c, this, pf::BACKGROUND_KIND);
    let pos_y = rdf(c, pos, 4);
    let half = FpuF32(0x3f00_0000);
    let mut y = FpuF32::ZERO;
    match kind {
        0 => {
            if rd(c, this, pf::TITLE_BACK) != 0 {
                let top = rdf(c, this, 0x1bc);
                y = (top + b + pos_y * half) - FpuF32(0x40a0_0000);
                move_widget(c, this, pf::TITLE_BACK, 0x188, a, y);
            }
            if rd(c, this, pf::TITLE_BACK2) != 0 {
                move_widget(c, this, pf::TITLE_BACK2, 0x194, a, y);
            }
        }
        1 => {
            if rd(c, this, pf::FRAME_LEFT) != 0 {
                // The stored position is copied before the helper calls, the widget pointer
                // read after them.
                let stored_x = rdf(c, this, 0x23c);
                let stored_z = c.lwu(at(this, 0x244)) as u32;
                let top = rdf(c, this, 0x1bc);
                // `f13` still holds the initial 0.0 at the first helper call.
                c.f[12] = (top + b + pos_y * half).0;
                c.f[13] = FpuF32::ZERO.0;
                let extended = call(c, EXTEND_FLOAT, &[])?;
                let sum = call(c, DOUBLE_ADD, &[extended, DOUBLE_7_5])?;
                call(c, DOUBLE_TO_FLOAT, &[sum])?;
                y = FpuF32(c.f[0]);
                let widget = rd(c, this, pf::FRAME_LEFT);
                wrf(c, widget, 0x44, stored_x + a);
                wrf(c, widget, 0x48, y);
                c.sw(at(widget, 0x4c), u64::from(stored_z));
            }
            for (field, source) in [
                (pf::FRAME_RIGHT, 0x248),
                (pf::BODY_BACK, 0x224),
                (pf::BODY_BACK2, 0x230),
                (pf::FRAME_TOP, 0x254),
            ] {
                if rd(c, this, field) != 0 {
                    move_widget(c, this, field, source, a, y);
                }
            }
        }
        2 => {
            wrf(c, this, pf::SCALE + 4, FpuF32::ONE);
            wrf(c, this, pf::SCALE, FpuF32::ONE);
        }
        _ => {}
    }
    Ok(())
}
pub fn popup_confirm_position_background_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let pos = abi::arg64(c, 1);
    let (a, b) = (abi::farg(c, 0), abi::farg(c, 1));
    if popup_confirm_position_background(c, this, pos, a, b).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

const COMPUTE_BACKGROUND_SCALE: u32 = 0x001c_7620;
const POSITION_BACKGROUND: u32 = 0x001c_78c0;
const GET_CENTERED_X: u32 = 0x001c_7be0;

/// `cFEPopupConfirm_LayoutFrame(this)` (0x1c7c20): centre the popup: scale and position the
/// background, then move the box and the text widgets by the popup's offsets.
pub fn popup_confirm_layout_frame(c: &mut Cpu, this: u64) -> Flow {
    call(c, GET_CENTERED_X, &[this])?;
    let centered = FpuF32(c.f[0]);
    let offset_x = rdf(c, this, 0x26c);
    let y = rdf(c, this, 0x270);
    let x = centered + offset_x;
    lend(c, 0x10, |c, size| {
        copy_words(c, at(this, 0x260), size, 3);
        call(c, COMPUTE_BACKGROUND_SCALE, &[this, sx(size)])
    })?;
    c.f[12] = rdf(c, this, 0x26c).0;
    lend(c, 0x10, |c, size| {
        copy_words(c, at(this, 0x260), size, 3);
        c.f[13] = y.0;
        call(c, POSITION_BACKGROUND, &[this, sx(size)])
    })?;
    // The box and the title text move by the popup offset.
    for field in [pf::OPTION_BOX, pf::TEXT_70] {
        let widget = rd(c, this, field);
        if widget != 0 {
            let offset_x = rdf(c, this, 0x26c);
            let (px, py) = (rdf(c, widget, 0x44), rdf(c, widget, 0x48));
            wrf(c, widget, 0x44, px + offset_x);
            wrf(c, widget, 0x48, py + y);
        }
    }
    // The text widgets: centred on the 640-wide screen in the wide layout.
    for field in [pf::TEXT_74, pf::TEXT_7C, pf::TEXT_78] {
        let widget = rd(c, this, field);
        if widget != 0 {
            let wide = rd(c, this, 0x2cc) != 0;
            let (px, py) = (rdf(c, widget, 0x44), rdf(c, widget, 0x48));
            let new_x = if wide {
                x + FpuF32(0x43a0_0000)
            } else {
                px + x
            };
            wrf(c, widget, 0x44, new_x);
            wrf(c, widget, 0x48, py + y);
        }
    }
    Ok(())
}
pub fn popup_confirm_layout_frame_a(c: &mut Cpu) {
    adapt(c, popup_confirm_layout_frame_a_entry)
}

fn popup_confirm_layout_frame_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    popup_confirm_layout_frame(c, this)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_LayoutTextEntryBox(this)` (0x1c7eb0): size the text-entry widget (`0x80`) to
/// the popup width less its distance from the label (`0x84`), and put the marker (`0x8c`) over
/// it, scaled to the new width.
pub fn popup_confirm_layout_text_entry_box(c: &mut Cpu, this: u64) -> Flow {
    let entry = rd(c, this, 0x80);
    let frame = rd(c, this, pf::OPTION_BOX);
    let label = rd(c, this, 0x84);
    let (entry_x, entry_y) = (rdf(c, entry, 0x44), rdf(c, entry, 0x48));
    let entry_z = c.lwu(at(entry, 0x4c));
    let frame_y = rdf(c, frame, 0x48);
    let label_x = rdf(c, label, 0x44);
    // The entry's own size is read into a lent buffer, its x replaced and set back; the x the
    // setter got is read once after the call.
    let size_x = lend(c, 0x10, |c, size| -> R<FpuF32> {
        let size_ptr = sx(size);
        wcall(c, entry, SLOT_GET_SIZE, &[size_ptr, entry])?;
        let width = rdf(c, this, 0x260);
        wrf(c, size_ptr, 0, width - (entry_x - label_x) - TEN);
        let entry = rd(c, this, 0x80);
        wcall(c, entry, SLOT_SET_SIZE, &[size_ptr, entry])?;
        Ok(rdf(c, size_ptr, 0))
    })?;
    let six = FpuF32(0x40c0_0000);
    let widened = size_x + six;
    let divisor = rdf(c, this, 0x20c);
    let marker = rd(c, this, 0x8c);
    let scale_x = widened.div(divisor);
    if marker != 0 {
        let half = FpuF32(0x3f00_0000);
        let height = rdf(c, this, 0x210) * half;
        let y = entry_y + height + frame_y - FpuF32(0x4040_0000);
        let x = entry_x + (size_x + six) * half;
        wrf(c, marker, 0x44, x);
        wrf(c, marker, 0x48, y);
        c.sw(at(marker, 0x4c), entry_z);
        let marker = rd(c, this, 0x8c);
        wrf(c, marker, 0x50, scale_x);
        wrf(c, marker, 0x54, FpuF32::ONE);
        wrf(c, marker, 0x58, FpuF32::ONE);
    }
    Ok(())
}
pub fn popup_confirm_layout_text_entry_box_a(c: &mut Cpu) {
    adapt(c, popup_confirm_layout_text_entry_box_a_entry)
}

fn popup_confirm_layout_text_entry_box_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    popup_confirm_layout_text_entry_box(c, this)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// Option descriptions: strings and measuring.

const USTR_LENGTH: u32 = 0x003d_bca0;
const NEW_ARRAY: u32 = 0x0031_7e30;
const FREE_BLOCK: u32 = 0x0031_7e98;
const WIDE_TO_ASCII: u32 = 0x002c_2580;
const BX_STRING_CTOR4: u32 = 0x0031_84e8;
#[cfg(test)]
const SPRINTF: u32 = 0x0041_7828;
const GET_FONT: u32 = 0x003a_04f0;
#[cfg(test)]
const MEASURE_ASCII: u32 = 0x0039_1fb0;
#[cfg(test)]
const MEASURE_WIDE: u32 = 0x0039_21f0;
const TEXT_GET_ASCII: u32 = 0x003a_0c00;
const TEXT_GET_WIDE: u32 = 0x003a_0c28;
const TEXT_SET_ASCII: u32 = 0x003a_0c50;
const TEXT_SET_STRING: u32 = 0x003a_0e90;
const TEXT_SET_ID: u32 = 0x003a_1000;
const EMPTY_STRING: u32 = 0x004a_1408;
const ALLOC_NAME_DESC: u32 = 0x0046_6098;
const ALLOC_NAME_WIDGET: u32 = 0x0046_60b8;
const FORMAT_STRING_ID: u32 = 0x0046_60a8;
/// The string table owner (`gp - 0x848`) and its table of locale strings.
const STRINGS_GP: i32 = -0x848;
const STRINGS_MANAGER: u32 = 0x8c;
const STRINGS_VTABLE: u32 = 4;
const STRINGS_SLOT_GET: u32 = 0x20;

/// The text `sprintf(buffer, "String %08x", id)` made for a locale string that is missing
/// (`FORMAT_STRING_ID`), formatted by the owned printf engine into a Rust value and lent,
/// NUL-terminated, on `0x40` bytes of scratch (the old frame's buffer) to the one register-level
/// callee that reads it. The private `sprintf` call is gone; nothing of the scratch is read back.
fn with_missing_string_text<T>(
    c: &mut Cpu,
    id: u64,
    f: impl FnOnce(&mut Cpu, u32) -> R<T>,
) -> R<T> {
    let mut text = sprintf_guest_format(c, FORMAT_STRING_ID, &[Arg::Int(u64::from(id as u32))]);
    text.push(0);
    let size = (text.len() as u32).max(0x40);
    lend(c, size, |c, buffer| {
        for (i, byte) in text.iter().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), u64::from(*byte));
        }
        f(c, buffer)
    })
}

/// A wide string copied to a freshly allocated ASCII buffer, handed to `cBXString(dst, buf)` and
/// freed. `reload` is the info record whose word `+4` the old body read again after the
/// allocation (the description kinds do; the widget text does not).
fn ascii_string_from_wide(
    c: &mut Cpu,
    dst: u64,
    wide: u64,
    name: u32,
    reload: Option<u64>,
) -> Flow {
    let length = call(c, USTR_LENGTH, &[wide])?;
    let buffer = call(
        c,
        NEW_ARRAY,
        &[sx((length as u32).wrapping_add(1)), sx(name), 0x100, 0],
    )?;
    let source = match reload {
        Some(info) => rd(c, info, 4),
        None => wide,
    };
    call(c, WIDE_TO_ASCII, &[buffer, source])?;
    call(c, BX_STRING_CTOR4, &[dst, buffer])?;
    if buffer != 0 {
        call(c, FREE_BLOCK, &[buffer])?;
    }
    Ok(())
}

/// `cFEPopupConfirm_DescToString(this, dst, info)` (0x1c80e8): the description `info` (kind in
/// `info[0]`, payload in `info[1]`) as a `cBXString` in `dst`: kind 0 empty, 1 wide string,
/// 2 ASCII string, 3 a locale string by id (`String %08x` when it is missing).
pub fn popup_confirm_desc_to_string(c: &mut Cpu, dst: u64, info: u64) -> Flow {
    match rd(c, info, 0) {
        0 => {
            call(c, BX_STRING_CTOR4, &[dst, sx(EMPTY_STRING)])?;
        }
        1 => {
            let wide = rd(c, info, 4);
            ascii_string_from_wide(c, dst, wide, ALLOC_NAME_DESC, Some(info))?;
        }
        2 => {
            let text = rd(c, info, 4);
            call(c, BX_STRING_CTOR4, &[dst, text])?;
        }
        3 => {
            let id = rd(c, info, 4);
            let strings = gpw(c, STRINGS_GP);
            let manager = rd(c, strings, STRINGS_MANAGER);
            let found = vcall(c, manager, STRINGS_VTABLE, STRINGS_SLOT_GET, &[id, manager])?;
            if found != 0 {
                ascii_string_from_wide(c, dst, found, ALLOC_NAME_DESC, None)?;
            } else {
                let id = rd(c, info, 4);
                with_missing_string_text(c, id, |c, text| {
                    call(c, BX_STRING_CTOR4, &[dst, sx(text)])
                })?;
            }
        }
        _ => {}
    }
    Ok(())
}
pub fn popup_confirm_desc_to_string_a(c: &mut Cpu) {
    adapt(c, popup_confirm_desc_to_string_a_entry)
}

fn popup_confirm_desc_to_string_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let dst = a.d(1);
    let info = a.d(2);
    popup_confirm_desc_to_string(c, dst, info)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_GetWidgetText(this, dst, text)` (0x1c8258): the text widget's string as a
/// `cBXString` in `dst` (ASCII if it has one, else the wide string, else empty).
pub fn popup_confirm_get_widget_text(c: &mut Cpu, dst: u64, text: u64) -> Flow {
    let ascii = call(c, TEXT_GET_ASCII, &[text])?;
    if ascii != 0 {
        call(c, BX_STRING_CTOR4, &[dst, ascii])?;
        return Ok(());
    }
    let wide = call(c, TEXT_GET_WIDE, &[text])?;
    if wide != 0 {
        ascii_string_from_wide(c, dst, wide, ALLOC_NAME_WIDGET, None)?;
    } else {
        call(c, BX_STRING_CTOR4, &[dst, sx(EMPTY_STRING)])?;
    }
    Ok(())
}
pub fn popup_confirm_get_widget_text_a(c: &mut Cpu) {
    adapt(c, popup_confirm_get_widget_text_a_entry)
}

fn popup_confirm_get_widget_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let dst = a.d(1);
    let text = a.d(2);
    popup_confirm_get_widget_text(c, dst, text)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_SetTextFromDesc(this, text, info)` (0x1c8050): put the description into the
/// text widget: kind 1 a string object, 2 an ASCII string, 3 a locale string id, 0 empty.
pub fn popup_confirm_set_text_from_desc(c: &mut Cpu, text: u64, info: u64) -> Flow {
    match rd(c, info, 0) {
        1 => {
            let value = rd(c, info, 4);
            call(c, TEXT_SET_STRING, &[text, value, info])?;
        }
        2 => {
            let value = rd(c, info, 4);
            call(c, TEXT_SET_ASCII, &[text, value, info])?;
        }
        3 => {
            let value = rd(c, info, 4);
            call(c, TEXT_SET_ID, &[text, value, info])?;
        }
        0 => {
            call(c, TEXT_SET_ASCII, &[text, sx(EMPTY_STRING)])?;
        }
        _ => {}
    }
    Ok(())
}
pub fn popup_confirm_set_text_from_desc_a(c: &mut Cpu) {
    adapt(c, popup_confirm_set_text_from_desc_a_entry)
}

fn popup_confirm_set_text_from_desc_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let text = a.d(1);
    let info = a.d(2);
    popup_confirm_set_text_from_desc(c, text, info)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_GetWidgetSize(this, widget, out)` (0x1c8628): the widget's size (slot
/// `0xa0`, two floats) into `out + 8` and `out + 0xc`.
pub fn popup_confirm_get_widget_size(c: &mut Cpu, widget: u64, out: u64) -> Flow {
    let (x, y) = widget_size_value(c, widget)?;
    wrf(c, out, 8, x);
    wrf(c, out, 0xc, y);
    Ok(())
}

/// The owned core of `GetWidgetSize`: the widget's size `(x, y)` from its virtual slot `0xa0`.
/// The slot is a real boundary (a virtual method of whatever widget class sits there): the
/// two floats come back through a 0x10-byte buffer lent to it, read back as an ABI view.
fn widget_size_value(c: &mut Cpu, widget: u64) -> R<(FpuF32, FpuF32)> {
    lend(c, 0x10, |c, size| -> R<(FpuF32, FpuF32)> {
        wcall(c, widget, SLOT_GET_SIZE, &[sx(size)])?;
        Ok((rdf(c, sx(size), 0), rdf(c, sx(size), 4)))
    })
}
pub fn popup_confirm_get_widget_size_a(c: &mut Cpu) {
    adapt(c, popup_confirm_get_widget_size_a_entry)
}

fn popup_confirm_get_widget_size_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    let out = a.d(2);
    popup_confirm_get_widget_size(c, widget, out)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_AccumulateSize(this, total, item)` (0x1c9b68): `total` is `(width, height)`:
/// widen it to the item's width (`item[2]`) and add the item's height (`item[3]`).
pub fn popup_confirm_accumulate_size(c: &mut Cpu, total: u64, item: u64) {
    let width = rdf(c, item, 8);
    let height = rdf(c, item, 0xc);
    accumulate_size_value(c, total, width, height);
}

/// The owned core of `AccumulateSize`: widen `total` (`(width, height)` in guest memory) to
/// `width` and add `height`.
fn accumulate_size_value(c: &mut Cpu, total: u64, width: FpuF32, height: FpuF32) {
    if rdf(c, total, 0).lt(width) {
        wrf(c, total, 0, width);
    }
    let used = rdf(c, total, 4);
    wrf(c, total, 4, used + height);
}
pub fn popup_confirm_accumulate_size_a(c: &mut Cpu) {
    adapt(c, popup_confirm_accumulate_size_a_entry)
}

fn popup_confirm_accumulate_size_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let total = a.d(1);
    let item = a.d(2);
    popup_confirm_accumulate_size(c, total, item);
    Ok(Out::VOID)
}

/// How `measure_font_value` finds its string.
enum Measured<'a> {
    /// `info[1]`, read after the font lookup.
    InfoWord(u64),
    /// A guest string.
    Value(u64),
    /// Text the caller owns (the `String %08x` of a missing locale string): narrow only.
    Text(&'a [u8]),
}

/// `Font_MeasureText` / `Font_MeasureTextW` as owned cores: the bounds `[x0, y0, x1, y1]` of the
/// string with the font's scale. Nothing is lent to a callee and no rectangle is read back.
fn font_rect(
    c: &mut Cpu,
    font: u64,
    string: &Measured,
    wide: bool,
    scale: (FpuF32, FpuF32),
) -> [FpuF32; 4] {
    let font = font as u32;
    match *string {
        Measured::Text(bytes) => {
            ssx3_game_render::text_draw::measure_bytes_value(
                c,
                font,
                bytes,
                false,
                [scale.0, scale.1],
            )
            .0
        }
        Measured::InfoWord(_) => unreachable!("resolved before measuring"),
        Measured::Value(string) if wide => {
            let r = crate::text_layout::font_measure_text_w(
                c,
                font,
                string as u32,
                false,
                scale.0,
                scale.1,
            );
            [r.x0, r.y0, r.x1, r.y1]
        }
        Measured::Value(string) => {
            ssx3_game_render::text_draw::measure_text_value(
                c,
                font,
                string as u32,
                false,
                [scale.0, scale.1],
            )
            .0
        }
    }
}

/// The measuring step on the text's font, owned: look the font up, take its scaled size
/// (`+0x38`/`+0x3c`, which is also left in `f12`/`f13` as the old call left it) and measure.
/// The result is the rectangle `[x0, y0, x1, y1]`; the old body had a register-level callee
/// write it to a lent record.
fn measure_font_value(c: &mut Cpu, text: u64, string: Measured, wide: bool) -> R<[FpuF32; 4]> {
    let font = call(c, GET_FONT, &[text])?;
    let string = match string {
        Measured::InfoWord(info) => Measured::Value(rd(c, info, 4)),
        other => other,
    };
    let scale = font_size(c, font);
    c.f[12] = scale.0.0;
    c.f[13] = scale.1.0;
    Ok(font_rect(c, font, &string, wide, scale))
}

/// The font's scaled size (`Scale`, `+0x38/+0x3c`).
fn font_size(c: &mut Cpu, font: u64) -> (FpuF32, FpuF32) {
    read_font(c, font as u32, |f| {
        (FpuF32::from_f32(f.scale[0]), FpuF32::from_f32(f.scale[1]))
    })
}

/// `font.Scale = font.BaseScale * scale` (`+0x38/+0x3c` from `+0x30/+0x34`).
fn set_font_size(c: &mut Cpu, font: u64, scale: (FpuF32, FpuF32)) {
    with_font(c, font as u32, |f| {
        f.scale = [
            (FpuF32::from_f32(f.base_scale[0]) * scale.0).to_f32(),
            (FpuF32::from_f32(f.base_scale[1]) * scale.1).to_f32(),
        ];
    });
}

/// `MaxCharHeight * BaseScale.y` (the font's line height before the text's y scale).
fn font_line(c: &mut Cpu, font: u64) -> FpuF32 {
    read_font(c, font as u32, |f| {
        int_to_float(f.max_char_height as u32 as u64) * FpuF32::from_f32(f.base_scale[1])
    })
}

fn store_rect(c: &mut Cpu, out: u64, rect: [FpuF32; 4]) {
    for (i, edge) in rect.into_iter().enumerate() {
        wrf(c, out, 4 * i as u32, edge);
    }
}

/// The text widget's scale (`text + 0x50`, x and y) applied to its font: `font + 0x38/0x3c` =
/// the font's base size (`+0x30/0x34`) times the scale. Returns the scale.
fn scale_font(c: &mut Cpu, text: u64) -> R<(FpuF32, FpuF32)> {
    let scale = (rdf(c, text, 0x50), rdf(c, text, 0x54));
    let font = call(c, GET_FONT, &[text])?;
    set_font_size(c, font, scale);
    Ok(scale)
}

/// What `MeasureDesc` measured.
enum Extent {
    /// Kinds 1-3: the rectangle `[x0, y0, x1, y1]`.
    Rect([FpuF32; 4]),
    /// Kind 0: the empty description (`0 x 0`).
    Empty,
    /// A kind the old body does not know leaves its record untouched; the native code takes
    /// that as no extent (the old reads of that record are stale stack words).
    Unmeasured,
}

impl Extent {
    /// `(width, height)`: the words `out[2]` and `out[3]` the callers read.
    fn size(&self) -> (FpuF32, FpuF32) {
        match self {
            Extent::Rect(r) => (r[2], r[3]),
            _ => (FpuF32::ZERO, FpuF32::ZERO),
        }
    }
}

/// The owned core of `MeasureDesc(this, text, info)` (0x1c8320): measure the description in the
/// text's font (kinds 1-3, as `SetTextFromDesc`; kind 0 is `0 x 0`).
fn measure_desc_value(c: &mut Cpu, text: u64, info: u64) -> R<Extent> {
    scale_font(c, text)?;
    Ok(match rd(c, info, 0) {
        1 => Extent::Rect(measure_font_value(c, text, Measured::InfoWord(info), true)?),
        2 => Extent::Rect(measure_font_value(
            c,
            text,
            Measured::InfoWord(info),
            false,
        )?),
        3 => {
            let id = rd(c, info, 4);
            let strings = gpw(c, STRINGS_GP);
            let manager = rd(c, strings, STRINGS_MANAGER);
            let found = vcall(c, manager, STRINGS_VTABLE, STRINGS_SLOT_GET, &[id, manager])?;
            if found != 0 {
                Extent::Rect(measure_font_value(c, text, Measured::Value(found), true)?)
            } else {
                let id = rd(c, info, 4);
                let missing =
                    sprintf_guest_format(c, FORMAT_STRING_ID, &[Arg::Int(u64::from(id as u32))]);
                Extent::Rect(measure_font_value(
                    c,
                    text,
                    Measured::Text(&missing),
                    false,
                )?)
            }
        }
        0 => Extent::Empty,
        _ => Extent::Unmeasured,
    })
}

/// `cFEPopupConfirm_MeasureDesc(this, text, info, out)` (0x1c8320): [`measure_desc_value`]
/// stored to `out`.
pub fn popup_confirm_measure_desc(c: &mut Cpu, text: u64, info: u64, out: u64) -> Flow {
    match measure_desc_value(c, text, info)? {
        Extent::Rect(rect) => store_rect(c, out, rect),
        Extent::Empty => {
            wr(c, out, 0xc, 0);
            wr(c, out, 8, 0);
        }
        Extent::Unmeasured => {}
    }
    Ok(())
}
pub fn popup_confirm_measure_desc_a(c: &mut Cpu) {
    adapt(c, popup_confirm_measure_desc_a_entry)
}

fn popup_confirm_measure_desc_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let text = a.d(1);
    let info = a.d(2);
    let out = a.d(3);
    popup_confirm_measure_desc(c, text, info, out)?;
    Ok(Out::VOID)
}

/// `MeasureLine`/`MeasureLineW(this, text, string, out)`: measure `string` in the text's font
/// and set `out[3]` to the font's line height times the text's y scale.
fn measure_line(c: &mut Cpu, text: u64, string: u64, out: u64, wide: bool) -> Flow {
    let (_, scale_y) = scale_font(c, text)?;
    // The old body's measurer wrote the whole rectangle to `out` before the font was asked for
    // the line height: the store comes first, then `out[3]` is replaced.
    let rect = measure_font_value(c, text, Measured::Value(string), wide)?;
    store_rect(c, out, rect);
    let font = call(c, GET_FONT, &[text])?;
    let line = font_line(c, font);
    wrf(c, out, 0xc, scale_y * line);
    Ok(())
}

/// The owned core of `MeasureLine`/`MeasureLineW`: the bounds of `string` in the text's font
/// with the fourth edge replaced by the line height (the font's line height times the text's y
/// scale); callers read the width (`[2]`) and that height (`[3]`).
fn measure_line_value(c: &mut Cpu, text: u64, string: u64, wide: bool) -> R<[FpuF32; 4]> {
    let (_, scale_y) = scale_font(c, text)?;
    let mut rect = measure_font_value(c, text, Measured::Value(string), wide)?;
    let font = call(c, GET_FONT, &[text])?;
    let line = font_line(c, font);
    rect[3] = scale_y * line;
    Ok(rect)
}

/// `cFEPopupConfirm_MeasureLine(this, text, string, out)` (0x1c84a8): an ASCII line.
pub fn popup_confirm_measure_line(c: &mut Cpu, text: u64, string: u64, out: u64) -> Flow {
    measure_line(c, text, string, out, false)
}
pub fn popup_confirm_measure_line_a(c: &mut Cpu) {
    adapt(c, popup_confirm_measure_line_a_entry)
}

fn popup_confirm_measure_line_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let text = a.d(1);
    let string = a.d(2);
    let out = a.d(3);
    popup_confirm_measure_line(c, text, string, out)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_MeasureLineW(this, text, string, out)` (0x1c8568): a wide line.
pub fn popup_confirm_measure_line_w(c: &mut Cpu, text: u64, string: u64, out: u64) -> Flow {
    measure_line(c, text, string, out, true)
}
pub fn popup_confirm_measure_line_w_a(c: &mut Cpu) {
    adapt(c, popup_confirm_measure_line_w_a_entry)
}

fn popup_confirm_measure_line_w_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let text = a.d(1);
    let string = a.d(2);
    let out = a.d(3);
    popup_confirm_measure_line_w(c, text, string, out)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// Title, menu and button layout, widget alignment.

/// `cFEPopupConfirm_LayoutTitle(this, cfg)` (0x1c8678): show the title text from the
/// configuration description (`cfg + 0xc`) and add its size, or hide the title widget.
pub fn popup_confirm_layout_title(c: &mut Cpu, this: u64, config: u64) -> Flow {
    let title = rd(c, this, pf::TEXT_7C);
    if title == 0 {
        return Ok(());
    }
    if rd(c, config, 0xc) != 0 {
        let info = sub(config, 0xc);
        call(c, SET_TEXT_FROM_DESC, &[this, title, info])?;
        let title = rd(c, this, pf::TEXT_7C);
        wcall(c, title, SLOT_SET_VISIBLE, &[1, title])?;
        let title = rd(c, this, pf::TEXT_7C);
        let (width, height) = measure_desc_value(c, title, info)?.size();
        accumulate_size_value(c, sub(this, 0x260), width, height);
        let used = rdf(c, this, 0x264);
        wrf(c, this, 0x264, used + FpuF32(0x40a0_0000));
        if rd(c, this, 0x2cc) != 0 {
            c.f[12] = FpuF32::ZERO.0;
            let title = rd(c, this, pf::TEXT_7C);
            call(c, SET_WIDGET_ALIGN, &[this, title, 0x11])?;
        }
    } else {
        // The old body keeps the widget in `a3`, the object register of this sequence.
        wcall(c, title, SLOT_SET_VISIBLE, &[0])?;
    }
    Ok(())
}
pub fn popup_confirm_layout_title_a(c: &mut Cpu) {
    adapt(c, popup_confirm_layout_title_a_entry)
}

fn popup_confirm_layout_title_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let config = a.d(1);
    popup_confirm_layout_title(c, this, config)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_LayoutMenu(this)` (0x1c8758): centre the option box and the widget at
/// `0x88` on the widest option and align the option widgets (wide layout only) to the middle.
pub fn popup_confirm_layout_menu(c: &mut Cpu, this: u64) -> Flow {
    let frame = rd(c, this, pf::OPTION_BOX);
    if frame == 0 {
        return Ok(());
    }
    let widest = rdf(c, this, 0x29c);
    let first = rd(c, this, pf::OPTIONS);
    let half = FpuF32(0x3f00_0000);
    let five = FpuF32(0x40a0_0000);
    let first_x = rdf(c, first, 0x44);
    let shift = (FpuF32(0x4420_0000) - widest) * half - first_x;
    // The frame: the stored position moved down by `0x288` and right by the shift.
    let (bx, by) = (rdf(c, this, 0x1a0), rdf(c, this, 0x1a4));
    let bz = c.lwu(at(this, 0x1a8));
    let drop = rdf(c, this, 0x288);
    wrf(c, frame, 0x44, bx + shift);
    wrf(c, frame, 0x48, by + drop);
    c.sw(at(frame, 0x4c), bz);
    let other = rd(c, this, 0x88);
    let (ox, oy) = (rdf(c, other, 0x44), rdf(c, other, 0x48));
    let oz = c.lwu(at(other, 0x4c));
    wrf(c, other, 0x44, ox - shift + five);
    c.sw(at(other, 0x48), u64::from(oy.0));
    c.sw(at(other, 0x4c), oz);
    if rd(c, this, 0x2c8) != 0 {
        for i in 0..pf::OPTION_COUNT {
            let widget = rd(c, this, pf::OPTIONS + 4 * i);
            if widget != 0 {
                c.f[12] = (rdf(c, this, 0x29c) * half).0;
                call(c, SET_WIDGET_ALIGN, &[this, widget, 0x12])?;
            }
        }
    }
    let drop = rdf(c, this, 0x288);
    wrf(c, this, 0x290, shift);
    wrf(c, this, 0x294, drop);
    Ok(())
}
pub fn popup_confirm_layout_menu_a(c: &mut Cpu) {
    adapt(c, popup_confirm_layout_menu_a_entry)
}

fn popup_confirm_layout_menu_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    popup_confirm_layout_menu(c, this)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_PositionButtons(this)` (0x1c88c8): the button widget (`0x70`) goes to its
/// stored position moved by the menu shift (`0x290`, `0x294`).
pub fn popup_confirm_position_buttons(c: &mut Cpu, this: u64) {
    let widget = rd(c, this, pf::TEXT_70);
    if widget == 0 {
        return;
    }
    let (px, py) = (rdf(c, this, 0x1ac), rdf(c, this, 0x1b0));
    let pz = c.lwu(at(this, 0x1b4));
    let (dx, dy) = (rdf(c, this, 0x290), rdf(c, this, 0x294));
    wrf(c, widget, 0x44, px + dx);
    wrf(c, widget, 0x48, py + dy);
    c.sw(at(widget, 0x4c), pz);
}
pub fn popup_confirm_position_buttons_a(c: &mut Cpu) {
    adapt(c, popup_confirm_position_buttons_a_entry)
}

fn popup_confirm_position_buttons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    popup_confirm_position_buttons(c, this);
    Ok(Out::VOID)
}

const ALIGN_SHIFT: u32 = 13;
const ALIGN_MASK: u32 = 0x3f << ALIGN_SHIFT;

/// `cFEPopupConfirm_SetWidgetAlign(this, widget, state, t)` (0x1c8930): store the 6-bit
/// alignment `state` in the widget's flags (bits 13..18) and, when it changes, move the widget
/// by `t` (half its width when `t` is 0): left for states 9 and 10, right for 17 and 18.
pub fn popup_confirm_set_widget_align(
    c: &mut Cpu,
    widget: u64,
    state: u64,
    amount: FpuF32,
) -> Flow {
    let state = state & 0xff;
    let flags = rd(c, widget, 0x14) as u32;
    if u64::from((flags >> ALIGN_SHIFT) & 0x3f) == state {
        return Ok(());
    }
    let width_half = widget_size_value(c, widget)?.0 * FpuF32(0x3f00_0000);
    let flags = rd(c, widget, 0x14) as u32;
    let flags = (flags & !ALIGN_MASK) | (((state as u32) & 0x3f) << ALIGN_SHIFT);
    let (x, y) = (rdf(c, widget, 0x44), rdf(c, widget, 0x48));
    let z = c.lwu(at(widget, 0x4c));
    wr(c, widget, 0x14, u64::from(flags));
    let amount = if amount.eq_s(FpuF32::ZERO) {
        width_half
    } else {
        amount
    };
    let x = match state as i64 {
        9 | 10 => x - amount,
        17 | 18 => x + amount,
        _ => x,
    };
    wrf(c, widget, 0x44, x);
    wrf(c, widget, 0x48, y);
    c.sw(at(widget, 0x4c), z);
    Ok(())
}
pub fn popup_confirm_set_widget_align_a(c: &mut Cpu) {
    adapt(c, popup_confirm_set_widget_align_a_entry)
}

fn popup_confirm_set_widget_align_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    let state = a.d(2);
    let amount = a.f(0);
    popup_confirm_set_widget_align(c, widget, state, amount)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// Text boxes and line wrapping.

const GET_TEXT_BOX_SIZE: u32 = 0x001c_9210;
const GET_TEXT_BOX_SIZE_W: u32 = 0x001c_9038;
#[cfg(test)]
const GET_MESSAGE_LINE_WRAP_SIZE: u32 = 0x001c_9648;
#[cfg(test)]
const GET_MESSAGE_LINE_WRAP_SIZE_W: u32 = 0x001c_94b0;
#[cfg(test)]
const MEASURE_LINE: u32 = 0x001c_84a8;
#[cfg(test)]
const MEASURE_LINE_W: u32 = 0x001c_8568;
const STR_LENGTH: u32 = 0x0041_6810;
const STR_COPY: u32 = 0x0041_66f4;
const WIDE_COPY: u32 = 0x003d_be20;
const GLYPH_WIDTH: u32 = 0x0039_2ba8;
const GLYPH_WIDTH_W: u32 = 0x0039_2c60;
const ALLOC_NAME_BOX: u32 = 0x0046_60d8;
const ALLOC_NAME_WRAP_W: u32 = 0x0046_60e8;
const ALLOC_NAME_WRAP: u32 = 0x0046_60f8;
/// The line-break character the text uses (`gp - 0x14b8`, a signed byte).
const BREAK_GP: i32 = -0x14b8;

/// The locale string of `id` from the string table (the table's slot `0x20`), 0 if missing.
fn locale_string(c: &mut Cpu, id: u64) -> R<u64> {
    let strings = gpw(c, STRINGS_GP);
    let manager = rd(c, strings, STRINGS_MANAGER);
    vcall(c, manager, STRINGS_VTABLE, STRINGS_SLOT_GET, &[id, manager])
}

/// `cFEPopupConfirm_MeasureDescBox(this, info, size, wide)` (0x1c8ef0, `f12` = the extra
/// height): measure the description into `size` in the title text (`0x74` when `wide`, else
/// `0x78`) and add the extra height (every kind but 0, and not after a missing locale string).
pub fn popup_confirm_measure_desc_box(
    c: &mut Cpu,
    this: u64,
    info: u64,
    size: u64,
    wide: u64,
    extra: FpuF32,
) -> Flow {
    let text = if wide != 0 {
        rd(c, this, pf::TEXT_74)
    } else {
        rd(c, this, pf::TEXT_78)
    };
    if text == 0 {
        return Ok(());
    }
    let add = match rd(c, info, 0) {
        0 => false,
        2 => {
            let string = rd(c, info, 4);
            call(c, GET_TEXT_BOX_SIZE, &[this, text, string, size])?;
            true
        }
        1 => {
            let string = rd(c, info, 4);
            call(c, GET_TEXT_BOX_SIZE_W, &[this, text, string, size])?;
            true
        }
        3 => {
            let id = rd(c, info, 4);
            let found = locale_string(c, id)?;
            if found != 0 {
                call(c, GET_TEXT_BOX_SIZE_W, &[this, text, found, size])?;
                true
            } else {
                let id = rd(c, info, 4);
                with_missing_string_text(c, id, |c, buffer| {
                    call(c, GET_TEXT_BOX_SIZE, &[this, text, sx(buffer), size])
                })?;
                false
            }
        }
        _ => true,
    };
    if add {
        let height = rdf(c, size, 4);
        wrf(c, size, 4, height + extra);
    }
    Ok(())
}
pub fn popup_confirm_measure_desc_box_a(c: &mut Cpu) {
    adapt(c, popup_confirm_measure_desc_box_a_entry)
}

fn popup_confirm_measure_desc_box_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let info = a.d(1);
    let size = a.d(2);
    let wide = a.d(3);
    let extra = a.f(0);
    popup_confirm_measure_desc_box(c, this, info, size, wide, extra)?;
    Ok(Out::VOID)
}

/// `GetTextBoxSizeW(this, text, string, size)` (0x1c9038): split the wide `string` at the
/// double break character and at carriage returns, measure each line (`MeasureLineW`, owned
/// core) and accumulate it into `size`, 3.0 of line gap after each.
pub fn popup_confirm_get_text_box_size_w(
    c: &mut Cpu,
    _this: u64,
    text: u64,
    string: u64,
    size: u64,
) -> Flow {
    let length = call(c, USTR_LENGTH, &[string])?;
    let bytes = (length as u32).wrapping_add(1).wrapping_shl(1);
    let buffer = call(c, NEW_ARRAY, &[sx(bytes), sx(ALLOC_NAME_BOX), 0x100, 0])?;
    c.sh(buffer as u32, 0);
    let count = call(c, USTR_LENGTH, &[string])?;
    let gap = FpuF32(0x4040_0000);
    let mut cursor = string as u32;
    let mut line = 0u32;
    let mut consumed = 0u64;
    if (count as i64) > 0 {
        loop {
            let ch = c.lhu(cursor);
            let separator_at = gp_address(c, BREAK_GP);
            let separator = c.lb(separator_at);
            let next = c.lhu(cursor.wrapping_add(2));
            let write = (buffer as u32).wrapping_add(line << 1);
            let double = ch == separator && next == ch;
            if double || (ch == 0xd) {
                c.sh(write, 0);
                let rect = measure_line_value(c, text, buffer, true)?;
                cursor = cursor.wrapping_add(if double { 4 } else { 2 });
                consumed = sx((consumed as u32).wrapping_add(if double { 2 } else { 1 }));
                accumulate_size_value(c, size, rect[2], rect[3]);
                line = 0;
                let height = rdf(c, size, 4);
                wrf(c, size, 4, height + gap);
            } else {
                c.sh(write, ch);
                cursor = cursor.wrapping_add(2);
                consumed = sx((consumed as u32).wrapping_add(1));
                line += 1;
            }
            if (consumed as i64) >= (count as i64) {
                break;
            }
        }
    }
    if line != 0 {
        c.sh((buffer as u32).wrapping_add(line << 1), 0);
        let rect = measure_line_value(c, text, buffer, true)?;
        accumulate_size_value(c, size, rect[2], rect[3]);
        let height = rdf(c, size, 4);
        wrf(c, size, 4, height + gap);
    }
    if buffer != 0 {
        call(c, FREE_BLOCK, &[buffer])?;
    }
    Ok(())
}
pub fn popup_confirm_get_text_box_size_w_a(c: &mut Cpu) {
    adapt(c, popup_confirm_get_text_box_size_w_a_entry)
}

fn popup_confirm_get_text_box_size_w_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    let string = a.d(2);
    let size = a.d(3);
    popup_confirm_get_text_box_size_w(c, this, text, string, size)?;
    Ok(Out::VOID)
}

/// `gp + offset` as an address.
fn gp_address(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `GetTextBoxSize(this, text, string, size)` (0x1c9210): as the wide version for a byte
/// string, whose double break character is a literal `\\`; the last line adds no gap.
pub fn popup_confirm_get_text_box_size(
    c: &mut Cpu,
    _this: u64,
    text: u64,
    string: u64,
    size: u64,
) -> Flow {
    let length = call(c, STR_LENGTH, &[string])?;
    let buffer = call(
        c,
        NEW_ARRAY,
        &[
            sx((length as u32).wrapping_add(1)),
            sx(ALLOC_NAME_BOX),
            0x100,
            0,
        ],
    )?;
    c.sb(buffer as u32, 0);
    let count = call(c, STR_LENGTH, &[string])?;
    let gap = FpuF32(0x4040_0000);
    let mut line = 0u32;
    let mut consumed = 0u64;
    if (count as i64) > 0 {
        loop {
            let at_cursor = (string as u32).wrapping_add(consumed as u32);
            let ch = c.lb(at_cursor);
            let next = c.lb(at_cursor.wrapping_add(1));
            let write = (buffer as u32).wrapping_add(line);
            let double = ch == 0x5c && next == ch;
            if double || ch == 0xd {
                c.sb(write, 0);
                let rect = measure_line_value(c, text, buffer, false)?;
                consumed = sx((consumed as u32).wrapping_add(if double { 2 } else { 1 }));
                accumulate_size_value(c, size, rect[2], rect[3]);
                line = 0;
                let height = rdf(c, size, 4);
                wrf(c, size, 4, height + gap);
            } else {
                consumed = sx((consumed as u32).wrapping_add(1));
                c.sb(write, ch);
                line += 1;
            }
            if (consumed as i64) >= (count as i64) {
                break;
            }
        }
    }
    if line != 0 {
        c.sb((buffer as u32).wrapping_add(line), 0);
        let rect = measure_line_value(c, text, buffer, false)?;
        accumulate_size_value(c, size, rect[2], rect[3]);
    }
    if buffer != 0 {
        call(c, FREE_BLOCK, &[buffer])?;
    }
    Ok(())
}
pub fn popup_confirm_get_text_box_size_a(c: &mut Cpu) {
    adapt(c, popup_confirm_get_text_box_size_a_entry)
}

fn popup_confirm_get_text_box_size_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    let string = a.d(2);
    let size = a.d(3);
    popup_confirm_get_text_box_size(c, this, text, string, size)?;
    Ok(Out::VOID)
}

/// The owned core of `GetDescLineWrapSize(this, msg)` (0x1c93b0): the wrapped width of the
/// description in the text widget `0x74`, by kind (as `DescToString`). `None` when the old body
/// leaves its `out` record alone (no text widget, an unknown kind, no font).
fn desc_line_wrap_width_value(c: &mut Cpu, this: u64, msg: u64) -> R<Option<FpuF32>> {
    let text = rd(c, this, pf::TEXT_74);
    if text == 0 {
        return Ok(None);
    }
    match rd(c, msg, 0) {
        2 => {
            let string = rd(c, msg, 4);
            message_line_wrap_width_value(c, text, string)
        }
        1 => {
            let string = rd(c, msg, 4);
            message_line_wrap_width_w_value(c, text, string)
        }
        3 => {
            let id = rd(c, msg, 4);
            let found = locale_string(c, id)?;
            if found != 0 {
                let text = rd(c, this, pf::TEXT_74);
                message_line_wrap_width_w_value(c, text, found)
            } else {
                let id = rd(c, msg, 4);
                // The missing-string text is lent on scratch to the narrow measurer (it copies
                // the string through a register-level `strcpy`).
                with_missing_string_text(c, id, |c, buffer| {
                    let text = rd(c, this, pf::TEXT_74);
                    message_line_wrap_width_value(c, text, sx(buffer))
                })
            }
        }
        _ => Ok(None),
    }
}

/// `cFEPopupConfirm_GetDescLineWrapSize(this, msg, out)` (0x1c93b0): the wrapped width of the
/// description goes to `out[0]`.
pub fn popup_confirm_get_desc_line_wrap_size(c: &mut Cpu, this: u64, msg: u64, out: u64) -> Flow {
    if let Some(width) = desc_line_wrap_width_value(c, this, msg)? {
        wrf(c, out, 0, width);
    }
    Ok(())
}
pub fn popup_confirm_get_desc_line_wrap_size_a(c: &mut Cpu) {
    adapt(c, popup_confirm_get_desc_line_wrap_size_a_entry)
}

fn popup_confirm_get_desc_line_wrap_size_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let msg = a.d(1);
    let out = a.d(2);
    popup_confirm_get_desc_line_wrap_size(c, this, msg, out)?;
    Ok(Out::VOID)
}

/// Common start of the two line-wrap measurers: mark the text widget (`flags |= 0x80`) and look
/// up its font; 0 means nothing to measure.
fn wrap_font(c: &mut Cpu, text: u64) -> R<u64> {
    let flags = rd(c, text, 0x14) as u32;
    wr(c, text, 0x14, u64::from(flags | 0x80));
    call(c, GET_FONT, &[text])
}

/// `GetMessageLineWrapSizeW(this, text, string, out)` (0x1c94b0): the width of the wide
/// string's first line that fits the text widget's width: `*out` = the width of the glyphs up
/// to the first one that overflows (or all of them).
pub fn popup_confirm_get_message_line_wrap_size_w(
    c: &mut Cpu,
    text: u64,
    string: u64,
    out: u64,
) -> Flow {
    if let Some(width) = message_line_wrap_width_w_value(c, text, string)? {
        wrf(c, out, 0, width);
    }
    Ok(())
}

/// The owned core of `GetMessageLineWrapSizeW`: the width, `None` when there is no font (the
/// old body then leaves `out` alone). The widget's own size comes back from its virtual slot
/// `0xa0` through a lent buffer (a real boundary, read back as an ABI view).
fn message_line_wrap_width_w_value(c: &mut Cpu, text: u64, string: u64) -> R<Option<FpuF32>> {
    let font = wrap_font(c, text)?;
    if font == 0 {
        return Ok(None);
    }
    let length = call(c, USTR_LENGTH, &[string])?;
    let bytes = (length as u32).wrapping_add(1).wrapping_shl(1);
    let buffer = call(c, NEW_ARRAY, &[sx(bytes), sx(ALLOC_NAME_WRAP_W), 0x100, 0])?;
    call(c, WIDE_COPY, &[buffer, string])?;
    let mut width = FpuF32::ZERO;
    let mut result = None;
    // The widget's own size comes back through a lent buffer, read once.
    let (size_x, _) = widget_size_value(c, text)?;
    let scale_x = rdf(c, text, 0x50);
    if (length as i64) > 0 {
        let mut cursor = buffer as u32;
        let mut consumed = 0u64;
        loop {
            let ch = c.lhu(cursor);
            let separator_at = gp_address(c, BREAK_GP);
            let separator = c.lb(separator_at);
            let next = c.lhu(cursor.wrapping_add(2));
            if ch == separator && next == ch {
                width = FpuF32::ZERO;
                cursor = cursor.wrapping_add(4);
                consumed = sx((consumed as u32).wrapping_add(2));
            } else {
                let ch = c.lhu(cursor);
                call(c, GLYPH_WIDTH_W, &[font, ch])?;
                let advance = FpuF32(c.f[0]) * scale_x;
                width = width + advance;
                if size_x.lt(width) {
                    result = Some(width - advance);
                    break;
                }
                cursor = cursor.wrapping_add(2);
                consumed = sx((consumed as u32).wrapping_add(1));
            }
            if (consumed as i64) >= (length as i64) {
                break;
            }
        }
    }
    if buffer != 0 {
        call(c, FREE_BLOCK, &[buffer])?;
    }
    Ok(Some(result.unwrap_or(width)))
}
pub fn popup_confirm_get_message_line_wrap_size_w_a(c: &mut Cpu) {
    adapt(c, popup_confirm_get_message_line_wrap_size_w_a_entry)
}

fn popup_confirm_get_message_line_wrap_size_w_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let text = a.d(1);
    let string = a.d(2);
    let out = a.d(3);
    popup_confirm_get_message_line_wrap_size_w(c, text, string, out)?;
    Ok(Out::VOID)
}

/// `GetMessageLineWrapSize(this, text, string, out)` (0x1c9648): the byte-string version
/// (break character `\\`, carriage returns restart the width too).
pub fn popup_confirm_get_message_line_wrap_size(
    c: &mut Cpu,
    text: u64,
    string: u64,
    out: u64,
) -> Flow {
    if let Some(width) = message_line_wrap_width_value(c, text, string)? {
        wrf(c, out, 0, width);
    }
    Ok(())
}

/// The owned core of `GetMessageLineWrapSize` (see the wide one).
fn message_line_wrap_width_value(c: &mut Cpu, text: u64, string: u64) -> R<Option<FpuF32>> {
    let font = wrap_font(c, text)?;
    if font == 0 {
        return Ok(None);
    }
    let length = call(c, STR_LENGTH, &[string])?;
    let buffer = call(
        c,
        NEW_ARRAY,
        &[
            sx((length as u32).wrapping_add(1)),
            sx(ALLOC_NAME_WRAP),
            0x100,
            0,
        ],
    )?;
    call(c, STR_COPY, &[buffer, string])?;
    let mut width = FpuF32::ZERO;
    let mut result = None;
    // The widget's own size comes back through a lent buffer, read once.
    let (size_x, _) = widget_size_value(c, text)?;
    let scale_x = rdf(c, text, 0x50);
    let mut cursor = buffer as u32;
    while c.lb(cursor) != 0 {
        let ch = c.lb(cursor);
        let next = c.lb(cursor.wrapping_add(1));
        if ch == 0x5c && next == ch {
            width = FpuF32::ZERO;
            cursor = cursor.wrapping_add(2);
        } else if ch == 0xd {
            width = FpuF32::ZERO;
            cursor = cursor.wrapping_add(1);
        } else {
            let ch = c.lb(cursor);
            call(c, GLYPH_WIDTH, &[font, ch])?;
            let advance = FpuF32(c.f[0]) * scale_x;
            width = width + advance;
            if size_x.lt(width) {
                result = Some(width - advance);
                break;
            }
            cursor = cursor.wrapping_add(1);
        }
    }
    if buffer != 0 {
        call(c, FREE_BLOCK, &[buffer])?;
    }
    Ok(Some(result.unwrap_or(width)))
}
pub fn popup_confirm_get_message_line_wrap_size_a(c: &mut Cpu) {
    adapt(c, popup_confirm_get_message_line_wrap_size_a_entry)
}

fn popup_confirm_get_message_line_wrap_size_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let text = a.d(1);
    let string = a.d(2);
    let out = a.d(3);
    popup_confirm_get_message_line_wrap_size(c, text, string, out)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_SetTextMeasured(this, text, string, size)` (0x1c9b28): measure the string
/// into `size` and set it as the text widget's ASCII string.
pub fn popup_confirm_set_text_measured(
    c: &mut Cpu,
    this: u64,
    text: u64,
    string: u64,
    size: u64,
) -> Flow {
    call(c, GET_TEXT_BOX_SIZE, &[this, text, string, size])?;
    call(c, TEXT_SET_ASCII, &[text, string])?;
    Ok(())
}
pub fn popup_confirm_set_text_measured_a(c: &mut Cpu) {
    adapt(c, popup_confirm_set_text_measured_a_entry)
}

fn popup_confirm_set_text_measured_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    let string = a.d(2);
    let size = a.d(3);
    popup_confirm_set_text_measured(c, this, text, string, size)?;
    Ok(Out::VOID)
}

const SET_TEXT_MEASURED: u32 = 0x001c_9b28;
const WORD_WRAP_W: u32 = 0x001c_9938;

/// `cFEPopupConfirm_SetWrappedText(this, info, out, wide, t)` (0x1c97e0, `f12` = `t`): put the
/// description into the text widget (`0x74` when `wide`, else `0x78`), wrapped and measured into
/// `out`, and add `t` to `out[1]` (not for kind 0 and not after a missing locale string).
pub fn popup_confirm_set_wrapped_text(
    c: &mut Cpu,
    this: u64,
    info: u64,
    out: u64,
    wide: u64,
    gap: FpuF32,
) -> Flow {
    let text = if wide != 0 {
        rd(c, this, pf::TEXT_74)
    } else {
        rd(c, this, pf::TEXT_78)
    };
    if text == 0 {
        return Ok(());
    }
    let add = match rd(c, info, 0) {
        2 => {
            let string = rd(c, info, 4);
            call(c, SET_TEXT_MEASURED, &[this, text, string, out])?;
            true
        }
        1 => {
            let string = rd(c, info, 4);
            call(c, WORD_WRAP_W, &[this, text, string, out])?;
            true
        }
        3 => {
            let id = rd(c, info, 4);
            let found = locale_string(c, id)?;
            if found != 0 {
                call(c, WORD_WRAP_W, &[this, text, found, out])?;
                true
            } else {
                let id = rd(c, info, 4);
                with_missing_string_text(c, id, |c, buffer| {
                    call(c, SET_TEXT_MEASURED, &[this, text, sx(buffer), out])
                })?;
                false
            }
        }
        0 => {
            call(c, SET_TEXT_FROM_DESC, &[this, text, info])?;
            false
        }
        _ => true,
    };
    if add {
        let height = rdf(c, out, 4);
        wrf(c, out, 4, height + gap);
    }
    Ok(())
}
pub fn popup_confirm_set_wrapped_text_a(c: &mut Cpu) {
    adapt(c, popup_confirm_set_wrapped_text_a_entry)
}

fn popup_confirm_set_wrapped_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let info = a.d(1);
    let out = a.d(2);
    let wide = a.d(3);
    let gap = a.f(0);
    popup_confirm_set_wrapped_text(c, this, info, out, wide, gap)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_WordWrapW(this, text, string, out)` (0x1c9938): break the wide `string` at
/// its last blank before the text widget's width is exceeded (a carriage return replaces the
/// blank), then measure the result into `out` and set it as the widget's string.
pub fn popup_confirm_word_wrap_w(c: &mut Cpu, this: u64, text: u64, string: u64, out: u64) -> Flow {
    let font = wrap_font(c, text)?;
    if font == 0 {
        return Ok(());
    }
    let length = call(c, USTR_LENGTH, &[string])?;
    let bytes = (length as u32).wrapping_add(1).wrapping_shl(1);
    let buffer = call(c, NEW_ARRAY, &[sx(bytes), sx(ALLOC_NAME_WRAP_W), 0x100, 0])?;
    call(c, WIDE_COPY, &[buffer, string])?;
    // The widget's own size comes back through a lent buffer, read once.
    let (size_x, _) = widget_size_value(c, text)?;
    let scale_x = rdf(c, text, 0x50);
    let mut width = FpuF32::ZERO;
    let mut last = u64::MAX;
    let mut index = 0u64;
    if (length as i64) > 0 {
        loop {
            let at_index = (buffer as u32).wrapping_add((index as u32) << 1);
            let ch = c.lhu(at_index);
            let separator_at = gp_address(c, BREAK_GP);
            let separator = c.lb(separator_at);
            let next = c.lhu(at_index.wrapping_add(2));
            if ch == separator && next == ch {
                last = u64::MAX;
                width = FpuF32::ZERO;
                index = sx((index as u32).wrapping_add(2));
            } else {
                if ch == 0xd {
                    width = FpuF32::ZERO;
                    last = u64::MAX;
                } else {
                    call(c, GLYPH_WIDTH_W, &[font, ch])?;
                    let advance = FpuF32(c.f[0]) * scale_x;
                    let again = c.lhu(at_index);
                    width = width + advance;
                    let overflow = size_x.lt(width);
                    if again ^ 0x20 == 0 {
                        last = index;
                    }
                    if overflow && (last as i64) >= 0 {
                        index = last;
                        c.sh((buffer as u32).wrapping_add((last as u32) << 1), 0xd);
                        width = FpuF32::ZERO;
                        last = u64::MAX;
                    }
                }
                index = sx((index as u32).wrapping_add(1));
            }
            if (index as i64) >= (length as i64) {
                break;
            }
        }
    }
    // The old body spills `this` with `sw` and reloads it with `lw`: a clean sign-extended
    // 32-bit pointer, not the incoming whole register.
    let this = sx(this as u32);
    call(c, GET_TEXT_BOX_SIZE_W, &[this, text, buffer, out])?;
    call(c, TEXT_SET_STRING, &[text, buffer])?;
    if buffer != 0 {
        call(c, FREE_BLOCK, &[buffer])?;
    }
    Ok(())
}
pub fn popup_confirm_word_wrap_w_a(c: &mut Cpu) {
    adapt(c, popup_confirm_word_wrap_w_a_entry)
}

fn popup_confirm_word_wrap_w_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    let string = a.d(2);
    let out = a.d(3);
    popup_confirm_word_wrap_w(c, this, text, string, out)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// Draw layers, options, notifications and events.

const ENGINE_CONTROLLERS: u32 = 0x18;
const SCREEN_ROOT_OWNER: u32 = 0xd0;
const OWNER_CONTROLLER_HOLDER: u32 = 0x10;
const SLOT_OWNER_NOTIFY: u32 = 0x88;
const SLOT_OWNER_WIDGET_EVENT: u32 = 0x98;
const CHILD_LIST_GET: u32 = 0x0039_7870;
const CONTROLLER_ADD: u32 = 0x0039_f290;
const CONTROLLER_REMOVE: u32 = 0x0039_f190;
const ALLOC: u32 = 0x0031_7d70;
const KEYBOARD_NEW: u32 = 0x001c_b030;
const KEYBOARD_SET_LABEL: u32 = 0x001c_d088;
const KEYBOARD_SET_TEXT: u32 = 0x001c_b418;
const KEYBOARD_SET_HINT: u32 = 0x001c_cf00;
const OPEN_CONFIRM_POPUP: u32 = 0x001c_9b98;
const CFG_SET_OPTION_TEXT_ID: u32 = 0x001c_57c0;
const BASE_CTOR: u32 = 0x001c_58e8;
const BASE_UPDATE: u32 = 0x0039_e510;
const BASE_RENDER: u32 = 0x0039_e6b8;
const NAME_KEYBOARD: u32 = 0x0045_d8d8;
const NAME_CONFIRM_POPUP: u32 = 0x0046_6110;
const NAME_OPTION_YES: u32 = 0x0045_dcc8;
const NAME_OPTION_NO: u32 = 0x0045_fcd8;

/// Add `delta` to the 5-bit draw layer (flags bits 8..12) of `widget`.
fn shift_layer(c: &mut Cpu, widget: u64, delta: u64) {
    let flags = rd(c, widget, 0x14);
    let layer = ((flags as u32) >> 8) & 0x1f;
    let layer = ((u64::from(layer)).wrapping_add(delta) & 0x1f) as u32;
    let flags = ((flags as u32) & 0xffff_e0ff) | (layer << 8);
    wr(c, widget, 0x14, u64::from(flags));
}

/// `cFEPopupConfirm_AdjustDrawLayer(this, delta)` (0x1c9cd0): move every popup widget (the
/// background and text widgets, three named screen objects, the five options) `delta` layers.
pub fn popup_confirm_adjust_draw_layer(c: &mut Cpu, this: u64, delta: u64) -> Flow {
    for field in [
        0x48, 0x4c, 0x50, 0x54, 0x58, 0x5c, 0x60, 0x64, 0x68, 0x74, 0x7c, 0x78, 0x80, 0x84, 0x8c,
    ] {
        let widget = rd(c, this, field);
        if widget != 0 {
            shift_layer(c, widget, delta);
        }
    }
    for name in [NAME_FADE_A, NAME_FADE_B, NAME_FADE_C] {
        let widget = find_by_name(c, this, name)?;
        if widget != 0 {
            shift_layer(c, widget, delta);
        }
    }
    for i in 0..pf::OPTION_COUNT {
        let widget = rd(c, this, pf::OPTIONS + 4 * i);
        if widget != 0 {
            shift_layer(c, widget, delta);
        }
    }
    Ok(())
}
pub fn popup_confirm_adjust_draw_layer_a(c: &mut Cpu) {
    adapt(c, popup_confirm_adjust_draw_layer_a_entry)
}

fn popup_confirm_adjust_draw_layer_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let delta = a.d(1);
    popup_confirm_adjust_draw_layer(c, this, delta)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_SetOptionEnabled(this, index, flag)` (0x1ca0f0): `setStatic(flag)` and the
/// slot-25 call (1) on option widget `index`.
pub fn popup_confirm_set_option_enabled(c: &mut Cpu, this: u64, index: u64, flag: u64) -> Flow {
    let slot = sx((this as u32).wrapping_add((index as u32) << 2));
    let widget = rd(c, slot, pf::OPTIONS);
    if widget != 0 {
        // `a2` still holds the flag when the slot is called.
        wcall(c, widget, SLOT_SET_STATIC, &[flag, flag])?;
        wcall(c, widget, 0xc8, &[1])?;
    }
    Ok(())
}
pub fn popup_confirm_set_option_enabled_a(c: &mut Cpu) {
    adapt(c, popup_confirm_set_option_enabled_a_entry)
}

fn popup_confirm_set_option_enabled_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    let flag = a.d(2);
    popup_confirm_set_option_enabled(c, this, index, flag)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_GetSelection(this)` (0x1ca150): the selected option: the menu's selected
/// index (one less when the first entry is the "none" entry), or the stored word `0x168` with
/// no menu.
pub fn popup_confirm_get_selection(c: &mut Cpu, this: u64) -> u64 {
    let menu = rd(c, this, pf::OPTION_BOX);
    if menu == 0 {
        return rd(c, this, 0x168);
    }
    let marker = rd(c, this, pf::SELECTED_ENABLED);
    let selected = c.lbu(at(menu, 0x95));
    if marker == u64::MAX {
        selected
    } else {
        sx((selected as u32).wrapping_sub(1))
    }
}
pub fn popup_confirm_get_selection_a(c: &mut Cpu) {
    adapt(c, popup_confirm_get_selection_a_entry)
}

fn popup_confirm_get_selection_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(popup_confirm_get_selection(c, this)))
}

/// `cFEPopupConfirm_HideWidget(this, widget)` (0x1ca488): `setVisible(0)` on `widget`.
pub fn popup_confirm_hide_widget(c: &mut Cpu, widget: u64) -> Flow {
    if widget != 0 {
        wcall(c, widget, SLOT_SET_VISIBLE, &[0, widget])?;
    }
    Ok(())
}
pub fn popup_confirm_hide_widget_a(c: &mut Cpu) {
    adapt(c, popup_confirm_hide_widget_a_entry)
}

fn popup_confirm_hide_widget_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    popup_confirm_hide_widget(c, widget)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_ShowWidget(this, widget)` (0x1ca4c0): `setVisible(1)` on `widget`.
pub fn popup_confirm_show_widget(c: &mut Cpu, widget: u64) -> Flow {
    if widget != 0 {
        wcall(c, widget, SLOT_SET_VISIBLE, &[1, widget])?;
    }
    Ok(())
}
pub fn popup_confirm_show_widget_a(c: &mut Cpu) {
    adapt(c, popup_confirm_show_widget_a_entry)
}

fn popup_confirm_show_widget_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    popup_confirm_show_widget(c, widget)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_v24(this, a1, a2)` (0x1ca4f8): forward to slot `0xc0` of the owner
/// (`this + 0x20`); its answer is returned.
pub fn popup_confirm_v24(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> R<u64> {
    let owner = rd(c, this, 0x20);
    vcall(c, owner, pf::VTABLE, 0xc0, &[a1, a2, owner])
}
pub fn popup_confirm_v24_a(c: &mut Cpu) {
    adapt(c, popup_confirm_v24_a_entry)
}

fn popup_confirm_v24_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(popup_confirm_v24(c, this, a1, a2)?))
}

/// `cFEPopupConfirm_Update(this)` (0x1ca528): with the update flag (`0x2c0`) set call the
/// owner's slot `0x60`, then the base class's update (whose answer is returned).
///
/// The old body never touches `a1`..`a3` except for `a1 = owner` at the owner call: the owner's
/// slot (the class of the owner is any UI state) sees `a2`/`a3` as they came in, and the base
/// update (which passes `a3` on into virtual slots of the input object and of `this`) sees
/// what the slot left, or the incoming lanes when the slot is not called. The lanes are
/// forwarded whole (the oracle compares every lane below the last one the typed call passes,
/// so `a1` and `a2` travel with `a3`).
pub fn popup_confirm_update(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let (mut a1, mut a2, mut a3) = (a1, a2, a3);
    if rd(c, this, 0x2c0) != 0 {
        let owner = rd(c, this, 0x20);
        vcall(c, owner, pf::VTABLE, 0x60, &[owner, a2, a3])?;
        (a1, a2, a3) = (c.g[A1][0], c.g[A2][0], c.g[A3][0]);
    }
    call(c, BASE_UPDATE, &[this, a1, a2, a3])
}
pub fn popup_confirm_update_a(c: &mut Cpu) {
    adapt(c, popup_confirm_update_a_entry)
}

fn popup_confirm_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(popup_confirm_update(c, this, a1, a2, a3)?))
}

/// `cFEPopupConfirm_Render(this, a1, a2, a3)` (0x1ca578): the base class's render with the
/// caller's arguments; its answer is returned.
pub fn popup_confirm_render(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, BASE_RENDER, &[this, a1, a2, a3])
}
pub fn popup_confirm_render_a(c: &mut Cpu) {
    adapt(c, popup_confirm_render_a_entry)
}

fn popup_confirm_render_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(popup_confirm_render(c, this, a1, a2, a3)?))
}

/// `cFEPopupConfirm_OpenConfirmPopup(this, index)` (0x1c9b98): build the confirmation popup for
/// option `index` (two options from the configuration text ids, a fixed size, the option's own
/// entry) and add it to the screen's controller list.
pub fn popup_confirm_open_confirm_popup(c: &mut Cpu, this: u64, index: u64) -> Flow {
    let memory = call(c, ALLOC, &[0x360, sx(NAME_CONFIRM_POPUP), 0x100, 0])?;
    let engine = rd(c, this, pf::ENGINE);
    let popup = call(c, BASE_CTOR, &[memory, engine, this])?;
    wr(c, this, 0x2ac, popup);
    wr(c, popup, pf::CONFIG, 2);
    let hash = call(c, STR_HASH, &[sx(NAME_OPTION_YES)])?;
    let config = sub(popup, pf::CONFIG);
    call(c, CFG_SET_OPTION_TEXT_ID, &[config, 0, hash])?;
    let hash = call(c, STR_HASH, &[sx(NAME_OPTION_NO)])?;
    call(c, CFG_SET_OPTION_TEXT_ID, &[config, 1, hash])?;
    wrf(c, popup, 0x158, FpuF32(0x41f0_0000));
    wrf(c, popup, 0x15c, FpuF32(0x4220_0000));
    wr(c, popup, 0x160, 0);
    let entry = sx((this as u32).wrapping_add((index as u32).wrapping_mul(12)));
    let layer = rd(c, this, 0x314);
    wr(c, popup, 0x14c, sx((layer as u32).wrapping_add(3)));
    let word = rd(c, entry, 0x2d8);
    wr(c, popup, 0x168, word);
    copy_words(c, at(entry, 0x2d0), at(popup, 0xc0), 2);
    wr(c, this, 0x324, index);
    let screen = rd(c, this, pf::SCREEN);
    let root = rd(c, screen, SCREEN_ROOT_OWNER);
    let holder = rd(c, root, OWNER_CONTROLLER_HOLDER);
    let popup = rd(c, this, 0x2ac);
    call(
        c,
        CONTROLLER_ADD,
        &[sx(at(holder, ENGINE_CONTROLLERS)), popup],
    )?;
    Ok(())
}
pub fn popup_confirm_open_confirm_popup_a(c: &mut Cpu) {
    adapt(c, popup_confirm_open_confirm_popup_a_entry)
}

fn popup_confirm_open_confirm_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    popup_confirm_open_confirm_popup(c, this, index)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_OnWidgetNotify(this, menu, msg)` (0x1ca180): the menu's widget messages:
/// 5 recolours the entries (the selected one with the first quad), 6 and 7 answer whether the
/// popup takes the event, 8 and 9 refuse it; everything else answers 0x101.
pub fn popup_confirm_on_widget_notify(c: &mut Cpu, this: u64, menu: u64, msg: u64) -> R<u64> {
    match (msg as u32).wrapping_sub(5) {
        0 => {
            let count = c.lbu(at(menu, 0x96));
            let selected = c.lbu(at(menu, 0x95));
            if count == 0 {
                return Ok(0x101);
            }
            let mut index = 0u64;
            loop {
                let entry = call(c, CHILD_LIST_GET, &[sub(menu, 0x74), index])?;
                let object = if entry == rd(c, this, 0x88) {
                    rd(c, this, 0x84)
                } else {
                    entry
                };
                let colour = if index != selected { 0x33c } else { 0x32c };
                wcall(c, object, SLOT_SET_COLOUR, &[sub(this, colour), object])?;
                let count = c.lbu(at(menu, 0x96));
                index += 1;
                if (index as i64) >= (count as i64) {
                    break;
                }
            }
            Ok(0x101)
        }
        1 => Ok(if rd(c, this, 0xb8) != 0 { 0 } else { 0x101 }),
        2 => Ok(if rd(c, this, 0x310) == 0 { 0 } else { 0x101 }),
        3 | 4 => Ok(0),
        _ => Ok(0x101),
    }
}
pub fn popup_confirm_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, popup_confirm_on_widget_notify_a_entry)
}

fn popup_confirm_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let menu = a.d(1);
    let msg = a.d(2);
    Ok(Out::raw(popup_confirm_on_widget_notify(
        c, this, menu, msg,
    )?))
}

/// The owner's notification slot `0x88` (`vt[17]`): `(owner, popup, code)`.
fn notify_owner(c: &mut Cpu, this: u64, code: u64) -> Flow {
    let owner = rd(c, this, 0x20);
    vcall(
        c,
        owner,
        pf::VTABLE,
        SLOT_OWNER_NOTIFY,
        &[this, code, owner],
    )?;
    Ok(())
}

/// `cFEPopupConfirm_OnWidgetAction(this, id, event)` (0x1ca298): a widget event: 5 (pressed)
/// opens the confirmation popup or notifies the owner for the pressed option, or starts the
/// keyboard popup for the text entry; 6 notifies the owner; 13 takes the keyboard text; the
/// rest goes to the owner's slot `0x98`.
pub fn popup_confirm_on_widget_action(c: &mut Cpu, this: u64, id: u64, event: u64) -> Flow {
    match event as u32 {
        5 => {
            if rd(c, this, pf::SELECTED_ENABLED) == 0 {
                wr(c, this, 0xb8, 1);
                return Ok(());
            }
            wr(c, this, 0xb8, 0);
            let mut index = 0u64;
            let mut handled = false;
            while (index as i64) < 5 {
                let widget = rd(c, this, pf::OPTIONS + 4 * index as u32);
                if id == widget {
                    let confirm = rd(c, this, 0x2d0 + 12 * index as u32);
                    if confirm == 0 {
                        notify_owner(c, this, index + 15)?;
                    } else {
                        call(c, OPEN_CONFIRM_POPUP, &[this, index])?;
                    }
                    handled = true;
                    break;
                }
                index += 1;
            }
            if handled || id != rd(c, this, 0x88) {
                return Ok(());
            }
            let memory = call(c, ALLOC, &[0x444, sx(NAME_KEYBOARD), 0x100, 0])?;
            let engine = rd(c, this, pf::ENGINE);
            let keyboard = call(c, KEYBOARD_NEW, &[memory, engine, this, 0, 0xf])?;
            let label = rd(c, this, 0x328);
            wr(c, this, 0x2a8, keyboard);
            call(c, KEYBOARD_SET_LABEL, &[keyboard, label])?;
            let screen = rd(c, this, pf::SCREEN);
            let root = rd(c, screen, SCREEN_ROOT_OWNER);
            let holder = rd(c, root, OWNER_CONTROLLER_HOLDER);
            let keyboard = rd(c, this, 0x2a8);
            call(
                c,
                CONTROLLER_ADD,
                &[sx(at(holder, ENGINE_CONTROLLERS)), keyboard],
            )?;
            let text = rd(c, this, 0x84);
            if text != 0 {
                call(c, GET_WIDGET_TEXT, &[this, sub(this, pf::STRING_2B4), text])?;
            }
            Ok(())
        }
        6 => {
            if rd(c, this, pf::BACKGROUND_FLAG_310) != 0 {
                notify_owner(c, this, 0x14)?;
            }
            Ok(())
        }
        7 | 8 => Ok(()),
        13 => {
            let keyboard = rd(c, this, 0x2a8);
            call(
                c,
                BX_STRING_CTOR4,
                &[sub(this, pf::STRING_2B0), sx(at(keyboard, 0x74))],
            )?;
            let entry = rd(c, this, 0x80);
            if entry == 0 {
                return Ok(());
            }
            let string = rd(c, this, pf::STRING_2B0);
            if rd(c, string, 0u32.wrapping_sub(8)) == 0 {
                return Ok(());
            }
            call(c, CHECK_AND_FIX_TEXT_ENTRY, &[this, entry, string])?;
            Ok(())
        }
        _ => {
            let owner = rd(c, this, 0x20);
            vcall(
                c,
                owner,
                pf::VTABLE,
                SLOT_OWNER_WIDGET_EVENT,
                &[id, event, owner],
            )?;
            Ok(())
        }
    }
}
pub fn popup_confirm_on_widget_action_a(c: &mut Cpu) {
    adapt(c, popup_confirm_on_widget_action_a_entry)
}

fn popup_confirm_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    let event = a.d(2);
    popup_confirm_on_widget_action(c, this, id, event)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_OnChildEvent(this, child, msg)` (0x1ca598): events of the keyboard and
/// confirmation popups: 0x15 hands the keyboard its texts, 0xf..0x14 release the controller
/// (and note which option was chosen), 0x16 forgets the finished popup and notifies the owner.
pub fn popup_confirm_on_child_event(c: &mut Cpu, this: u64, child: u64, msg: u64) -> Flow {
    let engine_controllers = |c: &mut Cpu| {
        let engine = rd(c, this, pf::ENGINE);
        sx(at(engine, ENGINE_CONTROLLERS))
    };
    match (msg as u32).wrapping_sub(0xf) {
        0 => {
            let target = engine_controllers(c);
            call(c, CONTROLLER_REMOVE, &[target, 1])?;
            let chosen = rd(c, this, 0x324);
            wr(c, this, 0x320, sx((chosen as u32).wrapping_add(0xf)));
        }
        1 | 5 => {
            let target = engine_controllers(c);
            wr(c, this, 0x320, u64::MAX);
            call(c, CONTROLLER_REMOVE, &[target, 1])?;
        }
        2..=4 => {
            let target = engine_controllers(c);
            call(c, CONTROLLER_REMOVE, &[target, 1])?;
        }
        6 => {
            if child == rd(c, this, 0x2a8) {
                let text = rd(c, this, pf::STRING_2B0);
                call(c, KEYBOARD_SET_TEXT, &[child, text])?;
                let keyboard = rd(c, this, 0x2a8);
                let hint = rd(c, this, pf::STRING_2B4);
                call(c, KEYBOARD_SET_HINT, &[keyboard, hint])?;
            }
        }
        7 => {
            if child == rd(c, this, 0x2a8) {
                wr(c, this, 0x2a8, 0);
            }
            if child == rd(c, this, 0x2ac) {
                let chosen = rd(c, this, 0x320);
                wr(c, this, 0x2ac, 0);
                if chosen != u64::MAX {
                    let owner = rd(c, this, 0x20);
                    vcall(
                        c,
                        owner,
                        pf::VTABLE,
                        SLOT_OWNER_NOTIFY,
                        &[this, chosen, owner],
                    )?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}
pub fn popup_confirm_on_child_event_a(c: &mut Cpu) {
    adapt(c, popup_confirm_on_child_event_a_entry)
}

fn popup_confirm_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let msg = a.d(2);
    popup_confirm_on_child_event(c, this, child, msg)?;
    Ok(Out::VOID)
}

const GET_WIDGET_TEXT: u32 = 0x001c_8258;

// ---------------------------------------------------------------------------------------------
// The derived-class constructors and destructor (`cFEPopupConfirm` proper).

const DERIVED_VTABLE: u32 = 0x0046_c890;

/// `cFEPopupConfirm_BaseCtor_2(this)` (0x1ddbd0): the lightweight constructor: UI-state
/// constructor with no engine and owner, the configuration, the two default strings.
/// Returns `this`.
pub fn popup_confirm_base_ctor_2(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, 0, 0])?;
    wr(c, this, pf::VTABLE, sx(POPUP_VTABLE));
    call(c, CFG_CTOR, &[sub(this, pf::CONFIG)])?;
    let default_name = gpw(c, DEFAULT_STRING_GP);
    wr(c, this, pf::STRING_2B4, default_name);
    wr(c, this, pf::STRING_2B0, default_name);
    Ok(this)
}
pub fn popup_confirm_base_ctor_2_a(c: &mut Cpu) {
    adapt(c, popup_confirm_base_ctor_2_a_entry)
}

fn popup_confirm_base_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(popup_confirm_base_ctor_2(c, this)?))
}

/// `cFEPopupConfirm_ctor_2(this)` (0x1dde78): the base constructor, then the derived vtable.
/// Returns `this`.
pub fn popup_confirm_ctor_2(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, BASE_CTOR, &[this, 0, 0])?;
    wr(c, this, pf::VTABLE, sx(DERIVED_VTABLE));
    Ok(this)
}
pub fn popup_confirm_ctor_2_a(c: &mut Cpu) {
    adapt(c, popup_confirm_ctor_2_a_entry)
}

fn popup_confirm_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(popup_confirm_ctor_2(c, this)?))
}

/// `cFEPopupConfirm_dtor(this, flags)` (0x1ddeb8): the derived vtable, then the base destructor
/// (whose answer is returned). The old body never touches `a2`/`a3`, so the incoming lanes
/// reach the base destructor (and through it the UI-state destructor's virtual list deletes)
/// whole; `a2` travels with `a3` because the oracle compares every lane below the last one the
/// typed call passes.
pub fn popup_confirm_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, pf::VTABLE, sx(DERIVED_VTABLE));
    call(c, BASE_DTOR, &[this, flags, a2, a3])
}
pub fn popup_confirm_dtor_a(c: &mut Cpu) {
    adapt(c, popup_confirm_dtor_a_entry)
}

fn popup_confirm_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(popup_confirm_dtor(c, this, flags, a2, a3)?))
}

const BASE_DTOR: u32 = 0x001c_5a90;

// ---------------------------------------------------------------------------------------------
// Resetting the layout.

/// The widget at `this + field` gets the unit scale (`+0x50`, three floats) and the stored
/// position `this + source` (`+0x44`); missing widgets are skipped. The widget pointer is read
/// again between the two writes.
fn place_unit_scale(c: &mut Cpu, this: u64, field: u32, source: u32) {
    let widget = rd(c, this, field);
    if widget == 0 {
        return;
    }
    for axis in 0..3u32 {
        wrf(c, widget, 0x50 + 4 * axis, FpuF32::ONE);
    }
    let widget = rd(c, this, field);
    copy_words(c, at(this, source), at(widget, 0x44), 3);
}

/// The widget at `this + field` gets the stored position `this + source`.
fn move_to_stored(c: &mut Cpu, this: u64, field: u32, source: u32) {
    let widget = rd(c, this, field);
    if widget != 0 {
        copy_words(c, at(this, source), at(widget, 0x44), 3);
    }
}

/// `cFEPopupConfirm_ResetLayout(this)` (0x1c8a38): put every widget back at its stored
/// position (backgrounds with the unit scale), left-align the text widgets (all against the
/// widget at `0x74`, as the old body does), centre the options and re-fit the text widgets to
/// 472 wide, reset the background scale and undo the draw layer shift.
pub fn popup_confirm_reset_layout(c: &mut Cpu, this: u64) -> Flow {
    for (field, source) in [
        (0x48, 0x188),
        (0x4c, 0x194),
        (0x50, 0x224),
        (0x54, 0x230),
        (0x58, 0x23c),
        (0x5c, 0x248),
        (0x60, 0x254),
        (0x8c, 0x200),
    ] {
        place_unit_scale(c, this, field, source);
    }
    move_to_stored(c, this, pf::OPTION_BOX, 0x1a0);
    move_to_stored(c, this, pf::TEXT_70, 0x1ac);
    for (field, source) in [
        (pf::TEXT_74, 0x1c4),
        (pf::TEXT_7C, 0x1b8),
        (pf::TEXT_78, 0x1d0),
    ] {
        let widget = rd(c, this, field);
        if widget != 0 {
            copy_words(c, at(this, source), at(widget, 0x44), 3);
            c.f[12] = FpuF32::ZERO.0;
            let anchor = rd(c, this, pf::TEXT_74);
            call(c, SET_WIDGET_ALIGN, &[this, anchor, 9])?;
        }
    }
    move_to_stored(c, this, 0x80, 0x1dc);
    move_to_stored(c, this, 0x88, 0x1e8);
    for i in 0..pf::OPTION_COUNT {
        let widget = rd(c, this, pf::OPTIONS + 4 * i);
        if widget != 0 {
            c.f[12] = (rdf(c, this, 0x29c) * FpuF32(0x3f00_0000)).0;
            call(c, SET_WIDGET_ALIGN, &[this, widget, 0xa])?;
        }
    }
    lend(c, 0x10, |c, size| {
        copy_words(c, VEC_4FF0D8, size, 3);
        c.sw(size, 0x43ec_0000);
        call(c, RESIZE_TEXT_WIDGETS, &[this, sx(size)])
    })?;
    for axis in 0..3u32 {
        wrf(c, this, pf::SCALE + 4 * axis, FpuF32::ONE);
    }
    let layer = rd(c, this, 0x314);
    call(
        c,
        ADJUST_DRAW_LAYER,
        &[this, sx(0u32.wrapping_sub(layer as u32))],
    )?;
    Ok(())
}
pub fn popup_confirm_reset_layout_a(c: &mut Cpu) {
    adapt(c, popup_confirm_reset_layout_a_entry)
}

fn popup_confirm_reset_layout_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    popup_confirm_reset_layout(c, this)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// The text entry.

const STR_CAT: u32 = 0x0041_62d0;
const ALLOC_NAME_ENTRY: u32 = 0x0046_61a0;
const DOTS: u32 = 0x004a_1bd0;

/// The old body's measure helper for ASCII text: the text's font, its scaled size in
/// `f12`/`f13`, the bounds `[x0, y0, x1, y1]` as an owned value.
fn measure_ascii(c: &mut Cpu, text: u64, string: u64) -> R<[FpuF32; 4]> {
    measure_font_value(c, text, Measured::Value(string), false)
}

/// `cFEPopupConfirm_CheckAndFixTextEntry(this, text, string)` (0x1ca6a0): show `string` in the
/// text widget; when it is too wide for the widget (less the width of "...") cut characters off
/// its end until it fits and append the dots.
pub fn popup_confirm_check_and_fix_text_entry(
    c: &mut Cpu,
    this: u64,
    text: u64,
    string: u64,
) -> Flow {
    let scale = (rdf(c, text, 0x50), rdf(c, text, 0x54));
    // The widget's size (slot `0xa0`, a real boundary behind a lent buffer); the measured entry
    // text and dots are owned rectangles.
    let (size_x, _) = widget_size_value(c, text)?;
    let font = call(c, GET_FONT, &[text])?;
    set_font_size(c, font, scale);
    let capacity = rd(c, this, 0x328);
    let buffer = call(
        c,
        NEW_ARRAY,
        &[
            sx((capacity as u32).wrapping_add(4)),
            sx(ALLOC_NAME_ENTRY),
            0x100,
            0,
        ],
    )?;
    let length = call(c, STR_LENGTH, &[string])?;
    let mut last = sx((length as u32).wrapping_sub(1));
    call(c, STR_COPY, &[buffer, string])?;
    let dots = measure_ascii(c, text, sx(DOTS))?;
    let mut extent = measure_ascii(c, text, buffer)?;
    let one = FpuF32::ONE;
    let too_wide = |extent: &[FpuF32; 4]| (size_x - dots[2] - one).lt(extent[2]);
    let mut fixed = false;
    if too_wide(&extent) {
        fixed = true;
        loop {
            c.sb((buffer as u32).wrapping_add(last as u32), 0);
            last = sx((last as u32).wrapping_sub(1));
            extent = measure_ascii(c, text, buffer)?;
            if !too_wide(&extent) {
                break;
            }
        }
    }
    if fixed {
        call(c, STR_CAT, &[buffer, sx(DOTS)])?;
        call(c, TEXT_SET_ASCII, &[text, buffer])?;
    } else {
        call(c, TEXT_SET_ASCII, &[text, string])?;
    }
    if buffer != 0 {
        call(c, FREE_BLOCK, &[buffer])?;
    }
    Ok(())
}
pub fn popup_confirm_check_and_fix_text_entry_a(c: &mut Cpu) {
    adapt(c, popup_confirm_check_and_fix_text_entry_a_entry)
}

fn popup_confirm_check_and_fix_text_entry_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    let string = a.d(2);
    popup_confirm_check_and_fix_text_entry(c, this, text, string)?;
    Ok(Out::VOID)
}

/// `cFEPopupConfirm_LayoutTextEntry(this, info)` (0x1c6d30): lay out the text-entry widgets.
/// With `info[0] == -1` (the entry is active): fill the label (`0x84`) from the description at
/// `info + 0x14`, put the entry text (`0x80`, from `info + 0x1c`) 10 to the right of the
/// label, show them with the cursor (`0x88`) and marker (`0x8c`), set `info[0] = 1` and
/// return 1. Otherwise hide them all, add the entry's size and return 0.
pub fn popup_confirm_layout_text_entry(c: &mut Cpu, this: u64, info: u64) -> R<u64> {
    if rd(c, info, 0) == u64::MAX {
        let mut position = [
            c.lwu(VEC_4FF0D8) as u32,
            c.lwu(VEC_4FF0D8 + 4) as u32,
            c.lwu(VEC_4FF0D8 + 8) as u32,
        ];
        let mut label_width = FpuF32::ZERO;
        // The label's size record; the old frame leaves it unwritten when there is no label
        // (zero in the native code).
        let mut size = (FpuF32::ZERO, FpuF32::ZERO);
        let label = rd(c, this, 0x84);
        let description = sub(info, 0x14);
        if label != 0 {
            call(c, SET_TEXT_FROM_DESC, &[this, label, description])?;
            let label = rd(c, this, 0x84);
            size = widget_size_value(c, label)?;
            let label = rd(c, this, 0x84);
            label_width = measure_desc_value(c, label, description)?.size().0;
            let label = rd(c, this, 0x84);
            for (i, word) in position.iter_mut().enumerate() {
                *word = c.lwu(at(label, 0x44 + 4 * i as u32)) as u32;
            }
            // The label is the object register of both calls; `a2`/`a3` are not arguments.
            wcall(c, label, SLOT_SET_STATIC, &[0])?;
            let label = rd(c, this, 0x84);
            wcall(c, label, SLOT_SET_VISIBLE, &[1])?;
        }
        if rd(c, this, 0x80) != 0 {
            call(
                c,
                DESC_TO_STRING,
                &[this, sub(this, pf::STRING_2B0), sub(info, 0x1c)],
            )?;
            let x = FpuF32(position[0]) + label_width + TEN;
            let entry = rd(c, this, 0x80);
            c.sw(at(entry, 0x44), u64::from(x.0));
            c.sw(at(entry, 0x48), u64::from(position[1]));
            c.sw(at(entry, 0x4c), u64::from(position[2]));
            accumulate_size_value(c, sub(this, 0x260), size.0, size.1);
            let entry = rd(c, this, 0x80);
            wcall(c, entry, SLOT_SET_STATIC, &[0, entry])?;
            let entry = rd(c, this, 0x80);
            wcall(c, entry, SLOT_SET_VISIBLE, &[1, entry])?;
        }
        let cursor = rd(c, this, 0x88);
        if cursor != 0 {
            wcall(c, cursor, SLOT_SET_STATIC, &[0, cursor])?;
            let cursor = rd(c, this, 0x88);
            wcall(c, cursor, SLOT_SET_VISIBLE, &[1, cursor])?;
        }
        let marker = rd(c, this, 0x8c);
        if marker != 0 {
            wcall(c, marker, SLOT_SET_VISIBLE, &[1, marker])?;
        }
        wr(c, info, 0, 1);
        Ok(1)
    } else {
        for field in [0x88u32, 0x84, 0x80] {
            let widget = rd(c, this, field);
            if widget != 0 {
                wcall(c, widget, SLOT_SET_STATIC, &[1, widget])?;
                let widget = rd(c, this, field);
                wcall(c, widget, SLOT_SET_VISIBLE, &[0, widget])?;
            }
        }
        let marker = rd(c, this, 0x8c);
        if marker != 0 {
            wcall(c, marker, SLOT_SET_VISIBLE, &[0, marker])?;
        }
        let entry = rd(c, this, 0x80);
        let (width, height) = widget_size_value(c, entry)?;
        accumulate_size_value(c, sub(this, 0x260), width, height);
        Ok(0)
    }
}
pub fn popup_confirm_layout_text_entry_a(c: &mut Cpu) {
    adapt(c, popup_confirm_layout_text_entry_a_entry)
}

fn popup_confirm_layout_text_entry_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let info = a.d(1);
    Ok(Out::raw(popup_confirm_layout_text_entry(c, this, info)?))
}

const DESC_TO_STRING: u32 = 0x001c_80e8;

/// The replacements of this unit. The size, measuring and wrapping results are owned values
/// (`*_value` cores); the only buffers lent to a callee are the vec3/colour of one call and the
/// 0x10-byte record behind the widgets' virtual size slot `0xa0` (a real boundary).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001c_58e8,
        popup_confirm_base_ctor_a,
        "cFEPopupConfirm_BaseCtor",
    ),
    (
        0x001c_5a90,
        popup_confirm_base_dtor_a,
        "cFEPopupConfirm_BaseDtor",
    ),
    (0x001c_5af8, popup_confirm_v04_a, "cFEPopupConfirm_v04"),
    (0x001c_5b68, popup_confirm_v05_a, "cFEPopupConfirm_v05"),
    (0x001c_5b88, popup_confirm_v06_a, "cFEPopupConfirm_v06"),
    (
        0x001c_5dd0,
        popup_confirm_transition_out_a,
        "cFEPopupConfirm_TransitionOut",
    ),
    (
        0x001c_5e58,
        popup_confirm_set_content_visible_a,
        "cFEPopupConfirm_SetContentVisible",
    ),
    (
        0x001c_5f20,
        popup_confirm_set_fade_a,
        "cFEPopupConfirm_SetFade",
    ),
    (
        0x001c_6230,
        popup_confirm_find_widgets_a,
        "cFEPopupConfirm_FindWidgets",
    ),
    (
        0x001c_66e8,
        popup_confirm_apply_background_style_a,
        "cFEPopupConfirm_ApplyBackgroundStyle",
    ),
    (
        0x001c_6b08,
        popup_confirm_apply_config_a,
        "cFEPopupConfirm_ApplyConfig",
    ),
    (
        0x001c_7040,
        popup_confirm_layout_post_text_a,
        "cFEPopupConfirm_LayoutPostText",
    ),
    (
        0x001c_75c8,
        popup_confirm_select_option_a,
        "cFEPopupConfirm_SelectOption",
    ),
    (
        0x001c_7620,
        popup_confirm_compute_background_scale_a,
        "cFEPopupConfirm_ComputeBackgroundScale",
    ),
    (
        0x001c_7738,
        popup_confirm_apply_background_scale_a,
        "cFEPopupConfirm_ApplyBackgroundScale",
    ),
    (
        0x001c_78c0,
        popup_confirm_position_background_a,
        "cFEPopupConfirm_PositionBackground",
    ),
    (
        0x001c_7be0,
        popup_confirm_get_centered_x_a,
        "cFEPopupConfirm_GetCenteredX",
    ),
    (
        0x001c_7c20,
        popup_confirm_layout_frame_a,
        "cFEPopupConfirm_LayoutFrame",
    ),
    (
        0x001c_8050,
        popup_confirm_set_text_from_desc_a,
        "cFEPopupConfirm_SetTextFromDesc",
    ),
    (
        0x001c_8258,
        popup_confirm_get_widget_text_a,
        "cFEPopupConfirm_GetWidgetText",
    ),
    (
        0x001c_84a8,
        popup_confirm_measure_line_a,
        "cFEPopupConfirm_MeasureLine",
    ),
    (
        0x001c_8568,
        popup_confirm_measure_line_w_a,
        "cFEPopupConfirm_MeasureLineW",
    ),
    (
        0x001c_8758,
        popup_confirm_layout_menu_a,
        "cFEPopupConfirm_LayoutMenu",
    ),
    (
        0x001c_88c8,
        popup_confirm_position_buttons_a,
        "cFEPopupConfirm_PositionButtons",
    ),
    (
        0x001c_8a38,
        popup_confirm_reset_layout_a,
        "cFEPopupConfirm_ResetLayout",
    ),
    (
        0x001c_9b28,
        popup_confirm_set_text_measured_a,
        "cFEPopupConfirm_SetTextMeasured",
    ),
    (
        0x001c_9b68,
        popup_confirm_accumulate_size_a,
        "cFEPopupConfirm_AccumulateSize",
    ),
    (
        0x001c_9b98,
        popup_confirm_open_confirm_popup_a,
        "cFEPopupConfirm_OpenConfirmPopup",
    ),
    (
        0x001c_9cd0,
        popup_confirm_adjust_draw_layer_a,
        "cFEPopupConfirm_AdjustDrawLayer",
    ),
    (
        0x001c_a0f0,
        popup_confirm_set_option_enabled_a,
        "cFEPopupConfirm_SetOptionEnabled",
    ),
    (
        0x001c_a150,
        popup_confirm_get_selection_a,
        "cFEPopupConfirm_GetSelection",
    ),
    (
        0x001c_a180,
        popup_confirm_on_widget_notify_a,
        "cFEPopupConfirm_OnWidgetNotify",
    ),
    (
        0x001c_a298,
        popup_confirm_on_widget_action_a,
        "cFEPopupConfirm_OnWidgetAction",
    ),
    (
        0x001c_a488,
        popup_confirm_hide_widget_a,
        "cFEPopupConfirm_HideWidget",
    ),
    (
        0x001c_a4c0,
        popup_confirm_show_widget_a,
        "cFEPopupConfirm_ShowWidget",
    ),
    (0x001c_a4f8, popup_confirm_v24_a, "cFEPopupConfirm_v24"),
    (
        0x001c_a528,
        popup_confirm_update_a,
        "cFEPopupConfirm_Update",
    ),
    (
        0x001c_a578,
        popup_confirm_render_a,
        "cFEPopupConfirm_Render",
    ),
    (
        0x001c_a598,
        popup_confirm_on_child_event_a,
        "cFEPopupConfirm_OnChildEvent",
    ),
    (
        0x001d_dbd0,
        popup_confirm_base_ctor_2_a,
        "cFEPopupConfirm_BaseCtor_2",
    ),
    (
        0x001d_de78,
        popup_confirm_ctor_2_a,
        "cFEPopupConfirm_ctor_2",
    ),
    (0x001d_deb8, popup_confirm_dtor_a, "cFEPopupConfirm_dtor"),
    (
        0x001c80e8,
        popup_confirm_desc_to_string_a,
        "cFEPopupConfirm_DescToString",
    ),
    (
        0x001c8320,
        popup_confirm_measure_desc_a,
        "cFEPopupConfirm_MeasureDesc",
    ),
    (
        0x001c8ef0,
        popup_confirm_measure_desc_box_a,
        "cFEPopupConfirm_MeasureDescBox",
    ),
    (
        0x001c93b0,
        popup_confirm_get_desc_line_wrap_size_a,
        "cFEPopupConfirm_GetDescLineWrapSize",
    ),
    (
        0x001c97e0,
        popup_confirm_set_wrapped_text_a,
        "cFEPopupConfirm_SetWrappedText",
    ),
    (
        0x001c_5c30,
        popup_confirm_transition_in_a,
        "cFEPopupConfirm_v07",
    ),
    (
        0x001c_6d30,
        popup_confirm_layout_text_entry_a,
        "cFEPopupConfirm_LayoutTextEntry",
    ),
    (
        0x001c_70f0,
        popup_confirm_resize_text_widgets_a,
        "cFEPopupConfirm_ResizeTextWidgets",
    ),
    (
        0x001c_7258,
        popup_confirm_layout_body_text_a,
        "cFEPopupConfirm_LayoutBodyText",
    ),
    (
        0x001c_7388,
        popup_confirm_layout_options_a,
        "cFEPopupConfirm_LayoutOptions",
    ),
    (
        0x001c_7eb0,
        popup_confirm_layout_text_entry_box_a,
        "cFEPopupConfirm_LayoutTextEntryBox",
    ),
    (
        0x001c_8628,
        popup_confirm_get_widget_size_a,
        "cFEPopupConfirm_GetWidgetSize",
    ),
    (
        0x001c_8678,
        popup_confirm_layout_title_a,
        "cFEPopupConfirm_LayoutTitle",
    ),
    (
        0x001c_8930,
        popup_confirm_set_widget_align_a,
        "cFEPopupConfirm_SetWidgetAlign",
    ),
    (
        0x001c_9038,
        popup_confirm_get_text_box_size_w_a,
        "cFEPopupConfirm_GetTextBoxSizeW",
    ),
    (
        0x001c_9210,
        popup_confirm_get_text_box_size_a,
        "cFEPopupConfirm_GetTextBoxSize",
    ),
    (
        0x001c_94b0,
        popup_confirm_get_message_line_wrap_size_w_a,
        "cFEPopupConfirm_GetMessageLineWrapSizeW",
    ),
    (
        0x001c_9648,
        popup_confirm_get_message_line_wrap_size_a,
        "cFEPopupConfirm_GetMessageLineWrapSize",
    ),
    (
        0x001c_9938,
        popup_confirm_word_wrap_w_a,
        "cFEPopupConfirm_WordWrapW",
    ),
    (
        0x001c_a6a0,
        popup_confirm_check_and_fix_text_entry_a,
        "cFEPopupConfirm_CheckAndFixTextEntry",
    ),
];

#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x001c_58e8,
        popup_confirm_base_ctor_a,
        "cFEPopupConfirm_BaseCtor",
    ),
    (
        0x001c_5a90,
        popup_confirm_base_dtor_a,
        "cFEPopupConfirm_BaseDtor",
    ),
    (0x001c_5af8, popup_confirm_v04_a, "cFEPopupConfirm_v04"),
    (0x001c_5b68, popup_confirm_v05_a, "cFEPopupConfirm_v05"),
    (0x001c_5b88, popup_confirm_v06_a, "cFEPopupConfirm_v06"),
    (
        0x001c_5c30,
        popup_confirm_transition_in_a,
        "cFEPopupConfirm_v07",
    ),
    (
        0x001c_5dd0,
        popup_confirm_transition_out_a,
        "cFEPopupConfirm_TransitionOut",
    ),
    (
        0x001c_5e58,
        popup_confirm_set_content_visible_a,
        "cFEPopupConfirm_SetContentVisible",
    ),
    (
        0x001c_5f20,
        popup_confirm_set_fade_a,
        "cFEPopupConfirm_SetFade",
    ),
    (
        0x001c_6230,
        popup_confirm_find_widgets_a,
        "cFEPopupConfirm_FindWidgets",
    ),
    (
        0x001c_66e8,
        popup_confirm_apply_background_style_a,
        "cFEPopupConfirm_ApplyBackgroundStyle",
    ),
    (
        0x001c_6b08,
        popup_confirm_apply_config_a,
        "cFEPopupConfirm_ApplyConfig",
    ),
    (
        0x001c_6d30,
        popup_confirm_layout_text_entry_a,
        "cFEPopupConfirm_LayoutTextEntry",
    ),
    (
        0x001c_7040,
        popup_confirm_layout_post_text_a,
        "cFEPopupConfirm_LayoutPostText",
    ),
    (
        0x001c_70f0,
        popup_confirm_resize_text_widgets_a,
        "cFEPopupConfirm_ResizeTextWidgets",
    ),
    (
        0x001c_7258,
        popup_confirm_layout_body_text_a,
        "cFEPopupConfirm_LayoutBodyText",
    ),
    (
        0x001c_7388,
        popup_confirm_layout_options_a,
        "cFEPopupConfirm_LayoutOptions",
    ),
    (
        0x001c_75c8,
        popup_confirm_select_option_a,
        "cFEPopupConfirm_SelectOption",
    ),
    (
        0x001c_7620,
        popup_confirm_compute_background_scale_a,
        "cFEPopupConfirm_ComputeBackgroundScale",
    ),
    (
        0x001c_7738,
        popup_confirm_apply_background_scale_a,
        "cFEPopupConfirm_ApplyBackgroundScale",
    ),
    (
        0x001c_78c0,
        popup_confirm_position_background_a,
        "cFEPopupConfirm_PositionBackground",
    ),
    (
        0x001c_7be0,
        popup_confirm_get_centered_x_a,
        "cFEPopupConfirm_GetCenteredX",
    ),
    (
        0x001c_7c20,
        popup_confirm_layout_frame_a,
        "cFEPopupConfirm_LayoutFrame",
    ),
    (
        0x001c_7eb0,
        popup_confirm_layout_text_entry_box_a,
        "cFEPopupConfirm_LayoutTextEntryBox",
    ),
    (
        0x001c_8050,
        popup_confirm_set_text_from_desc_a,
        "cFEPopupConfirm_SetTextFromDesc",
    ),
    (
        0x001c_80e8,
        popup_confirm_desc_to_string_a,
        "cFEPopupConfirm_DescToString",
    ),
    (
        0x001c_8258,
        popup_confirm_get_widget_text_a,
        "cFEPopupConfirm_GetWidgetText",
    ),
    (
        0x001c_8320,
        popup_confirm_measure_desc_a,
        "cFEPopupConfirm_MeasureDesc",
    ),
    (
        0x001c_84a8,
        popup_confirm_measure_line_a,
        "cFEPopupConfirm_MeasureLine",
    ),
    (
        0x001c_8568,
        popup_confirm_measure_line_w_a,
        "cFEPopupConfirm_MeasureLineW",
    ),
    (
        0x001c_8628,
        popup_confirm_get_widget_size_a,
        "cFEPopupConfirm_GetWidgetSize",
    ),
    (
        0x001c_8678,
        popup_confirm_layout_title_a,
        "cFEPopupConfirm_LayoutTitle",
    ),
    (
        0x001c_8758,
        popup_confirm_layout_menu_a,
        "cFEPopupConfirm_LayoutMenu",
    ),
    (
        0x001c_88c8,
        popup_confirm_position_buttons_a,
        "cFEPopupConfirm_PositionButtons",
    ),
    (
        0x001c_8930,
        popup_confirm_set_widget_align_a,
        "cFEPopupConfirm_SetWidgetAlign",
    ),
    (
        0x001c_8a38,
        popup_confirm_reset_layout_a,
        "cFEPopupConfirm_ResetLayout",
    ),
    (
        0x001c_8ef0,
        popup_confirm_measure_desc_box_a,
        "cFEPopupConfirm_MeasureDescBox",
    ),
    (
        0x001c_9038,
        popup_confirm_get_text_box_size_w_a,
        "cFEPopupConfirm_GetTextBoxSizeW",
    ),
    (
        0x001c_9210,
        popup_confirm_get_text_box_size_a,
        "cFEPopupConfirm_GetTextBoxSize",
    ),
    (
        0x001c_93b0,
        popup_confirm_get_desc_line_wrap_size_a,
        "cFEPopupConfirm_GetDescLineWrapSize",
    ),
    (
        0x001c_94b0,
        popup_confirm_get_message_line_wrap_size_w_a,
        "cFEPopupConfirm_GetMessageLineWrapSizeW",
    ),
    (
        0x001c_9648,
        popup_confirm_get_message_line_wrap_size_a,
        "cFEPopupConfirm_GetMessageLineWrapSize",
    ),
    (
        0x001c_97e0,
        popup_confirm_set_wrapped_text_a,
        "cFEPopupConfirm_SetWrappedText",
    ),
    (
        0x001c_9938,
        popup_confirm_word_wrap_w_a,
        "cFEPopupConfirm_WordWrapW",
    ),
    (
        0x001c_9b28,
        popup_confirm_set_text_measured_a,
        "cFEPopupConfirm_SetTextMeasured",
    ),
    (
        0x001c_9b68,
        popup_confirm_accumulate_size_a,
        "cFEPopupConfirm_AccumulateSize",
    ),
    (
        0x001c_9b98,
        popup_confirm_open_confirm_popup_a,
        "cFEPopupConfirm_OpenConfirmPopup",
    ),
    (
        0x001c_9cd0,
        popup_confirm_adjust_draw_layer_a,
        "cFEPopupConfirm_AdjustDrawLayer",
    ),
    (
        0x001c_a0f0,
        popup_confirm_set_option_enabled_a,
        "cFEPopupConfirm_SetOptionEnabled",
    ),
    (
        0x001c_a150,
        popup_confirm_get_selection_a,
        "cFEPopupConfirm_GetSelection",
    ),
    (
        0x001c_a180,
        popup_confirm_on_widget_notify_a,
        "cFEPopupConfirm_OnWidgetNotify",
    ),
    (
        0x001c_a298,
        popup_confirm_on_widget_action_a,
        "cFEPopupConfirm_OnWidgetAction",
    ),
    (
        0x001c_a488,
        popup_confirm_hide_widget_a,
        "cFEPopupConfirm_HideWidget",
    ),
    (
        0x001c_a4c0,
        popup_confirm_show_widget_a,
        "cFEPopupConfirm_ShowWidget",
    ),
    (0x001c_a4f8, popup_confirm_v24_a, "cFEPopupConfirm_v24"),
    (
        0x001c_a528,
        popup_confirm_update_a,
        "cFEPopupConfirm_Update",
    ),
    (
        0x001c_a578,
        popup_confirm_render_a,
        "cFEPopupConfirm_Render",
    ),
    (
        0x001c_a598,
        popup_confirm_on_child_event_a,
        "cFEPopupConfirm_OnChildEvent",
    ),
    (
        0x001c_a6a0,
        popup_confirm_check_and_fix_text_entry_a,
        "cFEPopupConfirm_CheckAndFixTextEntry",
    ),
    (
        0x001d_dbd0,
        popup_confirm_base_ctor_2_a,
        "cFEPopupConfirm_BaseCtor_2",
    ),
    (
        0x001d_de78,
        popup_confirm_ctor_2_a,
        "cFEPopupConfirm_ctor_2",
    ),
    (0x001d_deb8, popup_confirm_dtor_a, "cFEPopupConfirm_dtor"),
];

// ---- n16 candidates and tests (generated) ----

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    // Fixture map (this unit's assigned range 0x0120_0000.., gate 0x0120_f000). Every callee is
    // a gated fake: static callees through their override slot, virtual ones through the
    // vtables at `WVT` (widgets, group 1), `TVT` (the popup itself, group 2), `OWNER_VT`
    // (group 3) and `STRTABLE` (the locale strings, group 4), whose entries point at addresses
    // below the first translated function and land in the `miss` hook.
    const BASE: u32 = 0x0120_0000;
    const GATE: u32 = 0x0120_f000;
    const MAGIC: u32 = 0x4e31_3601;
    const CTRL: u32 = BASE + 0x1_0000;
    const CALL_COUNT: u32 = CTRL;
    const ENTRY_WORD: u32 = CTRL + 4;
    const UNWIND_AT: u32 = CTRL + 8;
    const SALT: u32 = CTRL + 0xc;
    const RESULT: u32 = CTRL + 0x10;
    const POOL_NEXT: u32 = CTRL + 0x14;
    const MEASURES: u32 = CTRL + 0x18;
    const JOURNAL: u32 = CTRL + 0x1000;
    const MAX_CALLS: u32 = 320;
    const THIS: u32 = BASE + 0x2_0000;
    const POPUP2: u32 = BASE + 0x2_0800;
    const KB: u32 = BASE + 0x2_1000;
    const CFG: u32 = BASE + 0x2_2000;
    const MENU: u32 = BASE + 0x2_2200;
    const OWNER: u32 = BASE + 0x2_2400;
    const OWNER_VT: u32 = BASE + 0x2_2600;
    const ENGINE: u32 = BASE + 0x2_2800;
    const SCREEN: u32 = BASE + 0x2_2a00;
    const ROOT: u32 = BASE + 0x2_2c00;
    const HOLDER: u32 = BASE + 0x2_2e00;
    const FONT: u32 = BASE + 0x2_3000;
    const DESCS: u32 = BASE + 0x2_3200;
    const OPTREC: u32 = BASE + 0x2_3300;
    const STRINGS: u32 = BASE + 0x2_3400;
    const WSTRINGS: u32 = BASE + 0x2_3600;
    const BXSTR: u32 = BASE + 0x2_3a00;
    const STR_OWNER: u32 = BASE + 0x2_3b00;
    const MANAGER: u32 = BASE + 0x2_3c00;
    const STRTABLE: u32 = BASE + 0x2_3d00;
    const TVT: u32 = BASE + 0x2_3e00;
    const WVT: u32 = BASE + 0x2_4000;
    const WID: u32 = BASE + 0x2_5000;
    const SCRATCH: u32 = BASE + 0x2_8000;
    const POOL: u32 = BASE + 0x3_0000;
    const WIDGETS: u32 = 24;

    /// Floats the fixtures use: zeros, units, the layout constants, a denormal.
    const FLOATS: [u32; 16] = [
        0x0000_0000,
        0x8000_0000,
        0x3f80_0000,
        0x3f00_0000,
        0x40a0_0000,
        0x4120_0000,
        0x4170_0000,
        0x41a0_0000,
        0x42c8_0000,
        0x4396_0000,
        0x43ec_0000,
        0x4420_0000,
        0xc060_0000,
        0x3a83_126f,
        0x0000_0001,
        0x40f0_0000,
    ];

    enum Mode {
        Fake,
        Real,
        Fold,
    }

    /// Callees the typed side folded into owned cores (`*_value`): the old body runs the real
    /// generated callee for them, so both sides make the same calls below it.
    const REAL_CALLEES: [(u32, &[u32]); 7] = [
        (
            0x001c_6d30,
            &[GET_WIDGET_SIZE, MEASURE_DESC, ACCUMULATE_SIZE],
        ),
        (
            0x001c_7258,
            &[
                GET_DESC_LINE_WRAP_SIZE,
                GET_MESSAGE_LINE_WRAP_SIZE,
                GET_MESSAGE_LINE_WRAP_SIZE_W,
            ],
        ),
        (
            0x001c_7388,
            &[GET_WIDGET_SIZE, MEASURE_DESC, ACCUMULATE_SIZE],
        ),
        (0x001c_8678, &[MEASURE_DESC, ACCUMULATE_SIZE]),
        (0x001c_9038, &[MEASURE_LINE_W, ACCUMULATE_SIZE]),
        (0x001c_9210, &[MEASURE_LINE, ACCUMULATE_SIZE]),
        (
            0x001c_93b0,
            &[GET_MESSAGE_LINE_WRAP_SIZE, GET_MESSAGE_LINE_WRAP_SIZE_W],
        ),
    ];

    /// Entries whose typed side measures text with the owned `Font_MeasureText[W]` cores.
    const FOLDED_MEASURE: [u32; 9] = [
        0x001c_6d30,
        0x001c_7388,
        0x001c_8320,
        0x001c_84a8,
        0x001c_8568,
        0x001c_8678,
        0x001c_9038,
        0x001c_9210,
        0x001c_a6a0,
    ];

    fn callee_mode(c: &mut Cpu, target: u32) -> Mode {
        let entry = c.bus.read32(ENTRY_WORD);
        if (target == MEASURE_ASCII || target == MEASURE_WIDE) && FOLDED_MEASURE.contains(&entry) {
            return Mode::Fold;
        }
        let real = REAL_CALLEES
            .iter()
            .any(|(e, targets)| *e == entry && targets.contains(&target));
        if real { Mode::Real } else { Mode::Fake }
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    match callee_mode(c, $address) {
                        // The old body's callee runs as the real generated body (its own
                        // callees stay fakes, as the typed core's calls do); the call into it
                        // is not part of the comparison, the typed side having folded it.
                        Mode::Real => {
                            let _ = ssx3_ee_rt::prof::trace::pop_last();
                            return $old(c);
                        }
                        // `Font_MeasureText[W]`: a leaf the typed side runs as an owned core.
                        Mode::Fold => return fakes::fold(c, $old),
                        Mode::Fake => {}
                    }
                    fake(c, $address);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);)*
            }
        };
    }

    gated_fakes!(
        (
            fake_001c55f8,
            ssx3_ee::s03::OVERRIDE_001C55F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_55f8
        ),
        (
            fake_001c5750,
            ssx3_ee::s03::OVERRIDE_001C5750,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5750
        ),
        (
            fake_001c57c0,
            ssx3_ee::s03::OVERRIDE_001C57C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_57c0
        ),
        (
            fake_001c5800,
            ssx3_ee::s03::OVERRIDE_001C5800,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5800
        ),
        (
            fake_001c58d0,
            ssx3_ee::s03::OVERRIDE_001C58D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_58d0
        ),
        (
            fake_001c58e8,
            ssx3_ee::s03::OVERRIDE_001C58E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_58e8
        ),
        (
            fake_001c5f20,
            ssx3_ee::s03::OVERRIDE_001C5F20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5f20
        ),
        (
            fake_001c6230,
            ssx3_ee::s03::OVERRIDE_001C6230,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_6230
        ),
        (
            fake_001c66e8,
            ssx3_ee::s03::OVERRIDE_001C66E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_66e8
        ),
        (
            fake_001c6b08,
            ssx3_ee::s03::OVERRIDE_001C6B08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_6b08
        ),
        (
            fake_001c6d30,
            ssx3_ee::s03::OVERRIDE_001C6D30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_6d30
        ),
        (
            fake_001c7040,
            ssx3_ee::s03::OVERRIDE_001C7040,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_7040
        ),
        (
            fake_001c70f0,
            ssx3_ee::s03::OVERRIDE_001C70F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_70f0
        ),
        (
            fake_001c7258,
            ssx3_ee::s03::OVERRIDE_001C7258,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_7258
        ),
        (
            fake_001c7388,
            ssx3_ee::s03::OVERRIDE_001C7388,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_7388
        ),
        (
            fake_001c75c8,
            ssx3_ee::s03::OVERRIDE_001C75C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_75c8
        ),
        (
            fake_001c7620,
            ssx3_ee::s03::OVERRIDE_001C7620,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_7620
        ),
        (
            fake_001c7738,
            ssx3_ee::s03::OVERRIDE_001C7738,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_7738
        ),
        (
            fake_001c78c0,
            ssx3_ee::s03::OVERRIDE_001C78C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_78c0
        ),
        (
            fake_001c7be0,
            ssx3_ee::s03::OVERRIDE_001C7BE0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_7be0
        ),
        (
            fake_001c7c20,
            ssx3_ee::s03::OVERRIDE_001C7C20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_7c20
        ),
        (
            fake_001c7eb0,
            ssx3_ee::s03::OVERRIDE_001C7EB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_7eb0
        ),
        (
            fake_001c8050,
            ssx3_ee::s03::OVERRIDE_001C8050,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_8050
        ),
        (
            fake_001c80e8,
            ssx3_ee::s03::OVERRIDE_001C80E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_80e8
        ),
        (
            fake_001c8258,
            ssx3_ee::s03::OVERRIDE_001C8258,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_8258
        ),
        (
            fake_001c8320,
            ssx3_ee::s03::OVERRIDE_001C8320,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_8320
        ),
        (
            fake_001c84a8,
            ssx3_ee::s03::OVERRIDE_001C84A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_84a8
        ),
        (
            fake_001c8568,
            ssx3_ee::s03::OVERRIDE_001C8568,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_8568
        ),
        (
            fake_001c8628,
            ssx3_ee::s03::OVERRIDE_001C8628,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_8628
        ),
        (
            fake_001c8678,
            ssx3_ee::s03::OVERRIDE_001C8678,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_8678
        ),
        (
            fake_001c8758,
            ssx3_ee::s03::OVERRIDE_001C8758,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_8758
        ),
        (
            fake_001c88c8,
            ssx3_ee::s03::OVERRIDE_001C88C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_88c8
        ),
        (
            fake_001c8930,
            ssx3_ee::s03::OVERRIDE_001C8930,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_8930
        ),
        (
            fake_001c9038,
            ssx3_ee::s03::OVERRIDE_001C9038,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_9038
        ),
        (
            fake_001c9210,
            ssx3_ee::s03::OVERRIDE_001C9210,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_9210
        ),
        (
            fake_001c93b0,
            ssx3_ee::s03::OVERRIDE_001C93B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_93b0
        ),
        (
            fake_001c94b0,
            ssx3_ee::s03::OVERRIDE_001C94B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_94b0
        ),
        (
            fake_001c9648,
            ssx3_ee::s03::OVERRIDE_001C9648,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_9648
        ),
        (
            fake_001c97e0,
            ssx3_ee::s03::OVERRIDE_001C97E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_97e0
        ),
        (
            fake_001c9938,
            ssx3_ee::s03::OVERRIDE_001C9938,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_9938
        ),
        (
            fake_001c9b28,
            ssx3_ee::s03::OVERRIDE_001C9B28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_9b28
        ),
        (
            fake_001c9b68,
            ssx3_ee::s03::OVERRIDE_001C9B68,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_9b68
        ),
        (
            fake_001c9b98,
            ssx3_ee::s03::OVERRIDE_001C9B98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_9b98
        ),
        (
            fake_001c9cd0,
            ssx3_ee::s03::OVERRIDE_001C9CD0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_9cd0
        ),
        (
            fake_001ca488,
            ssx3_ee::s03::OVERRIDE_001CA488,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_a488
        ),
        (
            fake_001ca4c0,
            ssx3_ee::s03::OVERRIDE_001CA4C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_a4c0
        ),
        (
            fake_001ca6a0,
            ssx3_ee::s03::OVERRIDE_001CA6A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_a6a0
        ),
        (
            fake_001cb030,
            ssx3_ee::s04::OVERRIDE_001CB030,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_b030
        ),
        (
            fake_001cb418,
            ssx3_ee::s04::OVERRIDE_001CB418,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_b418
        ),
        (
            fake_001ccf00,
            ssx3_ee::s04::OVERRIDE_001CCF00,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_cf00
        ),
        (
            fake_001cd088,
            ssx3_ee::s04::OVERRIDE_001CD088,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_d088
        ),
        (
            fake_002c2580,
            ssx3_ee::s08::OVERRIDE_002C2580,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_2580
        ),
        (
            fake_00317670,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7670
        ),
        (
            fake_00317d70,
            ssx3_ee::s10::OVERRIDE_00317D70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7d70
        ),
        (
            fake_00317e30,
            ssx3_ee::s10::OVERRIDE_00317E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e30
        ),
        (
            fake_00317e98,
            ssx3_ee::s10::OVERRIDE_00317E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e98
        ),
        (
            fake_00318260,
            ssx3_ee::s10::OVERRIDE_00318260,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8260
        ),
        (
            fake_003184e8,
            ssx3_ee::s10::OVERRIDE_003184E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_84e8
        ),
        (
            fake_00391fb0,
            ssx3_ee::s12::OVERRIDE_00391FB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_1fb0
        ),
        (
            fake_003921f0,
            ssx3_ee::s12::OVERRIDE_003921F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_21f0
        ),
        (
            fake_00392ba8,
            ssx3_ee::s13::OVERRIDE_00392BA8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_2ba8
        ),
        (
            fake_00392c60,
            ssx3_ee::s13::OVERRIDE_00392C60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_2c60
        ),
        (
            fake_00397870,
            ssx3_ee::s13::OVERRIDE_00397870,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7870
        ),
        (
            fake_00397cc0,
            ssx3_ee::s13::OVERRIDE_00397CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7cc0
        ),
        (
            fake_0039b960,
            ssx3_ee::s13::OVERRIDE_0039B960,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_b960
        ),
        (
            fake_0039c778,
            ssx3_ee::s13::OVERRIDE_0039C778,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_c778
        ),
        (
            fake_0039c870,
            ssx3_ee::s13::OVERRIDE_0039C870,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_c870
        ),
        (
            fake_0039d860,
            ssx3_ee::s13::OVERRIDE_0039D860,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_d860
        ),
        (
            fake_0039e318,
            ssx3_ee::s13::OVERRIDE_0039E318,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e318
        ),
        (
            fake_0039e390,
            ssx3_ee::s13::OVERRIDE_0039E390,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e390
        ),
        (
            fake_0039e4a0,
            ssx3_ee::s13::OVERRIDE_0039E4A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e4a0
        ),
        (
            fake_0039e510,
            ssx3_ee::s13::OVERRIDE_0039E510,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e510
        ),
        (
            fake_0039e6b8,
            ssx3_ee::s13::OVERRIDE_0039E6B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e6b8
        ),
        (
            fake_0039f190,
            ssx3_ee::s13::OVERRIDE_0039F190,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f190
        ),
        (
            fake_0039f290,
            ssx3_ee::s13::OVERRIDE_0039F290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f290
        ),
        (
            fake_003a04f0,
            ssx3_ee::s13::OVERRIDE_003A04F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_04f0
        ),
        (
            fake_003a0c00,
            ssx3_ee::s13::OVERRIDE_003A0C00,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c00
        ),
        (
            fake_003a0c28,
            ssx3_ee::s13::OVERRIDE_003A0C28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c28
        ),
        (
            fake_003a0c50,
            ssx3_ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c50
        ),
        (
            fake_003a0e90,
            ssx3_ee::s13::OVERRIDE_003A0E90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0e90
        ),
        (
            fake_003a1000,
            ssx3_ee::s13::OVERRIDE_003A1000,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_1000
        ),
        (
            fake_003dbca0,
            ssx3_ee::s14::OVERRIDE_003DBCA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_bca0
        ),
        (
            fake_003dbe20,
            ssx3_ee::s14::OVERRIDE_003DBE20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_be20
        ),
        (
            fake_00411f70,
            ssx3_ee::s15::OVERRIDE_00411F70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_1f70
        ),
        (
            fake_00411fd8,
            ssx3_ee::s15::OVERRIDE_00411FD8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_1fd8
        ),
        (
            fake_004127a8,
            ssx3_ee::s15::OVERRIDE_004127A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_27a8
        ),
        (
            fake_00413af8,
            ssx3_ee::s15::OVERRIDE_00413AF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_3af8
        ),
        (
            fake_00416210,
            ssx3_ee::s15::OVERRIDE_00416210,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_6210
        ),
        (
            fake_004162d0,
            ssx3_ee::s15::OVERRIDE_004162D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_62d0
        ),
        (
            fake_004166f4,
            ssx3_ee::s15::OVERRIDE_004166F4,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_66f4
        ),
        (
            fake_00416810,
            ssx3_ee::s15::OVERRIDE_00416810,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_6810
        ),
        (
            fake_00417828,
            ssx3_ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_7828
        ),
    );

    /// The address of slot `slot` of a vtable group's fake methods.
    fn slot_fake(group: u32, slot: u32) -> u32 {
        fakes::FAKE + 0x1000 * group + slot
    }

    fn hash_of(name: u32) -> u64 {
        sx((fakes::mix(u64::from(name) ^ 0x5a5a) as u32 & 0x7fff_ffff) | 1)
    }

    fn wide(address: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => u64::from(address),
            1 => 0x1234_5678_0000_0000 | u64::from(address),
            _ => 0xffff_ffff_0000_0000 | u64::from(address),
        }
    }

    fn word(r: &mut difftest::Rng) -> u32 {
        match r.next_u32() % 8 {
            0 | 1 => 0,
            2 => 1,
            3 => 2,
            4 => 3,
            5 | 6 => SCRATCH + (r.next_u32() & 0x1ff0),
            _ => r.next_u32() & 0xff,
        }
    }

    fn float(r: &mut difftest::Rng) -> u32 {
        FLOATS[(r.next_u32() % 16) as usize]
    }

    fn pick(r: &mut difftest::Rng, list: &[u32]) -> u32 {
        list[(r.next_u32() as usize) % list.len()]
    }

    fn widget_for(field: u32) -> u32 {
        WID + 0x200 * ((field - 0x48) / 4)
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    fn miss_jump(c: &mut Cpu, pc: u32, _start: u32, _end: u32) {
        fake(c, pc);
    }

    fn string_length(c: &mut Cpu, address: u32, unit: u32) -> u64 {
        let mut n = 0;
        while n < 64 {
            let v = if unit == 1 {
                u32::from(c.bus.read8(address + n))
            } else {
                u32::from(c.bus.read16(address + 2 * n))
            };
            if v == 0 {
                break;
            }
            n += 1;
        }
        u64::from(n)
    }

    fn stacky(value: u64) -> bool {
        (difftest::SP.wrapping_sub(0x4000)..difftest::SP).contains(&(value as u32))
    }

    /// `sprintf(buffer, format, value)` for the `%d` and `%08x` templates of the old bodies.
    fn format_text(c: &mut Cpu, format: u32, value: u32) -> Vec<u8> {
        let mut template = Vec::new();
        while template.len() < 64 {
            let byte = c.bus.read8(format + template.len() as u32);
            if byte == 0 {
                break;
            }
            template.push(byte);
        }
        let (mut out, mut i) = (Vec::new(), 0);
        while i < template.len() {
            if template[i] != b'%' {
                out.push(template[i]);
                i += 1;
                continue;
            }
            i += 1;
            let zero = template.get(i) == Some(&b'0');
            if zero {
                i += 1;
            }
            let mut width = 0;
            while template.get(i).is_some_and(|d| d.is_ascii_digit()) {
                width = width * 10 + usize::from(template[i] - b'0');
                i += 1;
            }
            let conversion = template[i];
            i += 1;
            let text = match conversion {
                b'd' => format!("{}", value as i32),
                _ => format!("{value:x}"),
            };
            let pad = width.saturating_sub(text.len());
            out.extend(std::iter::repeat(if zero { b'0' } else { b' ' }).take(pad));
            out.extend(text.bytes());
        }
        out
    }

    /// `FindWidgets`' private `Option%d` text: the old body formats it into a stack buffer and
    /// hashes it; the typed side hashes an owned string. The two calls are dropped from the
    /// oracle's log (`find_map`) and neither is counted or journalled.
    fn private_text(c: &mut Cpu, target: u32) {
        let buffer = c.g[A0][0];
        let result = if target == SPRINTF {
            let (format, value) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
            let mut text = format_text(c, format, value);
            let length = text.len() as u64;
            text.push(0);
            for (i, byte) in text.into_iter().enumerate() {
                c.bus.write8((buffer as u32).wrapping_add(i as u32), byte);
            }
            length
        } else {
            sx(crate::ui_boundaries::str_hash(c, buffer as u32))
        };
        fakes::fake_call(c, target);
        c.g[V0][0] = result;
    }

    /// Entries whose old body formats (and hashes) private text on its own stack: the typed
    /// side formats natively (`FindWidgets`' `Option%d`; the `String %08x` text of a missing
    /// locale string in the description functions, lent to one callee).
    const PRIVATE_TEXT_ENTRIES: [u32; 10] = [
        0x001c_6230,
        0x001c_80e8,
        0x001c_8320,
        0x001c_8ef0,
        0x001c_93b0,
        0x001c_97e0,
        // Their old bodies run the real description measurers, which format the text privately.
        0x001c_6d30,
        0x001c_7258,
        0x001c_7388,
        0x001c_8678,
    ];

    fn find_map(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        let target = record[0] as u32;
        if (target == SPRINTF || target == STR_HASH) && stacky(record[1]) {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    /// The inputs a callee consumes through a pointer are journalled (the oracle compares the
    /// journal in RAM): the vectors, sizes and colours the typed side builds as scratch.
    fn journal(c: &mut Cpu, target: u32, record: u32, a: [u64; 4]) {
        let words = |c: &mut Cpu, slot: u32, address: u64, count: u32| {
            for i in 0..count {
                let value = c.bus.read32((address as u32).wrapping_add(4 * i));
                c.bus.write32(record + 8 + 0x10 * slot + 4 * i, value);
            }
        };
        match target {
            // The step path of `v07` passes a vector whose z the old body never wrote (a stale
            // stack word): `ApplyBackgroundScale` is journalled by x and y only.
            APPLY_BACKGROUND_SCALE => words(c, 0, a[1], 2),
            COMPUTE_BACKGROUND_SCALE | POSITION_BACKGROUND | RESIZE_TEXT_WIDGETS => {
                words(c, 0, a[1], 3)
            }
            ACCUMULATE_SIZE => words(c, 0, a[2].wrapping_add(8), 2),
            KEYBOARD_NEW => {
                let t0 = c.g[T0][0];
                c.bus.write64(record + 8, t0);
            }
            t if t == slot_fake(1, SLOT_SET_COLOUR) => words(c, 0, a[1], 4),
            t if t == slot_fake(1, SLOT_SET_SIZE) => words(c, 0, a[1], 2),
            // The `String %08x` text of a missing locale string, lent on scratch below `sp`:
            // its bytes (at most 15 and the NUL, then zeros) are what the callee consumes.
            BX_STRING_CTOR4
            | MEASURE_ASCII
            | GET_TEXT_BOX_SIZE
            | GET_MESSAGE_LINE_WRAP_SIZE
            | SET_TEXT_MEASURED => {
                let pointer = match target {
                    BX_STRING_CTOR4 | MEASURE_ASCII => a[1],
                    _ => a[2],
                };
                if stacky(pointer) && PRIVATE_TEXT_ENTRIES[1..].contains(&c.bus.read32(ENTRY_WORD))
                {
                    words(c, 0, pointer, 4);
                }
            }
            _ => {}
        }
    }

    fn pool_alloc(c: &mut Cpu) -> u64 {
        let next = c.bus.read32(POOL_NEXT);
        c.bus.write32(POOL_NEXT, next + 1);
        sx(POOL + 0x400 * (next % 16))
    }

    fn string_pointer(h: u64, ascii: bool) -> u64 {
        if h % 3 == 0 {
            0
        } else if ascii {
            sx(STRINGS + 0x80 * ((h / 3 % 4) as u32))
        } else {
            sx(WSTRINGS + 0x100 * ((h / 3 % 4) as u32))
        }
    }

    fn answer(c: &mut Cpu, target: u32, h: u64, a: [u64; 4]) -> u64 {
        let generic = [0u64, 1, 2, 3, u64::MAX, 0x14, 0x1_0000_0001, 0x100];
        match target {
            STR_HASH => hash_of(a[0] as u32),
            UI_ADD_SCREEN => {
                if h % 3 == 0 {
                    0
                } else {
                    sx(SCREEN)
                }
            }
            UI_FRAME_BY_LABEL => [0xffff, 1, 2, 7, 25][(h % 5) as usize],
            UI_OBJECT_BY_HASH => {
                if h % 5 == 0 {
                    0
                } else {
                    sx(WID + 0x200 * ((h / 5 % u64::from(WIDGETS)) as u32))
                }
            }
            CHILD_LIST_GET => sx(WID + 0x200 * ((h % u64::from(WIDGETS)) as u32)),
            ALLOC | NEW_ARRAY => {
                if h % 11 == 0 {
                    0
                } else {
                    pool_alloc(c)
                }
            }
            BASE_CTOR => sx(POPUP2),
            KEYBOARD_NEW => sx(KB),
            CFG_GET_OPTION_CONFIRM => sx(OPTREC + 12 * ((h % 8) as u32)),
            CFG_GET_OPTION => sx(DESCS + 8 * ((h % 8) as u32)),
            GET_FONT => {
                // The folded measurers walk the real glyph tables of `font_fixture`: a missing
                // font would make them read the glyph table of address 0 (low RAM words), a
                // search that need not end, and the cut loop of `CheckAndFixTextEntry` never
                // fits.
                let measured = FOLDED_MEASURE.contains(&c.bus.read32(ENTRY_WORD));
                if h % 9 == 0 && !measured { 0 } else { sx(FONT) }
            }
            TEXT_GET_ASCII => string_pointer(h, true),
            TEXT_GET_WIDE => string_pointer(h, false),
            STR_LENGTH => string_length(c, a[0] as u32, 1),
            USTR_LENGTH => string_length(c, a[0] as u32, 2),
            t if t == slot_fake(4, STRINGS_SLOT_GET) => string_pointer(h, false),
            _ => generic[(h % 8) as usize],
        }
    }

    fn effects(c: &mut Cpu, target: u32, n: u32, h: u64, a: [u64; 4]) {
        let fl = |k: u64| FLOATS[(k % 16) as usize];
        match target {
            STR_COPY => {
                for i in 0..0x80u32 {
                    let byte = c.bus.read8((a[1] as u32).wrapping_add(i));
                    c.bus.write8((a[0] as u32).wrapping_add(i), byte);
                    if byte == 0 {
                        break;
                    }
                }
            }
            WIDE_COPY => {
                for i in 0..0x80u32 {
                    let unit = c.bus.read16((a[1] as u32).wrapping_add(2 * i));
                    c.bus.write16((a[0] as u32).wrapping_add(2 * i), unit);
                    if unit == 0 {
                        break;
                    }
                }
            }
            GET_WIDGET_SIZE | MEASURE_DESC | MEASURE_LINE | MEASURE_LINE_W | MEASURE_ASCII
            | MEASURE_WIDE => {
                let out = match target {
                    GET_WIDGET_SIZE | MEASURE_ASCII | MEASURE_WIDE => a[2],
                    _ => a[3],
                } as u32;
                let entry = c.bus.read32(ENTRY_WORD);
                let (width, height) = if entry == 0x001c_a6a0 {
                    // `CheckAndFixTextEntry` shrinks the string until it fits: the measured width
                    // falls with every measure, the dots are narrow.
                    let measured = c.bus.read32(MEASURES);
                    c.bus.write32(MEASURES, measured + 1);
                    let start = if c.bus.read32(SALT) & 1 == 1 {
                        900.0f32
                    } else {
                        10.0
                    };
                    let width = if measured == 0 {
                        3.0
                    } else {
                        (start - 150.0 * (measured - 1) as f32).max(0.0)
                    };
                    (width.to_bits(), 4.0f32.to_bits())
                } else {
                    (fl(h >> 8), fl(h >> 16))
                };
                c.bus.write32(out + 8, width);
                c.bus.write32(out + 12, height);
            }
            GET_DESC_LINE_WRAP_SIZE => {
                let out = a[2] as u32;
                c.bus.write32(out, fl(h >> 8));
            }
            SPRINTF => {
                let (format, value) = (a[1] as u32, a[2] as u32);
                let mut text = format_text(c, format, value);
                text.push(0);
                for (i, byte) in text.into_iter().enumerate() {
                    c.bus.write8((a[0] as u32).wrapping_add(i as u32), byte);
                }
            }
            GLYPH_WIDTH | GLYPH_WIDTH_W | DOUBLE_TO_FLOAT | GET_CENTERED_X => c.f[0] = fl(h >> 8),
            t if t == slot_fake(1, SLOT_GET_SIZE) => {
                let out = a[1] as u32;
                let entry = c.bus.read32(ENTRY_WORD);
                let first = if entry == 0x001c_a6a0 {
                    // 640 (the text fits) or 40 (the entry text is cut and dotted): the measured
                    // widths come from the real fonts of `font_fixture`.
                    if c.bus.read32(SALT) & 1 == 1 {
                        0x4220_0000
                    } else {
                        0x4420_0000
                    }
                } else {
                    fl(h >> 8)
                };
                c.bus.write32(out, first);
                c.bus.write32(out + 4, fl(h >> 16));
            }
            _ => {
                let _ = n;
            }
        }
    }

    // A callee: record it (whole supplied ABI values through the oracle's log, the words behind
    // pointer arguments and the consumed `t0` in the RAM journal), answer from the scripted
    // table, clobber the caller-saved registers, and optionally unwind.
    fn fake(c: &mut Cpu, target: u32) {
        if PRIVATE_TEXT_ENTRIES.contains(&c.bus.read32(ENTRY_WORD))
            && (target == SPRINTF || target == STR_HASH)
            && stacky(c.g[A0][0])
        {
            return private_text(c, target);
        }
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded popup fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let salt = u64::from(c.bus.read32(SALT));
        let h = fakes::mix(salt << 32 ^ u64::from(n) << 8 ^ u64::from(target));
        let a = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let record = JOURNAL + n * 0x40;
        c.bus.write32(record, target);
        journal(c, target, record, a);
        fakes::fake_call(c, target);
        let value = answer(c, target, h, a);
        effects(c, target, n, h, a);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(u64::from(target) << 32 ^ u64::from(n) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(u64::from(target) ^ u64::from(n)) as u32;
        c.f[13] = fakes::mix(u64::from(target) ^ u64::from(n) ^ 0x1234) as u32;
        c.g[V0][0] = value;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn vtable(c: &mut Cpu, r: &mut difftest::Rng, base: u32, group: u32) {
        for slot in (0..0x100u32).step_by(8) {
            let delta = [0i16, 4, -4, 8][(r.next_u32() % 4) as usize];
            c.bus.write16(base + slot, delta as u16);
            c.bus.write32(base + slot + 4, slot_fake(group, slot));
        }
    }

    /// The widget fields an entry null-checks (some seeds clear one).
    fn guarded(entry: u32) -> &'static [u32] {
        const ALL: [u32; 23] = [
            0x48, 0x4c, 0x50, 0x54, 0x58, 0x5c, 0x60, 0x64, 0x68, 0x6c, 0x70, 0x74, 0x78, 0x7c,
            0x80, 0x84, 0x88, 0x8c, 0x90, 0x94, 0x98, 0x9c, 0xa0,
        ];
        match entry {
            0x001c_5b88 => &[0x6c],
            0x001c_5e58 | 0x001c_5f20 => {
                &[0x70, 0x74, 0x78, 0x7c, 0x88, 0x90, 0x94, 0x98, 0x9c, 0xa0]
            }
            0x001c_66e8 => &[0x74, 0x78, 0x7c, 0x80],
            0x001c_7040 => &[0x78],
            0x001c_70f0 => &[0x74, 0x78, 0x7c],
            0x001c_7258 => &[0x74],
            0x001c_7388 => &[0x90, 0x94, 0x98, 0x9c, 0xa0],
            0x001c_7738 | 0x001c_78c0 => &[0x48, 0x4c, 0x50, 0x54, 0x58, 0x5c, 0x60, 0x68],
            0x001c_7c20 => &[0x6c, 0x70, 0x74, 0x78, 0x7c],
            0x001c_7eb0 => &[0x8c],
            0x001c_8678 => &[0x7c],
            0x001c_8758 => &[0x6c, 0x94, 0x98, 0x9c, 0xa0],
            0x001c_88c8 => &[0x70],
            0x001c_8a38 | 0x001c_9cd0 => &ALL,
            0x001c_8ef0 | 0x001c_93b0 | 0x001c_97e0 => &[0x74, 0x78],
            0x001c_a0f0 => &[0x90, 0x94, 0x98, 0x9c, 0xa0],
            0x001c_a150 => &[0x6c],
            0x001c_a298 => &[0x80, 0x84],
            0x001c_6d30 => &[0x80, 0x84, 0x88, 0x8c],
            _ => &[],
        }
    }

    fn describe(c: &mut Cpu, r: &mut difftest::Rng, address: u32) {
        let kind = pick(r, &[0, 1, 2, 3, 1, 2, 3, 4, 0xffff_ffff]);
        c.bus.write32(address, kind);
        let payload = match kind {
            1 => WSTRINGS + 0x100 * (r.next_u32() % 4),
            2 => STRINGS + 0x80 * (r.next_u32() % 4),
            3 => 0x100 + (r.next_u32() & 0xf),
            _ => word(r),
        };
        c.bus.write32(address + 4, payload);
    }

    fn objects(c: &mut Cpu, r: &mut difftest::Rng, seed: u32, entry: u32) {
        let gp = difftest::GAME_GP;
        let break_char = [0x5cu8, 0x7c, 0xfe][(seed % 3) as usize];
        c.bus.write8(gp.wrapping_sub(0x14b8), break_char);
        let default_name = r.next_u32();
        c.bus.write32(gp + 0xda0, default_name);
        c.bus.write32(gp.wrapping_sub(0x848), STR_OWNER);
        c.bus.write32(STR_OWNER + STRINGS_MANAGER, MANAGER);
        c.bus.write32(MANAGER + STRINGS_VTABLE, STRTABLE);
        vtable(c, r, STRTABLE, 4);
        vtable(c, r, WVT, 1);
        vtable(c, r, TVT, 2);
        vtable(c, r, OWNER_VT, 3);
        let alphabet = [b'a', b'b', b' ', b'\\', b'\r', b'x', b' ', b'\\'];
        let wide_alphabet = [
            0x61u16,
            0x20,
            0x0d,
            u16::from(break_char),
            u16::from(break_char),
            0x62,
        ];
        for k in 0..4u32 {
            let length = r.next_u32() % 20;
            for i in 0..length {
                let byte = alphabet[(r.next_u32() % 8) as usize];
                c.bus.write8(STRINGS + 0x80 * k + i, byte);
            }
            c.bus.write8(STRINGS + 0x80 * k + length, 0);
            let length = r.next_u32() % 20;
            for i in 0..length {
                let unit = wide_alphabet[(r.next_u32() % 6) as usize];
                c.bus.write16(WSTRINGS + 0x100 * k + 2 * i, unit);
            }
            c.bus.write16(WSTRINGS + 0x100 * k + 2 * length, 0);
        }
        for k in 0..8u32 {
            describe(c, r, DESCS + 8 * k);
        }
        for offset in (0..96u32).step_by(4) {
            let value = word(r);
            c.bus.write32(OPTREC + offset, value);
        }
        // The popup object.
        for offset in (0..0x400u32).step_by(4) {
            let value = word(r);
            c.bus.write32(THIS + offset, value);
        }
        for offset in (0x180..0x300u32).step_by(4) {
            let value = float(r);
            c.bus.write32(THIS + offset, value);
        }
        // The widgets.
        for k in 0..WIDGETS {
            let widget = WID + 0x200 * k;
            for offset in (0..0x200u32).step_by(4) {
                let value = word(r);
                c.bus.write32(widget + offset, value);
            }
            c.bus.write32(widget + 8, WVT);
            for offset in [0x1c, 0x20, 0x24, 0x28, 0x44, 0x48, 0x4c, 0x50, 0x54, 0x58] {
                let value = float(r);
                c.bus.write32(widget + offset, value);
            }
            let flags = r.next_u32() & 0x0007_ffff;
            c.bus.write32(widget + 0x14, flags);
            c.bus.write8(widget + 0x95, (r.next_u32() % 4) as u8);
            c.bus.write8(widget + 0x96, (r.next_u32() % 6) as u8);
        }
        for offset in (0..0x100u32).step_by(4) {
            let value = word(r);
            c.bus.write32(MENU + offset, value);
        }
        c.bus.write8(MENU + 0x95, (r.next_u32() % 4) as u8);
        c.bus.write8(MENU + 0x96, (r.next_u32() % 6) as u8);
        let nullable = guarded(entry);
        for field in (0x48..=0xa0u32).step_by(4) {
            let mut widget = if field <= 0x8c {
                widget_for(field)
            } else {
                WID + 0x200 * (18 + (field - 0x90) / 4)
            };
            if nullable.contains(&field) && seed % 3 != 0 && r.next_u32() % 4 == 0 {
                widget = 0;
            }
            c.bus.write32(THIS + field, widget);
        }
        c.bus.write32(THIS + 8, TVT);
        c.bus.write32(THIS + 0x10, ENGINE);
        c.bus.write32(THIS + 0x20, OWNER);
        c.bus.write32(THIS + 0x40, SCREEN);
        c.bus
            .write32(THIS + 0x2a8, if seed % 3 == 0 { 0 } else { KB });
        c.bus
            .write32(THIS + 0x2ac, if seed % 4 == 1 { 0 } else { POPUP2 });
        c.bus.write32(BXSTR, pick(r, &[0, 3]));
        c.bus.write32(BXSTR + 0x20, pick(r, &[0, 3]));
        c.bus.write32(THIS + 0x2b0, BXSTR + 8);
        c.bus.write32(THIS + 0x2b4, BXSTR + 0x28);
        for field in [
            0xb8u32, 0xa4, 0xa8, 0x2c0, 0x2c4, 0x2c8, 0x2cc, 0x30c, 0x310, 0x314, 0x31c, 0x320,
            0x324, 0x328,
        ] {
            let list: &[u32] = match field {
                0xb8 | 0x2c0 | 0x2c8 | 0x2cc | 0x310 => &[0, 1],
                0xa4 => &[0, 1, 2, 3, 6],
                0xa8 => &[0, 1, 2, 5, 25],
                0x2c4 => &[0xffff_ffff, 0, 1, 2, 5],
                0x30c => &[0xffff_ffff, 0, 1, 2],
                0x314 => &[0, 1, 3, 0xffff_fffe],
                0x31c => &[0, 1, 2, 3, 0xffff_ffff],
                0x320 => &[0xffff_ffff, 15, 17],
                0x324 => &[0, 1, 2, 4],
                _ => &[0, 0x3f, 0x10],
            };
            let value = pick(r, list);
            c.bus.write32(THIS + field, value);
        }
        for i in 0..5u32 {
            let confirm = pick(r, &[0, 1]);
            c.bus.write32(THIS + 0x2d0 + 12 * i, confirm);
        }
        // The configuration block.
        for offset in (0..0x100u32).step_by(4) {
            let value = word(r);
            c.bus.write32(CFG + offset, value);
        }
        let count = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 5, 6]);
        c.bus.write32(CFG, count);
        for offset in [4, 0xc, 0x14, 0x1c, 0x4c] {
            describe(c, r, CFG + offset);
        }
        let layer = pick(r, &[0, 1, 3, 0xffff_fffe]);
        c.bus.write32(CFG + 0x90, layer);
        for offset in [0x9c, 0xa0, 0xa4, 0xb0] {
            let value = float(r);
            c.bus.write32(CFG + offset, value);
        }
        let kind = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
        c.bus.write32(CFG + 0xc0, kind);
        // The owner, the engine and the screen's controller holder.
        for base in [OWNER, ENGINE, SCREEN, ROOT, HOLDER, KB, POPUP2, FONT] {
            for offset in (0..0x100u32).step_by(4) {
                let value = word(r);
                c.bus.write32(base + offset, value);
            }
        }
        c.bus.write32(OWNER + 8, OWNER_VT);
        c.bus.write32(SCREEN + 0xd0, ROOT);
        c.bus.write32(ROOT + 0x10, HOLDER);
        for offset in [0x30u32, 0x34, 0x38, 0x3c] {
            let value = float(r);
            c.bus.write32(FONT + offset, value);
        }
        let line = pick(r, &[0, 1, 12, 20]);
        c.bus.write32(FONT + 0x14, line);
        font_fixture(c, seed, entry);
    }

    const GLYPHS: u32 = BASE + 0x2_c000;

    /// A valid font for the real `Font_MeasureText[W]` the old bodies run: a direct glyph table
    /// for the characters `0x20..=0xff` (every character the fixtures use), small advances and
    /// sizes, and a shadow of either sign. `CheckAndFixTextEntry` gets fixed metrics so that its
    /// cut-and-dot loop ends.
    fn font_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        c.bus.write32(FONT, 0);
        c.bus.write32(FONT + 4, GLYPHS);
        c.bus.write32(FONT + 8, 0);
        c.bus.write32(FONT + 0xc, 0x20);
        c.bus.write32(FONT + 0x10, 0xff);
        let shadow = [0, 0x3f80_0000, 0xc060_0000, 0x3f00_0000];
        c.bus.write32(FONT + 0x28, shadow[(seed % 4) as usize]);
        c.bus
            .write32(FONT + 0x2c, shadow[((seed / 4) % 4) as usize]);
        let mut x = seed.wrapping_mul(0x9e37_79b9) ^ entry;
        let mut next = move || {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            x >> 16
        };
        for g in 0..0xe0u32 {
            let glyph = GLYPHS + 12 * g;
            for offset in 0..12 {
                c.bus.write8(glyph + offset, 0);
            }
            c.bus.write16(glyph, (g + 0x20) as u16);
            if entry == 0x001c_a6a0 {
                c.bus.write8(glyph + 2, 4);
                c.bus.write8(glyph + 3, 8);
                c.bus.write8(glyph + 8, 4);
            } else {
                c.bus.write8(glyph + 2, (next() % 12) as u8);
                c.bus.write8(glyph + 3, (next() % 12) as u8);
                c.bus.write8(glyph + 8, (next() % 10) as u8);
                c.bus.write8(glyph + 9, (next() % 5) as u8);
                c.bus.write8(glyph + 10, (next() % 5) as u8);
            }
        }
        if entry == 0x001c_a6a0 {
            c.bus.write32(FONT + 0x30, 0x3f80_0000);
            c.bus.write32(FONT + 0x34, 0x3f80_0000);
            for k in 1..=8u32 {
                c.bus.write32(WID + 0x200 * k + 0x50, 0x3f80_0000);
                c.bus.write32(WID + 0x200 * k + 0x54, 0x3f80_0000);
            }
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x4e31_3601_0000_0000 ^ u64::from(entry), 0);
        difftest::elf_image(c);
        difftest::put_c_str(c, FORMAT_STRING_ID, "String %08x");
        install_fakes();
        c.hooks.miss = miss;
        c.hooks.jump_out = miss_jump;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        for offset in (0..0x100u32).step_by(4) {
            c.bus.write32(CTRL + offset, 0);
        }
        c.bus.write32(ENTRY_WORD, entry);
        c.bus.write32(SALT, seed.wrapping_mul(0x9e37_79b9) ^ entry);
        c.bus.write32(
            UNWIND_AT,
            if seed % 5 == 4 {
                (seed / 5) % 12
            } else {
                u32::MAX
            },
        );
        // Stack words an old frame reads without writing, and the typed scratch below `sp`.
        for offset in (4..0x800u32).step_by(4) {
            c.bus.write32(difftest::SP - offset, 0);
        }
        objects(c, &mut r, seed, entry);
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
        arguments(c, &mut r, seed, entry);
    }

    /// The registers each entry is called with.
    fn arguments(c: &mut Cpu, r: &mut difftest::Rng, seed: u32, entry: u32) {
        let widget = |k: u32| u64::from(WID + 0x200 * k);
        let vec3 = |c: &mut Cpu, r: &mut difftest::Rng, address: u32| {
            for i in 0..3 {
                let value = float(r);
                c.bus.write32(address + 4 * i, value);
            }
        };
        match entry {
            0x001c_58e8 | 0x001c_5b68 => {
                for reg in [A1, A2, A3] {
                    c.g[reg][0] = u64::from(r.next_u32()) << 32 | u64::from(r.next_u32());
                }
            }
            0x001c_5a90 | 0x001d_deb8 => {
                c.g[A1][0] = u64::from(r.next_u32()) << 32 | u64::from(r.next_u32() & 0xf);
            }
            0x001c_5c30 => c.g[A1][0] = [0, 1, 1, 0x1_0000_0000][(seed % 4) as usize],
            0x001c_5e58 => c.g[A1][0] = u64::from(seed % 2) | u64::from(r.next_u32() & 0x100),
            0x001c_5f20 => c.f[12] = float(r),
            0x001c_6b08 | 0x001c_7040 | 0x001c_7258 | 0x001c_8678 => c.g[A1][0] = sx(CFG),
            0x001c_7388 => {
                // A count of 6 walks one slot past the five option widgets, onto `+0xa4` (a mode
                // word here, 1..6: not a widget). The old body would read the size of a widget
                // that is not there from its own unwritten stack buffer (an undefined read, a
                // different stale word on each side): that slot is empty.
                c.bus.write32(THIS + 0xa4, 0);
                c.g[A1][0] = sx(CFG);
            }
            0x001c_6d30 => {
                // Alternate the text-entry mode (`info[0] == -1`) with the plain options. The
                // entry mode with a missing label and a present entry text reads the old frame's
                // unwritten `size` (zero here: the fixture zeroes the stack window).
                let value = [0xffff_ffffu32, 1, 0xffff_ffff, 3][(seed % 4) as usize];
                c.bus.write32(CFG, value);
                c.g[A1][0] = sx(CFG);
            }
            0x001c_70f0 => {
                vec3(c, r, SCRATCH + 0x100);
                c.g[A1][0] = sx(SCRATCH + 0x100);
            }
            0x001c_75c8 => {
                c.g[A1][0] = if seed % 7 == 0 {
                    0x1_0000_0000
                } else {
                    sx(MENU)
                };
                c.g[A2][0] = [
                    0xffff_ffff_ffff_fffd,
                    0xffff_ffff_ffff_ffff,
                    0,
                    1,
                    3,
                    7,
                    0x1_0000_0001,
                ][(seed % 7) as usize];
                c.g[A3][0] =
                    [u64::MAX, 0, 1, 2, 5, 0x1_0000_0003, 0xffff_ffff][(r.next_u32() % 7) as usize];
            }
            0x001c_7620 | 0x001c_7738 | 0x001c_78c0 => {
                vec3(c, r, SCRATCH + 0x100);
                c.g[A1][0] = sx(SCRATCH + 0x100);
                c.f[12] = float(r);
                c.f[13] = float(r);
            }
            0x001c_8050 | 0x001c_80e8 | 0x001c_8258 | 0x001c_8320 => {
                let k = r.next_u32() % 8;
                match entry {
                    0x001c_8258 => {
                        c.g[A1][0] = sx(BXSTR + 8);
                        c.g[A2][0] = widget(1 + seed % 8);
                    }
                    0x001c_80e8 => {
                        c.g[A1][0] = sx(BXSTR + 8);
                        c.g[A2][0] = sx(DESCS + 8 * k);
                    }
                    _ => {
                        c.g[A1][0] = widget(1 + seed % 8);
                        c.g[A2][0] = sx(DESCS + 8 * k);
                    }
                }
                c.g[A3][0] = sx(SCRATCH + 0x200);
            }
            0x001c_84a8 | 0x001c_8568 => {
                c.g[A1][0] = widget(1 + seed % 8);
                c.g[A2][0] = if seed % 2 == 0 {
                    sx(STRINGS + 0x80 * (seed % 4))
                } else {
                    sx(WSTRINGS + 0x100 * (seed % 4))
                };
                c.g[A3][0] = sx(SCRATCH + 0x200);
            }
            0x001c_8628 => {
                c.g[A1][0] = widget(1 + seed % 8);
                c.g[A2][0] = sx(SCRATCH + 0x200);
            }
            0x001c_8930 => {
                let state = [9u32, 10, 17, 18, 3, 0x11, 0x1_000a, 12][(seed % 8) as usize];
                c.g[A1][0] = widget(1 + seed % 8);
                c.g[A2][0] = u64::from(state);
                c.f[12] = float(r);
                if seed % 3 == 0 {
                    let flags = (state & 0x3f) << 13 | (r.next_u32() & 0x1fff);
                    c.bus.write32(WID + 0x200 * (1 + seed % 8) + 0x14, flags);
                }
            }
            0x001c_8ef0 => {
                c.g[A1][0] = sx(DESCS + 8 * (r.next_u32() % 8));
                c.g[A2][0] = sx(SCRATCH + 0x200);
                c.g[A3][0] = [0, 1, 0x1_0000_0000][(seed % 3) as usize];
                c.f[12] = float(r);
            }
            0x001c_9038 | 0x001c_9210 | 0x001c_9938 | 0x001c_9b28 => {
                c.g[A1][0] = widget(1 + seed % 8);
                c.g[A2][0] = if entry == 0x001c_9210 || entry == 0x001c_9b28 {
                    sx(STRINGS + 0x80 * (seed % 4))
                } else {
                    sx(WSTRINGS + 0x100 * (seed % 4))
                };
                c.g[A3][0] = sx(SCRATCH + 0x200);
                vec3(c, r, SCRATCH + 0x200);
            }
            0x001c_93b0 => {
                c.g[A1][0] = sx(DESCS + 8 * (r.next_u32() % 8));
                c.g[A2][0] = sx(SCRATCH + 0x200);
            }
            0x001c_94b0 | 0x001c_9648 => {
                c.g[A1][0] = widget(1 + seed % 8);
                c.g[A2][0] = if entry == 0x001c_9648 {
                    sx(STRINGS + 0x80 * (seed % 4))
                } else {
                    sx(WSTRINGS + 0x100 * (seed % 4))
                };
                c.g[A3][0] = sx(SCRATCH + 0x200);
            }
            0x001c_97e0 => {
                c.g[A1][0] = sx(DESCS + 8 * (r.next_u32() % 8));
                c.g[A2][0] = sx(SCRATCH + 0x200);
                c.g[A3][0] = [0, 1, 0x1_0000_0000][(seed % 3) as usize];
                c.f[12] = float(r);
                vec3(c, r, SCRATCH + 0x200);
            }
            0x001c_9b68 => {
                c.g[A1][0] = sx(SCRATCH + 0x100);
                c.g[A2][0] = sx(SCRATCH + 0x200);
                for offset in (0..0x10u32).step_by(4) {
                    let value = float(r);
                    c.bus.write32(SCRATCH + 0x100 + offset, value);
                    let value = float(r);
                    c.bus.write32(SCRATCH + 0x200 + offset, value);
                }
            }
            0x001c_9b98 => c.g[A1][0] = u64::from(r.next_u32() % 5),
            0x001c_9cd0 => {
                c.g[A1][0] = [3u64, 0xffff_ffff_ffff_fffe, 0, 1, 0x1f][(seed % 5) as usize]
            }
            0x001c_a0f0 => {
                c.g[A1][0] = u64::from(r.next_u32() % 5);
                c.g[A2][0] = u64::from(r.next_u32());
            }
            0x001c_a180 => {
                c.g[A1][0] = sx(MENU);
                c.g[A2][0] = [5u64, 6, 7, 8, 9, 3, 12, 5][(seed % 8) as usize];
            }
            0x001c_a298 => {
                c.g[A1][0] = [
                    sx(WID + 0x200 * 18),
                    sx(WID + 0x200 * 20),
                    sx(WID + 0x200 * 22),
                    sx(widget_for(0x88)),
                    0x1234,
                ][(seed % 5) as usize];
                c.g[A2][0] = [5u64, 5, 5, 6, 7, 8, 13, 9, 11, 2][(r.next_u32() % 10) as usize];
            }
            0x001c_a488 | 0x001c_a4c0 => {
                c.g[A1][0] = if seed % 4 == 0 {
                    0
                } else {
                    widget(2 + seed % 8)
                };
            }
            0x001c_a4f8 => {
                c.g[A1][0] = u64::from(r.next_u32()) << 32 | u64::from(r.next_u32());
                c.g[A2][0] = u64::from(r.next_u32());
            }
            0x001c_a598 => {
                let children = [sx(KB), sx(POPUP2), 0x1234, sx(KB), sx(POPUP2)];
                c.g[A1][0] = children[(seed % 5) as usize];
                c.g[A2][0] = [0xfu64, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 5, 0x20]
                    [(r.next_u32() % 10) as usize];
            }
            0x001c_a6a0 => {
                // The "..." the entry text is cut to (rodata): on hash bytes the dots measure
                // wider than the widget and the cut loop never ends.
                difftest::put_c_str(c, DOTS, "...");
                c.g[A1][0] = widget(1 + seed % 8);
                c.g[A2][0] = sx(STRINGS + 0x80 * (seed % 4));
            }
            // The old body's "Option%d" format (rodata; on hash bytes its text overruns the stack
            // buffer). The typed side hashes the same "Option<i>" names.
            0x001c_6230 => difftest::put_c_str(c, 0x0046_6080, "Option%d"),
            _ => {}
        }
    }

    fn boundary(new: GuestFn, entry: u32, seeds: u32) {
        fakes::boundary(new, seeds, &|c, seed| setup(c, seed, entry));
    }

    fn boundary_find(new: GuestFn, entry: u32, seeds: u32) {
        fakes::boundary_mapped(new, seeds, &|c, seed| setup(c, seed, entry), find_map, &[]);
    }

    fn boundary_leaf(new: GuestFn, entry: u32, seeds: u32) {
        fakes::boundary_mapped(
            new,
            seeds,
            &|c, seed| setup(c, seed, entry),
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! return_pair {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    macro_rules! float_pair {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                c.bus.write32(RESULT, c.f[0]);
            }
        };
    }

    return_pair!(new_001c58e8, popup_confirm_base_ctor_a);
    return_pair!(new_001c5a90, popup_confirm_base_dtor_a);
    return_pair!(new_001c5b68, popup_confirm_v05_a);
    return_pair!(new_001c5c30, popup_confirm_transition_in_a);
    return_pair!(new_001c5dd0, popup_confirm_transition_out_a);
    return_pair!(new_001c6d30, popup_confirm_layout_text_entry_a);
    return_pair!(new_001c75c8, popup_confirm_select_option_a);
    float_pair!(new_001c7be0, popup_confirm_get_centered_x_a);
    return_pair!(new_001ca150, popup_confirm_get_selection_a);
    return_pair!(new_001ca180, popup_confirm_on_widget_notify_a);
    return_pair!(new_001ca4f8, popup_confirm_v24_a);
    return_pair!(new_001ca528, popup_confirm_update_a);
    return_pair!(new_001ca578, popup_confirm_render_a);
    return_pair!(new_001ddbd0, popup_confirm_base_ctor_2_a);
    return_pair!(new_001dde78, popup_confirm_ctor_2_a);
    return_pair!(new_001ddeb8, popup_confirm_dtor_a);

    #[test]
    fn t_001c58e8_cfepopupconfirmbasector() {
        boundary(new_001c58e8, 0x001c_58e8, 32);
    }

    #[test]
    fn t_001c5a90_cfepopupconfirmbasedtor() {
        boundary(new_001c5a90, 0x001c_5a90, 32);
    }

    #[test]
    fn t_001c5af8_cfepopupconfirmv04() {
        boundary(popup_confirm_v04_a, 0x001c_5af8, 48);
    }

    #[test]
    fn t_001c5b68_cfepopupconfirmv05() {
        boundary(new_001c5b68, 0x001c_5b68, 32);
    }

    #[test]
    fn t_001c5b88_cfepopupconfirmv06() {
        boundary(popup_confirm_v06_a, 0x001c_5b88, 48);
    }

    #[test]
    fn t_001c5c30_cfepopupconfirmv07() {
        boundary(new_001c5c30, 0x001c_5c30, 64);
    }

    /// The grow-in takes as long at any rate: 25 calls at 60 (24 steps and the last), about
    /// rate / 60 times as many above.
    #[test]
    fn popup_confirm_transition_in_follows_the_rate() {
        let calls = |hz: u32| -> u32 {
            let mut c = difftest::fresh();
            setup(&mut c, 0, 0x001c_5c30);
            tick::set_for_test(&mut c, hz);
            c.bus.write32(THIS + pf::BACKGROUND_KIND, 1);
            c.bus.write32(THIS + pf::STEP, 1);
            c.bus.write32(THIS + pf::STEP_LIMIT, 25);
            for n in 1..1000 {
                c.g[A0][0] = sx(THIS);
                c.g[A1][0] = 0;
                c.g[RA][0] = sx(difftest::RA);
                popup_confirm_transition_in_a(&mut c);
                assert_eq!(c.pc, difftest::RA);
                if c.g[V0][0] == 1 {
                    return n;
                }
            }
            panic!("{hz} Hz: the grow-in never ends");
        };
        assert_eq!(calls(60), 25);
        for hz in [120, 240] {
            let (n, k) = (calls(hz), hz / 60);
            assert!(n > 24 * k - k && n <= 25 * k, "{hz} Hz: {n} calls");
        }
    }

    #[test]
    fn t_001c5dd0_cfepopupconfirmtransitionout() {
        boundary_leaf(new_001c5dd0, 0x001c_5dd0, 8);
    }

    #[test]
    fn t_001c5e58_cfepopupconfirmsetcontentvisible() {
        boundary(popup_confirm_set_content_visible_a, 0x001c_5e58, 48);
    }

    #[test]
    fn t_001c5f20_cfepopupconfirmsetfade() {
        boundary(popup_confirm_set_fade_a, 0x001c_5f20, 48);
    }

    #[test]
    fn t_001c6230_cfepopupconfirmfindwidgets() {
        boundary_find(popup_confirm_find_widgets_a, 0x001c_6230, 48);
    }

    #[test]
    fn t_001c66e8_cfepopupconfirmapplybackgroundstyle() {
        boundary(popup_confirm_apply_background_style_a, 0x001c_66e8, 64);
    }

    #[test]
    fn t_001c6b08_cfepopupconfirmapplyconfig() {
        boundary(popup_confirm_apply_config_a, 0x001c_6b08, 64);
    }

    #[test]
    fn t_001c6d30_cfepopupconfirmlayouttextentry() {
        boundary_find(new_001c6d30, 0x001c_6d30, 96);
    }

    #[test]
    fn t_001c7040_cfepopupconfirmlayoutposttext() {
        boundary(popup_confirm_layout_post_text_a, 0x001c_7040, 48);
    }

    #[test]
    fn t_001c70f0_cfepopupconfirmresizetextwidgets() {
        boundary(popup_confirm_resize_text_widgets_a, 0x001c_70f0, 48);
    }

    #[test]
    fn t_001c7258_cfepopupconfirmlayoutbodytext() {
        boundary_find(popup_confirm_layout_body_text_a, 0x001c_7258, 64);
    }

    #[test]
    fn t_001c7388_cfepopupconfirmlayoutoptions() {
        boundary_find(popup_confirm_layout_options_a, 0x001c_7388, 96);
    }

    #[test]
    fn t_001c75c8_cfepopupconfirmselectoption() {
        boundary(new_001c75c8, 0x001c_75c8, 64);
    }

    #[test]
    fn t_001c7620_cfepopupconfirmcomputebackgroundscale() {
        boundary(popup_confirm_compute_background_scale_a, 0x001c_7620, 48);
    }

    #[test]
    fn t_001c7738_cfepopupconfirmapplybackgroundscale() {
        boundary_leaf(popup_confirm_apply_background_scale_a, 0x001c_7738, 64);
    }

    #[test]
    fn t_001c78c0_cfepopupconfirmpositionbackground() {
        boundary(popup_confirm_position_background_a, 0x001c_78c0, 64);
    }

    #[test]
    fn t_001c7be0_cfepopupconfirmgetcenteredx() {
        boundary_leaf(new_001c7be0, 0x001c_7be0, 32);
    }

    #[test]
    fn t_001c7c20_cfepopupconfirmlayoutframe() {
        boundary(popup_confirm_layout_frame_a, 0x001c_7c20, 48);
    }

    #[test]
    fn t_001c7eb0_cfepopupconfirmlayouttextentrybox() {
        boundary(popup_confirm_layout_text_entry_box_a, 0x001c_7eb0, 48);
    }

    #[test]
    fn t_001c8050_cfepopupconfirmsettextfromdesc() {
        boundary(popup_confirm_set_text_from_desc_a, 0x001c_8050, 48);
    }

    #[test]
    fn t_001c80e8_cfepopupconfirmdesctostring() {
        boundary_find(popup_confirm_desc_to_string_a, 0x001c_80e8, 64);
    }

    #[test]
    fn t_001c8258_cfepopupconfirmgetwidgettext() {
        boundary(popup_confirm_get_widget_text_a, 0x001c_8258, 48);
    }

    #[test]
    fn t_001c8320_cfepopupconfirmmeasuredesc() {
        boundary_find(popup_confirm_measure_desc_a, 0x001c_8320, 64);
    }

    #[test]
    fn t_001c84a8_cfepopupconfirmmeasureline() {
        boundary_find(popup_confirm_measure_line_a, 0x001c_84a8, 32);
    }

    #[test]
    fn t_001c8568_cfepopupconfirmmeasurelinew() {
        boundary_find(popup_confirm_measure_line_w_a, 0x001c_8568, 32);
    }

    #[test]
    fn t_001c8628_cfepopupconfirmgetwidgetsize() {
        boundary(popup_confirm_get_widget_size_a, 0x001c_8628, 32);
    }

    #[test]
    fn t_001c8678_cfepopupconfirmlayouttitle() {
        boundary_find(popup_confirm_layout_title_a, 0x001c_8678, 48);
    }

    #[test]
    fn t_001c8758_cfepopupconfirmlayoutmenu() {
        boundary(popup_confirm_layout_menu_a, 0x001c_8758, 48);
    }

    #[test]
    fn t_001c88c8_cfepopupconfirmpositionbuttons() {
        boundary_leaf(popup_confirm_position_buttons_a, 0x001c_88c8, 32);
    }

    #[test]
    fn t_001c8930_cfepopupconfirmsetwidgetalign() {
        boundary(popup_confirm_set_widget_align_a, 0x001c_8930, 64);
    }

    #[test]
    fn t_001c8a38_cfepopupconfirmresetlayout() {
        boundary(popup_confirm_reset_layout_a, 0x001c_8a38, 64);
    }

    #[test]
    fn t_001c8ef0_cfepopupconfirmmeasuredescbox() {
        boundary_find(popup_confirm_measure_desc_box_a, 0x001c_8ef0, 64);
    }

    #[test]
    fn t_001c9038_cfepopupconfirmgettextboxsizew() {
        boundary_find(popup_confirm_get_text_box_size_w_a, 0x001c_9038, 48);
    }

    #[test]
    fn t_001c9210_cfepopupconfirmgettextboxsize() {
        boundary_find(popup_confirm_get_text_box_size_a, 0x001c_9210, 48);
    }

    #[test]
    fn t_001c93b0_cfepopupconfirmgetdesclinewrapsize() {
        boundary_find(popup_confirm_get_desc_line_wrap_size_a, 0x001c_93b0, 64);
    }

    #[test]
    fn t_001c94b0_cfepopupconfirmgetmessagelinewrapsizew() {
        boundary(
            popup_confirm_get_message_line_wrap_size_w_a,
            0x001c_94b0,
            48,
        );
    }

    #[test]
    fn t_001c9648_cfepopupconfirmgetmessagelinewrapsize() {
        boundary(popup_confirm_get_message_line_wrap_size_a, 0x001c_9648, 48);
    }

    #[test]
    fn t_001c97e0_cfepopupconfirmsetwrappedtext() {
        boundary_find(popup_confirm_set_wrapped_text_a, 0x001c_97e0, 64);
    }

    #[test]
    fn t_001c9938_cfepopupconfirmwordwrapw() {
        boundary(popup_confirm_word_wrap_w_a, 0x001c_9938, 48);
    }

    #[test]
    fn t_001c9b28_cfepopupconfirmsettextmeasured() {
        boundary(popup_confirm_set_text_measured_a, 0x001c_9b28, 32);
    }

    #[test]
    fn t_001c9b68_cfepopupconfirmaccumulatesize() {
        boundary_leaf(popup_confirm_accumulate_size_a, 0x001c_9b68, 32);
    }

    #[test]
    fn t_001c9b98_cfepopupconfirmopenconfirmpopup() {
        boundary(popup_confirm_open_confirm_popup_a, 0x001c_9b98, 48);
    }

    #[test]
    fn t_001c9cd0_cfepopupconfirmadjustdrawlayer() {
        boundary(popup_confirm_adjust_draw_layer_a, 0x001c_9cd0, 48);
    }

    #[test]
    fn t_001ca0f0_cfepopupconfirmsetoptionenabled() {
        boundary(popup_confirm_set_option_enabled_a, 0x001c_a0f0, 48);
    }

    #[test]
    fn t_001ca150_cfepopupconfirmgetselection() {
        boundary_leaf(new_001ca150, 0x001c_a150, 48);
    }

    #[test]
    fn t_001ca180_cfepopupconfirmonwidgetnotify() {
        boundary(new_001ca180, 0x001c_a180, 64);
    }

    #[test]
    fn t_001ca298_cfepopupconfirmonwidgetaction() {
        boundary(popup_confirm_on_widget_action_a, 0x001c_a298, 96);
    }

    #[test]
    fn t_001ca488_cfepopupconfirmhidewidget() {
        boundary(popup_confirm_hide_widget_a, 0x001c_a488, 32);
    }

    #[test]
    fn t_001ca4c0_cfepopupconfirmshowwidget() {
        boundary(popup_confirm_show_widget_a, 0x001c_a4c0, 32);
    }

    #[test]
    fn t_001ca4f8_cfepopupconfirmv24() {
        boundary(new_001ca4f8, 0x001c_a4f8, 32);
    }

    #[test]
    fn t_001ca528_cfepopupconfirmupdate() {
        boundary(new_001ca528, 0x001c_a528, 32);
    }

    #[test]
    fn t_001ca578_cfepopupconfirmrender() {
        boundary(new_001ca578, 0x001c_a578, 32);
    }

    #[test]
    fn t_001ca598_cfepopupconfirmonchildevent() {
        boundary(popup_confirm_on_child_event_a, 0x001c_a598, 64);
    }

    #[test]
    fn t_001ca6a0_cfepopupconfirmcheckandfixtextentry() {
        boundary(popup_confirm_check_and_fix_text_entry_a, 0x001c_a6a0, 64);
    }

    #[test]
    fn t_001ddbd0_cfepopupconfirmbasector2() {
        boundary(new_001ddbd0, 0x001d_dbd0, 32);
    }

    #[test]
    fn t_001dde78_cfepopupconfirmctor2() {
        boundary(new_001dde78, 0x001d_de78, 32);
    }

    #[test]
    fn t_001ddeb8_cfepopupconfirmdtor() {
        boundary(new_001ddeb8, 0x001d_deb8, 32);
    }
}
