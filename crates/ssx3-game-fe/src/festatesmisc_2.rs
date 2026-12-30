//! n18 writer 2: the `cFEStateMainMenu`, `NetFEState`, `cFEStateBuyAttrib`, `OVScreenYNDialog`,
//! `OVScreenTrophy`, `OVScreenFinalStandings`, `SSXApp` global constructor and `cSplashManager`
//! functions of the list.
//!
//! Persistent guest layouts (the state and screen objects, the widgets, the splash manager's drop
//! and crystal tables) keep their addresses and field offsets and are reached through named
//! offsets; every temporary is a Rust local. Calls into code that is not typed here stay address
//! bridges that prepare the argument lanes the old body had defined (a forwarded `a0`, the widget a
//! vtable call was made on, a hash loaded from a state field); trailing lanes the old body only
//! left stale are not reproduced (the boundary oracle accepts that and the argument audit lists
//! them). Private stack buffers that only held a name for one hash call, or a number formatted for
//! one text call, are folded into native Rust (`str_hash_bytes`, `format!`); a vector lent to one
//! widget call lives below `sp` for that call only. Nothing here charges cycles, opens guest stack
//! frames or services kernel objects.
//!
//! Left legacy (reason in `target/gate/native/n18/festatesmisc_2/report.txt`): see the report.
//!
//! n47 added `OVScreenFinalStandings_RecvChatMessage` (the `cBXString` is a lent stack cell: the
//! bridge named in the shape; an owned core needs `ssx3-game-bx` as a dependency) and
//! `OVScreenYNDialog_OnWidgetAction` (every dialog type typed; the autosave popup the binary
//! can never reach is dropped).
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored adapters
//! are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::call::Unwound;
use crate::ps2f::{FpuF32, Vec4, VuF32};
use crate::ui_boundaries::str_hash_bytes;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{GameModule, ai_table_word};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::splash::{
    MAX_ELEMENTS, SplashCrystal, SplashDrop, SplashManager, read_crystal, read_drop, read_splash,
    with_crystal, with_drop, with_splash,
};
use ssx3_game_base::view_man::{view_camera, view_count};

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
fn add32(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

/// `subu`: the low words subtracted, sign-extended.
fn sub32(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_sub(b as u32))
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

/// The address `gp + offset` (a word the game's global base addresses).
fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended.
fn gp_word(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_at(c, offset);
    c.lw(address)
}

/// `sw gp+offset` of the low word.
fn gp_set(c: &mut Cpu, offset: i32, value: u64) {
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

/// A virtual call on a UI widget (the vtable pointer sits at `+8`).
fn wcall(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    vcall(c, widget, VTABLE, slot, args)
}

/// `StrHash` of a constant string at `address`.
fn hash_of(c: &mut Cpu, address: u32) -> R<u64> {
    call(c, STR_HASH, &[address as u64])
}

/// `StrHash` of a private name the old body built on its stack, as a whole `v0` (the hash,
/// sign-extended).
fn hash_name(name: &str) -> u64 {
    sx(str_hash_bytes(name.as_bytes()))
}

/// The state's feedback handler call: the object at `engine + 0x14` (or the one at `gp + 0x2968`
/// when that is empty) gets its slot `0x10` method called with `code`, and the object itself
/// stays live in `a2`. `None` when there is no handler (the caller's `v0` is what the old body
/// left there).
fn feedback(c: &mut Cpu, engine: u64, code: u64) -> R<Option<u64>> {
    let fallback = sx(gp_at(c, 0x2968));
    let mut object = rd(c, engine, ENGINE_FEEDBACK);
    if object == 0 {
        object = fallback;
    }
    if object == 0 {
        return Ok(None);
    }
    Ok(Some(vcall(c, object, 0, 0x10, &[code, object])?))
}

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// Addresses and layouts.

/// Object layout shared by the UI states, screens and widgets.
const VTABLE: u32 = 0x08;
/// The UI state's engine/factory (`+0x10`) and the engine's feedback object (`+0x14`).
const ENGINE: u32 = 0x10;
const ENGINE_FEEDBACK: u32 = 0x14;
/// Widget fields: the id (`+0x0c`), the action value (`+0x18`) and the name hash (`+0x38`).
const WIDGET_NAME_HASH: u32 = 0x38;
const WIDGET_ACTION_VALUE: u32 = 0x18;
/// Widget virtual slots (byte offsets into the table behind `+8`).
const WIDGET_SET_VISIBLE: u32 = 0x48;
const WIDGET_SET_FLAG: u32 = 0x38;

const STR_HASH: u32 = 0x0031_7670;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const FIND_OBJECT: u32 = 0x0039_d860;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const LOOKUP_VALUE: u32 = 0x0039_c778;
const UISTATE_CTOR: u32 = 0x0039_e2a0;
const UISTATE_DTOR: u32 = 0x0039_e390;
const UISTATE_POST_INPUT: u32 = 0x0039_e508;
const UISTATE_HIDE_OBJECT: u32 = 0x0039_e8b8;
const PUSH_POPUP: u32 = 0x0039_f290;
const SWITCH_STATE: u32 = 0x0039_f400;
const SET_STRING: u32 = 0x003a_0c50;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;

// ---------------------------------------------------------------------------------------------
// Constructors, destructors and thin wrappers.

/// The base overlay screen vtable the screens' destructors leave behind, and the vtables of the
/// yes/no dialog, the trophy screen and the buy-attribute state.
const OV_SCREEN_VTABLE: u32 = la(0x0047_0000, 0x4e08);
const YN_DIALOG_VTABLE: u32 = la(0x0047_0000, 0x4c58);
const TROPHY_VTABLE: u32 = la(0x0047_0000, 0x1ea8);
const BUY_ATTRIB_VTABLE: u32 = la(0x0047_0000, 0x3908);
/// The base `cUIState` vtable the state destructors leave behind.
const UISTATE_VTABLE: u32 = la(0x0047_0000, -0x2f30);
/// The halfword default the overlay screens copy to `+0x58` (`0x4a2088`).
const OV_DEFAULT_HALF: u32 = la(0x004a_0000, 0x2088);
const OV_SCREEN_UPDATE: u32 = 0x0020_e900;
const STATIC_INIT_DESTRUCT: u32 = 0x0024_2eb8;

/// `OVScreenYNDialog_dtor` (0x21c798): the base screen vtable, then the `cUIState` destructor with
/// the caller's own lanes (`a1` carries the delete flags). Returns the destructor's `v0`.
pub fn yn_dialog_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, OV_SCREEN_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, flags, a2, a3])
}
pub fn yn_dialog_dtor_a(c: &mut Cpu) {
    adapt(c, yn_dialog_dtor_a_entry)
}

fn yn_dialog_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(yn_dialog_dtor(c, this, flags, a2, a3)?))
}

/// `OVScreenYNDialog_ctor` (0x21c7c0): the `cUIState` constructor with the caller's lanes, then the
/// owner (`a2`) at `+0x98`, the zeroed words `+0x48`/`+0x4c`/`+0x54`, the vtable (the base one is
/// stored first) and the default halfword at `+0x58`. Returns `this`.
pub fn yn_dialog_ctor(c: &mut Cpu, this: u64, a1: u64, owner: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1, owner, a3])?;
    wr(c, this, 0x98, owner);
    wr(c, this, 0x48, 0);
    wr(c, this, VTABLE, OV_SCREEN_VTABLE as u64);
    wr(c, this, 0x4c, 0);
    wr(c, this, 0x54, 0);
    let half = c.lhu(OV_DEFAULT_HALF);
    wr(c, this, VTABLE, YN_DIALOG_VTABLE as u64);
    c.sh(at(this, 0x58), half);
    Ok(this)
}
pub fn yn_dialog_ctor_a(c: &mut Cpu) {
    adapt(c, yn_dialog_ctor_a_entry)
}

fn yn_dialog_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let owner = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(yn_dialog_ctor(c, this, a1, owner, a3)?))
}

/// `OVScreenYNDialog_Update` (0x21c828): `cOVStateOverlay_Update` with every lane as it came in.
/// Returns the callee's `v0`.
pub fn yn_dialog_update(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, OV_SCREEN_UPDATE, &[a0, a1, a2, a3])
}
pub fn yn_dialog_update_a(c: &mut Cpu) {
    adapt(c, yn_dialog_update_a_entry)
}

fn yn_dialog_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(yn_dialog_update(c, a0, a1, a2, a3)?))
}

/// `cFEStateBuyAttrib_ctor_2` (0x220df8): the `cUIState` constructor with a null engine (the
/// caller's `a2`/`a3` go through), then the vtable. Returns `this`.
pub fn buy_attrib_ctor_2(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0, a2, a3])?;
    wr(c, this, VTABLE, BUY_ATTRIB_VTABLE as u64);
    Ok(this)
}
pub fn buy_attrib_ctor_2_a(c: &mut Cpu) {
    adapt(c, buy_attrib_ctor_2_a_entry)
}

fn buy_attrib_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(buy_attrib_ctor_2(c, this, a2, a3)?))
}

/// `cFEStateBuyAttrib_dtor` (0x220e30): the base vtable, then the `cUIState` destructor with the
/// caller's own lanes (`a1` carries the delete flags). Returns the destructor's `v0`.
pub fn buy_attrib_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, UISTATE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, flags, a2, a3])
}
pub fn buy_attrib_dtor_a(c: &mut Cpu) {
    adapt(c, buy_attrib_dtor_a_entry)
}

fn buy_attrib_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(buy_attrib_dtor(c, this, flags, a2, a3)?))
}

/// `OVScreenTrophy_ctor` (0x2222f8): the `cUIState` constructor with a null engine (the caller's
/// `a2`/`a3` go through), then the owner word cleared, the zeroed words, the vtables and the
/// default halfword. Returns `this`.
pub fn trophy_ctor(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0, a2, a3])?;
    wr(c, this, 0x98, 0);
    wr(c, this, 0x48, 0);
    wr(c, this, VTABLE, OV_SCREEN_VTABLE as u64);
    wr(c, this, 0x4c, 0);
    wr(c, this, 0x54, 0);
    let half = c.lhu(OV_DEFAULT_HALF);
    wr(c, this, VTABLE, TROPHY_VTABLE as u64);
    c.sh(at(this, 0x58), half);
    Ok(this)
}
pub fn trophy_ctor_a(c: &mut Cpu) {
    adapt(c, trophy_ctor_a_entry)
}

fn trophy_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(trophy_ctor(c, this, a2, a3)?))
}

/// `OVScreenTrophy_ctor_2` (0x222358): as the yes/no dialog's constructor, with the trophy vtable.
/// Returns `this`.
pub fn trophy_ctor_2(c: &mut Cpu, this: u64, a1: u64, owner: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1, owner, a3])?;
    wr(c, this, 0x98, owner);
    wr(c, this, 0x48, 0);
    wr(c, this, VTABLE, OV_SCREEN_VTABLE as u64);
    wr(c, this, 0x4c, 0);
    wr(c, this, 0x54, 0);
    let half = c.lhu(OV_DEFAULT_HALF);
    wr(c, this, VTABLE, TROPHY_VTABLE as u64);
    c.sh(at(this, 0x58), half);
    Ok(this)
}
pub fn trophy_ctor_2_a(c: &mut Cpu) {
    adapt(c, trophy_ctor_2_a_entry)
}

fn trophy_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let owner = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(trophy_ctor_2(c, this, a1, owner, a3)?))
}

/// `OVScreenTrophy_dtor` (0x2223c0): the base screen vtable, then the `cUIState` destructor with
/// the caller's own lanes. Returns the destructor's `v0`.
pub fn trophy_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, OV_SCREEN_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, flags, a2, a3])
}
pub fn trophy_dtor_a(c: &mut Cpu) {
    adapt(c, trophy_dtor_a_entry)
}

fn trophy_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(trophy_dtor(c, this, flags, a2, a3)?))
}

/// `SSXApp_GlobalCtors` (0x247e20): `SSXApp_StaticInitDestruct(1, 0xffff)`. Returns its `v0`.
pub fn ssxapp_global_ctors(c: &mut Cpu) -> R<u64> {
    call(c, STATIC_INIT_DESTRUCT, &[1, 0xffff])
}
pub fn ssxapp_global_ctors_a(c: &mut Cpu) {
    adapt(c, ssxapp_global_ctors_a_entry)
}

fn ssxapp_global_ctors_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(ssxapp_global_ctors(c)?))
}

/// `SSXApp_GlobalDtors` (0x247e40): `SSXApp_StaticInitDestruct(0, 0xffff)`. Returns its `v0`.
pub fn ssxapp_global_dtors(c: &mut Cpu) -> R<u64> {
    call(c, STATIC_INIT_DESTRUCT, &[0, 0xffff])
}
pub fn ssxapp_global_dtors_a(c: &mut Cpu) {
    adapt(c, ssxapp_global_dtors_a_entry)
}

fn ssxapp_global_dtors_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(ssxapp_global_dtors(c)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateMainMenu (ovstates.cpp) and NetFEState (festatebigradio.cpp).

/// The main menu state's screen (`+0x40`); the screen the main menu builds is `"07main_men"`.
const MAIN_MENU_SCREEN: u32 = 0x40;
const STR_MAIN_MENU_SCREEN: u32 = la(0x0046_0000, 0x30);
const EA_MEM_SET: u32 = 0x003e_6448;
/// The five network managers the main menu tears down when it opens.
const VOIP_MAN_DESTROY: u32 = 0x0026_6cd8;
const BUDDY_MAN_DESTROY: u32 = 0x0026_1008;
const LOBBY_MAN_DESTROY: u32 = 0x0025_b688;
const GAME_COMM_DESTROY: u32 = 0x0025_6c50;
const COMM_SYSTEM_DESTROY: u32 = 0x0025_5898;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_SET_FE_MUSIC_SCREEN: u32 = 0x0028_f140;
const UISTATE_ENABLE_ITEM: u32 = 0x0039_ffa0;
/// The words the main menu clears: the 0x20-byte block at `0x5308b8` and the word at `0x534b30`.
const MAIN_MENU_BLOCK: u64 = 0x0053_08b8;
const MAIN_MENU_WORD: u32 = 0x0053_4b30;
/// `"hl"`, `"3 help multi"`, `"btext5"`, `"ps2sq"`: the widgets the main menu shows on a
/// selection.
const STR_MAIN_MENU_SHOWN: [u32; 4] = [
    la(0x004a_0000, 0x17e0),
    la(0x0046_0000, 0xa0),
    la(0x004a_0000, 0x1458),
    la(0x004a_0000, 0x1460),
];

/// `cFEStateMainMenu_Init` (0x194aa8): creates and starts the `"07main_men"` screen (the engine
/// word is read before the hash call), clears the menu's globals, tears down the five network
/// managers, tells the `BELibrary` option interface and the audio system the front end is on the
/// main menu, and counts the two input groups that have a pending choice. Returns the count word
/// (`0` when the last group has none).
pub fn main_menu_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = hash_of(c, STR_MAIN_MENU_SCREEN)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, MAIN_MENU_SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    call(c, EA_MEM_SET, &[MAIN_MENU_BLOCK, 0, 0x20])?;
    wr(c, this, 0x48, 0);
    c.sb(at(this, 0x54), 0);
    for destroy in [
        VOIP_MAN_DESTROY,
        BUDDY_MAN_DESTROY,
        LOBBY_MAN_DESTROY,
        GAME_COMM_DESTROY,
        COMM_SYSTEM_DESTROY,
    ] {
        call(c, destroy, &[])?;
    }
    let app = gp_word(c, -0x848);
    let library = rd(c, app, 0x78);
    let interface = call(c, BE_GET_INTERFACE, &[library, 7])?;
    c.sw(MAIN_MENU_WORD, 0);
    vcall(c, interface, 0x0c, 0x08, &[])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_SET_FE_MUSIC_SCREEN, &[audio, 1])?;
    let engine = rd(c, this, ENGINE);
    let menu = rd(c, engine, 0x0c);
    c.sb(at(this, 0x55), 0);
    let mut result = 0;
    for group in 0..2u64 {
        wcall(c, menu, 0x160, &[group & 0xff])?;
        result = wcall(c, menu, 0x168, &[])?;
        if result != 0 {
            let pending = c.lbu(at(this, 0x55));
            result = addi(pending, 1);
            c.sb(at(this, 0x55), result);
        }
    }
    Ok(result)
}
pub fn main_menu_init_a(c: &mut Cpu) {
    adapt(c, main_menu_init_a_entry)
}

fn main_menu_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(main_menu_init(c, this)?))
}

/// `cFEStateMainMenu_OnChildEvent` (0x195328): event 0x15 answers 0x15 and every event but 0x16
/// answers 0x16. Event 0x16 asks the child (slot `0xb8`, argument 0); a nonzero answer copies the
/// pending item byte, flags the state and selects the item, then the four menu widgets are
/// shown. Returns the last widget call's `v0` (`0` when its widget is missing).
pub fn main_menu_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> R<u64> {
    if event == 0x15 {
        return Ok(0x15);
    }
    if event != 0x16 {
        return Ok(0x16);
    }
    let answer = wcall(c, child, 0xb8, &[0])?;
    if answer != 0 {
        let pending = c.lb(at(this, 0x50));
        let item = rd(c, this, 0x4c);
        c.sb(at(this, 0x14), pending);
        wr(c, this, 0x48, 1);
        call(c, UISTATE_ENABLE_ITEM, &[item, 2])?;
        let item = rd(c, this, 0x4c);
        vcall(c, this, VTABLE, 0x98, &[item, 5])?;
    }
    let mut result = 1;
    for name in STR_MAIN_MENU_SHOWN {
        let hash = hash_of(c, name)?;
        let screen = rd(c, this, MAIN_MENU_SCREEN);
        let widget = call(c, FIND_OBJECT, &[screen, hash])?;
        result = widget;
        if widget != 0 {
            result = wcall(c, widget, WIDGET_SET_VISIBLE, &[1, widget])?;
        }
    }
    Ok(result)
}
pub fn main_menu_on_child_event_a(c: &mut Cpu) {
    adapt(c, main_menu_on_child_event_a_entry)
}

fn main_menu_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(main_menu_on_child_event(c, this, child, event)?))
}

/// `NetFEState_OnWidgetAction` (0x1a8918): action 7 builds the network help popup (a 0x140-byte
/// `cFEStateNetHelpPopup`, marked open at `+0x50`), lets the state know through its slot `0xc8` and
/// pushes it on the engine's popup stack. `None` leaves `v0` as the caller had it (no widget); any
/// other action answers 7.
pub fn net_fe_state_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if action != 7 {
        return Ok(Some(7));
    }
    let popup = call(
        c,
        MEM_ALLOC_NAMED,
        &[0x140, STR_NET_HELP_POPUP as u64, 0x100, 0],
    )?;
    let engine = rd(c, this, ENGINE);
    let popup = call(c, NET_HELP_POPUP_CTOR, &[popup, engine, this])?;
    wr(c, popup, 0x50, 1);
    vcall(c, this, VTABLE, 0xc8, &[popup])?;
    let engine = rd(c, this, ENGINE);
    Ok(Some(call(c, PUSH_POPUP, &[addi(engine, 0x18), popup])?))
}
pub fn net_fe_state_on_widget_action_a(c: &mut Cpu) {
    adapt(c, net_fe_state_on_widget_action_a_entry)
}

fn net_fe_state_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(net_fe_state_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

const STR_NET_HELP_POPUP: u32 = la(0x0046_0000, 0x1a70);
const NET_HELP_POPUP_CTOR: u32 = 0x001d_9d48;
const POPUP_STACK_CURRENT: u32 = 0x0039_fae8;
const POPUP_CONFIRM_REBUILD: u32 = 0x001c_5dd8;

/// `NetFEState_ShowPopup` (0x1a9bc0): a popup already attached (`+0x2b8`) is only re-marked (the
/// flag byte at `+0x1d` becomes 5) and its confirm widget rebuilt; the popup that is already on
/// top of the stack is left alone (answers `0`); anything else is pushed on the engine's popup
/// stack. Returns the callee's `v0`.
pub fn net_fe_state_show_popup(c: &mut Cpu, this: u64, popup: u64) -> R<u64> {
    let screen = rd(c, this, 0x40);
    let owner = rd(c, screen, 0xd0);
    let engine = rd(c, owner, ENGINE);
    let current = call(c, POPUP_STACK_CURRENT, &[addi(engine, 0x18)])?;
    let attached = rd(c, popup, 0x2b8);
    if attached != 0 {
        let flags = rd(c, popup, 0x1c);
        wr(c, popup, 0x1c, (flags & 0xffff_ffff_ffff_c0ff) | 0x500);
        let confirm = rd(c, this, 0x6a0);
        return call(c, POPUP_CONFIRM_REBUILD, &[confirm]);
    }
    if popup == current {
        return Ok(attached);
    }
    let screen = rd(c, this, 0x40);
    let owner = rd(c, screen, 0xd0);
    let engine = rd(c, owner, ENGINE);
    call(c, PUSH_POPUP, &[addi(engine, 0x18), popup])
}
pub fn net_fe_state_show_popup_a(c: &mut Cpu) {
    adapt(c, net_fe_state_show_popup_a_entry)
}

fn net_fe_state_show_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    Ok(Out::raw(net_fe_state_show_popup(c, this, popup)?))
}

const FE_SET_ONLINE_MODE: u32 = 0x001a_86e8;
const BE_SET_GAME_MODE: u32 = 0x0014_5108;
const FE_OPTIONS_CTOR: u32 = 0x0018_87a0;
const UISTATE_CTOR_2: u32 = 0x0039_e318;
const SWITCH_STATE_IMMEDIATE: u32 = 0x0039_f320;
const COMM_SYSTEM_CREATE: u32 = 0x0025_5860;
const LOBBY_MAN_CREATE: u32 = 0x0025_b650;
const BUDDY_MAN_CREATE: u32 = 0x0026_0f80;
const VOIP_MAN_CREATE: u32 = 0x0026_6ca0;
const STR_FE_OPTIONS: u32 = la(0x0046_0000, -0x2968);
const STR_SELECT_MULTIPLAYER_POPUP: u32 = la(0x0046_0000, 0x80);
const SELECT_MULTIPLAYER_VTABLE: u32 = la(0x0047_0000, -0x6ae8);
/// `"2quick play"`, `"3multi play"`, `"4online"`: the widgets a ninth press hides.
const STR_MAIN_MENU_HIDDEN: [u32; 3] = [
    la(0x0046_0000, 0x60),
    la(0x0046_0000, 0x40),
    la(0x004a_0000, 0x17e8),
];
/// Widget slot that hides/shows with a flag (`+0x40`; the others use `+0x48`).
const WIDGET_SET_ENABLED: u32 = 0x40;

/// The state the engine's factory builds for the widget's action value (factory slot `slot`, the
/// factory itself stays live in `a3`), switched to unless there is none. Returns the switch's
/// `v0` (`0` without a state).
fn main_menu_switch(c: &mut Cpu, this: u64, widget: u64, slot: u32) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let value = rd(c, widget, WIDGET_ACTION_VALUE);
    let factory = rd(c, engine, 0);
    let state = vcall(c, factory, 0x04, slot, &[this, value, factory])?;
    if state == 0 {
        return Ok(state);
    }
    let engine = rd(c, this, ENGINE);
    call(c, SWITCH_STATE, &[addi(engine, 0x18), state])
}

/// `cFEStateMainMenu_OnWidgetAction` (0x194ea8): action 5 (accept) leaves the online mode, tells the
/// `BELibrary` race interface the game mode of the widget's action value (9: 1, 0xb: 0, 0x16 and
/// 0x31: 2; 0x31 also creates the four network managers; 5, 9, 0xb, 0x16 and 0x31 mark the state
/// at `+0x48`), then either opens the multiplayer popup (value 0x16 with the mark clear) or
/// switches to the state the factory's slot `0x20` builds; 6 switches to the state of slot `0x28`;
/// 7 switches immediately to the options state; 8 counts a byte at `+0x54` and from 7 on hides the
/// quick play, multi play and online widgets. `None` leaves `v0` as the caller had it (no widget);
/// other actions answer 5 below 7 and 8 from 7.
pub fn main_menu_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    match action {
        6 => Ok(Some(main_menu_switch(c, this, widget, 0x28)?)),
        5 => {
            call(c, FE_SET_ONLINE_MODE, &[0])?;
            let library = call(c, BE_GET_INSTANCE, &[])?;
            let interface = call(c, BE_GET_INTERFACE, &[library, 0])?;
            let index = addi(rd(c, widget, WIDGET_ACTION_VALUE), -5);
            if index < 0x2d {
                let mode = match index {
                    4 => Some(1),
                    6 => Some(0),
                    17 | 44 => Some(2),
                    _ => None,
                };
                if let Some(mode) = mode {
                    call(c, BE_SET_GAME_MODE, &[interface, mode])?;
                }
                if index == 44 {
                    call(c, COMM_SYSTEM_CREATE, &[])?;
                    call(c, LOBBY_MAN_CREATE, &[])?;
                    call(c, BUDDY_MAN_CREATE, &[])?;
                    call(c, VOIP_MAN_CREATE, &[])?;
                }
                if matches!(index, 0 | 4 | 6 | 17 | 44) {
                    wr(c, this, 0x48, 1);
                }
            }
            vcall(c, interface, 0x0c, 0x08, &[])?;
            let value = rd(c, widget, WIDGET_ACTION_VALUE);
            if value != 0x16 || rd(c, this, 0x48) != 0 {
                return Ok(Some(main_menu_switch(c, this, widget, 0x20)?));
            }
            let selected = c.lb(at(this, 0x14));
            wr(c, this, 0x50, selected);
            let popup = call(
                c,
                MEM_ALLOC_NAMED,
                &[0x4c, STR_SELECT_MULTIPLAYER_POPUP as u64, 0, 0],
            )?;
            let engine = rd(c, this, ENGINE);
            call(c, UISTATE_CTOR_2, &[popup, engine, this])?;
            let selected = rd(c, this, 0x50);
            let engine = rd(c, this, ENGINE);
            wr(c, popup, VTABLE, SELECT_MULTIPLAYER_VTABLE as u64);
            c.sb(at(popup, 0x15), sx(1u32 << ((selected as u32) & 31)));
            c.sb(at(popup, 0x48), 0);
            call(c, PUSH_POPUP, &[addi(engine, 0x18), popup])?;
            wr(c, this, 0x4c, widget);
            let mut result = 1;
            for name in STR_MAIN_MENU_SHOWN {
                let hash = hash_of(c, name)?;
                let screen = rd(c, this, MAIN_MENU_SCREEN);
                let found = call(c, FIND_OBJECT, &[screen, hash])?;
                result = found;
                if found != 0 {
                    result = wcall(c, found, WIDGET_SET_VISIBLE, &[0, found])?;
                }
            }
            Ok(Some(result))
        }
        7 => {
            let popup = call(c, MEM_ALLOC_NAMED, &[0x54, STR_FE_OPTIONS as u64, 0x100, 0])?;
            let engine = rd(c, this, ENGINE);
            let state = call(c, FE_OPTIONS_CTOR, &[popup, engine, 1])?;
            let flags = rd(c, state, 0x1c);
            wr(c, state, 0x1c, (flags & 0xffff_ffff_ffff_c0ff) | 0x100);
            let engine = rd(c, this, ENGINE);
            Ok(Some(call(
                c,
                SWITCH_STATE_IMMEDIATE,
                &[addi(engine, 0x18), state, 0, 0],
            )?))
        }
        8 => {
            let count = addi(c.lbu(at(this, 0x54)), 1);
            c.sb(at(this, 0x54), count);
            if ((count as u8) as i8) < 7 {
                return Ok(Some(count));
            }
            let mut result = 1;
            for name in STR_MAIN_MENU_HIDDEN {
                let hash = hash_of(c, name)?;
                let screen = rd(c, this, MAIN_MENU_SCREEN);
                let found = call(c, FIND_OBJECT, &[screen, hash])?;
                result = found;
                if found != 0 {
                    result = wcall(c, found, WIDGET_SET_ENABLED, &[0, found])?;
                }
            }
            Ok(Some(result))
        }
        _ => Ok(Some(if action < 7 { 5 } else { 8 })),
    }
}
pub fn main_menu_on_widget_action_a(c: &mut Cpu) {
    adapt(c, main_menu_on_widget_action_a_entry)
}

