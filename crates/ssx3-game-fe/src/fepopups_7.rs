//! n16 writer 7: the debug menu module (`DebugMenuModule`), the front end's static global
//! initialiser, the `cFEPopupScreenPos` cursor popup, the small online / create / login /
//! reward-gallery / peak-room state constructors and destructors, the multiplayer-mode popup and
//! the `OVScreenFinishOv` overlay.
//!
//! Persistent guest objects (the state objects, the debug menu's cursor trail ring, the
//! front-end globals) keep their addresses and field offsets and are read and written through the
//! named offsets of the small layout modules below. Everything else is a Rust value: loop
//! counters, float temporaries (PS2 floats through `FpuF32`), the `if` ladders. A pointer
//! argument a legacy callee needs (a vector, a colour, a `sprintf` buffer) gets a few words of
//! scratch below `sp` for the duration of one call. Legacy callees stay address bridges that
//! prepare exactly the registers the old body prepared (whole 64-bit values where the old body
//! forwarded a register unchanged, the incoming `a1`..`a3` where it called on before touching
//! them); `v0` is returned exactly as the old body left it.
//!
//! No cycle charges, no `Frame::open`, no kernel objects. `TYPED` is empty on purpose: the
//! orchestrator installs after the combined qualification; authored adapters are listed in the
//! test-only `CANDIDATES`.

use crate::abi;
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::RA;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::with_font;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers.

