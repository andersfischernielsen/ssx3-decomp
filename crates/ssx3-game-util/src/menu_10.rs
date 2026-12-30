//! `src/util/menu.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-util-menu-10`): the item destructors (thunks that forward to `MenuSysItem_dtor` or
//! `MenuSysPage_dtor`, and the composite ones of the group and colour items that destroy their
//! members first), the no-op `ResetValue` and the text edit item's `SetText`.
//!
//! The callees (the base destructors, `strncat`) are register-level and stay `gcall`s by address
//! so the call logs match the old bodies'. The thunks hand all four argument registers to the
//! callee (the old bodies leave `a0`..`a3` untouched); the composite destructors call each member
//! with `(this + off, 2)` and the item itself with the original `(this, flags)`.
//!
//! Not reproduced on purpose: cycle charges, the 0x10 / 0x30 stack frames and the saved registers.

use crate::abi::ret;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

/// `MenuSysItem_dtor(this, flags)`.
const ITEM_DTOR: u32 = 0x002c_a280;
/// `MenuSysPage_dtor(this, flags)`.
const PAGE_DTOR: u32 = 0x002c_aa80;
/// `strncat(dst, src, n)`.
const STRNCAT: u32 = 0x0041_6958;

/// The text edit item's buffer (`+0x18`) and its capacity of appended characters.
const TE_TEXT: u32 = 0x18;
const TE_TEXT_MAX: u32 = 15;
/// The flags the member destructors get (destroy, do not free).
const MEMBER_FLAGS: u32 = 2;
/// The page member of the group, colour and vector items.
const GI_PAGE: u32 = 0x18;
/// The colour item's members: the swatch and four channel items.
const CI_MEMBERS: [u32; 5] = [0x640, 0x61c, 0x5f8, 0x5d4, 0x5b0];

fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// `MenuSysItem_ResetValue` (0x2d39f8): does nothing (the register-level body only returns).
pub fn menu_sys_item_reset_value_002d39f8() {}

/// A forwarding thunk: all four argument registers go on unchanged; the callee's `v0` is the
/// result.
fn forward(c: &mut Cpu, target: u32, a: [u32; 4]) -> R<u32> {
    gcall(c, target, a)
}

macro_rules! item_dtor_thunks {
    ($(($name:ident, $doc:literal, $target:ident)),* $(,)?) => {
        $(
            #[doc = $doc]
            pub fn $name(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
                forward(c, $target, a)
            }
        )*
    };
}

item_dtor_thunks!(
    (
        menu_sys_bool_item_dtor,
        "`MenuSysBoolItem_dtor` (0x2d3a68): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_enum_item_dtor,
        "`MenuSysEnumItem_dtor` (0x2d3a98): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_submenu_item_dtor,
        "`MenuSysSubmenuItem_dtor` (0x2d3ae0): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_back_item_dtor,
        "`MenuSysBackItem_dtor` (0x2d3b10): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_action_item_dtor,
        "`MenuSysActionItem_dtor` (0x2d3b38): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_callback_item_dtor,
        "`MenuSysCallbackItem_dtor` (0x2d3b80): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_label_item_dtor,
        "`MenuSysLabelItem_dtor` (0x2d3bb0): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_spacer_item_dtor,
        "`MenuSysSpacerItem_dtor` (0x2d3be0): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_int8_item_dtor,
        "`MenuSysInt8Item_dtor` (0x2d3c00): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_int_item_dtor,
        "`MenuSysIntItem_dtor` (0x2d3c30): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_float_item_dtor,
        "`MenuSysFloatItem_dtor` (0x2d3c60): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_float_range_item_dtor,
        "`MenuSysFloatRangeItem_dtor` (0x2d3ce0): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_text_edit_item_dtor,
        "`MenuSysTextEditItem_dtor` (0x2d3d20): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_color_channel_item_dtor,
        "`MenuSysColorChannelItem_dtor` (0x2d3d70): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
    (
        menu_sys_group_item_page_dtor,
        "`MenuSysGroupItem_PageDtor` (0x2d3d90): `MenuSysPage_dtor`.",
        PAGE_DTOR
    ),
    (
        menu_sys_color_swatch_item_dtor,
        "`MenuSysColorSwatchItem_dtor` (0x2d3df8): `MenuSysItem_dtor`.",
        ITEM_DTOR
    ),
);

/// `MenuSysTextEditItem_SetText(item, text)` (0x2d3d48): clear the first byte of the buffer at
/// `+0x18`, then `strncat(buffer, text, 15)`; what `strncat` answers.
pub fn menu_sys_text_edit_item_set_text(c: &mut Cpu, item: u32, text: u32) -> R<u32> {
    let buffer = at(item, TE_TEXT);
    c.sb(buffer, 0);
    gcall(c, STRNCAT, [buffer, text, TE_TEXT_MAX])
}

/// The composite destructors: each member `(this + off, 2)` in order (`page` flags the page
/// destructor, else the item one), then the item itself with `(this, flags)`.
fn composite(c: &mut Cpu, this: u32, flags: u32, members: &[(u32, u32)]) -> R<u32> {
    for &(off, dtor) in members {
        gcall(c, dtor, [at(this, off), MEMBER_FLAGS])?;
    }
    crate::menu::call_item_dtor(c, this, flags)
}

/// `MenuSysGroupItem_dtor` (0x2d3db0): the page member at `+0x18`, then the item.
pub fn menu_sys_group_item_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    composite(c, this, flags, &[(GI_PAGE, PAGE_DTOR)])
}

