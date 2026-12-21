//! `shps` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-shps-1`): the shape-sheet lookup wrapper.
//!
//! `SHPS_Find` (0x003b39b8, `SHAPE_locate`): a one-call wrapper that forwards its two argument
//! registers to `SHPS_FindEntryByName` (0x003b3900) and returns the callee's whole 64-bit `v0`.
//! `SHPS_FindEntryByName` is still register-level, so it stays a `call_full` call by address with
//! the whole 64-bit `a0`/`a1` lanes; both sides reach the same generated entry and override slot,
//! so the call logs match. The callee reads only `a0` and `a1`; `a2`/`a3` and `t0`..`t3` are
//! zeroed. An unwind from the callee returns immediately without touching the return address,
//! matching the old body's early exit.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and its saved `ra`, and stale
//! argument lanes for callees that ignore them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `SHPS_FindEntryByName(SHPSheet*, const char* name)` (0x003b_3900).
const SHPS_FIND_ENTRY_BY_NAME: u32 = 0x003b_3900;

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

// --- SHPS_Find (0x003b39b8). -------------------------------------------------------------------

/// `SHPHeader* SHPS_Find(SHPSheet* sheet, const char* name)` (0x003b39b8): forward both whole
/// register arguments to `SHPS_FindEntryByName` and return its whole 64-bit `v0`.
pub fn shps_find(c: &mut Cpu, sheet: u64, name: u64) -> R<u64> {
    call_full(c, SHPS_FIND_ENTRY_BY_NAME, [sheet, name, 0, 0, 0, 0, 0, 0])
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_shps_find(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shps_find(c, arg64(c, 0), arg64(c, 1));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x003b_39b8, a_shps_find, "SHPS_Find")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `shps`).
    const GATE: u32 = DATA + 0x3b20;
    const MAGIC: u32 = 0x5e25_0043;

    const ENTRY: u32 = 0x003b_39b8;

    // This module's private fixture range: DATA + 0x1780000 .. 0x17c0000.
    const FIX: u32 = DATA + 0x178_0000;
    const RESULT: u32 = FIX;
    const RESULT_PC: u32 = FIX + 0x08;
    const CONFIG_VALUE: u32 = FIX + 0x20;
    const CONFIG_UNWIND: u32 = FIX + 0x24;
    const UNWIND_PC: u32 = 0x00de_ad00;

    /// `SHPS_FindEntryByName` gated fake: answers the configured whole 64-bit `v0`, then either
    /// returns to `ra` or unwinds to `UNWIND_PC`.
    fn fake_shps_find_entry_by_name(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_shps_find_entry_by_name),
                ssx3_ee::s13::f_003b3900__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CONFIG_VALUE);
        if c.bus.read32(CONFIG_UNWIND) != 0 {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B3900),
                fake_shps_find_entry_by_name,
                prev_cell(fake_shps_find_entry_by_name),
            );
        });
    }

    fn finish(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT_PC, c.pc as u64);
    }

    fn old_entry(c: &mut Cpu) {
        ssx3_ee::s13::f_003b39b8__generated(c);
        finish(c);
    }

    fn new_entry(c: &mut Cpu) {
        a_shps_find(c);
        finish(c);
    }

    /// Branches reached over the 32 seeds:
    /// - callee returns to the expected address (24 seeds): the wrapper restores `ra` and returns
    ///   to the original caller with the callee's whole 64-bit `v0`;
    /// - callee unwinds to `UNWIND_PC` (8 seeds): the wrapper returns immediately with `pc`
    ///   unchanged and the callee's `v0` preserved.
    /// Both `a0`/`a1` lanes (including noncanonical high halves) and the returned `v0` (high halves
    /// included, plus zero/all-ones) vary; `f12`/`f13` vary and must survive untouched.
    #[test]
    fn shps_find_boundary() {
        install_fakes();
        fakes::boundary(old_entry, new_entry, 32, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
            c.pc = ENTRY;
            c.bus.write32(GATE, MAGIC);
            c.bus.write64(RESULT, 0);
            c.bus.write64(RESULT_PC, 0);
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;

            let high = |r: &mut Rng, k: u32| match k % 4 {
                0 => 0u64,
                1 => 0xdead_beef_0000_0000,
                2 => 0xffff_ffff_0000_0000,
                _ => (r.next_u32() as u64) << 32,
            };
            c.g[A0][0] = high(&mut r, seed) | (FIX + 0x100) as u64;
            c.g[A1][0] = high(&mut r, seed / 2) | (FIX + 0x200 + 4 * (seed % 8)) as u64;

            let ret = high(&mut r, seed / 3) | 0x0040_0000u64.wrapping_add(8 * seed as u64);
            c.g[RA][0] = ret;
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();

            let value = match seed % 5 {
                0 => 0,
                1 => 0xffff_ffff_ffff_ffff,
                2 => 0x0080_0000 + ((seed as u64) << 12),
                3 => 0xfeed_face_0000_0000 | (seed as u64 + 1),
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
            c.bus.write64(CONFIG_VALUE, value);
            c.bus.write32(CONFIG_UNWIND, (seed % 4 == 3) as u32);
        });
    }
}