fn main_menu_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(main_menu_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

// ---------------------------------------------------------------------------------------------
// cFEStateBuyAttrib (festatebuyattrib.cpp).

/// `cFEStateBuyAttrib` field offsets.
mod ba {
    /// The pad number byte.
    pub const USER: u32 = 0x44;
    pub const SCREEN: u32 = 0x48;
    /// Seven attribute values, seven levels and seven purchased bonus points (words).
    pub const VALUES: u32 = 0x4c;
    pub const LEVELS: u32 = 0x68;
    pub const BONUS: u32 = 0x84;
    pub const TOTAL_COST: u32 = 0xa0;
    pub const MONEY: u32 = 0xa4;
    /// Nonzero while the buy popup is shown, and the widget behind it.
    pub const PROMPT_OPEN: u32 = 0xa8;
    pub const PROMPT_WIDGET: u32 = 0xac;
}

const STR_BUY_ATTRIB_SCREEN: u32 = la(0x0047_0000, -0x1008);
const STR_BUY_PROMPT: u32 = la(0x0047_0000, -0xff8);
const STR_BUY_PROMPT_TEXT: u32 = la(0x0047_0000, -0xfe0);
const STR_ATTRIB_MENU: u32 = la(0x0047_0000, -0xfc0);
const STR_BUY_YES: u32 = la(0x004a_0000, 0x2320);
const STR_BUY_NO: u32 = la(0x004a_0000, 0x2328);
const STR_ATTRIBUTE_COST: u32 = la(0x0047_0000, -0xf70);
const STR_CURRENT_MONEY: u32 = la(0x0047_0000, -0xf60);
const STR_HL_LEFT: u32 = la(0x004a_0000, 0x2330);
const STR_HL_RIGHT: u32 = la(0x0047_0000, -0xf90);
const STR_UITRICKBUY: u32 = la(0x0047_0000, -0xfb0);
const STR_POPUP_GROUP: u32 = la(0x0047_0000, -0xfa0);
const STR_TRANSITION_OUT: u32 = la(0x0047_0000, -0x1fb0);
/// The attribute ids of the seven rows (`0x4780b0`).
const ATTRIBUTE_IDS: u32 = la(0x0048_0000, -0x7f50);
/// The `float` the bars scale an attribute value by (`gp - 0x554c`) and the bar height.
const GP_BAR_SCALE: i32 = -0x554c;
const BAR_HEIGHT: u32 = 0x4140_0000;
/// Widget slots: the bar's vector setter and the buy popup's flag setter.
const WIDGET_SET_BAR: u32 = 0xa8;
const BE_ECON_FIRST: u32 = 0x0014_a080;
const BE_ECON_TOTAL: u32 = 0x0015_0928;
const BE_ECON_COST: u32 = 0x0015_0e50;
const BE_ECON_BUY: u32 = 0x0015_0c20;
const FORMAT_NUMBER: u32 = 0x0019_8af0;
const BUY_POPUP_CTOR: u32 = 0x001c_aba8;
const BUY_POPUP_SET_PARAMS: u32 = 0x001c_afc0;
const BUY_ATTRIB_ON_ACTIVATE_BASE: u32 = 0x0018_6518;
const BUY_ATTRIB_UPDATE_TOTAL_COST: u32 = 0x001f_5240;
const BUY_ATTRIB_UPDATE_LEVEL_TEXT: u32 = 0x001f_4ea8;
const BUY_ATTRIB_UPDATE_COST_TEXT: u32 = 0x001f_4fc0;
const BUY_ATTRIB_UPDATE_BARS: u32 = 0x001f_50b0;
const BUY_ATTRIB_UPDATE_MONEY: u32 = 0x001f_52a0;
const BUY_ATTRIB_COMMIT_PURCHASE: u32 = 0x001f_5300;
const SET_STRING_ID: u32 = 0x003a_1000;

/// `cFEStateBuyAttrib_Init` (0x1f4830): creates and starts the `"33buyattribs"` screen (the engine
/// word is read before the hash call), asks the economy interface for the player's money, clears
/// the cost and the popup flag, refreshes every text and bar, and tells the audio system the
/// front end is on screen 3. Returns the audio call's `v0`.
pub fn buy_attrib_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = hash_of(c, STR_BUY_ATTRIB_SCREEN)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, ba::SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 0xb])?;
    let first = call(c, BE_ECON_FIRST, &[0])?;
    let money = call(c, BE_ECON_TOTAL, &[interface, 0, first])?;
    wr(c, this, ba::PROMPT_OPEN, 0);
    wr(c, this, ba::TOTAL_COST, 0);
    wr(c, this, ba::MONEY, money);
    call(c, BUY_ATTRIB_UPDATE_TOTAL_COST, &[this])?;
    call(c, BUY_ATTRIB_UPDATE_LEVEL_TEXT, &[this])?;
    call(c, BUY_ATTRIB_UPDATE_COST_TEXT, &[this])?;
    call(c, BUY_ATTRIB_UPDATE_BARS, &[this])?;
    call(c, BUY_ATTRIB_UPDATE_MONEY, &[this])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_SET_FE_MUSIC_SCREEN, &[audio, 3])
}
pub fn buy_attrib_init_a(c: &mut Cpu) {
    adapt(c, buy_attrib_init_a_entry)
}

fn buy_attrib_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(buy_attrib_init(c, this)?))
}

/// `cFEStateBuyAttrib_OnWidgetCreated` (0x1f4910): the prompt text widget gets its string id, the
/// menu widget is remembered at `+0xac`, and the two answer widgets get their action value (0 for
/// `"Buy_yes"`, 1 for `"Buy_no"`). Returns the last value the old body left in `v0`.
pub fn buy_attrib_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let name = rd(c, widget, WIDGET_NAME_HASH);
    let hash = hash_of(c, STR_BUY_PROMPT)?;
    if name == hash {
        let text = hash_of(c, STR_BUY_PROMPT_TEXT)?;
        return call(c, SET_STRING_ID, &[widget, text]);
    }
    let name = rd(c, widget, WIDGET_NAME_HASH);
    let hash = hash_of(c, STR_ATTRIB_MENU)?;
    if name == hash {
        wr(c, this, ba::PROMPT_WIDGET, widget);
        return Ok(hash);
    }
    let name = rd(c, widget, WIDGET_NAME_HASH);
    let hash = hash_of(c, STR_BUY_YES)?;
    if name == hash {
        wr(c, widget, WIDGET_ACTION_VALUE, 0);
        return Ok(hash);
    }
    let name = rd(c, widget, WIDGET_NAME_HASH);
    let hash = hash_of(c, STR_BUY_NO)?;
    if name != hash {
        return Ok(hash);
    }
    wr(c, widget, WIDGET_ACTION_VALUE, 1);
    Ok(1)
}
pub fn buy_attrib_on_widget_created_a(c: &mut Cpu) {
    adapt(c, buy_attrib_on_widget_created_a_entry)
}

fn buy_attrib_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(buy_attrib_on_widget_created(c, this, widget)?))
}

/// `cFEStateBuyAttrib_TransitionIn` (0x1f49d0): refreshes the bars when `active` is nonzero (the
/// call gets every lane as it came in). Answers `0`.
pub fn buy_attrib_transition_in(c: &mut Cpu, this: u64, active: u64, a2: u64, a3: u64) -> R<u64> {
    if active != 0 {
        call(c, BUY_ATTRIB_UPDATE_BARS, &[this, active, a2, a3])?;
    }
    Ok(0)
}
pub fn buy_attrib_transition_in_a(c: &mut Cpu) {
    adapt(c, buy_attrib_transition_in_a_entry)
}

fn buy_attrib_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let active = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(buy_attrib_transition_in(c, this, active, a2, a3)?))
}

/// `cFEStateBuyAttrib_OnActivate` (0x1f49f8): `cFEState_OnActivate` with every lane as it came in,
/// then the popup widget (`+0xac`) is told (slot `0x38`, argument 1; the widget itself stays live
/// in `a2`). Returns that call's `v0`.
pub fn buy_attrib_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, BUY_ATTRIB_ON_ACTIVATE_BASE, &[this, a1, a2, a3])?;
    let widget = rd(c, this, ba::PROMPT_WIDGET);
    wcall(c, widget, WIDGET_SET_FLAG, &[1, widget])
}
pub fn buy_attrib_on_activate_a(c: &mut Cpu) {
    adapt(c, buy_attrib_on_activate_a_entry)
}

fn buy_attrib_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(buy_attrib_on_activate(c, this, a1, a2, a3)?))
}

/// `cFEStateBuyAttrib_OnWidgetNotify` (0x1f4a38): `0x101` for notifications below 8 and from 10 on,
/// `0x100` for 8 and 9 (unsigned whole-register compares).
pub fn buy_attrib_on_widget_notify(_c: &mut Cpu, notification: u64) -> u64 {
    if (8..10).contains(&notification) {
        0x100
    } else {
        0x101
    }
}
pub fn buy_attrib_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, buy_attrib_on_widget_notify_a_entry)
}

fn buy_attrib_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let notification = a.d(2);
    Ok(Out::raw(buy_attrib_on_widget_notify(c, notification)))
}

/// `cFEStateBuyAttrib_OnChildEvent` (0x1f4a60): event 0x16 from a child whose word at `+0x6c` is
/// nonzero commits the purchase (every lane as it came in). Answers 0x16 for every other event,
/// `0` for a child without the word, else the commit's `v0`.
pub fn buy_attrib_on_child_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    event: u64,
    a3: u64,
) -> R<u64> {
    if event != 0x16 {
        return Ok(0x16);
    }
    let flag = rd(c, child, 0x6c);
    if flag == 0 {
        return Ok(flag);
    }
    call(c, BUY_ATTRIB_COMMIT_PURCHASE, &[this, child, event, a3])
}
pub fn buy_attrib_on_child_event_a(c: &mut Cpu) {
    adapt(c, buy_attrib_on_child_event_a_entry)
}

fn buy_attrib_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(buy_attrib_on_child_event(
        c, this, child, event, a3,
    )?))
}

/// `cFEStateBuyAttrib_OnWidgetAction` (0x1f4a90): action 5 (accept) opens the buy popup when
/// something is in the cart and affordable, else sounds the error cue (4); action 6 (back) closes
/// the open popup or asks the engine's factory for the state the widget leads to, starts the
/// `"TransitionOut"` thread and switches to it. `None` leaves `v0` as the caller had it (no
/// widget); other actions answer 6.
pub fn buy_attrib_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if action == 5 {
        let money = rd(c, this, ba::MONEY);
        let cost = rd(c, this, ba::TOTAL_COST);
        if (money as i64) >= (cost as i64) && (cost as i64) > 0 {
            let popup = call(c, MEM_ALLOC_NAMED, &[0x70, STR_UITRICKBUY as u64, 0x100, 0])?;
            let engine = rd(c, this, ENGINE);
            let user = c.lb(at(this, ba::USER));
            let popup = call(c, BUY_POPUP_CTOR, &[popup, engine, this, user])?;
            let cost = rd(c, this, ba::TOTAL_COST);
            let money = rd(c, this, ba::MONEY);
            call(c, BUY_POPUP_SET_PARAMS, &[popup, 0, cost, money])?;
            let engine = rd(c, this, ENGINE);
            return Ok(Some(call(c, PUSH_POPUP, &[addi(engine, 0x18), popup])?));
        }
        let engine = rd(c, this, ENGINE);
        return Ok(Some(feedback(c, engine, 4)?.unwrap_or(engine)));
    }
    if action != 6 {
        return Ok(Some(6));
    }
    if rd(c, this, ba::PROMPT_OPEN) != 0 {
        wr(c, this, ba::PROMPT_OPEN, 0);
        call(c, UISTATE_HIDE_OBJECT, &[this, STR_POPUP_GROUP as u64])?;
        let popup_widget = rd(c, this, ba::PROMPT_WIDGET);
        return Ok(Some(wcall(
            c,
            popup_widget,
            WIDGET_SET_FLAG,
            &[1, popup_widget],
        )?));
    }
    let engine = rd(c, this, ENGINE);
    let value = rd(c, widget, WIDGET_ACTION_VALUE);
    let factory = rd(c, engine, 0);
    let state = vcall(c, factory, 0x04, 0x28, &[this, value, factory])?;
    if state == 0 {
        return Ok(Some(state));
    }
    let hash = hash_of(c, STR_TRANSITION_OUT)?;
    let screen = rd(c, this, ba::SCREEN);
    let thread = call(c, LOOKUP_VALUE, &[screen, hash])?;
    if thread != 0xffff {
        let screen = rd(c, this, ba::SCREEN);
        call(c, START_SCREEN, &[screen, thread & 0xffff, 1])?;
    }
    let engine = rd(c, this, ENGINE);
    Ok(Some(call(c, SWITCH_STATE, &[addi(engine, 0x18), state])?))
}
pub fn buy_attrib_on_widget_action_a(c: &mut Cpu) {
    adapt(c, buy_attrib_on_widget_action_a_entry)
}

fn buy_attrib_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(buy_attrib_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

/// The cue block of `PostInput`: starts the named `"hl left"`/`"hl right"` highlight thread if the
/// screen has it, then sounds the confirm cue (1).
fn buy_attrib_highlight(c: &mut Cpu, this: u64, name: u32) -> R<()> {
    let hash = hash_of(c, name)?;
    let screen = rd(c, this, ba::SCREEN);
    let thread = call(c, LOOKUP_VALUE, &[screen, hash])?;
    if thread != 0xffff {
        let screen = rd(c, this, ba::SCREEN);
        call(c, START_SCREEN, &[screen, thread & 0xffff, 1])?;
    }
    let engine = rd(c, this, ENGINE);
    feedback(c, engine, 1)?;
    Ok(())
}

/// `cFEStateBuyAttrib_PostInput` (0x1f4c30): while no popup is open, the input object's slot
/// `0x98` (left) removes one bonus point from the selected attribute row (refunding its cost) and
/// slot `0xa0` (right) buys one more (when the level is below 11, the money covers it and the
/// row's points still fall short of the next level); either sounds a cue (the highlight thread and
/// 1, or the error cue 4) and the bars are refreshed after a change. Returns the bar refresh's
/// `v0` after a change, else the word the old body left (the popup flag, or `this + 0x68`).
pub fn buy_attrib_post_input(c: &mut Cpu, this: u64, input: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_POST_INPUT, &[this, input, a2, a3])?;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 0xb])?;
    let name = hash_of(c, STR_ATTRIB_MENU)?;
    let menu = buy_attrib_find(c, this, name)?;
    let row = c.lbu(at(menu, 0x95)) as u32;
    let popup_open = rd(c, this, ba::PROMPT_OPEN);
    if popup_open != 0 {
        return Ok(popup_open);
    }
    let offset = row << 2;
    let bonus_at = at(this, ba::BONUS.wrapping_add(offset));
    let level_at = at(this, ba::LEVELS.wrapping_add(offset));
    let value_at = at(this, ba::VALUES.wrapping_add(offset));
    let left = wcall(c, input, 0x98, &[])?;
    if left != 0 {
        let bonus = c.lw(bonus_at);
        if (bonus as i64) <= 0 {
            let engine = rd(c, this, ENGINE);
            feedback(c, engine, 4)?;
        } else {
            c.sw(bonus_at, addi(bonus, -1));
            let level = c.lw(level_at);
            let cost = call(c, BE_ECON_COST, &[interface, addi(level, -1)])?;
            let total = rd(c, this, ba::TOTAL_COST);
            wr(c, this, ba::TOTAL_COST, sub32(total, cost));
            call(c, BUY_ATTRIB_UPDATE_TOTAL_COST, &[this])?;
            buy_attrib_highlight(c, this, STR_HL_LEFT)?;
        }
    } else {
        let right = wcall(c, input, 0xa0, &[])?;
        if right == 0 {
            return Ok(addi(this, ba::LEVELS as i32));
        }
        let level = c.lw(level_at);
        let cost = call(c, BE_ECON_COST, &[interface, addi(level, -1)])?;
        let level = c.lw(level_at);
        let total = rd(c, this, ba::TOTAL_COST);
        let needed = add32(cost, total);
        if (level as i64) >= 11 {
            let engine = rd(c, this, ENGINE);
            feedback(c, engine, 4)?;
        } else {
            let money = rd(c, this, ba::MONEY);
            if (money as i64) < (needed as i64) {
                let engine = rd(c, this, ENGINE);
                feedback(c, engine, 4)?;
            } else {
                let next = addi(level, 1);
                let bonus = c.lw(bonus_at);
                let value = c.lw(value_at);
                let limit = add32(sx((next as u32) << 2), next);
                let points = add32(value, bonus);
                if (points as i64) < (limit as i64) {
                    c.sw(bonus_at, addi(bonus, 1));
                    let level = c.lw(level_at);
                    let cost = call(c, BE_ECON_COST, &[interface, addi(level, -1)])?;
                    let total = rd(c, this, ba::TOTAL_COST);
                    wr(c, this, ba::TOTAL_COST, add32(total, cost));
                    call(c, BUY_ATTRIB_UPDATE_TOTAL_COST, &[this])?;
                    buy_attrib_highlight(c, this, STR_HL_RIGHT)?;
                }
            }
        }
    }
    call(c, BUY_ATTRIB_UPDATE_BARS, &[this])
}
pub fn buy_attrib_post_input_a(c: &mut Cpu) {
    adapt(c, buy_attrib_post_input_a_entry)
}

fn buy_attrib_post_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(buy_attrib_post_input(c, this, input, a2, a3)?))
}

/// The text widget named `name` on the state's screen, if it has one.
fn buy_attrib_find(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    let screen = rd(c, this, ba::SCREEN);
    call(c, FIND_OBJECT, &[screen, name])
}

/// Sets the text of the widget named by the string at `name` to the formatted number stored at
/// `this + field` (the shared body of `UpdateTotalCost` and `UpdateMoney`). Returns the last
/// call's `v0` (`0` when the widget is missing).
fn buy_attrib_update_number(c: &mut Cpu, this: u64, name: u32, field: u32) -> R<u64> {
    let hash = hash_of(c, name)?;
    let widget = buy_attrib_find(c, this, hash)?;
    if widget == 0 {
        return Ok(widget);
    }
    let amount = rd(c, this, field);
    let text = call(c, FORMAT_NUMBER, &[amount])?;
    call(c, SET_STRING, &[widget, text])
}

/// `cFEStateBuyAttrib_UpdateTotalCost` (0x1f5240): the `"AttributeCost"` text shows the cart cost.
pub fn buy_attrib_update_total_cost(c: &mut Cpu, this: u64) -> R<u64> {
    buy_attrib_update_number(c, this, STR_ATTRIBUTE_COST, ba::TOTAL_COST)
}
pub fn buy_attrib_update_total_cost_a(c: &mut Cpu) {
    adapt(c, buy_attrib_update_total_cost_a_entry)
}

fn buy_attrib_update_total_cost_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(buy_attrib_update_total_cost(c, this)?))
}

/// `cFEStateBuyAttrib_UpdateMoney` (0x1f52a0): the `"CurrentMoney"` text shows the player's money.
pub fn buy_attrib_update_money(c: &mut Cpu, this: u64) -> R<u64> {
    buy_attrib_update_number(c, this, STR_CURRENT_MONEY, ba::MONEY)
}
pub fn buy_attrib_update_money_a(c: &mut Cpu) {
    adapt(c, buy_attrib_update_money_a_entry)
}

fn buy_attrib_update_money_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(buy_attrib_update_money(c, this)?))
}

/// Lends `text` (NUL-terminated) below `sp` for one `SetString(widget, text)` call.
fn set_string_text(c: &mut Cpu, widget: u64, text: &str) -> R<u64> {
    lend(c, 0x40, |c, buffer| {
        for (i, byte) in text.bytes().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), byte as u64);
        }
        c.sb(buffer.wrapping_add(text.len() as u32), 0);
        call(c, SET_STRING, &[widget, sx(buffer)])
    })
}

/// `cFEStateBuyAttrib_UpdateLevelText` (0x1f4ea8): for each of the seven rows the level is the
/// attribute value divided by 5 (raising the row's stored level when it is higher), and the
/// `"lvl<row>"` widget shows `level.remainder*2`. The old body built both strings on its stack
/// with `sprintf`; here they are formatted natively (`"lvl<row>"` is only hashed). Always
/// answers `0`.
pub fn buy_attrib_update_level_text(c: &mut Cpu, this: u64) -> R<u64> {
    for row in 0..7u32 {
        let value = rd(c, this, ba::VALUES + 4 * row);
        let level = sx(((value as u32 as i32) / 5) as u32);
        let times_five = add32(sx((level as u32) << 2), level);
        let stored = rd(c, this, ba::LEVELS + 4 * row);
        if (stored as i64) < (level as i64) {
            wr(c, this, ba::LEVELS + 4 * row, level);
        }
        let remainder = sub32(value, times_five);
        let hash = hash_name(&format!("lvl{row}"));
        let widget = buy_attrib_find(c, this, hash)?;
        if widget != 0 {
            let text = format!(
                "{}.{}",
                level as u32 as i32,
                ((remainder as u32) << 1) as i32
            );
            set_string_text(c, widget, &text)?;
        }
    }
    Ok(0)
}
pub fn buy_attrib_update_level_text_a(c: &mut Cpu) {
    adapt(c, buy_attrib_update_level_text_a_entry)
}

fn buy_attrib_update_level_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(buy_attrib_update_level_text(c, this)?))
}

/// `cFEStateBuyAttrib_UpdateCostText` (0x1f4fc0): for each of the seven rows the `"cost<row>"`
/// widget shows the cost of the row's current level (the economy interface's attribute cost of
/// level - 1, formatted), hidden from level 11 on. Always answers `0`.
pub fn buy_attrib_update_cost_text(c: &mut Cpu, this: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 0xb])?;
    for row in 0..7u32 {
        let hash = hash_name(&format!("cost{row}"));
        let widget = buy_attrib_find(c, this, hash)?;
        if widget == 0 {
            continue;
        }
        let level = rd(c, this, ba::LEVELS + 4 * row);
        let cost = call(c, BE_ECON_COST, &[interface, addi(level, -1)])?;
        let text = call(c, FORMAT_NUMBER, &[cost])?;
        call(c, SET_STRING, &[widget, text])?;
        let level = rd(c, this, ba::LEVELS + 4 * row);
        if (level as i64) >= 11 {
            wcall(c, widget, WIDGET_SET_VISIBLE, &[0])?;
        }
    }
    Ok(0)
}
pub fn buy_attrib_update_cost_text_a(c: &mut Cpu) {
    adapt(c, buy_attrib_update_cost_text_a_entry)
}

fn buy_attrib_update_cost_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(buy_attrib_update_cost_text(c, this)?))
}

/// Sets one bar widget: the vector `(x, 12.0, 0.0)` is lent below `sp` for the setter call (slot
/// `0xa8`), then the widget is shown.
fn buy_attrib_set_bar(c: &mut Cpu, widget: u64, x: FpuF32) -> R<()> {
    lend(c, 0x10, |c, vector| -> R<()> {
        c.sw(vector, x.0 as u64);
        c.sw(vector.wrapping_add(4), BAR_HEIGHT as u64);
        c.sw(vector.wrapping_add(8), 0);
        wcall(c, widget, WIDGET_SET_BAR, &[sx(vector)])?;
        Ok(())
    })?;
    wcall(c, widget, WIDGET_SET_VISIBLE, &[1])?;
    Ok(())
}

/// `cFEStateBuyAttrib_UpdateBars` (0x1f50b0): for each of the seven rows the `"Vector<row>"` bar
/// is as long as the attribute value times the bar scale, and the `"under<row>"` bar as long as
/// the value plus the purchased points (floats exactly as the FPU rounds them). Always answers
/// `0`.
pub fn buy_attrib_update_bars(c: &mut Cpu, this: u64) -> R<u64> {
    let scale = FpuF32(gp_word(c, GP_BAR_SCALE) as u32);
    for row in 0..7u32 {
        let hash = hash_name(&format!("Vector{row}"));
        let widget = buy_attrib_find(c, this, hash)?;
        if widget != 0 {
            let value = rd(c, this, ba::VALUES + 4 * row) as u32 as i32;
            buy_attrib_set_bar(c, widget, FpuF32::from_i32(value) * scale)?;
        }
        let hash = hash_name(&format!("under{row}"));
        let widget = buy_attrib_find(c, this, hash)?;
        if widget != 0 {
            let value = rd(c, this, ba::VALUES + 4 * row) as u32;
            let bonus = rd(c, this, ba::BONUS + 4 * row) as u32;
            let points = bonus.wrapping_add(value) as i32;
            buy_attrib_set_bar(c, widget, FpuF32::from_i32(points) * scale)?;
        }
    }
    Ok(0)
}
pub fn buy_attrib_update_bars_a(c: &mut Cpu) {
    adapt(c, buy_attrib_update_bars_a_entry)
}

fn buy_attrib_update_bars_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(buy_attrib_update_bars(c, this)?))
}

