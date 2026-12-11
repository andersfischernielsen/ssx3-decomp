//! `object_items`: the deleting destructors of the 0xd0-byte intersection items
//! (`IntersectInfo` in Ghidra, `cAnimFrame` / `cMeshAnimFrame` in the On Tour symbols), called
//! through slot 1 (`+8`) of the item v-tables by `AnimObject_BaseDtor` (`(item + adjustment, 0)`)
//! and the delete paths (`docs/plans/single-loop.md`, cluster n10, list `list-n10-object-items`):
//! `IntersectInfo_dtor` (0x3611d8, slot 1 of v-table 0x490af0) and `IntersectInfo_dtor_2`
//! (0x361290, slot 1 of v-table 0x490ad0).
//!
//! Both do the same: the destructor of the derived class leaves the item with its base class's
//! v-table (0x490af0, the word at `+0x84`), and the deleting variant (bit 0 of the flags) then
//! frees the item through `__builtin_delete` (0x317e50, native, `ssx3-game-mem`). The item keeps
//! its guest layout (register-level readers see the v-table word at `+0x84`); there is no other
//! state.
//!
//! `item` is the whole 64-bit `a0`: the store uses its low word, the delete gets the whole
//! register. Only bit 0 of the flags register is tested. The callee takes `(block)` only (the
//! proof is in `object_lifetimes`: `tools/argreads.py` reads no register but `a0` in
//! `__builtin_delete`): the old bodies also left `a1 = flags & 1` and stale `a2`/`a3` in it,
//! the typed bodies pass zeros.
//!
//! Not reproduced on purpose: cycle charges, the stack frame and the saved `ra`, and the void
//! functions' `v0` (the v-table word, or the delete's).

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

/// `__builtin_delete(block)`: the block is the whole 64-bit register.
const BUILTIN_DELETE: u32 = 0x0031_7e50;

/// The item's v-table word, and the v-table the destructors leave there (`cAnimFrame`'s: its
/// slot 1 is `IntersectInfo_dtor`).
const ITEM_VTABLE: u32 = 0x84;
const ANIM_FRAME_VTABLE: u32 = 0x0049_0af0;

/// Call `__builtin_delete(block)`.
fn delete_block(c: &mut Cpu, block: u64) -> R<()> {
    c.g[A0][0] = block;
    for reg in [A1, A2, A3] {
        c.g[reg][0] = 0;
    }
    call_ptr(c, BUILTIN_DELETE, JOB_RA)
}

/// The destructor body both variants share: leave the base class's v-table in the item, then
/// delete the item itself when `delete` is set.
fn destruct_item(c: &mut Cpu, item: u64, delete: bool) -> R<()> {
    c.sw(
        (item as u32).wrapping_add(ITEM_VTABLE),
        ANIM_FRAME_VTABLE as u64,
    );
    if delete {
        delete_block(c, item)?;
    }
    Ok(())
}

/// `IntersectInfo_dtor(item, flags)` (0x3611d8, `cAnimFrame::~cAnimFrame`): `delete` is bit 0 of
/// the flags.
pub fn intersect_info_dtor(c: &mut Cpu, item: u64, delete: bool) -> R<()> {
    destruct_item(c, item, delete)
}

/// `IntersectInfo_dtor_2(item, flags)` (0x361290, `cMeshAnimFrame::~cMeshAnimFrame`): the same
/// stores and delete, the derived class's destructor.
pub fn intersect_info_dtor_2(c: &mut Cpu, item: u64, delete: bool) -> R<()> {
    destruct_item(c, item, delete)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_intersect_info_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_dtor(c, arg64(c, 0), arg64(c, 1) & 1 != 0);
    done_void(c, ra, r);
}

