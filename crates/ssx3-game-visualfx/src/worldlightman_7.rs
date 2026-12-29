//! `worldlightman_7` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-7`): the two empty attached-emitter type-data free hooks and
//! the rider's cheat-code destructor from `src/visualfx/worldlightman.cpp`.
//!
//! The rider's data block stays in guest RAM at its real layout; the default cheat list, table
//! and handler pointers in the game image stay in guest memory and are reached through named
//! constants. Calls into code that is still register-level (`Rider_dtor`, `__builtin_delete`)
//! stay whole 64-bit `call_full` calls by address, so the call logs match the generated twins'.
//!
//! `RiderBase_DtorCheatCode`'s `flags == 0` path copies the cheat list (`0x48` bytes) and table
//! (`0xb0` bytes) from the image into its own `0x130`-byte stack frame, rebases the `+0x8`
//! halfwords to `self` and stores the frame addresses in the rider's `+0x6e8`/`+0x6c0` fields
//! (the compiler's virtual-base fix-up; the pointers dangle after return). The copies are lent
//! guest memory (`scratch::lend`) of the old frame's size and layout (`frame+0` list,
//! `frame+0x50` table) so the stored addresses and patched halfwords are the same. The two copy
//! loops keep the old back-edge event checks (`0x002f63ec`/`0x002f6450`).
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers (apart from
//! the table copies above); event back-edge delivery timing (native code charges no cycles, so
//! the 60 Hz boundary fixtures never make an event due); stale argument lanes for the callees;
//! the old body's `v0` leftovers on the no-call paths (the result is zero). Kernel services:
//! none. Held out of `TYPED`: none.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `void Rider_dtor(void* data, int flags)` (0x0011b978).
const RIDER_DTOR: u32 = 0x0011_b978;
/// `void __builtin_delete(void* ptr)` (0x0031_7e50).
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// Offsets in the rider's data block (`*self`).
const CHEAT_TABLE_PTR: u32 = 0x6c0;
const CHEAT_HANDLER: u32 = 0x6d0;
const CHEAT_LIST_PTR: u32 = 0x6e8;

/// Default cheat list, handler and table in the game image (`lui 0x49`/`0x46` + `addiu`).
const CHEAT_IMAGE_HI: u32 = 0x0049_0000;
const CHEAT_LIST: u32 = CHEAT_IMAGE_HI - 0x7920;
const CHEAT_TABLE: u32 = CHEAT_IMAGE_HI - 0x78d8;
const CHEAT_HANDLER_DEFAULT: u32 = 0x0046_0000 - 0x6470;

/// The copy layout: list at `frame+0` (two `0x20` chunks and an 8-byte tail), table at
/// `frame+0x50` (five `0x20` chunks and a 16-byte tail).
const CHEAT_LIST_CHUNKS: u32 = 2;
const CHEAT_TABLE_CHUNKS: u32 = 5;
const CHEAT_TABLE_AT: u32 = 0x50;
const CHEAT_FRAME: u32 = 0x130;

/// Rebase delta source: `self - (data - 0x10)`.
const CHEAT_DATA_DELTA: u32 = 0x10;

/// Loop back-edge heads (event checks).
const CHEAT_LIST_HEAD: u32 = 0x002f_63ec;
const CHEAT_TABLE_HEAD: u32 = 0x002f_6450;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Copy `chunks` `0x20`-byte blocks from `from` to `to` (four qwords loaded before they are
/// stored per block), checking the loop back-edge event head between blocks. Returns the
/// advanced source and destination pointers.
fn copy_chunks(c: &mut Cpu, from: u32, to: u32, chunks: u32, head: u32) -> (u32, u32) {
    let end = from.wrapping_add(chunks.wrapping_mul(0x20));
    let mut src = from;
    let mut dst = to;
    loop {
        let mut q = [0u64; 4];
        for (i, word) in q.iter_mut().enumerate() {
            *word = c.ld(src.wrapping_add((i * 8) as u32));
        }
        for (i, word) in q.iter().enumerate() {
            c.sd(dst.wrapping_add((i * 8) as u32), *word);
        }
        src = src.wrapping_add(0x20);
        dst = dst.wrapping_add(0x20);
        if src == end {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
    (src, dst)
}

/// The stack copy of the cheat list and table (`flags == 0` path of
/// [`rider_base_dtor_cheat_code`]): copy the list body and its 8-byte tail, point the data block
/// at the frame and patch the list's `+8` halfword; copy the table body and its 16-byte tail,
/// point the data block at it and patch the table's `+8` halfword. The old body's read order
/// around the patches is kept.
fn copy_cheat_tables(c: &mut Cpu, frame: u32, this: u32) {
    let (list_src, list_dst) =
        copy_chunks(c, CHEAT_LIST, frame, CHEAT_LIST_CHUNKS, CHEAT_LIST_HEAD);
    let data = rd32(c, this);
    let tail = c.ld(list_src);
    c.sd(list_dst, tail);
    wr32(c, data.wrapping_add(CHEAT_LIST_PTR), frame);
    let list_half = c.lhu(CHEAT_LIST.wrapping_add(8)) as u32;
    let data_delta = rd32(c, this);
    let delta = sx(this.wrapping_sub(data_delta.wrapping_sub(CHEAT_DATA_DELTA)));
    let list_patch = sx(list_half.wrapping_add(delta as u32));
    c.sh(frame.wrapping_add(8), list_patch as u64);

    let table_dst = frame.wrapping_add(CHEAT_TABLE_AT);
    let (table_src, table_end) = copy_chunks(
        c,
        CHEAT_TABLE,
        table_dst,
        CHEAT_TABLE_CHUNKS,
        CHEAT_TABLE_HEAD,
    );
    let w0 = c.ld(table_src);
    let w1 = c.ld(table_src.wrapping_add(8));
    c.sd(table_end, w0);
    c.sd(table_end.wrapping_add(8), w1);
    let data = rd32(c, this);
    let table_half = c.lhu(CHEAT_TABLE.wrapping_add(8)) as u32;
    wr32(c, data.wrapping_add(CHEAT_TABLE_PTR), table_dst);
    let table_patch = sx(table_half.wrapping_add(delta as u32));
    c.sh(frame.wrapping_add(CHEAT_TABLE_AT + 8), table_patch as u64);
}

// --- AttachedEmitterTypeData_FreePart1 (0x002f8ff8). ------------------------------------------

/// `void AttachedEmitterTypeData_FreePart1(void* self)` (0x002f8ff8): empty free hook.
pub fn attached_emitter_type_data_free_part1() {}

// --- AttachedEmitterTypeData_FreePart2 (0x002fa5f8). ------------------------------------------

/// `void AttachedEmitterTypeData_FreePart2(void* self)` (0x002fa5f8): empty free hook.
pub fn attached_emitter_type_data_free_part2() {}

// --- RiderBase_DtorCheatCode (0x002f6388). ----------------------------------------------------

/// `void RiderBase_DtorCheatCode(RiderBase* self, u64 flags)` (0x002f6388): the cheat-code part
/// of the rider destructor. The rider's data block (`*self`) gets its cheat handler, table and
/// list pointed at the defaults in the game image. Unless `flags` is non-zero, the list and the
/// table are first copied to the stack frame and the rider points at the copies, whose offset
/// halfwords are rebased to `self`. Bit 1 of `flags` runs `Rider_dtor(data, 0)`; bit 0 deletes
/// `self` and returns the delete operator's whole answer (otherwise zero).
pub fn rider_base_dtor_cheat_code(c: &mut Cpu, this_full: u64, flags: u64) -> R<u64> {
    let this = this_full as u32;
    // The rider keeps the copies' address for the whole body: lent memory of the old frame
    // size, at the old offsets.
    lend(c, CHEAT_FRAME, |c, frame| -> R<u64> {
        let data = rd32(c, this);
        wr32(c, data.wrapping_add(CHEAT_LIST_PTR), CHEAT_LIST);
        let data = rd32(c, this);
        wr32(c, data.wrapping_add(CHEAT_HANDLER), CHEAT_HANDLER_DEFAULT);
        let data = rd32(c, this);
        wr32(c, data.wrapping_add(CHEAT_TABLE_PTR), CHEAT_TABLE);

        if flags == 0 {
            copy_cheat_tables(c, frame, this);
        }

        if (flags & 0x2) != 0 {
            let owner = c.lw(this);
            call_full(c, RIDER_DTOR, [owner, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if (flags & 0x1) != 0 {
            return call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0]);
        }
        Ok(0)
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_attached_emitter_type_data_free_part1(c: &mut Cpu) {
    attached_emitter_type_data_free_part1();
    ret(c);
}

fn a_attached_emitter_type_data_free_part2(c: &mut Cpu) {
    attached_emitter_type_data_free_part2();
    ret(c);
}

fn a_rider_base_dtor_cheat_code(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_dtor_cheat_code(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// AttachedEmitterTypeData_FreePart1 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attached_emitter_type_data_free_part1(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002f8ff8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_attached_emitter_type_data_free_part1)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        attached_emitter_type_data_free_part1();
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AttachedEmitterTypeData_FreePart2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attached_emitter_type_data_free_part2(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002fa5f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_attached_emitter_type_data_free_part2)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        attached_emitter_type_data_free_part2();
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_8ff8,
        a_attached_emitter_type_data_free_part1,
        "AttachedEmitterTypeData_FreePart1",
    ),
    (
        0x002f_a5f8,
        a_attached_emitter_type_data_free_part2,
        "AttachedEmitterTypeData_FreePart2",
    ),
    (
        0x002f_6388,
        a_rider_base_dtor_cheat_code,
        "RiderBase_DtorCheatCode",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `worldlightman_7`).
    const GATE: u32 = DATA + 0x3f90;
    const MAGIC: u32 = 0x5e27_0031;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX + 0x20;
    const RESULT_PC: u32 = FIX + 0x28;
    const JOURNAL_DTOR_A0: u32 = FIX + 0x30;
    const JOURNAL_DTOR_A1: u32 = FIX + 0x38;
    const JOURNAL_DELETE_A0: u32 = FIX + 0x40;
    const THIS: u32 = FIX + 0x1000;
    const RIDER: u32 = FIX + 0x4000;

    const ENTRY_FREE_PART1: u32 = 0x002f_8ff8;
    const ENTRY_FREE_PART2: u32 = 0x002f_a5f8;
    const ENTRY_DTOR: u32 = 0x002f_6388;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        c.bus.write32(RESULT_PC, 0);
        c.bus.write64(JOURNAL_DTOR_A0, 0);
        c.bus.write64(JOURNAL_DTOR_A1, 0);
        c.bus.write64(JOURNAL_DELETE_A0, 0);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_rider_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_rider_dtor));
        }
        c.bus.write64(JOURNAL_DTOR_A0, c.g[A0][0]);
        c.bus.write64(JOURNAL_DTOR_A1, c.g[A1][0]);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, RIDER_DTOR, ra);
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_builtin_delete));
        }
        c.bus.write64(JOURNAL_DELETE_A0, c.g[A0][0]);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BUILTIN_DELETE, ra);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0011_b978, fake_rider_dtor, prev_cell(fake_rider_dtor));
            hook(
                0x0031_7e50,
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- AttachedEmitterTypeData_FreePart1 / FreePart2. ----------------------------------------
    // Bound: straight-line `jr ra`, no branches, no calls, no memory writes; both compare the
    // preserved whole `v0` and the return pc through RESULT/RESULT_PC.

    fn new_free_part1(c: &mut Cpu) {
        a_attached_emitter_type_data_free_part1(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write32(RESULT_PC, c.pc);
    }

    #[test]
    fn attached_emitter_type_data_free_part1_boundary() {
        fakes::boundary_mapped(
            new_free_part1,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FREE_PART1);
                c.g[V0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_free_part2(c: &mut Cpu) {
        a_attached_emitter_type_data_free_part2(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write32(RESULT_PC, c.pc);
    }

    #[test]
    fn attached_emitter_type_data_free_part2_boundary() {
        fakes::boundary_mapped(
            new_free_part2,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FREE_PART2);
                c.g[V0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_DtorCheatCode (0x002f6388). -------------------------------------------------
    // Branches reached over the seeds:
    // - flags zero: copy path with random image list/table words, pointer writes, frame-relative
    //   list/table patches and data-block reads;
    // - flags 1/2/3/5/6/7: skip-copy path, with and without `Rider_dtor(data, 0)` and
    //   `__builtin_delete(self)` (whole 64-bit self recorded in the journal);
    // - flags 4 and high-only words (`1<<32`, `0xffff_ffff_0000_0000`): whole-64-bit flags
    //   check skips the copy and runs no call;
    // - flags with high bits plus low bits `3`/`2`: both destructor calls with whole 64-bit
    //   `self` and `Rider_dtor` argument journaling.
    // Not reached by the deterministic boundary oracle: callee unwind paths and copy-loop event
    // deliveries (no cycles are charged and the 60 Hz machine never has an event due).

    fn new_dtor(c: &mut Cpu) {
        a_rider_base_dtor_cheat_code(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write32(RESULT_PC, c.pc);
    }

    fn dtor_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_DTOR);
        arm(c);
        fill(c, &mut r, THIS, 0x100 / 4);
        fill(c, &mut r, RIDER, 0x1000 / 4);
        fill(c, &mut r, CHEAT_LIST, 0x48 / 4);
        fill(c, &mut r, CHEAT_TABLE, 0xb0 / 4);
        c.bus.write32(THIS, RIDER);
        let flags: u64 = match seed % 12 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => 5,
            6 => 6,
            7 => 7,
            8 => 0x0000_0001_0000_0000,
            9 => 0xffff_ffff_0000_0000,
            10 => 0x0000_0001_0000_0003,
            _ => 0x0000_0001_0000_0002,
        };
        let high: u64 = match (seed / 12) % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        };
        c.g[A0][0] = high | THIS as u64;
        c.g[A1][0] = flags;
    }

    #[test]
    fn rider_base_dtor_cheat_code_boundary() {
        fakes::boundary(new_dtor, 96, &|c, seed| dtor_setup(c, seed));
    }
}
