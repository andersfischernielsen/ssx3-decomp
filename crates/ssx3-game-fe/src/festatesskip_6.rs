//! `cOVStateHUD1P_Init`: the one-player HUD state initialiser.
//!
//! Persistent guest layouts (the load-state object, the HUD state object, the game globals,
//! the network options, the text buffers handed to register-level string/UI callees) keep their
//! addresses and field offsets; every temporary is a Rust local. Calls into code that is not
//! typed here stay address bridges that prepare every argument lane the old body defined. The
//! stack buffers a chain of legacy string/UI callees fills and reads live in scratch below the
//! stack pointer for the duration of the body (`with_stack`, the size and offsets of the old
//! frame), never in a frame of this unit. The HUD getters are owned results (n43):
//! `cOVStateHUD1P_Init` calls the `hud_elements` cores (`elem_position_value`,
//! `elem_size_value`, `elem_scale_value`, `align_elem_position_value`) and lends only finished
//! rectangles to `LoadMeterAssets` and the two text buffers of the escaped-ASCII hint
//! (`UStr_FromEscapedAscii` / `UStr_sprintf` are still register-level producers: that is what
//! keeps its scratch frame).
//! Cycle charges, saved registers and the old frames' spill slots are not reproduced.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::hud_elements;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, SP, T0, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::hud::{Hud1P, read_hud, with_hud};
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::ui::{read_texture_element, with_texture_element};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers (this file only).

/// `base + field` as a guest address.
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `lw base+field`, sign-extended.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// `swc1 base+field`.
fn wrf(c: &mut Cpu, base: u64, field: u32, value: FpuF32) {
    c.sw(at(base, field), u64::from(value.0));
}

/// `gp + offset` (a global's address).
fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended: the value of a gp-relative global.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_at(c, offset);
    c.lw(address)
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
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

/// Runs `f` with `bytes` of scratch below the stack pointer (the old body's frame size) and
/// restores the stack pointer afterwards on normal return.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

// Adapters: read the registers, run the typed function, write `v0` and return.

/// A typed body that calls guest code and returns `v0`.
macro_rules! value_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $arg = abi::arg64(c, $index);)*
            if let Ok(value) = $native(c $(, $arg)*) {
                c.g[V0][0] = value;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

// ---------------------------------------------------------------------------------------------
// Callee addresses and guest globals.

const BE_GET: u32 = 0x0014_dc80;
const BE_INTERFACE: u32 = 0x0014_dd58;
const STR_HASH: u32 = 0x0031_7670;

/// `SSXApp`/world pointer at `gp - 0x848` (its `+0x78` is the BE object, `+0x8c` the locale).
const GP_WORLD: i32 = -0x848;

// ---------------------------------------------------------------------------------------------
// 0x001e9ad0 cOVStateHUD1P_Init (`cOVStateHUD1P_onCreateScreen`).

/// A player object's rider: its ground motion's `_vb$6cRider` word (a typed `VbPtr`).
const PLAYER_RIDER: u32 = 0x18;

const TEXTURE_FIND: u32 = 0x0039_8380;
const FONT_FIND: u32 = 0x0039_83f0;
const LOAD_METER_ASSETS: u32 = 0x0020_eb50;
const FONT_MEASURE_TEXT: u32 = 0x0039_1fb0;
const RAND_NEXT_MAIN: u32 = 0x0031_77f0;
const USTR_FROM_ESCAPED_ASCII: u32 = 0x003d_ca40;
const USTR_SPRINTF_WIDE: u32 = 0x003d_c9f8;
const HUD_SET_ICON_TEXT: u32 = 0x001e_94e0;
const HUD_SET_ICON_TEXT_W: u32 = 0x001e_9540;
#[cfg(test)]
const HUD_GET_ELEM_POS: u32 = 0x001e_91f8;
#[cfg(test)]
const HUD_GET_ELEM_SIZE: u32 = 0x001e_9220;
#[cfg(test)]
const HUD_GET_ELEM_SCALE: u32 = 0x001e_9290;
#[cfg(test)]
const HUD_ALIGN_ELEM_POS: u32 = 0x001f_10f8;

/// `gp - 0x854` (the renderer object whose `+0x10d8` table has the two metric getters).
const GP_RENDERER: i32 = -0x854;
/// The 0x4c8980 texture table (stride 0x24), the two static key tables and the option block.
const TEXTURE_TABLE: u32 = 0x004c_8980;
const TEXTURE_KEYS_A: u32 = 0x004c_88d8;
const TEXTURE_KEYS_B: u32 = 0x004c_8940;
const OPTION_BLOCK: u32 = 0x0053_5610;

const FL_ZERO: FpuF32 = FpuF32(0x0000_0000);
const FL_HALF: FpuF32 = FpuF32(0x3f00_0000);
const FL_ONE: FpuF32 = FpuF32(0x3f80_0000);
const FL_MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);
const FL_QUARTER: FpuF32 = FpuF32(0x3e80_0000);
const FL_18: FpuF32 = FpuF32(0x4190_0000);
const FL_23: FpuF32 = FpuF32(0x41b8_0000);
const FL_54: FpuF32 = FpuF32(0x4258_0000);
const FL_320: FpuF32 = FpuF32(0x4420_0000);
const FL_480: FpuF32 = FpuF32(0x43f0_0000);

/// `lwc1 gp+offset`: a `.lit4` float constant (they follow the tick rate, so they are read at
/// the point the old body loaded them, never embedded).
fn gp_float(c: &mut Cpu, offset: i32) -> FpuF32 {
    let address = gp_at(c, offset);
    FpuF32(c.lwu(address) as u32)
}

/// [`call`] with the float argument registers f12.. (the old call site's float arguments).
fn callf(c: &mut Cpu, target: u32, args: &[u64], floats: &[FpuF32]) -> R<u64> {
    for (i, value) in floats.iter().enumerate() {
        c.f[12 + i] = value.0;
    }
    call(c, target, args)
}

/// `this + offset` as an interior pointer (sign-extended low word).
fn tp(this: u64, offset: u32) -> u64 {
    sx(at(this, offset))
}

/// The float a virtual method's 64-bit return converts to (the old body's nonnegative
/// `cvt.s.w` or negative halve/convert/double unsigned conversion).
fn virtual_float(value: u64) -> FpuF32 {
    if (value as i64) >= 0 {
        FpuF32::from_i32(value as u32 as i32)
    } else {
        let low = value as u32;
        let half = (low >> 1) | (low & 1);
        let f = FpuF32::from_i32(half as i32);
        f + f
    }
}

/// `UITextureSet_Find(*(this+0x10)+0x58, StrHash(key))`: the owner pointer is read before the
/// hash call, as the old body did.
fn lookup_texture(c: &mut Cpu, this: u64, key: u32) -> R<u64> {
    let owner = rd(c, this, 0x10);
    let hash = call(c, STR_HASH, &[sx(key)])?;
    call(c, TEXTURE_FIND, &[tp(owner, 0x58), hash])
}

/// `UIFontSet_FindFont(*(*(this+0x10)+8), StrHash(key))`.
fn lookup_font(c: &mut Cpu, this: u64, key: u32) -> R<u64> {
    let owner = rd(c, this, 0x10);
    let font_set = rd(c, owner, 8);
    let hash = call(c, STR_HASH, &[sx(key)])?;
    call(c, FONT_FIND, &[font_set, hash])
}

/// The size-to-count rule of the boost bars' `numMidSegments`: 1 when the height minus 54 is not
/// above 23; else `floor((height-54)*recip)` and one more when `(n+0.5)*23 < height-54`.
fn count_from_size(c: &mut Cpu, size_y: FpuF32, recip_offset: i32) -> u32 {
    let delta = size_y - FL_54;
    if !FL_23.lt(delta) {
        return 1;
    }
    let recip = gp_float(c, recip_offset);
    let n = (delta * recip).to_i32();
    let v = sx(n as u32);
    let vf = FpuF32::from_i32(v as u32 as i32);
    let scaled = (vf + FL_HALF) * FL_23;
    let result = if scaled.lt(delta) {
        sx((v as u32).wrapping_add(1))
    } else {
        v
    };
    result as u32
}

/// `mpHUDFont`, sign-extended.
fn hud_font(c: &mut Cpu, this: u64) -> u64 {
    read_hud(c, this as u32, |h| sx(h.hud_font))
}

