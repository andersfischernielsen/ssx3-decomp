//! n46 part E: `cOVStateHUD1P::Render` (0x1ec3f8), the one-player race HUD, as typed native Rust.
//!
//! The old register-level body (`crates/ssx3-game/src/game/fe/ovstatehud.rs` L895..9440, twin
//! `generated/ee/s04` `f_001ec3f8__generated`) is one 0x470-byte frame and a goto-style loop over
//! blocks. Here it is a context value ([`HudRender`]: what the old frame kept at `0x320..0x350`
//! and in `f25..f29`), the prologue, the meter loop, the item loop with a `match` on the item kind
//! (the jump table at `0x46ec70`), and the message tail. The item arms, the after-items block and
//! the tail live in five part files (`hud_render_meters`, `_sprites`, `_combos`, `_misc`,
//! `_after`), written against the helpers of this file. The plan is
//! `target/gate/native/n45/hud/map.md`.
//!
//! Rules every part follows (so the call logs of the boundary oracle match):
//!
//! - Callees the old body calls through the call table stay calls by address ([`call`],
//!   [`call_stack`]), with every argument register the old body set: the HUD draws that only take
//!   inputs (`HUD_DrawSprite`, `HUD_DrawRect`, `Font_DrawText`, the time, panel, pip, hint, meter,
//!   race-time and status draws), the BE library, `FE_FormatMoney`, `WScriptMan` and the virtual
//!   calls. A vector they read through a pointer is written by typed code into scratch lent to
//!   that one call (`scratch::lend`).
//! - Producers whose output the old body read back from its frame are owned results: the element
//!   getters and `HUD_AlignElemPos` (`hud_elements::*_value`), `Font_MeasureText`
//!   (`measure_text_value`), `HUD_GetElemColorRotated` (`hud_get_elem_color_rotated_value`),
//!   `sprintf` ([`sprintf_text`]), and the three rect-returning text draws ([`draw_text_elem_rect`],
//!   [`draw_text_lerp_rect`], `hud_draw_wrapped_text_w_rect`). Nothing a callee wrote is read back
//!   from the stack.
//!
//! The guest objects (the HUD state, the fonts, the element tables, the render-state stack, the
//! meters, the riders and their item lists) keep their layout and are read at the old body's
//! points through named offsets. `GameModule` and `Ai` are typed structs
//! (`ssx3_game_base::race`): read through `c.read_object`. Floats go through the PS2 float
//! helpers ([`FpuF32`]) wherever the value reaches guest memory or a compare. No cycles are
//! charged, no frame is opened, no saved registers are kept.
//!
//! Not reproduced on purpose: the 0x288-byte stack copy of the option block at `0x535610` (only
//! its first word was ever read: it is read in place), the saved-register spills and the old
//! frame. `UNIT` (1, 1) and the shadow colour (1, 0, 0, 0) are constants lent per call.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::festates_4::hud_draw as text_elem_draw;
use crate::festatesskip_2::{self as hud_text, set_draw_layer};
use crate::hud_elements::{
    align_elem_position_value, elem_colour_value, elem_position_value, elem_scale_value,
    elem_size_value,
};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, T3, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::hud::read_hud;
use ssx3_game_base::race::{Ai, GameModule, HudFx, read_hud_fx, read_metrix, read_rider};
use ssx3_game_base::replay::{is_playback, replay_state};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::view_man::view_count;
use ssx3_game_sys::printf::sprintf_guest_format;

pub use crate::festatesskip_2::{Rect, Wrapped};
pub use ssx3_game_sys::printf::Arg;

/// A call into register-level code that can unwind.
pub type Res<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Addresses.

/// The function itself.
pub const ENTRY: u32 = 0x001e_c3f8;

/// Callees (by address; the old body's call table).
pub const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
pub const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
pub const BE_GET_RIDER_DISPLAY_NAME: u32 = 0x0014_ee58;
pub const FE_FORMAT_MONEY: u32 = 0x0019_8af0;
pub const TRICK_BUILD_NAME: u32 = 0x0011_6950;
pub const HUD_GET_ELEM_COLOR: u32 = 0x001e_91a8;
pub const HUD_GET_ELEM_COLOR_ROTATED: u32 = 0x001e_91d0;
pub const HUD_GET_ELEM_POS: u32 = 0x001e_91f8;
pub const HUD_GET_ELEM_SIZE: u32 = 0x001e_9220;
pub const HUD_GET_ELEM_SCALE: u32 = 0x001e_9290;
pub const HUD_DRAW_ICON_TEXT: u32 = 0x001e_95a0;
pub const HUD_ALIGN_ELEM_POS: u32 = 0x001f_10f8;
pub const HUD_DRAW_SPRITE: u32 = 0x001f_1190;
pub const HUD_DRAW_RECT: u32 = 0x001f_1338;
pub const HUD_DRAW_WOBBLE_TEXT: u32 = 0x001f_14b0;
pub const HUD_DRAW_TIME_ELEM: u32 = 0x001f_16c0;
pub const HUD_DRAW_TIME: u32 = 0x001f_1840;
pub const HUD_DRAW_TEXT_ELEM: u32 = 0x001f_1b30;
pub const HUD_DRAW_TEXT_LERP: u32 = 0x001f_1e28;
pub const HUD_DRAW_TEXT_ELEM_W: u32 = 0x001f_22e8;
pub const HUD_DRAW_WRAPPED_TEXT: u32 = 0x001f_2aa0;
pub const HUD_DRAW_WRAPPED_TEXT_W: u32 = 0x001f_2db0;
pub const DRAW_PROGRESS_METER: u32 = 0x0020_eda0;
pub const DRAW_PROGRESS_METER_MP: u32 = 0x0020_fb40;
pub const HUD_DRAW_METER_BAR: u32 = 0x0021_d1a0;
pub const HUD_DRAW_CONTROL_HINT: u32 = 0x0021_d9a0;
pub const HUD_DRAW_RIDER_INDICATOR: u32 = 0x0021_e1b0;
pub const HUD_ALIGN_X: u32 = 0x0021_e750;
pub const HUD_ALIGN_Y: u32 = 0x0021_e7a8;
pub const HUD_DRAW_STRETCHED_PANEL: u32 = 0x0021_e7e0;
pub const HUD_DRAW_POSITION_PANEL: u32 = 0x0021_ed48;
pub const HUD_DRAW_PIP_METER: u32 = 0x0021_f338;
pub const DRAW_RACE_TIME: u32 = 0x0021_f660;
pub const DRAW_COLLECTED_COUNT: u32 = 0x0021_f9b0;
pub const DRAW_MISSION_STATUS: u32 = 0x0021_fd38;
pub const HUD_DRAW_SPEEDOMETER: u32 = 0x0022_00c0;
pub const HUD_DRAW_FADING_TEXT: u32 = 0x0022_04a0;
pub const HUD_DRAW_OPTION_ICON_TEXT: u32 = 0x0022_0ad0;
pub const WSCRIPTMAN_GET_HUD_TARGET_HEIGHT: u32 = 0x0030_9ba8;
pub const STR_HASH: u32 = 0x0031_7670;
pub const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;
pub const FONT_DRAW_TEXT_W: u32 = 0x0039_1e30;
pub const FONT_MEASURE_TEXT: u32 = 0x0039_1fb0;
pub const FONT_MEASURE_TEXT_W: u32 = 0x0039_21f0;
pub const FONT_FIND_LINE_BREAK: u32 = 0x0039_2430;
pub const FONT_FIND_LINE_BREAK_W: u32 = 0x0039_2680;
pub const FONT_DRAW_TEXT_CENTERED: u32 = 0x0039_2908;
pub const STRCPY: u32 = 0x0041_66f4;
pub const SPRINTF: u32 = 0x0041_7828;

/// The two element tables (`HudElemDef[0x50]`, `.data`): one player, two players.
pub const LAYOUT_1P: u32 = 0x0047_68b0;
pub const LAYOUT_2P: u32 = 0x0047_73f0;
/// The item-kind jump table of the old body (`.rodata`, 52 words): the `match` in [`dispatch`].
pub const ITEM_JUMP_TABLE: u32 = 0x0046_ec70;
/// The 512-entry sine table the pulses index (`.bss`, filled at boot).
pub const SINE: u32 = 0x0050_4fb8;
/// The default render-state record (`.bss`, 0x14 bytes) and the state table slot 0x110 gets.
pub const RENDER_STATE_TEMPLATE: u32 = 0x0050_1420;
pub const RENDER_STATE_TABLE: u32 = 0x004f_f1a0;
/// The option interface block: its first word says whether the race HUD options are hidden.
pub const OPTIONS: u32 = 0x0053_5610;
/// The progress-meter gate word (after-items).
pub const PROGRESS_GATE: u32 = 0x0053_4b30;
/// The colour of the text-A backing rect.
pub const COLOUR_TEXT_A_BACK: u32 = 0x004c_87c8;

/// gp-relative globals.
pub const GP_SKIP_RENDER: i32 = 0x1450;
pub const GP_UI: i32 = -0x854;
pub const GP_APP: i32 = -0x848;
pub const GP_WSCRIPTMAN: i32 = 0xce8;
pub const GP_NET: i32 = -0x204;
/// `.lit4`: the item-24 pulse (4π, 512/2π, amplitude 0.2).
pub const GP_PULSE_K1: i32 = -0x5704;
pub const GP_PULSE_K2: i32 = -0x5700;
pub const GP_PULSE_AMP: i32 = -0x56fc;

/// The UI object (`*(gp - 0x854)`): its render-state stack pointer and vtable.
pub mod ui {
    pub const RENDER_STATE: u32 = 0xe84;
    pub const VTABLE: u32 = 0x10d8;
    /// One render-state record.
    pub const RECORD: u32 = 0x14;
    /// The record word with the blend/test bit fields and the one with the layer bits.
    pub const RECORD_BITS: u32 = 0x4;
    pub const RECORD_LAYER: u32 = 0x8;
    pub const RECORD_LAST: u32 = 0x10;
    /// Virtual slots (byte offsets of `{i16 delta; i16; u32 fn}`).
    pub const SLOT_WIDTH: u32 = 0x50;
    pub const SLOT_HEIGHT: u32 = 0x58;
    pub const SLOT_PUSH_VIEW: u32 = 0xa8;
    pub const SLOT_POP_VIEW: u32 = 0xb0;
    pub const SLOT_ORTHO: u32 = 0xb8;
    pub const SLOT_VIEWPORT: u32 = 0xd0;
    pub const SLOT_PUSH_STATE: u32 = 0xf8;
    pub const SLOT_POP_STATE: u32 = 0x100;
    pub const SLOT_SET_STATE: u32 = 0x110;
}

/// The application object (`*(gp - 0x848)`).
pub mod app {
    pub const GAME: u32 = 0x84;
    pub const STRINGS: u32 = 0x8c;
    pub const GOAL: u32 = 0xc0;
}

/// `cOVStateHUD1P` fields.
pub mod hud {
    /// The two meters (`HUDMeter`, 0x8c bytes each).
    pub const METERS: u32 = 0x48;
    pub const METER_STRIDE: u32 = 0x8c;
    pub const SLIDE_TIMER: u32 = 0x190;
    pub const MESSAGE_TIMER: u32 = 0x3c0;
    pub const MESSAGE_ID: u32 = 0x3c4;
    pub const MESSAGE_PARAM: u32 = 0x3c8;
    pub const FLAGS: u32 = 0x3cc;
    pub const HOLD_A: u32 = 0x3d4;
    pub const HOLD_B: u32 = 0x3d8;
    /// The wide font and the HUD font.
    pub const FONT_W: u32 = 0x428;
    pub const FONT: u32 = 0x42c;
    /// The one-player and two-player meter segment and hint segment objects.
    pub const SEG_1P: u32 = 0x53c;
    pub const SEG_2P: u32 = 0x544;
    pub const SEG2_1P: u32 = 0x54c;
    pub const SEG2_2P: u32 = 0x554;
    /// The two wide texts of the prologue.
    pub const TEXT_A: u32 = 0x944;
    pub const TEXT_B: u32 = 0xa48;
    pub const OPTION_ICON_T: u32 = 0xc94;
    /// FLAGS bits the prologue tests.
    pub const FLAG_FADING_TEXT: u64 = 0x10000;
    pub const FLAG_TEXT_A: u64 = 0x20000;
    pub const FLAG_TEXT_B: u64 = 0x40000;
    /// The element indexes of the two texts.
    pub const TEXT_A_ELEM: u64 = 0x3e;
    pub const TEXT_B_ELEM: u64 = 0x3f;
}

/// `HUDMeter` fields.
pub mod meter {
    pub const PLAYER: u32 = 0x0;
    pub const CLEAR: u32 = 0x80;
    pub const SET: u32 = 0x84;
    pub const STYLE: u32 = 0x88;
    /// F bit: draw the race time (style 1 or 2).
    pub const FLAG_RACE_TIME: u64 = 0x100000;
}

/// The rider's HUD screen: its item list.
pub mod screen {
    pub const ITEMS: u32 = 0x1b0;
    pub const COUNT: u32 = 0x1b4;
}

/// One HUD item record (0x9c bytes).
pub mod item {
    pub const STRIDE: u32 = 0x9c;
    pub const KIND: u32 = 0x0;
    pub const DURATION: u32 = 0x4;
    pub const ELAPSED: u32 = 0x8;
    pub const COUNT: u32 = 0xc;
    pub const PARAM: u32 = 0x10;
    pub const VALUE: u32 = 0x14;
    pub const TEXT: u32 = 0x18;
    /// The kind of item 24 (`+0xea0`) decides the head's pulse; items of this kind are never
    /// dispatched.
    pub const PULSE_KIND: u64 = 0x34;
    pub const PULSE_ITEM: u32 = 24 * STRIDE;
    /// Kinds at or above this go straight to the loop end.
    pub const KINDS: u64 = 0x34;
}

/// A `HudElemDef` (0x24 bytes).
pub mod elem {
    pub const STRIDE: u32 = 0x24;
    pub const ALIGN_H: u32 = 0x20;
    pub const ALIGN_V: u32 = 0x21;
    pub const LAYER: u32 = 0x22;
}

/// Font fields the fixtures write raw.
#[cfg(test)]
mod font {
    pub const LINE_HEIGHT: u32 = 0x14;
    pub const OFFSET: u32 = 0x28;
    pub const BASE_SCALE: u32 = 0x30;
    pub const SCALE: u32 = 0x38;
}

pub const ONE: FpuF32 = FpuF32::ONE;
pub const ZERO: FpuF32 = FpuF32::ZERO;
pub const TWO: FpuF32 = FpuF32(0x4000_0000);
/// `(1, 1)`: the scale the old body kept at `sp + 0x30` and lent read-only.
pub const UNIT: [FpuF32; 2] = [ONE, ONE];
/// `(1, 0, 0, 0)`: the font shadow colour the old body kept at `sp + 0x40`.
pub const SHADOW: [FpuF32; 4] = [ONE, ZERO, ZERO, ZERO];

