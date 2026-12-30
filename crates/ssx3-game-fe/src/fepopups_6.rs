//! n16 writer 6: `KeyboardScreen` (debug keyboard), the small `cFEState*` constructors and
//! destructors (`BraggingRights`, `NetQuickMessages`, `RewardGalleryTradingCards`, `TrophyRoom`,
//! `RewardsRoom`, `AudioOptions`, `UseExistingAccount`, `ChallengePopup`, `NetMessenger`,
//! `RuleSelectMember`, `OVUISound`), `cFEPopupVideoCalibration`, `cOVState_ViewPopup` and
//! `OVScreenFinalStandings`.
//!
//! Persistent guest layouts (the state and screen objects, the widgets, the message tables) keep
//! their addresses and field offsets and are reached through named offsets; every temporary is a
//! Rust local. Calls into code that is not typed here stay address bridges that prepare the
//! registers the old body had live (the inherited `a1`..`a3` of a first call, a forwarded `a0`,
//! the widget a vtable call was made on). Scratch buffers handed to `sprintf` and friends live
//! below `sp` for the duration of one call. Nothing here charges cycles, opens guest stack frames
//! or services kernel objects.
//!
//! `OVScreenFinalStandings_TransitionIn` keeps every formatted widget name and text as an owned
//! value (`sprintf`, `UStr_FromAscii`, `UStr_Sprintf*`); a text a register-level callee takes is
//! lent to that one call. `SetVariantSubject` leaves the subject unchanged where the old body
//! hashed never-written stack words, and `ShowNext` reaches `GetFirstUnread` through its owned
//! core.
//!
//! `TYPED` is the installed set; the test-only `CANDIDATES` lists every authored adapter that has
//! a boundary test.

use crate::abi;
use crate::call::Unwound;
use crate::festates_6::fs_rider_characters;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};
use ssx3_game_sys::wprintf::{WArg, ustr_sprintf_ascii_checked, ustr_sprintf_guest_format};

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

/// A virtual call on a UI widget (the vtable pointer sits at `+8`).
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
// Addresses and layouts.

/// Object layout shared by the UI states, screens and widgets.
const VTABLE: u32 = 0x08;
/// The UI state's engine/factory (`+0x10`), screen (`+0x40`) and owner (`+0x20`).
const ENGINE: u32 = 0x10;
const OWNER: u32 = 0x20;
const SCREEN: u32 = 0x40;
/// Widget virtual slots (byte offsets into the table behind `+8`).
const SET_VISIBLE: u32 = 0x48;

const STR_HASH: u32 = 0x0031_7670;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const FIND_OBJECT: u32 = 0x0039_d860;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const SET_STRING_ID: u32 = 0x003a_1000;
const SET_STRING: u32 = 0x003a_0c50;
const SET_SELECTION: u32 = 0x0039_b960;
const SET_TEXT_BUFFER: u32 = 0x003a_0e90;
const SET_FLAGS: u32 = 0x003a_1310;
const SPRINTF: u32 = 0x0041_7828;
const STRLEN: u32 = 0x0041_6810;
const UISTATE_CTOR: u32 = 0x0039_e2a0;
const UISTATE_CTOR_2: u32 = 0x0039_e318;
const UISTATE_DTOR: u32 = 0x0039_e390;
const UISTATE_ON_ACTIVATE: u32 = 0x0039_e4c0;
const UISTATE_UPDATE: u32 = 0x0039_e510;
const NETFE_CTOR: u32 = 0x001a_8500;
const NETFE_DTOR: u32 = 0x001a_85d0;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// The UI state vtable the states leave behind when their destructor runs.
const UISTATE_VTABLE: u32 = la(0x0047_0000, -0x2f30);

// ---------------------------------------------------------------------------------------------
// KeyboardScreen (debugfe.cpp).

/// `KeyboardScreen` field offsets.
mod kb {
    pub const SELF_LINK: u32 = 0x00;
    pub const SELF_LINK_2: u32 = 0x04;
    pub const VTABLE: u32 = 0x08;
    pub const ZERO_0C: u32 = 0x0c;
    pub const ZERO_10: u32 = 0x10;
    pub const ATTRIBUTES: u32 = 0x14;
    pub const THREADS: u32 = 0x18;
    pub const ZERO_34: u32 = 0x34;
    pub const ZERO_38: u32 = 0x38;
    pub const ZERO_3C: u32 = 0x3c;
    pub const ROOT_GROUP: u32 = 0x40;
    pub const GROUP_VTABLE: u32 = 0x48;
    pub const OBJECTS: u32 = 0xb4;
    pub const PARENT: u32 = 0xd0;
    pub const MAX_LENGTH: u32 = 0xd4;
    pub const FLAG_D8: u32 = 0xd8;
    pub const ZERO_DC: u32 = 0xdc;
    pub const FLAG_E0: u32 = 0xe0;
    pub const SHIFT: u32 = 0xe4;
    pub const KEY_E8: u32 = 0xe8;
    /// The typed text (NUL-terminated bytes) and the masked copy.
    pub const TEXT: u32 = 0xec;
    pub const MASKED: u32 = 0x12c;
    pub const ZERO_16C: u32 = 0x16c;
    pub const CURSOR: u32 = 0x170;
}

const KB_ATTRIBUTES_CTOR: u32 = 0x001d_d580;
const THREAD_LIST_CTOR: u32 = 0x0039_77e8;
const ROOT_GROUP_CTOR: u32 = 0x0039_fb30;

/// `KeyboardScreen::KeyboardScreen(self, parent)` (0x180508): links the object into itself,
/// constructs its screen attributes, thread list, root group and object list, then sets the
/// keyboard state (shift on, first key 1, cursor 10, 45 characters at most). Returns `self`.
pub fn keyboard_screen_ctor(c: &mut Cpu, this: u64, parent: u64) -> R<u64> {
    wr(c, this, kb::SELF_LINK_2, this);
    wr(c, this, kb::SELF_LINK, this);
    wr(c, this, kb::ZERO_0C, 0);
    wr(c, this, kb::ZERO_10, 0);
    wr(c, this, kb::VTABLE, la(0x0049_0000, 0x4670) as u64);
    call(c, KB_ATTRIBUTES_CTOR, &[addi(this, kb::ATTRIBUTES as i32)])?;
    call(c, THREAD_LIST_CTOR, &[addi(this, kb::THREADS as i32)])?;
    wr(c, this, kb::ZERO_34, 0);
    wr(c, this, kb::ZERO_38, 0);
    wr(c, this, kb::ZERO_3C, 0);
    call(
        c,
        ROOT_GROUP_CTOR,
        &[addi(this, kb::ROOT_GROUP as i32), 0, 0],
    )?;
    wr(c, this, kb::GROUP_VTABLE, la(0x0049_0000, 0x49e8) as u64);
    call(c, THREAD_LIST_CTOR, &[addi(this, kb::OBJECTS as i32)])?;
    wr(c, this, kb::PARENT, parent);
    wr(c, this, kb::VTABLE, la(0x0047_0000, -0x2e60) as u64);
    wr(c, this, kb::KEY_E8, 1);
    wr(c, this, kb::CURSOR, 0xa);
    wr(c, this, kb::MAX_LENGTH, 0x2d);
    wr(c, this, kb::FLAG_D8, 0);
    wr(c, this, kb::ZERO_DC, 0);
    wr(c, this, kb::FLAG_E0, 0);
    wr(c, this, kb::SHIFT, 1);
    c.sb(at(this, kb::TEXT), 0);
    wr(c, this, kb::ZERO_16C, 0);
    Ok(this)
}
pub fn keyboard_screen_ctor_a(c: &mut Cpu) {
    adapt(c, keyboard_screen_ctor_a_entry)
}

fn keyboard_screen_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let parent = a.d(1);
    Ok(Out::raw(keyboard_screen_ctor(c, this, parent)?))
}

/// `KeyboardScreen_CursorRight` (0x180678): one key to the right; the row ends (9, 19, 29, 39)
/// wrap to the row start, and 37 jumps to 39 when the extra key flag is clear.
pub fn keyboard_screen_cursor_right(c: &mut Cpu, this: u64) -> u64 {
    let cursor = rd(c, this, kb::CURSOR);
    if matches!(cursor, 0x9 | 0x13 | 0x1d | 0x27) {
        let value = addi(rd(c, this, kb::CURSOR), -9);
        wr(c, this, kb::CURSOR, value);
        return value;
    }
    if cursor == 0x25 {
        let extra = rd(c, this, kb::FLAG_E0);
        if extra == 0 {
            wr(c, this, kb::CURSOR, 0x27);
            return extra;
        }
    }
    let value = addi(rd(c, this, kb::CURSOR), 1);
    wr(c, this, kb::CURSOR, value);
    value
}
pub fn keyboard_screen_cursor_right_a(c: &mut Cpu) {
    adapt(c, keyboard_screen_cursor_right_a_entry)
}

fn keyboard_screen_cursor_right_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(keyboard_screen_cursor_right(c, this)))
}

/// `KeyboardScreen_CursorUp` (0x1806d8): one row up (ten keys), wrapping to the last row.
pub fn keyboard_screen_cursor_up(c: &mut Cpu, this: u64) -> u64 {
    let cursor = rd(c, this, kb::CURSOR);
    let value = if cursor >= 0xa {
        // Rows 1..3: ten back, except from 10..19 with the extra flag (d8) clear.
        if addi(cursor, -0xa) >= 0xa || rd(c, this, kb::FLAG_D8) != 0 {
            addi(rd(c, this, kb::CURSOR), -0xa)
        } else if cursor == 0x12 {
            let extra = rd(c, this, kb::FLAG_E0);
            if extra == 0 {
                0x27
            } else {
                addi(rd(c, this, kb::CURSOR), 0x14)
            }
        } else {
            addi(rd(c, this, kb::CURSOR), 0x14)
        }
    } else if cursor == 8 {
        let extra = rd(c, this, kb::FLAG_E0);
        if extra == 0 {
            0x27
        } else {
            addi(rd(c, this, kb::CURSOR), 0x1e)
        }
    } else {
        addi(rd(c, this, kb::CURSOR), 0x1e)
    };
    wr(c, this, kb::CURSOR, value);
    value
}
pub fn keyboard_screen_cursor_up_a(c: &mut Cpu) {
    adapt(c, keyboard_screen_cursor_up_a_entry)
}

fn keyboard_screen_cursor_up_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(keyboard_screen_cursor_up(c, this)))
}

/// `KeyboardScreen_CursorDown` (0x180768): one row down (ten keys), wrapping to the first row.
pub fn keyboard_screen_cursor_down(c: &mut Cpu, this: u64) -> u64 {
    let cursor = rd(c, this, kb::CURSOR);
    let below = addi(cursor, -0x1e);
    if below >= 0xa {
        let value = if cursor == 0x1c {
            let extra = rd(c, this, kb::FLAG_E0);
            if extra == 0 {
                wr(c, this, kb::CURSOR, 0x27);
                return 0x27;
            }
            addi(rd(c, this, kb::CURSOR), 0xa)
        } else {
            addi(rd(c, this, kb::CURSOR), 0xa)
        };
        wr(c, this, kb::CURSOR, value);
        return value;
    }
    // The last row: twenty back with the flag (d8) clear, thirty back with it set.
    let flag = rd(c, this, kb::FLAG_D8);
    let result = addi(cursor, -0x14);
    wr(c, this, kb::CURSOR, if flag == 0 { result } else { below });
    result
}
pub fn keyboard_screen_cursor_down_a(c: &mut Cpu) {
    adapt(c, keyboard_screen_cursor_down_a_entry)
}

fn keyboard_screen_cursor_down_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(keyboard_screen_cursor_down(c, this)))
}

/// `KeyboardScreen_ToggleCaps` (0x1807c8): flips the shift flag.
pub fn keyboard_screen_toggle_caps(c: &mut Cpu, this: u64) -> u64 {
    let value = rd(c, this, kb::SHIFT) ^ 1;
    wr(c, this, kb::SHIFT, value);
    value
}
pub fn keyboard_screen_toggle_caps_a(c: &mut Cpu) {
    adapt(c, keyboard_screen_toggle_caps_a_entry)
}

fn keyboard_screen_toggle_caps_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(keyboard_screen_toggle_caps(c, this)))
}

/// `KeyboardScreen_BuildMaskedText` (0x1807d8): one `*` per typed character, NUL-terminated.
pub fn keyboard_screen_build_masked_text(c: &mut Cpu, this: u64) -> R<u64> {
    let length = call(c, STRLEN, &[addi(this, kb::TEXT as i32)])?;
    let masked = addi(this, kb::MASKED as i32);
    let mut index = 0u64;
    if (length as i64) > 0 {
        loop {
            let slot = add32(masked, index as u32);
            index = addi(index, 1);
            c.sb(slot as u32, 0x2a);
            if (index as i64) >= (length as i64) {
                break;
            }
        }
    }
    let end = add32(addi(this, kb::MASKED as i32), length as u32);
    c.sb(end as u32, 0);
    Ok(addi(this, kb::MASKED as i32))
}
pub fn keyboard_screen_build_masked_text_a(c: &mut Cpu) {
    adapt(c, keyboard_screen_build_masked_text_a_entry)
}

fn keyboard_screen_build_masked_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(keyboard_screen_build_masked_text(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateTrophyRoom_CountEventEntries and the small constant leaves.

/// `cFEStateTrophyRoom_CountEventEntries(trophy, event)` (0x1ce6f0): how many of the (at most
/// five) leading entries of the 10-byte row `event` of the 40-byte block `trophy` are valid
/// (non-negative bytes, two bytes apart).
pub fn trophy_room_count_event_entries(c: &mut Cpu, trophy: u64, event: u64) -> u64 {
    let event = mul32(event, 10);
    let trophy = mul32(trophy, 0x28);
    let mut entry = add32(add32(event, trophy as u32), la(0x0046_0000, -0x5528));
    if (c.lb(entry as u32) as i64) < 0 {
        return 0;
    }
    let mut count = 1u64;
    let mut seen = 0u64;
    loop {
        seen = addi(seen, 1);
        entry = addi(entry, 2);
        if (seen as i64) >= 5 || (c.lb(entry as u32) as i64) < 0 {
            return count;
        }
        count = addi(count, 1);
    }
}
pub fn trophy_room_count_event_entries_a(c: &mut Cpu) {
    adapt(c, trophy_room_count_event_entries_a_entry)
}

fn trophy_room_count_event_entries_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let trophy = a.d(0);
    let event = a.d(1);
    Ok(Out::raw(trophy_room_count_event_entries(c, trophy, event)))
}

/// `v0 = 1` and nothing else: the transition hooks of the popups and states that have nothing
/// to do.
pub fn returns_one() -> u64 {
    1
}
const_adapter!(video_calibration_transition_in_a, returns_one);
const_adapter!(video_calibration_transition_out_a, returns_one);
const_adapter!(challenge_popup_transition_out_a, returns_one);
const_adapter!(net_account_mem_transition_in_a, returns_one);
const_adapter!(net_account_mem_transition_out_a, returns_one);
const_adapter!(net_messenger_transition_out_a, returns_one);
const_adapter!(view_popup_transition_out_a, returns_one);

/// `v0 = 0` and nothing else (`cFEUseExistingAccount_v29`).
pub fn returns_zero() -> u64 {
    0
}
const_adapter!(use_existing_account_v29_a, returns_zero);

// `jr ra; nop`: the virtual hooks that do nothing (`v0` is left as the caller had it).
nop_adapter!(bragging_rights_v13_a);
nop_adapter!(ov_ui_sound_v03_a);
nop_adapter!(ov_ui_sound_v04_a);
nop_adapter!(final_standings_on_deactivate_a);

// ---------------------------------------------------------------------------------------------
// cFEPopupVideoCalibration (fepopupmisc.cpp).

mod vc {
    /// The hint state byte: 0 until the screen text was set up, 1 after.
    pub const READY: u32 = 0x48;
    pub const FLAGS: u32 = 0x1c;
}

/// `cFEPopupVideoCalibration_Init(this)` (0x1deb90): creates and starts the screen, hides the
/// first button, shows the second and sets the title text.
pub fn video_calibration_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = call(c, STR_HASH, &[la(0x004a_0000, 0x1548) as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let first = gpw(c, -0x1bb0);
    let widget = find_named(c, this, first)?;
    if widget != 0 {
        set_visible(c, widget, 1)?;
    }
    let title = find_named(c, this, la(0x0046_0000, -0x2270) as u64)?;
    let mut result = title;
    if title != 0 {
        let text = call(c, STR_HASH, &[la(0x0046_0000, -0x2260) as u64])?;
        result = call(c, SET_STRING_ID, &[title, text])?;
    }
    c.sb(at(this, vc::READY), 0);
    Ok(result)
}
pub fn video_calibration_init_a(c: &mut Cpu) {
    adapt(c, video_calibration_init_a_entry)
}

fn video_calibration_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(video_calibration_init(c, this)?))
}

/// `cFEPopupVideoCalibration_HandleInput(this, input)` (0x1dec68): when the input object reports
/// a press, the first press swaps the two buttons and sets the title; the next ones clamp the
/// flags; then the state's owner is told (slot 0x10 of the object at `owner + 0x14`, or the
/// default object behind `gp + 0x2968`). Always returns 1.
pub fn video_calibration_handle_input(
    c: &mut Cpu,
    this: u64,
    input: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let (receiver, target) = vslot(c, input, VTABLE, 0x28);
    let pressed = call(c, target, &[receiver, input, a2, a3])?;
    if pressed == 0 {
        return Ok(1);
    }
    if c.lb(at(this, vc::READY)) != 0 {
        let flags = rd(c, this, vc::FLAGS);
        let flags = ((flags | 0x80) & 0xffff_ffff_ffff_c0ff) | 0x700;
        wr(c, this, vc::FLAGS, flags);
    } else {
        let first = gpw(c, -0x1bb0);
        let widget = find_named(c, this, first)?;
        if widget != 0 {
            set_visible(c, widget, 0)?;
        }
        let second = gpw(c, -0x1bac);
        let widget = find_named(c, this, second)?;
        if widget != 0 {
            set_visible(c, widget, 1)?;
        }
        let title = find_named(c, this, la(0x0046_0000, -0x2270) as u64)?;
        if title != 0 {
            let text = call(c, STR_HASH, &[la(0x0046_0000, -0x2248) as u64])?;
            call(c, SET_STRING_ID, &[title, text])?;
        }
        let widget = find_named(c, this, la(0x0046_0000, -0x2238) as u64)?;
        if widget != 0 {
            set_visible(c, widget, 0)?;
        }
        c.sb(at(this, vc::READY), 1);
    }
    let engine = rd(c, this, ENGINE);
    let mut owner = rd(c, engine, 0x14);
    if owner == 0 {
        owner = sx(gp_at(c, 0x2968));
    }
    if owner != 0 {
        vcall(c, owner, 0, 0x10, &[6, owner])?;
    }
    Ok(1)
}
pub fn video_calibration_handle_input_a(c: &mut Cpu) {
    adapt(c, video_calibration_handle_input_a_entry)
}

fn video_calibration_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(video_calibration_handle_input(
        c, this, input, a2, a3,
    )?))
}

// ---------------------------------------------------------------------------------------------
// Constructors and destructors of the small states.

/// The state vtables the complete-object constructors store.
const NET_QUICK_MESSAGES_VTABLE: u32 = la(0x0047_0000, -0x56f8);
const BRAGGING_RIGHTS_VTABLE: u32 = la(0x0047_0000, -0x5098);
const TRADING_CARDS_VTABLE: u32 = la(0x0047_0000, -0x5f38);
const TRADING_CARDS_DTOR_VTABLE: u32 = la(0x0047_0000, -0x5c38);
const TROPHY_ROOM_VTABLE: u32 = la(0x0047_0000, -0x6948);
const REWARDS_ROOM_VTABLE: u32 = la(0x0047_0000, -0x6a18);
const AUDIO_OPTIONS_VTABLE: u32 = la(0x0047_0000, -0x6bb8);
const USE_EXISTING_ACCOUNT_VTABLE: u32 = la(0x0047_0000, -0x6f98);
const CHALLENGE_POPUP_VTABLE: u32 = la(0x0047_0000, -0x71c8);
const NET_MESSENGER_VTABLE: u32 = la(0x0046_0000, 0x7f28);
const RULE_SELECT_MEMBER_VTABLE: u32 = la(0x0047_0000, -0x4f88);
const OV_UI_SOUND_VTABLE: u32 = la(0x0047_0000, -0x22a0);

const RELEASE_TROPHY_IMAGES: u32 = 0x001d_4b20;
const GALLERY_V29: u32 = 0x001d_fac8;
const GALLERY_RELEASE_TEXTURES: u32 = 0x001d_00c0;
const BRAGGING_ENTRY_CTOR: u32 = 0x0019_26f0;

/// `cFEStateNetQuickMessages_ctor_2(this)` (0x1df710): the net state base, then the vtable.
/// `a3` is the caller's third argument lane, which the base constructor receives untouched.
pub fn net_quick_messages_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, NETFE_CTOR, &[this, 0, 0, a3])?;
    wr(c, this, VTABLE, NET_QUICK_MESSAGES_VTABLE as u64);
    Ok(this)
}
pub fn net_quick_messages_ctor_2_a(c: &mut Cpu) {
    adapt(c, net_quick_messages_ctor_2_a_entry)
}

fn net_quick_messages_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(net_quick_messages_ctor_2(c, this, a3)?))
}

/// `cFEStateNetQuickMessages_dtor(this, flags)` (0x1df750): the vtable, then the base
/// destructor with the caller's own argument lanes.
pub fn net_quick_messages_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, NET_QUICK_MESSAGES_VTABLE as u64);
    call(c, NETFE_DTOR, &[this, a1, a2, a3])
}
pub fn net_quick_messages_dtor_a(c: &mut Cpu) {
    adapt(c, net_quick_messages_dtor_a_entry)
}

fn net_quick_messages_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(net_quick_messages_dtor(c, this, a1, a2, a3)?))
}

/// `cFEStateBraggingRights_ctor_2(this)` (0x1df470): the net state base, the vtable, then the two
/// 0x34-byte entries at `+0x6d0`.
pub fn bragging_rights_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, NETFE_CTOR, &[this, 0, 0, a3])?;
    wr(c, this, VTABLE, BRAGGING_RIGHTS_VTABLE as u64);
    for entry in 0..2u32 {
        call(
            c,
            BRAGGING_ENTRY_CTOR,
            &[addi(this, (0x6d0 + 0x34 * entry) as i32)],
        )?;
    }
    Ok(this)
}
pub fn bragging_rights_ctor_2_a(c: &mut Cpu) {
    adapt(c, bragging_rights_ctor_2_a_entry)
}

fn bragging_rights_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(bragging_rights_ctor_2(c, this, a3)?))
}

