//! `src/wscript/wscriptmission.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-wscript-wscriptmission-1`): the two refreshers of the uber-trick screen
//! (`cFEStateUberTrick`): `RefreshTrickList` (the trick menu: labels, marks, tab colours and the
//! left-to-right layout of the tab widgets) and `UpdateCost` (the cost and money texts).
//!
//! State stays in guest RAM where the register-level code still reads it, through named
//! offsets:
//!
//! - the screen object (`this`): the manager at `+0x10` (its texture set at `+0x58`), the list of
//!   UI screens at `+0x24`, the player byte at `+0x44`, the two menu objects at `+0x4c` and
//!   `+0x50` (each holds its rider at `+0xa0`, whose slot byte is at `+0x18`) and the three
//!   colours of a mark at `+0x54` (the current trick), `+0x58` (any other) and `+0x5c` (owned).
//! - a UI object: the vtable at `+8` (slots of `{ i16 delta; i16; fn }`), the index word at
//!   `+0x18`, the position (three floats) at `+0x44`, the highlight word at `+0x78` and the
//!   colour at `+0x7c`.
//!
//! Calls into code that is still register-level are `gcall`s / `gvcall`s by address. The
//! buffers the old bodies hand to callees (the name buffer, the trick count, the size, position
//! and extent vectors) are guest memory lent for the call (`scratch::lend`; `RefreshTrickList`
//! keeps the old frame's size and offsets, so vectors a callee leaves unwritten read the same
//! bytes); the label and mark lists and the tab and second-widget positions are Rust values.
//!
//! Floats: the position arithmetic (`+ 10.0` and the sums that lay the three tab widgets out)
//! goes through [`FpuF32`] in the old operation order, since the results reach UI objects'
//! memory. The `f12` argument of `SetButtonIcon` (the three pool constants at `gp - 0x5a00`,
//! `gp - 0x59fc` and `gp - 0x59f8`) is set before each of its calls and stays set after them,
//! as the old body leaves it.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, saved registers
//! (the old frame's register saves), the scratch values the old bodies left in registers (other
//! than `f12`), the resume entries of the generated body (a callee that unwinds ends the
//! function, as everywhere in the typed files). A slot of the jump table that does not name
//! one of the seven arms (the table is fixed read-only data) halts with a message instead of
//! jumping out.

/// `UIList_First(list)`: the first screen of a `cList`.
#[cfg(test)]
const UI_LIST_FIRST: u32 = 0x0039_7840;
use crate::abi::arg;
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `sprintf(buf, fmt, ...)`.
const SPRINTF: u32 = 0x0041_7828;
/// `StrHash(str)` (`GetHashValue32`).
#[cfg(test)]
const STR_HASH: u32 = 0x0031_7670;
/// `UIScreen_FindObject(screen, hash)`: 0 when the screen has no such object.
#[cfg(test)]
const UI_SCREEN_FIND_OBJECT: u32 = 0x0039_d860;
/// `BELibrary_GetInstance()`.
#[cfg(test)]
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
/// `BELibrary_GetInterface(be, kind)`.
#[cfg(test)]
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
/// `BEBAGTInt_GetTrickTableEntry(iface, player, slot, int* count)`: the table of 8-byte entries.
#[cfg(test)]
const GET_TRICK_TABLE_ENTRY: u32 = 0x0014_ff90;
/// `BEBAGTInt_GetUberTrickSlotValue(iface, player, slot, which)`.
#[cfg(test)]
const GET_UBER_TRICK_SLOT_VALUE: u32 = 0x0014_fea8;
/// `BEBAGTInt_TestUberTrickBitB(iface, player, slot, index)`: whether the trick is shown.
#[cfg(test)]
const TEST_UBER_TRICK_BIT_B: u32 = 0x0015_0048;
/// `BEBAGTInt_TestUberTrickBitA(iface, player, slot, index)`: whether the trick is owned.
#[cfg(test)]
const TEST_UBER_TRICK_BIT_A: u32 = 0x0014_ffb8;
/// `Trick_GetGrabName(id)`: the display string of a trick name id.
const TRICK_GET_GRAB_NAME: u32 = 0x0011_6938;
/// `UIText_SetString(text, str)`.
#[cfg(test)]
const UI_TEXT_SET_STRING: u32 = 0x003a_0c50;
/// `UITextureSet_Find(set, hash)`: a colour.
#[cfg(test)]
const UI_TEXTURE_SET_FIND: u32 = 0x0039_8380;
/// `cFEStateUberTrick_SetButtonIcon(object, colour, float a)`.
#[cfg(test)]
const SET_BUTTON_ICON: u32 = 0x0018_3d08;
/// `UIText_GetTextSize(object, float3* out)`.
#[cfg(test)]
const UI_TEXT_GET_TEXT_SIZE: u32 = 0x003a_1030;
/// `UIObject_GetWorldPosition(object, float3* out)`.
#[cfg(test)]
const UI_OBJECT_GET_WORLD_POSITION: u32 = 0x003a_0290;
/// `FE_FormatMoney(amount)`: the dollar string.
#[cfg(test)]
const FE_FORMAT_MONEY: u32 = 0x0019_8af0;
/// `BENewPlayerInt_GetCharacterBySlot(iface, player)`.
#[cfg(test)]
const GET_CHARACTER_BY_SLOT: u32 = 0x0014_7488;
/// `BEEconInt_GetMoney(iface, player, character)`.
#[cfg(test)]
const GET_MONEY: u32 = 0x0015_0928;

// --- Guest data. -------------------------------------------------------------------------------

