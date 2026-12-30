//! n18 writer 3: the `cFEStateCareerStats` family (the career statistics screens), `HUDMeter`,
//! `UIState_OnActivate` and its `cFEStateRuleSelect` wrapper, `cFEStateTitle_Init` and the
//! `cFELoadState` multiplayer/single-player load screen.
//!
//! Persistent guest layouts (the state objects, the widgets, the HUD meter's rectangle block and
//! the front end's global words) keep their addresses and field offsets and are reached through
//! named offsets; every temporary is a Rust local. Calls into code that is not typed here stay
//! address bridges that prepare the argument lanes the old body had defined (the incoming
//! `a1`..`a3` where the old body called on before touching them, a hash loaded from a state
//! field, the factory a vtable call was made on); trailing lanes the old body only left stale are
//! not reproduced (the boundary oracle accepts that and the argument audit lists them). Nothing
//! here charges cycles, opens guest stack frames or services kernel objects.
//!
//! Left legacy (reasons in `target/gate/native/n18/festatesmisc_3/report.txt`): see the report.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored adapters
//! are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use crate::text_support::{
    set_string, set_string_bytes, state_hide_object_bytes, state_show_object_bytes,
};
use crate::ui_boundaries::str_hash_bytes;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::read_font;
use ssx3_game_base::hud::{Hud1P, HudRadar, read_hud, with_hud};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_seg::seg_14b10::trick_build_name_value;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers.

/// `base + field` as a guest address.
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + imm`, sign-extended into a whole register.
fn addi(base: u64, imm: i32) -> u64 {
    sx((base as u32).wrapping_add(imm as u32))
}

/// `lui hi; addiu lo`: the address a pair of instructions builds.
const fn la(hi: u32, lo: i32) -> u32 {
    hi.wrapping_add(lo as u32)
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

/// The address `gp + offset` (a word the game's global base addresses).
fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + vtable_field`: the adjusted `this` and the target (table, delta, target read in the
/// order the compiled code reads them).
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

/// A virtual call on a UI object (the vtable pointer sits at `+8`).
fn wcall(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    vcall(c, widget, VTABLE, slot, args)
}

/// `StrHash` of a constant string at `address`.
fn hash_of(c: &mut Cpu, address: u32) -> R<u64> {
    call(c, STR_HASH, &[address as u64])
}

/// `UIScreen_FindObject(state.screen, StrHash(name))`: the hash is computed first, the screen
/// word is read after it.
fn find_named(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
    let hash = hash_of(c, name)?;
    let screen = rd(c, this, SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// Addresses and layouts.

/// Object layout shared by the UI states and widgets: the vtable pointer at `+8`; a state's
/// engine (`+0x10`) and screen (`+0x40`).
const VTABLE: u32 = 0x08;
const ENGINE: u32 = 0x10;
const SCREEN: u32 = 0x40;

const STR_HASH: u32 = 0x0031_7670;
const DELETE: u32 = 0x0031_7e50;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const UISTATE_CTOR: u32 = 0x0039_e2a0;
const UISTATE_DTOR: u32 = 0x0039_e390;
const UISTATE_ON_ACTIVATE: u32 = 0x0039_e4c0;
const LIST_FIRST: u32 = 0x0039_7840;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const LOOKUP_VALUE: u32 = 0x0039_c778;
const FIND_OBJECT: u32 = 0x0039_d860;
const HIDE_OBJECT: u32 = 0x0039_e8b8;
const SHOW_OBJECT: u32 = 0x0039_e948;
const SWITCH_STATE: u32 = 0x0039_f400;
const SET_STRING: u32 = 0x003a_0c50;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_SET_FE_MUSIC_SCREEN: u32 = 0x0028_f140;
/// The base `cUIState` vtable the destructors leave behind.
const UISTATE_VTABLE: u32 = la(0x0047_0000, -0x2f30);

// ---------------------------------------------------------------------------------------------
// UIState_OnActivate and its cFEStateRuleSelect wrapper (festatebigradio.cpp, festateruleselect.cpp).

/// `UIState_OnActivate` (0x39e4c0): the first screen of the state's list (`this + 0x24`), if any,
/// is handed to the state's virtual `+0x68` method as `node + 0x40`. `UIList_First` leaves
/// `a1`..`a3` alone, so the incoming `a2`/`a3` reach the virtual call and the entry lanes reach
/// the list call. Returns the virtual call's `v0`, `0` without a node.
pub fn ui_state_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let node = call(c, LIST_FIRST, &[addi(this, 0x24), a1, a2, a3])?;
    if node == 0 {
        return Ok(0);
    }
    wcall(c, this, 0x68, &[addi(node, 0x40), a2, a3])
}
pub fn ui_state_on_activate_a(c: &mut Cpu) {
    adapt(c, ui_state_on_activate_a_entry)
}

fn ui_state_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ui_state_on_activate(c, this, a1, a2, a3)?))
}

/// `cFEStateRuleSelect_OnActivate` (0x191c48): `UIState_OnActivate` with every lane as it came
/// in. Returns the callee's `v0`.
pub fn rule_select_on_activate(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_ON_ACTIVATE, &[a0, a1, a2, a3])
}
pub fn rule_select_on_activate_a(c: &mut Cpu) {
    adapt(c, rule_select_on_activate_a_entry)
}

fn rule_select_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(rule_select_on_activate(c, a0, a1, a2, a3)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateTitle_Init (ovstates.cpp).

/// The title state's name string (`"cFEStateTitle"`).
const STR_TITLE_STATE: u32 = la(0x004a_0000, 0x17c8);
/// The state's autosave counter word.
const TITLE_AUTOSAVE: u32 = 0x48;

/// `cFEStateTitle_Init` (0x194778): clear the autosave counter, create the title screen on the
/// state's engine (the engine word is read before the hash call) and start it, then set the FE
/// music screen to 0. Returns the music call's `v0`.
pub fn title_init(c: &mut Cpu, this: u64) -> R<u64> {
    wr(c, this, TITLE_AUTOSAVE, 0);
    let engine = rd(c, this, ENGINE);
    let name = hash_of(c, STR_TITLE_STATE)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_SET_FE_MUSIC_SCREEN, &[audio, 0])
}
pub fn title_init_a(c: &mut Cpu) {
    adapt(c, title_init_a_entry)
}

fn title_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(title_init(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateCareerStats (festatebuyattrib.cpp): the career statistics screens.

/// The state's vtable the complete-object constructors store.
const CAREER_VTABLE: u32 = la(0x0047_0000, 0x3838);
/// State words: the player-count byte (`+0x15`), the "input busy" byte (`+0x44`), the current
/// page (`+0x48`), the highlights scroll row (`+0x4c`), the race and freestyle scroll rows
/// (`+0x50`, `+0x54`), the race row count (`+0x58`), its medal count (`+0x5c`) and medal mask
/// (`+0x60`), the freestyle row count, medal count and mask (`+0x68`, `+0x6c`, `+0x70`).
const CS_FLAG: u32 = 0x0c;
const CS_PLAYERS: u32 = 0x15;
const CS_BUSY: u32 = 0x44;
const CS_PAGE: u32 = 0x48;
const CS_HIGHLIGHT_ROW: u32 = 0x4c;
const CS_RACE_ROW: u32 = 0x50;
const CS_FREESTYLE_ROW: u32 = 0x54;
const CS_RACE_ROWS: u32 = 0x58;
const CS_RACE_MEDALS: u32 = 0x5c;
const CS_RACE_MASK: u32 = 0x60;
const CS_FREESTYLE_ROWS: u32 = 0x68;
const CS_FREESTYLE_MEDALS: u32 = 0x6c;
const CS_FREESTYLE_MASK: u32 = 0x70;
/// The words `Init` clears besides the page (`+0x4c`..`+0x74`), in the order the old body wrote
/// them.
const CS_INIT_CLEAR: [u32; 11] = [
    0x4c, 0x50, 0x54, 0x58, 0x5c, 0x64, 0x60, 0x68, 0x70, 0x6c, 0x74,
];

const CAREER_STATS_NAME: u32 = la(0x0047_0000, -0xe98);
/// `GetNumPlayers`-style helper the constructor stores in the player byte (`0x1a1cd0`).
const CS_PLAYER_COUNT: u32 = 0x001a_1cd0;
/// The state's base `OnActivate` (`0x186518`).
const CS_BASE_ON_ACTIVATE: u32 = 0x0018_6518;
const CS_SELECT_PAGE: u32 = 0x001f_5ba8;
const CS_SHOW_PAGE: u32 = 0x001f_5a38;
const CS_SHOW_HIGHLIGHTS_PAGE: u32 = 0x001f_5da0;
const CS_SHOW_RACE_PAGE: u32 = 0x001f_60e0;
const CS_SHOW_FREESTYLE_PAGE: u32 = 0x001f_6490;
const CS_SHOW_RECORDS_PAGE: u32 = 0x001f_6890;
const CS_COUNT_MEDALS: u32 = 0x001f_6f30;
const LOOKUP_NO_VALUE: u64 = 0xffff;

/// `cFEStateCareerStats_ctor` (0x1f54b0): the `cUIState` constructor with the caller's lanes, the
/// state's constant word (`0x2a`), its vtable, the busy byte cleared and the player-count byte
/// from the engine's first word. Returns `this`.
pub fn career_stats_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, CS_FLAG, 0x2a);
    wr(c, this, VTABLE, CAREER_VTABLE as u64);
    c.sb(at(this, CS_BUSY), 0);
    let engine = rd(c, this, ENGINE);
    let first = c.lw(engine as u32);
    let players = call(c, CS_PLAYER_COUNT, &[first, 0])?;
    c.sb(at(this, CS_PLAYERS), players);
    Ok(this)
}
pub fn career_stats_ctor_a(c: &mut Cpu) {
    adapt(c, career_stats_ctor_a_entry)
}

fn career_stats_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(career_stats_ctor(c, this, a1, a2, a3)?))
}

/// `cFEStateCareerStats_Init` (0x1f5508): creates and starts the career-stats screen on the
/// state's engine (the engine word is read before the hash call), clears the page, scroll and
/// medal words, counts the medals, shows the first page and sets the FE music screen to 8.
/// Returns the music call's `v0`.
pub fn career_stats_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = hash_of(c, CAREER_STATS_NAME)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    for field in CS_INIT_CLEAR {
        wr(c, this, field, 0);
    }
    wr(c, this, CS_PAGE, 0);
    call(c, CS_COUNT_MEDALS, &[this])?;
    call(c, CS_SHOW_PAGE, &[this])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_SET_FE_MUSIC_SCREEN, &[audio, 8])
}
pub fn career_stats_init_a(c: &mut Cpu) {
    adapt(c, career_stats_init_a_entry)
}

fn career_stats_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(career_stats_init(c, this)?))
}

/// `cFEStateCareerStats_TransitionIn` (0x1f55c0): with a nonzero `a1` the highlights page is
/// rebuilt (`a1`..`a3` are the entry lanes the old body hands on). Returns 0.
pub fn career_stats_transition_in(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    if a1 != 0 {
        call(c, CS_SHOW_HIGHLIGHTS_PAGE, &[this, a1, a2, a3])?;
    }
    Ok(0)
}
pub fn career_stats_transition_in_a(c: &mut Cpu) {
    adapt(c, career_stats_transition_in_a_entry)
}

fn career_stats_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(career_stats_transition_in(c, this, a1, a2, a3)?))
}

/// `cFEStateCareerStats_OnActivate` (0x1f55e8): the base `OnActivate` with every lane as it came
/// in, then `SelectPage(this, current page)`. Returns the select call's `v0`.
pub fn career_stats_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, CS_BASE_ON_ACTIVATE, &[this, a1, a2, a3])?;
    let page = rd(c, this, CS_PAGE);
    call(c, CS_SELECT_PAGE, &[this, page])
}
pub fn career_stats_on_activate_a(c: &mut Cpu) {
    adapt(c, career_stats_on_activate_a_entry)
}

fn career_stats_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(career_stats_on_activate(c, this, a1, a2, a3)?))
}

/// `cFEStateCareerStats_OnWidgetNotify` (0x1f5618): `0x100` for the notifications 6, 8 and 9,
/// `0x101` for everything else (whole-register compares).
pub fn career_stats_on_widget_notify(_c: &mut Cpu, notification: u64) -> u64 {
    match notification {
        6 | 8 | 9 => 0x100,
        _ => 0x101,
    }
}
pub fn career_stats_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, career_stats_on_widget_notify_a_entry)
}

fn career_stats_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let notification = a.d(2);
    Ok(Out::raw(career_stats_on_widget_notify(c, notification)))
}

/// `cFEStateCareerStats_OnWidgetAction` (0x1f5650): action 6 on a widget asks the engine's
/// factory for the state of the widget's index and switches to it. `None` leaves `v0` as the
/// caller had it (no widget); any other action than 6 leaves `6` (the `li` in the compare's
/// delay slot).
pub fn career_stats_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if action != 6 {
        return Ok(Some(6));
    }
    let engine = rd(c, this, ENGINE);
    let index = rd(c, widget, 0x18);
    let factory = rd(c, engine, 0);
    let state = vcall(c, factory, 0x04, 0x28, &[this, index, factory])?;
    if state == 0 {
        return Ok(Some(0));
    }
    let engine = rd(c, this, ENGINE);
    Ok(Some(call(c, SWITCH_STATE, &[addi(engine, 0x18), state])?))
}
pub fn career_stats_on_widget_action_a(c: &mut Cpu) {
    adapt(c, career_stats_on_widget_action_a_entry)
}

