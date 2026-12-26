//! n43: `cOVStateHUD1P_Update` (0x1ea930), the 1P HUD's per-frame update, as typed Rust, and
//! `cOVStateHUD1P_DrawProgressMeter` (0x20eda0, typed in `festatesmisc_5`).
//!
//! The HUD object (`this`) and the HUD players inside it (`this + 0x48`, 0x8c bytes each) are
//! persistent guest state that register-level code still reads: their fields keep their
//! addresses and are reached through the named offsets of [`hud`] and [`player`]. Everything
//! the old body kept on its stack frame is a Rust value: the game mode, the BE mode, the
//! score-attack flag, the clock kind, the two scale out-vectors (owned results of
//! `HUD_GetElemScale`), the text widths (owned results of `Font_MeasureText`), the settings
//! copy (only its first word is read), the sprintf results (written as bytes plus NUL into the
//! HUD's score buffers) and the BE interface. Calls into code that is not typed stay address
//! bridges that pass every lane the old body defined; the label blocks and the event-delivery
//! back edges of the old body are plain loops.
//!
//! Not reproduced on purpose: cycle charges, the event checks at loop back edges, the saved
//! registers and the 0x3b0-byte frame, the 0x288-byte copy of the BE settings (the body reads
//! its first word), register leftovers (`v0` is left alone), the argument registers the
//! callees `BELibrary_GetInstance`/`SsxAudioSystem_GetInstance` ignore.
//!
//! Tick rate: the steps the timers and fades add are `.lit4` entries (they follow the rate);
//! the clock's round-up of a started second uses `tick::rate`, and the ten-second warning blink
//! `tick::ticks_from_frames60(600)`, as the old body did.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification; the adapter is in
//! the test-only `CANDIDATES`.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::hud_elements::elem_scale_value;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, T0, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::race::{Ai, GameModule, read_hud_fx, read_metrix, read_rider};
use ssx3_game_render::text_draw::measure_text_value;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};
use ssx3_game_sys::softfp::fixunssfsi;

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Layouts, addresses and constants.

/// `cOVStateHUD1P` fields (byte offsets into `this`).
mod hud {
    /// The 0x8c-byte HUD player entries.
    pub const PLAYERS: u32 = 0x48;
    /// The race-over style pulse: flag, phase and timer.
    pub const PULSE: u32 = 0x160;
    pub const PULSE_PHASE: u32 = 0x164;
    pub const PULSE_TIMER: u32 = 0x168;
    /// The clock split: hours, minutes, seconds and hundredths.
    pub const HOURS: u32 = 0x17c;
    pub const MINUTES: u32 = 0x180;
    pub const SECONDS: u32 = 0x184;
    pub const HUNDREDTHS: u32 = 0x188;
    pub const MISSION: u32 = 0x18c;
    /// The music ticker: timer, the two alphas and the lines (0x68 bytes each: 0x60 text bytes,
    /// the measured width at `+0x60`, the height at `+0x64`).
    pub const TICKER_TIMER: u32 = 0x190;
    pub const TICKER_IN: u32 = 0x194;
    pub const TICKER_OUT: u32 = 0x198;
    pub const TICKER_LINES: u32 = 0x19c;
    pub const LINE_SIZE: u32 = 0x68;
    pub const LINE_WIDTH: u32 = 0x60;
    pub const LINE_HEIGHT: u32 = 0x64;
    pub const TICKER_INDEX: u32 = 0x3a4;
    pub const TICKER_LAST: u32 = 0x3a8;
    pub const TICKER_BOX_WIDTH: u32 = 0x3ac;
    pub const TICKER_BOX_HEIGHT: u32 = 0x3b0;
    pub const TICKER_STATE: u32 = 0x3b4;
    /// The element fade: value, kind (0x50 = none) and its argument.
    pub const FADE: u32 = 0x3c0;
    pub const FADE_KIND: u32 = 0x3c4;
    pub const FADE_VALUE: u32 = 0x3c8;
    /// The element mask.
    pub const MASK: u32 = 0x3cc;
    /// The last-ten-seconds pulse of the clock.
    pub const WARN: u32 = 0x3d0;
    /// Words that hold the meter pulse back.
    pub const PULSE_HOLD_A: u32 = 0x3d4;
    pub const PULSE_HOLD_B: u32 = 0x3d8;
    /// The trick-score readout: three entries of 0x18 bytes (text 0x10, the rider slot, the
    /// right-aligned offset) and the widest text.
    pub const SCORE: u32 = 0x3dc;
    pub const SCORE_STRIDE: u32 = 0x18;
    pub const SCORE_SLOT: u32 = 0x3ec;
    pub const SCORE_OFFSET: u32 = 0x3f0;
    pub const SCORE_WIDEST: u32 = 0x424;
    /// The two fonts.
    pub const FONT_A: u32 = 0x428;
    pub const FONT_B: u32 = 0x42c;
    /// The icon text toggle and the icon.
    pub const ICON_TOGGLE: u32 = 0x55c;
    pub const ICON: u32 = 0x560;
    /// The wide-message flag half word and fade.
    pub const WIDE_FLAG: u32 = 0x944;
    pub const WIDE_FADE: u32 = 0xa44;
    /// The blink phase.
    pub const BLINK: u32 = 0xc94;
}

/// One HUD player entry (`this + 0x48 + 0x8c * slot`).
mod player {
    pub const SIZE: u32 = 0x8c;
    pub const ID: u32 = 0x00;
    pub const SHOWN_RIDER: u32 = 0x44;
    pub const FADE_RIDER: u32 = 0x48;
    pub const FADE_POSITION: u32 = 0x4c;
    pub const COLOUR: u32 = 0x54;
    pub const FADE_MESSAGE: u32 = 0x64;
    pub const FADE_TRICK: u32 = 0x68;
    pub const WIDE_KIND: u32 = 0x6c;
    pub const FADE_WIDE: u32 = 0x70;
    pub const SCORE_HELD: u32 = 0x74;
    pub const FADE_SCORE: u32 = 0x78;
    pub const TARGET: u32 = 0x7c;
    pub const FLAGS: u32 = 0x80;
    pub const FLAGS_B: u32 = 0x84;
    pub const STATE: u32 = 0x88;
}

/// Globals through `gp`.
const WORLD: i32 = -0x848;
const SCRIPT_ENGINE: i32 = -0x84c;
const HUD_FLAGS: i32 = -0x6a0;
const METER_ENABLED: i32 = -0x994;
const INTRO_TEXT: i32 = -0xe74;
const ICON_TEXTS: i32 = -0xf20;
const ICON_POSITION: i32 = 0x1e60;
const WSCRIPT: i32 = 0xce8;

/// The BE settings block (`0x535bc8`): the mode byte at `+0x48`, the path byte at `+0x49`, the
/// sub-mode byte at `+0x4a`; the element mask by sub-mode (`0x478078`).
const BE_STATE: u32 = 0x0053_5bc8;
const BE_MODE: u32 = BE_STATE + 0x48;
const BE_PATH: u32 = BE_STATE + 0x49;
const BE_SUB_MODE: u32 = BE_STATE + 0x4a;
const MASK_TABLE: u32 = 0x0047_8078;
/// The word `0x534b30` and the settings copy source (`0x535610`).
const PATH_WORD: u32 = 0x0053_4b30;
const SETTINGS: u32 = 0x0053_5610;
/// The show flags word whose bit 9 turns the count-down off.
const SHOW_FLAGS: u32 = 0x0053_08d0;
/// The element definitions the two fonts are scaled by.
const TICKER_ELEMENT: u32 = 0x0047_7120;
const SCORE_ELEMENT: u32 = 0x0047_6bec;
/// The score thresholds: slot bytes (`0x536708`, one per word) and thresholds (`0x536640`).
const SCORE_SLOTS: u32 = 0x0053_6708;
const SCORE_THRESHOLDS: u32 = 0x0053_6640;
const SCORE_FORMAT: u32 = 0x004a_2138;
/// The colour records the message kinds copy into a player.
const COLOURS: [u32; 4] = [0x004c_8428, 0x004c_8448, 0x004c_8468, 0x004c_8488];

/// Callees that are still register-level.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_PROFILE_CALL: u32 = 0x0014_5e68;
const IS_HUD_ALLOWED: u32 = 0x0027_92e0;
const IS_MISSION_TYPE2_ACTIVE: u32 = 0x0030_b8c0;
const IS_HUD_MESSAGE_ACTIVE: u32 = 0x0011_7400;
const ALL_PLAYERS_FINISHED: u32 = 0x0012_a250;
const GAME_MODE_HANDLER: u32 = 0x0023_8590;
const SSX_AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const SONG_TITLE: u32 = 0x002b_40f0;
const SONG_ARTIST: u32 = 0x002b_4120;
const SONG_ALBUM: u32 = 0x002b_4150;
const FIND_LINE_BREAK: u32 = 0x0039_2430;
const STRCPY: u32 = 0x0041_66f4;
const HUD_SET_ICON_TEXT: u32 = 0x001e_94e0;
const UPDATE_RACE_PROGRESS: u32 = 0x0020_ed20;

const fn bits(value: u32) -> FpuF32 {
    FpuF32(value)
}
const MINUS_ONE: FpuF32 = bits(0xbf80_0000);
const HALF: FpuF32 = bits(0x3f00_0000);
const TWO: FpuF32 = bits(0x4000_0000);
const TWO_HALF: FpuF32 = bits(0x4020_0000);
const FIVE: FpuF32 = bits(0x40a0_0000);
const EIGHT: FpuF32 = bits(0x4100_0000);
const FORTY: FpuF32 = bits(0x4220_0000);
const HUNDRED: FpuF32 = bits(0x42c8_0000);
const LINE_LIMIT: FpuF32 = bits(0x4396_0000);

// ---------------------------------------------------------------------------------------------
// Helpers.

/// `lw`, as an unsigned word.
/// The game module behind the application object (`world + 0x84`).
fn game_module(c: &mut Cpu, world: u32) -> u32 {
    w(c, world + 0x84)
}

/// The AI manager (`GameModule.ai`) of the game module behind `world`.
fn race_ai(c: &mut Cpu, world: u32) -> u32 {
    let race = game_module(c, world);
    c.read_object::<GameModule, _>(race, |g| g.ai)
}

/// A value read from the typed AI manager behind `world`.
fn ai_read<T>(c: &mut Cpu, world: u32, f: impl FnOnce(&Ai) -> T) -> T {
    let ai = race_ai(c, world);
    c.read_object::<Ai, _>(ai, f)
}

fn w(c: &mut Cpu, address: u32) -> u32 {
    c.lw(address) as u32
}

/// `lw`, as a signed word.
fn wi(c: &mut Cpu, address: u32) -> i32 {
    c.lw(address) as i32
}

