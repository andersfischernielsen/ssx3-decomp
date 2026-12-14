//! n19 writer 4: the CharEquip help-text/scroll/widget-create methods and the save-records
//! widget action the n17/n18 writers skipped for budget.
//!
//! Persistent guest layouts (the state objects, widgets, managers and profile entries) keep
//! their addresses and field offsets and are reached through named offsets; every temporary is
//! a Rust local. Calls into code that is not typed here stay address bridges that prepare the
//! argument registers the old body had defined; trailing lanes the old body only left stale
//! are not reproduced (the boundary oracle accepts that and the argument audit lists them).
//! Nothing here charges cycles, opens guest stack frames or services kernel objects.
//!
//! Entries that stay legacy, with the exact reason, are listed in
//! `target/gate/native/n19/festatesskip_4/report.txt`.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored
//! adapters are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, T0, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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

/// `lw gp+offset`, sign-extended.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = (c.g[GP][0] as u32).wrapping_add(offset as u32);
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

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + vtable_field`: the adjusted `this` and the target (the table pointer, the delta
/// and the target are read in the order the compiled code reads them).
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

/// A virtual call on a UI widget (the table pointer sits at `+8`).
fn wcall(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    vcall(c, widget, ce::VTABLE, slot, args)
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

/// A typed body that calls guest code and returns `v0` or leaves it as the caller had it
/// (`None`: no instruction of that path wrote `v0`).
macro_rules! option_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $arg = abi::arg64(c, $index);)*
            if let Ok(value) = $native(c $(, $arg)*) {
                if let Some(value) = value {
                    c.g[V0][0] = value;
                }
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

// ---------------------------------------------------------------------------------------------
// Addresses and layouts.

/// `cFEStateCharEquip` fields these methods read and write.
mod ce {
    pub const VTABLE: u32 = 0x08;
    pub const WIDGET_INDEX: u32 = 0x18;
    pub const NAME_HASH: u32 = 0x38;
    pub const USER_NUM: u32 = 0x44;
    pub const CHAR_ID: u32 = 0xbc;
    pub const MONEY: u32 = 0xc0;
    pub const POINTS: u32 = 0xc4;
    pub const EQUIP_MODE: u32 = 0xc8;
    pub const CAN_SWITCH_MODE: u32 = 0xae4;
    /// The item pointer array (`+0x124 + selected * 4`) and the item record fields.
    pub const ITEMS: u32 = 0x124;
    pub const ITEM_FLAGS: u32 = 0x34;
    pub const ITEM_PRICE: u32 = 0x0e;
    /// The list widget (`+0x5c`): selected byte `+0x95`, scroll top byte `+0x98`.
    pub const LIST: u32 = 0x5c;
    pub const LIST_SELECTED: u32 = 0x95;
    pub const LIST_TOP: u32 = 0x98;
    /// The item count and the row point costs (`+0xa78 + (row - top) * 4`).
    pub const ITEM_COUNT: u32 = 0x958;
    pub const ROW_POINTS: u32 = 0xa78;
    /// The widget slots bound by `onWidgetCreate`.
    pub const WIDGET_48: u32 = 0x48;
    pub const WIDGET_4C: u32 = 0x4c;
    pub const WIDGET_50: u32 = 0x50;
    pub const WIDGET_54: u32 = 0x54;
    pub const WIDGET_58: u32 = 0x58;
    pub const WIDGET_5C: u32 = 0x5c;
    pub const WIDGET_60: u32 = 0x60;
    pub const WIDGET_64: u32 = 0x64;
    pub const WIDGET_68: u32 = 0x68;
    pub const WIDGET_6C: u32 = 0x6c;
    pub const WIDGET_70: u32 = 0x70;
    pub const WIDGET_74: u32 = 0x74;
    pub const WIDGET_78: u32 = 0x78;
    pub const WIDGET_7C: u32 = 0x7c;
    pub const WIDGET_80: u32 = 0x80;
    pub const WIDGET_84: u32 = 0x84;
    pub const WIDGET_88: u32 = 0x88;
    pub const NAME_WIDGETS: u32 = 0x8c;
    pub const CHECK_WIDGETS: u32 = 0xa4;
}

/// `cFEStateCharEquip_onWidgetCreate`'s hash constants and table addresses.
const STR_HASH: u32 = 0x0031_7670;
const STR_HELP_8D8: u64 = 0x0046_08d8;
const STR_HELP_8F0: u64 = 0x0046_08f0;
const STR_HELP_908: u64 = 0x0046_0908;
const STR_HELP_920: u64 = 0x0046_0920;
const STR_HELP_940: u64 = 0x0046_0940;
const STR_HELP_958: u64 = 0x0046_0958;
const STR_HELP_970: u64 = 0x0046_0970;
const STR_HELP_988: u64 = 0x0046_0988;
const STR_WIDGET_TEXT: u64 = 0x004a_1408;
/// The two six-entry name tables the widget-creation loop hashes (0x441218 and 0x441230).
const WIDGET_NAME_TABLE: u32 = 0x0044_1218;
const WIDGET_CHECK_TABLE: u32 = 0x0044_1230;

const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const GET_CHAR_PROFILE: u32 = 0x0014_ad28;
const UI_TEXT_SET_TEXT_ID: u32 = 0x003a_1000;
const UI_TEXT_SET_STRING: u32 = 0x003a_0c50;
const UI_TEXT_GET_ID: u32 = 0x003a_0c28;
const UI_TEXT_SET_WIDE: u32 = 0x003a_0e90;
const UI_MENU_SET_SCROLLABLE: u32 = 0x0039_b760;
const CE_SET_CATEGORY_TITLE: u32 = 0x0019_bbe0;
const CE_UPDATE_MONEY_TEXT: u32 = 0x0019_bba0;
const CE_SET_BUY_ROW: u32 = 0x0019_ba60;
const CE_SET_EQUIP_ROW: u32 = 0x0019_b7e0;
const CE_FILL_BUY_ROWS: u32 = 0x0019_b598;
const CE_FILL_EQUIP_ROWS: u32 = 0x0019_b518;
const GP_APP: i32 = -0x848;
const GP_EQUIP_BUDGET: i32 = -0x1818;
const GP_CATEGORY: i32 = -0x1f20;

const MC_MANAGER_GET: u32 = 0x0022_7f80;
const SAVE_OPTIONS_CALL: u32 = 0x0023_cae8;
const SAVE_OPTIONS_CALL_2: u32 = 0x0023_d570;

// ---------------------------------------------------------------------------------------------
// cFEStateCharEquip_updateHelpText (0x0019a798).

/// `cFEStateCharEquip_updateHelpText(this)` (0x0019a798): hides/shows the help widget (menu
/// slot 0x48) and sets its text from the selected item: an out-of-range selection picks a
/// fixed id by the equip mode and the can-switch flag; an item flagged 0x20 picks the
/// "equipped" id; otherwise the price (`lh(item+0xe) * 10` when positive) against the money
/// picks the buyable/too-expensive id, or the profile entry's row cost against the point
/// budget picks the "cannot equip" id. Answers the final call's `v0`, or leaves `v0` untouched
/// when there is no help widget (`this+0x4c == 0`).
pub fn char_equip_update_help_text(c: &mut Cpu, this: u64) -> R<Option<u64>> {
    let menu = rd(c, this, ce::WIDGET_4C);
    if menu == 0 {
        return Ok(None);
    }
    wcall(c, menu, 0x48, &[0, menu])?;
    let list = rd(c, this, ce::LIST);
    let selected = c.lbu(at(list, ce::LIST_SELECTED));
    let count = rd(c, this, ce::ITEM_COUNT);
    if (selected as i64) >= (count as i64) {
        let menu = rd(c, this, ce::WIDGET_4C);
        wcall(c, menu, 0x48, &[1, menu])?;
        let string = if rd(c, this, ce::EQUIP_MODE) == 1 {
            STR_HELP_908
        } else if rd(c, this, ce::CAN_SWITCH_MODE) == 0 {
            STR_HELP_8F0
        } else {
            STR_HELP_8D8
        };
        let hash = call(c, STR_HASH, &[string])?;
        let menu = rd(c, this, ce::WIDGET_4C);
        let value = call(c, UI_TEXT_SET_TEXT_ID, &[menu, hash])?;
        return Ok(Some(value));
    }
    let item_addr = sx((this as u32).wrapping_add((selected as u32) << 2));
    let item = rd(c, item_addr, ce::ITEMS);
    let flags = rd(c, item, ce::ITEM_FLAGS);
    let string;
    if flags & 0x20 != 0 {
        string = STR_HELP_920;
    } else if rd(c, this, ce::EQUIP_MODE) == 1 {
        let raw_price = c.lh(at(item, ce::ITEM_PRICE)) as i64;
        let price = if raw_price > 0 {
            sx((raw_price as i32).wrapping_mul(10) as u32) as i64
        } else {
            raw_price
        };
        let money = rd(c, this, ce::MONEY) as i64;
        string = if money < price {
            STR_HELP_958
        } else {
            STR_HELP_940
        };
    } else {
        let instance = call(c, BE_GET_INSTANCE, &[])?;
        let iface = call(c, BE_GET_INTERFACE, &[instance, 9])?;
        let user = c.lb(at(this, ce::USER_NUM));
        let char_id = rd(c, this, ce::CHAR_ID);
        call(c, GET_CHAR_PROFILE, &[iface, user, char_id])?;
        let list = rd(c, this, ce::LIST);
        let used = rd(c, this, ce::POINTS);
        let top = c.lbu(at(list, ce::LIST_TOP));
        let diff = sx((selected as u32).wrapping_sub(top as u32));
        let shifted = sx((diff as u32) << 2);
        let row_addr = sx((this as u32).wrapping_add(shifted as u32));
        let row_cost = rd(c, row_addr, ce::ROW_POINTS);
        let sum = sx((used as u32).wrapping_add(row_cost as u32));
        let budget = gpw(c, GP_EQUIP_BUDGET);
        string = if (budget as i64) < (sum as i64) {
            STR_HELP_988
        } else {
            STR_HELP_970
        };
    }
    let hash = call(c, STR_HASH, &[string])?;
    let menu = rd(c, this, ce::WIDGET_4C);
    call(c, UI_TEXT_SET_TEXT_ID, &[menu, hash])?;
    let menu = rd(c, this, ce::WIDGET_4C);
    let value = wcall(c, menu, 0x48, &[1, menu])?;
    Ok(Some(value))
}
option_adapter!(
    char_equip_update_help_text_a,
    char_equip_update_help_text,
    this = 0
);

// ---------------------------------------------------------------------------------------------
// cFEStateCharEquip_scrollRows (0x0019ad18).

/// `cFEStateCharEquip_scrollRows(this, delta)` (0x0019ad18): scrolls the item list by `delta`
/// rows: for a positive delta it moves the name/check widget pairs at `this+0x8c`/`this+0xa4`
/// forward and redraws the tail rows with `SetBuyRow`/`SetEquipRow`; for a negative delta it
/// walks the pairs at `this+0xa0`/`this+0xb8` backwards and redraws the first rows; zero
/// leaves the rows alone; a delta outside [-6, 6] refills the whole visible list. Answers the
/// last row call's `v0`, `1` for a zero delta, `6`/`c8^1` on the early exits, or `0` when the
/// list widget (`this+0x5c`) is absent.
pub fn char_equip_scroll_item_list(c: &mut Cpu, this: u64, delta: u64) -> R<u64> {
    let list = rd(c, this, ce::LIST);
    if list == 0 {
        return Ok(0);
    }
    let range = sx((delta as u32).wrapping_add(6));
    if range < 0xdu64 {
        if (delta as i64) >= 0 {
            if (delta as i64) <= 0 {
                return Ok(((delta as i64) < 6) as u64);
            }
            let mut s4 = delta;
            if (delta as i64) < 6 {
                let mut s1 = sx(at(this, ce::NAME_WIDGETS));
                let mut s0 = sx((this as u32)
                    .wrapping_add((delta as u32) << 2)
                    .wrapping_add(ce::NAME_WIDGETS));
                loop {
                    s4 = sx((s4 as u32).wrapping_add(1));
                    let widget = rd(c, s1, 0);
                    let arg1 = sx((rd(c, s0, 0) as u32).wrapping_add(0x1c));
                    let (receiver, target) = vslot(c, widget, ce::VTABLE, 0x58);
                    call(c, target, &[receiver, arg1, widget])?;
                    let text_src = rd(c, s0, 0);
                    let text = call(c, UI_TEXT_GET_ID, &[text_src])?;
                    let widget0 = rd(c, s1, 0);
                    call(c, UI_TEXT_SET_WIDE, &[widget0, text])?;
                    let widget2 = rd(c, s1, ce::WIDGET_INDEX);
                    let v1 = rd(c, s0, ce::WIDGET_INDEX);
                    s1 = sx((s1 as u32).wrapping_add(4));
                    let table = rd(c, widget2, ce::VTABLE) as u32;
                    s0 = sx((s0 as u32).wrapping_add(4));
                    let a1_raw = rd(c, v1, 0x14) as u32;
                    let delta_slot = c.lh(table.wrapping_add(0x48));
                    let a1 = (((a1_raw as i32) >> 6) & 1) as u64;
                    let target2 = c.lw(table.wrapping_add(0x4c)) as u32;
                    let receiver2 = sx((widget2 as u32).wrapping_add(delta_slot as u32));
                    call(c, target2, &[receiver2, a1, widget2])?;
                    if (s4 as i64) < 6 {
                        continue;
                    } else {
                        break;
                    }
                }
            }
            let mode_flip = rd(c, this, ce::EQUIP_MODE) ^ 1;
            let mut s0 = sx(6u32.wrapping_sub(delta as u32));
            if mode_flip != 0 {
                if !((s0 as i64) < 6) {
                    return Ok(6);
                }
                loop {
                    call(c, CE_SET_EQUIP_ROW, &[this, s0])?;
                    s0 = sx((s0 as u32).wrapping_add(1));
                    if (s0 as i64) < 6 {
                        continue;
                    } else {
                        return Ok(0);
                    }
                }
            } else {
                if !((s0 as i64) < 6) {
                    return Ok(6);
                }
                loop {
                    call(c, CE_SET_BUY_ROW, &[this, s0])?;
                    s0 = sx((s0 as u32).wrapping_add(1));
                    if (s0 as i64) < 6 {
                        continue;
                    } else {
                        return Ok(0);
                    }
                }
            }
        } else {
            let n = sx(0u32.wrapping_sub(delta as u32));
            let v0;
            if 5i64 < (n as i64) {
                v0 = rd(c, this, ce::EQUIP_MODE);
            } else {
                let mut s5 = 5u64;
                let mut s1 = sx(at(this, 0xa0));
                let mut s0 = sx((this as u32)
                    .wrapping_add((delta as u32) << 2)
                    .wrapping_add(0xa0));
                loop {
                    s5 = sx((s5 as u32).wrapping_sub(1));
                    let widget = rd(c, s1, 0);
                    let arg1 = sx((rd(c, s0, 0) as u32).wrapping_add(0x1c));
                    let (receiver, target) = vslot(c, widget, ce::VTABLE, 0x58);
                    call(c, target, &[receiver, arg1, widget])?;
                    let text_src = rd(c, s0, 0);
                    let text = call(c, UI_TEXT_GET_ID, &[text_src])?;
                    let widget0 = rd(c, s1, 0);
                    call(c, UI_TEXT_SET_WIDE, &[widget0, text])?;
                    let widget2 = rd(c, s1, ce::WIDGET_INDEX);
                    let v1 = rd(c, s0, ce::WIDGET_INDEX);
                    s1 = sx((s1 as u32).wrapping_sub(4));
                    let table = rd(c, widget2, ce::VTABLE) as u32;
                    s0 = sx((s0 as u32).wrapping_sub(4));
                    let a1_raw = rd(c, v1, 0x14) as u32;
                    let delta_slot = c.lh(table.wrapping_add(0x48));
                    let a1 = (((a1_raw as i32) >> 6) & 1) as u64;
                    let target2 = c.lw(table.wrapping_add(0x4c)) as u32;
                    let receiver2 = sx((widget2 as u32).wrapping_add(delta_slot as u32));
                    call(c, target2, &[receiver2, a1, widget2])?;
                    if (s5 as i64) < (n as i64) {
                        v0 = rd(c, this, ce::EQUIP_MODE);
                        break;
                    }
                }
            }
            let flipped = v0 ^ 1;
            if flipped != 0 {
                if (n as i64) <= 0 {
                    return Ok(flipped);
                }
                let mut s0 = 0u64;
                loop {
                    call(c, CE_SET_EQUIP_ROW, &[this, s0])?;
                    s0 = sx((s0 as u32).wrapping_add(1));
                    if (s0 as i64) < (n as i64) {
                        continue;
                    } else {
                        return Ok(0);
                    }
                }
            } else {
                if (n as i64) <= 0 {
                    return Ok(0);
                }
                let mut s0 = 0u64;
                loop {
                    call(c, CE_SET_BUY_ROW, &[this, s0])?;
                    s0 = sx((s0 as u32).wrapping_add(1));
                    if (s0 as i64) < (n as i64) {
                        continue;
                    } else {
                        return Ok(0);
                    }
                }
            }
        }
    } else if rd(c, this, ce::EQUIP_MODE) == 1 {
        call(c, CE_FILL_BUY_ROWS, &[this])
    } else {
        call(c, CE_FILL_EQUIP_ROWS, &[this])
    }
}
value_adapter!(
    char_equip_scroll_item_list_a,
    char_equip_scroll_item_list,
    this = 0,
    delta = 1
);

// ---------------------------------------------------------------------------------------------
// cFEStateCharEquip_onWidgetCreate (0x00199458).

/// The three help-widget hashes (`0x4a1460`, `0x4a1910`, `0x4a1918`): bind the widget at
/// `this+0x54` and answer the can-switch flag when set, else hide the widget.
fn char_equip_widget_54(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let can_switch = rd(c, this, ce::CAN_SWITCH_MODE);
    wr(c, this, ce::WIDGET_54, widget);
    if can_switch != 0 {
        return Ok(can_switch);
    }
    wcall(c, widget, 0x48, &[0])
}

/// `cFEStateCharEquip_onWidgetCreate(this, widget)` (0x00199458): binds the created widget to
/// the slot selected by the hash of its name (`widget+0x38`), sets its text/visibility, and
/// falls back to a six-entry name/check table loop (`this+0x8c`, `this+0xa4`) that also stores
/// the row index in `widget+0x18` and draws the row or hides the widget when the row is out of
/// range. Answers the last call's `v0`, the hashed name for two slots, or 0 when nothing
/// matched.
pub fn char_equip_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let name_hash = rd(c, widget, ce::NAME_HASH);
    if name_hash == call(c, STR_HASH, &[0x0046_07f8])? {
        let mode = rd(c, this, ce::EQUIP_MODE);
        wr(c, this, ce::WIDGET_48, widget);
        let hash = if mode == 1 {
            call(c, STR_HASH, &[0x0046_0810])?
        } else {
            call(c, STR_HASH, &[0x0046_0820])?
        };
        let w = rd(c, this, ce::WIDGET_48);
        return call(c, UI_TEXT_SET_TEXT_ID, &[w, hash]);
    }
    if name_hash == call(c, STR_HASH, &[0x0046_0488])? {
        wr(c, this, ce::WIDGET_4C, widget);
        return wcall(c, widget, 0x48, &[0]);
    }
    if name_hash == call(c, STR_HASH, &[0x004a_1458])? {
        let can_switch = rd(c, this, ce::CAN_SWITCH_MODE);
        wr(c, this, ce::WIDGET_50, widget);
        if can_switch == 0 {
            return wcall(c, widget, 0x48, &[0]);
        }
        let hash = if rd(c, this, ce::EQUIP_MODE) == 1 {
            call(c, STR_HASH, &[0x0046_0820])?
        } else {
            call(c, STR_HASH, &[0x0046_0810])?
        };
        let w = rd(c, this, ce::WIDGET_50);
        return call(c, UI_TEXT_SET_TEXT_ID, &[w, hash]);
    }
    if name_hash == call(c, STR_HASH, &[0x004a_1460])? {
        return char_equip_widget_54(c, this, widget);
    }
    if name_hash == call(c, STR_HASH, &[0x004a_1910])? {
        return char_equip_widget_54(c, this, widget);
    }
    if name_hash == call(c, STR_HASH, &[0x004a_1918])? {
        return char_equip_widget_54(c, this, widget);
    }
    if name_hash == call(c, STR_HASH, &[0x004a_1920])? {
        wr(c, this, ce::WIDGET_58, widget);
        let category = gpw(c, GP_CATEGORY);
        return call(c, CE_SET_CATEGORY_TITLE, &[this, category]);
    }
    if name_hash == call(c, STR_HASH, &[0x0046_0830])? {
        let count = c.lbu(at(this, ce::ITEM_COUNT));
        wr(c, this, ce::WIDGET_5C, widget);
        return call(c, UI_MENU_SET_SCROLLABLE, &[widget, count]);
    }
    if name_hash == call(c, STR_HASH, &[0x0046_0840])? {
        let mode = rd(c, this, ce::EQUIP_MODE);
        wr(c, this, ce::WIDGET_60, widget);
        if mode == 1 {
            return Ok(0);
        }
        return wcall(c, widget, 0x48, &[0]);
    }
    if name_hash == call(c, STR_HASH, &[0x004a_1928])? {
        wr(c, this, ce::WIDGET_64, widget);
        return call(c, CE_UPDATE_MONEY_TEXT, &[this]);
    }
    if name_hash == call(c, STR_HASH, &[0x004a_1930])? {
        wr(c, this, ce::WIDGET_68, widget);
        return call(c, UI_TEXT_SET_STRING, &[widget, STR_WIDGET_TEXT]);
    }
    if name_hash == call(c, STR_HASH, &[0x004a_1938])? {
        wr(c, this, ce::WIDGET_84, widget);
        return Ok(name_hash);
    }
    if name_hash == call(c, STR_HASH, &[0x0046_0850])? {
        wr(c, this, ce::WIDGET_6C, widget);
        return wcall(c, widget, 0x48, &[0]);
    }
    if name_hash == call(c, STR_HASH, &[0x004a_1940])? {
        wr(c, this, ce::WIDGET_70, widget);
        return wcall(c, widget, 0x48, &[0]);
    }
    if name_hash == call(c, STR_HASH, &[0x0046_0860])? {
        wr(c, this, ce::WIDGET_74, widget);
        return wcall(c, widget, 0x48, &[0]);
    }
    if name_hash == call(c, STR_HASH, &[0x0046_0870])? {
        wr(c, this, ce::WIDGET_78, widget);
        return Ok(name_hash);
    }
    if name_hash == call(c, STR_HASH, &[0x0046_0880])? {
        wr(c, this, ce::WIDGET_80, widget);
        return wcall(c, widget, 0x48, &[0]);
    }
    if name_hash == call(c, STR_HASH, &[0x004a_1948])? {
        wr(c, this, ce::WIDGET_7C, widget);
        return call(c, UI_TEXT_SET_STRING, &[widget, STR_WIDGET_TEXT]);
    }
    if name_hash == call(c, STR_HASH, &[0x0046_0890])? {
        wr(c, this, ce::WIDGET_88, widget);
        return wcall(c, widget, 0x48, &[0]);
    }
    let mut s2 = sx(at(this, ce::NAME_WIDGETS));
    for i in 0..6u32 {
        let name_ptr = rd(c, sx(WIDGET_NAME_TABLE.wrapping_add(i * 4)), 0);
        if name_hash == call(c, STR_HASH, &[name_ptr])? {
            wr(c, s2, 0, widget);
            wr(c, widget, ce::WIDGET_INDEX, i as u64);
            if (i as i64) < (rd(c, this, ce::ITEM_COUNT) as i64) {
                if rd(c, this, ce::EQUIP_MODE) == 1 {
                    return call(c, CE_SET_BUY_ROW, &[this, i as u64]);
                }
                return call(c, CE_SET_EQUIP_ROW, &[this, i as u64]);
            }
            let w = rd(c, s2, 0);
            return wcall(c, w, 0x48, &[0]);
        }
        let check_ptr = rd(c, sx(WIDGET_CHECK_TABLE.wrapping_add(i * 4)), 0);
        if name_hash == call(c, STR_HASH, &[check_ptr])? {
            let check_slot = sx((this as u32)
                .wrapping_add(ce::CHECK_WIDGETS)
                .wrapping_add(i * 4));
            wr(c, check_slot, 0, widget);
            if (i as i64) < (rd(c, this, ce::ITEM_COUNT) as i64) {
                if rd(c, this, ce::EQUIP_MODE) == 1 {
                    return call(c, CE_SET_BUY_ROW, &[this, i as u64]);
                }
                return call(c, CE_SET_EQUIP_ROW, &[this, i as u64]);
            }
            let w = rd(c, check_slot, 0);
            return wcall(c, w, 0x48, &[0]);
        }
        s2 = sx((s2 as u32).wrapping_add(4));
    }
    Ok(0)
}
value_adapter!(
    char_equip_on_widget_created_a,
    char_equip_on_widget_created,
    this = 0,
    widget = 1
);

// ---------------------------------------------------------------------------------------------
// OVScreenSaveRecords_OnWidgetAction (0x001ff3b0).

/// The action-6 (`save`) path: requires `this+0x1a8` clear, maps the current state (`0`, `1`,
/// `2` show the save options through the manager's `+0x748` table; any other value skips it),
/// marks the state saved (`+0x1e4 = 1`, `+0x1c0 = 6`) and answers 6 (or the early field values).
fn save_records_action6(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let manager = call(c, MC_MANAGER_GET, &[app])?;
    let field_1a8 = rd(c, this, 0x1a8);
    if field_1a8 == 1 {
        return Ok(1);
    }
    let state = rd(c, this, 0x1c0);
    if state == 6 {
        return Ok(field_1a8);
    }
    wr(c, this, 0x1e4, 1);
    if state == 0 || state == 1 || state == 2 {
        let table = rd(c, manager, 0x748);
        let delta = c.lh(at(table, 8));
        let target = c.lw(at(table, 0xc)) as u32;
        let receiver = sx((manager as u32).wrapping_add(delta as u32));
        call(c, target, &[receiver, 0, manager])?;
    }
    wr(c, this, 0x1c0, 6);
    Ok(6)
}

/// `OVScreenSaveRecords_OnWidgetAction(this, widget, action)` (0x001ff3b0): the save-options
/// screen's widget action: action 5 opens the save manager (`this+0x214 == 3`), action 6
/// marks the record saved (manager `+0x748` table), action 7 saves/overwrites through the
/// manager's card interface (`manager+0x434` slots 0x1b0/0x218) and its `+0x748` table; other
/// actions answer 5 (0..4) or 7 (>= 7). Answers the last call's `v0`, or leaves `v0` untouched
/// when the widget is null; the `this+0x1a8` guard answers its own value.
pub fn ov_screen_save_records_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    let guard = rd(c, this, 0x1a8);
    if guard != 0 {
        return Ok(Some(guard));
    }
    if action == 6 {
        return save_records_action6(c, this).map(Some);
    }
    if action < 7 {
        if action == 5 {
            let state = rd(c, this, 0x1c0);
            if state == 6 {
                return Ok(Some(6));
            }
            let app = gpw(c, GP_APP);
            let manager = call(c, MC_MANAGER_GET, &[app])?;
            let status = rd(c, this, 0x214);
            if status != 3 {
                return Ok(Some(3));
            }
            let slot = rd(c, widget, ce::WIDGET_INDEX);
            wr(c, this, 0x1c4, slot);
            wr(c, manager, 0xf8, slot);
            wr(c, this, 0x1a8, 1);
            let result = call(c, SAVE_OPTIONS_CALL, &[manager, 2, u64::MAX])?;
            wr(c, this, 0x1c0, status);
            wr(c, this, 0x1a8, 1);
            wr(c, this, 0x1dc, 1);
            return Ok(Some(result));
        }
        return Ok(Some(5));
    }
    if action == 7 {
        let state = rd(c, this, 0x1c0);
        if state == 6 {
            return Ok(Some(6));
        }
        let app = gpw(c, GP_APP);
        let manager = call(c, MC_MANAGER_GET, &[app])?;
        let object = rd(c, manager, 0x434);
        let a1 = rd(c, manager, 0x428);
        let table = rd(c, object, 0) as u32;
        let delta = c.lh(table.wrapping_add(0x1b0));
        let target = c.lw(table.wrapping_add(0x1b4)) as u32;
        let receiver = sx((object as u32).wrapping_add(delta as u32));
        let first = call(c, target, &[receiver, a1, object])?;
        if first == 0 {
            return Ok(Some(0));
        }
        let slot = rd(c, widget, ce::WIDGET_INDEX);
        wr(c, this, 0x1c4, slot);
        wr(c, manager, 0xf8, slot);
        let mode = rd(c, this, 0x1c0);
        if mode != 1 {
            return Ok(Some(slot));
        }
        let object = rd(c, manager, 0x434);
        let a1 = rd(c, this, 0x1c4);
        let table = rd(c, object, 0) as u32;
        let delta = c.lh(table.wrapping_add(0x218));
        let target = c.lw(table.wrapping_add(0x21c)) as u32;
        let receiver = sx((object as u32).wrapping_add(delta as u32));
        let second = call(c, target, &[receiver, a1, object])?;
        if second == 0 {
            return Ok(Some(4));
        }
        wr(c, this, 0x1a8, mode);
        wr(c, this, 0x1c0, 4);
        call(c, SAVE_OPTIONS_CALL_2, &[manager, 0])?;
        let table = rd(c, manager, 0x748);
        let delta = c.lh(at(table, 8));
        let target = c.lw(at(table, 0xc)) as u32;
        let receiver = sx((manager as u32).wrapping_add(delta as u32));
        return call(c, target, &[receiver, 0x18]).map(Some);
    }
    Ok(Some(7))
}
option_adapter!(
    ov_screen_save_records_on_widget_action_a,
    ov_screen_save_records_on_widget_action,
    this = 0,
    widget = 1,
    action = 2
);

/// Authored adapters, installed by tests only (address, adapter, name).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_9458,
        char_equip_on_widget_created_a,
        "cFEStateCharEquip_OnWidgetCreated",
    ),
    (
        0x0019_a798,
        char_equip_update_help_text_a,
        "cFEStateCharEquip_UpdateHelpText",
    ),
    (
        0x0019_ad18,
        char_equip_scroll_item_list_a,
        "cFEStateCharEquip_ScrollItemList",
    ),
    (
        0x001f_f3b0,
        ov_screen_save_records_on_widget_action_a,
        "OVScreenSaveRecords_OnWidgetAction",
    ),
];

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
pub const TYPED: &[(u32, GuestFn, &'static str)] = &[
    (
        0x001f_f3b0,
        ov_screen_save_records_on_widget_action_a,
        "OVScreenSaveRecords_OnWidgetAction",
    ),
    (
        0x0019_9458,
        char_equip_on_widget_created_a,
        "cFEStateCharEquip_OnWidgetCreated",
    ),
    (
        0x0019_a798,
        char_equip_update_help_text_a,
        "cFEStateCharEquip_UpdateHelpText",
    ),
    (
        0x0019_ad18,
        char_equip_scroll_item_list_a,
        "cFEStateCharEquip_ScrollItemList",
    ),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin (the old body), with the callees
// faked at their override slots (a gated fake per callee) and the virtual methods answered by
// the `miss` hook. Fixture range 0x018c0000..0x018cf000 (control words, state/manager/widget
// objects, vtables, text), gate word 0x018cf000, magic 0x4e313904.
#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, GAME_GP};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};
    use std::ptr::addr_of_mut;

    const DATA: u32 = 0x018c_0000;
    const GATE: u32 = 0x018c_f000;
    const MAGIC: u32 = 0x4e31_3904;
    const SEED: u32 = DATA;
    const COUNT: u32 = DATA + 4;
    const RESULT: u32 = DATA + 8;
    const ANS1: u32 = DATA + 0x10;
    const ANS2: u32 = DATA + 0x14;
    const AREA: u32 = DATA + 0x1000;

    const THIS: u32 = AREA;
    const WIDGET: u32 = AREA + 0x1000;
    const WIDGET2: u32 = AREA + 0x1100;
    const ITEM: u32 = AREA + 0x1200;
    const PROFILE: u32 = AREA + 0x1300;
    const LIST: u32 = AREA + 0x1700;
    const MANAGER: u32 = AREA + 0x1800;
    const OBJECT: u32 = AREA + 0x2800;
    const IFACE: u32 = AREA + 0x2900;
    const APP: u32 = AREA + 0x2a00;
    const WIDGET_POOL: u32 = AREA + 0x3000;
    const VTD: u32 = AREA + 0x5000;
    const VT_MANAGER: u32 = AREA + 0x5800;
    const VT_OBJECT: u32 = AREA + 0x5900;
    const TEXT: u32 = AREA + 0x6000;

    const V_MANAGER_CALL: u32 = fakes::FAKE + 0x200;
    const V_OBJECT_FIRST: u32 = fakes::FAKE + 0x300;
    const V_OBJECT_SECOND: u32 = fakes::FAKE + 0x400;

    /// A deterministic hash of an address, standing in for `StrHash` (the old body only passes
    /// constant or table-string addresses). The fixture uses the same function to choose the
    /// widget hash that selects a branch.
    fn str_hash_answer(address: u32) -> u64 {
        let h = address.wrapping_mul(0x9e37_79b1) ^ 0x5bd1_e995;
        sx(h)
    }

    fn widget(k: u32) -> u32 {
        WIDGET_POOL + 0x100 * (k % 16)
    }

    fn put_hash(c: &mut Cpu, hash: u64) {
        c.bus.write32(WIDGET + ce::NAME_HASH, hash as u32);
    }

    fn jw(c: &mut Cpu, n: u32, i: u32, value: u32) {
        c.bus.write32(AREA + 0x7000 + 0x80 * n + 4 * i, value);
    }

    /// The callee answers (over the deterministic boundary answer, which is only used for the
    /// call log).
    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        let n = c.bus.read32(COUNT);
        assert!(n < 512, "unbounded front-end fixture");
        c.bus.write32(COUNT, n + 1);
        fakes::fake_call(c, target);
        let seed = c.bus.read32(SEED);
        let value: u64 = match target {
            STR_HASH => str_hash_answer(a0 as u32),
            BE_GET_INSTANCE => sx(IFACE),
            BE_GET_INTERFACE => sx(IFACE),
            GET_CHAR_PROFILE => sx(PROFILE),
            MC_MANAGER_GET => sx(MANAGER),
            UI_TEXT_GET_ID => sx(TEXT),
            SAVE_OPTIONS_CALL => sx(0x500 + (seed & 0xff)),
            SAVE_OPTIONS_CALL_2 => sx(0x600 + (seed & 0xff)),
            V_OBJECT_FIRST => {
                if c.bus.read32(ANS1) != 0 {
                    1
                } else {
                    0
                }
            }
            V_OBJECT_SECOND => {
                if c.bus.read32(ANS2) != 0 {
                    1
                } else {
                    0
                }
            }
            V_MANAGER_CALL => sx(0x700 + (seed & 0xff)),
            _ => sx(0x1000 + ((seed.wrapping_mul(37).wrapping_add(n.wrapping_mul(13))) & 0xffff)),
        };
        c.g[V0][0] = value;
        jw(c, n.min(7), 0, target);
        jw(c, n.min(7), 1, value as u32);
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    macro_rules! fake_slots {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$module::$old);
                    }
                    fake(c, $target);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(
                    addr_of_mut!(ee::$module::$slot), $name, fakes::prev_cell($name),
                );)*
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
            fake_0014ad28,
            s01,
            OVERRIDE_0014AD28,
            f_0014ad28__generated,
            0x0014_ad28
        ),
        (
            fake_00317670,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_003a1000,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            0x003a_1000
        ),
        (
            fake_003a0c28,
            s13,
            OVERRIDE_003A0C28,
            f_003a0c28__generated,
            0x003a_0c28
        ),
        (
            fake_003a0c50,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            fake_003a0e90,
            s13,
            OVERRIDE_003A0E90,
            f_003a0e90__generated,
            0x003a_0e90
        ),
        (
            fake_0039b760,
            s13,
            OVERRIDE_0039B760,
            f_0039b760__generated,
            0x0039_b760
        ),
        (
            fake_0019bbe0,
            s03,
            OVERRIDE_0019BBE0,
            f_0019bbe0__generated,
            0x0019_bbe0
        ),
        (
            fake_0019bba0,
            s03,
            OVERRIDE_0019BBA0,
            f_0019bba0__generated,
            0x0019_bba0
        ),
        (
            fake_0019ba60,
            s03,
            OVERRIDE_0019BA60,
            f_0019ba60__generated,
            0x0019_ba60
        ),
        (
            fake_0019b7e0,
            s03,
            OVERRIDE_0019B7E0,
            f_0019b7e0__generated,
            0x0019_b7e0
        ),
        (
            fake_0019b598,
            s03,
            OVERRIDE_0019B598,
            f_0019b598__generated,
            0x0019_b598
        ),
        (
            fake_0019b518,
            s03,
            OVERRIDE_0019B518,
            f_0019b518__generated,
            0x0019_b518
        ),
        (
            fake_00227f80,
            s05,
            OVERRIDE_00227F80,
            f_00227f80__generated,
            0x0022_7f80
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
    );

    fn fill_widget_vtable(c: &mut Cpu, seed: u32) {
        for off in (0..0x800u32).step_by(8) {
            let delta = (((seed.wrapping_add(off)) % 4) * 4) as u16;
            c.bus.write16(VTD + off, delta);
            c.bus.write32(VTD + off + 4, fakes::FAKE + 0x1000 + off);
        }
    }

    /// The shared machine: the game image (real name tables/strings), the fixture objects
    /// (zeroed), the generic vtables, the object graph and scrambled argument lanes.
    fn base_setup(c: &mut Cpu, seed: u32, entry: u32) -> difftest::Rng {
        let mut rng = fakes::machine(c, seed, 0x4e31_3904_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SEED, seed);
        c.bus.write32(COUNT, 0);
        for address in (AREA..GATE).step_by(4) {
            c.bus.write32(address, 0);
        }
        c.pc = entry;
        fill_widget_vtable(c, seed);
        for k in 0..16 {
            c.bus.write32(widget(k) + ce::VTABLE, VTD);
            let word = 0x40 * (k % 3) + (seed & 0x3f);
            c.bus.write32(widget(k) + 0x14, word);
        }
        c.bus.write32(WIDGET + ce::VTABLE, VTD);
        c.bus.write32(WIDGET2 + ce::VTABLE, VTD);
        c.bus.write32(OBJECT, VT_OBJECT);
        c.bus.write16(VT_OBJECT + 0x1b0, 8);
        c.bus.write32(VT_OBJECT + 0x1b4, V_OBJECT_FIRST);
        c.bus.write16(VT_OBJECT + 0x218, 12);
        c.bus.write32(VT_OBJECT + 0x21c, V_OBJECT_SECOND);
        c.bus.write16(VT_MANAGER + 0x8, 4);
        c.bus.write32(VT_MANAGER + 0xc, V_MANAGER_CALL);
        c.bus.write32(MANAGER + 0x748, VT_MANAGER);
        c.bus.write32(MANAGER + 0x434, OBJECT);
        c.bus
            .write32(MANAGER + 0x428, 0x1234_0000 + (seed & 0xffff));
        c.bus.write32(GAME_GP.wrapping_sub(0x848), APP);
        c.bus
            .write32(GAME_GP.wrapping_sub(0x1f20), 0x200 + (seed & 0x3f));
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(WIDGET);
        c.g[A2][0] = random.rotate_left(17);
        c.g[A3][0] = random.rotate_left(33);
        c.g[V0][0] = 0x1234_5678;
        rng
    }

    // -----------------------------------------------------------------------------------------
    // cFEStateCharEquip_updateHelpText boundary.
    // Branches: menu null; out-of-range selection with c8 == 1 / c8 != 1 & ae4 == 0 / c8 != 1
    // & ae4 != 0; in-range item with flag 0x20; item without flag with c8 == 1 and a positive
    // price below/above the money (and a non-positive price); item without flag with c8 != 1
    // through GetInstance/GetInterface/GetCharProfile with budget below/above the row cost and
    // a negative/non-negative profile index; every call's unwind is not exercised (no awaits).

    #[test]
    fn char_equip_update_help_text_boundary() {
        fn old(c: &mut Cpu) {
            ee::s03::f_0019a798__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new(c: &mut Cpu) {
            char_equip_update_help_text_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        let setup = |c: &mut Cpu, seed: u32| {
            let _ = base_setup(c, seed, 0x0019_a798);
            c.g[A0][0] = sx(THIS);
            let case = seed % 16;
            let selected: u32 = match case {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 1,
                5 => 2,
                6 => 3,
                7 => 4,
                8 => 1,
                9 => 2,
                10 => 3,
                11 => 4,
                12 => 1,
                13 => 2,
                14 => 3,
                _ => 5,
            };
            let count: u32 = match case {
                1 | 2 | 3 => 0,        // out of range (selected >= 0)
                4 | 5 | 6 => selected, // out of range (equal)
                _ => selected + 2,     // in range
            };
            if case != 0 {
                c.bus.write32(THIS + ce::WIDGET_4C, WIDGET2);
            }
            c.bus.write32(THIS + ce::LIST, LIST);
            c.bus.write8(LIST + ce::LIST_SELECTED, selected as u8);
            let top = if seed % 2 == 0 { 0 } else { 1 };
            c.bus.write8(LIST + ce::LIST_TOP, top);
            c.bus.write32(THIS + ce::ITEM_COUNT, count);
            c.bus.write32(THIS + ce::USER_NUM, (seed % 7) as u32);
            c.bus.write32(THIS + ce::CHAR_ID, 0x100 + (seed & 0x3f));
            c.bus.write32(THIS + ce::ITEMS + 4 * selected, ITEM);
            c.bus.write16(ITEM + 0x04, (seed % 3) as u16);
            // Item flags: flag 0x20 in cases 7 and 8; otherwise clear.
            c.bus.write32(
                ITEM + ce::ITEM_FLAGS,
                if case == 7 || case == 8 { 0x20 } else { 0 },
            );
            // Price: positive in some cases, zero/negative in others.
            let price: i16 = match case {
                9 => 0,
                10 => -5,
                11 => 25,
                _ => 100,
            };
            c.bus.write16(ITEM + ce::ITEM_PRICE, price as u16);
            let mode: u32 = match case {
                0 => 0,
                1 | 4 | 8 | 9 | 10 | 11 => 1,
                2 | 5 | 6 | 7 | 13 => 2,
                3 | 12 | 14 => 0,
                _ => 1,
            };
            c.bus.write32(THIS + ce::EQUIP_MODE, mode);
            c.bus.write32(
                THIS + ce::CAN_SWITCH_MODE,
                if case % 3 == 0 { 0 } else { 1 },
            );
            // Money / points and the row cost / budget.
            let money: u32 = match case {
                9 => 0,
                10 => 0,
                11 => 200,
                4 => 100,
                5 => 5000,
                15 => 5000,
                _ => 500,
            };
            c.bus.write32(THIS + ce::MONEY, money);
            c.bus.write32(THIS + ce::POINTS, 100);
            for row in 0..8u32 {
                c.bus
                    .write32(THIS + ce::ROW_POINTS + 4 * row, 10 + 20 * row);
            }
            let budget: u32 = match case {
                12 => 50,
                13 => 0xffff_ffff,
                14 => 1000,
                _ => 500,
            };
            c.bus.write32(GAME_GP.wrapping_sub(0x1818), budget);
            // Profile entry: table at profile+0x288, entry at profile+0x290+index*4.
            c.bus.write32(PROFILE + 0x288, PROFILE + 0x300);
            let index: i16 = match case {
                12 => -1,
                13 => 0,
                14 => 1,
                _ => 0,
            };
            for k in 0..8u32 {
                c.bus.write16(
                    PROFILE + 0x300 + 2 * k,
                    if k == (seed % 3) { index as u16 } else { 0 },
                );
            }
            c.bus.write16(PROFILE + 0x290 + 4, 4);
            c.bus.write16(PROFILE + 0x294, 0);
        };
        fakes::boundary_mapped(old, new, 64, &setup, keep, &[]);
    }

    fn keep(_c: &mut Cpu, _call: &[u64; 7]) -> fakes::Map {
        fakes::Map::Keep
    }

    // -----------------------------------------------------------------------------------------
    // cFEStateCharEquip_scrollRows boundary.
    // Branches: no list widget; delta outside [-6, 6] (fill equip/buy rows); delta 0; positive
    // delta 1..5 (widget loop and tail rows, both modes), 6 (tail only); negative delta -1..-5
    // (widget loop and head rows, both modes), -6 (head rows only); non-canonical upper words
    // on delta (positive and negative whole-register comparisons); a wide negative delta whose
    // low word is zero (the n == 0 early exit returns c8^1 / 0).

    #[test]
    fn char_equip_scroll_item_list_boundary() {
        fn old(c: &mut Cpu) {
            ee::s03::f_0019ad18__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new(c: &mut Cpu) {
            char_equip_scroll_item_list_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        let setup = |c: &mut Cpu, seed: u32| {
            let _ = base_setup(c, seed, 0x0019_ad18);
            c.g[A0][0] = sx(THIS);
            let case = seed % 26;
            let (delta, mode, has_list): (u64, u32, bool) = match case {
                0 => ((-6i64) as u64, 0, true),
                1 => ((-5i64) as u64, 1, true),
                2 => ((-4i64) as u64, 2, true),
                3 => ((-3i64) as u64, 0, true),
                4 => ((-2i64) as u64, 1, true),
                5 => ((-1i64) as u64, 2, true),
                6 => (0, 0, true),
                7 => (0, 1, true),
                8 => (1, 0, true),
                9 => (1, 1, true),
                10 => (2, 1, true),
                11 => (3, 0, true),
                12 => (4, 2, true),
                13 => (5, 1, true),
                14 => (6, 0, true),
                15 => (6, 1, true),
                16 => (7, 0, true),
                17 => (7, 1, true),
                18 => ((-7i64) as u64, 1, true),
                19 => (0x1_0000_0001, 1, true),
                20 => (0xffff_ffff_0000_0000, 0, true),
                21 => (0xffff_ffff_0000_0000, 1, true),
                22 => (0x1_0000_0006, 0, true),
                24 => (0x1_ffff_ffff, 0, true),
                25 => (0x1_ffff_ffff, 1, true),
                _ => (1, 0, false),
            };
            c.g[A1][0] = delta;
            c.bus
                .write32(THIS + ce::LIST, if has_list { LIST } else { 0 });
            c.bus.write32(THIS + ce::EQUIP_MODE, mode);
            for k in 0..6u32 {
                c.bus.write32(THIS + ce::NAME_WIDGETS + 4 * k, widget(k));
                c.bus
                    .write32(THIS + ce::CHECK_WIDGETS + 4 * k, widget(k + 6));
            }
        };
        fakes::boundary_mapped(old, new, 104, &setup, keep, &[]);
    }

    // -----------------------------------------------------------------------------------------
    // cFEStateCharEquip_onWidgetCreate boundary.
    // Branches: every name hash (0x4607f8 with both modes, 0x460488, 0x4a1458 with ae4 zero
    // and set and both modes, 0x4a1460/0x4a1910/0x4a1918 with ae4 zero and set, 0x4a1920,
    // 0x460830, 0x460840 with both modes, 0x4a1928, 0x4a1930, 0x4a1938, 0x460850, 0x4a1940,
    // 0x460860, 0x460870, 0x460880, 0x4a1948, 0x460890); the six-entry loop name and check
    // matches for in-range and out-of-range rows in both modes, and no match.

    #[test]
    fn char_equip_on_widget_created_boundary() {
        fn old(c: &mut Cpu) {
            ee::s03::f_00199458__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new(c: &mut Cpu) {
            char_equip_on_widget_created_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        let setup = |c: &mut Cpu, seed: u32| {
            let _ = base_setup(c, seed, 0x0019_9458);
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(WIDGET);
            c.bus.write32(THIS + ce::ITEM_COUNT, 6);
            c.bus.write32(THIS + ce::CAN_SWITCH_MODE, 0);
            c.bus.write32(THIS + ce::EQUIP_MODE, 0);
            let case = seed % 40;
            let (hash, mode, ae4, count): (u64, u32, u32, u32) = match case {
                0 => (str_hash_answer(0x0046_07f8), 1, 0, 6),
                1 => (str_hash_answer(0x0046_07f8), 0, 0, 6),
                2 => (str_hash_answer(0x0046_0488), 0, 0, 6),
                3 => (str_hash_answer(0x004a_1458), 0, 0, 6),
                4 => (str_hash_answer(0x004a_1458), 1, 3, 6),
                5 => (str_hash_answer(0x004a_1458), 2, 3, 6),
                6 => (str_hash_answer(0x004a_1460), 0, 4, 6),
                7 => (str_hash_answer(0x004a_1460), 0, 0, 6),
                8 => (str_hash_answer(0x004a_1910), 0, 5, 6),
                9 => (str_hash_answer(0x004a_1910), 1, 0, 6),
                10 => (str_hash_answer(0x004a_1918), 2, 2, 6),
                11 => (str_hash_answer(0x004a_1918), 0, 0, 6),
                12 => (str_hash_answer(0x004a_1920), 0, 0, 6),
                13 => (str_hash_answer(0x0046_0830), 0, 0, 3),
                14 => (str_hash_answer(0x0046_0840), 1, 0, 6),
                15 => (str_hash_answer(0x0046_0840), 0, 0, 6),
                16 => (str_hash_answer(0x004a_1928), 0, 0, 6),
                17 => (str_hash_answer(0x004a_1930), 0, 0, 6),
                18 => (str_hash_answer(0x004a_1938), 0, 0, 6),
                19 => (str_hash_answer(0x0046_0850), 0, 0, 6),
                20 => (str_hash_answer(0x004a_1940), 0, 0, 6),
                21 => (str_hash_answer(0x0046_0860), 0, 0, 6),
                22 => (str_hash_answer(0x0046_0870), 0, 0, 6),
                23 => (str_hash_answer(0x0046_0880), 0, 0, 6),
                24 => (str_hash_answer(0x004a_1948), 0, 0, 6),
                25 => (str_hash_answer(0x0046_0890), 0, 0, 6),
                26 => (loop_hash(c, 0), 1, 0, 6),
                27 => (loop_hash(c, 2), 0, 0, 6),
                28 => (loop_hash(c, 5), 1, 0, 0),
                29 => (check_hash(c, 0), 1, 0, 6),
                30 => (check_hash(c, 3), 0, 0, 6),
                31 => (str_hash_answer(0xdead_beef), 0, 0, 6),
                32 => (check_hash(c, 5), 2, 0, 0),
                33 => (loop_hash(c, 1), 0, 0, 0),
                34 => (check_hash(c, 2), 1, 0, 6),
                35 => (str_hash_answer(0x0046_07f8), 1, 5, 0),
                36 => (str_hash_answer(0x004a_1458), 1, 5, 0),
                37 => (str_hash_answer(0x004a_1920), 1, 0, 0),
                38 => (str_hash_answer(0x0046_0830), 1, 0, 0),
                _ => (str_hash_answer(0x0046_07f8), 2, 0, 6),
            };
            put_hash(c, hash);
            c.bus.write32(THIS + ce::EQUIP_MODE, mode);
            c.bus.write32(THIS + ce::CAN_SWITCH_MODE, ae4);
            c.bus.write32(THIS + ce::ITEM_COUNT, count);
            c.bus.write32(WIDGET + ce::WIDGET_INDEX, 0x77);
            c.bus.write32(THIS + ce::NAME_WIDGETS, widget(1));
            c.bus.write32(THIS + ce::CHECK_WIDGETS, widget(2));
        };
        fakes::boundary_mapped(old, new, 160, &setup, keep, &[]);
    }

    fn loop_hash(c: &mut Cpu, i: u32) -> u64 {
        let ptr = c.bus.read32(WIDGET_NAME_TABLE + 4 * i);
        str_hash_answer(ptr)
    }

    fn check_hash(c: &mut Cpu, i: u32) -> u64 {
        let ptr = c.bus.read32(WIDGET_CHECK_TABLE + 4 * i);
        str_hash_answer(ptr)
    }

    // -----------------------------------------------------------------------------------------
    // OVScreenSaveRecords_OnWidgetAction boundary.
    // Branches: null widget (v0 untouched); guard `this+0x1a8 != 0`; actions 0..4 and >= 8;
    // action 5 with state 6, status != 3, and the full save-manager path; action 6 with guard
    // 1, state 6, states 0/1/2 (manager table call) and another state (no call); action 7 with
    // state 6, first interface call 0/nonzero, state != 1, second call 0/nonzero, and the full
    // overwrite path through 0x23d570 and the manager `+0x748` table.

    #[test]
    fn ov_screen_save_records_on_widget_action_boundary() {
        fn old(c: &mut Cpu) {
            ee::s05::f_001ff3b0__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new(c: &mut Cpu) {
            ov_screen_save_records_on_widget_action_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        let setup = |c: &mut Cpu, seed: u32| {
            let _ = base_setup(c, seed, 0x001f_f3b0);
            c.g[A0][0] = sx(THIS);
            let case = seed % 40;
            let action: u64;
            let mut widget: u64 = sx(WIDGET);
            let mut guard: u32 = 0;
            let mut state: u32 = 0;
            let mut status: u32 = 3;
            let mut ans1: u32 = 1;
            let mut ans2: u32 = 1;
            match case {
                0 => {
                    widget = 0;
                    action = 5;
                }
                1 => {
                    guard = 0x77;
                    action = 5;
                }
                2 => action = 0,
                3 => action = 3,
                4 => action = 4,
                5 => action = 8,
                6 => action = 0x1_0000_0005,
                7 => action = u64::MAX,
                8 => {
                    action = 5;
                    state = 6;
                }
                9 => {
                    action = 5;
                    state = 1;
                    status = 2;
                }
                10 => {
                    action = 5;
                    state = 0;
                    status = 3;
                }
                11 => {
                    action = 5;
                    state = 2;
                    status = 3;
                }
                12 => {
                    action = 6;
                    guard = 1;
                }
                13 => {
                    action = 6;
                    guard = 5;
                    state = 6;
                }
                14 => {
                    action = 6;
                    guard = 0;
                    state = 6;
                }
                15 => {
                    action = 6;
                    guard = 0;
                    state = 0;
                }
                16 => {
                    action = 6;
                    guard = 0;
                    state = 1;
                }
                17 => {
                    action = 6;
                    guard = 0;
                    state = 2;
                }
                18 => {
                    action = 6;
                    guard = 0;
                    state = 3;
                }
                19 => {
                    action = 6;
                    guard = 0;
                    state = 5;
                }
                20 => {
                    action = 7;
                    state = 6;
                }
                21 => {
                    action = 7;
                    state = 0;
                    ans1 = 0;
                }
                22 => {
                    action = 7;
                    state = 0;
                    ans1 = 1;
                }
                23 => {
                    action = 7;
                    state = 2;
                    ans1 = 1;
                }
                24 => {
                    action = 7;
                    state = 1;
                    ans1 = 0;
                }
                25 => {
                    action = 7;
                    state = 1;
                    ans1 = 1;
                    ans2 = 0;
                }
                26 => {
                    action = 7;
                    state = 1;
                    ans1 = 1;
                    ans2 = 1;
                }
                27 => {
                    action = 7;
                    state = 1;
                    ans1 = 1;
                    ans2 = 0;
                }
                28 => {
                    action = 7;
                    state = 1;
                    ans1 = 0;
                    ans2 = 1;
                }
                29 => {
                    action = 7;
                    state = 0;
                    ans1 = 1;
                    ans2 = 1;
                }
                30 => {
                    action = 6;
                    guard = 0;
                    state = 0;
                }
                31 => {
                    action = 6;
                    guard = 0;
                    state = 1;
                }
                32 => {
                    action = 6;
                    guard = 0;
                    state = 2;
                }
                33 => {
                    action = 6;
                    guard = 0;
                    state = 4;
                }
                34 => {
                    action = 7;
                    state = 1;
                    ans1 = 1;
                    ans2 = 1;
                }
                35 => {
                    action = 5;
                    state = 1;
                    status = 3;
                }
                36 => {
                    action = 5;
                    state = 2;
                    status = 2;
                }
                37 => {
                    action = 0x1_0000_0006;
                }
                38 => {
                    action = 7;
                    state = 1;
                    ans1 = 1;
                    ans2 = 1;
                }
                _ => {
                    action = 6;
                    guard = 0;
                    state = 0;
                }
            }
            c.g[A1][0] = widget;
            c.g[A2][0] = action;
            c.bus.write32(THIS + 0x1a8, guard);
            c.bus.write32(THIS + 0x1c0, state);
            c.bus.write32(THIS + 0x214, status);
            c.bus
                .write32(WIDGET + ce::WIDGET_INDEX, 0x321 + (seed & 0xff));
            c.bus.write32(ANS1, ans1);
            c.bus.write32(ANS2, ans2);
        };
        fakes::boundary_mapped(old, new, 160, &setup, keep, &[]);
    }
}