// The uber-trick screen.
const THIS_MANAGER: u32 = 0x10;
const THIS_LIST: u32 = 0x24;
const THIS_PLAYER: u32 = 0x44;
const THIS_MAIN_MENU: u32 = 0x4c;
const THIS_TRICK_MENU: u32 = 0x50;
/// The mark colours: the current trick, any other, an owned one.
const THIS_COLOUR_CURRENT: u32 = 0x54;
const THIS_COLOUR_OTHER: u32 = 0x58;
const THIS_COLOUR_OWNED: u32 = 0x5c;
/// The texture set inside the manager.
const MANAGER_TEXTURES: u32 = 0x58;
/// A menu object's rider, and the rider's slot byte.
const MENU_RIDER: u32 = 0xa0;
const RIDER_SLOT: u32 = 0x18;

// A UI object.
const OBJ_VTABLE: u32 = 0x8;
const OBJ_INDEX: u32 = 0x18;
const OBJ_POSITION: u32 = 0x44;
const OBJ_HIGHLIGHT: u32 = 0x78;
const OBJ_COLOUR: u32 = 0x7c;
/// Vtable slots (`fn(this, int)`): 8 and 9 take a flag, 20 fills a float3 (the object's size).
const SLOT_FLAG_A: u32 = 8;
const SLOT_FLAG_B: u32 = 9;
const SLOT_GET_SIZE: u32 = 20;

/// A trick table entry (8 bytes): the name id at `+4`.
const TRICK_ENTRY_SIZE: u32 = 8;
const TRICK_ENTRY_NAME: u32 = 4;
const TRICK_ENTRY_ID: u32 = 6;

// Read-only data.
/// `"Trick%02d"` and the mark format, the colour names, the tab names, the widget names, the
/// jump table on the slot and the zero vector.
const FMT_LABEL: u32 = 0x0045_d940;
const FMT_MARK: u32 = 0x004a_1418;
const COLOUR_NAMES: [u32; 5] = [
    0x004a_1420,
    0x004a_1428,
    0x004a_1430,
    0x004a_1438,
    0x0045_d950,
];
const TAB_NAMES: [u32; 3] = [0x0045_d960, 0x0045_d970, 0x0045_d980];
const WIDGET_NAMES: [u32; 3] = [0x004a_1440, 0x004a_1448, 0x004a_1450];
const SLOT_JUMP_TABLE: u32 = 0x0045_d990;
const ZERO_VECTOR: u32 = 0x004f_f0d8;
/// The names of the cost and money texts of `UpdateCost`.
const COST_NAME: u32 = 0x0045_d9b8;
const MONEY_NAME: u32 = 0x0045_d9c8;
/// The `f12` constants of the three `SetButtonIcon` calls, relative to `gp`.
const GP_BUTTON_A: u32 = 0x5a00;
const GP_BUTTON_B: u32 = 0x59fc;
const GP_BUTTON_C: u32 = 0x59f8;

/// The arms of the jump table (the code addresses the old body dispatched to).
const ARM_C1: u32 = 0x0018_41b0;
const ARM_C3: u32 = 0x0018_41b8;
const ARM_C0: u32 = 0x0018_41c0;
const ARM_C0_C1: u32 = 0x0018_41c8;
const ARM_C3_C2: u32 = 0x0018_41d4;
const ARM_C2: u32 = 0x0018_41d8;
const ARM_NONE: u32 = 0x0018_41dc;

/// The labels and marks shown (nine of each).
const SHOWN: u32 = 9;
/// `10.0f`.
const TEN: FpuF32 = FpuF32(0x4120_0000);
/// "No highlight" word.
const NO_HIGHLIGHT: u32 = 0xffff_ffff;

// The guest block `RefreshTrickList` lends its callees: the old frame's size, with the name
// buffer, the trick count and the vectors the callees fill at the old offsets (from its base).
// A callee that leaves its vector unwritten (the boundary fakes) then leaves the same stack
// bytes for both sides to read.
const REFRESH_FRAME: u32 = 0x220;
/// The name buffer, which doubles as the first size vector.
const F_NAME: u32 = 0x60;
const F_SIZE0: u32 = 0x60;
const F_SIZE1: u32 = 0x70;
const F_SIZE2: u32 = 0x80;
const F_POS_W0: u32 = 0xa0;
const F_POS_W2: u32 = 0xc0;
const F_EXT_T0: u32 = 0x100;
const F_EXT_T1: u32 = 0x110;
const F_EXT_T2: u32 = 0x120;
const F_COUNT: u32 = 0x130;
// The trick-count word `UpdateCost` lends `GetTrickTableEntry`.
const COST_FRAME: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A signed byte, sign-extended to a word (`lb`).
fn rd_i8(c: &mut Cpu, a: u32) -> u32 {
    c.lb(a) as u32
}

/// A float3 (12 bytes, at any alignment, as the `ldl`/`ldr`/`lw` pairs read it) as a Rust value.
fn get12(c: &mut Cpu, src: u32) -> [u8; 12] {
    let mut bytes = [0u8; 12];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.lbu(src.wrapping_add(i as u32)) as u8;
    }
    bytes
}

/// Store a float3 value (12 bytes, at any alignment).
fn put12(c: &mut Cpu, dst: u32, bytes: &[u8; 12]) {
    for (i, b) in bytes.iter().enumerate() {
        c.sb(dst.wrapping_add(i as u32), *b as u64);
    }
}