/// `mpFEFont`, sign-extended.
fn fe_font(c: &mut Cpu, this: u64) -> u64 {
    read_hud(c, this as u32, |h| sx(h.fe_font))
}

/// A `cTextureElement` pointer of the HUD's `mpNumWhite`, `mpNumOrdinal` or `mpNumSlash` at
/// the old byte offset `field` (0x444..=0x46c).
fn set_elem(h: &mut Hud1P, field: u32, tex: u32) {
    match field {
        0x444..=0x458 => h.num_white[((field - 0x444) / 4) as usize] = tex,
        0x45c..=0x468 => h.num_ordinal[((field - 0x45c) / 4) as usize] = tex,
        0x46c => h.num_slash = tex,
        _ => unreachable!("no texture element at HUD offset {field:#x}"),
    }
}

/// Word `rel` (0x48 `rider` or 0x4c `playerID`) of local panel `k`; a panel past the two
/// records is written as the old body did, into the bytes that follow.
fn set_panel_word(c: &mut Cpu, this: u64, k: u32, rel: u32, value: u64) {
    if k < 2 {
        with_hud(c, this as u32, |h| {
            let info = &mut h.rider_info[k as usize];
            if rel == 0x48 {
                info.rider = value as i32;
            } else {
                info.player_id = value as i32;
            }
        });
    } else {
        wr(c, this, rel + 0x8c * k, value);
    }
}

/// `LoadMeterAssets(radar, ..)`: the callee sets the radar's rectangle through `HUDMeter_SetRect`,
/// which finds the typed HUD around it.
fn meter_assets(c: &mut Cpu, this: u64, radar: u32, sb: u32, rect: u32) -> R<u64> {
    let radar_at = at(this, radar);
    call(c, LOAD_METER_ASSETS, &[sx(radar_at), sx(sb), sx(rect)])
}

/// `height / ((float)count * 23.0 + 54.0)`.
fn ratio_from_size(size_y: FpuF32, count_word: u32) -> FpuF32 {
    let count = FpuF32::from_i32(count_word as i32);
    size_y.div(count * FL_23 + FL_54)
}

/// The layout element at `element`: its position, size times scale, and its two alignment bytes.
#[allow(clippy::type_complexity)]
fn layout(
    c: &mut Cpu,
    element: u32,
    align_x: u32,
    align_y: u32,
) -> (([FpuF32; 2], [FpuF32; 2]), u64, u64) {
    let pos = hud_elements::elem_position_value(c, element);
    let size = hud_elements::elem_size_value(c, element, 0);
    let scale = hud_elements::elem_scale_value(c, element);
    let size = [size[0] * scale[0], size[1] * scale[1]];
    let ax = c.lb(align_x);
    let ay = c.lb(align_y);
    ((pos, size), ax, ay)
}

/// A position and a size lent to `LOAD_METER_ASSETS` as one four-float rectangle at `at`.
fn lend_rect(c: &mut Cpu, at: u32, pos: [FpuF32; 2], size: [FpuF32; 2]) {
    for (i, v) in [pos[0], pos[1], size[0], size[1]].into_iter().enumerate() {
        wrf(c, u64::from(at), 4 * i as u32, v);
    }
}

/// The AI manager (`app->game->ai`, `app + 0x84`, then `+0xc`) behind the application pointer.
fn app_ai(c: &mut Cpu, world: u64) -> u32 {
    let game = rd(c, world, 0x84);
    c.read_object::<GameModule, _>(game as u32, |g| g.ai)
}

/// `AI::mPlayersAllocated`, sign-extended.
fn players_allocated(c: &mut Cpu, world: u64) -> u64 {
    let ai = app_ai(c, world);
    sx(c.read_object::<Ai, _>(ai, |a| a.players_allocated as u32))
}

/// `AI::mPlayers[index]`, sign-extended; an index past the table is a state the game never reaches.
fn player_object(c: &mut Cpu, world: u64, index: u64) -> R<u64> {
    let ai = app_ai(c, world);
    match c.read_object::<Ai, _>(ai, |a| a.players.get(index as usize).copied()) {
        Some(player) => Ok(sx(player)),
        None => {
            (c.hooks.fatal)(
                c,
                0x001e_9ad0,
                "cOVStateHUD1P_Init: player index past the AI player table",
            );
            Err(Unwound)
        }
    }
}