/// `MenuSysColorItem_dtor` (0x2d3e20): the swatch and the four channel items at `+0x640..+0x5b0`,
/// the page member at `+0x18`, then the item.
pub fn menu_sys_color_item_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    let mut members = [(0, 0); 6];
    for (m, off) in members.iter_mut().zip(CI_MEMBERS) {
        *m = (off, ITEM_DTOR);
    }
    members[5] = (GI_PAGE, PAGE_DTOR);
    composite(c, this, flags, &members)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_reset_value(c: &mut Cpu) {
    menu_sys_item_reset_value_002d39f8();
    ret(c);
}

fn a_bool_dtor(c: &mut Cpu) {
    adapt(c, e_bool_dtor)
}

fn e_bool_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_bool_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_enum_dtor(c: &mut Cpu) {
    adapt(c, e_enum_dtor)
}

fn e_enum_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_enum_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_submenu_dtor(c: &mut Cpu) {
    adapt(c, e_submenu_dtor)
}

fn e_submenu_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_submenu_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_back_dtor(c: &mut Cpu) {
    adapt(c, e_back_dtor)
}

fn e_back_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_back_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_action_dtor(c: &mut Cpu) {
    adapt(c, e_action_dtor)
}

fn e_action_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_action_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_callback_dtor(c: &mut Cpu) {
    adapt(c, e_callback_dtor)
}

fn e_callback_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_callback_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_label_dtor(c: &mut Cpu) {
    adapt(c, e_label_dtor)
}

fn e_label_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_label_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_spacer_dtor(c: &mut Cpu) {
    adapt(c, e_spacer_dtor)
}

fn e_spacer_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_spacer_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_int8_dtor(c: &mut Cpu) {
    adapt(c, e_int8_dtor)
}

fn e_int8_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_int8_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_int_dtor(c: &mut Cpu) {
    adapt(c, e_int_dtor)
}

fn e_int_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_int_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_float_dtor(c: &mut Cpu) {
    adapt(c, e_float_dtor)
}

fn e_float_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_float_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_float_range_dtor(c: &mut Cpu) {
    adapt(c, e_float_range_dtor)
}

fn e_float_range_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_float_range_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_text_edit_dtor(c: &mut Cpu) {
    adapt(c, e_text_edit_dtor)
}

fn e_text_edit_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_text_edit_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_color_channel_dtor(c: &mut Cpu) {
    adapt(c, e_color_channel_dtor)
}

fn e_color_channel_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_color_channel_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_group_page_dtor(c: &mut Cpu) {
    adapt(c, e_group_page_dtor)
}

fn e_group_page_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_page_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_color_swatch_dtor(c: &mut Cpu) {
    adapt(c, e_color_swatch_dtor)
}

fn e_color_swatch_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_color_swatch_item_dtor(
        c,
        [a.w(0), a.w(1), a.w(2), a.w(3)],
    )?))
}

fn a_text_edit_set_text(c: &mut Cpu) {
    adapt(c, e_text_edit_set_text)
}

fn e_text_edit_set_text(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_text_edit_item_set_text(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_group_item_dtor(c: &mut Cpu) {
    adapt(c, e_group_item_dtor)
}

fn e_group_item_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_group_item_dtor(c, a.w(0), a.w(1))?))
}

fn a_color_item_dtor(c: &mut Cpu) {
    adapt(c, e_color_item_dtor)
}