/// `base + field` as a guest address (32-bit wrap).
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + field` sign-extended into a whole register (an interior pointer).
fn sub(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

/// The game module's `ai` word (typed `GameModule` read).
fn module_ai(c: &mut Cpu, module: u64) -> u64 {
    sx(c.read_object::<GameModule, _>(module as u32, |g| g.ai))
}

/// The game module's UI engine word.
fn module_ui(c: &mut Cpu, module: u64) -> u64 {
    sx(c.read_object::<GameModule, _>(module as u32, |g| g.ui_engine))
}

/// The AI's rider pointer at byte offset `offset` of its rider table (`ai + 0x28 + offset`).
/// An offset past the six-entry table is a state the game never reaches: halt.
fn ai_rider(c: &mut Cpu, ai: u64, offset: u32) -> u64 {
    let riders = c.read_object::<Ai, _>(ai as u32, |a| a.riders);
    match riders.get((offset >> 2) as usize) {
        Some(&r) if offset & 3 == 0 => sx(r),
        _ => {
            c.fatal(0x001e_8098, "player index past the AI rider table");
            0
        }
    }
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

/// The address `gp + offset` (the global base is only read, never kept).
fn gp_addr(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_addr(c, offset);
    c.lw(address)
}

/// `lwc1 gp+offset` (a `.lit4` constant).
fn gpf(c: &mut Cpu, offset: i32) -> FpuF32 {
    let address = gp_addr(c, offset);
    FpuF32(c.lwu(address) as u32)
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// A call to a float function of one float argument (`f12`); its `f0` result.
fn call_f(c: &mut Cpu, target: u32, f12: FpuF32) -> R<FpuF32> {
    c.f[12] = f12.0;
    call(c, target, &[])?;
    Ok(FpuF32(c.f[0]))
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

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// Layouts and addresses.

/// The UI state object every state, screen and popup of this unit derives from
/// (`cUIState`: vtable, name hash, engine, the screen the state added).
mod ui {
    pub const VTABLE: u32 = 0x08;
    pub const HASH: u32 = 0x0c;
    pub const ENGINE: u32 = 0x10;
    pub const SCREEN: u32 = 0x40;
}

/// The engine object (`gp - 0x854`): its method table and the debug-draw flag block.
mod eng {
    pub const VTABLE: u32 = 0x10d8;
    pub const FLAG_BLOCK: u32 = 0xe84;
}

/// `DebugMenuModule`: vtable at `+0`, the two sub-menus, the engine resources and the cursor
/// trail (`this + 0x24`: position, phase, 64-entry ring of 8-byte points, head).
mod dm {
    pub const VTABLE: u32 = 0x00;
    pub const MENU_A: u32 = 0x0c;
    pub const MENU_B: u32 = 0x10;
    pub const ACTIVE_MENU: u32 = 0x14;
    pub const FONT: u32 = 0x18;
    pub const FONT_ID: u32 = 0x1c;
    pub const BITMAP_ID: u32 = 0x20;
    pub const TRAIL: u32 = 0x24;
    /// Inside the trail block (`p = this + 0x24`).
    pub const TRAIL_X: u32 = 0x00;
    pub const TRAIL_Y: u32 = 0x04;
    pub const TRAIL_PHASE_A: u32 = 0x08;
    pub const TRAIL_PHASE_B: u32 = 0x0c;
    pub const TRAIL_RING: u32 = 0x10;
    pub const TRAIL_RING_LEN: u32 = 64;
    pub const TRAIL_HEAD: u32 = 0x210;
}

/// `cFEPopupScreenPos`: the cursor position popup of the front end.
mod sp {
    pub const FLAGS: u32 = 0x1c;
    pub const SELECT_X: u32 = 0x48;
    pub const SELECT_Y: u32 = 0x4c;
    pub const PRESSED: u32 = 0x50;
}

/// `OVScreenFinishOv`.
mod ov {
    pub const TIMER: u32 = 0x9c;
    pub const ACTIVE: u32 = 0xa0;
    pub const FLAG_WORD: u32 = 0x90;
}

// Legacy callees (the generated bodies; each stays an address bridge).
const STR_HASH: u32 = 0x0031_7670;
const OPERATOR_NEW: u32 = 0x0031_7d70;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const FREE: u32 = 0x0031_7e98;
const BX_STRING_DTOR: u32 = 0x0031_8260;
const SINF: u32 = 0x0031_bf60;
const MEMSET: u32 = 0x003e_6448;
const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const UI_STATE_DTOR: u32 = 0x0039_e390;
const UI_ADD_SCREEN: u32 = 0x0039_7cc0;
const UI_PLAY_FRAME: u32 = 0x0039_c870;
const UI_FRAME_BY_LABEL: u32 = 0x0039_c778;
const UI_OBJECT_BY_HASH: u32 = 0x0039_d860;
const UI_RUN: u32 = 0x0039_f190;
const UI_SET_TEXT: u32 = 0x0039_e8b8;
const UI_SET_TEXT_ALT: u32 = 0x0039_e948;
const UI_WIDGET_SET_MODE: u32 = 0x0039_b760;
const UI_WIDGET_SET_VALUE: u32 = 0x0039_b960;
const MODULE_CTOR: u32 = 0x0023_1cd0;
const MODULE_TRY_EXIT_BASE: u32 = 0x0023_1cf0;
const MODULE_UPDATE_BASE: u32 = 0x0023_1d18;
const MODULE_BUSY: u32 = 0x0023_1d60;
const STATE_BASE_CTOR: u32 = 0x001a_8500;
const STATE_BASE_DTOR: u32 = 0x001a_85d0;
const GET_PLAYER_SLOT: u32 = 0x0014_dc80;
const GET_PLAYER_FIELD: u32 = 0x0014_dd58;
const GET_PLAYER_INDEX: u32 = 0x0014_6e98;
const LINE_DRAW: u32 = 0x0038_ec40;
const ENGINE_ENTER: u32 = 0x0036_9ff8;
const STREAM_CTOR: u32 = 0x0039_15e8;
const STREAM_DTOR: u32 = 0x0039_16c0;
const RESOURCE_OPEN: u32 = 0x003e_1908;
const RESOURCE_OPEN_B: u32 = 0x003e_18c8;
const DEBUG_MENU_CTOR: u32 = 0x0017_b1b0;
const LOBBY_MENU_CTOR: u32 = 0x0017_d298;
const UPDATE_CURSOR_TRAIL: u32 = 0x0017_f2d0;
const DRAW_CURSOR_TRAIL: u32 = 0x0017_f500;
const STATIC_INIT_DESTROY: u32 = 0x001d_bc98;
const STATIC_DESTROY_OBJECT: u32 = 0x001a_06b0;
const REWARD_GALLERY_V29: u32 = 0x001d_fac8;
const REWARD_GALLERY_RELEASE_TEXTURES: u32 = 0x001d_00c0;
const FLOAT_TO_INT: u32 = 0x0041_39f8;
const OV_SET_SIZE: u32 = 0x0020_a1a8;
const OV_BASE_INIT: u32 = 0x0020_a380;
const OV_BASE_UPDATE: u32 = 0x0020_e900;
const OV_FINISH_BASE_A: u32 = 0x003a_0c50;
const SPRINTF: u32 = 0x0041_7828;
const UI_CLOSE_SCREEN: u32 = 0x0039_f840;
const OV_RELEASE: u32 = 0x0023_1320;
const GAME_HUD_QUERY: u32 = 0x0028_b180;
const GAME_HUD_SET: u32 = 0x0029_4f78;

// Globals.
/// `gp - 0x854`: the engine object.
const GP_ENGINE: i32 = -0x854;
/// `gp - 0x848`: the game state object.
const GP_GAME_STATE: i32 = -0x848;
/// `gp - 0x844`: the debug-draw target of the cursor trail.
const GP_DRAW_TARGET: i32 = -0x844;
/// `gp + 0x2a90`: the UI engine the debug menu loads its fonts into.
const GP_UI_ENGINE: i32 = 0x2a90;
/// `gp + 0x1234`.
const GP_DEBUG_FLAG: i32 = 0x1234;
/// `gp + 0x2968`: the default sound player.
const GP_DEFAULT_PLAYER: i32 = 0x2968;
/// `gp - 0x171c`: the multiplayer-mode popup's "player count non-zero" flag.
const GP_MP_FLAG: i32 = -0x171c;
/// `gp - 0xfb4`: the finish overlay's alternate-text flag.
const GP_OV_ALT_FLAG: i32 = -0xfb4;
/// `gp + 0xda0`: the empty `BXString` the create states clear their strings with.
const GP_EMPTY_STRING: i32 = 0xda0;
/// `0x535bc8`: the game's settings table; `+0x49` and `+0x4a` are the mode bytes the finish
/// overlay switches on.
const SETTINGS_TABLE: u32 = 0x0053_5bc8;
/// `0x535610`: the screen-position start table (copied to the stack by the old body; the start
/// cell is its bytes `+5` and `+6`).
const SCREEN_POS_TABLE: u32 = 0x0053_5610;
/// `0x536640` / `0x536730`: the finish overlay's per-rank word tables.
const OV_RANK_TABLE_A: u32 = 0x0053_6640;
const OV_RANK_TABLE_B: u32 = 0x0053_6730;

// Vtables.
const VT_SCREEN_POS: u32 = 0x0047_0000 - 0x4dd0;
const VT_ONLINE_MAIN_MENU: u32 = 0x0047_0000 - 0x52b8;
const VT_QUICK_PLAY_POPUP: u32 = 0x0047_0000 - 0x54d8;
const VT_NET_HELP_POPUP: u32 = 0x0047_0000 - 0x59e8;
const VT_CONCEPT_ARTS: u32 = 0x0047_0000 - 0x60b8;
const VT_CONCEPT_ARTS_DTOR: u32 = 0x0047_0000 - 0x5c38;
const VT_UI_STATE_DTOR: u32 = 0x0047_0000 - 0x2f30;
const VT_PEAK_ROOM: u32 = 0x0047_0000 - 0x6878;
const VT_SELECT_MP_MODE: u32 = 0x0047_0000 - 0x6ae8;
const VT_NET_CONFIG_AUTH: u32 = 0x0047_0000 - 0x7610;
const VT_CREATE_STEP1: u32 = 0x0047_0000 - 0x7940;
const VT_CREATE_STEP2: u32 = 0x0047_0000 - 0x7a50;
const VT_LOGIN: u32 = 0x0047_0000 - 0x7c78;
const VT_OV_FINISH: u32 = 0x0047_0000 + 0x4e08;
const VT_OV_FINISH_FINAL: u32 = 0x0047_0000 + 0x3e00;
const VT_DEBUG_MENU_MODULE: u32 = 0x0047_0000 - 0x2700;
const VT_DEBUG_MENU_MODULE_DTOR: u32 = 0x0047_0000 - 0x2690;

// ---------------------------------------------------------------------------------------------
// Small state constructors and destructors.

/// `cFEPopupScreenPos_dtor(this, flags, a2, a3)` (0x1dede8): restore the base vtable, run the UI
/// state destructor (its answer is returned).
pub fn popup_screen_pos_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, ui::VTABLE, u64::from(VT_SCREEN_POS));
    call(c, UI_STATE_DTOR, &[this, flags, a2, a3])
}
pub fn popup_screen_pos_dtor_a(c: &mut Cpu) {
    adapt(c, popup_screen_pos_dtor_a_entry)
}

fn popup_screen_pos_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(popup_screen_pos_dtor(c, this, flags, a2, a3)?))
}

/// `cFEPopupScreenPos_v23(this, which)` (0x1df028): the selected cell word (0 -> x, 1 -> y,
/// else the pressed byte).
pub fn popup_screen_pos_v23(c: &mut Cpu, this: u64, which: u64) -> u64 {
    if which == 0 {
        rd(c, this, sp::SELECT_X)
    } else if which == 1 {
        rd(c, this, sp::SELECT_Y)
    } else {
        c.lb(at(this, sp::PRESSED))
    }
}
pub fn popup_screen_pos_v23_a(c: &mut Cpu) {
    adapt(c, popup_screen_pos_v23_a_entry)
}

fn popup_screen_pos_v23_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let which = a.d(1);
    Ok(Out::raw(popup_screen_pos_v23(c, this, which)))
}

/// `cFEPopupScreenPos_TransitionOut` (0x1df378): always done.
pub fn popup_screen_pos_transition_out() -> u64 {
    1
}
pub fn popup_screen_pos_transition_out_a(c: &mut Cpu) {
    c.g[V0][0] = popup_screen_pos_transition_out();
    abi::ret(c);
}

/// `cFEStateOnlineMainMenu_ctor_2(this, a3)` (0x1df5c8): the state base constructor with
/// `(this, 0, 0, a3)`, then the menu's vtable. Returns `this`.
pub fn online_main_menu_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, STATE_BASE_CTOR, &[this, 0, 0, a3])?;
    wr(c, this, ui::VTABLE, u64::from(VT_ONLINE_MAIN_MENU));
    Ok(this)
}
pub fn online_main_menu_ctor_2_a(c: &mut Cpu) {
    adapt(c, online_main_menu_ctor_2_a_entry)
}

fn online_main_menu_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(online_main_menu_ctor_2(c, this, a3)?))
}

/// `cFEStateOnlineMainMenu_dtor(this, flags, a2, a3)` (0x1df608): the menu's vtable, then the
/// state base destructor (whose answer is returned).
pub fn online_main_menu_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, ui::VTABLE, u64::from(VT_ONLINE_MAIN_MENU));
    call(c, STATE_BASE_DTOR, &[this, flags, a2, a3])
}
pub fn online_main_menu_dtor_a(c: &mut Cpu) {
    adapt(c, online_main_menu_dtor_a_entry)
}

fn online_main_menu_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(online_main_menu_dtor(c, this, flags, a2, a3)?))
}

/// `cFEStateNetQuickPlayPopup_ctor_2(this, a3)` (0x1df638): the state base constructor with
/// `(this, 0, 0, a3)`, the pending-answer word cleared, the popup's vtable. Returns `this`.
pub fn quick_play_popup_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, STATE_BASE_CTOR, &[this, 0, 0, a3])?;
    wr(c, this, QUICK_PLAY_ANSWER, 0);
    wr(c, this, ui::VTABLE, u64::from(VT_QUICK_PLAY_POPUP));
    Ok(this)
}
pub fn quick_play_popup_ctor_2_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_ctor_2_a_entry)
}

fn quick_play_popup_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(quick_play_popup_ctor_2(c, this, a3)?))
}

/// `cFEStateNetQuickPlayPopup`'s pending-answer word.
const QUICK_PLAY_ANSWER: u32 = 0x6ec;

/// `cFEStateNetQuickPlayPopup_dtor(this, flags, a2, a3)` (0x1df678).
pub fn quick_play_popup_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, ui::VTABLE, u64::from(VT_QUICK_PLAY_POPUP));
    call(c, STATE_BASE_DTOR, &[this, flags, a2, a3])
}
pub fn quick_play_popup_dtor_a(c: &mut Cpu) {
    adapt(c, quick_play_popup_dtor_a_entry)
}

fn quick_play_popup_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(quick_play_popup_dtor(c, this, flags, a2, a3)?))
}

/// `cFEStateNetQuickPlayPopup_TransitionOut` (0x1df6a0): always done.
pub fn quick_play_popup_transition_out() -> u64 {
    1
}
pub fn quick_play_popup_transition_out_a(c: &mut Cpu) {
    c.g[V0][0] = quick_play_popup_transition_out();
    abi::ret(c);
}

/// `cFEStateNetHelpPopup_ctor_2(this, a2, a3)` (0x1df900): the UI state constructor with
/// `(this, 0, a2, a3)`, the popup's vtable. Returns `this`.
pub fn net_help_popup_ctor_2(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, 0, a2, a3])?;
    wr(c, this, ui::VTABLE, u64::from(VT_NET_HELP_POPUP));
    Ok(this)
}
pub fn net_help_popup_ctor_2_a(c: &mut Cpu) {
    adapt(c, net_help_popup_ctor_2_a_entry)
}

fn net_help_popup_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(net_help_popup_ctor_2(c, this, a2, a3)?))
}

/// `cFEStateNetHelpPopup_dtor(this, flags, a2, a3)` (0x1df960): the popup's vtable, then the UI
/// state destructor (whose answer is returned).
pub fn net_help_popup_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, ui::VTABLE, u64::from(VT_NET_HELP_POPUP));
    call(c, UI_STATE_DTOR, &[this, flags, a2, a3])
}
pub fn net_help_popup_dtor_a(c: &mut Cpu) {
    adapt(c, net_help_popup_dtor_a_entry)
}

fn net_help_popup_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(net_help_popup_dtor(c, this, flags, a2, a3)?))
}

/// `cFEStateNetHelpPopup_TransitionOut` (0x1df988): always done.
pub fn net_help_popup_transition_out() -> u64 {
    1
}
pub fn net_help_popup_transition_out_a(c: &mut Cpu) {
    c.g[V0][0] = net_help_popup_transition_out();
    abi::ret(c);
}

/// `cFEStateRewardGalleryConceptArts_ctor_2(this, a2, a3)` (0x1dfc90): the UI state constructor
/// with `(this, 0, a2, a3)`, the gallery's vtable. Returns `this`.
pub fn concept_arts_ctor_2(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, 0, a2, a3])?;
    wr(c, this, ui::VTABLE, u64::from(VT_CONCEPT_ARTS));
    Ok(this)
}
pub fn concept_arts_ctor_2_a(c: &mut Cpu) {
    adapt(c, concept_arts_ctor_2_a_entry)
}

fn concept_arts_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(concept_arts_ctor_2(c, this, a2, a3)?))
}

/// `cFEStateRewardGalleryConceptArts_dtor(this, flags, a2, a3)` (0x1dfcc8): the gallery's
/// vtable, the gallery's `v29` hook (with the incoming registers), the texture release, the UI
/// state vtable and destructor (whose answer is returned).
pub fn concept_arts_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, ui::VTABLE, u64::from(VT_CONCEPT_ARTS_DTOR));
    call(c, REWARD_GALLERY_V29, &[this, flags, a2, a3])?;
    call(c, REWARD_GALLERY_RELEASE_TEXTURES, &[this])?;
    wr(c, this, ui::VTABLE, u64::from(VT_UI_STATE_DTOR));
    call(c, UI_STATE_DTOR, &[this, flags])
}
pub fn concept_arts_dtor_a(c: &mut Cpu) {
    adapt(c, concept_arts_dtor_a_entry)
}

fn concept_arts_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(concept_arts_dtor(c, this, flags, a2, a3)?))
}

/// `cFEStateRewardGalleryConceptArts_GetItemRecord(this, index)` (0x1dfd28): the index'th word
/// of the item table at `this + 0xa28`.
pub fn concept_arts_get_item_record(c: &mut Cpu, this: u64, index: u64) -> u64 {
    let slot = sx(at(this, (index as u32) << 2));
    rd(c, slot, CONCEPT_ITEM_TABLE)
}
pub fn concept_arts_get_item_record_a(c: &mut Cpu) {
    adapt(c, concept_arts_get_item_record_a_entry)
}

fn concept_arts_get_item_record_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(concept_arts_get_item_record(c, this, index)))
}

/// The gallery's item record table (`this + 0xa28`).
const CONCEPT_ITEM_TABLE: u32 = 0xa28;

/// `cFEStateRewardGalleryConceptArts_GetItemPrice(this, item)` (0x1dfd38): ten times the item's
/// signed halfword price at `+0xc`; a price of zero or less is returned as it is.
pub fn concept_arts_get_item_price(c: &mut Cpu, _this: u64, item: u64) -> u64 {
    let price = c.lh(at(item, 0xc));
    if (price as i64) <= 0 {
        price
    } else {
        sx((price as u32).wrapping_mul(10))
    }
}
pub fn concept_arts_get_item_price_a(c: &mut Cpu) {
    adapt(c, concept_arts_get_item_price_a_entry)
}

fn concept_arts_get_item_price_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(concept_arts_get_item_price(c, this, item)))
}

/// `cFEStateRewardGalleryConceptArts_GetItemField0E(this, item)` (0x1dfd50): the signed byte at
/// `item + 0xe`.
pub fn concept_arts_get_item_field0e(c: &mut Cpu, _this: u64, item: u64) -> u64 {
    c.lb(at(item, 0xe))
}
pub fn concept_arts_get_item_field0e_a(c: &mut Cpu) {
    adapt(c, concept_arts_get_item_field0e_a_entry)
}

fn concept_arts_get_item_field0e_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(concept_arts_get_item_field0e(c, this, item)))
}

/// `cFEStateRewardGalleryConceptArts_GetItemName(this, item)` (0x1dfd58): the name word at
/// `item + 0`.
pub fn concept_arts_get_item_name(c: &mut Cpu, _this: u64, item: u64) -> u64 {
    rd(c, item, 0)
}
pub fn concept_arts_get_item_name_a(c: &mut Cpu) {
    adapt(c, concept_arts_get_item_name_a_entry)
}

fn concept_arts_get_item_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(concept_arts_get_item_name(c, this, item)))
}

/// `cFEStateVideoPlayer_TransitionIn` (0x1e0020) and `_TransitionOut` (0x1e0028): always done.
pub fn video_player_transition() -> u64 {
    1
}
pub fn video_player_transition_in_a(c: &mut Cpu) {
    c.g[V0][0] = video_player_transition();
    abi::ret(c);
}
pub fn video_player_transition_out_a(c: &mut Cpu) {
    c.g[V0][0] = video_player_transition();
    abi::ret(c);
}

/// `cFEStatePeakRoom_ctor_2(this, a2, a3)` (0x1e0178): the UI state constructor with
/// `(this, 0, a2, a3)`, the room's vtable. Returns `this`.
pub fn peak_room_ctor_2(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, 0, a2, a3])?;
    wr(c, this, ui::VTABLE, u64::from(VT_PEAK_ROOM));
    Ok(this)
}
pub fn peak_room_ctor_2_a(c: &mut Cpu) {
    adapt(c, peak_room_ctor_2_a_entry)
}

fn peak_room_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(peak_room_ctor_2(c, this, a2, a3)?))
}

/// `cFEStatePeakRoom_dtor(this, flags, a2, a3)` (0x1e01b0): the UI state vtable, then its
/// destructor (whose answer is returned).
pub fn peak_room_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, ui::VTABLE, u64::from(VT_UI_STATE_DTOR));
    call(c, UI_STATE_DTOR, &[this, flags, a2, a3])
}
pub fn peak_room_dtor_a(c: &mut Cpu) {
    adapt(c, peak_room_dtor_a_entry)
}

fn peak_room_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(peak_room_dtor(c, this, flags, a2, a3)?))
}

/// `cFEPopupSelectMultiplayerMode_dtor(this, flags, a2, a3)` (0x1e02d0).
pub fn select_mp_mode_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, ui::VTABLE, u64::from(VT_SELECT_MP_MODE));
    call(c, UI_STATE_DTOR, &[this, flags, a2, a3])
}
pub fn select_mp_mode_dtor_a(c: &mut Cpu) {
    adapt(c, select_mp_mode_dtor_a_entry)
}

fn select_mp_mode_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(select_mp_mode_dtor(c, this, flags, a2, a3)?))
}

/// `cFEPopupSelectMultiplayerMode_v23(this)` (0x1e04f8): the signed byte at `this + 0x48` (the
/// last answer).
pub fn select_mp_mode_v23(c: &mut Cpu, this: u64) -> u64 {
    c.lb(at(this, SELECT_MP_ANSWER))
}

/// `cFEPopupSelectMultiplayerMode`'s answer byte.
const SELECT_MP_ANSWER: u32 = 0x48;
pub fn select_mp_mode_v23_a(c: &mut Cpu) {
    adapt(c, select_mp_mode_v23_a_entry)
}

fn select_mp_mode_v23_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(select_mp_mode_v23(c, this)))
}

/// `cFEPopupSelectMultiplayerMode_TransitionIn` (0x1e0500) and `_TransitionOut` (0x1e0508):
/// always done.
pub fn select_mp_mode_transition() -> u64 {
    1
}
pub fn select_mp_mode_transition_in_a(c: &mut Cpu) {
    c.g[V0][0] = select_mp_mode_transition();
    abi::ret(c);
}
pub fn select_mp_mode_transition_out_a(c: &mut Cpu) {
    c.g[V0][0] = select_mp_mode_transition();
    abi::ret(c);
}

/// `NetConfigAuthPopup_ctor_2(this, a3)` (0x1e0bb0): the state base constructor with
/// `(this, 0, 0, a3)`, the popup's vtable and its start fields. Returns `this`.
pub fn net_config_auth_popup_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, STATE_BASE_CTOR, &[this, 0, 0, a3])?;
    wr(c, this, ui::VTABLE, u64::from(VT_NET_CONFIG_AUTH));
    wr(c, this, 0x6f4, 2);
    wr(c, this, 0x6f8, 0x1e);
    wr(c, this, 0x6d0, 0);
    wr(c, this, 0x6d4, 0);
    wr(c, this, 0x6e4, 0);
    wr(c, this, 0x6fc, 0);
    Ok(this)
}
pub fn net_config_auth_popup_ctor_2_a(c: &mut Cpu) {
    adapt(c, net_config_auth_popup_ctor_2_a_entry)
}

fn net_config_auth_popup_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(net_config_auth_popup_ctor_2(c, this, a3)?))
}

/// `cFEStateCreateStep1`'s three `BXString`s.
mod step1 {
    pub const STRING_A: u32 = 0x6d4;
    pub const STRING_B: u32 = 0x6d8;
    pub const STRING_C: u32 = 0x6dc;
    pub const STEP: u32 = 0x6ec;
    pub const FIELD_6F0: u32 = 0x6f0;
}

/// `cFEStateCreateStep1_ctor_2(this, a3)` (0x1e0ca0): the state base constructor with
/// `(this, 0, 0, a3)`, the step's vtable, the three strings set to the empty string.
/// Returns `this`.
pub fn create_step1_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, STATE_BASE_CTOR, &[this, 0, 0, a3])?;
    let empty = gpw(c, GP_EMPTY_STRING);
    wr(c, this, ui::VTABLE, u64::from(VT_CREATE_STEP1));
    wr(c, this, step1::STRING_C, empty);
    wr(c, this, step1::STEP, 1);
    wr(c, this, step1::STRING_A, empty);
    wr(c, this, step1::STRING_B, empty);
    wr(c, this, step1::FIELD_6F0, 0);
    Ok(this)
}
pub fn create_step1_ctor_2_a(c: &mut Cpu) {
    adapt(c, create_step1_ctor_2_a_entry)
}

fn create_step1_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(create_step1_ctor_2(c, this, a3)?))
}

/// `cFEStateCreateStep1_dtor(this, flags, a2, a3)` (0x1e0cf8): the step's vtable, its three
/// strings destroyed, the state base destructor (whose answer is returned).
pub fn create_step1_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, ui::VTABLE, u64::from(VT_CREATE_STEP1));
    call(c, BX_STRING_DTOR, &[sub(this, step1::STRING_C), 2, a2, a3])?;
    call(c, BX_STRING_DTOR, &[sub(this, step1::STRING_B), 2])?;
    call(c, BX_STRING_DTOR, &[sub(this, step1::STRING_A), 2])?;
    call(c, STATE_BASE_DTOR, &[this, flags])
}
pub fn create_step1_dtor_a(c: &mut Cpu) {
    adapt(c, create_step1_dtor_a_entry)
}

fn create_step1_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(create_step1_dtor(c, this, flags, a2, a3)?))
}

/// `cFEStateCreateStep1_v29` (0x1e0d60) and `cFEStateCreateStep2_v29` (0x1e0dd0) and
/// `cFEStateLogin_v29` (0x1e0e90): answer 0.
pub fn state_v29_zero() -> u64 {
    0
}
pub fn create_step1_v29_a(c: &mut Cpu) {
    c.g[V0][0] = state_v29_zero();
    abi::ret(c);
}
pub fn create_step2_v29_a(c: &mut Cpu) {
    c.g[V0][0] = state_v29_zero();
    abi::ret(c);
}
pub fn login_v29_a(c: &mut Cpu) {
    c.g[V0][0] = state_v29_zero();
    abi::ret(c);
}

/// `cFEStateLogin_v32` (0x1e0e88): returns at once and leaves `v0` as it is.
pub fn login_v32_a(c: &mut Cpu) {
    abi::ret(c);
}

/// `cFEStateCreateStep2_ctor_2(this, a3)` (0x1e0d68): the state base constructor with
/// `(this, 0, 0, a3)`, the step's vtable. Returns `this`.
pub fn create_step2_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, STATE_BASE_CTOR, &[this, 0, 0, a3])?;
    wr(c, this, ui::VTABLE, u64::from(VT_CREATE_STEP2));
    Ok(this)
}
pub fn create_step2_ctor_2_a(c: &mut Cpu) {
    adapt(c, create_step2_ctor_2_a_entry)
}

fn create_step2_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(create_step2_ctor_2(c, this, a3)?))
}

/// `cFEStateCreateStep2_dtor(this, flags, a2, a3)` (0x1e0da8).
pub fn create_step2_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, ui::VTABLE, u64::from(VT_CREATE_STEP2));
    call(c, STATE_BASE_DTOR, &[this, flags, a2, a3])
}
pub fn create_step2_dtor_a(c: &mut Cpu) {
    adapt(c, create_step2_dtor_a_entry)
}

fn create_step2_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(create_step2_dtor(c, this, flags, a2, a3)?))
}

/// `cFEStateLogin_ctor_2(this, a3)` (0x1e0e48): the state base constructor with
/// `(this, 0, 0, a3)`, the login field cleared, the state's vtable. Returns `this`.
pub fn login_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, STATE_BASE_CTOR, &[this, 0, 0, a3])?;
    wr(c, this, LOGIN_FIELD, 0);
    wr(c, this, ui::VTABLE, u64::from(VT_LOGIN));
    Ok(this)
}
pub fn login_ctor_2_a(c: &mut Cpu) {
    adapt(c, login_ctor_2_a_entry)
}

fn login_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(login_ctor_2(c, this, a3)?))
}

/// `cFEStateLogin`'s first field after the state base.
const LOGIN_FIELD: u32 = 0x6d0;

/// `FELocale_SetFlag27(this, flag)` (0x1e1090): bit 27 of the first word becomes `flag != 0`
/// (`sltu zero, a1`: an unsigned whole-register test). Returns the new word, sign-extended.
pub fn fe_locale_set_flag27(c: &mut Cpu, this: u64, flag: u64) -> u64 {
    let word = rd(c, this, 0);
    let bit = u64::from(flag != 0) << 27;
    let value = (word & 0xffff_ffff_f7ff_ffff) | bit;
    c.sw(at(this, 0), value);
    value
}
pub fn fe_locale_set_flag27_a(c: &mut Cpu) {
    adapt(c, fe_locale_set_flag27_a_entry)
}

fn fe_locale_set_flag27_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    Ok(Out::raw(fe_locale_set_flag27(c, this, flag)))
}

/// `FrontEnd_GlobalCtors(a2, a3)` (0x1e12b0): `FrontEnd_StaticInitDestroy(1, 0xffff)`; its answer
/// is returned.
pub fn front_end_global_ctors(c: &mut Cpu, a2: u64, a3: u64) -> R<u64> {
    call(c, STATIC_INIT_DESTROY, &[1, 0xffff, a2, a3])
}
pub fn front_end_global_ctors_a(c: &mut Cpu) {
    adapt(c, front_end_global_ctors_a_entry)
}

fn front_end_global_ctors_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(front_end_global_ctors(c, a2, a3)?))
}

/// `FrontEnd_GlobalDtors(a2, a3)` (0x1e12d0): `FrontEnd_StaticInitDestroy(0, 0xffff)`.
pub fn front_end_global_dtors(c: &mut Cpu, a2: u64, a3: u64) -> R<u64> {
    call(c, STATIC_INIT_DESTROY, &[0, 0xffff, a2, a3])
}
pub fn front_end_global_dtors_a(c: &mut Cpu) {
    adapt(c, front_end_global_dtors_a_entry)
}

fn front_end_global_dtors_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(front_end_global_dtors(c, a2, a3)?))
}

/// `OVScreenFinishOv_dtor(this, flags, a2, a3)` (0x21ce90): the overlay's vtable, then the UI
/// state destructor (whose answer is returned).
pub fn ov_finish_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, ui::VTABLE, u64::from(VT_OV_FINISH));
    call(c, UI_STATE_DTOR, &[this, flags, a2, a3])
}
pub fn ov_finish_dtor_a(c: &mut Cpu) {
    adapt(c, ov_finish_dtor_a_entry)
}

fn ov_finish_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_finish_dtor(c, this, flags, a2, a3)?))
}

/// `OVScreenFinishOv_ctor(this, a1, rank, a3)` (0x21ceb8): the UI state constructor with the
/// incoming registers, the overlay's fields, the final vtable and the name hash. Returns `this`.
pub fn ov_finish_ctor(c: &mut Cpu, this: u64, a1: u64, rank: u64, a3: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, a1, rank, a3])?;
    wr(c, this, OV_RANK, rank);
    wr(c, this, 0x48, 0);
    wr(c, this, ui::VTABLE, u64::from(VT_OV_FINISH));
    wr(c, this, 0x4c, 0);
    wr(c, this, 0x54, 0);
    let icon = c.lhu(OV_ICON_TABLE);
    wr(c, this, ov::ACTIVE, 1);
    c.sh(at(this, 0x58), icon);
    wr(c, this, ui::VTABLE, u64::from(VT_OV_FINISH_FINAL));
    let hash = call(c, STR_HASH, &[sx(NAME_OV_FINISH)])?;
    wr(c, this, ui::HASH, hash);
    Ok(this)
}
pub fn ov_finish_ctor_a(c: &mut Cpu) {
    adapt(c, ov_finish_ctor_a_entry)
}

fn ov_finish_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let rank = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_finish_ctor(c, this, a1, rank, a3)?))
}

/// The overlay's rank argument (`this + 0x98`).
const OV_RANK: u32 = 0x98;
/// The halfword the overlay copies to `this + 0x58` (`0x4a2088`).
const OV_ICON_TABLE: u32 = 0x004a_0000 + 0x2088;
/// The overlay's screen name (`0x46e340`).
const NAME_OV_FINISH: u32 = 0x0047_0000 - 0x1cc0;

// ---------------------------------------------------------------------------------------------
// cFEPopupScreenPos.

/// The cursor start cell table's name hash source (`0x45ddd8`).
const NAME_SCREEN_POS: u32 = 0x0046_0000 - 0x2228;
/// The frame labels the cursor popup plays when the cursor moves (`0x4a1550`, `0x45ddf0`,
/// `0x4a1558`, `0x4a1560`).
const NAME_MOVE_LEFT: u32 = 0x004a_0000 + 0x1550;
const NAME_MOVE_RIGHT: u32 = 0x0046_0000 - 0x2210;
const NAME_MOVE_DOWN: u32 = 0x004a_0000 + 0x1558;
const NAME_MOVE_UP: u32 = 0x004a_0000 + 0x1560;
/// No frame found for a label.
const NO_FRAME: u64 = 0xffff;

/// `cFEPopupScreenPos_Init(this, a1, a2, a3)` (0x1dee10): add the popup's screen, play its first
/// frame, and set the start cell from the start table's signed bytes `+6` (x) and `+5` (y).
/// Returns the y byte (what the old body left in `v0`).
pub fn popup_screen_pos_init(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let ui_engine = rd(c, this, ui::ENGINE);
    let hash = call(c, STR_HASH, &[sx(NAME_SCREEN_POS), a1, a2, a3])?;
    let screen = call(c, UI_ADD_SCREEN, &[ui_engine, this, hash, 0])?;
    wr(c, this, ui::SCREEN, screen);
    if screen != 0 {
        call(c, UI_PLAY_FRAME, &[screen, 0, 0])?;
        let hash = call(c, STR_HASH, &[sx(NAME_SCREEN_POS)])?;
        wr(c, this, ui::HASH, hash);
    }
    let slot = call(c, GET_PLAYER_SLOT, &[])?;
    call(c, GET_PLAYER_FIELD, &[slot, 4])?;
    // The old body copied the 0x288-byte start table to its frame (twice) and read bytes 6 and 5
    // back; the table is an 8-byte aligned global, so only the two bytes matter.
    let x = c.lb(SCREEN_POS_TABLE + 6);
    wr(c, this, sp::SELECT_X, x);
    let y = c.lb(SCREEN_POS_TABLE + 5);
    wr(c, this, sp::SELECT_Y, y);
    Ok(y)
}
pub fn popup_screen_pos_init_a(c: &mut Cpu) {
    adapt(c, popup_screen_pos_init_a_entry)
}

fn popup_screen_pos_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(popup_screen_pos_init(c, this, a1, a2, a3)?))
}

/// The cursor popup's click sound: the sound player at `engine + 0x14` (or the default player),
/// `player->vtable[0x10](id)`.
fn play_cursor_sound(c: &mut Cpu, this: u64, id: u64, default_player: u64) -> R<()> {
    let ui_engine = rd(c, this, ui::ENGINE);
    let mut player = rd(c, ui_engine, 0x14);
    if player == 0 {
        player = default_player;
    }
    if player != 0 {
        vcall(c, player, 0, 0x10, &[id, player])?;
    }
    Ok(())
}

/// Look the frame labelled `name` up on the popup's screen and play it (once, `0xffff` meaning
/// there is none).
fn play_label(c: &mut Cpu, this: u64, name: u32) -> R<()> {
    let hash = call(c, STR_HASH, &[sx(name)])?;
    let screen = rd(c, this, ui::SCREEN);
    let frame = call(c, UI_FRAME_BY_LABEL, &[screen, hash])?;
    if frame != NO_FRAME {
        let screen = rd(c, this, ui::SCREEN);
        call(c, UI_PLAY_FRAME, &[screen, frame, 1])?;
    }
    Ok(())
}

/// A confirm or cancel press: remember the button, set the done flag and run the engine's
/// `UI_RUN(engine + 0x18, 1)`.
fn press_button(c: &mut Cpu, this: u64, pressed: u64) -> R<()> {
    let flags = rd(c, this, sp::FLAGS) | 0x80;
    let ui_engine = rd(c, this, ui::ENGINE);
    c.sb(at(this, sp::PRESSED), pressed);
    wr(c, this, sp::FLAGS, flags);
    call(c, UI_RUN, &[sub(ui_engine, 0x18), 1])?;
    Ok(())
}

/// The direction pad moved the cursor one cell: step the x or y cell and play its frame label.
fn move_cursor(c: &mut Cpu, this: u64, pads: u64) -> R<()> {
    if vcall(c, pads, 8, 0x98, &[])? != 0 {
        let x = rd(c, this, sp::SELECT_X).wrapping_sub(1);
        wr(c, this, sp::SELECT_X, x);
        play_label(c, this, NAME_MOVE_LEFT)
    } else if vcall(c, pads, 8, 0xa0, &[])? != 0 {
        let x = rd(c, this, sp::SELECT_X).wrapping_add(1);
        wr(c, this, sp::SELECT_X, x);
        play_label(c, this, NAME_MOVE_RIGHT)
    } else if vcall(c, pads, 8, 0x88, &[])? != 0 {
        let y = rd(c, this, sp::SELECT_Y).wrapping_add(1);
        wr(c, this, sp::SELECT_Y, y);
        play_label(c, this, NAME_MOVE_DOWN)
    } else if vcall(c, pads, 8, 0x90, &[])? != 0 {
        let y = rd(c, this, sp::SELECT_Y).wrapping_sub(1);
        wr(c, this, sp::SELECT_Y, y);
        play_label(c, this, NAME_MOVE_UP)
    } else {
        Ok(())
    }
}

/// Clamp a cell to `-20..=20` (signed, whole register).
fn clamp_cell(value: u64) -> u64 {
    let value = value as i64;
    if value < -20 {
        (-20i64) as u64
    } else if 20 < value {
        20
    } else {
        value as u64
    }
}

/// `cFEPopupScreenPos_Update(this, a3)` (0x1df050): poll the two pads; for the first one with
/// input, handle a confirm, a cancel or a direction press, click unless the cursor stays inside
/// the +-20 box, clamp the cell and tell the engine. Returns the engine call's answer, or 0 when
/// neither pad had input. `a3` is forwarded to the first pad-select call.
pub fn popup_screen_pos_update(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    let default_player = sx(gp_addr(c, GP_DEFAULT_PLAYER));
    let ui_engine = rd(c, this, ui::ENGINE);
    let pads = rd(c, ui_engine, 0xc);
    let mut pad = 0u64;
    loop {
        let (receiver, target) = vslot(c, pads, 8, 0x160);
        let forwarded = if pad == 0 { a3 } else { 0 };
        call(c, target, &[receiver, pad & 0xff, sx(target), forwarded])?;
        if vcall(c, pads, 8, 0x140, &[])? == 0 {
            pad += 1;
            if pad < 2 {
                continue;
            }
            return Ok(0);
        }
        if vcall(c, pads, 8, 0x28, &[])? != 0 {
            play_cursor_sound(c, this, 6, default_player)?;
            press_button(c, this, 1)?;
        } else if vcall(c, pads, 8, 0x30, &[])? != 0 {
            play_cursor_sound(c, this, 3, default_player)?;
            press_button(c, this, 0)?;
        } else {
            move_cursor(c, this, pads)?;
        }
        let x = rd(c, this, sp::SELECT_X);
        let inside_x = sx((x as u32).wrapping_add(0x14)) < 0x29;
        let quiet = inside_x && {
            let y = rd(c, this, sp::SELECT_Y) as i64;
            (-20..21).contains(&y)
        };
        if !quiet {
            play_cursor_sound(c, this, 4, default_player)?;
        }
        let x = clamp_cell(rd(c, this, sp::SELECT_X));
        wr(c, this, sp::SELECT_X, x);
        let y = clamp_cell(rd(c, this, sp::SELECT_Y));
        wr(c, this, sp::SELECT_Y, y);
        let engine = gpw(c, GP_ENGINE);
        let x = rd(c, this, sp::SELECT_X);
        return vcall(c, engine, eng::VTABLE, 0x60, &[x, y, engine]);
    }
}
pub fn popup_screen_pos_update_a(c: &mut Cpu) {
    adapt(c, popup_screen_pos_update_a_entry)
}

fn popup_screen_pos_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(popup_screen_pos_update(c, this, a3)?))
}

// ---------------------------------------------------------------------------------------------
// cFEPopupSelectMultiplayerMode.

const NAME_SELECT_MP_SCREEN: u32 = 0x0046_0000 + 0x8;
const NAME_SELECT_MP_BACK: u32 = 0x0046_0000 + 0x20;
const NAME_SELECT_MP_ENTER: u32 = 0x004a_0000 + 0x13a0;
const NAME_SELECT_MP_FOCUS: u32 = 0x004a_0000 + 0x14f8;

/// `cFEPopupSelectMultiplayerMode_Init(this, a1, a2, a3)` (0x1e02f8): add the popup's screen
/// and play its first frame. Returns the last callee's answer (0 when no screen was added).
pub fn select_mp_mode_init(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let hash = call(c, STR_HASH, &[sx(NAME_SELECT_MP_SCREEN), a1, a2, a3])?;
    let ui_engine = rd(c, this, ui::ENGINE);
    wr(c, this, ui::HASH, hash);
    let screen = call(c, UI_ADD_SCREEN, &[ui_engine, this, hash, 0])?;
    wr(c, this, ui::SCREEN, screen);
    if screen != 0 {
        call(c, UI_PLAY_FRAME, &[screen, 0, 0])
    } else {
        Ok(screen)
    }
}
pub fn select_mp_mode_init_a(c: &mut Cpu) {
    adapt(c, select_mp_mode_init_a_entry)
}

fn select_mp_mode_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(select_mp_mode_init(c, this, a1, a2, a3)?))
}

/// `cFEPopupSelectMultiplayerMode_OnWidgetCreated(this, widget, a2, a3)` (0x1e0358): by the
/// widget's id hash (`widget + 0x38`): the first one is switched to mode 2 with its flag word
/// marked, the second clears the answer word, the third sets it. Returns what the old body left
/// in `v0`.
pub fn select_mp_mode_on_widget_created(c: &mut Cpu, widget: u64, a2: u64, a3: u64) -> R<u64> {
    let id = rd(c, widget, 0x38);
    let hash = call(c, STR_HASH, &[sx(NAME_SELECT_MP_BACK), widget, a2, a3])?;
    if id == hash {
        let flags = rd(c, widget, 0x14) | 1;
        wr(c, widget, 0x14, flags);
        call(c, UI_WIDGET_SET_MODE, &[widget, 2])?;
        let flags = rd(c, widget, 0x14) | 0x80;
        wr(c, widget, 0x14, flags);
        return Ok(flags);
    }
    let id = rd(c, widget, 0x38);
    let hash = call(c, STR_HASH, &[sx(NAME_SELECT_MP_ENTER)])?;
    if id == hash {
        wr(c, widget, 0x18, 0);
        return Ok(hash);
    }
    let id = rd(c, widget, 0x38);
    let hash = call(c, STR_HASH, &[sx(NAME_SELECT_MP_FOCUS)])?;
    if id == hash {
        wr(c, widget, 0x18, 1);
        return Ok(1);
    }
    Ok(hash)
}
pub fn select_mp_mode_on_widget_created_a(c: &mut Cpu) {
    adapt(c, select_mp_mode_on_widget_created_a_entry)
}

fn select_mp_mode_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(select_mp_mode_on_widget_created(
        c, widget, a2, a3,
    )?))
}

/// `cFEPopupSelectMultiplayerMode_OnWidgetAction(this, event, action)` (0x1e03f8): action 5 sets
/// the answer byte and records whether the event's count is non-zero (unsigned `sltu`), action 6 clears the
/// answer byte; both run the engine's `UI_RUN(engine + 0x18, 1)` (the action and the event are
/// still in `a2` and `a3`). Any other action leaves 6 in `v0`.
pub fn select_mp_mode_on_widget_action(c: &mut Cpu, this: u64, event: u64, action: u64) -> R<u64> {
    if action == 5 {
        let ui_engine = rd(c, this, ui::ENGINE);
        c.sb(at(this, SELECT_MP_ANSWER), 1);
        let count = rd(c, event, 0x18);
        let positive = u64::from(count != 0);
        let address = gp_addr(c, GP_MP_FLAG);
        c.sw(address, positive);
        call(c, UI_RUN, &[sub(ui_engine, 0x18), 1, action, event])
    } else if action == 6 {
        let ui_engine = rd(c, this, ui::ENGINE);
        c.sb(at(this, SELECT_MP_ANSWER), 0);
        call(c, UI_RUN, &[sub(ui_engine, 0x18), 1, action, event])
    } else {
        Ok(6)
    }
}
pub fn select_mp_mode_on_widget_action_a(c: &mut Cpu) {
    adapt(c, select_mp_mode_on_widget_action_a_entry)
}

fn select_mp_mode_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let action = a.d(2);
    Ok(Out::raw(select_mp_mode_on_widget_action(
        c, this, event, action,
    )?))
}

/// `cFEPopupSelectMultiplayerMode_OnWidgetNotify(this, widget, code, value)` (0x1e0470): code 3
/// steps the widget's value up by one, code 2 steps it down and then up again; always answers
/// 0x101. (`this` is not used.)
pub fn select_mp_mode_on_widget_notify(c: &mut Cpu, widget: u64, code: u64, value: u64) -> R<u64> {
    if code == 3 {
        let up = sx((value as u32).wrapping_add(1)) & 0xff;
        call(c, UI_WIDGET_SET_VALUE, &[widget, up, code, value])?;
    } else if code == 2 {
        let down = sx((value as u32).wrapping_sub(1)) & 0xff;
        call(c, UI_WIDGET_SET_VALUE, &[widget, down, code, value])?;
        let up = sx((value as u32).wrapping_add(1)) & 0xff;
        call(c, UI_WIDGET_SET_VALUE, &[widget, up])?;
    }
    Ok(0x101)
}
pub fn select_mp_mode_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, select_mp_mode_on_widget_notify_a_entry)
}

fn select_mp_mode_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    let code = a.d(2);
    let value = a.d(3);
    Ok(Out::raw(select_mp_mode_on_widget_notify(
        c, widget, code, value,
    )?))
}

// ---------------------------------------------------------------------------------------------
// DebugMenuModule.

/// `DebugMenuModule_UpdateCursorTrail(p)` (0x17f2d0): advance the firefly cursor trail twice per
/// frame (`p = this + 0x24`): wobble the position with two `sinf` terms, step the two phases,
/// wrap the phases and the position into `[0, 1)`, advance the 64-entry ring head and store the
/// screen-space point. Returns what the old body left in `v0` (the address of the stored point
/// minus its `+0x10` offset).
pub fn debug_menu_module_update_cursor_trail(c: &mut Cpu, p: u64) -> R<u64> {
    let bias = gpf(c, -0x5a54);
    let scale = gpf(c, -0x5a50);
    let phase_step_a = gpf(c, -0x5a4c);
    let phase_step_b = gpf(c, -0x5a48);
    let to_cells = gpf(c, -0x5a44);
    let half = FpuF32(0x3f00_0000);
    let one = FpuF32::ONE;
    let twenty = FpuF32(0x41a0_0000);
    let mut left_in_v0 = 0u64;
    for _ in 0..2 {
        let phase_a = rdf(c, p, dm::TRAIL_PHASE_A);
        let sin_a = call_f(c, SINF, phase_a)?;
        let phase_b = rdf(c, p, dm::TRAIL_PHASE_B);
        let sin_b = call_f(c, SINF, phase_b)?;
        // The reads of the iteration come before its first store.
        let phase_a = rdf(c, p, dm::TRAIL_PHASE_A);
        let phase_b = rdf(c, p, dm::TRAIL_PHASE_B);
        let x = rdf(c, p, dm::TRAIL_X);
        let y = rdf(c, p, dm::TRAIL_Y);
        let step_x = (sin_a + bias) * scale;
        let step_y = (sin_b + bias) * scale;
        let new_phase_a = phase_a + phase_step_a;
        let new_x = x + step_x;
        let new_y = y + step_y;
        let wrap_a = new_phase_a * to_cells + half;
        let new_phase_b = phase_b + phase_step_b;
        let mut floor_a = FpuF32::from_i32(wrap_a.to_i32());
        wrf(c, p, dm::TRAIL_PHASE_A, new_phase_a);
        wrf(c, p, dm::TRAIL_X, new_x);
        wrf(c, p, dm::TRAIL_Y, new_y);
        wrf(c, p, dm::TRAIL_PHASE_B, new_phase_b);
        if wrap_a.lt(floor_a) {
            floor_a = floor_a - one;
        }
        let cell = gpf(c, -0x5a40);
        let wrap_b = new_phase_b * to_cells + half;
        let mut floor_b = FpuF32::from_i32(wrap_b.to_i32());
        wrf(c, p, dm::TRAIL_PHASE_A, new_phase_a - floor_a * cell);
        if wrap_b.lt(floor_b) {
            floor_b = floor_b - one;
        }
        let wrap_x = new_x * to_cells + half;
        let mut floor_x = FpuF32::from_i32(wrap_x.to_i32());
        wrf(c, p, dm::TRAIL_PHASE_B, new_phase_b - floor_b * cell);
        if wrap_x.lt(floor_x) {
            floor_x = floor_x - one;
        }
        let wrap_y = new_y * to_cells + half;
        let mut floor_y = FpuF32::from_i32(wrap_y.to_i32());
        let wrapped_x = new_x - floor_x * cell;
        wrf(c, p, dm::TRAIL_X, wrapped_x);
        if wrap_y.lt(floor_y) {
            floor_y = floor_y - one;
        }
        let wrapped_y = new_y - floor_y * cell;
        let head = rd(c, p, dm::TRAIL_HEAD);
        let next = (head as u32).wrapping_add(1) as i32;
        let rounded = if next >= 0 {
            next
        } else {
            (head as u32).wrapping_add(0x40) as i32
        };
        let rounded = (rounded >> 6).wrapping_shl(6);
        let new_head = next.wrapping_sub(rounded);
        wrf(c, p, dm::TRAIL_Y, wrapped_y);
        wr(c, p, dm::TRAIL_HEAD, sx(new_head as u32));
        c.f[12] = wrapped_x.0;
        let sin_x = call_f_pending(c)?;
        let point_x = sin_x * twenty + gpf(c, -0x5a3c);
        let shown_y = rdf(c, p, dm::TRAIL_Y);
        let sin_y = call_f(c, SINF, shown_y)?;
        let point_y = sin_y * twenty + FpuF32(0x43d2_0000);
        let head = rd(c, p, dm::TRAIL_HEAD);
        let entry = sx(((head as u32) << 3).wrapping_add(p as u32));
        wrf(c, entry, dm::TRAIL_RING, point_x);
        wrf(c, entry, dm::TRAIL_RING + 4, point_y);
        left_in_v0 = entry;
    }
    Ok(left_in_v0)
}
pub fn debug_menu_module_update_cursor_trail_a(c: &mut Cpu) {
    adapt(c, debug_menu_module_update_cursor_trail_a_entry)
}

fn debug_menu_module_update_cursor_trail_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let p = a.d(0);
    Ok(Out::raw(debug_menu_module_update_cursor_trail(c, p)?))
}

/// The float call whose `f12` is already set.
fn call_f_pending(c: &mut Cpu) -> R<FpuF32> {
    call(c, SINF, &[])?;
    Ok(FpuF32(c.f[0]))
}

/// The debug draw-state words: five read-modify-writes of the word at `+4` of the engine's flag
/// block (each re-reads the block pointer, as the old body did).
fn set_trail_draw_state(c: &mut Cpu, engine: u64) {
    for (clear, set) in [
        (0x0180_0000u32, 0x0100_0000u32),
        (0x0030_0000, 0x0030_0000),
        (0x000f_f000, 0xd000),
        (0x0000_007c, 0x14),
        (0x0040_0000, 0x0040_0000),
    ] {
        let block = rd(c, engine, eng::FLAG_BLOCK);
        let word = c.lw(at(block, 4)) as u32;
        c.sw(at(block, 4), u64::from((word & !clear) | set));
    }
}

/// The trail's line colours and vertices live in scratch below `sp`; the legacy line drawer
/// reads two 2-vectors and a colour from them.
const TRAIL_SCRATCH: u32 = 0x60;
const TRAIL_P1: u32 = 0x10;
const TRAIL_P2: u32 = 0x30;
const TRAIL_COLOUR: u32 = 0x50;

/// `DebugMenuModule_DrawCursorTrail(p, frame)` (0x17f500): set the debug draw state, draw the
/// 63 trail segments (each a quad from a ring point, sized and tinted by its age) and the
/// cursor's own box. The line drawer's answer is returned.
pub fn debug_menu_module_draw_cursor_trail(c: &mut Cpu, p: u64, frame: u64) -> R<u64> {
    let engine = gpw(c, GP_ENGINE);
    let half = FpuF32(0x3f00_0000);
    let age_step = FpuF32(0x3c80_0000);
    let six = FpuF32(0x40c0_0000);
    let red_scale = gpf(c, -0x5a34);
    let green_scale = gpf(c, -0x5a38);
    set_trail_draw_state(c, engine);
    let block = rd(c, engine, eng::FLAG_BLOCK);
    c.sh(at(block, 0x10), frame);
    lend(c, TRAIL_SCRATCH, |c, base| -> R<u64> {
        let p1 = base + TRAIL_P1;
        let p2 = base + TRAIL_P2;
        let colour = base + TRAIL_COLOUR;
        // The half-extent of every segment: the stack constant 6.0 halved.
        let extent = six * half;
        for i in 1..64u32 {
            let head = rd(c, p, dm::TRAIL_HEAD);
            let sum = (head as u32).wrapping_add(i) as i32;
            let rounded = if sum >= 0 {
                sum
            } else {
                sum.wrapping_add(0x3f)
            };
            let rounded = (rounded >> 6).wrapping_shl(6);
            let index = sum.wrapping_sub(rounded) as u32;
            let point = sx((index << 3)
                .wrapping_add(dm::TRAIL_RING)
                .wrapping_add(p as u32));
            let age = FpuF32::from_i32(i as i32) * age_step;
            let age_sq = age * age;
            let tint_r = age * red_scale;
            let tint_a = age * half;
            let alpha = age_sq * green_scale;
            let x = rdf(c, point, 0);
            let y = rdf(c, point, 4);
            let fade = gpf(c, -0x5a30);
            let tint_g = tint_r + fade;
            let weight = age * tint_a;
            wrf_abs(c, p1, x - extent);
            wrf_abs(c, p1 + 4, y - extent);
            wrf_abs(c, p2, x + extent);
            wrf_abs(c, p2 + 4, y + extent);
            wrf_abs(c, colour, alpha);
            wrf_abs(c, colour + 4, half);
            wrf_abs(c, colour + 8, tint_g);
            wrf_abs(c, colour + 12, weight);
            let target = gpw(c, GP_DRAW_TARGET);
            c.f[12] = 0;
            call(c, LINE_DRAW, &[target, sx(p1), sx(p2), sx(colour)])?;
        }
        let head = rd(c, p, dm::TRAIL_HEAD);
        let point = sx(((head as u32) << 3)
            .wrapping_add(dm::TRAIL_RING)
            .wrapping_add(p as u32));
        let x = rdf(c, point, 0);
        let y = rdf(c, point, 4);
        let target = gpw(c, GP_DRAW_TARGET);
        let quarter = FpuF32(0x3e80_0000);
        wrf_abs(c, p1, x - six);
        wrf_abs(c, p1 + 4, y - six);
        wrf_abs(c, p2 - 0x10, x + six);
        wrf_abs(c, p2 - 0x0c, y + six);
        wrf_abs(c, p2, half);
        wrf_abs(c, p2 + 4, quarter);
        wrf_abs(c, p2 + 8, quarter);
        wrf_abs(c, p2 + 12, half);
        c.f[12] = 0;
        call(c, LINE_DRAW, &[target, sx(p1), sx(p2 - 0x10), sx(p2)])
    })
}
pub fn debug_menu_module_draw_cursor_trail_a(c: &mut Cpu) {
    adapt(c, debug_menu_module_draw_cursor_trail_a_entry)
}

fn debug_menu_module_draw_cursor_trail_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let p = a.d(0);
    let frame = a.d(1);
    Ok(Out::raw(debug_menu_module_draw_cursor_trail(c, p, frame)?))
}

/// `swc1` to a scratch address.
fn wrf_abs(c: &mut Cpu, address: u32, value: FpuF32) {
    c.sw(address, u64::from(value.0));
}

/// `DebugMenuModule_ctor(this, a1, a2, a3)` (0x17f7b8): the module base constructor with the
/// incoming registers, the module's vtable, the trail block cleared. Returns `this`.
pub fn debug_menu_module_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, MODULE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, dm::TRAIL + dm::TRAIL_X, 0);
    wr(c, this, dm::TRAIL + dm::TRAIL_Y, 0);
    wr(c, this, dm::VTABLE, u64::from(VT_DEBUG_MENU_MODULE));
    wr(c, this, dm::TRAIL + dm::TRAIL_PHASE_A, 0);
    wr(c, this, dm::TRAIL + dm::TRAIL_PHASE_B, 0);
    wr(c, this, dm::TRAIL + dm::TRAIL_HEAD, 0);
    call(
        c,
        MEMSET,
        &[
            sub(this, dm::TRAIL + dm::TRAIL_RING),
            0,
            u64::from(dm::TRAIL_RING_LEN * 8),
        ],
    )?;
    Ok(this)
}
pub fn debug_menu_module_ctor_a(c: &mut Cpu) {
    adapt(c, debug_menu_module_ctor_a_entry)
}

fn debug_menu_module_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(debug_menu_module_ctor(c, this, a1, a2, a3)?))
}

/// `DebugMenuModule_dtor(this, flags, a2, a3)` (0x17f838): the dtor vtable, and `operator
/// delete(this, flags & 1, a2, a3)` when bit 0 of `flags` is set. Returns the delete's answer,
/// else the vtable address.
pub fn debug_menu_module_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, dm::VTABLE, u64::from(VT_DEBUG_MENU_MODULE_DTOR));
    let delete = flags & 1;
    if delete == 0 {
        return Ok(u64::from(VT_DEBUG_MENU_MODULE_DTOR));
    }
    call(c, OPERATOR_DELETE, &[this, delete, a2, a3])
}
pub fn debug_menu_module_dtor_a(c: &mut Cpu) {
    adapt(c, debug_menu_module_dtor_a_entry)
}

