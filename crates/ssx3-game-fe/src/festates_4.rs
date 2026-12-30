//! n17 writer 4: the `cFEStateOptions` and `cFEStateOptionsController` families, the
//! `FEModule_RiderPreview` object, the reward gallery posters and cheat characters states, the
//! `OVScreenRacePre` screen and the in-race `HUD_*` drawing helpers.
//!
//! Persistent guest layouts (the state objects, the HUD elements, the widgets) keep their
//! addresses and field offsets and are reached through named offsets; every temporary is a Rust
//! local. Calls into code that is not typed here stay address bridges that prepare the registers
//! the old body had live (the inherited `a1`..`a3` of a first call, a forwarded `a0`, the widget a
//! vtable call was made on). Scratch below `sp` is lent only for the duration of one call that
//! reads it. Nothing here charges cycles, opens guest stack frames or services kernel objects.
//!
//! Entries that stay legacy, with the exact reason, are listed in
//! `target/gate/native/n17/festates_4/report.txt`.
//!
//! `TYPED` lists the adapters with a passing boundary test (the orchestrator installs them);
//! the test-only `CANDIDATES` lists every authored adapter.

use crate::abi;
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, RA, SP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::ui::read_texture_element;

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

/// `addu`: the low words added, sign-extended.
fn add32(a: u64, b: u32) -> u64 {
    sx((a as u32).wrapping_add(b))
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

/// `lw gp+offset`, sign-extended.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = (c.g[GP][0] as u32).wrapping_add(offset as u32);
    c.lw(address)
}

/// The address `gp + offset` (a word the game's global base addresses).
fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `sw gp+offset` of the low word.
fn gpw_store(c: &mut Cpu, offset: i32, value: u64) {
    let address = gp_at(c, offset);
    c.sw(address, value);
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

/// A float word at `base + field` (`lwc1`).
fn fl(c: &mut Cpu, base: u64, field: u32) -> FpuF32 {
    FpuF32(c.lw(at(base, field)) as u32)
}

/// A float word at `gp + offset`.
fn gp_fl(c: &mut Cpu, offset: i32) -> FpuF32 {
    let address = gp_at(c, offset);
    FpuF32(c.lw(address) as u32)
}

/// `swc1 value, base+field`.
fn fw(c: &mut Cpu, base: u64, field: u32, value: FpuF32) {
    c.sw(at(base, field), value.0 as u64);
}

/// `swc1` to an absolute address.
fn fw_at(c: &mut Cpu, address: u32, value: FpuF32) {
    c.sw(address, value.0 as u64);
}

/// A font's fields (`cFont`, typed).
fn font_base_scale(c: &mut Cpu, font: u64) -> [FpuF32; 2] {
    read_font(c, font as u32, |f| f.base_scale.map(FpuF32::from_f32))
}

/// The font's effective scale words.
fn font_scale_of(c: &mut Cpu, font: u64) -> [FpuF32; 2] {
    read_font(c, font as u32, |f| f.scale.map(FpuF32::from_f32))
}

/// The font's effective scale words, set.
fn set_font_scale(c: &mut Cpu, font: u64, v: [FpuF32; 2]) {
    with_font(c, font as u32, |f| f.scale = v.map(FpuF32::to_f32));
}

/// The font's line height word (`MaxCharHeight`).
fn font_lines(c: &mut Cpu, font: u64) -> i32 {
    read_font(c, font as u32, |f| f.max_char_height)
}

/// The font's colour (`a, r, g, b`), set.
fn set_font_color(c: &mut Cpu, font: u64, v: [FpuF32; 4]) {
    with_font(c, font as u32, |f| f.color = v.map(FpuF32::to_f32));
}

/// The font's shadow colour, set.
fn set_font_shadow_color(c: &mut Cpu, font: u64, v: [FpuF32; 4]) {
    with_font(c, font as u32, |f| f.shadow_color = v.map(FpuF32::to_f32));
}

/// The font's shadow offset, set.
fn set_font_shadow_offset(c: &mut Cpu, font: u64, v: [FpuF32; 2]) {
    with_font(c, font as u32, |f| f.shadow_offset = v.map(FpuF32::to_f32));
}

/// Eight bytes at `address` as `ldl`/`ldr` (an unaligned doubleword) read them.
fn load64(c: &mut Cpu, address: u32) -> u64 {
    let mut value = 0u64;
    for i in 0..8 {
        value |= c.lbu(address.wrapping_add(i)) << (8 * i);
    }
    value
}

/// Eight bytes at `address` as `sdl`/`sdr` (an unaligned doubleword) write them.
fn store64(c: &mut Cpu, address: u32, value: u64) {
    for i in 0..8 {
        c.sb(address.wrapping_add(i), value >> (8 * i));
    }
}

/// `StrHash(name)` then `UIScreen_FindObject(*(owner + SCREEN), hash)`: the screen is read after
/// the hash call, as the old bodies did.
fn find_named(c: &mut Cpu, owner: u64, name: u64) -> R<u64> {
    let hash = call(c, STR_HASH, &[name])?;
    let screen = rd(c, owner, SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

/// A leaf that leaves `v0` alone unless the body answers one.
macro_rules! option_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            $(let $arg = abi::arg64(c, $index);)*
            if let Some(value) = $native(c $(, $arg)*) {
                c.g[V0][0] = value;
            }
            abi::ret(c);
        }
    };
}

/// A leaf whose only effect is the constant it leaves in `v0`.
macro_rules! const_adapter {
    ($adapter:ident, $native:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            c.g[V0][0] = $native();
            abi::ret(c);
        }
    };
}

// ---------------------------------------------------------------------------------------------
// Addresses and layouts.

/// Object layout shared by the UI states, screens and widgets.
const VTABLE: u32 = 0x08;
/// The UI state's engine (`+0x10`) and screen (`+0x40`).
const ENGINE: u32 = 0x10;
const SCREEN: u32 = 0x40;

const STR_HASH: u32 = 0x0031_7670;
const OPERATOR_NEW: u32 = 0x0031_7d70;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const FIND_OBJECT: u32 = 0x0039_d860;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const UISTATE_CTOR: u32 = 0x0039_e2a0;
const UISTATE_CTOR_2: u32 = 0x0039_e318;
const UISTATE_DTOR: u32 = 0x0039_e390;
const UISTATE_ON_ACTIVATE: u32 = 0x0039_e4c0;
const UISTATE_UPDATE: u32 = 0x0039_e510;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// The UI state vtable the states leave behind when their destructor runs.
const UISTATE_VTABLE: u32 = la(0x0047_0000, -0x2f30);

// ---------------------------------------------------------------------------------------------
// cFEStateOptions and cFEStateOptionsController (festateoptions.cpp).

/// `cFEStateOptions` and controller field offsets.
mod opt {
    /// The widget style (`item + 0x18`), the state flags (`+0x1c`), the widget name hash
    /// (`item + 0x38`).
    pub const STYLE: u32 = 0x18;
    pub const FLAGS: u32 = 0x1c;
    pub const NAME_HASH: u32 = 0x38;
    /// The two vibration countdowns (`+0x48`, `+0x4c`), the pending-vibration bits and, on the
    /// options state, the popup (`+0x50`).
    pub const COUNT_0: u32 = 0x48;
    pub const COUNT_1: u32 = 0x4c;
    pub const POPUP: u32 = 0x50;
    /// gp-relative flag words: the reset popup state, and the controller-changed flag.
    pub const GP_POPUP_OPEN: i32 = -0x1c10;
    pub const GP_CHANGED: i32 = -0x1c14;
    pub const GP_FLAGS_OTHER: [i32; 4] = [-0x1c20, -0x1c1c, -0x1c14, -0x1c18];
    pub const GP_INPUT_BEGIN: i32 = 0x394;
}

const OPTIONS_VTABLE_2: u32 = la(0x0047_0000, -0x3840);
const OPTIONS_CONTROLLER_VTABLE: u32 = la(0x0047_0000, -0x3b80);
const OPTIONS_POPUP_VTABLE: u32 = la(0x0047_0000, -0x4c30);
const OPTIONS_POPUP_NAME: u32 = la(0x0046_0000, -0x2298);
const OPTIONS_APPLY_CHEAT: u32 = 0x0018_7d38;
const OPTIONS_OPEN_RESET_POPUP: u32 = 0x0018_8e58;
const OPTIONS_SET_VIBRATION: u32 = 0x0018_d108;
const OPTIONS_REFRESH_LIST_BOXES: u32 = 0x0018_cdc0;
const OPTIONS_SHOW_CONFIG_TEXT: u32 = 0x0018_cf50;
const SCREEN_FIND_ANIM: u32 = 0x0039_c778;
const SCREEN_LIST_GET: u32 = 0x0039_7870;
const WIDGET_SET_STRING_ID: u32 = 0x003a_1000;
const WIDGET_SET_COLOR: u32 = 0x0039_a568;
const LIST_BOX_GET_SELECTION: u32 = 0x0039_a738;
const ENGINE_LIST_PUSH: u32 = 0x0039_f290;
const ENGINE_LIST_ADD: u32 = 0x0039_f400;
const UISTATE_SHUTDOWN: u32 = 0x0039_e4a0;
const OPTIONS_POPUP_NEW: u32 = 0x001c_b030;
const OPTIONS_POPUP_INIT_A: u32 = 0x001c_b418;
const OPTIONS_POPUP_INIT_B: u32 = 0x001c_cf00;
const OPTIONS_POPUP_SET_CODE: u32 = 0x001c_e3c8;
const PLAYER_RESET_CONTROLS: u32 = 0x0014_5bd8;
const PLAYER_SET_VIBRATION: u32 = 0x0014_7528;
const PLAYER_GET_VIBRATION: u32 = 0x0014_74e8;
const PLAYER_SET_CONTROL_MAP: u32 = 0x0014_7658;
const PLAYER_GET_CONTROL_MAP: u32 = 0x0014_7618;

/// `cFEStateOptions_Init` (0x188800): creates and starts the screen, clears the two vibration
/// counters (`+0x48`, `+0x4c = 1`). Returns 1.
pub fn options_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = call(c, STR_HASH, &[la(0x0046_0000, -0x22d0) as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    wr(c, this, opt::COUNT_0, 0);
    wr(c, this, opt::COUNT_1, 1);
    Ok(1)
}
pub fn options_init_a(c: &mut Cpu) {
    adapt(c, options_init_a_entry)
}

fn options_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(options_init(c, this)?))
}

/// `cFEStateOptions_OnWidgetCreated` (0x188870): the widget's name hash selects its style word
/// (`item + 0x18`). Answers the style, or the last name hash when none matched.
pub fn options_on_widget_created(c: &mut Cpu, _this: u64, item: u64) -> R<u64> {
    const STYLES: [(i32, u32); 8] = [
        (0x14f8, 0x1c),
        (0x1500, 0x1d),
        (0x1508, 0x1f),
        (0x1510, 0x1e),
        (0x1518, 0x20),
        (0x1520, 0x24),
        (0x1528, 0x24),
        (0x1530, 0x22),
    ];
    let mut hash = 0;
    for (name, style) in STYLES {
        let field = rd(c, item, opt::NAME_HASH);
        hash = call(c, STR_HASH, &[la(0x004a_0000, name) as u64])?;
        if field == hash {
            wr(c, item, opt::STYLE, style as u64);
            return Ok(style as u64);
        }
    }
    Ok(hash)
}
pub fn options_on_widget_created_a(c: &mut Cpu) {
    adapt(c, options_on_widget_created_a_entry)
}

fn options_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(options_on_widget_created(c, this, item)?))
}

/// True when a reset popup is pending: the popup flag is clear and one of the other four words
/// is set.
fn options_reset_pending(c: &mut Cpu) -> bool {
    if gpw(c, opt::GP_POPUP_OPEN) != 0 {
        return false;
    }
    opt::GP_FLAGS_OTHER
        .into_iter()
        .any(|offset| gpw(c, offset) != 0)
}

/// The "set flag 0x80 and play the animation" block of the widget action: clears the popup flag
/// word, sets bit 7 of the state flags and plays the animation the screen finds for the hash of
/// `D_0045DC60`. Answers `0xffff` when the screen has no such animation, else the play answer.
fn options_set_flag_and_play(c: &mut Cpu, this: u64) -> R<u64> {
    let flags = rd(c, this, opt::FLAGS);
    gpw_store(c, opt::GP_POPUP_OPEN, 0);
    wr(c, this, opt::FLAGS, flags | 0x80);
    let name = call(c, STR_HASH, &[la(0x0046_0000, -0x23a0) as u64])?;
    let screen = rd(c, this, SCREEN);
    let animation = call(c, SCREEN_FIND_ANIM, &[screen, name])?;
    if animation == 0xffff {
        return Ok(0xffff);
    }
    let screen = rd(c, this, SCREEN);
    call(c, START_SCREEN, &[screen, animation & 0xffff, 1])
}

/// The widget action on event 5 (select): the first name opens the 0x444-byte popup, the second
/// either asks for the reset popup or plays the animation, every other widget goes to the
/// engine's first object (`engine + 0`, table at `+4`, slot 0x20) and a non-zero answer is
/// added to the engine's list.
fn options_action_select(c: &mut Cpu, this: u64, item: u64) -> R<u64> {
    let field = rd(c, item, opt::NAME_HASH);
    let hash = call(c, STR_HASH, &[la(0x004a_0000, 0x1520) as u64])?;
    if field == hash {
        let memory = call(
            c,
            OPERATOR_NEW,
            &[0x444, la(0x0046_0000, -0x2728) as u64, 0x100, 0],
        )?;
        let engine = rd(c, this, ENGINE);
        let character = c.lbu(at(this, 0x15));
        let popup = call(c, OPTIONS_POPUP_NEW, &[memory, engine, this, 0, character])?;
        wr(c, this, opt::POPUP, popup);
        let data = la(0x004a_0000, 0x1408) as u64;
        call(c, OPTIONS_POPUP_INIT_A, &[popup, data])?;
        let popup = rd(c, this, opt::POPUP);
        call(c, OPTIONS_POPUP_INIT_B, &[popup, data])?;
        let popup = rd(c, this, opt::POPUP);
        call(c, OPTIONS_POPUP_SET_CODE, &[popup, 0x4b, 1, 2])?;
        let engine = rd(c, this, ENGINE);
        let popup = rd(c, this, opt::POPUP);
        return call(c, ENGINE_LIST_PUSH, &[addi(engine, 0x18), popup]);
    }
    let field = rd(c, item, opt::NAME_HASH);
    let hash = call(c, STR_HASH, &[la(0x004a_0000, 0x1530) as u64])?;
    if field == hash {
        if options_reset_pending(c) {
            return call(c, OPTIONS_OPEN_RESET_POPUP, &[this]);
        }
        options_set_flag_and_play(c, this)?;
        if rd(c, this, opt::COUNT_0) == 0 {
            return Ok(0);
        }
        let engine = rd(c, this, ENGINE);
        let first = rd(c, engine, 0);
        if first != 0 {
            wr(c, first, 0xc, 0x18);
        }
    }
    let engine = rd(c, this, ENGINE);
    let object = rd(c, engine, 0);
    let style = rd(c, item, opt::STYLE);
    let answer = vcall(c, object, 4, 0x20, &[this, style, object])?;
    if answer == 0 {
        return Ok(0);
    }
    let engine = rd(c, this, ENGINE);
    call(c, ENGINE_LIST_ADD, &[addi(engine, 0x18), answer])
}

/// The widget action on event 13 (the cheat popup closed): applies the cheat code of the popup
/// and tells the owner (`engine + 0x14`, or the default object behind `gp + 0x2968`) 6 when the
/// code was accepted, else 4; the popup pointer is cleared.
fn options_action_cheat(c: &mut Cpu, this: u64) -> R<u64> {
    let popup = rd(c, this, opt::POPUP);
    let accepted = call(c, OPTIONS_APPLY_CHEAT, &[addi(popup, 0x74)])?;
    let engine = rd(c, this, ENGINE);
    let mut owner = rd(c, engine, 0x14);
    if owner == 0 {
        owner = sx(gp_at(c, 0x2968));
    }
    let mut answer = 1;
    if owner != 0 {
        let code = if accepted == 1 { 6 } else { 4 };
        answer = vcall(c, owner, 0, 0x10, &[code, owner])?;
    }
    wr(c, this, opt::POPUP, 0);
    Ok(answer)
}

/// `cFEStateOptions_OnWidgetAction` (0x188980): `(this, item, event)`; events 5 (select),
/// 6 (back) and 13 (cheat popup closed) are handled, the others answer 5 (below 7) or 13.
pub fn options_on_widget_action(c: &mut Cpu, this: u64, item: u64, event: u64) -> R<u64> {
    match event {
        6 => {
            if options_reset_pending(c) {
                return call(c, OPTIONS_OPEN_RESET_POPUP, &[this]);
            }
            options_set_flag_and_play(c, this)
        }
        5 => options_action_select(c, this, item),
        0xd => options_action_cheat(c, this),
        _ => Ok(if event < 7 { 5 } else { 0xd }),
    }
}
pub fn options_on_widget_action_a(c: &mut Cpu) {
    adapt(c, options_on_widget_action_a_entry)
}

fn options_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(options_on_widget_action(c, this, item, event)?))
}

/// `cFEStateOptions_OnInputBegin` (0x188c58): remembers the input's button byte (`input + 4`)
/// in the global word `gp + 0x394`. Answers 0.
pub fn options_on_input_begin(c: &mut Cpu, _this: u64, input: u64) -> u64 {
    let button = c.lbu(at(input, 4));
    gpw_store(c, opt::GP_INPUT_BEGIN, button);
    0
}
pub fn options_on_input_begin_a(c: &mut Cpu) {
    adapt(c, options_on_input_begin_a_entry)
}

fn options_on_input_begin_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(options_on_input_begin(c, this, input)))
}

/// The answer for a menu key on the save item: `0x101` once the second counter is running, 1
/// before.
fn options_menu_answer(c: &mut Cpu, this: u64) -> u64 {
    if rd(c, this, opt::COUNT_1) != 0 {
        0x101
    } else {
        1
    }
}

/// `cFEStateOptions_OnWidgetMenu` (0x188c68): `(this, menu, key, index)`; keys 8 and 9 answer
/// 0x100; keys 6 (on the widget named `D_004A1530`) and 7 answer by the second counter; the
/// rest 0x101.
pub fn options_on_widget_menu(c: &mut Cpu, this: u64, menu: u64, key: u64, index: u64) -> R<u64> {
    if (8..10).contains(&key) {
        return Ok(0x100);
    }
    if key == 6 {
        let item = call(c, SCREEN_LIST_GET, &[addi(menu, 0x74), index, key, index])?;
        let field = rd(c, item, opt::NAME_HASH);
        let hash = call(c, STR_HASH, &[la(0x004a_0000, 0x1530) as u64])?;
        if field == hash {
            return Ok(options_menu_answer(c, this));
        }
    }
    if key == 7 {
        return Ok(options_menu_answer(c, this));
    }
    Ok(0x101)
}
pub fn options_on_widget_menu_a(c: &mut Cpu) {
    adapt(c, options_on_widget_menu_a_entry)
}

fn options_on_widget_menu_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let menu = a.d(1);
    let key = a.d(2);
    let index = a.d(3);
    Ok(Out::raw(options_on_widget_menu(c, this, menu, key, index)?))
}

/// `cFEStateOptions_OnChildEvent` (0x188d08): event 0x15 sets a string id on the widget the
/// child's screen finds; event 0x16 (when the child's `+0xc` is `D_0045DD20`'s hash) records
/// which of the two vibration tests the child answered and tells this state through slot 0x98.
pub fn options_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> R<u64> {
    match event {
        0x15 => {
            let screen = rd(c, child, SCREEN);
            let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x22c0) as u64])?;
            let widget = call(c, FIND_OBJECT, &[screen, hash])?;
            if widget == 0 {
                return Ok(0);
            }
            let text = call(c, STR_HASH, &[la(0x0046_0000, -0x22b0) as u64])?;
            call(c, WIDGET_SET_STRING_ID, &[widget, text])
        }
        0x16 => {
            let field = rd(c, child, 0xc);
            let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x22e0) as u64])?;
            if field != hash {
                return Ok(hash);
            }
            let name = call(c, STR_HASH, &[la(0x004a_0000, 0x1530) as u64])?;
            let screen = rd(c, this, SCREEN);
            let widget = call(c, FIND_OBJECT, &[screen, name])?;
            let answer = vcall(c, child, 8, 0xb8, &[0])?;
            if widget == 0 {
                return Ok(1);
            }
            if answer != 0 {
                wr(c, this, opt::COUNT_1, 1);
                wr(c, this, opt::COUNT_0, 1);
                vcall(c, this, 8, 0x98, &[widget, 5])
            } else {
                wr(c, this, opt::COUNT_0, 0);
                wr(c, this, opt::COUNT_1, 1);
                vcall(c, this, 8, 0x98, &[widget, 6])
            }
        }
        _ => Ok(0x16),
    }
}
pub fn options_on_child_event_a(c: &mut Cpu) {
    adapt(c, options_on_child_event_a_entry)
}

fn options_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(options_on_child_event(c, this, child, event)?))
}

/// Allocates the 0x4c-byte popup state, constructs it on the engine, installs its vtable, clears
/// the byte at `+0x48` and pushes it on the engine's list (`engine + 0x18`). Answers the push.
fn options_push_popup(c: &mut Cpu, this: u64) -> R<u64> {
    let memory = call(
        c,
        OPERATOR_NEW,
        &[0x4c, OPTIONS_POPUP_NAME as u64, 0x100, 0],
    )?;
    let engine = rd(c, this, ENGINE);
    call(c, UISTATE_CTOR_2, &[memory, engine, this])?;
    let engine = rd(c, this, ENGINE);
    wr(c, memory, VTABLE, OPTIONS_POPUP_VTABLE as u64);
    c.sb(at(memory, 0x48), 0);
    call(c, ENGINE_LIST_PUSH, &[addi(engine, 0x18), memory])
}

/// `cFEStateOptions_OpenResetPopup` (0x188e58): pushes the popup, sets the popup flag word and
/// clears the other four, and the state's second counter. Answers 1.
pub fn options_open_reset_popup(c: &mut Cpu, this: u64) -> R<u64> {
    options_push_popup(c, this)?;
    gpw_store(c, -0x1c18, 0);
    gpw_store(c, opt::GP_POPUP_OPEN, 1);
    gpw_store(c, opt::GP_CHANGED, 0);
    gpw_store(c, -0x1c1c, 0);
    gpw_store(c, -0x1c20, 0);
    wr(c, this, opt::COUNT_1, 0);
    Ok(1)
}
pub fn options_open_reset_popup_a(c: &mut Cpu) {
    adapt(c, options_open_reset_popup_a_entry)
}

fn options_open_reset_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(options_open_reset_popup(c, this)?))
}

/// `cFEStateOptionsController_ctor` (0x18c658): the UI state base, the controller vtable, the
/// state number 0x1f, the pending bits and the changed flag cleared. Answers `this`.
pub fn options_controller_ctor(c: &mut Cpu, this: u64, owner: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, owner])?;
    wr(c, this, 0xc, 0x1f);
    wr(c, this, VTABLE, OPTIONS_CONTROLLER_VTABLE as u64);
    c.sb(at(this, opt::POPUP), 0);
    gpw_store(c, opt::GP_CHANGED, 0);
    Ok(this)
}
pub fn options_controller_ctor_a(c: &mut Cpu) {
    adapt(c, options_controller_ctor_a_entry)
}

fn options_controller_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let owner = a.d(1);
    Ok(Out::raw(options_controller_ctor(c, this, owner)?))
}

/// One of the controller's four slider widgets: the named widget gets the two colours.
fn options_init_widget(c: &mut Cpu, this: u64, name: u32, first: u32, second: u32) -> R<()> {
    let widget = find_named(c, this, name as u64)?;
    if widget != 0 {
        let hash = call(c, STR_HASH, &[first as u64])?;
        call(c, WIDGET_SET_COLOR, &[widget, hash, 0])?;
        let hash = call(c, STR_HASH, &[second as u64])?;
        call(c, WIDGET_SET_COLOR, &[widget, hash, 1])?;
    }
    Ok(())
}

/// `v = 0.0` in both float argument registers, as the vibration calls are prepared.
fn zero_float_args(c: &mut Cpu) {
    c.f[12] = 0;
    c.f[13] = 0;
}

/// `cFEStateOptionsController_Init` (0x18c6a0): creates and starts the screen, colours the four
/// widgets, resets both vibration motors and refreshes the list boxes.
pub fn options_controller_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = call(c, STR_HASH, &[la(0x0046_0000, -0x1f98) as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    wr(c, this, opt::COUNT_1, 0);
    wr(c, this, opt::COUNT_0, 0);
    options_init_widget(
        c,
        this,
        la(0x004a_0000, 0x1568),
        la(0x0046_0000, -0x20c0),
        la(0x0046_0000, -0x1fd8),
    )?;
    options_init_widget(
        c,
        this,
        la(0x004a_0000, 0x1570),
        la(0x0046_0000, -0x20c0),
        la(0x0046_0000, -0x1fd8),
    )?;
    options_init_widget(
        c,
        this,
        la(0x004a_0000, 0x15c8),
        la(0x0046_0000, -0x1f88),
        la(0x0046_0000, -0x1f70),
    )?;
    options_init_widget(
        c,
        this,
        la(0x004a_0000, 0x1578),
        la(0x0046_0000, -0x1f88),
        la(0x0046_0000, -0x1f70),
    )?;
    zero_float_args(c);
    call(c, OPTIONS_SET_VIBRATION, &[this, 0])?;
    zero_float_args(c);
    call(c, OPTIONS_SET_VIBRATION, &[this, 1])?;
    call(c, OPTIONS_REFRESH_LIST_BOXES, &[this])
}
pub fn options_controller_init_a(c: &mut Cpu) {
    adapt(c, options_controller_init_a_entry)
}

fn options_controller_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(options_controller_init(c, this)?))
}

/// `cFEStateOptionsController_Shutdown` (0x18c8b8): resets both motors, then the UI state's
/// shutdown. Answers its result.
pub fn options_controller_shutdown(c: &mut Cpu, this: u64) -> R<u64> {
    zero_float_args(c);
    call(c, OPTIONS_SET_VIBRATION, &[this, 0])?;
    zero_float_args(c);
    call(c, OPTIONS_SET_VIBRATION, &[this, 1])?;
    call(c, UISTATE_SHUTDOWN, &[this])
}
pub fn options_controller_shutdown_a(c: &mut Cpu) {
    adapt(c, options_controller_shutdown_a_entry)
}

fn options_controller_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(options_controller_shutdown(c, this)?))
}