fn career_stats_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(career_stats_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

/// Hash a navigation sound's name, look its value up in the screen and, if it has one, start it
/// (the screen word is read after the hash call and again after the lookup).
fn play_sound(c: &mut Cpu, this: u64, name: u32) -> R<()> {
    let hash = hash_of(c, name)?;
    let screen = rd(c, this, SCREEN);
    let value = call(c, LOOKUP_VALUE, &[screen, hash])?;
    if value != LOOKUP_NO_VALUE {
        let screen = rd(c, this, SCREEN);
        call(c, START_SCREEN, &[screen, value, 1])?;
    }
    Ok(())
}

/// `cFEStateCareerStats_HandleInput` (0x1f56c8): left/right on the pad turn the page (wrapping
/// 0..3) and rebuild it; up/down scroll the current page's list (highlights: rows 0..21, race and
/// freestyle: while the last of five rows is inside the list) and rebuild it, each with its
/// navigation sound. A finished scroll that cannot move sends sound arg 4, a move 2 (a page turn 1)
/// to the engine's sound object (`+0x14`, or the global at `gp + 0x2968`). Returns whether
/// anything changed (0/1).
pub fn career_stats_handle_input(c: &mut Cpu, this: u64, input: u64) -> R<u64> {
    let mut sound = 0u64;
    let mut changed = 0u64;
    if wcall(c, input, 0x98, &[])? != 0 {
        play_sound(c, this, la(0x004a_0000, 0x2358))?;
        let page = (rd(c, this, CS_PAGE) as u32).wrapping_sub(1);
        sound = 1;
        changed = 1;
        wr(c, this, CS_PAGE, sx(page));
        if (page as i32) < 0 {
            wr(c, this, CS_PAGE, 3);
        }
    } else if wcall(c, input, 0xa0, &[])? != 0 {
        play_sound(c, this, la(0x004a_0000, 0x2360))?;
        let page = (rd(c, this, CS_PAGE) as u32).wrapping_add(1);
        sound = 1;
        changed = 1;
        wr(c, this, CS_PAGE, sx(page));
        if (page as i32) >= 4 {
            wr(c, this, CS_PAGE, 0);
        }
    }
    if changed != 0 {
        let page = rd(c, this, CS_PAGE);
        call(c, CS_SELECT_PAGE, &[this, page])?;
        call(c, CS_SHOW_PAGE, &[this])?;
    }
    let page = rd(c, this, CS_PAGE) as i64;
    // (row word, row-count word or the highlights rule, page builder, up sound, down sound)
    let scroll = match page {
        0 => Some((
            CS_HIGHLIGHT_ROW,
            None,
            CS_SHOW_HIGHLIGHTS_PAGE,
            la(0x004a_0000, 0x2368),
            la(0x0047_0000, -0xe88),
        )),
        1 => Some((
            CS_RACE_ROW,
            Some(CS_RACE_ROWS),
            CS_SHOW_RACE_PAGE,
            la(0x004a_0000, 0x2370),
            la(0x0047_0000, -0xe78),
        )),
        2 => Some((
            CS_FREESTYLE_ROW,
            Some(CS_FREESTYLE_ROWS),
            CS_SHOW_FREESTYLE_PAGE,
            la(0x004a_0000, 0x2378),
            la(0x0047_0000, -0xe68),
        )),
        _ => None,
    };
    if let Some((row_word, rows_word, builder, up_sound, down_sound)) = scroll {
        let up = wcall(c, input, 0x88, &[])? != 0;
        let down = !up && wcall(c, input, 0x90, &[])? != 0;
        if up {
            let row = rd(c, this, row_word) as i64;
            if row <= 0 {
                sound = 4;
            } else {
                wr(c, this, row_word, sx((row as u32).wrapping_sub(1)));
                changed = 1;
                call(c, builder, &[this])?;
                play_sound(c, this, up_sound)?;
                sound = 2;
            }
        } else if down {
            let row = rd(c, this, row_word);
            let fits = match rows_word {
                None => ((row as u32).wrapping_add(3) as i32 as i64) < 24,
                Some(rows_word) => {
                    let rows = rd(c, this, rows_word) as i64;
                    ((row as u32).wrapping_add(5) as i32 as i64) < rows
                }
            };
            if !fits {
                sound = 4;
            } else {
                wr(c, this, row_word, sx((row as u32).wrapping_add(1)));
                changed = 1;
                call(c, builder, &[this])?;
                play_sound(c, this, down_sound)?;
                sound = 2;
            }
        }
    }
    let engine = rd(c, this, ENGINE);
    let mut speaker = rd(c, engine, 0x14);
    if speaker == 0 {
        speaker = sx(gp_at(c, 0x2968));
    }
    if speaker != 0 {
        vcall(c, speaker, 0, 0x10, &[sound])?;
    }
    Ok(changed)
}
pub fn career_stats_handle_input_a(c: &mut Cpu) {
    adapt(c, career_stats_handle_input_a_entry)
}

fn career_stats_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(career_stats_handle_input(c, this, input)?))
}

/// `cFEStateCareerStats_ShowPage` (0x1f5a38): hides the four page groups, shows the current
/// page's group (the highlights and race groups show `1`, records and freestyle `0` into the two
/// header widgets' visibility) and sets both header widgets' visibility with it. Returns the last
/// call's `v0`.
pub fn career_stats_show_page(c: &mut Cpu, this: u64) -> R<u64> {
    let groups = [
        la(0x0047_0000, -0xe58),
        la(0x0047_0000, -0xe48),
        la(0x0047_0000, -0xe38),
        la(0x0047_0000, -0xe20),
    ];
    for group in groups {
        call(c, HIDE_OBJECT, &[this, group as u64])?;
    }
    let mut flag = 1u64;
    let page = rd(c, this, CS_PAGE) as i64;
    match page {
        1 => {
            call(c, SHOW_OBJECT, &[this, groups[1] as u64])?;
        }
        2 => {
            call(c, SHOW_OBJECT, &[this, groups[2] as u64])?;
        }
        0 => {
            call(c, SHOW_OBJECT, &[this, groups[0] as u64])?;
            flag = 0;
        }
        3 => {
            call(c, SHOW_OBJECT, &[this, groups[3] as u64])?;
            flag = 0;
        }
        _ => {}
    }
    let mut result = 0;
    for name in [la(0x0047_0000, -0xe10), la(0x0047_0000, -0xe00)] {
        result = find_named(c, this, name)?;
        if result != 0 {
            result = wcall(c, result, 0x48, &[flag])?;
        }
    }
    Ok(result)
}
pub fn career_stats_show_page_a(c: &mut Cpu) {
    adapt(c, career_stats_show_page_a_entry)
}

fn career_stats_show_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(career_stats_show_page(c, this)?))
}

/// `cFEStateCareerStats_SelectPage` (0x1f5ba8): stores the page, switches the four tab widgets
/// off, switches the chosen page's tab on (the widget is called without a null check, as the old
/// body does) and rebuilds the page. Returns the builder's `v0` (`1` for a negative page, `3` for
/// a page beyond 3).
pub fn career_stats_select_page(c: &mut Cpu, this: u64, page: u64) -> R<u64> {
    wr(c, this, CS_PAGE, page);
    let mut tabs = [0u64; 4];
    for (tab, name) in tabs.iter_mut().zip([
        la(0x0047_0000, -0xdf0),
        la(0x0047_0000, -0xde0),
        la(0x0047_0000, -0xdc8),
        la(0x0047_0000, -0xdb0),
    ]) {
        *tab = find_named(c, this, name)?;
        if *tab != 0 {
            wcall(c, *tab, 0x38, &[0])?;
        }
    }
    let current = rd(c, this, CS_PAGE) as i64;
    let (tab, builder) = match current {
        1 => (tabs[1], CS_SHOW_RACE_PAGE),
        0 => (tabs[0], CS_SHOW_HIGHLIGHTS_PAGE),
        2 => (tabs[2], CS_SHOW_FREESTYLE_PAGE),
        3 => (tabs[3], CS_SHOW_RECORDS_PAGE),
        page if page < 2 => return Ok(1),
        _ => return Ok(3),
    };
    wcall(c, tab, 0x38, &[1])?;
    call(c, builder, &[this])
}
pub fn career_stats_select_page_a(c: &mut Cpu) {
    adapt(c, career_stats_select_page_a_entry)
}

fn career_stats_select_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let page = a.d(1);
    Ok(Out::raw(career_stats_select_page(c, this, page)?))
}

/// `cFEStateCareerStats_SetText` (0x1f6840): `UIText_SetString` on the screen's named widget.
/// Returns the setter's `v0`, `0` without a widget.
pub fn career_stats_set_text(c: &mut Cpu, this: u64, name: u64, text: u64) -> R<u64> {
    let hash = call(c, STR_HASH, &[name])?;
    let screen = rd(c, this, SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    if widget == 0 {
        return Ok(0);
    }
    call(c, SET_STRING, &[widget, text])
}
pub fn career_stats_set_text_a(c: &mut Cpu) {
    adapt(c, career_stats_set_text_a_entry)
}

fn career_stats_set_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    let text = a.d(2);
    Ok(Out::raw(career_stats_set_text(c, this, name, text)?))
}

/// `cFEStateCareerStats_ctor_2` (0x220e58): the `cUIState` constructor (`a1 = 0`, the entry
/// `a2`/`a3`), then the state's vtable. Returns `this`.
pub fn career_stats_ctor_2(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0, a2, a3])?;
    wr(c, this, VTABLE, CAREER_VTABLE as u64);
    Ok(this)
}
pub fn career_stats_ctor_2_a(c: &mut Cpu) {
    adapt(c, career_stats_ctor_2_a_entry)
}

fn career_stats_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(career_stats_ctor_2(c, this, a2, a3)?))
}

/// `cFEStateCareerStats_dtor` (0x220e90): restores the base `cUIState` vtable and runs the base
/// destructor with every lane as it came in. Returns the callee's `v0`.
pub fn career_stats_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, UISTATE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, flags, a2, a3])
}
pub fn career_stats_dtor_a(c: &mut Cpu) {
    adapt(c, career_stats_dtor_a_entry)
}

fn career_stats_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(career_stats_dtor(c, this, flags, a2, a3)?))
}

/// The table of rank-event ids (`DAT_004780d0`, eight words) and of the freestyle events
/// (`DAT_00478110`, twelve words).
const RANK_EVENTS: u32 = la(0x0048_0000, -0x7f30);
const FREESTYLE_EVENTS: u32 = la(0x0048_0000, -0x7ef0);
/// `BELibrary` interface helpers: the human rider of a player slot, a rider's character, whether
/// a rival's reward is still pending, a rider's best place in an event and the event kind of an
/// event id.
const GET_HUMAN_RIDER: u32 = 0x0014_6e98;
const GET_CHARACTER: u32 = 0x0014_7398;
const IS_RIVAL_REWARD_PENDING: u32 = 0x0015_7b08;
const GET_EVENT_BEST_PLACE: u32 = 0x0015_8910;
const MAP_EVENT_TYPE: u32 = 0x0014_5870;

/// `BELibrary_GetInterface(BELibrary_GetInstance(), selector)`.
fn be_interface(c: &mut Cpu, selector: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, selector])
}

/// Adds `rows` and `freestyle` to the two row-count words (`+0x58`, `+0x68`), reading both before
/// either is stored.
fn add_rows(c: &mut Cpu, this: u64, rows: u32, freestyle: u32) {
    let race = (rd(c, this, CS_RACE_ROWS) as u32).wrapping_add(rows);
    let free = (rd(c, this, CS_FREESTYLE_ROWS) as u32).wrapping_add(freestyle);
    wr(c, this, CS_RACE_ROWS, sx(race));
    wr(c, this, CS_FREESTYLE_ROWS, sx(free));
}

/// Records one medal word of a list: the bit `index` of the mask and the count (both read after
/// the place call).
fn add_medal(c: &mut Cpu, this: u64, mask_word: u32, count_word: u32, index: u32) {
    let mask = rd(c, this, mask_word) as u32 | 1u32.wrapping_shl(index & 31);
    let count = (rd(c, this, count_word) as u32).wrapping_add(1);
    wr(c, this, mask_word, sx(mask));
    wr(c, this, count_word, sx(count));
}

/// `cFEStateCareerStats_CountMedals` (0x1f6f30): adds a row per rival whose reward is not
/// pending (3, 3 and 2 race rows, 4 freestyle rows each) and then scans the eight rank events
/// and the twelve freestyle events of the human rider's character, recording a medal bit and a
/// count for every event with no best place. Returns 0.
pub fn career_stats_count_medals(c: &mut Cpu, this: u64) -> R<u64> {
    let rewards = be_interface(c, 0xd)?;
    let player = be_interface(c, 1)?;
    let race = be_interface(c, 0)?;
    let rider = call(c, GET_HUMAN_RIDER, &[player, 0])?;
    let character = call(c, GET_CHARACTER, &[player, rider])?;
    let character = sx(character as u8 as i8 as i32 as u32);
    for (rival, race_rows) in [(0u64, 3u32), (1, 3), (2, 2)] {
        let rider = call(c, GET_HUMAN_RIDER, &[player, 0])?;
        if call(c, IS_RIVAL_REWARD_PENDING, &[rewards, rider, rival])? == 0 {
            add_rows(c, this, race_rows, 4);
        }
    }
    for index in 0..8u32 {
        let event = c.lw(RANK_EVENTS + 4 * index);
        let kind = if index % 3 == 0 { 4 } else { 0 };
        let place = call(
            c,
            GET_EVENT_BEST_PLACE,
            &[rewards, 0, character, kind, event],
        )?;
        if place as u8 == 0 {
            add_medal(c, this, CS_RACE_MASK, CS_RACE_MEDALS, index);
        }
    }
    for index in 0..12u32 {
        let kind = if index & 3 != 0 {
            let event = c.lw(FREESTYLE_EVENTS + 4 * index);
            call(c, MAP_EVENT_TYPE, &[race, event])?
        } else {
            5
        };
        let event = c.lw(FREESTYLE_EVENTS + 4 * index);
        let place = call(
            c,
            GET_EVENT_BEST_PLACE,
            &[rewards, 0, character, kind, event],
        )?;
        if place as u8 == 0 {
            add_medal(c, this, CS_FREESTYLE_MASK, CS_FREESTYLE_MEDALS, index);
        }
    }
    Ok(0)
}
pub fn career_stats_count_medals_a(c: &mut Cpu) {
    adapt(c, career_stats_count_medals_a_entry)
}