/// The `x` of a float3 value.
fn x_of(v: &[u8; 12]) -> FpuF32 {
    FpuF32(u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
}

/// Set the `x` of a float3 value.
fn set_x(v: &mut [u8; 12], x: FpuF32) {
    v[..4].copy_from_slice(&x.0.to_le_bytes());
}

/// Finish a function with no result that made calls: the caller's return address back (nothing
/// if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The player byte of the screen, sign-extended.
fn player(c: &mut Cpu, this: u32) -> u32 {
    rd_i8(c, this.wrapping_add(THIS_PLAYER))
}

/// `BELibrary_GetInterface(BELibrary_GetInstance(), kind)`.
fn interface(c: &mut Cpu, kind: u32) -> R<u32> {
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    ssx3_game_be::library::call_be_library_get_interface(c, kind)
}

/// The object of the screen named `name` (a string address).
fn find_object(c: &mut Cpu, screen: u32, name: u32) -> R<u32> {
    let hash = ssx3_game_fe::ui_boundaries::call_str_hash_a(c, name)?;
    ssx3_game_fe::widget_support::call_ui_screen_find_object_a(c, screen, hash)
}

/// The colour named `name` in the manager's texture set.
fn find_colour(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let manager = rd32(c, this.wrapping_add(THIS_MANAGER));
    let hash = ssx3_game_fe::ui_boundaries::call_str_hash_a(c, name)?;
    ssx3_game_fe::music_list_support::call_texture_adapter(
        c,
        manager.wrapping_add(MANAGER_TEXTURES),
        hash,
    )
}

/// The slot of the rider of a menu object (`+0xa0`), `default` when it has none.
fn rider_slot(c: &mut Cpu, menu: u32, default: u32) -> u32 {
    let rider = rd32(c, menu.wrapping_add(MENU_RIDER));
    if rider == 0 {
        default
    } else {
        rd_i8(c, rider.wrapping_add(RIDER_SLOT))
    }
}

/// Set a tab object's colour and highlight (`SetButtonIcon` with the `f12` constant at
/// `gp - gp_off`).
fn set_tab(c: &mut Cpu, tab: u32, colour: u32, gp_off: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let button = rd32(c, gp.wrapping_sub(gp_off));
    ssx3_game_fe::festatesmisc_4::call_uber_trick_set_button_icon_a(c, tab, colour, button)?;
    wr32(c, tab.wrapping_add(OBJ_COLOUR), colour);
    wr32(c, tab.wrapping_add(OBJ_HIGHLIGHT), NO_HIGHLIGHT);
    Ok(())
}

// --- The uber-trick screen. --------------------------------------------------------------------

/// `void cFEStateUberTrick_RefreshTrickList(cFEStateUberTrick* this)` (0x183de0): refresh the
/// trick menu. Clear the nine `Trick%02d` labels and `ck%02d` marks of the screen, then fill
/// one label per shown trick of the rider's slot (name, mark: owned / current / other colour),
/// colour the three tab objects (the colours by slot through a jump table) and lay the three
/// tab widgets out left to right.
pub fn cfe_state_uber_trick_refresh_trick_list(c: &mut Cpu, this: u32) -> R<()> {
    scratch::lend(c, REFRESH_FRAME, |c, sp| refresh_trick_list(c, this, sp))
}

fn refresh_trick_list(c: &mut Cpu, this: u32, sp: u32) -> R<()> {
    let screen =
        ssx3_game_fe::widget_support::call_ui_list_first_a(c, this.wrapping_add(THIS_LIST))?;
    let mut labels = [0u32; SHOWN as usize];
    let mut marks = [0u32; SHOWN as usize];
    let name = sp.wrapping_add(F_NAME);

    // Clear the labels and the marks.
    for i in 0..SHOWN {
        gcall(c, SPRINTF, [name, FMT_LABEL, i])?;
        let label = find_object(c, screen, name)?;
        labels[i as usize] = label;
        if label != 0 {
            gvcall(c, label, OBJ_VTABLE, SLOT_FLAG_A, &[1])?;
            gvcall(c, label, OBJ_VTABLE, SLOT_FLAG_B, &[0])?;
            wr32(c, label.wrapping_add(OBJ_INDEX), 0xffff_ffff);
        }
        gcall(c, SPRINTF, [name, FMT_MARK, i])?;
        let mark = find_object(c, screen, name)?;
        marks[i as usize] = mark;
        if mark != 0 {
            gvcall(c, mark, OBJ_VTABLE, SLOT_FLAG_B, &[0])?;
            wr32(c, mark.wrapping_add(OBJ_INDEX), 0xffff_ffff);
        }
    }

    // The rider's slot (1 without a rider) and the tricks of that slot.
    let main_menu = rd32(c, this.wrapping_add(THIS_MAIN_MENU));
    let slot = rider_slot(c, main_menu, 1);
    let in_table = slot < 10;
    let _iface = interface(c, 6)?;
    let _who = player(c, this);
    let table = ssx3_game_be::beintbagt::call_be_bagt_int_get_trick_table_entry(
        c,
        slot,
        sp.wrapping_add(F_COUNT),
    )?;
    let who = player(c, this);
    let current =
        ssx3_game_be::beintbagt::call_bebagt_int_get_uber_trick_slot_value(c, who, slot, 1)?;
    // Read once: no later callee gets the count's address.
    let count = rd32(c, sp.wrapping_add(F_COUNT)) as i32;
    let mut shown = 0usize;
    let mut entry = table.wrapping_add(TRICK_ENTRY_NAME);
    let mut j = 0i32;
    if count > 0 {
        loop {
            let who = player(c, this);
            let is_shown = ssx3_game_be::beintbagt::call_bebagt_int_test_uber_trick_bit_b(
                c, who, slot, j as u32,
            )?;
            if is_shown != 0 {
                let label = labels.get(shown).copied().unwrap_or(0);
                if label != 0 {
                    let id = c.lhu(entry) as u32;
                    let text = gcall(c, TRICK_GET_GRAB_NAME, [id])?;
                    ssx3_game_fe::text_support::call_set_string_a(c, label, text)?;
                    gvcall(c, label, OBJ_VTABLE, SLOT_FLAG_B, &[1])?;
                    gvcall(c, label, OBJ_VTABLE, SLOT_FLAG_A, &[0])?;
                    wr32(c, label.wrapping_add(OBJ_INDEX), j as u32);
                }
                let mark = marks.get(shown).copied().unwrap_or(0);
                if mark != 0 {
                    gvcall(c, mark, OBJ_VTABLE, SLOT_FLAG_B, &[1])?;
                    let who = player(c, this);
                    let owned = ssx3_game_be::beintbagt::call_bebagt_int_test_uber_trick_bit_a(
                        c, who, slot, j as u32,
                    )?;
                    let colour = if owned != 0 {
                        rd32(c, this.wrapping_add(THIS_COLOUR_OWNED))
                    } else if current != j as u32 {
                        rd32(c, this.wrapping_add(THIS_COLOUR_OTHER))
                    } else {
                        rd32(c, this.wrapping_add(THIS_COLOUR_CURRENT))
                    };
                    wr32(c, mark.wrapping_add(OBJ_HIGHLIGHT), NO_HIGHLIGHT);
                    wr32(c, mark.wrapping_add(OBJ_COLOUR), colour);
                }
                shown += 1;
            }
            j = j.wrapping_add(1);
            entry = entry.wrapping_add(TRICK_ENTRY_SIZE);
            if j >= count {
                break;
            }
        }
    }

    // The five colours, and the two the slot picks for the first two tabs.
    let c0 = find_colour(c, this, COLOUR_NAMES[0])?;
    let c1 = find_colour(c, this, COLOUR_NAMES[1])?;
    let c2 = find_colour(c, this, COLOUR_NAMES[2])?;
    let c3 = find_colour(c, this, COLOUR_NAMES[3])?;
    let c4 = find_colour(c, this, COLOUR_NAMES[4])?;
    let (mut first, mut second) = (0u32, 0u32);
    if in_table {
        let arm = rd32(c, SLOT_JUMP_TABLE.wrapping_add(4 * slot));
        match arm {
            ARM_C1 => first = c1,
            ARM_C3 => first = c3,
            ARM_C0 => first = c0,
            ARM_C0_C1 => {
                first = c0;
                second = c1;
            }
            ARM_C3_C2 => {
                second = c3;
                first = c2;
            }
            ARM_C2 => first = c2,
            ARM_NONE => {}
            _ => {
                (c.hooks.fatal)(
                    c,
                    0x0018_41b0,
                    "RefreshTrickList: jump table slot is no known arm",
                );
                return Err(Unwound);
            }
        }
    }

    // The tab objects take their colours.
    let t0 = find_object(c, screen, TAB_NAMES[0])?;
    set_tab(c, t0, first, GP_BUTTON_A)?;
    let t1 = find_object(c, screen, TAB_NAMES[1])?;
    set_tab(c, t1, second, GP_BUTTON_B)?;
    let t2 = find_object(c, screen, TAB_NAMES[2])?;
    set_tab(c, t2, c4, GP_BUTTON_C)?;

    // Lay the tab widgets out left to right.
    let w0 = find_object(c, screen, WIDGET_NAMES[0])?;
    let w1 = find_object(c, screen, WIDGET_NAMES[1])?;
    let w2 = find_object(c, screen, WIDGET_NAMES[2])?;
    // The callees fill their vectors; only the `x` of each is used, read once after the call.
    ssx3_game_fe::text_support::call_get_text_size_a(c, w0, sp + F_SIZE0)?;
    let size0 = rdf(c, sp + F_SIZE0) + TEN;
    ssx3_game_fe::text_support::call_get_text_size_a(c, w1, sp + F_SIZE1)?;
    ssx3_game_fe::text_support::call_get_text_size_a(c, w2, sp + F_SIZE2)?;
    let size2 = rdf(c, sp + F_SIZE2) + TEN;
    ssx3_game_ui::uithing::call_ui_object_get_world_position(c, w0, sp + F_POS_W0)?;
    let pos_w0_x = rdf(c, sp + F_POS_W0);
    ssx3_game_ui::uithing::call_ui_object_get_world_position(c, w2, sp + F_POS_W2)?;
    let pos_w2_x = rdf(c, sp + F_POS_W2);
    let mut pos_t0 = get12(c, t0.wrapping_add(OBJ_POSITION));
    let mut pos_t1 = get12(c, t1.wrapping_add(OBJ_POSITION));
    let mut pos_t2 = get12(c, t2.wrapping_add(OBJ_POSITION));
    gvcall(c, t0, OBJ_VTABLE, SLOT_GET_SIZE, &[sp + F_EXT_T0])?;
    let ext0 = rdf(c, sp + F_EXT_T0);
    gvcall(c, t1, OBJ_VTABLE, SLOT_GET_SIZE, &[sp + F_EXT_T1])?;
    let ext1_got = rdf(c, sp + F_EXT_T1);
    gvcall(c, t2, OBJ_VTABLE, SLOT_GET_SIZE, &[sp + F_EXT_T2])?;

    // The first two tabs start at the first widget's right edge; the second follows the first
    // when it has a colour (else its extent is the zero vector's).
    let start = pos_w0_x + size0;
    set_x(&mut pos_t0, start);
    set_x(&mut pos_t1, start);
    let has_second = rd32(c, t1.wrapping_add(OBJ_COLOUR)) != 0;
    let ext1 = if has_second {
        let first_end = ext0 + TEN;
        let ext1 = ext1_got + TEN;
        let second_start = start + first_end;
        set_x(&mut pos_t1, second_start);
        ext1
    } else {
        x_of(&get12(c, ZERO_VECTOR))
    };
    let third = pos_w2_x + size2;
    set_x(&mut pos_t2, third);
    put12(c, t0.wrapping_add(OBJ_POSITION), &pos_t0);
    put12(c, t1.wrapping_add(OBJ_POSITION), &pos_t1);
    put12(c, t2.wrapping_add(OBJ_POSITION), &pos_t2);
    // The second widget follows the first one, its tabs and their extents.
    let pos_w0 = get12(c, w0.wrapping_add(OBJ_POSITION));
    let mut pos_w1 = get12(c, w1.wrapping_add(OBJ_POSITION));
    let mut x = x_of(&pos_w0) + size0;
    x = x + TEN;
    x = x + ext0;
    x = x + ext1;
    set_x(&mut pos_w1, x);
    put12(c, w1.wrapping_add(OBJ_POSITION), &pos_w1);
    Ok(())
}

/// `void cFEStateUberTrick_UpdateCost(cFEStateUberTrick* this)` (0x184520): refresh the two
/// text objects of the screen: the name of the selected trick (the table entry of the trick
/// menu's rider slot under the main menu's, through `FE_FormatMoney`, into the cost text) and
/// the player's money (into the money text), each only when the screen has that object.
pub fn cfe_state_uber_trick_update_cost(c: &mut Cpu, this: u32) -> R<()> {
    scratch::lend(c, COST_FRAME, |c, sp| update_cost(c, this, sp))
}

fn update_cost(c: &mut Cpu, this: u32, sp: u32) -> R<()> {
    let main_menu = rd32(c, this.wrapping_add(THIS_MAIN_MENU));
    let trick_menu = rd32(c, this.wrapping_add(THIS_TRICK_MENU));
    let rider_b = rd32(c, trick_menu.wrapping_add(MENU_RIDER));
    let rider_a = rd32(c, main_menu.wrapping_add(MENU_RIDER));
    let trick = rd_i8(c, rider_b.wrapping_add(RIDER_SLOT));
    let category = rd_i8(c, rider_a.wrapping_add(RIDER_SLOT));
    let _iface = interface(c, 6)?;
    let _who = player(c, this);
    let table = ssx3_game_be::beintbagt::call_be_bagt_int_get_trick_table_entry(c, category, sp)?;
    let screen =
        ssx3_game_fe::widget_support::call_ui_list_first_a(c, this.wrapping_add(THIS_LIST))?;
    let cost = find_object(c, screen, COST_NAME)?;
    if cost != 0 {
        let entry = table.wrapping_add(trick << 3);
        let id = c.lhu(entry.wrapping_add(TRICK_ENTRY_ID)) as u32;
        let text = ssx3_game_fe::messagecenter::call_format_adapter(c, id)?;
        ssx3_game_fe::text_support::call_set_string_a(c, cost, text)?;
    }
    let money_text = find_object(c, screen, MONEY_NAME)?;
    if money_text != 0 {
        let _iface = interface(c, 1)?;
        let who = player(c, this);
        let character = ssx3_game_fe::profile_support::call_get_character_adapter(c, who)?;
        let character = character as u8 as i8 as i32 as u32;
        let _iface = interface(c, 0xb)?;
        let who = player(c, this);
        let money = ssx3_game_be::beintecon::call_be_econ_int_get_money(c, who, character)?;
        let text = ssx3_game_fe::messagecenter::call_format_adapter(c, money)?;
        ssx3_game_fe::text_support::call_set_string_a(c, money_text, text)?;
    }
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_refresh_trick_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cfe_state_uber_trick_refresh_trick_list(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_update_cost(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cfe_state_uber_trick_update_cost(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0018_3de0,
        a_refresh_trick_list,
        "cFEStateUberTrick_RefreshTrickList",
    ),
    (0x0018_4520, a_update_cost, "cFEStateUberTrick_UpdateCost"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP, fill};
    use ssx3_ee_rt::cpu::sx;

    /// The game's own table of the ten slots' arms.
    const GAME_ARMS: [u32; 10] = [
        ARM_C0, ARM_C1, ARM_C2, ARM_C3, ARM_C0_C1, ARM_NONE, ARM_NONE, ARM_NONE, ARM_NONE,
        ARM_C3_C2,
    ];

    const SEEDS: u32 = 300;
    /// The gate of the fake callees (the real bodies run when it is off), their call counter and
    /// their per-run answers. (This file's own gate word and magic: other units of the crate
    /// hook the same slots.)
    const GATE: u32 = DATA + 0x5d00;
    const COUNTER: u32 = GATE + 4;
    /// Bits the fakes answer from (found objects, trick flags, colours), the trick count, and
    /// whether the named lookups may fail (`UpdateCost`).
    const BITS_A: u32 = GATE + 8;
    const BITS_B: u32 = GATE + 12;
    const BITS_C: u32 = GATE + 16;
    const COUNT: u32 = GATE + 20;
    const NAMED_NULLABLE: u32 = GATE + 24;
    const MAGIC: u32 = 0x5c0d_a002;

    /// The screen, the manager, the two menus, their riders, the vtable, the UI screen, the
    /// trick table and the UI objects the lookups hand out (0x100 apart).
    const THIS: u32 = DATA + 0x100;
    const MANAGER: u32 = DATA + 0x200;
    const MAIN_MENU: u32 = DATA + 0x300;
    const TRICK_MENU: u32 = DATA + 0x340;
    const RIDER_A: u32 = DATA + 0x380;
    const RIDER_B: u32 = DATA + 0x3c0;
    const VTABLE: u32 = DATA + 0x1800;
    const SCREEN: u32 = DATA + 0x1900;
    const TABLE: u32 = DATA + 0x4000;
    const OBJECTS: u32 = DATA + 0x10000;
    const OBJECT_COUNT: u32 = 40;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float's bits: ordinary values and zeros (no NaNs: the position arithmetic is checked
    /// on numbers, the PS2 float rules are those of `FpuF32` on both sides).
    fn rf(r: &mut Rng) -> u32 {
        const F: [f32; 8] = [0.0, 0.5, 1.0, -1.0, 0.0078125, 3.5, 100.0, -77.25];
        F[(r.next_u32() % 8) as usize].to_bits()
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5c0d_a000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    /// What a fake callee answers: the first screen, the hash of a name (`0x100` for a name in
    /// the data section, `0x200` for one built on the stack), the objects (by call index, none
    /// now and then), the trick table and count, trick flags from bits, colours (zero now and
    /// then), size and position vectors; everything else a hash of the call.
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let a3 = c.g[A3][0] as u32;
        // Answers depend on the call index and target only: the old body leaves stale
        // argument registers (a0 of `GetInstance`, ...) that the typed side does not pass.
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let bits_a = c.bus.read32(BITS_A);
        let bits_b = c.bus.read32(BITS_B);
        let bits_c = c.bus.read32(BITS_C);
        let bit = |w: u32, k: u32| (w >> (k % 32)) & 1;
        let v0 = match addr {
            UI_LIST_FIRST => SCREEN,
            SPRINTF => 0,
            STR_HASH => {
                if a0 < 0x0060_0000 {
                    0x100 | (n & 0xff)
                } else {
                    0x200 | (n & 0xff)
                }
            }
            UI_SCREEN_FIND_OBJECT => {
                let named = a1 & 0x100 != 0;
                let nullable = !named || c.bus.read32(NAMED_NULLABLE) != 0;
                if nullable && bit(bits_a, n) == 0 {
                    0
                } else {
                    OBJECTS + 0x100 * (n % OBJECT_COUNT)
                }
            }
            GET_TRICK_TABLE_ENTRY => {
                let count = c.bus.read32(COUNT);
                c.bus.write32(a3, count);
                TABLE
            }
            GET_UBER_TRICK_SLOT_VALUE => (bits_a >> (n % 29)) & 7,
            TEST_UBER_TRICK_BIT_B => bit(bits_c, n),
            TEST_UBER_TRICK_BIT_A => bit(bits_b, n),
            UI_TEXTURE_SET_FIND => {
                if bit(bits_c, n * 7) == 0 {
                    0
                } else {
                    h as u32 | 1
                }
            }
            UI_TEXT_GET_TEXT_SIZE | UI_OBJECT_GET_WORLD_POSITION => {
                const F: [f32; 8] = [0.0, 0.5, 1.0, -1.0, 0.0078125, 3.5, 100.0, -77.25];
                for k in 0..3u32 {
                    let f = F[((h >> (8 * k)) % 8) as usize].to_bits();
                    c.bus.write32(a1 + 4 * k, f);
                }
                0
            }
            GET_CHARACTER_BY_SLOT | GET_MONEY => h as u32,
            _ => 0x0080_0000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
        c.f[0] = h as u32;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gate_fakes! {
        (fk_list_first, PV_LIST_FIRST, UI_LIST_FIRST, ssx3_ee::s13::OVERRIDE_00397840, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_sprintf, PV_SPRINTF, SPRINTF, ssx3_ee::s15::OVERRIDE_00417828, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_str_hash, PV_STR_HASH, STR_HASH, ssx3_ee::s10::OVERRIDE_00317670, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_object, PV_FIND_OBJECT, UI_SCREEN_FIND_OBJECT, ssx3_ee::s13::OVERRIDE_0039D860, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_instance, PV_INSTANCE, BELIBRARY_GET_INSTANCE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_interface, PV_INTERFACE, BELIBRARY_GET_INTERFACE, ssx3_ee::s01::OVERRIDE_0014DD58, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_trick_table, PV_TRICK_TABLE, GET_TRICK_TABLE_ENTRY, ssx3_ee::s01::OVERRIDE_0014FF90, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_slot_value, PV_SLOT_VALUE, GET_UBER_TRICK_SLOT_VALUE, ssx3_ee::s01::OVERRIDE_0014FEA8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_bit_b, PV_BIT_B, TEST_UBER_TRICK_BIT_B, ssx3_ee::s01::OVERRIDE_00150048, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_bit_a, PV_BIT_A, TEST_UBER_TRICK_BIT_A, ssx3_ee::s01::OVERRIDE_0014FFB8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_grab_name, PV_GRAB_NAME, TRICK_GET_GRAB_NAME, ssx3_ee::s00::OVERRIDE_00116938, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_string, PV_SET_STRING, UI_TEXT_SET_STRING, ssx3_ee::s13::OVERRIDE_003A0C50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_texture_find, PV_TEXTURE_FIND, UI_TEXTURE_SET_FIND, ssx3_ee::s13::OVERRIDE_00398380, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_button_icon, PV_BUTTON_ICON, SET_BUTTON_ICON, ssx3_ee::s02::OVERRIDE_00183D08, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_text_size, PV_TEXT_SIZE, UI_TEXT_GET_TEXT_SIZE, ssx3_ee::s13::OVERRIDE_003A1030, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_world_pos, PV_WORLD_POS, UI_OBJECT_GET_WORLD_POSITION, ssx3_ee::s13::OVERRIDE_003A0290, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_format_money, PV_FORMAT_MONEY, FE_FORMAT_MONEY, ssx3_ee::s03::OVERRIDE_00198AF0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_char_by_slot, PV_CHAR_BY_SLOT, GET_CHARACTER_BY_SLOT, ssx3_ee::s01::OVERRIDE_00147488, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_money, PV_MONEY, GET_MONEY, ssx3_ee::s01::OVERRIDE_00150928, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// The world both functions run in: the fakes armed with random answers, the screen with its
    /// menus and riders (the slot bytes `slot_a` / `slot_b`; a rider may be missing), the UI
    /// objects with their vtable, the trick table, the read-only data and the constants the
    /// code reads.
    fn world(c: &mut Cpu, r: &mut Rng, slot_a: u32, slot_b: u32, riders: bool) {
        arm(c);
        for w in [BITS_A, BITS_B, BITS_C] {
            let v = r.next_u32();
            put32(c, w, v);
        }
        // The screen.
        for w in 0..0x20 {
            let v = r.next_u32();
            put32(c, THIS + 4 * w, v);
        }
        put32(c, THIS + THIS_MANAGER, MANAGER);
        put32(c, THIS + THIS_MAIN_MENU, MAIN_MENU);
        put32(c, THIS + THIS_TRICK_MENU, TRICK_MENU);
        c.bus.write8(THIS + THIS_PLAYER, (r.next_u32() % 4) as u8);
        put32(c, MAIN_MENU + MENU_RIDER, if riders { RIDER_A } else { 0 });
        put32(c, TRICK_MENU + MENU_RIDER, RIDER_B);
        c.bus.write8(RIDER_A + RIDER_SLOT, slot_a as u8);
        c.bus.write8(RIDER_B + RIDER_SLOT, slot_b as u8);
        // The objects and their vtable (slots 8, 9 and 20 are fakes).
        for k in 0..OBJECT_COUNT {
            let o = OBJECTS + 0x100 * k;
            for w in 0..0x40 {
                let v = r.next_u32();
                put32(c, o + 4 * w, v);
            }
            put32(c, o + OBJ_VTABLE, VTABLE);
            for w in 0..3 {
                let f = rf(r);
                put32(c, o + OBJ_POSITION + 4 * w, f);
            }
        }
        for (i, slot) in [SLOT_FLAG_A, SLOT_FLAG_B, SLOT_GET_SIZE]
            .into_iter()
            .enumerate()
        {
            let delta = pick(r, &[0, 4, 8, 0xffff_fff8]);
            c.bus.write16(VTABLE + 8 * slot, delta as u16);
            put32(c, VTABLE + 8 * slot + 4, fakes::FAKE + 0x10 * i as u32);
        }
        // The trick table: random entries around its base (the index of `UpdateCost` may be
        // negative).
        for w in 0..0x100 {
            let v = r.next_u32();
            put32(c, TABLE - 0x200 + 4 * w, v);
        }
        // The jump table, the zero vector and the `f12` constants.
        for (i, arm) in GAME_ARMS.into_iter().enumerate() {
            put32(c, SLOT_JUMP_TABLE + 4 * i as u32, arm);
        }
        for w in 0..3 {
            let f = rf(r);
            put32(c, ZERO_VECTOR + 4 * w, f);
        }
        for off in [GP_BUTTON_A, GP_BUTTON_B, GP_BUTTON_C] {
            let f = rf(r);
            put32(c, GAME_GP - off, f);
        }
        // The extents the (fake) size slots leave in the frame: random floats there.
        for w in 0..12 {
            let f = rf(r);
            put32(c, SP - REFRESH_FRAME + F_EXT_T0 + 4 * w, f);
        }
        c.g[A0][0] = sx(THIS);
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// Every slot (the jump-table arms, a slot outside the table: negative, 10 and above), no
    /// rider (slot 1), trick counts 0 to 9 with random shown / owned / current flags, lookups
    /// missing or found, colours zero or not (so the second tab has a colour, or the zero vector
    /// takes its extent). Not reachable: a jump table word that is no arm (the table is fixed
    /// data), a count above 9 (the old body reads its own uninitialised frame there).
    #[test]
    fn refresh_trick_list_boundary() {
        run(a_refresh_trick_list, 0x0018_3de0, SEEDS, &|c, r, seed| {
            let slot = pick(r, &[0, 1, 2, 3, 4, 5, 6, 9, 9, 4, 10, 12, 0xff, 0x80, 3, 1]);
            world(c, r, slot, 0, seed % 11 != 0);
            put32(c, COUNT, seed % 10);
            put32(c, NAMED_NULLABLE, 0);
        });
    }

    /// The category and trick slots (the trick negative too), a table of random entries, and
    /// each of the two texts present or missing.
    #[test]
    fn update_cost_boundary() {
        run(a_update_cost, 0x0018_4520, SEEDS, &|c, r, _| {
            let category = r.next_u32() % 16;
            let trick = (r.next_u32() % 81).wrapping_sub(40);
            world(c, r, category, trick, true);
            put32(c, COUNT, 3);
            put32(c, NAMED_NULLABLE, 1);
        });
    }

    // --- Unwinding callees: a second set of answers, by call number (child process). ------------

    /// The answers of the callees below: the calls of each so far, which widgets, shown and owned
    /// flags there are, the trick count and the current trick.
    const ANSWERS: u32 = DATA + 0x20_0000;
    const WIDGET_CALLS: u32 = ANSWERS;
    const SHOWN_CALLS: u32 = ANSWERS + 4;
    const OWNED_CALLS: u32 = ANSWERS + 8;
    const WIDGETS: u32 = ANSWERS + 0x10;
    const SHOWN_BITS: u32 = ANSWERS + 0x14;
    const OWNED_BITS: u32 = ANSWERS + 0x18;
    const TRICK_COUNT: u32 = ANSWERS + 0x1c;
    const CURRENT_TRICK: u32 = ANSWERS + 0x20;
    const WIDGET_OBJECTS: u32 = DATA + 0x8_0000;
    const WIDGET_VTABLE: u32 = DATA + 0x8_4000;
    const TRICKS: u32 = DATA + 0x8_5000;

    /// The logged call of a fake; whether it returned (or unwound).
    fn logged(c: &mut Cpu, target: u32) -> bool {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        c.pc == ra
    }

    /// Bit `n` of the word at `bits`, `n` the calls so far.
    fn next_bit(c: &mut Cpu, target: u32, calls: u32, bits: u32) {
        let n = c.bus.read32(calls);
        put32(c, calls, n + 1);
        if logged(c, target) {
            c.g[V0][0] = (c.bus.read32(bits) >> (n % 32) & 1) as u64;
        }
    }

    fakes::child_callees! {
        trick_callees:
        (0x0011_6938, s00, OVERRIDE_00116938, f_00116938),
        (0x0014_dc80, s01, OVERRIDE_0014DC80, f_0014dc80),
        (0x0014_dd58, s01, OVERRIDE_0014DD58, f_0014dd58),
        (0x0014_fea8, s01, OVERRIDE_0014FEA8, f_0014fea8 => |c| {
            if logged(c, GET_UBER_TRICK_SLOT_VALUE) {
                c.g[V0][0] = (c.bus.read32(CURRENT_TRICK) % 10) as u64;
            }
        }),
        (0x0014_ff90, s01, OVERRIDE_0014FF90, f_0014ff90 => |c| {
            let count_at = c.g[A3][0] as u32;
            if logged(c, GET_TRICK_TABLE_ENTRY) {
                let n = c.bus.read32(TRICK_COUNT);
                put32(c, count_at, n);
                c.g[V0][0] = TRICKS as u64;
            }
        }),
        (0x0014_ffb8, s01, OVERRIDE_0014FFB8, f_0014ffb8
            => |c| next_bit(c, TEST_UBER_TRICK_BIT_A, OWNED_CALLS, OWNED_BITS)),
        (0x0015_0048, s01, OVERRIDE_00150048, f_00150048
            => |c| next_bit(c, TEST_UBER_TRICK_BIT_B, SHOWN_CALLS, SHOWN_BITS)),
        (0x0031_7670, s10, OVERRIDE_00317670, f_00317670),
        (0x0039_7840, s13, OVERRIDE_00397840, f_00397840),
        (0x0039_8380, s13, OVERRIDE_00398380, f_00398380),
        // The first 18 lookups (labels and marks) may miss, the later ones find a widget.
        (0x0039_d860, s13, OVERRIDE_0039D860, f_0039d860 => |c| {
            let k = c.bus.read32(WIDGET_CALLS);
            put32(c, WIDGET_CALLS, k + 1);
            if logged(c, UI_SCREEN_FIND_OBJECT) {
                let missing = k < 18 && c.bus.read32(WIDGETS) >> k & 1 == 0;
                let widget = WIDGET_OBJECTS + 0x200 * (k % 24);
                c.g[V0][0] = if missing { 0 } else { widget as u64 };
            }
        }),
        (0x003a_0290, s13, OVERRIDE_003A0290, f_003a0290),
        (0x003a_0c50, s13, OVERRIDE_003A0C50, f_003a0c50),
        (0x003a_1030, s13, OVERRIDE_003A1030, f_003a1030),
        (0x0041_7828, s15, OVERRIDE_00417828, f_00417828),
        real: (0x0018_3d08, s02, f_00183d08)
    }

    /// With and without a rider, every slot, widgets missing or found, 0 to 9 tricks; any of the
    /// calls unwinds. First each slot with another arm than its own, then with the game's table.
    #[test]
    fn refresh_trick_list_unwinds() {
        fakes::in_child(module_path!(), "refresh_trick_list_unwinds", || {
            fakes::boundary_unwinding(a_refresh_trick_list, 240, &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x18_3de0, 100);
                trick_callees();
                c.pc = 0x0018_3de0;
                let (this, menu, rider) = (DATA + 0x8_6000, DATA + 0x8_6400, DATA + 0x8_6800);
                c.g[A0][0] = this as u64;
                fill(c, &mut r, this, 0x40);
                c.bus.write8(this + THIS_PLAYER, (seed % 4) as u8);
                put32(c, this + THIS_MAIN_MENU, menu);
                put32(c, menu + MENU_RIDER, if seed % 5 != 0 { rider } else { 0 });
                let slots: [u8; 13] = [0xff, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12];
                c.bus
                    .write8(rider + RIDER_SLOT, slots[(seed % 13) as usize]);
                const ARMS: [u32; 7] = [
                    ARM_C1, ARM_C3, ARM_C0, ARM_C0_C1, ARM_C3_C2, ARM_C2, ARM_NONE,
                ];
                let table = if seed < 120 {
                    std::array::from_fn(|slot| ARMS[slot % 7])
                } else {
                    GAME_ARMS
                };
                for (slot, arm) in table.into_iter().enumerate() {
                    put32(c, SLOT_JUMP_TABLE + 4 * slot as u32, arm);
                }
                for i in 0..24u32 {
                    let widget = WIDGET_OBJECTS + 0x200 * i;
                    fill(c, &mut r, widget, 0x80);
                    put32(c, widget + OBJ_VTABLE, WIDGET_VTABLE);
                }
                for (i, off) in [0x40u32, 0x48, 0xa0, 0xa8].into_iter().enumerate() {
                    c.bus.write16(WIDGET_VTABLE + off, 0);
                    put32(c, WIDGET_VTABLE + off + 4, fakes::FAKE + 0x10 * i as u32);
                }
                fill(c, &mut r, TRICKS, 0x40);
                let pick = |r: &mut Rng, s: u32| match s % 3 {
                    0 => u32::MAX,
                    1 => 0,
                    _ => r.next_u32(),
                };
                for calls in [WIDGET_CALLS, SHOWN_CALLS, OWNED_CALLS] {
                    put32(c, calls, 0);
                }
                for (bits, round) in [(WIDGETS, 2), (SHOWN_BITS, 3), (OWNED_BITS, 5)] {
                    let v = pick(&mut r, seed / round);
                    put32(c, bits, v);
                }
                put32(c, TRICK_COUNT, r.next_u32() % 10);
                put32(c, CURRENT_TRICK, r.next_u32());
            });
        });
    }
}