/// `cFEStateBraggingRights_dtor(this, flags)` (0x1df4e8): the vtable, the two entries destroyed
/// last to first through their own destructor slot (the entry's vtable pointer is its last word,
/// `+0x30`), then the net state base destructor.
pub fn bragging_rights_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    wr(c, this, VTABLE, BRAGGING_RIGHTS_VTABLE as u64);
    let first = addi(this, 0x6d0);
    if first != 0 {
        let end = addi(this, 0x738);
        if first != end {
            let mut entry = addi(end, -0x34);
            loop {
                vcall(c, entry, 0x30, 8, &[0])?;
                let last = first == entry;
                entry = addi(entry, -0x34);
                if last {
                    break;
                }
            }
        }
    }
    call(c, NETFE_DTOR, &[this, flags])
}
pub fn bragging_rights_dtor_a(c: &mut Cpu) {
    adapt(c, bragging_rights_dtor_a_entry)
}

fn bragging_rights_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(bragging_rights_dtor(c, this, flags)?))
}

/// `cFEStateRewardGalleryTradingCards_ctor_2(this)` (0x1dfbc0).
pub fn trading_cards_ctor_2(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0])?;
    wr(c, this, VTABLE, TRADING_CARDS_VTABLE as u64);
    Ok(this)
}
pub fn trading_cards_ctor_2_a(c: &mut Cpu) {
    adapt(c, trading_cards_ctor_2_a_entry)
}

fn trading_cards_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(trading_cards_ctor_2(c, this)?))
}

/// `cFEStateRewardGalleryTradingCards_dtor(this, flags)` (0x1dfbf8): its own vtable, the gallery
/// base's `v29` and texture release, then the UI state destructor.
pub fn trading_cards_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    wr(c, this, VTABLE, TRADING_CARDS_DTOR_VTABLE as u64);
    call(c, GALLERY_V29, &[this])?;
    call(c, GALLERY_RELEASE_TEXTURES, &[this])?;
    wr(c, this, VTABLE, UISTATE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, flags])
}
pub fn trading_cards_dtor_a(c: &mut Cpu) {
    adapt(c, trading_cards_dtor_a_entry)
}

fn trading_cards_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(trading_cards_dtor(c, this, flags)?))
}

/// `cFEStateRewardGalleryTradingCards_GetItemRecord(this, index)` (0x1dfc58): the record pointer
/// stored at `this + 0xa28 + 4 * index`.
pub fn trading_cards_get_item_record(c: &mut Cpu, this: u64, index: u64) -> u64 {
    let slot = sx((index as u32) << 2);
    let base = add32(this, slot as u32);
    rd(c, base, 0xa28)
}
pub fn trading_cards_get_item_record_a(c: &mut Cpu) {
    adapt(c, trading_cards_get_item_record_a_entry)
}

fn trading_cards_get_item_record_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(trading_cards_get_item_record(c, this, index)))
}

/// `cFEStateRewardGalleryTradingCards_GetItemPrice(this, item)` (0x1dfc68): the item's price
/// (the halfword at `+0xc`) times ten when it is positive.
pub fn trading_cards_get_item_price(c: &mut Cpu, item: u64) -> u64 {
    let price = c.lh(at(item, 0xc));
    if (price as i64) > 0 {
        mul32(price, 10)
    } else {
        price
    }
}
pub fn trading_cards_get_item_price_a(c: &mut Cpu) {
    adapt(c, trading_cards_get_item_price_a_entry)
}

fn trading_cards_get_item_price_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let item = a.d(1);
    Ok(Out::raw(trading_cards_get_item_price(c, item)))
}

/// `cFEStateRewardGalleryTradingCards_GetItemField0E(this, item)` (0x1dfc80): the signed byte at
/// `item + 0xe`.
pub fn trading_cards_get_item_field0e(c: &mut Cpu, item: u64) -> u64 {
    c.lb(at(item, 0xe))
}
pub fn trading_cards_get_item_field0e_a(c: &mut Cpu) {
    adapt(c, trading_cards_get_item_field0e_a_entry)
}

fn trading_cards_get_item_field0e_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let item = a.d(1);
    Ok(Out::raw(trading_cards_get_item_field0e(c, item)))
}

/// `cFEStateRewardGalleryTradingCards_GetItemName(this, item)` (0x1dfc88): the word at `item`.
pub fn trading_cards_get_item_name(c: &mut Cpu, item: u64) -> u64 {
    rd(c, item, 0)
}
pub fn trading_cards_get_item_name_a(c: &mut Cpu) {
    adapt(c, trading_cards_get_item_name_a_entry)
}

fn trading_cards_get_item_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let item = a.d(1);
    Ok(Out::raw(trading_cards_get_item_name(c, item)))
}

/// `cFEStateTrophyRoom_ctor_2(this)` (0x1e01d8).
pub fn trophy_room_ctor_2(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0])?;
    wr(c, this, VTABLE, TROPHY_ROOM_VTABLE as u64);
    Ok(this)
}
pub fn trophy_room_ctor_2_a(c: &mut Cpu) {
    adapt(c, trophy_room_ctor_2_a_entry)
}

fn trophy_room_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(trophy_room_ctor_2(c, this)?))
}

/// `cFEStateTrophyRoom_dtor(this, flags)` (0x1e0210): its vtable, the trophy image release, then
/// the UI state destructor.
pub fn trophy_room_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, TROPHY_ROOM_VTABLE as u64);
    call(c, RELEASE_TROPHY_IMAGES, &[this, flags, a2, a3])?;
    wr(c, this, VTABLE, UISTATE_VTABLE as u64);
    call(c, UISTATE_DTOR, &[this, flags])
}
pub fn trophy_room_dtor_a(c: &mut Cpu) {
    adapt(c, trophy_room_dtor_a_entry)
}

fn trophy_room_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(trophy_room_dtor(c, this, flags, a2, a3)?))
}

/// `cFEStateRewardsRoom_ctor_2(this)` (0x1e0268).
pub fn rewards_room_ctor_2(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0])?;
    wr(c, this, VTABLE, REWARDS_ROOM_VTABLE as u64);
    Ok(this)
}
pub fn rewards_room_ctor_2_a(c: &mut Cpu) {
    adapt(c, rewards_room_ctor_2_a_entry)
}

fn rewards_room_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rewards_room_ctor_2(c, this)?))
}

/// `cFEStateAudioOptions_ctor_2(this)` (0x1e0510).
pub fn audio_options_ctor_2(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0])?;
    wr(c, this, VTABLE, AUDIO_OPTIONS_VTABLE as u64);
    Ok(this)
}
pub fn audio_options_ctor_2_a(c: &mut Cpu) {
    adapt(c, audio_options_ctor_2_a_entry)
}

fn audio_options_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(audio_options_ctor_2(c, this)?))
}

/// `cOVState_ViewPopup_ctor_2(this)` (0x21cb08).
pub fn view_popup_ctor_2(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, 0])?;
    wr(c, this, VTABLE, VIEW_POPUP_VTABLE as u64);
    Ok(this)
}
pub fn view_popup_ctor_2_a(c: &mut Cpu) {
    adapt(c, view_popup_ctor_2_a_entry)
}

fn view_popup_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(view_popup_ctor_2(c, this)?))
}

/// The destructors that only drop to the UI state base: `cFEStateRewardsRoom_dtor` (0x1e02a0),
/// `cFEStateAudioOptions_dtor` (0x1e0548), `cOVState_ViewPopup_dtor` (0x21cb40, which stores its
/// own vtable first) and `OVScreenFinalStandings_dtor` (0x21cd70). The caller's argument lanes
/// reach the base destructor untouched.
pub fn state_dtor_to_base(
    c: &mut Cpu,
    this: u64,
    vtable: u32,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    wr(c, this, VTABLE, vtable as u64);
    call(c, UISTATE_DTOR, &[this, a1, a2, a3])
}

pub fn rewards_room_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    state_dtor_to_base(c, this, UISTATE_VTABLE, a1, a2, a3)
}
pub fn rewards_room_dtor_a(c: &mut Cpu) {
    adapt(c, rewards_room_dtor_a_entry)
}

fn rewards_room_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(rewards_room_dtor(c, this, a1, a2, a3)?))
}

pub fn audio_options_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    state_dtor_to_base(c, this, UISTATE_VTABLE, a1, a2, a3)
}
pub fn audio_options_dtor_a(c: &mut Cpu) {
    adapt(c, audio_options_dtor_a_entry)
}

fn audio_options_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(audio_options_dtor(c, this, a1, a2, a3)?))
}

pub fn view_popup_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    state_dtor_to_base(c, this, VIEW_POPUP_VTABLE, a1, a2, a3)
}
pub fn view_popup_dtor_a(c: &mut Cpu) {
    adapt(c, view_popup_dtor_a_entry)
}

fn view_popup_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(view_popup_dtor(c, this, a1, a2, a3)?))
}

pub fn final_standings_dtor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    state_dtor_to_base(c, this, FINAL_STANDINGS_VTABLE, a1, a2, a3)
}
pub fn final_standings_dtor_a(c: &mut Cpu) {
    adapt(c, final_standings_dtor_a_entry)
}

fn final_standings_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(final_standings_dtor(c, this, a1, a2, a3)?))
}

/// `OVUISound_v01(this, flags)` (0x1e0780): the sound object's vtable at offset 0; with bit 0 of
/// `flags` set it also frees the object. Returns the vtable address or the free's answer.
pub fn ov_ui_sound_v01(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, 0, OV_UI_SOUND_VTABLE as u64);
    let delete = flags & 1;
    if delete != 0 {
        return call(c, OPERATOR_DELETE, &[this, delete, a2, a3]);
    }
    Ok(sx(OV_UI_SOUND_VTABLE))
}
pub fn ov_ui_sound_v01_a(c: &mut Cpu) {
    adapt(c, ov_ui_sound_v01_a_entry)
}

fn ov_ui_sound_v01_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(ov_ui_sound_v01(c, this, flags, a2, a3)?))
}

/// `RuleSelectMember_dtor(this, flags)` (0x1df440): the member's vtable at `+0x30`; with bit 0 of
/// `flags` set it also frees the object. Returns the vtable address or the free's answer.
pub fn rule_select_member_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, 0x30, RULE_SELECT_MEMBER_VTABLE as u64);
    let delete = flags & 1;
    if delete != 0 {
        return call(c, OPERATOR_DELETE, &[this, delete, a2, a3]);
    }
    Ok(sx(RULE_SELECT_MEMBER_VTABLE))
}
pub fn rule_select_member_dtor_a(c: &mut Cpu) {
    adapt(c, rule_select_member_dtor_a_entry)
}

fn rule_select_member_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(rule_select_member_dtor(c, this, flags, a2, a3)?))
}

/// `cFEUseExistingAccount_ctor_2(this)` (0x1e0880).
pub fn use_existing_account_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, NETFE_CTOR, &[this, 0, 0, a3])?;
    let account = gpw(c, 0xda0);
    wr(c, this, VTABLE, USE_EXISTING_ACCOUNT_VTABLE as u64);
    wr(c, this, 0x6dc, account);
    wr(c, this, 0x6d0, 0);
    wr(c, this, 0x6e0, 0);
    Ok(this)
}
pub fn use_existing_account_ctor_2_a(c: &mut Cpu) {
    adapt(c, use_existing_account_ctor_2_a_entry)
}

fn use_existing_account_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(use_existing_account_ctor_2(c, this, a3)?))
}

/// `cFEStateChallengePopup_ctor_2(this)` (0x1e0950).
pub fn challenge_popup_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, NETFE_CTOR, &[this, 0, 0, a3])?;
    wr(c, this, VTABLE, CHALLENGE_POPUP_VTABLE as u64);
    wr(c, this, 0x6d8, la(0x0044_0000, 0x1268) as u64);
    wr(c, this, 0x6d0, 0);
    Ok(this)
}
pub fn challenge_popup_ctor_2_a(c: &mut Cpu) {
    adapt(c, challenge_popup_ctor_2_a_entry)
}

fn challenge_popup_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(challenge_popup_ctor_2(c, this, a3)?))
}

/// `cFEStateChallengePopup_dtor(this, flags)` (0x1e09a0): its vtable, the owner's slot 0x100
/// (told the state goes away: `a1` is the caller's flags lane, `a2` the owner itself), then the
/// net state base destructor.
pub fn challenge_popup_dtor(c: &mut Cpu, this: u64, flags: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, CHALLENGE_POPUP_VTABLE as u64);
    let owner = rd(c, this, OWNER);
    vcall(c, owner, VTABLE, 0x100, &[flags, owner, a3])?;
    call(c, NETFE_DTOR, &[this, flags])
}
pub fn challenge_popup_dtor_a(c: &mut Cpu) {
    adapt(c, challenge_popup_dtor_a_entry)
}

fn challenge_popup_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a3 = a.d(3);
    Ok(Out::raw(challenge_popup_dtor(c, this, flags, a3)?))
}

/// `cFEStateNetMessenger_ctor_2(this)` (0x1e0f60).
pub fn net_messenger_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    call(c, NETFE_CTOR, &[this, 0, 0, a3])?;
    let account = gpw(c, 0xda0);
    wr(c, this, VTABLE, NET_MESSENGER_VTABLE as u64);
    wr(c, this, 0x6e0, account);
    wr(c, this, 0x6d0, account);
    wr(c, this, 0x6d4, account);
    wr(c, this, 0x6e8, 0);
    wr(c, this, 0x6ec, 0);
    wr(c, this, 0x6f0, 0);
    Ok(this)
}
pub fn net_messenger_ctor_2_a(c: &mut Cpu) {
    adapt(c, net_messenger_ctor_2_a_entry)
}

fn net_messenger_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(net_messenger_ctor_2(c, this, a3)?))
}

/// `cFEStateNetMessenger_TransitionIn(this)` (0x1e0fc0): calls the state's slot 0x100 (the
/// function address stays live in `a1`, the caller's `a2`/`a3` lanes in place), returns 1.
pub fn net_messenger_transition_in(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    let (receiver, target) = vslot(c, this, VTABLE, 0x100);
    call(c, target, &[receiver, sx(target), a2, a3])?;
    Ok(1)
}
pub fn net_messenger_transition_in_a(c: &mut Cpu) {
    adapt(c, net_messenger_transition_in_a_entry)
}

fn net_messenger_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(net_messenger_transition_in(c, this, a2, a3)?))
}

// ---------------------------------------------------------------------------------------------
// cOVState_ViewPopup (fepopupmisc.cpp).

const VIEW_POPUP_VTABLE: u32 = la(0x0047_0000, 0x4248);
/// `D_004C6C08`: the 0x18-byte message records; `D_00441630`: the 0x14-byte popup definitions.
const MESSAGE_RECORDS: u32 = la(0x004c_0000, 0x6c08);
const POPUP_DEFINITIONS: u32 = la(0x0044_0000, 0x1630);

const SHOW_MESSAGE: u32 = 0x001e_5428;
const SET_SUBJECT: u32 = 0x001e_55d0;
const SET_VARIANT_SUBJECT: u32 = 0x001e_5638;
const SET_BODY: u32 = 0x001e_5780;
const GET_INDEX_IN_TYPE: u32 = 0x001e_2dc0;
const GET_SENDER_NAME_HASH: u32 = 0x001e_2ea0;
const REMOVE_MESSAGE_BY_ID: u32 = 0x001e_3268;
const FORMAT_MESSAGE_NAME: u32 = 0x002c_26d0;

/// `cOVState_ViewPopup` field offsets.
mod vp {
    pub const W48: u32 = 0x48;
    /// The text widget the message name goes to.
    pub const NAME_TEXT: u32 = 0x4c;
    /// The text widget the sender name goes to.
    pub const SENDER_TEXT: u32 = 0x50;
    pub const SUBJECT_TEXT: u32 = 0x54;
    pub const BODY_FRAME: u32 = 0x58;
    pub const BUTTON_A: u32 = 0x5c;
    pub const BUTTON_B: u32 = 0x60;
    pub const BUTTON_C: u32 = 0x64;
    /// The message id shown and the running message number.
    pub const MESSAGE: u32 = 0x68;
    pub const NUMBER: u32 = 0x6c;
    pub const ZERO_FIELDS: [u32; 8] = [0x48, 0x4c, 0x50, 0x54, 0x5c, 0x60, 0x64, 0x58];
}

/// The record of message `id` (`D_004C6C08[id]`).
fn message_record(id: u64) -> u64 {
    add32(mul32(id, 0x18), MESSAGE_RECORDS)
}

/// The popup definition of message `id` (`D_00441630[record->def]`).
fn popup_definition(c: &mut Cpu, id: u64) -> u64 {
    let record = message_record(id);
    let definition = rd(c, record, 4);
    add32(mul32(definition, 0x14), POPUP_DEFINITIONS)
}

/// `cOVState_ViewPopup_ctor(this, a1, a2, id, number)` (0x1e51d0): the UI state base constructor
/// (the caller's `a1`..`a3` lanes in place), the vtable, the message id and number, and the
/// widget fields cleared.
pub fn view_popup_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, id: u64, number: u64) -> R<u64> {
    call(c, UISTATE_CTOR_2, &[this, a1, a2, id])?;
    wr(c, this, vp::MESSAGE, id);
    wr(c, this, vp::NUMBER, number);
    wr(c, this, VTABLE, VIEW_POPUP_VTABLE as u64);
    for field in vp::ZERO_FIELDS {
        wr(c, this, field, 0);
    }
    Ok(this)
}
pub fn view_popup_ctor_a(c: &mut Cpu) {
    adapt(c, view_popup_ctor_a_entry)
}

fn view_popup_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let id = a.d(3);
    let number = a.d(4);
    Ok(Out::raw(view_popup_ctor(c, this, a1, a2, id, number)?))
}

/// `cOVState_ViewPopup_Init(this)` (0x1e5248): creates and starts the screen.
pub fn view_popup_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    let name = call(c, STR_HASH, &[la(0x0047_0000, -0x1da8) as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, SCREEN, screen);
    if screen == 0 {
        return Ok(screen);
    }
    call(c, START_SCREEN, &[screen, 0, 0])
}
pub fn view_popup_init_a(c: &mut Cpu) {
    adapt(c, view_popup_init_a_entry)
}

fn view_popup_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(view_popup_init(c, this)?))
}

/// `cOVState_ViewPopup_Update` (0x1e52b0): the UI state's update with the caller's lanes.
pub fn view_popup_update(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_UPDATE, &[this, a1, a2, a3])
}
pub fn view_popup_update_a(c: &mut Cpu) {
    adapt(c, view_popup_update_a_entry)
}

fn view_popup_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(view_popup_update(c, this, a1, a2, a3)?))
}

/// `cOVState_ViewPopup_TransitionIn(this, show)` (0x1e52d0): shows the message when asked to.
/// Returns 0.
pub fn view_popup_transition_in(c: &mut Cpu, this: u64, show: u64) -> R<u64> {
    if show != 0 {
        call(c, SHOW_MESSAGE, &[this])?;
    }
    Ok(0)
}
pub fn view_popup_transition_in_a(c: &mut Cpu) {
    adapt(c, view_popup_transition_in_a_entry)
}

fn view_popup_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let show = a.d(1);
    Ok(Out::raw(view_popup_transition_in(c, this, show)?))
}

/// `cOVState_ViewPopup_OnWidgetCreated(this, widget)` (0x1e52f8): shows the widget, then files
/// it in the field of the widget slot its name hash belongs to (the last name also sets bit 3 of
/// the widget's flags).
pub fn view_popup_on_widget_created(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let name_hash = rd(c, widget, 0x38);
    vcall(c, widget, VTABLE, SET_VISIBLE, &[1, a2, a3])?;
    for index in 0..8 {
        let (name, field) = match index {
            0 => (la(0x004a_0000, 0x2120) as u64, vp::SENDER_TEXT),
            1 => (la(0x004a_0000, 0x2128) as u64, vp::SUBJECT_TEXT),
            2 => (la(0x0047_0000, -0x1d98) as u64, vp::W48),
            3 => (la(0x004a_0000, 0x2130) as u64, vp::NAME_TEXT),
            4 => (la(0x0047_0000, -0x1d88) as u64, vp::BUTTON_C),
            5 => (gpw(c, -0x1048), vp::BUTTON_A),
            6 => (la(0x0047_0000, -0x1d78) as u64, vp::BUTTON_B),
            _ => (la(0x0047_0000, -0x1d60) as u64, vp::BODY_FRAME),
        };
        let hash = call(c, STR_HASH, &[name])?;
        if name_hash == hash {
            wr(c, this, field, widget);
            return Ok(hash);
        }
    }
    let hash = call(c, STR_HASH, &[la(0x0047_0000, -0x1d50) as u64])?;
    if name_hash != hash {
        return Ok(hash);
    }
    let flags = rd(c, widget, 0x90) | 0x8;
    wr(c, widget, 0x90, flags);
    Ok(flags)
}
pub fn view_popup_on_widget_created_a(c: &mut Cpu) {
    adapt(c, view_popup_on_widget_created_a_entry)
}

fn view_popup_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(view_popup_on_widget_created(
        c, this, widget, a2, a3,
    )?))
}

/// `cOVState_ViewPopup_ShowMessage(this)` (0x1e5428): hides the buttons of a message whose
/// definition is of kind 4, sets the name text (the sender's, or "<name> <number>" through
/// `sprintf`), the sender, the subject and the body.
pub fn view_popup_show_message(c: &mut Cpu, this: u64) -> R<u64> {
    lend(c, 0x80, |c, buffer| -> R<u64> {
        let buffer = sx(buffer);
        let id = rd(c, this, vp::MESSAGE);
        let record = message_record(id);
        let definition = popup_definition(c, id);
        if rd(c, definition, 0) == 4 {
            for field in [vp::BUTTON_A, vp::BUTTON_B] {
                let widget = rd(c, this, field);
                if widget != 0 {
                    set_visible(c, widget, 0)?;
                }
            }
            if rd(c, this, vp::BUTTON_C) != 0 {
                let text = call(c, STR_HASH, &[la(0x0047_0000, -0x1d40) as u64])?;
                let widget = rd(c, this, vp::BUTTON_C);
                call(c, SET_STRING_ID, &[widget, text])?;
            }
        }
        if rd(c, this, vp::NAME_TEXT) != 0 {
            if rd(c, definition, 0) == 4 {
                let engine = gpw(c, -0x848);
                let mut receiver = rd(c, engine, 0x8c);
                let table = rd(c, receiver, 4);
                let delta = c.lh(at(table, 0x20));
                receiver = add32(receiver, delta as u32);
                let name = call(c, STR_HASH, &[la(0x0047_0000, -0x1d30) as u64])?;
                let target = rd(c, table, 0x24) as u32;
                let sender = call(c, target, &[receiver, name])?;
                let id = rd(c, this, vp::MESSAGE);
                let index = call(c, GET_INDEX_IN_TYPE, &[id])?;
                call(c, FORMAT_MESSAGE_NAME, &[buffer, sender, index])?;
                let text = rd(c, this, vp::NAME_TEXT);
                call(c, SET_TEXT_BUFFER, &[text, buffer])?;
            } else {
                let number = rd(c, this, vp::NUMBER);
                call(
                    c,
                    SPRINTF,
                    &[buffer, la(0x004a_0000, 0x2138) as u64, number],
                )?;
                let text = rd(c, this, vp::NAME_TEXT);
                call(c, SET_STRING, &[text, buffer])?;
            }
        }
        if rd(c, this, vp::SENDER_TEXT) != 0 {
            let sender = rd(c, record, 0xc);
            let hash = call(c, GET_SENDER_NAME_HASH, &[sender])?;
            let widget = rd(c, this, vp::SENDER_TEXT);
            call(c, SET_STRING_ID, &[widget, hash])?;
        }
        let id = rd(c, this, vp::MESSAGE);
        call(c, SET_SUBJECT, &[this, id])?;
        let id = rd(c, this, vp::MESSAGE);
        call(c, SET_BODY, &[this, id])
    })
}
pub fn view_popup_show_message_a(c: &mut Cpu) {
    adapt(c, view_popup_show_message_a_entry)
}