/// `cOVStateHUD1P_Init(this)`: sets up the one-player HUD state (texture table refresh, layout
/// fields, rider panels, fonts/textures, layout metrics, language separator, icon texts and the
/// escaped-ASCII hint). Returns the last call's `v0`.
fn c_ov_state_hud1p_init(c: &mut Cpu, this_arg: u64) -> R<u64> {
    let this_whole = this_arg;
    let this = sx(this_arg as u32);
    with_stack(c, 0x440, |c, sb| {
        let sb_ptr = u64::from(sb);
        // The entry hash is stored at this+0xc.
        let hash = call(c, STR_HASH, &[sx(0x004a_20d0)])?;
        wr(c, this, 0xc, hash);

        // Refresh the global texture table entries from the engine's texture bank.
        let mut entry = TEXTURE_TABLE;
        if c.lw(entry) != 0 {
            loop {
                let owner = rd(c, this, 0x10);
                let key = rd(c, u64::from(entry), 4);
                let info = call(c, TEXTURE_FIND, &[tp(owner, 0x58), key])?;
                // The found element's shape and UVs (left, top, right, bottom).
                let (shape, left, top, right, bottom) = read_texture_element(c, info as u32, |e| {
                    let bits = |x: f32| u64::from(x.to_bits());
                    (
                        e.source_shape as i64 as u64,
                        bits(e.left),
                        bits(e.top),
                        bits(e.right),
                        bits(e.bottom),
                    )
                });
                wr(c, u64::from(entry), 8, shape);
                wr(c, u64::from(entry), 0x14, left);
                wr(c, u64::from(entry), 0x18, top);
                wr(c, u64::from(entry), 0x1c, right);
                wr(c, u64::from(entry), 0x20, bottom);
                entry = entry.wrapping_add(0x24);
                if c.lw(entry) == 0 {
                    break;
                }
            }
        }

        // Unrolled state reset.
        with_hud(c, this as u32, |h| {
            h.event_state_hfx = 0x50;
            h.last_song_name_hash_id = 0xf000_0000;
            h.time_alert_anim_frame = FL_MINUS_ONE.to_f32();
            h.event_state_frame = FL_MINUS_ONE.to_f32();
            h.event_state_data = 0;
            h.big_radio_anim_frame = FL_MINUS_ONE.to_f32();
            h.big_radio_bkgd_anim_frame = 0.0;
            h.big_radio_text_anim_frame = 0.0;
            h.big_radio_text_lines_num = 0;
            h.big_radio_text_line_song_index_max = 0;
            h.message_frame = 0.0;
            h.nis_skip_message_frame = FL_MINUS_ONE.to_f32();
            h.render_flags = 0;

            // Two element records (stride 0x8c) reset.
            for info in &mut h.rider_info {
                info.rider = -1;
                info.player_id = -1;
                info.curr_rank = -1;
                info.rank_anim_frame = FL_ONE.to_f32();
                info.rank_glow_frame = FL_MINUS_ONE.to_f32();
                info.uber_glow_colour = [FL_ONE.to_f32(); 4];
                info.uber_glow_frame = FL_MINUS_ONE.to_f32();
                info.uber_spin_frame = FL_HALF.to_f32();
                info.last_potential_trick_level = -1;
                info.potential_trick_level_change_anim_frame = FL_MINUS_ONE.to_f32();
                info.beat_point_challenge = 0;
                info.point_challenge_success_anim_frame = FL_MINUS_ONE.to_f32();
                info.point_offset = 0;
                info.render_filter_mask = 0;
                info.render_add_mask = 0;
                info.render_center_area_display = 0;
            }
            h.flash_icon = 0;
            h.flash_icon_phase = 0.0;
            h.flash_icon_time = 0.0;
            for k in 0..3 {
                h.slope_style_place(k).ai_index = -1;
            }
        });

        // The local rider panels: each rider whose object has +0x87c set gets the next record.
        let world = gpw(c, GP_WORLD);
        let count = players_allocated(c, world);
        let mut a2 = 0u64;
        if (count as i64) > 0 {
            let mut i = 0u64;
            let mut k = 0u32;
            let mut s3 = 0x0100_0000u32;
            loop {
                let world = gpw(c, GP_WORLD);
                let object = player_object(c, world, i)?;
                let sub = sx(vbase(c, at(object, PLAYER_RIDER)));
                let local = read_rider(c, sub as u32, |x| x.is_local);
                if local != 0 {
                    set_panel_word(c, this, k, 0x4c, i);
                    let object2 = player_object(c, world, i)?;
                    let sub2 = sx(vbase(c, at(object2, PLAYER_RIDER)));
                    let table = rd(c, sub2, 0x6c0);
                    let receiver_base = tp(sub2, 0x6c0);
                    let delta = c.lh(at(table, 0x38));
                    let target = rd(c, table, 0x3c) as u32;
                    let receiver = sx((receiver_base as u32).wrapping_add(delta as u32));
                    let value = call(c, target, &[receiver])?;
                    set_panel_word(c, this, k, 0x48, value);
                    a2 = sx(((s3 as i32) >> 24) as u32);
                    s3 = s3.wrapping_add(0x0100_0000);
                    k += 1;
                }
                i += 1;
                let world_tail = gpw(c, GP_WORLD);
                let count = players_allocated(c, world_tail);
                if (i as i64) < (count as i64) {
                    continue;
                }
                break;
            }
        }

        // Layout path: one rider uses the 0x477000 layout, zero or several use 0x477b40.
        wrf(c, sb_ptr, 8, FL_320);
        wrf(c, sb_ptr, 0xc, FL_480);
        wr(c, sb_ptr, 0, 0);
        wr(c, sb_ptr, 4, 0);
        if a2 == 1 {
            let (rect, ax, ay) = layout(c, 0x0047_7000, 0x0047_7020, 0x0047_7021);
            let pos = hud_elements::align_elem_position_value(
                c,
                rect.0,
                rect.1,
                [FL_ONE, FL_ONE],
                this_whole,
                0,
                ax,
                ay,
            )?;
            lend_rect(c, sb + 0x60, pos, rect.1);
            meter_assets(c, this, 0x50, sb, sb + 0x60)?;
            meter_assets(c, this, 0xdc, sb, sb + 0x60)?;
        } else {
            let (rect, ax, ay) = layout(c, 0x0047_7b40, 0x0047_7b60, 0x0047_7b61);
            let pos = hud_elements::align_elem_position_value(
                c,
                rect.0,
                rect.1,
                [FL_ONE, FL_ONE],
                this_whole,
                0,
                ax,
                ay,
            )?;
            lend_rect(c, sb + 0x80, pos, rect.1);
            meter_assets(c, this, 0x50, sb, sb + 0x80)?;
            let pos = hud_elements::align_elem_position_value(
                c,
                rect.0,
                rect.1,
                [FL_ONE, FL_ONE],
                this_whole,
                1,
                ax,
                ay,
            )?;
            lend_rect(c, sb + 0x90, pos, rect.1);
            meter_assets(c, this, 0xdc, sb, sb + 0x90)?;
        }

        // Fonts and textures.
        let be = call(c, BE_GET, &[])?;
        call(c, BE_INTERFACE, &[be, 4])?;
        let font = lookup_font(c, this, 0x004a_21f0)? as u32;
        with_hud(c, this as u32, |h| h.fe_font = font);
        let font = lookup_font(c, this, 0x004a_21f8)? as u32;
        with_hud(c, this as u32, |h| h.hud_font = font);
        let tex = lookup_texture(c, this, 0x004a_2200)? as u32;
        with_hud(c, this as u32, |h| h.countdown_elements[3] = tex);
        let tex = lookup_texture(c, this, 0x004a_2208)? as u32;
        with_hud(c, this as u32, |h| h.countdown_elements[2] = tex);
        let tex = lookup_texture(c, this, 0x004a_2210)? as u32;
        with_hud(c, this as u32, |h| h.countdown_elements[1] = tex);
        let tex = lookup_texture(c, this, 0x004a_2218)? as u32;
        with_hud(c, this as u32, |h| h.countdown_elements[0] = tex);
        let tex = lookup_texture(c, this, 0x004a_2220)? as u32;
        with_hud(c, this as u32, |h| h.switch_elem = tex);

        // 26 textures at this+0x494.
        for i in 0..26u32 {
            let owner = rd(c, this, 0x10);
            let key = c.lw(TEXTURE_KEYS_A.wrapping_add(4 * i));
            let res = call(c, TEXTURE_FIND, &[tp(owner, 0x58), key])?;
            with_hud(c, this as u32, |h| h.gen_tex_elem[i as usize] = res as u32);
        }

        // Renderer metrics: the two virtual getters converted to floats at this+0x478/0x47c.
        let renderer = gpw(c, GP_RENDERER);
        let flags = rd(c, renderer, 0xf50);
        let glow = (this as u32).wrapping_add(Hud1P::GLOW);
        with_texture_element(c, glow, |e| {
            e.hash_id = 0xdeed_deed;
            e.source_shape = flags as i32;
        });
        let table = rd(c, renderer, 0x10d8);
        let delta = c.lh(at(table, 0x1c0));
        let target = rd(c, table, 0x1c4) as u32;
        let receiver = sx((renderer as u32).wrapping_add(delta as u32));
        // The old body left `flags` (renderer+0xf50) in a1: GetTextureWidth reads it as index.
        let value = call(c, target, &[receiver, flags])?;
        let converted = virtual_float(value);
        let renderer = gpw(c, GP_RENDERER);
        with_texture_element(c, glow, |e| e.width = converted.to_f32());
        let table = rd(c, renderer, 0x10d8);
        let arg = read_texture_element(c, glow, |e| e.source_shape as i64 as u64);
        let delta = c.lh(at(table, 0x1c8));
        let target = rd(c, table, 0x1cc) as u32;
        let receiver = sx((renderer as u32).wrapping_add(delta as u32));
        let value = call(c, target, &[receiver, arg])?;
        let height = virtual_float(value).to_f32();
        with_texture_element(c, glow, |e| e.height = height);

        // Eleven textures at this+0x444..0x46c.
        let fields = [
            (0x004a_2210u32, 0x444u32),
            (0x004a_2208, 0x448),
            (0x004a_2200, 0x44c),
            (0x004a_2228, 0x450),
            (0x004a_2230, 0x454),
            (0x004a_2238, 0x458),
            (0x004a_2240, 0x45c),
            (0x004a_2248, 0x460),
            (0x004a_2250, 0x464),
            (0x004a_2258, 0x468),
            (0x004a_2260, 0x46c),
        ];
        for &(key, field) in &fields {
            let tex = lookup_texture(c, this, key)? as u32;
            with_hud(c, this as u32, |h| set_elem(h, field, tex));
        }

        // Five rows of three textures at this+0x4fc.
        for row in 0..5u32 {
            for col in 0..3u32 {
                let index = 3 * row + col;
                let owner = rd(c, this, 0x10);
                let key = c.lw(TEXTURE_KEYS_B.wrapping_add(4 * index));
                let res = call(c, TEXTURE_FIND, &[tp(owner, 0x58), key])?;
                with_hud(c, this as u32, |h| {
                    h.adrenalin_elem[row as usize][col as usize] = res as u32;
                });
            }
        }

        // Sphere texture, the two vertical-bar metrics and the two bar widths.
        let tex = lookup_texture(c, this, 0x004a_2268)?;
        with_hud(c, this as u32, |h| h.sphere_elem = tex as u32);

        let size = hud_elements::elem_size_value(c, 0x0047_6940, 0);
        let size_y = size[1];
        let count540 = count_from_size(c, size_y, -0x577c);
        let ratio = ratio_from_size(size_y, count540);
        with_hud(c, this as u32, |h| {
            h.boost_bar_config[0].num_mid_segments = count540 as i32;
            h.boost_bar_config[0].part_scale = ratio.to_f32();
        });

        let size = hud_elements::elem_size_value(c, 0x0047_7480, 0);
        let size_y = size[1];
        let count548 = count_from_size(c, size_y, -0x5778);
        let ratio = ratio_from_size(size_y, count548);
        with_hud(c, this as u32, |h| {
            h.boost_bar_config[1].num_mid_segments = count548 as i32;
            h.boost_bar_config[1].part_scale = ratio.to_f32();
        });

        let size = hud_elements::elem_size_value(c, 0x0047_7048, 0);
        let size_x = size[0];
        let f1 = size_x - FL_23;
        let f0 = f1 - FL_18;
        if f0.lt(FL_ZERO) {
            let r = f1 * gp_float(c, -0x5774);
            with_hud(c, this as u32, |h| {
                h.wipeout_meter_config_1p.num_mid_segments = 0;
                h.wipeout_meter_config_1p.part_scale = r.to_f32();
            });
        } else {
            with_hud(c, this as u32, |h| {
                h.wipeout_meter_config_1p.num_mid_segments = 1;
                h.wipeout_meter_config_1p.part_scale = FL_ONE.to_f32();
            });
        }

        let size = hud_elements::elem_size_value(c, 0x0047_7b88, 0);
        let size_x = size[0];
        let f1 = size_x - FL_23;
        let f0 = f1 - FL_18;
        if f0.lt(FL_ZERO) {
            let r = f1 * gp_float(c, -0x5770);
            with_hud(c, this as u32, |h| {
                h.wipeout_meter_config_2p.num_mid_segments = 0;
                h.wipeout_meter_config_2p.part_scale = r.to_f32();
            });
        } else {
            with_hud(c, this as u32, |h| {
                h.wipeout_meter_config_2p.num_mid_segments = 1;
                h.wipeout_meter_config_2p.part_scale = FL_ONE.to_f32();
            });
        }

        // The language bits of the option block's first word pick the separator.
        let option_word = c.lw(OPTION_BLOCK);
        let lang = ((option_word as u32) >> 22) & 7;
        match lang {
            0 | 2 => {
                let sep = gpw(c, -0xf0c);
                with_hud(c, this as u32, |h| h.time_divider = sep as u32);
            }
            1 | 3 => {
                let sep = gpw(c, -0xf04);
                with_hud(c, this as u32, |h| h.time_divider = sep as u32);
            }
            _ => {}
        }

        // Font measurements: "00", the separator, "-" and "11".
        let (font, sep) = read_hud(c, this as u32, |h| (sx(h.hud_font), sx(h.time_divider)));
        callf(c, FONT_MEASURE_TEXT, &[font, sep, 0, 0], &[FL_ONE, FL_ONE])?;
        let measured = FpuF32(c.f[0]);
        with_hud(c, this as u32, |h| {
            h.time_separator_width = measured.to_f32()
        });
        let font = hud_font(c, this);
        callf(
            c,
            FONT_MEASURE_TEXT,
            &[font, sx(0x004a_2270), 0, 0],
            &[FL_ONE, FL_ONE],
        )?;
        let measured = FpuF32(c.f[0]);
        with_hud(c, this as u32, |h| h.time_value_width = measured.to_f32());
        let font = hud_font(c, this);
        callf(
            c,
            FONT_MEASURE_TEXT,
            &[font, sx(0x004a_2108), 0, 0],
            &[FL_ONE, FL_ONE],
        )?;
        let measured = FpuF32(c.f[0]);
        with_hud(c, this as u32, |h| h.time_prefix_width = measured.to_f32());
        let font = hud_font(c, this);
        callf(
            c,
            FONT_MEASURE_TEXT,
            &[font, sx(0x004a_2278), 0, 0],
            &[FL_ONE, FL_ONE],
        )?;
        let fourth = FpuF32(c.f[0]);
        let second = read_hud(c, this as u32, |h| FpuF32::from_f32(h.time_value_width));
        let one_width = (second - fourth) * FL_QUARTER;
        with_hud(c, this as u32, |h| {
            h.time_hour = 0;
            h.time_min = 0;
            h.time_sec = 0;
            h.time_sec_frac = 0;
            h.last_mission_id = u32::MAX;
            h.digit_one_offset_x = one_width.to_f32();
        });

        // The random icon choice and the three HUD_SetIconText calls.
        let rnd = call(c, RAND_NEXT_MAIN, &[])?;
        let bit = rnd & 1;
        let font = with_hud(c, this as u32, |h| {
            h.text_uber_index_last = bit as i32;
            sx(h.fe_font)
        });
        let gp = c.g[GP][0] as u32;
        let icon0 = c.lw(gp_at(c, -0xf20).wrapping_add((bit as u32) << 2));
        let a3 = sx(gp.wrapping_add(0x1e60));
        call(c, HUD_SET_ICON_TEXT, &[tp(this, 0x560), icon0, font, a3])?;
        let font = fe_font(c, this);
        let icon1 = gpw(c, -0xf18);
        call(c, HUD_SET_ICON_TEXT, &[tp(this, 0x6ac), icon1, font, a3])?;
        let font = fe_font(c, this);
        let icon1 = gpw(c, -0xf18);
        call(c, HUD_SET_ICON_TEXT, &[tp(this, 0x7f8), icon1, font, a3])?;

        // The escaped-ASCII hint text: "%s @skip %s" with the two locale strings.
        call(
            c,
            USTR_FROM_ESCAPED_ASCII,
            &[sx(sb + 0x20), sx(0x0046_eab8)],
        )?;
        let world = gpw(c, GP_WORLD);
        let locale = rd(c, world, 0x8c);
        let table = rd(c, locale, 4);
        let delta = c.lh(at(table, 0x20));
        let receiver = sx((locale as u32).wrapping_add(delta as u32));
        let hash = call(c, STR_HASH, &[sx(0x0046_eac8)])?;
        let target = rd(c, table, 0x24) as u32;
        let text1 = call(c, target, &[receiver, hash])?;
        let world = gpw(c, GP_WORLD);
        let locale = rd(c, world, 0x8c);
        let table = rd(c, locale, 4);
        let delta = c.lh(at(table, 0x20));
        let receiver = sx((locale as u32).wrapping_add(delta as u32));
        let hash = call(c, STR_HASH, &[sx(0x0046_ead8)])?;
        let target = rd(c, table, 0x24) as u32;
        let text2 = call(c, target, &[receiver, hash])?;
        call(
            c,
            USTR_SPRINTF_WIDE,
            &[sx(sb + 0x60), sx(sb + 0x20), text1, text2],
        )?;
        let font = fe_font(c, this);
        let a3 = sx(gp_at(c, 0x1e68));
        let result = call(
            c,
            HUD_SET_ICON_TEXT_W,
            &[tp(this, 0xb48), sx(sb + 0x60), font, a3],
        )?;
        Ok(result)
    })
}

