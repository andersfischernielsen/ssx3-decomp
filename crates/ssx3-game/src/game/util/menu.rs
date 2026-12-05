//! `src/util/menu.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
pub(crate) use crate::game::sound::bankmonitor::p;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Same-shard direct callees used above.
pub(crate) mod callee {

    pub(crate) use crate::game::scripter::ssxscriptengine::callee::MENU_SYS_ITEM_DRAW_ROW_4 as MENU_SYS_ITEM_DRAW_ROW_5;
}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

pub(crate) mod addr {}

// ---------------------------------------------------------------- world

// ---------------------------------------------------------------------------
// Menu system.

// ---------------------------------------------------------------------------
// World.

// ---------------------------------------------------------------------------
// Script hooks.

// ---------------------------------------------------------------------------
// Table and vtable dispatchers.

// ---------------------------------------------------------------------------
// Menus.

// ---------------------------------------------------------------------------
// Script system.

// ---------------------------------------------------------------------------
// Menu item measurement.

// ---------------------------------------------------------------------------
// MenuSys*Item_Measure trampolines.
//
// Each is the same 7-instruction wrapper: `t0` receives the static row layout
// table, `a2` the item's value/count field at `+0x14`, `a3` zero, then
// `MenuSysItem_MeasureRow(row, item)` lays the row out; the item is returned.

// ---------------------------------------------------------------------------
// Menus (s09).

// ---------------------------------------------------------------------------
// Menu items.

// ---------------------------------------------------------------------------
// Menu system.

// ---------------------------------------------------------------------------
// Menu items.

/// The entry point and the loop head (where an event resumes) of
/// [`menu_sys_enum_item_draw`].
pub(crate) const ENUM_DRAW_ENTRY: u32 = 0x002c_cc38;

pub(crate) const ENUM_DRAW_HEAD: u32 = 0x002c_cc58;

/// `void MenuSysEnumItem_Draw(MenuSysEnumItem* self, void* a1)` (0x2ccc38):
/// walk the item's enum table and draw the row whose value matches, or the
/// item's own last row when there is no match.
///
/// The original is a `match pc` dispatcher: its loop head is a resume point
/// (an event delivered at the back edge returns and the trampoline re-enters
/// the function there).
pub fn menu_sys_enum_item_draw(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc = c.pc;
        loop {
            match pc {
                ENUM_DRAW_ENTRY => {
                    c.cycles += 7;
                    let frame = Frame::open(c, 0x10);
                    c.g[A2][0] = c.g[A0][0];
                    frame.save_ra(c, 0);
                    c.g[T1][0] = c.g[A1][0];
                    c.g[A3][0] = 0;
                    c.g[T2][0] = 0x0048_0000;
                    pc = 0x002c_cc94;
                }
                0x002c_cc54 => {
                    c.cycles += 1;
                    pc = ENUM_DRAW_HEAD;
                }
                ENUM_DRAW_HEAD => {
                    c.cycles += 7;
                    c.g[V0][0] = sx(r32(c, A3) << 3);
                    c.g[V1][0] = Addr(p(r32(c, A2), 0x20)).lw(c);
                    c.g[T0][0] = sx(r32(c, V0).wrapping_add(r32(c, A1)));
                    c.g[A0][0] = Addr(r32(c, V1)).lw(c);
                    c.g[V0][0] = Addr(p(r32(c, T0), 4)).lw(c);
                    let mismatch = c.g[A0][0] != c.g[V0][0];
                    c.g[A3][0] = sx(r32(c, A3).wrapping_add(1));
                    pc = if mismatch { 0x002c_cc94 } else { 0x002c_cc74 };
                }
                0x002c_cc74 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[A2][0];
                    c.g[T0][0] = Addr(r32(c, T0)).lw(c);
                    c.g[A2][0] = Addr(p(r32(c, A0), 0x14)).lw(c);
                    c.g[A1][0] = c.g[T1][0];
                    c.g[A3][0] = 0;
                    callee::MENU_SYS_ITEM_DRAW_ROW_5.call(c, 0x002c_cc8c)?;
                    c.g[RA][0] = Addr(r32(c, SP)).ld(c);
                    pc = 0x002c_ccbc;
                }
                0x002c_cc94 => {
                    c.cycles += 3;
                    c.g[V0][0] = Addr(p(r32(c, A2), 0x18)).lw(c);
                    if c.g[A3][0] != c.g[V0][0] {
                        c.g[A1][0] = Addr(p(r32(c, A2), 0x1c)).lw(c);
                        if crate::events::back_edge_unwinds(c, ENUM_DRAW_HEAD) {
                            return Ok(());
                        }
                        pc = ENUM_DRAW_HEAD;
                    } else {
                        pc = 0x002c_cca0;
                    }
                }
                0x002c_cca0 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.g[A2][0];
                    c.g[A1][0] = c.g[T1][0];
                    c.g[A2][0] = Addr(p(r32(c, A0), 0x14)).lw(c);
                    c.g[T0][0] = sx(r32(c, T2).wrapping_add(0x66b8));
                    c.g[A3][0] = 0;
                    callee::MENU_SYS_ITEM_DRAW_ROW_5.call(c, 0x002c_ccb8)?;
                    c.g[RA][0] = Addr(r32(c, SP)).ld(c);
                    pc = 0x002c_ccbc;
                }
                0x002c_ccbc => {
                    c.cycles += 2;
                    let ra = r32(c, RA);
                    c.g[SP][0] = sx(r32(c, SP).wrapping_add(0x10));
                    c.pc = ra;
                    return Ok(());
                }
                other => {
                    c.jump_out(other, ENUM_DRAW_ENTRY, 0x002c_ccc4);
                    return Ok(());
                }
            }
        }
    })
}

