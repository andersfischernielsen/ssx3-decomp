//! n17 writer 2: the `cOVStateHUD1P` family (`ovstatehud.cpp`, `all_in_one_fe.cpp`): the
//! constructors and the destructor, the event handler (`v24`), and the three HUD draw helpers
//! (`DrawRaceTime`, `DrawCollectedCount`, `DrawMissionStatus`). `Init` (0x1e9ad0), `Update`
//! (0x1ea930) and `Render` (0x1ec3f8) stay legacy: see the report (callee-written stack
//! vectors and strings read back across many calls, 59..225 call sites and 119..533 branches
//! each).
//!
//! The HUD state object keeps its address and layout while register-level code still reads it:
//! every field is read and written through the named offsets of `mod hud`. Everything else is
//! Rust: loop counters, switches, float temporaries (PS2 floats through `FpuF32`). The three
//! draw helpers get their element vectors as owned values from the `hud_elements` cores
//! (`elem_position_value`, `elem_size_value`, `elem_scale_value`, `elem_colour_value`,
//! `align_elem_position_value`) and format their texts with the owned `sprintf`
//! (`sprintf_guest_format`); no stack out-vector is written by a register-level callee and read
//! back. Only finished vectors and texts are lent, for one call each, to `HUD_DrawSprite` and
//! the font draws (`lend`). Cycle charges and saved-register spills are absent. Calls into
//! code that is still register-level go through [`call`] by address with every argument register
//! the old body set up that the callee takes (a0..a3, then t0..t3); the lanes past the last
//! argument are left to the dropped-argument audit.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::hud_elements::{
    align_elem_position_value, elem_colour_value, elem_position_value, elem_scale_value,
    elem_size_value,
};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, T0, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::hud::{Hud1P, HudRiderInfo, read_hud, with_hud};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::ui::TextureElement;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

/// A call into register-level code that can unwind.
pub type Res<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers (this file only).

