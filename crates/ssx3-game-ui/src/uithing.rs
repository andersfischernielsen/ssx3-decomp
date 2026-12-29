//! `uithing` (user interface), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uithing-1`): the UI object loader/updater, the sound/user-data words, the text
//! constructors/loaders and font lookup, the animation channel setters and the world-position
//! accumulator.
//!
//! `cUIThing`/`cUIText` fields stay in guest RAM at their original addresses and layouts,
//! reached through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (same-unit calls included), so
//! the call logs match the generated bodies'.
//!
//! Floats: the animation channel setters and the text colour load multiply through [`FpuF32`]
//! (`mul.s`), the animation frame channel truncates through [`FpuF32::to_i32`] (`cvt.w.s`), and
//! the world-position accumulator adds each parent component through [`FpuF32`] in the old
//! `add.s` order. Every scale constant is read from the guest `gp`-relative slot the old body
//! reads, and every result is stored bit-exact in guest RAM.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers; the old
//! `UIText_Load` incidental `v0` left by its stack copy, the `UIObject_Load` final `v0` is kept
//! (its return value is the merged flags word) and the other void bodies keep the last callee's
//! `v0`; stale argument registers for callees that ignore them; the `UIObject_SetAnimParams`
//! jump-table entry dispatch (the native body loops over the pairs directly); the `FpuF32`
//! register leftovers of the frame/colour conversions. Kernel services: none. No function is
//! held out.