// ---------------------------------------------------------------------------
// Menu pages.

// ---------------------------------------------------------------------------
// Menu system: push a page item.

// ---------------------------------------------------------------------------
// Menu system: vector-label item draw.

// ---------------------------------------------------------------------------
// Menu system: vector-label item measure.

// ---------------------------------------------------------------------------
// Menu page navigation (previous).

/// A `gp_5`-relative global.
#[inline(always)]
pub(crate) fn gp_5(c: &Cpu, off: i32) -> u32 {
    crate::abi::r32(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// 0x002cb180 MenuSysPage_BeginDraw
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 0x002d0d48 MenuSysPoint2DItem_Measure
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// World_GetPeakNumber (0x2d1ba0).

// ---------------------------------------------------------------------------
// WScriptMan_TryRunKillScript (0x2d19e8)

/// The script manager pointer global (`D_004A3DD8`), at `gp + 0xce8`.
#[cfg(test)]
pub(crate) const WSCRIPT_MANAGER_GP: u32 = 0xce8;

/// `WScriptMan_HasKillScript` (0x30a598, cross-shard).
#[cfg(test)]
pub(crate) const WSCRIPT_HAS_KILL_SCRIPT: u32 = 0x0030_a598;

// ---------------------------------------------------------------------------
// 0x002d1bf0 World_AddFocusObject

/// `int MenuSysFloatItem_HandleInput(FloatItem* self)` (0x2cdd78): the
/// float-editing menu row. Runs the base item input (a non-zero result or a
/// disabled item returns at once), then reads the stick (`right - left`,
/// dead zone +-0.1) into a direction -1/0/+1. Holding the same direction
/// counts up `+0x2c` (a new direction resets it, direction kept at `+0x30`);
/// the step grows with the square of the hold count and is divided by 1/5/20/50
/// while the fine/slow modifiers are held. The value `*(+0x18)` (scaled by
/// `+0x24`, offset `+0x28`) is moved by `d * step * (max - min)`, clamped to
/// `[+0x1c, +0x20]` and stored back; then the menu's change callback (vtable
/// `+0x12c`, slot at `+0x20`/`+0x24`) runs with the item.
#[allow(
    unused_labels,
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut
)]

/// `int MenuSysTextEditItem_HandleInput(TextEditItem* self)` (0x2ce488): the
/// name-entry row. After the base input (non-zero result returns), edits the
/// 15 character buffer at `+0x18` with the cursor at `+0x28` from the menu
/// input code: 2/3 move the cursor (wrapping at 16), 4/5 step the character
/// under the cursor down/up until it is a letter, `_` or `!`, 9 inserts a `_`
/// at the cursor (shifting the tail right), 10 deletes at the cursor (shifting
/// left), 6 returns 3 (done), and any other code takes the typed key: code 8
/// is backspace, an accepted character is inserted at the cursor.
#[allow(
    unused_labels,
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut
)]

/// `void MenuSysTextEditItem_Draw(TextEditItem* self, Row* row)` (0x2ce910):
/// draws the name-entry row: builds the text (with a trailing `_` caret when
/// the item is the page's selected one and the cursor is at the end), draws
/// the row background through the menu's slot `+0x40/+0x44`, the label
/// (`+0x14`) and the text with a drop shadow (four offset copies and the
/// colour quad through the draw context at `gp-0x854`), then restores the
/// font colour.
#[allow(
    unused_labels,
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut
)]

/// `Vec4* MenuSysColorChannelItem_Measure(Vec4* out, Item* item)` (0x2ceee8):
/// formats the item's float value as text (`sprintf` of the value widened to
/// double), measures the label and the channel names with `Font_MeasureText`
/// (keeping the wider of each pair) and writes the row's size vector (the
/// widths plus a fixed padding) to `out`; returns `out` in `v0`.
#[allow(
    unused_labels,
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut
)]
// ---------------------------------------------------------------------------
// `MenuSysItem_GetLeftAxis` (0x002ca408) and `MenuSysItem_GetRightAxis`
// (0x002ca428): the item's menu system's axis value, from `item->sys +0x124`.

/// `void MenuSys_FormatFloat(char* buf, float v, ...)` (0x002cdfd8): formats a float item value with the fixed-point rounding table (0x40da10 helpers) and writes it through the string formatter.
#[allow(
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut,
    unused_labels
)]

/// `int MenuSysFloatRangeItem_HandleInput(item)` (0x002ce1f0): base input, the disabled check, then the range slider step, clamp and value callback.
#[allow(
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut,
    unused_labels
)]

/// `void MenuSysTextEditItem_Measure(out, row)` (0x002ce820): measure the row, then the text-edit padding and the row width helper.
#[allow(
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut,
    unused_labels
)]

/// `int MenuSysColorChannelItem_HandleInput(item)` (0x002ced78): base input, the disabled check, then the channel step, clamp and value callback.
#[allow(
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut,
    unused_labels
)]
// ---------------------------------------------------------------------------
// 0x002d0908 MenuSysPoint2DItem_HandleInput