/// `cFEStateOptionsController_OnChildEvent` (0x18c910): event 0x15 resets both motors; event
/// 0x16 (from the child with `D_0045DD20`'s hash) resets the controls when the child's slot-0xb8
/// query says yes, refreshes the list boxes and flags the change.
pub fn options_controller_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 1])?;
    if event == 0x15 {
        zero_float_args(c);
        call(c, OPTIONS_SET_VIBRATION, &[this, 0])?;
        zero_float_args(c);
        return call(c, OPTIONS_SET_VIBRATION, &[this, 1]);
    }
    if event != 0x16 {
        return Ok(0x16);
    }
    let field = rd(c, child, 0xc);
    let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x22e0) as u64])?;
    if field != hash {
        return Ok(hash);
    }
    let answer = vcall(c, child, 8, 0xb8, &[2])?;
    if answer == 0 {
        return Ok(0);
    }
    call(c, PLAYER_RESET_CONTROLS, &[interface])?;
    call(c, OPTIONS_REFRESH_LIST_BOXES, &[this])?;
    gpw_store(c, opt::GP_CHANGED, 1);
    Ok(1)
}
pub fn options_controller_on_child_event_a(c: &mut Cpu) {
    adapt(c, options_controller_on_child_event_a_entry)
}

fn options_controller_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(options_controller_on_child_event(
        c, this, child, event,
    )?))
}

/// `cFEStateOptionsController_OnWidgetAction` (0x18ca10): `(this, item, event)` with a zero
/// `item` doing nothing (`v0` untouched). Event 7 pushes the popup; event 6 asks the player
/// interface for its slot-8 query and the engine's first object through slot 0x28, adding a
/// non-zero answer to the engine's list; event 9 (a value changed) adjusts the vibration or
/// the control map of the widget named by the hash and flags the change. Other events answer 6
/// (below 8) or 9.
pub fn options_controller_on_widget_action(
    c: &mut Cpu,
    this: u64,
    item: u64,
    event: u64,
) -> R<Option<u64>> {
    if item == 0 {
        return Ok(None);
    }
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 1])?;
    match event {
        7 => options_push_popup(c, this).map(Some),
        6 => {
            vcall(c, interface, 0xc, 8, &[])?;
            let engine = rd(c, this, ENGINE);
            let object = rd(c, engine, 0);
            let style = rd(c, item, opt::STYLE);
            let answer = vcall(c, object, 4, 0x28, &[this, style, object])?;
            if answer == 0 {
                return Ok(Some(0));
            }
            let engine = rd(c, this, ENGINE);
            call(c, ENGINE_LIST_ADD, &[addi(engine, 0x18), answer]).map(Some)
        }
        9 => {
            options_value_changed(c, this, item, interface)?;
            gpw_store(c, opt::GP_CHANGED, 1);
            Ok(Some(1))
        }
        _ => Ok(Some(if event < 8 { 6 } else { 9 })),
    }
}
pub fn options_controller_on_widget_action_a(c: &mut Cpu) {
    adapt(c, options_controller_on_widget_action_a_entry)
}

fn options_controller_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    let event = a.d(2);
    Ok(options_controller_on_widget_action(c, this, item, event)?.map_or(Out::VOID, Out::raw))
}

/// A vibration widget changed: the list box's selection becomes the player's setting; when the
/// player interface reports the motor on, the motor is run at full strength for one second (the
/// pending bit `bit` is set), else it is shut off.
fn options_vibration_changed(
    c: &mut Cpu,
    this: u64,
    item: u64,
    interface: u64,
    motor: u64,
    counter: u32,
    bit: u64,
) -> R<()> {
    let selection = call(c, LIST_BOX_GET_SELECTION, &[item])?;
    call(
        c,
        PLAYER_SET_VIBRATION,
        &[interface, motor, (selection != 0) as u64],
    )?;
    let on = call(c, PLAYER_GET_VIBRATION, &[interface, motor])?;
    if on != 0 {
        c.f[12] = 0x4120_0000;
        c.f[13] = 0x4120_0000;
        call(c, OPTIONS_SET_VIBRATION, &[this, motor])?;
        let pending = c.lbu(at(this, opt::POPUP));
        let ticks = ssx3_game_base::tick::ticks_from_frames60(c, 60);
        wr(c, this, counter, u64::from(ticks));
        c.sb(at(this, opt::POPUP), pending | bit);
    } else {
        c.f[12] = 0;
        c.f[13] = 0;
        call(c, OPTIONS_SET_VIBRATION, &[this, motor])?;
    }
    Ok(())
}

/// A control-map widget changed: the list box's selection becomes the player's control map
/// `slot` and the config text is refreshed from the new selection.
fn options_control_map_changed(
    c: &mut Cpu,
    this: u64,
    item: u64,
    interface: u64,
    slot: u64,
) -> R<()> {
    let selection = call(c, LIST_BOX_GET_SELECTION, &[item])?;
    call(c, PLAYER_SET_CONTROL_MAP, &[interface, slot, selection])?;
    let selection = call(c, LIST_BOX_GET_SELECTION, &[item])?;
    call(
        c,
        OPTIONS_SHOW_CONFIG_TEXT,
        &[this, (selection == 0) as u64],
    )?;
    Ok(())
}

/// The value-changed event: the widget's name hash picks the vibration motors (names at
/// `D_004A1568`/`D_004A1570`) or the control maps (`D_004A15C8`/`D_004A1578`).
fn options_value_changed(c: &mut Cpu, this: u64, item: u64, interface: u64) -> R<()> {
    let field = rd(c, item, opt::NAME_HASH);
    let hash = call(c, STR_HASH, &[la(0x004a_0000, 0x1568) as u64])?;
    if field == hash {
        return options_vibration_changed(c, this, item, interface, 0, opt::COUNT_0, 1);
    }
    let field = rd(c, item, opt::NAME_HASH);
    let hash = call(c, STR_HASH, &[la(0x004a_0000, 0x1570) as u64])?;
    if field == hash {
        return options_vibration_changed(c, this, item, interface, 1, opt::COUNT_1, 2);
    }
    let field = rd(c, item, opt::NAME_HASH);
    let hash = call(c, STR_HASH, &[la(0x004a_0000, 0x15c8) as u64])?;
    if field == hash {
        return options_control_map_changed(c, this, item, interface, 0);
    }
    let field = rd(c, item, opt::NAME_HASH);
    let hash = call(c, STR_HASH, &[la(0x004a_0000, 0x1578) as u64])?;
    if field == hash {
        return options_control_map_changed(c, this, item, interface, 1);
    }
    Ok(())
}

/// `cFEStateOptionsController_OnWidgetNotify` (0x18cce0): `(this, child, event)`: event 5 maps
/// the child's kind byte (`+0x95`: 2 or 3) to a player slot and refreshes the config text from
/// that slot's control map (answer 0x101); event 6 answers 0; event 9 answers 0x100; other
/// events 0x101.
pub fn options_controller_on_widget_notify(
    c: &mut Cpu,
    this: u64,
    child: u64,
    event: u64,
) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 1])?;
    match event {
        6 => Ok(0),
        5 => {
            let slot = match c.lbu(at(child, 0x95)) {
                2 => 0,
                3 => 1,
                _ => return Ok(0x101),
            };
            let map = call(c, PLAYER_GET_CONTROL_MAP, &[interface, slot])?;
            call(c, OPTIONS_SHOW_CONFIG_TEXT, &[this, (map == 0) as u64])?;
            Ok(0x101)
        }
        9 => Ok(0x100),
        _ => Ok(0x101),
    }
}
pub fn options_controller_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, options_controller_on_widget_notify_a_entry)
}

fn options_controller_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(options_controller_on_widget_notify(
        c, this, child, event,
    )?))
}

/// `cFEStateOptionsController_v21` (0x18cdb0): 0x100 unless the argument is zero.
pub fn options_controller_v21(_c: &mut Cpu, _this: u64, _a1: u64, flag: u64) -> u64 {
    if flag == 0 { 0 } else { 0x100 }
}
pub fn options_controller_v21_a(c: &mut Cpu) {
    adapt(c, options_controller_v21_a_entry)
}

fn options_controller_v21_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let flag = a.d(2);
    Ok(Out::raw(options_controller_v21(c, this, a1, flag)))
}

/// `cFEStateOptionsController_ShowConfigText` (0x18cf50): shows or hides the four config text
/// widgets (the first and third by `flag`, the second and fourth by its inverse). Answers the
/// last widget call, or 0 when the last widget is missing.
pub fn options_controller_show_config_text(c: &mut Cpu, this: u64, flag: u64) -> R<u64> {
    let mut answer = 0;
    for step in 0..4 {
        let name = match step {
            0 => gpw(c, -0x1b34),
            1 => gpw(c, -0x1b30),
            2 => la(0x0046_0000, -0x1f60) as u64,
            _ => la(0x0046_0000, -0x1f50) as u64,
        };
        let hash = call(c, STR_HASH, &[name])?;
        let screen = rd(c, this, SCREEN);
        let widget = call(c, FIND_OBJECT, &[screen, hash])?;
        answer = widget;
        if widget != 0 {
            let value = if step & 1 == 0 { flag } else { flag ^ 1 };
            answer = vcall(c, widget, 8, 0x48, &[value, widget])?;
        }
    }
    Ok(answer)
}
pub fn options_controller_show_config_text_a(c: &mut Cpu) {
    adapt(c, options_controller_show_config_text_a_entry)
}

fn options_controller_show_config_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    Ok(Out::raw(options_controller_show_config_text(
        c, this, flag,
    )?))
}

/// The `UIListBox` words the owned list helpers read: the entry count (`+0x318`), the selected
/// index (`+0x319`) and the entries (`+0xa4` is the data word of entry 0, `0x14` apart).
pub(crate) mod list_box {
    pub const COUNT: u32 = 0x318;
    pub const SELECTED: u32 = 0x319;
    pub const ENTRY_DATA: u32 = 0xa4;
    pub const ENTRY_STRIDE: u32 = 0x14;
}

/// `UIListBox_FindItemByValue` (0x39a768) as an owned result: the index of the first entry whose
/// whole data word (sign-extended) equals `key`. The old body stored it through an out pointer;
/// the typed callers keep it in Rust. (The boundary oracle's old side runs the real routine and
/// drops its call from the comparison.)
pub(crate) fn list_box_find_value(c: &mut Cpu, list: u64, key: u64) -> Option<u8> {
    let count = c.lbu(at(list, list_box::COUNT));
    (0..count).find_map(|index| {
        let entry = at(
            list,
            list_box::ENTRY_DATA + index as u32 * list_box::ENTRY_STRIDE,
        );
        (c.lw(entry) == key).then_some(index as u8)
    })
}

/// `UIListBox_SetSelection` (0x39a7a8): the low byte of `index` becomes the selection when it
/// is below the entry count.
pub(crate) fn list_box_set_selection(c: &mut Cpu, list: u64, index: u64) {
    let index = index & 0xff;
    if index < c.lbu(at(list, list_box::COUNT)) {
        c.sb(at(list, list_box::SELECTED), index);
    }
}

/// Select the entry holding `key`. The old bodies handed the out byte of the lookup to the
/// selection call even when nothing matched (an unwritten stack byte); the typed code keeps the
/// selection then.
pub(crate) fn list_box_select_value(c: &mut Cpu, list: u64, key: u64) {
    if let Some(index) = list_box_find_value(c, list, key) {
        list_box_set_selection(c, list, index as u64);
    }
}

/// `cFEStateOptionsController_RefreshListBoxes` (0x18cdc0): sets each of the four list boxes'
/// current entry from the player interface: "1lb"/"2lb" the dual-shock flag of pad 0/1,
/// "3lb"/"4lb" the controller mapping of pad 0/1 (and the config text for pad 0's mapping).
/// Answers the last call's `v0` (the old body's result is whatever its last call left).
pub fn options_controller_refresh_list_boxes(c: &mut Cpu, this: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 1])?;
    let mut answer = interface;
    for (name, getter, pad) in [
        (la(0x004a_0000, 0x1568), PLAYER_GET_VIBRATION, 0),
        (la(0x004a_0000, 0x1570), PLAYER_GET_VIBRATION, 1),
        (la(0x004a_0000, 0x15c8), PLAYER_GET_CONTROL_MAP, 0),
        (la(0x004a_0000, 0x1578), PLAYER_GET_CONTROL_MAP, 1),
    ] {
        let list = find_named(c, this, name as u64)?;
        answer = list;
        if list == 0 {
            continue;
        }
        let key = call(c, getter, &[interface, pad])?;
        list_box_select_value(c, list, key);
        answer = key;
        if name == la(0x004a_0000, 0x15c8) {
            let mapping = call(c, PLAYER_GET_CONTROL_MAP, &[interface, 0])?;
            answer = call(c, OPTIONS_SHOW_CONFIG_TEXT, &[this, (mapping == 0) as u64])?;
        }
    }
    Ok(answer)
}
pub fn options_controller_refresh_list_boxes_a(c: &mut Cpu) {
    adapt(c, options_controller_refresh_list_boxes_a_entry)
}

fn options_controller_refresh_list_boxes_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(options_controller_refresh_list_boxes(c, this)?))
}

/// One vibration countdown of the controller's update: while the pending bit is set the counter
/// ticks down; at zero the bit is cleared and the motor shut off. Answers the `v0` the block
/// leaves: the decremented counter, or the shut-off call's answer.
fn options_vibration_tick(c: &mut Cpu, this: u64, counter: u32, bit: u64, motor: u64) -> R<u64> {
    let flags = c.lbu(at(this, opt::POPUP));
    let remaining = rd(c, this, counter);
    let next = addi(remaining, -1);
    if (remaining as i64) <= 0 {
        c.f[12] = 0;
        c.f[13] = 0;
        wr(c, this, counter, 0);
        c.sb(at(this, opt::POPUP), flags & !bit & 0xff);
        call(c, OPTIONS_SET_VIBRATION, &[this, motor])
    } else {
        wr(c, this, counter, next);
        Ok(next)
    }
}

/// `cFEStateOptionsController_Update` (0x18d058): the UI state's update, then the two vibration
/// countdowns.
pub fn options_controller_update(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_UPDATE, &[this, a1, a2, a3])?;
    let flags = c.lbu(at(this, opt::POPUP));
    if flags & 1 != 0 {
        options_vibration_tick(c, this, opt::COUNT_0, 1, 0)?;
    }
    let flags = c.lbu(at(this, opt::POPUP));
    if flags & 2 == 0 {
        return Ok(0);
    }
    options_vibration_tick(c, this, opt::COUNT_1, 2, 1)
}
pub fn options_controller_update_a(c: &mut Cpu) {
    adapt(c, options_controller_update_a_entry)
}

fn options_controller_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(options_controller_update(c, this, a1, a2, a3)?))
}

/// `cFEStateOptionsController_SetVibration` (0x18d108): `(this, motor, a2, a3, f12, f13)`; the
/// motor is the low byte of `motor`, sign-extended, and picks the controller object
/// `table[0x2eec + 4 * motor]` behind `gp - 0x850`. When the controller's slot-0x18 query answers
/// 2 (rumble capable) both actuators are driven through slot 0x20 (index 0 and 1) with
/// `max(max((duration * k - c) * f, (strength - lo) / d), 0)`; the strength is clamped at zero
/// first. Float arithmetic is the PS2 FPU's. Answers the last call's `v0`.
pub fn options_controller_set_vibration(
    c: &mut Cpu,
    motor: u64,
    a2: u64,
    a3: u64,
    strength: FpuF32,
    duration: FpuF32,
) -> R<u64> {
    let zero = FpuF32::ZERO;
    let scale = gp_fl(c, -0x59e8);
    let offset = gp_fl(c, -0x59e4);
    let shifted = sx((motor as u32) << 24);
    let index = sx((((motor as u32) << 24) as i32 >> 24) as u32);
    let strength_x = strength * scale - offset;
    let clamped = if zero.le(strength_x) {
        strength_x
    } else {
        zero
    };
    let duration_scale = gp_fl(c, -0x59e0);
    let duration_x = duration * duration_scale;
    let table = gpw(c, -0x850);
    let controller = if table == 0 {
        0
    } else {
        let address = (table as u32)
            .wrapping_add((index as u32) << 2)
            .wrapping_add(0x2eec);
        c.lw(address)
    };
    c.f[12] = strength_x.0;
    c.f[13] = duration.0;
    let kind = vcall(c, controller, 0, 0x18, &[shifted, a2, a3])?;
    if kind != 2 {
        return Ok(kind);
    }
    let two = FpuF32(0x4000_0000);
    let half = FpuF32(0x3f00_0000);
    let divisor = gp_fl(c, -0x59dc);
    let factor = gp_fl(c, -0x59d8);
    let low = (clamped - two).div(divisor);
    let drive = ((duration_x - half) * factor).max(low).max(zero);
    c.f[12] = drive.0;
    c.f[13] = duration.0;
    vcall(c, controller, 0, 0x20, &[0])?;
    let hundred = FpuF32(0x42c8_0000);
    let seventy = FpuF32(0x428c_0000);
    let divisor = gp_fl(c, -0x59d4);
    let factor = gp_fl(c, -0x59d0);
    let low = (clamped - hundred).div(divisor);
    let drive = ((duration_x - seventy) * factor).max(low).max(zero);
    c.f[12] = drive.0;
    c.f[13] = duration.0;
    vcall(c, controller, 0, 0x20, &[1])
}
pub fn options_controller_set_vibration_a(c: &mut Cpu) {
    adapt(c, options_controller_set_vibration_a_entry)
}

fn options_controller_set_vibration_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let motor = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    let strength = a.f(0);
    let duration = a.f(1);
    Ok(Out::raw(options_controller_set_vibration(
        c, motor, a2, a3, strength, duration,
    )?))
}

/// `cFEStateOptions_ctor_2` (0x1ddee8): the UI state base (`this, 0`) and the options vtable.
/// Answers `this`.
pub fn options_ctor_2(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0])?;
    wr(c, this, VTABLE, OPTIONS_VTABLE_2 as u64);
    Ok(this)
}
pub fn options_ctor_2_a(c: &mut Cpu) {
    adapt(c, options_ctor_2_a_entry)
}

fn options_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(options_ctor_2(c, this)?))
}

/// `cFEStateOptions_dtor` / `cFEStateOptionsController_dtor` (0x1ddf20, 0x1de0c0): the UI state
/// vtable, then the base destructor with the caller's own lanes.
pub fn options_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, UISTATE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, a1, a2, a3])
}
pub fn options_dtor_a(c: &mut Cpu) {
    adapt(c, options_dtor_a_entry)
}

fn options_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(options_dtor(c, this, a1, a2, a3)?))
}

pub fn options_controller_dtor_a(c: &mut Cpu) {
    adapt(c, options_controller_dtor_a_entry)
}

fn options_controller_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(options_dtor(c, this, a1, a2, a3)?))
}

/// `cFEStateOptionsController_ctor_2` (0x1de080): the UI state base (`this, 0`), the pending
/// bits cleared and the controller vtable. Answers `this`.
pub fn options_controller_ctor_2(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0])?;
    c.sb(at(this, opt::POPUP), 0);
    wr(c, this, VTABLE, OPTIONS_CONTROLLER_VTABLE as u64);
    Ok(this)
}
pub fn options_controller_ctor_2_a(c: &mut Cpu) {
    adapt(c, options_controller_ctor_2_a_entry)
}

fn options_controller_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(options_controller_ctor_2(c, this)?))
}

/// `jr ra; nop`: `cFEStateOptionsController_OnDeactivate` leaves everything alone.
pub fn options_controller_on_deactivate_a(c: &mut Cpu) {
    abi::ret(c);
}

// ---------------------------------------------------------------------------------------------
// FEModule_RiderPreview (festatecharequipdetail.cpp).

/// `FEModule_RiderPreview` field offsets.
mod rp {
    pub const CHAR_ID: u32 = 0x00;
    pub const PROFILE: u32 = 0x04;
    /// The 256 texture slots (`{ int id; char flag; }`, 12 bytes each) from `+0x1c`.
    pub const SLOTS: u32 = 0x1c;
    pub const SLOT_SIZE: u32 = 0xc;
    pub const SLOT_COUNT: u32 = 256;
    pub const NUM_TEXTURES: u32 = 0xc1c;
    pub const NEW_CHAR: u32 = 0xc24;
    pub const NEW_LOAD_ALL: u32 = 0xc28;
    pub const DRAW_LAYER: u32 = 0xc2c;
    pub const POSE: u32 = 0xc30;
    pub const BOARD_POSE: u32 = 0xc50;
    pub const SELECTED: u32 = 0xc70;
    pub const SAFE_RENDER: u32 = 0xcd4;
    /// The two request words: `+0xcc4` (set-visible request) and `+0xcc8` (visible).
    pub const SET_VISIBLE: u32 = 0xcc4;
    pub const VISIBLE: u32 = 0xcc8;
    pub const COMPILED_MODEL: u32 = 0xcc0;
    pub const DONE_MODELS: u32 = 0xcb4;
    pub const DONE_TEXTURES: u32 = 0xcb8;
    pub const DONE_PARTS: u32 = 0xcbc;
}

/// `tPose_Identity`, two quadwords (`D_004FF230`).
const POSE_IDENTITY: u32 = la(0x0050_0000, -0xdd0);
const RIDER_PREVIEW_UNLOAD: u32 = 0x0019_eba0;
/// The global the texture-release interface hangs off (`D_004A289C`, at `gp - 0x854`).
const GP_TEXTURE_OWNER: i32 = -0x854;

/// `FEModule_RiderPreviewCtor` (0x19e3d0): the character and profile ids -1, every texture slot
/// `{-1, 0}`, the poses the identity, the selection and the load/visibility state cleared.
/// Answers `this`.
pub fn rider_preview_ctor(c: &mut Cpu, this: u64) -> u64 {
    wr(c, this, rp::PROFILE, u64::MAX);
    wr(c, this, rp::CHAR_ID, u64::MAX);
    wr(c, this, rp::SELECTED, 0);
    wr(c, this, rp::SELECTED + 4, 0);
    for field in [0x8, 0xc, 0x10, 0x14, 0x18] {
        wr(c, this, field, 0);
    }
    for slot in 0..rp::SLOT_COUNT {
        let base = at(this, rp::SLOTS + rp::SLOT_SIZE * slot);
        c.sb(base.wrapping_add(4), 0);
        c.sw(base, u64::MAX);
    }
    wr(c, this, rp::NUM_TEXTURES, 0);
    wr(c, this, rp::DRAW_LAYER, u64::MAX);
    wr(c, this, 0xc20, 0);
    wr(c, this, rp::NEW_CHAR, u64::MAX);
    wr(c, this, rp::NEW_LOAD_ALL, 0);
    wr(c, this, 0xccc, 0);
    for destination in [rp::POSE, rp::BOARD_POSE] {
        let low = c.bus.read128(POSE_IDENTITY);
        c.bus.write128(at(this, destination), low);
        let high = c.bus.read128(POSE_IDENTITY + 0x10);
        c.bus.write128(at(this, destination + 0x10), high);
        if destination == rp::BOARD_POSE {
            wr(c, this, rp::SAFE_RENDER, u64::MAX);
        }
    }
    for field in [
        0xc78,
        rp::SET_VISIBLE,
        rp::VISIBLE,
        rp::DONE_MODELS,
        rp::DONE_TEXTURES,
        rp::DONE_PARTS,
        rp::COMPILED_MODEL,
    ] {
        wr(c, this, field, 0);
    }
    this
}
pub fn rider_preview_ctor_a(c: &mut Cpu) {
    adapt(c, rider_preview_ctor_a_entry)
}

fn rider_preview_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_ctor(c, this)))
}

/// `FEModule_RiderPreviewDtor` (0x19e498): unloads the preview, releases every texture slot
/// that holds an id (slot 0x190 of the table behind `owner + 0x10d8`, `owner` the global at
/// `gp - 0x854`) and clears it, then deletes `this` when bit 0 of `flags` is set. Answers the
/// delete's result (0 when it is not called).
pub fn rider_preview_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, RIDER_PREVIEW_UNLOAD, &[this, flags, a2, a3])?;
    for slot in 0..rp::SLOT_COUNT {
        let base = addi(this, (rp::SLOTS + rp::SLOT_SIZE * slot) as i32);
        let id = rd(c, base, 0);
        let owner = gpw(c, GP_TEXTURE_OWNER);
        if (id as i64) >= 0 {
            vcall(c, owner, 0x10d8, 0x190, &[id, owner])?;
        }
        wr(c, base, 0, u64::MAX);
        c.sb(at(base, 4), 0);
    }
    if flags & 1 == 0 {
        return Ok(0);
    }
    call(c, OPERATOR_DELETE, &[this])
}
pub fn rider_preview_dtor_a(c: &mut Cpu) {
    adapt(c, rider_preview_dtor_a_entry)
}

fn rider_preview_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(rider_preview_dtor(c, this, flags, a2, a3)?))
}

/// `FEModule_RiderPreviewSetVisible` (0x19e538): a zero flag clears both request words; else
/// `+0xcc8` is set when the model, textures and parts are all loaded and the safe-render count
/// is negative, `+0xcc4` otherwise. `v0` is 1 when a flag is requested and untouched when it is
/// cleared.
pub fn rider_preview_set_visible(c: &mut Cpu, this: u64, flag: u64) -> Option<u64> {
    if flag == 0 {
        wr(c, this, rp::SET_VISIBLE, 0);
        wr(c, this, rp::VISIBLE, 0);
        return None;
    }
    let loaded = rd(c, this, rp::COMPILED_MODEL) != 0
        && rd(c, this, rp::DONE_TEXTURES) != 0
        && rd(c, this, rp::DONE_MODELS) != 0
        && (rd(c, this, rp::SAFE_RENDER) as i64) < 0;
    if loaded {
        wr(c, this, rp::VISIBLE, 1);
    } else {
        wr(c, this, rp::SET_VISIBLE, 1);
    }
    Some(1)
}
option_adapter!(
    rider_preview_set_visible_a,
    rider_preview_set_visible,
    this = 0,
    flag = 1
);

/// `FEModule_RiderPreviewRequestChar` (0x19e588): `(this, item, flag, a3)`: records the request;
/// when it repeats the current item (and the load-all word `+0x10` agrees with the flag) and the
/// item is a character below 10 whose textures and models are loaded, the request words are
/// settled (`+0xcd4` cleared to -1, `+0xcc8` set when either request word was, `+0xcc4`
/// cleared); otherwise, when no timer is armed (`+0xcd4` negative), it is armed from the
/// owner's slot-0x390 clock plus four and the request words move (`+0xcc4 = +0xcc8`,
/// `+0xcc8 = 0`). Answers the `v0` the old code leaves.
pub fn rider_preview_request_char(c: &mut Cpu, this: u64, item: u64, flag: u64, a3: u64) -> R<u64> {
    wr(c, this, rp::NEW_CHAR, item);
    let current = rd(c, this, rp::CHAR_ID);
    wr(c, this, rp::NEW_LOAD_ALL, flag);
    let load_all = rd(c, this, 0x10);
    if current == item && (load_all != 0 || flag == 0) {
        let current = rd(c, this, rp::CHAR_ID);
        let ready = current < 10
            && rd(c, this, rp::DONE_TEXTURES) != 0
            && rd(c, this, rp::DONE_MODELS) != 0;
        if !ready {
            return Ok(u64::MAX);
        }
        let visible = rd(c, this, rp::VISIBLE);
        wr(c, this, rp::SAFE_RENDER, u64::MAX);
        let mut answer = u64::MAX;
        let mut settled = true;
        if visible == 0 {
            answer = rd(c, this, rp::SET_VISIBLE);
            settled = answer != 0;
        }
        wr(c, this, rp::VISIBLE, settled as u64);
        wr(c, this, rp::SET_VISIBLE, 0);
        return Ok(answer);
    }
    let timer = rd(c, this, rp::SAFE_RENDER);
    if (timer as i64) >= 0 {
        return Ok(timer);
    }
    let owner = gpw(c, GP_TEXTURE_OWNER);
    let clock = vcall(c, owner, 0x10d8, 0x390, &[owner, flag, a3])?;
    let visible = rd(c, this, rp::VISIBLE);
    let armed = addi(clock, 4);
    wr(c, this, rp::SAFE_RENDER, armed);
    wr(c, this, rp::SET_VISIBLE, visible);
    wr(c, this, rp::VISIBLE, 0);
    Ok(armed)
}
pub fn rider_preview_request_char_a(c: &mut Cpu) {
    adapt(c, rider_preview_request_char_a_entry)
}