/// `lwc1`.
fn fl(c: &mut Cpu, address: u32) -> FpuF32 {
    FpuF32(c.lw(address) as u32)
}

/// A HUD effect's id (`cHUDFX::ID`; 0x34 in a free slot), duration and elapsed time.
fn fx_timing(c: &mut Cpu, object: u32) -> (u32, FpuF32, FpuF32) {
    read_hud_fx(c, object, |x| {
        (
            x.id as u32,
            FpuF32::from_f32(x.max_decay),
            FpuF32::from_f32(x.cur_decay),
        )
    })
}

/// The font's base scale (`cFont::BaseScale`).
fn font_base_scale(c: &mut Cpu, font: u32) -> [FpuF32; 2] {
    read_font(c, font, |f| f.base_scale).map(FpuF32::from_f32)
}

/// Set the font's effective scale (`cFont::Scale`).
fn set_font_scale(c: &mut Cpu, font: u32, scale: [FpuF32; 2]) {
    with_font(c, font, |f| f.scale = scale.map(FpuF32::to_f32));
}

/// Set the font's shadow offset (`cFont::ShadowOffset`).
fn set_font_shadow_offset(c: &mut Cpu, font: u32, x: FpuF32, y: FpuF32) {
    with_font(c, font, |f| f.shadow_offset = [x.to_f32(), y.to_f32()]);
}

/// `swc1`.
fn fw(c: &mut Cpu, address: u32, value: FpuF32) {
    c.sw(address, value.0 as u64);
}

/// `gp + offset`.
fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, as an unsigned word.
fn gpw(c: &mut Cpu, offset: i32) -> u32 {
    let address = gp_at(c, offset);
    w(c, address)
}

/// `lwc1 gp+offset` (a `.lit4` constant).
fn gpf(c: &mut Cpu, offset: i32) -> FpuF32 {
    let address = gp_at(c, offset);
    fl(c, address)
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

/// Read-modify-write of the element mask.
fn edit_mask(c: &mut Cpu, this: u32, edit: impl FnOnce(u32) -> u32) {
    let mask = w(c, this + hud::MASK);
    c.sw(this + hud::MASK, edit(mask) as u64);
}

/// Read-modify-write of a word.
fn edit_word(c: &mut Cpu, address: u32, edit: impl FnOnce(u32) -> u32) {
    let value = w(c, address);
    c.sw(address, edit(value) as u64);
}

/// Copy `len` bytes (the old body's `ldl`/`ldr` + `sdl`/`sdr` pairs): all read before any write.
fn copy_bytes(c: &mut Cpu, source: u32, destination: u32, len: u32) {
    let bytes: Vec<u64> = (0..len).map(|i| c.lbu(source.wrapping_add(i))).collect();
    for (i, byte) in bytes.into_iter().enumerate() {
        c.sb(destination.wrapping_add(i as u32), byte);
    }
}

/// What `sprintf` stores: the bytes and the NUL.
fn put_string(c: &mut Cpu, address: u32, text: &[u8]) {
    for (i, &byte) in text.iter().enumerate() {
        c.sb(address.wrapping_add(i as u32), byte as u64);
    }
    c.sb(address.wrapping_add(text.len() as u32), 0);
}

/// `RiderMetrix_IsHUDMessageActive(metrix, message)`.
fn message_active(c: &mut Cpu, metrix: u64, message: u64) -> R<bool> {
    Ok(call(c, IS_HUD_MESSAGE_ACTIVE, &[metrix, message])? != 0)
}

/// The rider's `RaceRanking`, as the sign-extended word `lw` gave.
fn rider_ranking(c: &mut Cpu, rider: u32) -> u64 {
    read_rider(c, rider, |x| x.race_ranking) as i64 as u64
}

/// The rider's racer slot: virtual slot `0x38`/`0x3c` of the being at `rider + 0x6c0`.
fn rider_slot(c: &mut Cpu, rider: u32) -> R<u64> {
    let being = rider.wrapping_add(0x6c0);
    let table = w(c, being);
    let delta = c.lh(table.wrapping_add(0x38)) as u32;
    let target = w(c, table.wrapping_add(0x3c));
    call(c, target, &[sx(being.wrapping_add(delta))])
}

/// The measured width of `text` in `font` (`Font_MeasureText` with the font's own scale).
fn measure(c: &mut Cpu, font: u32, text: u32) -> FpuF32 {
    let scale = read_font(c, font, |f| f.scale).map(FpuF32::from_f32);
    measure_text_value(c, font, text, false, scale).1
}

/// The address of ticker line `index`.
fn line_at(this: u32, index: u32) -> u32 {
    (this + hud::TICKER_LINES).wrapping_add(index.wrapping_mul(hud::LINE_SIZE))
}

/// A fade stepped up to 1.0: `1.0 <= value` finishes it (-1.0 stored), otherwise it grows by
/// `step`, capped at 1.0 (both stores happen, as in the old body). Returns whether it finished.
fn fade_up(c: &mut Cpu, address: u32, value: FpuF32, step: FpuF32) -> bool {
    if FpuF32::ONE.le(value) {
        fw(c, address, MINUS_ONE);
        true
    } else {
        let next = value + step;
        fw(c, address, next);
        if FpuF32::ONE.lt(next) {
            fw(c, address, FpuF32::ONE);
        }
        false
    }
}

/// Subtracts `period` from the float stored at `address` while it stays above `period`.
fn wrap_stored(c: &mut Cpu, address: u32, period: FpuF32) {
    loop {
        let value = fl(c, address) - period;
        fw(c, address, value);
        if !period.lt(value) {
            break;
        }
    }
}

/// What the old body keeps in its frame for the whole call.
#[derive(Clone, Copy)]
struct Frame {
    /// The game mode object (`world + 0xc0`).
    game_mode: u32,
    /// The BE mode byte.
    be_mode: i32,
    /// Game mode 2 with BE mode 1 to 3.
    score_attack: bool,
}

// ---------------------------------------------------------------------------------------------
// cOVStateHUD1P_Update (0x001ea930).

/// `void cOVStateHUD1P_Update(cOVStateHUD1P* this)`: rebuilds the element mask from the game
/// mode, the BE settings, the race and the script engine; steps the HUD's timers and fades (blink
/// phase, music ticker, trick-score readout, mission timers, element and message fades, the
/// clock, the meter pulse); then, for each HUD player, turns the rider's active HUD messages
/// into flags and fade timers, and finally publishes bit 6 of the mask (`gp - 0x994`) and updates
/// the race progress bar. A suspended HUD (`gp - 0x6a0` bit 0) stops after the blink phase.
pub fn hud1p_update(c: &mut Cpu, this: u64) -> R<()> {
    let this = this as u32;
    let frame = element_mask(c, this)?;
    race_flags(c, this, frame)?;
    let mut clock = clock_kind(c, this, frame);
    blink_phase(c, this)?;
    if gpw(c, HUD_FLAGS) & 1 != 0 {
        return Ok(());
    }
    music_ticker(c, this)?;
    trick_readout(c, this, frame)?;
    let wscript = mission_timers(c, this, &mut clock)?;
    element_fade(c, this);
    wide_message_fade(c, this);
    run_clock(c, this, frame, clock, wscript)?;
    meter_pulse(c, this);
    viewport_mask(c, this);
    let (interface, race_over) = settings_and_race_over(c, this)?;
    hud_players(c, this, frame, interface, race_over)?;
    publish_meter(c, this)
}

/// `this + 0x3cc` keeps its 0x70000 bits and takes the mask of the BE sub-mode (`0x535c12`);
/// the game mode (`world + 0xc0`), the BE mode (`0x535c10`) and the score-attack flag (game mode
/// type 2 with BE mode 1 to 3) are read; game mode `+0x8c` adds 0x22 and removes 0x100.
fn element_mask(c: &mut Cpu, this: u32) -> R<Frame> {
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[instance, 0])?;
    let sub_mode = c.lb(BE_SUB_MODE) as u32;
    let table = w(c, MASK_TABLE.wrapping_add(sub_mode << 2));
    let kept = w(c, this + hud::MASK) & 0x7_0000;
    let world = gpw(c, WORLD);
    let mut mask = table | kept;
    c.sw(this + hud::MASK, mask as u64);
    let game_mode = w(c, world + 0xc0);
    let be_mode = c.lb(BE_MODE) as i32;
    let mut score_attack = false;
    if w(c, game_mode) == 2 {
        score_attack = !(2 < sx(be_mode.wrapping_sub(1) as u32));
    }
    if w(c, game_mode + 0x8c) != 0 {
        mask = (mask | 0x22) & !0x100;
        c.sw(this + hud::MASK, mask as u64);
    }
    Ok(Frame {
        game_mode,
        be_mode,
        score_attack,
    })
}

/// Two or more racers: the position display (bit 0, clear 0x30), and 0x8000000 unless the BE
/// path byte is 2 with `0x534b30` clear, or the BE mode is 0 or 5.
fn race_flags(c: &mut Cpu, this: u32, frame: Frame) -> R<()> {
    let world = gpw(c, WORLD);
    let (second, first) = ai_read(c, world, |a| {
        (a.computers_allocated as u32, a.players_allocated as u32)
    });
    if (first.wrapping_add(second) as i32) < 2 {
        return Ok(());
    }
    edit_mask(c, this, |m| (m | 1) & !0x30);
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[instance, 7])?;
    let quiet = c.lb(BE_PATH) as i32 == 2 && w(c, PATH_WORD) == 0;
    if !quiet && frame.be_mode != 0 && frame.be_mode != 5 {
        edit_mask(c, this, |m| m | 0x800_0000);
    }
    Ok(())
}

/// Outside BE mode 4 the clock kind is 1 (count-down) unless the race type is 6, which clears
/// the clock bits (0x30); other types than 5 clear bit 0.
fn clock_kind(c: &mut Cpu, this: u32, frame: Frame) -> u32 {
    if frame.be_mode == 4 {
        return 0;
    }
    let world = gpw(c, WORLD);
    let race_type = ai_read(c, world, |a| a.state as u32);
    if race_type == 6 {
        edit_mask(c, this, |m| m & !0x30);
        return 0;
    }
    if race_type != 5 {
        edit_mask(c, this, |m| m & !1);
    }
    1
}

