//! `objnode` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-objnode-1`): the typed/sync process replay-frame writers, the process
//! constructors/destructors and the empty process-list constructor.
//!
//! The process objects keep their guest layout: the `GameProcess`/`TypedProcess`/`SyncProcess`
//! vtable at `+0xc`, the process type (`s16`) at `+0x10`, the zeroed `s16` at `+0x12`, the sync
//! process id at `+0x14`, the per-type live counts at `0x0044_aff0` and the two next-id counters
//! at `gp + 0x2a88`/`gp + 0x2a8c` (the `0x004a_5b78`/`0x004a_5b7c` globals). Calls into other
//! guest functions stay `call_full` calls by address with whole 64-bit argument lanes, so the
//! call logs match the generated bodies' (same-unit calls included).
//!
//! Whole incoming lanes the old bodies leave live across a call are forwarded: `SyncProcess_Save`
//! forwards `a2`/`a3` to `TypedProcess_Save` and the live `a3` left by that call to its virtual
//! method, `GameProcess_dtor` forwards `a2`/`a3` to `ProcessList_Remove` and the live lanes to
//! `operator delete`, `TypedProcess_ctor` forwards `a3` to `GameProcess_ctor`, `TypedProcess_dtor`
//! forwards `a3` (and the computed count-slot pointer in `a2`) to `GameProcess_dtor`, and
//! `SyncProcess_ctor` forwards all four incoming lanes to `TypedProcess_ctor`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale `t0`-`t3` lanes (none of these callees takes them), the sign-truncated `a3`
//! the old hand-written `TypedProcess_Save` left instead of the full `a1` the generated body
//! moves (the generated twin is the real instruction sequence; full `obj` is forwarded), and the
//! incidental `v0` left on the non-delete `GameProcess_dtor` path (a void result). Kernel
//! services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{node_type, with_bucket_man, with_node};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TYPED_PROCESS_SAVE: u32 = 0x0035_4948;
const TYPED_PROCESS_CTOR: u32 = 0x0035_4720;
const GAME_PROCESS_CTOR: u32 = 0x0035_4648;
const GAME_PROCESS_DTOR: u32 = 0x0035_46c8;
const PROCESS_LIST_REMOVE: u32 = 0x0035_4e48;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The three process vtables.
const GAME_PROCESS_VTABLE: u32 = 0x0049_1f00;
const TYPED_PROCESS_VTABLE: u32 = 0x0049_1e80;
const SYNC_PROCESS_VTABLE: u32 = 0x0049_1e00;

/// `GameProcess` / `TypedProcess` / `SyncProcess` fields (type, flags and id are the node part).
const PROCESS_VTABLE: u32 = 0x0c;

/// The two virtual-method slots (`writeToReplayFrame`) and the two replay-frame buffer offsets.
const VTABLE_DELTA: u32 = 8;
const VTABLE_FN: u32 = 0x0c;
const TYPED_SAVE_BUFFER: u32 = 0x10;
const SYNC_SAVE_BUFFER: u32 = 0x14;
const REPLAY_FRAME_LEN: u64 = 4;

/// `gp`-relative process list and next-id counters.
const PROCESS_LIST_GP: u32 = 0x2898;
const SYNC_NEXT_ID_GP: u32 = 0x2a88;
const SYNC_NEXT_ID_TYPE6_GP: u32 = 0x2a8c;

/// Live process counts per type (`int[N]`), indexed by the signed 16-bit process type.
const PROCESS_TYPE_COUNTS: u32 = 0x0044_aff0;

/// `SyncProcess_ctor`: type 6 takes its id from the secondary counter (whole 64-bit compare).
const SYNC_TYPE_SECONDARY: u64 = 6;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The virtual `writeToReplayFrame` call shared by the two save functions: read the vtable at
/// `obj + 0`, add the slot's signed 16-bit `this` delta to `obj`, and call the function pointer at
/// slot `+0xc` with `a3` as the old body left it.
fn call_save_slot(c: &mut Cpu, obj_full: u64, buffer: u64, a3: u64) -> R<()> {
    let obj = obj_full as u32;
    let vt = rd32(c, obj);
    let delta = c.lh(vt.wrapping_add(VTABLE_DELTA));
    let target = rd32(c, vt.wrapping_add(VTABLE_FN));
    let a0 = sx(obj.wrapping_add(delta as u32));
    call_full(c, target, [a0, buffer, REPLAY_FRAME_LEN, a3, 0, 0, 0, 0])?;
    Ok(())
}