fn view_popup_show_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(view_popup_show_message(c, this)?))
}

/// `cOVState_ViewPopup_SetSubject(this, id)` (0x1e55d0): kind-1 messages go through
/// `SetVariantSubject`; the others set the subject text from the record's string id. Returns
/// the callee's answer, or the record table's address when there is no subject widget.
pub fn view_popup_set_subject(c: &mut Cpu, this: u64, id: u64) -> R<u64> {
    let record = message_record(id);
    if rd(c, record, 8) == 1 {
        return call(c, SET_VARIANT_SUBJECT, &[this, id, this, id]);
    }
    let widget = rd(c, this, vp::SUBJECT_TEXT);
    if widget == 0 {
        return Ok(sx(MESSAGE_RECORDS));
    }
    let text = rd(c, record, 0x10);
    call(c, SET_STRING_ID, &[widget, text, this, id])
}
pub fn view_popup_set_subject_a(c: &mut Cpu) {
    adapt(c, view_popup_set_subject_a_entry)
}

fn view_popup_set_subject_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::raw(view_popup_set_subject(c, this, id)?))
}

const GET_GROUP_VARIANT: u32 = 0x001e_5aa0;
const FIND_MESSAGE: u32 = 0x001e_3388;
const GET_MESSAGE_VARIANT: u32 = 0x001e_3650;
const IS_MESSAGE_OF_TYPE: u32 = 0x001e_2d58;
/// `D_004A20C4` (`gp - 0x102c`): non-zero when the group variant is available.
const GROUP_VARIANT_FLAG: i32 = -0x102c;
/// The subject-key formats: `%d` is the message's variant. Result of the back-country
/// finish (odd ids lose, even ids win), aggression, foreshadow and beat-the-peak messages.
const SUBJECT_FORMAT_LOSE: u32 = la(0x0047_0000, -0x1ec0);
const SUBJECT_FORMAT_WIN: u32 = la(0x0047_0000, -0x1ea0);
const SUBJECT_FORMAT_AGGRESSION: u32 = la(0x0047_0000, -0x1e80);
const SUBJECT_FORMAT_FORESHADOW: u32 = la(0x0047_0000, -0x1e60);
const SUBJECT_FORMAT_BEAT_THE_PEAK: u32 = la(0x0047_0000, -0x1e40);

/// The subject key of message `id` for its category (`None` when no format applies: the old
/// body then hashed whatever its 32-byte stack buffer held, which no callee wrote).
fn variant_subject_key(c: &mut Cpu, id: u64, variant: u64) -> R<Option<Vec<u8>>> {
    let format = if call(c, IS_MESSAGE_OF_TYPE, &[3, id])? != 0 {
        // The jump table: ids 0x73..0x8a alternate lose/win, anything else formats nothing.
        let index = sx((id as u32).wrapping_sub(0x73));
        if index >= 0x18 {
            None
        } else if index & 1 == 0 {
            Some(SUBJECT_FORMAT_LOSE)
        } else {
            Some(SUBJECT_FORMAT_WIN)
        }
    } else if call(c, IS_MESSAGE_OF_TYPE, &[5, id])? != 0 {
        Some(SUBJECT_FORMAT_AGGRESSION)
    } else if call(c, IS_MESSAGE_OF_TYPE, &[4, id])? != 0 {
        Some(SUBJECT_FORMAT_FORESHADOW)
    } else if call(c, IS_MESSAGE_OF_TYPE, &[8, id])? != 0 {
        Some(SUBJECT_FORMAT_BEAT_THE_PEAK)
    } else {
        None
    };
    Ok(format.map(|format| sprintf_guest_format(c, format, &[Arg::Int(variant)])))
}

/// `cOVState_ViewPopup_SetVariantSubject(this, id)` (0x1e5638): the subject widget shows the
/// text of the message's variant key (`kT_MSGSubject...%d`). Returns the widget setter's
/// answer, or 0 without a subject widget.
///
/// Not reproduced on purpose: when no category format applies (a type-3 id outside
/// 0x73..0x8a, or a message of no listed category) the old body hashed the stale, never-written
/// words of its 32-byte stack buffer; the native body leaves the subject text unchanged and
/// answers 0.
pub fn view_popup_set_variant_subject(c: &mut Cpu, this: u64, id: u64) -> R<u64> {
    let enabled = gpw(c, GROUP_VARIANT_FLAG);
    let variant = if enabled != 0 {
        call(c, GET_GROUP_VARIANT, &[this, id])?
    } else {
        let message = call(c, FIND_MESSAGE, &[id])?;
        call(c, GET_MESSAGE_VARIANT, &[message])?
    };
    let key = variant_subject_key(c, id, variant)?;
    let widget = rd(c, this, vp::SUBJECT_TEXT);
    if widget == 0 {
        return Ok(0);
    }
    let Some(key) = key else {
        return Ok(0);
    };
    let hash = sx(crate::ui_boundaries::str_hash_bytes(&key));
    let widget = rd(c, this, vp::SUBJECT_TEXT);
    call(c, SET_STRING_ID, &[widget, hash])
}
pub fn view_popup_set_variant_subject_a(c: &mut Cpu) {
    adapt(c, view_popup_set_variant_subject_a_entry)
}

fn view_popup_set_variant_subject_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::raw(view_popup_set_variant_subject(c, this, id)?))
}

/// `cOVState_ViewPopup_SetBody(this, id)` (0x1e5780): records of kind 0 or 1 set the body text
/// from the record's string id and show the body frame. Returns 0 for the later kinds, 1 for a
/// negative one, else the visibility call's answer.
pub fn view_popup_set_body(c: &mut Cpu, this: u64, id: u64, a2: u64, a3: u64) -> R<u64> {
    let record = message_record(id);
    let kind = rd(c, record, 8);
    if (kind as i64) >= 2 {
        return Ok(0);
    }
    if (kind as i64) < 0 {
        return Ok(1);
    }
    let frame = rd(c, this, vp::BODY_FRAME);
    let flags = rd(c, frame, 0x14) | 0x80;
    wr(c, frame, 0x14, flags);
    let frame = rd(c, this, vp::BODY_FRAME);
    let text = rd(c, record, 0x14);
    call(c, SET_STRING_ID, &[frame, text, a2, a3])?;
    let frame = rd(c, this, vp::BODY_FRAME);
    wcall(c, frame, SET_VISIBLE, &[1, frame])
}
pub fn view_popup_set_body_a(c: &mut Cpu) {
    adapt(c, view_popup_set_body_a_entry)
}

fn view_popup_set_body_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(view_popup_set_body(c, this, id, a2, a3)?))
}

/// The owner's slot 0x88 call (`owner->onPopupEvent(this, 0x14)`) the widget actions end in.
fn view_popup_notify_owner(c: &mut Cpu, this: u64) -> R<u64> {
    let owner = rd(c, this, OWNER);
    vcall(c, owner, VTABLE, 0x88, &[this, 0x14, owner])
}

const GET_NEXT_IN_GROUP: u32 = 0x001e_34d8;
const GET_UNREAD_COUNT: u32 = 0x001e_3408;
const GET_MESSAGE_COUNT: u32 = 0x001e_33e8;
const GET_INBOX: u32 = 0x001e_39f8;

/// `cOVState_ViewPopup_ShowNext(this)` (0x1e58e0): show the next message of the current popup
/// group, or the first unread message of the inbox (marking it read), or, when there is none,
/// tell the owner the popup is done (`owner->onPopupEvent(this, 0x14)`).
///
/// `MessageCenter_GetFirstUnread` is reached through its owned core: the inbox position of the
/// first unread entry stays a Rust value instead of a word on a lent stack buffer. When the
/// unread count promises an entry but the inbox has none (never in a consistent inbox), the old
/// body read a never-written stack word; the native body takes the "nothing to show" path.
pub fn view_popup_show_next(c: &mut Cpu, this: u64) -> R<()> {
    let id = rd(c, this, vp::MESSAGE);
    let definition = popup_definition(c, id);
    if rd(c, definition, 0) == 4 {
        let next = call(c, GET_NEXT_IN_GROUP, &[id])?;
        if next == u64::MAX {
            view_popup_notify_owner(c, this)?;
            return Ok(());
        }
        let number = rd(c, this, vp::NUMBER);
        wr(c, this, vp::MESSAGE, next);
        wr(c, this, vp::NUMBER, addi(number, 1));
        call(c, SHOW_MESSAGE, &[this])?;
        return Ok(());
    }
    if (call(c, GET_UNREAD_COUNT, &[])? as i64) > 0 {
        let inbox = call(c, GET_INBOX, &[])?;
        let (first, position) = crate::fepopups_4::get_first_unread_value(c, None)?;
        if let Some(bit) = position {
            wr(c, this, vp::MESSAGE, first);
            let mask = rd(c, inbox, crate::fepopups_4::INBOX_MASK) | sx(1u32 << (bit as u32 & 31));
            wr(c, inbox, crate::fepopups_4::INBOX_MASK, mask);
            let count = call(c, GET_MESSAGE_COUNT, &[])?;
            wr(
                c,
                this,
                vp::NUMBER,
                add32(count, (bit as u32).wrapping_neg()),
            );
            call(c, SHOW_MESSAGE, &[this])?;
            return Ok(());
        }
    }
    view_popup_notify_owner(c, this)?;
    Ok(())
}

/// The void adapter of [`view_popup_show_next`]: `v0` is left to the callees, as in the old body.
pub fn view_popup_show_next_a(c: &mut Cpu) {
    adapt(c, view_popup_show_next_a_entry)
}

fn view_popup_show_next_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    view_popup_show_next(c, this)?;
    Ok(Out::VOID)
}

/// `cOVState_ViewPopup_OnWidgetAction(this, sender, action)` (0x1e5800): actions 5 and 6 tell
/// the owner; 7 first drops the message unless its definition is of kind 4.
pub fn view_popup_on_widget_action(c: &mut Cpu, this: u64, action: u64) -> R<u64> {
    if action == 6 {
        return view_popup_notify_owner(c, this);
    }
    if action < 7 {
        if action == 5 {
            return view_popup_notify_owner(c, this);
        }
        return Ok(5);
    }
    if action != 7 {
        return Ok(7);
    }
    let id = rd(c, this, vp::MESSAGE);
    let definition = popup_definition(c, id);
    if rd(c, definition, 0) == 4 {
        return Ok(definition);
    }
    call(c, REMOVE_MESSAGE_BY_ID, &[id])?;
    view_popup_notify_owner(c, this)
}
pub fn view_popup_on_widget_action_a(c: &mut Cpu) {
    adapt(c, view_popup_on_widget_action_a_entry)
}

fn view_popup_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let action = a.d(2);
    Ok(Out::raw(view_popup_on_widget_action(c, this, action)?))
}

/// `cOVState_ViewPopup_OnWidgetNotify(this, sender, event)` (0x1e5a18): event 8 answers whether
/// the message definition is not of kind 4; 6 and 7 answer 1, 9 answers 0, the rest 0x101.
pub fn view_popup_on_widget_notify(c: &mut Cpu, this: u64, event: u64) -> u64 {
    if event == 8 {
        let id = rd(c, this, vp::MESSAGE);
        let definition = popup_definition(c, id);
        return (rd(c, definition, 0) ^ 4 != 0) as u64;
    }
    if event >= 9 {
        return if event == 9 { 0 } else { 0x101 };
    }
    if event < 6 { 0x101 } else { 1 }
}
pub fn view_popup_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, view_popup_on_widget_notify_a_entry)
}

fn view_popup_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(2);
    Ok(Out::raw(view_popup_on_widget_notify(c, this, event)))
}

/// `cOVState_ViewPopup_GetGroupVariant(this, id)` (0x1e5aa0): the message's position inside its
/// group, reduced modulo the group's variant count (10, 11 or 4; halved first for kind 3);
/// 0xff while the variant table (`gp - 0x102c`) is not set up.
pub fn view_popup_get_group_variant(c: &mut Cpu, id: u64) -> R<u64> {
    if gpw(c, -0x102c) == 0 {
        return Ok(0xff);
    }
    let mut dividend = call(c, GET_INDEX_IN_TYPE, &[id])?;
    let definition = popup_definition(c, id);
    let kind = rd(c, definition, 0xc);
    let divisor: i32 = if kind == 4 {
        0xa
    } else if (kind as i64) < 5 {
        if kind == 3 {
            let sign = (dividend as u32) >> 31;
            dividend = sx(((add32(dividend, sign) as u32 as i32) >> 1) as u32);
            0xa
        } else {
            1
        }
    } else if kind == 5 {
        0xb
    } else if kind == 8 {
        4
    } else {
        1
    };
    let remainder = (dividend as u32 as i32).wrapping_rem(divisor);
    Ok(sx(remainder as u32) & 0xff)
}
pub fn view_popup_get_group_variant_a(c: &mut Cpu) {
    adapt(c, view_popup_get_group_variant_a_entry)
}

fn view_popup_get_group_variant_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(1);
    Ok(Out::raw(view_popup_get_group_variant(c, id)?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenFinalStandings and the OV finish screens (fepopupmisc.cpp).

const FINAL_STANDINGS_VTABLE: u32 = la(0x0047_0000, 0x4e08);
const FINAL_STANDINGS_VTABLE_2: u32 = la(0x0047_0000, 0x3fb0);
const FINAL_STANDINGS_OPTIONS: u32 = la(0x004a_0000, 0x2088);

const OV_SHOW_SCREEN: u32 = 0x0020_a380;
const OV_CAN_ADVANCE: u32 = 0x0020_a4e0;
const OV_SET_STRING: u32 = 0x0020_a6f0;
const OV_FINISH: u32 = 0x0020_e900;
const OV_SOUND: u32 = 0x0020_ab50;
const RACE_INTERFACE_RANK_NAME: u32 = 0x0014_6e98;
const RACE_PLAYER_ENTRY: u32 = 0x0026_f898;
const GET_ACTIVE_PLAYER: u32 = 0x0028_b180;
const SET_ACTIVE_PLAYER_MODE: u32 = 0x0029_4f78;

/// `OVScreenFinalStandings_ctor(this, a1, options)` (0x21cd98): the UI state base constructor
/// (the caller's `a1` in place), the options word, the first-row fields cleared and the
/// standings halfword read from the options table.
pub fn final_standings_ctor(c: &mut Cpu, this: u64, a1: u64, options: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, a1])?;
    wr(c, this, 0x98, options);
    wr(c, this, 0x48, 0);
    wr(c, this, VTABLE, FINAL_STANDINGS_VTABLE as u64);
    wr(c, this, 0x4c, 0);
    wr(c, this, 0x54, 0);
    let value = c.lhu(FINAL_STANDINGS_OPTIONS);
    wr(c, this, VTABLE, FINAL_STANDINGS_VTABLE_2 as u64);
    c.sh(at(this, 0x58), value);
    Ok(this)
}
pub fn final_standings_ctor_a(c: &mut Cpu) {
    adapt(c, final_standings_ctor_a_entry)
}

fn final_standings_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let options = a.d(2);
    Ok(Out::raw(final_standings_ctor(c, this, a1, options)?))
}

/// `OVScreenFinalStandings_Init(this)` (0x1e6668): creates and starts the two screens, shows the
/// overlay and marks the state active (`+0x9c = 1`). Returns 1.
pub fn final_standings_init(c: &mut Cpu, this: u64) -> R<u64> {
    for name in [la(0x0047_0000, -0x1ae0), la(0x0047_0000, -0x1c88)] {
        let engine = rd(c, this, ENGINE);
        let hash = call(c, STR_HASH, &[name as u64])?;
        let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
        if name == la(0x0047_0000, -0x1ae0) {
            wr(c, this, SCREEN, screen);
        }
        if screen != 0 {
            call(c, START_SCREEN, &[screen, 0, 0])?;
        }
    }
    call(c, OV_SHOW_SCREEN, &[this])?;
    wr(c, this, 0x9c, 1);
    Ok(1)
}
pub fn final_standings_init_a(c: &mut Cpu) {
    adapt(c, final_standings_init_a_entry)
}

fn final_standings_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(final_standings_init(c, this)?))
}

/// `OVScreenFinalStandings_OnWidgetCreated(this, widget)` (0x1e7558): the widget with the
/// standings name gets its selection set when the race interface says so (`0x535c11 == 1`).
pub fn final_standings_on_widget_created(c: &mut Cpu, widget: u64) -> R<u64> {
    let name_hash = rd(c, widget, 0x38);
    let hash = call(c, STR_HASH, &[la(0x0047_0000, -0x1af0) as u64])?;
    if name_hash != hash {
        return Ok(hash);
    }
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 0])?;
    let flag = c.lb(la(0x0053_0000, 0x5c11));
    if flag != 1 {
        return Ok(flag);
    }
    call(c, SET_SELECTION, &[widget, 1])
}
pub fn final_standings_on_widget_created_a(c: &mut Cpu) {
    adapt(c, final_standings_on_widget_created_a_entry)
}

fn final_standings_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    Ok(Out::raw(final_standings_on_widget_created(c, widget)?))
}

/// One pair of rank lines of `OnActivate`: the name of rank `which` is looked up, formatted into
/// the scratch buffer with the two format strings and set as text on the screen.
fn standings_rank_lines(c: &mut Cpu, this: u64, race: u64, which: u64, buffer: u64) -> R<()> {
    let table = la(0x0053_0000, 0x6730);
    let name = la(0x0047_0000, -0x1b18) as u64;
    for format in [la(0x004a_0000, 0x2170), la(0x0047_0000, -0x19c8)] {
        let rank = call(c, RACE_INTERFACE_RANK_NAME, &[race, which])?;
        let word = c.lw(((rank as u32) << 2).wrapping_add(table));
        call(c, SPRINTF, &[buffer, format as u64, addi(word, 1)])?;
        call(c, OV_SET_STRING, &[this, buffer, name])?;
    }
    Ok(())
}

/// `OVScreenFinalStandings_OnActivate(this)` (0x1e75d0): fills the rank lines of the one or two
/// standings columns the event mode shows, then (with the 0x534b30 flag, a live state at
/// `gp - 0x204` whose first word is set) hides/shows its widgets, copies the 16-byte colour at
/// `0x4c8408` into the title widget (`+0xa8`) and sets its flags, and finally switches the
/// active player's mode to 14.
pub fn final_standings_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UISTATE_ON_ACTIVATE, &[this, a1, a2, a3])?;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let race = call(c, BE_GET_INTERFACE, &[library, 1])?;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 0])?;
    let state = la(0x0053_0000, 0x5bc8) as u64;
    let mode = c.lb(at(state, 0x49));
    let column = c.lb(at(state, 0x48));
    let (first, second) = if mode != 2 {
        (true, false)
    } else if matches!(column, 1 | 2 | 3 | 5 | 6) {
        (false, false)
    } else {
        (true, true)
    };
    lend(c, 0x90, |c, buffer| -> R<()> {
        let buffer = sx(buffer);
        if first {
            standings_rank_lines(c, this, race, 0, buffer)?;
        }
        if second {
            standings_rank_lines(c, this, race, 1, buffer)?;
        }
        Ok(())
    })?;
    let engine = gpw(c, -0x848);
    let library = rd(c, engine, 0x78);
    call(c, BE_GET_INTERFACE, &[library, 7])?;
    let live = c.lw(la(0x0053_0000, 0x4b30));
    let state = gpw(c, -0x204);
    if live != 0 && state != 0 && rd(c, state, 0) != 0 {
        let widget = find_named(c, this, la(0x0047_0000, -0x1838) as u64)?;
        if widget != 0 {
            set_visible(c, widget, 1)?;
        }
        let widget = find_named(c, this, la(0x0047_0000, -0x1828) as u64)?;
        if widget != 0 {
            let text = call(c, STR_HASH, &[la(0x0047_0000, -0x1818) as u64])?;
            call(c, SET_STRING_ID, &[widget, text])?;
        }
        let widget = find_named(c, this, la(0x0047_0000, -0x1808) as u64)?;
        if widget != 0 {
            set_visible(c, widget, 1)?;
        }
        let title = find_named(c, this, la(0x0047_0000, -0x17f8) as u64)?;
        let flags = rd(c, title, 0x74) | 1;
        wr(c, title, 0x74, flags);
        let colour = la(0x004d_0000, -0x7bf8);
        let low = load64(c, colour);
        let high = load64(c, colour.wrapping_add(8));
        store64(c, at(title, 0xa8), low);
        store64(c, at(title, 0xb0), high);
        call(c, SET_FLAGS, &[title, 1])?;
        wcall(c, title, SET_VISIBLE, &[0])?;
    }
    let player = call(c, GET_ACTIVE_PLAYER, &[])?;
    call(c, SET_ACTIVE_PLAYER_MODE, &[player, 0xe])
}
pub fn final_standings_on_activate_a(c: &mut Cpu) {
    adapt(c, final_standings_on_activate_a_entry)
}

fn final_standings_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(final_standings_on_activate(c, this, a1, a2, a3)?))
}

/// `OVScreenFinalStandings_Update(this)` (0x1e7928): the overlay's own update, then (with the
/// live state at `gp - 0x204`) the widgets' visibility follows the state; every 30th tick the
/// first word's absence refreshes the text; and the state's `+0x64` is armed once.
pub fn final_standings_update(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, OV_FINISH, &[this, a1, a2, a3])?;
    let state = gpw(c, -0x204);
    if state == 0 {
        return Ok(state);
    }
    if rd(c, state, 0) != 0 && call(c, OV_CAN_ADVANCE, &[this])? != 0 {
        for name in [la(0x0047_0000, -0x19a0), la(0x0047_0000, -0x1808)] {
            let widget = find_named(c, this, name as u64)?;
            if widget != 0 {
                set_visible(c, widget, 0)?;
            }
        }
    }
    let clock = gpw(c, 0x2a74);
    let tick = rd(c, clock, 0x18);
    let remainder = (tick as u32 as i32).wrapping_rem(0x1e);
    let mut state = gpw(c, -0x204);
    if remainder == 0 {
        let current = gpw(c, -0x204);
        if rd(c, current, 0) == 0 {
            let widget = find_named(c, this, la(0x0047_0000, -0x1838) as u64)?;
            if widget != 0 {
                set_visible(c, widget, 0)?;
            }
            let widget = find_named(c, this, la(0x0047_0000, -0x1828) as u64)?;
            if widget != 0 {
                let text = call(c, STR_HASH, &[la(0x0047_0000, -0x1818) as u64])?;
                call(c, SET_STRING_ID, &[widget, text])?;
            }
            state = gpw(c, -0x204);
        }
    }
    let armed = rd(c, state, 0x64);
    if armed != 0 {
        return Ok(armed);
    }
    wr(c, state, 0x64, u64::MAX);
    let (target, request) = (gp_at(c, -0x9f0), gp_at(c, -0x9f4));
    c.sw(target, 8);
    c.sw(request, 1);
    Ok(u64::MAX)
}
pub fn final_standings_update_a(c: &mut Cpu) {
    adapt(c, final_standings_update_a_entry)
}