/// The blink phase: advances by a `.lit4` step and wraps to [0, 1] while the HUD is allowed
/// (`gp - 0x6a0` bit 3 clear, script engine not in state 2, `ScriptEngine_IsHUDAllowed`), else -1.
fn blink_phase(c: &mut Cpu, this: u32) -> R<()> {
    let flags = gpw(c, HUD_FLAGS);
    let engine_at = gp_at(c, SCRIPT_ENGINE);
    let engine = c.lw(engine_at);
    let mut allowed = flags & 8 == 0;
    if allowed {
        allowed = w(c, (engine as u32) + 0x550) != 2;
    }
    if allowed {
        allowed = call(c, IS_HUD_ALLOWED, &[engine])? != 0;
    }
    let address = this + hud::BLINK;
    if !allowed {
        fw(c, address, MINUS_ONE);
        return Ok(());
    }
    let phase = fl(c, address);
    if !FpuF32::ZERO.le(phase) {
        fw(c, address, FpuF32::ZERO);
        return Ok(());
    }
    let step = gpf(c, -0x576c);
    let next = phase + step;
    fw(c, address, next);
    if FpuF32::ONE.lt(next) {
        wrap_stored(c, address, FpuF32::ONE);
    }
    Ok(())
}

/// The music ticker (mask 0x10000): the timer runs through fade-in, hold and fade-out (alphas at
/// `+0x194`/`+0x198`); a negative timer lays out the "now playing" lines.
fn music_ticker(c: &mut Cpu, this: u32) -> R<()> {
    let mask = w(c, this + hud::MASK);
    if mask & 0x1_0000 == 0 {
        return Ok(());
    }
    let timer = fl(c, this + hud::TICKER_TIMER);
    if timer.lt(FpuF32::ZERO) {
        return ticker_layout(c, this);
    }
    let zero = FpuF32::ZERO;
    let step = gpf(c, -0x5758);
    let first = gpf(c, -0x5754);
    let timer = timer + step;
    fw(c, this + hud::TICKER_TIMER, timer);
    if timer.lt(first) {
        fw(c, this + hud::TICKER_OUT, zero);
        fw(c, this + hud::TICKER_IN, timer * TWO_HALF);
        return Ok(());
    }
    let second = gpf(c, -0x5750);
    if timer.lt(second) {
        let out = (timer - first) * TWO_HALF;
        fw(c, this + hud::TICKER_IN, FpuF32::ONE);
        fw(c, this + hud::TICKER_OUT, out);
        return Ok(());
    }
    let third = gpf(c, -0x574c);
    if timer.lt(third) {
        fw(c, this + hud::TICKER_OUT, FpuF32::ONE);
        fw(c, this + hud::TICKER_IN, FpuF32::ONE);
        return Ok(());
    }
    let fourth = gpf(c, -0x5748);
    if timer.lt(fourth) {
        let out = (timer - third) * TWO_HALF;
        fw(c, this + hud::TICKER_IN, FpuF32::ONE);
        fw(c, this + hud::TICKER_OUT, FpuF32::ONE - out);
        return Ok(());
    }
    if timer.lt(EIGHT) {
        let fade = (timer - fourth) * TWO_HALF;
        fw(c, this + hud::TICKER_OUT, zero);
        fw(c, this + hud::TICKER_IN, FpuF32::ONE - fade);
        return Ok(());
    }
    c.sw(this + hud::TICKER_STATE, 0xf000_0000);
    c.sw(this + hud::MASK, (mask & !0x1_0000) as u64);
    fw(c, this + hud::TICKER_TIMER, MINUS_ONE);
    fw(c, this + hud::TICKER_OUT, zero);
    fw(c, this + hud::TICKER_IN, zero);
    c.sw(this + hud::TICKER_INDEX, 0);
    c.sw(this + hud::TICKER_LAST, 0);
    Ok(())
}

/// Lays out the ticker: both fonts take the element's scale (the first font a little more), the
/// lines are "now playing" (font B), the song title wrapped at 300 units, the artist and the
/// album (font A) with their widths and heights, and the box takes the widest line.
fn ticker_layout(c: &mut Cpu, this: u32) -> R<()> {
    let zero = FpuF32::ZERO;
    fw(c, this + hud::TICKER_TIMER, zero);
    fw(c, this + hud::TICKER_IN, zero);
    fw(c, this + hud::TICKER_OUT, zero);
    c.sw(this + hud::TICKER_INDEX, 0);
    c.sw(this + hud::TICKER_LAST, 0);
    let [scale_x, scale_y] = elem_scale_value(c, TICKER_ELEMENT);

    let font_b = w(c, this + hud::FONT_B);
    let base = font_base_scale(c, font_b);
    set_font_scale(c, font_b, [base[0] * scale_x, base[1] * scale_y]);
    let k = gpf(c, -0x5768);
    let scaled = [scale_x * k, scale_y * k];
    let font_a = w(c, this + hud::FONT_A);
    let base = font_base_scale(c, font_a);
    set_font_scale(c, font_a, [base[0] * scaled[0], base[1] * scaled[1]]);
    let font_b = w(c, this + hud::FONT_B);
    set_font_shadow_offset(c, font_b, zero, zero);
    let font_a = w(c, this + hud::FONT_A);
    set_font_shadow_offset(c, font_a, zero, zero);
    let font_a = w(c, this + hud::FONT_A);
    let (height, base) = read_font(c, font_a, |f| (f.max_char_height, f.base_scale));
    let size = FpuF32::from_i32(height);
    let base_y = FpuF32::from_f32(base[1]);
    let line_height = ((size * base_y) * scale_y) * k;

    let audio = call(c, SSX_AUDIO_GET_INSTANCE, &[])? as u32;
    let mut widest = zero;
    let mut total;

    // Line 0: the fixed "now playing" text, in font B.
    let index = w(c, this + hud::TICKER_INDEX);
    let intro_at = gp_at(c, INTRO_TEXT);
    let intro = c.lw(intro_at);
    call(c, STRCPY, &[sx(line_at(this, index)), intro])?;
    let font_b = w(c, this + hud::FONT_B);
    let right = measure(c, font_b, line_at(this, index));
    let width_at = |index: u32| line_at(this, index) + hud::LINE_WIDTH;
    let height_at = |index: u32| line_at(this, index) + hud::LINE_HEIGHT;
    fw(c, width_at(index), right);
    let stored = fl(c, width_at(index));
    if widest.lt(stored) {
        widest = stored;
    }
    let gap = gpf(c, -0x5764);
    total = gap;
    fw(c, height_at(index), gap);
    let index = index.wrapping_add(1);
    c.sw(this + hud::TICKER_INDEX, index as u64);

    // The title, wrapped.
    let songs = audio.wrapping_add(0x118);
    let mut rest = call(c, SONG_TITLE, &[sx(songs), u64::MAX])?;
    let last = loop {
        let index = w(c, this + hud::TICKER_INDEX);
        let font_a = w(c, this + hud::FONT_A);
        c.f[12] = FpuF32::from_f32(read_font(c, font_a, |f| f.scale[0])).0;
        c.f[13] = LINE_LIMIT.0;
        let next = call(
            c,
            FIND_LINE_BREAK,
            &[sx(font_a), rest, sx(line_at(this, index)), 0x60],
        )?;
        let font_a = w(c, this + hud::FONT_A);
        let right = measure(c, font_a, line_at(this, index));
        fw(c, width_at(index), right);
        let stored = fl(c, width_at(index));
        if widest.lt(stored) {
            widest = stored;
        }
        fw(c, height_at(index), line_height);
        let stored = fl(c, height_at(index));
        c.sw(this + hud::TICKER_INDEX, index.wrapping_add(1) as u64);
        total = total + stored;
        rest = next;
        if next == 0 {
            break index;
        }
    };
    c.sw(this + hud::TICKER_LAST, last as u64);
    let extra = gpf(c, -0x5760);
    total = total + extra;
    let stored = fl(c, height_at(last));
    fw(c, height_at(last), stored + extra);

    // The artist, then the album.
    for song in [SONG_ARTIST, SONG_ALBUM] {
        let index = w(c, this + hud::TICKER_INDEX);
        let text = call(c, song, &[sx(songs), u64::MAX])?;
        call(c, STRCPY, &[sx(line_at(this, index)), text])?;
        let font_a = w(c, this + hud::FONT_A);
        let right = measure(c, font_a, line_at(this, index));
        fw(c, width_at(index), right);
        let stored = fl(c, width_at(index));
        if widest.lt(stored) {
            widest = stored;
        }
        fw(c, height_at(index), line_height);
        let stored = fl(c, height_at(index));
        c.sw(this + hud::TICKER_INDEX, index.wrapping_add(1) as u64);
        total = total + stored;
    }
    finish_ticker(c, this, widest, total)
}

/// The box takes the widest line plus 40 and the summed heights plus a `.lit4` margin; both fonts
/// go back to their base scale (y times 1.0) with a (2, 2) shadow.
fn finish_ticker(c: &mut Cpu, this: u32, widest: FpuF32, total: FpuF32) -> R<()> {
    let margin = gpf(c, -0x575c);
    fw(c, this + hud::TICKER_BOX_WIDTH, widest + FORTY);
    fw(c, this + hud::TICKER_BOX_HEIGHT, total + margin);
    for field in [hud::FONT_B, hud::FONT_A] {
        let font = w(c, this + field);
        let base = font_base_scale(c, font);
        set_font_scale(c, font, [base[0], base[1] * FpuF32::ONE]);
    }
    for field in [hud::FONT_B, hud::FONT_A] {
        let font = w(c, this + field);
        set_font_shadow_offset(c, font, TWO, TWO);
    }
    Ok(())
}

/// The trick-score readout (mask 0x10): the next of the three score thresholds as text in the
/// HUD's score buffers (`this + 0x3dc`, 0x18 bytes each) with their right-aligned offsets.
fn trick_readout(c: &mut Cpu, this: u32, frame: Frame) -> R<()> {
    if w(c, this + hud::MASK) & 0x10 == 0 {
        return Ok(());
    }
    let world = gpw(c, WORLD);
    let entry = ai_read(c, world, |a| a.players[0]);
    let rider = w(c, entry + 0x18);
    let metrix = read_rider(c, rider, |x| x.metrix);
    let mut score = read_metrix(c, metrix, |x| x.totals.total_points);
    if frame.score_attack {
        let slot = rider_slot(c, rider)?;
        let bonus = call(c, GAME_MODE_HANDLER, &[sx(frame.game_mode), slot, 0])?;
        score = score.wrapping_add(bonus as i32);
    }

    let [scale_x, scale_y] = elem_scale_value(c, SCORE_ELEMENT);
    let font = w(c, this + hud::FONT_B);
    let base = font_base_scale(c, font);
    set_font_scale(c, font, [base[0] * scale_x, base[1] * scale_y]);
    c.sw(this + hud::SCORE_WIDEST, 0);
    let mut table = SCORE_SLOTS;
    for k in 0..3u32 {
        let text = this + hud::SCORE + hud::SCORE_STRIDE * k;
        let slot_at = this + hud::SCORE_SLOT + hud::SCORE_STRIDE * k;
        let width_at = this + hud::SCORE_OFFSET + hud::SCORE_STRIDE * k;
        let index = c.lb(table) as u32;
        let threshold = wi(c, SCORE_THRESHOLDS.wrapping_add(index << 2));
        let shown;
        if score < threshold {
            c.sw(slot_at, u64::MAX);
            table = table.wrapping_add(4);
            shown = threshold;
        } else {
            let current = w(c, entry + 0x18);
            let slot = rider_slot(c, current)?;
            c.sw(slot_at, slot);
            shown = score;
            score = -1;
        }
        let digits = sprintf_guest_format(c, SCORE_FORMAT, &[Arg::Int(sx(shown as u32))]);
        put_string(c, text, &digits);
        let font = w(c, this + hud::FONT_B);
        let right = measure(c, font, text);
        fw(c, width_at, right);
        let widest = fl(c, this + hud::SCORE_WIDEST);
        if widest.lt(right) {
            fw(c, this + hud::SCORE_WIDEST, right);
        }
    }
    for k in 0..3u32 {
        let width_at = this + hud::SCORE_OFFSET + hud::SCORE_STRIDE * k;
        let width = fl(c, width_at);
        let widest = fl(c, this + hud::SCORE_WIDEST);
        fw(c, width_at, widest - width);
    }
    Ok(())
}