fn career_stats_count_medals_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(career_stats_count_medals(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// The freestyle and records pages (n35). Every widget name and text these pages build with
// `sprintf` into a private stack buffer is an owned `Vec<u8>`: the name is hashed from its bytes,
// the text goes to the widget through the owned setters (`set_string_bytes`, `state_*_object_bytes`)
// and no guest stack buffer exists. Calls to code that stays register-level are `call`s by
// address in the old order.

/// The constant strings of the pages (guest `.rodata`; the formats, widget names and fallback
/// texts the old bodies load with `lui`/`addiu`).
const FMT_INT: u32 = la(0x004a_0000, 0x2138);
const FMT_SEC: u32 = la(0x004a_0000, 0x23c8);
const FMT_BRACKET: u32 = la(0x004a_0000, 0x23c0);
const FMT_JAM: u32 = la(0x004a_0000, 0x23b0);
const FMT_COUNT: u32 = la(0x004a_0000, 0x2398);
const FMT_METERS: u32 = la(0x0047_0000, -0xbb0);
const TEXT_DASH: u32 = la(0x004a_0000, 0x2108);
const TEXT_NO_EVENT: u32 = la(0x004a_0000, 0x2168);
const FS_ARROW_UP: u32 = la(0x0047_0000, -0xcb8);
const FS_ARROW_DOWN: u32 = la(0x0047_0000, -0xca8);
const FS_HEADER: u32 = la(0x0047_0000, -0xc98);
const FS_FORMAT_PEAK: u32 = la(0x0047_0000, -0xc88);
const FS_FORMAT_TRACK: u32 = la(0x0047_0000, -0xc78);
const FS_FORMAT_POINTS: u32 = la(0x0047_0000, -0xc68);
const FS_FORMAT_MEDAL: u32 = la(0x0047_0000, -0xc58);
const REC_FAVORITE_LABEL: u32 = la(0x0047_0000, -0xb70);
const REC_FAVORITE_TEXT_ID: u32 = la(0x0047_0000, -0xb58);
const REC_FAVORITE_TEXT: u32 = la(0x0047_0000, -0xb40);
/// The widget-name pairs (count text, event name) of the seven record rows, the formats of their
/// counts and the offsets of their count and event words in the 0x54-byte record block.
const REC_ROWS: [(u32, u32, u32, u32, u32); 7] = [
    (
        0x00,
        0x04,
        FMT_INT,
        la(0x004a_0000, 0x23b8),
        la(0x0047_0000, -0xc48),
    ),
    (
        0x28,
        0x2c,
        FMT_SEC,
        la(0x0047_0000, -0xc38),
        la(0x0047_0000, -0xc28),
    ),
    (
        0x08,
        0x0c,
        FMT_INT,
        la(0x004a_0000, 0x23d0),
        la(0x0047_0000, -0xc10),
    ),
    (
        0x10,
        0x14,
        FMT_INT,
        la(0x0047_0000, -0xc00),
        la(0x0047_0000, -0xbf0),
    ),
    (
        0x18,
        0x1c,
        FMT_INT,
        la(0x0047_0000, -0xbd8),
        la(0x0047_0000, -0xbc8),
    ),
    (
        0x30,
        0x34,
        FMT_METERS,
        la(0x0047_0000, -0xba0),
        la(0x0047_0000, -0xb90),
    ),
    (
        0x38,
        0x3c,
        FMT_SEC,
        la(0x004a_0000, 0x23d8),
        la(0x0047_0000, -0xb80),
    ),
];
/// `BENewRaceInt_GetTrackNameByIndex`, `BENewRaceInt_GetEventRecordTarget`,
/// `cBELibrary_getCharacterID`, `BEScoreInt_GetBestRecords`, `__extendsfdf2` and
/// `UIText_SetUnicodeStringByID`.
const GET_TRACK_NAME: u32 = 0x0014_4c60;
const GET_EVENT_RECORD: u32 = 0x0014_56a0;
const GET_CHARACTER_ID: u32 = 0x0014_a080;
const GET_BEST_RECORDS: u32 = 0x0015_5288;
const EXTEND_SF_DF: u32 = 0x0041_3af8;
const SET_TEXT_BY_ID: u32 = 0x003a_1000;
/// The `gp`-relative float the percent row multiplies by (`gp - 0x5548`).
const GP_PERCENT_SCALE: i32 = -0x5548;
/// The size of the record block the page copies off the heap before it calls anything else.
const RECORD_BLOCK: u32 = 0x54;

/// `sprintf(buf, format, args)` as an owned value (the formatted bytes, no NUL).
fn text_of(c: &mut Cpu, format: u32, args: &[Arg]) -> Vec<u8> {
    sprintf_guest_format(c, format, args)
}

/// `UIScreen_FindObject(state.screen, StrHash(name))` for a Rust-owned name: the hash is a pure
/// function of the bytes, the screen word is read after it.
fn find_named_bytes(c: &mut Cpu, this: u64, name: &[u8]) -> R<u64> {
    let hash = sx(str_hash_bytes(name));
    let screen = rd(c, this, SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

/// `cFEStateCareerStats_SetText` with an owned text: the constant widget name is hashed by the
/// guest `StrHash`, a widget that exists gets the text.
fn set_page_text(c: &mut Cpu, this: u64, name: u32, text: &[u8]) -> R<()> {
    let hash = call(c, STR_HASH, &[name as u64])?;
    let screen = rd(c, this, SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    if widget != 0 {
        set_string_bytes(c, widget, text)?;
    }
    Ok(())
}

/// `cFEStateCareerStats_SetText` with a constant guest text (the pointer goes to the setter).
fn set_page_constant(c: &mut Cpu, this: u64, name: u32, text: u32) -> R<()> {
    let hash = call(c, STR_HASH, &[name as u64])?;
    let screen = rd(c, this, SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    if widget != 0 {
        set_string(c, widget, text as u64)?;
    }
    Ok(())
}

/// `cFEStateCareerStats_ShowFreestylePage` (0x1f6490): the up/down arrows, the `medals / count`
/// header and five rows of peak number, track (a jam's name every fourth row), points and medal
/// marker; rows past the count are hidden. Every name and text is an owned value. Returns 0
/// (the loop's last compare).
pub fn career_stats_show_freestyle_page(c: &mut Cpu, this: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    // The old body keeps the interface in a stack word (`sw`/`lw`): its upper half is clean.
    let race = sx(call(c, BE_GET_INTERFACE, &[library, 0])? as u32);
    let scroll = rd(c, this, CS_FREESTYLE_ROW) as i64;
    let target = if scroll > 0 { SHOW_OBJECT } else { HIDE_OBJECT };
    call(c, target, &[this, FS_ARROW_UP as u64])?;
    let scroll = rd(c, this, CS_FREESTYLE_ROW) as u32;
    let rows = rd(c, this, CS_FREESTYLE_ROWS) as u32 as i32;
    let target = if (scroll.wrapping_add(5) as i32) < rows {
        SHOW_OBJECT
    } else {
        HIDE_OBJECT
    };
    call(c, target, &[this, FS_ARROW_DOWN as u64])?;
    let hash = call(c, STR_HASH, &[FS_HEADER as u64])?;
    let screen = rd(c, this, SCREEN);
    let header = call(c, FIND_OBJECT, &[screen, hash])?;
    let rows = rd(c, this, CS_FREESTYLE_ROWS);
    let medals = rd(c, this, CS_FREESTYLE_MEDALS);
    let text = text_of(c, FMT_COUNT, &[Arg::Int(medals), Arg::Int(rows)]);
    set_string_bytes(c, header, &text)?;
    for slot in 0..5u32 {
        let scroll = rd(c, this, CS_FREESTYLE_ROW) as u32;
        let rows = rd(c, this, CS_FREESTYLE_ROWS) as u32 as i32;
        let index = scroll.wrapping_add(slot) as i32;
        let slot_arg = Arg::Int(u64::from(slot));
        if index < rows {
            let level = index / 4;
            let name = text_of(c, FS_FORMAT_PEAK, &[slot_arg]);
            let widget = find_named_bytes(c, this, &name)?;
            let text = text_of(c, FMT_INT, &[Arg::Int(sx(level.wrapping_add(1) as u32))]);
            set_string_bytes(c, widget, &text)?;
            let name = text_of(c, FS_FORMAT_TRACK, &[slot_arg]);
            let widget = find_named_bytes(c, this, &name)?;
            let event_at = FREESTYLE_EVENTS.wrapping_add((index as u32) << 2);

            let record = if index & 3 != 0 {
                let event = c.lw(event_at);
                let track = call(c, GET_TRACK_NAME, &[race, event])?;
                set_string(c, widget, track)?;
                let event = c.lw(event_at);
                let kind = call(c, MAP_EVENT_TYPE, &[race, event])?;
                let event = c.lw(event_at);
                call(c, GET_EVENT_RECORD, &[race, event, kind])?
            } else {
                let event = c.lw(event_at);
                let track = call(c, GET_TRACK_NAME, &[race, event])?;
                let text = text_of(c, FMT_JAM, &[Arg::GuestStr(track as u32)]);
                set_string_bytes(c, widget, &text)?;
                let event = c.lw(event_at);
                call(c, GET_EVENT_RECORD, &[race, event, 5])?
            };
            let text = text_of(c, FMT_INT, &[Arg::Int(record)]);
            let name = text_of(c, FS_FORMAT_POINTS, &[slot_arg]);
            let widget = find_named_bytes(c, this, &name)?;
            set_string_bytes(c, widget, &text)?;
            let name = text_of(c, FS_FORMAT_MEDAL, &[slot_arg]);
            let mask = rd(c, this, CS_FREESTYLE_MASK) as u32;
            if mask & 1u32.wrapping_shl(index as u32 & 31) != 0 {
                state_show_object_bytes(c, this, &name)?;
            } else {
                state_hide_object_bytes(c, this, &name)?;
            }
        } else {
            for format in [
                FS_FORMAT_PEAK,
                FS_FORMAT_TRACK,
                FS_FORMAT_POINTS,
                FS_FORMAT_MEDAL,
            ] {
                let name = text_of(c, format, &[slot_arg]);
                state_hide_object_bytes(c, this, &name)?;
            }
        }
    }
    Ok(0)
}
pub fn career_stats_show_freestyle_page_a(c: &mut Cpu) {
    adapt(c, career_stats_show_freestyle_page_a_entry)
}

fn career_stats_show_freestyle_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(career_stats_show_freestyle_page(c, this)?))
}

/// `cFEStateCareerStats_ShowRecordsPage` (0x1f6890): copies the rider's 0x54-byte record block
/// (`BEScoreInt_GetBestRecords`) into a Rust array, fills seven count/event rows from it
/// (`-` and `- - -` for a row with no count), the favourite-event label and the favourite-event
/// count. Returns 0: the old body leaves the last setter's stale `v0`, which no caller reads.
pub fn career_stats_show_records_page(c: &mut Cpu, this: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let race = call(c, BE_GET_INTERFACE, &[library, 0])?;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let score = call(c, BE_GET_INTERFACE, &[library, 8])?;
    let character = call(c, GET_CHARACTER_ID, &[0])?;
    let block = call(c, GET_BEST_RECORDS, &[score, 0, character])?;
    let mut record = [0u8; RECORD_BLOCK as usize];
    for (offset, byte) in record.iter_mut().enumerate() {
        *byte = c.lbu((block as u32).wrapping_add(offset as u32)) as u8;
    }
    let word = |offset: u32| {
        let at = offset as usize;
        u32::from_le_bytes([record[at], record[at + 1], record[at + 2], record[at + 3]])
    };
    for (count_at, event_at, format, count_name, event_name) in REC_ROWS {
        let count = word(count_at);
        let event = sx(word(event_at));
        if (count as i32) > 0 {
            let arg = if format == FMT_METERS {
                // `n * 0.01f` widened to a double by the soft-float helper.
                let scale = FpuF32(c.lwu(gp_at(c, GP_PERCENT_SCALE)) as u32);
                c.f[12] = (FpuF32::from_i32(count as i32) * scale).0;
                let wide = call(c, EXTEND_SF_DF, &[])?;
                Arg::Double(f64::from_bits(wide))
            } else {
                Arg::Int(sx(count))
            };
            let text = text_of(c, format, &[arg]);
            set_page_text(c, this, count_name, &text)?;
            let track = call(c, GET_TRACK_NAME, &[race, event])?;
            let text = text_of(c, FMT_BRACKET, &[Arg::GuestStr(track as u32)]);
            set_page_text(c, this, event_name, &text)?;
        } else {
            set_page_constant(c, this, count_name, TEXT_DASH)?;
            set_page_constant(c, this, event_name, TEXT_NO_EVENT)?;
        }
    }
    let hash = call(c, STR_HASH, &[REC_FAVORITE_LABEL as u64])?;
    let screen = rd(c, this, SCREEN);
    let label = call(c, FIND_OBJECT, &[screen, hash])?;
    let text_id = call(c, STR_HASH, &[REC_FAVORITE_TEXT_ID as u64])?;
    call(c, SET_TEXT_BY_ID, &[label, text_id])?;
    let favorite = word(0x20);
    let text = if (favorite as i32) > 0 {
        text_of(c, FMT_INT, &[Arg::Int(sx(favorite))])
    } else {
        // `sh(buf, lhu(dash))`: the first two bytes of the dash text, read as a C string.
        let pair = c.lhu(TEXT_DASH) as u16;
        let mut bytes = pair.to_le_bytes().to_vec();
        if let Some(end) = bytes.iter().position(|&b| b == 0) {
            bytes.truncate(end);
        }
        bytes
    };
    set_page_text(c, this, REC_FAVORITE_TEXT, &text)?;
    Ok(0)
}
pub fn career_stats_show_records_page_a(c: &mut Cpu) {
    adapt(c, career_stats_show_records_page_a_entry)
}

fn career_stats_show_records_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(career_stats_show_records_page(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// The highlights and race pages (n47). Same shape as the freestyle page: every widget name and
// text built with `sprintf` is an owned `Vec<u8>`. The trick-name producers are owned cores
// (`trick_build_name_value`, and `bonus_trick_name_value` below); the 8-byte trick id is a Rust
// value lent to the name core in a lent cell (an accepted bridge: the core reads the id
// fields from guest memory).

const GET_RECORD_LEVEL: u32 = 0x0015_52b0;
const FORMAT_MIN_SEC: u32 = 0x0020_a1a8;
const HL_ARROW_UP: u32 = la(0x0047_0000, -0xd98);
const HL_ARROW_DOWN: u32 = la(0x0047_0000, -0xd88);
const HL_FORMAT_SLOT: u32 = la(0x004a_0000, 0x2380);
const HL_FORMAT_LEVEL_NAME: u32 = la(0x004a_0000, 0x2388);
const HL_FORMAT_ON: u32 = la(0x0047_0000, -0xd78);
const HL_FORMAT_OFF: u32 = la(0x0047_0000, -0xd68);
const HL_FORMAT_TRICK_SLOT: u32 = la(0x004a_0000, 0x2390);
const HL_FORMAT_TRICK_TEXT: u32 = la(0x0047_0000, -0xd58);
const HL_FORMAT_REQ_SLOT: u32 = la(0x0047_0000, -0xd40);
const HL_LOCKED_TEXT_ID: u32 = la(0x0047_0000, -0xd30);
/// The pointer table of the level names (`%s%d` with the step number) and the 24 trick words,
/// one per highlight step.
const HL_LEVEL_NAMES: u32 = la(0x0044_0000, 0x1ba0);
const HL_TRICKS: u32 = la(0x0044_0000, 0x1b40);
/// The 24-entry bonus-trick table (16 bytes each; the first word is the trick).
const BONUS_TABLE: u32 = la(0x0044_0000, -0x29f8);
const BONUS_COUNT: u32 = 24;
const BONUS_SIZE: u32 = 0x10;

const RACE_ARROW_UP: u32 = la(0x0047_0000, -0xd18);
const RACE_ARROW_DOWN: u32 = la(0x0047_0000, -0xd08);
const RACE_HEADER: u32 = la(0x0047_0000, -0xcf8);
const RACE_FORMAT_PEAK: u32 = la(0x0047_0000, -0xce8);
const RACE_FORMAT_TRACK: u32 = la(0x0047_0000, -0xcd8);
const RACE_FORMAT_MEDAL: u32 = la(0x0047_0000, -0xcc8);
const RACE_FORMAT_TIME: u32 = la(0x004a_0000, 0x23a8);
const RACE_FORMAT_JAM: u32 = la(0x004a_0000, 0x23a0);
/// The race-row event words (`0x4780d0`) and their peak numbers (`0x4780f0`).
const RACE_EVENTS: u32 = RANK_EVENTS;
/// The peak number table of the race page (`lui 0x48, -0x7f10`: the old body's own table, 0x20
/// bytes below the freestyle events).
const RACE_PEAKS: u32 = la(0x0048_0000, -0x7f10);

/// The name of the trick id `id` (the 8-byte word), through the owned `Trick_BuildName` core.
fn trick_name_of(c: &mut Cpu, id: u64) -> R<Vec<u8>> {
    lend(c, 8, |c, cell| {
        c.sd(cell, id);
        Ok(trick_build_name_value(c, cell).bytes)
    })
}

/// `Trick_GetBonusTrickName(buf, trick, size)` (0x116e08) as an owned value: the name of the
/// required trick of the first bonus-table entry whose first word (sign-extended) is `trick`;
/// empty (`buf[0] = 0`) when there is none. The old body cleared an 8-byte id with `EA_MemSet` and
/// OR-ed the seven table fields in; here the id is a Rust value. (The same logic lives in
/// `ssx3-game-ai`'s `get_bonus_trick_name`, which this crate cannot depend on.)
fn bonus_trick_name_value(c: &mut Cpu, trick: u64) -> R<Vec<u8>> {
    for index in 0..BONUS_COUNT {
        let entry = BONUS_TABLE + BONUS_SIZE * index;
        if c.lw(entry) != trick {
            continue;
        }
        let byte = |c: &mut Cpu, k: u32| c.lbu(entry + k);
        let mut id = 0u64;
        id |= (byte(c, 8) & 3) << 10;
        id |= (byte(c, 9) & 0xf) << 12;
        id |= (byte(c, 10) & 7) << 16;
        id |= (byte(c, 11) & 7) << 19;
        id |= (byte(c, 12) & 0xf) << 28;
        id |= (byte(c, 13) & 0x7f) << 35;
        id |= (byte(c, 14) & 0x7f) << 43;
        if (id >> 32) as u32 & 0x3_f800 != 0 {
            id |= 1 << 42;
        }
        return trick_name_of(c, id);
    }
    Ok(Vec::new())
}

/// `UIState_ShowObject` / `HideObject` by address: the name is a guest constant.
fn toggle_constant(c: &mut Cpu, this: u64, name: u32, show: bool) -> R<()> {
    let target = if show { SHOW_OBJECT } else { HIDE_OBJECT };
    call(c, target, &[this, name as u64])?;
    Ok(())
}

/// `cFEStateCareerStats_ShowHighlightsPage` (0x1f5da0): the up/down arrows (`+0x4c` > 0, `+3 < 24`)
/// and three rows (`row + scroll` split into level and step by 3): the step's name text, a
/// checkmark or checkbox by the score interface's highlight level, the trick's name and, when the
/// step is done, the required bonus trick (the locked text otherwise). Every name and text is an
/// owned value. Returns 0 (the loop's last compare).
pub fn career_stats_show_highlights_page(c: &mut Cpu, this: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    // The old body keeps the interface in a stack word: its upper half is clean.
    let score = sx(call(c, BE_GET_INTERFACE, &[library, 8])? as u32);
    let scroll = rd(c, this, CS_HIGHLIGHT_ROW) as i64;
    toggle_constant(c, this, HL_ARROW_UP, scroll > 0)?;
    let scroll = rd(c, this, CS_HIGHLIGHT_ROW) as u32;
    toggle_constant(c, this, HL_ARROW_DOWN, (scroll.wrapping_add(3) as i32) < 24)?;
    for row in 0..3u32 {
        let scroll = rd(c, this, CS_HIGHLIGHT_ROW) as u32;
        let index = row.wrapping_add(scroll) as i32;
        let level = index / 3;
        let step = index % 3;
        let number = Arg::Int(u64::from(row + 1));
        let trick_word_at = HL_TRICKS.wrapping_add((index as u32) << 2);
        let mut done = false;
        let name = text_of(c, HL_FORMAT_SLOT, &[number]);
        let widget = find_named_bytes(c, this, &name)?;
        if widget != 0 {
            let level_name = c.lw(HL_LEVEL_NAMES.wrapping_add((level as u32) << 2)) as u32;
            let text = text_of(
                c,
                HL_FORMAT_LEVEL_NAME,
                &[
                    Arg::GuestStr(level_name),
                    Arg::Int(sx(step.wrapping_add(1) as u32)),
                ],
            );
            let text_id = sx(str_hash_bytes(&text));
            call(c, SET_TEXT_BY_ID, &[widget, text_id])?;
            let on = text_of(c, HL_FORMAT_ON, &[number]);
            let off = text_of(c, HL_FORMAT_OFF, &[number]);
            let reached = call(c, GET_RECORD_LEVEL, &[score, sx(level as u32)])?;
            if (step as i64) < (reached as i64) {
                state_show_object_bytes(c, this, &on)?;
                done = true;
                state_hide_object_bytes(c, this, &off)?;
            } else {
                state_hide_object_bytes(c, this, &on)?;
                state_show_object_bytes(c, this, &off)?;
            }
        }
        let name = text_of(c, HL_FORMAT_TRICK_SLOT, &[number]);
        let widget = find_named_bytes(c, this, &name)?;
        if widget != 0 {
            // `EA_MemSet(id, 0, 8)`, then the table word's low five bits into the id's top five.
            let id = u64::from(c.lwu(trick_word_at) as u32) << 59;
            let trick = trick_name_of(c, id)?;
            let text = text_of(c, HL_FORMAT_TRICK_TEXT, &[Arg::Str(&trick)]);
            set_string_bytes(c, widget, &text)?;
        }
        let name = text_of(c, HL_FORMAT_REQ_SLOT, &[number]);
        let widget = find_named_bytes(c, this, &name)?;
        if widget != 0 {
            if done {
                let trick = c.lw(trick_word_at);
                let text = bonus_trick_name_value(c, trick)?;
                set_string_bytes(c, widget, &text)?;
            } else {
                let text_id = call(c, STR_HASH, &[HL_LOCKED_TEXT_ID as u64])?;
                call(c, SET_TEXT_BY_ID, &[widget, text_id])?;
            }
        }
    }
    Ok(0)
}
pub fn career_stats_show_highlights_page_a(c: &mut Cpu) {
    adapt(c, career_stats_show_highlights_page_a_entry)
}

fn career_stats_show_highlights_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(career_stats_show_highlights_page(c, this)?))
}

/// `cFEStateCareerStats_ShowRacePage` (0x1f60e0): the arrows (`+0x50` > 0, `+5 < count (+0x58)`),
/// the `medals / count` header and five rows of peak number, track (`<name> Race` for every third
/// row), time (`FE_FormatMinSec` of the record) and medal marker (the done mask at `+0x60`); rows
/// past the count are hidden. Every name and text is an owned value. Returns 0.
pub fn career_stats_show_race_page(c: &mut Cpu, this: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let race = call(c, BE_GET_INTERFACE, &[library, 0])?;
    let scroll = rd(c, this, CS_RACE_ROW) as i64;
    toggle_constant(c, this, RACE_ARROW_UP, scroll > 0)?;
    let scroll = rd(c, this, CS_RACE_ROW) as u32;
    let rows = rd(c, this, CS_RACE_ROWS) as u32 as i32;
    toggle_constant(
        c,
        this,
        RACE_ARROW_DOWN,
        (scroll.wrapping_add(5) as i32) < rows,
    )?;
    let hash = call(c, STR_HASH, &[RACE_HEADER as u64])?;
    let screen = rd(c, this, SCREEN);
    let header = call(c, FIND_OBJECT, &[screen, hash])?;
    let rows = rd(c, this, CS_RACE_ROWS);
    let medals = rd(c, this, CS_RACE_MEDALS);
    let text = text_of(c, FMT_COUNT, &[Arg::Int(medals), Arg::Int(rows)]);
    set_string_bytes(c, header, &text)?;
    for slot in 0..5u32 {
        let scroll = rd(c, this, CS_RACE_ROW) as u32;
        let rows = rd(c, this, CS_RACE_ROWS) as u32 as i32;
        let index = slot.wrapping_add(scroll) as i32;
        let slot_arg = Arg::Int(u64::from(slot));
        if index < rows {
            let name = text_of(c, RACE_FORMAT_PEAK, &[slot_arg]);
            let widget = find_named_bytes(c, this, &name)?;
            let peak = c.lw(RACE_PEAKS.wrapping_add((index as u32) << 2));
            let text = text_of(c, FMT_INT, &[Arg::Int(sx((peak as u32).wrapping_add(1)))]);
            set_string_bytes(c, widget, &text)?;
            let name = text_of(c, RACE_FORMAT_TRACK, &[slot_arg]);
            let widget = find_named_bytes(c, this, &name)?;
            let event_at = RACE_EVENTS.wrapping_add((index as u32) << 2);
            let record;
            if index % 3 == 0 {
                let event = c.lw(event_at);
                let track = call(c, GET_TRACK_NAME, &[race, event])?;
                let text = text_of(c, RACE_FORMAT_JAM, &[Arg::GuestStr(track as u32)]);
                let event = c.lw(event_at);
                record = call(c, GET_EVENT_RECORD, &[race, event, 4])?;
                set_string_bytes(c, widget, &text)?;
            } else {
                let event = c.lw(event_at);
                record = call(c, GET_EVENT_RECORD, &[race, event, 0])?;
                let event = c.lw(event_at);
                let track = call(c, GET_TRACK_NAME, &[race, event])?;
                set_string(c, widget, track)?;
            }
            let name = text_of(c, RACE_FORMAT_TIME, &[slot_arg]);
            let widget = find_named_bytes(c, this, &name)?;
            let time = call(c, FORMAT_MIN_SEC, &[record])?;
            set_string(c, widget, time)?;
            let name = text_of(c, RACE_FORMAT_MEDAL, &[slot_arg]);
            let mask = rd(c, this, CS_RACE_MASK) as u32;
            if mask & 1u32.wrapping_shl(index as u32 & 31) != 0 {
                state_show_object_bytes(c, this, &name)?;
            } else {
                state_hide_object_bytes(c, this, &name)?;
            }
        } else {
            for format in [
                RACE_FORMAT_PEAK,
                RACE_FORMAT_TRACK,
                RACE_FORMAT_TIME,
                RACE_FORMAT_MEDAL,
            ] {
                let name = text_of(c, format, &[slot_arg]);
                state_hide_object_bytes(c, this, &name)?;
            }
        }
    }
    Ok(0)
}
pub fn career_stats_show_race_page_a(c: &mut Cpu) {
    adapt(c, career_stats_show_race_page_a_entry)
}

fn career_stats_show_race_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(career_stats_show_race_page(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// HUDMeter (ovstatetrophy.cpp): a screen-space bar whose rectangle block lives at the start of
// the object.

/// The meter's vtable (`+0x38`) and the global words the constructor and destructor keep: the
/// instance count (`gp - 0x984`), the flag that the HUD data exists (`gp - 0x988`) and the
/// pointer to the HUD data (`gp - 0x98c`).
const HUD_METER_VTABLE: u32 = la(0x0047_0000, 0x4230);
const HUD_VTABLE_FIELD: u32 = 0x38;
const GP_HUD_INSTANCES: i32 = -0x984;
const GP_HUD_ACTIVE: i32 = -0x988;
const GP_HUD_DATA: i32 = -0x98c;
/// Scale words (`gp - 0x54f4`, `gp - 0x54f0`) and the bar margin (`0x4c8ca0`).
const GP_HUD_BAR_SCALE: i32 = -0x54f4;
const GP_HUD_SIZE_SCALE: i32 = -0x54f0;
const HUD_BAR_MARGIN: u32 = la(0x004d_0000, -0x7360);
/// The constant fallback bar height (30.0), half (0.5), the full-screen rectangle (640 x 480).
const HUD_BAR_HEIGHT: FpuF32 = FpuF32(0x41f0_0000);
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const SCREEN_WIDTH: FpuF32 = FpuF32(0x4420_0000);
const SCREEN_HEIGHT: FpuF32 = FpuF32(0x43f0_0000);
const HUD_DELETE: u32 = DELETE;

/// The typed HUD a meter lives in, with its rider slot: the meter is the `cHUDRadar` of
/// `Hud1P::rider_info[slot]` (`hud + 0x48 + 0x8c * slot + 8`). `None` for a meter anywhere else
/// (or in a HUD that is not adopted): its words are guest bytes.
fn meter_home(c: &mut Cpu, this: u64) -> Option<(u32, usize)> {
    (0..2usize).find_map(|slot| {
        let hud = (this as u32).wrapping_sub(0x50 + 0x8c * slot as u32);
        c.live_object::<Hud1P>(hud).map(|_| (hud, slot))
    })
}

/// The float word of the radar at byte offset `field` (the `METER_*` words).
fn radar_word(r: &mut HudRadar, field: u32) -> &mut f32 {
    match field {
        METER_CENTER_X => &mut r.text_pos[0],
        METER_CENTER_Y => &mut r.text_pos[1],
        METER_TOP => &mut r.strip_top,
        METER_BOTTOM => &mut r.strip_bottom,
        METER_BAR_X => &mut r.strip_center_x,
        METER_BAR_TOP => &mut r.bar_top,
        METER_BAR_BOTTOM => &mut r.bottom_arrow_row,
        METER_BAR_HEIGHT => &mut r.pixels_per_unit,
        METER_RECT..=0x2c => &mut r.rect[((field - METER_RECT) / 4) as usize],
        METER_RECT_HEIGHT_SCALED => &mut r.split_pixels_per_unit,
        _ => panic!("HUDMeter has no float word at {field:#x}"),
    }
}

/// `swc1 this+field` of a meter word: into the typed HUD that holds the meter, else the bytes.
fn meter_wr(c: &mut Cpu, this: u64, field: u32, value: FpuF32) {
    match meter_home(c, this) {
        Some((hud, slot)) => with_hud(c, hud, |h| {
            *radar_word(&mut h.rider_info[slot].radar, field) = f32::from_bits(value.0);
        }),
        None => wrf(c, this, field, value),
    }
}

/// `lwc1 this+field` of a meter word.
fn meter_rd(c: &mut Cpu, this: u64, field: u32) -> FpuF32 {
    match meter_home(c, this) {
        Some((hud, slot)) => read_hud(c, hud, |h| {
            let mut radar = h.rider_info[slot].radar;
            FpuF32(radar_word(&mut radar, field).to_bits())
        }),
        None => rdf(c, this, field),
    }
}

/// `sw this+0x38`: the meter's vtable pointer.
fn meter_set_vptr(c: &mut Cpu, this: u64, vptr: u32) {
    match meter_home(c, this) {
        Some((hud, slot)) => with_hud(c, hud, |h| h.rider_info[slot].radar.vptr = vptr),
        None => wr(c, this, HUD_VTABLE_FIELD, u64::from(vptr)),
    }
}

/// The words `HUDMeter_SetRect` writes (byte offsets into the meter) and reads from the
/// rectangle (`x`, `y`, `w`, `h` at `+0`, `+4`, `+8`, `+0xc`).
const METER_CENTER_X: u32 = 0x00;
const METER_CENTER_Y: u32 = 0x04;
const METER_TOP: u32 = 0x08;
const METER_BOTTOM: u32 = 0x0c;
const METER_BAR_X: u32 = 0x10;
const METER_BAR_TOP: u32 = 0x14;
const METER_BAR_BOTTOM: u32 = 0x18;
const METER_BAR_HEIGHT: u32 = 0x1c;
const METER_RECT: u32 = 0x20;
const METER_RECT_HEIGHT_SCALED: u32 = 0x30;

/// `HUDMeter_SetRect` (0x20ec18) over a rectangle that `rect(c, i)` yields word by word
/// (`x`, `y`, `w`, `h` bits for `i` = 0..3). The reads sit exactly where the old body's loads
/// were, so a rectangle that overlaps the meter (a guest pointer) reads what the earlier stores
/// left; a Rust rectangle reads the same words whenever. Returns the `v0` the old body ends with:
/// the doubleword the last `ldl`/`ldr` pair into `$v0` loaded (`x` in the low word, `y` in the
/// high word; the second pair, `w`/`h`, lands in `$v1`).
fn hud_meter_set_rect_with(
    c: &mut Cpu,
    this: u64,
    mut rect: impl FnMut(&mut Cpu, u32) -> FpuF32,
) -> u64 {
    // The bar height: a fixed 30.0, or the HUD data's row count (an integer) times its row
    // height times the bar scale.
    let bar_height = if c.lw(gp_at(c, GP_HUD_ACTIVE)) as u32 == 0 {
        HUD_BAR_HEIGHT
    } else {
        let data = c.lw(gp_at(c, GP_HUD_DATA)) as u32;
        let scale = FpuF32(c.lwu(gp_at(c, GP_HUD_BAR_SCALE)) as u32);
        let (rows, row_height) = read_font(c, data, |f| {
            (
                FpuF32::from_i32(f.max_char_height),
                FpuF32(f.base_scale[1].to_bits()),
            )
        });
        (rows * row_height) * scale
    };
    let height = rect(c, 3);
    let width = rect(c, 2);
    let y = rect(c, 1);
    let x = rect(c, 0);
    let margin = FpuF32(c.lwu(HUD_BAR_MARGIN) as u32);
    let size_scale = FpuF32(c.lwu(gp_at(c, GP_HUD_SIZE_SCALE)) as u32);
    let bottom = (y + height) - bar_height;
    let center_x = x + width * HALF;
    meter_wr(c, this, METER_CENTER_X, center_x);
    meter_wr(c, this, METER_CENTER_Y, bottom);
    let top = rect(c, 1);
    meter_wr(c, this, METER_TOP, top);
    let height = rect(c, 3);
    let y = rect(c, 1);
    let bar_bottom = ((y + height) - bar_height) - margin;
    meter_wr(c, this, METER_BOTTOM, bar_bottom);
    let width = rect(c, 2);
    let x = rect(c, 0);
    let span = ((bar_bottom - top) - margin) * size_scale;
    let bar_x = x + width * HALF;
    meter_wr(c, this, METER_BAR_X, bar_x);
    let y = rect(c, 1);
    meter_wr(c, this, METER_BAR_HEIGHT, span);
    meter_wr(c, this, METER_BAR_BOTTOM, bar_bottom);
    meter_wr(c, this, METER_BAR_TOP, y + margin);
    let words = [rect(c, 0), rect(c, 1), rect(c, 2), rect(c, 3)];
    for (i, word) in words.iter().copied().enumerate() {
        meter_wr(c, this, METER_RECT + 4 * i as u32, word);
    }
    let scaled = meter_rd(c, this, METER_RECT + 12) * size_scale;
    meter_wr(c, this, METER_RECT_HEIGHT_SCALED, scaled);
    u64::from(words[0].0) | u64::from(words[1].0) << 32
}

/// `HUDMeter_SetRect` (0x20ec18): lays out the meter's blocks from the rectangle at `rect`.
/// Returns `v0`: the rectangle's first doubleword (`x`, `y` bits) as the last `ld` left it.
pub fn hud_meter_set_rect(c: &mut Cpu, this: u64, rect: u64) -> u64 {
    hud_meter_set_rect_with(c, this, |c, i| rdf(c, rect, 4 * i))
}
pub fn hud_meter_set_rect_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let rect = abi::arg64(c, 2);
    // `ldl`/`ldr` register 2 is `$v0`: the second pair loads the rectangle's `x`/`y` doubleword
    // into it, after the `lui v0, 0x4d` that the margin load used.
    c.g[V0][0] = hud_meter_set_rect(c, this, rect);
    abi::ret(c);
}

/// `HUDMeter_ctor` (0x20eaa0): the meter's vtable, a full-screen rectangle (0, 0, 640, 480) laid
/// out by `SetRect` (the rectangle lived in the old frame; it is a Rust value here) and the
/// instance count bumped. Returns `this`.
pub fn hud_meter_ctor(c: &mut Cpu, this: u64) -> u64 {
    meter_set_vptr(c, this, HUD_METER_VTABLE);
    let screen = [FpuF32::ZERO, FpuF32::ZERO, SCREEN_WIDTH, SCREEN_HEIGHT];
    let _ = hud_meter_set_rect_with(c, this, |_, i| screen[i as usize]);
    let address = gp_at(c, GP_HUD_INSTANCES);
    let count = (c.lw(address) as u32).wrapping_add(1);
    c.sw(address, sx(count));
    this
}
pub fn hud_meter_ctor_a(c: &mut Cpu) {
    adapt(c, hud_meter_ctor_a_entry)
}

fn hud_meter_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(hud_meter_ctor(c, this)))
}

/// `HUDMeter_dtor` (0x20eb08): the vtable and the instance count restored; when the last meter
/// goes the HUD-data flag is cleared; the delete flag (bit 0 of `a1`) frees the object with the
/// entry lanes. Returns the delete call's `v0`, `0` without the flag.
pub fn hud_meter_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    let address = gp_at(c, GP_HUD_INSTANCES);
    let count = (c.lw(address) as u32).wrapping_sub(1);
    meter_set_vptr(c, this, HUD_METER_VTABLE);
    c.sw(address, sx(count));
    if count == 0 {
        let active = gp_at(c, GP_HUD_ACTIVE);
        c.sw(active, 0);
    }
    if flags & 1 == 0 {
        return Ok(0);
    }
    call(c, HUD_DELETE, &[this, flags, a2, a3])
}
pub fn hud_meter_dtor_a(c: &mut Cpu) {
    adapt(c, hud_meter_dtor_a_entry)
}

fn hud_meter_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(hud_meter_dtor(c, this, flags, a2, a3)?))
}