/// `cFEStateBuyAttrib_CommitPurchase` (0x1f5300): spends the cart (money -= cost, cost = 0), closes
/// the popup, tells the economy interface to buy every bonus point of every row, folds the bonus
/// points into the attribute values and refreshes every text and bar. Returns the money text's
/// `v0`.
pub fn buy_attrib_commit_purchase(c: &mut Cpu, this: u64) -> R<u64> {
    let values = addi(this, ba::VALUES as i32);
    let bonus = addi(this, ba::BONUS as i32);
    let money = rd(c, this, ba::MONEY);
    let cost = rd(c, this, ba::TOTAL_COST);
    wr(c, this, ba::TOTAL_COST, 0);
    wr(c, this, ba::MONEY, sub32(money, cost));
    call(c, BUY_ATTRIB_UPDATE_TOTAL_COST, &[this])?;
    wr(c, this, ba::PROMPT_OPEN, 0);
    call(c, UISTATE_HIDE_OBJECT, &[this, STR_POPUP_GROUP as u64])?;
    let popup_widget = rd(c, this, ba::PROMPT_WIDGET);
    wcall(c, popup_widget, WIDGET_SET_FLAG, &[1, popup_widget])?;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 0xb])?;
    for row in 0..7u32 {
        let offset = 4 * row;
        let points = c.lw(at(bonus, offset));
        if (points as i64) <= 0 {
            continue;
        }
        let mut done = 0u64;
        loop {
            done = addi(done, 1);
            let first = call(c, BE_ECON_FIRST, &[0])?;
            let attribute = c.lw(ATTRIBUTE_IDS.wrapping_add(offset));
            call(c, BE_ECON_BUY, &[interface, 0, first, attribute])?;
            let points = c.lw(at(bonus, offset));
            if (done as i64) >= (points as i64) {
                break;
            }
        }
    }
    vcall(c, interface, 0x0c, 0x08, &[])?;
    for row in 0..7u32 {
        let offset = 4 * row;
        let value = c.lw(at(values, offset));
        let points = c.lw(at(bonus, offset));
        c.sw(at(values, offset), add32(value, points));
        c.sw(at(bonus, offset), 0);
    }
    call(c, BUY_ATTRIB_UPDATE_LEVEL_TEXT, &[this])?;
    call(c, BUY_ATTRIB_UPDATE_COST_TEXT, &[this])?;
    call(c, BUY_ATTRIB_UPDATE_BARS, &[this])?;
    call(c, BUY_ATTRIB_UPDATE_MONEY, &[this])
}
pub fn buy_attrib_commit_purchase_a(c: &mut Cpu) {
    adapt(c, buy_attrib_commit_purchase_a_entry)
}

fn buy_attrib_commit_purchase_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(buy_attrib_commit_purchase(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenYNDialog (ovtemplatedialog.cpp) and OVScreenTrophy (ovstatetrophy.cpp).

/// The overlay screens' own screen (`+0x40`) and the yes/no dialog's mode word (`+0x9c`).
const OV_SCREEN: u32 = 0x40;
const YN_MODE: u32 = 0x9c;
const STR_YN_SCREEN: u32 = la(0x0047_0000, 0x1af8);
const STR_YES: u32 = la(0x004a_0000, 0x23e0);
const STR_NO: u32 = la(0x004a_0000, 0x23e8);
const STR_TITLE_QUIT: u32 = la(0x0047_0000, 0x1b08);
const STR_TITLE_QUIT_CHALLENGE: u32 = la(0x0047_0000, 0x1b30);
const STR_YN_WIDGET: u32 = la(0x0047_0000, -0x17e8);
const STR_TROPHY_SCREEN: u32 = la(0x0047_0000, 0x1cd8);
/// The title text ids by mode 0..6 (restart event, quit game, restart challenge, quit challenge,
/// quit event question, give up, save before quit) and the one of every other mode.
const STR_YN_TITLES: [u32; 7] = [
    la(0x0047_0000, -0xa48),
    la(0x0047_0000, 0x1b18),
    la(0x0047_0000, -0x9e8),
    la(0x0047_0000, -0x9d0),
    la(0x0047_0000, 0x1b48),
    la(0x0047_0000, -0x9f8),
    la(0x0047_0000, -0x10f8),
];
const STR_YN_TITLE_OTHER: u32 = la(0x0047_0000, -0x9b8);
const OV_STATE_OVERLAY_INIT: u32 = 0x0020_a380;
const SET_SELECTION: u32 = 0x0039_b960;

/// The widget named `name` on the overlay's screen (the screen word is read after the hash call).
fn overlay_find(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
    let hash = hash_of(c, name)?;
    let screen = rd(c, this, OV_SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

/// `OVScreenYNDialog_Init` (0x20d338): creates and starts the `"87yndialog"` screen (the engine word
/// is read before the hash call), runs `cOVStateOverlay_Init`, tags the `"yes"` widget 0 and the
/// `"no"` widget 1, and sets the title text by mode (modes 1 and 6 also hide the
/// `"title_quitchallenge"` widget). Returns the last call's `v0`.
pub fn yn_dialog_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = hash_of(c, STR_YN_SCREEN)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, OV_SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    call(c, OV_STATE_OVERLAY_INIT, &[this])?;
    let yes = overlay_find(c, this, STR_YES)?;
    wr(c, yes, WIDGET_ACTION_VALUE, 0);
    let no = overlay_find(c, this, STR_NO)?;
    wr(c, no, WIDGET_ACTION_VALUE, 1);
    let title = overlay_find(c, this, STR_TITLE_QUIT)?;
    let mode = rd(c, this, YN_MODE);
    let text = if mode < 7 {
        STR_YN_TITLES[mode as usize]
    } else {
        STR_YN_TITLE_OTHER
    };
    let name = hash_of(c, text)?;
    let mut result = call(c, SET_STRING_ID, &[title, name])?;
    if mode == 1 || mode == 6 {
        let challenge = overlay_find(c, this, STR_TITLE_QUIT_CHALLENGE)?;
        result = wcall(c, challenge, WIDGET_SET_VISIBLE, &[0])?;
    }
    Ok(result)
}
pub fn yn_dialog_init_a(c: &mut Cpu) {
    adapt(c, yn_dialog_init_a_entry)
}

fn yn_dialog_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(yn_dialog_init(c, this)?))
}

/// `OVScreenYNDialog_OnWidgetCreated` (0x20d4f0): the `"Menu0000"` widget starts selected unless the
/// dialog is the save-before-quit one (mode 6). Returns the call's `v0` (the hash for any other
/// widget).
pub fn yn_dialog_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let name = rd(c, widget, WIDGET_NAME_HASH);
    let hash = hash_of(c, STR_YN_WIDGET)?;
    if name != hash {
        return Ok(hash);
    }
    let mode = rd(c, this, YN_MODE);
    call(c, SET_SELECTION, &[widget, (mode != 6) as u64])
}
pub fn yn_dialog_on_widget_created_a(c: &mut Cpu) {
    adapt(c, yn_dialog_on_widget_created_a_entry)
}

fn yn_dialog_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(yn_dialog_on_widget_created(c, this, widget)?))
}

/// `OVScreenYNDialog_OnWidgetNotify` (0x20d568): `0x100` for notifications 8 and 9, `0x101` for
/// everything else (unsigned whole-register compares).
pub fn yn_dialog_on_widget_notify(_c: &mut Cpu, notification: u64) -> u64 {
    if (8..10).contains(&notification) {
        0x100
    } else {
        0x101
    }
}
pub fn yn_dialog_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, yn_dialog_on_widget_notify_a_entry)
}

fn yn_dialog_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let notification = a.d(2);
    Ok(Out::raw(yn_dialog_on_widget_notify(c, notification)))
}

/// `OVScreenTrophy_Init` (0x20e938): creates and starts the `"34trophy"` screen (the engine word is
/// read before the hash call). Returns the start call's `v0` (`0` without a screen).
pub fn trophy_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = hash_of(c, STR_TROPHY_SCREEN)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, OV_SCREEN, screen);
    if screen == 0 {
        return Ok(screen);
    }
    call(c, START_SCREEN, &[screen, 0, 0])
}
pub fn trophy_init_a(c: &mut Cpu) {
    adapt(c, trophy_init_a_entry)
}

fn trophy_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(trophy_init(c, this)?))
}

/// `OVScreenTrophy_OnWidgetAction` (0x20e9a0): action 5 scales the pressed widget by `(1, 1, 0, 0)`
/// (the vector is lent below `sp` for the widget's slot `0x58` call) and switches to the state the
/// factory's slot `0x20` builds when the widget's action value is 1 (else to none); action 6
/// switches to the state the factory's slot `0x28` builds for the widget's action value. `None`
/// leaves `v0` as the caller had it (no widget); other actions answer 6.
pub fn trophy_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if action == 5 {
        lend(c, 0x10, |c, vector| -> R<()> {
            c.sw(vector, 0x3f80_0000);
            c.sw(vector.wrapping_add(4), 0x3f80_0000);
            c.sw(vector.wrapping_add(8), 0);
            c.sw(vector.wrapping_add(12), 0);
            wcall(c, widget, 0x58, &[sx(vector)])?;
            Ok(())
        })?;
        let mut state = 0;
        if rd(c, widget, WIDGET_ACTION_VALUE) == 1 {
            let engine = rd(c, this, ENGINE);
            let factory = rd(c, engine, 0);
            state = vcall(c, factory, 0x04, 0x20, &[this, 1, factory])?;
        }
        let engine = rd(c, this, ENGINE);
        return Ok(Some(call(c, SWITCH_STATE, &[addi(engine, 0x18), state])?));
    }
    if action != 6 {
        return Ok(Some(6));
    }
    let engine = rd(c, this, ENGINE);
    let value = rd(c, widget, WIDGET_ACTION_VALUE);
    let factory = rd(c, engine, 0);
    let state = vcall(c, factory, 0x04, 0x28, &[this, value, factory])?;
    if state == 0 {
        return Ok(Some(state));
    }
    let engine = rd(c, this, ENGINE);
    Ok(Some(call(c, SWITCH_STATE, &[addi(engine, 0x18), state])?))
}
pub fn trophy_on_widget_action_a(c: &mut Cpu) {
    adapt(c, trophy_on_widget_action_a_entry)
}

fn trophy_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(trophy_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

// ---------------------------------------------------------------------------------------------
// OVScreenFinalStandings (ovstatemap.cpp): the chat line.

/// The net-state block (`0x534b30`: its first word is the "chat on" flag, the sender prefix text
/// sits at `+0x498`), the message text of the screen (`+0x58`) and the global session pointer
/// (`gp - 0x204`).
const NET_STATE: u32 = 0x0053_4b30;
const NET_STATE_PREFIX: u32 = NET_STATE + 0x498;
const OV_CHAT_TEXT: u32 = 0x58;
const GP_NET_SESSION: i32 = -0x204;
/// `session->SendChat(text, 0x41)`: answers nonzero when the message was accepted.
const NET_SESSION_RECV_CHAT: u32 = 0x0025_8160;
const BX_STRING_DTOR: u32 = 0x0031_8260;
const BX_STRING_CTOR_CSTR: u32 = 0x0031_82d8;
const BX_STRING_APPEND_CSTR: u32 = 0x0031_8910;
const UI_TEXT_SCROLL_SET_STRING: u32 = 0x003a_19f8;
const UI_TEXT_SCROLL_TRIM: u32 = 0x001a_83d8;
/// The two popup widgets hidden and the chat text widget shown, by name.
const STR_CHAT_HIDE_A: u32 = la(0x0047_0000, -0x19a0);
const STR_CHAT_HIDE_B: u32 = la(0x0047_0000, -0x1808);
const STR_CHAT_LINE: u32 = la(0x0047_0000, -0x17f8);
/// The text between the sender prefix and the message.
const STR_CHAT_SEPARATOR: u32 = la(0x004a_0000, 0x2710);
/// The chat text widget's halfword fields the scroll layout reads.
const CHAT_LINE_FIELD_C4: u32 = 0xc4;
const CHAT_LINE_FIELD_C6: u32 = 0xc6;
const CHAT_LINE_FIELD_C8: u32 = 0xc8;

/// `OVScreenFinalStandings_RecvChatMessage` (0x20a4e0): fetches the library interface 7, then,
/// with the chat flag set, a screen and an open session that accepts the message text (`+0x58`),
/// hides the two old popup widgets, builds "prefix + separator + message" in a `cBXString`,
/// sets it on the chat line widget, lays it out and shows it. Returns 1 when a message was
/// shown, else 0.
///
/// The `cBXString` cell is the accepted bridge: typed code fills it with the three string calls
/// and lends it to the text/layout calls (a `cBXString` owned core needs `ssx3-game-bx` as a
/// dependency of this crate).
pub fn final_standings_recv_chat_message(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gp_word(c, GP_APP);
    let interface = rd(c, app, 0x78);
    call(c, BE_GET_INTERFACE, &[interface, 7])?;
    if c.lw(NET_STATE) == 0 {
        return Ok(0);
    }
    if rd(c, this, OV_SCREEN) == 0 {
        return Ok(0);
    }
    let session = gp_word(c, GP_NET_SESSION);
    if session == 0 || rd(c, session, 0) == 0 {
        return Ok(0);
    }
    let text = addi(this, OV_CHAT_TEXT as i32);
    if call(c, NET_SESSION_RECV_CHAT, &[session, text, 0x41])? == 0 {
        return Ok(0);
    }
    for name in [STR_CHAT_HIDE_A, STR_CHAT_HIDE_B] {
        let popup = overlay_find(c, this, name)?;
        if popup != 0 {
            wcall(c, popup, WIDGET_SET_VISIBLE, &[0])?;
        }
    }
    let line = overlay_find(c, this, STR_CHAT_LINE)?;
    let width = c.lhu(at(line, CHAT_LINE_FIELD_C8));
    let field_c4 = c.lhu(at(line, CHAT_LINE_FIELD_C4));
    let field_c6 = c.lhu(at(line, CHAT_LINE_FIELD_C6));
    let empty = (width == 0) as u64;
    lend(c, 0x10, |c, cell| {
        let cell = sx(cell);
        call(c, BX_STRING_CTOR_CSTR, &[cell, NET_STATE_PREFIX as u64])?;
        call(c, BX_STRING_APPEND_CSTR, &[cell, STR_CHAT_SEPARATOR as u64])?;
        call(c, BX_STRING_APPEND_CSTR, &[cell, text])?;
        let string = c.lw(cell as u32);
        call(c, UI_TEXT_SCROLL_SET_STRING, &[line, string])?;
        call(
            c,
            UI_TEXT_SCROLL_TRIM,
            &[line, 0x28, 4, width, field_c4, field_c6, empty, 1],
        )?;
        wcall(c, line, WIDGET_SET_VISIBLE, &[1])?;
        call(c, BX_STRING_DTOR, &[cell, 2])
    })?;
    Ok(1)
}
pub fn final_standings_recv_chat_message_a(c: &mut Cpu) {
    adapt(c, final_standings_recv_chat_message_a_entry)
}

fn final_standings_recv_chat_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(final_standings_recv_chat_message(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenYNDialog_OnWidgetAction (ovtemplatedialog.cpp).

/// The dialog state's owner (`+0x10`), player byte (`+0x14`) and result word (`+0x54`).
const OV_OWNER: u32 = 0x10;
const OV_PLAYER: u32 = 0x14;
const OV_RESULT: u32 = 0x54;
/// The application object's backend (`+0x78`), game (`+0x84`) and game-mode manager (`+0xc0`).
const APP_BACKEND: u32 = 0x78;
const APP_GAME: u32 = 0x84;
const APP_MODE_MAN: u32 = 0xc0;
/// The player's rider (`+0x18`); the game module, its AI, replay and UI owner are typed.
const PLAYER_RIDER: u32 = 0x18;
/// The race settings block: the game-mode word (`+0x40`), game mode byte (`+0x48`) and game
/// event byte (`+0x4a`); the byte at `0x535c11` is the "leave to the front end" flag.
const RACE_SETTINGS: u32 = 0x0053_5bc8;
const RACE_SETTINGS_MODE_WORD: u32 = 0x40;
const RACE_SETTINGS_GAME_MODE: u32 = 0x48;
const RACE_SETTINGS_EVENT: u32 = 0x4a;
const LEAVE_TO_FE_FLAG: u32 = 0x0053_5c11;
/// The global state-stack words: the state flag (`gp - 0x9f4`, set to 3 on every leave), the
/// stack depth (`gp - 0x69c`) and current entry (`gp - 0x6a0`), the stack of state ids at
/// `0x5366e8` and the id table at `0x4428f0`; the replay flag (`gp - 0x9e8`), the race start
/// words (`gp - 0x1f34` mode, `gp - 0x1f38` start flag) and the word at `gp + 0xce8`.
const GP_STATE_FLAG: i32 = -0x9f4;
const GP_STACK_DEPTH: i32 = -0x69c;
const GP_STACK_CURRENT: i32 = -0x6a0;
const GP_REPLAY_FLAG: i32 = -0x9e8;
const GP_RACE_MODE: i32 = -0x1f34;
const GP_RACE_START: i32 = -0x1f38;
const GP_PDA_STATE: i32 = 0xce8;
const STATE_ID_STACK: u32 = 0x0053_66e8;
const STATE_ID_TABLE: u32 = 0x0044_28f0;
/// The popups' allocation name (`0x46f9c0`).
const STR_POPUP_NAME: u32 = la(0x0047_0000, -0x640);
const BE_SET_STATE: u32 = 0x0014_de68;
const RACE_SET_GAME_MODE: u32 = 0x0014_4df0;
const RACE_SET_GAME_EVENT: u32 = 0x0014_51e8;
const GAME_MODE_INIT: u32 = 0x0023_8160;
const GAME_MODE_STOP: u32 = 0x0023_8348;
const GAME_EXIT: u32 = 0x0023_0488;
const GAME_RESTART: u32 = 0x0023_02a8;
const GAME_START: u32 = 0x0023_1250;
const GAME_PREPARE: u32 = 0x0023_0180;
const REPLAY_STOP: u32 = 0x0027_06f0;
const NET_SESSION_CLOSE: u32 = 0x0025_7610;
const OPEN_SCREEN: u32 = 0x0020_ab50;
const PDA_TEMPLATE_OPEN: u32 = 0x0020_d110;
const PDA_STATE_LEAVE: u32 = 0x0030_b758;
const WORLD_RESET: u32 = 0x0012_8a10;
const RIDER_SET_STATE: u32 = 0x0011_de60;
const RIDER_SET_FLAG: u32 = 0x0011_df18;
const RIDER_QUIT_EVENT: u32 = 0x0012_53d0;
const PROFILE_SAVE_PDA_CTOR: u32 = 0x0021_1088;
const UISTATE_STACK_PUSH_SPECIAL: u32 = 0x0039_f320;
const UISTATE_STACK_POP: u32 = 0x0039_f190;

/// The application's game object (`gp - 0x848` -> `+0x84`).
fn dialog_game(c: &mut Cpu) -> u64 {
    let app = gp_word(c, GP_APP);
    rd(c, app, APP_GAME)
}

/// `cReplay_stopAutoReplay(game->replay)`.
fn dialog_stop_replay(c: &mut Cpu) -> R<()> {
    let replay = dialog_module_word(c, |g| g.replay);
    call(c, REPLAY_STOP, &[replay])?;
    Ok(())
}

/// Pops the game-state stack: the state flag becomes 3, the depth drops by one and the current
/// entry is the id table's entry for the id now on top.
fn dialog_pop_state(c: &mut Cpu) {
    let top = (gp_word(c, GP_STACK_DEPTH) as u32).wrapping_sub(1);
    gp_set(c, GP_STATE_FLAG, 3);
    let id = c.lw(STATE_ID_STACK.wrapping_add(top << 2)) as u32;
    gp_set(c, GP_STACK_DEPTH, top as u64);
    let entry = c.lw(STATE_ID_TABLE.wrapping_add(id << 2));
    gp_set(c, GP_STACK_CURRENT, entry);
}

/// The dialog's play-out: starts the `"transition out"` thread of its screen when it has one.
fn dialog_play_out(c: &mut Cpu, this: u64) -> R<()> {
    let hash = hash_of(c, STR_TRANSITION_OUT)?;
    let screen = rd(c, this, OV_SCREEN);
    let thread = call(c, LOOKUP_VALUE, &[screen, hash])?;
    if thread != 0xffff {
        let screen = rd(c, this, OV_SCREEN);
        call(c, START_SCREEN, &[screen, thread & 0xffff, 1])?;
    }
    Ok(())
}

/// The race interface's start (its vtable, behind `+0x0c`, slot `0x08`).
fn dialog_start_race(c: &mut Cpu, iface: u64) -> R<()> {
    vcall(c, iface, 0x0c, 0x08, &[])?;
    Ok(())
}

/// Pops one UI state of the dialog's owner (`owner + 0x18`) with the flag 1.
fn dialog_pop_owner(c: &mut Cpu, this: u64) -> R<()> {
    let owner = rd(c, this, OV_OWNER);
    call(c, UISTATE_STACK_POP, &[addi(owner, 0x18), 1])?;
    Ok(())
}

/// `cGame_exit(game, flag)` with the game read at the call.
fn dialog_exit_game(c: &mut Cpu, flag: u64) -> R<()> {
    let game = dialog_game(c);
    call(c, GAME_EXIT, &[game, flag])?;
    Ok(())
}

/// A word of the typed `GameModule` of the game, sign-extended.
fn dialog_module_word(c: &mut Cpu, f: impl FnOnce(&GameModule) -> u32) -> u64 {
    let game = dialog_game(c);
    sx(c.read_object::<GameModule, _>(game as u32, f))
}

/// The rider of the game's player (`game->ai->players[0]->rider`): the module and the AI are
/// typed objects, read live.
fn dialog_rider(c: &mut Cpu) -> u64 {
    let ai = dialog_module_word(c, |g| g.ai);
    // `players[0]` is the word after the six riders.
    let player = sx(ai_table_word(c, ai as u32, 6));
    rd(c, player, PLAYER_RIDER)
}

/// "Yes" on a type-0 dialog (the restart question): an event of 6..11 restarts the race as a
/// new race mode (14, 15 or 16 by event), anything else restarts the replay state or the game.
fn dialog_restart(c: &mut Cpu) -> R<()> {
    let event = c.lb(RACE_SETTINGS + RACE_SETTINGS_EVENT);
    let replay = gp_word(c, GP_REPLAY_FLAG);
    if (event as u32).wrapping_sub(6) < 6 {
        if replay != 0 {
            dialog_pop_state(c);
        } else {
            dialog_stop_replay(c)?;
            gp_set(c, GP_STATE_FLAG, 3);
        }
        let mode: u64 = match event {
            7 | 10 => 0xf,
            8 | 11 => 0x10,
            _ => 0xe,
        };
        let app = gp_word(c, GP_APP);
        let backend = rd(c, app, APP_BACKEND);
        let iface = call(c, BE_GET_INTERFACE, &[backend, 0])?;
        let app = gp_word(c, GP_APP);
        let mode_man = rd(c, app, APP_MODE_MAN);
        call(c, BE_SET_STATE, &[0])?;
        let game_mode = c.lb(RACE_SETTINGS + RACE_SETTINGS_GAME_MODE);
        call(c, RACE_SET_GAME_MODE, &[iface, game_mode])?;
        call(c, RACE_SET_GAME_EVENT, &[iface, event])?;
        c.sw(RACE_SETTINGS + RACE_SETTINGS_MODE_WORD, mode);
        gp_set(c, GP_RACE_MODE, mode);
        gp_set(c, GP_RACE_START, 1);
        dialog_start_race(c, iface)?;
        let event = c.lb(RACE_SETTINGS + RACE_SETTINGS_EVENT);
        call(c, GAME_MODE_INIT, &[mode_man, event])?;
        dialog_exit_game(c, 1)
    } else if replay != 0 {
        dialog_pop_state(c);
        let game = dialog_game(c);
        call(c, GAME_RESTART, &[game])?;
        Ok(())
    } else {
        dialog_stop_replay(c)?;
        let app = gp_word(c, GP_APP);
        let mode_man = rd(c, app, APP_MODE_MAN);
        call(c, GAME_MODE_STOP, &[mode_man])?;
        let game = dialog_game(c);
        call(c, GAME_START, &[game, 0xd, 0, 1])?;
        gp_set(c, GP_STATE_FLAG, 3);
        Ok(())
    }
}

/// "Yes" on a type-1 dialog (quit the game): stops the replay, closes the net session, and then
/// either leaves the game (the front-end flag) or opens the PDA templates. The binary tests the
/// online interface's flag for an autosave popup, but its flag register is cleared just before,
/// so that popup is never made.
fn dialog_quit_game(c: &mut Cpu, this: u64) -> R<()> {
    dialog_stop_replay(c)?;
    wr(c, this, OV_RESULT, 0);
    let backend = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[backend, 4])?;
    let session = gp_word(c, GP_NET_SESSION);
    if session != 0 {
        call(c, NET_SESSION_CLOSE, &[session, 0])?;
    }
    let app = gp_word(c, GP_APP);
    let backend = rd(c, app, APP_BACKEND);
    call(c, BE_GET_INTERFACE, &[backend, 7])?;
    let backend = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[backend, 0])?;
    if c.lb(LEAVE_TO_FE_FLAG) != 0 {
        dialog_exit_game(c, 0)
    } else {
        call(c, OPEN_SCREEN, &[0x26])?;
        call(c, PDA_TEMPLATE_OPEN, &[])?;
        Ok(())
    }
}

/// "Yes" on a type-4 dialog (restart the event): a new race of event 12, mode 4.
fn dialog_restart_event(c: &mut Cpu) -> R<()> {
    dialog_stop_replay(c)?;
    gp_set(c, GP_STATE_FLAG, 3);
    let backend = call(c, BE_GET_INSTANCE, &[])?;
    let iface = call(c, BE_GET_INTERFACE, &[backend, 0])?;
    let backend = call(c, BE_GET_INSTANCE, &[])?;
    let extra = call(c, BE_GET_INTERFACE, &[backend, 0xa])?;
    call(c, BE_SET_STATE, &[0])?;
    call(c, RACE_SET_GAME_EVENT, &[iface, 0xc])?;
    call(c, RACE_SET_GAME_MODE, &[iface, 4])?;
    dialog_start_race(c, iface)?;
    let app = gp_word(c, GP_APP);
    let mode_man = rd(c, app, APP_MODE_MAN);
    call(c, GAME_MODE_INIT, &[mode_man, 0xc])?;
    let world = dialog_module_word(c, |g| g.ai);
    call(c, WORLD_RESET, &[world])?;
    wr(c, extra, 0x10, 1);
    let game = dialog_game(c);
    call(c, GAME_START, &[game, 1, 1, 0])?;
    let game = dialog_game(c);
    call(c, GAME_PREPARE, &[game])?;
    let rider = dialog_rider(c);
    call(c, RIDER_SET_STATE, &[rider, 1, 2])?;
    let rider = dialog_rider(c);
    call(c, RIDER_SET_FLAG, &[rider, 1])?;
    Ok(())
}

/// "Yes" on a type-6 dialog (save before quit): pushes the profile-save PDA popup as a special
/// state of the game's UI owner.
fn dialog_save_popup(c: &mut Cpu, this: u64) -> R<()> {
    wr(c, this, OV_RESULT, 0);
    let ui_owner = dialog_module_word(c, |g| g.ui_engine);
    let memory = call(
        c,
        MEM_ALLOC_NAMED,
        &[0x27c, STR_POPUP_NAME as u64, 0x100, 0],
    )?;
    let owner = rd(c, this, OV_OWNER);
    let player = c.lbu(at(this, OV_PLAYER));
    let popup = call(c, PROFILE_SAVE_PDA_CTOR, &[memory, owner, player, 0x18])?;
    let flags = rd(c, popup, 0x1c);
    wr(c, popup, 0x1c, (flags & 0xffff_ffff_ffff_c0ff) | 0x100);
    call(
        c,
        UISTATE_STACK_PUSH_SPECIAL,
        &[addi(ui_owner, 0x18), popup, 0, 0],
    )?;
    Ok(())
}

/// The "yes" button (action value 0) of the dialog, by dialog type (`+0x9c`, 0..6): the result
/// word becomes 1 first, a type of 7 or more does nothing else.
fn dialog_yes(c: &mut Cpu, this: u64) -> R<()> {
    wr(c, this, OV_RESULT, 1);
    let kind = rd(c, this, YN_MODE);
    if kind >= 7 {
        return Ok(());
    }
    match kind {
        0 => dialog_restart(c),
        1 => dialog_quit_game(c, this),
        2 => {
            call(c, OPEN_SCREEN, &[0x1d])?;
            Ok(())
        }
        3 => {
            let state = gp_word(c, GP_PDA_STATE);
            dialog_pop_state(c);
            call(c, PDA_STATE_LEAVE, &[state])?;
            Ok(())
        }
        4 => dialog_restart_event(c),
        5 => {
            dialog_pop_state(c);
            let rider = dialog_rider(c);
            call(c, RIDER_QUIT_EVENT, &[rider])?;
            Ok(())
        }
        _ => dialog_save_popup(c, this),
    }
}

/// `OVScreenYNDialog_OnWidgetAction` (0x20d590): after fetching the race interface (unused),
/// nothing happens without a widget. Event 5 (a button): plays the dialog out, then action value
/// 0 (yes) runs the dialog type's answer and action value 1 (no) leaves the state (a save-before-quit
/// dialog sets its result to 1 and leaves the game instead). Event 6 (cancel): any type but 6
/// plays out and leaves the state. A void function.
pub fn yn_dialog_on_widget_action(c: &mut Cpu, this: u64, widget: u64, event: u64) -> R<()> {
    let backend = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[backend, 0])?;
    if widget == 0 {
        return Ok(());
    }
    if event == 5 {
        dialog_play_out(c, this)?;
        let action = rd(c, widget, WIDGET_ACTION_VALUE);
        if action == 0 {
            dialog_yes(c, this)
        } else if action == 1 {
            if rd(c, this, YN_MODE) == 6 {
                wr(c, this, OV_RESULT, action);
                dialog_exit_game(c, 0)
            } else {
                dialog_pop_owner(c, this)
            }
        } else {
            Ok(())
        }
    } else if event == 6 {
        if rd(c, this, YN_MODE) != 6 {
            dialog_play_out(c, this)?;
            dialog_pop_owner(c, this)?;
        }
        Ok(())
    } else {
        Ok(())
    }
}
/// The adapter of the void function: nothing is left in `v0`.
pub fn yn_dialog_on_widget_action_a(c: &mut Cpu) {
    adapt(c, yn_dialog_on_widget_action_a_entry)
}