use crate::abi::{arg, arg64, farg, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_ANIM_ADVANCE: u32 = 0x0039_74b0;
const UI_ANIM_APPLY: u32 = 0x0039_75e0;
const UI_OBJECT_CTOR: u32 = 0x0039_fb30;
const UI_OBJECT_LOAD: u32 = 0x0039_fe00;
const UI_TEXT_SET_TEXT_ID: u32 = 0x003a_1000;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Common `cUIThing`/`cUIObject` fields.
const OBJ_VTABLE: u32 = 0x08;
const OBJ_ANIM: u32 = 0x0c;
const OBJ_ANIM_EVENT: u32 = 0x10;
const OBJ_FLAGS14: u32 = 0x14;
const OBJ_ID: u32 = 0x38;
const OBJ_DATA_OR_EVENTS: u32 = 0x3c;
const OBJ_PARENT: u32 = 0x40;
const OBJ_POS_X: u32 = 0x44;
const OBJ_POS_Y: u32 = 0x48;
const OBJ_POS_Z: u32 = 0x4c;
const OBJ_USER_DATA: u32 = 0x6c;

/// `UIObject_Load` virtual slot (`+0x48` delta, `+0x4c` function).
const VT_OBJECT_LOAD: u32 = 0x48;

/// `UIText` fields and data.
const TEXT_COLOR: u32 = 0x78;
const TEXT_DEFAULT_BLOCK_A: u32 = 0x88;
const TEXT_DEFAULT_BLOCK_B: u32 = 0x98;
const TEXT_LINE_COUNT: u32 = 0xa8;
const TEXT_LINES: u32 = 0xac;
const TEXT_FIELD_B0: u32 = 0xb0;
const TEXT_WIDE_STRING: u32 = 0xb4;
const TEXT_FIELD_B8: u32 = 0xb8;
const TEXT_FIELD_BA: u32 = 0xba;
const TEXT_FLAGS: u32 = 0x74;
const TEXT_VTABLE_VALUE: u32 = 0x0049_4588;
const TEXT_DEFAULT_SOURCE: u32 = 0x004c_66c8;

/// `sUIData` fields read by `UIText_Load`.
const UI_DATA_MODE: u32 = 0x20;
const UI_DATA_VIS: u32 = 0x22;
const UI_DATA_TEXT_ID: u32 = 0x24;
const UI_DATA_COLOR_R: u32 = 0x28;
const UI_DATA_COLOR_G: u32 = 0x29;
const UI_DATA_COLOR_B: u32 = 0x2a;
const UI_DATA_COLOR_A: u32 = 0x2b;

/// `UIText` visibility virtual slot (`+0xb8` delta, `+0xbc` function).
const VT_TEXT_VISIBLE: u32 = 0xb8;

/// Font lookup chain.
const TEXT_ENGINE: u32 = 0x5c;
const ENGINE_FONT_TABLE: u32 = 0xd0;
const TABLE_OWNER: u32 = 0x10;
const OWNER_ENTRIES: u32 = 0x08;
const FONT_ENTRY_STRIDE: u32 = 12;
const FONT_ENTRY_VALUE: u32 = 0x0c;

/// `gp`-relative colour scale used by `UIText_Load`.
const GP_COLOR_SCALE: u32 = 0x24f8;

/// Animation channel destination fields.
const ANIM_POS_X: u32 = 0x44;
const ANIM_POS_Y: u32 = 0x48;
const ANIM_SCALE_X: u32 = 0x50;
const ANIM_SCALE_Y: u32 = 0x54;
const ANIM_ROT_X: u32 = 0x2c;
const ANIM_ROT_Y: u32 = 0x30;
const ANIM_ROT_Z: u32 = 0x34;
const ANIM_COLOR_R: u32 = 0x1c;
const ANIM_COLOR_G: u32 = 0x20;
const ANIM_COLOR_B: u32 = 0x24;
const ANIM_COLOR_A: u32 = 0x28;
const ANIM_SIZE_X: u32 = 0x60;
const ANIM_SIZE_Y: u32 = 0x64;
const FRAME_MASK: u64 = 0xffff_ffff_fff8_1fff;
const ANIM_PARAM_V0_TABLE: u32 = 0x0049_3fe0;

/// `gp`-relative scale constants of `UIObject_SetAnimParam` and `UIObject_SetAnimParams`.
const PARAM_LITS: [u32; 9] = [
    0x2540, 0x253c, 0x2538, 0x2534, 0x2530, 0x252c, 0x2528, 0x2524, 0x2520,
];
const PARAMS_LITS: [u32; 9] = [
    0x251c, 0x2518, 0x2514, 0x2510, 0x250c, 0x2508, 0x2504, 0x2500, 0x24fc,
];

/// Loop back-edge of `UIObject_GetWorldPosition`.
const WORLD_POS_LOOP_HEAD: u32 = 0x003a_02b8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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

/// Write eight little-endian bytes at `addr` (the `sdl`/`sdr` pair's byte result, even when
/// `addr` is not eight-byte aligned).
fn write_le64(c: &mut Cpu, addr: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(addr.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

/// Copy the 16-byte default colour/text block read from the guest image to `dst`.
fn copy_text_default(c: &mut Cpu, dst: u32) {
    let lo = c.bus.read64(TEXT_DEFAULT_SOURCE);
    let hi = c.bus.read64(TEXT_DEFAULT_SOURCE.wrapping_add(8));
    write_le64(c, dst, lo);
    write_le64(c, dst.wrapping_add(8), hi);
}

/// What one animation channel of `cUIThing::setChannelData` writes.
#[derive(Clone, Copy)]
enum UiAnimChannel {
    /// `this+off = data`.
    Plain(u32),
    /// `this+off = data * *(gp - lit)`.
    Scaled(u32, u32),
    /// Channel 12: the frame (6 bits at bit 13 of the flags word `+0x14`).
    Frame,
}

/// The channel destinations and `gp`-relative scale slots shared by the two animation setters.
fn ui_anim_channel(key: u32, lits: &[u32; 9]) -> Option<UiAnimChannel> {
    use UiAnimChannel::*;
    Some(match key {
        0 => Plain(ANIM_POS_X),
        1 => Plain(ANIM_POS_Y),
        9 => Scaled(ANIM_SCALE_X, lits[0]),
        10 => Scaled(ANIM_SCALE_Y, lits[1]),
        3 => Scaled(ANIM_ROT_X, lits[2]),
        4 => Scaled(ANIM_ROT_Y, lits[3]),
        5 => Scaled(ANIM_ROT_Z, lits[4]),
        12 => Frame,
        13 => Scaled(ANIM_COLOR_R, lits[5]),
        14 => Scaled(ANIM_COLOR_G, lits[6]),
        15 => Scaled(ANIM_COLOR_B, lits[7]),
        16 => Scaled(ANIM_COLOR_A, lits[8]),
        6 => Plain(ANIM_SIZE_X),
        7 => Plain(ANIM_SIZE_Y),
        _ => return None,
    })
}

/// Apply one channel value to `this`; returns the frame bits for [`UiAnimChannel::Frame`] and 0
/// for the other channels.
fn apply_ui_anim_channel(c: &mut Cpu, this: u32, channel: UiAnimChannel, data: FpuF32) -> u64 {
    match channel {
        UiAnimChannel::Plain(off) => {
            c.sw(this.wrapping_add(off), data.0 as u64);
            0
        }
        UiAnimChannel::Scaled(off, lit) => {
            let gp = c.g[GP][0] as u32;
            let k = FpuF32(c.bus.read32(gp.wrapping_sub(lit)));
            let v = data * k;
            c.sw(this.wrapping_add(off), v.0 as u64);
            0
        }
        UiAnimChannel::Frame => {
            let frame = data.to_i32() as u32;
            let bits = (frame & 0x3f) << 13;
            let flags = c.lw(this.wrapping_add(OBJ_FLAGS14));
            let v = (flags & FRAME_MASK) | sx(bits);
            c.sw(this.wrapping_add(OBJ_FLAGS14), v);
            sx(bits)
        }
    }
}

// --- UIObject_Load (0x0039fe00). ---------------------------------------------------------------

/// `UIObject* UIObject_Load(UIObject* self, const UIObjectDef* def)` (0x0039fe00): store the id
/// (`def+4` at `+0x38`), merge the packed flag fields (`def+8` bits 0..4 into `+0x14` bit 8,
/// bit 6 into bit 0, bit 7 into bit 7), call the object's slot-9 virtual method with
/// `(self + delta, (def+8 >> 9) & 1)`, then store `def+0xc` at `+0x3c` and bit 7 of the reloaded
/// `def+8` byte. Returns the final merged flags word in `v0`.
pub fn ui_object_load(c: &mut Cpu, this: u32, def: u32) -> R<u32> {
    let id = c.lw(def.wrapping_add(4));
    let mut flags = rd32(c, this.wrapping_add(OBJ_FLAGS14));
    c.sw(this.wrapping_add(OBJ_ID), id);

    flags &= !0x1f00;
    let vt = rd32(c, this.wrapping_add(OBJ_VTABLE));
    let b = c.lbu(def.wrapping_add(8)) as u32;
    flags |= (b & 0x1f) << 8;
    c.sw(this.wrapping_add(OBJ_FLAGS14), flags as u64);

    flags &= !1;
    let word = rd32(c, def.wrapping_add(8));
    flags |= (word >> 6) & 1;
    c.sw(this.wrapping_add(OBJ_FLAGS14), flags as u64);

    let call_word = rd32(c, def.wrapping_add(8));
    let delta = c.lh(vt.wrapping_add(VT_OBJECT_LOAD)) as u32;
    let target = c.lw(vt.wrapping_add(VT_OBJECT_LOAD).wrapping_add(4)) as u32;
    let a0 = sx(this.wrapping_add(delta));
    let a1 = ((call_word >> 9) & 1) as u64;
    call_full(c, target, [a0, a1, 0, 0, 0, 0, 0, 0])?;

    let b = c.lbu(def.wrapping_add(8)) as u32;
    let flags_before = rd32(c, this.wrapping_add(OBJ_FLAGS14));
    c.sw(
        this.wrapping_add(OBJ_DATA_OR_EVENTS),
        sx(def.wrapping_add(0xc)),
    );
    let final_flags = (flags_before & !0x80) | ((b >> 7) << 7);
    c.sw(this.wrapping_add(OBJ_FLAGS14), final_flags as u64);
    Ok(final_flags)
}

// --- UIObject_GetEventThread (0x0039ff78). -----------------------------------------------------

/// `ushort UIObject_GetEventThread(UIObject* obj, int index)` (0x39ff78): look up the signed byte
/// index in the 16-bit table at `obj + 0x3c`, or `0xffff` when the table is absent.
pub fn uiobject_get_event_thread(c: &mut Cpu, this: u32, index: u32) -> u64 {
    let table = rd32(c, this.wrapping_add(OBJ_DATA_OR_EVENTS));
    if table == 0 {
        return 0xffff;
    }
    let idx = (index as u8 as i8) as u32;
    let at = table.wrapping_add(idx.wrapping_shl(1));
    c.lhu(at)
}

// --- UIObject_UpdateAnim (0x003a0000). ---------------------------------------------------------

/// `void UIObject_UpdateAnim(UIObject* self, ushort event)` (0x3a0000): when the animation at
/// `+0xc` is present, apply the event (`UIAnim_Apply`) and advance it (`UIAnim_Advance`),
/// reloading the animation pointer and event byte from memory between the calls.
pub fn ui_object_update_anim(c: &mut Cpu, this_full: u64, event_full: u64) -> R<()> {
    let this = this_full as u32;
    let anim = c.lw(this.wrapping_add(OBJ_ANIM));
    let event = event_full & 0xffff;
    if anim != 0 {
        let event_byte = c.lbu(this.wrapping_add(OBJ_ANIM_EVENT));
        call_full(
            c,
            UI_ANIM_APPLY,
            [anim, this_full, event_byte, event, 0, 0, 0, 0],
        )?;
        let event_byte = c.lbu(this.wrapping_add(OBJ_ANIM_EVENT));
        let anim = c.lw(this.wrapping_add(OBJ_ANIM));
        call_full(c, UI_ANIM_ADVANCE, [anim, event_byte, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- UIObject_GetUserData / SetUserData (0x3a0318 / 0x3a0330). ---------------------------------

/// `int UIObject_GetUserData(UIObject* obj, int slot)` (0x3a0318): the signed-byte slot's word at
/// `obj + slot*4 + 0x6c`, sign-extended into `v0`.
pub fn uiobject_get_user_data(c: &mut Cpu, this: u32, slot: u32) -> u64 {
    let off = ((slot as u8 as i8 as i32) << 2) as u32;
    let at = this.wrapping_add(off).wrapping_add(OBJ_USER_DATA);
    c.lw(at)
}

/// `void UIObject_SetUserData(UIObject* obj, int slot, uint value)` (0x3a0330): store `value` at
/// `obj + slot*4 + 0x6c`.
pub fn uiobject_set_user_data(c: &mut Cpu, this: u32, slot: u32, value: u32) {
    let off = ((slot as u8 as i8 as i32) << 2) as u32;
    let at = this.wrapping_add(off).wrapping_add(OBJ_USER_DATA);
    c.sw(at, value as u64);
}

// --- UIText_ctor (0x003a0348). -----------------------------------------------------------------

/// `UIText* UIText_ctor(UIText* self, void* a1, void* a2, void* a3)` (0x3a0348): run
/// `UIObject_ctor` with all four incoming lanes, install the text vtable and flag mask, clear the
/// text fields and copy the default 16-byte block twice (`+0x88` and `+0x98`). Returns the whole
/// incoming `self`.
pub fn ui_text_ctor(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    call_full(
        c,
        UI_OBJECT_CTOR,
        [this_full, a1_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    let this = this_full as u32;
    let flags = c.lbu(this.wrapping_add(TEXT_FLAGS)) as u32;
    c.sw(this.wrapping_add(TEXT_LINE_COUNT), 0);
    c.sw(this.wrapping_add(OBJ_VTABLE), TEXT_VTABLE_VALUE as u64);
    c.sw(this.wrapping_add(TEXT_LINES), 0);
    c.sb(this.wrapping_add(TEXT_FLAGS), ((flags | 4) & 0x87) as u64);
    c.sw(this.wrapping_add(TEXT_FIELD_B0), 0);
    c.sw(this.wrapping_add(TEXT_WIDE_STRING), 0);
    c.sh(this.wrapping_add(TEXT_FIELD_B8), 0);
    c.sh(this.wrapping_add(TEXT_FIELD_BA), 0);
    copy_text_default(c, this.wrapping_add(TEXT_DEFAULT_BLOCK_A));
    copy_text_default(c, this.wrapping_add(TEXT_DEFAULT_BLOCK_B));
    Ok(this_full)
}

// --- UIText_Load (0x003a03f0). -----------------------------------------------------------------

/// `void UIText_Load(UIText* self, sUIData* data, void* a2, void* a3)` (0x3a03f0): the shared
/// object load (forwarding all four incoming lanes), alignment and visibility merge, text id, and
/// with bit 2 of `+0x74` the four colour bytes at `data+0x28` scaled by the `gp`-relative colour
/// scale.
pub fn uitext_load(
    c: &mut Cpu,
    this_full: u64,
    data_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<()> {
    call_full(
        c,
        UI_OBJECT_LOAD,
        [this_full, data_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    let this = this_full as u32;
    let data = data_full as u32;

    let mode = (c.lbu(data.wrapping_add(UI_DATA_MODE)) & 3) as u32;
    let flags = rd32(c, this.wrapping_add(TEXT_FLAGS));
    let vt = rd32(c, this.wrapping_add(OBJ_VTABLE));
    c.sw(this.wrapping_add(TEXT_FLAGS), ((flags & !3) | mode) as u64);

    let delta = c.lh(vt.wrapping_add(VT_TEXT_VISIBLE)) as u32;
    let vis = c.lbu(data.wrapping_add(UI_DATA_VIS));
    let target = c.lw(vt.wrapping_add(VT_TEXT_VISIBLE).wrapping_add(4)) as u32;
    let a0 = sx(this.wrapping_add(delta));
    let a1 = vis & 1;
    call_full(c, target, [a0, a1, 0, 0, 0, 0, 0, 0])?;

    let text_id = c.lw(data.wrapping_add(UI_DATA_TEXT_ID));
    call_full(
        c,
        UI_TEXT_SET_TEXT_ID,
        [this_full, text_id, 0, 0, 0, 0, 0, 0],
    )?;

    let flags = rd32(c, this.wrapping_add(TEXT_FLAGS));
    if (flags >> 2) & 1 != 0 {
        let a = c.lbu(data.wrapping_add(UI_DATA_COLOR_A)) as i32;
        let r = c.lbu(data.wrapping_add(UI_DATA_COLOR_R)) as i32;
        let g = c.lbu(data.wrapping_add(UI_DATA_COLOR_G)) as i32;
        let b = c.lbu(data.wrapping_add(UI_DATA_COLOR_B)) as i32;
        let gp = c.g[GP][0] as u32;
        let scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_COLOR_SCALE)));
        let cr = FpuF32::from_i32(r) * scale;
        let cg = FpuF32::from_i32(g) * scale;
        let cb = FpuF32::from_i32(b) * scale;
        let ca = FpuF32::from_i32(a) * scale;
        c.sw(this.wrapping_add(TEXT_COLOR), cr.0 as u64);
        c.sw(this.wrapping_add(TEXT_COLOR + 4), cg.0 as u64);
        c.sw(this.wrapping_add(TEXT_COLOR + 8), cb.0 as u64);
        c.sw(this.wrapping_add(TEXT_COLOR + 0xc), ca.0 as u64);
    }
    Ok(())
}

// --- UIText_GetFont (0x003a04f0). --------------------------------------------------------------

/// `void* UIText_GetFont(UIText* text)` (0x3a04f0): the font record selected by the low two bits
/// at `+0x74` from the owner entries (`text+0x5c` -> engine `+0xd0` -> table `+0x10` -> owner
/// `+0x8`), or null when the owner is absent.
pub fn uitext_get_font(c: &mut Cpu, this: u32) -> u64 {
    let engine = rd32(c, this.wrapping_add(TEXT_ENGINE));
    let table = rd32(c, engine.wrapping_add(ENGINE_FONT_TABLE));
    let owner = rd32(c, table.wrapping_add(TABLE_OWNER));
    if owner == 0 {
        return 0;
    }
    let idx = (c.lbu(this.wrapping_add(TEXT_FLAGS)) & 3) as u32;
    let entries = rd32(c, owner.wrapping_add(OWNER_ENTRIES));
    let at = entries
        .wrapping_add(idx.wrapping_mul(FONT_ENTRY_STRIDE))
        .wrapping_add(FONT_ENTRY_VALUE);
    c.lw(at)
}

// --- UIObject_SetAnimParam (0x003a0048). -------------------------------------------------------

/// `void cUIThing::setChannelData(cUIThing* this, u16 channel, float data)` (0x3a0048): store
/// one animation channel's value into the object (position, scale, angle, colour, size, frame),
/// converting units through the `gp`-relative scale slots. Returns the old body's leftover `v0`
/// (`0` when the channel is out of range, the frame bits for channel 12, else the table base).
pub fn ui_object_set_anim_param(c: &mut Cpu, this: u32, channel: u32, data: FpuF32) -> u64 {
    let key = channel & 0xffff;
    if key >= 0x11 {
        return 0;
    }
    let table_v0 = sx(ANIM_PARAM_V0_TABLE);
    match ui_anim_channel(key, &PARAM_LITS) {
        Some(chan) => {
            let r = apply_ui_anim_channel(c, this, chan, data);
            match chan {
                UiAnimChannel::Frame => r,
                _ => table_v0,
            }
        }
        None => table_v0,
    }
}

// --- UIObject_SetAnimParams (0x003a0158). ------------------------------------------------------

/// `void cUIThing::setChannelDataKCP(cUIThing* this, u32 count, short* pairs)` (0x3a0158): apply
/// `count` (key, value) 16-bit pairs to the channel fields; keys outside `0..=16` (including
/// negative signed shorts) are skipped, values are converted `cvt.s.w` from the signed short.
pub fn ui_object_set_anim_params(c: &mut Cpu, this: u32, count_full: u64, pairs: u32) {
    if count_full == 0 {
        return;
    }
    let mut ptr = pairs;
    let mut counter: u64 = 0;
    loop {
        let value = FpuF32::from_i32(c.lh(ptr.wrapping_add(2)) as i32);
        let key_word = c.lh(ptr);
        if key_word < 0x11 {
            let key = key_word as u32;
            if let Some(chan) = ui_anim_channel(key, &PARAMS_LITS) {
                apply_ui_anim_channel(c, this, chan, value);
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

// --- UIObject_GetWorldPosition (0x003a0290). ---------------------------------------------------

/// `void cUIThing::getAbsPosition(cUIThing* this, float* out)` (0x3a0290): copy the local
/// position (`+0x44..+0x54`) to `out` and add every parent's local position along the `+0x40`
/// chain through the PS2 `add.s` order.
pub fn ui_object_get_world_position(c: &mut Cpu, this: u32, out: u32) {
    // The old body accumulates in `out` itself (read, add, store per parent), so an `out` that
    // aliases a node's position or a parent's sees the partial sums: keep that order.
    let local = [OBJ_POS_X, OBJ_POS_Y, OBJ_POS_Z].map(|o| c.bus.read32(this.wrapping_add(o)));
    for (f, v) in local.into_iter().enumerate() {
        c.bus.write32(out.wrapping_add(4 * f as u32), v);
    }
    let mut parent = rd32(c, this.wrapping_add(OBJ_PARENT));
    while parent != 0 {
        let mut add = [0u32; 3];
        for (f, slot) in add.iter_mut().enumerate() {
            *slot = c
                .bus
                .read32(parent.wrapping_add(OBJ_POS_X).wrapping_add(4 * f as u32));
        }
        for (f, v) in add.into_iter().enumerate() {
            let at = out.wrapping_add(4 * f as u32);
            let sum = FpuF32(c.bus.read32(at)) + FpuF32(v);
            c.bus.write32(at, sum.0);
        }
        parent = rd32(c, parent.wrapping_add(OBJ_PARENT));
        if parent != 0 && event_due(c) {
            deliver_event_here(c, WORLD_POS_LOOP_HEAD);
        }
    }
}

/// The owned result of `UIObject_GetWorldPosition`: the `(x, y, z)` float bits the old body
/// stores at `out` (the object's local position plus every parent's, `add.s` order). Typed
/// callers use this and keep the vector in Rust instead of lending a stack buffer.
pub fn ui_object_get_world_position_value(c: &mut Cpu, this: u32) -> [u32; 3] {
    let mut position = [
        c.bus.read32(this.wrapping_add(OBJ_POS_X)),
        c.bus.read32(this.wrapping_add(OBJ_POS_Y)),
        c.bus.read32(this.wrapping_add(OBJ_POS_Z)),
    ];

    let mut parent = rd32(c, this.wrapping_add(OBJ_PARENT));
    while parent != 0 {
        let px = FpuF32(c.bus.read32(parent.wrapping_add(OBJ_POS_X)));
        let py = FpuF32(c.bus.read32(parent.wrapping_add(OBJ_POS_Y)));
        let pz = FpuF32(c.bus.read32(parent.wrapping_add(OBJ_POS_Z)));
        position = [
            (FpuF32(position[0]) + px).0,
            (FpuF32(position[1]) + py).0,
            (FpuF32(position[2]) + pz).0,
        ];
        parent = rd32(c, parent.wrapping_add(OBJ_PARENT));
        if parent != 0 && event_due(c) {
            deliver_event_here(c, WORLD_POS_LOOP_HEAD);
        }
    }
    position
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ui_object_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_object_load(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

fn a_uiobject_get_event_thread(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = uiobject_get_event_thread(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, Ok(v));
}

fn a_ui_object_update_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_object_update_anim(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_uiobject_get_user_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = uiobject_get_user_data(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, Ok(v));
}

fn a_uiobject_set_user_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    uiobject_set_user_data(c, arg(c, 0), arg(c, 1), arg(c, 2));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ui_text_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_text_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_uitext_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uitext_load(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_uitext_get_font(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = uitext_get_font(c, arg(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_ui_object_set_anim_param(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ui_object_set_anim_param(c, arg(c, 0), arg(c, 1), farg(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_ui_object_set_anim_params(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let count = arg64(c, 1);
    ui_object_set_anim_params(c, arg(c, 0), count, arg(c, 2));
    if count != 0 {
        c.g[V0][0] = 0;
    }
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ui_object_get_world_position(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ui_object_get_world_position(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = 0;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_fe00, a_ui_object_load, "UIObject_Load"),
    (
        0x0039_ff78,
        a_uiobject_get_event_thread,
        "UIObject_GetEventThread",
    ),
    (0x003a_0000, a_ui_object_update_anim, "UIObject_UpdateAnim"),
    (
        0x003a_0318,
        a_uiobject_get_user_data,
        "UIObject_GetUserData",
    ),
    (
        0x003a_0330,
        a_uiobject_set_user_data,
        "UIObject_SetUserData",
    ),
    (0x003a_0348, a_ui_text_ctor, "UIText_ctor"),
    (0x003a_03f0, a_uitext_load, "UIText_Load"),
    (0x003a_04f0, a_uitext_get_font, "UIText_GetFont"),
    (
        0x003a_0048,
        a_ui_object_set_anim_param,
        "UIObject_SetAnimParam",
    ),
    (
        0x003a_0158,
        a_ui_object_set_anim_params,
        "UIObject_SetAnimParams",
    ),
    (
        0x003a_0290,
        a_ui_object_get_world_position,
        "UIObject_GetWorldPosition",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uithing`).
    const GATE: u32 = DATA + 0x4110;
    const MAGIC: u32 = 0x5e28_0014;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_ANIM2: u32 = 0x00;

    const OBJ: u32 = FIX + 0x1000;
    const AUX: u32 = FIX + 0x2000;
    const AUX2: u32 = FIX + 0x3000;
    const VT: u32 = FIX + 0x4000;
    const TABLE: u32 = FIX + 0x5000;
    const NODES: u32 = FIX + 0x6000;
    const OUT: u32 = FIX + 0x9000;
    const PAIRS: u32 = FIX + 0xa000;
    const ENTRIES: u32 = FIX + 0xb000;

    const ANIM_PARAM_TABLE_ADDR: u32 = 0x0049_3fe0;
    const ANIM_PARAMS_TABLE_ADDR: u32 = 0x0049_4030;
    const ANIM_PARAM_TABLE: [u32; 17] = [
        0x003a_0074,
        0x003a_007c,
        0x003a_014c,
        0x003a_00a4,
        0x003a_00b4,
        0x003a_00c4,
        0x003a_0140,
        0x003a_0148,
        0x003a_014c,
        0x003a_0084,
        0x003a_0094,
        0x003a_014c,
        0x003a_00d4,
        0x003a_0100,
        0x003a_0110,
        0x003a_0120,
        0x003a_0130,
    ];
    const ANIM_PARAMS_TABLE: [u32; 17] = [
        0x003a_019c,
        0x003a_01a4,
        0x003a_0274,
        0x003a_01cc,
        0x003a_01dc,
        0x003a_01ec,
        0x003a_0268,
        0x003a_0270,
        0x003a_0274,
        0x003a_01ac,
        0x003a_01bc,
        0x003a_0274,
        0x003a_01fc,
        0x003a_0228,
        0x003a_0238,
        0x003a_0248,
        0x003a_0258,
    ];
    const ANIM_REAL: [u32; 9] = [
        0x3c23_d70a,
        0x3c23_d70a,
        0x3c8e_e7a7,
        0x3c8e_e7a7,
        0x3c8e_e7a7,
        0x3b80_8081,
        0x3b80_8081,
        0x3b80_8081,
        0x3b80_8081,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_ui_object_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_ctor),
                ssx3_ee::s13::f_0039fb30__generated,
            );
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_object_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_load),
                ssx3_ee::s13::f_0039fe00__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_text_set_id(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_text_set_id),
                ssx3_ee::s13::f_003a1000__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_anim_apply(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_anim_apply),
                ssx3_ee::s13::f_003975e0__generated,
            );
        }
        let this = c.g[A1][0] as u32;
        let anim2 = c.bus.read32(CFG + CFG_ANIM2);
        c.bus.write32(this.wrapping_add(0x0c), anim2);
        let b = c.bus.read8(this.wrapping_add(0x10));
        c.bus.write8(this.wrapping_add(0x10), b.wrapping_add(0x33));
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_anim_advance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_anim_advance),
                ssx3_ee::s13::f_003974b0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FB30),
            fake_ui_object_ctor,
            prev_cell(fake_ui_object_ctor),
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FE00),
            fake_ui_object_load,
            prev_cell(fake_ui_object_load),
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A1000),
            fake_ui_text_set_id,
            prev_cell(fake_ui_text_set_id),
        );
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
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(CFG + CFG_ANIM2, 0);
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

    // --- UIObject_Load. ------------------------------------------------------------------------
    // No branches in the body: the virtual slot call is always made. Fixture varies the signed
    // vtable delta (0, positive, negative, 0x7ffc, i16::MIN, random), every merged flag field in
    // def+8 (bits 0..4, bit 6, bit 7, bit 9), the initial flags word at +0x14 and the id/data
    // words; call arguments and the final merged flags (returned in v0) are compared.

    pair!(
        old_ui_object_load,
        new_ui_object_load,
        ssx3_ee::s13::f_0039fe00__generated,
        a_ui_object_load
    );

    #[test]
    fn ui_object_load_boundary() {
        const ENTRY: u32 = 0x0039_fe00;
        fakes::boundary(old_ui_object_load, new_ui_object_load, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let obj = OBJ;
            let def = AUX;
            let vt = VT;
            fill(c, &mut r, obj, 0x100 / 4);
            fill(c, &mut r, def, 0x100 / 4);
            fill(c, &mut r, vt, 0x100 / 4);
            let delta: i16 = match (seed / 2) % 6 {
                0 => 0,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                4 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            c.bus.write16(vt + 0x48, delta as u16);
            c.bus.write32(vt + 0x4c, fakes::FAKE);
            c.bus.write32(obj + 8, vt);
            c.bus.write32(def + 4, r.next_u32());
            c.bus.write32(def + 8, r.next_u32());
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | obj as u64;
            c.g[A1][0] = ((r.next_u32() as u64) << 32) | def as u64;
        });
    }

    // --- UIObject_GetEventThread. --------------------------------------------------------------
    // Branches: table pointer null (0xffff) and present with signed-byte indices -128, -1, 0, 1,
    // 127 and random bytes; high bits of both incoming registers are ignored; the 16-bit table
    // word is returned zero-extended.

    pair!(
        old_get_event_thread,
        new_get_event_thread,
        ssx3_ee::s13::f_0039ff78__generated,
        a_uiobject_get_event_thread
    );

    #[test]
    fn uiobject_get_event_thread_boundary() {
        fakes::boundary_mapped(
            old_get_event_thread,
            new_get_event_thread,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_ff78);
                let obj = OBJ;
                let table = TABLE;
                fill(c, &mut r, obj, 0x100 / 4);
                fill(c, &mut r, table - 0x400, 0x800 / 4);
                let present = seed % 4 != 0;
                c.bus.write32(obj + 0x3c, if present { table } else { 0 });
                let idx = match (seed / 4) % 8 {
                    0 => 0u8,
                    1 => 1,
                    2 => 0x7f,
                    3 => 0x80,
                    4 => 0xff,
                    5 => 0xfe,
                    6 => (seed % 16) as u8,
                    _ => (seed.wrapping_mul(37) & 0xff) as u8,
                };
                let low = (r.next_u32() & !0xff) | idx as u32;
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | obj as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | low as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIObject_UpdateAnim. ------------------------------------------------------------------
    // Branches: animation pointer null (no calls) and present (Apply then Advance); the Apply
    // fake mutates +0xc and +0x10 so the reloaded animation pointer and event byte reach Advance;
    // whole incoming self is forwarded to Apply, event is masked to 16 bits; high garbage in the
    // incoming registers is ignored except where the old body forwards whole lanes.

    pair!(
        old_update_anim,
        new_update_anim,
        ssx3_ee::s13::f_003a0000__generated,
        a_ui_object_update_anim
    );

    #[test]
    fn ui_object_update_anim_boundary() {
        const ENTRY: u32 = 0x003a_0000;
        fakes::boundary(old_update_anim, new_update_anim, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let obj = OBJ;
            let anim = AUX;
            fill(c, &mut r, obj, 0x100 / 4);
            fill(c, &mut r, anim, 0x100 / 4);
            c.bus.write32(CFG + CFG_ANIM2, AUX2);
            let has_anim = seed % 2 == 0;
            c.bus.write32(obj + 0x0c, if has_anim { anim } else { 0 });
            c.bus.write8(obj + 0x10, (r.next_u32() & 0xff) as u8);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | obj as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- UIObject_GetUserData / SetUserData. ---------------------------------------------------
    // Branches: none; signed-byte slots 0, 1, -1, 127, -128, -2 and random (address before/after
    // the object, sign-extended return word), high bits of obj/slot/value ignored for addresses
    // and low-word stores.

    pair!(
        old_get_user_data,
        new_get_user_data,
        ssx3_ee::s13::f_003a0318__generated,
        a_uiobject_get_user_data
    );

    #[test]
    fn uiobject_get_user_data_boundary() {
        fakes::boundary_mapped(
            old_get_user_data,
            new_get_user_data,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_0318);
                let obj = OBJ;
                fill(c, &mut r, obj - 0x400, 0x800 / 4);
                let slot: i8 = match (seed / 2) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => -1,
                    3 => 0x7f,
                    4 => i8::MIN,
                    5 => -2,
                    6 => 2,
                    _ => seed as i8,
                };
                let low = (r.next_u32() & !0xff) | slot as u8 as u32;
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | obj as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | low as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_set_user_data,
        new_set_user_data,
        ssx3_ee::s13::f_003a0330__generated,
        a_uiobject_set_user_data
    );

    #[test]
    fn uiobject_set_user_data_boundary() {
        fakes::boundary_mapped(
            old_set_user_data,
            new_set_user_data,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_0330);
                let obj = OBJ;
                fill(c, &mut r, obj - 0x400, 0x800 / 4);
                let slot: i8 = match (seed / 2) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => -1,
                    3 => 0x7f,
                    4 => i8::MIN,
                    5 => -2,
                    6 => 2,
                    _ => seed as i8,
                };
                let low = (r.next_u32() & !0xff) | slot as u8 as u32;
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | obj as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | low as u64;
                c.g[A2][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIText_ctor. --------------------------------------------------------------------------
    // Straight line: one gated `UIObject_ctor` call with the whole incoming self/a1/a2/a3 lanes,
    // flags mask at +0x74, the field clears and the two 16-byte copies from 0x004c66c8; the
    // whole incoming self is returned in v0.

    pair!(
        old_text_ctor,
        new_text_ctor,
        ssx3_ee::s13::f_003a0348__generated,
        a_ui_text_ctor
    );

    #[test]
    fn ui_text_ctor_boundary() {
        const ENTRY: u32 = 0x003a_0348;
        fakes::boundary(old_text_ctor, new_text_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let obj = OBJ;
            fill(c, &mut r, obj, 0x200 / 4);
            c.bus.write64(
                0x004c_66c8,
                ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            );
            c.bus.write64(
                0x004c_66d0,
                ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            );
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | obj as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- UIText_Load. --------------------------------------------------------------------------
    // Branches: low-two-bit mode from data+0x20, visibility low bit from data+0x22, signed vtable
    // delta, and bit 2 of +0x74 clear (no colour write) vs set (four scaled colour words from
    // data+0x28..0x2b and the gp-relative scale slot); shared object load and text-id calls are
    // observed through gated fakes, the virtual visibility slot through the miss fake.

    pair_void!(
        old_uitext_load,
        new_uitext_load,
        ssx3_ee::s13::f_003a03f0__generated,
        a_uitext_load
    );

    #[test]
    fn uitext_load_boundary() {
        const ENTRY: u32 = 0x003a_03f0;
        fakes::boundary(old_uitext_load, new_uitext_load, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let obj = OBJ;
            let data = AUX;
            let vt = VT;
            fill(c, &mut r, obj, 0x100 / 4);
            fill(c, &mut r, data, 0x100 / 4);
            fill(c, &mut r, vt, 0x100 / 4);
            c.bus.write32(obj + 8, vt);
            let delta: i16 = match (seed / 2) % 6 {
                0 => 0,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                4 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            c.bus.write16(vt + 0xb8, delta as u16);
            c.bus.write32(vt + 0xbc, fakes::FAKE);
            let flags = r.next_u32();
            let flags = if seed % 2 == 0 { flags & !4 } else { flags | 4 };
            c.bus.write32(obj + 0x74, flags);
            c.bus.write8(data + 0x20, (r.next_u32() & 0xff) as u8);
            c.bus.write8(data + 0x22, (r.next_u32() & 0xff) as u8);
            c.bus.write32(data + 0x24, r.next_u32() | 1);
            for i in 0..4u32 {
                c.bus.write8(data + 0x28 + i, (r.next_u32() & 0xff) as u8);
            }
            let scale = if seed % 3 == 0 {
                0x3b80_8081
            } else {
                r.edge_f32()
            };
            c.bus.write32(GAME_GP.wrapping_sub(0x24f8), scale);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | obj as u64;
            c.g[A1][0] = ((r.next_u32() as u64) << 32) | data as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- UIText_GetFont. -----------------------------------------------------------------------
    // Branches: owner null (returns 0) and owner present with flags low two bits 0..3 walking the
    // engine/table/owner/entries chain to the 0xc-byte entry word (including negative values).

    pair!(
        old_get_font,
        new_get_font,
        ssx3_ee::s13::f_003a04f0__generated,
        a_uitext_get_font
    );

    #[test]
    fn uitext_get_font_boundary() {
        fakes::boundary_mapped(
            old_get_font,
            new_get_font,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_04f0);
                let obj = OBJ;
                let engine = AUX;
                let table = AUX2;
                let owner = VT;
                let entries = ENTRIES;
                fill(c, &mut r, obj, 0x100 / 4);
                fill(c, &mut r, engine, 0x100 / 4);
                fill(c, &mut r, table, 0x100 / 4);
                fill(c, &mut r, owner, 0x100 / 4);
                fill(c, &mut r, entries, 0x100 / 4);
                c.bus.write32(obj + 0x5c, engine);
                c.bus.write32(engine + 0xd0, table);
                c.bus
                    .write32(table + 0x10, if seed % 5 == 0 { 0 } else { owner });
                c.bus.write32(owner + 8, entries);
                c.bus.write8(obj + 0x74, (r.next_u32() & 0xff) as u8);
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | obj as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIObject_SetAnimParam. ----------------------------------------------------------------
    // Branches: every jump-table key 0..=16 (all plain/scaled/frame destinations), out-of-range
    // 0x11 and 0xffff (return 0), and a low-32 value 0x10000 whose low 16 bits are key 0; each
    // scaled key reads its gp-relative scale slot (real values on even seeds, edge floats on odd
    // seeds), channel 12 truncates edge/negative/positive floats to 6 bits, and the old v0
    // (table base for plain/scaled/no-op keys, frame bits for key 12, 0 out of range) is compared.

    pair!(
        old_set_anim_param,
        new_set_anim_param,
        ssx3_ee::s13::f_003a0048__generated,
        a_ui_object_set_anim_param
    );

    #[test]
    fn ui_object_set_anim_param_boundary() {
        const ENTRY: u32 = 0x003a_0048;
        fakes::boundary_mapped(
            old_set_anim_param,
            new_set_anim_param,
            320,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                for (i, entry) in ANIM_PARAM_TABLE.iter().enumerate() {
                    put32(c, ANIM_PARAM_TABLE_ADDR + 4 * i as u32, *entry);
                }
                for (i, &lit) in PARAM_LITS.iter().enumerate() {
                    let val = if seed % 2 == 0 {
                        ANIM_REAL[i]
                    } else {
                        r.edge_f32()
                    };
                    c.bus.write32(GAME_GP.wrapping_sub(lit), val);
                }
                let obj = OBJ;
                fill(c, &mut r, obj, 0x100 / 4);
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | obj as u64;
                let key = match seed % 20 {
                    0..=16 => (seed % 20) as u32,
                    17 => 0x11,
                    18 => 0x1_0000,
                    _ => 0xffff,
                };
                let low = (r.next_u32() & !0xffff) | (key & 0xffff);
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | low as u64;
                c.f[12] = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(300.0)
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIObject_SetAnimParams. ---------------------------------------------------------------
    // Branches: count 0 (no pairs, incoming v0 unchanged) and 1..4 pairs; every key 0..=16 plus
    // invalid 0x11, 0x12, 0x8000, 0xffff and 0x1234; random signed short values; GP-relative scale
    // slots real/edge. The old jump-table entry dispatch is internal to the same function range
    // and folded into the native loop, so its trace entries are dropped by the map.

    pair!(
        old_set_anim_params,
        new_set_anim_params,
        old_set_anim_params_body,
        a_ui_object_set_anim_params
    );

    /// The jump-table fragments the old body runs (`docs/porting/fragments.tsv`: the case labels
    /// 0x3a019c..0x3a0270 and the loop footer 0x3a0274). The game's slot table points them at the
    /// halting `fragment_unreachable`, as nothing typed reaches them; the old run gets their
    /// generated bodies back for its duration.
    const ANIM_PARAMS_FRAGMENTS: [u32; 15] = [
        0x003a_019c,
        0x003a_01a4,
        0x003a_01ac,
        0x003a_01bc,
        0x003a_01cc,
        0x003a_01dc,
        0x003a_01ec,
        0x003a_01fc,
        0x003a_0228,
        0x003a_0238,
        0x003a_0248,
        0x003a_0258,
        0x003a_0268,
        0x003a_0270,
        0x003a_0274,
    ];

    /// Runs `old` with the generated bodies in the slots of `fragments`, and puts the slots back.
    fn with_generated_fragments(c: &mut Cpu, fragments: &[u32], old: fn(&mut Cpu)) {
        let saved: Vec<(u32, fn(&mut Cpu))> = fragments
            .iter()
            .map(|&at| (at, ssx3_ee::get_override(at).expect("fragment slot")))
            .collect();
        for &at in fragments {
            let body = ssx3_ee::generated_body(at).expect("fragment body");
            assert!(ssx3_ee::set_override(at, body));
        }
        old(c);
        for (at, f) in saved {
            assert!(ssx3_ee::set_override(at, f));
        }
    }

    fn old_set_anim_params_body(c: &mut Cpu) {
        with_generated_fragments(
            c,
            &ANIM_PARAMS_FRAGMENTS,
            ssx3_ee::s13::f_003a0158__generated,
        );
    }

    fn anim_params_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let target = r[0] as u32;
        if (0x003a_0158..0x003a_0290).contains(&target) {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    #[test]
    fn ui_object_set_anim_params_boundary() {
        const ENTRY: u32 = 0x003a_0158;
        fakes::boundary_mapped(
            old_set_anim_params,
            new_set_anim_params,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.hooks.jump_out = ssx3_ps2::machine::jump_out;
                for (i, entry) in ANIM_PARAMS_TABLE.iter().enumerate() {
                    put32(c, ANIM_PARAMS_TABLE_ADDR + 4 * i as u32, *entry);
                }
                for (i, &lit) in PARAMS_LITS.iter().enumerate() {
                    let val = if seed % 2 == 0 {
                        ANIM_REAL[i]
                    } else {
                        r.edge_f32()
                    };
                    c.bus.write32(GAME_GP.wrapping_sub(lit), val);
                }
                let obj = OBJ;
                let pairs = PAIRS;
                fill(c, &mut r, obj, 0x100 / 4);
                fill(c, &mut r, pairs, 0x40 / 4);
                let keys: [u16; 22] = [
                    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 0x11, 0x12, 0x8000,
                    0xffff, 0x1234,
                ];
                let count = if seed % 7 == 0 {
                    0u32
                } else {
                    1 + (seed / 7) % 4
                };
                for i in 0..4u32 {
                    let key = keys[((seed as usize) * 4 + i as usize) % keys.len()];
                    let val = (r.next_u32() & 0xffff) as u16;
                    c.bus.write16(pairs + 4 * i, key);
                    c.bus.write16(pairs + 4 * i + 2, val);
                }
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | obj as u64;
                c.g[A1][0] = count as u64;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | pairs as u64;
            },
            anim_params_map,
            &[],
        );
    }

    // --- UIObject_GetWorldPosition. ------------------------------------------------------------
    // Branches: chain depths 0..=4 (zero to four parent iterations) and output aliasing the
    // local position of node 0 or node 1 (the old reads/writes keep their order); edge-case floats
    // exercise the PS2 add order. The loop back-edge event check is not due in the 60 Hz fixture.

    pair!(
        old_world_pos,
        new_world_pos,
        ssx3_ee::s13::f_003a0290__generated,
        a_ui_object_get_world_position
    );

    #[test]
    fn ui_object_get_world_position_boundary() {
        const ENTRY: u32 = 0x003a_0290;
        fakes::boundary_mapped(
            old_world_pos,
            new_world_pos,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let depth = seed % 5;
                let node = |k: u32| NODES + 0x100 * k;
                fill(c, &mut r, NODES, 0x500 / 4);
                fill(c, &mut r, OUT, 0x20 / 4);
                for k in 0..=depth {
                    let n = node(k);
                    for f in 0..3u32 {
                        let bits = if (seed + k + f) % 3 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(1000.0)
                        };
                        c.bus.write32(n + 0x44 + 4 * f, bits);
                    }
                    let parent = if k == depth { 0 } else { node(k + 1) };
                    c.bus.write32(n + 0x40, parent);
                }
                let out = match (seed / 5) % 4 {
                    0 => OUT,
                    1 => node(0) + 0x44,
                    2 if depth >= 1 => node(1) + 0x44,
                    _ => OUT,
                };
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | node(0) as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | out as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