/// The mission timers (the script manager at `gp + 0xce8` with a mission, `+0x2a0 != -1`, of
/// type 2): flags 0x400000 and up from the mission's fields; a `+0x1c` timer makes the clock
/// kind 2. Returns the script manager.
fn mission_timers(c: &mut Cpu, this: u32, clock: &mut u32) -> R<u32> {
    let wscript = gpw(c, WSCRIPT);
    let mission = w(c, wscript + 0x2a0);
    if mission == u32::MAX {
        return Ok(wscript);
    }
    if call(c, IS_MISSION_TYPE2_ACTIVE, &[sx(wscript)])? == 0 {
        return Ok(wscript);
    }
    c.sw(this + hud::MISSION, sx(mission));
    let mask = (w(c, this + hud::MASK) | 0x40_0000) & !0x80;
    c.sw(this + hud::MASK, mask as u64);
    if w(c, wscript + 0x4) != 0 {
        c.sw(this + hud::MASK, ((mask | 0x400) & !0x302) as u64);
    }
    if w(c, wscript + 0x10) != 0 {
        edit_mask(c, this, |m| m | 0x800);
    }
    if w(c, wscript + 0x28) != 0 {
        edit_mask(c, this, |m| m | 0x1000);
    }
    if w(c, wscript + 0x34) != 0 {
        edit_mask(c, this, |m| m | 0x6000);
    }
    if c.lw(wscript + 0x1c) != 0 {
        *clock = 2;
    }
    Ok(wscript)
}

/// The element fade `this + 0x3c0` of the element kind `this + 0x3c4` (0x50 = none): done
/// clears the fade and the kind.
fn element_fade(c: &mut Cpu, this: u32) {
    if w(c, this + hud::FADE_KIND) == 0x50 {
        return;
    }
    let value = fl(c, this + hud::FADE);
    let step = gpf(c, -0x5744);
    if fade_up(c, this + hud::FADE, value, step) {
        c.sw(this + hud::FADE, 0);
        c.sw(this + hud::FADE_KIND, 0x50);
    }
}

/// The wide-message fade `this + 0xa44` (mask 0x20000): done clears the message.
fn wide_message_fade(c: &mut Cpu, this: u32) {
    if w(c, this + hud::MASK) & 0x2_0000 == 0 {
        return;
    }
    let value = fl(c, this + hud::WIDE_FADE);
    let step = gpf(c, -0x5740);
    if fade_up(c, this + hud::WIDE_FADE, value, step) {
        let mask = w(c, this + hud::MASK);
        c.sh(this + hud::WIDE_FLAG, 0);
        c.sw(this + hud::MASK, (mask & !0x2_0000) as u64);
    }
}

/// The clock: the remaining time from the race (kind 1) or the mission (kind 2), split into
/// h/m/s/hundredths at `this + 0x17c`, and the last-ten-seconds pulse `this + 0x3d0`.
fn run_clock(c: &mut Cpu, this: u32, frame: Frame, kind: u32, wscript: u32) -> R<()> {
    if kind == 0 {
        return Ok(());
    }
    let before = w(c, this + hud::MASK);
    c.sw(this + hud::MASK, (before | 4) as u64);
    let (ticks, countdown) = if kind == 1 {
        let world = gpw(c, WORLD);
        let mut ticks = ai_read(c, world, |a| a.event_timer_tick);
        let mut countdown = false;
        if w(c, frame.game_mode + 0x88) != 0 {
            countdown = (wi(c, SHOW_FLAGS) >> 9) & 1 == 0;
        }
        if countdown {
            // The limit (an unsigned word) in ticks, rounded down to whole 60-tick units.
            let mode = w(c, world + 0xc0);
            let limit = w(c, mode + 0x78);
            let float = if (limit as i32) < 0 {
                let half = FpuF32::from_i32(((limit & 1) | (limit >> 1)) as i32);
                half + half
            } else {
                FpuF32::from_i32(limit as i32)
            };
            let factor = gpf(c, -0x573c);
            let whole = fixunssfsi((float * factor).0);
            ticks = whole.wrapping_mul(0x3c).wrapping_sub(ticks as u32) as i32;
        }
        (ticks, countdown)
    } else {
        let ticks = wi(c, wscript + 0x20);
        c.sw(this + hud::MASK, (before | 0xc) as u64);
        (ticks, w(c, wscript + 0x24) >> 31 != 0)
    };
    clock_display(c, this, countdown, ticks);
    Ok(())
}

/// Splits `ticks` into the clock words (a started second counts as whole while counting down)
/// and steps the warning pulse of the last ten seconds.
fn clock_display(c: &mut Cpu, this: u32, countdown: bool, ticks: i32) {
    if ticks <= 0 {
        for field in [hud::HOURS, hud::MINUTES, hud::SECONDS, hud::HUNDREDTHS] {
            c.sw(this + field, 0);
        }
    } else {
        let per_tick = gpf(c, -0x5738);
        let exact = FpuF32::from_i32(ticks) * per_tick;
        let mut seconds = exact.to_i32();
        if w(c, this + hud::MASK) & 8 != 0 {
            let whole = FpuF32::from_i32(seconds);
            let hundredths = ((exact - whole) * HUNDRED).to_i32();
            c.sw(this + hud::HUNDREDTHS, hundredths as u32 as u64);
        } else {
            c.sw(this + hud::HUNDREDTHS, 0);
            if countdown {
                // Whether ticks are left over after the whole seconds: the seconds go back to
                // ticks of this rate (60 at 60).
                let rate = ssx3_game_base::tick::rate(c);
                let left = ticks.wrapping_sub((seconds as u32).wrapping_mul(rate) as i32);
                if 0 < left {
                    seconds = seconds.wrapping_add(1);
                }
            }
        }
        c.sw(this + hud::HOURS, seconds.wrapping_div(3600) as u32 as u64);
        let rest = seconds.wrapping_rem(3600);
        c.sw(this + hud::MINUTES, rest.wrapping_div(60) as u32 as u64);
        c.sw(this + hud::SECONDS, rest.wrapping_rem(60) as u32 as u64);
    }

    // The clock blinks in its last 600 60 Hz frames (10 s); `ticks` counts ticks.
    let warn = ssx3_game_base::tick::ticks_from_frames60(c, 600) as i64 + 1;
    let address = this + hud::WARN;
    if !countdown || (ticks as i64) >= warn {
        fw(c, address, MINUS_ONE);
    } else if ticks <= 0 {
        fw(c, address, HALF);
    } else {
        let phase = fl(c, address);
        if phase.lt(FpuF32::ZERO) {
            fw(c, address, FpuF32::ZERO);
        } else {
            let step = gpf(c, -0x5734);
            let next = phase + step;
            fw(c, address, next);
            if FpuF32::ONE.lt(next) {
                wrap_stored(c, address, FpuF32::ONE);
            }
        }
    }
}

/// The meter pulse (`this + 0x160`: flag, `+0x164` phase, `+0x168` timer; mask 0x80000): runs
/// while neither hold word is set; the timer ends at 5.0 and clears the pulse.
fn meter_pulse(c: &mut Cpu, this: u32) {
    if w(c, this + hud::PULSE) == 0
        || w(c, this + hud::PULSE_HOLD_A) != 0
        || w(c, this + hud::PULSE_HOLD_B) != 0
    {
        return;
    }
    let phase = fl(c, this + hud::PULSE_PHASE);
    let step = gpf(c, -0x5730);
    let next = phase + step;
    edit_mask(c, this, |m| m | 0x8_0000);
    fw(c, this + hud::PULSE_PHASE, next);
    if FpuF32::ONE.lt(next) {
        let mut rest = next - FpuF32::ONE;
        while FpuF32::ONE.lt(rest) {
            rest = rest - FpuF32::ONE;
        }
        fw(c, this + hud::PULSE_PHASE, rest);
    }
    let timer = fl(c, this + hud::PULSE_TIMER);
    let done = if FIVE.le(timer) {
        fw(c, this + hud::PULSE_TIMER, MINUS_ONE);
        true
    } else {
        let step = gpf(c, -0x572c);
        let next = timer + step;
        fw(c, this + hud::PULSE_TIMER, next);
        if FIVE.lt(next) {
            fw(c, this + hud::PULSE_TIMER, FIVE);
        }
        false
    };
    if done {
        let mask = w(c, this + hud::MASK);
        c.sw(this + hud::PULSE, 0);
        c.sw(this + hud::PULSE_PHASE, 0);
        c.sw(this + hud::MASK, (mask & !0x8_0000) as u64);
        c.sw(this + hud::PULSE_TIMER, 0);
    }
}

/// With more than one viewport (`race manager + 0x84 -> +0x10`) the 0x1000000 bit goes.
fn viewport_mask(c: &mut Cpu, this: u32) {
    let world = gpw(c, WORLD);
    let race = game_module(c, world);
    let views = c.read_object::<GameModule, _>(race, |g| g.view_man);
    let count = c.lw(views + 0x10);
    if count >= 2 {
        edit_mask(c, this, |m| m & !0x100_0000);
    }
}

/// The BE interfaces, the settings block (`0x535610`: its first word's top bits 01 mean the race
/// is over) and the race-over mask. Returns the BE interface the HUD players ask about their
/// profiles and whether the race is over.
fn settings_and_race_over(c: &mut Cpu, this: u32) -> R<(u64, bool)> {
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[instance, 1])?;
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[instance, 4])?;
    let mut race_over = false;
    if w(c, SETTINGS) & 0xc000_0000 == 0x4000_0000 {
        race_over = true;
        let mask = w(c, this + hud::MASK);
        c.sw(this + hud::MASK, (mask & 0xf8ef_7fbf) as u64);
        if mask & 0x2000 == 0 {
            edit_mask(c, this, |m| m & !0x4000);
        }
    }
    let world = gpw(c, WORLD);
    let list = race_ai(c, world);
    if call(c, ALL_PLAYERS_FINISHED, &[sx(list)])? != 0 {
        edit_mask(c, this, |m| m & 0x17_0000);
    }
    Ok((interface, race_over))
}