fn a_intersect_info_dtor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_dtor_2(c, arg64(c, 0), arg64(c, 1) & 1 != 0);
    done_void(c, ra, r);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0036_11d8, a_intersect_info_dtor, "IntersectInfo_dtor"),
    (0x0036_1290, a_intersect_info_dtor_2, "IntersectInfo_dtor_2"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, DATA};
    use ssx3_ee_rt::cpu::reg::SP;
    use ssx3_ee_rt::cpu::sx;
    use std::cell::Cell;

    // The gate word of the fake (the real `__builtin_delete` runs when it is off) and its magic.
    const GATE: u32 = DATA + 0x8350;
    const MAGIC: u32 = 0x5e0a_0035;
    // The fake's call counter and the call index it unwinds at (none: all ones), the word the
    // wrappers store the outcome in, the fake's journal (the whole `a0`, the item's v-table word
    // and the call number, 0x20 bytes per call) and the two items, 0x200 apart.
    const COUNTER: u32 = DATA + 0x3_e000;
    const UNWIND_AT: u32 = DATA + 0x3_e004;
    const RESULT: u32 = DATA + 0x3_e100;
    const JOURNAL: u32 = DATA + 0x3_e400;
    const ITEMS: [u32; 2] = [DATA + 0x3_f000, DATA + 0x3_f200];
    // The delete flags: bit 0 set and clear, with other bits and the upper half set.
    const FLAGS: [u64; 14] = [
        0,
        1,
        2,
        3,
        0x1_0000_0001,
        0x1_0000_0000,
        !0,
        !1,
        0x8000_0000,
        0x8000_0001,
        0xffff_ffff_0000_0000,
        0xffff_ffff_8000_0001,
        0x1234_5678_9abc_def1,
        0x1234_5678_9abc_def0,
    ];

    // What the fixtures reached on this test thread: deletes, deletes of a pointer with an upper
    // half, deletes that unwound, and returns without a delete.
    const DELETES: usize = 0;
    const WIDE: usize = 1;
    const UNWINDS: usize = 2;
    const KEPT: usize = 3;
    thread_local! {
        static REACHED: Cell<[u32; 4]> = const { Cell::new([0; 4]) };
    }

    fn reached(i: usize) {
        REACHED.with(|r| {
            let mut a = r.get();
            a[i] += 1;
            r.set(a);
        });
    }

    // `__builtin_delete(block)`: journals the whole `a0` (the only register it reads) and the
    // item's v-table word at the call (the store comes first), unwinds on the call the fixture
    // picked.
    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let block = c.g[A0][0];
        let vtable = c.bus.read32((block as u32).wrapping_add(ITEM_VTABLE));
        let slot = JOURNAL + 0x20 * (n % 8);
        c.bus.write64(slot, block);
        c.bus.write64(slot + 8, vtable as u64);
        c.bus.write64(slot + 0x10, n as u64);
        reached(DELETES);
        if block != sx(block as u32) {
            reached(WIDE);
        }
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            reached(UNWINDS);
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    // Hook the fake into the override slot (once per process) and open the gate for this
    // machine.
    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            fake_delete,
            prev_cell(fake_delete),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // Store the outcome the oracle compares (it compares RAM, not registers): where the function
    // went and, once it returned, the stack and return registers; count a return without a
    // delete.
    fn outcome(c: &mut Cpu, ra: u32) {
        let (pc, sp, ra_now) = (c.pc, c.g[SP][0], c.g[RA][0]);
        c.bus.write64(RESULT + 8, pc as u64);
        if pc == ra {
            c.bus.write64(RESULT + 0x10, sp);
            c.bus.write64(RESULT + 0x18, ra_now);
            if c.bus.read32(COUNTER) == 0 {
                reached(KEPT);
            }
        }
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                outcome(c, ra);
            }
        };
    }

    // Both destructors have one shape, so one fixture (`entry` picks the body). Branches, by seed:
    // the delete flag clear and set (the flags cycle through `FLAGS`: bit 0 clear and set, with
    // other bits, the upper half and bit 31 set, one seed in eight a random whole register; only
    // bit 0 counts); the item at either of two fixtures, with random words around and in it (the
    // v-table word at `+0x84` is overwritten with 0x490af0 and nothing else changes); `this` a
    // canonical pointer or, one seed in three, one with a random upper half (the store uses the
    // low word, the delete gets the whole register: journaled whole); the delete unwinds on one
    // seed in four (no return to `ra`, the stack and return registers not restored). Not
    // exercised: a delete that changes the item (the bodies read nothing after it).
    fn run(old: fn(&mut Cpu), typed: fn(&mut Cpu), entry: u32) {
        REACHED.with(|r| r.set([0; 4]));
        fakes::boundary_mapped(
            old,
            typed,
            300,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                c.bus.write32(COUNTER, 0);
                c.bus
                    .write32(UNWIND_AT, if seed % 4 == 3 { 0 } else { u32::MAX });
                for off in (0..0x100).step_by(4) {
                    c.bus.write32(JOURNAL + off, 0);
                }
                let item = ITEMS[(seed / 2) as usize % 2];
                fill(c, &mut r, item - 0x40, 0x60);
                let upper = if seed % 3 == 0 {
                    (((r.next_u32() & 0x7fff_ffff) | 1) as u64) << 32
                } else {
                    0
                };
                let flags = if seed % 8 == 7 {
                    (r.next_u32() as u64) << 32 | r.next_u32() as u64
                } else {
                    FLAGS[seed as usize % FLAGS.len()]
                };
                c.g[A0][0] = upper | item as u64;
                c.g[A1][0] = flags;
            },
            fakes::kernel_map,
            &[],
        );
        let [deletes, wide, unwinds, kept] = REACHED.with(|r| r.get());
        assert!(
            deletes > 0 && wide > 0 && unwinds > 0 && kept > 0,
            "fixtures reached: deletes {deletes}, wide {wide}, unwinds {unwinds}, kept {kept}"
        );
    }

    // --- IntersectInfo_dtor. ---------------------------------------------------------------------

    wrapped!(old_intersect_info_dtor, ssx3_ee::s12::f_003611d8__generated);
    wrapped!(typed_intersect_info_dtor, a_intersect_info_dtor);

    #[test]
    fn intersect_info_dtor_boundary() {
        run(
            old_intersect_info_dtor,
            typed_intersect_info_dtor,
            0x0036_11d8,
        );
    }

    // --- IntersectInfo_dtor_2. -------------------------------------------------------------------

    wrapped!(
        old_intersect_info_dtor_2,
        ssx3_ee::s12::f_00361290__generated
    );
    wrapped!(typed_intersect_info_dtor_2, a_intersect_info_dtor_2);

    #[test]
    fn intersect_info_dtor_2_boundary() {
        run(
            old_intersect_info_dtor_2,
            typed_intersect_info_dtor_2,
            0x0036_1290,
        );
    }
}