/// `base + field` as a guest address.
pub fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + field` sign-extended into a whole register (an interior pointer).
pub fn sub(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

/// `lw base+field`, sign-extended.
pub fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
pub fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// `lwc1 base+field`: the raw bits of a PS2 float.
pub fn rdf(c: &mut Cpu, base: u64, field: u32) -> FpuF32 {
    FpuF32(c.lwu(at(base, field)) as u32)
}

/// `swc1 base+field`.
pub fn wrf(c: &mut Cpu, base: u64, field: u32, value: FpuF32) {
    c.sw(at(base, field), u64::from(value.0));
}

/// `gp + offset` (a global's address).
pub fn gp_addr(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended: the value of a gp-relative global.
pub fn gp_word(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_addr(c, offset);
    c.lw(address)
}

/// `lwc1 gp+offset`: a `.lit4`/`.sdata` float constant (or a function-static float).
pub fn gp_float(c: &mut Cpu, offset: i32) -> FpuF32 {
    let address = gp_addr(c, offset);
    FpuF32(c.lwu(address) as u32)
}

/// Copy `count` words (a 16-byte colour the old body moved with `ldl/ldr/sdl/sdr` pairs).
pub fn copy_words(c: &mut Cpu, source: u32, destination: u32, count: u32) {
    for i in 0..count {
        let word = c.lwu(source.wrapping_add(4 * i));
        c.sw(destination.wrapping_add(4 * i), word);
    }
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
pub fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Res<u64> {
    assert!(args.len() <= 8);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    for (i, &value) in args.iter().enumerate().skip(4) {
        c.g[T0 + i - 4][0] = value;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// A gcc 2.9x virtual call on `object` whose vtable pointer is at `object + vtable_field`: the
/// slot `{ i16 delta; i16; u32 fn }` at byte offset `slot` of the table, `this = object + delta`,
/// no further argument. The whole `v0`.
pub fn virtual_call(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> Res<u64> {
    let table = rd(c, object, vtable_field);
    let delta = c.lh(at(table, slot));
    let target = c.lw(at(table, slot + 4)) as u32;
    let receiver = sx(at(object, 0).wrapping_add(delta as u32));
    call(c, target, &[receiver])
}

/// The draw-layer bits of the render state (`*(*(gp - 0x854) + 0xe84) + 8`, bits 5..9): the
/// layer is the low word of `layer` (a sign-extended byte or the byte plus a layer offset).
pub fn set_draw_layer(c: &mut Cpu, layer: u64) {
    let ui = gp_word(c, GP_UI);
    let state = rd(c, ui, UI_RENDER_STATE);
    let word = rd(c, state, RENDER_LAYER_WORD) as u32;
    let bits = ((layer as u32) << 5) & 0x3e0;
    wr(
        c,
        state,
        RENDER_LAYER_WORD,
        u64::from((word & 0xffff_fc1f) | bits),
    );
}

// ---------------------------------------------------------------------------------------------
// Guest callees (register-level code this unit still calls) and layouts.

pub const UI_STATE_CTOR: u32 = 0x0039_e2a0;
pub const UI_STATE_DTOR: u32 = 0x0039_e390;
pub const HUD_METER_CTOR: u32 = 0x0020_eaa0;
pub const HUD_METER_DTOR: u32 = 0x0020_eb08;
pub const USTR_COPY: u32 = 0x002c_2508;
pub const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
pub const MUSIC_GET_SONG_TITLE: u32 = 0x002b_40f0;
pub const STR_HASH: u32 = 0x0031_7670;
pub const SPRINTF: u32 = 0x0041_7828;
pub const BE_GET: u32 = 0x0014_dc80;
pub const BE_INTERFACE: u32 = 0x0014_dd58;
pub const BE_TRACK_COLLECTED_COUNT: u32 = 0x0015_3520;
pub const BE_TOTAL_COLLECTIBLES: u32 = 0x0015_3350;
pub const BE_IS_MISSION_COMPLETE: u32 = 0x0015_3d78;
pub const BE_FIND_MISSION: u32 = 0x0015_4240;
pub const SECTION_IS_EVENT_READY: u32 = 0x0022_d390;
pub const HUD_DRAW_SPRITE: u32 = 0x001f_1190;
pub const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;
pub const FONT_DRAW_TEXT_CENTERED: u32 = 0x0039_2908;
pub const FONT_DRAW_TEXT_CENTERED_VARARGS: u32 = 0x001d_ca40;

/// The vtable the HUD state stores (`.data`, `0x470000 + 0x4160`).
pub const HUD1P_VTABLE: u32 = 0x0047_0000 + 0x4160;
/// `cFEState` / `UIState` field every state shares.
pub const STATE_VTABLE: u32 = 0x08;

/// `cOVStateHUD1P` fields (a state object, `UIState` base first).
pub mod hud {
    /// The two `HUDMeter` records (0x8c bytes apart); the meter object sits 8 bytes in.
    pub const METERS: u32 = 0x48;
    pub const METER_COUNT: u32 = 2;
    pub const METER_STRIDE: u32 = 0x8c;
    pub const METER_OBJECT: u32 = 0x8;
    /// The mission the HUD shows (-1: none).
    #[cfg(test)]
    pub const MISSION: u32 = 0x18c;
    #[cfg(test)]
    pub const SONG_TITLE_HASH: u32 = 0x3b4;
    /// The HUD font (`Font*`).
    #[cfg(test)]
    pub const FONT: u32 = 0x42c;
    /// Textures (`UITexture*`): collected-count icon, race-time plates, mission plates.
    #[cfg(test)]
    pub const TEX_COLLECTED: u32 = 0x4a8;
    #[cfg(test)]
    pub const TEX_MISSION: u32 = 0x4cc;
    #[cfg(test)]
    pub const TEX_MISSION_ICON: u32 = 0x4d0;
    /// The wide texts of messages 12..15: text A at `+0x944` (its fade timer at `+0xa44`), text B
    /// at `+0xa48`.
    pub const TEXT_A: u32 = 0x944;
    pub const TEXT_B: u32 = 0xa48;
    /// Flag bits of `mRenderFlags` the event handler sets and clears.
    pub const FLAG_TITLE: u32 = 0x1_0000;
    pub const FLAG_TEXT_A: u32 = 0x2_0000;
    pub const FLAG_TEXT_B: u32 = 0x4_0000;
}

/// A HUD element record (`HudElemDef`, 0x24 bytes): its size-class texture and the three
/// alignment bytes (`align`, `valign`, `layer`) behind the floats.
pub mod hud_elem {
    pub const STRIDE: u32 = 0x24;
    pub const ALIGN_H: u32 = 0x20;
    pub const ALIGN_V: u32 = 0x21;
    pub const LAYER: u32 = 0x22;
}

// Element records inside the HUD data table (`elems + offset`).
pub const COLLECTED_ELEM: u32 = 0x804;
pub const COLLECTED_ALIGN_H: u32 = 0x824;
pub const COLLECTED_ALIGN_V: u32 = 0x825;
pub const COLLECTED_LAYER: u32 = 0x826;
pub const MISSION_ELEM: u32 = 0x9b4;
pub const MISSION_ALIGN_H: u32 = 0x9d4;
pub const MISSION_ALIGN_V: u32 = 0x9d5;
pub const MISSION_LAYER: u32 = 0x9d6;
/// Race-time element indexes (plate and alternate plate).
pub const TIME_ELEM: u64 = 0x42;
pub const TIME_ELEM_ALT: u64 = 0x1b;

// Globals (gp-relative) and the render state.
pub const GP_APP: i32 = -0x848;
pub const GP_UI: i32 = -0x854;
pub const UI_RENDER_STATE: u32 = 0xe84;
pub const RENDER_LAYER_WORD: u32 = 0x8;
pub const APP_GAME: u32 = 0x84;
#[cfg(test)]
pub const GAME_PLAYERS: u32 = 0xc;
#[cfg(test)]
pub const GAME_SECTIONS: u32 = 0x78;
pub const SECTION_EVENT: u32 = 0x1bc;
#[cfg(test)]
pub const PLAYERS_SLOTS: u32 = 0x28;
/// The vtable pointer of a player's score object (`player + 0x6c0`), the slot at +0x38.
pub const PLAYER_SCORE: u32 = 0x6c0;
pub const SCORE_SLOT: u32 = 0x38;
/// The rider's base score (`rider[0x1f]`).
pub const RIDER_BASE_SCORE: u32 = 0x7c;
/// The game mode byte (`0x535c10`; 0 and 5 show the race clock) and the per-player time table.
pub const GAME_MODE: u32 = 0x0053_5c10;
pub const TIME_TABLE: u32 = 0x0053_6640;
/// Format strings and colour constants the old bodies point at (`.rodata` / `.data`).
pub const FMT_CLOCK: u32 = 0x0046_ed68;
pub const FMT_INT: u32 = 0x004a_2138;
pub const FMT_COUNT: u32 = 0x004a_2300;
pub const COLOR_TIME_TEXT: u32 = 0x004c_8808;
pub const COLOR_COLLECTED_DIM: u32 = 0x004c_8648;
pub const COLOR_MISSION_DONE: u32 = 0x004c_8828;
pub const COLOR_MISSION_OPEN: u32 = 0x004c_8848;
pub const COLOR_MISSION_TEXT: u32 = 0x004c_8868;
/// The 512-entry shake table the collected-count pop-up reads.
pub const POP_TABLE: u32 = 0x0050_4fb8;

/// `1.0f` and `0.5f`.
pub const ONE: FpuF32 = FpuF32(0x3f80_0000);
pub const HALF: FpuF32 = FpuF32(0x3f00_0000);

// ---------------------------------------------------------------------------------------------
// Constructors and destructor.

fn meter_object(this: u64, meter: u32) -> u64 {
    sub(
        this,
        hud::METERS + hud::METER_STRIDE * meter + hud::METER_OBJECT,
    )
}

/// Adopt the HUD at `this` once the base state and the two radars are built (they write their
/// bytes raw), and its embedded glow element as a fresh [`TextureElement`].
fn adopt_hud(c: &mut Cpu, this: u64) -> &mut Hud1P {
    let hud = this as u32;
    c.object::<TextureElement>(hud.wrapping_add(Hud1P::GLOW))
        .reset();
    c.object::<Hud1P>(hud)
}

/// `cOVStateHUD1P_ctor(this)` (0x1e9a30): the base `UIState` (the caller's `a1` is passed on
/// unchanged), the vtable and the two `HUDMeter`s, then adopts the HUD and its glow element and
/// clears the hide counters. Returns `this`.
pub fn hud1p_ctor(c: &mut Cpu, this: u64, arg1: u64) -> Res<u64> {
    call(c, UI_STATE_CTOR, &[this, arg1])?;
    wr(c, this, STATE_VTABLE, u64::from(HUD1P_VTABLE));
    for meter in 0..hud::METER_COUNT {
        call(c, HUD_METER_CTOR, &[meter_object(this, meter)])?;
    }
    let hud = adopt_hud(c, this);
    hud.hide_hud = 0;
    hud.hide_hud_ov = 0;
    Ok(this)
}

/// `cOVStateHUD1P_ctor_2(this)` (0x21cba0): as the first constructor with the base state's
/// `a1` cleared, and without clearing the hide counters. Returns `this`.
pub fn hud1p_ctor_2(c: &mut Cpu, this: u64) -> Res<u64> {
    call(c, UI_STATE_CTOR, &[this, 0])?;
    wr(c, this, STATE_VTABLE, u64::from(HUD1P_VTABLE));
    for meter in 0..hud::METER_COUNT {
        call(c, HUD_METER_CTOR, &[meter_object(this, meter)])?;
    }
    adopt_hud(c, this);
    Ok(this)
}

/// `cOVStateHUD1P_dtor(this, flags)` (0x21cc40): the vtable, the two meters' destructors (the
/// second meter first, with flags 2), then the base state's destructor with the caller's flags.
/// Returns what that destructor returns. (The old body skips the meters when `this + 0x48` is
/// null; that arm cannot run, the vtable store at `this + 8` faults first.)
pub fn hud1p_dtor(c: &mut Cpu, this: u64, flags: u64) -> Res<u64> {
    wr(c, this, STATE_VTABLE, u64::from(HUD1P_VTABLE));
    for meter in (0..hud::METER_COUNT).rev() {
        call(c, HUD_METER_DTOR, &[meter_object(this, meter), 2])?;
    }
    call(c, UI_STATE_DTOR, &[this, flags])
}

// ---------------------------------------------------------------------------------------------
// The event handler.

/// `cOVStateHUD1P_v24(this, message, param)` (0x1ec1f0, `handleEvent`): messages 0..15 set and
/// clear display flags, counters and the wide texts; 5 latches the current song title (a hash,
/// compared with the one already shown); others do nothing. Always returns 0.
pub fn hud1p_handle_event(c: &mut Cpu, this: u64, message: u64, param: u64) -> Res<u64> {
    if message >= 0x10 {
        return Ok(0);
    }
    let hud = this as u32;
    match message as u32 {
        0 => with_hud(c, hud, |h| h.hide_hud = 1),
        1 => with_hud(c, hud, |h| h.hide_hud = 0),
        2 => with_hud(c, hud, |h| h.hide_hud_ov = 0),
        3 => with_hud(c, hud, |h| h.hide_hud_ov = h.hide_hud_ov.wrapping_add(1)),
        4 => with_hud(c, hud, |h| {
            if h.hide_hud_ov > 0 {
                h.hide_hud_ov = h.hide_hud_ov.wrapping_sub(1);
            }
        }),
        5 => song_title(c, this)?,
        6 => with_hud(c, hud, |h| {
            h.event_state_data = 0;
            h.event_state_hfx = 8;
            h.event_state_frame = f32::from_bits(0);
        }),
        7 => {
            with_hud(c, hud, |h| {
                h.render_flags &= 0xffbd_c3ff;
                h.last_mission_id = 0xffff_ffff;
                h.event_state_hfx = 0x50;
                h.event_state_frame = f32::from_bits(0);
                h.message_frame = f32::from_bits(0);
            });
            c.sh(at(this, hud::TEXT_A), 0);
        }
        8 => with_hud(c, hud, |h| {
            h.flash_icon_time = f32::from_bits(0);
            h.flash_icon = 1;
        }),
        9 => with_hud(c, hud, |h| {
            h.flash_icon_phase = f32::from_bits(0);
            h.flash_icon = 0;
            h.flash_icon_time = f32::from_bits(0);
        }),
        12 => {
            with_hud(c, hud, |h| {
                h.message_frame = f32::from_bits(0);
                h.render_flags |= hud::FLAG_TEXT_A;
            });
            call(c, USTR_COPY, &[sub(this, hud::TEXT_A), param])?;
        }
        13 => {
            c.sh(at(this, hud::TEXT_A), 0);
            with_hud(c, hud, |h| {
                h.message_frame = f32::from_bits(0);
                h.render_flags &= !hud::FLAG_TEXT_A;
            });
        }
        14 => {
            with_hud(c, hud, |h| h.render_flags |= hud::FLAG_TEXT_B);
            call(c, USTR_COPY, &[sub(this, hud::TEXT_B), param])?;
        }
        15 => {
            c.sh(at(this, hud::TEXT_B), 0);
            with_hud(c, hud, |h| h.render_flags &= !hud::FLAG_TEXT_B);
        }
        // 10 and 11 have no handler.
        _ => {}
    }
    Ok(0)
}

/// Message 5: look up the current song title; when there is one, its hash is the key. The
/// slide (`+0x190..`) restarts unless the same title is already shown.
fn song_title(c: &mut Cpu, this: u64) -> Res<()> {
    let hud = this as u32;
    with_hud(c, hud, |h| h.render_flags &= !hud::FLAG_TITLE);
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let title = call(
        c,
        MUSIC_GET_SONG_TITLE,
        &[sub(audio, 0x118), 0xffff_ffff_ffff_ffff],
    )?;
    // The key: `0xf0000000` (sign-extended) when there is no title text.
    let mut hash: u64 = 0xffff_ffff_f000_0000;
    if title != 0 && c.lb(title as u32) != 0 {
        with_hud(c, hud, |h| h.render_flags |= hud::FLAG_TITLE);
        hash = call(c, STR_HASH, &[title])?;
    }
    let (flags, shown) = read_hud(c, hud, |h| (h.render_flags, h.last_song_name_hash_id));
    if flags & hud::FLAG_TITLE != 0 && hash == sx(shown) {
        return Ok(());
    }
    with_hud(c, hud, |h| {
        h.last_song_name_hash_id = hash as u32;
        h.big_radio_anim_frame = f32::from_bits(0xbf80_0000);
        h.big_radio_bkgd_anim_frame = f32::from_bits(0);
        h.big_radio_text_anim_frame = f32::from_bits(0);
        h.big_radio_text_lines_num = 0;
        h.big_radio_text_line_song_index_max = 0;
    });
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// HUD draw helpers.

/// `mpHUDFont`, sign-extended as `lw` reads it.
fn hud_font(c: &mut Cpu, this: u64) -> u64 {
    sx(read_hud(c, this as u32, |h| h.hud_font))
}

/// `mLastMissionID`, sign-extended as `lw` reads it.
fn hud_mission(c: &mut Cpu, this: u64) -> u64 {
    sx(read_hud(c, this as u32, |h| h.last_mission_id))
}

/// `mpGenTexElem[index]`, sign-extended as `lw` reads it.
fn hud_tex(c: &mut Cpu, this: u64, index: usize) -> u64 {
    sx(read_hud(c, this as u32, |h| h.gen_tex_elem[index]))
}

/// The font's effective scale (`+0x38`, `+0x3c`) from its base scale (`+0x30`, `+0x34`) times `x`, `y`.
fn draw_text_font_scale(c: &mut Cpu, font: u64, x: FpuF32, y: FpuF32) {
    with_font(c, font as u32, |f| {
        let width = FpuF32::from_f32(f.base_scale[0]) * x;
        let height = FpuF32::from_f32(f.base_scale[1]) * y;
        f.scale = [width.to_f32(), height.to_f32()];
    });
}

/// The font's line height (`MaxCharHeight`) as a float, and its base scale's y.
fn font_line_and_base_y(c: &mut Cpu, font: u64) -> (FpuF32, FpuF32) {
    read_font(c, font as u32, |f| {
        (
            FpuF32::from_i32(f.max_char_height),
            FpuF32::from_f32(f.base_scale[1]),
        )
    })
}

/// The font's colour (`a, r, g, b`) set from four words at `source` (a static colour).
fn copy_font_color(c: &mut Cpu, source: u32, font: u64) {
    let mut color = [0f32; 4];
    for (i, lane) in color.iter_mut().enumerate() {
        *lane = f32::from_bits(c.lwu(source.wrapping_add(4 * i as u32)) as u32);
    }
    with_font(c, font as u32, |f| f.color = color);
}

/// A pair of floats a draw call takes by pointer: a finished value the typed code lends for the
/// one call, or a pointer to guest memory that stays (a function-static pair).
enum Pair {
    Value([FpuF32; 2]),
    Guest(u64),
}

/// `HUD_DrawSprite(hud, texture, pos, size, scale, colour)`: the finished vectors are lent to
/// this one call (typed code fills them; the callee only reads).
fn draw_sprite(
    c: &mut Cpu,
    this: u64,
    texture: u64,
    pos: Pair,
    size: Pair,
    scale: Pair,
    colour: [FpuF32; 4],
) -> Res<u64> {
    fn place(c: &mut Cpu, base: u64, slot: u32, pair: Pair) -> u64 {
        match pair {
            Pair::Value(v) => {
                wrf(c, base, slot, v[0]);
                wrf(c, base, slot + 4, v[1]);
                sub(base, slot)
            }
            Pair::Guest(pointer) => pointer,
        }
    }
    lend(c, 0x40, |c, buffer| {
        let base = sx(buffer);
        let pos = place(c, base, 0, pos);
        let size = place(c, base, 8, size);
        let scale = place(c, base, 0x10, scale);
        for (i, v) in colour.into_iter().enumerate() {
            wrf(c, base, 0x20 + 4 * i as u32, v);
        }
        call(
            c,
            HUD_DRAW_SPRITE,
            &[this, texture, pos, size, scale, sub(base, 0x20)],
        )
    })
}

/// A text the typed code formatted, lent to one draw call as a NUL-terminated guest string.
fn lend_text<T>(c: &mut Cpu, text: &[u8], f: impl FnOnce(&mut Cpu, u64) -> Res<T>) -> Res<T> {
    lend(c, text.len() as u32 + 1, |c, buffer| {
        for (i, &byte) in text.iter().enumerate() {
            c.bus.write8(buffer + i as u32, byte);
        }
        c.bus.write8(buffer + text.len() as u32, 0);
        f(c, sx(buffer))
    })
}

/// `lw panel+offset` of one of the HUD's rider panels (`rider_info[slot]`, at
/// `this + 0x48 + 0x8c * slot`): the typed field when the live HUD owns the panel, else the guest
/// word (fixtures).
fn panel_word(
    c: &mut Cpu,
    this: u64,
    panel: u64,
    offset: u32,
    field: fn(&HudRiderInfo) -> i32,
) -> u64 {
    let rel = (panel as u32).wrapping_sub(this as u32).wrapping_sub(0x48);
    let slot = (rel / 0x8c) as usize;
    if rel % 0x8c == 0 && slot < 2 && c.live_object::<Hud1P>(this as u32).is_some() {
        return sx(read_hud(c, this as u32, |h| field(&h.rider_info[slot])) as u32);
    }
    rd(c, panel, offset)
}

/// Four colour floats at a guest constant.
fn colour_at(c: &mut Cpu, address: u32) -> [FpuF32; 4] {
    [0, 4, 8, 12].map(|i| FpuF32(c.lwu(address.wrapping_add(i)) as u32))
}

/// `cOVStateHUD1P_DrawRaceTime(this, elems, rider, x, flag)` (0x21f660): the plate sprite of the
/// race clock; without `flag` also the clock text (`h:mm:ss` from the player's time, or the
/// score plus the rider's base score in the other game modes), centred on the plate. Returns the
/// last `v0` (the sprite call's with `flag`, the font pointer without).
///
/// The element's position, size, scale and colour and the aligned place are owned values
/// (`hud_elements` cores); the text is formatted natively. Only the sprite vectors and the text
/// are lent to their one draw call each.
pub fn hud1p_draw_race_time(
    c: &mut Cpu,
    this: u64,
    elems: u64,
    rider: u64,
    x: u64,
    flag: u64,
) -> Res<u64> {
    let app = gp_word(c, GP_APP);
    let game = rd(c, app, APP_GAME);
    let slot = panel_word(c, this, rider, 0, |p| p.rider);
    let ai = c.read_object::<GameModule, _>(game as u32, |g| g.ai);
    let riders = c.read_object::<Ai, _>(ai, |a| a.riders);
    // A slot past the six-entry rider table is a state the game never reaches: halt.
    let Some(&player) = riders.get(slot as u32 as usize) else {
        c.fatal(0x0021_f660, "player slot past the AI rider table");
        return Ok(0);
    };
    let player = sx(player);
    let mut texture = hud_tex(c, this, 8);
    let mut element = TIME_ELEM;
    if flag != 0 {
        texture = hud_tex(c, this, 2);
        element = TIME_ELEM_ALT;
    }
    let elem = sx(((element as u32).wrapping_mul(hud_elem::STRIDE)).wrapping_add(elems as u32));
    let element = elem as u32;
    // The plate: the element's size times its scale, aligned from its position.
    let position = elem_position_value(c, element);
    let size = elem_size_value(c, element, texture as u32);
    let scale = elem_scale_value(c, element);
    let size = [size[0] * scale[0], size[1] * scale[1]];
    let align_h = c.lb(at(elem, hud_elem::ALIGN_H));
    let align_v = c.lb(at(elem, hud_elem::ALIGN_V));
    let place =
        align_elem_position_value(c, position, size, [ONE, ONE], this, x, align_h, align_v)?;
    let colour = elem_colour_value(c, element);
    let layer = c.lb(at(elem, hud_elem::LAYER));
    set_draw_layer(c, layer);
    let sprite = draw_sprite(
        c,
        this,
        texture,
        Pair::Value(place),
        Pair::Value(size),
        Pair::Value([ONE, ONE]),
        colour,
    )?;
    if flag != 0 {
        return Ok(sprite);
    }
    let instance = call(c, BE_GET, &[])?;
    call(c, BE_INTERFACE, &[instance, 0])?;
    let table = rd(c, player, PLAYER_SCORE);
    let mode = c.lb(GAME_MODE);
    let delta = c.lh(at(table, SCORE_SLOT));
    let method = c.lw(at(table, SCORE_SLOT + 4)) as u32;
    let receiver = sx(at(player, PLAYER_SCORE).wrapping_add(delta as u32));
    let index = call(c, method, &[receiver])?;
    let value_at = sx(((index as u32) << 2).wrapping_add(TIME_TABLE));
    let value = rd(c, value_at, 0);
    let text = if mode == 0 || mode == 5 {
        // The clock: the table's ticks times the tick length, as h:mm:ss.
        let ticks = FpuF32::from_i32(value as u32 as i32) * gp_float(c, -0x5344);
        let total = ticks.to_i32();
        let hours = total / 3600;
        let rest = total % 3600;
        sprintf_guest_format(
            c,
            FMT_CLOCK,
            &[
                Arg::Int(sx(hours as u32)),
                Arg::Int(sx((rest / 60) as u32)),
                Arg::Int(sx((rest % 60) as u32)),
            ],
        )
    } else {
        let base_score = panel_word(c, this, rider, RIDER_BASE_SCORE, |p| p.point_offset);
        let score = sx((value as u32).wrapping_add(base_score as u32));
        sprintf_guest_format(c, FMT_INT, &[Arg::Int(score)])
    };
    // The text sits at the plate's middle, one plate height down, in the clock colour.
    let middle = place[0] + size[0] * HALF;
    let below = place[1] + size[1];
    let text_scale = gp_float(c, -0x5340);
    let scale_y = scale[1] * text_scale;
    let scale_x = scale[0] * text_scale;
    let font = hud_font(c, this);
    draw_text_font_scale(c, font, scale_x, scale_y);
    let font = hud_font(c, this);
    copy_font_color(c, COLOR_TIME_TEXT, font);
    let font = hud_font(c, this);
    c.f[12] = middle.0;
    c.f[13] = below.0;
    lend_text(c, &text, |c, text| {
        call(c, FONT_DRAW_TEXT_CENTERED, &[font, text])
    })?;
    let font = hud_font(c, this);
    draw_text_font_scale(c, font, ONE, ONE);
    Ok(font)
}

/// `cOVStateHUD1P_DrawCollectedCount(anim, this, elems, rider, x)` (0x21f9b0): when the
/// section's event is ready, the collected-count plate (it pops in while `anim` is below the
/// `gp - 0x533c` threshold, scaled through the shake table, and takes its colour from the
/// element once `anim` is above it) and its `n/total` text. Returns the last `v0` (0 when the
/// event is not ready, else the font pointer).
///
/// Owned values as in [`hud1p_draw_race_time`]; the text is formatted natively.
pub fn hud1p_draw_collected_count(
    c: &mut Cpu,
    anim: FpuF32,
    this: u64,
    elems: u64,
    rider: u64,
    x: u64,
) -> Res<u64> {
    let app = gp_word(c, GP_APP);
    let game = rd(c, app, APP_GAME);
    let section = sx(c.read_object::<GameModule, _>(game as u32, |g| g.section_man));
    let event = rd(c, section, SECTION_EVENT);
    let ready = call(c, SECTION_IS_EVENT_READY, &[section, event])?;
    if ready == 0 {
        return Ok(ready);
    }
    let threshold = gp_float(c, -0x533c);
    let instance = call(c, BE_GET, &[])?;
    let iface = call(c, BE_INTERFACE, &[instance, 0xa])?;
    // The pop-in: a shaken scale while the animation runs, then 1.
    let mut pop = ONE;
    if anim.lt(threshold) {
        let t = anim * gp_float(c, -0x5338);
        let a = t * gp_float(c, -0x5334);
        let b = t * t;
        let a = a * gp_float(c, -0x5330);
        let falloff = ONE - b;
        let index = (a.to_i32() as u32) & 0x1ff;
        let shake = FpuF32(c.lwu(POP_TABLE.wrapping_add(index << 2)) as u32);
        pop = shake * gp_float(c, -0x532c) * falloff + ONE;
    }
    let elem = sub(elems, COLLECTED_ELEM);
    let element = elem as u32;
    let position = elem_position_value(c, element);
    let texture = hud_tex(c, this, 5);
    let size = elem_size_value(c, element, texture as u32);
    let scale = elem_scale_value(c, element);
    let size = [size[0] * pop, size[1] * pop];
    let scale = [scale[0] * pop, scale[1] * pop];
    let align_h = c.lb(at(elems, COLLECTED_ALIGN_H));
    let align_v = c.lb(at(elems, COLLECTED_ALIGN_V));
    let place =
        align_elem_position_value(c, position, size, [ONE, ONE], this, x, align_h, align_v)?;
    let layer = c.lb(at(elems, COLLECTED_LAYER));
    set_draw_layer(c, layer);
    let texture = hud_tex(c, this, 5);
    draw_sprite(
        c,
        this,
        texture,
        Pair::Value(place),
        Pair::Value(size),
        Pair::Value([ONE, ONE]),
        [ONE; 4],
    )?;
    // The text: right of the plate, vertically centred on it.
    let next_x = place[0] + size[0];
    let font = hud_font(c, this);
    let (line_height, base_y) = font_line_and_base_y(c, font);
    let text_height = line_height * base_y * scale[1];
    let centred = place[1] + (size[1] - text_height) * HALF;
    let colour = if threshold.lt(anim) {
        elem_colour_value(c, element)
    } else {
        colour_at(c, COLOR_COLLECTED_DIM)
    };
    let font = hud_font(c, this);
    draw_text_font_scale(c, font, scale[0], scale[1]);
    let font = hud_font(c, this);
    with_font(c, font as u32, |f| f.color = colour.map(FpuF32::to_f32));
    let index = virtual_call(c, sub(rider, PLAYER_SCORE), 0, SCORE_SLOT)?;
    let collected = call(c, BE_TRACK_COLLECTED_COUNT, &[iface, index, event])?;
    let total = call(c, BE_TOTAL_COLLECTIBLES, &[iface, event])?;
    let text = sprintf_guest_format(c, FMT_COUNT, &[Arg::Int(collected), Arg::Int(total)]);
    let font = hud_font(c, this);
    c.f[12] = next_x.0;
    c.f[13] = centred.0;
    lend_text(c, &text, |c, text| call(c, FONT_DRAW_TEXT, &[font, text]))?;
    let font = hud_font(c, this);
    draw_text_font_scale(c, font, ONE, ONE);
    Ok(font)
}

/// `cOVStateHUD1P_DrawMissionStatus(this, hud)` (0x21fd38): the mission plate and its icon
/// (green when the mission is complete) and the mission number text on it. The function's three
/// static float pairs (offset 6, 6; scale 1, 1; size 34, 34 at `gp + 0x2a40..`) are set on the
/// first call. Returns the font pointer.
///
/// Owned values as in [`hud1p_draw_race_time`]; the static pairs stay in guest memory (their
/// initialisation is observable) and the two sprite calls get pointers to them.
pub fn hud1p_draw_mission_status(c: &mut Cpu, this: u64, hud_data: u64) -> Res<u64> {
    // The function-local statics and their "initialised" words.
    if gp_word(c, GP_STATIC_SCALE_INIT) == 0 {
        let address = gp_addr(c, GP_STATIC_SCALE_INIT);
        c.sw(address, 1);
        for lane in [0x2a4c, 0x2a48] {
            let address = gp_addr(c, lane);
            c.sw(address, u64::from(ONE.0));
        }
    }
    if gp_word(c, GP_STATIC_OFFSET_INIT) == 0 {
        let address = gp_addr(c, GP_STATIC_OFFSET_INIT);
        c.sw(address, 1);
        for lane in [0x2a44, 0x2a40] {
            let address = gp_addr(c, lane);
            c.sw(address, u64::from(OFFSET_DEFAULT.0));
        }
    }
    if gp_word(c, GP_STATIC_SIZE_INIT) == 0 {
        let address = gp_addr(c, GP_STATIC_SIZE_INIT);
        c.sw(address, 1);
        for lane in [0x2a54, 0x2a50] {
            let address = gp_addr(c, lane);
            c.sw(address, u64::from(SIZE_DEFAULT.0));
        }
    }
    let size_x = gp_float(c, GP_STATIC_SIZE) * HALF;
    let elem = sub(hud_data, MISSION_ELEM);
    let size_y = gp_float(c, GP_STATIC_SIZE + 4) * HALF;
    let offset_x = gp_float(c, GP_STATIC_OFFSET);
    let offset_y = gp_float(c, GP_STATIC_OFFSET + 4);
    let layer = c.lb(at(hud_data, MISSION_LAYER));
    let text_x = offset_x + size_x;
    let text_y = offset_y + size_y;
    let unit = sx(gp_addr(c, GP_STATIC_SCALE));
    let element = elem as u32;
    let position = elem_position_value(c, element);
    let texture = hud_tex(c, this, 14);
    let size = elem_size_value(c, element, texture as u32);
    let align_h = c.lb(at(hud_data, MISSION_ALIGN_H));
    let align_v = c.lb(at(hud_data, MISSION_ALIGN_V));
    let scale = [
        gp_float(c, GP_STATIC_SCALE),
        gp_float(c, GP_STATIC_SCALE + 4),
    ];
    let place = align_elem_position_value(c, position, size, scale, this, 0, align_h, align_v)?;
    let colour = elem_colour_value(c, element);
    set_draw_layer(c, layer);
    let texture = hud_tex(c, this, 14);
    draw_sprite(
        c,
        this,
        texture,
        Pair::Value(place),
        Pair::Value(size),
        Pair::Guest(unit),
        colour,
    )?;
    let instance = call(c, BE_GET, &[])?;
    let iface = call(c, BE_INTERFACE, &[instance, 0xa])?;
    let mission = hud_mission(c, this);
    let complete = call(c, BE_IS_MISSION_COMPLETE, &[iface, mission])?;
    let colour = colour_at(
        c,
        if complete != 0 {
            COLOR_MISSION_DONE
        } else {
            COLOR_MISSION_OPEN
        },
    );
    // The check-mark icon: just above and left of the plate by the offset pair.
    let left = place[0];
    let icon_x = left + gp_float(c, GP_STATIC_OFFSET);
    let icon_y = left + gp_float(c, GP_STATIC_OFFSET + 4);
    let layer = sx((layer as u32).wrapping_add(1));
    set_draw_layer(c, layer);
    let icon = hud_tex(c, this, 15);
    draw_sprite(
        c,
        this,
        icon,
        Pair::Value([icon_x, icon_y]),
        Pair::Guest(sx(gp_addr(c, GP_STATIC_SIZE))),
        Pair::Guest(unit),
        colour,
    )?;
    // The mission number, centred on the plate in the mission text colour.
    let font = hud_font(c, this);
    let (line_height, base_y) = font_line_and_base_y(c, font);
    let text_height = line_height * base_y * gp_float(c, -0x5328);
    let mission = hud_mission(c, this);
    let number = call(c, BE_FIND_MISSION, &[iface, mission])?;
    let font = hud_font(c, this);
    copy_font_color(c, COLOR_MISSION_TEXT, font);
    let layer = sx((layer as u32).wrapping_add(2));
    let label = sx((number as u32).wrapping_add(1));
    let font = hud_font(c, this);
    let label_scale = gp_float(c, -0x5324);
    draw_text_font_scale(c, font, label_scale, label_scale);
    set_draw_layer(c, layer);
    let centre_x = place[0] + text_x;
    let centre_y = place[1] + text_y;
    let font = hud_font(c, this);
    c.f[12] = centre_x.0;
    c.f[13] = (centre_y - text_height).0;
    call(
        c,
        FONT_DRAW_TEXT_CENTERED_VARARGS,
        &[font, sx(FMT_INT), label],
    )?;
    let font = hud_font(c, this);
    with_font(c, font as u32, |f| f.scale = f.base_scale);
    Ok(font)
}

/// The function-static words of `DrawMissionStatus` and the pairs they guard (gp-relative).
pub const GP_STATIC_SCALE_INIT: i32 = 0x1dac;
pub const GP_STATIC_OFFSET_INIT: i32 = 0x1db0;
pub const GP_STATIC_SIZE_INIT: i32 = 0x1db4;
pub const GP_STATIC_OFFSET: i32 = 0x2a40;
pub const GP_STATIC_SCALE: i32 = 0x2a48;
pub const GP_STATIC_SIZE: i32 = 0x2a50;
/// `6.0f` and `34.0f`.
pub const OFFSET_DEFAULT: FpuF32 = FpuF32(0x40c0_0000);
pub const SIZE_DEFAULT: FpuF32 = FpuF32(0x4208_0000);

// ---------------------------------------------------------------------------------------------
// Adapters: read the registers, run the typed function, write `v0` and return.

pub fn hud1p_ctor_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, arg1) = (abi::arg64(c, 0), abi::arg64(c, 1));
    if let Ok(value) = hud1p_ctor(c, this, arg1) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn hud1p_ctor_2_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    if let Ok(value) = hud1p_ctor_2(c, this) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn hud1p_dtor_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, flags) = (abi::arg64(c, 0), abi::arg64(c, 1));
    if let Ok(value) = hud1p_dtor(c, this, flags) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn hud1p_handle_event_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, message, param) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    if let Ok(value) = hud1p_handle_event(c, this, message, param) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn hud1p_draw_race_time_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, elems, rider, x, flag) = (
        abi::arg64(c, 0),
        abi::arg64(c, 1),
        abi::arg64(c, 2),
        abi::arg64(c, 3),
        abi::arg64(c, 4),
    );
    if let Ok(value) = hud1p_draw_race_time(c, this, elems, rider, x, flag) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn hud1p_draw_collected_count_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let anim = abi::farg(c, 0);
    let (this, elems, rider, x) = (
        abi::arg64(c, 0),
        abi::arg64(c, 1),
        abi::arg64(c, 2),
        abi::arg64(c, 3),
    );
    if let Ok(value) = hud1p_draw_collected_count(c, anim, this, elems, rider, x) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn hud1p_draw_mission_status_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, hud_data) = (abi::arg64(c, 0), abi::arg64(c, 1));
    if let Ok(value) = hud1p_draw_mission_status(c, this, hud_data) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// This unit's replacements.
/// cOVStateHUD1P_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_hud1p_ctor_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001e9a30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(hud1p_ctor_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (this, arg1) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        if let Ok(value) = hud1p_ctor(c, this, arg1) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001e_9a30, hud1p_ctor_a, "cOVStateHUD1P_ctor"),
    (0x001e_c1f0, hud1p_handle_event_a, "cOVStateHUD1P_v24"),
    (0x0021_cba0, hud1p_ctor_2_a, "cOVStateHUD1P_ctor_2"),
    (0x0021_cc40, hud1p_dtor_a, "cOVStateHUD1P_dtor"),
    (
        0x0021_f660,
        hud1p_draw_race_time_a,
        "cOVStateHUD1P_DrawRaceTime",
    ),
    (
        0x0021_f9b0,
        hud1p_draw_collected_count_a,
        "cOVStateHUD1P_DrawCollectedCount",
    ),
    (
        0x0021_fd38,
        hud1p_draw_mission_status_a,
        "cOVStateHUD1P_DrawMissionStatus",
    ),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin (the old body), with the callees
// faked at their override slots (a gated fake per callee) and the score object's virtual
// method answered by the `miss` hook. Fixture ranges: 0x01440000..0x0144f000 (control words, the
// HUD state object, two fonts, the HUD data table, the rider, the application/game/players/
// section chain, the interfaces, the score object's vtable, song titles, the render state, the
// player objects and the journal of what the fakes saw); gate word 0x0144f000, magic 0x4e313702.
// The fakes journal what the alignment helpers, `HUD_DrawSprite` and the font
// draws read through their pointer arguments (vectors, scales, colours, the formatted text, the
// font's scale and colour, the render state's layer word) at call time, so the scratch the
// typed side lends is compared with the old frame's contents, not just the pointer values.
// A fake sometimes changes the state behind the caller's back (the font pointer, a texture, the
// mission id, the layer word), so only reads at the old body's own points pass.
#[cfg(test)]
mod tests {
    use super::*;

    /// Font fields: the glyph height word and the base scale (fixtures write them raw).
    mod font_at {
        pub const HEIGHT: u32 = 0x14;
        pub const BASE_SCALE: u32 = 0x30;
    }
    use crate::difftest::{self, GAME_GP, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    const GATE: u32 = 0x0144_f000;
    const MAGIC: u32 = 0x4e31_3702;
    const AREA: u32 = 0x0144_0000;
    const SEED: u32 = AREA + 0x10;
    const CALL_COUNT: u32 = AREA + 0x14;
    const UNWIND_AT: u32 = AREA + 0x18;
    const RESULT: u32 = AREA + 0x20;
    /// What `MusicPlayer_GetSongTitle` returns (a whole register) and the hash `StrHash` answers.
    const TITLE_RET: u32 = AREA + 0x28;
    const HASH_RET: u32 = AREA + 0x30;
    const THIS: u32 = AREA + 0x1000; // the HUD state object (0x1000 bytes)
    const FONT: u32 = AREA + 0x2000; // two fonts of 0x100 bytes
    const FONT_2: u32 = AREA + 0x2100;
    const ELEMS: u32 = AREA + 0x2400; // the HUD data table (0x1000 bytes)
    const RIDER: u32 = AREA + 0x3800; // the rider / score entry (0x800 bytes)
    const APP: u32 = AREA + 0x4000;
    const GAME: u32 = AREA + 0x4100;
    const PLAYERS: u32 = AREA + 0x4200;
    const SECTION: u32 = AREA + 0x4300;
    const BE_INSTANCE: u32 = AREA + 0x4400;
    const IFACES: u32 = AREA + 0x4500;
    const VTABLE: u32 = AREA + 0x4600; // the score object's vtable (slot at +0x38)
    const TITLES: u32 = AREA + 0x4700; // three song titles of 0x10 bytes
    const AUDIO: u32 = AREA + 0x4800;
    const PARAM: u32 = AREA + 0x4900;
    const UI: u32 = AREA + 0x5000; // the UI object (render state pointer at +0xe84)
    const RSTATE: u32 = AREA + 0x6000;
    const PLAYER_OBJ: u32 = AREA + 0x6400; // four players of 0x800 bytes
    const JOURNAL: u32 = AREA + 0xa000; // 0x100 bytes per fake call
    const MAX_CALLS: u32 = 40;
    /// The alignment helpers `HUD_AlignElemPos` calls (faked on both sides; the typed side calls
    /// them from `align_elem_position_value`).
    const ALIGN_X: u32 = 0x0021_e750;
    const ALIGN_Y: u32 = 0x0021_e7a8;
    /// The score object's virtual method (a fake target, answered by the `miss` hook).
    const VIRTUAL_SCORE: u32 = fakes::FAKE + 0x10;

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

    /// An independent pseudo-random digit `< n` for choice `k` of fixture `seed`.
    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    fn sel<T: Copy>(seed: u32, k: u32, list: &[T]) -> T {
        list[digit(seed, k, list.len())]
    }

    /// A pointer register: mostly canonical, sometimes with noncanonical upper words.
    fn wide(address: u32, seed: u32, k: u32) -> u64 {
        match digit(seed, k, 4) {
            0 | 1 => sx(address),
            2 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn pick(h: u64, pool: &[u64]) -> u64 {
        pool[(h >> 20) as usize % pool.len()]
    }

    fn nice(h: u64, k: u32) -> u32 {
        FLOATS[((h >> (4 * k)) as usize) % FLOATS.len()]
    }

    fn jw(c: &mut Cpu, n: u32, i: u32, value: u32) {
        c.bus.write32(JOURNAL + 0x100 * n + 4 * i, value);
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

    /// The fake string hash (of the address of a constant string).
    fn hash_of(address: u32) -> u64 {
        sx((fakes::mix(address as u64 ^ 0x5bd1_e995) as u32) | 0x100)
    }

    /// The NUL-terminated text at `pointer`, packed into up to eight words (at most 31 bytes).
    fn text_words(c: &mut Cpu, pointer: u64) -> [u32; 8] {
        let mut words = [0u32; 8];
        for i in 0..31u32 {
            let byte = c.bus.read8((pointer as u32).wrapping_add(i)) as u32;
            if byte == 0 {
                break;
            }
            words[(i / 4) as usize] |= byte << (8 * (i % 4));
        }
        words
    }

    fn put_text(c: &mut Cpu, destination: u32, text: &str) {
        for (i, byte) in text.bytes().enumerate() {
            c.bus.write8(destination + i as u32, byte);
        }
        c.bus.write8(destination + text.len() as u32, 0);
    }

    /// What the fake of `target` writes through its pointers and journals of what it read.
    fn record(c: &mut Cpu, target: u32, n: u32, _h: u64, regs: [u64; 8]) {
        let [_a0, a1, a2, a3, t0, t1, _t2, _t3] = regs;
        match target {
            HUD_DRAW_SPRITE => {
                for k in 0..2u32 {
                    let pos = c.bus.read32((a2 as u32) + 4 * k);
                    let size = c.bus.read32((a3 as u32) + 4 * k);
                    let scale = c.bus.read32((t0 as u32) + 4 * k);
                    jw(c, n, k, pos);
                    jw(c, n, 2 + k, size);
                    jw(c, n, 4 + k, scale);
                }
                for k in 0..4u32 {
                    let colour = c.bus.read32((t1 as u32) + 4 * k);
                    jw(c, n, 7 + k, colour);
                }
                let layer = c.bus.read32(RSTATE + RENDER_LAYER_WORD);
                jw(c, n, 6, marker(t0));
                jw(c, n, 11, layer);
                jw(c, n, 12, marker(t1));
            }
            // The place numbers the owned alignment hands to the helper (`f12..f14`).
            ALIGN_X | ALIGN_Y => {
                for k in 0..3u32 {
                    jw(c, n, k, c.f[12 + k as usize]);
                }
            }
            FONT_DRAW_TEXT | FONT_DRAW_TEXT_CENTERED | FONT_DRAW_TEXT_CENTERED_VARARGS => {
                let font = regs[0] as u32;
                for k in 0..6u32 {
                    let word = c.bus.read32(font + 0x38 + 4 * k);
                    jw(c, n, k, word);
                }
                let layer = c.bus.read32(RSTATE + RENDER_LAYER_WORD);
                jw(c, n, 6, layer);
                if target == FONT_DRAW_TEXT_CENTERED_VARARGS {
                    // The format string is a constant; its one argument is `a2` (the plain text
                    // draws take no a2: the old body leaves a stale register there, not journalled).
                    jw(c, n, 7, a2 as u32);
                    jw(c, n, 8, (a2 >> 32) as u32);
                    jw(c, n, 9, a1 as u32);
                } else {
                    let words = text_words(c, a1);
                    for (i, word) in words.into_iter().enumerate() {
                        jw(c, n, 9 + i as u32, word);
                    }
                }
            }
            _ => {}
        }
    }

    fn answer(c: &mut Cpu, target: u32, h: u64, regs: [u64; 8]) -> u64 {
        match target {
            BE_GET => sx(BE_INSTANCE),
            BE_INTERFACE => sx(IFACES + 0x10 * (regs[1] as u32 & 0xf)),
            SECTION_IS_EVENT_READY => pick(h, &[0, 1, 1, 1, 0x1_0000_0000, 5]),
            BE_TRACK_COLLECTED_COUNT => pick(h, &[0, 1, 7, 12, 99, 0x1_0000_0005, u64::MAX]),
            BE_TOTAL_COLLECTIBLES => pick(h, &[0, 5, 10, 25, 99, 0xffff_ffff]),
            BE_IS_MISSION_COMPLETE => pick(h, &[0, 0, 1, 0x1_0000_0000, 5]),
            BE_FIND_MISSION => pick(h, &[0, 1, 2, 7, u64::MAX, 0x1_0000_0003]),
            VIRTUAL_SCORE => (h >> 20) % 8,
            AUDIO_GET_INSTANCE => sx(AUDIO),
            MUSIC_GET_SONG_TITLE => {
                let title = c.bus.read64(TITLE_RET);
                // The old body passes `a0 = audio + 0x118` and `a1 = -1`.
                debug_assert!(regs[0] as u32 == AUDIO + 0x118 && regs[1] == u64::MAX);
                title
            }
            STR_HASH => c.bus.read64(HASH_RET),
            UI_STATE_DTOR => sx(0x0070_0000 + (h as u32 & 0xff0)),
            _ => sx(0x0080_0000 + (h as u32 & 0x3fff0)),
        }
    }

    /// What a callee may change behind the caller's back (live reloads must see it).
    fn mutate(c: &mut Cpu, h: u64) {
        match (h >> 56) % 7 {
            0 => c
                .bus
                .write32(THIS + hud::FONT, [FONT, FONT_2][(h >> 8) as usize & 1]),
            1 => c.bus.write32(THIS + hud::TEX_COLLECTED, (h >> 16) as u32),
            2 => c.bus.write32(THIS + hud::MISSION, (h >> 12) as u32),
            3 => c.bus.write32(THIS + hud::TEX_MISSION, (h >> 20) as u32),
            4 => c.bus.write32(RSTATE + RENDER_LAYER_WORD, (h >> 4) as u32),
            5 => c
                .bus
                .write32(THIS + hud::TEX_MISSION_ICON, (h >> 24) as u32),
            _ => {}
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let regs = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0],
            c.g[T3][0],
        ];
        fakes::fake_call(c, target);
        let seed = c.bus.read32(SEED) as u64;
        let h = fakes::mix(seed << 40 ^ (n as u64) << 20 ^ target as u64);
        record(c, target, n, h, regs);
        let value = answer(c, target, h, regs);
        if n % 3 == 1 {
            mutate(c, h);
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        // The alignment helpers answer a coordinate in `f0`.
        if target == ALIGN_X || target == ALIGN_Y {
            c.f[0] = nice(h, 5);
        }
        c.g[V0][0] = value;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr $(,)?)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake));
                    }
                    // The typed side calls the cores of the getters, `HUD_AlignElemPos` and the
                    // owned `sprintf`: the old side folds the getters and `sprintf` and runs
                    // `HUD_AlignElemPos` for real (its own entry is dropped by `map`; the two
                    // helpers it calls are faked and compared).
                    match $address {
                        0x001e_91a8 | 0x001e_91f8 | 0x001e_9220 | 0x001e_9290 | SPRINTF => {
                            return fakes::fold(c, $old);
                        }
                        0x001f_10f8 => return $old(c),
                        _ => {}
                    }
                    fake(c, $address);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $fake, fakes::prev_cell($fake));)*
            }
        };
    }

    gated_fakes!(
        (
            fake_0014dc80,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dc80,
        ),
        (
            fake_0014dd58,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dd58,
        ),
        (
            fake_00153350,
            ssx3_ee::s01::OVERRIDE_00153350,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_3350,
        ),
        (
            fake_00153520,
            ssx3_ee::s01::OVERRIDE_00153520,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_3520,
        ),
        (
            fake_00153d78,
            ssx3_ee::s01::OVERRIDE_00153D78,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_3d78,
        ),
        (
            fake_00154240,
            ssx3_ee::s01::OVERRIDE_00154240,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_4240,
        ),
        (
            fake_001dca40,
            ssx3_ee::s04::OVERRIDE_001DCA40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_ca40,
        ),
        (
            fake_001e91a8,
            ssx3_ee::s04::OVERRIDE_001E91A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_91a8,
        ),
        (
            fake_001e91f8,
            ssx3_ee::s04::OVERRIDE_001E91F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_91f8,
        ),
        (
            fake_001e9220,
            ssx3_ee::s04::OVERRIDE_001E9220,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_9220,
        ),
        (
            fake_001e9290,
            ssx3_ee::s04::OVERRIDE_001E9290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_9290,
        ),
        (
            fake_001f10f8,
            ssx3_ee::s04::OVERRIDE_001F10F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_10f8,
        ),
        (
            fake_001f1190,
            ssx3_ee::s04::OVERRIDE_001F1190,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_1190,
        ),
        (
            fake_0020eaa0,
            ssx3_ee::s05::OVERRIDE_0020EAA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_eaa0,
        ),
        (
            fake_0020eb08,
            ssx3_ee::s05::OVERRIDE_0020EB08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_eb08,
        ),
        (
            fake_0022d390,
            ssx3_ee::s05::OVERRIDE_0022D390,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0022_d390,
        ),
        (
            fake_0028b180,
            ssx3_ee::s07::OVERRIDE_0028B180,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_b180,
        ),
        (
            fake_002b40f0,
            ssx3_ee::s08::OVERRIDE_002B40F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002b_40f0,
        ),
        (
            fake_002c2508,
            ssx3_ee::s08::OVERRIDE_002C2508,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_2508,
        ),
        (
            fake_00317670,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7670,
        ),
        (
            fake_00391cb0,
            ssx3_ee::s12::OVERRIDE_00391CB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_1cb0,
        ),
        (
            fake_00392908,
            ssx3_ee::s12::OVERRIDE_00392908,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_2908,
        ),
        (
            fake_0039e2a0,
            ssx3_ee::s13::OVERRIDE_0039E2A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e2a0,
        ),
        (
            fake_0039e390,
            ssx3_ee::s13::OVERRIDE_0039E390,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e390,
        ),
        (
            fake_00417828,
            ssx3_ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_7828,
        ),
        (
            fake_0021e750,
            ssx3_ee::s05::OVERRIDE_0021E750,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0021_e750,
        ),
        (
            fake_0021e7a8,
            ssx3_ee::s05::OVERRIDE_0021E7A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0021_e7a8,
        ),
    );

    /// The event handler's messages (and some that do nothing): `v24` is a 16-entry jump table.
    const MESSAGES: [u64; 28] = [
        0,
        1,
        2,
        3,
        4,
        4,
        5,
        5,
        5,
        5,
        5,
        6,
        7,
        8,
        9,
        10,
        11,
        12,
        12,
        13,
        14,
        14,
        15,
        16,
        17,
        0x1_0000_0003,
        u64::MAX,
        0x8000_0000,
    ];

    fn world(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        // The HUD state object, the HUD data table and the rider are random words.
        for off in (0..0x1000).step_by(4) {
            c.bus.write32(THIS + off, rng.next_u32());
            c.bus.write32(ELEMS + off, rng.next_u32());
        }
        for off in (0..0x800).step_by(4) {
            c.bus.write32(RIDER + off, rng.next_u32());
        }
        for font in [FONT, FONT_2] {
            for off in (0..0x100).step_by(4) {
                c.bus.write32(font + off, rng.next_u32());
            }
            c.bus
                .write32(font + font_at::HEIGHT, 1 + rng.next_u32() % 40);
            c.bus.write32(
                font + font_at::BASE_SCALE,
                FLOATS[rng.next_u32() as usize % FLOATS.len()],
            );
            c.bus.write32(
                font + font_at::BASE_SCALE + 4,
                FLOATS[rng.next_u32() as usize % FLOATS.len()],
            );
        }
        c.bus
            .write32(THIS + hud::FONT, if seed & 1 == 0 { FONT } else { FONT_2 });
        // The application / game / players / section chain and the render state.
        c.bus.write32(GAME_GP.wrapping_sub(0x848), APP);
        c.bus.write32(GAME_GP.wrapping_sub(0x854), UI);
        c.bus.write32(APP + APP_GAME, GAME);
        c.bus.write32(GAME + GAME_PLAYERS, PLAYERS);
        c.bus.write32(GAME + GAME_SECTIONS, SECTION);
        c.bus.write32(
            SECTION + SECTION_EVENT,
            sel(seed, 20, &[0, 1, 5, 0x7fff_ffff, 0xffff_ffff]),
        );
        for i in 0..4u32 {
            c.bus
                .write32(PLAYERS + PLAYERS_SLOTS + 4 * i, PLAYER_OBJ + 0x800 * i);
            c.bus.write32(PLAYER_OBJ + 0x800 * i + PLAYER_SCORE, VTABLE);
        }
        c.bus.write32(RIDER, digit(seed, 21, 4) as u32);
        c.bus.write32(
            RIDER + RIDER_BASE_SCORE,
            sel(seed, 22, &[0, 5, 100, 0x7fff_ffff, 0xffff_fff0]),
        );
        c.bus.write32(RIDER + PLAYER_SCORE, VTABLE);
        c.bus.write16(
            VTABLE + SCORE_SLOT,
            sel(seed, 23, &[0u16, 4, 0x40, 0xfff0, 0x7ffc, 0x8000]),
        );
        c.bus.write16(VTABLE + SCORE_SLOT + 2, 0);
        c.bus.write32(VTABLE + SCORE_SLOT + 4, VIRTUAL_SCORE);
        c.bus.write32(UI + UI_RENDER_STATE, RSTATE);
        c.bus.write32(RSTATE + RENDER_LAYER_WORD, rng.next_u32());
        // The race clock: the game mode and the per-player time table.
        c.bus
            .write8(GAME_MODE, sel(seed, 25, &[0u8, 5, 0, 5, 1, 2, 3, 7, 0xff]));
        for i in 0..8u32 {
            c.bus.write32(
                TIME_TABLE + 4 * i,
                sel(
                    seed,
                    30 + i,
                    &[
                        0u32,
                        59,
                        60,
                        3599,
                        3600,
                        7261,
                        123_456,
                        0x7fff_ffff,
                        0x8000_0000,
                    ],
                ),
            );
        }
        // The pop-in shake table and the colour constants (zero in the image: set at run time).
        for i in 0..512u32 {
            c.bus.write32(
                POP_TABLE + 4 * i,
                FLOATS[rng.next_u32() as usize % FLOATS.len()],
            );
        }
        for colour in [
            COLOR_TIME_TEXT,
            COLOR_COLLECTED_DIM,
            COLOR_MISSION_DONE,
            COLOR_MISSION_OPEN,
            COLOR_MISSION_TEXT,
        ] {
            for k in 0..4u32 {
                c.bus.write32(
                    colour + 4 * k,
                    FLOATS[rng.next_u32() as usize % FLOATS.len()],
                );
            }
        }
        // The function statics of `DrawMissionStatus`: initialised or not, with their values.
        for (guard, pair) in [
            (0x1dacu32, [0x2a4cu32, 0x2a48]),
            (0x1db0, [0x2a44, 0x2a40]),
            (0x1db4, [0x2a54, 0x2a50]),
        ] {
            c.bus.write32(GAME_GP + guard, rng.next_u32() & 1);
            for lane in pair {
                c.bus.write32(
                    GAME_GP + lane,
                    FLOATS[rng.next_u32() as usize % FLOATS.len()],
                );
            }
        }
        // The song title of the event handler: none, empty, a text (also with a noncanonical
        // pointer); its hash (sometimes noncanonical) and the hash already shown.
        put_text(c, TITLES, "");
        put_text(c, TITLES + 0x10, "Song");
        put_text(c, TITLES + 0x20, "Another One");
        let title = match digit(seed, 40, 6) {
            0 => 0u64,
            1 => sx(TITLES),
            2 => sx(TITLES + 0x10),
            3 => sx(TITLES + 0x20),
            4 => 0x1234_5678_0000_0000 | (TITLES + 0x10) as u64,
            _ => sx(TITLES + 0x20),
        };
        c.bus.write64(TITLE_RET, title);
        let hash = match digit(seed, 41, 4) {
            1 => 0x1_0000_0000 | hash_of(title as u32) as u32 as u64,
            _ => hash_of(title as u32),
        };
        c.bus.write64(HASH_RET, hash);
        let shown = match digit(seed, 42, 3) {
            0 => hash as u32,
            1 => 0xf000_0000,
            _ => rng.next_u32(),
        };
        c.bus.write32(THIS + hud::SONG_TITLE_HASH, shown);
    }

    fn set_arg(c: &mut Cpu, index: usize, value: u64) {
        c.g[[A0, A1, A2, A3, T0, T1, T2, T3][index]][0] = value;
    }

    fn args(c: &mut Cpu, seed: u32, entry: u32) {
        set_arg(c, 0, wide(THIS, seed, 1));
        match entry {
            0x001e_9a30 => set_arg(
                c,
                1,
                sel(
                    seed,
                    2,
                    &[
                        0,
                        1,
                        0x1_0000_0003,
                        u64::MAX,
                        0x7fff_ffff,
                        0xffff_ffff_8000_0000,
                        0x1234,
                    ],
                ),
            ),
            0x0021_cc40 => set_arg(c, 1, sel(seed, 2, &[0, 1, 2, 3, 0x1_0000_0001, u64::MAX])),
            0x001e_c1f0 => {
                set_arg(c, 1, sel(seed, 2, &MESSAGES));
                set_arg(
                    c,
                    2,
                    sel(seed, 3, &[0, 1, sx(PARAM), 0x1_0000_0010, u64::MAX]),
                );
            }
            0x0021_f660 => {
                set_arg(c, 1, wide(ELEMS, seed, 2));
                set_arg(c, 2, wide(RIDER, seed, 3));
                set_arg(
                    c,
                    3,
                    sel(
                        seed,
                        4,
                        &[0, 1, 0x1_0000_0001, 0x4420_0000, u64::MAX, 0x8000_0000],
                    ),
                );
                set_arg(c, 4, sel(seed, 5, &[0, 0, 1, 0x1_0000_0000, 5]));
            }
            0x0021_f9b0 => {
                // The pop-in runs while `anim` is below the threshold (`gp - 0x533c`); the colour
                // changes once it is above; at the threshold neither happens.
                let threshold = c.bus.read32(GAME_GP.wrapping_sub(0x533c));
                let anim = match digit(seed, 6, 10) {
                    0 => 0,
                    1 => threshold.wrapping_sub(1),
                    2 => threshold,
                    3 => threshold.wrapping_add(1),
                    4 => 0x3e80_0000,
                    5 => 0x3f80_0000,
                    6 => 0xbf80_0000,
                    _ => FLOATS[digit(seed, 7, FLOATS.len())],
                };
                c.f[12] = anim;
                set_arg(c, 1, wide(ELEMS, seed, 2));
                set_arg(c, 2, wide(RIDER, seed, 3));
                set_arg(
                    c,
                    3,
                    sel(
                        seed,
                        4,
                        &[0, 1, 0x1_0000_0001, 0x4420_0000, u64::MAX, 0x8000_0000],
                    ),
                );
            }
            0x0021_fd38 => set_arg(c, 1, wide(ELEMS, seed, 2)),
            // The second constructor takes only `this`.
            _ => {}
        }
    }

    /// The game data the old bodies read from the image: the C library state and the three
    /// format strings their folded `sprintf` runs over (on hash words it runs off into hash
    /// pointers), and the `.lit4` floats of the clock and the pop-in (own values: the tick
    /// length, the text scale, the pop-in threshold and its shake factors).
    fn image_data(c: &mut Cpu) {
        difftest::c_library(c);
        difftest::put_c_str(c, FMT_CLOCK, "%d:%02d:%02d");
        difftest::put_c_str(c, FMT_INT, "%d");
        difftest::put_c_str(c, FMT_COUNT, "%d/%d");
        let gp = |offset: u32| GAME_GP.wrapping_sub(offset);
        difftest::put_floats(
            c,
            &[
                (gp(0x5344), 1.0 / 60.0),
                (gp(0x5340), 0.75),
                (gp(0x533c), 0.5),
                (gp(0x5338), 2.0),
                (gp(0x5334), 3.0),
                (gp(0x5330), 81.5),
                (gp(0x532c), 0.25),
            ],
        );
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3702_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        // Only the two draws read them (the other tests' recorded outcomes stay as they are).
        if matches!(entry, 0x0021_f660 | 0x0021_f9b0) {
            image_data(c);
        }
        install_fakes();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(SEED, seed ^ entry);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(
            UNWIND_AT,
            if seed % 4 != 3 {
                u32::MAX
            } else {
                (seed / 4) % 14
            },
        );
        // Words the old body reads from its own frame but never writes: both sides read zero.
        for off in (0..0x1000).step_by(4) {
            c.bus.write32(difftest::SP - 0x1000 + off, 0);
        }
        world(c, seed, &mut rng);
        args(c, seed, entry);
    }

    /// The old body's `HUD_AlignElemPos` runs for real (its own entry is not compared; the two
    /// alignment helpers it calls are).
    fn map(_: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x001f_10f8 {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    fn run(entry: u32, typed: GuestFn, seeds: u32) {
        fakes::boundary_mapped(typed, seeds, &|c, seed| setup(c, seed, entry), map, &[]);
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr) => {
            #[test]
            fn $name() {
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                run($entry, typed, $seeds);
            }
        };
    }

    // Branches reached by the fixtures (seeds pick them; `seed % 4 == 3` unwinds the call numbered
    // `(seed / 4) % 14`):
    // - constructors: whole-register `this` (noncanonical upper words in half the seeds) and a1
    //   passed on to the base state (0, 1, high words, -1), unwind after each of the three calls;
    // - destructor: flags passed on (0..3, high word, -1), the two meter destructors, unwinds. The
    //   null meter-array arm of the old body is unreachable (its first store, the vtable at
    //   `this + 8`, faults first), so it is not reproduced;
    // - handle_event: every message 0..17, noncanonical/oversized messages, `HOLD_B` counting up
    //   and down from random words (signed 64-bit test), the song title (none, empty, text,
    //   noncanonical pointer) with equal/different/noncanonical hashes, both text slots;
    // - draw_race_time: flag 0/1/high-word, game mode 0/5 (clock) and the others (score), the
    //   four player slots, noncanonical delta/index, unwinds at each call (the two alignment
    //   helpers, the sprite, the audio interface, the score method, the text draw);
    // - draw_collected_count: event ready or not, `anim` below/at/above the threshold (pop-in and
    //   colour paths), shake table indexes, unwinds at each call;
    // - draw_mission_status: each of the three statics initialised or not, mission complete or
    //   not, unwinds at each call.
    // The old side folds the element getters and `sprintf` (so the vectors and the text the
    // typed side owns are compared through what the sprite and font draws read) and runs
    // `HUD_AlignElemPos` for real over the faked alignment helpers.
    // All: fake answers keyed by call index and target; mutations behind the caller's back.
    boundary_test!(
        hud1p_ctor_boundary,
        0x001e_9a30,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud1p_ctor_a,
        48
    );
    boundary_test!(
        hud1p_handle_event_boundary,
        0x001e_c1f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud1p_handle_event_a,
        256
    );
    boundary_test!(
        hud1p_ctor_2_boundary,
        0x0021_cba0,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud1p_ctor_2_a,
        32
    );
    boundary_test!(
        hud1p_dtor_boundary,
        0x0021_cc40,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud1p_dtor_a,
        48
    );
    boundary_test!(
        hud1p_draw_race_time_boundary,
        0x0021_f660,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud1p_draw_race_time_a,
        128
    );
    boundary_test!(
        hud1p_draw_collected_count_boundary,
        0x0021_f9b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud1p_draw_collected_count_a,
        128
    );
    boundary_test!(
        hud1p_draw_mission_status_boundary,
        0x0021_fd38,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud1p_draw_mission_status_a,
        96
    );
}