/// The HUD players (`this + 0x48`, 0x8c bytes each, at most two while their id is not negative):
/// the rider's message flags, boost/trick meters and the element fades.
fn hud_players(c: &mut Cpu, this: u32, frame: Frame, interface: u64, race_over: bool) -> R<()> {
    let base = this + hud::PLAYERS;
    for field in [0xc8, 0xcc, 0xc4] {
        c.sw(this + field, 0);
    }
    let first = c.lw(base + player::ID);
    c.sw(this + 0xd0, 0);
    if (first as i64) < 0 {
        return Ok(());
    }
    // Set once a fade has been assigned to the element by one of the players.
    let mut element_set = false;
    let mut slot = 0u32;
    let mut entry = base;
    loop {
        hud_player(
            c,
            this,
            frame,
            entry,
            interface,
            race_over,
            &mut element_set,
        )?;
        slot += 1;
        if slot >= 2 {
            return Ok(());
        }
        entry = base + slot * player::SIZE;
        let id = c.lw(entry + player::ID);
        for field in [
            player::FLAGS,
            player::FLAGS_B,
            player::TARGET,
            player::STATE,
        ] {
            c.sw(entry + field, 0);
        }
        if (id as i64) < 0 {
            return Ok(());
        }
    }
}

/// The element fade the HUD takes from the mission and the first element objects of the rider's
/// metrics (a kind-0x34 tag means "none"); sets `element_set` when it starts one.
fn element_from_objects(c: &mut Cpu, this: u32, metrix: u64, element_set: &mut bool) {
    if *element_set {
        return;
    }
    let objects = sx(read_metrix(c, metrix as u32, |x| x.hu_dfx));
    let object = if objects == 0 {
        0
    } else {
        objects.wrapping_add(0xfd8) as u32
    };
    let (id, denominator, numerator) = fx_timing(c, object);
    if id != 0x34 && numerator.div(denominator).eq_s(FpuF32::ZERO) {
        c.sw(this + hud::FADE, 0);
        c.sw(this + hud::FADE_KIND, 8);
        *element_set = true;
        c.sw(this + hud::FADE_VALUE, 0);
    }
    if *element_set {
        return;
    }
    let objects = sx(read_metrix(c, metrix as u32, |x| x.hu_dfx));
    let object = if objects == 0 {
        0
    } else {
        objects.wrapping_add(0x1074) as u32
    };
    let (id, denominator, numerator) = fx_timing(c, object);
    if id != 0x34 {
        edit_mask(c, this, |m| m | 0x40_0000);
        if numerator.div(denominator).eq_s(FpuF32::ZERO) {
            c.sw(this + hud::FADE, 0);
            c.sw(this + hud::FADE_KIND, 0x3a);
            *element_set = true;
            let value = read_hud_fx(c, object, |x| x.display_int) as i64 as u64;
            c.sw(this + hud::FADE_VALUE, value);
        }
    }
}

/// One HUD player entry: the rider's message flags and states, the shown-rider, position, message,
/// trick, wide-message and score fades, and the element fade from the rider's metrics.
fn hud_player(
    c: &mut Cpu,
    this: u32,
    frame: Frame,
    p: u32,
    interface: u64,
    race_over: bool,
    element_set: &mut bool,
) -> R<()> {
    let world = gpw(c, WORLD);
    let id = w(c, p + player::ID);
    // `ai + 0x28 + id * 4`: the rider table; an index past it is a state the game never reaches.
    let Some(rider) = ai_read(c, world, |a| a.riders.get(id as usize).copied()) else {
        (c.hooks.fatal)(
            c,
            0x001e_a930,
            "cOVStateHUD1P_Update: HUD player id past the AI rider table",
        );
        return Err(Unwound);
    };
    if frame.score_attack {
        let slot = rider_slot(c, rider)?;
        let target = call(c, GAME_MODE_HANDLER, &[sx(frame.game_mode), slot, 0])?;
        c.sw(p + player::TARGET, target);
    }

    // Outside BE mode 4 a rider whose `+0x470` is not negative takes the state 1 or 2 (by
    // `+0x480`) and the plain flags: nothing else of this entry runs.
    if frame.be_mode != 4
        && FpuF32::ZERO.le(FpuF32::from_f32(read_rider(c, rider, |x| x.finish_time)))
    {
        let state = if read_rider(c, rider, |x| x.did_not_finish) != 0 {
            2
        } else {
            1
        };
        c.sw(p + player::STATE, state);
        c.sw(p + player::FLAGS, 0xffef_ffff);
        return Ok(());
    }

    // The BE profile flag.
    let id = c.lw(p + player::ID);
    let mut flagged = call(c, BE_PROFILE_CALL, &[interface, id, 1])? != 0;
    if !flagged {
        let id = c.lw(p + player::ID);
        flagged = call(c, BE_PROFILE_CALL, &[interface, id, 2])? != 0;
    }
    if flagged {
        edit_word(c, p + player::FLAGS, |f| f | 0x100_0000);
    }

    // The rider's HUD messages.
    let mask = w(c, this + hud::MASK);
    let metrix = read_rider(c, rider, |x| x.metrix) as i32 as i64 as u64;
    if mask & 0x10_0000 != 0 {
        let mut shown = false;
        if mask & 4 != 0
            && (message_active(c, metrix, 0x29)?
                || message_active(c, metrix, 0x2a)?
                || message_active(c, metrix, 0x2b)?)
        {
            edit_word(c, p + player::FLAGS, |f| f | 0x10_0000);
            shown = true;
        }
        if !shown {
            let state = if message_active(c, metrix, 0x33)? {
                Some(4)
            } else if w(c, this + hud::MASK) & 0x4000 != 0 && message_active(c, metrix, 0x32)? {
                Some(5)
            } else if message_active(c, metrix, 0x2c)? {
                Some(6)
            } else {
                None
            };
            if let Some(state) = state {
                c.sw(p + player::STATE, state);
            }
        }
    }
    if message_active(c, metrix, 0x31)? {
        let b = w(c, p + player::FLAGS_B);
        let flags = w(c, p + player::FLAGS);
        let state = c.lw(p + player::STATE) as i64;
        c.sw(p + player::FLAGS_B, (b | 0x80) as u64);
        c.sw(p + player::FLAGS, (flags | 0x840_0031) as u64);
        if state == 0 || state >= 4 {
            c.sw(p + player::STATE, 3);
        }
    }
    if message_active(c, metrix, 0xb)? || message_active(c, metrix, 0x21)? {
        edit_word(c, p + player::FLAGS, |f| f | 0x4000);
    }

    rider_fades(c, this, p, rider);
    message_fade(c, this, p, metrix)?;
    trick_fade(c, p, metrix);
    wide_fade(c, p, metrix);
    score_fade(c, this, frame, p, rider);
    element_from_objects(c, this, metrix, element_set);
    if race_over {
        edit_word(c, p + player::FLAGS_B, |f| f & 0xf8ef_7fbf);
    }
    Ok(())
}

/// The fades that follow the shown rider (mask bit 0, the position display): the rider fade
/// `+0x48` grows while the shown rider `+0x44` is the rider's `+0xec` and restarts when it
/// changes; the position fade `+0x4c` grows (and wraps at 2.0) once the rider is shown.
fn rider_fades(c: &mut Cpu, this: u32, p: u32, rider: u32) {
    let minus_one = MINUS_ONE;
    if w(c, this + hud::MASK) & 1 == 0 {
        if (c.lw(p + player::SHOWN_RIDER) as i64) >= 0 {
            fw(c, p + player::FADE_RIDER, minus_one);
            c.sw(p + player::SHOWN_RIDER, u64::MAX);
            fw(c, p + player::FADE_POSITION, minus_one);
        }
        return;
    }
    let current = rider_ranking(c, rider);
    let shown = c.lw(p + player::SHOWN_RIDER);
    if (shown as i64) >= 0 {
        let fade = fl(c, p + player::FADE_RIDER);
        if FpuF32::ZERO.le(fade) {
            let step = if current == 0 {
                gpf(c, -0x5724)
            } else {
                gpf(c, -0x5728)
            };
            fade_up(c, p + player::FADE_RIDER, fade, step);
        }
        let shown = c.lw(p + player::SHOWN_RIDER);
        let current = rider_ranking(c, rider);
        if shown != current {
            c.sw(p + player::FADE_RIDER, 0);
        }
    }
    let current = rider_ranking(c, rider);
    c.sw(p + player::SHOWN_RIDER, current);
    if current != 0 {
        fw(c, p + player::FADE_POSITION, minus_one);
        return;
    }
    let position = fl(c, p + player::FADE_POSITION);
    if FpuF32::ZERO.le(position) {
        let step = gpf(c, -0x5720);
        let next = position + step;
        fw(c, p + player::FADE_POSITION, next);
        if TWO.lt(next) {
            wrap_stored(c, p + player::FADE_POSITION, TWO);
        }
    } else {
        c.sw(p + player::FADE_POSITION, 0);
    }
}