fn debug_menu_module_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(debug_menu_module_dtor(c, this, flags, a2, a3)?))
}

/// Names of the debug menu module's resources.
const NAME_FONT_RESOURCE: u32 = 0x0046_0000 - 0x2b48;
const NAME_FONT_STREAM: u32 = 0x0046_0000 - 0x2b38;
const NAME_FONT_FILE: u32 = 0x0046_0000 - 0x2b20;
const NAME_BITMAP_FILE: u32 = 0x0046_0000 - 0x2b08;
const NAME_MENU_A: u32 = 0x0046_0000 - 0x2af0;
const NAME_MENU_B: u32 = 0x0046_0000 - 0x2ae0;
const NAME_FONT_UPLOAD: u32 = 0x004a_0000 + 0x1340;
const NAME_BITMAP_UPLOAD: u32 = 0x004a_0000 + 0x1348;
/// The sizes of the module's heap objects.
const FONT_OBJECT_SIZE: u64 = 0x84;
const DEBUG_MENU_SIZE: u64 = 0x8c48;
const LOBBY_MENU_SIZE: u64 = 0x1c18;

/// `DebugMenuModule_Init(this, a3)` (0x17f868): tell the engine, build the font object and load
/// the font and the bitmap, then build the two sub-menus and pick the active one. Returns what
/// the old body left in `v0`.
pub fn debug_menu_module_init(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    let engine = gpw(c, GP_ENGINE);
    vcall(c, engine, eng::VTABLE, 0x160, &[0, engine, a3])?;
    let font = call(
        c,
        OPERATOR_NEW,
        &[FONT_OBJECT_SIZE, sx(NAME_FONT_RESOURCE), 0, 0],
    )?;
    let font = call(c, STREAM_CTOR, &[font, sx(NAME_FONT_STREAM), 0])?;
    let scale = gpf(c, -0x5a2c);
    wr(c, this, dm::FONT, font);
    let font = rd(c, this, dm::FONT);
    with_font(c, font as u32, |f| {
        f.base_scale = [scale.to_f32(); 2];
        f.scale = f.base_scale;
    });
    wr(c, this, dm::FONT_ID, u64::MAX);
    let file = call(c, RESOURCE_OPEN, &[sx(NAME_FONT_FILE), 0x100])?;
    if file != 0 {
        let offset = rd(c, file, 0x14);
        let data = sub(file, offset as u32);
        let ui_engine = gpw(c, GP_UI_ENGINE);
        if data != 0 {
            let id = vcall(
                c,
                ui_engine,
                eng::VTABLE,
                0x170,
                &[data, sx(NAME_FONT_UPLOAD), 0, 1, u64::MAX],
            )?;
            wr(c, this, dm::FONT_ID, id);
        }
        call(c, FREE, &[file])?;
    }
    let file = call(c, RESOURCE_OPEN_B, &[sx(NAME_BITMAP_FILE), 0x100])?;
    let ui_engine = gpw(c, GP_ENGINE);
    let offset = rd(c, file, 0x14);
    let data = sub(file, offset as u32);
    let id = vcall(
        c,
        ui_engine,
        eng::VTABLE,
        0x170,
        &[data, sx(NAME_BITMAP_UPLOAD), 0, 1, u64::MAX],
    )?;
    wr(c, this, dm::BITMAP_ID, id);
    if file != 0 {
        call(c, FREE, &[file])?;
    }
    wr(c, this, dm::MENU_B, 0);
    wr(c, this, dm::MENU_A, 0);
    let menu = call(c, OPERATOR_NEW, &[DEBUG_MENU_SIZE, sx(NAME_MENU_A), 0, 0])?;
    let menu = call(c, DEBUG_MENU_CTOR, &[menu])?;
    wr(c, this, dm::ACTIVE_MENU, menu);
    wr(c, this, dm::MENU_A, menu);
    let lobby = call(c, OPERATOR_NEW, &[LOBBY_MENU_SIZE, sx(NAME_MENU_B), 0, 0])?;
    let lobby = call(c, LOBBY_MENU_CTOR, &[lobby])?;
    let game = gpw(c, GP_GAME_STATE);
    wr(c, this, dm::MENU_B, lobby);
    let lobby_active = rd(c, game, 0x74);
    if lobby_active == 0 {
        let menu = rd(c, this, dm::MENU_A);
        wr(c, this, dm::ACTIVE_MENU, menu);
        Ok(menu)
    } else {
        wr(c, this, dm::ACTIVE_MENU, lobby);
        Ok(lobby_active)
    }
}
pub fn debug_menu_module_init_a(c: &mut Cpu) {
    adapt(c, debug_menu_module_init_a_entry)
}