fn yn_dialog_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let event = a.d(2);
    yn_dialog_on_widget_action(c, this, widget, event)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// cSplashManager (seg_1F1548): the splash particle manager. Drops (0x3c bytes each) and crystals
// (0x4c bytes each) live in the manager object at their original offsets.

/// `cSplashManager` words that stay guest (the other fields are typed, `splash.rs`).
mod sp {
    pub const VTABLE: u32 = 0x0c;
    #[cfg(test)]
    pub const DROP_COUNT: u32 = 0x14;
    #[cfg(test)]
    pub const CRYSTAL_COUNT: u32 = 0x18;
    #[cfg(test)]
    pub const REFERENCE: u32 = 0x1010;
    #[cfg(test)]
    pub const STATE_1020: u32 = 0x1020;
    #[cfg(test)]
    pub const EMIT_REMAINDER: u32 = 0x1024;
    #[cfg(test)]
    pub const SNOW_AMOUNT: u32 = 0x1028;
}

const SPLASH_VTABLE: u32 = la(0x0049_0000, -0x7dd0);
const SPLASH_BASE_CTOR: u32 = 0x0035_4648;
const SPLASH_BASE_DTOR: u32 = 0x0035_46c8;
const SPLASH_INIT_FIELD0: u32 = 0x002f_2588;
const SPLASH_INIT_FIELD4: u32 = 0x002f_2d60;
const SPLASH_INIT_DROP: u32 = 0x002f_2598;
const SPLASH_RESET: u32 = 0x002f_39c8;
const SPLASH_GET_VIEW: u32 = 0x0023_06a8;
const SPLASH_ADD_FROM_POINT: u32 = 0x002f_4260;
/// The engine's game-module word (`gp - 0x848`) and the `+0x84` chain to the view manager.
const GP_APP: i32 = -0x848;
const APP_MODULE: u32 = 0x84;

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

/// A float word at `address`.
fn rd_f(c: &mut Cpu, address: u32) -> FpuF32 {
    FpuF32(c.lw(address) as u32)
}

/// The float with the bits of the typed field.
fn fl(x: f32) -> FpuF32 {
    FpuF32(x.to_bits())
}

/// The typed field with the bits of the float.
fn bf(x: FpuF32) -> f32 {
    f32::from_bits(x.0)
}

/// The two floats of an eight-byte word (the low word first).
fn pair(word: u64) -> [f32; 2] {
    [
        f32::from_bits(word as u32),
        f32::from_bits((word >> 32) as u32),
    ]
}

/// The quadword of four floats (lane 0 in the low word).
fn quad_bits(lanes: [f32; 4]) -> u128 {
    lanes
        .iter()
        .enumerate()
        .fold(0, |bits, (i, x)| bits | (x.to_bits() as u128) << (32 * i))
}

/// The index of an element of a manager's list; one outside the 30 halts (the original ran past
/// the arrays).
fn element_index(c: &mut Cpu, entry: u32, what: &str, index: i64) -> Option<u32> {
    if (0..MAX_ELEMENTS as i64).contains(&index) {
        return Some(index as u32);
    }
    c.fatal(
        entry,
        &format!("cSplashManager: {what} {index} of {MAX_ELEMENTS}"),
    );
    None
}

/// A float word of the game's global area (`gp + offset`).
fn gp_f(c: &mut Cpu, offset: i32) -> FpuF32 {
    let address = gp_at(c, offset);
    rd_f(c, address)
}

/// `cSplashManager_InitField0` (0x2f2588): the drop's constructor. Adopts the drop (the first
/// word, `active`, is cleared). Returns `this`.
pub fn splash_init_field0(c: &mut Cpu, this: u64) -> u64 {
    c.object::<SplashDrop>(this as u32).d.active = 0;
    this
}
pub fn splash_init_field0_a(c: &mut Cpu) {
    adapt(c, splash_init_field0_a_entry)
}

fn splash_init_field0_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(splash_init_field0(c, this)))
}

/// `cSplashManager_InitField4` (0x2f2d60): the crystal's constructor. Adopts the crystal (the
/// second word, `active`, is cleared). Returns `this`.
pub fn splash_init_field4(c: &mut Cpu, this: u64) -> u64 {
    c.object::<SplashCrystal>(this as u32).c.active = 0;
    this
}
pub fn splash_init_field4_a(c: &mut Cpu) {
    adapt(c, splash_init_field4_a_entry)
}

fn splash_init_field4_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(splash_init_field4(c, this)))
}

/// `cSplashManager_Reset` (0x2f39c8): clears the emit remainder, the snow state and both counts.
pub fn splash_reset(c: &mut Cpu, this: u64) {
    with_splash(c, this as u32, |m| {
        m.snowfall = 0.0;
        m.camera_valid = 0;
        m.splashes_to_add = 0.0;
        m.drop_count = 0;
        m.crystal_count = 0;
    });
}
pub fn splash_reset_a(c: &mut Cpu) {
    adapt(c, splash_reset_a_entry)
}

fn splash_reset_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    splash_reset(c, this);
    Ok(Out::VOID)
}

/// `cSplashManager_ctor` (0x2f3550): adopts the manager's head, then the base constructor with
/// the caller's lanes, the view (`a2`), the zeroed counts, the vtable, every drop and crystal
/// constructor, the camera words cleared with `1.0` in the last lane of the camera position, and
/// a reset. Returns `this`.
pub fn splash_ctor(c: &mut Cpu, this: u64, a1: u64, owner: u64, a3: u64) -> R<u64> {
    let manager = this as u32;
    c.object::<SplashManager>(manager);
    call(c, SPLASH_BASE_CTOR, &[this, a1, owner, a3])?;
    with_splash(c, manager, |m| {
        m.view = owner as u32;
        m.drop_count = 0;
        m.crystal_count = 0;
    });
    wr(c, this, sp::VTABLE, SPLASH_VTABLE as u64);
    for i in 0..MAX_ELEMENTS {
        call(
            c,
            SPLASH_INIT_FIELD0,
            &[sx(SplashManager::drop_at(manager, i))],
        )?;
    }
    for i in 0..MAX_ELEMENTS {
        call(
            c,
            SPLASH_INIT_FIELD4,
            &[sx(SplashManager::crystal_at(manager, i))],
        )?;
    }
    with_splash(c, manager, |m| {
        m.camera_valid = 0;
        m.last_camera = [0.0, 0.0, 0.0, 1.0];
        m.camera_speed = 0.0;
        m.splashes_to_add = 0.0;
    });
    call(c, SPLASH_RESET, &[this])?;
    Ok(this)
}
pub fn splash_ctor_a(c: &mut Cpu) {
    adapt(c, splash_ctor_a_entry)
}

fn splash_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let owner = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(splash_ctor(c, this, a1, owner, a3)?))
}

/// `cSplashManager_dtor` (0x2f3618): the vtable word, then the base destructor with the caller's
/// own lanes. Returns the destructor's `v0`.
pub fn splash_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, sp::VTABLE, SPLASH_VTABLE as u64);
    call(c, SPLASH_BASE_DTOR, &[this, flags, a2, a3])
}
pub fn splash_dtor_a(c: &mut Cpu) {
    adapt(c, splash_dtor_a_entry)
}

fn splash_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(splash_dtor(c, this, flags, a2, a3)?))
}

/// `cSplashManager_AddDrop` (0x2f37a8): while fewer than the global limit (`gp + 0x1164`) of drops
/// are live, the position (eight bytes at `position`, read through a peek: a crystal's position
/// may be typed, and lent to the call on the stack) initialises the next drop slot (`a2` goes
/// through) and the count grows. Returns the new count (`0` at the limit). A count outside the
/// list halts.
pub fn splash_add_drop(c: &mut Cpu, this: u64, position: u64, a2: u64) -> R<u64> {
    let manager = this as u32;
    let limit = gp_word(c, 0x1164);
    let count = read_splash(c, manager, |m| m.drop_count) as i64;
    if count >= (limit as i64) {
        return Ok(0);
    }
    let Some(index) = element_index(c, SPLASH_ADD_DROP, "drop", count) else {
        return Ok(0);
    };
    let drop = sx(SplashManager::drop_at(manager, index));
    let word = c.peek_span(position as u32, 8, |c| load64(c, position as u32));
    lend(c, 0x10, |c, buffer| {
        store64(c, buffer, word);
        call(c, SPLASH_INIT_DROP, &[drop, sx(buffer), a2])
    })?;
    let count = with_splash(c, manager, |m| {
        m.drop_count = m.drop_count.wrapping_add(1);
        m.drop_count
    });
    Ok(sx(count as u32))
}
pub fn splash_add_drop_a(c: &mut Cpu) {
    adapt(c, splash_add_drop_a_entry)
}

fn splash_add_drop_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let position = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(splash_add_drop(c, this, position, a2)?))
}

/// `cSplashManager_SetSnowAmount` (0x2f4330): stores the amount; above the threshold
/// (`gp + 0x1190`) it also raises the emit remainder by `amount * (camera speed + 10) * (gp +
/// 0x1194 * gp - 0x38f4)` (floats exactly as the FPU rounds them).
pub fn splash_set_snow_amount(c: &mut Cpu, this: u64, amount: FpuF32) {
    let manager = this as u32;
    let threshold = gp_f(c, 0x1190);
    let (speed, remainder) = with_splash(c, manager, |m| {
        m.snowfall = bf(amount);
        (fl(m.camera_speed), fl(m.splashes_to_add))
    });
    if !threshold.lt(amount) {
        return;
    }
    let scale = gp_f(c, 0x1194);
    let sum = speed + FpuF32(0x4120_0000);
    let gain = gp_f(c, -0x38f4);
    let rate = scale * gain;
    let delta = ssx3_game_base::tick::step_from_frame60(c, (amount * sum) * rate);
    with_splash(c, manager, |m| m.splashes_to_add = bf(remainder + delta));
}
pub fn splash_set_snow_amount_a(c: &mut Cpu) {
    adapt(c, splash_set_snow_amount_a_entry)
}

fn splash_set_snow_amount_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let amount = a.f(0);
    splash_set_snow_amount(c, this, amount);
    Ok(Out::VOID)
}

/// The game module's view manager word (typed `GameModule` read).
fn module_views(c: &mut Cpu, module: u64) -> u64 {
    sx(c.read_object::<GameModule, _>(module as u32, |g| g.view_man))
}

/// The chain `gp - 0x848` -> `+0x84` (the game module, returned) -> its view manager's
/// `m_uiNumView` (sign-extended, as the `lw` it replaces).
fn module_view_count(c: &mut Cpu, app: u64) -> (u64, u64) {
    let module = rd(c, app, APP_MODULE);
    let views = module_views(c, module);
    (module, sx(view_count(c, views as u32)))
}

/// `cSplashManager_ResetForCamera` (0x2f41a8): for every view whose camera
/// (`PlayerCamera[index]`) is `this`, resets the view's splash manager through its slot `0x70`
/// (the view is looked up twice, as the old body did). Always answers `0` (or the module word
/// when there are no views). A view past the two cameras reads the neighbouring word of the
/// manager, as the old body.
pub fn splash_reset_for_camera(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gp_word(c, GP_APP);
    let (module, count) = module_view_count(c, app);
    if count == 0 {
        return Ok(module);
    }
    let mut app = gp_word(c, GP_APP);
    let mut index = 0u64;
    loop {
        let manager = rd(c, app, APP_MODULE);
        let table = module_views(c, manager);
        let owner = sx(view_camera(c, table as u32, index as u32));
        app = gp_word(c, GP_APP);
        if this == owner {
            let view = call(c, SPLASH_GET_VIEW, &[manager, index])?;
            app = gp_word(c, GP_APP);
            if view != 0 {
                let manager = rd(c, app, APP_MODULE);
                let view = call(c, SPLASH_GET_VIEW, &[manager, index])?;
                vcall(c, view, 0x0c, 0x70, &[])?;
            }
            app = gp_word(c, GP_APP);
        }
        index = addi(index, 1);
        let (_, count) = module_view_count(c, app);
        app = gp_word(c, GP_APP);
        if (index as i64) >= (count as i64) {
            return Ok(0);
        }
    }
}
pub fn splash_reset_for_camera_a(c: &mut Cpu) {
    adapt(c, splash_reset_for_camera_a_entry)
}

fn splash_reset_for_camera_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(splash_reset_for_camera(c, this)?))
}

/// `cSplashManager_AddSplashAllViews` (0x2f4118): adds the splash of `amount` at the point to every
/// view's splash manager (`AddSplashFromPoint(view, point)` with `amount` in `f12`). Returns the
/// game-module word the old body left in `v0`.
pub fn splash_add_all_views(c: &mut Cpu, point: u64, amount: FpuF32) -> R<u64> {
    let app = gp_word(c, GP_APP);
    let (module, count) = module_view_count(c, app);
    if count == 0 {
        return Ok(module);
    }
    let mut app = gp_word(c, GP_APP);
    let mut index = 0u64;
    loop {
        let manager = rd(c, app, APP_MODULE);
        let current = index;
        index = addi(index, 1);
        let view = call(c, SPLASH_GET_VIEW, &[manager, current])?;
        c.f[12] = amount.0;
        call(c, SPLASH_ADD_FROM_POINT, &[view, point])?;
        let app_now = gp_word(c, GP_APP);
        let (_, count) = module_view_count(c, app_now);
        app = gp_word(c, GP_APP);
        if (index as i64) >= (count as i64) {
            return Ok(app);
        }
    }
}
pub fn splash_add_all_views_a(c: &mut Cpu) {
    adapt(c, splash_add_all_views_a_entry)
}

fn splash_add_all_views_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let point = a.d(0);
    let amount = a.f(0);
    Ok(Out::raw(splash_add_all_views(c, point, amount)?))
}

// ---------------------------------------------------------------------------------------------
// Splash drops and crystals: initialisation, spawning and rendering.

/// The engine's inline random generator: the seed word at `gp + 0xa0c` becomes
/// `(seed * 0x18fcd + 0xe9507c) & 0x7fffff | 0x3f800000` (the bits of a float in `[1, 2)`), which
/// is stored back and returned.
fn rng_next(c: &mut Cpu) -> u32 {
    let address = gp_at(c, 0xa0c);
    let seed = c.lw(address) as u32;
    let next = (seed.wrapping_mul(0x18fcd).wrapping_add(0x00e9_507c) & 0x007f_ffff) | 0x3f80_0000;
    c.sw(address, next as u64);
    next
}

/// The float a generator word stands for: `bits - 1.0`, in `[0, 1)`.
fn rng_float(word: u32) -> FpuF32 {
    FpuF32(word) - FpuF32::ONE
}

/// `1.0f` and `360.0f`.
const ONE: FpuF32 = FpuF32(0x3f80_0000);
const DEGREES: FpuF32 = FpuF32(0x43b4_0000);
/// Two static quadwords the particle colours blend between (`0x5046e0` and `0x5046f0` for drops,
/// `0x504700` and `0x504710` for crystals) and the eight bytes both copy into `+0x14`/`+0x18`.
const DROP_COLOUR_FROM: u32 = 0x0050_46e0;
const DROP_COLOUR_TO: u32 = 0x0050_46f0;
const CRYSTAL_COLOUR_FROM: u32 = 0x0050_4700;
const CRYSTAL_COLOUR_TO: u32 = 0x0050_4710;
const PARTICLE_STATIC: u32 = 0x004a_5960;
const SPLASH_INIT_CRYSTAL: u32 = 0x002f_2d70;
const SPLASH_SPAWN_CRYSTALS: u32 = 0x002f_3640;
const SPLASH_ADD_DROP: u32 = 0x002f_37a8;
const SPLASH_RAND_INT: u32 = 0x0031_77f0;

/// The blend of the quadword at `from` into the quadword at `to`: `from * (1 - t) + to * t` per
/// lane (the old body multiplied each lane by `1 - t` or `t` and added).
fn blend(c: &mut Cpu, from: u32, to: u32, t: FpuF32) -> [FpuF32; 4] {
    let inverse = ONE - t;
    let mut out = [FpuF32::ZERO; 4];
    for (lane, slot) in out.iter_mut().enumerate() {
        let a = rd_f(c, from.wrapping_add(4 * lane as u32));
        let b = rd_f(c, to.wrapping_add(4 * lane as u32));
        *slot = a * inverse + b * t;
    }
    out
}

/// `cSplashManager_InitDrop` (0x2f2598): sets up one drop at `drop` from a position (eight bytes at
/// `position`) and a range (two floats at `range`): six steps of the random generator pick the
/// first velocity word (clamped to the range's second word), the second, the lifetime, the
/// turn angle (times 360), the spin and the colour blend of the two static colours. A leaf; `v0` is
/// the fifth generator word (the last word the old body leaves there).
pub fn splash_init_drop(c: &mut Cpu, drop: u64, position: u64, range: u64) -> u64 {
    let c1 = gp_f(c, 0x11ac);
    let in0 = rd_f(c, at(range, 0));
    let in1 = rd_f(c, at(range, 4));
    let negative_c1 = -c1;
    let span = c1 - negative_c1;
    let r1 = rng_float(rng_next(c));
    let c2 = gp_f(c, 0x11a4);
    let r2 = rng_float(rng_next(c));
    let first = c2 + (in0 - c2) * r1;
    let second = negative_c1 + span * r2;
    let sum = first + second;
    let velocity = if c2.le(sum) { sum.min(in1) } else { c2 };
    let c3 = gp_f(c, 0x119c);
    let c4 = gp_f(c, 0x11a0);
    let r3 = rng_float(rng_next(c));
    let death = c3 + (c4 - c3) * r3;
    let place = load64(c, at(position, 0));
    let drift = load64(c, PARTICLE_STATIC);
    let r4 = rng_float(rng_next(c));
    let s5 = rng_next(c);
    let r5 = rng_float(s5);
    let rotation = r4 * DEGREES;
    let e = gp_f(c, 0x11dc);
    let negative_e = -e;
    let span = e - negative_e;
    let r6 = rng_float(rng_next(c));
    let rotation_change = negative_e + span * r5;
    let colour = blend(c, DROP_COLOUR_FROM, DROP_COLOUR_TO, r6);
    with_drop(c, drop as u32, |d| {
        let d = &mut d.d;
        d.age = 0.0;
        d.active = 1;
        d.death = bf(death);
        d.size = [bf(first), bf(velocity)];
        d.position = pair(place);
        d.velocity = pair(drift);
        d.rotation = bf(rotation);
        d.rotation_change = bf(rotation_change);
        d.colour = colour.map(bf);
    });
    s5 as u64
}
pub fn splash_init_drop_a(c: &mut Cpu) {
    adapt(c, splash_init_drop_a_entry)
}

fn splash_init_drop_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let drop = a.d(0);
    let position = a.d(1);
    let range = a.d(2);
    Ok(Out::raw(splash_init_drop(c, drop, position, range)))
}

/// `cSplashManager_InitCrystal` (0x2f2d70): sets up one crystal at `crystal` from a position (eight
/// bytes at `position`) and an iteration count (`index`: the velocity is scaled by `gp - 0x3910`
/// that many times): six steps of the random generator pick the velocity, its clamped partner, the
/// angle, the colour blend of the two static colours, the turn (times 360) and the spin. A leaf;
/// `v0` is the sixth generator word.
pub fn splash_init_crystal(c: &mut Cpu, crystal: u64, position: u64, index: u64) -> u64 {
    let c1 = gp_f(c, 0x11f8);
    let c2 = gp_f(c, 0x11f0);
    let negative_c1 = -c1;
    let r1 = rng_float(rng_next(c));
    let c3 = gp_f(c, 0x11f4);
    let span = c1 - negative_c1;
    let range = c3 - c2;
    let r2 = rng_float(rng_next(c));
    let mut first = c2 + range * r1;
    let sum = first + (negative_c1 + span * r2);
    let mut velocity = if c2.le(sum) { sum.min(c3) } else { c2 };
    if (index as i64) > 0 {
        let factor = gp_f(c, -0x3910);
        let mut count = index;
        loop {
            first = first * factor;
            count = addi(count, -1);
            velocity = velocity * factor;
            if count == 0 {
                break;
            }
        }
    }
    let d1 = gp_f(c, 0x11e8);
    let d2 = gp_f(c, 0x11ec);
    let r3 = rng_float(rng_next(c));
    let death = d1 + (d2 - d1) * r3;
    let place = load64(c, at(position, 0));
    let drift = load64(c, PARTICLE_STATIC);
    let r4 = rng_float(rng_next(c));
    let colour = blend(c, CRYSTAL_COLOUR_FROM, CRYSTAL_COLOUR_TO, r4);
    let r5 = rng_float(rng_next(c));
    let rotation = r5 * DEGREES;
    let e = gp_f(c, 0x1228);
    let negative_e = -e;
    let s6 = rng_next(c);
    let r6 = rng_float(s6);
    let span = e - negative_e;
    let rotation_change = negative_e + span * r6;
    with_crystal(c, crystal as u32, |k| {
        let k = &mut k.c;
        k.age = 0.0;
        k.active = 1;
        k.death = bf(death);
        k.size = [bf(first), bf(velocity)];
        k.position = pair(place);
        k.velocity = pair(drift);
        k.colour = colour.map(bf);
        k.rotation = bf(rotation);
        k.num_spawned = 0;
        k.small_move_time = 0.0;
        k.small_move_x = 0.0;
        k.small_move_y = 0.0;
        k.rotation_change = bf(rotation_change);
    });
    s6 as u64
}
pub fn splash_init_crystal_a(c: &mut Cpu) {
    adapt(c, splash_init_crystal_a_entry)
}

fn splash_init_crystal_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let crystal = a.d(0);
    let position = a.d(1);
    let index = a.d(2);
    Ok(Out::raw(splash_init_crystal(c, crystal, position, index)))
}

/// `cSplashManager_SpawnCrystals` (0x2f3640): `count` times, while fewer than the global limit
/// (`gp + 0x1168`) of crystals are live, initialises the next crystal at the position (two floats
/// at `position`) plus a random offset in `[-c1, c1] x [-c2, c2]` (the position is lent to
/// `InitCrystal` on the stack; the loop index goes through as its iteration count). `None` leaves
/// `v0` as the caller had it (nothing to spawn); else answers `0`. A count outside the list halts.
pub fn splash_spawn_crystals(c: &mut Cpu, this: u64, position: u64, count: u64) -> R<Option<u64>> {
    if (count as i64) <= 0 {
        return Ok(None);
    }
    let manager = this as u32;
    let mut index = 0u64;
    loop {
        let live = read_splash(c, manager, |m| m.crystal_count) as i64;
        let limit = gp_word(c, 0x1168);
        if live < (limit as i64) {
            let Some(slot) = element_index(c, SPLASH_SPAWN_CRYSTALS, "crystal", live) else {
                return Ok(None);
            };
            let crystal = sx(SplashManager::crystal_at(manager, slot));
            let x = rd_f(c, at(position, 0));
            let y = rd_f(c, at(position, 4));
            let c1 = gp_f(c, 0x11e0);
            let c2 = gp_f(c, 0x11e4);
            let negative_c1 = -c1;
            let negative_c2 = -c2;
            let span_x = c1 - negative_c1;
            let span_y = c2 - negative_c2;
            let r1 = rng_float(rng_next(c));
            let r2 = rng_float(rng_next(c));
            let x = x + (negative_c1 + span_x * r1);
            let y = y + (negative_c2 + span_y * r2);
            lend(c, 0x10, |c, buffer| {
                c.sw(buffer, x.0 as u64);
                c.sw(buffer.wrapping_add(4), y.0 as u64);
                call(c, SPLASH_INIT_CRYSTAL, &[crystal, sx(buffer), index])
            })?;
            with_splash(c, manager, |m| {
                m.crystal_count = m.crystal_count.wrapping_add(1)
            });
        }
        index = addi(index, 1);
        if (index as i64) >= (count as i64) {
            return Ok(Some(0));
        }
    }
}
pub fn splash_spawn_crystals_a(c: &mut Cpu) {
    adapt(c, splash_spawn_crystals_a_entry)
}