/// The rider's message object (`metrix + 0x1b0` then `+0x57c`; a tag word of 0x34 means none):
/// its kind picks the player's colour, and a ratio of exactly 1.0 swaps the icon text while any
/// other ratio steps the message fade `+0x64`.
fn message_fade(c: &mut Cpu, this: u32, p: u32, metrix: u64) -> R<()> {
    let objects = sx(read_metrix(c, metrix as u32, |x| x.hu_dfx));
    let object = if objects == 0 {
        0
    } else {
        objects.wrapping_add(0x57c) as u32
    };
    let (id, denominator, numerator) = fx_timing(c, object);
    if id == 0x34 {
        fw(c, p + player::FADE_MESSAGE, MINUS_ONE);
        return Ok(());
    }
    let kind = read_hud_fx(c, object, |x| x.data) as i64;
    let source = if kind < 5 {
        COLOURS[0]
    } else if kind < 10 {
        COLOURS[1]
    } else if kind == 10 {
        COLOURS[2]
    } else {
        COLOURS[3]
    };
    copy_bytes(c, source, p + player::COLOUR, 16);
    let ratio = numerator.div(denominator);
    if ratio.eq_s(FpuF32::ONE) {
        fw(c, p + player::FADE_MESSAGE, MINUS_ONE);
        let toggle = wi(c, this + hud::ICON_TOGGLE).wrapping_add(1);
        let toggle = toggle.wrapping_rem(2);
        c.sw(this + hud::ICON_TOGGLE, toggle as u32 as u64);
        let table = gp_at(c, ICON_TEXTS).wrapping_add((toggle as u32) << 2);
        let text = c.lw(table);
        let font = c.lw(this + hud::FONT_A);
        let position = gp_at(c, ICON_POSITION);
        call(
            c,
            HUD_SET_ICON_TEXT,
            &[sx(this + hud::ICON), text, font, sx(position)],
        )?;
        return Ok(());
    }
    let fade = fl(c, p + player::FADE_MESSAGE);
    if fade.lt(FpuF32::ZERO) {
        fw(c, p + player::FADE_MESSAGE, FpuF32::ONE);
    } else {
        let c3 = gpf(c, -0x571c);
        let c2 = gpf(c, -0x5718);
        let c1 = gpf(c, -0x5714);
        let delay = (FpuF32::ONE - ratio) * c2 + c3;
        let next = fade + c1.div(delay);
        fw(c, p + player::FADE_MESSAGE, next);
        if TWO.lt(next) {
            let mut rest = next - TWO;
            while TWO.lt(rest) {
                rest = rest - TWO;
            }
            fw(c, p + player::FADE_MESSAGE, rest);
        }
    }
    let metrix_word = metrix;
    if !(message_active(c, metrix_word, 0)?
        || message_active(c, metrix_word, 0x21)?
        || message_active(c, metrix_word, 0xb)?)
    {
        edit_word(c, p + player::FLAGS_B, |f| f | 0x200_0000);
    }
    Ok(())
}

/// The trick fade `+0x68` from the rider's second message object (`+0x618`).
fn trick_fade(c: &mut Cpu, p: u32, metrix: u64) {
    let objects = sx(read_metrix(c, metrix as u32, |x| x.hu_dfx));
    let object = if objects == 0 {
        0
    } else {
        objects.wrapping_add(0x618) as u32
    };
    if fx_timing(c, object).0 == 0x34 {
        fw(c, p + player::FADE_TRICK, MINUS_ONE);
        return;
    }
    let fade = fl(c, p + player::FADE_TRICK);
    if fade.lt(FpuF32::ZERO) {
        fw(c, p + player::FADE_TRICK, HALF);
        return;
    }
    let step = gpf(c, -0x5710);
    let next = fade + step;
    fw(c, p + player::FADE_TRICK, next);
    if FpuF32::ONE.lt(next) {
        wrap_stored(c, p + player::FADE_TRICK, FpuF32::ONE);
    }
}

/// The wide-message fade `+0x70` and kind `+0x6c` from the rider's third message object
/// (`+0x9c`).
fn wide_fade(c: &mut Cpu, p: u32, metrix: u64) {
    let objects = sx(read_metrix(c, metrix as u32, |x| x.hu_dfx));
    let object = if objects == 0 {
        0
    } else {
        objects.wrapping_add(0x9c) as u32
    };
    if fx_timing(c, object).0 == 0x34 {
        let kind = c.lw(p + player::WIDE_KIND);
        if (kind as i64) < 0 {
            return;
        }
        fw(c, p + player::FADE_WIDE, MINUS_ONE);
        c.sw(p + player::WIDE_KIND, u64::MAX);
        return;
    }
    let fade = fl(c, p + player::FADE_WIDE);
    let kind = read_hud_fx(c, object, |x| x.data) as i64 as u64;
    if FpuF32::ZERO.le(fade) {
        let step = gpf(c, -0x570c);
        fade_up(c, p + player::FADE_WIDE, fade, step);
    }
    let shown = c.lw(p + player::WIDE_KIND);
    if (shown as i64) >= 0 && shown != kind {
        c.sw(p + player::FADE_WIDE, 0);
    }
    c.sw(p + player::WIDE_KIND, kind);
}

/// The score fade `+0x78` and its hold `+0x74` (mask 0x20): the hold starts when the rider's
/// score reaches the game mode's target and ends when it falls below again.
fn score_fade(c: &mut Cpu, this: u32, frame: Frame, p: u32, rider: u32) {
    let fade_at = p + player::FADE_SCORE;
    let hold_at = p + player::SCORE_HELD;
    if w(c, this + hud::MASK) & 0x20 == 0 {
        if c.lw(hold_at) == 0 || c.lw(frame.game_mode + 0x8c) != 0 {
            return;
        }
        c.sw(hold_at, 0);
        fw(c, fade_at, MINUS_ONE);
        return;
    }
    let fade = fl(c, fade_at);
    let metrix = read_rider(c, rider, |x| x.metrix);
    let score = read_metrix(c, metrix, |x| x.totals.total_points);
    let target = wi(c, frame.game_mode + 0x7c);
    if FpuF32::ZERO.le(fade) {
        let step = gpf(c, -0x5708);
        fade_up(c, fade_at, fade, step);
        return;
    }
    if c.lw(hold_at) == 0 {
        if score < target {
            return;
        }
        c.sw(fade_at, 0);
        c.sw(hold_at, 1);
        return;
    }
    if score < target {
        c.sw(hold_at, 0);
        fw(c, fade_at, MINUS_ONE);
    }
}

/// Clears 0x100000 unless an element fades, publishes bit 6 of the mask to `gp - 0x994` and
/// updates the race progress bar.
fn publish_meter(c: &mut Cpu, this: u32) -> R<()> {
    if w(c, this + hud::FADE_KIND) != 0x50 {
        edit_mask(c, this, |m| m & !0x10_0000);
    }
    let mask = w(c, this + hud::MASK);
    let address = gp_at(c, METER_ENABLED);
    c.sw(address, ((mask >> 6) & 1) as u64);
    call(c, UPDATE_RACE_PROGRESS, &[])?;
    Ok(())
}

/// The adapter: `void cOVStateHUD1P_Update(this)`.
pub fn hud1p_update_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    if hud1p_update(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// Authored adapters, installed by tests only (address, adapter, name).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[];

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x001e_a930, hud1p_update_a, "cOVStateHUD1P_Update")];

/// Boundary test of `cOVStateHUD1P_Update` (its own fixture range, gate word and magic).
///
/// The register-level callees are hooked by fakes that log their call and answer from the call
/// index; the producers the typed body does natively (`HUD_GetElemScale`, `Font_MeasureText`,
/// `sprintf`, `__fixunssfsi`) run real code on the old side inside `fakes::fold`, so both sides
/// do the same work and the whole-RAM diff checks their effects. The fakes of callees that take
/// no float argument zero `f12`/`f13` before logging (the typed body leaves them alone).
#[cfg(test)]
mod update_tests {
    use super::*;
    use crate::difftest::{self, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2};
    use std::ptr::addr_of_mut;

    const DATA: u32 = 0x01b4_0000;
    const GATE: u32 = 0x01b4_f000;
    const MAGIC: u32 = 0x4e43_f009;
    const COUNT: u32 = DATA;
    const SEED: u32 = DATA + 4;
    const LINE_N: u32 = DATA + 8;
    const MAX_CALLS: u32 = 400;

    const HUD: u32 = DATA + 0x1000;
    const FONT_A_OBJ: u32 = DATA + 0x2000;
    const FONT_B_OBJ: u32 = DATA + 0x2100;
    const GLYPHS: u32 = DATA + 0x2200;
    const WORLD_OBJ: u32 = DATA + 0x2a00;
    const RACE: u32 = DATA + 0x2b00;
    const VIEWS: u32 = DATA + 0x2b80;
    const LIST: u32 = DATA + 0x2c00;
    const GMODE: u32 = DATA + 0x2d00;
    const ENGINE: u32 = DATA + 0x2e00;
    const ENTRY: u32 = DATA + 0x2f00;
    const WSC: u32 = DATA + 0x3000;
    const AUDIO: u32 = DATA + 0x3400;
    const INSTANCE: u32 = DATA + 0x3800;
    const STRINGS: u32 = DATA + 0x3a00;
    const INTRO: u32 = STRINGS;
    const TITLE: u32 = STRINGS + 0x40;
    const ARTIST: u32 = STRINGS + 0x80;
    const ALBUM: u32 = STRINGS + 0xc0;
    const BREAK_TEXT: u32 = STRINGS + 0x100;
    const RIDER_VT: u32 = DATA + 0x4000;
    const RIDERS: u32 = DATA + 0x6000;
    const METRIX: u32 = DATA + 0x7800;
    const OBJECTS: u32 = DATA + 0x8400;
    const RIDER_COUNT: u32 = 3;

    const GET_AI_INDEX: u32 = 0x0014_06c0;

    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    fn pick_f(seed: u32, k: u32, list: &[f32]) -> u32 {
        list[digit(seed, k, list.len())].to_bits()
    }

    fn put_f(c: &mut Cpu, address: u32, value: f32) {
        c.bus.write32(address, value.to_bits());
    }

    fn fill_random(c: &mut Cpu, r: &mut Rng, address: u32, bytes: u32) {
        for k in (0..bytes).step_by(4) {
            c.bus.write32(address + k, r.next_u32());
        }
    }

    fn put_text(c: &mut Cpu, address: u32, text: &[u8]) {
        for (i, &b) in text.iter().enumerate() {
            c.bus.write8(address + i as u32, b);
        }
        c.bus.write8(address + text.len() as u32, 0);
    }