// ---------------------------------------------------------------------------------------------
// The context.

/// What the old body keeps across item arms: its frame words `0x320..0x350` and `f25..f29`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HudRender {
    /// `s6`: the HUD (the incoming `a0`, whole: passed on unchanged where the old body passed
    /// `s6`).
    pub this: u64,
    /// `0x320`: the number of players (sign-extended word).
    pub players: i64,
    /// `0x324`: the element table (`0x4768b0` / `0x4773f0`).
    pub layout: u64,
    /// `0x328`, `0x32c`: the meter segment and the hint segment (`this + 0x53c/0x544`,
    /// `this + 0x54c/0x554`).
    pub seg: u64,
    pub seg2: u64,
    /// `0x330`: the race HUD options are hidden (no items, no after-items, no FLAGS draws).
    pub options_hidden: bool,
    /// `0x334`: the meter index (0, 1), passed whole as the "screen" argument of most helpers.
    pub m: u64,
    /// `0x338`: the meter (`this + 0x48 + m * 0x8c`).
    pub meter: u64,
    /// `0x33c`: the next position-panel row (reset per meter; A4/A22 advance it, the
    /// after-items read it; users sign-extend the low byte).
    pub panel_row: u64,
    /// `0x340`, `0x344`: the meter's rider and its HUD screen.
    pub player: u64,
    pub screen: u64,
    /// `0x348`: the effective flags `F` (sign-extended word).
    pub flags: u64,
    /// `0x34c`: the RECOVERED item was seen (A23; the after-items hint icon).
    pub recovered: bool,
    /// `0x350`: the banner text (A20; drawn in the after-items).
    pub banner: u64,
    /// `f25`: the item-24 pulse.
    pub pulse: FpuF32,
    /// `f26`: the control-hint time (-1; A23 sets `t`, A24 sets 0).
    pub hint_t: FpuF32,
    /// `f27`: item 24's progress (-1 when it is of the pulse kind; A3 and A25 read it).
    pub item24_t: FpuF32,
    /// `f28`: the control-hint fill (0; A23 sets 1, A24 sets `t`).
    pub hint_fill: FpuF32,
    /// `f29`: the collect progress (1; A21 sets `t`; the after-items' collected count).
    pub collect_t: FpuF32,
}

/// One item record (0x9c bytes at `screen.items + index * 0x9c`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Item {
    /// `0x354`: its index.
    pub index: u64,
    /// `s4`: its address (0 when the screen has no item list).
    pub at: u64,
    /// `+0`: its kind (below 0x34: dispatched).
    pub kind: u32,
    /// `f22`: `elapsed / duration` (`+8 / +4`).
    pub t: FpuF32,
    /// `0x358`: the text (`+0x18`, a char array).
    pub text: u64,
    /// `0x35c`, `0x360`: `+0x0c` and `+0x10` (sign-extended words).
    pub count: i64,
    pub param: i64,
    /// `+0x14` (sign-extended word).
    pub value: i64,
}

// ---------------------------------------------------------------------------------------------
// Small helpers.