// ---------------------------------------------------------------------------------------------
// cFELoadState (festateloadhint.cpp): the load screen; the multiplayer variant also shows two
// player result blocks.

/// The new-race mode byte (2: multiplayer).
const NEW_RACE_MODE: u32 = la(0x0053_0000, 0x5c11);
const LOAD_SCREEN_MP: u32 = la(0x0048_0000, -0x41c0);
const LOAD_SCREEN_SP: u32 = la(0x0048_0000, -0x41b0);
const SHOW_MP_PLAYER_STATS: u32 = 0x0024_72c0;
const SETUP_RESULT_WIDGET: u32 = 0x0024_7ab0;

/// `cFELoadState_Init` (0x245b80): looks the backend up, creates the multiplayer or the
/// single-player load screen on the state's engine (the engine word is read before the hash
/// call), starts it and, for the multiplayer screen, fills both player blocks. Returns the last
/// call's `v0`, `0` when no screen could be created.
pub fn load_state_init(c: &mut Cpu, this: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 0])?;
    let multiplayer = c.lb(NEW_RACE_MODE) == 2;
    let engine = rd(c, this, ENGINE);
    let name = if multiplayer {
        LOAD_SCREEN_MP
    } else {
        LOAD_SCREEN_SP
    };
    let hash = hash_of(c, name)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen == 0 {
        return Ok(0);
    }
    let started = call(c, START_SCREEN, &[screen, 0, 0])?;
    if !multiplayer {
        return Ok(started);
    }
    call(c, SHOW_MP_PLAYER_STATS, &[this, 0])?;
    call(c, SHOW_MP_PLAYER_STATS, &[this, 1])
}
pub fn load_state_init_a(c: &mut Cpu) {
    adapt(c, load_state_init_a_entry)
}

