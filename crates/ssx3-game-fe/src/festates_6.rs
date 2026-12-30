//! n17 writer 6: the `cFEStateOptionsGame`/`cFEStateOptionsSaveLoad` states, the `BoltFile` cache,
//! the `cFEStateRewardGallery` family (gallery, concept arts, preview reward), the
//! `OVScreenFreestylePre`/`OVScreenMap` screens and two small `ovstatepause` helpers.
//!
//! Persistent guest layouts (the state and screen objects, the widgets, the cache slots and
//! tables) keep their addresses and field offsets and are reached through named offsets; every
//! temporary is a Rust local. Calls into code that is not typed here stay address bridges that
//! prepare the registers the old body had live (the inherited `a1`..`a3` of a first call, a
//! forwarded `a0`, the widget a vtable call was made on); same-unit calls stay by address so the
//! call logs match until the old bodies are deleted. Scratch buffers handed to `sprintf` and
//! friends live below `sp` for the duration of one call. Nothing here charges cycles, opens
//! guest stack frames or services kernel objects.
//!
//! `TYPED` lists every typed body of the file. Scratch that a register-level callee used to write
//! and the body read back is now an owned result (the list lookup of `UIListBox_FindItemByValue`,
//! the world positions of `UIObject_GetWorldPosition`, the entry name of `SHPS_GetEntryName`) or
//! plain Rust (the four-character name copy); a buffer is lent only to a guest comparator callback
//! (`qsort`) or a virtual slot.

use crate::abi;
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::bolt_file::{
    self, BANKS, BoltSlot, SLOT_SIZE, SLOTS, adopt_bolt_manager, read_bolt_slot, read_bolt_totals,
    with_bolt_slot, with_bolt_totals,
};
use ssx3_game_base::gamemode::{GameModeMan, RIDERS, read_game_mode_man};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

pub type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers (this file only; every part uses these, none redefines them).

/// `base + field` as a guest address.
pub fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + imm`, sign-extended into a whole register.
pub fn addi(base: u64, imm: i32) -> u64 {
    sx((base as u32).wrapping_add(imm as u32))
}

/// `addu`: the low words added, sign-extended.
pub fn add32(a: u64, b: u32) -> u64 {
    sx((a as u32).wrapping_add(b))
}

/// `lui hi; addiu lo`: the address a pair of instructions builds.
pub const fn la(hi: u32, lo: i32) -> u32 {
    hi.wrapping_add(lo as u32)
}

/// `mult` with the product's low word in the destination: `a * k` as a signed 32-bit product.
pub fn mul32(a: u64, k: u32) -> u64 {
    sx((a as u32 as i32).wrapping_mul(k as i32) as u32)
}

/// `lw base+field`, sign-extended.
pub fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
pub fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// `lw gp+offset`, sign-extended: the value of a gp-relative global.
pub fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = (c.g[GP][0] as u32).wrapping_add(offset as u32);
    c.lw(address)
}

/// The address `gp + offset` (a word the game's global base addresses).
pub fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
pub fn call(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + vtable_field`: the adjusted `this` and the target (table, delta, target read in the
/// order the compiled code reads them).
pub fn vslot(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = rd(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Call the virtual method at byte offset `slot` of `object`'s table (`this = object + delta`,
/// the table pointer at `object + vtable_field`); `args` follow `this` in a1...
pub fn vcall(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32, args: &[u64]) -> R<u64> {
    let (receiver, target) = vslot(c, object, vtable_field, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

/// A virtual call on a UI object/widget/state (the vtable pointer sits at `+8`).
pub fn wcall(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    vcall(c, widget, VTABLE, slot, args)
}

/// Eight bytes at `address` as `ldl`/`ldr` (an unaligned doubleword) read them.
pub fn load64(c: &mut Cpu, address: u32) -> u64 {
    let mut value = 0u64;
    for i in 0..8 {
        value |= c.lbu(address.wrapping_add(i)) << (8 * i);
    }
    value
}

/// Eight bytes at `address` as `sdl`/`sdr` (an unaligned doubleword) write them.
pub fn store64(c: &mut Cpu, address: u32, value: u64) {
    for i in 0..8 {
        c.sb(address.wrapping_add(i), value >> (8 * i));
    }
}

/// `StrHash(name)` then `UIScreen_FindObject(*(owner + SCREEN), hash)`: the screen is read after
/// the hash call, as the old bodies did.
pub fn find_named(c: &mut Cpu, owner: u64, name: u64) -> R<u64> {
    let hash = call(c, STR_HASH, &[name])?;
    let screen = rd(c, owner, SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

/// A leaf that leaves `v0` alone (`jr ra; nop`).
macro_rules! nop_adapter {
    ($adapter:ident) => {
        pub fn $adapter(c: &mut Cpu) {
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
// Shared addresses and layouts (every part may use these; a part defines its own further names
// with the part's prefix).

/// Object layout shared by the UI states, screens and widgets: the vtable pointer, the state's
/// engine/factory (`+0x10`), owner (`+0x20`) and screen (`+0x40`).
pub const VTABLE: u32 = 0x08;
pub const ENGINE: u32 = 0x10;
pub const OWNER: u32 = 0x20;
pub const SCREEN: u32 = 0x40;
/// Widget virtual slot (byte offset into the table behind `+8`): set visible.
pub const SET_VISIBLE: u32 = 0x48;

pub const STR_HASH: u32 = 0x0031_7670;
pub const OPERATOR_DELETE: u32 = 0x0031_7e50;
pub const FIND_OBJECT: u32 = 0x0039_d860;
pub const CREATE_SCREEN: u32 = 0x0039_7cc0;
pub const START_SCREEN: u32 = 0x0039_c870;
pub const SET_STRING_ID: u32 = 0x003a_1000;
pub const SET_STRING: u32 = 0x003a_0c50;
pub const SET_SELECTION: u32 = 0x0039_b960;
pub const SET_TEXT_BUFFER: u32 = 0x003a_0e90;
pub const SET_FLAGS: u32 = 0x003a_1310;
pub const SPRINTF: u32 = 0x0041_7828;
pub const STRLEN: u32 = 0x0041_6810;
pub const UISTATE_CTOR: u32 = 0x0039_e2a0;
pub const UISTATE_CTOR_2: u32 = 0x0039_e318;
pub const UISTATE_DTOR: u32 = 0x0039_e390;
pub const UISTATE_ON_ACTIVATE: u32 = 0x0039_e4c0;
pub const UISTATE_UPDATE: u32 = 0x0039_e510;
pub const NETFE_CTOR: u32 = 0x001a_8500;
pub const NETFE_DTOR: u32 = 0x001a_85d0;
pub const BE_GET_INSTANCE: u32 = 0x0014_dc80;
pub const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// The UI state vtable the states leave behind when their destructor runs.
pub const UISTATE_VTABLE: u32 = la(0x0047_0000, -0x2f30);

// =============================================================================================
// Part 1
/// The vtable `cFEStateOptionsGame`'s constructors leave behind (`D_0046C6F0`).
pub const OPT_GAME_VTABLE: u32 = la(0x0047_0000, -0x3910);
/// The vtable `cFEStateOptionsSaveLoad`'s constructors leave behind (`D_0046C3B0`).
pub const OPT_SAVE_VTABLE: u32 = la(0x0047_0000, -0x3c50);
/// `cFEStateOptionsGame_ctor_2(this, a1, a2, a3)` (0x1ddf48): the UI state base constructor
/// gets `(this, 0, a2, a3)` (`a1` is zeroed by the old body, `a2`/`a3` are the incoming
/// registers), then the options vtable; returns `this` (`move v0, s0`).
pub fn opt_game_ctor_2(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0, a2, a3])?;
    wr(c, this, VTABLE, OPT_GAME_VTABLE as u64);
    Ok(this)
}
pub fn opt_game_ctor_2_a(c: &mut Cpu) {
    adapt(c, opt_game_ctor_2_a_entry)
}

fn opt_game_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(opt_game_ctor_2(c, this, a2, a3)?))
}

/// `cFEStateOptionsGame_dtor(this, a1, a2, a3)` (0x1ddf80): the UI state vtable, then the base
/// destructor with the incoming registers (`a1` is the delete flag); `v0` is what the base
/// destructor leaves.
pub fn opt_game_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    wr(c, this, VTABLE, UISTATE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, a1, a2, a3])?;
    Ok(())
}
pub fn opt_game_dtor_a(c: &mut Cpu) {
    adapt(c, opt_game_dtor_a_entry)
}

fn opt_game_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    opt_game_dtor(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

// `cFEStateOptionsGame_OnDeactivate` (0x1ddfa8): `jr ra; nop` (leaves `v0` alone).
nop_adapter!(opt_game_on_deactivate_a);
/// `cFEStateOptionsSaveLoad_ctor_2(this, a1, a2, a3)` (0x1de0f0): the UI state base constructor
/// gets `(this, 0, a2, a3)` (`a1` is zeroed, `a2`/`a3` are the incoming registers), then the
/// save/load vtable; returns `this`.
pub fn opt_save_ctor_2(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0, a2, a3])?;
    wr(c, this, VTABLE, OPT_SAVE_VTABLE as u64);
    Ok(this)
}
pub fn opt_save_ctor_2_a(c: &mut Cpu) {
    adapt(c, opt_save_ctor_2_a_entry)
}

fn opt_save_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(opt_save_ctor_2(c, this, a2, a3)?))
}

/// `cFEStateOptionsSaveLoad_dtor(this, a1, a2, a3)` (0x1de128): the UI state vtable, then the
/// base destructor with the incoming registers; `v0` is what the base destructor leaves.
pub fn opt_save_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    wr(c, this, VTABLE, UISTATE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, a1, a2, a3])?;
    Ok(())
}
pub fn opt_save_dtor_a(c: &mut Cpu) {
    adapt(c, opt_save_dtor_a_entry)
}

fn opt_save_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    opt_save_dtor(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// UI state base layout: the state id word, and the options states' own fields.
pub const OPT_STATE_ID: u32 = 0x0c;
/// `cFEStateOptionsGame`'s state id.
pub const OPT_GAME_STATE_ID: u64 = 0x1c;
/// `cFEStateOptionsSaveLoad`'s state id.
pub const OPT_SAVE_STATE_ID: u64 = 0x20;
/// The base state's current pad byte (`+0x14`), the focused child byte (`+0x44`) and the save/load
/// state's remembered pad byte (`+0x48`).
pub const OPT_BASE_PAD: u32 = 0x14;
pub const OPT_BASE_FOCUS: u32 = 0x44;
pub const OPT_SAVE_PAD: u32 = 0x48;
/// `cFEStateOptionsGame_ctor(this, a1, a2, a3)` (0x188ee8): the UI state base constructor with
/// the incoming registers, the state id (0x1c) and the options vtable; returns `this`.
pub fn opt_game_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, OPT_STATE_ID, OPT_GAME_STATE_ID);
    wr(c, this, VTABLE, OPT_GAME_VTABLE as u64);
    Ok(this)
}
pub fn opt_game_ctor_a(c: &mut Cpu) {
    adapt(c, opt_game_ctor_a_entry)
}

fn opt_game_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(opt_game_ctor(c, this, a1, a2, a3)?))
}

/// `cFEStateOptionsGame_OnActivate(this, a1, a2, a3)` (0x1895f0): the UI state base method with
/// the incoming registers; `v0` is its result.
pub fn opt_game_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call(c, UISTATE_ON_ACTIVATE, &[this, a1, a2, a3])?;
    Ok(())
}
pub fn opt_game_on_activate_a(c: &mut Cpu) {
    adapt(c, opt_game_on_activate_a_entry)
}

fn opt_game_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    opt_game_on_activate(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// `cFEStateOptionsGame_OnWidgetNotify(this, sender, event)` (0x189958): 0x100 for event 9 (the
/// whole register), else 0x101.
pub fn opt_game_on_widget_notify(_c: &mut Cpu, event: u64) -> u64 {
    if event ^ 9 == 0 { 0x100 } else { 0x101 }
}
pub fn opt_game_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, opt_game_on_widget_notify_a_entry)
}

fn opt_game_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let event = a.d(2);
    Ok(Out::raw(opt_game_on_widget_notify(c, event)))
}

/// `cFEStateOptionsGame_v21(this, a1, a2)` (0x189970): 0 when `a2` is zero (the whole register),
/// else 0x100.
pub fn opt_game_v21(_c: &mut Cpu, a2: u64) -> u64 {
    if a2 == 0 { 0 } else { 0x100 }
}
pub fn opt_game_v21_a(c: &mut Cpu) {
    adapt(c, opt_game_v21_a_entry)
}

fn opt_game_v21_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a2 = a.d(2);
    Ok(Out::raw(opt_game_v21(c, a2)))
}

/// `cFEStateOptionsSaveLoad_ctor(this, a1, a2, a3)` (0x18d240): the UI state base constructor with
/// the incoming registers, the state id (0x20), the save/load vtable and a cleared remembered
/// pad byte at `+0x48`; returns `this`.
pub fn opt_save_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, OPT_STATE_ID, OPT_SAVE_STATE_ID);
    wr(c, this, VTABLE, OPT_SAVE_VTABLE as u64);
    c.sb(at(this, OPT_SAVE_PAD), 0);
    Ok(this)
}
pub fn opt_save_ctor_a(c: &mut Cpu) {
    adapt(c, opt_save_ctor_a_entry)
}

fn opt_save_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(opt_save_ctor(c, this, a1, a2, a3)?))
}

/// The name of the save/load screen (`D_0045E0C0`).
pub const OPT_SAVE_SCREEN_NAME: u32 = la(0x0046_0000, -0x1f40);

/// `cFEStateOptionsSaveLoad_Init(this)` (0x18d280): creates the screen named by the string at
/// 0x45e0c0 on the state's engine (`+0x10`, read before the hash call), stores it at `+0x40` and
/// starts it when there is one. `v0` stays what the last callee left.
pub fn opt_save_init(c: &mut Cpu, this: u64) -> R<()> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[OPT_SAVE_SCREEN_NAME as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    Ok(())
}
pub fn opt_save_init_a(c: &mut Cpu) {
    adapt(c, opt_save_init_a_entry)
}

fn opt_save_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    opt_save_init(c, this)?;
    Ok(Out::VOID)
}

/// `cFEStateOptionsSaveLoad_OnWidgetNotify(this, sender, event)` (0x18d438): events 8 and 9
/// (unsigned, whole register) answer 0x100, every other event 0x101.
pub fn opt_save_on_widget_notify(_c: &mut Cpu, event: u64) -> u64 {
    if !(8..10).contains(&event) {
        0x101
    } else {
        0x100
    }
}
pub fn opt_save_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, opt_save_on_widget_notify_a_entry)
}

fn opt_save_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let event = a.d(2);
    Ok(Out::raw(opt_save_on_widget_notify(c, event)))
}

/// `UIObject_ShowClampAlphaHalf(widget)` (0x194498).
pub const OPT_SHOW_CLAMP_ALPHA_HALF: u32 = 0x0019_4498;

/// `cFEStateOptionsSaveLoad_OnRender(this)` (0x18d3c0): while the global at `gp - 0x1718` is set
/// the two named widgets (strings at 0x45e0f0 and 0x45e100) are shown with a clamped half alpha.
/// `v0` is 0 when the global is clear, else the last callee's result (the last widget lookup
/// when it found none, else its `ShowClampAlphaHalf`).
pub fn opt_save_on_render(c: &mut Cpu, this: u64) -> R<u64> {
    if gpw(c, -0x1718) == 0 {
        return Ok(0);
    }
    let mut last = 0;
    for name in [la(0x0046_0000, -0x1f10), la(0x0046_0000, -0x1f00)] {
        let widget = find_named(c, this, name as u64)?;
        last = widget;
        if widget != 0 {
            last = call(c, OPT_SHOW_CLAMP_ALPHA_HALF, &[widget])?;
        }
    }
    Ok(last)
}
pub fn opt_save_on_render_a(c: &mut Cpu) {
    adapt(c, opt_save_on_render_a_entry)
}

fn opt_save_on_render_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(opt_save_on_render(c, this)?))
}

/// A created widget's name hash (`+0x38`) and the kind word this state derives from it (`+0x18`).
pub const OPT_WIDGET_NAME_HASH: u32 = 0x38;
pub const OPT_WIDGET_KIND: u32 = 0x18;
/// The widget names this state classifies a created widget by, with the kind each stores
/// (the first stores 0 and leaves its hash in `v0`).
pub const OPT_SAVE_WIDGET_KINDS: [(u32, u64); 6] = [
    (la(0x0046_0000, -0x1f30), 0),
    (la(0x0046_0000, -0x1f20), 2),
    (la(0x0046_0000, -0x1f10), 1),
    (la(0x0046_0000, -0x1f00), 3),
    (la(0x004a_0000, 0x1508), 0x300),
    (la(0x004a_0000, 0x1500), 0x200),
];

/// `cFEStateOptionsSaveLoad_OnWidgetCreated(this, widget)` (0x18d2e8): compares the widget's
/// name hash (`+0x38`, reloaded before each hash call) with the hash of each known name and
/// stores the matching kind at `+0x18`. `v0`: the hash of the last name compared (the first
/// name's own hash on its match), or the kind constant of a later match.
pub fn opt_save_on_widget_created(c: &mut Cpu, widget: u64) -> R<u64> {
    let mut last = 0;
    for (k, &(name, kind)) in OPT_SAVE_WIDGET_KINDS.iter().enumerate() {
        let field = rd(c, widget, OPT_WIDGET_NAME_HASH);
        let hash = call(c, STR_HASH, &[name as u64])?;
        last = hash;
        if field == hash {
            wr(c, widget, OPT_WIDGET_KIND, kind);
            if k != 0 {
                last = kind;
            }
            break;
        }
    }
    Ok(last)
}
pub fn opt_save_on_widget_created_a(c: &mut Cpu) {
    adapt(c, opt_save_on_widget_created_a_entry)
}

fn opt_save_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    Ok(Out::raw(opt_save_on_widget_created(c, widget)?))
}

/// The UI engine's state manager sits at `engine + 0x18`.
pub const OPT_MGR: u32 = 0x18;
/// `UIStateMgr_SwitchState(manager, state)` (0x39f400).
pub const OPT_MGR_SWITCH_STATE: u32 = 0x0039_f400;
/// `UIStateMgr_PushPopup(manager, popup)` (0x39f290).
pub const OPT_MGR_PUSH_POPUP: u32 = 0x0039_f290;
/// `UIStateMgr_` (0x39f190): the first `count` nodes of the manager are re-flagged.
pub const OPT_MGR_FLAG_FIRST: u32 = 0x0039_f190;

/// Asks the engine's owner (`**(this + 0x10)`, its table behind `+4`, method at byte offset
/// `slot`) for a state, `(owner, this, flags)` with the owner repeated in `a3`, and switches the
/// manager (`engine + 0x18`, the engine read again) to it when there is one. Returns what the
/// old body leaves in `v0`: the answer (zero) or the switch result.
pub fn opt_save_request_state(c: &mut Cpu, this: u64, slot: u32, flags: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let owner = rd(c, engine, 0);
    let state = vcall(c, owner, 4, slot, &[this, flags, owner])?;
    if state == 0 {
        return Ok(state);
    }
    let engine = rd(c, this, ENGINE);
    call(
        c,
        OPT_MGR_SWITCH_STATE,
        &[addi(engine, OPT_MGR as i32), state],
    )
}
/// `cFEStateOptionsSaveLoad_OnChildEvent(this, widget, event)` (0x18d460): event 0xf / 0x10
/// store 1 / 0 in the widget's kind word and flag the manager's first node; event 0x16 (with a
/// nonzero kind) reloads the two rider previews, asks the owner for the next state and plays the
/// `TransitionOut` frame; other events only leave a constant in `v0`.
pub fn opt_save_on_child_event(c: &mut Cpu, this: u64, widget: u64, event: u64) -> R<u64> {
    if event == 0x10 || event == 0xf {
        wr(c, widget, OPT_WIDGET_KIND, (event == 0xf) as u64);
        let engine = rd(c, this, ENGINE);
        return call(c, OPT_MGR_FLAG_FIRST, &[addi(engine, OPT_MGR as i32), 1]);
    }
    if event == 0x16 {
        return opt_save_child_confirm(c, this, widget);
    }
    Ok(if event < 0x11 { 0xf } else { 0x16 })
}
pub fn opt_save_on_child_event_a(c: &mut Cpu) {
    adapt(c, opt_save_on_child_event_a_entry)
}

fn opt_save_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(opt_save_on_child_event(c, this, widget, event)?))
}

/// `cBE_getInterface(be, 1)` and its trailer, `func_00147138`, `BE_ResetPlayerProfile`,
/// `cFERiderManager_getHuman1`, `cFERider_purge` and `cFERider_init`, `cUIScreen_getFrameByLabel`.
pub const OPT_BE_SET_TEXT: u32 = 0x0014_7138;
pub const OPT_BE_RESET_PLAYER_PROFILE: u32 = 0x0014_de28;
pub const OPT_RIDER_AT: u32 = 0x001a_0548;
pub const OPT_RIDER_PURGE: u32 = 0x0019_eba0;
pub const OPT_RIDER_INIT: u32 = 0x0019_e960;
pub const OPT_SCREEN_FRAME: u32 = 0x0039_c778;

/// The event 0x16 body: nothing for a zero kind (`v0 = -1`), else the profile slot (the focused
/// child byte at `+0x44`, negative counted as 0), the rider previews, the owner's state request
/// and the `TransitionOut` frame.
fn opt_save_child_confirm(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    if rd(c, widget, OPT_WIDGET_KIND) == 0 {
        return Ok(u64::MAX);
    }
    let focus = c.lb(at(this, OPT_BASE_FOCUS));
    let slot = if (focus as i64) > -1 { focus } else { 0 };
    opt_save_profile_slot(c, slot)?;
    opt_save_reload_previews(c)?;
    let pad = c.lb(at(this, OPT_SAVE_PAD));
    opt_save_request_state(c, this, 0x20, sx(1u32 << (pad as u32 & 31)) | 0x100)?;
    opt_save_transition_out(c, this)
}

/// The backend interface 1 gets the profile slot's text and a commit call (its table behind
/// `+0xc`, method at byte offset 8), then the library resets that player profile.
fn opt_save_profile_slot(c: &mut Cpu, slot: u64) -> R<()> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 1])?;
    call(
        c,
        OPT_BE_SET_TEXT,
        &[interface, slot, la(0x004a_0000, 0x1408) as u64],
    )?;
    vcall(c, interface, 0xc, 8, &[])?;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, OPT_BE_RESET_PLAYER_PROFILE, &[library, slot])?;
    Ok(())
}

/// Both rider previews (`app + 0x7c` plus 0xb0, the global read again for each) are purged and
/// re-initialised: (index 0, 4) and (index 1, 0).
fn opt_save_reload_previews(c: &mut Cpu) -> R<()> {
    for (index, mode) in [(0u64, 4u64), (1, 0)] {
        let app = gpw(c, -0x848);
        let riders = addi(rd(c, app, 0x7c), 0xb0);
        let preview = call(c, OPT_RIDER_AT, &[riders, index])?;
        call(c, OPT_RIDER_PURGE, &[preview])?;
        call(c, OPT_RIDER_INIT, &[preview, index, mode, 0])?;
    }
    Ok(())
}

/// Plays the screen's `TransitionOut` frame (`D_0045DC60`) unless the frame lookup answers
/// 0xffff (then `v0 = 0xffff`).
fn opt_save_transition_out(c: &mut Cpu, this: u64) -> R<u64> {
    let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x23a0) as u64])?;
    let screen = rd(c, this, SCREEN);
    let frame = call(c, OPT_SCREEN_FRAME, &[screen, hash])?;
    if frame == 0xffff {
        return Ok(0xffff);
    }
    let screen = rd(c, this, SCREEN);
    call(c, START_SCREEN, &[screen, frame & 0xffff, 1])
}
/// `cFEPopupConfirm_ctor` (0x1d99c8, nine arguments: the ninth is the caller's stack word at
/// `sp + 0`).
pub const OPT_CONFIRM_CTOR: u32 = 0x001d_99c8;

/// `cFEStateOptionsSaveLoad_OnWidgetAction(this, sender, action)` (0x18d648): nothing for a null
/// sender (`v0` stays what the caller left: `None`). Action 5 stores kind 3 in the sender and,
/// when its old kind was 3, opens the "create new file" confirmation popup; otherwise asks the
/// owner for a state (flags: the old kind, with the current pad's bit added from kind 4 up).
/// Action 6 asks the owner (method at offset 0x28) with the sender's kind. Other actions leave
/// `v0 = 6`.
pub fn opt_save_on_widget_action(
    c: &mut Cpu,
    this: u64,
    sender: u64,
    action: u64,
) -> R<Option<u64>> {
    if sender == 0 {
        return Ok(None);
    }
    match action {
        5 => {
            let kind = rd(c, sender, OPT_WIDGET_KIND);
            wr(c, sender, OPT_WIDGET_KIND, 3);
            if kind == 3 {
                return opt_save_open_confirm(c, this).map(Some);
            }
            let mut flags = kind;
            if kind >= 4 {
                let pad = c.lb(at(this, OPT_BASE_PAD));
                flags |= sx(1u32 << (pad as u32 & 31));
            }
            opt_save_request_state(c, this, 0x20, flags).map(Some)
        }
        6 => {
            let kind = rd(c, sender, OPT_WIDGET_KIND);
            opt_save_request_state(c, this, 0x28, kind).map(Some)
        }
        _ => Ok(Some(6)),
    }
}

/// The adapter leaves `v0` alone when the typed body answers `None` (null sender).
pub fn opt_save_on_widget_action_a(c: &mut Cpu) {
    adapt(c, opt_save_on_widget_action_a_entry)
}

fn opt_save_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let sender = a.d(1);
    let action = a.d(2);
    Ok(opt_save_on_widget_action(c, this, sender, action)?.map_or(Out::VOID, Out::raw))
}

/// Action 5 with kind 3: remembers the current pad (`+0x14` to `+0x48`), looks the prompt text
/// (`T_HELPCreateNewFilePrompt`) up in the application's text manager (`app + 0x8c`, table
/// behind `+4`, method 0x20: the table and delta are read before the hash call, the method word
/// after it), builds a `cFEPopupConfirm` (name `cFEPopupConfirm`, 0xbfc bytes, nine-argument
/// constructor with the ninth word on the stack) and pushes it onto the manager.
fn opt_save_open_confirm(c: &mut Cpu, this: u64) -> R<u64> {
    let pad = c.lbu(at(this, OPT_BASE_PAD));
    c.sb(at(this, OPT_SAVE_PAD), pad);
    let app = gpw(c, -0x848);
    let texts = rd(c, app, 0x8c);
    let table = rd(c, texts, 4);
    let delta = c.lh(at(table, 0x20));
    let receiver = add32(texts, delta as u32);
    let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x1ef0) as u64])?;
    let lookup = rd(c, table, 0x24) as u32;
    let text = call(c, lookup, &[receiver, hash])?;
    let memory = call(
        c,
        OPT_ALLOC_NAMED,
        &[0xbfc, la(0x0046_0000, -0x1ed0) as u64, 0x100, 0],
    )?;
    let engine = rd(c, this, ENGINE);
    let popup = lend(c, 0x10, |c, outgoing| -> R<_> {
        c.sw(outgoing, 0);
        call(
            c,
            OPT_CONFIRM_CTOR,
            &[memory, engine, this, text, 0, 0, 0, 0],
        )
    })?;
    wcall(c, popup, 0xc8, &[1])?;
    wr(c, popup, 0x18, 0);
    let engine = rd(c, this, ENGINE);
    call(
        c,
        OPT_MGR_PUSH_POPUP,
        &[addi(engine, OPT_MGR as i32), popup],
    )
}
/// `cMemMan_alloc(size, name, align, flags)` (0x317d70).
pub const OPT_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `D_00535610`, the game options: word 0 holds the mode (bits 22..24), the HUD flag (bit 19) and the
/// `f20` field (bits 20..21); bytes 5 and 6 are the two audio levels.
pub const OPT_OPTIONS: u32 = la(0x0053_0000, 0x5610);
/// The three option rows' signed index bytes in the state (`+0x48`, `+0x49`, `+0x4a`).
pub const OPT_ITEM0: u32 = 0x48;
/// `D_00440FD8`: the list box names by item index (words).
pub const OPT_ITEM_LISTS: u32 = la(0x0044_0000, 0xfd8);
/// `cUIListBox_setSelectedValue(list, value)` (0x39a7a8) and `cUIListBox_getSelectedValue(list)`
/// (0x39a738).
pub const OPT_LIST_SELECT: u32 = 0x0039_a7a8;
pub const OPT_LIST_VALUE: u32 = 0x0039_a738;
/// `func_00228c08(app)`, the active-player getter (0x28b180) and its setter (0x29ed90).
pub const OPT_APP_REFRESH: u32 = 0x0022_8c08;
pub const OPT_ACTIVE_PLAYER: u32 = 0x0028_b180;
pub const OPT_PLAYER_SET: u32 = 0x0029_ed90;
/// The word at `gp - 0x1c20` the options screens set when they changed something.
pub const OPT_DIRTY: i32 = -0x1c20;

/// The low byte, sign-extended (`(char) value`).
pub fn opt_char(value: u64) -> u64 {
    sx(value as u8 as i8 as i32 as u32)
}

/// The screen's refresh method: the object at `screen + 0x40`, its table behind its `+8` (the
/// word `screen + 0x48`), method at byte offset 0x80.
pub fn opt_game_refresh(c: &mut Cpu, this: u64) -> R<u64> {
    let screen = rd(c, this, SCREEN);
    wcall(c, addi(screen, 0x40), 0x80, &[])
}

/// The widget named by `D_00440FD8[item]` in the state's screen.
pub fn opt_game_item_widget(c: &mut Cpu, this: u64, item: u64) -> R<u64> {
    let name = c.lw(OPT_ITEM_LISTS.wrapping_add((item as u32) << 2));
    find_named(c, this, name)
}

/// Writes the two audio levels (options bytes 6 and 5, as signed chars) into the audio manager
/// (`*(gp - 0x854)`, table behind `+0x10d8`, method at offset 0x60).
pub fn opt_game_set_volumes(c: &mut Cpu) -> R<u64> {
    let manager = gpw(c, -0x854);
    let (receiver, target) = vslot(c, manager, 0x10d8, 0x60);
    let first = c.lb(OPT_OPTIONS + 6);
    let second = c.lb(OPT_OPTIONS + 5);
    call(c, target, &[receiver, first, second])
}

/// Builds a sub-state (`cMemMan_alloc`, the UI state constructor with the engine and this state as
/// owner, vtable, own fields) and pushes it onto the engine's manager.
pub fn opt_game_push_substate(
    c: &mut Cpu,
    this: u64,
    size: u64,
    name: u32,
    vtable: u32,
    init: fn(&mut Cpu, u64),
) -> R<u64> {
    let object = call(c, OPT_ALLOC_NAMED, &[size, name as u64, 0x100, 0])?;
    let engine = rd(c, this, ENGINE);
    call(c, UISTATE_CTOR_2, &[object, engine, this])?;
    let engine = rd(c, this, ENGINE);
    wr(c, object, VTABLE, vtable as u64);
    init(c, object);
    call(
        c,
        OPT_MGR_PUSH_POPUP,
        &[addi(engine, OPT_MGR as i32), object],
    )
}
/// `cFEStateOptionsGame_OnWidgetAction(this, widget, action)` (0x189980): after the backend
/// interface lookups (kind 4), action 7 pushes the "option reset" sub-state, action 5 the
/// screen-position or video-calibration one (by the widget's name hash), action 6 applies the
/// options and asks the owner for the next state, action 9 stores the option row the widget
/// belongs to. A null widget leaves `v0` alone (`None`); other actions leave 5 or 9.
pub fn opt_game_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 4])?;
    let result = match action {
        6 => opt_game_apply_options(c, this, widget, interface)?,
        5 => opt_game_action_five(c, this, widget)?,
        7 => opt_game_push_substate(
            c,
            this,
            0x4c,
            la(0x0046_0000, -0x2298),
            la(0x0047_0000, -0x4c30),
            |c, object| c.sb(at(object, 0x48), 0),
        )?,
        9 => opt_game_item_action(c, this, widget)?,
        _ if action >= 7 => 9,
        _ => 5,
    };
    Ok(Some(result))
}

/// The adapter leaves `v0` alone when the typed body answers `None` (null widget).
pub fn opt_game_on_widget_action_a(c: &mut Cpu) {
    adapt(c, opt_game_on_widget_action_a_entry)
}

fn opt_game_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(opt_game_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

/// Action 5: the widget's name hash (`+0x38`, read before each hash call) picks the sub-state:
/// "6" the screen-position popup (0x54 bytes, vtable 0x46b230), "7" the video calibration popup
/// (0x4c bytes, vtable 0x46b300, state id 0x1b); neither leaves the last hash in `v0`.
fn opt_game_action_five(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let field = rd(c, widget, OPT_WIDGET_NAME_HASH);
    let hash = call(c, STR_HASH, &[la(0x004a_0000, 0x1520) as u64])?;
    if field == hash {
        return opt_game_push_substate(
            c,
            this,
            0x54,
            la(0x0046_0000, -0x2078),
            la(0x0047_0000, -0x4dd0),
            |c, object| {
                wr(c, object, 0x4c, 0);
                wr(c, object, 0x48, 0);
                c.sb(at(object, 0x50), 0);
            },
        );
    }
    let field = rd(c, widget, OPT_WIDGET_NAME_HASH);
    let hash = call(c, STR_HASH, &[la(0x004a_0000, 0x1528) as u64])?;
    if field != hash {
        return Ok(hash);
    }
    opt_game_push_substate(
        c,
        this,
        0x4c,
        la(0x0046_0000, -0x2060),
        la(0x0047_0000, -0x4d00),
        |c, object| wr(c, object, OPT_STATE_ID, 0x1b),
    )
}

/// Action 6: the backend interface commits (its table behind `+0xc`, method at offset 8), the
/// application refreshes, the locale/text manager (`app + 0x8c`, method 0x18) gets the options
/// mode, the screen refreshes and the owner is asked for a state (method 0x28 with the widget's
/// kind).
fn opt_game_apply_options(c: &mut Cpu, this: u64, widget: u64, interface: u64) -> R<u64> {
    vcall(c, interface, 0xc, 8, &[])?;
    let app = gpw(c, -0x848);
    call(c, OPT_APP_REFRESH, &[app])?;
    let app = gpw(c, -0x848);
    let word = c.lw(OPT_OPTIONS) as u32;
    let texts = rd(c, app, 0x8c);
    vcall(c, texts, 4, 0x18, &[((word >> 22) & 7) as u64])?;
    opt_game_refresh(c, this)?;
    let kind = rd(c, widget, OPT_WIDGET_KIND);
    opt_save_request_state(c, this, 0x28, kind)
}

/// Action 9: is the widget (by its name hash) the list box of option row `row`? The row's
/// signed index byte is read first (negative: no), then the widget's hash and the row's name word,
/// then the hash call.
fn opt_game_item_hit(c: &mut Cpu, this: u64, widget: u64, row: u32) -> R<bool> {
    let item = c.lb(at(this, OPT_ITEM0 + row));
    if (item as i64) < 0 {
        return Ok(false);
    }
    let field = rd(c, widget, OPT_WIDGET_NAME_HASH);
    let name = c.lw(OPT_ITEM_LISTS.wrapping_add((item as u32) << 2));
    let hash = call(c, STR_HASH, &[name])?;
    Ok(field == hash)
}

/// Action 9: the three option rows (mode, HUD flag, `f20`); then the application refresh and the
/// options-changed word. Returns 1.
fn opt_game_item_action(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    if opt_game_item_hit(c, this, widget, 0)? {
        let value = call(c, OPT_LIST_VALUE, &[widget])?;
        let word = c.lw(OPT_OPTIONS) as u32;
        c.sw(
            OPT_OPTIONS,
            ((word & 0xfe3f_ffff) | ((value as u32 & 7) << 22)) as u64,
        );
        let app = gpw(c, -0x848);
        let texts = rd(c, app, 0x8c);
        let table = rd(c, texts, 4);
        let delta = c.lh(at(table, 0x18));
        let receiver = add32(texts, delta as u32);
        let value = call(c, OPT_LIST_VALUE, &[widget])?;
        let target = rd(c, table, 0x1c) as u32;
        call(c, target, &[receiver, opt_char(value)])?;
        opt_game_refresh(c, this)?;
        let player = call(c, OPT_ACTIVE_PLAYER, &[])?;
        call(c, OPT_PLAYER_SET, &[player, 1])?;
    }
    if opt_game_item_hit(c, this, widget, 1)? {
        let on = c.lbu(at(widget, 0x319)) != 0;
        let word = c.lw(OPT_OPTIONS) as u32;
        c.sw(
            OPT_OPTIONS,
            ((word & 0xfff7_ffff) | ((on as u32) << 19)) as u64,
        );
    }
    if opt_game_item_hit(c, this, widget, 2)? {
        let byte = c.lbu(at(widget, 0x319)) as u32;
        let word = c.lw(OPT_OPTIONS) as u32;
        c.sw(
            OPT_OPTIONS,
            ((word & 0xffcf_ffff) | ((byte & 3) << 20)) as u64,
        );
    }
    let app = gpw(c, -0x848);
    call(c, OPT_APP_REFRESH, &[app])?;
    let dirty = gp_at(c, OPT_DIRTY);
    c.sw(dirty, 1);
    Ok(1)
}
/// `cBE interface option reset` (0x14f4f8) and `cFEStateOptionsGame_RefreshListBoxes` (0x189d60,
/// kept a call by address while its old body stays installed).
pub const OPT_BE_RESET_OPTIONS: u32 = 0x0014_f4f8;
pub const OPT_REFRESH_LIST_BOXES: u32 = 0x0018_9d60;

/// `cFEStateOptionsGame_OnChildEvent(this, popup, event)` (0x189610): the backend interface
/// (kind 4) is fetched for every event; event 0x16 (a popup closed) decides by the popup's id word
/// (`+0xc`) what the answer applies: the options reset (id hash of `111resetopts`), the screen
/// position (`24screen_position`) or the video calibration (id 0x1b); the interface commits at the
/// end. Every other event answers 0x16.
pub fn opt_game_on_child_event(c: &mut Cpu, this: u64, popup: u64, event: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 4])?;
    if event != 0x16 {
        return Ok(0x16);
    }
    let id = rd(c, popup, OPT_STATE_ID);
    let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x22e0) as u64])?;
    if id == hash {
        if opt_popup_choice(c, popup, 2)? != 0 {
            opt_game_reset_options(c, this, interface)?;
            let player = call(c, OPT_ACTIVE_PLAYER, &[])?;
            call(c, OPT_PLAYER_SET, &[player, 1])?;
        }
    } else {
        let id = rd(c, popup, OPT_STATE_ID);
        let hash = call(c, STR_HASH, &[la(0x0046_0000, -0x2228) as u64])?;
        if id == hash {
            opt_game_screen_position(c, popup)?;
        } else {
            let id = rd(c, popup, OPT_STATE_ID);
            if id == 0x1b && opt_popup_choice(c, popup, 2)? != 0 {
                opt_game_reset_options(c, this, interface)?;
            }
        }
    }
    vcall(c, interface, 0xc, 8, &[])
}
pub fn opt_game_on_child_event_a(c: &mut Cpu) {
    adapt(c, opt_game_on_child_event_a_entry)
}

fn opt_game_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(opt_game_on_child_event(c, this, popup, event)?))
}

/// The popup's choice getter (table behind `+8`, method at offset 0xb8) for choice `index`.
fn opt_popup_choice(c: &mut Cpu, popup: u64, index: u64) -> R<u64> {
    wcall(c, popup, 0xb8, &[index])
}

/// The options reset: the backend resets its options, the options-changed word is set and the
/// list boxes are refreshed.
fn opt_game_reset_options(c: &mut Cpu, this: u64, interface: u64) -> R<()> {
    call(c, OPT_BE_RESET_OPTIONS, &[interface])?;
    let dirty = gp_at(c, OPT_DIRTY);
    c.sw(dirty, 1);
    call(c, OPT_REFRESH_LIST_BOXES, &[this])?;
    Ok(())
}

/// The screen-position popup closed: with the popup's third choice set the two audio levels the
/// popup chose (choices 0 and 1) go into the options bytes 6 and 5, otherwise the current levels
/// are written back to the audio manager. (The old body copied the 0x288-byte options struct
/// twice to its stack to read those two bytes: they are read from the struct in place.)
fn opt_game_screen_position(c: &mut Cpu, popup: u64) -> R<()> {
    if opt_popup_choice(c, popup, 2)? != 0 {
        let first = opt_popup_choice(c, popup, 0)?;
        let second = opt_popup_choice(c, popup, 1)?;
        let dirty = gp_at(c, OPT_DIRTY);
        c.sw(dirty, 1);
        c.sb(OPT_OPTIONS + 5, second);
        c.sb(OPT_OPTIONS + 6, first);
    } else {
        opt_game_set_volumes(c)?;
    }
    Ok(())
}
/// `cFEStateOptionsGame_RefreshListBoxes(this)` (0x189d60): after the backend interface lookup
/// (kind 4, result unused), the three option rows' list boxes (by the row bytes at `+0x48..+0x4a`,
/// read after the previous row's calls) show the current options: row 0 the mode (and tells the text
/// manager the list's value, then refreshes the screen), row 1 the HUD flag, row 2 `f20`; the audio
/// manager gets the two audio levels and the application refreshes. `v0` is the application
/// refresh's result. (The old body copied the 0x288-byte options struct onto its frame before each
/// field read; the fields are read in place at the same points.)
pub fn opt_game_refresh_list_boxes(c: &mut Cpu, this: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 4])?;
    let item = c.lb(at(this, OPT_ITEM0));
    if (item as i64) >= 0 {
        let list = opt_game_item_widget(c, this, item)?;
        if list != 0 {
            let word = c.lw(OPT_OPTIONS) as u32;
            call(c, OPT_LIST_SELECT, &[list, ((word >> 22) & 7) as u64])?;
            let app = gpw(c, -0x848);
            let texts = rd(c, app, 0x8c);
            let table = rd(c, texts, 4);
            let delta = c.lh(at(table, 0x18));
            let receiver = add32(texts, delta as u32);
            let value = call(c, OPT_LIST_VALUE, &[list])?;
            let target = rd(c, table, 0x1c) as u32;
            call(c, target, &[receiver, opt_char(value)])?;
            opt_game_refresh(c, this)?;
        }
    }
    for (row, shift, mask) in [(1u32, 19u32, 1u32), (2, 20, 3)] {
        let item = c.lb(at(this, OPT_ITEM0 + row));
        if (item as i64) >= 0 {
            let list = opt_game_item_widget(c, this, item)?;
            if list != 0 {
                let word = c.lw(OPT_OPTIONS) as u32;
                call(c, OPT_LIST_SELECT, &[list, ((word >> shift) & mask) as u64])?;
            }
        }
    }
    opt_game_set_volumes(c)?;
    let app = gpw(c, -0x848);
    call(c, OPT_APP_REFRESH, &[app])
}
pub fn opt_game_refresh_list_boxes_a(c: &mut Cpu) {
    adapt(c, opt_game_refresh_list_boxes_a_entry)
}

fn opt_game_refresh_list_boxes_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(opt_game_refresh_list_boxes(c, this)?))
}

/// The options screen's name (`D_0045DED0`, "19game_opt").
pub const OPT_GAME_SCREEN_NAME: u32 = la(0x0046_0000, -0x2130);
/// `D_00440FB8` / `D_00440FF8`: the label and hint text widget names by row; the words at
/// `0x440fc8..` and `0x440fe8..` are the text ids put into them; `0x440000` is what `v0` holds
/// after an exit that skipped the last hash.
pub const OPT_ITEM_LABELS: u32 = la(0x0044_0000, 0xfb8);
pub const OPT_ITEM_HINTS: u32 = la(0x0044_0000, 0xff8);
pub const OPT_TABLES: u32 = 0x0044_0000;
/// `cUIListBox_addItemStrId(list, textId, index)` (0x39a568) and `cUIListBox_findIndexByValue(list,
/// value, &index)` (0x39a768: writes the byte through its third argument when it returns 1).
pub const OPT_LIST_ADD_ENTRY: u32 = 0x0039_a568;

/// What `Init` puts into one option row's widgets: the list box entries (text id string, entry
/// index) and the two text widgets' text id words.
pub struct OptRowInit {
    pub entries: &'static [(u32, u64)],
    pub label_text: u32,
    pub hint_text: u32,
}

pub static OPT_ROW_INIT: [OptRowInit; 3] = [
    OptRowInit {
        entries: &[
            (la(0x0046_0000, -0x2120), 0),
            (la(0x0046_0000, -0x2110), 1),
            (la(0x0046_0000, -0x2100), 2),
            (la(0x0046_0000, -0x20f0), 3),
        ],
        label_text: la(0x0044_0000, 0xfc8),
        hint_text: la(0x0044_0000, 0xfe8),
    },
    OptRowInit {
        entries: &[(la(0x0046_0000, -0x20e0), 0), (la(0x0046_0000, -0x20d0), 0)],
        label_text: la(0x0044_0000, 0xfcc),
        hint_text: la(0x0044_0000, 0xfec),
    },
    OptRowInit {
        entries: &[
            (la(0x0046_0000, -0x20c0), 0),
            (la(0x0046_0000, -0x20b0), 0),
            (la(0x0046_0000, -0x2098), 0),
        ],
        label_text: la(0x0044_0000, 0xfd0),
        hint_text: la(0x0044_0000, 0xff0),
    },
];

/// `cFEStateOptionsGame_Init(this)` (0x188f28): creates and starts the `19game_opt` screen, looks
/// the backend interface (kind 4) up, resets the row bytes (row 0 off, rows 1 and 2 on rows 1 and
/// 2), hides the first widget and shows the second, selects entry 1 of the menu and fills the
/// three option rows' widgets. `v0`: the last row's last text result (or 0x440000).
pub fn opt_game_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[OPT_GAME_SCREEN_NAME as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 4])?;
    c.sb(at(this, OPT_ITEM0), 0xff);
    c.sb(at(this, OPT_ITEM0 + 2), 2);
    c.sb(at(this, OPT_ITEM0 + 1), 1);
    let list = find_named(c, this, la(0x004a_0000, 0x14f8) as u64)?;
    find_named(c, this, la(0x004a_0000, 0x1500) as u64)?;
    wcall(c, list, 0x48, &[0])?;
    wcall(c, list, 0x40, &[1])?;
    let menu = find_named(c, this, la(0x004a_0000, 0x1398) as u64)?;
    if menu != 0 {
        call(c, SET_SELECTION, &[menu, 1])?;
    }
    opt_game_init_row(c, this, 0)?;
    opt_game_init_row(c, this, 1)?;
    opt_game_init_row(c, this, 2)
}
pub fn opt_game_init_a(c: &mut Cpu) {
    adapt(c, opt_game_init_a_entry)
}

fn opt_game_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(opt_game_init(c, this)?))
}

/// One option row (negative row byte: nothing, `v0 = 0x440000`): its list box (by the name word of
/// `D_00440FD8[row byte]`) gets the entries and shows the current option value; then the label and
/// hint text widgets get their text ids. Returns what the last text step leaves in `v0`.
fn opt_game_init_row(c: &mut Cpu, this: u64, row: usize) -> R<u64> {
    let init = &OPT_ROW_INIT[row];
    let item = c.lb(at(this, OPT_ITEM0 + row as u32));
    if (item as i64) < 0 {
        return Ok(OPT_TABLES as u64);
    }
    let list = opt_game_item_widget(c, this, item)?;
    if list != 0 {
        for &(name, index) in init.entries {
            let text = call(c, STR_HASH, &[name as u64])?;
            call(c, OPT_LIST_ADD_ENTRY, &[list, text, index])?;
        }
        let word = c.lw(OPT_OPTIONS) as u32;
        match row {
            0 => opt_game_select_mode(c, list, ((word >> 22) & 7) as u64)?,
            1 => {
                call(c, OPT_LIST_SELECT, &[list, ((word >> 19) & 1) as u64])?;
            }
            _ => {
                call(c, OPT_LIST_SELECT, &[list, ((word >> 20) & 3) as u64])?;
            }
        }
    }
    opt_game_row_text(c, this, row as u32, OPT_ITEM_LABELS, init.label_text)?;
    opt_game_row_text(c, this, row as u32, OPT_ITEM_HINTS, init.hint_text)
}

/// Row 0: looks the mode up in the list box and selects the found entry. The lookup is the owned
/// result core of `UIListBox_FindItemByValue` (the old body stored the index byte through a
/// pointer and left it unwritten when nothing matched, and this body read it only on a match).
fn opt_game_select_mode(c: &mut Cpu, list: u64, mode: u64) -> R<()> {
    if let Some(index) =
        ssx3_game_ui::uilistbox::ui_list_box_find_item_by_value_value(c, list, mode)
    {
        call(c, OPT_LIST_SELECT, &[list, index & 0xff])?;
    }
    Ok(())
}

/// A text widget of row `row` (name word at `table[row byte]`, the row byte read again): when it
/// exists its text id is set from the word at `text`. `v0`: the set call's result, or 0x440000.
fn opt_game_row_text(c: &mut Cpu, this: u64, row: u32, table: u32, text: u32) -> R<u64> {
    let item = c.lb(at(this, OPT_ITEM0 + row));
    let name = c.lw(table.wrapping_add((item as u32) << 2));
    let widget = find_named(c, this, name)?;
    if widget == 0 {
        return Ok(OPT_TABLES as u64);
    }
    let text_name = c.lw(text);
    let id = call(c, STR_HASH, &[text_name])?;
    call(c, SET_STRING_ID, &[widget, id])
}

// =============================================================================================
// Part 2
// The BoltFile cache (`cFEBoltFileManager`, `ssx3_game_base::bolt_file`): ten banks of 256
// `tBoltFile` slots of 0x120 bytes (`BoltSlot`, one typed object per slot; the file name at `+4`
// stays guest bytes that `strcmp`/`strcpy`/`strcasecmp` and the loader use by pointer), then the
// totals (`BoltTotals` at `+0xb4000`: the bytes held, the number of load threads and one
// next-stamp counter per bank). `BoltFile_CacheInit` adopts them; every access goes through the
// address-keyed helpers (typed when live, else the guest words). The singleton's address is the
// gp-relative word `gp - 0x1784`, the file index manager's `gp - 0x1788`.

/// The totals' words the fixtures write: the bytes held, the load threads, the stamp counters.
#[cfg(test)]
pub const BOLT_USED: u32 = 0xb_4000;
#[cfg(test)]
pub const BOLT_THREADS: u32 = 0xb_4004;
#[cfg(test)]
pub const BOLT_STAMPS: u32 = 0xb_4008;
/// The most bytes the cache holds before it evicts (`9999999`).
pub const BOLT_LIMIT: i32 = 9_999_999;
/// The slot words the fixtures write (`tBoltFile`): `flags`, `fileName`, `dataPtr`,
/// `asyncFileHandle`, `async`, `fileType`, `refCount`, `fileSize`, `stamp`.
#[cfg(test)]
pub const BOLT_STATE: u32 = 0x000;
#[cfg(test)]
pub const BOLT_NAME: u32 = 0x004;
#[cfg(test)]
pub const BOLT_DATA: u32 = 0x104;
#[cfg(test)]
pub const BOLT_HANDLE: u32 = 0x108;
#[cfg(test)]
pub const BOLT_ASYNC: u32 = 0x10c;
#[cfg(test)]
pub const BOLT_TYPE: u32 = 0x110;
#[cfg(test)]
pub const BOLT_REFS: u32 = 0x114;
#[cfg(test)]
pub const BOLT_SIZE: u32 = 0x118;
#[cfg(test)]
pub const BOLT_STAMP: u32 = 0x11c;
/// Slot states (`flags`): 0 idle, 1 loaded, 2 loading, 3 queued.
pub const BOLT_STATE_LOADED: i32 = 1;
pub const BOLT_STATE_LOADING: i32 = 2;
pub const BOLT_STATE_QUEUED: i32 = 3;
/// File types the prioritising and the comparators look at.
pub const BOLT_KIND_MODEL: u32 = 8;
pub const BOLT_KIND_TEXTURE: u32 = 0xb;
pub const BOLT_CACHE_GLOBAL: i32 = -0x1784;
pub const BOLT_INDEX_GLOBAL: i32 = -0x1788;
/// The functions of the cache (called by address until the old bodies are gone).
pub const BOLT_CACHE_INIT: u32 = 0x0019_ce68;
pub const BOLT_CACHE_SHUTDOWN: u32 = 0x0019_cf40;
pub const BOLT_UNPACK_SLOT: u32 = 0x0019_d000;
pub const BOLT_FREE_SLOT: u32 = 0x0019_d4b8;
pub const BOLT_FIND_FREE_SLOT: u32 = 0x0019_d3b0;
pub const BOLT_FIND_SLOT_BY_NAME: u32 = 0x0019_d428;
pub const BOLT_ENSURE_BUDGET: u32 = 0x0019_d578;
pub const BOLT_EVICT_BYTES: u32 = 0x0019_d738;
pub const BOLT_LOAD_SLOT: u32 = 0x0019_d8b8;
pub const BOLT_COMPARE_MODEL_SLOTS: u32 = 0x0019_dd10;
pub const BOLT_COMPARE_TEXTURE_SLOTS: u32 = 0x0019_de18;
pub const BOLT_INDEX_CTOR: u32 = 0x0019_cb38;
pub const BOLT_INDEX_RESET: u32 = 0x0019_cb60;
/// Library callees: `ASYNCFILE_getstatus`, `ASYNCFILE_release`, `unpacksizez`, `unpack`,
/// `cMemMan_alloc`, `operator_new(size, name, flags, 0)`, `EA_MemFree`, `MUTEX_lock/unlock`,
/// `strcmp`, `strcpy`, `strcasecmp`, `qsort`.
pub const BOLT_ASYNC_STATUS: u32 = 0x003d_f980;
pub const BOLT_ASYNC_RELEASE: u32 = 0x003d_f9d8;
pub const BOLT_UNPACK_SIZE: u32 = 0x003b_4818;
pub const BOLT_UNPACK: u32 = 0x003b_47f8;
pub const BOLT_NEW_OBJECT: u32 = 0x0031_7d70;
pub const BOLT_ALLOC: u32 = 0x0031_7e30;
pub const BOLT_FREE: u32 = 0x0031_7e98;
pub const BOLT_LOCK: u32 = 0x003e_5700;
pub const BOLT_UNLOCK: u32 = 0x003e_5760;
pub const BOLT_STRCMP: u32 = 0x0041_65a8;
pub const BOLT_STRCPY: u32 = 0x0041_66f4;
pub const BOLT_STRCASECMP: u32 = 0x0041_aa88;
pub const BOLT_QSORT: u32 = 0x0041_8ef8;

/// The address of slot `index` of bank `bank` of the cache at `file`: the compiled code's
/// 32-bit products (`mult`, low word) and sums, whatever the upper halves of the registers are.
fn bolt_slot(file: u64, bank: u64, index: u64) -> u32 {
    bolt_file::slot_addr(file as u32, bank as u32, index as u32)
}

/// The totals of the cache at `file` (`file + 0xb4000`).
fn bolt_totals(file: u64) -> u32 {
    bolt_file::totals_addr(file as u32)
}

/// The file name of the slot at `slot`: guest bytes no object owns.
fn bolt_name(slot: u32) -> u32 {
    slot.wrapping_add(bolt_file::NAME)
}

/// Whether the eviction passes may free the slot: idle (state 0), unreferenced and holding data.
fn bolt_evictable(s: &BoltSlot) -> bool {
    s.data != 0 && s.ref_count == 0 && s.flags == 0
}

/// Takes the next stamp of `bank` (`mNextStamp[bank]`, then counted up), as the old body read
/// and wrote the counter. A bank the game never passes (10 and up) keeps the old word access at
/// `file + 0xb4008 + 4 * bank`, through a window (the word may land in a live slot).
fn bolt_next_stamp(c: &mut Cpu, file: u64, bank: u64) -> u32 {
    let totals = bolt_totals(file);
    let bank = bank as u32;
    if bank < BANKS {
        return with_bolt_totals(c, totals, |t| {
            let stamp = t.next_stamp[bank as usize];
            t.next_stamp[bank as usize] = stamp.wrapping_add(1);
            stamp
        });
    }
    let counter = totals.wrapping_add(8).wrapping_add(bank << 2);
    c.lend_span(counter, 4, |c| {
        let stamp = c.lw(counter) as u32;
        c.sw(counter, stamp.wrapping_add(1) as u64);
        stamp
    })
}

/// `bool BoltFile_IsLoaded(file, bank, index)` (0x19e238): whether the slot's state word is 1.
/// A leaf; it leaves only `v0` (the compare result, `(state ^ 1) < 1`).
pub fn bolt_is_loaded(c: &mut Cpu, file: u64, bank: u64, index: u64) -> u64 {
    let state = read_bolt_slot(c, bolt_slot(file, bank, index), |s| s.flags);
    (state == BOLT_STATE_LOADED) as u64
}
pub fn bolt_is_loaded_a(c: &mut Cpu) {
    adapt(c, bolt_is_loaded_a_entry)
}

fn bolt_is_loaded_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    let index = a.d(2);
    Ok(Out::raw(bolt_is_loaded(c, file, bank, index)))
}

/// `void *BoltFile_GetData(file, bank, index)` (0x19e2b0): the slot's data block while the slot
/// is loaded (state 1), else 0. A leaf; `v0` is the loaded word, sign-extended.
pub fn bolt_get_data(c: &mut Cpu, file: u64, bank: u64, index: u64) -> u64 {
    let (state, data) = read_bolt_slot(c, bolt_slot(file, bank, index), |s| (s.flags, s.data));
    if state != BOLT_STATE_LOADED {
        return 0;
    }
    sx(data)
}
pub fn bolt_get_data_a(c: &mut Cpu) {
    adapt(c, bolt_get_data_a_entry)
}

fn bolt_get_data_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    let index = a.d(2);
    Ok(Out::raw(bolt_get_data(c, file, bank, index)))
}

/// `void *BoltFile_DetachData(file, bank, index)` (0x19e330): hands the slot's data block over to
/// the caller: the slot forgets the block and its size and the cache's byte total drops by it.
/// A leaf; `v0` is the block (the loaded word, sign-extended).
pub fn bolt_detach_data(c: &mut Cpu, file: u64, bank: u64, index: u64) -> u64 {
    let (data, size) = with_bolt_slot(c, bolt_slot(file, bank, index), |s| {
        let taken = (s.data, s.file_size);
        s.data = 0;
        s.file_size = 0;
        taken
    });
    with_bolt_totals(c, bolt_totals(file), |t| {
        t.mem_used = t.mem_used.wrapping_sub(size)
    });
    sx(data)
}
pub fn bolt_detach_data_a(c: &mut Cpu) {
    adapt(c, bolt_detach_data_a_entry)
}

fn bolt_detach_data_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    let index = a.d(2);
    Ok(Out::raw(bolt_detach_data(c, file, bank, index)))
}

/// `int BoltFile_FindFreeSlot(file, bank)` (0x19d3b0): the index of the first slot of the bank
/// that is idle (state 0) and holds no data; failing that the idle slot with the lowest stamp
/// (compared as unsigned words); -1 (the whole register) when no slot is idle. A leaf.
pub fn bolt_find_free_slot(c: &mut Cpu, file: u64, bank: u64) -> u64 {
    let mut oldest: Option<(u32, u32)> = None;
    for index in 0..SLOTS {
        let slot = bolt_slot(file, bank, index as u64);
        let (state, data, stamp) = read_bolt_slot(c, slot, |s| (s.flags, s.data, s.stamp));
        if state != 0 {
            continue;
        }
        if data == 0 {
            return index as u64;
        }
        if oldest.is_none_or(|(_, best)| stamp < best) {
            oldest = Some((index, stamp));
        }
    }
    oldest.map_or(u64::MAX, |(index, _)| index as u64)
}
pub fn bolt_find_free_slot_a(c: &mut Cpu) {
    adapt(c, bolt_find_free_slot_a_entry)
}

fn bolt_find_free_slot_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    Ok(Out::raw(bolt_find_free_slot(c, file, bank)))
}

/// `int BoltFile_FindSlotByName(file, bank, name)` (0x19d428): the index of the first slot of the
/// bank whose file name (non-empty) `strcmp`s equal to `name`; -1 (the whole register) when none
/// does. `strcmp(slot + 4, name)` gets the name pointer as the register held it.
pub fn bolt_find_slot_by_name(c: &mut Cpu, file: u64, bank: u64, name: u64) -> R<u64> {
    for index in 0..SLOTS {
        let text = bolt_name(bolt_slot(file, bank, index as u64));
        if c.lb(text) == 0 {
            continue;
        }
        if call(c, BOLT_STRCMP, &[sx(text), name])? == 0 {
            return Ok(index as u64);
        }
    }
    Ok(u64::MAX)
}
pub fn bolt_find_slot_by_name_a(c: &mut Cpu) {
    adapt(c, bolt_find_slot_by_name_a_entry)
}

fn bolt_find_slot_by_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    let name = a.d(2);
    Ok(Out::raw(bolt_find_slot_by_name(c, file, bank, name)?))
}

/// `BoltFile *BoltFile_CacheCtor(this)` (0x19cdf0): publishes `this` as the cache singleton
/// (`gp - 0x1784`), initialises the cache and returns `this` (the whole register).
pub fn bolt_cache_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let singleton = gp_at(c, BOLT_CACHE_GLOBAL);
    c.sw(singleton, this);
    call(c, BOLT_CACHE_INIT, &[this])?;
    Ok(this)
}
pub fn bolt_cache_ctor_a(c: &mut Cpu) {
    adapt(c, bolt_cache_ctor_a_entry)
}

fn bolt_cache_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(bolt_cache_ctor(c, this)?))
}

/// `void BoltFile_CacheDtor(this, flags)` (0x19ce20): clears the singleton word, shuts the cache
/// down (with the registers as they came in) and, when bit 0 of `flags` is set, deletes `this`.
/// `v0` is what the last callee left.
pub fn bolt_cache_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let singleton = gp_at(c, BOLT_CACHE_GLOBAL);
    c.sw(singleton, 0);
    call(c, BOLT_CACHE_SHUTDOWN, &[this, flags])?;
    if flags & 1 != 0 {
        call(c, OPERATOR_DELETE, &[this])?;
    }
    Ok(())
}
pub fn bolt_cache_dtor_a(c: &mut Cpu) {
    adapt(c, bolt_cache_dtor_a_entry)
}

fn bolt_cache_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    bolt_cache_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

/// `void BoltFile_Release(file, bank, index)` (0x19dc20): drops one reference of the slot. At
/// zero a slot that is still loading is polled (not finished: left as it is), its async handle
/// released, the loaded block unpacked into the cache and the load thread count dropped; then a
/// slot with data goes idle (state 0) and one without is freed. `v0` is what the old body leaves:
/// the decremented count, the poll's answer, the data word, or `FreeSlot`'s answer. The poll and
/// the unpack change the slot: the handle and the data word are read again after them.
pub fn bolt_release(c: &mut Cpu, file: u64, bank: u64, index: u64) -> R<u64> {
    let slot = bolt_slot(file, bank, index);
    let refs = with_bolt_slot(c, slot, |s| {
        s.ref_count = s.ref_count.wrapping_sub(1);
        s.ref_count
    });
    if refs > 0 {
        return Ok(sx(refs as u32));
    }
    let (state, handle) = read_bolt_slot(c, slot, |s| (s.flags, s.async_handle));
    if state == BOLT_STATE_LOADING {
        // a1/a2 are the incoming bank and index, a3 the bank's base: what the old body had live.
        let bank_base = sx(bolt_slot(file, bank, 0));
        let done = call(
            c,
            BOLT_ASYNC_STATUS,
            &[sx(handle as u32), bank, index, bank_base],
        )?;
        if done != 1 {
            return Ok(done);
        }
        let handle = read_bolt_slot(c, slot, |s| s.async_handle);
        lend(c, 0x10, |c, status| -> R<_> {
            call(c, BOLT_ASYNC_RELEASE, &[sx(handle as u32), 0, sx(status)])
        })?;
        call(c, BOLT_UNPACK_SLOT, &[file, bank, sx(slot)])?;
        with_bolt_slot(c, slot, |s| {
            s.is_async = 0;
            s.flags = 0;
        });
        with_bolt_totals(c, bolt_totals(file), |t| {
            t.num_load_threads = t.num_load_threads.wrapping_sub(1)
        });
    }
    let data = read_bolt_slot(c, slot, |s| s.data);
    if data != 0 {
        with_bolt_slot(c, slot, |s| s.flags = 0);
        return Ok(sx(data));
    }
    call(c, BOLT_FREE_SLOT, &[file, bank, index])
}
pub fn bolt_release_a(c: &mut Cpu) {
    adapt(c, bolt_release_a_entry)
}

fn bolt_release_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    let index = a.d(2);
    Ok(Out::raw(bolt_release(c, file, bank, index)?))
}

/// `void BoltFile_FreeSlot(file, bank, index)` (0x19d4b8): empties the slot. A slot that is
/// still loading with an async flag set has its handle released first; the slot's size comes off
/// the cache's byte total (read after that call), its data block is freed and the fields are
/// reset (type -1, the name's first byte 0). `v0` is the li -1 the old body ends with.
pub fn bolt_free_slot(c: &mut Cpu, file: u64, bank: u64, index: u64) -> R<u64> {
    let slot = bolt_slot(file, bank, index);
    let (state, asynchronous, handle) =
        read_bolt_slot(c, slot, |s| (s.flags, s.is_async, s.async_handle));
    if state == BOLT_STATE_LOADING && asynchronous != 0 {
        lend(c, 0x10, |c, status| -> R<_> {
            call(c, BOLT_ASYNC_RELEASE, &[sx(handle as u32), 0, sx(status)])
        })?;
    }
    let (size, data) = read_bolt_slot(c, slot, |s| (s.file_size, s.data));
    with_bolt_totals(c, bolt_totals(file), |t| {
        t.mem_used = t.mem_used.wrapping_sub(size)
    });
    if data != 0 {
        call(c, BOLT_FREE, &[sx(data)])?;
    }
    with_bolt_slot(c, slot, |s| {
        s.data = 0;
        s.file_type = -1;
        s.file_size = 0;
        s.flags = 0;
        s.async_handle = 0;
        s.is_async = 0;
        s.ref_count = 0;
    });
    c.sb(bolt_name(slot), 0);
    Ok(u64::MAX)
}
pub fn bolt_free_slot_a(c: &mut Cpu) {
    adapt(c, bolt_free_slot_a_entry)
}

fn bolt_free_slot_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    let index = a.d(2);
    Ok(Out::raw(bolt_free_slot(c, file, bank, index)?))
}

/// Whether the slot at `slot` is a deferred file of `kind`: queued (state 3), of that type and
/// with stamp 0.
pub fn bolt_deferred(c: &mut Cpu, slot: u32, kind: u32) -> bool {
    read_bolt_slot(c, slot, |s| {
        s.flags == BOLT_STATE_QUEUED && s.file_type == kind as i32 && s.stamp == 0
    })
}

/// The comparator of the prioritising sorts (`qsort` of `(bank << 16) | index` words): `a` and
/// `b` point at two words; both slots are looked up in `a`'s bank (the low half of `b`'s word is
/// its index, its bank half is ignored). Deferred files of `kind` sort before everything else
/// (-1 / 1), two of them by name (`strcasecmp` with the registers the old body had live: a2 the
/// type, a3 the queued state 3), anything else compares equal (0).
pub fn bolt_compare_slots(c: &mut Cpu, a: u64, b: u64, kind: u32) -> R<u64> {
    let word = c.lw(a as u32) as u32;
    let index_b = c.lhu(b as u32) as u32;
    let cache = gpw(c, BOLT_CACHE_GLOBAL) as u32;
    let bank = ((word as i32) >> 16) as u32;
    let slot_a = bolt_file::slot_addr(cache, bank, word & 0xffff);
    let slot_b = bolt_file::slot_addr(cache, bank, index_b);
    let deferred_a = bolt_deferred(c, slot_a, kind);
    let deferred_b = bolt_deferred(c, slot_b, kind);
    match (deferred_a, deferred_b) {
        (true, true) => call(
            c,
            BOLT_STRCASECMP,
            &[
                sx(bolt_name(slot_a)),
                sx(bolt_name(slot_b)),
                kind as u64,
                BOLT_STATE_QUEUED as u64,
            ],
        ),
        (true, false) => Ok(u64::MAX),
        (false, true) => Ok(1),
        (false, false) => Ok(0),
    }
}
/// `int BoltFile_CompareModelSlots(a, b)` (0x19dd10): the sort comparator for models (type 8).
pub fn bolt_compare_model_slots(c: &mut Cpu, a: u64, b: u64) -> R<u64> {
    bolt_compare_slots(c, a, b, BOLT_KIND_MODEL)
}
pub fn bolt_compare_model_slots_a(c: &mut Cpu) {
    adapt(c, bolt_compare_model_slots_a_entry)
}

fn bolt_compare_model_slots_a_entry(c: &mut Cpu, args: &Args) -> Done {
    let a = args.d(0);
    let b = args.d(1);
    Ok(Out::raw(bolt_compare_model_slots(c, a, b)?))
}

/// `int BoltFile_CompareTextureSlots(a, b)` (0x19de18): the sort comparator for textures
/// (type 0xb); the same as the model comparator otherwise.
pub fn bolt_compare_texture_slots(c: &mut Cpu, a: u64, b: u64) -> R<u64> {
    bolt_compare_slots(c, a, b, BOLT_KIND_TEXTURE)
}
pub fn bolt_compare_texture_slots_a(c: &mut Cpu) {
    adapt(c, bolt_compare_texture_slots_a_entry)
}

fn bolt_compare_texture_slots_a_entry(c: &mut Cpu, args: &Args) -> Done {
    let a = args.d(0);
    let b = args.d(1);
    Ok(Out::raw(bolt_compare_texture_slots(c, a, b)?))
}

/// `void BoltFile_CacheInit(this)` (0x19ce68): adopts the cache's 2560 slots and its totals
/// (their creator: the cache is embedded in `cRealFE`, whose constructor runs this through
/// `BoltFile_CacheCtor`), resets every slot of the ten banks (state, name, data, size, handle,
/// refs to 0 and type to -1; the async flag and the stamp stay), sets each bank's next stamp to 1,
/// zeroes the byte total and the load thread count, then builds the file index manager once
/// (`gp - 0x1788`: `cMemMan_alloc(0x1f44, name)` and its constructor) or resets the existing one.
/// `v0` is the constructor's / reset's answer.
pub fn bolt_cache_init(c: &mut Cpu, this: u64) -> R<()> {
    let cache = this as u32;
    adopt_bolt_manager(c, cache);
    for bank in 0..BANKS {
        for index in 0..SLOTS {
            let slot = bolt_file::slot_addr(cache, bank, index);
            with_bolt_slot(c, slot, |s| {
                s.flags = 0;
                s.data = 0;
                s.file_size = 0;
                s.async_handle = 0;
                s.ref_count = 0;
                s.file_type = -1;
            });
            c.sb(bolt_name(slot), 0);
        }
    }
    with_bolt_totals(c, bolt_file::totals_addr(cache), |t| {
        t.next_stamp = [1; BANKS as usize];
        t.mem_used = 0;
        t.num_load_threads = 0;
    });
    let manager = gpw(c, BOLT_INDEX_GLOBAL);
    if manager == 0 {
        let object = call(
            c,
            BOLT_NEW_OBJECT,
            &[0x1f44, la(0x0046_0000, 0x9c0) as u64, 0, 0],
        )?;
        let manager = call(c, BOLT_INDEX_CTOR, &[object])?;
        let global = gp_at(c, BOLT_INDEX_GLOBAL);
        c.sw(global, manager);
    } else {
        call(c, BOLT_INDEX_RESET, &[manager])?;
    }
    Ok(())
}
pub fn bolt_cache_init_a(c: &mut Cpu) {
    adapt(c, bolt_cache_init_a_entry)
}

fn bolt_cache_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    bolt_cache_init(c, this)?;
    Ok(Out::VOID)
}

/// `void BoltFile_CacheShutdown(this)` (0x19cf40): frees all 256 slots of each of the ten banks
/// (`FreeSlot(this, bank, index)`), sets the bank's next stamp to 1 after its last slot, then
/// deletes the file index manager (`gp - 0x1788`) if there is one and clears the word. `v0` is
/// the delete's answer, or 0 (the last loop compare) when there was no manager.
pub fn bolt_cache_shutdown(c: &mut Cpu, this: u64) -> R<u64> {
    let totals = bolt_totals(this);
    for bank in 0..BANKS {
        for index in 0..SLOTS {
            call(c, BOLT_FREE_SLOT, &[this, bank as u64, index as u64])?;
        }
        with_bolt_totals(c, totals, |t| t.next_stamp[bank as usize] = 1);
    }
    let manager = gpw(c, BOLT_INDEX_GLOBAL);
    let mut result = 0;
    if manager != 0 {
        result = call(c, OPERATOR_DELETE, &[manager])?;
    }
    let global = gp_at(c, BOLT_INDEX_GLOBAL);
    c.sw(global, 0);
    Ok(result)
}
pub fn bolt_cache_shutdown_a(c: &mut Cpu) {
    adapt(c, bolt_cache_shutdown_a_entry)
}

fn bolt_cache_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(bolt_cache_shutdown(c, this)?))
}

/// The most rounds of evict-and-retry `UnpackSlot` waits for its allocation; the old body loops
/// forever when nothing can be evicted, the typed one halts with a message instead.
pub const BOLT_ALLOC_ROUNDS: u32 = 1024;

/// `void BoltFile_UnpackSlot(file, bank, slot)` (0x19d000): decompresses the slot's packed data
/// block into a fresh block: `unpacksizez` gives the size, the budget is made room for
/// (`EnsureBudget`), the block allocated (evicting and retrying while that fails), the data
/// unpacked, the packed block freed, the slot's data/size and the cache's byte total updated.
/// `slot` is the slot's address (its key). `v0`: untouched on the early returns (null slot, no
/// data), the size query's answer when it is not positive, `file + 0xb0000` at the end.
pub fn bolt_unpack_slot(c: &mut Cpu, file: u64, bank: u64, slot: u64) -> R<()> {
    if slot == 0 {
        return Ok(());
    }
    let key = slot as u32;
    let packed = read_bolt_slot(c, key, |s| s.data);
    if packed == 0 {
        return Ok(());
    }
    let size = call(c, BOLT_UNPACK_SIZE, &[sx(packed), bank, slot])?;
    if (size as i64) <= 0 {
        return Ok(());
    }
    call(c, BOLT_ENSURE_BUDGET, &[file, bank, size])?;
    let name = la(0x0046_0000, 0x9d8) as u64;
    let flags = 0x6000_0000;
    let mut block = call(c, BOLT_ALLOC, &[size, name, flags, 0])?;
    let mut rounds = 0;
    while block == 0 {
        rounds += 1;
        if rounds > BOLT_ALLOC_ROUNDS {
            (c.hooks.fatal)(
                c,
                BOLT_UNPACK_SLOT,
                "BoltFile_UnpackSlot: the block cannot be allocated",
            );
            return Err(Unwound);
        }
        let lock = la(0x0054_0000, -0x7500) as u64;
        call(c, BOLT_LOCK, &[lock])?;
        call(c, BOLT_UNLOCK, &[lock])?;
        call(c, BOLT_EVICT_BYTES, &[file, bank, size])?;
        block = call(c, BOLT_ALLOC, &[size, name, flags, 0])?;
    }
    let packed = read_bolt_slot(c, key, |s| s.data);
    call(c, BOLT_UNPACK, &[sx(packed), block])?;
    let old = read_bolt_slot(c, key, |s| s.data);
    if old != 0 {
        call(c, BOLT_FREE, &[sx(old)])?;
    }
    let held = with_bolt_slot(c, key, |s| {
        s.data = block as u32;
        let held = s.file_size as u32;
        s.file_size = size as u32 as i32;
        held
    });
    with_bolt_totals(c, bolt_totals(file), |t| {
        t.mem_used = (t.mem_used as u32).wrapping_add((size as u32).wrapping_sub(held)) as i32
    });
    c.g[V0][0] = addi(file, 0xb_0000);
    Ok(())
}
pub fn bolt_unpack_slot_a(c: &mut Cpu) {
    adapt(c, bolt_unpack_slot_a_entry)
}

fn bolt_unpack_slot_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    let slot = a.d(2);
    bolt_unpack_slot(c, file, bank, slot)?;
    Ok(Out::VOID)
}

/// The queued slot (state 3) of the bank whose first slot is at `base` the old body picks: the
/// last one that passes the stamp test (any slot while the best stamp so far is 0, otherwise one
/// with a lower stamp, compared as unsigned words). `stamp` carries the best stamp from bank to
/// bank. One slot lookup per slot.
pub fn bolt_pick_queued(c: &mut Cpu, base: u32, stamp: &mut u32) -> Option<u32> {
    let mut found = None;
    for index in 0..SLOTS {
        let slot = base.wrapping_add(index.wrapping_mul(SLOT_SIZE));
        let (state, here) = read_bolt_slot(c, slot, |s| (s.flags, s.stamp));
        if state != BOLT_STATE_QUEUED {
            continue;
        }
        if *stamp != 0 && here >= *stamp {
            continue;
        }
        *stamp = here;
        found = Some(index);
    }
    found
}

/// `void BoltFile_StartNextQueued(file, bank)` (0x19d140): starts loading the next queued slot:
/// the best one of `bank`, else of the first other bank that has one (`LoadSlot(file, bank,
/// index)`, the bank lane being the one the slot was found in). `v0` is `LoadSlot`'s answer, or
/// 0 when nothing is queued anywhere.
pub fn bolt_start_next_queued(c: &mut Cpu, file: u64, bank: u64) -> R<u64> {
    let mut stamp = 0;
    let own = bolt_pick_queued(c, bolt_slot(file, bank, 0), &mut stamp);
    let (lane_bank, index) = match own {
        Some(index) => (bank, index),
        None => {
            let mut hit = None;
            for other in 0..BANKS {
                if other as u64 == bank {
                    continue;
                }
                let base = bolt_file::slot_addr(file as u32, other, 0);
                if let Some(index) = bolt_pick_queued(c, base, &mut stamp) {
                    hit = Some((other as u64, index));
                    break;
                }
            }
            match hit {
                Some(hit) => hit,
                None => return Ok(0),
            }
        }
    };
    call(c, BOLT_LOAD_SLOT, &[file, lane_bank, index as u64])
}
pub fn bolt_start_next_queued_a(c: &mut Cpu) {
    adapt(c, bolt_start_next_queued_a_entry)
}

fn bolt_start_next_queued_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    Ok(Out::raw(bolt_start_next_queued(c, file, bank)?))
}

/// Whether the cache holds more than `BOLT_LIMIT` bytes once `size` more are added: the signed
/// 32-bit sum of the byte total (`mMemUsed`) and the low word of `size`.
pub fn bolt_over_budget(c: &mut Cpu, file: u64, size: u64) -> bool {
    let used = read_bolt_totals(c, bolt_totals(file), |t| t.mem_used) as u32;
    (used.wrapping_add(size as u32) as i32) > BOLT_LIMIT
}

/// `void BoltFile_EnsureBudget(file, bank, size)` (0x19d578): while the cache would hold more than
/// the limit after adding `size` bytes it frees idle unreferenced slots with data: first those of
/// the other banks in order (stopping as soon as the budget holds), then the least recently
/// stamped ones of `bank`, until it holds or none is left. `v0` is `file + 0xb0000` when nothing
/// had to be freed and 0 otherwise.
pub fn bolt_ensure_budget(c: &mut Cpu, file: u64, bank: u64, size: u64) -> R<u64> {
    if !bolt_over_budget(c, file, size) {
        return Ok(addi(file, 0xb_0000));
    }
    for other in 0..BANKS {
        if other as u64 == bank {
            continue;
        }
        for index in 0..SLOTS {
            let slot = bolt_file::slot_addr(file as u32, other, index);
            if !read_bolt_slot(c, slot, bolt_evictable) {
                continue;
            }
            call(c, BOLT_FREE_SLOT, &[file, other as u64, index as u64])?;
            if !bolt_over_budget(c, file, size) {
                return Ok(0);
            }
        }
    }
    loop {
        let mut oldest: Option<(u32, u32)> = None;
        for index in 0..SLOTS {
            let slot = bolt_slot(file, bank, index as u64);
            let (evictable, stamp) = read_bolt_slot(c, slot, |s| (bolt_evictable(s), s.stamp));
            if !evictable {
                continue;
            }
            if oldest.is_none_or(|(_, best)| stamp < best) {
                oldest = Some((index, stamp));
            }
        }
        let Some((index, _)) = oldest else {
            return Ok(0);
        };
        call(c, BOLT_FREE_SLOT, &[file, bank, index as u64])?;
        if !bolt_over_budget(c, file, size) {
            return Ok(0);
        }
    }
}
pub fn bolt_ensure_budget_a(c: &mut Cpu) {
    adapt(c, bolt_ensure_budget_a_entry)
}

fn bolt_ensure_budget_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    let size = a.d(2);
    Ok(Out::raw(bolt_ensure_budget(c, file, bank, size)?))
}

/// `void BoltFile_EvictBytes(file, bank, size)` (0x19d738): frees idle unreferenced slots with
/// data until `size` bytes are released (the sizes counted down in 32 bits, stopping when the
/// remainder is not positive): first the slots of the other banks in order, then the oldest-
/// stamped ones of `bank`. `v0` is the answer of the last `FreeSlot`, or -0x120 (the `mult` left
/// by the 'no slot' test) when the own bank ran out of candidates.
pub fn bolt_evict_bytes(c: &mut Cpu, file: u64, bank: u64, size: u64) -> R<u64> {
    let mut remaining = size as u32;
    for other in 0..BANKS {
        if other as u64 == bank {
            continue;
        }
        for index in 0..SLOTS {
            let slot = bolt_file::slot_addr(file as u32, other, index);
            let (evictable, held) = read_bolt_slot(c, slot, |s| (bolt_evictable(s), s.file_size));
            if !evictable {
                continue;
            }
            remaining = remaining.wrapping_sub(held as u32);
            let freed = call(c, BOLT_FREE_SLOT, &[file, other as u64, index as u64])?;
            if (remaining as i32) <= 0 {
                return Ok(freed);
            }
        }
    }
    loop {
        let mut oldest: Option<(u32, u32, u32)> = None;
        for index in 0..SLOTS {
            let slot = bolt_slot(file, bank, index as u64);
            let (evictable, stamp, held) =
                read_bolt_slot(c, slot, |s| (bolt_evictable(s), s.stamp, s.file_size));
            if !evictable {
                continue;
            }
            if oldest.is_none_or(|(_, best, _)| stamp < best) {
                oldest = Some((index, stamp, held as u32));
            }
        }
        let Some((index, _, held)) = oldest else {
            return Ok(sx(0u32.wrapping_sub(SLOT_SIZE)));
        };
        remaining = remaining.wrapping_sub(held);
        let freed = call(c, BOLT_FREE_SLOT, &[file, bank, index as u64])?;
        if (remaining as i32) <= 0 {
            return Ok(freed);
        }
    }
}
pub fn bolt_evict_bytes_a(c: &mut Cpu) {
    adapt(c, bolt_evict_bytes_a_entry)
}

fn bolt_evict_bytes_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    let size = a.d(2);
    Ok(Out::raw(bolt_evict_bytes(c, file, bank, size)?))
}

/// Gives the slot the bank's next stamp (the counter then counts up) or 0 for a deferred request.
pub fn bolt_stamp_slot(c: &mut Cpu, file: u64, bank: u64, slot: u32, deferred: bool) {
    let stamp = if deferred {
        0
    } else {
        bolt_next_stamp(c, file, bank)
    };
    with_bolt_slot(c, slot, |s| s.stamp = stamp);
}

/// `int BoltFile_Acquire(file, bank, name, kind, async, deferred)` (0x19da10): a reference to
/// the file `name` of `bank`; returns its slot index. A slot that already holds the name is
/// stamped (0 when deferred), made idle-loaded if the request is synchronous (a loading slot's
/// handle is released first, a queued one is loaded now) and its count raised. Otherwise a slot
/// is chosen (`FindFreeSlot`), freed, stamped, named, typed and counted, then loaded at once
/// (unless deferred, or asynchronous while load threads exist) or queued (state 3). `async` and
/// `deferred` are whole registers tested against zero; the slot's type and async flag take their
/// low words. The release and the load change the slot: its count is read after them.
pub fn bolt_acquire(
    c: &mut Cpu,
    file: u64,
    bank: u64,
    name: u64,
    kind: u64,
    asynchronous: u64,
    deferred: u64,
) -> R<u64> {
    let found = call(
        c,
        BOLT_FIND_SLOT_BY_NAME,
        &[file, bank, name, kind, asynchronous, deferred],
    )?;
    if (found as i64) >= 0 {
        let slot = bolt_slot(file, bank, found);
        bolt_stamp_slot(c, file, bank, slot, deferred != 0);
        if asynchronous == 0 {
            let (state, handle) = with_bolt_slot(c, slot, |s| {
                s.is_async = 0;
                (s.flags, s.async_handle)
            });
            if state == BOLT_STATE_LOADING {
                lend(c, 0x10, |c, status| -> R<_> {
                    call(c, BOLT_ASYNC_RELEASE, &[sx(handle as u32), 0, sx(status)])
                })?;
            } else if state == BOLT_STATE_QUEUED {
                call(c, BOLT_LOAD_SLOT, &[file, bank, found])?;
            }
            with_bolt_slot(c, slot, |s| {
                s.flags = BOLT_STATE_LOADED;
                s.async_handle = -1;
            });
        } else {
            with_bolt_slot(c, slot, |s| {
                if s.flags == 0 {
                    s.flags = BOLT_STATE_LOADED;
                }
            });
        }
        with_bolt_slot(c, slot, |s| s.ref_count = s.ref_count.wrapping_add(1));
        return Ok(found);
    }
    let index = call(c, BOLT_FIND_FREE_SLOT, &[file, bank])?;
    let slot = bolt_slot(file, bank, index);
    call(c, BOLT_FREE_SLOT, &[file, bank, index])?;
    bolt_stamp_slot(c, file, bank, slot, deferred != 0);
    call(c, BOLT_STRCPY, &[sx(bolt_name(slot)), name])?;
    with_bolt_slot(c, slot, |s| {
        s.ref_count = s.ref_count.wrapping_add(1);
        s.file_type = kind as u32 as i32;
        s.is_async = asynchronous as u32 as i32;
    });
    let queue = deferred != 0
        || (asynchronous != 0
            && read_bolt_totals(c, bolt_totals(file), |t| t.num_load_threads) > 0);
    if queue {
        with_bolt_slot(c, slot, |s| s.flags = BOLT_STATE_QUEUED);
    } else {
        call(c, BOLT_LOAD_SLOT, &[file, bank, index])?;
    }
    Ok(index)
}
pub fn bolt_acquire_a(c: &mut Cpu) {
    adapt(c, bolt_acquire_a_entry)
}

fn bolt_acquire_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    let name = a.d(2);
    let kind = a.d(3);
    let asynchronous = a.d(4);
    let deferred = a.d(5);
    Ok(Out::raw(bolt_acquire(
        c,
        file,
        bank,
        name,
        kind,
        asynchronous,
        deferred,
    )?))
}

/// The prioritising pass shared by `PrioritizeModels` and `PrioritizeTextures`: lends 1 KiB of
/// scratch for the sort buffer (`(bank << 16) | index` for the 256 slots), sorts it with the
/// comparator through `qsort`, reads the sorted slot indices back and walks them in order. A
/// slot that already has a stamp, or is not of `kind`, ends the walk (`v0` is that word); each
/// one before it gets the bank's next stamp and, when no load thread exists and the slot is
/// queued, is loaded (`LoadSlot(file, bank, index)`). `v0` is 0 when all 256 slots were handled.
/// The index buffer is lent to `qsort`, which calls the comparator (a guest function pointer) on
/// pointers into it: a real boundary, so the buffer stays an ABI view for that one call.
pub fn bolt_prioritize(c: &mut Cpu, file: u64, bank: u64, kind: u32, compare: u32) -> R<u64> {
    let order = lend(c, 0x400, |c, buffer| -> R<_> {
        for index in 0..SLOTS {
            c.sw(buffer + 4 * index, (((bank as u32) << 16) | index) as u64);
        }
        call(c, BOLT_QSORT, &[sx(buffer), 0x100, 4, compare as u64])?;
        let mut order = [0u16; SLOTS as usize];
        for (position, slot) in order.iter_mut().enumerate() {
            *slot = c.lhu(buffer + 4 * position as u32) as u16;
        }
        Ok(order)
    })?;
    let totals = bolt_totals(file);
    for index in order {
        let slot = bolt_slot(file, bank, index as u64);
        let (stamp, file_type) = read_bolt_slot(c, slot, |s| (s.stamp, s.file_type));
        if stamp != 0 {
            return Ok(sx(stamp));
        }
        if file_type != kind as i32 {
            return Ok(file_type as i64 as u64);
        }
        let next = bolt_next_stamp(c, file, bank);
        let state = with_bolt_slot(c, slot, |s| {
            s.stamp = next;
            s.flags
        });
        let threads = read_bolt_totals(c, totals, |t| t.num_load_threads);
        if threads <= 0 && state == BOLT_STATE_QUEUED {
            call(c, BOLT_LOAD_SLOT, &[file, bank, index as u64])?;
        }
    }
    Ok(0)
}
/// `int BoltFile_PrioritizeModels(file, bank)` (0x19df20): stamps and starts the deferred model
/// files of the bank in name order (`qsort` with `BoltFile_CompareModelSlots`).
pub fn bolt_prioritize_models(c: &mut Cpu, file: u64, bank: u64) -> R<u64> {
    bolt_prioritize(c, file, bank, BOLT_KIND_MODEL, BOLT_COMPARE_MODEL_SLOTS)
}
pub fn bolt_prioritize_models_a(c: &mut Cpu) {
    adapt(c, bolt_prioritize_models_a_entry)
}

fn bolt_prioritize_models_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    Ok(Out::raw(bolt_prioritize_models(c, file, bank)?))
}

/// `int BoltFile_PrioritizeTextures(file, bank)` (0x19e070): stamps and starts the deferred
/// texture files (type 0xb) of the bank in name order (`qsort` with
/// `BoltFile_CompareTextureSlots`); otherwise `PrioritizeModels`.
pub fn bolt_prioritize_textures(c: &mut Cpu, file: u64, bank: u64) -> R<u64> {
    bolt_prioritize(c, file, bank, BOLT_KIND_TEXTURE, BOLT_COMPARE_TEXTURE_SLOTS)
}
pub fn bolt_prioritize_textures_a(c: &mut Cpu) {
    adapt(c, bolt_prioritize_textures_a_entry)
}

fn bolt_prioritize_textures_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let bank = a.d(1);
    Ok(Out::raw(bolt_prioritize_textures(c, file, bank)?))
}

// =============================================================================================
// Part 3
// ---------------------------------------------------------------------------------------------
// cFEStateRewardGallery (0x1ceea0..0x1d0238, first half): layout of the state object (the
// `UIState` base up to +0x44), its widgets and the texture table, and the callees.

/// The state id word (`0x2f`), the base flags word (bit 3 is set while a child has focus), the
/// pad mask byte and the player slot byte.
pub const GAL_STATE_ID: u32 = 0x0c;
pub const GAL_BASE_FLAGS: u32 = 0x1c;
pub const GAL_PAD_MASK: u32 = 0x15;
pub const GAL_SLOT: u32 = 0x44;
/// The gallery flags: bit 0 pages not laid out, bit 1 pages laid out, bit 2 shape load pending,
/// bit 3 shape data registered.
pub const GAL_FLAGS: u32 = 0x48;
/// The reward kind (3 poster, 4 trading card, 5 art, 6 video, 7 toys, 8 cheat characters).
pub const GAL_KIND: u32 = 0x4c;
pub const GAL_CHARACTER: u32 = 0x50;
pub const GAL_MONEY: u32 = 0x54;
/// Rows and columns of one page of rewards, the page count, the current page and the reward
/// counts (all rewards, shown rewards).
pub const GAL_ROWS: u32 = 0x58;
pub const GAL_COLS: u32 = 0x5c;
pub const GAL_PAGES: u32 = 0x60;
pub const GAL_PAGE: u32 = 0x64;
pub const GAL_COUNT: u32 = 0x68;
pub const GAL_COUNT_2: u32 = 0x6c;
/// The position difference of the first two cells (floats).
pub const GAL_DELTA_X: u32 = 0x70;
pub const GAL_DELTA_Y: u32 = 0x74;
/// The texture table: a count, then twelve-byte entries `{ name[8]; handle }`.
pub const GAL_TEX_COUNT: u32 = 0x78;
pub const GAL_TEXTURES: u32 = 0x7c;
pub const GAL_TEX_STRIDE: u32 = 0x0c;
pub const GAL_TEX_HANDLE: u32 = 0x08;
pub const GAL_TEX_SLOTS: u32 = 180;
/// The shape load handle (-2 unset, -1 none), the rider class and the named widgets.
pub const GAL_SHAPE: u32 = 0x8ec;
pub const GAL_CLASS: u32 = 0x8f0;
pub const GAL_W_MENU: u32 = 0x8f4;
pub const GAL_W_BAR: u32 = 0x8f8;
pub const GAL_CURRENT: u32 = 0x8fc;
pub const GAL_W_HELP: u32 = 0x900;
pub const GAL_W_PAGE: u32 = 0x904;
pub const GAL_W_NAME: u32 = 0x908;
pub const GAL_W_COST: u32 = 0x90c;
pub const GAL_W_HAVE: u32 = 0x910;
pub const GAL_W_NUM: u32 = 0x914;
pub const GAL_W_MAX: u32 = 0x918;
pub const GAL_W_UP: u32 = 0x91c;
pub const GAL_W_DOWN: u32 = 0x920;
/// The cell widgets (4 rows of 8 words) and the frame widgets after them.
pub const GAL_CELLS: u32 = 0x924;
pub const GAL_FRAMES: u32 = 0x9a4;
pub const GAL_ROW_STRIDE: u32 = 0x20;
/// The widget fields the gallery touches: the name hash, the cell index, the texture and its
/// reward id.
pub const GAL_WIDGET_HASH: u32 = 0x38;
pub const GAL_WIDGET_INDEX: u32 = 0x18;
/// The `.rodata` vtable of the gallery (`D_0046a3c8`).
pub const GAL_VTABLE: u32 = la(0x0047_0000, -0x5c38);

/// Globals (gp relative): the asset manager owner (`D_004A28A8`, shape manager at `+0x7c` plus
/// `0x1a70`) and the render context (`D_004A289C`, vtable pointer at `+0x10d8`).
pub const GAL_GP_ASSETS: i32 = -0x848;
pub const GAL_GP_RENDER: i32 = -0x854;
pub const GAL_RENDER_VTABLE: u32 = 0x10d8;

pub const GAL_PAD_MASK_FN: u32 = 0x001a_1cd0;
pub const GAL_CHAR_BY_SLOT: u32 = 0x0014_7488;
pub const GAL_PROFILE_BY_SLOT: u32 = 0x0014_a130;
pub const GAL_RECORD_FIELD: u32 = 0x0014_6d98;
pub const GAL_MONEY_FN: u32 = 0x0015_0928;
pub const GAL_LAYOUT_READY: u32 = 0x0015_6a38;
pub const GAL_LAYOUT_RESET: u32 = 0x0015_6a10;
pub const GAL_SHAPE_REQUEST: u32 = 0x0019_da10;
pub const GAL_SHAPE_READY: u32 = 0x0019_e238;
pub const GAL_SHAPE_DATA: u32 = 0x0019_e2b0;
pub const GAL_SHAPE_RELEASE: u32 = 0x0019_dc20;
pub const GAL_TEXTURE_NAME: u32 = 0x003b_3d00;
pub const GAL_STRCMP: u32 = 0x0041_65a8;
pub const GAL_FIND_TEXTURE: u32 = 0x0039_8380;
pub const GAL_LOOKUP_VALUE: u32 = 0x0039_c778;
pub const GAL_SWITCH_STATE: u32 = 0x0039_f400;
pub const GAL_CHECK_REWARDS: u32 = 0x001d_0238;
pub const GAL_POLL_SHAPE: u32 = 0x001c_ff10;
pub const GAL_REGISTER_TEXTURES: u32 = 0x001c_fff8;
pub const GAL_INIT_PAGES: u32 = 0x001d_0180;
pub const GAL_REQUEST_SHAPE: u32 = 0x001c_fe60;

/// The MIPS `div` of two sign-extended words as `(lo, hi)` (quotient, remainder): a zero divisor
/// gives `lo = 1` for a negative and `-1` otherwise dividend with `hi` the dividend (the old
/// bodies carry on without the `break` the compiled code has there), `i32::MIN / -1` wraps.
pub fn gal_div(n: u64, d: u64) -> (u64, u64) {
    let n = n as i32;
    let d = d as i32;
    let (q, r) = if d == 0 {
        (if n < 0 { 1 } else { -1 }, n)
    } else if n == i32::MIN && d == -1 {
        (i32::MIN, 0)
    } else {
        (n / d, n % d)
    };
    (sx(q as u32), sx(r as u32))
}

/// The shape manager the gallery asks (`*(*(gp - 0x848) + 0x7c) + 0x1a70`).
pub fn gal_shape_manager(c: &mut Cpu) -> u64 {
    let owner = gpw(c, GAL_GP_ASSETS);
    let manager = rd(c, owner, 0x7c);
    addi(manager, 0x1a70)
}
/// `cFEStateRewardGallery_Update(this)` (0x1cf238): the rewards-ready check, the shape-load poll,
/// then the base `UIState::Update`; `v0` is the base update's (flow adapter). The first call is
/// made with the incoming registers: `CheckRewardsReady` reads only `a0`.
pub fn gal_update(c: &mut Cpu, this: u64) -> R<()> {
    call(c, GAL_CHECK_REWARDS, &[this])?;
    call(c, GAL_POLL_SHAPE, &[this])?;
    call(c, UISTATE_UPDATE, &[this])?;
    Ok(())
}
pub fn gal_update_a(c: &mut Cpu) {
    adapt(c, gal_update_a_entry)
}

fn gal_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    gal_update(c, this)?;
    Ok(Out::VOID)
}

/// `cFEStateRewardGallery_OnChildEvent(this, child, event)` (0x1cfd18). Event 0x15 (a child lost
/// the focus): unless the child's kind (`+0xc`) is 7, clear bit 3 of the base flags. Event 0x16
/// (a child got it): set bit 3, and when the child is of kind 7 with a nonzero `+0x6c`, tell the
/// state (vtable slot 0xf0) the selected reward index `page * cols + current->index`. Any other
/// event does nothing. `v0` is what the old body leaves: the constant 7 (kind 7 on 0x15; kind
/// other than 7 on 0x16), 0x16 (other events), the cleared flags word, the zero loaded from
/// `child+0x6c`, or the slot call's result.
pub fn gal_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> R<u64> {
    if event == 0x15 {
        if rd(c, child, 0x0c) == 7 {
            return Ok(7);
        }
        let flags = sx(rd(c, this, GAL_BASE_FLAGS) as u32 & !8);
        wr(c, this, GAL_BASE_FLAGS, flags);
        return Ok(flags);
    }
    if event != 0x16 {
        return Ok(0x16);
    }
    let flags = rd(c, this, GAL_BASE_FLAGS);
    if (flags as u32 >> 3) & 1 == 0 {
        wr(c, this, GAL_BASE_FLAGS, flags | 8);
    }
    if rd(c, child, 0x0c) != 7 {
        return Ok(7);
    }
    let extra = rd(c, child, 0x6c);
    if extra == 0 {
        return Ok(extra);
    }
    let cols = rd(c, this, GAL_COLS);
    let page = rd(c, this, GAL_PAGE);
    let first = mul32(page, cols as u32);
    let current = rd(c, this, GAL_CURRENT);
    let item = rd(c, current, GAL_WIDGET_INDEX);
    let index = add32(first, item as u32);
    wcall(c, this, 0xf0, &[index])
}
pub fn gal_on_child_event_a(c: &mut Cpu) {
    adapt(c, gal_on_child_event_a_entry)
}

fn gal_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(gal_on_child_event(c, this, child, event)?))
}

/// `cFEStateRewardGallery_FindTextureByName(this, name)` (0x1cfdd0): the handle of the first
/// texture table entry whose name `strcmp`s equal to `name`, or -1. The entry count is read
/// again after every comparison (the callee may change the table).
pub fn gal_find_texture(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    let mut count = rd(c, this, GAL_TEX_COUNT);
    if (count as i64) <= 0 {
        return Ok(u64::MAX);
    }
    let mut index: i32 = 0;
    loop {
        let entry = GAL_TEXTURES.wrapping_add(GAL_TEX_STRIDE.wrapping_mul(index as u32));
        if call(c, GAL_STRCMP, &[addi(this, entry as i32), name])? == 0 {
            return Ok(rd(c, this, entry + GAL_TEX_HANDLE));
        }
        count = rd(c, this, GAL_TEX_COUNT);
        index = index.wrapping_add(1);
        if (index as i64) >= (count as i64) {
            return Ok(u64::MAX);
        }
    }
}
pub fn gal_find_texture_a(c: &mut Cpu) {
    adapt(c, gal_find_texture_a_entry)
}

fn gal_find_texture_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    Ok(Out::raw(gal_find_texture(c, this, name)?))
}

/// `cFEStateRewardGallery_RequestShapeLoad(this)` (0x1cfe60): when the state's slot 0xc8 says a
/// shape is wanted, ask the shape manager (`*(*(gp-0x848)+0x7c)+0x1a70`, read before the first
/// slot call) to load it for the character (`a3 = 9`, `t0 = 1`, `t1 = 0`; the slot is called a
/// second time for the shape id), keep the handle at `+0x8ec` and mark the load pending (flags
/// bit 2 set, bit 3 clear); otherwise set bit 3 and clear bit 2. `v0` is the manager's handle or
/// the new flags word.
pub fn gal_request_shape(c: &mut Cpu, this: u64) -> R<u64> {
    let manager = gal_shape_manager(c);
    if wcall(c, this, 0xc8, &[])? == 0 {
        let flags = rd(c, this, GAL_FLAGS);
        let flags = sx((flags as u32 | 8) & !4);
        wr(c, this, GAL_FLAGS, flags);
        return Ok(flags);
    }
    let shape = wcall(c, this, 0xc8, &[])?;
    let character = rd(c, this, GAL_CHARACTER);
    let handle = call(c, GAL_SHAPE_REQUEST, &[manager, character, shape, 9, 1, 0])?;
    let flags = rd(c, this, GAL_FLAGS);
    wr(c, this, GAL_SHAPE, handle);
    wr(c, this, GAL_FLAGS, sx((flags as u32 & !8) | 4));
    Ok(handle)
}
pub fn gal_request_shape_a(c: &mut Cpu) {
    adapt(c, gal_request_shape_a_entry)
}

fn gal_request_shape_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(gal_request_shape(c, this)?))
}

/// The two state slots the gallery calls after it made `+0x8fc` point at another cell: slot
/// 0x140 (no arguments), then slot 0x108 with `arg`; `v0` is the second call's.
pub fn gal_select_current(c: &mut Cpu, this: u64, arg: u64) -> R<u64> {
    wcall(c, this, 0x140, &[])?;
    wcall(c, this, 0x108, &[arg])
}
/// `cFEStateRewardGallery_PollShapeLoad(this)` (0x1cff10): until the shape data is registered
/// (flags bit 3), ask the shape manager whether the load finished; when it did, register the
/// shape's textures (`RegisterTextures(this, data)`), release the shape (handle back to -1),
/// set bit 3 and clear bit 2, and, when the pages are laid out (bit 1), make the first cell the
/// current one and refresh (slots 0x140 and 0x108). `v0` is 1 (already registered), 0, or the
/// last slot call's result.
pub fn gal_poll_shape(c: &mut Cpu, this: u64) -> R<u64> {
    if (rd(c, this, GAL_FLAGS) as u32 >> 3) & 1 != 0 {
        return Ok(1);
    }
    let manager = gal_shape_manager(c);
    let character = rd(c, this, GAL_CHARACTER);
    let handle = rd(c, this, GAL_SHAPE);
    if call(c, GAL_SHAPE_READY, &[manager, character, handle])? == 0 {
        return Ok(0);
    }
    let handle = rd(c, this, GAL_SHAPE);
    let character = rd(c, this, GAL_CHARACTER);
    let data = call(c, GAL_SHAPE_DATA, &[manager, character, handle])?;
    call(c, GAL_REGISTER_TEXTURES, &[this, data])?;
    let character = rd(c, this, GAL_CHARACTER);
    let handle = rd(c, this, GAL_SHAPE);
    call(c, GAL_SHAPE_RELEASE, &[manager, character, handle])?;
    let flags = sx((rd(c, this, GAL_FLAGS) as u32 & !4) | 8);
    wr(c, this, GAL_SHAPE, u64::MAX);
    wr(c, this, GAL_FLAGS, flags);
    if (flags as u32 >> 1) & 1 == 0 {
        return Ok(0);
    }
    let first = rd(c, this, GAL_CELLS);
    wr(c, this, GAL_CURRENT, first);
    gal_select_current(c, this, 0)
}
pub fn gal_poll_shape_a(c: &mut Cpu) {
    adapt(c, gal_poll_shape_a_entry)
}

fn gal_poll_shape_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(gal_poll_shape(c, this)?))
}

/// `cFEStateRewardGallery_RegisterTextures(this, data)` (0x1cfff8): take the texture table of a
/// shape data block: no data clears the count; otherwise the count (`data+8`) is stored at
/// `+0x78` and each entry gets its name (`0x3b3d00(data, index, entry)`, NUL at byte 4) and the
/// handle the render context's slot 0x170 answers for the entry's texture
/// (`data + *(data+0x14+8*index)`; `a3 = 0`, `t0 = 1`, `t1 = -1`). The table count is read again
/// after every entry. Returns `None` when the old body leaves `v0` as the caller had it (no
/// data), otherwise the `v0` it leaves: the count (not positive) or 0.
pub fn gal_register_textures(c: &mut Cpu, this: u64, data: u64) -> R<Option<u64>> {
    if data == 0 {
        wr(c, this, GAL_TEX_COUNT, 0);
        return Ok(None);
    }
    let count = rd(c, data, 0x08);
    wr(c, this, GAL_TEX_COUNT, count);
    if (count as i64) <= 0 {
        return Ok(Some(count));
    }
    let mut index: i32 = 0;
    loop {
        let entry = addi(
            this,
            GAL_TEXTURES.wrapping_add(GAL_TEX_STRIDE.wrapping_mul(index as u32)) as i32,
        );
        call(c, GAL_TEXTURE_NAME, &[data, sx(index as u32), entry])?;
        c.sb(at(entry, 4), 0);
        let render = gpw(c, GAL_GP_RENDER);
        let offset = rd(
            c,
            data,
            0x14u32.wrapping_add(8u32.wrapping_mul(index as u32)),
        );
        let handle = vcall(
            c,
            render,
            GAL_RENDER_VTABLE,
            0x170,
            &[addi(data, offset as i32), entry, 0, 1, u64::MAX],
        )?;
        wr(c, entry, GAL_TEX_HANDLE, handle);
        index = index.wrapping_add(1);
        if (index as i64) >= (rd(c, this, GAL_TEX_COUNT) as i64) {
            return Ok(Some(0));
        }
    }
}
pub fn gal_register_textures_a(c: &mut Cpu) {
    adapt(c, gal_register_textures_a_entry)
}

fn gal_register_textures_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let data = a.d(1);
    Ok(gal_register_textures(c, this, data)?.map_or(Out::VOID, Out::raw))
}
/// `cFEStateRewardGallery_ReleaseTextures(this)` (0x1d00c0): release every registered texture
/// (the render context's slot 0x190 for a non-negative handle), reset the entry (handle -1,
/// name NUL), release the shape handle (`+0x8ec`, when not negative) at the shape manager and
/// clear flags bit 3. The count and the render context are read again after each entry. `v0` is
/// the new flags word.
pub fn gal_release_textures(c: &mut Cpu, this: u64) -> R<u64> {
    if (rd(c, this, GAL_TEX_COUNT) as i64) > 0 {
        let mut index: i32 = 0;
        loop {
            let entry = GAL_TEXTURES.wrapping_add(GAL_TEX_STRIDE.wrapping_mul(index as u32));
            let handle = rd(c, this, entry + GAL_TEX_HANDLE);
            let render = gpw(c, GAL_GP_RENDER);
            if (handle as i64) >= 0 {
                vcall(c, render, GAL_RENDER_VTABLE, 0x190, &[handle])?;
            }
            wr(c, this, entry + GAL_TEX_HANDLE, u64::MAX);
            c.sb(at(this, entry), 0);
            index = index.wrapping_add(1);
            if (index as i64) >= (rd(c, this, GAL_TEX_COUNT) as i64) {
                break;
            }
        }
    }
    let handle = rd(c, this, GAL_SHAPE);
    if (handle as i64) >= 0 {
        let character = rd(c, this, GAL_CHARACTER);
        let manager = gal_shape_manager(c);
        call(c, GAL_SHAPE_RELEASE, &[manager, character, handle])?;
        wr(c, this, GAL_SHAPE, u64::MAX);
    }
    let flags = sx(rd(c, this, GAL_FLAGS) as u32 & !8);
    wr(c, this, GAL_FLAGS, flags);
    Ok(flags)
}
pub fn gal_release_textures_a(c: &mut Cpu) {
    adapt(c, gal_release_textures_a_entry)
}

fn gal_release_textures_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(gal_release_textures(c, this)?))
}

/// `cFEStateRewardGallery_InitPages(this)` (0x1d0180): ask the rewards interface (interface 0xd
/// of the back end) whether the reward file is ready: not ready sets flags bit 0 and clears bit
/// 1 and resets the file (`v0` = the reset call's); ready sets bit 1 and clears bit 0, has the
/// state fill its reward list (slot 0xe0, which sets the count at `+0x68`) and stores the page
/// count `(count + cols - 1) / cols` at `+0x60` (`v0` = that quotient; a zero `cols` divides as
/// the old body does: the MIPS `div` result without the trap).
pub fn gal_init_pages(c: &mut Cpu, this: u64) -> R<u64> {
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let rewards = call(c, BE_GET_INTERFACE, &[instance, 0xd])?;
    let ready = call(c, GAL_LAYOUT_READY, &[rewards])?;
    let flags = rd(c, this, GAL_FLAGS) as u32;
    if ready == 0 {
        wr(c, this, GAL_FLAGS, sx((flags & !2) | 1));
        return call(c, GAL_LAYOUT_RESET, &[rewards]);
    }
    wr(c, this, GAL_FLAGS, sx((flags & !1) | 2));
    wcall(c, this, 0xe0, &[])?;
    let cols = rd(c, this, GAL_COLS);
    let count = rd(c, this, GAL_COUNT);
    let last = addi(add32(count, cols as u32), -1);
    let (pages, _) = gal_div(last, cols);
    wr(c, this, GAL_PAGES, pages);
    Ok(pages)
}
pub fn gal_init_pages_a(c: &mut Cpu) {
    adapt(c, gal_init_pages_a_entry)
}

fn gal_init_pages_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(gal_init_pages(c, this)?))
}

/// `cFEStateRewardGallery_OnActivate(this)` (0x1cf168): when the first cell (`+0x924`) and the
/// selection bar (`+0x8f8`) exist, store the difference of their world positions (the bar's
/// minus the cell's, PS2 FPU subtraction) at `+0x70`/`+0x74`; reset the page; when the shape
/// data is registered (flags bit 3) and the pages are laid out (bit 1) make the first cell the
/// current one (unless one is set) and refresh (slots 0x140, then 0x108 with a1 = 0). `v0` is 0
/// or the last slot's result.
pub fn gal_on_activate(c: &mut Cpu, this: u64) -> R<u64> {
    let first = rd(c, this, GAL_CELLS);
    if first != 0 {
        // The two world positions are the owned results of `UIObject_GetWorldPosition`.
        let cell = ssx3_game_ui::uithing::ui_object_get_world_position_value(c, first as u32);
        let bar = rd(c, this, GAL_W_BAR);
        if bar != 0 {
            let bar_position =
                ssx3_game_ui::uithing::ui_object_get_world_position_value(c, bar as u32);
            let y = crate::ps2f::FpuF32(bar_position[1]) - crate::ps2f::FpuF32(cell[1]);
            let x = crate::ps2f::FpuF32(bar_position[0]) - crate::ps2f::FpuF32(cell[0]);
            wr(c, this, GAL_DELTA_Y, y.0 as u64);
            wr(c, this, GAL_DELTA_X, x.0 as u64);
        }
    }
    let flags = rd(c, this, GAL_FLAGS) as u32;
    wr(c, this, GAL_PAGE, 0);
    if (flags >> 3) & 1 == 0 || (flags >> 1) & 1 == 0 {
        return Ok(0);
    }
    if rd(c, this, GAL_CURRENT) == 0 {
        let cell = rd(c, this, GAL_CELLS);
        wr(c, this, GAL_CURRENT, cell);
    }
    gal_select_current(c, this, 0)
}
pub fn gal_on_activate_a(c: &mut Cpu) {
    adapt(c, gal_on_activate_a_entry)
}

fn gal_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(gal_on_activate(c, this)?))
}

/// The screen the gallery creates (the `.rodata` name hashed by `StrHash`).
pub const GAL_SCREEN_NAME: u32 = la(0x0046_0000, 0x6d88);

/// `cFEStateRewardGallery_Init(this)` (0x1cf0b0): create the gallery's screen from the engine
/// (`*(this+0x10)`, read before the hash call) and start it at frame 0, store it at `+0x40`,
/// clear the 180 texture entries (name NUL, handle -1) and the count, lay out the pages
/// (`InitPages`) and, unless the shape data is already registered (flags bit 3), request the
/// shape load. `v0` is 1 when it was registered, else the request's result.
pub fn gal_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[GAL_SCREEN_NAME as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    for slot in 0..GAL_TEX_SLOTS {
        let entry = GAL_TEXTURES + GAL_TEX_STRIDE * slot;
        c.sb(at(this, entry), 0);
        wr(c, this, entry + GAL_TEX_HANDLE, u64::MAX);
    }
    wr(c, this, GAL_TEX_COUNT, 0);
    call(c, GAL_INIT_PAGES, &[this])?;
    if (rd(c, this, GAL_FLAGS) as u32 >> 3) & 1 != 0 {
        return Ok(1);
    }
    call(c, GAL_REQUEST_SHAPE, &[this])
}
pub fn gal_init_a(c: &mut Cpu) {
    adapt(c, gal_init_a_entry)
}

fn gal_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(gal_init(c, this)?))
}

/// The fields the constructor clears (after the vtable, the slot and the constants), in the old
/// body's order; the cell and frame tables are cleared after them.
pub const GAL_CTOR_ZERO: [u32; 19] = [
    GAL_FLAGS,
    GAL_PAGE,
    GAL_W_MENU,
    GAL_W_BAR,
    GAL_DELTA_X,
    GAL_DELTA_Y,
    GAL_CURRENT,
    GAL_W_HELP,
    GAL_W_PAGE,
    GAL_W_NAME,
    GAL_W_COST,
    GAL_W_HAVE,
    GAL_W_NUM,
    GAL_W_MAX,
    GAL_W_UP,
    GAL_W_DOWN,
    GAL_COUNT,
    GAL_COUNT_2,
    GAL_TEX_COUNT,
];

/// The rider class the gallery shows for a character record (`BENewPlayerInt` record field
/// +0x27c): 0x11 and 0x12 give 1, 0x13 and 0x14 give 2, 0x15 gives 3, anything else 1 (the old
/// body's five-entry jump table with its out-of-range default).
pub fn gal_rider_class(record: u64) -> u64 {
    match (record as u32).wrapping_sub(0x11) {
        2 | 3 => 2,
        4 => 3,
        _ => 1,
    }
}

/// `cFEStateRewardGallery_ctor(this, a1, a2, a3, t0)` (0x1ceea0): the `UIState` base constructor
/// gets the incoming `(this, a1, a2, a3)`; state id 0x2f, the gallery vtable, the player slot
/// (the signed low byte of `a2`), the pad mask the engine's first module answers for the slot,
/// the fifth argument (`t0`, the reward kind), 4 rows of 8 columns, the shape handle -2 and every
/// widget/count field cleared; the character and (for a nonzero `a3`) the rider class come from
/// the back end's player interface (interface 1: character by slot, profile by slot, record
/// field +0x27c; its slot 0x10 at `+0xc` runs next), and the money from the economy interface
/// (0xb). Returns `this`.
pub fn gal_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64, t0: u64) -> R<u64> {
    let slot = (a2 as u8 as i8) as i64 as u64;
    call(c, UISTATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, GAL_STATE_ID, 0x2f);
    wr(c, this, VTABLE, GAL_VTABLE as u64);
    c.sb(at(this, GAL_SLOT), slot);
    let engine = rd(c, this, ENGINE);
    let first = c.lw(at(engine, 0));
    let mask = call(c, GAL_PAD_MASK_FN, &[first, slot])?;
    c.sb(at(this, GAL_PAD_MASK), mask);
    wr(c, this, GAL_KIND, t0);
    wr(c, this, GAL_ROWS, 4);
    wr(c, this, GAL_COLS, 8);
    wr(c, this, GAL_SHAPE, 0xffff_ffff_ffff_fffe);
    for field in GAL_CTOR_ZERO {
        wr(c, this, field, 0);
    }
    for row in 0..4u32 {
        for word in 0..8u32 {
            wr(c, this, GAL_CELLS + GAL_ROW_STRIDE * row + 4 * word, 0);
            wr(c, this, GAL_FRAMES + GAL_ROW_STRIDE * row + 4 * word, 0);
        }
    }
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let player = call(c, BE_GET_INTERFACE, &[instance, 1])?;
    let slot_now = c.lb(at(this, GAL_SLOT));
    let character = call(c, GAL_CHAR_BY_SLOT, &[player, slot_now])?;
    wr(c, this, GAL_CHARACTER, character);
    let class = if a3 == 0 {
        u64::MAX
    } else {
        let slot_now = c.lb(at(this, GAL_SLOT));
        let profile = call(c, GAL_PROFILE_BY_SLOT, &[slot_now])?;
        let record = call(c, GAL_RECORD_FIELD, &[player, profile])?;
        gal_rider_class(record)
    };
    wr(c, this, GAL_CLASS, class);
    vcall(c, player, 0x0c, 0x10, &[])?;
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let economy = call(c, BE_GET_INTERFACE, &[instance, 0xb])?;
    let slot_now = c.lb(at(this, GAL_SLOT));
    let character = rd(c, this, GAL_CHARACTER);
    let money = call(c, GAL_MONEY_FN, &[economy, slot_now, character])?;
    wr(c, this, GAL_MONEY, money);
    Ok(this)
}
pub fn gal_ctor_a(c: &mut Cpu) {
    adapt(c, gal_ctor_a_entry)
}

fn gal_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    let t0 = a.d(4);
    Ok(Out::raw(gal_ctor(c, this, a1, a2, a3, t0)?))
}

/// The screen name the cancel path hashes (`.rodata`).
pub const GAL_BACK_NAME: u32 = la(0x0046_0000, -0x23a0);

/// Slot 0x10 of the sound player at `sound` (its vtable pointer is at `+0`) with sound id `id`;
/// the old body then leaves `v0 = 1` whatever the call answered.
pub fn gal_sound(c: &mut Cpu, sound: u64, id: u64) -> R<u64> {
    vcall(c, sound, 0, 0x10, &[id])?;
    Ok(1)
}

/// The cancel path of the input handler: play sound 3, hide every cell widget, start the
/// screen's "go back" thread (`StrHash(name)` looked up in the screen, then played with a2 = 1) and
/// ask the engine's front-end module (vtable pointer at `+4`, slot 0x28, with this state and
/// "rider class not negative") for the next state, which the state manager switches to.
pub fn gal_input_back(c: &mut Cpu, this: u64, sound: u64) -> R<u64> {
    vcall(c, sound, 0, 0x10, &[3])?;
    for row in 0..4u32 {
        for col in 0..8u32 {
            let item = c.lw(at(this, GAL_CELLS + GAL_ROW_STRIDE * row + 4 * col));
            if item != 0 {
                // The widget itself stays live in a2 (as in the old body's register use).
                wcall(c, item, SET_VISIBLE, &[0, item])?;
            }
        }
    }
    let hash = call(c, STR_HASH, &[GAL_BACK_NAME as u64])?;
    let screen = rd(c, this, SCREEN);
    let value = call(c, GAL_LOOKUP_VALUE, &[screen, hash])?;
    let screen = rd(c, this, SCREEN);
    call(c, START_SCREEN, &[screen, value, 1])?;
    let engine = rd(c, this, ENGINE);
    let module = c.lw(at(engine, 0));
    let class = rd(c, this, GAL_CLASS) as u32;
    // a3 carries the module itself (the base the receiver is adjusted from).
    let state = vcall(c, module, 4, 0x28, &[this, ((!class) >> 31) as u64, module])?;
    let engine = rd(c, this, ENGINE);
    call(c, GAL_SWITCH_STATE, &[addi(engine, 0x18), state])?;
    Ok(1)
}

/// The select path with the reward at `index` (`page * cols + current index`): slot 0x130 says
/// whether it is owned (kind 8 plays sound 4, anything else sound 6 and slot 0xf8); when not,
/// a negative rider class plays sound 4, otherwise the item record's price (slots 0x110, 0x118)
/// and class (0x120) must fit the rider class and the money (sound 4 if not, else sound 6 and
/// slot 0x100). Always returns 1.
pub fn gal_input_select(c: &mut Cpu, this: u64, sound: u64, index: u64) -> R<u64> {
    if wcall(c, this, 0x130, &[index])? != 0 {
        if rd(c, this, GAL_KIND) == 8 {
            return gal_sound(c, sound, 4);
        }
        vcall(c, sound, 0, 0x10, &[6])?;
        wcall(c, this, 0xf8, &[index])?;
        return Ok(1);
    }
    if (rd(c, this, GAL_CLASS) as i64) < 0 {
        return gal_sound(c, sound, 4);
    }
    let item = wcall(c, this, 0x110, &[index])?;
    let class = rd(c, this, GAL_CLASS);
    if class != wcall(c, this, 0x120, &[item])? {
        return gal_sound(c, sound, 4);
    }
    let price = wcall(c, this, 0x118, &[item])?;
    if (rd(c, this, GAL_MONEY) as i64) < (price as i64) {
        return gal_sound(c, sound, 4);
    }
    vcall(c, sound, 0, 0x10, &[6])?;
    wcall(c, this, 0x100, &[index])?;
    Ok(1)
}

/// The cursor moved to `(row, col)` on `page`: clamp the absolute index to the last reward, and,
/// unless nothing changed (same index inside the page and same page: sound 4), store the page,
/// make the cell at (index / cols, index % cols) of the page current, refresh (slots 0x140,
/// 0x108 with the absolute index) and play sound 2 when the input says up/down, else sound 1.
pub fn gal_input_moved(
    c: &mut Cpu,
    this: u64,
    input: u64,
    sound: u64,
    old_index: u64,
    row: u64,
    col: u64,
    page: u64,
) -> R<u64> {
    let cols = rd(c, this, GAL_COLS);
    let count = rd(c, this, GAL_COUNT);
    let first = mul32(page, cols as u32);
    let mut target = add32(add32(mul32(row, cols as u32), col as u32), first as u32);
    if !((target as i64) < (count as i64)) {
        target = addi(count, -1);
    }
    let local = sx((target as u32).wrapping_sub(first as u32));
    if old_index == local && page == rd(c, this, GAL_PAGE) {
        return gal_sound(c, sound, 4);
    }
    let (lo, hi) = gal_div(local, cols);
    wr(c, this, GAL_PAGE, page);
    let slot = (lo as u32) << 5;
    let cell = rd(
        c,
        this,
        GAL_CELLS.wrapping_add(slot.wrapping_add((hi as u32) << 2)),
    );
    wr(c, this, GAL_CURRENT, cell);
    gal_select_current(c, this, target)?;
    if wcall(c, input, 0x88, &[])? != 0 || wcall(c, input, 0x90, &[])? != 0 {
        gal_sound(c, sound, 2)
    } else {
        gal_sound(c, sound, 1)
    }
}

/// `cFEStateRewardGallery_HandleInput(this, input)` (0x1cf270): the sound player is the
/// engine's (`*(this+0x10)+0x14`) or the default at `gp + 0x2968`. Cancel (input slot 0x30) goes
/// back; select (slot 0x28) buys/opens the current reward; the other queries move the cursor
/// (0x98 column - 1, 0xa0 column + 1, 0x88 row - 1, 0x90 row + 1, 0xd8 page - rows (wrapping to the
/// last page), 0xc8 page + rows (wrapping to 0)); a cursor move updates the current cell.
/// Returns 0 when nothing moved, else 1.
pub fn gal_handle_input(c: &mut Cpu, this: u64, input: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let player = rd(c, engine, 0x14);
    let sound = if player != 0 {
        player
    } else {
        sx(gp_at(c, 0x2968))
    };
    if wcall(c, input, 0x30, &[])? != 0 {
        return gal_input_back(c, this, sound);
    }
    let current = rd(c, this, GAL_CURRENT);
    let old_index = if current != 0 {
        rd(c, current, GAL_WIDGET_INDEX)
    } else {
        0
    };
    let cols = rd(c, this, GAL_COLS);
    let (lo, hi) = gal_div(old_index, cols);
    let (mut row, mut col) = (lo, hi);
    let mut page = rd(c, this, GAL_PAGE);
    let mut moved = false;
    if wcall(c, input, 0x28, &[])? != 0 {
        let page_now = rd(c, this, GAL_PAGE);
        let cols = rd(c, this, GAL_COLS);
        let count = rd(c, this, GAL_COUNT);
        let index = add32(mul32(page_now, cols as u32), old_index as u32);
        if (count as i64) <= 0 {
            return gal_sound(c, sound, 4);
        }
        return gal_input_select(c, this, sound, index);
    }
    if wcall(c, input, 0x98, &[])? != 0 {
        moved = true;
        col = addi(col, -1);
        if (col as i64) < 0 {
            col = addi(rd(c, this, GAL_COLS), -1);
        }
    } else if wcall(c, input, 0xa0, &[])? != 0 {
        let cols = rd(c, this, GAL_COLS);
        col = addi(col, 1);
        moved = true;
        if !((col as i64) < (cols as i64)) {
            col = 0;
        } else {
            let page_now = rd(c, this, GAL_PAGE);
            let count = rd(c, this, GAL_COUNT);
            let index = add32(mul32(add32(page_now, row as u32), cols as u32), col as u32);
            if !((index as i64) < (count as i64)) {
                col = 0;
            }
        }
    } else if wcall(c, input, 0x88, &[])? != 0 {
        moved = true;
        row = addi(row, -1);
        if (row as i64) < 0 {
            row = addi(rd(c, this, GAL_ROWS), -1);
        }
    } else if wcall(c, input, 0x90, &[])? != 0 {
        let rows = rd(c, this, GAL_ROWS);
        row = addi(row, 1);
        moved = true;
        if !((row as i64) < (rows as i64)) {
            row = 0;
        } else {
            let page_now = rd(c, this, GAL_PAGE);
            let pages = rd(c, this, GAL_PAGES);
            if (pages as i64) < (add32(page_now, row as u32) as i64) {
                row = 0;
            }
        }
    } else if wcall(c, input, 0xd8, &[])? != 0 {
        let rows = rd(c, this, GAL_ROWS);
        page = add32(page, (rows as u32).wrapping_neg());
        moved = true;
        if (page as i64) < 0 {
            let pages = rd(c, this, GAL_PAGES);
            let (lo, _) = gal_div(addi(pages, -1), rows);
            page = mul32(lo, rows as u32);
        }
    } else if wcall(c, input, 0xc8, &[])? != 0 {
        let rows = rd(c, this, GAL_ROWS);
        moved = true;
        page = add32(page, rows as u32);
        if !((page as i64) < (rd(c, this, GAL_PAGES) as i64)) {
            page = 0;
        }
    }
    if !moved {
        return Ok(0);
    }
    gal_input_moved(c, this, input, sound, old_index, row, col, page)
}
pub fn gal_handle_input_a(c: &mut Cpu) {
    adapt(c, gal_handle_input_a_entry)
}

fn gal_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(gal_handle_input(c, this, input)?))
}

/// The names `OnWidgetCreated` tests the new widget's name hash against, in the old body's order
/// (`.rodata` strings hashed by `StrHash`): `helptext`, `arrow_up`, `arrow_down`, `orange select
/// bar`, `max_rewards`, `num_rewards`, `slash`, `Menu0000`, `Poster icon`, `screentitle`,
/// `Page of text`, `reward name colon`, `reward name`, `reward cost`, `you have amount`.
pub const GAL_WIDGET_NAMES: [u32; 15] = [
    la(0x0046_0000, 0x0488),
    la(0x0046_0000, 0x6da0),
    la(0x0046_0000, 0x6db0),
    la(0x0046_0000, 0x6dc0),
    la(0x0046_0000, 0x6dd8),
    la(0x0046_0000, 0x6de8),
    la(0x004a_0000, 0x1ee8),
    la(0x0046_0000, -0x2470),
    la(0x0046_0000, 0x6df8),
    la(0x0046_0000, 0x6e60),
    la(0x0046_0000, 0x6ee8),
    la(0x0046_0000, 0x6ef8),
    la(0x0046_0000, 0x6f10),
    la(0x0046_0000, 0x6f20),
    la(0x0046_0000, 0x6f30),
];
/// The icon texture names (`poster icon`, `trading card icon`, `art icon`, `video icon`,
/// `toys icon`) for reward kinds 3 to 7.
pub const GAL_ICON_NAMES: [u32; 5] = [
    la(0x0046_0000, 0x6e08),
    la(0x0046_0000, 0x6e18),
    la(0x0046_0000, 0x6e30),
    la(0x0046_0000, 0x6e40),
    la(0x0046_0000, 0x6e50),
];
/// The screen title string ids for reward kinds 3 to 8.
pub const GAL_TITLE_IDS: [u32; 6] = [
    la(0x0046_0000, 0x6e70),
    la(0x0046_0000, 0x6e88),
    la(0x0046_0000, 0x6ea0),
    la(0x0046_0000, 0x6eb0),
    la(0x0046_0000, 0x6ec0),
    la(0x0046_0000, 0x6ed0),
];
/// The "reward name:" label string ids for reward kinds 3 to 8.
pub const GAL_COLON_IDS: [u32; 6] = [
    la(0x0046_0000, 0x6210),
    la(0x0046_0000, 0x6228),
    la(0x0046_0000, 0x6240),
    la(0x0046_0000, 0x6258),
    la(0x0046_0000, 0x6270),
    la(0x0046_0000, 0x6288),
];
/// `"%d"`, the empty string and `"/"`.
pub const GAL_FMT_INT: u32 = la(0x004a_0000, 0x12c0);
pub const GAL_EMPTY: u32 = la(0x004a_0000, 0x1408);
pub const GAL_SLASH: u32 = la(0x004a_0000, 0x1ef0);
/// The name tables of the cell widgets (`ic_<row>_<col>`) and of their frames (`bg_<row>_<col>`):
/// four rows of eight string pointers.
pub const GAL_CELL_NAMES: u32 = 0x0044_1440;
pub const GAL_FRAME_NAMES: u32 = 0x0044_14c0;
/// The widget fields set for the poster icon: its texture and the reward id.
pub const GAL_WIDGET_TEXTURE: u32 = 0x7c;
pub const GAL_WIDGET_REWARD: u32 = 0x78;

/// `StrHash(name)` then `SET_STRING_ID(widget, hash)`: the label of a widget from a string id.
pub fn gal_text_id(c: &mut Cpu, widget: u64, name: u32) -> R<u64> {
    let hash = call(c, STR_HASH, &[name as u64])?;
    call(c, SET_STRING_ID, &[widget, hash])
}

/// A counter text: the widget is kept at `this+field`, `sprintf(buffer, "%d", *(this +
/// count_field))` into a 0x20-byte scratch (the old frame gave 0x20 bytes below its saved
/// registers), and the widget's text set from it.
pub fn gal_count_text(c: &mut Cpu, this: u64, widget: u64, field: u32, count_field: u32) -> R<u64> {
    wr(c, this, field, widget);
    lend(c, 0x20, |c, buffer| -> R<_> {
        let count = rd(c, this, count_field);
        call(c, SPRINTF, &[sx(buffer), GAL_FMT_INT as u64, count])?;
        let target = rd(c, this, field);
        call(c, SET_STRING, &[target, sx(buffer)])
    })
}

/// The named widget number `which` of `GAL_WIDGET_NAMES` was created (`hash` is the `StrHash`
/// answer that matched, the `v0` of the branches that make no further call).
pub fn gal_named_widget(c: &mut Cpu, this: u64, widget: u64, which: usize, hash: u64) -> R<u64> {
    match which {
        0 => {
            wr(c, this, GAL_W_HELP, widget);
            wcall(c, widget, SET_VISIBLE, &[0])
        }
        1 => {
            wr(c, this, GAL_W_UP, widget);
            Ok(hash)
        }
        2 => {
            wr(c, this, GAL_W_DOWN, widget);
            Ok(hash)
        }
        3 => {
            wr(c, this, GAL_W_BAR, widget);
            wcall(c, widget, SET_VISIBLE, &[0])
        }
        4 => gal_count_text(c, this, widget, GAL_W_MAX, GAL_COUNT),
        5 => gal_count_text(c, this, widget, GAL_W_NUM, GAL_COUNT_2),
        6 => call(c, SET_STRING, &[widget, GAL_SLASH as u64]),
        7 => {
            wr(c, this, GAL_W_MENU, widget);
            Ok(hash)
        }
        8 => {
            // The poster icon: the texture of the reward kind's icon name looked up in the
            // engine's template list (`engine + 0x58`); no reward id yet (-1). Kinds outside 3..=7
            // leave `v0 = 0x460000`.
            let slot = (rd(c, this, GAL_KIND) as u32).wrapping_sub(3);
            if slot >= 5 {
                return Ok(0x0046_0000);
            }
            let ui = rd(c, this, ENGINE);
            let name = call(c, STR_HASH, &[GAL_ICON_NAMES[slot as usize] as u64])?;
            let texture = call(c, GAL_FIND_TEXTURE, &[addi(ui, 0x58), name])?;
            wr(c, widget, GAL_WIDGET_TEXTURE, texture);
            wr(c, widget, GAL_WIDGET_REWARD, u64::MAX);
            Ok(texture)
        }
        9 => {
            // The screen title from the reward kind; outside 3..=8 `v0 = 0x460000`.
            let slot = (rd(c, this, GAL_KIND) as u32).wrapping_sub(3);
            if slot >= 6 {
                return Ok(0x0046_0000);
            }
            gal_text_id(c, widget, GAL_TITLE_IDS[slot as usize])
        }
        10 => {
            wr(c, this, GAL_W_PAGE, widget);
            call(c, SET_STRING, &[widget, GAL_EMPTY as u64])
        }
        11 => {
            // The "name:" label of the reward kind; outside 3..=8 `v0` is the 8 the last
            // comparison left.
            let kind = rd(c, this, GAL_KIND);
            let slot = (kind as u32).wrapping_sub(3);
            if !(3..=8).contains(&kind) {
                return Ok(8);
            }
            gal_text_id(c, widget, GAL_COLON_IDS[slot as usize])
        }
        12 => {
            wr(c, this, GAL_W_NAME, widget);
            call(c, SET_STRING, &[widget, GAL_EMPTY as u64])
        }
        13 => {
            wr(c, this, GAL_W_COST, widget);
            call(c, SET_STRING, &[widget, GAL_EMPTY as u64])
        }
        _ => {
            wr(c, this, GAL_W_HAVE, widget);
            wcall(c, this, 0x158, &[])
        }
    }
}

/// No named widget matched: look for the cell (`ic_<row>_<col>`) or frame (`bg_<row>_<col>`) of
/// the page. A cell gets its reward index `row * cols + col`, is hidden (slot 0x48, a1 = 0) and
/// stored in the cell table; a frame is stored first and then hidden. Rows and columns are read
/// again as the old body does; `v0` is the (not positive) row count or 0.
pub fn gal_cell_widget(c: &mut Cpu, this: u64, widget: u64, hash: u64) -> R<u64> {
    let rows = rd(c, this, GAL_ROWS);
    if (rows as i64) <= 0 {
        return Ok(rows);
    }
    let mut row: i32 = 0;
    let mut cols = rd(c, this, GAL_COLS);
    loop {
        let next = row.wrapping_add(1);
        if (cols as i64) > 0 {
            let row_off = (row as u32) << 5;
            let mut col: i32 = 0;
            loop {
                let col_off = 4u32.wrapping_mul(col as u32);
                let cell_name = c.lw(GAL_CELL_NAMES.wrapping_add(row_off).wrapping_add(col_off));
                if call(c, STR_HASH, &[cell_name])? == hash {
                    let cols_now = rd(c, this, GAL_COLS);
                    let index = add32(mul32(row as u32 as u64, cols_now as u32), col as u32);
                    wr(c, widget, GAL_WIDGET_INDEX, index);
                    wcall(c, widget, SET_VISIBLE, &[0])?;
                    wr(
                        c,
                        this,
                        GAL_CELLS.wrapping_add(row_off).wrapping_add(col_off),
                        widget,
                    );
                } else {
                    let frame_name =
                        c.lw(GAL_FRAME_NAMES.wrapping_add(row_off).wrapping_add(col_off));
                    if call(c, STR_HASH, &[frame_name])? == hash {
                        wr(
                            c,
                            this,
                            GAL_FRAMES.wrapping_add(row_off).wrapping_add(col_off),
                            widget,
                        );
                        wcall(c, widget, SET_VISIBLE, &[0])?;
                    }
                }
                cols = rd(c, this, GAL_COLS);
                col = col.wrapping_add(1);
                if !((col as i64) < (cols as i64)) {
                    break;
                }
            }
        }
        let rows = rd(c, this, GAL_ROWS);
        if !((next as i64) < (rows as i64)) {
            return Ok(0);
        }
        row = next;
        cols = rd(c, this, GAL_COLS);
    }
}

/// `cFEStateRewardGallery_OnWidgetCreated(this, widget)` (0x1cf820): called for every widget of
/// the screen as it is created. The widget's name hash (`+0x38`, read once) is compared with the
/// hash of each of the fifteen names of `GAL_WIDGET_NAMES` in turn (a `StrHash` call per name); the
/// first match records the widget in the state and sets its text/texture/visibility; no match
/// falls through to the cell and frame tables. `v0` is the last call's result or the constant the
/// old body leaves per path (the matching hash, 0x460000, 8, the row count, 0).
pub fn gal_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let hash = rd(c, widget, GAL_WIDGET_HASH);
    for (which, name) in GAL_WIDGET_NAMES.iter().enumerate() {
        let answer = call(c, STR_HASH, &[*name as u64])?;
        if hash == answer {
            return gal_named_widget(c, this, widget, which, answer);
        }
    }
    gal_cell_widget(c, this, widget, hash)
}
pub fn gal_on_widget_created_a(c: &mut Cpu) {
    adapt(c, gal_on_widget_created_a_entry)
}

fn gal_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(gal_on_widget_created(c, this, widget)?))
}

// =============================================================================================
// Part 4
/// `cFEStateRewardGallery` (second half) and `cFEStateRewardGalleryConceptArts`: the fields of
/// the state object these functions read and write (the object keeps its layout: the other
/// gallery methods and the register-level callers still read it).
/// The player pad byte (`lb`), the flags word (bit 1: pages laid out, bit 3: shape data
/// registered), the reward category, the sub category, the player's cash.
pub const GALB_PAD: u32 = 0x44;
pub const GALB_FLAGS: u32 = 0x48;
pub const GALB_KIND: u32 = 0x4c;
pub const GALB_SUB: u32 = 0x50;
pub const GALB_CASH: u32 = 0x54;
/// Visible rows, columns, total rows ("pages"), the first visible row, and the two counters.
pub const GALB_ROWS: u32 = 0x58;
pub const GALB_COLS: u32 = 0x5c;
pub const GALB_PAGES: u32 = 0x60;
pub const GALB_SCROLL: u32 = 0x64;
pub const GALB_COUNT: u32 = 0x68;
pub const GALB_COUNT_2: u32 = 0x6c;
/// The offset added to a cell's world position to place the selection bar.
pub const GALB_OFFSET_X: u32 = 0x70;
pub const GALB_OFFSET_Y: u32 = 0x74;
/// The remembered state of the selected group (negative: none).
pub const GALB_SELECTED: u32 = 0x8f0;
/// Child widgets: selection bar, current cell, help text, page text, name text, description
/// text, cash text, the two counter texts, the scroll arrows.
pub const GALB_BAR: u32 = 0x8f8;
pub const GALB_CURRENT: u32 = 0x8fc;
pub const GALB_HELP: u32 = 0x900;
pub const GALB_PAGE_TEXT: u32 = 0x904;
pub const GALB_NAME_TEXT: u32 = 0x908;
pub const GALB_DESC_TEXT: u32 = 0x90c;
pub const GALB_CASH_TEXT: u32 = 0x910;
pub const GALB_COUNT_TEXT: u32 = 0x914;
pub const GALB_COUNT2_TEXT: u32 = 0x918;
pub const GALB_UP: u32 = 0x91c;
pub const GALB_DOWN: u32 = 0x920;
/// Four rows of eight cell widget pointers; the frame widget of a cell is `GALB_FRAME_DELTA`
/// bytes behind its slot.
pub const GALB_CELLS: u32 = 0x924;
pub const GALB_FRAME_DELTA: u32 = 0x80;
/// The reward table: the base pointer of the reward records (`+0xa24`) and 100 record
/// pointers (`+0xa28`).
pub const GALB_TABLE_BASE: u32 = 0xa24;
pub const GALB_TABLE: u32 = 0xa28;
pub const GALB_TABLE_ENTRIES: u32 = 100;
/// A cell widget's reward id, texture handle, item index and world position (x, y, z).
pub const GALB_W_INDEX: u32 = 0x18;
pub const GALB_W_POSITION: u32 = 0x44;
pub const GALB_W_POSITION_Z: u32 = 0x4c;
pub const GALB_W_REWARD: u32 = 0x78;
pub const GALB_W_TEXTURE: u32 = 0x7c;

/// Virtual slots of the gallery states (byte offsets into the table behind `+8`) and of the
/// cell widgets.
pub const GALB_V_REWARD: u32 = 0xd0;
pub const GALB_V_TEXTURE: u32 = 0xd8;
pub const GALB_V_LOAD: u32 = 0xe0;
pub const GALB_V_HELP: u32 = 0x108;
pub const GALB_V_ITEM: u32 = 0x110;
pub const GALB_V_PRICE: u32 = 0x118;
pub const GALB_V_STATE: u32 = 0x120;
pub const GALB_V_NAME: u32 = 0x128;
pub const GALB_V_OWNED: u32 = 0x130;
pub const GALB_V_ROW: u32 = 0x138;
pub const GALB_V_PAGE: u32 = 0x140;
pub const GALB_V_PAGE_TEXT: u32 = 0x148;
pub const GALB_V_ITEM_INFO: u32 = 0x150;
pub const GALB_V_CASH_TEXT: u32 = 0x158;
pub const GALB_V_COUNT_TEXT: u32 = 0x160;
pub const GALB_V_SELECTION: u32 = 0x168;
pub const GALB_V_ARROWS: u32 = 0x170;
pub const GALB_V_CELL_ICON: u32 = 0x58;

/// Callees by address (the old bodies call them through the call table).
pub const GALB_FIND_TEXTURE: u32 = 0x001c_fdd0;
pub const GALB_REWARD_COUNT: u32 = 0x0015_72f0;
pub const GALB_REWARDS_FILE: u32 = 0x0015_a478;
pub const GALB_REWARDS_READY: u32 = 0x0015_6a38;
pub const GALB_IS_OWNED: u32 = 0x0015_7468;
pub const GALB_PURCHASE: u32 = 0x0015_7f20;
pub const GALB_GET_CASH: u32 = 0x0015_0928;
pub const GALB_FORMAT_CASH: u32 = 0x0019_8af0;
pub const GALB_OPERATOR_NEW: u32 = 0x0031_7d70;
pub const GALB_PUSH_STATE: u32 = 0x0039_f290;
pub const GALB_LOOKUP_TEXTURE: u32 = 0x0039_8380;
pub const GALB_FORMAT_WIDE: u32 = 0x002c_26d0;
/// The empty string (`D_004A1408`) and the `"%d"` format (`D_004A12C0`).
pub const GALB_EMPTY: u32 = la(0x004a_0000, 0x1408);
pub const GALB_FMT_INT: u32 = la(0x004a_0000, 0x12c0);

/// The quotient (`lo`) of the MIPS `div` of two words: a zero divisor gives +1 for a negative
/// and -1 otherwise dividend (the old bodies carry on without the break the compiled code has
/// there), `i32::MIN / -1` wraps.
pub fn galb_quotient(n: u64, d: u64) -> u64 {
    let n = n as i32;
    let d = d as i32;
    let q = if d == 0 {
        if n < 0 { 1 } else { -1 }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    };
    sx(q as u32)
}
/// The icon sheet of the concept arts: the string at 0x4670c8 (`lui v0, 0x46; addiu v0, v0,
/// 0x70c8`).
pub const GALB_ICON_PATH: u32 = la(0x0046_0000, 0x70c8);

/// `cFEStateRewardGalleryConceptArts_GetIconPath()` (0x1d14c8): the constant path; no
/// argument is read.
pub fn galb_icon_path() -> u64 {
    sx(GALB_ICON_PATH)
}
const_adapter!(galb_icon_path_a, galb_icon_path);
/// `cFEStateRewardGalleryConceptArts_ClearItemFlags(this)` (0x1d15c0): clears the item counter
/// (`+0x68`), the record base (`+0xa24`) and the 100 record pointers (`+0xa28..+0xbb4`, last
/// first). `v0` is where the pointer walk ended (`this + 0xa24`, a 32-bit sum).
pub fn galb_ca_clear_item_flags(c: &mut Cpu, this: u64) -> u64 {
    wr(c, this, GALB_COUNT, 0);
    wr(c, this, GALB_TABLE_BASE, 0);
    for entry in (0..GALB_TABLE_ENTRIES).rev() {
        wr(c, this, GALB_TABLE + 4 * entry, 0);
    }
    addi(this, GALB_TABLE_BASE as i32)
}
pub fn galb_ca_clear_item_flags_a(c: &mut Cpu) {
    adapt(c, galb_ca_clear_item_flags_a_entry)
}

fn galb_ca_clear_item_flags_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(galb_ca_clear_item_flags(c, this)))
}

/// `cFEStateRewardGalleryConceptArts_v26(this, slot)` (0x1d14d8, virtual slot 0xd0): the
/// texture handle of table slot `slot`. The first four characters of the record's name (the
/// string pointer at `+8` of the record at `this + 0xa28 + 4 * slot`) are copied to a
/// five-byte scratch string (`strncpy(buffer, name, 4)`, NUL at byte 4, the old frame's
/// `sp+0`) and `FindTextureByName(this, buffer)` answers; `v0` is its result. The slot index
/// is a 32-bit word (`slot << 2` wraps).
pub fn galb_ca_v26(c: &mut Cpu, this: u64, slot: u64) -> R<u64> {
    let record_slot = add32(this, (slot as u32) << 2);
    let record = rd(c, record_slot, GALB_TABLE);
    let name = rd(c, record, 8);
    // `strncpy(buffer, name, 4)` natively: up to four characters, a NUL ends the copy (the rest
    // of the four bytes is zero-padded), then the NUL at byte 4. The buffer is lent to the one
    // `FindTextureByName` call, which only reads it.
    let mut text = [0u8; 5];
    for (i, byte) in text.iter_mut().take(4).enumerate() {
        *byte = c.lbu(at(name, i as u32)) as u8;
        if *byte == 0 {
            break;
        }
    }
    lend(c, 0x10, |c, buffer| -> R<_> {
        for (i, byte) in text.into_iter().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), byte as u64);
        }
        call(c, GALB_FIND_TEXTURE, &[this, sx(buffer)])
    })
}
pub fn galb_ca_v26_a(c: &mut Cpu) {
    adapt(c, galb_ca_v26_a_entry)
}

fn galb_ca_v26_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let slot = a.d(1);
    Ok(Out::raw(galb_ca_v26(c, this, slot)?))
}

/// `cFEStateRewardGallery_ctor` (0x1ceea0), the base constructor.
pub const GALB_GALLERY_CTOR: u32 = 0x001c_eea0;
/// The vtable the concept arts constructor leaves behind (`D_00469F48`).
pub const GALB_CA_VTABLE: u32 = la(0x0047_0000, -0x60b8);

/// `cFEStateRewardGalleryConceptArts_ctor(this, a1, a2, a3)` (0x1d1460): the gallery base
/// constructor gets `(this, a1, sign-extended low byte of a2, a3, 5)` (the pad byte; `a1`/`a3`
/// are the incoming whole registers, `t0 = 5` the fifth argument), then the record base is
/// cleared, the concept arts vtable stored and the 100 record pointers cleared (last first);
/// returns `this` (`move v0, s0`, the whole register).
pub fn galb_ca_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let pad = sx((((a2 as u32) << 24) as i32 >> 24) as u32);
    call(c, GALB_GALLERY_CTOR, &[this, a1, pad, a3, 5])?;
    wr(c, this, GALB_TABLE_BASE, 0);
    wr(c, this, VTABLE, GALB_CA_VTABLE as u64);
    for entry in (0..GALB_TABLE_ENTRIES).rev() {
        wr(c, this, GALB_TABLE + 4 * entry, 0);
    }
    Ok(this)
}
pub fn galb_ca_ctor_a(c: &mut Cpu) {
    adapt(c, galb_ca_ctor_a_entry)
}

fn galb_ca_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(galb_ca_ctor(c, this, a1, a2, a3)?))
}

/// `cFEStateRewardGalleryConceptArts_InitButtons(this)` (0x1d1528, virtual slot 0xe0): lay the
/// reward records of the rewards file out in the table. Ask the back end's rewards interface
/// (interface 0xd) for the number of rewards, reset the counter (`+0x68`), take the rewards
/// file (`0x15a478`) and store its record base (`file + 0x1c`) at `+0xa24`; then for each of
/// the rewards, `table[count] = base + 16 * i` and the counter counts up (it is read and
/// written through the object every round). No reward (not positive as a whole register)
/// leaves `v0` = the file pointer; otherwise `v0` is the address of the last table slot
/// written (`this + 0xa28 + 4 * count`, a 32-bit sum).
pub fn galb_ca_init_buttons(c: &mut Cpu, this: u64) -> R<u64> {
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let rewards = call(c, BE_GET_INTERFACE, &[instance, 0xd])?;
    let total = call(c, GALB_REWARD_COUNT, &[rewards])?;
    wr(c, this, GALB_COUNT, 0);
    let file = call(c, GALB_REWARDS_FILE, &[])?;
    let base = rd(c, file, 0x1c);
    wr(c, this, GALB_TABLE_BASE, base);
    if (total as i64) <= 0 {
        return Ok(file);
    }
    let table = addi(this, GALB_TABLE as i32);
    let mut index = 0u64;
    loop {
        let count = rd(c, this, GALB_COUNT);
        let offset = sx((index as u32) << 4);
        let base = rd(c, this, GALB_TABLE_BASE);
        index = addi(index, 1);
        let slot = add32(table, (count as u32) << 2);
        let more = (index as i64) < (total as i64);
        wr(c, slot, 0, add32(base, offset as u32));
        wr(c, this, GALB_COUNT, addi(count, 1));
        if !more {
            return Ok(slot);
        }
    }
}
pub fn galb_ca_init_buttons_a(c: &mut Cpu) {
    adapt(c, galb_ca_init_buttons_a_entry)
}

fn galb_ca_init_buttons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(galb_ca_init_buttons(c, this)?))
}

/// `cFEStateRewardGallery_IsItemOwned(this, item)` (0x1d05f0, virtual slot 0x130): ask the
/// rewards interface (interface 0xd of the back end) whether the player's `item` of this
/// state's category (`+0x4c`) and sub category (`+0x50`) is owned, for the state's pad byte
/// (`+0x44`, signed): `IsItemOwned(rewards, pad, sub, kind, item)` (`item` is the fifth
/// argument, `t0`); `v0` is its answer. The fields are read after the interface lookups.
pub fn galb_is_item_owned(c: &mut Cpu, this: u64, item: u64) -> R<u64> {
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let rewards = call(c, BE_GET_INTERFACE, &[instance, 0xd])?;
    let kind = rd(c, this, GALB_KIND);
    let pad = c.lb(at(this, GALB_PAD));
    let sub = rd(c, this, GALB_SUB);
    call(c, GALB_IS_OWNED, &[rewards, pad, sub, kind, item])
}
pub fn galb_is_item_owned_a(c: &mut Cpu) {
    adapt(c, galb_is_item_owned_a_entry)
}

fn galb_is_item_owned_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(galb_is_item_owned(c, this, item)?))
}

/// `cFEStateRewardGallery_UpdateCashText(this)` (0x1d0e78, virtual slot 0x158): show the
/// player's cash (`+0x54`) in the cash text (`+0x910`): `SetString(text, FormatCash(cash))`
/// (the text pointer is read again after the formatting call). Without a text nothing is
/// called and `v0` is 0 (the loaded pointer); otherwise `v0` is `SetString`'s answer.
pub fn galb_update_cash_text(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, GALB_CASH_TEXT) == 0 {
        return Ok(0);
    }
    let cash = rd(c, this, GALB_CASH);
    let text = call(c, GALB_FORMAT_CASH, &[cash])?;
    let widget = rd(c, this, GALB_CASH_TEXT);
    call(c, SET_STRING, &[widget, text])
}
pub fn galb_update_cash_text_a(c: &mut Cpu) {
    adapt(c, galb_update_cash_text_a_entry)
}

fn galb_update_cash_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(galb_update_cash_text(c, this)?))
}

/// `sprintf(buffer, "%d", *(this + count_field))` into a 0x20-byte scratch (the old frame gave
/// 0x20 bytes below its saved registers), then `SetString(*(this + text_field), buffer)` (the
/// text pointer is read after the formatting call); returns `SetString`'s answer.
pub fn galb_count_text(c: &mut Cpu, this: u64, text_field: u32, count_field: u32) -> R<u64> {
    lend(c, 0x20, |c, buffer| -> R<_> {
        let count = rd(c, this, count_field);
        call(c, SPRINTF, &[sx(buffer), GALB_FMT_INT as u64, count])?;
        let widget = rd(c, this, text_field);
        call(c, SET_STRING, &[widget, sx(buffer)])
    })
}

/// `cFEStateRewardGallery_UpdateCountText(this)` (0x1d0eb8, virtual slot 0x160): the two
/// counters as text: the text at `+0x918` shows the counter at `+0x6c`, then the text at
/// `+0x914` shows the counter at `+0x68` (each only when its text widget exists; the second
/// widget is read after the first one's calls). `v0` is 0 when the second text is missing, else
/// the last `SetString`'s answer.
pub fn galb_update_count_text(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, GALB_COUNT2_TEXT) != 0 {
        galb_count_text(c, this, GALB_COUNT2_TEXT, GALB_COUNT_2)?;
    }
    if rd(c, this, GALB_COUNT_TEXT) == 0 {
        return Ok(0);
    }
    galb_count_text(c, this, GALB_COUNT_TEXT, GALB_COUNT)
}
pub fn galb_update_count_text_a(c: &mut Cpu) {
    adapt(c, galb_update_count_text_a_entry)
}

fn galb_update_count_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(galb_update_count_text(c, this)?))
}

/// `cFEStateRewardGallery_UpdateScrollArrows(this)` (0x1d10a8, virtual slot 0x170): show the up
/// arrow (`+0x91c`) while the view is scrolled (`0 < +0x64`) and the down arrow (`+0x920`)
/// while rows remain below (`(+0x64 + +0x58) < +0x60`, the sum a 32-bit word), as `SetVisible`
/// calls (widget slot 0x48). The up arrow's call carries the widget in `a2`; the down arrow's
/// call carries its table pointer in `a2`, the row total in `a3` and the widget in `t0` (loaded
/// words the old body had live). Each widget pointer is read when its turn comes (the up
/// arrow's call comes first). `v0` is whatever the last call left (or the caller's `v0` when
/// neither arrow exists).
pub fn galb_update_scroll_arrows(c: &mut Cpu, this: u64) -> R<()> {
    let up = rd(c, this, GALB_UP);
    if up != 0 {
        let scroll = rd(c, this, GALB_SCROLL);
        let shown = (0i64 < (scroll as i64)) as u64;
        wcall(c, up, SET_VISIBLE, &[shown, up])?;
    }
    let down = rd(c, this, GALB_DOWN);
    if down != 0 {
        let table = rd(c, down, VTABLE);
        let scroll = rd(c, this, GALB_SCROLL);
        let rows = rd(c, this, GALB_ROWS);
        let pages = rd(c, this, GALB_PAGES);
        let shown = ((add32(scroll, rows as u32) as i64) < (pages as i64)) as u64;
        wcall(c, down, SET_VISIBLE, &[shown, table, pages, down])?;
    }
    Ok(())
}
pub fn galb_update_scroll_arrows_a(c: &mut Cpu) {
    adapt(c, galb_update_scroll_arrows_a_entry)
}

fn galb_update_scroll_arrows_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    galb_update_scroll_arrows(c, this)?;
    Ok(Out::VOID)
}

/// `cFEStateRewardGallery_UpdateItemInfo(this)` (0x1d0d30, virtual slot 0x150): the name text
/// (`+0x908`) and description text (`+0x90c`) of the current cell (`+0x8fc`). No current cell:
/// both texts (when they exist) are set to the empty string. Otherwise the item index is
/// `scroll * cols + the cell's item index` (a signed 32-bit product and sum), the item comes
/// from slot 0x110 (`a1` = the index, `a2` = the cell's item index word), the name text shows
/// slot 0x128's string for it, and the description shows the price (slot 0x118, whole-register
/// signed compare) as formatted cash when it is positive and the item is not owned (slot 0x130
/// of the index), else the empty string; no description text: `v0` = 0. Every text pointer is
/// read again where the old body read it (after the calls). Returns the `v0` the old body
/// leaves: the last call's answer, 0 for the missing description text, `None` when no call was
/// made (the caller's `v0`).
pub fn galb_update_item_info(c: &mut Cpu, this: u64) -> R<Option<u64>> {
    let empty = GALB_EMPTY as u64;
    let current = rd(c, this, GALB_CURRENT);
    if current == 0 {
        let mut last = None;
        let name = rd(c, this, GALB_NAME_TEXT);
        if name != 0 {
            last = Some(call(c, SET_STRING, &[name, empty])?);
        }
        let description = rd(c, this, GALB_DESC_TEXT);
        if description != 0 {
            last = Some(call(c, SET_STRING, &[description, empty])?);
        }
        return Ok(last);
    }
    let cols = rd(c, this, GALB_COLS);
    let scroll = rd(c, this, GALB_SCROLL);
    let item_index = rd(c, current, GALB_W_INDEX);
    let index = add32(mul32(scroll, cols as u32), item_index as u32);
    let item = wcall(c, this, GALB_V_ITEM, &[index, item_index])?;
    if rd(c, this, GALB_NAME_TEXT) != 0 {
        let name = wcall(c, this, GALB_V_NAME, &[item])?;
        let widget = rd(c, this, GALB_NAME_TEXT);
        call(c, SET_STRING, &[widget, name])?;
    }
    if rd(c, this, GALB_DESC_TEXT) == 0 {
        return Ok(Some(0));
    }
    let price = wcall(c, this, GALB_V_PRICE, &[item])?;
    let text = if (price as i64) <= 0 || wcall(c, this, GALB_V_OWNED, &[index])? != 0 {
        empty
    } else {
        call(c, GALB_FORMAT_CASH, &[price])?
    };
    let widget = rd(c, this, GALB_DESC_TEXT);
    call(c, SET_STRING, &[widget, text]).map(Some)
}

/// The adapter leaves `v0` alone when the typed body answers `None` (no call was made).
pub fn galb_update_item_info_a(c: &mut Cpu) {
    adapt(c, galb_update_item_info_a_entry)
}

fn galb_update_item_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(galb_update_item_info(c, this)?.map_or(Out::VOID, Out::raw))
}
/// The argument `cFEStateRewardGallery_UpdateSelection` hands the cell widgets' slot 0x58
/// (`D_004C6808`).
pub const GALB_CELL_ICON_ARG: u32 = la(0x004c_0000, 0x6808);

/// `cFEStateRewardGallery_UpdateSelection(this)` (0x1d0f30, virtual slot 0x168): place the
/// selection bar (`+0x8f8`) on the current cell (`+0x8fc`) and refresh the cell's icon.
/// With a bar: no current cell hides it (slot 0x48, `a1 = 0`, `a2` = the bar); else the world
/// positions of the cell (callee-written scratch `A`) and of the bar (`B`, both
/// `UIObject_GetWorldPosition(object, out)`, the first call also carries the bar in `a2`) give
/// the bar's local position `(A.x + offset.x, A.y + offset.y, B.z)` (PS2 FPU adds), stored with
/// an unaligned doubleword store at `+0x44` and the word at `+0x4c`, and the bar is shown
/// (slot 0x48, `a1 = 1`, `a2` = the bar). Then, with a current cell (read again): its index is
/// `scroll * cols + the cell's item index`; when slot 0x130 says it is owned the cell gets slot
/// 0xd0's reward id (non-negative: stored at `+0x78`, texture `+0x7c` cleared) or slot 0xd8's
/// texture (stored at `+0x7c`, reward id -1); finally the cell's slot 0x58 is called with
/// `D_004C6808` (`a2` = the cell). `v0` is whatever the last call left.
pub fn galb_update_selection(c: &mut Cpu, this: u64) -> R<()> {
    let bar = rd(c, this, GALB_BAR);
    let mut current = rd(c, this, GALB_CURRENT);
    if bar != 0 {
        if current == 0 {
            wcall(c, bar, SET_VISIBLE, &[0, bar])?;
        } else {
            // The world positions are the owned results of `UIObject_GetWorldPosition`
            // (the old first call also carried the bar in `a2`, which the callee never reads).
            let cell = ssx3_game_ui::uithing::ui_object_get_world_position_value(c, current as u32);
            let bar_now = rd(c, this, GALB_BAR);
            let bar_position =
                ssx3_game_ui::uithing::ui_object_get_world_position_value(c, bar_now as u32);
            let y = crate::ps2f::FpuF32(cell[1])
                + crate::ps2f::FpuF32(rd(c, this, GALB_OFFSET_Y) as u32);
            let x = crate::ps2f::FpuF32(cell[0])
                + crate::ps2f::FpuF32(rd(c, this, GALB_OFFSET_X) as u32);
            let z = bar_position[2] as u64;
            let bar_ptr = rd(c, this, GALB_BAR);
            store64(
                c,
                at(bar_ptr, GALB_W_POSITION),
                (y.0 as u64) << 32 | x.0 as u64,
            );
            wr(c, bar_ptr, GALB_W_POSITION_Z, z);
            let shown = rd(c, this, GALB_BAR);
            wcall(c, shown, SET_VISIBLE, &[1, shown])?;
        }
        current = rd(c, this, GALB_CURRENT);
    }
    if current == 0 {
        return Ok(());
    }
    let cols = rd(c, this, GALB_COLS);
    let scroll = rd(c, this, GALB_SCROLL);
    let item_index = rd(c, current, GALB_W_INDEX);
    let index = add32(mul32(scroll, cols as u32), item_index as u32);
    if wcall(c, this, GALB_V_OWNED, &[index, item_index])? != 0 {
        let reward = wcall(c, this, GALB_V_REWARD, &[index])?;
        if (reward as i64) >= 0 {
            let cell = rd(c, this, GALB_CURRENT);
            wr(c, cell, GALB_W_REWARD, reward);
            wr(c, cell, GALB_W_TEXTURE, 0);
        } else {
            let texture = wcall(c, this, GALB_V_TEXTURE, &[index])?;
            let cell = rd(c, this, GALB_CURRENT);
            wr(c, cell, GALB_W_TEXTURE, texture);
            wr(c, cell, GALB_W_REWARD, u64::MAX);
        }
    }
    let cell = rd(c, this, GALB_CURRENT);
    wcall(
        c,
        cell,
        GALB_V_CELL_ICON,
        &[GALB_CELL_ICON_ARG as u64, cell],
    )?;
    Ok(())
}
pub fn galb_update_selection_a(c: &mut Cpu) {
    adapt(c, galb_update_selection_a_entry)
}

fn galb_update_selection_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    galb_update_selection(c, this)?;
    Ok(Out::VOID)
}

/// `cFEStateRewardGallery_RefreshPage(this)` (0x1d0b00, virtual slot 0x140): refresh every
/// visible row (slot 0x138 with the row index, while the row index is below the visible row
/// count at `+0x58`, a signed word read again after each call; none when it is not positive),
/// then the scroll arrows (slot 0x170), the selection (0x168), the counter texts (0x160), the
/// page text (0x148) and the item info (0x150), each with `a0` only; `v0` is the last call's.
pub fn galb_refresh_page(c: &mut Cpu, this: u64) -> R<u64> {
    if (rd(c, this, GALB_ROWS) as i64) > 0 {
        let mut row = 0u64;
        loop {
            wcall(c, this, GALB_V_ROW, &[row])?;
            row = addi(row, 1);
            if (row as i64) >= (rd(c, this, GALB_ROWS) as i64) {
                break;
            }
        }
    }
    wcall(c, this, GALB_V_ARROWS, &[])?;
    wcall(c, this, GALB_V_SELECTION, &[])?;
    wcall(c, this, GALB_V_COUNT_TEXT, &[])?;
    wcall(c, this, GALB_V_PAGE_TEXT, &[])?;
    wcall(c, this, GALB_V_ITEM_INFO, &[])
}
pub fn galb_refresh_page_a(c: &mut Cpu) {
    adapt(c, galb_refresh_page_a_entry)
}

fn galb_refresh_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(galb_refresh_page(c, this)?))
}

/// The text key of the page counter (`kT_OVRCMNPageOf`) and the names of the two shoulder
/// button widgets (`R1_ps2`, `L1_ps2`).
pub const GALB_PAGE_OF: u32 = la(0x0046_0000, 0x7060);
pub const GALB_R1: u32 = la(0x004a_0000, 0x1ef8);
pub const GALB_L1: u32 = la(0x004a_0000, 0x1f00);
/// The text provider chain: `*(*(*(screen + 0xd0) + 0x10) + 0x10)` is an object whose method
/// table (behind `+4`) answers a format string for a text key (slot 0x20, the key hash in `a1`).
pub const GALB_SCREEN_STEP: u32 = 0xd0;
pub const GALB_STEP_NEXT: u32 = 0x10;
pub const GALB_TEXTS_TABLE: u32 = 0x04;
pub const GALB_TEXTS_GET: u32 = 0x20;

/// `cFEStateRewardGallery_UpdatePageText(this)` (0x1d0bc8, virtual slot 0x148): the "page X of
/// Y" text of the page text widget (`+0x904`, none: `v0` = 0 and nothing else). The format
/// comes from the text provider behind the screen (table and delta read before the key hash
/// call, the method word after it; no provider or no format: the widget gets the empty
/// string). The page count is `(total + rows - 1) / rows` and the current page
/// `(scroll + rows - 1) / rows + 1` with the machine's `div` (a zero `rows` divides without
/// the trap); the text is formatted into a 0xd0-byte scratch (the old frame gave 0xd0 bytes) by
/// `0x2c26d0(buffer, format, current, pages)` and set with `0x3a0e90`; then the `R1_ps2` and
/// `L1_ps2` widgets (when found) are shown for two or more pages (slot 0x48 with `a1` = the
/// flag, `a2` = the widget). `v0` is the last call's answer (0 for a missing last widget).
pub fn galb_update_page_text(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, GALB_PAGE_TEXT) == 0 {
        return Ok(0);
    }
    let screen = rd(c, this, SCREEN);
    let step = rd(c, screen, GALB_SCREEN_STEP);
    let next = rd(c, step, GALB_STEP_NEXT);
    let texts = rd(c, next, GALB_STEP_NEXT);
    let mut format = 0;
    if texts != 0 {
        let table = rd(c, texts, GALB_TEXTS_TABLE);
        let delta = c.lh(at(table, GALB_TEXTS_GET));
        let receiver = add32(texts, delta as u32);
        let key = call(c, STR_HASH, &[sx(GALB_PAGE_OF)])?;
        let method = rd(c, table, GALB_TEXTS_GET + 4);
        format = call(c, method as u32, &[receiver, key])?;
    }
    if format == 0 {
        let widget = rd(c, this, GALB_PAGE_TEXT);
        return call(c, SET_STRING, &[widget, GALB_EMPTY as u64]);
    }
    let rows = rd(c, this, GALB_ROWS);
    let total = rd(c, this, GALB_PAGES);
    let scroll = rd(c, this, GALB_SCROLL);
    let pages = galb_quotient(addi(add32(total, rows as u32), -1), rows);
    let current = addi(galb_quotient(addi(add32(scroll, rows as u32), -1), rows), 1);
    lend(c, 0xd0, |c, buffer| -> R<_> {
        call(c, GALB_FORMAT_WIDE, &[sx(buffer), format, current, pages])?;
        let widget = rd(c, this, GALB_PAGE_TEXT);
        call(c, SET_TEXT_BUFFER, &[widget, sx(buffer)])
    })?;
    let several = ((pages as i64) >= 2) as u64;
    let right = find_named(c, this, GALB_R1 as u64)?;
    if right != 0 {
        wcall(c, right, SET_VISIBLE, &[several, right])?;
    }
    let left = find_named(c, this, GALB_L1 as u64)?;
    if left == 0 {
        return Ok(left);
    }
    wcall(c, left, SET_VISIBLE, &[several, left])
}
pub fn galb_update_page_text_a(c: &mut Cpu) {
    adapt(c, galb_update_page_text_a_entry)
}

fn galb_update_page_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(galb_update_page_text(c, this)?))
}

/// `cFEStateRewardGallery_CheckRewardsReady(this)` (0x1d0238, called from `Update`): once the
/// rewards are known (flags bit 1) nothing is done and `v0` = 1. Otherwise ask the rewards
/// interface (interface 0xd) whether the reward file is ready (not ready: `v0` = 0); ready:
/// flags bit 0 cleared and bit 1 set, the state fills its reward list (slot 0xe0, `a1` = the
/// table pointer), the page count `(count + cols - 1) / cols` (machine `div`; the flags word is
/// read again after the call) is stored at `+0x60` and is `v0` unless the shape data is
/// registered (flags bit 3): then the first cell (`+0x924`) becomes the current one (`+0x8fc`)
/// and the page is refreshed (slot 0x140, then slot 0x108 with `a1` = 0): `v0` is the last
/// call's.
pub fn galb_check_rewards_ready(c: &mut Cpu, this: u64) -> R<u64> {
    let flags = rd(c, this, GALB_FLAGS);
    if (flags as u32 >> 1) & 1 != 0 {
        return Ok(1);
    }
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let rewards = call(c, BE_GET_INTERFACE, &[instance, 0xd])?;
    let ready = call(c, GALB_REWARDS_READY, &[rewards])?;
    if ready == 0 {
        return Ok(ready);
    }
    let flags = rd(c, this, GALB_FLAGS);
    let table = rd(c, this, VTABLE);
    wr(c, this, GALB_FLAGS, (flags & !1) | 2);
    wcall(c, this, GALB_V_LOAD, &[table])?;
    let cols = rd(c, this, GALB_COLS);
    let count = rd(c, this, GALB_COUNT);
    let flags = rd(c, this, GALB_FLAGS);
    let pages = galb_quotient(addi(add32(count, cols as u32), -1), cols);
    wr(c, this, GALB_PAGES, pages);
    if (flags as u32 >> 3) & 1 == 0 {
        return Ok(pages);
    }
    let first = rd(c, this, GALB_CELLS);
    wr(c, this, GALB_CURRENT, first);
    wcall(c, this, GALB_V_PAGE, &[])?;
    wcall(c, this, GALB_V_HELP, &[0])
}
pub fn galb_check_rewards_ready_a(c: &mut Cpu) {
    adapt(c, galb_check_rewards_ready_a_entry)
}

fn galb_check_rewards_ready_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(galb_check_rewards_ready(c, this)?))
}

/// `cFEStateRewardGallery_PurchaseItem(this, item)` (0x1d0320): buy `item` for the player: the
/// rewards interface (interface 0xd) gets `Purchase(rewards, pad, sub, kind, item, 1)` (`item`
/// and the constant 1 in `t0`/`t1`; pad is the signed byte at `+0x44`), the economy interface
/// (interface 0xb) answers the remaining cash `GetCash(economy, pad, sub)` which is stored at
/// `+0x54`, then the item info (slot 0x150), the help text (0x108, `a1` = the item), the cash
/// text (0x158) and the selection (0x168) are refreshed; `v0` is the last call's.
pub fn galb_purchase_item(c: &mut Cpu, this: u64, item: u64) -> R<u64> {
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let rewards = call(c, BE_GET_INTERFACE, &[instance, 0xd])?;
    let kind = rd(c, this, GALB_KIND);
    let sub = rd(c, this, GALB_SUB);
    let pad = c.lb(at(this, GALB_PAD));
    call(c, GALB_PURCHASE, &[rewards, pad, sub, kind, item, 1])?;
    let instance = call(c, BE_GET_INSTANCE, &[])?;
    let economy = call(c, BE_GET_INTERFACE, &[instance, 0xb])?;
    let sub = rd(c, this, GALB_SUB);
    let pad = c.lb(at(this, GALB_PAD));
    let cash = call(c, GALB_GET_CASH, &[economy, pad, sub])?;
    wr(c, this, GALB_CASH, cash);
    wcall(c, this, GALB_V_ITEM_INFO, &[])?;
    wcall(c, this, GALB_V_HELP, &[item])?;
    wcall(c, this, GALB_V_CASH_TEXT, &[])?;
    wcall(c, this, GALB_V_SELECTION, &[])
}
pub fn galb_purchase_item_a(c: &mut Cpu) {
    adapt(c, galb_purchase_item_a_entry)
}

fn galb_purchase_item_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(galb_purchase_item(c, this, item)?))
}

/// The names the preview reward and video player states are allocated under
/// (`cFEStatePreviewReward`, `cFEStateVideoPlayer`) and their constructors/methods.
pub const GALB_PREVIEW_NAME: u32 = la(0x0046_0000, 0x6f78);
pub const GALB_VIDEO_NAME: u32 = la(0x0046_0000, 0x01d8);
pub const GALB_PREVIEW_CTOR: u32 = 0x001d_1aa0;
pub const GALB_PREVIEW_SET_ITEM: u32 = 0x001d_20d8;
pub const GALB_VIDEO_CTOR: u32 = 0x001d_22f0;
pub const GALB_VIDEO_SET_MOVIE: u32 = 0x001d_2598;

/// `cFEStateRewardGallery_ViewItem(this, a1, a2, a3)` (0x1d03f8): open the viewer state for the
/// current item. The item comes from slot 0x110 which gets the incoming `a1..a3` as they came
/// (the old body never sets them: the index the caller has live). Category 6 (video) allocates
/// a `cFEStateVideoPlayer` (0x280 bytes, constructed with `(memory, engine, this, pad)`) and
/// gives it the item's movie (`item + 4`, `a2` = 0); categories 3, 4, 5 and 7 allocate a
/// `cFEStatePreviewReward` (0x78 bytes) and give it `SetItem(state, kind (read again), item)`;
/// other categories open nothing (`v0` = 1 below 3, 7 above 7, signed compares of the word).
/// A non-null state is pushed on the engine's state manager (`engine + 0x18`); `v0` is the
/// push's answer, else the last call's (the state setup's).
pub fn galb_view_item(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let item = wcall(c, this, GALB_V_ITEM, &[a1, a2, a3])?;
    let kind = rd(c, this, GALB_KIND) as u32 as i32;
    let state;
    let mut result;
    if kind == 6 {
        let memory = call(c, GALB_OPERATOR_NEW, &[0x280, GALB_VIDEO_NAME as u64, 0, 0])?;
        let engine = rd(c, this, ENGINE);
        let pad = c.lb(at(this, GALB_PAD));
        state = call(c, GALB_VIDEO_CTOR, &[memory, engine, this, pad])?;
        let movie = rd(c, item, 4);
        result = call(c, GALB_VIDEO_SET_MOVIE, &[state, movie, 0])?;
    } else if (3..=5).contains(&kind) || kind == 7 {
        let memory = call(
            c,
            GALB_OPERATOR_NEW,
            &[0x78, GALB_PREVIEW_NAME as u64, 0, 0],
        )?;
        let engine = rd(c, this, ENGINE);
        let pad = c.lb(at(this, GALB_PAD));
        state = call(c, GALB_PREVIEW_CTOR, &[memory, engine, this, pad])?;
        let kind = rd(c, this, GALB_KIND);
        result = call(c, GALB_PREVIEW_SET_ITEM, &[state, kind, item])?;
    } else {
        return Ok(if kind < 3 { 1 } else { 7 });
    }
    if state != 0 {
        let engine = rd(c, this, ENGINE);
        result = call(c, GALB_PUSH_STATE, &[addi(engine, 0x18), state])?;
    }
    Ok(result)
}
pub fn galb_view_item_a(c: &mut Cpu) {
    adapt(c, galb_view_item_a_entry)
}

fn galb_view_item_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(galb_view_item(c, this, a1, a2, a3)?))
}

/// The name the buy popup is allocated under (`cUIStateBuyPopup`) and its constructor and
/// parameter setter.
pub const GALB_BUY_POPUP_NAME: u32 = la(0x0046_0000, 0x0790);
pub const GALB_BUY_POPUP_CTOR: u32 = 0x001c_aba8;
pub const GALB_BUY_POPUP_PARAMS: u32 = 0x001c_aa18;

/// `cFEStateRewardGallery_OpenBuyPopup(this, a1, a2, a3)` (0x1d0510): ask for the item (slot
/// 0x110 gets the incoming `a1..a3` as they came: the old body never sets them), allocate a
/// `cUIStateBuyPopup` (0x70 bytes, constructed with `(memory, engine, this, pad)`), give the
/// popup's parameter block (`popup + 0x48`) the category (`+0x4c`), the item's name (slot
/// 0x128) and price (slot 0x118) and the player's cash (`+0x54`, in `t0`) and push the popup on
/// the engine's state manager (`engine + 0x18`); `v0` is the push's answer. The category and
/// cash are read after the slot calls.
pub fn galb_open_buy_popup(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let item = wcall(c, this, GALB_V_ITEM, &[a1, a2, a3])?;
    let memory = call(
        c,
        GALB_OPERATOR_NEW,
        &[0x70, GALB_BUY_POPUP_NAME as u64, 0, 0],
    )?;
    let pad = c.lb(at(this, GALB_PAD));
    let engine = rd(c, this, ENGINE);
    let popup = call(c, GALB_BUY_POPUP_CTOR, &[memory, engine, this, pad])?;
    let name = wcall(c, this, GALB_V_NAME, &[item])?;
    let price = wcall(c, this, GALB_V_PRICE, &[item])?;
    let cash = rd(c, this, GALB_CASH);
    let kind = rd(c, this, GALB_KIND);
    call(
        c,
        GALB_BUY_POPUP_PARAMS,
        &[addi(popup, 0x48), kind, name, price, cash],
    )?;
    let engine = rd(c, this, ENGINE);
    call(c, GALB_PUSH_STATE, &[addi(engine, 0x18), popup])
}
pub fn galb_open_buy_popup_a(c: &mut Cpu) {
    adapt(c, galb_open_buy_popup_a_entry)
}

fn galb_open_buy_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(galb_open_buy_popup(c, this, a1, a2, a3)?))
}

/// The help keys the help text is set to (`kT_129HELP...`).
pub const GALB_HELP_SELECT_CHEAT: u32 = la(0x0046_0000, 0x6f90);
pub const GALB_HELP_PEAK1: u32 = la(0x0046_0000, 0x6fb0);
pub const GALB_HELP_PEAK2: u32 = la(0x0046_0000, 0x6fc8);
pub const GALB_HELP_PEAK3: u32 = la(0x0046_0000, 0x6fe0);
pub const GALB_HELP_BUY_ITEM: u32 = la(0x0046_0000, 0x6ff8);
pub const GALB_HELP_SAVE_CASH: u32 = la(0x0046_0000, 0x0958);
pub const GALB_HELP_BUY_CTM: u32 = la(0x0046_0000, 0x7010);
pub const GALB_HELP_VIEW_ITEM: u32 = la(0x0046_0000, 0x7028);

/// The help key for a not-owned item whose selection state is `state`: no remembered group
/// (negative `+0x8f0`, read here) is the "buy in the career" key; the remembered group's own
/// items (whole-register equality) ask for the price (slot 0x118): not enough cash is the "save
/// cash" key, else "buy item"; other states name the peak that unlocks them (1, 2, else 3).
fn galb_help_state_key(c: &mut Cpu, this: u64, item: u64, state: u64) -> R<u64> {
    let selected = rd(c, this, GALB_SELECTED);
    if (selected as i64) < 0 {
        return Ok(GALB_HELP_BUY_CTM as u64);
    }
    let key = if state == selected {
        let price = wcall(c, this, GALB_V_PRICE, &[item])?;
        let cash = rd(c, this, GALB_CASH);
        if (cash as i64) < (price as i64) {
            GALB_HELP_SAVE_CASH
        } else {
            GALB_HELP_BUY_ITEM
        }
    } else if state == 1 {
        GALB_HELP_PEAK1
    } else if state == 2 {
        GALB_HELP_PEAK2
    } else {
        GALB_HELP_PEAK3
    };
    Ok(key as u64)
}

/// `cFEStateRewardGallery_UpdateHelpText(this, index)` (0x1d0648, virtual slot 0x108): the help
/// text (`+0x900`) for item `index`. No help text: nothing. Otherwise it is hidden (slot 0x48,
/// `a1` = 0, `a2` = the widget), the item comes from slot 0x110 (`a1` = index, `a2` = the table
/// pointer the old body had loaded into `a2`; none: return, `v0` = 0), its state from slot 0x120,
/// and the help text is shown again (slot 0x48, `a1` = 1). Then the key: category 8 (cheats):
/// owned (slot 0x130 of the index) is the "select cheat character" key, a negative state is the
/// item's own help string (`item + 8`), else the state key; other categories: owned is the "view
/// item" key, else the state key. `SetTextId(help, StrHash(key))` follows (the text pointer
/// is read again). `v0` is whatever the last call left (or the caller's `v0` without a help
/// text).
pub fn galb_update_help_text(c: &mut Cpu, this: u64, index: u64) -> R<()> {
    let help = rd(c, this, GALB_HELP);
    if help == 0 {
        return Ok(());
    }
    wcall(c, help, SET_VISIBLE, &[0, help])?;
    let table = rd(c, this, VTABLE);
    let item = wcall(c, this, GALB_V_ITEM, &[index, table])?;
    if item == 0 {
        return Ok(());
    }
    let state = wcall(c, this, GALB_V_STATE, &[item])?;
    let help = rd(c, this, GALB_HELP);
    wcall(c, help, SET_VISIBLE, &[1, help])?;
    let kind = rd(c, this, GALB_KIND);
    let owned = wcall(c, this, GALB_V_OWNED, &[index])? != 0;
    let key = if kind != 8 {
        if owned {
            GALB_HELP_VIEW_ITEM as u64
        } else {
            galb_help_state_key(c, this, item, state)?
        }
    } else if owned {
        GALB_HELP_SELECT_CHEAT as u64
    } else if (state as i64) < 0 {
        rd(c, item, 8)
    } else {
        galb_help_state_key(c, this, item, state)?
    };
    let hash = call(c, STR_HASH, &[key])?;
    let help = rd(c, this, GALB_HELP);
    call(c, SET_STRING_ID, &[help, hash])?;
    Ok(())
}
pub fn galb_update_help_text_a(c: &mut Cpu) {
    adapt(c, galb_update_help_text_a_entry)
}

fn galb_update_help_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    galb_update_help_text(c, this, index)?;
    Ok(Out::VOID)
}

/// The argument the cell widgets' slot 0x58 gets in the row refresh (`D_004C6818`), and the
/// texture names of the "not owned" icons (`dollar sign`, `questmark`).
pub const GALB_ROW_ICON_ARG: u32 = la(0x004c_0000, 0x6818);
pub const GALB_STR_DOLLAR: u32 = la(0x0046_0000, 0x7040);
pub const GALB_STR_QUESTION: u32 = la(0x0046_0000, 0x7050);

/// One visible cell of the row at guest address `cell_slot` (the slot in the state's cell
/// table, its frame widget `GALB_FRAME_DELTA` bytes behind): show the cell and its frame (slot
/// 0x48 with `a1` = 1, `a2` = the widget), then by the reward index `index`: owned (slot 0x130,
/// `a2` = the table pointer): slot 0xd0's reward id when it is not negative (`+0x78`, texture
/// `+0x7c` = 0), else slot 0xd8's texture when nonzero (`+0x7c`, reward id -1); not owned: the
/// "dollar sign" texture when a group is remembered (`+0x8f0` not negative, read twice) and the
/// item's state (slots 0x110, 0x120) is that group's, else "questmark", looked up by name hash
/// in the engine's texture bank (`engine + 0x58`) and stored the same way; finally the cell's
/// slot 0x58 with `D_004C6818` (`a2` = the cell). The cell pointer is read again at every use.
fn galb_row_cell(c: &mut Cpu, this: u64, cell_slot: u32, index: u64) -> R<()> {
    let cell = c.lw(cell_slot);
    wcall(c, cell, SET_VISIBLE, &[1, cell])?;
    let frame = c.lw(cell_slot.wrapping_add(GALB_FRAME_DELTA));
    wcall(c, frame, SET_VISIBLE, &[1, frame])?;
    let table = rd(c, this, VTABLE);
    if wcall(c, this, GALB_V_OWNED, &[index, table])? != 0 {
        let reward = wcall(c, this, GALB_V_REWARD, &[index])?;
        if (reward as i64) >= 0 {
            let cell = c.lw(cell_slot);
            wr(c, cell, GALB_W_REWARD, reward);
            wr(c, cell, GALB_W_TEXTURE, 0);
        } else {
            let texture = wcall(c, this, GALB_V_TEXTURE, &[index])?;
            if texture != 0 {
                let cell = c.lw(cell_slot);
                wr(c, cell, GALB_W_TEXTURE, texture);
                wr(c, cell, GALB_W_REWARD, u64::MAX);
            }
        }
    } else {
        let item = wcall(c, this, GALB_V_ITEM, &[index])?;
        let mut name = GALB_STR_QUESTION;
        if (rd(c, this, GALB_SELECTED) as i64) >= 0 {
            let state = wcall(c, this, GALB_V_STATE, &[item])?;
            if state == rd(c, this, GALB_SELECTED) {
                name = GALB_STR_DOLLAR;
            }
        }
        let engine = rd(c, this, ENGINE);
        let hash = call(c, STR_HASH, &[name as u64])?;
        let texture = call(c, GALB_LOOKUP_TEXTURE, &[addi(engine, 0x58), hash])?;
        let cell = c.lw(cell_slot);
        wr(c, cell, GALB_W_TEXTURE, texture);
        wr(c, cell, GALB_W_REWARD, u64::MAX);
    }
    let cell = c.lw(cell_slot);
    wcall(c, cell, GALB_V_CELL_ICON, &[GALB_ROW_ICON_ARG as u64, cell])?;
    Ok(())
}

/// `cFEStateRewardGallery_RefreshRowIcons(this, row)` (0x1d0890, virtual slot 0x138): refresh
/// the cells of visible row `row`. The first reward index is `(scroll + row) * cols` (signed
/// 32-bit sum and product, `+0x64`, `+0x5c`); no columns (not positive): nothing, `v0` is the
/// sum `scroll + row`. Each column (the column count read again after every cell) shows its
/// cell when its reward index is below the reward count (`+0x68`, whole-register signed
/// compare), else hides the cell and its frame (slot 0x48 with `a1` = 0, `a2` = the widget);
/// the cell slots are `this + 0x924 + (row << 5) + 4 * column`. `v0` is 0 after the last
/// column.
pub fn galb_refresh_row_icons(c: &mut Cpu, this: u64, row: u64) -> R<u64> {
    let scroll = rd(c, this, GALB_SCROLL);
    let cols = rd(c, this, GALB_COLS);
    let first = add32(scroll, row as u32);
    let mut index = mul32(first, cols as u32);
    if (cols as i64) <= 0 {
        return Ok(first);
    }
    let mut cell_slot = at(this, GALB_CELLS).wrapping_add((row as u32) << 5);
    let mut column = 0u64;
    loop {
        if (index as i64) < (rd(c, this, GALB_COUNT) as i64) {
            galb_row_cell(c, this, cell_slot, index)?;
        } else {
            let cell = c.lw(cell_slot);
            wcall(c, cell, SET_VISIBLE, &[0, cell])?;
            let frame = c.lw(cell_slot.wrapping_add(GALB_FRAME_DELTA));
            wcall(c, frame, SET_VISIBLE, &[0, frame])?;
        }
        column = addi(column, 1);
        cell_slot = cell_slot.wrapping_add(4);
        index = addi(index, 1);
        if (column as i64) >= (rd(c, this, GALB_COLS) as i64) {
            return Ok(0);
        }
    }
}
pub fn galb_refresh_row_icons_a(c: &mut Cpu) {
    adapt(c, galb_refresh_row_icons_a_entry)
}

fn galb_refresh_row_icons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let row = a.d(1);
    Ok(Out::raw(galb_refresh_row_icons(c, this, row)?))
}

// =============================================================================================
// Part 5
/// `OVScreenMap` layout: the embedded `EventSelect` component (the map screen reuses the event
/// selection logic), the overlay id the two-argument constructor keeps, the words and the halfword
/// the constructors initialise, and the state flags the widget action updates.
pub const MAP_EVENT_SELECT: u32 = 0x9c;
pub const MAP_OVERLAY_ID: u32 = 0x98;
pub const MAP_FIELD_48: u32 = 0x48;
pub const MAP_FIELD_4C: u32 = 0x4c;
pub const MAP_FIELD_54: u32 = 0x54;
pub const MAP_HALFWORD: u32 = 0x58;
pub const MAP_STATE_FLAGS: u32 = 0x1c;
/// The overlay state vtable (`D_00474e08`) the destructor leaves behind, and the map vtable
/// (`D_004733f8`) the constructors end with.
pub const MAP_OVERLAY_VTABLE: u32 = la(0x0047_0000, 0x4e08);
pub const MAP_VTABLE: u32 = la(0x0047_0000, 0x33f8);
/// The halfword (`0x4a2088`) the constructors copy into `+0x58`.
pub const MAP_HALF_SRC: u32 = la(0x004a_0000, 0x2088);

/// The embedded `EventSelect` component (`addiu a0, this, 0x9c`).
pub fn map_es(this: u64) -> u64 {
    addi(this, MAP_EVENT_SELECT as i32)
}

/// The field initialisation the two constructors share, in the old order: the overlay id word,
/// the three zeroed words, the halfword read from the image, then the map vtable and the halfword
/// store (the overlay vtable the old body stored first is overwritten before anything reads it).
pub fn map_fill(c: &mut Cpu, this: u64, overlay_id: u64) {
    wr(c, this, MAP_OVERLAY_ID, overlay_id);
    wr(c, this, MAP_FIELD_48, 0);
    wr(c, this, MAP_FIELD_4C, 0);
    wr(c, this, MAP_FIELD_54, 0);
    let half = c.lhu(MAP_HALF_SRC);
    wr(c, this, VTABLE, MAP_VTABLE as u64);
    c.sh(at(this, MAP_HALFWORD), half);
}
// `OVScreenMap_v13` (0x2212c0): `jr ra; nop` (leaves `v0` alone).
nop_adapter!(map_v13_a);
/// `OVScreenMap_dtor(this, a1, a2, a3)` (0x221298): the overlay state vtable, then the base
/// destructor with the incoming registers (`a1` is the delete flag); `v0` is its result.
pub fn map_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    wr(c, this, VTABLE, MAP_OVERLAY_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, a1, a2, a3])?;
    Ok(())
}
pub fn map_dtor_a(c: &mut Cpu) {
    adapt(c, map_dtor_a_entry)
}

fn map_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    map_dtor(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// `EventSelect_OnWidgetCreated` (0x2009d0).
pub const MAP_ES_ON_WIDGET_CREATED: u32 = 0x0020_09d0;

/// `OVScreenMap_OnWidgetCreated(this, a1, a2, a3)` (0x208518): `EventSelect_OnWidgetCreated` on the
/// embedded component with the incoming registers (`a1` is the widget); `v0` is its result.
pub fn map_on_widget_created(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call(c, MAP_ES_ON_WIDGET_CREATED, &[map_es(this), a1, a2, a3])?;
    Ok(())
}
pub fn map_on_widget_created_a(c: &mut Cpu) {
    adapt(c, map_on_widget_created_a_entry)
}

fn map_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    map_on_widget_created(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// `EventSelect_TransitionIn` (0x200a70).
pub const MAP_ES_TRANSITION_IN: u32 = 0x0020_0a70;

/// `OVScreenMap_TransitionIn(this, a1, a2, a3)` (0x208538): `EventSelect_TransitionIn` on the
/// embedded component with the incoming registers; `v0` is its result.
pub fn map_transition_in(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call(c, MAP_ES_TRANSITION_IN, &[map_es(this), a1, a2, a3])?;
    Ok(())
}
pub fn map_transition_in_a(c: &mut Cpu) {
    adapt(c, map_transition_in_a_entry)
}

fn map_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    map_transition_in(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// `EventSelect_PostInput` (0x202770).
pub const MAP_ES_POST_INPUT: u32 = 0x0020_2770;

/// `OVScreenMap_PostInput(this, a1, a2, a3)` (0x208658): `EventSelect_PostInput` on the embedded
/// component with the incoming registers; `v0` is its result.
pub fn map_post_input(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call(c, MAP_ES_POST_INPUT, &[map_es(this), a1, a2, a3])?;
    Ok(())
}
pub fn map_post_input_a(c: &mut Cpu) {
    adapt(c, map_post_input_a_entry)
}

fn map_post_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    map_post_input(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// `EventSelect_HandleInput` (0x202768).
pub const MAP_ES_HANDLE_INPUT: u32 = 0x0020_2768;

/// `OVScreenMap_HandleInput(this, a1, a2, a3)` (0x208638): `EventSelect_HandleInput` on the
/// embedded component with the incoming registers; `v0` is its result.
pub fn map_handle_input(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call(c, MAP_ES_HANDLE_INPUT, &[map_es(this), a1, a2, a3])?;
    Ok(())
}
pub fn map_handle_input_a(c: &mut Cpu) {
    adapt(c, map_handle_input_a_entry)
}

fn map_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    map_handle_input(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// `EventSelect_OnWidgetNotify` (0x202738).
pub const MAP_ES_ON_WIDGET_NOTIFY: u32 = 0x0020_2738;

/// `OVScreenMap_OnWidgetNotify(this, a1, event, a3)` (0x208610): `EventSelect_OnWidgetNotify` on the
/// embedded component with the incoming registers; the answer is 0 when the component answers
/// zero (the whole register) and 0x101 otherwise.
pub fn map_on_widget_notify(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let answer = call(c, MAP_ES_ON_WIDGET_NOTIFY, &[map_es(this), a1, a2, a3])?;
    Ok(if answer == 0 { 0 } else { 0x101 })
}
pub fn map_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, map_on_widget_notify_a_entry)
}

fn map_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(map_on_widget_notify(c, this, a1, a2, a3)?))
}

/// `cOVStateOverlay_Update` (0x20e900) and `EventSelect_Update` (0x202828).
pub const MAP_OV_UPDATE: u32 = 0x0020_e900;
pub const MAP_ES_UPDATE: u32 = 0x0020_2828;

/// `OVScreenMap_Update(this, a1, a2, a3)` (0x208678): the overlay state's update with the incoming
/// registers, then `EventSelect_Update` on the embedded component; `v0` is the last result.
pub fn map_update(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call(c, MAP_OV_UPDATE, &[this, a1, a2, a3])?;
    call(c, MAP_ES_UPDATE, &[map_es(this)])?;
    Ok(())
}
pub fn map_update_a(c: &mut Cpu) {
    adapt(c, map_update_a_entry)
}

fn map_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    map_update(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// `EventSelect_OnActivate` (0x200ac0).
pub const MAP_ES_ON_ACTIVATE: u32 = 0x0020_0ac0;

/// `OVScreenMap_OnActivate(this, a1, a2, a3)` (0x208558): the UI state base `OnActivate` with the
/// incoming registers, then `EventSelect_OnActivate` on the embedded component; `v0` is the last
/// result.
pub fn map_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call(c, UISTATE_ON_ACTIVATE, &[this, a1, a2, a3])?;
    call(c, MAP_ES_ON_ACTIVATE, &[map_es(this)])?;
    Ok(())
}
pub fn map_on_activate_a(c: &mut Cpu) {
    adapt(c, map_on_activate_a_entry)
}

fn map_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    map_on_activate(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// `EventSelect_Shutdown` (0x200af0) and `cOVStateOverlay_Shutdown` (0x20a430).
pub const MAP_ES_SHUTDOWN: u32 = 0x0020_0af0;
pub const MAP_OV_SHUTDOWN: u32 = 0x0020_a430;

/// `OVScreenMap_Shutdown(this, a1, a2, a3)` (0x208588): `EventSelect_Shutdown` on the embedded
/// component with the incoming registers, then the overlay state's shutdown on `this`; `v0` is the
/// last result.
pub fn map_shutdown(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call(c, MAP_ES_SHUTDOWN, &[map_es(this), a1, a2, a3])?;
    call(c, MAP_OV_SHUTDOWN, &[this])?;
    Ok(())
}
pub fn map_shutdown_a(c: &mut Cpu) {
    adapt(c, map_shutdown_a_entry)
}

fn map_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    map_shutdown(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// `EventSelect_OnWidgetAction` (0x2018a8) and `UIStateMgr_` (0x39f190), which re-flags the first
/// `count` nodes of the engine's manager.
pub const MAP_ES_ON_WIDGET_ACTION: u32 = 0x0020_18a8;
pub const MAP_MGR_FLAG_FIRST: u32 = 0x0039_f190;

/// `OVScreenMap_OnWidgetAction(this, a1, a2, a3)` (0x2085b8): `EventSelect_OnWidgetAction` on the
/// embedded component with the incoming registers; when it answers exactly 1 (the whole
/// register) the manager's first node is re-flagged and the state flags (`+0x1c`, read after the
/// call) get bits 8..13 cleared and 0x780 set. The answer is the component's, or
/// 0xffffffffffffc0ff (the mask the old body left in `v0`) on the flagged path.
pub fn map_on_widget_action(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let answer = call(c, MAP_ES_ON_WIDGET_ACTION, &[map_es(this), a1, a2, a3])?;
    if answer != 1 {
        return Ok(answer);
    }
    let engine = rd(c, this, ENGINE);
    call(c, MAP_MGR_FLAG_FIRST, &[addi(engine, 0x18), 1])?;
    let flags = rd(c, this, MAP_STATE_FLAGS);
    wr(
        c,
        this,
        MAP_STATE_FLAGS,
        (flags & 0xffff_ffff_ffff_c0ff) | 0x780,
    );
    Ok(0xffff_ffff_ffff_c0ff)
}
pub fn map_on_widget_action_a(c: &mut Cpu) {
    adapt(c, map_on_widget_action_a_entry)
}

fn map_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(map_on_widget_action(c, this, a1, a2, a3)?))
}

/// The name of the map screen (`D_004a26e8`), `cOVStateOverlay_Init` (0x20a380) and
/// `EventSelect_Init` (0x200700).
pub const MAP_SCREEN_NAME: u32 = la(0x004a_0000, 0x26e8);
pub const MAP_OV_INIT: u32 = 0x0020_a380;
pub const MAP_ES_INIT: u32 = 0x0020_0700;

/// `OVScreenMap_Init(this)` (0x208498): creates the map screen on the state's engine (`+0x10`,
/// read before the hash call), stores it at `+0x40` and starts it when there is one; then the
/// overlay state's init, and `EventSelect_Init(this + 0x9c, screen, this)` with the screen read
/// back from `+0x40` after that call. `v0` is `EventSelect_Init`'s.
pub fn map_init(c: &mut Cpu, this: u64) -> R<()> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[MAP_SCREEN_NAME as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    call(c, MAP_OV_INIT, &[this])?;
    let screen = rd(c, this, SCREEN);
    call(c, MAP_ES_INIT, &[map_es(this), screen, this])?;
    Ok(())
}
pub fn map_init_a(c: &mut Cpu) {
    adapt(c, map_init_a_entry)
}

fn map_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    map_init(c, this)?;
    Ok(Out::VOID)
}

/// `OVScreenMap_ctor(this, a1, a2, a3)` (0x2211c8): the UI state base constructor gets
/// `(this, 0, a2, a3)` (`a1` is zeroed by the old body), then the map fields with a zero overlay
/// id; returns `this`.
pub fn map_ctor(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0, a2, a3])?;
    map_fill(c, this, 0);
    Ok(this)
}
pub fn map_ctor_a(c: &mut Cpu) {
    adapt(c, map_ctor_a_entry)
}

fn map_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(map_ctor(c, this, a2, a3)?))
}

/// `EventSelect_ctor` (0x2006b8).
pub const MAP_ES_CTOR: u32 = 0x0020_06b8;
/// The register `a1` holds at `EventSelect_ctor` (`lui a1, 0x4a`, the base of the halfword load).
pub const MAP_CTOR_A1: u64 = 0x004a_0000;

/// `OVScreenMap_ctor_2(this, a1, overlay_id, a3)` (0x221228): the UI state base constructor with the
/// incoming registers, the map fields with the overlay id (`a2`), then `EventSelect_ctor` on the
/// embedded component (`a1` is the `lui` the halfword load left); returns `this`.
pub fn map_ctor_2(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1, a2, a3])?;
    map_fill(c, this, a2);
    call(c, MAP_ES_CTOR, &[map_es(this), MAP_CTOR_A1])?;
    Ok(this)
}
pub fn map_ctor_2_a(c: &mut Cpu) {
    adapt(c, map_ctor_2_a_entry)
}

fn map_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(map_ctor_2(c, this, a1, a2, a3)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStatePreviewReward (0x1d1aa0..0x1d2300): layout of the state object (the `UIState` base up
// to +0x44), its widgets and the image request, and the callees.

/// The state id word (0x30), the pad mask byte (the pads that may drive the state) and the player
/// slot byte.
pub const PREV_STATE_ID: u32 = 0x0c;
pub const PREV_PAD: u32 = 0x15;
pub const PREV_SLOT: u32 = 0x44;
/// Three bitmap widgets (square, horizontal, vertical), then the three frame shape widgets.
pub const PREV_BITMAPS: u32 = 0x48;
pub const PREV_FRAMES: u32 = 0x54;
/// The reward item (its first word is the name string id, its second the image key).
pub const PREV_ITEM: u32 = 0x60;
/// The image cache key (from the backend interface), the reward kind (3 poster, 4 trading card,
/// 5 art, 6 video, 7 toys; -1 unset), the image request handle (-1 none), the texture handle (-1
/// none) and the selected shape (-1 none, 0 square, 1 horizontal, 2 vertical).
pub const PREV_KEY: u32 = 0x64;
pub const PREV_KIND: u32 = 0x68;
pub const PREV_REQUEST: u32 = 0x6c;
pub const PREV_TEXTURE: u32 = 0x70;
pub const PREV_SHAPE: u32 = 0x74;
/// The widget fields the preview touches: the name hash, the texture index and the texture.
pub const PREV_WIDGET_HASH: u32 = 0x38;
pub const PREV_WIDGET_INDEX: u32 = 0x78;
pub const PREV_WIDGET_TEXTURE: u32 = 0x7c;
/// The `.rodata` vtable of the preview state (`D_004699f8`).
pub const PREV_VTABLE: u32 = la(0x0047_0000, -0x6608);
/// The image cache lives at `*(application + 0x7c) + 0x1a70`.
pub const PREV_CACHE_OWNER: u32 = 0x7c;
pub const PREV_CACHE: i32 = 0x1a70;
/// The renderer global (`gp - 0x854`) keeps its method table at `+0x10d8`.
pub const PREV_RENDERER_TABLE: u32 = 0x10d8;
/// `UIStateMgr_` (0x39f190), which re-flags the first `count` nodes of the engine's manager;
/// `UIScreen_getFrameByLabel` (0x39c778).
pub const PREV_MGR_FLAG_FIRST: u32 = 0x0039_f190;
pub const PREV_FRAME_BY_LABEL: u32 = 0x0039_c778;
/// `BoltFile_Release` (0x19dc20) of `(cache, key, request)`.
pub const PREV_BOLT_RELEASE: u32 = 0x0019_dc20;

/// The image cache the preview reads through (`*(application + 0x7c) + 0x1a70`).
pub fn prev_cache(c: &mut Cpu) -> u64 {
    let application = gpw(c, -0x848);
    addi(rd(c, application, PREV_CACHE_OWNER), PREV_CACHE)
}

/// The tail the widget creation and the image poll share: shows the frame shape widget of the
/// selected shape `index` (`+0x74`, read by the caller): when both the bitmap and the frame of
/// that shape exist, the bitmap gets the texture handle (`+0x70`, read now) at `+0x78` and a
/// cleared `+0x7c`, then the frame is made visible (the index is read again, the frame widget
/// goes in `a2` too). Returns `v0`: the slot address of the first missing widget, else the
/// result of the visibility call.
pub fn prev_show_selected(c: &mut Cpu, this: u64, index: u64) -> R<u64> {
    let offset = sx((index as u32) << 2) as u32;
    let slot = add32(this, offset);
    let bitmap = rd(c, slot, PREV_BITMAPS);
    if bitmap == 0 {
        return Ok(slot);
    }
    let frames = addi(this, PREV_FRAMES as i32);
    let frame_slot = add32(frames, offset);
    if c.lw(frame_slot as u32) == 0 {
        return Ok(frame_slot);
    }
    let texture = rd(c, this, PREV_TEXTURE);
    wr(c, bitmap, PREV_WIDGET_TEXTURE, 0);
    wr(c, bitmap, PREV_WIDGET_INDEX, texture);
    let index = rd(c, this, PREV_SHAPE);
    let frame_slot = add32(frames, sx((index as u32) << 2) as u32);
    let frame = c.lw(frame_slot as u32);
    wcall(c, frame, SET_VISIBLE, &[1, frame])
}
/// `BoltFile_RequestImage` (0x19da10) of `(cache, key, id, 9, 1, 0)`: the handle goes to `+0x6c`.
pub const PREV_BOLT_REQUEST: u32 = 0x0019_da10;

/// `cFEStatePreviewReward_RequestImage(this, id)` (0x1d2150): requests the image `id` (nine is
/// the image type, one the priority flag in `t0`, zero in `t1`) from the cache with the key at
/// `+0x64` and keeps the handle at `+0x6c`; `v0` is the handle (the callee's result).
pub fn prev_request_image(c: &mut Cpu, this: u64, id: u64) -> R<()> {
    let cache = prev_cache(c);
    let key = rd(c, this, PREV_KEY);
    let handle = call(c, PREV_BOLT_REQUEST, &[cache, key, id, 9, 1, 0])?;
    wr(c, this, PREV_REQUEST, handle);
    Ok(())
}
pub fn prev_request_image_a(c: &mut Cpu) {
    adapt(c, prev_request_image_a_entry)
}

fn prev_request_image_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    prev_request_image(c, this, id)?;
    Ok(Out::VOID)
}

/// `cFEStatePreviewReward_PollImageLoad` (0x1d2198).
pub const PREV_POLL_IMAGE_LOAD: u32 = 0x001d_2198;

/// `cFEStatePreviewReward_Update(this)` (0x1d1fb0): while an image request is pending (the handle
/// at `+0x6c` is not negative, whole register) polls its load, then the base `UIState::Update`;
/// `v0` is the base update's (flow adapter). The incoming `a1..a3` are not passed on: the poll
/// reads only `a0`.
pub fn prev_update(c: &mut Cpu, this: u64) -> R<()> {
    if (rd(c, this, PREV_REQUEST) as i64) >= 0 {
        call(c, PREV_POLL_IMAGE_LOAD, &[this])?;
    }
    call(c, UISTATE_UPDATE, &[this])?;
    Ok(())
}
pub fn prev_update_a(c: &mut Cpu) {
    adapt(c, prev_update_a_entry)
}

fn prev_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    prev_update(c, this)?;
    Ok(Out::VOID)
}

/// `cFEStatePreviewReward_OnWidgetNotify(this, sender, event)` (0x1d1f78): events 6, 8 and 9
/// (unsigned, whole register) answer 0x100, every other event 0x101.
pub fn prev_on_widget_notify(_c: &mut Cpu, event: u64) -> u64 {
    if event == 6 || (8..10).contains(&event) {
        0x100
    } else {
        0x101
    }
}
pub fn prev_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, prev_on_widget_notify_a_entry)
}

fn prev_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let event = a.d(2);
    Ok(Out::raw(prev_on_widget_notify(c, event)))
}

/// `BoltFile_IsLoaded` (0x19e238) and `BoltFile_GetData` (0x19e2b0) of `(cache, key, request)`
/// and `SHPS_GetEntryName` (0x3b3d00) of `(data, 0, buffer)`; the renderer method at byte offset
/// 0x170 of its table registers the image as a texture.
pub const PREV_BOLT_IS_LOADED: u32 = 0x0019_e238;
pub const PREV_BOLT_GET_DATA: u32 = 0x0019_e2b0;
pub const PREV_RENDERER_ADD_TEXTURE: u32 = 0x170;

/// `cFEStatePreviewReward_PollImageLoad(this)` (0x1d2198): once the requested image is loaded
/// (the cache answers a nonzero whole register) gets its data, derives the shape from the
/// header's two halfwords (height < width: 1, width < height: 2, else 0; stored at `+0x74`),
/// registers the image as a texture through the renderer (the entry name is lent a scratch
/// buffer whose fifth byte is cleared), stores the texture handle at `+0x70`, releases the
/// request (key and request re-read for each call), clears the request handle (`+0x6c` = -1) and
/// shows the frame of the shape (`prev_show_selected`). `v0` is `0` while the image is not
/// loaded, else what the tail leaves.
pub fn prev_poll_image_load(c: &mut Cpu, this: u64) -> R<u64> {
    let cache = prev_cache(c);
    let key = rd(c, this, PREV_KEY);
    let request = rd(c, this, PREV_REQUEST);
    let loaded = call(c, PREV_BOLT_IS_LOADED, &[cache, key, request])?;
    if loaded == 0 {
        return Ok(loaded);
    }
    let key = rd(c, this, PREV_KEY);
    let request = rd(c, this, PREV_REQUEST);
    let data = call(c, PREV_BOLT_GET_DATA, &[cache, key, request])?;
    if data as u32 == 0 {
        return Ok(0);
    }
    let header = add32(data, rd(c, data, 0x14) as u32);
    let width = c.lh(at(header, 4));
    let height = c.lh(at(header, 6));
    let shape = if (height as i64) < (width as i64) {
        1
    } else if (width as i64) < (height as i64) {
        2
    } else {
        0
    };
    wr(c, this, PREV_SHAPE, shape);
    // `SHPS_GetEntryName(data, 0, buffer)` as its owned name word (entry 0), written into the
    // buffer lent to the renderer's registration slot: a real boundary (virtual call).
    let name = crate::module_boundaries::shps_entry_name_word(c, data as u32, 0);
    lend(c, 0x10, |c, buffer| -> R<_> {
        for (i, byte) in name.to_le_bytes().into_iter().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), byte as u64);
        }
        let buffer = sx(buffer);
        c.sb(at(buffer, 4), 0);
        let renderer = gpw(c, -0x854);
        let texture = vcall(
            c,
            renderer,
            PREV_RENDERER_TABLE,
            PREV_RENDERER_ADD_TEXTURE,
            &[header, buffer, 0, 1, u64::MAX],
        )?;
        wr(c, this, PREV_TEXTURE, texture);
        Ok(())
    })?;
    let key = rd(c, this, PREV_KEY);
    let request = rd(c, this, PREV_REQUEST);
    call(c, PREV_BOLT_RELEASE, &[cache, key, request])?;
    let index = rd(c, this, PREV_SHAPE);
    wr(c, this, PREV_REQUEST, u64::MAX);
    prev_show_selected(c, this, index)
}
pub fn prev_poll_image_load_a(c: &mut Cpu) {
    adapt(c, prev_poll_image_load_a_entry)
}

fn prev_poll_image_load_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(prev_poll_image_load(c, this)?))
}

/// The label of the screen's exit transition (`D_0045dc60`), the engine's focus object (`+0x14`;
/// its absence falls back to the global object at `gp + 0x2968`, whose method table is at `+0`),
/// the focus method (table byte offset 0x10: called with `(3, object)`) and the input query
/// (table byte offset 0x30 of the input object's table at `+8`).
pub const PREV_TRANSITION_OUT: u32 = la(0x0046_0000, -0x23a0);
pub const PREV_ENGINE_FOCUS: u32 = 0x14;
pub const PREV_FOCUS_GLOBAL: i32 = 0x2968;
pub const PREV_FOCUS_NOTIFY: u32 = 0x10;
pub const PREV_INPUT_QUERY: u32 = 0x30;

/// `cFEStatePreviewReward_HandleInput(this, input)` (0x1d1ff0): when the input object's query
/// (method at table offset 0x30, only `this` passed) answers nonzero (whole register): notifies
/// the focus object (the engine's, else the global one) with `(3, object)`, hides the three
/// bitmap widgets (slot 0x48 with `(0, widget)`, each slot re-read per round), plays the screen's
/// exit transition frame (label hash, frame lookup, start with `(screen, frame, 1)`, screen
/// re-read for each call) and re-flags the engine manager's first node. Answers 1; 0 when the
/// query answered zero.
pub fn prev_handle_input(c: &mut Cpu, this: u64, input: u64) -> R<u64> {
    if wcall(c, input, PREV_INPUT_QUERY, &[])? == 0 {
        return Ok(0);
    }
    let engine = rd(c, this, ENGINE);
    let global = addi(c.g[GP][0], PREV_FOCUS_GLOBAL);
    let mut focus = rd(c, engine, PREV_ENGINE_FOCUS);
    if focus == 0 {
        focus = global;
    }
    if focus != 0 {
        vcall(c, focus, 0, PREV_FOCUS_NOTIFY, &[3, focus])?;
    }
    for slot in 0..3 {
        let widget = rd(c, this, PREV_BITMAPS + 4 * slot);
        if widget != 0 {
            wcall(c, widget, SET_VISIBLE, &[0, widget])?;
        }
    }
    let hash = call(c, STR_HASH, &[PREV_TRANSITION_OUT as u64])?;
    let screen = rd(c, this, SCREEN);
    let frame = call(c, PREV_FRAME_BY_LABEL, &[screen, hash])?;
    let screen = rd(c, this, SCREEN);
    call(c, START_SCREEN, &[screen, frame, 1])?;
    let engine = rd(c, this, ENGINE);
    call(c, PREV_MGR_FLAG_FIRST, &[addi(engine, 0x18), 1])?;
    Ok(1)
}
pub fn prev_handle_input_a(c: &mut Cpu) {
    adapt(c, prev_handle_input_a_entry)
}

fn prev_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(prev_handle_input(c, this, input)?))
}

/// `cFEStatePreviewReward_RequestImage` (0x1d2150).
pub const PREV_REQUEST_IMAGE: u32 = 0x001d_2150;

/// `cFEStatePreviewReward_SetItem(this, kind, item)` (0x1d20d8): stores the kind (`+0x68`) and the
/// item (`+0x60`); the image kinds 3, 4, 5 and 7 (whole register) request the image whose id is
/// the item's second word (`+4`) and answer the request's result; any other kind answers 3 when
/// it is below 5 (signed), else 7.
pub fn prev_set_item(c: &mut Cpu, this: u64, kind: u64, item: u64) -> R<u64> {
    wr(c, this, PREV_KIND, kind);
    wr(c, this, PREV_ITEM, item);
    if matches!(kind, 3 | 4 | 5 | 7) {
        let id = rd(c, item, 4);
        return call(c, PREV_REQUEST_IMAGE, &[this, id]);
    }
    Ok(if (kind as i64) < 5 { 3 } else { 7 })
}
pub fn prev_set_item_a(c: &mut Cpu) {
    adapt(c, prev_set_item_a_entry)
}

fn prev_set_item_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let kind = a.d(1);
    let item = a.d(2);
    Ok(Out::raw(prev_set_item(c, this, kind, item)?))
}

/// `cFEStatePreviewReward_dtor(this, flags)` (0x1d1b68): the preview vtable, the texture (`+0x70`,
/// when not negative) released through the renderer (method at table offset 0x190, called with
/// `(texture, renderer)`), the image request (`+0x6c`, when not negative; re-read after the
/// renderer call) released from the cache, both handles set to -1, then the base destructor
/// with the incoming delete flag; `v0` is its result.
pub fn prev_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    wr(c, this, VTABLE, PREV_VTABLE as u64);
    let texture = rd(c, this, PREV_TEXTURE);
    if (texture as i64) >= 0 {
        let renderer = gpw(c, -0x854);
        vcall(
            c,
            renderer,
            PREV_RENDERER_TABLE,
            0x190,
            &[texture, renderer],
        )?;
    }
    let request = rd(c, this, PREV_REQUEST);
    if (request as i64) >= 0 {
        let cache = prev_cache(c);
        let key = rd(c, this, PREV_KEY);
        call(c, PREV_BOLT_RELEASE, &[cache, key, request])?;
    }
    wr(c, this, PREV_TEXTURE, u64::MAX);
    wr(c, this, VTABLE, UISTATE_VTABLE as u64);
    wr(c, this, PREV_REQUEST, u64::MAX);
    call(c, UISTATE_DTOR, &[this, flags])?;
    Ok(())
}
pub fn prev_dtor_a(c: &mut Cpu) {
    adapt(c, prev_dtor_a_entry)
}

fn prev_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    prev_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

/// `UIEngine_PadMask` (0x1a1cd0) of `(engine owner, slot)`: the pad mask byte of a player slot;
/// the backend interface method (0x147488) that answers the image cache key of a slot.
pub const PREV_PAD_MASK: u32 = 0x001a_1cd0;
pub const PREV_IFACE_KEY: u32 = 0x0014_7488;

/// `cFEStatePreviewReward_ctor(this, engine, owner, slot)` (0x1d1aa0): the UI state base
/// constructor (the second form) with the incoming registers; state id 0x30, the preview vtable,
/// the player slot byte (`+0x44`, the low byte of `a3`) and the pad mask byte (`+0x15`, from the
/// engine's first word and the sign-extended slot); the six widget words and the item are
/// cleared; the cache key (`+0x64`) comes from the backend interface (the slot byte read back
/// from `+0x44`); the shape, kind, request and texture words are -1. Returns `this`.
pub fn prev_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let slot = a3 as u8 as i8 as i64 as u64;
    call(c, UISTATE_CTOR_2, &[this, a1, a2, a3])?;
    wr(c, this, PREV_STATE_ID, 0x30);
    wr(c, this, VTABLE, PREV_VTABLE as u64);
    c.sb(at(this, PREV_SLOT), slot);
    let engine = rd(c, this, ENGINE);
    let owner = c.lw(engine as u32);
    let pad = call(c, PREV_PAD_MASK, &[owner, slot])?;
    c.sb(at(this, PREV_PAD), pad);
    for i in 0..3 {
        wr(c, this, PREV_BITMAPS + 4 * i, 0);
        wr(c, this, PREV_FRAMES + 4 * i, 0);
    }
    wr(c, this, PREV_ITEM, 0);
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[library, 1])?;
    let slot = c.lb(at(this, PREV_SLOT));
    let key = call(c, PREV_IFACE_KEY, &[interface, slot])?;
    wr(c, this, PREV_KEY, key);
    for field in [PREV_SHAPE, PREV_KIND, PREV_REQUEST, PREV_TEXTURE] {
        wr(c, this, field, u64::MAX);
    }
    Ok(this)
}
pub fn prev_ctor_a(c: &mut Cpu) {
    adapt(c, prev_ctor_a_entry)
}

fn prev_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(prev_ctor(c, this, a1, a2, a3)?))
}

/// The names of the preview screen (`D_00467140`) and of the widget the init flags (`D_004a1398`,
/// "Menu"), and the widget's flag word (bit 3 is set).
pub const PREV_SCREEN_NAME: u32 = la(0x0046_0000, 0x7140);
pub const PREV_MENU_NAME: u32 = la(0x004a_0000, 0x1398);
pub const PREV_WIDGET_FLAGS: u32 = 0x90;

/// `cFEStatePreviewReward_Init(this)` (0x1d1c08): creates the preview screen on the state's
/// engine (`+0x10`, read before the hash call), stores it at `+0x40` and starts it when there
/// is one; then sets bit 3 of the flag word of the "Menu" widget of that screen (the screen
/// word is read after the hash call). `v0` is 0 when the widget is missing, else the new flag
/// word.
pub fn prev_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[PREV_SCREEN_NAME as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let widget = find_named(c, this, PREV_MENU_NAME as u64)?;
    if widget == 0 {
        return Ok(0);
    }
    let flags = rd(c, widget, PREV_WIDGET_FLAGS) | 8;
    wr(c, widget, PREV_WIDGET_FLAGS, flags);
    Ok(flags)
}
pub fn prev_init_a(c: &mut Cpu) {
    adapt(c, prev_init_a_entry)
}

fn prev_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(prev_init(c, this)?))
}

/// `UITextureSet_Find` (0x398380) of `(engine + 0x58, name hash)`: the texture of an icon name.
pub const PREV_TEXTURE_SET_FIND: u32 = 0x0039_8380;
/// The widget names the creation hook recognises (`.rodata` strings): the icon ("Poster icon"),
/// the screen title ("screentitle") and the reward name ("reward name").
pub const PREV_NAME_ICON: u32 = la(0x0046_0000, 0x6df8);
pub const PREV_NAME_TITLE: u32 = la(0x0046_0000, 0x6e60);
pub const PREV_NAME_REWARD: u32 = la(0x0046_0000, 0x6f10);
/// The icon texture names by kind (3 "poster icon", 4 "trading card icon", 5 "art icon", 7 "toys
/// icon").
pub const PREV_ICON_TEXTURES: [(u64, u32); 4] = [
    (3, la(0x0046_0000, 0x6e08)),
    (4, la(0x0046_0000, 0x6e18)),
    (5, la(0x0046_0000, 0x6e30)),
    (7, la(0x0046_0000, 0x6e50)),
];
/// The title text ids by kind 3..=7 ("kT_OVRCMNPosters", "...TradeCard", "...Art", "...Video",
/// "...Toys").
pub const PREV_TITLE_TEXTS: [u32; 5] = [
    la(0x0046_0000, 0x6e70),
    la(0x0046_0000, 0x6e88),
    la(0x0046_0000, 0x6ea0),
    la(0x0046_0000, 0x7150),
    la(0x0046_0000, 0x6ec0),
];
/// The shape and bitmap widgets: the name ("Square shape", "Horizontal shape", "Vertical shape",
/// "Square bitmap", "Horizontal bitmap", "Vertical bitmap"), the state slot the widget is kept in
/// and whether it is hidden right away (the shapes are, the bitmaps are not).
pub const PREV_SLOT_NAMES: [(u32, u32, bool); 6] = [
    (la(0x0046_0000, 0x7160), PREV_FRAMES, true),
    (la(0x0046_0000, 0x7170), PREV_FRAMES + 4, true),
    (la(0x0046_0000, 0x7188), PREV_FRAMES + 8, true),
    (la(0x0046_0000, 0x7198), PREV_BITMAPS, false),
    (la(0x0046_0000, 0x71a8), PREV_BITMAPS + 4, false),
    (la(0x0046_0000, 0x71c0), PREV_BITMAPS + 8, false),
];

/// The index of kind 3..=7 into the per-kind tables (`kind - 3` below 5, unsigned, on the
/// sign-extended 32-bit difference), else `None`.
fn prev_kind_index(kind: u64) -> Option<usize> {
    let offset = sx((kind as u32).wrapping_sub(3));
    (offset < 5).then_some(offset as usize)
}

/// The icon widget: the texture named `texture_name` is looked up in the engine's texture set
/// (`engine + 0x58`, the engine read before the hash call) and recorded in the widget with a
/// cleared index (-1).
fn prev_set_icon(c: &mut Cpu, this: u64, widget: u64, texture_name: u32) -> R<()> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[texture_name as u64])?;
    let texture = call(c, PREV_TEXTURE_SET_FIND, &[addi(engine, 0x58), hash])?;
    wr(c, widget, PREV_WIDGET_TEXTURE, texture);
    wr(c, widget, PREV_WIDGET_INDEX, u64::MAX);
    Ok(())
}

/// The tail every path ends in: the selected shape (`+0x74`, not negative) shows its frame.
/// `v0` is the shape index when negative, else the shared tail's.
fn prev_show_current(c: &mut Cpu, this: u64) -> R<u64> {
    let index = rd(c, this, PREV_SHAPE);
    if (index as i64) < 0 {
        return Ok(index);
    }
    prev_show_selected(c, this, index)
}

/// `cFEStatePreviewReward_OnWidgetCreated(this, widget)` (0x1d1c98): a null widget does nothing
/// (`v0` untouched: `None`). Otherwise the widget's name hash (`+0x38`, read before the first hash
/// call) is matched in order: the icon (texture by kind 3/4/5/7, else nothing), the screen title
/// (text id by kind 3..=7), the reward name (kinds 3, 5, 7: the item's first word as the string;
/// kind 4: hidden), then the three shapes (kept at `+0x54..+0x5c`, hidden) and the three bitmaps
/// (kept at `+0x48..+0x50`); every path ends by showing the frame of the selected shape.
pub fn prev_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    let name = rd(c, widget, PREV_WIDGET_HASH);
    if name == call(c, STR_HASH, &[PREV_NAME_ICON as u64])? {
        let kind = rd(c, this, PREV_KIND);
        if let Some(&(_, texture)) = PREV_ICON_TEXTURES.iter().find(|(k, _)| *k == kind) {
            prev_set_icon(c, this, widget, texture)?;
        }
    } else if name == call(c, STR_HASH, &[PREV_NAME_TITLE as u64])? {
        if let Some(index) = prev_kind_index(rd(c, this, PREV_KIND)) {
            let text = call(c, STR_HASH, &[PREV_TITLE_TEXTS[index] as u64])?;
            call(c, SET_STRING_ID, &[widget, text])?;
        }
    } else if name == call(c, STR_HASH, &[PREV_NAME_REWARD as u64])? {
        match prev_kind_index(rd(c, this, PREV_KIND)) {
            Some(0 | 2 | 4) => {
                let item = rd(c, this, PREV_ITEM);
                let text = c.lw(item as u32);
                call(c, SET_STRING, &[widget, text])?;
            }
            Some(1) => {
                wcall(c, widget, SET_VISIBLE, &[0])?;
            }
            _ => {}
        }
    } else {
        for &(label, field, hide) in &PREV_SLOT_NAMES {
            if name == call(c, STR_HASH, &[label as u64])? {
                wr(c, this, field, widget);
                if hide {
                    wcall(c, widget, SET_VISIBLE, &[0])?;
                }
                break;
            }
        }
    }
    prev_show_current(c, this).map(Some)
}

/// The adapter leaves `v0` alone when the typed body answers `None` (null widget).
pub fn prev_on_widget_created_a(c: &mut Cpu) {
    adapt(c, prev_on_widget_created_a_entry)
}

fn prev_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(prev_on_widget_created(c, this, widget)?.map_or(Out::VOID, Out::raw))
}

// =============================================================================================
// Part 6
/// `OVScreenFreestylePre` (the pre-event screen of the Freestyle events): the overlay state
/// vtable (`cOVState`, `D_00474e08`) its destructor leaves behind and its constructor stores
/// first, and the screen's own vtable (`D_00472778`).
pub const FS_OV_VTABLE: u32 = la(0x0047_0000, 0x4e08);
pub const FS_PRE_VTABLE: u32 = la(0x0047_0000, 0x2778);
/// The halfword (`0x4a2088`) the constructor copies into `+0x58`.
pub const FS_HALF_SRC: u32 = la(0x004a_0000, 0x2088);
/// `gp - 0x848` is `SSXApp`; `+0x8c` its `FELocale` (a table at `+4`: slot 4 at `+0x20` is
/// `{ i16 delta; .. ; u32 fn }`, `getStringByHash(hash)`), `+0xc0` the game mode manager.
pub const FS_GP_APP: i32 = -0x848;
pub const FS_APP_LOCALE: u32 = 0x8c;
pub const FS_APP_MANAGER: u32 = 0xc0;
/// The pre-event state record (`0x535bc8`): `+0x48` the mode byte, `+0x49` the event kind byte.
pub const FS_STATE_MODE: u32 = la(0x0053_0000, 0x5bc8 + 0x48);
pub const FS_STATE_KIND: u32 = la(0x0053_0000, 0x5bc8 + 0x49);

/// The localised string for the key `name` (`SSXApp->FELocale->getStringByHash(StrHash(name))`):
/// the object, its table and the slot's delta are read before the hash call, the slot's target
/// after it, as the compiled code does; the receiver is `locale + delta` and the hash the second
/// argument. Returns the callee's `v0`.
pub fn fs_locale_text(c: &mut Cpu, name: u32) -> R<u64> {
    let app = gpw(c, FS_GP_APP);
    let locale = rd(c, app, FS_APP_LOCALE);
    let table = rd(c, locale, 4);
    let delta = c.lh(at(table, 0x20));
    let receiver = add32(locale, delta as u32);
    let hash = call(c, STR_HASH, &[name as u64])?;
    let target = rd(c, table, 0x24) as u32;
    call(c, target, &[receiver, hash])
}
/// `OVScreenFreestylePre_dtor(this, a1, a2, a3)` (0x221e80): the overlay state vtable at `+8`,
/// then the `UIState` base destructor with the incoming lanes (`a1` carries the delete flag);
/// `v0` is what the base destructor leaves.
pub fn fs_pre_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    wr(c, this, VTABLE, FS_OV_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, a1, a2, a3])?;
    Ok(())
}
pub fn fs_pre_dtor_a(c: &mut Cpu) {
    adapt(c, fs_pre_dtor_a_entry)
}

fn fs_pre_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    fs_pre_dtor(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// `OVScreenFreestylePre_ctor(this, a1, a2, a3)` (0x221ea8): the `UIState` base constructor gets
/// the incoming lanes; the overlay id (the low word of `a2`) at `+0x98`, the three words at
/// `+0x48`/`+0x4c`/`+0x54` cleared, the chat buffer's first halfword (read from `0x4a2088`) at
/// `+0x58` and the screen's vtable at `+8`. Returns `this` (the old body's `s0`). The overlay
/// vtable the old body stored first is overwritten before anything reads it (no call in between).
pub fn fs_pre_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, 0x98, a2);
    wr(c, this, 0x48, 0);
    wr(c, this, 0x4c, 0);
    wr(c, this, 0x54, 0);
    let chat = c.lhu(FS_HALF_SRC);
    wr(c, this, VTABLE, FS_PRE_VTABLE as u64);
    c.sh(at(this, 0x58), chat);
    Ok(this)
}
pub fn fs_pre_ctor_a(c: &mut Cpu) {
    adapt(c, fs_pre_ctor_a_entry)
}

fn fs_pre_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(fs_pre_ctor(c, this, a1, a2, a3)?))
}

/// `OVScreenRewardList_ShowPage(this, page)`.
pub const FS_REWARD_SHOW_PAGE: u32 = 0x001f_fd08;

/// `cOVState_REWARDS::onWidgetMenu(this, menu, event, index)` (0x1ff748): the generated body is a
/// jump table (`0x4703e0`, eight words) over `event - 2` whose targets (`0x1ff780`, `0x1ff790`,
/// `0x1ff798`, `0x1ff7a8`, the rest of the same compiled function) it leaves through `jump_out`;
/// here the whole function is one typed `match`. Events 2 and 3 answer 0 below page 10 (`+0x9c`,
/// signed) and `0x101` from page 10 on; event 4 shows the page (`ShowPage(this, index)`, whose
/// `a2`/`a3` are `this`/`index` again) and answers 1; events 5 and 6, and everything outside
/// 2..=9, answer `0x101`; events 7 to 9 answer 0.
pub fn fs_rewards_on_widget_menu(c: &mut Cpu, this: u64, event: u64, index: u64) -> R<u64> {
    match (event as u32).wrapping_sub(2) {
        0 | 1 => {
            let page = rd(c, this, 0x9c);
            Ok(if (page as i64) < 10 { 0 } else { 0x101 })
        }
        2 => {
            call(c, FS_REWARD_SHOW_PAGE, &[this, index, this, index])?;
            Ok(1)
        }
        5..=7 => Ok(0),
        _ => Ok(0x101),
    }
}
pub fn fs_rewards_on_widget_menu_a(c: &mut Cpu) {
    adapt(c, fs_rewards_on_widget_menu_a_entry)
}

fn fs_rewards_on_widget_menu_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(2);
    let index = a.d(3);
    Ok(Out::raw(fs_rewards_on_widget_menu(c, this, event, index)?))
}

/// The locale keys (`kT_EventPk1Race_b`, `kT_EventPk2Race_b`, `kT_EventAllPeakRace_b`,
/// `kT_EventPk1Jam_b`, `kT_EventPk2Jam_b`, `kT_EventAllPeakJam_b`) of the peak challenge events 6
/// to 11: the old body's six-entry jump table (`0x46ff40`) picks the string address.
pub const FS_EVENT_KEYS: [u32; 6] = [
    la(0x0047_0000, -0x130),
    la(0x0047_0000, -0x120),
    la(0x0047_0000, -0x110),
    la(0x0047_0000, -0xf8),
    la(0x0047_0000, -0xe8),
    la(0x0047_0000, -0xd8),
];

/// `FE_GetEventNameText(id)` (0x1fd190): the localised name of the peak challenge event `id`
/// (6 to 11, tested on the low word, `addiu` and unsigned compare), through the locale object's
/// string-table slot; 0 for any other id. Returns the lookup's `v0`.
pub fn fs_event_name_text(c: &mut Cpu, id: u64) -> R<u64> {
    let index = (id as u32).wrapping_sub(6);
    if index >= 6 {
        return Ok(0);
    }
    fs_locale_text(c, FS_EVENT_KEYS[index as usize])
}
pub fn fs_event_name_text_a(c: &mut Cpu) {
    adapt(c, fs_event_name_text_a_entry)
}

fn fs_event_name_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(0);
    Ok(Out::raw(fs_event_name_text(c, id)?))
}

pub const FS_PLAY_OBJECT_ANIM: u32 = 0x0020_a6f0;
pub const FS_AUDIO_INSTANCE: u32 = 0x0028_b180;
pub const FS_PLAY_FE_SOUND: u32 = 0x0029_4f78;
pub const FS_PA_SAY_RACE_INTRO: u32 = 0x002a_31c0;
/// The owner string (`0x46e4e8`) every `PlayObjectAnim` call of the screen gets as its third argument.
pub const FS_ANIM_OWNER: u32 = la(0x0047_0000, -0x1b18);

/// `OVScreenFreestylePre_OnActivate(this, a1, a2, a3)` (0x1fc768): the `UIState` base activation
/// with the incoming lanes, the back end's interface 0 asked for (result unused), then the
/// screen's animations started through `PlayObjectAnim(this, name, owner)`: `0x4a2508`, then
/// `0x46fdf8` when the first word of the game mode manager (`SSXApp + 0xc0`, the pointer read
/// before the first call; its `heat_num` after it, through the address-keyed manager reader) is
/// 2 and `0x4a2510` otherwise, then (the byte at
/// `0x535c11` is 2, read after those) `0x4a2518` and `0x46fdd8`; finally the front-end sound 14
/// is played and the pre-race announcement started, both through the audio system singleton.
/// Returns the last call's `v0`.
pub fn fs_pre_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    let owner = FS_ANIM_OWNER as u64;
    call(c, UISTATE_ON_ACTIVATE, &[this, a1, a2, a3])?;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 0])?;
    let app = gpw(c, FS_GP_APP);
    let manager = rd(c, app, FS_APP_MANAGER) as u32;
    call(
        c,
        FS_PLAY_OBJECT_ANIM,
        &[this, la(0x004a_0000, 0x2508) as u64, owner],
    )?;
    let second = if read_game_mode_man(c, manager, |m| m.heat_num) != 2 {
        la(0x004a_0000, 0x2510)
    } else {
        la(0x0047_0000, -0x208)
    };
    call(c, FS_PLAY_OBJECT_ANIM, &[this, second as u64, owner])?;
    if c.lb(FS_STATE_KIND) == 2 {
        call(
            c,
            FS_PLAY_OBJECT_ANIM,
            &[this, la(0x004a_0000, 0x2518) as u64, owner],
        )?;
        call(
            c,
            FS_PLAY_OBJECT_ANIM,
            &[this, la(0x0047_0000, -0x228) as u64, owner],
        )?;
    }
    let audio = call(c, FS_AUDIO_INSTANCE, &[])?;
    call(c, FS_PLAY_FE_SOUND, &[audio, 0xe])?;
    let audio = call(c, FS_AUDIO_INSTANCE, &[])?;
    call(c, FS_PA_SAY_RACE_INTRO, &[audio])?;
    Ok(())
}
pub fn fs_pre_on_activate_a(c: &mut Cpu) {
    adapt(c, fs_pre_on_activate_a_entry)
}

fn fs_pre_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    fs_pre_on_activate(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

// Callees of the pre-event screen's setup (the names are Ghidra's / the reference's).
pub const FS_OVERLAY_MENU_INIT: u32 = 0x0020_d1d8;
pub const FS_TRACK_NAME: u32 = 0x0014_4bf0;
pub const FS_WIDE_FROM_ASCII: u32 = 0x002c_2540;
pub const FS_WIDE_FORMAT: u32 = 0x002c_27c0;
pub const FS_WIDE_NUMBER: u32 = 0x002c_26d0;
pub const FS_RIDER_VALUE: u32 = 0x0023_8590;
pub const FS_GET_HUMAN_RIDER: u32 = 0x0014_6e98;
pub const FS_GET_CHARACTER: u32 = 0x0014_7398;
pub const FS_GET_ALT_CHARACTER: u32 = 0x0014_7410;
pub const FS_DISPLAY_NAME: u32 = 0x0014_eec8;
pub const FS_HIGH_SCORE: u32 = 0x0015_5130;
pub const FS_HIDE_OBJECT: u32 = 0x0039_e8b8;
pub const FS_SHOW_OBJECT: u32 = 0x0039_e948;
/// The four-word rider table (`0x536708`; the word at `+8` is also the rider the standings
/// handler is asked about).
pub const FS_RIDER_TABLE: u32 = 0x0053_6708;

// Strings and screen-object names (addresses in the image).
pub const FS_STR_SCREEN_A: u32 = 0x0046_fc90;
pub const FS_STR_SCREEN_B: u32 = 0x0046_e378;
pub const FS_STR_TITLE: u32 = 0x0046_e388;
pub const FS_STR_MODE_1: u32 = 0x0046_e398;
pub const FS_STR_MODE_2: u32 = 0x0046_e3a8;
pub const FS_STR_MODE_3: u32 = 0x0046_e3c0;
pub const FS_STR_TITLE_FORMAT: u32 = 0x004a_2140;
pub const FS_STR_HEAD_A: u32 = 0x0046_fca0;
pub const FS_STR_HEAD_B: u32 = 0x0046_fcb0;
pub const FS_STR_HEAD_A_ONE: u32 = 0x0046_fcc0;
pub const FS_STR_HEAD_B_ONE: u32 = 0x0046_fcd8;
pub const FS_STR_HEAD_A_OTHER: u32 = 0x0046_fd08;
/// Used both as the first widget's text (with a kind byte) and the second's (the other event kinds).
pub const FS_STR_HEAD_SHARED: u32 = 0x0046_fd20;
pub const FS_STR_HEAD_B_MODE_1: u32 = 0x0046_fd38;
pub const FS_STR_HEAD_B_MODE_OTHER: u32 = 0x0046_fd58;
pub const FS_STR_BEHIND: u32 = 0x0046_fcf0;
pub const FS_STR_LEVEL: u32 = 0x0046_e468;
pub const FS_STR_HIDE_BEHIND: u32 = 0x004a_2500;
pub const FS_STR_TIER_1: u32 = 0x0046_fd70;
pub const FS_STR_TIER_2: u32 = 0x0046_fd80;
pub const FS_STR_TIER_3: u32 = 0x0046_fd90;
pub const FS_STR_GOAL_LABEL: u32 = 0x004a_2148;
pub const FS_STR_GOAL_TEXT_2: u32 = 0x0046_fc08;
pub const FS_STR_GOAL_TEXT_OTHER: u32 = 0x0046_fc20;
pub const FS_STR_PRIZE_LABEL: u32 = 0x004a_2158;
pub const FS_STR_PRIZE_HIGH: u32 = 0x0046_e400;
pub const FS_STR_PRIZE_LOW: u32 = 0x0046_fda0;
pub const FS_STR_PRIZE_HIDE_A: u32 = 0x0046_fdb0;
pub const FS_STR_PRIZE_HIDE_B: u32 = 0x0046_fdc8;
pub const FS_STR_ROW_NAME: u32 = 0x0046_e418;
pub const FS_STR_ROW_VALUE: u32 = 0x0046_e428;
pub const FS_STR_ROW_TOTAL: u32 = 0x0046_e438;
pub const FS_STR_ROW_SUM: u32 = 0x0046_e448;
pub const FS_STR_NUMBER: u32 = 0x004a_2138;
pub const FS_STR_EMPTY: u32 = 0x004a_2168;
pub const FS_STR_RIDER_NAME: u32 = 0x004a_2508;
pub const FS_STR_RIDER_POINTS: u32 = 0x004a_2510;
pub const FS_STR_PARTNER_NAME: u32 = 0x004a_2518;
pub const FS_STR_PARTNER_HIDE: u32 = 0x0046_fdd8;
pub const FS_STR_SCORE: u32 = 0x0046_fde8;
/// `gp - 0xfb8`: the gp-relative number format the standings rows use.
pub const FS_GP_NUMBER_FORMAT: i32 = -0xfb8;

/// The scratch buffers the old body kept in its frame, at the frame's offsets from the buffer
/// base: the wide track name, the formatted title, a number/row-id buffer, a short number, the
/// second row-id buffer and the sum buffer (up to the first stack local at `0x780`).
pub const FS_BUF_TRACK: u32 = 0x00;
pub const FS_BUF_TITLE: u32 = 0x70;
pub const FS_BUF_NUM: u32 = 0x140;
pub const FS_BUF_ROW: u32 = 0x160;
pub const FS_BUF_COL: u32 = 0x170;
pub const FS_BUF_SUM: u32 = 0x190;
pub const FS_BUF_SIZE: u32 = 0x780;

/// What the screen's setup keeps in registers and frame locals: the screen, the game mode
/// manager (`fp`), the player interface, the character-name interface, the score interface, the
/// manager's first word (the event kind) and the scratch base.
pub struct FsPre {
    pub this: u64,
    pub manager: u64,
    pub player: u64,
    pub names: u64,
    pub scores: u64,
    pub state: u64,
    pub base: u32,
}

impl FsPre {
    /// The address of the scratch buffer at `offset`.
    pub fn buf(&self, offset: u32) -> u64 {
        sx(self.base.wrapping_add(offset))
    }
}

/// `UIEngine_CreateScreen(engine, this, StrHash(name), 0)` (the engine word is read before the
/// hash call), kept at `this + 0x40` when `keep`, and started (`StartThread(screen, 0, 0)`) when
/// it exists.
pub fn fs_open_screen(c: &mut Cpu, this: u64, name: u32, keep: bool) -> R<()> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[name as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    if keep {
        wr(c, this, SCREEN, screen);
    }
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    Ok(())
}

/// `BELibrary_GetInterface(BELibrary_GetInstance(), index)`.
pub fn fs_interface(c: &mut Cpu, index: u64) -> R<u64> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, index])
}

/// `UIText_SetTextId(widget, StrHash(name))`.
pub fn fs_set_text(c: &mut Cpu, widget: u64, name: u32) -> R<u64> {
    let hash = call(c, STR_HASH, &[name as u64])?;
    call(c, SET_STRING_ID, &[widget, hash])
}

/// The track-name line: the title widget, the wide track name (interface 0's track name), the
/// mode's locale text (mode byte 1, 2 or 3; else 0) and the title formatted from both and set on
/// the widget.
pub fn fs_pre_title(c: &mut Cpu, p: &FsPre, track_interface: u64) -> R<()> {
    let widget = find_named(c, p.this, FS_STR_TITLE as u64)?;
    let track = call(c, FS_TRACK_NAME, &[track_interface])?;
    call(c, FS_WIDE_FROM_ASCII, &[p.buf(FS_BUF_TRACK), track])?;
    let key = match c.lb(FS_STATE_MODE) as i64 {
        1 => FS_STR_MODE_1,
        2 => FS_STR_MODE_2,
        3 => FS_STR_MODE_3,
        _ => 0,
    };
    let text = if key != 0 { fs_locale_text(c, key)? } else { 0 };
    call(
        c,
        FS_WIDE_FORMAT,
        &[
            p.buf(FS_BUF_TITLE),
            FS_STR_TITLE_FORMAT as u64,
            p.buf(FS_BUF_TRACK),
            text,
        ],
    )?;
    call(c, SET_TEXT_BUFFER, &[widget, p.buf(FS_BUF_TITLE)])?;
    Ok(())
}

/// The two header widgets (`0x46fca0`, `0x46fcb0`): with an event kind byte (`0x535c11`)
/// the first gets the fixed text and the second the mode's text (or, for kind 2, is hidden);
/// without one the texts follow the manager's event kind (1: its own pair; 2: the points still
/// behind, from three standings queries, as a locale-formatted number or the plain text, then the
/// second widget hidden and `0x4a2500` hidden; otherwise the other pair).
pub fn fs_pre_header(c: &mut Cpu, p: &FsPre) -> R<()> {
    let first = find_named(c, p.this, FS_STR_HEAD_A as u64)?;
    let second = find_named(c, p.this, FS_STR_HEAD_B as u64)?;
    if c.lb(FS_STATE_KIND) != 0 {
        fs_set_text(c, first, FS_STR_HEAD_SHARED)?;
        if c.lb(FS_STATE_KIND) == 2 {
            wcall(c, second, SET_VISIBLE, &[0])?;
        } else {
            let name = if c.lb(FS_STATE_MODE) == 1 {
                FS_STR_HEAD_B_MODE_1
            } else {
                FS_STR_HEAD_B_MODE_OTHER
            };
            fs_set_text(c, second, name)?;
        }
    } else if p.state == 1 {
        fs_set_text(c, first, FS_STR_HEAD_A_ONE)?;
        fs_set_text(c, second, FS_STR_HEAD_B_ONE)?;
    } else if p.state == 2 {
        let id = c.lw(FS_RIDER_TABLE + 8);
        let first_part = call(c, FS_RIDER_VALUE, &[p.manager, id, 0])?;
        let id = c.lw(FS_RIDER_TABLE + 8);
        let second_part = call(c, FS_RIDER_VALUE, &[p.manager, id, 1])?;
        let total = add32(first_part, second_part as u32);
        let human = call(c, FS_GET_HUMAN_RIDER, &[p.player, 0])?;
        let mine = call(c, FS_RIDER_VALUE, &[p.manager, human, 0])?;
        let behind = sx((total as u32).wrapping_sub(mine as u32));
        if (behind as i64) <= 0 {
            fs_set_text(c, first, FS_STR_LEVEL)?;
        } else {
            let text = fs_locale_text(c, FS_STR_BEHIND)?;
            call(c, FS_WIDE_NUMBER, &[p.buf(FS_BUF_NUM), text, behind])?;
            call(c, SET_TEXT_BUFFER, &[first, p.buf(FS_BUF_NUM)])?;
        }
        wcall(c, second, SET_VISIBLE, &[0])?;
        call(c, FS_HIDE_OBJECT, &[p.this, FS_STR_HIDE_BEHIND as u64])?;
    } else {
        fs_set_text(c, first, FS_STR_HEAD_A_OTHER)?;
        fs_set_text(c, second, FS_STR_HEAD_SHARED)?;
    }
    Ok(())
}

/// The tier markers and the goal label: the three tier objects hidden, then (no event kind byte)
/// the one the manager's event kind selects shown (0 and 1: the first, 2: the second, 3: the
/// third; negative or above 3: none) and the goal label hidden; with a kind byte the goal label's
/// widget gets its text (kind 2 or other).
pub fn fs_pre_tiers(c: &mut Cpu, p: &FsPre) -> R<()> {
    for name in [FS_STR_TIER_1, FS_STR_TIER_2, FS_STR_TIER_3] {
        call(c, FS_HIDE_OBJECT, &[p.this, name as u64])?;
    }
    if c.lb(FS_STATE_KIND) != 0 {
        let label = find_named(c, p.this, FS_STR_GOAL_LABEL as u64)?;
        let name = if c.lb(FS_STATE_KIND) == 2 {
            FS_STR_GOAL_TEXT_2
        } else {
            FS_STR_GOAL_TEXT_OTHER
        };
        fs_set_text(c, label, name)?;
    } else {
        let shown = match p.state as i64 {
            0 | 1 => Some(FS_STR_TIER_1),
            2 => Some(FS_STR_TIER_2),
            3 => Some(FS_STR_TIER_3),
            _ => None,
        };
        if let Some(name) = shown {
            call(c, FS_SHOW_OBJECT, &[p.this, name as u64])?;
        }
        call(c, FS_HIDE_OBJECT, &[p.this, FS_STR_GOAL_LABEL as u64])?;
    }
    Ok(())
}

/// The prize label (`0x4a2158`) and the two prize objects: the text is the low one (`0x46fda0`)
/// below event kind 3 (without a kind byte) and the high one (`0x46e400`) otherwise; the two
/// objects are hidden with a kind byte or for event kinds 1 and 3.
pub fn fs_pre_prize(c: &mut Cpu, p: &FsPre) -> R<()> {
    let label = find_named(c, p.this, FS_STR_PRIZE_LABEL as u64)?;
    let hide = if c.lb(FS_STATE_KIND) != 0 {
        fs_set_text(c, label, FS_STR_PRIZE_HIGH)?;
        true
    } else {
        let name = if (p.state as i64) < 3 {
            FS_STR_PRIZE_LOW
        } else {
            FS_STR_PRIZE_HIGH
        };
        fs_set_text(c, label, name)?;
        p.state == 1 || p.state == 3
    };
    if hide {
        call(c, FS_HIDE_OBJECT, &[p.this, FS_STR_PRIZE_HIDE_A as u64])?;
        call(c, FS_HIDE_OBJECT, &[p.this, FS_STR_PRIZE_HIDE_B as u64])?;
    }
    Ok(())
}

/// `sprintf(buffer, format, row)`, then the screen object named by the formatted string.
pub fn fs_row_widget(c: &mut Cpu, p: &FsPre, buffer: u64, format: u32, row: u64) -> R<u64> {
    call(c, SPRINTF, &[buffer, format as u64, row])?;
    find_named(c, p.this, buffer)
}

/// The character of rider `rider` and the cheat character it looks like (`iCharacters[rider]`,
/// `iCheatCharacters[rider]` of the manager at `manager`), sign-extended. A rider index the game
/// never has (10 and up) keeps the old word reads at `manager + 4 * rider + 0x18 / 0x40`, through
/// a read window (they may land inside the manager).
pub fn fs_rider_characters(c: &mut Cpu, manager: u32, rider: u32) -> (u64, u64) {
    if (rider as usize) < RIDERS {
        let (character, alt) = read_game_mode_man(c, manager, |m: &GameModeMan| {
            (
                m.characters[rider as usize],
                m.cheat_characters[rider as usize],
            )
        });
        return (character as i64 as u64, alt as i64 as u64);
    }
    let record = manager.wrapping_add(rider << 2);
    let word = |c: &mut Cpu, at: u32| c.peek_span(at, 4, |c| c.lw(at));
    let alt = word(c, record.wrapping_add(0x40));
    let character = word(c, record.wrapping_add(0x18));
    (character, alt)
}

/// The three rider rows (`row` 1 to 3, the rider ids from the table at `0x536708`, skipping the
/// human rider's slot once): the name widget gets the rider's display name; the value widget the
/// standings value (kind 2 with event kind 3, else 0) as a number; the total widget either the
/// empty text (with a kind byte, or event kind other than 2) or the standings value 1 and, in a
/// second widget, the sum of values 0 and 1.
pub fn fs_pre_rows(c: &mut Cpu, p: &FsPre) -> R<()> {
    let num = p.buf(FS_BUF_NUM);
    let mut slot = FS_RIDER_TABLE as u64;
    let mut row = 1u64;
    loop {
        let mut rider = rd(c, slot, 0);
        let human = call(c, FS_GET_HUMAN_RIDER, &[p.player, 0])?;
        if rider == human {
            slot = addi(slot, 4);
            rider = rd(c, slot, 0);
        }
        let widget = fs_row_widget(c, p, num, FS_STR_ROW_NAME, row)?;
        if widget != 0 {
            let (character, alt) = fs_rider_characters(c, p.manager as u32, rider as u32);
            let name = call(c, FS_DISPLAY_NAME, &[p.names, character, alt])?;
            call(c, SET_STRING, &[widget, name])?;
        }
        let widget = fs_row_widget(c, p, num, FS_STR_ROW_VALUE, row)?;
        if widget != 0 {
            let kind = if p.state == 3 { 2 } else { 0 };
            let value = call(c, FS_RIDER_VALUE, &[p.manager, rider, kind])?;
            call(
                c,
                SPRINTF,
                &[p.buf(FS_BUF_ROW), FS_STR_NUMBER as u64, value],
            )?;
            call(c, SET_STRING, &[widget, p.buf(FS_BUF_ROW)])?;
        }
        let widget = fs_row_widget(c, p, num, FS_STR_ROW_TOTAL, row)?;
        if c.lb(FS_STATE_KIND) == 0 && p.state == 2 {
            let format = sx(gp_at(c, FS_GP_NUMBER_FORMAT));
            let wins = call(c, FS_RIDER_VALUE, &[p.manager, rider, 1])?;
            call(c, SPRINTF, &[p.buf(FS_BUF_ROW), format, wins])?;
            call(c, SET_STRING, &[widget, p.buf(FS_BUF_ROW)])?;
            let sum_widget = fs_row_widget(c, p, p.buf(FS_BUF_COL), FS_STR_ROW_SUM, row)?;
            let first = call(c, FS_RIDER_VALUE, &[p.manager, rider, 0])?;
            let second = call(c, FS_RIDER_VALUE, &[p.manager, rider, 1])?;
            let sum = add32(first, second as u32);
            let format = sx(gp_at(c, FS_GP_NUMBER_FORMAT));
            call(c, SPRINTF, &[p.buf(FS_BUF_SUM), format, sum])?;
            call(c, SET_STRING, &[sum_widget, p.buf(FS_BUF_SUM)])?;
        } else {
            call(c, SET_STRING, &[widget, FS_STR_EMPTY as u64])?;
        }
        row = addi(row, 1);
        slot = addi(slot, 4);
        if (row as i64) >= 4 {
            return Ok(());
        }
    }
}

/// The player's own lines: the name widget (`0x4a2508`) gets the human rider's display name, the
/// points widget (`0x4a2510`) the standings value as a number (no kind byte, event kind 2) or the
/// empty text, the partner widget (`0x4a2518`) the second human rider's name (kind byte 2) or is
/// hidden (with `0x46fdd8`), and the score widget (`0x46fde8`) gets interface 8's high score.
/// Returns the last `SetString` result.
pub fn fs_pre_rider(c: &mut Cpu, p: &FsPre) -> R<()> {
    let num = p.buf(FS_BUF_NUM);
    let human = call(c, FS_GET_HUMAN_RIDER, &[p.player, 0])?;
    let widget = find_named(c, p.this, FS_STR_RIDER_NAME as u64)?;
    let character = call(c, FS_GET_CHARACTER, &[p.player, human])?;
    let alt = call(c, FS_GET_ALT_CHARACTER, &[p.player, human])?;
    let name = call(c, FS_DISPLAY_NAME, &[p.names, character, alt])?;
    call(c, SET_STRING, &[widget, name])?;
    let widget = find_named(c, p.this, FS_STR_RIDER_POINTS as u64)?;
    if c.lb(FS_STATE_KIND) == 0 && p.state == 2 {
        let human = call(c, FS_GET_HUMAN_RIDER, &[p.player, 0])?;
        let points = call(c, FS_RIDER_VALUE, &[p.manager, human, 0])?;
        call(c, SPRINTF, &[num, FS_STR_NUMBER as u64, points])?;
        call(c, SET_STRING, &[widget, num])?;
    } else {
        call(c, SET_STRING, &[widget, FS_STR_EMPTY as u64])?;
    }
    let widget = find_named(c, p.this, FS_STR_PARTNER_NAME as u64)?;
    if c.lb(FS_STATE_KIND) == 2 {
        let partner = call(c, FS_GET_HUMAN_RIDER, &[p.player, 1])?;
        let character = call(c, FS_GET_CHARACTER, &[p.player, partner])?;
        let alt = call(c, FS_GET_ALT_CHARACTER, &[p.player, partner])?;
        let name = call(c, FS_DISPLAY_NAME, &[p.names, character, alt])?;
        call(c, SET_STRING, &[widget, name])?;
    } else {
        wcall(c, widget, SET_VISIBLE, &[0])?;
        call(c, FS_HIDE_OBJECT, &[p.this, FS_STR_PARTNER_HIDE as u64])?;
    }
    let widget = find_named(c, p.this, FS_STR_SCORE as u64)?;
    let score = call(c, FS_HIGH_SCORE, &[p.scores, 0])?;
    call(c, SPRINTF, &[num, FS_STR_NUMBER as u64, score])?;
    call(c, SET_STRING, &[widget, num])?;
    Ok(())
}

/// `OVScreenFreestylePre_Init(this)` (0x1fbd20): creates and starts the two screens (`0x46fc90`,
/// kept at `+0x40`, and `0x46e378`), the overlay menu init, fetches the back-end interfaces 0
/// (track), 1 (players), 2 (character names) and 8 (scores), the game mode manager
/// (`SSXApp + 0xc0`) and its first word (`heat_num`, through the address-keyed manager reader),
/// then fills the screen: the track title, the two header
/// lines, the tier markers, the prize line, the three rider rows and the player's own lines.
/// The scratch the formatting uses lives below `sp` in the old frame's layout. Returns the last
/// call's `v0`.
pub fn fs_pre_init(c: &mut Cpu, this: u64) -> R<()> {
    fs_open_screen(c, this, FS_STR_SCREEN_A, true)?;
    fs_open_screen(c, this, FS_STR_SCREEN_B, false)?;
    call(c, FS_OVERLAY_MENU_INIT, &[this])?;
    let track_interface = fs_interface(c, 0)?;
    let player = sx(fs_interface(c, 1)? as u32);
    let names = sx(fs_interface(c, 2)? as u32);
    let scores = sx(fs_interface(c, 8)? as u32);
    let app = gpw(c, FS_GP_APP);
    let manager = rd(c, app, FS_APP_MANAGER);
    let state = read_game_mode_man(c, manager as u32, |m| m.heat_num) as i64 as u64;
    lend(c, FS_BUF_SIZE, |c, base| -> R<_> {
        let p = FsPre {
            this,
            manager,
            player,
            names,
            scores,
            state,
            base,
        };
        fs_pre_title(c, &p, track_interface)?;
        fs_pre_header(c, &p)?;
        fs_pre_tiers(c, &p)?;
        fs_pre_prize(c, &p)?;
        fs_pre_rows(c, &p)?;
        fs_pre_rider(c, &p)
    })
}
pub fn fs_pre_init_a(c: &mut Cpu) {
    adapt(c, fs_pre_init_a_entry)
}

fn fs_pre_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    fs_pre_init(c, this)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// Installation.

/// Installed replacements.
/// BoltFile_CacheInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bolt_cache_init_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0019ce68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(bolt_cache_init_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        if bolt_cache_init(c, this).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_8ee8, opt_game_ctor_a, "cFEStateOptionsGame_ctor"),
    (
        0x0018_95f0,
        opt_game_on_activate_a,
        "cFEStateOptionsGame_OnActivate",
    ),
    (
        0x0018_9610,
        opt_game_on_child_event_a,
        "cFEStateOptionsGame_OnChildEvent",
    ),
    (
        0x0018_9958,
        opt_game_on_widget_notify_a,
        "cFEStateOptionsGame_OnWidgetNotify",
    ),
    (0x0018_9970, opt_game_v21_a, "cFEStateOptionsGame_v21"),
    (
        0x0018_9980,
        opt_game_on_widget_action_a,
        "cFEStateOptionsGame_OnWidgetAction",
    ),
    (
        0x0018_9d60,
        opt_game_refresh_list_boxes_a,
        "cFEStateOptionsGame_RefreshListBoxes",
    ),
    (0x0018_d240, opt_save_ctor_a, "cFEStateOptionsSaveLoad_ctor"),
    (0x0018_d280, opt_save_init_a, "cFEStateOptionsSaveLoad_Init"),
    (
        0x0018_d2e8,
        opt_save_on_widget_created_a,
        "cFEStateOptionsSaveLoad_OnWidgetCreated",
    ),
    (
        0x0018_d3c0,
        opt_save_on_render_a,
        "cFEStateOptionsSaveLoad_OnRender",
    ),
    (
        0x0018_d438,
        opt_save_on_widget_notify_a,
        "cFEStateOptionsSaveLoad_OnWidgetNotify",
    ),
    (
        0x0018_d460,
        opt_save_on_child_event_a,
        "cFEStateOptionsSaveLoad_OnChildEvent",
    ),
    (
        0x0018_d648,
        opt_save_on_widget_action_a,
        "cFEStateOptionsSaveLoad_OnWidgetAction",
    ),
    (0x0019_cdf0, bolt_cache_ctor_a, "BoltFile_CacheCtor"),
    (0x0019_ce20, bolt_cache_dtor_a, "BoltFile_CacheDtor"),
    (0x0019_ce68, bolt_cache_init_a, "BoltFile_CacheInit"),
    (0x0019_cf40, bolt_cache_shutdown_a, "BoltFile_CacheShutdown"),
    (0x0019_d000, bolt_unpack_slot_a, "BoltFile_UnpackSlot"),
    (
        0x0019_d140,
        bolt_start_next_queued_a,
        "BoltFile_StartNextQueued",
    ),
    (0x0019_d3b0, bolt_find_free_slot_a, "BoltFile_FindFreeSlot"),
    (
        0x0019_d428,
        bolt_find_slot_by_name_a,
        "BoltFile_FindSlotByName",
    ),
    (0x0019_d4b8, bolt_free_slot_a, "BoltFile_FreeSlot"),
    (0x0019_d578, bolt_ensure_budget_a, "BoltFile_EnsureBudget"),
    (0x0019_d738, bolt_evict_bytes_a, "BoltFile_EvictBytes"),
    (0x0019_da10, bolt_acquire_a, "BoltFile_Acquire"),
    (0x0019_dc20, bolt_release_a, "BoltFile_Release"),
    (
        0x0019_dd10,
        bolt_compare_model_slots_a,
        "BoltFile_CompareModelSlots",
    ),
    (
        0x0019_de18,
        bolt_compare_texture_slots_a,
        "BoltFile_CompareTextureSlots",
    ),
    (0x0019_e238, bolt_is_loaded_a, "BoltFile_IsLoaded"),
    (0x0019_e2b0, bolt_get_data_a, "BoltFile_GetData"),
    (0x0019_e330, bolt_detach_data_a, "BoltFile_DetachData"),
    (0x001c_eea0, gal_ctor_a, "cFEStateRewardGallery_ctor"),
    (0x001c_f0b0, gal_init_a, "cFEStateRewardGallery_Init"),
    (0x001c_f238, gal_update_a, "cFEStateRewardGallery_Update"),
    (
        0x001c_f270,
        gal_handle_input_a,
        "cFEStateRewardGallery_HandleInput",
    ),
    (
        0x001c_f820,
        gal_on_widget_created_a,
        "cFEStateRewardGallery_OnWidgetCreated",
    ),
    (
        0x001c_fd18,
        gal_on_child_event_a,
        "cFEStateRewardGallery_OnChildEvent",
    ),
    (
        0x001c_fdd0,
        gal_find_texture_a,
        "cFEStateRewardGallery_FindTextureByName",
    ),
    (
        0x001c_fe60,
        gal_request_shape_a,
        "cFEStateRewardGallery_RequestShapeLoad",
    ),
    (
        0x001c_ff10,
        gal_poll_shape_a,
        "cFEStateRewardGallery_PollShapeLoad",
    ),
    (
        0x001c_fff8,
        gal_register_textures_a,
        "cFEStateRewardGallery_RegisterTextures",
    ),
    (
        0x001d_00c0,
        gal_release_textures_a,
        "cFEStateRewardGallery_ReleaseTextures",
    ),
    (
        0x001d_0180,
        gal_init_pages_a,
        "cFEStateRewardGallery_InitPages",
    ),
    (
        0x001d_0238,
        galb_check_rewards_ready_a,
        "cFEStateRewardGallery_CheckRewardsReady",
    ),
    (
        0x001d_0320,
        galb_purchase_item_a,
        "cFEStateRewardGallery_PurchaseItem",
    ),
    (
        0x001d_03f8,
        galb_view_item_a,
        "cFEStateRewardGallery_ViewItem",
    ),
    (
        0x001d_0510,
        galb_open_buy_popup_a,
        "cFEStateRewardGallery_OpenBuyPopup",
    ),
    (
        0x001d_05f0,
        galb_is_item_owned_a,
        "cFEStateRewardGallery_IsItemOwned",
    ),
    (
        0x001d_0648,
        galb_update_help_text_a,
        "cFEStateRewardGallery_UpdateHelpText",
    ),
    (
        0x001d_0890,
        galb_refresh_row_icons_a,
        "cFEStateRewardGallery_RefreshRowIcons",
    ),
    (
        0x001d_0b00,
        galb_refresh_page_a,
        "cFEStateRewardGallery_RefreshPage",
    ),
    (
        0x001d_0bc8,
        galb_update_page_text_a,
        "cFEStateRewardGallery_UpdatePageText",
    ),
    (
        0x001d_0d30,
        galb_update_item_info_a,
        "cFEStateRewardGallery_UpdateItemInfo",
    ),
    (
        0x001d_0e78,
        galb_update_cash_text_a,
        "cFEStateRewardGallery_UpdateCashText",
    ),
    (
        0x001d_0eb8,
        galb_update_count_text_a,
        "cFEStateRewardGallery_UpdateCountText",
    ),
    (
        0x001d_10a8,
        galb_update_scroll_arrows_a,
        "cFEStateRewardGallery_UpdateScrollArrows",
    ),
    (
        0x001d_1460,
        galb_ca_ctor_a,
        "cFEStateRewardGalleryConceptArts_ctor",
    ),
    (
        0x001d_14c8,
        galb_icon_path_a,
        "cFEStateRewardGalleryConceptArts_GetIconPath",
    ),
    (
        0x001d_1528,
        galb_ca_init_buttons_a,
        "cFEStateRewardGalleryConceptArts_InitButtons",
    ),
    (
        0x001d_15c0,
        galb_ca_clear_item_flags_a,
        "cFEStateRewardGalleryConceptArts_ClearItemFlags",
    ),
    (0x001d_1aa0, prev_ctor_a, "cFEStatePreviewReward_ctor"),
    (0x001d_1b68, prev_dtor_a, "cFEStatePreviewReward_dtor"),
    (0x001d_1c08, prev_init_a, "cFEStatePreviewReward_Init"),
    (
        0x001d_1c98,
        prev_on_widget_created_a,
        "cFEStatePreviewReward_OnWidgetCreated",
    ),
    (
        0x001d_1f78,
        prev_on_widget_notify_a,
        "cFEStatePreviewReward_OnWidgetNotify",
    ),
    (0x001d_1fb0, prev_update_a, "cFEStatePreviewReward_Update"),
    (
        0x001d_1ff0,
        prev_handle_input_a,
        "cFEStatePreviewReward_HandleInput",
    ),
    (
        0x001d_20d8,
        prev_set_item_a,
        "cFEStatePreviewReward_SetItem",
    ),
    (
        0x001d_2150,
        prev_request_image_a,
        "cFEStatePreviewReward_RequestImage",
    ),
    (0x001d_df48, opt_game_ctor_2_a, "cFEStateOptionsGame_ctor_2"),
    (0x001d_df80, opt_game_dtor_a, "cFEStateOptionsGame_dtor"),
    (
        0x001d_dfa8,
        opt_game_on_deactivate_a,
        "cFEStateOptionsGame_OnDeactivate",
    ),
    (
        0x001d_e0f0,
        opt_save_ctor_2_a,
        "cFEStateOptionsSaveLoad_ctor_2",
    ),
    (0x001d_e128, opt_save_dtor_a, "cFEStateOptionsSaveLoad_dtor"),
    (0x001f_bd20, fs_pre_init_a, "OVScreenFreestylePre_Init"),
    (
        0x001f_c768,
        fs_pre_on_activate_a,
        "OVScreenFreestylePre_OnActivate",
    ),
    (0x001f_d190, fs_event_name_text_a, "FE_GetEventNameText"),
    (
        0x001f_f748,
        fs_rewards_on_widget_menu_a,
        "cOVState_REWARDS_onWidgetMenu",
    ),
    (0x0020_8498, map_init_a, "OVScreenMap_Init"),
    (
        0x0020_8518,
        map_on_widget_created_a,
        "OVScreenMap_OnWidgetCreated",
    ),
    (0x0020_8538, map_transition_in_a, "OVScreenMap_TransitionIn"),
    (0x0020_8558, map_on_activate_a, "OVScreenMap_OnActivate"),
    (0x0020_8588, map_shutdown_a, "OVScreenMap_Shutdown"),
    (
        0x0020_85b8,
        map_on_widget_action_a,
        "OVScreenMap_OnWidgetAction",
    ),
    (
        0x0020_8610,
        map_on_widget_notify_a,
        "OVScreenMap_OnWidgetNotify",
    ),
    (0x0020_8638, map_handle_input_a, "OVScreenMap_HandleInput"),
    (0x0020_8658, map_post_input_a, "OVScreenMap_PostInput"),
    (0x0020_8678, map_update_a, "OVScreenMap_Update"),
    (0x0022_11c8, map_ctor_a, "OVScreenMap_ctor"),
    (0x0022_1228, map_ctor_2_a, "OVScreenMap_ctor_2"),
    (0x0022_1298, map_dtor_a, "OVScreenMap_dtor"),
    (0x0022_12c0, map_v13_a, "OVScreenMap_v13"),
    (0x0022_1e80, fs_pre_dtor_a, "OVScreenFreestylePre_dtor"),
    (0x0022_1ea8, fs_pre_ctor_a, "OVScreenFreestylePre_ctor"),
    // The scratch policy is closed: the world positions, the list lookup and the entry name are
    // owned cores (`ssx3_game_ui`, `module_boundaries`), the name copy is native, and the qsort
    // index buffer is lent to a guest comparator callback (a real boundary).
    (0x0018_8f28, opt_game_init_a, "cFEStateOptionsGame_Init"),
    (
        0x0019_df20,
        bolt_prioritize_models_a,
        "BoltFile_PrioritizeModels",
    ),
    (
        0x0019_e070,
        bolt_prioritize_textures_a,
        "BoltFile_PrioritizeTextures",
    ),
    (
        0x001c_f168,
        gal_on_activate_a,
        "cFEStateRewardGallery_OnActivate",
    ),
    (
        0x001d_0f30,
        galb_update_selection_a,
        "cFEStateRewardGallery_UpdateSelection",
    ),
    (
        0x001d_14d8,
        galb_ca_v26_a,
        "cFEStateRewardGalleryConceptArts_v26",
    ),
    (
        0x001d_2198,
        prev_poll_image_load_a,
        "cFEStatePreviewReward_PollImageLoad",
    ),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin (the old body), with the callees
// faked at their override slots (a gated fake per callee) and vtable targets answered by the
// `miss` hook. Fixture range 0x01540000..0x0154f000: control words, a state object, sixteen
// random objects, a journal and a private area per part; gate word 0x0154f000, magic
// 0x4e313706.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, GAME_GP, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, SP, T1, T2, T3};

    const GATE: u32 = 0x0154_f000;
    const MAGIC: u32 = 0x4e31_3706;
    const AREA: u32 = 0x0154_0000;
    const SEED: u32 = AREA + 0x10;
    const CALL_COUNT: u32 = AREA + 0x14;
    const UNWIND_AT: u32 = AREA + 0x18;
    const ENTRY: u32 = AREA + 0x1c;
    /// The old and the typed side store their `v0` here (eight bytes) when the test asks for it.
    const RESULT: u32 = AREA + 0x20;
    /// A state object: 0x1000 bytes of random words.
    const THIS: u32 = AREA + 0x1000;
    /// Sixteen random objects of 0x400 bytes (what an unknown callee's answer points at).
    const OBJECTS: u32 = AREA + 0x2000;
    /// 512 slots of 16 bytes: the `t0..t3` lanes of the calls that take them.
    const JOURNAL: u32 = AREA + 0x6000;
    /// The private area of the part under test (0x7000 bytes up to the gate word).
    const PART: u32 = AREA + 0x8000;
    const MAX_CALLS: u32 = 3000;
    const FAKE_BASE: u32 = fakes::FAKE;

    fn obj(k: u32) -> u32 {
        OBJECTS + 0x400 * (k % 16)
    }

    /// `gp + offset`: the address of a gp-relative global.
    fn global(offset: i32) -> u32 {
        (GAME_GP as i32 + offset) as u32
    }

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

    /// The fake string hash (of the address of a constant string): a fixture that wants a
    /// `StrHash(name) == field` compare to hit stores `hash_of(name)` in the field.
    fn hash_of(address: u32) -> u64 {
        sx((fakes::mix(address as u64 ^ 0x5bd1_e995) as u32) | 0x100)
    }

    fn set_arg(c: &mut Cpu, index: usize, value: u64) {
        c.g[[A0, A1, A2, A3, T0, T1, T2, T3][index]][0] = value;
    }

    /// `bytes` of random words at `address`.
    fn fill(c: &mut Cpu, address: u32, bytes: u32, rng: &mut Rng) {
        for off in (0..bytes).step_by(4) {
            c.bus.write32(address + off, rng.next_u32());
        }
    }

    /// A vtable of `slots` entries (8 bytes each, `{ i16 delta; i16 0; u32 fn }`) at `at`: the
    /// deltas come from `deltas` by slot, the targets are `FAKE_BASE + 0x10 * slot` (the `miss`
    /// hook answers them).
    fn make_vtable(c: &mut Cpu, at: u32, slots: u32, deltas: &[i16]) {
        for slot in 0..slots {
            let delta = deltas[slot as usize % deltas.len()];
            c.bus.write16(at + 8 * slot, delta as u16);
            c.bus.write16(at + 8 * slot + 2, 0);
            c.bus.write32(at + 8 * slot + 4, FAKE_BASE + 0x10 * slot);
        }
    }

    /// The default answer of an unknown callee and the shared ones; a part answers first.
    fn answer(c: &mut Cpu, entry: u32, target: u32, h: u64, regs: [u64; 6]) -> u64 {
        if let Some(value) = parts_answer(c, entry, target, h, regs) {
            return value;
        }
        match target {
            STR_HASH => hash_of(regs[0] as u32),
            _ => sx(obj((h >> 40) as u32)),
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let regs = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0],
        ];
        let lanes = [c.g[T0][0], c.g[T1][0], c.g[T2][0], c.g[T3][0]];
        let entry = c.bus.read32(ENTRY);
        fakes::fake_call(c, target);
        // The callees that take `t0..` record them: the oracle does not compare those lanes.
        // A stack-window pointer is journaled as a marker (the two sides lay their scratch out
        // differently).
        let sp = difftest::SP;
        for (k, lane) in lanes
            .iter()
            .enumerate()
            .take(parts_taken(entry, target).min(4))
        {
            let word = *lane as u32;
            let word = if (sp.wrapping_sub(0x4000)..sp).contains(&word) {
                0x5757_5757
            } else {
                word
            };
            c.bus.write32(JOURNAL + 16 * (n % 512) + 4 * k as u32, word);
        }
        let seed = c.bus.read32(SEED) as u64;
        let h = fakes::mix(seed << 40 ^ (n as u64) << 20 ^ target as u64);
        let value = answer(c, entry, target, h, regs);
        if n % 3 == 1 {
            parts_mutate(c, entry, h);
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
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
                    // A callee whose owned core the typed side uses instead of a call runs real
                    // here and leaves the comparison (`fakes::fold`).
                    if c.bus.read32(GATE) == MAGIC && folded_for(c.bus.read32(ENTRY), $address) {
                        return fakes::fold(c, $old);
                    }
                    // Faked only while a fixture of this module runs, and only for the callees the
                    // entry under test lists (`//@callees`); otherwise the real body runs.
                    if c.bus.read32(GATE) != MAGIC || !faked_for(c.bus.read32(ENTRY), $address) {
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
            fake_00144bf0,
            ssx3_ee::s01::OVERRIDE_00144BF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4bf0
        ),
        (
            fake_00146d98,
            ssx3_ee::s01::OVERRIDE_00146D98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_6d98
        ),
        (
            fake_00146e98,
            ssx3_ee::s01::OVERRIDE_00146E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_6e98
        ),
        (
            fake_00147138,
            ssx3_ee::s01::OVERRIDE_00147138,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7138
        ),
        (
            fake_00147398,
            ssx3_ee::s01::OVERRIDE_00147398,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7398
        ),
        (
            fake_00147410,
            ssx3_ee::s01::OVERRIDE_00147410,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7410
        ),
        (
            fake_00147488,
            ssx3_ee::s01::OVERRIDE_00147488,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7488
        ),
        (
            fake_0014a130,
            ssx3_ee::s01::OVERRIDE_0014A130,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_a130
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
            fake_0014de28,
            ssx3_ee::s01::OVERRIDE_0014DE28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_de28
        ),
        (
            fake_0014eec8,
            ssx3_ee::s01::OVERRIDE_0014EEC8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_eec8
        ),
        (
            fake_0014f4f8,
            ssx3_ee::s01::OVERRIDE_0014F4F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_f4f8
        ),
        (
            fake_00150928,
            ssx3_ee::s01::OVERRIDE_00150928,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_0928
        ),
        (
            fake_00155130,
            ssx3_ee::s01::OVERRIDE_00155130,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_5130
        ),
        (
            fake_00156a10,
            ssx3_ee::s01::OVERRIDE_00156A10,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_6a10
        ),
        (
            fake_00156a38,
            ssx3_ee::s01::OVERRIDE_00156A38,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_6a38
        ),
        (
            fake_001572f0,
            ssx3_ee::s01::OVERRIDE_001572F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_72f0
        ),
        (
            fake_00157468,
            ssx3_ee::s01::OVERRIDE_00157468,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_7468
        ),
        (
            fake_00157f20,
            ssx3_ee::s01::OVERRIDE_00157F20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_7f20
        ),
        (
            fake_0015a478,
            ssx3_ee::s01::OVERRIDE_0015A478,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_a478
        ),
        (
            fake_00189d60,
            ssx3_ee::s02::OVERRIDE_00189D60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0018_9d60
        ),
        (
            fake_00194498,
            ssx3_ee::s02::OVERRIDE_00194498,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_4498
        ),
        (
            fake_00198af0,
            ssx3_ee::s03::OVERRIDE_00198AF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_8af0
        ),
        (
            fake_0019cb38,
            ssx3_ee::s03::OVERRIDE_0019CB38,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_cb38
        ),
        (
            fake_0019cb60,
            ssx3_ee::s03::OVERRIDE_0019CB60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_cb60
        ),
        (
            fake_0019ce68,
            ssx3_ee::s03::OVERRIDE_0019CE68,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_ce68
        ),
        (
            fake_0019cf40,
            ssx3_ee::s03::OVERRIDE_0019CF40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_cf40
        ),
        (
            fake_0019d000,
            ssx3_ee::s03::OVERRIDE_0019D000,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_d000
        ),
        (
            fake_0019d578,
            ssx3_ee::s03::OVERRIDE_0019D578,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_d578
        ),
        (
            fake_0019d738,
            ssx3_ee::s03::OVERRIDE_0019D738,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_d738
        ),
        (
            fake_0019d8b8,
            ssx3_ee::s03::OVERRIDE_0019D8B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_d8b8
        ),
        (
            fake_0019da10,
            ssx3_ee::s03::OVERRIDE_0019DA10,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_da10
        ),
        (
            fake_0019dc20,
            ssx3_ee::s03::OVERRIDE_0019DC20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_dc20
        ),
        (
            fake_0019e238,
            ssx3_ee::s03::OVERRIDE_0019E238,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_e238
        ),
        (
            fake_0019e2b0,
            ssx3_ee::s03::OVERRIDE_0019E2B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_e2b0
        ),
        (
            fake_0019e960,
            ssx3_ee::s03::OVERRIDE_0019E960,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_e960
        ),
        (
            fake_0019eba0,
            ssx3_ee::s03::OVERRIDE_0019EBA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_eba0
        ),
        (
            fake_001a0548,
            ssx3_ee::s03::OVERRIDE_001A0548,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_0548
        ),
        (
            fake_001a1cd0,
            ssx3_ee::s03::OVERRIDE_001A1CD0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_1cd0
        ),
        (
            fake_001caa18,
            ssx3_ee::s04::OVERRIDE_001CAA18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_aa18
        ),
        (
            fake_001caba8,
            ssx3_ee::s04::OVERRIDE_001CABA8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_aba8
        ),
        (
            fake_001ceea0,
            ssx3_ee::s04::OVERRIDE_001CEEA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_eea0
        ),
        (
            fake_001cfdd0,
            ssx3_ee::s04::OVERRIDE_001CFDD0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_fdd0
        ),
        (
            fake_001cfe60,
            ssx3_ee::s04::OVERRIDE_001CFE60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_fe60
        ),
        (
            fake_001cff10,
            ssx3_ee::s04::OVERRIDE_001CFF10,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_ff10
        ),
        (
            fake_001cfff8,
            ssx3_ee::s04::OVERRIDE_001CFFF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_fff8
        ),
        (
            fake_001d0180,
            ssx3_ee::s04::OVERRIDE_001D0180,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_0180
        ),
        (
            fake_001d0238,
            ssx3_ee::s04::OVERRIDE_001D0238,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_0238
        ),
        (
            fake_001d1aa0,
            ssx3_ee::s04::OVERRIDE_001D1AA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_1aa0
        ),
        (
            fake_001d20d8,
            ssx3_ee::s04::OVERRIDE_001D20D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_20d8
        ),
        (
            fake_001d2150,
            ssx3_ee::s04::OVERRIDE_001D2150,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_2150
        ),
        (
            fake_001d2198,
            ssx3_ee::s04::OVERRIDE_001D2198,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_2198
        ),
        (
            fake_001d22f0,
            ssx3_ee::s04::OVERRIDE_001D22F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_22f0
        ),
        (
            fake_001d2598,
            ssx3_ee::s04::OVERRIDE_001D2598,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_2598
        ),
        (
            fake_001d99c8,
            ssx3_ee::s04::OVERRIDE_001D99C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_99c8
        ),
        (
            fake_001ffd08,
            ssx3_ee::s05::OVERRIDE_001FFD08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_fd08
        ),
        (
            fake_002006b8,
            ssx3_ee::s05::OVERRIDE_002006B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_06b8
        ),
        (
            fake_00200700,
            ssx3_ee::s05::OVERRIDE_00200700,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_0700
        ),
        (
            fake_002009d0,
            ssx3_ee::s05::OVERRIDE_002009D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_09d0
        ),
        (
            fake_00200a70,
            ssx3_ee::s05::OVERRIDE_00200A70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_0a70
        ),
        (
            fake_00200ac0,
            ssx3_ee::s05::OVERRIDE_00200AC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_0ac0
        ),
        (
            fake_00200af0,
            ssx3_ee::s05::OVERRIDE_00200AF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_0af0
        ),
        (
            fake_002018a8,
            ssx3_ee::s05::OVERRIDE_002018A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_18a8
        ),
        (
            fake_00202738,
            ssx3_ee::s05::OVERRIDE_00202738,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_2738
        ),
        (
            fake_00202768,
            ssx3_ee::s05::OVERRIDE_00202768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_2768
        ),
        (
            fake_00202770,
            ssx3_ee::s05::OVERRIDE_00202770,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_2770
        ),
        (
            fake_00202828,
            ssx3_ee::s05::OVERRIDE_00202828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_2828
        ),
        (
            fake_0020a380,
            ssx3_ee::s05::OVERRIDE_0020A380,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_a380
        ),
        (
            fake_0020a430,
            ssx3_ee::s05::OVERRIDE_0020A430,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_a430
        ),
        (
            fake_0020a6f0,
            ssx3_ee::s05::OVERRIDE_0020A6F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_a6f0
        ),
        (
            fake_0020d1d8,
            ssx3_ee::s05::OVERRIDE_0020D1D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_d1d8
        ),
        (
            fake_0020e900,
            ssx3_ee::s05::OVERRIDE_0020E900,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_e900
        ),
        (
            fake_00228c08,
            ssx3_ee::s05::OVERRIDE_00228C08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0022_8c08
        ),
        (
            fake_00238590,
            ssx3_ee::s06::OVERRIDE_00238590,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_8590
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
            fake_0029ed90,
            ssx3_ee::s08::OVERRIDE_0029ED90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0029_ed90
        ),
        (
            fake_002a31c0,
            ssx3_ee::s08::OVERRIDE_002A31C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002a_31c0
        ),
        (
            fake_002c2540,
            ssx3_ee::s08::OVERRIDE_002C2540,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_2540
        ),
        (
            fake_002c26d0,
            ssx3_ee::s08::OVERRIDE_002C26D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_26d0
        ),
        (
            fake_002c27c0,
            ssx3_ee::s08::OVERRIDE_002C27C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_27c0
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
            fake_00397cc0,
            ssx3_ee::s13::OVERRIDE_00397CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7cc0
        ),
        (
            fake_00398380,
            ssx3_ee::s13::OVERRIDE_00398380,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_8380
        ),
        (
            fake_0039a568,
            ssx3_ee::s13::OVERRIDE_0039A568,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a568
        ),
        (
            fake_0039a738,
            ssx3_ee::s13::OVERRIDE_0039A738,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a738
        ),
        (
            fake_0039a768,
            ssx3_ee::s13::OVERRIDE_0039A768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a768
        ),
        (
            fake_0039a7a8,
            ssx3_ee::s13::OVERRIDE_0039A7A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a7a8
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
            fake_0039e4c0,
            ssx3_ee::s13::OVERRIDE_0039E4C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e4c0
        ),
        (
            fake_0039e510,
            ssx3_ee::s13::OVERRIDE_0039E510,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e510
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
            fake_0039f290,
            ssx3_ee::s13::OVERRIDE_0039F290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f290
        ),
        (
            fake_0039f400,
            ssx3_ee::s13::OVERRIDE_0039F400,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f400
        ),
        (
            fake_003a0290,
            ssx3_ee::s13::OVERRIDE_003A0290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0290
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
            fake_003b3d00,
            ssx3_ee::s13::OVERRIDE_003B3D00,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003b_3d00
        ),
        (
            fake_003b47f8,
            ssx3_ee::s13::OVERRIDE_003B47F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003b_47f8
        ),
        (
            fake_003b4818,
            ssx3_ee::s13::OVERRIDE_003B4818,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003b_4818
        ),
        (
            fake_003df980,
            ssx3_ee::s14::OVERRIDE_003DF980,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_f980
        ),
        (
            fake_003df9d8,
            ssx3_ee::s14::OVERRIDE_003DF9D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_f9d8
        ),
        (
            fake_003e5700,
            ssx3_ee::s14::OVERRIDE_003E5700,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_5700
        ),
        (
            fake_003e5760,
            ssx3_ee::s14::OVERRIDE_003E5760,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_5760
        ),
        (
            fake_004165a8,
            ssx3_ee::s15::OVERRIDE_004165A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_65a8
        ),
        (
            fake_00416ce0,
            ssx3_ee::s15::OVERRIDE_00416CE0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_6ce0
        ),
        (
            fake_00417828,
            ssx3_ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_7828
        ),
        (
            fake_00418ef8,
            ssx3_ee::s15::OVERRIDE_00418EF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_8ef8
        ),
        (
            fake_0041aa88,
            ssx3_ee::s15::OVERRIDE_0041AA88,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_aa88
        ),
    );

    /// The callees the typed side replaced by an owned core: the old body's call to them runs the
    /// real producer folded into the comparison (the fixtures plant the data it reads).
    fn folded_for(entry: u32, target: u32) -> bool {
        matches!(
            (entry, target),
            (0x0018_8f28, 0x0039_a768)
                | (0x001c_f168, 0x003a_0290)
                | (0x001d_0f30, 0x003a_0290)
                | (0x001d_14d8, 0x0041_6ce0)
                | (0x001d_2198, 0x003b_3d00)
        )
    }

    /// The callees the entry under test lists (`//@callees`) are faked; every other call runs real code.
    fn faked_for(entry: u32, target: u32) -> bool {
        match entry {
            0x0018_8ee8 => matches!(target, 0x0039_e2a0),
            0x0018_8f28 => matches!(
                target,
                0x0014_dc80
                    | 0x0014_dd58
                    | 0x0031_7670
                    | 0x0039_7cc0
                    | 0x0039_a568
                    | 0x0039_a7a8
                    | 0x0039_b960
                    | 0x0039_c870
                    | 0x0039_d860
                    | 0x003a_1000
            ),
            0x0018_95f0 => matches!(target, 0x0039_e4c0),
            0x0018_9610 => matches!(
                target,
                0x0014_dc80
                    | 0x0014_dd58
                    | 0x0014_f4f8
                    | 0x0018_9d60
                    | 0x0028_b180
                    | 0x0029_ed90
                    | 0x0031_7670
            ),
            0x0018_9980 => matches!(
                target,
                0x0014_dc80
                    | 0x0014_dd58
                    | 0x0022_8c08
                    | 0x0028_b180
                    | 0x0029_ed90
                    | 0x0031_7670
                    | 0x0031_7d70
                    | 0x0039_a738
                    | 0x0039_e318
                    | 0x0039_f290
                    | 0x0039_f400
            ),
            0x0018_9d60 => matches!(
                target,
                0x0014_dc80
                    | 0x0014_dd58
                    | 0x0022_8c08
                    | 0x0031_7670
                    | 0x0039_a738
                    | 0x0039_a7a8
                    | 0x0039_d860
            ),
            0x0018_d240 => matches!(target, 0x0039_e2a0),
            0x0018_d280 => matches!(target, 0x0031_7670 | 0x0039_7cc0 | 0x0039_c870),
            0x0018_d2e8 => matches!(target, 0x0031_7670),
            0x0018_d3c0 => matches!(target, 0x0019_4498 | 0x0031_7670 | 0x0039_d860),
            0x0018_d460 => matches!(
                target,
                0x0014_7138
                    | 0x0014_dc80
                    | 0x0014_dd58
                    | 0x0014_de28
                    | 0x0019_e960
                    | 0x0019_eba0
                    | 0x001a_0548
                    | 0x0031_7670
                    | 0x0039_c778
                    | 0x0039_c870
                    | 0x0039_f190
                    | 0x0039_f400
            ),
            0x0018_d648 => matches!(
                target,
                0x001d_99c8 | 0x0031_7670 | 0x0031_7d70 | 0x0039_f290 | 0x0039_f400
            ),
            0x0019_cdf0 => matches!(target, 0x0019_ce68),
            0x0019_ce20 => matches!(target, 0x0019_cf40 | 0x0031_7e50),
            0x0019_ce68 => matches!(target, 0x0019_cb38 | 0x0019_cb60 | 0x0031_7d70),
            0x0019_cf40 => matches!(target, 0x0031_7e50 | 0x0031_7e98 | 0x003d_f9d8),
            0x0019_d000 => matches!(
                target,
                0x0019_d578
                    | 0x0019_d738
                    | 0x0031_7e30
                    | 0x0031_7e98
                    | 0x003b_47f8
                    | 0x003b_4818
                    | 0x003e_5700
                    | 0x003e_5760
            ),
            0x0019_d140 => matches!(target, 0x0019_d8b8),
            0x0019_d428 => matches!(target, 0x0041_65a8),
            0x0019_d4b8 => matches!(target, 0x0031_7e98 | 0x003d_f9d8),
            0x0019_d578 => matches!(target, 0x0031_7e98 | 0x003d_f9d8),
            0x0019_d738 => matches!(target, 0x0031_7e98 | 0x003d_f9d8),
            0x0019_da10 => matches!(
                target,
                0x0019_d8b8 | 0x0031_7e98 | 0x003d_f9d8 | 0x0041_65a8
            ),
            0x0019_dc20 => matches!(
                target,
                0x0019_d000 | 0x0031_7e98 | 0x003d_f980 | 0x003d_f9d8
            ),
            0x0019_dd10 => matches!(target, 0x0041_aa88),
            0x0019_de18 => matches!(target, 0x0041_aa88),
            0x0019_df20 => matches!(target, 0x0019_d8b8 | 0x0041_8ef8),
            0x0019_e070 => matches!(target, 0x0019_d8b8 | 0x0041_8ef8),
            0x001c_eea0 => matches!(
                target,
                0x0014_6d98
                    | 0x0014_7488
                    | 0x0014_a130
                    | 0x0014_dc80
                    | 0x0014_dd58
                    | 0x0015_0928
                    | 0x001a_1cd0
                    | 0x0039_e2a0
            ),
            0x001c_f0b0 => matches!(
                target,
                0x001c_fe60 | 0x001d_0180 | 0x0031_7670 | 0x0039_7cc0 | 0x0039_c870
            ),
            0x001c_f168 => false,
            0x001c_f238 => matches!(target, 0x001c_ff10 | 0x001d_0238 | 0x0039_e510),
            0x001c_f270 => matches!(
                target,
                0x0031_7670 | 0x0039_c778 | 0x0039_c870 | 0x0039_f400
            ),
            0x001c_f820 => matches!(
                target,
                0x0031_7670 | 0x0039_8380 | 0x003a_0c50 | 0x003a_1000 | 0x0041_7828
            ),
            0x001c_fdd0 => matches!(target, 0x0041_65a8),
            0x001c_fe60 => matches!(target, 0x0019_da10),
            0x001c_ff10 => matches!(
                target,
                0x0019_dc20 | 0x0019_e238 | 0x0019_e2b0 | 0x001c_fff8
            ),
            0x001c_fff8 => matches!(target, 0x003b_3d00),
            0x001d_00c0 => matches!(target, 0x0019_dc20),
            0x001d_0180 => matches!(
                target,
                0x0014_dc80 | 0x0014_dd58 | 0x0015_6a10 | 0x0015_6a38
            ),
            0x001d_0238 => matches!(target, 0x0014_dc80 | 0x0014_dd58 | 0x0015_6a38),
            0x001d_0320 => matches!(
                target,
                0x0014_dc80 | 0x0014_dd58 | 0x0015_0928 | 0x0015_7f20
            ),
            0x001d_03f8 => matches!(
                target,
                0x001d_1aa0 | 0x001d_20d8 | 0x001d_22f0 | 0x001d_2598 | 0x0031_7d70 | 0x0039_f290
            ),
            0x001d_0510 => matches!(
                target,
                0x001c_aa18 | 0x001c_aba8 | 0x0031_7d70 | 0x0039_f290
            ),
            0x001d_05f0 => matches!(target, 0x0014_dc80 | 0x0014_dd58 | 0x0015_7468),
            0x001d_0648 => matches!(target, 0x0031_7670 | 0x003a_1000),
            0x001d_0890 => matches!(target, 0x0031_7670 | 0x0039_8380),
            0x001d_0bc8 => matches!(
                target,
                0x002c_26d0 | 0x0031_7670 | 0x0039_d860 | 0x003a_0c50 | 0x003a_0e90
            ),
            0x001d_0d30 => matches!(target, 0x0019_8af0 | 0x003a_0c50),
            0x001d_0e78 => matches!(target, 0x0019_8af0 | 0x003a_0c50),
            0x001d_0eb8 => matches!(target, 0x003a_0c50 | 0x0041_7828),
            0x001d_0f30 => false,
            0x001d_1460 => matches!(target, 0x001c_eea0),
            0x001d_14d8 => matches!(target, 0x001c_fdd0),
            0x001d_1528 => matches!(
                target,
                0x0014_dc80 | 0x0014_dd58 | 0x0015_72f0 | 0x0015_a478
            ),
            0x001d_1aa0 => matches!(
                target,
                0x0014_7488 | 0x0014_dc80 | 0x0014_dd58 | 0x001a_1cd0 | 0x0039_e318
            ),
            0x001d_1b68 => matches!(target, 0x0019_dc20 | 0x0039_e390),
            0x001d_1c08 => matches!(
                target,
                0x0031_7670 | 0x0039_7cc0 | 0x0039_c870 | 0x0039_d860
            ),
            0x001d_1c98 => matches!(
                target,
                0x0031_7670 | 0x0039_8380 | 0x003a_0c50 | 0x003a_1000
            ),
            0x001d_1fb0 => matches!(target, 0x001d_2198 | 0x0039_e510),
            0x001d_1ff0 => matches!(
                target,
                0x0031_7670 | 0x0039_c778 | 0x0039_c870 | 0x0039_f190
            ),
            0x001d_20d8 => matches!(target, 0x001d_2150),
            0x001d_2150 => matches!(target, 0x0019_da10),
            0x001d_2198 => matches!(target, 0x0019_dc20 | 0x0019_e238 | 0x0019_e2b0),
            0x001d_df48 => matches!(target, 0x0039_e2a0),
            0x001d_df80 => matches!(target, 0x0039_e390),
            0x001d_e0f0 => matches!(target, 0x0039_e2a0),
            0x001d_e128 => matches!(target, 0x0039_e390),
            0x001f_bd20 => matches!(
                target,
                0x0014_4bf0
                    | 0x0014_6e98
                    | 0x0014_7398
                    | 0x0014_7410
                    | 0x0014_dc80
                    | 0x0014_dd58
                    | 0x0014_eec8
                    | 0x0015_5130
                    | 0x0020_d1d8
                    | 0x0023_8590
                    | 0x002c_2540
                    | 0x002c_26d0
                    | 0x002c_27c0
                    | 0x0031_7670
                    | 0x0039_7cc0
                    | 0x0039_c870
                    | 0x0039_d860
                    | 0x0039_e8b8
                    | 0x0039_e948
                    | 0x003a_0c50
                    | 0x003a_0e90
                    | 0x003a_1000
                    | 0x0041_7828
            ),
            0x001f_c768 => matches!(
                target,
                0x0014_dc80
                    | 0x0014_dd58
                    | 0x0020_a6f0
                    | 0x0028_b180
                    | 0x0029_4f78
                    | 0x002a_31c0
                    | 0x0039_e4c0
            ),
            0x001f_d190 => matches!(target, 0x0031_7670),
            0x001f_f748 => matches!(target, 0x001f_fd08),
            0x0020_8498 => matches!(
                target,
                0x0020_0700 | 0x0020_a380 | 0x0031_7670 | 0x0039_7cc0 | 0x0039_c870
            ),
            0x0020_8518 => matches!(target, 0x0020_09d0),
            0x0020_8538 => matches!(target, 0x0020_0a70),
            0x0020_8558 => matches!(target, 0x0020_0ac0 | 0x0039_e4c0),
            0x0020_8588 => matches!(target, 0x0020_0af0 | 0x0020_a430),
            0x0020_85b8 => matches!(target, 0x0020_18a8 | 0x0039_f190),
            0x0020_8610 => matches!(target, 0x0020_2738),
            0x0020_8638 => matches!(target, 0x0020_2768),
            0x0020_8658 => matches!(target, 0x0020_2770),
            0x0020_8678 => matches!(target, 0x0020_2828 | 0x0020_e900),
            0x0022_11c8 => matches!(target, 0x0039_e2a0),
            0x0022_1228 => matches!(target, 0x0020_06b8 | 0x0039_e2a0),
            0x0022_1298 => matches!(target, 0x0039_e390),
            0x0022_1e80 => matches!(target, 0x0039_e390),
            0x0022_1ea8 => matches!(target, 0x0039_e2a0),
            _ => false,
        }
    }

    /// Machine state for one fixture: scrambled registers, the game image, the fakes, the random
    /// state object and objects, then the part's own world.
    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3706_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(SEED, seed ^ entry);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(
            UNWIND_AT,
            if seed % 4 != 3 {
                u32::MAX
            } else {
                (seed / 4) % 12
            },
        );
        // Words the old body reads from its own frame but never writes: both sides read zero.
        for off in (0..0x1000).step_by(4) {
            c.bus.write32(difftest::SP - 0x1000 + off, 0);
        }
        fill(c, THIS, 0x1000, &mut rng);
        for k in 0..16 {
            fill(c, obj(k), 0x400, &mut rng);
        }
        parts_fixture(c, seed, entry, &mut rng);
    }

    /// `v0` as the oracle compares it: a pointer into the stack window (scratch lent below `sp`)
    /// differs by frame depth between the old body and the typed one, so it is a marker.
    fn result_word(v: u64) -> u64 {
        let word = v as u32;
        let sp = difftest::SP;
        if (sp.wrapping_sub(0x4000)..sp).contains(&word) {
            0x5757_5757
        } else {
            v
        }
    }

    fn run(entry: u32, typed: GuestFn, seeds: u32) {
        fakes::boundary(typed, seeds, &|c, seed| setup(c, seed, entry));
    }

    /// Functions that call nothing (the oracle demands fake calls from the others).
    fn run_leaf(entry: u32, typed: GuestFn, seeds: u32) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| setup(c, seed, entry),
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $adapter:path, $seeds:expr) => {
            #[test]
            fn $name() {
                run($entry, $adapter, $seeds);
            }
        };
        ($name:ident, $entry:expr, $adapter:path, $seeds:expr, result) => {
            #[test]
            fn $name() {
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, result_word(c.g[V0][0]));
                }
                run($entry, typed, $seeds);
            }
        };
    }

    macro_rules! leaf_test {
        ($name:ident, $entry:expr, $adapter:path, $seeds:expr) => {
            #[test]
            fn $name() {
                run_leaf($entry, old_of($entry), $adapter, $seeds);
            }
        };
        ($name:ident, $entry:expr, $adapter:path, $seeds:expr, result) => {
            #[test]
            fn $name() {
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, result_word(c.g[V0][0]));
                }
                run_leaf($entry, typed, $seeds);
            }
        };
    }

    fn parts_fixture(c: &mut Cpu, seed: u32, entry: u32, rng: &mut Rng) {
        match entry {
            0x0018_8ee8 => opt_fx_game_ctor(c, seed, rng),
            0x0018_8f28 => opt_fx_game_init(c, seed, rng),
            0x0018_95f0 => opt_fx_game_on_activate(c, seed, rng),
            0x0018_9610 => opt_fx_game_child(c, seed, rng),
            0x0018_9958 => opt_fx_game_on_widget_notify(c, seed, rng),
            0x0018_9970 => opt_fx_game_v21(c, seed, rng),
            0x0018_9980 => opt_fx_game_action(c, seed, rng),
            0x0018_9d60 => opt_fx_game_refresh(c, seed, rng),
            0x0018_d240 => opt_fx_save_ctor(c, seed, rng),
            0x0018_d280 => opt_fx_save_init(c, seed, rng),
            0x0018_d2e8 => opt_fx_save_on_widget_created(c, seed, rng),
            0x0018_d3c0 => opt_fx_save_on_render(c, seed, rng),
            0x0018_d438 => opt_fx_save_on_widget_notify(c, seed, rng),
            0x0018_d460 => opt_fx_save_child(c, seed, rng),
            0x0018_d648 => opt_fx_save_action(c, seed, rng),
            0x0019_cdf0 => bolt_fx_cache_ctor(c, seed, rng),
            0x0019_ce20 => bolt_fx_cache_dtor(c, seed, rng),
            0x0019_ce68 => bolt_fx_cache_init(c, seed, rng),
            0x0019_cf40 => bolt_fx_cache_shutdown(c, seed, rng),
            0x0019_d000 => bolt_fx_unpack_slot(c, seed, rng),
            0x0019_d140 => bolt_fx_start_next_queued(c, seed, rng),
            0x0019_d3b0 => bolt_fx_find_free_slot(c, seed, rng),
            0x0019_d428 => bolt_fx_find_slot_by_name(c, seed, rng),
            0x0019_d4b8 => bolt_fx_free_slot(c, seed, rng),
            0x0019_d578 => bolt_fx_ensure_budget(c, seed, rng),
            0x0019_d738 => bolt_fx_evict_bytes(c, seed, rng),
            0x0019_da10 => bolt_fx_acquire(c, seed, rng),
            0x0019_dc20 => bolt_fx_release(c, seed, rng),
            0x0019_dd10 => bolt_fx_compare_model_slots(c, seed, rng),
            0x0019_de18 => bolt_fx_compare_texture_slots(c, seed, rng),
            0x0019_df20 => bolt_fx_prioritize_models(c, seed, rng),
            0x0019_e070 => bolt_fx_prioritize_textures(c, seed, rng),
            0x0019_e238 => bolt_fx_is_loaded(c, seed, rng),
            0x0019_e2b0 => bolt_fx_get_data(c, seed, rng),
            0x0019_e330 => bolt_fx_detach_data(c, seed, rng),
            0x001c_eea0 => gal_fx_ctor(c, seed, rng),
            0x001c_f0b0 => gal_fx_init(c, seed, rng),
            0x001c_f168 => gal_fx_on_activate(c, seed, rng),
            0x001c_f238 => gal_fx_update(c, seed, rng),
            0x001c_f270 => gal_fx_handle_input(c, seed, rng),
            0x001c_f820 => gal_fx_widget_created(c, seed, rng),
            0x001c_fd18 => gal_fx_on_child_event(c, seed, rng),
            0x001c_fdd0 => gal_fx_find_texture(c, seed, rng),
            0x001c_fe60 => gal_fx_request_shape(c, seed, rng),
            0x001c_ff10 => gal_fx_poll_shape(c, seed, rng),
            0x001c_fff8 => gal_fx_register_textures(c, seed, rng),
            0x001d_00c0 => gal_fx_release_textures(c, seed, rng),
            0x001d_0180 => gal_fx_init_pages(c, seed, rng),
            0x001d_0238 => galb_fx_check_rewards_ready(c, seed, rng),
            0x001d_0320 => galb_fx_purchase_item(c, seed, rng),
            0x001d_03f8 => galb_fx_view_item(c, seed, rng),
            0x001d_0510 => galb_fx_open_buy_popup(c, seed, rng),
            0x001d_05f0 => galb_fx_is_item_owned(c, seed, rng),
            0x001d_0648 => galb_fx_update_help_text(c, seed, rng),
            0x001d_0890 => galb_fx_refresh_row_icons(c, seed, rng),
            0x001d_0b00 => galb_fx_refresh_page(c, seed, rng),
            0x001d_0bc8 => galb_fx_update_page_text(c, seed, rng),
            0x001d_0d30 => galb_fx_update_item_info(c, seed, rng),
            0x001d_0e78 => galb_fx_update_cash_text(c, seed, rng),
            0x001d_0eb8 => galb_fx_update_count_text(c, seed, rng),
            0x001d_0f30 => galb_fx_update_selection(c, seed, rng),
            0x001d_10a8 => galb_fx_update_scroll_arrows(c, seed, rng),
            0x001d_1460 => galb_fx_ca_ctor(c, seed, rng),
            0x001d_14c8 => galb_fx_icon_path(c, seed, rng),
            0x001d_14d8 => galb_fx_ca_v26(c, seed, rng),
            0x001d_1528 => galb_fx_ca_init_buttons(c, seed, rng),
            0x001d_15c0 => galb_fx_ca_clear_item_flags(c, seed, rng),
            0x001d_1aa0 => prev_fx_ctor(c, seed, rng),
            0x001d_1b68 => prev_fx_dtor(c, seed, rng),
            0x001d_1c08 => prev_fx_init(c, seed, rng),
            0x001d_1c98 => prev_fx_on_widget_created(c, seed, rng),
            0x001d_1f78 => prev_fx_on_widget_notify(c, seed, rng),
            0x001d_1fb0 => prev_fx_update(c, seed, rng),
            0x001d_1ff0 => prev_fx_handle_input(c, seed, rng),
            0x001d_20d8 => prev_fx_set_item(c, seed, rng),
            0x001d_2150 => prev_fx_request_image(c, seed, rng),
            0x001d_2198 => prev_fx_poll_image_load(c, seed, rng),
            0x001d_df48 => opt_fx_game_ctor_2(c, seed, rng),
            0x001d_df80 => opt_fx_game_dtor(c, seed, rng),
            0x001d_dfa8 => opt_fx_game_on_deactivate(c, seed, rng),
            0x001d_e0f0 => opt_fx_save_ctor_2(c, seed, rng),
            0x001d_e128 => opt_fx_save_dtor(c, seed, rng),
            0x001f_bd20 => fs_fx_pre_init(c, seed, rng),
            0x001f_c768 => fs_fx_pre_on_activate(c, seed, rng),
            0x001f_d190 => fs_fx_event_name_text(c, seed, rng),
            0x001f_f748 => fs_fx_rewards_on_widget_menu(c, seed, rng),
            0x0020_8498 => map_fx_init(c, seed, rng),
            0x0020_8518 => map_fx_on_widget_created(c, seed, rng),
            0x0020_8538 => map_fx_transition_in(c, seed, rng),
            0x0020_8558 => map_fx_on_activate(c, seed, rng),
            0x0020_8588 => map_fx_shutdown(c, seed, rng),
            0x0020_85b8 => map_fx_on_widget_action(c, seed, rng),
            0x0020_8610 => map_fx_on_widget_notify(c, seed, rng),
            0x0020_8638 => map_fx_handle_input(c, seed, rng),
            0x0020_8658 => map_fx_post_input(c, seed, rng),
            0x0020_8678 => map_fx_update(c, seed, rng),
            0x0022_11c8 => map_fx_ctor(c, seed, rng),
            0x0022_1228 => map_fx_ctor_2(c, seed, rng),
            0x0022_1298 => map_fx_dtor(c, seed, rng),
            0x0022_12c0 => map_fx_v13(c, seed, rng),
            0x0022_1e80 => fs_fx_pre_dtor(c, seed, rng),
            0x0022_1ea8 => fs_fx_pre_ctor(c, seed, rng),
            _ => panic!("entry {entry:#x} has no fixture"),
        }
    }

    fn parts_answer(c: &mut Cpu, entry: u32, target: u32, h: u64, regs: [u64; 6]) -> Option<u64> {
        match entry {
            0x0018_8f28 => opt_answer_init(c, target, h, regs),
            0x0018_9610 => opt_answer_game(c, target, h, regs),
            0x0018_9980 => opt_answer_game(c, target, h, regs),
            0x0018_9d60 => opt_answer_game(c, target, h, regs),
            0x0018_d280 => opt_answer_save_init(c, target, h, regs),
            0x0018_d3c0 => opt_answer_save_on_render(c, target, h, regs),
            0x0018_d460 => opt_answer_save_child(c, target, h, regs),
            0x0018_d648 => opt_answer_save_action(c, target, h, regs),
            0x0019_cf40 => bolt_answer_cache_shutdown(c, target, h, regs),
            0x0019_d000 => bolt_answer_unpack_slot(c, target, h, regs),
            0x0019_d428 => bolt_answer_find_slot_by_name(c, target, h, regs),
            0x0019_d4b8 => bolt_answer_free_slot(c, target, h, regs),
            0x0019_da10 => bolt_answer_acquire(c, target, h, regs),
            0x0019_dc20 => bolt_answer_release(c, target, h, regs),
            0x0019_dd10 => bolt_answer_compare(c, target, h, regs),
            0x0019_de18 => bolt_answer_compare(c, target, h, regs),
            0x0019_df20 => bolt_answer_prioritize(c, target, h, regs),
            0x0019_e070 => bolt_answer_prioritize(c, target, h, regs),
            0x001c_eea0 => gal_ans_ctor(c, target, h, regs),
            0x001c_f0b0 => gal_ans_init(c, target, h, regs),
            0x001c_f168 => gal_ans_on_activate(c, target, h, regs),
            0x001c_f270 => gal_ans_handle_input(c, target, h, regs),
            0x001c_f820 => gal_ans_widget_created(c, target, h, regs),
            0x001c_fdd0 => gal_ans_find_texture(c, target, h, regs),
            0x001c_fe60 => gal_ans_request_shape(c, target, h, regs),
            0x001c_ff10 => gal_ans_poll_shape(c, target, h, regs),
            0x001c_fff8 => gal_ans_register_textures(c, target, h, regs),
            0x001d_0180 => gal_ans_init_pages(c, target, h, regs),
            0x001d_0238 => galb_answer_check_rewards_ready(c, target, h, regs),
            0x001d_03f8 => galb_answer_view_item(c, target, h, regs),
            0x001d_0648 => galb_answer_update_help_text(c, target, h, regs),
            0x001d_0890 => galb_answer_refresh_row_icons(c, target, h, regs),
            0x001d_0b00 => galb_answer_refresh_page(c, target, h, regs),
            0x001d_0bc8 => galb_answer_update_page_text(c, target, h, regs),
            0x001d_0d30 => galb_answer_update_item_info(c, target, h, regs),
            0x001d_0f30 => galb_answer_update_selection(c, target, h, regs),
            0x001d_1528 => galb_answer_ca_init_buttons(c, target, h, regs),
            0x001d_1b68 => prev_answer_dtor(c, target, h, regs),
            0x001d_1c08 => prev_answer_init(c, target, h, regs),
            0x001d_1ff0 => prev_answer_handle_input(c, target, h, regs),
            0x001d_2198 => prev_answer_poll_image_load(c, target, h, regs),
            0x001f_bd20 => fs_ans_pre_init(c, target, h, regs),
            0x001f_c768 => fs_ans_pre_on_activate(c, target, h, regs),
            0x001f_d190 => fs_ans_event_name_text(c, target, h, regs),
            0x0020_8498 => map_answer_init(c, target, h, regs),
            0x0020_85b8 => map_answer_on_widget_action(c, target, h, regs),
            0x0020_8610 => map_answer_on_widget_notify(c, target, h, regs),
            _ => None,
        }
    }

    fn parts_mutate(c: &mut Cpu, entry: u32, h: u64) {
        match entry {
            0x0018_8f28 => opt_mutate_game(c, h),
            0x0018_9610 => opt_mutate_game(c, h),
            0x0018_9980 => opt_mutate_game(c, h),
            0x0018_9d60 => opt_mutate_game(c, h),
            0x0018_d460 => opt_mutate_world(c, h),
            0x0018_d648 => opt_mutate_world(c, h),
            0x001c_eea0 => gal_mut_ctor(c, h),
            0x001c_f0b0 => gal_mut_init(c, h),
            0x001c_f168 => gal_mut_on_activate(c, h),
            0x001c_f270 => gal_mut_handle_input(c, h),
            0x001c_f820 => gal_mut_widget_created(c, h),
            0x001c_fdd0 => gal_mut_find_texture(c, h),
            0x001c_fe60 => gal_mut_request_shape(c, h),
            0x001c_ff10 => gal_mut_poll_shape(c, h),
            0x001c_fff8 => gal_mut_register_textures(c, h),
            0x001d_00c0 => gal_mut_release_textures(c, h),
            0x001d_0180 => gal_mut_init_pages(c, h),
            0x001d_0d30 => galb_mutate_update_item_info(c, h),
            0x001d_0f30 => galb_mutate_update_selection(c, h),
            0x001d_1aa0 => prev_mutate_ctor(c, h),
            0x001d_1c98 => prev_mutate_on_widget_created(c, h),
            0x001d_1ff0 => prev_mutate_handle_input(c, h),
            0x001d_2198 => prev_mutate_world(c, h),
            0x001f_bd20 => fs_mut_pre_init(c, h),
            0x0020_85b8 => map_mutate_on_widget_action(c, h),
            _ => {}
        }
    }

    fn parts_taken(entry: u32, target: u32) -> usize {
        match entry {
            0x0018_d648 => opt_taken_save_action(target),
            0x001c_fe60 => gal_taken_request_shape(target),
            0x001c_fff8 => gal_taken_register_textures(target),
            0x001d_0320 => galb_taken_purchase_item(target),
            0x001d_0510 => galb_taken_open_buy_popup(target),
            0x001d_05f0 => galb_taken_is_item_owned(target),
            0x001d_10a8 => galb_taken_scroll_arrows(target),
            0x001d_1460 => galb_taken_ca_ctor(target),
            0x001d_2150 => prev_taken_request_image(target),
            0x001d_2198 => prev_taken_poll_image_load(target),
            _ => 0,
        }
    }

    // ---- part 1 001ddf48 ----
    //@callees: 0039e2a0
    //@fn 001ddf48 opt_fx_game_ctor_2
    // Every seed runs the whole body; `a0` is canonical or carries noncanonical upper words, the
    // incoming `a2`/`a3` are random whole registers (the base constructor gets them as they
    // came); seeds with `seed % 4 == 3` make one callee unwind (the base constructor is the only
    // call, so the vtable store is skipped on both sides).
    fn opt_fx_game_ctor_2(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        opt_game_ctor_2_boundary,
        0x001d_df48,
        opt_game_ctor_2_a,
        32,
        result
    );

    // ---- part 1 001ddf80 ----
    //@callees: 0039e390
    //@fn 001ddf80 opt_fx_game_dtor
    // One path: vtable store then the base destructor with the incoming lanes (delete flag
    // `a1` from zero, one, three, a wide value, all ones; a2/a3 random); seed % 4 == 3 unwinds.
    fn opt_fx_game_dtor(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, sel(seed, 2, &[0, 1, 3, 0x1_0000_0001, u64::MAX]));
    }
    boundary_test!(
        opt_game_dtor_boundary,
        0x001d_df80,
        opt_game_dtor_a,
        32,
        result
    );

    // ---- part 1 001ddfa8 ----
    //@fn 001ddfa8 opt_fx_game_on_deactivate
    // The empty method: nothing is touched, `v0` stays as the caller left it.
    fn opt_fx_game_on_deactivate(_c: &mut Cpu, _seed: u32, _rng: &mut Rng) {}
    leaf_test!(
        opt_game_on_deactivate_boundary,
        0x001d_dfa8,
        opt_game_on_deactivate_a,
        48,
        result
    );

    // ---- part 1 001de0f0 ----
    //@callees: 0039e2a0
    //@fn 001de0f0 opt_fx_save_ctor_2
    // The single path (base constructor, vtable store, return this); noncanonical this on some
    // seeds, random incoming a2/a3, seed % 4 == 3 unwinds the callee.
    fn opt_fx_save_ctor_2(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        opt_save_ctor_2_boundary,
        0x001d_e0f0,
        opt_save_ctor_2_a,
        32,
        result
    );

    // ---- part 1 001de128 ----
    //@callees: 0039e390
    //@fn 001de128 opt_fx_save_dtor
    // One path; delete flag from {0,1,3,wide,-1}; seed % 4 == 3 unwinds the callee.
    fn opt_fx_save_dtor(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, sel(seed, 2, &[0, 1, 3, 0x1_0000_0001, u64::MAX]));
    }
    boundary_test!(
        opt_save_dtor_boundary,
        0x001d_e128,
        opt_save_dtor_a,
        32,
        result
    );

    // ---- part 1 00188ee8 ----
    //@callees: 0039e2a0
    //@fn 00188ee8 opt_fx_game_ctor
    // One path; the engine word `a1` (and a2/a3) are random whole registers that the base
    // constructor must receive as they came; seed % 4 == 3 unwinds the base constructor.
    fn opt_fx_game_ctor(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        opt_game_ctor_boundary,
        0x0018_8ee8,
        opt_game_ctor_a,
        32,
        result
    );

    // ---- part 1 001895f0 ----
    //@callees: 0039e4c0
    //@fn 001895f0 opt_fx_game_on_activate
    // One path (a tail forward of the incoming lanes to the base method); seed % 4 == 3
    // unwinds the callee.
    fn opt_fx_game_on_activate(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        opt_game_on_activate_boundary,
        0x0018_95f0,
        opt_game_on_activate_a,
        32,
        result
    );

    // ---- part 1 00189958 ----
    //@fn 00189958 opt_fx_game_on_widget_notify
    // The compare `a2 ^ 9 == 0` on the whole register: 9 hits, near misses (8, 10) and values
    // equal in the low word only (0x1_0000_0009) miss.
    fn opt_fx_game_on_widget_notify(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(
            c,
            2,
            sel(
                seed,
                1,
                &[9, 9, 8, 10, 0, 0x1_0000_0009, u64::MAX, 0x8000_0009],
            ),
        );
    }
    leaf_test!(
        opt_game_on_widget_notify_boundary,
        0x0018_9958,
        opt_game_on_widget_notify_a,
        48,
        result
    );

    // ---- part 1 00189970 ----
    //@fn 00189970 opt_fx_game_v21
    // `a2 == 0` on the whole register: zero hits; a value with only the upper word set misses.
    fn opt_fx_game_v21(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(
            c,
            2,
            sel(seed, 1, &[0, 0, 1, 0x1_0000_0000, u64::MAX, 0x100]),
        );
    }
    leaf_test!(
        opt_game_v21_boundary,
        0x0018_9970,
        opt_game_v21_a,
        48,
        result
    );

    // ---- part 1 0018d240 ----
    //@callees: 0039e2a0
    //@fn 0018d240 opt_fx_save_ctor
    // One path (base constructor, id 0x20, vtable, byte 0x48 cleared); the state object is
    // random so the byte store is visible; seed % 4 == 3 unwinds the callee.
    fn opt_fx_save_ctor(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        opt_save_ctor_boundary,
        0x0018_d240,
        opt_save_ctor_a,
        32,
        result
    );

    // ---- part 1 0018d280 ----
    //@callees: 00317670 00397cc0 0039c870
    //@fn 0018d280 opt_fx_save_init
    //@answer 0018d280 opt_answer_save_init
    // Branches: CREATE_SCREEN answers zero on about half of the seeds (no start, +0x40 stored
    // zero) or a pointer (start with (screen, 0, 0)); the engine word at +0x10 is random;
    // seed % 4 == 3 unwinds one of the three calls. All branches are reachable.
    fn opt_fx_save_init(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn opt_answer_save_init(_c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        (target == CREATE_SCREEN && (h >> 33) & 1 == 0).then_some(0)
    }
    boundary_test!(
        opt_save_init_boundary,
        0x0018_d280,
        opt_save_init_a,
        48,
        result
    );

    // ---- part 1 0018d438 ----
    //@fn 0018d438 opt_fx_save_on_widget_notify
    // Unsigned compares on the whole register: below 8, 8, 9, 10 and above, a value equal to
    // 8 in the low word only (0x1_0000_0008, above 10 unsigned) and all ones.
    fn opt_fx_save_on_widget_notify(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(
            c,
            2,
            sel(seed, 1, &[0, 7, 8, 9, 10, 11, 0x1_0000_0008, u64::MAX]),
        );
    }
    leaf_test!(
        opt_save_on_widget_notify_boundary,
        0x0018_d438,
        opt_save_on_widget_notify_a,
        64,
        result
    );

    // ---- part 1 0018d3c0 ----
    //@callees: 00317670 0039d860 00194498
    //@fn 0018d3c0 opt_fx_save_on_render
    //@answer 0018d3c0 opt_answer_save_on_render
    // Branches: the global flag clear (v0 = 0, no call) or set (`seed % 3 != 0`); each widget
    // lookup answers zero or a widget (a hash-keyed half of the calls), so none, one or both
    // widgets are shown; seed % 4 == 3 unwinds one of the up to six calls.
    fn opt_fx_save_on_render(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        let flag = if seed % 3 == 0 {
            0
        } else {
            [1, 0x100, 5, 0x8000_0000u64][seed as usize % 4]
        };
        c.bus.write32(global(-0x1718), flag as u32);
    }
    fn opt_answer_save_on_render(
        _c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        (target == FIND_OBJECT && (h >> 33) & 1 == 0).then_some(0)
    }
    boundary_test!(
        opt_save_on_render_boundary,
        0x0018_d3c0,
        opt_save_on_render_a,
        64,
        result
    );

    // ---- part 1 0018d2e8 ----
    //@callees: 00317670
    //@fn 0018d2e8 opt_fx_save_on_widget_created
    // The widget's name hash matches each of the six names in turn (digit 0..5) or none
    // (digit 6, 7): every compare and every kind store is reached; `+0x18` starts random so a
    // missing store shows; seed % 4 == 3 unwinds one of the hash calls.
    fn opt_fx_save_on_widget_created(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        let widget = obj(2);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, wide(widget, seed, 2));
        let k = digit(seed, 3, 8);
        if k < OPT_SAVE_WIDGET_KINDS.len() {
            c.bus.write32(
                widget + OPT_WIDGET_NAME_HASH,
                hash_of(OPT_SAVE_WIDGET_KINDS[k].0) as u32,
            );
        }
    }
    boundary_test!(
        opt_save_on_widget_created_boundary,
        0x0018_d2e8,
        opt_save_on_widget_created_a,
        64,
        result
    );

    // ---- part 1 common ----
    // ---- the options-state world (part 1): a state object whose engine, owner, application and
    // text manager objects are valid fixture memory with real vtables (slots answered by `miss`).
    const OPT_APP: u32 = PART;
    const OPT_APP2: u32 = PART + 0x100;
    const OPT_TEXT_MGR: u32 = PART + 0x200;
    const OPT_ENGINE: u32 = PART + 0x300;
    const OPT_ENGINE2: u32 = PART + 0x400;
    const OPT_OWNER: u32 = PART + 0x500;
    const OPT_OWNER2: u32 = PART + 0x600;
    const OPT_IFACE: u32 = PART + 0x700;
    const OPT_POPUP: u32 = PART + 0x800;
    const OPT_TEXT_TABLE: u32 = PART + 0x900;
    const OPT_OWNER_TABLE: u32 = PART + 0xa00;
    const OPT_OWNER_TABLE2: u32 = PART + 0xb00;
    const OPT_IFACE_TABLE: u32 = PART + 0xc00;
    const OPT_POPUP_TABLE: u32 = PART + 0xd00;
    /// The ninth stack word of the popup constructor call, recorded by its answer.
    const OPT_NINTH: u32 = PART + 0xe00;
    /// Two screens (`+0x48` their table: the refresh method sits at byte offset 0x80) and tables.
    const OPT_SCREEN: u32 = PART + 0xf00;
    const OPT_SCREEN2: u32 = PART + 0x1000;
    const OPT_SCREEN_TABLE: u32 = PART + 0x1100;
    const OPT_SCREEN_TABLE2: u32 = PART + 0x1200;

    /// Builds the world: `THIS+0x10` is the engine (its first word the owner, the owner's table
    /// at `+4`), `gp-0x848` the application (`+0x8c` the text manager, its table at `+4`).
    fn opt_world(c: &mut Cpu, seed: u32) {
        let deltas: [&[i16]; 4] = [&[0], &[4, 0], &[-4, 0, 8], &[8, 4, 0, -4]];
        let d = |k: u32| deltas[digit(seed, k, 4)];
        c.bus.write32(THIS + ENGINE, OPT_ENGINE);
        c.bus.write32(OPT_ENGINE, OPT_OWNER);
        c.bus.write32(OPT_ENGINE2, OPT_OWNER2);
        c.bus.write32(OPT_OWNER + 4, OPT_OWNER_TABLE);
        c.bus.write32(OPT_OWNER2 + 4, OPT_OWNER_TABLE2);
        make_vtable(c, OPT_OWNER_TABLE, 32, d(21));
        make_vtable(c, OPT_OWNER_TABLE2, 32, d(22));
        c.bus.write32(OPT_APP + 0x8c, OPT_TEXT_MGR);
        c.bus.write32(OPT_APP2 + 0x8c, OPT_TEXT_MGR);
        c.bus.write32(OPT_TEXT_MGR + 4, OPT_TEXT_TABLE);
        make_vtable(c, OPT_TEXT_TABLE, 32, d(23));
        c.bus.write32(OPT_IFACE + 0xc, OPT_IFACE_TABLE);
        make_vtable(c, OPT_IFACE_TABLE, 16, d(24));
        c.bus.write32(OPT_POPUP + 8, OPT_POPUP_TABLE);
        make_vtable(c, OPT_POPUP_TABLE, 32, d(25));
        c.bus.write32(global(-0x848), OPT_APP);
        c.bus.write32(THIS + SCREEN, OPT_SCREEN);
        c.bus.write32(OPT_SCREEN + 0x48, OPT_SCREEN_TABLE);
        c.bus.write32(OPT_SCREEN2 + 0x48, OPT_SCREEN_TABLE2);
        make_vtable(c, OPT_SCREEN_TABLE, 32, d(26));
        make_vtable(c, OPT_SCREEN_TABLE2, 32, d(27));
    }

    /// What a callee may change behind the caller's back: the engine, the application, the
    /// screen (always one of the two valid screens) and the pad bytes the state methods re-read.
    fn opt_mutate_world(c: &mut Cpu, h: u64) {
        match (h >> 56) % 7 {
            0 => c.bus.write32(
                THIS + ENGINE,
                [OPT_ENGINE, OPT_ENGINE2][(h >> 8) as usize % 2],
            ),
            1 => c
                .bus
                .write32(global(-0x848), [OPT_APP, OPT_APP2][(h >> 8) as usize % 2]),
            2 => c.bus.write32(
                THIS + SCREEN,
                [OPT_SCREEN, OPT_SCREEN2][(h >> 8) as usize % 2],
            ),
            3 => c.bus.write8(THIS + OPT_BASE_PAD, (h >> 12) as u8),
            4 => c.bus.write8(THIS + OPT_SAVE_PAD, (h >> 12) as u8),
            5 => c.bus.write32(OPT_APP + 0x7c, (h >> 12) as u32),
            _ => {}
        }
    }

    // ---- part 1 0018d460 ----
    //@callees: 0039f190 0014dc80 0014dd58 00147138 0014de28 001a0548 0019eba0 0019e960 0039f400 00317670 0039c778 0039c870
    //@fn 0018d460 opt_fx_save_child
    //@answer 0018d460 opt_answer_save_child
    //@mutate 0018d460 opt_mutate_world
    // Events: 0x10, 0xf (kind store 0/1 and the manager call), 0x16 with a zero kind (-1) and a
    // nonzero kind (the whole confirm path: focus byte negative/zero/positive, pad shift 0..31
    // and wrapped, the owner's answer zero or a state, the frame lookup 0xffff or a frame, every
    // callee able to mutate the engine/application/screen/pad words), 0x15 and others (the
    // constants 0x16 and 0xf), wide events that only match in the low word (miss).
    fn opt_fx_save_child(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        opt_world(c, seed);
        let widget = obj(5);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, wide(widget, seed, 2));
        let event = sel(
            seed,
            3,
            &[
                0x10,
                0xf,
                0x16,
                0x16,
                0x16,
                0x16,
                0x16,
                0x15,
                0x11,
                0xe,
                0,
                0x1_0000_0010,
                0x1_0000_0016,
                u64::MAX,
            ],
        );
        set_arg(c, 2, event);
        c.bus.write32(
            widget + OPT_WIDGET_KIND,
            sel(seed, 4, &[0, 1, 3, 0x8000_0000, 7]),
        );
        c.bus.write8(
            THIS + OPT_BASE_FOCUS,
            sel(seed, 5, &[0u8, 3, 0xff, 0x80, 0x7f, 1]),
        );
        c.bus.write8(
            THIS + OPT_SAVE_PAD,
            sel(seed, 6, &[0u8, 1, 5, 31, 32, 0xff]),
        );
    }
    fn opt_answer_save_child(_c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        match target {
            BE_GET_INTERFACE => Some(sx(OPT_IFACE)),
            OPT_SCREEN_FRAME => Some(pick(h, &[0xffff, 0xffff, 3, 0x1_0000_ffff, 0x12345, 0])),
            // The owner's state request (table slot 4, FAKE_BASE + 0x40): zero half the time.
            t if t == FAKE_BASE + 0x40 && (h >> 33) & 1 == 0 => Some(0),
            _ => None,
        }
    }
    boundary_test!(
        opt_save_on_child_event_boundary,
        0x0018_d460,
        opt_save_on_child_event_a,
        192,
        result
    );

    // ---- part 1 0018d648 ----
    //@callees: 0039f400 00317670 00317d70 001d99c8 0039f290
    //@fn 0018d648 opt_fx_save_action
    //@answer 0018d648 opt_answer_save_action
    //@mutate 0018d648 opt_mutate_world
    //@taken 0018d648 opt_taken_save_action
    // Branches: null sender (nothing, v0 untouched); action 5 with kind 3 (popup: text lookup,
    // alloc, nine-argument constructor with its stack word recorded, vcall slot 0xc8, kind
    // reset, push), kind 0..2 (flags = kind), kind >= 4 including the negative word (pad bit
    // added, pad byte 0/3/31/0xff/0x80), the owner answering zero or a state (switch); action 6
    // (owner slot 0x28, kind 0/1/3/negative); other actions and a wide 5 (v0 = 6); every callee
    // may mutate engine/app/screen/pad words; seed % 4 == 3 unwinds one call.
    fn opt_fx_save_action(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        opt_world(c, seed);
        let sender = obj(6);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(
            c,
            1,
            if seed % 7 == 0 {
                0
            } else {
                wide(sender, seed, 2)
            },
        );
        set_arg(
            c,
            2,
            sel(
                seed,
                3,
                &[5, 5, 5, 5, 6, 6, 7, 0, 0x1_0000_0005, 4, u64::MAX],
            ),
        );
        c.bus.write32(
            sender + OPT_WIDGET_KIND,
            sel(seed, 4, &[3, 3, 3, 0, 1, 2, 4, 5, 0x8000_0000, 31]),
        );
        c.bus.write8(
            THIS + OPT_BASE_PAD,
            sel(seed, 5, &[0u8, 3, 31, 0xff, 0x80, 7]),
        );
        c.bus
            .write8(THIS + OPT_SAVE_PAD, sel(seed, 6, &[0u8, 1, 5, 0xff]));
        // Nonzero garbage around the outgoing slot: a missing ninth-argument store shows.
        for off in (4..=0x100).step_by(4) {
            c.bus.write32(difftest::SP - off, 0x5a5a_5a5a);
        }
    }
    fn opt_answer_save_action(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        match target {
            // The constructor takes its ninth argument at `sp + 0`: record it.
            OPT_CONFIRM_CTOR => {
                let ninth = c.bus.read32(c.g[SP][0] as u32);
                c.bus.write32(OPT_NINTH, ninth);
                Some(sx(OPT_POPUP))
            }
            // The owner's state requests (table slots 4 and 5): zero half the time.
            t if (t == FAKE_BASE + 0x40 || t == FAKE_BASE + 0x50) && (h >> 33) & 1 == 0 => Some(0),
            _ => None,
        }
    }
    fn opt_taken_save_action(target: u32) -> usize {
        if target == OPT_CONFIRM_CTOR { 4 } else { 0 }
    }
    boundary_test!(
        opt_save_on_widget_action_boundary,
        0x0018_d648,
        opt_save_on_widget_action_a,
        224,
        result
    );

    // ---- part 1 common ----
    // ---- the options-game world (part 1): widgets with a valid vtable, the audio manager, the options
    // struct and the popup the child event reads its choices from.
    const OPT_WIDGETS: u32 = PART + 0x2000; // eight widgets of 0x400 bytes
    const OPT_WIDGET_TABLE: u32 = PART + 0x4000;
    const OPT_G: u32 = PART + 0x4200; // the audio manager (0x10d8 + 4 bytes)
    const OPT_G_TABLE: u32 = PART + 0x5400;
    const OPT_OPTIONS_END: u32 = OPT_OPTIONS + 0x288;

    fn opt_widget(k: u32) -> u32 {
        OPT_WIDGETS + 0x400 * (k % 8)
    }

    /// Adds the game-specific parts of the world to `opt_world`: random options struct, widgets
    /// (random contents, `+8` their table), the audio manager at `gp - 0x854` and its table.
    fn opt_game_world(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        opt_world(c, seed);
        fill(c, OPT_OPTIONS, OPT_OPTIONS_END - OPT_OPTIONS, rng);
        for k in 0..8 {
            fill(c, opt_widget(k), 0x400, rng);
            c.bus.write32(opt_widget(k) + 8, OPT_WIDGET_TABLE);
        }
        make_vtable(c, OPT_WIDGET_TABLE, 32, &[0, 4, -4, 8]);
        c.bus.write32(global(-0x854), OPT_G);
        c.bus.write32(OPT_G + 0x10d8, OPT_G_TABLE);
        make_vtable(c, OPT_G_TABLE, 32, &[0, 4, -4, 8][(seed as usize % 4)..]);
        // The three option rows' signed index bytes.
        c.bus
            .write8(THIS + OPT_ITEM0, sel(seed, 40, &[0xffu8, 0, 1, 2, 5]));
        c.bus
            .write8(THIS + OPT_ITEM0 + 1, sel(seed, 41, &[0xffu8, 1, 1, 0, 2]));
        c.bus
            .write8(THIS + OPT_ITEM0 + 2, sel(seed, 42, &[0xffu8, 2, 2, 0, 1]));
    }

    /// What a callee may change on the options screens: the row bytes, the options struct, the
    /// audio levels, plus the shared world (engine, application, screen, pad bytes).
    fn opt_mutate_game(c: &mut Cpu, h: u64) {
        match (h >> 52) % 6 {
            0 => c.bus.write8(
                THIS + OPT_ITEM0 + (h >> 8) as u32 % 3,
                [0xffu8, 0, 1, 2, 5][(h >> 16) as usize % 5],
            ),
            1 => c.bus.write32(OPT_OPTIONS, (h >> 8) as u32),
            2 => c
                .bus
                .write8(OPT_OPTIONS + 5 + (h >> 8) as u32 % 2, (h >> 20) as u8),
            _ => opt_mutate_world(c, h),
        }
    }

    /// The answers the options-game fixtures share: widgets from the pool (or none), list values,
    /// the popup's choices, the owner's state requests.
    fn opt_answer_game(_c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        match target {
            BE_GET_INTERFACE => Some(sx(OPT_IFACE)),
            FIND_OBJECT => Some(if (h >> 33) & 3 == 0 {
                0
            } else {
                sx(opt_widget((h >> 40) as u32))
            }),
            OPT_LIST_VALUE => Some(pick(
                h,
                &[
                    0,
                    1,
                    2,
                    3,
                    5,
                    7,
                    8,
                    0x80,
                    0xffff_ffff,
                    0x1_0000_0003,
                    u64::MAX,
                ],
            )),
            // The popup's choice getter (table slot 23).
            t if t == FAKE_BASE + 0x170 => Some(pick(
                h,
                &[0, 1, 5, 0x100, 0x1_0000_0000, 0xffff_ffff_ffff_ff80],
            )),
            // The owner's state requests (table slots 4 and 5): zero half the time.
            t if (t == FAKE_BASE + 0x40 || t == FAKE_BASE + 0x50) && (h >> 33) & 1 == 0 => Some(0),
            _ => None,
        }
    }

    // ---- part 1 00189980 ----
    //@callees: 0014dc80 0014dd58 00317d70 0039e318 0039f290 00317670 00228c08 0039f400 0039a738 0028b180 0029ed90
    //@fn 00189980 opt_fx_game_action
    //@answer 00189980 opt_answer_game
    //@mutate 00189980 opt_mutate_game
    // Branches: null widget (v0 untouched); actions 7 (substate), 5 (hash "6" -> screen-position
    // popup; hash "7" -> calibration popup; neither -> last hash), 6 (commit, refresh, text
    // manager mode, screen refresh, owner request: zero or a state), 9 (rows hit by the widget's
    // name hash in turn: mode with its two list-value calls and text update, the HUD bit, the f20
    // bits; misses and negative rows), other actions below and above 7 (5 and 9) and wide
    // look-alikes; callees mutate the row bytes, the options word and the world.
    fn opt_fx_game_action(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        opt_game_world(c, seed, rng);
        let widget = obj(6);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(
            c,
            1,
            if seed % 9 == 0 {
                0
            } else {
                wide(widget, seed, 2)
            },
        );
        set_arg(
            c,
            2,
            sel(
                seed,
                3,
                &[
                    5,
                    5,
                    5,
                    6,
                    6,
                    7,
                    7,
                    9,
                    9,
                    9,
                    9,
                    8,
                    0,
                    4,
                    0x1_0000_0009,
                    u64::MAX,
                ],
            ),
        );
        c.bus.write32(
            widget + OPT_WIDGET_KIND,
            sel(seed, 4, &[0, 1, 3, 0x8000_0000, 7]),
        );
        c.bus
            .write8(widget + 0x319, sel(seed, 5, &[0u8, 1, 2, 3, 0x80]));
        // The widget's name hash: one of the names action 5 compares with, or the name of the
        // option row `row` (the row bytes are those the world gave, a mutation may change them).
        let rows = [
            c.bus.read8(THIS + OPT_ITEM0),
            c.bus.read8(THIS + OPT_ITEM0 + 1),
            c.bus.read8(THIS + OPT_ITEM0 + 2),
        ];
        let row = digit(seed, 6, 3);
        let name = match digit(seed, 7, 4) {
            0 => la(0x004a_0000, 0x1520),
            1 => la(0x004a_0000, 0x1528),
            _ if (rows[row] as i8) >= 0 => c.bus.read32(OPT_ITEM_LISTS + 4 * rows[row] as u32),
            _ => 0x1234_5678,
        };
        c.bus
            .write32(widget + OPT_WIDGET_NAME_HASH, hash_of(name) as u32);
    }
    boundary_test!(
        opt_game_on_widget_action_boundary,
        0x0018_9980,
        opt_game_on_widget_action_a,
        256,
        result
    );

    // ---- part 1 00189610 ----
    //@callees: 0014dc80 0014dd58 00317670 0014f4f8 00189d60 0028b180 0029ed90
    //@fn 00189610 opt_fx_game_child
    //@answer 00189610 opt_answer_game
    //@mutate 00189610 opt_mutate_game
    // Events: 0x15 and others (v0 = 0x16 after the interface lookups), 0x16 with the popup id
    // hash of "111resetopts" (choice 2 zero/non-zero: reset + player call), "24screen_position"
    // (choice 2 set: the two levels from choices 0/1 stored in the options bytes 5/6; clear: the
    // audio manager call with the current bytes), 0x1b (choice 2 -> reset), other ids; the popup
    // choice answers include a value that is nonzero only in its upper word; callees mutate the
    // options bytes and the world.
    fn opt_fx_game_child(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        opt_game_world(c, seed, rng);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, wide(OPT_POPUP, seed, 2));
        set_arg(
            c,
            2,
            sel(
                seed,
                3,
                &[
                    0x16,
                    0x16,
                    0x16,
                    0x16,
                    0x16,
                    0x16,
                    0x15,
                    0x14,
                    0,
                    0x1_0000_0016,
                    u64::MAX,
                ],
            ),
        );
        let id = match digit(seed, 4, 5) {
            0 => hash_of(la(0x0046_0000, -0x22e0)) as u32,
            1 | 2 => hash_of(la(0x0046_0000, -0x2228)) as u32,
            3 => 0x1b,
            _ => 0x1234,
        };
        c.bus.write32(OPT_POPUP + OPT_STATE_ID, id);
    }
    boundary_test!(
        opt_game_on_child_event_boundary,
        0x0018_9610,
        opt_game_on_child_event_a,
        224,
        result
    );

    // ---- part 1 00189d60 ----
    //@callees: 0014dc80 0014dd58 00317670 0039d860 0039a7a8 0039a738 00228c08
    //@fn 00189d60 opt_fx_game_refresh
    //@answer 00189d60 opt_answer_game
    //@mutate 00189d60 opt_mutate_game
    // Row 0 negative (the world's most common case) or set by the world/mutations; each row's list
    // box found or not (FindObject answers zero or a pool widget); the options struct is random so
    // every mode/HUD/f20 value is hit; list-value answers cover the signed-char conversion
    // (0x80, 0xffff_ffff, upper-word-only); callees mutate the row bytes, the options word and the
    // levels (the volumes call reads bytes 5/6 last).
    fn opt_fx_game_refresh(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        opt_game_world(c, seed, rng);
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        opt_game_refresh_list_boxes_boundary,
        0x0018_9d60,
        opt_game_refresh_list_boxes_a,
        192,
        result
    );

    // ---- part 1 00188f28 ----
    //@callees: 00317670 00397cc0 0039c870 0014dc80 0014dd58 0039d860 0039b960 0039a568 0039a7a8 003a1000
    //@fn 00188f28 opt_fx_game_init
    //@answer 00188f28 opt_answer_init
    //@mutate 00188f28 opt_mutate_game
    // Init resets the row bytes to (-1, 1, 2) itself, so the mutation hook (every third call)
    // is what makes row 0 (and the other rows) take other values: all three rows run (list box
    // found or not; row 0's value lookup found (index byte written by the callee) or not; the label
    // and hint widgets found or not), row 0 negative skips its whole section; CreateScreen answers
    // zero or a screen; the first two lookups may answer a null widget (the world maps address 8 to
    // a valid table so the old and typed vcalls on it read the same words). The value lookup is
    // the owned core on the typed side and the real `UIListBox_FindItemByValue` (folded) on the
    // old side: every pool widget is a list box of one to three entries whose values are 0..7,
    // so row 0's mode is found in some fixtures (the found index selected) and missed in others.
    fn opt_fx_game_init(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        opt_game_world(c, seed, rng);
        c.bus.write32(8, OPT_WIDGET_TABLE);
        for k in 0..8u32 {
            let list = opt_widget(k);
            let count = 1 + k % 3;
            c.bus.write8(list + 0x318, count as u8);
            for i in 0..count {
                c.bus
                    .write32(list + 0xa4 + 0x14 * i, (seed / 3 + 5 * k + i) % 8);
            }
        }
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn opt_answer_init(c: &mut Cpu, target: u32, h: u64, regs: [u64; 6]) -> Option<u64> {
        match target {
            CREATE_SCREEN if (h >> 36) & 1 == 0 => Some(0),
            _ => opt_answer_game(c, target, h, regs),
        }
    }
    boundary_test!(
        opt_game_init_boundary,
        0x0018_8f28,
        opt_game_init_a,
        256,
        result
    );

    // ---- part 2 common ----
    /// The BoltFile cache of the fixtures: ten banks of 256 slots (0x120 bytes each) and the
    /// totals behind them, 0xb4040 bytes in all. It does not fit the part's 0x7000-byte window, so
    /// it sits in free RAM below the stack; the strings and the data blocks the slots point at
    /// live in `PART`.
    const BOLT_CACHE: u32 = 0x0170_0000;
    const BOLT_STRINGS: u32 = PART + 0x100;
    const BOLT_BLOCKS: u32 = PART + 0x800;
    /// A name no slot ever holds.
    const BOLT_OTHER: u32 = PART + 0x500;
    /// The slot the function under test works on (what the callees' mutations aim at).
    const BOLT_FOCUS: u32 = AREA + 0x40;
    /// A counter some answers keep (the allocation requests seen so far).
    const BOLT_AUX: u32 = AREA + 0x44;
    /// Stamps the fixtures draw from: zero, ties and words with the top bit set.
    const BOLT_STAMPS_POOL: [u32; 10] = [
        0,
        1,
        2,
        5,
        5,
        9,
        0x1234,
        0x7fff_ffff,
        0x8000_0000,
        0xffff_ffff,
    ];
    const BOLT_HANDLES: [u32; 4] = [0, 3, 0x40, u32::MAX];
    const BOLT_TYPES: [u32; 6] = [8, 8, 0xb, 3, 5, u32::MAX];

    fn bolt_at(bank: u32, index: u32) -> u32 {
        BOLT_CACHE + bank * 0x12000 + index * 0x120
    }

    fn bolt_string(k: u32) -> u32 {
        BOLT_STRINGS + 0x20 * (k & 15)
    }

    /// The NUL-terminated name `k` of the fixtures at `address`.
    fn bolt_put_name(c: &mut Cpu, address: u32, k: u32) {
        let mut text = format!("file{}.bin", k & 15).into_bytes();
        text.push(0);
        for (i, byte) in text.iter().enumerate() {
            c.bus.write8(address + i as u32, *byte);
        }
    }

    /// The strings, the singleton word and the (empty) totals.
    fn bolt_prepare(c: &mut Cpu) {
        for k in 0..16 {
            bolt_put_name(c, bolt_string(k), k);
        }
        for (i, byte) in b"other.bin\0".iter().enumerate() {
            c.bus.write8(BOLT_OTHER + i as u32, *byte);
        }
        c.bus.write32(global(BOLT_CACHE_GLOBAL), BOLT_CACHE);
    }

    /// One slot of kind `kind` (0 free, 1 idle with data, 2 idle and in use, 3 loaded, 4 loading,
    /// 5 queued) with the other fields drawn from `r`.
    fn bolt_slot_make(c: &mut Cpu, slot: u32, kind: usize, r: u64) {
        let block = BOLT_BLOCKS + 0x40 * ((r >> 8) as u32 & 15);
        let small = (r >> 12) as u32 % 3;
        let (state, data, refs) = match kind {
            0 => (0, 0, 0),
            1 => (0, block, 0),
            2 => (0, block, 1 + small),
            3 => (1, block, small % 2),
            4 => (2, if r & 0x10000 != 0 { block } else { 0 }, small % 2),
            _ => (3, 0, small % 2),
        };
        let size = if kind == 0 {
            0
        } else {
            ((r >> 28) as u32 % 0x30) * 0x1000 + 0x800
        };
        let words = [
            (BOLT_STATE, state),
            (BOLT_DATA, data),
            (BOLT_HANDLE, BOLT_HANDLES[(r >> 20) as usize % 4]),
            (BOLT_ASYNC, (r >> 22) as u32 & 1),
            (BOLT_TYPE, BOLT_TYPES[(r >> 24) as usize % 6]),
            (BOLT_REFS, refs),
            (BOLT_SIZE, size),
            (BOLT_STAMP, BOLT_STAMPS_POOL[(r >> 40) as usize % 10]),
        ];
        for (field, value) in words {
            c.bus.write32(slot + field, value);
        }
        if kind != 0 && (r >> 48) % 4 != 0 {
            bolt_put_name(c, slot + BOLT_NAME, (r >> 52) as u32);
        } else {
            c.bus.write8(slot + BOLT_NAME, 0);
        }
    }

    /// Every slot of bank `bank` drawn from `mix` (the weights of the six kinds).
    fn bolt_bank(c: &mut Cpu, bank: u32, rng: &mut Rng, mix: [u32; 6]) {
        let total: u32 = mix.iter().sum();
        for index in 0..256 {
            let r = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
            let mut at = (r as u32) % total;
            let mut kind = 0;
            while at >= mix[kind] {
                at -= mix[kind];
                kind += 1;
            }
            if kind != 0 {
                bolt_slot_make(c, bolt_at(bank, index), kind, r.rotate_left(32));
            }
        }
    }

    /// The whole cache with bank `own` drawn from `own_mix` and the other banks from `other_mix`,
    /// the stamp counters of the banks small numbers.
    fn bolt_world_own(
        c: &mut Cpu,
        rng: &mut Rng,
        own: u32,
        own_mix: [u32; 6],
        other_mix: [u32; 6],
    ) {
        bolt_prepare(c);
        for bank in 0..10 {
            let mix = if bank == own { own_mix } else { other_mix };
            bolt_bank(c, bank, rng, mix);
            c.bus
                .write32(BOLT_CACHE + BOLT_STAMPS + 4 * bank, 1 + rng.next_u32() % 7);
        }
    }

    /// The whole cache drawn from `mix`.
    fn bolt_world(c: &mut Cpu, rng: &mut Rng, mix: [u32; 6]) {
        bolt_world_own(c, rng, 99, mix, mix);
    }

    /// `strcmp` of two guest strings (at most 0x100 bytes): 0, 1 or -1.
    fn bolt_strcmp(c: &mut Cpu, a: u32, b: u32) -> u64 {
        for i in 0..0x100 {
            let (x, y) = (c.bus.read8(a + i), c.bus.read8(b + i));
            if x != y {
                return if x < y { u64::MAX } else { 1 };
            }
            if x == 0 {
                break;
            }
        }
        0
    }

    /// Argument registers carry whole words: the value in the low half, random upper bits.
    fn bolt_int(rng: &mut Rng, value: u32) -> u64 {
        (rng.next_u32() as u64) << 32 | value as u64
    }

    /// Half of the seeds (by the seed's digit 31, so the other draws stay as they were) run with
    /// the fixtures' cache adopted, as `BoltFile_CacheInit` leaves it in the game: every slot and
    /// the totals typed, their guest words inverted so a raw read of them shows. Called after the
    /// fixture's last write; the answers change the cache through `difftest::store32`.
    fn bolt_adopt(c: &mut Cpu, seed: u32) {
        if digit(seed, 31, 2) != 0 {
            return;
        }
        for bank in 0..BANKS {
            for index in 0..SLOTS {
                difftest::adopt_stale::<BoltSlot>(c, bolt_file::slot_addr(BOLT_CACHE, bank, index));
            }
        }
        difftest::adopt_stale::<bolt_file::BoltTotals>(c, bolt_file::totals_addr(BOLT_CACHE));
    }

    // ---- part 2 0019e238 ----
    //@fn 0019e238 bolt_fx_is_loaded
    /// One slot, its state a loaded 1 or another word (also ones that only differ in the top
    /// bits); the arguments carry random upper halves.
    fn bolt_fx_is_loaded(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_prepare(c);
        let (bank, index) = (digit(seed, 2, 10) as u32, digit(seed, 3, 256) as u32);
        let state = sel(seed, 4, &[1, 1, 0, 2, 3, 0x8000_0001, 0xffff_ffff, 0x101]);
        c.bus.write32(bolt_at(bank, index), state);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        set_arg(c, 1, bolt_int(rng, bank));
        set_arg(c, 2, bolt_int(rng, index));
        bolt_adopt(c, seed);
    }
    leaf_test!(
        bolt_is_loaded_boundary,
        0x0019_e238,
        bolt_is_loaded_a,
        64,
        result
    );

    // ---- part 2 0019e2b0 ----
    //@fn 0019e2b0 bolt_fx_get_data
    /// One slot, loaded (state 1) or not, its data word a pointer or a word with the top bit set
    /// (the result is the sign-extended word).
    fn bolt_fx_get_data(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_prepare(c);
        let (bank, index) = (digit(seed, 2, 10) as u32, digit(seed, 3, 256) as u32);
        let slot = bolt_at(bank, index);
        bolt_slot_make(c, slot, 1 + digit(seed, 5, 5), rng.next_u32() as u64);
        let state = sel(seed, 4, &[1, 1, 1, 0, 2, 3, 0x8000_0001]);
        c.bus.write32(slot, state);
        let data = sel(
            seed,
            6,
            &[BOLT_BLOCKS, BOLT_BLOCKS + 0x80, 0, 0x8000_0000, 0xffff_fff0],
        );
        c.bus.write32(slot + BOLT_DATA, data);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        set_arg(c, 1, bolt_int(rng, bank));
        set_arg(c, 2, bolt_int(rng, index));
        bolt_adopt(c, seed);
    }
    leaf_test!(
        bolt_get_data_boundary,
        0x0019_e2b0,
        bolt_get_data_a,
        64,
        result
    );

    // ---- part 2 0019e330 ----
    //@fn 0019e330 bolt_fx_detach_data
    /// One slot with a data block and a size, the cache's byte total sometimes smaller than the
    /// size (the subtraction wraps), the data word with and without the top bit.
    fn bolt_fx_detach_data(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_prepare(c);
        let (bank, index) = (digit(seed, 2, 10) as u32, digit(seed, 3, 256) as u32);
        let slot = bolt_at(bank, index);
        bolt_slot_make(c, slot, 1 + digit(seed, 5, 5), rng.next_u32() as u64);
        let data = sel(
            seed,
            6,
            &[BOLT_BLOCKS, BOLT_BLOCKS + 0x80, 0, 0x8000_0000, 0xffff_fff0],
        );
        c.bus.write32(slot + BOLT_DATA, data);
        let size = sel(seed, 7, &[0x800, 0x1_0000, 0, 0x7fff_ffff, 0x8000_0000]);
        c.bus.write32(slot + BOLT_SIZE, size);
        let used = sel(seed, 8, &[0x20_0000, 0x1000, 0, 0x98_967f, 0xffff_ffff]);
        c.bus.write32(BOLT_CACHE + BOLT_USED, used);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        set_arg(c, 1, bolt_int(rng, bank));
        set_arg(c, 2, bolt_int(rng, index));
        bolt_adopt(c, seed);
    }
    leaf_test!(
        bolt_detach_data_boundary,
        0x0019_e330,
        bolt_detach_data_a,
        64,
        result
    );

    // ---- part 2 0019d3b0 ----
    //@fn 0019d3b0 bolt_fx_find_free_slot
    /// One bank filled four ways: free slots among others (the first free one answers), no free
    /// slot but idle slots holding data (the lowest stamp answers; ties, zero and top-bit stamps
    /// are in the pool), a lone idle slot among busy ones, and no idle slot at all (-1).
    fn bolt_fx_find_free_slot(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_prepare(c);
        let bank = digit(seed, 2, 10) as u32;
        let mix = match digit(seed, 9, 4) {
            0 => [3, 3, 2, 2, 1, 2],
            1 => [0, 6, 3, 1, 1, 1],
            2 => [0, 0, 0, 4, 3, 3],
            _ => [0, 1, 0, 3, 3, 3],
        };
        bolt_bank(c, bank, rng, mix);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        set_arg(c, 1, bolt_int(rng, bank));
        bolt_adopt(c, seed);
    }
    leaf_test!(
        bolt_find_free_slot_boundary,
        0x0019_d3b0,
        bolt_find_free_slot_a,
        96,
        result
    );

    // ---- part 2 0019d428 ----
    //@callees: 004165a8
    //@fn 0019d428 bolt_fx_find_slot_by_name
    //@answer 0019d428 bolt_answer_find_slot_by_name
    /// One bank of named slots. The name sought is one the bank holds (a slot is forced to hold
    /// it, earlier slots may hold it too: the first answers), one it never holds (all 256 slots
    /// are compared, -1), or the bank has no names at all (no call); the name register carries
    /// random upper bits.
    fn bolt_fx_find_slot_by_name(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_prepare(c);
        let bank = digit(seed, 2, 10) as u32;
        let kind = digit(seed, 9, 4);
        let mix = if kind == 2 {
            [1, 0, 0, 0, 0, 0]
        } else {
            [2, 2, 1, 2, 1, 2]
        };
        bolt_bank(c, bank, rng, mix);
        let name = if kind == 1 {
            BOLT_OTHER
        } else {
            let k = digit(seed, 3, 16) as u32;
            if kind != 2 {
                let forced = bolt_at(bank, digit(seed, 4, 256) as u32);
                bolt_slot_make(c, forced, 1 + digit(seed, 5, 5), rng.next_u32() as u64);
                bolt_put_name(c, forced + BOLT_NAME, k);
            }
            bolt_string(k)
        };
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        set_arg(c, 1, bolt_int(rng, bank));
        set_arg(c, 2, wide(name, seed, 7));
        bolt_adopt(c, seed);
    }
    /// `strcmp` answers from the strings' bytes.
    fn bolt_answer_find_slot_by_name(
        c: &mut Cpu,
        target: u32,
        _h: u64,
        regs: [u64; 6],
    ) -> Option<u64> {
        (target == BOLT_STRCMP).then(|| bolt_strcmp(c, regs[0] as u32, regs[1] as u32))
    }
    boundary_test!(
        bolt_find_slot_by_name_boundary,
        0x0019_d428,
        bolt_find_slot_by_name_a,
        64,
        result
    );

    // ---- part 2 0019cdf0 ----
    //@callees: 0019ce68
    //@fn 0019cdf0 bolt_fx_cache_ctor
    /// The cache object is a random state object; the singleton word starts out with a random
    /// value (the constructor overwrites it with `this`); `this` carries random upper halves.
    fn bolt_fx_cache_ctor(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        c.bus.write32(global(BOLT_CACHE_GLOBAL), rng.next_u32());
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        bolt_cache_ctor_boundary,
        0x0019_cdf0,
        bolt_cache_ctor_a,
        32,
        result
    );

    // ---- part 2 0019ce20 ----
    //@callees: 0019cf40 00317e50
    //@fn 0019ce20 bolt_fx_cache_dtor
    /// The flags word with and without bit 0 (also with only upper bits set); the singleton word
    /// starts out as a random value.
    fn bolt_fx_cache_dtor(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        c.bus.write32(global(BOLT_CACHE_GLOBAL), rng.next_u32());
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(
            c,
            1,
            sel(
                seed,
                2,
                &[0, 1, 3, 2, 0x1_0000_0001, 0x1_0000_0000, u64::MAX],
            ),
        );
    }
    boundary_test!(
        bolt_cache_dtor_boundary,
        0x0019_ce20,
        bolt_cache_dtor_a,
        48,
        result
    );

    // ---- part 2 0019dc20 ----
    //@callees: 003df980 003df9d8 0019d000 00317e98
    //@fn 0019dc20 bolt_fx_release
    //@answer 0019dc20 bolt_answer_release
    /// One slot with a reference count from 0 to 0xffffffff (the decrement is signed 32-bit),
    /// loading or idle/loaded/queued, a handle, a data word and the load thread count. The poll
    /// (finished or not, and it may swap the handle) and the unpack (it may change the data word)
    /// act on the slot behind the typed body's back, so the handle and the data word must be
    /// read again after those calls.
    fn bolt_fx_release(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_prepare(c);
        let (bank, index) = (digit(seed, 2, 10) as u32, digit(seed, 3, 256) as u32);
        let slot = bolt_at(bank, index);
        c.bus.write32(BOLT_FOCUS, slot);
        bolt_slot_make(c, slot, 1 + digit(seed, 5, 5), rng.next_u32() as u64);
        let refs = sel(seed, 6, &[2, 3, 1, 1, 0, 0x8000_0000, 0xffff_ffff, 1]);
        c.bus.write32(slot + BOLT_REFS, refs);
        let state = sel(seed, 7, &[2, 2, 2, 1, 0, 3]);
        c.bus.write32(slot, state);
        let handle = sel(seed, 8, &[3, 0x40, 0xffff_ffff, 0]);
        c.bus.write32(slot + BOLT_HANDLE, handle);
        let data = sel(seed, 9, &[0, BOLT_BLOCKS, BOLT_BLOCKS + 0x40, 0x8000_0000]);
        c.bus.write32(slot + BOLT_DATA, data);
        let threads = sel(seed, 10, &[3, 1, 0, 5, 0x8000_0000]);
        c.bus.write32(BOLT_CACHE + BOLT_THREADS, threads);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        set_arg(c, 1, bolt_int(rng, bank));
        set_arg(c, 2, bolt_int(rng, index));
        bolt_adopt(c, seed);
    }
    /// The status poll answers finished (1) or not, and may swap the handle; the unpack may
    /// change the data word.
    fn bolt_answer_release(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        let slot = c.bus.read32(BOLT_FOCUS);
        match target {
            BOLT_ASYNC_STATUS => {
                if h & 0x100 != 0 {
                    difftest::store32(c, slot + BOLT_HANDLE, (h >> 8) as u32 | 1);
                }
                Some(pick(h, &[1, 1, 1, 0, 2, u64::MAX]))
            }
            BOLT_UNPACK_SLOT => {
                let data = if h & 0x200 != 0 {
                    0
                } else {
                    BOLT_BLOCKS + 0x40 * ((h >> 10) as u32 & 7)
                };
                difftest::store32(c, slot + BOLT_DATA, data);
                None
            }
            _ => None,
        }
    }
    boundary_test!(
        bolt_release_boundary,
        0x0019_dc20,
        bolt_release_a,
        128,
        result
    );

    // ---- part 2 0019d4b8 ----
    //@callees: 003df9d8 00317e98
    //@fn 0019d4b8 bolt_fx_free_slot
    //@answer 0019d4b8 bolt_answer_free_slot
    /// One slot: loading with and without the async flag (the handle is released first), idle
    /// or loaded, with and without a data block (freed), a size against a byte total that may be
    /// smaller (wrapping subtraction); the handle release changes the slot's size behind the
    /// typed body's back, so the size must be read after that call.
    fn bolt_fx_free_slot(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_prepare(c);
        let (bank, index) = (digit(seed, 2, 10) as u32, digit(seed, 3, 256) as u32);
        let slot = bolt_at(bank, index);
        c.bus.write32(BOLT_FOCUS, slot);
        bolt_slot_make(c, slot, 1 + digit(seed, 5, 5), rng.next_u32() as u64);
        let state = sel(seed, 6, &[2, 2, 2, 1, 0, 3]);
        c.bus.write32(slot, state);
        c.bus
            .write32(slot + BOLT_ASYNC, sel(seed, 7, &[1, 1, 0, 0x8000_0000]));
        let data = sel(seed, 8, &[0, BOLT_BLOCKS, BOLT_BLOCKS + 0x40, 0x8000_0000]);
        c.bus.write32(slot + BOLT_DATA, data);
        let size = sel(seed, 9, &[0x800, 0x1_0000, 0, 0x7fff_ffff, 0x8000_0000]);
        c.bus.write32(slot + BOLT_SIZE, size);
        let used = sel(seed, 10, &[0x20_0000, 0x1000, 0, 0x98_967f, 0xffff_ffff]);
        c.bus.write32(BOLT_CACHE + BOLT_USED, used);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        set_arg(c, 1, bolt_int(rng, bank));
        set_arg(c, 2, bolt_int(rng, index));
        bolt_adopt(c, seed);
    }
    /// The handle release rewrites the slot's size.
    fn bolt_answer_free_slot(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        if target == BOLT_ASYNC_RELEASE {
            let slot = c.bus.read32(BOLT_FOCUS);
            difftest::store32(c, slot + BOLT_SIZE, ((h >> 12) as u32 & 0xf) * 0x400);
        }
        None
    }
    boundary_test!(
        bolt_free_slot_boundary,
        0x0019_d4b8,
        bolt_free_slot_a,
        128,
        result
    );

    // ---- part 2 common ----
    /// Where the comparators' two sort elements (`(bank << 16) | index` words) live.
    const BOLT_ELEMENT_A: u32 = PART + 0x40;
    const BOLT_ELEMENT_B: u32 = PART + 0x44;
    /// (state, type, stamp) of the slots the comparators look at: deferred models, deferred
    /// textures, and slots that miss one of the three conditions.
    const BOLT_PROFILES: [(u32, u32, u32); 9] = [
        (3, 8, 0),
        (3, 8, 0),
        (3, 0xb, 0),
        (3, 0xb, 0),
        (3, 8, 5),
        (1, 8, 0),
        (3, 3, 0),
        (0, 0xb, 0),
        (3, 0xb, 0x8000_0000),
    ];

    /// Two sort elements into one bank (the same slot one time in eight) and the two slots'
    /// profiles and names; the bank half of the second element is garbage. A third of the seeds
    /// make both slots deferred files of `kind` (the name compare), a third only the first, a
    /// third draw both profiles from the pool (deferred ones or slots that miss a condition).
    fn bolt_compare_fixture(c: &mut Cpu, seed: u32, rng: &mut Rng, kind: u32) {
        bolt_prepare(c);
        let bank = digit(seed, 2, 10) as u32;
        let index_a = digit(seed, 3, 256) as u32;
        let index_b = if digit(seed, 4, 8) == 0 {
            index_a
        } else {
            digit(seed, 5, 256) as u32
        };
        let mode = digit(seed, 8, 3);
        for (j, index) in [(0u32, index_a), (1, index_b)] {
            let slot = bolt_at(bank, index);
            let (state, slot_kind, stamp) = if mode == 0 || (mode == 1 && j == 0) {
                (3, kind, 0)
            } else {
                sel(seed, 6 + j, &BOLT_PROFILES)
            };
            c.bus.write32(slot, state);
            c.bus.write32(slot + BOLT_TYPE, slot_kind);
            c.bus.write32(slot + BOLT_STAMP, stamp);
            bolt_put_name(c, slot + BOLT_NAME, rng.next_u32());
        }
        c.bus.write32(BOLT_ELEMENT_A, bank << 16 | index_a);
        c.bus
            .write32(BOLT_ELEMENT_B, (rng.next_u32() & 0xffff_0000) | index_b);
        set_arg(c, 0, wide(BOLT_ELEMENT_A, seed, 11));
        set_arg(c, 1, wide(BOLT_ELEMENT_B, seed, 12));
        bolt_adopt(c, seed);
    }

    /// `strcasecmp` answers a sign from the names' bytes (and 0 for equal ones).
    fn bolt_answer_compare(c: &mut Cpu, target: u32, _h: u64, regs: [u64; 6]) -> Option<u64> {
        (target == BOLT_STRCASECMP).then(|| bolt_strcmp(c, regs[0] as u32, regs[1] as u32))
    }

    // ---- part 2 0019dd10 ----
    //@callees: 0041aa88
    //@fn 0019dd10 bolt_fx_compare_model_slots
    //@answer 0019dd10 bolt_answer_compare
    /// Both slots deferred models (name compare), one deferred and the other not (-1 / 1), neither
    /// (0), the two elements naming the same slot.
    fn bolt_fx_compare_model_slots(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_compare_fixture(c, seed, rng, BOLT_KIND_MODEL);
    }
    boundary_test!(
        bolt_compare_model_slots_boundary,
        0x0019_dd10,
        bolt_compare_model_slots_a,
        128,
        result
    );

    // ---- part 2 0019de18 ----
    //@callees: 0041aa88
    //@fn 0019de18 bolt_fx_compare_texture_slots
    //@answer 0019de18 bolt_answer_compare
    /// The same fixture as the model comparator (its profiles hold deferred models and deferred
    /// textures): here the textures are the deferred ones.
    fn bolt_fx_compare_texture_slots(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_compare_fixture(c, seed, rng, BOLT_KIND_TEXTURE);
    }
    boundary_test!(
        bolt_compare_texture_slots_boundary,
        0x0019_de18,
        bolt_compare_texture_slots_a,
        128,
        result
    );

    // ---- part 2 0019ce68 ----
    //@callees: 00317d70 0019cb38 0019cb60
    //@fn 0019ce68 bolt_fx_cache_init
    /// A whole cache of random slots (every field of every slot is reset except the async flag
    /// and the stamp, which the RAM diff checks), random totals and counters, the file index
    /// manager word zero (allocate and construct) or set (reset it); `this` is the cache with
    /// random upper halves.
    fn bolt_fx_cache_init(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        let mix = sel(seed, 2, &[[2, 2, 1, 2, 1, 2], [0, 4, 1, 2, 1, 1]]);
        bolt_world(c, rng, mix);
        c.bus.write32(BOLT_CACHE + BOLT_USED, rng.next_u32());
        c.bus.write32(BOLT_CACHE + BOLT_THREADS, rng.next_u32());
        let manager = if digit(seed, 3, 2) == 0 { 0 } else { obj(seed) };
        c.bus.write32(global(BOLT_INDEX_GLOBAL), manager);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        bolt_adopt(c, seed);
    }
    boundary_test!(bolt_cache_init_boundary, 0x0019_ce68, bolt_cache_init_a, 32);

    // ---- part 2 0019cf40 ----
    //@callees: 00317e50 003df9d8 00317e98
    //@fn 0019cf40 bolt_fx_cache_shutdown
    //@answer 0019cf40 bolt_answer_cache_shutdown
    /// A sparse cache (most slots free, a few loading or holding data: the real FreeSlot runs
    /// 2560 times and calls the faked release/free for those), random stamp counters, the file
    /// index manager word zero (v0 stays 0) or set (it is deleted and the word cleared).
    fn bolt_fx_cache_shutdown(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_world(c, rng, [60, 1, 0, 1, 1, 0]);
        let manager = if digit(seed, 3, 2) == 0 { 0 } else { obj(seed) };
        c.bus.write32(global(BOLT_INDEX_GLOBAL), manager);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        bolt_adopt(c, seed);
    }
    /// Freeing a slot replaces the file index manager, which is read after the last slot. In half
    /// of the seeds it also replaces the stamps of all banks: a bank's is set after its last slot.
    /// The other half leaves them alone, so that a bank whose stamp is not set shows.
    fn bolt_answer_cache_shutdown(
        c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        if target != OPERATOR_DELETE {
            let manager = if h & 3 == 0 { 0 } else { obj((h >> 2) as u32) };
            c.bus.write32(global(BOLT_INDEX_GLOBAL), manager);
            if (c.bus.read32(SEED) / 4).is_multiple_of(2) {
                for bank in 0..BANKS {
                    let stamp = (h >> 8) as u32 | 2;
                    difftest::store32(c, BOLT_CACHE + BOLT_STAMPS + 4 * bank, stamp);
                }
            }
        }
        None
    }
    boundary_test!(
        bolt_cache_shutdown_boundary,
        0x0019_cf40,
        bolt_cache_shutdown_a,
        32,
        result
    );

    // ---- part 2 0019d000 ----
    //@callees: 003b4818 0019d578 00317e30 003e5700 003e5760 0019d738 003b47f8 00317e98
    //@fn 0019d000 bolt_fx_unpack_slot
    //@answer 0019d000 bolt_answer_unpack_slot
    /// A slot with packed data (or none, or a null slot pointer), the unpacked size answered 0,
    /// negative, huge-positive or ordinary (a whole 64-bit register), the allocation failing a
    /// few times before it succeeds (evict and retry), and the unpack changing the slot's data
    /// word behind the typed body's back (the old block is read again afterwards).
    fn bolt_fx_unpack_slot(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_prepare(c);
        let (bank, index) = (digit(seed, 2, 10) as u32, digit(seed, 3, 256) as u32);
        let slot = bolt_at(bank, index);
        c.bus.write32(BOLT_FOCUS, slot);
        c.bus.write32(BOLT_AUX, 0);
        bolt_slot_make(c, slot, 1 + digit(seed, 5, 5), rng.next_u32() as u64);
        let data = sel(seed, 6, &[BOLT_BLOCKS, BOLT_BLOCKS + 0x40, BOLT_BLOCKS, 0]);
        c.bus.write32(slot + BOLT_DATA, data);
        let held = sel(seed, 7, &[0x800, 0, 0x1_0000, 0x7fff_ffff, 0x8000_0000]);
        c.bus.write32(slot + BOLT_SIZE, held);
        c.bus.write32(BOLT_CACHE + BOLT_USED, rng.next_u32());
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        set_arg(c, 1, bolt_int(rng, bank));
        let slot_arg = if digit(seed, 8, 8) == 0 {
            0
        } else {
            wide(slot, seed, 9)
        };
        set_arg(c, 2, slot_arg);
        bolt_adopt(c, seed);
    }
    /// The unpacked size, the allocation (every third request succeeds at the latest) and the
    /// unpack's change of the slot's data word.
    fn bolt_answer_unpack_slot(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        let slot = c.bus.read32(BOLT_FOCUS);
        match target {
            BOLT_UNPACK_SIZE => Some(pick(
                h,
                &[
                    0,
                    1,
                    0x1000,
                    0x2_0000,
                    u64::MAX,
                    0x1_0000_0005,
                    0x7fff_ffff,
                    0xffff_ffff_8000_0000,
                    0x40_0000,
                    0x2_0000,
                ],
            )),
            BOLT_ALLOC => {
                let k = c.bus.read32(BOLT_AUX);
                c.bus.write32(BOLT_AUX, k + 1);
                Some(if k % 3 == 2 || h & 0x1000 != 0 {
                    sx(BOLT_BLOCKS + 0x100 + 0x40 * ((h >> 16) as u32 & 7))
                } else {
                    0
                })
            }
            BOLT_UNPACK => {
                let data = if h & 0x200 != 0 {
                    0
                } else {
                    BOLT_BLOCKS + 0x40 * ((h >> 10) as u32 & 7)
                };
                difftest::store32(c, slot + BOLT_DATA, data);
                None
            }
            _ => None,
        }
    }
    boundary_test!(
        bolt_unpack_slot_boundary,
        0x0019_d000,
        bolt_unpack_slot_a,
        160
    );

    // ---- part 2 0019d140 ----
    //@callees: 0019d8b8
    //@fn 0019d140 bolt_fx_start_next_queued
    /// A full cache: queued slots in the own bank (stamps from the pool: the best-stamp-0 rule
    /// takes later slots whatever their stamp), none in the own bank but in other banks (the
    /// first bank with one answers), or none anywhere (0, no call). The bank register is
    /// canonical in half of the seeds (the other-bank loop then skips it) and carries upper bits
    /// in the others.
    fn bolt_fx_start_next_queued(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        let bank = digit(seed, 2, 10) as u32;
        let (own, other) = match digit(seed, 9, 4) {
            0 => ([3, 1, 1, 1, 1, 3], [4, 1, 1, 1, 1, 1]),
            1 => ([3, 1, 1, 1, 1, 0], [6, 1, 1, 1, 1, 1]),
            2 => ([3, 1, 1, 1, 1, 0], [30, 1, 1, 1, 1, 0]),
            _ => ([1, 0, 0, 0, 0, 4], [20, 0, 0, 0, 0, 1]),
        };
        bolt_world_own(c, rng, bank, own, other);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        let bank_arg = if digit(seed, 12, 2) == 0 {
            bank as u64
        } else {
            bolt_int(rng, bank)
        };
        set_arg(c, 1, bank_arg);
        bolt_adopt(c, seed);
    }
    boundary_test!(
        bolt_start_next_queued_boundary,
        0x0019_d140,
        bolt_start_next_queued_a,
        96,
        result
    );

    // ---- part 2 0019d578 ----
    //@callees: 003df9d8 00317e98
    //@fn 0019d578 bolt_fx_ensure_budget
    /// A full cache with idle slots holding data (state 0, refs 0) in all banks, the byte total
    /// set relative to the limit: already within it (also a signed overflow of the sum: no
    /// work), slightly over (the first few evictable slots of the other banks go), far over
    /// (every other bank, then the oldest-stamp slots of the own bank, until none is left).
    /// FreeSlot runs for real, so the totals and slots change as in the game; the size register
    /// and the bank register carry upper bits in some seeds.
    fn bolt_fx_ensure_budget(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        let bank = digit(seed, 2, 10) as u32;
        bolt_world_own(c, rng, bank, [8, 3, 1, 1, 1, 1], [40, 1, 4, 1, 1, 1]);
        let size = sel(seed, 6, &[0x1000u32, 0x2_0000, 0, 0x40_0000, 0x1000]);
        let delta = sel(
            seed,
            7,
            &[
                -0x1_0000i64,
                0,
                1,
                0x3000,
                0x4_0000,
                0x4000_0000,
                0x7000_0000,
                0x20_0000,
            ],
        );
        let used = (BOLT_LIMIT as i64 - size as i64 + delta) as u32;
        c.bus.write32(BOLT_CACHE + BOLT_USED, used);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        let bank_arg = if digit(seed, 12, 2) == 0 {
            bank as u64
        } else {
            bolt_int(rng, bank)
        };
        set_arg(c, 1, bank_arg);
        set_arg(c, 2, bolt_int(rng, size));
        bolt_adopt(c, seed);
    }
    boundary_test!(
        bolt_ensure_budget_boundary,
        0x0019_d578,
        bolt_ensure_budget_a,
        128,
        result
    );

    // ---- part 2 0019d738 ----
    //@callees: 003df9d8 00317e98
    //@fn 0019d738 bolt_fx_evict_bytes
    /// A full cache with idle slots holding data in all banks; the bytes to release range from
    /// nothing (the first evictable slot still goes) and a few kilobytes (the first other-bank
    /// slots) to more than all slots hold (every other bank, then the own bank's oldest-stamp
    /// slots until none is left: v0 -0x120). FreeSlot runs for real. The size register carries
    /// upper bits in some seeds and the bank register is canonical or not.
    fn bolt_fx_evict_bytes(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        let bank = digit(seed, 2, 10) as u32;
        bolt_world_own(c, rng, bank, [8, 3, 1, 1, 1, 1], [40, 1, 4, 1, 1, 1]);
        let size = sel(
            seed,
            6,
            &[
                0u32,
                1,
                0x800,
                0x1_0000,
                0x6_0000,
                0x40_0000,
                0x7fff_ffff,
                0xffff_ffff,
                0x30_0000,
            ],
        );
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        let bank_arg = if digit(seed, 12, 2) == 0 {
            bank as u64
        } else {
            bolt_int(rng, bank)
        };
        set_arg(c, 1, bank_arg);
        set_arg(c, 2, bolt_int(rng, size));
        bolt_adopt(c, seed);
    }
    boundary_test!(
        bolt_evict_bytes_boundary,
        0x0019_d738,
        bolt_evict_bytes_a,
        128,
        result
    );

    // ---- part 2 0019da10 ----
    //@callees: 003df9d8 00317e98 0019d8b8 004165a8
    //@fn 0019da10 bolt_fx_acquire
    //@answer 0019da10 bolt_answer_acquire
    /// One bank in five shapes: the name is held by a forced slot in state 0/1/2/3 (found: stamped
    /// or deferred, synchronous or asynchronous, a loading slot's handle released, a queued one
    /// loaded), or absent while the bank has free slots, only idle slots with data (the oldest
    /// stamp is taken and freed), or no idle slot at all (index -1: the old body works on the
    /// slot before the bank). FindSlotByName, FindFreeSlot, FreeSlot and strcpy run for real.
    /// `async` and `deferred` are whole registers (also nonzero with a zero low word), the load
    /// thread count positive, zero or negative.
    fn bolt_fx_acquire(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_prepare(c);
        let bank = digit(seed, 2, 10) as u32;
        let shape = digit(seed, 9, 5);
        let mix = match shape {
            0 | 4 => [3, 2, 2, 2, 2, 2],
            1 => [3, 2, 2, 2, 2, 2],
            2 => [0, 6, 2, 3, 3, 3],
            _ => [0, 0, 0, 4, 3, 3],
        };
        bolt_bank(c, bank, rng, mix);
        c.bus
            .write32(BOLT_CACHE + BOLT_STAMPS + 4 * bank, 1 + rng.next_u32() % 7);
        c.bus.write32(
            BOLT_CACHE + BOLT_THREADS,
            sel(seed, 10, &[0, 2, 0x8000_0000, 1]),
        );
        // an early slot, so that an earlier slot with the same name is unlikely
        let forced = bolt_at(bank, digit(seed, 4, 8) as u32);
        c.bus.write32(BOLT_FOCUS, forced);
        let k = digit(seed, 3, 16) as u32;
        let name = if shape == 0 || shape == 4 {
            // the name is held: this slot (an earlier slot with the name would answer first)
            bolt_slot_make(c, forced, 1 + digit(seed, 5, 5), rng.next_u32() as u64);
            bolt_put_name(c, forced + BOLT_NAME, k);
            let state = sel(seed, 13, &[0, 1, 2, 3, 3, 2, 0, 1]);
            c.bus.write32(forced, state);
            c.bus
                .write32(forced + BOLT_HANDLE, sel(seed, 14, &[3, 0x40, 0xffff_ffff]));
            bolt_string(k)
        } else {
            BOLT_OTHER
        };
        let flag = |k| sel(seed, k, &[0u64, 1, 2, 0x1_0000_0000, u64::MAX, 0]);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        set_arg(c, 1, bolt_int(rng, bank));
        set_arg(c, 2, wide(name, seed, 7));
        set_arg(c, 3, sel(seed, 15, &[8, 0xb, 3, 0x1_0000_0008, u64::MAX]));
        set_arg(c, 4, flag(16));
        set_arg(c, 5, flag(17));
        bolt_adopt(c, seed);
    }
    /// `strcmp` answers from the bytes; the handle release and the load change the forced slot's
    /// reference count behind the typed body's back (it is read after those calls).
    fn bolt_answer_acquire(c: &mut Cpu, target: u32, h: u64, regs: [u64; 6]) -> Option<u64> {
        let slot = c.bus.read32(BOLT_FOCUS);
        match target {
            BOLT_STRCMP => Some(bolt_strcmp(c, regs[0] as u32, regs[1] as u32)),
            BOLT_ASYNC_RELEASE | BOLT_LOAD_SLOT => {
                difftest::store32(c, slot + BOLT_REFS, (h >> 12) as u32 % 4);
                None
            }
            _ => None,
        }
    }
    boundary_test!(
        bolt_acquire_boundary,
        0x0019_da10,
        bolt_acquire_a,
        256,
        result
    );

    // ---- part 2 common ----
    /// A bank for the prioritising pass: every slot but a few deviating ones (a number from none
    /// to one in eight) is a deferred file of `kind` (stamp 0, type `kind`, state mostly queued),
    /// so the walk runs through the sorted order for a while before a deviating slot ends it.
    fn bolt_prioritize_bank(c: &mut Cpu, seed: u32, rng: &mut Rng, bank: u32, kind: u32) {
        bolt_bank(c, bank, rng, [2, 2, 2, 2, 2, 4]);
        let deviants = sel(seed, 20, &[0u32, 0, 1, 3, 32]);
        for index in 0..256 {
            let slot = bolt_at(bank, index);
            if deviants != 0 && rng.next_u32() % 256 < deviants {
                continue;
            }
            c.bus.write32(slot + BOLT_STAMP, 0);
            c.bus.write32(slot + BOLT_TYPE, kind);
            let state = [3, 3, 3, 1, 0, 2][rng.next_u32() as usize % 6];
            c.bus.write32(slot, state);
        }
        c.bus
            .write32(BOLT_CACHE + BOLT_STAMPS + 4 * bank, 1 + rng.next_u32() % 7);
        c.bus.write32(
            BOLT_CACHE + BOLT_THREADS,
            sel(seed, 10, &[0, 0, 3, 0x8000_0000]),
        );
    }

    /// The fake `qsort` permutes the 256-word sort buffer (a rotation, sometimes reversed) so the
    /// walk meets the slots in a different order than the index order.
    fn bolt_answer_prioritize(c: &mut Cpu, target: u32, h: u64, regs: [u64; 6]) -> Option<u64> {
        if target == BOLT_QSORT {
            let buffer = regs[0] as u32;
            let rotate = (h >> 8) as u32 % 256;
            let reverse = h & 1 != 0;
            let words: Vec<u32> = (0..256).map(|i| c.bus.read32(buffer + 4 * i)).collect();
            for i in 0..256u32 {
                let from = if reverse { 255 - i } else { i };
                c.bus
                    .write32(buffer + 4 * i, words[((from + rotate) % 256) as usize]);
            }
        }
        None
    }

    // ---- part 2 0019df20 ----
    //@callees: 00418ef8 0019d8b8
    //@fn 0019df20 bolt_fx_prioritize_models
    //@answer 0019df20 bolt_answer_prioritize
    /// A bank of deferred models with a few deviating slots, sorted by a permuting fake `qsort`;
    /// the thread count positive (stamps only), zero or negative (queued slots are loaded);
    /// the walk ends at a stamped slot, at a slot of another type, or after all 256.
    fn bolt_fx_prioritize_models(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_prepare(c);
        let bank = digit(seed, 2, 10) as u32;
        bolt_prioritize_bank(c, seed, rng, bank, BOLT_KIND_MODEL);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        set_arg(c, 1, bolt_int(rng, bank));
        bolt_adopt(c, seed);
    }
    boundary_test!(
        bolt_prioritize_models_boundary,
        0x0019_df20,
        bolt_prioritize_models_a,
        96,
        result
    );

    // ---- part 2 0019e070 ----
    //@callees: 00418ef8 0019d8b8
    //@fn 0019e070 bolt_fx_prioritize_textures
    //@answer 0019e070 bolt_answer_prioritize
    /// The model fixture with textures (type 0xb, comparator 0x19de18) as the deferred files.
    fn bolt_fx_prioritize_textures(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        bolt_prepare(c);
        let bank = digit(seed, 2, 10) as u32;
        bolt_prioritize_bank(c, seed, rng, bank, BOLT_KIND_TEXTURE);
        set_arg(c, 0, wide(BOLT_CACHE, seed, 1));
        set_arg(c, 1, bolt_int(rng, bank));
        bolt_adopt(c, seed);
    }
    boundary_test!(
        bolt_prioritize_textures_boundary,
        0x0019_e070,
        bolt_prioritize_textures_a,
        96,
        result
    );

    // ---- part 3 common ----
    // ---- reward gallery fixtures (part 3) -------------------------------------------------------
    // The private area (`PART`): vtables made with `make_vtable` (every slot's target is a
    // `FAKE_BASE` stand-in the `miss` hook answers), the helper objects they hang off and the
    // globals the gallery reads.
    const GAL_VT_STATE: u32 = PART;
    const GAL_VT_STATE2: u32 = PART + 0x700;
    const GAL_VT_INPUT: u32 = PART + 0x200;
    const GAL_VT_INPUT2: u32 = PART + 0x900;
    const GAL_VT_WIDGET: u32 = PART + 0x300;
    const GAL_VT_SOUND: u32 = PART + 0x400;
    const GAL_SOUND: u32 = PART + 0x440;
    const GAL_ENGINE: u32 = PART + 0x450;
    const GAL_FACTORY: u32 = PART + 0x470;
    const GAL_VT_FACTORY: u32 = PART + 0x480;
    const GAL_INPUT: u32 = PART + 0x500;
    const GAL_ASSETS: u32 = PART + 0x540;
    const GAL_MGR: u32 = PART + 0x5e0;
    const GAL_IFACE: u32 = PART + 0x600;
    const GAL_VT_IFACE: u32 = PART + 0x620;
    const GAL_RENDER: u32 = PART + 0x1000;
    const GAL_VT_RENDER: u32 = PART + 0x2100;
    const GAL_RENDER2: u32 = PART + 0x3000;
    const GAL_VT_RENDER2: u32 = PART + 0x4200;
    const GAL_DATA: u32 = PART + 0x2300;
    const GAL_ITEMS: u32 = PART + 0x2400;
    const GAL_WIDGET: u32 = PART + 0x2c00;
    /// Position objects (`+0x40` parent, `+0x44..+0x50` local position) for the world-position
    /// core, four of 0x100 bytes.
    const GAL_POSITIONS: u32 = PART + 0x5000;
    /// Edge patterns for position floats: signs, zero, subnormal, infinities, large and ties.
    const GAL_FLOATS_POOL: [u32; 10] = [
        0x3f80_0000,
        0x4040_0000,
        0x8000_0000,
        0x0000_0001,
        0x7f80_0000,
        0xff80_0000,
        0x4120_0000,
        0xc2c8_0000,
        0x0000_0000,
        0x3f00_0001,
    ];

    /// Gives `count` objects of `stride` bytes at `base` a local position drawn from `pool`
    /// (`+0x44..+0x50`) and a parent (`+0x40`): none or the next object, so the chains are
    /// acyclic and up to `count - 1` parents long.
    fn plant_positions(c: &mut Cpu, base: u32, stride: u32, count: u32, seed: u32, pool: &[u32]) {
        for k in 0..count {
            let object = base + stride * k;
            let parent = if k + 1 < count && sel(seed, 20 + k, &[0u32, 1, 2]) == 2 {
                base + stride * (k + 1)
            } else {
                0
            };
            c.bus.write32(object + 0x40, parent);
            for i in 0..3 {
                c.bus
                    .write32(object + 0x44 + 4 * i, sel(seed, 40 + 3 * k + i, pool));
            }
        }
    }
    /// The stand-in target of the virtual slot at byte offset `offset` of any fixture table.
    const fn gal_slot_target(offset: u32) -> u32 {
        FAKE_BASE + 0x10 * (offset / 8)
    }

    /// The common world of the gallery tests: the vtables of the state (slot deltas vary), the
    /// input object, the widget class, the sound object (also at `gp + 0x2968`), the engine and
    /// its factory, the asset owner (`gp - 0x848`) and the render context (`gp - 0x854`).
    fn gal_world(c: &mut Cpu, seed: u32) {
        make_vtable(c, GAL_VT_STATE, 64, &[0, 8, -8, 0x10]);
        make_vtable(c, GAL_VT_STATE2, 64, &[0x20, -0x10, 0, 4]);
        make_vtable(c, GAL_VT_INPUT, 32, &[0, 4, 0, -4]);
        make_vtable(c, GAL_VT_INPUT2, 32, &[4, 0, -4, 0]);
        make_vtable(c, GAL_VT_WIDGET, 16, &[0, 0, 8, -4]);
        make_vtable(c, GAL_VT_SOUND, 8, &[0, 8, 0]);
        make_vtable(c, GAL_VT_FACTORY, 16, &[0, 0x10, -8]);
        make_vtable(c, GAL_VT_RENDER, 64, &[0, 0x20, 0]);
        make_vtable(c, GAL_VT_RENDER2, 64, &[0x10, 0, -0x10]);
        c.bus
            .write32(GAL_RENDER2 + GAL_RENDER_VTABLE, GAL_VT_RENDER2);
        make_vtable(c, GAL_VT_IFACE, 8, &[0, 8, -4, 0]);
        c.bus.write32(THIS + VTABLE, GAL_VT_STATE);
        c.bus.write32(GAL_SOUND, GAL_VT_SOUND);
        c.bus.write32(global(0x2968), GAL_VT_SOUND);
        c.bus.write32(GAL_ENGINE, GAL_FACTORY);
        c.bus
            .write32(GAL_ENGINE + 0x14, if seed % 3 == 0 { 0 } else { GAL_SOUND });
        c.bus.write32(GAL_FACTORY + 4, GAL_VT_FACTORY);
        c.bus.write32(THIS + ENGINE, GAL_ENGINE);
        c.bus.write32(GAL_INPUT + VTABLE, GAL_VT_INPUT);
        c.bus.write32(global(GAL_GP_ASSETS), GAL_ASSETS);
        c.bus.write32(GAL_ASSETS + 0x7c, GAL_MGR);
        c.bus.write32(global(GAL_GP_RENDER), GAL_RENDER);
        c.bus.write32(GAL_RENDER + GAL_RENDER_VTABLE, GAL_VT_RENDER);
        c.bus.write32(GAL_IFACE + 0xc, GAL_VT_IFACE);
    }

    // ---- part 3 001cf238 ----
    //@callees: 001d0238 001cff10 0039e510
    //@fn 001cf238 gal_fx_update
    // The single path: three calls on `this` (the last one's `v0` is the result); the incoming
    // a1..a3 are random whole registers the typed side does not forward (CheckRewardsReady reads
    // only a0); seeds with `seed % 4 == 3` unwind one of the calls.
    fn gal_fx_update(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, sel(seed, 2, &[0, 1, 0x1_0000_0000, u64::MAX]));
    }
    boundary_test!(gal_update_boundary, 0x001c_f238, gal_update_a, 32, result);

    // ---- part 3 001cfd18 ----
    //@callees:
    //@fn 001cfd18 gal_fx_on_child_event
    // Events 0x15, 0x16, a few others (including values equal to 0x15/0x16 only in the low
    // word: the old body compares whole registers); the child's kind is 7 or not and its `+0x6c`
    // zero or not; the base flags have bit 3 set or clear; the current item is a fixture widget.
    // Every third seed is forced down the long path (event 0x16, kind 7, nonzero `+0x6c`: the
    // slot-0xf0 call with a page/column/index product that wraps for some seeds); the others pick
    // freely and return a constant (7, 0x16, the cleared flags word or the loaded zero).
    fn gal_fx_on_child_event(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        gal_world(c, seed);
        let full = seed % 3 == 0;
        let child = obj(seed / 3);
        let kind = if full {
            7
        } else {
            sel(seed, 3, &[7u32, 7, 0, 1, 8, 0x8000_0007])
        };
        c.bus.write32(child + 0x0c, kind);
        let extra = if full {
            sel(seed, 4, &[1u32, 5, 0x8000_0000])
        } else {
            sel(seed, 4, &[0u32, 1, 5, 0x8000_0000])
        };
        c.bus.write32(child + 0x6c, extra);
        c.bus.write32(
            THIS + GAL_BASE_FLAGS,
            sel(
                seed,
                5,
                &[0u32, 8, 0xffff_ffff, 0x7fff_fff7, 0x8000_0008, 0x10],
            ),
        );
        c.bus
            .write32(THIS + GAL_COLS, sel(seed, 6, &[8u32, 8, 1, 0, 0xffff_fff8]));
        c.bus
            .write32(THIS + GAL_PAGE, sel(seed, 7, &[0u32, 1, 3, 0xffff_ffff]));
        let item = GAL_ITEMS + 0x40 * (seed % 4);
        c.bus.write32(THIS + GAL_CURRENT, item);
        c.bus.write32(
            item + GAL_WIDGET_INDEX,
            sel(seed, 8, &[0u32, 5, 31, 0xffff_fff0]),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, wide(child, seed, 6));
        let event = if full {
            0x16
        } else {
            sel(
                seed,
                9,
                &[
                    0x15u64,
                    0x16,
                    0x16,
                    0x15,
                    0x14,
                    0x1_0000_0015,
                    0x1_0000_0016,
                    0,
                    u64::MAX,
                ],
            )
        };
        set_arg(c, 2, event);
    }
    boundary_test!(
        gal_on_child_event_boundary,
        0x001c_fd18,
        gal_on_child_event_a,
        96,
        result
    );

    // ---- part 3 001cfdd0 ----
    //@callees: 004165a8
    //@fn 001cfdd0 gal_fx_find_texture
    //@answer 001cfdd0 gal_ans_find_texture
    //@mutate 001cfdd0 gal_mut_find_texture
    // The texture count is zero, negative (also with only the sign bit set), one to five; the
    // comparison answers nonzero (also `0x1_0000_0000`: nonzero only in the high word), or zero
    // (found: the handle of that entry is returned), so the loop ends at a hit or after the
    // last entry (-1). Every third comparison the callee changes the count (the loop bound is
    // read again after each call). Unwind seeds stop the loop early.
    fn gal_fx_find_texture(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        c.bus.write32(
            THIS + GAL_TEX_COUNT,
            sel(seed, 3, &[0u32, 1, 2, 3, 5, 5, 0xffff_ffff, 0x8000_0000]),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, wide(obj(2), seed, 4));
    }
    fn gal_ans_find_texture(_c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        (target == GAL_STRCMP).then(|| pick(h, &[1, 0x1_0000_0000, u64::MAX, 7, 0, 0]))
    }
    fn gal_mut_find_texture(c: &mut Cpu, h: u64) {
        c.bus.write32(
            THIS + GAL_TEX_COUNT,
            [0u32, 1, 4, 6, 0xffff_ffff][(h >> 8) as usize % 5],
        );
    }
    boundary_test!(
        gal_find_texture_boundary,
        0x001c_fdd0,
        gal_find_texture_a,
        96,
        result
    );

    // ---- part 3 001cfe60 ----
    //@callees: 0019da10
    //@fn 001cfe60 gal_fx_request_shape
    //@answer 001cfe60 gal_ans_request_shape
    //@mutate 001cfe60 gal_mut_request_shape
    //@taken 001cfe60 gal_taken_request_shape
    // The slot-0xc8 answer is zero (flags path: bit 3 set, bit 2 cleared) or nonzero (the
    // second slot call and the shape request with its `t0`/`t1` lanes journaled); the flags
    // word is random-ish with every bit 2/3 combination; the callees change the flags word and
    // the asset manager pointer behind the caller (the manager is read once, before the first
    // slot call, the flags after the request); seed%4==3 unwinds one of the calls.
    fn gal_fx_request_shape(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        gal_world(c, seed);
        c.bus.write32(
            THIS + GAL_FLAGS,
            sel(seed, 3, &[0u32, 4, 8, 12, 0xffff_ffff, 0x8000_0001, 3]),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn gal_ans_request_shape(_c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        if target == gal_slot_target(0xc8) {
            Some(pick(h, &[0, 0, 1, 0x1_0000_0000, 5, u64::MAX]))
        } else if target == GAL_SHAPE_REQUEST {
            Some(pick(
                h,
                &[0, 3, 0x1_0000_0003, u64::MAX, 0xffff_ffff_ffff_fffe],
            ))
        } else {
            None
        }
    }
    fn gal_mut_request_shape(c: &mut Cpu, h: u64) {
        match (h >> 56) % 3 {
            0 => c.bus.write32(THIS + GAL_FLAGS, (h >> 8) as u32),
            1 => c.bus.write32(GAL_ASSETS + 0x7c, GAL_MGR + 0x100),
            _ => {}
        }
    }
    fn gal_taken_request_shape(target: u32) -> usize {
        if target == GAL_SHAPE_REQUEST { 2 } else { 0 }
    }
    boundary_test!(
        gal_request_shape_boundary,
        0x001c_fe60,
        gal_request_shape_a,
        64,
        result
    );

    // ---- part 3 001cff10 ----
    //@callees: 0019e238 0019e2b0 001cfff8 0019dc20
    //@fn 001cff10 gal_fx_poll_shape
    //@answer 001cff10 gal_ans_poll_shape
    //@mutate 001cff10 gal_mut_poll_shape
    // Flags bit 3 set (return 1), or clear with the shape not ready (return 0), or ready: the
    // data is registered, released, flags become `(flags & ~4) | 8`, and bit 1 decides whether
    // the first cell becomes current and the two slots (0x140, then 0x108 with a1 = 0) run.
    // The callees change the character, the handle, the flags, the first cell and the state's
    // vtable pointer behind the caller (each is read again before use); seed%4==3 unwinds.
    fn gal_fx_poll_shape(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        gal_world(c, seed);
        c.bus.write32(
            THIS + GAL_FLAGS,
            sel(
                seed,
                3,
                &[0u32, 2, 6, 4, 8, 10, 0xffff_fffe, 0x8000_0000, 0],
            ),
        );
        c.bus.write32(
            THIS + GAL_CELLS,
            sel(seed, 4, &[GAL_ITEMS, GAL_ITEMS + 0x40, 0]),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn gal_ans_poll_shape(_c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        match target {
            GAL_SHAPE_READY => Some(pick(h, &[0, 1, 1, 0x1_0000_0000, 5])),
            GAL_SHAPE_DATA => Some(pick(h, &[0, 0x1000, 0xffff_ffff_ffff_fff0])),
            _ => None,
        }
    }
    fn gal_mut_poll_shape(c: &mut Cpu, h: u64) {
        match (h >> 56) % 6 {
            0 => c.bus.write32(THIS + GAL_FLAGS, (h >> 8) as u32),
            1 => c.bus.write32(THIS + GAL_CHARACTER, (h >> 12) as u32),
            2 => c.bus.write32(THIS + GAL_SHAPE, (h >> 12) as u32),
            3 => c.bus.write32(THIS + VTABLE, GAL_VT_STATE2),
            4 => c.bus.write32(THIS + GAL_CELLS, GAL_ITEMS + 0x80),
            _ => {}
        }
    }
    boundary_test!(
        gal_poll_shape_boundary,
        0x001c_ff10,
        gal_poll_shape_a,
        96,
        result
    );

    // ---- part 3 001cfff8 ----
    //@callees: 003b3d00
    //@fn 001cfff8 gal_fx_register_textures
    //@answer 001cfff8 gal_ans_register_textures
    //@mutate 001cfff8 gal_mut_register_textures
    //@taken 001cfff8 gal_taken_register_textures
    // No data (`v0` is left alone), a data block whose count is zero, negative or one to four
    // (the count is stored at +0x78, every entry gets the name call, the NUL byte, and the
    // render slot 0x170 with `t0 = 1`, `t1 = -1` journaled; the handle is stored in the entry);
    // the callees change the stored count so the loop bound is read again; the data pointer
    // sometimes has noncanonical upper words. Seed%4==3 unwinds one of the calls.
    fn gal_fx_register_textures(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        gal_world(c, seed);
        c.bus.write32(
            GAL_DATA + 8,
            sel(seed, 3, &[0u32, 1, 2, 3, 4, 4, 0xffff_ffff, 0x8000_0000]),
        );
        for i in 0..4 {
            c.bus.write32(
                GAL_DATA + 0x14 + 8 * i,
                sel(seed, 10 + i, &[0u32, 0x40, 0xffff_ffc0, 0x7fff_ffff, 0x100]),
            );
        }
        set_arg(c, 0, wide(THIS, seed, 1));
        let data = if seed % 7 == 0 {
            0
        } else {
            wide(GAL_DATA, seed, 2)
        };
        set_arg(c, 1, data);
    }
    fn gal_ans_register_textures(
        _c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        (target == gal_slot_target(0x170))
            .then(|| pick(h, &[u64::MAX, 0, 5, 0x1_0000_0005, 0xffff_ffff_0000_0007]))
    }
    fn gal_mut_register_textures(c: &mut Cpu, h: u64) {
        if (h >> 56) % 3 == 0 {
            c.bus.write32(
                THIS + GAL_TEX_COUNT,
                [0u32, 1, 2, 5, 0xffff_ffff][(h >> 8) as usize % 5],
            );
        }
    }
    fn gal_taken_register_textures(target: u32) -> usize {
        if target == gal_slot_target(0x170) {
            2
        } else {
            0
        }
    }
    boundary_test!(
        gal_register_textures_boundary,
        0x001c_fff8,
        gal_register_textures_a,
        96,
        result
    );

    // ---- part 3 001d00c0 ----
    //@callees: 0019dc20
    //@fn 001d00c0 gal_fx_release_textures
    //@mutate 001d00c0 gal_mut_release_textures
    // The texture count is zero, negative or one to four; each entry's handle is negative (no
    // render call), zero, positive or has only the sign bit set; the render slot 0x190 is called
    // for the non-negative ones. The shape handle (+0x8ec) is negative (nothing released) or
    // not (the shape manager is asked, handle becomes -1). Callees change the count, the render
    // context pointer (`gp - 0x854`, read again each entry), the shape handle and the flags.
    fn gal_fx_release_textures(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        gal_world(c, seed);
        c.bus.write32(
            THIS + GAL_TEX_COUNT,
            sel(seed, 3, &[0u32, 1, 2, 3, 4, 4, 0xffff_ffff, 0x8000_0000]),
        );
        for i in 0..4 {
            c.bus.write32(
                THIS + GAL_TEXTURES + GAL_TEX_STRIDE * i + GAL_TEX_HANDLE,
                sel(seed, 10 + i, &[0xffff_ffffu32, 0, 5, 0x8000_0000, 7]),
            );
        }
        c.bus.write32(
            THIS + GAL_SHAPE,
            sel(seed, 4, &[0xffff_ffffu32, 0xffff_fffe, 0, 3, 0x7fff_ffff]),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn gal_mut_release_textures(c: &mut Cpu, h: u64) {
        match (h >> 56) % 5 {
            0 => c.bus.write32(
                THIS + GAL_TEX_COUNT,
                [0u32, 1, 3, 0xffff_ffff][(h >> 8) as usize % 4],
            ),
            1 => c.bus.write32(global(GAL_GP_RENDER), GAL_RENDER2),
            2 => c.bus.write32(THIS + GAL_SHAPE, (h >> 12) as u32),
            3 => c.bus.write32(THIS + GAL_FLAGS, (h >> 12) as u32),
            _ => {}
        }
    }
    boundary_test!(
        gal_release_textures_boundary,
        0x001d_00c0,
        gal_release_textures_a,
        96,
        result
    );

    // ---- part 3 001d0180 ----
    //@callees: 0014dc80 0014dd58 00156a38 00156a10
    //@fn 001d0180 gal_fx_init_pages
    //@answer 001d0180 gal_ans_init_pages
    //@mutate 001d0180 gal_mut_init_pages
    // The layout check answers zero (flags bit 0 set, bit 1 cleared, reset call, `v0` = its
    // result) or nonzero (also nonzero only in the high word): bit 1 set, bit 0 cleared, slot
    // 0xe0, then the page count; the slot call writes the reward count (+0x68, as the real
    // slots do) so a count read before the slot call would differ; the columns include zero (the
    // trap-free `div` result), one, negative and the `i32::MIN / -1` overflow pair. The flags word
    // is read after the layout check (a callee changes it first).
    fn gal_fx_init_pages(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        gal_world(c, seed);
        c.bus.write32(
            THIS + GAL_FLAGS,
            sel(seed, 3, &[0u32, 1, 2, 3, 8, 0xffff_ffff, 0x8000_0002]),
        );
        c.bus.write32(
            THIS + GAL_COLS,
            sel(seed, 4, &[8u32, 8, 4, 1, 0, 0xffff_fffd, 0xffff_ffff, 3]),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn gal_ans_init_pages(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        match target {
            GAL_LAYOUT_READY => Some(pick(h, &[0, 1, 1, 0x1_0000_0000, 7])),
            t if t == gal_slot_target(0xe0) => {
                c.bus.write32(
                    THIS + GAL_COUNT,
                    [
                        0u32,
                        1,
                        31,
                        32,
                        33,
                        100,
                        0x7fff_ffff,
                        0x8000_0002,
                        0xffff_fff9,
                    ][(h >> 9) as usize % 9],
                );
                None
            }
            _ => None,
        }
    }
    fn gal_mut_init_pages(c: &mut Cpu, h: u64) {
        match (h >> 56) % 3 {
            0 => c.bus.write32(THIS + GAL_FLAGS, (h >> 8) as u32),
            1 => c.bus.write32(
                THIS + GAL_COLS,
                [8u32, 0, 0xffff_ffff, 5][(h >> 8) as usize % 4],
            ),
            _ => {}
        }
    }
    boundary_test!(
        gal_init_pages_boundary,
        0x001d_0180,
        gal_init_pages_a,
        96,
        result
    );

    // ---- part 3 001cf168 ----
    //@callees: (none: the world-position core is folded on the old side)
    //@fn 001cf168 gal_fx_on_activate
    //@answer 001cf168 gal_ans_on_activate
    //@mutate 001cf168 gal_mut_on_activate
    // The first cell and the selection bar are widgets or null (no position call / only the
    // first position / both: the difference of the callee-written floats, edge patterns
    // included, lands at +0x70/+0x74); the flags have bit 3 and bit 1 in every combination
    // (return 0 unless both); the current cell is set or null (then it becomes the first cell);
    // the position callee also changes the flags and the slot-0x140 callee swaps the state's
    // vtable pointer (the second slot call reads the table again). Unwind seeds stop anywhere.
    fn gal_fx_on_activate(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        gal_world(c, seed);
        // The cell and the bar are real position objects for the real
        // `UIObject_GetWorldPosition` (folded on the old side, the owned core on the typed one).
        plant_positions(c, GAL_POSITIONS, 0x100, 4, seed, &GAL_FLOATS_POOL);
        let position = |k: u32| GAL_POSITIONS + 0x100 * k;
        c.bus.write32(
            THIS + GAL_CELLS,
            sel(seed, 3, &[position(0), position(1), 0, position(0)]),
        );
        c.bus.write32(
            THIS + GAL_W_BAR,
            sel(seed, 4, &[position(2), 0, position(3)]),
        );
        c.bus.write32(
            THIS + GAL_FLAGS,
            sel(seed, 5, &[0u32, 2, 8, 10, 10, 0xa, 0xffff_ffff, 6]),
        );
        c.bus.write32(
            THIS + GAL_CURRENT,
            sel(seed, 6, &[0u32, position(1), position(0)]),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn gal_ans_on_activate(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        if target == gal_slot_target(0x140) && (h >> 30) & 1 == 1 {
            c.bus.write32(THIS + VTABLE, GAL_VT_STATE2);
        }
        None
    }
    fn gal_mut_on_activate(c: &mut Cpu, h: u64) {
        match (h >> 56) % 3 {
            0 => c.bus.write32(THIS + GAL_FLAGS, (h >> 8) as u32),
            1 => c.bus.write32(THIS + GAL_CURRENT, 0),
            _ => {}
        }
    }
    boundary_test!(
        gal_on_activate_boundary,
        0x001c_f168,
        gal_on_activate_a,
        96,
        result
    );

    // ---- part 3 001cf0b0 ----
    //@callees: 00317670 00397cc0 0039c870 001d0180 001cfe60
    //@fn 001cf0b0 gal_fx_init
    //@answer 001cf0b0 gal_ans_init
    //@mutate 001cf0b0 gal_mut_init
    // The engine word (`+0x10`) is read before the hash call; the screen answer is zero (no
    // start call) or an object; the whole 180-entry texture table (names NUL, handles -1) and the
    // count are checked by the RAM diff; the flags have bit 3 set (return 1) or clear (the
    // request's result); callees change the engine word and the flags between the calls (the
    // flags are read after `InitPages`). Unwind seeds stop anywhere.
    fn gal_fx_init(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        gal_world(c, seed);
        c.bus.write32(
            THIS + GAL_FLAGS,
            sel(seed, 3, &[0u32, 8, 4, 0xc, 3, 0xffff_ffff, 0x8000_0000]),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn gal_ans_init(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        if target == STR_HASH && (h >> 33) & 1 == 1 {
            // The engine word was read before this call: the new value must not be used.
            c.bus.write32(THIS + ENGINE, obj((h >> 8) as u32));
        }
        (target == CREATE_SCREEN).then(|| pick(h, &[0, 0, sx(obj(1)), sx(obj(2)), 0x1_0000_0000]))
    }
    fn gal_mut_init(c: &mut Cpu, h: u64) {
        match (h >> 56) % 3 {
            0 => c.bus.write32(THIS + ENGINE, obj((h >> 8) as u32)),
            1 => c.bus.write32(THIS + GAL_FLAGS, (h >> 8) as u32),
            _ => {}
        }
    }
    boundary_test!(gal_init_boundary, 0x001c_f0b0, gal_init_a, 64, result);

    // ---- part 3 001ceea0 ----
    //@callees: 0039e2a0 001a1cd0 0014dc80 0014dd58 00147488 0014a130 00146d98 00150928
    //@fn 001ceea0 gal_fx_ctor
    //@answer 001ceea0 gal_ans_ctor
    //@mutate 001ceea0 gal_mut_ctor
    // The slot argument (a2) is a byte of every sign and noncanonical upper words; `a3` is zero
    // (class -1, no profile/record calls), nonzero in the low word, nonzero only in the high
    // word, or all ones (then the class comes from the record answer: 0x11..0x15, the values
    // around them, a word equal only in the low half, ...); the player interface (answer to
    // GetInterface(1)) is a fixture object whose vtable slot 0x10 runs; the callees change the
    // slot byte and the character word (both read again before use); seeds with `seed%4==3`
    // unwind one of the first twelve calls. The whole zeroed state, both 32-word tables and the
    // stored constants are compared by the RAM diff.
    fn gal_fx_ctor(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        gal_world(c, seed);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, wide(obj(3), seed, 5));
        set_arg(
            c,
            2,
            sel(
                seed,
                6,
                &[
                    0u64,
                    1,
                    2,
                    3,
                    0x7f,
                    0x80,
                    0xff,
                    0x1_0000_0102,
                    u64::MAX,
                    0xffff_ffff_ffff_ff85,
                ],
            ),
        );
        set_arg(
            c,
            3,
            sel(seed, 7, &[0u64, 1, 0x1_0000_0000, u64::MAX, 3, 5]),
        );
        set_arg(c, 4, wide(obj(4), seed, 8));
    }
    fn gal_ans_ctor(_c: &mut Cpu, target: u32, h: u64, regs: [u64; 6]) -> Option<u64> {
        match target {
            BE_GET_INTERFACE if regs[1] == 1 => Some(sx(GAL_IFACE)),
            GAL_PAD_MASK_FN => Some(pick(h, &[0, 1, 0xff, 0x1_0000_0003, 0x80])),
            GAL_CHAR_BY_SLOT => Some(pick(h, &[0, 1, 2, 5, 0x1_0000_0001, u64::MAX])),
            GAL_PROFILE_BY_SLOT => Some(pick(h, &[0, 1, 3, u64::MAX])),
            GAL_RECORD_FIELD => Some(pick(
                h,
                &[
                    0x11,
                    0x12,
                    0x13,
                    0x14,
                    0x15,
                    0x10,
                    0x16,
                    0,
                    0x1_0000_0013,
                    0xffff_ffff_ffff_ffef,
                    0x8000_0011,
                    0x1_0000_0015,
                ],
            )),
            GAL_MONEY_FN => Some(pick(h, &[0, 100, 0x1_0000_0001, 0x7fff_ffff, u64::MAX])),
            _ => None,
        }
    }
    fn gal_mut_ctor(c: &mut Cpu, h: u64) {
        match (h >> 56) % 3 {
            0 => c.bus.write8(THIS + GAL_SLOT, (h >> 8) as u8),
            1 => c.bus.write32(THIS + GAL_CHARACTER, (h >> 12) as u32),
            _ => {}
        }
    }
    boundary_test!(gal_ctor_boundary, 0x001c_eea0, gal_ctor_a, 96, result);

    // ---- part 3 001cf270 ----
    //@callees: 00317670 0039c778 0039c870 0039f400
    //@fn 001cf270 gal_fx_handle_input
    //@answer 001cf270 gal_ans_handle_input
    //@mutate 001cf270 gal_mut_handle_input
    // One input query answers nonzero per seed (cancel, select, column -/+, row -/+, page -/+, or
    // none: seed % 10; also nonzero only in the high word) so every branch of the handler runs:
    // the cancel path hides the cell widgets (some null) and asks the front-end module (a
    // fixture object with a vtable at +4) for the next state; select covers an empty list, owned
    // and unowned rewards, kind 8, a negative rider class, a class mismatch, too little money and
    // a purchase (the record answers are tied to the state's class and money); the movement
    // paths cover wrap-around of columns/rows/pages, a zero page size (the trap-free `div`), no
    // change (sound 4), and the post-move 0x88/0x90 queries (sound 1 or 2). The sound player is
    // the engine's or the default one; callees change the geometry, the page, the count, the
    // class, the money, the current cell, the state's vtable and the input's vtable behind the
    // caller (everything is read again where the old body reads it again).
    fn gal_fx_handle_input(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        gal_world(c, seed);
        for k in 0..32u32 {
            let item = GAL_ITEMS + 0x40 * k;
            c.bus.write32(item + VTABLE, GAL_VT_WIDGET);
            c.bus.write32(
                item + GAL_WIDGET_INDEX,
                sel(seed, 20 + k, &[k, k, 0u32, 1, 7, 8, 31, 0xffff_ffff]),
            );
            let cell = if digit(seed, 60 + k, 5) == 0 { 0 } else { item };
            c.bus.write32(THIS + GAL_CELLS + 4 * k, cell);
        }
        let current = if seed % 6 == 0 {
            0
        } else {
            GAL_ITEMS + 0x40 * (seed % 32)
        };
        c.bus.write32(THIS + GAL_CURRENT, current);
        c.bus.write32(
            THIS + GAL_ROWS,
            sel(seed, 3, &[4u32, 4, 4, 2, 1, 0, 0xffff_ffff]),
        );
        c.bus
            .write32(THIS + GAL_COLS, sel(seed, 4, &[8u32, 8, 8, 4, 1, 3, 0]));
        c.bus
            .write32(THIS + GAL_PAGES, sel(seed, 5, &[0u32, 1, 2, 3, 4, 8]));
        c.bus.write32(
            THIS + GAL_PAGE,
            sel(seed, 6, &[0u32, 0, 1, 2, 3, 7, 0xffff_ffff]),
        );
        c.bus.write32(
            THIS + GAL_COUNT,
            sel(seed, 7, &[0u32, 1, 9, 31, 32, 33, 100, 100, 0xffff_ffff]),
        );
        c.bus.write32(
            THIS + GAL_CLASS,
            sel(seed, 8, &[0xffff_ffffu32, 1, 2, 3, 1, 0x7fff_ffff]),
        );
        c.bus.write32(
            THIS + GAL_MONEY,
            sel(seed, 9, &[0u32, 10, 100, 0x7fff_ffff, 0xffff_fffb]),
        );
        c.bus
            .write32(THIS + GAL_KIND, sel(seed, 10, &[3u32, 4, 8, 8, 0, 7]));
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, wide(GAL_INPUT, seed, 2));
    }
    fn gal_ans_handle_input(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        let seed = c.bus.read32(SEED) ^ 0x001c_f270;
        let scenario = seed % 10;
        // The input queries (byte offsets in the input's table) and the scenario's choice.
        const QUERIES: [u32; 8] = [0x30, 0x28, 0x98, 0xa0, 0x88, 0x90, 0xd8, 0xc8];
        for (k, offset) in QUERIES.iter().enumerate() {
            if target == gal_slot_target(*offset) {
                // 0x28 doubles as the front-end module's state factory slot: a state pointer
                // after a cancel.
                let on = scenario as usize == k || (k == 1 && scenario == 0);
                return Some(if on {
                    pick(
                        h,
                        &[1, 0x1_0000_0000, 7, u64::MAX, sx(obj((h >> 40) as u32))],
                    )
                } else {
                    0
                });
            }
        }
        if target == gal_slot_target(0x130) {
            return Some(pick(h, &[0, 0, 1, 0x1_0000_0000]));
        }
        let class = c.bus.read32(THIS + GAL_CLASS);
        let money = c.bus.read32(THIS + GAL_MONEY);
        if target == gal_slot_target(0x110) {
            return Some(pick(h, &[0, 3, 0x1_0000_0003, u64::MAX]));
        }
        if target == gal_slot_target(0x120) {
            // The record's class: the state's own (equal) or another one.
            return Some(if (h >> 20) % 3 == 0 {
                pick(h, &[1, 2, 0x1_0000_0000, sx(class.wrapping_add(1))])
            } else {
                sx(class)
            });
        }
        if target == gal_slot_target(0x118) {
            return Some(sx(
                money.wrapping_add([0u32, 1, 0xffff_ffff, 100][(h >> 24) as usize % 4])
            ));
        }
        None
    }
    fn gal_mut_handle_input(c: &mut Cpu, h: u64) {
        let v = (h >> 8) as u32;
        match (h >> 56) % 11 {
            0 => c
                .bus
                .write32(THIS + GAL_COLS, [8u32, 4, 1, 0][v as usize % 4]),
            1 => c.bus.write32(THIS + GAL_PAGE, v % 5),
            2 => c
                .bus
                .write32(THIS + GAL_COUNT, [0u32, 9, 33, 100][v as usize % 4]),
            3 => c
                .bus
                .write32(THIS + GAL_CLASS, [0xffff_ffffu32, 1, 2][v as usize % 3]),
            4 => c.bus.write32(THIS + GAL_MONEY, v % 200),
            5 => c
                .bus
                .write32(THIS + GAL_CURRENT, GAL_ITEMS + 0x40 * (v % 32)),
            6 => c.bus.write32(THIS + VTABLE, GAL_VT_STATE2),
            7 => c.bus.write32(GAL_INPUT + VTABLE, GAL_VT_INPUT2),
            8 => c.bus.write32(THIS + GAL_ROWS, [4u32, 2, 1][v as usize % 3]),
            9 => c.bus.write32(THIS + GAL_PAGES, v % 6),
            _ => {}
        }
    }
    boundary_test!(
        gal_handle_input_boundary,
        0x001c_f270,
        gal_handle_input_a,
        2400,
        result
    );

    // ---- part 3 001cf820 ----
    //@callees: 00317670 003a0c50 003a1000 00398380 00417828
    //@fn 001cf820 gal_fx_widget_created
    //@answer 001cf820 gal_ans_widget_created
    //@mutate 001cf820 gal_mut_widget_created
    // `seed % 18` picks the widget: one of the fifteen named widgets (its name hash is the fake
    // `StrHash` of that name, so the chain of earlier names mismatches), a cell widget
    // (`ic_<row>_<col>`), a frame widget (`bg_<row>_<col>`) or none. The reward kind is 3..8 or
    // outside (the icon/title/colon branches return their out-of-range constants 0x460000 /
    // 0x460000 / 8); the geometry covers zero and negative row counts, zero columns and the full
    // 4x8 page; the counters are small, negative and large; callees change the rows, columns,
    // kind and the state's vtable behind the caller. `%d` goes through a scratch buffer.
    fn gal_fx_widget_created(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        gal_world(c, seed);
        let rows = sel(seed, 3, &[4u32, 4, 4, 3, 1, 0, 0xffff_ffff, 2]);
        let cols = sel(seed, 4, &[8u32, 8, 4, 1, 0, 2, 8]);
        c.bus.write32(THIS + GAL_ROWS, rows);
        c.bus.write32(THIS + GAL_COLS, cols);
        c.bus.write32(
            THIS + GAL_KIND,
            sel(
                seed,
                5,
                &[3u32, 4, 5, 6, 7, 8, 8, 0, 9, 2, 0xffff_ffff, 0x7fff_ffff],
            ),
        );
        c.bus.write32(
            THIS + GAL_COUNT,
            sel(seed, 6, &[0u32, 5, 31, 0xffff_ffff, 1_234_567]),
        );
        c.bus.write32(
            THIS + GAL_COUNT_2,
            sel(seed, 7, &[0u32, 7, 99, 0x8000_0000, 42]),
        );
        let widget = GAL_WIDGET;
        c.bus.write32(widget + VTABLE, GAL_VT_WIDGET);
        let scenario = seed % 18;
        let row = digit(seed, 8, (rows as i32).clamp(1, 4) as usize) as u32;
        let col = digit(seed, 9, (cols as i32).clamp(1, 8) as usize) as u32;
        let hash = match scenario {
            0..=14 => hash_of(GAL_WIDGET_NAMES[scenario as usize]) as u32,
            15 => hash_of(c.bus.read32(GAL_CELL_NAMES + 0x20 * row + 4 * col)) as u32,
            16 => hash_of(c.bus.read32(GAL_FRAME_NAMES + 0x20 * row + 4 * col)) as u32,
            _ => 0x1357_9bdf ^ seed,
        };
        c.bus.write32(widget + GAL_WIDGET_HASH, hash);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, wide(widget, seed, 2));
    }
    fn gal_ans_widget_created(_c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        (target == GAL_FIND_TEXTURE).then(|| pick(h, &[0, 5, u64::MAX, 0x1_0000_0005, 0x7000]))
    }
    fn gal_mut_widget_created(c: &mut Cpu, h: u64) {
        let v = (h >> 8) as usize;
        match (h >> 56) % 5 {
            0 => c.bus.write32(THIS + GAL_ROWS, [0u32, 1, 2, 4][v % 4]),
            1 => c.bus.write32(THIS + GAL_COLS, [0u32, 1, 3, 8][v % 4]),
            2 => c.bus.write32(THIS + GAL_KIND, [3u32, 5, 8, 9][v % 4]),
            3 => c.bus.write32(THIS + VTABLE, GAL_VT_STATE2),
            _ => {}
        }
    }
    boundary_test!(
        gal_on_widget_created_boundary,
        0x001c_f820,
        gal_on_widget_created_a,
        180,
        result
    );

    // ---- part 4 common ----
    // ---- reward gallery fixtures (part 4) -------------------------------------------------------
    // The private area (`PART`): the state's vtable and the widget vtables (made with
    // `make_vtable`: every slot's target is a `FAKE_BASE` stand-in the `miss` hook answers, the
    // target of the slot at byte offset `o` is `galb_slot(o)`), sixteen widget objects, the
    // objects the screen lookups chain through and strings.
    const GALB_VT_STATE: u32 = PART;
    const GALB_VT_WIDGET: u32 = PART + 0x200;
    const GALB_VT_WIDGET2: u32 = PART + 0x300;
    const GALB_VT_TEXTS: u32 = PART + 0x400;
    const GALB_SCREEN_OBJ: u32 = PART + 0x500;
    const GALB_CHAIN_A: u32 = PART + 0x600;
    const GALB_CHAIN_B: u32 = PART + 0x640;
    const GALB_TEXTS_OBJ: u32 = PART + 0x680;
    const GALB_STRINGS: u32 = PART + 0x700;
    const GALB_WIDGETS: u32 = PART + 0x1000;

    /// The stand-in target of the virtual slot at byte offset `offset` of any fixture table.
    const fn galb_slot(offset: u32) -> u32 {
        FAKE_BASE + 0x10 * (offset / 8)
    }

    /// Widget `k` of sixteen (0x100 bytes each).
    fn galb_widget(k: u32) -> u32 {
        GALB_WIDGETS + 0x100 * (k % 16)
    }

    /// The reward table of the state: record pointers (and the one before the table) to the
    /// random objects, each object's name pointer (`+8`) into the string area.
    fn galb_entries(c: &mut Cpu) {
        for k in 0..16u32 {
            c.bus.write32(obj(k) + 8, GALB_STRINGS + 8 * k);
            c.bus.write32(THIS + GALB_TABLE + 4 * k, obj(k));
        }
        c.bus.write32(THIS + GALB_TABLE_BASE, obj(15));
    }

    /// The state's vtable (slot deltas vary), the widget vtables and the sixteen widgets (each
    /// with a vtable at `+8`, the second table on odd widgets).
    fn galb_world(c: &mut Cpu) {
        make_vtable(c, GALB_VT_STATE, 64, &[0, 8, -8, 0x10]);
        make_vtable(c, GALB_VT_WIDGET, 16, &[0, 0, 8, -4]);
        make_vtable(c, GALB_VT_WIDGET2, 16, &[4, 0, -8, 0]);
        for k in 0..16u32 {
            let table = if k % 2 == 0 {
                GALB_VT_WIDGET
            } else {
                GALB_VT_WIDGET2
            };
            c.bus.write32(galb_widget(k) + VTABLE, table);
        }
        c.bus.write32(THIS + VTABLE, GALB_VT_STATE);
    }

    // ---- part 4 001d14c8 ----
    //@fn 001d14c8 galb_fx_icon_path
    // The constant path: the single path of a function that reads nothing.
    fn galb_fx_icon_path(_c: &mut Cpu, _seed: u32, _rng: &mut Rng) {}
    leaf_test!(
        galb_icon_path_boundary,
        0x001d_14c8,
        galb_icon_path_a,
        32,
        result
    );

    // ---- part 4 001d15c0 ----
    //@fn 001d15c0 galb_fx_ca_clear_item_flags
    // The single path (the item counter, the record base and the 100 record pointers cleared
    // in the random state object; `v0` the end of the walk); `this` is canonical or carries
    // noncanonical upper words.
    fn galb_fx_ca_clear_item_flags(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    leaf_test!(
        galb_ca_clear_item_flags_boundary,
        0x001d_15c0,
        galb_ca_clear_item_flags_a,
        32,
        result
    );

    // ---- part 4 001d14d8 ----
    //@callees: 001cfdd0
    //@fn 001d14d8 galb_fx_ca_v26
    // The single path (strncpy, then FindTextureByName): the slot index is small (records 0..3,
    // 7), has only its low word in range (`0x1_0000_0002`, `0x4000_0003`: `slot << 2` wraps), or
    // is all ones (the record pointer in front of the table); every record is a random object
    // whose name pointer leads into the string area; seeds with `seed % 4 == 3` unwind one of
    // the two calls.
    fn galb_fx_ca_v26(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_entries(c);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(
            c,
            1,
            sel(
                seed,
                2,
                &[0u64, 1, 2, 3, 7, 0x1_0000_0002, 0x4000_0003, u64::MAX],
            ),
        );
    }
    boundary_test!(galb_ca_v26_boundary, 0x001d_14d8, galb_ca_v26_a, 48, result);

    // ---- part 4 001d1460 ----
    //@callees: 001ceea0
    //@fn 001d1460 galb_fx_ca_ctor
    //@taken 001d1460 galb_taken_ca_ctor
    // The single path: the base constructor gets the incoming `a1`/`a3` (random whole
    // registers) and the sign-extended low byte of `a2` (bytes below and above 0x80, a value
    // with garbage above the low byte, all ones) plus `t0 = 5` (journaled); the cleared record
    // base, vtable and 100 pointers land in the random state object; seeds with `seed % 4 == 3`
    // unwind the base constructor (nothing else is stored).
    fn galb_fx_ca_ctor(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, wide(obj(3), seed, 4));
        set_arg(
            c,
            2,
            sel(
                seed,
                3,
                &[
                    0u64,
                    1,
                    0x7f,
                    0x80,
                    0xff,
                    0x1_2345_67fe,
                    0xdead_beef_ffff_ff80,
                    u64::MAX,
                ],
            ),
        );
        set_arg(c, 3, sel(seed, 5, &[0u64, 3, 0x1_0000_0000, u64::MAX]));
    }
    fn galb_taken_ca_ctor(target: u32) -> usize {
        (target == GALB_GALLERY_CTOR) as usize
    }
    boundary_test!(
        galb_ca_ctor_boundary,
        0x001d_1460,
        galb_ca_ctor_a,
        48,
        result
    );

    // ---- part 4 001d1528 ----
    //@callees: 0014dc80 0014dd58 001572f0 0015a478
    //@fn 001d1528 galb_fx_ca_init_buttons
    //@answer 001d1528 galb_answer_ca_init_buttons
    // Branches: the reward count answers zero, negative (also negative only as a whole
    // register: `0xffff_ffff_0000_0003`) or 1..12, so the loop runs not at all (`v0` = the file
    // pointer, the record base `file + 0x1c` is stored anyway) or that many rounds (the
    // counter is reset first, each slot gets `base + 16 * i`, `v0` the last slot); the rewards
    // file is a random object so the record base is a random word; seeds with
    // `seed % 4 == 3` unwind one of the up to four calls.
    fn galb_fx_ca_init_buttons(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn galb_answer_ca_init_buttons(
        _c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        (target == GALB_REWARD_COUNT)
            .then(|| pick(h, &[0, 1, 2, 3, 7, 12, u64::MAX, 0xffff_ffff_0000_0003, 5]))
    }
    boundary_test!(
        galb_ca_init_buttons_boundary,
        0x001d_1528,
        galb_ca_init_buttons_a,
        64,
        result
    );

    // ---- part 4 001d05f0 ----
    //@callees: 0014dc80 0014dd58 00157468
    //@fn 001d05f0 galb_fx_is_item_owned
    //@taken 001d05f0 galb_taken_is_item_owned
    // The single path: the item (a whole register, also with garbage above the low word) goes
    // to the fifth lane (`t0`, journaled) next to the pad byte (signed), the sub category and
    // the category read from the random state object; the answer is the callee's `v0`; seeds
    // with `seed % 4 == 3` unwind one of the three calls.
    fn galb_fx_is_item_owned(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(
            c,
            1,
            sel(seed, 2, &[0u64, 1, 5, 0x1_0000_0003, u64::MAX, 0x8000_0000]),
        );
    }
    fn galb_taken_is_item_owned(target: u32) -> usize {
        (target == GALB_IS_OWNED) as usize
    }
    boundary_test!(
        galb_is_item_owned_boundary,
        0x001d_05f0,
        galb_is_item_owned_a,
        48,
        result
    );

    // ---- part 4 001d0e78 ----
    //@callees: 00198af0 003a0c50
    //@fn 001d0e78 galb_fx_update_cash_text
    // Branches: the cash text widget is missing on every third seed (`v0` = 0, no call) or a
    // fixture widget (FormatCash(cash), then SetString(widget, text) with the widget read again);
    // the cash is a random word; seeds with `seed % 4 == 3` unwind one of the two calls.
    fn galb_fx_update_cash_text(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        let widget = if seed % 3 == 0 { 0 } else { galb_widget(seed) };
        c.bus.write32(THIS + GALB_CASH_TEXT, widget);
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        galb_update_cash_text_boundary,
        0x001d_0e78,
        galb_update_cash_text_a,
        48,
        result
    );

    // ---- part 4 001d0eb8 ----
    //@callees: 00417828 003a0c50
    //@fn 001d0eb8 galb_fx_update_count_text
    // Branches: the four combinations of the two counter texts (`+0x918`, `+0x914`) existing
    // or not (seed % 4 == 1: only the first is missing, == 2: only the second, else both
    // exist, the unwind seeds among them); each existing one makes the sprintf (buffer, "%d",
    // the counter) and SetString calls (the buffer is a stack pointer, journaled as equal);
    // `v0` is 0 when the second text is missing, else the last SetString's answer.
    fn galb_fx_update_count_text(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        let second = if seed % 4 == 1 { 0 } else { galb_widget(seed) };
        let first = if seed % 4 == 2 {
            0
        } else {
            galb_widget(seed + 5)
        };
        c.bus.write32(THIS + GALB_COUNT2_TEXT, second);
        c.bus.write32(THIS + GALB_COUNT_TEXT, first);
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        galb_update_count_text_boundary,
        0x001d_0eb8,
        galb_update_count_text_a,
        64,
        result
    );

    // ---- part 4 001d10a8 ----
    //@callees:
    //@fn 001d10a8 galb_fx_update_scroll_arrows
    //@taken 001d10a8 galb_taken_scroll_arrows
    // Branches: each arrow widget missing or present (the up arrow is missing on every fifth
    // seed, the down arrow on every seventh with `seed % 7 == 1`); the up arrow shows for a
    // positive scroll (also with only the sign bit set or negative: not shown), the down arrow
    // when the 32-bit sum scroll + rows is below the row total (the sum wraps for scroll =
    // 0x7fff_ffff, rows = 2); both calls are virtual (slot 0x48), the second one carries its
    // table, row total and widget in `a2`, `a3`, `t0` (the fake journals `t0` of the slot-0x48
    // target: the first call's `t0` is the caller's untouched register on both sides); seeds
    // with `seed % 4 == 3` unwind one of the calls.
    fn galb_fx_update_scroll_arrows(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        let up = if seed % 5 == 0 {
            0
        } else {
            galb_widget(seed + 1)
        };
        let down = if seed % 7 == 1 {
            0
        } else {
            galb_widget(seed + 2)
        };
        c.bus.write32(THIS + GALB_UP, up);
        c.bus.write32(THIS + GALB_DOWN, down);
        c.bus.write32(
            THIS + GALB_SCROLL,
            sel(
                seed,
                3,
                &[0u32, 1, 2, 5, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff],
            ),
        );
        c.bus.write32(
            THIS + GALB_ROWS,
            sel(seed, 4, &[1u32, 2, 3, 4, 0, 0xffff_fffe]),
        );
        c.bus.write32(
            THIS + GALB_PAGES,
            sel(
                seed,
                5,
                &[0u32, 1, 3, 5, 8, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff],
            ),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn galb_taken_scroll_arrows(target: u32) -> usize {
        (target == galb_slot(SET_VISIBLE)) as usize
    }
    boundary_test!(
        galb_update_scroll_arrows_boundary,
        0x001d_10a8,
        galb_update_scroll_arrows_a,
        96,
        result
    );

    // ---- part 4 001d0d30 ----
    //@callees: 003a0c50 00198af0
    //@fn 001d0d30 galb_fx_update_item_info
    //@answer 001d0d30 galb_answer_update_item_info
    //@mutate 001d0d30 galb_mutate_update_item_info
    // Branches: no current cell (every third seed: the name and description texts get the empty
    // string, each only when it exists: `v0` is the last SetString's answer, or the caller's `v0`
    // with neither text); a current cell (item index from `scroll * cols + the cell's index`
    // with a wrapping 32-bit product: scroll and cols from small values and 0x10000): the name
    // text missing or present (slot 0x128 then SetString), the description text missing (`v0` =
    // 0), or present with the price (slot 0x118) non-positive (also negative only as a whole
    // register, and positive only in the high word: `0x1_0000_0000`), then owned (slot 0x130,
    // also nonzero only in the high word) or not (FormatCash, SetString); every third callee
    // answer the text widgets change behind the caller (re-read after each call); seeds with
    // `seed % 4 == 3` unwind one of the calls.
    fn galb_fx_update_item_info(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        let current = if seed % 3 == 0 {
            0
        } else {
            galb_widget(seed + 1)
        };
        c.bus.write32(THIS + GALB_CURRENT, current);
        let name = if seed % 5 == 1 {
            0
        } else {
            galb_widget(seed + 2)
        };
        let description = if seed % 7 == 2 {
            0
        } else {
            galb_widget(seed + 3)
        };
        c.bus.write32(THIS + GALB_NAME_TEXT, name);
        c.bus.write32(THIS + GALB_DESC_TEXT, description);
        c.bus.write32(
            THIS + GALB_SCROLL,
            sel(seed, 3, &[0u32, 1, 2, 0xffff_ffff, 0x1_0000]),
        );
        c.bus
            .write32(THIS + GALB_COLS, sel(seed, 4, &[1u32, 4, 8, 0x1_0000]));
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn galb_answer_update_item_info(
        _c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        if target == galb_slot(GALB_V_PRICE) {
            return Some(pick(
                h,
                &[
                    0,
                    1,
                    250,
                    u64::MAX,
                    0xffff_ffff_8000_0000,
                    0x1_0000_0000,
                    0x7fff_ffff,
                ],
            ));
        }
        if target == galb_slot(GALB_V_OWNED) {
            return Some(pick(h, &[0, 0, 1, 0x1_0000_0000]));
        }
        None
    }
    fn galb_mutate_update_item_info(c: &mut Cpu, h: u64) {
        match (h >> 8) % 4 {
            0 => c.bus.write32(THIS + GALB_NAME_TEXT, 0),
            1 => c.bus.write32(THIS + GALB_DESC_TEXT, 0),
            2 => c
                .bus
                .write32(THIS + GALB_NAME_TEXT, galb_widget((h >> 12) as u32)),
            _ => c
                .bus
                .write32(THIS + GALB_DESC_TEXT, galb_widget((h >> 16) as u32)),
        }
    }
    boundary_test!(
        galb_update_item_info_boundary,
        0x001d_0d30,
        galb_update_item_info_a,
        128,
        result
    );

    // ---- part 4 001d0f30 ----
    //@callees: (none: the world-position core is folded on the old side)
    //@fn 001d0f30 galb_fx_update_selection
    //@answer 001d0f30 galb_answer_update_selection
    //@mutate 001d0f30 galb_mutate_update_selection
    // Branches: the bar missing (every sixth seed) or present; the current cell missing (every
    // fifth) or present: bar without a cell hides it; bar with a cell reads the two world
    // positions (the callee writes x, y, z floats at its `a1`: ordinary numbers, zeros, an
    // infinity pattern, a denormal and the largest float, so the PS2 add rules show) and stores
    // `(A.x + off.x, A.y + off.y, B.z)` in the bar, then shows it; a cell: the owned query
    // (zero, nonzero, nonzero only in the high word), the reward answer (negative, zero,
    // positive, positive only in the high word, negative only in the high word), the texture
    // answer; then the cell's slot 0x58 call. After the second position call the bar and the
    // current cell are replaced by other widgets (re-read after calls); seeds with
    // `seed % 4 == 3` unwind one of the calls.
    const GALB_FLOATS: [u32; 8] = [
        0x3fc0_0000,
        0xc010_0000,
        0x42c8_0000,
        0,
        0x8000_0000,
        0x7f80_0000,
        0x0040_0000,
        0x7f7f_ffff,
    ];
    fn galb_fx_update_selection(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        // The widgets are position objects for the real `UIObject_GetWorldPosition` (folded on
        // the old side, the owned core on the typed one).
        plant_positions(c, GALB_WIDGETS, 0x100, 16, seed, &GALB_FLOATS);
        let bar = if seed % 6 == 1 {
            0
        } else {
            galb_widget(seed + 4)
        };
        let current = if seed % 5 == 2 {
            0
        } else {
            galb_widget(seed + 7)
        };
        c.bus.write32(THIS + GALB_BAR, bar);
        c.bus.write32(THIS + GALB_CURRENT, current);
        c.bus
            .write32(THIS + GALB_OFFSET_X, sel(seed, 3, &GALB_FLOATS));
        c.bus
            .write32(THIS + GALB_OFFSET_Y, sel(seed, 4, &GALB_FLOATS));
        c.bus.write32(
            THIS + GALB_SCROLL,
            sel(seed, 5, &[0u32, 1, 2, 0xffff_ffff, 0x1_0000]),
        );
        c.bus
            .write32(THIS + GALB_COLS, sel(seed, 6, &[1u32, 4, 8, 0x1_0000]));
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn galb_answer_update_selection(
        _c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        if target == galb_slot(GALB_V_OWNED) {
            return Some(pick(h, &[0, 1, 1, 0x1_0000_0000]));
        }
        if target == galb_slot(GALB_V_REWARD) {
            return Some(pick(
                h,
                &[
                    u64::MAX,
                    0,
                    5,
                    0x1_0000_0000,
                    0xffff_ffff_0000_0000,
                    0x8000_0000,
                ],
            ));
        }
        None
    }
    fn galb_mutate_update_selection(c: &mut Cpu, h: u64) {
        if (h >> 9) & 1 == 0 {
            c.bus
                .write32(THIS + GALB_CURRENT, galb_widget((h >> 12) as u32));
        } else {
            c.bus
                .write32(THIS + GALB_BAR, galb_widget((h >> 16) as u32));
        }
    }
    boundary_test!(
        galb_update_selection_boundary,
        0x001d_0f30,
        galb_update_selection_a,
        128,
        result
    );

    // ---- part 4 001d0b00 ----
    //@callees:
    //@fn 001d0b00 galb_fx_refresh_page
    //@answer 001d0b00 galb_answer_refresh_page
    // Branches: the visible row count (`+0x58`) is not positive (zero, negative, only the sign
    // bit set: no row refresh) or 1..5; the row slot's callee changes the count behind the
    // caller (0, 1, 2, 3, 5: the loop bound is read again after every call); then the five
    // fixed slot calls; seeds with `seed % 4 == 3` unwind one of the calls.
    fn galb_fx_refresh_page(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        c.bus.write32(
            THIS + GALB_ROWS,
            sel(seed, 3, &[1u32, 2, 3, 4, 0, 0xffff_ffff, 0x8000_0000, 5]),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn galb_answer_refresh_page(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        if target == galb_slot(GALB_V_ROW) && (h >> 11) & 1 == 0 {
            c.bus.write32(
                THIS + GALB_ROWS,
                [0u32, 1, 2, 3, 5][((h >> 20) % 5) as usize],
            );
        }
        None
    }
    boundary_test!(
        galb_refresh_page_boundary,
        0x001d_0b00,
        galb_refresh_page_a,
        64,
        result
    );

    // ---- part 4 001d0bc8 ----
    //@callees: 00317670 0039d860 003a0e90 002c26d0 003a0c50
    //@fn 001d0bc8 galb_fx_update_page_text
    //@answer 001d0bc8 galb_answer_update_page_text
    // Branches: the page text widget missing (`seed % 6 == 0`: `v0` = 0, no call); the text
    // provider missing (`seed % 5 == 1`: the widget gets the empty string) or present with its
    // method table's slot-0x20 delta varying; the provider's answer zero (empty string) or a
    // format; then `rows` zero (the machine's division by zero), negative or 1..8, totals and
    // scrolls including sums that wrap in 32 bits: the page count and the current page go to the
    // format call in `a2`/`a3`, the text buffer is a stack pointer (journaled as equal); the two
    // shoulder widgets are found (a fixture widget) or not (zero) and shown for two or more
    // pages (also pages below 2 and, with a zero `rows`, the division results of the machine);
    // seeds with `seed % 4 == 3` unwind one of the calls.
    fn galb_fx_update_page_text(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        let widget = if seed % 6 == 0 {
            0
        } else {
            galb_widget(seed + 6)
        };
        c.bus.write32(THIS + GALB_PAGE_TEXT, widget);
        c.bus.write32(THIS + SCREEN, GALB_SCREEN_OBJ);
        c.bus
            .write32(GALB_SCREEN_OBJ + GALB_SCREEN_STEP, GALB_CHAIN_A);
        c.bus.write32(GALB_CHAIN_A + GALB_STEP_NEXT, GALB_CHAIN_B);
        let texts = if seed % 5 == 1 { 0 } else { GALB_TEXTS_OBJ };
        c.bus.write32(GALB_CHAIN_B + GALB_STEP_NEXT, texts);
        c.bus
            .write32(GALB_TEXTS_OBJ + GALB_TEXTS_TABLE, GALB_VT_TEXTS);
        make_vtable(
            c,
            GALB_VT_TEXTS,
            8,
            &[[0i16, 4, -4, 8, -8][(seed % 5) as usize]],
        );
        c.bus.write32(
            THIS + GALB_ROWS,
            sel(seed, 3, &[1u32, 2, 3, 4, 0, 0xffff_ffff, 8]),
        );
        c.bus.write32(
            THIS + GALB_PAGES,
            sel(seed, 4, &[0u32, 1, 5, 9, 0x7fff_ffff, 0xffff_fff0]),
        );
        c.bus.write32(
            THIS + GALB_SCROLL,
            sel(seed, 5, &[0u32, 1, 2, 4, 0xffff_ffff, 0x7fff_ffff]),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn galb_answer_update_page_text(
        _c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        if target == galb_slot(GALB_TEXTS_GET) {
            return ((h >> 30) & 3 == 0).then_some(0);
        }
        if target == FIND_OBJECT {
            return Some(if (h >> 35) & 3 == 0 {
                0
            } else {
                sx(galb_widget((h >> 8) as u32))
            });
        }
        None
    }
    boundary_test!(
        galb_update_page_text_boundary,
        0x001d_0bc8,
        galb_update_page_text_a,
        160,
        result
    );

    // ---- part 4 001d0238 ----
    //@callees: 0014dc80 0014dd58 00156a38
    //@fn 001d0238 galb_fx_check_rewards_ready
    //@answer 001d0238 galb_answer_check_rewards_ready
    // Branches: the flags word has bit 1 set (`v0` = 1, nothing else); the file is not ready
    // (the readiness answer zero: `v0` = 0); ready (also nonzero only in the high word): flags
    // bit 0 cleared and bit 1 set, the state's slot 0xe0 (callee changes the count, the column
    // count and the flags behind the caller: bit 3 toggles; they are read again after the
    // call), the page count `(count + cols - 1) / cols` (zero columns divide as the machine
    // does) stored, then either returned (bit 3 clear) or the first cell becomes current and
    // the two refresh calls (slots 0x140, 0x108 with `a1` = 0) follow; seeds with
    // `seed % 4 == 3` unwind one of the calls.
    fn galb_fx_check_rewards_ready(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        c.bus.write32(
            THIS + GALB_FLAGS,
            sel(seed, 3, &[0u32, 8, 1, 9, 2, 0xa, 0x8000_0000, 0xffff_fff5]),
        );
        c.bus.write32(
            THIS + GALB_COLS,
            sel(seed, 4, &[1u32, 2, 3, 4, 0, 0xffff_ffff, 8]),
        );
        c.bus.write32(
            THIS + GALB_COUNT,
            sel(seed, 5, &[0u32, 1, 5, 9, 0x7fff_ffff, 0xffff_fff0]),
        );
        c.bus.write32(THIS + GALB_CELLS, galb_widget(seed + 2));
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn galb_answer_check_rewards_ready(
        c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        if target == GALB_REWARDS_READY {
            return Some(pick(h, &[0, 1, 1, 0x1_0000_0000, 7]));
        }
        if target == galb_slot(GALB_V_LOAD) {
            c.bus.write32(
                THIS + GALB_COUNT,
                [0u32, 1, 4, 9, 0x7fff_ffff][((h >> 9) % 5) as usize],
            );
            c.bus.write32(
                THIS + GALB_COLS,
                [1u32, 2, 4, 0, 3][((h >> 21) % 5) as usize],
            );
            let flags = c.bus.read32(THIS + GALB_FLAGS);
            c.bus
                .write32(THIS + GALB_FLAGS, flags ^ (8 * ((h >> 33) & 1) as u32));
        }
        None
    }
    boundary_test!(
        galb_check_rewards_ready_boundary,
        0x001d_0238,
        galb_check_rewards_ready_a,
        128,
        result
    );

    // ---- part 4 001d0320 ----
    //@callees: 0014dc80 0014dd58 00157f20 00150928
    //@fn 001d0320 galb_fx_purchase_item
    //@taken 001d0320 galb_taken_purchase_item
    // The single path: the purchase call carries the pad byte (signed), sub category, category,
    // the item (a whole register with garbage above the low word) in `t0` and the constant 1 in
    // `t1` (both journaled); the cash answer (a pointer word here) is stored at `+0x54`, then the
    // four refresh slots, the second one with `a1` = the item; seeds with `seed % 4 == 3` unwind
    // one of the up to eight calls.
    fn galb_fx_purchase_item(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(
            c,
            1,
            sel(seed, 2, &[0u64, 1, 5, 0x1_0000_0003, u64::MAX, 0x8000_0000]),
        );
    }
    fn galb_taken_purchase_item(target: u32) -> usize {
        if target == GALB_PURCHASE { 2 } else { 0 }
    }
    boundary_test!(
        galb_purchase_item_boundary,
        0x001d_0320,
        galb_purchase_item_a,
        64,
        result
    );

    // ---- part 4 001d03f8 ----
    //@callees: 00317d70 001d1aa0 001d20d8 001d22f0 001d2598 0039f290
    //@fn 001d03f8 galb_fx_view_item
    //@answer 001d03f8 galb_answer_view_item
    // Branches: the category (`+0x4c`, a signed word) below 3 (`v0` = 1, nothing opened), 3, 4,
    // 5, 7 (preview reward state: allocation of 0x78 bytes, constructor, SetItem with the
    // category read again), 6 (video player: 0x280 bytes, constructor, SetMovie with the item's
    // `+4` word), above 7 (`v0` = 7) and negative only by the sign bit; the constructor answers
    // zero (no push, `v0` = the setup call's answer) or a state (pushed on `engine + 0x18`); the
    // preview constructor changes the category behind the caller (re-read); the incoming
    // `a1..a3` (whole registers) go unchanged to the slot-0x110 call; seeds with
    // `seed % 4 == 3` unwind one of the calls.
    fn galb_fx_view_item(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        c.bus.write32(
            THIS + GALB_KIND,
            sel(
                seed,
                3,
                &[
                    0u32,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    0xffff_fff0,
                    0x8000_0000,
                    0x7fff_ffff,
                    6,
                    7,
                    3,
                ],
            ),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, sel(seed, 4, &[0u64, 5, 0x1_0000_0003, u64::MAX]));
        set_arg(c, 2, sel(seed, 5, &[0u64, 9, 0x1_0000_0000, u64::MAX]));
        set_arg(c, 3, sel(seed, 6, &[0u64, 1, 0x1_0000_0001, u64::MAX]));
    }
    fn galb_answer_view_item(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        if target == GALB_PREVIEW_CTOR || target == GALB_VIDEO_CTOR {
            if target == GALB_PREVIEW_CTOR {
                c.bus
                    .write32(THIS + GALB_KIND, [3u32, 4, 5, 7][((h >> 9) % 4) as usize]);
            }
            return ((h >> 31) & 3 == 0).then_some(0);
        }
        None
    }
    boundary_test!(
        galb_view_item_boundary,
        0x001d_03f8,
        galb_view_item_a,
        128,
        result
    );

    // ---- part 4 001d0510 ----
    //@callees: 00317d70 001caba8 001caa18 0039f290
    //@fn 001d0510 galb_fx_open_buy_popup
    //@taken 001d0510 galb_taken_open_buy_popup
    // The single path: slot 0x110 gets the incoming `a1..a3` unchanged, the popup is allocated
    // (0x70 bytes) and constructed with `(memory, engine, this, pad)`, the parameter setter gets
    // `(popup + 0x48, kind, name, price, cash)` (the cash in `t0`, journaled) with the kind and
    // cash read after the two slot calls (random words of the state object), the popup is
    // pushed; seeds with `seed % 4 == 3` unwind one of the up to seven calls.
    fn galb_fx_open_buy_popup(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, sel(seed, 4, &[0u64, 5, 0x1_0000_0003, u64::MAX]));
        set_arg(c, 2, sel(seed, 5, &[0u64, 9, 0x1_0000_0000, u64::MAX]));
        set_arg(c, 3, sel(seed, 6, &[0u64, 1, 0x1_0000_0001, u64::MAX]));
    }
    fn galb_taken_open_buy_popup(target: u32) -> usize {
        (target == GALB_BUY_POPUP_PARAMS) as usize
    }
    boundary_test!(
        galb_open_buy_popup_boundary,
        0x001d_0510,
        galb_open_buy_popup_a,
        64,
        result
    );

    // ---- part 4 001d0648 ----
    //@callees: 00317670 003a1000
    //@fn 001d0648 galb_fx_update_help_text
    //@answer 001d0648 galb_answer_update_help_text
    // Branches: no help text widget (`seed % 6 == 0`: nothing, `v0` untouched); the item answer
    // zero (return, `v0` = 0) or an object; the category 8 (cheats) or other (including a value
    // equal to 8 only in the low word is impossible for a loaded word, so 7 and `0x8000_0008`);
    // owned (zero, nonzero, nonzero only in the high word): the cheat/view keys; a negative
    // state with category 8 (the item's own string `item + 8`); a remembered group (negative or
    // 0..3) against the state (equal, 1, 2, other, also equal only in the low word): the price
    // (slot 0x118) against the cash (whole-register signed compare) gives "buy item" or "save
    // cash"; the owned query's callee replaces the help widget, group and cash behind the caller
    // (re-read); seeds with `seed % 4 == 3` unwind one of the calls.
    fn galb_fx_update_help_text(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        let help = if seed % 6 == 0 {
            0
        } else {
            galb_widget(seed + 1)
        };
        c.bus.write32(THIS + GALB_HELP, help);
        c.bus.write32(
            THIS + GALB_KIND,
            sel(seed, 3, &[8u32, 8, 8, 7, 0, 0x8000_0008, 3]),
        );
        c.bus.write32(
            THIS + GALB_SELECTED,
            sel(seed, 4, &[0xffff_ffffu32, 0, 1, 2, 3]),
        );
        c.bus.write32(
            THIS + GALB_CASH,
            sel(seed, 5, &[0u32, 5, 100, 0xffff_fff0, 0x7fff_ffff]),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, sel(seed, 2, &[0u64, 1, 5, 0x1_0000_0003, u64::MAX]));
    }
    fn galb_answer_update_help_text(
        c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        if target == galb_slot(GALB_V_ITEM) {
            return ((h >> 33) & 7 == 0).then_some(0);
        }
        if target == galb_slot(GALB_V_STATE) {
            return Some(pick(
                h,
                &[u64::MAX, 0, 1, 2, 3, 0x1_0000_0001, 0xffff_ffff_0000_0000],
            ));
        }
        if target == galb_slot(GALB_V_PRICE) {
            return Some(pick(h, &[0, 5, 100, u64::MAX, 0x1_0000_0000]));
        }
        if target == galb_slot(GALB_V_OWNED) {
            if (h >> 12) & 1 == 0 {
                c.bus
                    .write32(THIS + GALB_HELP, galb_widget((h >> 16) as u32));
                c.bus.write32(
                    THIS + GALB_SELECTED,
                    [0xffff_ffffu32, 0, 1, 2, 3][((h >> 24) % 5) as usize],
                );
                c.bus.write32(
                    THIS + GALB_CASH,
                    [0u32, 5, 100, 0xffff_fff0][((h >> 28) % 4) as usize],
                );
            }
            return Some(pick(h, &[0, 0, 1, 0x1_0000_0000]));
        }
        None
    }
    boundary_test!(
        galb_update_help_text_boundary,
        0x001d_0648,
        galb_update_help_text_a,
        192,
        result
    );

    // ---- part 4 001d0890 ----
    //@callees: 00317670 00398380
    //@fn 001d0890 galb_fx_refresh_row_icons
    //@answer 001d0890 galb_answer_refresh_row_icons
    // Branches: no columns (not positive: `v0` = `scroll + row`, a 32-bit sum, nothing else) or
    // 1..8 columns (also read again after every cell: the cell's slot-0x58 call rewrites the
    // count); per cell the reward index `(scroll + row) * cols + column` is below the reward
    // count (cell and frame shown) or not (both hidden); shown: owned (zero, nonzero, nonzero
    // only in the high word) with the reward answer (negative, zero, positive, positive or
    // negative only in the high word) or the texture answer (zero, a handle, nonzero only in the
    // high word); not owned: no remembered group (negative), or one (slot 0x120's answer equal
    // or not, also equal only in the low word; the state callee rewrites the group, which is read
    // again), choosing the "dollar sign" or "questmark" texture; the `row` argument is also given
    // with garbage above the low word; seeds with `seed % 4 == 3` unwind one of the calls.
    fn galb_fx_refresh_row_icons(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        galb_world(c);
        for r in 0..4u32 {
            for col in 0..8u32 {
                let slot = THIS + GALB_CELLS + 32 * r + 4 * col;
                c.bus.write32(slot, galb_widget(8 * r + col));
                c.bus
                    .write32(slot + GALB_FRAME_DELTA, galb_widget(8 * r + col + 5));
            }
        }
        c.bus.write32(
            THIS + GALB_COLS,
            sel(seed, 3, &[1u32, 2, 3, 8, 0, 0xffff_ffff, 4]),
        );
        c.bus
            .write32(THIS + GALB_SCROLL, sel(seed, 4, &[0u32, 1, 2, 3]));
        c.bus.write32(
            THIS + GALB_COUNT,
            sel(seed, 5, &[0u32, 3, 8, 20, 32, 0xffff_ffff, 0x7fff_ffff]),
        );
        c.bus.write32(
            THIS + GALB_SELECTED,
            sel(seed, 6, &[0xffff_ffffu32, 0, 1, 2, 3]),
        );
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(
            c,
            1,
            sel(seed, 2, &[0u64, 1, 2, 3, 0x1_0000_0001, 0x4_0000_0002]),
        );
    }
    fn galb_answer_refresh_row_icons(
        c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        if target == galb_slot(GALB_V_OWNED) {
            return Some(pick(h, &[0, 1, 1, 0x1_0000_0000]));
        }
        if target == galb_slot(GALB_V_REWARD) {
            return Some(pick(
                h,
                &[
                    u64::MAX,
                    0,
                    7,
                    0x1_0000_0000,
                    0xffff_ffff_0000_0000,
                    0x8000_0000,
                ],
            ));
        }
        if target == galb_slot(GALB_V_TEXTURE) {
            return Some(pick(h, &[0, 5, 0x1_0000_0000, 0x0154_8000]));
        }
        if target == galb_slot(GALB_V_STATE) {
            if (h >> 14) & 1 == 0 {
                c.bus.write32(
                    THIS + GALB_SELECTED,
                    [0xffff_ffffu32, 0, 1, 2, 3][((h >> 24) % 5) as usize],
                );
            }
            return Some(pick(h, &[0, 1, 2, 3, 0x1_0000_0001, u64::MAX]));
        }
        if target == galb_slot(GALB_V_CELL_ICON) && (h >> 13) & 1 == 0 {
            c.bus.write32(
                THIS + GALB_COLS,
                [1u32, 2, 3, 8, 5][((h >> 20) % 5) as usize],
            );
        }
        None
    }
    boundary_test!(
        galb_refresh_row_icons_boundary,
        0x001d_0890,
        galb_refresh_row_icons_a,
        192,
        result
    );

    // ---- part 5 002212c0 ----
    //@fn 002212c0 map_fx_v13
    // The empty method: nothing is touched, `v0` stays as the caller left it.
    fn map_fx_v13(_c: &mut Cpu, _seed: u32, _rng: &mut Rng) {}
    leaf_test!(map_v13_boundary, 0x0022_12c0, map_v13_a, 48, result);

    // ---- part 5 00221298 ----
    //@callees: 0039e390
    //@fn 00221298 map_fx_dtor
    // One path: the overlay vtable store at +8 (the state object is random, so the store shows),
    // then the base destructor with the incoming lanes (delete flag `a1` from zero, one, three, a
    // wide value, all ones; a2/a3 random); noncanonical this on some seeds; seed % 4 == 3
    // unwinds the base destructor.
    fn map_fx_dtor(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, sel(seed, 2, &[0, 1, 3, 0x1_0000_0001, u64::MAX]));
    }
    boundary_test!(map_dtor_boundary, 0x0022_1298, map_dtor_a, 32, result);

    // ---- part 5 00208518 ----
    //@callees: 002009d0
    //@fn 00208518 map_fx_on_widget_created
    // One path: a forward to the embedded component (this + 0x9c) with the random incoming
    // a1..a3 (a dropped lane shows); noncanonical this; seed % 4 == 3 unwinds the callee.
    fn map_fx_on_widget_created(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        map_on_widget_created_boundary,
        0x0020_8518,
        map_on_widget_created_a,
        32,
        result
    );

    // ---- part 5 00208538 ----
    //@callees: 00200a70
    //@fn 00208538 map_fx_transition_in
    // One path: a forward to the embedded component with the random incoming a1..a3 (the
    // component's own a1 is the "entering" flag); seed % 4 == 3 unwinds the callee.
    fn map_fx_transition_in(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        map_transition_in_boundary,
        0x0020_8538,
        map_transition_in_a,
        32,
        result
    );

    // ---- part 5 00208658 ----
    //@callees: 00202770
    //@fn 00208658 map_fx_post_input
    // One path: a forward to the embedded component with the random incoming a1..a3; seed % 4
    // == 3 unwinds the callee.
    fn map_fx_post_input(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        map_post_input_boundary,
        0x0020_8658,
        map_post_input_a,
        32,
        result
    );

    // ---- part 5 00208638 ----
    //@callees: 00202768
    //@fn 00208638 map_fx_handle_input
    // One path: a forward to the embedded component with the random incoming a1..a3; seed % 4
    // == 3 unwinds the callee.
    fn map_fx_handle_input(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        map_handle_input_boundary,
        0x0020_8638,
        map_handle_input_a,
        32,
        result
    );

    // ---- part 5 00208610 ----
    //@callees: 00202738
    //@fn 00208610 map_fx_on_widget_notify
    //@answer 00208610 map_answer_on_widget_notify
    // Branches: the component answers zero (v0 = 0), a value nonzero only in its upper word
    // (0x1_0000_0000: nonzero as a whole register, so 0x101), a small value or all ones (0x101);
    // the event lane a2 is forwarded whole; seed % 4 == 3 unwinds the callee.
    fn map_fx_on_widget_notify(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 2, sel(seed, 2, &[6, 8, 9, 5, 0x1_0000_0006, u64::MAX]));
    }
    fn map_answer_on_widget_notify(
        _c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        (target == MAP_ES_ON_WIDGET_NOTIFY)
            .then(|| pick(h, &[0, 0, 0x1_0000_0000, 1, 0x100, 0x101, u64::MAX]))
    }
    boundary_test!(
        map_on_widget_notify_boundary,
        0x0020_8610,
        map_on_widget_notify_a,
        48,
        result
    );

    // ---- part 5 00208678 ----
    //@callees: 0020e900 00202828
    //@fn 00208678 map_fx_update
    // One path: the overlay update with the incoming lanes, then the embedded component's
    // update; seed % 4 == 3 unwinds one of the two calls (seeds 3 and 7 reach both).
    fn map_fx_update(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(map_update_boundary, 0x0020_8678, map_update_a, 32, result);

    // ---- part 5 00208558 ----
    //@callees: 0039e4c0 00200ac0
    //@fn 00208558 map_fx_on_activate
    // One path: the base OnActivate with the incoming lanes, then the embedded component's;
    // seed % 4 == 3 unwinds one of the two calls.
    fn map_fx_on_activate(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        map_on_activate_boundary,
        0x0020_8558,
        map_on_activate_a,
        32,
        result
    );

    // ---- part 5 00208588 ----
    //@callees: 00200af0 0020a430
    //@fn 00208588 map_fx_shutdown
    // One path: the embedded component's shutdown with the incoming lanes, then the overlay
    // state's shutdown on `this`; seed % 4 == 3 unwinds one of the two calls.
    fn map_fx_shutdown(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    boundary_test!(
        map_shutdown_boundary,
        0x0020_8588,
        map_shutdown_a,
        32,
        result
    );

    // ---- part 5 002085b8 ----
    //@callees: 002018a8 0039f190
    //@fn 002085b8 map_fx_on_widget_action
    //@answer 002085b8 map_answer_on_widget_action
    //@mutate 002085b8 map_mutate_on_widget_action
    // Branches: the component answers exactly 1 (the manager call with engine + 0x18, the flags
    // re-read after it, mask and 0x780, v0 = 0xffffffffffffc0ff) or something else (0, 2, 6, a
    // value equal to 1 only in its low word, all ones: v0 is the answer, nothing else
    // happens); the manager call (the second call) rewrites the flags word behind the caller's
    // back; seed % 4 == 3 unwinds one of the calls.
    fn map_fx_on_widget_action(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn map_answer_on_widget_action(
        _c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        (target == MAP_ES_ON_WIDGET_ACTION)
            .then(|| pick(h, &[1, 1, 1, 0, 2, 6, 0x1_0000_0001, u64::MAX]))
    }
    fn map_mutate_on_widget_action(c: &mut Cpu, h: u64) {
        c.bus.write32(THIS + MAP_STATE_FLAGS, (h >> 12) as u32);
    }
    boundary_test!(
        map_on_widget_action_boundary,
        0x0020_85b8,
        map_on_widget_action_a,
        96,
        result
    );

    // ---- part 5 00208498 ----
    //@callees: 00317670 00397cc0 0039c870 0020a380 00200700
    //@fn 00208498 map_fx_init
    //@answer 00208498 map_answer_init
    // Branches: the screen creation answers zero (no start, +0x40 stored zero), a value nonzero
    // only in its upper word (started, low word 0 stored) or a pointer (started with
    // (screen, 0, 0)); the engine word (+0x10, read before the hash call) is rewritten by the
    // hash call and the screen word (+0x40, read back after the overlay init) by the overlay
    // init, so an early or late read shows; seed % 4 == 3 unwinds one of the calls.
    fn map_fx_init(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn map_answer_init(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        match target {
            STR_HASH => {
                c.bus.write32(THIS + ENGINE, (h >> 8) as u32);
                None
            }
            CREATE_SCREEN => match (h >> 33) % 4 {
                0 => Some(0),
                1 => Some(0x1_0000_0000),
                _ => None,
            },
            MAP_OV_INIT => {
                c.bus.write32(THIS + SCREEN, (h >> 12) as u32);
                None
            }
            _ => None,
        }
    }
    boundary_test!(map_init_boundary, 0x0020_8498, map_init_a, 96, result);

    // ---- part 5 002211c8 ----
    //@callees: 0039e2a0
    //@fn 002211c8 map_fx_ctor
    // One path: the base constructor with (this, 0, a2, a3), the zeroed words, the halfword from
    // the image (written random so the +0x58 store shows), the map vtable; returns this
    // (noncanonical on some seeds); seed % 4 == 3 unwinds the base constructor (no stores).
    fn map_fx_ctor(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        c.bus
            .write16(MAP_HALF_SRC, (fakes::mix(seed as u64 ^ 0x77) as u16) | 1);
    }
    boundary_test!(map_ctor_boundary, 0x0022_11c8, map_ctor_a, 32, result);

    // ---- part 5 00221228 ----
    //@callees: 0039e2a0 002006b8
    //@fn 00221228 map_fx_ctor_2
    // One path: the base constructor with the incoming lanes, the map fields with the overlay id
    // (a2, a random register), the component's constructor with (this + 0x9c, 0x4a0000); returns
    // this; seed % 4 == 3 unwinds one of the two calls.
    fn map_fx_ctor_2(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        c.bus
            .write16(MAP_HALF_SRC, (fakes::mix(seed as u64 ^ 0x99) as u16) | 1);
    }
    boundary_test!(map_ctor_2_boundary, 0x0022_1228, map_ctor_2_a, 32, result);

    // ---- part 5 common ----
    // ---- the preview world (part 5): the application (whose +0x7c the cache hangs off), an
    // engine with a focus object, an item, an input object, eight widgets sharing one method table,
    // four image data objects and the renderer global with its method table. Every pointer the
    // preview functions dereference is valid fixture memory with real tables (slots answered by
    // `miss`).
    const PREV_APP: u32 = PART;
    const PREV_ENGINE: u32 = PART + 0x100;
    const PREV_ITEM_OBJ: u32 = PART + 0x200;
    const PREV_INPUT: u32 = PART + 0x300;
    const PREV_INPUT_TABLE: u32 = PART + 0x400;
    const PREV_FOCUS: u32 = PART + 0x500;
    const PREV_FOCUS_TABLE: u32 = PART + 0x600;
    /// A second engine (its focus object the same) the engine word can be rewritten to.
    const PREV_ENGINE2: u32 = PART + 0x1800;
    /// A second application object the application global can be rewritten to.
    const PREV_APP2: u32 = PART + 0x1900;
    const PREV_WTABLE: u32 = PART + 0x800;
    /// Eight widgets of 0x100 bytes (the last is the widget a creation call gets).
    const PREV_WIDGETS: u32 = PART + 0x1000;
    /// Four image data objects of 0x100 bytes: `+0x14` the header offset (0x40), the header's
    /// halfwords at `+0x40+4` (width) and `+0x40+6` (height).
    const PREV_DATA: u32 = PART + 0x2000;
    const PREV_REND: u32 = PART + 0x3000;
    const PREV_REND_TABLE: u32 = PART + 0x4400;

    fn prev_widget(k: u32) -> u32 {
        PREV_WIDGETS + 0x100 * (k % 8)
    }

    /// Builds the world and points the state object's engine, item and global words into it. The
    /// widget slots of the state (`+0x48..+0x5c`) each hold a widget or zero; the shape index and
    /// the kind are left to the fixture.
    fn prev_world(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        let deltas: [&[i16]; 4] = [&[0], &[4, 0], &[-4, 0, 8], &[8, 4, 0, -4]];
        let d = |k: u32| deltas[digit(seed, k, 4)];
        fill(c, PREV_APP, 0x100, rng);
        fill(c, PREV_ENGINE, 0x100, rng);
        fill(c, PREV_ITEM_OBJ, 0x100, rng);
        c.bus.write32(global(-0x848), PREV_APP);
        c.bus.write32(THIS + ENGINE, PREV_ENGINE);
        c.bus.write32(THIS + PREV_ITEM, PREV_ITEM_OBJ);
        // The widgets share one method table (slot 9, byte 0x48: set visible).
        make_vtable(c, PREV_WTABLE, 32, d(21));
        for k in 0..8 {
            fill(c, prev_widget(k), 0x100, rng);
            c.bus.write32(prev_widget(k) + VTABLE, PREV_WTABLE);
        }
        for slot in 0..6 {
            let widget = if digit(seed, 30 + slot, 4) == 0 {
                0
            } else {
                prev_widget(digit(seed, 40 + slot, 6) as u32)
            };
            c.bus.write32(THIS + PREV_BITMAPS + 4 * slot, widget);
        }
        // The image data objects: the header offset and the two halfwords the shape compares.
        for k in 0..4 {
            let data = PREV_DATA + 0x100 * k;
            fill(c, data, 0x100, rng);
            c.bus.write32(data + 0x14, 0x40);
            let sizes = [4i16, 4, 8, 16, -4, 0x7fff];
            let width = sel(seed, 50 + k, &sizes);
            let height = sel(seed, 60 + k, &sizes);
            c.bus.write16(data + 0x40 + 4, width as u16);
            c.bus.write16(data + 0x40 + 6, height as u16);
        }
        // The renderer global: its method table pointer at +0x10d8 (slots up to 0x190).
        fill(c, PREV_REND + 0x10c0, 0x40, rng);
        c.bus
            .write32(PREV_REND + PREV_RENDERER_TABLE, PREV_REND_TABLE);
        make_vtable(c, PREV_REND_TABLE, 64, d(22));
        c.bus.write32(global(-0x854), PREV_REND);
    }

    // ---- part 5 001d2150 ----
    //@callees: 0019da10
    //@fn 001d2150 prev_fx_request_image
    //@taken 001d2150 prev_taken_request_image
    // One path: the cache (application +0x7c, +0x1a70), the key (+0x64), the image id (random
    // whole register, also in a2) and the constants 9, 1 (t0), 0 (t1) go to the request; the
    // handle is stored at +0x6c and is v0 (default pointer answer); seed % 4 == 3 unwinds the
    // request (no store).
    fn prev_fx_request_image(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        prev_world(c, seed, rng);
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    /// The request takes `t0` and `t1`: journal both.
    fn prev_taken_request_image(target: u32) -> usize {
        if target == PREV_BOLT_REQUEST { 2 } else { 0 }
    }
    boundary_test!(
        prev_request_image_boundary,
        0x001d_2150,
        prev_request_image_a,
        32,
        result
    );

    // ---- part 5 001d1fb0 ----
    //@callees: 001d2198 0039e510
    //@fn 001d1fb0 prev_fx_update
    // Branches: the request handle (+0x6c) negative (-1, 0x80000000: no poll) or not (0, 5,
    // 0x7fffffff: the poll runs first); the base update follows in both; seed % 4 == 3 unwinds
    // one of the calls.
    fn prev_fx_update(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        let handle = sel(
            seed,
            2,
            &[0xffff_ffffu32, 0, 5, 0x7fff_ffff, 0x8000_0000, 0xffff_fffe],
        );
        c.bus.write32(THIS + PREV_REQUEST, handle);
    }
    boundary_test!(prev_update_boundary, 0x001d_1fb0, prev_update_a, 48, result);

    // ---- part 5 001d1f78 ----
    //@fn 001d1f78 prev_fx_on_widget_notify
    // Unsigned compares on the whole register: events below 6, 6, 7, 8, 9, 10 and above, values
    // equal to 6/9 in the low word only (0x1_0000_0006, 0x1_0000_0009: above 10 unsigned) and
    // all ones.
    fn prev_fx_on_widget_notify(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(
            c,
            2,
            sel(
                seed,
                1,
                &[
                    0,
                    5,
                    6,
                    7,
                    8,
                    9,
                    10,
                    11,
                    0x1_0000_0006,
                    0x1_0000_0009,
                    u64::MAX,
                ],
            ),
        );
    }
    leaf_test!(
        prev_on_widget_notify_boundary,
        0x001d_1f78,
        prev_on_widget_notify_a,
        64,
        result
    );

    // ---- part 5 common ----
    /// What a callee may change behind the preview's back: the cache key and request handle, one
    /// of the six widget slots (a widget or zero), the texture handle.
    fn prev_mutate_world(c: &mut Cpu, h: u64) {
        match (h >> 56) % 6 {
            0 => c.bus.write32(THIS + PREV_KEY, (h >> 8) as u32),
            1 => c.bus.write32(THIS + PREV_REQUEST, (h >> 8) as u32),
            2 => {
                let widget = if (h >> 20) & 1 == 0 {
                    0
                } else {
                    prev_widget((h >> 24) as u32)
                };
                c.bus
                    .write32(THIS + PREV_BITMAPS + 4 * ((h >> 12) % 6) as u32, widget);
            }
            3 => c.bus.write32(THIS + PREV_TEXTURE, (h >> 8) as u32),
            _ => {}
        }
    }

    // ---- part 5 001d2198 ----
    //@callees: 0019e238 0019e2b0 0019dc20
    //@fn 001d2198 prev_fx_poll_image_load
    //@answer 001d2198 prev_answer_poll_image_load
    //@mutate 001d2198 prev_mutate_world
    //@taken 001d2198 prev_taken_poll_image_load
    // Branches: the cache answers "not loaded" (zero: v0 = 0, nothing else), a value nonzero only
    // in its upper word (0x1_0000_0000: loaded as a whole register) or a pointer; the data object
    // (canonical or noncanonical whole register) carries random width/height halfwords from
    // {4, 8, 16, -4, 0x7fff}: all three shapes (height < width, width < height, equal); the
    // renderer's texture call gets the header, the scratch buffer and t0/t1 (journaled); the key
    // and the request are re-read for every call (a callee rewrites them: the mutations); the six
    // widget slots hold a widget or zero, so the bitmap-missing, frame-missing and shown tails
    // are all reached; seed % 4 == 3 unwinds one of the calls.
    fn prev_fx_poll_image_load(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        prev_world(c, seed, rng);
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    /// Nonzero: the loaded file has no data.
    const PREV_NO_DATA: u32 = PART + 0x4800;
    fn prev_answer_poll_image_load(
        c: &mut Cpu,
        target: u32,
        h: u64,
        _regs: [u64; 6],
    ) -> Option<u64> {
        match target {
            PREV_BOLT_IS_LOADED => match (h >> 33) % 4 {
                0 => Some(0),
                1 => Some(0x1_0000_0000),
                _ => None,
            },
            PREV_BOLT_GET_DATA if c.bus.read32(PREV_NO_DATA) != 0 => Some(0),
            PREV_BOLT_GET_DATA => {
                let data = PREV_DATA + 0x100 * ((h >> 12) % 4) as u32;
                Some(if (h >> 40) & 3 == 0 {
                    0x1234_5678_0000_0000 | data as u64
                } else {
                    sx(data)
                })
            }
            _ => None,
        }
    }
    /// The renderer's texture method (table slot 0x170, stand-in target) takes `t0` and `t1`.
    fn prev_taken_poll_image_load(target: u32) -> usize {
        if target == FAKE_BASE + 0x10 * (PREV_RENDERER_ADD_TEXTURE / 8) {
            2
        } else {
            0
        }
    }
    boundary_test!(
        prev_poll_image_load_boundary,
        0x001d_2198,
        prev_poll_image_load_a,
        200,
        result
    );

    /// A loaded file without data makes no texture: nothing is called after the question.
    #[test]
    fn a_reward_picture_without_data_is_not_shown() {
        let mut loaded = 0;
        for seed in (0..40).filter(|seed| seed % 4 != 3) {
            let mut c = difftest::fresh();
            setup(&mut c, seed, 0x001d_2198);
            c.bus.write32(PREV_NO_DATA, 1);
            prev_poll_image_load_a(&mut c);
            assert_eq!(c.g[V0][0], 0);
            let calls = fakes::logged_targets(&mut c);
            if calls.contains(&PREV_BOLT_GET_DATA) {
                assert_eq!(calls.last(), Some(&PREV_BOLT_GET_DATA));
                loaded += 1;
            }
        }
        assert!(loaded > 0);
    }

    // ---- part 5 001d1ff0 ----
    //@callees: 00317670 0039c778 0039c870 0039f190
    //@fn 001d1ff0 prev_fx_handle_input
    //@answer 001d1ff0 prev_answer_handle_input
    //@mutate 001d1ff0 prev_mutate_handle_input
    // Branches: the input query (stand-in for table slot 6) answers zero (v0 = 0, nothing else),
    // a value nonzero only in its upper word (0x1_0000_0000) or a pointer; the engine's focus
    // object present (valid object with its table at +0) or absent (the global object at
    // gp + 0x2968, whose first word is the same table); the three bitmap slots hold widgets or
    // zero (each hide call gets (0, widget)); the widget slots, the screen word and the engine
    // word are rewritten behind the caller's back (each is re-read where the old body re-reads
    // it); seed % 4 == 3 unwinds one of the calls.
    fn prev_fx_handle_input(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        let deltas: [&[i16]; 4] = [&[0], &[4, 0], &[-4, 0, 8], &[8, 4, 0, -4]];
        prev_world(c, seed, rng);
        fill(c, PREV_INPUT, 0x100, rng);
        c.bus.write32(PREV_INPUT + VTABLE, PREV_INPUT_TABLE);
        make_vtable(c, PREV_INPUT_TABLE, 32, deltas[digit(seed, 70, 4)]);
        // The focus object: its method table at +0 (slot 2: byte offset 0x10).
        fill(c, PREV_FOCUS, 0x100, rng);
        c.bus.write32(PREV_FOCUS, PREV_FOCUS_TABLE);
        make_vtable(c, PREV_FOCUS_TABLE, 8, deltas[digit(seed, 71, 4)]);
        c.bus
            .write32(GAME_GP + PREV_FOCUS_GLOBAL as u32, PREV_FOCUS_TABLE);
        c.bus.write32(
            PREV_ENGINE + PREV_ENGINE_FOCUS,
            if digit(seed, 72, 3) == 0 {
                0
            } else {
                PREV_FOCUS
            },
        );
        fill(c, PREV_ENGINE2, 0x100, rng);
        c.bus.write32(PREV_ENGINE2 + PREV_ENGINE_FOCUS, PREV_FOCUS);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, wide(PREV_INPUT, seed, 2));
    }
    fn prev_answer_handle_input(_c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        (target == FAKE_BASE + 0x10 * (PREV_INPUT_QUERY / 8)).then(|| match (h >> 33) % 4 {
            0 => 0,
            1 => 0x1_0000_0000,
            _ => sx(obj((h >> 40) as u32)),
        })
    }
    fn prev_mutate_handle_input(c: &mut Cpu, h: u64) {
        match (h >> 56) % 5 {
            0 | 1 => {
                let widget = if (h >> 20) & 1 == 0 {
                    0
                } else {
                    prev_widget((h >> 24) as u32)
                };
                c.bus
                    .write32(THIS + PREV_BITMAPS + 4 * ((h >> 12) % 3) as u32, widget);
            }
            2 => c.bus.write32(THIS + SCREEN, (h >> 8) as u32),
            3 => c.bus.write32(
                THIS + ENGINE,
                if (h >> 20) & 1 == 0 {
                    PREV_ENGINE
                } else {
                    PREV_ENGINE2
                },
            ),
            _ => {}
        }
    }
    boundary_test!(
        prev_handle_input_boundary,
        0x001d_1ff0,
        prev_handle_input_a,
        160,
        result
    );

    // ---- part 5 001d20d8 ----
    //@callees: 001d2150
    //@fn 001d20d8 prev_fx_set_item
    // Branches: kinds 3, 4, 5, 7 (the request with (this, item word at +4): v0 is its result),
    // other kinds below 5 signed (0, 1, 2, -1, a negative wide value: v0 = 3) and from 5 up
    // (6, 8, 100, 0x80000000 as a positive register: v0 = 7), and 0x1_0000_0003/0x1_0000_0007
    // (equal in the low word only: not requests, v0 = 7); the item pointer is a canonical or
    // noncanonical register; seed % 4 == 3 unwinds the request.
    fn prev_fx_set_item(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        prev_world(c, seed, rng);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(
            c,
            1,
            sel(
                seed,
                2,
                &[
                    3,
                    4,
                    5,
                    7,
                    3,
                    4,
                    5,
                    7,
                    0,
                    1,
                    2,
                    6,
                    8,
                    100,
                    0x8000_0000,
                    0x1_0000_0003,
                    0x1_0000_0007,
                    u64::MAX,
                    0xffff_ffff_8000_0000,
                ],
            ),
        );
        set_arg(c, 2, wide(PREV_ITEM_OBJ, seed, 3));
    }
    boundary_test!(
        prev_set_item_boundary,
        0x001d_20d8,
        prev_set_item_a,
        64,
        result
    );

    // ---- part 5 001d1b68 ----
    //@callees: 0019dc20 0039e390
    //@fn 001d1b68 prev_fx_dtor
    //@answer 001d1b68 prev_answer_dtor
    // Branches: the texture handle (+0x70) negative (-1, 0x80000000: no renderer call) or not (0,
    // 5, 0x7fffffff: renderer slot 0x190 with (texture, renderer) and the renderer as a2); the
    // request handle (+0x6c) negative or not (the cache release with the key at +0x64); the
    // renderer call rewrites the request handle, the key and the application global behind the
    // caller's back (the old body reads them after it); the delete flag a1 from {0, 1, 3, wide,
    // all ones}; noncanonical this; seed % 4 == 3 unwinds one of the calls.
    fn prev_fx_dtor(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        prev_world(c, seed, rng);
        fill(c, PREV_APP2, 0x100, rng);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, sel(seed, 2, &[0, 1, 3, 0x1_0000_0001, u64::MAX]));
        let handles = [0xffff_ffffu32, 0, 5, 0x7fff_ffff, 0x8000_0000];
        c.bus.write32(THIS + PREV_TEXTURE, sel(seed, 3, &handles));
        c.bus.write32(THIS + PREV_REQUEST, sel(seed, 4, &handles));
    }
    fn prev_answer_dtor(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        if target == FAKE_BASE + 0x10 * 0x190 / 8 {
            c.bus.write32(THIS + PREV_REQUEST, (h >> 8) as u32);
            c.bus.write32(THIS + PREV_KEY, (h >> 16) as u32);
            c.bus.write32(
                global(-0x848),
                if (h >> 30) & 1 == 0 {
                    PREV_APP
                } else {
                    PREV_APP2
                },
            );
        }
        None
    }
    boundary_test!(prev_dtor_boundary, 0x001d_1b68, prev_dtor_a, 96, result);

    // ---- part 5 001d1aa0 ----
    //@callees: 0039e318 001a1cd0 0014dc80 0014dd58 00147488
    //@fn 001d1aa0 prev_fx_ctor
    //@mutate 001d1aa0 prev_mutate_ctor
    // One path: the base constructor with the incoming (random whole-register) lanes, the state
    // id and vtable, the slot byte (the sign-extended low byte of a3: positive and negative
    // slots), the pad mask from the engine's first word (valid object) and the slot, the zeroed
    // widget/item words (the state object is random, so each store shows), the instance and
    // interface lookups, the key from the interface with the slot byte read back from +0x44
    // (the pad mask call rewrites that byte behind the caller's back), the -1 words; returns
    // this (noncanonical on some seeds); seed % 4 == 3 unwinds one of the calls.
    fn prev_fx_ctor(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        prev_world(c, seed, rng);
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn prev_mutate_ctor(c: &mut Cpu, h: u64) {
        c.bus.write8(THIS + PREV_SLOT, (h >> 8) as u8);
    }
    boundary_test!(prev_ctor_boundary, 0x001d_1aa0, prev_ctor_a, 64, result);

    // ---- part 5 001d1c08 ----
    //@callees: 00317670 00397cc0 0039c870 0039d860
    //@fn 001d1c08 prev_fx_init
    //@answer 001d1c08 prev_answer_init
    // Branches: the screen creation answers zero (no start, +0x40 stored zero), a value nonzero
    // only in its upper word (started, low word 0 stored) or a pointer; the widget lookup answers
    // zero (v0 = 0) or an object whose flag word (+0x90) is random (bit 3 set, v0 = the loaded
    // word | 8); the first hash call rewrites the engine word (read before it) and the second
    // the screen word (read after it); seed % 4 == 3 unwinds one of the calls.
    fn prev_fx_init(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        prev_world(c, seed, rng);
        set_arg(c, 0, wide(THIS, seed, 1));
    }
    fn prev_answer_init(c: &mut Cpu, target: u32, h: u64, regs: [u64; 6]) -> Option<u64> {
        match target {
            STR_HASH => {
                if regs[0] as u32 == PREV_SCREEN_NAME {
                    c.bus.write32(THIS + ENGINE, (h >> 8) as u32);
                } else {
                    c.bus.write32(THIS + SCREEN, (h >> 12) as u32);
                }
                None
            }
            CREATE_SCREEN => match (h >> 33) % 4 {
                0 => Some(0),
                1 => Some(0x1_0000_0000),
                _ => None,
            },
            FIND_OBJECT => ((h >> 35) % 3 == 0).then_some(0),
            _ => None,
        }
    }
    boundary_test!(prev_init_boundary, 0x001d_1c08, prev_init_a, 96, result);

    // ---- part 5 001d1c98 ----
    //@callees: 00317670 00398380 003a1000 003a0c50
    //@fn 001d1c98 prev_fx_on_widget_created
    //@mutate 001d1c98 prev_mutate_on_widget_created
    // Branches: a null widget (every ninth seed: nothing, v0 untouched); the widget's name hash
    // (+0x38, stored as the fake hash of the string address) matches each of the nine names in
    // turn (icon, title, reward name, the three shapes, the three bitmaps) or none (two of
    // eleven digits); the kind (+0x68) takes 3..=7, 0, 2, 8, -1 and 0x80000003 (negative, low bits
    // 3: not kind 3); the icon branch looks the texture up for kinds 3/4/5/7 and skips the others; the
    // title branch sets the text id for kinds 3..=7 and skips the others; the reward branch sets
    // the item's string for kinds 3/5/7, hides the widget for kind 4 and does nothing for kind 6
    // and out-of-range kinds; the shapes hide the widget, the bitmaps do not; the shape index
    // (+0x74) takes -1 (v0 = -1), 0, 1, 2, 0x40000000/0x40000001 (shift wrap) and 0x80000000
    // (negative), with the six widget slots present or zero (bitmap-missing, frame-missing and
    // shown tails); the kind, shape index, widget slots, item pointer, texture handle and engine
    // word are rewritten behind the caller's back; seed % 4 == 3 unwinds one of the calls.
    fn prev_fx_on_widget_created(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        prev_world(c, seed, rng);
        let widget = prev_widget(7);
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(
            c,
            1,
            if seed % 9 == 0 {
                0
            } else {
                wide(widget, seed, 2)
            },
        );
        let mut names = vec![PREV_NAME_ICON, PREV_NAME_TITLE, PREV_NAME_REWARD];
        names.extend(PREV_SLOT_NAMES.iter().map(|slot| slot.0));
        let k = digit(seed, 3, 11);
        if k < names.len() {
            c.bus
                .write32(widget + PREV_WIDGET_HASH, hash_of(names[k]) as u32);
        }
        let kinds = [
            3u32,
            4,
            5,
            6,
            7,
            3,
            4,
            5,
            7,
            0,
            2,
            8,
            0xffff_ffff,
            0x8000_0003,
        ];
        c.bus.write32(THIS + PREV_KIND, sel(seed, 4, &kinds));
        let shapes = [
            0xffff_ffffu32,
            0,
            1,
            2,
            0,
            1,
            2,
            0x4000_0000,
            0x4000_0001,
            0x8000_0000,
        ];
        c.bus.write32(THIS + PREV_SHAPE, sel(seed, 5, &shapes));
    }
    fn prev_mutate_on_widget_created(c: &mut Cpu, h: u64) {
        match (h >> 56) % 8 {
            0 => c.bus.write32(
                THIS + PREV_KIND,
                [3u32, 4, 5, 6, 7, 0, 0xffff_ffff][(h >> 8) as usize % 7],
            ),
            1 => c.bus.write32(
                THIS + PREV_SHAPE,
                [0xffff_ffffu32, 0, 1, 2][(h >> 8) as usize % 4],
            ),
            2 => {
                let widget = if (h >> 20) & 1 == 0 {
                    0
                } else {
                    prev_widget((h >> 24) as u32)
                };
                c.bus
                    .write32(THIS + PREV_BITMAPS + 4 * ((h >> 12) % 6) as u32, widget);
            }
            3 => c.bus.write32(THIS + PREV_TEXTURE, (h >> 8) as u32),
            4 => c.bus.write32(
                THIS + PREV_ITEM,
                PREV_ITEM_OBJ + 0x80 * ((h >> 8) & 1) as u32,
            ),
            5 => c.bus.write32(THIS + ENGINE, (h >> 8) as u32),
            _ => {}
        }
    }
    boundary_test!(
        prev_on_widget_created_boundary,
        0x001d_1c98,
        prev_on_widget_created_a,
        320,
        result
    );

    // ---- part 6 common ----
    // ---- OVScreenFreestylePre fixtures (part 6) ------------------------------------------------
    // `SSXApp` stand-in (`gp - 0x848`): `+0x8c` the locale object (its table at `+4`, slot 4 at
    // `+0x20`), `+0xc0` the game mode manager (private area of the part under test).
    const FS_FX_APP: u32 = PART;
    const FS_FX_LOCALE: u32 = PART + 0x100;
    const FS_FX_LOCALE_VT: u32 = PART + 0x200;
    const FS_FX_LOCALE_VT2: u32 = PART + 0x300;
    const FS_FX_LOCALE2: u32 = PART + 0x340;
    const FS_FX_MANAGER: u32 = PART + 0x400;

    /// The locale world of the screen fixtures: the application object, the locale object with
    /// its string table (slot 4's delta varies per seed) and a second table the callees can swap
    /// in behind the function's back.
    fn fs_fx_locale_world(c: &mut Cpu, seed: u32) {
        c.bus.write32(global(FS_GP_APP), FS_FX_APP);
        c.bus.write32(FS_FX_APP + FS_APP_LOCALE, FS_FX_LOCALE);
        c.bus.write32(FS_FX_APP + FS_APP_MANAGER, FS_FX_MANAGER);
        c.bus.write32(FS_FX_LOCALE + 4, FS_FX_LOCALE_VT);
        c.bus.write32(FS_FX_LOCALE2 + 4, FS_FX_LOCALE_VT2);
        make_vtable(c, FS_FX_LOCALE_VT, 8, &[0, 8, -4, 0x10]);
        make_vtable(c, FS_FX_LOCALE_VT2, 8, &[4, 0, 8, -8]);
        let delta = sel(seed, 20, &[0i16, 8, -8, 0x20, -0x10]);
        c.bus.write16(FS_FX_LOCALE_VT + 0x20, delta as u16);
        c.bus
            .write16(FS_FX_LOCALE_VT2 + 0x20, (delta ^ 0x14) as u16);
        c.bus.write32(FS_FX_LOCALE_VT2 + 0x24, FAKE_BASE + 0x10 * 7);
    }

    /// What a callee changes behind the function's back at the hash call of a locale lookup:
    /// the table slot's target (read after the call), its delta, the table pointer and the
    /// locale object (all read before it, so a re-read after the call would see another value).
    fn fs_fx_locale_mutate(c: &mut Cpu, h: u64) {
        match (h >> 40) % 5 {
            0 => c.bus.write32(
                FS_FX_LOCALE_VT + 0x24,
                FAKE_BASE + 0x10 * (5 + ((h >> 8) as u32 % 3)),
            ),
            1 => c
                .bus
                .write16(FS_FX_LOCALE_VT + 0x20, (h >> 8) as u16 & 0x1c),
            2 => c.bus.write32(FS_FX_LOCALE + 4, FS_FX_LOCALE_VT2),
            3 => c.bus.write32(FS_FX_APP + FS_APP_LOCALE, FS_FX_LOCALE2),
            _ => {}
        }
    }

    // ---- part 6 00221e80 ----
    //@callees: 0039e390
    //@fn 00221e80 fs_fx_pre_dtor
    // One path: vtable store, then the base destructor with the incoming lanes (delete flag `a1`
    // from zero, one, three, a wide value, all ones; a2/a3 random whole registers; `this` canonical
    // or with noncanonical upper words); seeds with `seed % 4 == 3` unwind the callee.
    fn fs_fx_pre_dtor(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, sel(seed, 2, &[0, 1, 3, 0x1_0000_0001, u64::MAX]));
    }
    boundary_test!(fs_pre_dtor_boundary, 0x0022_1e80, fs_pre_dtor_a, 32, result);

    // ---- part 6 00221ea8 ----
    //@callees: 0039e2a0
    //@fn 00221ea8 fs_fx_pre_ctor
    // One path. The incoming a1/a3 are random whole registers the base constructor must receive
    // as they came; a2 (the overlay id, stored as its low word) is zero, small, negative, wide
    // with an upper half, all ones; `this` canonical or noncanonical; the chat halfword at
    // 0x4a2088 is random; the state object's words are random, so the stores (and the cleared
    // words) show in the RAM diff; seeds with `seed % 4 == 3` unwind the callee.
    fn fs_fx_pre_ctor(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(
            c,
            2,
            sel(
                seed,
                2,
                &[
                    0,
                    1,
                    7,
                    0xffff_ffff,
                    0x1_0000_0005,
                    u64::MAX,
                    0x8000_0000,
                    0x1234_5678_9abc_def0,
                ],
            ),
        );
        c.bus.write32(FS_HALF_SRC, rng.next_u32());
    }
    boundary_test!(fs_pre_ctor_boundary, 0x0022_1ea8, fs_pre_ctor_a, 48, result);

    // ---- part 6 001ff748 ----
    //@callees: 001ffd08
    //@fn 001ff748 fs_fx_rewards_on_widget_menu
    // The old body leaves through `jump_out` to the table targets (0x1ff780 / 0x1ff790 / 0x1ff798
    // / 0x1ff7a8, the rest of the same compiled function); the fixture's hook runs their generated
    // bodies (not the wrappers, so the entries are not traced) and the map drops the trace record
    // of the shared epilogue entry 0x1ff7a8 (real code the typed body does not enter). Events
    // 2..=9 (every table entry: the page branch, ShowPage, the 0x101 and the 0 answers) and the
    // outside (0, 1, 10, 11, all ones, values equal to a table event only in the low word) run;
    // the page word at +0x9c sits around the threshold 10 (signed: negative values answer 0);
    // `index` (a3) and a1 are random whole registers; seeds with `seed % 4 == 3` unwind the only
    // call (ShowPage).
    fn fs_menu_map(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] == 0x001f_f7a8 {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }
    fn fs_menu_jump(c: &mut Cpu, pc: u32, _start: u32, _end: u32) {
        c.pc = pc;
        match pc {
            0x001f_f780 => ssx3_game_base::difftest::fakes::deleted_body(c),
            0x001f_f790 => ssx3_game_base::difftest::fakes::deleted_body(c),
            0x001f_f798 => ssx3_game_base::difftest::fakes::deleted_body(c),
            0x001f_f7a8 => ssx3_game_base::difftest::fakes::deleted_body(c),
            _ => panic!("jump_out to {pc:#x}"),
        }
    }
    thread_local! {
        /// Set by the rewards fixture: the jump-table fragments of the old body under test run
        /// as generated code (their override slots hold the halting stub of
        /// `docs/porting/fragments.tsv`, the owner being typed).
        static FS_MENU_FRAGMENTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    macro_rules! fs_menu_fragments {
        ($(($name:ident, $slot:ident, $generated:ident)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if FS_MENU_FRAGMENTS.with(|on| on.get()) {
                        ssx3_game_base::difftest::fakes::deleted_body(c)
                    } else {
                        fakes::fall_back(c)
                    }
                }
            )*
            /// The fragments of `cOVState_REWARDS::onWidgetMenu` back in their slots (gated).
            fn install_fs_menu_fragments() {
                $(fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::s05::$slot)),
                    $name);)*
                FS_MENU_FRAGMENTS.with(|on| on.set(true));
            }
        };
    }
    fs_menu_fragments!(
        (
            fs_menu_fragment_780,
            OVERRIDE_001FF780,
            f_001ff780__generated
        ),
        (
            fs_menu_fragment_790,
            OVERRIDE_001FF790,
            f_001ff790__generated
        ),
        (
            fs_menu_fragment_798,
            OVERRIDE_001FF798,
            f_001ff798__generated
        ),
        (
            fs_menu_fragment_7a8,
            OVERRIDE_001FF7A8,
            f_001ff7a8__generated
        ),
    );
    fn fs_fx_rewards_on_widget_menu(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        c.hooks.jump_out = fs_menu_jump;
        install_fs_menu_fragments();
        // The old body's jump table over `event - 2` (`0x4703e0`, eight words). Its targets are
        // function starts of the generated code, so the oracle does not lay them over the
        // synthetic image: written here, by the cases of the typed `match` (2, 3: the page
        // test; 4: ShowPage; 5, 6: 0x101; 7..=9: 0).
        let table = [
            0x001f_f798u32,
            0x001f_f798,
            0x001f_f780,
            0x001f_f7a8,
            0x001f_f7a8,
            0x001f_f790,
            0x001f_f790,
            0x001f_f790,
        ];
        difftest::put_words(c, 0x0047_03e0, &table);
        if seed % 4 == 3 {
            c.bus.write32(UNWIND_AT, 0);
        }
        c.bus.write32(
            THIS + 0x9c,
            sel(
                seed,
                3,
                &[0u32, 9, 10, 11, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 5],
            ),
        );
        let event = match seed % 16 {
            k @ 0..=7 => 2 + k as u64,
            8 => 0,
            9 => 1,
            10 => 10,
            11 => 11,
            12 => u64::MAX,
            13 => 0x1_0000_0004,
            14 => 0xffff_ffff_0000_0007,
            _ => sel(seed, 5, &[0x8000_0002u64, 0x7fff_fffe, 0x1_0000_0000, 6]),
        };
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 2, event);
    }
    #[test]
    fn fs_rewards_on_widget_menu_boundary() {
        fn typed(c: &mut Cpu) {
            fs_rewards_on_widget_menu_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            typed,
            96,
            &|c, seed| setup(c, seed, 0x001f_f748),
            fs_menu_map,
            &[],
        );
    }

    // ---- part 6 001fd190 ----
    //@callees: 00317670
    //@fn 001fd190 fs_fx_event_name_text
    //@answer 001fd190 fs_ans_event_name_text
    // Ids 6..=11 (every table entry, twice as often as the rest) and the outside: 0, 5, 12, all
    // ones, and values equal to 6/11 only in the low word (the compare is on the low word:
    // `addiu`, then an unsigned compare of the sign-extended sum). The locale world is the shared
    // one: the string table's slot delta varies, the hash call changes the slot's target (read
    // after the call), the slot's delta, the table pointer and the locale object (read before it);
    // seeds with `seed % 4 == 3` unwind one of the two calls.
    fn fs_fx_event_name_text(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        fs_fx_locale_world(c, seed);
        set_arg(
            c,
            0,
            sel(
                seed,
                1,
                &[
                    6u64,
                    7,
                    8,
                    9,
                    10,
                    11,
                    6,
                    7,
                    8,
                    9,
                    10,
                    11,
                    5,
                    12,
                    0,
                    u64::MAX,
                    0x1_0000_0006,
                    0x1_0000_000b,
                    0xffff_ffff_0000_0007,
                    0x8000_0006,
                ],
            ),
        );
    }
    fn fs_ans_event_name_text(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        if target == STR_HASH {
            fs_fx_locale_mutate(c, h);
        }
        None
    }
    boundary_test!(
        fs_event_name_text_boundary,
        0x001f_d190,
        fs_event_name_text_a,
        96,
        result
    );

    // ---- part 6 001fc768 ----
    //@callees: 0039e4c0 0014dc80 0014dd58 0020a6f0 0028b180 00294f78 002a31c0
    //@fn 001fc768 fs_fx_pre_on_activate
    //@answer 001fc768 fs_ans_pre_on_activate
    // The manager's first word is 2 (the 0x46fdf8 animation) or not (0, 1, 3, negative: the
    // 0x4a2510 one); the state byte at 0x535c11 is 2 (the two extra animations) or not (0, 1, 3,
    // 0x82, 0xff). The incoming a1..a3 are random whole registers the base activation must get as
    // they came; `this` canonical or not. The animation calls change what the old body reads
    // afterwards: the manager word (read after the first call), the state byte (read after the
    // second) and the manager pointer in the application object (read before the first call, so
    // a re-read after it would see another manager whose word differs); seeds with
    // `seed % 4 == 3` unwind one of the first twelve calls.
    const FS_FX_MANAGER2: u32 = PART + 0x500;
    /// Half of the seeds (the seed's digit 31) run with the game mode managers adopted (typed,
    /// their guest words inverted so a raw read shows), as `GameModeMan_GetInstance` will leave
    /// them; called after the fixture's last write, the callees change them through
    /// `difftest::store32`.
    fn fs_fx_adopt_managers(c: &mut Cpu, seed: u32, managers: &[u32]) {
        if digit(seed, 31, 2) == 0 {
            for &manager in managers {
                difftest::adopt_stale::<GameModeMan>(c, manager);
            }
        }
    }
    fn fs_fx_pre_on_activate(c: &mut Cpu, seed: u32, _rng: &mut Rng) {
        c.bus.write32(global(FS_GP_APP), FS_FX_APP);
        c.bus.write32(FS_FX_APP + FS_APP_MANAGER, FS_FX_MANAGER);
        let word = sel(seed, 3, &[2u32, 2, 2, 0, 1, 3, 0xffff_fffe, 0x8000_0002]);
        c.bus.write32(FS_FX_MANAGER, word);
        c.bus.write32(FS_FX_MANAGER2, if word == 2 { 5 } else { 2 });
        c.bus.write8(
            FS_STATE_KIND,
            sel(seed, 4, &[2u8, 2, 2, 0, 1, 3, 0x82, 0xff]) as u8,
        );
        set_arg(c, 0, wide(THIS, seed, 1));
        fs_fx_adopt_managers(c, seed, &[FS_FX_MANAGER, FS_FX_MANAGER2]);
    }
    fn fs_ans_pre_on_activate(c: &mut Cpu, target: u32, h: u64, _regs: [u64; 6]) -> Option<u64> {
        if target == FS_PLAY_OBJECT_ANIM {
            match (h >> 40) % 6 {
                0 => difftest::store32(c, FS_FX_MANAGER, 2),
                1 => difftest::store32(c, FS_FX_MANAGER, 5),
                2 => c.bus.write8(FS_STATE_KIND, 2),
                3 => c.bus.write8(FS_STATE_KIND, 0),
                4 => c.bus.write32(FS_FX_APP + FS_APP_MANAGER, FS_FX_MANAGER2),
                _ => {}
            }
        }
        None
    }
    boundary_test!(
        fs_pre_on_activate_boundary,
        0x001f_c768,
        fs_pre_on_activate_a,
        96,
        result
    );

    // ---- part 6 001fbd20 ----
    //@callees: 00317670 00397cc0 0039c870 0020d1d8 0014dc80 0014dd58 0039d860 00144bf0 002c2540 002c27c0 003a0e90 003a1000 00238590 00146e98 002c26d0 0039e8b8 0039e948 00417828 0014eec8 00147398 00147410 003a0c50 00155130
    //@fn 001fbd20 fs_fx_pre_init
    //@answer 001fbd20 fs_ans_pre_init
    //@mutate 001fbd20 fs_mut_pre_init
    // The whole screen setup (about 100 calls) against its generated twin. World: the shared
    // locale world (application object at `gp - 0x848`, locale table, manager at `+0xc0`), the
    // manager's first word (event kind: 2 in 40% of the seeds, 0, 1, 3, 4, -1 and 0x80000000 for
    // the rest), the state record's mode byte (0..4, 0xff) and kind byte (0 in half of the seeds,
    // 1, 2, 3), the four-word rider table (small ids), four fixture widgets with a vtable (slot
    // 0x48, `SetVisible`) the FindObject fake hands out (or null, or with noncanonical upper
    // words), the standings answers (small signed values around zero, -1, 0x7fffffff, a wide one,
    // so the points-behind sum wraps and changes sign), the human-rider answers (a table word, 7,
    // a table word with a nonzero upper half: the rider compare is on whole registers), the screen
    // handle CreateScreen answers (null or an object). StrHash of a scratch buffer answers one
    // constant (the two sides lay their buffers out differently); the hash calls change the locale
    // table behind the function's back (slot target, delta, table pointer, locale object), and
    // every third callee changes the mode and kind bytes, the manager's first word (read once),
    // a rider-table word (read before each lookup) or the standings id word, the screen handle
    // and the manager's per-rider words (both re-read at their old points). Seeds with
    // `seed % 4 == 3` unwind one of the first 130 calls. Reached: every branch of the title (mode
    // 1/2/3/other), header (kind byte 0/other, kind 2/other, event kind 1/2/other with the
    // points-behind <= 0 and > 0 arms), tiers (every event kind), prize, the rider rows (null and
    // non-null widgets, the human slot skipped or not, event kind 2 with a zero kind byte, event
    // kind 3), the rider lines (kind byte 2 or not, event kind 2 or not). Not reached: nothing
    // known (a seed combination count of about 40 for the deepest row path).
    const FS_FX_INIT_WIDGETS: u32 = PART + 0x1000;
    const FS_FX_INIT_WIDGET_VT: u32 = PART + 0x800;
    fn fs_fx_init_widget(k: u32) -> u32 {
        FS_FX_INIT_WIDGETS + 0x100 * (k % 4)
    }
    fn fs_fx_pre_init(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        fs_fx_locale_world(c, seed);
        let state = sel(
            seed,
            5,
            &[2u32, 2, 2, 2, 1, 0, 3, 4, 0xffff_ffff, 0x8000_0000],
        );
        c.bus.write32(FS_FX_MANAGER, state);
        fill(c, FS_FX_MANAGER + 4, 0xfc, rng);
        make_vtable(c, FS_FX_INIT_WIDGET_VT, 16, &[0, 4, -4, 8]);
        for k in 0..4 {
            c.bus
                .write32(fs_fx_init_widget(k) + VTABLE, FS_FX_INIT_WIDGET_VT);
        }
        c.bus.write8(
            FS_STATE_MODE,
            sel(seed, 7, &[0u8, 1, 2, 3, 4, 0xff, 1, 2, 3]) as u8,
        );
        c.bus.write8(
            FS_STATE_KIND,
            sel(seed, 6, &[0u8, 0, 0, 1, 2, 3, 0, 2]) as u8,
        );
        for k in 0..6 {
            c.bus
                .write32(FS_RIDER_TABLE + 4 * k, digit(seed, 10 + k, 6) as u32);
        }
        if seed % 4 == 3 {
            c.bus.write32(UNWIND_AT, (seed / 4) % 130);
        }
        set_arg(c, 0, wide(THIS, seed, 1));
        fs_fx_adopt_managers(c, seed, &[FS_FX_MANAGER]);
    }
    fn fs_ans_pre_init(c: &mut Cpu, target: u32, h: u64, regs: [u64; 6]) -> Option<u64> {
        let sp = difftest::SP;
        match target {
            STR_HASH => {
                fs_fx_locale_mutate(c, h);
                (sp.wrapping_sub(0x4000)..sp)
                    .contains(&(regs[0] as u32))
                    .then(|| hash_of(0x5757_5757))
            }
            FIND_OBJECT => Some(match (h >> 12) % 8 {
                0 | 1 => 0,
                2 => sx(fs_fx_init_widget(0)),
                3 => sx(fs_fx_init_widget(1)),
                4 => sx(fs_fx_init_widget(2)),
                5 => sx(fs_fx_init_widget(3)),
                6 => 0x1234_5678_0000_0000 | fs_fx_init_widget(1) as u64,
                _ => sx(fs_fx_init_widget(h as u32 >> 3)),
            }),
            CREATE_SCREEN => Some(pick(h, &[0, 0, sx(obj(1)), sx(obj(2)), 0x1_0000_0000])),
            0x0014_6e98 => {
                let k = (h >> 16) as u32 % 4;
                let word = sx(c.bus.read32(FS_RIDER_TABLE + 4 * k));
                Some(match (h >> 30) % 5 {
                    0..=2 => word,
                    3 => 7,
                    _ => word | 0x1_0000_0000,
                })
            }
            0x0023_8590 => Some(pick(
                h,
                &[
                    0,
                    1,
                    2,
                    3,
                    5,
                    10,
                    u64::MAX,
                    0x7fff_ffff,
                    0xffff_ffff_8000_0000,
                    0x1234_5678_0000_0004,
                ],
            )),
            _ => None,
        }
    }
    fn fs_mut_pre_init(c: &mut Cpu, h: u64) {
        match (h >> 56) % 8 {
            0 => c.bus.write8(
                FS_STATE_MODE,
                [0u8, 1, 2, 3, 4, 0xff][(h >> 8) as usize % 6],
            ),
            1 => c
                .bus
                .write8(FS_STATE_KIND, [0u8, 1, 2, 3, 0x80][(h >> 8) as usize % 5]),
            2 => c.bus.write32(
                FS_RIDER_TABLE + 4 * ((h >> 8) as u32 % 6),
                (h >> 16) as u32 % 6,
            ),
            3 => c.bus.write32(FS_RIDER_TABLE + 8, (h >> 16) as u32 % 6),
            4 => difftest::store32(c, FS_FX_MANAGER, [0u32, 1, 2, 3, 9][(h >> 8) as usize % 5]),
            5 => c.bus.write32(THIS + SCREEN, obj((h >> 8) as u32)),
            6 => difftest::store32(
                c,
                FS_FX_MANAGER + 0x18 + 4 * ((h >> 8) as u32 % 8),
                (h >> 16) as u32,
            ),
            _ => {}
        }
    }
    boundary_test!(
        fs_pre_init_boundary,
        0x001f_bd20,
        fs_pre_init_a,
        300,
        result
    );
}