fn debug_menu_module_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(debug_menu_module_init(c, this, a3)?))
}

/// `DebugMenuModule_Enter(a1, a2, a3)` (0x17fa60): tell the engine (`a0` is the engine; the
/// incoming `a1..a3` follow), clear the debug flag and run the engine's slot `0x78` with a zero
/// vector. Returns that call's answer.
pub fn debug_menu_module_enter(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let engine = gpw(c, GP_ENGINE);
    call(c, ENGINE_ENTER, &[engine, a1, a2, a3])?;
    let address = gp_addr(c, GP_DEBUG_FLAG);
    c.sw(address, 0);
    let engine = gpw(c, GP_ENGINE);
    lend(c, 0x10, |c, vector| {
        for word in 0..3 {
            c.sw(vector + 4 * word, 0);
        }
        vcall(c, engine, eng::VTABLE, 0x78, &[sx(vector)])
    })
}
pub fn debug_menu_module_enter_a(c: &mut Cpu) {
    adapt(c, debug_menu_module_enter_a_entry)
}

fn debug_menu_module_enter_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(debug_menu_module_enter(c, a1, a2, a3)?))
}

/// `DebugMenuModule_TryExit(this, a1, a2, a3)` (0x17fab0): whether the base's exit answer is
/// non-zero (`sltu zero, v0`: an unsigned whole-register test, so a negative answer counts).
pub fn debug_menu_module_try_exit(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let answer = call(c, MODULE_TRY_EXIT_BASE, &[this, a1, a2, a3])?;
    Ok(u64::from(answer != 0))
}
pub fn debug_menu_module_try_exit_a(c: &mut Cpu) {
    adapt(c, debug_menu_module_try_exit_a_entry)
}

fn debug_menu_module_try_exit_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(debug_menu_module_try_exit(c, this, a1, a2, a3)?))
}

/// `DebugMenuModule_Shutdown(this)` (0x17fad0): destroy the two sub-menus (`vtable[8](3)`),
/// clear the game's two debug words, tell the engine to drop the font and bitmap, and release the
/// font object. Returns what the old body left in `v0`.
pub fn debug_menu_module_shutdown(c: &mut Cpu, this: u64) -> R<u64> {
    for field in [dm::MENU_A, dm::MENU_B] {
        let menu = rd(c, this, field);
        if menu != 0 {
            vcall(c, menu, 0, 8, &[3, menu])?;
        }
    }
    let game = gpw(c, GP_GAME_STATE);
    wr(c, game, GAME_DEBUG_B, 0);
    wr(c, game, GAME_DEBUG_A, 0);
    let mut v0 = game;
    let bitmap = rd(c, this, dm::BITMAP_ID);
    let engine = gpw(c, GP_ENGINE);
    if (bitmap as i64) >= 0 {
        v0 = vcall(c, engine, eng::VTABLE, 0x190, &[bitmap, engine])?;
    }
    let font_scale = rd(c, this, dm::FONT_ID);
    let engine = gpw(c, GP_ENGINE);
    if (font_scale as i64) >= 0 {
        v0 = vcall(c, engine, eng::VTABLE, 0x190, &[font_scale, engine])?;
    }
    let font = rd(c, this, dm::FONT);
    if font != 0 {
        v0 = call(c, STREAM_DTOR, &[font, 3])?;
    }
    Ok(v0)
}
pub fn debug_menu_module_shutdown_a(c: &mut Cpu) {
    adapt(c, debug_menu_module_shutdown_a_entry)
}

fn debug_menu_module_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(debug_menu_module_shutdown(c, this)?))
}

/// The game state's two debug words.
const GAME_DEBUG_A: u32 = 0x7c;
const GAME_DEBUG_B: u32 = 0x80;

/// `DebugMenuModule_v06(this, a1, a2, a3)` (0x17fb98): the base update, the active menu's
/// `vtable[0x10]` hook unless the game's flag word at `+4` is set, then the cursor trail update.
/// Returns the trail update's answer.
pub fn debug_menu_module_v06(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, MODULE_UPDATE_BASE, &[this, a1, a2, a3])?;
    let game = gpw(c, GP_GAME_STATE);
    if rd(c, game, 4) == 0 {
        let menu = rd(c, this, dm::ACTIVE_MENU);
        vcall(c, menu, 0, 0x10, &[menu])?;
    }
    call(c, UPDATE_CURSOR_TRAIL, &[sub(this, dm::TRAIL)])
}
pub fn debug_menu_module_v06_a(c: &mut Cpu) {
    adapt(c, debug_menu_module_v06_a_entry)
}

fn debug_menu_module_v06_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(debug_menu_module_v06(c, this, a1, a2, a3)?))
}

/// The names the debug menu's background quad pass uses.
const QUAD_FLAGS_NAME: u32 = 0x0050_0000 - 0xe60;

/// `DebugMenuModule_Render(this, a2, a3)` (0x17fbf0): if the engine can draw, and the module is
/// not busy, draw the full-screen backdrop quad, set the draw state, draw the cursor trail and
/// the active menu; then tell the engine the frame ended. Returns 0 when the engine could not
/// draw, else 1.
pub fn debug_menu_module_render(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    let engine = gpw(c, GP_ENGINE);
    if vcall(c, engine, eng::VTABLE, 0x88, &[engine, a2, a3])? == 0 {
        return Ok(0);
    }
    if call(c, MODULE_BUSY, &[this])? == 0 {
        let engine = gpw(c, GP_ENGINE);
        lend(c, 0x10, |c, vector| {
            for word in 0..3 {
                c.sw(vector + 4 * word, 0);
            }
            vcall(c, engine, eng::VTABLE, 0x78, &[sx(vector)])
        })?;
        let engine = gpw(c, GP_ENGINE);
        c.f[12] = 0;
        c.f[13] = 0;
        c.f[14] = 0x4420_0000;
        c.f[15] = 0x43f0_0000;
        c.f[16] = 0xbf80_0000;
        c.f[17] = FpuF32::ONE.0;
        vcall(c, engine, eng::VTABLE, 0xd0, &[0, 0, engine])?;
        let engine = gpw(c, GP_ENGINE);
        vcall(
            c,
            engine,
            eng::VTABLE,
            0x110,
            &[sx(QUAD_FLAGS_NAME), engine],
        )?;
        let engine = gpw(c, GP_ENGINE);
        set_trail_draw_state(c, engine);
        let frame = rd(c, this, dm::FONT_ID);
        call(c, DRAW_CURSOR_TRAIL, &[sub(this, dm::TRAIL), frame])?;
        let engine = gpw(c, GP_ENGINE);
        let block = rd(c, engine, eng::FLAG_BLOCK);
        let word = c.lw(at(block, 8)) as u32;
        c.sw(at(block, 8), u64::from((word & !0x3e0) | 0x120));
        let menu = rd(c, this, dm::ACTIVE_MENU);
        vcall(c, menu, 0, 0x18, &[menu])?;
    }
    let engine = gpw(c, GP_ENGINE);
    vcall(c, engine, eng::VTABLE, 0xa0, &[engine])?;
    Ok(1)
}
pub fn debug_menu_module_render_a(c: &mut Cpu) {
    adapt(c, debug_menu_module_render_a_entry)
}

fn debug_menu_module_render_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(debug_menu_module_render(c, this, a2, a3)?))
}

// ---------------------------------------------------------------------------------------------
// FrontEnd_StaticInitDestroy.

/// Where a static store goes.
#[derive(Clone, Copy)]
enum Place {
    /// An absolute address in the front end's static colour block.
    Abs(u32),
    /// `gp + offset`: the static table in `.sdata`.
    Gp(i32),
}

/// What a static store writes.
#[derive(Clone, Copy)]
enum Source {
    /// A constant word (a float's bits, an integer).
    Bits(u32),
    /// The `.lit4` float at `gp + offset` (read when the store happens).
    Lit(i32),
}

/// One store of the initialiser.
#[derive(Clone, Copy)]
struct Store {
    place: Place,
    source: Source,
    /// A byte store (`sb`) instead of a word store.
    byte: bool,
}

const fn aw(address: u32, source: Source) -> Store {
    Store {
        place: Place::Abs(address),
        source,
        byte: false,
    }
}

const fn gw(offset: i32, source: Source) -> Store {
    Store {
        place: Place::Gp(offset),
        source,
        byte: false,
    }
}

const fn gb(offset: i32, value: u8) -> Store {
    Store {
        place: Place::Gp(offset),
        source: Source::Bits(value as u32),
        byte: true,
    }
}

const fn lit(offset: i32) -> Source {
    Source::Lit(offset)
}

const fn val(bits: u32) -> Source {
    Source::Bits(bits)
}