fn load_state_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(load_state_init(c, this)?))
}

/// `cFELoadState_OnWidgetCreated` (0x245cd0): looks the backend up; every mode but multiplayer
/// sets the created widget up as a result widget. Returns the setup's `v0`, or the mode byte
/// (2) for multiplayer.
pub fn load_state_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 0])?;
    let mode = c.lb(NEW_RACE_MODE);
    if mode == 2 {
        return Ok(mode);
    }
    call(c, SETUP_RESULT_WIDGET, &[this, widget])
}
pub fn load_state_on_widget_created_a(c: &mut Cpu) {
    adapt(c, load_state_on_widget_created_a_entry)
}

fn load_state_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(load_state_on_widget_created(c, this, widget)?))
}

// ---------------------------------------------------------------------------------------------
// Candidates.

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_1c48,
        rule_select_on_activate_a,
        "cFEStateRuleSelect_OnActivate",
    ),
    (0x0019_4778, title_init_a, "cFEStateTitle_Init"),
    (0x001f_54b0, career_stats_ctor_a, "cFEStateCareerStats_ctor"),
    (0x001f_5508, career_stats_init_a, "cFEStateCareerStats_Init"),
    (
        0x001f_55c0,
        career_stats_transition_in_a,
        "cFEStateCareerStats_TransitionIn",
    ),
    (
        0x001f_55e8,
        career_stats_on_activate_a,
        "cFEStateCareerStats_OnActivate",
    ),
    (
        0x001f_5618,
        career_stats_on_widget_notify_a,
        "cFEStateCareerStats_OnWidgetNotify",
    ),
    (
        0x001f_5650,
        career_stats_on_widget_action_a,
        "cFEStateCareerStats_OnWidgetAction",
    ),
    (
        0x001f_56c8,
        career_stats_handle_input_a,
        "cFEStateCareerStats_HandleInput",
    ),
    (
        0x001f_5a38,
        career_stats_show_page_a,
        "cFEStateCareerStats_ShowPage",
    ),
    (
        0x001f_5ba8,
        career_stats_select_page_a,
        "cFEStateCareerStats_SelectPage",
    ),
    (
        0x001f_6840,
        career_stats_set_text_a,
        "cFEStateCareerStats_SetText",
    ),
    (
        0x001f_6f30,
        career_stats_count_medals_a,
        "cFEStateCareerStats_CountMedals",
    ),
    (0x0020_eaa0, hud_meter_ctor_a, "HUDMeter_ctor"),
    (0x0020_eb08, hud_meter_dtor_a, "HUDMeter_dtor"),
    (0x0020_ec18, hud_meter_set_rect_a, "HUDMeter_SetRect"),
    (
        0x0022_0e58,
        career_stats_ctor_2_a,
        "cFEStateCareerStats_ctor_2",
    ),
    (0x0022_0e90, career_stats_dtor_a, "cFEStateCareerStats_dtor"),
    (0x0024_5b80, load_state_init_a, "cFELoadState_Init"),
    (
        0x0024_5cd0,
        load_state_on_widget_created_a,
        "cFELoadState_OnWidgetCreated",
    ),
    (0x0039_e4c0, ui_state_on_activate_a, "UIState_OnActivate"),
    (
        0x001f6490,
        career_stats_show_freestyle_page_a,
        "cFEStateCareerStats_ShowFreestylePage",
    ),
    (
        0x001f6890,
        career_stats_show_records_page_a,
        "cFEStateCareerStats_ShowRecordsPage",
    ),
    (
        0x001f_5da0,
        career_stats_show_highlights_page_a,
        "cFEStateCareerStats_ShowHighlightsPage",
    ),
    (
        0x001f_60e0,
        career_stats_show_race_page_a,
        "cFEStateCareerStats_ShowRacePage",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x0039_e4c0, ui_state_on_activate_a, "UIState_OnActivate"),
    (
        0x0019_1c48,
        rule_select_on_activate_a,
        "cFEStateRuleSelect_OnActivate",
    ),
    (0x0019_4778, title_init_a, "cFEStateTitle_Init"),
    (0x001f_54b0, career_stats_ctor_a, "cFEStateCareerStats_ctor"),
    (0x001f_5508, career_stats_init_a, "cFEStateCareerStats_Init"),
    (
        0x001f_55c0,
        career_stats_transition_in_a,
        "cFEStateCareerStats_TransitionIn",
    ),
    (
        0x001f_55e8,
        career_stats_on_activate_a,
        "cFEStateCareerStats_OnActivate",
    ),
    (
        0x001f_5618,
        career_stats_on_widget_notify_a,
        "cFEStateCareerStats_OnWidgetNotify",
    ),
    (
        0x001f_5650,
        career_stats_on_widget_action_a,
        "cFEStateCareerStats_OnWidgetAction",
    ),
    (
        0x001f_56c8,
        career_stats_handle_input_a,
        "cFEStateCareerStats_HandleInput",
    ),
    (
        0x001f_5a38,
        career_stats_show_page_a,
        "cFEStateCareerStats_ShowPage",
    ),
    (
        0x001f_5ba8,
        career_stats_select_page_a,
        "cFEStateCareerStats_SelectPage",
    ),
    (
        0x001f_6840,
        career_stats_set_text_a,
        "cFEStateCareerStats_SetText",
    ),
    (
        0x001f_6f30,
        career_stats_count_medals_a,
        "cFEStateCareerStats_CountMedals",
    ),
    (0x0020_eaa0, hud_meter_ctor_a, "HUDMeter_ctor"),
    (0x0020_eb08, hud_meter_dtor_a, "HUDMeter_dtor"),
    (0x0020_ec18, hud_meter_set_rect_a, "HUDMeter_SetRect"),
    (
        0x0022_0e58,
        career_stats_ctor_2_a,
        "cFEStateCareerStats_ctor_2",
    ),
    (0x0022_0e90, career_stats_dtor_a, "cFEStateCareerStats_dtor"),
    (0x0024_5b80, load_state_init_a, "cFELoadState_Init"),
    (
        0x0024_5cd0,
        load_state_on_widget_created_a,
        "cFELoadState_OnWidgetCreated",
    ),
    (
        0x001f_6490,
        career_stats_show_freestyle_page_a,
        "cFEStateCareerStats_ShowFreestylePage",
    ),
    (
        0x001f_6890,
        career_stats_show_records_page_a,
        "cFEStateCareerStats_ShowRecordsPage",
    ),
    (
        0x001f_5da0,
        career_stats_show_highlights_page_a,
        "cFEStateCareerStats_ShowHighlightsPage",
    ),
    (
        0x001f_60e0,
        career_stats_show_race_page_a,
        "cFEStateCareerStats_ShowRacePage",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1};

    // This module's private data range, gate word and magic (assignments.json, writer 3).
    const DATA: u32 = 0x0168_0000;
    const GATE: u32 = 0x0168_f000;
    const MAGIC: u32 = 0x4e31_3803;
    /// The state object (biased random contents) and the objects its fields point to.
    const THIS: u32 = DATA;
    const APP_OBJ: u32 = DATA + 0x1000;
    const ENGINE_OBJ: u32 = DATA + 0x1200;
    const CUSTOM_OBJ: u32 = DATA + 0x1300;
    const SCREEN_OBJ: u32 = DATA + 0x1400;
    const IFACE_OBJ: u32 = DATA + 0x1500;
    const INPUT_OBJ: u32 = DATA + 0x1600;
    const SPEAKER_OBJ: u32 = DATA + 0x1700;
    const ANSWERS: u32 = DATA + 0x1800;
    const COUNT: u32 = DATA + 0x1f00;
    const UNWIND_AT: u32 = DATA + 0x1f04;
    const SEED: u32 = DATA + 0x1f08;
    const INPUT_BITS: u32 = DATA + 0x1f0c;
    const RESULT: u32 = DATA + 0x1f10;
    const WIDGETS: u32 = DATA + 0x3000;
    /// The generic vtable: every 8-byte entry is `{ i16 delta; i16; u32 fake target }`.
    const GVT: u32 = DATA + 0x4000;
    const GVT_BYTES: u32 = 0x200;
    /// The pad object's vtable: entry `k` targets `INPUT_FAKE + 0x10 * k`; the query fakes
    /// answer bit `k` of `INPUT_BITS`.
    const IVT: u32 = DATA + 0x4400;
    const INPUT_FAKE: u32 = 0x0000_5000;
    /// The HUD data object (row count word at `+0x14`, row height float at `+0x34`) and the
    /// rectangle `HUDMeter_SetRect` reads.
    const HUD_DATA: u32 = DATA + 0x5000;
    const RECT_OBJ: u32 = DATA + 0x5100;
    const ARENA: u32 = DATA + 0x8000;
    const GAME_GP: u32 = crate::difftest::GAME_GP;

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 16)
    }

    /// A pointer with its upper half as compiled 64-bit code could leave it.
    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    /// The pointers a random word may be: every object of the fixture.
    fn pointer(rng: &mut difftest::Rng) -> u32 {
        match rng.next_u32() % 10 {
            0 => THIS,
            1 => APP_OBJ,
            2 => ENGINE_OBJ,
            3 => SCREEN_OBJ,
            4 => IFACE_OBJ,
            5 => INPUT_OBJ,
            6 => SPEAKER_OBJ,
            7 => ARENA + 0x100 * (rng.next_u32() % 16),
            _ => widget(rng.next_u32()),
        }
    }

    /// A word biased to the values the bodies compare with: zero, one, small counts, negative
    /// one, pointers into the fixture and, now and then, a larger offset.
    fn word(rng: &mut difftest::Rng) -> u32 {
        let r = rng.next_u32();
        match r % 20 {
            0..=4 => 0,
            5..=6 => 1,
            7..=10 => (r >> 8) % 16,
            11 => u32::MAX,
            12..=15 => pointer(rng),
            16 => 0x20 | (r >> 8) % 64,
            17 => (r >> 8) % 0x100 * 4,
            18 => 0x4000 + (r >> 8) % 0x1000,
            _ => (r >> 8) % 6,
        }
    }

    /// The test's `map`: every call is compared as it is, except `HUDMeter_SetRect`, which the
    /// typed constructor folds in (the old body runs the real one, so its writes are compared).
    fn keep(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == HUD_SET_RECT {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }
    const HUD_SET_RECT: u32 = 0x0020_ec18;

    macro_rules! fake_slots {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $target);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ee::$module::$slot)), $name);)*
            }
        };
    }

    // Every guest callee of the candidates: the callees answer from a per-seed table.
    fake_slots!(
        (
            fake_00145870,
            s01,
            OVERRIDE_00145870,
            f_00145870__generated,
            0x0014_5870
        ),
        (
            fake_00146e98,
            s01,
            OVERRIDE_00146E98,
            f_00146e98__generated,
            0x0014_6e98
        ),
        (
            fake_00147398,
            s01,
            OVERRIDE_00147398,
            f_00147398__generated,
            0x0014_7398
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
            fake_00157b08,
            s01,
            OVERRIDE_00157B08,
            f_00157b08__generated,
            0x0015_7b08
        ),
        (
            fake_00158910,
            s01,
            OVERRIDE_00158910,
            f_00158910__generated,
            0x0015_8910
        ),
        (
            fake_00186518,
            s02,
            OVERRIDE_00186518,
            f_00186518__generated,
            0x0018_6518
        ),
        (
            fake_001a1cd0,
            s03,
            OVERRIDE_001A1CD0,
            f_001a1cd0__generated,
            0x001a_1cd0
        ),
        (
            fake_001f5a38,
            s04,
            OVERRIDE_001F5A38,
            f_001f5a38__generated,
            0x001f_5a38
        ),
        (
            fake_001f5ba8,
            s04,
            OVERRIDE_001F5BA8,
            f_001f5ba8__generated,
            0x001f_5ba8
        ),
        (
            fake_001f5da0,
            s04,
            OVERRIDE_001F5DA0,
            f_001f5da0__generated,
            0x001f_5da0
        ),
        (
            fake_001f60e0,
            s04,
            OVERRIDE_001F60E0,
            f_001f60e0__generated,
            0x001f_60e0
        ),
        (
            fake_001f6490,
            s04,
            OVERRIDE_001F6490,
            f_001f6490__generated,
            0x001f_6490
        ),
        (
            fake_001f6890,
            s04,
            OVERRIDE_001F6890,
            f_001f6890__generated,
            0x001f_6890
        ),
        (
            fake_001f6f30,
            s04,
            OVERRIDE_001F6F30,
            f_001f6f30__generated,
            0x001f_6f30
        ),
        (
            fake_002472c0,
            s06,
            OVERRIDE_002472C0,
            f_002472c0__generated,
            0x0024_72c0
        ),
        (
            fake_00247ab0,
            s06,
            OVERRIDE_00247AB0,
            f_00247ab0__generated,
            0x0024_7ab0
        ),
        (
            fake_0028b180,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            0x0028_b180
        ),
        (
            fake_0028f140,
            s07,
            OVERRIDE_0028F140,
            f_0028f140__generated,
            0x0028_f140
        ),
        (
            fake_00317670,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_00317e50,
            s10,
            OVERRIDE_00317E50,
            f_00317e50__generated,
            0x0031_7e50
        ),
        (
            fake_00397840,
            s13,
            OVERRIDE_00397840,
            f_00397840__generated,
            0x0039_7840
        ),
        (
            fake_00397cc0,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            fake_0039c778,
            s13,
            OVERRIDE_0039C778,
            f_0039c778__generated,
            0x0039_c778
        ),
        (
            fake_0039c870,
            s13,
            OVERRIDE_0039C870,
            f_0039c870__generated,
            0x0039_c870
        ),
        (
            fake_0039d860,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            0x0039_d860
        ),
        (
            fake_0039e2a0,
            s13,
            OVERRIDE_0039E2A0,
            f_0039e2a0__generated,
            0x0039_e2a0
        ),
        (
            fake_0039e390,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            0x0039_e390
        ),
        (
            fake_0039e4c0,
            s13,
            OVERRIDE_0039E4C0,
            f_0039e4c0__generated,
            0x0039_e4c0
        ),
        (
            fake_0039e8b8,
            s13,
            OVERRIDE_0039E8B8,
            f_0039e8b8__generated,
            0x0039_e8b8
        ),
        (
            fake_0039e948,
            s13,
            OVERRIDE_0039E948,
            f_0039e948__generated,
            0x0039_e948
        ),
        (
            fake_0039f400,
            s13,
            OVERRIDE_0039F400,
            f_0039f400__generated,
            0x0039_f400
        ),
        (
            fake_003a0c50,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            0x003a_0c50
        ),
    );

    /// The floats the fixture uses for float words (PS2-valid: no NaN or infinity).
    const FLOATS: [u32; 8] = [
        0x0000_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x42c8_0000,
        0x3f00_0000,
        0xc2c8_0000,
        0x43b4_0000,
        0x4120_0000,
    ];

    fn fake_miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        let n = c.bus.read32(COUNT);
        assert!(n < 128, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        let seed = c.bus.read32(SEED);
        let hash = if target == STR_HASH {
            sx(crate::ui_boundaries::str_hash(c, a0 as u32))
        } else {
            0
        };
        fakes::fake_call(c, target);
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        let pick = (seed + n) as usize;
        match target {
            STR_HASH => answer = hash,
            BE_GET_INSTANCE => answer = APP_OBJ as u64,
            BE_GET_INTERFACE => answer = IFACE_OBJ as u64,
            FIND_OBJECT => {
                answer = if answer & 3 == 0 {
                    0
                } else {
                    widget(answer as u32) as u64
                }
            }
            CREATE_SCREEN => answer = if pick % 5 == 0 { 0 } else { SCREEN_OBJ as u64 },
            LIST_FIRST => {
                answer = if answer & 1 == 0 {
                    0
                } else {
                    wide(widget(answer as u32), pick as u32)
                }
            }
            LOOKUP_VALUE => {
                answer = [0xffff, 5, 0x1_0000_ffff, 0xffff, 0, 0xffff_ffff][pick % 6];
            }
            IS_RIVAL_REWARD_PENDING => {
                answer = [0, 1, 0x1_0000_0000, 0, 2][pick % 5];
            }
            GET_EVENT_BEST_PLACE => {
                answer = [0, 1, 0x100, 0x1_0000_0000, 5, 0x80, 0xff, 0x7f00][pick % 8];
            }
            GET_CHARACTER => {
                answer = [3, 0x80, 0x1ff, 0xffff_ff85, 0, 0x7f][pick % 6];
            }
            t if (INPUT_FAKE..INPUT_FAKE + 0x400).contains(&t) => {
                let k = (t - INPUT_FAKE) / 0x10;
                answer = ((c.bus.read32(INPUT_BITS) >> k) & 1) as u64;
            }
            _ => {}
        }
        c.g[V0][0] = answer;
        c.f[0] = FLOATS[(difftest::fakes::mix((n as u64) << 8 ^ target as u64) % 8) as usize];
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn fill_words(c: &mut Cpu, rng: &mut difftest::Rng, base: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            let value = word(rng);
            c.bus.write32(base + offset, value);
        }
    }

    /// A vtable of `{ delta, 0, fake target }` entries.
    fn fill_vtable(c: &mut Cpu, rng: &mut difftest::Rng, base: u32, target: u32) {
        for entry in 0..GVT_BYTES / 8 {
            let delta = (rng.next_u32() % 9) * 4;
            c.bus.write16(base + 8 * entry, delta as u16);
            c.bus.write16(base + 8 * entry + 2, 0);
            c.bus
                .write32(base + 8 * entry + 4, target + 0x10 * (entry % 0x100));
        }
    }

    /// The machine every test starts from: the objects the bodies reach, biased random contents,
    /// the generic vtable behind every object that has one, the callee answers and the argument
    /// lanes (the first a wide state pointer).
    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> difftest::Rng {
        let mut rng = fakes::machine(c, seed, 0x4e31_3803_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = fake_miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(INPUT_BITS, 0);
        c.bus
            .write32(UNWIND_AT, if seed < 12 { u32::MAX } else { seed % 6 });
        for (base, bytes) in [
            (THIS, 0x1000),
            (APP_OBJ, 0x100),
            (ENGINE_OBJ, 0x100),
            (CUSTOM_OBJ, 0x100),
            (SCREEN_OBJ, 0x100),
            (IFACE_OBJ, 0x100),
            (INPUT_OBJ, 0x100),
            (SPEAKER_OBJ, 0x100),
            (WIDGETS, 0x1000),
            (ARENA, 0x1000),
        ] {
            fill_words(c, &mut rng, base, bytes);
        }
        fill_vtable(c, &mut rng, GVT, fakes::FAKE);
        fill_vtable(c, &mut rng, IVT, INPUT_FAKE);
        // The object graph: a null object's vtable word (address 8) is the generic table too,
        // as the widget calls without a null check read it.
        c.bus.write32(8, GVT);
        c.bus.write32(ENGINE_OBJ, CUSTOM_OBJ);
        c.bus
            .write32(ENGINE_OBJ + 0x14, [0, SPEAKER_OBJ][(seed as usize / 3) % 2]);
        c.bus.write32(CUSTOM_OBJ + 4, GVT);
        c.bus.write32(SPEAKER_OBJ, GVT);
        c.bus.write32(GAME_GP.wrapping_add(0x2968), GVT);
        c.bus.write32(THIS + VTABLE, GVT);
        c.bus.write32(THIS + ENGINE, ENGINE_OBJ);
        c.bus.write32(THIS + SCREEN, SCREEN_OBJ);
        c.bus.write32(IFACE_OBJ + VTABLE, GVT);
        c.bus.write32(INPUT_OBJ + VTABLE, IVT);
        for k in 0..16 {
            c.bus.write32(widget(k) + VTABLE, GVT);
        }
        // The callee answers: zero, one, pointers, wide and negative words.
        for n in 0..128u32 {
            let value: u64 = match rng.next_u32() % 9 {
                0 | 1 => 0,
                2 => 1,
                3 | 4 => wide(widget(rng.next_u32()), rng.next_u32()),
                5 => u64::MAX,
                6 => 0x1_0000_0000 | rng.next_u32() as u64,
                7 => (rng.next_u32() % 16) as u64,
                _ => rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        // Argument lanes: whole registers, the first a (wide) state pointer.
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(widget(rng.next_u32()), rng.next_u32());
        c.g[A2][0] = random.rotate_left(17);
        c.g[A3][0] = random.rotate_left(33);
        c.g[T0][0] = random.rotate_left(5);
        c.g[T1][0] = random.rotate_left(9);
        c.f[12] = rng.next_u32();
        c.f[13] = rng.next_u32();
        rng
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr) => {
            boundary_test!($name, $entry, $old, $new, $seeds, |_c, _seed, _rng| {});
        };
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $tweak:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                let tweak: fn(&mut Cpu, u32, &mut difftest::Rng) = $tweak;
                fakes::boundary_mapped(
                    new,
                    $seeds,
                    &|c, seed| {
                        let mut rng = setup(c, seed, $entry);
                        tweak(c, seed, &mut rng);
                    },
                    keep,
                    &[],
                );
            }
        };
    }

    // -----------------------------------------------------------------------------------------
    // UIState_OnActivate, RuleSelect_OnActivate, Title_Init. Branch coverage: the list's first
    // node (`UIList_First` answers a pointer or zero), the incoming a1..a3 lanes (random whole
    // registers), the screen answer (zero or a screen) and unwinds at calls 0..5 from seed 12.

    boundary_test!(
        ui_state_on_activate_boundary,
        0x0039_e4c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_state_on_activate_a,
        96
    );
    boundary_test!(
        rule_select_on_activate_boundary,
        0x0019_1c48,
        ssx3_game_base::difftest::fakes::deleted_body,
        rule_select_on_activate_a,
        24
    );
    boundary_test!(
        title_init_boundary,
        0x0019_4778,
        ssx3_game_base::difftest::fakes::deleted_body,
        title_init_a,
        96
    );

    // -----------------------------------------------------------------------------------------
    // cFEStateCareerStats. Branch coverage: constructors and the destructor take random lanes
    // (the delete flags in a1 include wide words); TransitionIn's a1 is zero, one, wide with a
    // zero low word and -1; the notification list reaches 6, 7, 8, 9 and every other arm
    // (including wide words); OnWidgetAction draws the action from 5/6/7/0/wide 6, with and
    // without a widget, the factory answering zero or a state; HandleInput draws the four pad
    // queries from the seed's low bits, the page from -1..5, the scroll rows and row counts on
    // both sides of every limit, the sound object from the engine or the global, and the
    // lookup answers 0xffff and other values; ShowPage and SelectPage draw the page from -1..5
    // (and a wide page word), FindObject answers null widgets and widgets (a null tab is
    // called through address 8, as the old body does); CountMedals draws the rival, place,
    // character (sign-extended bytes) and map answers from the lists in `fake`.

    boundary_test!(
        career_stats_ctor_boundary,
        0x001f_54b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_ctor_a,
        64
    );
    boundary_test!(
        career_stats_init_boundary,
        0x001f_5508,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_init_a,
        96
    );
    boundary_test!(
        career_stats_transition_in_boundary,
        0x001f_55c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_transition_in_a,
        64,
        |c, seed, _rng| {
            c.g[A1][0] = [0, 1, 0x1_0000_0000, u64::MAX][seed as usize % 4];
        }
    );
    boundary_test!(
        career_stats_on_activate_boundary,
        0x001f_55e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_on_activate_a,
        48
    );
    boundary_test!(
        career_stats_on_widget_notify_boundary,
        0x001f_5618,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_on_widget_notify_a,
        40,
        |c, seed, _rng| {
            c.g[A2][0] =
                [6, 7, 8, 9, 5, 10, 0x1_0000_0006, u64::MAX, 0, 0x1_0000_0008][seed as usize % 10];
        }
    );
    boundary_test!(
        career_stats_on_widget_action_boundary,
        0x001f_5650,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_on_widget_action_a,
        160,
        |c, seed, _rng| {
            c.g[A2][0] = [5, 6, 6, 6, 7, 0, 0x1_0000_0006, 6][seed as usize % 8];
            c.g[A1][0] = if seed % 7 == 0 {
                0
            } else {
                wide(widget(seed / 2), seed)
            };
        }
    );
    boundary_test!(
        career_stats_handle_input_boundary,
        0x001f_56c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_handle_input_a,
        768,
        |c, seed, rng| {
            c.g[A1][0] = wide(INPUT_OBJ, seed);
            // Bit 0: up, 1: down, 2: left, 3: right (the pad queries at slots 0x88..0xa0).
            c.bus.write32(INPUT_BITS, (seed & 15) << 0x11);
            let pages = [0, 1, 2, 3, 0, 1, 2, 5, u32::MAX, 0, 1, 2];
            c.bus
                .write32(THIS + CS_PAGE, pages[(seed / 16) as usize % 12]);
            let rows = [0u32, 1, 3, 17, 20, 21, 24, u32::MAX];
            for field in [CS_HIGHLIGHT_ROW, CS_RACE_ROW, CS_FREESTYLE_ROW] {
                c.bus
                    .write32(THIS + field, rows[(rng.next_u32() % 8) as usize]);
            }
            let counts = [0u32, 5, 6, 10, 11, 12, 20];
            for field in [CS_RACE_ROWS, CS_FREESTYLE_ROWS] {
                c.bus
                    .write32(THIS + field, counts[(rng.next_u32() % 7) as usize]);
            }
        }
    );
    boundary_test!(
        career_stats_show_page_boundary,
        0x001f_5a38,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_show_page_a,
        160,
        |c, seed, _rng| {
            c.bus.write32(
                THIS + CS_PAGE,
                [0, 1, 2, 3, u32::MAX, 4, 5, 0x8000_0000][seed as usize % 8],
            );
        }
    );
    boundary_test!(
        career_stats_select_page_boundary,
        0x001f_5ba8,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_select_page_a,
        192,
        |c, seed, _rng| {
            c.g[A1][0] = [0, 1, 2, 3, u64::MAX, 4, 0x1_0000_0001, 7][seed as usize % 8];
        }
    );
    boundary_test!(
        career_stats_set_text_boundary,
        0x001f_6840,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_set_text_a,
        64,
        |c, seed, _rng| {
            c.g[A1][0] = [
                la(0x0047_0000, -0xe10),
                la(0x004a_0000, 0x17c8),
                la(0x0047_0000, -0xdf0),
                la(0x004a_0000, 0x2358),
            ][seed as usize % 4] as u64;
        }
    );
    boundary_test!(
        career_stats_count_medals_boundary,
        0x001f_6f30,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_count_medals_a,
        192
    );
    boundary_test!(
        career_stats_ctor_2_boundary,
        0x0022_0e58,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_ctor_2_a,
        32
    );
    boundary_test!(
        career_stats_dtor_boundary,
        0x0022_0e90,
        ssx3_game_base::difftest::fakes::deleted_body,
        career_stats_dtor_a,
        32
    );

    // -----------------------------------------------------------------------------------------
    // HUDMeter. Branch coverage: the HUD-data flag zero and nonzero (the fixed 30.0 bar height or
    // the data's row count times the row height times the scale, with row counts 0, 1, 3, 10 and
    // -1), float words from `FLOATS` for the rectangle, the scales and the margin, and a
    // rectangle that overlaps the meter's own block (`this + 4`, `+0x10`, `+0x20`) so the order
    // of the old body's reads and writes matters; the destructor's instance count reaches zero
    // (clearing the flag) or not, with the delete flag in bit 0 of a1 (and wide words).

    fn hud_globals(c: &mut Cpu, seed: u32) {
        c.bus
            .write32(GAME_GP.wrapping_sub(0x988), [0, 1, 5, 0][seed as usize % 4]);
        c.bus.write32(GAME_GP.wrapping_sub(0x98c), HUD_DATA);
        c.bus.write32(
            HUD_DATA + 0x14,
            [0, 1, 3, 10, u32::MAX][(seed / 4) as usize % 5],
        );
        c.bus
            .write32(HUD_DATA + 0x34, FLOATS[(seed / 3) as usize % 8]);
        c.bus.write32(
            GAME_GP.wrapping_sub(0x54f4),
            FLOATS[(seed / 5) as usize % 8],
        );
        c.bus.write32(
            GAME_GP.wrapping_sub(0x54f0),
            FLOATS[(seed / 7) as usize % 8],
        );
        c.bus
            .write32(HUD_BAR_MARGIN, FLOATS[(seed / 11) as usize % 8]);
    }

    boundary_test!(
        hud_meter_set_rect_boundary,
        0x0020_ec18,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud_meter_set_rect_a,
        256,
        |c, seed, rng| {
            hud_globals(c, seed);
            let rect = [RECT_OBJ, THIS + 0x20, THIS + 0x10, THIS + 4][(seed / 20) as usize % 4];
            for base in [RECT_OBJ, THIS] {
                for offset in (0..0x40).step_by(4) {
                    c.bus
                        .write32(base + offset, FLOATS[(rng.next_u32() % 8) as usize]);
                }
            }
            c.g[A2][0] = wide(rect, seed);
        }
    );
    boundary_test!(
        hud_meter_ctor_boundary,
        0x0020_eaa0,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud_meter_ctor_a,
        160,
        |c, seed, rng| {
            hud_globals(c, seed);
            for offset in (0..0x40).step_by(4) {
                c.bus
                    .write32(THIS + offset, FLOATS[(rng.next_u32() % 8) as usize]);
            }
            c.bus.write32(
                GAME_GP.wrapping_sub(0x984),
                [0, 1, 4, u32::MAX][(seed / 13) as usize % 4],
            );
        }
    );
    boundary_test!(
        hud_meter_dtor_boundary,
        0x0020_eb08,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud_meter_dtor_a,
        160,
        |c, seed, _rng| {
            c.bus.write32(
                GAME_GP.wrapping_sub(0x984),
                [1, 2, 0, 5, u32::MAX][(seed / 3) as usize % 5],
            );
            c.bus.write32(GAME_GP.wrapping_sub(0x988), 7);
            c.g[A1][0] = [
                0,
                1,
                2,
                3,
                0x1_0000_0001,
                u64::MAX,
                0x8000_0000_0000_0000,
                0x1_0000_0000,
            ][seed as usize % 8];
        }
    );

    // -----------------------------------------------------------------------------------------
    // cFELoadState. Branch coverage: the new-race mode byte 2 (multiplayer), 0, 1, 3 and -1, the
    // screen answer zero or a screen, and unwinds at calls 0..5 from seed 12.

    boundary_test!(
        load_state_init_boundary,
        0x0024_5b80,
        ssx3_game_base::difftest::fakes::deleted_body,
        load_state_init_a,
        240,
        |c, seed, _rng| {
            c.bus.write8(
                NEW_RACE_MODE,
                [2, 0, 1, 2, 0xff, 3][seed as usize % 6] as u8,
            );
        }
    );
    boundary_test!(
        load_state_on_widget_created_boundary,
        0x0024_5cd0,
        ssx3_game_base::difftest::fakes::deleted_body,
        load_state_on_widget_created_a,
        96,
        |c, seed, _rng| {
            c.bus.write8(
                NEW_RACE_MODE,
                [2, 0, 1, 2, 0xff, 3][seed as usize % 6] as u8,
            );
        }
    );
}