    /// Logs the call (a fake: result and registers come from `fake_det`); the float registers
    /// are zeroed first for callees that take no float.
    fn log_call(c: &mut Cpu, target: u32, floats: bool) -> u32 {
        let n = c.bus.read32(COUNT);
        assert!(n < MAX_CALLS, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        if !floats {
            c.f[12] = 0;
            c.f[13] = 0;
        }
        fakes::fake_call(c, target);
        n + 1
    }

    /// `percent` in a hundred: from the seed, the call index and a salt.
    fn chance(c: &mut Cpu, n: u32, salt: u64, percent: u64) -> u64 {
        let seed = c.bus.read32(SEED) as u64;
        (fakes::mix(seed << 24 ^ (n as u64) << 8 ^ salt) % 100 < percent) as u64
    }

    macro_rules! fake {
        ($name:ident, $old:path, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back($c, fakes::prev_cell($name), $old);
                }
                $body
            }
        };
    }

    fake!(fake_instance, ssx3_ee::s01::f_0014dc80__generated, |c| {
        log_call(c, 0x0014_dc80, false);
        c.g[V0][0] = sx(INSTANCE);
    });
    fake!(fake_interface, ssx3_ee::s01::f_0014dd58__generated, |c| {
        log_call(c, 0x0014_dd58, false);
    });
    fake!(fake_profile, ssx3_ee::s01::f_00145e68__generated, |c| {
        let n = log_call(c, 0x0014_5e68, false);
        c.g[V0][0] = chance(c, n, 0x45, 40);
    });
    fake!(fake_get_ai, ssx3_ee::s01::f_001406c0__generated, |c| {
        let n = log_call(c, GET_AI_INDEX, false);
        let seed = c.bus.read32(SEED) as u64;
        c.g[V0][0] = fakes::mix(seed << 16 ^ n as u64) % 5;
    });
    fake!(fake_message, ssx3_ee::s00::f_00117400__generated, |c| {
        let id = c.g[A1][0];
        let n = log_call(c, 0x0011_7400, false);
        let percent = if id == 0x31 { 60 } else { 35 };
        c.g[V0][0] = chance(c, n, 0x1000 + id, percent);
    });
    fake!(fake_finished, ssx3_ee::s00::f_0012a250__generated, |c| {
        let n = log_call(c, 0x0012_a250, false);
        c.g[V0][0] = chance(c, n, 0x12, 25);
    });
    fake!(fake_icon_text, ssx3_ee::s04::f_001e94e0__generated, |c| {
        log_call(c, 0x001e_94e0, false);
    });
    fake!(fake_progress, ssx3_ee::s05::f_0020ed20__generated, |c| {
        log_call(c, 0x0020_ed20, false);
    });
    fake!(fake_handler, ssx3_ee::s06::f_00238590__generated, |c| {
        let n = log_call(c, 0x0023_8590, false);
        let seed = c.bus.read32(SEED) as u64;
        c.g[V0][0] = fakes::mix(seed << 16 ^ (n as u64) << 4 ^ 9) % 400;
    });
    fake!(fake_allowed, ssx3_ee::s07::f_002792e0__generated, |c| {
        let n = log_call(c, 0x0027_92e0, false);
        c.g[V0][0] = chance(c, n, 0x27, 80);
    });
    fake!(fake_audio, ssx3_ee::s07::f_0028b180__generated, |c| {
        log_call(c, 0x0028_b180, false);
        c.g[V0][0] = sx(AUDIO);
    });
    fake!(fake_title, ssx3_ee::s08::f_002b40f0__generated, |c| {
        log_call(c, 0x002b_40f0, false);
        c.g[V0][0] = sx(TITLE);
    });
    fake!(fake_artist, ssx3_ee::s08::f_002b4120__generated, |c| {
        log_call(c, 0x002b_4120, false);
        c.g[V0][0] = sx(ARTIST);
    });
    fake!(fake_album, ssx3_ee::s08::f_002b4150__generated, |c| {
        log_call(c, 0x002b_4150, false);
        c.g[V0][0] = sx(ALBUM);
    });
    fake!(fake_mission, ssx3_ee::s10::f_0030b8c0__generated, |c| {
        let n = log_call(c, 0x0030_b8c0, false);
        c.g[V0][0] = chance(c, n, 0x30, 65);
    });

    // `Font_FindLineBreak`: writes a short NUL-terminated line to `a2`; the first `seed % 2`
    // calls return a rest of the text, so the title wraps onto at most two lines.
    fake!(fake_line_break, ssx3_ee::s12::f_00392430__generated, |c| {
        let line = c.g[A2][0] as u32;
        log_call(c, 0x0039_2430, true);
        let n = c.bus.read32(LINE_N);
        c.bus.write32(LINE_N, n + 1);
        let seed = c.bus.read32(SEED);
        let text: &[u8] = [&b"Ab Cd"[..], &b"xy"[..]][(seed as usize / 2) % 2];
        put_text(c, line, text);
        c.g[V0][0] = if n < seed % 2 { sx(BREAK_TEXT) } else { 0 };
    });

    // `strcpy`: copies the source and its NUL.
    fake!(fake_strcpy, ssx3_ee::s15::f_004166f4__generated, |c| {
        let (dest, source) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        log_call(c, 0x0041_66f4, false);
        for k in 0..0x60u32 {
            let b = c.bus.read8(source.wrapping_add(k));
            c.bus.write8(dest.wrapping_add(k), b);
            if b == 0 {
                break;
            }
        }
        c.g[V0][0] = sx(dest);
    });

    // The producers the typed body does natively: real code, nothing recorded.
    fake!(fake_scale, ssx3_ee::s04::f_001e9290__generated, |c| {
        fakes::fold(c, ssx3_ee::s04::f_001e9290__generated);
    });
    fake!(fake_measure, ssx3_ee::s12::f_00391fb0__generated, |c| {
        fakes::fold(c, ssx3_ee::s12::f_00391fb0__generated);
    });
    fake!(fake_sprintf, ssx3_ee::s15::f_00417828__generated, |c| {
        fakes::fold(c, ssx3_ee::s15::f_00417828__generated);
    });
    fake!(fake_fixuns, ssx3_ee::s15::f_004139f8__generated, |c| {
        fakes::fold(c, ssx3_ee::s15::f_004139f8__generated);
    });

    thread_local! {
        static INSTALLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    macro_rules! hook_all {
        ($(($slot:path, $fake:ident)),* $(,)?) => {
            $(fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));)*
        };
    }

    fn install_fakes() {
        INSTALLED.with(|installed| {
            if installed.get() {
                return;
            }
            installed.set(true);
            hook_all!(
                (ssx3_ee::s01::OVERRIDE_0014DC80, fake_instance),
                (ssx3_ee::s01::OVERRIDE_0014DD58, fake_interface),
                (ssx3_ee::s01::OVERRIDE_00145E68, fake_profile),
                (ssx3_ee::s01::OVERRIDE_001406C0, fake_get_ai),
                (ssx3_ee::s00::OVERRIDE_00117400, fake_message),
                (ssx3_ee::s00::OVERRIDE_0012A250, fake_finished),
                (ssx3_ee::s04::OVERRIDE_001E94E0, fake_icon_text),
                (ssx3_ee::s04::OVERRIDE_001E9290, fake_scale),
                (ssx3_ee::s05::OVERRIDE_0020ED20, fake_progress),
                (ssx3_ee::s06::OVERRIDE_00238590, fake_handler),
                (ssx3_ee::s07::OVERRIDE_002792E0, fake_allowed),
                (ssx3_ee::s07::OVERRIDE_0028B180, fake_audio),
                (ssx3_ee::s08::OVERRIDE_002B40F0, fake_title),
                (ssx3_ee::s08::OVERRIDE_002B4120, fake_artist),
                (ssx3_ee::s08::OVERRIDE_002B4150, fake_album),
                (ssx3_ee::s10::OVERRIDE_0030B8C0, fake_mission),
                (ssx3_ee::s12::OVERRIDE_00392430, fake_line_break),
                (ssx3_ee::s12::OVERRIDE_00391FB0, fake_measure),
                (ssx3_ee::s15::OVERRIDE_004166F4, fake_strcpy),
                (ssx3_ee::s15::OVERRIDE_00417828, fake_sprintf),
                (ssx3_ee::s15::OVERRIDE_004139F8, fake_fixuns),
            );
        });
    }

    fn machine(c: &mut Cpu, seed: u32) -> Rng {
        let rng = fakes::machine(c, seed, 0x4e43_f009_0000_0000 ^ 0x1ea930, 0);
        install_fakes();
        difftest::elf_image(c);
        c.bus.write32(GATE, MAGIC);
        for k in (0..0x4000u32).step_by(4) {
            c.bus.write32(difftest::SP - 0x4000 + k, 0);
        }
        for word in [COUNT, SEED, LINE_N] {
            c.bus.write32(word, 0);
        }
        c.bus.write32(SEED, seed);
        rng
    }

    /// Two fonts sharing one glyph table: the printable ASCII characters with varying widths.
    fn fonts(c: &mut Cpu, seed: u32) {
        for k in 0..95u32 {
            let at = GLYPHS + 12 * k;
            let code = 0x20 + k;
            c.bus.write16(at, code as u16);
            c.bus.write8(at + 2, (4 + code % 5) as u8);
            c.bus.write8(at + 3, (8 + code % 3) as u8);
            c.bus.write8(at + 8, (5 + code % 4 + seed % 3) as u8);
            c.bus.write8(at + 9, (code % 3) as u8);
            c.bus.write8(at + 10, (code % 4) as u8);
        }
        for (font, line_height) in [(FONT_A_OBJ, 18u32), (FONT_B_OBJ, 24)] {
            c.bus.write32(font, 95);
            c.bus.write32(font + 4, GLYPHS);
            c.bus.write32(font + 8, 0);
            c.bus.write32(font + 0xc, 0x20);
            c.bus.write32(font + 0x10, 0x7e);
            c.bus.write32(font + 0x14, line_height);
            c.bus
                .write32(font + 0x28, pick_f(seed, font, &[0.0, 1.0, -1.5, 2.0]));
            put_f(c, font + 0x2c, 0.5);
            put_f(c, font + 0x30, 1.0);
            put_f(c, font + 0x34, 1.25);
            put_f(c, font + 0x38, 1.0 + (seed % 3) as f32);
            put_f(c, font + 0x3c, 1.5);
        }
    }

    /// The fixture of `cOVStateHUD1P_Update`: every game mode, BE mode and race type of the
    /// element mask (a random mask table), the blink phase (wrap, disallowed, suspended HUD),
    /// the music ticker in each phase and the layout (title wrapped onto one or two lines), the
    /// trick-score readout (each threshold, score attack or not), mission timers with every
    /// flag, element and message fades done and not done, the three clock kinds (race counting
    /// down or up, mission, none; the started-second round-up, the hundredths, the last ten
    /// seconds, a negative limit), the meter pulse, one or two viewports, race over or not, and
    /// one or two HUD players with every rider-message combination and fade state.
    fn setup_update(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed);
        let d = |k: u32, n: usize| digit(seed, k, n);
        let gp = c.g[GP][0] as u32;
        let at_gp = |offset: i32| gp.wrapping_add(offset as u32);

        // Globals.
        c.bus.write32(at_gp(-0x848), WORLD_OBJ);
        c.bus.write32(at_gp(-0x84c), ENGINE);
        c.bus.write32(at_gp(0xce8), WSC);
        c.bus.write32(at_gp(-0xe74), INTRO);
        c.bus.write32(at_gp(-0xf20), INTRO);
        c.bus.write32(at_gp(-0xf1c), TITLE);
        let flags = ((d(1, 4) == 0) as u32) << 3 | (d(2, 12) == 0) as u32;
        c.bus.write32(at_gp(-0x6a0), flags);
        c.bus.write32(at_gp(-0x994), r.next_u32());
        c.bus.write32(ENGINE + 0x550, [2, 1, 1, 0][d(3, 4)]);

        // The BE settings, the mask table, the show flags, the settings word.
        c.bus.write8(BE_MODE, [0, 1, 2, 3, 4, 5, 6][d(4, 7)]);
        c.bus.write8(BE_PATH, [0, 2, 2, 1][d(5, 4)]);
        c.bus.write8(BE_SUB_MODE, d(6, 8) as u8);
        c.bus.write32(PATH_WORD, d(7, 2) as u32);
        for k in 0..8u32 {
            let word = r.next_u32() & r.next_u32() | (r.next_u32() & 0x10010 & r.next_u32());
            c.bus.write32(MASK_TABLE + 4 * k, word);
        }
        c.bus
            .write32(SHOW_FLAGS, if d(8, 3) == 0 { 1 << 9 } else { 0 });
        let race_over = d(9, 3) == 0;
        c.bus.write32(
            SETTINGS,
            if race_over {
                0x4000_0000 | (r.next_u32() & 0x3fff_ffff)
            } else {
                r.next_u32()
            },
        );
        for k in 0..4u32 {
            c.bus.write32(
                SCORE_THRESHOLDS + 4 * k,
                [200, 2000, 20000, 200000][k as usize],
            );
        }
        for k in 0..3u32 {
            c.bus.write8(SCORE_SLOTS + 4 * k, ((seed + k) % 4) as u8);
        }

        // The world: race manager, list, game mode, views, script manager.
        c.bus.write32(WORLD_OBJ + 0x84, RACE);
        c.bus.write32(WORLD_OBJ + 0xc0, GMODE);
        c.bus.write32(RACE + 0xc, LIST);
        c.bus.write32(RACE + 0x84, VIEWS);
        c.bus.write32(VIEWS + 0x10, [1, 2, 4][d(10, 3)]);
        c.bus.write32(LIST, [5, 6, 3][d(11, 3)]);
        c.bus.write32(LIST + 0x7c, [0, 1, 2][d(12, 3)]);
        c.bus.write32(LIST + 0x80, [0, 1, 1][d(13, 3)]);
        let ticks = [-5i32, 0, 7, 61, 599, 600, 601, 3600, 3601, 7300, 100_000][d(14, 11)];
        c.bus.write32(LIST + 0xc, ticks as u32);
        c.bus.write32(LIST + 0x40, ENTRY);
        for i in 0..RIDER_COUNT {
            c.bus.write32(LIST + 0x28 + 4 * i, RIDERS + 0x800 * i);
        }
        c.bus.write32(ENTRY + 0x18, RIDERS);
        c.bus.write32(GMODE, [2, 2, 3][d(15, 3)]);
        c.bus.write32(
            GMODE + 0x78,
            [0, 1, 7000, 0x8000_0005, 216_000, 3601][d(16, 6)],
        );
        c.bus.write32(GMODE + 0x7c, [0, 100, 1000][d(17, 3)]);
        c.bus.write32(GMODE + 0x88, d(18, 2) as u32);
        c.bus.write32(GMODE + 0x8c, (d(19, 4) == 0) as u32);
        fill_random(c, &mut r, WSC, 0x40);
        c.bus.write32(WSC + 0x2a0, [u32::MAX, 3, 3, 9][d(20, 4)]);
        for field in [4, 0x10, 0x1c, 0x28, 0x34] {
            c.bus.write32(WSC + field, d(21 + field, 2) as u32);
        }
        c.bus
            .write32(WSC + 0x20, [-3i32, 0, 5, 700, 4000][d(22, 5)] as u32);
        c.bus.write32(WSC + 0x24, [0, 0x8000_0000][d(23, 2)]);

        // Strings and fonts.
        put_text(c, INTRO, b"Now Playing");
        put_text(c, TITLE, b"Some Long Song Title");
        put_text(c, ARTIST, b"The Band");
        put_text(c, ALBUM, b"First Album");
        put_text(c, BREAK_TEXT, b"rest");
        fonts(c, seed);
        c.bus.write32(HUD + 0x428, FONT_A_OBJ);
        c.bus.write32(HUD + 0x42c, FONT_B_OBJ);

        // The riders: being, its table, the metrics and the message objects.
        for i in 0..RIDER_COUNT {
            let rider = RIDERS + 0x800 * i;
            let vt = RIDER_VT + 0x80 * i;
            let metrix = METRIX + 0x400 * i;
            let objects = OBJECTS + 0x1200 * i;
            c.bus.write32(rider + 0x6c0, vt);
            c.bus.write16(vt + 0x38, (4 * ((seed + i) % 3)) as u16);
            c.bus.write32(vt + 0x3c, GET_AI_INDEX);
            c.bus.write32(rider + 0xec, [0, 3, 7][d(30 + i, 3)]);
            put_f(c, rider + 0x470, [-1.0, 0.0, 1.0][d(33 + i, 3)]);
            c.bus.write32(rider + 0x480, d(36 + i, 2) as u32);
            c.bus.write32(rider + 0x790, metrix);
            let score = [0, 150, 250, 2500, 25000, 300_000][d(39 + i, 6)];
            c.bus.write32(metrix + 0x198, score);
            c.bus
                .write32(metrix + 0x1b0, if d(42 + i, 16) == 0 { 0 } else { objects });
            for (k, object) in [0x57cu32, 0x618, 0x9c, 0xfd8, 0x1074]
                .into_iter()
                .enumerate()
            {
                let at = objects + object;
                c.bus.write32(at, [0x34, 0, 0][d(50 + i * 5 + k as u32, 3)]);
                put_f(c, at + 4, 4.0);
                put_f(c, at + 8, [0.0, 4.0, 2.0, 4.0][d(60 + i * 5 + k as u32, 4)]);
                c.bus.write32(
                    at + 0xc,
                    [2u32, 7, 10, 15, 0xffff_fffd][d(70 + i * 5 + k as u32, 5)],
                );
                c.bus.write32(at + 0x14, r.next_u32());
            }
        }

        // The colour records the message kinds copy.
        for table in COLOURS {
            fill_random(c, &mut r, table, 16);
        }

        // The HUD object: random words, then the fields with chosen values.
        fill_random(c, &mut r, HUD, 0xd00);
        c.bus.write32(HUD + 0x428, FONT_A_OBJ);
        c.bus.write32(HUD + 0x42c, FONT_B_OBJ);
        let fades = [-1.0, 0.0, 0.3, 0.99, 1.0, 1.5, 1.99, 2.0, 2.5, 4.99, 5.0];
        let one_fades = [-1.0, 0.0, 0.5, 0.995, 1.0, 1.2];
        let mask_bits = (r.next_u32() & r.next_u32()) | (r.next_u32() & 0x7_0000);
        c.bus.write32(HUD + 0x3cc, mask_bits);
        c.bus.write32(HUD + 0x3c4, [0x50, 0x50, 3][d(80, 3)]);
        c.bus.write32(HUD + 0x3c0, pick_f(seed, 81, &one_fades));
        c.bus.write32(HUD + 0xa44, pick_f(seed, 82, &one_fades));
        c.bus.write32(
            HUD + 0xc94,
            pick_f(seed, 83, &[-1.0, 0.25, 0.9, 1.0, 3.5, 5.25]),
        );
        c.bus.write32(HUD + 0x160, d(84, 2) as u32);
        c.bus.write32(HUD + 0x3d4, (d(85, 8) == 0) as u32);
        c.bus.write32(HUD + 0x3d8, (d(86, 8) == 0) as u32);
        c.bus
            .write32(HUD + 0x164, pick_f(seed, 87, &[0.0, 0.5, 0.99, 3.5]));
        c.bus
            .write32(HUD + 0x168, pick_f(seed, 88, &[-1.0, 0.0, 2.0, 4.99, 5.0]));
        c.bus
            .write32(HUD + 0x3d0, pick_f(seed, 89, &[-1.0, 0.0, 0.5, 0.99, 3.5]));
        c.bus.write32(HUD + 0x55c, [0, 1, 0xffff_ffff, 5][d(90, 4)]);

        // The music ticker: the timer in each phase (the constants come from the image).
        let lit = |c: &mut Cpu, offset: i32| f32::from_bits(c.bus.read32(at_gp(offset)));
        let (c1, c2, c3, c4, c5) = (
            lit(c, -0x5758),
            lit(c, -0x5754),
            lit(c, -0x5750),
            lit(c, -0x574c),
            lit(c, -0x5748),
        );
        let landing = [
            -1.0 - c1,
            -1.0 - c1,
            0.5 * c2 - c1,
            0.5 * (c2 + c3) - c1,
            0.5 * (c3 + c4) - c1,
            0.5 * (c4 + c5) - c1,
            0.5 * (c5 + 8.0) - c1,
            9.0 - c1,
        ];
        let which = d(91, 8);
        let timer = if which < 2 { -1.0 } else { landing[which] };
        put_f(c, HUD + 0x190, timer);
        c.bus.write32(HUD + 0x3b4, r.next_u32());

        // The HUD players (id, shown rider, fades, flags).
        for i in 0..2u32 {
            let p = HUD + 0x48 + 0x8c * i;
            let id = if i == 1 && d(100, 3) == 0 {
                -1i32
            } else {
                d(101 + i, 3) as i32
            };
            c.bus.write32(
                p,
                if i == 0 && d(103, 12) == 0 {
                    u32::MAX
                } else {
                    id as u32
                },
            );
            c.bus
                .write32(p + 0x44, [0xffff_ffff, 0, 3, 7][d(104 + i, 4)]);
            for field in [0x48u32, 0x4c, 0x64, 0x68, 0x70, 0x78] {
                c.bus
                    .write32(p + field, pick_f(seed, 110 + field + i, &fades));
            }
            c.bus
                .write32(p + 0x6c, [0xffff_ffff, 0, 5, 7, 10][d(120 + i, 5)]);
            c.bus.write32(p + 0x74, d(122 + i, 2) as u32);
            c.bus
                .write32(p + 0x88, [0, 1, 2, 3, 4, 9, 0xffff_ffff][d(124 + i, 7)]);
        }

        c.g[A0][0] = if d(130, 3) == 0 {
            0x7_0000_0000 | HUD as u64
        } else {
            sx(HUD)
        };
        c.pc = 0x001e_a930;
    }

    /// Every branch the fixture reaches; see [`setup_update`].
    /// Only `Font_FindLineBreak` takes floats (`f12`/`f13`: the font scale and the line limit):
    /// the stale float lanes the old body leaves at the other callees (the font scale of the
    /// preceding measure) are not compared.
    fn float_lanes_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0039_2430 => fakes::Map::Keep,
            _ => fakes::Map::As([r[0], r[1], r[2], r[3], r[4], 0, 0]),
        }
    }

    #[test]
    fn hud1p_update_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s04::f_001ea930__generated(c);
        }
        fn typed(c: &mut Cpu) {
            hud1p_update_a(c);
        }
        fakes::boundary_mapped(
            old,
            typed,
            320,
            &|c, seed| setup_update(c, seed),
            float_lanes_map,
            &[],
        );
    }
}
