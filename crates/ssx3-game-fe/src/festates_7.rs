//! n17 writer 7: the memory-card UI (`MemCardUI` callbacks, `MemCardStateBase`, `MCManager`), the
//! options device-select state and `FEScreenSelectProfile`, `cFEPopupConfirm`, the reward gallery
//! videos state, `LoadIndicator`, the replay menu screen (`OVScreenReplayMenu`) and a few label
//! fragments of the old replay overlay unit.
//!
//! Persistent guest layouts (the state and screen objects, the widgets, the message tables) keep
//! their addresses and field offsets and are reached through named offsets; every temporary is a
//! Rust local. Calls into code that is not typed here stay address bridges that prepare the
//! registers the old body had live (the inherited `a1`..`a3` of a first call, a forwarded `a0`,
//! the widget a vtable call was made on). Scratch buffers handed to `sprintf` and friends live
//! below `sp` for the duration of one call. Nothing here charges cycles, opens guest stack frames
//! or services kernel objects.
//!
//! The label fragments of the old replay overlay unit (`lbl_*`, tail stubs) that are case labels of
//! switch statements have no signature of their own: those whose owner is installed typed
//! (`FEUIInput_IsDirection` 0x17fdf0 for 0x17fe4c..0x17fe64, `UIVector_SetAnimParams` 0x3a3808
//! for 0x3a39e0) are unreachable, and 0x372144..0x372188 belong to a DMA-chain walker at 0x3720f0
//! that nothing in the image calls or points at (dead code).
//!
//! `TYPED` lists the installed entries; the test-only `CANDIDATES` lists every authored adapter.

use crate::abi;
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::replay::read_replay;
use ssx3_game_base::scratch::lend;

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

/// `mult` with the product's low word in the destination: `a * k` as a signed 32-bit product.
fn mul32(a: u64, k: u32) -> u64 {
    sx((a as u32 as i32).wrapping_mul(k as i32) as u32)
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

/// A virtual call on a UI widget or state (the vtable pointer sits at `+8`).
fn wcall(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    vcall(c, widget, VTABLE, slot, args)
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

/// `widget->vtable[0x48](widget + delta, flag, widget)`: the visibility call the front-end
/// states make on a widget they just found (the widget itself stays live in `a2`).
fn set_visible(c: &mut Cpu, widget: u64, flag: u64) -> R<u64> {
    wcall(c, widget, SET_VISIBLE, &[flag, widget])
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
// Addresses and layouts shared by the parts below. Part-specific constants live in the part's own
// `mod` (`mod mcui { ... }`) and are reached as `mcui::NAME`.

/// Object layout shared by the UI states, screens and widgets (the vtable pointer).
const VTABLE: u32 = 0x08;
/// The UI state's engine/factory (`+0x10`) and screen (`+0x40`).
const ENGINE: u32 = 0x10;
const SCREEN: u32 = 0x40;
/// Widget virtual slot (byte offset into the table behind `+8`): set visible.
const SET_VISIBLE: u32 = 0x48;

/// `StrHash(string)`.
const STR_HASH: u32 = 0x0031_7670;
/// `UIScreen_FindObject(screen, hash)`.
const FIND_OBJECT: u32 = 0x0039_d860;

// =============================================================================================
// Part p0.

// ---------------------------------------------------------------------------------------------
// Label fragments of the old replay overlay unit that are complete leaf routines: the attribute
// upgrade and cost stubs (`0x150ea8`..`0x151310`), `0x20df10`, the record update with its divide
// wrappers (`0x392edc`..`0x392f5c`) and the callback-slot setters (`0x3c555c`..`0x3c55dc`).
//
// Every one of them is entered with live registers of the code that jumped to it (`t3`/`t4`,
// `a1`/`a2`, `t0`/`a3`, `a1`) and leaves through `jr ra` with a value in `v0`; the registers are
// the typed arguments below, the observable results are the memory writes and `v0`.

mod p0 {
    /// Per-profile stride (`t3`) and per-slot stride (`t4`) of the attribute record table, its base
    /// and the offsets inside one record.
    pub const MAJOR_STRIDE: u32 = 0x9b50;
    pub const MINOR_STRIDE: u32 = 0xf88;
    pub const RECORD_BASE: u32 = 0x004a_6ca8;
    /// First of the seven attribute level bytes of a record (`+0xbdf`..`+0xbe5`).
    pub const LEVEL_BYTES: u32 = 0xbdf;
    /// The running total the upgrades add their cost to.
    pub const TOTAL: u32 = 0xac4;
    /// Level 5 is the highest; the cost table has eight-byte rows (cost in the second word).
    pub const MAX_LEVEL: u64 = 5;
    pub const COST_TABLE: u32 = 0x0044_0550;
    /// Record fields of the packet record `record_update` fills.
    pub const REC_DEST: u32 = 0x08;
    pub const REC_MIN: u32 = 0x18;
    pub const REC_MAX: u32 = 0x1c;
    pub const REC_FLAGS_20: u32 = 0x20;
    pub const REC_EXTRA_24: u32 = 0x24;
    pub const REC_FLAG_28: u32 = 0x28;
    pub const REC_CLEAR_2C: u32 = 0x2c;
}

/// `div` as the R5900 does it (the `lo` result): a zero divisor gives 1 for a negative dividend
/// and -1 otherwise; `i32::MIN / -1` stays `i32::MIN`.
fn div_lo(n: u64, d: u64) -> u64 {
    let (n, d) = (n as i32, d as i32);
    let quotient = if d == 0 {
        if n < 0 { 1 } else { -1 }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    };
    sx(quotient as u32)
}

/// The address of the attribute record of profile `major` and slot `minor`.
fn attribute_record(major: u64, minor: u64) -> u32 {
    (mul32(major, p0::MAJOR_STRIDE) as u32)
        .wrapping_add(mul32(minor, p0::MINOR_STRIDE) as u32)
        .wrapping_add(p0::RECORD_BASE)
}

/// The cost table row of an upgrade from a level quotient (`q * 8`): its second word.
fn attribute_cost_row(quotient: u64) -> u32 {
    p0::COST_TABLE.wrapping_add((quotient as u32).wrapping_shl(3))
}

/// The upgrade stubs at `0x150ea8`..`0x150f98` (`t3` = profile, `t4` = slot, `index` = 0..6 picks
/// the level byte at `record + 0xbdf + index`): when that level is below 5, the cost of the next
/// step (`cost_table[(level - 1) / 5].cost`) is added to the record's total at `+0xac4` and the
/// level byte is incremented. Returns 1 when it upgraded, 0 at level 5.
pub fn attribute_raise_level(c: &mut Cpu, major: u64, minor: u64, index: u32) -> u64 {
    let record = attribute_record(major, minor);
    let level_address = record.wrapping_add(p0::LEVEL_BYTES + index);
    let level = c.lb(level_address);
    if level == p0::MAX_LEVEL {
        return 0;
    }
    let quotient = div_lo(addi(level, -1), p0::MAX_LEVEL);
    let cost = c.lw(attribute_cost_row(quotient).wrapping_add(4));
    let total = c.lw(record.wrapping_add(p0::TOTAL));
    let total = add32(total, cost as u32);
    c.sw(record.wrapping_add(p0::TOTAL), total);
    let next = c.lbu(level_address).wrapping_add(1);
    c.sb(level_address, next);
    1
}

/// The cost stubs at `0x151220`..`0x151310` (`a1` = profile, `a2` = slot): the cost word of the
/// next upgrade of the level byte at `record + 0xbdf + index`, `cost_table[(level + 1) / 5].cost`.
pub fn attribute_cost_word(c: &mut Cpu, major: u64, minor: u64, index: u32) -> u64 {
    let record = attribute_record(major, minor);
    let level = c.lb(record.wrapping_add(p0::LEVEL_BYTES + index));
    let quotient = div_lo(addi(level, 1), p0::MAX_LEVEL);
    c.lw(attribute_cost_row(quotient).wrapping_add(4))
}

/// `t3` and `t4` as the stubs read them (`t4` is not an `arg64` lane).
macro_rules! attribute_raise_adapter {
    ($adapter:ident, $index:expr) => {
        pub fn $adapter(c: &mut Cpu) {
            let (major, minor) = (c.g[T3][0], c.g[T4][0]);
            let value = attribute_raise_level(c, major, minor, $index);
            c.g[V0][0] = value;
            abi::ret(c);
        }
    };
}
attribute_raise_adapter!(attribute_raise_level_bdf_a, 0);
attribute_raise_adapter!(attribute_raise_level_be0_a, 1);
attribute_raise_adapter!(attribute_raise_level_be1_a, 2);
attribute_raise_adapter!(attribute_raise_level_be2_a, 3);
attribute_raise_adapter!(attribute_raise_level_be3_a, 4);
attribute_raise_adapter!(attribute_raise_level_be4_a, 5);
attribute_raise_adapter!(attribute_raise_level_be5_a, 6);

macro_rules! attribute_cost_adapter {
    ($adapter:ident, $index:expr) => {
        pub fn $adapter(c: &mut Cpu) {
            let (major, minor) = (c.g[A1][0], c.g[A2][0]);
            let value = attribute_cost_word(c, major, minor, $index);
            c.g[V0][0] = value;
            abi::ret(c);
        }
    };
}
attribute_cost_adapter!(attribute_cost_word_bdf_a, 0);
attribute_cost_adapter!(attribute_cost_word_be0_a, 1);
attribute_cost_adapter!(attribute_cost_word_be1_a, 2);
attribute_cost_adapter!(attribute_cost_word_be2_a, 3);
attribute_cost_adapter!(attribute_cost_word_be3_a, 4);
attribute_cost_adapter!(attribute_cost_word_be4_a, 5);
attribute_cost_adapter!(attribute_cost_word_be5_a, 6);

/// `lbl_0020DF10` (0x20df10): 0 when the word at `a0 + 0x9c` is zero, else 0x101 when `a2` is in
/// 2..=5 (`a2 - 2` unsigned at most 3 as a whole register), else 0.
pub fn replay_count_check(c: &mut Cpu, a0: u64, a2: u64) -> u64 {
    if rd(c, a0, 0x9c) == 0 {
        return 0;
    }
    if 3 < addi(a2, -2) { 0 } else { 0x101 }
}
pub fn replay_count_check_a(c: &mut Cpu) {
    adapt(c, replay_count_check_a_entry)
}

fn replay_count_check_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a2 = a.d(2);
    Ok(Out::raw(replay_count_check(c, a0, a2)))
}

/// `lbl_00392F5C` (0x392f5c): the shared record update of the divide wrappers below. The record at
/// `rec` (`t0`) holds a store pointer (`+8`), a lower and an upper value (`+0x18`, `+0x1c`) and
/// flags (`+0x20`, `+0x24`, `+0x28`); `a3` is divided by the smaller of the two values (`div`
/// semantics), the quotient multiplied by the larger, and two packed doublewords are stored at the
/// pointer and at `pointer + 8`. Returns the second packed word in `v0`.
pub fn record_update(c: &mut Cpu, rec: u64, a3: u64) -> u64 {
    let rec = rec as u32;
    let upper = c.lw(rec.wrapping_add(p0::REC_MAX));
    let lower = c.lw(rec.wrapping_add(p0::REC_MIN));
    let divisor = if (upper as i64) < (lower as i64) {
        upper
    } else {
        lower
    };
    let factor = if (lower as i64) < (upper as i64) {
        upper
    } else {
        lower
    };
    let quotient = div_lo(a3, divisor);
    let scaled = mul32(quotient, factor as u32);
    let upper = c.lw(rec.wrapping_add(p0::REC_MAX));
    let lower = c.lw(rec.wrapping_add(p0::REC_MIN));
    let scaled = scaled & 0xff;
    let packed = (lower | sx((upper as u32) << 8)) | 0x0100_0000;
    let dest = c.lw(rec.wrapping_add(p0::REC_DEST));
    c.sw(rec.wrapping_add(p0::REC_CLEAR_2C), 0);
    let packed = packed << 32;
    let shifted = sx((scaled as u32) << 16);
    c.sd(dest as u32, packed);
    let next = add32(c.lw(rec.wrapping_add(p0::REC_DEST)), 8);
    let flags = c.lw(rec.wrapping_add(p0::REC_FLAGS_20)) | 0x60;
    let extra_flag = c.lw(rec.wrapping_add(p0::REC_FLAG_28));
    let extra = c.lw(rec.wrapping_add(p0::REC_EXTRA_24));
    let top = sx((flags as u32) << 24);
    let low = if extra_flag == 0 {
        extra | shifted
    } else {
        extra | (shifted | 0x8000)
    };
    let word = (low | top) << 32;
    c.sd(next as u32, word);
    word
}
pub fn record_update_a(c: &mut Cpu) {
    adapt(c, record_update_a_entry)
}

fn record_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let rec = a.d(4);
    let a3 = a.d(3);
    Ok(Out::raw(record_update(c, rec, a3)))
}

/// The divide wrappers `0x392edc`/`0x392ee4`/`0x392eec` (`a3 / 12`, `a3 / 6`, `a3 / 3`) and the
/// shift wrappers `0x392f08`..`0x392f38` (`a3 / 16`, `/ 8`, `/ 4`, rounding toward zero) and
/// `0x392f50` (`a3 / 2`), each followed by the record update.
pub fn record_update_div(c: &mut Cpu, rec: u64, a3: u64, divisor: u64) -> u64 {
    let quotient = div_lo(a3, divisor);
    record_update(c, rec, quotient)
}

/// `a3 >> shift` rounded toward zero as the compiler's signed divide by `1 << shift`: a negative
/// whole-register `a3` (signed 64-bit compare) is biased by `(1 << shift) - 1` first.
pub fn record_update_shift(c: &mut Cpu, rec: u64, a3: u64, shift: u32) -> u64 {
    let biased = if (a3 as i64) > -1 {
        a3
    } else {
        addi(a3, (1 << shift) - 1)
    };
    let quotient = sx(((biased as u32 as i32) >> shift) as u32);
    record_update(c, rec, quotient)
}

/// `a3 / 2` by `a3 + (a3 >> 31 logical)` then an arithmetic shift (the sign is the low word's).
pub fn record_update_half(c: &mut Cpu, rec: u64, a3: u64) -> u64 {
    let biased = add32(a3, (a3 as u32) >> 31);
    let quotient = sx(((biased as u32 as i32) >> 1) as u32);
    record_update(c, rec, quotient)
}

macro_rules! record_div_adapter {
    ($adapter:ident, $divisor:expr) => {
        pub fn $adapter(c: &mut Cpu) {
            let (rec, a3) = (abi::arg64(c, 4), abi::arg64(c, 3));
            let value = record_update_div(c, rec, a3, $divisor);
            c.g[V0][0] = value;
            abi::ret(c);
        }
    };
}
record_div_adapter!(record_update_div12_a, 12);
record_div_adapter!(record_update_div6_a, 6);
record_div_adapter!(record_update_div3_a, 3);

macro_rules! record_shift_adapter {
    ($adapter:ident, $shift:expr) => {
        pub fn $adapter(c: &mut Cpu) {
            let (rec, a3) = (abi::arg64(c, 4), abi::arg64(c, 3));
            let value = record_update_shift(c, rec, a3, $shift);
            c.g[V0][0] = value;
            abi::ret(c);
        }
    };
}
record_shift_adapter!(record_update_div16_a, 4);
record_shift_adapter!(record_update_div8_a, 3);
record_shift_adapter!(record_update_div4_a, 2);
pub fn record_update_div2_a(c: &mut Cpu) {
    adapt(c, record_update_div2_a_entry)
}

fn record_update_div2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let rec = a.d(4);
    let a3 = a.d(3);
    Ok(Out::raw(record_update_half(c, rec, a3)))
}

/// The callback-slot setters `0x3c555c`..`0x3c558c` and `0x3c55dc`: store the code address `value`
/// through the pointer in `a1` and return 0.
pub fn set_callback_slot(c: &mut Cpu, a1: u64, value: u32) -> u64 {
    c.sw(a1 as u32, value as u64);
    0
}

pub fn set_callback_slot_4958c8_a(c: &mut Cpu) {
    adapt(c, set_callback_slot_4958c8_a_entry)
}

fn set_callback_slot_4958c8_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a1 = a.d(1);
    Ok(Out::raw(set_callback_slot(c, a1, 0x0049_58c8)))
}

pub fn set_callback_slot_4958d0_a(c: &mut Cpu) {
    adapt(c, set_callback_slot_4958d0_a_entry)
}

fn set_callback_slot_4958d0_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a1 = a.d(1);
    Ok(Out::raw(set_callback_slot(c, a1, 0x0049_58d0)))
}

pub fn set_callback_slot_4958d8_a(c: &mut Cpu) {
    adapt(c, set_callback_slot_4958d8_a_entry)
}

fn set_callback_slot_4958d8_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a1 = a.d(1);
    Ok(Out::raw(set_callback_slot(c, a1, 0x0049_58d8)))
}

pub fn set_callback_slot_4958e0_a(c: &mut Cpu) {
    adapt(c, set_callback_slot_4958e0_a_entry)
}

fn set_callback_slot_4958e0_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a1 = a.d(1);
    Ok(Out::raw(set_callback_slot(c, a1, 0x0049_58e0)))
}

pub fn set_callback_slot_495920_a(c: &mut Cpu) {
    adapt(c, set_callback_slot_495920_a_entry)
}

fn set_callback_slot_495920_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a1 = a.d(1);
    Ok(Out::raw(set_callback_slot(c, a1, 0x0049_5920)))
}

// =============================================================================================
// Part pa1.

// ---------------------------------------------------------------------------------------------
// MemCardUI callbacks, part A1 (`cFEMemCard_callback*`, fememcardcallbacks.cpp): the save/load
// results, the overwrite and create/edit questions, the failure and card-not-detected popups and
// the sound-mode switch.

mod pa1 {
    use super::*;
    use crate::ps2f::FpuF32;

    /// `gp - 0x10c8`: the active memory-card state (`cFEMemCard_mInstance`).
    pub const FE_GP: i32 = -0x10c8;
    /// `gp - 0x848`: the application (`SSXApp`).
    pub const APP_GP: i32 = -0x848;
    /// The application's front-end locale (`+0x8c`), whose table pointer sits at `+4` (not `+8`);
    /// slot `0x20`/`0x24` is `getStringByHash(hash)`.
    pub const APP_LOCALE: u32 = 0x8c;
    pub const LOCALE_TABLE: u32 = 0x04;
    pub const GET_STRING: u32 = 0x20;

    /// `cFEMemCard` fields.
    pub const FE_POPUP_TYPE: u32 = 0x19c;
    pub const FE_BUSY: u32 = 0x1a8;
    pub const FE_LOAD_DONE_OK: u32 = 0x1b4;
    pub const FE_OVERWRITE_OK: u32 = 0x1f0;
    pub const FE_AUTO_LOAD: u32 = 0x204;
    pub const FE_AUTO_SAVE: u32 = 0x208;
    pub const FE_POPUP: u32 = 0x218;
    /// `cFEMemCard` virtual slots (byte offsets behind `+8`): `getPopup`, `exit`.
    pub const FE_GET_POPUP: u32 = 0x120;
    pub const FE_EXIT: u32 = 0x140;
    /// `cFEPopupConfirm` virtual slots: `setDefaultButton`, `setButtonText`.
    pub const POPUP_SET_DEFAULT: u32 = 0xc8;
    pub const POPUP_SET_BUTTON_TEXT: u32 = 0xd0;

    /// The memory-card manager (`cMCOverlayManager`): selected device, save/delete flags, the
    /// `callbackIsLoadPressed` function word, the card and its selected slot; the card's table
    /// (at `+0`) slot `0x70` writes a slot's name.
    pub const MC_DEVICE: u32 = 0x428;
    pub const MC_SAVE: u32 = 0xbc;
    pub const MC_DELETE: u32 = 0xc0;
    pub const MC_IS_LOAD_PRESSED: u32 = 0x78;
    pub const MC_CARD: u32 = 0x434;
    pub const MC_SLOT: u32 = 0xf8;
    pub const CARD_SLOT_NAME: u32 = 0x70;

    /// Direct callees (address bridges).
    pub const RESET_AFTER_SAVE: u32 = 0x001d_8c38;
    pub const SET_USE_SAVE_TITLE: u32 = 0x001d_9308;
    pub const GET_MC_MANAGER: u32 = 0x0022_7f80;
    pub const DEVICE_NUMBER_STRING: u32 = 0x0024_1dc8;
    pub const USTR_COPY: u32 = 0x002c_2508;
    pub const USTR_SPRINTF: u32 = 0x002c_26d0;
    pub const NEW_NAMED: u32 = 0x0031_7e30;
    pub const MEM_FREE: u32 = 0x0031_7e98;

    /// The "Temp String" buffer request: tag, flags and the two sizes the callbacks use.
    pub const TEMP_STRING_TAG: u64 = 0x0045_e2a0;
    pub const TEMP_STRING_FLAGS: u64 = 0x100;
    pub const TEMP_STRING_SIZE: u64 = 0x7d0;
    pub const NAME_STRING_SIZE: u64 = 0x640;

    /// The text keys (`kT_*`) looked up through the locale.
    pub const TEXT_SAVE_DONE: u32 = 0x0046_77b8;
    pub const TEXT_LOAD_DONE: u32 = 0x0046_77d0;
    pub const TEXT_CONTINUE: u32 = 0x0045_f7e0;
    pub const TEXT_OVERWRITE_FILE: u32 = 0x0046_42f8;
    pub const TEXT_CREATE_EDIT: u32 = 0x0046_41f0;
    pub const TEXT_LOAD_FAILED: u32 = 0x0046_4608;
    pub const TEXT_SAVE_FAILED: u32 = 0x0046_4628;
    pub const TEXT_NOT_DETECTED: u32 = 0x0046_44d8;
    pub const TEXT_GAME_CORRUPT: u32 = 0x0046_77e8;
    pub const TEXT_RETRY: u32 = 0x0045_dcd8;
    pub const TEXT_CANCEL: u32 = 0x0046_2c88;

    /// The audio system singleton and the calls the sound-mode switch makes on it.
    pub const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
    pub const AUDIO_GET_MUSIC_VOLUME: u32 = 0x0028_7670;
    pub const AUDIO_GET_SFX_VOLUME: u32 = 0x0028_76a0;
    pub const AUDIO_GET_SPEECH_VOLUME: u32 = 0x0028_76d0;
    pub const AUDIO_UNLOAD_FRONT_END: u32 = 0x0028_6200;
    pub const AUDIO_DESTROY: u32 = 0x0028_4c28;
    pub const AUDIO_CREATE: u32 = 0x0028_4bb0;
    pub const AUDIO_SET_MUSIC_VOLUME: u32 = 0x0028_7410;
    pub const AUDIO_SET_SFX_VOLUME: u32 = 0x0028_7488;
    pub const AUDIO_SET_SPEECH_VOLUME: u32 = 0x0028_7520;
    pub const AUDIO_SET_MUSIC_CHANNEL: u32 = 0x0028_7558;
    pub const AUDIO_SET_SFX_SUB_CHANNELS: u32 = 0x0028_75d0;
    pub const AUDIO_LOAD_FRONT_END: u32 = 0x0028_5fb0;
    /// Audio system fields: the language holder pointer, the music channel mask, the sfx
    /// sub-channel mask, the speech setting and the table of the final notification.
    pub const AUDIO_HOLDER: u32 = 0x118;
    pub const AUDIO_MUSIC_CHANNEL: u32 = 0x62b8;
    pub const AUDIO_SFX_SUB_CHANNELS: u32 = 0x62b4;
    pub const AUDIO_SPEECH_SETTING: u32 = 0x534;
    pub const AUDIO_NOTIFY_TABLE: u32 = 0x5558;
    /// The holder chain: `*holder` is a root object whose `+0x1d8` word is the language
    /// target (its table pointer sits at `+4`, slot `0x10` takes the language).
    pub const ROOT_TARGET: u32 = 0x1d8;
    pub const TARGET_TABLE: u32 = 0x04;
    pub const TARGET_SET_LANGUAGE: u32 = 0x10;
    /// The final notification's slot in the table behind `audio + 0x5558`.
    pub const NOTIFY_SLOT: u32 = 0x20;

    /// The memory-card state (the word the callbacks re-read at every use).
    pub fn fe_instance(c: &mut Cpu) -> u64 {
        gpw(c, FE_GP)
    }

    /// `SSXApp->FELocale->getStringByHash(StrHash(name))`, in the order the twin reads and calls:
    /// the locale, its table and the slot's `this` adjustment before `StrHash`, the target after
    /// it. `hash_a1` is the `a1` lane the twin still has defined at the `StrHash` call (the
    /// memory-card state in some callbacks, otherwise 0).
    pub fn locale_string(c: &mut Cpu, name: u32, hash_a1: u64) -> R<u64> {
        let app = gpw(c, APP_GP);
        let locale = rd(c, app, APP_LOCALE);
        let table = rd(c, locale, LOCALE_TABLE) as u32;
        let delta = c.lh(table.wrapping_add(GET_STRING));
        let receiver = add32(locale, delta as u32);
        let hash = call(c, STR_HASH, &[name as u64, hash_a1])?;
        let target = c.lw(table.wrapping_add(GET_STRING + 4)) as u32;
        call(c, target, &[receiver, hash])
    }

    /// `fe->getPopup(text, single, 0, 0, 0, t1, 0)`: a1 = text, a2 = `single`, a3 = 0, t0 = 0,
    /// t1 = `t1`, t2 = 0.
    pub fn get_popup(c: &mut Cpu, fe: u64, text: u64, single: u64, t1: u64) -> R<u64> {
        vcall(c, fe, VTABLE, FE_GET_POPUP, &[text, single, 0, 0, t1, 0])
    }

    /// `fe->exit()`: the state stays live in `a1`.
    pub fn exit_screen(c: &mut Cpu, fe: u64) -> R<u64> {
        vcall(c, fe, VTABLE, FE_EXIT, &[fe])
    }

    /// `popup->setDefaultButton(which)`: the popup stays live in `a2`.
    pub fn set_default_button(c: &mut Cpu, popup: u64, which: u64) -> R<u64> {
        vcall(c, popup, VTABLE, POPUP_SET_DEFAULT, &[which, popup])
    }

    /// The popup's button label with the lookup in front of it (the done popups): the text, then
    /// the popup (still live in `a3`) gets `setButtonText(text, 0)`.
    pub fn done_button(c: &mut Cpu) -> R<u64> {
        let text = locale_string(c, TEXT_CONTINUE, 0)?;
        let fe = fe_instance(c);
        let popup = rd(c, fe, FE_POPUP);
        vcall(c, popup, VTABLE, POPUP_SET_BUTTON_TEXT, &[text, 0, popup])
    }

    /// The interleaved form `popup->setButtonText(getStringByHash(StrHash(name)), option)`: the
    /// popup, the locale and both tables are read before `StrHash`; the setter's target is read
    /// after the text call and travels in `a3`. `fe_in_a1`: the state was loaded into `a1` (still
    /// live at the `StrHash` call) instead of `v1`.
    pub fn button_text(c: &mut Cpu, name: u32, fe_in_a1: bool, option: u64) -> R<u64> {
        let fe = fe_instance(c);
        let app = gpw(c, APP_GP);
        let popup = rd(c, fe, FE_POPUP);
        let locale = rd(c, app, APP_LOCALE);
        let popup_table = rd(c, popup, VTABLE) as u32;
        let locale_table = rd(c, locale, LOCALE_TABLE) as u32;
        let popup_delta = c.lh(popup_table.wrapping_add(POPUP_SET_BUTTON_TEXT));
        let locale_delta = c.lh(locale_table.wrapping_add(GET_STRING));
        let popup_this = add32(popup, popup_delta as u32);
        let locale_this = add32(locale, locale_delta as u32);
        let hash_a1 = if fe_in_a1 { fe } else { 0 };
        let hash = call(c, STR_HASH, &[name as u64, hash_a1])?;
        let getter = c.lw(locale_table.wrapping_add(GET_STRING + 4)) as u32;
        let text = call(c, getter, &[locale_this, hash])?;
        let setter = c.lw(popup_table.wrapping_add(POPUP_SET_BUTTON_TEXT + 4));
        call(c, setter as u32, &[popup_this, text, option, setter])
    }

    /// The "done" tail: the localized `name`, the popup type `message`, the one-button popup and
    /// its "Continue" label. `fe` is the state the caller loaded into `a1` before the lookup.
    pub fn show_done(c: &mut Cpu, fe: u64, name: u32, message: u64) -> R<u64> {
        let text = locale_string(c, name, fe)?;
        let fe = fe_instance(c);
        wr(c, fe, FE_POPUP_TYPE, message);
        get_popup(c, fe, text, 1, 0)?;
        done_button(c)
    }

    /// A message buffer ("Temp String") of `size` bytes.
    pub fn new_temp_string(c: &mut Cpu, size: u64) -> R<u64> {
        call(c, NEW_NAMED, &[size, TEMP_STRING_TAG, TEMP_STRING_FLAGS, 0])
    }

    /// Frees the buffer unless the request failed; `last` is the `v0` the caller's last call left.
    pub fn free_temp(c: &mut Cpu, buffer: u64, last: u64) -> R<u64> {
        if buffer == 0 {
            Ok(last)
        } else {
            call(c, MEM_FREE, &[buffer])
        }
    }

    /// `volume` as the `a1` argument `cvt.w.s` / `mfc1` deliver.
    fn volume_argument(volume: FpuF32) -> u64 {
        sx(volume.to_i32() as u32)
    }

    /// The audio system rebuild: the three volume levels as floats, the channel masks and the
    /// speech setting, then unload, destroy, create with `language`, restore the levels and
    /// masks, reload the front-end audio and notify through the table behind `audio + 0x5558`.
    /// Every step asks the singleton again (the callees may replace it).
    pub fn rebuild_audio(c: &mut Cpu, language: u64) -> R<u64> {
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let music = call(c, AUDIO_GET_MUSIC_VOLUME, &[audio])?;
        let music = FpuF32::from_i32(music as u32 as i32);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let sfx = call(c, AUDIO_GET_SFX_VOLUME, &[audio])?;
        let sfx = FpuF32::from_i32(sfx as u32 as i32);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let speech = call(c, AUDIO_GET_SPEECH_VOLUME, &[audio])?;
        let speech = FpuF32::from_i32(speech as u32 as i32);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let music_channels = rd(c, audio, AUDIO_MUSIC_CHANNEL);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let sfx_sub_channels = rd(c, audio, AUDIO_SFX_SUB_CHANNELS);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let speech_setting = rd(c, audio, AUDIO_SPEECH_SETTING);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        call(c, AUDIO_UNLOAD_FRONT_END, &[audio])?;
        call(c, AUDIO_DESTROY, &[])?;
        call(c, AUDIO_CREATE, &[language])?;
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        call(c, AUDIO_SET_MUSIC_VOLUME, &[audio, volume_argument(music)])?;
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        call(c, AUDIO_SET_SFX_VOLUME, &[audio, volume_argument(sfx)])?;
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        call(
            c,
            AUDIO_SET_SPEECH_VOLUME,
            &[audio, volume_argument(speech)],
        )?;
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        call(c, AUDIO_SET_MUSIC_CHANNEL, &[audio, music_channels])?;
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        call(c, AUDIO_SET_SFX_SUB_CHANNELS, &[audio, sfx_sub_channels])?;
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        call(c, AUDIO_LOAD_FRONT_END, &[audio])?;
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let table = rd(c, audio, AUDIO_NOTIFY_TABLE) as u32;
        let delta = c.lh(table.wrapping_add(NOTIFY_SLOT));
        let target = c.lw(table.wrapping_add(NOTIFY_SLOT + 4));
        let receiver = add32(addi(audio, AUDIO_HOLDER as i32), delta as u32);
        call(c, target as u32, &[receiver, speech_setting, target])
    }
}

/// `MemCardUI_OnSaveStart` (0x1d5f38): the save-start hook, a no-op (`jr ra; nop`; `v0` is left
/// alone).
pub fn mem_card_ui_on_save_start() {}
nop_adapter!(mem_card_ui_on_save_start_a);

/// `MemCardUI_ApplySoundMode(mode)` (0x1d64c0): maps the mode to an audio language (1 -> 2,
/// 0 -> 1, 2 -> 0, 3 -> 3, anything else 1; the comparisons are on the whole register) and
/// offers it to the language holder behind the audio singleton. When the holder answers exactly 1
/// the audio system is rebuilt around the new language with the saved levels; otherwise the
/// holder's answer stays in `v0`.
pub fn mem_card_ui_apply_sound_mode(c: &mut Cpu, mode: u64) -> R<u64> {
    let language: u64 = match mode {
        1 => 2,
        0 => 1,
        2 => 0,
        3 => 3,
        _ => 1,
    };
    let audio = call(c, pa1::AUDIO_GET_INSTANCE, &[mode])?;
    let holder = rd(c, audio, pa1::AUDIO_HOLDER);
    let root = rd(c, holder, 0);
    let target = rd(c, root, pa1::ROOT_TARGET);
    let answer = vcall(
        c,
        target,
        pa1::TARGET_TABLE,
        pa1::TARGET_SET_LANGUAGE,
        &[language, target],
    )?;
    if answer != 1 {
        return Ok(answer);
    }
    pa1::rebuild_audio(c, language)
}
pub fn mem_card_ui_apply_sound_mode_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_apply_sound_mode_a_entry)
}

fn mem_card_ui_apply_sound_mode_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let mode = a.d(0);
    Ok(Out::raw(mem_card_ui_apply_sound_mode(c, mode)?))
}

/// `MemCardUI_OnSaveDone` (0x1d66b0, `cFEMemCard_callbackSaveSuccess`): resets the screen after
/// the save and clears the overwrite flag; a save started from the pause menu closes the screen,
/// otherwise popup 5 ("save done") with one "Continue" button is shown.
pub fn mem_card_ui_on_save_done(c: &mut Cpu) -> R<u64> {
    let fe = pa1::fe_instance(c);
    call(c, pa1::RESET_AFTER_SAVE, &[fe])?;
    let fe = pa1::fe_instance(c);
    let auto_save = rd(c, fe, pa1::FE_AUTO_SAVE);
    wr(c, fe, pa1::FE_OVERWRITE_OK, 0);
    if auto_save != 0 {
        return pa1::exit_screen(c, fe);
    }
    pa1::show_done(c, fe, pa1::TEXT_SAVE_DONE, 5)
}
pub fn mem_card_ui_on_save_done_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_save_done_a_entry)
}

fn mem_card_ui_on_save_done_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_save_done(c)?))
}

/// `MemCardUI_OnLoadDone` (0x1d67c8, `cFEMemCard_callbackReadSuccess`): drops the save title,
/// marks the load done and the state idle; a load started from the pause menu closes the screen,
/// otherwise popup 6 ("load done") with one "Continue" button is shown.
pub fn mem_card_ui_on_load_done(c: &mut Cpu) -> R<u64> {
    let fe = pa1::fe_instance(c);
    call(c, pa1::SET_USE_SAVE_TITLE, &[fe, 0])?;
    let fe = pa1::fe_instance(c);
    let auto_load = rd(c, fe, pa1::FE_AUTO_LOAD);
    wr(c, fe, pa1::FE_LOAD_DONE_OK, 1);
    wr(c, fe, pa1::FE_BUSY, 0);
    if auto_load != 0 {
        return pa1::exit_screen(c, fe);
    }
    pa1::show_done(c, fe, pa1::TEXT_LOAD_DONE, 6)
}
pub fn mem_card_ui_on_load_done_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_load_done_a_entry)
}

fn mem_card_ui_on_load_done_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_load_done(c)?))
}

/// `MemCardUI_ConfirmOverwrite` (0x1d68e8, `cFEMemCard_callbackConfirmOverwrite`): the selected
/// slot's name (written into scratch by the card's slot-name method) goes into the localized
/// "overwrite file" text, shown as popup 1 (Yes/No, the second button selected).
pub fn mem_card_ui_confirm_overwrite(c: &mut Cpu) -> R<u64> {
    let buffer = pa1::new_temp_string(c, pa1::NAME_STRING_SIZE)?;
    let app = gpw(c, pa1::APP_GP);
    let manager = call(c, pa1::GET_MC_MANAGER, &[app])?;
    lend(c, 0x50, |c, name| -> R<()> {
        let card = rd(c, manager, pa1::MC_CARD);
        let slot = rd(c, manager, pa1::MC_SLOT);
        vcall(c, card, 0, pa1::CARD_SLOT_NAME, &[slot, sx(name), card])?;
        let text = pa1::locale_string(c, pa1::TEXT_OVERWRITE_FILE, 0)?;
        call(c, pa1::USTR_SPRINTF, &[buffer, text, sx(name)])?;
        Ok(())
    })?;
    let fe = pa1::fe_instance(c);
    wr(c, fe, pa1::FE_POPUP_TYPE, 1);
    let shown = pa1::get_popup(c, fe, buffer, 0, 1)?;
    pa1::free_temp(c, buffer, shown)
}
pub fn mem_card_ui_confirm_overwrite_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_confirm_overwrite_a_entry)
}

fn mem_card_ui_confirm_overwrite_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_confirm_overwrite(c)?))
}

/// `MemCardStateBase_ShowCreateEditMsg` (0x1d69e0): the localized "create/edit" text is copied
/// into a fresh buffer and shown as popup 2 (Yes/No), then the popup's default button is set to 1.
pub fn mem_card_state_base_show_create_edit_msg(c: &mut Cpu) -> R<u64> {
    let buffer = pa1::new_temp_string(c, pa1::TEMP_STRING_SIZE)?;
    let text = pa1::locale_string(c, pa1::TEXT_CREATE_EDIT, 0)?;
    call(c, pa1::USTR_COPY, &[buffer, text])?;
    let fe = pa1::fe_instance(c);
    wr(c, fe, pa1::FE_POPUP_TYPE, 2);
    pa1::get_popup(c, fe, buffer, 0, 0)?;
    let fe = pa1::fe_instance(c);
    let popup = rd(c, fe, pa1::FE_POPUP);
    let last = pa1::set_default_button(c, popup, 1)?;
    pa1::free_temp(c, buffer, last)
}
pub fn mem_card_state_base_show_create_edit_msg_a(c: &mut Cpu) {
    adapt(c, mem_card_state_base_show_create_edit_msg_a_entry)
}

fn mem_card_state_base_show_create_edit_msg_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_state_base_show_create_edit_msg(c)?))
}

/// `MemCardUI_OnLoadFailed` (0x1d6ad0, `cFEMemCard_callbackLoadFailed`): the device's name goes
/// into the localized "load failed" text, shown as popup 0xa with one "Continue" button.
pub fn mem_card_ui_on_load_failed(c: &mut Cpu) -> R<u64> {
    let app = gpw(c, pa1::APP_GP);
    let manager = call(c, pa1::GET_MC_MANAGER, &[app])?;
    let buffer = pa1::new_temp_string(c, pa1::TEMP_STRING_SIZE)?;
    lend(c, 0x200, |c, name| -> R<()> {
        let device = rd(c, manager, pa1::MC_DEVICE);
        call(c, pa1::DEVICE_NUMBER_STRING, &[manager, sx(name), device])?;
        let text = pa1::locale_string(c, pa1::TEXT_LOAD_FAILED, 0)?;
        call(c, pa1::USTR_SPRINTF, &[buffer, text, sx(name)])?;
        Ok(())
    })?;
    let fe = pa1::fe_instance(c);
    wr(c, fe, pa1::FE_POPUP_TYPE, 0xa);
    pa1::get_popup(c, fe, buffer, 1, 0)?;
    let last = pa1::button_text(c, pa1::TEXT_CONTINUE, true, 0)?;
    pa1::free_temp(c, buffer, last)
}
pub fn mem_card_ui_on_load_failed_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_load_failed_a_entry)
}

fn mem_card_ui_on_load_failed_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_load_failed(c)?))
}

/// `MemCardUI_OnSaveFailed` (0x1d6c28, `cFEMemCard_callbackSaveFailed`): as the load failure,
/// with popup type 0xb stored before the device name is formatted and the "save failed" text.
pub fn mem_card_ui_on_save_failed(c: &mut Cpu) -> R<u64> {
    let app = gpw(c, pa1::APP_GP);
    let manager = call(c, pa1::GET_MC_MANAGER, &[app])?;
    let buffer = pa1::new_temp_string(c, pa1::TEMP_STRING_SIZE)?;
    let fe = pa1::fe_instance(c);
    wr(c, fe, pa1::FE_POPUP_TYPE, 0xb);
    lend(c, 0x200, |c, name| -> R<()> {
        let device = rd(c, manager, pa1::MC_DEVICE);
        call(c, pa1::DEVICE_NUMBER_STRING, &[manager, sx(name), device])?;
        let text = pa1::locale_string(c, pa1::TEXT_SAVE_FAILED, 0)?;
        call(c, pa1::USTR_SPRINTF, &[buffer, text, sx(name)])?;
        Ok(())
    })?;
    let fe = pa1::fe_instance(c);
    pa1::get_popup(c, fe, buffer, 1, 0)?;
    let last = pa1::button_text(c, pa1::TEXT_CONTINUE, true, 0)?;
    pa1::free_temp(c, buffer, last)
}
pub fn mem_card_ui_on_save_failed_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_save_failed_a_entry)
}

fn mem_card_ui_on_save_failed_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_save_failed(c)?))
}

/// `MemCardUI_OnCardNotDetected` (0x1d6d88, `cFEMemCard_callbackConfirmNoCards`): the device's
/// name goes into the localized "not detected" text and popup type 9 is stored. When the manager
/// has its save or delete flag set, or `callbackIsLoadPressed` answers non-zero, the popup has
/// one "Continue" button; otherwise it has "Retry" (default) and "Cancel".
pub fn mem_card_ui_on_card_not_detected(c: &mut Cpu) -> R<u64> {
    let app = gpw(c, pa1::APP_GP);
    let manager = call(c, pa1::GET_MC_MANAGER, &[app])?;
    let buffer = pa1::new_temp_string(c, pa1::TEMP_STRING_SIZE)?;
    let fe = lend(c, 0x200, |c, name| -> R<u64> {
        let device = rd(c, manager, pa1::MC_DEVICE);
        call(c, pa1::DEVICE_NUMBER_STRING, &[manager, sx(name), device])?;
        let text = pa1::locale_string(c, pa1::TEXT_NOT_DETECTED, 0)?;
        call(c, pa1::USTR_SPRINTF, &[buffer, text, sx(name)])?;
        let fe = pa1::fe_instance(c);
        wr(c, fe, pa1::FE_POPUP_TYPE, 9);
        Ok(fe)
    })?;
    let can_continue = if rd(c, manager, pa1::MC_SAVE) != 0 {
        true
    } else if rd(c, manager, pa1::MC_DELETE) != 0 {
        true
    } else {
        let callback = rd(c, manager, pa1::MC_IS_LOAD_PRESSED) as u32;
        call(c, callback, &[fe])? != 0
    };
    let fe = pa1::fe_instance(c);
    let last = if can_continue {
        pa1::get_popup(c, fe, buffer, 1, 0)?;
        pa1::button_text(c, pa1::TEXT_CONTINUE, false, 0)?
    } else {
        pa1::get_popup(c, fe, buffer, 0, 0)?;
        pa1::button_text(c, pa1::TEXT_RETRY, false, 1)?;
        let fe = pa1::fe_instance(c);
        let popup = rd(c, fe, pa1::FE_POPUP);
        pa1::set_default_button(c, popup, 1)?;
        pa1::button_text(c, pa1::TEXT_CANCEL, true, 0)?
    };
    pa1::free_temp(c, buffer, last)
}
pub fn mem_card_ui_on_card_not_detected_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_card_not_detected_a_entry)
}

fn mem_card_ui_on_card_not_detected_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_card_not_detected(c)?))
}

/// `MemCardUI_OnSaveCorrupt` (0x1d7010, `cFEMemCard_callbackFileCorrupt`): the device's name goes
/// into the localized "game corrupt" text (the selected slot's name is written to a second
/// scratch buffer that nothing reads), popup type 0xc, shown with one "Continue" button and the
/// pass-update flag.
pub fn mem_card_ui_on_save_corrupt(c: &mut Cpu) -> R<u64> {
    let app = gpw(c, pa1::APP_GP);
    let manager = call(c, pa1::GET_MC_MANAGER, &[app])?;
    let buffer = pa1::new_temp_string(c, pa1::TEMP_STRING_SIZE)?;
    lend(c, 0x400, |c, names| -> R<()> {
        let device = rd(c, manager, pa1::MC_DEVICE);
        call(c, pa1::DEVICE_NUMBER_STRING, &[manager, sx(names), device])?;
        let card = rd(c, manager, pa1::MC_CARD);
        let slot = rd(c, manager, pa1::MC_SLOT);
        let slot_name = sx(names.wrapping_add(0x200));
        vcall(c, card, 0, pa1::CARD_SLOT_NAME, &[slot, slot_name, card])?;
        let fe = pa1::fe_instance(c);
        wr(c, fe, pa1::FE_POPUP_TYPE, 0xc);
        let text = pa1::locale_string(c, pa1::TEXT_GAME_CORRUPT, fe)?;
        call(c, pa1::USTR_SPRINTF, &[buffer, text, sx(names)])?;
        Ok(())
    })?;
    let fe = pa1::fe_instance(c);
    pa1::get_popup(c, fe, buffer, 1, 1)?;
    let last = pa1::button_text(c, pa1::TEXT_CONTINUE, true, 0)?;
    pa1::free_temp(c, buffer, last)
}
pub fn mem_card_ui_on_save_corrupt_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_save_corrupt_a_entry)
}

fn mem_card_ui_on_save_corrupt_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_save_corrupt(c)?))
}

// =============================================================================================
// Part pa2.

// ---------------------------------------------------------------------------------------------
// Part A2: the `MemCardUI` memory-card callbacks from `ShowCorruptSave` to `CheckCardsPresent`,
// `ShowFileDisplay` and the ten tiny `cFEMemCard` field getters/flag takers.
//
// The callbacks work on `cFEMemCard::mInstance` (`gp - 0x10c8`), `SSXApp` (`gp - 0x848`) and the
// card manager `cSSXApp_getMCManager(SSXApp)`. All of them are `void f(void)`: nothing is passed
// in, and the old bodies leave in `v0` what their last call (or last load/constant) left.

/// Layouts, addresses and the shared steps of the memory-card UI callbacks.
mod pa2 {
    use super::*;

    // gp-relative globals.
    /// `cFEMemCard::mInstance`.
    pub const FE_INSTANCE: i32 = -0x10c8;
    /// `SSXApp`.
    pub const APP_INSTANCE: i32 = -0x848;

    // cFEMemCard fields (`include/fe/fememcard.h`).
    pub const POPUP_TYPE: u32 = 0x19c;
    pub const IS_PROCESSING: u32 = 0x1a8;
    pub const STATE: u32 = 0x1c0;
    pub const IS_SAVE_PRESSED: u32 = 0x1dc;
    pub const IS_DELETE_PRESSED: u32 = 0x1e0;
    pub const IS_CANCEL_PRESSED: u32 = 0x1e4;
    pub const IS_FORMAT_PRESSED: u32 = 0x1e8;
    pub const IS_RETRY_PRESSED: u32 = 0x1ec;
    pub const IS_OVERWRITE_OK: u32 = 0x1f0;
    pub const IS_LOAD_PRESSED: u32 = 0x1f4;
    pub const DO_NEXT_MEMCARD: u32 = 0x1f8;
    pub const DO_PREV_MEMCARD: u32 = 0x1fc;
    pub const AUTO_LOAD_ON: u32 = 0x204;
    pub const AUTO_SAVE_ON: u32 = 0x208;
    pub const SCREEN_STATUS: u32 = 0x214;
    pub const STATUS_POPUP: u32 = 0x218;

    // cFEMemCard vtable slots (byte offsets behind `+8`).
    pub const FE_VT_TRIGGER_DISPLAY_STATE: u32 = 0x118;
    pub const FE_VT_GET_POPUP: u32 = 0x120;
    pub const FE_VT_CANCEL: u32 = 0x148;

    // cFEPopupConfirm vtable slots.
    pub const POPUP_VT_SET_DEFAULT_BUTTON: u32 = 0xc8;
    pub const POPUP_VT_SET_BUTTON_TEXT: u32 = 0xd0;

    // cFEMemCard::mState values, mScreenStatus values, mPopupType values.
    pub const STATE_CHECKING: u64 = 1;
    pub const STATE_DELETING: u64 = 4;
    pub const STATE_DONE: u64 = 6;
    pub const DISPLAY_OFF: u64 = 1;
    pub const DISPLAY_FILES: u64 = 2;
    pub const DISPLAY_ON: u64 = 3;
    pub const POP_DELETE: u64 = 3;
    pub const POP_DELETE_DONE: u64 = 7;
    pub const POP_DELETE_FAIL: u64 = 8;
    pub const POP_CORRUPT_DELETE: u64 = 13;
    pub const POP_FORMAT: u64 = 14;
    pub const POP_FORMAT_DONE: u64 = 16;
    pub const POP_FORMAT_FAIL: u64 = 17;
    pub const POP_INVALID: u64 = 18;
    pub const POP_FREE_SPACE: u64 = 19;
    pub const POP_FILE_EXISTS: u64 = 23;
    pub const POP_CARD_CHANGED: u64 = 24;

    // SSXApp: its text database (cUILocaleInterface) at `+0x8c`; slot 4 of its table (`+0x20`
    // delta, `+0x24` function) is `getStringByHash`.
    pub const APP_LOCALE: u32 = 0x8c;
    pub const LOCALE_TABLE: u32 = 0x04;
    pub const LOCALE_VT_FIND: u32 = 0x20;

    // cMCOverlayManager: fields, its state machine's table (`+0x748`, slot 8 sets the state) and
    // the card object (`+0x434`, vtable at its `+0`).
    pub const FILE_CURSOR: u32 = 0xf8;
    pub const MAX_DEVICES: u32 = 0x424;
    pub const SELECTED_DEVICE: u32 = 0x428;
    pub const MC_CARD: u32 = 0x434;
    pub const MC_STATE_MACHINE: u32 = 0x748;
    pub const MC_VT_SET_STATE: u32 = 0x08;
    pub const MC_CHECK_CARDS_WAIT: u64 = 0x02;
    pub const MC_LOAD_FAILED: u64 = 0x24;
    pub const MC_INIT_CARDS_CHECK: u64 = 0x31;
    pub const MC_INIT_FILE_CHECK_DEVICE: u64 = 0x36;

    // cMemCard vtable slots (byte offsets behind the object's `+0`).
    pub const CARD_VT_GET_NUM_FILES: u32 = 0x68;
    pub const CARD_VT_GET_TITLE_STRING: u32 = 0x70;
    pub const CARD_VT_SPACE_REQUIRED: u32 = 0xb8;
    pub const CARD_VT_IS_AVAILABLE: u32 = 0x1a0;
    pub const CARD_VT_IS_AVAILABLE_1: u32 = 0x1a8;

    // Guest functions that stay address bridges.
    pub const GET_MC_MANAGER: u32 = 0x0022_7f80;
    pub const OPERATOR_NEW_TAG: u32 = 0x0031_7e30;
    pub const MEM_FREE: u32 = 0x0031_7e98;
    pub const GET_DEVICE_NUMBER_STRING: u32 = 0x0024_1dc8;
    pub const SPRINTF1: u32 = 0x002c_26d0;
    pub const STRCPY1: u32 = 0x002c_2508;
    pub const SELECT_DEVICE: u32 = 0x0023_fb18;
    pub const SET_SELECTED_DEVICE: u32 = 0x0023_fae0;
    pub const HIGHLIGHT_NEXT_DEVICE: u32 = 0x0024_1400;
    pub const SET_ACTION: u32 = 0x0023_d570;
    pub const SET_WRAPPED_STRING: u32 = 0x003a_0d00;

    // Allocation: `operator_new_tag(size, "Temp String", 0x100, 0)`.
    pub const TEMP_STRING_TAG: u32 = la(0x0046_0000, -0x1d60);
    pub const TEMP_STRING_ALIGN: u64 = 0x100;
    pub const TEMP_STRING_SIZE: u64 = 0x7d0;
    pub const NAME_STRING_SIZE: u64 = 0x640;

    // Scratch sizes of the old frames: the bytes below the saved registers (the device or slot
    // name buffer; `OnNotEnoughSpace2` also has its 0x640-byte message buffer in front).
    pub const NAME_BUFFER: u32 = 0x200;
    pub const MESSAGE_AND_NAME_BUFFER: u32 = 0x660;
    pub const NAME_AFTER_MESSAGE: u32 = 0x640;

    // Text ids (`StrHash` of the string at the address).
    pub const TEXT_CORRUPT_SAVE: u32 = la(0x0046_0000, 0x7800);
    pub const TEXT_FORMAT_CARD: u32 = la(0x0046_0000, 0x4330);
    pub const TEXT_FORMAT_COMPLETE: u32 = la(0x0046_0000, 0x7818);
    pub const TEXT_FORMAT_FAILED: u32 = la(0x0046_0000, 0x44f0);
    pub const TEXT_CONFIRM_DELETE: u32 = la(0x0046_0000, 0x7830);
    pub const TEXT_NOT_DETECTED: u32 = la(0x0046_0000, 0x44d8);
    pub const TEXT_TOO_BIG: u32 = la(0x0046_0000, 0x7848);
    pub const TEXT_NAME_EXISTS: u32 = la(0x0046_0000, 0x7860);
    pub const TEXT_DIFFERENT_CARD: u32 = la(0x0046_0000, 0x7878);
    pub const TEXT_DELETE_DONE: u32 = la(0x0046_0000, 0x7898);
    pub const TEXT_DELETE_FAILED: u32 = la(0x0046_0000, 0x4640);
    pub const TEXT_NO_CARDS: u32 = la(0x0046_0000, 0x78c8);
    pub const TEXT_CONTINUE: u32 = la(0x0046_0000, -0x820);
    pub const TEXT_RETRY: u32 = la(0x0046_0000, -0x2328);
    pub const TEXT_CANCEL: u32 = la(0x0046_0000, 0x2c88);
    /// The name of the screen's "text box message" object.
    pub const TEXT_BOX_NAME: u32 = la(0x0046_0000, 0x78b0);

    /// `cFEMemCard::mInstance`, read now.
    pub fn fe(c: &mut Cpu) -> u64 {
        gpw(c, FE_INSTANCE)
    }

    /// `cSSXApp_getMCManager(SSXApp)`: the card manager.
    pub fn get_manager(c: &mut Cpu) -> R<u64> {
        let app = gpw(c, APP_INSTANCE);
        call(c, GET_MC_MANAGER, &[app])
    }

    /// `operator_new_tag(size, "Temp String", 0x100, 0)`: a text buffer (or 0).
    pub fn new_temp_string(c: &mut Cpu, size: u64) -> R<u64> {
        call(
            c,
            OPERATOR_NEW_TAG,
            &[size, TEMP_STRING_TAG as u64, TEMP_STRING_ALIGN, 0],
        )
    }

    /// `if (buffer != 0) cMemMan_free(buffer)`: returns the `v0` the code leaves, the free call's
    /// answer or `v0` when there was nothing to free.
    pub fn free_temp_string(c: &mut Cpu, buffer: u64, v0: u64) -> R<u64> {
        if buffer != 0 {
            call(c, MEM_FREE, &[buffer])
        } else {
            Ok(v0)
        }
    }

    /// `cMCOverlayManager_getDeviceNumberString(manager, out, manager->mSelectedDevice)`.
    pub fn device_name(c: &mut Cpu, manager: u64, out: u64) -> R<u64> {
        let device = rd(c, manager, SELECTED_DEVICE);
        call(c, GET_DEVICE_NUMBER_STRING, &[manager, out, device])
    }

    /// `manager->SetState(state)`: the state machine's table sits at `manager + 0x748`.
    pub fn set_state(c: &mut Cpu, manager: u64, state: u64) -> R<u64> {
        vcall(c, manager, MC_STATE_MACHINE, MC_VT_SET_STATE, &[state])
    }

    /// The text database a lookup runs on: the receiver (`SSXApp->FELocale` plus the slot's
    /// `this` delta) and its table, both read before the `StrHash` call as the callers did.
    pub struct Locale {
        receiver: u64,
        table: u32,
    }

    pub fn locale(c: &mut Cpu, app: u64) -> Locale {
        let object = rd(c, app, APP_LOCALE);
        let table = rd(c, object, LOCALE_TABLE) as u32;
        let delta = c.lh(table.wrapping_add(LOCALE_VT_FIND)) as u32;
        Locale {
            receiver: add32(object, delta),
            table,
        }
    }

    /// `locale->getStringByHash(StrHash(name))`: the function pointer is read after the hash
    /// call; the lanes are `(receiver, hash)`.
    pub fn find_text(c: &mut Cpu, locale: &Locale, name: u32) -> R<u64> {
        let hash = call(c, STR_HASH, &[name as u64])?;
        let target = c.lw(locale.table.wrapping_add(LOCALE_VT_FIND + 4)) as u32;
        call(c, target, &[locale.receiver, hash])
    }

    /// The text for the id string at `name`, looked up in `SSXApp`'s text database.
    pub fn lookup_text(c: &mut Cpu, name: u32) -> R<u64> {
        let app = gpw(c, APP_INSTANCE);
        let locale = locale(c, app);
        find_text(c, &locale, name)
    }

    /// `fe->getPopup(text, single, 0, t0, selected, 0)`: the lanes are `(this, text, single, 0,
    /// t0, selected, 0)`.
    pub fn get_popup(
        c: &mut Cpu,
        fe: u64,
        text: u64,
        single: u64,
        t0: u64,
        selected: u64,
    ) -> R<u64> {
        wcall(c, fe, FE_VT_GET_POPUP, &[text, single, 0, t0, selected, 0])
    }

    /// `fe->mStatusPopup->setDefaultButton(flag)`: the popup stays live in `a2`.
    pub fn set_default_button(c: &mut Cpu, flag: u64) -> R<u64> {
        let fe = gpw(c, FE_INSTANCE);
        let popup = rd(c, fe, STATUS_POPUP);
        wcall(c, popup, POPUP_VT_SET_DEFAULT_BUTTON, &[flag, popup])
    }

    /// `fe->mStatusPopup->setButtonText(text, option)` for the text a lookup just returned; the
    /// popup is also live in `a3`.
    pub fn set_button_text(c: &mut Cpu, text: u64, option: u64) -> R<u64> {
        let fe = gpw(c, FE_INSTANCE);
        let popup = rd(c, fe, STATUS_POPUP);
        wcall(c, popup, POPUP_VT_SET_BUTTON_TEXT, &[text, option, popup])
    }

    /// `fe->mStatusPopup->setButtonText(getStringByHash(StrHash(name)), option)` with the popup's
    /// and the text database's table reads done before the `StrHash` call (the function pointers
    /// after their preceding calls). The lanes are `(popup receiver, text, option)`.
    pub fn button_text_by_name(c: &mut Cpu, name: u32, option: u64) -> R<u64> {
        let fe = gpw(c, FE_INSTANCE);
        let app = gpw(c, APP_INSTANCE);
        let popup = rd(c, fe, STATUS_POPUP);
        let locale = locale(c, app);
        let table = rd(c, popup, VTABLE) as u32;
        let delta = c.lh(table.wrapping_add(POPUP_VT_SET_BUTTON_TEXT)) as u32;
        let receiver = add32(popup, delta);
        let text = find_text(c, &locale, name)?;
        let target = c.lw(table.wrapping_add(POPUP_VT_SET_BUTTON_TEXT + 4)) as u32;
        call(c, target, &[receiver, text, option])
    }

    /// `if (fe->mScreenStatus != mode) { fe->mScreenStatus = mode; fe->triggerDisplayState(mode); }`.
    /// The state object stays live in `a2` at the call. `None` when nothing was triggered.
    pub fn set_display_state(c: &mut Cpu, fe: u64, mode: u64) -> R<Option<u64>> {
        if rd(c, fe, SCREEN_STATUS) == mode {
            return Ok(None);
        }
        wr(c, fe, SCREEN_STATUS, mode);
        wcall(c, fe, FE_VT_TRIGGER_DISPLAY_STATE, &[mode, fe]).map(Some)
    }

    /// The "no cards" text into the screen's text box message object (found by name) and made
    /// visible; the temporary buffer is freed. Returns the `v0` the code leaves.
    pub fn show_no_cards_text(c: &mut Cpu) -> R<u64> {
        let fe = gpw(c, FE_INSTANCE);
        let object = find_named(c, fe, TEXT_BOX_NAME as u64)?;
        if object == 0 {
            return Ok(object);
        }
        let buffer = new_temp_string(c, TEMP_STRING_SIZE)?;
        let text = lookup_text(c, TEXT_NO_CARDS)?;
        call(c, STRCPY1, &[buffer, text])?;
        call(c, SET_WRAPPED_STRING, &[object, buffer])?;
        let v0 = wcall(c, object, SET_VISIBLE, &[1])?;
        free_temp_string(c, buffer, v0)
    }

    /// `fe->field` of `cFEMemCard::mInstance`.
    pub fn field(c: &mut Cpu, offset: u32) -> u64 {
        let fe = gpw(c, FE_INSTANCE);
        rd(c, fe, offset)
    }

    /// Returns `fe->field` and clears it.
    pub fn take_flag(c: &mut Cpu, offset: u32) -> u64 {
        let fe = gpw(c, FE_INSTANCE);
        let value = rd(c, fe, offset);
        wr(c, fe, offset, 0);
        value
    }
}

/// `MemCardUI_ShowCorruptSave` (0x1d7190): the selected save is corrupt. Asks Yes/No (No selected)
/// with `kT_MEMCorruptSavePS2` formatted with the card's name; popup type "corrupt delete".
pub fn mem_card_ui_show_corrupt_save(c: &mut Cpu) -> R<u64> {
    lend(c, pa2::NAME_BUFFER, |c, name| {
        let name = sx(name);
        let manager = pa2::get_manager(c)?;
        let buffer = pa2::new_temp_string(c, pa2::TEMP_STRING_SIZE)?;
        pa2::device_name(c, manager, name)?;
        let fe = pa2::fe(c);
        wr(c, fe, pa2::POPUP_TYPE, pa2::POP_CORRUPT_DELETE);
        let format = pa2::lookup_text(c, pa2::TEXT_CORRUPT_SAVE)?;
        call(c, pa2::SPRINTF1, &[buffer, format, name])?;
        let fe = pa2::fe(c);
        pa2::get_popup(c, fe, buffer, 0, 0, 1)?;
        let v0 = pa2::set_default_button(c, 1)?;
        pa2::free_temp_string(c, buffer, v0)
    })
}
pub fn mem_card_ui_show_corrupt_save_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_show_corrupt_save_a_entry)
}

fn mem_card_ui_show_corrupt_save_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_show_corrupt_save(c)?))
}

/// `MemCardUI_OnLoadAborted` (0x1d72a8): the load was cancelled. Cancels the front end, clears
/// its cancel flag, puts the card manager into its "load failed" state and sets its action 0.
pub fn mem_card_ui_on_load_aborted(c: &mut Cpu) -> R<u64> {
    let fe = pa2::fe(c);
    vcall(c, fe, VTABLE, pa2::FE_VT_CANCEL, &[fe])?;
    let fe = pa2::fe(c);
    let app = gpw(c, pa2::APP_INSTANCE);
    wr(c, fe, pa2::IS_CANCEL_PRESSED, 0);
    let manager = call(c, pa2::GET_MC_MANAGER, &[app])?;
    pa2::set_state(c, manager, pa2::MC_LOAD_FAILED)?;
    call(c, pa2::SET_ACTION, &[manager, 0])
}
pub fn mem_card_ui_on_load_aborted_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_load_aborted_a_entry)
}

fn mem_card_ui_on_load_aborted_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_load_aborted(c)?))
}

/// `MemCardUI_ConfirmFormat` (0x1d7318): the card is unformatted. Asks Yes/No (No selected) with
/// `kT_MEMFormatCardPS2` formatted with the card's name; popup type "format".
pub fn mem_card_ui_confirm_format(c: &mut Cpu) -> R<u64> {
    lend(c, pa2::NAME_BUFFER, |c, name| {
        let name = sx(name);
        let buffer = pa2::new_temp_string(c, pa2::TEMP_STRING_SIZE)?;
        let manager = pa2::get_manager(c)?;
        pa2::device_name(c, manager, name)?;
        let format = pa2::lookup_text(c, pa2::TEXT_FORMAT_CARD)?;
        call(c, pa2::SPRINTF1, &[buffer, format, name])?;
        let fe = pa2::fe(c);
        wr(c, fe, pa2::POPUP_TYPE, pa2::POP_FORMAT);
        pa2::get_popup(c, fe, buffer, 0, 0, 1)?;
        let v0 = pa2::set_default_button(c, 1)?;
        pa2::free_temp_string(c, buffer, v0)
    })
}
pub fn mem_card_ui_confirm_format_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_confirm_format_a_entry)
}

fn mem_card_ui_confirm_format_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_confirm_format(c)?))
}

/// `MemCardUI_OnFormatDone` (0x1d7420): the card was formatted. Shows `kT_MEMOVFormatComplete` as
/// a single "Continue" option; popup type "format done".
pub fn mem_card_ui_on_format_done(c: &mut Cpu) -> R<u64> {
    let buffer = pa2::new_temp_string(c, pa2::TEMP_STRING_SIZE)?;
    pa2::get_manager(c)?;
    let message = pa2::lookup_text(c, pa2::TEXT_FORMAT_COMPLETE)?;
    call(c, pa2::STRCPY1, &[buffer, message])?;
    let fe = pa2::fe(c);
    wr(c, fe, pa2::POPUP_TYPE, pa2::POP_FORMAT_DONE);
    pa2::get_popup(c, fe, buffer, 1, 0, 0)?;
    let text = pa2::lookup_text(c, pa2::TEXT_CONTINUE)?;
    let v0 = pa2::set_button_text(c, text, 0)?;
    pa2::free_temp_string(c, buffer, v0)
}
pub fn mem_card_ui_on_format_done_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_format_done_a_entry)
}

fn mem_card_ui_on_format_done_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_format_done(c)?))
}

/// `MemCardUI_OnFormatFailed` (0x1d7548): formatting failed. Shows `kT_MEMFEFormatFailed` with
/// the card's name as a single "Continue" option; popup type "format fail".
pub fn mem_card_ui_on_format_failed(c: &mut Cpu) -> R<u64> {
    lend(c, pa2::NAME_BUFFER, |c, name| {
        let name = sx(name);
        let buffer = pa2::new_temp_string(c, pa2::TEMP_STRING_SIZE)?;
        let manager = pa2::get_manager(c)?;
        pa2::device_name(c, manager, name)?;
        let format = pa2::lookup_text(c, pa2::TEXT_FORMAT_FAILED)?;
        call(c, pa2::SPRINTF1, &[buffer, format, name])?;
        let fe = pa2::fe(c);
        wr(c, fe, pa2::POPUP_TYPE, pa2::POP_FORMAT_FAIL);
        pa2::get_popup(c, fe, buffer, 1, 0, 0)?;
        let text = pa2::lookup_text(c, pa2::TEXT_CONTINUE)?;
        let v0 = pa2::set_button_text(c, text, 0)?;
        pa2::free_temp_string(c, buffer, v0)
    })
}
pub fn mem_card_ui_on_format_failed_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_format_failed_a_entry)
}

fn mem_card_ui_on_format_failed_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_format_failed(c)?))
}

/// `MemCardUI_ConfirmDelete` (0x1d7688): with saves on the card, asks Yes/No (No selected) whether
/// to delete the selected one (`kT_MEMConfirmDeletePS2` with its title, popup type "delete").
/// With none, a delete in progress (state 4) clears its delete-pressed and processing flags;
/// `v0` is then the state word.
pub fn mem_card_ui_confirm_delete(c: &mut Cpu) -> R<u64> {
    let manager = pa2::get_manager(c)?;
    let card = rd(c, manager, pa2::MC_CARD);
    let files = vcall(c, card, 0, pa2::CARD_VT_GET_NUM_FILES, &[card])?;
    if (files as i64) <= 0 {
        let fe = pa2::fe(c);
        let state = rd(c, fe, pa2::STATE);
        if state == pa2::STATE_DELETING {
            wr(c, fe, pa2::IS_DELETE_PRESSED, 0);
            wr(c, fe, pa2::IS_PROCESSING, 0);
        }
        return Ok(state);
    }
    lend(c, pa2::NAME_BUFFER, |c, name| {
        let name = sx(name);
        let buffer = pa2::new_temp_string(c, pa2::TEMP_STRING_SIZE)?;
        let fe = pa2::fe(c);
        wr(c, fe, pa2::POPUP_TYPE, pa2::POP_DELETE);
        let card = rd(c, manager, pa2::MC_CARD);
        let slot = rd(c, manager, pa2::FILE_CURSOR);
        vcall(
            c,
            card,
            0,
            pa2::CARD_VT_GET_TITLE_STRING,
            &[slot, name, card],
        )?;
        let format = pa2::lookup_text(c, pa2::TEXT_CONFIRM_DELETE)?;
        call(c, pa2::SPRINTF1, &[buffer, format, name])?;
        let fe = pa2::fe(c);
        pa2::get_popup(c, fe, buffer, 0, 0, 1)?;
        let v0 = pa2::set_default_button(c, 1)?;
        pa2::free_temp_string(c, buffer, v0)
    })
}
pub fn mem_card_ui_confirm_delete_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_confirm_delete_a_entry)
}

fn mem_card_ui_confirm_delete_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_confirm_delete(c)?))
}

/// `MemCardUI_OnCardNotDetected2` (0x1d77e8): no card. Shows `kT_MEMOVNotDetectedPS2` with the
/// card's name as a two-option popup labelled "Retry" (0) and "Cancel" (1); popup type "invalid".
pub fn mem_card_ui_on_card_not_detected2(c: &mut Cpu) -> R<u64> {
    lend(c, pa2::NAME_BUFFER, |c, name| {
        let name = sx(name);
        let manager = pa2::get_manager(c)?;
        let buffer = pa2::new_temp_string(c, pa2::TEMP_STRING_SIZE)?;
        pa2::device_name(c, manager, name)?;
        let format = pa2::lookup_text(c, pa2::TEXT_NOT_DETECTED)?;
        call(c, pa2::SPRINTF1, &[buffer, format, name])?;
        let fe = pa2::fe(c);
        wr(c, fe, pa2::POPUP_TYPE, pa2::POP_INVALID);
        pa2::get_popup(c, fe, buffer, 0, 0, 0)?;
        pa2::button_text_by_name(c, pa2::TEXT_RETRY, 0)?;
        let v0 = pa2::button_text_by_name(c, pa2::TEXT_CANCEL, 1)?;
        pa2::free_temp_string(c, buffer, v0)
    })
}
pub fn mem_card_ui_on_card_not_detected2_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_card_not_detected2_a_entry)
}

fn mem_card_ui_on_card_not_detected2_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_card_not_detected2(c)?))
}

/// `MemCardUI_OnNotEnoughSpace` (0x1d7998): the save does not fit. Shows `kT_MEMFETooBigPS2` with
/// the card's name and the space the save needs (the card's slot 0xb8) as a single "Continue"
/// option; popup type "free space".
pub fn mem_card_ui_on_not_enough_space(c: &mut Cpu) -> R<u64> {
    lend(c, pa2::NAME_BUFFER, |c, name| {
        let name = sx(name);
        let manager = pa2::get_manager(c)?;
        let buffer = pa2::new_temp_string(c, pa2::TEMP_STRING_SIZE)?;
        let fe = pa2::fe(c);
        wr(c, fe, pa2::POPUP_TYPE, pa2::POP_FREE_SPACE);
        pa2::device_name(c, manager, name)?;
        let format = pa2::lookup_text(c, pa2::TEXT_TOO_BIG)?;
        let card = rd(c, manager, pa2::MC_CARD);
        let space = vcall(c, card, 0, pa2::CARD_VT_SPACE_REQUIRED, &[card])?;
        call(c, pa2::SPRINTF1, &[buffer, format, name, space])?;
        let fe = pa2::fe(c);
        pa2::get_popup(c, fe, buffer, 1, 3, 1)?;
        let v0 = pa2::button_text_by_name(c, pa2::TEXT_CONTINUE, 0)?;
        pa2::free_temp_string(c, buffer, v0)
    })
}
pub fn mem_card_ui_on_not_enough_space_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_not_enough_space_a_entry)
}

fn mem_card_ui_on_not_enough_space_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_not_enough_space(c)?))
}

/// `MemCardUI_OnNotEnoughSpace2` (0x1d7b18): as `OnNotEnoughSpace`, with the message built in a
/// stack buffer (the card name follows it) instead of a temporary string; nothing to free.
pub fn mem_card_ui_on_not_enough_space2(c: &mut Cpu) -> R<u64> {
    lend(c, pa2::MESSAGE_AND_NAME_BUFFER, |c, base| {
        let message = sx(base);
        let name = sx(base.wrapping_add(pa2::NAME_AFTER_MESSAGE));
        let manager = pa2::get_manager(c)?;
        let fe = pa2::fe(c);
        wr(c, fe, pa2::POPUP_TYPE, pa2::POP_FREE_SPACE);
        pa2::device_name(c, manager, name)?;
        let format = pa2::lookup_text(c, pa2::TEXT_TOO_BIG)?;
        let card = rd(c, manager, pa2::MC_CARD);
        let space = vcall(c, card, 0, pa2::CARD_VT_SPACE_REQUIRED, &[card])?;
        call(c, pa2::SPRINTF1, &[message, format, name, space])?;
        let fe = pa2::fe(c);
        pa2::get_popup(c, fe, message, 1, 3, 1)?;
        pa2::button_text_by_name(c, pa2::TEXT_CONTINUE, 0)
    })
}
pub fn mem_card_ui_on_not_enough_space2_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_not_enough_space2_a_entry)
}

fn mem_card_ui_on_not_enough_space2_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_not_enough_space2(c)?))
}

/// `MemCardUI_OnNameExists` (0x1d7c68): the name is taken. Shows `kT_FENameAlreadyExists` as a
/// single "Continue" option (popup type "file exists"), sets the state to checking and returns 1.
pub fn mem_card_ui_on_name_exists(c: &mut Cpu) -> R<u64> {
    let app = gpw(c, pa2::APP_INSTANCE);
    let fe = pa2::fe(c);
    wr(c, fe, pa2::POPUP_TYPE, pa2::POP_FILE_EXISTS);
    let table = rd(c, fe, VTABLE) as u32;
    let locale = pa2::locale(c, app);
    let delta = c.lh(table.wrapping_add(pa2::FE_VT_GET_POPUP)) as u32;
    let receiver = add32(fe, delta);
    let message = pa2::find_text(c, &locale, pa2::TEXT_NAME_EXISTS)?;
    let target = c.lw(table.wrapping_add(pa2::FE_VT_GET_POPUP + 4)) as u32;
    call(c, target, &[receiver, message, 1, 0, 0, 0, 0])?;
    pa2::button_text_by_name(c, pa2::TEXT_CONTINUE, 0)?;
    let fe = pa2::fe(c);
    wr(c, fe, pa2::STATE, pa2::STATE_CHECKING);
    Ok(1)
}
pub fn mem_card_ui_on_name_exists_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_name_exists_a_entry)
}

fn mem_card_ui_on_name_exists_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_name_exists(c)?))
}

/// `MemCardUI_OnDifferentCard` (0x1d7d70): another card was inserted. Shows
/// `kT_MEMDifferentMemcardPS2` with the card's name as a single "Continue" option (popup type
/// "card changed"), sets the state to checking.
pub fn mem_card_ui_on_different_card(c: &mut Cpu) -> R<u64> {
    lend(c, pa2::NAME_BUFFER, |c, name| {
        let name = sx(name);
        let manager = pa2::get_manager(c)?;
        pa2::device_name(c, manager, name)?;
        let buffer = pa2::new_temp_string(c, pa2::NAME_STRING_SIZE)?;
        let format = pa2::lookup_text(c, pa2::TEXT_DIFFERENT_CARD)?;
        call(c, pa2::SPRINTF1, &[buffer, format, name])?;
        let fe = pa2::fe(c);
        wr(c, fe, pa2::POPUP_TYPE, pa2::POP_CARD_CHANGED);
        pa2::get_popup(c, fe, buffer, 1, 0, 0)?;
        pa2::button_text_by_name(c, pa2::TEXT_CONTINUE, 0)?;
        let fe = pa2::fe(c);
        wr(c, fe, pa2::STATE, pa2::STATE_CHECKING);
        pa2::free_temp_string(c, buffer, 1)
    })
}
pub fn mem_card_ui_on_different_card_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_different_card_a_entry)
}

fn mem_card_ui_on_different_card_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_different_card(c)?))
}

/// `MemCardUI_OnDeleteDone` (0x1d7ed0): the delete finished. Unless an auto-load is on, shows
/// `kT_MEMDeleteSuccess` as a single "Continue" option (popup type "delete done"); a delete in
/// progress (state 4) goes back to checking. Returns 1.
pub fn mem_card_ui_on_delete_done(c: &mut Cpu) -> R<u64> {
    let fe = pa2::fe(c);
    let auto_load = rd(c, fe, pa2::AUTO_LOAD_ON);
    let fe = if auto_load != 0 {
        pa2::fe(c)
    } else {
        let buffer = pa2::new_temp_string(c, pa2::TEMP_STRING_SIZE)?;
        let message = pa2::lookup_text(c, pa2::TEXT_DELETE_DONE)?;
        call(c, pa2::STRCPY1, &[buffer, message])?;
        let fe = pa2::fe(c);
        wr(c, fe, pa2::POPUP_TYPE, pa2::POP_DELETE_DONE);
        pa2::get_popup(c, fe, buffer, 1, 0, 0)?;
        let text = pa2::lookup_text(c, pa2::TEXT_CONTINUE)?;
        let v0 = pa2::set_button_text(c, text, 0)?;
        pa2::free_temp_string(c, buffer, v0)?;
        pa2::fe(c)
    };
    if rd(c, fe, pa2::STATE) == pa2::STATE_DELETING {
        wr(c, fe, pa2::STATE, pa2::STATE_CHECKING);
    }
    Ok(1)
}
pub fn mem_card_ui_on_delete_done_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_delete_done_a_entry)
}

fn mem_card_ui_on_delete_done_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_delete_done(c)?))
}

/// `MemCardUI_OnDeleteFailed` (0x1d8020): the delete failed. Shows `kT_MEMOVDeleteFailedError`
/// with the card's name as a single "Continue" option; popup type "delete fail". Returns 0.
pub fn mem_card_ui_on_delete_failed(c: &mut Cpu) -> R<u64> {
    lend(c, pa2::NAME_BUFFER, |c, name| -> R<u64> {
        let name = sx(name);
        let buffer = pa2::new_temp_string(c, pa2::TEMP_STRING_SIZE)?;
        let manager = pa2::get_manager(c)?;
        pa2::device_name(c, manager, name)?;
        let format = pa2::lookup_text(c, pa2::TEXT_DELETE_FAILED)?;
        call(c, pa2::SPRINTF1, &[buffer, format, name])?;
        let fe = pa2::fe(c);
        wr(c, fe, pa2::POPUP_TYPE, pa2::POP_DELETE_FAIL);
        pa2::get_popup(c, fe, buffer, 1, 0, 0)?;
        let text = pa2::lookup_text(c, pa2::TEXT_CONTINUE)?;
        let v0 = pa2::set_button_text(c, text, 0)?;
        pa2::free_temp_string(c, buffer, v0)?;
        Ok(0)
    })
}
pub fn mem_card_ui_on_delete_failed_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_delete_failed_a_entry)
}

fn mem_card_ui_on_delete_failed_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_delete_failed(c)?))
}

/// `MemCardUI_TryNextSlot` (0x1d8160; `cFEMemCard_callbackCardsChecked`): after a card check, goes
/// on to the next device (state 0x31) while there is one; else back to device 0: when its card is
/// unavailable and an auto-save is on, the front end is done (state 6) and the manager waits
/// (state 2); otherwise it highlights the next device and starts the file check (state 0x36).
pub fn mem_card_ui_try_next_slot(c: &mut Cpu) -> R<u64> {
    let manager = pa2::get_manager(c)?;
    let device = rd(c, manager, pa2::SELECTED_DEVICE);
    let max_devices = rd(c, manager, pa2::MAX_DEVICES);
    let next = addi(device, 1);
    if (next as i64) < (max_devices as i64) {
        call(c, pa2::SELECT_DEVICE, &[manager, next])?;
        return pa2::set_state(c, manager, pa2::MC_INIT_CARDS_CHECK);
    }
    call(c, pa2::SELECT_DEVICE, &[manager, 0])?;
    let card = rd(c, manager, pa2::MC_CARD);
    let available = vcall(c, card, 0, pa2::CARD_VT_IS_AVAILABLE, &[0, card])?;
    if available == 0 {
        let fe = pa2::fe(c);
        if rd(c, fe, pa2::AUTO_SAVE_ON) != 0 {
            wr(c, fe, pa2::STATE, pa2::STATE_DONE);
            return pa2::set_state(c, manager, pa2::MC_CHECK_CARDS_WAIT);
        }
        call(c, pa2::HIGHLIGHT_NEXT_DEVICE, &[manager])?;
    }
    call(c, pa2::SET_SELECTED_DEVICE, &[manager])?;
    pa2::set_state(c, manager, pa2::MC_INIT_FILE_CHECK_DEVICE)
}
pub fn mem_card_ui_try_next_slot_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_try_next_slot_a_entry)
}

fn mem_card_ui_try_next_slot_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_try_next_slot(c)?))
}

/// `MemCardUI_OnNoCards` (0x1d8240; `cFEMemCard_callbackDisplayNoCards`): state checking, the
/// display goes to "off" (once), and the "no cards" text is put into the screen's text box.
pub fn mem_card_ui_on_no_cards(c: &mut Cpu) -> R<u64> {
    let fe = pa2::fe(c);
    wr(c, fe, pa2::STATE, pa2::STATE_CHECKING);
    pa2::set_display_state(c, fe, pa2::DISPLAY_OFF)?;
    pa2::show_no_cards_text(c)
}
pub fn mem_card_ui_on_no_cards_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_on_no_cards_a_entry)
}

fn mem_card_ui_on_no_cards_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_on_no_cards(c)?))
}

/// `MemCardUI_ShowFileDisplay` (0x1d8358): switches the display to "file display" unless it is
/// already there or the state is not 0. `v0` is the word the last test loaded, or the trigger's
/// answer.
pub fn mem_card_ui_show_file_display(c: &mut Cpu) -> R<u64> {
    let fe = pa2::fe(c);
    let status = rd(c, fe, pa2::SCREEN_STATUS);
    if status == pa2::DISPLAY_FILES {
        return Ok(status);
    }
    let state = rd(c, fe, pa2::STATE);
    if state != 0 {
        return Ok(state);
    }
    wr(c, fe, pa2::SCREEN_STATUS, pa2::DISPLAY_FILES);
    wcall(
        c,
        fe,
        pa2::FE_VT_TRIGGER_DISPLAY_STATE,
        &[pa2::DISPLAY_FILES, fe],
    )
}
pub fn mem_card_ui_show_file_display_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_show_file_display_a_entry)
}

fn mem_card_ui_show_file_display_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_show_file_display(c)?))
}

/// `MemCardUI_CheckCardsPresent` (0x1d83a8): state checking and the manager waits (state 2). If
/// the card reports busy (slot 0x1a8 answers nonzero) the display goes to "on"; otherwise to
/// "off" and the "no cards" text is shown.
pub fn mem_card_ui_check_cards_present(c: &mut Cpu) -> R<u64> {
    let manager = pa2::get_manager(c)?;
    let fe = pa2::fe(c);
    wr(c, fe, pa2::STATE, pa2::STATE_CHECKING);
    pa2::set_state(c, manager, pa2::MC_CHECK_CARDS_WAIT)?;
    let card = rd(c, manager, pa2::MC_CARD);
    let busy = vcall(c, card, 0, pa2::CARD_VT_IS_AVAILABLE_1, &[card])?;
    let fe = pa2::fe(c);
    if busy != 0 {
        let status = rd(c, fe, pa2::SCREEN_STATUS);
        if status == pa2::DISPLAY_ON {
            return Ok(status);
        }
        wr(c, fe, pa2::SCREEN_STATUS, pa2::DISPLAY_ON);
        return wcall(
            c,
            fe,
            pa2::FE_VT_TRIGGER_DISPLAY_STATE,
            &[pa2::DISPLAY_ON, fe],
        );
    }
    pa2::set_display_state(c, fe, pa2::DISPLAY_OFF)?;
    pa2::show_no_cards_text(c)
}
pub fn mem_card_ui_check_cards_present_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_check_cards_present_a_entry)
}

fn mem_card_ui_check_cards_present_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_check_cards_present(c)?))
}

/// `MemCardUI_GetField1dc` (0x1ddd28): `cFEMemCard::mInstance->mIsSavePressed`.
pub fn mem_card_ui_get_field_1dc(c: &mut Cpu) -> u64 {
    pa2::field(c, pa2::IS_SAVE_PRESSED)
}
pub fn mem_card_ui_get_field_1dc_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_get_field_1dc_a_entry)
}

fn mem_card_ui_get_field_1dc_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_get_field_1dc(c)))
}

/// `MemCardUI_GetField1f4` (0x1ddd38): `mIsLoadPressed`.
pub fn mem_card_ui_get_field_1f4(c: &mut Cpu) -> u64 {
    pa2::field(c, pa2::IS_LOAD_PRESSED)
}
pub fn mem_card_ui_get_field_1f4_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_get_field_1f4_a_entry)
}

fn mem_card_ui_get_field_1f4_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_get_field_1f4(c)))
}

/// `MemCardUI_GetField1e0` (0x1ddd48): `mIsDeletePressed`.
pub fn mem_card_ui_get_field_1e0(c: &mut Cpu) -> u64 {
    pa2::field(c, pa2::IS_DELETE_PRESSED)
}
pub fn mem_card_ui_get_field_1e0_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_get_field_1e0_a_entry)
}

fn mem_card_ui_get_field_1e0_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_get_field_1e0(c)))
}

/// `MemCardUI_TakeFlag1e4` (0x1ddd58): returns `mIsCancelPressed` and clears it.
pub fn mem_card_ui_take_flag_1e4(c: &mut Cpu) -> u64 {
    pa2::take_flag(c, pa2::IS_CANCEL_PRESSED)
}
pub fn mem_card_ui_take_flag_1e4_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_take_flag_1e4_a_entry)
}

fn mem_card_ui_take_flag_1e4_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_take_flag_1e4(c)))
}

/// `MemCardUI_GetField1f0` (0x1ddd68): `mIsOverwriteOK`.
pub fn mem_card_ui_get_field_1f0(c: &mut Cpu) -> u64 {
    pa2::field(c, pa2::IS_OVERWRITE_OK)
}
pub fn mem_card_ui_get_field_1f0_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_get_field_1f0_a_entry)
}

fn mem_card_ui_get_field_1f0_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_get_field_1f0(c)))
}

/// `MemCardUI_GetField1a8` (0x1ddd78): `mIsProcessing`.
pub fn mem_card_ui_get_field_1a8(c: &mut Cpu) -> u64 {
    pa2::field(c, pa2::IS_PROCESSING)
}
pub fn mem_card_ui_get_field_1a8_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_get_field_1a8_a_entry)
}

fn mem_card_ui_get_field_1a8_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_get_field_1a8(c)))
}

/// `MemCardUI_TakeFlag1f8` (0x1ddd88): returns `mDoNextMemCard` and clears it.
pub fn mem_card_ui_take_flag_1f8(c: &mut Cpu) -> u64 {
    pa2::take_flag(c, pa2::DO_NEXT_MEMCARD)
}
pub fn mem_card_ui_take_flag_1f8_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_take_flag_1f8_a_entry)
}

fn mem_card_ui_take_flag_1f8_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_take_flag_1f8(c)))
}

/// `MemCardUI_TakeFlag1fc` (0x1ddd98): returns `mDoPrevMemCard` and clears it.
pub fn mem_card_ui_take_flag_1fc(c: &mut Cpu) -> u64 {
    pa2::take_flag(c, pa2::DO_PREV_MEMCARD)
}
pub fn mem_card_ui_take_flag_1fc_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_take_flag_1fc_a_entry)
}

fn mem_card_ui_take_flag_1fc_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_take_flag_1fc(c)))
}

/// `MemCardUI_GetField1e8` (0x1ddda8): `mIsFormatPressed`.
pub fn mem_card_ui_get_field_1e8(c: &mut Cpu) -> u64 {
    pa2::field(c, pa2::IS_FORMAT_PRESSED)
}
pub fn mem_card_ui_get_field_1e8_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_get_field_1e8_a_entry)
}

fn mem_card_ui_get_field_1e8_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_get_field_1e8(c)))
}

/// `MemCardUI_TakeFlag1ec` (0x1dddb8): returns `mIsRetryPressed` and clears it.
pub fn mem_card_ui_take_flag_1ec(c: &mut Cpu) -> u64 {
    pa2::take_flag(c, pa2::IS_RETRY_PRESSED)
}
pub fn mem_card_ui_take_flag_1ec_a(c: &mut Cpu) {
    adapt(c, mem_card_ui_take_flag_1ec_a_entry)
}

fn mem_card_ui_take_flag_1ec_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_ui_take_flag_1ec(c)))
}

// =============================================================================================
// Part pb.

// ---------------------------------------------------------------------------------------------
// MemCardStateBase (part B): the memory-card UI state base class. The popup callbacks, the update
// loop, the mode switch and the virtual hooks the card screens override.
//
// The state object keeps its layout (`+8` vtable, `+0x10` engine, `+0x40` screen, the fields
// below); the singletons are the memory-card front-end object (`gp - 0x10c8`) and the application
// object (`gp - 0x848`) whose card manager every method fetches with `MCManager_Get`. Calls into
// code that is not typed here stay address bridges; every temporary is a Rust local. The two
// functions that build a text in a stack buffer (`ShowStatus`, `SetMode`) lend the buffer (the
// callee writes it, a later call reads it) through `lend`.

mod pb {
    use super::*;

    /// The memory-card front-end object (`DAT_004a2028`) and the application object
    /// (`DAT_004a28a8`), both reached through the global pointer.
    pub const GP_FE: i32 = -0x10c8;
    pub const GP_APP: i32 = -0x848;

    // MemCardStateBase fields (the same offsets index the front-end object for the shared ones).
    /// The message the state shows (the popup's text selector); `0x16` is the status message.
    pub const MESSAGE: u32 = 0x19c;
    /// The front-end object's pending reply flag and its twin.
    pub const REPLY_PENDING: u32 = 0x1a0;
    pub const REPLY_PENDING_2: u32 = 0x1a4;
    /// Nonzero while a popup answer is being processed.
    pub const BUSY: u32 = 0x1a8;
    /// Waits for the card manager to go idle before the state's hook runs (`0` or `1`).
    pub const CHECK_MODE: u32 = 0x1b0;
    pub const STATE: u32 = 0x1c0;
    /// The last selected menu entry.
    pub const SELECTION: u32 = 0x1c4;
    /// The card read buffer (pointer in both words) and the flag that it is allocated.
    pub const READ_BUFFER: u32 = 0x1d0;
    pub const READ_BUFFER_PTR: u32 = 0x1d4;
    pub const STARTED: u32 = 0x1d8;
    pub const HAS_SAVE: u32 = 0x1dc;
    pub const DELETE_PENDING: u32 = 0x1e0;
    pub const FLAG_1E4: u32 = 0x1e4;
    pub const FORMAT_PENDING: u32 = 0x1e8;
    pub const RETRY: u32 = 0x1ec;
    pub const FROM_LOAD: u32 = 0x1f0;
    pub const USE_SAVE_TITLE: u32 = 0x1f4;
    pub const BACK_PRESSED: u32 = 0x1f8;
    pub const CONFIRM_PRESSED: u32 = 0x1fc;
    pub const LOAD_FROM_PAUSE: u32 = 0x204;
    pub const SAVE_FROM_PAUSE: u32 = 0x208;
    pub const POPUP_OPEN: u32 = 0x210;
    pub const MODE: u32 = 0x214;
    /// The confirmation popup (`cFEPopupConfirm`) the state shows.
    pub const POPUP: u32 = 0x218;
    pub const BUFFER_ALLOCATED: u32 = 0x228;
    /// The halfword the save-title flag mirrors (`+0x9c`) and the fields `ctor_3` clears.
    pub const TITLE_HALF: u32 = 0x9c;
    pub const CLEAR_48: u32 = 0x48;
    pub const CLEAR_4C: u32 = 0x4c;
    pub const CLEAR_54: u32 = 0x54;
    pub const CLEAR_98: u32 = 0x98;
    pub const HALF_58: u32 = 0x58;

    /// The status message and the id range of the message table.
    pub const MSG_STATUS: u64 = 0x16;

    // The card manager (`MCManager_Get(app)`).
    pub const MGR_SLOT: u32 = 0xf8;
    pub const MGR_FLAG_E0: u32 = 0xe0;
    pub const MGR_KIND: u32 = 0x130;
    pub const MGR_FLAG_340: u32 = 0x340;
    pub const MGR_SLOT_COUNT: u32 = 0x424;
    pub const MGR_SLOT_INDEX: u32 = 0x428;
    pub const MGR_CARD: u32 = 0x434;
    pub const MGR_CONFIRMED: u32 = 0x440;
    pub const MGR_STATE_MACHINE: u32 = 0x748;
    /// The application object's text database (`+0x8c`; its vtable pointer sits at `+4`).
    pub const APP_TEXT_DB: u32 = 0x8c;
    pub const APP_OVERLAY: u32 = 0x84;

    // Virtual slots (byte offsets into the table behind the object's vtable pointer).
    /// The state's own slots.
    pub const VT_SET_MODE: u32 = 0x118;
    pub const VT_SHOW_TEXT: u32 = 0x120;
    pub const VT_CLOSE: u32 = 0x140;
    pub const VT_ACK: u32 = 0x148;
    pub const VT_CANCEL: u32 = 0x168;
    pub const VT_STATUS_HINT: u32 = 0x178;
    pub const VT_AFTER_UPDATE: u32 = 0xd0;
    pub const VT_STATE_6: u32 = 0x108;
    pub const VT_SELECT: u32 = 0x138;
    /// One hook per state value 0..=5 (`Update` dispatches on `+0x1c0`).
    pub const VT_ON_STATE: [u32; 6] = [0xf8, 0xd8, 0x100, 0xe0, 0xf0, 0xe8];
    /// The popup's slots: re-show with new arguments, the confirm hook, the status text.
    pub const POPUP_VT_REINIT: u32 = 0xe0;
    pub const POPUP_VT_CONFIRM: u32 = 0xc8;
    pub const POPUP_VT_TEXT: u32 = 0xd8;
    /// A widget's panel visibility slot.
    pub const PANEL_VT_VISIBLE: u32 = 0x38;
    /// The input object's confirm and back queries.
    pub const INPUT_VT_CONFIRM: u32 = 0x98;
    pub const INPUT_VT_BACK: u32 = 0xa0;
    /// The card object (`mgr + 0x434`): its vtable pointer is its first word.
    pub const CARD_VTABLE: u32 = 0;
    pub const CARD_VT_BUSY: u32 = 0x58;
    pub const CARD_VT_SLOT_NAME: u32 = 0x70;
    pub const CARD_VT_ANY: u32 = 0x1a8;
    pub const CARD_VT_VALID: u32 = 0x218;
    pub const CARD_VT_READY: u32 = 0x258;
    /// The state machine object's hook (`mgr + 0x748`, vtable pointer at its first word).
    pub const MACHINE_VT_START: u32 = 0x8;
    /// The text database's lookup slot (`{ delta, fn }` at `+0x20`/`+0x24`).
    pub const TEXT_DB_VTABLE: u32 = 4;
    pub const TEXT_DB_VT_FIND: u32 = 0x20;
    /// The state's slot-0x130 receiver in `Update`'s selection sync: the delta at `+0x130`, the
    /// function at `+0x134`.
    pub const VT_SELECTION_DELTA: u32 = 0x130;
    pub const VT_SELECTION_FN: u32 = 0x134;

    /// Message ids the popup callback switches on (`1..=0x18`).
    pub const MESSAGE_COUNT: u64 = 0x18;
    /// Keys the popup callback handles: the three buttons and the dismiss.
    pub const KEY_FIRST: u32 = 0xf;
    pub const KEY_COUNT: u32 = 3;
    pub const KEY_OPTION_1: u64 = 0x10;
    pub const KEY_OPTION_2: u64 = 0x11;
    pub const KEY_DISMISS: u64 = 0x16;

    // Names and tags (addresses of strings in the data section).
    pub const NAME_PANEL_MENU: u32 = la(0x004a_0000, 0x1600);
    pub const NAME_PANEL_FILES: u32 = la(0x004a_0000, 0x1608);
    pub const NAME_PROMPT_MENU: u32 = la(0x004a_0000, 0x2030);
    pub const NAME_PROMPT_FILES: u32 = la(0x004a_0000, 0x2038);
    pub const NAME_FILE_DISPLAY: u32 = la(0x0046_0000, 0x7980);
    pub const NAME_TEXT_BOX: u32 = la(0x0046_0000, 0x78b0);
    pub const NAME_CONFIRM: u32 = la(0x0046_0000, 0x7940);
    pub const NAME_BACK: u32 = la(0x0046_0000, 0x7950);
    pub const TEXT_CHECKING_CARD: u32 = la(0x0046_0000, 0x3f58);
    pub const TAG_TEMP_STRING: u32 = la(0x0046_0000, -0x1d60);
    pub const TAG_POPUP: u32 = la(0x0046_0000, -0x1ed0);
    pub const TAG_READ_BUFFER: u32 = la(0x0046_0000, 0x7990);
    /// The vtables `ctor_3` installs (the base's, then the memory-card state's).
    pub const VTABLE_BASE: u32 = la(0x0047_0000, 0x4e08);
    pub const VTABLE_STATE: u32 = la(0x0047_0000, -0x3680);
    /// The halfword the state's `+0x58` field is initialised from.
    pub const INIT_HALF: u32 = la(0x004a_0000, 0x1390);

    // Sizes.
    pub const POPUP_SIZE: u64 = 0xbfc;
    pub const NAME_BUFFER_SIZE: u64 = 0x640;
    pub const STATUS_BUFFER_SIZE: u64 = 0x7d0;
    pub const STATUS_TEXT_SIZE: u64 = 0x320;
    pub const ALLOC_FLAGS: u64 = 0x100;

    // Callees that stay address bridges.
    pub const MCMANAGER_GET: u32 = 0x0022_7f80;
    pub const ALLOC_NAMED: u32 = 0x0031_7d70;
    pub const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
    pub const MEM_FREE: u32 = 0x0031_7e98;
    pub const POPUP_CTOR: u32 = 0x001d_99c8;
    pub const PUSH_POPUP: u32 = 0x0039_f290;
    pub const CLOSE_TOP_STATES: u32 = 0x0039_f190;
    pub const UISTATE_UPDATE: u32 = 0x0039_e510;
    pub const UISTATE_ON_ACTIVATE: u32 = 0x0039_e4c0;
    pub const UISTATE_CTOR: u32 = 0x0039_e2a0;
    pub const OVERLAY_UPDATE: u32 = 0x0020_e900;
    pub const BEGIN_SLOT_SELECT: u32 = 0x0024_1380;
    pub const FORMAT_SLOT_NAME: u32 = 0x0024_1dc8;
    pub const GET_STATUS_TEXT: u32 = 0x0024_1e18;
    pub const IS_IDLE: u32 = 0x0023_c898;
    pub const MANAGER_UPDATE: u32 = 0x0023_d618;
    pub const SET_USE_SAVE_TITLE: u32 = 0x001d_9308;
    pub const SHOW_CORRUPT_SAVE: u32 = 0x001d_7190;
    pub const LOOKUP_VALUE: u32 = 0x0039_c778;
    pub const START_THREAD: u32 = 0x0039_c870;
    pub const REPLACE_THREAD: u32 = 0x0039_c820;
    pub const MENU_SELECTION: u32 = 0x0039_b7b0;
    pub const SET_SELECTION: u32 = 0x0039_b960;
    pub const FIND_ANIM: u32 = 0x0039_7140;
    pub const PLAY_ANIM: u32 = 0x0039_fcc8;
    pub const USTR_SPRINTF: u32 = 0x002c_26d0;
    pub const SET_WRAPPED: u32 = 0x003a_0d00;

    /// The `Update` kinds of manager status (`mgr + 0x130`) that raise the status hint.
    pub fn is_hint_kind(kind: u64) -> bool {
        matches!(
            kind,
            0x28 | 0xb | 0xf | 0x10 | 0x11 | 0x12 | 0x1f | 0x21 | 0x20 | 0x22 | 0x2c | 0x19 | 0x1a
        )
    }
}

/// `MemCardStateBase_ShowMessage(this, a1, a2, a3, t0, t1, t2)` (0x1d8530): clears the popup-open
/// flag unless the status message is up, then shows the confirmation popup (builds it with the
/// seven message arguments, `t2` on the stack as the ninth, when there is none, re-shows it
/// otherwise); message 1 also calls its confirm hook. Returns the front-end object, or the
/// hook's answer.
pub fn mem_card_state_show_message(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
) -> R<u64> {
    let fe = gpw(c, pb::GP_FE);
    if rd(c, fe, pb::MESSAGE) != pb::MSG_STATUS {
        wr(c, this, pb::POPUP_OPEN, 0);
    }
    let popup = rd(c, this, pb::POPUP);
    if popup == 0 {
        let memory = call(
            c,
            pb::ALLOC_NAMED,
            &[pb::POPUP_SIZE, sx(pb::TAG_POPUP), pb::ALLOC_FLAGS, 0],
        )?;
        let fe = gpw(c, pb::GP_FE);
        let engine = rd(c, fe, ENGINE);
        // The ninth argument travels at the caller's `sp + 0`: lend its slot.
        let popup = lend(c, 0x10, |c, slot| {
            c.sw(slot, t2);
            call(c, pb::POPUP_CTOR, &[memory, engine, fe, a1, a2, a3, t0, t1])
        })?;
        wr(c, this, pb::POPUP, popup);
        let engine = rd(c, this, ENGINE);
        call(c, pb::PUSH_POPUP, &[addi(engine, 0x18), popup])?;
    } else {
        wcall(c, popup, pb::POPUP_VT_REINIT, &[a1, a2, a3, t0, t1, t2])?;
    }
    let fe = gpw(c, pb::GP_FE);
    if rd(c, fe, pb::MESSAGE) == 1 {
        let popup = rd(c, this, pb::POPUP);
        return wcall(c, popup, pb::POPUP_VT_CONFIRM, &[1, popup]);
    }
    Ok(fe)
}
pub fn mem_card_state_show_message_a(c: &mut Cpu) {
    adapt(c, mem_card_state_show_message_a_entry)
}

fn mem_card_state_show_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    let t0 = a.d(4);
    let t1 = a.d(5);
    let t2 = a.d(6);
    Ok(Out::raw(mem_card_state_show_message(
        c, this, a1, a2, a3, t0, t1, t2,
    )?))
}

/// `MemCardStateBase_v46` (0x1d8670): on the front-end object (not `this`), state 4 goes back to
/// 1; the delete-pending and busy flags clear. Returns the object.
pub fn mem_card_state_v46(c: &mut Cpu) -> u64 {
    let fe = gpw(c, pb::GP_FE);
    if rd(c, fe, pb::STATE) == 4 {
        wr(c, fe, pb::STATE, 1);
    }
    let fe = gpw(c, pb::GP_FE);
    wr(c, fe, pb::DELETE_PENDING, 0);
    wr(c, fe, pb::BUSY, 0);
    fe
}
pub fn mem_card_state_v46_a(c: &mut Cpu) {
    adapt(c, mem_card_state_v46_a_entry)
}

fn mem_card_state_v46_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(mem_card_state_v46(c)))
}

/// `MemCardStateBase_Finish` (0x1d86a0): state 6. Returns 6.
pub fn mem_card_state_finish(c: &mut Cpu, this: u64) -> u64 {
    wr(c, this, pb::STATE, 6);
    6
}
pub fn mem_card_state_finish_a(c: &mut Cpu) {
    adapt(c, mem_card_state_finish_a_entry)
}

fn mem_card_state_finish_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_state_finish(c, this)))
}

/// `MemCardStateBase_v45(this)` (0x1d86b0): the save-title flag goes on, the state becomes 5
/// (busy) and the status hint hook runs. Returns the hook's answer.
pub fn mem_card_state_v45(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, pb::SET_USE_SAVE_TITLE, &[this, 1])?;
    wr(c, this, pb::BUSY, 1);
    wr(c, this, pb::STATE, 5);
    wcall(c, this, pb::VT_STATUS_HINT, &[])
}
pub fn mem_card_state_v45_a(c: &mut Cpu) {
    adapt(c, mem_card_state_v45_a_entry)
}

fn mem_card_state_v45_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_state_v45(c, this)?))
}

// The popup-callback helpers (`MemCardStateBase_OnChildEvent`).

/// The close-out every handled message ends in (0x1d8b68): unless the status message is up the
/// top UI state of the engine closes; the popup-open flag clears. Returns the front-end object,
/// or the close call's answer.
fn mcsb_on_child_finish(c: &mut Cpu, this: u64) -> R<u64> {
    let message = rd(c, this, pb::MESSAGE);
    let fe = gpw(c, pb::GP_FE);
    let mut result = fe;
    if message != pb::MSG_STATUS {
        let engine = rd(c, fe, ENGINE);
        result = call(c, pb::CLOSE_TOP_STATES, &[addi(engine, 0x18), 1])?;
    }
    wr(c, this, pb::POPUP_OPEN, 0);
    Ok(result)
}

/// After the acknowledge hook (slot 0x148): a state entered from the pause menu marks the
/// manager's answer as confirmed and closes itself; then the close-out.
fn mcsb_on_child_acknowledged(c: &mut Cpu, this: u64, manager: u64) -> R<u64> {
    if rd(c, this, pb::LOAD_FROM_PAUSE) == 1 {
        wr(c, manager, pb::MGR_CONFIRMED, 1);
        wcall(c, this, pb::VT_CLOSE, &[])?;
    }
    mcsb_on_child_finish(c, this)
}

/// The acknowledge hook, then [`mcsb_on_child_acknowledged`].
fn mcsb_on_child_ack(c: &mut Cpu, this: u64, manager: u64) -> R<u64> {
    wcall(c, this, pb::VT_ACK, &[])?;
    mcsb_on_child_acknowledged(c, this, manager)
}

/// The dismiss key: a pending reply on the front-end object clears (its two flags), otherwise
/// the popup-open flag clears if the status message is up and the front-end's popup is dropped.
fn mcsb_on_child_dismiss(c: &mut Cpu, this: u64, key: u64) -> R<u64> {
    if key != pb::KEY_DISMISS {
        return Ok(pb::KEY_DISMISS);
    }
    let fe = gpw(c, pb::GP_FE);
    let pending = rd(c, fe, pb::REPLY_PENDING);
    if pending != 0 {
        wr(c, fe, pb::REPLY_PENDING, 0);
        wr(c, fe, pb::REPLY_PENDING_2, 0);
        return Ok(pending);
    }
    if rd(c, this, pb::MESSAGE) == pb::MSG_STATUS {
        wr(c, this, pb::POPUP_OPEN, 0);
    }
    let fe = gpw(c, pb::GP_FE);
    wr(c, fe, pb::POPUP, 0);
    Ok(fe)
}

/// One message of the popup callback: `choice` is 1 for option 1, 2 for option 2 and 0 for the
/// first option (the key `0xf`, or a key with a noncanonical upper half).
fn mcsb_on_child_message(
    c: &mut Cpu,
    this: u64,
    manager: u64,
    message: u64,
    choice: u64,
) -> R<u64> {
    match message {
        // Create/edit (1) and corrupt-save (13): option 0 starts the load, the others acknowledge.
        1 | 13 => {
            if choice == 0 {
                wr(c, this, pb::STATE, 3);
                wr(c, this, pb::FROM_LOAD, 1);
                mcsb_on_child_finish(c, this)
            } else {
                mcsb_on_child_ack(c, this, manager)
            }
        }
        2 => {
            if choice != 0 {
                wr(c, this, pb::STATE, 1);
                mcsb_on_child_finish(c, this)
            } else {
                wcall(c, this, pb::VT_CANCEL, &[])?;
                mcsb_on_child_finish(c, this)
            }
        }
        3 => {
            wr(c, this, pb::CHECK_MODE, 0);
            if choice == 0 {
                wr(c, this, pb::DELETE_PENDING, 1);
                wr(c, this, pb::BUSY, 1);
                mcsb_on_child_finish(c, this)
            } else {
                mcsb_on_child_ack(c, this, manager)
            }
        }
        4..=6 => {
            wcall(c, this, pb::VT_CLOSE, &[])?;
            mcsb_on_child_finish(c, this)
        }
        7 => {
            let title = rd(c, this, pb::USE_SAVE_TITLE);
            wr(c, this, pb::BUSY, 0);
            wr(c, this, pb::DELETE_PENDING, 0);
            if title != 0 {
                wcall(c, this, pb::VT_ACK, &[])?;
            }
            if rd(c, this, pb::HAS_SAVE) != 0 {
                wr(c, this, pb::BUSY, 1);
            }
            mcsb_on_child_acknowledged(c, this, manager)
        }
        8 | 0x17 => mcsb_on_child_just_ack(c, this),
        9 => {
            if choice != 0 {
                wr(c, this, pb::RETRY, 1);
                mcsb_on_child_finish(c, this)
            } else {
                mcsb_on_child_ack(c, this, manager)
            }
        }
        10 => {
            if choice != 0 {
                mcsb_on_child_finish(c, this)
            } else {
                mcsb_on_child_ack(c, this, manager)
            }
        }
        11 => {
            wr(c, this, pb::FROM_LOAD, 0);
            mcsb_on_child_ack(c, this, manager)
        }
        12 => match choice {
            0 => {
                wcall(c, this, pb::VT_ACK, &[])?;
                wr(c, this, pb::STATE, 1);
                mcsb_on_child_acknowledged(c, this, manager)
            }
            1 => {
                wr(c, this, pb::RETRY, 1);
                mcsb_on_child_finish(c, this)
            }
            // Option 2 shows the corrupt-save screen and skips the close-out.
            _ => call(c, pb::SHOW_CORRUPT_SAVE, &[]),
        },
        14 | 15 => {
            wr(c, this, pb::CHECK_MODE, 0);
            match choice {
                0 => {
                    wr(c, this, pb::FORMAT_PENDING, 1);
                    wr(c, this, pb::BUSY, 1);
                    mcsb_on_child_finish(c, this)
                }
                1 => {
                    wr(c, this, pb::FORMAT_PENDING, 0);
                    mcsb_on_child_ack(c, this, manager)
                }
                _ => mcsb_on_child_finish(c, this),
            }
        }
        16 => {
            wr(c, this, pb::FORMAT_PENDING, 0);
            call(c, pb::SET_USE_SAVE_TITLE, &[this, 0])?;
            let busy = u64::from(rd(c, this, pb::HAS_SAVE) != 0);
            wr(c, this, pb::BUSY, busy);
            mcsb_on_child_acknowledged(c, this, manager)
        }
        17 => {
            wr(c, this, pb::FORMAT_PENDING, 0);
            mcsb_on_child_just_ack(c, this)
        }
        18 => {
            if choice == 0 {
                wr(c, this, pb::RETRY, 1);
                mcsb_on_child_finish(c, this)
            } else {
                mcsb_on_child_ack(c, this, manager)
            }
        }
        19 => {
            if choice != 0 {
                wr(c, this, pb::RETRY, 1);
                mcsb_on_child_finish(c, this)
            } else {
                wr(c, this, pb::FROM_LOAD, 0);
                mcsb_on_child_ack(c, this, manager)
            }
        }
        // 20..=22: nothing to answer; 24: the acknowledge hook only.
        0x18 => mcsb_on_child_just_ack(c, this),
        _ => mcsb_on_child_finish(c, this),
    }
}

/// The acknowledge hook (slot 0x148), then the close-out; no confirmation check in between.
fn mcsb_on_child_just_ack(c: &mut Cpu, this: u64) -> R<u64> {
    wcall(c, this, pb::VT_ACK, &[])?;
    mcsb_on_child_finish(c, this)
}

/// `MemCardStateBase_OnChildEvent(this, a1, key)` (0x1d8700): the popup-button callback. Keys
/// `0xf`..`0x11` pick the popup option (0, 1, 2) and answer the message the state shows
/// (`this + 0x19c`, 1..=0x18): start or cancel a load, create, overwrite, delete or format,
/// acknowledge, or retry; every handled message ends by closing the engine's top UI state (unless
/// the status message is up) and clearing the popup-open flag. Key `0x16` dismisses (a pending
/// reply, or the status popup); other keys return `0x16`.
pub fn mem_card_state_on_child_event(c: &mut Cpu, this: u64, a1: u64, key: u64, a3: u64) -> R<u64> {
    if (key as u32).wrapping_sub(pb::KEY_FIRST) >= pb::KEY_COUNT {
        return mcsb_on_child_dismiss(c, this, key);
    }
    let choice = if key == pb::KEY_OPTION_1 {
        1
    } else if key == pb::KEY_OPTION_2 {
        2
    } else {
        0
    };
    let app = gpw(c, pb::GP_APP);
    let manager = call(c, pb::MCMANAGER_GET, &[app, a1, key, a3])?;
    let message = rd(c, this, pb::MESSAGE);
    if addi(message, -1) < pb::MESSAGE_COUNT {
        mcsb_on_child_message(c, this, manager, message, choice)
    } else {
        mcsb_on_child_finish(c, this)
    }
}
pub fn mem_card_state_on_child_event_a(c: &mut Cpu) {
    adapt(c, mem_card_state_on_child_event_a_entry)
}

fn mem_card_state_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let key = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(mem_card_state_on_child_event(
        c, this, a1, key, a3,
    )?))
}

/// `MemCardStateBase_ResetState(this)` (0x1d8be0): clears the answer flags, sets the retry-ready
/// flag, clears the save-title flag (through the setter), state 2. Returns 2.
pub fn mem_card_state_reset_state(c: &mut Cpu, this: u64) -> R<u64> {
    wr(c, this, pb::BUSY, 0);
    wr(c, this, pb::FROM_LOAD, 0);
    wr(c, this, pb::RETRY, 0);
    wr(c, this, pb::CHECK_MODE, 0);
    wr(c, this, pb::FLAG_1E4, 1);
    call(c, pb::SET_USE_SAVE_TITLE, &[this, 0])?;
    wr(c, this, pb::HAS_SAVE, 0);
    wr(c, this, pb::STATE, 2);
    wr(c, this, pb::DELETE_PENDING, 0);
    wr(c, this, pb::FORMAT_PENDING, 0);
    Ok(2)
}
pub fn mem_card_state_reset_state_a(c: &mut Cpu) {
    adapt(c, mem_card_state_reset_state_a_entry)
}

fn mem_card_state_reset_state_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_state_reset_state(c, this)?))
}

/// `MemCardStateBase_ResetAfterSave(this)` (0x1d8c38): no save, state 1, not busy. Returns 1.
pub fn mem_card_state_reset_after_save(c: &mut Cpu, this: u64) -> u64 {
    wr(c, this, pb::HAS_SAVE, 0);
    wr(c, this, pb::STATE, 1);
    wr(c, this, pb::BUSY, 0);
    1
}
pub fn mem_card_state_reset_after_save_a(c: &mut Cpu) {
    adapt(c, mem_card_state_reset_after_save_a_entry)
}

fn mem_card_state_reset_after_save_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_state_reset_after_save(c, this)))
}

/// `MemCardStateBase_HandleInput(this, input)` (0x1d8c50): while busy the input is ignored
/// (returns 0). Otherwise the confirm query, then the back query of the input object set the
/// pressed flag and start the screen thread named by the button's hash (unless it is not found);
/// returns 1 when a button was handled, else 0.
pub fn mem_card_state_handle_input(c: &mut Cpu, this: u64, input: u64) -> R<u64> {
    if rd(c, this, pb::BUSY) == 1 {
        return Ok(0);
    }
    let confirmed = wcall(c, input, pb::INPUT_VT_CONFIRM, &[input])?;
    let (flag, name) = if confirmed != 0 {
        (pb::CONFIRM_PRESSED, pb::NAME_CONFIRM)
    } else {
        let back = wcall(c, input, pb::INPUT_VT_BACK, &[])?;
        if back == 0 {
            return Ok(0);
        }
        (pb::BACK_PRESSED, pb::NAME_BACK)
    };
    wr(c, this, flag, 1);
    if rd(c, this, SCREEN) != 0 {
        let hash = call(c, STR_HASH, &[name as u64])?;
        let screen = rd(c, this, SCREEN);
        let thread = call(c, pb::LOOKUP_VALUE, &[screen, hash])?;
        if thread != 0xffff {
            let screen = rd(c, this, SCREEN);
            call(c, pb::START_THREAD, &[screen, thread, 1])?;
        }
    }
    Ok(1)
}
pub fn mem_card_state_handle_input_a(c: &mut Cpu) {
    adapt(c, mem_card_state_handle_input_a_entry)
}

fn mem_card_state_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(mem_card_state_handle_input(c, this, input)?))
}

/// `MemCardStateBase_ShowStatus(this)` (0x1d8d68): message 0x16; the card manager's status text
/// goes into a 0x640-byte buffer which the state's show-text hook displays; the popup is open.
/// Returns 1.
pub fn mem_card_state_show_status(c: &mut Cpu, this: u64) -> R<u64> {
    lend(c, 0x660, |c, buffer| -> R<u64> {
        let buffer = sx(buffer);
        let app = gpw(c, pb::GP_APP);
        let manager = call(c, pb::MCMANAGER_GET, &[app])?;
        wr(c, this, pb::MESSAGE, pb::MSG_STATUS);
        call(
            c,
            pb::GET_STATUS_TEXT,
            &[manager, buffer, pb::STATUS_TEXT_SIZE],
        )?;
        wcall(c, this, pb::VT_SHOW_TEXT, &[buffer, 1, 1, 0, 0, 1])?;
        wr(c, this, pb::POPUP_OPEN, 1);
        Ok(1)
    })
}
pub fn mem_card_state_show_status_a(c: &mut Cpu) {
    adapt(c, mem_card_state_show_status_a_entry)
}

fn mem_card_state_show_status_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_state_show_status(c, this)?))
}

// `MemCardStateBase_Update` (0x1d8de0), split by the old body's blocks.

/// The base update (0x1d8e04): runs only while neither a popup nor the busy flag is up; the
/// overlay update when the application has an overlay, else the UI state's.
fn mcsb_update_base(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    if rd(c, this, pb::POPUP) == 0 && rd(c, this, pb::REPLY_PENDING_2) == 0 {
        let app = gpw(c, pb::GP_APP);
        let target = if rd(c, app, pb::APP_OVERLAY) == 0 {
            pb::UISTATE_UPDATE
        } else {
            pb::OVERLAY_UPDATE
        };
        call(c, target, &[this, a1, a2, a3])?;
    }
    Ok(())
}

/// The first update starts the slot selection (mode 1, started flag, the state's set-mode hook
/// and the manager's state machine start hook); then the card manager updates unless the state
/// is the waiting state 6 and the manager is (still) idle and the card quiet.
fn mcsb_update_manager(c: &mut Cpu, this: u64, manager: u64) -> R<()> {
    if rd(c, this, pb::STARTED) == 0 {
        call(c, pb::BEGIN_SLOT_SELECT, &[manager])?;
        wr(c, this, pb::MODE, 1);
        wr(c, this, pb::STARTED, 1);
        wcall(c, this, pb::VT_SET_MODE, &[1])?;
        vcall(
            c,
            manager,
            pb::MGR_STATE_MACHINE,
            pb::MACHINE_VT_START,
            &[0x31],
        )?;
    }
    let mut update = true;
    if rd(c, this, pb::STATE) == 6 {
        update = false;
        let mut skip_card = false;
        if rd(c, this, pb::CHECK_MODE) == 1 && call(c, pb::IS_IDLE, &[manager])? == 0 {
            update = true;
            skip_card = true;
        }
        if !skip_card && rd(c, this, pb::CHECK_MODE) == 0 {
            let card = rd(c, manager, pb::MGR_CARD);
            if vcall(c, card, pb::CARD_VTABLE, pb::CARD_VT_BUSY, &[card])? != 0 {
                update = true;
            }
        }
    }
    if update {
        call(c, pb::MANAGER_UPDATE, &[manager])?;
    }
    Ok(())
}

/// The per-state hook: states 0..=5 call their own slot; state 6 calls its slot only when the
/// manager is idle (when it has to be) and the card is not busy.
fn mcsb_update_state_hook(c: &mut Cpu, this: u64) -> R<()> {
    let state = rd(c, this, pb::STATE);
    if state < 6 {
        wcall(c, this, pb::VT_ON_STATE[state as usize], &[])?;
    } else if state == 6 {
        let app = gpw(c, pb::GP_APP);
        let manager = call(c, pb::MCMANAGER_GET, &[app])?;
        let mut skip = false;
        if rd(c, this, pb::CHECK_MODE) == 1 && call(c, pb::IS_IDLE, &[manager])? == 0 {
            skip = true;
        }
        if !skip && rd(c, this, pb::CHECK_MODE) == 0 {
            let card = rd(c, manager, pb::MGR_CARD);
            if vcall(c, card, pb::CARD_VTABLE, pb::CARD_VT_BUSY, &[card])? != 0 {
                skip = true;
            }
        }
        if !skip {
            wcall(c, this, pb::VT_STATE_6, &[])?;
        }
    }
    Ok(())
}

/// The status popup text (0x1d90b8): the manager's status text goes into a heap buffer which the
/// popup's text hook shows; the buffer is freed.
fn mcsb_update_status_text(c: &mut Cpu, this: u64, manager: u64) -> R<()> {
    let buffer = call(
        c,
        pb::OPERATOR_NEW_NAMED,
        &[
            pb::STATUS_BUFFER_SIZE,
            sx(pb::TAG_TEMP_STRING),
            pb::ALLOC_FLAGS,
            0,
        ],
    )?;
    call(
        c,
        pb::GET_STATUS_TEXT,
        &[manager, buffer, pb::STATUS_TEXT_SIZE],
    )?;
    let popup = rd(c, this, pb::POPUP);
    wcall(c, popup, pb::POPUP_VT_TEXT, &[buffer, popup])?;
    if buffer != 0 {
        call(c, pb::MEM_FREE, &[buffer])?;
    }
    Ok(())
}

/// The status hint and the status popup: with no pause-menu entry pending, a manager status of
/// one of the thirteen hint kinds raises the state's hint hook; a popup that is open (also after
/// the hint) gets the status text.
fn mcsb_update_status(c: &mut Cpu, this: u64, manager: u64) -> R<()> {
    let fe = gpw(c, pb::GP_FE);
    let mut open = rd(c, fe, pb::POPUP_OPEN) != 0;
    if !open
        && rd(c, fe, pb::SAVE_FROM_PAUSE) == 0
        && rd(c, fe, pb::LOAD_FROM_PAUSE) == 0
        && pb::is_hint_kind(rd(c, manager, pb::MGR_KIND))
    {
        wcall(c, this, pb::VT_STATUS_HINT, &[])?;
        let fe = gpw(c, pb::GP_FE);
        open = rd(c, fe, pb::POPUP_OPEN) != 0;
    }
    if open {
        mcsb_update_status_text(c, this, manager)?;
    }
    Ok(())
}

/// The menu selection sync (0x1d914c): with no popup and the card's slot-0x258 query true, the
/// highlighted menu entry (the panel's own, else the remembered one) is pushed to the state's
/// selection hook (the state's `+0x130` slot is read before the card calls, its function after)
/// and the card's slot-0x218/0x1a8 answers go to the state's slot 0x138.
fn mcsb_update_selection(c: &mut Cpu, this: u64, manager: u64) -> R<u64> {
    let card = rd(c, manager, pb::MGR_CARD);
    let ready = vcall(c, card, pb::CARD_VTABLE, pb::CARD_VT_READY, &[card])?;
    if ready == 0 {
        return Ok(ready);
    }
    let panel = find_named(c, this, pb::NAME_PANEL_MENU as u64)?;
    let mut selection = rd(c, this, pb::SELECTION);
    if panel != 0 {
        selection = c.lbu(at(panel, 0x95));
    }
    let card = rd(c, manager, pb::MGR_CARD);
    let table = rd(c, this, VTABLE);
    let card_table = rd(c, card, pb::CARD_VTABLE);
    let delta = c.lh(at(table, pb::VT_SELECTION_DELTA));
    let hook_slot = at(table, pb::VT_SELECTION_FN);
    let receiver = add32(this, delta as u32);
    let valid = vcall(
        c,
        card,
        pb::CARD_VTABLE,
        pb::CARD_VT_VALID,
        &[selection, card_table, card],
    )?;
    let mut disabled = u64::from(valid == 0);
    if valid != 0 {
        let card = rd(c, manager, pb::MGR_CARD);
        let any = vcall(c, card, pb::CARD_VTABLE, pb::CARD_VT_ANY, &[card])?;
        disabled = u64::from(any == 0);
    }
    let hook = c.lw(hook_slot) as u32;
    call(c, hook, &[receiver, disabled])?;
    let card = rd(c, manager, pb::MGR_CARD);
    let valid = vcall(
        c,
        card,
        pb::CARD_VTABLE,
        pb::CARD_VT_VALID,
        &[selection, card],
    )?;
    let card = rd(c, manager, pb::MGR_CARD);
    let any = vcall(c, card, pb::CARD_VTABLE, pb::CARD_VT_ANY, &[card])?;
    wcall(c, this, pb::VT_SELECT, &[valid ^ 1, any ^ 1])
}

/// `MemCardStateBase_Update(this, a1, a2, a3)` (0x1d8de0): the per-frame update of the card
/// state: the base update, the card manager (start-up, polling), the per-state hook, the status
/// hint and popup text, the after-update hook and the menu selection sync. Returns the popup
/// (when one is up), or the last hook's answer.
pub fn mem_card_state_update(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    mcsb_update_base(c, this, a1, a2, a3)?;
    let app = gpw(c, pb::GP_APP);
    let manager = call(c, pb::MCMANAGER_GET, &[app])?;
    mcsb_update_manager(c, this, manager)?;
    mcsb_update_state_hook(c, this)?;
    mcsb_update_status(c, this, manager)?;
    wcall(c, this, pb::VT_AFTER_UPDATE, &[])?;
    let popup = rd(c, this, pb::POPUP);
    if popup != 0 {
        return Ok(popup);
    }
    mcsb_update_selection(c, this, manager)
}
pub fn mem_card_state_update_a(c: &mut Cpu) {
    adapt(c, mem_card_state_update_a_entry)
}

fn mem_card_state_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(mem_card_state_update(c, this, a1, a2, a3)?))
}

/// `MemCardStateBase_SyncMenuSelection(this)` (0x1d9258): reads the highlighted entry of the
/// menu panel (its own byte, or the panel's selection query when the panel has none or its
/// flags say to ask) and pushes it to the panel (`0xff` clears it); the remembered selection
/// follows. Returns the panel call's answer, 0 without a panel.
pub fn mem_card_state_sync_menu_selection(c: &mut Cpu, this: u64) -> R<u64> {
    let panel = find_named(c, this, pb::NAME_PANEL_MENU as u64)?;
    if panel == 0 {
        return Ok(0);
    }
    let owner = rd(c, panel, 0xa0);
    let mut selection = c.lbu(at(panel, 0x95));
    if owner == 0 || (rd(c, owner, 0x14) as u32 >> 5) & 1 != 0 {
        selection = call(c, pb::MENU_SELECTION, &[panel, 0])?;
    }
    if selection == 0xff {
        let result = call(c, pb::SET_SELECTION, &[panel, 0])?;
        wr(c, this, pb::SELECTION, 0);
        Ok(result)
    } else {
        let result = call(c, pb::SET_SELECTION, &[panel, selection & 0xff])?;
        wr(c, this, pb::SELECTION, selection);
        Ok(result)
    }
}
pub fn mem_card_state_sync_menu_selection_a(c: &mut Cpu) {
    adapt(c, mem_card_state_sync_menu_selection_a_entry)
}

fn mem_card_state_sync_menu_selection_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_state_sync_menu_selection(c, this)?))
}

/// `MemCardStateBase_SetUseSaveTitle(this, flag)` (0x1d9308): stores the flag; without it the
/// title halfword clears, with it the card asks for its slot name (the card's slot-0x70 hook
/// gets the manager's slot and the address of the title halfword). Leaves `v0` as the hook did.
pub fn mem_card_state_set_use_save_title(c: &mut Cpu, this: u64, flag: u64) -> R<()> {
    wr(c, this, pb::USE_SAVE_TITLE, flag);
    if flag == 0 {
        c.sh(at(this, pb::TITLE_HALF), 0);
        return Ok(());
    }
    let app = gpw(c, pb::GP_APP);
    let manager = call(c, pb::MCMANAGER_GET, &[app])?;
    let card = rd(c, manager, pb::MGR_CARD);
    let slot = rd(c, manager, pb::MGR_SLOT);
    vcall(
        c,
        card,
        pb::CARD_VTABLE,
        pb::CARD_VT_SLOT_NAME,
        &[slot, addi(this, pb::TITLE_HALF as i32), card],
    )?;
    Ok(())
}
pub fn mem_card_state_set_use_save_title_a(c: &mut Cpu) {
    adapt(c, mem_card_state_set_use_save_title_a_entry)
}

fn mem_card_state_set_use_save_title_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    mem_card_state_set_use_save_title(c, this, flag)?;
    Ok(Out::VOID)
}

/// `MemCardStateBase_SetModeMenu(this)` (0x1d9368): mode 1 (the menu) unless it already is;
/// the state's set-mode hook runs. Returns 1, or the hook's answer.
pub fn mem_card_state_set_mode_menu(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, pb::MODE) == 1 {
        return Ok(1);
    }
    wr(c, this, pb::MODE, 1);
    wcall(c, this, pb::VT_SET_MODE, &[1, this])
}
pub fn mem_card_state_set_mode_menu_a(c: &mut Cpu) {
    adapt(c, mem_card_state_set_mode_menu_a_entry)
}

fn mem_card_state_set_mode_menu_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_state_set_mode_menu(c, this)?))
}

// `jr ra; nop`: the hooks the card state leaves empty (`v0` stays as the caller had it).
nop_adapter!(mem_card_state_v27_a);
nop_adapter!(mem_card_state_v28_a);
nop_adapter!(mem_card_state_v30_a);
nop_adapter!(mem_card_state_v29_a);
nop_adapter!(mem_card_state_on_deactivate_a);
nop_adapter!(mem_card_state_init_a);
nop_adapter!(mem_card_state_v13_a);
nop_adapter!(mem_card_state_on_widget_action_a);
nop_adapter!(mem_card_state_v26_a);
nop_adapter!(mem_card_state_v33_a);
nop_adapter!(mem_card_state_v37_a);
nop_adapter!(mem_card_state_v38_a);
nop_adapter!(mem_card_state_v39_a);

/// `MemCardStateBase_Restart(this)` (0x1d93b0): state 1. Returns 1.
pub fn mem_card_state_restart(c: &mut Cpu, this: u64) -> u64 {
    wr(c, this, pb::STATE, 1);
    1
}
pub fn mem_card_state_restart_a(c: &mut Cpu) {
    adapt(c, mem_card_state_restart_a_entry)
}

fn mem_card_state_restart_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_state_restart(c, this)))
}

/// `MemCardStateBase_TransitionOut(this)` (0x1d93d8): whether the state is 6 (finished).
pub fn mem_card_state_transition_out(c: &mut Cpu, this: u64) -> u64 {
    u64::from(rd(c, this, pb::STATE) == 6)
}
pub fn mem_card_state_transition_out_a(c: &mut Cpu) {
    adapt(c, mem_card_state_transition_out_a_entry)
}

fn mem_card_state_transition_out_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_state_transition_out(c, this)))
}

/// `MemCardStateBase_PlayWidgetAnim(this, name, anim)` (0x1d93e8): finds the widget `name` on
/// the screen and plays the animation `anim` (looked up by hash in the engine's animation set)
/// on it. Returns the play call's answer, or 0 when the widget or the animation is missing.
pub fn mem_card_state_play_widget_anim(c: &mut Cpu, this: u64, name: u64, anim: u64) -> R<u64> {
    let widget = find_named(c, this, name)?;
    if widget == 0 {
        return Ok(0);
    }
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[anim])?;
    let handle = call(c, pb::FIND_ANIM, &[addi(engine, 0x50), hash])?;
    if handle == 0 {
        return Ok(0);
    }
    call(c, pb::PLAY_ANIM, &[widget, handle, 3, 0, 1])
}
pub fn mem_card_state_play_widget_anim_a(c: &mut Cpu) {
    adapt(c, mem_card_state_play_widget_anim_a_entry)
}

fn mem_card_state_play_widget_anim_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    let anim = a.d(2);
    Ok(Out::raw(mem_card_state_play_widget_anim(
        c, this, name, anim,
    )?))
}

// `MemCardStateBase_SetMode` (0x1d9470), split by the old body's blocks.

/// Finds the panel `name` and, when it exists, calls its visibility slot (the panel itself stays
/// live in `a2`).
fn mcsb_set_mode_panel(c: &mut Cpu, this: u64, name: u32, shown: u64) -> R<()> {
    let panel = find_named(c, this, name as u64)?;
    if panel != 0 {
        wcall(c, panel, pb::PANEL_VT_VISIBLE, &[shown, panel])?;
    }
    Ok(())
}

/// `UIScreen_LookupValue(screen, StrHash(name))`: the screen thread the mode starts.
fn mcsb_set_mode_lookup(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
    let hash = call(c, STR_HASH, &[name as u64])?;
    let screen = rd(c, this, SCREEN);
    call(c, pb::LOOKUP_VALUE, &[screen, hash])
}

/// The "checking card" text: the slot name goes into a stack buffer (the card manager fills it,
/// `UStr_Sprintf` reads it), the text database's template for the key is formatted into a heap
/// buffer, shown in the text box and freed. `manager` is `Some` when the caller already fetched
/// it (mode 2 fetches it first, mode 1 after the allocation).
fn mcsb_set_mode_text(c: &mut Cpu, this: u64, manager: Option<u64>) -> R<()> {
    let widget = find_named(c, this, pb::NAME_TEXT_BOX as u64)?;
    if widget == 0 {
        return Ok(());
    }
    let text = call(
        c,
        pb::OPERATOR_NEW_NAMED,
        &[
            pb::NAME_BUFFER_SIZE,
            sx(pb::TAG_TEMP_STRING),
            pb::ALLOC_FLAGS,
            0,
        ],
    )?;
    let manager = match manager {
        Some(manager) => manager,
        None => {
            let app = gpw(c, pb::GP_APP);
            call(c, pb::MCMANAGER_GET, &[app])?
        }
    };
    lend(c, 0x270, |c, buffer| -> R<()> {
        let buffer = sx(buffer);
        let slot = rd(c, manager, pb::MGR_SLOT_INDEX);
        call(c, pb::FORMAT_SLOT_NAME, &[manager, buffer, slot])?;
        let app = gpw(c, pb::GP_APP);
        let database = rd(c, app, pb::APP_TEXT_DB);
        let table = rd(c, database, pb::TEXT_DB_VTABLE);
        let delta = c.lh(at(table, pb::TEXT_DB_VT_FIND));
        let receiver = add32(database, delta as u32);
        let key = call(c, STR_HASH, &[pb::TEXT_CHECKING_CARD as u64])?;
        let find = rd(c, table, pb::TEXT_DB_VT_FIND + 4) as u32;
        let template = call(c, find, &[receiver, key])?;
        call(c, pb::USTR_SPRINTF, &[text, template, buffer])?;
        call(c, pb::SET_WRAPPED, &[widget, text])?;
        wcall(c, widget, SET_VISIBLE, &[1])?;
        if text != 0 {
            call(c, pb::MEM_FREE, &[text])?;
        }
        Ok(())
    })
}

/// `MemCardStateBase_SetMode(this, mode)` (0x1d9470): stores the mode and sets up the card
/// screen for it. Mode 1 (menu) shows the second panel, hides the first, picks the menu prompt's
/// thread and fills the text box with the "checking card" text; mode 2 does the same with the
/// file display prompt (fetching the manager first); mode 3 (files) shows the first panel, hides
/// the second and picks the files prompt's thread. The thread (if one was found) replaces the
/// screen's running one. Returns `0xffff` or the replace call's answer.
pub fn mem_card_state_set_mode(c: &mut Cpu, this: u64, mode: u64) -> R<u64> {
    wr(c, this, pb::MODE, mode);
    let mut thread = 0xffff;
    match mode {
        1 => {
            mcsb_set_mode_panel(c, this, pb::NAME_PANEL_MENU, 0)?;
            mcsb_set_mode_panel(c, this, pb::NAME_PANEL_FILES, 1)?;
            thread = mcsb_set_mode_lookup(c, this, pb::NAME_PROMPT_MENU)?;
            mcsb_set_mode_text(c, this, None)?;
        }
        2 => {
            let app = gpw(c, pb::GP_APP);
            let manager = call(c, pb::MCMANAGER_GET, &[app])?;
            mcsb_set_mode_panel(c, this, pb::NAME_PANEL_MENU, 0)?;
            mcsb_set_mode_panel(c, this, pb::NAME_PANEL_FILES, 1)?;
            thread = mcsb_set_mode_lookup(c, this, pb::NAME_FILE_DISPLAY)?;
            mcsb_set_mode_text(c, this, Some(manager))?;
        }
        3 => {
            mcsb_set_mode_panel(c, this, pb::NAME_PANEL_MENU, 1)?;
            mcsb_set_mode_panel(c, this, pb::NAME_PANEL_FILES, 0)?;
            thread = mcsb_set_mode_lookup(c, this, pb::NAME_PROMPT_FILES)?;
        }
        _ => {}
    }
    if thread == 0xffff {
        return Ok(0xffff);
    }
    let screen = rd(c, this, SCREEN);
    call(c, pb::REPLACE_THREAD, &[screen, thread & 0xffff])
}
pub fn mem_card_state_set_mode_a(c: &mut Cpu) {
    adapt(c, mem_card_state_set_mode_a_entry)
}

fn mem_card_state_set_mode_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let mode = a.d(1);
    Ok(Out::raw(mem_card_state_set_mode(c, this, mode)?))
}

/// `MemCardStateBase_StepSlotDir(_, owner, index, back)` (0x1d97e0): the next slot index
/// (`index` one back when `back` is nonzero, else one on); returns 1 when it lies inside the
/// owner's slot count and -1 when it falls off either end.
pub fn mem_card_state_step_slot_dir(c: &mut Cpu, owner: u64, index: u64, back: u64) -> u64 {
    let step: u64 = if back != 0 { u64::MAX } else { 1 };
    let next = add32(index, step as u32);
    if (next as i64) < 0 {
        return u64::MAX;
    }
    let last = addi(rd(c, owner, pb::MGR_SLOT_COUNT), -1);
    if (last as i64) < (next as i64) {
        u64::MAX
    } else {
        1
    }
}
pub fn mem_card_state_step_slot_dir_a(c: &mut Cpu) {
    adapt(c, mem_card_state_step_slot_dir_a_entry)
}

fn mem_card_state_step_slot_dir_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let owner = a.d(1);
    let index = a.d(2);
    let back = a.d(3);
    Ok(Out::raw(mem_card_state_step_slot_dir(
        c, owner, index, back,
    )))
}

/// `MemCardStateBase_OnActivate(this, a1, a2, a3)` (0x1d9818): the base activation, then the
/// text box (when the screen has one) is hidden. Returns the visibility call's answer (0 without
/// a text box).
pub fn mem_card_state_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, pb::UISTATE_ON_ACTIVATE, &[this, a1, a2, a3])?;
    let widget = find_named(c, this, pb::NAME_TEXT_BOX as u64)?;
    if widget == 0 {
        return Ok(0);
    }
    set_visible(c, widget, 0)
}
pub fn mem_card_state_on_activate_a(c: &mut Cpu) {
    adapt(c, mem_card_state_on_activate_a_entry)
}

fn mem_card_state_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(mem_card_state_on_activate(c, this, a1, a2, a3)?))
}

/// `MemCardStateBase_IsCardReady(this)` (0x1d9880): 1 when the state is neither 0 nor 6, the
/// manager has a card (`+0x340`) and no pending action (`+0xe0`), the card is not busy, the
/// manager status is neither 6 nor 1 and the card's slot-0x258 query is true; else 0.
pub fn mem_card_state_is_card_ready(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gpw(c, pb::GP_APP);
    let manager = call(c, pb::MCMANAGER_GET, &[app])?;
    let state = rd(c, this, pb::STATE);
    if state == 0 || state == 6 {
        return Ok(0);
    }
    if rd(c, manager, pb::MGR_FLAG_340) == 0 || rd(c, manager, pb::MGR_FLAG_E0) != 0 {
        return Ok(0);
    }
    let card = rd(c, manager, pb::MGR_CARD);
    if vcall(c, card, pb::CARD_VTABLE, pb::CARD_VT_BUSY, &[card])? != 0 {
        return Ok(0);
    }
    let kind = rd(c, manager, pb::MGR_KIND);
    if kind == 6 || kind == 1 {
        return Ok(0);
    }
    let card = rd(c, manager, pb::MGR_CARD);
    let ready = vcall(c, card, pb::CARD_VTABLE, pb::CARD_VT_READY, &[card])?;
    Ok(u64::from(ready != 0))
}
pub fn mem_card_state_is_card_ready_a(c: &mut Cpu) {
    adapt(c, mem_card_state_is_card_ready_a_entry)
}

fn mem_card_state_is_card_ready_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_state_is_card_ready(c, this)?))
}

/// `MemCardStateBase_AllocReadBuffer(this, size)` (0x1d9948): frees the read buffer if one is
/// allocated, then allocates a new `size`-byte one (both buffer words and the allocated flag).
/// Returns the buffer.
pub fn mem_card_state_alloc_read_buffer(c: &mut Cpu, this: u64, size: u64) -> R<u64> {
    if rd(c, this, pb::BUFFER_ALLOCATED) == 1 {
        let old = rd(c, this, pb::READ_BUFFER_PTR);
        if old != 0 {
            call(c, pb::MEM_FREE, &[old])?;
        }
        wr(c, this, pb::READ_BUFFER_PTR, 0);
        wr(c, this, pb::BUFFER_ALLOCATED, 0);
    }
    let buffer = call(
        c,
        pb::OPERATOR_NEW_NAMED,
        &[size, pb::TAG_READ_BUFFER as u64, pb::ALLOC_FLAGS, 0],
    )?;
    wr(c, this, pb::READ_BUFFER_PTR, buffer);
    wr(c, this, pb::BUFFER_ALLOCATED, 1);
    wr(c, this, pb::READ_BUFFER, buffer);
    Ok(buffer)
}
pub fn mem_card_state_alloc_read_buffer_a(c: &mut Cpu) {
    adapt(c, mem_card_state_alloc_read_buffer_a_entry)
}

fn mem_card_state_alloc_read_buffer_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let size = a.d(1);
    Ok(Out::raw(mem_card_state_alloc_read_buffer(c, this, size)?))
}

/// `MemCardStateBase_ctor_3(this)` (0x1dde18): the UI state constructor, then the card state's
/// fields (four words clear, the vtable, the halfword at `+0x58`). Returns `this`.
pub fn mem_card_state_ctor_3(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, pb::UISTATE_CTOR, &[this, 0])?;
    wr(c, this, pb::CLEAR_98, 0);
    wr(c, this, pb::CLEAR_48, 0);
    wr(c, this, VTABLE, pb::VTABLE_BASE as u64);
    wr(c, this, pb::CLEAR_4C, 0);
    wr(c, this, pb::CLEAR_54, 0);
    let half = c.lhu(pb::INIT_HALF);
    wr(c, this, VTABLE, pb::VTABLE_STATE as u64);
    c.sh(at(this, pb::HALF_58), half);
    Ok(this)
}
pub fn mem_card_state_ctor_3_a(c: &mut Cpu) {
    adapt(c, mem_card_state_ctor_3_a_entry)
}

fn mem_card_state_ctor_3_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mem_card_state_ctor_3(c, this)?))
}

// =============================================================================================
// Part pc.

// ---------------------------------------------------------------------------------------------
// Part C: the options device-select state, `FEScreenSelectProfile`, `cFEPopupConfirm`, the reward
// gallery videos state and `MCManager_SetMode`.

/// A leaf whose result is either a value or "whatever `v0` already holds".
macro_rules! pc_tail_leaf_adapter {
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

mod pc {
    use super::*;

    // Guest callees (address bridges: none of them is typed here).
    /// `MemCardStateBase::MemCardStateBase(this, ...)` and its destructor.
    pub const MEMCARD_BASE_CTOR: u32 = 0x001d_53b0;
    pub const MEMCARD_BASE_DTOR: u32 = 0x001d_5428;
    /// `World_Get(engine)`: the world/overlay manager the options screens talk to.
    pub const WORLD_GET: u32 = 0x0022_7f80;
    pub const UISTATE_CTOR: u32 = 0x0039_e2a0;
    pub const CREATE_SCREEN: u32 = 0x0039_7cc0;
    pub const START_SCREEN: u32 = 0x0039_c870;
    pub const SET_STRING: u32 = 0x003a_0c50;
    pub const SET_TEXT_BUFFER: u32 = 0x003a_0e90;
    pub const SPRINTF: u32 = 0x0041_7828;
    pub const STRNCPY: u32 = 0x0041_6ce0;
    pub const MC_MANAGER_ACTION_A: u32 = 0x0023_cae8;
    pub const MC_MANAGER_ACTION_B: u32 = 0x0023_c8f0;
    pub const MC_MANAGER_SET_MODE: u32 = 0x0023_d570;
    pub const TEXT_PUSH: u32 = 0x0039_f4c0;
    pub const GALLERY_CTOR: u32 = 0x001c_eea0;
    pub const GALLERY_FIND_TEXTURE: u32 = 0x001c_fdd0;
    pub const BE_GET_INSTANCE: u32 = 0x0014_dc80;
    pub const BE_GET_INTERFACE: u32 = 0x0014_dd58;
    pub const IFACE_COUNT: u32 = 0x0015_7330;
    pub const IFACE_RECORDS: u32 = 0x0015_a478;
    pub const POPUP_BASE_CTOR: u32 = 0x001c_58e8;
    pub const POPUP_INIT_BUTTONS: u32 = 0x001d_9a80;
    pub const POPUP_REBUILD: u32 = 0x001c_5dd8;
    pub const POPUP_RESET_LAYOUT: u32 = 0x001c_8a38;
    pub const POPUP_APPLY_CONFIG: u32 = 0x001c_6b08;
    pub const POPUP_APPLY_BACKGROUND_SCALE: u32 = 0x001c_7738;
    pub const POPUP_SET_OPTION_STRING: u32 = 0x001c_57a0;
    pub const POPUP_SET_OPTION_TEXT_ID: u32 = 0x001c_57c0;
    pub const USTR_CHECK: u32 = 0x002c_24d0;
    pub const USTR_COPY: u32 = 0x002c_2508;
    pub const USTR_FROM_ASCII: u32 = 0x002c_2540;

    // Vtables the constructors leave behind.
    pub const DEVICE_SELECT_VTABLE: u32 = la(0x0047_0000, -0x3dd8);
    pub const SELECT_PROFILE_VTABLE: u32 = la(0x0047_0000, -0x3ea8);
    pub const POPUP_VTABLE: u32 = la(0x0047_0000, -0x3770);
    pub const VIDEOS_VTABLE: u32 = la(0x0047_0000, -0x6238);
    /// `cFEStateRewardGalleryVideos::GetIconPath`: the icon path string.
    pub const VIDEOS_ICON_PATH: u32 = la(0x0046_0000, 0x70f0);

    // Strings (`lui`/`addiu` pairs).
    pub const S_SCREEN: u32 = la(0x0046_0000, -0x1ec0);
    pub const S_TEXT_MODE1: u32 = la(0x0046_0000, -0x1eb0);
    pub const S_BUTTON_MODE1: u32 = la(0x0046_0000, -0x1e98);
    pub const S_TEXT_PROFILE: u32 = la(0x0046_0000, -0x1e88);
    pub const S_BUTTON_PROFILE: u32 = la(0x0046_0000, -0x1e70);
    pub const S_TEXT_CARD: u32 = la(0x0046_0000, -0x1e60);
    pub const S_BUTTON_CARD: u32 = la(0x0046_0000, -0x1e48);
    pub const S_TITLE: u32 = la(0x0046_0000, -0x1e38);
    pub const S_LINE_A: u32 = la(0x0046_0000, -0x1e28);
    pub const S_LINE_B: u32 = la(0x0046_0000, -0x1e18);
    pub const S_SLOT_TEXT: u32 = la(0x0046_0000, -0x1e00);
    pub const S_SLOT_FORMAT: u32 = la(0x0046_0000, -0x1df0);
    pub const S_PANEL_A: u32 = la(0x004a_0000, 0x15d0);
    pub const S_PANEL_B: u32 = la(0x004a_0000, 0x15d8);
    pub const S_SELECTOR: u32 = la(0x004a_0000, 0x15e0);
    pub const S_BUTTON_A: u32 = la(0x004a_0000, 0x1458);
    pub const S_BUTTON_B: u32 = la(0x004a_0000, 0x1460);
    pub const S_EMPTY: u32 = la(0x004a_0000, 0x1408);
    pub const S_SLOT_LABEL_FORMAT: u32 = la(0x004a_0000, 0x12c0);
    pub const S_YES: u32 = la(0x0046_0000, -0x2338);
    pub const S_NO: u32 = la(0x0046_0000, -0x328);
    /// The 16-byte colour the slot widgets copy into `+0x88`.
    pub const SLOT_COLOUR: u32 = la(0x004c_0000, 0x66c8);

    /// `cFEStateOptionsDeviceSelect` fields.
    pub mod ds {
        pub const BUSY: u32 = 0x1a8;
        pub const MODE: u32 = 0x1bc;
        pub const PHASE: u32 = 0x1c0;
        pub const SLOT: u32 = 0x1c4;
        pub const SLOT_DONE: u32 = 0x1dc;
        pub const ENTERED: u32 = 0x1e4;
        pub const KIND: u32 = 0x214;
        pub const SHOWN_220: u32 = 0x220;
        pub const SHOWN_224: u32 = 0x224;
        pub const HAS_HANDLER: u32 = 0x22c;
        pub const HANDLER: u32 = 0x230;
        pub const SELECTED: u32 = 0x234;
        pub const CLOSING: u32 = 0x238;
        pub const NOTIFIED: u32 = 0x1ac;
        pub const READY_1B4: u32 = 0x1b4;
    }

    /// The world/overlay manager's fields.
    pub mod world {
        pub const SLOT: u32 = 0xf8;
        pub const ARGUMENT: u32 = 0x428;
        pub const QUERY: u32 = 0x434;
        pub const MODE_TABLE: u32 = 0x748;
        pub const INTERFACE_CLOSE: u32 = 0x11c;
    }

    /// `cFEPopupConfirm` fields.
    pub mod popup {
        pub const LIVE: u32 = 0x40;
        pub const OPTIONS: u32 = 0xbc;
        pub const TEXT_PTR: u32 = 0xc4;
        pub const TEXT_FLAG: u32 = 0xc0;
        pub const LAYER: u32 = 0x14c;
        pub const FLAGS_154: u32 = 0x154;
        pub const FLAGS_164: u32 = 0x164;
        pub const SELECTED: u32 = 0x168;
        pub const MODE_17C: u32 = 0x17c;
        pub const CONFIG: u32 = 0x2bc;
        pub const BACKGROUND_SCALE: u32 = 0x278;
        pub const LABEL: u32 = 0x360;
        pub const OPTION_COUNT: u32 = 0xbf8;
    }

    /// `cFEStateRewardGalleryVideos` fields.
    pub mod videos {
        pub const COUNT: u32 = 0x68;
        pub const RECORDS: u32 = 0xa24;
        pub const ITEMS: u32 = 0xa28;
    }

    /// `v->vtable[0x48](v + delta, flag, target)`: the visibility call the compiled code makes on a
    /// widget it just found; the call target also sits in `a2` there.
    pub fn visible_with_target(c: &mut Cpu, widget: u64, flag: u64) -> R<u64> {
        let (receiver, target) = vslot(c, widget, VTABLE, SET_VISIBLE);
        call(c, target, &[receiver, flag, sx(target)])
    }

    /// `StrHash(name)`, then the text manager's lookup (the table and delta are read before the
    /// hash call, the target after it): the localized text object for `name`.
    pub fn lookup_text(c: &mut Cpu, name: u32) -> R<u64> {
        let engine = gpw(c, -0x848);
        let manager = rd(c, engine, 0x8c);
        let table = rd(c, manager, 4);
        let delta = c.lh(at(table, 0x20));
        let receiver = add32(manager, delta as u32);
        let hash = call(c, STR_HASH, &[name as u64])?;
        let target = rd(c, table, 0x24) as u32;
        call(c, target, &[receiver, hash])
    }

    /// `ldl`/`ldr` of 16 bytes at `from` and `sdl`/`sdr` of them at `to`.
    pub fn copy16(c: &mut Cpu, from: u32, to: u32) {
        let low = load64(c, from);
        let high = load64(c, from.wrapping_add(8));
        store64(c, to, low);
        store64(c, to.wrapping_add(8), high);
    }

    /// `sext8`: the sign-extended low byte (`sll 24; sra 24`).
    pub fn sext8(value: u64) -> u64 {
        sx((((value as u32) << 24) as i32 >> 24) as u32)
    }
}

// --- cFEStateOptionsDeviceSelect --------------------------------------------------------------

/// `cFEStateOptionsDeviceSelect::cFEStateOptionsDeviceSelect(this, a1, a2, handler, callback)`
/// (0x18d7f0): the memory-card state base, the vtable and kind (0x21), the callback (`t0`) and
/// handler (`a3`) words, the selection and closing flags cleared; without a handler the world
/// manager's close word is cleared. Returns `this`.
pub fn device_select_ctor(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    handler: u64,
    callback: u64,
) -> R<u64> {
    call(c, pc::MEMCARD_BASE_CTOR, &[this, a1, a2, handler])?;
    wr(c, this, pc::ds::HANDLER, callback);
    wr(c, this, VTABLE, pc::DEVICE_SELECT_VTABLE as u64);
    wr(c, this, 0x0c, 0x21);
    wr(c, this, pc::ds::HAS_HANDLER, handler);
    wr(c, this, pc::ds::SELECTED, 0);
    wr(c, this, pc::ds::CLOSING, 0);
    if handler == 0 {
        let engine = gpw(c, -0x848);
        let world = call(c, pc::WORLD_GET, &[engine])?;
        wr(c, world, pc::world::INTERFACE_CLOSE, 0);
    }
    Ok(this)
}
pub fn device_select_ctor_a(c: &mut Cpu) {
    adapt(c, device_select_ctor_a_entry)
}

fn device_select_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let handler = a.d(3);
    let callback = a.d(4);
    Ok(Out::raw(device_select_ctor(
        c, this, a1, a2, handler, callback,
    )?))
}

/// `cFEStateOptionsDeviceSelect::cFEStateOptionsDeviceSelect` (0x1de178, `_ctor_2`): the memory-card
/// state base with `a1 = a2 = 0` (the caller's `a3` stays live), then the vtable. Returns `this`.
pub fn device_select_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, pc::MEMCARD_BASE_CTOR, &[this, 0, 0, a3])?;
    wr(c, this, VTABLE, pc::DEVICE_SELECT_VTABLE as u64);
    Ok(this)
}
pub fn device_select_ctor_2_a(c: &mut Cpu) {
    adapt(c, device_select_ctor_2_a_entry)
}

fn device_select_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(device_select_ctor_2(c, this, a3)?))
}

/// `cFEStateOptionsDeviceSelect::~cFEStateOptionsDeviceSelect` (0x1de150): the vtable, then the
/// memory-card state base destructor with the caller's registers (the delete flags in `a1`).
pub fn device_select_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, pc::DEVICE_SELECT_VTABLE as u64);
    call(c, pc::MEMCARD_BASE_DTOR, &[this, a1, a2, a3])
}
pub fn device_select_dtor_a(c: &mut Cpu) {
    adapt(c, device_select_dtor_a_entry)
}

fn device_select_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(device_select_dtor(c, this, a1, a2, a3)?))
}

/// `FEScreenSelectProfile::FEScreenSelectProfile` (0x18ea98): the UI state constructor with the
/// caller's registers, kind 8 and the screen's vtable. Returns `this`.
pub fn select_profile_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, pc::UISTATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, 0x0c, 8);
    wr(c, this, VTABLE, pc::SELECT_PROFILE_VTABLE as u64);
    Ok(this)
}
pub fn select_profile_ctor_a(c: &mut Cpu) {
    adapt(c, select_profile_ctor_a_entry)
}

fn select_profile_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(select_profile_ctor(c, this, a1, a2, a3)?))
}

/// `cFEStateOptionsDeviceSelect_OnWidgetNotify(this, a1, event)` (0x18ddd0): events 6 and 8 ask the
/// world's query object (vtable slot `0x1b0`, with the argument at `world + 0x428`) and answer
/// `0x101` when it accepts, `0x100` when it does not (event 8 asks twice when the handler word is
/// set); 9 answers `0x100`, every other event `0x101`.
pub fn device_select_on_widget_notify(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    event: u64,
    a3: u64,
) -> R<u64> {
    let engine = gpw(c, -0x848);
    let world = call(c, pc::WORLD_GET, &[engine, a1, event, a3])?;
    match event {
        8 => {
            if rd(c, this, pc::ds::HAS_HANDLER) != 0 {
                let query = rd(c, world, pc::world::QUERY);
                let argument = rd(c, world, pc::world::ARGUMENT);
                if vcall(c, query, 0, 0x1b0, &[argument, query])? != 0 {
                    return Ok(0x101);
                }
            }
            ds_notify_ask_query(c, world)
        }
        6 => ds_notify_ask_query(c, world),
        9 => Ok(0x100),
        _ => Ok(0x101),
    }
}
pub fn device_select_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, device_select_on_widget_notify_a_entry)
}

fn device_select_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let event = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(device_select_on_widget_notify(
        c, this, a1, event, a3,
    )?))
}

/// The shared tail of `OnWidgetNotify`: the world's query object accepts (`0x101`) or not
/// (`0x100`).
fn ds_notify_ask_query(c: &mut Cpu, world: u64) -> R<u64> {
    let query = rd(c, world, pc::world::QUERY);
    let argument = rd(c, world, pc::world::ARGUMENT);
    let accepted = vcall(c, query, 0, 0x1b0, &[argument, query])?;
    Ok(if accepted != 0 { 0x101 } else { 0x100 })
}

/// `cFEStateOptionsDeviceSelect_OnWidgetAction(this, widget, event)` (0x18dea0): the device
/// screen's button handler. Event 5 (select) and 7 (confirm) take the widget's slot index
/// (`widget + 0x18`) into the state and the world; 6 closes the screen. Events below 7 answer 5,
/// the others 7 (`v0` of the dispatch).
pub fn device_select_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    event: u64,
    a3: u64,
) -> R<u64> {
    let engine = gpw(c, -0x848);
    let world = call(c, pc::WORLD_GET, &[engine, widget, event, a3])?;
    match event {
        6 => ds_action_close(c, this),
        5 => ds_action_select(c, this, widget, world),
        7 => ds_action_confirm(c, this, widget),
        _ if event < 7 => Ok(5),
        _ => Ok(7),
    }
}
pub fn device_select_on_widget_action_a(c: &mut Cpu) {
    adapt(c, device_select_on_widget_action_a_entry)
}

fn device_select_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let event = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(device_select_on_widget_action(
        c, this, widget, event, a3,
    )?))
}

/// Event 5: pick the slot of `widget` when the state is idle and a device of kind 3 is shown.
fn ds_action_select(c: &mut Cpu, this: u64, widget: u64, world: u64) -> R<u64> {
    if widget == 0 {
        return Ok(5);
    }
    let busy = rd(c, this, pc::ds::BUSY);
    if busy != 0 {
        return Ok(busy);
    }
    let kind = rd(c, this, pc::ds::KIND);
    wr(c, this, pc::ds::CLOSING, 1);
    if kind != 3 {
        return Ok(3);
    }
    if rd(c, this, pc::ds::SHOWN_224) == 0 {
        return Ok(0);
    }
    let index = rd(c, widget, 0x18);
    wr(c, this, pc::ds::SLOT, index);
    wr(c, world, pc::world::SLOT, index);
    let mode = rd(c, this, pc::ds::MODE);
    if mode == 2 && rd(c, this, pc::ds::HAS_HANDLER) != 0 {
        call(c, pc::MC_MANAGER_ACTION_A, &[world, 2, u64::MAX])?;
        wr(c, this, pc::ds::BUSY, 1);
        wr(c, this, pc::ds::PHASE, kind);
        wr(c, this, pc::ds::SLOT_DONE, 1);
        return wcall(c, this, 0x178, &[]);
    }
    let query = rd(c, world, pc::world::QUERY);
    let slot = rd(c, this, pc::ds::SLOT);
    if vcall(c, query, 0, 0x218, &[slot, query])? == 0 {
        return wcall(c, this, 0x178, &[]);
    }
    call(
        c,
        pc::MC_MANAGER_ACTION_B,
        &[world, if mode == 1 { 0 } else { 2 }],
    )?;
    wcall(c, this, 0x160, &[])
}

/// Event 6: close the screen (phase 6) unless it is already busy or closing.
fn ds_action_close(c: &mut Cpu, this: u64) -> R<u64> {
    wr(c, this, pc::ds::CLOSING, 0);
    let engine = gpw(c, -0x848);
    let world = call(c, pc::WORLD_GET, &[engine])?;
    let busy = rd(c, this, pc::ds::BUSY);
    if busy == 1 {
        return Ok(1);
    }
    let phase = rd(c, this, pc::ds::PHASE);
    if phase == 6 {
        return Ok(busy);
    }
    wr(c, this, pc::ds::ENTERED, 1);
    if matches!(phase, 0..=2) {
        vcall(c, world, pc::world::MODE_TABLE, 8, &[0, world])?;
    }
    wr(c, this, pc::ds::PHASE, 6);
    Ok(6)
}

/// Event 7: confirm the slot of `widget` when the world's query object accepts and the state is
/// in phase 1; the manager goes to mode 0 and the mode table is told `0x18`.
fn ds_action_confirm(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let busy = rd(c, this, pc::ds::BUSY);
    if busy == 1 {
        return Ok(busy);
    }
    let phase = rd(c, this, pc::ds::PHASE);
    if phase == 6 {
        return Ok(phase);
    }
    let handler = rd(c, this, pc::ds::HAS_HANDLER);
    if handler == 0 {
        return Ok(handler);
    }
    let engine = gpw(c, -0x848);
    let world = call(c, pc::WORLD_GET, &[engine])?;
    let query = rd(c, world, pc::world::QUERY);
    let argument = rd(c, world, pc::world::ARGUMENT);
    let accepted = vcall(c, query, 0, 0x1b0, &[argument, query])?;
    if accepted == 0 {
        return Ok(accepted);
    }
    let index = rd(c, widget, 0x18);
    wr(c, this, pc::ds::SLOT, index);
    wr(c, world, pc::world::SLOT, index);
    let phase = rd(c, this, pc::ds::PHASE);
    if phase != 1 {
        return Ok(index);
    }
    let query = rd(c, world, pc::world::QUERY);
    let slot = rd(c, this, pc::ds::SLOT);
    if vcall(c, query, 0, 0x218, &[slot, query])? == 0 {
        return Ok(4);
    }
    wr(c, this, pc::ds::BUSY, phase);
    wr(c, this, pc::ds::PHASE, 4);
    call(c, pc::MC_MANAGER_SET_MODE, &[world, 0])?;
    vcall(c, world, pc::world::MODE_TABLE, 8, &[0x18])
}

/// `cFEStateOptionsDeviceSelect_v37(this, mode)` (0x18e178): switches the displayed selection to
/// `mode` (a no-op when it is already `+0x234`): the selector widget and the panels (or, with a
/// handler word, the panel and both buttons) get `mode ^ 1` as their visibility.
pub fn device_select_v37(c: &mut Cpu, this: u64, mode: u64, a2: u64, a3: u64) -> R<u64> {
    let current = rd(c, this, pc::ds::SELECTED);
    let hidden = mode ^ 1;
    if current == mode {
        return Ok(current);
    }
    let hash = call(c, STR_HASH, &[pc::S_SELECTOR as u64, mode, a2, a3])?;
    let screen = rd(c, this, SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    pc::visible_with_target(c, widget, hidden)?;
    if rd(c, this, pc::ds::HAS_HANDLER) == 0 {
        let widget = find_named(c, this, pc::S_PANEL_B as u64)?;
        let last = pc::visible_with_target(c, widget, hidden)?;
        wr(c, this, pc::ds::SELECTED, mode);
        return Ok(last);
    }
    let mut last = 0;
    for name in [pc::S_PANEL_A, pc::S_BUTTON_A, pc::S_BUTTON_B] {
        let widget = find_named(c, this, name as u64)?;
        last = pc::visible_with_target(c, widget, hidden)?;
    }
    wr(c, this, pc::ds::SELECTED, mode);
    Ok(last)
}
pub fn device_select_v37_a(c: &mut Cpu) {
    adapt(c, device_select_v37_a_entry)
}

fn device_select_v37_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let mode = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(device_select_v37(c, this, mode, a2, a3)?))
}

/// `cFEStateOptionsDeviceSelect_v38(this, flag)` (0x18e2c0): with a handler word the two button
/// widgets get `flag ^ 1` as their visibility; `+0x220` becomes `flag ^ 1` either way (also the
/// answer).
pub fn device_select_v38(c: &mut Cpu, this: u64, flag: u64, a2: u64, a3: u64) -> R<u64> {
    let hidden = flag ^ 1;
    if rd(c, this, pc::ds::HAS_HANDLER) != 0 {
        let hash = call(c, STR_HASH, &[pc::S_BUTTON_A as u64, flag, a2, a3])?;
        let screen = rd(c, this, SCREEN);
        let widget = call(c, FIND_OBJECT, &[screen, hash])?;
        pc::visible_with_target(c, widget, hidden)?;
        let widget = find_named(c, this, pc::S_BUTTON_B as u64)?;
        pc::visible_with_target(c, widget, hidden)?;
    }
    wr(c, this, pc::ds::SHOWN_220, hidden);
    Ok(hidden)
}
pub fn device_select_v38_a(c: &mut Cpu) {
    adapt(c, device_select_v38_a_entry)
}

fn device_select_v38_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(device_select_v38(c, this, flag, a2, a3)?))
}

/// `cFEStateOptionsDeviceSelect_v39(this, a1, a2)` (0x18e368): the selector widget is found
/// first; then the first panel (with a handler word, from `a2 ^ 1`) or the second panel (from
/// `a1 ^ 1`) gets that visibility, `+0x224` records it and the selector gets it too.
pub fn device_select_v39(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let hash = call(c, STR_HASH, &[pc::S_SELECTOR as u64, a1, a2, a3])?;
    let screen = rd(c, this, SCREEN);
    let selector = call(c, FIND_OBJECT, &[screen, hash])?;
    let (name, flag) = if rd(c, this, pc::ds::HAS_HANDLER) != 0 {
        (pc::S_PANEL_A, a2 ^ 1)
    } else {
        (pc::S_PANEL_B, a1 ^ 1)
    };
    let panel = find_named(c, this, name as u64)?;
    pc::visible_with_target(c, panel, flag)?;
    wr(c, this, pc::ds::SHOWN_224, flag);
    wcall(c, selector, SET_VISIBLE, &[flag])
}
pub fn device_select_v39_a(c: &mut Cpu) {
    adapt(c, device_select_v39_a_entry)
}

fn device_select_v39_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(device_select_v39(c, this, a1, a2, a3)?))
}

/// `cFEStateOptionsDeviceSelect_v33(this)` (0x18e478): the first time (`+0x1ac` clear) asks the
/// engine's owner (vtable slot `0x28` at `owner + 4`) for the display with `this`, a mode
/// selector (0 normally, 1 when `+0x1bc` is 1, 2 with a handler word) and the handler word, and
/// pushes the answer to the engine's text sink. Always sets `+0x1ac` and answers 1.
pub fn device_select_v33(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, pc::ds::NOTIFIED) == 0 {
        let engine = rd(c, this, ENGINE);
        let owner = rd(c, engine, 0);
        let mode = rd(c, this, pc::ds::MODE);
        let entered = rd(c, this, pc::ds::ENTERED);
        let ready = rd(c, this, pc::ds::READY_1B4);
        let handler = rd(c, this, pc::ds::HANDLER);
        let mut selector = ((mode ^ 1) < 1) as u64;
        if (entered ^ 1) == 0 {
            selector = 0;
        }
        if ready == 0 {
            selector = 0;
        }
        if handler != 0 {
            selector = 2;
        }
        let answer = vcall(c, owner, 4, 0x28, &[this, selector, handler])?;
        if answer != 0 {
            let engine = rd(c, this, ENGINE);
            call(c, pc::TEXT_PUSH, &[addi(engine, 0x18), answer])?;
        }
    }
    wr(c, this, pc::ds::NOTIFIED, 1);
    Ok(1)
}
pub fn device_select_v33_a(c: &mut Cpu) {
    adapt(c, device_select_v33_a_entry)
}

fn device_select_v33_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(device_select_v33(c, this)?))
}

/// Offsets, slots and callees of `cFEStateOptionsDeviceSelect::displayStatus`.
mod dsd {
    use super::*;

    // Slots of the state's own table (`this + 8`).
    pub const DISPLAY_FILE_OK: u32 = 0x150;
    pub const SET_MENU_HIGHLIGHT: u32 = 0x158;
    pub const TRIGGER_DISPLAY_STATE: u32 = 0x118;
    // Fields of the state.
    pub const MODE: u32 = 0x1bc;
    pub const SCREEN_STATUS: u32 = 0x214;
    pub const LAST_DEVICE: u32 = 0x21c;
    pub const SAVE_SCREEN: u32 = 0x22c;
    // Fields of the memory-card manager.
    pub const MANAGER_DEVICE: u32 = 0x428;
    pub const MANAGER_CARD: u32 = 0x434;
    // Slots of the card (`cMemCard`: the table pointer sits at `+0`).
    pub const CARD_GET_TITLE_STRING: u32 = 0x70;
    pub const CARD_IS_FORMATTED: u32 = 0x1b8;
    pub const CARD_IS_AVAILABLE_1: u32 = 0x1a8;
    pub const CARD_IS_ACTIONABLE: u32 = 0x1b0;
    pub const CARD_IS_SLOT_DISABLED: u32 = 0x210;
    pub const CARD_HAS_FILE_NAME: u32 = 0x218;
    // Slots of the text widgets.
    pub const SET_STATIC: u32 = 0x40;
    pub const SET_USE_STATIC_COLOUR: u32 = 0xc8;
    // Callees.
    pub const NO_CARDS: u32 = 0x001d_8240;
    pub const NEXT_DEVICE: u32 = 0x001d_97e0;
    pub const CARD_ERROR_TEXT: u32 = 0x0024_1710;
    pub const SET_WRAPPED_STRING: u32 = 0x003a_0d00;
    pub const SET_WIDE_STRING: u32 = 0x003a_0e90;
    // Names.
    pub const S_MEMORY_CARD_TEXT: u32 = la(0x0046_0000, -0x1e18);
    pub const S_PERCENTAGE: u32 = la(0x0046_0000, -0x1e28);
    pub const S_SLOT_FORMAT: u32 = la(0x0046_0000, -0x1df0);
    pub const S_ARROW_LEFT: u32 = la(0x0046_0000, -0x1de0);
    pub const S_ARROW_RIGHT: u32 = la(0x0046_0000, -0x1dd0);
    // The old frame (0x770 bytes): the 800-character device text at `sp`, a slot title at
    // `sp + 0x640`, a widget name at `sp + 0x690`.
    pub const FRAME_BYTES: u32 = 0x6e0;
    pub const TITLE: u64 = 0x640;
    pub const LOOP_NAME: u64 = 0x690;
    pub const TEXT_CHARACTERS: u64 = 0x320;
}

/// `cFEStateOptionsDeviceSelect_v26` = `displayStatus(this)` (0x18e510): keeps the card panel in
/// step with the card. With the file display on: no card shows the no-cards message, otherwise
/// the display state goes to 3 (unless it is 3 already). With it still on: the menu highlight,
/// the selected device's label in "Memory card text" (the manager writes the text into a scratch
/// buffer, the text widget takes it), the device remembered at `+0x21c`, "1percentage" hidden;
/// then for slots 1 to 4 (only slot 1 unless the mode is 1) the "%dmemory card" text takes the
/// card's title string for the slot (a virtual slot fills the buffer: a real boundary) and is made
/// static or selectable (an empty, enabled slot on a formatted card is static in mode 1, only the
/// first one is selectable on a save screen, any other slot is selectable when the selected
/// device is actionable and the slot is not disabled); the two arrows are shown when a next device
/// exists either way. Whenever the display state is not 3, the slot texts end up static.
///
/// The lanes `a1..a3` are the registers the old body leaves live at each call (the inherited
/// ones until a call sets them); the callees mostly ignore them, the boundary test compares them.
pub fn device_select_display_status(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    use dsd::*;
    lend(c, FRAME_BYTES, |c, frame| -> R<()> {
        let frame = sx(frame);
        let app = gpw(c, -0x848);
        let manager = call(c, pc::WORLD_GET, &[app, a1, a2, a3])?;
        let mut lanes = [a1, a2, a3];
        if wcall(c, this, DISPLAY_FILE_OK, &lanes)? != 0 {
            let card = rd(c, manager, MANAGER_CARD);
            lanes[0] = card;
            let (receiver, target) = vslot(c, card, 0, CARD_IS_AVAILABLE_1);
            let available = call(c, target, &[receiver, lanes[0], lanes[1], lanes[2]])?;
            if available == 0 {
                // The callback takes no argument; the old body leaves the receiver in `a0`.
                call(c, NO_CARDS, &[receiver, lanes[0], lanes[1], lanes[2]])?;
            } else {
                lanes[0] = 3;
                if rd(c, this, SCREEN_STATUS) != 3 {
                    wcall(c, this, TRIGGER_DISPLAY_STATE, &lanes)?;
                }
            }
        }
        // `a3` the final slot texts see.
        let mut final_a3 = lanes[2];
        if wcall(c, this, DISPLAY_FILE_OK, &lanes)? != 0 {
            wcall(c, this, SET_MENU_HIGHLIGHT, &lanes)?;
            let device = rd(c, manager, MANAGER_DEVICE);
            // The manager's label text goes into `frame`; the text widget takes it below.
            call(
                c,
                CARD_ERROR_TEXT,
                &[manager, device, frame, TEXT_CHARACTERS],
            )?;
            lanes = [device, frame, TEXT_CHARACTERS];
            let hash = call(
                c,
                STR_HASH,
                &[S_MEMORY_CARD_TEXT as u64, lanes[0], lanes[1], lanes[2]],
            )?;
            let screen = rd(c, this, SCREEN);
            let text = call(c, FIND_OBJECT, &[screen, hash, lanes[1], lanes[2]])?;
            call(c, SET_WRAPPED_STRING, &[text, frame, lanes[1], lanes[2]])?;
            lanes[0] = frame;
            let device = rd(c, manager, MANAGER_DEVICE);
            wr(c, this, LAST_DEVICE, device);
            let hash = call(
                c,
                STR_HASH,
                &[S_PERCENTAGE as u64, lanes[0], lanes[1], lanes[2]],
            )?;
            let screen = rd(c, this, SCREEN);
            let percentage = call(c, FIND_OBJECT, &[screen, hash, lanes[1], lanes[2]])?;
            wcall(c, percentage, SET_VISIBLE, &[0, lanes[1], lanes[2]])?;

            let name = frame + LOOP_NAME;
            let title = frame + TITLE;
            let mut a3_live = lanes[2];
            let mut selectable_taken = false;
            let mut slot = 1u64;
            loop {
                let index = slot - 1;
                call(c, pc::SPRINTF, &[name, S_SLOT_FORMAT as u64, slot, a3_live])?;
                let hash = call(c, STR_HASH, &[name, S_SLOT_FORMAT as u64, slot, a3_live])?;
                let screen = rd(c, this, SCREEN);
                let text = call(c, FIND_OBJECT, &[screen, hash, slot, a3_live])?;
                let card = rd(c, manager, MANAGER_CARD);
                // The card writes the slot's title into `title` (a virtual slot: the real
                // boundary); the text widget takes it.
                vcall(c, card, 0, CARD_GET_TITLE_STRING, &[index, title, card])?;
                call(c, SET_WIDE_STRING, &[text, title, title, card])?;
                a3_live = card;
                // An empty, enabled slot on a formatted card (no file name, not disabled).
                let mut empty = None;
                let named = rd(c, manager, MANAGER_CARD);
                if vcall(c, named, 0, CARD_HAS_FILE_NAME, &[index, named, card])? == 0 {
                    let checked = rd(c, manager, MANAGER_CARD);
                    if vcall(
                        c,
                        checked,
                        0,
                        CARD_IS_SLOT_DISABLED,
                        &[index, checked, card],
                    )? == 0
                    {
                        let formatted = rd(c, manager, MANAGER_CARD);
                        let answer = vcall(
                            c,
                            formatted,
                            0,
                            CARD_IS_FORMATTED,
                            &[formatted, checked, card],
                        )?;
                        if answer != 0 {
                            empty = Some(checked);
                        }
                    }
                }
                if let Some(a2) = empty {
                    if rd(c, this, MODE) != 1 && !selectable_taken && rd(c, this, SAVE_SCREEN) != 0
                    {
                        // The one selectable slot of a save screen.
                        selectable_taken = true;
                        wcall(c, text, SET_STATIC, &[0, a2, card])?;
                        wcall(c, text, SET_USE_STATIC_COLOUR, &[0, a2, card])?;
                    } else {
                        wcall(c, text, SET_USE_STATIC_COLOUR, &[1, a2, card])?;
                        wcall(c, text, SET_STATIC, &[1, a2, card])?;
                    }
                } else {
                    let current = rd(c, manager, MANAGER_CARD);
                    let selected = rd(c, manager, MANAGER_DEVICE);
                    let actionable = vcall(
                        c,
                        current,
                        0,
                        CARD_IS_ACTIONABLE,
                        &[selected, current, card],
                    )?;
                    if actionable == 0 {
                        wcall(c, text, SET_USE_STATIC_COLOUR, &[1, current, card])?;
                        wcall(c, text, SET_STATIC, &[1, current, card])?;
                    } else {
                        let again = rd(c, manager, MANAGER_CARD);
                        let disabled =
                            vcall(c, again, 0, CARD_IS_SLOT_DISABLED, &[index, again, card])?;
                        let flag = (disabled != 0) as u64;
                        wcall(c, text, SET_STATIC, &[flag, again, card])?;
                        wcall(c, text, SET_USE_STATIC_COLOUR, &[flag, again, card])?;
                    }
                }
                slot += 1;
                if slot >= 5 || (rd(c, this, MODE) != 1 && slot >= 2) {
                    break;
                }
            }

            let device = rd(c, manager, MANAGER_DEVICE);
            let next = call(c, NEXT_DEVICE, &[this, manager, device, 1])?;
            ds_arrow(c, this, manager, S_ARROW_LEFT, device, 1, next == u64::MAX)?;
            let device = rd(c, manager, MANAGER_DEVICE);
            let next = call(c, NEXT_DEVICE, &[this, manager, device, 0])?;
            ds_arrow(c, this, manager, S_ARROW_RIGHT, device, 0, next == u64::MAX)?;
            final_a3 = 0;
        }
        if rd(c, this, SCREEN_STATUS) != 3 {
            let name = frame + TITLE;
            let mut slot = 1u64;
            loop {
                call(
                    c,
                    pc::SPRINTF,
                    &[name, S_SLOT_FORMAT as u64, slot, final_a3],
                )?;
                let hash = call(c, STR_HASH, &[name, S_SLOT_FORMAT as u64, slot, final_a3])?;
                let screen = rd(c, this, SCREEN);
                let text = call(c, FIND_OBJECT, &[screen, hash, slot, final_a3])?;
                wcall(c, text, SET_USE_STATIC_COLOUR, &[0, slot, final_a3])?;
                wcall(c, text, SET_STATIC, &[1, slot, final_a3])?;
                slot += 1;
                if slot >= 5 || (rd(c, this, MODE) != 1 && slot >= 2) {
                    break;
                }
            }
        }
        Ok(())
    })
}
pub fn device_select_display_status_a(c: &mut Cpu) {
    adapt(c, device_select_display_status_a_entry)
}

fn device_select_display_status_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    device_select_display_status(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// `displayStatus`, one arrow: found by name and hidden or shown through the visible slot (the
/// slot's target also sits in `a2`, as the compiled call leaves it).
fn ds_arrow(
    c: &mut Cpu,
    this: u64,
    manager: u64,
    name: u32,
    device: u64,
    a3: u64,
    hidden: bool,
) -> R<()> {
    let hash = call(c, STR_HASH, &[name as u64, manager, device, a3])?;
    let screen = rd(c, this, SCREEN);
    let arrow = call(c, FIND_OBJECT, &[screen, hash, device, a3])?;
    let (receiver, target) = vslot(c, arrow, VTABLE, SET_VISIBLE);
    call(c, target, &[receiver, !hidden as u64, sx(target), a3])?;
    Ok(())
}

/// `cFEStateOptionsDeviceSelect_Init(this)` (0x18d868): creates the device screen from the
/// engine, starts it, hides both panels, shows the panel/buttons/text of the mode (1: device
/// list, else with or without a handler word), fills the three label widgets and the four slot
/// widgets (`sprintf`-named, slot index at `+0x18`, text, colour, and for modes other than 1
/// the slots from the second on hidden with their label cleared). Answers 0.
pub fn device_select_init(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let hash = call(c, STR_HASH, &[pc::S_SCREEN as u64, a1, a2, a3])?;
    let screen = call(c, pc::CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, SCREEN, screen);
    if screen == 0 {
        return Ok(0);
    }
    call(c, pc::START_SCREEN, &[screen, 0, 0])?;
    for name in [pc::S_PANEL_A, pc::S_PANEL_B] {
        let panel = find_named(c, this, name as u64)?;
        wcall(c, panel, SET_VISIBLE, &[0])?;
    }
    let text = ds_init_panels(c, this)?;
    ds_init_labels(c, this, text)?;
    ds_init_slots(c, this)?;
    Ok(0)
}
pub fn device_select_init_a(c: &mut Cpu) {
    adapt(c, device_select_init_a_entry)
}

fn device_select_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(device_select_init(c, this, a1, a2, a3)?))
}

/// `Init`, the mode block: the text object of the mode (the device-list text for mode 1, else
/// the profile or card text by handler word) and the panel/button widgets it shows.
fn ds_init_panels(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, pc::ds::MODE) == 1 {
        let text = pc::lookup_text(c, pc::S_TEXT_MODE1)?;
        let panel = find_named(c, this, pc::S_PANEL_B as u64)?;
        wcall(c, panel, SET_VISIBLE, &[1])?;
        let button = find_named(c, this, pc::S_BUTTON_MODE1 as u64)?;
        let other = find_named(c, this, pc::S_BUTTON_B as u64)?;
        pc::visible_with_target(c, other, 0)?;
        wcall(c, button, SET_VISIBLE, &[1])?;
        let last = find_named(c, this, pc::S_BUTTON_A as u64)?;
        wcall(c, last, SET_VISIBLE, &[0])?;
        return Ok(text);
    }
    if rd(c, this, pc::ds::HAS_HANDLER) != 0 {
        let text = pc::lookup_text(c, pc::S_TEXT_PROFILE)?;
        let panel = find_named(c, this, pc::S_PANEL_A as u64)?;
        wcall(c, panel, SET_VISIBLE, &[1])?;
        let button = find_named(c, this, pc::S_BUTTON_PROFILE as u64)?;
        wcall(c, button, SET_VISIBLE, &[1])?;
        return Ok(text);
    }
    let text = pc::lookup_text(c, pc::S_TEXT_CARD)?;
    let panel = find_named(c, this, pc::S_PANEL_B as u64)?;
    wcall(c, panel, SET_VISIBLE, &[1])?;
    let button = find_named(c, this, pc::S_BUTTON_CARD as u64)?;
    let other = find_named(c, this, pc::S_BUTTON_B as u64)?;
    pc::visible_with_target(c, other, 0)?;
    wcall(c, button, SET_VISIBLE, &[1])?;
    let last = find_named(c, this, pc::S_BUTTON_A as u64)?;
    wcall(c, last, SET_VISIBLE, &[0])?;
    Ok(text)
}

/// `Init`, the label block: the title gets the mode's text, the two lines the empty string.
fn ds_init_labels(c: &mut Cpu, this: u64, text: u64) -> R<()> {
    let title = find_named(c, this, pc::S_TITLE as u64)?;
    call(c, pc::SET_TEXT_BUFFER, &[title, text])?;
    for name in [pc::S_LINE_A, pc::S_LINE_B] {
        let line = find_named(c, this, name as u64)?;
        call(c, pc::SET_STRING, &[line, pc::S_EMPTY as u64])?;
    }
    Ok(())
}

/// `Init`, the slot block: the four slot widgets (named by `sprintf` into a scratch buffer) get
/// their index, the slot text and colour and visible state; outside mode 1 the slots from the
/// second on are hidden and their label widget (second `sprintf` name) is cleared.
fn ds_init_slots(c: &mut Cpu, this: u64) -> R<()> {
    let text = pc::lookup_text(c, pc::S_SLOT_TEXT)?;
    lend(c, 0x20, |c, buffer| -> R<()> {
        let buffer = sx(buffer);
        for index in 1u32..5 {
            call(
                c,
                pc::SPRINTF,
                &[buffer, pc::S_SLOT_FORMAT as u64, index as u64],
            )?;
            let slot = find_named(c, this, buffer)?;
            wr(c, slot, 0x18, (index - 1) as u64);
            call(c, pc::SET_TEXT_BUFFER, &[slot, text])?;
            pc::copy16(c, pc::SLOT_COLOUR, at(slot, 0x88));
            wcall(c, slot, 0xc8, &[1])?;
            if rd(c, this, pc::ds::MODE) != 1 && index >= 2 {
                wcall(c, slot, 0x40, &[1])?;
                wcall(c, slot, SET_VISIBLE, &[0])?;
                call(
                    c,
                    pc::SPRINTF,
                    &[buffer, pc::S_SLOT_LABEL_FORMAT as u64, index as u64],
                )?;
                let label = find_named(c, this, buffer)?;
                wcall(c, label, SET_VISIBLE, &[0])?;
                call(c, pc::SET_STRING, &[label, buffer])?;
            }
        }
        Ok(())
    })
}

// --- cFEPopupConfirm --------------------------------------------------------------------------

/// `cFEPopupConfirm_Rebuild(this)` (0x1c5dd8): with a configuration word (`+0x2bc`) set, resets
/// the layout, applies the configuration (`this + 0xbc`) and the 12-byte background scale (`this +
/// 0x278`, handed through a scratch vector) and calls the popup's vtable slot `0x30` with 0.
/// Without it answers 0.
pub fn popup_confirm_rebuild(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let config = rd(c, this, pc::popup::CONFIG);
    if config == 0 {
        return Ok(config);
    }
    call(c, pc::POPUP_RESET_LAYOUT, &[this, a1, a2, a3])?;
    call(
        c,
        pc::POPUP_APPLY_CONFIG,
        &[this, addi(this, pc::popup::OPTIONS as i32)],
    )?;
    lend(c, 0x10, |c, scale| {
        let low = load64(c, at(this, pc::popup::BACKGROUND_SCALE));
        let high = rd(c, this, pc::popup::BACKGROUND_SCALE + 8);
        store64(c, scale, low);
        c.sw(scale.wrapping_add(8), high);
        call(c, pc::POPUP_APPLY_BACKGROUND_SCALE, &[this, sx(scale)])
    })?;
    wcall(c, this, 0x30, &[0])
}
pub fn popup_confirm_rebuild_a(c: &mut Cpu) {
    adapt(c, popup_confirm_rebuild_a_entry)
}

fn popup_confirm_rebuild_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(popup_confirm_rebuild(c, this, a1, a2, a3)?))
}

/// `cFEPopupConfirm::cFEPopupConfirm(this, a1, a2, text, yes_only, no_buttons, layer, pass_update,
/// snow_flake)` (0x1d99c8): the popup base with the caller's eight registers, the vtable, the
/// layout mode (`+0x17c`: 1, or 2 and `+0x14c` = 4 with the flag at `gp - 0x10b4` set) and the
/// button setup (`InitButtons`, whose last argument is the caller's stack word at `stack`).
/// Returns `this`.
#[allow(clippy::too_many_arguments)]
pub fn popup_confirm_ctor(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    text: u64,
    yes_only: u64,
    no_buttons: u64,
    layer: u64,
    pass_update: u64,
    stack: u32,
) -> R<u64> {
    call(
        c,
        pc::POPUP_BASE_CTOR,
        &[this, a1, a2, text, yes_only, no_buttons, layer, pass_update],
    )?;
    wr(c, this, VTABLE, pc::POPUP_VTABLE as u64);
    if gpw(c, -0x10b4) != 0 {
        wr(c, this, pc::popup::MODE_17C, 2);
        wr(c, this, pc::popup::LAYER, 4);
    } else {
        wr(c, this, pc::popup::MODE_17C, 1);
    }
    let snow_flake = c.lw(stack);
    call(
        c,
        pc::POPUP_INIT_BUTTONS,
        &[
            this,
            text,
            yes_only,
            no_buttons,
            layer,
            pass_update,
            snow_flake,
        ],
    )?;
    Ok(this)
}

/// The adapter reads the ninth argument (the caller's `sp + 0`) when `InitButtons` needs it.
pub fn popup_confirm_ctor_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let a1 = abi::arg64(c, 1);
    let a2 = abi::arg64(c, 2);
    let text = abi::arg64(c, 3);
    let yes_only = abi::arg64(c, 4);
    let no_buttons = abi::arg64(c, 5);
    let layer = abi::arg64(c, 6);
    let pass_update = abi::arg64(c, 7);
    let stack = c.g[SP][0] as u32;
    if let Ok(value) = popup_confirm_ctor(
        c,
        this,
        a1,
        a2,
        text,
        yes_only,
        no_buttons,
        layer,
        pass_update,
        stack,
    ) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// `cFEPopupConfirm_InitButtons(this, text, yes_only, no_buttons, layer, pass_update)` (0x1d9a80):
/// the Yes and No option texts, the layer word (`+0x14c`), the message text (`text`, or the empty
/// default) copied to `+0x360`, the option count (`+0xbf8`: 0 with `no_buttons`, 1 with
/// `yes_only`, else 2) and selection, the text pointer into the options, and a rebuild of a live
/// popup. Answers the rebuild's result, or 0.
pub fn popup_confirm_init_buttons(
    c: &mut Cpu,
    this: u64,
    text: u64,
    yes_only: u64,
    no_buttons: u64,
    layer: u64,
    pass_update: u64,
) -> R<u64> {
    let options = addi(this, pc::popup::OPTIONS as i32);
    let yes = call(c, STR_HASH, &[pc::S_YES as u64, text, yes_only, no_buttons])?;
    call(c, pc::POPUP_SET_OPTION_TEXT_ID, &[options, 0, yes])?;
    let no = call(c, STR_HASH, &[pc::S_NO as u64])?;
    call(c, pc::POPUP_SET_OPTION_TEXT_ID, &[options, 1, no])?;
    wr(c, this, pc::popup::LAYER, layer);
    wr(c, this, pc::popup::OPTIONS, 2);
    wr(c, this, pc::popup::SELECTED, 0);
    wr(c, this, pc::popup::FLAGS_154, 0);
    wr(c, this, pc::popup::FLAGS_164, 0);
    let label = addi(this, pc::popup::LABEL as i32);
    if text != 0 {
        call(c, pc::USTR_COPY, &[label, text])?;
    } else {
        call(c, pc::USTR_FROM_ASCII, &[label, pc::S_EMPTY as u64])?;
    }
    call(c, pc::USTR_COPY, &[label, text])?;
    if no_buttons != 0 {
        wr(c, this, pc::popup::OPTION_COUNT, 0);
        wr(c, options, 0x98, 1);
        wr(c, options, 0, 0);
    } else {
        if yes_only == 0 {
            wr(c, this, pc::popup::OPTION_COUNT, 2);
        } else {
            wr(c, this, pc::popup::OPTION_COUNT, 1);
            wr(c, options, 0, 1);
        }
        wr(c, options, 0x98, pass_update);
    }
    wr(c, options, 8, label);
    wr(c, options, 4, 1);
    let live = rd(c, this, pc::popup::LIVE);
    if live == 0 {
        return Ok(live);
    }
    call(c, pc::POPUP_REBUILD, &[this])
}
pub fn popup_confirm_init_buttons_a(c: &mut Cpu) {
    adapt(c, popup_confirm_init_buttons_a_entry)
}

fn popup_confirm_init_buttons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    let yes_only = a.d(2);
    let no_buttons = a.d(3);
    let layer = a.d(4);
    let pass_update = a.d(5);
    Ok(Out::raw(popup_confirm_init_buttons(
        c,
        this,
        text,
        yes_only,
        no_buttons,
        layer,
        pass_update,
    )?))
}

/// `cFEPopupConfirm_v26(this, text, option)` (0x1d9bd0): sets the text of option 0, of option 1
/// (only when the popup already has two options) or, for any other `option`, of option 2 (which
/// makes it a three-option popup), then rebuilds a live popup. Answers the rebuild's result, or 0.
pub fn popup_confirm_v26(c: &mut Cpu, this: u64, text: u64, option: u64, a3: u64) -> R<u64> {
    let options = addi(this, pc::popup::OPTIONS as i32);
    if option == 0 {
        pc_popup_set_option_text(c, options, addi(this, 0x9a0), 0, text, option, a3)?;
    } else if option == 1 {
        if (rd(c, this, pc::popup::OPTION_COUNT) as i64) >= 2 {
            pc_popup_set_option_text(c, options, addi(this, 0xa68), 1, text, option, a3)?;
        }
    } else {
        wr(c, this, pc::popup::OPTIONS, 3);
        wr(c, this, pc::popup::OPTION_COUNT, 3);
        pc_popup_set_option_text(c, options, addi(this, 0xb30), 2, text, option, a3)?;
    }
    let live = rd(c, this, pc::popup::LIVE);
    if live == 0 {
        return Ok(live);
    }
    call(c, pc::POPUP_REBUILD, &[this])
}
pub fn popup_confirm_v26_a(c: &mut Cpu) {
    adapt(c, popup_confirm_v26_a_entry)
}

fn popup_confirm_v26_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    let option = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(popup_confirm_v26(c, this, text, option, a3)?))
}

/// Copies `text` into the option string at `target` and sets option `index` to it.
fn pc_popup_set_option_text(
    c: &mut Cpu,
    options: u64,
    target: u64,
    index: u64,
    text: u64,
    option: u64,
    a3: u64,
) -> R<()> {
    call(c, pc::USTR_COPY, &[target, text, option, a3])?;
    call(c, pc::POPUP_SET_OPTION_STRING, &[options, index, target])?;
    Ok(())
}

/// `cFEPopupConfirm_v27(this, text)` (0x1d9ca8): a valid (non-empty) `text` is copied to `+0x360`
/// and made the popup's text (`+0xc4`, flag `+0xc0`), then a live popup is rebuilt; no `text`
/// leaves the caller's `v0`.
pub fn popup_confirm_v27(c: &mut Cpu, this: u64, text: u64, a2: u64, a3: u64) -> R<Option<u64>> {
    if text == 0 {
        return Ok(None);
    }
    let valid = call(c, pc::USTR_CHECK, &[text, text, a2, a3])?;
    if valid == 0 {
        return Ok(Some(valid));
    }
    let label = addi(this, pc::popup::LABEL as i32);
    call(c, pc::USTR_COPY, &[label, text])?;
    let live = rd(c, this, pc::popup::LIVE);
    wr(c, this, pc::popup::TEXT_PTR, label);
    wr(c, this, pc::popup::TEXT_FLAG, 1);
    if live == 0 {
        return Ok(Some(live));
    }
    Ok(Some(call(c, pc::POPUP_REBUILD, &[this])?))
}
pub fn popup_confirm_v27_a(c: &mut Cpu) {
    adapt(c, popup_confirm_v27_a_entry)
}

fn popup_confirm_v27_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(popup_confirm_v27(c, this, text, a2, a3)?.map_or(Out::VOID, Out::raw))
}

/// `cFEPopupConfirm_v25(this, selected)` (0x1d9d18): stores the selection (`+0x168`) and rebuilds
/// a live popup. Answers the rebuild's result, or 0.
pub fn popup_confirm_v25(c: &mut Cpu, this: u64, selected: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, pc::popup::SELECTED, selected);
    let live = rd(c, this, pc::popup::LIVE);
    if live == 0 {
        return Ok(live);
    }
    call(c, pc::POPUP_REBUILD, &[this, selected, a2, a3])
}
pub fn popup_confirm_v25_a(c: &mut Cpu) {
    adapt(c, popup_confirm_v25_a_entry)
}

fn popup_confirm_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selected = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(popup_confirm_v25(c, this, selected, a2, a3)?))
}

// --- cFEStateRewardGalleryVideos --------------------------------------------------------------

/// `cFEStateRewardGalleryVideos::cFEStateRewardGalleryVideos(this, a1, a2, a3)` (0x1d15f8): the
/// gallery base with `a2` sign-extended from its low byte and `t0 = 6`, the vtable, and the record
/// pointer and the two item slots cleared. Returns `this`.
pub fn videos_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, pc::GALLERY_CTOR, &[this, a1, pc::sext8(a2), a3, 6])?;
    wr(c, this, pc::videos::RECORDS, 0);
    wr(c, this, VTABLE, pc::VIDEOS_VTABLE as u64);
    wr(c, this, pc::videos::ITEMS + 4, 0);
    wr(c, this, pc::videos::ITEMS, 0);
    Ok(this)
}
pub fn videos_ctor_a(c: &mut Cpu) {
    adapt(c, videos_ctor_a_entry)
}

fn videos_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(videos_ctor(c, this, a1, a2, a3)?))
}

/// `cFEStateRewardGalleryVideos_GetIconPath` (0x1d1660): the icon path string.
pub fn videos_get_icon_path() -> u64 {
    sx(pc::VIDEOS_ICON_PATH)
}
const_adapter!(videos_get_icon_path_a, videos_get_icon_path);

/// `cFEStateRewardGalleryVideos_v26(this, index)` (0x1d1670): finds the gallery texture named by
/// the first four characters of item `index`'s record (`strncpy` into a scratch name, terminated).
pub fn videos_v26(c: &mut Cpu, this: u64, index: u64, a3: u64) -> R<u64> {
    lend(c, 0x10, |c, name| {
        let item = add32(this, (index as u32) << 2);
        let record = rd(c, item, pc::videos::ITEMS);
        let source = rd(c, record, 8);
        call(c, pc::STRNCPY, &[sx(name), source, 4, a3])?;
        c.sb(name.wrapping_add(4), 0);
        call(c, pc::GALLERY_FIND_TEXTURE, &[this, sx(name)])
    })
}
pub fn videos_v26_a(c: &mut Cpu) {
    adapt(c, videos_v26_a_entry)
}

fn videos_v26_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    let a3 = a.d(3);
    Ok(Out::raw(videos_v26(c, this, index, a3)?))
}

/// `cFEStateRewardGalleryVideos_InitButtons(this)` (0x1d16c0): the backend interface 13's item
/// count and record table (`+0x24` of the records source) are read; the state's item slots
/// (`+0xa28`) are filled with the 16-byte records in order and the item count (`+0x68`) follows.
/// Answers the records source with no items, else the address of the last slot written.
pub fn videos_init_buttons(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let library = call(c, pc::BE_GET_INSTANCE, &[this, a1, a2, a3])?;
    let interface = call(c, pc::BE_GET_INTERFACE, &[library, 0xd])?;
    let count = call(c, pc::IFACE_COUNT, &[interface])?;
    wr(c, this, pc::videos::COUNT, 0);
    let source = call(c, pc::IFACE_RECORDS, &[])?;
    let records = rd(c, source, 0x24);
    wr(c, this, pc::videos::RECORDS, records);
    if (count as i64) <= 0 {
        return Ok(source);
    }
    let items = addi(this, pc::videos::ITEMS as i32);
    let mut done = 0u64;
    let written = loop {
        let index = rd(c, this, pc::videos::COUNT);
        let offset = sx((done as u32) << 4);
        let table = rd(c, this, pc::videos::RECORDS);
        done = add32(done, 1);
        let entry = sx((index as u32) << 2);
        let more = (done as i64) < (count as i64);
        let record = add32(table, offset as u32);
        let slot = add32(items, entry as u32);
        c.sw(slot as u32, record);
        wr(c, this, pc::videos::COUNT, add32(index, 1));
        if !more {
            break slot;
        }
    };
    Ok(written)
}
pub fn videos_init_buttons_a(c: &mut Cpu) {
    adapt(c, videos_init_buttons_a_entry)
}

fn videos_init_buttons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(videos_init_buttons(c, this, a1, a2, a3)?))
}

/// `cFEStateRewardGalleryVideos_ClearItemFlags(this)` (0x1d1758): the item count, the record
/// pointer and the two item slots cleared. Answers `this + 0xa24`.
pub fn videos_clear_item_flags(c: &mut Cpu, this: u64) -> u64 {
    wr(c, this, pc::videos::COUNT, 0);
    wr(c, this, pc::videos::RECORDS, 0);
    wr(c, this, pc::videos::ITEMS + 4, 0);
    wr(c, this, pc::videos::ITEMS, 0);
    add32(this, pc::videos::RECORDS)
}
pub fn videos_clear_item_flags_a(c: &mut Cpu) {
    adapt(c, videos_clear_item_flags_a_entry)
}

fn videos_clear_item_flags_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(videos_clear_item_flags(c, this)))
}

// --- MCManager --------------------------------------------------------------------------------

/// `MCManager_SetMode(this, mode)` (0x23d570): stores the mode (`+0xb8`); mode 1 also sets the
/// countdown to 60 (`+0x108`), the 1.0f at `+0x110` and the word at `gp - 0x512c` at `+0x114`.
/// Mode 0 leaves the caller's `v0`, the others answer `0x3c`.
pub fn mc_manager_set_mode(c: &mut Cpu, this: u64, mode: u64) -> Option<u64> {
    wr(c, this, 0xb8, mode);
    if mode == 0 {
        return None;
    }
    if mode == 1 {
        let ratio = gpw(c, -0x512c);
        wr(c, this, 0x108, 0x3c);
        wr(c, this, 0x110, 0x3f80_0000);
        wr(c, this, 0x114, ratio);
    }
    Some(0x3c)
}
pc_tail_leaf_adapter!(
    mc_manager_set_mode_a,
    mc_manager_set_mode,
    this = 0,
    mode = 1
);

// =============================================================================================
// Part pd.

// ---------------------------------------------------------------------------------------------
// Part D: `LoadIndicator` (the loading spinner of the memory-card screens) and the replay menu
// screen `OVScreenReplayMenu` (the pause overlay of the replay viewer).

/// Layouts, addresses and the private helpers of the typed bodies below (reached as `pd::NAME`).
mod pd {
    use super::*;
    use crate::ps2f::FpuF32;

    /// gp word: the application object (`SSXApp`): `+0x84` the game, `+0x8c` the UI engine,
    /// `+0xb0` the eight pad objects.
    pub const APP: i32 = -0x848;
    /// gp word: the graphics manager.
    pub const GFX: i32 = -0x854;
    /// gp word: the length of the replay time line (315.0).
    pub const TIME_LINE_LENGTH: i32 = -0x54f8;
    /// The game module's replay word (typed `GameModule` read).
    pub fn game_replay(c: &mut Cpu, game: u64) -> u64 {
        sx(c.read_object::<GameModule, _>(game as u32, |g| g.replay))
    }

    /// The game module's UI engine word (`game->fonts` owner, typed read).
    pub fn game_ui(c: &mut Cpu, game: u64) -> u64 {
        sx(c.read_object::<GameModule, _>(game as u32, |g| g.ui_engine))
    }
    pub const APP_GAME: u32 = 0x84;
    pub const APP_UI: u32 = 0x8c;
    pub const APP_PADS: u32 = 0xb0;

    /// gp words of the pause-mode stack (`cPauseState`): the flags in force, the index of the top
    /// entry; the stack itself and the flags table by mode.
    pub const PAUSE_FLAGS: i32 = -0x6a0;
    pub const PAUSE_INDEX: i32 = -0x69c;
    pub const PAUSE_STACK: u32 = la(0x0053_0000, 0x66e8);
    pub const PAUSE_FLAGS_TABLE: u32 = la(0x0044_0000, 0x28f0);

    /// `LoadIndicator` layout.
    pub mod li {
        pub const TEXT: u32 = 0x0;
        pub const BUSY: u32 = 0x4;
        pub const TIMER: u32 = 0x8;
        pub const FONT: u32 = 0xc;
    }

    /// `OVScreenReplayMenu` layout (the UI state's own fields start at `0x98`).
    pub mod rm {
        pub const ENGINE: u32 = 0x10;
        pub const SCREEN: u32 = 0x40;
        pub const FIELD_48: u32 = 0x48;
        pub const FIELD_4C: u32 = 0x4c;
        pub const FIELD_54: u32 = 0x54;
        pub const HALF_58: u32 = 0x58;
        /// The constructor's third argument.
        pub const ARG3: u32 = 0x98;
        /// The menu popup is open.
        pub const SHOWN: u32 = 0x9c;
        /// The time line is hidden.
        pub const TIMELINE_HIDDEN: u32 = 0xa0;
        /// The help panel: its y, its speed and its two end stops.
        pub const BOTTOM_Y: u32 = 0xa4;
        pub const BOTTOM_DY: u32 = 0xa8;
        pub const MIN_Y: u32 = 0xac;
        pub const MAX_Y: u32 = 0xb0;
        /// A loaded replay (no Save Replay item).
        pub const LOADED: u32 = 0xb4;
    }

    /// UI widget fields.
    pub const WIDGET_NAME: u32 = 0x38;
    pub const WIDGET_POSITION: u32 = 0x44;
    pub const WIDGET_ATTRIBUTES: u32 = 0x90;
    pub const MENU_SCROLL_ITEM: u32 = 0x95;
    pub const MENU_SELECTED: u32 = 0xa0;
    pub const ITEM_CHOICE: u32 = 0x18;

    /// The UI input object's virtual slots (byte offsets into the table behind `+8`).
    pub const INPUT_IS_START: u32 = 0x18;
    pub const INPUT_IS_NEXT: u32 = 0x28;
    pub const INPUT_IS_PREVIOUS: u32 = 0x30;
    pub const INPUT_IS_UP: u32 = 0x88;
    pub const INPUT_IS_DOWN: u32 = 0x90;
    /// The sound object's `playSound` slot (its table pointer sits at `+0`).
    pub const SOUND_PLAY: u32 = 0x10;

    /// Strings (`.rodata`).
    pub const STR_LOADING_FONT_OWNER: u32 = la(0x0047_0000, -0x1288);
    pub const STR_FEFONT: u32 = la(0x004a_0000, 0x21f0);
    pub const STR_SAVE_ITEM: u32 = la(0x0047_0000, 0x1bf0);
    pub const STR_EXIT_ITEM: u32 = la(0x0047_0000, 0x1c08);
    pub const STR_CONTINUE_ITEM: u32 = la(0x0047_0000, 0x1c20);
    pub const STR_HIDE_HELP: u32 = la(0x0047_0000, 0x1c30);
    pub const STR_SHOW_HELP: u32 = la(0x0047_0000, 0x1bb0);
    pub const STR_MENU_POPUP: u32 = la(0x0047_0000, 0x1ba0);
    pub const STR_MENU: u32 = la(0x0047_0000, 0x1be0);
    pub const STR_PERCENT_COMPLETE: u32 = la(0x0047_0000, 0x1cc8);
    pub const STR_CAMERA: u32 = la(0x004a_0000, 0x2730);
    pub const STR_BOTTOM: u32 = la(0x004a_0000, 0x2728);
    pub const STR_TOP: u32 = la(0x004a_0000, 0x2720);
    pub const STR_HIDE_TIMELINE: u32 = la(0x0047_0000, 0x1bc0);
    pub const STR_SHOW_TIMELINE: u32 = la(0x0047_0000, 0x1bd0);
    pub const STR_TRANSITION_OUT: u32 = la(0x0047_0000, -0x1fb0);
    pub const STR_PERCENT_D: u32 = la(0x004a_0000, 0x2138);

    /// Code the bodies call (register-level or held elsewhere).
    pub const EVAL_BOOL: u32 = 0x0032_0c48;
    pub const HIDE_OBJECT: u32 = 0x0039_e8b8;
    pub const SHOW_OBJECT: u32 = 0x0039_e948;
    pub const SET_STRING: u32 = 0x003a_0c50;
    pub const SPRINTF: u32 = 0x0041_7828;
    pub const OVERLAY_UPDATE: u32 = 0x0020_e900;
    pub const UPDATE_CAMERA_TEXT: u32 = 0x0020_e6b0;
    pub const UPDATE_PROGRESS_BAR: u32 = 0x0020_e818;
    pub const UPDATE_CAMERA_SELECT: u32 = 0x0026_fa78;
    pub const END_PLAYBACK: u32 = 0x0026_f980;
    pub const START_AUTO_REPLAY: u32 = 0x0027_06b8;
    pub const REPLAY_HANDLE_INPUT: u32 = 0x0026_fb88;
    pub const QUIT_TO_LOAD_SCREEN: u32 = 0x0023_0488;
    pub const OPEN_SCREEN: u32 = 0x0020_ab50;
    pub const CLOSE_TOP_STATES: u32 = 0x0039_f190;
    pub const LOOKUP_VALUE: u32 = 0x0039_c778;
    pub const START_THREAD: u32 = 0x0039_c870;
    pub const UISTATE_CTOR: u32 = 0x0039_e2a0;
    pub const UISTATE_DTOR: u32 = 0x0039_e390;
    pub const FONT_LOOKUP: u32 = 0x0039_83f0;
    pub const MEASURE_TEXT: u32 = 0x0039_21f0;
    pub const DRAW_TEXT: u32 = 0x0039_1e30;

    /// The UI state vtable the replay menu stores while it is constructed or destroyed, and its
    /// own table.
    pub const BASE_VTABLE: u32 = la(0x0047_0000, 0x4e08);
    pub const MENU_VTABLE: u32 = la(0x0047_0000, 0x4aa8);

    // -----------------------------------------------------------------------------------------
    // `LoadIndicator_Draw` blocks.

    /// The unsigned int a virtual getter returns as a float (`cvt.s.w` of the low word when the
    /// whole register is non-negative, else the halved value with its sticky bit, doubled).
    pub fn unsigned_to_float(value: u64) -> FpuF32 {
        if (value as i64) < 0 {
            let halved = (value & 1) | sx((value as u32) >> 1);
            let half = FpuF32::from_i32(halved as u32 as i32);
            half + half
        } else {
            FpuF32::from_i32(value as u32 as i32)
        }
    }

    /// The statics of the draw (first run): the init flag and the 3.0 x 3.0 shadow offset.
    pub fn draw_statics(c: &mut Cpu) {
        if gpw(c, 0x1dc0) == 0 {
            let flag = gp_at(c, 0x1dc0);
            let shadow_y = gp_at(c, 0x1dbc);
            let shadow_x = gp_at(c, 0x1db8);
            c.sw(flag, 1);
            c.sw(shadow_y, 0x4040_0000);
            c.sw(shadow_x, 0x4040_0000);
        }
    }

    /// `|timer - 1.0|` (the width of the sliding bar), as float bits.
    pub fn draw_phase(timer: u32) -> u32 {
        let delta = FpuF32(timer) - FpuF32::ONE;
        if delta.lt(FpuF32::ZERO) {
            (-delta).0
        } else {
            delta.0
        }
    }

    /// Duplicates the current draw-state record (0x14 bytes) behind itself, advances the pointer
    /// and calls the renderer's slots `0xa8` and `0xf8` (push view, push state).
    pub fn draw_push_state(c: &mut Cpu) -> R<()> {
        let gfx0 = gpw(c, GFX);
        let state = rd(c, gfx0, 0xe84);
        let first = load64(c, at(state, 0));
        let second = load64(c, at(state, 8));
        let third = rd(c, state, 0x10);
        store64(c, at(state, 0x14), first);
        store64(c, at(state, 0x1c), second);
        wr(c, state, 0x24, third);
        let state = rd(c, gfx0, 0xe84);
        let gfx = gpw(c, GFX);
        let advanced = addi(state, 0x14);
        wr(c, gfx0, 0xe84, advanced);
        // The slot sees the graphics manager in `a1` and the record's last word in `a2`.
        vcall(c, gfx, 0x10d8, 0xa8, &[gfx, third])?;
        let gfx = gpw(c, GFX);
        vcall(c, gfx, 0x10d8, 0xf8, &[gfx])?;
        Ok(())
    }

    /// Writes the default draw state over the new record, sets its blend/z/test bit fields and
    /// calls slot `0x110` with the address of the state table.
    pub fn draw_default_state(c: &mut Cpu) -> R<()> {
        let gfx = gpw(c, GFX);
        let state = rd(c, gfx, 0xe84);
        let template = la(0x0050_0000, 0x1420);
        let first = load64(c, template);
        let second = load64(c, template + 8);
        let third = rd(c, template as u64, 0x10);
        store64(c, at(state, 0), first);
        store64(c, at(state, 8), second);
        wr(c, state, 0x10, third);
        let gfx = gpw(c, GFX);
        // `word1 = (word1 & mask) | bits` four times, the record pointer reread each time.
        for (mask, bits) in [
            (0xfe7f_ffffu32, 0x0100_0000u32),
            (0xffcf_ffff, 0),
            (0xfff0_0fff, 0x1_4000),
            (0xffff_ff83, 0x14),
        ] {
            let state = rd(c, gfx, 0xe84);
            let word = rd(c, state, 4);
            wr(c, state, 4, (word & mask as u64) | bits as u64);
        }
        // The last reread pointer stays in `a2`, the manager in `a3`.
        let last = rd(c, gfx, 0xe84);
        vcall(
            c,
            gfx,
            0x10d8,
            0x110,
            &[la(0x0050_0000, -0xe60) as u64, last, gfx],
        )?;
        Ok(())
    }

    /// The viewport calls: the screen width and height (unsigned getters, slots `0x50` and
    /// `0x58`) feed the orthographic viewport (slot `0xb8`), then slot `0xd0` sets a 640 x 480
    /// viewport. Returns the float constant (`gp - 0x5558`) the label's y uses.
    pub fn draw_viewport(c: &mut Cpu) -> R<u32> {
        let gfx = gpw(c, GFX);
        let table = rd(c, gfx, 0x10d8) as u32;
        let delta_b8 = c.lh(table.wrapping_add(0xb8));
        let slot_bc = table.wrapping_add(0xbc);
        let delta_50 = c.lh(table.wrapping_add(0x50));
        let receiver_b8 = add32(gfx, delta_b8 as u32);
        let target_50 = c.lw(table.wrapping_add(0x54)) as u32;
        let receiver_50 = add32(gfx, delta_50 as u32);
        // The delta is still live in `a1` for the width getter.
        let width = call(c, target_50, &[receiver_50, delta_50])?;
        let width = unsigned_to_float(width);
        let gfx = gpw(c, GFX);
        let height = vcall(c, gfx, 0x10d8, 0x58, &[gfx])?;
        let height = unsigned_to_float(height);
        c.f[12] = 0;
        c.f[13] = 0;
        c.f[14] = width.0;
        c.f[15] = height.0;
        let target_b8 = c.lw(slot_bc) as u32;
        call(c, target_b8, &[receiver_b8, 1])?;
        let gfx = gpw(c, GFX);
        let k0 = gpw(c, -0x5558) as u32;
        c.f[12] = 0;
        c.f[13] = 0;
        c.f[14] = 0x4420_0000;
        c.f[15] = 0x43f0_0000;
        c.f[16] = 0;
        c.f[17] = 0x3f80_0000;
        // a1 = 1, a2 = 0 and the manager (loaded for the table address) in a3.
        vcall(c, gfx, 0x10d8, 0xd0, &[1, 0, gfx])?;
        Ok(k0)
    }

    /// Sets the font up (white text, a scale from its base scale, a red-less shadow colour and the
    /// static 3 x 3 shadow offset), measures the text and draws it right-aligned at x = 620.
    /// Returns the x the text was drawn at.
    pub fn draw_label(c: &mut Cpu, this: u64, k0: u32) -> R<u32> {
        let font = rd(c, this, li::FONT);
        with_font(c, font as u32, |f| f.color = [1.0, 1.0, 1.0, 0.0]);
        let k1 = FpuF32(gpw(c, -0x5554) as u32);
        let font = rd(c, this, li::FONT);
        let base = read_font(c, font as u32, |f| f.base_scale);
        let scale_x = FpuF32::from_f32(base[0]) * k1;
        let scale_y = FpuF32::from_f32(base[1]) * k1;
        with_font(c, font as u32, |f| {
            f.scale = [scale_x.to_f32(), scale_y.to_f32()]
        });
        let font = rd(c, this, li::FONT);
        with_font(c, font as u32, |f| f.shadow_color = [1.0, 0.0, 0.0, 0.0]);
        let font = rd(c, this, li::FONT);
        let shadow = load64(c, gp_at(c, 0x1db8));
        with_font(c, font as u32, |f| {
            f.shadow_offset = [
                f32::from_bits(shadow as u32),
                f32::from_bits((shadow >> 32) as u32),
            ]
        });
        let font = rd(c, this, li::FONT);
        let text = rd(c, this, li::TEXT);
        let scale = read_font(c, font as u32, |f| f.scale);
        c.f[12] = scale[0].to_bits();
        c.f[13] = scale[1].to_bits();
        call(c, MEASURE_TEXT, &[font, text, 0, 0])?;
        let width = FpuF32(c.f[0]);
        let font = rd(c, this, li::FONT);
        let k3 = FpuF32(gpw(c, -0x5550) as u32);
        let (lines, base_y) = read_font(c, font as u32, |f| (f.max_char_height, f.base_scale[1]));
        let line_height = FpuF32::from_i32(lines);
        let base_y = FpuF32::from_f32(base_y);
        let x = FpuF32(0x441b_0000) - width;
        let gfx = gpw(c, GFX);
        let y = FpuF32(k0) - (line_height * base_y) * k3;
        let state = rd(c, gfx, 0xe84);
        let word = rd(c, state, 8);
        wr(c, state, 8, word | 0x3e0);
        c.f[12] = x.0;
        c.f[13] = y.0;
        let font = rd(c, this, li::FONT);
        let text = rd(c, this, li::TEXT);
        call(c, DRAW_TEXT, &[font, text])?;
        Ok(x.0)
    }

    /// Draws the sliding bar left of the label (slot `0x270` with the position, size, uv, scale
    /// and colour vectors in scratch below `sp`), then pops the view and state (slots `0x100`,
    /// `0xb0`) and moves the record pointer back. Returns the moved pointer.
    pub fn draw_bar(c: &mut Cpu, this: u64, phase: u32, x: u32, k0: u32) -> R<u64> {
        let font = rd(c, this, li::FONT);
        with_font(c, font as u32, |f| f.shadow_offset = [2.0; 2]);
        let pos_x = FpuF32(x) - FpuF32(0x4188_0000);
        let size_x = FpuF32(phase) * FpuF32(0x4190_0000);
        let gfx = gpw(c, GFX);
        let state = rd(c, gfx, 0xe84);
        let word = rd(c, gfx, 0x1068);
        c.sh(at(state, 0x10), word);
        let gfx = gpw(c, GFX);
        lend(c, 0xb0, |c, buffer| {
            let words: [(u32, u32); 14] = [
                (0x00, pos_x.0),
                (0x04, k0),
                (0x08, 0),
                (0x0c, 0x3f80_0000),
                (0x10, size_x.0),
                (0x14, 0x4190_0000),
                (0x20, 0),
                (0x24, 0),
                (0x30, 0x3f80_0000),
                (0x34, 0x3f80_0000),
                (0x40, 0x3f80_0000),
                (0x44, 0x3f80_0000),
                (0x48, 0x3f80_0000),
                (0x4c, 0x3f80_0000),
            ];
            for (offset, bits) in words {
                c.sw(buffer.wrapping_add(offset), bits as u64);
            }
            let vector = |offset: u32| sx(buffer.wrapping_add(offset));
            vcall(
                c,
                gfx,
                0x10d8,
                0x270,
                &[
                    vector(0),
                    vector(0x10),
                    vector(0x20),
                    vector(0x30),
                    vector(0x40),
                ],
            )
        })?;
        let gfx = gpw(c, GFX);
        vcall(c, gfx, 0x10d8, 0x100, &[gfx])?;
        let gfx = gpw(c, GFX);
        vcall(c, gfx, 0x10d8, 0xb0, &[gfx])?;
        let gfx = gpw(c, GFX);
        let state = rd(c, gfx, 0xe84);
        let moved = addi(state, -0x14);
        wr(c, gfx, 0xe84, moved);
        Ok(moved)
    }

    // -----------------------------------------------------------------------------------------
    // The replay menu.

    /// Plays UI sound `id` on the state's sound object (the engine's, or the null sound object
    /// behind `gp + 0x2968`): slot `0x10`, table pointer at `+0`.
    pub fn play_sound(c: &mut Cpu, sound: u64, id: u64) -> R<()> {
        vcall(c, sound, 0, SOUND_PLAY, &[id])?;
        Ok(())
    }

    /// The pad object of the input's pad (`pads[pad]`).
    pub fn pad_object(c: &mut Cpu, app: u64, pad: u64) -> u64 {
        let slot = add32(app, (pad as u32) << 2);
        rd(c, slot, APP_PADS)
    }

    /// Pops the pause-mode stack: the index goes down, the flags of the mode now on top apply.
    pub fn pause_pop(c: &mut Cpu) {
        let index = addi(gpw(c, PAUSE_INDEX), -1);
        let index_word = gp_at(c, PAUSE_INDEX);
        c.sw(index_word, index);
        let slot = (index as u32).wrapping_shl(2).wrapping_add(PAUSE_STACK);
        let mode = c.lw(slot);
        let flags_slot = (mode as u32)
            .wrapping_shl(2)
            .wrapping_add(PAUSE_FLAGS_TABLE);
        let flags = c.lw(flags_slot);
        let flags_word = gp_at(c, PAUSE_FLAGS);
        c.sw(flags_word, flags);
    }

    /// Pushes pause mode 2: the flags of mode 2 apply, the index goes up.
    pub fn pause_push(c: &mut Cpu) {
        let index = addi(gpw(c, PAUSE_INDEX), 1);
        let flags = c.lw(PAUSE_FLAGS_TABLE + 8);
        let flags_word = gp_at(c, PAUSE_FLAGS);
        c.sw(flags_word, flags);
        let slot = (index as u32).wrapping_shl(2).wrapping_add(PAUSE_STACK);
        c.sw(slot, 2);
        let index_word = gp_at(c, PAUSE_INDEX);
        c.sw(index_word, index);
    }

    /// The help panel hints: `hide`/`show` of "hidehelp" and "showhelp" by the panel position.
    pub fn show_hide(c: &mut Cpu, this: u64, show: bool, name: u32) -> R<u64> {
        let target = if show { SHOW_OBJECT } else { HIDE_OBJECT };
        call(c, target, &[this, name as u64])
    }

    /// `StrHash("ReplayMenu")` and the screen's object of that name.
    pub fn find_menu(c: &mut Cpu, this: u64) -> R<u64> {
        find_named(c, this, STR_MENU as u64)
    }

    /// The up/down keys of the help panel (decoded from `ReplayMenuUp`/`Down`, 202/203) while the
    /// menu is closed: starts the panel sliding. True when a key was handled.
    pub fn panel_keys(
        c: &mut Cpu,
        this: u64,
        input: u64,
        sound: u64,
        app: u64,
        engine: u64,
        pad: u64,
    ) -> R<bool> {
        let pads = pad_object(c, app, pad);
        // The first call still holds the engine in `a2` and the application in `a3`.
        let up = call(c, EVAL_BOOL, &[pads, 0xca, engine, app])?;
        if up != 0 {
            let y = rd(c, this, rm::BOTTOM_Y);
            let max = rd(c, this, rm::MAX_Y);
            if y == max || rd(c, this, rm::BOTTOM_DY) == 4 {
                play_sound(c, sound, 2)?;
            }
            wr(c, this, rm::BOTTOM_DY, -4i64 as u64);
            return Ok(true);
        }
        if rd(c, this, rm::SHOWN) != 0 {
            return Ok(false);
        }
        let pad = c.lbu(at(input, 4));
        let app = gpw(c, APP);
        let pads = pad_object(c, app, pad);
        let down = call(c, EVAL_BOOL, &[pads, 0xcb])?;
        if down == 0 {
            return Ok(false);
        }
        let y = rd(c, this, rm::BOTTOM_Y);
        let min = rd(c, this, rm::MIN_Y);
        if y == min || rd(c, this, rm::BOTTOM_DY) == -4i64 as u64 {
            play_sound(c, sound, 2)?;
        }
        wr(c, this, rm::BOTTOM_DY, 4);
        Ok(true)
    }

    /// Start while the menu is closed: opens it (sound 6, pause mode 2 pushed, the menu shown and
    /// the popup's attribute bit 3 cleared).
    pub fn open_menu(c: &mut Cpu, this: u64, sound: u64) -> R<()> {
        play_sound(c, sound, 6)?;
        pause_push(c);
        wr(c, this, rm::SHOWN, 1);
        let menu = find_menu(c, this)?;
        let attributes = rd(c, menu, WIDGET_ATTRIBUTES);
        wr(
            c,
            menu,
            WIDGET_ATTRIBUTES,
            attributes & 0xffff_ffff_ffff_fff7,
        );
        Ok(())
    }

    /// Next/Cross while the menu is open: runs the selected item (0 save, 1 exit, 2 continue).
    pub fn menu_select(c: &mut Cpu, this: u64, sound: u64) -> R<()> {
        play_sound(c, sound, 6)?;
        let menu = find_menu(c, this)?;
        let item = rd(c, menu, MENU_SELECTED);
        let choice = rd(c, item, ITEM_CHOICE);
        if choice == 1 {
            let engine = rd(c, this, rm::ENGINE);
            call(c, CLOSE_TOP_STATES, &[addi(engine, 0x18), 1])?;
            let name = call(c, STR_HASH, &[STR_TRANSITION_OUT as u64])?;
            let screen = rd(c, this, rm::SCREEN);
            let frame = call(c, LOOKUP_VALUE, &[screen, name])?;
            if frame != 0xffff {
                let screen = rd(c, this, rm::SCREEN);
                call(c, START_THREAD, &[screen, frame, 1])?;
            }
            let app = gpw(c, APP);
            let game = rd(c, app, APP_GAME);
            let replay = game_replay(c, game);
            call(c, END_PLAYBACK, &[replay])?;
            let loaded = rd(c, this, rm::LOADED);
            let app = gpw(c, APP);
            if loaded == 0 {
                let game = rd(c, app, APP_GAME);
                let replay = game_replay(c, game);
                call(c, START_AUTO_REPLAY, &[replay])?;
            }
            let app = gpw(c, APP);
            let game = rd(c, app, APP_GAME);
            let replay = game_replay(c, game);
            if read_replay(c, replay as u32, |r| r.loaded) != 0 {
                call(c, QUIT_TO_LOAD_SCREEN, &[game, 0])?;
            }
            pause_pop(c);
        } else if (choice as i64) < 2 {
            if choice == 0 {
                let app = gpw(c, APP);
                let game = rd(c, app, APP_GAME);
                let replay = game_replay(c, game);
                call(c, END_PLAYBACK, &[replay])?;
                call(c, OPEN_SCREEN, &[0x12])?;
                pause_pop(c);
            }
        } else if choice == 2 {
            wr(c, this, rm::SHOWN, 0);
            pause_pop(c);
        }
        Ok(())
    }

    /// Previous/Triangle while the menu is open: closes it (sound 3, pause mode popped, the popup's
    /// attribute bit 3 set again).
    pub fn menu_back(c: &mut Cpu, this: u64, sound: u64) -> R<()> {
        play_sound(c, sound, 3)?;
        pause_pop(c);
        wr(c, this, rm::SHOWN, 0);
        let menu = find_menu(c, this)?;
        let attributes = rd(c, menu, WIDGET_ATTRIBUTES);
        wr(c, menu, WIDGET_ATTRIBUTES, attributes | 8);
        Ok(())
    }

    /// The time line key (204) while the menu is closed: sound 6, flips "time line hidden" and
    /// shows/hides the time line objects. True when the key was pressed.
    pub fn timeline_key(c: &mut Cpu, this: u64, input: u64, sound: u64) -> R<bool> {
        let pad = c.lbu(at(input, 4));
        let app = gpw(c, APP);
        let pads = pad_object(c, app, pad);
        if call(c, EVAL_BOOL, &[pads, 0xcc])? == 0 {
            return Ok(false);
        }
        play_sound(c, sound, 6)?;
        let hidden = rd(c, this, rm::TIMELINE_HIDDEN) ^ 1;
        wr(c, this, rm::TIMELINE_HIDDEN, hidden);
        let show_top = hidden == 0;
        show_hide(c, this, show_top, STR_TOP)?;
        show_hide(c, this, show_top, STR_HIDE_TIMELINE)?;
        show_hide(c, this, !show_top, STR_SHOW_TIMELINE)?;
        Ok(true)
    }

    /// Up/Down on the menu while a replay is loaded: the hidden Save item must not be reached,
    /// so Up on row 1 and Down on row 2 are swallowed. True when swallowed.
    pub fn swallow_scroll(c: &mut Cpu, this: u64, input: u64) -> R<bool> {
        let row = if wcall(c, input, INPUT_IS_UP, &[])? != 0 {
            1
        } else if wcall(c, input, INPUT_IS_DOWN, &[])? != 0 {
            2
        } else {
            return Ok(false);
        };
        let menu = find_menu(c, this)?;
        if menu == 0 {
            return Ok(false);
        }
        Ok(rd(c, this, rm::LOADED) != 0 && c.lbu(at(menu, MENU_SCROLL_ITEM)) == row)
    }
}

// ---------------------------------------------------------------------------------------------
// LoadIndicator (the spinner of the memory-card screens).

/// `LoadIndicator_ctor(this)` (0x1f30c0): clears the text, busy mask, animation frame and font.
/// Returns `this`.
pub fn load_indicator_ctor(c: &mut Cpu, this: u64) -> u64 {
    wr(c, this, pd::li::TEXT, 0);
    wr(c, this, pd::li::FONT, 0);
    wr(c, this, pd::li::BUSY, 0);
    wr(c, this, pd::li::TIMER, 0);
    this
}
pub fn load_indicator_ctor_a(c: &mut Cpu) {
    adapt(c, load_indicator_ctor_a_entry)
}

fn load_indicator_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(load_indicator_ctor(c, this)))
}

/// `LoadIndicator_Init(this)` (0x1f30d8): looks up the loading text (the UI engine's slot `0x20`
/// by the hash of "kT_ovrcmnloading") and the "fefont" font (`game->fonts[2]`), and clears the
/// busy mask and the animation frame. Returns the font lookup's result.
pub fn load_indicator_init(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gpw(c, pd::APP);
    let ui = rd(c, app, pd::APP_UI);
    let table = rd(c, ui, 4) as u32;
    let delta = c.lh(table.wrapping_add(0x20));
    let receiver = add32(ui, delta as u32);
    let name = call(c, STR_HASH, &[pd::STR_LOADING_FONT_OWNER as u64])?;
    let target = c.lw(table.wrapping_add(0x24)) as u32;
    let text = call(c, target, &[receiver, name])?;
    wr(c, this, pd::li::TEXT, text);
    let app = gpw(c, pd::APP);
    let game = rd(c, app, pd::APP_GAME);
    let fonts = pd::game_ui(c, game);
    let owner = rd(c, fonts, 8);
    // The application object is still live in `a1` for the hash call.
    let font_name = call(c, STR_HASH, &[pd::STR_FEFONT as u64, app])?;
    let font = call(c, pd::FONT_LOOKUP, &[owner, font_name])?;
    wr(c, this, pd::li::FONT, font);
    wr(c, this, pd::li::TIMER, 0);
    wr(c, this, pd::li::BUSY, 0);
    Ok(font)
}
pub fn load_indicator_init_a(c: &mut Cpu) {
    adapt(c, load_indicator_init_a_entry)
}

fn load_indicator_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(load_indicator_init(c, this)?))
}

/// `LoadIndicator_Clear(this)` (0x1f3170): the same four stores as the constructor, no result.
pub fn load_indicator_clear(c: &mut Cpu, this: u64) {
    wr(c, this, pd::li::TIMER, 0);
    wr(c, this, pd::li::TEXT, 0);
    wr(c, this, pd::li::FONT, 0);
    wr(c, this, pd::li::BUSY, 0);
}
/// `jr ra` with the store in its delay slot: `v0` stays as the caller had it.
pub fn load_indicator_clear_a(c: &mut Cpu) {
    adapt(c, load_indicator_clear_a_entry)
}

fn load_indicator_clear_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    load_indicator_clear(c, this);
    Ok(Out::VOID)
}

/// `LoadIndicator_Update(this)` (0x1f3188): while a busy bit is set, adds the frame step (the
/// `.lit4` word at `gp - 0x555c`) to the animation frame and subtracts 2.0 until it is at most
/// 2.0. Returns `this + 8`.
pub fn load_indicator_update(c: &mut Cpu, this: u64) -> u64 {
    use crate::ps2f::FpuF32;
    if rd(c, this, pd::li::BUSY) != 0 {
        let step = FpuF32(gpw(c, -0x555c) as u32);
        let two = FpuF32(0x4000_0000);
        let mut frame = FpuF32(rd(c, this, pd::li::TIMER) as u32) + step;
        wr(c, this, pd::li::TIMER, frame.0 as u64);
        if two.lt(frame) {
            frame = frame - two;
            while two.lt(frame) {
                frame = frame - two;
            }
            wr(c, this, pd::li::TIMER, frame.0 as u64);
        }
    }
    addi(this, pd::li::TIMER as i32)
}
pub fn load_indicator_update_a(c: &mut Cpu) {
    adapt(c, load_indicator_update_a_entry)
}

fn load_indicator_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(load_indicator_update(c, this)))
}

/// `LoadIndicator_Draw(this)` (0x1f31e0): while a busy bit is set, draws the loading label (right
/// aligned at x = 620, white with a 3 x 3 shadow) and a 18-pixel-high bar left of it whose width
/// follows `|frame - 1.0|` through the renderer's draw-state, viewport and sprite slots.
/// Returns what the old body left in `v0`: the init word when idle, else the moved record pointer.
pub fn load_indicator_draw(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, pd::li::BUSY) == 0 {
        return Ok(gpw(c, 0x1dc0));
    }
    pd::draw_statics(c);
    let phase = pd::draw_phase(rd(c, this, pd::li::TIMER) as u32);
    pd::draw_push_state(c)?;
    pd::draw_default_state(c)?;
    let k0 = pd::draw_viewport(c)?;
    let x = pd::draw_label(c, this, k0)?;
    pd::draw_bar(c, this, phase, x, k0)
}
pub fn load_indicator_draw_a(c: &mut Cpu) {
    adapt(c, load_indicator_draw_a_entry)
}

fn load_indicator_draw_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(load_indicator_draw(c, this)?))
}

/// `LoadIndicator_SetBusy(this, bit)` (0x1f36c0): sets bit `bit & 31` of the busy mask. Returns
/// the bit mask (what the shift left in `v0`).
pub fn load_indicator_set_busy(c: &mut Cpu, this: u64, bit: u64) -> u64 {
    let mask = sx(1u32 << (bit as u32 & 31));
    let busy = rd(c, this, pd::li::BUSY) | mask;
    wr(c, this, pd::li::BUSY, busy);
    mask
}
pub fn load_indicator_set_busy_a(c: &mut Cpu) {
    adapt(c, load_indicator_set_busy_a_entry)
}

fn load_indicator_set_busy_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let bit = a.d(1);
    Ok(Out::raw(load_indicator_set_busy(c, this, bit)))
}

/// `LoadIndicator_ClearBusy(this, bit)` (0x1f36d8): clears bit `bit & 31`; when no bit is left,
/// the animation frame restarts at 0. Returns the inverted bit mask.
pub fn load_indicator_clear_busy(c: &mut Cpu, this: u64, bit: u64) -> u64 {
    let inverse = !sx(1u32 << (bit as u32 & 31));
    let busy = rd(c, this, pd::li::BUSY) & inverse;
    wr(c, this, pd::li::BUSY, busy);
    if busy == 0 {
        wr(c, this, pd::li::TIMER, 0);
    }
    inverse
}
pub fn load_indicator_clear_busy_a(c: &mut Cpu) {
    adapt(c, load_indicator_clear_busy_a_entry)
}

fn load_indicator_clear_busy_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let bit = a.d(1);
    Ok(Out::raw(load_indicator_clear_busy(c, this, bit)))
}

// ---------------------------------------------------------------------------------------------
// OVScreenReplayMenu (cOVState_REPLAY: the replay viewer's pause overlay).

/// `OVScreenReplayMenu_OnWidgetCreated(this, widget)` (0x20de30): tags the menu items with their
/// choice ids (save 0, exit 1, continue 2) and hides "Save Replay" (disabled, static, invisible)
/// for a replay that was loaded. Returns what the old body leaves in `v0`.
pub fn replay_menu_on_widget_created(c: &mut Cpu, widget: u64) -> R<u64> {
    let name = rd(c, widget, pd::WIDGET_NAME);
    let save = call(c, STR_HASH, &[pd::STR_SAVE_ITEM as u64])?;
    if name == save {
        wr(c, widget, pd::ITEM_CHOICE, 0);
        let app = gpw(c, pd::APP);
        let game = rd(c, app, pd::APP_GAME);
        let replay = pd::game_replay(c, game);
        let loaded = sx(read_replay(c, replay as u32, |r| r.loaded));
        if loaded == 0 {
            return Ok(loaded);
        }
        wcall(c, widget, 0x30, &[0])?;
        wcall(c, widget, 0x40, &[1])?;
        return wcall(c, widget, 0x48, &[0]);
    }
    let name = rd(c, widget, pd::WIDGET_NAME);
    let exit = call(c, STR_HASH, &[pd::STR_EXIT_ITEM as u64])?;
    if name == exit {
        wr(c, widget, pd::ITEM_CHOICE, 1);
        return Ok(1);
    }
    let name = rd(c, widget, pd::WIDGET_NAME);
    let cont = call(c, STR_HASH, &[pd::STR_CONTINUE_ITEM as u64])?;
    if name != cont {
        return Ok(cont);
    }
    wr(c, widget, pd::ITEM_CHOICE, 2);
    Ok(2)
}
pub fn replay_menu_on_widget_created_a(c: &mut Cpu) {
    adapt(c, replay_menu_on_widget_created_a_entry)
}

fn replay_menu_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    Ok(Out::raw(replay_menu_on_widget_created(c, widget)?))
}

/// `OVScreenReplayMenu_HandleInput(this, input)` (0x20df38): replay input before the menu sees
/// it. Another pad's input is swallowed (returns 1). With the menu closed Up/Down (202/203) make
/// the help panel slide, Start opens the menu and the time line key (204) flips the time line;
/// with it open Cross runs the selected item and Triangle closes it; Up/Down on the hidden Save
/// row are swallowed. The rest goes to the replay transport (0 while the menu is open).
pub fn replay_menu_handle_input(c: &mut Cpu, this: u64, input: u64) -> R<u64> {
    let app = gpw(c, pd::APP);
    let mut sound = sx(gp_at(c, 0x2968));
    let game = rd(c, app, pd::APP_GAME);
    let engine = rd(c, this, pd::rm::ENGINE);
    let replay = pd::game_replay(c, game);
    let engine_sound = rd(c, engine, 0x14);
    let pad = c.lbu(at(input, 4));
    let replay_pad = sx(read_replay(c, replay as u32, |r| r.pad_num));
    if engine_sound != 0 {
        sound = engine_sound;
    }
    if pad != replay_pad {
        return Ok(1);
    }
    let shown = rd(c, this, pd::rm::SHOWN);
    if shown == 0 && pd::panel_keys(c, this, input, sound, app, engine, pad)? {
        return Ok(1);
    }
    // With nothing called yet the first call still holds the pad, engine and application in
    // `a1`..`a3`.
    let lanes = if shown != 0 {
        [pad, engine, app]
    } else {
        [0; 3]
    };
    let start = wcall(c, input, pd::INPUT_IS_START, &lanes)?;
    let shown = rd(c, this, pd::rm::SHOWN);
    let mut timeline = true;
    if shown != 0 {
        if wcall(c, input, pd::INPUT_IS_NEXT, &[])? != 0 {
            pd::menu_select(c, this, sound)?;
            return Ok(1);
        }
        if rd(c, this, pd::rm::SHOWN) != 0 {
            if wcall(c, input, pd::INPUT_IS_PREVIOUS, &[])? != 0 {
                pd::menu_back(c, this, sound)?;
                return Ok(1);
            }
            timeline = rd(c, this, pd::rm::SHOWN) == 0;
        }
    } else if start != 0 {
        pd::open_menu(c, this, sound)?;
        return Ok(1);
    }
    if timeline && pd::timeline_key(c, this, input, sound)? {
        return Ok(1);
    }
    if pd::swallow_scroll(c, this, input)? {
        return Ok(1);
    }
    if rd(c, this, pd::rm::SHOWN) != 0 {
        return Ok(0);
    }
    let app = gpw(c, pd::APP);
    let game = rd(c, app, pd::APP_GAME);
    let replay = pd::game_replay(c, game);
    call(c, pd::REPLAY_HANDLE_INPUT, &[replay, 0])
}
pub fn replay_menu_handle_input_a(c: &mut Cpu) {
    adapt(c, replay_menu_handle_input_a_entry)
}

fn replay_menu_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(replay_menu_handle_input(c, this, input)?))
}

/// `OVScreenReplayMenu_Update(this)` (0x20e530): the overlay update, then the help panel moves by
/// its speed and stops at its end stops; "hidehelp"/"showhelp" follow its position, "bottom" takes
/// it as its y, "ReplayMenuPopup" follows the menu and the replay's camera select runs while the
/// menu is closed; then the camera text and the progress bar update. Returns the progress bar's
/// result.
pub fn replay_menu_update(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    // The old body's first call leaves the caller's `a1`..`a3` untouched in the overlay update.
    call(c, pd::OVERLAY_UPDATE, &[this, a1, a2, a3])?;
    let y = rd(c, this, pd::rm::BOTTOM_Y);
    let dy = rd(c, this, pd::rm::BOTTOM_DY);
    let min = rd(c, this, pd::rm::MIN_Y);
    let moved = add32(y, dy as u32);
    wr(c, this, pd::rm::BOTTOM_Y, moved);
    let current = if (min as i64) < (moved as i64) {
        let max = rd(c, this, pd::rm::MAX_Y);
        if (moved as i64) < (max as i64) {
            rd(c, this, pd::rm::BOTTOM_Y)
        } else {
            wr(c, this, pd::rm::BOTTOM_Y, max);
            wr(c, this, pd::rm::BOTTOM_DY, 0);
            rd(c, this, pd::rm::BOTTOM_Y)
        }
    } else {
        wr(c, this, pd::rm::BOTTOM_Y, min);
        wr(c, this, pd::rm::BOTTOM_DY, 0);
        rd(c, this, pd::rm::BOTTOM_Y)
    };
    let min = rd(c, this, pd::rm::MIN_Y);
    if current == min {
        pd::show_hide(c, this, true, pd::STR_HIDE_HELP)?;
        pd::show_hide(c, this, false, pd::STR_SHOW_HELP)?;
    } else {
        let max = rd(c, this, pd::rm::MAX_Y);
        let at_max = current == max;
        pd::show_hide(c, this, false, pd::STR_HIDE_HELP)?;
        pd::show_hide(c, this, at_max, pd::STR_SHOW_HELP)?;
    }
    let bottom = find_named(c, this, pd::STR_BOTTOM as u64)?;
    let y = crate::ps2f::FpuF32::from_i32(rd(c, this, pd::rm::BOTTOM_Y) as u32 as i32);
    let first = load64(c, at(bottom, pd::WIDGET_POSITION));
    let z = rd(c, bottom, pd::WIDGET_POSITION + 8);
    store64(
        c,
        at(bottom, pd::WIDGET_POSITION),
        (first & 0xffff_ffff) | (y.0 as u64) << 32,
    );
    wr(c, bottom, pd::WIDGET_POSITION + 8, z);
    let shown = rd(c, this, pd::rm::SHOWN);
    pd::show_hide(c, this, shown != 0, pd::STR_MENU_POPUP)?;
    if rd(c, this, pd::rm::SHOWN) == 0 {
        let app = gpw(c, pd::APP);
        let game = rd(c, app, pd::APP_GAME);
        let replay = pd::game_replay(c, game);
        call(c, pd::UPDATE_CAMERA_SELECT, &[replay])?;
    }
    call(c, pd::UPDATE_CAMERA_TEXT, &[this])?;
    call(c, pd::UPDATE_PROGRESS_BAR, &[this])
}
pub fn replay_menu_update_a(c: &mut Cpu) {
    adapt(c, replay_menu_update_a_entry)
}

fn replay_menu_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(replay_menu_update(c, this, a1, a2, a3)?))
}

/// `OVScreenReplayMenu_UpdateCameraText(this)` (0x20e6b0): puts the replay camera's name into the
/// "camera" text ("-  Web-cam", "-  Manual-cam", "-  Near-cam", "-  Mid-cam", "-  Far-cam", then
/// the clock angles "-  2:00", "-  10:00", "-  4:00", "-  8:00"; any other index prints index + 1
/// with `sprintf("%d")`). Returns the text setter's result, or the application object when there
/// is no such text.
pub fn replay_menu_update_camera_text(c: &mut Cpu, this: u64) -> R<u64> {
    /// (source string, bytes copied) by camera index 0..8.
    const NAMES: [(u32, u32); 9] = [
        (la(0x0047_0000, 0x1c40), 11),
        (la(0x0047_0000, 0x1c50), 14),
        (la(0x0047_0000, 0x1c60), 12),
        (la(0x0047_0000, 0x1c70), 11),
        (la(0x0047_0000, 0x1c80), 11),
        (la(0x004a_0000, 0x2738), 8),
        (la(0x0047_0000, 0x1c90), 9),
        (la(0x004a_0000, 0x2740), 8),
        (la(0x004a_0000, 0x2748), 8),
    ];
    let text = find_named(c, this, pd::STR_CAMERA as u64)?;
    let app = gpw(c, pd::APP);
    if text == 0 {
        return Ok(app);
    }
    let game = rd(c, app, pd::APP_GAME);
    let replay = pd::game_replay(c, game);
    let camera = sx(read_replay(c, replay as u32, |r| r.current_replay_cam_index) as u32);
    lend(c, 0x30, |c, buffer| {
        if camera < 9 {
            let (source, length) = NAMES[camera as usize];
            for i in 0..length {
                let byte = c.lbu(source + i);
                c.sb(buffer.wrapping_add(i), byte);
            }
        } else {
            call(
                c,
                pd::SPRINTF,
                &[sx(buffer), pd::STR_PERCENT_D as u64, addi(camera, 1)],
            )?;
        }
        call(c, pd::SET_STRING, &[text, sx(buffer)])
    })
}
pub fn replay_menu_update_camera_text_a(c: &mut Cpu) {
    adapt(c, replay_menu_update_camera_text_a_entry)
}

fn replay_menu_update_camera_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(replay_menu_update_camera_text(c, this)?))
}

/// `OVScreenReplayMenu_UpdateProgressBar(this)` (0x20e818): moves the "percentcomplete" marker
/// along the time line: x = 170 + 315 * playback tick / end tick (170 when nothing was recorded).
/// Returns the marker's first doubleword as it was just stored (the new x over the old upper word;
/// 0 when there is no such object).
pub fn replay_menu_update_progress_bar(c: &mut Cpu, this: u64) -> R<u64> {
    use crate::ps2f::FpuF32;
    let marker = find_named(c, this, pd::STR_PERCENT_COMPLETE as u64)?;
    if marker == 0 {
        return Ok(marker);
    }
    let first = load64(c, at(marker, pd::WIDGET_POSITION));
    let z = rd(c, marker, pd::WIDGET_POSITION + 8);
    let app = gpw(c, pd::APP);
    let game = rd(c, app, pd::APP_GAME);
    let replay = pd::game_replay(c, game);
    let (end, playback) = read_replay(c, replay as u32, |r| (r.end_record_tick, r.playback_tick));
    let fraction = if end > 0 {
        FpuF32::from_i32(playback).div(FpuF32::from_i32(end))
    } else {
        FpuF32::ZERO
    };
    let width = FpuF32(gpw(c, pd::TIME_LINE_LENGTH) as u32);
    let x = fraction * width + FpuF32(0x432a_0000);
    // The old body reloads the doubleword it just wrote (`ldl`/`ldr` v0 from its stack copy: the new
    // x in the low word over the old upper word) and returns that, not the replay.
    let word = (first & !0xffff_ffff) | x.0 as u64;
    store64(c, at(marker, pd::WIDGET_POSITION), word);
    wr(c, marker, pd::WIDGET_POSITION + 8, z);
    Ok(word)
}
pub fn replay_menu_update_progress_bar_a(c: &mut Cpu) {
    adapt(c, replay_menu_update_progress_bar_a_entry)
}

fn replay_menu_update_progress_bar_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(replay_menu_update_progress_bar(c, this)?))
}

/// `OVScreenReplayMenu_dtor(this, flags)` (0x21c870): the base vtable, then the UI state
/// destructor (with the caller's delete flag).
pub fn replay_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    wr(c, this, VTABLE, pd::BASE_VTABLE as u64);
    call(c, pd::UISTATE_DTOR, &[this, flags])
}
pub fn replay_menu_dtor_a(c: &mut Cpu) {
    adapt(c, replay_menu_dtor_a_entry)
}

fn replay_menu_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(replay_menu_dtor(c, this, flags)?))
}

/// `OVScreenReplayMenu_ctor(this, a1, owner)` (0x21c898): the UI state constructor (which gets
/// the caller's argument lanes untouched), the owner at `+0x98`, three zeroed fields, the
/// panel's halfword from `.rodata` (`0x4a2088`) and the menu's vtable. Returns `this`.
pub fn replay_menu_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, pd::UISTATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, pd::rm::ARG3, a2);
    wr(c, this, pd::rm::FIELD_48, 0);
    wr(c, this, VTABLE, pd::BASE_VTABLE as u64);
    wr(c, this, pd::rm::FIELD_4C, 0);
    wr(c, this, pd::rm::FIELD_54, 0);
    let half = c.lhu(la(0x004a_0000, 0x2088));
    wr(c, this, VTABLE, pd::MENU_VTABLE as u64);
    c.sh(at(this, pd::rm::HALF_58), half);
    Ok(this)
}
pub fn replay_menu_ctor_a(c: &mut Cpu) {
    adapt(c, replay_menu_ctor_a_entry)
}

fn replay_menu_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(replay_menu_ctor(c, this, a1, a2, a3)?))
}

/// The installed entries of this unit (each has a boundary test below).
/// LoadIndicator_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_indicator_ctor_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001f30c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(load_indicator_ctor_a)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let value = load_indicator_ctor(c, this);
        c.g[V0][0] = value;
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LoadIndicator_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_indicator_init_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001f30d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(load_indicator_init_a)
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
        if let Ok(value) = load_indicator_init(c, this) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LoadIndicator_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_indicator_update_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001f3188;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(load_indicator_update_a)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let value = load_indicator_update(c, this);
        c.g[V0][0] = value;
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0015_0ea8, attribute_raise_level_bdf_a, "lbl_00150EA8"),
    (0x0015_0ed0, attribute_raise_level_be0_a, "lbl_00150ED0"),
    (0x0015_0ef8, attribute_raise_level_be1_a, "lbl_00150EF8"),
    (0x0015_0f20, attribute_raise_level_be2_a, "lbl_00150F20"),
    (0x0015_0f48, attribute_raise_level_be3_a, "lbl_00150F48"),
    (0x0015_0f70, attribute_raise_level_be4_a, "lbl_00150F70"),
    (0x0015_0f98, attribute_raise_level_be5_a, "lbl_00150F98"),
    (0x0015_1220, attribute_cost_word_bdf_a, "lbl_00151220"),
    (0x0015_1248, attribute_cost_word_be0_a, "lbl_00151248"),
    (0x0015_1270, attribute_cost_word_be1_a, "lbl_00151270"),
    (0x0015_1298, attribute_cost_word_be2_a, "lbl_00151298"),
    (0x0015_12c0, attribute_cost_word_be3_a, "lbl_001512C0"),
    (0x0015_12e8, attribute_cost_word_be4_a, "lbl_001512E8"),
    (0x0015_1310, attribute_cost_word_be5_a, "lbl_00151310"),
    (
        0x0018_d7f0,
        device_select_ctor_a,
        "cFEStateOptionsDeviceSelect_ctor",
    ),
    (
        0x0018_d868,
        device_select_init_a,
        "cFEStateOptionsDeviceSelect_Init",
    ),
    (
        0x0018_ddd0,
        device_select_on_widget_notify_a,
        "cFEStateOptionsDeviceSelect_OnWidgetNotify",
    ),
    (
        0x0018_dea0,
        device_select_on_widget_action_a,
        "cFEStateOptionsDeviceSelect_OnWidgetAction",
    ),
    (
        0x0018_e178,
        device_select_v37_a,
        "cFEStateOptionsDeviceSelect_v37",
    ),
    (
        0x0018_e2c0,
        device_select_v38_a,
        "cFEStateOptionsDeviceSelect_v38",
    ),
    (
        0x0018_e368,
        device_select_v39_a,
        "cFEStateOptionsDeviceSelect_v39",
    ),
    (
        0x0018_e478,
        device_select_v33_a,
        "cFEStateOptionsDeviceSelect_v33",
    ),
    (
        0x0018_e510,
        device_select_display_status_a,
        "cFEStateOptionsDeviceSelect_v26",
    ),
    (
        0x0018_ea98,
        select_profile_ctor_a,
        "FEScreenSelectProfile_ctor",
    ),
    (
        0x001c_5dd8,
        popup_confirm_rebuild_a,
        "cFEPopupConfirm_Rebuild",
    ),
    (
        0x001d_15f8,
        videos_ctor_a,
        "cFEStateRewardGalleryVideos_ctor",
    ),
    (
        0x001d_1660,
        videos_get_icon_path_a,
        "cFEStateRewardGalleryVideos_GetIconPath",
    ),
    (0x001d_1670, videos_v26_a, "cFEStateRewardGalleryVideos_v26"),
    (
        0x001d_16c0,
        videos_init_buttons_a,
        "cFEStateRewardGalleryVideos_InitButtons",
    ),
    (
        0x001d_1758,
        videos_clear_item_flags_a,
        "cFEStateRewardGalleryVideos_ClearItemFlags",
    ),
    (
        0x001d_5f38,
        mem_card_ui_on_save_start_a,
        "MemCardUI_OnSaveStart",
    ),
    (
        0x001d_66b0,
        mem_card_ui_on_save_done_a,
        "MemCardUI_OnSaveDone",
    ),
    (
        0x001d_67c8,
        mem_card_ui_on_load_done_a,
        "MemCardUI_OnLoadDone",
    ),
    (
        0x001d_68e8,
        mem_card_ui_confirm_overwrite_a,
        "MemCardUI_ConfirmOverwrite",
    ),
    (
        0x001d_69e0,
        mem_card_state_base_show_create_edit_msg_a,
        "MemCardStateBase_ShowCreateEditMsg",
    ),
    (
        0x001d_6ad0,
        mem_card_ui_on_load_failed_a,
        "MemCardUI_OnLoadFailed",
    ),
    (
        0x001d_6c28,
        mem_card_ui_on_save_failed_a,
        "MemCardUI_OnSaveFailed",
    ),
    (
        0x001d_6d88,
        mem_card_ui_on_card_not_detected_a,
        "MemCardUI_OnCardNotDetected",
    ),
    (
        0x001d_7010,
        mem_card_ui_on_save_corrupt_a,
        "MemCardUI_OnSaveCorrupt",
    ),
    (
        0x001d_7190,
        mem_card_ui_show_corrupt_save_a,
        "MemCardUI_ShowCorruptSave",
    ),
    (
        0x001d_72a8,
        mem_card_ui_on_load_aborted_a,
        "MemCardUI_OnLoadAborted",
    ),
    (
        0x001d_7318,
        mem_card_ui_confirm_format_a,
        "MemCardUI_ConfirmFormat",
    ),
    (
        0x001d_7420,
        mem_card_ui_on_format_done_a,
        "MemCardUI_OnFormatDone",
    ),
    (
        0x001d_7548,
        mem_card_ui_on_format_failed_a,
        "MemCardUI_OnFormatFailed",
    ),
    (
        0x001d_7688,
        mem_card_ui_confirm_delete_a,
        "MemCardUI_ConfirmDelete",
    ),
    (
        0x001d_77e8,
        mem_card_ui_on_card_not_detected2_a,
        "MemCardUI_OnCardNotDetected2",
    ),
    (
        0x001d_7998,
        mem_card_ui_on_not_enough_space_a,
        "MemCardUI_OnNotEnoughSpace",
    ),
    (
        0x001d_7b18,
        mem_card_ui_on_not_enough_space2_a,
        "MemCardUI_OnNotEnoughSpace2",
    ),
    (
        0x001d_7c68,
        mem_card_ui_on_name_exists_a,
        "MemCardUI_OnNameExists",
    ),
    (
        0x001d_7d70,
        mem_card_ui_on_different_card_a,
        "MemCardUI_OnDifferentCard",
    ),
    (
        0x001d_7ed0,
        mem_card_ui_on_delete_done_a,
        "MemCardUI_OnDeleteDone",
    ),
    (
        0x001d_8020,
        mem_card_ui_on_delete_failed_a,
        "MemCardUI_OnDeleteFailed",
    ),
    (
        0x001d_8160,
        mem_card_ui_try_next_slot_a,
        "MemCardUI_TryNextSlot",
    ),
    (
        0x001d_8240,
        mem_card_ui_on_no_cards_a,
        "MemCardUI_OnNoCards",
    ),
    (
        0x001d_8358,
        mem_card_ui_show_file_display_a,
        "MemCardUI_ShowFileDisplay",
    ),
    (
        0x001d_83a8,
        mem_card_ui_check_cards_present_a,
        "MemCardUI_CheckCardsPresent",
    ),
    (
        0x001d_8530,
        mem_card_state_show_message_a,
        "MemCardStateBase_ShowMessage",
    ),
    (0x001d_8670, mem_card_state_v46_a, "MemCardStateBase_v46"),
    (
        0x001d_86a0,
        mem_card_state_finish_a,
        "MemCardStateBase_Finish",
    ),
    (0x001d_86b0, mem_card_state_v45_a, "MemCardStateBase_v45"),
    (
        0x001d_8700,
        mem_card_state_on_child_event_a,
        "MemCardStateBase_OnChildEvent",
    ),
    (
        0x001d_8be0,
        mem_card_state_reset_state_a,
        "MemCardStateBase_ResetState",
    ),
    (
        0x001d_8c38,
        mem_card_state_reset_after_save_a,
        "MemCardStateBase_ResetAfterSave",
    ),
    (
        0x001d_8c50,
        mem_card_state_handle_input_a,
        "MemCardStateBase_HandleInput",
    ),
    (
        0x001d_8d68,
        mem_card_state_show_status_a,
        "MemCardStateBase_ShowStatus",
    ),
    (
        0x001d_8de0,
        mem_card_state_update_a,
        "MemCardStateBase_Update",
    ),
    (
        0x001d_9258,
        mem_card_state_sync_menu_selection_a,
        "MemCardStateBase_SyncMenuSelection",
    ),
    (
        0x001d_9308,
        mem_card_state_set_use_save_title_a,
        "MemCardStateBase_SetUseSaveTitle",
    ),
    (
        0x001d_9368,
        mem_card_state_set_mode_menu_a,
        "MemCardStateBase_SetModeMenu",
    ),
    (0x001d_93a8, mem_card_state_v27_a, "MemCardStateBase_v27"),
    (
        0x001d_93b0,
        mem_card_state_restart_a,
        "MemCardStateBase_Restart",
    ),
    (0x001d_93c0, mem_card_state_v28_a, "MemCardStateBase_v28"),
    (0x001d_93c8, mem_card_state_v30_a, "MemCardStateBase_v30"),
    (0x001d_93d0, mem_card_state_v29_a, "MemCardStateBase_v29"),
    (
        0x001d_93d8,
        mem_card_state_transition_out_a,
        "MemCardStateBase_TransitionOut",
    ),
    (
        0x001d_93e8,
        mem_card_state_play_widget_anim_a,
        "MemCardStateBase_PlayWidgetAnim",
    ),
    (
        0x001d_9470,
        mem_card_state_set_mode_a,
        "MemCardStateBase_SetMode",
    ),
    (
        0x001d_97e0,
        mem_card_state_step_slot_dir_a,
        "MemCardStateBase_StepSlotDir",
    ),
    (
        0x001d_9818,
        mem_card_state_on_activate_a,
        "MemCardStateBase_OnActivate",
    ),
    (
        0x001d_9878,
        mem_card_state_on_deactivate_a,
        "MemCardStateBase_OnDeactivate",
    ),
    (
        0x001d_9880,
        mem_card_state_is_card_ready_a,
        "MemCardStateBase_IsCardReady",
    ),
    (
        0x001d_9948,
        mem_card_state_alloc_read_buffer_a,
        "MemCardStateBase_AllocReadBuffer",
    ),
    (0x001d_99c8, popup_confirm_ctor_a, "cFEPopupConfirm_ctor"),
    (
        0x001d_9a80,
        popup_confirm_init_buttons_a,
        "cFEPopupConfirm_InitButtons",
    ),
    (0x001d_9bd0, popup_confirm_v26_a, "cFEPopupConfirm_v26"),
    (0x001d_9ca8, popup_confirm_v27_a, "cFEPopupConfirm_v27"),
    (0x001d_9d18, popup_confirm_v25_a, "cFEPopupConfirm_v25"),
    (
        0x001d_dd28,
        mem_card_ui_get_field_1dc_a,
        "MemCardUI_GetField1dc",
    ),
    (
        0x001d_dd38,
        mem_card_ui_get_field_1f4_a,
        "MemCardUI_GetField1f4",
    ),
    (
        0x001d_dd48,
        mem_card_ui_get_field_1e0_a,
        "MemCardUI_GetField1e0",
    ),
    (
        0x001d_dd58,
        mem_card_ui_take_flag_1e4_a,
        "MemCardUI_TakeFlag1e4",
    ),
    (
        0x001d_dd68,
        mem_card_ui_get_field_1f0_a,
        "MemCardUI_GetField1f0",
    ),
    (
        0x001d_dd78,
        mem_card_ui_get_field_1a8_a,
        "MemCardUI_GetField1a8",
    ),
    (
        0x001d_dd88,
        mem_card_ui_take_flag_1f8_a,
        "MemCardUI_TakeFlag1f8",
    ),
    (
        0x001d_dd98,
        mem_card_ui_take_flag_1fc_a,
        "MemCardUI_TakeFlag1fc",
    ),
    (
        0x001d_dda8,
        mem_card_ui_get_field_1e8_a,
        "MemCardUI_GetField1e8",
    ),
    (
        0x001d_ddb8,
        mem_card_ui_take_flag_1ec_a,
        "MemCardUI_TakeFlag1ec",
    ),
    (0x001d_ddd8, mem_card_state_init_a, "MemCardStateBase_Init"),
    (0x001d_dde0, mem_card_state_v13_a, "MemCardStateBase_v13"),
    (
        0x001d_dde8,
        mem_card_state_on_widget_action_a,
        "MemCardStateBase_OnWidgetAction",
    ),
    (0x001d_ddf0, mem_card_state_v26_a, "MemCardStateBase_v26"),
    (0x001d_ddf8, mem_card_state_v33_a, "MemCardStateBase_v33"),
    (0x001d_de00, mem_card_state_v37_a, "MemCardStateBase_v37"),
    (0x001d_de08, mem_card_state_v38_a, "MemCardStateBase_v38"),
    (0x001d_de10, mem_card_state_v39_a, "MemCardStateBase_v39"),
    (
        0x001d_de18,
        mem_card_state_ctor_3_a,
        "MemCardStateBase_ctor_3",
    ),
    (
        0x001d_e150,
        device_select_dtor_a,
        "cFEStateOptionsDeviceSelect_dtor",
    ),
    (
        0x001d_e178,
        device_select_ctor_2_a,
        "cFEStateOptionsDeviceSelect_ctor_2",
    ),
    (0x001f_30c0, load_indicator_ctor_a, "LoadIndicator_ctor"),
    (0x001f_30d8, load_indicator_init_a, "LoadIndicator_Init"),
    (0x001f_3170, load_indicator_clear_a, "LoadIndicator_Clear"),
    (0x001f_3188, load_indicator_update_a, "LoadIndicator_Update"),
    (0x001f_31e0, load_indicator_draw_a, "LoadIndicator_Draw"),
    (
        0x001f_36c0,
        load_indicator_set_busy_a,
        "LoadIndicator_SetBusy",
    ),
    (
        0x001f_36d8,
        load_indicator_clear_busy_a,
        "LoadIndicator_ClearBusy",
    ),
    (
        0x0020_de30,
        replay_menu_on_widget_created_a,
        "OVScreenReplayMenu_OnWidgetCreated",
    ),
    (0x0020_df10, replay_count_check_a, "lbl_0020DF10"),
    (
        0x0020_df38,
        replay_menu_handle_input_a,
        "OVScreenReplayMenu_HandleInput",
    ),
    (
        0x0020_e530,
        replay_menu_update_a,
        "OVScreenReplayMenu_Update",
    ),
    (
        0x0020_e6b0,
        replay_menu_update_camera_text_a,
        "OVScreenReplayMenu_UpdateCameraText",
    ),
    (
        0x0020_e818,
        replay_menu_update_progress_bar_a,
        "OVScreenReplayMenu_UpdateProgressBar",
    ),
    (0x0021_c870, replay_menu_dtor_a, "OVScreenReplayMenu_dtor"),
    (0x0021_c898, replay_menu_ctor_a, "OVScreenReplayMenu_ctor"),
    (0x0023_d570, mc_manager_set_mode_a, "MCManager_SetMode"),
    (0x0039_2edc, record_update_div12_a, "lbl_00392EDC"),
    (0x0039_2ee4, record_update_div6_a, "lbl_00392EE4"),
    (0x0039_2eec, record_update_div3_a, "lbl_00392EEC"),
    (0x0039_2f08, record_update_div16_a, "lbl_00392F08"),
    (0x0039_2f20, record_update_div8_a, "lbl_00392F20"),
    (0x0039_2f38, record_update_div4_a, "lbl_00392F38"),
    (0x0039_2f50, record_update_div2_a, "lbl_00392F50"),
    (0x0039_2f5c, record_update_a, "lbl_00392F5C"),
    (0x003c_555c, set_callback_slot_4958c8_a, "lbl_003C555C"),
    (0x003c_556c, set_callback_slot_4958d0_a, "lbl_003C556C"),
    (0x003c_557c, set_callback_slot_4958d8_a, "lbl_003C557C"),
    (0x003c_558c, set_callback_slot_4958e0_a, "lbl_003C558C"),
    (0x003c_55dc, set_callback_slot_495920_a, "lbl_003C55DC"),
    (
        0x001d_64c0,
        mem_card_ui_apply_sound_mode_a,
        "MemCardUI_ApplySoundMode",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x0015_0ea8, attribute_raise_level_bdf_a, "lbl_00150EA8"),
    (0x0015_0ed0, attribute_raise_level_be0_a, "lbl_00150ED0"),
    (0x0015_0ef8, attribute_raise_level_be1_a, "lbl_00150EF8"),
    (0x0015_0f20, attribute_raise_level_be2_a, "lbl_00150F20"),
    (0x0015_0f48, attribute_raise_level_be3_a, "lbl_00150F48"),
    (0x0015_0f70, attribute_raise_level_be4_a, "lbl_00150F70"),
    (0x0015_0f98, attribute_raise_level_be5_a, "lbl_00150F98"),
    (0x0015_1220, attribute_cost_word_bdf_a, "lbl_00151220"),
    (0x0015_1248, attribute_cost_word_be0_a, "lbl_00151248"),
    (0x0015_1270, attribute_cost_word_be1_a, "lbl_00151270"),
    (0x0015_1298, attribute_cost_word_be2_a, "lbl_00151298"),
    (0x0015_12c0, attribute_cost_word_be3_a, "lbl_001512C0"),
    (0x0015_12e8, attribute_cost_word_be4_a, "lbl_001512E8"),
    (0x0015_1310, attribute_cost_word_be5_a, "lbl_00151310"),
    (
        0x0018_d7f0,
        device_select_ctor_a,
        "cFEStateOptionsDeviceSelect_ctor",
    ),
    (
        0x0018_d868,
        device_select_init_a,
        "cFEStateOptionsDeviceSelect_Init",
    ),
    (
        0x0018_ddd0,
        device_select_on_widget_notify_a,
        "cFEStateOptionsDeviceSelect_OnWidgetNotify",
    ),
    (
        0x0018_dea0,
        device_select_on_widget_action_a,
        "cFEStateOptionsDeviceSelect_OnWidgetAction",
    ),
    (
        0x0018_e178,
        device_select_v37_a,
        "cFEStateOptionsDeviceSelect_v37",
    ),
    (
        0x0018_e2c0,
        device_select_v38_a,
        "cFEStateOptionsDeviceSelect_v38",
    ),
    (
        0x0018_e368,
        device_select_v39_a,
        "cFEStateOptionsDeviceSelect_v39",
    ),
    (
        0x0018_e478,
        device_select_v33_a,
        "cFEStateOptionsDeviceSelect_v33",
    ),
    (
        0x0018_e510,
        device_select_display_status_a,
        "cFEStateOptionsDeviceSelect_v26",
    ),
    (
        0x0018_ea98,
        select_profile_ctor_a,
        "FEScreenSelectProfile_ctor",
    ),
    (
        0x001c_5dd8,
        popup_confirm_rebuild_a,
        "cFEPopupConfirm_Rebuild",
    ),
    (
        0x001d_15f8,
        videos_ctor_a,
        "cFEStateRewardGalleryVideos_ctor",
    ),
    (
        0x001d_1660,
        videos_get_icon_path_a,
        "cFEStateRewardGalleryVideos_GetIconPath",
    ),
    (0x001d_1670, videos_v26_a, "cFEStateRewardGalleryVideos_v26"),
    (
        0x001d_16c0,
        videos_init_buttons_a,
        "cFEStateRewardGalleryVideos_InitButtons",
    ),
    (
        0x001d_1758,
        videos_clear_item_flags_a,
        "cFEStateRewardGalleryVideos_ClearItemFlags",
    ),
    (
        0x001d_5f38,
        mem_card_ui_on_save_start_a,
        "MemCardUI_OnSaveStart",
    ),
    (
        0x001d_64c0,
        mem_card_ui_apply_sound_mode_a,
        "MemCardUI_ApplySoundMode",
    ),
    (
        0x001d_66b0,
        mem_card_ui_on_save_done_a,
        "MemCardUI_OnSaveDone",
    ),
    (
        0x001d_67c8,
        mem_card_ui_on_load_done_a,
        "MemCardUI_OnLoadDone",
    ),
    (
        0x001d_68e8,
        mem_card_ui_confirm_overwrite_a,
        "MemCardUI_ConfirmOverwrite",
    ),
    (
        0x001d_69e0,
        mem_card_state_base_show_create_edit_msg_a,
        "MemCardStateBase_ShowCreateEditMsg",
    ),
    (
        0x001d_6ad0,
        mem_card_ui_on_load_failed_a,
        "MemCardUI_OnLoadFailed",
    ),
    (
        0x001d_6c28,
        mem_card_ui_on_save_failed_a,
        "MemCardUI_OnSaveFailed",
    ),
    (
        0x001d_6d88,
        mem_card_ui_on_card_not_detected_a,
        "MemCardUI_OnCardNotDetected",
    ),
    (
        0x001d_7010,
        mem_card_ui_on_save_corrupt_a,
        "MemCardUI_OnSaveCorrupt",
    ),
    (
        0x001d_7190,
        mem_card_ui_show_corrupt_save_a,
        "MemCardUI_ShowCorruptSave",
    ),
    (
        0x001d_72a8,
        mem_card_ui_on_load_aborted_a,
        "MemCardUI_OnLoadAborted",
    ),
    (
        0x001d_7318,
        mem_card_ui_confirm_format_a,
        "MemCardUI_ConfirmFormat",
    ),
    (
        0x001d_7420,
        mem_card_ui_on_format_done_a,
        "MemCardUI_OnFormatDone",
    ),
    (
        0x001d_7548,
        mem_card_ui_on_format_failed_a,
        "MemCardUI_OnFormatFailed",
    ),
    (
        0x001d_7688,
        mem_card_ui_confirm_delete_a,
        "MemCardUI_ConfirmDelete",
    ),
    (
        0x001d_77e8,
        mem_card_ui_on_card_not_detected2_a,
        "MemCardUI_OnCardNotDetected2",
    ),
    (
        0x001d_7998,
        mem_card_ui_on_not_enough_space_a,
        "MemCardUI_OnNotEnoughSpace",
    ),
    (
        0x001d_7b18,
        mem_card_ui_on_not_enough_space2_a,
        "MemCardUI_OnNotEnoughSpace2",
    ),
    (
        0x001d_7c68,
        mem_card_ui_on_name_exists_a,
        "MemCardUI_OnNameExists",
    ),
    (
        0x001d_7d70,
        mem_card_ui_on_different_card_a,
        "MemCardUI_OnDifferentCard",
    ),
    (
        0x001d_7ed0,
        mem_card_ui_on_delete_done_a,
        "MemCardUI_OnDeleteDone",
    ),
    (
        0x001d_8020,
        mem_card_ui_on_delete_failed_a,
        "MemCardUI_OnDeleteFailed",
    ),
    (
        0x001d_8160,
        mem_card_ui_try_next_slot_a,
        "MemCardUI_TryNextSlot",
    ),
    (
        0x001d_8240,
        mem_card_ui_on_no_cards_a,
        "MemCardUI_OnNoCards",
    ),
    (
        0x001d_8358,
        mem_card_ui_show_file_display_a,
        "MemCardUI_ShowFileDisplay",
    ),
    (
        0x001d_83a8,
        mem_card_ui_check_cards_present_a,
        "MemCardUI_CheckCardsPresent",
    ),
    (
        0x001d_8530,
        mem_card_state_show_message_a,
        "MemCardStateBase_ShowMessage",
    ),
    (0x001d_8670, mem_card_state_v46_a, "MemCardStateBase_v46"),
    (
        0x001d_86a0,
        mem_card_state_finish_a,
        "MemCardStateBase_Finish",
    ),
    (0x001d_86b0, mem_card_state_v45_a, "MemCardStateBase_v45"),
    (
        0x001d_8700,
        mem_card_state_on_child_event_a,
        "MemCardStateBase_OnChildEvent",
    ),
    (
        0x001d_8be0,
        mem_card_state_reset_state_a,
        "MemCardStateBase_ResetState",
    ),
    (
        0x001d_8c38,
        mem_card_state_reset_after_save_a,
        "MemCardStateBase_ResetAfterSave",
    ),
    (
        0x001d_8c50,
        mem_card_state_handle_input_a,
        "MemCardStateBase_HandleInput",
    ),
    (
        0x001d_8d68,
        mem_card_state_show_status_a,
        "MemCardStateBase_ShowStatus",
    ),
    (
        0x001d_8de0,
        mem_card_state_update_a,
        "MemCardStateBase_Update",
    ),
    (
        0x001d_9258,
        mem_card_state_sync_menu_selection_a,
        "MemCardStateBase_SyncMenuSelection",
    ),
    (
        0x001d_9308,
        mem_card_state_set_use_save_title_a,
        "MemCardStateBase_SetUseSaveTitle",
    ),
    (
        0x001d_9368,
        mem_card_state_set_mode_menu_a,
        "MemCardStateBase_SetModeMenu",
    ),
    (0x001d_93a8, mem_card_state_v27_a, "MemCardStateBase_v27"),
    (
        0x001d_93b0,
        mem_card_state_restart_a,
        "MemCardStateBase_Restart",
    ),
    (0x001d_93c0, mem_card_state_v28_a, "MemCardStateBase_v28"),
    (0x001d_93c8, mem_card_state_v30_a, "MemCardStateBase_v30"),
    (0x001d_93d0, mem_card_state_v29_a, "MemCardStateBase_v29"),
    (
        0x001d_93d8,
        mem_card_state_transition_out_a,
        "MemCardStateBase_TransitionOut",
    ),
    (
        0x001d_93e8,
        mem_card_state_play_widget_anim_a,
        "MemCardStateBase_PlayWidgetAnim",
    ),
    (
        0x001d_9470,
        mem_card_state_set_mode_a,
        "MemCardStateBase_SetMode",
    ),
    (
        0x001d_97e0,
        mem_card_state_step_slot_dir_a,
        "MemCardStateBase_StepSlotDir",
    ),
    (
        0x001d_9818,
        mem_card_state_on_activate_a,
        "MemCardStateBase_OnActivate",
    ),
    (
        0x001d_9878,
        mem_card_state_on_deactivate_a,
        "MemCardStateBase_OnDeactivate",
    ),
    (
        0x001d_9880,
        mem_card_state_is_card_ready_a,
        "MemCardStateBase_IsCardReady",
    ),
    (
        0x001d_9948,
        mem_card_state_alloc_read_buffer_a,
        "MemCardStateBase_AllocReadBuffer",
    ),
    (0x001d_99c8, popup_confirm_ctor_a, "cFEPopupConfirm_ctor"),
    (
        0x001d_9a80,
        popup_confirm_init_buttons_a,
        "cFEPopupConfirm_InitButtons",
    ),
    (0x001d_9bd0, popup_confirm_v26_a, "cFEPopupConfirm_v26"),
    (0x001d_9ca8, popup_confirm_v27_a, "cFEPopupConfirm_v27"),
    (0x001d_9d18, popup_confirm_v25_a, "cFEPopupConfirm_v25"),
    (
        0x001d_dd28,
        mem_card_ui_get_field_1dc_a,
        "MemCardUI_GetField1dc",
    ),
    (
        0x001d_dd38,
        mem_card_ui_get_field_1f4_a,
        "MemCardUI_GetField1f4",
    ),
    (
        0x001d_dd48,
        mem_card_ui_get_field_1e0_a,
        "MemCardUI_GetField1e0",
    ),
    (
        0x001d_dd58,
        mem_card_ui_take_flag_1e4_a,
        "MemCardUI_TakeFlag1e4",
    ),
    (
        0x001d_dd68,
        mem_card_ui_get_field_1f0_a,
        "MemCardUI_GetField1f0",
    ),
    (
        0x001d_dd78,
        mem_card_ui_get_field_1a8_a,
        "MemCardUI_GetField1a8",
    ),
    (
        0x001d_dd88,
        mem_card_ui_take_flag_1f8_a,
        "MemCardUI_TakeFlag1f8",
    ),
    (
        0x001d_dd98,
        mem_card_ui_take_flag_1fc_a,
        "MemCardUI_TakeFlag1fc",
    ),
    (
        0x001d_dda8,
        mem_card_ui_get_field_1e8_a,
        "MemCardUI_GetField1e8",
    ),
    (
        0x001d_ddb8,
        mem_card_ui_take_flag_1ec_a,
        "MemCardUI_TakeFlag1ec",
    ),
    (0x001d_ddd8, mem_card_state_init_a, "MemCardStateBase_Init"),
    (0x001d_dde0, mem_card_state_v13_a, "MemCardStateBase_v13"),
    (
        0x001d_dde8,
        mem_card_state_on_widget_action_a,
        "MemCardStateBase_OnWidgetAction",
    ),
    (0x001d_ddf0, mem_card_state_v26_a, "MemCardStateBase_v26"),
    (0x001d_ddf8, mem_card_state_v33_a, "MemCardStateBase_v33"),
    (0x001d_de00, mem_card_state_v37_a, "MemCardStateBase_v37"),
    (0x001d_de08, mem_card_state_v38_a, "MemCardStateBase_v38"),
    (0x001d_de10, mem_card_state_v39_a, "MemCardStateBase_v39"),
    (
        0x001d_de18,
        mem_card_state_ctor_3_a,
        "MemCardStateBase_ctor_3",
    ),
    (
        0x001d_e150,
        device_select_dtor_a,
        "cFEStateOptionsDeviceSelect_dtor",
    ),
    (
        0x001d_e178,
        device_select_ctor_2_a,
        "cFEStateOptionsDeviceSelect_ctor_2",
    ),
    (0x001f_30c0, load_indicator_ctor_a, "LoadIndicator_ctor"),
    (0x001f_30d8, load_indicator_init_a, "LoadIndicator_Init"),
    (0x001f_3170, load_indicator_clear_a, "LoadIndicator_Clear"),
    (0x001f_3188, load_indicator_update_a, "LoadIndicator_Update"),
    (0x001f_31e0, load_indicator_draw_a, "LoadIndicator_Draw"),
    (
        0x001f_36c0,
        load_indicator_set_busy_a,
        "LoadIndicator_SetBusy",
    ),
    (
        0x001f_36d8,
        load_indicator_clear_busy_a,
        "LoadIndicator_ClearBusy",
    ),
    (
        0x0020_de30,
        replay_menu_on_widget_created_a,
        "OVScreenReplayMenu_OnWidgetCreated",
    ),
    (0x0020_df10, replay_count_check_a, "lbl_0020DF10"),
    (
        0x0020_df38,
        replay_menu_handle_input_a,
        "OVScreenReplayMenu_HandleInput",
    ),
    (
        0x0020_e530,
        replay_menu_update_a,
        "OVScreenReplayMenu_Update",
    ),
    (
        0x0020_e6b0,
        replay_menu_update_camera_text_a,
        "OVScreenReplayMenu_UpdateCameraText",
    ),
    (
        0x0020_e818,
        replay_menu_update_progress_bar_a,
        "OVScreenReplayMenu_UpdateProgressBar",
    ),
    (0x0021_c870, replay_menu_dtor_a, "OVScreenReplayMenu_dtor"),
    (0x0021_c898, replay_menu_ctor_a, "OVScreenReplayMenu_ctor"),
    (0x0023_d570, mc_manager_set_mode_a, "MCManager_SetMode"),
    (0x0039_2edc, record_update_div12_a, "lbl_00392EDC"),
    (0x0039_2ee4, record_update_div6_a, "lbl_00392EE4"),
    (0x0039_2eec, record_update_div3_a, "lbl_00392EEC"),
    (0x0039_2f08, record_update_div16_a, "lbl_00392F08"),
    (0x0039_2f20, record_update_div8_a, "lbl_00392F20"),
    (0x0039_2f38, record_update_div4_a, "lbl_00392F38"),
    (0x0039_2f50, record_update_div2_a, "lbl_00392F50"),
    (0x0039_2f5c, record_update_a, "lbl_00392F5C"),
    (0x003c_555c, set_callback_slot_4958c8_a, "lbl_003C555C"),
    (0x003c_556c, set_callback_slot_4958d0_a, "lbl_003C556C"),
    (0x003c_557c, set_callback_slot_4958d8_a, "lbl_003C557C"),
    (0x003c_558c, set_callback_slot_4958e0_a, "lbl_003C558C"),
    (0x003c_55dc, set_callback_slot_495920_a, "lbl_003C55DC"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};

    // This module's private data range, gate word and magic (assignments.json, writer 7).
    // Data layout: common 0x0000..0x4000, part A1 0x4000..0x7000, part A2 0x7000..0xa000,
    // part B 0xa000..0xc000, part C 0xc000..0xe000, part D 0xe000..0xf000 (the gate word sits at
    // 0xf000).
    const DATA: u32 = 0x0158_0000;
    const GATE: u32 = 0x0158_f000;
    const MAGIC: u32 = 0x4e31_3707;
    const THIS: u32 = DATA;
    const ENGINE_OBJ: u32 = DATA + 0x1000;
    const SCREEN_OBJ: u32 = DATA + 0x1100;
    const OWNER_OBJ: u32 = DATA + 0x1200;
    const WIDGETS: u32 = DATA + 0x1400;
    const WIDGET_VT: u32 = DATA + 0x2400;
    const STATE_VT: u32 = DATA + 0x2800;
    const OWNER_VT: u32 = DATA + 0x2c00;
    const ANSWERS: u32 = DATA + 0x3400;
    const COUNT: u32 = DATA + 0x3800;
    const UNWIND_AT: u32 = DATA + 0x3804;
    const SEED: u32 = DATA + 0x3808;
    const RESULT: u32 = DATA + 0x3810;
    /// Part-private ranges.
    const PART_A1: u32 = DATA + 0x4000;
    const PART_A2: u32 = DATA + 0x7000;
    const PART_B: u32 = DATA + 0xa000;
    const PART_C: u32 = DATA + 0xc000;
    const PART_D: u32 = DATA + 0xe000;
    /// Every virtual slot of the fixture's tables points at this hooked, otherwise unused target.
    const VIRT: u32 = 0x0020_0ac0;
    const GAME_GP: u32 = crate::difftest::GAME_GP;

    /// The registers a boundary entry starts with (a0..a3, t0..t3); the parts adjust them.
    pub struct Regs {
        pub a: [u64; 4],
        pub t: [u64; 4],
    }

    /// `pointer` as a whole register: low word only, or with noncanonical upper words.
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

    fake_slots!(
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
            fake_00157330,
            s01,
            OVERRIDE_00157330,
            f_00157330__generated,
            0x0015_7330
        ),
        (
            fake_0015a478,
            s01,
            OVERRIDE_0015A478,
            f_0015a478__generated,
            0x0015_a478
        ),
        (
            fake_001c57a0,
            s03,
            OVERRIDE_001C57A0,
            f_001c57a0__generated,
            0x001c_57a0
        ),
        (
            fake_001c57c0,
            s03,
            OVERRIDE_001C57C0,
            f_001c57c0__generated,
            0x001c_57c0
        ),
        (
            fake_001c58e8,
            s03,
            OVERRIDE_001C58E8,
            f_001c58e8__generated,
            0x001c_58e8
        ),
        (
            fake_001c5dd8,
            s03,
            OVERRIDE_001C5DD8,
            f_001c5dd8__generated,
            0x001c_5dd8
        ),
        (
            fake_001c6b08,
            s03,
            OVERRIDE_001C6B08,
            f_001c6b08__generated,
            0x001c_6b08
        ),
        (
            fake_001c7738,
            s03,
            OVERRIDE_001C7738,
            f_001c7738__generated,
            0x001c_7738
        ),
        (
            fake_001c8a38,
            s03,
            OVERRIDE_001C8A38,
            f_001c8a38__generated,
            0x001c_8a38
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
            fake_001d53b0,
            s04,
            OVERRIDE_001D53B0,
            f_001d53b0__generated,
            0x001d_53b0
        ),
        (
            fake_001d5428,
            s04,
            OVERRIDE_001D5428,
            f_001d5428__generated,
            0x001d_5428
        ),
        (
            fake_001d7190,
            s04,
            OVERRIDE_001D7190,
            f_001d7190__generated,
            0x001d_7190
        ),
        (
            fake_001d8c38,
            s04,
            OVERRIDE_001D8C38,
            f_001d8c38__generated,
            0x001d_8c38
        ),
        (
            fake_001d9308,
            s04,
            OVERRIDE_001D9308,
            f_001d9308__generated,
            0x001d_9308
        ),
        (
            fake_001d99c8,
            s04,
            OVERRIDE_001D99C8,
            f_001d99c8__generated,
            0x001d_99c8
        ),
        (
            fake_001d9a80,
            s04,
            OVERRIDE_001D9A80,
            f_001d9a80__generated,
            0x001d_9a80
        ),
        (
            fake_0020ab50,
            s05,
            OVERRIDE_0020AB50,
            f_0020ab50__generated,
            0x0020_ab50
        ),
        (
            fake_0020e6b0,
            s05,
            OVERRIDE_0020E6B0,
            f_0020e6b0__generated,
            0x0020_e6b0
        ),
        (
            fake_0020e818,
            s05,
            OVERRIDE_0020E818,
            f_0020e818__generated,
            0x0020_e818
        ),
        (
            fake_0020e900,
            s05,
            OVERRIDE_0020E900,
            f_0020e900__generated,
            0x0020_e900
        ),
        (
            fake_00227f80,
            s05,
            OVERRIDE_00227F80,
            f_00227f80__generated,
            0x0022_7f80
        ),
        (
            fake_00230488,
            s06,
            OVERRIDE_00230488,
            f_00230488__generated,
            0x0023_0488
        ),
        (
            fake_0023c898,
            s06,
            OVERRIDE_0023C898,
            f_0023c898__generated,
            0x0023_c898
        ),
        (
            fake_0023c8f0,
            s06,
            OVERRIDE_0023C8F0,
            f_0023c8f0__generated,
            0x0023_c8f0
        ),
        (
            fake_0023cae8,
            s06,
            OVERRIDE_0023CAE8,
            f_0023cae8__generated,
            0x0023_cae8
        ),
        (
            fake_0023d570,
            s06,
            OVERRIDE_0023D570,
            f_0023d570__generated,
            0x0023_d570
        ),
        (
            fake_0023d618,
            s06,
            OVERRIDE_0023D618,
            f_0023d618__generated,
            0x0023_d618
        ),
        (
            fake_0023fae0,
            s06,
            OVERRIDE_0023FAE0,
            f_0023fae0__generated,
            0x0023_fae0
        ),
        (
            fake_0023fb18,
            s06,
            OVERRIDE_0023FB18,
            f_0023fb18__generated,
            0x0023_fb18
        ),
        (
            fake_00241380,
            s06,
            OVERRIDE_00241380,
            f_00241380__generated,
            0x0024_1380
        ),
        (
            fake_00241400,
            s06,
            OVERRIDE_00241400,
            f_00241400__generated,
            0x0024_1400
        ),
        (
            fake_00241dc8,
            s06,
            OVERRIDE_00241DC8,
            f_00241dc8__generated,
            0x0024_1dc8
        ),
        (
            fake_00241e18,
            s06,
            OVERRIDE_00241E18,
            f_00241e18__generated,
            0x0024_1e18
        ),
        (
            fake_0026f980,
            s07,
            OVERRIDE_0026F980,
            f_0026f980__generated,
            0x0026_f980
        ),
        (
            fake_0026fa78,
            s07,
            OVERRIDE_0026FA78,
            f_0026fa78__generated,
            0x0026_fa78
        ),
        (
            fake_0026fb88,
            s07,
            OVERRIDE_0026FB88,
            f_0026fb88__generated,
            0x0026_fb88
        ),
        (
            fake_002706b8,
            s07,
            OVERRIDE_002706B8,
            f_002706b8__generated,
            0x0027_06b8
        ),
        (
            fake_00284bb0,
            s07,
            OVERRIDE_00284BB0,
            f_00284bb0__generated,
            0x0028_4bb0
        ),
        (
            fake_00284c28,
            s07,
            OVERRIDE_00284C28,
            f_00284c28__generated,
            0x0028_4c28
        ),
        (
            fake_00285fb0,
            s07,
            OVERRIDE_00285FB0,
            f_00285fb0__generated,
            0x0028_5fb0
        ),
        (
            fake_00286200,
            s07,
            OVERRIDE_00286200,
            f_00286200__generated,
            0x0028_6200
        ),
        (
            fake_00287410,
            s07,
            OVERRIDE_00287410,
            f_00287410__generated,
            0x0028_7410
        ),
        (
            fake_00287488,
            s07,
            OVERRIDE_00287488,
            f_00287488__generated,
            0x0028_7488
        ),
        (
            fake_00287520,
            s07,
            OVERRIDE_00287520,
            f_00287520__generated,
            0x0028_7520
        ),
        (
            fake_00287558,
            s07,
            OVERRIDE_00287558,
            f_00287558__generated,
            0x0028_7558
        ),
        (
            fake_002875d0,
            s07,
            OVERRIDE_002875D0,
            f_002875d0__generated,
            0x0028_75d0
        ),
        (
            fake_00287670,
            s07,
            OVERRIDE_00287670,
            f_00287670__generated,
            0x0028_7670
        ),
        (
            fake_002876a0,
            s07,
            OVERRIDE_002876A0,
            f_002876a0__generated,
            0x0028_76a0
        ),
        (
            fake_002876d0,
            s07,
            OVERRIDE_002876D0,
            f_002876d0__generated,
            0x0028_76d0
        ),
        (
            fake_0028b180,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            0x0028_b180
        ),
        (
            fake_002c24d0,
            s08,
            OVERRIDE_002C24D0,
            f_002c24d0__generated,
            0x002c_24d0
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
            fake_002c26d0,
            s08,
            OVERRIDE_002C26D0,
            f_002c26d0__generated,
            0x002c_26d0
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
            fake_00317e30,
            s10,
            OVERRIDE_00317E30,
            f_00317e30__generated,
            0x0031_7e30
        ),
        (
            fake_00317e98,
            s10,
            OVERRIDE_00317E98,
            f_00317e98__generated,
            0x0031_7e98
        ),
        (
            fake_00320c48,
            s10,
            OVERRIDE_00320C48,
            f_00320c48__generated,
            0x0032_0c48
        ),
        (
            fake_00391e30,
            s12,
            OVERRIDE_00391E30,
            f_00391e30__generated,
            0x0039_1e30
        ),
        (
            fake_003921f0,
            s12,
            OVERRIDE_003921F0,
            f_003921f0__generated,
            0x0039_21f0
        ),
        (
            fake_00397140,
            s13,
            OVERRIDE_00397140,
            f_00397140__generated,
            0x0039_7140
        ),
        (
            fake_00397cc0,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            fake_003983f0,
            s13,
            OVERRIDE_003983F0,
            f_003983f0__generated,
            0x0039_83f0
        ),
        (
            fake_0039b7b0,
            s13,
            OVERRIDE_0039B7B0,
            f_0039b7b0__generated,
            0x0039_b7b0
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
            fake_0039c820,
            s13,
            OVERRIDE_0039C820,
            f_0039c820__generated,
            0x0039_c820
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
            fake_0039e510,
            s13,
            OVERRIDE_0039E510,
            f_0039e510__generated,
            0x0039_e510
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
            fake_0039f4c0,
            s13,
            OVERRIDE_0039F4C0,
            f_0039f4c0__generated,
            0x0039_f4c0
        ),
        (
            fake_0039fcc8,
            s13,
            OVERRIDE_0039FCC8,
            f_0039fcc8__generated,
            0x0039_fcc8
        ),
        (
            fake_003a0c50,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            fake_003a0d00,
            s13,
            OVERRIDE_003A0D00,
            f_003a0d00__generated,
            0x003a_0d00
        ),
        (
            fake_003a0e90,
            s13,
            OVERRIDE_003A0E90,
            f_003a0e90__generated,
            0x003a_0e90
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

    /// One guest callee: counts the call, logs it, answers from the per-seed table (the parts
    /// refine the answer per callee) and unwinds at the seed-chosen call index.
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
        let mut answer = c.bus.read64(ANSWERS + 8 * (n % 64));
        if target == STR_HASH {
            answer = hash;
        }
        if target == FIND_OBJECT {
            answer = if answer & 3 == 0 {
                0
            } else {
                widget(answer as u32) as u64
            };
        }
        answer = tp0::answer(c, target, n, seed, answer);
        answer = ta1::answer(c, target, n, seed, answer);
        answer = ta2::answer(c, target, n, seed, answer);
        answer = tb::answer(c, target, n, seed, answer);
        answer = tc::answer(c, target, n, seed, answer);
        answer = td::answer(c, target, n, seed, answer);
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// A vtable of 128 slots (`{ i16 delta; i16; u32 target }`): every target is `VIRT`, the
    /// delta cycles through 0, 4, -4 and 8 with the seed.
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

    /// The common machine: the ELF image, the fakes, the state object with its engine, screen and
    /// owner, sixteen widgets and the callee answer table; then the parts' per-entry setup.
    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3707_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus
            .write32(UNWIND_AT, if seed < 16 { u32::MAX } else { seed % 12 });
        fill_random(c, &mut rng, THIS, 0x1000);
        for k in 0..16 {
            fill_random(c, &mut rng, widget(k), 0x100);
            c.bus.write32(widget(k) + 8, WIDGET_VT);
            c.bus
                .write8(widget(k) + 0x95, [2u8, 0, 3, 2][((seed + k) % 4) as usize]);
        }
        for object in [ENGINE_OBJ, SCREEN_OBJ, OWNER_OBJ] {
            fill_random(c, &mut rng, object, 0x100);
        }
        fill_table(c, WIDGET_VT, seed);
        fill_table(c, STATE_VT, seed + 1);
        fill_table(c, OWNER_VT, seed + 2);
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
        c.bus.write32(THIS + 0x08, STATE_VT);
        c.bus.write32(THIS + 0x10, ENGINE_OBJ);
        c.bus.write32(THIS + 0x20, OWNER_OBJ);
        c.bus.write32(THIS + 0x40, SCREEN_OBJ);
        c.bus.write32(OWNER_OBJ, OWNER_VT);
        c.bus.write32(OWNER_OBJ + 8, OWNER_VT);
        c.bus
            .write32(ENGINE_OBJ + 0x14, [0, OWNER_OBJ][(seed as usize / 2) % 2]);
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        let mut regs = Regs {
            a: [
                wide(THIS, seed),
                random,
                random.rotate_left(17),
                random.rotate_left(33),
            ],
            t: [
                random.rotate_left(5),
                random.rotate_left(9),
                random.rotate_left(13),
                random.rotate_left(21),
            ],
        };
        tp0::setup(c, &mut rng, seed, entry, &mut regs);
        ta1::setup(c, &mut rng, seed, entry, &mut regs);
        ta2::setup(c, &mut rng, seed, entry, &mut regs);
        tb::setup(c, &mut rng, seed, entry, &mut regs);
        tc::setup(c, &mut rng, seed, entry, &mut regs);
        td::setup(c, &mut rng, seed, entry, &mut regs);
        for i in 0..4 {
            c.g[A0 + i][0] = regs.a[i];
            c.g[T0 + i][0] = regs.t[i];
        }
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

    /// The sibling cores the old wrappers tail-call (`f_00151310`, `f_00150f98`, `f_00392f5c`,
    /// `f_00392eec`, `f_003c55dc`): the typed wrappers fold them into their own typed cores
    /// (`attribute_cost_word`, `attribute_raise_level`, `record_update`, `set_callback_slot`), so
    /// only their call records are dropped from the old trace. They still ran: their RAM effect and
    /// the final `v0` are compared against the typed side.
    fn drop_siblings(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x0015_1310 | 0x0015_0f98 | 0x0039_2f5c | 0x0039_2eec | 0x003c_55dc => {
                fakes::Map::Drop(0)
            }
            _ => fakes::Map::Keep,
        }
    }

    macro_rules! boundary_test_p0 {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary_mapped(
                    new,
                    $seeds,
                    &|c, seed| setup(c, seed, $entry),
                    drop_siblings,
                    &[],
                );
            }
        };
    }

    // ---- p0: label fragments that are complete leaf routines ------------------------------------
    //
    // Branch coverage: attribute stubs: levels 0, 1, 4, 5 (returns 0), 6, 9, 10, 12, 127, -128,
    // -5 and -1 for each level byte (the quotient `(level -/+ 1) / 5` takes negative, zero and
    // positive values), profile and slot 0..3, `t3`/`t4`/`a1`/`a2` with noncanonical upper halves,
    // a random running total. `replay_count_check`: zero and nonzero word at `+0x9c`, `a2` in and
    // out of 2..=5 (negative and wide values too). Record update: divisor fields 0, 1, -1, 2, 3,
    // 5, large and negative (the zero-divisor and `i32::MIN / -1` paths of `div`), both orders of
    // the two fields (min/max select), the zero and nonzero flag word (+0x28), dividends negative,
    // zero, positive, wide and noncanonical (the 64-bit compare of the shift wrappers).
    // Callback slots: the pointer with a noncanonical upper half.
    mod tp0 {
        use super::*;

        const REC: u32 = DATA + 0x3c00;
        const BUF: u32 = DATA + 0x3d00;
        const SLOT: u32 = DATA + 0x3e00;
        const RAISE: [u32; 7] = [
            0x0015_0ea8,
            0x0015_0ed0,
            0x0015_0ef8,
            0x0015_0f20,
            0x0015_0f48,
            0x0015_0f70,
            0x0015_0f98,
        ];
        const COST: [u32; 7] = [
            0x0015_1220,
            0x0015_1248,
            0x0015_1270,
            0x0015_1298,
            0x0015_12c0,
            0x0015_12e8,
            0x0015_1310,
        ];

        /// A record of the attribute table (profile and slot from the seed) with level bytes and a
        /// running total; returns the profile and slot as register values.
        fn attribute_record_setup(
            c: &mut Cpu,
            rng: &mut difftest::Rng,
            seed: u32,
            index: u32,
        ) -> (u64, u64) {
            let major = [0u64, 1, 2, 3][seed as usize % 4];
            let minor = [0u64, 1, 2, 3][(seed as usize / 4) % 4];
            let record = ((0x9b50 * major + 0xf88 * minor) as u32).wrapping_add(0x004a_6ca8);
            for k in 0..7u32 {
                c.bus
                    .write8(record + 0xbdf + k, (rng.next_u32() % 12) as u8);
            }
            let level = [0u8, 1, 4, 5, 6, 9, 10, 12, 0x7f, 0x80, 0xfb, 0xff, 3, 5, 2]
                [(seed as usize / 16 + seed as usize) % 15];
            c.bus.write8(record + 0xbdf + index, level);
            c.bus.write32(record + 0xac4, rng.next_u32());
            let upper = [0u64, 0x1_0000_0000, 0xffff_ffff_0000_0000][(seed as usize / 3) % 3];
            (upper | major, upper | minor)
        }

        pub fn setup(c: &mut Cpu, rng: &mut difftest::Rng, seed: u32, entry: u32, regs: &mut Regs) {
            if let Some(k) = RAISE.iter().position(|&e| e == entry) {
                let (major, minor) = attribute_record_setup(c, rng, seed, k as u32);
                regs.t[3] = major;
                c.g[T4][0] = minor;
                return;
            }
            if let Some(k) = COST.iter().position(|&e| e == entry) {
                let (major, minor) = attribute_record_setup(c, rng, seed, k as u32);
                regs.a[1] = major;
                regs.a[2] = minor;
                return;
            }
            match entry {
                0x0020_df10 => {
                    c.bus
                        .write32(THIS + 0x9c, [0u32, 1, 0xffff_ffff, 7][seed as usize % 4]);
                    regs.a[2] = [
                        0u64,
                        1,
                        2,
                        3,
                        4,
                        5,
                        6,
                        7,
                        0xffff_ffff,
                        0x1_0000_0003,
                        u64::MAX,
                        0x8000_0000,
                        0xffff_ffff_ffff_fffe,
                    ][seed as usize % 13];
                }
                0x0039_2edc | 0x0039_2ee4 | 0x0039_2eec | 0x0039_2f08 | 0x0039_2f20
                | 0x0039_2f38 | 0x0039_2f50 | 0x0039_2f5c => {
                    let fields = [
                        0u32,
                        1,
                        2,
                        3,
                        5,
                        0xffff_ffff,
                        100,
                        0x7fff_ffff,
                        0x8000_0000,
                        7,
                        0xffff_fff0,
                    ];
                    c.bus.write32(REC + 0x18, fields[seed as usize % 11]);
                    c.bus
                        .write32(REC + 0x1c, fields[(seed as usize / 3 + 5) % 11]);
                    c.bus.write32(REC + 8, BUF);
                    c.bus.write32(REC + 0x20, rng.next_u32());
                    c.bus.write32(REC + 0x24, rng.next_u32());
                    c.bus.write32(
                        REC + 0x28,
                        [0u32, 1, 0x80, 0, 0xffff_ffff][seed as usize % 5],
                    );
                    c.bus.write32(REC + 0x2c, rng.next_u32());
                    for k in 0..4 {
                        c.bus.write32(BUF + 4 * k, rng.next_u32());
                    }
                    regs.t[0] = wide(REC, seed / 7);
                    regs.a[3] = [
                        0u64,
                        1,
                        u64::MAX,
                        17,
                        100,
                        0xffff_ffff_ffff_ff9c,
                        0x7fff_ffff,
                        0xffff_ffff_8000_0000,
                        0x1_0000_0005,
                        0x8000_0000,
                        0xffff_ffff_ffff_fff0,
                        0x12345,
                        0xffff_ffff_ffff_fff1,
                        0x2f,
                    ][(seed as usize / 2) % 14];
                }
                0x003c_555c | 0x003c_556c | 0x003c_557c | 0x003c_558c | 0x003c_55dc => {
                    c.bus.write32(SLOT, rng.next_u32());
                    regs.a[1] = wide(SLOT, seed);
                }
                _ => {}
            }
        }

        pub fn answer(_c: &mut Cpu, _target: u32, _n: u32, _seed: u32, answer: u64) -> u64 {
            answer
        }
    }

    boundary_test_p0!(
        attribute_raise_level_bdf_boundary,
        0x0015_0ea8,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_raise_level_bdf_a,
        64
    );
    boundary_test_p0!(
        attribute_raise_level_be0_boundary,
        0x0015_0ed0,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_raise_level_be0_a,
        64
    );
    boundary_test_p0!(
        attribute_raise_level_be1_boundary,
        0x0015_0ef8,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_raise_level_be1_a,
        64
    );
    boundary_test_p0!(
        attribute_raise_level_be2_boundary,
        0x0015_0f20,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_raise_level_be2_a,
        64
    );
    boundary_test_p0!(
        attribute_raise_level_be3_boundary,
        0x0015_0f48,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_raise_level_be3_a,
        64
    );
    boundary_test_p0!(
        attribute_raise_level_be4_boundary,
        0x0015_0f70,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_raise_level_be4_a,
        64
    );
    boundary_test_p0!(
        attribute_raise_level_be5_boundary,
        0x0015_0f98,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_raise_level_be5_a,
        64
    );
    boundary_test_p0!(
        attribute_cost_word_bdf_boundary,
        0x0015_1220,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_cost_word_bdf_a,
        64
    );
    boundary_test_p0!(
        attribute_cost_word_be0_boundary,
        0x0015_1248,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_cost_word_be0_a,
        64
    );
    boundary_test_p0!(
        attribute_cost_word_be1_boundary,
        0x0015_1270,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_cost_word_be1_a,
        64
    );
    boundary_test_p0!(
        attribute_cost_word_be2_boundary,
        0x0015_1298,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_cost_word_be2_a,
        64
    );
    boundary_test_p0!(
        attribute_cost_word_be3_boundary,
        0x0015_12c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_cost_word_be3_a,
        64
    );
    boundary_test_p0!(
        attribute_cost_word_be4_boundary,
        0x0015_12e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_cost_word_be4_a,
        64
    );
    boundary_test_p0!(
        attribute_cost_word_be5_boundary,
        0x0015_1310,
        ssx3_game_base::difftest::fakes::deleted_body,
        attribute_cost_word_be5_a,
        64
    );
    boundary_test_p0!(
        replay_count_check_boundary,
        0x0020_df10,
        ssx3_game_base::difftest::fakes::deleted_body,
        replay_count_check_a,
        64
    );
    boundary_test_p0!(
        record_update_div12_boundary,
        0x0039_2edc,
        ssx3_game_base::difftest::fakes::deleted_body,
        record_update_div12_a,
        48
    );
    boundary_test_p0!(
        record_update_div6_boundary,
        0x0039_2ee4,
        ssx3_game_base::difftest::fakes::deleted_body,
        record_update_div6_a,
        48
    );
    boundary_test_p0!(
        record_update_div3_boundary,
        0x0039_2eec,
        ssx3_game_base::difftest::fakes::deleted_body,
        record_update_div3_a,
        48
    );
    boundary_test_p0!(
        record_update_div16_boundary,
        0x0039_2f08,
        ssx3_game_base::difftest::fakes::deleted_body,
        record_update_div16_a,
        64
    );
    boundary_test_p0!(
        record_update_div8_boundary,
        0x0039_2f20,
        ssx3_game_base::difftest::fakes::deleted_body,
        record_update_div8_a,
        64
    );
    boundary_test_p0!(
        record_update_div4_boundary,
        0x0039_2f38,
        ssx3_game_base::difftest::fakes::deleted_body,
        record_update_div4_a,
        64
    );
    boundary_test_p0!(
        record_update_div2_boundary,
        0x0039_2f50,
        ssx3_game_base::difftest::fakes::deleted_body,
        record_update_div2_a,
        64
    );
    boundary_test_p0!(
        record_update_boundary,
        0x0039_2f5c,
        ssx3_game_base::difftest::fakes::deleted_body,
        record_update_a,
        128
    );
    boundary_test_p0!(
        set_callback_slot_4958c8_boundary,
        0x003c_555c,
        ssx3_game_base::difftest::fakes::deleted_body,
        set_callback_slot_4958c8_a,
        16
    );
    boundary_test_p0!(
        set_callback_slot_4958d0_boundary,
        0x003c_556c,
        ssx3_game_base::difftest::fakes::deleted_body,
        set_callback_slot_4958d0_a,
        16
    );
    boundary_test_p0!(
        set_callback_slot_4958d8_boundary,
        0x003c_557c,
        ssx3_game_base::difftest::fakes::deleted_body,
        set_callback_slot_4958d8_a,
        16
    );
    boundary_test_p0!(
        set_callback_slot_4958e0_boundary,
        0x003c_558c,
        ssx3_game_base::difftest::fakes::deleted_body,
        set_callback_slot_4958e0_a,
        16
    );
    boundary_test_p0!(
        set_callback_slot_495920_boundary,
        0x003c_55dc,
        ssx3_game_base::difftest::fakes::deleted_body,
        set_callback_slot_495920_a,
        16
    );

    // -----------------------------------------------------------------------------------------
    // Part A1: the MemCardUI callbacks (fememcardcallbacks).
    //
    // Fixture (all inside PART_A1): the application (`gp - 0x848`) with its locale and the
    // locale's table (pointer at +4), the memory-card state (`gp - 0x10c8`) with its table, flags
    // and popup (table behind +8), the card manager with its card (table at +0) and the
    // `callbackIsLoadPressed` word, and for the sound mode the audio singleton's fields (the
    // `GetInstance` answers are per call index: the fields the body reads sit at different
    // offsets, so each read gets an instance pointer that lands on its words) with the holder
    // chain, the language target and the notification table.
    //
    // Branches reached:
    //  * OnSaveStart: leaf.
    //  * ApplySoundMode: every mode mapping (1, 0, 2, 3, other: 4, 0x1_0000_0001, -1,
    //    0x1_0000_0002: the whole-register compares), the holder answering exactly 1 (rebuild,
    //    seeds < 16 reach every call of it) and 0/2/0x1_0000_0001/-1 (no rebuild; the answer is
    //    left in v0), noncanonical instance pointers.
    //  * OnSaveDone / OnLoadDone: the auto flag zero (done popup: text, popup type, getPopup,
    //    "Continue" label) and nonzero (0, 1, -1, 0x8000_0000: close through slot 0x140).
    //  * ConfirmOverwrite, ShowCreateEditMsg, OnLoadFailed, OnSaveFailed, OnSaveCorrupt: straight
    //    line; the buffer request answering a pointer, 0 (no free), a wide pointer and
    //    0x1_0000_0000 (nonzero as a whole register: freed), the table deltas cycling.
    //  * OnCardNotDetected: the manager's save flag set, the delete flag set, both clear with
    //    `callbackIsLoadPressed` answering nonzero (1, 0x1_0000_0000, -1, 2: whole-register test)
    //    -> "Continue" popup; both clear and answering 0 -> "Retry" (default) / "Cancel".
    //  Every callee unwinds at call index `seed % 12` for seeds >= 16 (the harness).
    //  Not reached: a null application/locale/popup (the real game never has them here).
    mod ta1 {
        use super::*;

        const ENTRIES: [u32; 9] = [
            0x001d_64c0,
            0x001d_66b0,
            0x001d_67c8,
            0x001d_68e8,
            0x001d_69e0,
            0x001d_6ad0,
            0x001d_6c28,
            0x001d_6d88,
            0x001d_7010,
        ];
        const APPLY: u32 = 0x001d_64c0;
        const NOT_DETECTED: u32 = 0x001d_6d88;

        const GET_MC_MANAGER: u32 = 0x0022_7f80;
        const NEW_NAMED: u32 = 0x0031_7e30;
        const GET_INSTANCE: u32 = 0x0028_b180;

        // Layout inside PART_A1 (0x3000 bytes).
        const APP: u32 = PART_A1;
        const LOCALE: u32 = PART_A1 + 0x100;
        const LOCALE_VT: u32 = PART_A1 + 0x200;
        const FE: u32 = PART_A1 + 0x600;
        const FE_VT: u32 = PART_A1 + 0x900;
        const POPUP: u32 = PART_A1 + 0xd00;
        const POPUP_VT: u32 = PART_A1 + 0xe00;
        const MC: u32 = PART_A1 + 0x1200;
        const CARD: u32 = PART_A1 + 0x1700;
        const CARD_VT: u32 = PART_A1 + 0x1800;
        const HOLDER: u32 = PART_A1 + 0x1c00;
        const ROOT: u32 = PART_A1 + 0x1d00;
        const TARGET: u32 = PART_A1 + 0x1f00;
        const TARGET_VT: u32 = PART_A1 + 0x2000;
        /// The words the audio instances' fields land on.
        const FIELDS: u32 = PART_A1 + 0x2400;
        const AUDIO_VT: u32 = PART_A1 + 0x2500;
        const BUFS: u32 = PART_A1 + 0x2900;
        const BUF: u32 = BUFS + 0x10;
        const ENTRY: u32 = PART_A1 + 0x2fe0;
        const VARIANT: u32 = PART_A1 + 0x2fe4;

        /// The audio instance the `n`-th call answers: the field the body reads from it picks
        /// where the pointer lands (`instance + offset` is a word of `FIELDS`).
        fn instance(n: u32) -> u32 {
            match n {
                8 => (FIELDS + 0x10).wrapping_sub(0x62b8),
                9 => (FIELDS + 0x14).wrapping_sub(0x62b4),
                10 => (FIELDS + 0x18).wrapping_sub(0x534),
                27 => (FIELDS + 0x20).wrapping_sub(0x5558),
                _ => FIELDS.wrapping_sub(0x118),
            }
        }

        pub fn setup(c: &mut Cpu, rng: &mut difftest::Rng, seed: u32, entry: u32, regs: &mut Regs) {
            if !ENTRIES.contains(&entry) {
                return;
            }
            c.bus.write32(ENTRY, entry);
            for (base, bytes) in [
                (APP, 0x100),
                (LOCALE, 0x100),
                (FE, 0x300),
                (POPUP, 0x100),
                (MC, 0x500),
                (CARD, 0x100),
            ] {
                fill_random(c, rng, base, bytes);
            }
            // The application, its locale (table pointer at +4).
            c.bus.write32(APP + 0x8c, LOCALE);
            c.bus.write32(LOCALE + 4, LOCALE_VT);
            fill_table(c, LOCALE_VT, seed + 3);
            // The memory-card state: table, the two auto flags, the popup.
            c.bus.write32(FE + 8, FE_VT);
            fill_table(c, FE_VT, seed + 5);
            let flags = [0u32, 1, 0, 0xffff_ffff, 0, 0x8000_0000];
            c.bus.write32(FE + 0x204, flags[(seed as usize / 2) % 6]);
            c.bus.write32(FE + 0x208, flags[(seed as usize / 3) % 6]);
            c.bus.write32(FE + 0x218, POPUP);
            c.bus.write32(POPUP + 8, POPUP_VT);
            fill_table(c, POPUP_VT, seed + 7);
            // The card manager: card (table at +0), callback word, the two flags.
            let variant = seed % 4;
            c.bus.write32(VARIANT, variant);
            let flag = [1u32, 0x8000_0000, 0xffff_ffff, 0x100][(seed as usize / 16) % 4];
            let (save, delete) = match variant {
                0 => (flag, rng.next_u32()),
                1 => (0, flag),
                _ => (0, 0),
            };
            c.bus.write32(MC + 0xbc, save);
            c.bus.write32(MC + 0xc0, delete);
            c.bus.write32(MC + 0x78, VIRT);
            c.bus.write32(MC + 0x434, CARD);
            c.bus.write32(CARD, CARD_VT);
            fill_table(c, CARD_VT, seed + 9);
            c.bus.write32(gp_word(-0x848), APP);
            c.bus.write32(gp_word(-0x10c8), FE);
            if entry == APPLY {
                let modes: [u64; 8] = [1, 0, 2, 3, 4, 0x1_0000_0001, u64::MAX, 0x1_0000_0002];
                regs.a[0] = modes[((seed * 3 + seed / 8) % 8) as usize];
                c.bus.write32(FIELDS, HOLDER);
                c.bus.write32(HOLDER, ROOT);
                c.bus.write32(ROOT + 0x1d8, TARGET);
                c.bus.write32(TARGET + 4, TARGET_VT);
                fill_table(c, TARGET_VT, seed + 11);
                let masks = [0u32, 1, 0xffff_ffff, rng.next_u32()];
                c.bus.write32(FIELDS + 0x10, masks[(seed as usize) % 4]);
                c.bus.write32(FIELDS + 0x14, masks[(seed as usize / 4) % 4]);
                c.bus.write32(FIELDS + 0x18, masks[(seed as usize / 2) % 4]);
                c.bus.write32(FIELDS + 0x20, AUDIO_VT);
                fill_table(c, AUDIO_VT, seed + 13);
            }
        }

        pub fn answer(c: &mut Cpu, target: u32, n: u32, seed: u32, answer: u64) -> u64 {
            let entry = c.bus.read32(ENTRY);
            if !ENTRIES.contains(&entry) {
                return answer;
            }
            let variant = c.bus.read32(VARIANT);
            match target {
                GET_MC_MANAGER => wide(MC, seed / 3),
                NEW_NAMED => {
                    [BUF as u64, 0, wide(BUF, seed), 0x1_0000_0000][(seed as usize / 4) % 4]
                }
                GET_INSTANCE => wide(instance(n), seed / 5),
                // The language holder's answer: exactly 1 rebuilds.
                VIRT if entry == APPLY && n == 1 => {
                    [1, 0, 1, 2, 1, 0x1_0000_0001, 1, u64::MAX][seed as usize % 8]
                }
                // `callbackIsLoadPressed`.
                VIRT if entry == NOT_DETECTED && n == 6 && variant >= 2 => {
                    if variant == 2 {
                        [1, 0x1_0000_0000, u64::MAX, 2][(seed as usize / 16) % 4]
                    } else {
                        0
                    }
                }
                _ => answer,
            }
        }
    }

    boundary_test!(
        mem_card_ui_on_save_start_boundary,
        0x001d_5f38,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_save_start_a,
        16
    );
    boundary_test!(
        mem_card_ui_apply_sound_mode_boundary,
        0x001d_64c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_apply_sound_mode_a,
        192
    );
    boundary_test!(
        mem_card_ui_on_save_done_boundary,
        0x001d_66b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_save_done_a,
        64
    );
    boundary_test!(
        mem_card_ui_on_load_done_boundary,
        0x001d_67c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_load_done_a,
        64
    );
    boundary_test!(
        mem_card_ui_confirm_overwrite_boundary,
        0x001d_68e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_confirm_overwrite_a,
        64
    );
    boundary_test!(
        mem_card_state_base_show_create_edit_msg_boundary,
        0x001d_69e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_base_show_create_edit_msg_a,
        64
    );
    boundary_test!(
        mem_card_ui_on_load_failed_boundary,
        0x001d_6ad0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_load_failed_a,
        64
    );
    boundary_test!(
        mem_card_ui_on_save_failed_boundary,
        0x001d_6c28,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_save_failed_a,
        64
    );
    boundary_test!(
        mem_card_ui_on_card_not_detected_boundary,
        0x001d_6d88,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_card_not_detected_a,
        192
    );
    boundary_test!(
        mem_card_ui_on_save_corrupt_boundary,
        0x001d_7010,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_save_corrupt_a,
        96
    );

    // ---------------------------------------------------------------------------------------------
    // Part A2 fixture (the `MemCardUI` callbacks 0x1d7190..0x1d83a8 and the getters 0x1ddd28..).
    //
    // Machine: `gp - 0x10c8` points at a cFEMemCard object (`FE`: vtable, status popup, the state,
    // display and flag words), `gp - 0x848` at SSXApp (`APP`, its text database `DB` at `+0x8c`),
    // `getMCManager` answers the card manager `MGR` (selected device, max devices, file cursor, the
    // card `CARD` at `+0x434`, the state machine's table at `+0x748`). Every table is a `fill_table`
    // (deltas 0, 4, -4, 8 per seed). A per-seed knob word `k` (the seed itself in its low four bits
    // for seeds < 16, which run every call, hashed from 16 on) picks the branch conditions as
    // single bits; the entries below say which bit is which. Callee answers that decide a branch
    // are forced in `answer` (the entry's address is kept at `CTRL`).
    //
    // Branches reached (bits of the knob `k`; seeds 0..15 run every call so they cover every
    // combination of bits 0..3):
    //   ShowCorruptSave/ConfirmFormat/OnFormatDone/OnFormatFailed/OnCardNotDetected2/
    //   OnNotEnoughSpace/OnNotEnoughSpace2 (no free)/OnDeleteFailed/OnNameExists (no buffer)/
    //   OnDifferentCard/OnLoadAborted: the temporary buffer zero or not (bit 0; nonzero values with
    //   noncanonical upper halves or a zero low word), the unwinding at every call index.
    //   ConfirmDelete: files <= 0 (bit 0; 0, -1, a negative wide word) or > 0 (1, 2, 0x1_0000_0000,
    //   0x8000_0000, ...), then state == 4 or not (bit 1), buffer zero or not (bit 2).
    //   TryNextSlot: next < max (bit 0, with the 32-bit wrap at 0x7fffffff and -1), card available
    //   zero or not (bit 1), auto-save on or off (bit 2).
    //   OnNoCards: display status already 1 or not (bit 0), text box found or not (bit 1), buffer
    //   zero or not (bit 2).
    //   ShowFileDisplay: display status already 2 (bit 0), state zero or not (bit 1).
    //   CheckCardsPresent: card busy (bit 0; zero, 1, 0x1_0000_0000, -1, ...), display already in
    //   the target mode (bit 1), text box found (bit 2), buffer zero (bit 3).
    //   OnDeleteDone: auto-load on (bit 0), buffer zero (bit 1), state == 4 (bit 2).
    //   Getters/takers: random fields (every bit pattern).
    // Not reachable on purpose: none known.
    mod ta2 {
        use super::*;

        const MGR: u32 = PART_A2;
        const FE: u32 = PART_A2 + 0x0800;
        const POPUP: u32 = PART_A2 + 0x0b00;
        const CARD: u32 = PART_A2 + 0x0c00;
        const APP: u32 = PART_A2 + 0x0d00;
        const DB: u32 = PART_A2 + 0x0e00;
        const MGR_VT: u32 = PART_A2 + 0x1000;
        const FE_VT: u32 = PART_A2 + 0x1400;
        const POPUP_VT: u32 = PART_A2 + 0x1800;
        const CARD_VT: u32 = PART_A2 + 0x1c00;
        const DB_VT: u32 = PART_A2 + 0x2000;
        /// Pointer values the "allocation" answers hand out (never dereferenced).
        const BUF: u32 = PART_A2 + 0x2400;
        /// The entry the machine was set up for.
        const CTRL: u32 = PART_A2 + 0x2800;

        const CONFIRM_DELETE: u32 = 0x001d_7688;
        const ON_DELETE_DONE: u32 = 0x001d_7ed0;
        const TRY_NEXT_SLOT: u32 = 0x001d_8160;
        const ON_NO_CARDS: u32 = 0x001d_8240;
        const SHOW_FILE_DISPLAY: u32 = 0x001d_8358;
        const CHECK_CARDS_PRESENT: u32 = 0x001d_83a8;

        const ENTRIES: [u32; 27] = [
            0x001d_7190,
            0x001d_72a8,
            0x001d_7318,
            0x001d_7420,
            0x001d_7548,
            CONFIRM_DELETE,
            0x001d_77e8,
            0x001d_7998,
            0x001d_7b18,
            0x001d_7c68,
            0x001d_7d70,
            ON_DELETE_DONE,
            0x001d_8020,
            TRY_NEXT_SLOT,
            ON_NO_CARDS,
            SHOW_FILE_DISPLAY,
            CHECK_CARDS_PRESENT,
            0x001d_dd28,
            0x001d_dd38,
            0x001d_dd48,
            0x001d_dd58,
            0x001d_dd68,
            0x001d_dd78,
            0x001d_dd88,
            0x001d_dd98,
            0x001d_dda8,
            0x001d_ddb8,
        ];

        fn scramble(x: u32) -> u32 {
            let mut h = x.wrapping_mul(0x9e37_79b1) ^ 0x4d43_5549;
            h ^= h >> 15;
            h = h.wrapping_mul(0x85eb_ca6b);
            h ^= h >> 13;
            h = h.wrapping_mul(0xc2b2_ae35);
            h ^ (h >> 16)
        }

        /// The seed's knob word: the seed itself in the low four bits for the seeds that run every
        /// call (< 16), so they cover every combination of the first four conditions; hashed bits
        /// from 16 on, uncorrelated with the unwind index `seed % 12`.
        fn knob(seed: u32) -> u32 {
            let h = scramble(seed);
            if seed < 16 { (h & !0xf) | seed } else { h }
        }

        fn bit(k: u32, n: u32) -> bool {
            (k >> n) & 1 == 1
        }

        fn pick<T: Copy>(k: u32, shift: u32, list: &[T]) -> T {
            list[((k >> shift) & 0xff) as usize % list.len()]
        }

        pub fn setup(
            c: &mut Cpu,
            rng: &mut difftest::Rng,
            seed: u32,
            entry: u32,
            _regs: &mut Regs,
        ) {
            if !ENTRIES.contains(&entry) {
                return;
            }
            let k = knob(seed);
            c.bus.write32(CTRL, entry);
            for (base, bytes) in [
                (MGR, 0x800u32),
                (FE, 0x300),
                (POPUP, 0x100),
                (CARD, 0x100),
                (APP, 0x100),
                (DB, 0x100),
            ] {
                fill_random(c, rng, base, bytes);
            }
            fill_table(c, MGR_VT, seed);
            fill_table(c, FE_VT, seed + 1);
            fill_table(c, POPUP_VT, seed + 2);
            fill_table(c, CARD_VT, seed + 3);
            fill_table(c, DB_VT, seed + 4);
            c.bus.write32(gp_word(pa2::FE_INSTANCE), FE);
            c.bus.write32(gp_word(pa2::APP_INSTANCE), APP);
            c.bus.write32(FE + VTABLE, FE_VT);
            c.bus.write32(FE + SCREEN, SCREEN_OBJ);
            c.bus.write32(FE + pa2::STATUS_POPUP, POPUP);
            c.bus.write32(POPUP + VTABLE, POPUP_VT);
            c.bus.write32(MGR + pa2::MC_STATE_MACHINE, MGR_VT);
            c.bus.write32(MGR + pa2::MC_CARD, CARD);
            c.bus.write32(CARD, CARD_VT);
            c.bus.write32(APP + pa2::APP_LOCALE, DB);
            c.bus.write32(DB + pa2::LOCALE_TABLE, DB_VT);
            match entry {
                CONFIRM_DELETE => {
                    let state = if bit(k, 1) {
                        4
                    } else {
                        pick(k, 20, &[0u32, 1, 6, 0xffff_ffff, 5, 0x8000_0000])
                    };
                    c.bus.write32(FE + pa2::STATE, state);
                }
                TRY_NEXT_SLOT => {
                    // (selected device, max devices): next = selected + 1 (32-bit wrap) < max.
                    let (selected, max) = if bit(k, 0) {
                        pick(
                            k,
                            20,
                            &[
                                (0u32, 2u32),
                                (3, 9),
                                (0xffff_ffff, 1),
                                (0x7fff_ffff, 5),
                                (2, 4),
                            ],
                        )
                    } else {
                        pick(
                            k,
                            20,
                            &[
                                (5u32, 1u32),
                                (0, 0),
                                (0, 1),
                                (2, 0x8000_0000),
                                (0x7fff_fffe, 0x7fff_ffff),
                                (0xffff_fffe, 0xffff_fffe),
                                (0xffff_ffff, 0),
                            ],
                        )
                    };
                    c.bus.write32(MGR + pa2::SELECTED_DEVICE, selected);
                    c.bus.write32(MGR + pa2::MAX_DEVICES, max);
                    let auto_save = if bit(k, 2) {
                        pick(k, 24, &[1u32, 3, 0x8000_0000, 0xffff_ffff, 5])
                    } else {
                        0
                    };
                    c.bus.write32(FE + pa2::AUTO_SAVE_ON, auto_save);
                }
                ON_NO_CARDS => {
                    let status = if bit(k, 0) {
                        1
                    } else {
                        pick(k, 20, &[0u32, 2, 3, 0x8000_0000, 0xffff_ffff])
                    };
                    c.bus.write32(FE + pa2::SCREEN_STATUS, status);
                }
                SHOW_FILE_DISPLAY => {
                    let status = if bit(k, 0) {
                        2
                    } else {
                        pick(k, 20, &[0u32, 1, 3, 0x8000_0000, 0xffff_ffff])
                    };
                    let state = if bit(k, 1) {
                        0
                    } else {
                        pick(k, 24, &[1u32, 4, 6, 0xffff_ffff, 0x8000_0000])
                    };
                    c.bus.write32(FE + pa2::SCREEN_STATUS, status);
                    c.bus.write32(FE + pa2::STATE, state);
                }
                CHECK_CARDS_PRESENT => {
                    // The card is busy (bit 0): the display goes to 3; else to 1.
                    let status = match (bit(k, 0), bit(k, 1)) {
                        (true, true) => 3,
                        (false, true) => 1,
                        (true, false) => pick(k, 20, &[0u32, 1, 2, 0x8000_0000, 0xffff_ffff]),
                        (false, false) => pick(k, 20, &[0u32, 2, 3, 0x8000_0000, 0xffff_ffff]),
                    };
                    c.bus.write32(FE + pa2::SCREEN_STATUS, status);
                }
                ON_DELETE_DONE => {
                    let auto_load = if bit(k, 0) {
                        pick(k, 20, &[1u32, 5, 0x8000_0000, 0xffff_ffff, 2])
                    } else {
                        0
                    };
                    let state = if bit(k, 2) {
                        4
                    } else {
                        pick(k, 24, &[0u32, 1, 6, 0xffff_ffff, 5])
                    };
                    c.bus.write32(FE + pa2::AUTO_LOAD_ON, auto_load);
                    c.bus.write32(FE + pa2::STATE, state);
                }
                _ => {}
            }
        }

        pub fn answer(c: &mut Cpu, target: u32, n: u32, seed: u32, answer: u64) -> u64 {
            let entry = c.bus.read32(CTRL);
            if !ENTRIES.contains(&entry) {
                return answer;
            }
            let k = knob(seed);
            if target == pa2::GET_MC_MANAGER {
                // The card manager.
                wide(MGR, seed)
            } else if target == pa2::OPERATOR_NEW_TAG {
                // The temporary text buffer: zero or one of several nonzero words.
                let zero_bit = match entry {
                    CONFIRM_DELETE | ON_NO_CARDS => 2,
                    CHECK_CARDS_PRESENT => 3,
                    ON_DELETE_DONE => 1,
                    _ => 0,
                };
                if bit(k, zero_bit) {
                    0
                } else {
                    match (k >> 20) % 5 {
                        0 => wide(BUF, seed),
                        1 => 0x1_0000_0000,
                        2 => wide(BUF + 0x40, seed + 1),
                        3 => 1,
                        _ => BUF as u64,
                    }
                }
            } else if target == FIND_OBJECT {
                // The screen's text box: none, or a widget (wide pointers included).
                let zero_bit = if entry == ON_NO_CARDS { 1 } else { 2 };
                if bit(k, zero_bit) {
                    0
                } else {
                    wide(widget(k >> 12), k >> 14)
                }
            } else if target == VIRT {
                // The card's virtual queries that decide a branch.
                match (entry, n) {
                    (CONFIRM_DELETE, 1) => {
                        if bit(k, 0) {
                            pick(
                                k,
                                8,
                                &[
                                    0u64,
                                    u64::MAX,
                                    0xffff_ffff_8000_0000,
                                    0,
                                    0x8000_0000_0000_0000,
                                    0xffff_ffff_ffff_fff0,
                                ],
                            )
                        } else {
                            pick(
                                k,
                                8,
                                &[
                                    1u64,
                                    2,
                                    0x1_0000_0000,
                                    0x8000_0000,
                                    0xffff_ffff,
                                    0x7fff_ffff,
                                    0x1_0000_0001,
                                ],
                            )
                        }
                    }
                    (TRY_NEXT_SLOT, 2) => {
                        if bit(k, 1) {
                            0
                        } else {
                            pick(
                                k,
                                8,
                                &[1u64, 0x1_0000_0000, u64::MAX, 2, 0x8000_0000, 0xffff_ffff],
                            )
                        }
                    }
                    (CHECK_CARDS_PRESENT, 2) => {
                        if bit(k, 0) {
                            pick(
                                k,
                                8,
                                &[1u64, 0x1_0000_0000, u64::MAX, 2, 0x8000_0000, 0xffff_ffff],
                            )
                        } else {
                            0
                        }
                    }
                    _ => answer,
                }
            } else {
                answer
            }
        }
    }

    // One test per candidate. 64 seeds for the straight-line callbacks (seeds >= 16 unwind at
    // every call index five times over), 128..192 for the branchy ones, 16 for the getters.
    boundary_test!(
        mem_card_ui_show_corrupt_save_boundary,
        0x001d_7190,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_show_corrupt_save_a,
        64
    );
    boundary_test!(
        mem_card_ui_on_load_aborted_boundary,
        0x001d_72a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_load_aborted_a,
        48
    );
    boundary_test!(
        mem_card_ui_confirm_format_boundary,
        0x001d_7318,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_confirm_format_a,
        64
    );
    boundary_test!(
        mem_card_ui_on_format_done_boundary,
        0x001d_7420,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_format_done_a,
        64
    );
    boundary_test!(
        mem_card_ui_on_format_failed_boundary,
        0x001d_7548,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_format_failed_a,
        64
    );
    boundary_test!(
        mem_card_ui_confirm_delete_boundary,
        0x001d_7688,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_confirm_delete_a,
        128
    );
    boundary_test!(
        mem_card_ui_on_card_not_detected2_boundary,
        0x001d_77e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_card_not_detected2_a,
        96
    );
    boundary_test!(
        mem_card_ui_on_not_enough_space_boundary,
        0x001d_7998,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_not_enough_space_a,
        96
    );
    boundary_test!(
        mem_card_ui_on_not_enough_space2_boundary,
        0x001d_7b18,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_not_enough_space2_a,
        96
    );
    boundary_test!(
        mem_card_ui_on_name_exists_boundary,
        0x001d_7c68,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_name_exists_a,
        64
    );
    boundary_test!(
        mem_card_ui_on_different_card_boundary,
        0x001d_7d70,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_different_card_a,
        96
    );
    boundary_test!(
        mem_card_ui_on_delete_done_boundary,
        0x001d_7ed0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_delete_done_a,
        128
    );
    boundary_test!(
        mem_card_ui_on_delete_failed_boundary,
        0x001d_8020,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_delete_failed_a,
        96
    );
    boundary_test!(
        mem_card_ui_try_next_slot_boundary,
        0x001d_8160,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_try_next_slot_a,
        128
    );
    boundary_test!(
        mem_card_ui_on_no_cards_boundary,
        0x001d_8240,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_on_no_cards_a,
        128
    );
    boundary_test!(
        mem_card_ui_show_file_display_boundary,
        0x001d_8358,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_show_file_display_a,
        48
    );
    boundary_test!(
        mem_card_ui_check_cards_present_boundary,
        0x001d_83a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_check_cards_present_a,
        192
    );
    boundary_test!(
        mem_card_ui_get_field_1dc_boundary,
        0x001d_dd28,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_get_field_1dc_a,
        16
    );
    boundary_test!(
        mem_card_ui_get_field_1f4_boundary,
        0x001d_dd38,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_get_field_1f4_a,
        16
    );
    boundary_test!(
        mem_card_ui_get_field_1e0_boundary,
        0x001d_dd48,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_get_field_1e0_a,
        16
    );
    boundary_test!(
        mem_card_ui_take_flag_1e4_boundary,
        0x001d_dd58,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_take_flag_1e4_a,
        16
    );
    boundary_test!(
        mem_card_ui_get_field_1f0_boundary,
        0x001d_dd68,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_get_field_1f0_a,
        16
    );
    boundary_test!(
        mem_card_ui_get_field_1a8_boundary,
        0x001d_dd78,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_get_field_1a8_a,
        16
    );
    boundary_test!(
        mem_card_ui_take_flag_1f8_boundary,
        0x001d_dd88,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_take_flag_1f8_a,
        16
    );
    boundary_test!(
        mem_card_ui_take_flag_1fc_boundary,
        0x001d_dd98,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_take_flag_1fc_a,
        16
    );
    boundary_test!(
        mem_card_ui_get_field_1e8_boundary,
        0x001d_dda8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_get_field_1e8_a,
        16
    );
    boundary_test!(
        mem_card_ui_take_flag_1ec_boundary,
        0x001d_ddb8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_ui_take_flag_1ec_a,
        16
    );

    // ---- part B: MemCardStateBase -----------------------------------------------------------------
    //
    // The fixture (all in `PART_B`, plus the gp words): the memory-card front-end object (`gp - 0x10c8`;
    // on every fourth seed it is the state object itself, as in the game), the application object
    // (`gp - 0x848`: overlay flag at `+0x84`, text database at `+0x8c` whose vtable pointer sits at `+4`),
    // the card manager (`MCManager_Get` answers it, with a noncanonical upper half on some seeds) with
    // its card object (vtable pointer at word 0) and the manager's state-machine table (`+0x748`), and
    // filled vtables for all of them (every slot lands on `VIRT`). The answers of the callees are
    // scripted per entry from the seed and the call index (`answer`): the table answers of the harness
    // for everything else. `answer` only acts when the marker word written by `setup` is present, so the
    // other parts' tests keep the harness answers.
    //
    // Branches reached per candidate (seeds in the `boundary_test!` lines; seeds 16 and up also unwind a
    // callee at call index `seed % 12`):
    //  * ShowMessage: status message vs other (the popup-open flag), no popup (alloc, ctor with `t2` on
    //    the stack, push) vs a popup (re-show slot), message 1 vs not (the confirm slot).
    //  * v46: state 4 (set to 1) and other states (0, 1, 5, -1), the front-end object aliasing the state.
    //  * OnChildEvent: all 24 messages x the three options (seeds 0..84 with the pause flag set, 84..168
    //    with it clear, zero, 2 and -1), the out-of-range messages (0, 0x19, -1, 0x80000001), the
    //    dismiss key with and without a pending reply and with the status message up or not, other
    //    keys, and keys with a noncanonical upper half (`0x1_0000_0010` is option 0 by the 64-bit
    //    compare). The save-title and has-save flags vary (message 7 and 16).
    //  * HandleInput: busy (1) vs not (0, 2, -1), confirm answer zero/nonzero (also a nonzero word with a
    //    zero low half), back answer zero/nonzero, screen null or not, thread lookup 0xffff or another
    //    value (also with the low half 0xffff and a nonzero upper half).
    //  * Update: popup/busy flags of the base update, the overlay flag, first update or not, all states
    //    0..=7 and -1, the check mode 0/1/2 with idle and card-busy answers, the status hint kinds (the
    //    13 kinds and others), the pause flags, the popup-open flag (also set by a callee), the status
    //    text buffer null or not, the popup present or not, the selection sync (panel found or not).
    //  * SyncMenuSelection: panel found or not, owner field null / flag bit set / clear, selection
    //    answers 0xff, other, 0x1_0000_00ff (low byte 0xff but not equal), 0, -1; widget byte 0xff.
    //  * SetUseSaveTitle: flag 0 (title cleared), flags 1, 5, 0x1_0000_0000 (nonzero whole, zero low word),
    //    -1, 0x80000000.
    //  * SetMode: modes 1, 2, 3, 0, 4, -1, 5 and 64-bit values whose low word is 1 or 2; panels found or
    //    not; thread 0xffff or another value (low half masked); the text box found or not; the text
    //    buffer null or not.
    //  * PlayWidgetAnim: widget found or not, animation found or not (also a wide answer).
    //  * IsCardReady / StepSlotDir / TransitionOut / the other leaves: every early exit and the success.
    //    Not reproduced on purpose: the register garbage the old body leaves in a1..a3/t-lanes at calls
    //    whose callee takes fewer arguments (stale values of earlier callees), cycle charges, the frames.
    mod tb {
        use super::*;

        const FE_OBJ: u32 = PART_B;
        const APP_OBJ: u32 = PART_B + 0x300;
        const MGR_OBJ: u32 = PART_B + 0x400;
        const CARD_OBJ: u32 = PART_B + 0xc00;
        const TEXT_DB: u32 = PART_B + 0xd00;
        const CARD_VT: u32 = PART_B + 0x1000;
        const MACHINE_VT: u32 = PART_B + 0x1400;
        const TEXT_VT: u32 = PART_B + 0x1800;
        const BUF: u32 = PART_B + 0x1c00;
        /// Objects the menu panel's owner field points at: flags word at `+0x14` with bit 5 set / clear.
        const OWNER_SET: u32 = PART_B + 0x1d00;
        const OWNER_CLEAR: u32 = PART_B + 0x1d40;
        /// Control words: the marker, the entry under test and the front-end object in use.
        const CONTROL: u32 = PART_B + 0x1ff0;
        const CONTROL_ENTRY: u32 = PART_B + 0x1ff4;
        const CONTROL_FE: u32 = PART_B + 0x1ff8;
        const MARKER: u32 = 0xb0b0_0b0b;

        const MCMANAGER_GET: u32 = 0x0022_7f80;
        const OPERATOR_NEW: u32 = 0x0031_7e30;
        const IS_IDLE: u32 = 0x0023_c898;
        const LOOKUP_VALUE: u32 = 0x0039_c778;
        const MENU_SELECTION: u32 = 0x0039_b7b0;
        const FIND_ANIM: u32 = 0x0039_7140;
        const POPUP_CTOR: u32 = 0x001d_99c8;

        const ENTRIES: [u32; 35] = [
            0x001d_8530,
            0x001d_8670,
            0x001d_86a0,
            0x001d_86b0,
            0x001d_8700,
            0x001d_8be0,
            0x001d_8c38,
            0x001d_8c50,
            0x001d_8d68,
            0x001d_8de0,
            0x001d_9258,
            0x001d_9308,
            0x001d_9368,
            0x001d_93a8,
            0x001d_93b0,
            0x001d_93c0,
            0x001d_93c8,
            0x001d_93d0,
            0x001d_93d8,
            0x001d_93e8,
            0x001d_9470,
            0x001d_97e0,
            0x001d_9818,
            0x001d_9878,
            0x001d_9880,
            0x001d_9948,
            0x001d_ddd8,
            0x001d_dde0,
            0x001d_dde8,
            0x001d_ddf0,
            0x001d_ddf8,
            0x001d_de00,
            0x001d_de08,
            0x001d_de10,
            0x001d_de18,
        ];

        fn pick<T: Copy>(list: &[T], index: u32) -> T {
            list[index as usize % list.len()]
        }

        pub fn setup(c: &mut Cpu, rng: &mut difftest::Rng, seed: u32, entry: u32, regs: &mut Regs) {
            if !ENTRIES.contains(&entry) {
                return;
            }
            // The front-end object is the state object itself on every fourth seed.
            let fe = if seed % 4 == 3 { THIS } else { FE_OBJ };
            c.bus.write32(CONTROL, MARKER);
            c.bus.write32(CONTROL_ENTRY, entry);
            c.bus.write32(CONTROL_FE, fe);
            fill_random(c, rng, FE_OBJ, 0x300);
            fill_random(c, rng, APP_OBJ, 0x100);
            fill_random(c, rng, MGR_OBJ, 0x800);
            fill_random(c, rng, CARD_OBJ, 0x40);
            fill_random(c, rng, TEXT_DB, 0x40);
            fill_table(c, CARD_VT, seed + 7);
            fill_table(c, MACHINE_VT, seed + 8);
            fill_table(c, TEXT_VT, seed + 9);
            c.bus.write32(CARD_OBJ, CARD_VT);
            c.bus.write32(TEXT_DB + 4, TEXT_VT);
            c.bus.write32(APP_OBJ + 0x8c, TEXT_DB);
            c.bus.write32(APP_OBJ + 0x84, pick(&[0u32, 1], seed / 3));
            c.bus.write32(MGR_OBJ + 0x434, CARD_OBJ);
            c.bus.write32(MGR_OBJ + 0x748, MACHINE_VT);
            c.bus.write32(gp_word(-0x10c8), fe);
            c.bus.write32(gp_word(-0x848), APP_OBJ);
            c.bus.write32(OWNER_SET + 0x14, rng.next_u32() | 0x20);
            c.bus.write32(OWNER_CLEAR + 0x14, rng.next_u32() & !0x20);
            match entry {
                // ShowMessage: the front-end message, a popup present or not.
                0x001d_8530 => {
                    let message = pick(&[0x16u32, 1, 2, 1, 0x16, 3, 0x17, 1], seed);
                    c.bus.write32(fe + 0x19c, message);
                    let present = (seed / 8) % 2 == 1;
                    c.bus
                        .write32(THIS + 0x218, if present { widget(seed) } else { 0 });
                    c.bus.write32(THIS + 0x210, rng.next_u32());
                }
                // v46: the front-end object's state.
                0x001d_8670 => {
                    let state = pick(&[4u32, 1, 0, 4, 5, 0xffff_ffff, 4], seed);
                    c.bus.write32(fe + 0x1c0, state);
                }
                0x001d_93d8 => {
                    let state = pick(&[6u32, 0, 5, 7, 0xffff_fffa, 6, 1], seed);
                    c.bus.write32(THIS + 0x1c0, state);
                }
                // OnChildEvent: message x option, the pause flag, the dismiss key and the rest.
                0x001d_8700 => {
                    let mut messages = [0u32; 28];
                    for (index, slot) in messages.iter_mut().take(24).enumerate() {
                        *slot = index as u32 + 1;
                    }
                    messages[24] = 0;
                    messages[25] = 0x19;
                    messages[26] = 0xffff_ffff;
                    messages[27] = 0x8000_0001;
                    let (key, message, load) = if seed < 168 {
                        let round = seed / 84;
                        let k = seed % 84;
                        (
                            pick(&[0xfu64, 0x10, 0x11], k),
                            pick(&messages, k / 3),
                            if round == 0 {
                                1
                            } else {
                                pick(&[0u32, 2, 0xffff_ffff], k / 3)
                            },
                        )
                    } else {
                        let j = seed - 168;
                        let key = pick(
                            &[
                                0x16u64,
                                0x16,
                                0x1_0000_0010,
                                0x1_0000_0011,
                                0x1_0000_000f,
                                0x12,
                                0xe,
                                0,
                                0x1_0000_0016,
                                u64::MAX,
                                0x16,
                                0x10,
                            ],
                            j,
                        );
                        let message = if (j / 4) % 2 == 0 {
                            0x16
                        } else {
                            pick(&messages, j * 5 + 3)
                        };
                        (key, message, pick(&[1u32, 0], j / 12))
                    };
                    c.bus.write32(THIS + 0x19c, message);
                    c.bus.write32(THIS + 0x204, load);
                    c.bus
                        .write32(THIS + 0x1f4, pick(&[0u32, 1, 3, 0], seed / 5));
                    c.bus.write32(THIS + 0x1dc, pick(&[0u32, 1, 9], seed / 7));
                    c.bus
                        .write32(fe + 0x1a0, pick(&[0u32, 7, 0, 0xffff_ffff], seed / 3));
                    regs.a[2] = key;
                }
                // HandleInput: the busy flag, the screen and the input object.
                0x001d_8c50 => {
                    let busy = pick(&[1u32, 0, 0, 0, 0, 0, 2, 0xffff_ffff], seed);
                    c.bus.write32(THIS + 0x1a8, busy);
                    let screen = pick(&[SCREEN_OBJ, 0, SCREEN_OBJ, SCREEN_OBJ], seed / 16);
                    c.bus.write32(THIS + 0x40, screen);
                    regs.a[1] = wide(widget(seed / 2), seed);
                }
                // Update: flags and states.
                0x001d_8de0 => {
                    let popup = if seed % 4 == 0 { 0 } else { widget(seed) };
                    c.bus.write32(THIS + 0x218, popup);
                    c.bus
                        .write32(THIS + 0x1a4, pick(&[0u32, 1, 0, 0, 0], seed / 4));
                    c.bus
                        .write32(THIS + 0x1d8, pick(&[1u32, 0, 1, 1], seed / 5));
                    c.bus.write32(
                        THIS + 0x1c0,
                        pick(&[6u32, 0, 1, 2, 3, 4, 5, 7, 0xffff_ffff, 6, 6, 3], seed / 2),
                    );
                    c.bus
                        .write32(THIS + 0x1b0, pick(&[0u32, 1, 0, 1, 2], seed / 7));
                    c.bus.write32(THIS + 0x1c4, rng.next_u32());
                    let open = if popup == 0 {
                        0
                    } else {
                        pick(&[0u32, 1, 0, 0, 0xffff_ffff], seed / 9)
                    };
                    c.bus.write32(fe + 0x210, open);
                    c.bus.write32(fe + 0x208, pick(&[0u32, 0, 1], seed / 11));
                    c.bus.write32(fe + 0x204, pick(&[0u32, 0, 0, 2], seed / 13));
                    c.bus.write32(
                        MGR_OBJ + 0x130,
                        pick(
                            &[
                                0x28u32,
                                0xb,
                                0xf,
                                0x10,
                                0x11,
                                0x12,
                                0x1f,
                                0x21,
                                0x20,
                                0x22,
                                0x2c,
                                0x19,
                                0x1a,
                                0,
                                5,
                                0x29,
                                0xffff_ffff,
                            ],
                            seed / 6,
                        ),
                    );
                }
                // SyncMenuSelection: widget bytes and owners.
                0x001d_9258 => {
                    for k in 0..16u32 {
                        c.bus.write8(
                            widget(k) + 0x95,
                            pick(&[0xffu8, 0, 3, 0xff, 0x80, 7], seed + k),
                        );
                        c.bus.write32(
                            widget(k) + 0xa0,
                            pick(&[0u32, OWNER_SET, OWNER_CLEAR, OWNER_SET], seed / 3 + k),
                        );
                    }
                }
                0x001d_9308 => {
                    regs.a[1] = pick(&[0u64, 1, 5, 0x1_0000_0000, u64::MAX, 0, 0x8000_0000], seed);
                }
                0x001d_9368 => {
                    let mode = pick(&[1u32, 0, 2, 1, 0xffff_ffff, 7], seed);
                    c.bus.write32(THIS + 0x214, mode);
                }
                0x001d_93e8 => {
                    let names = [0x0046_78b0u32, 0x004a_1600, 0x004a_1608, 0x004a_2030];
                    regs.a[1] = wide(pick(&names, seed), seed);
                    regs.a[2] = wide(pick(&names, seed / 2 + 1), seed / 2);
                }
                // SetMode: the mode (also with a nonzero upper half) and the screen.
                0x001d_9470 => {
                    regs.a[1] = pick(
                        &[
                            1u64,
                            2,
                            3,
                            0,
                            4,
                            u64::MAX,
                            0x1_0000_0001,
                            0x1_0000_0002,
                            1,
                            2,
                            3,
                            0xffff_ffff,
                            5,
                            1,
                            2,
                            3,
                        ],
                        seed,
                    );
                }
                0x001d_97e0 => {
                    regs.a[1] = wide(MGR_OBJ, seed);
                    c.bus.write32(
                        MGR_OBJ + 0x424,
                        pick(
                            &[0u32, 1, 3, 5, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 2, 8],
                            seed,
                        ),
                    );
                    regs.a[2] = pick(
                        &[
                            0u64,
                            1,
                            2,
                            4,
                            u64::MAX,
                            0x1_0000_0000,
                            0x7fff_ffff,
                            0xffff_ffff,
                            0x1_ffff_ffff,
                            6,
                            3,
                        ],
                        seed / 3,
                    );
                    regs.a[3] = pick(&[0u64, 1, u64::MAX, 0x1_0000_0000, 0, 2], seed / 7);
                }
                // IsCardReady: one failing condition per seed (`seed % 8`), or none.
                0x001d_9880 => {
                    let fail = seed % 8;
                    let state = if fail == 1 {
                        0
                    } else if fail == 2 {
                        6
                    } else {
                        pick(&[1u32, 2, 3, 5, 9, 0xffff_ffff], seed / 8)
                    };
                    c.bus.write32(THIS + 0x1c0, state);
                    c.bus.write32(
                        MGR_OBJ + 0x340,
                        if fail == 3 {
                            0
                        } else {
                            pick(&[1u32, 5, 0x8000_0000], seed)
                        },
                    );
                    c.bus.write32(
                        MGR_OBJ + 0xe0,
                        if fail == 4 {
                            pick(&[1u32, 0xffff_ffff], seed)
                        } else {
                            0
                        },
                    );
                    let kind = if fail == 6 {
                        6
                    } else if fail == 7 {
                        1
                    } else {
                        pick(&[0u32, 2, 0x28, 5, 0xffff_fff9, 7], seed / 5)
                    };
                    c.bus.write32(MGR_OBJ + 0x130, kind);
                }
                // AllocReadBuffer: the allocated flag, the old pointer and the size.
                0x001d_9948 => {
                    c.bus
                        .write32(THIS + 0x228, pick(&[1u32, 0, 2, 1, 0xffff_ffff, 1], seed));
                    c.bus.write32(
                        THIS + 0x1d4,
                        pick(&[0u32, BUF, 0x1000_0010, 0, BUF + 0x40], seed / 3),
                    );
                    regs.a[1] = pick(
                        &[0x100u64, 0, 0x7fff_ffff, 0x1_0000_0040, u64::MAX, 0x640],
                        seed / 2,
                    );
                }
                _ => {}
            }
        }

        /// The scripted answers of the callees for the entries of this part.
        pub fn answer(c: &mut Cpu, target: u32, n: u32, seed: u32, answer: u64) -> u64 {
            if c.bus.read32(CONTROL) != MARKER {
                return answer;
            }
            let entry = c.bus.read32(CONTROL_ENTRY);
            if target == MCMANAGER_GET {
                return wide(MGR_OBJ, seed / 5 + n);
            }
            if target == FIND_OBJECT {
                return if seed.wrapping_mul(7).wrapping_add(n * 5) % 3 == 0 {
                    0
                } else {
                    wide(widget(seed.wrapping_add(n)), seed / 3 + n)
                };
            }
            if target == OPERATOR_NEW {
                return pick(
                    &[0u64, BUF as u64, wide(BUF, seed), BUF as u64],
                    seed / 3 + n,
                );
            }
            match (entry, target) {
                // The popup constructor answers a widget (the state keeps it as its popup).
                (0x001d_8530, POPUP_CTOR) => wide(widget(seed + 3 * n), seed / 3),
                (0x001d_8c50, VIRT) => {
                    if n == 0 {
                        pick(&[0u64, 5, 0, 0x1_0000_0000, 1, 0], seed / 3)
                    } else {
                        pick(&[0u64, 1, 1, 0x1_0000_0000, 0, 2], seed / 5)
                    }
                }
                (0x001d_8c50, LOOKUP_VALUE) => {
                    pick(&[0xffffu64, 3, 0xffff, 0x1_0000_ffff, 7], seed / 5 + n)
                }
                (0x001d_8de0, IS_IDLE) => pick(&[0u64, 1, 7, 0x1_0000_0000], seed / 3 + n),
                (0x001d_8de0, VIRT) => {
                    // A callee that raises the popup-open flag (only with a popup present).
                    if (seed / 2 + n) % 5 == 0 && c.bus.read32(THIS + 0x218) != 0 {
                        let fe = c.bus.read32(CONTROL_FE);
                        c.bus.write32(fe + 0x210, 1);
                    }
                    answer
                }
                (0x001d_9258, MENU_SELECTION) => pick(
                    &[0xffu64, 3, 0x1_0000_00ff, 0, u64::MAX, 0xff, 0x80],
                    seed / 3 + n,
                ),
                (0x001d_93e8, FIND_ANIM) => {
                    pick(&[0u64, 7, 0, 0x1_0000_0001, u64::MAX], seed / 2 + n)
                }
                (0x001d_9470, LOOKUP_VALUE) => pick(
                    &[0xffffu64, 3, 0x1_0007_0003, 0xffff, 0x1_0000_ffff],
                    seed / 4 + n,
                ),
                (0x001d_9880, VIRT) => {
                    let fail = seed % 8;
                    if n == 1 {
                        if fail == 5 {
                            pick(&[5u64, 0x1_0000_0000], seed)
                        } else {
                            0
                        }
                    } else {
                        pick(&[1u64, 0, 0x1_0000_0000, 5], seed / 8)
                    }
                }
                _ => answer,
            }
        }
    }

    boundary_test!(
        mem_card_state_show_message_boundary,
        0x001d_8530,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_show_message_a,
        64
    );
    boundary_test!(
        mem_card_state_v46_boundary,
        0x001d_8670,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_v46_a,
        32
    );
    boundary_test!(
        mem_card_state_finish_boundary,
        0x001d_86a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_finish_a,
        16
    );
    boundary_test!(
        mem_card_state_v45_boundary,
        0x001d_86b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_v45_a,
        32
    );
    boundary_test!(
        mem_card_state_on_child_event_boundary,
        0x001d_8700,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_on_child_event_a,
        288
    );
    boundary_test!(
        mem_card_state_reset_state_boundary,
        0x001d_8be0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_reset_state_a,
        32
    );
    boundary_test!(
        mem_card_state_reset_after_save_boundary,
        0x001d_8c38,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_reset_after_save_a,
        16
    );
    boundary_test!(
        mem_card_state_handle_input_boundary,
        0x001d_8c50,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_handle_input_a,
        96
    );
    boundary_test!(
        mem_card_state_show_status_boundary,
        0x001d_8d68,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_show_status_a,
        32
    );
    boundary_test!(
        mem_card_state_update_boundary,
        0x001d_8de0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_update_a,
        256
    );
    boundary_test!(
        mem_card_state_sync_menu_selection_boundary,
        0x001d_9258,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_sync_menu_selection_a,
        96
    );
    boundary_test!(
        mem_card_state_set_use_save_title_boundary,
        0x001d_9308,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_set_use_save_title_a,
        48
    );
    boundary_test!(
        mem_card_state_set_mode_menu_boundary,
        0x001d_9368,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_set_mode_menu_a,
        32
    );
    boundary_test!(
        mem_card_state_v27_boundary,
        0x001d_93a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_v27_a,
        16
    );
    boundary_test!(
        mem_card_state_restart_boundary,
        0x001d_93b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_restart_a,
        16
    );
    boundary_test!(
        mem_card_state_v28_boundary,
        0x001d_93c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_v28_a,
        16
    );
    boundary_test!(
        mem_card_state_v30_boundary,
        0x001d_93c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_v30_a,
        16
    );
    boundary_test!(
        mem_card_state_v29_boundary,
        0x001d_93d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_v29_a,
        16
    );
    boundary_test!(
        mem_card_state_transition_out_boundary,
        0x001d_93d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_transition_out_a,
        24
    );
    boundary_test!(
        mem_card_state_play_widget_anim_boundary,
        0x001d_93e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_play_widget_anim_a,
        64
    );
    boundary_test!(
        mem_card_state_set_mode_boundary,
        0x001d_9470,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_set_mode_a,
        192
    );
    boundary_test!(
        mem_card_state_step_slot_dir_boundary,
        0x001d_97e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_step_slot_dir_a,
        128
    );
    boundary_test!(
        mem_card_state_on_activate_boundary,
        0x001d_9818,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_on_activate_a,
        32
    );
    boundary_test!(
        mem_card_state_on_deactivate_boundary,
        0x001d_9878,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_on_deactivate_a,
        16
    );
    boundary_test!(
        mem_card_state_is_card_ready_boundary,
        0x001d_9880,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_is_card_ready_a,
        96
    );
    boundary_test!(
        mem_card_state_alloc_read_buffer_boundary,
        0x001d_9948,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_alloc_read_buffer_a,
        48
    );
    boundary_test!(
        mem_card_state_init_boundary,
        0x001d_ddd8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_init_a,
        16
    );
    boundary_test!(
        mem_card_state_v13_boundary,
        0x001d_dde0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_v13_a,
        16
    );
    boundary_test!(
        mem_card_state_on_widget_action_boundary,
        0x001d_dde8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_on_widget_action_a,
        16
    );
    boundary_test!(
        mem_card_state_v26_boundary,
        0x001d_ddf0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_v26_a,
        16
    );
    boundary_test!(
        mem_card_state_v33_boundary,
        0x001d_ddf8,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_v33_a,
        16
    );
    boundary_test!(
        mem_card_state_v37_boundary,
        0x001d_de00,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_v37_a,
        16
    );
    boundary_test!(
        mem_card_state_v38_boundary,
        0x001d_de08,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_v38_a,
        16
    );
    boundary_test!(
        mem_card_state_v39_boundary,
        0x001d_de10,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_v39_a,
        16
    );
    boundary_test!(
        mem_card_state_ctor_3_boundary,
        0x001d_de18,
        ssx3_game_base::difftest::fakes::deleted_body,
        mem_card_state_ctor_3_a,
        16
    );

    // -----------------------------------------------------------------------------------------
    // Part C: the options device-select state, FEScreenSelectProfile, cFEPopupConfirm, the reward
    // gallery videos state and MCManager_SetMode.
    //
    // Fixture (all inside PART_C): the world manager `WORLD_GET` answers (the slot, argument,
    // query-object and mode-table words, the query object with its table at +0, the mode table
    // whose slot 8 is the call the close and confirm events make), the application
    // (`gp - 0x848`) with the text manager (+0x8c) and its table (+4), the backend records source
    // (`+0x24` -> records), eight gallery item records with their name strings, and the popup
    // text. Every table is a `fill_table` table (targets = VIRT, deltas 0/4/-4/8).
    //
    // Branches reached (the state fields are drawn from the seed or the fixture rng):
    //  * DeviceSelect ctor: handler word zero (the world's close word cleared), non-zero (also the
    //    whole-register cases 0x1_0000_0000 and -1). ctor_2, dtor, SelectProfile ctor: straight
    //    line (the inherited a1..a3 are random).
    //  * Init: the screen creation answering 0 (return 0), a pointer, a wide pointer and
    //    0x1_0000_0000; mode 1, mode 0/2/5 with and without the handler word (every text and
    //    widget block); the slot loop with and without the "hide the slots from the second on"
    //    block (mode 1 vs the others); the `sprintf` scratch name hashes answer by call index.
    //  * OnWidgetNotify: events 8 (handler word clear/set, the first query accepting or not),
    //    6, 9 and the "other" answers (0, 5, 7, 10, wide 0x1_0000_0008/6/9, -1).
    //  * OnWidgetAction: eight scenarios (seed % 8): select happy path through the "mode 2 with
    //    handler" special branch, mode 1, the other modes (query accepting or not), select early
    //    exits (no widget, busy, kind != 3, nothing shown); close (busy 1, phase 6, phases 0/1/2
    //    with the mode-table call, other phases); confirm happy path, its early exits (busy 1,
    //    phase 6, no handler, query rejecting, phase != 1, second query rejecting); events below
    //    7 (answer 5), above 7 (answer 7), wide events.
    //  * v37 / v38 / v39: the selection already current (v37 returns the word), differing,
    //    handler word clear/set; values 0, 1, 2, wide and -1 (whole-register compare and xor).
    //  * v33: `+0x1ac` set (store only) and clear; selector 0/1/2 by the mode, `+0x1e4`, `+0x1b4`
    //    and the handler word; the owner's answer zero (no text push) and non-zero.
    //  * Rebuild: the configuration word zero and non-zero; popup InitButtons: text zero / set /
    //    wide, yes-only and no-buttons words zero / one / wide / -1, popup live or not; popup
    //    ctor: the `gp - 0x10b4` flag zero or set; v26: options 0, 1 (two options or fewer), 2,
    //    3, -1, 0x1_0000_0000/1, live or not; v27: no text (v0 left), check answering 0 or not,
    //    live or not; v25: live or not.
    //  * Videos: ctor (the a2 byte sign-extension: 0x7f, 0x80, 0xff, 0x100, wide), v26 (index
    //    0..7, wide indices), InitButtons (item counts -16, -1, 0, 1..5 and the loop), ClearItem
    //    Flags and GetIconPath: straight line.
    //  * MCManager_SetMode: mode 0 (v0 untouched), 1 (countdown and floats), other (0x3c).
    //  Every callee unwinds at call index `seed % 12` for seeds >= 16 (the harness).
    //  Not reached: FindObject answering nothing for a widget whose vtable the body then calls is
    //  reached (widget 0: the table is read at address 8, the same on both sides); a negative
    //  count above 2^31 in InitButtons' loop (an endless loop in the old body too).
    //  cFEStateOptionsDeviceSelect_v26 (displayStatus) has its own fixture: `display_status_tests`.
    mod tc {
        use super::*;

        const ENTRIES: [u32; 23] = [
            0x0018_d7f0,
            0x0018_d868,
            0x0018_ddd0,
            0x0018_dea0,
            0x0018_e178,
            0x0018_e2c0,
            0x0018_e368,
            0x0018_e478,
            0x0018_ea98,
            0x001c_5dd8,
            0x001d_15f8,
            0x001d_1660,
            0x001d_1670,
            0x001d_16c0,
            0x001d_1758,
            0x001d_99c8,
            0x001d_9a80,
            0x001d_9bd0,
            0x001d_9ca8,
            0x001d_9d18,
            0x001d_e150,
            0x001d_e178,
            0x0023_d570,
        ];
        const CTOR: u32 = 0x0018_d7f0;
        const INIT: u32 = 0x0018_d868;
        const NOTIFY: u32 = 0x0018_ddd0;
        const ACTION: u32 = 0x0018_dea0;
        const V37: u32 = 0x0018_e178;
        const V38: u32 = 0x0018_e2c0;
        const V39: u32 = 0x0018_e368;
        const V33: u32 = 0x0018_e478;
        const REBUILD: u32 = 0x001c_5dd8;
        const VIDEOS_CTOR: u32 = 0x001d_15f8;
        const VIDEOS_V26: u32 = 0x001d_1670;
        const VIDEOS_INIT: u32 = 0x001d_16c0;
        const POPUP_CTOR: u32 = 0x001d_99c8;
        const POPUP_INIT: u32 = 0x001d_9a80;
        const POPUP_V26: u32 = 0x001d_9bd0;
        const POPUP_V27: u32 = 0x001d_9ca8;
        const POPUP_V25: u32 = 0x001d_9d18;
        const SET_MODE: u32 = 0x0023_d570;

        const WORLD_GET: u32 = 0x0022_7f80;
        const CREATE_SCREEN: u32 = 0x0039_7cc0;
        const IFACE_COUNT: u32 = 0x0015_7330;
        const IFACE_RECORDS: u32 = 0x0015_a478;
        const USTR_CHECK: u32 = 0x002c_24d0;

        // Layout inside PART_C (0x2000 bytes).
        const WORLD: u32 = PART_C;
        const QUERY: u32 = PART_C + 0x800;
        const QUERY_VT: u32 = PART_C + 0x900;
        const MODE_TABLE: u32 = PART_C + 0xd00;
        const MANAGER: u32 = PART_C + 0x1100;
        const MANAGER_VT: u32 = PART_C + 0x1200;
        const APP: u32 = PART_C + 0x1600;
        const SOURCE: u32 = PART_C + 0x1700;
        const RECORDS: u32 = PART_C + 0x1800;
        const ITEMS: u32 = PART_C + 0x1900;
        const NAMES: u32 = PART_C + 0x1a00;
        const TEXT: u32 = PART_C + 0x1b00;
        const ENTRY: u32 = PART_C + 0x1fe0;

        fn put(c: &mut Cpu, offset: u32, value: u32) {
            c.bus.write32(THIS + offset, value);
        }

        fn pick<T: Copy>(rng: &mut difftest::Rng, values: &[T]) -> T {
            values[rng.next_u32() as usize % values.len()]
        }

        /// A pointer into the stack the two sides lay out differently.
        fn stacky(address: u64) -> bool {
            (difftest::SP - 0x4000..difftest::SP).contains(&(address as u32))
        }

        pub fn setup(c: &mut Cpu, rng: &mut difftest::Rng, seed: u32, entry: u32, regs: &mut Regs) {
            if !ENTRIES.contains(&entry) {
                return;
            }
            c.bus.write32(ENTRY, entry);
            // The world manager: slot word, argument, query object (table at +0), mode table.
            fill_random(c, rng, WORLD, 0x800);
            c.bus.write32(WORLD + 0x434, QUERY);
            c.bus.write32(WORLD + 0x748, MODE_TABLE);
            fill_random(c, rng, QUERY, 0x100);
            c.bus.write32(QUERY, QUERY_VT);
            fill_table(c, QUERY_VT, seed + 11);
            fill_table(c, MODE_TABLE, seed + 13);
            // The application and its text manager (table at +4).
            fill_random(c, rng, APP, 0x100);
            c.bus.write32(gp_word(-0x848), APP);
            c.bus.write32(APP + 0x8c, MANAGER);
            fill_random(c, rng, MANAGER, 0x100);
            c.bus.write32(MANAGER + 4, MANAGER_VT);
            fill_table(c, MANAGER_VT, seed + 9);
            // The backend records source (`+0x24` -> records) and the gallery items.
            fill_random(c, rng, SOURCE, 0x100);
            c.bus.write32(SOURCE + 0x24, RECORDS);
            fill_random(c, rng, RECORDS, 0x100);
            fill_random(c, rng, ITEMS, 0x100);
            fill_random(c, rng, TEXT, 0x100);
            // The flag and the word the popup constructor and SetMode read.
            c.bus.write32(
                gp_word(-0x10b4),
                [0, 1, 0x8000_0000, 0xffff_ffff][seed as usize % 4],
            );
            c.bus.write32(gp_word(-0x512c), rng.next_u32());
            match entry {
                CTOR => {
                    regs.a[3] = [0u64, 0, 1, wide(OWNER_OBJ, seed), 0x1_0000_0000, u64::MAX]
                        [seed as usize % 6];
                }
                0x001d_e150 => {
                    regs.a[1] = [0u64, 1, 3, 0x1_0000_0001, u64::MAX][seed as usize % 5];
                }
                INIT => {
                    put(c, 0x1bc, pick(rng, &[1u32, 1, 0, 2, 5, 0xffff_ffff]));
                    put(c, 0x22c, pick(rng, &[0u32, 1, 0xffff_ffff, 0x8000_0000]));
                }
                NOTIFY => {
                    regs.a[2] = pick(
                        rng,
                        &[
                            8u64,
                            8,
                            8,
                            6,
                            6,
                            9,
                            0,
                            5,
                            7,
                            10,
                            0x1_0000_0008,
                            u64::MAX,
                            0x1_0000_0006,
                            0x1_0000_0009,
                        ],
                    );
                    put(c, 0x22c, pick(rng, &[0u32, 1, 0xffff_ffff]));
                }
                ACTION => {
                    let widget_index = rng.next_u32();
                    c.bus
                        .write32(widget(widget_index) + 0x18, rng.next_u32() % 8);
                    regs.a[1] = wide(widget(widget_index), seed);
                    let (event, busy, kind, shown, mode, handler, phase) = match seed % 8 {
                        // Select, the special branch (mode 2 with the handler word).
                        0 => (5u64, 0u32, 3u32, 1u32, 2u32, 1u32, 0u32),
                        // Select, mode 1.
                        1 => (5, 0, 3, 1, 1, pick(rng, &[0, 1]), 0),
                        // Select, the other modes (mode 2 without handler too).
                        2 => (5, 0, 3, 1, pick(rng, &[3, 0, 2, 7]), pick(rng, &[0, 1]), 0),
                        // Select, the early exits.
                        3 => (
                            5,
                            pick(rng, &[0, 1, 2, 0xffff_ffff]),
                            pick(rng, &[3, 0, 5]),
                            pick(rng, &[0, 1]),
                            pick(rng, &[1, 2, 3]),
                            pick(rng, &[0, 1]),
                            0,
                        ),
                        // Close.
                        4 => (
                            pick(rng, &[6u64, 6, 0x1_0000_0006]),
                            pick(rng, &[0, 0, 0, 1, 2]),
                            3,
                            1,
                            1,
                            1,
                            pick(rng, &[0, 1, 2, 3, 4, 6, 7, 0xffff_ffff]),
                        ),
                        // Confirm.
                        5 => (
                            7,
                            0,
                            3,
                            1,
                            1,
                            pick(rng, &[1, 1, 1, 0]),
                            pick(rng, &[1, 1, 1, 0, 2, 4]),
                        ),
                        // Confirm, the early exits.
                        6 => (
                            7,
                            pick(rng, &[0, 1, 2]),
                            3,
                            1,
                            1,
                            pick(rng, &[0, 1]),
                            pick(rng, &[1, 6, 0, 0xffff_ffff]),
                        ),
                        // Other events.
                        _ => (
                            pick(
                                rng,
                                &[
                                    0u64,
                                    1,
                                    2,
                                    3,
                                    4,
                                    8,
                                    9,
                                    0x1_0000_0005,
                                    0x1_0000_0007,
                                    u64::MAX,
                                    5,
                                    7,
                                ],
                            ),
                            pick(rng, &[0, 0, 1]),
                            3,
                            1,
                            pick(rng, &[1, 2]),
                            1,
                            0,
                        ),
                    };
                    regs.a[2] = event;
                    put(c, 0x1a8, busy);
                    put(c, 0x214, kind);
                    put(c, 0x224, shown);
                    put(c, 0x1bc, mode);
                    put(c, 0x22c, handler);
                    put(c, 0x1c0, phase);
                    // A widget that is absent in about one scenario in eight.
                    if rng.next_u32() % 8 == 0 {
                        regs.a[1] = 0;
                    }
                }
                V37 => {
                    let current = pick(rng, &[0u32, 1, 2, 0xffff_ffff]);
                    put(c, 0x234, current);
                    let sx_current = sx(current);
                    regs.a[1] = match seed % 6 {
                        0 | 1 => sx_current,
                        2 => 0x1_0000_0000 | current as u64,
                        3 => pick(rng, &[0u64, 1, 2]),
                        4 => u64::MAX,
                        _ => rng.next_u32() as u64,
                    };
                    put(c, 0x22c, pick(rng, &[0u32, 1, 7]));
                }
                V38 | V39 => {
                    let values = [0u64, 1, 2, 0x1_0000_0001, u64::MAX, 0x1_0000_0000];
                    regs.a[1] = values[seed as usize % 6];
                    regs.a[2] = values[(seed as usize / 6) % 6];
                    put(c, 0x22c, pick(rng, &[0u32, 1, 0xffff_ffff]));
                }
                V33 => {
                    // The engine's owner: `engine + 0` -> owner object with a table at +4.
                    c.bus.write32(ENGINE_OBJ, OWNER_OBJ);
                    c.bus.write32(OWNER_OBJ + 4, OWNER_VT);
                    put(c, 0x1ac, pick(rng, &[0u32, 0, 0, 1, 0xffff_ffff]));
                    put(c, 0x1bc, pick(rng, &[1u32, 0, 2, 0xffff_ffff]));
                    put(c, 0x1e4, pick(rng, &[0u32, 1, 2]));
                    put(c, 0x1b4, pick(rng, &[0u32, 1, 5]));
                    put(c, 0x230, pick(rng, &[0u32, 0, 1, 0x8000_0000]));
                }
                REBUILD => {
                    put(c, 0x2bc, pick(rng, &[0u32, 1, 0xffff_ffff, 0x8000_0000, 5]));
                }
                VIDEOS_CTOR => {
                    let noise = rng.next_u32() as u64;
                    regs.a[2] = pick(
                        rng,
                        &[
                            0x7fu64,
                            0x80,
                            0xff,
                            0x100,
                            0x1_0000_0081,
                            u64::MAX,
                            0,
                            noise,
                        ],
                    );
                }
                VIDEOS_V26 => {
                    // Eight item records (slot words at `+0xa28`) with their name strings.
                    for k in 0..8u32 {
                        c.bus.write32(THIS + 0xa28 + 4 * k, ITEMS + 0x20 * k);
                        c.bus.write32(ITEMS + 0x20 * k + 8, NAMES + 8 * k);
                        for byte in 0..8u32 {
                            c.bus
                                .write8(NAMES + 8 * k + byte, b"ABCDEFG\0"[byte as usize]);
                        }
                    }
                    let index = (seed % 8) as u64;
                    regs.a[1] = index | if seed % 5 == 2 { 0x1_0000_0000 } else { 0 };
                }
                VIDEOS_INIT => {
                    put(c, 0x68, rng.next_u32());
                }
                POPUP_CTOR => {
                    let sp = c.g[SP][0] as u32;
                    c.bus.write32(sp, rng.next_u32());
                    put(c, 0x40, pick(rng, &[0u32, SCREEN_OBJ]));
                }
                POPUP_INIT => {
                    let text = wide(TEXT, seed);
                    regs.a[1] = pick(rng, &[0u64, TEXT as u64, text, 0x1_0000_0000]);
                    regs.a[2] = pick(rng, &[0u64, 1, 0x1_0000_0000, u64::MAX]);
                    regs.a[3] = pick(rng, &[0u64, 1, 0x1_0000_0000, u64::MAX]);
                    put(c, 0x40, pick(rng, &[0u32, SCREEN_OBJ]));
                }
                POPUP_V26 => {
                    regs.a[1] = wide(TEXT, seed);
                    regs.a[2] = pick(
                        rng,
                        &[0u64, 1, 1, 2, 3, u64::MAX, 0x1_0000_0000, 0x1_0000_0001],
                    );
                    put(
                        c,
                        0xbf8,
                        pick(rng, &[0u32, 1, 2, 2, 3, 0xffff_ffff, 0x7fff_ffff]),
                    );
                    put(c, 0x40, pick(rng, &[0u32, SCREEN_OBJ, SCREEN_OBJ]));
                }
                POPUP_V27 => {
                    let text = wide(TEXT, seed);
                    regs.a[1] = pick(rng, &[0u64, TEXT as u64, text, 0x1_0000_0000]);
                    put(c, 0x40, pick(rng, &[0u32, SCREEN_OBJ]));
                }
                POPUP_V25 => {
                    put(c, 0x40, pick(rng, &[0u32, SCREEN_OBJ]));
                }
                SET_MODE => {
                    regs.a[1] = [0u64, 1, 2, 3, 0x1_0000_0000, 0x1_0000_0001, u64::MAX, 5]
                        [seed as usize % 8];
                }
                _ => {}
            }
        }

        pub fn answer(c: &mut Cpu, target: u32, n: u32, seed: u32, answer: u64) -> u64 {
            let entry = c.bus.read32(ENTRY);
            if !ENTRIES.contains(&entry) {
                return answer;
            }
            // Answers hashed from the seed and the call index alone (independent of the seed's
            // scenario digits and of the unwind index).
            let h = fakes::mix((seed as u64) << 16 | (n as u64) << 4 | 0x5);
            let bit = |k: u32| (h >> (8 + k)) & 1 != 0;
            match target {
                WORLD_GET => wide(WORLD, seed.wrapping_add(n)),
                // A hash of a `sprintf` scratch name (the two sides lay the scratch out
                // differently): by call index.
                STR_HASH if stacky(c.g[A0][0]) => sx(fakes::mix(0x5ca7_0000 ^ n as u64) as u32),
                CREATE_SCREEN => [
                    0u64,
                    SCREEN_OBJ as u64,
                    wide(SCREEN_OBJ, seed),
                    0x1_0000_0000,
                    SCREEN_OBJ as u64,
                ][(h >> 20) as usize % 5],
                IFACE_COUNT => {
                    [u64::MAX, 0, 1, 2, 3, 4, 5, 0xffff_ffff_ffff_fff0][(h >> 20) as usize % 8]
                }
                IFACE_RECORDS => wide(SOURCE, seed),
                USTR_CHECK => [0u64, 1, 2, 0x1_0000_0000][(h >> 20) as usize % 4],
                VIRT if entry == NOTIFY || entry == ACTION => {
                    if bit(0) {
                        [1u64, 0x1_0000_0000, 5, 2][(h >> 24) as usize % 4]
                    } else {
                        0
                    }
                }
                VIRT if entry == V33 => {
                    if bit(0) {
                        [1u64, 0x1_0000_0000, 0x18][(h >> 24) as usize % 3]
                    } else {
                        0
                    }
                }
                _ => answer,
            }
        }
    }

    boundary_test!(
        device_select_ctor_boundary,
        0x0018_d7f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        device_select_ctor_a,
        32
    );
    boundary_test!(
        device_select_init_boundary,
        0x0018_d868,
        ssx3_game_base::difftest::fakes::deleted_body,
        device_select_init_a,
        96
    );
    boundary_test!(
        device_select_on_widget_notify_boundary,
        0x0018_ddd0,
        ssx3_game_base::difftest::fakes::deleted_body,
        device_select_on_widget_notify_a,
        96
    );
    boundary_test!(
        device_select_on_widget_action_boundary,
        0x0018_dea0,
        ssx3_game_base::difftest::fakes::deleted_body,
        device_select_on_widget_action_a,
        192
    );
    boundary_test!(
        device_select_v37_boundary,
        0x0018_e178,
        ssx3_game_base::difftest::fakes::deleted_body,
        device_select_v37_a,
        64
    );
    boundary_test!(
        device_select_v38_boundary,
        0x0018_e2c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        device_select_v38_a,
        48
    );
    boundary_test!(
        device_select_v39_boundary,
        0x0018_e368,
        ssx3_game_base::difftest::fakes::deleted_body,
        device_select_v39_a,
        48
    );
    boundary_test!(
        device_select_v33_boundary,
        0x0018_e478,
        ssx3_game_base::difftest::fakes::deleted_body,
        device_select_v33_a,
        64
    );
    boundary_test!(
        select_profile_ctor_boundary,
        0x0018_ea98,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_profile_ctor_a,
        16
    );
    boundary_test!(
        popup_confirm_rebuild_boundary,
        0x001c_5dd8,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_confirm_rebuild_a,
        48
    );
    boundary_test!(
        videos_ctor_boundary,
        0x001d_15f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        videos_ctor_a,
        32
    );
    boundary_test!(
        videos_get_icon_path_boundary,
        0x001d_1660,
        ssx3_game_base::difftest::fakes::deleted_body,
        videos_get_icon_path_a,
        16
    );
    boundary_test!(
        videos_v26_boundary,
        0x001d_1670,
        ssx3_game_base::difftest::fakes::deleted_body,
        videos_v26_a,
        32
    );
    boundary_test!(
        videos_init_buttons_boundary,
        0x001d_16c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        videos_init_buttons_a,
        64
    );
    boundary_test!(
        videos_clear_item_flags_boundary,
        0x001d_1758,
        ssx3_game_base::difftest::fakes::deleted_body,
        videos_clear_item_flags_a,
        16
    );
    boundary_test!(
        popup_confirm_ctor_boundary,
        0x001d_99c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_confirm_ctor_a,
        32
    );
    boundary_test!(
        popup_confirm_init_buttons_boundary,
        0x001d_9a80,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_confirm_init_buttons_a,
        128
    );
    boundary_test!(
        popup_confirm_v26_boundary,
        0x001d_9bd0,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_confirm_v26_a,
        96
    );
    boundary_test!(
        popup_confirm_v27_boundary,
        0x001d_9ca8,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_confirm_v27_a,
        64
    );
    boundary_test!(
        popup_confirm_v25_boundary,
        0x001d_9d18,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_confirm_v25_a,
        32
    );
    boundary_test!(
        device_select_dtor_boundary,
        0x001d_e150,
        ssx3_game_base::difftest::fakes::deleted_body,
        device_select_dtor_a,
        16
    );
    boundary_test!(
        device_select_ctor_2_boundary,
        0x001d_e178,
        ssx3_game_base::difftest::fakes::deleted_body,
        device_select_ctor_2_a,
        16
    );
    boundary_test!(
        mc_manager_set_mode_boundary,
        0x0023_d570,
        ssx3_game_base::difftest::fakes::deleted_body,
        mc_manager_set_mode_a,
        48
    );

    // ---------------------------------------------------------------------------------------------
    // Part D (writer 7): LoadIndicator and OVScreenReplayMenu.
    //
    // Branches the fixtures reach (seed digits, see `setup`):
    //  * ctor/Clear: straight stores over random contents (0x1000 random bytes behind `this`).
    //  * SetBusy/ClearBusy: bit numbers 0, 1, 5, 30, 31, 32 (wraps to 0), 33, 63, with a wide upper
    //    half, 0xffffffff; ClearBusy leaves a zero mask (the frame is cleared) or a nonzero one
    //    (bit 31 included).
    //  * Update: idle (no busy bit) / busy; the frame below 2.0 after the step, at 2.0 + step, one
    //    and several subtractions of 2.0 (49.9), negative frames, -0.0.
    //  * Init: the engine's slot 0x20 with deltas 0, 4, -4, 8, 16; the two hash calls.
    //  * Draw: idle (returns the init word) / busy; init flag zero (statics written) or set; the
    //    frame below and above 1.0 (the abs branch); screen sizes (positive, negative-as-unsigned,
    //    non-canonical, zero) for both unsigned-to-float paths; text widths; slot deltas.
    //  * OnWidgetCreated: save (loaded replay or not), exit, continue, another item.
    //  * HandleInput (seeds 0..191: one question answered yes at position k of the key/slot
    //    sequence, menu closed/open, every item choice 0, 1, 2, -1, 3, 0x80000000; seeds 192..287:
    //    the exit/save/continue paths of the open menu with the loaded and lookup variants).
    //    Hidden menu: Up (202, sound with y == max or dy == 4 or neither), Down (203), Start (open
    //    the menu), time line (204, both flips), Up/Down on the Save row (swallowed or not, loaded
    //    or not, menu object missing), the replay transport. Open menu: Cross (items), Triangle,
    //    the swallowed rows, `return 0`. Another pad (swallowed), noncanonical pad words.
    //  * Update: the help panel clamps at the minimum/maximum/between/negative stops; hint objects;
    //    menu popup shown/hidden; the bottom object present/missing.
    //  * UpdateCameraText: camera 0..8 (every name, lengths 8..14), 9, 10, -1, 0x80000000 (the
    //    sprintf path); the text object missing. The string handed to the setter is journalled.
    //  * UpdateProgressBar: end tick <= 0 and > 0 (several playback ticks), the marker missing.
    //  * dtor/ctor: flags and argument lanes.
    //
    // Not reached: nothing of the twins' branches is unreachable; a leaf timer of 1e30 (an endless
    // subtract loop in both bodies) is deliberately not fed.
    mod td {
        use super::*;

        const E_CTOR_LI: u32 = 0x001f_30c0;
        const E_INIT: u32 = 0x001f_30d8;
        const E_CLEAR: u32 = 0x001f_3170;
        const E_UPDATE_LI: u32 = 0x001f_3188;
        const E_DRAW: u32 = 0x001f_31e0;
        const E_SET_BUSY: u32 = 0x001f_36c0;
        const E_CLEAR_BUSY: u32 = 0x001f_36d8;
        const E_WIDGET_CREATED: u32 = 0x0020_de30;
        const E_HANDLE_INPUT: u32 = 0x0020_df38;
        const E_UPDATE_MENU: u32 = 0x0020_e530;
        const E_CAMERA: u32 = 0x0020_e6b0;
        const E_PROGRESS: u32 = 0x0020_e818;
        const E_DTOR: u32 = 0x0021_c870;
        const E_CTOR_MENU: u32 = 0x0021_c898;
        const ENTRIES: [u32; 14] = [
            E_CTOR_LI,
            E_INIT,
            E_CLEAR,
            E_UPDATE_LI,
            E_DRAW,
            E_SET_BUSY,
            E_CLEAR_BUSY,
            E_WIDGET_CREATED,
            E_HANDLE_INPUT,
            E_UPDATE_MENU,
            E_CAMERA,
            E_PROGRESS,
            E_DTOR,
            E_CTOR_MENU,
        ];

        // Direct callees whose answers the fixtures steer.
        const EVAL_BOOL_T: u32 = 0x0032_0c48;
        const LOOKUP_VALUE_T: u32 = 0x0039_c778;
        const SET_STRING_T: u32 = 0x003a_0c50;
        const MEASURE_TEXT_T: u32 = 0x0039_21f0;

        // The private range (0x1000 bytes) is laid out so that wide structures overlap in their
        // unused words: the application object at 0x040, the game object at 0x110, the font
        // owner at 0x160, the UI engine at 0x170 with its table at 0x180, the renderer's table
        // at 0x1c0 (0x278 bytes), the replay's words at 0x440 + {0x28, 0x3cc, 0x484, 0x608,
        // 0x630}, the renderer's three words at 0x470, 0x654 and 0x6c4 (the manager itself sits
        // below the range: only these words and the receiver arithmetic are used), the draw-state
        // buffer at 0x480, the font at 0x500, the input at 0x560, a menu item at 0x580, the input's
        // table at 0x700.
        const APP_OBJ: u32 = PART_D + 0x040;
        const GAME_OBJ: u32 = PART_D + 0x110;
        const FONTS: u32 = PART_D + 0x160;
        const UI_OBJ: u32 = PART_D + 0x170;
        const UI_TABLE: u32 = PART_D + 0x180;
        const DRAW_TABLE: u32 = PART_D + 0x1c0;
        const REPLAY: u32 = PART_D + 0x440;
        const GFX_STATE: u32 = PART_D + 0x470;
        const GFX: u32 = GFX_STATE - 0xe84;
        const GFX_WORD_1068: u32 = GFX + 0x1068;
        const GFX_TABLE: u32 = GFX + 0x10d8;
        const P_BUF: u32 = PART_D + 0x480;
        const FONT: u32 = PART_D + 0x500;
        const INPUT_OBJ: u32 = PART_D + 0x560;
        const ITEM: u32 = PART_D + 0x580;
        const INPUT_TABLE: u32 = PART_D + 0x700;
        const JOURNAL: u32 = PART_D + 0xfc0;
        /// The sprite call's vectors and the float lanes f12..f17 of the viewport calls, as the
        /// callees would read them.
        const JOURNAL_VECTORS: u32 = PART_D + 0xf80;
        const JOURNAL_FLOATS: u32 = PART_D + 0xf40;
        const FRAME: u32 = PART_D + 0xfe8;
        const QCOUNT: u32 = PART_D + 0xfec;
        const SCRIPT: u32 = PART_D + 0xff0;
        const MARK: u32 = PART_D + 0xff8;

        /// `x` as float bits.
        fn fb(x: f32) -> u32 {
            x.to_bits()
        }

        const TIMERS: [f32; 15] = [
            0.0, 1.0, 1.9, 1.98, 1.99, 2.0, 2.01, 3.99, 4.0, 5.5, 49.9, 0.5, -1.0, -2.5, -0.0,
        ];
        const SCALES: [f32; 7] = [1.0, 0.5, 2.0, 0.0, -1.0, 1.25, 100.0];
        const WIDTHS: [f32; 8] = [0.0, 10.5, 123.25, 620.0, 700.5, -3.0, 1.0e6, 0.001];
        /// What the screen size getters answer (unsigned ints in 64-bit registers).
        const SIZES: [u64; 11] = [
            640,
            480,
            0xffff_ffff_8000_0000,
            0xffff_ffff_ffff_ffff,
            0,
            1,
            0x1_8000_0000,
            0x7fff_ffff,
            0xffff_ffff_0000_0001,
            0x1_0000_0000,
            0xffff_fffe,
        ];

        /// The structures every entry of the part walks (all in the private range).
        fn chain(c: &mut Cpu, seed: u32) {
            c.bus.write32(gp_word(-0x848), APP_OBJ);
            c.bus.write32(gp_word(-0x854), GFX);
            c.bus.write32(gp_word(0x2968), OWNER_VT);
            c.bus.write32(APP_OBJ + 0x84, GAME_OBJ);
            c.bus.write32(APP_OBJ + 0x8c, UI_OBJ);
            for k in 0..8u32 {
                c.bus
                    .write32(APP_OBJ + 0xb0 + 4 * k, PART_D + 0x10 + 0x20 * k);
            }
            c.bus.write32(GAME_OBJ + 0x28, REPLAY);
            c.bus.write32(GAME_OBJ + 0x48, FONTS);
            c.bus.write32(FONTS + 8, 0x0123_4567 + seed);
            c.bus.write32(UI_OBJ + 4, UI_TABLE);
            c.bus.write16(
                UI_TABLE + 0x20,
                [0u16, 4, 0xfffc, 8, 0x10][seed as usize % 5],
            );
            c.bus.write32(UI_TABLE + 0x24, VIRT);
            c.bus.write32(GFX_STATE, P_BUF);
            c.bus
                .write32(GFX_WORD_1068, 0x1234_5678 ^ seed.wrapping_mul(0x9e37));
            c.bus.write32(GFX_TABLE, DRAW_TABLE);
            for slot in [
                0x50u32, 0x58, 0xa8, 0xb0, 0xb8, 0xd0, 0xf8, 0x100, 0x110, 0x270,
            ] {
                let delta = [0i16, 4, -4, 8, 0x10, -0x10][((seed + slot / 8) % 6) as usize];
                c.bus.write16(DRAW_TABLE + slot, delta as u16);
                c.bus.write32(DRAW_TABLE + slot + 4, VIRT);
            }
        }

        /// A table with the given slots filled (delta, then `VIRT`).
        fn put_slots(c: &mut Cpu, base: u32, slots: &[u32], seed: u32) {
            for &slot in slots {
                let delta = [0i16, 4, -4, 8][((seed + slot / 8) % 4) as usize];
                c.bus.write16(base + slot, delta as u16);
                c.bus.write32(base + slot + 4, VIRT);
            }
        }

        pub fn setup(c: &mut Cpu, rng: &mut difftest::Rng, seed: u32, entry: u32, regs: &mut Regs) {
            if !ENTRIES.contains(&entry) {
                return;
            }
            c.bus.write32(MARK, entry);
            // The long bodies make 5..13 guest calls, and the common setup unwinds one call per
            // seed from seed 16 on (index seed % 12), which would cut every deep path short: this
            // part keeps the unwinding for one seed in five (seed % 5 == 1: every index is hit
            // several times over the seeds) and lets the other seeds run to the end.
            if seed >= 16 && seed % 5 != 1 {
                c.bus.write32(UNWIND_AT, u32::MAX);
            }
            chain(c, seed);
            let m = fakes::mix(seed as u64 * 0x9e37_79b9 + entry as u64) as u32;
            let s = seed as usize;
            match entry {
                E_SET_BUSY | E_CLEAR_BUSY => {
                    let bit: u64 = [
                        0u64,
                        1,
                        5,
                        31,
                        32,
                        33,
                        0xffff_ffff,
                        0x1_0000_0003,
                        63,
                        2,
                        0x8000_0000,
                        30,
                    ][s % 12];
                    regs.a[1] = bit;
                    let mask = 1u32 << (bit as u32 & 31);
                    let busy = if entry == E_CLEAR_BUSY {
                        [
                            mask,
                            mask | 0x10,
                            0,
                            u32::MAX,
                            mask | 0x8000_0000,
                            mask | 1,
                            m,
                        ][(s / 3) % 7]
                    } else {
                        [0, mask, u32::MAX, 0x8000_0000, m, 0x10][(s / 3) % 6]
                    };
                    c.bus.write32(THIS + 4, busy);
                    c.bus.write32(THIS + 8, m);
                }
                E_UPDATE_LI => {
                    let busy = [1u32, 0, 0x20, 0x8000_0000, 7][s % 5];
                    c.bus.write32(THIS + 4, busy);
                    c.bus.write32(THIS + 8, fb(TIMERS[(s / 5) % TIMERS.len()]));
                    // The frame step (`.lit4` at `gp - 0x555c`), own plausible values: on a hash
                    // word (up to 1e38) the subtract-2.0 loop of both bodies never ends.
                    let step = [1.0f32 / 30.0, 0.05, 0.5][(s / 3) % 3];
                    c.bus.write32(gp_word(-0x555c), fb(step));
                }
                E_INIT => {
                    // The loading text is looked up through the engine's slot 0x20 (chain).
                }
                E_DRAW => {
                    let busy = [1u32, 0, 4, 1, 0x8000_0000, 1, u32::MAX, 2][s % 8];
                    c.bus.write32(THIS + 4, busy);
                    c.bus.write32(THIS + 8, fb(TIMERS[(s / 8) % TIMERS.len()]));
                    c.bus.write32(THIS + 0, 0x0160_0000 + seed * 2);
                    c.bus.write32(THIS + 0xc, FONT);
                    c.bus
                        .write32(gp_word(0x1dc0), [0u32, 1, u32::MAX, 0, 5][(s / 3) % 5]);
                    c.bus.write32(gp_word(0x1db8), fb(SCALES[s % 7]));
                    c.bus.write32(gp_word(0x1dbc), fb(SCALES[(s / 7) % 7]));
                    fill_random(c, rng, FONT, 0x60);
                    c.bus.write32(
                        FONT + 0x14,
                        [0u32, 12, u32::MAX, 0x7fff_ffff, 100, 30][(s / 5) % 6],
                    );
                    c.bus.write32(FONT + 0x30, fb(SCALES[s % 7]));
                    c.bus.write32(FONT + 0x34, fb(SCALES[(s / 2) % 7]));
                    fill_random(c, rng, P_BUF, 0x30);
                }
                E_WIDGET_CREATED => {
                    let name = match s % 5 {
                        0 | 4 => hash_of(c, 0x0047_1bf0),
                        1 => hash_of(c, 0x0047_1c08),
                        2 => hash_of(c, 0x0047_1c20),
                        _ => rng.next_u32() as u64,
                    };
                    c.bus.write32(widget(0) + 0x38, name as u32);
                    regs.a[1] = wide(widget(0), seed);
                    c.bus
                        .write32(REPLAY + 0x608, [0u32, 1, 0x80, u32::MAX][(s / 5) % 4]);
                }
                E_PROGRESS => {
                    let end = [0u32, u32::MAX, 1, 7, 100, 0x7fff_ffff, 1000, 0x8000_0000][s % 8];
                    let playback =
                        [0u32, 1, 50, 99, 100, 101, u32::MAX, 12345, 0x7fff_ffff, 3][(s / 8) % 10];
                    c.bus.write32(gp_word(pd::TIME_LINE_LENGTH), fb(315.0));
                    c.bus.write32(REPLAY + 0x3cc, end);
                    c.bus.write32(REPLAY + 0x484, playback);
                }
                E_CAMERA => {
                    let camera = [
                        0u32,
                        1,
                        2,
                        3,
                        4,
                        5,
                        6,
                        7,
                        8,
                        9,
                        10,
                        u32::MAX,
                        0x8000_0000,
                        0x7fff_ffff,
                        100,
                        8,
                    ][s % 16];
                    c.bus.write32(REPLAY + 0x630, camera);
                }
                E_UPDATE_MENU => {
                    let (min, max) = (28u32, 450u32);
                    let (y, dy, lo, hi) = match s % 10 {
                        0 => (min + 10, 4, min, max),
                        1 => (min + 2, 0xffff_fffc, min, max),
                        2 => (min, 0, min, max),
                        3 => (max - 2, 4, min, max),
                        4 => (max, 0, min, max),
                        5 => (max - 4, 4, min, max),
                        6 => (min + 4, 0xffff_fffc, min, max),
                        7 => (min + 1, 0, min, max),
                        8 => (0xffff_ffec, 0xffff_fff8, 0xffff_fff0, 0xffff_fffc),
                        _ => (m, m >> 7, rng.next_u32(), rng.next_u32()),
                    };
                    c.bus.write32(THIS + 0xa4, y);
                    c.bus.write32(THIS + 0xa8, dy);
                    c.bus.write32(THIS + 0xac, lo);
                    c.bus.write32(THIS + 0xb0, hi);
                    c.bus
                        .write32(THIS + 0x9c, [0u32, 1, u32::MAX, 0x100][(s / 10) % 4]);
                }
                E_HANDLE_INPUT => {
                    handle_input_setup(c, rng, seed, m, regs);
                }
                E_DTOR => {
                    regs.a[1] = [0u64, 1, 2, 3, 0x1_0000_0001, u64::MAX][s % 6];
                }
                E_CTOR_LI | E_CLEAR | E_CTOR_MENU => {}
                _ => unreachable!("entry {entry:#x}"),
            }
            if matches!(
                entry,
                E_WIDGET_CREATED | E_PROGRESS | E_CAMERA | E_HANDLE_INPUT
            ) {
                difftest::adopt_stale::<ssx3_game_base::replay::Replay>(c, REPLAY);
            }
        }

        /// The open/closed menu, the pad, the pause stack and the key script of `HandleInput`.
        fn handle_input_setup(
            c: &mut Cpu,
            _rng: &mut difftest::Rng,
            seed: u32,
            m: u32,
            regs: &mut Regs,
        ) {
            let focus = seed >= 192;
            let choices = [0u32, 1, 2, 0xffff_ffff, 3, 0x8000_0000];
            let (k, shown, choice, two) = if !focus {
                (
                    seed % 8,
                    (seed / 8) % 2 == 1,
                    choices[((seed / 16) % 6) as usize],
                    (seed / 96) % 2 == 1,
                )
            } else {
                let s2 = seed - 192;
                let list = [
                    1u32,
                    1,
                    1,
                    1,
                    1,
                    1,
                    1,
                    1,
                    0,
                    0,
                    2,
                    2,
                    0xffff_ffff,
                    3,
                    0x8000_0000,
                    1,
                ];
                (1, true, list[(s2 % 16) as usize], false)
            };
            // The one-hot answer script of the boolean questions (EvalBool and the input slots).
            let mut script = 1u32 << k;
            if two {
                script |= 1 << ((k + 1 + seed % 3) % 8);
            }
            c.bus.write32(SCRIPT, script);
            c.bus.write32(QCOUNT, 0);
            let (frame, loaded, replay_loaded) = if focus {
                let s2 = seed - 192;
                (s2 & 1, (s2 >> 1) & 1, (s2 >> 2) & 1)
            } else {
                (m & 1, (m >> 1) & 1, (m >> 2) & 1)
            };
            c.bus.write32(FRAME, [7u32, 0xffff][frame as usize]);
            // The pad: matching (0..7), another pad, or a noncanonical replay pad word.
            let p = (m >> 9) % 8;
            let (replay_pad, input_pad) = if (m >> 12) % 16 == 0 {
                (u32::MAX, 0xffu8)
            } else if (m >> 6) % 8 == 0 {
                (p, ((p + 1) % 8) as u8)
            } else {
                (p, p as u8)
            };
            c.bus.write32(REPLAY + 0x28, replay_pad);
            c.bus.write32(REPLAY + 0x608, replay_loaded);
            c.bus.write8(INPUT_OBJ + 4, input_pad);
            c.bus.write32(INPUT_OBJ + 8, INPUT_TABLE);
            put_slots(c, INPUT_TABLE, &[0x18, 0x28, 0x30, 0x88, 0x90], seed);
            regs.a[1] = wide(INPUT_OBJ, seed);
            // The state: the menu, the time line flag, the help panel, the loaded flag.
            c.bus.write32(
                THIS + 0x9c,
                if shown {
                    [1u32, 2, u32::MAX, 0x100][((m >> 3) % 4) as usize]
                } else {
                    0
                },
            );
            c.bus.write32(
                THIS + 0xa0,
                [0u32, 1, 2, u32::MAX][((m >> 20) % 4) as usize],
            );
            c.bus.write32(THIS + 0xb4, loaded);
            let (min, max) = (28u32, 450u32);
            let v = ((seed / 16) % 3) as usize;
            let (y, dy) = match k {
                0 => [(max, 0u32), (100, 4), (100, 0)][v],
                1 => [(min, 0u32), (100, 0xffff_fffc), (100, 0)][v],
                _ => (m, m >> 7),
            };
            c.bus.write32(THIS + 0xa4, y);
            c.bus.write32(THIS + 0xa8, dy);
            c.bus.write32(THIS + 0xac, min);
            c.bus.write32(THIS + 0xb0, max);
            // The pause stack: a few entries, the index somewhere inside.
            c.bus.write32(gp_word(-0x69c), 1 + (m >> 16) % 8);
            for i in 0..12u32 {
                c.bus.write32(
                    la(0x0053_0000, 0x66e8) + 4 * i,
                    (fakes::mix(m as u64 + i as u64) % 4) as u32,
                );
            }
            // The menu object (every widget the lookup can return): its selected item and row.
            c.bus.write32(ITEM + 0x18, choice);
            let up_k = if shown { 3 } else { 4 };
            let row = if k == up_k { 1u8 } else { 2 };
            let byte = if (m >> 24) & 1 == 0 {
                row
            } else {
                (row + 1) % 4
            };
            for w in 0..16 {
                c.bus.write32(widget(w) + 0xa0, ITEM);
                c.bus.write8(widget(w) + 0x95, byte);
            }
        }

        pub fn answer(c: &mut Cpu, target: u32, n: u32, seed: u32, answer: u64) -> u64 {
            let entry = c.bus.read32(MARK);
            if !ENTRIES.contains(&entry) {
                return answer;
            }
            match (entry, target) {
                // The screen size getters (calls 3 and 4 of the draw).
                (E_DRAW, VIRT) if n == 3 || n == 4 => {
                    SIZES[((seed + 5 * n) as usize) % SIZES.len()]
                }
                // The viewport calls (5 and 6) take six floats: record f12..f17.
                (E_DRAW, VIRT) if (n == 5 || n == 6) && c.g[A1][0] == 1 => {
                    for i in 0..6u32 {
                        let bits = c.f[12 + i as usize];
                        c.bus.write32(JOURNAL_FLOATS + 24 * (n - 5) + 4 * i, bits);
                    }
                    answer
                }
                // The sprite call: the position, size, uv, scale and colour vectors in the
                // caller's scratch (pointers in a1..a3, t0, t1) are read by the callee only.
                (E_DRAW, VIRT)
                    if (c.g[A1][0] as u32).wrapping_sub(difftest::SP - 0x1000) < 0x1000 =>
                {
                    let pointers = [
                        (c.g[A1][0] as u32, 4u32),
                        (c.g[A2][0] as u32, 2),
                        (c.g[A3][0] as u32, 2),
                        (c.g[T0][0] as u32, 2),
                        (c.g[T1][0] as u32, 4),
                    ];
                    let mut slot = 0;
                    for (pointer, words) in pointers {
                        for i in 0..words {
                            let word = c.bus.read32(pointer.wrapping_add(4 * i));
                            c.bus.write32(JOURNAL_VECTORS + 4 * slot, word);
                            slot += 1;
                        }
                    }
                    answer
                }
                (E_DRAW, MEASURE_TEXT_T) => {
                    let a0 = c.g[A0][0];
                    let bits = fb(WIDTHS[((seed as u64 + (a0 & 0xf)) as usize) % WIDTHS.len()]);
                    c.f[0] = bits;
                    answer
                }
                (E_HANDLE_INPUT, EVAL_BOOL_T) | (E_HANDLE_INPUT, VIRT) => {
                    let q = c.bus.read32(QCOUNT);
                    c.bus.write32(QCOUNT, q + 1);
                    ((c.bus.read32(SCRIPT) >> (q & 31)) & 1) as u64
                }
                (E_HANDLE_INPUT, LOOKUP_VALUE_T) => c.bus.read32(FRAME) as u64,
                (E_HANDLE_INPUT, FIND_OBJECT)
                | (E_UPDATE_MENU, FIND_OBJECT)
                | (E_CAMERA, FIND_OBJECT)
                | (E_PROGRESS, FIND_OBJECT) => {
                    if (seed + n) % 7 == 3 {
                        0
                    } else {
                        widget(seed / 2 + n) as u64
                    }
                }
                (E_CAMERA, SET_STRING_T) => {
                    // The string the setter reads from the scratch buffer.
                    let buffer = c.g[A1][0] as u32;
                    for i in 0..4 {
                        let word = c.bus.read32(buffer.wrapping_add(4 * i));
                        c.bus.write32(JOURNAL + 4 * i, word);
                    }
                    answer
                }
                _ => answer,
            }
        }
    }

    boundary_test!(
        load_indicator_ctor_boundary,
        0x001f_30c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        load_indicator_ctor_a,
        16
    );
    boundary_test!(
        load_indicator_init_boundary,
        0x001f_30d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        load_indicator_init_a,
        40
    );
    boundary_test!(
        load_indicator_clear_boundary,
        0x001f_3170,
        ssx3_game_base::difftest::fakes::deleted_body,
        load_indicator_clear_a,
        16
    );
    boundary_test!(
        load_indicator_update_boundary,
        0x001f_3188,
        ssx3_game_base::difftest::fakes::deleted_body,
        load_indicator_update_a,
        96
    );
    boundary_test!(
        load_indicator_draw_boundary,
        0x001f_31e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        load_indicator_draw_a,
        192
    );
    boundary_test!(
        load_indicator_set_busy_boundary,
        0x001f_36c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        load_indicator_set_busy_a,
        48
    );
    boundary_test!(
        load_indicator_clear_busy_boundary,
        0x001f_36d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        load_indicator_clear_busy_a,
        64
    );
    boundary_test!(
        replay_menu_on_widget_created_boundary,
        0x0020_de30,
        ssx3_game_base::difftest::fakes::deleted_body,
        replay_menu_on_widget_created_a,
        80
    );
    boundary_test!(
        replay_menu_handle_input_boundary,
        0x0020_df38,
        ssx3_game_base::difftest::fakes::deleted_body,
        replay_menu_handle_input_a,
        288
    );
    boundary_test!(
        replay_menu_update_boundary,
        0x0020_e530,
        ssx3_game_base::difftest::fakes::deleted_body,
        replay_menu_update_a,
        120
    );
    boundary_test!(
        replay_menu_update_camera_text_boundary,
        0x0020_e6b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        replay_menu_update_camera_text_a,
        96
    );
    boundary_test!(
        replay_menu_update_progress_bar_boundary,
        0x0020_e818,
        ssx3_game_base::difftest::fakes::deleted_body,
        replay_menu_update_progress_bar_a,
        80
    );
    boundary_test!(
        replay_menu_dtor_boundary,
        0x0021_c870,
        ssx3_game_base::difftest::fakes::deleted_body,
        replay_menu_dtor_a,
        24
    );
    boundary_test!(
        replay_menu_ctor_boundary,
        0x0021_c898,
        ssx3_game_base::difftest::fakes::deleted_body,
        replay_menu_ctor_a,
        24
    );
}

/// Boundary test of `cFEStateOptionsDeviceSelect_v26` (`displayStatus`, 0x18e510) against the
/// generated body, with a fixture of its own (gate word, magic and data range).
///
/// Fixture: the application (`gp - 0x848`), the memory-card manager (`+0x428` the selected device,
/// `+0x434` the card), the card with its table, the state with its table and screen, sixteen
/// widgets; every table is a `fill_table` table (targets `VIRT`, deltas 0/4/-4/8). The virtual
/// predicates answer 0 or non-zero (also `0x1_0000_0000`: zero low word, non-zero register) from a
/// hash of the call index; the next-device call answers -1 (also wide and `0xffff_ffff`, which are
/// not -1) or a device; the object lookup answers a widget or nothing.
///
/// Branches reached over the seeds: the first display check off/on; no card (callback) and a card
/// with the display state 3 or not (trigger call); the second check off/on; modes 1, 0, 2 and -1
/// with the save-screen word zero and non-zero; per slot every chain of the predicates (file name,
/// disabled, formatted: the empty-slot styles, the first-selectable-slot of a save screen once,
/// the actionable and disabled styles); the arrows hidden and shown (answer -1 or not) for both
/// directions; the final static loop for display states 3 and others and each mode; the unwind
/// at call index `seed % 40` for seeds from 16 on.
///
/// Not compared on purpose: `v0` at the end (a void function: the old body leaves a constant from
/// its loop test there).
#[cfg(test)]
mod display_status_tests {
    use super::*;
    use crate::difftest::{self, fakes};

    const DATA: u32 = 0x0159_0000;
    const GATE: u32 = DATA + 0xf000;
    const MAGIC: u32 = 0x4e31_3726;
    const ENTRY: u32 = 0x0018_e510;
    const THIS: u32 = DATA;
    const MANAGER: u32 = DATA + 0x1000;
    const CARD: u32 = DATA + 0x2000;
    const CARD_VT: u32 = DATA + 0x2100;
    const STATE_VT: u32 = DATA + 0x2500;
    const SCREEN_OBJ: u32 = DATA + 0x2900;
    const WIDGETS: u32 = DATA + 0x3000;
    const WIDGET_VT: u32 = DATA + 0x4000;
    const APP: u32 = DATA + 0x4800;
    const ANSWERS: u32 = DATA + 0x5000;
    const COUNT: u32 = DATA + 0x5400;
    const UNWIND_AT: u32 = DATA + 0x5404;
    const SEED: u32 = DATA + 0x5408;
    const RESULT: u32 = DATA + 0x5410;
    /// Every virtual slot of the fixture's tables points at this hooked, otherwise unused target.
    const VIRT: u32 = 0x0020_0ac0;
    const WORLD_GET: u32 = 0x0022_7f80;

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 16)
    }

    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    fn stacky(address: u64) -> bool {
        (difftest::SP - 0x4000..difftest::SP).contains(&(address as u32))
    }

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

    fake_slots!(
        (
            fake_001d8240,
            s04,
            OVERRIDE_001D8240,
            f_001d8240__generated,
            dsd::NO_CARDS
        ),
        (
            fake_001d97e0,
            s04,
            OVERRIDE_001D97E0,
            f_001d97e0__generated,
            dsd::NEXT_DEVICE
        ),
        (
            fake_00227f80,
            s05,
            OVERRIDE_00227F80,
            f_00227f80__generated,
            WORLD_GET
        ),
        (
            fake_00241710,
            s06,
            OVERRIDE_00241710,
            f_00241710__generated,
            dsd::CARD_ERROR_TEXT
        ),
        (
            fake_00317670,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            STR_HASH
        ),
        (
            fake_0039d860,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            FIND_OBJECT
        ),
        (
            fake_003a0d00,
            s13,
            OVERRIDE_003A0D00,
            f_003a0d00__generated,
            dsd::SET_WRAPPED_STRING
        ),
        (
            fake_003a0e90,
            s13,
            OVERRIDE_003A0E90,
            f_003a0e90__generated,
            dsd::SET_WIDE_STRING
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            pc::SPRINTF
        ),
        (
            fake_virtual,
            s05,
            OVERRIDE_00200AC0,
            f_00200ac0__generated,
            VIRT
        ),
    );

    /// One guest callee: counts and logs the call and answers from the seed and the call index
    /// (the scratch name hashes by index: the two sides lay the stack out differently).
    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        let n = c.bus.read32(COUNT);
        assert!(n < 192, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        let seed = c.bus.read32(SEED);
        let hash = if target == STR_HASH {
            sx(crate::ui_boundaries::str_hash(c, a0 as u32))
        } else {
            0
        };
        fakes::fake_call(c, target);
        let h = fakes::mix((seed as u64) << 16 | (n as u64) << 4 | 0x5);
        let mut answer = c.bus.read64(ANSWERS + 8 * (n % 64));
        match target {
            WORLD_GET => answer = wide(MANAGER, seed.wrapping_add(n)),
            STR_HASH => {
                answer = if stacky(a0) {
                    sx(fakes::mix(0x5ca7_0000 ^ n as u64) as u32)
                } else {
                    hash
                }
            }
            FIND_OBJECT => {
                answer = if answer & 3 == 0 {
                    0
                } else {
                    widget(answer as u32) as u64
                }
            }
            dsd::NEXT_DEVICE => {
                answer = [u64::MAX, 0, 1, 0xffff_ffff, u64::MAX, 3][(h >> 20) as usize % 6]
            }
            VIRT => {
                answer = if (h >> 8) & 1 == 0 {
                    0
                } else {
                    [1u64, 0x1_0000_0000, 2, 0x18][(h >> 24) as usize % 4]
                }
            }
            _ => {}
        }
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// A table of 128 slots (`{ i16 delta; i16; u32 target }`): every target is `VIRT`, the delta
    /// cycles through 0, 4, -4 and 8 with the seed.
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

    fn pick<T: Copy>(rng: &mut difftest::Rng, values: &[T]) -> T {
        values[rng.next_u32() as usize % values.len()]
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3726_0000_0000 ^ ENTRY as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = ENTRY;
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus
            .write32(UNWIND_AT, if seed < 16 { u32::MAX } else { seed % 40 });
        fill_random(c, &mut rng, THIS, 0x1000);
        fill_random(c, &mut rng, MANAGER, 0x500);
        fill_random(c, &mut rng, CARD, 0x100);
        fill_random(c, &mut rng, SCREEN_OBJ, 0x100);
        for k in 0..16 {
            fill_random(c, &mut rng, widget(k), 0x100);
            c.bus.write32(widget(k) + 8, WIDGET_VT);
        }
        fill_table(c, CARD_VT, seed);
        fill_table(c, STATE_VT, seed + 1);
        fill_table(c, WIDGET_VT, seed + 2);
        for n in 0..64u32 {
            let value: u64 = match rng.next_u32() % 10 {
                0 | 1 => 0,
                2 => 1,
                3 => 2,
                4 | 5 => widget(rng.next_u32()) as u64,
                6 => wide(THIS, rng.next_u32()),
                7 => 0x18,
                8 => u64::MAX,
                _ => 0x1_0000_0000 | rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        c.bus.write32(difftest::GAME_GP.wrapping_sub(0x848), APP);
        fill_random(c, &mut rng, APP, 0x100);
        c.bus.write32(MANAGER + 0x434, CARD);
        c.bus.write32(CARD, CARD_VT);
        c.bus.write32(THIS + 0x08, STATE_VT);
        c.bus.write32(THIS + 0x40, SCREEN_OBJ);
        c.bus
            .write32(THIS + 0x1bc, pick(&mut rng, &[1u32, 1, 0, 2, 0xffff_ffff]));
        c.bus.write32(
            THIS + 0x214,
            pick(&mut rng, &[3u32, 3, 0, 1, 2, 0xffff_ffff]),
        );
        c.bus
            .write32(THIS + 0x22c, pick(&mut rng, &[0u32, 1, 1, 0x8000_0000]));
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        let regs = [
            wide(THIS, seed),
            random,
            random.rotate_left(17),
            random.rotate_left(33),
        ];
        for (i, value) in regs.into_iter().enumerate() {
            c.g[A0 + i][0] = value;
            c.g[T0 + i][0] = random.rotate_left(5 + 4 * i as u32);
        }
    }

    #[test]
    fn device_select_display_status_boundary() {
        fn new(c: &mut Cpu) {
            device_select_display_status_a(c);
            c.bus.write64(RESULT, 0);
        }
        fakes::boundary_mapped(new, 320, &|c, seed| setup(c, seed), keep, &[]);
    }
}