/// Boundary tests of the freestyle and records pages (n35 writer E). The old side is the
/// generated twin running the real `sprintf`, `StrHash`, `UIState_HideObject`/`ShowObject` and
/// `UIText_SetString` chains; the typed side folds all of them into owned values. The map drops
/// exactly the records of those folded producers: the whole subtree of `sprintf` and of a
/// `StrHash` of a stack name, the entry record of a Hide/Show of a stack name and of every
/// `UIText_SetString`, and the text chain's internal callees (conversion, wide length/copy,
/// `UIText_SetAsciiString`, and `strlen` of a stack buffer). Everything else (list walk, widget
/// lookups, dirty/style callbacks, allocation, line counting) stays compared.
#[cfg(test)]
mod n35_pages {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    const SPRINTF: u32 = 0x0041_7828;
    const FREE_TEXT: u32 = 0x003a_0b38;
    const COUNT_LINES: u32 = 0x003a_0b90;
    const ALLOCATE: u32 = 0x0031_7e30;
    const FREE: u32 = 0x0031_7e98;
    const ASCII_LENGTH: u32 = 0x0041_6810;
    const SET_ASCII: u32 = 0x003a_0c70;
    const ASCII_TO_WIDE: u32 = 0x0039_7ad8;
    const SET_WIDE_STRING: u32 = 0x003a_0eb0;
    const WIDE_LENGTH: u32 = 0x003d_bca0;
    const WIDE_COPY: u32 = 0x003d_be20;
    const WIDE_NCOPY: u32 = 0x003d_be40;
    const MEM_SET: u32 = 0x003e_6448;
    const BUILD_NAME: u32 = 0x0011_6950;
    const BONUS_NAME: u32 = 0x0011_6e08;
    /// Nonzero: `UIScreen_FindObject` on the screen misses now and then (the highlights page
    /// checks every widget; the other pages do not).
    const NULL_FINDS: u32 = BASE + 0x1c;