/// `MenuSysItem_IsDisabled` (0x2ca3b0).
pub(crate) const OC1567_ITEM_IS_DISABLED: Callee = Callee {
    addr: 0x002c_a3b0,
    f: ee::s09::MenuSysItem_IsDisabled,
};

/// `MenuSysItem_GetInputCode` (0x2ca3e8): the menu's current input code.
pub(crate) const OC1567_ITEM_INPUT_CODE: Callee = Callee {
    addr: 0x002c_a3e8,
    f: ee::s09::MenuSysItem_GetInputCode,
};

/// `MenuSysItem_GetLeftAxis` (0x2ca408).
pub(crate) const OC1567_ITEM_LEFT_AXIS: Callee = Callee {
    addr: 0x002c_a408,
    f: ee::s09::MenuSysItem_GetLeftAxis,
};

/// `MenuSysItem_GetRightAxis` (0x2ca428).
pub(crate) const OC1567_ITEM_RIGHT_AXIS: Callee = Callee {
    addr: 0x002c_a428,
    f: ee::s09::MenuSysItem_GetRightAxis,
};

/// `MenuSysItem_GetUpAxis` (0x2ca448).
pub(crate) const OC1567_ITEM_UP_AXIS: Callee = Callee {
    addr: 0x002c_a448,
    f: ee::s09::MenuSysItem_GetUpAxis,
};

/// `MenuSysItem_GetDownAxis` (0x2ca468).
pub(crate) const OC1567_ITEM_DOWN_AXIS: Callee = Callee {
    addr: 0x002c_a468,
    f: ee::s09::MenuSysItem_GetDownAxis,
};

/// `MenuSysItem_HandleInput` (0x2ca2b0): the base item's handler.
pub(crate) const OC1567_ITEM_HANDLE_INPUT: Callee = Callee {
    addr: 0x002c_a2b0,
    f: ee::s09::MenuSysItem_HandleInput,
};

// Fields of the 2D point item (`cGraphMenuItem`), relative to `self`.

/// `int MenuSysPoint2DItem_HandleInput(Point2DItem* self)` (0x2d0908, the
/// reference's `cGraphMenuItem::input`): the input handler of the curve
/// editor item. A disabled item returns 0. Input code 6 toggles `editing`;
/// 7 and 8 end it. While editing, left (4) and right (5) move the selection,
/// and the up/down and left/right axes drag the selected point: `y += dy *
/// (maxY - minY) / 120`, `x += dx * (maxX - minX) / 120` (unless that
/// point's bit is set in `lockY` / `lockX`), clamped to the bounds, kept in
/// order against its neighbours (y by `order`, x at least `step` apart,
/// `step = (maxX - minX) / max(2 * count, 50)`). When not editing the base
/// item's handler decides the result. A change notifies the menu through its
/// vtable (`menu->vt[4](menu, self)`).
pub fn menu_sys_point2d_item_handle_input(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x30);
        frame.save(c, S2, 0x10);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0x20);
        c.g[S2][0] = 0;
        frame.save_ra(c, 0);
        frame.save_fpr(c, 21, 0x48);
        frame.save_fpr(c, 20, 0x40);
        OC1567_ITEM_IS_DISABLED.call(c, 0x002d_0930)?;
        let disabled = c.g[V0][0] != 0;
        c.g[V0][0] = c.g[S2][0];
        if !disabled {
            // S1: whether a point changed; S2: the result.
            c.cycles += 6;
            c.g[A0][0] = c.g[S0][0];
            c.g[S1][0] = 0;
            OC1567_ITEM_INPUT_CODE.call(c, 0x002d_0944)?;
            c.g[V1][0] = 6;
            let toggle = c.g[V0][0] == c.g[V1][0];
            c.g[V0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x40)).lw(c);
            if toggle {
                c.cycles += 3;
                c.g[V0][0] ^= 1;
                let editing = c.g[V0][0];
                Addr((c.g[S0][0] as u32).wrapping_add(0x40)).sw(c, editing);
                c.g[V0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x40)).lw(c);
            }
            'done: {
                'base: {
                    c.cycles += 2;
                    if c.g[V0][0] == 0 {
                        break 'base;
                    }
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    OC1567_ITEM_INPUT_CODE.call(c, 0x002d_096c)?;
                    c.g[V1][0] = 8;
                    if c.g[V0][0] == c.g[V1][0] {
                        // Code 8: stop editing.
                        Addr((c.g[S0][0] as u32).wrapping_add(0x40)).sw(c, 0);
                        break 'done;
                    }
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    OC1567_ITEM_INPUT_CODE.call(c, 0x002d_0980)?;
                    c.g[V1][0] = 7;
                    if c.g[V0][0] != c.g[V1][0] {
                        c.g[V0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x40)).lw(c);
                    } else {
                        // Code 7: stop editing.
                        c.cycles += 2;
                        Addr((c.g[S0][0] as u32).wrapping_add(0x40)).sw(c, 0);
                        break 'done;
                    }
                    c.cycles += 2;
                    if c.g[V0][0] == 0 {
                        break 'base;
                    }
                    oc1567_point2d_edit(c)?;
                    break 'done;
                }
                // Not editing: the base item decides.
                c.cycles += 3;
                c.g[A0][0] = c.g[S0][0];
                OC1567_ITEM_HANDLE_INPUT.call(c, 0x002d_0d00)?;
                c.g[S2][0] = c.g[V0][0];
            }
            // A changed point tells the menu: `menu->vt[4](menu, self)`.
            c.cycles += 2;
            let changed = c.g[S1][0] != 0;
            c.g[A1][0] = c.g[S0][0];
            if changed {
                c.cycles += 6;
                c.g[A2][0] = Addr(c.g[S0][0] as u32).lw(c);
                c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x12c)).lw(c);
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x20)).lh(c);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x24)).lw(c);
                let target = c.g[V1][0] as u32;
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, target, 0x002d_0d24)?;
            }
            c.cycles += 1;
            c.g[V0][0] = c.g[S2][0];
        }
        c.cycles += 8;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.restore_fpr(c, 21, 0x48);
        frame.restore_fpr(c, 20, 0x40);
        frame.close(c);
        Ok(())
    })
}