fn splash_spawn_crystals_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let position = a.d(1);
    let count = a.d(2);
    Ok(splash_spawn_crystals(c, this, position, count)?.map_or(Out::VOID, Out::raw))
}

/// `cSplashManager_EmitPending` (0x2f3810): the emit remainder's whole part is the number of
/// particles to emit (its fraction stays); for each, the generator picks a screen position
/// (`x * 640`, `y * 480`) and a third number: below the crystal chance (`gp + 0x116c`) a random
/// number of crystals (`gp + 0x1174` plus `rand() % (gp + 0x1178 - gp + 0x1174)`, at least 1, at
/// most what is left) is spawned there, else one drop with the velocity range `(gp + 0x11a8,
/// gp + 0x11a8)`. `None` leaves `v0` as the caller had it (nothing pending); else the seed word.
pub fn splash_emit_pending(c: &mut Cpu, this: u64) -> R<Option<u64>> {
    let mut pending = with_splash(c, this as u32, |m| {
        let remainder = fl(m.splashes_to_add);
        let pending = sx(remainder.to_i32() as u32);
        let whole = FpuF32::from_i32(pending as u32 as i32);
        m.splashes_to_add = bf(remainder - whole);
        pending
    });
    if (pending as i64) <= 0 {
        return Ok(None);
    }
    loop {
        let chance = gp_f(c, 0x116c);
        let x = rng_float(rng_next(c)) * FpuF32(0x4420_0000);
        let y = rng_float(rng_next(c)) * FpuF32(0x43f0_0000);
        let r3 = rng_float(rng_next(c));
        if r3.lt(chance) {
            let seed = call(c, SPLASH_RAND_INT, &[])?;
            let minimum = gp_word(c, 0x1174);
            let maximum = gp_word(c, 0x1178);
            let range = sub32(maximum, minimum);
            let (_, rest) = abi::divu(c, seed as u32, range as u32);
            let mut number = add32(minimum, sx(rest));
            if !((0i64) < (number as i64)) {
                number = 1;
            }
            pending = sub32(pending, number);
            lend(c, 0x10, |c, buffer| {
                c.sw(buffer, x.0 as u64);
                c.sw(buffer.wrapping_add(4), y.0 as u64);
                call(c, SPLASH_SPAWN_CRYSTALS, &[this, sx(buffer), number])
            })?;
        } else {
            let speed = gp_f(c, 0x11a8);
            pending = addi(pending, -1);
            lend(c, 0x20, |c, buffer| {
                c.sw(buffer, x.0 as u64);
                c.sw(buffer.wrapping_add(4), y.0 as u64);
                let range = buffer.wrapping_add(0x10);
                c.sw(range, speed.0 as u64);
                c.sw(range.wrapping_add(4), speed.0 as u64);
                call(c, SPLASH_ADD_DROP, &[this, sx(buffer), sx(range)])
            })?;
        }
        let seed = gp_word(c, 0xa0c);
        if (pending as i64) <= 0 {
            return Ok(Some(seed));
        }
    }
}
pub fn splash_emit_pending_a(c: &mut Cpu) {
    adapt(c, splash_emit_pending_a_entry)
}

fn splash_emit_pending_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(splash_emit_pending(c, this)?.map_or(Out::VOID, Out::raw))
}

// ---------------------------------------------------------------------------------------------
// Splash rendering and the point splash.

/// The renderer's object (`gp + 0x2a90`, vtable at `+0x10d8`, draw slot `0x278`) and the render
/// state object (`gp - 0x854`) whose `+0xe84` record gets the particle texture halfword.
const GP_RENDERER: i32 = 0x2a90;
const GP_RENDER_STATE: i32 = -0x854;
const RENDERER_VTABLE: u32 = 0x10d8;
const RENDERER_DRAW_SLOT: u32 = 0x278;
const RENDER_STATE_RECORD: u32 = 0xe84;

/// The static data block a render function hands the draw call (`gp + base`): a first-use flag at
/// `+8` (the two words at `+0` are cleared when it is raised), a second one at `+0x18` (the two
/// words at `+0x10` become `1.0` when it is raised).
fn render_statics(c: &mut Cpu, base: i32) {
    let first = gp_at(c, base + 8);
    if c.lw(first) == 0 {
        gp_set(c, base, 0);
        c.sw(first, 1);
        gp_set(c, base + 4, 0);
    }
    let second = gp_at(c, base + 0x18);
    if c.lw(second) == 0 {
        c.sw(second, 1);
        gp_set(c, base + 0x14, ONE.0 as u64);
        gp_set(c, base + 0x10, ONE.0 as u64);
    }
}

/// The common tail of both render functions: the render state's record gets the low halfword of
/// the word at `+state_word`, then the renderer's draw slot is called with the particle
/// (`particle + data_at`, its `size` words, read by the register-level callee through a peek),
/// the static block, the colour vector and the position block (lent on the stack for the call,
/// which the callee reads through pointers), `f12` as the size. Returns the call's `v0`.
fn render_draw(
    c: &mut Cpu,
    particle: u64,
    base: i32,
    data_at: u32,
    state_word: u32,
    colour: [u32; 4],
    x: FpuF32,
    y: FpuF32,
    size: FpuF32,
) -> R<u64> {
    let state = gp_word(c, GP_RENDER_STATE);
    let record = rd(c, state, RENDER_STATE_RECORD);
    let halfword = rd(c, state, state_word);
    c.sh(at(record, 0x10), halfword);
    let renderer = gp_word(c, GP_RENDERER);
    let statics = sx(gp_at(c, base));
    let statics_one = sx(gp_at(c, base + 0x10));
    let receiver_table = rd(c, renderer, RENDERER_VTABLE);
    let delta = c.lh(at(receiver_table, RENDERER_DRAW_SLOT));
    let target = rd(c, receiver_table, RENDERER_DRAW_SLOT + 4) as u32;
    let receiver = sx((renderer as u32).wrapping_add(delta as u32));
    let size_ptr = at(particle, data_at);
    c.peek_at(&[size_ptr], |c| {
        lend(c, 0x30, |c, buffer| {
            for (lane, value) in colour.iter().enumerate() {
                c.sw(buffer.wrapping_add(4 * lane as u32), *value as u64);
            }
            let block = buffer.wrapping_add(0x10);
            c.sw(block, x.0 as u64);
            c.sw(block.wrapping_add(4), y.0 as u64);
            c.sw(block.wrapping_add(8), 0);
            c.sw(block.wrapping_add(12), ONE.0 as u64);
            c.sw(block.wrapping_add(0x10), x.0 as u64);
            c.sw(block.wrapping_add(0x14), y.0 as u64);
            c.f[12] = size.0;
            call(
                c,
                target,
                &[
                    receiver,
                    sx(block),
                    addi(particle, data_at as i32),
                    statics,
                    statics_one,
                    sx(buffer),
                    1,
                ],
            )
        })
    })
}

/// `cSplashManager_RenderDrop` (0x2f2c30): draws one drop at its position plus the camera offset
/// (two floats at `camera`): the colour's first lane fades with `1 - (age / life)^2`, the size is
/// `(drop.rotation + age / life * drop.rotation_change) * (gp - 0x3914)`. Returns the draw call's
/// `v0`.
pub fn splash_render_drop(c: &mut Cpu, drop: u64, camera: u64) -> R<u64> {
    render_statics(c, 0x2400);
    let d = read_drop(c, drop as u32, |d| d.d);
    let life = fl(d.death);
    let age = fl(d.age);
    let phase = age.div(life);
    let mut colour = d.colour.map(f32::to_bits);
    let red = FpuF32(colour[0]);
    let growth = fl(d.rotation_change);
    let base_size = fl(d.rotation);
    let scale = gp_f(c, -0x3914);
    let fade = ONE - phase * phase;
    colour[0] = (red * fade).0;
    let size = (base_size + phase * growth) * scale;
    let camera_y = rd_f(c, at(camera, 4));
    let camera_x = rd_f(c, at(camera, 0));
    let x = fl(d.position[0]) + camera_x;
    let y = fl(d.position[1]) + camera_y;
    render_draw(c, drop, 0x2400, 0xc, 0x1058, colour, x, y, size)
}
pub fn splash_render_drop_a(c: &mut Cpu) {
    adapt(c, splash_render_drop_a_entry)
}

fn splash_render_drop_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let drop = a.d(0);
    let camera = a.d(1);
    Ok(Out::raw(splash_render_drop(c, drop, camera)?))
}

/// `cSplashManager_RenderCrystal` (0x2f3418): draws one crystal like a drop: the colour fades with
/// `1 - (age / life)^2`, the size is `(crystal.rotation + age / life * crystal.rotation_change) *
/// (gp - 0x3908)`. Returns the draw call's `v0`.
pub fn splash_render_crystal(c: &mut Cpu, crystal: u64, camera: u64) -> R<u64> {
    render_statics(c, 0x2420);
    let k = read_crystal(c, crystal as u32, |k| k.c);
    let age = fl(k.age);
    let life = fl(k.death);
    let phase = age.div(life);
    let mut colour = k.colour.map(f32::to_bits);
    let red = FpuF32(colour[0]);
    let scale = gp_f(c, -0x3908);
    let fade = ONE - phase * phase;
    colour[0] = (red * fade).0;
    let growth = fl(k.rotation_change);
    let camera_y = rd_f(c, at(camera, 4));
    let camera_x = rd_f(c, at(camera, 0));
    let base_size = fl(k.rotation);
    let x = fl(k.position[0]) + camera_x;
    let y = fl(k.position[1]) + camera_y;
    let size = (base_size + phase * growth) * scale;
    render_draw(c, crystal, 0x2420, 0x10, 0x105c, colour, x, y, size)
}
pub fn splash_render_crystal_a(c: &mut Cpu) {
    adapt(c, splash_render_crystal_a_entry)
}

fn splash_render_crystal_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let crystal = a.d(0);
    let camera = a.d(1);
    Ok(Out::raw(splash_render_crystal(c, crystal, camera)?))
}

/// `cSplashManager_AddSplashFromPoint` (0x2f4260): the distance from the manager's camera
/// position to the point (a four-lane difference, its squares summed, `SQRT`) over the radius
/// (`gp + 0x1180`); inside it (`1 - d > 0`) and with the snow amount above its threshold
/// (`gp + 0x1188`) the emit remainder grows by `(1 - d) * clamp01((amount * (gp - 0x38f8) -
/// gp + 0x1184) / (120 - gp + 0x1184)) * (gp + 0x118c)`. Answers the quadword of the difference
/// as the old body left it in `v0`; the VU0 registers it used as scratch are not reproduced.
pub fn splash_add_from_point(c: &mut Cpu, this: u64, point: u64, amount: FpuF32) -> u128 {
    let manager = this as u32;
    let (camera, snow) = read_splash(c, manager, |m| (m.last_camera, fl(m.snowfall)));
    let reference = Vec4::from_bits(quad_bits(camera));
    let target = Vec4::from_bits(c.bus.read128(at(point, 0)));
    let difference = Vec4 {
        x: reference.x - target.x,
        y: reference.y - target.y,
        z: reference.z - target.z,
        w: reference.w - target.w,
    };
    let radius = gp_f(c, 0x1180);
    let squares = Vec4 {
        x: difference.x * difference.x,
        y: difference.y * difference.y,
        z: difference.z * difference.z,
        w: difference.w * difference.w,
    };
    let partial = squares.x + squares.y;
    let partial = VuF32::madd(partial, VuF32::ONE, squares.z);
    let sum = VuF32::madd(partial, VuF32::ONE, squares.w);
    let length = VuF32::sqrt(sum);
    let result = difference.to_bits();
    let distance = FpuF32(length.0).div(radius);
    let inside = ONE - distance;
    let threshold = gp_f(c, 0x1188);
    if !FpuF32::ZERO.lt(inside) || !threshold.lt(snow) {
        return result;
    }
    let low = gp_f(c, 0x1184);
    let rate = gp_f(c, -0x38f8);
    let high = FpuF32(0x42f0_0000);
    let scaled = amount * rate;
    let denominator = high - low;
    let numerator = scaled - low;
    let ratio = numerator.div(denominator);
    let mut clamped = FpuF32::ZERO;
    if FpuF32::ZERO.le(ratio) {
        clamped = ratio.min(ONE);
    }
    let gain = gp_f(c, 0x118c);
    let added = ssx3_game_base::tick::step_from_frame60(c, (inside * clamped) * gain);
    with_splash(c, manager, |m| {
        m.splashes_to_add = bf(fl(m.splashes_to_add) + added)
    });
    result
}
pub fn splash_add_from_point_a(c: &mut Cpu) {
    adapt(c, splash_add_from_point_a_entry)
}

fn splash_add_from_point_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let point = a.d(1);
    let amount = a.f(0);
    let result = splash_add_from_point(c, this, point, amount);
    abi::set_gpr128(c, V0, result);
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// Splash particle updates (leaves: floats, the generator and the particle's own words).

/// `cSplashManager_UpdateCrystal` (0x2f3030): one step of a crystal. Its timer (`small_move_time`)
/// runs down by `gp - 0x390c` and its age up; an expired timer is refilled from three generator
/// steps (the timer and the drift at `small_move_x`/`small_move_y`). The velocity takes the
/// drift, then a push away from the reference point (`gp + 0x24c8`) scaled by the clamped factor
/// `(amount - gp + 0x1198) / (120 - gp + 0x1198)` and a random gain, the size words (`+0x10`,
/// `+0x14`) take random increments, the speed is limited to `gp + 0x1224`, the position follows
/// the velocity, and the crystal deactivates when it is too old or fully off the 640 x 480
/// screen. Returns what the old body leaves in `v0`: the last generator word, or the address of
/// the velocity when the speed was limited.
pub fn splash_update_crystal(c: &mut Cpu, crystal: u64, amount: FpuF32) -> u64 {
    let mut k = read_crystal(c, crystal as u32, |k| k.c);
    let zero = FpuF32::ZERO;
    let rate = gp_f(c, -0x390c);
    let timer = fl(k.small_move_time) - rate;
    let age = fl(k.age) + rate;
    let expired = timer.lt(zero);
    k.small_move_time = bf(timer);
    k.age = bf(age);
    if expired {
        let low = gp_f(c, 0x120c);
        let high = gp_f(c, 0x1210);
        let r1 = rng_float(rng_next(c));
        let span = high - low;
        let r2 = rng_float(rng_next(c));
        k.small_move_time = bf(low + span * r1);
        let low = gp_f(c, 0x11fc);
        let high = gp_f(c, 0x1200);
        k.small_move_x = bf(low + (high - low) * r2);
        let low = gp_f(c, 0x1204);
        let high = gp_f(c, 0x1208);
        let r3 = rng_float(rng_next(c));
        k.small_move_y = bf(low + (high - low) * r3);
    }
    let drift_x = fl(k.small_move_x);
    let velocity_x = fl(k.velocity[0]) + ssx3_game_base::tick::step_from_frame60(c, drift_x);
    let drift_y = fl(k.small_move_y);
    let velocity_y = fl(k.velocity[1]) + ssx3_game_base::tick::step_from_frame60(c, drift_y);
    let x = fl(k.position[0]);
    let y = fl(k.position[1]);
    k.velocity = [bf(velocity_x), bf(velocity_y)];
    let reference_x = gp_f(c, 0x24c8);
    let reference_y = gp_f(c, 0x24cc);
    let away_x = x - reference_x;
    let away_y = y - reference_y;
    let length = (away_x * away_x + away_y * away_y).sqrt();
    let (direction_x, direction_y) = if length.eq_s(zero) {
        (away_x, away_y)
    } else {
        let inverse = ONE.div(length);
        (away_x * inverse, away_y * inverse)
    };
    let floor = gp_f(c, 0x1198);
    let ratio = (amount - floor).div(FpuF32(0x42f0_0000) - floor);
    let factor = if zero.le(ratio) { ratio.min(ONE) } else { zero };
    let push_x = direction_x * factor;
    let push_y = direction_y * factor;
    let r4 = rng_float(rng_next(c));
    let low = gp_f(c, 0x121c);
    let high = gp_f(c, 0x1220);
    let gain = low + (high - low) * r4;
    let velocity_y = velocity_y + ssx3_game_base::tick::step_from_frame60(c, push_y * gain);
    let velocity_x = velocity_x + ssx3_game_base::tick::step_from_frame60(c, push_x * gain);
    k.velocity = [bf(velocity_x), bf(velocity_y)];
    let speed = (velocity_x * velocity_x + velocity_y * velocity_y).sqrt();
    let r5 = rng_float(rng_next(c));
    let low = gp_f(c, 0x1214);
    let high = gp_f(c, 0x1218);
    let growth = ssx3_game_base::tick::step_from_frame60(c, low + (high - low) * r5);
    k.size[0] = bf(fl(k.size[0]) + growth);
    let seed = rng_next(c);
    let r6 = rng_float(seed);
    let low = gp_f(c, 0x1214);
    let high = gp_f(c, 0x1218);
    let growth = ssx3_game_base::tick::step_from_frame60(c, low + (high - low) * r6);
    k.size[1] = bf(fl(k.size[1]) + growth);
    let limit = gp_f(c, 0x1224);
    let mut result = seed as u64;
    if limit.lt(speed) {
        let (limited_x, limited_y) = if speed.eq_s(zero) {
            (velocity_x, fl(k.velocity[1]))
        } else {
            let inverse = ONE.div(speed);
            (velocity_x * inverse, velocity_y * inverse)
        };
        k.velocity = [bf(limited_x * limit), bf(limited_y * limit)];
        result = addi(crystal, 0x18);
    }
    let step_x = fl(k.velocity[0]);
    let x = fl(k.position[0]) + ssx3_game_base::tick::step_from_frame60(c, step_x);
    let y_step = fl(k.velocity[1]);
    let y = fl(k.position[1]) + ssx3_game_base::tick::step_from_frame60(c, y_step);
    k.position = [bf(x), bf(y)];
    let mut gone = fl(k.death).le(fl(k.age));
    if !gone {
        let radius_x = fl(k.size[0]);
        gone = (x + radius_x).le(zero);
        if !gone {
            gone = FpuF32(0x4420_0000).le(x - radius_x);
        }
        if !gone {
            let radius_y = fl(k.size[1]);
            gone = (y + radius_y).le(zero);
            if !gone {
                gone = FpuF32(0x43f0_0000).le(y - radius_y);
            }
        }
    }
    if gone {
        k.active = 0;
    }
    with_crystal(c, crystal as u32, |e| e.c = k);
    result
}
pub fn splash_update_crystal_a(c: &mut Cpu) {
    adapt(c, splash_update_crystal_a_entry)
}

fn splash_update_crystal_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let crystal = a.d(0);
    let amount = a.f(0);
    Ok(Out::raw(splash_update_crystal(c, crystal, amount)))
}

/// `cSplashManager_UpdateDrop` (0x2f2810): one step of a drop. The age grows by `gp - 0x3918`,
/// the velocity takes a random jitter, a push away from the reference point (`gp + 0x24c8`)
/// scaled by the clamped factor `(amount - gp + 0x1198) / (120 - gp + 0x1198)` and a random gain,
/// the size words take random increments, the speed is limited to `gp + 0x11d0`, the position
/// follows the velocity scaled by two random factors (all of it per 60 Hz frame), and the drop
/// deactivates when it is too old or fully off the 640 x 480 screen. Returns what the old body
/// leaves in `v0`: the sixth generator word.
pub fn splash_update_drop(c: &mut Cpu, drop: u64, amount: FpuF32) -> u64 {
    let mut d = read_drop(c, drop as u32, |d| d.d);
    let zero = FpuF32::ZERO;
    let age = fl(d.age) + gp_f(c, -0x3918);
    let r1 = rng_float(rng_next(c));
    d.age = bf(age);
    let low = gp_f(c, 0x11b0);
    let high = gp_f(c, 0x11b4);
    let x = fl(d.position[0]);
    let y = fl(d.position[1]);
    let kick = ssx3_game_base::tick::step_from_frame60(c, low + (high - low) * r1);
    let velocity_x = fl(d.velocity[0]) + kick;
    d.velocity[0] = bf(velocity_x);
    let r2 = rng_float(rng_next(c));
    let low = gp_f(c, 0x11b8);
    let high = gp_f(c, 0x11bc);
    let kick = ssx3_game_base::tick::step_from_frame60(c, low + (high - low) * r2);
    let velocity_y = fl(d.velocity[1]) + kick;
    d.velocity[1] = bf(velocity_y);
    let reference_x = gp_f(c, 0x24c8);
    let reference_y = gp_f(c, 0x24cc);
    let away_x = x - reference_x;
    let away_y = y - reference_y;
    let length = (away_x * away_x + away_y * away_y).sqrt();
    let (direction_x, direction_y) = if length.eq_s(zero) {
        (away_x, away_y)
    } else {
        let inverse = ONE.div(length);
        (away_x * inverse, away_y * inverse)
    };
    let floor = gp_f(c, 0x1198);
    let ratio = (amount - floor).div(FpuF32(0x42f0_0000) - floor);
    let factor = if zero.le(ratio) { ratio.min(ONE) } else { zero };
    let push_x = direction_x * factor;
    let push_y = direction_y * factor;
    let r3 = rng_float(rng_next(c));
    let low = gp_f(c, 0x11c8);
    let high = gp_f(c, 0x11cc);
    let gain = low + (high - low) * r3;
    let velocity_y = velocity_y + ssx3_game_base::tick::step_from_frame60(c, push_y * gain);
    let velocity_x = velocity_x + ssx3_game_base::tick::step_from_frame60(c, push_x * gain);
    d.velocity = [bf(velocity_x), bf(velocity_y)];
    let speed = (velocity_x * velocity_x + velocity_y * velocity_y).sqrt();
    let low = gp_f(c, 0x11c0);
    let high = gp_f(c, 0x11c4);
    let r4 = rng_float(rng_next(c));
    let growth = ssx3_game_base::tick::step_from_frame60(c, low + (high - low) * r4);
    d.size[0] = bf(fl(d.size[0]) + growth);
    let low = gp_f(c, 0x11c0);
    let high = gp_f(c, 0x11c4);
    let r5 = rng_float(rng_next(c));
    let growth = ssx3_game_base::tick::step_from_frame60(c, low + (high - low) * r5);
    d.size[1] = bf(fl(d.size[1]) + growth);
    let limit = gp_f(c, 0x11d0);
    if limit.lt(speed) {
        let (limited_x, limited_y) = if speed.eq_s(zero) {
            (velocity_x, fl(d.velocity[1]))
        } else {
            let inverse = ONE.div(speed);
            (velocity_x * inverse, velocity_y * inverse)
        };
        d.velocity = [bf(limited_x * limit), bf(limited_y * limit)];
    }
    let s6 = rng_next(c);
    let vx = fl(d.velocity[0]);
    let jitter_low = gp_f(c, 0x11d4);
    let jitter_high = gp_f(c, 0x11d8);
    let base_x = vx * jitter_low;
    let high_x = vx * jitter_high;
    let vy = fl(d.velocity[1]);
    let s7 = rng_next(c);
    let r6 = rng_float(s6);
    let r7 = rng_float(s7);
    let step_x = ssx3_game_base::tick::step_from_frame60(c, base_x + (high_x - base_x) * r6);
    let high_y = vy * jitter_high;
    let base_y = vy * jitter_low;
    let step_y = ssx3_game_base::tick::step_from_frame60(c, base_y + (high_y - base_y) * r7);
    let age = fl(d.age);
    let life = fl(d.death);
    let x = fl(d.position[0]) + step_x;
    let y = fl(d.position[1]) + step_y;
    d.position = [bf(x), bf(y)];
    let mut gone = life.le(age);
    if !gone {
        let size_x = fl(d.size[0]);
        gone = (x + size_x).le(zero);
        if !gone {
            gone = FpuF32(0x4420_0000).le(x - size_x);
        }
        if !gone {
            let size_y = fl(d.size[1]);
            gone = (y + size_y).le(zero);
            if !gone {
                gone = FpuF32(0x43f0_0000).le(y - size_y);
            }
        }
    }
    if gone {
        d.active = 0;
    }
    with_drop(c, drop as u32, |e| e.d = d);
    s6 as u64
}
pub fn splash_update_drop_a(c: &mut Cpu) {
    adapt(c, splash_update_drop_a_entry)
}

fn splash_update_drop_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let drop = a.d(0);
    let amount = a.f(0);
    Ok(Out::raw(splash_update_drop(c, drop, amount)))
}