/// The stores `FrontEnd_StaticInitDestroy(1, 0xffff)` makes, in the old body's order: the
/// front end's colour and vector globals (`0x4c6328..0x4c6850`, mostly `.lit4` floats and 0.0 /
/// 0.5 / 1.0) and the `.sdata` byte/word table at `gp + 0x1d10..0x1d9c`, whose entries pair a
/// code byte with `index << 8`.
const STATIC_INIT: &[Store] = &[
    aw(0x004c6338, lit(-0x58f4)),
    aw(0x004c6348, lit(-0x58f0)),
    aw(0x004c6358, lit(-0x58ec)),
    aw(0x004c6364, lit(-0x58e8)),
    aw(0x004c6378, lit(-0x58e4)),
    aw(0x004c6368, lit(-0x58e0)),
    aw(0x004c6388, lit(-0x58dc)),
    aw(0x004c6394, lit(-0x58d8)),
    aw(0x004c63a8, lit(-0x58d4)),
    aw(0x004c6398, lit(-0x58d0)),
    aw(0x004c6328, val(0x3f800000)),
    aw(0x004c6334, val(0x3f000000)),
    aw(0x004c6354, val(0x0)),
    aw(0x004c635c, lit(-0x58cc)),
    aw(0x004c6360, lit(-0x58c8)),
    aw(0x004c636c, lit(-0x58c4)),
    aw(0x004c6370, lit(-0x58c0)),
    aw(0x004c6374, val(0x0)),
    aw(0x004c6384, val(0x0)),
    aw(0x004c638c, lit(-0x58bc)),
    aw(0x004c6390, lit(-0x58b8)),
    aw(0x004c639c, lit(-0x58b4)),
    aw(0x004c63a4, val(0x3f800000)),
    aw(0x004c632c, val(0x3f800000)),
    aw(0x004c6330, val(0x3f800000)),
    aw(0x004c633c, val(0x3f800000)),
    aw(0x004c6340, val(0x3f800000)),
    aw(0x004c6344, val(0x0)),
    aw(0x004c634c, val(0x3f800000)),
    aw(0x004c6350, val(0x3f800000)),
    aw(0x004c637c, val(0x3f800000)),
    aw(0x004c6380, val(0x3f800000)),
    aw(0x004c63a0, val(0x3f800000)),
    aw(0x004c63ac, lit(-0x58b0)),
    aw(0x004c63b8, lit(-0x58ac)),
    aw(0x004c63c4, lit(-0x58a8)),
    aw(0x004c63f4, lit(-0x58a4)),
    aw(0x004c63b0, lit(-0x58a0)),
    aw(0x004c63b4, val(0x0)),
    aw(0x004c63bc, lit(-0x589c)),
    aw(0x004c63c0, lit(-0x5898)),
    aw(0x004c63c8, val(0x3f800000)),
    aw(0x004c63d4, val(0x3f800000)),
    aw(0x004c63d8, val(0x3f800000)),
    aw(0x004c63e4, val(0x0)),
    aw(0x004c63e8, val(0x3f800000)),
    aw(0x004c63f0, lit(-0x5894)),
    aw(0x004c63f8, val(0x3f800000)),
    aw(0x004c6404, val(0x3f800000)),
    aw(0x004c6408, val(0x3f800000)),
    aw(0x004c6414, val(0x3f800000)),
    aw(0x004c6418, val(0x3f800000)),
    aw(0x004c6424, val(0x0)),
    aw(0x004c6428, val(0x3f800000)),
    aw(0x004c63cc, val(0x3f800000)),
    aw(0x004c63d0, val(0x3f800000)),
    aw(0x004c63dc, val(0x0)),
    aw(0x004c63e0, val(0x0)),
    aw(0x004c63ec, lit(-0x58a4)),
    aw(0x004c63fc, val(0x3f800000)),
    aw(0x004c6400, val(0x3f800000)),
    aw(0x004c640c, val(0x3f800000)),
    aw(0x004c6410, val(0x3f800000)),
    aw(0x004c641c, val(0x0)),
    aw(0x004c6420, val(0x0)),
    aw(0x004c642c, val(0x0)),
    aw(0x004c6430, val(0x0)),
    aw(0x004c6434, val(0x0)),
    aw(0x004c6484, lit(-0x5890)),
    aw(0x004c6498, lit(-0x588c)),
    aw(0x004c6438, val(0x3f800000)),
    aw(0x004c6444, val(0x3f800000)),
    aw(0x004c6448, val(0x3f800000)),
    aw(0x004c6454, val(0x3f000000)),
    aw(0x004c6458, val(0x3f800000)),
    aw(0x004c6464, val(0x3f000000)),
    aw(0x004c6468, val(0x3f800000)),
    aw(0x004c6474, val(0x3f000000)),
    aw(0x004c6478, val(0x3f800000)),
    aw(0x004c647c, lit(-0x5888)),
    aw(0x004c6480, lit(-0x5884)),
    aw(0x004c6488, val(0x3f800000)),
    aw(0x004c6490, lit(-0x5880)),
    aw(0x004c6494, val(0x0)),
    aw(0x004c649c, lit(-0x587c)),
    aw(0x004c64a0, lit(-0x5878)),
    aw(0x004c64a4, val(0x0)),
    aw(0x004c64a8, val(0x3f800000)),
    aw(0x004c64b4, val(0x3f800000)),
    aw(0x004c64b8, val(0x3f800000)),
    aw(0x004c643c, val(0x3f800000)),
    aw(0x004c6440, val(0x3f800000)),
    aw(0x004c644c, val(0x3f000000)),
    aw(0x004c6450, val(0x3f800000)),
    aw(0x004c645c, val(0x3f000000)),
    aw(0x004c6460, val(0x3f800000)),
    aw(0x004c646c, val(0x3f000000)),
    aw(0x004c6470, val(0x3f800000)),
    aw(0x004c648c, val(0x3f800000)),
    aw(0x004c64ac, val(0x3f800000)),
    aw(0x004c64b0, val(0x3f800000)),
    aw(0x004c64bc, val(0x3f800000)),
    aw(0x004c64e4, lit(-0x5874)),
    aw(0x004c6504, lit(-0x5870)),
    aw(0x004c64c0, lit(-0x586c)),
    aw(0x004c64c4, val(0x0)),
    aw(0x004c64c8, val(0x3f800000)),
    aw(0x004c64d0, lit(-0x5864)),
    aw(0x004c64cc, lit(-0x5868)),
    aw(0x004c64d4, val(0x0)),
    aw(0x004c64d8, val(0x3f800000)),
    aw(0x004c64dc, lit(-0x5860)),
    aw(0x004c64e0, lit(-0x585c)),
    aw(0x004c64e8, val(0x3f800000)),
    aw(0x004c64f0, lit(-0x5858)),
    aw(0x004c64f4, val(0x3f800000)),
    aw(0x004c64f8, val(0x3f800000)),
    aw(0x004c64fc, lit(-0x5854)),
    aw(0x004c6508, val(0x3f800000)),
    aw(0x004c6518, val(0x3f800000)),
    aw(0x004c6514, val(0x3f800000)),
    aw(0x004c6524, val(0x3f800000)),
    aw(0x004c6528, val(0x3f800000)),
    aw(0x004c652c, lit(-0x5850)),
    aw(0x004c6530, lit(-0x584c)),
    aw(0x004c6534, val(0x0)),
    aw(0x004c6538, val(0x3f800000)),
    aw(0x004c64ec, lit(-0x5848)),
    aw(0x004c6500, val(0x3f800000)),
    aw(0x004c650c, val(0x3f800000)),
    aw(0x004c6510, val(0x3f800000)),
    aw(0x004c651c, val(0x3f800000)),
    aw(0x004c6520, val(0x3f800000)),
    aw(0x004c653c, val(0x3f800000)),
    aw(0x004c6540, val(0x3f800000)),
    aw(0x004c6544, val(0x3f800000)),
    aw(0x004c6578, lit(-0x5844)),
    aw(0x004c6594, lit(-0x5840)),
    aw(0x004c65a4, lit(-0x583c)),
    aw(0x004c65c4, lit(-0x5838)),
    aw(0x004c6548, val(0x3f800000)),
    aw(0x004c654c, lit(-0x5834)),
    aw(0x004c6554, val(0x0)),
    aw(0x004c6558, val(0x3f800000)),
    aw(0x004c6564, val(0x3f800000)),
    aw(0x004c6568, val(0x3f800000)),
    aw(0x004c6574, val(0x0)),
    aw(0x004c6584, val(0x0)),
    aw(0x004c6588, val(0x3f800000)),
    aw(0x004c658c, lit(-0x5830)),
    aw(0x004c6590, lit(-0x582c)),
    aw(0x004c6598, val(0x3f800000)),
    aw(0x004c659c, lit(-0x5828)),
    aw(0x004c65a8, val(0x3f800000)),
    aw(0x004c65b0, lit(-0x5824)),
    aw(0x004c65b4, val(0x0)),
    aw(0x004c65b8, val(0x3f800000)),
    aw(0x004c65bc, lit(-0x5820)),
    aw(0x004c65c8, val(0x3f800000)),
    aw(0x004c6550, val(0x3f800000)),
    aw(0x004c655c, val(0x3f800000)),
    aw(0x004c6560, val(0x3f800000)),
    aw(0x004c656c, val(0x3f800000)),
    aw(0x004c6570, val(0x0)),
    aw(0x004c657c, val(0x0)),
    aw(0x004c6580, val(0x0)),
    aw(0x004c65a0, val(0x3f800000)),
    aw(0x004c65ac, val(0x3f800000)),
    aw(0x004c65c0, val(0x3f800000)),
    aw(0x004c65cc, val(0x3f800000)),
    aw(0x004c6624, lit(-0x581c)),
    aw(0x004c6634, lit(-0x5818)),
    aw(0x004c65d4, val(0x3f800000)),
    aw(0x004c65d8, val(0x3f800000)),
    aw(0x004c65e4, lit(-0x5848)),
    aw(0x004c65e8, val(0x3f800000)),
    aw(0x004c65f4, val(0x0)),
    aw(0x004c65f8, val(0x3f800000)),
    aw(0x004c6604, val(0x0)),
    aw(0x004c6608, val(0x3f800000)),
    aw(0x004c6614, val(0x0)),
    aw(0x004c6618, val(0x3f800000)),
    aw(0x004c661c, lit(-0x5814)),
    aw(0x004c6628, val(0x3f800000)),
    aw(0x004c6630, lit(-0x5810)),
    aw(0x004c6638, val(0x3f800000)),
    aw(0x004c6640, lit(-0x580c)),
    aw(0x004c6644, val(0x0)),
    aw(0x004c6648, val(0x3f800000)),
    aw(0x004c664c, lit(-0x5808)),
    aw(0x004c6650, lit(-0x5804)),
    aw(0x004c65d0, val(0x3f800000)),
    aw(0x004c65dc, lit(-0x5848)),
    aw(0x004c65e0, val(0x3f800000)),
    aw(0x004c65ec, val(0x3f800000)),
    aw(0x004c65f0, val(0x0)),
    aw(0x004c65fc, val(0x3f800000)),
    aw(0x004c6600, val(0x0)),
    aw(0x004c660c, val(0x3f800000)),
    aw(0x004c6610, val(0x0)),
    aw(0x004c6620, val(0x3f800000)),
    aw(0x004c662c, val(0x3f800000)),
    aw(0x004c663c, val(0x3f800000)),
    aw(0x004c6654, val(0x0)),
    gb(0x1d18, 0x0),
    gb(0x1d20, 0x1),
    gb(0x1d28, 0x2),
    gb(0x1d30, 0x3),
    aw(0x004c6674, lit(-0x5800)),
    aw(0x004c6684, lit(-0x57fc)),
    aw(0x004c6658, val(0x3f800000)),
    aw(0x004c665c, lit(-0x57f8)),
    aw(0x004c6660, lit(-0x57f4)),
    aw(0x004c6664, val(0x0)),
    aw(0x004c6668, val(0x3f800000)),
    aw(0x004c666c, lit(-0x57f0)),
    aw(0x004c6670, lit(-0x57ec)),
    aw(0x004c6678, val(0x3f800000)),
    aw(0x004c667c, lit(-0x57e8)),
    aw(0x004c6680, lit(-0x57e4)),
    aw(0x004c6688, val(0x3f800000)),
    aw(0x004c6694, val(0x0)),
    aw(0x004c6698, val(0x3f800000)),
    aw(0x004c66a4, val(0x0)),
    gw(0x1d18, val(0x0)),
    gw(0x1d20, val(0x101)),
    gw(0x1d28, val(0x202)),
    aw(0x004c668c, val(0x0)),
    aw(0x004c6690, val(0x3f800000)),
    aw(0x004c669c, val(0x3f800000)),
    aw(0x004c66a0, val(0x0)),
    gw(0x1d14, val(0x0)),
    gw(0x1d10, val(0x0)),
    gw(0x1d30, val(0x303)),
    gb(0x1d38, 0x4),
    gb(0x1d40, 0x5),
    gb(0x1d48, 0x6),
    gb(0x1d78, 0xc),
    gb(0x1d68, 0xa),
    gb(0x1d88, 0xff),
    gb(0x1d50, 0x7),
    gb(0x1d58, 0x8),
    gb(0x1d60, 0x9),
    gb(0x1d70, 0xb),
    gb(0x1d80, 0xd),
    gw(0x1d68, val(0xa0a)),
    gw(0x1d38, val(0x404)),
    gw(0x1d48, val(0x606)),
    gw(0x1d50, val(0x707)),
    gw(0x1d58, val(0x808)),
    gw(0x1d60, val(0x909)),
    gw(0x1d70, val(0xb0b)),
    gw(0x1d80, val(0xd0d)),
    gw(0x1d88, val(0xffffffff)),
    gw(0x1d40, val(0x505)),
    gw(0x1d78, val(0xc0c)),
    aw(0x004c66a8, val(0x42c80000)),
    aw(0x004c66b8, val(0x43020000)),
    aw(0x004c66f4, lit(-0x57e0)),
    aw(0x004c6724, lit(-0x57dc)),
    aw(0x004c66ac, val(0x43000000)),
    aw(0x004c66b0, val(0x0)),
    aw(0x004c66bc, val(0x43260000)),
    aw(0x004c66c0, val(0x0)),
    aw(0x004c66c8, val(0x3f000000)),
    aw(0x004c66d4, val(0x0)),
    aw(0x004c66d8, val(0x3f800000)),
    aw(0x004c66e4, lit(-0x57d8)),
    aw(0x004c66e8, val(0x3f800000)),
    aw(0x004c66ec, lit(-0x57d4)),
    aw(0x004c66f8, val(0x3f800000)),
    aw(0x004c66fc, lit(-0x57d0)),
    aw(0x004c6704, val(0x0)),
    aw(0x004c6700, lit(-0x57cc)),
    aw(0x004c6708, val(0x3f800000)),
    aw(0x004c6714, val(0x3f800000)),
    aw(0x004c6718, val(0x3f800000)),
    aw(0x004c671c, lit(-0x5848)),
    aw(0x004c6728, val(0x3f800000)),
    aw(0x004c66cc, val(0x0)),
    aw(0x004c66d0, val(0x0)),
    aw(0x004c66dc, lit(-0x57d8)),
    aw(0x004c66e0, lit(-0x57d8)),
    aw(0x004c66f0, lit(-0x57e0)),
    aw(0x004c670c, val(0x3f800000)),
    aw(0x004c6710, val(0x3f800000)),
    aw(0x004c6720, lit(-0x57dc)),
    aw(0x004c672c, val(0x0)),
    aw(0x004c6730, val(0x3f800000)),
    aw(0x004c6734, val(0x0)),
    aw(0x004c6784, lit(-0x57c8)),
    aw(0x004c6738, val(0x3f800000)),
    aw(0x004c6744, val(0x0)),
    aw(0x004c6748, val(0x3f800000)),
    aw(0x004c6754, val(0x0)),
    aw(0x004c6758, val(0x3f800000)),
    aw(0x004c6764, val(0x3f800000)),
    aw(0x004c6768, val(0x3f800000)),
    aw(0x004c6774, val(0x3f800000)),
    aw(0x004c6778, val(0x3f800000)),
    aw(0x004c6780, lit(-0x57c4)),
    aw(0x004c6788, val(0x3f800000)),
    aw(0x004c6794, val(0x3f800000)),
    aw(0x004c6798, val(0x3f800000)),
    aw(0x004c67a4, val(0x0)),
    aw(0x004c67a8, val(0x3f800000)),
    aw(0x004c6740, val(0x0)),
    aw(0x004c673c, val(0x0)),
    aw(0x004c674c, val(0x3f800000)),
    aw(0x004c6750, val(0x3f800000)),
    aw(0x004c675c, val(0x3f800000)),
    aw(0x004c6760, val(0x3f800000)),
    aw(0x004c676c, val(0x3f000000)),
    aw(0x004c6770, val(0x3f800000)),
    gb(0x1d90, 0x0),
    gw(0x1d94, val(0x0)),
    gw(0x1d98, val(0x0)),
    gw(0x1d9c, val(0x0)),
    aw(0x004c677c, val(0x0)),
    aw(0x004c678c, val(0x3f800000)),
    aw(0x004c6790, val(0x3f800000)),
    aw(0x004c679c, val(0x0)),
    aw(0x004c67a0, val(0x0)),
    aw(0x004c67ac, lit(-0x57c0)),
    aw(0x004c67b4, lit(-0x57bc)),
    aw(0x004c67b8, lit(-0x57c0)),
    aw(0x004c67e4, val(0x3e800000)),
    aw(0x004c67f8, lit(-0x57b8)),
    aw(0x004c6804, val(0x0)),
    aw(0x004c6818, lit(-0x57d8)),
    aw(0x004c67b0, lit(-0x57b4)),
    aw(0x004c67c4, val(0x0)),
    aw(0x004c67c8, val(0x3f800000)),
    aw(0x004c67d4, val(0x3f800000)),
    aw(0x004c67d8, val(0x3f800000)),
    aw(0x004c67e0, val(0x3f000000)),
    aw(0x004c67e8, val(0x3f800000)),
    aw(0x004c67f4, val(0x0)),
    aw(0x004c6808, val(0x3f800000)),
    aw(0x004c6814, val(0x3f800000)),
    aw(0x004c6824, val(0x3f800000)),
    aw(0x004c6828, val(0x3f800000)),
    aw(0x004c67bc, val(0x0)),
    aw(0x004c67c0, val(0x0)),
    aw(0x004c67cc, val(0x3f800000)),
    aw(0x004c67d0, val(0x3f800000)),
    aw(0x004c67dc, val(0x3f800000)),
    aw(0x004c67ec, val(0x0)),
    aw(0x004c67f0, val(0x0)),
    aw(0x004c67fc, val(0x0)),
    aw(0x004c6800, val(0x0)),
    aw(0x004c680c, val(0x3f800000)),
    aw(0x004c6810, val(0x3f800000)),
    aw(0x004c681c, val(0x3f800000)),
    aw(0x004c6820, val(0x3f800000)),
    aw(0x004c682c, val(0x3f800000)),
    aw(0x004c6830, val(0x3f800000)),
    aw(0x004c6834, val(0x3f800000)),
    aw(0x004c6844, val(0x3f800000)),
    aw(0x004c6838, val(0x3f800000)),
    aw(0x004c683c, val(0x3f800000)),
    aw(0x004c6840, val(0x3f800000)),
];

/// What the old body leaves in `v0` after the initialiser (the last base register it used).
const STATIC_INIT_V0: u64 = 0x004c_6828;
/// The static object `FrontEnd_StaticInitDestroy(0, 0xffff)` destroys (`gp + 0x1d90`).
const STATIC_OBJECT: i32 = 0x1d90;

/// `FrontEnd_StaticInitDestroy(init, magic, a2, a3)` (0x1dbc98): with `magic == 0xffff`,
/// `init != 0` builds the front end's static colour and vector globals, `init == 0` destroys the
/// static object at `gp + 0x1d90` (forwarding `magic`, `a2` and `a3` to its destructor). Any other
/// `magic` does nothing. Returns what the old body left in `v0`.
pub fn front_end_static_init_destroy(
    c: &mut Cpu,
    init: u64,
    magic: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    if magic != 0xffff {
        return Ok(0xffff);
    }
    if init == 0 {
        let object = sx(gp_addr(c, STATIC_OBJECT));
        return call(c, STATIC_DESTROY_OBJECT, &[object, magic, a2, a3]);
    }
    for store in STATIC_INIT {
        let address = match store.place {
            Place::Abs(address) => address,
            Place::Gp(offset) => gp_addr(c, offset),
        };
        let bits = match store.source {
            Source::Bits(bits) => bits,
            Source::Lit(offset) => {
                let source = gp_addr(c, offset);
                c.lwu(source) as u32
            }
        };
        if store.byte {
            c.sb(address, u64::from(bits));
        } else {
            c.sw(address, u64::from(bits));
        }
    }
    Ok(STATIC_INIT_V0)
}
pub fn front_end_static_init_destroy_a(c: &mut Cpu) {
    adapt(c, front_end_static_init_destroy_a_entry)
}

fn front_end_static_init_destroy_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let init = a.d(0);
    let magic = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(front_end_static_init_destroy(
        c, init, magic, a2, a3,
    )?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenFinishOv.

/// The overlay's resource names (`0x46e340`-based screen name, the list item names, the text
/// labels).
const NAME_OV_OBJECT: u32 = 0x0047_0000 - 0x17e8;
const NAME_OV_TEXT_A: u32 = 0x0047_0000 - 0x17d8;
const NAME_OV_TEXT_B: u32 = 0x0047_0000 - 0x17c8;
const NAME_OV_TEXT_C: u32 = 0x0047_0000 - 0x17b8;
const NAME_OV_TEXT_D: u32 = 0x0047_0000 - 0x17a8;
const NAME_OV_LIST: u32 = 0x0047_0000 - 0x1798;
const NAME_OV_PLATE: u32 = 0x0047_0000 - 0x1788;
const NAME_OV_FINAL_A: u32 = 0x0047_0000 - 0x1778;
const NAME_OV_FINAL_B: u32 = 0x004a_0000 + 0x21a0;
const NAME_OV_ITEM_FORMAT: u32 = 0x004a_0000 + 0x2198;
const NAME_OV_ALT_BASE: u32 = 0x0047_0000 - 0x1860;
const NAME_OV_ALT_1: u32 = 0x004a_0000 + 0x2180;
const NAME_OV_ALT_2: u32 = 0x004a_0000 + 0x2188;
const NAME_OV_ALT_3: u32 = 0x004a_0000 + 0x2190;
/// The overlay's per-rank scale (`gp - 0x5790`).
const GP_OV_RANK_SCALE: i32 = -0x5790;
/// The heads-up text mode the overlay switches the HUD to when nothing else applies.
const HUD_MODE_FINISH: u64 = 0xe;

/// Whether the overlay shows its alternate text: the final heat (3), or the settings table's
/// mode byte `+0x4a` is 4.
fn ov_alternate(c: &mut Cpu, heat: u64) -> bool {
    heat == 3 || c.lb(SETTINGS_TABLE + 0x4a) == 4
}

/// `OVScreenFinishOv_Init(this, a1, a2, a3)` (0x1e7bb0): add the overlay's screen, set up its
/// player-dependent text and list items, switch the alternate texts and decide between the
/// finish labels and the HUD. Returns what the old body left in `v0` (the last call's answer).
pub fn ov_finish_init(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let ui_engine = rd(c, this, ui::ENGINE);
    let hash = call(c, STR_HASH, &[sx(NAME_OV_FINISH), a1, a2, a3])?;
    let screen = call(c, UI_ADD_SCREEN, &[ui_engine, this, hash, 0])?;
    wr(c, this, ui::SCREEN, screen);
    if screen != 0 {
        call(c, UI_PLAY_FRAME, &[screen, 0, 0])?;
    }
    call(c, OV_BASE_INIT, &[this])?;
    wr(c, this, ov::TIMER, 0);
    let hash = call(c, STR_HASH, &[sx(NAME_OV_OBJECT)])?;
    let screen = rd(c, this, ui::SCREEN);
    let object = call(c, UI_OBJECT_BY_HASH, &[screen, hash])?;
    if object != 0 {
        let flags = rd(c, object, ov::FLAG_WORD) | 8;
        wr(c, object, ov::FLAG_WORD, flags);
    }
    let game = gpw(c, GP_GAME_STATE);
    let manager = rd(c, game, 0xc0) as u32;
    // Four player-record lookups: `GET_PLAYER_FIELD(GET_PLAYER_SLOT(), field)`. Field 0 is not
    // used; field 1 names the player, 8 the plate record, 0xd the text-mode record.
    let slot = call(c, GET_PLAYER_SLOT, &[])?;
    call(c, GET_PLAYER_FIELD, &[slot, 0])?;
    let slot = call(c, GET_PLAYER_SLOT, &[])?;
    let player_source = call(c, GET_PLAYER_FIELD, &[slot, 1])?;
    let slot = call(c, GET_PLAYER_SLOT, &[])?;
    let plate_record = call(c, GET_PLAYER_FIELD, &[slot, 8])?;
    let slot = call(c, GET_PLAYER_SLOT, &[])?;
    let mode_record = call(c, GET_PLAYER_FIELD, &[slot, 0xd])?;
    let player = call(c, GET_PLAYER_INDEX, &[player_source, 0])?;
    let player_offset = (player as u32) << 2;
    let heat = read_game_mode_man(c, manager, |m| sx(m.heat_num as u32));
    let target_rank = c.lw(OV_RANK_TABLE_B.wrapping_add(player_offset));
    for name in [
        NAME_OV_TEXT_A,
        NAME_OV_TEXT_B,
        NAME_OV_TEXT_C,
        NAME_OV_TEXT_D,
    ] {
        call(c, UI_SET_TEXT, &[this, sx(name)])?;
    }
    let hash = call(c, STR_HASH, &[sx(NAME_OV_LIST)])?;
    let screen = rd(c, this, ui::SCREEN);
    let list = call(c, UI_OBJECT_BY_HASH, &[screen, hash])?;
    let total = c.lw(OV_RANK_TABLE_A.wrapping_add(player_offset));
    // An unsigned word to float: halve with the low bit kept, convert, double.
    let total_f = if (total as i64) < 0 {
        let halved = sx((total as u32) >> 1);
        let rounded = (total & 1) | halved;
        let f = FpuF32::from_i32(rounded as u32 as i32);
        f + f
    } else {
        FpuF32::from_i32(total as u32 as i32)
    };
    let scale = gpf(c, GP_OV_RANK_SCALE);
    let scaled = total_f * scale;
    let shown_rank = sx((target_rank as u32).wrapping_add(1));
    c.f[12] = scaled.0;
    let size_seed = call(c, FLOAT_TO_INT, &[])?;
    let size = call(c, OV_SET_SIZE, &[size_seed])?;
    call(c, OV_FINISH_BASE_A, &[list, size])?;
    // The list items `<format>1..6`: all start hidden, the one of the player's rank is shown.
    lend(c, 0x30, |c, buffer| -> R<()> {
        for index in 1..7u64 {
            call(c, SPRINTF, &[sx(buffer), sx(NAME_OV_ITEM_FORMAT), index])?;
            let hash = call(c, STR_HASH, &[sx(buffer)])?;
            let screen = rd(c, this, ui::SCREEN);
            let item = call(c, UI_OBJECT_BY_HASH, &[screen, hash])?;
            vcall(c, item, ui::VTABLE, 0x48, &[0])?;
            if index == shown_rank {
                vcall(c, item, ui::VTABLE, 0x48, &[1])?;
            }
        }
        Ok(())
    })?;
    // The alternate text pass: the mode record's word at +0x14 picks which label set to show.
    let text_mode = rd(c, mode_record, 0x14);
    let alternate = text_mode == 0 && ov_alternate(c, heat);
    let address = gp_addr(c, GP_OV_ALT_FLAG);
    if alternate {
        c.sw(address, 1);
        call(c, UI_SET_TEXT_ALT, &[this, sx(NAME_OV_ALT_BASE)])?;
    } else {
        c.sw(address, 0);
        call(c, UI_SET_TEXT, &[this, sx(NAME_OV_ALT_BASE)])?;
    }
    for (mode, name) in [
        (1u64, NAME_OV_ALT_1),
        (2, NAME_OV_ALT_2),
        (3, NAME_OV_ALT_3),
    ] {
        let current = rd(c, mode_record, 0x14);
        let target = if current == mode && ov_alternate(c, heat) {
            UI_SET_TEXT_ALT
        } else {
            UI_SET_TEXT
        };
        call(c, target, &[this, sx(name)])?;
    }
    let hash = call(c, STR_HASH, &[sx(NAME_OV_PLATE)])?;
    let screen = rd(c, this, ui::SCREEN);
    let plate = call(c, UI_OBJECT_BY_HASH, &[screen, hash])?;
    let both_negative =
        (rd(c, plate_record, 0x18) as i64) < 0 && (rd(c, plate_record, 0x1c) as i64) < 0;
    vcall(c, plate, ui::VTABLE, 0x48, &[u64::from(!both_negative)])?;
    let game = gpw(c, GP_GAME_STATE);
    let records = rd(c, game, 0x84);
    let slots = module_ai(c, records);
    let player_object = ai_rider(c, slots, player_offset);
    let mode_49 = c.lb(SETTINGS_TABLE + 0x49);
    let finish_labels = mode_49 == 2
        || read_rider(c, player_object as u32, |r| r.did_not_finish) != 0
        || matches!(c.lb(SETTINGS_TABLE + 0x4a), 6..=8);
    if finish_labels {
        call(c, UI_SET_TEXT, &[this, sx(NAME_OV_FINAL_A)])?;
        call(c, UI_SET_TEXT, &[this, sx(NAME_OV_FINAL_B)])
    } else {
        let hud = call(c, GAME_HUD_QUERY, &[])?;
        call(c, GAME_HUD_SET, &[hud, HUD_MODE_FINISH])
    }
}
pub fn ov_finish_init_a(c: &mut Cpu) {
    adapt(c, ov_finish_init_a_entry)
}

fn ov_finish_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_finish_init(c, this, a1, a2, a3)?))
}