fn final_standings_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(final_standings_update(c, this, a1, a2, a3)?))
}

/// `OVScreenFinalStandings_HandleInput(this, input)` (0x1e7aa8): a press on the standings
/// widget (state byte `+0x95 == 2`) is passed to the active player's entry; with the live state
/// the input object's slot 0xd8 may play the sound. Returns 0.
pub fn final_standings_handle_input(c: &mut Cpu, this: u64, input: u64) -> R<u64> {
    let hash = call(c, STR_HASH, &[la(0x0047_0000, -0x1af0) as u64])?;
    let screen = rd(c, this, SCREEN);
    let widget = call(c, FIND_OBJECT, &[screen, hash])?;
    if widget != 0 && c.lbu(at(widget, 0x95)) == 2 {
        let engine = gpw(c, -0x848);
        let key = c.lbu(at(input, 4));
        let player = rd(c, engine, 0x84);
        let entry = sx(c.read_object::<GameModule, _>(player as u32, |g| g.replay));
        call(c, RACE_PLAYER_ENTRY, &[entry, key])?;
    }
    let engine = gpw(c, -0x848);
    let library = rd(c, engine, 0x78);
    call(c, BE_GET_INTERFACE, &[library, 7])?;
    if c.lw(la(0x0053_0000, 0x4b30)) != 0 {
        let state = gpw(c, -0x204);
        if state != 0 && rd(c, state, 0) != 0 {
            let (receiver, target) = vslot(c, input, VTABLE, 0xd8);
            if call(c, target, &[receiver])? != 0 {
                call(c, OV_SOUND, &[0x28])?;
            }
        }
    }
    Ok(0)
}
pub fn final_standings_handle_input_a(c: &mut Cpu) {
    adapt(c, final_standings_handle_input_a_entry)
}

fn final_standings_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(final_standings_handle_input(c, this, input)?))
}

/// `OVScreenFinalStandings_OnWidgetNotify(this, sender, event)` (0x1e7b78): 0x101 for event 6
/// (the whole register), else 0.
pub fn final_standings_on_widget_notify(event: u64) -> u64 {
    if event ^ 6 != 0 { 0 } else { 0x101 }
}
pub fn final_standings_on_widget_notify_a(c: &mut Cpu) {
    let event = abi::arg64(c, 2);
    c.g[V0][0] = final_standings_on_widget_notify(event);
    abi::ret(c);
}

/// `OVScreenFinalStandings_OnWidgetAction(this, sender, action)` (0x1e7b88): action 5 from a
/// sender records the request (`gp - 0x9f4 = 1`, `gp - 0x9f0 = sender id`). Returns 5 without a
/// sender, else 1.
pub fn final_standings_on_widget_action(c: &mut Cpu, sender: u64, action: u64) -> u64 {
    if sender == 0 {
        return 5;
    }
    if action != 5 {
        return 1;
    }
    let id = rd(c, sender, 0x18);
    let (request, target) = (gp_at(c, -0x9f4), gp_at(c, -0x9f0));
    c.sw(request, 1);
    c.sw(target, id);
    1
}
pub fn final_standings_on_widget_action_a(c: &mut Cpu) {
    adapt(c, final_standings_on_widget_action_a_entry)
}

fn final_standings_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let sender = a.d(1);
    let action = a.d(2);
    Ok(Out::raw(final_standings_on_widget_action(
        c, sender, action,
    )))
}

/// `cOVState_RACE_FINISHOV_onWidgetMenu` (0x1e81b0) and `cOVState_BASSSP_QUAL_FINISHOV_
/// onWidgetMenu` (0x1e88d0): for event 6 the answer is 0x101 when the state's `+0xa0` is set,
/// else 0.
pub fn finish_ov_on_widget_menu(c: &mut Cpu, this: u64, event: u64) -> u64 {
    if event != 6 {
        return 0;
    }
    if rd(c, this, 0xa0) == 0 { 0 } else { 0x101 }
}
pub fn race_finish_ov_on_widget_menu_a(c: &mut Cpu) {
    adapt(c, race_finish_ov_on_widget_menu_a_entry)
}

fn race_finish_ov_on_widget_menu_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(2);
    Ok(Out::raw(finish_ov_on_widget_menu(c, this, event)))
}

pub fn bassp_qual_finish_ov_on_widget_menu_a(c: &mut Cpu) {
    adapt(c, bassp_qual_finish_ov_on_widget_menu_a_entry)
}

fn bassp_qual_finish_ov_on_widget_menu_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(2);
    Ok(Out::raw(finish_ov_on_widget_menu(c, this, event)))
}

// ---------------------------------------------------------------------------------------------
// OVScreenFinalStandings_TransitionIn (0x1e6718).

/// `this + 0x9c`: set by `Init`, cleared by the first `TransitionIn`.
const FS_ACTIVE: u32 = 0x9c;
/// The race result block (`D_00535BC8`): the track-kind byte at `+0x48`, the human player count
/// at `+0x49`.
const FS_TRACK: u32 = la(0x0053_0000, 0x5bc8 + 0x48);
const FS_PLAYERS: u32 = la(0x0053_0000, 0x5bc8 + 0x49);
/// Per finishing place: the rider index (`D_00536708`).
const FS_ROW_RIDER: u32 = la(0x0053_0000, 0x6708);
/// Per human player: the place (`D_00536730`) and the "has finished" word (`D_005366A8`).
const FS_PLACE: u32 = la(0x0053_0000, 0x6730);
const FS_FINISHED: u32 = la(0x0053_0000, 0x66a8);
/// Per rider: the finishing time in frames or the score (`D_00536640`).
const FS_TIME: u32 = la(0x0053_0000, 0x6640);
/// Non-zero online (`D_00534B30`).
const FS_ONLINE: u32 = la(0x0053_0000, 0x4b30);
/// The button caption keys, indexed by button id (`D_00441D10`), and the five default ids.
const FS_BUTTON_NAMES: u32 = la(0x0044_0000, 0x1d10);
const FS_BUTTON_IDS: u32 = la(0x0047_0000, -0x19b8);
/// `gp` words: the application object, the practice flag (`D_004A213C`), the `1/60` literal.
const FS_GP_ENGINE: i32 = -0x848;
const FS_GP_PRACTICE: i32 = -0xfb4;
const FS_GP_SECONDS: i32 = -0x5794;
/// The application object's fields: library, race player, game-mode manager, string table.
const FS_ENGINE_LIBRARY: u32 = 0x78;
const FS_ENGINE_RACE: u32 = 0x84;
const FS_ENGINE_STRINGS: u32 = 0x8c;
const FS_ENGINE_MODE_MAN: u32 = 0xc0;
/// The vtable slot of `setStatic`.
const FS_SET_STATIC: u32 = 0x40;

const FS_GET_TRACK_NAME: u32 = 0x0014_4bf0;
const FS_GET_DISPLAY_NAME: u32 = 0x0014_6f88;
const FS_GET_CHAR_NAME: u32 = 0x0014_eec8;
const FS_FIXUNSSFSI: u32 = 0x0041_39f8;
const FS_FORMAT_MIN_SEC: u32 = 0x0020_a1a8;
const FS_SET_WRAPPED: u32 = 0x003a_0d00;
const FS_HIDE_OBJECT: u32 = 0x0039_e8b8;
const FS_SHOW_OBJECT: u32 = 0x0039_e948;
const FS_SET_ICON: u32 = 0x0039_9730;

// Widget names and text keys (`D_0046Exxx` / `D_004A2xxx`).
const FS_PLACE_MARK: u32 = la(0x0047_0000, -0x1ac8);
const FS_TITLE_WIDGET: u32 = la(0x0047_0000, -0x1c78);
const FS_KIND_RACE: u32 = la(0x0047_0000, -0x1ab8);
const FS_KIND_ONE: u32 = la(0x0047_0000, -0x1c68);
const FS_KIND_TWO: u32 = la(0x0047_0000, -0x1c58);
const FS_KIND_THREE: u32 = la(0x0047_0000, -0x1c40);
const FS_TITLE_FORMAT: u32 = la(0x004a_0000, 0x2140);
const FS_TITLE_FORMAT_PEAK: u32 = la(0x0047_0000, -0x1aa8);
const FS_SUBTITLE_WIDGET: u32 = la(0x004a_0000, 0x2148);
const FS_SUBTITLE_TWO: u32 = la(0x0047_0000, -0x1a98);
const FS_SUBTITLE_ONE: u32 = la(0x0047_0000, -0x1a78);
const FS_SUBTITLE_MODE1: u32 = la(0x0047_0000, -0x1a58);
const FS_SUBTITLE_MODE2: u32 = la(0x0047_0000, -0x1a40);
const FS_SUBTITLE_DEFAULT: u32 = la(0x0047_0000, -0x1a28);
const FS_SUBTITLE_PEAK: u32 = la(0x0047_0000, -0x1a10);
const FS_COLUMN_WIDGET: u32 = la(0x0047_0000, -0x19f8);
const FS_COLUMN_TIME: u32 = la(0x0047_0000, -0x19e8);
const FS_COLUMN_SCORE: u32 = la(0x0047_0000, -0x19d8);
const FS_ROW_NAME_FORMAT: u32 = la(0x004a_0000, 0x2170);
const FS_ROW_VALUE_FORMAT: u32 = la(0x0047_0000, -0x19c8);
const FS_ROW_MARK_FORMAT: u32 = la(0x004a_0000, 0x2178);
const FS_UNFINISHED: u32 = la(0x004a_0000, 0x2160);
const FS_SCORE_FORMAT: u32 = la(0x004a_0000, 0x2138);
const FS_HINT_WIDGET: u32 = la(0x0047_0000, -0x19a0);
const FS_HINT_PEAK_FIRST: u32 = la(0x0047_0000, -0x1990);
const FS_HINT_OTHER: u32 = la(0x0047_0000, -0x1978);
const FS_HINT_MODE1_UP: u32 = la(0x0047_0000, -0x1960);
const FS_HINT_MODE2_UP: u32 = la(0x0047_0000, -0x1948);
const FS_HINT_MODE1_DOWN: u32 = la(0x0047_0000, -0x1930);
const FS_HINT_MODE2_DOWN: u32 = la(0x0047_0000, -0x1910);
const FS_HINT_PRACTICE: u32 = la(0x0047_0000, -0x18f8);
const FS_HINT_FIRST: u32 = la(0x0047_0000, -0x18d8);
const FS_HINT_SECOND: u32 = la(0x0047_0000, -0x18b8);
const FS_HINT_THIRD: u32 = la(0x0047_0000, -0x1898);
const FS_HINT_WINNER: u32 = la(0x0047_0000, -0x1878);
const FS_MEDAL_ICON_KEY: u32 = la(0x0047_0000, -0x1860);
const FS_MEDAL_ONE: u32 = la(0x004a_0000, 0x2180);
const FS_MEDAL_TWO: u32 = la(0x004a_0000, 0x2188);
const FS_MEDAL_THREE: u32 = la(0x004a_0000, 0x2190);
const FS_BUTTON_FORMAT: u32 = la(0x0047_0000, -0x1b40);
const FS_BUTTON_REPLAY: u32 = la(0x0047_0000, -0x1b30);

/// The UTF-16 text at `at`, up to its NUL.
fn fs_units_at(c: &mut Cpu, at: u32) -> Vec<u16> {
    let mut units = Vec::new();
    loop {
        let unit = c.lhu(at.wrapping_add(2 * units.len() as u32)) as u16;
        if unit == 0 || units.len() >= 0x4000 {
            return units;
        }
        units.push(unit);
    }
}

/// The bytes of the C string at `at`, up to its NUL.
fn fs_bytes_at(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let byte = c.lbu(at.wrapping_add(bytes.len() as u32)) as u8;
        if byte == 0 || bytes.len() >= 0x4000 {
            return bytes;
        }
        bytes.push(byte);
    }
}

/// `UStr_FromAscii`: each (signed) byte becomes one unit.
fn fs_widen(bytes: &[u8]) -> Vec<u16> {
    bytes.iter().map(|&b| b as i8 as i16 as u16).collect()
}

/// A narrow text lent to one register-level callee (NUL-terminated, below `sp`).
fn fs_with_text<T>(c: &mut Cpu, text: &[u8], f: impl FnOnce(&mut Cpu, u64) -> R<T>) -> R<T> {
    lend(c, text.len() as u32 + 1, |c, buffer| {
        for (k, &byte) in text.iter().enumerate() {
            c.sb(buffer.wrapping_add(k as u32), byte as u64);
        }
        c.sb(buffer.wrapping_add(text.len() as u32), 0);
        f(c, sx(buffer))
    })
}

/// A UTF-16 text lent to one register-level callee (NUL-terminated, below `sp`).
fn fs_with_wide<T>(c: &mut Cpu, text: &[u16], f: impl FnOnce(&mut Cpu, u64) -> R<T>) -> R<T> {
    lend(c, 2 * text.len() as u32 + 2, |c, buffer| {
        for (k, &unit) in text.iter().enumerate() {
            c.sh(buffer.wrapping_add(2 * k as u32), unit as u64);
        }
        c.sh(buffer.wrapping_add(2 * text.len() as u32), 0);
        f(c, sx(buffer))
    })
}

/// `UStr_SprintfAsciiFmt` over an owned format: an old-code fault halts.
fn fs_format_ascii(c: &mut Cpu, format: &[u8], args: &[WArg]) -> R<Vec<u16>> {
    ustr_sprintf_ascii_checked(format, args).map_err(|fault| {
        c.fatal(0x001e_6718, &format!("UStr_SprintfAsciiFmt: {fault:?}"));
        Unwound
    })
}

/// `word = table[index]` (the index's low word scaled by 4, as the old code addressed it).
fn fs_word(c: &mut Cpu, table: u32, index: u64) -> u64 {
    c.lw(table.wrapping_add((index as u32) << 2))
}

/// `sprintf(buffer, format, value)` into an owned text.
fn fs_format_int(c: &mut Cpu, format: u32, value: u64) -> Vec<u8> {
    sprintf_guest_format(c, format, &[Arg::Int(value)])
}

/// `UIScreen_FindObject(screen, StrHash(name))` for a name formatted into an owned text: the
/// hash is computed natively, the screen is read after it as the old body did.
fn fs_find_owned(c: &mut Cpu, this: u64, name: &[u8]) -> R<u64> {
    let hash = sx(crate::ui_boundaries::str_hash_bytes(name));
    let screen = rd(c, this, SCREEN);
    call(c, FIND_OBJECT, &[screen, hash])
}

/// The localised string of `key`: the string table's slot 8 (`{ delta; fn }` at `+0x20`) called
/// with the key's hash. The table's function is read after the hash call.
fn fs_localised(c: &mut Cpu, key: u32) -> R<u64> {
    let engine = gpw(c, FS_GP_ENGINE);
    let strings = rd(c, engine, FS_ENGINE_STRINGS);
    let table = rd(c, strings, 4);
    let delta = c.lh(at(table, 0x20));
    let receiver = add32(strings, delta as u32);
    let hash = call(c, STR_HASH, &[key as u64])?;
    let target = rd(c, table, 0x24) as u32;
    call(c, target, &[receiver, hash])
}

/// `widget->setText(StrHash(key))`.
fn fs_set_text(c: &mut Cpu, widget: u64, key: u64) -> R<u64> {
    let hash = call(c, STR_HASH, &[key])?;
    call(c, SET_STRING_ID, &[widget, hash])
}

/// `*(*(*(app + 0x84) + 0xc) + 0x78)`: the race player's entry count.
fn fs_race_count(c: &mut Cpu) -> u64 {
    let engine = gpw(c, FS_GP_ENGINE);
    let race = rd(c, engine, FS_ENGINE_RACE);
    // The game module and the AI are typed state: their blocks can be stale.
    let inner = c.read_object::<GameModule, _>(race as u32, |g| g.ai);
    sx(c.read_object::<Ai, _>(inner, |a| a.riders_allocated) as u32)
}

/// What the screen reads once: the BE interfaces, the game-mode manager and the two human players.
struct Standings {
    /// `BE_GetInterface(1)` (the race player interface), low word.
    player: u64,
    /// `BE_GetInterface(0)` (the track interface).
    track_info: u64,
    /// `BE_GetInterface(2)` (the character interface), low word.
    net: u64,
    /// The game-mode manager.
    manager: u32,
    /// The manager's `heat_num`.
    mode: u64,
    /// The human player count and the track kind (signed bytes).
    players: i64,
    track: i64,
    /// The human riders' indices (the second one as a low word).
    pl0: u64,
    pl1: u64,
}

fn standings_load(c: &mut Cpu) -> R<Standings> {
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let player = sx(call(c, BE_GET_INTERFACE, &[library, 1])? as u32);
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let track_info = call(c, BE_GET_INTERFACE, &[library, 0])?;
    let library = call(c, BE_GET_INSTANCE, &[])?;
    let net = sx(call(c, BE_GET_INTERFACE, &[library, 2])? as u32);
    let engine = gpw(c, FS_GP_ENGINE);
    let manager = rd(c, engine, FS_ENGINE_MODE_MAN) as u32;
    let mode = read_game_mode_man(c, manager, |m| sx(m.heat_num as u32));
    let players = c.lb(FS_PLAYERS) as i64;
    let track = c.lb(FS_TRACK) as i64;
    Ok(Standings {
        player,
        track_info,
        net,
        manager,
        mode,
        players,
        track,
        pl0: 0,
        pl1: 0,
    })
}

/// The first block: on the pairs and peak events the place marker widget is shown and moved to
/// `y = 200`.
fn standings_place_mark(c: &mut Cpu, this: u64, s: &Standings) -> R<()> {
    let marked = (s.track != 0 && s.players == 2) || s.track == 5 || s.track == 6;
    if !marked {
        return Ok(());
    }
    let object = find_named(c, this, FS_PLACE_MARK as u64)?;
    wcall(c, object, SET_VISIBLE, &[1])?;
    // `position = (x, 200.0, z)`: only the height changes.
    for (k, byte) in 200.0f32.to_bits().to_le_bytes().into_iter().enumerate() {
        c.sb(at(object, 0x48 + k as u32), byte as u64);
    }
    Ok(())
}

/// The title: "<track name> - <event kind>" (just the name for the peak events).
fn standings_title(c: &mut Cpu, this: u64, s: &Standings) -> R<()> {
    let widget = find_named(c, this, FS_TITLE_WIDGET as u64)?;
    let track_name = call(c, FS_GET_TRACK_NAME, &[s.track_info])?;
    let name = fs_widen(&fs_bytes_at(c, track_name as u32));
    let key = match s.track {
        0 | 5 => Some(FS_KIND_RACE),
        1 => Some(FS_KIND_ONE),
        2 => Some(FS_KIND_TWO),
        3 => Some(FS_KIND_THREE),
        _ => None,
    };
    let kind = match key {
        Some(key) => fs_localised(c, key)? as u32,
        None => 0,
    };
    let kind = (kind != 0).then(|| fs_units_at(c, kind));
    let title = if s.track == 6 {
        let format = fs_bytes_at(c, FS_TITLE_FORMAT_PEAK);
        fs_format_ascii(c, &format, &[WArg::Wide(Some(name.as_slice()))])?
    } else {
        let format = fs_bytes_at(c, FS_TITLE_FORMAT);
        let args = [
            WArg::Wide(Some(name.as_slice())),
            WArg::Wide(kind.as_deref()),
        ];
        fs_format_ascii(c, &format, &args)?
    };
    fs_with_wide(c, &title, |c, buffer| {
        call(c, SET_TEXT_BUFFER, &[widget, buffer])
    })?;
    Ok(())
}

/// The subtitle (by player count and event mode) and the results column caption.
fn standings_captions(c: &mut Cpu, this: u64, s: &Standings) -> R<()> {
    let widget = find_named(c, this, FS_SUBTITLE_WIDGET as u64)?;
    let key = if s.players == 2 {
        Some(FS_SUBTITLE_TWO)
    } else if s.players == 1 {
        Some(FS_SUBTITLE_ONE)
    } else if s.track == 0 {
        match s.mode {
            1 => Some(FS_SUBTITLE_MODE1),
            2 => Some(FS_SUBTITLE_MODE2),
            3 => Some(FS_SUBTITLE_DEFAULT),
            _ => None,
        }
    } else if s.track == 5 || s.track == 6 {
        Some(FS_SUBTITLE_PEAK)
    } else {
        Some(FS_SUBTITLE_DEFAULT)
    };
    if let Some(key) = key {
        fs_set_text(c, widget, key as u64)?;
    }
    let widget = find_named(c, this, FS_COLUMN_WIDGET as u64)?;
    let key = if s.track == 0 || s.track == 5 {
        FS_COLUMN_TIME
    } else {
        FS_COLUMN_SCORE
    };
    fs_set_text(c, widget, key as u64)?;
    Ok(())
}

/// How many result rows the event shows (the rest are hidden).
fn standings_row_count(c: &mut Cpu, s: &Standings) -> i64 {
    if s.track == 5 || s.track == 6 {
        2
    } else if s.track == 0 {
        fs_race_count(c) as i64
    } else if s.players == 2 {
        2
    } else {
        6
    }
}

/// `time_frames / 60` as the seconds argument of `FE_FormatMinSec`: the word is converted as an
/// unsigned int (`cvt.s.w`, halved and doubled when the sign bit is set), scaled by the `1/60`
/// literal and truncated by `__fixunssfsi`.
fn fs_frames_to_seconds(c: &mut Cpu, raw: u64) -> R<u64> {
    if (raw as i64) < 0 {
        let half = (raw & 1) | sx((raw as u32) >> 1);
        c.f[0] = half as u32;
        c.cvt_s_w(0, 0);
        c.add_s(0, 0, 0);
    } else {
        c.f[0] = raw as u32;
        c.cvt_s_w(0, 0);
    }
    let literal = gp_at(c, FS_GP_SECONDS);
    c.lwc1(12, literal);
    c.mul_s(12, 0, 12);
    call(c, FS_FIXUNSSFSI, &[])
}