// ---------------------------------------------------------------------------------------------
// Candidates.

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
/// cSplashManager_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_splash_ctor_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002f3550;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(splash_ctor_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let a1 = ssx3_ee_rt::cpu::sx(x1);
        let owner = ssx3_ee_rt::cpu::sx(x2);
        let a3 = ssx3_ee_rt::cpu::sx(x3);
        if let Ok(value) = splash_ctor(c, this, a1, owner, a3) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0019_4aa8, main_menu_init_a, "cFEStateMainMenu_Init"),
    (
        0x0019_4ea8,
        main_menu_on_widget_action_a,
        "cFEStateMainMenu_OnWidgetAction",
    ),
    (
        0x0019_5328,
        main_menu_on_child_event_a,
        "cFEStateMainMenu_OnChildEvent",
    ),
    (
        0x001a_8918,
        net_fe_state_on_widget_action_a,
        "NetFEState_OnWidgetAction",
    ),
    (
        0x001a_9bc0,
        net_fe_state_show_popup_a,
        "NetFEState_ShowPopup",
    ),
    (0x001f_4830, buy_attrib_init_a, "cFEStateBuyAttrib_Init"),
    (
        0x001f_4910,
        buy_attrib_on_widget_created_a,
        "cFEStateBuyAttrib_OnWidgetCreated",
    ),
    (
        0x001f_49d0,
        buy_attrib_transition_in_a,
        "cFEStateBuyAttrib_TransitionIn",
    ),
    (
        0x001f_49f8,
        buy_attrib_on_activate_a,
        "cFEStateBuyAttrib_OnActivate",
    ),
    (
        0x001f_4a38,
        buy_attrib_on_widget_notify_a,
        "cFEStateBuyAttrib_OnWidgetNotify",
    ),
    (
        0x001f_4a60,
        buy_attrib_on_child_event_a,
        "cFEStateBuyAttrib_OnChildEvent",
    ),
    (
        0x001f_4a90,
        buy_attrib_on_widget_action_a,
        "cFEStateBuyAttrib_OnWidgetAction",
    ),
    (
        0x001f_4c30,
        buy_attrib_post_input_a,
        "cFEStateBuyAttrib_PostInput",
    ),
    (
        0x001f_4ea8,
        buy_attrib_update_level_text_a,
        "cFEStateBuyAttrib_UpdateLevelText",
    ),
    (
        0x001f_4fc0,
        buy_attrib_update_cost_text_a,
        "cFEStateBuyAttrib_UpdateCostText",
    ),
    (
        0x001f_50b0,
        buy_attrib_update_bars_a,
        "cFEStateBuyAttrib_UpdateBars",
    ),
    (
        0x001f_5240,
        buy_attrib_update_total_cost_a,
        "cFEStateBuyAttrib_UpdateTotalCost",
    ),
    (
        0x001f_52a0,
        buy_attrib_update_money_a,
        "cFEStateBuyAttrib_UpdateMoney",
    ),
    (
        0x001f_5300,
        buy_attrib_commit_purchase_a,
        "cFEStateBuyAttrib_CommitPurchase",
    ),
    (
        0x0020_a4e0,
        final_standings_recv_chat_message_a,
        "OVScreenFinalStandings_RecvChatMessage",
    ),
    (
        0x0020_d590,
        yn_dialog_on_widget_action_a,
        "OVScreenYNDialog_OnWidgetAction",
    ),
    (0x0020_d338, yn_dialog_init_a, "OVScreenYNDialog_Init"),
    (
        0x0020_d4f0,
        yn_dialog_on_widget_created_a,
        "OVScreenYNDialog_OnWidgetCreated",
    ),
    (
        0x0020_d568,
        yn_dialog_on_widget_notify_a,
        "OVScreenYNDialog_OnWidgetNotify",
    ),
    (0x0020_e938, trophy_init_a, "OVScreenTrophy_Init"),
    (
        0x0020_e9a0,
        trophy_on_widget_action_a,
        "OVScreenTrophy_OnWidgetAction",
    ),
    (0x0021_c798, yn_dialog_dtor_a, "OVScreenYNDialog_dtor"),
    (0x0021_c7c0, yn_dialog_ctor_a, "OVScreenYNDialog_ctor"),
    (0x0021_c828, yn_dialog_update_a, "OVScreenYNDialog_Update"),
    (0x0022_0df8, buy_attrib_ctor_2_a, "cFEStateBuyAttrib_ctor_2"),
    (0x0022_0e30, buy_attrib_dtor_a, "cFEStateBuyAttrib_dtor"),
    (0x0022_22f8, trophy_ctor_a, "OVScreenTrophy_ctor"),
    (0x0022_2358, trophy_ctor_2_a, "OVScreenTrophy_ctor_2"),
    (0x0022_23c0, trophy_dtor_a, "OVScreenTrophy_dtor"),
    (0x0024_7e20, ssxapp_global_ctors_a, "SSXApp_GlobalCtors"),
    (0x0024_7e40, ssxapp_global_dtors_a, "SSXApp_GlobalDtors"),
    (
        0x002f_2588,
        splash_init_field0_a,
        "cSplashManager_InitField0",
    ),
    (0x002f_2598, splash_init_drop_a, "cSplashManager_InitDrop"),
    (
        0x002f_2810,
        splash_update_drop_a,
        "cSplashManager_UpdateDrop",
    ),
    (
        0x002f_2c30,
        splash_render_drop_a,
        "cSplashManager_RenderDrop",
    ),
    (
        0x002f_2d60,
        splash_init_field4_a,
        "cSplashManager_InitField4",
    ),
    (
        0x002f_2d70,
        splash_init_crystal_a,
        "cSplashManager_InitCrystal",
    ),
    (
        0x002f_3030,
        splash_update_crystal_a,
        "cSplashManager_UpdateCrystal",
    ),
    (
        0x002f_3418,
        splash_render_crystal_a,
        "cSplashManager_RenderCrystal",
    ),
    (0x002f_3550, splash_ctor_a, "cSplashManager_ctor"),
    (0x002f_3618, splash_dtor_a, "cSplashManager_dtor"),
    (
        0x002f_3640,
        splash_spawn_crystals_a,
        "cSplashManager_SpawnCrystals",
    ),
    (0x002f_37a8, splash_add_drop_a, "cSplashManager_AddDrop"),
    (
        0x002f_3810,
        splash_emit_pending_a,
        "cSplashManager_EmitPending",
    ),
    (0x002f_39c8, splash_reset_a, "cSplashManager_Reset"),
    (
        0x002f_4118,
        splash_add_all_views_a,
        "cSplashManager_AddSplashAllViews",
    ),
    (
        0x002f_41a8,
        splash_reset_for_camera_a,
        "cSplashManager_ResetForCamera",
    ),
    (
        0x002f_4260,
        splash_add_from_point_a,
        "cSplashManager_AddSplashFromPoint",
    ),
    (
        0x002f_4330,
        splash_set_snow_amount_a,
        "cSplashManager_SetSnowAmount",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x0019_4aa8, main_menu_init_a, "cFEStateMainMenu_Init"),
    (
        0x0019_5328,
        main_menu_on_child_event_a,
        "cFEStateMainMenu_OnChildEvent",
    ),
    (
        0x001a_8918,
        net_fe_state_on_widget_action_a,
        "NetFEState_OnWidgetAction",
    ),
    (
        0x001a_9bc0,
        net_fe_state_show_popup_a,
        "NetFEState_ShowPopup",
    ),
    (0x001f_4830, buy_attrib_init_a, "cFEStateBuyAttrib_Init"),
    (
        0x001f_4910,
        buy_attrib_on_widget_created_a,
        "cFEStateBuyAttrib_OnWidgetCreated",
    ),
    (
        0x001f_49d0,
        buy_attrib_transition_in_a,
        "cFEStateBuyAttrib_TransitionIn",
    ),
    (
        0x001f_49f8,
        buy_attrib_on_activate_a,
        "cFEStateBuyAttrib_OnActivate",
    ),
    (
        0x001f_4a38,
        buy_attrib_on_widget_notify_a,
        "cFEStateBuyAttrib_OnWidgetNotify",
    ),
    (
        0x001f_4a60,
        buy_attrib_on_child_event_a,
        "cFEStateBuyAttrib_OnChildEvent",
    ),
    (
        0x001f_4a90,
        buy_attrib_on_widget_action_a,
        "cFEStateBuyAttrib_OnWidgetAction",
    ),
    (
        0x001f_4c30,
        buy_attrib_post_input_a,
        "cFEStateBuyAttrib_PostInput",
    ),
    (
        0x001f_4ea8,
        buy_attrib_update_level_text_a,
        "cFEStateBuyAttrib_UpdateLevelText",
    ),
    (
        0x001f_4fc0,
        buy_attrib_update_cost_text_a,
        "cFEStateBuyAttrib_UpdateCostText",
    ),
    (
        0x001f_50b0,
        buy_attrib_update_bars_a,
        "cFEStateBuyAttrib_UpdateBars",
    ),
    (
        0x001f_5240,
        buy_attrib_update_total_cost_a,
        "cFEStateBuyAttrib_UpdateTotalCost",
    ),
    (
        0x001f_52a0,
        buy_attrib_update_money_a,
        "cFEStateBuyAttrib_UpdateMoney",
    ),
    (
        0x001f_5300,
        buy_attrib_commit_purchase_a,
        "cFEStateBuyAttrib_CommitPurchase",
    ),
    (
        0x0020_a4e0,
        final_standings_recv_chat_message_a,
        "OVScreenFinalStandings_RecvChatMessage",
    ),
    (
        0x0020_d590,
        yn_dialog_on_widget_action_a,
        "OVScreenYNDialog_OnWidgetAction",
    ),
    (0x0020_d338, yn_dialog_init_a, "OVScreenYNDialog_Init"),
    (
        0x0020_d4f0,
        yn_dialog_on_widget_created_a,
        "OVScreenYNDialog_OnWidgetCreated",
    ),
    (
        0x0020_d568,
        yn_dialog_on_widget_notify_a,
        "OVScreenYNDialog_OnWidgetNotify",
    ),
    (0x0020_e938, trophy_init_a, "OVScreenTrophy_Init"),
    (
        0x0020_e9a0,
        trophy_on_widget_action_a,
        "OVScreenTrophy_OnWidgetAction",
    ),
    (0x0021_c798, yn_dialog_dtor_a, "OVScreenYNDialog_dtor"),
    (0x0021_c7c0, yn_dialog_ctor_a, "OVScreenYNDialog_ctor"),
    (0x0021_c828, yn_dialog_update_a, "OVScreenYNDialog_Update"),
    (0x0022_0df8, buy_attrib_ctor_2_a, "cFEStateBuyAttrib_ctor_2"),
    (0x0022_0e30, buy_attrib_dtor_a, "cFEStateBuyAttrib_dtor"),
    (0x0022_22f8, trophy_ctor_a, "OVScreenTrophy_ctor"),
    (0x0022_2358, trophy_ctor_2_a, "OVScreenTrophy_ctor_2"),
    (0x0022_23c0, trophy_dtor_a, "OVScreenTrophy_dtor"),
    (0x0024_7e20, ssxapp_global_ctors_a, "SSXApp_GlobalCtors"),
    (0x0024_7e40, ssxapp_global_dtors_a, "SSXApp_GlobalDtors"),
    (
        0x0019_4ea8,
        main_menu_on_widget_action_a,
        "cFEStateMainMenu_OnWidgetAction",
    ),
    (
        0x002f_2588,
        splash_init_field0_a,
        "cSplashManager_InitField0",
    ),
    (0x002f_2598, splash_init_drop_a, "cSplashManager_InitDrop"),
    (
        0x002f_2c30,
        splash_render_drop_a,
        "cSplashManager_RenderDrop",
    ),
    (
        0x002f_2d60,
        splash_init_field4_a,
        "cSplashManager_InitField4",
    ),
    (
        0x002f_2d70,
        splash_init_crystal_a,
        "cSplashManager_InitCrystal",
    ),
    (
        0x002f_3418,
        splash_render_crystal_a,
        "cSplashManager_RenderCrystal",
    ),
    (0x002f_3550, splash_ctor_a, "cSplashManager_ctor"),
    (0x002f_3618, splash_dtor_a, "cSplashManager_dtor"),
    (
        0x002f_3640,
        splash_spawn_crystals_a,
        "cSplashManager_SpawnCrystals",
    ),
    (0x002f_37a8, splash_add_drop_a, "cSplashManager_AddDrop"),
    (
        0x002f_3810,
        splash_emit_pending_a,
        "cSplashManager_EmitPending",
    ),
    (0x002f_39c8, splash_reset_a, "cSplashManager_Reset"),
    (
        0x002f_4118,
        splash_add_all_views_a,
        "cSplashManager_AddSplashAllViews",
    ),
    (
        0x002f_41a8,
        splash_reset_for_camera_a,
        "cSplashManager_ResetForCamera",
    ),
    (
        0x002f_4260,
        splash_add_from_point_a,
        "cSplashManager_AddSplashFromPoint",
    ),
    (
        0x002f_4330,
        splash_set_snow_amount_a,
        "cSplashManager_SetSnowAmount",
    ),
    (
        0x002f_3030,
        splash_update_crystal_a,
        "cSplashManager_UpdateCrystal",
    ),
    (
        0x002f_2810,
        splash_update_drop_a,
        "cSplashManager_UpdateDrop",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2};
    use ssx3_game_base::view_man::GameViewMan;

    // This module's private data range, gate word and magic (assignments.json, writer 2).
    const DATA: u32 = 0x0164_0000;
    const GATE: u32 = 0x0164_f000;
    const MAGIC: u32 = 0x4e31_3802;
    const GAME_GP: u32 = crate::difftest::GAME_GP;
    /// The state object (biased random contents) and the objects its fields point to.
    const THIS: u32 = DATA;
    const ENGINE_OBJ: u32 = DATA + 0x1000;
    const FACTORY_OBJ: u32 = DATA + 0x1100;
    const FEEDBACK_OBJ: u32 = DATA + 0x1200;
    const SCREEN_OBJ: u32 = DATA + 0x1300;
    const IFACE_OBJ: u32 = DATA + 0x1400;
    const INPUT_OBJ: u32 = DATA + 0x1500;
    const MENU_OBJ: u32 = DATA + 0x1600;
    const APP_OBJ: u32 = DATA + 0x1700;
    const OWNER_OBJ: u32 = DATA + 0x1800;
    const AUDIO_OBJ: u32 = DATA + 0x1900;
    const CHILD_OBJ: u32 = DATA + 0x1a00;
    const ANSWERS: u32 = DATA + 0x3000;
    const COUNT: u32 = DATA + 0x3f00;
    const UNWIND_AT: u32 = DATA + 0x3f04;
    const SEED: u32 = DATA + 0x3f08;
    const RESULT: u32 = DATA + 0x3f10;
    /// Nonzero: the fake of `cBXString_ctor_cstr` on a stack cell writes a word into it (the
    /// generated fakes write nothing; the cell's first word is read back by the bodies that lend it).
    const CELLS_ON: u32 = DATA + 0x3f20;
    const POPUP_A: u32 = DATA + 0x2000;
    const POPUP_B: u32 = DATA + 0x2400;
    const WIDGETS: u32 = DATA + 0x4000;
    /// The generic vtable: every 8-byte entry is `{ i16 delta; i16; u32 fake target }`.
    const GVT: u32 = DATA + 0x5000;
    const GVT_BYTES: u32 = 0x400;
    const SPRINTF: u32 = 0x0041_7828;
    /// The splash manager object, the view graph behind `gp - 0x848`, the render state and the
    /// renderer, a position buffer and the journal of lent buffers.
    const SPLASH: u32 = DATA + 0x8000;
    const MODULE_OBJ: u32 = DATA + 0x9200;
    const VIEWS_OBJ: u32 = DATA + 0x9300;
    const VIEW_OBJ: u32 = DATA + 0x9400;
    const RENDER_STATE: u32 = DATA + 0x9500;
    const RECORD_OBJ: u32 = DATA + 0xa700;
    const RENDERER: u32 = DATA + 0xb000;
    const POS_BUF: u32 = DATA + 0xc200;
    const JOURNAL: u32 = DATA + 0xd000;
    /// The generic vtable's stand-in target of the renderer's draw slot (`0x278`).
    const DRAW_TARGET: u32 = fakes::FAKE + 0x10 * (0x278 / 8);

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
            1 => ENGINE_OBJ,
            2 => FACTORY_OBJ,
            3 => FEEDBACK_OBJ,
            4 => SCREEN_OBJ,
            5 => IFACE_OBJ,
            6 => INPUT_OBJ,
            7 => POPUP_A,
            8 => POPUP_B,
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

    /// A private stack buffer the typed side folds into native Rust: the old body's `sprintf` and
    /// `StrHash` of it are internal, so the fake neither counts nor logs them and the map drops
    /// the entry the generated function's own profiling hook recorded.
    fn on_stack(address: u32) -> bool {
        address >= difftest::SP - 0x4000 && address < difftest::SP
    }

    /// The test's `map`: every call is compared as it is, except the `sprintf` and `StrHash`
    /// calls on the old body's private stack buffers (the typed side formats and hashes those
    /// natively).
    fn keep(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if (call[0] as u32 == STR_HASH || call[0] as u32 == SPRINTF) && on_stack(call[1] as u32) {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    /// `sprintf(buffer, format, a2, a3)` for the formats of this module (`%d` only), as the C
    /// library formats them; returns the length.
    fn format_c(c: &mut Cpu, buffer: u32, format: u32, args: [u64; 2]) -> u64 {
        let mut out = Vec::new();
        let mut next = 0;
        let mut at = format;
        loop {
            let byte = c.lbu(at) as u8;
            at = at.wrapping_add(1);
            match byte {
                0 => break,
                b'%' => {
                    assert_eq!(c.lbu(at) as u8, b'd', "unsupported format");
                    at = at.wrapping_add(1);
                    out.extend((args[next] as u32 as i32).to_string().bytes());
                    next += 1;
                }
                _ => out.push(byte),
            }
        }
        for (i, byte) in out.iter().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), *byte as u64);
        }
        c.sb(buffer.wrapping_add(out.len() as u32), 0);
        out.len() as u64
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

    // Every guest callee of the candidates: the callees answer from a per-seed table.
    fake_slots!(
        (
            fake_0011de60,
            s00,
            OVERRIDE_0011DE60,
            f_0011de60__generated,
            0x0011_de60
        ),
        (
            fake_0011df18,
            s00,
            OVERRIDE_0011DF18,
            f_0011df18__generated,
            0x0011_df18
        ),
        (
            fake_001253d0,
            s00,
            OVERRIDE_001253D0,
            f_001253d0__generated,
            0x0012_53d0
        ),
        (
            fake_00128a10,
            s00,
            OVERRIDE_00128A10,
            f_00128a10__generated,
            0x0012_8a10
        ),
        (
            fake_00144df0,
            s01,
            OVERRIDE_00144DF0,
            f_00144df0__generated,
            0x0014_4df0
        ),
        (
            fake_00145108,
            s01,
            OVERRIDE_00145108,
            f_00145108__generated,
            0x0014_5108
        ),
        (
            fake_001451e8,
            s01,
            OVERRIDE_001451E8,
            f_001451e8__generated,
            0x0014_51e8
        ),
        (
            fake_0014a080,
            s01,
            OVERRIDE_0014A080,
            f_0014a080__generated,
            0x0014_a080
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
            fake_0014de68,
            s01,
            OVERRIDE_0014DE68,
            f_0014de68__generated,
            0x0014_de68
        ),
        (
            fake_00150928,
            s01,
            OVERRIDE_00150928,
            f_00150928__generated,
            0x0015_0928
        ),
        (
            fake_00150c20,
            s01,
            OVERRIDE_00150C20,
            f_00150c20__generated,
            0x0015_0c20
        ),
        (
            fake_00150e50,
            s01,
            OVERRIDE_00150E50,
            f_00150e50__generated,
            0x0015_0e50
        ),
        (
            fake_00186518,
            s02,
            OVERRIDE_00186518,
            f_00186518__generated,
            0x0018_6518
        ),
        (
            fake_001887a0,
            s02,
            OVERRIDE_001887A0,
            f_001887a0__generated,
            0x0018_87a0
        ),
        (
            fake_00198af0,
            s03,
            OVERRIDE_00198AF0,
            f_00198af0__generated,
            0x0019_8af0
        ),
        (
            fake_001a83d8,
            s03,
            OVERRIDE_001A83D8,
            f_001a83d8__generated,
            0x001a_83d8
        ),
        (
            fake_001a86e8,
            s03,
            OVERRIDE_001A86E8,
            f_001a86e8__generated,
            0x001a_86e8
        ),
        (
            fake_001c5dd8,
            s03,
            OVERRIDE_001C5DD8,
            f_001c5dd8__generated,
            0x001c_5dd8
        ),
        (
            fake_001caba8,
            s04,
            OVERRIDE_001CABA8,
            f_001caba8__generated,
            0x001c_aba8
        ),
        (
            fake_001cafc0,
            s04,
            OVERRIDE_001CAFC0,
            f_001cafc0__generated,
            0x001c_afc0
        ),
        (
            fake_001d9d48,
            s04,
            OVERRIDE_001D9D48,
            f_001d9d48__generated,
            0x001d_9d48
        ),
        (
            fake_001f4ea8,
            s04,
            OVERRIDE_001F4EA8,
            f_001f4ea8__generated,
            0x001f_4ea8
        ),
        (
            fake_001f4fc0,
            s04,
            OVERRIDE_001F4FC0,
            f_001f4fc0__generated,
            0x001f_4fc0
        ),
        (
            fake_001f50b0,
            s04,
            OVERRIDE_001F50B0,
            f_001f50b0__generated,
            0x001f_50b0
        ),
        (
            fake_001f5240,
            s04,
            OVERRIDE_001F5240,
            f_001f5240__generated,
            0x001f_5240
        ),
        (
            fake_001f52a0,
            s04,
            OVERRIDE_001F52A0,
            f_001f52a0__generated,
            0x001f_52a0
        ),
        (
            fake_001f5300,
            s04,
            OVERRIDE_001F5300,
            f_001f5300__generated,
            0x001f_5300
        ),
        (
            fake_0020a380,
            s05,
            OVERRIDE_0020A380,
            f_0020a380__generated,
            0x0020_a380
        ),
        (
            fake_0020ab50,
            s05,
            OVERRIDE_0020AB50,
            f_0020ab50__generated,
            0x0020_ab50
        ),
        (
            fake_0020d110,
            s05,
            OVERRIDE_0020D110,
            f_0020d110__generated,
            0x0020_d110
        ),
        (
            fake_0020e900,
            s05,
            OVERRIDE_0020E900,
            f_0020e900__generated,
            0x0020_e900
        ),
        (
            fake_00211088,
            s05,
            OVERRIDE_00211088,
            f_00211088__generated,
            0x0021_1088
        ),
        (
            fake_00212138,
            s05,
            OVERRIDE_00212138,
            f_00212138__generated,
            0x0021_2138
        ),
        (
            fake_00230180,
            s06,
            OVERRIDE_00230180,
            f_00230180__generated,
            0x0023_0180
        ),
        (
            fake_002302a8,
            s06,
            OVERRIDE_002302A8,
            f_002302a8__generated,
            0x0023_02a8
        ),
        (
            fake_00230488,
            s06,
            OVERRIDE_00230488,
            f_00230488__generated,
            0x0023_0488
        ),
        (
            fake_002306a8,
            s06,
            OVERRIDE_002306A8,
            f_002306a8__generated,
            0x0023_06a8
        ),
        (
            fake_00231250,
            s06,
            OVERRIDE_00231250,
            f_00231250__generated,
            0x0023_1250
        ),
        (
            fake_00238160,
            s06,
            OVERRIDE_00238160,
            f_00238160__generated,
            0x0023_8160
        ),
        (
            fake_00238348,
            s06,
            OVERRIDE_00238348,
            f_00238348__generated,
            0x0023_8348
        ),
        (
            fake_00242eb8,
            s06,
            OVERRIDE_00242EB8,
            f_00242eb8__generated,
            0x0024_2eb8
        ),
        (
            fake_00255860,
            s06,
            OVERRIDE_00255860,
            f_00255860__generated,
            0x0025_5860
        ),
        (
            fake_00255898,
            s06,
            OVERRIDE_00255898,
            f_00255898__generated,
            0x0025_5898
        ),
        (
            fake_00256c50,
            s06,
            OVERRIDE_00256C50,
            f_00256c50__generated,
            0x0025_6c50
        ),
        (
            fake_00257610,
            s06,
            OVERRIDE_00257610,
            f_00257610__generated,
            0x0025_7610
        ),
        (
            fake_00258160,
            s06,
            OVERRIDE_00258160,
            f_00258160__generated,
            0x0025_8160
        ),
        (
            fake_0025b650,
            s06,
            OVERRIDE_0025B650,
            f_0025b650__generated,
            0x0025_b650
        ),
        (
            fake_0025b688,
            s06,
            OVERRIDE_0025B688,
            f_0025b688__generated,
            0x0025_b688
        ),
        (
            fake_00260f80,
            s06,
            OVERRIDE_00260F80,
            f_00260f80__generated,
            0x0026_0f80
        ),
        (
            fake_00261008,
            s06,
            OVERRIDE_00261008,
            f_00261008__generated,
            0x0026_1008
        ),
        (
            fake_00266ca0,
            s07,
            OVERRIDE_00266CA0,
            f_00266ca0__generated,
            0x0026_6ca0
        ),
        (
            fake_00266cd8,
            s07,
            OVERRIDE_00266CD8,
            f_00266cd8__generated,
            0x0026_6cd8
        ),
        (
            fake_002706f0,
            s07,
            OVERRIDE_002706F0,
            f_002706f0__generated,
            0x0027_06f0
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
            fake_002f2588,
            s09,
            OVERRIDE_002F2588,
            f_002f2588__generated,
            0x002f_2588
        ),
        (
            fake_002f2598,
            s09,
            OVERRIDE_002F2598,
            f_002f2598__generated,
            0x002f_2598
        ),
        (
            fake_002f2810,
            s09,
            OVERRIDE_002F2810,
            f_002f2810__generated,
            0x002f_2810
        ),
        (
            fake_002f2c30,
            s09,
            OVERRIDE_002F2C30,
            f_002f2c30__generated,
            0x002f_2c30
        ),
        (
            fake_002f2d60,
            s09,
            OVERRIDE_002F2D60,
            f_002f2d60__generated,
            0x002f_2d60
        ),
        (
            fake_002f2d70,
            s09,
            OVERRIDE_002F2D70,
            f_002f2d70__generated,
            0x002f_2d70
        ),
        (
            fake_002f3030,
            s09,
            OVERRIDE_002F3030,
            f_002f3030__generated,
            0x002f_3030
        ),
        (
            fake_002f3418,
            s09,
            OVERRIDE_002F3418,
            f_002f3418__generated,
            0x002f_3418
        ),
        (
            fake_002f3640,
            s09,
            OVERRIDE_002F3640,
            f_002f3640__generated,
            0x002f_3640
        ),
        (
            fake_002f37a8,
            s09,
            OVERRIDE_002F37A8,
            f_002f37a8__generated,
            0x002f_37a8
        ),
        (
            fake_002f3810,
            s09,
            OVERRIDE_002F3810,
            f_002f3810__generated,
            0x002f_3810
        ),
        (
            fake_002f39c8,
            s09,
            OVERRIDE_002F39C8,
            f_002f39c8__generated,
            0x002f_39c8
        ),
        (
            fake_002f4260,
            s09,
            OVERRIDE_002F4260,
            f_002f4260__generated,
            0x002f_4260
        ),
        (
            fake_0030b758,
            s10,
            OVERRIDE_0030B758,
            f_0030b758__generated,
            0x0030_b758
        ),
        (
            fake_00317670,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_003177f0,
            s10,
            OVERRIDE_003177F0,
            f_003177f0__generated,
            0x0031_77f0
        ),
        (
            fake_00317d70,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            0x0031_7d70
        ),
        (
            fake_00318260,
            s10,
            OVERRIDE_00318260,
            f_00318260__generated,
            0x0031_8260
        ),
        (
            fake_003182d8,
            s10,
            OVERRIDE_003182D8,
            f_003182d8__generated,
            0x0031_82d8
        ),
        (
            fake_00318910,
            s10,
            OVERRIDE_00318910,
            f_00318910__generated,
            0x0031_8910
        ),
        (
            fake_00354648,
            s11,
            OVERRIDE_00354648,
            f_00354648__generated,
            0x0035_4648
        ),
        (
            fake_003546c8,
            s11,
            OVERRIDE_003546C8,
            f_003546c8__generated,
            0x0035_46c8
        ),
        (
            fake_00397cc0,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            fake_0039b960,
            s13,
            OVERRIDE_0039B960,
            f_0039b960__generated,
            0x0039_b960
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
            fake_0039e508,
            s13,
            OVERRIDE_0039E508,
            f_0039e508__generated,
            0x0039_e508
        ),
        (
            fake_0039e8b8,
            s13,
            OVERRIDE_0039E8B8,
            f_0039e8b8__generated,
            0x0039_e8b8
        ),
        (
            fake_0039f190,
            s13,
            OVERRIDE_0039F190,
            f_0039f190__generated,
            0x0039_f190
        ),
        (
            fake_0039f290,
            s13,
            OVERRIDE_0039F290,
            f_0039f290__generated,
            0x0039_f290
        ),
        (
            fake_0039f320,
            s13,
            OVERRIDE_0039F320,
            f_0039f320__generated,
            0x0039_f320
        ),
        (
            fake_0039f400,
            s13,
            OVERRIDE_0039F400,
            f_0039f400__generated,
            0x0039_f400
        ),
        (
            fake_0039fae8,
            s13,
            OVERRIDE_0039FAE8,
            f_0039fae8__generated,
            0x0039_fae8
        ),
        (
            fake_0039ffa0,
            s13,
            OVERRIDE_0039FFA0,
            f_0039ffa0__generated,
            0x0039_ffa0
        ),
        (
            fake_003a0c50,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            fake_003a1000,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            0x003a_1000
        ),
        (
            fake_003a19f8,
            s13,
            OVERRIDE_003A19F8,
            f_003a19f8__generated,
            0x003a_19f8
        ),
        (
            fake_003e6448,
            s14,
            OVERRIDE_003E6448,
            f_003e6448__generated,
            0x003e_6448
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
    );

    /// The floats the fake float getters answer with (PS2-valid: no NaN or infinity).
    const FLOATS: [u32; 16] = [
        0x0000_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x42c8_0000,
        0x3f00_0000,
        0xc2c8_0000,
        0x43b4_0000,
        0x4120_0000,
        0x3e80_0000,
        0x4049_0fdb,
        0x4420_0000,
        0xbf00_0000,
        0x42f0_0000,
        0x41a0_0000,
        0x3dcc_cccd,
        0x4000_0000,
    ];

    fn fake_miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        // Private stack buffers the typed side folds away: the old body's sprintf and hash of
        // them are answered here, uncounted.
        if on_stack(a0 as u32) && target == SPRINTF {
            let args = [c.g[A2][0], c.g[A3][0]];
            let format = c.g[A1][0] as u32;
            c.g[V0][0] = format_c(c, a0 as u32, format, args);
            c.pc = c.g[RA][0] as u32;
            return;
        }
        if on_stack(a0 as u32) && target == STR_HASH {
            let hash = crate::ui_boundaries::str_hash(c, a0 as u32);
            c.g[V0][0] = sx(hash);
            c.pc = c.g[RA][0] as u32;
            return;
        }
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
        journal_call(c, n, target);
        if target == BX_STRING_CTOR_CSTR && on_stack(a0 as u32) && c.bus.read32(CELLS_ON) != 0 {
            c.bus.write32(a0 as u32, 0x0170_0000 + 0x10 * n);
        }
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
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
            CREATE_SCREEN => {
                answer = if (seed + n) % 5 == 0 {
                    0
                } else {
                    SCREEN_OBJ as u64
                }
            }
            MEM_ALLOC_NAMED | NET_HELP_POPUP_CTOR | BUY_POPUP_CTOR | PROFILE_SAVE_PDA_CTOR => {
                answer = (if answer & 1 == 0 { POPUP_A } else { POPUP_B }) as u64
            }
            AUDIO_GET_INSTANCE => answer = AUDIO_OBJ as u64,
            SPLASH_GET_VIEW => answer = if answer & 3 == 0 { 0 } else { VIEW_OBJ as u64 },
            LOOKUP_VALUE => {
                answer = if answer & 1 == 0 {
                    0xffff
                } else {
                    [0, 3, 0x1_0000, 0x1_0000_ffff, 7][(answer >> 1) as usize % 5]
                }
            }
            _ => {}
        }
        c.g[V0][0] = answer;
        c.f[0] = FLOATS[(difftest::fakes::mix((n as u64) << 8 ^ target as u64) % 16) as usize];
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// Records the lent buffers a call consumes (the stack addresses differ between the two sides,
    /// the words in them must not): the position blocks of the splash calls and the draw call's
    /// extra registers and vectors, by call index.
    fn journal_call(c: &mut Cpu, n: u32, target: u32) {
        let entry = JOURNAL + 0x40 * n;
        let (a1, a2) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let words: Vec<(u32, u32)> = match target {
            SPLASH_INIT_DROP | SPLASH_INIT_CRYSTAL | SPLASH_SPAWN_CRYSTALS => vec![(a1, 2)],
            SPLASH_ADD_DROP => vec![(a1, 2), (a2, 2)],
            DRAW_TARGET => vec![(a1, 6), (c.g[T1][0] as u32, 4)],
            _ => Vec::new(),
        };
        let mut at = entry;
        for (address, count) in words {
            for i in 0..count {
                let value = c.bus.read32(address.wrapping_add(4 * i));
                c.bus.write32(at, value);
                at += 4;
            }
        }
        if target == DRAW_TARGET {
            let (t0, t2) = (c.g[T0][0], c.g[T2][0]);
            c.bus.write64(entry + 0x30, t0);
            c.bus.write64(entry + 0x38, t2);
        }
    }

    fn fill_words(c: &mut Cpu, rng: &mut difftest::Rng, base: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            let value = word(rng);
            c.bus.write32(base + offset, value);
        }
    }

    /// The generic vtable: `{ delta, 0, FAKE + 0x10 * entry }` for every 8-byte entry.
    fn fill_vtable(c: &mut Cpu, rng: &mut difftest::Rng, base: u32) {
        for entry in 0..GVT_BYTES / 8 {
            let delta = (rng.next_u32() % 9) * 4;
            c.bus.write16(base + 8 * entry, delta as u16);
            c.bus.write16(base + 8 * entry + 2, 0);
            c.bus
                .write32(base + 8 * entry + 4, fakes::FAKE + 0x10 * (entry % 0x100));
        }
    }

    /// The machine every test starts from: the objects the bodies reach, biased random contents,
    /// the generic vtable behind every object that has one, the callee answers and the argument
    /// lanes (the first a wide state pointer).
    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> difftest::Rng {
        let mut rng = fakes::machine(c, seed, 0x4e31_3802_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = fake_miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(
            UNWIND_AT,
            if seed < 12 {
                u32::MAX
            } else {
                (seed - 12) % 40
            },
        );
        for (base, bytes) in [
            (THIS, 0x1000),
            (ENGINE_OBJ, 0x100),
            (FACTORY_OBJ, 0x100),
            (FEEDBACK_OBJ, 0x100),
            (SCREEN_OBJ, 0x100),
            (IFACE_OBJ, 0x100),
            (INPUT_OBJ, 0x100),
            (MENU_OBJ, 0x100),
            (APP_OBJ, 0x100),
            (OWNER_OBJ, 0x100),
            (CHILD_OBJ, 0x100),
            (POPUP_A, 0x400),
            (POPUP_B, 0x400),
            (WIDGETS, 0x1000),
        ] {
            fill_words(c, &mut rng, base, bytes);
        }
        fill_vtable(c, &mut rng, GVT);
        // The object graph.
        c.bus.write32(GAME_GP.wrapping_sub(0x848), APP_OBJ);
        c.bus.write32(APP_OBJ + 0x78, IFACE_OBJ);
        c.bus.write32(ENGINE_OBJ, FACTORY_OBJ);
        c.bus.write32(ENGINE_OBJ + 0x0c, MENU_OBJ);
        c.bus.write32(ENGINE_OBJ + 0x14, FEEDBACK_OBJ);
        c.bus.write32(FACTORY_OBJ + 4, GVT);
        c.bus.write32(FACTORY_OBJ + VTABLE, GVT);
        c.bus.write32(FEEDBACK_OBJ, GVT);
        c.bus.write32(THIS + VTABLE, GVT);
        c.bus.write32(THIS + ENGINE, ENGINE_OBJ);
        c.bus.write32(THIS + 0x40, SCREEN_OBJ);
        c.bus.write32(THIS + 0x48, SCREEN_OBJ);
        c.bus.write32(SCREEN_OBJ + 0xd0, OWNER_OBJ);
        c.bus.write32(OWNER_OBJ + ENGINE, ENGINE_OBJ);
        c.bus.write32(IFACE_OBJ + 0x0c, GVT);
        c.bus.write32(IFACE_OBJ + VTABLE, GVT);
        c.bus.write32(INPUT_OBJ + VTABLE, GVT);
        c.bus.write32(MENU_OBJ + VTABLE, GVT);
        c.bus.write32(CHILD_OBJ + VTABLE, GVT);
        c.bus.write32(POPUP_A + VTABLE, GVT);
        c.bus.write32(POPUP_B + VTABLE, GVT);
        for k in 0..16 {
            c.bus.write32(widget(k) + VTABLE, GVT);
        }
        // The splash graph: the module and views behind the app word, the renderer and the render
        // state; the splash object itself is made of floats.
        for offset in (0..0x1100).step_by(4) {
            let value = FLOATS[(rng.next_u32() % 16) as usize];
            c.bus.write32(SPLASH + offset, value);
        }
        for (base, bytes) in [
            (MODULE_OBJ, 0x100),
            (VIEWS_OBJ, 0x100),
            (RENDER_STATE, 0x1100),
            (RENDERER, 0x1100),
        ] {
            fill_words(c, &mut rng, base, bytes);
        }
        c.bus.write32(APP_OBJ + 0x84, MODULE_OBJ);
        c.bus.write32(MODULE_OBJ + 0x84, VIEWS_OBJ);
        c.bus.write32(VIEWS_OBJ + 0x10, 2);
        c.bus.write32(VIEW_OBJ + 0x0c, GVT);
        c.bus.write32(VIEW_OBJ + VTABLE, GVT);
        c.bus.write32(GAME_GP.wrapping_sub(0x854), RENDER_STATE);
        c.bus.write32(RENDER_STATE + 0xe84, RECORD_OBJ);
        c.bus.write32(GAME_GP + 0x2a90, RENDERER);
        c.bus.write32(RENDERER + 0x10d8, GVT);
        c.bus
            .write32(GAME_GP + 0xa0c, 0x3f80_0000 | (rng.next_u32() & 0x7f_ffff));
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

    /// Sets the callee answer of call `n` (the fakes answer from this table by call index).
    fn answer_at(c: &mut Cpu, n: u32, value: u64) {
        c.bus.write64(ANSWERS + 8 * n, value);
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

    /// Forces the answers of calls `first..first + count` to the bits of `pattern` (0 or 1 per call).
    fn force_bits(c: &mut Cpu, first: u32, count: u32, pattern: u32) {
        for i in 0..count {
            answer_at(c, first + i, ((pattern >> i) & 1) as u64);
        }
    }

    /// Writes `value` into the word at `base + field`.
    fn put(c: &mut Cpu, base: u32, field: u32, value: u32) {
        c.bus.write32(base + field, value);
    }

    /// The hash the game's `StrHash` makes of `name`, as the word a widget holds.
    fn hash_word(name: &str) -> u32 {
        str_hash_bytes(name.as_bytes())
    }

    // -----------------------------------------------------------------------------------------
    // Constructors, destructors and wrappers. Branch coverage: no branches; the argument lanes
    // (whole registers with stale upper halves), the callee answers and, from seed 12 on, an
    // unwound first..sixth call vary.

    boundary_test!(
        yn_dialog_dtor_boundary,
        0x0021_c798,
        ssx3_game_base::difftest::fakes::deleted_body,
        yn_dialog_dtor_a,
        24
    );
    boundary_test!(
        yn_dialog_ctor_boundary,
        0x0021_c7c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        yn_dialog_ctor_a,
        24
    );
    boundary_test!(
        yn_dialog_update_boundary,
        0x0021_c828,
        ssx3_game_base::difftest::fakes::deleted_body,
        yn_dialog_update_a,
        24
    );
    boundary_test!(
        buy_attrib_ctor_2_boundary,
        0x0022_0df8,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_ctor_2_a,
        24
    );
    boundary_test!(
        buy_attrib_dtor_boundary,
        0x0022_0e30,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_dtor_a,
        24
    );
    boundary_test!(
        trophy_ctor_boundary,
        0x0022_22f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_ctor_a,
        24
    );
    boundary_test!(
        trophy_ctor_2_boundary,
        0x0022_2358,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_ctor_2_a,
        24
    );
    boundary_test!(
        trophy_dtor_boundary,
        0x0022_23c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_dtor_a,
        24
    );
    boundary_test!(
        ssxapp_global_ctors_boundary,
        0x0024_7e20,
        ssx3_game_base::difftest::fakes::deleted_body,
        ssxapp_global_ctors_a,
        24
    );
    boundary_test!(
        ssxapp_global_dtors_boundary,
        0x0024_7e40,
        ssx3_game_base::difftest::fakes::deleted_body,
        ssxapp_global_dtors_a,
        24
    );

    // -----------------------------------------------------------------------------------------
    // cFEStateMainMenu and NetFEState. Branch coverage: Init with and without a screen (the
    // CreateScreen answer is null on every fifth call index), the two pending groups answering
    // zero and nonzero in every combination (the answers of calls 12..17 are bits of the seed),
    // and an unwind at every call; OnChildEvent with events 0x15, 0x16, other and 0x1_0000_0016
    // (whole-register compares) and the child's answer zero and nonzero, every widget missing or
    // present; the NetFE popup action with and without a widget, with action 7, other actions;
    // ShowPopup with an attached popup, the popup already on top and a different one.

    boundary_test!(
        main_menu_init_boundary,
        0x0019_4aa8,
        ssx3_game_base::difftest::fakes::deleted_body,
        main_menu_init_a,
        160,
        |c, seed, _rng| {
            force_bits(c, 12, 6, seed >> 1);
        }
    );
    boundary_test!(
        main_menu_on_child_event_boundary,
        0x0019_5328,
        ssx3_game_base::difftest::fakes::deleted_body,
        main_menu_on_child_event_a,
        160,
        |c, seed, _rng| {
            c.g[A2][0] = [
                0x16,
                0x16,
                0x16,
                0x15,
                0x17,
                0,
                0x1_0000_0016,
                u64::MAX,
                0x16,
                0x16,
            ][seed as usize % 10];
            c.g[A1][0] = wide(CHILD_OBJ, seed);
            answer_at(c, 0, (seed / 10 % 2) as u64);
        }
    );
    boundary_test!(
        net_fe_state_on_widget_action_boundary,
        0x001a_8918,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_fe_state_on_widget_action_a,
        80,
        |c, seed, rng| {
            c.g[A2][0] = [7, 7, 7, 0, 5, 0x1_0000_0007, u64::MAX, 7][seed as usize % 8];
            let widget = if seed % 9 == 0 {
                0
            } else {
                wide(widget(seed), seed)
            };
            c.g[A1][0] = widget;
            put(c, THIS, ENGINE, ENGINE_OBJ);
            let _ = rng;
        }
    );
    boundary_test!(
        net_fe_state_show_popup_boundary,
        0x001a_9bc0,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_fe_state_show_popup_a,
        120,
        |c, seed, _rng| {
            let popup = if seed % 2 == 0 { POPUP_A } else { POPUP_B };
            c.g[A1][0] = wide(popup, seed);
            put(
                c,
                popup,
                0x2b8,
                [0, 1, 0, 0x1_0000, 0, 0][seed as usize % 6],
            );
            put(
                c,
                popup,
                0x1c,
                [0, u32::MAX, 0x1234_5678, 0x500, 0xc0ff, 0xffff][seed as usize % 6],
            );
            // The call that finds the popup on top answers the popup itself on every third seed.
            answer_at(
                c,
                0,
                if seed % 3 == 0 {
                    popup as u64
                } else {
                    0x1000 + seed as u64
                },
            );
        }
    );

    /// Main menu actions: 5 with every game mode value (and out-of-table ones), 6, 7, 8, others.
    const MENU_ACTIONS: [u64; 20] = [
        5,
        5,
        5,
        5,
        5,
        5,
        5,
        6,
        7,
        8,
        8,
        8,
        0,
        4,
        9,
        0x1_0000_0005,
        u64::MAX,
        5,
        5,
        8,
    ];
    const MENU_VALUES: [u32; 12] = [5, 9, 0xb, 0x16, 0x16, 0x31, 7, 0, 0x32, u32::MAX, 0x16, 4];

    // Branch coverage: no widget; every action of MENU_ACTIONS; action 5 with every value of
    // MENU_VALUES (the five table entries, the default entries and out-of-table values), the
    // mark at +0x48 clear and set (value 0x16 opens the popup or switches); action 8 with the
    // counter byte below and from 7 (also past 0x7f, a negative signed byte); every widget
    // missing or present through the FindObject answers.
    boundary_test!(
        main_menu_on_widget_action_boundary,
        0x0019_4ea8,
        ssx3_game_base::difftest::fakes::deleted_body,
        main_menu_on_widget_action_a,
        480,
        |c, seed, _rng| {
            c.g[A2][0] = MENU_ACTIONS[seed as usize % 20];
            let widget = widget(seed / 20);
            c.g[A1][0] = if seed % 13 == 0 {
                0
            } else {
                wide(widget, seed)
            };
            put(
                c,
                widget,
                WIDGET_ACTION_VALUE,
                MENU_VALUES[(seed / 3) as usize % 12],
            );
            put(c, THIS, 0x48, [0, 0, 1, 0][(seed / 7) as usize % 4]);
            c.bus.write8(
                THIS + 0x54,
                [0, 3, 5, 6, 0x7f, 0xff, 0x80, 1][(seed / 5) as usize % 8],
            );
            c.bus.write8(THIS + 0x14, (seed / 11) as u8);
        }
    );

    // -----------------------------------------------------------------------------------------
    // cFEStateBuyAttrib. The state's seven values, levels and bonus points, the cost and the
    // money are set per seed (negative, zero, small, large and level-11 values); every widget
    // is missing or present through the FindObject answers.

    /// The attribute arrays of `THIS`: values, levels and bonus points drawn per seed.
    /// The row-name and level formats the old Update* bodies hand to sprintf (rodata the
    /// synthetic image does not hold; on hash words the formatted name overruns the stack
    /// buffer). The typed side builds the same names natively.
    fn buy_attrib_formats(c: &mut Cpu) {
        for (at, format) in [
            (0x004a_2338, "lvl%d"),
            (0x004a_2340, "%d.%d"),
            (0x004a_2348, "cost%d"),
            (0x0046_f080, "Vector%d"),
            (0x004a_2350, "under%d"),
        ] {
            difftest::put_c_str(c, at, format);
        }
    }

    fn attribute_arrays(c: &mut Cpu, seed: u32) {
        for row in 0..7u32 {
            let key = fakes::mix((seed as u64) << 8 | row as u64) as u32;
            put(
                c,
                THIS,
                ba::VALUES + 4 * row,
                [0, 4, 5, 9, 14, 37, 60, u32::MAX - 6][(key % 8) as usize],
            );
            put(
                c,
                THIS,
                ba::LEVELS + 4 * row,
                [0, 1, 3, 10, 11, 12, 4, u32::MAX][(key / 8 % 8) as usize],
            );
            put(
                c,
                THIS,
                ba::BONUS + 4 * row,
                [0, 0, 1, 2, 3, u32::MAX, 1, 0][(key / 64 % 8) as usize],
            );
        }
        put(
            c,
            THIS,
            ba::TOTAL_COST,
            [0, 7, 100, u32::MAX, 3, 250][(seed / 3 % 6) as usize],
        );
        put(
            c,
            THIS,
            ba::MONEY,
            [0, 50, 100, 500, u32::MAX, 3][(seed / 7 % 6) as usize],
        );
        put(
            c,
            THIS,
            ba::PROMPT_OPEN,
            [0, 1, 0, 0, 7, 0][(seed / 5 % 6) as usize],
        );
        put(c, THIS, ba::PROMPT_WIDGET, widget(seed));
    }

    boundary_test!(
        buy_attrib_init_boundary,
        0x001f_4830,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_init_a,
        120,
        |c, seed, _rng| {
            attribute_arrays(c, seed);
        }
    );
    boundary_test!(
        buy_attrib_on_widget_created_boundary,
        0x001f_4910,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_on_widget_created_a,
        120,
        |c, seed, _rng| {
            for (at, text) in [
                (0x0046_f008, "BuyAttributesPrompt"),
                (0x004a_2320, "Buy_yes"),
                (0x004a_2328, "Buy_no"),
            ] {
                difftest::put_c_str(c, at, text);
            }
            let hash = [
                hash_word("BuyAttributesPrompt"),
                hash_word("AttribMenu"),
                hash_word("Buy_yes"),
                hash_word("Buy_no"),
                0x1234_5678,
                hash_word("Buy_no"),
                hash_word("AttribMenu"),
                0,
            ][seed as usize % 8];
            let widget = widget(seed / 8);
            c.g[A1][0] = wide(widget, seed);
            put(c, widget, WIDGET_NAME_HASH, hash);
        }
    );
    boundary_test!(
        buy_attrib_transition_in_boundary,
        0x001f_49d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_transition_in_a,
        48,
        |c, seed, _rng| {
            c.g[A1][0] = [0, 1, 0x1_0000_0000, u64::MAX, 5, 0][seed as usize % 6];
        }
    );
    boundary_test!(
        buy_attrib_on_activate_boundary,
        0x001f_49f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_on_activate_a,
        48,
        |c, seed, _rng| {
            put(c, THIS, ba::PROMPT_WIDGET, widget(seed));
        }
    );
    boundary_test!(
        buy_attrib_on_widget_notify_boundary,
        0x001f_4a38,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_on_widget_notify_a,
        48,
        |c, seed, _rng| {
            c.g[A2][0] = [
                0,
                7,
                8,
                9,
                10,
                11,
                0x100,
                u64::MAX,
                0x1_0000_0008,
                0x1_0000_000a,
                5,
                9,
            ][seed as usize % 12];
        }
    );
    boundary_test!(
        buy_attrib_on_child_event_boundary,
        0x001f_4a60,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_on_child_event_a,
        96,
        |c, seed, _rng| {
            c.g[A2][0] =
                [0x16, 0x16, 0x16, 0x15, 0x17, 0x1_0000_0016, u64::MAX, 0x16][seed as usize % 8];
            let child = widget(seed / 8);
            c.g[A1][0] = wide(child, seed);
            put(
                c,
                child,
                0x6c,
                [0, 1, 0x1_0000, 0, u32::MAX, 5][(seed / 3) as usize % 6],
            );
        }
    );
    boundary_test!(
        buy_attrib_on_widget_action_boundary,
        0x001f_4a90,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_on_widget_action_a,
        240,
        |c, seed, _rng| {
            attribute_arrays(c, seed);
            c.g[A2][0] =
                [5, 5, 5, 6, 6, 6, 5, 7, 0, 0x1_0000_0005, 6, u64::MAX][seed as usize % 12];
            c.g[A1][0] = if seed % 11 == 0 {
                0
            } else {
                wide(widget(seed / 12), seed)
            };
            // The factory's answer (the state the widget leads to; call 0 on the back action) and the
            // thread lookup (call 2) are forced.
            answer_at(c, 0, [0, 5, 0x1_0000_0000, 9][(seed / 13 % 4) as usize]);
            answer_at(c, 2, (seed / 17 % 4) as u64);
        }
    );
    boundary_test!(
        buy_attrib_post_input_boundary,
        0x001f_4c30,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_post_input_a,
        480,
        |c, seed, _rng| {
            attribute_arrays(c, seed);
            // The selected row byte of every widget (the menu is whichever widget FindObject answers).
            for k in 0..16 {
                c.bus.write8(widget(k) + 0x95, ((seed / 5 + k) % 7) as u8);
            }
            c.g[A1][0] = wide(INPUT_OBJ, seed);
            // Calls: 0 PostInput, 1 GetInstance, 2 GetInterface, 3 StrHash, 4 FindObject, 5 the left
            // query, then either the cost (left pressed) or the right query and its cost.
            answer_at(c, 4, 1 + seed as u64 % 3);
            answer_at(c, 5, (seed / 2 % 2) as u64);
            answer_at(
                c,
                6,
                if seed / 4 % 3 == 0 {
                    0
                } else {
                    1 + seed as u64 % 40
                },
            );
            answer_at(c, 7, 1 + seed as u64 % 30);
            answer_at(c, 8, 1 + seed as u64 % 20);
            for n in 9..14 {
                answer_at(c, n, [0, 1, 1, 0][(seed / 8 % 4) as usize]);
            }
        }
    );
    boundary_test!(
        buy_attrib_update_total_cost_boundary,
        0x001f_5240,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_update_total_cost_a,
        64,
        |c, seed, _rng| {
            attribute_arrays(c, seed);
        }
    );
    boundary_test!(
        buy_attrib_update_money_boundary,
        0x001f_52a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_update_money_a,
        64,
        |c, seed, _rng| {
            attribute_arrays(c, seed);
        }
    );
    boundary_test!(
        buy_attrib_update_level_text_boundary,
        0x001f_4ea8,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_update_level_text_a,
        160,
        |c, seed, _rng| {
            attribute_arrays(c, seed);
            buy_attrib_formats(c);
        }
    );
    boundary_test!(
        buy_attrib_update_cost_text_boundary,
        0x001f_4fc0,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_update_cost_text_a,
        160,
        |c, seed, _rng| {
            attribute_arrays(c, seed);
            buy_attrib_formats(c);
        }
    );
    boundary_test!(
        buy_attrib_update_bars_boundary,
        0x001f_50b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_update_bars_a,
        160,
        |c, seed, _rng| {
            attribute_arrays(c, seed);
            buy_attrib_formats(c);
            // The bar scale: a few floats, including one the product of which would round.
            c.bus.write32(
                GAME_GP.wrapping_sub(0x554c),
                [
                    0x3f80_0000,
                    0x4048_f5c3,
                    0xbf00_0000,
                    0x0000_0000,
                    0x42c8_0000,
                ][seed as usize % 5],
            );
        }
    );
    boundary_test!(
        buy_attrib_commit_purchase_boundary,
        0x001f_5300,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_attrib_commit_purchase_a,
        200,
        |c, seed, _rng| {
            attribute_arrays(c, seed);
            // Small bonus counts keep the buy loops short; the money word and cost are as set.
            for row in 0..7u32 {
                put(
                    c,
                    THIS,
                    ba::BONUS + 4 * row,
                    [0, 1, 2, 3, 0, u32::MAX, 1][((seed + row) % 7) as usize],
                );
            }
        }
    );

    // -----------------------------------------------------------------------------------------
    // OVScreenYNDialog and OVScreenTrophy. Branch coverage: Init with and without a screen, every
    // dialog mode (0..6, 7, 9, -1, 0x1_0000_0003) and widgets present or missing; the created
    // widget named "Menu0000" or not with mode 6 or not; every notification; the trophy action
    // 5/6/other with and without a widget, an action value of 1 or not, the factory answering a
    // state or none.

    boundary_test!(
        yn_dialog_init_boundary,
        0x0020_d338,
        ssx3_game_base::difftest::fakes::deleted_body,
        yn_dialog_init_a,
        200,
        |c, seed, _rng| {
            put(
                c,
                THIS,
                YN_MODE,
                [0, 1, 2, 3, 4, 5, 6, 7, 9, u32::MAX, 3, 6, 1][seed as usize % 13],
            );
        }
    );
    boundary_test!(
        yn_dialog_on_widget_created_boundary,
        0x0020_d4f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        yn_dialog_on_widget_created_a,
        96,
        |c, seed, _rng| {
            difftest::put_c_str(c, 0x0046_e818, "Menu0000");
            let widget = widget(seed / 4);
            c.g[A1][0] = wide(widget, seed);
            put(
                c,
                widget,
                WIDGET_NAME_HASH,
                if seed % 4 == 0 {
                    0x1234
                } else {
                    hash_word("Menu0000")
                },
            );
            put(
                c,
                THIS,
                YN_MODE,
                [6, 0, 6, 1, 0x1_0000_0006u64 as u32, 5][(seed / 2) as usize % 6],
            );
        }
    );
    boundary_test!(
        yn_dialog_on_widget_notify_boundary,
        0x0020_d568,
        ssx3_game_base::difftest::fakes::deleted_body,
        yn_dialog_on_widget_notify_a,
        48,
        |c, seed, _rng| {
            c.g[A2][0] = [
                0,
                7,
                8,
                9,
                10,
                11,
                0x100,
                u64::MAX,
                0x1_0000_0008,
                0x1_0000_000a,
                5,
                9,
            ][seed as usize % 12];
        }
    );
    boundary_test!(
        trophy_init_boundary,
        0x0020_e938,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_init_a,
        96
    );
    boundary_test!(
        trophy_on_widget_action_boundary,
        0x0020_e9a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_on_widget_action_a,
        240,
        |c, seed, _rng| {
            c.g[A2][0] =
                [5, 5, 6, 6, 5, 6, 7, 0, 0x1_0000_0005, u64::MAX, 5, 6][seed as usize % 12];
            let widget = widget(seed / 12);
            c.g[A1][0] = if seed % 7 == 0 { 0 } else { wide(widget, seed) };
            put(
                c,
                widget,
                WIDGET_ACTION_VALUE,
                [1, 0, 1, 2, 1, u32::MAX][(seed / 3) as usize % 6],
            );
            // The factory's answer (the state): call 1 on action 5 (after the scale call), call 0
            // on action 6.
            answer_at(c, 0, [0, 6, 0x1_0000_0000, 9][(seed / 5 % 4) as usize]);
            answer_at(c, 1, [0, 6, 0x1_0000_0000, 9][(seed / 5 % 4) as usize]);
        }
    );

    // -----------------------------------------------------------------------------------------
    // cSplashManager. The manager object is made of floats; the counts, the global limits, the
    // random seed, the position buffers and the view graph are set per seed. The leaf
    // initialisers are compared on their whole RAM effect (including the generator's seed word).

    /// A float of the pool for choice `k` of fixture `seed`.
    fn pool_float(seed: u32, k: u32) -> u32 {
        FLOATS[(fakes::mix((seed as u64) << 8 | k as u64) % 16) as usize]
    }

    /// The position buffer (four floats) and the range block behind it.
    fn float_buffers(c: &mut Cpu, seed: u32) {
        for i in 0..8 {
            put(c, POS_BUF, 4 * i, pool_float(seed, i));
        }
    }

    /// The counts of live drops and crystals and the global limits.
    fn splash_counts(c: &mut Cpu, seed: u32) {
        put(
            c,
            SPLASH,
            sp::DROP_COUNT,
            [0, 1, 5, 27, 28, 29, 30, 14, 9, 3][(seed % 10) as usize],
        );
        put(
            c,
            SPLASH,
            sp::CRYSTAL_COUNT,
            [0, 20, 28, 29, 30, 2, 14, 7, 11, 1][(seed / 3 % 10) as usize],
        );
        put(
            c,
            GAME_GP,
            0x1164,
            [29, 5, 0, 29, 2, 29][(seed / 7 % 6) as usize],
        );
        put(
            c,
            GAME_GP,
            0x1168,
            [29, 3, 0, 29, 30, 29][(seed / 11 % 6) as usize],
        );
    }

    boundary_test!(
        splash_init_field0_boundary,
        0x002f_2588,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_init_field0_a,
        24,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH + 0x1c + 0x3c * (seed % 30), seed);
        }
    );
    boundary_test!(
        splash_init_field4_boundary,
        0x002f_2d60,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_init_field4_a,
        24,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH + 0x724 + 0x4c * (seed % 30), seed);
        }
    );
    boundary_test!(
        splash_reset_boundary,
        0x002f_39c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_reset_a,
        24,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH, seed);
        }
    );
    boundary_test!(
        splash_ctor_boundary,
        0x002f_3550,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_ctor_a,
        64,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH, seed);
        }
    );
    boundary_test!(
        splash_dtor_boundary,
        0x002f_3618,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_dtor_a,
        24,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH, seed);
        }
    );
    boundary_test!(
        splash_add_drop_boundary,
        0x002f_37a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_add_drop_a,
        120,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH, seed);
            c.g[A1][0] = wide(POS_BUF, seed / 2);
            c.g[A2][0] = wide(POS_BUF + 0x10, seed / 3);
            float_buffers(c, seed);
            splash_counts(c, seed);
        }
    );
    boundary_test!(
        splash_set_snow_amount_boundary,
        0x002f_4330,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_set_snow_amount_a,
        160,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH, seed);
            c.f[12] = pool_float(seed, 20);
            put(c, GAME_GP, 0x1190, pool_float(seed / 3, 21));
        }
    );
    boundary_test!(
        splash_reset_for_camera_boundary,
        0x002f_41a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_reset_for_camera_a,
        160,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH, seed);
            put(c, VIEWS_OBJ, 0x10, [0, 1, 2, 3, 2, 1][(seed % 6) as usize]);
            for i in 0..3 {
                put(
                    c,
                    VIEWS_OBJ,
                    4 + 4 * i,
                    if (seed >> (i + 1)) & 1 == 0 {
                        SPLASH
                    } else {
                        0x1234
                    },
                );
            }
            // Half of the seeds read a live typed view manager (stale guest bytes).
            if (seed / 6) % 2 == 1 {
                difftest::adopt_stale::<GameViewMan>(c, VIEWS_OBJ);
            }
        }
    );
    boundary_test!(
        splash_add_all_views_boundary,
        0x002f_4118,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_add_all_views_a,
        120,
        |c, seed, _rng| {
            c.g[A0][0] = wide(POS_BUF, seed);
            c.f[12] = pool_float(seed, 30);
            put(c, VIEWS_OBJ, 0x10, [0, 1, 2, 3, 2, 1][(seed % 6) as usize]);
            if (seed / 6) % 2 == 1 {
                difftest::adopt_stale::<GameViewMan>(c, VIEWS_OBJ);
            }
        }
    );
    boundary_test!(
        splash_init_drop_boundary,
        0x002f_2598,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_init_drop_a,
        200,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH + 0x1c, seed);
            c.g[A1][0] = wide(POS_BUF, seed / 2);
            c.g[A2][0] = wide(POS_BUF + 0x10, seed / 3);
            float_buffers(c, seed);
        }
    );
    boundary_test!(
        splash_init_crystal_boundary,
        0x002f_2d70,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_init_crystal_a,
        200,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH + 0x724, seed);
            c.g[A1][0] = wide(POS_BUF, seed / 2);
            c.g[A2][0] = [0, 1, 3, u64::MAX, 20, 0x1_0000_0002, 2, 5][(seed / 3 % 8) as usize];
            float_buffers(c, seed);
        }
    );
    boundary_test!(
        splash_spawn_crystals_boundary,
        0x002f_3640,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_spawn_crystals_a,
        160,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH, seed);
            c.g[A1][0] = wide(POS_BUF, seed / 2);
            c.g[A2][0] =
                [0, 1, 3, 5, u64::MAX, 40, 2, 0xffff_ffff_0000_0003][(seed / 3 % 8) as usize];
            float_buffers(c, seed);
            splash_counts(c, seed);
        }
    );
    boundary_test!(
        splash_emit_pending_boundary,
        0x002f_3810,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_emit_pending_a,
        200,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH, seed);
            put(
                c,
                SPLASH,
                sp::EMIT_REMAINDER,
                [
                    0x0000_0000,
                    0x3f00_0000,
                    0x3fc0_0000,
                    0x406c_cccd,
                    0x414e_6666,
                    0xc000_0000,
                    0x42c8_0000,
                    0x4040_0000,
                ][(seed % 8) as usize],
            );
            put(
                c,
                GAME_GP,
                0x116c,
                [0, 0x3f80_0000, 0x3f00_0000, 0x3e80_0000][(seed / 8 % 4) as usize],
            );
            put(c, GAME_GP, 0x1174, [1, 5, 0, 3, 7][(seed / 5 % 5) as usize]);
            put(
                c,
                GAME_GP,
                0x1178,
                [5, 5, 0, 2, 20][(seed / 7 % 5) as usize],
            );
            splash_counts(c, seed);
        }
    );
    boundary_test!(
        splash_add_from_point_boundary,
        0x002f_4260,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_add_from_point_a,
        240,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH, seed);
            c.g[A1][0] = wide(POS_BUF, seed / 2);
            c.f[12] = pool_float(seed, 40);
            for i in 0..4 {
                put(c, POS_BUF, 4 * i, pool_float(seed / 5, 50 + i));
                put(
                    c,
                    SPLASH,
                    sp::REFERENCE + 4 * i,
                    [0, 0x3f80_0000, 0x3f00_0000, 0x4120_0000][((seed / 7 + i) % 4) as usize],
                );
            }
            put(c, SPLASH, sp::SNOW_AMOUNT, pool_float(seed / 3, 60));
            put(c, GAME_GP, 0x1188, pool_float(seed / 11, 61));
        }
    );
    boundary_test!(
        splash_render_drop_boundary,
        0x002f_2c30,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_render_drop_a,
        160,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH + 0x1c, seed);
            c.g[A1][0] = wide(POS_BUF, seed / 2);
            float_buffers(c, seed);
            put(c, GAME_GP, 0x2408, seed & 1);
            put(c, GAME_GP, 0x2418, seed / 2 & 1);
        }
    );
    boundary_test!(
        splash_render_crystal_boundary,
        0x002f_3418,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_render_crystal_a,
        160,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH + 0x724, seed);
            c.g[A1][0] = wide(POS_BUF, seed / 2);
            float_buffers(c, seed);
            put(c, GAME_GP, 0x2428, seed & 1);
            put(c, GAME_GP, 0x2438, seed / 2 & 1);
        }
    );

    /// The machine of the lens rate tests at `hz`: the step follows the rate, and the random ranges
    /// are single values, so every step is the same.
    fn lens(hz: u32) -> Box<Cpu> {
        let mut c = difftest::fresh();
        setup(&mut c, 0, 0);
        ssx3_game_base::tick::set_for_test(&mut c, hz);
        for (field, value) in [
            // Drops: the growth, the push, the speed limit, the share of the velocity.
            (0x11c0, 0.02f32),
            (0x11c4, 0.02),
            (0x11c8, 0.05),
            (0x11cc, 0.05),
            (0x11d0, 6.0),
            (0x11d4, 1.0),
            (0x11d8, 1.0),
            // Crystals: the growth, the push and the speed limit.
            (0x1214, 0.02),
            (0x1218, 0.02),
            (0x121c, 0.05),
            (0x1220, 0.05),
            (0x1224, 6.0),
            // The snow: its least amount and its scale. The spray: its reach, its least amount of
            // snow, its speed limit and its gain.
            (0x1190, 1.5),
            (0x1194, 0.01),
            (0x1180, 450.0),
            (0x1188, 1.0),
            (0x1184, 100.0),
            (0x118c, 1.0),
            // The camera speed the push starts at, and the point it goes away from.
            (0x1198, 50.0),
            (0x24c8, 320.0),
            (0x24cc, 240.0),
        ] {
            put(&mut c, GAME_GP, field, value.to_bits());
        }
        put(&mut c, GAME_GP - 0x38f4, 0, 0.01f32.to_bits());
        put(&mut c, GAME_GP - 0x38f8, 0, 1.0f32.to_bits());
        for age in [0x3918, 0x390c] {
            let step = ssx3_game_base::tick::step_bits(hz);
            c.bus.write32(GAME_GP - age, step);
        }
        c
    }

    /// The rates and how far a constant kick of 1 per frame takes a drop from rest in half a second:
    /// `450 + 900 / hz`, worked out by hand (the sum of the speeds of `hz / 2` steps).
    const WAYS: [(u32, f32); 4] = [(60, 465.0), (120, 457.5), (144, 456.25), (240, 453.75)];

    /// The kick and the push on a drop, and where it starts: the kicks alone (a camera too slow for
    /// the push), then the push alone, along each axis from the point it goes away from.
    const KICKS: [([f32; 2], f32, [f32; 2]); 3] = [
        ([0.02, 0.03], 0.0, [400.0, 200.0]),
        ([0.0, 0.0], 0.05, [400.0, 240.0]),
        ([0.0, 0.0], 0.05, [320.0, 300.0]),
    ];

    fn near(c: &mut Cpu, address: u32, want: f32, slack: f32, hz: u32) {
        let got = f32::from_bits(c.bus.read32(address));
        assert!(
            (got - want).abs() <= slack,
            "{hz} Hz, {address:#x}: {got}, not {want}"
        );
    }

    /// Half a second from rest at `hz`: `step` runs on the particle at `base`, whose place, sizes,
    /// velocity and age are at `fields`. A size grows by 0.02 per frame.
    fn half_a_second(
        c: &mut Cpu,
        (hz, way): (u32, f32),
        (kick, push, from): ([f32; 2], f32, [f32; 2]),
        base: u32,
        [place, size, velocity, age]: [u32; 4],
        step: fn(&mut Cpu, u64, FpuF32) -> u64,
    ) {
        for axis in 0..2 {
            let at = 4 * axis as u32;
            put(c, base, place + at, from[axis].to_bits());
            put(c, base, size + at, 4.0f32.to_bits());
            put(c, base, velocity + at, 0);
        }
        put(c, base, age, 0);
        put(c, base, age + 4, 10.0f32.to_bits());
        let camera = FpuF32::from_f32(if push > 0.0 { 120.0 } else { 0.0 });
        for _ in 0..hz / 2 {
            step(c, base as u64, camera);
        }
        for axis in 0..2 {
            let at = base + 4 * axis as u32;
            let away = from[axis] != [320.0, 240.0][axis];
            let kick = kick[axis] + if away { push } else { 0.0 };
            near(c, at + place, from[axis] + kick * way, 0.02, hz);
            near(c, at + velocity, kick * 30.0, 1e-3, hz);
            near(c, at + size, 4.6, 1e-3, hz);
        }
        near(c, base + age, 0.5, 1e-3, hz);
    }

    // Typed only: from rest, a drop has the speed and the size it has at 60 Hz after half a second,
    // and the way of the finer steps.
    #[test]
    fn splash_update_drop_follows_the_rate() {
        for rate in WAYS {
            for case in KICKS {
                let mut c = lens(rate.0);
                for (field, value) in [
                    (0x11b0, case.0[0]),
                    (0x11b4, case.0[0]),
                    (0x11b8, case.0[1]),
                    (0x11bc, case.0[1]),
                ] {
                    put(&mut c, GAME_GP, field, value.to_bits());
                }
                let fields = [0x4, 0xc, 0x14, 0x1c];
                let step = splash_update_drop;
                half_a_second(&mut c, rate, case, SPLASH + 0x1c, fields, step);
            }
        }
    }

    // Typed only: as for the drop, with the crystal's own drift in place of the kick.
    #[test]
    fn splash_update_crystal_follows_the_rate() {
        for rate in WAYS {
            for case in KICKS {
                let mut c = lens(rate.0);
                let crystal = SPLASH + 0x724;
                put(&mut c, crystal, 0x40, 10.0f32.to_bits());
                put(&mut c, crystal, 0x44, case.0[0].to_bits());
                put(&mut c, crystal, 0x48, case.0[1].to_bits());
                let fields = [0x8, 0x10, 0x18, 0x20];
                half_a_second(&mut c, rate, case, crystal, fields, splash_update_crystal);
            }
        }
    }

    // Typed only: the snow and the spray add as many drops in a second at any rate.
    #[test]
    fn splash_amounts_follow_the_rate() {
        let added = |hz: u32| {
            let mut c = lens(hz);
            put(&mut c, SPLASH, sp::STATE_1020, 5.0f32.to_bits());
            put(&mut c, SPLASH, sp::EMIT_REMAINDER, 0);
            for _ in 0..hz {
                splash_set_snow_amount(&mut c, SPLASH as u64, FpuF32::from_f32(60.0));
            }
            let snow = f32::from_bits(c.bus.read32(SPLASH + sp::EMIT_REMAINDER));
            put(&mut c, SPLASH, sp::EMIT_REMAINDER, 0);
            for i in 0..4 {
                put(&mut c, POS_BUF, 4 * i, 0);
                put(&mut c, SPLASH, sp::REFERENCE + 4 * i, 0);
            }
            for _ in 0..hz {
                splash_add_from_point(&mut c, SPLASH as u64, POS_BUF as u64, FpuF32::from_f32(1e6));
            }
            let spray = f32::from_bits(c.bus.read32(SPLASH + sp::EMIT_REMAINDER));
            (snow, spray)
        };
        let (snow, spray) = added(60);
        assert!(snow > 0.1 && spray > 0.1, "60 Hz: {snow}, {spray}");
        for hz in [120, 240] {
            let (a, b) = added(hz);
            assert!((a / snow - 1.0).abs() < 1e-3, "{hz} Hz: {a}, not {snow}");
            assert!((b / spray - 1.0).abs() < 1e-3, "{hz} Hz: {b}, not {spray}");
        }
    }

    boundary_test!(
        splash_update_crystal_boundary,
        0x002f_3030,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_update_crystal_a,
        400,
        |c, seed, _rng| {
            c.g[A0][0] = wide(SPLASH + 0x724 + 0x4c * (seed % 3), seed);
            c.f[12] = pool_float(seed, 70);
            let crystal = SPLASH + 0x724 + 0x4c * (seed % 3);
            // The timer, age and life, position and radii are drawn from the pool per seed; the
            // reference point and thresholds are the image's globals.
            for (field, k) in [
                (0x40, 1),
                (0x20, 2),
                (0x24, 3),
                (0x8, 4),
                (0xc, 5),
                (0x10, 6),
                (0x14, 7),
                (0x18, 8),
                (0x1c, 9),
            ] {
                put(c, crystal, field, pool_float(seed / 2, k));
            }
            put(c, crystal, 4, 1);
        }
    );

    boundary_test!(
        splash_update_drop_boundary,
        0x002f_2810,
        ssx3_game_base::difftest::fakes::deleted_body,
        splash_update_drop_a,
        400,
        |c, seed, _rng| {
            let drop = SPLASH + 0x1c + 0x3c * (seed % 3);
            c.g[A0][0] = wide(drop, seed);
            c.f[12] = pool_float(seed, 80);
            // The age, life, position, sizes and velocity are drawn from the pool per seed.
            for (field, k) in [
                (0x1c, 1),
                (0x20, 2),
                (0x4, 3),
                (0x8, 4),
                (0xc, 5),
                (0x10, 6),
                (0x14, 7),
                (0x18, 8),
            ] {
                put(c, drop, field, pool_float(seed / 2, k));
            }
            put(c, drop, 0, 1);
        }
    );
    // -----------------------------------------------------------------------------------------
    // OVScreenFinalStandings_RecvChatMessage. Branch coverage: chat flag off; no screen; no
    // session pointer; an empty session; the session refusing the message; either popup widget
    // missing or present (hidden); the chat line shown with an empty width halfword or not.

    boundary_test!(
        final_standings_recv_chat_message_boundary,
        0x0020_a4e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        final_standings_recv_chat_message_a,
        300,
        |c, seed, rng| {
            c.bus.write32(CELLS_ON, 1);
            put(
                c,
                GAME_GP.wrapping_sub(0x204),
                0,
                if seed % 7 == 0 { 0 } else { POPUP_A },
            );
            put(c, POPUP_A, 0, if seed % 5 == 0 { 0 } else { 1 });
            put(c, NET_STATE, 0, if seed % 4 == 0 { 0 } else { 1 });
            put(
                c,
                THIS,
                OV_SCREEN,
                if seed % 6 == 0 { 0 } else { SCREEN_OBJ },
            );
            put(c, THIS, OV_CHAT_TEXT, rng.next_u32());
            answer_at(c, 1, (seed % 3 != 0) as u64);
            for k in 0..16 {
                let field = if (seed + k) % 3 == 0 {
                    0
                } else {
                    rng.next_u32() & 0xffff
                };
                c.bus.write16(widget(k) + CHAT_LINE_FIELD_C8, field as u16);
            }
        }
    );

    // -----------------------------------------------------------------------------------------
    // OVScreenYNDialog_OnWidgetAction (a void function: `v0` is not compared). Branch coverage,
    // by independent per-seed draws: no widget; events 5, 6, 7 and a wide 5; actions 0, 1 and
    // others; every dialog type (0..6, 7, -1); type 0 with the game event 6..11 (every mode),
    // outside the range and negative, with the replay flag set or not; type 1 with and without
    // a net session and with the front-end flag set or not; states 3 and 5 with stack depths 1..4;
    // the other types straight through. The dead autosave popup of type 1 is not reproduced.
    #[test]
    fn yn_dialog_on_widget_action_boundary() {
        fn new(c: &mut Cpu) {
            yn_dialog_on_widget_action_a(c);
        }
        fakes::boundary_mapped(
            new,
            1500,
            &|c, seed| {
                setup(c, seed, 0x0020_d590);
                let pick = |salt: u64, n: u64| (fakes::mix((seed as u64) << 8 ^ salt) % n) as u32;
                let target = widget(pick(1, 16));
                c.g[A1][0] = if pick(2, 17) == 0 {
                    0
                } else {
                    wide(target, seed)
                };
                put(
                    c,
                    target,
                    WIDGET_ACTION_VALUE,
                    [0, 0, 0, 1, 1, 2, u32::MAX][pick(3, 7) as usize],
                );
                c.g[A2][0] = [5, 5, 5, 5, 6, 6, 7, 0, 0x1_0000_0005][pick(4, 9) as usize];
                put(
                    c,
                    THIS,
                    YN_MODE,
                    [0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 6, 7, u32::MAX][pick(5, 13) as usize],
                );
                let event =
                    [6, 7, 8, 9, 10, 11, 5, 12, 0xff, 0, 6, 7, 10, 11][pick(6, 14) as usize];
                c.bus.write8(RACE_SETTINGS + RACE_SETTINGS_EVENT, event);
                c.bus
                    .write8(RACE_SETTINGS + RACE_SETTINGS_GAME_MODE, pick(7, 256) as u8);
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x9e8), pick(8, 2) * (1 + pick(13, 3)));
                c.bus.write32(GAME_GP.wrapping_sub(0x69c), 1 + pick(9, 4));
                for i in 0..5 {
                    c.bus
                        .write32(STATE_ID_STACK + 4 * i, pick(10 + 100 * i as u64, 8));
                }
                c.bus.write32(
                    GAME_GP.wrapping_sub(0x204),
                    if pick(11, 2) == 0 { 0 } else { POPUP_A },
                );
                c.bus.write8(LEAVE_TO_FE_FLAG, pick(12, 2) as u8);
            },
            keep,
            &[],
        );
    }

    /// The module and its AI are live objects whose blocks hold older words: the dialog's rider
    /// and replay follow the live ones, not the blocks.
    #[test]
    fn dialog_reads_the_live_module_and_ai() {
        use ssx3_game_base::race::Ai;
        const APP: u32 = DATA + 0x6000;
        const GAME: u32 = DATA + 0x6100;
        const AI: u32 = DATA + 0x6300;
        const OLD_AI: u32 = DATA + 0x6500;
        const PLAYER: u32 = DATA + 0x6600;
        const OLD_PLAYER: u32 = DATA + 0x6700;
        const REPLAY: u32 = DATA + 0x6800;
        const OLD_REPLAY: u32 = DATA + 0x6900;
        const RIDER: u32 = DATA + 0x6a00;
        let mut c = crate::difftest::fresh();
        c.g[GP][0] = sx(GAME_GP);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), APP);
        c.bus.write32(APP + APP_GAME, GAME);
        c.bus.write32(GAME + 0x0c, OLD_AI);
        c.bus.write32(GAME + 0x28, OLD_REPLAY);
        c.bus.write32(AI + 0x40, OLD_PLAYER);
        c.bus.write32(PLAYER + PLAYER_RIDER, RIDER);
        {
            let g = c.object::<GameModule>(GAME);
            g.ai = AI;
            g.replay = REPLAY;
        }
        c.object::<Ai>(AI).players[0] = PLAYER;
        assert_eq!(dialog_module_word(&mut c, |g| g.replay), REPLAY as u64);
        assert_eq!(dialog_rider(&mut c), RIDER as u64);
    }

    /// The restart of the event gives the live AI's first player to both of the player's calls,
    /// while the module's and the AI's blocks name others.
    #[test]
    fn yn_dialog_restart_takes_the_live_ais_player() {
        use ssx3_game_base::race::Ai;
        // In the splash object's place, which the dialog does not use.
        const AI: u32 = SPLASH;
        const OLD_AI: u32 = SPLASH + 0x100;
        const PLAYER: u32 = SPLASH + 0x200;
        const OLD_PLAYER: u32 = SPLASH + 0x300;
        const RIDER: u32 = SPLASH + 0x400;
        const OLD_RIDER: u32 = SPLASH + 0x500;
        let mut c = difftest::fresh();
        setup(&mut c, 0, 0x0020_d590);
        put(&mut c, MODULE_OBJ, 0x0c, OLD_AI);
        put(&mut c, OLD_AI, 0x40, OLD_PLAYER);
        put(&mut c, AI, 0x40, OLD_PLAYER);
        put(&mut c, PLAYER, PLAYER_RIDER, RIDER);
        put(&mut c, OLD_PLAYER, PLAYER_RIDER, OLD_RIDER);
        c.object::<GameModule>(MODULE_OBJ).ai = AI;
        c.object::<Ai>(AI).players[0] = PLAYER;
        // "Yes" on a type-4 dialog.
        c.g[A1][0] = widget(1) as u64;
        c.g[A2][0] = 5;
        put(&mut c, widget(1), WIDGET_ACTION_VALUE, 0);
        put(&mut c, THIS, YN_MODE, 4);
        yn_dialog_on_widget_action_a(&mut c);
        let targets = fakes::logged_targets(&mut c);
        for target in [RIDER_SET_STATE, RIDER_SET_FLAG] {
            let n = targets.iter().position(|&t| t == target);
            let n = n.expect("the restart sets the rider") as u32;
            let a0 = fakes::LOG_START + 0x220 * n + 0x10 + 16 * A0 as u32;
            assert_eq!(c.bus.read32(a0), RIDER);
        }
    }
}
