//! `seg_21e5a8` (segment loader), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_21e5a8-1`): the cubic-spline interpolant constructor.
//!
//! The `cCSICubicSplineInterpolant` layout stays in guest RAM: its first word holds the
//! `Flags_D5E8` bitfields at `+0x00` (`a` bit 0, `b` bit 1, `c` bit 2, `pad` bits 3..10, `d`
//! bits 11..18, `rest` bits 19..31), `MaxX` at `+0x04` (left untouched) and the `CubicSplines`
//! pointer at `+0x08` (cleared to zero). The first word keeps bit 0, bits 3..10 and bits
//! 19..31, and clears `b`, `c` and `d`.
//!
//! The constructor returns its whole 64-bit incoming pointer (`a0`) in `v0`, including any
//! nonzero high word, while the stores address the low 32-bit pointer. Floats: none. Not
//! reproduced on purpose: cycle charges, guest stack frames and saved registers, stale argument
//! registers and leftover scratch GPRs (`a1`/`a2`/`a3`/`v1` constants). Kernel services: none.
//! No function is held out of `TYPED`.

use crate::abi::{arg64, ret};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::V0;
use ssx3_ee_rt::funcs::GuestFn;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `Flags_D5E8` first-word bitfields cleared by the constructor: bitfields `b` (bit 1),
/// `c` (bit 2) and `d` (bits 11..18).
const CLEARED_FLAGS: u32 = (1 << 1) | (1 << 2) | (0xff << 11);

/// `cCSICubicSplineInterpolant` fields.
const FLAGS_WORD: u32 = 0x00;
const CUBIC_SPLINES: u32 = 0x08;

// --- cCSICubicSpline_ctor (0x31d5e8). ----------------------------------------------------------

/// `cCSICubicSplineInterpolant* cCSICubicSpline_ctor(cCSICubicSplineInterpolant* this)`
/// (0x31d5e8): clear the `b`, `c` and `d` bitfields of the flags word at `+0x00` (keeping the
/// other bits and `MaxX`), clear the `CubicSplines` pointer at `+0x08`, and return the whole
/// incoming `this`.
pub fn c_csi_cubic_spline_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let flags = (c.lw(this.wrapping_add(FLAGS_WORD)) as u32) & !CLEARED_FLAGS;
    c.sw(this.wrapping_add(CUBIC_SPLINES), 0);
    c.sw(this.wrapping_add(FLAGS_WORD), flags as u64);
    this_full
}

// --- Register adapter. -------------------------------------------------------------------------

fn a_c_csi_cubic_spline_ctor(c: &mut Cpu) {
    let this = arg64(c, 0);
    let v = c_csi_cubic_spline_ctor(c, this);
    c.g[V0][0] = v;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0031_d5e8,
    a_c_csi_cubic_spline_ctor,
    "cCSICubicSpline_ctor",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_21e5a8`).
    const GATE: u32 = DATA + 0x4590;
    const MAGIC: u32 = 0x5e31_0017;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const RESULT_PC: u32 = FX + 8;
    const OBJ: u32 = FX + 0x1000;

    const ENTRY: u32 = 0x0031_d5e8;

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s10::f_0031d5e8__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    fn new_ctor(c: &mut Cpu) {
        a_c_csi_cubic_spline_ctor(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). The fixture
    // reaches all set bits, all clear bits, each bit 0..31 individually set and cleared, and
    // random flag words; the whole 64-bit incoming pointer (zero, dead-beef, all-ones and random
    // high words) is returned while the aligned stores touch only `+0x00` and `+0x08`, leaving
    // `+0x04` and the surrounding object words untouched. The body has no branches.
    #[test]
    fn c_csi_cubic_spline_ctor_boundary() {
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            256,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
                c.pc = ENTRY;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write64(RESULT, 0);
                c.bus.write64(RESULT_PC, 0);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, OBJ - 0x20, 0x80 / 4);
                let flags = match seed % 8 {
                    0 => 0,
                    1 => u32::MAX,
                    2 => 0xaaaa_aaaa,
                    3 => 0x5555_5555,
                    4 => 1 << ((seed * 5 + seed / 8) % 32),
                    5 => !(1 << ((seed * 3 + seed / 8) % 32)),
                    6 => 0x0007_f806,
                    _ => r.next_u32(),
                };
                c.bus.write32(OBJ, flags);
                let high = match seed % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000,
                    2 => 0xffff_ffff_0000_0000,
                    _ => (r.next_u32() as u64) << 32,
                };
                c.g[A0][0] = high | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