/// One shown result row `i`: the name label and the time/score label. Returns whether the row
/// shows a player who has not finished (`"--"`): the screen then offers the "wait" button.
fn standings_row_shown(c: &mut Cpu, this: u64, s: &Standings, i: u64) -> R<bool> {
    let rider = fs_word(c, FS_ROW_RIDER, i);
    let name = fs_format_int(c, FS_ROW_NAME_FORMAT, i + 1);
    let label = fs_find_owned(c, this, &name)?;
    let place0 = fs_word(c, FS_PLACE, s.pl0);
    let place1 = fs_word(c, FS_PLACE, s.pl1);
    let mut finished = false;
    if i == place0 {
        finished = fs_word(c, FS_FINISHED, s.pl0) != 0;
    } else if s.players == 2 && i == place1 {
        finished = fs_word(c, FS_FINISHED, s.pl1) != 0;
    }
    let human = if s.players == 2 && i == place0 {
        Some(s.pl0)
    } else if s.players == 2 && i == place1 {
        Some(s.pl1)
    } else {
        None
    };
    let text = match human {
        Some(index) => call(c, FS_GET_DISPLAY_NAME, &[s.player, index])?,
        None => {
            let (character, outfit) = fs_rider_characters(c, s.manager, rider as u32);
            call(c, FS_GET_CHAR_NAME, &[s.net, character, outfit])?
        }
    };
    call(c, SET_STRING, &[label, text])?;
    let name = fs_format_int(c, FS_ROW_VALUE_FORMAT, i + 1);
    let value = fs_find_owned(c, this, &name)?;
    if finished {
        call(c, SET_STRING, &[value, FS_UNFINISHED as u64])?;
        return Ok(true);
    }
    let raw = fs_word(c, FS_TIME, rider);
    if s.track == 0 || s.track == 5 {
        let seconds = fs_frames_to_seconds(c, raw)?;
        let text = call(c, FS_FORMAT_MIN_SEC, &[seconds])?;
        call(c, SET_STRING, &[value, text])?;
    } else {
        let text = sprintf_guest_format(c, FS_SCORE_FORMAT, &[Arg::Int(raw)]);
        fs_with_text(c, &text, |c, buffer| call(c, SET_STRING, &[value, buffer]))?;
    }
    Ok(false)
}

/// A result row past the shown count: its three widgets are hidden.
fn standings_row_hidden(c: &mut Cpu, this: u64, i: u64) -> R<()> {
    for format in [FS_ROW_NAME_FORMAT, FS_ROW_VALUE_FORMAT, FS_ROW_MARK_FORMAT] {
        let name = fs_format_int(c, format, i + 1);
        fs_with_text(c, &name, |c, buffer| {
            call(c, FS_HIDE_OBJECT, &[this, buffer])
        })?;
    }
    Ok(())
}

/// The six result rows. Returns whether a shown row held a finished player.
fn standings_rows(c: &mut Cpu, this: u64, s: &Standings) -> R<bool> {
    let count = standings_row_count(c, s);
    let mut done = false;
    for i in 0..6u64 {
        if (i as i64) < count {
            done |= standings_row_shown(c, this, s, i)?;
        } else {
            standings_row_hidden(c, this, i)?;
        }
    }
    Ok(done)
}

/// The hint line under the table. Sets the first button id (`ids[0]`) for the event kind.
fn standings_hint(
    c: &mut Cpu,
    this: u64,
    s: &Standings,
    same: bool,
    done: bool,
    ids: &mut [u64; 5],
) -> R<()> {
    let widget = find_named(c, this, FS_HINT_WIDGET as u64)?;
    if s.players != 2 {
        let place = fs_word(c, FS_PLACE, s.pl0);
        let key = if s.track == 5 || s.track == 6 {
            if place == 0 {
                FS_HINT_PEAK_FIRST
            } else {
                FS_HINT_OTHER
            }
        } else if s.track == 0 && (s.mode as i64) < 3 {
            if (place as i64) < 3 {
                ids[0] = 1;
                if s.mode == 1 {
                    FS_HINT_MODE1_UP
                } else {
                    FS_HINT_MODE2_UP
                }
            } else if s.mode == 1 {
                FS_HINT_MODE1_DOWN
            } else {
                FS_HINT_MODE2_DOWN
            }
        } else if gpw(c, FS_GP_PRACTICE) != 0 {
            FS_HINT_PRACTICE
        } else {
            match place {
                0 => FS_HINT_FIRST,
                1 => FS_HINT_SECOND,
                2 => FS_HINT_THIRD,
                _ => FS_HINT_OTHER,
            }
        };
        fs_set_text(c, widget, key as u64)?;
        if s.players == 1 {
            ids[0] = 3;
        }
    } else {
        ids[0] = 3;
        let count = fs_race_count(c) as i64;
        if count != s.players || same {
            wcall(c, widget, SET_VISIBLE, &[0])?;
        } else {
            let place0 = fs_word(c, FS_PLACE, s.pl0) as i64;
            let place1 = fs_word(c, FS_PLACE, s.pl1) as i64;
            let winner = if place0 < place1 { s.pl0 } else { s.pl1 };
            let text = call(c, FS_GET_DISPLAY_NAME, &[s.player, winner])?;
            let name = fs_widen(&fs_bytes_at(c, text as u32));
            let format = fs_localised(c, FS_HINT_WINNER)?;
            let message =
                ustr_sprintf_guest_format(c, format as u32, &[WArg::Wide(Some(name.as_slice()))]);
            fs_with_wide(c, &message, |c, buffer| {
                call(c, FS_SET_WRAPPED, &[widget, buffer])
            })?;
        }
    }
    if done && s.players != 2 && s.players != 1 {
        ids[0] = 2;
    }
    Ok(())
}

/// Shows the medal widget of `place` (0, 1 or 2; the others have none).
fn standings_show_medal(c: &mut Cpu, this: u64, place: u64) -> R<()> {
    let name = match place {
        0 => FS_MEDAL_ONE,
        1 => FS_MEDAL_TWO,
        2 => FS_MEDAL_THREE,
        _ => return Ok(()),
    };
    call(c, FS_SHOW_OBJECT, &[this, name as u64])?;
    Ok(())
}

/// The three medal widgets: all hidden, then those of the winning player(s) shown.
fn standings_medals(c: &mut Cpu, this: u64, s: &Standings, same: bool) -> R<()> {
    for name in [FS_MEDAL_ONE, FS_MEDAL_TWO, FS_MEDAL_THREE] {
        call(c, FS_HIDE_OBJECT, &[this, name as u64])?;
    }
    let place0 = fs_word(c, FS_PLACE, s.pl0);
    let place1 = fs_word(c, FS_PLACE, s.pl1);
    let mut show1 = !(s.players != 2 && (s.track == 5 || s.track == 6) && place0 != 0);
    let mut show2 = false;
    if (s.pl1 as i64) != -1 && s.players == 2 {
        show2 = true;
        if (1..=3).contains(&s.track) || s.track == 5 || s.track == 6 {
            if (place0 as i64) < (place1 as i64) {
                show2 = false;
            } else {
                show1 = false;
            }
        }
    }
    if same {
        show1 = false;
        show2 = false;
    }
    if s.mode == 3 || s.track == 5 || s.track == 6 {
        if show1 {
            standings_show_medal(c, this, place0)?;
            if s.players == 0 && gpw(c, FS_GP_PRACTICE) != 0 {
                let widget = find_named(c, this, FS_MEDAL_ONE as u64)?;
                let hash = call(c, STR_HASH, &[FS_MEDAL_ICON_KEY as u64])?;
                call(c, FS_SET_ICON, &[widget, hash])?;
            }
        }
        if show2 {
            standings_show_medal(c, this, place1)?;
        }
    }
    Ok(())
}

/// The five buttons: the caption of the button id (the net page shows only the first, with id
/// 8); each button's `+0x18` holds its id.
fn standings_buttons(c: &mut Cpu, this: u64, s: &Standings, ids: &[u64; 5]) -> R<()> {
    for i in 0..5usize {
        let name = fs_format_int(c, FS_BUTTON_FORMAT, i as u64);
        let button = fs_find_owned(c, this, &name)?;
        if button == 0 {
            continue;
        }
        let engine = gpw(c, FS_GP_ENGINE);
        let library = rd(c, engine, FS_ENGINE_LIBRARY);
        call(c, BE_GET_INTERFACE, &[library, 7])?;
        if c.lw(FS_ONLINE) != 0 {
            if i < 1 {
                let id = 8u64;
                let key = fs_word(c, FS_BUTTON_NAMES, id);
                fs_set_text(c, button, key)?;
                wr(c, button, 0x18, id);
            } else {
                wcall(c, button, SET_VISIBLE, &[0])?;
                wcall(c, button, FS_SET_STATIC, &[1])?;
            }
        } else {
            // `i < 5` always: every button has a caption offline.
            let key = fs_word(c, FS_BUTTON_NAMES, ids[i]);
            fs_set_text(c, button, key)?;
            if i == 0 && ids[0] == 1 && read_game_mode_man(c, s.manager, |m| m.next_heat) == 3 {
                fs_set_text(c, button, FS_BUTTON_REPLAY as u64)?;
            }
            wr(c, button, 0x18, ids[i]);
        }
    }
    Ok(())
}

/// `OVScreenFinalStandings_TransitionIn(this)` (0x1e6718): the first time the screen is shown
/// (`this + 0x9c`, set by `Init`) it fills the title, subtitle, result rows, hint line, medals
/// and the five buttons from the race result. Returns 0.
///
/// Every formatted widget name and text is an owned value (the old body's `sprintf`, `StrHash`,
/// `UStr_FromAscii` and `UStr_Sprintf*` buffers lived in its frame); a text that a register-level
/// callee takes is lent to that one call.
pub fn final_standings_transition_in(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, FS_ACTIVE) == 0 {
        return Ok(0);
    }
    wr(c, this, FS_ACTIVE, 0);
    let mut s = standings_load(c)?;
    standings_place_mark(c, this, &s)?;
    standings_title(c, this, &s)?;
    standings_captions(c, this, &s)?;
    s.pl0 = call(c, RACE_INTERFACE_RANK_NAME, &[s.player, 0])?;
    s.pl1 = sx(call(c, RACE_INTERFACE_RANK_NAME, &[s.player, 1])? as u32);
    let done = standings_rows(c, this, &s)?;
    let mut ids = [0u64; 5];
    for (k, id) in ids.iter_mut().enumerate() {
        *id = c.lw(FS_BUTTON_IDS + 4 * k as u32);
    }
    let same = s.players == 2
        && s.track != 0
        && s.track != 5
        && fs_word(c, FS_TIME, s.pl0) == fs_word(c, FS_TIME, s.pl1);
    standings_hint(c, this, &s, same, done, &mut ids)?;
    standings_medals(c, this, &s, same)?;
    standings_buttons(c, this, &s, &ids)?;
    Ok(0)
}
pub fn final_standings_transition_in_a(c: &mut Cpu) {
    adapt(c, final_standings_transition_in_a_entry)
}