fn e_color_item_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_sys_color_item_dtor(c, a.w(0), a.w(1))?))
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002d_39f8, a_reset_value, "MenuSysItem_ResetValue"),
    (0x002d_3a68, a_bool_dtor, "MenuSysBoolItem_dtor"),
    (0x002d_3a98, a_enum_dtor, "MenuSysEnumItem_dtor"),
    (0x002d_3ae0, a_submenu_dtor, "MenuSysSubmenuItem_dtor"),
    (0x002d_3b10, a_back_dtor, "MenuSysBackItem_dtor"),
    (0x002d_3b38, a_action_dtor, "MenuSysActionItem_dtor"),
    (0x002d_3b80, a_callback_dtor, "MenuSysCallbackItem_dtor"),
    (0x002d_3bb0, a_label_dtor, "MenuSysLabelItem_dtor"),
    (0x002d_3be0, a_spacer_dtor, "MenuSysSpacerItem_dtor"),
    (0x002d_3c00, a_int8_dtor, "MenuSysInt8Item_dtor"),
    (0x002d_3c30, a_int_dtor, "MenuSysIntItem_dtor"),
    (0x002d_3c60, a_float_dtor, "MenuSysFloatItem_dtor"),
    (
        0x002d_3ce0,
        a_float_range_dtor,
        "MenuSysFloatRangeItem_dtor",
    ),
    (0x002d_3d20, a_text_edit_dtor, "MenuSysTextEditItem_dtor"),
    (
        0x002d_3d48,
        a_text_edit_set_text,
        "MenuSysTextEditItem_SetText",
    ),
    (
        0x002d_3d70,
        a_color_channel_dtor,
        "MenuSysColorChannelItem_dtor",
    ),
    (0x002d_3d90, a_group_page_dtor, "MenuSysGroupItem_PageDtor"),
    (0x002d_3db0, a_group_item_dtor, "MenuSysGroupItem_dtor"),
    (
        0x002d_3df8,
        a_color_swatch_dtor,
        "MenuSysColorSwatchItem_dtor",
    ),
    (0x002d_3e20, a_color_item_dtor, "MenuSysColorItem_dtor"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, SP as TEST_SP};

    const SEEDS: u32 = 200;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6f20;
    /// The gate of this file's fakes and their call counter.
    const GATE: u32 = DATA + 0x6f00;
    const MAGIC: u32 = 0x6d3a_000a;
    const CNT: u32 = DATA + 0x6f04;
    /// The text edit item and the source string (away from the other menu files' fixtures).
    const ITEM: u32 = DATA + 0x6400;
    const TEXT: u32 = DATA + 0x6600;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = ssx3_ee_rt::cpu::sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// The base destructors: answer a value that depends on the call index only.
    macro_rules! plain_fakes {
        ($(($name:ident, $m:ident, $gen:ident)),* $(,)?) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let n = c.bus.read32(CNT);
                c.bus.write32(CNT, n + 1);
                answer(c, 0x0080_0000 + (fakes::mix(n as u64 + 0x3a) & 0x3fff0) as u32);
            })*
        };
    }

    plain_fakes!(
        (f_item_dtor, s09, f_002ca280__generated),
        (f_page_dtor, s09, f_002caa80__generated),
    );

    fn arm(c: &mut Cpu) {
        hook(0x002c_a280, f_item_dtor);
        hook(0x002c_aa80, f_page_dtor);
        c.bus.write32(GATE, MAGIC);
    }

    /// Boundary run: a scrambled machine at `entry` with a zeroed stack window, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x6d3a_0000 ^ entry as u64, 0);
                c.pc = entry;
                for a in (TEST_SP - 0x800..TEST_SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Random pointer-ish argument registers `a0`..`a3`.
    fn rand_args(c: &mut Cpu, r: &mut Rng) {
        for reg in [A0, A1, A2, A3] {
            let v = r.next_u32();
            c.g[reg][0] = ssx3_ee_rt::cpu::sx(v);
        }
    }

    thread_local! {
        /// The (old, typed) pair of the running destructor case.
        static CASE: std::cell::Cell<(fn(&mut Cpu), fn(&mut Cpu))> =
            std::cell::Cell::new((|_| {}, |_| {}));
    }

    /// A thunk or composite destructor: random arguments (the flags among them) reach the faked
    /// base destructors; the member calls, the order and the result are compared.
    fn dtor_case(old: fn(&mut Cpu), typed: fn(&mut Cpu), entry: u32) {
        CASE.with(|k| k.set((old, typed)));
        fn t(c: &mut Cpu) {
            let f = CASE.with(|k| k.get().1);
            f(c);
            let v = c.g[V0][0] as u32;
            c.bus.write32(RES, v);
        }
        run(t, entry, &|c, r, _| rand_args(c, r));
    }

    #[test]
    fn menu_sys_item_reset_value_002d39f8_matches() {
        dtor_case(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_reset_value,
            0x002d_39f8,
        );
    }

    macro_rules! dtor_tests {
        ($(($test:ident, $gen:ident, $adapter:ident, $entry:expr)),* $(,)?) => {
            $(
                #[test]
                fn $test() {
                    dtor_case(ssx3_game_base::difftest::fakes::deleted_body, $adapter, $entry);
                }
            )*
        };
    }

    dtor_tests!(
        (
            menu_sys_bool_item_dtor_matches,
            f_002d3a68__generated,
            a_bool_dtor,
            0x002d_3a68
        ),
        (
            menu_sys_enum_item_dtor_matches,
            f_002d3a98__generated,
            a_enum_dtor,
            0x002d_3a98
        ),
        (
            menu_sys_submenu_item_dtor_matches,
            f_002d3ae0__generated,
            a_submenu_dtor,
            0x002d_3ae0
        ),
        (
            menu_sys_back_item_dtor_matches,
            f_002d3b10__generated,
            a_back_dtor,
            0x002d_3b10
        ),
        (
            menu_sys_action_item_dtor_matches,
            f_002d3b38__generated,
            a_action_dtor,
            0x002d_3b38
        ),
        (
            menu_sys_callback_item_dtor_matches,
            f_002d3b80__generated,
            a_callback_dtor,
            0x002d_3b80
        ),
        (
            menu_sys_label_item_dtor_matches,
            f_002d3bb0__generated,
            a_label_dtor,
            0x002d_3bb0
        ),
        (
            menu_sys_spacer_item_dtor_matches,
            f_002d3be0__generated,
            a_spacer_dtor,
            0x002d_3be0
        ),
        (
            menu_sys_int8_item_dtor_matches,
            f_002d3c00__generated,
            a_int8_dtor,
            0x002d_3c00
        ),
        (
            menu_sys_int_item_dtor_matches,
            f_002d3c30__generated,
            a_int_dtor,
            0x002d_3c30
        ),
        (
            menu_sys_float_item_dtor_matches,
            f_002d3c60__generated,
            a_float_dtor,
            0x002d_3c60
        ),
        (
            menu_sys_float_range_item_dtor_matches,
            f_002d3ce0__generated,
            a_float_range_dtor,
            0x002d_3ce0
        ),
        (
            menu_sys_text_edit_item_dtor_matches,
            f_002d3d20__generated,
            a_text_edit_dtor,
            0x002d_3d20
        ),
        (
            menu_sys_color_channel_item_dtor_matches,
            f_002d3d70__generated,
            a_color_channel_dtor,
            0x002d_3d70
        ),
        (
            menu_sys_group_item_page_dtor_matches,
            f_002d3d90__generated,
            a_group_page_dtor,
            0x002d_3d90
        ),
        (
            menu_sys_group_item_dtor_matches,
            f_002d3db0__generated,
            a_group_item_dtor,
            0x002d_3db0
        ),
        (
            menu_sys_color_swatch_item_dtor_matches,
            f_002d3df8__generated,
            a_color_swatch_dtor,
            0x002d_3df8
        ),
        (
            menu_sys_color_item_dtor_matches,
            f_002d3e20__generated,
            a_color_item_dtor,
            0x002d_3e20
        ),
    );

    /// `SetText` with a random buffer (the first byte is cleared) and a source string with a NUL
    /// at a seed-chosen place, so `strncat` stops early in some seeds and copies the full 15
    /// bytes in others (the real `strncat` runs on both sides).
    #[test]
    fn menu_sys_text_edit_item_set_text_matches() {
        store_v0!(t, a_text_edit_set_text);
        run(t, 0x002d_3d48, &|c, r, seed| {
            c.g[A0][0] = ssx3_ee_rt::cpu::sx(ITEM);
            c.g[A1][0] = ssx3_ee_rt::cpu::sx(TEXT);
            for i in 0..4u32 {
                let v = r.next_u32();
                c.bus.write32(ITEM + 0x18 + 4 * i, v);
            }
            let nul = seed % 20;
            for i in 0..24u32 {
                let b = if i == nul {
                    0
                } else {
                    (r.next_u32() as u8) | 1
                };
                c.bus.write8(TEXT + i, b);
            }
        });
    }
}
