//! `src/util/menu.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-util-menu-11`): the small destructors of the vector label item, the vector item, the
//! point item and the message page, the page sort comparator and the menu debug printf stub.
//!
//! The destructors call the base destructors by address (`MenuSysItem_dtor`,
//! `MenuSysPage_dtor`) so the call logs match the old bodies': each member is destroyed with
//! flags 2 (no delete), then the base with the caller's `this` and flags, whose answer is the
//! result. The sort comparator calls the function stored in the global at `gp + 0x23cc` on the
//! two items the sorted slots point to. The debug printf stub only spilled its argument registers
//! to its own frame and answers its first argument.
//!
//! Not reproduced on purpose: cycle charges, the argument spill of the printf stub (stack frame
//! only, never read), saved registers.

use crate::abi::{arg, set_ret};
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

/// `cMenuItem::~cMenuItem` (`MenuSysItem_dtor`), `cMenu::~cMenu` (`MenuSysPage_dtor`).
const ITEM_DTOR: u32 = 0x002c_a280;
const PAGE_DTOR: u32 = 0x002c_aa80;
/// The comparator pointer (`gp + 0x23cc`).
const GP_COMPARATOR: u32 = 0x23cc;
/// Flags of a member destructor call: destroy in place, do not delete.
const NO_DELETE: u32 = 2;

// The vector item: four members (three float editors and the label) and the embedded page.
const VI_MEMBERS: [u32; 4] = [0x654, 0x620, 0x5ec, 0x5b8];
const VI_PAGE: u32 = 0x18;
// The message page: its three items, the last built first destroyed.
const MP_MEMBERS: [u32; 3] = [0x164, 0x14c, 0x130];

fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// `MenuSysVectorLabelItem_dtor` (0x2d3ea8) and `MenuSysPoint2DItem_dtor` (0x2d3f50): forward to
/// `MenuSysItem_dtor(this, flags)`.
pub fn menu_sys_item_forward_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    gcall(c, ITEM_DTOR, [this, flags])
}

/// `MenuSysVectorItem_dtor` (0x2d3ed0): the four members at `+0x654`, `+0x620`, `+0x5ec`,
/// `+0x5b8`, the embedded page at `+0x18`, then the item itself.
pub fn menu_sys_vector_item_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    for off in VI_MEMBERS {
        gcall(c, ITEM_DTOR, [at(this, off), NO_DELETE])?;
    }
    gcall(c, PAGE_DTOR, [at(this, VI_PAGE), NO_DELETE])?;
    gcall(c, ITEM_DTOR, [this, flags])
}

/// `MenuSysMessagePage_dtor` (0x2d3f78): the items at `+0x164`, `+0x14c`, `+0x130`, then the base
/// page with the caller's flags.
pub fn menu_sys_message_page_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    for off in MP_MEMBERS {
        gcall(c, ITEM_DTOR, [at(this, off), NO_DELETE])?;
    }
    gcall(c, PAGE_DTOR, [this, flags])
}

/// `MenuSysPage_SortCompare(a, b)` (0x2d4008): the comparator in the global at `gp + 0x23cc`
/// called on the items `*a` and `*b`; its answer is the result.
pub fn menu_sys_page_sort_compare(c: &mut Cpu, a: u32, b: u32) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    let f = rd32(c, at(gp, GP_COMPARATOR));
    let x = rd32(c, a);
    let y = rd32(c, b);
    gcall(c, f, [x, y])
}