/// The address of a field of the item (`S0 + off`).
pub(crate) fn oc1567_p2d(c: &Cpu, off: u32) -> u32 {
    (c.g[S0][0] as u32).wrapping_add(off)
}

/// The editing part of [`menu_sys_point2d_item_handle_input`] (`editing` is
/// set and the code is not 7/8): selection moves, then the y drag, then the
/// x drag.
pub(crate) fn oc1567_point2d_edit(c: &mut Cpu) -> Flow {
    'after_move: {
        'moved_next: {
            'store_cur: {
                'not_left: {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    OC1567_ITEM_INPUT_CODE.call(c, 0x002d_09a4)?;
                    c.g[V1][0] = 4;
                    if c.g[V0][0] != c.g[V1][0] {
                        break 'not_left;
                    }
                    // Left: select the previous point.
                    c.cycles += 3;
                    let a = oc1567_p2d(c, 0x24);
                    c.g[V0][0] = Addr(a).lw(c);
                    let at_first = (c.g[V0][0] as i64) <= 0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
                    if at_first {
                        break 'moved_next;
                    }
                    c.cycles += 2;
                    c.g[S1][0] = 1;
                    break 'store_cur;
                }
                c.cycles += 5;
                c.g[A0][0] = c.g[S0][0];
                OC1567_ITEM_INPUT_CODE.call(c, 0x002d_09cc)?;
                c.g[V1][0] = 5;
                let not_right = c.g[V0][0] != c.g[V1][0];
                let a = oc1567_p2d(c, 0x18);
                c.g[V0][0] = Addr(a).lw(c);
                if not_right {
                    break 'after_move;
                }
                // Right: select the next point.
                c.cycles += 5;
                let a = oc1567_p2d(c, 0x24);
                c.g[V1][0] = Addr(a).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
                c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let at_last = c.g[V0][0] == 0;
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(1));
                if at_last {
                    break 'moved_next;
                }
                c.cycles += 1;
                c.g[S1][0] = 1;
            }
            c.cycles += 1;
            let new_cur = c.g[V0][0];
            let a = oc1567_p2d(c, 0x24);
            Addr(a).sw(c, new_cur);
        }
        c.cycles += 1;
        let a = oc1567_p2d(c, 0x18);
        c.g[V0][0] = Addr(a).lw(c);
    }

    // The y drag. f21 = step = (maxX - minX) / max(2 * count, 50).
    c.cycles += 22;
    c.g[V1][0] = 0x31;
    c.lwc1(2, oc1567_p2d(c, 0x2c));
    c.g[A1][0] = 0x32;
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
    c.lwc1(1, oc1567_p2d(c, 0x34));
    c.g[V1][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
    if c.g[V1][0] != 0 {
        c.g[A1][0] = c.g[V0][0];
    }
    c.sub_s(1, 1, 2);
    c.mtc1(A1, 0);
    c.cvt_s_w(0, 0);
    c.div_s(21, 1, 0);
    c.g[A0][0] = c.g[S0][0];
    OC1567_ITEM_UP_AXIS.call(c, 0x002d_0a2c)?;
    c.mov_s(20, 0);
    c.g[A0][0] = c.g[S0][0];
    OC1567_ITEM_DOWN_AXIS.call(c, 0x002d_0a38)?;
    c.sub_s(20, 20, 0);
    c.mtc1(0, 0);
    c.c_eq_s(20, 0);
    let dy_zero = c.fcc();
    c.g[V0][0] = 1;
    'x_drag: {
        'y_done: {
            if dy_zero {
                break 'y_done;
            }
            c.cycles += 6;
            let a = oc1567_p2d(c, 0x24);
            c.g[A0][0] = Addr(a).lw(c);
            let a = oc1567_p2d(c, 0x20);
            c.g[V1][0] = Addr(a).lw(c);
            c.g[V0][0] = sx((c.g[V0][0] as u32) << ((c.g[A0][0] as u32) & 31));
            c.g[V1][0] &= c.g[V0][0];
            let locked = c.g[V1][0] != 0;
            c.g[V0][0] = sx((c.g[A0][0] as u32) << 3);
            if locked {
                break 'y_done;
            }
            // y += dy * (maxY - minY) * (1 / 120), clamped to the bounds.
            c.cycles += 21;
            c.lwc1(1, oc1567_p2d(c, 0x30));
            c.lwc1(0, oc1567_p2d(c, 0x38));
            let a = oc1567_p2d(c, 0x28);
            c.g[V1][0] = Addr(a).lw(c);
            c.sub_s(0, 0, 1);
            c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x3fa0));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(4));
            c.mul_s(0, 20, 0);
            c.mul_s(0, 0, 2);
            c.add_s(1, 1, 0);
            c.swc1(1, (c.g[V0][0] as u32).wrapping_add(4));
            let a = oc1567_p2d(c, 0x24);
            c.g[V0][0] = Addr(a).lw(c);
            let a = oc1567_p2d(c, 0x28);
            c.g[V1][0] = Addr(a).lw(c);
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
            c.lwc1(1, oc1567_p2d(c, 0x38));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(4));
            c.c_lt_s(1, 0);
            let within_max = !c.fcc();
            c.g[S1][0] = 1;
            if !within_max {
                c.cycles += 1;
                c.swc1(1, (c.g[V0][0] as u32).wrapping_add(4));
            }
            c.cycles += 10;
            let a = oc1567_p2d(c, 0x24);
            c.g[V0][0] = Addr(a).lw(c);
            let a = oc1567_p2d(c, 0x28);
            c.g[V1][0] = Addr(a).lw(c);
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
            c.lwc1(1, oc1567_p2d(c, 0x30));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(4));
            c.c_lt_s(0, 1);
            if c.fcc() {
                c.swc1(1, (c.g[V0][0] as u32).wrapping_add(4));
            }
            // Keep y in order against the next point (`order`).
            c.cycles += 6;
            let a = oc1567_p2d(c, 0x18);
            c.g[V0][0] = Addr(a).lw(c);
            let a = oc1567_p2d(c, 0x24);
            c.g[V1][0] = Addr(a).lw(c);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
            'order_next_done: {
                if c.g[V0][0] == 0 {
                    let a = oc1567_p2d(c, 0x24);
                    c.g[A1][0] = Addr(a).lw(c);
                    break 'order_next_done;
                }
                'next_fixed: {
                    'not_ascending: {
                        c.cycles += 3;
                        let a = oc1567_p2d(c, 0x3c);
                        c.g[A0][0] = Addr(a).lw(c);
                        let order_le0 = (c.g[A0][0] as i64) <= 0;
                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 3);
                        if order_le0 {
                            break 'not_ascending;
                        }
                        c.cycles += 8;
                        let a = oc1567_p2d(c, 0x28);
                        c.g[V0][0] = Addr(a).lw(c);
                        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0xc));
                        c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(4));
                        c.c_lt_s(1, 0);
                        if c.fcc() {
                            c.swc1(1, (c.g[V0][0] as u32).wrapping_add(4));
                            break 'next_fixed;
                        }
                    }
                    c.cycles += 2;
                    if (c.g[A0][0] as i64) >= 0 {
                        let a = oc1567_p2d(c, 0x24);
                        c.g[A1][0] = Addr(a).lw(c);
                        break 'order_next_done;
                    }
                    c.cycles += 10;
                    let a = oc1567_p2d(c, 0x24);
                    c.g[V0][0] = Addr(a).lw(c);
                    let a = oc1567_p2d(c, 0x28);
                    c.g[V1][0] = Addr(a).lw(c);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0xc));
                    c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(4));
                    c.c_lt_s(0, 1);
                    if !c.fcc() {
                        let a = oc1567_p2d(c, 0x24);
                        c.g[A1][0] = Addr(a).lw(c);
                        break 'order_next_done;
                    }
                    c.cycles += 1;
                    c.swc1(1, (c.g[V0][0] as u32).wrapping_add(4));
                }
                c.cycles += 1;
                let a = oc1567_p2d(c, 0x24);
                c.g[A1][0] = Addr(a).lw(c);
            }
            // ... and against the previous point.
            c.cycles += 2;
            if (c.g[A1][0] as i64) <= 0 {
                break 'y_done;
            }
            'not_ascending_prev: {
                c.cycles += 3;
                let a = oc1567_p2d(c, 0x3c);
                c.g[A0][0] = Addr(a).lw(c);
                let order_le0 = (c.g[A0][0] as i64) <= 0;
                c.g[V1][0] = sx((c.g[A1][0] as u32) << 3);
                if order_le0 {
                    break 'not_ascending_prev;
                }
                c.cycles += 8;
                let a = oc1567_p2d(c, 0x28);
                c.g[V0][0] = Addr(a).lw(c);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.lwc1(1, (c.g[V1][0] as u32).wrapping_sub(4));
                c.lwc1(0, (c.g[V1][0] as u32).wrapping_add(4));
                c.c_lt_s(0, 1);
                if c.fcc() {
                    c.swc1(1, (c.g[V1][0] as u32).wrapping_add(4));
                    break 'y_done;
                }
            }
            c.cycles += 2;
            let order_ge0 = (c.g[A0][0] as i64) >= 0;
            c.g[V1][0] = sx((c.g[A1][0] as u32) << 3);
            if order_ge0 {
                break 'y_done;
            }
            c.cycles += 8;
            let a = oc1567_p2d(c, 0x28);
            c.g[V0][0] = Addr(a).lw(c);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.lwc1(1, (c.g[V1][0] as u32).wrapping_sub(4));
            c.lwc1(0, (c.g[V1][0] as u32).wrapping_add(4));
            c.c_lt_s(1, 0);
            if c.fcc() {
                c.swc1(1, (c.g[V1][0] as u32).wrapping_add(4));
            }
        }
        // The x drag: x += dx * (maxX - minX) * (1 / 120), clamped, and at
        // least `step` away from its neighbours.
        c.cycles += 11;
        c.g[A0][0] = c.g[S0][0];
        OC1567_ITEM_RIGHT_AXIS.call(c, 0x002d_0bc8)?;
        c.mov_s(20, 0);
        c.g[A0][0] = c.g[S0][0];
        OC1567_ITEM_LEFT_AXIS.call(c, 0x002d_0bd4)?;
        c.sub_s(20, 20, 0);
        c.mtc1(0, 0);
        c.c_eq_s(20, 0);
        let dx_zero = c.fcc();
        c.g[V0][0] = 1;
        if dx_zero {
            break 'x_drag;
        }
        c.cycles += 6;
        let a = oc1567_p2d(c, 0x24);
        c.g[A0][0] = Addr(a).lw(c);
        let a = oc1567_p2d(c, 0x1c);
        c.g[V1][0] = Addr(a).lw(c);
        c.g[V0][0] = sx((c.g[V0][0] as u32) << ((c.g[A0][0] as u32) & 31));
        c.g[V1][0] &= c.g[V0][0];
        let locked = c.g[V1][0] != 0;
        c.g[V0][0] = sx((c.g[A0][0] as u32) << 3);
        if locked {
            break 'x_drag;
        }
        c.cycles += 21;
        c.lwc1(1, oc1567_p2d(c, 0x2c));
        c.lwc1(0, oc1567_p2d(c, 0x34));
        let a = oc1567_p2d(c, 0x28);
        c.g[V1][0] = Addr(a).lw(c);
        c.sub_s(0, 0, 1);
        c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x3f9c));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.lwc1(1, c.g[V0][0] as u32);
        c.mul_s(0, 20, 0);
        c.mul_s(0, 0, 2);
        c.add_s(1, 1, 0);
        c.swc1(1, c.g[V0][0] as u32);
        let a = oc1567_p2d(c, 0x24);
        c.g[V0][0] = Addr(a).lw(c);
        let a = oc1567_p2d(c, 0x28);
        c.g[V1][0] = Addr(a).lw(c);
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
        c.lwc1(1, oc1567_p2d(c, 0x34));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.lwc1(0, c.g[V0][0] as u32);
        c.c_lt_s(1, 0);
        let within_max = !c.fcc();
        c.g[S1][0] = 1;
        if !within_max {
            c.cycles += 1;
            c.swc1(1, c.g[V0][0] as u32);
        }
        c.cycles += 10;
        let a = oc1567_p2d(c, 0x24);
        c.g[V0][0] = Addr(a).lw(c);
        let a = oc1567_p2d(c, 0x28);
        c.g[V1][0] = Addr(a).lw(c);
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
        c.lwc1(1, oc1567_p2d(c, 0x2c));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.lwc1(0, c.g[V0][0] as u32);
        c.c_lt_s(0, 1);
        if c.fcc() {
            c.swc1(1, c.g[V0][0] as u32);
        }
        // Against the next point: x <= next.x - step.
        c.cycles += 6;
        let a = oc1567_p2d(c, 0x18);
        c.g[V0][0] = Addr(a).lw(c);
        let a = oc1567_p2d(c, 0x24);
        c.g[A0][0] = Addr(a).lw(c);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
        c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V0][0] as i64)) as u64;
        let at_last = c.g[V0][0] == 0;
        c.g[V0][0] = sx((c.g[A0][0] as u32) << 3);
        if !at_last {
            c.cycles += 9;
            let a = oc1567_p2d(c, 0x28);
            c.g[V1][0] = Addr(a).lw(c);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(8));
            c.lwc1(1, c.g[V0][0] as u32);
            c.sub_s(0, 0, 21);
            c.c_lt_s(0, 1);
            if c.fcc() {
                c.swc1(0, c.g[V0][0] as u32);
            }
        }
        // Against the previous point: x >= prev.x + step.
        c.cycles += 3;
        let a = oc1567_p2d(c, 0x24);
        c.g[V0][0] = Addr(a).lw(c);
        let at_first = (c.g[V0][0] as i64) <= 0;
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
        if at_first {
            break 'x_drag;
        }
        c.cycles += 9;
        let a = oc1567_p2d(c, 0x28);
        c.g[V1][0] = Addr(a).lw(c);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.lwc1(0, (c.g[V0][0] as u32).wrapping_sub(8));
        c.lwc1(1, c.g[V0][0] as u32);
        c.add_s(0, 0, 21);
        c.c_lt_s(1, 0);
        if c.fcc() {
            c.swc1(0, c.g[V0][0] as u32);
        } else {
            c.cycles += 2;
        }
    }
    Ok(())
}

