//! `ps2lightman` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-ps2lightman-1`): the `cLightMan` constructor and destructor.
//!
//! The manager stays in guest RAM at its game layout: the v-table pointer at `+0` and the
//! singleton pointer in the global at `gp+0x2a9c`. The constructor installs the `cLightMan`
//! v-table (`0x0049_36d8`), publishes the whole incoming `this` in the global and returns it.
//! The destructor installs the same v-table, clears the global and, when bit 0 of the incoming
//! flags is set, calls `__builtin_delete` (`0x0031_7e50`) with the whole `this`.
//!
//! Not reproduced on purpose: cycle charges, the destructor's guest stack frame and saved `ra`,
//! and scratch `v0`/`v1` leftovers. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
#[cfg(all(test, feature = "ee-reference"))]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

/// `void __builtin_delete(void* ptr)` (0x0031_7e50).
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Guest object offsets and constants. -------------------------------------------------------

/// Object v-table pointer (`cLightMan` layout).
const OBJ_VTABLE: u32 = 0x00;
/// `cLightMan` v-table installed by the constructor and destructor (`D_004936d8`).
const LIGHT_MAN_VTABLE: u32 = 0x0049_36d8;
/// Singleton pointer global (`gp`-relative).
const GP_LIGHT_MAN: u32 = 0x2a9c;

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

// --- LightMan_ctor (0x38ae10). -----------------------------------------------------------------

/// `LightMan* LightMan_ctor(LightMan* this)` (0x0038_ae10, `cLightMan::`): install the
/// `cLightMan` v-table at `this+0`, publish the whole `this` in the global at `gp+0x2a9c` and
/// return it.
pub fn light_man_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    c.sw(this.wrapping_add(OBJ_VTABLE), LIGHT_MAN_VTABLE as u64);
    c.sw(gp.wrapping_add(GP_LIGHT_MAN), this_full);
    this_full
}

// --- LightMan_dtor (0x38ae28). -----------------------------------------------------------------

/// `void LightMan_dtor(LightMan* this, int flags)` (0x0038_ae28, `cLightMan::~`): install the
/// `cLightMan` v-table at `this+0`, clear the global at `gp+0x2a9c` and, when bit 0 of `flags`
/// is set, call `__builtin_delete(this)`.
pub fn light_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    c.sw(this.wrapping_add(OBJ_VTABLE), LIGHT_MAN_VTABLE as u64);
    let delete = flags_full & 1;
    c.sw(gp.wrapping_add(GP_LIGHT_MAN), 0);
    if delete != 0 {
        let _ = call_full(c, OPERATOR_DELETE, [this_full, delete, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: u64) {
    c.g[V0][0] = r;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_light_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = light_man_ctor(c, arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_light_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = light_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_ae10, a_light_man_ctor, "LightMan_ctor"),
    (0x0038_ae28, a_light_man_dtor, "LightMan_dtor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `ps2lightman`).
    const GATE: u32 = DATA + 0x3b10;
    const MAGIC: u32 = 0x5e25_0042;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE + 0x3_fff8;

    const CTOR_ENTRY: u32 = 0x0038_ae10;
    const DTOR_ENTRY: u32 = 0x0038_ae28;

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, OPERATOR_DELETE, ra);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
        });
    }

    /// Seeds vary the low `this` address inside the fixture range, the upper 32 bits of the whole
    /// 64-bit `this`/`flags` arguments, and the memory around `this` (and the global word).
    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    // --- LightMan_ctor. ------------------------------------------------------------------------
    // Branch: single path (v-table store at `this+0`, whole `this` stored in `gp+0x2a9c`, whole
    // `this` returned). Leaf: no guest calls.

    #[test]
    fn light_man_ctor_boundary() {
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_0038ae10__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_light_man_ctor(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            64,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ CTOR_ENTRY as u64, 0);
                c.pc = CTOR_ENTRY;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write32(GATE, MAGIC);
                c.bus.write64(RESULT, 0);
                c.bus.write32(GAME_GP + GP_LIGHT_MAN, r.next_u32());
                let this_lo = BASE + 0x1000 + (seed % 0x40) * 4;
                fill(c, &mut r, this_lo, 0x20 / 4);
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = high | this_lo as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LightMan_dtor. ------------------------------------------------------------------------
    // Branches reached: bit 0 of `flags` clear (no delete call; seeds 0 and 2 mod 4) and set
    // (delete call with whole `this`; seeds 1 and 3 mod 4). Both paths exercise the v-table store
    // and global clear.

    #[test]
    fn light_man_dtor_boundary() {
        install_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_0038ae28__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_light_man_dtor(c);
        }
        fakes::boundary(old_entry, new_entry, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ DTOR_ENTRY as u64, 0);
            c.pc = DTOR_ENTRY;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.bus.write32(GATE, MAGIC);
            c.bus.write32(GAME_GP + GP_LIGHT_MAN, r.next_u32());
            let this_lo = BASE + 0x2000 + (seed % 0x40) * 4;
            fill(c, &mut r, this_lo, 0x20 / 4);
            let high = high_bits(&mut r, seed);
            c.g[A0][0] = high | this_lo as u64;
            let flags = match seed % 4 {
                0 => 0u64,
                1 => 1u64,
                2 => (0xdead_beefu64 << 32) | 0xffff_fffe,
                _ => ((r.next_u32() as u64) << 32) | ((r.next_u32() & 1) as u64),
            };
            c.g[A1][0] = flags;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }
}