// --- TypedProcess_Save / SyncProcess_Save. ----------------------------------------------------

/// `void TypedProcess_Save(TypedProcess* self, void* obj)` (0x354948): call the object's
/// `writeToReplayFrame` slot with `self + 0x10` as the buffer and length 4. The old body leaves
/// the object pointer in `a3`.
pub fn typed_process_save(c: &mut Cpu, this_full: u64, obj_full: u64) -> R<()> {
    let buffer = sx((this_full as u32).wrapping_add(TYPED_SAVE_BUFFER));
    c.peek_span((this_full as u32).wrapping_add(TYPED_SAVE_BUFFER), 4, |c| {
        call_save_slot(c, obj_full, buffer, obj_full)
    })
}

/// `void SyncProcess_Save(SyncProcess* self, void* obj)` (0x354980): save the typed half
/// (`self + 0x10`) through `TypedProcess_Save`, then save the sync half (`self + 0x14`) through
/// the object's `writeToReplayFrame` slot.
pub fn sync_process_save(c: &mut Cpu, self_full: u64, obj_full: u64, a2: u64, a3: u64) -> R<()> {
    call_full(
        c,
        TYPED_PROCESS_SAVE,
        [self_full, obj_full, a2, a3, 0, 0, 0, 0],
    )?;
    let a3_after = c.g[A3][0];
    let buffer = sx((self_full as u32).wrapping_add(SYNC_SAVE_BUFFER));
    c.peek_span((self_full as u32).wrapping_add(SYNC_SAVE_BUFFER), 4, |c| {
        call_save_slot(c, obj_full, buffer, a3_after)
    })
}

// --- GameProcess_dtor / TypedProcess_dtor. ----------------------------------------------------