/// The per-frame step of the finish timer (`gp - 0x578c`).
const GP_OV_TIMER_STEP: i32 = -0x578c;
/// Seconds the finish overlay stays up when the player did not finish / finished.
const OV_HOLD_RECORD: FpuF32 = FpuF32(0x3f80_0000);
const OV_HOLD_DEFAULT: FpuF32 = FpuF32(0x4040_0000);

/// `OVScreenFinishOv_Update(this, a1, a2, a3)` (0x1e8098): the base overlay update, then, while
/// the overlay is active, advance its timer and, once it reaches the hold time (1 s when the
/// player did not finish, else 3 s), close the HUD and release the game's overlay
/// object. Returns what the old body left in `v0`.
pub fn ov_finish_update(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let slot = call(c, GET_PLAYER_SLOT, &[this, a1, a2, a3])?;
    let player_source = call(c, GET_PLAYER_FIELD, &[slot, 1])?;
    let player = call(c, GET_PLAYER_INDEX, &[player_source, 0])?;
    let game = gpw(c, GP_GAME_STATE);
    let records = rd(c, game, 0x84);
    let slots = module_ai(c, records);
    let player_object = ai_rider(c, slots, (player as u32) << 2);
    let hold = if read_rider(c, player_object as u32, |r| r.did_not_finish) != 0 {
        OV_HOLD_RECORD
    } else {
        OV_HOLD_DEFAULT
    };
    call(c, OV_BASE_UPDATE, &[this])?;
    let timer = rdf(c, this, ov::TIMER);
    let step = gpf(c, GP_OV_TIMER_STEP);
    let active = rd(c, this, ov::ACTIVE);
    let timer = timer + step;
    wrf(c, this, ov::TIMER, timer);
    if active == 0 {
        return Ok(active);
    }
    let game = gpw(c, GP_GAME_STATE);
    if !hold.le(timer) {
        return Ok(game);
    }
    let records = rd(c, game, 0x84);
    let screen = module_ui(c, records);
    // The game module is typed state: the register-level callees read it from its block.
    c.release_object(records as u32);
    call(c, UI_CLOSE_SCREEN, &[sub(screen, 0x18)])?;
    let game = gpw(c, GP_GAME_STATE);
    let records = rd(c, game, 0x84);
    c.release_object(records as u32);
    call(c, OV_RELEASE, &[records])
}
pub fn ov_finish_update_a(c: &mut Cpu) {
    adapt(c, ov_finish_update_a_entry)
}

fn ov_finish_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_finish_update(c, this, a1, a2, a3)?))
}

/// `OVScreenFinishOv_OnWidgetAction(this, event, action, a3)` (0x1e8160): for action 5 of a
/// real event while the overlay is active, close the HUD and release the game's overlay object.
/// Leaves `v0` alone for a null event, 5 for any other action, the game state pointer when the
/// overlay is idle, else the release's answer.
pub fn ov_finish_on_widget_action(
    c: &mut Cpu,
    this: u64,
    event: u64,
    action: u64,
    a3: u64,
) -> R<Option<u64>> {
    if event == 0 {
        return Ok(None);
    }
    if action != 5 {
        return Ok(Some(5));
    }
    let active = rd(c, this, ov::ACTIVE);
    let game = gpw(c, GP_GAME_STATE);
    if active == 0 {
        return Ok(Some(game));
    }
    let records = rd(c, game, 0x84);
    let screen = module_ui(c, records);
    call(c, UI_CLOSE_SCREEN, &[sub(screen, 0x18), event, action, a3])?;
    call(c, OV_RELEASE, &[records]).map(Some)
}
pub fn ov_finish_on_widget_action_a(c: &mut Cpu) {
    adapt(c, ov_finish_on_widget_action_a_entry)
}

fn ov_finish_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let action = a.d(2);
    let a3 = a.d(3);
    Ok(ov_finish_on_widget_action(c, this, event, action, a3)?.map_or(Out::VOID, Out::raw))
}

/// `OVScreenFinishOv_OnEvent(this, event)` (0x1e81d0): event 0 or 1 sets the active flag to it;
/// answers 0.
pub fn ov_finish_on_event(c: &mut Cpu, this: u64, event: u64) -> u64 {
    if event == 0 {
        wr(c, this, ov::ACTIVE, 0);
    } else if event == 1 {
        wr(c, this, ov::ACTIVE, event);
    }
    0
}
pub fn ov_finish_on_event_a(c: &mut Cpu) {
    adapt(c, ov_finish_on_event_a_entry)
}

fn ov_finish_on_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    Ok(Out::raw(ov_finish_on_event(c, this, event)))
}

/// The replacements of this unit are not installed yet: the orchestrator installs after the
/// combined qualification (`CANDIDATES`).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_f2d0,
        debug_menu_module_update_cursor_trail_a,
        "DebugMenuModule_UpdateCursorTrail",
    ),
    (
        0x0017_f500,
        debug_menu_module_draw_cursor_trail_a,
        "DebugMenuModule_DrawCursorTrail",
    ),
    (
        0x0017_f7b8,
        debug_menu_module_ctor_a,
        "DebugMenuModule_ctor",
    ),
    (
        0x0017_f838,
        debug_menu_module_dtor_a,
        "DebugMenuModule_dtor",
    ),
    (
        0x0017_f868,
        debug_menu_module_init_a,
        "DebugMenuModule_Init",
    ),
    (
        0x0017_fa60,
        debug_menu_module_enter_a,
        "DebugMenuModule_Enter",
    ),
    (
        0x0017_fab0,
        debug_menu_module_try_exit_a,
        "DebugMenuModule_TryExit",
    ),
    (
        0x001d_bc98,
        front_end_static_init_destroy_a,
        "FrontEnd_StaticInitDestroy",
    ),
    (
        0x001d_ede8,
        popup_screen_pos_dtor_a,
        "cFEPopupScreenPos_dtor",
    ),
    (
        0x001d_ee10,
        popup_screen_pos_init_a,
        "cFEPopupScreenPos_Init",
    ),
    (0x001d_f028, popup_screen_pos_v23_a, "cFEPopupScreenPos_v23"),
    (
        0x001d_f050,
        popup_screen_pos_update_a,
        "cFEPopupScreenPos_Update",
    ),
    (
        0x001d_f378,
        popup_screen_pos_transition_out_a,
        "cFEPopupScreenPos_TransitionOut",
    ),
    (
        0x001d_f5c8,
        online_main_menu_ctor_2_a,
        "cFEStateOnlineMainMenu_ctor_2",
    ),
    (
        0x001d_f608,
        online_main_menu_dtor_a,
        "cFEStateOnlineMainMenu_dtor",
    ),
    (
        0x001d_f638,
        quick_play_popup_ctor_2_a,
        "cFEStateNetQuickPlayPopup_ctor_2",
    ),
    (
        0x001d_f678,
        quick_play_popup_dtor_a,
        "cFEStateNetQuickPlayPopup_dtor",
    ),
    (
        0x001d_f6a0,
        quick_play_popup_transition_out_a,
        "cFEStateNetQuickPlayPopup_TransitionOut",
    ),
    (
        0x001d_f900,
        net_help_popup_ctor_2_a,
        "cFEStateNetHelpPopup_ctor_2",
    ),
    (
        0x001d_f960,
        net_help_popup_dtor_a,
        "cFEStateNetHelpPopup_dtor",
    ),
    (
        0x001d_f988,
        net_help_popup_transition_out_a,
        "cFEStateNetHelpPopup_TransitionOut",
    ),
    (
        0x001d_fc90,
        concept_arts_ctor_2_a,
        "cFEStateRewardGalleryConceptArts_ctor_2",
    ),
    (
        0x001d_fcc8,
        concept_arts_dtor_a,
        "cFEStateRewardGalleryConceptArts_dtor",
    ),
    (
        0x001d_fd28,
        concept_arts_get_item_record_a,
        "cFEStateRewardGalleryConceptArts_GetItemRecord",
    ),
    (
        0x001d_fd38,
        concept_arts_get_item_price_a,
        "cFEStateRewardGalleryConceptArts_GetItemPrice",
    ),
    (
        0x001d_fd50,
        concept_arts_get_item_field0e_a,
        "cFEStateRewardGalleryConceptArts_GetItemField0E",
    ),
    (
        0x001d_fd58,
        concept_arts_get_item_name_a,
        "cFEStateRewardGalleryConceptArts_GetItemName",
    ),
    (
        0x001e_0020,
        video_player_transition_in_a,
        "cFEStateVideoPlayer_TransitionIn",
    ),
    (
        0x001e_0028,
        video_player_transition_out_a,
        "cFEStateVideoPlayer_TransitionOut",
    ),
    (0x001e_0178, peak_room_ctor_2_a, "cFEStatePeakRoom_ctor_2"),
    (0x001e_01b0, peak_room_dtor_a, "cFEStatePeakRoom_dtor"),
    (
        0x001e_02d0,
        select_mp_mode_dtor_a,
        "cFEPopupSelectMultiplayerMode_dtor",
    ),
    (
        0x001e_02f8,
        select_mp_mode_init_a,
        "cFEPopupSelectMultiplayerMode_Init",
    ),
    (
        0x001e_0358,
        select_mp_mode_on_widget_created_a,
        "cFEPopupSelectMultiplayerMode_OnWidgetCreated",
    ),
    (
        0x001e_03f8,
        select_mp_mode_on_widget_action_a,
        "cFEPopupSelectMultiplayerMode_OnWidgetAction",
    ),
    (
        0x001e_0470,
        select_mp_mode_on_widget_notify_a,
        "cFEPopupSelectMultiplayerMode_OnWidgetNotify",
    ),
    (
        0x001e_04f8,
        select_mp_mode_v23_a,
        "cFEPopupSelectMultiplayerMode_v23",
    ),
    (
        0x001e_0500,
        select_mp_mode_transition_in_a,
        "cFEPopupSelectMultiplayerMode_TransitionIn",
    ),
    (
        0x001e_0508,
        select_mp_mode_transition_out_a,
        "cFEPopupSelectMultiplayerMode_TransitionOut",
    ),
    (
        0x001e_0bb0,
        net_config_auth_popup_ctor_2_a,
        "NetConfigAuthPopup_ctor_2",
    ),
    (
        0x001e_0ca0,
        create_step1_ctor_2_a,
        "cFEStateCreateStep1_ctor_2",
    ),
    (0x001e_0cf8, create_step1_dtor_a, "cFEStateCreateStep1_dtor"),
    (0x001e_0d60, create_step1_v29_a, "cFEStateCreateStep1_v29"),
    (
        0x001e_0d68,
        create_step2_ctor_2_a,
        "cFEStateCreateStep2_ctor_2",
    ),
    (0x001e_0da8, create_step2_dtor_a, "cFEStateCreateStep2_dtor"),
    (0x001e_0dd0, create_step2_v29_a, "cFEStateCreateStep2_v29"),
    (0x001e_0e48, login_ctor_2_a, "cFEStateLogin_ctor_2"),
    (0x001e_0e88, login_v32_a, "cFEStateLogin_v32"),
    (0x001e_0e90, login_v29_a, "cFEStateLogin_v29"),
    (0x001e_1090, fe_locale_set_flag27_a, "FELocale_SetFlag27"),
    (
        0x001e_12b0,
        front_end_global_ctors_a,
        "FrontEnd_GlobalCtors",
    ),
    (
        0x001e_12d0,
        front_end_global_dtors_a,
        "FrontEnd_GlobalDtors",
    ),
    (0x001e_7bb0, ov_finish_init_a, "OVScreenFinishOv_Init"),
    (
        0x001e_8160,
        ov_finish_on_widget_action_a,
        "OVScreenFinishOv_OnWidgetAction",
    ),
    (
        0x001e_81d0,
        ov_finish_on_event_a,
        "OVScreenFinishOv_OnEvent",
    ),
    (0x0021_ce90, ov_finish_dtor_a, "OVScreenFinishOv_dtor"),
    (0x0021_ceb8, ov_finish_ctor_a, "OVScreenFinishOv_ctor"),
    (
        0x0017_fad0,
        debug_menu_module_shutdown_a,
        "DebugMenuModule_Shutdown",
    ),
    (0x0017_fb98, debug_menu_module_v06_a, "DebugMenuModule_v06"),
    (
        0x0017_fbf0,
        debug_menu_module_render_a,
        "DebugMenuModule_Render",
    ),
    (0x001e_8098, ov_finish_update_a, "OVScreenFinishOv_Update"),
];