value_adapter!(c_ov_state_hud1p_init_a, c_ov_state_hud1p_init, this = 0);

// ---------------------------------------------------------------------------------------------
// Installed functions and tests.

pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x001e_9ad0, c_ov_state_hud1p_init_a, "cOVStateHUD1P_Init")];

// ---------------------------------------------------------------------------------------------
// Boundary test for `cOVStateHUD1P_Init`: against its generated twin
// (`ssx3_ee::s04::f_001e9ad0__generated`), all callees faked at their override slots, virtual
// targets answered by the `miss` hook. Fixture range 0x01940000..0x0194f000, gate word
// 0x0194f000, magic 0x4e313906.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, GAME_GP, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GET_HUMAN_RIDER: u32 = 0x0014_6e98;
    const GET_OVERALL: u32 = 0x0014_8950;
    const ATTRIB: [u32; 7] = [
        0x0014_84e0, // Attrib1
        0x0014_8680, // Attrib3
        0x0014_8410, // Attrib0
        0x0014_8750, // Attrib4
        0x0014_88f0, // Attrib6
        0x0014_8820, // Attrib5
        0x0014_85b0, // Attrib2
    ];
    const FIND_OBJECT: u32 = 0x0039_d860;
    const SET_STRING: u32 = 0x003a_0c50;
    const USTR_SPRINTF: u32 = 0x002c_26d0;
    const SET_WIDE: u32 = 0x003a_0e90;
    const SET_VALUE: u32 = 0x0039_c428;
    /// `ranking00`, `ranking01` and the locale key `kT_CMNLvNum`.
    const RANKING00: u32 = 0x0047_bc98;
    const RANKING01: u32 = 0x0047_bca8;
    const KEY_LEVEL: u32 = 0x0047_bcb8;
    const GATE: u32 = 0x0194_f000;
    const MAGIC: u32 = 0x4e31_3906;
    const AREA: u32 = 0x0194_0000;
    const SEED: u32 = AREA + 0x10;
    const CALL_COUNT: u32 = AREA + 0x14;
    const UNWIND_AT: u32 = AREA + 0x18;
    const RESULT: u32 = AREA + 0x20;
    const KNOB: u32 = AREA + 0x24;
    const LAST_CAT: u32 = AREA + 0x28;
    const LAST_INDEX: u32 = AREA + 0x2c;
    const TEX_ADDR: u32 = AREA + 0x30;
    const MODE: u32 = AREA + 0x34;
    const MAX_CALLS: u32 = 256;
    const FAKE_BASE: u32 = fakes::FAKE;
    const SPRINTF_ADDR: u32 = 0x0041_7828;
    const VIRT_LOCALE: u32 = FAKE_BASE + 0x30;
    const VIRT_LABEL: u32 = FAKE_BASE + 0x40;
    const VIRT_RENDERER1: u32 = FAKE_BASE + 0x50;
    const VIRT_RENDERER2: u32 = FAKE_BASE + 0x60;
    const VIRT_RIDER: u32 = FAKE_BASE + 0x70;
    const THIS: u32 = AREA + 0x1000;
    const SCREEN: u32 = AREA + 0x1a00;
    const SCREEN2: u32 = AREA + 0x1b00;
    const OBJECTS: u32 = AREA + 0x4000;
    const WIDE_FMT: u32 = AREA + 0x9000;
    // Fixture layout of the cOVStateHUD1P_Init boundary test.
    const HUD_THIS: u32 = AREA + 0x1000;
    const HUD_WORLD: u32 = AREA + 0x2000;
    const HUD_MANAGER: u32 = AREA + 0x2100;
    const HUD_LOCALE: u32 = AREA + 0x2200;
    const HUD_LOCALE_VT: u32 = AREA + 0x2400;
    const HUD_TEXOBJ: u32 = AREA + 0x2600;
    const HUD_FONTSET: u32 = AREA + 0x2700;
    const HUD_TEXSET: u32 = AREA + 0x2800;
    const HUD_TEXINFO: u32 = AREA + 0x2900;
    const HUD_FONT: u32 = AREA + 0x2a00;
    const HUD_FONT2: u32 = AREA + 0x2b00;
    const HUD_RENDERER: u32 = AREA + 0x2c00;
    const HUD_RENDERER_VT: u32 = AREA + 0x3e00;
    const HUD_RIDERS: u32 = AREA + 0x4200;
    const HUD_ROBJECTS: u32 = AREA + 0x4400;
    const HUD_SUBOBJECTS: u32 = AREA + 0x5000;
    const HUD_RIDER_VT: u32 = AREA + 0x7800;
    const HUD_WIDE_TEXT: u32 = AREA + 0x7a00;
    const JOURNAL: u32 = AREA + 0xa000;
    const CAT_NONE: u32 = 0;
    const CAT_RANK0: u32 = 1;
    const CAT_RANK1: u32 = 2;
    const CAT_STAT: u32 = 3;
    const CAT_BAR: u32 = 4;
    const CAT_PIC: u32 = 5;
    const CAT_LOCALE: u32 = 6;

    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    fn sel<T: Copy>(seed: u32, k: u32, list: &[T]) -> T {
        list[digit(seed, k, list.len())]
    }

    fn pick(h: u64, pool: &[u64]) -> u64 {
        pool[(h >> 20) as usize % pool.len()]
    }

    fn wide(address: u32, seed: u32, k: u32) -> u64 {
        match digit(seed, k, 4) {
            0 | 1 => sx(address),
            2 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn obj(k: u32) -> u32 {
        OBJECTS + 0x400 * (k % 8)
    }

    fn set_arg(c: &mut Cpu, index: usize, value: u64) {
        c.g[[A0, A1, A2, A3, T0, T1, T2, T3][index]][0] = value;
    }

    fn put(c: &mut Cpu, address: u32, value: u32) {
        c.bus.write32(address, value);
    }

    fn set_gp(c: &mut Cpu, offset: i32, value: u32) {
        c.bus.write32((GAME_GP as i32 + offset) as u32, value);
    }

    fn in_stack(pointer: u64) -> bool {
        (difftest::SP - 0x4000..difftest::SP).contains(&(pointer as u32))
    }

    fn classify(c: &mut Cpu, a0: u64) {
        let ptr = a0 as u32;
        let (cat, index) = if a0 == sx(RANKING00) {
            (CAT_RANK0, 0)
        } else if a0 == sx(RANKING01) {
            (CAT_RANK1, 0)
        } else if a0 == sx(KEY_LEVEL) {
            (CAT_LOCALE, 0)
        } else if in_stack(a0) {
            let b1 = c.bus.read8(ptr + 1);
            if b1 == 0 {
                (CAT_PIC, 0)
            } else if c.bus.read8(ptr + 2) == b'p' && c.bus.read8(ptr + 3) == b'b' {
                (CAT_BAR, u32::from(b1.wrapping_sub(b'0')))
            } else {
                (CAT_STAT, u32::from(c.bus.read8(ptr + 2).wrapping_sub(b'0')))
            }
        } else {
            (CAT_NONE, 0)
        };
        c.bus.write32(LAST_CAT, cat);
        c.bus.write32(LAST_INDEX, index);
    }

    const FLOAT_POOL: [f32; 12] = [
        0.0, 1.0, -1.0, 100.0, 23.0, 54.0, 18.0, 0.5, 320.0, 480.0, 0.25, 7.5,
    ];
    const SIZE_Y_POOL: [f32; 14] = [
        50.0, 54.0, 77.0, 77.5, 78.0, 100.0, 105.0, 120.0, 140.0, 23.0, 0.0, 99.5, 96.0, 54.5,
    ];
    const WIDTH_X_POOL: [f32; 14] = [
        10.0, 30.0, 40.9, 41.0, 41.1, 60.0, -5.0, 0.0, 100.0, 23.0, 18.0, 22.9, 23.1, 200.0,
    ];
    const SCALE_POOL: [f32; 8] = [0.5, 1.0, 2.0, 0.0, -1.0, 1.5, 0.25, 3.0];
    const FONT_POOL: [f32; 8] = [0.0, 5.0, 12.5, 23.0, 54.0, 100.0, -3.0, 0.25];

    fn pick_f(h: u64, pool: &[f32]) -> f32 {
        pool[(h >> 20) as usize % pool.len()]
    }

    fn answer(c: &mut Cpu, target: u32, h: u64, n: u32) -> u64 {
        let a0 = c.g[A0][0];
        match target {
            BE_GET => sx(AREA + 0xa000),
            BE_INTERFACE => sx(AREA + 0xa100 + 0x10 * (c.g[A1][0] as u32 & 3)),
            GET_HUMAN_RIDER => {
                let low = (h % 4) as u64;
                let high = if (h >> 40) & 1 != 0 {
                    0x1234_5678_0000_0000
                } else {
                    0
                };
                high | low
            }
            GET_OVERALL => pick(
                h,
                &[
                    0,
                    1,
                    7,
                    42,
                    0x1_0000_0005,
                    u64::MAX,
                    0xffff_ffff_ffff_fffe,
                    0x0000_0000_8000_0000,
                ],
            ),
            t if ATTRIB.contains(&t) => pick(
                h,
                &[
                    0,
                    5,
                    40,
                    0xffff_ffff,
                    0x1234_5678_9abc_def0,
                    0x0000_0000_8000_0000,
                ],
            ),
            STR_HASH => {
                classify(c, a0);
                if in_stack(a0) {
                    let ptr = a0 as u32;
                    let mut hash = 0x811c_9dc5u32;
                    for i in 0..8u32 {
                        hash ^= u32::from(c.bus.read8(ptr.wrapping_add(i)));
                        hash = hash.wrapping_mul(0x0100_0193);
                    }
                    sx(hash | 0x100)
                } else {
                    sx((fakes::mix(a0 as u64 ^ 0x5bd1_e995) as u32) | 0x100)
                }
            }
            FIND_OBJECT => {
                let cat = c.bus.read32(LAST_CAT);
                let knob = c.bus.read32(KNOB);
                match cat {
                    CAT_RANK0 | CAT_RANK1 => {
                        if knob & 1 != 0 {
                            sx(obj(4))
                        } else {
                            0
                        }
                    }
                    CAT_STAT => {
                        if knob & 2 != 0 {
                            sx(obj(1))
                        } else {
                            0
                        }
                    }
                    CAT_BAR => {
                        if knob & 4 != 0 {
                            sx(obj(2))
                        } else {
                            0
                        }
                    }
                    CAT_PIC => {
                        if knob & 8 != 0 {
                            sx(obj(3))
                        } else {
                            0
                        }
                    }
                    _ => 0,
                }
            }
            USTR_SPRINTF => 5,
            SET_STRING => {
                let ptr = c.g[A1][0] as u32;
                let j = JOURNAL + 0x40 * n;
                for k in 0..16u32 {
                    let byte = c.bus.read8(ptr.wrapping_add(k));
                    c.bus.write8(j + k, byte);
                    if byte == 0 {
                        break;
                    }
                }
                0
            }
            SET_WIDE | SET_VALUE => 0,
            VIRT_LOCALE => sx(WIDE_FMT),
            VIRT_LABEL => 0,
            TEXTURE_FIND => sx(HUD_TEXINFO),
            FONT_FIND => sx(HUD_FONT),
            HUD_GET_ELEM_SIZE => {
                let out = c.g[A1][0] as u32;
                let (x, y) = match a0 as u32 {
                    0x0047_6940 | 0x0047_7480 => {
                        (pick_f(h, &FLOAT_POOL), pick_f(h >> 8, &SIZE_Y_POOL))
                    }
                    0x0047_7048 | 0x0047_7b88 => {
                        (pick_f(h >> 4, &WIDTH_X_POOL), pick_f(h >> 12, &FLOAT_POOL))
                    }
                    _ => (pick_f(h, &FLOAT_POOL), pick_f(h >> 8, &FLOAT_POOL)),
                };
                c.sw(out, u64::from(x.to_bits()));
                c.sw(out.wrapping_add(4), u64::from(y.to_bits()));
                0
            }
            HUD_GET_ELEM_POS => {
                let out = c.g[A1][0] as u32;
                let x = pick_f(h, &FLOAT_POOL);
                let y = pick_f(h >> 8, &FLOAT_POOL);
                c.sw(out, u64::from(x.to_bits()));
                c.sw(out.wrapping_add(4), u64::from(y.to_bits()));
                0
            }
            HUD_GET_ELEM_SCALE => {
                let out = c.g[A1][0] as u32;
                let x = pick_f(h, &SCALE_POOL);
                let y = pick_f(h >> 8, &SCALE_POOL);
                c.sw(out, u64::from(x.to_bits()));
                c.sw(out.wrapping_add(4), u64::from(y.to_bits()));
                0
            }
            HUD_ALIGN_ELEM_POS => {
                let out = c.g[A1][0] as u32;
                let pos = c.g[A2][0] as u32;
                let size = c.g[A3][0] as u32;
                let scale = c.g[T0][0] as u32;
                let j = JOURNAL + 0x40 * n;
                for k in 0..6u32 {
                    let base = if k < 2 {
                        pos
                    } else if k < 4 {
                        size
                    } else {
                        scale
                    };
                    let v = c.lw(base.wrapping_add(4 * (k & 1))) as u32;
                    c.bus.write32(j + 4 * k, v);
                }
                c.bus.write32(j + 24, c.g[T1][0] as u32);
                c.bus.write32(j + 28, c.g[T2][0] as u32);
                c.bus.write32(j + 32, c.g[T3][0] as u32);
                let x = pick_f(h, &FLOAT_POOL);
                let y = pick_f(h >> 8, &FLOAT_POOL);
                c.sw(out, u64::from(x.to_bits()));
                c.sw(out.wrapping_add(4), u64::from(y.to_bits()));
                0
            }
            LOAD_METER_ASSETS => {
                let a1 = c.g[A1][0] as u32;
                let a2 = c.g[A2][0] as u32;
                let j = JOURNAL + 0x40 * n;
                for k in 0..4u32 {
                    let v = c.lw(a2.wrapping_add(4 * k)) as u32;
                    c.bus.write32(j + 4 * k, v);
                }
                for k in 0..4u32 {
                    let v = c.lw(a1.wrapping_add(4 * k)) as u32;
                    c.bus.write32(j + 16 + 4 * k, v);
                }
                0
            }
            FONT_MEASURE_TEXT => {
                let f = pick_f(h, &FONT_POOL);
                c.f[0] = f.to_bits();
                pick(h, &[0, 1, 5, 23, 100, 0x1_0000_0001])
            }
            RAND_NEXT_MAIN => pick(
                h,
                &[
                    0,
                    1,
                    2,
                    3,
                    0x1_0000_0001,
                    0xffff_ffff_ffff_fffe,
                    0x1234_5678_9abc_def1,
                ],
            ),
            HUD_SET_ICON_TEXT => pick(h, &[0, 1, 2, 0x1_0000_0005]),
            HUD_SET_ICON_TEXT_W => pick(
                h,
                &[
                    0,
                    1,
                    0x1234_5678_9abc_def0,
                    0xffff_ffff_ffff_ffff,
                    0x1_0000_0005,
                ],
            ),
            USTR_FROM_ESCAPED_ASCII | USTR_SPRINTF_WIDE => pick(h, &[0, 1, 5]),
            VIRT_RENDERER1 | VIRT_RENDERER2 => pick(
                h,
                &[
                    0,
                    1,
                    0x7fff_ffff,
                    0x8000_0000,
                    0xffff_ffff,
                    0xffff_ffff_ffff_ffff,
                    0x0000_0001_0000_0000,
                    0xffff_ffff_8000_0000,
                    0x1234_5678_9abc_def0,
                ],
            ),
            VIRT_RIDER => pick(
                h,
                &[
                    0,
                    1,
                    0x1234_5678_9abc_def0,
                    0xffff_ffff_ffff_ffff,
                    0x0000_0001_0000_0002,
                ],
            ),
            _ => 0,
        }
    }

    fn mutate(c: &mut Cpu, h: u64) {
        if c.bus.read32(MODE) == 0 {
            match (h >> 56) % 4 {
                0 => {
                    let screen = if (h >> 8) & 1 != 0 { SCREEN } else { SCREEN2 };
                    c.bus.write32(THIS + 0x40, screen);
                }
                1 => {
                    let addr = c.bus.read32(TEX_ADDR);
                    if addr != 0 {
                        let old = c.bus.read32(addr);
                        c.bus.write32(addr, if old == 0 { 0x55 } else { 0 });
                    }
                }
                _ => {}
            }
        } else {
            match (h >> 56) % 4 {
                0 => {
                    let font = if (h >> 8) & 1 != 0 {
                        HUD_FONT
                    } else {
                        HUD_FONT2
                    };
                    c.bus.write32(HUD_THIS + 0x428, font);
                }
                1 => {
                    let v = if (h >> 8) & 1 != 0 {
                        0x1111_2222
                    } else {
                        0x3333_4444
                    };
                    c.bus.write32(HUD_THIS + 0x474, v);
                }
                _ => {}
            }
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        if target == SPRINTF_ADDR && c.bus.read32(MODE) == 0 {
            // The typed body formats the rank natively; the old body's `sprintf` into its
            // stack buffer is performed here without a log record so both call logs agree.
            let buffer = c.g[A0][0] as u32;
            let value = c.g[A2][0] as u32 as i32;
            let text = value.to_string();
            for (i, byte) in text.bytes().enumerate() {
                c.bus.write8(buffer.wrapping_add(i as u32), byte);
            }
            c.bus.write8(buffer.wrapping_add(text.len() as u32), 0);
            c.g[V0][0] = sx(text.len() as u32);
            c.pc = c.g[RA][0] as u32;
            return;
        }
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let seed = c.bus.read32(SEED) as u64;
        let h = fakes::mix(seed << 40 ^ (n as u64) << 20 ^ target as u64);
        let value = answer(c, target, h, n);
        fakes::fake_call(c, target);
        if n % 3 == 1 {
            mutate(c, h);
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        // The alignment helpers answer a coordinate in `f0`.
        if target == 0x0021_e750 || target == 0x0021_e7a8 {
            c.f[0] = pick_f(h, &FLOAT_POOL).to_bits();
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
        ($(($fake:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $old);
                    }
                    // Mode 1 (the HUD init): the typed side calls the getters' cores, so the old
                    // side folds the three getters and runs `HUD_AlignElemPos` for real.
                    if c.bus.read32(MODE) == 1 {
                        match $address {
                            0x001e_91f8 | 0x001e_9220 | 0x001e_9290 => {
                                return fakes::fold(c, $old);
                            }
                            0x001f_10f8 => return $old(c),
                            _ => {}
                        }
                    }
                    fake(c, $address);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));)*
            }
        };
    }

    gated_fakes!(
        (
            fake_0014dc80,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            fake_00146e98,
            ssx3_ee::s01::OVERRIDE_00146E98,
            ssx3_ee::s01::f_00146e98__generated,
            0x0014_6e98
        ),
        (
            fake_00148950,
            ssx3_ee::s01::OVERRIDE_00148950,
            ssx3_ee::s01::f_00148950__generated,
            0x0014_8950
        ),
        (
            fake_001484e0,
            ssx3_ee::s01::OVERRIDE_001484E0,
            ssx3_ee::s01::f_001484e0__generated,
            0x0014_84e0
        ),
        (
            fake_00148680,
            ssx3_ee::s01::OVERRIDE_00148680,
            ssx3_ee::s01::f_00148680__generated,
            0x0014_8680
        ),
        (
            fake_00148410,
            ssx3_ee::s01::OVERRIDE_00148410,
            ssx3_ee::s01::f_00148410__generated,
            0x0014_8410
        ),
        (
            fake_00148750,
            ssx3_ee::s01::OVERRIDE_00148750,
            ssx3_ee::s01::f_00148750__generated,
            0x0014_8750
        ),
        (
            fake_001488f0,
            ssx3_ee::s01::OVERRIDE_001488F0,
            ssx3_ee::s01::f_001488f0__generated,
            0x0014_88f0
        ),
        (
            fake_00148820,
            ssx3_ee::s01::OVERRIDE_00148820,
            ssx3_ee::s01::f_00148820__generated,
            0x0014_8820
        ),
        (
            fake_001485b0,
            ssx3_ee::s01::OVERRIDE_001485B0,
            ssx3_ee::s01::f_001485b0__generated,
            0x0014_85b0
        ),
        (
            fake_00317670,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_0039d860,
            ssx3_ee::s13::OVERRIDE_0039D860,
            ssx3_ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            fake_00417828,
            ssx3_ee::s15::OVERRIDE_00417828,
            ssx3_ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            fake_003a0c50,
            ssx3_ee::s13::OVERRIDE_003A0C50,
            ssx3_ee::s13::f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            fake_002c26d0,
            ssx3_ee::s08::OVERRIDE_002C26D0,
            ssx3_ee::s08::f_002c26d0__generated,
            0x002c_26d0
        ),
        (
            fake_003a0e90,
            ssx3_ee::s13::OVERRIDE_003A0E90,
            ssx3_ee::s13::f_003a0e90__generated,
            0x003a_0e90
        ),
        (
            fake_0039c428,
            ssx3_ee::s13::OVERRIDE_0039C428,
            ssx3_ee::s13::f_0039c428__generated,
            0x0039_c428
        ),
        (
            fake_00398380,
            ssx3_ee::s13::OVERRIDE_00398380,
            ssx3_ee::s13::f_00398380__generated,
            0x0039_8380
        ),
        (
            fake_003983f0,
            ssx3_ee::s13::OVERRIDE_003983F0,
            ssx3_ee::s13::f_003983f0__generated,
            0x0039_83f0
        ),
        (
            fake_0020eb50,
            ssx3_ee::s05::OVERRIDE_0020EB50,
            ssx3_ee::s05::f_0020eb50__generated,
            0x0020_eb50
        ),
        (
            fake_00391fb0,
            ssx3_ee::s12::OVERRIDE_00391FB0,
            ssx3_ee::s12::f_00391fb0__generated,
            0x0039_1fb0
        ),
        (
            fake_003177f0,
            ssx3_ee::s10::OVERRIDE_003177F0,
            ssx3_ee::s10::f_003177f0__generated,
            0x0031_77f0
        ),
        (
            fake_003dca40,
            ssx3_ee::s14::OVERRIDE_003DCA40,
            ssx3_ee::s14::f_003dca40__generated,
            0x003d_ca40
        ),
        (
            fake_003dc9f8,
            ssx3_ee::s14::OVERRIDE_003DC9F8,
            ssx3_ee::s14::f_003dc9f8__generated,
            0x003d_c9f8
        ),
        (
            fake_001e94e0,
            ssx3_ee::s04::OVERRIDE_001E94E0,
            ssx3_ee::s04::f_001e94e0__generated,
            0x001e_94e0
        ),
        (
            fake_001e9540,
            ssx3_ee::s04::OVERRIDE_001E9540,
            ssx3_ee::s04::f_001e9540__generated,
            0x001e_9540
        ),
        (
            fake_001e91f8,
            ssx3_ee::s04::OVERRIDE_001E91F8,
            ssx3_ee::s04::f_001e91f8__generated,
            0x001e_91f8
        ),
        (
            fake_001e9220,
            ssx3_ee::s04::OVERRIDE_001E9220,
            ssx3_ee::s04::f_001e9220__generated,
            0x001e_9220
        ),
        (
            fake_001e9290,
            ssx3_ee::s04::OVERRIDE_001E9290,
            ssx3_ee::s04::f_001e9290__generated,
            0x001e_9290
        ),
        (
            fake_001f10f8,
            ssx3_ee::s04::OVERRIDE_001F10F8,
            ssx3_ee::s04::f_001f10f8__generated,
            0x001f_10f8
        ),
        (
            fake_0021e750,
            ssx3_ee::s05::OVERRIDE_0021E750,
            ssx3_ee::s05::f_0021e750__generated,
            0x0021_e750
        ),
        (
            fake_0021e7a8,
            ssx3_ee::s05::OVERRIDE_0021E7A8,
            ssx3_ee::s05::f_0021e7a8__generated,
            0x0021_e7a8
        ),
    );

    fn fill_words(c: &mut Cpu, r: &mut Rng, address: u32, bytes: u32) {
        for off in (0..bytes).step_by(4) {
            let v = r.next_u32();
            c.bus.write32(address + off, v);
        }
    }

    /// Branches: the texture table empty, one entry or two; the unrolled reset and both element
    /// records; the rider loop with zero riders, none qualifying, one qualifying (`A2 == 1`) and
    /// two qualifying (`A2 != 1`); the 0x477000 / 0x477b40 layout paths, the getters' out-vectors
    /// (position, size, scale), the unit-scale copy, the two alignment paths and the two
    /// LoadMeterAssets calls; both fonts, the single textures, the 26-key and 5x3 texture loops;
    /// the two renderer virtual getters (nonnegative and negative 64-bit results, including
    /// low-word sign-bit cases); all option language values 0..7 (including the no-write 4..7
    /// case); the 23/54 height count branches and the rounding increment; the 41/18 width
    /// branches; the four Font_MeasureText calls; the random icon choice 0/1 and the three
    /// HUD_SetIconText calls; both locale lookups, UStr_FromEscapedAscii, UStr_sprintf and
    /// HUD_SetIconTextW; unwinds at calls 0..129 (seed % 6 == 5).
    fn init_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x4e31_3906_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(SEED, seed ^ entry);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(MODE, 1);
        c.bus.write32(KNOB, 0);
        c.bus.write32(LAST_CAT, 0);
        c.bus.write32(LAST_INDEX, 0);
        c.bus.write32(
            UNWIND_AT,
            if seed % 3 != 2 {
                u32::MAX
            } else {
                (seed / 3) % 251
            },
        );
        for off in (0..0x4000).step_by(4) {
            c.bus.write32(difftest::SP - 0x4000 + off, 0);
        }
        for off in (0..0x4000).step_by(4) {
            c.bus.write32(JOURNAL + off, 0);
        }
        fill_words(c, &mut r, HUD_THIS, 0xd00);
        put(c, HUD_THIS + 0x10, HUD_TEXOBJ);
        put(
            c,
            HUD_THIS + 0x430,
            sel(seed, 1, &[0x1111_2222u32, 0, 1, 0xdead_beef]),
        );
        fill_words(c, &mut r, HUD_TEXOBJ, 0x100);
        put(c, HUD_TEXOBJ + 8, HUD_FONTSET);
        put(c, HUD_TEXOBJ + 0x58, HUD_TEXSET);
        fill_words(c, &mut r, HUD_FONTSET, 0x100);
        fill_words(c, &mut r, HUD_TEXSET, 0x100);
        fill_words(c, &mut r, HUD_TEXINFO, 0x100);
        fill_words(c, &mut r, HUD_FONT, 0x100);
        fill_words(c, &mut r, HUD_FONT2, 0x100);
        fill_words(c, &mut r, HUD_WORLD, 0x100);
        fill_words(c, &mut r, HUD_MANAGER, 0x100);
        set_gp(c, GP_WORLD, HUD_WORLD);
        put(c, HUD_WORLD + 0x84, HUD_MANAGER);
        put(c, HUD_WORLD + 0x8c, HUD_LOCALE);
        put(c, HUD_MANAGER + 0xc, HUD_RIDERS);
        fill_words(c, &mut r, HUD_LOCALE, 0x200);
        fill_words(c, &mut r, HUD_LOCALE_VT, 0x200);
        put(c, HUD_LOCALE + 4, HUD_LOCALE_VT);
        let delta = [0i16, 4, -4, 8, -8][(r.next_u32() % 5) as usize];
        c.bus.write16(HUD_LOCALE_VT + 0x20, delta as u16);
        c.bus.write16(HUD_LOCALE_VT + 0x22, 0);
        put(c, HUD_LOCALE_VT + 0x24, VIRT_LOCALE);
        fill_words(c, &mut r, HUD_RENDERER, 0x1200);
        fill_words(c, &mut r, HUD_RENDERER_VT, 0x300);
        set_gp(c, GP_RENDERER, HUD_RENDERER);
        put(c, HUD_RENDERER + 0x10d8, HUD_RENDERER_VT);
        let delta = [0i16, 4, -4, 8][(r.next_u32() % 4) as usize];
        c.bus.write16(HUD_RENDERER_VT + 0x1c0, delta as u16);
        c.bus.write16(HUD_RENDERER_VT + 0x1c2, 0);
        put(c, HUD_RENDERER_VT + 0x1c4, VIRT_RENDERER1);
        let delta = [0i16, 4, -4, 8][(r.next_u32() % 4) as usize];
        c.bus.write16(HUD_RENDERER_VT + 0x1c8, delta as u16);
        c.bus.write16(HUD_RENDERER_VT + 0x1ca, 0);
        put(c, HUD_RENDERER_VT + 0x1cc, VIRT_RENDERER2);
        fill_words(c, &mut r, HUD_RIDERS, 0x200);
        // The AI has two players at most: the typed body halts past its table.
        let count = sel(seed, 2, &[0u32, 1, 2, 2, 1, 2, 0, 2, 1, 2]);
        put(c, HUD_RIDERS + 0x7c, count);
        for i in 0..4u32 {
            let obj = HUD_ROBJECTS + 0x100 * i;
            let sub = HUD_SUBOBJECTS + 0x900 * i;
            fill_words(c, &mut r, obj, 0x100);
            fill_words(c, &mut r, sub, 0x900);
            put(c, HUD_RIDERS + 0x40 + 4 * i, obj);
            put(c, obj + 0x18, sub);
            put(c, sub + 0x6c0, HUD_RIDER_VT);
            let qual = i < count && ((seed >> (i + 3)) & 1 != 0);
            put(c, sub + 0x87c, if qual { 1 } else { 0 });
        }
        fill_words(c, &mut r, HUD_RIDER_VT, 0x200);
        let delta = [0i16, 4, -4, 8][(r.next_u32() % 4) as usize];
        c.bus.write16(HUD_RIDER_VT + 0x38, delta as u16);
        c.bus.write16(HUD_RIDER_VT + 0x3a, 0);
        put(c, HUD_RIDER_VT + 0x3c, VIRT_RIDER);
        fill_words(c, &mut r, HUD_WIDE_TEXT, 0x400);
        let table_mode = seed % 4;
        put(c, TEXTURE_TABLE, if table_mode == 0 { 0 } else { 1 });
        put(c, TEXTURE_TABLE + 4, r.next_u32() | 1);
        put(
            c,
            TEXTURE_TABLE + 0x24,
            if table_mode == 2 || table_mode == 3 {
                1
            } else {
                0
            },
        );
        put(c, TEXTURE_TABLE + 0x28, r.next_u32() | 1);
        put(c, TEXTURE_TABLE + 0x48, 0);
        for i in 0..26u32 {
            put(c, TEXTURE_KEYS_A + 4 * i, r.next_u32() | 1);
        }
        for i in 0..15u32 {
            put(c, TEXTURE_KEYS_B + 4 * i, r.next_u32() | 1);
        }
        let lang = (seed % 8) as u32;
        let first = (lang << 22) | (r.next_u32() & 0x003f_ffff);
        put(c, OPTION_BLOCK, first);
        for i in 1..(0x288 / 4) {
            put(c, OPTION_BLOCK + 4 * i, r.next_u32());
        }
        set_arg(c, 0, wide(HUD_THIS, seed, 3));
        layout_elements(c, seed);
        // Odd seeds: the player objects' `_vb$6cRider` words typed, their blocks wrong.
        if seed % 2 == 1 {
            for i in 0..4u32 {
                difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(
                    c,
                    HUD_ROBJECTS + 0x100 * i + PLAYER_RIDER,
                );
            }
        }
    }

    /// The layout elements the typed body reads for real (the getters are not faked): the two
    /// rider-panel layouts (position, size and scale, alignment bytes) and the four bar sizes
    /// (halfwords picked so the 23/54 and 41/18 branches are all reached).
    fn layout_elements(c: &mut Cpu, seed: u32) {
        const SIZES: [i16; 14] = [50, 54, 77, 78, 100, 105, 120, 140, 23, 0, 96, -1, -5, 41];
        const WIDTHS: [i16; 12] = [10, 30, 40, 41, 42, 60, -5, 0, 100, 23, 18, 200];
        let pick = |k: u32, list: &[i16]| list[digit(seed, 700 + k, list.len())] as u16;
        for (k, base) in [0x0047_7000u32, 0x0047_7b40].into_iter().enumerate() {
            let k = k as u32 * 8;
            c.bus.write16(base, pick(k, &SIZES));
            c.bus.write16(base + 2, pick(k + 1, &SIZES));
            c.bus.write16(base + 4, pick(k + 2, &WIDTHS));
            c.bus.write16(base + 6, pick(k + 3, &SIZES));
            let scale = [0.5f32, 1.0, 2.0, 0.0, -1.0, 1.5][digit(seed, 720 + k, 6)];
            c.bus.write32(base + 8, scale.to_bits());
            let scale = [0.5f32, 1.0, 2.0, 0.0, -1.0, 1.5][digit(seed, 721 + k, 6)];
            c.bus.write32(base + 0xc, scale.to_bits());
            c.bus.write8(base + 0x20, digit(seed, 730 + k, 4) as u8);
            c.bus.write8(base + 0x21, digit(seed, 731 + k, 4) as u8);
        }
        for (k, base) in [0x0047_6940u32, 0x0047_7480].into_iter().enumerate() {
            c.bus.write16(base + 6, pick(10 + k as u32, &SIZES));
        }
        for (k, base) in [0x0047_7048u32, 0x0047_7b88].into_iter().enumerate() {
            c.bus.write16(base + 4, pick(20 + k as u32, &WIDTHS));
        }
    }

    #[test]
    fn hud1p_init_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s04::f_001e9ad0__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn typed(c: &mut Cpu) {
            c_ov_state_hud1p_init_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        // The old body's `HUD_AlignElemPos` runs for real: its own entry is not compared, the
        // alignment helpers it calls are.
        fn map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
            if r[0] as u32 == 0x001f_10f8 {
                fakes::Map::Drop(0)
            } else {
                fakes::kernel_map(c, r)
            }
        }
        let skip = [difftest::SP - 0x4000..difftest::SP - 0x1000];
        fakes::boundary_mapped(
            old,
            typed,
            7530,
            &|c, seed| init_setup(c, seed, 0x001e_9ad0),
            map,
            &skip,
        );
    }
}