fn rider_preview_request_char_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    let flag = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(rider_preview_request_char(
        c, this, item, flag, a3,
    )?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateRewardGalleryPosters and cFEStateRewardGalleryCheatChars (festaterewards.cpp).

/// `cFEStateRewardGallery_ctor` (the shared base, `(this, a1, character, a3, kind)`).
const GALLERY_CTOR: u32 = 0x001c_eea0;
const GALLERY_FIND_TEXTURE_BY_NAME: u32 = 0x001c_fdd0;
const STRNCPY: u32 = 0x0041_6ce0;
const POSTERS_VTABLE: u32 = la(0x0047_0000, -0x5db8);
const CHEAT_CHARS_VTABLE: u32 = la(0x0047_0000, -0x6538);
const POSTERS_ICON_PATH: u32 = la(0x0046_0000, 0x7070);
const POSTERS_COUNT: u32 = 0x0015_72b0;
const CHEAT_CHARS_COUNT: u32 = 0x0015_7370;
const ITEM_TABLE: u32 = 0x0015_a478;
const STRING_SET_NAME: u32 = 0x0039_8380;

/// `char` sign extension of the low byte (`sll 24; sra 24`).
fn sign_byte(value: u64) -> u64 {
    sx((((value as u32) << 24) as i32 >> 24) as u32)
}

/// Zeroes the item slot words `this + 0xa28 ..= this + last` from the top down.
fn clear_item_slots(c: &mut Cpu, this: u64, last: u32) {
    let mut address = last;
    while address >= 0xa28 {
        wr(c, this, address, 0);
        address -= 4;
    }
}

/// The gallery constructors: the base constructor with the character sign-extended from its
/// byte and the item kind, then the state's own words.
fn gallery_ctor(c: &mut Cpu, this: u64, a1: u64, character: u64, a3: u64, kind: u64) -> R<u64> {
    call(c, GALLERY_CTOR, &[this, a1, sign_byte(character), a3, kind])?;
    Ok(this)
}

/// `cFEStateRewardGalleryPosters_ctor` (0x1d1128): `(this, a1, character, a3)`; the base
/// constructor with kind 3, the item count and base pointer cleared, the posters vtable and the
/// 43 item slots (`+0xa28 ..= +0xad0`) zeroed. Answers `this`.
pub fn reward_gallery_posters_ctor(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    character: u64,
    a3: u64,
) -> R<u64> {
    gallery_ctor(c, this, a1, character, a3, 3)?;
    wr(c, this, 0x68, 0);
    wr(c, this, 0xa24, 0);
    wr(c, this, VTABLE, POSTERS_VTABLE as u64);
    clear_item_slots(c, this, 0xad0);
    Ok(this)
}
pub fn reward_gallery_posters_ctor_a(c: &mut Cpu) {
    adapt(c, reward_gallery_posters_ctor_a_entry)
}

fn reward_gallery_posters_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let character = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(reward_gallery_posters_ctor(
        c, this, a1, character, a3,
    )?))
}

/// `cFEStateRewardGalleryPosters_GetIconPath` (0x1d1198): the icon path string.
pub fn reward_gallery_posters_get_icon_path() -> u64 {
    POSTERS_ICON_PATH as u64
}
const_adapter!(
    reward_gallery_posters_get_icon_path_a,
    reward_gallery_posters_get_icon_path
);

/// `cFEStateRewardGalleryPosters_v26` (0x1d11a8): `(this, index)`: copies the four characters of
/// the item's name (`item + 8`) into a five-byte scratch string, terminates it and looks the
/// texture up by that name. Answers the lookup.
pub fn reward_gallery_posters_v26(c: &mut Cpu, this: u64, index: u64) -> R<u64> {
    let slot = addi(this, ((index as u32) << 2) as i32);
    let item = rd(c, slot, 0xa28);
    let source = rd(c, item, 8);
    lend(c, 0x10, |c, name| -> R<_> {
        call(c, STRNCPY, &[name as u64, source, 4])?;
        c.sb(name.wrapping_add(4), 0);
        call(c, GALLERY_FIND_TEXTURE_BY_NAME, &[this, name as u64])
    })
}
pub fn reward_gallery_posters_v26_a(c: &mut Cpu) {
    adapt(c, reward_gallery_posters_v26_a_entry)
}

fn reward_gallery_posters_v26_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(reward_gallery_posters_v26(c, this, index)?))
}

/// The button initialisation of both galleries: the interface's item count, the item table's
/// base (`table + off`), then one slot per item: `slot[k] = base + 16 * i`.
fn gallery_init_buttons(c: &mut Cpu, this: u64, count_fn: u32, base_field: u32) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 0xd])?;
    let count = call(c, count_fn, &[interface])?;
    wr(c, this, 0x68, 0);
    let table = call(c, ITEM_TABLE, &[])?;
    let base = rd(c, table, base_field);
    wr(c, this, 0xa24, base);
    let mut answer = table;
    if (count as i64) > 0 {
        let slots = addi(this, 0xa28);
        let mut index = 0u64;
        loop {
            let used = rd(c, this, 0x68);
            let base = rd(c, this, 0xa24);
            index = addi(index, 1);
            let value = add32(base, (index as u32).wrapping_sub(1) << 4);
            answer = add32(slots, (used as u32) << 2);
            c.sw(answer as u32, value);
            wr(c, this, 0x68, addi(used, 1));
            if (index as i64) >= (count as i64) {
                break;
            }
        }
    }
    Ok(answer)
}

/// `cFEStateRewardGalleryPosters_InitButtons` (0x1d11f8).
pub fn reward_gallery_posters_init_buttons(c: &mut Cpu, this: u64) -> R<u64> {
    gallery_init_buttons(c, this, POSTERS_COUNT, 0x14)
}
pub fn reward_gallery_posters_init_buttons_a(c: &mut Cpu) {
    adapt(c, reward_gallery_posters_init_buttons_a_entry)
}

fn reward_gallery_posters_init_buttons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(reward_gallery_posters_init_buttons(c, this)?))
}

/// `cFEStateRewardGalleryPosters_ClearItemFlags` (0x1d1290): clears the count, the base pointer
/// and the 43 item slots. Answers `this + 0xa24` (what the old loop leaves).
pub fn reward_gallery_posters_clear_item_flags(c: &mut Cpu, this: u64) -> u64 {
    wr(c, this, 0x68, 0);
    wr(c, this, 0xa24, 0);
    clear_item_slots(c, this, 0xad0);
    addi(this, 0xa24)
}
pub fn reward_gallery_posters_clear_item_flags_a(c: &mut Cpu) {
    adapt(c, reward_gallery_posters_clear_item_flags_a_entry)
}

fn reward_gallery_posters_clear_item_flags_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(reward_gallery_posters_clear_item_flags(c, this)))
}

/// `cFEStateRewardGalleryCheatChars_ctor` (0x1d1928): the base constructor with kind 8, the
/// base pointer cleared, the cheat-characters vtable and the 28 item slots (`+0xa28 ..= +0xa94`)
/// zeroed. Answers `this`.
pub fn reward_gallery_cheat_chars_ctor(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    character: u64,
    a3: u64,
) -> R<u64> {
    gallery_ctor(c, this, a1, character, a3, 8)?;
    wr(c, this, 0xa24, 0);
    wr(c, this, VTABLE, CHEAT_CHARS_VTABLE as u64);
    clear_item_slots(c, this, 0xa94);
    Ok(this)
}
pub fn reward_gallery_cheat_chars_ctor_a(c: &mut Cpu) {
    adapt(c, reward_gallery_cheat_chars_ctor_a_entry)
}

fn reward_gallery_cheat_chars_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let character = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(reward_gallery_cheat_chars_ctor(
        c, this, a1, character, a3,
    )?))
}

/// `cFEStateRewardGalleryCheatChars_InitButtons` (0x1d1990).
pub fn reward_gallery_cheat_chars_init_buttons(c: &mut Cpu, this: u64) -> R<u64> {
    gallery_init_buttons(c, this, CHEAT_CHARS_COUNT, 0x28)
}
pub fn reward_gallery_cheat_chars_init_buttons_a(c: &mut Cpu) {
    adapt(c, reward_gallery_cheat_chars_init_buttons_a_entry)
}

fn reward_gallery_cheat_chars_init_buttons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(reward_gallery_cheat_chars_init_buttons(c, this)?))
}

/// `cFEStateRewardGalleryCheatChars_ClearItemFlags` (0x1d1a28): clears the count, the base
/// pointer and the 28 item slots. Answers `this + 0xa24`.
pub fn reward_gallery_cheat_chars_clear_item_flags(c: &mut Cpu, this: u64) -> u64 {
    wr(c, this, 0x68, 0);
    wr(c, this, 0xa24, 0);
    clear_item_slots(c, this, 0xa94);
    addi(this, 0xa24)
}
pub fn reward_gallery_cheat_chars_clear_item_flags_a(c: &mut Cpu) {
    adapt(c, reward_gallery_cheat_chars_clear_item_flags_a_entry)
}

fn reward_gallery_cheat_chars_clear_item_flags_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(reward_gallery_cheat_chars_clear_item_flags(
        c, this,
    )))
}

/// `cFEStateRewardGalleryCheatChars_v27` (0x1d1a60): `(this, index)`: sets the name hash of the
/// item's `+4` string on the engine's name widget (`engine + 0x58`). Answers the setter.
pub fn reward_gallery_cheat_chars_v27(c: &mut Cpu, this: u64, index: u64) -> R<u64> {
    let slot = addi(this, ((index as u32) << 2) as i32);
    let engine = rd(c, this, ENGINE);
    let item = rd(c, slot, 0xa28);
    let name = rd(c, item, 4);
    let hash = call(c, STR_HASH, &[name])?;
    call(c, STRING_SET_NAME, &[addi(engine, 0x58), hash])
}
pub fn reward_gallery_cheat_chars_v27_a(c: &mut Cpu) {
    adapt(c, reward_gallery_cheat_chars_v27_a_entry)
}

fn reward_gallery_cheat_chars_v27_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(reward_gallery_cheat_chars_v27(c, this, index)?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenRacePre (ovstatepause.cpp).

const OV_RACE_PRE_VTABLE: u32 = la(0x0047_0000, 0x4e08);
const OV_RACE_PRE_VTABLE_2: u32 = la(0x0047_0000, 0x2850);
const OV_RACE_PRE_TITLE: u32 = la(0x004a_0000, 0x2088);
const OV_RACE_PRE_FORMAT: u32 = la(0x004a_0000, 0x2170);
const OV_RACE_PRE_OPTIONS: u32 = la(0x0047_0000, -0x1b18);
const OV_SET_STRING: u32 = 0x0020_a6f0;
const OV_FINISH: u32 = 0x0020_e900;
const RACE_INTERFACE_RANK_NAME: u32 = 0x0014_6e98;
const SPRINTF: u32 = 0x0041_7828;
/// The race-mode byte (`D_00535C11`) and the global race object (`gp - 0x204`).
const RACE_MODE_BYTE: u32 = la(0x0053_0000, 0x5c11);
const GP_RACE_OBJECT: i32 = -0x204;
const GP_RACE_STARTED: i32 = -0x9f4;

/// `OVScreenRacePre_dtor` (0x221df0): the race-pre vtable, then the UI state's destructor with
/// the caller's own lanes.
pub fn ov_screen_race_pre_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, OV_RACE_PRE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, a1, a2, a3])
}
pub fn ov_screen_race_pre_dtor_a(c: &mut Cpu) {
    adapt(c, ov_screen_race_pre_dtor_a_entry)
}

fn ov_screen_race_pre_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_screen_race_pre_dtor(c, this, a1, a2, a3)?))
}

/// `OVScreenRacePre_ctor` (0x221e18): `(this, a1, a2)`; the UI state base, the screen's second
/// word (`+0x98`), the counters cleared and the title halfword (`D_004A2088`) copied to
/// `+0x58`. Answers `this`.
pub fn ov_screen_race_pre_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1])?;
    wr(c, this, 0x98, a2);
    wr(c, this, 0x48, 0);
    wr(c, this, 0x4c, 0);
    wr(c, this, 0x54, 0);
    let title = c.lhu(OV_RACE_PRE_TITLE);
    wr(c, this, VTABLE, OV_RACE_PRE_VTABLE_2 as u64);
    c.sh(at(this, 0x58), title);
    Ok(this)
}
pub fn ov_screen_race_pre_ctor_a(c: &mut Cpu) {
    adapt(c, ov_screen_race_pre_ctor_a_entry)
}

fn ov_screen_race_pre_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(ov_screen_race_pre_ctor(c, this, a1, a2)?))
}

/// `OVScreenRacePre_OnActivate` (0x1fbbd8): the UI state's activation, then the rank string of
/// player 0 (and of player 1 in the two-player mode) is formatted into a 0x20-byte scratch and
/// handed to the screen's string setter; the race object's timer (`+0x64`) is armed with 0x4b0.
/// Answers 0x4b0.
pub fn ov_screen_race_pre_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_ON_ACTIVATE, &[this, a1, a2, a3])?;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 1])?;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 0])?;
    lend(c, 0x20, |c, text| -> R<_> {
        let rank = call(c, RACE_INTERFACE_RANK_NAME, &[interface, 0])?;
        call(
            c,
            SPRINTF,
            &[text as u64, OV_RACE_PRE_FORMAT as u64, addi(rank, 1)],
        )?;
        call(
            c,
            OV_SET_STRING,
            &[this, text as u64, OV_RACE_PRE_OPTIONS as u64],
        )?;
        if c.lb(RACE_MODE_BYTE) == 2 {
            let rank = call(c, RACE_INTERFACE_RANK_NAME, &[interface, 1])?;
            call(
                c,
                SPRINTF,
                &[text as u64, OV_RACE_PRE_FORMAT as u64, addi(rank, 1)],
            )?;
            call(
                c,
                OV_SET_STRING,
                &[this, text as u64, OV_RACE_PRE_OPTIONS as u64],
            )?;
        }
        Ok(())
    })?;
    let race = gpw(c, GP_RACE_OBJECT);
    if race != 0 {
        wr(c, race, 0x64, 0x4b0);
    }
    Ok(0x4b0)
}
pub fn ov_screen_race_pre_on_activate_a(c: &mut Cpu) {
    adapt(c, ov_screen_race_pre_on_activate_a_entry)
}

fn ov_screen_race_pre_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_screen_race_pre_on_activate(
        c, this, a1, a2, a3,
    )?))
}

/// `OVScreenRacePre_OnDeactivate` (0x1fbcc8): marks the race object's timer (`+0x64`) idle
/// (-1) when the race object exists. Answers -1.
pub fn ov_screen_race_pre_on_deactivate(c: &mut Cpu) -> u64 {
    let race = gpw(c, GP_RACE_OBJECT);
    if race != 0 {
        wr(c, race, 0x64, u64::MAX);
    }
    u64::MAX
}
pub fn ov_screen_race_pre_on_deactivate_a(c: &mut Cpu) {
    adapt(c, ov_screen_race_pre_on_deactivate_a_entry)
}

fn ov_screen_race_pre_on_deactivate_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(ov_screen_race_pre_on_deactivate(c)))
}

/// `OVScreenRacePre_Update` (0x1fbce0): the finish check, then, when the race object's timer
/// (`+0x64`) is zero, it is set to -1 and the started flag (`gp - 0x9f4`) raised. Answers the
/// finish check's result when there is no race object, else -1.
pub fn ov_screen_race_pre_update(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let answer = call(c, OV_FINISH, &[this, a1, a2, a3])?;
    let race = gpw(c, GP_RACE_OBJECT);
    if race == 0 {
        return Ok(answer);
    }
    if rd(c, race, 0x64) == 0 {
        wr(c, race, 0x64, u64::MAX);
        gpw_store(c, GP_RACE_STARTED, 1);
    }
    Ok(u64::MAX)
}
pub fn ov_screen_race_pre_update_a(c: &mut Cpu) {
    adapt(c, ov_screen_race_pre_update_a_entry)
}

fn ov_screen_race_pre_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_screen_race_pre_update(c, this, a1, a2, a3)?))
}

// ---------------------------------------------------------------------------------------------
// HUD icon text (ovstatehud.cpp): `HUD_GetElemColorRotated`, `HUD_SetIconText(W)` and
// `HUD_LayoutIconText`.

/// The font object's measure function (`Font_MeasureTextW(font, text, rect*, flag)`): answers the
/// width in `f0`.
const FONT_MEASURE_TEXT_W: u32 = 0x0039_21f0;
/// `HUD_LayoutIconText(text)`.
const HUD_LAYOUT_ICON_TEXT: u32 = 0x001e_92a8;
/// Text setters the icon text objects copy their string with (narrow, wide).
const HUD_TEXT_SET: u32 = 0x002c_2540;
const HUD_TEXT_SET_W: u32 = 0x002c_2508;
/// The icon table (`D_004C8980`): 0x24-byte entries `{ hash; ...; float width at +0xc; float
/// height at +0x10 }`, ended by a zero hash.
const HUD_ICON_TABLE: u32 = la(0x004d_0000, -0x7680);

/// `HUD_GetElemColorRotated(elem)` (0x1e91d0) as an owned result: the colour channels rotated by
/// one, `{ g, b, a, r }` of the element's colour at `elem + 0x10` (`r` goes last).
pub fn hud_get_elem_color_rotated_value(c: &mut Cpu, elem: u64) -> [FpuF32; 4] {
    let r = fl(c, elem, 0x10);
    let g = fl(c, elem, 0x14);
    let b = fl(c, elem, 0x18);
    let a = fl(c, elem, 0x1c);
    [g, b, a, r]
}

/// `HUD_GetElemColorRotated(elem, float out[4])` (0x1e91d0): [`hud_get_elem_color_rotated_value`]
/// stored at `out` (`r` at `out[3]`, in the old order). Answers nothing.
pub fn hud_get_elem_color_rotated(c: &mut Cpu, elem: u64, out: u64) {
    let [g, b, a, r] = hud_get_elem_color_rotated_value(c, elem);
    fw(c, out, 0xc, r);
    fw(c, out, 0, g);
    fw(c, out, 4, b);
    fw(c, out, 8, a);
}
pub fn hud_get_elem_color_rotated_a(c: &mut Cpu) {
    adapt(c, hud_get_elem_color_rotated_a_entry)
}

fn hud_get_elem_color_rotated_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let elem = a.d(0);
    let out = a.d(1);
    hud_get_elem_color_rotated(c, elem, out);
    Ok(Out::VOID)
}

/// The icon text setters: the text copied with `setter` into the object's string (`+0x4c`),
/// the segment base word (`+8`) and the eight colour bytes (`+0x10`) set, then the layout.
fn hud_set_icon_text_with(
    c: &mut Cpu,
    this: u64,
    text: u64,
    font: u64,
    color: u64,
    a3_forward: u64,
    setter: u32,
) -> R<u64> {
    call(c, setter, &[addi(this, 0x4c), text, font, a3_forward])?;
    wr(c, this, 8, font);
    let bytes = load64(c, at(color, 0));
    store64(c, at(this, 0x10), bytes);
    call(c, HUD_LAYOUT_ICON_TEXT, &[this])
}

/// `HUD_SetIconText(text, string, font, color)` (0x1e94e0): `a3` is the colour pointer, also the
/// fourth lane the string setter receives.
pub fn hud_set_icon_text(c: &mut Cpu, this: u64, text: u64, font: u64, color: u64) -> R<u64> {
    hud_set_icon_text_with(c, this, text, font, color, color, HUD_TEXT_SET)
}
pub fn hud_set_icon_text_a(c: &mut Cpu) {
    adapt(c, hud_set_icon_text_a_entry)
}

fn hud_set_icon_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    let font = a.d(2);
    let color = a.d(3);
    Ok(Out::raw(hud_set_icon_text(c, this, text, font, color)?))
}

/// `HUD_SetIconTextW` (0x1e9540): the wide-string variant.
pub fn hud_set_icon_text_w(c: &mut Cpu, this: u64, text: u64, font: u64, color: u64) -> R<u64> {
    hud_set_icon_text_with(c, this, text, font, color, color, HUD_TEXT_SET_W)
}
pub fn hud_set_icon_text_w_a(c: &mut Cpu) {
    adapt(c, hud_set_icon_text_w_a_entry)
}

fn hud_set_icon_text_w_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    let font = a.d(2);
    let color = a.d(3);
    Ok(Out::raw(hud_set_icon_text_w(c, this, text, font, color)?))
}

/// `HUD_LayoutIconText(this)` (0x1e92a8): scales the text object's font (`font + 0x38/0x3c` =
/// `font + 0x30/0x34` times the object's scale), then splits the UTF-16 string at `@`: every
/// `@name` is cut out of the string (the `@` becomes the terminator), its characters up to a
/// space narrowed into a name whose hash looks the icon up in the icon table, and the string,
/// icons and widths are recorded as segments (`{ float width; pointer }` from `+0x1c`, the count
/// at `+0x18`, the total width at `+0` and the height and centring offset at `+4`/`+0xc`).
/// Answers the last measure call's `v0` (0 when there is no trailing text).
pub fn hud_layout_icon_text(c: &mut Cpu, this: u64) -> R<u64> {
    let segments = addi(this, 0x1c);
    let font = rd(c, this, 8);
    // The font's scale for this text object.
    let scale_x = fl(c, this, 0x10);
    let [font_x, font_y] = font_base_scale(c, font);
    let scale_y = fl(c, this, 0x14);
    set_font_scale(c, font, [font_x * scale_x, font_y * scale_y]);
    wr(c, this, 0x1c, 0);
    let first = c.lhu(at(this, 0x4c));
    let mut height = fl(c, this, 0x1c);
    wr(c, this, 0x18, 0);
    wr(c, this, 0x20, addi(this, 0x4c));
    let mut width = height;
    let mut count = 0u64;
    let mut cursor = addi(this, 0x4c);
    // A segment's text is measured through the font into a rect the caller never reads.
    let measure = |c: &mut Cpu, font: u64, text: u64, flag: u64| -> R<(FpuF32, u64)> {
        lend(c, 0x10, |c, rect| -> R<_> {
            let [x, y] = font_scale_of(c, font);
            c.f[12] = x.0;
            c.f[13] = y.0;
            let answer = call(c, FONT_MEASURE_TEXT_W, &[font, text, rect as u64, flag])?;
            Ok((FpuF32(c.f[0]), answer))
        })
    };
    if first != 0 {
        let mut current = c.lhu(at(cursor, 0));
        loop {
            if current == 0x40 {
                c.sh(at(cursor, 0), 0);
                let segment = add32(segments, (count as u32) << 3);
                let text = rd(c, segment, 4);
                let first_char = c.lhu(at(text, 0));
                cursor = addi(cursor, 2);
                if first_char != 0 {
                    let (extent, _) = measure(c, font, text, 1)?;
                    width = width + extent;
                    fw(c, segment, 0, extent);
                }
                count = addi(count, 1);
                // The icon name: characters up to a space or the end, narrowed to bytes.
                let mut name = Vec::new();
                loop {
                    let character = c.lhu(at(cursor, 0));
                    if character == 0x20 || character == 0 {
                        break;
                    }
                    name.push(c.lbu(at(cursor, 0)) as u8);
                    cursor = addi(cursor, 2);
                }
                name.push(0);
                let after = addi(cursor, 2);
                let hash = lend(c, name.len() as u32, |c, buffer| -> R<_> {
                    for (k, byte) in name.iter().enumerate() {
                        c.sb(buffer.wrapping_add(k as u32), *byte as u64);
                    }
                    call(c, STR_HASH, &[buffer as u64])
                })?;
                // The icon: the first table entry whose key is the hash (or none, at the end).
                let mut entry = HUD_ICON_TABLE as u64;
                let mut key = c.lw(HUD_ICON_TABLE);
                let mut found = 0u64;
                while key != 0 {
                    if key == hash {
                        found = entry;
                        break;
                    }
                    entry = addi(entry, 0x24);
                    key = c.lw(entry as u32);
                }
                let slot = add32(segments, (count as u32) << 3);
                wr(c, slot, 4, found);
                let icon_width = fl(c, found, 0xc);
                fw(c, slot, 0, icon_width);
                width = width + icon_width;
                let icon_height = fl(c, found, 0x10);
                if height.lt(icon_height) {
                    height = icon_height;
                }
                count = addi(count, 1);
                // The text after the icon starts at the separator (kept) and goes on after it.
                let slot = add32(segments, (count as u32) << 3);
                wr(c, slot, 4, cursor);
                wr(c, slot, 0, 0);
                if c.lhu(at(cursor, 0)) != 0 {
                    cursor = after;
                }
            } else {
                cursor = addi(cursor, 2);
            }
            if c.lhu(at(cursor, 0)) == 0 {
                break;
            }
            current = c.lhu(at(cursor, 0));
        }
    }
    // The trailing text.
    let slot = add32(segments, (count as u32) << 3);
    let text = rd(c, slot, 4);
    let mut answer = 0;
    if c.lhu(at(text, 0)) != 0 {
        count = addi(count, 1);
        let (extent, value) = measure(c, font, text, 0)?;
        answer = value;
        width = width + extent;
        fw(c, slot, 0, extent);
    }
    wr(c, this, 0x18, count);
    let scale_y = fl(c, this, 0x14);
    let line = FpuF32::from_i32(font_lines(c, font));
    let font_y = font_base_scale(c, font)[1];
    fw(c, this, 0, width);
    let natural = line * font_y * scale_y;
    let total = natural.max(height);
    fw(c, this, 4, total);
    fw(c, this, 0xc, (total - natural) * FpuF32(0x3f00_0000));
    Ok(answer)
}
pub fn hud_layout_icon_text_a(c: &mut Cpu) {
    adapt(c, hud_layout_icon_text_a_entry)
}