#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_f2d0,
        debug_menu_module_update_cursor_trail_a,
        "DebugMenuModule_UpdateCursorTrail",
    ),
    (
        0x0017_f500,
        debug_menu_module_draw_cursor_trail_a,
        "DebugMenuModule_DrawCursorTrail",
    ),
    (
        0x0017_f7b8,
        debug_menu_module_ctor_a,
        "DebugMenuModule_ctor",
    ),
    (
        0x0017_f838,
        debug_menu_module_dtor_a,
        "DebugMenuModule_dtor",
    ),
    (
        0x0017_f868,
        debug_menu_module_init_a,
        "DebugMenuModule_Init",
    ),
    (
        0x0017_fa60,
        debug_menu_module_enter_a,
        "DebugMenuModule_Enter",
    ),
    (
        0x0017_fab0,
        debug_menu_module_try_exit_a,
        "DebugMenuModule_TryExit",
    ),
    (
        0x0017_fad0,
        debug_menu_module_shutdown_a,
        "DebugMenuModule_Shutdown",
    ),
    (0x0017_fb98, debug_menu_module_v06_a, "DebugMenuModule_v06"),
    (
        0x0017_fbf0,
        debug_menu_module_render_a,
        "DebugMenuModule_Render",
    ),
    (
        0x001d_bc98,
        front_end_static_init_destroy_a,
        "FrontEnd_StaticInitDestroy",
    ),
    (
        0x001d_ede8,
        popup_screen_pos_dtor_a,
        "cFEPopupScreenPos_dtor",
    ),
    (
        0x001d_ee10,
        popup_screen_pos_init_a,
        "cFEPopupScreenPos_Init",
    ),
    (0x001d_f028, popup_screen_pos_v23_a, "cFEPopupScreenPos_v23"),
    (
        0x001d_f050,
        popup_screen_pos_update_a,
        "cFEPopupScreenPos_Update",
    ),
    (
        0x001d_f378,
        popup_screen_pos_transition_out_a,
        "cFEPopupScreenPos_TransitionOut",
    ),
    (
        0x001d_f5c8,
        online_main_menu_ctor_2_a,
        "cFEStateOnlineMainMenu_ctor_2",
    ),
    (
        0x001d_f608,
        online_main_menu_dtor_a,
        "cFEStateOnlineMainMenu_dtor",
    ),
    (
        0x001d_f638,
        quick_play_popup_ctor_2_a,
        "cFEStateNetQuickPlayPopup_ctor_2",
    ),
    (
        0x001d_f678,
        quick_play_popup_dtor_a,
        "cFEStateNetQuickPlayPopup_dtor",
    ),
    (
        0x001d_f6a0,
        quick_play_popup_transition_out_a,
        "cFEStateNetQuickPlayPopup_TransitionOut",
    ),
    (
        0x001d_f900,
        net_help_popup_ctor_2_a,
        "cFEStateNetHelpPopup_ctor_2",
    ),
    (
        0x001d_f960,
        net_help_popup_dtor_a,
        "cFEStateNetHelpPopup_dtor",
    ),
    (
        0x001d_f988,
        net_help_popup_transition_out_a,
        "cFEStateNetHelpPopup_TransitionOut",
    ),
    (
        0x001d_fc90,
        concept_arts_ctor_2_a,
        "cFEStateRewardGalleryConceptArts_ctor_2",
    ),
    (
        0x001d_fcc8,
        concept_arts_dtor_a,
        "cFEStateRewardGalleryConceptArts_dtor",
    ),
    (
        0x001d_fd28,
        concept_arts_get_item_record_a,
        "cFEStateRewardGalleryConceptArts_GetItemRecord",
    ),
    (
        0x001d_fd38,
        concept_arts_get_item_price_a,
        "cFEStateRewardGalleryConceptArts_GetItemPrice",
    ),
    (
        0x001d_fd50,
        concept_arts_get_item_field0e_a,
        "cFEStateRewardGalleryConceptArts_GetItemField0E",
    ),
    (
        0x001d_fd58,
        concept_arts_get_item_name_a,
        "cFEStateRewardGalleryConceptArts_GetItemName",
    ),
    (
        0x001e_0020,
        video_player_transition_in_a,
        "cFEStateVideoPlayer_TransitionIn",
    ),
    (
        0x001e_0028,
        video_player_transition_out_a,
        "cFEStateVideoPlayer_TransitionOut",
    ),
    (0x001e_0178, peak_room_ctor_2_a, "cFEStatePeakRoom_ctor_2"),
    (0x001e_01b0, peak_room_dtor_a, "cFEStatePeakRoom_dtor"),
    (
        0x001e_02d0,
        select_mp_mode_dtor_a,
        "cFEPopupSelectMultiplayerMode_dtor",
    ),
    (
        0x001e_02f8,
        select_mp_mode_init_a,
        "cFEPopupSelectMultiplayerMode_Init",
    ),
    (
        0x001e_0358,
        select_mp_mode_on_widget_created_a,
        "cFEPopupSelectMultiplayerMode_OnWidgetCreated",
    ),
    (
        0x001e_03f8,
        select_mp_mode_on_widget_action_a,
        "cFEPopupSelectMultiplayerMode_OnWidgetAction",
    ),
    (
        0x001e_0470,
        select_mp_mode_on_widget_notify_a,
        "cFEPopupSelectMultiplayerMode_OnWidgetNotify",
    ),
    (
        0x001e_04f8,
        select_mp_mode_v23_a,
        "cFEPopupSelectMultiplayerMode_v23",
    ),
    (
        0x001e_0500,
        select_mp_mode_transition_in_a,
        "cFEPopupSelectMultiplayerMode_TransitionIn",
    ),
    (
        0x001e_0508,
        select_mp_mode_transition_out_a,
        "cFEPopupSelectMultiplayerMode_TransitionOut",
    ),
    (
        0x001e_0bb0,
        net_config_auth_popup_ctor_2_a,
        "NetConfigAuthPopup_ctor_2",
    ),
    (
        0x001e_0ca0,
        create_step1_ctor_2_a,
        "cFEStateCreateStep1_ctor_2",
    ),
    (0x001e_0cf8, create_step1_dtor_a, "cFEStateCreateStep1_dtor"),
    (0x001e_0d60, create_step1_v29_a, "cFEStateCreateStep1_v29"),
    (
        0x001e_0d68,
        create_step2_ctor_2_a,
        "cFEStateCreateStep2_ctor_2",
    ),
    (0x001e_0da8, create_step2_dtor_a, "cFEStateCreateStep2_dtor"),
    (0x001e_0dd0, create_step2_v29_a, "cFEStateCreateStep2_v29"),
    (0x001e_0e48, login_ctor_2_a, "cFEStateLogin_ctor_2"),
    (0x001e_0e88, login_v32_a, "cFEStateLogin_v32"),
    (0x001e_0e90, login_v29_a, "cFEStateLogin_v29"),
    (0x001e_1090, fe_locale_set_flag27_a, "FELocale_SetFlag27"),
    (
        0x001e_12b0,
        front_end_global_ctors_a,
        "FrontEnd_GlobalCtors",
    ),
    (
        0x001e_12d0,
        front_end_global_dtors_a,
        "FrontEnd_GlobalDtors",
    ),
    (0x001e_7bb0, ov_finish_init_a, "OVScreenFinishOv_Init"),
    (0x001e_8098, ov_finish_update_a, "OVScreenFinishOv_Update"),
    (
        0x001e_8160,
        ov_finish_on_widget_action_a,
        "OVScreenFinishOv_OnWidgetAction",
    ),
    (
        0x001e_81d0,
        ov_finish_on_event_a,
        "OVScreenFinishOv_OnEvent",
    ),
    (0x0021_ce90, ov_finish_dtor_a, "OVScreenFinishOv_dtor"),
    (0x0021_ceb8, ov_finish_ctor_a, "OVScreenFinishOv_ctor"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::hold_live_at;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};
    use ssx3_game_base::race::Rider;

    // Fixture map (this unit's assigned range 0x0138_0000..0x013c_0000, gate 0x0138_f000).
    const BASE: u32 = 0x0138_0000;
    const GATE: u32 = 0x0138_f000;
    const MAGIC: u32 = 0x4e31_3607;
    const CTRL: u32 = BASE + 0x1_0000;
    const CALL_COUNT: u32 = CTRL;
    const ENTRY_WORD: u32 = CTRL + 4;
    const UNWIND_AT: u32 = CTRL + 8;
    const SEED_WORD: u32 = CTRL + 0xc;
    const RESULT: u32 = CTRL + 0x10;
    const LOOKUPS: u32 = CTRL + 0x20;
    /// One 0x40-byte record per fake call.
    const JOURNAL: u32 = CTRL + 0x1000;
    const MAX_CALLS: u32 = 240;

    const THIS: u32 = BASE + 0x2_0000;
    const OBJ: u32 = BASE + 0x2_2000;
    const UIENG: u32 = BASE + 0x2_3000;
    const PADS: u32 = BASE + 0x2_3400;
    const PADS_TABLE: u32 = BASE + 0x2_3800;
    const PLAYER: u32 = BASE + 0x2_3c00;
    const PLAYER_TABLE: u32 = BASE + 0x2_3d00;
    const ENGINE: u32 = BASE + 0x2_4000;
    const ENGINE_TABLE: u32 = BASE + 0x2_6000;
    const FLAGS: u32 = BASE + 0x2_6400;
    const GAME: u32 = BASE + 0x2_6800;
    const RECORDS: u32 = BASE + 0x2_6a00;
    const SLOTS: u32 = BASE + 0x2_6c00;
    const PLAYER_OBJ: u32 = BASE + 0x2_7000;
    const SCREEN_OBJ: u32 = BASE + 0x2_7800;
    const RANKS: u32 = BASE + 0x2_7900;
    const MODE_MAN: u32 = BASE + 0x2_9e00;
    const DRAW_TARGET: u32 = BASE + 0x2_7a00;
    const UIENG2: u32 = BASE + 0x2_8000;
    const UIENG2_TABLE: u32 = BASE + 0x2_9400;
    const MENU_A: u32 = BASE + 0x2_9800;
    const MENU_B: u32 = BASE + 0x2_9a00;
    const MENU_TABLE: u32 = BASE + 0x2_9c00;
    const HEAP: u32 = BASE + 0x3_0000;
    const FILE: u32 = BASE + 0x3_8000;
    const ITEMS: u32 = BASE + 0x3_a000;
    const ITEM_TABLE: u32 = BASE + 0x3_a500;
    const RECORD_POOL: u32 = BASE + 0x3_a800;
    const SCREEN: u32 = BASE + 0x3_b800;

    // Fake method families: slot `offset` of family `f` is the address `FAKE + f * 0x400 + offset`.
    const FAM_PADS: u32 = 1;
    const FAM_PLAYER: u32 = 2;
    const FAM_ENGINE: u32 = 3;
    const FAM_ITEM: u32 = 4;
    const FAM_MENU: u32 = 5;
    const FAM_UIENG: u32 = 6;

    fn slot_target(family: u32, offset: u32) -> u32 {
        fakes::FAKE + family * 0x400 + offset
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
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
            fake_00146e98,
            ssx3_ee::s01::OVERRIDE_00146E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_6e98
        ),
        (
            fake_0014dc80,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dd58
        ),
        (
            fake_0017b1b0,
            ssx3_ee::s02::OVERRIDE_0017B1B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_b1b0
        ),
        (
            fake_0017d298,
            ssx3_ee::s02::OVERRIDE_0017D298,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_d298
        ),
        (
            fake_0017f2d0,
            ssx3_ee::s02::OVERRIDE_0017F2D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_f2d0
        ),
        (
            fake_0017f500,
            ssx3_ee::s02::OVERRIDE_0017F500,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0017_f500
        ),
        (
            fake_001a06b0,
            ssx3_ee::s03::OVERRIDE_001A06B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_06b0
        ),
        (
            fake_001a8500,
            ssx3_ee::s03::OVERRIDE_001A8500,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8500
        ),
        (
            fake_001a85d0,
            ssx3_ee::s03::OVERRIDE_001A85D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_85d0
        ),
        (
            fake_001d00c0,
            ssx3_ee::s04::OVERRIDE_001D00C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_00c0
        ),
        (
            fake_001dbc98,
            ssx3_ee::s04::OVERRIDE_001DBC98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_bc98
        ),
        (
            fake_001dfac8,
            ssx3_ee::s04::OVERRIDE_001DFAC8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_fac8
        ),
        (
            fake_0020a1a8,
            ssx3_ee::s05::OVERRIDE_0020A1A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_a1a8
        ),
        (
            fake_0020a380,
            ssx3_ee::s05::OVERRIDE_0020A380,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_a380
        ),
        (
            fake_0020e900,
            ssx3_ee::s05::OVERRIDE_0020E900,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_e900
        ),
        (
            fake_00231320,
            ssx3_ee::s06::OVERRIDE_00231320,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_1320
        ),
        (
            fake_00231cd0,
            ssx3_ee::s06::OVERRIDE_00231CD0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_1cd0
        ),
        (
            fake_00231cf0,
            ssx3_ee::s06::OVERRIDE_00231CF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_1cf0
        ),
        (
            fake_00231d18,
            ssx3_ee::s06::OVERRIDE_00231D18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_1d18
        ),
        (
            fake_00231d60,
            ssx3_ee::s06::OVERRIDE_00231D60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_1d60
        ),
        (
            fake_0028b180,
            ssx3_ee::s07::OVERRIDE_0028B180,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_b180
        ),
        (
            fake_00294f78,
            ssx3_ee::s08::OVERRIDE_00294F78,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0029_4f78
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
            fake_00317e50,
            ssx3_ee::s10::OVERRIDE_00317E50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e50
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
            fake_0031bf60,
            ssx3_ee::s10::OVERRIDE_0031BF60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_bf60
        ),
        (
            fake_00369ff8,
            ssx3_ee::s12::OVERRIDE_00369FF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0036_9ff8
        ),
        (
            fake_0038ec40,
            ssx3_ee::s12::OVERRIDE_0038EC40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0038_ec40
        ),
        (
            fake_003915e8,
            ssx3_ee::s12::OVERRIDE_003915E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_15e8
        ),
        (
            fake_003916c0,
            ssx3_ee::s12::OVERRIDE_003916C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_16c0
        ),
        (
            fake_00397cc0,
            ssx3_ee::s13::OVERRIDE_00397CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7cc0
        ),
        (
            fake_0039b760,
            ssx3_ee::s13::OVERRIDE_0039B760,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_b760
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
            fake_0039e2a0,
            ssx3_ee::s13::OVERRIDE_0039E2A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e2a0
        ),
        (
            fake_0039e390,
            ssx3_ee::s13::OVERRIDE_0039E390,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e390
        ),
        (
            fake_0039e8b8,
            ssx3_ee::s13::OVERRIDE_0039E8B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e8b8
        ),
        (
            fake_0039e948,
            ssx3_ee::s13::OVERRIDE_0039E948,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e948
        ),
        (
            fake_0039f190,
            ssx3_ee::s13::OVERRIDE_0039F190,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f190
        ),
        (
            fake_0039f840,
            ssx3_ee::s13::OVERRIDE_0039F840,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f840
        ),
        (
            fake_003a0c50,
            ssx3_ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c50
        ),
        (
            fake_003e18c8,
            ssx3_ee::s14::OVERRIDE_003E18C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_18c8
        ),
        (
            fake_003e1908,
            ssx3_ee::s14::OVERRIDE_003E1908,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_1908
        ),
        (
            fake_003e6448,
            ssx3_ee::s14::OVERRIDE_003E6448,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_6448
        ),
        (
            fake_004139f8,
            ssx3_ee::s15::OVERRIDE_004139F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_39f8
        ),
        (
            fake_00417828,
            ssx3_ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_7828
        ),
    );

    fn hash_of(name: u32) -> u64 {
        sx((fakes::mix(name as u64 ^ 0x5a5a) as u32 & 0x7fff_ffff) | 1)
    }

    fn wide(address: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => address as u64,
            1 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn word(r: &mut difftest::Rng) -> u32 {
        match r.next_u32() % 8 {
            0 | 1 => 0,
            2 => 1,
            3 => 2,
            4 => 3,
            5 | 6 => OBJ + (r.next_u32() & 0x3f0),
            _ => r.next_u32() & 0xff,
        }
    }

    fn full(r: &mut difftest::Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    /// A float result that depends on the callee's arguments (never NaN-like garbage).
    fn float_word(h: u64) -> u32 {
        (((h % 4001) as f32 - 2000.0) / 1000.0).to_bits()
    }

    /// A pointer into the fixture's stack window (buffers the two sides lay out differently).
    fn stacky(a: u64) -> bool {
        (difftest::SP - 0x4000..difftest::SP).contains(&(a as u32))
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    fn miss_jump(c: &mut Cpu, pc: u32, _start: u32, _end: u32) {
        fake(c, pc);
    }

    // A callee: record it (whole supplied ABI values, the extended arguments and the vectors of the
    // callees that take them), answer by target and call index (the seed's low bits drive the
    // first eight answers: every combination of predicate answers is visited), clobber the
    // caller-saved registers and optionally unwind.
    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let seed = c.bus.read32(SEED_WORD);
        let a0 = c.g[A0][0];
        let record = JOURNAL + n * 0x40;
        c.bus.write32(record, target);
        if target == slot_target(FAM_ENGINE, 0x170) || target == slot_target(FAM_UIENG, 0x170) {
            for (i, reg) in [T0, T1].into_iter().enumerate() {
                c.bus.write64(record + 8 + 8 * i as u32, c.g[reg][0]);
            }
        }
        if target == slot_target(FAM_ENGINE, 0xd0) {
            for k in 0..6u32 {
                c.bus.write32(record + 0x18 + 4 * k, c.f[12 + k as usize]);
            }
        }
        if target == slot_target(FAM_ENGINE, 0x78) {
            let vector = c.g[A1][0] as u32;
            for k in 0..3u32 {
                let w = c.bus.read32(vector + 4 * k);
                c.bus.write32(record + 8 + 4 * k, w);
            }
        }
        if target == LINE_DRAW {
            let (p1, p2, colour) = (c.g[A1][0] as u32, c.g[A2][0] as u32, c.g[A3][0] as u32);
            for k in 0..2u32 {
                let w = c.bus.read32(p1 + 4 * k);
                c.bus.write32(record + 8 + 4 * k, w);
                let w = c.bus.read32(p2 + 4 * k);
                c.bus.write32(record + 0x10 + 4 * k, w);
            }
            for k in 0..4u32 {
                let w = c.bus.read32(colour + 4 * k);
                c.bus.write32(record + 0x18 + 4 * k, w);
            }
        }
        let f12_in = c.f[12];
        fakes::fake_call(c, target);
        let bit = (seed >> (n % 8)) & 1;
        let h = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ seed as u64);
        let mut answer = if bit == 0 {
            0
        } else {
            [1u64, 0x1_0000_0000, u64::MAX, 2, 0xffff_ffff, 5][(h % 6) as usize]
        };
        match target {
            STR_HASH => {
                answer = hash_of(if stacky(a0) { 0x7777 } else { a0 as u32 });
            }
            UI_OBJECT_BY_HASH => {
                let ordinal = c.bus.read32(LOOKUPS);
                c.bus.write32(LOOKUPS, ordinal + 1);
                answer = if ordinal == 0 && bit == 0 {
                    0
                } else {
                    ITEMS as u64 + 0x100 * ((h >> 8) % 4)
                };
            }
            UI_ADD_SCREEN => answer = if bit == 1 { SCREEN as u64 } else { 0 },
            UI_FRAME_BY_LABEL => answer = if bit == 1 { 0xffff } else { h & 0x1f },
            GET_PLAYER_INDEX => answer = h % 4,
            GET_PLAYER_FIELD => answer = RECORD_POOL as u64 + 0x100 * ((h >> 8) % 4),
            RESOURCE_OPEN | RESOURCE_OPEN_B => answer = if bit == 1 { FILE as u64 } else { 0 },
            OPERATOR_NEW | STREAM_CTOR | DEBUG_MENU_CTOR | LOBBY_MENU_CTOR => {
                answer = HEAP as u64 + 0x400 * ((h >> 8) % 8);
            }
            _ => {}
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[0] = float_word(fakes::mix(
            target as u64 ^ (n as u64) << 20 ^ (f12_in as u64) << 32,
        ));
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn slots(c: &mut Cpu, table: u32, offsets: &[u32], family: u32, seed: u32) {
        for (i, &offset) in offsets.iter().enumerate() {
            let delta = (((i as u32 + seed) % 3) as i16 - 1) * 4;
            c.bus.write16(table + offset, delta as u16);
            c.bus
                .write32(table + offset + 4, slot_target(family, offset));
        }
    }

    // The shared object graph: the engine and its method table, the game state with its records,
    // the pads, the sound player, the items and menus the lookups answer, the settings and rank
    // tables the finish overlay reads.
    fn common(c: &mut Cpu, r: &mut difftest::Rng, seed: u32) {
        let gp = c.g[GP][0] as u32;
        assert_eq!(gp, difftest::GAME_GP);
        c.bus.write32(gp.wrapping_sub(0x854), ENGINE);
        c.bus.write32(ENGINE + 0x10d8, ENGINE_TABLE);
        c.bus.write32(ENGINE + 0xe84, FLAGS);
        slots(
            c,
            ENGINE_TABLE,
            &[0x60, 0x78, 0x88, 0xa0, 0xd0, 0x110, 0x160, 0x170, 0x190],
            FAM_ENGINE,
            seed,
        );
        for offset in (0..0x20).step_by(4) {
            c.bus.write32(FLAGS + offset, r.next_u32());
        }
        c.bus.write32(gp.wrapping_sub(0x848), GAME);
        for offset in (0..0x100).step_by(4) {
            c.bus.write32(GAME + offset, word(r));
        }
        c.bus.write32(GAME + 4, (seed >> 1) & 1);
        c.bus.write32(GAME + 0x74, (seed >> 3) & 1);
        c.bus.write32(GAME + 0x84, RECORDS);
        c.bus.write32(GAME + 0xc0, RANKS);
        c.bus.write32(
            RANKS,
            [0u32, 3, 3, 1, 2, 5, 3, 0xffff_ffff][(seed / 3) as usize % 8],
        );
        c.bus.write32(RECORDS + 0xc, SLOTS);
        c.bus.write32(RECORDS + 0x48, SCREEN_OBJ);
        for i in 0..4u32 {
            c.bus.write32(SLOTS + 0x28 + 4 * i, PLAYER_OBJ);
        }
        c.bus.write32(
            PLAYER_OBJ + 0x480,
            if (seed >> 2) & 1 == 0 { 0 } else { word(r) | 1 },
        );
        hold_live_at::<Rider>(c, PLAYER_OBJ, &[0x480]);
        for k in 0..4u32 {
            let record = RECORD_POOL + 0x100 * k;
            c.bus
                .write32(record + 0x14, [0u32, 1, 2, 3, 5][r.next_u32() as usize % 5]);
            for field in [0x18u32, 0x1c] {
                c.bus.write32(
                    record + field,
                    [0u32, 5, 0xffff_fff0, 0x8000_0000][r.next_u32() as usize % 4],
                );
            }
            c.bus.write32(ITEMS + 0x100 * k + 8, ITEM_TABLE);
            c.bus.write32(ITEMS + 0x100 * k + 0x90, word(r));
        }
        slots(c, ITEM_TABLE, &[0x48], FAM_ITEM, seed);
        for menu in [MENU_A, MENU_B] {
            c.bus.write32(menu, MENU_TABLE);
        }
        slots(c, MENU_TABLE, &[8, 0x10, 0x18], FAM_MENU, seed);
        c.bus.write32(PADS + 8, PADS_TABLE);
        slots(
            c,
            PADS_TABLE,
            &[0x28, 0x30, 0x88, 0x90, 0x98, 0xa0, 0x140, 0x160],
            FAM_PADS,
            seed,
        );
        c.bus.write32(PLAYER, PLAYER_TABLE);
        slots(c, PLAYER_TABLE, &[0x10], FAM_PLAYER, seed);
        c.bus.write32(UIENG + 0xc, PADS);
        c.bus
            .write32(UIENG + 0x14, if seed & 2 != 0 { PLAYER } else { 0 });
        // The default sound player lives in the globals.
        c.bus.write32(gp + 0x2968, PLAYER_TABLE);
        c.bus.write32(gp.wrapping_sub(0x844), DRAW_TARGET);
        c.bus.write32(gp + 0x2a90, UIENG2);
        c.bus.write32(UIENG2 + 0x10d8, UIENG2_TABLE);
        slots(c, UIENG2_TABLE, &[0x170], FAM_UIENG, seed);
        for offset in [0xda0u32, 0x1234, 0x1d90] {
            c.bus.write32(gp + offset, r.next_u32());
        }
        for offset in [0x171cu32, 0xfb4] {
            c.bus.write32(gp.wrapping_sub(offset), r.next_u32());
        }
        c.bus.write32(THIS + 0x10, UIENG);
        c.bus.write32(
            FILE + 0x14,
            if seed % 4 == 0 {
                0u32.wrapping_sub(FILE)
            } else {
                0x20
            },
        );
        // The start table, the settings table and the overlay's rank tables.
        c.bus.write8(SCREEN_POS_TABLE + 5, r.next_u32() as u8);
        c.bus.write8(SCREEN_POS_TABLE + 6, r.next_u32() as u8);
        c.bus.write8(
            SETTINGS_TABLE + 0x49,
            [2u8, 3, 6, 7, 8, 4, 0, 5][(seed / 2) as usize % 8],
        );
        c.bus.write8(
            SETTINGS_TABLE + 0x4a,
            [4u8, 6, 7, 8, 3, 0, 1, 0x84][(seed / 5) as usize % 8],
        );
        for i in 0..4u32 {
            c.bus.write32(
                OV_RANK_TABLE_A + 4 * i,
                [
                    0u32,
                    1,
                    7,
                    0x7fff_ffff,
                    0x8000_0000,
                    0xffff_ffff,
                    100_000,
                    3,
                ][r.next_u32() as usize % 8],
            );
            c.bus.write32(OV_RANK_TABLE_B + 4 * i, r.next_u32() % 7);
        }
        c.bus.write16(OV_ICON_TABLE, r.next_u32() as u16);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x4e31_3607_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = miss;
        c.hooks.jump_out = miss_jump;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        for offset in (0..0x100).step_by(4) {
            c.bus.write32(CTRL + offset, 0);
        }
        c.bus.write32(ENTRY_WORD, entry);
        c.bus.write32(SEED_WORD, seed);
        c.bus.write32(
            UNWIND_AT,
            if seed % 5 == 4 {
                (seed / 5) % 12
            } else {
                u32::MAX
            },
        );
        for (base, size) in [
            (THIS, 0x2000u32),
            (OBJ, 0x1000),
            (UIENG, 0x100),
            (PLAYER_OBJ, Rider::SIZE),
        ] {
            for offset in (0..size).step_by(4) {
                c.bus.write32(base + offset, word(&mut r));
            }
        }
        common(c, &mut r, seed);
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(OBJ, seed + 1);
        c.g[A2][0] = full(&mut r);
        c.g[A3][0] = full(&mut r);
        fixture(c, &mut r, seed, entry);
    }

    fn boundary(new: GuestFn, entry: u32, seeds: u32) {
        fakes::boundary(new, seeds, &|c, seed| setup(c, seed, entry));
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

    /// A random float word, now and then an edge case.
    fn fl(r: &mut difftest::Rng, seed: u32, range: f32) -> u32 {
        if seed % 7 == 0 {
            r.edge_f32()
        } else {
            r.f32(range)
        }
    }

    fn fixture(c: &mut Cpu, r: &mut difftest::Rng, seed: u32, entry: u32) {
        let heads = [
            0u32,
            5,
            62,
            63,
            64,
            0xffff_ffff,
            0xffff_fffe,
            0xffff_ffc0,
            0x7fff_ffff,
            0x8000_0000,
        ];
        match entry {
            // Branches: both floor corrections of the four wraps (random phases and positions),
            // the head wrap for non-negative and negative heads.
            0x0017_f2d0 => {
                let p = THIS + 0x24;
                c.g[A0][0] = wide(p, seed);
                for field in [0u32, 4, 8, 0xc] {
                    let value = fl(r, seed, 4.0);
                    c.bus.write32(p + field, value);
                }
                c.bus.write32(p + 0x210, heads[seed as usize % heads.len()]);
            }
            // Branches: every head (the index wrap for negative sums), random ring points.
            0x0017_f500 => {
                let p = THIS + 0x24;
                c.g[A0][0] = wide(p, seed);
                c.g[A1][0] = full(r);
                for i in 0..128u32 {
                    let value = fl(r, seed, 40.0);
                    c.bus.write32(p + 0x10 + 4 * i, value);
                }
                c.bus.write32(p + 0x210, heads[seed as usize % heads.len()]);
            }
            // Branches: bit 0 of the flags set and clear (the delete call), wide flag words.
            0x0017_f838 => {
                c.g[A1][0] = [
                    0u64,
                    1,
                    2,
                    3,
                    0x1_0000_0001,
                    u64::MAX,
                    0x8000_0000,
                    0x1_0000_0000,
                ][seed as usize % 8];
            }
            // Branches: font file found / missing, its data pointer zero / not, the bitmap
            // file found / missing, the lobby flag zero / not (the game word at `+0x74`).
            0x0017_f868 => {}
            // Branches: both sub-menus present / absent, the two ids negative / not, the font
            // object present / absent.
            0x0017_fad0 => {
                c.bus
                    .write32(THIS + 0xc, if seed & 1 != 0 { MENU_A } else { 0 });
                c.bus
                    .write32(THIS + 0x10, if seed & 2 != 0 { MENU_B } else { 0 });
                c.bus
                    .write32(THIS + 0x18, if seed & 4 != 0 { HEAP } else { 0 });
                let ids = [0xffff_ffffu32, 0, 5, 0x7fff_ffff, 0x8000_0000, 0xffff_fff0];
                c.bus.write32(THIS + 0x1c, ids[(seed / 8) as usize % 6]);
                c.bus.write32(THIS + 0x20, ids[(seed / 3) as usize % 6]);
            }
            // Branches: the base flag set / clear (the active menu hook runs only when clear).
            0x0017_fb98 => {
                c.bus.write32(THIS + 0x14, MENU_A);
            }
            // Branches: the engine can / cannot draw, the module busy / not.
            0x0017_fbf0 => {
                c.bus.write32(THIS + 0x14, MENU_A);
                c.bus.write32(THIS + 0x1c, r.next_u32());
            }
            // Branches: init without / with a pending destroy, wrong magic words (the whole
            // register matters: 0x1_0000_ffff is not 0xffff).
            0x001d_bc98 => {
                c.g[A0][0] = [0u64, 1, 0x1_0000_0000, 0, u64::MAX][(seed / 8) as usize % 5];
                c.g[A1][0] = [
                    0xffffu64,
                    0xffff,
                    0xffff,
                    0xffff,
                    0xffff,
                    0xffff,
                    0x1_0000_ffff,
                    0,
                ][seed as usize % 8];
            }
            // The destructor hands its flags on: none, delete and wide ones.
            0x001d_fcc8 => c.g[A1][0] = [0, 1, wide(OBJ, seed)][seed as usize % 3],
            // Branches: which of the three answers the cell getter returns, wide selectors.
            0x001d_f028 => {
                c.g[A1][0] =
                    [0u64, 1, 2, 5, u64::MAX, 0x1_0000_0000, 0x1_0000_0001][seed as usize % 7];
                c.bus.write32(THIS + 0x48, r.next_u32());
                c.bus.write32(THIS + 0x4c, r.next_u32());
                c.bus.write8(THIS + 0x50, r.next_u32() as u8);
            }
            // Branches: neither pad has input / the first / the second does; confirm, cancel and
            // the four directions; the click is skipped inside the box and played outside
            // (cell values around the +-20 limits and large ones); with and without a player.
            0x001d_f050 => {
                let cells = [
                    0u32,
                    5,
                    0xffff_ffec,
                    0x14,
                    0x15,
                    0xffff_ffeb,
                    0x7fff_ffff,
                    0x8000_0000,
                    0x13,
                    0xffff_ffed,
                ];
                c.bus.write32(THIS + 0x48, cells[seed as usize % 10]);
                c.bus.write32(THIS + 0x4c, cells[(seed / 10) as usize % 10]);
                c.bus.write32(THIS + 0x1c, r.next_u32());
                c.bus.write32(THIS + 0x40, SCREEN);
            }
            // Branches: non-negative and negative item indexes, wide ones whose upper half is
            // ignored.
            0x001d_fd28 => {
                c.g[A1][0] = [
                    0u64,
                    1,
                    2,
                    3,
                    0x20,
                    u64::MAX,
                    0xffff_ffff_ffff_fff0,
                    0x1_0000_0003,
                ][seed as usize % 8];
            }
            // Branches: the item's price halfword positive, zero and negative (the byte at +0xe
            // is the high half's low byte).
            0x001d_fd38 | 0x001d_fd50 | 0x001d_fd58 => {
                let values = [0u32, 1, 0x7fff, 0x8000, 0xffff, 0x0002_fffe, 0x1234_8001, 5];
                c.bus.write32(OBJ + 0xc, values[seed as usize % 8]);
            }
            // Branches: the widget's id equals each of the three names / none.
            0x001e_0358 => {
                let names = [
                    NAME_SELECT_MP_BACK,
                    NAME_SELECT_MP_ENTER,
                    NAME_SELECT_MP_FOCUS,
                    0x1234,
                ];
                let id = hash_of(names[seed as usize % 4]);
                c.bus.write32(OBJ + 0x38, id as u32);
                c.bus.write32(OBJ + 0x14, r.next_u32());
                c.bus.write32(OBJ + 0x18, r.next_u32());
            }
            // Branches: action 5, action 6, others (and a wide 5); counts zero / non-zero (incl. negative and 0x8000_0000).
            0x001e_03f8 => {
                c.g[A2][0] = [5u64, 6, 0, 7, 0x1_0000_0005, u64::MAX, 5, 6][seed as usize % 8];
                c.bus.write32(
                    OBJ + 0x18,
                    [0u32, 1, 0xffff_ffff, 5, 0x8000_0000][seed as usize % 5],
                );
            }
            // Branches: codes 3, 2 and all the others (0, 1, 4..9 and a wide 3), values wrapping.
            0x001e_0470 => {
                c.g[A2][0] =
                    [3u64, 2, 0, 1, 4, 5, 6, 7, 8, 9, 0x1_0000_0003, 2][seed as usize % 12];
                c.g[A3][0] = [0u64, 1, 0xfe, 0xff, 0x100, u64::MAX, 0x1_0000_0005, 7]
                    [(seed / 12) as usize % 8];
            }
            0x001e_04f8 => {
                c.bus.write8(THIS + 0x48, r.next_u32() as u8);
            }
            // Branches: every flag value (zero, one, negative, wide) over random words.
            0x001e_1090 => {
                c.g[A1][0] = [
                    0u64,
                    1,
                    u64::MAX,
                    5,
                    0x1_0000_0000,
                    0x8000_0000_0000_0000,
                    0xffff_ffff,
                ][seed as usize % 7];
                c.bus.write32(
                    THIS,
                    [0u32, 0x0800_0000, 0xffff_ffff, 0x8000_0000, r.next_u32()][seed as usize % 5],
                );
            }
            // Branches: the first lookup answers zero / an object (the settings and rank tables
            // drive the alternate and finish label branches, the mode record words 0..3).
            // The manager is held typed, as in the game: a raw read of its words goes wrong.
            0x001e_7bb0 => {
                let heat = c.bus.read32(RANKS);
                c.bus.write32(MODE_MAN, heat);
                c.bus.write32(GAME + 0xc0, MODE_MAN);
                crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, MODE_MAN);
            }
            // Branches: idle / active, the record flag, the hold time reached or not.
            0x001e_8098 => {
                let timers = [
                    0u32,
                    0x3f00_0000,
                    0x4039_999a,
                    0x4040_0000,
                    0x3f80_0000,
                    0x4120_0000,
                    0x7f80_0000,
                ];
                c.bus.write32(THIS + 0x9c, timers[seed as usize % 7]);
                c.bus
                    .write32(THIS + 0xa0, if (seed / 7) % 2 == 0 { 1 } else { 0 });
                c.bus.write32(RECORDS + 0x48, SCREEN_OBJ);
            }
            // Branches: a null event, action 5 / other actions, the overlay active / idle.
            0x001e_8160 => {
                c.g[A1][0] = if seed % 4 == 0 { 0 } else { wide(OBJ, seed) };
                c.g[A2][0] = [5u64, 5, 6, 0x1_0000_0005][(seed / 4) as usize % 4];
                c.bus.write32(THIS + 0xa0, (seed / 16) & 1);
                c.bus.write32(RECORDS + 0x48, SCREEN_OBJ);
            }
            // Branches: event 0, 1, other values (and wide ones that are not 0 or 1).
            0x001e_81d0 => {
                c.g[A1][0] =
                    [0u64, 1, 2, 0x1_0000_0000, 0x1_0000_0001, u64::MAX][seed as usize % 6];
                c.bus.write32(THIS + 0xa0, r.next_u32());
            }
            _ => {}
        }
    }

    macro_rules! t {
        (calls, $name:ident, $entry:expr, $seeds:expr, $gen:path, $adapter:ident) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                boundary(new, $entry, $seeds);
            }
        };
        (leaf, $name:ident, $entry:expr, $seeds:expr, $gen:path, $adapter:ident) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                boundary_leaf(new, $entry, $seeds);
            }
        };
    }

    t!(
        calls,
        t_0017f2d0_debugmenumoduleupdatecursortrail,
        0x0017_f2d0,
        128,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_module_update_cursor_trail_a
    );

    t!(
        calls,
        t_0017f500_debugmenumoduledrawcursortrail,
        0x0017_f500,
        64,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_module_draw_cursor_trail_a
    );

    t!(
        calls,
        t_0017f7b8_debugmenumodulector,
        0x0017_f7b8,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_module_ctor_a
    );

    t!(
        calls,
        t_0017f838_debugmenumoduledtor,
        0x0017_f838,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_module_dtor_a
    );

    t!(
        calls,
        t_0017f868_debugmenumoduleinit,
        0x0017_f868,
        128,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_module_init_a
    );

    t!(
        calls,
        t_0017fa60_debugmenumoduleenter,
        0x0017_fa60,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_module_enter_a
    );

    t!(
        calls,
        t_0017fab0_debugmenumoduletryexit,
        0x0017_fab0,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_module_try_exit_a
    );

    t!(
        calls,
        t_0017fad0_debugmenumoduleshutdown,
        0x0017_fad0,
        128,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_module_shutdown_a
    );

    t!(
        calls,
        t_0017fb98_debugmenumodulev06,
        0x0017_fb98,
        64,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_module_v06_a
    );

    t!(
        calls,
        t_0017fbf0_debugmenumodulerender,
        0x0017_fbf0,
        128,
        ssx3_game_base::difftest::fakes::deleted_body,
        debug_menu_module_render_a
    );

    t!(
        calls,
        t_001dbc98_frontendstaticinitdestroy,
        0x001d_bc98,
        128,
        ssx3_game_base::difftest::fakes::deleted_body,
        front_end_static_init_destroy_a
    );

    t!(
        calls,
        t_001dede8_cfepopupscreenposdtor,
        0x001d_ede8,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_screen_pos_dtor_a
    );

    t!(
        calls,
        t_001dee10_cfepopupscreenposinit,
        0x001d_ee10,
        64,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_screen_pos_init_a
    );

    t!(
        leaf,
        t_001df028_cfepopupscreenposv23,
        0x001d_f028,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_screen_pos_v23_a
    );

    t!(
        calls,
        t_001df050_cfepopupscreenposupdate,
        0x001d_f050,
        256,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_screen_pos_update_a
    );

    t!(
        leaf,
        t_001df378_cfepopupscreenpostransitionout,
        0x001d_f378,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_screen_pos_transition_out_a
    );

    t!(
        calls,
        t_001df5c8_cfestateonlinemainmenuctor2,
        0x001d_f5c8,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_ctor_2_a
    );

    t!(
        calls,
        t_001df608_cfestateonlinemainmenudtor,
        0x001d_f608,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_main_menu_dtor_a
    );

    t!(
        calls,
        t_001df638_cfestatenetquickplaypopupctor2,
        0x001d_f638,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_ctor_2_a
    );

    t!(
        calls,
        t_001df678_cfestatenetquickplaypopupdtor,
        0x001d_f678,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_dtor_a
    );

    t!(
        leaf,
        t_001df6a0_cfestatenetquickplaypopuptransitionout,
        0x001d_f6a0,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        quick_play_popup_transition_out_a
    );

    t!(
        calls,
        t_001df900_cfestatenethelppopupctor2,
        0x001d_f900,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_ctor_2_a
    );

    t!(
        calls,
        t_001df960_cfestatenethelppopupdtor,
        0x001d_f960,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_dtor_a
    );

    t!(
        leaf,
        t_001df988_cfestatenethelppopuptransitionout,
        0x001d_f988,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_help_popup_transition_out_a
    );

    t!(
        calls,
        t_001dfc90_cfestaterewardgalleryconceptartsctor2,
        0x001d_fc90,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        concept_arts_ctor_2_a
    );

    t!(
        calls,
        t_001dfcc8_cfestaterewardgalleryconceptartsdtor,
        0x001d_fcc8,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        concept_arts_dtor_a
    );

    t!(
        leaf,
        t_001dfd28_cfestaterewardgalleryconceptartsgetitemrecord,
        0x001d_fd28,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        concept_arts_get_item_record_a
    );

    t!(
        leaf,
        t_001dfd38_cfestaterewardgalleryconceptartsgetitemprice,
        0x001d_fd38,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        concept_arts_get_item_price_a
    );

    t!(
        leaf,
        t_001dfd50_cfestaterewardgalleryconceptartsgetitemfield0e,
        0x001d_fd50,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        concept_arts_get_item_field0e_a
    );

    t!(
        leaf,
        t_001dfd58_cfestaterewardgalleryconceptartsgetitemname,
        0x001d_fd58,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        concept_arts_get_item_name_a
    );

    t!(
        leaf,
        t_001e0020_cfestatevideoplayertransitionin,
        0x001e_0020,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_player_transition_in_a
    );

    t!(
        leaf,
        t_001e0028_cfestatevideoplayertransitionout,
        0x001e_0028,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_player_transition_out_a
    );

    t!(
        calls,
        t_001e0178_cfestatepeakroomctor2,
        0x001e_0178,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_room_ctor_2_a
    );

    t!(
        calls,
        t_001e01b0_cfestatepeakroomdtor,
        0x001e_01b0,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_room_dtor_a
    );

    t!(
        calls,
        t_001e02d0_cfepopupselectmultiplayermodedtor,
        0x001e_02d0,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_mp_mode_dtor_a
    );

    t!(
        calls,
        t_001e02f8_cfepopupselectmultiplayermodeinit,
        0x001e_02f8,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_mp_mode_init_a
    );

    t!(
        calls,
        t_001e0358_cfepopupselectmultiplayermodeonwidgetcreated,
        0x001e_0358,
        64,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_mp_mode_on_widget_created_a
    );

    t!(
        calls,
        t_001e03f8_cfepopupselectmultiplayermodeonwidgetaction,
        0x001e_03f8,
        64,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_mp_mode_on_widget_action_a
    );

    t!(
        calls,
        t_001e0470_cfepopupselectmultiplayermodeonwidgetnotify,
        0x001e_0470,
        96,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_mp_mode_on_widget_notify_a
    );

    t!(
        leaf,
        t_001e04f8_cfepopupselectmultiplayermodev23,
        0x001e_04f8,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_mp_mode_v23_a
    );

    t!(
        leaf,
        t_001e0500_cfepopupselectmultiplayermodetransitionin,
        0x001e_0500,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_mp_mode_transition_in_a
    );

    t!(
        leaf,
        t_001e0508_cfepopupselectmultiplayermodetransitionout,
        0x001e_0508,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_mp_mode_transition_out_a
    );

    t!(
        calls,
        t_001e0bb0_netconfigauthpopupctor2,
        0x001e_0bb0,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_ctor_2_a
    );

    t!(
        calls,
        t_001e0ca0_cfestatecreatestep1ctor2,
        0x001e_0ca0,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        create_step1_ctor_2_a
    );

    t!(
        calls,
        t_001e0cf8_cfestatecreatestep1dtor,
        0x001e_0cf8,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        create_step1_dtor_a
    );

    t!(
        leaf,
        t_001e0d60_cfestatecreatestep1v29,
        0x001e_0d60,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        create_step1_v29_a
    );

    t!(
        calls,
        t_001e0d68_cfestatecreatestep2ctor2,
        0x001e_0d68,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        create_step2_ctor_2_a
    );

    t!(
        calls,
        t_001e0da8_cfestatecreatestep2dtor,
        0x001e_0da8,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        create_step2_dtor_a
    );

    t!(
        leaf,
        t_001e0dd0_cfestatecreatestep2v29,
        0x001e_0dd0,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        create_step2_v29_a
    );

    t!(
        calls,
        t_001e0e48_cfestateloginctor2,
        0x001e_0e48,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_ctor_2_a
    );

    t!(
        leaf,
        t_001e0e88_cfestateloginv32,
        0x001e_0e88,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_v32_a
    );

    t!(
        leaf,
        t_001e0e90_cfestateloginv29,
        0x001e_0e90,
        16,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_v29_a
    );

    t!(
        leaf,
        t_001e1090_felocalesetflag27,
        0x001e_1090,
        64,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_locale_set_flag27_a
    );

    t!(
        calls,
        t_001e12b0_frontendglobalctors,
        0x001e_12b0,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        front_end_global_ctors_a
    );

    t!(
        calls,
        t_001e12d0_frontendglobaldtors,
        0x001e_12d0,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        front_end_global_dtors_a
    );

    t!(
        calls,
        t_001e7bb0_ovscreenfinishovinit,
        0x001e_7bb0,
        256,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_finish_init_a
    );

    t!(
        calls,
        t_001e8098_ovscreenfinishovupdate,
        0x001e_8098,
        96,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_finish_update_a
    );

    t!(
        calls,
        t_001e8160_ovscreenfinishovonwidgetaction,
        0x001e_8160,
        128,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_finish_on_widget_action_a
    );

    t!(
        leaf,
        t_001e81d0_ovscreenfinishovonevent,
        0x001e_81d0,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_finish_on_event_a
    );

    t!(
        calls,
        t_0021ce90_ovscreenfinishovdtor,
        0x0021_ce90,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_finish_dtor_a
    );

    t!(
        calls,
        t_0021ceb8_ovscreenfinishovctor,
        0x0021_ceb8,
        32,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_finish_ctor_a
    );

    /// The game module's typed object has moved on from its block: the register-level close and
    /// release callees find the live values in the block.
    #[test]
    fn ov_finish_update_writes_the_game_module_back() {
        const T_GATE: u32 = BASE + 0x3_0000;
        const T_THIS: u32 = BASE + 0x3_1000;
        const T_GAME: u32 = BASE + 0x3_2000;
        const T_RECORDS: u32 = BASE + 0x3_3000;
        const T_AI: u32 = BASE + 0x3_4000;
        const T_RIDER: u32 = BASE + 0x3_5000;
        const T_SEEN: u32 = BASE + 0x3_6000;
        const T_UI: u32 = 0x1234_5600;
        fn seen(c: &mut Cpu, slot: u32) {
            let block = c.bus.read32(T_RECORDS + 0x48);
            c.bus.write32(T_SEEN + slot, block);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        }
        macro_rules! fake {
            ($name:ident, $slot:ident, $addr:expr, $gen:path, |$c:ident| $body:expr) => {
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(T_GATE) != MAGIC {
                        fakes::fall_back($c);
                        return;
                    }
                    $body;
                    $c.pc = $c.g[RA][0] as u32;
                }
            };
        }
        fake!(
            f_slot,
            s01,
            0,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| c.g[V0][0] = 0
        );
        fake!(
            f_field,
            s01,
            0,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| { c.g[V0][0] = 0 }
        );
        fake!(
            f_index,
            s01,
            0,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| { c.g[V0][0] = 0 }
        );
        fake!(
            f_base,
            s05,
            0,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| c.g[V0][0] = 0
        );
        fake!(
            f_close,
            s13,
            0,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| {
                c.bus.write32(T_SEEN + 8, c.g[A0][0] as u32);
                seen(c, 0)
            }
        );
        fake!(
            f_release,
            s06,
            0,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| seen(c, 4)
        );
        fakes::hook(0x0014_dc80, f_slot);
        fakes::hook(0x0014_dd58, f_field);
        fakes::hook(0x0014_6e98, f_index);
        fakes::hook(0x0020_e900, f_base);
        fakes::hook(0x0039_f840, f_close);
        fakes::hook(0x0023_1320, f_release);
        let mut c = difftest::fresh();
        fakes::machine(&mut c, 0, 0x1e8098, 0);
        c.bus.write32(T_GATE, MAGIC);
        c.g[GP][0] = difftest::GAME_GP as u64;
        c.bus.write32(gp_addr(&c, GP_GAME_STATE), T_GAME);
        c.bus.write32(T_GAME + 0x84, T_RECORDS);
        // The overlay is active and past its hold time (3 seconds by default).
        c.bus.write32(T_THIS + ov::ACTIVE, 1);
        c.bus.write32(T_THIS + ov::TIMER, 100.0f32.to_bits());
        // The block says one thing, the live game module and AI another.
        c.bus.write32(T_RECORDS + 0x48, 0x1111_1100);
        c.object::<GameModule>(T_RECORDS).ai = T_AI;
        c.object::<GameModule>(T_RECORDS).ui_engine = T_UI;
        c.object::<Ai>(T_AI).riders[0] = T_RIDER;
        ov_finish_update(&mut c, T_THIS as u64, 0, 0, 0).expect("update");
        let seen = [0, 4, 8].map(|k| c.bus.read32(T_SEEN + k));
        assert_eq!(
            seen,
            [T_UI, T_UI, T_UI + 0x18],
            "block word at close, at release; close argument"
        );
    }
}