fn final_standings_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(final_standings_transition_in(c, this)?))
}

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_0508, keyboard_screen_ctor_a, "KeyboardScreen_ctor"),
    (
        0x0018_0678,
        keyboard_screen_cursor_right_a,
        "KeyboardScreen_CursorRight",
    ),
    (
        0x0018_06d8,
        keyboard_screen_cursor_up_a,
        "KeyboardScreen_CursorUp",
    ),
    (
        0x0018_0768,
        keyboard_screen_cursor_down_a,
        "KeyboardScreen_CursorDown",
    ),
    (
        0x0018_07c8,
        keyboard_screen_toggle_caps_a,
        "KeyboardScreen_ToggleCaps",
    ),
    (
        0x0018_07d8,
        keyboard_screen_build_masked_text_a,
        "KeyboardScreen_BuildMaskedText",
    ),
    (
        0x001c_e6f0,
        trophy_room_count_event_entries_a,
        "cFEStateTrophyRoom_CountEventEntries",
    ),
    (
        0x001d_eb80,
        video_calibration_transition_in_a,
        "cFEPopupVideoCalibration_TransitionIn",
    ),
    (
        0x001d_eb88,
        video_calibration_transition_out_a,
        "cFEPopupVideoCalibration_TransitionOut",
    ),
    (
        0x001d_eb90,
        video_calibration_init_a,
        "cFEPopupVideoCalibration_Init",
    ),
    (
        0x001d_ec68,
        video_calibration_handle_input_a,
        "cFEPopupVideoCalibration_HandleInput",
    ),
    (
        0x001d_f440,
        rule_select_member_dtor_a,
        "RuleSelectMember_dtor",
    ),
    (
        0x001d_f470,
        bragging_rights_ctor_2_a,
        "cFEStateBraggingRights_ctor_2",
    ),
    (
        0x001d_f4e8,
        bragging_rights_dtor_a,
        "cFEStateBraggingRights_dtor",
    ),
    (
        0x001d_f578,
        bragging_rights_v13_a,
        "cFEStateBraggingRights_v13",
    ),
    (
        0x001d_f710,
        net_quick_messages_ctor_2_a,
        "cFEStateNetQuickMessages_ctor_2",
    ),
    (
        0x001d_f750,
        net_quick_messages_dtor_a,
        "cFEStateNetQuickMessages_dtor",
    ),
    (
        0x001d_fbc0,
        trading_cards_ctor_2_a,
        "cFEStateRewardGalleryTradingCards_ctor_2",
    ),
    (
        0x001d_fbf8,
        trading_cards_dtor_a,
        "cFEStateRewardGalleryTradingCards_dtor",
    ),
    (
        0x001d_fc58,
        trading_cards_get_item_record_a,
        "cFEStateRewardGalleryTradingCards_GetItemRecord",
    ),
    (
        0x001d_fc68,
        trading_cards_get_item_price_a,
        "cFEStateRewardGalleryTradingCards_GetItemPrice",
    ),
    (
        0x001d_fc80,
        trading_cards_get_item_field0e_a,
        "cFEStateRewardGalleryTradingCards_GetItemField0E",
    ),
    (
        0x001d_fc88,
        trading_cards_get_item_name_a,
        "cFEStateRewardGalleryTradingCards_GetItemName",
    ),
    (
        0x001e_01d8,
        trophy_room_ctor_2_a,
        "cFEStateTrophyRoom_ctor_2",
    ),
    (0x001e_0210, trophy_room_dtor_a, "cFEStateTrophyRoom_dtor"),
    (
        0x001e_0268,
        rewards_room_ctor_2_a,
        "cFEStateRewardsRoom_ctor_2",
    ),
    (0x001e_02a0, rewards_room_dtor_a, "cFEStateRewardsRoom_dtor"),
    (
        0x001e_0510,
        audio_options_ctor_2_a,
        "cFEStateAudioOptions_ctor_2",
    ),
    (
        0x001e_0548,
        audio_options_dtor_a,
        "cFEStateAudioOptions_dtor",
    ),
    (0x001e_0780, ov_ui_sound_v01_a, "OVUISound_v01"),
    (0x001e_07b0, ov_ui_sound_v03_a, "OVUISound_v03"),
    (0x001e_07b8, ov_ui_sound_v04_a, "OVUISound_v04"),
    (
        0x001e_0880,
        use_existing_account_ctor_2_a,
        "cFEUseExistingAccount_ctor_2",
    ),
    (
        0x001e_08d0,
        use_existing_account_v29_a,
        "cFEUseExistingAccount_v29",
    ),
    (
        0x001e_0950,
        challenge_popup_ctor_2_a,
        "cFEStateChallengePopup_ctor_2",
    ),
    (
        0x001e_09a0,
        challenge_popup_dtor_a,
        "cFEStateChallengePopup_dtor",
    ),
    (
        0x001e_0a00,
        challenge_popup_transition_out_a,
        "cFEStateChallengePopup_TransitionOut",
    ),
    (
        0x001e_0c90,
        net_account_mem_transition_in_a,
        "cFEStateNetAccountMem_TransitionIn",
    ),
    (
        0x001e_0c98,
        net_account_mem_transition_out_a,
        "cFEStateNetAccountMem_TransitionOut",
    ),
    (
        0x001e_0f60,
        net_messenger_ctor_2_a,
        "cFEStateNetMessenger_ctor_2",
    ),
    (
        0x001e_0fb8,
        net_messenger_transition_out_a,
        "cFEStateNetMessenger_TransitionOut",
    ),
    (
        0x001e_0fc0,
        net_messenger_transition_in_a,
        "cFEStateNetMessenger_TransitionIn",
    ),
    (0x001e_51d0, view_popup_ctor_a, "cOVState_ViewPopup_ctor"),
    (0x001e_5248, view_popup_init_a, "cOVState_ViewPopup_Init"),
    (
        0x001e_52b0,
        view_popup_update_a,
        "cOVState_ViewPopup_Update",
    ),
    (
        0x001e_52d0,
        view_popup_transition_in_a,
        "cOVState_ViewPopup_TransitionIn",
    ),
    (
        0x001e_52f8,
        view_popup_on_widget_created_a,
        "cOVState_ViewPopup_OnWidgetCreated",
    ),
    (
        0x001e_5428,
        view_popup_show_message_a,
        "cOVState_ViewPopup_ShowMessage",
    ),
    (
        0x001e_55d0,
        view_popup_set_subject_a,
        "cOVState_ViewPopup_SetSubject",
    ),
    (
        0x001e_5780,
        view_popup_set_body_a,
        "cOVState_ViewPopup_SetBody",
    ),
    (
        0x001e_5800,
        view_popup_on_widget_action_a,
        "cOVState_ViewPopup_OnWidgetAction",
    ),
    (
        0x001e_5a18,
        view_popup_on_widget_notify_a,
        "cOVState_ViewPopup_OnWidgetNotify",
    ),
    (
        0x001e_5638,
        view_popup_set_variant_subject_a,
        "cOVState_ViewPopup_SetVariantSubject",
    ),
    (
        0x001e_58e0,
        view_popup_show_next_a,
        "cOVState_ViewPopup_ShowNext",
    ),
    (
        0x001e_5aa0,
        view_popup_get_group_variant_a,
        "cOVState_ViewPopup_GetGroupVariant",
    ),
    (
        0x001e_6668,
        final_standings_init_a,
        "OVScreenFinalStandings_Init",
    ),
    (
        0x001e_6718,
        final_standings_transition_in_a,
        "OVScreenFinalStandings_TransitionIn",
    ),
    (
        0x001e_7558,
        final_standings_on_widget_created_a,
        "OVScreenFinalStandings_OnWidgetCreated",
    ),
    (
        0x001e_75d0,
        final_standings_on_activate_a,
        "OVScreenFinalStandings_OnActivate",
    ),
    (
        0x001e_7920,
        final_standings_on_deactivate_a,
        "OVScreenFinalStandings_OnDeactivate",
    ),
    (
        0x001e_7928,
        final_standings_update_a,
        "OVScreenFinalStandings_Update",
    ),
    (
        0x001e_7aa8,
        final_standings_handle_input_a,
        "OVScreenFinalStandings_HandleInput",
    ),
    (
        0x001e_7b78,
        final_standings_on_widget_notify_a,
        "OVScreenFinalStandings_OnWidgetNotify",
    ),
    (
        0x001e_7b88,
        final_standings_on_widget_action_a,
        "OVScreenFinalStandings_OnWidgetAction",
    ),
    (
        0x001e_81b0,
        race_finish_ov_on_widget_menu_a,
        "cOVState_RACE_FINISHOV_onWidgetMenu",
    ),
    (
        0x001e_88d0,
        bassp_qual_finish_ov_on_widget_menu_a,
        "cOVState_BASSSP_QUAL_FINISHOV_onWidgetMenu",
    ),
    (
        0x0021_cb08,
        view_popup_ctor_2_a,
        "cOVState_ViewPopup_ctor_2",
    ),
    (0x0021_cb40, view_popup_dtor_a, "cOVState_ViewPopup_dtor"),
    (
        0x0021_cb68,
        view_popup_transition_out_a,
        "cOVState_ViewPopup_TransitionOut",
    ),
    (
        0x0021_cd70,
        final_standings_dtor_a,
        "OVScreenFinalStandings_dtor",
    ),
    (
        0x0021_cd98,
        final_standings_ctor_a,
        "OVScreenFinalStandings_ctor",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x0018_0508, keyboard_screen_ctor_a, "KeyboardScreen_ctor"),
    (
        0x0018_0678,
        keyboard_screen_cursor_right_a,
        "KeyboardScreen_CursorRight",
    ),
    (
        0x0018_06d8,
        keyboard_screen_cursor_up_a,
        "KeyboardScreen_CursorUp",
    ),
    (
        0x0018_0768,
        keyboard_screen_cursor_down_a,
        "KeyboardScreen_CursorDown",
    ),
    (
        0x0018_07c8,
        keyboard_screen_toggle_caps_a,
        "KeyboardScreen_ToggleCaps",
    ),
    (
        0x0018_07d8,
        keyboard_screen_build_masked_text_a,
        "KeyboardScreen_BuildMaskedText",
    ),
    (
        0x001c_e6f0,
        trophy_room_count_event_entries_a,
        "cFEStateTrophyRoom_CountEventEntries",
    ),
    (
        0x001d_eb80,
        video_calibration_transition_in_a,
        "cFEPopupVideoCalibration_TransitionIn",
    ),
    (
        0x001d_eb88,
        video_calibration_transition_out_a,
        "cFEPopupVideoCalibration_TransitionOut",
    ),
    (
        0x001d_eb90,
        video_calibration_init_a,
        "cFEPopupVideoCalibration_Init",
    ),
    (
        0x001d_ec68,
        video_calibration_handle_input_a,
        "cFEPopupVideoCalibration_HandleInput",
    ),
    (
        0x001d_f440,
        rule_select_member_dtor_a,
        "RuleSelectMember_dtor",
    ),
    (
        0x001d_f470,
        bragging_rights_ctor_2_a,
        "cFEStateBraggingRights_ctor_2",
    ),
    (
        0x001d_f4e8,
        bragging_rights_dtor_a,
        "cFEStateBraggingRights_dtor",
    ),
    (
        0x001d_f578,
        bragging_rights_v13_a,
        "cFEStateBraggingRights_v13",
    ),
    (
        0x001d_f710,
        net_quick_messages_ctor_2_a,
        "cFEStateNetQuickMessages_ctor_2",
    ),
    (
        0x001d_f750,
        net_quick_messages_dtor_a,
        "cFEStateNetQuickMessages_dtor",
    ),
    (
        0x001d_fbc0,
        trading_cards_ctor_2_a,
        "cFEStateRewardGalleryTradingCards_ctor_2",
    ),
    (
        0x001d_fbf8,
        trading_cards_dtor_a,
        "cFEStateRewardGalleryTradingCards_dtor",
    ),
    (
        0x001d_fc58,
        trading_cards_get_item_record_a,
        "cFEStateRewardGalleryTradingCards_GetItemRecord",
    ),
    (
        0x001d_fc68,
        trading_cards_get_item_price_a,
        "cFEStateRewardGalleryTradingCards_GetItemPrice",
    ),
    (
        0x001d_fc80,
        trading_cards_get_item_field0e_a,
        "cFEStateRewardGalleryTradingCards_GetItemField0E",
    ),
    (
        0x001d_fc88,
        trading_cards_get_item_name_a,
        "cFEStateRewardGalleryTradingCards_GetItemName",
    ),
    (
        0x001e_01d8,
        trophy_room_ctor_2_a,
        "cFEStateTrophyRoom_ctor_2",
    ),
    (0x001e_0210, trophy_room_dtor_a, "cFEStateTrophyRoom_dtor"),
    (
        0x001e_0268,
        rewards_room_ctor_2_a,
        "cFEStateRewardsRoom_ctor_2",
    ),
    (0x001e_02a0, rewards_room_dtor_a, "cFEStateRewardsRoom_dtor"),
    (
        0x001e_0510,
        audio_options_ctor_2_a,
        "cFEStateAudioOptions_ctor_2",
    ),
    (
        0x001e_0548,
        audio_options_dtor_a,
        "cFEStateAudioOptions_dtor",
    ),
    (0x001e_0780, ov_ui_sound_v01_a, "OVUISound_v01"),
    (0x001e_07b0, ov_ui_sound_v03_a, "OVUISound_v03"),
    (0x001e_07b8, ov_ui_sound_v04_a, "OVUISound_v04"),
    (
        0x001e_0880,
        use_existing_account_ctor_2_a,
        "cFEUseExistingAccount_ctor_2",
    ),
    (
        0x001e_08d0,
        use_existing_account_v29_a,
        "cFEUseExistingAccount_v29",
    ),
    (
        0x001e_0950,
        challenge_popup_ctor_2_a,
        "cFEStateChallengePopup_ctor_2",
    ),
    (
        0x001e_09a0,
        challenge_popup_dtor_a,
        "cFEStateChallengePopup_dtor",
    ),
    (
        0x001e_0a00,
        challenge_popup_transition_out_a,
        "cFEStateChallengePopup_TransitionOut",
    ),
    (
        0x001e_0c90,
        net_account_mem_transition_in_a,
        "cFEStateNetAccountMem_TransitionIn",
    ),
    (
        0x001e_0c98,
        net_account_mem_transition_out_a,
        "cFEStateNetAccountMem_TransitionOut",
    ),
    (
        0x001e_0f60,
        net_messenger_ctor_2_a,
        "cFEStateNetMessenger_ctor_2",
    ),
    (
        0x001e_0fb8,
        net_messenger_transition_out_a,
        "cFEStateNetMessenger_TransitionOut",
    ),
    (
        0x001e_0fc0,
        net_messenger_transition_in_a,
        "cFEStateNetMessenger_TransitionIn",
    ),
    (0x001e_51d0, view_popup_ctor_a, "cOVState_ViewPopup_ctor"),
    (0x001e_5248, view_popup_init_a, "cOVState_ViewPopup_Init"),
    (
        0x001e_52b0,
        view_popup_update_a,
        "cOVState_ViewPopup_Update",
    ),
    (
        0x001e_52d0,
        view_popup_transition_in_a,
        "cOVState_ViewPopup_TransitionIn",
    ),
    (
        0x001e_52f8,
        view_popup_on_widget_created_a,
        "cOVState_ViewPopup_OnWidgetCreated",
    ),
    (
        0x001e_5428,
        view_popup_show_message_a,
        "cOVState_ViewPopup_ShowMessage",
    ),
    (
        0x001e_55d0,
        view_popup_set_subject_a,
        "cOVState_ViewPopup_SetSubject",
    ),
    (
        0x001e_5780,
        view_popup_set_body_a,
        "cOVState_ViewPopup_SetBody",
    ),
    (
        0x001e_5800,
        view_popup_on_widget_action_a,
        "cOVState_ViewPopup_OnWidgetAction",
    ),
    (
        0x001e_5a18,
        view_popup_on_widget_notify_a,
        "cOVState_ViewPopup_OnWidgetNotify",
    ),
    (
        0x001e_5638,
        view_popup_set_variant_subject_a,
        "cOVState_ViewPopup_SetVariantSubject",
    ),
    (
        0x001e_58e0,
        view_popup_show_next_a,
        "cOVState_ViewPopup_ShowNext",
    ),
    (
        0x001e_5aa0,
        view_popup_get_group_variant_a,
        "cOVState_ViewPopup_GetGroupVariant",
    ),
    (
        0x001e_6668,
        final_standings_init_a,
        "OVScreenFinalStandings_Init",
    ),
    (
        0x001e_6718,
        final_standings_transition_in_a,
        "OVScreenFinalStandings_TransitionIn",
    ),
    (
        0x001e_7558,
        final_standings_on_widget_created_a,
        "OVScreenFinalStandings_OnWidgetCreated",
    ),
    (
        0x001e_75d0,
        final_standings_on_activate_a,
        "OVScreenFinalStandings_OnActivate",
    ),
    (
        0x001e_7920,
        final_standings_on_deactivate_a,
        "OVScreenFinalStandings_OnDeactivate",
    ),
    (
        0x001e_7928,
        final_standings_update_a,
        "OVScreenFinalStandings_Update",
    ),
    (
        0x001e_7aa8,
        final_standings_handle_input_a,
        "OVScreenFinalStandings_HandleInput",
    ),
    (
        0x001e_7b78,
        final_standings_on_widget_notify_a,
        "OVScreenFinalStandings_OnWidgetNotify",
    ),
    (
        0x001e_7b88,
        final_standings_on_widget_action_a,
        "OVScreenFinalStandings_OnWidgetAction",
    ),
    (
        0x001e_81b0,
        race_finish_ov_on_widget_menu_a,
        "cOVState_RACE_FINISHOV_onWidgetMenu",
    ),
    (
        0x001e_88d0,
        bassp_qual_finish_ov_on_widget_menu_a,
        "cOVState_BASSSP_QUAL_FINISHOV_onWidgetMenu",
    ),
    (
        0x0021_cb08,
        view_popup_ctor_2_a,
        "cOVState_ViewPopup_ctor_2",
    ),
    (0x0021_cb40, view_popup_dtor_a, "cOVState_ViewPopup_dtor"),
    (
        0x0021_cb68,
        view_popup_transition_out_a,
        "cOVState_ViewPopup_TransitionOut",
    ),
    (
        0x0021_cd70,
        final_standings_dtor_a,
        "OVScreenFinalStandings_dtor",
    ),
    (
        0x0021_cd98,
        final_standings_ctor_a,
        "OVScreenFinalStandings_ctor",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};

    // This module's private data range, gate word and magic (assignments.json, writer 6).
    const DATA: u32 = 0x0134_0000;
    const GATE: u32 = 0x0134_f000;
    /// The name the view popup's small-data word points at.
    const GP_NAME: u32 = DATA + 0xc000;
    const MAGIC: u32 = 0x4e31_3606;
    const THIS: u32 = DATA;
    const ENGINE_OBJ: u32 = DATA + 0x1000;
    const SCREEN_OBJ: u32 = DATA + 0x1100;
    const OWNER_OBJ: u32 = DATA + 0x1200;
    const OWNER_VT: u32 = DATA + 0x1400;
    const WIDGETS: u32 = DATA + 0x2000;
    const WIDGET_VT: u32 = DATA + 0x3000;
    const STATE_VT: u32 = DATA + 0x3200;
    const INPUT_OBJ: u32 = DATA + 0x3400;
    const INPUT_VT: u32 = DATA + 0x3500;
    const APP_OBJ: u32 = DATA + 0x3700;
    const RECV_OBJ: u32 = DATA + 0x3800;
    const RECV_VT: u32 = DATA + 0x3900;
    const PLAYER_OBJ: u32 = DATA + 0x3b00;
    const GSTATE_OBJ: u32 = DATA + 0x3c00;
    const CLOCK_OBJ: u32 = DATA + 0x3d00;
    const IFACE_OBJ: u32 = DATA + 0x3e00;
    const IFACE_VT: u32 = DATA + 0x4000;
    const ANSWERS: u32 = DATA + 0x4400;
    const COUNT: u32 = DATA + 0x4800;
    const UNWIND_AT: u32 = DATA + 0x4804;
    const SEED: u32 = DATA + 0x4808;
    const RESULT: u32 = DATA + 0x4810;
    /// Every virtual slot of the fixture's tables points at this hooked, otherwise unused target.
    const VIRT: u32 = 0x0020_0ac0;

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

    // Every guest callee of the candidates: the callees answer from a per-seed table.
    fake_slots!(
        (
            fake_00146e98,
            s01,
            OVERRIDE_00146E98,
            f_00146e98__generated,
            0x0014_6e98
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
            fake_001926f0,
            s02,
            OVERRIDE_001926F0,
            f_001926f0__generated,
            0x0019_26f0
        ),
        (
            fake_001a8500,
            s03,
            OVERRIDE_001A8500,
            f_001a8500__generated,
            0x001a_8500
        ),
        (
            fake_001a85d0,
            s03,
            OVERRIDE_001A85D0,
            f_001a85d0__generated,
            0x001a_85d0
        ),
        (
            fake_001d00c0,
            s04,
            OVERRIDE_001D00C0,
            f_001d00c0__generated,
            0x001d_00c0
        ),
        (
            fake_001d4b20,
            s04,
            OVERRIDE_001D4B20,
            f_001d4b20__generated,
            0x001d_4b20
        ),
        (
            fake_001dd580,
            s04,
            OVERRIDE_001DD580,
            f_001dd580__generated,
            0x001d_d580
        ),
        (
            fake_001dfac8,
            s04,
            OVERRIDE_001DFAC8,
            f_001dfac8__generated,
            0x001d_fac8
        ),
        (
            fake_001e2dc0,
            s04,
            OVERRIDE_001E2DC0,
            f_001e2dc0__generated,
            0x001e_2dc0
        ),
        (
            fake_001e2ea0,
            s04,
            OVERRIDE_001E2EA0,
            f_001e2ea0__generated,
            0x001e_2ea0
        ),
        (
            fake_001e3268,
            s04,
            OVERRIDE_001E3268,
            f_001e3268__generated,
            0x001e_3268
        ),
        (
            fake_001e5428,
            s04,
            OVERRIDE_001E5428,
            f_001e5428__generated,
            0x001e_5428
        ),
        (
            fake_001e55d0,
            s04,
            OVERRIDE_001E55D0,
            f_001e55d0__generated,
            0x001e_55d0
        ),
        (
            fake_001e5638,
            s04,
            OVERRIDE_001E5638,
            f_001e5638__generated,
            0x001e_5638
        ),
        (
            fake_001e5780,
            s04,
            OVERRIDE_001E5780,
            f_001e5780__generated,
            0x001e_5780
        ),
        (
            fake_0020a380,
            s05,
            OVERRIDE_0020A380,
            f_0020a380__generated,
            0x0020_a380
        ),
        (
            fake_0020a4e0,
            s05,
            OVERRIDE_0020A4E0,
            f_0020a4e0__generated,
            0x0020_a4e0
        ),
        (
            fake_0020a6f0,
            s05,
            OVERRIDE_0020A6F0,
            f_0020a6f0__generated,
            0x0020_a6f0
        ),
        (
            fake_0020ab50,
            s05,
            OVERRIDE_0020AB50,
            f_0020ab50__generated,
            0x0020_ab50
        ),
        (
            fake_0020e900,
            s05,
            OVERRIDE_0020E900,
            f_0020e900__generated,
            0x0020_e900
        ),
        (
            fake_0026f898,
            s07,
            OVERRIDE_0026F898,
            f_0026f898__generated,
            0x0026_f898
        ),
        (
            fake_0028b180,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            0x0028_b180
        ),
        (
            fake_00294f78,
            s08,
            OVERRIDE_00294F78,
            f_00294f78__generated,
            0x0029_4f78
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
            fake_00317e50,
            s10,
            OVERRIDE_00317E50,
            f_00317e50__generated,
            0x0031_7e50
        ),
        (
            fake_003977e8,
            s13,
            OVERRIDE_003977E8,
            f_003977e8__generated,
            0x0039_77e8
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
            fake_0039fb30,
            s13,
            OVERRIDE_0039FB30,
            f_0039fb30__generated,
            0x0039_fb30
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
            fake_003a1000,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            0x003a_1000
        ),
        (
            fake_003a1310,
            s13,
            OVERRIDE_003A1310,
            f_003a1310__generated,
            0x003a_1310
        ),
        (
            fake_00416810,
            s15,
            OVERRIDE_00416810,
            f_00416810__generated,
            0x0041_6810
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

    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        let n = c.bus.read32(COUNT);
        assert!(n < 64, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        let seed = c.bus.read32(SEED);
        let hash = if target == STR_HASH {
            sx(crate::ui_boundaries::str_hash(c, a0 as u32))
        } else {
            0
        };
        fakes::fake_call(c, target);
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        match target {
            STR_HASH => answer = hash,
            STRLEN => answer = [0, 3, 0x2d, u64::MAX, 0xffff_ffff_ffff_fff0, 7][seed as usize % 6],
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
            GET_INDEX_IN_TYPE => {
                answer = [0, 1, 7, u64::MAX - 2, 100, 0x1_0000_0005, 29, 30, 13, 22]
                    [(seed as usize / 2 + n as usize) % 10]
            }
            RACE_INTERFACE_RANK_NAME => answer = (seed % 4) as u64,
            OV_CAN_ADVANCE => answer = ((seed / 2) % 2) as u64,
            _ => {}
        }
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn fill_table(c: &mut Cpu, base: u32, seed: u32) {
        for slot in (0..0x200u32).step_by(8) {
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

    /// The names an entry's widget name hash is compared against.
    fn names(c: &mut Cpu, entry: u32) -> Vec<u32> {
        match entry {
            0x001e_52f8 => {
                let gp_name = c.bus.read32(GAME_GP.wrapping_sub(0x1048));
                vec![
                    la(0x004a_0000, 0x2120),
                    la(0x004a_0000, 0x2128),
                    la(0x0047_0000, -0x1d98),
                    la(0x004a_0000, 0x2130),
                    la(0x0047_0000, -0x1d88),
                    gp_name,
                    la(0x0047_0000, -0x1d78),
                    la(0x0047_0000, -0x1d60),
                    la(0x0047_0000, -0x1d50),
                ]
            }
            0x001e_7558 => vec![la(0x0047_0000, -0x1af0)],
            _ => Vec::new(),
        }
    }

    const GAME_GP: u32 = crate::difftest::GAME_GP;

    fn gp_word(offset: i32) -> u32 {
        GAME_GP.wrapping_add(offset as u32)
    }

    /// Message records (`D_004C6C08`) and popup definitions (`D_00441630`) with every kind the
    /// functions branch on.
    fn write_tables(c: &mut Cpu, seed: u32) {
        for id in 0..8u32 {
            let record = la(0x004c_0000, 0x6c08) + 0x18 * id;
            c.bus.write32(record + 4, (seed + id) % 4);
            c.bus.write32(
                record + 8,
                [1u32, 0, 0xffff_ffff, 2, 5, 1, 0][((seed + id) % 7) as usize],
            );
            c.bus.write32(record + 0xc, seed + id);
            c.bus.write32(record + 0x10, 0x1000 + id);
            c.bus.write32(record + 0x14, 0x2000 + id);
        }
        for k in 0..4u32 {
            let definition = la(0x0044_0000, 0x1630) + 0x14 * k;
            c.bus
                .write32(definition, [4u32, 1, 0, 4][((seed / 3 + k) % 4) as usize]);
            c.bus.write32(
                definition + 0xc,
                [4u32, 3, 5, 8, 2, 0, 6][((seed + k) % 7) as usize],
            );
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3606_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(
            UNWIND_AT,
            match seed {
                0..16 => u32::MAX,
                16..240 => seed % 12,
                _ => fakes::late_stop(seed),
            },
        );
        // Random contents, then the structure the candidates walk.
        fill_random(c, &mut rng, THIS, 0x1000);
        for k in 0..16 {
            fill_random(c, &mut rng, widget(k), 0x100);
            c.bus.write32(widget(k) + 8, WIDGET_VT);
            c.bus
                .write8(widget(k) + 0x95, [2u8, 0, 3, 2][((seed + k) % 4) as usize]);
        }
        for object in [
            ENGINE_OBJ, SCREEN_OBJ, OWNER_OBJ, INPUT_OBJ, APP_OBJ, RECV_OBJ, PLAYER_OBJ,
            GSTATE_OBJ, CLOCK_OBJ, IFACE_OBJ,
        ] {
            fill_random(c, &mut rng, object, 0x100);
        }
        fill_table(c, WIDGET_VT, seed);
        fill_table(c, STATE_VT, seed + 1);
        fill_table(c, OWNER_VT, seed + 2);
        fill_table(c, INPUT_VT, seed + 3);
        fill_table(c, RECV_VT, seed + 4);
        fill_table(c, IFACE_VT, seed + 5);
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
        write_tables(c, seed);
        // The common structure: the state object, its engine, screen and owner.
        c.bus.write32(THIS + 0x08, STATE_VT);
        c.bus.write32(THIS + 0x10, ENGINE_OBJ);
        c.bus.write32(THIS + 0x20, OWNER_OBJ);
        c.bus.write32(THIS + 0x40, SCREEN_OBJ);
        c.bus.write32(OWNER_OBJ, OWNER_VT);
        c.bus.write32(OWNER_OBJ + 8, OWNER_VT);
        c.bus
            .write32(ENGINE_OBJ + 0x14, [0, OWNER_OBJ][(seed as usize / 2) % 2]);
        c.bus.write32(gp_word(0x2968), OWNER_VT);
        c.bus.write32(INPUT_OBJ + 8, INPUT_VT);
        c.bus.write32(APP_OBJ + 0x78, IFACE_OBJ);
        c.bus.write32(APP_OBJ + 0x84, PLAYER_OBJ);
        c.bus.write32(APP_OBJ + 0x8c, RECV_OBJ);
        c.bus.write32(RECV_OBJ + 4, RECV_VT);
        c.bus.write32(IFACE_OBJ + 0xc, IFACE_VT);
        for (offset, value) in [
            (-0x848, APP_OBJ),
            (-0x102c, [0, 1, 1, 1][(seed as usize / 2) % 4]),
            (
                -0x204,
                [0, GSTATE_OBJ, GSTATE_OBJ, GSTATE_OBJ][seed as usize % 4],
            ),
            (0x2a74, CLOCK_OBJ),
        ] {
            c.bus.write32(gp_word(offset), value);
        }
        c.bus
            .write32(GSTATE_OBJ, [0, 1, 3, 0][(seed as usize / 4) % 4]);
        c.bus.write32(
            GSTATE_OBJ + 0x64,
            [0, 7, 0, 0xffff_ffff][(seed as usize / 8) % 4],
        );
        c.bus.write32(
            CLOCK_OBJ + 0x18,
            [0u32, 30, 60, 7, 0xffff_ffe2, 31, 0x7fff_ffff, 0x8000_0000][seed as usize % 8],
        );
        c.bus.write32(
            la(0x0053_0000, 0x4b30),
            if seed < 240 {
                (seed / 2) % 2
            } else {
                fakes::mix(u64::from(seed)) as u32 & 1
            },
        );
        c.bus.write8(
            la(0x0053_0000, 0x5c11),
            [2u8, 2, 2, 0, 3][seed as usize % 5],
        );
        c.bus.write8(
            la(0x0053_0000, 0x5bc8) + 0x48,
            [1u8, 2, 3, 4, 5, 6, 7, 0, 0xff][(seed as usize / 5) % 9],
        );
        // A name the view popup reads through a small-data word, which holds a pointer into the
        // executable's strings: the fixture writes its own.
        if entry == 0x001e_52f8 {
            for (at, byte) in (GP_NAME..).zip(b"gpname\0".iter().copied()) {
                c.bus.write8(at, byte);
            }
            c.bus.write32(GAME_GP.wrapping_sub(0x1048), GP_NAME);
        }
        // The widget the entry's first widget argument names: its hash.
        let candidates = names(c, entry);
        let target = widget(0);
        let mut hash = rng.next_u32() as u64;
        if !candidates.is_empty() {
            let k = seed as usize % (candidates.len() + 2);
            if k < candidates.len() {
                hash = hash_of(c, candidates[k]);
            }
        }
        c.bus.write32(target + 0x38, hash as u32);
        // Per-entry fields and registers.
        let id = (seed / 3) % 8;
        let mut a0 = wide(THIS, seed);
        let flags = [0u64, 1, 2, 3, 0x1_0000_0001, u64::MAX][seed as usize % 6];
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        let (mut a1, mut a2, a3, t0) = (
            random,
            random.rotate_left(17),
            random.rotate_left(33),
            random.rotate_left(5),
        );
        // Widget fields of the popup (0x4c..0x64): a widget or none.
        for field in (0x48..0x68u32).step_by(4) {
            let word = if rng.next_u32() % 4 == 0 {
                0
            } else {
                widget(rng.next_u32())
            };
            c.bus.write32(THIS + field, word);
        }
        match entry {
            0x0018_0508 => a1 = wide(ENGINE_OBJ, seed + 1),
            0x0018_0678 | 0x0018_06d8 | 0x0018_0768 => {
                let cursor: u32 = match entry {
                    0x0018_0678 => [
                        9u32,
                        0x13,
                        0x1d,
                        0x27,
                        0x25,
                        0x25,
                        5,
                        0xffff_ffff,
                        0x8000_0000,
                        0x1c,
                    ][seed as usize % 10],
                    0x0018_06d8 => [0u32, 3, 8, 9, 10, 12, 18, 19, 20, 25, 35, 39, 0xffff_ffff]
                        [seed as usize % 13],
                    _ => [30u32, 31, 28, 29, 39, 0, 5, 0x1c, 40, 0xffff_fffe, 0x1b]
                        [seed as usize % 11],
                };
                c.bus.write32(THIS + 0x170, cursor);
                c.bus.write32(THIS + 0xd8, [0, 1][(seed as usize / 3) % 2]);
                c.bus.write32(THIS + 0xe0, [0, 1][(seed as usize / 2) % 2]);
            }
            0x001c_e6f0 => {
                let cat = [0u32, 1, 2, 7][seed as usize % 4];
                let event = [0u32, 1, 2, 3, 4][(seed as usize / 4) % 5];
                a0 = cat as u64 | if seed & 16 != 0 { 0x1_0000_0000 } else { 0 };
                a1 = event as u64;
                let base = la(0x0046_0000, -0x5528) + event * 10 + cat * 0x28;
                let valid = (seed / 5) % 7;
                for k in 0..5u32 {
                    let byte = if k < valid {
                        1 + (rng.next_u32() % 0x7e) as u8
                    } else {
                        [0xffu8, 0x80][seed as usize % 2]
                    };
                    c.bus.write8(base + 2 * k, byte);
                    c.bus.write8(base + 2 * k + 1, rng.next_u32() as u8);
                }
            }
            0x001d_eb90 | 0x001d_ec68 => {
                c.bus
                    .write8(THIS + 0x48, [0u8, 1, 0, 0xff][seed as usize % 4]);
                a1 = wide(INPUT_OBJ, seed);
            }
            0x001d_f4e8 => {
                c.bus.write32(THIS + 0x6d0 + 0x30, OWNER_VT);
                c.bus.write32(THIS + 0x704 + 0x30, OWNER_VT);
                a1 = flags;
            }
            0x001d_f440 | 0x001d_f750 | 0x001d_fbf8 | 0x001e_0210 | 0x001e_02a0 | 0x001e_0548
            | 0x001e_0780 | 0x001e_09a0 | 0x0021_cb40 | 0x0021_cd70 => a1 = flags,
            0x001d_fc58 => {
                a1 = (seed % 6) as u64 | if seed & 8 != 0 { 0x1_0000_0000 } else { 0 };
            }
            0x001d_fc68 | 0x001d_fc80 | 0x001d_fc88 => {
                let item = widget(seed);
                c.bus.write16(
                    item + 0xc,
                    [0u16, 5, 0x7fff, 0x8000, 0xfff0, 1][seed as usize % 6],
                );
                a1 = wide(item, seed);
            }
            0x001e_51d0 => {}
            0x001e_52d0 => a1 = [0u64, 1, 0x1_0000_0000, u64::MAX][seed as usize % 4],
            0x001e_52f8 | 0x001e_7558 => {
                c.bus.write32(widget(0) + 0x90, rng.next_u32());
                a1 = wide(widget(0), seed);
            }
            0x001e_5428 => {
                c.bus.write32(THIS + 0x68, id);
                c.bus.write32(THIS + 0x6c, seed);
            }
            0x001e_55d0 | 0x001e_5780 | 0x001e_5aa0 => {
                a1 = id as u64 | if seed % 7 == 3 { 0x1_0000_0000 } else { 0 };
            }
            0x001e_5800 => {
                c.bus.write32(THIS + 0x68, id);
                a2 = [5u64, 6, 7, 7, 8, 3, 0x1_0000_0006, u64::MAX, 0, 4][seed as usize % 10];
            }
            0x001e_5a18 => {
                c.bus.write32(THIS + 0x68, id);
                a2 = [8u64, 8, 6, 7, 9, 10, 5, 0, 0x1_0000_0008, u64::MAX, 0x101]
                    [seed as usize % 11];
            }
            0x001e_7aa8 => a1 = wide(INPUT_OBJ, seed),
            0x001e_7b78 | 0x001e_81b0 | 0x001e_88d0 => {
                a2 = [6u64, 6, 5, 0x1_0000_0006, 0, 7][seed as usize % 6];
                c.bus
                    .write32(THIS + 0xa0, [0, 1, 0x80, 0][(seed as usize / 2) % 4]);
            }
            0x001e_7b88 => {
                a1 = if seed % 3 == 0 {
                    0
                } else {
                    wide(widget(0), seed)
                };
                a2 = [5u64, 4, 0x1_0000_0005, 5][seed as usize % 4];
            }
            _ => {}
        }
        c.g[A0][0] = a0;
        c.g[A1][0] = a1;
        c.g[A2][0] = a2;
        c.g[A3][0] = a3;
        c.g[T0][0] = t0;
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

    // SetVariantSubject: its own gate word and fakes. The variant getters and the text-id setter
    // are faked (journalled); `IsMessageOfType`, `sprintf` and `StrHash` run for real on the old
    // side (the typed side folds the last two into Rust values).
    const VARIANT_GATE: u32 = DATA + 0xf100;
    const VARIANT_MAGIC: u32 = 0x4e31_3607;
    const VARIANT_SEED: u32 = DATA + 0x4820;
    const VARIANT_THIS: u32 = DATA + 0x5000;
    const VARIANT_WIDGET: u32 = DATA + 0x5200;
    const GET_GROUP_VARIANT_T: u32 = 0x001e_5aa0;
    const FIND_MESSAGE_T: u32 = 0x001e_3388;
    const GET_MESSAGE_VARIANT_T: u32 = 0x001e_3650;
    const SET_TEXT_ID_T: u32 = 0x003a_1000;

    /// The variant answers fit an unsigned byte (the callees' contract): the old 32-byte
    /// buffer would overflow into its saved `ra` otherwise.
    fn variant_fake(c: &mut Cpu, target: u32) {
        match target {
            0x0041_7828 => return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body),
            STR_HASH => return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body),
            _ => {}
        }
        // Lanes the callee does not take are cleared (and so neither journalled nor mixed
        // into answers): FindMessage and GetMessageVariant take only a0; GetGroupVariant and
        // SetTextId take (this, id).
        let taken = if matches!(target, FIND_MESSAGE_T | GET_MESSAGE_VARIANT_T) {
            1
        } else {
            2
        };
        for lane in taken..4 {
            c.g[A0 + lane][0] = 0;
        }
        let (a0, a1) = (c.g[A0][0], c.g[A1][0]);
        let seed = c.bus.read32(VARIANT_SEED) as u64;
        fakes::fake_call(c, target);
        let mix = (a0 ^ a1.rotate_left(7) ^ seed.wrapping_mul(0x9e37_79b9) ^ target as u64) >> 2;
        c.g[V0][0] = match target {
            GET_GROUP_VARIANT_T | GET_MESSAGE_VARIANT_T => {
                [0, 1, 2, 9, 10, 99, 100, 0xff][(mix % 8) as usize]
            }
            FIND_MESSAGE_T => [0, 1, 5, 0xffff_ffff_ffff_ffff, 0x1_0000_0003][(mix % 5) as usize],
            _ => [0, 1, 0x1234_5678_9abc_def0, 0xffff_ffff_8000_0000][(mix % 4) as usize],
        };
    }

    macro_rules! variant_fakes {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(VARIANT_GATE) != VARIANT_MAGIC {
                        return fakes::fall_back(c);
                    }
                    variant_fake(c, $target);
                }
            )*

            fn install_variant_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!(ee::$module::$slot)), $name);)*
            }
        };
    }

    variant_fakes!(
        (
            variant_fake_group,
            s04,
            OVERRIDE_001E5AA0,
            f_001e5aa0__generated,
            GET_GROUP_VARIANT_T
        ),
        (
            variant_fake_find,
            s04,
            OVERRIDE_001E3388,
            f_001e3388__generated,
            FIND_MESSAGE_T
        ),
        (
            variant_fake_get,
            s04,
            OVERRIDE_001E3650,
            f_001e3650__generated,
            GET_MESSAGE_VARIANT_T
        ),
        (
            variant_fake_sprintf,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
        (
            variant_fake_hash,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            STR_HASH
        ),
        (
            variant_fake_text_id,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            SET_TEXT_ID_T
        ),
    );

    fn variant_setup(c: &mut Cpu, seed: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3607_0000_0000, 0);
        difftest::elf_image(c);
        // The subject-key formats (own keys; the game's are `kT_MSGSubject...%d`) and the C
        // library state of the old body's `sprintf`: on hash words it overflows its 32-byte
        // stack buffer onto the saved return address.
        difftest::c_library(c);
        for (at, format) in [
            (SUBJECT_FORMAT_LOSE, "SubjLose%d"),
            (SUBJECT_FORMAT_WIN, "SubjWin%d"),
            (SUBJECT_FORMAT_AGGRESSION, "SubjAggr%d"),
            (SUBJECT_FORMAT_FORESHADOW, "SubjFore%d"),
            (SUBJECT_FORMAT_BEAT_THE_PEAK, "SubjPeak%d"),
        ] {
            difftest::put_c_str(c, at, format);
        }
        install_variant_fakes();
        c.bus.write32(GATE, 0);
        c.bus.write32(VARIANT_GATE, VARIANT_MAGIC);
        c.bus.write32(VARIANT_SEED, seed);
        c.pc = 0x001e_5638;
        fill_random(c, &mut rng, VARIANT_THIS, 0x100);
        // The message: ids 0x73..=0x8a (every back-country slot), plus ids outside it that
        // only the other categories use. The category follows the seed; a category with no
        // format (and the type-3 ids outside the table) is not reachable by the typed body.
        let in_range = seed % 27 < 24;
        let id = if in_range {
            0x73 + seed % 27
        } else {
            [0x10, 0x20, 0x70][(seed % 27 - 24) as usize]
        };
        let mut category = [3u32, 5, 4, 8][(seed / 27) as usize % 4];
        if !in_range && category == 3 {
            category = 5;
        }
        let record = MESSAGE_RECORDS + 0x18 * id;
        let definition = (seed / 7) % 4;
        c.bus.write32(record + 4, definition);
        for k in 0..4u32 {
            let at = POPUP_DEFINITIONS + 0x14 * k;
            c.bus.write32(at + 0xc, 0x20 + k);
        }
        c.bus
            .write32(POPUP_DEFINITIONS + 0x14 * definition + 0xc, category);
        c.bus.write32(gp_word(GROUP_VARIANT_FLAG), seed % 2);
        let widget = if seed % 5 == 0 { 0 } else { VARIANT_WIDGET };
        c.bus.write32(VARIANT_THIS + vp::SUBJECT_TEXT, widget);
        c.g[A0][0] = wide(VARIANT_THIS, seed);
        c.g[A1][0] = wide(id, seed + 1);
    }

    /// Branches: both variant sources (group variant / list lookup), the lose and win formats
    /// for all 24 back-country ids, the aggression, foreshadow and beat-the-peak formats, and
    /// the missing subject widget. Not reached on purpose (the old body hashes
    /// never-written stack words there): a category without a format and a type-3 id outside
    /// 0x73..0x8a.
    #[test]
    fn view_popup_set_variant_subject_boundary() {
        fn new(c: &mut Cpu) {
            view_popup_set_variant_subject_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(new, 216, &variant_setup, keep, &[]);
    }

    // ShowNext: its own gate word and fakes. Every callee is faked and journalled except
    // `MessageCenter_GetFirstUnread`: the old body reaches the real generated twin (its inner
    // `GetInbox` and `GetMessageId` calls hit the fakes, as the typed core's calls do) and its own
    // entry is mapped out of the journal, because the typed side has no such call.
    const NEXT_GATE: u32 = DATA + 0xf200;
    const NEXT_MAGIC: u32 = 0x4e31_3608;
    const NEXT_ANSWERS: u32 = DATA + 0x6000;
    const NEXT_THIS: u32 = DATA + 0x6200;
    const NEXT_OWNER: u32 = DATA + 0x6400;
    const NEXT_OWNER_VT: u32 = DATA + 0x6500;
    const NEXT_INBOX: u32 = DATA + 0x6800;
    const NEXT_RESULT: u32 = DATA + 0x6c00;
    const NEXT_GET_NEXT: u32 = 0x001e_34d8;
    const NEXT_UNREAD: u32 = 0x001e_3408;
    const NEXT_INBOX_CALL: u32 = 0x001e_39f8;
    const NEXT_COUNT: u32 = 0x001e_33e8;
    const NEXT_MESSAGE_ID: u32 = 0x001e_3620;
    const NEXT_SHOW: u32 = 0x001e_5428;
    const NEXT_FIRST_UNREAD: u32 = 0x001e_3460;

    fn next_fake(c: &mut Cpu, target: u32) {
        // Lanes the callee does not take are cleared: neither journalled nor mixed into answers.
        let taken = match target {
            NEXT_GET_NEXT | NEXT_SHOW | NEXT_MESSAGE_ID => 1,
            VIRT => 4,
            _ => 0,
        };
        for lane in taken..4 {
            c.g[A0 + lane][0] = 0;
        }
        let a0 = c.g[A0][0];
        fakes::fake_call(c, target);
        let answer = |c: &mut Cpu, k: u32| c.bus.read64(NEXT_ANSWERS + 8 * k);
        let v0 = match target {
            NEXT_GET_NEXT => answer(c, 0),
            NEXT_UNREAD => answer(c, 1),
            NEXT_INBOX_CALL => answer(c, 2),
            NEXT_COUNT => answer(c, 3),
            NEXT_MESSAGE_ID => answer(c, 4) ^ (a0 & 0x10),
            _ => c.g[V0][0],
        };
        c.g[V0][0] = v0;
    }

    macro_rules! next_fakes {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(NEXT_GATE) != NEXT_MAGIC {
                        return fakes::fall_back(c);
                    }
                    next_fake(c, $target);
                }
            )*

            fn install_next_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!(ee::$module::$slot)), $name);)*
            }
        };
    }

    next_fakes!(
        (
            next_fake_group,
            s04,
            OVERRIDE_001E34D8,
            f_001e34d8__generated,
            NEXT_GET_NEXT
        ),
        (
            next_fake_unread,
            s04,
            OVERRIDE_001E3408,
            f_001e3408__generated,
            NEXT_UNREAD
        ),
        (
            next_fake_inbox,
            s04,
            OVERRIDE_001E39F8,
            f_001e39f8__generated,
            NEXT_INBOX_CALL
        ),
        (
            next_fake_count,
            s04,
            OVERRIDE_001E33E8,
            f_001e33e8__generated,
            NEXT_COUNT
        ),
        (
            next_fake_id,
            s04,
            OVERRIDE_001E3620,
            f_001e3620__generated,
            NEXT_MESSAGE_ID
        ),
        (
            next_fake_show,
            s04,
            OVERRIDE_001E5428,
            f_001e5428__generated,
            NEXT_SHOW
        ),
        (
            next_fake_virtual,
            s05,
            OVERRIDE_00200AC0,
            f_00200ac0__generated,
            VIRT
        ),
    );

    /// The old body's `GetFirstUnread` call: the real generated twin (see the comment above).
    fn next_first_unread(c: &mut Cpu) {
        if c.bus.read32(NEXT_GATE) != NEXT_MAGIC {
            return fakes::fall_back(c);
        }
        ssx3_game_base::difftest::fakes::deleted_body(c);
    }

    fn next_map(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == NEXT_FIRST_UNREAD {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    fn next_setup(c: &mut Cpu, seed: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3608_0000_0000, 0);
        difftest::elf_image(c);
        install_next_fakes();
        fakes::hook(0x001e_3460, next_first_unread);
        c.bus.write32(GATE, 0);
        c.bus.write32(NEXT_GATE, NEXT_MAGIC);
        c.pc = 0x001e_58e0;
        fill_random(c, &mut rng, NEXT_THIS, 0x100);
        fill_random(c, &mut rng, NEXT_INBOX, 0x100);
        c.bus.write32(NEXT_THIS + 0x20, NEXT_OWNER);
        c.bus.write32(NEXT_OWNER + 8, NEXT_OWNER_VT);
        c.bus.write16(
            NEXT_OWNER_VT + 0x88,
            [0u16, 4, 0xfffc, 8][seed as usize % 4],
        );
        c.bus.write32(NEXT_OWNER_VT + 0x8c, VIRT);
        // The message record and its popup definition: kind 4 (group) in one seed half,
        // the other kinds in the rest.
        let id = seed % 8;
        let definition = (seed / 8) % 4;
        let group = seed % 16 < 8;
        c.bus.write32(NEXT_THIS + 0x68, id);
        c.bus.write32(
            NEXT_THIS + 0x6c,
            [0u32, 1, 0x7fff_ffff, 0xffff_ffff, 41][(seed / 16) as usize % 5],
        );
        c.bus
            .write32(la(0x004c_0000, 0x6c08) + 0x18 * id + 4, definition);
        c.bus.write32(
            la(0x0044_0000, 0x1630) + 0x14 * definition,
            if group {
                4
            } else {
                [0u32, 1, 5][(seed / 32) as usize % 3]
            },
        );
        // GetNextInGroup: the end of the group, or a following message (a wide answer too).
        let next = [u64::MAX, 3, 0x1_0000_0003, 0xffff_ffff, 0, 6][(seed / 3) as usize % 6];
        // The inbox: `count` entries, the first clear bit at `first`; "no unread" inboxes have
        // every bit set (and so never reach the unwritten-position path of the old body).
        let count = [0u32, 1, 3, 8, 32][(seed / 5) as usize % 5];
        let unread_inbox = count != 0 && seed % 3 != 0;
        let first = if count == 0 { 0 } else { (seed / 7) % count };
        let all = if count == 32 {
            u32::MAX
        } else {
            (1u32 << count) - 1
        };
        let mask = if unread_inbox {
            ((1u32 << first) - 1) | (rng.next_u32() << first << 1 & all) | !all & rng.next_u32()
        } else {
            all | (!all & rng.next_u32())
        };
        c.bus.write32(NEXT_INBOX + 0xc8, mask);
        c.bus.write8(NEXT_INBOX + 0xcc, count as u8);
        let unread = if unread_inbox {
            [1u64, 3, 0x1_0000_0000][seed as usize % 3]
        } else {
            [0u64, u64::MAX, 0xffff_ffff_0000_0000, 0x8000_0000_0000_0000][seed as usize % 4]
        };
        let answers = [
            next,
            unread,
            wide(NEXT_INBOX, seed),
            [0u64, 7, 40, 0xffff_ffff_ffff_fffe, 0x1_0000_0005][(seed / 9) as usize % 5],
            [0u64, 0x73, 5, u64::MAX, 0x1_0000_0002][(seed / 11) as usize % 5],
        ];
        for (k, value) in answers.into_iter().enumerate() {
            c.bus.write64(NEXT_ANSWERS + 8 * k as u32, value);
        }
        c.g[A0][0] = wide(NEXT_THIS, seed);
    }

    /// Branches: the group popup with a following message and at the end of its group (owner
    /// notified, signed/wide answers and numbers), the other kinds with no unread message (zero,
    /// negative and wide counts), and with an unread message at several inbox positions (the read
    /// bit is set, the number is the message count minus the position). Not reached on purpose:
    /// an unread count that promises an entry the inbox does not have (the old body reads a
    /// never-written stack word there).
    #[test]
    fn view_popup_show_next_boundary() {
        fn new(c: &mut Cpu) {
            view_popup_show_next_a(c);
            c.bus.write64(NEXT_RESULT, 0);
        }
        fakes::boundary_mapped(new, 400, &next_setup, next_map, &[]);
    }

    // Branch coverage per candidate: the fixture picks the widget names, cursors, message kinds,
    // flags, events and the callee answers (zero, one, pointers, wide and negative words) from the
    // seed; calls unwind at seed-chosen indices from seed 16 on.
    boundary_test!(
        keyboard_screen_ctor_boundary,
        0x0018_0508,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_screen_ctor_a,
        48
    );
    boundary_test!(
        keyboard_screen_cursor_right_boundary,
        0x0018_0678,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_screen_cursor_right_a,
        48
    );
    boundary_test!(
        keyboard_screen_cursor_up_boundary,
        0x0018_06d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_screen_cursor_up_a,
        64
    );
    boundary_test!(
        keyboard_screen_cursor_down_boundary,
        0x0018_0768,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_screen_cursor_down_a,
        64
    );
    boundary_test!(
        keyboard_screen_toggle_caps_boundary,
        0x0018_07c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_screen_toggle_caps_a,
        32
    );
    boundary_test!(
        keyboard_screen_build_masked_text_boundary,
        0x0018_07d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        keyboard_screen_build_masked_text_a,
        48
    );
    boundary_test!(
        trophy_room_count_event_entries_boundary,
        0x001c_e6f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_room_count_event_entries_a,
        96
    );
    boundary_test!(
        video_calibration_transition_in_boundary,
        0x001d_eb80,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_calibration_transition_in_a,
        16
    );
    boundary_test!(
        video_calibration_transition_out_boundary,
        0x001d_eb88,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_calibration_transition_out_a,
        16
    );
    boundary_test!(
        video_calibration_init_boundary,
        0x001d_eb90,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_calibration_init_a,
        64
    );
    boundary_test!(
        video_calibration_handle_input_boundary,
        0x001d_ec68,
        ssx3_game_base::difftest::fakes::deleted_body,
        video_calibration_handle_input_a,
        96
    );
    boundary_test!(
        rule_select_member_dtor_boundary,
        0x001d_f440,
        ssx3_game_base::difftest::fakes::deleted_body,
        rule_select_member_dtor_a,
        48
    );
    boundary_test!(
        bragging_rights_ctor_2_boundary,
        0x001d_f470,
        ssx3_game_base::difftest::fakes::deleted_body,
        bragging_rights_ctor_2_a,
        48
    );
    boundary_test!(
        bragging_rights_dtor_boundary,
        0x001d_f4e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        bragging_rights_dtor_a,
        48
    );
    boundary_test!(
        bragging_rights_v13_boundary,
        0x001d_f578,
        ssx3_game_base::difftest::fakes::deleted_body,
        bragging_rights_v13_a,
        16
    );
    boundary_test!(
        net_quick_messages_ctor_2_boundary,
        0x001d_f710,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_quick_messages_ctor_2_a,
        48
    );
    boundary_test!(
        net_quick_messages_dtor_boundary,
        0x001d_f750,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_quick_messages_dtor_a,
        48
    );
    boundary_test!(
        trading_cards_ctor_2_boundary,
        0x001d_fbc0,
        ssx3_game_base::difftest::fakes::deleted_body,
        trading_cards_ctor_2_a,
        32
    );
    boundary_test!(
        trading_cards_dtor_boundary,
        0x001d_fbf8,
        ssx3_game_base::difftest::fakes::deleted_body,
        trading_cards_dtor_a,
        48
    );
    boundary_test!(
        trading_cards_get_item_record_boundary,
        0x001d_fc58,
        ssx3_game_base::difftest::fakes::deleted_body,
        trading_cards_get_item_record_a,
        32
    );
    boundary_test!(
        trading_cards_get_item_price_boundary,
        0x001d_fc68,
        ssx3_game_base::difftest::fakes::deleted_body,
        trading_cards_get_item_price_a,
        48
    );
    boundary_test!(
        trading_cards_get_item_field0e_boundary,
        0x001d_fc80,
        ssx3_game_base::difftest::fakes::deleted_body,
        trading_cards_get_item_field0e_a,
        32
    );
    boundary_test!(
        trading_cards_get_item_name_boundary,
        0x001d_fc88,
        ssx3_game_base::difftest::fakes::deleted_body,
        trading_cards_get_item_name_a,
        32
    );
    boundary_test!(
        trophy_room_ctor_2_boundary,
        0x001e_01d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_room_ctor_2_a,
        32
    );
    boundary_test!(
        trophy_room_dtor_boundary,
        0x001e_0210,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_room_dtor_a,
        48
    );
    boundary_test!(
        rewards_room_ctor_2_boundary,
        0x001e_0268,
        ssx3_game_base::difftest::fakes::deleted_body,
        rewards_room_ctor_2_a,
        32
    );
    boundary_test!(
        rewards_room_dtor_boundary,
        0x001e_02a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        rewards_room_dtor_a,
        32
    );
    boundary_test!(
        audio_options_ctor_2_boundary,
        0x001e_0510,
        ssx3_game_base::difftest::fakes::deleted_body,
        audio_options_ctor_2_a,
        32
    );
    boundary_test!(
        audio_options_dtor_boundary,
        0x001e_0548,
        ssx3_game_base::difftest::fakes::deleted_body,
        audio_options_dtor_a,
        32
    );
    boundary_test!(
        ov_ui_sound_v01_boundary,
        0x001e_0780,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_ui_sound_v01_a,
        48
    );
    boundary_test!(
        ov_ui_sound_v03_boundary,
        0x001e_07b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_ui_sound_v03_a,
        16
    );
    boundary_test!(
        ov_ui_sound_v04_boundary,
        0x001e_07b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_ui_sound_v04_a,
        16
    );
    boundary_test!(
        use_existing_account_ctor_2_boundary,
        0x001e_0880,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_ctor_2_a,
        32
    );
    boundary_test!(
        use_existing_account_v29_boundary,
        0x001e_08d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_v29_a,
        16
    );
    boundary_test!(
        challenge_popup_ctor_2_boundary,
        0x001e_0950,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_ctor_2_a,
        32
    );
    boundary_test!(
        challenge_popup_dtor_boundary,
        0x001e_09a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_dtor_a,
        48
    );
    boundary_test!(
        challenge_popup_transition_out_boundary,
        0x001e_0a00,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_popup_transition_out_a,
        16
    );
    boundary_test!(
        net_account_mem_transition_in_boundary,
        0x001e_0c90,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_account_mem_transition_in_a,
        16
    );
    boundary_test!(
        net_account_mem_transition_out_boundary,
        0x001e_0c98,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_account_mem_transition_out_a,
        16
    );
    boundary_test!(
        net_messenger_ctor_2_boundary,
        0x001e_0f60,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_ctor_2_a,
        32
    );
    boundary_test!(
        net_messenger_transition_out_boundary,
        0x001e_0fb8,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_transition_out_a,
        16
    );
    boundary_test!(
        net_messenger_transition_in_boundary,
        0x001e_0fc0,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_transition_in_a,
        32
    );
    boundary_test!(
        view_popup_ctor_boundary,
        0x001e_51d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_ctor_a,
        32
    );
    boundary_test!(
        view_popup_init_boundary,
        0x001e_5248,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_init_a,
        48
    );
    boundary_test!(
        view_popup_update_boundary,
        0x001e_52b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_update_a,
        32
    );
    boundary_test!(
        view_popup_transition_in_boundary,
        0x001e_52d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_transition_in_a,
        48
    );
    boundary_test!(
        view_popup_on_widget_created_boundary,
        0x001e_52f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_on_widget_created_a,
        128
    );
    boundary_test!(
        view_popup_show_message_boundary,
        0x001e_5428,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_show_message_a,
        128
    );
    boundary_test!(
        view_popup_set_subject_boundary,
        0x001e_55d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_set_subject_a,
        96
    );
    boundary_test!(
        view_popup_set_body_boundary,
        0x001e_5780,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_set_body_a,
        96
    );
    boundary_test!(
        view_popup_on_widget_action_boundary,
        0x001e_5800,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_on_widget_action_a,
        96
    );
    boundary_test!(
        view_popup_on_widget_notify_boundary,
        0x001e_5a18,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_on_widget_notify_a,
        96
    );
    boundary_test!(
        view_popup_get_group_variant_boundary,
        0x001e_5aa0,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_get_group_variant_a,
        128
    );
    boundary_test!(
        final_standings_init_boundary,
        0x001e_6668,
        ssx3_game_base::difftest::fakes::deleted_body,
        final_standings_init_a,
        64
    );
    boundary_test!(
        final_standings_on_widget_created_boundary,
        0x001e_7558,
        ssx3_game_base::difftest::fakes::deleted_body,
        final_standings_on_widget_created_a,
        64
    );
    boundary_test!(
        final_standings_on_activate_boundary,
        0x001e_75d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        final_standings_on_activate_a,
        1280
    );
    boundary_test!(
        final_standings_on_deactivate_boundary,
        0x001e_7920,
        ssx3_game_base::difftest::fakes::deleted_body,
        final_standings_on_deactivate_a,
        16
    );
    boundary_test!(
        final_standings_update_boundary,
        0x001e_7928,
        ssx3_game_base::difftest::fakes::deleted_body,
        final_standings_update_a,
        128
    );
    boundary_test!(
        final_standings_handle_input_boundary,
        0x001e_7aa8,
        ssx3_game_base::difftest::fakes::deleted_body,
        final_standings_handle_input_a,
        96
    );
    boundary_test!(
        final_standings_on_widget_notify_boundary,
        0x001e_7b78,
        ssx3_game_base::difftest::fakes::deleted_body,
        final_standings_on_widget_notify_a,
        32
    );
    boundary_test!(
        final_standings_on_widget_action_boundary,
        0x001e_7b88,
        ssx3_game_base::difftest::fakes::deleted_body,
        final_standings_on_widget_action_a,
        48
    );
    boundary_test!(
        race_finish_ov_on_widget_menu_boundary,
        0x001e_81b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        race_finish_ov_on_widget_menu_a,
        32
    );
    boundary_test!(
        bassp_qual_finish_ov_on_widget_menu_boundary,
        0x001e_88d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        bassp_qual_finish_ov_on_widget_menu_a,
        32
    );
    boundary_test!(
        view_popup_ctor_2_boundary,
        0x0021_cb08,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_ctor_2_a,
        32
    );
    boundary_test!(
        view_popup_dtor_boundary,
        0x0021_cb40,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_dtor_a,
        32
    );
    boundary_test!(
        view_popup_transition_out_boundary,
        0x0021_cb68,
        ssx3_game_base::difftest::fakes::deleted_body,
        view_popup_transition_out_a,
        16
    );
    boundary_test!(
        final_standings_dtor_boundary,
        0x0021_cd70,
        ssx3_game_base::difftest::fakes::deleted_body,
        final_standings_dtor_a,
        32
    );
    boundary_test!(
        final_standings_ctor_boundary,
        0x0021_cd98,
        ssx3_game_base::difftest::fakes::deleted_body,
        final_standings_ctor_a,
        48
    );

    // OVScreenFinalStandings_TransitionIn: its own gate word, data range and fakes. The text
    // producers the typed side folds into Rust values (`sprintf`, `StrHash` of a stack name,
    // `UStr_FromAscii_2`, `UStr_Sprintf`, `UStr_SprintfAsciiFmt_2`) run for real, folded, on the
    // old side; every other callee is faked and journalled. A text lent to a callee from a
    // buffer on the stack is journalled by its content (the stack addresses differ).
    const TI_BASE: u32 = DATA + 0x1_0000;
    const TI_GATE: u32 = TI_BASE;
    const TI_MAGIC: u32 = 0x4e31_360a;
    const TI_SEED: u32 = TI_BASE + 4;
    const TI_COUNT: u32 = TI_BASE + 8;
    const TI_UNWIND: u32 = TI_BASE + 0xc;
    const TI_MSG_HASH: u32 = TI_BASE + 0x10;
    const TI_RESULT: u32 = TI_BASE + 0x18;
    const TI_THIS: u32 = TI_BASE + 0x1000;
    const TI_SCREEN: u32 = TI_BASE + 0x1400;
    const TI_APP: u32 = TI_BASE + 0x1500;
    const TI_SETUP: u32 = TI_BASE + 0x1600;
    const TI_RACE: u32 = TI_BASE + 0x1700;
    const TI_RACE_INNER: u32 = TI_BASE + 0x1800;
    const TI_LOC: u32 = TI_BASE + 0x1900;
    const TI_LOC_VT: u32 = TI_BASE + 0x1a00;
    const TI_WIDGETS: u32 = TI_BASE + 0x2000;
    const TI_WIDGET_VT: u32 = TI_BASE + 0x3000;
    const TI_ASCII: u32 = TI_BASE + 0x3400;
    const TI_WIDE: u32 = TI_BASE + 0x3800;
    const TI_MSG_FORMAT: u32 = TI_BASE + 0x3c00;
    const TI_ANSWERS: u32 = TI_BASE + 0x4000;
    const TI_BE: u32 = TI_BASE + 0x4900;
    const TI_INTERFACES: u32 = TI_BASE + 0x4a00;
    /// The stand-in the string table's slot 8 points at (a real function the fakes hook).
    const TI_LOC_TARGET: u32 = 0x0020_a4e0;

    fn ti_widget(k: u32) -> u32 {
        TI_WIDGETS + 0x100 * (k % 16)
    }

    fn ti_in_stack(pointer: u64) -> bool {
        (difftest::SP - 0x4000..difftest::SP).contains(&(pointer as u32))
    }

    /// A content key of the text at `pointer` (a hash of its units or bytes up to the NUL).
    fn ti_key(c: &mut Cpu, pointer: u64, wide: bool) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for k in 0..0x400u32 {
            let unit = if wide {
                c.lhu((pointer as u32).wrapping_add(2 * k))
            } else {
                c.lbu((pointer as u32).wrapping_add(k))
            };
            if unit == 0 {
                break;
            }
            hash = (hash ^ unit).wrapping_mul(0x100_0000_01b3);
        }
        hash
    }

    fn ti_fake(c: &mut Cpu, target: u32) {
        match target {
            0x0041_7828 => return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body),
            0x002c_2540 => return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body),
            0x002c_26d0 => return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body),
            0x002c_27c0 => return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body),
            STR_HASH if ti_in_stack(c.g[A0][0]) => {
                return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
            }
            _ => {}
        }
        // Lanes the callee does not take are cleared: neither journalled nor mixed into answers.
        let taken = match target {
            BE_GET_INSTANCE | FS_FIXUNSSFSI => 0,
            FS_GET_TRACK_NAME | FS_FORMAT_MIN_SEC => 1,
            FS_GET_CHAR_NAME => 3,
            _ => 2,
        };
        for lane in taken..4 {
            c.g[A0 + lane][0] = 0;
        }
        let n = c.bus.read32(TI_COUNT);
        assert!(n < 256, "unbounded fixture");
        c.bus.write32(TI_COUNT, n + 1);
        let seed = c.bus.read32(TI_SEED);
        let (a0, a1, a2) = (c.g[A0][0], c.g[A1][0], c.g[A2][0]);
        let hash = if target == STR_HASH {
            sx(crate::ui_boundaries::str_hash(c, a0 as u32))
        } else {
            0
        };
        // A text on the stack is journalled by its content.
        let is_wide = matches!(target, SET_TEXT_BUFFER | FS_SET_WRAPPED);
        if matches!(
            target,
            SET_TEXT_BUFFER | FS_SET_WRAPPED | SET_STRING | FS_HIDE_OBJECT
        ) && ti_in_stack(a1)
        {
            c.g[A1][0] = ti_key(c, a1, is_wide);
        }
        fakes::fake_call(c, target);
        let answer = c.bus.read64(TI_ANSWERS + 8 * n);
        let ascii = |k: u32| (TI_ASCII + 0x20 * (k % 3)) as u64;
        c.g[V0][0] = match target {
            STR_HASH => hash,
            BE_GET_INSTANCE => TI_BE as u64,
            BE_GET_INTERFACE => (TI_INTERFACES + 0x40 * (a1 as u32).min(7)) as u64,
            FS_GET_TRACK_NAME => ascii(seed),
            RACE_INTERFACE_RANK_NAME => {
                if a1 == 0 {
                    [0, 1, 2, 3, 0x1_0000_0002][(seed as usize / 5) % 5]
                } else {
                    [0, 1, 2, 3, u64::MAX, 0xffff_ffff][(seed as usize / 3) % 6]
                }
            }
            FS_GET_DISPLAY_NAME => ascii(a1 as u32 + seed),
            FS_GET_CHAR_NAME => ascii(a1 as u32 + a2 as u32 + seed),
            FS_FIXUNSSFSI => sx(c.f[12] ^ 0x1357),
            FS_FORMAT_MIN_SEC => ascii(a0 as u32),
            FIND_OBJECT => {
                if answer & 3 == 0 {
                    0
                } else {
                    ti_widget(answer as u32) as u64
                }
            }
            TI_LOC_TARGET => {
                if a1 as u32 == c.bus.read32(TI_MSG_HASH) {
                    TI_MSG_FORMAT as u64
                } else {
                    (TI_WIDE + 0x40 * ((seed / 2) % 3)) as u64
                }
            }
            _ => answer,
        };
        if n == c.bus.read32(TI_UNWIND) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    macro_rules! ti_fakes {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(TI_GATE) != TI_MAGIC {
                        return fakes::fall_back(c);
                    }
                    ti_fake(c, $target);
                }
            )*

            fn install_ti_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!(ee::$module::$slot)), $name);)*
            }
        };
    }

    ti_fakes!(
        (
            ti_fake_instance,
            s01,
            OVERRIDE_0014DC80,
            f_0014dc80__generated,
            BE_GET_INSTANCE
        ),
        (
            ti_fake_interface,
            s01,
            OVERRIDE_0014DD58,
            f_0014dd58__generated,
            BE_GET_INTERFACE
        ),
        (
            ti_fake_track_name,
            s01,
            OVERRIDE_00144BF0,
            f_00144bf0__generated,
            FS_GET_TRACK_NAME
        ),
        (
            ti_fake_rank,
            s01,
            OVERRIDE_00146E98,
            f_00146e98__generated,
            RACE_INTERFACE_RANK_NAME
        ),
        (
            ti_fake_display,
            s01,
            OVERRIDE_00146F88,
            f_00146f88__generated,
            FS_GET_DISPLAY_NAME
        ),
        (
            ti_fake_char,
            s01,
            OVERRIDE_0014EEC8,
            f_0014eec8__generated,
            FS_GET_CHAR_NAME
        ),
        (
            ti_fake_min_sec,
            s05,
            OVERRIDE_0020A1A8,
            f_0020a1a8__generated,
            FS_FORMAT_MIN_SEC
        ),
        (
            ti_fake_loc,
            s05,
            OVERRIDE_0020A4E0,
            f_0020a4e0__generated,
            TI_LOC_TARGET
        ),
        (
            ti_fake_virtual,
            s05,
            OVERRIDE_00200AC0,
            f_00200ac0__generated,
            VIRT
        ),
        (
            ti_fake_from_ascii,
            s08,
            OVERRIDE_002C2540,
            f_002c2540__generated,
            0x002c_2540
        ),
        (
            ti_fake_sprintf_wide,
            s08,
            OVERRIDE_002C26D0,
            f_002c26d0__generated,
            0x002c_26d0
        ),
        (
            ti_fake_sprintf_ascii,
            s08,
            OVERRIDE_002C27C0,
            f_002c27c0__generated,
            0x002c_27c0
        ),
        (
            ti_fake_hash,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            STR_HASH
        ),
        (
            ti_fake_icon,
            s13,
            OVERRIDE_00399730,
            f_00399730__generated,
            FS_SET_ICON
        ),
        (
            ti_fake_find,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            FIND_OBJECT
        ),
        (
            ti_fake_hide,
            s13,
            OVERRIDE_0039E8B8,
            f_0039e8b8__generated,
            FS_HIDE_OBJECT
        ),
        (
            ti_fake_show,
            s13,
            OVERRIDE_0039E948,
            f_0039e948__generated,
            FS_SHOW_OBJECT
        ),
        (
            ti_fake_set_string,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            SET_STRING
        ),
        (
            ti_fake_wrapped,
            s13,
            OVERRIDE_003A0D00,
            f_003a0d00__generated,
            FS_SET_WRAPPED
        ),
        (
            ti_fake_wide,
            s13,
            OVERRIDE_003A0E90,
            f_003a0e90__generated,
            SET_TEXT_BUFFER
        ),
        (
            ti_fake_text_id,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            SET_STRING_ID
        ),
        (
            ti_fake_sprintf,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
        (
            ti_fake_fixuns,
            s15,
            OVERRIDE_004139F8,
            f_004139f8__generated,
            FS_FIXUNSSFSI
        ),
    );

    fn ti_put_ascii(c: &mut Cpu, at: u32, text: &[u8]) {
        for (k, &byte) in text.iter().enumerate() {
            c.bus.write8(at + k as u32, byte);
        }
        c.bus.write8(at + text.len() as u32, 0);
    }

    fn ti_put_wide(c: &mut Cpu, at: u32, text: &[u16]) {
        for (k, &unit) in text.iter().enumerate() {
            c.bus.write16(at + 2 * k as u32, unit);
        }
        c.bus.write16(at + 2 * text.len() as u32, 0);
    }

    fn ti_setup(c: &mut Cpu, seed: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_360a_0000_0000, 0);
        difftest::elf_image(c);
        install_ti_fakes();
        for (at, text) in [
            (0x0046_e4c0, "row%d"),
            (0x0046_e558, "%s - Run"),
            (0x0046_e638, "cell%d"),
            (0x004a_2138, "%d"),
            (0x004a_2140, "%s - %s"),
            (0x004a_2170, "a%d"),
            (0x004a_2178, "b%d"),
        ] {
            difftest::put_c_str(c, at, text);
        }
        c.bus.write32(GATE, 0);
        c.bus.write32(TI_GATE, TI_MAGIC);
        c.bus.write32(TI_SEED, seed);
        c.bus.write32(TI_COUNT, 0);
        c.bus.write32(
            TI_UNWIND,
            if seed % 4 != 3 {
                u32::MAX
            } else {
                (seed / 4) % 70
            },
        );
        let msg_hash = hash_of(c, la(0x0047_0000, -0x1878));
        c.bus.write32(TI_MSG_HASH, msg_hash as u32);
        // Strings the fake callees answer: names (one with a high byte, one empty, one with a
        // percent sign), kind texts and the winner message format.
        ti_put_ascii(c, TI_ASCII, b"Mont Cervin");
        ti_put_ascii(c, TI_ASCII + 0x20, b"Zo\xe9 %s 100%");
        ti_put_ascii(c, TI_ASCII + 0x40, b"");
        ti_put_wide(c, TI_WIDE, &[0x52, 0x61, 0x63, 0x65]);
        ti_put_wide(c, TI_WIDE + 0x40, &[0x53, 0x25, 0x64, 0x4c, 0xe9]);
        ti_put_wide(c, TI_WIDE + 0x80, &[]);
        ti_put_wide(
            c,
            TI_MSG_FORMAT,
            &[0x25, 0x73, 0x20, 0x77, 0x69, 0x6e, 0x73, 0x21],
        );
        // The screen object, the application object and the race records.
        fill_random(c, &mut rng, TI_THIS, 0x400);
        c.bus.write32(
            TI_THIS + 0x9c,
            if seed % 9 == 8 {
                0
            } else {
                1 + rng.next_u32() % 3
            },
        );
        c.bus.write32(TI_THIS + 0x40, TI_SCREEN);
        for k in 0..16 {
            fill_random(c, &mut rng, ti_widget(k), 0x100);
            c.bus.write32(ti_widget(k) + 8, TI_WIDGET_VT);
        }
        fill_table(c, TI_WIDGET_VT, seed);
        fill_random(c, &mut rng, TI_SETUP, 0x100);
        let track = if seed % 61 == 60 {
            [7u8, 0xff][(seed / 61) as usize % 2]
        } else {
            (seed % 7) as u8
        };
        let players = [0u8, 1, 2][(seed as usize / 7) % 3];
        let mode = [1u32, 2, 3, 0, 5, 0xffff_ffff][(seed as usize / 21) % 6];
        c.bus.write8(FS_TRACK, track);
        c.bus.write8(FS_PLAYERS, players);
        c.bus.write32(TI_SETUP, mode);
        c.bus
            .write32(TI_SETUP + 0x70, [3u32, 3, 0, 1][(seed as usize / 5) % 4]);
        let count = if (seed / 11) % 3 == 0 {
            players as u32
        } else {
            [3u32, 6, 1, 4][(seed as usize / 13) % 4]
        };
        c.bus.write32(TI_RACE_INNER + 0x78, count);
        c.bus.write32(TI_RACE + 0xc, TI_RACE_INNER);
        c.bus.write32(TI_APP + FS_ENGINE_LIBRARY, TI_BE);
        c.bus.write32(TI_APP + FS_ENGINE_RACE, TI_RACE);
        c.bus.write32(TI_APP + FS_ENGINE_STRINGS, TI_LOC);
        c.bus.write32(TI_APP + FS_ENGINE_MODE_MAN, TI_SETUP);
        c.bus.write32(TI_LOC + 4, TI_LOC_VT);
        c.bus
            .write16(TI_LOC_VT + 0x20, [0u16, 4, 0xfffc, 8][seed as usize % 4]);
        c.bus.write32(TI_LOC_VT + 0x24, TI_LOC_TARGET);
        c.bus.write32(gp_word(FS_GP_ENGINE), TI_APP);
        c.bus.write32(
            gp_word(FS_GP_PRACTICE),
            [0u32, 1][(seed as usize / 252) % 2],
        );
        c.bus.write32(gp_word(FS_GP_SECONDS), 0x3c88_8889);
        c.bus
            .write32(FS_ONLINE, [0u32, 1][(seed as usize / 126) % 2]);
        // Per player: the place (hits and misses of every row), the finished word; per rider:
        // the time (zero, small, large and with the sign bit); per place: the rider.
        for k in 0..8u32 {
            let place = [0u32, 1, 2, 3, 4, 5, 6, 0xffff_ffff][(rng.next_u32() % 8) as usize];
            c.bus.write32(FS_PLACE + 4 * k, place);
            c.bus.write32(
                FS_FINISHED + 4 * k,
                [0u32, 1, 2][(rng.next_u32() % 3) as usize],
            );
            let time = [0u32, 1, 59, 60, 3599, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff]
                [(rng.next_u32() % 8) as usize];
            c.bus.write32(
                FS_TIME + 4 * k,
                if rng.next_u32() % 3 == 0 {
                    rng.next_u32()
                } else {
                    time
                },
            );
        }
        for k in 0..6u32 {
            c.bus.write32(FS_ROW_RIDER + 4 * k, rng.next_u32() % 8);
        }
        for n in 0..256u32 {
            let value: u64 = match rng.next_u32() % 6 {
                0 | 1 => 0,
                2 => 1,
                3 | 4 => ti_widget(rng.next_u32()) as u64,
                _ => 0x1_0000_0000 | rng.next_u32() as u64,
            };
            c.bus.write64(TI_ANSWERS + 8 * n, value);
        }
        // The buttons' ids: the first one's 1 can become the replay caption.
        for (k, id) in [[1u32, 1, 2, 3][seed as usize % 4], 2, 3, 4, 5]
            .into_iter()
            .enumerate()
        {
            c.bus.write32(FS_BUTTON_IDS + 4 * k as u32, id);
        }
        // The manager is held typed, as in the game: a raw read of its words goes wrong.
        crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, TI_SETUP);
        c.pc = 0x001e_6718;
        c.g[A0][0] = wide(TI_THIS, seed);
    }

    /// Branches: the early return (`+0x9c == 0`); every track kind 0..=6 (and 7 and -1, which
    /// take no kind text) with 0, 1 and 2 players and every event mode (1, 2, 3, 0, 5, -1); the
    /// place marker of the pair and peak events; shown rows (human and setup names, finished
    /// and unfinished, time rows with and without the sign bit, score rows) and hidden rows
    /// (peak, pair, race counts); every hint chain (race modes by place, peak, practice, places
    /// 0..=3, the pair winner message and its hidden form for unequal counts and equal times);
    /// the medal widgets (both players, ties, the practice icon); online and offline buttons
    /// (ids 1, 2 and 3, the replay caption); unwinding at several calls. Not reached: a
    /// button row past the fifth (no such iteration) and an offline row past the fifth.
    #[test]
    fn final_standings_transition_in_boundary() {
        fn new(c: &mut Cpu) {
            final_standings_transition_in_a(c);
            c.bus.write64(TI_RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(new, 504, &ti_setup, keep, &[]);
    }

    /// The race count follows the typed game module and AI: their blocks still hold the old
    /// values.
    #[test]
    fn final_standings_race_count_is_the_typed_ais() {
        let mut c = difftest::fresh();
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(gp_word(FS_GP_ENGINE), TI_APP);
        c.bus.write32(TI_APP + FS_ENGINE_RACE, TI_RACE);
        c.bus.write32(TI_RACE + 0xc, TI_RACE_INNER);
        c.bus.write32(TI_RACE_INNER + 0x78, 3);
        assert_eq!(fs_race_count(&mut c), 3);
        c.object::<GameModule>(TI_RACE).ai = TI_RACE_INNER + 0x100;
        c.object::<Ai>(TI_RACE_INNER + 0x100).riders_allocated = 6;
        assert_eq!(fs_race_count(&mut c), 6);
    }
}