fn hud_layout_icon_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(hud_layout_icon_text(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// HUD_DrawRect (ovstatehud.cpp).

/// The vertex a rect draw hands the graphics owner: 0x30 bytes, with the colour words at
/// `+0x10..+0x1c`, `1.0` at `+8` and the position quadword at `+0x20`.
const HUD_VERTEX_SIZE: u32 = 0x30;
/// The owner's draw call (slot 0x238 of the table behind `owner + 0x10d8`):
/// `(this, vertex count, vertices, 0)`.
const GRAPHICS_DRAW_SLOT: u32 = 0x238;

/// `HUD_DrawRect(_, pos, size, scale, color)` (0x1f1338): a flat colour rect at `pos`, `size *
/// scale` big. The colour (`float[4]`, red scaled by 128, the others by 255) becomes four integer
/// words per vertex, the four vertices (0x30 bytes each, in a scratch lent to the draw call) get
/// the rect's corners as `(x, y, 0, 1)`, the graphics state's halfword at `+0x10` is set to -1,
/// and the owner's draw slot is called with `(4 vertices, vertices, 0)`. Answers its `v0`.
pub fn hud_draw_rect(c: &mut Cpu, _a0: u64, pos: u64, size: u64, scale: u64, color: u64) -> R<u64> {
    let k128 = FpuF32(0x4300_0000);
    let k255 = FpuF32(0x437f_0000);
    let one = FpuF32::ONE;
    let red = (fl(c, color, 0) * k128).to_i32() as u32 as u64;
    let green = (fl(c, color, 4) * k255).to_i32() as u32 as u64;
    let blue = (fl(c, color, 8) * k255).to_i32() as u32 as u64;
    let alpha = (fl(c, color, 0xc) * k255).to_i32() as u32 as u64;
    let width = fl(c, size, 0) * fl(c, scale, 0);
    let height = fl(c, size, 4) * fl(c, scale, 4);
    let x0 = fl(c, pos, 0);
    let y0 = fl(c, pos, 4);
    let x2 = x0 + width;
    let y2 = y0 + height;
    lend(c, 4 * HUD_VERTEX_SIZE, |c, vertices| -> R<_> {
        let corners = [(x0, y0), (x2, y0), (x0, y2), (x2, y2)];
        for (index, (x, y)) in corners.into_iter().enumerate() {
            let base = vertices.wrapping_add(HUD_VERTEX_SIZE * index as u32);
            c.sw(base.wrapping_add(0x1c), red);
            c.sw(base.wrapping_add(0x10), green);
            c.sw(base.wrapping_add(0x14), blue);
            c.sw(base.wrapping_add(0x18), alpha);
            fw_at(c, base.wrapping_add(8), one);
            fw_at(c, base.wrapping_add(0x20), x);
            fw_at(c, base.wrapping_add(0x24), y);
            c.sw(base.wrapping_add(0x28), 0);
            fw_at(c, base.wrapping_add(0x2c), one);
        }
        let owner = gpw(c, GP_TEXTURE_OWNER);
        let state = rd(c, owner, 0xe84);
        c.sh(at(state, 0x10), u64::MAX);
        let owner = gpw(c, GP_TEXTURE_OWNER);
        vcall(
            c,
            owner,
            0x10d8,
            GRAPHICS_DRAW_SLOT,
            &[4, vertices as u64, 0],
        )
    })
}
pub fn hud_draw_rect_a(c: &mut Cpu) {
    adapt(c, hud_draw_rect_a_entry)
}

fn hud_draw_rect_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let pos = a.d(1);
    let size = a.d(2);
    let scale = a.d(3);
    let color = a.d(4);
    Ok(Out::raw(hud_draw_rect(c, a0, pos, size, scale, color)?))
}

// ---------------------------------------------------------------------------------------------
// HUD_DrawPanelSegment (0x21ea00).

/// A panel taller than this gets 36-pixel end caps (eight vertices instead of four).
const PANEL_CAP_MIN_HEIGHT: FpuF32 = FpuF32(0x4290_0000);
/// The height of one cap.
const PANEL_CAP_HEIGHT: FpuF32 = FpuF32(0x4210_0000);

/// One strip vertex of a panel segment: texture `(u, v)`, the four integer colour words and the
/// position `(x, y)`.
#[derive(Clone, Copy)]
struct PanelVertex {
    u: FpuF32,
    v: FpuF32,
    colour: [u64; 4],
    x: FpuF32,
    y: FpuF32,
}

/// The vertices of `HUD_DrawPanelSegment` as Rust values: a strip of rows, each a left and a
/// right vertex (`u0` and `u1`). One row pair (four vertices) for a panel up to 72 high; above
/// that three row pairs: the top cap (36 high, `v0` to the middle v), the body (between the
/// caps, all at the middle v) and the bottom cap (`middle v` to `v1`).
fn panel_segment_vertices(
    colour: [u64; 4],
    (x0, y0): (FpuF32, FpuF32),
    (width, height): (FpuF32, FpuF32),
    (u0, v0, u1, v1): (FpuF32, FpuF32, FpuF32, FpuF32),
) -> Vec<PanelVertex> {
    let x1 = x0 + width;
    let y1 = y0 + height;
    // (y, v) of each row.
    let rows: Vec<(FpuF32, FpuF32)> = if PANEL_CAP_MIN_HEIGHT.lt(height) {
        let middle = (v0 + v1) * FpuF32(0x3f00_0000);
        vec![
            (y0, v0),
            (y0 + PANEL_CAP_HEIGHT, middle),
            (y1 - PANEL_CAP_HEIGHT, middle),
            (y1, v1),
        ]
    } else {
        vec![(y0, v0), (y1, v1)]
    };
    rows.into_iter()
        .flat_map(|(y, v)| [(x0, u0), (x1, u1)].map(|(x, u)| PanelVertex { u, v, colour, x, y }))
        .collect()
}

/// `HUD_DrawPanelSegment(_, colour, pos, w, h, u0, v0, u1, v1)` (0x21ea00): a textured panel piece
/// as one vertex strip through the graphics owner's draw slot. The colour channels are scaled by
/// 128 to integers (red goes in the word at `+0x1c`, the others at `+0x10..+0x18`), `q` is 1.
/// The vertices (0x30 bytes each) are written into scratch lent to the draw call: the strip's
/// consumer is a virtual slot, so this is an ABI view at a real boundary. Answers its `v0`.
pub fn hud_draw_panel_segment(
    c: &mut Cpu,
    colour: u64,
    pos: u64,
    size: (FpuF32, FpuF32),
    texture: (FpuF32, FpuF32, FpuF32, FpuF32),
) -> R<u64> {
    let k128 = FpuF32(0x4300_0000);
    let scaled = |c: &mut Cpu, field: u32| (fl(c, colour, field) * k128).to_i32() as u32 as u64;
    let words = [scaled(c, 0), scaled(c, 4), scaled(c, 8), scaled(c, 0xc)];
    let origin = (fl(c, pos, 0), fl(c, pos, 4));
    let vertices = panel_segment_vertices(words, origin, size, texture);
    lend(
        c,
        vertices.len() as u32 * HUD_VERTEX_SIZE,
        |c, buffer| -> R<_> {
            for (index, vertex) in vertices.iter().enumerate() {
                let base = buffer.wrapping_add(HUD_VERTEX_SIZE * index as u32);
                fw_at(c, base, vertex.u);
                fw_at(c, base.wrapping_add(4), vertex.v);
                fw_at(c, base.wrapping_add(8), FpuF32::ONE);
                c.sw(base.wrapping_add(0x1c), vertex.colour[0]);
                c.sw(base.wrapping_add(0x10), vertex.colour[1]);
                c.sw(base.wrapping_add(0x14), vertex.colour[2]);
                c.sw(base.wrapping_add(0x18), vertex.colour[3]);
                fw_at(c, base.wrapping_add(0x20), vertex.x);
                fw_at(c, base.wrapping_add(0x24), vertex.y);
                c.sw(base.wrapping_add(0x28), 0);
                fw_at(c, base.wrapping_add(0x2c), FpuF32::ONE);
            }
            let owner = gpw(c, GP_TEXTURE_OWNER);
            vcall(
                c,
                owner,
                0x10d8,
                GRAPHICS_DRAW_SLOT,
                &[vertices.len() as u64, buffer as u64, 0],
            )
        },
    )
}

/// The register-level entry: `a1` the colour, `a2` the position, `f12..f17` the size and the
/// texture rectangle.
pub fn hud_draw_panel_segment_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let size = (abi::farg(c, 0), abi::farg(c, 1));
    let texture = (
        abi::farg(c, 2),
        abi::farg(c, 3),
        abi::farg(c, 4),
        abi::farg(c, 5),
    );
    let (colour, pos) = (abi::arg64(c, 1), abi::arg64(c, 2));
    if let Ok(value) = hud_draw_panel_segment(c, colour, pos, size, texture) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

// ---------------------------------------------------------------------------------------------
// The in-race text, time and meter draws (n45 list H2). The element getters, the text measure,
// the alignment and `sprintf` are owned results (`hud_elements::*_value`,
// `text_draw::measure_text_value`, `printf::sprintf_guest_format`), so no out-vector is lent to
// them; vectors, colours and text a still register-level callee reads through a pointer are
// written into scratch lent to that one call. The draw state keeps its guest layout; the font objects
// are typed (`ssx3_game_base::font`).

pub mod hud_draw {
    use super::*;
    use crate::festatesskip_2::set_draw_layer;
    use crate::hud_elements::{
        align_elem_position_value, elem_colour_value, elem_position_value, elem_scale_value,
        elem_size_value,
    };
    use ssx3_game_base::hud::{Hud1P, read_hud};
    use ssx3_game_base::script_engine::{ScriptEngine, read_vid_engine, script_engine};
    use ssx3_game_render::text_draw::measure_text_value;
    use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

    /// A float of the HUD at `hud`.
    fn hud_fl(c: &mut Cpu, hud: u64, f: impl FnOnce(&Hud1P) -> f32) -> FpuF32 {
        FpuF32::from_f32(read_hud(c, hud as u32, f))
    }

    /// A word of the HUD at `hud`, sign-extended as `lw` gives it.
    fn hud_word(c: &mut Cpu, hud: u64, f: impl FnOnce(&Hud1P) -> u32) -> u64 {
        sx(read_hud(c, hud as u32, f))
    }

    const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;
    const FONT_DRAW_TEXT_VARARGS: u32 = 0x001d_c990;
    const HUD_DRAW_SPRITE: u32 = 0x001f_1190;
    const HUD_DRAW_ICON_TEXT: u32 = 0x001e_95a0;

    /// An element record (`HudElemDef`, 0x24 bytes): its alignment bytes and draw row behind the
    /// floats.
    const ELEM_STRIDE: u32 = 0x24;
    const ELEM_ALIGN_H: u32 = 0x20;
    const ELEM_ALIGN_V: u32 = 0x21;
    const ELEM_LAYER: u32 = 0x22;
    /// "Take the element's own alignment" for the alignment arguments.
    pub const FROM_ELEMENT: u64 = 0x7f;

    /// `gp - 0x854`: the UI object; its vtable is at `+0x10d8`, its draw state at `+0xe84`.
    const GP_UI: i32 = -0x854;
    const UI_VTABLE: u32 = 0x10d8;
    const UI_DRAW_STATE: u32 = 0xe84;
    const UI_STRIP_DRAW_SLOT: u32 = 0x238;
    const UI_SCREEN_SLOT: u32 = 0x150;

    /// The radio lines' text (`Hud1P::BIG_RADIO_TEXT`, guest bytes), one per stride.
    const HUD_LINES: u32 = Hud1P::BIG_RADIO_TEXT;
    const LINE_STRIDE: u32 = Hud1P::BIG_RADIO_TEXT_STRIDE;
    /// The fading text's element in the element table.
    const FADING_ELEMENT: u32 = 0x870;

    /// Static strings and colours: `"+"`, `"-"`, `"%02d"`, `".%02d"`, the fading text's line
    /// colours and the five pip colours (0x20 apart).
    const STR_PLUS: u32 = 0x004a_2100;
    const STR_MINUS: u32 = 0x004a_2108;
    const FMT_TWO_DIGITS: u32 = 0x004a_22f0;
    const FMT_FRACTION: u32 = 0x004a_22f8;
    const COLOUR_FIRST: u32 = 0x004c_86a8;
    const COLOUR_LIT: u32 = 0x004c_86c8;
    const COLOUR_DIM: u32 = 0x004c_86e8;
    const PIP_COLOURS: u32 = 0x004c_8568;

    /// The option interface block (`0x535610`): its first word has the cutscene mode in bits
    /// 20..21 (2: the skip message stays where it is).
    const OPTIONS: u32 = 0x0053_5610;

    const ONE: FpuF32 = FpuF32::ONE;
    const ZERO: FpuF32 = FpuF32::ZERO;
    const HALF: FpuF32 = FpuF32(0x3f00_0000);
    const TWO: FpuF32 = FpuF32(0x4000_0000);

    // -----------------------------------------------------------------------------------------
    // Shared helpers.

    /// The word at `sp + 8 * slot` (a stack argument), sign-extended.
    fn stack_word(c: &mut Cpu, slot: u32) -> u64 {
        let sp = c.g[SP][0] as u32;
        c.lw(sp.wrapping_add(8 * slot))
    }

    /// Hand the result back to the caller: the guest `ra` the job-style calls clobbered is
    /// restored first; an unwound callee leaves its own `pc`.
    fn finish(c: &mut Cpu, ra: u64, result: R<()>) {
        if result.is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    }

    /// The element `index` of the table at `elems`: `elems + index * 0x24` (a 32-bit multiply and
    /// add, sign-extended).
    fn element(elems: u64, index: u64) -> u64 {
        sx((elems as u32).wrapping_add((index as u32).wrapping_mul(ELEM_STRIDE)))
    }

    /// Four floats at `pointer` (the old bodies moved a colour with `ldl`/`ldr` pairs).
    fn read_colour(c: &mut Cpu, pointer: u64) -> [FpuF32; 4] {
        let low = load64(c, at(pointer, 0));
        let high = load64(c, at(pointer, 8));
        [
            FpuF32(low as u32),
            FpuF32((low >> 32) as u32),
            FpuF32(high as u32),
            FpuF32((high >> 32) as u32),
        ]
    }

    /// Two floats at `pointer` (a vector the caller passes by address).
    fn read_pair(c: &mut Cpu, pointer: u64) -> [FpuF32; 2] {
        [fl(c, pointer, 0), fl(c, pointer, 4)]
    }

    /// Store a 16-byte colour on a lent scratch (`address`) for a call that reads it through a
    /// pointer.
    fn put_floats(c: &mut Cpu, address: u32, values: &[FpuF32]) {
        for (i, v) in values.iter().enumerate() {
            fw_at(c, address.wrapping_add(4 * i as u32), *v);
        }
    }

    /// The shared tail of the text draws: the font gets its effective scale from its base scale.
    fn font_scale(c: &mut Cpu, font: u64, x: FpuF32, y: FpuF32) {
        let base = font_base_scale(c, font);
        set_font_scale(c, font, [base[0] * x, base[1] * y]);
    }

    /// Stop with a message: a contract the old body never checked.
    fn halt(c: &mut Cpu, pc: u32, message: &str) -> R<()> {
        (c.hooks.fatal)(c, pc, message);
        Err(Unwound)
    }

    // -----------------------------------------------------------------------------------------
    // HUD_DrawTextElem (0x1f1b30).

    /// The arguments of `HUD_DrawTextElem` as values: the vectors are Rust values (read from the
    /// caller's pointers by the register-level entry).
    #[derive(Clone, Copy, Debug)]
    pub struct TextElem {
        /// `a0`: the HUD (spilled and reloaded: its sign-extended low word is passed on).
        pub hud: u64,
        /// `a1`: the font.
        pub font: u64,
        /// `a2`, `a3`: the element table and the element index.
        pub elems: u64,
        pub index: u64,
        /// `t0`: the text (spilled and reloaded).
        pub text: u64,
        /// `t1`: the word the alignment gets as its last argument (spilled and reloaded).
        pub x: u64,
        /// `t2`: multiplied into the element's scale.
        pub scale: Option<[FpuF32; 2]>,
        /// `t3`: added to the aligned position.
        pub offset: Option<[FpuF32; 2]>,
        /// The colour in place of the element's.
        pub colour: Option<[FpuF32; 4]>,
        /// The alignment overrides (sign-extended words): [`FROM_ELEMENT`] takes the element's.
        pub align: u64,
        pub flags: u64,
    }

    /// [`TextElem`] with the vectors and the output rectangle as the guest pointers they arrive in.
    #[derive(Clone, Copy, Debug)]
    pub struct TextElemPtrs {
        pub hud: u64,
        pub font: u64,
        pub elems: u64,
        pub index: u64,
        pub text: u64,
        pub x: u64,
        pub scale: u64,
        pub offset: u64,
        pub colour: u64,
        pub rect: u64,
        pub align: u64,
        pub flags: u64,
    }

    /// The draw: the element's scale (times `scale`) sizes the font, the measured text and the
    /// alignment place it, `offset` shifts it; `store_rect` gets `[x, y, width, height]` of the
    /// drawn rectangle at the point the old body stored it. The element's layer goes into the draw
    /// state; afterwards the font's tint and scale are reset.
    fn draw_text_elem_with(
        c: &mut Cpu,
        a: &TextElem,
        store_rect: &mut dyn FnMut(&mut Cpu, [FpuF32; 4]),
    ) -> R<()> {
        let hud = sx(a.hud as u32);
        let text = sx(a.text as u32);
        let x = sx(a.x as u32);
        let font = a.font;
        let def = element(a.elems, a.index);
        let element = def as u32;
        let position = elem_position_value(c, element);
        let mut scale = elem_scale_value(c, element);
        if let Some(m) = a.scale {
            scale = [scale[0] * m[0], scale[1] * m[1]];
        }
        // The font measures at its base scale times the element's.
        let base = font_base_scale(c, font);
        let sized = [base[0] * scale[0], base[1] * scale[1]];
        set_font_scale(c, font, sized);
        let (extent, _) = measure_text_value(c, font as u32, text as u32, false, sized);
        let size = [extent[2], extent[3]];
        let horizontal = if a.align == FROM_ELEMENT {
            c.lb(at(def, ELEM_ALIGN_H))
        } else {
            a.align
        };
        let vertical = if a.flags == FROM_ELEMENT {
            c.lb(at(def, ELEM_ALIGN_V))
        } else {
            a.flags
        };
        let mut place =
            align_elem_position_value(c, position, size, [ONE, ONE], hud, x, horizontal, vertical)?;
        if let Some(o) = a.offset {
            place = [place[0] + o[0], place[1] + o[1]];
        }
        store_rect(c, [place[0], place[1], size[0], size[1]]);
        let colour = match a.colour {
            Some(colour) => colour,
            None => elem_colour_value(c, element),
        };
        let layer = c.lb(at(def, ELEM_LAYER));
        set_draw_layer(c, layer);
        set_font_color(c, font, colour);
        c.f[12] = place[0].0;
        c.f[13] = place[1].0;
        set_font_shadow_color(c, font, [colour[0], ZERO, ZERO, ZERO]);
        call(c, FONT_DRAW_TEXT, &[font, text])?;
        // The tint goes back to (1, 0, 0, 0) and the scale to the base scale.
        set_font_shadow_color(c, font, [ONE, ZERO, ZERO, ZERO]);
        font_scale(c, font, ONE, ONE);
        Ok(())
    }

    /// `HUD_DrawTextElem` with an owned rectangle: answers `[x, y, width, height]` of the drawn
    /// text.
    pub fn hud_draw_text_elem_value(c: &mut Cpu, args: &TextElem) -> R<[FpuF32; 4]> {
        let mut rect = [ZERO; 4];
        draw_text_elem_with(c, args, &mut |_, r| rect = r)?;
        Ok(rect)
    }

    /// `HUD_DrawTextElem(hud, font, elems, index, text, x, scale, offset, colour, rect, align,
    /// flags)` (0x1f1b30): the pointer-taking entry. A non-null `rect` gets the values
    /// [`hud_draw_text_elem_value`] answers, stored in the old order (`x`, `height`, `y`, `width`).
    pub fn hud_draw_text_elem(c: &mut Cpu, p: &TextElemPtrs) -> R<()> {
        let scale = if p.scale != 0 {
            Some(read_pair(c, p.scale))
        } else {
            None
        };
        let offset = if p.offset != 0 {
            Some(read_pair(c, p.offset))
        } else {
            None
        };
        let colour = if p.colour != 0 {
            Some(read_colour(c, p.colour))
        } else {
            None
        };
        let args = TextElem {
            hud: p.hud,
            font: p.font,
            elems: p.elems,
            index: p.index,
            text: p.text,
            x: p.x,
            scale,
            offset,
            colour,
            align: p.align,
            flags: p.flags,
        };
        let rect = p.rect;
        draw_text_elem_with(c, &args, &mut |c, r| {
            if rect != 0 {
                fw(c, rect, 0, r[0]);
                fw(c, rect, 0xc, r[3]);
                fw(c, rect, 4, r[1]);
                fw(c, rect, 8, r[2]);
            }
        })
    }

    pub fn hud_draw_text_elem_a(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let args = TextElemPtrs {
            hud: abi::arg64(c, 0),
            font: abi::arg64(c, 1),
            elems: abi::arg64(c, 2),
            index: abi::arg64(c, 3),
            text: abi::arg64(c, 4),
            x: abi::arg64(c, 5),
            scale: abi::arg64(c, 6),
            offset: abi::arg64(c, 7),
            colour: stack_word(c, 0),
            rect: stack_word(c, 1),
            align: stack_word(c, 2),
            flags: stack_word(c, 3),
        };
        let result = hud_draw_text_elem(c, &args);
        finish(c, ra, result);
    }

    // -----------------------------------------------------------------------------------------
    // HUD_DrawTime (0x1f1840) and HUD_DrawTimeElem (0x1f16c0).

    const FLAG_FRACTION: u64 = 1;
    const FLAG_MINUS: u64 = 2;
    const FLAG_SIGN: u64 = 6;

    /// The arguments of `HUD_DrawTime`.
    #[derive(Clone, Copy, Debug)]
    pub struct Time {
        /// `a0`: the HUD.
        pub hud: u64,
        /// `a1`, `a2`, `a3`: the three digit groups (printed `%02d`).
        pub groups: [u64; 3],
        /// `t0`: the fraction, printed `.%02d` when bit 0 of `flags` is set.
        pub fraction: u64,
        /// `t1`: bit 0 draws the fraction, bits 1 and 2 a sign (`-` with bit 1).
        pub flags: u64,
        /// `t2`, `t3`: the position and scale of the draw.
        pub position: [FpuF32; 2],
        pub scale: [FpuF32; 2],
        /// The colour.
        pub colour: [FpuF32; 4],
        /// The alignment (sign-extended words) and the word the alignment gets as its last
        /// argument.
        pub horizontal: u64,
        pub vertical: u64,
        pub screen: u64,
    }

    /// Draw `text` (lent in scratch for the call) with the HUD font at `at_xy`.
    fn draw_text_line(c: &mut Cpu, hud: u64, at_xy: [FpuF32; 2], text: &[u8]) -> R<()> {
        let bytes = (text.len() as u32 + 16) & !15;
        lend(c, bytes, |c, buffer| -> R<_> {
            for (i, byte) in text.iter().enumerate() {
                c.sb(buffer.wrapping_add(i as u32), *byte as u64);
            }
            c.sb(buffer.wrapping_add(text.len() as u32), 0);
            c.f[12] = at_xy[0].0;
            c.f[13] = at_xy[1].0;
            let font = hud_word(c, hud, |h| h.hud_font);
            call(c, FONT_DRAW_TEXT, &[font, sx(buffer)]).map(|_| ())
        })
    }

    /// How far a digit group moves right: the width of a leading `1` per `1` in its first two
    /// characters.
    fn narrowing(text: &[u8], one: FpuF32) -> FpuF32 {
        let mut shift = ZERO;
        if text.first() == Some(&b'1') {
            shift = one;
        }
        if text.get(1) == Some(&b'1') {
            shift = shift + one;
        }
        shift
    }

    /// `HUD_DrawTime(hud, a, b, c, fraction, flags, pos, scale, colour, h, v, screen)`: a race time
    /// "aa:bb:cc" (each group `%02d`) with an optional sign in front and `.fraction` behind. The
    /// box is laid out (`HUD_AlignElemPos`, width from three or four digit groups), the font is
    /// scaled and coloured, then it is drawn group by group; a group starting with `1` moves right
    /// by the narrow-`1` width per leading `1`.
    pub fn hud_draw_time(c: &mut Cpu, t: &Time) -> R<()> {
        let hud = t.hud;
        let groups = if t.flags & FLAG_FRACTION != 0 {
            FpuF32(0x4080_0000)
        } else {
            FpuF32(0x4040_0000)
        };
        // The box: `digit * groups + (separator + 4) * (groups - 1)` wide, the font's lines high.
        let separator = hud_fl(c, hud, |h| h.time_separator_width);
        let font = hud_word(c, hud, |h| h.hud_font);
        let digit = hud_fl(c, hud, |h| h.time_value_width);
        let lines = FpuF32::from_i32(font_lines(c, font));
        let line_height = font_base_scale(c, font)[1];
        let width = digit * groups + (separator + TWO + TWO) * (groups - ONE);
        let size = [width, lines * line_height];
        let mut pen = align_elem_position_value(
            c,
            t.position,
            size,
            t.scale,
            hud,
            t.screen,
            t.horizontal,
            t.vertical,
        )?;
        // The font's size and colour; the advances of a digit, a narrow one and a separator.
        let font = hud_word(c, hud, |h| h.hud_font);
        let base = font_base_scale(c, font);
        set_font_scale(c, font, [base[0] * t.scale[0], base[1] * t.scale[1]]);
        let font = hud_word(c, hud, |h| h.hud_font);
        set_font_color(c, font, t.colour);
        let digit_advance = (hud_fl(c, hud, |h| h.time_value_width) + TWO) * t.scale[0];
        let one_shift = hud_fl(c, hud, |h| h.digit_one_offset_x) * t.scale[0];
        let separator_advance = (hud_fl(c, hud, |h| h.time_separator_width) + TWO) * t.scale[0];

        if t.flags & FLAG_SIGN != 0 {
            let text = if t.flags & FLAG_MINUS != 0 {
                STR_MINUS
            } else {
                STR_PLUS
            };
            c.f[12] = pen[0].0;
            c.f[13] = pen[1].0;
            let font = hud_word(c, hud, |h| h.hud_font);
            call(c, FONT_DRAW_TEXT, &[font, sx(text)])?;
            pen[0] = pen[0] + hud_fl(c, hud, |h| h.time_prefix_width);
        }

        let mut text: Vec<Vec<u8>> = Vec::with_capacity(3);
        for group in t.groups {
            text.push(sprintf_guest_format(c, FMT_TWO_DIGITS, &[Arg::Int(group)]));
        }
        let first = [pen[0] + narrowing(&text[0], one_shift), pen[1]];
        draw_text_line(c, hud, first, &text[0])?;
        pen[0] = pen[0] + digit_advance;
        for group in &text[1..] {
            // The separator, then the next group.
            c.f[12] = pen[0].0;
            c.f[13] = pen[1].0;
            let font = hud_word(c, hud, |h| h.hud_font);
            let separator_text = hud_word(c, hud, |h| h.time_divider);
            call(c, FONT_DRAW_TEXT, &[font, separator_text])?;
            pen[0] = pen[0] + separator_advance;
            let next = [pen[0] + narrowing(group, one_shift), pen[1]];
            draw_text_line(c, hud, next, group)?;
            pen[0] = pen[0] + digit_advance;
        }
        if t.flags & FLAG_FRACTION != 0 {
            let font = hud_word(c, hud, |h| h.hud_font);
            c.f[12] = pen[0].0;
            c.f[13] = pen[1].0;
            call(
                c,
                FONT_DRAW_TEXT_VARARGS,
                &[font, sx(FMT_FRACTION), t.fraction],
            )?;
        }
        Ok(())
    }

    pub fn hud_draw_time_a(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let position = abi::arg64(c, 6);
        let position = read_pair(c, position);
        let scale = abi::arg64(c, 7);
        let scale = read_pair(c, scale);
        let colour = stack_word(c, 0);
        let colour = read_colour(c, colour);
        let args = Time {
            hud: abi::arg64(c, 0),
            groups: [abi::arg64(c, 1), abi::arg64(c, 2), abi::arg64(c, 3)],
            fraction: abi::arg64(c, 4),
            flags: abi::arg64(c, 5),
            position,
            scale,
            colour,
            horizontal: stack_word(c, 1),
            vertical: stack_word(c, 2),
            screen: stack_word(c, 3),
        };
        let result = hud_draw_time(c, &args);
        finish(c, ra, result);
    }

    /// The arguments of `HUD_DrawTimeElem`.
    #[derive(Clone, Copy, Debug)]
    pub struct TimeElem {
        /// `a0`: the HUD (spilled and reloaded: its sign-extended low word is passed on).
        pub hud: u64,
        /// `a1`, `a2`, `a3`: the digit groups.
        pub groups: [u64; 3],
        /// `t0`, `t1`: the fraction and the flags (spilled and reloaded).
        pub fraction: u64,
        pub flags: u64,
        /// `t2`, `t3`: the element table and the element index.
        pub elems: u64,
        pub index: u64,
        /// The word the alignment gets as its last argument (a sign-extended word).
        pub screen: u64,
        /// Multiplied into the element's scale, added to its position, and the colour in place of
        /// the element's.
        pub scale: Option<[FpuF32; 2]>,
        pub offset: Option<[FpuF32; 2]>,
        pub colour: Option<[FpuF32; 4]>,
    }

    /// `HUD_DrawTimeElem`: a race time at the element's position (shifted by `offset`), scale
    /// (times `scale`), colour (or the given one) and alignment, drawn by [`hud_draw_time`].
    pub fn hud_draw_time_elem(c: &mut Cpu, e: &TimeElem) -> R<()> {
        let def = element(e.elems, e.index);
        let element = def as u32;
        let mut position = elem_position_value(c, element);
        let mut scale = elem_scale_value(c, element);
        if let Some(m) = e.scale {
            scale = [scale[0] * m[0], scale[1] * m[1]];
        }
        if let Some(o) = e.offset {
            position = [position[0] + o[0], position[1] + o[1]];
        }
        let colour = match e.colour {
            Some(colour) => colour,
            None => elem_colour_value(c, element),
        };
        let horizontal = c.lb(at(def, ELEM_ALIGN_H));
        let vertical = c.lb(at(def, ELEM_ALIGN_V));
        let time = Time {
            hud: sx(e.hud as u32),
            groups: e.groups,
            fraction: sx(e.fraction as u32),
            flags: sx(e.flags as u32),
            position,
            scale,
            colour,
            horizontal,
            vertical,
            screen: sx(e.screen as u32),
        };
        hud_draw_time(c, &time)
    }

    pub fn hud_draw_time_elem_a(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let scale = stack_word(c, 1);
        let scale = if scale != 0 {
            Some(read_pair(c, scale))
        } else {
            None
        };
        let offset = stack_word(c, 2);
        let offset = if offset != 0 {
            Some(read_pair(c, offset))
        } else {
            None
        };
        let colour = stack_word(c, 3);
        let colour = if colour != 0 {
            Some(read_colour(c, colour))
        } else {
            None
        };
        let args = TimeElem {
            hud: abi::arg64(c, 0),
            groups: [abi::arg64(c, 1), abi::arg64(c, 2), abi::arg64(c, 3)],
            fraction: abi::arg64(c, 4),
            flags: abi::arg64(c, 5),
            elems: abi::arg64(c, 6),
            index: abi::arg64(c, 7),
            screen: stack_word(c, 0),
            scale,
            offset,
            colour,
        };
        let result = hud_draw_time_elem(c, &args);
        finish(c, ra, result);
    }

    // -----------------------------------------------------------------------------------------
    // HUD_DrawPipMeter (0x21f338).

    /// One pip: `HUD_DrawSprite(this, texture, &pos, &size, &scale, &colour)` with the vectors
    /// written into scratch lent to the call.
    fn draw_pip(
        c: &mut Cpu,
        this: u64,
        texture: u64,
        position: [FpuF32; 2],
        size: [FpuF32; 2],
        scale: [FpuF32; 2],
        colour: [FpuF32; 4],
    ) -> R<()> {
        lend(c, 0x40, |c, buffer| -> R<_> {
            put_floats(c, buffer, &position);
            put_floats(c, buffer + 0x10, &size);
            put_floats(c, buffer + 0x20, &scale);
            put_floats(c, buffer + 0x30, &colour);
            call(
                c,
                HUD_DRAW_SPRITE,
                &[
                    this,
                    texture,
                    sx(buffer),
                    sx(buffer + 0x10),
                    sx(buffer + 0x20),
                    sx(buffer + 0x30),
                ],
            )
            .map(|_| ())
        })
    }

    /// `HUD_DrawPipMeter(self, obj, n, x, pos, scale, alpha)`: `n` pips (1 to 5) of the element at
    /// `obj + 0x240` in a row two units apart, coloured by `n` (red scaled by `alpha`), aligned by
    /// the element's alignment bytes (no `position`) or centred on `position`. Zero or fewer pips
    /// draw nothing; more than the five colours the table has halt with a message.
    #[allow(clippy::too_many_arguments)]
    pub fn hud_draw_pip_meter(
        c: &mut Cpu,
        this: u64,
        obj: u64,
        n: u64,
        x: u64,
        position: Option<[FpuF32; 2]>,
        scale: Option<[FpuF32; 2]>,
        alpha: FpuF32,
    ) -> R<()> {
        if (n as i64) <= 0 {
            return Ok(());
        }
        let count = n as u32 as i32;
        if !(1..=5).contains(&count) {
            return halt(c, 0x0021_f338, "HUD_DrawPipMeter: more pips than colours");
        }
        let element = (obj as u32).wrapping_add(0x240);
        let start = elem_position_value(c, element);
        let texture = hud_word(c, this, |h| h.gen_tex_elem[3]);
        let size = elem_size_value(c, element, texture as u32);
        let mut scale_of = elem_scale_value(c, element);
        if let Some(m) = scale {
            scale_of = [scale_of[0] * m[0], scale_of[1] * m[1]];
        }
        let pips = FpuF32::from_i32(count);
        let gaps = FpuF32::from_i32(count - 1);
        let gaps = gaps + gaps;
        let mut p;
        match position {
            None => {
                let dim = [size[0] * pips + gaps, size[1]];
                let horizontal = c.lb(at(obj, 0x260));
                let vertical = c.lb(at(obj, 0x261));
                p = align_elem_position_value(
                    c, start, dim, scale_of, this, x, horizontal, vertical,
                )?;
            }
            Some(at_centre) => {
                // The centre minus half the row's size.
                let row = (size[0] * pips + gaps) * scale_of[0] * HALF;
                let height = size[1] * scale_of[1] * HALF;
                p = [at_centre[0] - row, at_centre[1] - height];
            }
        }
        let layer = c.lb(at(obj, 0x262));
        set_draw_layer(c, layer);
        let mut colour = read_colour(c, (PIP_COLOURS + 0x20 * (count as u32 - 1)) as u64);
        colour[0] = colour[0] * alpha;
        let step = (size[0] + TWO) * scale_of[0];
        for _ in 0..count {
            let texture = hud_word(c, this, |h| h.gen_tex_elem[3]);
            draw_pip(c, this, texture, p, size, scale_of, colour)?;
            p[0] = p[0] + step;
        }
        Ok(())
    }

    pub fn hud_draw_pip_meter_a(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let position = abi::arg64(c, 4);
        let position = if position != 0 {
            let words = load64(c, at(position, 0));
            Some([FpuF32(words as u32), FpuF32((words >> 32) as u32)])
        } else {
            None
        };
        let scale = abi::arg64(c, 5);
        let scale = if scale != 0 {
            Some(read_pair(c, scale))
        } else {
            None
        };
        let alpha = abi::farg(c, 0);
        let result = hud_draw_pip_meter(
            c,
            abi::arg64(c, 0),
            abi::arg64(c, 1),
            abi::arg64(c, 2),
            abi::arg64(c, 3),
            position,
            scale,
            alpha,
        );
        finish(c, ra, result);
    }

    // -----------------------------------------------------------------------------------------
    // HUD_DrawFadingText (0x2204a0).

    /// One strip of the box: four vertices (0x30 bytes: `u v 1.0` at `+0`, the colour words at
    /// `+0x10..+0x1c`, the position `x y 0 1.0` at `+0x20`), the texture rectangle `u0 v0 u1 v1`
    /// and the corners `x0 y0 x1 y1`.
    fn draw_strip(c: &mut Cpu, texture_rect: [FpuF32; 4], corners: [FpuF32; 4]) -> R<()> {
        let [u0, v0, u1, v1] = texture_rect;
        let [x0, y0, x1, y1] = corners;
        lend(c, 0xc0, |c, buffer| -> R<_> {
            let vertices = [
                (u0, v0, x0, y0),
                (u1, v0, x1, y0),
                (u0, v1, x0, y1),
                (u1, v1, x1, y1),
            ];
            for (i, (u, v, x, y)) in vertices.into_iter().enumerate() {
                let vertex = buffer.wrapping_add(0x30 * i as u32);
                fw_at(c, vertex, u);
                fw_at(c, vertex.wrapping_add(4), v);
                fw_at(c, vertex.wrapping_add(8), ONE);
                for word in [0x10, 0x14, 0x18, 0x1c] {
                    c.sw(vertex.wrapping_add(word), 0x80);
                }
                fw_at(c, vertex.wrapping_add(0x20), x);
                fw_at(c, vertex.wrapping_add(0x24), y);
                c.sw(vertex.wrapping_add(0x28), 0);
                fw_at(c, vertex.wrapping_add(0x2c), ONE);
            }
            let ui = gpw(c, GP_UI);
            vcall(c, ui, UI_VTABLE, UI_STRIP_DRAW_SLOT, &[4, sx(buffer), 0]).map(|_| ())
        })
    }

    /// `HUD_DrawFadingText(hud, elems, from_side)`: a text box that slides in while the HUD's fade
    /// (`+0x194`) rises to 1 (from the bottom of the screen, or from the left when `from_side` is
    /// nonzero). The box is laid out from its element (`elems + 0x870`), drawn as three strips
    /// (the sprites at `+0x4e4`), then each line (`+0x19c`, 0x68 apart) left, centre or right
    /// aligned by the element's horizontal byte: the first line in its own colour with text object
    /// A, the lit lines (up to `+0x3a8`) and the dimmed ones in theirs with text object B. Both
    /// text objects' offsets end at (2, 2).
    pub fn hud_draw_fading_text(c: &mut Cpu, hud: u64, elems: u64, from_side: u64) -> R<()> {
        let element64 = sx((elems as u32).wrapping_add(FADING_ELEMENT));
        let element = element64 as u32;
        // The screen's height gives the scale of one pixel.
        let ui = gpw(c, GP_UI);
        let screen = vcall(c, ui, UI_VTABLE, UI_SCREEN_SLOT, &[])?;
        let screen_height = fl(c, screen, 8);
        let inverse = ONE.div(screen_height);
        let position = elem_position_value(c, element);
        let mut scale = elem_scale_value(c, element);
        let align_x = c.lb(at(element64, ELEM_ALIGN_H));
        let row = c.lb(at(element64, ELEM_LAYER));
        let align_y = c.lb(at(element64, ELEM_ALIGN_V));
        scale[1] = scale[1] * inverse;
        let size = read_hud(c, hud as u32, |h| {
            h.big_radio_bkgd_size.map(FpuF32::from_f32)
        });
        let size = [size[0], size[1] * inverse];
        let mut out =
            align_elem_position_value(c, position, size, [ONE, ONE], hud, 0, align_x, align_y)?;

        // Slide in: `(1 - fade)^2` of the way from the bottom of the screen (510) or from left
        // of the screen edge.
        let fade = hud_fl(c, hud, |h| h.big_radio_bkgd_anim_frame);
        if fade.lt(ONE) {
            let k = ONE - fade;
            let k = k * k;
            if from_side == 0 {
                let y = out[1];
                let distance = FpuF32(0x43ff_0000) - y;
                out[1] = y + k * distance;
            } else {
                let x = out[0];
                let distance = x + FpuF32(0x41f0_0000) + size[0];
                out[0] = x - k * distance;
            }
        }

        // The three box pieces, left to right: 42, `width - 56` and 14 wide.
        let widths = [
            FpuF32(0x4228_0000),
            size[0] - FpuF32(0x4260_0000),
            FpuF32(0x4160_0000),
        ];
        let bottom = out[1] + size[1];
        set_draw_layer(c, row);
        let mut cursor = out[0];
        let top = out[1];
        for (i, width) in widths.into_iter().enumerate() {
            let next = cursor + width;
            let sprite = read_hud(c, hud as u32, |h| h.gen_tex_elem[20 + i]);
            let (texture_rect, image) = read_texture_element(c, sprite, |e| {
                (
                    [
                        FpuF32::from_f32(e.left),
                        FpuF32::from_f32(e.top),
                        FpuF32::from_f32(e.right),
                        FpuF32::from_f32(e.bottom),
                    ],
                    e.source_shape as i64 as u64,
                )
            });
            let ui = gpw(c, GP_UI);
            let state = rd(c, ui, UI_DRAW_STATE);
            c.sh(at(state, 0x10), image);
            draw_strip(c, texture_rect, [cursor, top, next, bottom])?;
            cursor = next;
        }

        // The text objects' scales: A at the element's scale, B at `k` times it; both offsets
        // (0, 0); the lines are drawn two rows above the box's.
        let k = gp_fl(c, -0x530c);
        let gap = gp_fl(c, -0x5308);
        let text_a = hud_word(c, hud, |h| h.hud_font);
        let base = font_base_scale(c, text_a);
        set_font_scale(c, text_a, [base[0] * scale[0], base[1] * scale[1]]);
        let scale_b = [scale[0] * k, scale[1] * k];
        let text_b = hud_word(c, hud, |h| h.fe_font);
        let base = font_base_scale(c, text_b);
        set_font_scale(c, text_b, [base[0] * scale_b[0], base[1] * scale_b[1]]);
        let text_a = hud_word(c, hud, |h| h.hud_font);
        set_font_shadow_offset(c, text_a, [ZERO; 2]);
        let text_b = hud_word(c, hud, |h| h.fe_font);
        set_font_shadow_offset(c, text_b, [ZERO; 2]);
        let lines_row = add32(row, 2);
        set_draw_layer(c, lines_row);
        let count = hud_word(c, hud, |h| h.big_radio_text_lines_num as u32);
        out[1] = out[1] + gap;
        if (count as i64) > 0 {
            let margin = FpuF32(0x41a0_0000);
            let mut index: u64 = 0;
            loop {
                let offset = LINE_STRIDE.wrapping_mul(index as u32);
                let text = sx(at(hud, HUD_LINES).wrapping_add(offset));
                let lit = hud_word(c, hud, |h| h.big_radio_text_line_song_index_max as u32);
                let (object, colour_at) = if (lit as i64) < (index as i64) {
                    (hud_word(c, hud, |h| h.fe_font), COLOUR_DIM)
                } else if index == 0 {
                    (hud_word(c, hud, |h| h.hud_font), COLOUR_FIRST)
                } else {
                    (hud_word(c, hud, |h| h.fe_font), COLOUR_LIT)
                };
                let mut colour = read_colour(c, colour_at as u64);
                let alpha = hud_fl(c, hud, |h| h.big_radio_text_anim_frame);
                colour[0] = colour[0] * alpha;
                set_font_color(c, object, colour);
                let width = hud_fl(c, hud, |h| h.radio_text_size(index as usize)[0]);
                let at_x = if (align_x as i64) < 0 {
                    out[0] + margin
                } else if (align_x as i64) > 0 {
                    out[0] - margin - width
                } else {
                    out[0] + (size[0] - width) * HALF
                };
                c.f[12] = at_x.0;
                c.f[13] = out[1].0;
                call(c, FONT_DRAW_TEXT, &[object, text])?;
                // The next line: down by its height in screen units.
                let height = hud_fl(c, hud, |h| h.radio_text_size(index as usize)[1]) * inverse;
                out[1] = out[1] + height;
                index += 1;
                let count = hud_word(c, hud, |h| h.big_radio_text_lines_num as u32);
                if (index as i64) >= (count as i64) {
                    break;
                }
            }
        }
        // Both text objects' offsets back to (2, 2).
        let both = [TWO; 2];
        let text_a = hud_word(c, hud, |h| h.hud_font);
        set_font_shadow_offset(c, text_a, both);
        let text_b = hud_word(c, hud, |h| h.fe_font);
        set_font_shadow_offset(c, text_b, both);
        Ok(())
    }

    pub fn hud_draw_fading_text_a(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let result = hud_draw_fading_text(c, abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
        finish(c, ra, result);
    }

    // -----------------------------------------------------------------------------------------
    // HUD_DrawOptionIconText (0x220ad0).

    /// `HUD_DrawOptionIconText(self, data, progress)`: the cutscene "skip" message, faded in and
    /// out by `progress` (0 to 1). The element (`data + 0xad4`) gives position, scale and colour;
    /// while a script plays and the option interface does not say mode 2 it shrinks to 0.75 and
    /// moves up 60 units. The colour's first lane follows a tent of `progress`; the text goes
    /// through `HUD_DrawIconText` with the font's shadow offset set to (2, 2) and the draw state's
    /// row set from the data.
    pub fn hud_draw_option_icon_text(c: &mut Cpu, this: u64, data: u64, progress: FpuF32) -> R<()> {
        let element = (data as u32).wrapping_add(0xad4);
        let mut position = elem_position_value(c, element);
        let mut scale = elem_scale_value(c, element);
        let interface = call(c, BE_GET_INSTANCE, &[])?;
        call(c, BE_GET_INTERFACE, &[interface, 4])?;
        // While a script plays the message moves out of the way, unless the option interface's
        // first word has the mode 2 in bits 20..21.
        // The script engine's `cVidEngine::mIsPlaying` (set while a movie plays).
        let vid = script_engine(c).wrapping_add(ScriptEngine::VID_ENGINE);
        let playing = read_vid_engine(c, vid, |v| v.is_playing) != 0;
        let mode = c.lw(OPTIONS) as u32;
        if playing && mode & 0x30_0000 != 0x20_0000 {
            scale[1] = scale[1] * FpuF32(0x3f40_0000);
            position[1] = position[1] - FpuF32(0x4270_0000);
        }
        let mut colour = elem_colour_value(c, element);
        colour[0] = if progress.le(HALF) {
            colour[0] * (progress + progress)
        } else {
            let rest = ONE - progress;
            colour[0] * (rest + rest)
        };
        let font = rd(c, this, 0xb50);
        set_font_shadow_offset(c, font, [TWO; 2]);
        let layer = c.lb(at(data, 0xaf6));
        set_draw_layer(c, layer);
        let align_x = c.lb(at(data, 0xaf4));
        let align_y = c.lb(at(data, 0xaf5));
        lend(c, 0x40, |c, buffer| -> R<_> {
            put_floats(c, buffer, &position);
            put_floats(c, buffer + 0x10, &scale);
            put_floats(c, buffer + 0x20, &colour);
            call(
                c,
                HUD_DRAW_ICON_TEXT,
                &[
                    sx(at(this, 0xb48)),
                    sx(buffer),
                    sx(buffer + 0x10),
                    sx(buffer + 0x20),
                    align_x,
                    align_y,
                ],
            )
            .map(|_| ())
        })
    }

    pub fn hud_draw_option_icon_text_a(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let progress = abi::farg(c, 0);
        let result = hud_draw_option_icon_text(c, abi::arg64(c, 0), abi::arg64(c, 1), progress);
        finish(c, ra, result);
    }
}

/// The entries the orchestrator installs (each has a boundary test below).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_8800, options_init_a, "cFEStateOptions_Init"),
    (
        0x0018_8870,
        options_on_widget_created_a,
        "cFEStateOptions_OnWidgetCreated",
    ),
    (
        0x0018_8980,
        options_on_widget_action_a,
        "cFEStateOptions_OnWidgetAction",
    ),
    (
        0x0018_8c58,
        options_on_input_begin_a,
        "cFEStateOptions_HandleInput",
    ),
    (
        0x0018_8c68,
        options_on_widget_menu_a,
        "cFEStateOptions_OnWidgetNotify",
    ),
    (
        0x0018_8d08,
        options_on_child_event_a,
        "cFEStateOptions_OnChildEvent",
    ),
    (
        0x0018_8e58,
        options_open_reset_popup_a,
        "cFEStateOptions_OpenResetPopup",
    ),
    (
        0x0018_c658,
        options_controller_ctor_a,
        "cFEStateOptionsController_ctor",
    ),
    (
        0x0018_c6a0,
        options_controller_init_a,
        "cFEStateOptionsController_Init",
    ),
    (
        0x0018_c8b8,
        options_controller_shutdown_a,
        "cFEStateOptionsController_Shutdown",
    ),
    (
        0x0018_c910,
        options_controller_on_child_event_a,
        "cFEStateOptionsController_OnChildEvent",
    ),
    (
        0x0018_ca10,
        options_controller_on_widget_action_a,
        "cFEStateOptionsController_OnWidgetAction",
    ),
    (
        0x0018_cce0,
        options_controller_on_widget_notify_a,
        "cFEStateOptionsController_OnWidgetNotify",
    ),
    (
        0x0018_cdb0,
        options_controller_v21_a,
        "cFEStateOptionsController_v21",
    ),
    (
        0x0018_cdc0,
        options_controller_refresh_list_boxes_a,
        "cFEStateOptionsController_RefreshListBoxes",
    ),
    (
        0x0018_cf50,
        options_controller_show_config_text_a,
        "cFEStateOptionsController_ShowConfigText",
    ),
    (
        0x0018_d058,
        options_controller_update_a,
        "cFEStateOptionsController_Update",
    ),
    (
        0x0018_d108,
        options_controller_set_vibration_a,
        "cFEStateOptionsController_SetVibration",
    ),
    (
        0x0019_e3d0,
        rider_preview_ctor_a,
        "FEModule_RiderPreviewCtor",
    ),
    (
        0x0019_e498,
        rider_preview_dtor_a,
        "FEModule_RiderPreviewDtor",
    ),
    (
        0x0019_e538,
        rider_preview_set_visible_a,
        "FEModule_RiderPreviewSetVisible",
    ),
    (
        0x0019_e588,
        rider_preview_request_char_a,
        "FEModule_RiderPreviewRequestChar",
    ),
    (
        0x001d_1128,
        reward_gallery_posters_ctor_a,
        "cFEStateRewardGalleryPosters_ctor",
    ),
    (
        0x001d_1198,
        reward_gallery_posters_get_icon_path_a,
        "cFEStateRewardGalleryPosters_GetIconPath",
    ),
    (
        0x001d_11a8,
        reward_gallery_posters_v26_a,
        "cFEStateRewardGalleryPosters_v26",
    ),
    (
        0x001d_11f8,
        reward_gallery_posters_init_buttons_a,
        "cFEStateRewardGalleryPosters_InitButtons",
    ),
    (
        0x001d_1290,
        reward_gallery_posters_clear_item_flags_a,
        "cFEStateRewardGalleryPosters_ClearItemFlags",
    ),
    (
        0x001d_1928,
        reward_gallery_cheat_chars_ctor_a,
        "cFEStateRewardGalleryCheatChars_ctor",
    ),
    (
        0x001d_1990,
        reward_gallery_cheat_chars_init_buttons_a,
        "cFEStateRewardGalleryCheatChars_InitButtons",
    ),
    (
        0x001d_1a28,
        reward_gallery_cheat_chars_clear_item_flags_a,
        "cFEStateRewardGalleryCheatChars_ClearItemFlags",
    ),
    (
        0x001d_1a60,
        reward_gallery_cheat_chars_v27_a,
        "cFEStateRewardGalleryCheatChars_v27",
    ),
    (0x001d_dee8, options_ctor_2_a, "cFEStateOptions_ctor_2"),
    (0x001d_df20, options_dtor_a, "cFEStateOptions_dtor"),
    (
        0x001d_e080,
        options_controller_ctor_2_a,
        "cFEStateOptionsController_ctor_2",
    ),
    (
        0x001d_e0c0,
        options_controller_dtor_a,
        "cFEStateOptionsController_dtor",
    ),
    (
        0x001d_e0e8,
        options_controller_on_deactivate_a,
        "cFEStateOptionsController_OnDeactivate",
    ),
    (
        0x001e_91d0,
        hud_get_elem_color_rotated_a,
        "HUD_GetElemColorRotated",
    ),
    (0x001e_92a8, hud_layout_icon_text_a, "HUD_LayoutIconText"),
    (0x001e_94e0, hud_set_icon_text_a, "HUD_SetIconText"),
    (0x001e_9540, hud_set_icon_text_w_a, "HUD_SetIconTextW"),
    (0x001f_1338, hud_draw_rect_a, "HUD_DrawRect"),
    (
        0x0021_ea00,
        hud_draw_panel_segment_a,
        "HUD_DrawPanelSegment",
    ),
    (
        0x001f_1b30,
        hud_draw::hud_draw_text_elem_a,
        "HUD_DrawTextElem",
    ),
    (
        0x001f_16c0,
        hud_draw::hud_draw_time_elem_a,
        "HUD_DrawTimeElem",
    ),
    (0x001f_1840, hud_draw::hud_draw_time_a, "HUD_DrawTime"),
    (
        0x0021_f338,
        hud_draw::hud_draw_pip_meter_a,
        "HUD_DrawPipMeter",
    ),
    (
        0x0022_04a0,
        hud_draw::hud_draw_fading_text_a,
        "HUD_DrawFadingText",
    ),
    (
        0x0022_0ad0,
        hud_draw::hud_draw_option_icon_text_a,
        "HUD_DrawOptionIconText",
    ),
    (
        0x001f_bbd8,
        ov_screen_race_pre_on_activate_a,
        "OVScreenRacePre_OnActivate",
    ),
    (
        0x001f_bcc8,
        ov_screen_race_pre_on_deactivate_a,
        "OVScreenRacePre_OnDeactivate",
    ),
    (
        0x001f_bce0,
        ov_screen_race_pre_update_a,
        "OVScreenRacePre_Update",
    ),
    (
        0x0022_1df0,
        ov_screen_race_pre_dtor_a,
        "OVScreenRacePre_dtor",
    ),
    (
        0x0022_1e18,
        ov_screen_race_pre_ctor_a,
        "OVScreenRacePre_ctor",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x0018_8800, options_init_a, "cFEStateOptions_Init"),
    (
        0x0018_8870,
        options_on_widget_created_a,
        "cFEStateOptions_OnWidgetCreated",
    ),
    (
        0x0018_8980,
        options_on_widget_action_a,
        "cFEStateOptions_OnWidgetAction",
    ),
    (
        0x0018_8c58,
        options_on_input_begin_a,
        "cFEStateOptions_HandleInput",
    ),
    (
        0x0018_8c68,
        options_on_widget_menu_a,
        "cFEStateOptions_OnWidgetNotify",
    ),
    (
        0x0018_8d08,
        options_on_child_event_a,
        "cFEStateOptions_OnChildEvent",
    ),
    (
        0x0018_8e58,
        options_open_reset_popup_a,
        "cFEStateOptions_OpenResetPopup",
    ),
    (
        0x0018_c658,
        options_controller_ctor_a,
        "cFEStateOptionsController_ctor",
    ),
    (
        0x0018_c6a0,
        options_controller_init_a,
        "cFEStateOptionsController_Init",
    ),
    (
        0x0018_c8b8,
        options_controller_shutdown_a,
        "cFEStateOptionsController_Shutdown",
    ),
    (
        0x0018_c910,
        options_controller_on_child_event_a,
        "cFEStateOptionsController_OnChildEvent",
    ),
    (
        0x0018_ca10,
        options_controller_on_widget_action_a,
        "cFEStateOptionsController_OnWidgetAction",
    ),
    (
        0x0018_cce0,
        options_controller_on_widget_notify_a,
        "cFEStateOptionsController_OnWidgetNotify",
    ),
    (
        0x0018_cdb0,
        options_controller_v21_a,
        "cFEStateOptionsController_v21",
    ),
    (
        0x0018_cdc0,
        options_controller_refresh_list_boxes_a,
        "cFEStateOptionsController_RefreshListBoxes",
    ),
    (
        0x0018_cf50,
        options_controller_show_config_text_a,
        "cFEStateOptionsController_ShowConfigText",
    ),
    (
        0x0018_d058,
        options_controller_update_a,
        "cFEStateOptionsController_Update",
    ),
    (
        0x0018_d108,
        options_controller_set_vibration_a,
        "cFEStateOptionsController_SetVibration",
    ),
    (
        0x0019_e3d0,
        rider_preview_ctor_a,
        "FEModule_RiderPreviewCtor",
    ),
    (
        0x0019_e498,
        rider_preview_dtor_a,
        "FEModule_RiderPreviewDtor",
    ),
    (
        0x0019_e538,
        rider_preview_set_visible_a,
        "FEModule_RiderPreviewSetVisible",
    ),
    (
        0x0019_e588,
        rider_preview_request_char_a,
        "FEModule_RiderPreviewRequestChar",
    ),
    (
        0x001d_1128,
        reward_gallery_posters_ctor_a,
        "cFEStateRewardGalleryPosters_ctor",
    ),
    (
        0x001d_1198,
        reward_gallery_posters_get_icon_path_a,
        "cFEStateRewardGalleryPosters_GetIconPath",
    ),
    (
        0x001d_11a8,
        reward_gallery_posters_v26_a,
        "cFEStateRewardGalleryPosters_v26",
    ),
    (
        0x001d_11f8,
        reward_gallery_posters_init_buttons_a,
        "cFEStateRewardGalleryPosters_InitButtons",
    ),
    (
        0x001d_1290,
        reward_gallery_posters_clear_item_flags_a,
        "cFEStateRewardGalleryPosters_ClearItemFlags",
    ),
    (
        0x001d_1928,
        reward_gallery_cheat_chars_ctor_a,
        "cFEStateRewardGalleryCheatChars_ctor",
    ),
    (
        0x001d_1990,
        reward_gallery_cheat_chars_init_buttons_a,
        "cFEStateRewardGalleryCheatChars_InitButtons",
    ),
    (
        0x001d_1a28,
        reward_gallery_cheat_chars_clear_item_flags_a,
        "cFEStateRewardGalleryCheatChars_ClearItemFlags",
    ),
    (
        0x001d_1a60,
        reward_gallery_cheat_chars_v27_a,
        "cFEStateRewardGalleryCheatChars_v27",
    ),
    (0x001d_dee8, options_ctor_2_a, "cFEStateOptions_ctor_2"),
    (0x001d_df20, options_dtor_a, "cFEStateOptions_dtor"),
    (
        0x001d_e080,
        options_controller_ctor_2_a,
        "cFEStateOptionsController_ctor_2",
    ),
    (
        0x001d_e0c0,
        options_controller_dtor_a,
        "cFEStateOptionsController_dtor",
    ),
    (
        0x001d_e0e8,
        options_controller_on_deactivate_a,
        "cFEStateOptionsController_OnDeactivate",
    ),
    (
        0x001f_bbd8,
        ov_screen_race_pre_on_activate_a,
        "OVScreenRacePre_OnActivate",
    ),
    (
        0x001f_bcc8,
        ov_screen_race_pre_on_deactivate_a,
        "OVScreenRacePre_OnDeactivate",
    ),
    (
        0x001f_bce0,
        ov_screen_race_pre_update_a,
        "OVScreenRacePre_Update",
    ),
    (
        0x0022_1df0,
        ov_screen_race_pre_dtor_a,
        "OVScreenRacePre_dtor",
    ),
    (
        0x0022_1e18,
        ov_screen_race_pre_ctor_a,
        "OVScreenRacePre_ctor",
    ),
    (
        0x001e_91d0,
        hud_get_elem_color_rotated_a,
        "HUD_GetElemColorRotated",
    ),
    (0x001e_92a8, hud_layout_icon_text_a, "HUD_LayoutIconText"),
    (0x001e_94e0, hud_set_icon_text_a, "HUD_SetIconText"),
    (0x001e_9540, hud_set_icon_text_w_a, "HUD_SetIconTextW"),
    (0x001f_1338, hud_draw_rect_a, "HUD_DrawRect"),
    (
        0x0021_ea00,
        hud_draw_panel_segment_a,
        "HUD_DrawPanelSegment",
    ),
    (
        0x001f_1b30,
        hud_draw::hud_draw_text_elem_a,
        "HUD_DrawTextElem",
    ),
    (
        0x001f_16c0,
        hud_draw::hud_draw_time_elem_a,
        "HUD_DrawTimeElem",
    ),
    (0x001f_1840, hud_draw::hud_draw_time_a, "HUD_DrawTime"),
    (
        0x0021_f338,
        hud_draw::hud_draw_pip_meter_a,
        "HUD_DrawPipMeter",
    ),
    (
        0x0022_04a0,
        hud_draw::hud_draw_fading_text_a,
        "HUD_DrawFadingText",
    ),
    (
        0x0022_0ad0,
        hud_draw::hud_draw_option_icon_text_a,
        "HUD_DrawOptionIconText",
    ),
];

// --- Boundary tests: each candidate against its generated twin ---------------------------------
//
// Every callee (the UI library, the player interface, the string helpers, the other functions of
// the unit) is a gated fake in its override slot: it journals the registers its callee reads (a
// pointer into the live stack window as a marker, a C string or a vertex array the callee is
// handed as the bytes it holds), answers from the call index and the fixture seed, and can
// unwind at a chosen call. Virtual calls go to the hooked `VIRT` target. Fixtures live in this
// unit's data range; the stack window is zeroed so scratch bytes neither side writes read the
// same.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    // This module's private data range, gate word and magic (assignments.json, writer 4).
    const DATA: u32 = 0x014c_0000;
    const GATE: u32 = 0x014c_f000;
    const MAGIC: u32 = 0x4e31_3704;

    const THIS: u32 = DATA;
    const ENGINE_OBJ: u32 = DATA + 0x1000;
    const SCREEN_OBJ: u32 = DATA + 0x1100;
    const OWNER_OBJ: u32 = DATA + 0x1200;
    const OWNER_VT: u32 = DATA + 0x1400;
    const FIRST_VT: u32 = DATA + 0x1800;
    const CONTROLLER_VT: u32 = DATA + 0x1c00;
    const WIDGETS: u32 = DATA + 0x2000;
    const WIDGET_VT: u32 = DATA + 0x3000;
    const STATE_VT: u32 = DATA + 0x3400;
    const CHILD_OBJ: u32 = DATA + 0x3800;
    const ITEM_OBJ: u32 = DATA + 0x3900;
    const IFACE_OBJ: u32 = DATA + 0x3a00;
    const FIRST_OBJ: u32 = DATA + 0x3b00;
    const CONTROLLER_OBJ: u32 = DATA + 0x3c00;
    const APP_OBJ: u32 = DATA + 0x3d00;
    const CTRL_ENTRIES: u32 = DATA + 0x3f00;
    const CTRL_TABLE: u32 = CTRL_ENTRIES - 0x2eec;
    const CHILD_VT: u32 = DATA + 0x4000;
    const ITEM_VT: u32 = DATA + 0x4400;
    const IFACE_VT: u32 = DATA + 0x4800;
    const GOBJ_VT: u32 = DATA + 0x4c00;
    const GOBJ: u32 = DATA + 0x5000;
    const NEW_MEMORY: u32 = DATA + 0x6100;
    const ITEMS_TABLE: u32 = DATA + 0x6900;
    const GAL_ITEM: u32 = DATA + 0x6a00;
    const GAL_NAMES: u32 = DATA + 0x6b00;
    const RACE_OBJ: u32 = DATA + 0x6c00;
    const STRINGS: u32 = DATA + 0x6d00;
    const ANSWERS: u32 = DATA + 0x7000;
    const COUNT: u32 = DATA + 0x7200;
    const UNWIND_AT: u32 = DATA + 0x7204;
    const SEED: u32 = DATA + 0x7208;
    const MODE: u32 = DATA + 0x720c;
    const RESULT: u32 = DATA + 0x7210;
    const JOURNAL: u32 = DATA + 0x8000;
    const RECORD: u32 = 0x80;
    const MAX_CALLS: u32 = 64;
    /// Hud fixtures live above the journal; vertex arrays are journaled at `VERTS`.
    const HUD: u32 = DATA + 0xa000;
    const VERTS: u32 = DATA + 0xe000;
    const VERT_COUNT: u32 = DATA + 0x7214;
    /// Every virtual slot of the fixture's tables points at this hooked, otherwise unused target.
    const VIRT: u32 = 0x0020_0ac0;
    /// What a pointer into the live stack window is journaled as.
    const STACK_MARK: u64 = 0x57ac_0000_0000_0000;
    const GAME_GP: u32 = crate::difftest::GAME_GP;

    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 16)
    }

    fn gp_word(offset: i32) -> u32 {
        GAME_GP.wrapping_add(offset as u32)
    }

    /// The test's `map`: every call is compared as it is.
    fn keep(_c: &mut Cpu, _call: &[u64; 7]) -> fakes::Map {
        fakes::Map::Keep
    }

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

    /// A pointer into the live stack window, marked; anything else as it is.
    fn mark(value: u64) -> u64 {
        let low = value as u32;
        if (difftest::SP - 0x4000..difftest::SP).contains(&low) {
            STACK_MARK
        } else {
            value
        }
    }

    /// Strings and arrays a callee reads through a pointer lane: (target, lane) pairs journaled
    /// as the bytes they point at (up to the terminator, at most 0x30 bytes).
    fn string_lane(target: u32) -> Option<usize> {
        match target {
            0x001c_fdd0 | 0x0020_a6f0 => Some(1),
            _ => None,
        }
    }

    fn registers() -> [usize; 8] {
        [A0, A1, A2, A3, T0, T1, T2, T3]
    }

    /// The journal of one call: the target, the lanes its callee reads (the low word, a stack
    /// pointer as a marker), the string the callee is handed, and for the draw call the vertex
    /// array.
    fn journal(c: &mut Cpu, target: u32, n: u32) {
        let record = JOURNAL + n * RECORD;
        c.bus.write32(record, target);
        c.bus.write32(record + 4, n);
        let mask = lanes(target);
        for (i, register) in registers().into_iter().enumerate() {
            if mask & (1 << i) != 0 {
                let value = mark(c.g[register][0]);
                let value = if value == STACK_MARK {
                    value
                } else {
                    value as u32 as u64
                };
                c.bus.write64(record + 8 + 8 * i as u32, value);
            }
        }
        if let Some(lane) = string_lane(target) {
            let address = c.g[registers()[lane]][0] as u32;
            if (difftest::SP - 0x4000..difftest::SP).contains(&address) {
                for k in 0..0x30u32 {
                    let byte = c.bus.read8(address + k);
                    c.bus.write8(record + 0x48 + k, byte);
                    if byte == 0 {
                        break;
                    }
                }
            }
        }
        if target == VIRT {
            // The draw call: `(this, count, vertices, 0)`; a vertex is 0x30 bytes.
            let count = c.g[A1][0] as u32;
            let address = c.g[A2][0] as u32;
            if (count == 4 || count == 8)
                && (difftest::SP - 0x4000..difftest::SP).contains(&address)
            {
                let slot = c.bus.read32(VERT_COUNT);
                if slot < 8 {
                    c.bus.write32(VERT_COUNT, slot + 1);
                    let base = VERTS + 0x200 * slot;
                    c.bus.write32(base, count);
                    for k in 0..count * 0x30 / 4 {
                        let word = c.bus.read32(address + 4 * k);
                        c.bus.write32(base + 4 + 4 * k, word);
                    }
                }
            }
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNT);
        assert!(n < MAX_CALLS, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        journal(c, target, n);
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let hash = if target == STR_HASH {
            sx(crate::ui_boundaries::str_hash(c, a0 as u32))
        } else {
            0
        };
        fakes::fake_call(c, target);
        let seed = c.bus.read32(SEED);
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        match target {
            STR_HASH => answer = hash,
            OPERATOR_NEW => answer = (NEW_MEMORY + 0x100 * (n % 8)) as u64,
            CREATE_SCREEN => answer = if seed % 5 == 0 { 0 } else { SCREEN_OBJ as u64 },
            FIND_OBJECT => {
                answer = if answer & 3 == 0 {
                    0
                } else {
                    widget(answer as u32) as u64
                }
            }
            BE_GET_INSTANCE => answer = APP_OBJ as u64,
            BE_GET_INTERFACE => answer = IFACE_OBJ as u64,
            SCREEN_LIST_GET => answer = ITEM_OBJ as u64,
            SCREEN_FIND_ANIM => {
                answer =
                    [0xffffu64, 5, 0x1_0000_ffff, 0x12345][(seed as usize / 3 + n as usize) % 4]
            }
            LIST_BOX_GET_SELECTION => {
                answer = [0u64, 1, 2, 0x1_0000_0000][(seed as usize / 2 + n as usize) % 4]
            }
            PLAYER_GET_VIBRATION => {
                answer = [0u64, 1, 0, 0x1_0000_0000][(seed as usize + n as usize) % 4]
            }
            PLAYER_GET_CONTROL_MAP => {
                answer = [0u64, 1, u64::MAX, 2][(seed as usize / 2 + n as usize) % 4]
            }
            POSTERS_COUNT | CHEAT_CHARS_COUNT => {
                answer = [0u64, 1, 3, 4, u64::MAX, 5, 2][(seed as usize + n as usize) % 7]
            }
            ITEM_TABLE => answer = ITEMS_TABLE as u64,
            RACE_INTERFACE_RANK_NAME => {
                answer = [0u64, 1, 2, 0xffff_ffff, 0x7fff_ffff][(seed as usize + n as usize) % 5]
            }
            OPTIONS_APPLY_CHEAT => {
                answer = [0u64, 1, 2, u64::MAX][(seed as usize + n as usize) % 4]
            }
            STRNCPY => {
                // The real copy: up to `n` bytes of the source, zero padded.
                let count = a2 as u32;
                let mut ended = false;
                for k in 0..count.min(0x20) {
                    let byte = if ended { 0 } else { c.bus.read8(a1 as u32 + k) };
                    ended |= byte == 0;
                    c.bus.write8(a0 as u32 + k, byte);
                }
                // The destination, as a marker when it is a stack scratch (the frames differ).
                answer = mark(a0);
            }
            FONT_MEASURE_TEXT_W => {
                // A width that depends on the text pointer and the call index only.
                let width = ((fakes::mix(a1 ^ (n as u64) << 32) & 0x3f) as f32) + 1.0;
                c.f[0] = width.to_bits();
            }
            SPRINTF => {
                // A deterministic formatted string: the number in hex.
                let text = format!("{:x}", a2 as u32);
                for (k, byte) in text.bytes().enumerate() {
                    c.bus.write8(a0 as u32 + k as u32, byte);
                }
                c.bus.write8(a0 as u32 + text.len() as u32, 0);
                // The destination, as a marker when it is a stack scratch (the frames differ).
                answer = mark(a0);
            }
            _ => {}
        }
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn fill_table(c: &mut Cpu, base: u32, seed: u32) {
        for slot in (0..0x400u32).step_by(8) {
            let delta = [0i16, 4, -4, 8][((seed + slot / 8) % 4) as usize];
            c.bus.write16(base + slot, delta as u16);
            c.bus.write32(base + slot + 4, VIRT);
        }
    }

    fn fill_random(c: &mut Cpu, rng: &mut difftest::Rng, base: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            c.bus.write32(base + offset, rng.next_u32());
        }
    }

    fn hash_of(c: &mut Cpu, string: u32) -> u64 {
        sx(crate::ui_boundaries::str_hash(c, string))
    }

    fn put_string(c: &mut Cpu, address: u32, text: &str) {
        for (i, byte) in text.bytes().enumerate() {
            c.bus.write8(address + i as u32, byte);
        }
        c.bus.write8(address + text.len() as u32, 0);
    }

    /// The widget name hashes an entry compares against (the string addresses).
    fn names(entry: u32) -> Vec<u32> {
        match entry {
            0x0018_8870 => vec![
                la(0x004a_0000, 0x14f8),
                la(0x004a_0000, 0x1500),
                la(0x004a_0000, 0x1508),
                la(0x004a_0000, 0x1510),
                la(0x004a_0000, 0x1518),
                la(0x004a_0000, 0x1520),
                la(0x004a_0000, 0x1528),
                la(0x004a_0000, 0x1530),
            ],
            0x0018_8980 => vec![la(0x004a_0000, 0x1520), la(0x004a_0000, 0x1530)],
            0x0018_8c68 => vec![la(0x004a_0000, 0x1530)],
            0x0018_ca10 => vec![
                la(0x004a_0000, 0x1568),
                la(0x004a_0000, 0x1570),
                la(0x004a_0000, 0x15c8),
                la(0x004a_0000, 0x1578),
            ],
            _ => Vec::new(),
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3704_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        // Zero the stack window: scratch bytes neither side writes read the same.
        for k in (0..0x4000u32).step_by(4) {
            c.bus.write32(difftest::SP - 0x4000 + k, 0);
        }
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(MODE, 0);
        c.bus.write32(VERT_COUNT, 0);
        c.bus
            .write32(UNWIND_AT, if seed < 16 { u32::MAX } else { seed % 12 });
        // Random contents, then the structure the candidates walk.
        fill_random(c, &mut rng, THIS, 0x1000);
        for k in 0..16 {
            fill_random(c, &mut rng, widget(k), 0x100);
            c.bus.write32(widget(k) + 8, WIDGET_VT);
            c.bus
                .write8(widget(k) + 0x95, [2u8, 0, 3, 2][((seed + k) % 4) as usize]);
        }
        for object in [
            ENGINE_OBJ,
            SCREEN_OBJ,
            OWNER_OBJ,
            CHILD_OBJ,
            ITEM_OBJ,
            IFACE_OBJ,
            FIRST_OBJ,
            CONTROLLER_OBJ,
            APP_OBJ,
            ITEMS_TABLE,
            GAL_ITEM,
            RACE_OBJ,
        ] {
            fill_random(c, &mut rng, object, 0x100);
        }
        fill_random(c, &mut rng, GOBJ, 0x1100);
        for (table, offset) in [
            (WIDGET_VT, 0),
            (STATE_VT, 1),
            (OWNER_VT, 2),
            (CHILD_VT, 3),
            (ITEM_VT, 4),
            (IFACE_VT, 5),
            (GOBJ_VT, 6),
            (FIRST_VT, 7),
            (CONTROLLER_VT, 8),
        ] {
            fill_table(c, table, seed + offset);
        }
        for n in 0..64u32 {
            let value: u64 = match rng.next_u32() % 10 {
                0 | 1 => 0,
                2 => 1,
                3 => 2,
                4 | 5 => widget(rng.next_u32()) as u64,
                6 => wide(
                    [THIS, ENGINE_OBJ, OWNER_OBJ][(rng.next_u32() % 3) as usize],
                    rng.next_u32(),
                ),
                7 => 0x18,
                8 => u64::MAX,
                _ => 0x1_0000_0000 | rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        // The common structure: the state object, its engine, screen and owner.
        c.bus.write32(THIS + 0x08, STATE_VT);
        c.bus.write32(THIS + 0x10, ENGINE_OBJ);
        c.bus.write32(THIS + 0x20, OWNER_OBJ);
        c.bus.write32(THIS + 0x40, SCREEN_OBJ);
        c.bus.write32(OWNER_OBJ, OWNER_VT);
        c.bus.write32(OWNER_OBJ + 8, OWNER_VT);
        c.bus.write32(ENGINE_OBJ, FIRST_OBJ);
        c.bus.write32(FIRST_OBJ + 4, FIRST_VT);
        c.bus
            .write32(ENGINE_OBJ + 0x14, [0, OWNER_OBJ][(seed as usize / 2) % 2]);
        c.bus.write32(gp_word(0x2968), OWNER_VT);
        c.bus.write32(CHILD_OBJ + 8, CHILD_VT);
        c.bus.write32(ITEM_OBJ + 8, ITEM_VT);
        c.bus.write32(IFACE_OBJ + 0xc, IFACE_VT);
        c.bus.write32(CONTROLLER_OBJ, CONTROLLER_VT);
        c.bus.write32(gp_word(-0x854), GOBJ);
        c.bus.write32(GOBJ + 0x10d8, GOBJ_VT);
        c.bus.write32(
            gp_word(-0x204),
            [0, RACE_OBJ, RACE_OBJ, RACE_OBJ][seed as usize % 4],
        );
        c.bus.write32(
            gp_word(-0x850),
            [0, CTRL_TABLE, CTRL_TABLE, CTRL_TABLE][(seed as usize / 4) % 4],
        );
        for motor in 0..8u32 {
            c.bus.write32(CTRL_ENTRIES + 4 * motor, CONTROLLER_OBJ);
        }
        c.bus.write32(CTRL_ENTRIES - 4, CONTROLLER_OBJ);
        c.bus.write32(CTRL_ENTRIES - 8, CONTROLLER_OBJ);
        put_string(c, STRINGS, "TEXT_A");
        put_string(c, STRINGS + 0x20, "TEXT_B");
        c.bus.write32(gp_word(-0x1b34), STRINGS);
        c.bus.write32(gp_word(-0x1b30), STRINGS + 0x20);
        // The option flag words (popup open, changed, and the three others).
        for (k, offset) in [-0x1c10, -0x1c14, -0x1c18, -0x1c1c, -0x1c20]
            .into_iter()
            .enumerate()
        {
            let value = [0u32, 0, 1, 2][((seed >> (k as u32)) % 4) as usize];
            c.bus.write32(gp_word(offset), value);
        }
        c.bus.write32(la(0x0053_0000, 0x5c11) & !3, rng.next_u32());
        c.bus.write8(
            la(0x0053_0000, 0x5c11),
            [2u8, 2, 3, 0, 2][seed as usize % 5],
        );
        c.bus.write32(ITEMS_TABLE + 0x14, GAL_ITEM);
        c.bus.write32(ITEMS_TABLE + 0x28, GAL_ITEM + 0x40);
        // Gallery items: a name string at `+4` and `+8`.
        put_string(c, GAL_NAMES, "poster_a");
        put_string(c, GAL_NAMES + 0x20, "ab");
        c.bus.write32(GAL_ITEM + 4, GAL_NAMES);
        c.bus
            .write32(GAL_ITEM + 8, GAL_NAMES + [0, 0x20][(seed as usize / 2) % 2]);
        for slot in 0..0x30u32 {
            c.bus.write32(THIS + 0xa28 + 4 * slot, GAL_ITEM);
        }
        // The widget the entry's item argument names: its hash.
        let candidates = names(entry);
        let mut hash = rng.next_u32() as u64;
        if !candidates.is_empty() {
            let k = seed as usize % (candidates.len() + 2);
            if k < candidates.len() {
                hash = hash_of(c, candidates[k]);
            }
        }
        c.bus.write32(ITEM_OBJ + 0x38, hash as u32);
        c.bus.write32(widget(0) + 0x38, hash as u32);
        c.bus.write32(ITEM_OBJ + 0x18, rng.next_u32());
        // Per-entry fields and registers.
        let flags = [0u64, 1, 2, 3, 0x1_0000_0001, u64::MAX][seed as usize % 6];
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        let (mut a0, mut a1, mut a2, mut a3, mut t0) = (
            wide(THIS, seed),
            random,
            random.rotate_left(17),
            random.rotate_left(33),
            random.rotate_left(5),
        );
        match entry {
            0x0018_8870 => a1 = wide(ITEM_OBJ, seed),
            0x0018_8980 | 0x0018_ca10 => {
                a1 = [wide(ITEM_OBJ, seed), 0, wide(ITEM_OBJ, seed + 1)][(seed as usize / 3) % 3];
                a2 = [5u64, 6, 0xd, 7, 9, 8, 4, 0x1_0000_0005, u64::MAX, 0x15][seed as usize % 10];
                c.bus
                    .write32(THIS + 0x48, [0, 1, 0, 3][(seed as usize / 5) % 4]);
                c.bus.write32(THIS + 0x1c, rng.next_u32());
                c.bus
                    .write32(THIS + 0x50, [0, CHILD_OBJ][(seed as usize / 7) % 2]);
                c.bus.write8(THIS + 0x15, rng.next_u32() as u8);
            }
            0x0018_8c58 => a1 = wide(ITEM_OBJ, seed),
            0x0018_8c68 => {
                a1 = wide(CHILD_OBJ, seed);
                a2 = [6u64, 7, 8, 9, 5, 10, 0x1_0000_0006, u64::MAX, 0, 12][seed as usize % 10];
                c.bus
                    .write32(THIS + 0x4c, [0, 1, 0xffff_ffff, 4][(seed as usize / 3) % 4]);
            }
            0x0018_8d08 | 0x0018_c910 => {
                a1 = wide(CHILD_OBJ, seed);
                a2 = [0x15u64, 0x16, 0x14, 0x17, 0x1_0000_0016, u64::MAX, 0, 6][seed as usize % 8];
                let name = la(0x0046_0000, -0x22e0);
                let hashed = hash_of(c, name);
                let field = [hashed as u32, rng.next_u32()][(seed as usize / 3) % 2];
                c.bus.write32(CHILD_OBJ + 0xc, field);
                c.bus.write32(CHILD_OBJ + 0x40, SCREEN_OBJ);
            }
            0x0018_cce0 => {
                a1 = wide(CHILD_OBJ, seed);
                a2 = [5u64, 6, 9, 7, 8, 4, 0x1_0000_0005, u64::MAX, 3, 10][seed as usize % 10];
                c.bus.write8(
                    CHILD_OBJ + 0x95,
                    [2u8, 3, 0, 5, 2, 3][(seed as usize / 2) % 6],
                );
            }
            0x0018_cdb0 => a2 = [0u64, 1, 0x1_0000_0000, u64::MAX, 0x100][seed as usize % 5],
            0x0018_cf50 => a1 = [0u64, 1, 2, 0x1_0000_0001, u64::MAX][seed as usize % 5],
            0x0018_d108 => {
                a1 =
                    [0u64, 1, 0x1_0000_0001, 0xff, 0x80, 0x7f, u64::MAX, 0xfffe][seed as usize % 8];
                let strengths = [0.0f32, 0.5, 1.0, 3.0, 8.5, -1.0, 100.0, 255.0, 0.001];
                let strength = strengths[seed as usize % 9];
                let duration = strengths[(seed as usize / 3 + 2) % 9];
                c.f[12] = strength.to_bits();
                c.f[13] = duration.to_bits();
                for k in 0..4u32 {
                    c.bus.write32(CONTROLLER_OBJ + 0x40 + 4 * k, rng.next_u32());
                }
            }
            0x0019_e498 => {
                a1 = flags;
                for slot in 0..256u32 {
                    // At most sixteen releases (the fixture bounds its calls).
                    let id = if slot < 16 {
                        [0xffff_ffffu32, 0, 5, 0x7fff_ffff, 0x8000_0000]
                            [(rng.next_u32() % 5) as usize]
                    } else {
                        0xffff_ffff
                    };
                    c.bus.write32(THIS + 0x1c + 0xc * slot, id);
                }
            }
            0x0019_e538 => {
                a1 = [0u64, 1, 2, 0x1_0000_0000, u64::MAX][seed as usize % 5];
                for field in [0xcc0u32, 0xcb8, 0xcb4] {
                    c.bus
                        .write32(THIS + field, [0u32, 1, 7][((seed >> 2) % 3) as usize]);
                }
                c.bus.write32(
                    THIS + 0xcd4,
                    [0u32, 0xffff_ffff, 5, 0x8000_0000][(seed as usize / 5) % 4],
                );
                c.bus
                    .write32(THIS + [0xcc0, 0xcb8, 0xcb4][(seed as usize / 3) % 3], 0);
            }
            0x0019_e588 => {
                let item = [0u64, 1, 5, 9, 10, 0xffff_ffff, 0x1_0000_0005][seed as usize % 7];
                a1 = item;
                a2 = [0u64, 1, 2, 0x1_0000_0000][(seed as usize / 2) % 4];
                let current =
                    [item as u32, item as u32, 3, item as u32 ^ 1][(seed as usize / 3) % 4];
                c.bus.write32(THIS, current);
                c.bus.write32(
                    THIS + 0x10,
                    [0u32, 1, 0, 0xffff_ffff][(seed as usize / 4) % 4],
                );
                c.bus
                    .write32(THIS + 0xcb8, [0u32, 1][(seed as usize / 5) % 2]);
                c.bus
                    .write32(THIS + 0xcb4, [1u32, 0, 1, 2][(seed as usize / 7) % 4]);
                c.bus
                    .write32(THIS + 0xcc4, [0u32, 1, 3][(seed as usize / 9) % 3]);
                c.bus
                    .write32(THIS + 0xcc8, [0u32, 1, 0, 2][(seed as usize / 11) % 4]);
                c.bus.write32(
                    THIS + 0xcd4,
                    [0xffff_ffffu32, 0, 7, 0x8000_0000][(seed as usize / 13) % 4],
                );
            }
            0x001d_1128 | 0x001d_1928 => {
                a2 = [0u64, 1, 0x80, 0xff, 0x1_0000_007f, 0x17f][seed as usize % 6]
            }
            0x001d_11a8 | 0x001d_1a60 => a1 = [0u64, 1, 5, 0x1_0000_0002, 0x20][seed as usize % 5],
            0x001e_91d0 => {
                fill_random(c, &mut rng, HUD, 0x200);
                a1 = (HUD + 0x100) as u64;
                a0 = HUD as u64;
            }
            0x001e_94e0 | 0x001e_9540 => {
                fill_random(c, &mut rng, HUD, 0x800);
                a0 = HUD as u64;
                a1 = (HUD + 0x600) as u64;
                a3 = (HUD + 0x700 + (seed % 2)) as u64;
            }
            0x001e_92a8 => hud_layout_fixture(c, &mut rng, seed),
            0x001f_1338 => hud_rect_fixture(c, &mut rng, seed, &mut a1, &mut a2, &mut a3, &mut t0),
            0x0021_ea00 => hud_panel_fixture(c, &mut rng, seed, &mut a1, &mut a2),
            _ => {}
        }
        c.g[A0][0] = a0;
        c.g[A1][0] = a1;
        c.g[A2][0] = a2;
        c.g[A3][0] = a3;
        c.g[T0][0] = t0;
    }

    fn put_wide(c: &mut Cpu, address: u32, text: &str) {
        let mut at = address;
        for ch in text.chars() {
            c.bus.write16(at, ch as u16);
            at += 2;
        }
        c.bus.write16(at, 0);
    }

    fn put_float(c: &mut Cpu, address: u32, value: f32) {
        c.bus.write32(address, value.to_bits());
    }

    /// `HUD_LayoutIconText`: a text object at `HUD`, its font at `HUD + 0x400` and the icon table.
    fn hud_layout_fixture(c: &mut Cpu, rng: &mut difftest::Rng, seed: u32) {
        fill_random(c, rng, HUD, 0x200);
        fill_random(c, rng, HUD + 0x400, 0x100);
        c.bus.write32(HUD + 8, HUD + 0x400);
        put_float(c, HUD + 0x10, [0.5f32, 1.0, 2.0, 1.5][seed as usize % 4]);
        put_float(c, HUD + 0x14, [1.0f32, 0.75, 2.0][(seed as usize / 4) % 3]);
        put_float(
            c,
            HUD + 0x400 + 0x30,
            [1.0f32, 2.0, 0.5][(seed as usize / 2) % 3],
        );
        put_float(
            c,
            HUD + 0x400 + 0x34,
            [1.0f32, 1.25, 3.0][(seed as usize / 3) % 3],
        );
        c.bus.write32(
            HUD + 0x400 + 0x14,
            [20u32, 8, 33, 0][(seed as usize / 5) % 4],
        );
        let templates = [
            "",
            "AB",
            "@icon",
            "A@icon B",
            "@x tail",
            "AB@icon CD@x E",
            "@zz",
            "@",
            "A@x",
        ];
        put_wide(c, HUD + 0x4c, templates[seed as usize % templates.len()]);
        // The icon table: two icons and the terminator.
        put_string(c, STRINGS + 0x100, "icon");
        put_string(c, STRINGS + 0x110, "x");
        let first = hash_of(c, STRINGS + 0x100) as u32;
        let second = hash_of(c, STRINGS + 0x110) as u32;
        let table = la(0x004d_0000, -0x7680);
        c.bus.write32(table, first);
        put_float(c, table + 0xc, 10.0);
        put_float(c, table + 0x10, [12.0f32, 1.0][(seed as usize / 7) % 2]);
        c.bus.write32(table + 0x24, second);
        put_float(c, table + 0x24 + 0xc, 3.0);
        put_float(c, table + 0x24 + 0x10, 20.0);
        c.bus.write32(table + 0x48, 0);
    }

    /// `HUD_DrawRect`: position, size, scale and colour vectors and the graphics state.
    fn hud_rect_fixture(
        c: &mut Cpu,
        rng: &mut difftest::Rng,
        seed: u32,
        pos: &mut u64,
        size: &mut u64,
        scale: &mut u64,
        color: &mut u64,
    ) {
        let values = [0.0f32, 1.0, 0.5, 100.0, 255.0, -3.0, 0.25, 640.0, 1.5];
        let pick = |k: usize| values[(seed as usize + k * 7) % values.len()];
        *pos = (HUD + 0x100) as u64;
        *size = (HUD + 0x110) as u64;
        *scale = (HUD + 0x120) as u64;
        *color = (HUD + 0x130) as u64;
        for k in 0..2u32 {
            put_float(c, HUD + 0x100 + 4 * k, pick(k as usize));
            put_float(c, HUD + 0x110 + 4 * k, pick(k as usize + 2));
            put_float(c, HUD + 0x120 + 4 * k, pick(k as usize + 4));
        }
        for k in 0..4u32 {
            let value = [0.0f32, 1.0, 0.5, 0.2, 1.2, -0.1, 0.999][(rng.next_u32() % 7) as usize];
            put_float(c, HUD + 0x130 + 4 * k, value);
        }
        c.bus.write32(GOBJ + 0xe84, HUD + 0x300);
        c.bus.write32(HUD + 0x300 + 0x10, rng.next_u32());
    }

    /// `HUD_DrawPanelSegment`: a colour and a position, the size in `f12`/`f13` (heights below,
    /// at and above 72: four or eight vertices) and the texture rectangle in `f14..f17`.
    fn hud_panel_fixture(
        c: &mut Cpu,
        rng: &mut difftest::Rng,
        seed: u32,
        colour: &mut u64,
        pos: &mut u64,
    ) {
        *colour = (HUD + 0x100) as u64;
        *pos = (HUD + 0x120) as u64;
        for k in 0..4u32 {
            let value = [0.0f32, 1.0, 0.5, 0.2, 1.2, -0.1, 0.999][(rng.next_u32() % 7) as usize];
            put_float(c, HUD + 0x100 + 4 * k, value);
        }
        for k in 0..2u32 {
            put_float(c, HUD + 0x120 + 4 * k, (rng.next_u32() % 640) as f32 / 2.0);
        }
        c.f[12] = ((rng.next_u32() % 400) as f32 / 2.0).to_bits();
        c.f[13] = match seed % 4 {
            0 => 72.0f32.to_bits(),
            1 => ((rng.next_u32() % 72) as f32).to_bits(),
            _ => (72.5 + (rng.next_u32() % 300) as f32).to_bits(),
        };
        for register in 14..18 {
            c.f[register] = ((rng.next_u32() % 1000) as f32 / 500.0).to_bits();
        }
        c.bus.write32(GOBJ + 0xe84, HUD + 0x300);
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary_mapped(new, $seeds, &|c, seed| setup(c, seed, $entry), keep, &[]);
            }
        };
    }
    // Every guest callee of the candidates: the callees answer from a per-seed table.
    fake_slots!(
        (
            fake_00145bd8,
            s01,
            OVERRIDE_00145BD8,
            f_00145bd8__generated,
            0x0014_5bd8
        ),
        (
            fake_00146e98,
            s01,
            OVERRIDE_00146E98,
            f_00146e98__generated,
            0x0014_6e98
        ),
        (
            fake_001474e8,
            s01,
            OVERRIDE_001474E8,
            f_001474e8__generated,
            0x0014_74e8
        ),
        (
            fake_00147528,
            s01,
            OVERRIDE_00147528,
            f_00147528__generated,
            0x0014_7528
        ),
        (
            fake_00147618,
            s01,
            OVERRIDE_00147618,
            f_00147618__generated,
            0x0014_7618
        ),
        (
            fake_00147658,
            s01,
            OVERRIDE_00147658,
            f_00147658__generated,
            0x0014_7658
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
            fake_001572b0,
            s01,
            OVERRIDE_001572B0,
            f_001572b0__generated,
            0x0015_72b0
        ),
        (
            fake_00157370,
            s01,
            OVERRIDE_00157370,
            f_00157370__generated,
            0x0015_7370
        ),
        (
            fake_0015a478,
            s01,
            OVERRIDE_0015A478,
            f_0015a478__generated,
            0x0015_a478
        ),
        (
            fake_00187d38,
            s02,
            OVERRIDE_00187D38,
            f_00187d38__generated,
            0x0018_7d38
        ),
        (
            fake_00188e58,
            s02,
            OVERRIDE_00188E58,
            f_00188e58__generated,
            0x0018_8e58
        ),
        (
            fake_0018cdc0,
            s02,
            OVERRIDE_0018CDC0,
            f_0018cdc0__generated,
            0x0018_cdc0
        ),
        (
            fake_0018cf50,
            s02,
            OVERRIDE_0018CF50,
            f_0018cf50__generated,
            0x0018_cf50
        ),
        (
            fake_0018d108,
            s02,
            OVERRIDE_0018D108,
            f_0018d108__generated,
            0x0018_d108
        ),
        (
            fake_0019eba0,
            s03,
            OVERRIDE_0019EBA0,
            f_0019eba0__generated,
            0x0019_eba0
        ),
        (
            fake_001cb030,
            s04,
            OVERRIDE_001CB030,
            f_001cb030__generated,
            0x001c_b030
        ),
        (
            fake_001cb418,
            s04,
            OVERRIDE_001CB418,
            f_001cb418__generated,
            0x001c_b418
        ),
        (
            fake_001ccf00,
            s04,
            OVERRIDE_001CCF00,
            f_001ccf00__generated,
            0x001c_cf00
        ),
        (
            fake_001ce3c8,
            s04,
            OVERRIDE_001CE3C8,
            f_001ce3c8__generated,
            0x001c_e3c8
        ),
        (
            fake_001ceea0,
            s04,
            OVERRIDE_001CEEA0,
            f_001ceea0__generated,
            0x001c_eea0
        ),
        (
            fake_001cfdd0,
            s04,
            OVERRIDE_001CFDD0,
            f_001cfdd0__generated,
            0x001c_fdd0
        ),
        (
            fake_001e92a8,
            s04,
            OVERRIDE_001E92A8,
            f_001e92a8__generated,
            0x001e_92a8
        ),
        (
            fake_0020a6f0,
            s05,
            OVERRIDE_0020A6F0,
            f_0020a6f0__generated,
            0x0020_a6f0
        ),
        (
            fake_0020e900,
            s05,
            OVERRIDE_0020E900,
            f_0020e900__generated,
            0x0020_e900
        ),
        (
            fake_002c2508,
            s08,
            OVERRIDE_002C2508,
            f_002c2508__generated,
            0x002c_2508
        ),
        (
            fake_002c2540,
            s08,
            OVERRIDE_002C2540,
            f_002c2540__generated,
            0x002c_2540
        ),
        (
            fake_00317670,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_00317d70,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            0x0031_7d70
        ),
        (
            fake_00317e50,
            s10,
            OVERRIDE_00317E50,
            f_00317e50__generated,
            0x0031_7e50
        ),
        (
            fake_003921f0,
            s12,
            OVERRIDE_003921F0,
            f_003921f0__generated,
            0x0039_21f0
        ),
        (
            fake_00397870,
            s13,
            OVERRIDE_00397870,
            f_00397870__generated,
            0x0039_7870
        ),
        (
            fake_00397cc0,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            fake_00398380,
            s13,
            OVERRIDE_00398380,
            f_00398380__generated,
            0x0039_8380
        ),
        (
            fake_0039a568,
            s13,
            OVERRIDE_0039A568,
            f_0039a568__generated,
            0x0039_a568
        ),
        (
            fake_0039a738,
            s13,
            OVERRIDE_0039A738,
            f_0039a738__generated,
            0x0039_a738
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
            fake_0039e318,
            s13,
            OVERRIDE_0039E318,
            f_0039e318__generated,
            0x0039_e318
        ),
        (
            fake_0039e390,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            0x0039_e390
        ),
        (
            fake_0039e4a0,
            s13,
            OVERRIDE_0039E4A0,
            f_0039e4a0__generated,
            0x0039_e4a0
        ),
        (
            fake_0039e4c0,
            s13,
            OVERRIDE_0039E4C0,
            f_0039e4c0__generated,
            0x0039_e4c0
        ),
        (
            fake_0039e510,
            s13,
            OVERRIDE_0039E510,
            f_0039e510__generated,
            0x0039_e510
        ),
        (
            fake_0039f290,
            s13,
            OVERRIDE_0039F290,
            f_0039f290__generated,
            0x0039_f290
        ),
        (
            fake_0039f400,
            s13,
            OVERRIDE_0039F400,
            f_0039f400__generated,
            0x0039_f400
        ),
        (
            fake_003a1000,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            0x003a_1000
        ),
        (
            fake_00416ce0,
            s15,
            OVERRIDE_00416CE0,
            f_00416ce0__generated,
            0x0041_6ce0
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
        (
            fake_virtual,
            s05,
            OVERRIDE_00200AC0,
            f_00200ac0__generated,
            VIRT
        ),
    );
    /// The registers a callee reads (`argreads.py`: READ), as a bit mask over a0..a3, t0..t3.
    fn lanes(target: u32) -> u32 {
        match target {
            0x0014_5bd8 => 0b0000_0001,
            0x0014_6e98 => 0b0000_0010,
            0x0014_74e8 => 0b0000_0010,
            0x0014_7528 => 0b0000_0110,
            0x0014_7618 => 0b0000_0010,
            0x0014_7658 => 0b0000_0110,
            0x0018_7d38 => 0b0000_0001,
            0x0018_8e58 => 0b0000_0001,
            0x0018_cdc0 => 0b0000_0001,
            0x0018_cf50 => 0b0000_0011,
            0x0018_d108 => 0b0000_0010,
            0x0019_eba0 => 0b0000_0001,
            0x001c_b030 => 0b0001_1111,
            0x001c_b418 => 0b0000_0011,
            0x001c_cf00 => 0b0000_0011,
            0x001c_e3c8 => 0b0000_1111,
            0x001c_eea0 => 0b0001_1111,
            0x001c_fdd0 => 0b0000_0011,
            0x001e_92a8 => 0b0000_0001,
            0x0020_a6f0 => 0b0000_0111,
            0x0020_e900 => 0b0000_0001,
            0x002c_2508 => 0b0000_0011,
            0x002c_2540 => 0b0000_0011,
            0x0031_7670 => 0b0000_0001,
            0x0031_7d70 => 0b0000_1101,
            0x0031_7e50 => 0b0000_0001,
            0x0039_21f0 => 0b0000_1111,
            0x0039_7870 => 0b0000_0011,
            0x0039_7cc0 => 0b0000_1111,
            0x0039_8380 => 0b0000_0011,
            0x0039_a568 => 0b0000_0111,
            0x0039_a738 => 0b0000_0001,
            0x0039_c778 => 0b0000_0011,
            0x0039_c870 => 0b0000_0111,
            0x0039_d860 => 0b0000_0011,
            0x0039_e2a0 => 0b0000_0011,
            0x0039_e318 => 0b0000_0111,
            0x0039_e390 => 0b0000_0011,
            0x0039_e4a0 => 0b0000_0001,
            0x0039_e4c0 => 0b0000_0001,
            0x0039_e510 => 0b0000_0001,
            0x0039_f290 => 0b0000_0011,
            0x0039_f400 => 0b0000_0011,
            0x003a_1000 => 0b0000_0011,
            0x0041_6ce0 => 0b0000_0111,
            0x0041_7828 => 0b0000_0111,
            _ => 0,
        }
    }
    boundary_test!(
        options_init_boundary,
        0x0018_8800,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_init_a,
        48
    );
    boundary_test!(
        options_on_widget_created_boundary,
        0x0018_8870,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_on_widget_created_a,
        64
    );
    boundary_test!(
        options_on_widget_action_boundary,
        0x0018_8980,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_on_widget_action_a,
        160
    );
    boundary_test!(
        options_on_input_begin_boundary,
        0x0018_8c58,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_on_input_begin_a,
        16
    );
    boundary_test!(
        options_on_widget_menu_boundary,
        0x0018_8c68,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_on_widget_menu_a,
        96
    );
    boundary_test!(
        options_on_child_event_boundary,
        0x0018_8d08,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_on_child_event_a,
        96
    );
    boundary_test!(
        options_open_reset_popup_boundary,
        0x0018_8e58,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_open_reset_popup_a,
        32
    );
    boundary_test!(
        options_controller_ctor_boundary,
        0x0018_c658,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_ctor_a,
        32
    );
    boundary_test!(
        options_controller_init_boundary,
        0x0018_c6a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_init_a,
        64
    );
    boundary_test!(
        options_controller_shutdown_boundary,
        0x0018_c8b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_shutdown_a,
        32
    );
    boundary_test!(
        options_controller_on_child_event_boundary,
        0x0018_c910,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_on_child_event_a,
        96
    );
    /// Typed only: the trial of the vibration motor lasts a second at any rate.
    #[test]
    fn options_vibration_trial_follows_the_rate() {
        let counter = |hz: u32, seed: u32| {
            let mut c = difftest::fresh();
            setup(&mut c, seed, 0x0018_ca10);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            c.bus.write32(THIS + opt::COUNT_0, 0x7777);
            let item = widget(0) as u64;
            options_vibration_changed(
                &mut c,
                THIS as u64,
                item,
                IFACE_OBJ as u64,
                0,
                opt::COUNT_0,
                1,
            )
            .unwrap();
            c.bus.read32(THIS + opt::COUNT_0)
        };
        let on: Vec<u32> = (0..8).filter(|&s| counter(60, s) != 0x7777).collect();
        assert!(!on.is_empty());
        for seed in on {
            for hz in [60, 120, 240] {
                assert_eq!(counter(hz, seed), hz, "seed {seed}");
            }
        }
    }

    boundary_test!(
        options_controller_on_widget_action_boundary,
        0x0018_ca10,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_on_widget_action_a,
        160
    );
    boundary_test!(
        options_controller_on_widget_notify_boundary,
        0x0018_cce0,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_on_widget_notify_a,
        96
    );
    boundary_test!(
        options_controller_v21_boundary,
        0x0018_cdb0,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_v21_a,
        16
    );
    boundary_test!(
        options_controller_show_config_text_boundary,
        0x0018_cf50,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_show_config_text_a,
        64
    );
    /// The old side runs the real `UIListBox_FindItemByValue` / `SetSelection` (generated); the
    /// typed side does the lookup in Rust, so those two calls are not compared.
    fn drop_list_calls(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x0039_a768 | 0x0039_a7a8 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    /// Real list boxes behind the first thirteen widgets: an entry count (zero to four, so
    /// `SetSelection` both takes and refuses an index), a stale selection byte and entry data
    /// words that the player interface's answers (0, 1, 2, -1) match or miss.
    fn list_boxes(c: &mut Cpu, seed: u32) {
        for k in 0..13u32 {
            let list = widget(k);
            c.bus.write8(list + list_box::COUNT, ((seed + k) % 5) as u8);
            c.bus.write8(list + list_box::SELECTED, 7);
            for i in 0..4u32 {
                let word = [0u32, 1, 2, 0xffff_ffff, 5][((seed / 3 + k + 2 * i) % 5) as usize];
                c.bus.write32(
                    list + list_box::ENTRY_DATA + i * list_box::ENTRY_STRIDE,
                    word,
                );
            }
        }
    }

    /// `cFEStateOptionsController_RefreshListBoxes`: each of the four list boxes present or
    /// missing, a key found at some index, at the first entry or not at all (the old body then
    /// selects through an unwritten stack byte, the typed code keeps the selection), the pad mapping
    /// zero or not. `v0` is not compared (the old body leaves the last call's).
    #[test]
    fn options_controller_refresh_list_boxes_boundary() {
        fakes::boundary_mapped(
            options_controller_refresh_list_boxes_a,
            96,
            &|c, seed| {
                setup(c, seed, 0x0018_cdc0);
                list_boxes(c, seed);
                // The old frame's four index bytes: a miss selects an entry no list has.
                c.bus.write32(difftest::SP - 0x50, u32::MAX);
            },
            drop_list_calls,
            &[],
        );
    }
    boundary_test!(
        options_controller_update_boundary,
        0x0018_d058,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_update_a,
        96
    );
    boundary_test!(
        options_controller_set_vibration_boundary,
        0x0018_d108,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_set_vibration_a,
        128
    );
    boundary_test!(
        rider_preview_ctor_boundary,
        0x0019_e3d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_ctor_a,
        16
    );
    boundary_test!(
        rider_preview_dtor_boundary,
        0x0019_e498,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_dtor_a,
        48
    );
    boundary_test!(
        rider_preview_set_visible_boundary,
        0x0019_e538,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_set_visible_a,
        64
    );
    boundary_test!(
        rider_preview_request_char_boundary,
        0x0019_e588,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_request_char_a,
        160
    );
    boundary_test!(
        reward_gallery_posters_ctor_boundary,
        0x001d_1128,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_posters_ctor_a,
        48
    );
    boundary_test!(
        reward_gallery_posters_get_icon_path_boundary,
        0x001d_1198,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_posters_get_icon_path_a,
        16
    );
    boundary_test!(
        reward_gallery_posters_v26_boundary,
        0x001d_11a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_posters_v26_a,
        48
    );
    boundary_test!(
        reward_gallery_posters_init_buttons_boundary,
        0x001d_11f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_posters_init_buttons_a,
        64
    );
    boundary_test!(
        reward_gallery_posters_clear_item_flags_boundary,
        0x001d_1290,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_posters_clear_item_flags_a,
        16
    );
    boundary_test!(
        reward_gallery_cheat_chars_ctor_boundary,
        0x001d_1928,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_cheat_chars_ctor_a,
        48
    );
    boundary_test!(
        reward_gallery_cheat_chars_init_buttons_boundary,
        0x001d_1990,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_cheat_chars_init_buttons_a,
        64
    );
    boundary_test!(
        reward_gallery_cheat_chars_clear_item_flags_boundary,
        0x001d_1a28,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_cheat_chars_clear_item_flags_a,
        16
    );
    boundary_test!(
        reward_gallery_cheat_chars_v27_boundary,
        0x001d_1a60,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_cheat_chars_v27_a,
        48
    );
    boundary_test!(
        options_ctor_2_boundary,
        0x001d_dee8,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_ctor_2_a,
        16
    );
    boundary_test!(
        options_dtor_boundary,
        0x001d_df20,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_dtor_a,
        32
    );
    boundary_test!(
        options_controller_ctor_2_boundary,
        0x001d_e080,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_ctor_2_a,
        16
    );
    boundary_test!(
        options_controller_dtor_boundary,
        0x001d_e0c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_dtor_a,
        32
    );
    boundary_test!(
        options_controller_on_deactivate_boundary,
        0x001d_e0e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_controller_on_deactivate_a,
        16
    );
    boundary_test!(
        ov_screen_race_pre_on_activate_boundary,
        0x001f_bbd8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_race_pre_on_activate_a,
        96
    );
    boundary_test!(
        ov_screen_race_pre_on_deactivate_boundary,
        0x001f_bcc8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_race_pre_on_deactivate_a,
        32
    );
    boundary_test!(
        ov_screen_race_pre_update_boundary,
        0x001f_bce0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_race_pre_update_a,
        64
    );
    boundary_test!(
        ov_screen_race_pre_dtor_boundary,
        0x0022_1df0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_race_pre_dtor_a,
        32
    );
    boundary_test!(
        ov_screen_race_pre_ctor_boundary,
        0x0022_1e18,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_race_pre_ctor_a,
        32
    );
    boundary_test!(
        hud_get_elem_color_rotated_boundary,
        0x001e_91d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud_get_elem_color_rotated_a,
        16
    );
    boundary_test!(
        hud_layout_icon_text_boundary,
        0x001e_92a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud_layout_icon_text_a,
        96
    );
    boundary_test!(
        hud_set_icon_text_boundary,
        0x001e_94e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud_set_icon_text_a,
        32
    );
    boundary_test!(
        hud_set_icon_text_w_boundary,
        0x001e_9540,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud_set_icon_text_w_a,
        32
    );
    boundary_test!(
        hud_draw_rect_boundary,
        0x001f_1338,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud_draw_rect_a,
        96
    );
    // `HUD_DrawPanelSegment`: heights below 72 (four vertices), at 72 and above (eight, with the
    // end caps), random colours, position and texture rectangle; the draw slot is the fake (its
    // vertex array is journaled).
    boundary_test!(
        hud_draw_panel_segment_boundary,
        0x0021_ea00,
        ssx3_game_base::difftest::fakes::deleted_body,
        hud_draw_panel_segment_a,
        96
    );
}

// ---------------------------------------------------------------------------------------------
// Boundary tests of `hud_draw` (n45 list H2): each typed function against the generated body.
//
// The old side folds the getters, the measure, `sprintf` and `strlen` (their real bodies run,
// unrecorded; the typed side calls their owned cores) and runs `HUD_AlignElemPos` and `HUD_DrawTime`
// for real (their own entries are dropped: the typed side reaches the same helper calls through
// the cores). The draws, the Font varargs call, the sprite/strip/icon draws, the BE calls and
// the alignment helpers answer deterministically; their arguments and the bytes they read through
// pointers are journalled into fixture RAM (a stack pointer as a marker). Fixtures live in
// `0x01a8_0000..0x01a9_0000`.

#[cfg(test)]
mod hud_draw_tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};
    use ssx3_game_base::script_engine::{ScriptEngine, VidEngine};

    const R: u32 = 0x01a8_0000;
    const GATE: u32 = R + 0xf000;
    const MAGIC: u32 = 0x4e45_4832;
    const COUNT: u32 = GATE + 0x10;
    const UNWIND_AT: u32 = GATE + 0x14;
    const SPRINTF_FLAG: u32 = GATE + 0x18;
    const SEED: u32 = GATE + 0x1c;
    const JOURNAL: u32 = R + 0x9000;
    const MAX_CALLS: u32 = 48;

    const HUD: u32 = R + 0x1000;
    const FONT_A: u32 = R + 0x2000;
    const FONT_B: u32 = R + 0x2100;
    const GLYPHS: u32 = R + 0x2200;
    const ELEMS: u32 = R + 0x3000;
    const OBJ: u32 = R + 0x4000;
    const DATA2: u32 = R + 0x5000;
    const SPR: u32 = R + 0x6000;
    const UI: u32 = R + 0x6200;
    const VT: u32 = R + 0x7400;
    const RSTATE: u32 = R + 0x7800;
    const SCREEN: u32 = R + 0x7900;
    const TEXT: u32 = R + 0x7a00;
    const SEP: u32 = R + 0x7a80;
    const VEC_POS: u32 = R + 0x7b00;
    const VEC_SCALE: u32 = R + 0x7b10;
    const VEC_OFF: u32 = R + 0x7b20;
    const VEC_COL: u32 = R + 0x7b30;
    const RECT: u32 = R + 0x7b50;
    const SCRIPT: u32 = R + 0x7c00;
    const VIRT_SCREEN: u32 = fakes::FAKE + 0x10;
    const VIRT_STRIP: u32 = fakes::FAKE + 0x20;

    const TEXT_ELEM: u32 = 0x001f_1b30;
    const TIME_ELEM: u32 = 0x001f_16c0;
    const TIME: u32 = 0x001f_1840;
    const PIP: u32 = 0x0021_f338;
    const FADING: u32 = 0x0022_04a0;
    const OPTION: u32 = 0x0022_0ad0;

    fn uf(r: &mut difftest::Rng, lo: f32, hi: f32) -> u32 {
        (lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo)).to_bits()
    }

    fn sel<T: Copy>(seed: u32, k: u32, options: &[T]) -> T {
        options[(fakes::mix((seed as u64) << 8 | k as u64) % options.len() as u64) as usize]
    }

    /// A pointer as a whole register: canonical, or with a noncanonical upper word.
    fn wide(pointer: u32, seed: u32, k: u32) -> u64 {
        match sel(seed, k, &[0u32, 1, 2]) {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    fn jw(c: &mut Cpu, n: u32, i: u32, value: u32) {
        c.bus.write32(JOURNAL + 0x200 * n + 4 * i, value);
    }

    fn marker(pointer: u64) -> u32 {
        if (difftest::SP - 0x4000..difftest::SP).contains(&(pointer as u32)) {
            0x5a5a_0000
        } else {
            pointer as u32
        }
    }

    fn jwords(c: &mut Cpu, n: u32, first: u32, base: u64, words: u32) {
        for k in 0..words {
            let word = c.bus.read32((base as u32).wrapping_add(4 * k));
            jw(c, n, first + k, word);
        }
    }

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

    /// What the callee of `target` was handed through its pointers (journalled into RAM).
    fn journal(c: &mut Cpu, target: u32, n: u32) {
        let regs = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0],
        ];
        let [a0, a1, a2, a3, t0, t1] = regs;
        let layer = c.bus.read32(RSTATE + 8);
        let texture = c.bus.read32(RSTATE + 0x10);
        match target {
            0x0039_1cb0 | 0x001d_c990 => {
                for k in 0..12u32 {
                    let word = c.bus.read32((a0 as u32).wrapping_add(0x28 + 4 * k));
                    jw(c, n, k, word);
                }
                jw(c, n, 12, layer);
                for (i, word) in text_words(c, a1).into_iter().enumerate() {
                    jw(c, n, 13 + i as u32, word);
                }
                jw(c, n, 21, marker(a1));
                // Only the varargs call takes `a2` (the draw-text call leaves residue there).
                if target == 0x001d_c990 {
                    jw(c, n, 22, a2 as u32);
                    jw(c, n, 23, (a2 >> 32) as u32);
                }
            }
            0x001f_1190 => {
                jwords(c, n, 0, a2, 2);
                jwords(c, n, 2, a3, 2);
                jwords(c, n, 4, t0, 2);
                jwords(c, n, 6, t1, 4);
                jw(c, n, 10, marker(a2));
                jw(c, n, 11, marker(t1));
                jw(c, n, 12, layer);
                jw(c, n, 13, texture);
            }
            0x001e_95a0 => {
                jwords(c, n, 0, a1, 2);
                jwords(c, n, 2, a2, 2);
                jwords(c, n, 4, a3, 4);
                jw(c, n, 8, marker(a1));
                jw(c, n, 9, t0 as u32);
                jw(c, n, 10, t1 as u32);
                jw(c, n, 11, layer);
                jw(c, n, 12, texture);
            }
            VIRT_STRIP => {
                jw(c, n, 0, a1 as u32);
                jw(c, n, 1, marker(a2));
                for i in 0..4u32 {
                    for w in 0..12u32 {
                        let word = c.bus.read32((a2 as u32).wrapping_add(0x30 * i + 4 * w));
                        jw(c, n, 2 + 12 * i + w, word);
                    }
                }
                jw(c, n, 60, layer);
                jw(c, n, 61, texture);
            }
            _ => {}
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNT);
        assert!(n < MAX_CALLS, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        journal(c, target, n);
        // The alignment helpers answer a coordinate that depends on their arguments (the
        // vertical one has no `a2`).
        if target == 0x0021_e750 || target == 0x0021_e7a8 {
            let h = fakes::mix(
                c.f[12] as u64
                    ^ (c.f[13] as u64) << 32
                    ^ (c.f[14] as u64).rotate_left(11)
                    ^ c.g[A0][0]
                    ^ c.g[A1][0].rotate_left(7)
                    ^ if target == 0x0021_e750 {
                        c.g[A2][0].rotate_left(13)
                    } else {
                        0
                    },
            );
            c.f[0] = (((h % 2001) as i32 - 1000) as f32).to_bits();
        }
        fakes::fake_call(c, target);
        if target == VIRT_SCREEN {
            c.g[V0][0] = SCREEN as u64;
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    macro_rules! draw_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back($c);
                    }
                    $body
                }
            )*

            fn install_fakes() {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        fakes::hook(
                            ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)),
                            $name);
                    )*
                });
            }
        };
    }

    draw_fakes! {
        hk_be_get s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| fake(c, 0x0014_dc80);
        hk_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| fake(c, 0x0014_dd58);
        hk_draw_text s12 OVERRIDE_00391CB0 f_00391cb0__generated |c| fake(c, 0x0039_1cb0);
        hk_varargs s04 OVERRIDE_001DC990 f_001dc990__generated |c| fake(c, 0x001d_c990);
        hk_sprite s04 OVERRIDE_001F1190 f_001f1190__generated |c| fake(c, 0x001f_1190);
        hk_icon_text s04 OVERRIDE_001E95A0 f_001e95a0__generated |c| fake(c, 0x001e_95a0);
        hk_align_x s05 OVERRIDE_0021E750 f_0021e750__generated |c| fake(c, 0x0021_e750);
        hk_align_y s05 OVERRIDE_0021E7A8 f_0021e7a8__generated |c| fake(c, 0x0021_e7a8);
        hk_colour s04 OVERRIDE_001E91A8 f_001e91a8__generated |c| fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        hk_position s04 OVERRIDE_001E91F8 f_001e91f8__generated |c| fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        hk_size s04 OVERRIDE_001E9220 f_001e9220__generated |c| fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        hk_scale s04 OVERRIDE_001E9290 f_001e9290__generated |c| fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        hk_measure s12 OVERRIDE_00391FB0 f_00391fb0__generated |c| fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        hk_align s04 OVERRIDE_001F10F8 f_001f10f8__generated |c| ssx3_game_base::difftest::fakes::deleted_body(c);
        hk_time s04 OVERRIDE_001F1840 f_001f1840__generated |c| ssx3_game_base::difftest::fakes::deleted_body(c);
        hk_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            // `sprintf` calls `strlen` inside: that one runs plain, inside this fold.
            c.bus.write32(SPRINTF_FLAG, 1);
            fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
            c.bus.write32(SPRINTF_FLAG, 0);
        };
        hk_strlen s15 OVERRIDE_00416810 f_00416810__generated |c| {
            if c.bus.read32(SPRINTF_FLAG) != 0 {
                ssx3_game_base::difftest::fakes::deleted_body(c)
            } else {
                fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body)
            }
        };
    }

    fn element(c: &mut Cpu, r: &mut difftest::Rng, address: u32, seed: u32, k: u32) {
        c.bus.write16(address, (r.next_u32() % 640) as u16);
        c.bus.write16(address + 2, (r.next_u32() % 448) as u16);
        for side in 0..2u32 {
            let size = if sel(seed, 100 + k * 2 + side, &[0u32, 1, 2, 3]) == 0 {
                0xffff
            } else {
                (8 + r.next_u32() % 100) as u16
            };
            c.bus.write16(address + 4 + 2 * side, size);
        }
        for side in 0..2u32 {
            let v = uf(r, 0.2, 3.0);
            c.bus.write32(address + 8 + 4 * side, v);
        }
        for lane in 0..4u32 {
            let v = uf(r, 0.0, 1.0);
            c.bus.write32(address + 0x10 + 4 * lane, v);
        }
        for (byte, field) in [0x20u32, 0x21].into_iter().enumerate() {
            let v = sel(seed, 120 + k * 2 + byte as u32, &[0u8, 1, 2, 0xff]);
            c.bus.write8(address + field, v);
        }
        c.bus.write8(address + 0x22, (r.next_u32() % 20) as u8);
    }

    fn junk(c: &mut Cpu, r: &mut difftest::Rng, base: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            c.bus.write32(base + offset, r.next_u32());
        }
    }

    fn put_text(c: &mut Cpu, address: u32, text: &str) {
        for (i, byte) in text.bytes().enumerate() {
            c.bus.write8(address + i as u32, byte);
        }
        c.bus.write8(address + text.len() as u32, 0);
    }

    const WORDS: [&str; 5] = ["Hello", "AB CD EF", "1:11", "WIPEOUT!", "x"];

    fn world(c: &mut Cpu, seed: u32, r: &mut difftest::Rng) {
        junk(c, r, HUD, 0xc00);
        junk(c, r, ELEMS, 0x900);
        junk(c, r, OBJ, 0x300);
        junk(c, r, DATA2, 0xb00);
        // Fonts and the glyph table the real measure walks.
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
        for font in [FONT_A, FONT_B] {
            junk(c, r, font, 0x100);
            for (field, v) in [
                (0u32, 95u32),
                (4, GLYPHS),
                (8, GLYPHS + 12),
                (0xc, 0x20),
                (0x10, 0x7e),
            ] {
                c.bus.write32(font + field, v);
            }
            c.bus.write32(font + 0x14, 1 + r.next_u32() % 4);
            for field in (0x18..0x30).step_by(4) {
                let v = uf(r, 0.0, 3.0);
                c.bus.write32(font + field, v);
            }
            for lane in 0..2u32 {
                let v = uf(r, 0.5, 3.0);
                c.bus.write32(font + 0x30 + 4 * lane, v);
            }
        }
        // The HUD.
        for (field, lo, hi) in [
            (0x16cu32, 2.0f32, 12.0f32),
            (0x170, 4.0, 16.0),
            (0x174, 4.0, 12.0),
            (0x178, 2.0, 8.0),
            (0x198, 0.0, 1.0),
            (0x3ac, 80.0, 300.0),
            (0x3b0, 20.0, 120.0),
        ] {
            let v = uf(r, lo, hi);
            c.bus.write32(HUD + field, v);
        }
        let fade = sel(seed, 1, &[0.0f32, 0.3, 0.7, 1.0, 1.5, 0.99]);
        c.bus.write32(HUD + 0x194, fade.to_bits());
        let lines = sel(seed, 2, &[0u32, 1, 2, 3, 5, 4]);
        c.bus.write32(HUD + 0x3a4, lines);
        c.bus
            .write32(HUD + 0x3a8, sel(seed, 3, &[0xffff_ffffu32, 0, 1, 2, 4, 10]));
        for i in 0..5u32 {
            let line = HUD + 0x19c + 0x68 * i;
            put_text(c, line, WORDS[((seed + i) % 5) as usize]);
            let width = uf(r, 5.0, 200.0);
            let height = uf(r, 8.0, 30.0);
            c.bus.write32(HUD + 0x1fc + 0x68 * i, width);
            c.bus.write32(HUD + 0x200 + 0x68 * i, height);
        }
        c.bus.write32(HUD + 0x428, FONT_B);
        c.bus.write32(HUD + 0x42c, FONT_A);
        c.bus.write32(HUD + 0x430, SEP);
        c.bus.write32(HUD + 0x4a0, SPR);
        c.bus.write32(HUD + 0xb50, FONT_B);
        put_text(c, SEP, ":");
        put_text(c, TEXT, WORDS[(seed % 5) as usize]);
        // Sprites.
        for k in 0..3u32 {
            let sprite = SPR + 0x40 * k;
            c.bus.write32(HUD + 0x4e4 + 4 * k, sprite);
            c.bus.write32(sprite, r.next_u32());
            for lane in 0..2u32 {
                let v = uf(r, 8.0, 64.0);
                c.bus.write32(sprite + 4 + 4 * lane, v);
            }
            for field in [0xcu32, 0x10, 0x14, 0x18] {
                let v = uf(r, 0.0, 1.0);
                c.bus.write32(sprite + field, v);
            }
        }
        // Elements: the table entries, the fading text's, the pip's and the option text's.
        for k in 0..4u32 {
            element(c, r, ELEMS + 0x24 * k, seed, k);
        }
        element(c, r, ELEMS + 0x870, seed, 4);
        element(c, r, OBJ + 0x240, seed, 5);
        element(c, r, DATA2 + 0xad4, seed, 6);
        // The UI object: render state, graphics vtable (strip draw and screen slots), screen.
        c.bus.write32(difftest::GAME_GP.wrapping_sub(0x854), UI);
        c.bus.write32(UI + 0xe84, RSTATE);
        c.bus.write32(RSTATE + 8, r.next_u32());
        c.bus.write32(RSTATE + 0x10, r.next_u32());
        c.bus.write32(UI + 0x10d8, VT);
        for slot in [0x150u32, 0x238] {
            let delta = sel(seed, slot, &[0u16, 4, 0x10, 0xfffc]);
            c.bus.write16(VT + slot, delta);
            c.bus.write16(VT + slot + 2, 0);
            let target = if slot == 0x150 {
                VIRT_SCREEN
            } else {
                VIRT_STRIP
            };
            c.bus.write32(VT + slot + 4, target);
        }
        let height = uf(r, 200.0, 520.0);
        c.bus.write32(SCREEN + 8, height);
        // Globals: the two floats of the lines, the script player and the options word.
        let k = uf(r, 0.5, 1.5);
        let gap = uf(r, -5.0, 20.0);
        c.bus.write32(difftest::GAME_GP.wrapping_sub(0x530c), k);
        c.bus.write32(difftest::GAME_GP.wrapping_sub(0x5308), gap);
        c.bus.write32(difftest::GAME_GP.wrapping_sub(0x84c), SCRIPT);
        c.bus.write32(SCRIPT + 0x504, sel(seed, 4, &[0u32, 1, 7]));
        // Half of the seeds hold the engine's video engine as the game does: a live typed object.
        if sel(seed, 0x504, &[false, true]) {
            difftest::adopt_stale::<VidEngine>(c, SCRIPT + ScriptEngine::VID_ENGINE);
        }
        let options = r.next_u32();
        c.bus.write32(0x0053_5610, options);
        // The vectors the callers pass by address.
        for (vector, lo, hi, lanes) in [
            (VEC_POS, -50.0f32, 700.0f32, 2u32),
            (VEC_SCALE, 0.3, 3.0, 2),
            (VEC_OFF, -20.0, 20.0, 2),
            (VEC_COL, 0.0, 1.0, 4),
        ] {
            for lane in 0..lanes {
                let v = uf(r, lo, hi);
                c.bus.write32(vector + 4 * lane, v);
            }
        }
        junk(c, r, RECT, 0x10);
    }

    fn set_arg(c: &mut Cpu, index: usize, value: u64) {
        c.g[[A0, A1, A2, A3, T0, T1, T2, T3][index]][0] = value;
    }

    fn stack_arg(c: &mut Cpu, slot: u32, value: u32) {
        c.bus.write32(difftest::SP + 8 * slot, value);
    }

    fn optional(seed: u32, k: u32, address: u32) -> u64 {
        if sel(seed, k, &[0u32, 1, 1]) == 0 {
            0
        } else {
            address as u64
        }
    }

    fn group(seed: u32, k: u32) -> u64 {
        sel(
            seed,
            k,
            &[
                0u64,
                5,
                7,
                11,
                19,
                59,
                99,
                100,
                123,
                999,
                0xffff_ffff_ffff_fffc,
                0x1_0000_0003,
            ],
        )
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x4e45_4832_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        if matches!(entry, TIME | TIME_ELEM) {
            // The clock's strings (`"+"`, `"-"`, `"%02d"`, `".%02d"`) and the C library state
            // its `sprintf` reads: on hash words the folded `sprintf` writes past the 4-byte
            // slots of the old frame, over its saved `ra`.
            difftest::c_library(c);
            for (at, text) in [
                (0x004a_2100, "+"),
                (0x004a_2108, "-"),
                (0x004a_22f0, "%02d"),
                (0x004a_22f8, ".%02d"),
            ] {
                difftest::put_c_str(c, at, text);
            }
        }
        install_fakes();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(SPRINTF_FLAG, 0);
        c.bus.write32(
            UNWIND_AT,
            if seed % 4 != 3 {
                u32::MAX
            } else {
                (seed / 4) % 12
            },
        );
        // Zero the stack window: words neither side writes read the same.
        for k in (0..0x4000u32).step_by(4) {
            c.bus.write32(difftest::SP - 0x4000 + k, 0);
        }
        world(c, seed, &mut r);
        let font = if seed & 1 == 0 { FONT_A } else { FONT_B };
        match entry {
            TEXT_ELEM => {
                set_arg(c, 0, wide(HUD, seed, 10));
                set_arg(c, 1, wide(font, seed, 11));
                set_arg(c, 2, wide(ELEMS, seed, 12));
                set_arg(c, 3, sel(seed, 13, &[0u64, 1, 2, 3, 0x1_0000_0002]));
                set_arg(c, 4, wide(TEXT, seed, 14));
                set_arg(c, 5, sel(seed, 15, &[0u64, 1, 2, 3, 0x1_0000_0001]));
                set_arg(c, 6, optional(seed, 16, VEC_SCALE));
                set_arg(c, 7, optional(seed, 17, VEC_OFF));
                stack_arg(c, 0, optional(seed, 18, VEC_COL) as u32);
                stack_arg(c, 1, optional(seed, 19, RECT) as u32);
                let align = sel(seed, 20, &[0x7fu32, 0x7f, 0, 1, 2, 0xffff_ffff, 0x17f]);
                let flags = sel(seed, 21, &[0x7fu32, 0x7f, 0, 1, 2, 0xffff_ffff, 0x17f]);
                stack_arg(c, 2, align);
                stack_arg(c, 3, flags);
            }
            TIME | TIME_ELEM => {
                set_arg(
                    c,
                    0,
                    if entry == TIME_ELEM {
                        wide(HUD, seed, 10)
                    } else {
                        HUD as u64
                    },
                );
                for k in 0..3 {
                    set_arg(c, 1 + k, group(seed, 30 + k as u32));
                }
                set_arg(c, 4, group(seed, 33));
                let flags = sel(seed, 34, &[0u64, 1, 2, 3, 4, 5, 6, 7, 0x1_0000_0003]);
                set_arg(c, 5, flags);
                if entry == TIME {
                    set_arg(c, 6, VEC_POS as u64);
                    set_arg(c, 7, VEC_SCALE as u64);
                    stack_arg(c, 0, VEC_COL);
                    stack_arg(c, 1, sel(seed, 35, &[0u32, 1, 2, 0x7f, 0xffff_ffff]));
                    stack_arg(c, 2, sel(seed, 36, &[0u32, 1, 2, 0x7f, 0xffff_ffff]));
                    stack_arg(c, 3, sel(seed, 37, &[0u32, 1, 3]));
                } else {
                    set_arg(c, 6, wide(ELEMS, seed, 12));
                    set_arg(c, 7, sel(seed, 13, &[0u64, 1, 2, 3, 0x1_0000_0002]));
                    stack_arg(c, 0, sel(seed, 37, &[0u32, 1, 3, 0x7f]));
                    stack_arg(c, 1, optional(seed, 16, VEC_SCALE) as u32);
                    stack_arg(c, 2, optional(seed, 17, VEC_OFF) as u32);
                    stack_arg(c, 3, optional(seed, 18, VEC_COL) as u32);
                }
            }
            PIP => {
                set_arg(c, 0, HUD as u64);
                set_arg(c, 1, OBJ as u64);
                set_arg(
                    c,
                    2,
                    sel(
                        seed,
                        40,
                        &[
                            0u64,
                            0xffff_ffff_ffff_ffff,
                            1,
                            2,
                            3,
                            4,
                            5,
                            3,
                            5,
                            0xffff_ffff_ffff_fffd,
                        ],
                    ),
                );
                set_arg(c, 3, sel(seed, 41, &[0u64, 1, 2, 3]));
                set_arg(c, 4, optional(seed, 42, VEC_POS));
                set_arg(c, 5, optional(seed, 43, VEC_SCALE));
                c.f[12] = sel(seed, 44, &[0.0f32, 0.5, 1.0, 1.5, -0.25]).to_bits();
            }
            FADING => {
                set_arg(c, 0, HUD as u64);
                set_arg(c, 1, ELEMS as u64);
                set_arg(
                    c,
                    2,
                    sel(seed, 50, &[0u64, 1, 0x1_0000_0000, 0xffff_ffff_ffff_ffff]),
                );
            }
            _ => {
                set_arg(c, 0, HUD as u64);
                set_arg(c, 1, DATA2 as u64);
                c.f[12] = sel(seed, 60, &[0.0f32, 0.25, 0.5, 0.75, 1.0, -0.2, 1.3]).to_bits();
            }
        }
    }

    fn map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            // The old body's helpers that ran for real: their own entries are not compared (the
            // typed side calls the cores, which reach the same helper calls).
            0x001f_10f8 | TIME => fakes::Map::Drop(0),
            0x0039_1cb0 | 0x001d_c990 | 0x0021_e750 | 0x0021_e7a8 => fakes::Map::Keep,
            // Callees that take no floats: the `f12`/`f13` residue is not an argument.
            _ => fakes::Map::As([r[0], r[1], r[2], r[3], r[4], 0, 0]),
        }
    }

    fn run(entry: u32, typed: fn(&mut Cpu), seeds: u32) {
        fakes::boundary_mapped(typed, seeds, &|c, seed| setup(c, seed, entry), map, &[]);
    }

    /// `HUD_DrawTextElem`: the element's or a given colour, scale times a given factor, offset
    /// null and non-null, the rectangle null and non-null, alignment overrides `0x7f` (the
    /// element's byte), 0, 1, 2, -1 and `0x17f` (passed on whole), flags the same, element
    /// indexes 0..3 (and a noncanonical upper word), noncanonical `hud`/`font`/`defs`/`text`/`x`,
    /// two fonts, a callee unwound after call 0..11. Not reproduced: the pointer vectors are read
    /// at the start instead of at the old body's points (nothing writes them in between).
    #[test]
    fn hud_draw_text_elem_boundary() {
        run(TEXT_ELEM, hud_draw::hud_draw_text_elem_a, 160);
    }

    /// `HUD_DrawTimeElem`: the element's or a given colour, the scale factor and the offset null
    /// and non-null, the sign flags 0..7 and a noncanonical upper word, three digit groups from
    /// 0 to 999 and negative, the fraction. The old `HUD_DrawTime` runs for real (its entry is
    /// dropped); the typed side calls the core.
    #[test]
    fn hud_draw_time_elem_boundary() {
        run(TIME_ELEM, hud_draw::hud_draw_time_elem_a, 160);
    }

    /// `HUD_DrawTime`: three or four groups (the fraction flag), no sign, `+` and `-`, groups with
    /// leading ones (the narrow-one shift per `1` of the first two characters), the alignment
    /// bytes, noncanonical flags and groups.
    #[test]
    fn hud_draw_time_boundary() {
        run(TIME, hud_draw::hud_draw_time_a, 160);
    }

    /// `HUD_DrawPipMeter`: no pips (zero and negative), one to five pips, the position null (the
    /// element's alignment) and non-null (centred), the scale null and non-null, alpha 0..1.5
    /// and negative. Not reproduced: more than five pips halt (the old body read stack garbage).
    #[test]
    fn hud_draw_pip_meter_boundary() {
        run(PIP, hud_draw::hud_draw_pip_meter_a, 160);
    }

    /// `HUD_DrawFadingText`: fade below and at 1 (the slide from the bottom, from the side),
    /// `from_side` 0, 1, a nonzero upper word only and -1, zero to five lines with the lit count
    /// below, at and above the line index (the three colours), alignment bytes 0, 1, 2 and -1
    /// (centre, left, right of the lines), the three strips and both text objects. Not
    /// reproduced: the old body's dead first `HUD_GetElemColor` call and the strip vertices'
    /// never-written `+0xc` word (zero in both fixtures).
    #[test]
    fn hud_draw_fading_text_boundary() {
        run(FADING, hud_draw::hud_draw_fading_text_a, 160);
    }

    /// `HUD_DrawOptionIconText`: progress below, at and above 0.5 and outside 0..1, the script
    /// playing or not with the options word's mode bits random (the shrink and shift taken or
    /// not). Not reproduced: the old body's 0x288-byte copy of the options block.
    #[test]
    fn hud_draw_option_icon_text_boundary() {
        run(OPTION, hud_draw::hud_draw_option_icon_text_a, 160);
    }
}