/// `base + field` as a guest address.
pub fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + field` sign-extended into a whole register (an interior pointer).
pub fn sub(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

/// `lw base+field`, sign-extended.
pub fn word(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// The screen's item list (`metrix.hu_dfx`), sign-extended like `lw`.
fn screen_items(c: &mut Cpu, screen: u64) -> u64 {
    sx(read_metrix(c, screen as u32, |x| x.hu_dfx))
}

/// The screen's item count (`metrix.num_hu_dfx`), sign-extended like `lw`.
fn screen_count(c: &mut Cpu, screen: u64) -> u64 {
    read_metrix(c, screen as u32, |x| x.num_hu_dfx) as i64 as u64
}

/// The HUD's `mRenderFlags`, sign-extended like `lw`.
fn render_flags(c: &mut Cpu, this: u64) -> u64 {
    sx(read_hud(c, this as u32, |h| h.render_flags))
}

/// The HUD's hold words `mbHideHUD` and `mHideHUDOV`, sign-extended like `lw`.
fn hold_words(c: &mut Cpu, this: u64) -> (u64, u64) {
    read_hud(c, this as u32, |h| {
        (h.hide_hud as i64 as u64, h.hide_hud_ov as i64 as u64)
    })
}

/// `lwc1 base+field`.
pub fn float(c: &mut Cpu, base: u64, field: u32) -> FpuF32 {
    FpuF32(c.lwu(at(base, field)) as u32)
}

/// `swc1 base+field`.
pub fn put_float(c: &mut Cpu, base: u64, field: u32, value: FpuF32) {
    c.sw(at(base, field), u64::from(value.0));
}

/// `gp + offset`.
pub fn gp_addr(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended.
pub fn gp_word(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_addr(c, offset);
    c.lw(address)
}

/// `lwc1 gp+offset`: a `.lit4` constant.
pub fn gp_float(c: &mut Cpu, offset: i32) -> FpuF32 {
    let address = gp_addr(c, offset);
    FpuF32(c.lwu(address) as u32)
}

/// Floats written at `address` (scratch lent to one call).
pub fn lend_floats(c: &mut Cpu, address: u32, values: &[FpuF32]) {
    for (i, v) in values.iter().enumerate() {
        c.sw(address.wrapping_add(4 * i as u32), u64::from(v.0));
    }
}

/// Stop with a message: a state the old body never checked and the game never reaches.
pub fn halt<T>(c: &mut Cpu, message: &str) -> Res<T> {
    (c.hooks.fatal)(c, ENTRY, message);
    Err(Unwound)
}

/// The element `index` of the context's table: `layout + index * 0x24` (32-bit, sign-extended).
pub fn elem(r: &HudRender, index: u32) -> u64 {
    sx((r.layout as u32).wrapping_add(index.wrapping_mul(elem::STRIDE)))
}

/// The draw-layer bits (5..9) of the current render-state record (`*(UI + 0xe84) + 8`):
/// `(w & !0x3e0) | ((layer << 5) & 0x3e0)` of the low word of `layer` (a sign-extended byte or
/// that byte plus an offset).
pub fn set_layer(c: &mut Cpu, layer: u64) {
    set_draw_layer(c, layer);
}

/// The font's shadow offset (`font + 0x28`, the old body's 8-byte store).
pub fn font_offset(c: &mut Cpu, font: u64, x: FpuF32, y: FpuF32) {
    with_font(c, font as u32, |f| {
        f.shadow_offset = [x.to_f32(), y.to_f32()]
    });
}

/// The font's effective scale: `font + 0x38/0x3c = font + 0x30/0x34 * s` (both bases read
/// first, as the old body did).
pub fn font_scale(c: &mut Cpu, font: u64, s: [FpuF32; 2]) {
    let [x, y] = read_font(c, font as u32, |f| f.base_scale).map(FpuF32::from_f32);
    with_font(c, font as u32, |f| {
        f.scale = [(x * s[0]).to_f32(), (y * s[1]).to_f32()];
    });
}

/// The font's colour (16 bytes at `font + 0x40`).
pub fn font_colour(c: &mut Cpu, font: u64, colour: [FpuF32; 4]) {
    with_font(c, font as u32, |f| f.color = colour.map(FpuF32::to_f32));
}

/// The font's shadow colour (16 bytes at `font + 0x50`).
fn font_shadow(c: &mut Cpu, font: u64, colour: [FpuF32; 4]) {
    with_font(c, font as u32, |f| {
        f.shadow_color = colour.map(FpuF32::to_f32)
    });
}

/// The sine-table bounce the old body inlines (`k1`, `k2`, `amp` are gp offsets of `.lit4`
/// constants), in its op order: `i = cvt.w.s((x * k1) * k2) & 0x1ff`,
/// `p = ((SINE[i] * amp) * (1 - x * x)) + 1`.
pub fn pulse(c: &mut Cpu, x: FpuF32, k1: i32, k2: i32, amp: i32) -> FpuF32 {
    let k1 = gp_float(c, k1);
    let k2 = gp_float(c, k2);
    let amp = gp_float(c, amp);
    let phase = (x * k1) * k2;
    let fade = ONE - x * x;
    let index = (phase.to_i32() as u32) & 0x1ff;
    let sine = FpuF32(c.lwu(SINE.wrapping_add(index << 2)) as u32);
    ((sine * amp) * fade) + ONE
}

/// A 16-byte colour constant (`.bss`).
pub fn colour_at(c: &mut Cpu, addr: u32) -> [FpuF32; 4] {
    [0u32, 4, 8, 12].map(|i| FpuF32(c.lwu(addr.wrapping_add(i)) as u32))
}

/// `a + (b - a) * k` per lane (FPU ops in that order).
pub fn lerp_colour(a: [FpuF32; 4], b: [FpuF32; 4], k: FpuF32) -> [FpuF32; 4] {
    [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * k)
}

/// The argument registers in order.
const ARGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

/// A guest call with up to eight whole-register words in `a0..a3, t0..t3` (the unlisted ones
/// zeroed), floats in `f12, f13, ...` (the unlisted ones untouched) and words at `sp + 0, 8, ...`
/// (an outgoing area below the current `sp`). Returns the whole `v0`.
pub fn call_stack(
    c: &mut Cpu,
    target: u32,
    regs: &[u64],
    fregs: &[FpuF32],
    stack: &[u64],
) -> Res<u64> {
    assert!(regs.len() <= 8, "at most eight register arguments");
    for (i, f) in fregs.iter().enumerate() {
        c.f[12 + i] = f.0;
    }
    let go = |c: &mut Cpu| -> Res<u64> {
        for (i, reg) in ARGS.into_iter().enumerate() {
            c.g[reg][0] = regs.get(i).copied().unwrap_or(0);
        }
        call_ptr(c, target, JOB_RA)?;
        Ok(c.g[V0][0])
    };
    if stack.is_empty() {
        go(c)
    } else {
        let bytes = (8 * stack.len() as u32 + 15) & !15;
        lend(c, bytes, |c, out| {
            for (k, w) in stack.iter().enumerate() {
                c.sd(out.wrapping_add(8 * k as u32), *w);
            }
            go(c)
        })
    }
}

/// [`call_stack`] with register words only.
pub fn call(c: &mut Cpu, target: u32, regs: &[u64]) -> Res<u64> {
    call_stack(c, target, regs, &[], &[])
}

/// A virtual call on the UI object (`*(gp - 0x854)`): slot `off` of the table at `UI + 0x10d8`
/// is `{i16 delta; i16; u32 fn}`, called with `a0 = UI + delta` and `args` in `a1...`.
fn ui_vcall(c: &mut Cpu, off: u32, args: &[u64]) -> Res<u64> {
    let gui = gp_word(c, GP_UI);
    let table = word(c, gui, ui::VTABLE);
    let delta = c.lh(at(table, off));
    let target = c.lw(at(table, off + 4)) as u32;
    let mut regs = vec![sx((gui as u32).wrapping_add(delta as u32))];
    regs.extend_from_slice(args);
    call(c, target, &regs)
}

/// The owned `sprintf`: the formatted bytes (no NUL) of the format at `fmt` (guest memory).
pub fn sprintf_text(c: &mut Cpu, fmt: u32, args: &[Arg]) -> Vec<u8> {
    sprintf_guest_format(c, fmt, args)
}

/// `bytes` and a NUL in scratch lent to `f` (a text a callee reads through a pointer).
pub fn with_text<T>(c: &mut Cpu, bytes: &[u8], f: impl FnOnce(&mut Cpu, u64) -> Res<T>) -> Res<T> {
    let size = (bytes.len() as u32 + 16) & !15;
    lend(c, size, |c, buffer| {
        for (i, b) in bytes.iter().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), u64::from(*b));
        }
        c.sb(buffer.wrapping_add(bytes.len() as u32), 0);
        f(c, sx(buffer))
    })
}

// ---------------------------------------------------------------------------------------------
// The text draws.

/// The arguments of `HUD_DrawTextElem(this, font, layout, idx, text, x, scale*, offset*,
/// [colour*, rect*, align, valign])` as values.
#[derive(Clone, Copy, Debug)]
pub struct TextElem {
    pub font: u64,
    pub idx: u64,
    pub text: u64,
    /// The word the alignment gets as its last argument (`M`, `M | 2`, 0, ...).
    pub x: u64,
    pub scale: Option<[FpuF32; 2]>,
    pub offset: Option<[FpuF32; 2]>,
    pub colour: Option<[FpuF32; 4]>,
    /// The alignment overrides (`0x7f`: the element's byte; other values sign-extended words).
    pub align: u64,
    pub valign: u64,
}

fn text_elem_args(r: &HudRender, a: &TextElem) -> text_elem_draw::TextElem {
    text_elem_draw::TextElem {
        hud: r.this,
        font: a.font,
        elems: r.layout,
        index: a.idx,
        text: a.text,
        x: a.x,
        scale: a.scale,
        offset: a.offset,
        colour: a.colour,
        align: a.align,
        flags: a.valign,
    }
}

/// `HUD_DrawTextElem` with a null rect (the owned draw of `festates_4::hud_draw`).
pub fn draw_text_elem(c: &mut Cpu, r: &HudRender, a: &TextElem) -> Res<()> {
    let args = text_elem_args(r, a);
    text_elem_draw::hud_draw_text_elem_value(c, &args).map(|_| ())
}

/// `HUD_DrawTextElem` with an owned rect: `[x, y, width, height]` (the rect's guest layout).
pub fn draw_text_elem_rect(c: &mut Cpu, r: &HudRender, a: &TextElem) -> Res<[FpuF32; 4]> {
    let args = text_elem_args(r, a);
    text_elem_draw::hud_draw_text_elem_value(c, &args)
}

/// The arguments of `HUD_DrawTextLerp(this, font, layout, i1, i2, text, x, scale*, f12 t,
/// [offset*, colour*, rect*, align, valign])` as values.
#[derive(Clone, Copy, Debug)]
pub struct TextLerp {
    pub font: u64,
    pub i1: u64,
    pub i2: u64,
    pub text: u64,
    pub x: u64,
    pub scale: Option<[FpuF32; 2]>,
    pub t: FpuF32,
    pub offset: Option<[FpuF32; 2]>,
    pub colour: Option<[FpuF32; 4]>,
    pub align: u64,
    pub valign: u64,
}

/// The owned `HUD_DrawTextLerp` (`festatesskip_2::hud_draw_text_lerp_rect`): its vectors are
/// written into scratch lent to that one draw (it reads them through pointers).
fn text_lerp(c: &mut Cpu, r: &HudRender, a: &TextLerp) -> Res<Rect> {
    lend(c, 0x30, |c, buffer| {
        let lend2 = |c: &mut Cpu, off: u32, v: Option<[FpuF32; 2]>| match v {
            Some(v) => {
                lend_floats(c, buffer + off, &v);
                sx(buffer + off)
            }
            None => 0,
        };
        let scale = lend2(c, 0, a.scale);
        let offset = lend2(c, 0x10, a.offset);
        let colour = match a.colour {
            Some(v) => {
                lend_floats(c, buffer + 0x20, &v);
                sx(buffer + 0x20)
            }
            None => 0,
        };
        let args = hud_text::TextLerp {
            t: a.t,
            hud: r.this,
            font: a.font,
            elems: r.layout,
            index_a: a.i1,
            index_b: a.i2,
            text: a.text,
            x: a.x,
            scale,
            offset,
            colour,
            out: 0,
            h_override: a.align,
            v_override: a.valign,
        };
        hud_text::hud_draw_text_lerp_rect(c, &args).map(|(_, rect)| rect)
    })
}

/// `HUD_DrawTextLerp` with a null rect.
pub fn draw_text_lerp(c: &mut Cpu, r: &HudRender, a: &TextLerp) -> Res<()> {
    text_lerp(c, r, a).map(|_| ())
}

/// `HUD_DrawTextLerp` with an owned rect: `[x, y, width, height]`.
pub fn draw_text_lerp_rect(c: &mut Cpu, r: &HudRender, a: &TextLerp) -> Res<[FpuF32; 4]> {
    let rect = text_lerp(c, r, a)?;
    Ok([rect.x, rect.y, rect.width, rect.height])
}

/// A sprite at element `index`: its position, size (from `texture`) and scale; with `mul`, the
/// scale times `mul` and the size times that scale, aligned and drawn at scale `UNIT`; else
/// aligned and drawn at the element's scale. Aligned with the element's bytes and `screen`
/// (`HUD_AlignElemPos(this, .., h, v, screen)`), coloured with `colour` or the element's, on the
/// element's layer, drawn by `HUD_DrawSprite(this, texture, &aligned, &size, &scale, &colour)`.
/// Returns `(aligned, size, scale)` (the size and scale as computed, for the callers that place
/// text on the sprite).
pub fn draw_elem_sprite(
    c: &mut Cpu,
    r: &HudRender,
    index: u32,
    texture: u64,
    screen: u64,
    mul: Option<FpuF32>,
    colour: Option<[FpuF32; 4]>,
) -> Res<([FpuF32; 2], [FpuF32; 2], [FpuF32; 2])> {
    let e = elem(r, index);
    let def = e as u32;
    let position = elem_position_value(c, def);
    let mut size = elem_size_value(c, def, texture as u32);
    let mut scale = elem_scale_value(c, def);
    let draw_scale = match mul {
        Some(m) => {
            scale = [scale[0] * m, scale[1] * m];
            size = [size[0] * scale[0], size[1] * scale[1]];
            UNIT
        }
        None => scale,
    };
    let h = c.lb(at(e, elem::ALIGN_H));
    let v = c.lb(at(e, elem::ALIGN_V));
    let aligned = align_elem_position_value(c, position, size, draw_scale, r.this, screen, h, v)?;
    let colour = match colour {
        Some(colour) => colour,
        None => elem_colour_value(c, def),
    };
    let layer = c.lb(at(e, elem::LAYER));
    set_layer(c, layer);
    draw_sprite(c, r.this, texture, aligned, size, draw_scale, colour)?;
    Ok((aligned, size, scale))
}

/// `HUD_DrawSprite(this, texture, &pos, &size, &scale, &colour)` with the vectors lent.
pub fn draw_sprite(
    c: &mut Cpu,
    this: u64,
    texture: u64,
    pos: [FpuF32; 2],
    size: [FpuF32; 2],
    scale: [FpuF32; 2],
    colour: [FpuF32; 4],
) -> Res<()> {
    lend(c, 0x40, |c, b| {
        lend_floats(c, b, &pos);
        lend_floats(c, b + 0x10, &size);
        lend_floats(c, b + 0x20, &scale);
        lend_floats(c, b + 0x30, &colour);
        call(
            c,
            HUD_DRAW_SPRITE,
            &[
                this,
                texture,
                sx(b),
                sx(b + 0x10),
                sx(b + 0x20),
                sx(b + 0x30),
            ],
        )
        .map(|_| ())
    })
}

/// `HUD_DrawRect(this, &pos, &size, &scale, &colour)` with the vectors lent.
pub fn draw_rect(
    c: &mut Cpu,
    this: u64,
    pos: [FpuF32; 2],
    size: [FpuF32; 2],
    scale: [FpuF32; 2],
    colour: [FpuF32; 4],
) -> Res<()> {
    lend(c, 0x40, |c, b| {
        lend_floats(c, b, &pos);
        lend_floats(c, b + 0x10, &size);
        lend_floats(c, b + 0x20, &scale);
        lend_floats(c, b + 0x30, &colour);
        call(
            c,
            HUD_DRAW_RECT,
            &[this, sx(b), sx(b + 0x10), sx(b + 0x20), sx(b + 0x30)],
        )
        .map(|_| ())
    })
}

// ---------------------------------------------------------------------------------------------
// The render state.

/// Push the render state: the current 0x14-byte record is copied behind itself, the pointer
/// advances, then the UI's slots 0xa8 (`a1` = UI, `a2` = the record's last word) and 0xf8
/// (`a1` = UI) are called.
fn push_state(c: &mut Cpu) -> Res<()> {
    let gui = gp_word(c, GP_UI);
    let state = word(c, gui, ui::RENDER_STATE);
    let words = [0u32, 4, 8, 12].map(|o| c.lwu(at(state, o)));
    let last = word(c, state, ui::RECORD_LAST);
    for (i, w) in words.into_iter().enumerate() {
        c.sw(at(state, ui::RECORD + 4 * i as u32), w);
    }
    c.sw(at(state, ui::RECORD + ui::RECORD_LAST), last);
    let state = word(c, gui, ui::RENDER_STATE);
    let ui_now = gp_word(c, GP_UI);
    c.sw(at(gui, ui::RENDER_STATE), sx(at(state, ui::RECORD)));
    ui_vcall(c, ui::SLOT_PUSH_VIEW, &[ui_now, last])?;
    let ui_now = gp_word(c, GP_UI);
    ui_vcall(c, ui::SLOT_PUSH_STATE, &[ui_now])?;
    Ok(())
}

/// The default render state over the new record (the template at `0x501420`), its bit fields
/// set (four masked stores, the record pointer reread each time), then slot 0x110 with the state
/// table, the record and the UI.
fn default_state(c: &mut Cpu) -> Res<()> {
    let gui = gp_word(c, GP_UI);
    let state = word(c, gui, ui::RENDER_STATE);
    let template = [0u32, 4, 8, 12, 16].map(|o| c.lwu(RENDER_STATE_TEMPLATE + o));
    for (i, w) in template.into_iter().enumerate() {
        c.sw(at(state, 4 * i as u32), w);
    }
    let ui_now = gp_word(c, GP_UI);
    let mut last = 0;
    for (mask, bits) in [
        (0xfe7f_ffffu32, 0x0100_0000u32),
        (0xffcf_ffff, 0),
        (0xfff0_0fff, 0x1_4000),
        (0xffff_ff83, 0x14),
    ] {
        let state = word(c, ui_now, ui::RENDER_STATE);
        let w = word(c, state, ui::RECORD_BITS) as u32;
        c.sw(at(state, ui::RECORD_BITS), u64::from((w & mask) | bits));
        last = state;
    }
    ui_vcall(
        c,
        ui::SLOT_SET_STATE,
        &[sx(RENDER_STATE_TABLE), last, ui_now],
    )?;
    Ok(())
}

/// An unsigned int a virtual getter returns, as a float (`cvt.s.w` when non-negative, else the
/// halved value with its sticky bit, doubled).
fn unsigned_to_float(value: u64) -> FpuF32 {
    if (value as i64) < 0 {
        let halved = (value & 1) | ((value as u32) >> 1) as u64;
        let half = FpuF32::from_i32(halved as u32 as i32);
        half + half
    } else {
        FpuF32::from_i32(value as u32 as i32)
    }
}

/// The viewport: the screen width and height (slots 0x50 and 0x58) feed the orthographic
/// projection (slot 0xb8), then slot 0xd0 sets the 640 x 480 viewport.
fn viewport(c: &mut Cpu) -> Res<()> {
    let gui = gp_word(c, GP_UI);
    let table = word(c, gui, ui::VTABLE) as u32;
    // The ortho slot's receiver is computed before the getters run, its function read after.
    let delta_ortho = c.lh(table.wrapping_add(ui::SLOT_ORTHO));
    let slot_ortho = table.wrapping_add(ui::SLOT_ORTHO + 4);
    let delta_width = c.lh(table.wrapping_add(ui::SLOT_WIDTH));
    let receiver_ortho = sx((gui as u32).wrapping_add(delta_ortho as u32));
    let width_fn = c.lw(table.wrapping_add(ui::SLOT_WIDTH + 4)) as u32;
    let receiver_width = sx((gui as u32).wrapping_add(delta_width as u32));
    // The width getter still sees the delta in `a1`.
    let width = call(c, width_fn, &[receiver_width, delta_width])?;
    let width = unsigned_to_float(width);
    let ui_now = gp_word(c, GP_UI);
    let height = ui_vcall(c, ui::SLOT_HEIGHT, &[ui_now])?;
    let height = unsigned_to_float(height);
    c.f[12] = 0;
    c.f[13] = 0;
    c.f[14] = width.0;
    c.f[15] = height.0;
    let ortho_fn = c.lw(slot_ortho) as u32;
    call(c, ortho_fn, &[receiver_ortho, 1])?;
    let ui_now = gp_word(c, GP_UI);
    c.f[12] = 0;
    c.f[13] = 0;
    c.f[14] = 0x4420_0000;
    c.f[15] = 0x43f0_0000;
    c.f[16] = 0;
    c.f[17] = 0x3f80_0000;
    ui_vcall(c, ui::SLOT_VIEWPORT, &[1, 0, ui_now])?;
    Ok(())
}

/// Pop the render state (the epilogue, and the bail of the prologue): the stack pointer goes
/// back one record, then the UI's slots 0xb0 (`a1` = the UI's vtable) and 0x100 (`a1` = UI).
pub fn pop_state(c: &mut Cpu) -> Res<()> {
    let gui = gp_word(c, GP_UI);
    let state = word(c, gui, ui::RENDER_STATE);
    let table = word(c, gui, ui::VTABLE);
    c.sw(
        at(gui, ui::RENDER_STATE),
        sx((state as u32).wrapping_sub(ui::RECORD)),
    );
    let delta = c.lh(at(table, ui::SLOT_POP_VIEW));
    let target = c.lw(at(table, ui::SLOT_POP_VIEW + 4)) as u32;
    let receiver = sx((gui as u32).wrapping_add(delta as u32));
    call(c, target, &[receiver, table])?;
    let ui_now = gp_word(c, GP_UI);
    ui_vcall(c, ui::SLOT_POP_STATE, &[ui_now])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The function.

/// `cOVStateHUD1P::Render(this)` (0x1ec3f8).
pub fn c_ov_state_hud1p_render(c: &mut Cpu, this: u64) -> Res<()> {
    // Rendering off: nothing drawn, the render state untouched; the word stays in `v0`.
    let skip = gp_word(c, GP_SKIP_RENDER);
    if skip != 0 {
        c.g[V0][0] = skip;
        return Ok(());
    }
    let Some(mut r) = prologue(c, this)? else {
        return Ok(());
    };
    font_setup(c, &mut r);
    let first = read_hud(c, this as u32, |h| h.rider_info[0].rider);
    if first >= 0 {
        r.panel_row = 0;
        run_meters(c, &mut r)?;
    }
    finish(c, &r)
}

/// The prologue up to the bail test: the render state, the layout, the two wide texts, the
/// fading text, the option icon text. `None` when the HUD bails (the state popped already).
fn prologue(c: &mut Cpu, this: u64) -> Res<Option<HudRender>> {
    let instance = call(c, BE_LIBRARY_GET_INSTANCE, &[])?;
    call(c, BE_LIBRARY_GET_INTERFACE, &[instance, 4])?;
    push_state(c)?;
    default_state(c)?;
    viewport(c)?;

    let gapp = gp_word(c, GP_APP);
    let game = word(c, gapp, app::GAME);
    let view = c.read_object::<GameModule, _>(game as u32, |g| g.view_man);
    // The view manager's `m_uiNumView` (`lw`: sign-extended).
    let players = sx(view_count(c, view));
    let (seg, layout, seg2) = if players == 1 {
        (hud::SEG_1P, LAYOUT_1P, hud::SEG2_1P)
    } else {
        (hud::SEG_2P, LAYOUT_2P, hud::SEG2_2P)
    };
    let mut r = HudRender {
        this,
        players: players as i64,
        layout: sx(layout),
        seg: sub(this, seg),
        seg2: sub(this, seg2),
        ..HudRender::default()
    };

    // Text A, with a backing rect around the block the draw reports.
    if render_flags(c, this) & hud::FLAG_TEXT_A != 0 {
        let args = Wrapped {
            hud: this,
            font: sx(read_hud(c, this as u32, |h| h.fe_font)),
            elems: r.layout,
            index: hud::TEXT_A_ELEM,
            text: sub(this, hud::TEXT_A),
            flags: 0,
            rect: 0,
        };
        let (_, rect) = hud_text::hud_draw_wrapped_text_w_rect(c, &args)?;
        let ten = FpuF32(0x4120_0000);
        let five = FpuF32(0x40a0_0000);
        let height = rect.height + ten;
        let width = rect.width + ten;
        let top = rect.y - five;
        let left = rect.x - five;
        let colour = colour_at(c, COLOUR_TEXT_A_BACK);
        let layer = c.lb(at(
            r.layout,
            hud::TEXT_A_ELEM as u32 * elem::STRIDE + elem::LAYER,
        ));
        set_layer(c, sx((layer as u32).wrapping_sub(1)));
        draw_rect(c, this, [left, top], [width, height], UNIT, colour)?;
    }
    // Text B.
    if render_flags(c, this) & hud::FLAG_TEXT_B != 0 {
        let args = Wrapped {
            hud: this,
            font: sx(read_hud(c, this as u32, |h| h.fe_font)),
            elems: r.layout,
            index: hud::TEXT_B_ELEM,
            text: sub(this, hud::TEXT_B),
            flags: 0,
            rect: 0,
        };
        hud_text::hud_draw_wrapped_text_w(c, &args)?;
    }
    // The fading text while the slide timer runs.
    if hold_words(c, this).1 == 0
        && render_flags(c, this) & hud::FLAG_FADING_TEXT != 0
        && ZERO.lt(FpuF32::from_f32(read_hud(c, this as u32, |h| {
            h.big_radio_anim_frame
        })))
    {
        let one_player = (r.players == 1) as u64;
        call(c, HUD_DRAW_FADING_TEXT, &[this, r.layout, one_player])?;
    }
    // The option icon text.
    let option_t = FpuF32::from_f32(read_hud(c, this as u32, |h| h.nis_skip_message_frame));
    if ZERO.le(option_t) {
        c.f[12] = option_t.0;
        call(c, HUD_DRAW_OPTION_ICON_TEXT, &[this, r.layout])?;
    }
    r.options_hidden = c.lwu(OPTIONS) as u32 & 0xc000_0000 == 0x8000_0000;

    // Bail while held or while the replay is in its first frames (1..9, or negative).
    let (hold_a, hold_b) = hold_words(c, this);
    let bail = if hold_a != 0 || hold_b != 0 {
        true
    } else {
        let gapp = gp_word(c, GP_APP);
        let game = word(c, gapp, app::GAME);
        let replay = c.read_object::<GameModule, _>(game as u32, |g| g.replay);
        is_playback(replay_state(c, replay))
    };
    if bail {
        pop_state(c)?;
        return Ok(None);
    }
    Ok(Some(r))
}

/// The font setup before the meters (shadow colours, shadow offsets (2, 2), the HUD font at its
/// base scale), and the first meter.
fn font_setup(c: &mut Cpu, r: &mut HudRender) {
    let this = r.this;
    r.m = 0;
    r.meter = sub(this, hud::METERS);
    let two = TWO;
    let (font_w, font) = read_hud(c, this as u32, |h| (sx(h.fe_font), sx(h.hud_font)));
    font_shadow(c, font_w, SHADOW);
    font_offset(c, font_w, two, two);
    font_shadow(c, font, SHADOW);
    font_offset(c, font, two, two);
    font_scale(c, font, UNIT);
}

/// The meters, from the context's (the first with a non-negative player index).
fn run_meters(c: &mut Cpu, r: &mut HudRender) -> Res<()> {
    loop {
        if meter_head(c, r)? {
            run_items_from(c, r, 0)?;
            after_items_of_meter(c, r)?;
        }
        if !next_meter(c, r) {
            return Ok(());
        }
    }
}

/// The meter end: `m = (i8)(m + 1)`; the next meter when `m < 2` and its player index is not
/// negative (the panel row reset), else `false` (on to the message tail).
pub fn next_meter(c: &mut Cpu, r: &mut HudRender) -> bool {
    let next = (r.m as u32).wrapping_add(1);
    let m = sx(((next << 24) as i32 >> 24) as u32);
    r.m = m;
    if (m as i64) >= 2 {
        return false;
    }
    let offset = (m as u32)
        .wrapping_mul(hud::METER_STRIDE)
        .wrapping_add(hud::METERS);
    let meter = sx((r.this as u32).wrapping_add(offset));
    r.meter = meter;
    if read_hud(c, r.this as u32, |h| h.rider_info[m as usize].rider) < 0 {
        return false;
    }
    r.panel_row = 0;
    true
}

/// The meter head: the rider, its screen, the effective flags, the race time, the item-24
/// pulse. `false` when the meter's items and after-items are skipped (the rider is not one of
/// the players, or the options are hidden).
fn meter_head(c: &mut Cpu, r: &mut HudRender) -> Res<bool> {
    let this = r.this;
    let meter = r.meter;
    let m = r.m as usize;
    let slot = read_hud(c, this as u32, |h| h.rider_info[m].rider);
    let gapp = gp_word(c, GP_APP);
    let game = word(c, gapp, app::GAME);
    let ai = c.read_object::<GameModule, _>(game as u32, |g| g.ai);
    if !(0..6).contains(&slot) {
        return halt(
            c,
            "cOVStateHUD1P_Render: meter rider slot outside the AI's riders",
        );
    }
    let player = sx(c.read_object::<Ai, _>(ai, |a| a.riders[slot as usize]));
    r.player = player;
    // `lw`: sign-extended words.
    let (screen, index) = read_rider(c, player as u32, |x| (x.metrix, x.view_index));
    let screen = sx(screen);
    r.screen = screen;
    let index = sx(index as u32);
    if (index as i64) >= r.players {
        return Ok(false);
    }
    let (clear, flags, set, style) = read_hud(c, this as u32, |h| {
        let info = &h.rider_info[m];
        (
            info.render_filter_mask as i32 as i64 as u64,
            h.render_flags as i32 as i64 as u64,
            info.render_add_mask as i32 as i64 as u64,
            info.render_center_area_display as i64,
        )
    });
    r.flags = sx(((flags & !clear) | set) as u32);
    if r.flags & meter::FLAG_RACE_TIME != 0 {
        if style == 2 {
            call(c, DRAW_RACE_TIME, &[this, r.layout, meter, r.m, 1])?;
        } else if style == 1 {
            call(c, DRAW_RACE_TIME, &[this, r.layout, r.meter, r.m, 0])?;
        }
    }
    // The pulse of item 24 (read even without an item list: then at address 0).
    r.hint_t = FpuF32(0xbf80_0000);
    let items = screen_items(c, r.screen);
    r.recovered = false;
    r.hint_fill = ZERO;
    let probe = if items != 0 {
        sub(items, item::PULSE_ITEM)
    } else {
        0
    };
    r.pulse = ONE;
    let (kind, duration, elapsed) = read_hud_fx(c, probe as u32, |x| {
        (
            x.id as i64 as u64,
            FpuF32::from_f32(x.max_decay),
            FpuF32::from_f32(x.cur_decay),
        )
    });
    r.item24_t = r.hint_t;
    if kind != item::PULSE_KIND {
        let t = elapsed.div(duration);
        r.item24_t = t;
        r.pulse = pulse(c, t, GP_PULSE_K1, GP_PULSE_K2, GP_PULSE_AMP);
    }
    r.collect_t = ONE;
    r.banner = 0;
    Ok(!r.options_hidden)
}

/// The item loop of the current meter from item `start` on (the old body's loop end re-reads
/// the screen's count after each item).
pub fn run_items_from(c: &mut Cpu, r: &mut HudRender, start: u64) -> Res<()> {
    let count = screen_count(c, r.screen);
    if !((start as i64) < (count as i64)) {
        return Ok(());
    }
    let mut index = start;
    loop {
        let items = screen_items(c, r.screen);
        let base = if items == 0 {
            0
        } else {
            sx((index as u32)
                .wrapping_mul(item::STRIDE)
                .wrapping_add(items as u32))
        };
        let text = sub(base, item::TEXT);
        let (kind, count, param, value, duration, elapsed) = read_hud_fx(c, base as u32, |x| {
            (
                x.id as i64 as u64,
                x.data as i64,
                x.additional_data as i64,
                x.display_int as i64,
                FpuF32::from_f32(x.max_decay),
                FpuF32::from_f32(x.cur_decay),
            )
        });
        let t = elapsed.div(duration);
        let next = sx((index as u32).wrapping_add(1));
        if kind < item::KINDS {
            let it = Item {
                index,
                at: base,
                kind: kind as u32,
                t,
                text,
                count,
                param,
                value,
            };
            // The arms hand the effect's text to the text draws by pointer.
            c.peek_span(text as u32, HudFx::TEXT_LEN, |c| dispatch(c, r, &it))?;
        }
        let total = screen_count(c, r.screen);
        if !((next as i64) < (total as i64)) {
            return Ok(());
        }
        index = next;
    }
}

/// The after-items block of the meter, unless the options are hidden.
fn after_items_of_meter(c: &mut Cpu, r: &mut HudRender) -> Res<()> {
    if r.options_hidden {
        return Ok(());
    }
    crate::hud_render_after::after_items(c, r)
}

/// The message tail and the epilogue.
fn finish(c: &mut Cpu, r: &HudRender) -> Res<()> {
    crate::hud_render_sprites::message_tail_a(c, r)?;
    crate::hud_render_misc::message_tail_b(c, r)?;
    pop_state(c)
}

/// What follows an item arm in the old body: the loop end (the items after `it`), the
/// after-items, the meter end and the next meters, the message tail and the epilogue. The arm
/// tests run it after an arm on the typed side.
pub fn after_arm(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
    run_items_from(c, r, sx((it.index as u32).wrapping_add(1)))?;
    after_items_of_meter(c, r)?;
    end_meter(c, r)
}

/// What follows a meter's after-items: the meter end and the next meters, the message tail and
/// the epilogue (the after-items test runs it after `after_items` on the typed side).
pub fn end_meter(c: &mut Cpu, r: &mut HudRender) -> Res<()> {
    if next_meter(c, r) {
        run_meters(c, r)?;
    }
    finish(c, r)
}

/// The item arms (the jump table at `0x46ec70`; kinds not listed go straight to the loop end).
/// Each arm tests its own gate.
fn dispatch(c: &mut Cpu, r: &mut HudRender, it: &Item) -> Res<()> {
    use crate::hud_render_combos as combos;
    use crate::hud_render_meters as meters;
    use crate::hud_render_misc as misc;
    use crate::hud_render_sprites as sprites;
    let kind = it.kind;
    match kind {
        0 => sprites::wrapped(c, r, it),
        1 => misc::pips(c, r, it),
        2 => combos::points_icon(c, r, it),
        3 => combos::combo(c, r, it),
        4 => misc::multiplier(c, r, it),
        5 | 6 => meters::meter_bar(c, r, it, kind),
        7 => meters::score(c, r, it),
        8 => meters::panel_burst(c, r, it),
        10 => misc::panel_row(c, r, it),
        11 => misc::hint_fill(c, r, it),
        14 => sprites::bonus_line(c, r, it),
        25 => misc::money(c, r, it),
        28..=32 => misc::banner(c, r, it, kind),
        33 => misc::recovered(c, r, it),
        35 | 36 => sprites::trick_lerp(c, r, it, kind),
        37 | 39 | 40 => misc::wobble(c, r, it, kind),
        38 => combos::trick_text(c, r, it, false),
        41 | 42 => sprites::time_bonus(c, r, it, kind),
        43 => sprites::bonus_points(c, r, it),
        44 | 50 | 51 => sprites::style_sprite(c, r, it, kind),
        46 | 47 => misc::money_lerp(c, r, it),
        48 => combos::trick_text(c, r, it, true),
        49 => misc::collect(c, r, it),
        // 9, 12, 13, 15..24, 26, 27, 34, 45: the loop end.
        _ => Ok(()),
    }
}

/// The register adapter: `a0` = this; returns to `ra` with the last callee's `v0` (or the
/// render-off word).
pub fn a_c_ov_state_hud1p_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    if c_ov_state_hud1p_render(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// This unit's replacement.
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(ENTRY, a_c_ov_state_hud1p_render, "cOVStateHUD1P_Render")];

// ---------------------------------------------------------------------------------------------
// Boundary tests: the whole function against its generated twin (`f_001ec3f8__generated`), and
// the arm-entry kit the part files use (`ArmSetup`, `fixture`, `arm_boundary`).
//
// Fixture range 0x01900000..0x019b0000: control words, the HUD object (`this`, 0x1000 bytes),
// the HUD font and the wide font with one glyph table, the UI object with its render-state stack
// and vtable, the application, view manager, replay, goal, string table, `GameModule` and `Ai`,
// two riders with their screens and item lists, two opponent objects, the script manager, the
// net object, a name and a wide string, a scratch block of floats the tame pointer fields reach,
// and the journal of what the fakes read (0x100 bytes per call); gate word 0x01900008, magic
// 0x4e343645. Read-only data (the jump table at 0x46ec70, `.lit4`, the strings, the two element
// tables) comes from the ELF image; the `.bss` colours, the sine table, the render-state
// template, the option word and the progress gate are seeded.
//
// Callees, both sides alike:
// - folded (they run real code on the old side and leave the comparison; the typed side calls
//   owned cores): the five element getters, `HUD_GetElemColorRotated`, the two measures, the two
//   line breaks, `sprintf`, `strcpy`, `StrHash`, `Trick_BuildName`;
// - real, their own entry dropped (typed cores of them exist, called directly or by address;
//   what they call is compared): `HUD_AlignElemPos`, `HUD_DrawTextElem(W)`, `HUD_DrawTextLerp`,
//   `HUD_DrawWrappedText(W)`, `HUD_DrawWobbleText`, `FE_FormatMoney`;
// - journalling fakes (everything else, the UI's virtual slots and the string table's lookup by
//   the `miss` hook): what each reads through its in-pointers (vectors, colours, the stack words
//   of the time draws), the font state and text of the font draws, and the render state's layer
//   word at each draw. `f12`/`f13` are compared only for callees that take floats (the old body
//   leaves residue there for the others). Every third call changes state behind the caller's
//   back (a font's base scale, the layer word, a FLAGS bit, the first screen's item count, the
//   slide timer, a meter float), so only rereads at the old body's own points pass.
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::hold_live_at;
    use crate::difftest::{self, GAME_GP, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{S4, S5, S6, SP, V1};
    use ssx3_game_base::difftest::Portable as _;
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::replay::adopt_replay;
    use ssx3_game_base::view_man::{GameViewMan, NUM_VIEW};
    use ssx3_game_base::wscript_state::WScriptMan;
    use std::cell::Cell;
    use std::ptr::addr_of_mut;

    /// The rider's raw offsets the fixture writes.
    mod player {
        pub const SCREEN: u32 = 0x790;
        pub const INDEX: u32 = 0x870;
    }

    pub(crate) const AREA: u32 = 0x0190_0000;
    const GATE: u32 = AREA + 0x08;
    const MAGIC: u32 = 0x4e34_3645;
    const SEED: u32 = AREA + 0x10;
    const CALL_COUNT: u32 = AREA + 0x14;
    const UNWIND_AT: u32 = AREA + 0x18;
    /// Arm tests: the context outputs after a run that returned (panel row, recovered, banner).
    const CONTEXT: u32 = AREA + 0x40;
    pub(crate) const THIS: u32 = AREA + 0x1000;
    pub(crate) const FONT: u32 = AREA + 0x2000;
    pub(crate) const FONT_W: u32 = AREA + 0x2100;
    const GLYPHS: u32 = AREA + 0x2400;
    const UI: u32 = AREA + 0x3000;
    const RSTATE: u32 = AREA + 0x4200;
    const UI_VT: u32 = AREA + 0x4300;
    const APP: u32 = AREA + 0x4600;
    const VIEWMAN: u32 = AREA + 0x4700;
    const REPLAY: u32 = AREA + 0x1_0000;
    const GOAL: u32 = AREA + 0x4800;
    const STRTAB: u32 = AREA + 0x4900;
    const STRVT: u32 = AREA + 0x4980;
    const GAME: u32 = AREA + 0x4c00;
    const AI: u32 = AREA + 0x4f00;
    pub(crate) const PLAYERS: [u32; 2] = [AREA + 0x5000, AREA + 0x6000];
    pub(crate) const SCREENS: [u32; 2] = [AREA + 0x7000, AREA + 0x7400];
    const OTHERS: [u32; 2] = [AREA + 0x7800, AREA + 0x7a00];
    pub(crate) const ITEMS: [u32; 2] = [AREA + 0x8000, AREA + 0xa000];
    /// The world-script manager (0x498 bytes; adopted on half of the seeds: its extent holds no
    /// other fixture data).
    const WSCRIPT: u32 = AREA + 0xc000;
    const NET: u32 = AREA + 0xd400;
    const NAME: u32 = AREA + 0xd900;
    const WIDE: u32 = AREA + 0xda00;
    const SCRATCH: u32 = AREA + 0xe000;
    const JOURNAL: u32 = AREA + 0x2_0000;
    const JOURNAL_STRIDE: u32 = 0x100;
    const MAX_CALLS: u32 = 2000;
    /// The UI's virtual functions (fake targets answered by the `miss` hook): `VFN + slot`.
    const VFN: u32 = fakes::FAKE + 0x100;
    /// The string table's lookup (a fake target).
    const LOOKUP: u32 = fakes::FAKE + 0x400;
    /// The UI virtual slots the function and its callees use.
    const UI_SLOTS: [u32; 9] = [0x50, 0x58, 0xa8, 0xb0, 0xb8, 0xd0, 0xf8, 0x100, 0x110];
    /// The old frame of the arm-entry tests (the old body's `sp`).
    pub(crate) const FRAME: u32 = difftest::SP - 0x470;

    const FLOATS: [u32; 16] = [
        0x0000_0000, // 0.0
        0x3f80_0000, // 1.0
        0x3f00_0000, // 0.5
        0x4120_0000, // 10.0
        0x4188_0000, // 17.0
        0x4208_0000, // 34.0
        0x42c8_0000, // 100.0
        0x43a0_0000, // 320.0
        0x4370_0000, // 240.0
        0x41c0_0000, // 24.0
        0xc100_0000, // -8.0
        0x40c0_0000, // 6.0
        0x4020_0000, // 2.5
        0x3e80_0000, // 0.25
        0xbf80_0000, // -1.0
        0x4040_0000, // 3.0
    ];
    /// `strlen` (real in `FE_FormatMoney`; the typed cores count natively): folded.
    const STRLEN: u32 = 0x0041_6810;

    /// A font base scale as the game has them (0.5, 0.75, 1): larger scales make a glyph wider
    /// than the trick name's wrap width, and the old line-break loop never ends on them.
    fn sane_scale(h: u64) -> u32 {
        [0x3f80_0000u32, 0x3f40_0000, 0x3f00_0000][(h % 3) as usize]
    }

    /// Item progress values: the arms' thresholds and values around them.
    const TS: [f32; 16] = [
        -0.1, 0.0, 0.1, 0.207, 0.3, 0.35, 0.4, 0.45, 0.5, 0.6, 0.75, 0.8, 0.85, 0.9, 1.0, 1.2,
    ];
    /// Every kind the jump table covers, and kinds at and above it.
    const KINDS: [u32; 55] = {
        let mut k = [0u32; 55];
        let mut i = 0;
        while i < 52 {
            k[i] = i as u32;
            i += 1;
        }
        k[52] = 0x34;
        k[53] = 0x40;
        k[54] = 0xffff_ffff;
        k
    };
    const TEXTS: [&str; 6] = ["", "A", "720", "BIG AIR", "TRICK NAME", "1234567890123"];

    #[derive(PartialEq)]
    enum Mode {
        Fold,
        Real,
        Fake,
    }

    fn mode(address: u32) -> Mode {
        match address {
            HUD_GET_ELEM_COLOR
            | HUD_GET_ELEM_COLOR_ROTATED
            | HUD_GET_ELEM_POS
            | HUD_GET_ELEM_SIZE
            | HUD_GET_ELEM_SCALE
            | FONT_MEASURE_TEXT
            | FONT_MEASURE_TEXT_W
            | FONT_FIND_LINE_BREAK
            | FONT_FIND_LINE_BREAK_W
            | SPRINTF
            | STRCPY
            | STR_HASH
            | TRICK_BUILD_NAME
            | STRLEN => Mode::Fold,
            HUD_ALIGN_ELEM_POS
            | HUD_DRAW_TEXT_ELEM
            | HUD_DRAW_TEXT_ELEM_W
            | HUD_DRAW_TEXT_LERP
            | HUD_DRAW_WRAPPED_TEXT
            | HUD_DRAW_WRAPPED_TEXT_W
            | HUD_DRAW_WOBBLE_TEXT
            | FE_FORMAT_MONEY => Mode::Real,
            _ => Mode::Fake,
        }
    }

    /// Callees whose `f12`/`f13` are arguments (compared); the others get residue.
    fn takes_floats(target: u32) -> bool {
        matches!(
            target,
            FONT_DRAW_TEXT
                | FONT_DRAW_TEXT_W
                | FONT_DRAW_TEXT_CENTERED
                | HUD_DRAW_STRETCHED_PANEL
                | HUD_ALIGN_X
                | HUD_ALIGN_Y
                | HUD_DRAW_METER_BAR
                | HUD_DRAW_CONTROL_HINT
                | HUD_DRAW_PIP_METER
                | DRAW_COLLECTED_COUNT
                | DRAW_PROGRESS_METER
                | DRAW_PROGRESS_METER_MP
                | HUD_DRAW_OPTION_ICON_TEXT
        ) || target == VFN + ui::SLOT_ORTHO
            || target == VFN + ui::SLOT_VIEWPORT
    }

    thread_local! {
        /// Inside a folded producer: every hooked callee runs real code.
        static DEPTH: Cell<u32> = const { Cell::new(0) };
    }

    /// An independent pseudo-random digit `< n` for choice `k` of fixture `seed`.
    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    fn sel<T: Copy>(seed: u32, k: u32, list: &[T]) -> T {
        list[digit(seed, k, list.len())]
    }

    fn nice(h: u64, k: u32) -> u32 {
        FLOATS[((h >> (4 * k)) as usize) % FLOATS.len()]
    }

    fn jw(c: &mut Cpu, n: u32, i: u32, value: u32) {
        c.bus.write32(JOURNAL + JOURNAL_STRIDE * n + 4 * i, value);
    }

    /// A pointer into the stack window (the old frame / the typed scratch): journalled as a
    /// marker, never as the raw address.
    fn marker(pointer: u64) -> u32 {
        if (difftest::SP - 0x4000..difftest::SP).contains(&(pointer as u32)) {
            0x5a5a_0000
        } else {
            pointer as u32
        }
    }

    /// The NUL-terminated text at `pointer` (bytes or halfwords), packed into eight words.
    fn text_words(c: &mut Cpu, pointer: u64, wide: bool) -> [u32; 8] {
        let mut words = [0u32; 8];
        if pointer == 0 {
            return words;
        }
        if wide {
            for i in 0..15u32 {
                let unit = c.bus.read16((pointer as u32).wrapping_add(2 * i)) as u32;
                if unit == 0 {
                    break;
                }
                words[(i / 2) as usize] |= unit << (16 * (i % 2));
            }
        } else {
            for i in 0..31u32 {
                let byte = c.bus.read8((pointer as u32).wrapping_add(i)) as u32;
                if byte == 0 {
                    break;
                }
                words[(i / 4) as usize] |= byte << (8 * (i % 4));
            }
        }
        words
    }

    fn put_text(c: &mut Cpu, destination: u32, text: &str) {
        for (i, byte) in text.bytes().enumerate() {
            c.bus.write8(destination + i as u32, byte);
        }
        c.bus.write8(destination + text.len() as u32, 0);
    }

    fn put_wide(c: &mut Cpu, destination: u32, text: &str) {
        for (i, byte) in text.bytes().enumerate() {
            c.bus.write16(destination + 2 * i as u32, byte as u16);
        }
        c.bus.write16(destination + 2 * text.len() as u32, 0);
    }

    /// The in-pointers of a fake callee: `(lane, words)`, lanes 0..7 the argument registers
    /// `a0..t3`, 8.. the stack words.
    fn in_vectors(target: u32) -> &'static [(usize, u32)] {
        match target {
            HUD_DRAW_SPRITE => &[(2, 2), (3, 2), (4, 2), (5, 4)],
            HUD_DRAW_RECT => &[(1, 2), (2, 2), (3, 2), (4, 4)],
            HUD_DRAW_ICON_TEXT => &[(1, 2), (2, 2), (3, 4)],
            HUD_DRAW_STRETCHED_PANEL => &[(1, 4), (2, 2), (3, 2)],
            HUD_DRAW_METER_BAR => &[(5, 4)],
            HUD_DRAW_POSITION_PANEL => &[(5, 2), (6, 2)],
            HUD_DRAW_CONTROL_HINT | HUD_DRAW_PIP_METER => &[(5, 2)],
            HUD_DRAW_TIME_ELEM => &[(9, 2), (10, 2), (11, 4)],
            HUD_DRAW_TIME => &[(6, 2), (7, 2), (8, 4)],
            _ => &[],
        }
    }

    /// Journal what the fake of `target` reads through its pointers.
    fn record(c: &mut Cpu, target: u32, n: u32, regs: [u64; 8], sp: u32) {
        let mut i = 0u32;
        for &(lane, words) in in_vectors(target) {
            let pointer = if lane < 8 {
                regs[lane]
            } else {
                u64::from(c.bus.read32(sp + 8 * (lane as u32 - 8)))
            };
            jw(c, n, i, marker(pointer));
            i += 1;
            if pointer != 0 {
                for k in 0..words {
                    let word = c.bus.read32((pointer as u32).wrapping_add(4 * k));
                    jw(c, n, i + k, word);
                }
            }
            i += words;
        }
        if matches!(
            target,
            FONT_DRAW_TEXT | FONT_DRAW_TEXT_W | FONT_DRAW_TEXT_CENTERED
        ) {
            let font = regs[0] as u32;
            for k in 0..10u32 {
                let word = c.bus.read32(font.wrapping_add(font::SCALE + 4 * k));
                jw(c, n, i + k, word);
            }
            i += 10;
            let words = text_words(c, regs[1], target == FONT_DRAW_TEXT_W);
            for (k, word) in words.into_iter().enumerate() {
                jw(c, n, i + k as u32, word);
            }
            i += 8;
            jw(c, n, i, marker(regs[1]));
            i += 1;
        }
        // The layer word of the render state in force at every call.
        let state = c.bus.read32(UI + ui::RENDER_STATE);
        let layer = c.bus.read32(state.wrapping_add(ui::RECORD_LAYER));
        jw(c, n, i, layer);
        jw(c, n, i + 1, state);
    }

    fn answer(c: &mut Cpu, target: u32, h: u64, regs: [u64; 8]) -> u64 {
        match target {
            t if t == VFN + ui::SLOT_WIDTH || t == VFN + ui::SLOT_HEIGHT => sel(
                h as u32,
                1,
                &[640u64, 480, 512, 0xffff_ffff_8000_0001, 0x1_0000_0100, 0],
            ),
            LOOKUP => sx(WIDE),
            BE_GET_RIDER_DISPLAY_NAME => sx(NAME),
            WSCRIPTMAN_GET_HUD_TARGET_HEIGHT => (h >> 8) % 400,
            HUD_DRAW_METER_BAR => {
                // The bar's rectangle through `t3`.
                if regs[7] != 0 {
                    for k in 0..4 {
                        c.bus
                            .write32((regs[7] as u32).wrapping_add(4 * k), nice(h, k));
                    }
                }
                sx(difftest::DATA + (h as u32 & 0x3fff0))
            }
            _ => sx(difftest::DATA + (h as u32 & 0x3fff0)),
        }
    }

    /// What a callee may change behind the caller's back (live reloads must see it).
    fn mutate(c: &mut Cpu, h: u64) {
        match (h >> 56) % 8 {
            0 => c.bus.write32(FONT + font::BASE_SCALE, sane_scale(h)),
            1 => {
                let state = c.bus.read32(UI + ui::RENDER_STATE);
                c.bus
                    .write32(state.wrapping_add(ui::RECORD_LAYER), (h >> 8) as u32);
            }
            2 => {
                let flags = c.bus.read32(THIS + hud::FLAGS);
                c.bus
                    .write32(THIS + hud::FLAGS, flags ^ 1 << ((h >> 8) % 32));
            }
            3 => {
                let count = c.bus.read32(SCREENS[0] + screen::COUNT) as i32;
                if count > 0 {
                    c.bus
                        .write32(SCREENS[0] + screen::COUNT, (count - 1) as u32);
                }
            }
            4 => c.bus.write32(THIS + hud::SLIDE_TIMER, nice(h, 4)),
            5 => c
                .bus
                .write32(FONT_W + font::BASE_SCALE + 4, sane_scale(h >> 4)),
            6 => c.bus.write32(THIS + hud::METERS + 0x64, nice(h, 6)),
            _ => {}
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded HUD fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let regs = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0],
            c.g[T3][0],
        ];
        let sp = c.g[SP][0] as u32;
        fakes::fake_call(c, target);
        let seed = c.bus.read32(SEED) as u64;
        let h = fakes::mix(seed << 40 ^ (n as u64) << 20 ^ target as u64);
        record(c, target, n, regs, sp);
        let value = answer(c, target, h, regs);
        if n % 3 == 1 {
            mutate(c, h);
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        // A float answer (the alignment helpers answer a coordinate in `f0`).
        c.f[0] = nice(h, 5);
        c.g[V0][0] = value;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn miss(c: &mut Cpu, target: u32) {
        if DEPTH.with(|d| d.get()) > 0 {
            panic!("a folded producer called the unknown target {target:#x}");
        }
        fake(c, target);
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $m:ident, $slot:ident, $old:ident, $address:expr $(,)?)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    // The port this fake chained onto (what `fakes::hook` found in the slot):
                    // the real producer, on the old side as on the typed one (a replay has no
                    // generated code).
                    let port: fn(&mut Cpu) = |c| {
                        fakes::fall_back(c, fakes::prev_cell($fake), ssx3_ee::$m::$old)
                    };
                    if c.bus.read32(GATE) != MAGIC {
                        return port(c);
                    }
                    if DEPTH.with(|d| d.get()) > 0 {
                        return port(c);
                    }
                    match mode($address) {
                        Mode::Fold => {
                            DEPTH.with(|d| d.set(d.get() + 1));
                            fakes::fold(c, port);
                            DEPTH.with(|d| d.set(d.get() - 1));
                        }
                        Mode::Real => port(c),
                        Mode::Fake => fake(c, $address),
                    }
                }
            )*

            fn install_fakes() {
                $(fakes::hook(
                    addr_of_mut!(ssx3_ee::$m::$slot),
                    $fake,
                    fakes::prev_cell($fake),
                );)*
            }
        };
    }

    gated_fakes!(
        (
            fake_00116950,
            s00,
            OVERRIDE_00116950,
            f_00116950__generated,
            0x0011_6950
        ),
        (
            fake_0014dc80,
            s01,
            OVERRIDE_0014DC80,
            f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            s01,
            OVERRIDE_0014DD58,
            f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            fake_0014ee58,
            s01,
            OVERRIDE_0014EE58,
            f_0014ee58__generated,
            0x0014_ee58
        ),
        (
            fake_00198af0,
            s03,
            OVERRIDE_00198AF0,
            f_00198af0__generated,
            0x0019_8af0
        ),
        (
            fake_001e91a8,
            s04,
            OVERRIDE_001E91A8,
            f_001e91a8__generated,
            0x001e_91a8
        ),
        (
            fake_001e91d0,
            s04,
            OVERRIDE_001E91D0,
            f_001e91d0__generated,
            0x001e_91d0
        ),
        (
            fake_001e91f8,
            s04,
            OVERRIDE_001E91F8,
            f_001e91f8__generated,
            0x001e_91f8
        ),
        (
            fake_001e9220,
            s04,
            OVERRIDE_001E9220,
            f_001e9220__generated,
            0x001e_9220
        ),
        (
            fake_001e9290,
            s04,
            OVERRIDE_001E9290,
            f_001e9290__generated,
            0x001e_9290
        ),
        (
            fake_001e95a0,
            s04,
            OVERRIDE_001E95A0,
            f_001e95a0__generated,
            0x001e_95a0
        ),
        (
            fake_001f10f8,
            s04,
            OVERRIDE_001F10F8,
            f_001f10f8__generated,
            0x001f_10f8
        ),
        (
            fake_001f1190,
            s04,
            OVERRIDE_001F1190,
            f_001f1190__generated,
            0x001f_1190
        ),
        (
            fake_001f1338,
            s04,
            OVERRIDE_001F1338,
            f_001f1338__generated,
            0x001f_1338
        ),
        (
            fake_001f14b0,
            s04,
            OVERRIDE_001F14B0,
            f_001f14b0__generated,
            0x001f_14b0
        ),
        (
            fake_001f16c0,
            s04,
            OVERRIDE_001F16C0,
            f_001f16c0__generated,
            0x001f_16c0
        ),
        (
            fake_001f1840,
            s04,
            OVERRIDE_001F1840,
            f_001f1840__generated,
            0x001f_1840
        ),
        (
            fake_001f1b30,
            s04,
            OVERRIDE_001F1B30,
            f_001f1b30__generated,
            0x001f_1b30
        ),
        (
            fake_001f1e28,
            s04,
            OVERRIDE_001F1E28,
            f_001f1e28__generated,
            0x001f_1e28
        ),
        (
            fake_001f22e8,
            s04,
            OVERRIDE_001F22E8,
            f_001f22e8__generated,
            0x001f_22e8
        ),
        (
            fake_001f2aa0,
            s04,
            OVERRIDE_001F2AA0,
            f_001f2aa0__generated,
            0x001f_2aa0
        ),
        (
            fake_001f2db0,
            s04,
            OVERRIDE_001F2DB0,
            f_001f2db0__generated,
            0x001f_2db0
        ),
        (
            fake_0020eda0,
            s05,
            OVERRIDE_0020EDA0,
            f_0020eda0__generated,
            0x0020_eda0
        ),
        (
            fake_0020fb40,
            s05,
            OVERRIDE_0020FB40,
            f_0020fb40__generated,
            0x0020_fb40
        ),
        (
            fake_0021d1a0,
            s05,
            OVERRIDE_0021D1A0,
            f_0021d1a0__generated,
            0x0021_d1a0
        ),
        (
            fake_0021d9a0,
            s05,
            OVERRIDE_0021D9A0,
            f_0021d9a0__generated,
            0x0021_d9a0
        ),
        (
            fake_0021e1b0,
            s05,
            OVERRIDE_0021E1B0,
            f_0021e1b0__generated,
            0x0021_e1b0
        ),
        (
            fake_0021e750,
            s05,
            OVERRIDE_0021E750,
            f_0021e750__generated,
            0x0021_e750
        ),
        (
            fake_0021e7a8,
            s05,
            OVERRIDE_0021E7A8,
            f_0021e7a8__generated,
            0x0021_e7a8
        ),
        (
            fake_0021e7e0,
            s05,
            OVERRIDE_0021E7E0,
            f_0021e7e0__generated,
            0x0021_e7e0
        ),
        (
            fake_0021ed48,
            s05,
            OVERRIDE_0021ED48,
            f_0021ed48__generated,
            0x0021_ed48
        ),
        (
            fake_0021f338,
            s05,
            OVERRIDE_0021F338,
            f_0021f338__generated,
            0x0021_f338
        ),
        (
            fake_0021f660,
            s05,
            OVERRIDE_0021F660,
            f_0021f660__generated,
            0x0021_f660
        ),
        (
            fake_0021f9b0,
            s05,
            OVERRIDE_0021F9B0,
            f_0021f9b0__generated,
            0x0021_f9b0
        ),
        (
            fake_0021fd38,
            s05,
            OVERRIDE_0021FD38,
            f_0021fd38__generated,
            0x0021_fd38
        ),
        (
            fake_002200c0,
            s05,
            OVERRIDE_002200C0,
            f_002200c0__generated,
            0x0022_00c0
        ),
        (
            fake_002204a0,
            s05,
            OVERRIDE_002204A0,
            f_002204a0__generated,
            0x0022_04a0
        ),
        (
            fake_00220ad0,
            s05,
            OVERRIDE_00220AD0,
            f_00220ad0__generated,
            0x0022_0ad0
        ),
        (
            fake_00309ba8,
            s10,
            OVERRIDE_00309BA8,
            f_00309ba8__generated,
            0x0030_9ba8
        ),
        (
            fake_00317670,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_00391cb0,
            s12,
            OVERRIDE_00391CB0,
            f_00391cb0__generated,
            0x0039_1cb0
        ),
        (
            fake_00391e30,
            s12,
            OVERRIDE_00391E30,
            f_00391e30__generated,
            0x0039_1e30
        ),
        (
            fake_00391fb0,
            s12,
            OVERRIDE_00391FB0,
            f_00391fb0__generated,
            0x0039_1fb0
        ),
        (
            fake_003921f0,
            s12,
            OVERRIDE_003921F0,
            f_003921f0__generated,
            0x0039_21f0
        ),
        (
            fake_00392430,
            s12,
            OVERRIDE_00392430,
            f_00392430__generated,
            0x0039_2430
        ),
        (
            fake_00392680,
            s12,
            OVERRIDE_00392680,
            f_00392680__generated,
            0x0039_2680
        ),
        (
            fake_00392908,
            s12,
            OVERRIDE_00392908,
            f_00392908__generated,
            0x0039_2908
        ),
        (
            fake_004166f4,
            s15,
            OVERRIDE_004166F4,
            f_004166f4__generated,
            0x0041_66f4
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
        (
            fake_00416810,
            s15,
            OVERRIDE_00416810,
            f_00416810__generated,
            STRLEN
        ),
    );

    /// A tame word for an unnamed field: a small integer, a float of the test set, a pointer into
    /// the scratch floats, zero or -1 (no field drives a loop or a wild pointer).
    fn tame(rng: &mut Rng) -> u32 {
        let r = rng.next_u32();
        match r % 7 {
            0 => (r >> 8) % 5,
            1 | 2 => FLOATS[(r >> 8) as usize % FLOATS.len()],
            3 => SCRATCH + ((r >> 8) & 0xff0),
            4 | 5 => 0,
            _ => 0xffff_ffff,
        }
    }

    fn fill_tame(c: &mut Cpu, base: u32, bytes: u32, rng: &mut Rng) {
        for off in (0..bytes).step_by(4) {
            let word = tame(rng);
            c.bus.write32(base + off, word);
        }
    }

    fn fill_floats(c: &mut Cpu, base: u32, words: u32, rng: &mut Rng) {
        for k in 0..words {
            let word = FLOATS[rng.next_u32() as usize % FLOATS.len()];
            c.bus.write32(base + 4 * k, word);
        }
    }

    /// The fonts as the real measure and line break need them: glyphs `0x20..=0x7e` in order,
    /// small deterministic metrics.
    fn native_fonts(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        for k in 0..95u32 {
            let glyph = GLYPHS + 12 * k;
            let h = fakes::mix((seed as u64) << 16 | k as u64);
            c.bus.write16(glyph, 0x20 + k as u16);
            c.bus.write8(glyph + 2, 3 + (h & 7) as u8);
            c.bus.write8(glyph + 3, 4 + (h >> 4 & 7) as u8);
            c.bus.write8(glyph + 8, 4 + (h >> 8 & 7) as u8);
            c.bus.write8(glyph + 9, (h >> 12 & 3) as u8);
            c.bus
                .write8(glyph + 10, ((h >> 16 & 3) as u8).wrapping_sub(1));
        }
        for f in [FONT, FONT_W] {
            fill_floats(c, f, 0x40, rng);
            c.bus.write32(f, 95);
            c.bus.write32(f + 4, GLYPHS);
            c.bus.write32(f + 8, GLYPHS + 12);
            c.bus.write32(f + 0xc, 0x20);
            c.bus.write32(f + 0x10, 0x7e);
            c.bus
                .write32(f + font::LINE_HEIGHT, 8 + rng.next_u32() % 20);
            for k in 0..2 {
                let scale = sane_scale(u64::from(rng.next_u32()));
                c.bus.write32(f + font::BASE_SCALE + 4 * k, scale);
                // The shadow offset the font setup leaves (2, 2): the arm-entry tests start
                // after it, and the line break subtracts it from the wrap width.
                c.bus.write32(f + font::OFFSET + 4 * k, TWO.0);
            }
        }
    }

    /// The `.bss` globals the function and its arms read.
    fn globals(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        const COLOURS: [u32; 8] = [
            0x0000_0000,
            0x3f80_0000,
            0x3f00_0000,
            0x3e80_0000,
            0x3f40_0000,
            0x3dcc_cccd,
            0x3f66_6666,
            0x3f19_999a,
        ];
        for off in (0x004c_84a0..0x004c_88e0).step_by(4) {
            c.bus
                .write32(off, COLOURS[rng.next_u32() as usize % COLOURS.len()]);
        }
        for k in 0..512u32 {
            let x = (k as f32 * std::f32::consts::TAU / 512.0).psin() * 0.999;
            c.bus.write32(SINE + 4 * k, x.to_bits());
        }
        for k in 0..5 {
            let word = rng.next_u32();
            c.bus.write32(RENDER_STATE_TEMPLATE + 4 * k, word);
        }
        let options = if seed % 16 == 11 {
            0x8000_0000 | rng.next_u32() >> 2
        } else {
            sel(seed, 2, &[0u32, 0x4000_0000, 0xc000_0000, 0x1234_5678])
        };
        c.bus.write32(OPTIONS, options);
        c.bus
            .write32(PROGRESS_GATE, sel(seed, 3, &[0u32, 1, 2, 0xffff_ffff]));
    }

    /// One screen's item list: `count` items cycling through the kinds, each with a progress, a
    /// count, a parameter, a value and a text.
    fn items(c: &mut Cpu, seed: u32, list: u32, count: u32, salt: u32) {
        for i in 0..count {
            let at = list + i * item::STRIDE;
            let k = salt.wrapping_mul(31) ^ i;
            let kind = KINDS[((seed as usize) * 11 + (i as usize) * 7 + salt as usize) % 55];
            let kind = if i == 24 && seed % 3 == 0 {
                item::PULSE_KIND as u32
            } else {
                kind
            };
            let t = TS[digit(seed, 100 + k, TS.len())];
            let duration = sel(seed, 200 + k, &[1.0f32, 1.0, 2.0, 0.5]);
            c.bus.write32(at + item::KIND, kind);
            c.bus.write32(at + item::DURATION, duration.to_bits());
            c.bus.write32(at + item::ELAPSED, (t * duration).to_bits());
            c.bus.write32(
                at + item::COUNT,
                sel(seed, 300 + k, &[0u32, 1, 2, 5, 9, 0xffff_ffff]),
            );
            c.bus.write32(
                at + item::PARAM,
                sel(seed, 400 + k, &[0u32, 1, 2, 3, 4, 0xffff_ffff]),
            );
            let value = sel(
                seed,
                500 + k,
                &[0i32, 5, -5, 120, -6000, 99_999, -5000, 1_000_000],
            );
            c.bus.write32(at + item::VALUE, value as u32);
            for off in (item::TEXT..item::STRIDE).step_by(4) {
                c.bus.write32(at + off, 0);
            }
            put_text(c, at + item::TEXT, TEXTS[digit(seed, 600 + k, TEXTS.len())]);
        }
    }

    /// The whole world the function reads: the HUD object, the fonts, the UI, the game, the AI,
    /// the riders, their screens and items, the script manager, the net object.
    fn world(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        globals(c, seed, rng);
        fill_floats(c, SCRATCH, 0x400, rng);
        native_fonts(c, seed, rng);
        put_text(c, NAME, sel(seed, 4, &["Ace", "", "Moby Jones"]));
        put_wide(c, WIDE, sel(seed, 5, &["GO!", "", "RESUMING GAME"]));
        let players = sel(seed, 6, &[1u32, 1, 1, 2, 2]);
        let second = players == 2 || digit(seed, 7, 4) == 0;

        // The HUD object.
        fill_tame(c, THIS, 0x1000, rng);
        let flags = if seed % 8 == 0 {
            0xffff_ffff
        } else if seed % 8 == 1 {
            0
        } else {
            rng.next_u32() | rng.next_u32()
        };
        c.bus.write32(THIS + hud::FLAGS, flags);
        c.bus.write32(THIS + hud::HOLD_A, (seed % 16 == 5) as u32);
        c.bus.write32(THIS + hud::HOLD_B, (seed % 16 == 9) as u32);
        c.bus.write32(THIS + hud::FONT_W, FONT_W);
        c.bus.write32(THIS + hud::FONT, FONT);
        put_wide(
            c,
            THIS + hud::TEXT_A,
            sel(seed, 8, &["HELLO", "TWO WORDS", ""]),
        );
        put_wide(
            c,
            THIS + hud::TEXT_B,
            sel(seed, 9, &["X", "A LONGER TEXT B"]),
        );
        c.bus
            .write32(THIS + hud::SLIDE_TIMER, sel(seed, 10, &FLOATS));
        c.bus
            .write32(THIS + hud::OPTION_ICON_T, sel(seed, 11, &FLOATS));
        c.bus
            .write32(THIS + hud::MESSAGE_TIMER, sel(seed, 12, &FLOATS));
        c.bus.write32(
            THIS + hud::MESSAGE_ID,
            sel(seed, 13, &[0u32, 0, 8, 0x3a, 0x50, 1]),
        );
        c.bus.write32(
            THIS + hud::MESSAGE_PARAM,
            sel(seed, 14, &[0u32, 3, 0xffff_fffe]),
        );
        for m in 0..2u32 {
            let meter = THIS + hud::METERS + m * hud::METER_STRIDE;
            let slot = match (m, second) {
                (0, _) if seed % 32 == 3 => 0xffff_ffff,
                (0, _) => 0,
                (1, true) => 1,
                _ => 0xffff_ffff,
            };
            c.bus.write32(meter + meter::PLAYER, slot);
            // The opponent side: the game only sets 0 or 1 (the typed score halts on others).
            c.bus.write32(meter + 4, sel(seed, 40 + m, &[0u32, 1]));
            c.bus
                .write32(meter + meter::CLEAR, rng.next_u32() & rng.next_u32());
            c.bus
                .write32(meter + meter::SET, rng.next_u32() & rng.next_u32());
            c.bus.write32(
                meter + meter::STYLE,
                sel(seed, 15 + m, &[1u32, 2, 3, 4, 5, 6, 0]),
            );
            for off in [0x64u32, 0x68, 0x70, 0x74, 0x78, 0x7c] {
                c.bus.write32(meter + off, sel(seed, 20 + off + m, &FLOATS));
            }
        }
        // The leaderboard rows' rider indexes.
        for k in 0..3u32 {
            c.bus
                .write32(THIS + 0x3ec + 0x18 * k, sel(seed, 30 + k, &[0u32, 1, 2, 5]));
        }

        // The UI with its render-state stack and vtable.
        fill_tame(c, UI, 0x1100, rng);
        for off in (0..0x100).step_by(4) {
            let word = rng.next_u32();
            c.bus.write32(RSTATE + off, word);
        }
        c.bus.write32(UI + ui::RENDER_STATE, RSTATE + 0x28);
        c.bus.write32(UI + ui::VTABLE, UI_VT);
        let delta = sel(seed, 40, &[0u16, 0, 4, 0xfff8]);
        for slot in UI_SLOTS {
            c.bus.write16(UI_VT + slot, delta);
            c.bus.write16(UI_VT + slot + 2, 0);
            c.bus.write32(UI_VT + slot + 4, VFN + slot);
        }

        // The application, the game module, the AI.
        fill_tame(c, APP, 0x100, rng);
        c.bus.write32(APP + app::GAME, GAME);
        c.bus.write32(APP + app::STRINGS, STRTAB);
        c.bus.write32(APP + app::GOAL, GOAL);
        c.bus
            .write32(GOAL + 0x7c, sel(seed, 41, &[0u32, 3, 25, 0xffff_ffff]));
        c.bus.write32(STRTAB + 4, STRVT);
        c.bus.write16(STRVT + 0x20, sel(seed, 42, &[0u16, 8]));
        c.bus.write32(STRVT + 0x24, LOOKUP);
        c.bus.write32(VIEWMAN + NUM_VIEW, players);
        let replay = match seed % 32 {
            13 => 5,
            14 => 12,
            30 => 0xffff_ffff,
            _ => 0,
        };
        c.bus.write32(REPLAY, replay);
        // Half of the seeds hold the replay as a live typed object (its state is read).
        if seed % 2 == 0 {
            adopt_replay(c, REPLAY);
        }
        for off in (0..0x300).step_by(4) {
            c.bus.write32(GAME + off, 0);
            c.bus.write32(AI + off, 0);
        }
        c.bus.write32(GAME + 0x0c, AI);
        c.bus.write32(GAME + 0x28, REPLAY);
        c.bus.write32(GAME + 0x30, WSCRIPT);
        c.bus.write32(GAME + 0x84, VIEWMAN);
        c.bus
            .write32(AI + 0x18, sel(seed, 43, &[0u32, 0, 600, 0xffff_fffb, 3700]));
        c.bus.write32(AI + 0x1c, sel(seed, 44, &[0u32, 1, 90, 200]));
        let riders = [
            PLAYERS[0], PLAYERS[1], OTHERS[0], OTHERS[1], PLAYERS[0], PLAYERS[1],
        ];
        for (k, rider) in riders.into_iter().enumerate() {
            c.bus.write32(AI + 0x28 + 4 * k as u32, rider);
        }
        c.bus.write32(AI + 0x40, PLAYERS[0]);
        c.bus.write32(AI + 0x44, PLAYERS[1]);
        for k in 0..5u32 {
            c.bus.write32(AI + 0x48 + 4 * k, OTHERS[(k & 1) as usize]);
        }
        c.bus.write32(AI + 0x78, sel(seed, 45, &[2u32, 4, 6]));
        c.bus.write32(AI + 0x7c, sel(seed, 46, &[0u32, 1, 2]));

        // The riders, their screens and items, the opponents.
        for k in 0..2usize {
            let player = PLAYERS[k];
            fill_tame(c, player, 0x1000, rng);
            c.bus.write32(player + 0x18, player);
            c.bus.write32(player + player::SCREEN, SCREENS[k]);
            let index = if k == 0 && seed % 16 == 6 {
                1
            } else {
                k as u32
            };
            c.bus.write32(player + player::INDEX, index);
            c.bus
                .write32(player + 0x470, sel(seed, 47 + k as u32, &FLOATS));
            c.bus
                .write32(player + 0x87c, sel(seed, 49 + k as u32, &[0u32, 1]));
            hold_live_at::<Rider>(c, player, &[0x470, 0x87c]);
            let screen = SCREENS[k];
            fill_tame(c, screen, 0x400, rng);
            c.bus.write32(
                screen + 0x198,
                sel(seed, 51 + k as u32, &[0u32, 1500, 0xffff_ff00, 123_456]),
            );
            let count = sel(seed, 53 + k as u32, &[0u32, 1, 3, 8, 12, 26, 30]);
            let list = if seed % 32 == 21 { 0 } else { ITEMS[k] };
            c.bus.write32(screen + screen::ITEMS, list);
            c.bus.write32(
                screen + screen::COUNT,
                if list == 0 { count.min(1) } else { count },
            );
            if list != 0 {
                items(c, seed, list, count, k as u32);
            }
            let other = OTHERS[k];
            fill_tame(c, other, 0x200, rng);
            c.bus.write32(other + 0x18, PLAYERS[k ^ 1]);
            c.bus.write32(other + player::SCREEN, SCREENS[k ^ 1]);
        }

        // The script manager, the net object and the gp words.
        for off in (0..0x100).step_by(4) {
            let word = rng.next_u32() & 0x0303_0303;
            c.bus.write32(WSCRIPT + off, word);
        }
        // Half of the seeds hold the manager as the game does: a live typed object.
        if digit(seed, 57, 2) == 0 {
            difftest::adopt_stale::<WScriptMan>(c, WSCRIPT);
        }
        fill_tame(c, NET, 0x400, rng);
        c.bus.write32(
            NET + 0x3fc,
            sel(seed, 55, &[0u32, 0xffff_fffd, 1, 59, 60, 61, 125]),
        );
        let skip = if seed % 32 == 7 { 0x8000_0001 } else { 0 };
        c.bus
            .write32(GAME_GP.wrapping_add(GP_SKIP_RENDER as u32), skip);
        c.bus.write32(GAME_GP.wrapping_sub(0x854), UI);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), APP);
        c.bus
            .write32(GAME_GP.wrapping_add(GP_WSCRIPTMAN as u32), WSCRIPT);
        let net = if digit(seed, 56, 3) == 0 { NET } else { 0 };
        c.bus.write32(GAME_GP.wrapping_sub(0x204), net);
    }

    /// The two element layouts (`LAYOUT_1P`, `LAYOUT_2P`: 80 `HudElemDef`s of 0x24 bytes each,
    /// image data) with plausible own values: a position on the screen, an explicit size of 300
    /// to 460 (wider than the longest fixture word at the largest scales) by 16 to 120, a scale
    /// of 0.5 to 1.5, a colour, the alignment bytes and a layer. On hash words an element can be
    /// narrower than one glyph, and the old line-break loops over it never end.
    pub(crate) fn sane_layouts(c: &mut Cpu, seed: u32) {
        const SCALES: [f32; 5] = [0.5, 0.75, 1.0, 1.25, 1.5];
        const LANES: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
        for (t, table) in [LAYOUT_1P, LAYOUT_2P].into_iter().enumerate() {
            for k in 0..80u32 {
                let h = fakes::mix(u64::from(seed) << 24 ^ (t as u64) << 16 ^ u64::from(k));
                let def = table + 0x24 * k;
                c.bus.write16(def, (h % 640) as u16);
                c.bus.write16(def + 2, ((h >> 10) % 448) as u16);
                c.bus.write16(def + 4, 300 + ((h >> 20) % 161) as u16);
                c.bus.write16(def + 6, 16 + ((h >> 30) % 105) as u16);
                for lane in 0..2u32 {
                    let scale = SCALES[((h >> (36 + 3 * lane)) % 5) as usize];
                    c.bus.write32(def + 8 + 4 * lane, scale.to_bits());
                }
                for lane in 0..4u32 {
                    let v = LANES[((h >> (42 + 3 * lane)) % 5) as usize];
                    c.bus.write32(def + 0x10 + 4 * lane, v.to_bits());
                }
                c.bus.write8(def + 0x20, ((h >> 54) % 3) as u8);
                c.bus.write8(def + 0x21, ((h >> 56) % 3) as u8);
                c.bus.write8(def + 0x22, ((h >> 58) % 20) as u8);
                c.bus.write8(def + 0x23, 0);
            }
        }
    }

    /// The specifier table `vfprintf` (0x41b658) scans a format with before it picks the float
    /// or the integer formatter (`0x49a320`, one word per byte 'E'..='g'): 0x41b6e8 (float) for
    /// 'E', 'G', 'e', 'f', 'g', else 0x41b6fc (continue). Its targets are function starts of the
    /// generated code, so the oracle does not lay it over the synthetic image, and the typed
    /// `vfprintf` halts on a hash word ("unknown specifier arm").
    pub(crate) fn vfprintf_float_table(c: &mut Cpu) {
        for i in 0..0x23u32 {
            let spec = 0x45 + i as u8;
            let arm = if b"EGefg".contains(&spec) {
                0x0041_b6e8
            } else {
                0x0041_b6fc
            };
            c.bus.write32(0x0049_a320 + 4 * i, arm);
        }
    }

    /// Where [`after_items_data`] puts the trick-name parts (six strings of 0x10 bytes).
    const TRICK_PARTS: u32 = AREA + 0xf000;

    /// The game data the after-items block reads from the image: the C library state and the
    /// mission lines' formats of its `sprintf`, and the trick-name tables of `Trick_BuildName`
    /// (every slot of the pointer tables at `0x43cf40..0x43d3a0` and the two grab-name slots at
    /// `gp - 0x2100`) pointing at short own words. On hash words the name is built from hash
    /// pointers and the old line-break loop over it never ends.
    fn after_items_data(c: &mut Cpu) {
        difftest::c_library(c);
        vfprintf_float_table(c);
        for (at, fmt) in [
            (0x0046_ebe0, "GOAL %d"),
            (0x0046_ebf0, "%d/%d"),
            (0x0046_ec00, "%d.%02dM"),
        ] {
            difftest::put_c_str(c, at, fmt);
        }
        const PARTS: [&str; 6] = ["", "BS ", "AIR ", "GRAB ", "SPIN ", "720 "];
        for (k, part) in PARTS.iter().enumerate() {
            difftest::put_c_str(c, TRICK_PARTS + 0x10 * k as u32, part);
        }
        let part = |k: u32| TRICK_PARTS + 0x10 * (fakes::mix(u64::from(k)) % 6) as u32;
        for (k, slot) in (0x0043_cf40..0x0043_d3a0u32).step_by(4).enumerate() {
            c.bus.write32(slot, part(k as u32));
        }
        for k in 0..2u32 {
            c.bus
                .write32(GAME_GP.wrapping_sub(0x2100) + 4 * k, part(0x100 + k));
        }
    }

    /// The machine, the read-only image, the fakes and the world for `seed`.
    fn machine(c: &mut Cpu, seed: u32, salt: u64, unwind_period: u32) -> Rng {
        let mut rng = fakes::machine(c, seed, 0x4e34_3645_0000_0000 ^ salt, 0);
        difftest::elf_image(c);
        if salt == 0x001e_ee44 {
            difftest::put_c_str(c, 0x004a_22c0, "+%s");
        }
        if matches!(
            salt,
            0x001e_e8a0
                | 0x001e_e690
                | 0x001e_e46c
                | 0x001e_cffc
                | 0x001e_f624
                | 0x001e_f850
                | 0x001e_f924
                | 0x001e_f468
                | 0x001e_dc6c
                | 0x001e_fad4
                | 0x001e_c3f8
        ) {
            // Format conversions and plausible timing constants for the text arms.
            for (at, fmt) in [
                (0x004a_12c0, "%d"),
                (0x004a_2138, "%d"),
                (0x004a_2298, "+%d"),
                (0x004a_22a0, "%s"),
                (0x004a_22b0, "%dX"),
                (0x004a_22c0, "+%s"),
                (0x004a_22c8, "Chain"),
                (0x004a_22d8, "X%s"),
                (0x0046_eb70, "%dX Chain"),
                (0x0046_eb50, "GOAL: %d"),
                (0x0046_ebc0, "Gather: +%s"),
            ] {
                difftest::put_c_str(c, at, fmt);
            }
            c.bus.write32(0x004a_2eec, 0);
            // Give each arm its own phase factors and amplitude so a swapped address shows.
            let pulses = [
                0x0049_da28,
                0x0049_da4c,
                0x0049_da78,
                0x0049_da94,
                0x0049_daa8,
                0x0049_dad0,
                0x0049_dae4,
            ];
            for (i, at) in pulses.into_iter().enumerate() {
                let i = i as f32;
                let pulse = [
                    (4.0 + i * 0.25) * std::f32::consts::PI,
                    80.0 + i,
                    0.2 + i * 0.01,
                ];
                difftest::put_words(c, at, &pulse.map(f32::to_bits));
            }
            for at in [0x0049_da70, 0x0049_da8c] {
                difftest::put_words(c, at, &[0.3f32, 10.0 / 3.0].map(f32::to_bits));
                difftest::put_words(c, at + 20, &[0.6f32, 10.0 / 3.0].map(f32::to_bits));
            }
            difftest::put_words(c, 0x0049_dadc, &[0.2f32, 5.0].map(f32::to_bits));
            difftest::put_words(
                c,
                0x0049_db60,
                &[1.0f32 / 60.0, 0.1, 0.6, 5.0 / 3.0, 0.6, 0.4].map(f32::to_bits),
            );
        }
        // The after-items block and the whole entry (`ENTRY`).
        if matches!(salt, 0x001e_fad4 | 0x001e_c3f8) {
            after_items_data(c);
        }
        // The wrapped-text arm, the after-items block (the trick name) and the whole entry break
        // texts at an element's width.
        if matches!(salt, 0x001e_d8fc | 0x001e_fad4 | 0x001e_c3f8) {
            sane_layouts(c, seed);
        }
        install_fakes();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SEED, seed ^ salt as u32);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(
            UNWIND_AT,
            if seed % 4 != 3 {
                u32::MAX
            } else {
                (seed / 4) % unwind_period
            },
        );
        // Words the old body reads from its own frame but never writes: both sides read zero.
        for off in (0..0x4000).step_by(4) {
            c.bus.write32(difftest::SP - 0x4000 + off, 0);
        }
        world(c, seed, &mut rng);
        rng
    }

    /// The real-run entries leave the comparison; `f12`/`f13` of callees that take no floats are
    /// not compared.
    fn map(_: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let target = call[0] as u32;
        if mode(target) == Mode::Real {
            return fakes::Map::Drop(0);
        }
        if takes_floats(target) {
            fakes::Map::Keep
        } else {
            let mut args = *call;
            args[5] = 0;
            args[6] = 0;
            fakes::Map::As(args)
        }
    }

    /// Below the compared stack window: the frames of the real-run callees.
    const SKIP: [std::ops::Range<u32>; 1] = [difftest::SP - 0x4000..difftest::SP - 0x1000];

    // Branches reached by the whole-function fixtures (seeds pick them; `seed % 4 == 3` unwinds
    // the call numbered `(seed / 4) % 48`; fake answers are keyed by call index and target; every
    // third call changes state behind the caller's back):
    // - prologue: rendering off (`gp + 0x1450` set: nothing called, `v0` the word); the UI's
    //   vtable deltas 0, 4 and -8; width and height answers positive, zero, negative (the halved
    //   unsigned conversion) and with a high word; one and two players (both layouts); text A with
    //   its backing rect and text B each on and off (FLAGS all, none, ~3/4 of the bits, a bit
    //   flipped behind the caller's back between the tests); the fading text with HOLD_B, the
    //   flag and the slide timer each deciding; the option icon text with its time negative,
    //   zero and positive; options hidden and shown; the bail on HOLD_A, HOLD_B, a replay in its
    //   first frames (5, -1) and not (0, 12);
    // - meters: the first meter unused (straight to the tail), one meter, two meters (the second
    //   rider's index past the players skips its items); race time styles 1, 2 and others with
    //   F's bit on and off; F from the HUD flags and the meter's clear/set masks;
    // - items: no item list (address 0: the item-24 probe and the item read at 0), counts 0, 1,
    //   3, 8, 12, 26, 30 (the count shrinking behind the caller's back), every kind 0..51 and
    //   kinds 0x34, 0x40, -1 (no arm), item 24 of the pulse kind or not, progress over the arms'
    //   thresholds with durations 1, 2 and 0.5, counts, parameters, values and texts as in
    //   section 5 of the plan;
    // - after-items, message tail (ids 0, 8, 0x3a, 0x50, 1; net absent or with its frames
    //   negative, zero and positive, the time left on and off) and the epilogue on every seed that
    //   does not bail.
    // Not reached: a meter rider slot outside 0..5 (the typed body halts; the old body reads past
    // the AI's rider array).
    #[test]
    fn c_ov_state_hud1p_render_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s04::f_001ec3f8__generated(c);
        }
        fn typed(c: &mut Cpu) {
            a_c_ov_state_hud1p_render(c);
        }
        fakes::boundary_mapped(
            old,
            typed,
            1280,
            &|c, seed| {
                machine(c, seed, u64::from(ENTRY), 48);
                // Half of the seeds read a live typed view manager (stale guest bytes).
                if digit(seed, 950, 2) == 0 {
                    difftest::adopt_stale::<GameViewMan>(c, VIEWMAN);
                }
                c.pc = ENTRY;
                c.g[A0][0] = match seed % 3 {
                    0 => sx(THIS),
                    1 => 0x1234_5678_0000_0000 | u64::from(THIS),
                    _ => u64::from(THIS),
                };
            },
            map,
            &SKIP,
        );
    }

    // -----------------------------------------------------------------------------------------
    // The arm-entry kit (map.md section 5): the old body entered at an arm's block with its frame
    // built as the loop head leaves it, against `part` and what follows the arm on the typed side.

    /// Where an arm-entry test enters the old body and which kinds the item takes.
    pub(crate) struct ArmSetup {
        /// The block the old body is entered at: an arm's jump-table target (0x330 = 1: the
        /// after-items are skipped), or the after-items block 0x1efad4 (0x330 = 0).
        pub entry: u32,
        /// The kinds the entered item takes (one per seed, in turn).
        pub kinds: &'static [u32],
        /// Enter the after-items block instead of an arm.
        pub after_items: bool,
    }

    /// An arm: the part function under test.
    pub(crate) type ArmFn = fn(&mut Cpu, &mut HudRender, &Item) -> Res<()>;

    thread_local! {
        static ARM: Cell<Option<(&'static ArmSetup, ArmFn)>> = const { Cell::new(None) };
    }

    /// The machine for one arm-entry run: the world of the whole-function tests, the entered item
    /// (index 0..3 on the first screen, the screen holding `index + 1` items), the old frame at
    /// [`FRAME`] (the context words 0x320..0x370, the return address at 0x380) and the registers
    /// the loop head leaves (`s4` item, `s5` index + 1, `s6` this, `f22` t, `f25..f29`, and the
    /// dispatch's scratch). Message id 0, no net object, meter index 1 (`0x370` = 2: the meter
    /// loop ends). Returns the context and the item as the typed side sees them.
    pub(crate) fn fixture(c: &mut Cpu, seed: u32, setup: &ArmSetup) -> (HudRender, Item) {
        let mut rng = machine(c, seed, u64::from(setup.entry), 12);
        c.bus
            .write32(GAME_GP.wrapping_add(GP_SKIP_RENDER as u32), 0);
        c.bus.write32(GAME_GP.wrapping_sub(0x204), 0);
        c.bus.write32(THIS + hud::MESSAGE_ID, 0);
        let index = digit(seed, 900, 4) as u32;
        let list = ITEMS[0];
        items(c, seed, list, index + 1, 7);
        let kind = setup.kinds[(seed as usize) % setup.kinds.len()];
        let at = list + index * item::STRIDE;
        c.bus.write32(at + item::KIND, kind);
        c.bus.write32(SCREENS[0] + screen::ITEMS, list);
        c.bus.write32(SCREENS[0] + screen::COUNT, index + 1);
        let players = c.bus.read32(VIEWMAN + NUM_VIEW);
        let (layout, seg, seg2) = if players == 1 {
            (LAYOUT_1P, hud::SEG_1P, hud::SEG2_1P)
        } else {
            (LAYOUT_2P, hud::SEG_2P, hud::SEG2_2P)
        };
        let meter = THIS + hud::METERS + hud::METER_STRIDE;
        let flags = rng.next_u32() | rng.next_u32();
        // The panel row. After the items also rows whose word and signed low byte differ: 9 or
        // more as a word, but below 9 as a byte (0x80, 0x101), and the other way round (-247).
        // By the seed itself: `sel` reaches only three of eight values.
        let panel_row = if setup.after_items {
            const ROWS: [i32; 8] = [0, 1, 2, 3, -1, -247, 0x80, 0x101];
            ROWS[seed as usize % 8] as u32
        } else {
            sel(seed, 901, &[0u32, 1, 2, 3])
        };
        let words: [(u32, u32); 17] = [
            (0x320, players),
            (0x324, layout),
            (0x328, THIS + seg),
            (0x32c, THIS + seg2),
            (0x330, (!setup.after_items) as u32),
            (0x334, 1),
            (0x338, meter),
            (0x33c, panel_row),
            (0x340, PLAYERS[0]),
            (0x344, SCREENS[0]),
            (0x348, flags),
            (0x34c, sel(seed, 902, &[0u32, 1])),
            (0x350, sel(seed, 903, &[0u32, NAME, THIS + hud::TEXT_A])),
            (0x354, index),
            (0x358, at + item::TEXT),
            (0x35c, c.bus.read32(at + item::COUNT)),
            (0x360, c.bus.read32(at + item::PARAM)),
        ];
        for (off, word) in words {
            c.bus.write32(FRAME + off, word);
        }
        c.bus.write32(FRAME + 0x370, 2);
        // The constants the prologue writes into its frame and the arms lend by pointer: UNIT
        // (1, 1) at 0x30 and the shadow colour (1, 0, 0, 0) at 0x40.
        for (off, word) in [
            (0x30, ONE.0),
            (0x34, ONE.0),
            (0x40, ONE.0),
            (0x44, 0),
            (0x48, 0),
            (0x4c, 0),
        ] {
            c.bus.write32(FRAME + off, word);
        }
        c.bus.write64(FRAME + 0x380, sx(difftest::RA));
        let duration = c.bus.read32(at + item::DURATION);
        let elapsed = c.bus.read32(at + item::ELAPSED);
        let t = FpuF32(elapsed).div(FpuF32(duration));
        c.g[S4][0] = sx(at);
        c.g[S5][0] = u64::from(index + 1);
        c.g[S6][0] = sx(THIS);
        c.g[A0][0] = sx(setup.entry);
        c.g[A1][0] = sx(at + item::TEXT);
        c.g[A2][0] = u64::from(index);
        c.g[A3][0] = c.lw(at + item::COUNT);
        c.g[T0][0] = c.lw(at + item::PARAM);
        c.g[V0][0] = sx(ITEM_JUMP_TABLE);
        c.g[V1][0] = sx(ITEM_JUMP_TABLE.wrapping_add(kind.wrapping_shl(2)));
        c.f[0] = duration;
        c.f[1] = elapsed;
        c.f[22] = t.0;
        c.f[25] = sel(seed, 904, &[0x3f80_0000u32, 0x3f8c_cccd, 0x3f66_6666]);
        c.f[26] = sel(seed, 905, &[0xbf80_0000u32, 0, 0x3f00_0000]);
        c.f[27] = sel(seed, 906, &[0xbf80_0000u32, 0, 0x3e80_0000, 0x3f80_0000]);
        c.f[28] = sel(seed, 907, &[0u32, 0x3f80_0000, 0x3f00_0000]);
        c.f[29] = sel(seed, 908, &[0x3f80_0000u32, 0x3f00_0000, 0]);
        c.pc = setup.entry;
        context_from_frame(c)
    }

    /// The context and the item from the old frame and the head's registers.
    pub(crate) fn context_from_frame(c: &mut Cpu) -> (HudRender, Item) {
        let w = |c: &mut Cpu, off: u32| c.lw(FRAME + off);
        let at = c.g[S4][0];
        let r = HudRender {
            this: c.g[S6][0],
            players: w(c, 0x320) as i64,
            layout: w(c, 0x324),
            seg: w(c, 0x328),
            seg2: w(c, 0x32c),
            options_hidden: w(c, 0x330) != 0,
            m: w(c, 0x334),
            meter: w(c, 0x338),
            panel_row: w(c, 0x33c),
            player: w(c, 0x340),
            screen: w(c, 0x344),
            flags: w(c, 0x348),
            recovered: w(c, 0x34c) != 0,
            banner: w(c, 0x350),
            pulse: FpuF32(c.f[25]),
            hint_t: FpuF32(c.f[26]),
            item24_t: FpuF32(c.f[27]),
            hint_fill: FpuF32(c.f[28]),
            collect_t: FpuF32(c.f[29]),
        };
        let it = Item {
            index: w(c, 0x354),
            at,
            kind: c.lw(at as u32) as u32,
            t: FpuF32(c.f[22]),
            text: w(c, 0x358),
            count: w(c, 0x35c) as i64,
            param: w(c, 0x360) as i64,
            value: c.lw((at as u32).wrapping_add(item::VALUE)) as i64,
        };
        (r, it)
    }

    fn store_context(c: &mut Cpu, panel_row: u32, recovered: bool, banner: u32) {
        c.bus.write32(CONTEXT, panel_row);
        c.bus.write32(CONTEXT + 4, recovered as u32);
        c.bus.write32(CONTEXT + 8, banner);
    }

    /// The arm-entry boundary: the old body entered at `setup.entry` against `part` followed by
    /// [`after_arm`] (or `part` = the after-items followed by [`end_meter`]), the context outputs
    /// (panel row, recovered, banner) compared after runs that returned.
    pub(crate) fn arm_boundary(setup: &'static ArmSetup, part: ArmFn, seeds: u32) {
        ARM.with(|a| a.set(Some((setup, part))));
        fn old(c: &mut Cpu) {
            let (setup, _) = ARM.with(|a| a.get()).expect("arm test set up");
            c.g[SP][0] = sx(FRAME);
            c.pc = setup.entry;
            ssx3_ee::s04::f_001ec3f8__generated(c);
            if c.pc == difftest::RA {
                let panel_row = c.bus.read32(FRAME + 0x33c);
                let recovered = c.bus.read32(FRAME + 0x34c) != 0;
                let banner = c.bus.read32(FRAME + 0x350);
                store_context(c, panel_row, recovered, banner);
            }
        }
        fn typed(c: &mut Cpu) {
            let (setup, part) = ARM.with(|a| a.get()).expect("arm test set up");
            let (mut r, it) = context_from_frame(c);
            let done = part(c, &mut r, &it).and_then(|()| {
                if setup.after_items {
                    end_meter(c, &mut r)
                } else {
                    after_arm(c, &mut r, &it)
                }
            });
            if done.is_ok() {
                c.pc = difftest::RA;
                store_context(c, r.panel_row as u32, r.recovered, r.banner as u32);
            }
        }
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                fixture(c, seed, setup);
            },
            map,
            &SKIP,
        );
    }

    /// The after-items block through the kit (the entry function's own use of it; P5's tests
    /// cover the block's branches).
    #[test]
    fn after_items_entry_boundary() {
        static SETUP: ArmSetup = ArmSetup {
            entry: 0x001e_fad4,
            kinds: &[0x40],
            after_items: true,
        };
        fn part(c: &mut Cpu, r: &mut HudRender, _: &Item) -> Res<()> {
            crate::hud_render_after::after_items(c, r)
        }
        arm_boundary(&SETUP, part, 64);
    }

    /// Kinds without an arm through the kit: the loop end, the meter end, the tail, the pop.
    #[test]
    fn no_arm_entry_boundary() {
        static SETUP: ArmSetup = ArmSetup {
            entry: 0x001e_fac0,
            kinds: &[9, 12, 13, 15, 24, 26, 27, 34, 45],
            after_items: false,
        };
        fn part(_: &mut Cpu, _: &mut HudRender, _: &Item) -> Res<()> {
            Ok(())
        }
        arm_boundary(&SETUP, part, 32);
    }
}