/// `void GameProcess_dtor(GameProcess* self, int flags)` (0x3546c8): reinstall the `GameProcess`
/// vtable, unlink the process from the global list, and call `operator delete` when bit 0 of
/// `flags` is set. The old bodies leave `a2`/`a3` live through `ProcessList_Remove` (and leave the
/// removed process in `a1` on the delete path).
pub fn game_process_dtor(c: &mut Cpu, self_full: u64, flags_full: u64, a2: u64, a3: u64) -> R<()> {
    let this = self_full as u32;
    c.sw(
        this.wrapping_add(PROCESS_VTABLE),
        GAME_PROCESS_VTABLE as u64,
    );
    let list = sx((c.g[GP][0] as u32).wrapping_add(PROCESS_LIST_GP));
    call_full(
        c,
        PROCESS_LIST_REMOVE,
        [list, self_full, a2, a3, 0, 0, 0, 0],
    )?;
    if (flags_full & 1) != 0 {
        call_full(
            c,
            BUILTIN_DELETE,
            [self_full, self_full, a2, a3, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void TypedProcess_dtor(TypedProcess* self, int flags)` (0x354808): reinstall the typed
/// vtable, decrement the live count of the process's signed 16-bit type, and run
/// `GameProcess_dtor(self, flags)`. The count-slot pointer stays live in `a2` for that call.
pub fn typed_process_dtor(c: &mut Cpu, self_full: u64, flags_full: u64, a3: u64) -> R<()> {
    let this = self_full as u32;
    c.sw(
        this.wrapping_add(PROCESS_VTABLE),
        TYPED_PROCESS_VTABLE as u64,
    );
    let ty = node_type(c, this) as i32 as u32;
    let slot = sx(ty.wrapping_shl(2).wrapping_add(PROCESS_TYPE_COUNTS));
    let count = sx(rd32(c, slot as u32).wrapping_sub(1));
    c.sw(slot as u32, count);
    call_full(
        c,
        GAME_PROCESS_DTOR,
        [self_full, flags_full, slot, a3, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- TypedProcess_ctor / SyncProcess_ctor. ----------------------------------------------------

/// `TypedProcess* TypedProcess_ctor(TypedProcess* self, void* list_arg, int type)` (0x354720):
/// construct the base `GameProcess` (forwarding all four incoming lanes), install the typed
/// vtable, store the type and clear `+0x12`, and count one more live process of that type
/// (indexed by the sign-extended low 16 bits). Returns the whole incoming `self`.
pub fn typed_process_ctor(c: &mut Cpu, self_full: u64, a1: u64, type_full: u64, a3: u64) -> R<u64> {
    call_full(
        c,
        GAME_PROCESS_CTOR,
        [self_full, a1, type_full, a3, 0, 0, 0, 0],
    )?;
    let this = self_full as u32;
    let ty = type_full as u32;
    with_node(c, this, |n| n.ty = ty as i16);
    c.sw(
        this.wrapping_add(PROCESS_VTABLE),
        TYPED_PROCESS_VTABLE as u64,
    );
    with_node(c, this, |n| n.flags = 0);
    let index = (((ty << 16) as i32) >> 14) as u32;
    let slot = PROCESS_TYPE_COUNTS.wrapping_add(index);
    let next = sx(rd32(c, slot).wrapping_add(1));
    c.sw(slot, next);
    Ok(self_full)
}

/// `SyncProcess* SyncProcess_ctor(SyncProcess* self, int a1, int type)` (0x354850): construct the
/// typed process (forwarding all four incoming lanes), install the sync vtable, and give it the
/// next serial id -- from the secondary counter when the whole 64-bit incoming `type` is 6,
/// otherwise from the common counter. Returns the whole incoming `self`.
pub fn sync_process_ctor(c: &mut Cpu, self_full: u64, a1: u64, type_full: u64, a3: u64) -> R<u64> {
    call_full(
        c,
        TYPED_PROCESS_CTOR,
        [self_full, a1, type_full, a3, 0, 0, 0, 0],
    )?;
    let this = self_full as u32;
    c.sw(
        this.wrapping_add(PROCESS_VTABLE),
        SYNC_PROCESS_VTABLE as u64,
    );
    let counter = if type_full == SYNC_TYPE_SECONDARY {
        SYNC_NEXT_ID_TYPE6_GP
    } else {
        SYNC_NEXT_ID_GP
    };
    let at = (c.g[GP][0] as u32).wrapping_add(counter);
    let id = c.lw(at);
    let next = sx((id as u32).wrapping_add(1));
    c.sw(at, next);
    with_node(c, this, |n| n.sort_index = id as u32);
    Ok(self_full)
}

// --- ProcessList_ctor. -------------------------------------------------------------------------

/// `cBucketMan::cBucketMan` (`ProcessList_ctor`, 0x3549d0): clear `Buckets`, then `NumBuckets`
/// (a view: `ProcessList_Init` adopts the manager), and return the whole incoming `self` in `v0`.
pub fn process_list_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    with_bucket_man(c, this_full as u32, |m| {
        m.buckets = 0;
        m.num_buckets = 0;
    });
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_typed_process_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = typed_process_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_sync_process_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sync_process_save(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_game_process_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_process_dtor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_typed_process_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = typed_process_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_typed_process_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = typed_process_dtor(c, arg64(c, 0), arg64(c, 1), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_sync_process_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sync_process_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_process_list_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = process_list_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_4948, a_typed_process_save, "TypedProcess_Save"),
    (0x0035_4980, a_sync_process_save, "SyncProcess_Save"),
    (0x0035_46c8, a_game_process_dtor, "GameProcess_dtor"),
    (0x0035_4720, a_typed_process_ctor, "TypedProcess_ctor"),
    (0x0035_4808, a_typed_process_dtor, "TypedProcess_dtor"),
    (0x0035_4850, a_sync_process_ctor, "SyncProcess_ctor"),
    (0x0035_49d0, a_process_list_ctor, "ProcessList_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `objnode`).
    const GATE: u32 = DATA + 0x2d20;
    const MAGIC: u32 = 0x5e22_0023;

    /// `v0` result word compared outside the stack window.
    const RESULT: u32 = DATA + 0x12000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    /// A high-half pattern (low 32 bits clear) for testing whole-register forwarding.
    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    /// Write the `writeToReplayFrame` slot (`{i16 delta; i16; u32 fn}` at `vt + 8`) pointing at the
    /// miss hook's synthetic fake address.
    fn set_vtable(c: &mut Cpu, vt: u32, delta: i16) {
        c.bus.write16(vt + 8, delta as u16);
        c.bus.write32(vt + 0xc, fakes::FAKE);
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_game_process_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_game_process_ctor),
                ssx3_ee::s11::f_00354648__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_game_process_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_game_process_dtor),
                ssx3_ee::s11::f_003546c8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_builtin_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00354648),
                fake_game_process_ctor,
                prev_cell(fake_game_process_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003546C8),
                fake_game_process_dtor,
                prev_cell(fake_game_process_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- TypedProcess_Save. -------------------------------------------------------------------
    // Straight line (no branches): the virtual slot call with signed delta (0, +, -, 0x7ffc,
    // -0x8000, random aligned), full high bits in `self`/`obj` (the whole `obj` is forwarded in
    // `a3`), `self + 0x10` buffer and length 4.

    pair_void!(
        old_typed_process_save,
        new_typed_process_save,
        ssx3_ee::s11::f_00354948__generated,
        a_typed_process_save
    );

    #[test]
    fn typed_process_save_boundary() {
        const ENTRY: u32 = 0x0035_4948;
        fakes::boundary(
            old_typed_process_save,
            new_typed_process_save,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                let obj = DATA + 0x21000;
                let vt = DATA + 0x22000;
                fill(c, &mut r, this, 0x40 / 4);
                fill(c, &mut r, obj, 0x40 / 4);
                fill(c, &mut r, vt, 0x20 / 4);
                set_vtable(c, vt, delta_for(seed, &mut r));
                c.bus.write32(obj, vt);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- SyncProcess_Save. --------------------------------------------------------------------
    // Straight line (no branches): both whole incoming lanes plus `a2`/`a3` reach
    // `TypedProcess_Save`; then the sync-half virtual slot call at `self + 0x14` with the live
    // `a3` left by the first call, signed delta extremes and full high bits in the pointers.

    pair_void!(
        old_sync_process_save,
        new_sync_process_save,
        ssx3_ee::s11::f_00354980__generated,
        a_sync_process_save
    );

    #[test]
    fn sync_process_save_boundary() {
        const ENTRY: u32 = 0x0035_4980;
        fakes::boundary(
            old_sync_process_save,
            new_sync_process_save,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                let obj = DATA + 0x21000;
                let vt = DATA + 0x22000;
                fill(c, &mut r, this, 0x40 / 4);
                fill(c, &mut r, obj, 0x40 / 4);
                fill(c, &mut r, vt, 0x20 / 4);
                set_vtable(c, vt, delta_for(seed, &mut r));
                c.bus.write32(obj, vt);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- GameProcess_dtor. --------------------------------------------------------------------
    // Branches: real `ProcessList_Remove` through its three paths (prev null; prev present and
    // next null; both present with neighbor link writes); delete flag clear vs set (bit 0 of
    // whole incoming `a1`, high bits ignored); `a2`/`a3` and the removed process in `a1` forwarded
    // to both calls; high bits in `self`.

    pair_void!(
        old_game_process_dtor,
        new_game_process_dtor,
        ssx3_ee::s11::f_003546c8__generated,
        a_game_process_dtor
    );

    #[test]
    fn game_process_dtor_boundary() {
        const ENTRY: u32 = 0x0035_46c8;
        fakes::boundary(
            old_game_process_dtor,
            new_game_process_dtor,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                let prev = DATA + 0x22000;
                let next = DATA + 0x22100;
                fill(c, &mut r, this, 0x40 / 4);
                fill(c, &mut r, prev, 0x10 / 4);
                fill(c, &mut r, next, 0x10 / 4);
                let prev_val = if seed % 3 == 0 { 0 } else { prev };
                let next_val = if seed % 4 < 2 { 0 } else { next };
                c.bus.write32(this + 4, prev_val);
                c.bus.write32(this + 8, next_val);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ((seed as u64) & 3);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- TypedProcess_ctor. -------------------------------------------------------------------
    // Branches: none besides the count slot address varying with the sign-extended low 16 bits
    // of the type (positive, zero, negative 0x8000/0xffff, high junk). Checks base-constructor
    // call args `a0`..`a3` (including `a3`), vtable/type/zero-flag stores, count increment and
    // whole 64-bit returned `self`.

    pair!(
        old_typed_process_ctor,
        new_typed_process_ctor,
        ssx3_ee::s11::f_00354720__generated,
        a_typed_process_ctor
    );

    #[test]
    fn typed_process_ctor_boundary() {
        const ENTRY: u32 = 0x0035_4720;
        fakes::boundary(
            old_typed_process_ctor,
            new_typed_process_ctor,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                fill(c, &mut r, this, 0x40 / 4);
                let type_full = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 15,
                    3 => 0xffff_ffff_0000_0006,
                    4 => 0x0000_0001_0000_8000,
                    _ => full64(&mut r),
                };
                let ty = type_full as u32;
                let slot = PROCESS_TYPE_COUNTS.wrapping_add((((ty << 16) as i32) >> 14) as u32);
                c.bus.write32(slot, r.next_u32() % 100);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = type_full;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- TypedProcess_dtor. -------------------------------------------------------------------
    // Branches: none besides the count slot address varying with the signed 16-bit type (0, 1,
    // 15, 0xffff, 0x8000, random); checks the vtable store, count decrement, and the
    // `GameProcess_dtor` call lanes (`self`, full `flags`, sign-extended count-slot pointer in
    // `a2`, incoming `a3`).

    pair_void!(
        old_typed_process_dtor,
        new_typed_process_dtor,
        ssx3_ee::s11::f_00354808__generated,
        a_typed_process_dtor
    );

    #[test]
    fn typed_process_dtor_boundary() {
        const ENTRY: u32 = 0x0035_4808;
        fakes::boundary(
            old_typed_process_dtor,
            new_typed_process_dtor,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                fill(c, &mut r, this, 0x40 / 4);
                let ty16 = match seed % 6 {
                    0 => 0u16,
                    1 => 1,
                    2 => 15,
                    3 => 0xffff,
                    4 => 0x8000,
                    _ => (r.next_u32() & 0xffff) as u16,
                };
                c.bus.write16(this + 0x10, ty16);
                let slot = PROCESS_TYPE_COUNTS.wrapping_add(((ty16 as i16 as i32) << 2) as u32);
                c.bus.write32(slot, r.next_u32() % 100);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ((seed as u64) & 3);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- SyncProcess_ctor. --------------------------------------------------------------------
    // Branches: whole 64-bit type == 6 (secondary counter) and != 6 including high-junk low 6
    // (common counter). Checks all four incoming lanes forwarded through `TypedProcess_ctor` and
    // its base constructor, vtable + id stores, both next-id counter increments (including
    // wrap), and whole 64-bit returned `self`.

    pair!(
        old_sync_process_ctor,
        new_sync_process_ctor,
        ssx3_ee::s11::f_00354850__generated,
        a_sync_process_ctor
    );

    #[test]
    fn sync_process_ctor_boundary() {
        const ENTRY: u32 = 0x0035_4850;
        fakes::boundary(
            old_sync_process_ctor,
            new_sync_process_ctor,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                fill(c, &mut r, this, 0x40 / 4);
                let type_full = match seed % 6 {
                    0 => 6u64,
                    1 => (1u64 << 32) | 6,
                    2 => 0u64,
                    3 => 15u64,
                    4 => 0x0000_0001_0000_8000,
                    _ => full64(&mut r),
                };
                let ty = type_full as u32;
                let slot = PROCESS_TYPE_COUNTS.wrapping_add((((ty << 16) as i32) >> 14) as u32);
                c.bus.write32(slot, r.next_u32() % 100);
                let next_common = match seed % 4 {
                    0 => 0xffff_ffffu32,
                    1 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                let next_type6 = match seed % 4 {
                    0 => 0xffff_ffffu32,
                    _ => r.next_u32(),
                };
                c.bus.write32(GAME_GP + SYNC_NEXT_ID_GP, next_common);
                c.bus.write32(GAME_GP + SYNC_NEXT_ID_TYPE6_GP, next_type6);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = type_full;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- ProcessList_ctor. --------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges): clears both
    // manager words and returns the whole 64-bit incoming `self` (high bits included). The
    // manager is live (stale block) on about half the seeds.

    pair!(
        old_process_list_ctor,
        new_process_list_ctor,
        ssx3_ee::s11::f_003549d0__generated,
        a_process_list_ctor
    );

    #[test]
    fn process_list_ctor_boundary() {
        const ENTRY: u32 = 0x0035_49d0;
        fakes::boundary_mapped(
            old_process_list_ctor,
            new_process_list_ctor,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let list = DATA + 0x20000;
                fill(c, &mut r, list, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | list as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                crate::difftest::maybe_stale::<ssx3_game_base::obj_node::BucketMan>(
                    c, &mut r, list,
                );
            },
            fakes::kernel_map,
            &[],
        );
    }
}