    // This module's private range, gate word and magic.
    const BASE: u32 = DATA + 0x90_0000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x6e35_0e01;
    const ENTRY: u32 = BASE + 4;
    const SEED: u32 = BASE + 8;
    const COUNT: u32 = BASE + 0x0c;
    const UNWIND_AT: u32 = BASE + 0x10;
    const ALLOCATED: u32 = BASE + 0x14;
    const RESULT: u32 = BASE + 0x18;
    const STATE: u32 = BASE + 0x100;
    const NODE: u32 = BASE + 0x300;
    const NODE2: u32 = BASE + 0x340;
    const APP: u32 = BASE + 0x400;
    const RACE_IF: u32 = BASE + 0x500;
    const SCORE_IF: u32 = BASE + 0x600;
    const RECORDS: u32 = BASE + 0x700;
    const NAMES: u32 = BASE + 0x800;
    const SCREEN_OBJ: u32 = BASE + 0xa00;
    const GVT: u32 = BASE + 0x1000;
    const GVT_BYTES: u32 = 0x200;
    const WIDGETS: u32 = BASE + 0x2000;
    const ARENA: u32 = BASE + 0x4000;
    const ZEROED: u32 = 0x2_0000;

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 16)
    }

    fn wide(seed: u32, pointer: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    fn in_stack(address: u64) -> bool {
        (difftest::SP - 0x4000..difftest::SP).contains(&(address as u32))
    }

    fn next(c: &mut Cpu, address: u32) -> u32 {
        let value = c.bus.read32(address);
        c.bus.write32(address, value + 1);
        value
    }

    fn run_generated(c: &mut Cpu, target: u32) {
        match target {
            SET_STRING => ssx3_game_base::difftest::fakes::deleted_body(c),
            BUILD_NAME => ssx3_game_base::difftest::fakes::deleted_body(c),
            MEM_SET => ssx3_game_base::difftest::fakes::deleted_body(c),
            _ => unreachable!(),
        }
    }

    /// The records the typed side's native owners make no call for: the setter and its internals,
    /// `SetText`, and Hide/Show of a stack name (their callees stay compared).
    fn map_producers(_: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
        let drop = match rec[0] as u32 {
            SET_STRING | 0x001f_6840 | SET_ASCII | ASCII_TO_WIDE | SET_WIDE_STRING
            | WIDE_LENGTH | WIDE_COPY | WIDE_NCOPY => true,
            // The id memset and the name build the typed side does as owned values (leaf calls
            // made by the old page itself; those inside the folded bonus name are not recorded).
            MEM_SET | BUILD_NAME => true,
            ASCII_LENGTH => in_stack(rec[1]),
            HIDE_OBJECT | SHOW_OBJECT => in_stack(rec[2]),
            _ => false,
        };
        if drop {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    fn fake_miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    fn fake(c: &mut Cpu, target: u32) {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        match target {
            SPRINTF => return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body),
            STR_HASH => {
                if in_stack(args[0]) {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                // A static label is hashed on both sides. Use the installed hash.
                return fakes::fall_back(c);
            }
            // The typed side calls Hide/Show by address too (constant names): both sides run the
            // installed ports, which replay has as well.
            HIDE_OBJECT => {
                return fakes::fall_back(c);
            }
            SHOW_OBJECT => {
                return fakes::fall_back(c);
            }
            // Only the old pages call these (the typed side owns them as values).
            SET_STRING | BUILD_NAME | MEM_SET => return run_generated(c, target),
            BONUS_NAME => return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body),
            _ => {}
        }
        let seed = c.bus.read32(SEED);
        let n = next(c, COUNT);
        assert!(n < 400, "unbounded fixture at {target:#x}");
        fakes::fake_call(c, target);
        for (i, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ i as u64);
        }
        let answer = match target {
            BE_GET_INSTANCE => wide(seed, APP),
            BE_GET_INTERFACE => {
                if args[1] as u32 == 8 {
                    wide(seed + 1, SCORE_IF)
                } else {
                    wide(seed + 2, RACE_IF)
                }
            }
            GET_CHARACTER_ID => wide(seed, seed % 5),
            GET_BEST_RECORDS => wide(seed, RECORDS + [0, 4, 2][(seed % 3) as usize]),
            GET_TRACK_NAME => wide(seed + n, NAMES + 0x20 * (args[1] as u32 % 8)),
            FORMAT_MIN_SEC => wide(seed + n, NAMES + 0x20 * (args[0] as u32 % 8)),
            GET_RECORD_LEVEL => [0, 1, 2, 3, u64::MAX][((seed + n) % 5) as usize],
            MAP_EVENT_TYPE => args[1] % 6,
            GET_EVENT_RECORD => {
                [0, 7, 1234, u64::MAX, 0x1_0000_0063, 59, 0x8000_0000][((seed + n) % 7) as usize]
            }
            FIND_OBJECT => {
                // A list walk (`Hide`/`Show`) misses now and then and goes on to the next node.
                if (args[0] as u32 == NODE && (seed + n) % 3 == 0)
                    || (c.bus.read32(NULL_FINDS) != 0
                        && args[0] as u32 == SCREEN_OBJ
                        && (seed + n) % 4 == 0)
                {
                    0
                } else {
                    wide(seed + n, widget(n))
                }
            }
            LIST_FIRST => {
                if seed % 4 == 0 {
                    0
                } else {
                    wide(seed, NODE)
                }
            }
            ALLOCATE => {
                let k = next(c, ALLOCATED);
                wide(seed, ARENA + 0x400 * (k % 24))
            }
            COUNT_LINES => 1,
            _ => 0,
        };
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    macro_rules! gated {
        ($(($name:ident, $previous:ident, $slot:path, $generated:path, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $target);
                }
            )*
            fn install() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $name);)*
            }
        };
    }

    gated!(
        (
            hash,
            P_HASH,
            ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            STR_HASH
        ),
        (
            sprintf_hook,
            P_FORMAT,
            ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            SPRINTF
        ),
        (
            hide,
            P_HIDE,
            ee::s13::OVERRIDE_0039E8B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            HIDE_OBJECT
        ),
        (
            show,
            P_SHOW,
            ee::s13::OVERRIDE_0039E948,
            ssx3_game_base::difftest::fakes::deleted_body,
            SHOW_OBJECT
        ),
        (
            set_string_hook,
            P_SET_STRING,
            ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            SET_STRING
        ),
        (
            first,
            P_FIRST,
            ee::s13::OVERRIDE_00397840,
            ssx3_game_base::difftest::fakes::deleted_body,
            LIST_FIRST
        ),
        (
            find,
            P_FIND,
            ee::s13::OVERRIDE_0039D860,
            ssx3_game_base::difftest::fakes::deleted_body,
            FIND_OBJECT
        ),
        (
            backend,
            P_BACKEND,
            ee::s01::OVERRIDE_0014DC80,
            ssx3_game_base::difftest::fakes::deleted_body,
            BE_GET_INSTANCE
        ),
        (
            interface,
            P_INTERFACE,
            ee::s01::OVERRIDE_0014DD58,
            ssx3_game_base::difftest::fakes::deleted_body,
            BE_GET_INTERFACE
        ),
        (
            character,
            P_CHARACTER,
            ee::s01::OVERRIDE_0014A080,
            ssx3_game_base::difftest::fakes::deleted_body,
            GET_CHARACTER_ID
        ),
        (
            best,
            P_BEST,
            ee::s01::OVERRIDE_00155288,
            ssx3_game_base::difftest::fakes::deleted_body,
            GET_BEST_RECORDS
        ),
        (
            track,
            P_TRACK,
            ee::s01::OVERRIDE_00144C60,
            ssx3_game_base::difftest::fakes::deleted_body,
            GET_TRACK_NAME
        ),
        (
            kind,
            P_KIND,
            ee::s01::OVERRIDE_00145870,
            ssx3_game_base::difftest::fakes::deleted_body,
            MAP_EVENT_TYPE
        ),
        (
            record,
            P_RECORD,
            ee::s01::OVERRIDE_001456A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            GET_EVENT_RECORD
        ),
        (
            allocate,
            P_ALLOCATE,
            ee::s10::OVERRIDE_00317E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            ALLOCATE
        ),
        (
            free,
            P_FREE,
            ee::s10::OVERRIDE_00317E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            FREE
        ),
        (
            free_text,
            P_FREE_TEXT,
            ee::s13::OVERRIDE_003A0B38,
            ssx3_game_base::difftest::fakes::deleted_body,
            FREE_TEXT
        ),
        (
            count_lines,
            P_COUNT_LINES,
            ee::s13::OVERRIDE_003A0B90,
            ssx3_game_base::difftest::fakes::deleted_body,
            COUNT_LINES
        ),
        (
            text_id,
            P_TEXT_ID,
            ee::s13::OVERRIDE_003A1000,
            ssx3_game_base::difftest::fakes::deleted_body,
            SET_TEXT_BY_ID
        ),
        (
            mem_set,
            P_MEM_SET,
            ee::s14::OVERRIDE_003E6448,
            ssx3_game_base::difftest::fakes::deleted_body,
            MEM_SET
        ),
        (
            build_name,
            P_BUILD_NAME,
            ee::s00::OVERRIDE_00116950,
            ssx3_game_base::difftest::fakes::deleted_body,
            BUILD_NAME
        ),
        (
            bonus_name,
            P_BONUS_NAME,
            ee::s00::OVERRIDE_00116E08,
            ssx3_game_base::difftest::fakes::deleted_body,
            BONUS_NAME
        ),
        (
            record_level,
            P_RECORD_LEVEL,
            ee::s01::OVERRIDE_001552B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            GET_RECORD_LEVEL
        ),
        (
            min_sec,
            P_MIN_SEC,
            ee::s05::OVERRIDE_0020A1A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            FORMAT_MIN_SEC
        ),
    );

    /// The machine both pages start from: a state with its screen, a one-node screen list, the
    /// widgets (zeroed text fields, the generic vtable), the interfaces and the name table.
    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> difftest::Rng {
        let mut rng = fakes::machine(c, seed, 0x6e35_0e00_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install();
        c.hooks.miss = fake_miss;
        c.pc = entry;
        for offset in (0..ZEROED).step_by(4) {
            c.bus.write32(BASE + offset, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(NULL_FINDS, (entry == 0x001f_5da0) as u32);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(SEED, seed);
        c.bus.write32(
            UNWIND_AT,
            if seed < 24 {
                u32::MAX
            } else {
                (seed * 7) % 160
            },
        );
        for entry_index in 0..GVT_BYTES / 8 {
            let delta = (rng.next_u32() % 9) * 4;
            c.bus.write16(GVT + 8 * entry_index, delta as u16);
            c.bus.write32(
                GVT + 8 * entry_index + 4,
                fakes::FAKE + 0x10 * (entry_index % 0x100),
            );
        }
        for k in 0..16 {
            c.bus.write32(widget(k) + VTABLE, GVT);
        }
        c.bus.write32(NODE + 4, NODE2);
        c.bus.write32(NODE2, NODE2);
        c.bus.write32(NODE2 + 4, NODE2);
        c.bus.write32(STATE + SCREEN, SCREEN_OBJ);
        for k in 0..8u32 {
            let name = format!("Track {k}");
            for (i, byte) in name.bytes().chain([0]).enumerate() {
                c.bus.write8(NAMES + 0x20 * k + i as u32, byte);
            }
        }
        c.g[A0][0] = wide(seed, STATE);
        rng
    }

    /// Free fixture words between the widgets and the allocation arena: the level names and the
    /// trick-name parts the highlights page reads through the image's pointer tables.
    const LEVEL_TEXT: u32 = BASE + 0x3000;
    const TRICK_PARTS: u32 = BASE + 0x3100;

    /// The image data the three row pages read, which the synthetic image does not hold: the
    /// widget names and the row-name and text formats (this fixture's own names; on hash words
    /// the old `sprintf` overruns its stack buffers), the highlight level-name and trick tables,
    /// the bonus table's trick words, and the trick-name part tables (`Trick_BuildName`'s
    /// pointers, `0x43cf40..0x43d3a0` and `gp - 0x2100`), each pointing at a one-letter part.
    fn page_data(c: &mut Cpu) {
        for (at, text) in [
            (FMT_INT, "%d"),
            (FMT_COUNT, "%d/%d"),
            (FMT_JAM, "%s Jam"),
            (FS_ARROW_UP, "fsArrowUp"),
            (FS_ARROW_DOWN, "fsArrowDown"),
            (FS_HEADER, "fsHeader"),
            (FS_FORMAT_PEAK, "fsPeak%d"),
            (FS_FORMAT_TRACK, "fsTrack%d"),
            (FS_FORMAT_POINTS, "fsPoints%d"),
            (FS_FORMAT_MEDAL, "fsMedal%d"),
            (RACE_ARROW_UP, "raceArrowUp"),
            (RACE_ARROW_DOWN, "raceArrowDown"),
            (RACE_HEADER, "raceHeader"),
            (RACE_FORMAT_PEAK, "racePeak%d"),
            (RACE_FORMAT_TRACK, "raceTrack%d"),
            (RACE_FORMAT_MEDAL, "raceMedal%d"),
            (RACE_FORMAT_TIME, "rTime%d"),
            (RACE_FORMAT_JAM, "%s Race"),
            (HL_ARROW_UP, "hlArrowUp"),
            (HL_ARROW_DOWN, "hlArrowDown"),
            (HL_FORMAT_SLOT, "hlSlt%d"),
            (HL_FORMAT_LEVEL_NAME, "%s%d"),
            (HL_FORMAT_ON, "hlOn%d"),
            (HL_FORMAT_OFF, "hlOff%d"),
            (HL_FORMAT_TRICK_SLOT, "hlTrk%d"),
            (HL_FORMAT_TRICK_TEXT, "[%s]"),
            (HL_FORMAT_REQ_SLOT, "hlReq%d"),
            (HL_LOCKED_TEXT_ID, "hlLocked"),
        ] {
            difftest::put_c_str(c, at, text);
        }
        for level in 0..8u32 {
            let name = LEVEL_TEXT + 0x10 * level;
            difftest::put_c_str(c, name, &format!("Level{level}"));
            c.bus.write32(HL_LEVEL_NAMES + 4 * level, name);
        }
        // Trick words with small ids; every third bonus entry names one of them (a hit).
        for step in 0..24u32 {
            c.bus.write32(HL_TRICKS + 4 * step, 1 + step % 7);
        }
        for entry in 0..BONUS_COUNT {
            let word = if entry % 3 == 0 {
                1 + entry % 7
            } else {
                0x100 + entry
            };
            c.bus.write32(BONUS_TABLE + BONUS_SIZE * entry, word);
        }
        for (k, letter) in ('a'..='p').enumerate() {
            difftest::put_c_str(c, TRICK_PARTS + 2 * k as u32, &letter.to_string());
        }
        let part = |k: u32| TRICK_PARTS + 2 * (k % 16);
        for (k, slot) in (0x0043_cf40..0x0043_d3a0u32).step_by(4).enumerate() {
            c.bus.write32(slot, part(k as u32));
        }
        for k in 0..2u32 {
            c.bus
                .write32(difftest::GAME_GP - 0x2100 + 4 * k, part(k + 5));
        }
    }

    /// What the old chain writes and the owned engine does not: the stack below the fixture's
    /// frame (the `sprintf` and text frames) and `vfprintf`'s own statics (the float digit
    /// buffer and the two buffered-write iov blocks).
    fn skips() -> [std::ops::Range<u32>; 2] {
        [
            difftest::SP - 0x4000..difftest::SP,
            0x0052_adf0..0x0052_afa0,
        ]
    }

    fn new_freestyle(c: &mut Cpu) {
        career_stats_show_freestyle_page_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Branch coverage (96 seeds): scroll -3, 0, 1, 2, 4, 7, 8, 11 (both arrows on and off, rows
    // whose index is negative, a multiple of four and not), row counts 0..14 on both sides of
    // the visible window, the medal mask random in every bit, a rider-less list (`LIST_FIRST`
    // answers zero on every fourth seed), a Hide/Show list walk that misses and finds, and
    // unwinds at calls 0..159 from seed 24 (inside producers and at every fake).
    #[test]
    fn show_freestyle_page_boundary() {
        fakes::boundary_mapped(
            new_freestyle,
            96,
            &|c, seed| {
                let mut rng = setup(c, seed, 0x001f_6490);
                page_data(c);
                let scroll = [0i32, 1, 2, 4, 7, 8, 11, -3, 0][(seed % 9) as usize];
                let rows = [0i32, 1, 5, 8, 12, 12, 3, 12, 14][((seed / 3 + seed) % 9) as usize];
                c.bus.write32(STATE + CS_FREESTYLE_ROW, scroll as u32);
                c.bus.write32(STATE + CS_FREESTYLE_ROWS, rows as u32);
                c.bus
                    .write32(STATE + CS_FREESTYLE_MEDALS, rng.next_u32() % 20);
                c.bus.write32(STATE + CS_FREESTYLE_MASK, rng.next_u32());
            },
            map_producers,
            &skips(),
        );
    }

    fn new_records(c: &mut Cpu) {
        career_stats_show_records_page_a(c);
    }

    // Branch coverage (96 seeds): the record block at an 8-aligned, a 4-aligned and a 2-aligned
    // address (both copy loops of the old body), every count field zero, one, small, negative
    // (-1 and 0x80000000), large; the `%d`, `%d sec.` and `%0.1f m.` rows each with a count above
    // and at or below zero (the dash texts), the favourite count above zero and not, `LIST_FIRST`
    // answering zero or a node, and unwinds from seed 24.
    #[test]
    fn show_records_page_boundary() {
        fakes::boundary_mapped(
            new_records,
            96,
            &|c, seed| {
                let mut rng = setup(c, seed, 0x001f_6890);
                for (at, text) in [
                    (FMT_INT, "%d"),
                    (FMT_METERS, "%0.1f m"),
                    (FMT_SEC, "%d sec."),
                    (FMT_BRACKET, "[%s]"),
                    (TEXT_DASH, "-"),
                    (TEXT_NO_EVENT, "- - -"),
                ] {
                    difftest::put_c_str(c, at, text);
                }
                c.bus.write32(0x0049_dba8, (1.0f32 / 60.0).to_bits());
                let block = RECORDS + [0, 4, 2][(seed % 3) as usize];
                for offset in (0..RECORD_BLOCK).step_by(4) {
                    let value = if offset & 4 == 0 {
                        [0, 1, 7, 0xffff_ffff, 123, 0x8000_0000, 59, 1000]
                            [(rng.next_u32() % 8) as usize]
                    } else {
                        rng.next_u32() % 8
                    };
                    // The block may start at a 2-aligned address: store bytes.
                    for (i, byte) in value.to_le_bytes().into_iter().enumerate() {
                        c.bus.write8(block + offset + i as u32, byte);
                    }
                }
            },
            map_producers,
            &skips(),
        );
    }

    fn new_highlights(c: &mut Cpu) {
        career_stats_show_highlights_page_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Branch coverage (96 seeds): scroll 0, 1, 2, 3, 5, 9, 14, 18, 20, 21 (the up arrow off and
    // on, the down arrow on up to 20 and off at 21), every level name of the table, the record
    // level answering 0..3 and -1 (a step done or not: checkmark/checkbox, the bonus trick name or
    // the locked text), widget lookups that miss (a quarter of the finds on the screen answer
    // zero: each of the three widgets skipped), bonus-table hits for the highlight trick words
    // and unwinds at calls 0..159 from seed 24. The scroll stays in range: an out-of-range row
    // would read arbitrary words as trick ids on both sides (not tested).
    #[test]
    fn show_highlights_page_boundary() {
        fakes::boundary_mapped(
            new_highlights,
            96,
            &|c, seed| {
                setup(c, seed, 0x001f_5da0);
                page_data(c);
                let scroll = [0i32, 1, 2, 3, 5, 9, 14, 18, 20, 21][(seed % 10) as usize];
                c.bus.write32(STATE + CS_HIGHLIGHT_ROW, scroll as u32);
            },
            map_producers,
            &skips(),
        );
    }

    fn new_race(c: &mut Cpu) {
        career_stats_show_race_page_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Branch coverage (96 seeds): scroll -2, 0, 1, 2, 3, 4, 5, 7 (both arrows on and off, rows
    // whose index is negative, a multiple of three and not), row counts 0..12 on both sides of
    // the visible window, the medal mask random in every bit, a Hide/Show list walk that misses
    // and finds, and unwinds at calls 0..159 from seed 24.
    #[test]
    fn show_race_page_boundary() {
        fakes::boundary_mapped(
            new_race,
            96,
            &|c, seed| {
                let mut rng = setup(c, seed, 0x001f_60e0);
                page_data(c);
                let scroll = [0i32, 1, 2, 3, 5, 7, -2, 0, 4][(seed % 9) as usize];
                let rows = [0i32, 1, 5, 8, 8, 12, 3, 7, 2][((seed / 3 + seed) % 9) as usize];
                c.bus.write32(STATE + CS_RACE_ROW, scroll as u32);
                c.bus.write32(STATE + CS_RACE_ROWS, rows as u32);
                c.bus.write32(STATE + CS_RACE_MEDALS, rng.next_u32() % 20);
                c.bus.write32(STATE + CS_RACE_MASK, rng.next_u32());
            },
            map_producers,
            &skips(),
        );
    }
}