/// `void* cErrorMenu_cErrorMenu(page, name, ...)` (0x2d1740): the error-menu
/// constructor. Builds the page (`MenuSysPage_ctor(page)`), the title label at
/// +0x130 (`MenuSysLabelItem_ctor`, vtable 0x4867b0 stored at +0x12c), a spacer
/// of 10, the back item at +0x164, and inserts the three items into the page.
/// Returns `page`.
pub fn menu_sys_message_page_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 43;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0x30);
        frame.save(c, S2, 0x20);
        frame.save(c, S3, 0x10);
        c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x130));
        frame.save_ra(c, 0);
        c.g[S3][0] = sx((c.g[S0][0] as u32).wrapping_add(0x14c));
        Callee {
            addr: 0x002c_aa58,
            f: ee::s09::MenuSysPage_ctor,
        }
        .call(c, 0x002d_1768)?;
        c.g[S2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x164));
        c.g[V0][0] = 0x480000;
        c.g[A0][0] = c.g[S1][0];
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x67b0));
        c.g[A1][0] = 0u64;
        c.sw((c.g[S0][0] as u32).wrapping_add(0x12c), c.g[V0][0]);
        Callee {
            addr: 0x002c_d2a0,
            f: ee::s09::MenuSysLabelItem_ctor,
        }
        .call(c, 0x002d_1784)?;
        c.g[A0][0] = c.g[S3][0];
        c.g[A1][0] = 0xa;
        Callee {
            addr: 0x002c_d350,
            f: ee::s09::MenuSysSpacerItem_ctor,
        }
        .call(c, 0x002d_1790)?;
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = 0u64;
        Callee {
            addr: 0x002c_cdf0,
            f: ee::s09::MenuSysBackItem_ctor,
        }
        .call(c, 0x002d_179c)?;
        c.g[A1][0] = c.g[S1][0];
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = u64::MAX;
        Callee {
            addr: 0x002c_bcc8,
            f: ee::s09::MenuSysPage_InsertItem,
        }
        .call(c, 0x002d_17ac)?;
        c.g[A1][0] = c.g[S3][0];
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = u64::MAX;
        Callee {
            addr: 0x002c_bcc8,
            f: ee::s09::MenuSysPage_InsertItem,
        }
        .call(c, 0x002d_17bc)?;
        c.g[A1][0] = c.g[S2][0];
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = u64::MAX;
        Callee {
            addr: 0x002c_bcc8,
            f: ee::s09::MenuSysPage_InsertItem,
        }
        .call(c, 0x002d_17cc)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore(c, S1, 0x30);
        frame.restore(c, S0, 0x40);
        frame.restore(c, S2, 0x20);
        frame.restore(c, S3, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;

    use crate::difftest::fakes;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    pub(crate) use crate::game::be::beprepoststate::tests::w;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::base as base_6;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::globals_4 as globals_5;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------
    // Table and vtable dispatchers.

    // ------------------------------------------------------- script

    // ---------------------------------------------------------- menu/stats

    // -----------------------------------------------------------------------
    // MenuSys*Item_Measure trampolines.

    // ------------------------------------------------------------------
    // Menus.

    // ------------------------------------------------------- menu items

    // ------------------------------------------------------------- menus

    // -----------------------------------------------------------------------
    // Menu system.

    driven!(enum_draw_generated, ee::s09::f_002ccc38__generated);

    driven!(enum_draw_hand, menu_sys_enum_item_draw);

    #[test]
    fn menu_sys_enum_item_draw_matches() {
        check_events(enum_draw_generated, enum_draw_hand, 90, &|c, seed| {
            let mut r = base_6(c, seed, 0x2c_cc38);
            globals_5(c);
            // The page the row belongs to, and the item's own row.
            w(c, DATA, DATA + 0x6000);
            w(c, DATA + 0x14, 7);
            // Enum table: {name, value} pairs.
            let count = 1 + (seed % 3);
            w(c, DATA + 0x18, count);
            w(c, DATA + 0x1c, DATA + 0x2000);
            for i in 0..3u32 {
                w(c, DATA + 0x2000 + 8 * i, DATA + 0x7000);
                w(c, DATA + 0x2000 + 8 * i + 4, 0x100 + i);
            }
            // The selected value: matching one entry on most seeds.
            w(c, DATA + 0x20, DATA + 0x2100);
            w(
                c,
                DATA + 0x2100,
                if seed % 4 == 0 {
                    0x999
                } else {
                    0x100 + seed % 3
                },
            );
            c.g[A0][0] = sx(DATA);
            c.g[A1][0] = sx(DATA + 0x3000);
            schedule(c, &mut r, seed, ENUM_DRAW_ENTRY)
        });
    }

    // ----------------------------------------------------------- menu pages

    // ----------------------------------------------------------------- menus

    // ---------------------------------------------------------- label measure

    pub(crate) fn wf_2(c: &mut Cpu, a: u32, bits: u32) {
        c.bus.write32(a, bits);
    }

    // -- 0x002cb180 MenuSysPage_BeginDraw --------------------------------

    // -- 0x002d0d48 MenuSysPoint2DItem_Measure --------------------------

    use crate::difftest::elf_image;

    use std::ptr::addr_of_mut;

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Fill `size` bytes at `start` with zero / small / random words, or, when
    /// `chase` is set, with pointers (16-byte aligned) into `ptr_lo..ptr_lo + 0x200`.
    #[allow(dead_code)]
    pub(crate) fn leaf_fill(
        c: &mut Cpu,
        r: &mut Rng,
        start: u32,
        size: u32,
        chase: bool,
        ptr_lo: u32,
    ) {
        for i in 0..size / 4 {
            let w = if chase {
                ptr_lo + 16 * (r.next_u32() % 32)
            } else {
                match r.next_u32() % 4 {
                    0 => 0,
                    1 => r.next_u32() % 16,
                    _ => r.next_u32(),
                }
            };
            c.bus.write32(start + 4 * i, w);
        }
    }

    // ------------------------------------------- MenuSysFloatItem_HandleInput

    // ---------------------------------------- MenuSysTextEditItem_HandleInput

    // ---------------------------------------------- MenuSysTextEditItem_Draw

    // ------------------------------------- MenuSysColorChannelItem_Measure

    /// Gate word of this module's callee fakes (a unique cell of the machine's
    /// RAM): the fakes answer only when a fixture sets it.
    pub(crate) const OC1564_GATE: u32 = DATA + 0x20_0000;

    pub(crate) const OC1564_MAGIC: u32 = 0x1564_f001;

    /// A gated fake for the real callee at `$addr`: with the gate off it runs
    /// whatever the slot held before (`fakes::fall_back`), with the gate on it
    /// logs the call and returns (or unwinds) like `fakes::fake_call`.
    macro_rules! oc1564_fake {
        ($name:ident, $gen:path, $addr:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC1564_GATE) != OC1564_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                }
                fakes::fake_call(c, $addr);
            }
        };
    }

    oc1564_fake!(
        oc1564_fake_draw_row,
        ee::s09::f_002ca988__generated,
        0x002c_a988
    );

    oc1564_fake!(
        oc1564_fake_group_input,
        ee::s09::f_002cfa08__generated,
        0x002c_fa08
    );

    oc1564_fake!(
        oc1564_fake_mem_copy,
        ee::s14::f_003e6574__generated,
        0x003e_6574
    );

    oc1564_fake!(
        oc1564_fake_14dc80,
        ee::s01::f_0014dc80__generated,
        0x0014_dc80
    );

    oc1564_fake!(
        oc1564_fake_14dd58,
        ee::s01::f_0014dd58__generated,
        0x0014_dd58
    );

    oc1564_fake!(
        oc1564_fake_144ce0,
        ee::s01::f_00144ce0__generated,
        0x0014_4ce0
    );

    oc1564_fake!(
        oc1564_fake_22cea8,
        ee::s05::f_0022cea8__generated,
        0x0022_cea8
    );

    oc1564_fake!(
        oc1564_fake_22d088,
        ee::s05::f_0022d088__generated,
        0x0022_d088
    );

    oc1564_fake!(
        oc1564_fake_231250,
        ee::s06::f_00231250__generated,
        0x0023_1250
    );

    oc1564_fake!(
        oc1564_fake_28b180,
        ee::s07::f_0028b180__generated,
        0x0028_b180
    );

    oc1564_fake!(
        oc1564_fake_2a49e8,
        ee::s08::f_002a49e8__generated,
        0x002a_49e8
    );

    oc1564_fake!(
        oc1564_fake_40fc90,
        ee::s15::f_0040fc90__generated,
        0x0040_fc90
    );

    oc1564_fake!(
        oc1564_fake_31adb0,
        ee::s10::f_0031adb0__generated,
        0x0031_adb0
    );

    oc1564_fake!(
        oc1564_fake_317d70,
        ee::s10::f_00317d70__generated,
        0x0031_7d70
    );

    oc1564_fake!(
        oc1564_fake_317458,
        ee::s10::f_00317458__generated,
        0x0031_7458
    );

    oc1564_fake!(
        oc1564_fake_316d60,
        ee::s10::f_00316d60__generated,
        0x0031_6d60
    );

    /// Hook every fake of this module into its callee's slot (once per process).
    pub(crate) fn oc1564_install() {
        macro_rules! hook {
            ($slot:path, $fake:ident) => {
                fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));
            };
        }
        hook!(ee::s09::OVERRIDE_002CA988, oc1564_fake_draw_row);
        hook!(ee::s09::OVERRIDE_002CFA08, oc1564_fake_group_input);
        hook!(ee::s14::OVERRIDE_003E6574, oc1564_fake_mem_copy);
        hook!(ee::s01::OVERRIDE_0014DC80, oc1564_fake_14dc80);
        hook!(ee::s01::OVERRIDE_0014DD58, oc1564_fake_14dd58);
        hook!(ee::s01::OVERRIDE_00144CE0, oc1564_fake_144ce0);
        hook!(ee::s05::OVERRIDE_0022CEA8, oc1564_fake_22cea8);
        hook!(ee::s05::OVERRIDE_0022D088, oc1564_fake_22d088);
        hook!(ee::s06::OVERRIDE_00231250, oc1564_fake_231250);
        hook!(ee::s07::OVERRIDE_0028B180, oc1564_fake_28b180);
        hook!(ee::s08::OVERRIDE_002A49E8, oc1564_fake_2a49e8);
        hook!(ee::s15::OVERRIDE_0040FC90, oc1564_fake_40fc90);
        hook!(ee::s10::OVERRIDE_0031ADB0, oc1564_fake_31adb0);
        hook!(ee::s10::OVERRIDE_00317D70, oc1564_fake_317d70);
        hook!(ee::s10::OVERRIDE_00317458, oc1564_fake_317458);
        hook!(ee::s10::OVERRIDE_00316D60, oc1564_fake_316d60);
    }

    /// `fakes::machine` with this module's fake gate switched on, and (when
    /// `image`) the game image loaded for tables the function reads.
    pub(crate) fn oc1564_machine(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        calls: u32,
        image: bool,
    ) -> Rng {
        let r = fakes::machine(c, seed, salt, calls);
        if image {
            elf_image(c);
        }
        c.bus.write32(OC1564_GATE, OC1564_MAGIC);
        r
    }

    // -- MenuSysPoint2DItem_HandleInput -------------------------------------
}