/// `MenuSys_DebugPrintf_4080(dest, ...)` (0x2d4080): a stub that only spilled its argument
/// registers; answers its first argument.
pub fn menu_sys_debug_printf_4080(dest: u32) -> u32 {
    dest
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_vector_label_item_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = menu_sys_item_forward_dtor(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_vector_item_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = menu_sys_vector_item_dtor(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_point2d_item_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = menu_sys_item_forward_dtor(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_message_page_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = menu_sys_message_page_dtor(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_page_sort_compare(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = menu_sys_page_sort_compare(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_debug_printf_4080(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = menu_sys_debug_printf_4080(arg(c, 0));
    done(c, ra, Ok(v));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002d_3ea8,
        a_vector_label_item_dtor,
        "MenuSysVectorLabelItem_dtor",
    ),
    (0x002d_3ed0, a_vector_item_dtor, "MenuSysVectorItem_dtor"),
    (0x002d_3f50, a_point2d_item_dtor, "MenuSysPoint2DItem_dtor"),
    (0x002d_3f78, a_message_page_dtor, "MenuSysMessagePage_dtor"),
    (0x002d_4008, a_page_sort_compare, "MenuSysPage_SortCompare"),
    (0x002d_4080, a_debug_printf_4080, "MenuSys_DebugPrintf_4080"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{Rng, DATA, GAME_GP, SP as TEST_SP};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x4f80;
    /// The gate of this file's fakes and their call counter.
    const GATE: u32 = DATA + 0x4f00;
    const MAGIC: u32 = 0x6d3b_000b;
    const CNT: u32 = DATA + 0x4f04;
    /// The object under test (big enough for the vector item), and the two item cells.
    const OBJ: u32 = DATA + 0x4000;
    const CELL_A: u32 = DATA + 0x4800;
    const CELL_B: u32 = DATA + 0x4840;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x6d3b_0000 ^ entry as u64, 0);
                c.pc = entry;
                for a in (TEST_SP - 0x800..TEST_SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Logged callees answering a value that depends on the call index only.
    macro_rules! plain_fakes {
        ($(($name:ident, $m:ident, $gen:ident)),* $(,)?) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$m::$gen);
                }
                let n = c.bus.read32(CNT);
                c.bus.write32(CNT, n + 1);
                answer(c, 0x0080_0000 + (fakes::mix(n as u64 + 91) & 0x3fff0) as u32);
            })*
        };
    }

    plain_fakes!(
        (f_item_dtor, s09, f_002ca280__generated),
        (f_page_dtor, s09, f_002caa80__generated),
    );

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CA280),
            f_item_dtor,
            prev_cell(f_item_dtor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CAA80),
            f_page_dtor,
            prev_cell(f_page_dtor),
        );
        c.bus.write32(GATE, MAGIC);
    }

    /// Flags: 0, 1, 2, 3, a high bit set.
    fn flags(r: &mut Rng) -> u32 {
        [0, 1, 2, 3, 0x8000_0001, 0x10][(r.next_u32() % 6) as usize]
    }

    thread_local! {
        /// The (old, typed) pair of the running destructor case.
        static CASE: std::cell::Cell<(fn(&mut Cpu), fn(&mut Cpu))> =
            std::cell::Cell::new((|_| {}, |_| {}));
    }

    fn dtor_case(old: fn(&mut Cpu), typed: fn(&mut Cpu), entry: u32) {
        CASE.with(|k| k.set((old, typed)));
        fn o(c: &mut Cpu) {
            let f = CASE.with(|k| k.get().0);
            f(c);
            let v = c.g[V0][0] as u32;
            c.bus.write32(RES, v);
        }
        fn t(c: &mut Cpu) {
            let f = CASE.with(|k| k.get().1);
            f(c);
            let v = c.g[V0][0] as u32;
            c.bus.write32(RES, v);
        }
        run(o, t, entry, &|c, r, _| {
            arm(c);
            let this = OBJ + 0x40 * (r.next_u32() % 4);
            let f = flags(r);
            args(c, &[this, f]);
        });
    }

    #[test]
    fn vector_label_item_dtor_boundary() {
        dtor_case(
            ssx3_ee::s09::f_002d3ea8__generated,
            a_vector_label_item_dtor,
            0x002d_3ea8,
        );
    }

    /// Every member and the page get flags 2, the item the caller's flags.
    #[test]
    fn vector_item_dtor_boundary() {
        dtor_case(
            ssx3_ee::s09::f_002d3ed0__generated,
            a_vector_item_dtor,
            0x002d_3ed0,
        );
    }

    #[test]
    fn point2d_item_dtor_boundary() {
        dtor_case(
            ssx3_ee::s09::f_002d3f50__generated,
            a_point2d_item_dtor,
            0x002d_3f50,
        );
    }

    #[test]
    fn message_page_dtor_boundary() {
        dtor_case(
            ssx3_ee::s09::f_002d3f78__generated,
            a_message_page_dtor,
            0x002d_3f78,
        );
    }

    /// The comparator is a logged fake target; the two cells hold the items.
    #[test]
    fn page_sort_compare_boundary() {
        store_v0!(o, ssx3_ee::s09::f_002d4008__generated);
        store_v0!(t, a_page_sort_compare);
        run(o, t, 0x002d_4008, &|c, r, _| {
            c.bus.write32(
                GAME_GP + GP_COMPARATOR,
                FAKE + 0x20 * (1 + r.next_u32() % 3),
            );
            let (x, y) = (r.next_u32(), r.next_u32());
            c.bus.write32(CELL_A, x);
            c.bus.write32(CELL_B, y);
            args(c, &[CELL_A, CELL_B]);
        });
    }

    /// Answers its first argument; the spill goes to the dead frame.
    #[test]
    fn debug_printf_4080_boundary() {
        store_v0!(o, ssx3_ee::s09::f_002d4080__generated);
        store_v0!(t, a_debug_printf_4080);
        run(o, t, 0x002d_4080, &|c, r, _| {
            let d = [r.next_u32(), DATA + 0x4100, 0, 0xffff_ff00][(r.next_u32() % 4) as usize];
            args(c, &[d, r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }
}
